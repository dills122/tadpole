//! Synthetic launcher replays, not live application probes. See docs/launcher-check.md.
//! A successful exit alone misses both PATH bypasses and silent delegation.
use super::*;

const DETACHED: &[&str] = &["worktree", "add", "--detach", "../wt", "{head}"];
const AO: &[&str] = &[
    "-C", "repo", "worktree", "add", "-b", "task", "../wt", "existing",
];

fn parity(twin: &Twin, cwd: &str, args: &[&str], vars: &[(&str, &str)]) {
    let vars: Vec<_> = vars.iter().map(|(k, v)| (*k, OsString::from(v))).collect();
    let env: Vec<_> = vars.iter().map(|(k, v)| (*k, v)).collect();
    let (shim, plain) = twin.run_both(cwd, args, &env);
    assert_eq!(plain.code, Some(0), "{args:?}: {plain:?}");
    assert_eq!(shim, plain, "{args:?}");
    twin.assert_same_state("wt", &args.join(" "));
}

fn replay(cwd: &str, args: &[&str], vars: &[(&str, &str)]) -> Twin {
    let twin = Twin::new();
    twin.enable();
    parity(&twin, cwd, args, vars);
    twin
}

// Active expected failures: pin the exact reason and absence of ownership.
// A different miss (including never reaching the shim) must fail CI.
fn expected_miss(twin: &Twin, issue: &str, reason: &str) {
    assert_not_ours(&twin.shim, "wt", issue);
    let events = twin.shim.spool();
    assert_eq!(events.len(), 1, "{issue}: {events:?}");
    let field = match str_of(&events[0], "kind") {
        "delegated" => "reason",
        "declined" => "why",
        _ => panic!("{issue}: {events:?}"),
    };
    assert_eq!(str_of(&events[0], field), reason, "{issue}");
}

const CODEX_CONFIG: [(&str, &str); 5] = [
    ("GIT_CONFIG_COUNT", "2"),
    ("GIT_CONFIG_KEY_0", "credential.https://host.invalid.helper"),
    ("GIT_CONFIG_VALUE_0", ""),
    ("GIT_CONFIG_KEY_1", "http.https://host.invalid.extraHeader"),
    ("GIT_CONFIG_VALUE_1", "X-Fixture: synthetic"),
];
const CODEX_ADD: &[&str] = &[
    "-c",
    "safe.bareRepository=explicit",
    "-c",
    "core.fsmonitor=false",
    "worktree",
    "add",
    "--detach",
    "../wt",
    "{head}",
];

#[test]
fn codex_desktop_url_config_allows_managed_creation() {
    let twin = replay("repo", CODEX_ADD, &CODEX_CONFIG);
    assert_managed(&twin.shim, "wt", "#877");
}

#[test]
fn codex_desktop_disabled_hooks_allow_managed_creation() {
    let disabled = [&["-c", "core.hooksPath=/dev/null"][..], CODEX_ADD].concat();
    let twin = replay("repo", &disabled, &CODEX_CONFIG);
    assert_managed(&twin.shim, "wt", "#891");
}

#[test]
fn codex_desktop_rc2_config_allows_managed_creation() {
    let config = codex_desktop_config();
    let vars: Vec<_> = config
        .iter()
        .map(|(k, v)| (k.as_str(), v.to_str().unwrap()))
        .collect();
    let twin = replay("repo", CODEX_ADD, &vars);
    assert_managed(&twin.shim, "wt", "#890");
}

#[test]
fn codex_desktop_worktree_config_preserves_the_callers_settings() {
    let config = codex_desktop_config();
    let vars: Vec<_> = config.iter().map(|(k, v)| (k.as_str(), v)).collect();
    let args = [&["-c", "core.hooksPath=/dev/null"][..], CODEX_ADD].concat();
    for cwd in ["repo", "linked"] {
        let twin = Twin::new();
        twin.enable();
        for side in [&twin.plain, &twin.shim] {
            side.git(&["config", "extensions.worktreeConfig", "true"]);
            side.git(&["worktree", "add", "-qd", "../linked", "HEAD"]);
            for name in ["repo", "linked"] {
                side.git_in(
                    &side.root.join(name),
                    &["config", "--worktree", "test.source", name],
                );
            }
            put_hook(
                side,
                ".git/hooks",
                "post-index-change",
                &format!("#!/bin/sh\necho ran >> '{}/ran'\n", side.root.display()),
            );
        }
        check_desktop_children(&twin.shim);
        fs::write(twin.shim.common().join("tadpole/deps-share"), "auto\n").unwrap();
        let (shim, plain) = twin.run_both(cwd, &args, &vars);
        assert_eq!(plain.code, Some(0), "{plain:?}");
        assert_eq!(shim, plain);
        assert!(!twin.shim.root.join("missing-flags").exists());
        let calls = fs::read_to_string(twin.shim.root.join("checked")).unwrap();
        assert_eq!(calls.lines().last(), Some("worktree"), "{calls}");
        for side in [&twin.plain, &twin.shim] {
            assert!(!side.root.join("ran").exists());
            let copied = side.git_in(
                &side.root.join("wt"),
                &["config", "--worktree", "test.source"],
            );
            assert_eq!(copied.stdout.trim(), cwd);
        }
        // Snapshot runs status without the opt-out, so check the marker first.
        twin.assert_same_state("wt", "#904");
        assert_managed(&twin.shim, "wt", "#904");
    }
}

#[test]
fn codex_desktop_worktree_config_checks_every_admin_directory() {
    let args = [&["-c", "core.hooksPath=/dev/null"][..], CODEX_ADD].concat();
    for (admin, contents) in [
        ("", "[core]\n hooksPath = /dev/null\n"),
        ("worktrees/linked", "[CoRe]\n FsMonitor = false\n"),
        (
            "worktrees/linked",
            "[hook \"example\"]\n event = post-index-change\n",
        ),
        ("worktrees/other", "[core]\n hooksPath = hidden\n"),
        (
            "worktrees/other",
            "[includeIf \"onbranch:missing\"]\n path = missing\n",
        ),
        ("worktrees/other", "[include]\n path = missing\n"),
        ("worktrees/other", "[invalid\n"),
        ("worktrees/other", "dangling symlink"),
        ("worktrees/other", "unreadable"),
    ] {
        let twin = Twin::new();
        twin.enable();
        for side in [&twin.plain, &twin.shim] {
            side.git(&["config", "extensions.worktreeConfig", "true"]);
            side.git(&["worktree", "add", "-qd", "../linked", "HEAD"]);
            side.git(&["worktree", "add", "-qd", "../other", "HEAD"]);
            let file = side.common().join(admin).join("config.worktree");
            if contents == "dangling symlink" {
                symlink("missing", file).unwrap();
            } else if contents == "unreadable" {
                fs::write(&file, "[test]\n source = private\n").unwrap();
                fs::set_permissions(file, fs::Permissions::from_mode(0o000)).unwrap();
            } else {
                fs::write(file, contents).unwrap();
            }
        }
        parity(&twin, "repo", &args, &CODEX_CONFIG);
        expected_miss(&twin, contents, "hooks_unresolved");
    }
}

#[test]
fn codex_http_settings_on_an_unrelated_host_still_decline() {
    // The original placeholder host deliberately falls outside #890's exact scopes.
    let other_host = [
        ("GIT_CONFIG_COUNT", "4"),
        CODEX_CONFIG[1],
        CODEX_CONFIG[2],
        CODEX_CONFIG[3],
        CODEX_CONFIG[4],
        (
            "GIT_CONFIG_KEY_2",
            "http.https://host.invalid.proactiveAuth",
        ),
        ("GIT_CONFIG_VALUE_2", "basic"),
        (
            "GIT_CONFIG_KEY_3",
            "http.https://host.invalid.followRedirects",
        ),
        ("GIT_CONFIG_VALUE_3", "initial"),
    ];
    let twin = replay("repo", CODEX_ADD, &other_host);
    expected_miss(&twin, "#890", "injected_config_not_allowed");
}

#[test]
fn codex_cli_defers_population() {
    // Codex worktree/src/git.rs at 9f2d2897. With no configured filters,
    // it still sends a zero count. With a driver it disables all four keys.
    let cli = [
        "-c",
        "safe.bareRepository=explicit",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.fsmonitor=",
        "-c",
        "attr.tree=",
        "-c",
        "core.attributesFile=",
        "worktree",
        "add",
        "--detach",
        "--no-checkout",
        "../wt",
        "{head}",
    ];
    let env = [("GIT_CONFIG_COUNT", "0"), ("GIT_LFS_SKIP_SMUDGE", "1")];
    let twin = replay("repo", &cli, &env);
    expected_miss(&twin, "#898", "no_checkout_flag");
    assert!(!twin.shim.root.join("wt/a.txt").exists());
    parity(
        &twin,
        "wt",
        &[
            "--work-tree=.",
            "reset",
            "--hard",
            "--no-recurse-submodules",
            "{head}",
        ],
        &env,
    );
    assert!(twin.shim.root.join("wt/a.txt").is_file());

    let filters = [
        ("GIT_LFS_SKIP_SMUDGE", "1"),
        ("GIT_CONFIG_COUNT", "4"),
        ("GIT_CONFIG_KEY_0", "filter.fixture.process"),
        ("GIT_CONFIG_VALUE_0", ""),
        ("GIT_CONFIG_KEY_1", "filter.fixture.clean"),
        ("GIT_CONFIG_VALUE_1", ""),
        ("GIT_CONFIG_KEY_2", "filter.fixture.smudge"),
        ("GIT_CONFIG_VALUE_2", ""),
        ("GIT_CONFIG_KEY_3", "filter.fixture.required"),
        ("GIT_CONFIG_VALUE_3", "false"),
    ];
    // Config rejection precedes --no-checkout. Do not relax this refusal.
    expected_miss(
        &replay("repo", &cli, &filters),
        "Codex filter overrides",
        "injected_config_not_allowed",
    );
}

#[test]
fn opencode_defers_population() {
    for args in [
        &[
            "worktree",
            "add",
            "--no-checkout",
            "-b",
            "opencode/task",
            "../wt",
        ][..],
        &[
            "worktree",
            "add",
            "--no-checkout",
            "--detach",
            "../wt",
            "HEAD",
        ],
    ] {
        let twin = replay("repo", args, &[]);
        expected_miss(&twin, "#898", "no_checkout_flag");
        assert!(!twin.shim.root.join("wt/a.txt").exists());
        parity(&twin, "wt", &["reset", "--hard"], &[]);
        assert!(twin.shim.root.join("wt/a.txt").is_file());
    }
}

#[test]
fn orchestrator_add_with_worktree_config_stays_managed() {
    for with_monitor_setting in [false, true] {
        let twin = Twin::new();
        twin.enable();
        for side in [&twin.plain, &twin.shim] {
            side.git(&["config", "extensions.worktreeConfig", "true"]);
            if with_monitor_setting {
                // Even a disabled monitor makes the /dev/null shortcut delegate
                // (#904). An ordinary add must not inherit that restriction.
                side.git(&["config", "--worktree", "core.fsmonitor", "false"]);
            }
        }
        parity(&twin, ".", AO, &[]);
        assert_managed(&twin.shim, "wt", "Orchestrator with worktreeConfig");
    }
}

#[test]
fn launcher_add_forms() {
    let twin = replay(".", AO, &[]);
    assert_managed(&twin.shim, "wt", "Orchestrator");
    let twin = replay("repo", DETACHED, &[]);
    assert_managed(&twin.shim, "wt", "Cursor reported detached form");
    let twin = replay(
        "repo",
        &["worktree", "add", "-b", "topic", "../wt", "HEAD"],
        &[],
    );
    assert_managed(&twin.shim, "wt", "VS Code");
    // Only Claude CLI was observed. Desktop and custom hooks are unverified.
    let twin = replay(
        "repo",
        &[
            "-c",
            "core.fsmonitor=false",
            "-c",
            "checkout.workers=10",
            "worktree",
            "add",
            "--no-track",
            "-B",
            "worktree-probe",
            "../wt",
            "HEAD^{commit}",
        ],
        &[],
    );
    assert_managed(&twin.shim, "wt", "Claude CLI #896");
    let twin = replay(
        "repo",
        &[
            "worktree",
            "add",
            "-b",
            "topic",
            "--no-track",
            "../wt",
            "HEAD",
        ],
        &[],
    );
    assert_managed(&twin.shim, "wt", "VS Code #892");

    let cases: &[(&str, &str, &[&str])] = &[
        (
            "GitHub Desktop via shim #893",
            "unsupported_form",
            &["worktree", "add", "-b", "topic", "--", "../wt", "HEAD"],
        ),
        (
            "Codex restore #199",
            "no_checkout_flag",
            &[
                "-c",
                "core.hooksPath=/dev/null",
                "worktree",
                "add",
                "-d",
                "--no-checkout",
                "../wt",
                "{head}",
            ],
        ),
        (
            "Orchestrator #163",
            "unsupported_form",
            &["-C", ".", "worktree", "add", "../wt", "existing"],
        ),
        (
            "Orchestrator #199",
            "force_flag",
            &[
                "-C", ".", "worktree", "add", "--force", "-b", "task", "../wt", "main",
            ],
        ),
    ];
    for &(issue, reason, args) in cases {
        expected_miss(&replay("repo", args, &[]), issue, reason);
    }
}

#[test]
fn repository_selectors_and_legacy_config_stay_with_git() {
    let legacy = [("GIT_CONFIG_PARAMETERS", "'core.abbrev'='10'")];
    let twin = replay("repo", DETACHED, &legacy);
    expected_miss(&twin, "GIT_CONFIG_PARAMETERS", "redirected_environment");
    for key in ["GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR"] {
        let twin = Twin::new();
        twin.enable();
        // Git changes directories during checkout. Each selector must stay
        // absolute and refer only to its own side of the fixture.
        let run = |side: &Side, program| {
            let path = if key == "GIT_WORK_TREE" {
                side.repo()
            } else {
                side.common()
            };
            let args = ["worktree", "add", "--detach", "../wt", "HEAD"];
            side.norm_out(&side.run(
                program,
                &side.repo(),
                &args,
                &[(key, &path.into_os_string())],
            ))
        };
        let plain = run(&twin.plain, REAL_GIT);
        assert_eq!(plain.code, Some(0), "{key}: {plain:?}");
        assert_eq!(run(&twin.shim, SHIM), plain, "{key}");
        twin.assert_same_state("wt", key);
        expected_miss(&twin, key, "redirected_environment");
    }
}

#[test]
fn orchestrator_moving_base_delegates_to_the_new_commit() {
    let twin = Twin::with(&|side| {
        side.git(&["commit", "--allow-empty", "-qm", "next"]);
    });
    twin.enable();
    // #645: move the base just after the shim resolves it, before the backend
    // rechecks it. Plain Git sees the same moved branch as the final exec.
    twin.plain.git(&["branch", "-f", "existing", "main"]);
    let wrapper = wrapper_git(&twin.shim, None, "");
    fs::write(
        wrapper,
        r#"#!/bin/sh
set -e
case "$*" in
    *"rev-parse --verify --quiet --end-of-options existing^{commit}")
        /usr/bin/git "$@"
        /usr/bin/git branch -f existing main
        exit 0 ;;
esac
exec /usr/bin/git "$@"
"#,
    )
    .unwrap();
    parity(&twin, ".", AO, &[]);
    expected_miss(&twin, "#645", "start_point_moved");
}

fn shim_dir(side: &Side) -> PathBuf {
    let bin = side.home().join(".tadpole/shimbin");
    fs::create_dir_all(&bin).unwrap();
    symlink(SHIM, bin.join("git")).unwrap();
    bin
}

#[derive(Clone, Copy, Debug)]
enum Startup {
    Login,
    Inherited,
    Clean,
    Redirected,
}

// Use real shell lookup, not a direct invocation of CARGO_BIN_EXE_git.
// The only profiles we write are under the disposable HOME (setup/path_line.rs).
fn shell_add(shell: &str, startup: Startup, profile: &str, line: &str, managed: bool) {
    let twin = Twin::new();
    twin.enable();
    let side = &twin.shim;
    let bin = shim_dir(side);
    let file = side.home().join(profile);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, line).unwrap();
    let mut cmd = base_command(shell, &side.repo(), &side.home());
    cmd.env("TADPOLE_GIT_SHIM_CONFIG", side.root.join("shim.conf"))
        .env("XDG_CONFIG_HOME", side.home().join(".config"));
    let flag = match startup {
        Startup::Login => "-lc",
        Startup::Inherited => {
            cmd.env("PATH", format!("{}:/usr/bin:/bin", bin.display()));
            "-c"
        }
        Startup::Clean => "-c",
        Startup::Redirected => {
            cmd.env("ZDOTDIR", side.root.join("empty"));
            "-lc"
        }
    };
    let out = collect(
        cmd.args([flag, "git worktree add --detach ../wt HEAD"])
            .output()
            .unwrap(),
    );
    let plain = twin
        .plain
        .git(&["worktree", "add", "--detach", "../wt", "HEAD"]);
    let label = format!("{shell} {startup:?}");
    assert_eq!(side.norm_out(&out), twin.plain.norm_out(&plain), "{label}");
    twin.assert_same_state("wt", &label);
    if managed {
        assert_managed(side, "wt", &label);
    } else {
        // #766, #889: no profile line in effect means no shim hit at all.
        assert!(side.spool().is_empty(), "{label}");
        assert_not_ours(side, "wt", &label);
    }
}

#[test]
fn terminal_and_codex_shell_path_resolution() {
    let line = "export PATH=\"$HOME/.tadpole/shimbin:$HOME/.tadpole/bin:$PATH\"\n";
    for (shell, profile) in [("/bin/zsh", ".zprofile"), ("/bin/bash", ".bash_profile")] {
        shell_add(shell, Startup::Login, profile, line, true);
        shell_add(shell, Startup::Inherited, profile, line, true);
        shell_add(shell, Startup::Clean, profile, line, false);
    }
    shell_add("/bin/zsh", Startup::Redirected, ".zprofile", line, false);
}

#[test]
fn fish_reads_config_in_both_modes_when_available() {
    let Some(shell) = [
        "/opt/homebrew/bin/fish",
        "/usr/local/bin/fish",
        "/usr/bin/fish",
    ]
    .into_iter()
    .find(|p| Path::new(p).is_file()) else {
        eprintln!("fish unavailable, skipping optional shell replay");
        return;
    };
    let line =
        "fish_add_path --global --move --prepend $HOME/.tadpole/shimbin $HOME/.tadpole/bin\n";
    for mode in [Startup::Login, Startup::Clean] {
        shell_add(shell, mode, ".config/fish/config.fish", line, true);
    }
}

#[test]
fn absolute_and_bundled_git_bypass_a_shim_first_path() {
    for bundled in [false, true] {
        let twin = Twin::new();
        twin.enable();
        let side = &twin.shim;
        let bin = shim_dir(side);
        // Apple's launcher dispatches by basename.
        let embedded = side.root.join("embedded/git");
        fs::create_dir(side.root.join("embedded")).unwrap();
        symlink(REAL_GIT, &embedded).unwrap();
        let program = if bundled {
            embedded.to_str().unwrap()
        } else {
            REAL_GIT
        };
        let args = ["worktree", "add", "--detach", "../wt", "HEAD"];
        let path = format!("{}:/usr/bin:/bin", bin.display()).into();
        let out = side.run(program, &side.repo(), &args, &[("PATH", &path)]);
        assert_eq!(out, twin.plain.git(&args));
        twin.assert_same_state("wt", "#893");
        assert!(side.spool().is_empty());
        assert_not_ours(side, "wt", "#893");
    }
}

#[test]
fn standalone_checkout_and_local_clone_are_plain_git() {
    // VS Code and GitHub Desktop shapes. Generic controls for GUIs whose
    // exact commands (Claude Desktop, Xcode) have not been verified.
    for args in [
        &["checkout", "-q", "existing"][..],
        &["checkout", "--progress", "existing"],
        &["clone", "--progress", ".", "../wt"],
        &[
            "-c",
            "init.defaultBranch=main",
            "clone",
            "--recursive",
            ".",
            "../wt",
        ],
    ] {
        let twin = replay("repo", args, &[]);
        twin.assert_same_state("repo", "source checkout");
        assert!(twin.shim.spool().is_empty());
        assert_not_ours(&twin.shim, "wt", "standalone git");
    }
}
