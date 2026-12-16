//! `tadpole uninstall` (#339) through the real binary on a scratch HOME: setup, then uninstall,
//! must leave the home folder as it was except the service's own state folders. No launchd agent
//! is ever involved here (those paths are tested with a fake inside the crate): the binary would
//! otherwise talk to the real launchd.

mod support;

use std::ffi::OsStr;
use std::path::Path;

use support::{listing, tadpole_with};

struct Home {
    dir: tempfile::TempDir,
    stubs: tempfile::TempDir,
}

impl Home {
    fn new() -> Home {
        let home = Home {
            dir: tempfile::tempdir().unwrap(),
            stubs: tempfile::tempdir().unwrap(),
        };
        std::fs::write(home.path().join(".zprofile"), "# mine\nexport A=1\n").unwrap();
        support::stand_in_programs(home.stubs.path());
        home
    }
    fn path(&self) -> &Path {
        self.dir.path()
    }
    fn tadpole(&self, line: &[&str]) -> support::Run {
        tadpole_with(
            &self.path().join("none.sock"),
            line,
            Some(self.path()),
            &[("HOME", self.path().as_os_str() as &OsStr)],
            None,
        )
    }
    fn setup(&self) -> support::Run {
        let from = self.stubs.path().display().to_string();
        self.tadpole(&[
            "setup",
            "--from",
            &from,
            "--no-service",
            "--yes",
            "--add-path-line",
            "--shell",
            "zsh",
        ])
    }
}

/// What the service itself would have left in the home folder.
fn make_service_state(home: &Path) {
    let support = home.join("Library/Application Support/Tadpole");
    let logs = home.join("Library/Logs/Tadpole");
    std::fs::create_dir_all(&support).unwrap();
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(support.join("registry.db"), "registry").unwrap();
    std::fs::write(logs.join("service.log"), "log").unwrap();
}

#[test]
fn setup_then_uninstall_leaves_the_home_folder_as_it_was() {
    let home = Home::new();
    let before = listing(home.path());
    let setup = home.setup();
    assert_eq!(setup.code, 0, "{}{}", setup.stdout, setup.stderr);
    assert!(std::fs::read_to_string(home.path().join(".zprofile"))
        .unwrap()
        .contains("# added by Tadpole"));
    make_service_state(home.path());
    let state_after_setup = listing(home.path());

    let run = home.tadpole(&["uninstall", "--yes"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let mut expected = before.clone();
    // Only the service's own state folders (named in the output) are left.
    for (k, v) in &state_after_setup {
        if k.starts_with("Library") {
            expected.insert(k.clone(), v.clone());
        }
    }
    assert_eq!(listing(home.path()), expected);
    // The shell file is back to what it was, byte for byte.
    assert_eq!(
        std::fs::read_to_string(home.path().join(".zprofile")).unwrap(),
        "# mine\nexport A=1\n"
    );
    // It says what it leaves.
    for word in [
        "Application Support/Tadpole",
        "Logs/Tadpole",
        ".git/tadpole",
        "every worktree",
        "app",
    ] {
        assert!(run.stdout.contains(word), "{word}: {}", run.stdout);
    }
}

#[test]
fn a_dry_run_changes_nothing_and_a_repeat_run_has_nothing_to_do() {
    let home = Home::new();
    assert_eq!(home.setup().code, 0);
    let before = listing(home.path());
    let dry = home.tadpole(&["uninstall", "--dry-run"]);
    assert_eq!(dry.code, 0, "{}{}", dry.stdout, dry.stderr);
    assert!(
        dry.stdout.contains("dry run") && dry.stdout.contains("Nothing was changed."),
        "{}",
        dry.stdout
    );
    assert_eq!(listing(home.path()), before);

    assert_eq!(home.tadpole(&["uninstall", "--yes"]).code, 0);
    let again = home.tadpole(&["uninstall", "--yes"]);
    assert_eq!(again.code, 0, "{}{}", again.stdout, again.stderr);
    assert!(
        again.stdout.contains("Nothing to uninstall"),
        "{}",
        again.stdout
    );
}

#[test]
fn without_a_terminal_and_without_yes_nothing_runs() {
    let home = Home::new();
    assert_eq!(home.setup().code, 0);
    let before = listing(home.path());
    let run = home.tadpole(&["uninstall"]);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stderr.contains("--yes") && run.stderr.contains("Nothing was changed"),
        "{}",
        run.stderr
    );
    assert_eq!(listing(home.path()), before);
}

#[test]
fn files_that_are_not_the_ones_setup_placed_are_never_touched() {
    let home = Home::new();
    assert_eq!(home.setup().code, 0);
    // The user replaced the shim's `git` with their own program, and keeps a note beside it.
    let shimbin = home.path().join(".tadpole/shimbin");
    std::fs::write(
        shimbin.join("git"),
        "#!/bin/sh\n# the user's own git wrapper\n",
    )
    .unwrap();
    std::fs::write(shimbin.join("notes.txt"), "mine").unwrap();
    // And edited the PATH line.
    let rc = home.path().join(".zprofile");
    let edited = std::fs::read_to_string(&rc)
        .unwrap()
        .replace("# added by Tadpole", "# my own comment");
    std::fs::write(&rc, &edited).unwrap();

    let run = home.tadpole(&["uninstall", "--yes"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        std::fs::read_to_string(shimbin.join("git")).unwrap(),
        "#!/bin/sh\n# the user's own git wrapper\n"
    );
    assert_eq!(
        std::fs::read_to_string(shimbin.join("notes.txt")).unwrap(),
        "mine"
    );
    assert!(
        !shimbin.join("git-shim.conf").exists(),
        "the config setup placed, unchanged, is removed"
    );
    assert_eq!(
        std::fs::read_to_string(&rc).unwrap(),
        edited,
        "a changed line is left alone"
    );
    assert!(
        run.stdout.contains("left") && run.stdout.contains("not the file setup placed"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains("no longer in it exactly"),
        "{}",
        run.stdout
    );
    // The programs setup placed are gone; the folder with the user's files stays.
    assert!(!home.path().join(".tadpole/bin").exists());
    assert!(home.path().join(".tadpole").is_dir());
}

#[test]
fn a_placed_file_replaced_by_a_symlink_is_left_alone() {
    // #573 U02: the check is on the file itself, not what a link points at. A dotfiles
    // repository may keep an identical copy elsewhere; the link is not the file setup placed.
    let home = Home::new();
    assert_eq!(home.setup().code, 0);
    let shimbin = home.path().join(".tadpole/shimbin");
    let placed = shimbin.join("git");
    let real = home.path().join("dotfiles-git");
    std::fs::copy(&placed, &real).unwrap();
    std::fs::remove_file(&placed).unwrap();
    std::os::unix::fs::symlink(&real, &placed).unwrap();

    let run = home.tadpole(&["uninstall", "--yes"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        std::fs::symlink_metadata(&placed)
            .unwrap()
            .file_type()
            .is_symlink(),
        "the link is not setup's file, so it stays: {}",
        run.stdout
    );
    assert!(real.exists(), "nothing behind the link is touched");
}

#[test]
fn it_works_when_the_programs_were_deleted_by_hand() {
    // Run from inside the app bundle, `~/.tadpole/bin` may already be gone.
    let home = Home::new();
    assert_eq!(home.setup().code, 0);
    std::fs::remove_dir_all(home.path().join(".tadpole/bin")).unwrap();
    let run = home.tadpole(&["uninstall", "--yes"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!home.path().join(".tadpole").exists());
}

#[test]
fn purge_removes_the_state_folders_and_only_with_it() {
    let home = Home::new();
    assert_eq!(home.setup().code, 0);
    make_service_state(home.path());
    assert_eq!(home.tadpole(&["uninstall", "--yes"]).code, 0);
    assert!(home
        .path()
        .join("Library/Application Support/Tadpole/registry.db")
        .exists());
    assert!(home
        .path()
        .join("Library/Logs/Tadpole/service.log")
        .exists());
    // `--purge` finishes the job, naming the folders.
    assert_eq!(home.setup().code, 0);
    let dry = home.tadpole(&["uninstall", "--purge", "--dry-run"]);
    assert!(
        dry.stdout.contains("Application Support/Tadpole") && dry.stdout.contains("Logs/Tadpole"),
        "{}",
        dry.stdout
    );
    assert!(
        home.path()
            .join("Library/Application Support/Tadpole")
            .exists(),
        "a dry run removes nothing"
    );
    let run = home.tadpole(&["uninstall", "--purge", "--yes"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!home
        .path()
        .join("Library/Application Support/Tadpole")
        .exists());
    assert!(!home.path().join("Library/Logs/Tadpole").exists());
}

#[test]
fn an_unreadable_record_is_refused_and_nothing_is_guessed() {
    let home = Home::new();
    std::fs::create_dir_all(home.path().join(".tadpole")).unwrap();
    std::fs::write(home.path().join(".tadpole/install.json"), "{ nope").unwrap();
    let before = listing(home.path());
    let run = home.tadpole(&["uninstall", "--yes"]);
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("install.json") && run.stdout.contains("How to fix"),
        "{}",
        run.stdout
    );
    assert_eq!(listing(home.path()), before);
}

#[test]
fn options_and_help() {
    let home = Home::new();
    for line in [
        &["uninstall", "extra"][..],
        &["uninstall", "--shell", "zsh"],
        &["status", "--dry-run"],
    ] {
        assert_eq!(home.tadpole(line).code, 2, "{line:?}");
    }
    let help = home.tadpole(&["uninstall", "--help"]);
    for word in ["Writes:", "Refuses:", "--purge", "--dry-run", "leaves"] {
        assert!(help.stdout.contains(word), "{word}: {}", help.stdout);
    }
}

#[test]
fn setup_help_points_at_the_uninstall_command_that_now_exists() {
    // Review of #424: the help said `tadpole uninstall` was "not in this build yet".
    let home = Home::new();
    let help = home.tadpole(&["setup", "--help"]);
    assert_eq!(help.code, 0);
    assert!(
        help.stdout.contains("Undo: `tadpole uninstall`."),
        "{}",
        help.stdout
    );
    assert!(
        !help.stdout.contains("not in this build"),
        "{}",
        help.stdout
    );
}

#[test]
fn for_bash_setup_then_uninstall_never_leaves_a_startup_file_that_hides_another() {
    // #516: a bash login shell reads only the first of ~/.bash_profile, ~/.bash_login and
    // ~/.profile. Setup must not create ~/.bash_profile next to a ~/.profile, and a
    // ~/.bash_profile it did create must not outlive uninstall.
    for existing in [Some(".profile"), None] {
        let home = tempfile::tempdir().unwrap();
        let stubs = tempfile::tempdir().unwrap();
        support::stand_in_programs(stubs.path());
        if let Some(name) = existing {
            std::fs::write(home.path().join(name), "export PATH=/opt/foo/bin:$PATH\n").unwrap();
        }
        let before = listing(home.path());
        let run = |line: &[&str]| {
            tadpole_with(
                &home.path().join("none.sock"),
                line,
                Some(home.path()),
                &[("HOME", home.path().as_os_str() as &OsStr)],
                None,
            )
        };
        let from = stubs.path().display().to_string();
        let setup = run(&[
            "setup",
            "--from",
            &from,
            "--no-service",
            "--yes",
            "--add-path-line",
            "--shell",
            "bash",
        ]);
        assert_eq!(
            setup.code, 0,
            "{existing:?}: {}{}",
            setup.stdout, setup.stderr
        );
        if let Some(name) = existing {
            assert!(
                !home.path().join(".bash_profile").exists(),
                "{existing:?}: ~/.bash_profile would hide ~/{name}"
            );
        }
        let gone = run(&["uninstall", "--yes"]);
        assert_eq!(gone.code, 0, "{existing:?}: {}{}", gone.stdout, gone.stderr);
        assert_eq!(
            listing(home.path()),
            before,
            "{existing:?}: {}",
            gone.stdout
        );
    }
}

#[test]
fn purge_preview_names_a_repository_enrolled_outside_setup() {
    let home = Home::new();
    assert_eq!(home.setup().code, 0);
    let daemon = support::Daemon::start();
    let cli = |args: &[&str]| {
        tadpole_with(
            &daemon.socket,
            args,
            Some(home.path()),
            &[("HOME", home.path().as_os_str())],
            None,
        )
    };
    let mut fresh = support::golden("repos.enroll.response")["result"].clone();
    fresh["already_enrolled"] = serde_json::json!(false);
    fresh["repo"]["primary_path"] = serde_json::json!(home.path().canonicalize().unwrap());
    fresh["repo"]["common_dir"] =
        serde_json::json!(home.path().canonicalize().unwrap().join(".git"));
    daemon.override_result("repos.enroll", fresh);
    let enrolled = cli(&["enroll", ".", "--json"]);
    assert_eq!(enrolled.code, 0, "{}", enrolled.stderr);
    let doc = enrolled.json();
    let repo = &doc["repo"];
    daemon.override_result("repos.list", serde_json::json!({"repos":[repo]}));
    let dry = cli(&["uninstall", "--purge", "--dry-run"]);
    assert_eq!(dry.code, 0, "{}", dry.stderr);
    assert!(
        dry.stdout.contains(repo["primary_path"].as_str().unwrap()),
        "{}",
        dry.stdout
    );
    assert!(
        dry.stdout.contains(&format!(
            "tadpole release --purge {}",
            repo["id"].as_str().unwrap()
        )),
        "{}",
        dry.stdout
    );
    assert!(!daemon.seen_methods().iter().any(|m| m == "repos.remove"));
}

/// #889: an Orchestrator agent session sets ZDOTDIR to a runtime folder whose `.zprofile`
/// sources `~/.zprofile`. From such a session ordinary doctor must not call the recorded
/// zsh line redirected, `doctor --shells` still names ZDOTDIR, and uninstall removes the
/// exact line.
#[test]
fn a_zdotdir_session_does_not_flag_or_block_the_recorded_zsh_line() {
    let home = Home::new();
    let h = home.path();
    let before = std::fs::read(h.join(".zprofile")).unwrap();
    let setup = home.setup();
    assert_eq!(setup.code, 0, "{}{}", setup.stdout, setup.stderr);
    assert_ne!(std::fs::read(h.join(".zprofile")).unwrap(), before);
    let runtime = h.join("runtime/login-shell");
    std::fs::create_dir_all(&runtime).unwrap();
    std::fs::write(
        runtime.join(".zprofile"),
        "_ao_zdotdir=\"$ZDOTDIR\"\nZDOTDIR=\"${AO_USER_ZDOTDIR:-$HOME}\"\n[[ -r \"$ZDOTDIR/.zprofile\" ]] && source \"$ZDOTDIR/.zprofile\"\nZDOTDIR=\"$_ao_zdotdir\"\n",
    )
    .unwrap();
    let in_session = |line: &[&str]| {
        tadpole_with(
            &h.join("none.sock"),
            line,
            Some(h),
            &[
                ("HOME", h.as_os_str() as &OsStr),
                ("ZDOTDIR", runtime.as_os_str()),
            ],
            None,
        )
    };
    let doctor = in_session(&["doctor"]);
    let text = format!("{}{}", doctor.stdout, doctor.stderr);
    assert!(!text.contains("Redirected"), "{text}");
    assert!(!text.contains("zsh PATH line"), "{text}");
    let shells = in_session(&["doctor", "--shells"]);
    assert!(
        format!("{}{}", shells.stdout, shells.stderr).contains("ZDOTDIR"),
        "{}{}",
        shells.stdout,
        shells.stderr
    );
    let dry = in_session(&["uninstall", "--dry-run"]);
    assert_eq!(dry.code, 0, "{}{}", dry.stdout, dry.stderr);
    assert!(!dry.stdout.contains("manual review"), "{}", dry.stdout);
    let out = in_session(&["uninstall", "--yes"]);
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    assert_eq!(std::fs::read(h.join(".zprofile")).unwrap(), before);
}

/// #876: after an update from alpha.3 the fish line is recorded as `legacy`, and config.fish
/// also holds an older `# tadpole-shim` line. That file needs review, but Tadpole never removes
/// a line it cannot prove it wrote, so uninstall reports it with a manual step and still
/// removes the zsh line it wrote, byte for byte.
#[test]
fn an_unproven_fish_line_is_left_with_a_manual_step_and_does_not_block_uninstall() {
    let home = Home::new();
    let h = home.path();
    support::executable(
        &home.stubs.path().join("tadpole"),
        "#!/bin/sh\n# Tadpole:install.json:shell-records:v2\n",
    );
    let from = home.stubs.path().display().to_string();
    let fish = h.join(".config/fish/config.fish");
    std::fs::create_dir_all(fish.parent().unwrap()).unwrap();
    std::fs::write(&fish, "set -x EDITOR vi\n").unwrap();
    let fish_setup = home.tadpole(&[
        "setup",
        "--from",
        &from,
        "--no-service",
        "--yes",
        "--add-path-line",
        "--shell",
        "fish",
    ]);
    assert_eq!(
        fish_setup.code, 0,
        "{}{}",
        fish_setup.stdout, fish_setup.stderr
    );
    // An older install's own line, as on the owner's Mac.
    let mut body = std::fs::read_to_string(&fish).unwrap();
    body.insert_str(
        0,
        "fish_add_path --prepend $HOME/.tadpole/shimbin # tadpole-shim\n",
    );
    std::fs::write(&fish, &body).unwrap();
    let fish_before = std::fs::read(&fish).unwrap();
    let zsh_before = std::fs::read(h.join(".zprofile")).unwrap();
    let plan = |extra: &[&str]| {
        let mut line = vec!["setup", "--shell-plan", "--shell", "zsh", "--json"];
        line.extend_from_slice(extra);
        home.tadpole(&line)
    };
    let preview = plan(&["--dry-run"]);
    assert_eq!(preview.code, 0, "{}{}", preview.stdout, preview.stderr);
    let doc: serde_json::Value = serde_json::from_str(&preview.stdout).unwrap();
    let fp = doc["shell_plan"]["fingerprint"]
        .as_str()
        .unwrap()
        .to_owned();
    let applied = plan(&["--apply-shell-plan", &fp]);
    assert_eq!(applied.code, 0, "{}{}", applied.stdout, applied.stderr);
    assert_ne!(std::fs::read(h.join(".zprofile")).unwrap(), zsh_before);
    let record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(h.join(".tadpole/install.json")).unwrap()).unwrap();
    assert_eq!(
        record["shell_records"]["lines"][fish.display().to_string()]["origin"],
        "legacy"
    );
    // Before #876's fix: "Cannot uninstall. Review …/config.fish first. Review existing
    // Tadpole references. Nothing was changed."
    let dry = home.tadpole(&["uninstall", "--dry-run"]);
    assert_eq!(dry.code, 0, "{}{}", dry.stdout, dry.stderr);
    assert!(dry.stdout.contains("config.fish"), "{}", dry.stdout);
    assert!(dry.stdout.contains("# tadpole-shim"), "{}", dry.stdout);
    let out = home.tadpole(&["uninstall", "--yes"]);
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    assert_eq!(std::fs::read(h.join(".zprofile")).unwrap(), zsh_before);
    assert_eq!(std::fs::read(&fish).unwrap(), fish_before);
    assert!(!h.join(".tadpole/install.json").exists());
}
