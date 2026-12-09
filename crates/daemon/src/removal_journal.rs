//! The removal journal (issue #373, tenet 3: journal before you act).
//!
//! Every removal that reaches the destructive Git call writes a `remove` (or
//! `force-remove`) `Intent` line to `<common>/tadpole/removals.log` first, flushed to disk
//! with the same durable append the creation journal uses. If that line cannot be written,
//! the removal does not happen: the caller reports a failure and nothing is touched.
//!
//! After Git answers, the line is closed from what Git's own listing says (Git is the
//! oracle, not the exit code):
//!
//! | Git lists the worktree afterwards | Closing line |
//! |---|---|
//! | no | `Done` (removed) |
//! | yes | `Undone` (Git refused; nothing was removed) |
//! | could not be read | none: the `Intent` stays, so the operation reads as unfinished |
//!
//! A line that cannot be written *after* the removal is ignored: the removal already
//! happened, and an `Intent` with no closing line is an honest "unfinished" for `doctor`.
//!
//! The file is separate from `journal.log` on purpose. Creation recovery classifies every
//! operation in `journal.log` and acts on the unfinished ones; a removal has nothing to
//! recover or undo, so it must never be mistaken for a half-built worktree. Lines hold the
//! operation id, step name and state only (no paths), like the creation journal.

use std::fs;
use std::path::Path;

use tadpole_core::clone::journal::{new_op_id, FileJournal};
use tadpole_core::git::Git;
use tadpole_core::types::{JournalState, OpId};

/// The file name inside `<common>/tadpole/`.
pub const FILE: &str = "removals.log";

/// One journaled removal, opened by [`Entry::begin`].
pub struct Entry {
    journal: FileJournal,
    op: OpId,
    step: &'static str,
}

impl Entry {
    /// Writes the `Intent` line for `step` for the repository whose primary checkout is
    /// `repo_dir`. `Err` is words for the person: nothing was removed, because the journal
    /// could not be written first.
    pub fn begin(git: &Git, repo_dir: &Path, step: &'static str) -> Result<Self, String> {
        let not_removed = |why: String| {
            format!("could not record the removal first ({why}), so nothing was removed")
        };
        let paths = git
            .repo_paths(repo_dir)
            .map_err(|e| not_removed(e.to_string()))?;
        let dir = paths.common_dir.join("tadpole");
        fs::create_dir_all(&dir).map_err(|e| not_removed(e.kind().to_string()))?;
        let journal = FileJournal::at(dir.join(FILE));
        let op = new_op_id();
        journal
            .append(&op, step, JournalState::Intent)
            .map_err(|e| not_removed(e.to_string()))?;
        Ok(Self { journal, op, step })
    }

    /// Closes the line from Git's listing after the call: see the module table.
    pub fn settle(self, still_registered: Option<bool>) {
        let state = match still_registered {
            Some(false) => JournalState::Done,
            Some(true) => JournalState::Undone,
            None => return,
        };
        // Best effort, see the module docs.
        let _ = self.journal.append(&self.op, self.step, state);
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
        let entry = Entry::begin(&git, &root, "remove").unwrap();
        assert_eq!(lines(&root), ["remove intent"]);
        drop(entry);
        // Dropped without settling (a crash): the intent stays, unfinished.
        assert_eq!(lines(&root), ["remove intent"]);
    }

    #[test]
    fn git_listing_the_worktree_again_closes_the_line_as_undone() {
        let (_dir, root, git) = repo();
        Entry::begin(&git, &root, "remove")
            .unwrap()
            .settle(Some(true));
        assert_eq!(lines(&root), ["remove intent", "remove undone"]);
    }

    #[test]
    fn an_unreadable_listing_leaves_the_intent_open() {
        let (_dir, root, git) = repo();
        Entry::begin(&git, &root, "remove").unwrap().settle(None);
        assert_eq!(lines(&root), ["remove intent"]);
    }

    #[test]
    fn a_gone_worktree_closes_the_line_as_done() {
        let (_dir, root, git) = repo();
        Entry::begin(&git, &root, "force-remove")
            .unwrap()
            .settle(Some(false));
        assert_eq!(lines(&root), ["force-remove intent", "force-remove done"]);
    }

    #[test]
    fn creation_recovery_never_sees_removals() {
        let (_dir, root, git) = repo();
        Entry::begin(&git, &root, "remove").unwrap();
        assert!(!root.join(".git/tadpole/journal.log").exists());
    }
}
