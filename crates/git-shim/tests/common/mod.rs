//! Black-box support shared by the shim integration test binaries.
use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use tadpole_conformance::fixtures::dated_git;

pub const REAL_GIT: &str = "/usr/bin/git";
pub const SHIM: &str = env!("CARGO_BIN_EXE_git");

/// The Git behind [`REAL_GIT`], without Apple's launcher and its `xcodebuild`
/// check on every call. For setup, inspection and test wrappers only: parity
/// oracles and pinned `real_git` settings stay on `REAL_GIT`, because a user's
/// pass-through reaches Git through the launcher (#630).
#[allow(dead_code)] // Not every test binary that shares this module uses it.
pub fn direct_git() -> &'static str {
    tadpole_core::git::launcher::default_git()
        .to_str()
        .expect("the developer directory is UTF-8")
}

/// `path` as one POSIX shell word, for Git paths spliced into wrapper scripts:
/// the developer directory may be `/Applications/Xcode Beta.app`.
#[allow(dead_code)] // Not every test binary that shares this module uses it.
pub fn sh_word(path: &str) -> String {
    format!("'{}'", path.replace('\'', r"'\''"))
}

pub const IDENTITY: (&str, &str) = ("Shim Test", "shim@example.invalid");

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Out {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

pub fn collect(out: Output) -> Out {
    Out {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

pub fn command(program: &str, cwd: &Path, home: &Path, path: &str) -> Command {
    let mut cmd = dated_git(program, cwd, home, path, IDENTITY, 0);
    cmd.env("GIT_EDITOR", "true")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

/// Keep each suite's extra files and commit subject so its commit ids stay stable.
pub fn seed_repo(
    repo: &Path,
    subject: &str,
    git: impl Fn(&[&str]) -> Out,
    extra_files: impl FnOnce(),
) -> String {
    fs::create_dir_all(repo).unwrap();
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "commit.gpgsign", "false"]);
    fs::write(repo.join("a.txt"), "one\n").unwrap();
    fs::create_dir_all(repo.join("sub")).unwrap();
    fs::write(repo.join("sub/b.txt"), "two\n").unwrap();
    extra_files();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", subject]);
    git(&["branch", "existing"]);
    git(&["rev-parse", "HEAD"]).stdout.trim().to_string()
}

pub fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks existence. A zombie counts as alive.
    unsafe { libc::kill(pid, 0) == 0 }
}

pub fn wait_for(what: &str, limit: Duration, interval: Duration, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < limit, "timed out waiting for {what}");
        std::thread::sleep(interval);
    }
}

pub const fn orchestrator_add<'a>(
    repo: &'a str,
    branch: &'a str,
    wt: &'a str,
    start: &'a str,
) -> [&'a str; 8] {
    ["-C", repo, "worktree", "add", "-b", branch, wt, start]
}

pub fn codex_disabled_hooks(wt: &str) -> [&str; 11] {
    [
        "-c",
        "safe.bareRepository=explicit",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.fsmonitor=false",
        "worktree",
        "add",
        "--detach",
        wt,
        "{head}",
    ]
}

pub fn claude_shape<'a>(name: &'a str, wt: &'a str) -> [&'a str; 11] {
    [
        "-c",
        "core.fsmonitor=false",
        "-c",
        "checkout.workers=10",
        "worktree",
        "add",
        "--no-track",
        "-B",
        name,
        wt,
        "HEAD^{commit}",
    ]
}
