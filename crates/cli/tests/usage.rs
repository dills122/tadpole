//! Command-line mistakes, help and version.

mod support;

use support::tadpole;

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
        let run = tadpole(&socket, args, None);
        assert_eq!(run.code, 2, "{args:?}");
        assert!(
            run.stderr.contains("tadpole --help"),
            "{args:?}: {}",
            run.stderr
        );
    }
}

#[test]
fn help_lists_every_command_and_exit_code() {
    let dir = tempfile::tempdir().unwrap();
    let run = tadpole(&dir.path().join("x"), &["--help"], None);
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
    let run = tadpole(&dir.path().join("x"), &["--version"], None);
    assert_eq!(run.code, 0);
    assert!(run.stdout.starts_with("tadpole 0.0.0 (Tadpole)"));
}

#[test]
fn help_after_service_and_app_commands_is_that_commands_own_help_and_writes_nothing() {
    // #290: these printed the general usage.
    let dir = tempfile::tempdir().unwrap();
    let general = tadpole(&dir.path().join("x"), &["--help"], None).stdout;
    for args in [
        &["service", "install", "--help"][..],
        &["service", "uninstall", "--help"],
        &["service", "status", "--help"],
        &["app", "install-login", "--help"],
        &["app", "uninstall-login", "--help"],
    ] {
        let run = tadpole(&dir.path().join("x"), args, None);
        assert_eq!(run.code, 0, "{args:?}: {}{}", run.stdout, run.stderr);
        assert_ne!(run.stdout, general, "{args:?}");
        assert!(run.stdout.contains("Writes:"), "{args:?}: {}", run.stdout);
        assert!(run.stdout.contains("Refuses:"), "{args:?}: {}", run.stdout);
        assert!(!run.stdout.contains("exit codes:"), "{args:?}");
    }
    assert!(!dir.path().join("Library").exists(), "help writes nothing");
}
