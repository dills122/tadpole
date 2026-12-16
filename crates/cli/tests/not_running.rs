//! A daemon that is not running is a normal, explained state: exit 3, no panic, no hang.

mod support;

use std::io::ErrorKind;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use support::tadpole;

/// A service that accepts connections and never answers, in a disposable directory.
/// The listener thread stops and joins when the guard is dropped.
struct HungService {
    _dir: tempfile::TempDir,
    socket: std::path::PathBuf,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl HungService {
    fn start() -> HungService {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hung.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            // Accepted streams are kept open and silent: the client gets no reply.
            let mut held: Vec<UnixStream> = Vec::new();
            while !flag.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => held.push(stream),
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
            drop(held);
        });
        HungService {
            _dir: dir,
            socket,
            stop,
            thread: Some(thread),
        }
    }

    fn socket(&self) -> &Path {
        &self.socket
    }
}

impl Drop for HungService {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[test]
fn hung_service_fails_status_at_the_short_timeout_with_plain_words() {
    let service = HungService::start();
    let started = Instant::now();
    let run = tadpole(service.socket(), &["status"], None);
    let waited = started.elapsed();
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    // The short timeout fired, not the 30 s one; generous for a loaded runner.
    assert!(
        waited < Duration::from_secs(25),
        "status waited {waited:?}: {}{}",
        run.stdout,
        run.stderr
    );
    assert!(run.stdout.is_empty(), "{}", run.stdout);
    let text = run.stderr;
    assert!(
        text.contains("The Tadpole service is not answering (no reply within 5 seconds)."),
        "expected plain words: {text}"
    );
    assert!(
        text.contains("It may be busy with a large repository."),
        "{text}"
    );
    assert!(text.contains("`tadpole doctor`"), "{text}");
    assert!(
        text.contains(
            "If this keeps happening, restart the service with `tadpole service stop && tadpole service start`."
        ),
        "{text}"
    );
    assert!(!text.contains("no answer within 30 seconds"), "{text}");
}

#[test]
fn hung_service_json_status_is_a_protocol_failure() {
    let service = HungService::start();
    let run = tadpole(service.socket(), &["--json", "status"], None);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    let doc = run.json();
    assert_eq!(doc["error"]["kind"], "protocol");
    assert_eq!(doc["error"]["exit_code"], 1);
    let message = doc["error"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("The Tadpole service is not answering (no reply within 5 seconds)."),
        "{message}"
    );
    assert!(
        message.contains("It may be busy with a large repository."),
        "{message}"
    );
}

#[test]
fn hung_service_doctor_reports_the_service_check_failed() {
    let service = HungService::start();
    let run = tadpole(service.socket(), &["--json", "doctor"], None);
    // A timeout was already exit 5 in doctor (something needs a look), not exit 1.
    assert_eq!(run.code, 5, "{}{}", run.stdout, run.stderr);
    let doc = run.json();
    assert_eq!(doc["checks"][0]["name"], "service");
    assert_eq!(doc["checks"][0]["status"], "fail");
    let detail = doc["checks"][0]["detail"].as_str().unwrap_or_default();
    assert!(
        detail.contains("The Tadpole service is not answering (no reply within 5 seconds)."),
        "{detail}"
    );
    assert!(
        detail.contains("It may be busy with a large repository."),
        "{detail}"
    );
}

#[test]
fn hung_service_doctor_footer_gives_the_fail_lines_stop_and_start() {
    let service = HungService::start();
    let run = tadpole(service.socket(), &["doctor"], None);
    assert_eq!(run.code, 5, "{}{}", run.stdout, run.stderr);
    let text = run.stdout;
    let command = "tadpole service stop && tadpole service start";
    let (checks, footer) = text
        .split_once("After a restart")
        .unwrap_or_else(|| panic!("no After a restart section in\n{text}"));
    assert!(checks.contains("[FAIL] service:"), "{text}");
    assert!(checks.contains(command), "{text}");
    let step = footer
        .lines()
        .skip_while(|l| !l.contains("The Tadpole service"))
        .take_while(|l| !l.trim_start().starts_with("2."))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(step.contains("not answering"), "{text}");
    assert!(step.contains(&format!("Run: {command}")), "{text}");
    assert!(!step.contains("Run: tadpole service start"), "{text}");
}

#[test]
fn missing_socket_is_explained_for_every_command() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("none.sock");
    for args in [
        &["status"][..],
        &["inventory"],
        &["enroll", "/tmp"],
        &["resume", "x"],
        &["release", "x"],
        &["doctor"],
    ] {
        let run = tadpole(&socket, args, None);
        assert_eq!(run.code, 3, "{args:?}: {}{}", run.stdout, run.stderr);
        let text = format!("{}{}", run.stdout, run.stderr);
        assert!(text.contains("Tadpole is not running"), "{args:?}: {text}");
        assert!(text.contains("plain Git keeps working"), "{args:?}: {text}");
        // The command a person types, not the daemon's own name (usability pass 1, m3).
        assert!(text.contains("`tadpole service start`"), "{args:?}: {text}");
        assert!(!text.contains("tadpoled"), "{args:?}: {text}");
    }
}

#[test]
fn pause_without_a_service_gets_the_pause_specific_error() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("none.sock");
    // The machine-readable error says which guidance this command got, with the same exit code.
    let pause = tadpole(&socket, &["--json", "pause", "x"], None);
    assert_eq!(pause.code, 3, "{}{}", pause.stdout, pause.stderr);
    let doc = pause.json();
    assert_eq!(doc["error"]["kind"], "daemon_not_running_pause");
    assert_eq!(doc["error"]["exit_code"], 3);
    for args in [
        &["--json", "status"][..],
        &["--json", "inventory"],
        &["--json", "resume", "x"],
        &["--json", "release", "x"],
    ] {
        let run = tadpole(&socket, args, None);
        assert_eq!(run.code, 3, "{args:?}: {}{}", run.stdout, run.stderr);
        assert_eq!(
            run.json()["error"]["kind"],
            "daemon_not_running",
            "{args:?}"
        );
    }
    // The shim keeps taking over `git worktree add` until the service can pause it, so the
    // pause text must not claim plain Git keeps working; it names the real Git route instead.
    let text = tadpole(&socket, &["pause", "x"], None);
    let text = format!("{}{}", text.stdout, text.stderr);
    assert!(!text.contains("plain Git keeps working"), "{text}");
    assert!(text.contains("still active"), "{text}");
    assert!(text.contains("`tadpole doctor`"), "{text}");
    assert!(text.contains("`tadpole service start`"), "{text}");
}

#[test]
fn doctor_reports_the_service_check_failed() {
    let dir = tempfile::tempdir().unwrap();
    let run = tadpole(&dir.path().join("none.sock"), &["--json", "doctor"], None);
    assert_eq!(run.code, 3);
    let doc = run.json();
    assert_eq!(doc["ok"], false);
    assert_eq!(doc["checks"][0]["name"], "service");
    assert_eq!(doc["checks"][0]["status"], "fail");
}

#[test]
fn stale_socket_file_counts_as_not_running() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("stale.sock");
    drop(UnixListener::bind(&socket).unwrap()); // the file stays, nobody listens
    let run = tadpole(&socket, &["status"], None);
    assert_eq!(run.code, 3);
    assert!(run.stderr.contains("left over from a service that stopped"));
}

#[test]
fn json_mode_reports_not_running_as_json() {
    let dir = tempfile::tempdir().unwrap();
    let run = tadpole(&dir.path().join("none.sock"), &["--json", "status"], None);
    assert_eq!(run.code, 3);
    assert!(run.stderr.is_empty());
    let doc = run.json();
    assert_eq!(doc["error"]["kind"], "daemon_not_running");
    assert_eq!(doc["error"]["exit_code"], 3);
}

#[test]
fn a_regular_file_at_the_socket_path_is_not_a_hang() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.sock");
    std::fs::write(&path, "x").unwrap();
    let run = tadpole(&path, &["status"], None);
    assert_ne!(run.code, 0);
    assert!(!run.stderr.is_empty());
}
