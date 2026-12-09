//! `tadpole uninstall` (#339) through the real binary on a scratch HOME: setup, then uninstall,
//! must leave the home folder as it was except the service's own state folders. No launchd agent
//! is ever involved here (those paths are tested with a fake inside the crate): the binary would
//! otherwise talk to the real launchd.

mod support;

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use support::tadpole_with;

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
        for name in ["tadpole", "tadpoled", "tadpole-git-shim"] {
            let path = home.stubs.path().join(name);
            std::fs::write(&path, format!("#!/bin/sh\n# stand-in {name}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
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

fn listing(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let rel = path.strip_prefix(root).unwrap().display().to_string();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                out.insert(format!("{rel}/"), Vec::new());
                walk(&path, root, out);
            } else if meta.is_file() {
                out.insert(rel, std::fs::read(&path).unwrap());
            } else {
                out.insert(rel, b"<link>".to_vec());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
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
