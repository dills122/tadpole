//! A small `tadpole/0` JSON-RPC client over the daemon's Unix socket.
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
pub const API_VERSION: &str = "tadpole/0";

/// Reply timeout for quick calls: status, registry-backed reads and pause. The daemon
/// answers this from the registry and waits at most 1 s (`FIRST_LOOK_WAIT`) for first
/// looks, so 5 s leaves a wide margin.
const QUICK_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a slow or mutating reply may take. Enrollment scans the repository, removals
/// run Git, and cleanup and settings update state, so this stays generous.
const REPLY_TIMEOUT: Duration = Duration::from_secs(30);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

/// The reply timeout for `method`. Anything not known to be quick keeps [`REPLY_TIMEOUT`].
///
/// Quick: `diagnostics.status`, `repos.list`, `worktrees.list`, `settings.get` and
/// `repos.pause` (a marker write). Slow or mutating: `repos.enroll` (scans the
/// repository), `repos.resume` (runs Git and reconciles the registry), `repos.remove`,
/// `worktrees.remove`, `cleanup.candidates`, `cleanup.remove`, `settings.set`, and any
/// method added later.
fn reply_timeout(method: &str) -> Duration {
    match method {
        "diagnostics.status" | "repos.list" | "worktrees.list" | "settings.get" | "repos.pause" => {
            QUICK_TIMEOUT
        }
        _ => REPLY_TIMEOUT,
    }
}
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
            "tadpole": API_VERSION,
            "id": id,
            "method": method,
            "params": params,
        });
        let timeout = reply_timeout(method);
        let stream = self.connect()?;
        stream
            .set_read_timeout(Some(timeout))
            .and_then(|()| stream.set_write_timeout(Some(WRITE_TIMEOUT)))
            .map_err(|e| CliError::Local(format!("socket setup failed: {e}")))?;
        let mut write_half = &stream;
        writeln!(write_half, "{request}").map_err(|e| io_to_protocol(e, WRITE_TIMEOUT))?;
        let mut reader = BufReader::new(&stream);
        loop {
            let mut line = String::new();
            let read = (&mut reader)
                .take(MAX_REPLY)
                .read_line(&mut line)
                .map_err(|e| io_to_protocol(e, timeout))?;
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

fn io_to_protocol(e: std::io::Error, timeout: Duration) -> CliError {
    match e.kind() {
        ErrorKind::WouldBlock | ErrorKind::TimedOut => CliError::NotAnswering {
            seconds: timeout.as_secs(),
        },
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
    use crate::error::exit;
    use std::io::{ErrorKind, Read, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread::{self, JoinHandle};
    use std::time::Instant;

    /// A listener in a disposable temp dir that hands each accepted stream to `answer`.
    /// Dropping it stops and joins the listener thread.
    struct Stub {
        _dir: tempfile::TempDir,
        socket: PathBuf,
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl Stub {
        fn start<F>(answer: F) -> Stub
        where
            F: Fn(UnixStream) + Send + 'static,
        {
            let dir = tempfile::tempdir().unwrap();
            let socket = dir.path().join("stub.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            listener.set_nonblocking(true).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let flag = Arc::clone(&stop);
            let thread = thread::spawn(move || {
                while !flag.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => answer(stream),
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            Stub {
                _dir: dir,
                socket,
                stop,
                thread: Some(thread),
            }
        }
    }

    impl Drop for Stub {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    /// Restores a temp dir's permissions even if the test panics, so cleanup can remove it.
    struct RestorePermissions(PathBuf);

    impl Drop for RestorePermissions {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
        }
    }

    /// A listener in a disposable temp dir that accepts connections and never answers.
    /// Dropping it stops and joins the listener thread.
    struct Hung {
        _dir: tempfile::TempDir,
        socket: PathBuf,
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl Hung {
        fn start() -> Hung {
            let dir = tempfile::tempdir().unwrap();
            let socket = dir.path().join("hung.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            listener.set_nonblocking(true).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let flag = Arc::clone(&stop);
            let thread = thread::spawn(move || {
                let mut held: Vec<UnixStream> = Vec::new();
                while !flag.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => held.push(stream),
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
                drop(held);
            });
            Hung {
                _dir: dir,
                socket,
                stop,
                thread: Some(thread),
            }
        }
    }

    impl Drop for Hung {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    #[test]
    fn quick_methods_get_the_short_timeout_and_slow_ones_keep_the_long() {
        assert_eq!(QUICK_TIMEOUT, Duration::from_secs(5));
        assert_eq!(REPLY_TIMEOUT, Duration::from_secs(30));
        for method in [
            "diagnostics.status",
            "repos.list",
            "worktrees.list",
            "settings.get",
            "repos.pause",
        ] {
            assert_eq!(reply_timeout(method), QUICK_TIMEOUT, "{method}");
        }
        for method in [
            "repos.enroll",
            "repos.resume",
            "repos.remove",
            "settings.set",
            "worktrees.remove",
            "worktrees.forceRemove",
            "worktrees.inspect",
            "cleanup.candidates",
            "cleanup.remove",
            "events.subscribe",
            "deps.status",
            "unknown.method",
        ] {
            assert_eq!(reply_timeout(method), REPLY_TIMEOUT, "{method}");
        }
        assert!(QUICK_TIMEOUT < REPLY_TIMEOUT);
    }

    #[test]
    fn a_hung_service_fails_a_quick_call_at_the_short_timeout_with_plain_words() {
        let service = Hung::start();
        let client = Client::new(service.socket.clone());
        let started = Instant::now();
        let err = client.call("diagnostics.status", json!({})).unwrap_err();
        let waited = started.elapsed();
        // Finished well before the 30 s long timeout.
        assert!(waited < REPLY_TIMEOUT, "waited {waited:?}: {err:?}");
        assert_eq!(err, CliError::NotAnswering { seconds: 5 });
        let human = err.human();
        assert!(
            human.contains("The Tadpole service is not answering (no reply within 5 seconds)."),
            "{human}"
        );
        assert!(
            human.contains("It may be busy with a large repository."),
            "{human}"
        );
        assert!(human.contains("`tadpole doctor`"), "{human}");
        assert!(
            human.contains(
                "If this keeps happening, restart the service with `tadpole service stop && tadpole service start`."
            ),
            "{human}"
        );
        assert_eq!(err.exit_code(), exit::FAILURE);
        assert_eq!(err.kind(), "protocol");
        let doc = err.json();
        assert_eq!(doc["error"]["kind"], "protocol");
        assert_eq!(doc["error"]["exit_code"], 1);
        let message = doc["error"]["message"].as_str().unwrap_or_default();
        assert!(message.contains("service is not answering"), "{message}");
    }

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

    #[test]
    fn a_non_timeout_io_error_stays_a_protocol_error() {
        let source = std::io::Error::from(ErrorKind::ConnectionReset);
        let expected = source.to_string();
        let err = io_to_protocol(source, QUICK_TIMEOUT);
        assert_ne!(err, CliError::NotAnswering { seconds: 5 });
        match &err {
            CliError::Protocol(message) => assert_eq!(message, &expected),
            other => panic!("expected Protocol carrying the OS error, got {other:?}"),
        }
        assert_eq!(err.exit_code(), exit::FAILURE);
        assert_eq!(err.kind(), "protocol");
    }

    #[test]
    fn a_service_that_closes_without_answering_is_a_protocol_error_not_a_timeout() {
        let service = Stub::start(|stream| {
            let _ = stream.set_nonblocking(false);
            let mut request = [0u8; 4096];
            let _ = (&stream).read(&mut request);
            // The stream drops here, closing the connection after reading the request.
        });
        let client = Client::new(service.socket.clone());
        let started = Instant::now();
        let err = client.call("diagnostics.status", json!({})).unwrap_err();
        let waited = started.elapsed();
        assert!(waited < QUICK_TIMEOUT, "waited {waited:?}: {err:?}");
        assert!(
            matches!(err, CliError::Protocol(_)),
            "expected Protocol, got {err:?}"
        );
        assert_eq!(err.exit_code(), exit::FAILURE);
        assert_eq!(err.kind(), "protocol");
    }

    #[test]
    fn an_error_with_a_null_id_is_surfaced() {
        let golden = include_str!("../../../api/golden/rpc.error.parse_error.json");
        let service = Stub::start(move |mut stream| {
            let _ = stream.set_nonblocking(false);
            let mut request = [0u8; 4096];
            let _ = (&stream).read(&mut request);
            let doc: Value = serde_json::from_str(golden).unwrap();
            let _ = writeln!(stream, "{doc}");
        });
        let client = Client::new(service.socket.clone());
        let err = client.call("diagnostics.status", json!({})).unwrap_err();
        match &err {
            CliError::Refused { kind, .. } => assert_eq!(kind, "parse_error"),
            other => panic!("expected Refused parse_error, got {other:?}"),
        }
        assert_eq!(err.kind(), "parse_error");
        assert_eq!(err.exit_code(), exit::REFUSED);
    }

    #[test]
    fn a_notification_without_an_id_is_skipped() {
        let service = Stub::start(|mut stream| {
            let _ = stream.set_nonblocking(false);
            let mut request = [0u8; 4096];
            let _ = (&stream).read(&mut request);
            let notification =
                json!({"jsonrpc": "2.0", "method": "events.attentionChanged", "params": {}});
            let reply = json!({"jsonrpc": "2.0", "id": 1, "result": {"ok": true}});
            let _ = writeln!(stream, "{notification}\n{reply}");
        });
        let client = Client::new(service.socket.clone());
        let result = client.call("diagnostics.status", json!({})).unwrap();
        assert_eq!(result, json!({"ok": true}));
    }

    #[test]
    fn a_permission_denied_socket_is_socket_denied() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("denied.sock");
        let _listener = UnixListener::bind(&socket).unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o000)).unwrap();
        let _restore = RestorePermissions(dir.path().to_path_buf());
        let client = Client::new(socket.clone());
        let err = client.call("diagnostics.status", json!({})).unwrap_err();
        match &err {
            CliError::SocketDenied { socket: reported } => {
                assert_eq!(reported, &socket.display().to_string());
            }
            other => panic!("expected SocketDenied, got {other:?}"),
        }
        assert_eq!(err.exit_code(), exit::NOT_RUNNING);
        assert_eq!(err.kind(), "socket_denied");
        let doc = err.json();
        assert_eq!(doc["error"]["kind"], "socket_denied");
        assert_eq!(doc["error"]["exit_code"], exit::NOT_RUNNING);
    }
}
