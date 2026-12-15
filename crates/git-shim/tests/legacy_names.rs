//! R1 (rename to Tadpole): how the renamed shim treats old-name state and old-name
//! environment (change request `docs/change-requests/r1-rename-to-tadpole.md`, section 3 rules
//! 3 and 4, and tests 3, 4, 6 and 10 of section 3a).
//!
//! Rules under test: the shim reads only `<common>/tadpole/enabled`; it never migrates; if a
//! legacy `<common>/treepool` still exists it behaves as plain Git (never creates against
//! half-moved state); the recursion guard honours both the new and the old variable name for
//! one release. Black box: the built `git` shim, a disposable repository, a scrubbed
//! environment and a private `HOME`.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const REAL_GIT: &str = "/usr/bin/git";
const SHIM: &str = env!("CARGO_BIN_EXE_git");

struct Fixture {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

struct Out {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl Fixture {
    fn new() -> Fixture {
        let tmp = tempfile::Builder::new()
            .prefix("shim-legacy")
            .tempdir()
            .unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        fs::create_dir_all(root.join("home")).unwrap();
        fs::write(root.join("shim.conf"), format!("real_git = {REAL_GIT}\n")).unwrap();
        let f = Fixture { _tmp: tmp, root };
        fs::create_dir_all(f.repo()).unwrap();
        f.plain(&["init", "-q", "-b", "main"]);
        f.plain(&["config", "commit.gpgsign", "false"]);
        fs::write(f.repo().join("a.txt"), "one\n").unwrap();
        f.plain(&["add", "."]);
        f.plain(&["commit", "-q", "-m", "first"]);
        f
    }

    fn repo(&self) -> PathBuf {
        self.root.join("repo")
    }

    fn common(&self) -> PathBuf {
        self.repo().join(".git")
    }

    fn command(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        cmd.current_dir(self.repo())
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.root.join("home"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_AUTHOR_NAME", "Shim Test")
            .env("GIT_AUTHOR_EMAIL", "shim@example.invalid")
            .env("GIT_COMMITTER_NAME", "Shim Test")
            .env("GIT_COMMITTER_EMAIL", "shim@example.invalid")
            .env("LC_ALL", "C")
            .stdin(Stdio::null());
        cmd
    }

    fn plain(&self, args: &[&str]) {
        let out = self.command(REAL_GIT).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}");
    }

    /// Runs the shim with the new-name config and the given extra environment.
    fn shim(&self, args: &[&str], env: &[(&str, &str)]) -> Out {
        self.shim_with(SHIM, &self.root.join("shim.conf"), args, env)
    }

    fn shim_with(&self, program: &str, conf: &Path, args: &[&str], env: &[(&str, &str)]) -> Out {
        let mut cmd = self.command(program);
        cmd.args(args).env("TADPOLE_GIT_SHIM_CONFIG", conf);
        for (k, v) in env {
            cmd.env(k, v);
        }
        let out = cmd.output().unwrap();
        Out {
            code: out.status.code(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }

    fn enable_new(&self) {
        fs::create_dir_all(self.common().join("tadpole")).unwrap();
        fs::write(self.common().join("tadpole/enabled"), "enabled\n").unwrap();
    }

    fn enable_legacy(&self) {
        // legacy-name: an old-layout repository, what an un-migrated install holds
        let dir = self.common().join("treepool");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("enabled"), "enabled\n").unwrap();
    }
}

fn explain_line(out: &Out) -> Option<&str> {
    out.stderr.lines().find(|l| l.starts_with("tadpole-shim:"))
}

const ADD: [&str; 4] = ["worktree", "add", "--detach", "../wt"];
const EXPLAIN: [(&str, &str); 1] = [("TADPOLE_GIT_SHIM_EXPLAIN", "1")];

#[test]
fn a_new_marker_alone_takes_the_clone_path() {
    let f = Fixture::new();
    f.enable_new();
    let out = f.shim(&ADD, &EXPLAIN);
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    let line = explain_line(&out).unwrap_or_else(|| panic!("no explain line: {}", out.stderr));
    assert!(line.contains("created through the clone backend"), "{line}");
    assert!(f.common().join("tadpole/journal.log").exists());
    assert!(
        !f.common().join("treepool").exists(),
        "the shim writes no old-name state"
    );
}

#[test]
fn a_legacy_dir_next_to_the_new_marker_means_plain_git_and_nothing_is_created() {
    let f = Fixture::new();
    f.enable_new();
    f.enable_legacy();
    let out = f.shim(&ADD, &EXPLAIN);
    assert_eq!(
        out.code,
        Some(0),
        "plain Git still creates the worktree: {}",
        out.stderr
    );
    let line = explain_line(&out).unwrap_or_else(|| panic!("no explain line: {}", out.stderr));
    assert!(line.contains("passed through"), "{line}");
    assert!(
        !f.common().join("tadpole/journal.log").exists(),
        "no clone-path journal"
    );
    assert!(!f.common().join("treepool/journal.log").exists());
}

#[test]
fn an_unmigrated_old_layout_repository_passes_through_and_the_shim_never_migrates() {
    let f = Fixture::new();
    f.enable_legacy();
    let out = f.shim(&ADD, &EXPLAIN);
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    let line = explain_line(&out).unwrap_or_else(|| panic!("no explain line: {}", out.stderr));
    assert!(line.contains("passed through"), "{line}");
    assert!(
        f.common().join("treepool/enabled").is_file(),
        "old state untouched"
    );
    assert!(
        !f.common().join("tadpole").exists(),
        "the shim never creates or moves state"
    );
}

#[test]
fn a_legacy_entry_that_is_a_symlink_or_a_file_also_means_plain_git() {
    for make in [
        |p: &Path| std::os::unix::fs::symlink("/nonexistent-target", p).unwrap(),
        |p: &Path| fs::write(p, "x").unwrap(),
    ] {
        let f = Fixture::new();
        f.enable_new();
        make(&f.common().join("treepool"));
        let out = f.shim(&ADD, &EXPLAIN);
        assert_eq!(out.code, Some(0), "{}", out.stderr);
        let line = explain_line(&out).unwrap_or_else(|| panic!("no explain line: {}", out.stderr));
        assert!(line.contains("passed through"), "{line}");
        assert!(!f.common().join("tadpole/journal.log").exists());
    }
}

#[test]
fn an_old_name_reader_finds_no_marker_in_a_migrated_repository() {
    // Emulates the old shim: it reads `<common>/treepool/enabled`. In a migrated repository
    // that file does not exist, so the old shim is `Off` and passes through (CR 3, rule 4).
    let f = Fixture::new();
    f.enable_new();
    assert!(!f.common().join("treepool/enabled").exists());
    // The new shim never writes the old name, so the emulation stays true after a create.
    let out = f.shim(&ADD, &EXPLAIN);
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    assert!(!f.common().join("treepool").exists());
}

#[test]
fn the_old_environment_name_of_the_config_is_not_honoured() {
    // CR 1.6: no silent fallback for the config, socket, explain or launcher names. A wrong
    // value means the existing "not configured" behaviour, never a mutation.
    let f = Fixture::new();
    f.enable_new();
    let mut cmd = f.command(SHIM);
    cmd.args(ADD)
        .env("TREEPOOL_GIT_SHIM_CONFIG", f.root.join("shim.conf")) // legacy-name: proves the old name is ignored
        .env("TREEPOOL_GIT_SHIM_EXPLAIN", "1"); // legacy-name: proves the old name is ignored
    let out = cmd.output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("created through the clone backend"),
        "{stderr}"
    );
    assert!(!f.common().join("tadpole/journal.log").exists());
}

// ---------------------------------------------------------------------------
// The recursion guard: both names for one release (CR 1.6, test 6)
// ---------------------------------------------------------------------------

/// A "Git" that records the guard variables it was started with.
fn recording_git(f: &Fixture) -> (PathBuf, PathBuf) {
    let log = f.root.join("guard.log");
    let script = f.root.join("recording-git");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\necho \"new=${{TADPOLE_GIT_SHIM_ACTIVE:-unset}} old=${{TREEPOOL_GIT_SHIM_ACTIVE:-unset}}\" >> '{}'\nexit 0\n", // legacy-name: reads the old guard variable
            log.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let conf = f.root.join("recording.conf");
    fs::write(&conf, format!("real_git = {}\n", script.display())).unwrap();
    (conf, log)
}

#[test]
fn a_shim_sets_both_guard_names_for_the_git_it_runs() {
    let f = Fixture::new();
    let (conf, log) = recording_git(&f);
    let out = f.shim_with(SHIM, &conf, &["status"], &[]);
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    assert_eq!(fs::read_to_string(log).unwrap().trim(), "new=1 old=1");
}

#[test]
fn either_guard_name_means_nested_and_the_next_depth_is_set_on_both() {
    for (var, depth) in [
        ("TADPOLE_GIT_SHIM_ACTIVE", "3"),
        ("TREEPOOL_GIT_SHIM_ACTIVE", "3"), // legacy-name: an old shim earlier on the PATH
    ] {
        let f = Fixture::new();
        f.enable_new();
        let (conf, log) = recording_git(&f);
        let out = f.shim_with(SHIM, &conf, &["worktree", "add", "../wt"], &[(var, depth)]);
        assert_eq!(out.code, Some(0), "{var}: {}", out.stderr);
        assert_eq!(
            fs::read_to_string(log).unwrap().trim(),
            "new=4 old=4",
            "{var}"
        );
        assert!(
            !f.common().join("tadpole/journal.log").exists(),
            "{var}: nested means no creation"
        );
    }
}

#[test]
fn when_both_guard_names_are_set_the_deeper_one_counts() {
    let f = Fixture::new();
    let (conf, log) = recording_git(&f);
    let out = f.shim_with(
        SHIM,
        &conf,
        &["status"],
        &[
            ("TADPOLE_GIT_SHIM_ACTIVE", "2"),
            ("TREEPOOL_GIT_SHIM_ACTIVE", "5"),
        ], // legacy-name: both set
    );
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    assert_eq!(fs::read_to_string(log).unwrap().trim(), "new=6 old=6");
}

#[test]
fn inherited_depths_under_either_name_match_plain_git() {
    let f = Fixture::new();
    let args = ["rev-parse", "HEAD"];
    let plain = f.command(REAL_GIT).args(args).output().unwrap();
    assert!(plain.status.success());
    for var in ["TADPOLE_GIT_SHIM_ACTIVE", "TREEPOOL_GIT_SHIM_ACTIVE"] {
        // legacy-name: the pre-rename guard can leak into a shell too (#634).
        for depth in ["16", "32", "40", "4294967295"] {
            let out = f.shim(&args, &[(var, depth)]);
            assert_eq!(
                out.code,
                plain.status.code(),
                "{var}={depth}: {}",
                out.stderr
            );
            assert_eq!(out.stdout.as_bytes(), plain.stdout, "{var}={depth}");
            assert_eq!(out.stderr.as_bytes(), plain.stderr, "{var}={depth}");
        }
    }
}

#[test]
fn stdout_of_a_passthrough_is_plain_gits() {
    let f = Fixture::new();
    f.enable_legacy();
    let shim = f.shim(&["rev-parse", "--is-inside-work-tree"], &[]);
    assert_eq!(shim.stdout.trim(), "true");
    let _ = OsString::new();
}
