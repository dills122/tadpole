//! A daemon that is not running is a normal, explained state: exit 3, no panic, no hang.

mod support;

use std::os::unix::net::UnixListener;

use support::treepool;

#[test]
fn missing_socket_is_explained_for_every_command() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("none.sock");
    for args in [
        &["status"][..],
        &["inventory"],
        &["enroll", "/tmp"],
        &["pause", "x"],
        &["resume", "x"],
        &["release", "x"],
        &["doctor"],
    ] {
        let run = treepool(&socket, args, None);
        assert_eq!(run.code, 3, "{args:?}: {}{}", run.stdout, run.stderr);
        let text = format!("{}{}", run.stdout, run.stderr);
        assert!(text.contains("Tadpole is not running"), "{args:?}: {text}");
        assert!(text.contains("plain Git keeps working"), "{args:?}: {text}");
        // The command a person types, not the daemon's own name (usability pass 1, m3).
        assert!(
            text.contains("`treepool service start`"),
            "{args:?}: {text}"
        );
        assert!(!text.contains("treepoold"), "{args:?}: {text}");
    }
}

#[test]
fn doctor_reports_the_service_check_failed() {
    let dir = tempfile::tempdir().unwrap();
    let run = treepool(&dir.path().join("none.sock"), &["--json", "doctor"], None);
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
    let run = treepool(&socket, &["status"], None);
    assert_eq!(run.code, 3);
    assert!(run.stderr.contains("left over from a service that stopped"));
}

#[test]
fn json_mode_reports_not_running_as_json() {
    let dir = tempfile::tempdir().unwrap();
    let run = treepool(&dir.path().join("none.sock"), &["--json", "status"], None);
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
    let run = treepool(&path, &["status"], None);
    assert_ne!(run.code, 0);
    assert!(!run.stderr.is_empty());
}
