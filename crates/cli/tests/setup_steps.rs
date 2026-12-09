//! `tadpole setup` placing the programs and the shim (#336), through the real binary on a
//! scratch HOME. The stand-in programs are shell scripts; no service is started (`--no-service`)
//! and no launchd agent is loaded: those paths are tested with a fake launchctl inside the crate.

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
        std::fs::write(home.path().join(".zprofile"), "export A=1\n").unwrap();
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
    fn run(&self, args: &[&str]) -> support::Run {
        let from = self.stubs.path().display().to_string();
        let mut line = vec!["setup", "--from", &from];
        line.extend_from_slice(args);
        run_in(self.path(), &line)
    }
}

fn run_in(home: &Path, line: &[&str]) -> support::Run {
    tadpole_with(
        &home.join("none.sock"),
        line,
        Some(home),
        &[("HOME", home.as_os_str() as &OsStr)],
        None,
    )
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

#[test]
fn programs_and_the_shim_are_placed_checked_and_recorded() {
    let home = Home::new();
    let run = home.run(&["--yes", "--no-service", "--json"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let doc = run.json();
    let status = |id: &str| {
        doc["steps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .unwrap()["status"]
            .clone()
    };
    assert_eq!(status("binaries"), "done");
    assert_eq!(status("shim"), "done");
    // Left out, and said so: they need their own flag.
    for id in ["path-line", "service-login", "service", "app", "app-login"] {
        assert_eq!(status(id), "skipped", "{id}");
    }
    let tad = home.path().join(".tadpole");
    for name in ["tadpole", "tadpoled"] {
        let placed = tad.join("bin").join(name);
        assert_eq!(
            std::fs::read(&placed).unwrap(),
            std::fs::read(home.stubs.path().join(name)).unwrap()
        );
        assert_eq!(
            placed.metadata().unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
    assert_eq!(
        std::fs::read(tad.join("shimbin/git")).unwrap(),
        std::fs::read(home.stubs.path().join("tadpole-git-shim")).unwrap()
    );
    // The pinned Git is a real one, never the shim.
    let conf = std::fs::read_to_string(tad.join("shimbin/git-shim.conf")).unwrap();
    let pinned = conf
        .lines()
        .find_map(|l| l.strip_prefix("real_git = "))
        .unwrap()
        .to_string();
    assert!(Path::new(&pinned).is_file(), "{pinned}");
    assert_ne!(
        std::fs::read(&pinned).unwrap(),
        std::fs::read(tad.join("shimbin/git")).unwrap()
    );
    // No shell file, no launchd agent, no app login: nothing outside ~/.tadpole changed.
    assert_eq!(
        std::fs::read_to_string(home.path().join(".zprofile")).unwrap(),
        "export A=1\n"
    );
    assert!(!home.path().join("Library").exists());
    // Each recorded checksum is the file's.
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(tad.join("install.json")).unwrap()).unwrap();
    assert_eq!(manifest["files"].as_array().unwrap().len(), 4);
    for f in manifest["files"].as_array().unwrap() {
        let bytes = std::fs::read(f["path"].as_str().unwrap()).unwrap();
        let sha = std::process::Command::new("/usr/bin/shasum")
            .args(["-a", "256"])
            .arg(f["path"].as_str().unwrap())
            .output()
            .unwrap();
        let sha = String::from_utf8(sha.stdout).unwrap();
        assert_eq!(
            sha.split_whitespace().next().unwrap(),
            f["sha256"].as_str().unwrap(),
            "{} bytes",
            bytes.len()
        );
    }
    // Again: every step with nothing to do says so.
    let again = home.run(&["--yes", "--no-service"]);
    assert_eq!(again.code, 0, "{}{}", again.stdout, again.stderr);
    assert!(again.stdout.contains("Nothing to do"), "{}", again.stdout);
}

#[test]
fn a_dry_run_with_every_option_changes_nothing() {
    let home = Home::new();
    let before = listing(home.path());
    let run = home.run(&[
        "--dry-run",
        "--add-path-line",
        "--login-service",
        "--login-app",
        "--shell",
        "zsh",
    ]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(listing(home.path()), before);
    assert!(
        run.stdout.contains("Nothing was changed."),
        "{}",
        run.stdout
    );
}

#[test]
fn a_missing_program_is_refused_before_anything_is_written_and_says_how_to_fix_it() {
    let home = Home::new();
    std::fs::remove_file(home.stubs.path().join("tadpoled")).unwrap();
    let before = listing(home.path());
    let run = home.run(&["--yes", "--no-service"]);
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("tadpoled") && run.stdout.contains("--from"),
        "{}",
        run.stdout
    );
    assert_eq!(listing(home.path()), before);
}

#[test]
fn the_setup_options_belong_to_setup_and_are_checked() {
    let home = Home::new();
    for line in [
        &["status", "--login-app"][..],
        &["status", "--from", "/x"],
        &["doctor", "--no-service"],
        &["setup", "--shell", "tcsh"],
        &["setup", "--from"],
    ] {
        let run = run_in(home.path(), line);
        assert_eq!(run.code, 2, "{line:?}: {}{}", run.stdout, run.stderr);
    }
    let help = run_in(home.path(), &["setup", "--help"]);
    for word in [
        "--add-path-line",
        "--login-service",
        "--login-app",
        "--no-service",
        "--from",
        "--app",
        "--git",
        "--shell",
    ] {
        assert!(help.stdout.contains(word), "{word}: {}", help.stdout);
    }
}
