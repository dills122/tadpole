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

#[test]
fn piped_help_is_the_plain_text_with_no_banner_and_no_escape_codes() {
    // The test harness pipes standard output, so this is the "not a terminal" rule of
    // docs/brand/cli-banner.md section 3, end to end through the real binary.
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("x");
    for args in [&["--help"][..], &["help"], &["--json", "--help"]] {
        let run = tadpole(&socket, args, None);
        assert_eq!(run.code, 0, "{args:?}");
        assert!(
            run.stdout
                .starts_with("Tadpole command line (binary: tadpole)\n"),
            "{args:?}: {}",
            run.stdout
        );
        assert!(!run.stdout.contains('\u{1b}'), "{args:?}");
        assert!(run.stdout.contains("exit codes:"), "{args:?}");
        assert_eq!(run.stderr, "", "{args:?}");
    }
}

#[test]
fn version_stays_one_line_without_a_banner() {
    let dir = tempfile::tempdir().unwrap();
    let run = tadpole(&dir.path().join("x"), &["--version"], None);
    assert_eq!(run.code, 0);
    assert_eq!(
        run.stdout,
        format!("tadpole {} (Tadpole)\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn a_mistyped_command_says_what_was_meant_on_stderr_and_exits_2() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("none.sock");
    let run = tadpole(&socket, &["cleaup"], None);
    assert_eq!(run.code, 2);
    assert_eq!(run.stdout, "");
    assert!(
        run.stderr
            .starts_with("Unknown command `cleaup`. Did you mean `cleanup`?\n"),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains("tadpole --help"), "{}", run.stderr);
    // Nothing like a command: no guess.
    let run = tadpole(&socket, &["frobnicate"], None);
    assert!(!run.stderr.contains("Did you mean"), "{}", run.stderr);
}

#[test]
fn status_cleanup_and_remove_help_show_examples_and_never_reach_the_service() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("none.sock");
    for (command, example) in [
        ("status", "  tadpole status "),
        ("cleanup", "  tadpole cleanup --apply "),
        ("remove", "  tadpole remove "),
    ] {
        let run = tadpole(&socket, &[command, "--help"], None);
        assert_eq!(run.code, 0, "{command}: {}", run.stderr);
        assert!(
            run.stdout.starts_with(&format!("tadpole {command}")),
            "{command}"
        );
        assert!(
            run.stdout.contains("Examples:"),
            "{command}: {}",
            run.stdout
        );
        assert!(run.stdout.contains(example), "{command}: {}", run.stdout);
        assert!(!run.stdout.contains("exit codes:"), "{command}");
        assert!(
            !socket.exists(),
            "{command}: help must not touch the socket"
        );
    }
}
