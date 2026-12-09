//! R1 (rename to Tadpole): the new command line against a daemon that still speaks the old
//! protocol (a stub answering as the old daemon does), and the environment variable names
//! (change request 1.6 and test 10 of section 3a). Black box: the built `tadpole` binary.
//! Old-format texts are written with the old names on purpose: this file is allow-listed.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};

fn tadpole() -> &'static str {
    env!("CARGO_BIN_EXE_tadpole")
}

/// A daemon that answers as the build before the rename does: only `treepool/0` is spoken,
/// anything else is `unsupported_version`. It counts requests it would have acted on.
struct OldDaemon {
    _dir: tempfile::TempDir,
    socket: PathBuf,
    acted: Arc<AtomicUsize>,
    seen: Arc<AtomicUsize>,
}

impl OldDaemon {
    fn start() -> OldDaemon {
        let dir = tempfile::Builder::new()
            .prefix("t")
            .tempdir_in("/tmp")
            .unwrap();
        let socket = dir.path().join("o.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let (acted, seen) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (a, s) = (Arc::clone(&acted), Arc::clone(&seen));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                s.fetch_add(1, Ordering::SeqCst);
                let mut line = String::new();
                if BufReader::new(&stream).read_line(&mut line).unwrap_or(0) == 0 {
                    continue;
                }
                let req: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
                let requested = req.get("treepool").cloned().unwrap_or(Value::Null); // legacy-name: the old key
                let reply = if requested == json!("treepool/0") {
                    // legacy-name: the old value
                    a.fetch_add(1, Ordering::SeqCst);
                    json!({"jsonrpc": "2.0", "id": req["id"], "result": {}})
                } else {
                    json!({"jsonrpc": "2.0", "id": req["id"], "error": {
                        "code": -32001, "message": "Unsupported API version.",
                        "data": {"kind": "unsupported_version",
                                 "details": {"supported": ["treepool/0"], "requested": requested}}}})
                    // legacy-name
                };
                let mut w = &stream;
                let _ = writeln!(w, "{reply}");
            }
        });
        OldDaemon {
            _dir: dir,
            socket,
            acted,
            seen,
        }
    }
}

fn run(args: &[&str], env: &[(&str, &Path)]) -> (i32, String) {
    let mut cmd = Command::new(tadpole());
    cmd.args(args)
        .env_remove("TADPOLE_SOCKET")
        .env_remove("TREEPOOL_SOCKET") // legacy-name: the old variable must not matter
        .stdin(Stdio::null());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

#[test]
fn a_new_command_against_an_old_daemon_gets_the_version_refusal_and_changes_nothing() {
    let d = OldDaemon::start();
    for args in [
        &["status"][..],
        &["pause", "x"],
        &["enroll", "/tmp"],
        &["release", "x"],
    ] {
        let mut full = vec!["--socket", d.socket.to_str().unwrap()];
        full.extend_from_slice(args);
        let (code, text) = run(&full, &[]);
        assert_ne!(code, 0, "{args:?}: {text}");
        assert!(
            text.contains("different protocol versions"),
            "{args:?}: the refusal must be explained: {text}"
        );
    }
    assert!(d.seen.load(Ordering::SeqCst) >= 4, "the stub was reached");
    assert_eq!(
        d.acted.load(Ordering::SeqCst),
        0,
        "no request was accepted as valid"
    );
}

#[test]
fn only_the_new_socket_variable_selects_the_socket() {
    let d = OldDaemon::start();
    let other = OldDaemon::start();
    let (_, _) = run(&["status"], &[("TADPOLE_SOCKET", &d.socket)]);
    assert!(
        d.seen.load(Ordering::SeqCst) >= 1,
        "TADPOLE_SOCKET was used"
    );
    let before = other.seen.load(Ordering::SeqCst);
    let (_, _) = run(&["status"], &[("TREEPOOL_SOCKET", &other.socket)]); // legacy-name: must be ignored
    assert_eq!(
        other.seen.load(Ordering::SeqCst),
        before,
        "the old variable is not honoured"
    );
}

#[test]
fn the_banner_and_help_name_only_tadpole() {
    let (code, version) = run(&["--version"], &[]);
    assert_eq!(code, 0, "{version}");
    assert!(version.starts_with("tadpole "), "{version}");
    let (code, help) = run(&["--help"], &[]);
    assert_eq!(code, 0, "{help}");
    for text in [&version, &help] {
        assert!(!text.to_lowercase().contains("treepool"), "{text}");
    }
}

#[test]
fn doctor_explains_a_refused_start_without_the_service_running() {
    // Both the new and the older data folder hold state: the daemon will not start (one line
    // in its log) and `doctor` says the same without needing the daemon.
    let tmp = tempfile::Builder::new()
        .prefix("t")
        .tempdir_in("/tmp")
        .unwrap();
    let app = tmp.path().join("Library/Application Support");
    let (old, new) = (app.join("Treepool"), app.join("Tadpole")); // legacy-name: the older data folder
    for d in [&old, &new] {
        std::fs::create_dir_all(d).unwrap();
        std::fs::write(d.join("registry.db"), "x").unwrap();
    }
    let socket = new.join("tadpole.sock");
    let (code, text) = run(
        &["--json", "--socket", socket.to_str().unwrap(), "doctor"],
        &[],
    );
    assert_ne!(code, 0, "{text}");
    let doc: Value = serde_json::from_str(&text).unwrap();
    let state = doc["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "state")
        .unwrap_or_else(|| panic!("no state check: {text}"));
    assert_eq!(state["status"], "fail");
    assert!(
        state["detail"].as_str().unwrap().contains("will not start"),
        "{state}"
    );
    assert!(
        !state["detail"].as_str().unwrap().contains('\n'),
        "one line"
    );

    // Only an older folder (the service will move it itself): nothing to report.
    std::fs::remove_file(new.join("registry.db")).unwrap();
    let (_, text) = run(
        &["--json", "--socket", socket.to_str().unwrap(), "doctor"],
        &[],
    );
    let doc: Value = serde_json::from_str(&text).unwrap();
    assert!(
        doc["checks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["name"] != "state"),
        "{text}"
    );
}
