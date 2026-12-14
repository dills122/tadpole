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
            self.g_at(cwd, args, OLD);
        }

        /// Raw git with author and committer date `secs`. Reflog entries take the
        /// committer date, so a repository built at `OLD` is old throughout.
        fn g_at(&self, cwd: &Path, args: &[&str], secs: i64) {
            self.g_dated(cwd, args, secs, secs);
        }

        /// Raw git with separate author and committer dates, so commit time and
        /// reflog time can be told apart.
        fn g_dated(&self, cwd: &Path, args: &[&str], author: i64, committer: i64) {
            use crate::git::testutil::{checked, git_cmd_undated};
            let mut cmd = git_cmd_undated(&self.root.join("home"), cwd, args);
            let author = format!("{author} +0000");
            let committer = format!("{committer} +0000");
            cmd.env("GIT_AUTHOR_DATE", &author)
                .env("GIT_COMMITTER_DATE", &committer);
            checked(cmd, args);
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

    fn unix_secs(time: SystemTime) -> i64 {
        i64::try_from(time.duration_since(UNIX_EPOCH).unwrap().as_secs()).unwrap()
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
        fx.g_at(&repo, &["commit", "-q", "-m", "second"], OLD + 2000);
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

    // O2: the HEAD reflog time is a source of its own, newer than the commit author.
    #[test]
    fn the_head_reflog_beats_an_older_commit_author() {
        let fx = Fx::new();
        let repo = fx.old_repo();
        fx.g(&repo, &["branch", "other"]);
        fx.g_dated(&repo, &["checkout", "-q", "other"], OLD, OLD + 4000);
        set_mtime(&repo.join("a.txt"), OLD);
        set_mtime(&repo.join(".git/index"), OLD);
        assert_eq!(last_observed(&fx.git(), &repo), Some(OLD + 4000));
    }

    // O3: the newest commit author time is a source of its own, newer than the reflog.
    #[test]
    fn the_newest_commit_author_time_beats_an_older_reflog() {
        let fx = Fx::new();
        let repo = fx.old_repo();
        fs::write(repo.join("b.txt"), "b\n").unwrap();
        fx.g(&repo, &["add", "-A"]);
        fx.g_dated(
            &repo,
            &["commit", "-q", "-m", "future author"],
            OLD + 5000,
            OLD,
        );
        set_mtime(&repo.join("a.txt"), OLD);
        set_mtime(&repo.join("b.txt"), OLD);
        set_mtime(&repo.join(".git/index"), OLD);
        assert_eq!(last_observed(&fx.git(), &repo), Some(OLD + 5000));
    }

    // O4: only the newest of two HEAD reflog entries is read.
    #[test]
    fn only_the_newest_head_reflog_entry_is_read() {
        let fx = Fx::new();
        let repo = fx.old_repo();
        fx.g(&repo, &["branch", "other"]);
        fx.g_dated(&repo, &["checkout", "-q", "other"], OLD, OLD + 4000);
        set_mtime(&repo.join("a.txt"), OLD);
        set_mtime(&repo.join(".git/index"), OLD);
        // HEAD reflog now has OLD (first commit) and OLD + 4000 (checkout other).
        assert_eq!(last_observed(&fx.git(), &repo), Some(OLD + 4000));
    }

    // O5: a linked worktree's index lives under the common git dir, not <wt>/.git/index.
    #[test]
    fn a_linked_worktree_reads_its_index_from_the_common_git_dir() {
        let fx = Fx::new();
        let repo = fx.old_repo();
        let linked = fx.root.join("linked");
        fx.g(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                linked.to_str().unwrap(),
                "-b",
                "wt",
            ],
        );
        set_mtime(&linked.join("a.txt"), OLD);
        let index = repo.join(".git/worktrees/linked/index");
        assert!(index.is_file(), "linked worktree index missing");
        set_mtime(&index, OLD + 900);
        assert_eq!(last_observed(&fx.git(), &linked), Some(OLD + 900));
    }

    // O6: a tracked dangling symlink contributes its own lstat time, not nothing.
    #[test]
    fn a_tracked_dangling_symlink_uses_its_own_lstat_time() {
        let fx = Fx::new();
        let repo = fx.old_repo();
        let link = repo.join("dangling");
        std::os::unix::fs::symlink("missing-target", &link).unwrap();
        fx.g(&repo, &["add", "-A"]);
        fx.g(&repo, &["commit", "-q", "-m", "symlink"]);
        set_mtime(&repo.join("a.txt"), OLD);
        set_mtime(&repo.join(".git/index"), OLD);
        let link_time = unix_secs(fs::symlink_metadata(&link).unwrap().modified().unwrap());
        assert!(link_time > OLD);
        assert_eq!(last_observed(&fx.git(), &repo), Some(link_time));
    }

    // O6: a tracked symlink does not take its target's newer mtime.
    #[test]
    fn a_tracked_symlink_does_not_inherit_its_targets_time() {
        let fx = Fx::new();
        let repo = fx.old_repo();
        let target = fx.root.join("outside-target");
        fs::write(&target, "outside\n").unwrap();
        let link = repo.join("link");
        std::os::unix::fs::symlink("../outside-target", &link).unwrap();
        fx.g(&repo, &["add", "-A"]);
        fx.g(&repo, &["commit", "-q", "-m", "symlink"]);
        set_mtime(&repo.join("a.txt"), OLD);
        set_mtime(&repo.join(".git/index"), OLD);
        let link_time = unix_secs(fs::symlink_metadata(&link).unwrap().modified().unwrap());
        set_mtime(&target, link_time + 1000);
        assert_eq!(last_observed(&fx.git(), &repo), Some(link_time));
    }

    // O7: the tracked-file sample is bounded by SAMPLE_FILES and strided.
    #[test]
    fn the_tracked_file_sample_is_strided_and_bounded() {
        let fx = Fx::new();
        let repo = fx.root.join("big");
        fs::create_dir_all(&repo).unwrap();
        fx.g(&repo, &["init", "-q", "-b", "main"]);
        for i in 0..300 {
            fs::write(repo.join(format!("f{i:03}")), "x\n").unwrap();
        }
        fx.g(&repo, &["add", "-A"]);
        fx.g(&repo, &["commit", "-q", "-m", "many"]);
        for i in 0..300 {
            set_mtime(&repo.join(format!("f{i:03}")), OLD);
        }
        set_mtime(&repo.join(".git/index"), OLD);
        // 300 files -> step 2, sampling indices 0, 2, ..., 298; index 299 is skipped.
        set_mtime(&repo.join("f299"), OLD + 5000);
        assert_eq!(last_observed(&fx.git(), &repo), Some(OLD));
        // A sampled path (index 0) is still seen.
        set_mtime(&repo.join("f299"), OLD);
        set_mtime(&repo.join("f000"), OLD + 700);
        assert_eq!(last_observed(&fx.git(), &repo), Some(OLD + 700));
    }
}
