//! The enrol step and the end of `tadpole setup` (#338), through the real binary on a scratch
//! HOME, against the golden-replay daemon. Real Git makes the repository; nothing of the user's
//! is read, and no real service is touched.

mod support;

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;
use support::{tadpole_with, Daemon};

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
    fn run(&self, socket: &Path, args: &[&str]) -> support::Run {
        let from = self.stubs.path().display().to_string();
        let mut line = vec!["setup", "--from", &from, "--no-service"];
        line.extend_from_slice(args);
        tadpole_with(
            socket,
            &line,
            Some(self.path()),
            &[("HOME", self.path().as_os_str() as &OsStr)],
            None,
        )
    }
}

/// A real Git repository with one commit, in `parent`.
fn make_repo(parent: &Path, name: &str) -> PathBuf {
    let repo = parent.join(name);
    std::fs::create_dir_all(&repo).unwrap();
    for args in [
        &["init", "-q"][..],
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "one",
        ],
    ] {
        let out = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    repo.canonicalize().unwrap()
}

#[test]
fn the_preview_works_with_the_service_down_and_changes_nothing() {
    let home = Home::new();
    let repo = make_repo(home.path(), "acme");
    let dead = home.path().join("no-service.sock");
    let before = std::fs::read_dir(home.path()).unwrap().count();
    let run = home.run(&dead, &["--dry-run", "--repo", &repo.display().to_string()]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains(&repo.display().to_string()),
        "{}",
        run.stdout
    );
    for word in ["APFS", "worktrees:", "submodules:", "filters:", "hooks:"] {
        assert!(run.stdout.contains(word), "{word}: {}", run.stdout);
    }
    assert!(
        run.stdout.contains("Nothing was changed."),
        "{}",
        run.stdout
    );
    assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), before);
    assert!(!home.path().join(".tadpole").exists());
}

#[test]
fn a_named_repository_is_enrolled_through_the_service_and_read_back() {
    let home = Home::new();
    let repo = make_repo(home.path(), "acme");
    let daemon = Daemon::start();
    // The service does not list the repository, so it cannot confirm the enrol: the step says so
    // (a failed step is not recorded) instead of pretending.
    daemon.override_result("repos.list", json!({ "repos": [] }));
    let run = home.run(
        &daemon.socket,
        &["--yes", "--repo", &repo.display().to_string()],
    );
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("does not list"), "{}", run.stdout);
    assert_eq!(
        daemon.params_of("repos.enroll")["path"],
        json!(repo.display().to_string()),
        "the enrol request went out for this repository"
    );
    let m: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.path().join(".tadpole/install.json")).unwrap())
            .unwrap();
    assert_eq!(
        m["repos"],
        json!([]),
        "a step that did not verify is not recorded"
    );

    // Once the service lists it, the step is simply done and enrols nothing more.
    let daemon = Daemon::start();
    daemon.override_result(
        "repos.list",
        json!({ "repos": [{ "id": "repo_x", "display_name": "acme", "common_dir": repo.join(".git") }] }),
    );
    let run = home.run(
        &daemon.socket,
        &["--yes", "--repo", &repo.display().to_string(), "--json"],
    );
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let step = run.json()["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "enrol")
        .unwrap()
        .clone();
    assert_eq!(step["status"], "already_done", "{step}");
    assert!(
        !daemon.seen_methods().iter().any(|m| m == "repos.enroll"),
        "{:?}",
        daemon.seen_methods()
    );
}

#[test]
fn a_real_run_ends_with_doctor_and_a_short_what_now() {
    let home = Home::new();
    let dead = home.path().join("no-service.sock");
    let run = home.run(&dead, &["--yes"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("Doctor:"), "{}", run.stdout);
    let now = run
        .stdout
        .split("What now:")
        .nth(1)
        .expect("a what-now block");
    let lines: Vec<&str> = now.lines().filter(|l| !l.trim().is_empty()).collect();
    assert!(lines.len() <= 8, "one screen: {lines:?}");
    for word in ["tadpole inventory", "tadpole pause", "tadpole uninstall"] {
        assert!(now.contains(word), "{word}: {now}");
    }
    // A dry run prints neither.
    let dry = home.run(&dead, &["--dry-run"]);
    assert!(
        !dry.stdout.contains("Doctor:") && !dry.stdout.contains("What now:"),
        "{}",
        dry.stdout
    );
}

#[test]
fn without_a_repository_the_step_says_how_to_name_one_and_never_searches() {
    let home = Home::new();
    // A repository that lives in the home folder is not found by setup.
    let _hidden = make_repo(home.path(), "somewhere/else");
    let dead = home.path().join("no-service.sock");
    let run = home.run(&dead, &["--yes", "--json"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let step = run.json()["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "enrol")
        .unwrap()
        .clone();
    assert_eq!(step["status"], "skipped");
    assert!(
        step["detail"].as_str().unwrap().contains("--repo"),
        "{step}"
    );
}
