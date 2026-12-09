//! Test helpers: disposable directories and tiny repositories built with raw
//! `git`, independent of the wrappers under test. Nothing here touches the
//! owner's repositories or global Git config.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use super::Git;

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Disposable directory under the system temp dir, removed on drop.
pub struct Scratch {
    path: PathBuf,
}

impl Scratch {
    pub fn new(label: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("tadpole-git-{label}-{}-{n}", std::process::id()));
        fs::create_dir_all(&path).expect("create scratch dir");
        // Git prints real paths; /var is a symlink to /private/var on macOS.
        let path = path.canonicalize().expect("canonicalize scratch dir");
        fs::create_dir_all(path.join("home")).expect("create home");
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn home(&self) -> PathBuf {
        self.path.join("home")
    }

    /// A wrapper handle with a scrubbed environment rooted in this scratch dir.
    pub fn git(&self) -> Git {
        Git::new().scrubbed(self.home())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Runs raw `git` with a clean environment; panics on failure. Returns stdout.
pub fn git_raw<S: AsRef<OsStr>>(home: &Path, cwd: &Path, args: &[S]) -> String {
    checked(git_cmd(home, cwd, args), args)
}

/// Like [`git_raw`] but without the fixed author and committer dates, for tests
/// whose commits must carry the wall clock (or set their own dates).
pub fn git_raw_undated<S: AsRef<OsStr>>(home: &Path, cwd: &Path, args: &[S]) -> String {
    checked(git_cmd_undated(home, cwd, args), args)
}

/// Runs `cmd` (built from `args`), panics with Git's stderr on failure, and
/// returns stdout without trailing whitespace.
pub fn checked<S: AsRef<OsStr>>(mut cmd: Command, args: &[S]) -> String {
    let out = cmd.output().expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args.iter()
            .map(|a| a.as_ref().to_string_lossy())
            .collect::<Vec<_>>(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim_end().to_string()
}

pub fn git_cmd<S: AsRef<OsStr>>(home: &Path, cwd: &Path, args: &[S]) -> Command {
    let mut c = git_cmd_undated(home, cwd, args);
    c.env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z");
    c
}

/// The scrubbed raw-git command with no date variables set.
pub fn git_cmd_undated<S: AsRef<OsStr>>(home: &Path, cwd: &Path, args: &[S]) -> Command {
    let mut c = Command::new("/usr/bin/git");
    c.current_dir(cwd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .env("LC_ALL", "C")
        .args(args);
    c
}

/// A repository with `main` checked out, built under a [`Scratch`].
pub struct TestRepo {
    pub scratch: Scratch,
    pub dir: PathBuf,
}

impl TestRepo {
    /// Empty repository on `main`, no commits yet.
    pub fn unborn(label: &str) -> Self {
        let scratch = Scratch::new(label);
        let dir = scratch.path().join("repo");
        fs::create_dir(&dir).expect("create repo dir");
        git_raw(&scratch.home(), &dir, &["init", "-q", "-b", "main"]);
        Self { scratch, dir }
    }

    /// Repository with one commit containing `README`, `sp ace/f.txt` and `ü/ö.txt`.
    pub fn with_commit(label: &str) -> Self {
        let r = Self::unborn(label);
        r.write("README", "readme\n");
        r.write("sp ace/f.txt", "spaced\n");
        r.write("ü/ö.txt", "unicode\n");
        r.commit_all("first");
        r
    }

    pub fn home(&self) -> PathBuf {
        self.scratch.home()
    }

    pub fn git(&self) -> Git {
        self.scratch.git()
    }

    pub fn write(&self, rel: &str, content: &str) {
        let p = self.dir.join(rel);
        fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        fs::write(p, content).expect("write file");
    }

    /// Runs raw git in the repository.
    pub fn g<S: AsRef<OsStr>>(&self, args: &[S]) -> String {
        git_raw(&self.home(), &self.dir, args)
    }

    /// Runs raw git in another directory (for example a linked worktree).
    pub fn g_in<S: AsRef<OsStr>>(&self, cwd: &Path, args: &[S]) -> String {
        git_raw(&self.home(), cwd, args)
    }

    pub fn commit_all(&self, msg: &str) -> String {
        self.g(&["add", "-A"]);
        self.g(&["commit", "-q", "-m", msg]);
        self.head()
    }

    pub fn head(&self) -> String {
        self.g(&["rev-parse", "HEAD"])
    }
}
