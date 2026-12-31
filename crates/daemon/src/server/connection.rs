//! One client connection: its outbound queue, its threads, and the order its requests are
//! answered in.
//!
//! A request is answered before the next line is read, except the reads in
//! [`CONCURRENT_READS`]: those may run beside what follows them. A reply waits for room in the
//! queue, with no lock held; an event does not wait (`events.rs`).

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver};
use std::sync::Arc;

use serde_json::Value;

use super::call::Conn;
use super::error::{ErrorKind, RpcError};
use super::{lock, Server};

/// Longest request line accepted, in bytes.
pub(super) const MAX_LINE: u64 = 1024 * 1024;

/// The calls that only read and never start a subscription. Their requests on one
/// connection run side by side (see `Server::start_concurrent_read`); every other method
/// is answered in the order it was asked.
const CONCURRENT_READS: [&str; 6] = [
    "repos.list",
    "worktrees.list",
    "worktrees.inspect",
    "cleanup.candidates",
    "settings.get",
    "diagnostics.status",
];

/// Most read-only requests of one connection answered at the same time.
const MAX_CONCURRENT_READS: usize = 8;

fn is_concurrent_read(line: &str) -> bool {
    serde_json::from_str::<Value>(line)
        .ok()
        .and_then(|v| {
            v.get("method")?
                .as_str()
                .map(|m| CONCURRENT_READS.contains(&m))
        })
        .unwrap_or(false)
}

/// Counts a running read-only request down when its thread ends, however it ends.
struct CountDown(Arc<AtomicUsize>);

impl Drop for CountDown {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Server {
    /// Register a connection. Returns its handle and the receiving end of its outbound
    /// queue; the transport writes what comes out of it.
    pub fn connect(&self) -> (Conn, Receiver<String>) {
        let (tx, rx) = sync_channel(self.queue);
        let mut next = lock(&self.next_conn);
        let id = *next;
        *next += 1;
        (Conn { id, tx }, rx)
    }

    /// Forget a connection's subscriptions, and what it was shown.
    pub fn disconnect(&self, conn: &Conn) {
        lock(&self.hub).subs.retain(|s| s.conn != conn.id);
        self.forget_reviews(conn);
    }

    // ---- transport ------------------------------------------------------------

    fn serve_connection(self: &Arc<Self>, stream: UnixStream) {
        let Ok(write_half) = stream.try_clone() else {
            return;
        };
        let (conn, rx) = self.connect();
        let writer = std::thread::spawn(move || {
            let mut out = write_half;
            for line in rx {
                if writeln!(out, "{line}").is_err() {
                    break;
                }
            }
        });
        let mut reader = BufReader::new(stream);
        let in_flight = Arc::new(AtomicUsize::new(0));
        loop {
            // Read up to the limit plus the newline and one more byte, so a line of
            // exactly MAX_LINE bytes is accepted and a longer one is detected.
            let mut buf = Vec::new();
            let n = match reader
                .by_ref()
                .take(MAX_LINE + 2)
                .read_until(b'\n', &mut buf)
            {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            let complete = buf.ends_with(b"\n");
            if complete {
                buf.pop();
            }
            if buf.len() as u64 > MAX_LINE || (!complete && n as u64 == MAX_LINE + 2) {
                let e = RpcError::new(ErrorKind::InvalidRequest, "The request is too large.");
                let _ = conn.tx.send(e.to_response(&Value::Null).to_string());
                break;
            }
            let Ok(text) = String::from_utf8(buf) else {
                let e = RpcError::new(ErrorKind::ParseError, "Invalid JSON.");
                if conn
                    .tx
                    .send(e.to_response(&Value::Null).to_string())
                    .is_err()
                {
                    break;
                }
                continue;
            };
            let line = text.trim_end_matches('\r');
            if line.trim().is_empty() {
                continue;
            }
            if is_concurrent_read(line) && self.start_concurrent_read(&conn, line, &in_flight) {
                continue;
            }
            let outcome = self.handle_line(&conn, line);
            for out in &outcome.lines {
                if conn.tx.send(out.clone()).is_err() {
                    break;
                }
            }
            self.activate(&outcome);
        }
        self.disconnect(&conn);
        drop(conn);
        let _ = writer.join();
    }

    /// Answer a read-only request on its own thread, so a slow one (a list waiting for its
    /// first looks) does not hold up the calls queued behind it on the same connection.
    /// Replies carry the request's id and may come in any order. Returns false, and the
    /// caller answers in line, when this connection already has [`MAX_CONCURRENT_READS`]
    /// running or no thread could be started.
    fn start_concurrent_read(
        self: &Arc<Self>,
        conn: &Conn,
        line: &str,
        in_flight: &Arc<AtomicUsize>,
    ) -> bool {
        if in_flight.fetch_add(1, Ordering::SeqCst) >= MAX_CONCURRENT_READS {
            in_flight.fetch_sub(1, Ordering::SeqCst);
            return false;
        }
        let (server, conn, line, count) = (
            Arc::clone(self),
            conn.clone(),
            line.to_owned(),
            Arc::clone(in_flight),
        );
        let spawned = std::thread::Builder::new()
            .name("tadpole-read".into())
            .spawn(move || {
                let _done = CountDown(count);
                for out in server.handle_line(&conn, &line).lines {
                    if conn.tx.send(out).is_err() {
                        break;
                    }
                }
            });
        if spawned.is_err() {
            in_flight.fetch_sub(1, Ordering::SeqCst);
        }
        spawned.is_ok()
    }

    /// Accept connections until the listener fails. One thread per connection.
    pub fn serve(self: Arc<Self>, listener: UnixListener) {
        for stream in listener.incoming().flatten() {
            let server = Arc::clone(&self);
            std::thread::spawn(move || server.serve_connection(stream));
        }
    }
}
