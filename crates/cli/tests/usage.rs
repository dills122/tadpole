//! Command-line mistakes, help and version.

mod support;

use support::treepool;

#[test]
fn usage_errors_exit_2_without_touching_the_socket() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("none.sock");
    for args in [
        &[][..],
        &["frobnicate"],
        &["status", "extra"],
        &["pause", "a", "b"],
        &["--bogus", "status"],
    ] {
        let run = treepool(&socket, args, None);
        assert_eq!(run.code, 2, "{args:?}");
        assert!(
            run.stderr.contains("treepool --help"),
            "{args:?}: {}",
            run.stderr
        );
    }
}

#[test]
fn help_lists_every_command_and_exit_code() {
    let dir = tempfile::tempdir().unwrap();
    let run = treepool(&dir.path().join("x"), &["--help"], None);
    assert_eq!(run.code, 0);
    for word in [
        "enroll",
        "pause",
        "resume",
        "status",
        "inventory",
        "release",
        "doctor",
        "--json",
    ] {
        assert!(run.stdout.contains(word), "{word}");
    }
    for code in [
        "0  done",
        "3  the Tadpole service is not running",
        "5  doctor",
    ] {
        assert!(run.stdout.contains(code), "{code}");
    }
}

#[test]
fn version_names_the_product() {
    let dir = tempfile::tempdir().unwrap();
    let run = treepool(&dir.path().join("x"), &["--version"], None);
    assert_eq!(run.code, 0);
    assert!(run.stdout.starts_with("treepool 0.0.0 (Tadpole)"));
}
