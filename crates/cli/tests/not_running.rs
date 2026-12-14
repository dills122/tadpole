//! A daemon that is not running is a normal, explained state: exit 3, no panic, no hang.

mod support;

use std::os::unix::net::UnixListener;

use support::tadpole;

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
