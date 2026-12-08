//! A small `treepool/0` JSON-RPC client over the daemon's Unix socket.
//!
//! One connection per call, one request line, read lines until the reply with our id
//! arrives (notifications and other ids are skipped). Plain-language errors come from
//! [`CliError`]; a missing or refused socket is the normal "daemon not running" state.

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{json, Value};

use crate::error::CliError;

/// Wire version string. Must equal `x-version` in `api/schema.json`.
pub const API_VERSION: &str = "treepool/0";

/// How long a reply may take. Enrollment scans the repository, so this is generous.
const REPLY_TIMEOUT: Duration = Duration::from_secs(30);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// Longest reply line accepted, in bytes. Inventory of a large repository is big.
const MAX_REPLY: u64 = 64 * 1024 * 1024;

pub struct Client {
    socket: PathBuf,
    next_id: AtomicU64,
}

impl Client {
    pub fn new(socket: PathBuf) -> Client {
        Client {
            socket,
            next_id: AtomicU64::new(1),
        }
    }

    /// The socket this client talks to. The service directory is its parent.
    pub fn socket(&self) -> &std::path::Path {
        &self.socket
    }

    /// Call `method` and return its `result`, or the daemon's typed error.
    pub fn call(&self, method: &str, params: Value) -> Result<Value, CliError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let request = json!({
            "jsonrpc": "2.0",
            "treepool": API_VERSION,
            "id": id,
            "method": method,
            "params": params,
        });
        let stream = self.connect()?;
        stream
            .set_read_timeout(Some(REPLY_TIMEOUT))
            .and_then(|()| stream.set_write_timeout(Some(WRITE_TIMEOUT)))
            .map_err(|e| CliError::Local(format!("socket setup failed: {e}")))?;
        let mut write_half = &stream;
        writeln!(write_half, "{request}").map_err(io_to_protocol)?;
        let mut reader = BufReader::new(&stream);
        loop {
            let mut line = String::new();
            let read = (&mut reader)
                .take(MAX_REPLY)
                .read_line(&mut line)
                .map_err(io_to_protocol)?;
            if read == 0 {
                return Err(CliError::Protocol(
                    "the service closed the connection without answering".into(),
                ));
            }
            let doc: Value = serde_json::from_str(line.trim())
                .map_err(|e| CliError::Protocol(format!("reply is not JSON ({e})")))?;
            // A reply to someone else, or a pushed notification: not ours.
            let ours = doc.get("id") == Some(&json!(id)) || doc.get("id") == Some(&Value::Null);
            if !ours {
                continue;
            }
            return interpret(doc);
        }
    }

    fn connect(&self) -> Result<UnixStream, CliError> {
        let socket = self.socket.display().to_string();
        UnixStream::connect(&self.socket).map_err(|e| match e.kind() {
            ErrorKind::NotFound => CliError::NotRunning {
                socket,
                detail: "no service socket".into(),
            },
            ErrorKind::ConnectionRefused => CliError::NotRunning {
                socket,
                detail: "the socket is left over from a service that stopped".into(),
            },
            ErrorKind::PermissionDenied => CliError::SocketDenied { socket },
            _ => CliError::Local(format!("cannot connect to {socket}: {e}")),
        })
    }
}

fn io_to_protocol(e: std::io::Error) -> CliError {
    match e.kind() {
        ErrorKind::WouldBlock | ErrorKind::TimedOut => CliError::Protocol(format!(
            "no answer within {} seconds",
            REPLY_TIMEOUT.as_secs()
        )),
        _ => CliError::Protocol(e.to_string()),
    }
}

/// Split a reply document into its result or a typed error.
fn interpret(doc: Value) -> Result<Value, CliError> {
    if let Some(error) = doc.get("error") {
        let data = error.get("data");
        let kind = data
            .and_then(|d| d.get("kind"))
            .and_then(Value::as_str)
            .unwrap_or("internal_error")
            .to_string();
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("The service refused the request.")
            .to_string();
        let details = data
            .and_then(|d| d.get("details"))
            .cloned()
            .unwrap_or(Value::Null);
        return Err(CliError::Refused {
            kind,
            message,
            details,
        });
    }
    doc.get("result")
        .cloned()
        .ok_or_else(|| CliError::Protocol("reply has neither result nor error".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpret_returns_the_result() {
        let doc = json!({"jsonrpc": "2.0", "id": 1, "result": {"a": 1}});
        assert_eq!(interpret(doc).unwrap(), json!({"a": 1}));
    }

    #[test]
    fn interpret_maps_a_typed_error() {
        let doc = json!({"jsonrpc": "2.0", "id": 1, "error": {
            "code": -32008, "message": "busy now",
            "data": {"kind": "busy", "details": {"worktree_ids": ["wt_1"]}}}});
        match interpret(doc).unwrap_err() {
            CliError::Refused {
                kind,
                message,
                details,
            } => {
                assert_eq!(kind, "busy");
                assert_eq!(message, "busy now");
                assert_eq!(details["worktree_ids"][0], "wt_1");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn interpret_rejects_an_empty_reply() {
        assert!(matches!(
            interpret(json!({"id": 1})),
            Err(CliError::Protocol(_))
        ));
    }
}
