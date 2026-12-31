//! Tests of `parse`, the help texts and the "did you mean" hint.

use super::suggest::{COMMAND_NAMES, DESTRUCTIVE_COMMANDS};
use super::*;

fn usage_error(typed: &str) -> String {
    let Err(CliError::Usage(m)) = p(&[typed]) else {
        panic!("{typed}: not a usage error");
    };
    m
}

fn setup_flags(args: &[&str]) -> crate::setup::Flags {
    let Command::Setup { flags, .. } = p(args).unwrap().command else {
        panic!("not `setup`");
    };
    flags
}

fn p(args: &[&str]) -> Result<Invocation, CliError> {
    parse(args.iter().map(|s| s.to_string()))
}

#[test]
fn global_flags_may_come_anywhere() {
    let a = p(&["--json", "status"]).unwrap();
    let b = p(&["status", "--json"]).unwrap();
    assert_eq!(a, b);
    assert!(a.json);
}

#[test]
fn socket_forms() {
    assert_eq!(
        p(&["--socket", "/s", "status"]).unwrap().socket,
        Some("/s".into())
    );
    assert_eq!(
        p(&["--socket=/t", "status"]).unwrap().socket,
        Some("/t".into())
    );
    assert!(p(&["status", "--socket"]).is_err());
}

#[test]
fn repo_argument_is_optional() {
    assert_eq!(
        p(&["pause"]).unwrap().command,
        Command::Pause { repo: None }
    );
    assert_eq!(
        p(&["pause", "acme"]).unwrap().command,
        Command::Pause {
            repo: Some("acme".into())
        }
    );
    assert!(p(&["pause", "a", "b"]).is_err());
}

#[test]
fn bad_lines_are_usage_errors() {
    for bad in [&[][..], &["nope"], &["status", "x"], &["--wat", "status"]] {
        assert!(matches!(p(bad), Err(CliError::Usage(_))), "{bad:?}");
    }
}

#[test]
fn help_after_a_service_or_app_command_is_that_commands_own_text() {
    // #290: these used to print the general usage.
    for (line, needle) in [
        (&["service", "install", "--help"][..], "Writes: "),
        (&["--help", "service", "install"], "Writes: "),
        (&["service", "uninstall", "-h"], "Writes: "),
        (&["service", "status", "--help"], "Writes: "),
        (&["service", "start", "--help"], "Writes: "),
        (&["service", "stop", "--help"], "Writes: "),
        (&["app", "install-login", "--help"], "Writes: "),
        (&["app", "uninstall-login", "--help"], "Writes: "),
    ] {
        let Command::HelpTopic(text) = p(line).unwrap().command else {
            panic!("{line:?} did not give a topic help");
        };
        assert!(text.contains(needle), "{line:?}: {text}");
        assert!(text.starts_with("tadpole "), "{text}");
        assert!(text.contains("Refuses: "), "{line:?}: {text}");
        assert!(!text.contains("exit codes:"), "not the general usage");
    }
    // Anything else keeps the general text.
    assert_eq!(p(&["--help"]).unwrap().command, Command::Help);
    assert_eq!(p(&["service", "--help"]).unwrap().command, Command::Help);
    assert_eq!(
        p(&["launchers", "list", "--help"]).unwrap().command,
        Command::Help
    );
}

#[test]
fn everyday_commands_have_their_own_help_in_the_same_shape() {
    for command in [
        "status",
        "cleanup",
        "remove",
        "enroll",
        "pause",
        "resume",
        "release",
        "inventory",
        "space",
        "settings",
        "coverage",
        "doctor",
        "trust",
    ] {
        // Before and after the command word, and with an argument in between.
        for line in [
            vec![command, "--help"],
            vec!["--help", command],
            vec![command, "some-arg", "-h"],
        ] {
            let Command::HelpTopic(text) = p(&line).unwrap().command else {
                panic!("{line:?} did not give a topic help");
            };
            assert!(
                text.starts_with(&format!("tadpole {command}")),
                "{line:?}: {text}"
            );
            for part in ["Writes: ", "Refuses: "] {
                assert!(text.contains(part), "{line:?} lacks {part:?}: {text}");
            }
            assert!(!text.contains("exit codes:"), "not the general usage");
        }
    }
}

#[test]
fn the_three_most_used_commands_show_examples() {
    for command in ["status", "cleanup", "remove"] {
        let Command::HelpTopic(text) = p(&[command, "--help"]).unwrap().command else {
            panic!("{command}: no topic help");
        };
        assert!(text.contains("Examples:\n  tadpole "), "{command}: {text}");
    }
}

#[test]
fn the_general_help_points_at_the_command_help() {
    assert!(USAGE.contains("`tadpole <command> --help`"));
    for first in ["tadpole status", "tadpole cleanup", "tadpole remove <path>"] {
        assert!(USAGE.contains(&format!("  {first} ")), "{first}");
    }
}

#[test]
fn a_mistyped_command_names_the_close_one() {
    for (typed, wanted) in [
        ("statu", "status"),
        ("stauts", "status"),
        ("cleaup", "cleanup"),
        ("remov", "remove"),
        ("Status", "status"),
        ("enrol", "enroll"),
        ("pasue", "pause"),
        ("serivce", "service"),
        ("unistall", "uninstall"),
    ] {
        let m = usage_error(typed);
        assert!(
            m.starts_with(&format!(
                "Unknown command `{typed}`. Did you mean `{wanted}`?"
            )),
            "{typed}: {m}"
        );
    }
}

#[test]
fn a_word_for_installing_is_pointed_at_setup_never_at_uninstall() {
    for typed in ["install", "Install", "installs", "instal", "intall"] {
        let m = usage_error(typed);
        assert!(!m.contains("uninstall"), "{typed}: {m}");
        assert!(m.contains("Did you mean `setup`?"), "{typed}: {m}");
        assert!(
            m.contains("`tadpole setup` installs Tadpole"),
            "{typed}: {m}"
        );
    }
}

#[test]
fn a_destructive_command_is_only_guessed_for_a_single_slip() {
    // Two edits from a command that removes things is a different word, not a typo of it.
    for typed in [
        "install",
        "uninst",
        "unins",
        "uninstal-all",
        "reinstall",
        "clean",
        "clea",
        "remotes",
        "removal",
        "relay",
        "reload",
        "unmount",
        "uni",
        "stall",
    ] {
        let m = usage_error(typed);
        for destructive in DESTRUCTIVE_COMMANDS {
            assert!(
                !m.contains(&format!("`{destructive}`")),
                "{typed} must not suggest {destructive}: {m}"
            );
        }
    }
    // One slip still finds it.
    for (typed, wanted) in [
        ("unistall", "uninstall"),
        ("uninstal", "uninstall"),
        ("uninstalll", "uninstall"),
        ("remov", "remove"),
        ("remvoe", "remove"),
        ("cleaup", "cleanup"),
        ("relase", "release"),
    ] {
        let m = usage_error(typed);
        assert!(
            m.contains(&format!("Did you mean `{wanted}`?")),
            "{typed}: {m}"
        );
    }
}

#[test]
fn no_two_edit_slip_of_a_destructive_command_suggests_it() {
    // Every way to drop two letters from each destructive name: never a suggestion for it.
    for name in DESTRUCTIVE_COMMANDS {
        let chars: Vec<char> = name.chars().collect();
        for i in 0..chars.len() {
            for j in (i + 1)..chars.len() {
                let typed: String = chars
                    .iter()
                    .enumerate()
                    .filter(|(k, _)| *k != i && *k != j)
                    .map(|(_, c)| *c)
                    .collect();
                assert!(
                    !did_you_mean(&typed).contains(&format!("`{name}`")),
                    "{typed} suggests {name}"
                );
            }
        }
    }
}

#[test]
fn a_short_word_gets_a_guess_for_one_slip_only() {
    // `stop` is not a slip of `setup`; a swapped pair still is one slip.
    assert_eq!(did_you_mean("stop"), "");
    assert_eq!(did_you_mean("pasue"), " Did you mean `pause`?");
    assert_eq!(did_you_mean("stauts"), " Did you mean `status`?");
}

#[test]
fn a_command_that_is_nothing_like_one_gets_no_guess() {
    for typed in ["frobnicate", "x", "ab", "nope", "statusquo-ante"] {
        let m = usage_error(typed);
        assert_eq!(m, format!("Unknown command `{typed}`."), "{typed}");
    }
}

#[test]
fn every_name_in_the_hint_list_is_a_real_command() {
    // Guards the list against drifting from `parse`: a real command never reads "Unknown".
    for name in COMMAND_NAMES {
        if let Err(CliError::Usage(m)) = p(&[name]) {
            assert!(!m.starts_with("Unknown command"), "{name}: {m}");
        }
    }
}

#[test]
fn help_and_version_win() {
    assert_eq!(p(&["--help"]).unwrap().command, Command::Help);
    assert_eq!(p(&["status", "-V"]).unwrap().command, Command::Version);
}

#[test]
fn release_purge_and_yes() {
    assert_eq!(
        p(&["release", "--purge", "--yes", "acme"]).unwrap().command,
        Command::Release {
            repo: Some("acme".into()),
            purge: true,
            yes: true
        }
    );
    assert_eq!(
        p(&["release"]).unwrap().command,
        Command::Release {
            repo: None,
            purge: false,
            yes: false
        }
    );
    // --yes alone would be a silent no-op; refuse it.
    assert!(p(&["release", "--yes"]).is_err());
    assert!(p(&["pause", "--purge"]).is_err());
}

#[test]
fn shim_install_needs_a_directory() {
    assert_eq!(
        p(&["shim", "install", "--dir", "/d"]).unwrap().command,
        Command::ShimInstall {
            dir: "/d".into(),
            shim: None
        }
    );
    let err = p(&["shim", "install"]).unwrap_err().human();
    assert!(err.contains("--dir"), "{err}");
    assert!(p(&["shim"]).is_err());
    assert!(p(&["shim", "uninstall", "--dir", "/d"]).is_err());
    assert!(p(&["shim", "install", "--dir"]).is_err());
}

#[test]
fn service_subcommands() {
    assert_eq!(
        p(&["service", "start"]).unwrap().command,
        Command::ServiceStart {
            dir: None,
            daemon: None
        }
    );
    assert_eq!(
        p(&["service", "stop", "--dir", "/s"]).unwrap().command,
        Command::ServiceStop {
            dir: Some("/s".into())
        }
    );
    assert_eq!(
        p(&["service", "install", "--dir", "/s", "--daemon", "/d"])
            .unwrap()
            .command,
        Command::ServiceInstall {
            dir: Some("/s".into()),
            daemon: Some("/d".into())
        }
    );
    assert_eq!(
        p(&["service", "uninstall"]).unwrap().command,
        Command::ServiceUninstall { dir: None }
    );
    assert_eq!(
        p(&["service", "status", "--dir", "/s"]).unwrap().command,
        Command::ServiceStatus {
            dir: Some("/s".into())
        }
    );
    assert!(p(&["service", "uninstall", "--daemon", "/x"]).is_err());
    assert!(p(&["service", "status", "--daemon", "/x"]).is_err());
    assert!(p(&["service"]).is_err());
    assert!(p(&["service", "restart"]).is_err());
    assert!(p(&["service", "stop", "--daemon", "/x"]).is_err());
    assert!(p(&["status", "--dir", "/x"]).is_err());
}

#[test]
fn app_login_subcommands() {
    assert_eq!(
        p(&["app", "install-login"]).unwrap().command,
        Command::AppInstallLogin
    );
    assert_eq!(
        p(&["app", "uninstall-login"]).unwrap().command,
        Command::AppUninstallLogin
    );
    assert!(p(&["app"]).is_err());
    assert!(p(&["app", "install"]).is_err());
    assert!(p(&["app", "install-login", "--dir", "/x"]).is_err());
}

#[test]
fn launchers_list_and_verify() {
    assert_eq!(
        p(&["launchers", "list"]).unwrap().command,
        Command::LaunchersList { all: false }
    );
    assert_eq!(
        p(&["launchers", "list", "--all", "--json"])
            .unwrap()
            .command,
        Command::LaunchersList { all: true }
    );
    assert_eq!(
        p(&["launchers", "verify", "claude_cli"]).unwrap().command,
        Command::LaunchersVerify {
            name: "claude_cli".into()
        }
    );
    assert!(p(&["launchers"]).is_err());
    assert!(p(&["launchers", "verify"]).is_err());
    assert!(p(&["launchers", "verify", "a", "b"]).is_err());
    assert!(p(&["launchers", "verify", "all", "--all"]).is_err());
    assert_eq!(
        p(&[
            "launchers",
            "setup",
            "claude_desktop",
            "--dry-run",
            "--json"
        ])
        .unwrap()
        .command,
        Command::LaunchersSetup {
            name: "claude_desktop".into(),
            dry_run: true,
            yes: false,
            add_path_line: false,
            shell: None,
        }
    );
    assert_eq!(
        p(&[
            "launchers",
            "setup",
            "orchestrator",
            "--yes",
            "--add-path-line",
            "--shell",
            "fish"
        ])
        .unwrap()
        .command,
        Command::LaunchersSetup {
            name: "orchestrator".into(),
            dry_run: false,
            yes: true,
            add_path_line: true,
            shell: Some("fish".into()),
        }
    );
    assert_eq!(
        p(&["launchers", "undo", "all", "--yes"]).unwrap().command,
        Command::LaunchersUndo {
            name: "all".into(),
            dry_run: false,
            yes: true,
            expect_remove_line: None,
        }
    );
    assert_eq!(
        p(&["launchers", "undo", "x", "--yes", "--expect-line", "keep"])
            .unwrap()
            .command,
        Command::LaunchersUndo {
            name: "x".into(),
            dry_run: false,
            yes: true,
            expect_remove_line: Some(false),
        }
    );
    assert!(p(&["launchers", "undo", "x", "--expect-line", "maybe"]).is_err());
    assert!(p(&["launchers", "setup", "x", "--expect-line", "keep"]).is_err());
    // Only the two PATH-line options of setup apply, and only to `launchers setup`.
    assert!(p(&["launchers", "setup", "x", "--login-app"]).is_err());
    assert!(p(&["launchers", "setup", "x", "--add-path-line", "--rollback"]).is_err());
    assert!(p(&["launchers", "setup", "x", "--shell", "tcsh"]).is_err());
    assert!(p(&["launchers", "setup", "x", "--all"]).is_err());
    assert!(p(&["launchers", "setup"]).is_err());
    assert!(p(&["launchers", "undo", "x", "--add-path-line"]).is_err());
    assert!(p(&["launchers", "verify", "x", "--add-path-line"]).is_err());
    assert!(p(&["status", "--add-path-line"]).is_err());
    // Slice 2 builds Set up and Undo (this replaces slice 1's "not parsed yet" check on
    // purpose): both parse, and both need a name.
    for sub in ["setup", "undo"] {
        assert!(p(&["launchers", sub, "claude_cli"]).is_ok(), "{sub}");
        assert!(p(&["launchers", sub]).is_err(), "{sub}");
    }
    assert!(p(&["status", "--all"]).is_err());
}

#[test]
fn shell_doctor_is_a_separate_opt_in() {
    assert!(p(&["doctor", "--shells", "--json"]).is_ok());
    assert!(p(&["doctor", "--shells", "--shell-plan"]).is_err());
    assert!(p(&["doctor", "--shells", "--apply-shell-plan", &"a".repeat(64)]).is_err());
    assert!(p(&["--shells", "doctor", "--probe-shell", "zsh"]).is_ok());
    for args in [
        &["doctor", "--probe-shell", "zsh"][..],
        &["doctor", "--shells", "--probe-shell", "/tmp/zsh"],
        &["doctor", "--shells", "--probe-shell", "tcsh"],
        &[
            "doctor",
            "--shells",
            "--probe-shell",
            "bash",
            "--probe-shell",
            "fish",
        ],
        &["doctor", "--shells", "--shells"],
        &["doctor", "--shells", "all"],
        &["doctor", "--shells", "--yes"],
        &["setup", "--shells"],
        &["setup", "--shells", "all", "--probe-shell", "zsh"],
        &["status", "--shells"],
    ] {
        assert!(p(args).is_err(), "{args:?}");
    }
}

#[test]
fn doctor_and_coverage() {
    assert_eq!(
        p(&["doctor"]).unwrap().command,
        Command::Doctor { shim_dir: None }
    );
    assert_eq!(
        p(&["doctor", "--shim-dir", "/d"]).unwrap().command,
        Command::Doctor {
            shim_dir: Some("/d".into())
        }
    );
    assert_eq!(p(&["coverage"]).unwrap().command, Command::Coverage);
    assert!(p(&["coverage", "x"]).is_err());
}

#[test]
fn keep_app_is_a_setup_flag_and_is_refused_on_any_other_command() {
    // #435: the app that starts setup itself must not be asked to quit.
    let flags = setup_flags(&["setup", "--keep-app"]);
    assert!(flags.keep_app);
    let flags = setup_flags(&["setup"]);
    assert!(!flags.keep_app, "off unless it is given");
    let err = p(&["status", "--keep-app"]).unwrap_err().human();
    assert!(
        err.contains("`--keep-app` does not apply to `status`"),
        "{err}"
    );
}

#[test]
fn only_names_setup_steps_and_is_refused_where_it_does_not_apply() {
    // #430: the app runs one step at a time.
    let flags = setup_flags(&["setup", "--only", "manifest", "--only", "shim", "--json"]);
    assert_eq!(flags.only, ["manifest", "shim"]);
    let flags = setup_flags(&["setup"]);
    assert!(flags.only.is_empty(), "every step unless it is given");
    assert!(p(&["setup", "--only"]).is_err(), "needs a name");
    assert!(p(&["setup", "--only", "shim", "--rollback"]).is_err());
    assert!(p(&["status", "--only", "shim"])
        .unwrap_err()
        .human()
        .contains("`--only` does not apply to `status`"));
    assert!(p(&["launchers", "setup", "x", "--only", "shim"]).is_err());
}

#[test]
fn the_909_finish_flags_take_only_what_finishing_an_update_needs() {
    // What the app runs.
    let Command::Setup {
        flags,
        yes,
        dry_run,
    } = p(&[
        "setup",
        "--yes",
        "--keep-app",
        "--upgrade-only",
        "--events",
        "--app",
        "/A.app",
        "--json",
    ])
    .unwrap()
    .command
    else {
        panic!("not `setup`");
    };
    assert!(flags.upgrade_only && flags.events && flags.keep_app && yes && !dry_run);
    assert!(!flags.release_hold);
    // Update now, and a Git the person picked.
    let flags = setup_flags(&[
        "setup",
        "--yes",
        "--upgrade-only",
        "--release-hold",
        "--git",
        "/usr/bin/git",
    ]);
    assert!(flags.release_hold && flags.git.is_some());
    // Nothing else goes with --upgrade-only.
    for extra in [
        &["--dry-run"][..],
        &["--rollback"],
        &["--restore-state"],
        &["--retire-rollback"],
        &["--add-path-line"],
        &["--shell", "zsh"],
        &["--login-service"],
        &["--login-app"],
        &["--no-service"],
        &["--repo", "/r"],
        &["--self-test"],
        &["--only", "shim"],
        &["--from", "/x"],
    ] {
        let mut args = vec!["setup", "--yes", "--upgrade-only"];
        args.extend_from_slice(extra);
        let err = p(&args).unwrap_err().human();
        assert!(
            err.contains("does not go with `--upgrade-only`") || err.contains("only with"),
            "{extra:?}: {err}"
        );
    }
    assert!(p(&["setup", "--yes", "--release-hold"])
        .unwrap_err()
        .human()
        .contains("`--release-hold` goes only with `--upgrade-only`"));
    for args in [
        &["setup", "--events", "--dry-run"][..],
        &["setup", "--events", "--rollback", "--yes"],
        &["setup", "--events", "--retire-rollback", "--yes"],
    ] {
        assert!(
            p(args).unwrap_err().human().contains("`--events`"),
            "{args:?}"
        );
    }
    // Go back from the app: --rollback --keep-app.
    let flags = setup_flags(&["setup", "--rollback", "--keep-app", "--yes"]);
    assert!(flags.rollback && flags.keep_app);
    for flag in ["--upgrade-only", "--events", "--release-hold"] {
        assert!(p(&["status", flag])
            .unwrap_err()
            .human()
            .contains(&format!("`{flag}` does not apply to `status`")));
    }
}

#[test]
fn retire_rollback_goes_only_where_it_means_something() {
    let Command::Setup { flags, dry_run, .. } = p(&["setup", "--retire-rollback", "--dry-run"])
        .unwrap()
        .command
    else {
        panic!("not `setup`");
    };
    assert!(flags.retire_rollback && dry_run);
    for other in [
        &["setup", "--retire-rollback", "--rollback"][..],
        &["setup", "--retire-rollback", "--add-path-line"],
        &["setup", "--retire-rollback", "--repo", "/r"],
        &["setup", "--retire-rollback", "--only", "shim"],
    ] {
        let err = p(other).unwrap_err().human();
        assert!(err.contains("--retire-rollback"), "{other:?}: {err}");
    }
    for name in ["status", "uninstall"] {
        let err = p(&[name, "--retire-rollback"]).unwrap_err().human();
        assert!(err.contains("does not apply"), "{err}");
    }
}

#[test]
fn restore_state_goes_only_with_rollback() {
    // #513: putting the saved state back is the person's choice, made with --rollback.
    let flags = setup_flags(&["setup", "--rollback", "--restore-state"]);
    assert!(flags.rollback && flags.restore_state);
    let err = p(&["setup", "--restore-state"]).unwrap_err().human();
    assert!(
        err.contains("--restore-state") && err.contains("--rollback"),
        "{err}"
    );
    let err = p(&["status", "--restore-state"]).unwrap_err().human();
    assert!(err.contains("does not apply to `status`"), "{err}");
}

#[test]
fn trust_takes_only_paths() {
    assert_eq!(
        p(&["trust"]).unwrap().command,
        Command::Trust { paths: false }
    );
    assert_eq!(
        p(&["trust", "--paths"]).unwrap().command,
        Command::Trust { paths: true }
    );
    assert!(p(&["trust", "x"]).is_err());
    assert!(p(&["trust", "--yes"]).is_err());
    assert!(p(&["status", "--paths"]).is_err());
}

#[test]
fn deps_status() {
    assert_eq!(
        p(&["deps", "status"]).unwrap().command,
        Command::DepsStatus { path: None }
    );
    assert_eq!(
        p(&["deps", "status", "/r", "--json"]).unwrap().command,
        Command::DepsStatus {
            path: Some("/r".into())
        }
    );
    assert!(p(&["deps"]).is_err());
    assert!(p(&["deps", "remove"]).is_err());
    assert!(p(&["deps", "status", "a", "b"]).is_err());
    assert!(p(&["deps", "status", "--purge"]).is_err());
}
