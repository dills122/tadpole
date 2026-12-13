//! The enrol step and the end of `tadpole setup` (#338), through the real binary on a scratch
//! HOME, against the golden-replay daemon. Real Git makes the repository; nothing of the user's
//! is read, and no real service is touched.

mod support;

use std::ffi::OsStr;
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
        support::stand_in_programs(home.stubs.path());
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
            // Detached maintenance can remove objects/maintenance.lock during
            // the exact .git snapshot. Keep the fixture quiet after commit.
            "-c",
            "maintenance.auto=false",
            "-c",
            "gc.auto=0",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "one",
        ],
    ] {
        let out = Command::new("git")
            .env("HOME", parent)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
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

/// Compare both the read-only plan and the actual requests made by setup. The fake
/// service reports only what it was asked to enroll, so verification and recording run.
fn check_selection(home: &Home, picks: &[PathBuf]) {
    let expected: Vec<_> = picks.iter().map(|p| p.canonicalize().unwrap()).collect();
    let daemon = Daemon::start();
    daemon.track_enrollments();
    let mut args = vec!["--json"];
    for path in picks {
        args.extend(["--repo", path.to_str().unwrap()]);
    }
    args.push("--dry-run");
    let dry = home.run(&daemon.socket, &args);
    assert_eq!(dry.code, 0, "{}", dry.stdout);
    let report = dry.json();
    let step = report["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "enrol")
        .unwrap();
    let roots: Vec<_> = step["data"]["repos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| &r["root"])
        .collect();
    assert_eq!(json!(roots), json!(expected));
    assert!(!daemon.seen_methods().iter().any(|m| m == "repos.enroll"));
    assert!(!home.path().join(".tadpole").exists());

    args.pop();
    args.push("--yes");
    let run = home.run(&daemon.socket, &args);
    let sent: Vec<_> = daemon
        .seen()
        .into_iter()
        .filter(|r| r["method"] == "repos.enroll")
        .map(|r| r["params"]["path"].clone())
        .collect();
    assert_eq!(json!(sent), json!(expected));
    assert_eq!(run.code, 0, "{}", run.stdout);
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.path().join(".tadpole/install.json")).unwrap())
            .unwrap();
    assert_eq!(manifest["repos"], json!(expected));
}

#[test]
fn setup_preserves_the_selected_sibling_through_preview_enrollment_and_recording() {
    for (available, selected) in [
        (&["app "][..], &["app "][..]),
        (&["app"], &["app"]),
        (&["app", "app "], &["app "]),
        (&["app", "app "], &["app"]),
        (&["app", "app "], &["app ", "app"]),
    ] {
        let home = Home::new();
        let parent = home.path().join("repos");
        for name in available {
            make_repo(&parent, name);
        }
        let before = support::listing(&parent);
        let picks: Vec<_> = selected.iter().map(|n| parent.join(n)).collect();
        check_selection(&home, &picks);
        assert_eq!(support::listing(&parent), before);
    }
}

#[test]
fn moved_pick_inside_a_repo_never_enrolls_the_parent_or_sibling() {
    let home = Home::new();
    let parent = make_repo(home.path(), "parent");
    let sibling = make_repo(&parent, "app");
    let picked = make_repo(&parent, "app ");
    std::fs::rename(&picked, parent.join("moved")).unwrap();
    let before = support::listing(&parent);
    let daemon = Daemon::start();
    daemon.track_enrollments();
    for mode in ["--dry-run", "--yes"] {
        let run = home.run(
            &daemon.socket,
            &[
                mode,
                "--repo",
                sibling.to_str().unwrap(),
                "--repo",
                picked.to_str().unwrap(),
            ],
        );
        assert_ne!(run.code, 0, "{}", run.stdout);
        assert!(
            run.stdout.contains(picked.to_str().unwrap()),
            "{}",
            run.stdout
        );
        assert!(!daemon.seen_methods().iter().any(|m| m == "repos.enroll"));
        assert!(!home.path().join(".tadpole/install.json").exists());
        assert_eq!(support::listing(&parent), before);
    }
}

#[test]
fn setup_compares_the_exact_git_common_directory() {
    let home = Home::new();
    let repo = make_repo(home.path(), "app");
    let common = repo.with_file_name("metadata ");
    std::fs::rename(repo.join(".git"), &common).unwrap();
    std::fs::write(repo.join(".git"), format!("gitdir: {}\n", common.display())).unwrap();
    let daemon = Daemon::start();
    daemon.override_result("repos.list", json!({"repos": [{"common_dir": common}]}));
    let run = home.run(&daemon.socket, &["--yes", "--repo", repo.to_str().unwrap()]);
    assert!(!daemon.seen_methods().iter().any(|m| m == "repos.enroll"));
    assert_eq!(run.code, 0, "{}", run.stdout);
    assert!(run.stdout.contains("already enrolled"), "{}", run.stdout);
}

#[test]
fn an_unreadable_worktree_name_does_not_hide_the_worktree_count() {
    let home = Home::new();
    let repo = make_repo(home.path(), "app");
    // A stale worktree record lets Git report a non-UTF-8 path even on APFS.
    let record = repo.join(".git/worktrees/linked");
    std::fs::create_dir_all(&record).unwrap();
    let mut gitdir = repo.as_os_str().as_encoded_bytes().to_vec();
    gitdir.extend_from_slice(b"/missing-\xff/.git\n");
    std::fs::write(record.join("gitdir"), gitdir).unwrap();
    std::fs::write(record.join("commondir"), "../..\n").unwrap();
    std::fs::write(record.join("HEAD"), "ref: refs/heads/linked\n").unwrap();
    let run = home.run(
        &home.path().join("dead.sock"),
        &["--dry-run", "--json", "--repo", repo.to_str().unwrap()],
    );
    assert_eq!(run.code, 0, "{}", run.stdout);
    let report = run.json();
    let step = report["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "enrol")
        .unwrap();
    assert_eq!(step["data"]["repos"][0]["worktrees"], 1);
}
