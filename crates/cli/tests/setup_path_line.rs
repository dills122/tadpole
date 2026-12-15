//! The PATH line step of `tadpole setup` (#337), through the real binary on a scratch HOME, for
//! zsh, bash and fish. The line is the one change setup makes to a file the user owns.

mod support;

use std::ffi::OsStr;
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
        support::stand_in_programs(home.stubs.path());
        home
    }
    fn path(&self) -> &Path {
        self.dir.path()
    }
    fn run(&self, args: &[&str]) -> support::Run {
        let from = self.stubs.path().display().to_string();
        let mut line = vec!["setup", "--from", &from, "--no-service"];
        line.extend_from_slice(args);
        tadpole_with(
            &self.path().join("none.sock"),
            &line,
            None,
            &[
                ("HOME", self.path().as_os_str() as &OsStr),
                ("ZDOTDIR", self.path().as_os_str()),
                ("XDG_CONFIG_HOME", self.path().join(".config").as_os_str()),
            ],
            None,
        )
    }
}

const SHELLS: [(&str, &str); 3] = [
    ("zsh", ".zprofile"),
    ("bash", ".bash_profile"),
    ("fish", ".config/fish/config.fish"),
];

#[test]
fn the_line_is_added_once_to_the_right_file_for_each_shell() {
    for (shell, file) in SHELLS {
        let home = Home::new();
        let rc = home.path().join(file);
        std::fs::create_dir_all(rc.parent().unwrap()).unwrap();
        std::fs::write(&rc, "# mine").unwrap(); // no final newline
        let run = home.run(&["--yes", "--add-path-line", "--shell", shell]);
        assert_eq!(run.code, 0, "{shell}: {}{}", run.stdout, run.stderr);
        let text = std::fs::read_to_string(&rc).unwrap();
        assert!(text.starts_with("# mine\n"), "{shell}: {text:?}");
        assert_eq!(
            text.matches("# added by Tadpole").count(),
            1,
            "{shell}: {text}"
        );
        assert!(text.contains(".tadpole/shimbin"), "{shell}: {text}");
        // The record holds the file and the exact line.
        let m: serde_json::Value = serde_json::from_slice(
            &std::fs::read(home.path().join(".tadpole/install.json")).unwrap(),
        )
        .unwrap();
        assert!(m["path_line"]["file"].as_str().unwrap().ends_with(file));
        assert_eq!(
            m["path_line"]["line"].as_str().unwrap(),
            text.lines().last().unwrap()
        );
        // Again: one line, and the step says it is done.
        let again = home.run(&["--yes", "--add-path-line", "--shell", shell]);
        assert_eq!(again.code, 0, "{shell}: {}{}", again.stdout, again.stderr);
        assert_eq!(std::fs::read_to_string(&rc).unwrap(), text, "{shell}");
        assert!(
            again.stdout.contains("Nothing to do"),
            "{shell}: {}",
            again.stdout
        );
    }
}

#[test]
fn without_the_flag_or_in_a_dry_run_no_file_is_edited_and_the_line_is_printed() {
    for (shell, file) in SHELLS {
        let home = Home::new();
        let rc = home.path().join(file);
        std::fs::create_dir_all(rc.parent().unwrap()).unwrap();
        std::fs::write(&rc, "# mine\n").unwrap();
        // `--yes` alone never adds it; the output names the file and the line.
        let run = home.run(&["--yes", "--shell", shell]);
        assert_eq!(run.code, 0, "{shell}: {}{}", run.stdout, run.stderr);
        assert_eq!(std::fs::read_to_string(&rc).unwrap(), "# mine\n", "{shell}");
        assert!(
            run.stdout.contains(file) && run.stdout.contains("# added by Tadpole"),
            "{shell}: {}",
            run.stdout
        );
        // A dry run with the flag: still nothing.
        let home = Home::new();
        let rc = home.path().join(file);
        let run = home.run(&["--dry-run", "--add-path-line", "--shell", shell]);
        assert_eq!(run.code, 0, "{shell}: {}{}", run.stdout, run.stderr);
        assert!(!rc.exists(), "{shell}: a dry run created {}", rc.display());
        assert!(
            run.stdout.contains(file) && run.stdout.contains("# added by Tadpole"),
            "{shell}: {}",
            run.stdout
        );
    }
}

#[test]
fn another_shell_is_not_edited() {
    let home = Home::new();
    let run = tadpole_with(
        &home.path().join("none.sock"),
        &[
            "setup",
            "--from",
            &home.stubs.path().display().to_string(),
            "--no-service",
            "--yes",
            "--add-path-line",
        ],
        Some(home.path()),
        &[
            ("HOME", home.path().as_os_str()),
            ("SHELL", OsStr::new("/bin/tcsh")),
        ],
        None,
    );
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("tcsh"), "{}", run.stdout);
    for (_, file) in SHELLS {
        assert!(!home.path().join(file).exists(), "{file}");
    }
}

#[test]
fn shell_inventory_is_a_passive_plan_even_with_yes() {
    let home = Home::new();
    let bin = home.path().join("bin");
    for name in ["zsh", "fish", "nu"] {
        support::executable(&bin.join(name), "#!/bin/sh\n: > \"$HOME/executed\"\n");
    }
    std::fs::write(home.path().join(".zprofile"), "# private content\n").unwrap();
    let before = support::listing(home.path());
    let run = |args: &[&str]| {
        tadpole_with(
            &home.path().join("none.sock"),
            args,
            None,
            &[
                ("HOME", home.path().as_os_str()),
                ("SHELL", bin.join("fish").as_os_str()),
                ("PATH", bin.as_os_str()),
                ("ZDOTDIR", home.path().as_os_str()),
                ("XDG_CONFIG_HOME", home.path().join(".config").as_os_str()),
            ],
            None,
        )
    };
    for args in [
        &["setup", "--shells", "all", "--yes", "--json"][..],
        &["setup", "--shells", "detected", "--dry-run", "--json"],
        &[
            "setup", "--shell", "zsh", "--shell", "fish", "--shell", "zsh", "--json",
        ],
    ] {
        let out = run(args);
        assert_eq!(out.code, 0, "{}", out.stderr);
        assert!(!out.stdout.contains("private content"));
        let plan: serde_json::Value = serde_json::from_str(&out.stdout).unwrap();
        assert_eq!(plan["dry_run"], true);
        assert_eq!(plan["changed"], false);
        let rows = plan["shell_inventory"].as_array().unwrap();
        if args.contains(&"--shell") {
            assert_eq!(rows.len(), 2);
        } else {
            assert!(rows
                .iter()
                .any(|r| r["shell"] == "nu" && r["action"] == "manual"));
        }
        for name in ["fish", "zsh"] {
            let row = rows.iter().find(|r| r["shell"] == name).unwrap();
            assert_eq!(row["detected"], true);
            assert_eq!(row["selected"], false);
            assert!(row["line"].as_str().unwrap().contains("# added by Tadpole"));
        }
        assert_eq!(support::listing(home.path()), before);
    }
    let text = run(&["setup", "--shell", "zsh", "--shell", "zsh", "--yes"]);
    assert_eq!(text.code, 0);
    assert_eq!(text.stdout.matches("# added by Tadpole").count(), 1);
    assert!(text.stdout.contains(".zprofile"));
    assert!(!text.stdout.contains("private content"));
    assert!(text.stdout.contains("Nothing was changed."));
    for args in [
        &["setup", "--shell", "bad", "--shell", "zsh"][..],
        &["setup", "--shells", "all", "--shell", "bash"],
        &["setup", "--shells", "both"],
        &["setup", "--shells", "all", "--add-path-line", "--yes"],
        &[
            "launchers",
            "setup",
            "x",
            "--shell",
            "zsh",
            "--shell",
            "fish",
        ],
        &["status", "--shells", "all"],
    ] {
        assert_eq!(run(args).code, 2, "{args:?}");
    }
    assert_eq!(support::listing(home.path()), before);
}

#[test]
fn full_dry_run_includes_inventory_with_existing_steps() {
    let home = Home::new();
    let out = home.run(&["--dry-run", "--json"]);
    let plan: serde_json::Value = serde_json::from_str(&out.stdout).unwrap();
    assert!(plan["steps"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["id"] == "path-line"));
    assert!(plan["shell_inventory"].is_array());
    assert!(!home.path().join(".tadpole").exists());
}

#[test]
fn an_explicit_plan_rechecks_both_files_before_writing_and_preserves_legacy_ownership() {
    let home = Home::new();
    let h = home.path();
    support::executable(
        &home.stubs.path().join("tadpole"),
        "#!/bin/sh\n# Tadpole:install.json:shell-records:v2\n",
    );
    let install = home.run(&["--yes", "--shell", "bash"]);
    assert_eq!(install.code, 0, "{}{}", install.stdout, install.stderr);
    let z = h.join(".zprofile");
    let bash = h.join(".profile");
    let record = h.join(".tadpole/install.json");
    std::fs::write(&bash, b"\xff# keep\r\n").unwrap();
    let old = std::fs::read(&record).unwrap();
    let run = |args: &[&str]| {
        let mut flags = vec!["setup", "--shell", "zsh", "--shell", "bash", "--json"];
        flags.extend_from_slice(args);
        tadpole_with(
            &h.join("none.sock"),
            &flags,
            None,
            &[
                ("HOME", h.as_os_str()),
                ("ZDOTDIR", h.as_os_str()),
                ("XDG_CONFIG_HOME", h.join(".config").as_os_str()),
            ],
            None,
        )
    };
    let preview = || {
        let out = run(&["--dry-run"]);
        assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
        let j: serde_json::Value = serde_json::from_str(&out.stdout).unwrap();
        j["shell_plan"]["fingerprint"]
            .as_str()
            .expect("fingerprint")
            .to_owned()
    };
    let fp = preview();
    let plain = run(&["--yes"]);
    assert_eq!(plain.code, 0);
    assert!(!z.exists());
    assert_eq!(std::fs::read(&record).unwrap(), old);
    std::fs::write(&z, b"PROFILE_SECRET_7491").unwrap();
    let stale = run(&["--apply-shell-plan", &fp]);
    assert_ne!(stale.code, 0);
    assert_eq!(std::fs::read(&bash).unwrap(), b"\xff# keep\r\n");
    assert_eq!(std::fs::read(&record).unwrap(), old);
    let update = run(&["--apply-shell-plan", &preview()]);
    assert_eq!(update.code, 0, "{}{}", update.stdout, update.stderr);
    assert!(!update.stdout.contains("PROFILE_SECRET_7491"));
    assert!(!update.stderr.contains("PROFILE_SECRET_7491"));
    for path in [&z, &bash] {
        let body = std::fs::read(path).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&body)
                .matches("# added by Tadpole")
                .count(),
            1
        );
    }
    let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    assert_eq!(doc["schema"], 2);
    assert_eq!(doc["shell_records"]["lines"].as_object().unwrap().len(), 2);
    assert!(doc["shell_records"]["pending"].is_null());
    assert!(!h.join(".bash_profile").exists());
}

#[test]
fn single_setup_never_follows_a_redirect_even_with_a_grant() {
    let home = Home::new();
    let redirect = tempfile::tempdir().unwrap();
    let out = tadpole_with(
        &home.path().join("none.sock"),
        &[
            "setup",
            "--from",
            home.stubs.path().to_str().unwrap(),
            "--no-service",
            "--yes",
            "--add-path-line",
            "--shell",
            "zsh",
        ],
        None,
        &[
            ("HOME", home.path().as_os_str()),
            ("ZDOTDIR", redirect.path().as_os_str()),
        ],
        None,
    );
    assert_ne!(out.code, 0);
    assert!(
        out.stdout.contains("Redirected"),
        "{}{}",
        out.stdout,
        out.stderr
    );
    assert!(!home.path().join(".zprofile").exists());
    assert!(!redirect.path().join(".zprofile").exists());
}

#[test]
fn yes_undo_is_limited_to_one_unambiguous_regular_file() {
    use serde_json::{json, Value};
    let home = Home::new();
    let h = home.path();
    support::executable(
        &home.stubs.path().join("tadpole"),
        "#!/bin/sh\n# Tadpole:install.json:shell-records:v2\n",
    );
    assert_eq!(home.run(&["--yes", "--shell", "bash"]).code, 0);
    let run = |args: &[&str]| {
        let out = tadpole_with(
            &h.join("none.sock"),
            args,
            None,
            &[("HOME", h.as_os_str())],
            None,
        );
        assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
        serde_json::from_str::<Value>(&out.stdout).unwrap()
    };
    let mut args = vec!["setup", "--shell", "bash", "--shell", "zsh", "--json"];
    let preview = run(&args);
    args.extend([
        "--apply-shell-plan",
        preview["shell_plan"]["fingerprint"].as_str().unwrap(),
    ]);
    assert_eq!(run(&args)["outcome"], "done");
    // Fixture a launcher-only dependency without inspecting real apps or processes.
    let path = h.join(".tadpole/install.json");
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let lines = doc["shell_records"]["lines"].as_object_mut().unwrap();
    for value in lines.values_mut() {
        value["setup"] = json!(false);
    }
    let files = lines.keys().collect::<Vec<_>>();
    let dep = json!({"files":files,"unresolved":null,"set_up_at":"2026-12-14T00:00:00Z","relaunch_required":false,"mechanism":"path_line"});
    doc["shell_records"]["launchers"]["cursor"] = dep;
    let bytes = serde_json::to_vec(&doc).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let undo = ["launchers", "undo", "cursor", "--yes", "--json"];
    assert_eq!(run(&undo)["dry_run"], true);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(
        run(&[
            "launchers",
            "undo",
            "cursor",
            "--yes",
            "--shell",
            "zsh",
            "--json"
        ])["outcome"],
        "done"
    );
    assert!(!h.join(".zprofile").exists());
    assert!(h.join(".bash_profile").exists());
    assert_eq!(run(&undo)["outcome"], "done");
    assert!(!h.join(".bash_profile").exists());
}
