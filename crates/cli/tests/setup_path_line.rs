//! The PATH line step of `tadpole setup` (#337), through the real binary on a scratch HOME, for
//! zsh, bash and fish. The line is the one change setup makes to a file the user owns.

mod support;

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
        let mut line = vec!["setup", "--from", &from, "--no-service"];
        line.extend_from_slice(args);
        tadpole_with(
            &self.path().join("none.sock"),
            &line,
            None,
            &[("HOME", self.path().as_os_str() as &OsStr)],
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
