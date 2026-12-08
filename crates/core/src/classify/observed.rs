//! Last observed activity of a worktree, read from the worktree itself (cleanup fix, #166).
//!
//! The registry records activity only when the shim or the daemon saw something, so a
//! worktree nobody ran a command in through Tadpole has no recorded time and its activity
//! stays `unknown` forever. This module reads a substitute from Git and the disk: the
//! newest of
//!
//! - the time of the newest entry of the worktree's own `HEAD` reflog (a checkout, a commit,
//!   or the creation of the worktree),
//! - the modification time of the worktree's index (Git rewrites it when it stages or
//!   refreshes files),
//! - the author time of the newest commit on the checked-out history, and
//! - the newest modification time among a bounded sample of tracked files.
//!
//! [inferred] It is a lower bound on how recently somebody worked there, never proof that
//! nobody did, so it is used only to **push readiness away**: the caller takes the later of
//! this and the registry's own time, and the activity rules (item 4.4) still demand a
//! positive idle check, so an old time here never makes a worktree ready by itself. A
//! source that cannot be read is skipped, never read as old.

use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::UNIX_EPOCH;

use crate::git::Git;

/// How many tracked files are looked at. Evenly spread over `git ls-files`, so a large
/// checkout costs the same as a small one.
const SAMPLE_FILES: usize = 256;

/// The newest observed time, in seconds since the Unix epoch, or `None` when no source
/// could be read.
pub fn last_observed(git: &Git, worktree: &Path) -> Option<i64> {
    [
        head_reflog_time(git, worktree),
        index_mtime(git, worktree),
        newest_commit_time(git, worktree),
        newest_tracked_mtime(git, worktree),
    ]
    .into_iter()
    .flatten()
    .max()
}

fn run(git: &Git, cwd: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new(git.spawn_path())
        .current_dir(cwd)
        .env_clear()
        .envs(git.child_env())
        .arg("--no-optional-locks")
        .args(args.iter().map(OsStr::new))
        .stdin(Stdio::null())
        .output()
        .ok()?;
    (out.status.code() == Some(0)).then_some(out.stdout)
}

/// Time of the newest entry of the worktree's own `HEAD` reflog, from the entry's
/// selector (`HEAD@{<unix-seconds>}`), not from the commit's date.
fn head_reflog_time(git: &Git, wt: &Path) -> Option<i64> {
    let out = run(
        git,
        wt,
        &[
            "reflog",
            "show",
            "--date=unix",
            "-1",
            "--format=%gd",
            "HEAD",
        ],
    )?;
    let text = String::from_utf8_lossy(&out);
    text.trim()
        .rsplit_once("@{")?
        .1
        .strip_suffix('}')?
        .parse()
        .ok()
}

fn index_mtime(git: &Git, wt: &Path) -> Option<i64> {
    mtime_secs(&git.git_path(wt, "index").ok()?)
}

fn newest_commit_time(git: &Git, wt: &Path) -> Option<i64> {
    let out = run(git, wt, &["log", "-1", "--format=%at", "HEAD"])?;
    String::from_utf8_lossy(&out).trim().parse().ok()
}

fn newest_tracked_mtime(git: &Git, wt: &Path) -> Option<i64> {
    let out = run(git, wt, &["ls-files", "-z"])?;
    let files: Vec<&[u8]> = out.split(|b| *b == 0).filter(|f| !f.is_empty()).collect();
    if files.is_empty() {
        return None;
    }
    let step = files.len().div_ceil(SAMPLE_FILES).max(1);
    files
        .iter()
        .step_by(step)
        .filter_map(|f| {
            let name = std::str::from_utf8(f).ok()?;
            mtime_secs(&wt.join(name))
        })
        .max()
}

fn mtime_secs(path: &Path) -> Option<i64> {
    let modified = std::fs::symlink_metadata(path).ok()?.modified().ok()?;
    match modified.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).ok(),
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime};

    const OLD: i64 = 1_577_836_800; // 2020-01-01T00:00:00Z

    struct Fx {
        root: PathBuf,
        _dir: tempfile::TempDir,
    }

    impl Fx {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            fs::create_dir_all(root.join("home")).unwrap();
            Fx { root, _dir: dir }
        }

        fn git(&self) -> Git {
            Git::new().scrubbed(self.root.join("home"))
        }

        fn g(&self, cwd: &Path, args: &[&str]) {
            let date = format!("{OLD} +0000");
            let out = Command::new("/usr/bin/git")
                .args(args)
                .current_dir(cwd)
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("HOME", self.root.join("home"))
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_SYSTEM", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
                // Reflog entries take the committer date, so the whole history is old.
                .env("GIT_AUTHOR_DATE", &date)
                .env("GIT_COMMITTER_DATE", &date)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }

        /// A repository whose commit, reflog, index and file are all dated `OLD`.
        fn old_repo(&self) -> PathBuf {
            let repo = self.root.join("repo");
            fs::create_dir_all(&repo).unwrap();
            self.g(&repo, &["init", "-q", "-b", "main"]);
            fs::write(repo.join("a.txt"), "a\n").unwrap();
            self.g(&repo, &["add", "-A"]);
            self.g(&repo, &["commit", "-q", "-m", "first"]);
            set_mtime(&repo.join("a.txt"), OLD);
            set_mtime(&repo.join(".git/index"), OLD);
            repo
        }
    }

    fn set_mtime(path: &Path, secs: i64) {
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(u64::try_from(secs).unwrap());
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(at)
            .unwrap();
    }

    #[test]
    fn a_quiet_worktree_reads_as_its_own_old_history() {
        let fx = Fx::new();
        let repo = fx.old_repo();
        assert_eq!(last_observed(&fx.git(), &repo), Some(OLD));
    }

    #[test]
    fn the_newest_source_wins() {
        let fx = Fx::new();
        let repo = fx.old_repo();

        set_mtime(&repo.join("a.txt"), OLD + 500);
        assert_eq!(last_observed(&fx.git(), &repo), Some(OLD + 500));

        set_mtime(&repo.join(".git/index"), OLD + 900);
        assert_eq!(last_observed(&fx.git(), &repo), Some(OLD + 900));

        // A later commit moves the reflog and the commit time together.
        fs::write(repo.join("b.txt"), "b\n").unwrap();
        fx.g(&repo, &["add", "-A"]);
        let date = format!("{} +0000", OLD + 2000);
        let out = Command::new("/usr/bin/git")
            .args(["commit", "-q", "-m", "second"])
            .current_dir(&repo)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", fx.root.join("home"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .output()
            .unwrap();
        assert!(out.status.success());
        set_mtime(&repo.join("a.txt"), OLD);
        set_mtime(&repo.join("b.txt"), OLD);
        set_mtime(&repo.join(".git/index"), OLD);
        assert_eq!(last_observed(&fx.git(), &repo), Some(OLD + 2000));
    }

    #[test]
    fn a_directory_that_is_not_a_repository_has_no_observation() {
        let fx = Fx::new();
        let plain = fx.root.join("plain");
        fs::create_dir_all(&plain).unwrap();
        assert_eq!(last_observed(&fx.git(), &plain), None);
        assert_eq!(last_observed(&fx.git(), &fx.root.join("missing")), None);
    }
}
