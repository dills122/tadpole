//! Test fixtures shared by the daemon's test modules: one scrubbed plain-Git runner, one
//! disposable sandbox with a registry, the worktree shapes the tests build, and one
//! enroller. Test code only (`#[cfg(test)]` at the `mod` line).
//!
//! Plain Git is the oracle, so every call runs `/usr/bin/git` with a cleared environment, a
//! private `HOME`, no global or system config, no prompts and a fixed author.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tadpole_core::types::{Capability, Support, VolumeId};

use crate::enroll::{EnrollOutcome, Enroller};
use crate::registry::{Registry, RepoRecord};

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

/// A disposable directory with an empty `home` and `db` inside it. `root` is the real path
/// (`/var` is a link to `/private/var` on macOS, and Git prints real paths).
pub struct Sandbox {
    pub root: PathBuf,
    _dir: Option<tempfile::TempDir>,
}

impl Sandbox {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("home")).unwrap();
        fs::create_dir_all(root.join("db")).unwrap();
        Sandbox {
            root,
            _dir: Some(dir),
        }
    }

    /// The sandbox at `root` that another process made (a test's child process). Dropping
    /// this one deletes nothing: the process that made it owns it.
    pub fn reopen(root: PathBuf) -> Self {
        Sandbox { root, _dir: None }
    }

    pub fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    pub fn git(&self, cwd: &Path, args: &[&str]) -> String {
        git(self.home(), cwd, args)
    }

    /// The daemon's own Git runner, scrubbed to this sandbox's `home`.
    pub fn scrubbed_git(&self) -> tadpole_core::git::Git {
        tadpole_core::git::Git::new().scrubbed(self.home())
    }

    /// The registry at `<root>/db/registry.db`, opened again on every call.
    pub fn registry(&self) -> Registry {
        Registry::open(&self.root.join("db/registry.db")).unwrap()
    }

    /// A repository `<root>/<name>` with one commit on `main`.
    pub fn repo(&self, name: &str) -> PathBuf {
        self.repo_at(&self.root.join(name))
    }

    /// A repository at `dir` (anywhere, such as on a disk image) with one commit on `main`.
    pub fn repo_at(&self, dir: &Path) -> PathBuf {
        let dir = dir.to_path_buf();
        fs::create_dir_all(&dir).unwrap();
        self.git(&dir, &["init", "-q", "-b", "main"]);
        fs::write(dir.join("README"), "hello\n").unwrap();
        self.git(&dir, &["add", "-A"]);
        self.git(&dir, &["commit", "-q", "-m", "first"]);
        dir
    }

    /// A linked worktree `<root>/<name>` on a new branch, created by plain Git.
    pub fn linked(&self, repo: &Path, name: &str, branch: &str) -> PathBuf {
        self.linked_at(repo, &self.root.join(name), branch)
    }

    /// A linked worktree at `at` on a new branch, created by plain Git.
    pub fn linked_at(&self, repo: &Path, at: &Path, branch: &str) -> PathBuf {
        self.git(
            repo,
            &["worktree", "add", "-q", "-b", branch, at.to_str().unwrap()],
        );
        at.to_path_buf()
    }

    /// A linked worktree `<root>/<rel>` on branch `name` with one commit (`<name>.txt`) that
    /// is not in `main`.
    pub fn unmerged(&self, repo: &Path, rel: &str, name: &str) -> PathBuf {
        let at = self.linked(repo, rel, name);
        fs::write(at.join(format!("{name}.txt")), "work\n").unwrap();
        self.git(&at, &["add", "-A"]);
        self.git(&at, &["commit", "-q", "-m", name]);
        at
    }

    /// A linked worktree `<root>/<rel>` whose branch `name` gained a commit and was merged
    /// into `main`: the one shape that can be ready to remove.
    pub fn merged(&self, repo: &Path, rel: &str, name: &str) -> PathBuf {
        let at = self.unmerged(repo, rel, name);
        self.git(repo, &["merge", "-q", "--no-ff", "-m", name, name]);
        at
    }

    /// A linked worktree `<root>/<rel>` with a commit that is not in `main` and an untracked
    /// file.
    pub fn dirty(&self, repo: &Path, rel: &str, name: &str) -> PathBuf {
        let at = self.unmerged(repo, rel, name);
        fs::write(at.join("notes.txt"), "mine\n").unwrap();
        at
    }

    /// Whether Git itself still lists `wt` as a worktree of `repo`: proves nothing was
    /// removed or pruned behind its back.
    pub fn registered(&self, repo: &Path, wt: &Path) -> bool {
        self.git(repo, &["worktree", "list", "--porcelain"])
            .lines()
            .any(|l| l.strip_prefix("worktree ").map(Path::new) == Some(wt))
    }

    /// A Git that runs `/usr/bin/git`, except for the `sh` `case` `arms` matched against
    /// ` <args> ` first.
    pub fn git_wrapper(&self, arms: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = self.root.join("git-wrapper");
        fs::write(
            &p,
            format!("#!/bin/sh\ncase \" $* \" in\n{arms}\nesac\nexec /usr/bin/git \"$@\"\n"),
        )
        .unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    pub fn commit_file(&self, wt: &Path, file: &str, text: &str) {
        fs::write(wt.join(file), text).unwrap();
        self.git(wt, &["add", "-A"]);
        self.git(wt, &["commit", "-q", "-m", file]);
    }

    /// An enroller with the scrubbed Git runner and a probe like the real one: it reports the
    /// device the path is on, and answers `support` for it.
    pub fn enroller_with(&self, support: fn(&Path) -> Support) -> Enroller {
        Enroller::with_probe(
            self.scrubbed_git(),
            Box::new(move |p| {
                Ok(Capability {
                    volume: VolumeId(fs::metadata(p).unwrap().dev()),
                    support: support(p),
                })
            }),
        )
    }

    /// An enroller that finds every path supported.
    pub fn enroller(&self) -> Enroller {
        self.enroller_with(|_| Support::Supported)
    }

    /// Enroll `path` (or find it already enrolled) and return the repository row.
    pub fn enroll(&self, reg: &mut Registry, path: &Path) -> RepoRecord {
        match self.enroller().enroll(reg, path).expect("enroll") {
            EnrollOutcome::Enrolled { repo, .. } | EnrollOutcome::AlreadyEnrolled { repo, .. } => {
                repo
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    /// Enroll the way the server's handler does: registry, then the `enabled` marker.
    pub fn enroll_enabled(&self, reg: &mut Registry, path: &Path) -> RepoRecord {
        let repo = self.enroll(reg, path);
        crate::marker::write(&repo.common_dir, crate::marker::Marker::Enabled).unwrap();
        repo
    }
}

/// What the shim leaves while it creates `wt` and has not finished: the operation record
/// `<common_dir>/tadpole/ops/<op>` (NUL-separated keys and values), and no marker.
pub fn unfinished_creation(common_dir: &Path, op: &str, wt: &Path) {
    let ops = common_dir.join("tadpole/ops");
    fs::create_dir_all(&ops).unwrap();
    let mut rec = Vec::new();
    for (k, v) in [
        ("worktree", wt.to_str().unwrap()),
        ("staging", "/nonexistent-staging"),
        ("kind", "create"),
    ] {
        rec.extend_from_slice(k.as_bytes());
        rec.push(0);
        rec.extend_from_slice(v.as_bytes());
        rec.push(0);
    }
    fs::write(ops.join(op), rec).unwrap();
}
