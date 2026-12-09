//! `tadpole setup` core (#335): the dry run changes nothing, the manifest is written once and
//! only lists what was done, a second run has nothing to do, and a manifest it cannot read is
//! never overwritten. Every run uses a scratch HOME; nothing here reads the real one.

mod support;

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use support::tadpole_with;

/// Every path under `root` with its size and, for files, its bytes: "before equals after".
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

/// A scratch HOME, and a folder of stand-in programs for setup to copy (`--from`).
struct Home {
    dir: tempfile::TempDir,
    stubs: tempfile::TempDir,
}

impl Home {
    fn path(&self) -> &Path {
        self.dir.path()
    }
}

fn setup(home: &Home, args: &[&str]) -> support::Run {
    let socket = home.path().join("none.sock");
    let from = home.stubs.path().display().to_string();
    // Never start a service from a test: `--no-service`. The programs come from the stand-ins.
    let mut line = vec!["setup", "--from", &from, "--no-service"];
    line.extend_from_slice(args);
    tadpole_with(
        &socket,
        &line,
        // Not in a repository: setup asks about the one you stand in, and tests have none.
        Some(home.path()),
        &[("HOME", home.path().as_os_str() as &OsStr)],
        None,
    )
}

fn scratch_home() -> Home {
    let home = Home {
        dir: tempfile::tempdir().unwrap(),
        stubs: tempfile::tempdir().unwrap(),
    };
    // A few unrelated files that setup must leave alone.
    std::fs::write(home.path().join(".zprofile"), "export A=1\n").unwrap();
    std::fs::create_dir_all(home.path().join("Library/LaunchAgents")).unwrap();
    for name in ["tadpole", "tadpoled", "tadpole-git-shim"] {
        let path = home.stubs.path().join(name);
        std::fs::write(&path, format!("#!/bin/sh\n# stand-in {name}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    home
}

#[test]
fn dry_run_prints_every_step_and_changes_nothing() {
    let home = scratch_home();
    let before = listing(home.path());
    let run = setup(&home, &["--dry-run"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(listing(home.path()), before, "a dry run wrote something");
    for step in ["preflight", "manifest"] {
        assert!(run.stdout.contains(step), "{step}: {}", run.stdout);
    }
    assert!(run.stdout.contains("dry run"), "{}", run.stdout);
    assert!(
        run.stdout.contains("Nothing was changed."),
        "{}",
        run.stdout
    );
}

#[test]
fn dry_run_json_lists_the_steps_in_order() {
    let home = scratch_home();
    let run = setup(&home, &["--dry-run", "--json"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let doc = run.json();
    assert_eq!(doc["dry_run"], true);
    assert_eq!(doc["changed"], false);
    assert_eq!(doc["outcome"], "would_change");
    let ids: Vec<&str> = doc["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "preflight",
            "manifest",
            "upgrade-prep",
            "binaries",
            "shim",
            "path-line",
            "service-login",
            "service",
            "upgrade-verify",
            "enrol",
            "selftest",
            "app",
            "app-login"
        ]
    );
    assert_eq!(doc["steps"][1]["status"], "would_do");
}

#[test]
fn without_a_terminal_and_without_yes_nothing_runs_and_it_says_so() {
    let home = scratch_home();
    let before = listing(home.path());
    let run = setup(&home, &[]);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("--yes"), "{}", run.stderr);
    assert!(run.stderr.contains("Nothing was changed"), "{}", run.stderr);
    assert_eq!(listing(home.path()), before);
}

#[test]
fn a_real_run_writes_the_manifest_and_a_second_run_has_nothing_to_do() {
    let home = scratch_home();
    let run = setup(&home, &["--yes", "--json"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(run.json()["outcome"], "done");
    let manifest_path = home.path().join(".tadpole/install.json");
    let first = std::fs::read(&manifest_path).unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&first).unwrap();
    assert_eq!(doc["schema"], 1);
    assert_eq!(doc["version"], env!("CARGO_PKG_VERSION"));
    // It lists only what was done: the programs and the shim, but no PATH line, no agent (none
    // was asked for) and no app.
    let mut files: Vec<String> = doc["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            f["path"]
                .as_str()
                .unwrap()
                .rsplit(".tadpole/")
                .next()
                .unwrap()
                .to_string()
        })
        .collect();
    files.sort();
    assert_eq!(
        files,
        [
            "bin/tadpole",
            "bin/tadpoled",
            "shimbin/git",
            "shimbin/git-shim.conf"
        ]
    );
    assert!(doc["files"][0]["sha256"].as_str().unwrap().len() == 64);
    assert_eq!(doc["agents"], serde_json::json!([]));
    assert!(doc["app_path"].is_null());
    assert!(doc["path_line"].is_null());
    assert!(doc["created_at"].as_str().unwrap().ends_with('Z'));
    // The writes were atomic: no temporary file is left behind anywhere under ~/.tadpole.
    for dir in [".tadpole", ".tadpole/bin", ".tadpole/shimbin"] {
        for e in std::fs::read_dir(home.path().join(dir)).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            assert!(!name.contains("tmp"), "{dir}/{name}");
        }
    }
    // Other files of the account are untouched.
    assert_eq!(
        std::fs::read_to_string(home.path().join(".zprofile")).unwrap(),
        "export A=1\n"
    );

    let again = setup(&home, &["--yes"]);
    assert_eq!(again.code, 0, "{}{}", again.stdout, again.stderr);
    assert!(again.stdout.contains("Nothing to do"), "{}", again.stdout);
    assert!(again.stdout.contains("already done"), "{}", again.stdout);
    assert_eq!(std::fs::read(&manifest_path).unwrap(), first);
}

#[test]
fn a_finished_install_needs_no_terminal_and_no_yes() {
    let home = scratch_home();
    assert_eq!(setup(&home, &["--yes"]).code, 0);
    let run = setup(&home, &[]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("Nothing to do"), "{}", run.stdout);
}

#[test]
fn a_manifest_it_cannot_read_is_refused_and_left_alone() {
    let home = scratch_home();
    std::fs::create_dir_all(home.path().join(".tadpole")).unwrap();
    std::fs::write(home.path().join(".tadpole/install.json"), "{ not json").unwrap();
    let before = listing(home.path());
    let run = setup(&home, &["--yes"]);
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("install.json"), "{}", run.stdout);
    assert!(run.stdout.contains("How to fix"), "{}", run.stdout);
    assert_eq!(listing(home.path()), before);
}

#[test]
fn a_link_where_the_manifest_goes_is_refused_before_anything_is_written() {
    let home = scratch_home();
    std::fs::create_dir_all(home.path().join(".tadpole")).unwrap();
    std::fs::write(home.path().join("elsewhere.json"), "{}").unwrap();
    std::os::unix::fs::symlink(
        home.path().join("elsewhere.json"),
        home.path().join(".tadpole/install.json"),
    )
    .unwrap();
    let before = listing(home.path());
    let run = setup(&home, &["--yes"]);
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("link"), "{}", run.stdout);
    assert_eq!(listing(home.path()), before);
}

#[test]
fn setup_has_its_own_help_and_writes_nothing() {
    let home = scratch_home();
    let before = listing(home.path());
    let run = setup(&home, &["--help"]);
    assert_eq!(run.code, 0);
    for word in ["Writes:", "Refuses:", "--dry-run", "--yes"] {
        assert!(run.stdout.contains(word), "{word}: {}", run.stdout);
    }
    assert_eq!(listing(home.path()), before);
}

#[test]
fn setup_options_belong_to_setup() {
    let home = scratch_home();
    for args in [&["status", "--dry-run"][..], &["setup", "extra"]] {
        let run = tadpole_with(
            &home.path().join("none.sock"),
            args,
            Some(home.path()),
            &[("HOME", home.path().as_os_str())],
            None,
        );
        assert_eq!(run.code, 2, "{args:?}: {}", run.stderr);
    }
}
