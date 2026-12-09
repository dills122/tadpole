//! Test fixtures shared by the daemon's test modules: one scrubbed plain-Git runner and one
//! disposable sandbox. Test code only (`#[cfg(test)]` at the `mod` line).
//!
//! Plain Git is the oracle, so every call runs `/usr/bin/git` with a cleared environment, a
//! private `HOME`, no global or system config, no prompts and a fixed author.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Run plain Git in `cwd` with the scrubbed environment and return what it printed.
pub fn try_git(home: impl AsRef<Path>, cwd: &Path, args: &[&str]) -> Output {
    Command::new("/usr/bin/git")
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home.as_ref())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .env("LC_ALL", "C")
        .output()
        .expect("run git")
}

/// Like [`try_git`], but the call must succeed. Returns stdout without the trailing newline.
pub fn git(home: impl AsRef<Path>, cwd: &Path, args: &[&str]) -> String {
    let out = try_git(home, cwd, args);
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim_end().to_owned()
}

/// A disposable directory with an empty `home` inside it. `root` is the real path (`/var` is a
/// link to `/private/var` on macOS, and Git prints real paths).
pub struct Sandbox {
    pub root: PathBuf,
    _dir: tempfile::TempDir,
}

impl Sandbox {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("home")).unwrap();
        Sandbox { root, _dir: dir }
    }

    pub fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    pub fn git(&self, cwd: &Path, args: &[&str]) -> String {
        git(self.home(), cwd, args)
    }

    /// A repository `<root>/<name>` with one commit on `main`.
    pub fn repo(&self, name: &str) -> PathBuf {
        let dir = self.root.join(name);
        fs::create_dir_all(&dir).unwrap();
        self.git(&dir, &["init", "-q", "-b", "main"]);
        fs::write(dir.join("README"), "hello\n").unwrap();
        self.git(&dir, &["add", "-A"]);
        self.git(&dir, &["commit", "-q", "-m", "first"]);
        dir
    }

    /// A linked worktree `<root>/<name>` on a new branch, created by plain Git.
    pub fn linked(&self, repo: &Path, name: &str, branch: &str) -> PathBuf {
        let at = self.root.join(name);
        self.git(
            repo,
            &["worktree", "add", "-q", "-b", branch, at.to_str().unwrap()],
        );
        at
    }

    pub fn commit_file(&self, wt: &Path, file: &str, text: &str) {
        fs::write(wt.join(file), text).unwrap();
        self.git(wt, &["add", "-A"]);
        self.git(wt, &["commit", "-q", "-m", file]);
    }
}
