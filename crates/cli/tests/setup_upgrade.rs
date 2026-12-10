//! Upgrade and rollback of `tadpole setup` (#340), through the real binary on a scratch HOME
//! with no service (`--no-service`; the stop, start and verify order is tested with fakes inside
//! the crate), and the doctor line for programs that differ from the ones in the app.

mod support;

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use support::tadpole_with;

struct Home {
    dir: tempfile::TempDir,
    stubs: tempfile::TempDir,
}

fn stub(dir: &Path, tag: &str) {
    for name in ["tadpole", "tadpoled", "tadpole-git-shim"] {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n# {name} {tag}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

impl Home {
    fn new() -> Home {
        let home = Home {
            dir: tempfile::tempdir().unwrap(),
            stubs: tempfile::tempdir().unwrap(),
        };
        stub(home.stubs.path(), "v1");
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
    fn setup(&self, extra: &[&str]) -> support::Run {
        let from = self.stubs.path().display().to_string();
        let mut line = vec!["setup", "--from", &from, "--no-service", "--yes"];
        line.extend_from_slice(extra);
        self.tadpole(&line)
    }
}

fn read(p: &Path) -> Vec<u8> {
    std::fs::read(p).unwrap()
}

/// The status and the sentence of the `upgrade-prep` step in a `--json` run.
fn upgrade_prep(run: &support::Run) -> (String, String) {
    let steps = run.json()["steps"].clone();
    let prep = steps
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "upgrade-prep")
        .unwrap();
    (
        prep["status"].as_str().unwrap().to_string(),
        prep["detail"].as_str().unwrap().to_string(),
    )
}

#[test]
fn a_newer_build_replaces_the_programs_keeps_one_previous_version_and_rollback_restores_it() {
    let home = Home::new();
    assert_eq!(home.setup(&[]).code, 0);
    let tad = home.path().join(".tadpole");
    let (old_cli, old_shim) = (
        read(&tad.join("bin/tadpole")),
        read(&tad.join("shimbin/git")),
    );
    let old_conf = read(&tad.join("shimbin/git-shim.conf"));
    // The service's own files must come through byte for byte.
    let state = home.path().join("Library/Application Support/Tadpole");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(state.join("registry.db"), "registry").unwrap();
    std::fs::write(state.join("installed_at"), "2026-12-01").unwrap();

    stub(home.stubs.path(), "v2");
    let up = home.setup(&["--json"]);
    assert_eq!(up.code, 0, "{}{}", up.stdout, up.stderr);
    let steps = up.json()["steps"].clone();
    let status = |id: &str| {
        steps
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .unwrap()["status"]
            .clone()
    };
    assert_eq!(status("upgrade-prep"), "done");
    assert_eq!(status("binaries"), "done");
    // The check needs the service; the upgrade is recorded as installed but not checked
    // (audit C F8), so a later upgrade keeps this version.
    assert_eq!(status("upgrade-verify"), "done");
    let verify_detail = steps
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "upgrade-verify")
        .unwrap()["detail"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(verify_detail.contains("not checked"), "{verify_detail}");
    assert_ne!(read(&tad.join("bin/tadpole")), old_cli);
    // One previous version, whole.
    let kept: Vec<String> = std::fs::read_dir(tad.join("previous"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    let prev = tad.join("previous").join(&kept[0]);
    assert_eq!(read(&prev.join("bin/tadpole")), old_cli);
    assert_eq!(read(&prev.join("shimbin/git")), old_shim);
    assert_eq!(read(&prev.join("state/registry.db")), b"registry");
    // The pinned Git is the same, the service's state untouched.
    assert_eq!(read(&tad.join("shimbin/git-shim.conf")), old_conf);
    assert_eq!(read(&state.join("registry.db")), b"registry");
    assert_eq!(read(&state.join("installed_at")), b"2026-12-01");

    // The way back.
    let dry = home.tadpole(&["setup", "--rollback", "--dry-run"]);
    assert_eq!(dry.code, 0, "{}{}", dry.stdout, dry.stderr);
    assert!(
        dry.stdout.contains("Roll back to version") && dry.stdout.contains("Nothing was changed."),
        "{}",
        dry.stdout
    );
    assert_ne!(
        read(&tad.join("bin/tadpole")),
        old_cli,
        "a dry run puts nothing back"
    );
    let back = home.tadpole(&["setup", "--rollback", "--yes", "--no-service"]);
    assert_eq!(back.code, 0, "{}{}", back.stdout, back.stderr);
    assert!(
        back.stdout.contains("Rolled back to version"),
        "{}",
        back.stdout
    );
    assert_eq!(read(&tad.join("bin/tadpole")), old_cli);
    assert_eq!(read(&tad.join("shimbin/git")), old_shim);
    assert_eq!(read(&state.join("registry.db")), b"registry");
}

#[test]
fn rollback_with_nothing_to_go_back_to_is_refused_and_changes_nothing() {
    let home = Home::new();
    assert_eq!(home.setup(&[]).code, 0);
    let before = read(&home.path().join(".tadpole/bin/tadpole"));
    let run = home.tadpole(&["setup", "--rollback", "--yes", "--no-service"]);
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("no previous version"), "{}", run.stdout);
    assert_eq!(read(&home.path().join(".tadpole/bin/tadpole")), before);
}

#[test]
fn the_same_programs_again_are_not_an_upgrade() {
    let home = Home::new();
    assert_eq!(home.setup(&[]).code, 0);
    let again = home.setup(&[]);
    assert_eq!(again.code, 0, "{}{}", again.stdout, again.stderr);
    assert!(again.stdout.contains("Nothing to do"), "{}", again.stdout);
    assert!(!home.path().join(".tadpole/previous").exists());
}

#[test]
fn keep_app_leaves_an_open_app_alone_and_the_plan_says_so() {
    // #435: setup started from inside the app must not ask that app to quit. Without the
    // flag this test only ever does a dry run, so no app is asked to quit here either.
    let home = Home::new();
    let app = home.path().join("Applications/Tadpole.app");
    std::fs::create_dir_all(&app).unwrap();
    let app = app.display().to_string();
    assert_eq!(home.setup(&["--app", &app]).code, 0);
    let tad = home.path().join(".tadpole");
    let old_cli = read(&tad.join("bin/tadpole"));
    stub(home.stubs.path(), "v2");
    let from = home.stubs.path().display().to_string();
    let plan = |extra: &[&str]| {
        let mut line = vec![
            "setup",
            "--from",
            &from,
            "--app",
            &app,
            "--no-service",
            "--dry-run",
            "--json",
        ];
        line.extend_from_slice(extra);
        let run = home.tadpole(&line);
        assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
        let (status, detail) = upgrade_prep(&run);
        assert_eq!(status, "would_do", "{}", run.stdout);
        detail
    };
    // Without the flag the plan is as before: the app is asked to quit first.
    let plain = plan(&[]);
    assert!(
        plain.contains(": stop the app and the service, keep the old programs"),
        "{plain}"
    );
    // With it the plan says the app stays open.
    let kept = plan(&["--keep-app"]);
    assert!(
        kept.contains("The app stays open (--keep-app); restart it when this is done"),
        "{kept}"
    );
    assert!(!kept.contains("stop the app"), "{kept}");
    assert_eq!(
        read(&tad.join("bin/tadpole")),
        old_cli,
        "a dry run changes nothing"
    );
    // The real thing with the flag: the programs are replaced and the old version kept.
    let up = home.setup(&["--app", &app, "--keep-app", "--json"]);
    assert_eq!(up.code, 0, "{}{}", up.stdout, up.stderr);
    assert_eq!(upgrade_prep(&up).0, "done", "{}", up.stdout);
    assert_ne!(read(&tad.join("bin/tadpole")), old_cli);
    let kept: Vec<String> = std::fs::read_dir(tad.join("previous"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| read(&p.join("bin/tadpole")) == old_cli)
        .map(|p| p.display().to_string())
        .collect();
    assert_eq!(kept.len(), 1, "the old version is kept whole: {kept:?}");
}

#[test]
fn doctor_says_when_the_installed_programs_differ_from_the_app_and_how_to_fix_it() {
    let home = Home::new();
    let app = home.path().join("Applications/Tadpole.app");
    let helpers = app.join("Contents/Helpers");
    std::fs::create_dir_all(&helpers).unwrap();
    stub(&helpers, "from the app");
    assert_eq!(home.setup(&["--app", &app.display().to_string()]).code, 0);
    // The app is replaced by a newer one; the installed programs are now behind it.
    stub(&helpers, "a newer app");
    let doctor = home.tadpole(&["doctor"]);
    assert!(
        doctor.stdout.contains("[look] programs:"),
        "{}",
        doctor.stdout
    );
    assert!(
        doctor.stdout.contains("tadpole and tadpoled") && doctor.stdout.contains("setup"),
        "{}",
        doctor.stdout
    );
    assert!(
        doctor.stdout.contains(&helpers.display().to_string()),
        "{}",
        doctor.stdout
    );
    // After updating from the app the line is gone.
    let from = helpers.display().to_string();
    let up = home.tadpole(&[
        "setup",
        "--from",
        &from,
        "--no-service",
        "--yes",
        "--app",
        &app.display().to_string(),
    ]);
    assert_eq!(up.code, 0, "{}{}", up.stdout, up.stderr);
    let doctor = home.tadpole(&["doctor"]);
    assert!(!doctor.stdout.contains("programs:"), "{}", doctor.stdout);
}
