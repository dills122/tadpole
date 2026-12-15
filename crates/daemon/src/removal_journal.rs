//! The removal journal (issue #373, tenet 3: journal before you act).
//!
//! Every removal that reaches the destructive Git call writes a `remove` (or
//! `force-remove`) `Intent` line to `<common>/tadpole/removals.log` first, flushed to disk
//! with the same durable append the creation journal uses, after the directory that holds
//! `<common>/tadpole` has itself been flushed (a new directory's name is not durable until
//! its parent is). If either step fails, the removal does not happen: the caller reports a failure and nothing is touched.
//!
//! After Git answers, the line is closed from what Git's own listing **and the disk** say
//! (Git is the oracle, not the exit code; issue #528):
//!
//! | Git lists the worktree afterwards | Its folder | Closing line |
//! |---|---|---|
//! | no | gone | `Done` (removed) |
//! | yes | there, and Git did not say it failed to delete something | `Undone` (Git refused; nothing was removed) |
//! | Git was not called: a check after the `Intent` withdrew it ([`Entry::not_attempted`]) | | `Undone` (nothing was removed) |
//! | no | there | none: Git stopped part-way ([`After::Partly`]) |
//! | yes | gone | none: Git stopped part-way |
//! | yes | there, and Git said `failed to delete` | none: Git began deleting and stopped |
//! | could not be read | either | none |
//!
//! With no closing line the `Intent` stays open, so `tadpole doctor` keeps reporting the
//! removal (and, from Git and the disk, what it left) instead of the journal claiming
//! "removed" or "nothing was removed" for files Git only partly deleted. A partial
//! delete never gets a closing line of its own: a new state word would be a change to the
//! frozen `JournalState` type, and an open `Intent` already reads as "not finished".
//!
//! A line that cannot be written *after* the removal is ignored: the removal already
//! happened, and an `Intent` with no closing line is an honest "unfinished" for `doctor`.
//!
//! The file is separate from `journal.log` on purpose. Creation recovery classifies every
//! operation in `journal.log` and acts on the unfinished ones; a removal has nothing to
//! recover or undo, so it must never be mistaken for a half-built worktree. Lines hold the
//! operation id, step name and state only (no paths), like the creation journal. That
//! format is unchanged on purpose: a path field would make every older reader refuse the
//! new lines. The worktree's path goes in a side record, `removals.paths`
//! ([`tadpole_core::clone::removals`]), written **before** the `Intent` and best effort:
//! it only lets `tadpole doctor` say *which* worktree an open `Intent` was for, and a
//! removal never waits on it.

use std::fs;
use std::path::Path;

use tadpole_core::clone::journal::{new_op_id, sync_dir, FileJournal};
use tadpole_core::clone::removals::{observe, record_path, Observed};
use tadpole_core::git::Git;
use tadpole_core::types::{JournalState, OpId};

/// The file name inside `<common>/tadpole/`.
pub const FILE: &str = tadpole_core::clone::removals::FILE;

/// One journaled removal, opened by [`Entry::begin`].
pub struct Entry {
    journal: FileJournal,
    op: OpId,
    step: &'static str,
}

impl Entry {
    /// Writes the `Intent` line for `step` for the repository whose primary checkout is
    /// `repo_dir`; `worktree` is the one about to be removed (recorded for `doctor` only).
    /// `Err` is words for the person: nothing was removed, because the journal could not be
    /// written first.
    pub fn begin(
        git: &Git,
        repo_dir: &Path,
        step: &'static str,
        worktree: &Path,
    ) -> Result<Self, String> {
        Self::begin_with(git, repo_dir, step, worktree, sync_dir)
    }

    /// [`Entry::begin`] with the directory flush supplied, so a test can make it fail.
    ///
    /// Order: create `<common>/tadpole`, **flush `<common>`** (the directory that holds the
    /// new name; `create_dir_all` does not make it durable, and `FileJournal::append` only
    /// flushes the log's own directory), then write the `Intent`. The flush runs every time,
    /// not only when this call created the directory: an earlier attempt may have created
    /// it and failed before flushing. A failed flush refuses the removal (review checklist
    /// 2.4: journaled before it acts, and the journal must be durable).
    pub(crate) fn begin_with(
        git: &Git,
        repo_dir: &Path,
        step: &'static str,
        worktree: &Path,
        flush_dir: impl FnOnce(&Path) -> std::io::Result<()>,
    ) -> Result<Self, String> {
        let not_removed = |why: String| {
            format!("could not record the removal first ({why}), so nothing was removed")
        };
        let paths = git
            .repo_paths(repo_dir)
            .map_err(|e| not_removed(e.to_string()))?;
        let dir = paths.common_dir.join("tadpole");
        fs::create_dir_all(&dir).map_err(|e| not_removed(e.kind().to_string()))?;
        flush_dir(&paths.common_dir).map_err(|e| not_removed(e.kind().to_string()))?;
        let journal = FileJournal::at(dir.join(FILE));
        let op = new_op_id();
        // Before the Intent, so an Intent on disk has its path next to it. Best effort: the
        // path is information for `doctor`, not part of the safety path.
        let _ = record_path(&dir, &op, worktree);
        journal
            .append(&op, step, JournalState::Intent)
            .map_err(|e| not_removed(e.to_string()))?;
        Ok(Self { journal, op, step })
    }

    /// Closes the line `undone` without calling Git: a check made after the `Intent` was
    /// written withdrew the removal (issue #531 F6), so nothing was removed. Best effort,
    /// like every closing line.
    pub fn not_attempted(self) {
        let _ = self
            .journal
            .append(&self.op, self.step, JournalState::Undone);
    }

    /// Closes the line from what the Git call left: Git's error text (`None` when it
    /// exited zero), whether Git still lists the worktree, and whether its folder is there.
    /// See the module table. Returns what was found, so the caller reports the same thing
    /// the journal says.
    pub fn settle(
        self,
        git_error: Option<&str>,
        still_registered: Option<bool>,
        folder: Option<bool>,
    ) -> After {
        let after = after(git_error, still_registered, folder);
        let state = match after {
            After::Removed => JournalState::Done,
            After::NotRemoved => JournalState::Undone,
            After::Partly { .. } | After::Unknown => return after,
        };
        // Best effort, see the module docs.
        let _ = self.journal.append(&self.op, self.step, state);
        after
    }
}

/// What a removal's Git call left behind, read from Git and the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum After {
    /// Git no longer lists the worktree and its folder is gone.
    Removed,
    /// Git still lists it, its folder is there, and Git did not say it began deleting.
    NotRemoved,
    /// Git stopped part-way: the registration or the folder (or some of its files) went,
    /// not both. Some files may have been deleted.
    Partly {
        /// Git still lists the worktree.
        still_registered: bool,
        /// The worktree's folder is still there.
        folder_left: bool,
    },
    /// Git's listing or the folder could not be read.
    Unknown,
}

/// The module table as a function. `failed to delete` is the message Git prints (with
/// `LC_ALL=C`, which every removal call sets) when it began deleting files and could not
/// finish; Git's refusals before it deletes anything (changes, a lock) say something else.
fn after(git_error: Option<&str>, still_registered: Option<bool>, folder: Option<bool>) -> After {
    match observe(still_registered, folder) {
        Observed::Gone => After::Removed,
        Observed::Listed if git_error.is_some_and(|e| e.contains("failed to delete")) => {
            After::Partly {
                still_registered: true,
                folder_left: true,
            }
        }
        Observed::Listed => After::NotRemoved,
        Observed::Partly { still_listed } => After::Partly {
            still_registered: still_listed,
            folder_left: !still_listed,
        },
        Observed::Unknown => After::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// A real repository in a disposable directory (made-up names, no global config).
    fn repo() -> (tempfile::TempDir, std::path::PathBuf, Git) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let ok = Command::new("/usr/bin/git")
            .args(["init", "-q", "-b", "main"])
            .arg(&root)
            .env_clear()
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let git = Git::new().scrubbed(root.clone());
        (dir, root, git)
    }

    fn lines(repo: &Path) -> Vec<String> {
        fs::read_to_string(repo.join(".git/tadpole").join(FILE))
            .unwrap()
            .lines()
            .map(|l| l.split('\t').skip(1).collect::<Vec<_>>().join(" "))
            .collect()
    }

    #[test]
    fn the_intent_is_on_disk_before_anything_else_happens() {
        let (_dir, root, git) = repo();
        let wt = root.join("w");
        let entry = Entry::begin(&git, &root, "remove", &wt).unwrap();
        assert_eq!(lines(&root), ["remove intent"]);
        drop(entry);
        // Dropped without settling (a crash): the intent stays, unfinished.
        assert_eq!(lines(&root), ["remove intent"]);
    }

    #[test]
    fn git_listing_the_worktree_again_closes_the_line_as_undone() {
        let (_dir, root, git) = repo();
        let wt = root.join("w");
        Entry::begin(&git, &root, "remove", &wt).unwrap().settle(
            Some("fatal: contains modified or untracked files"),
            Some(true),
            Some(true),
        );
        assert_eq!(lines(&root), ["remove intent", "remove undone"]);
    }

    #[test]
    fn an_unreadable_listing_leaves_the_intent_open() {
        let (_dir, root, git) = repo();
        let wt = root.join("w");
        Entry::begin(&git, &root, "remove", &wt)
            .unwrap()
            .settle(None, None, Some(true));
        assert_eq!(lines(&root), ["remove intent"]);
    }

    #[test]
    fn a_gone_worktree_closes_the_line_as_done() {
        let (_dir, root, git) = repo();
        let wt = root.join("w");
        Entry::begin(&git, &root, "force-remove", &wt)
            .unwrap()
            .settle(None, Some(false), Some(false));
        assert_eq!(lines(&root), ["force-remove intent", "force-remove done"]);
    }

    #[test]
    fn a_closing_line_that_cannot_be_written_is_ignored_after_the_removal() {
        // The removal already happened; a failed closing write must not panic or lose the
        // result. Cover both closing states, Removed (Done) and NotRemoved (Undone).
        for (git_error, registered, folder, want) in [
            (None, Some(false), Some(false), After::Removed),
            (
                Some("fatal: '/x/w' is locked"),
                Some(true),
                Some(true),
                After::NotRemoved,
            ),
        ] {
            let (_dir, root, git) = repo();
            let wt = root.join("w");
            let entry = Entry::begin(&git, &root, "remove", &wt).unwrap();
            let log = root.join(".git/tadpole").join(FILE);
            // A directory where the log file goes makes the append fail.
            fs::remove_file(&log).unwrap();
            fs::create_dir(&log).unwrap();
            assert_eq!(entry.settle(git_error, registered, folder), want);
            assert!(log.is_dir(), "the failed append changed the log path");
        }
    }

    /// Issue #528: the exit code and the listing disagree, or the folder disagrees with
    /// the listing. None of these is "removed" or "nothing was removed": the Intent stays.
    #[test]
    fn a_partial_delete_leaves_the_intent_open_and_says_so() {
        let (_dir, root, git) = repo();
        let wt = root.join("w");
        let failed = Some("error: failed to delete '/x/w': Permission denied");
        for (registered, folder, want) in [
            (
                Some(false),
                Some(true),
                After::Partly {
                    still_registered: false,
                    folder_left: true,
                },
            ),
            (
                Some(true),
                Some(false),
                After::Partly {
                    still_registered: true,
                    folder_left: false,
                },
            ),
            (
                Some(true),
                Some(true),
                After::Partly {
                    still_registered: true,
                    folder_left: true,
                },
            ),
            (Some(false), None, After::Unknown),
        ] {
            let got = Entry::begin(&git, &root, "remove", &wt)
                .unwrap()
                .settle(failed, registered, folder);
            assert_eq!(got, want, "{registered:?} {folder:?}");
        }
        assert_eq!(lines(&root), ["remove intent"; 4]);
    }

    #[test]
    fn a_refusal_before_git_deletes_anything_is_undone_and_a_full_removal_done() {
        let (_dir, root, git) = repo();
        let wt = root.join("w");
        let refused = Entry::begin(&git, &root, "remove", &wt).unwrap().settle(
            Some("fatal: '/x/w' is locked"),
            Some(true),
            Some(true),
        );
        assert_eq!(refused, After::NotRemoved);
        let gone = Entry::begin(&git, &root, "remove", &wt).unwrap().settle(
            None,
            Some(false),
            Some(false),
        );
        assert_eq!(gone, After::Removed);
        assert_eq!(
            lines(&root),
            [
                "remove intent",
                "remove undone",
                "remove intent",
                "remove done"
            ]
        );
    }

    #[test]
    fn the_repository_directory_is_flushed_before_the_intent_is_written() {
        // Power loss after a removal must not lose the name `tadpole` inside the common
        // directory, or the Intent with it. The flush of the common directory happens
        // after the state directory exists and before the first line is written.
        let (_dir, root, git) = repo();
        let wt = root.join("w");
        let common = root.join(".git");
        let flushed = std::cell::RefCell::new(Vec::new());
        let entry = Entry::begin_with(&git, &root, "remove", &wt, |d| {
            flushed.borrow_mut().push((
                d.to_path_buf(),
                d.join("tadpole").is_dir(),
                d.join("tadpole").join(FILE).exists(),
            ));
            Ok(())
        });
        assert!(entry.is_ok());
        assert_eq!(*flushed.borrow(), [(common, true, false)]);
    }

    #[test]
    fn a_flush_that_fails_refuses_the_removal_and_writes_no_intent() {
        let (_dir, root, git) = repo();
        let wt = root.join("w");
        let err = Entry::begin_with(&git, &root, "remove", &wt, |_| {
            Err(std::io::Error::from_raw_os_error(libc::EIO))
        })
        .err()
        .expect("a failed flush must refuse");
        assert!(err.contains("nothing was removed"), "{err}");
        assert!(
            !root.join(".git/tadpole").join(FILE).exists(),
            "no line is written when the directory entry is not durable"
        );
    }

    #[test]
    fn the_repository_directory_is_flushed_every_time_not_only_when_it_was_just_created() {
        // A directory left by an earlier attempt whose flush failed is not trusted.
        let (_dir, root, git) = repo();
        let wt = root.join("w");
        let mut flushes = 0;
        for _ in 0..2 {
            Entry::begin_with(&git, &root, "remove", &wt, |_| {
                flushes += 1;
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(flushes, 2);
    }

    #[test]
    fn the_worktree_path_is_recorded_beside_the_intent_and_the_log_format_is_unchanged() {
        let (_dir, root, git) = repo();
        let wt = root.join("w\tone");
        Entry::begin(&git, &root, "remove", &wt).unwrap();
        // The log itself still holds three fields and no path.
        let raw = fs::read_to_string(root.join(".git/tadpole").join(FILE)).unwrap();
        assert_eq!(raw.matches('\t').count(), 2, "{raw:?}");
        assert!(!raw.contains("one"), "{raw:?}");
        let open = tadpole_core::clone::removals::open_removals(&root.join(".git")).open;
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].step, "remove");
        assert_eq!(open[0].path.as_deref(), Some(wt.as_path()));
    }

    #[test]
    fn a_side_record_that_cannot_be_written_does_not_stop_the_removal() {
        let (_dir, root, git) = repo();
        // A directory where the side record should be.
        let state = root.join(".git/tadpole");
        fs::create_dir_all(state.join(tadpole_core::clone::removals::PATHS_FILE)).unwrap();
        let wt = root.join("w");
        Entry::begin(&git, &root, "remove", &wt).unwrap();
        assert_eq!(lines(&root), ["remove intent"]);
        let open = tadpole_core::clone::removals::open_removals(&root.join(".git")).open;
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].path, None);
    }

    #[test]
    fn a_closed_removal_is_not_open_and_an_unsettled_one_is() {
        let (_dir, root, git) = repo();
        let wt = root.join("w");
        Entry::begin(&git, &root, "remove", &wt)
            .unwrap()
            .settle(None, Some(false), Some(false));
        Entry::begin(&git, &root, "force-remove", &wt)
            .unwrap()
            .settle(None, None, Some(true));
        let open = tadpole_core::clone::removals::open_removals(&root.join(".git")).open;
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].step, "force-remove");
    }

    #[test]
    fn creation_recovery_never_sees_removals() {
        let (_dir, root, git) = repo();
        let wt = root.join("w");
        Entry::begin(&git, &root, "remove", &wt).unwrap();
        assert!(!root.join(".git/tadpole/journal.log").exists());
    }
}
