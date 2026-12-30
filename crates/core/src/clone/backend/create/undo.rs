//! Takes back a creation that stopped, when what goes is provably our own.
//!
//! # Order
//!
//! Both ways back, `undo_registration` and `take_back`, begin alike:
//!
//! 1. The new directory must hold nothing but Git's `.git` file. Otherwise
//!    nothing is taken.
//! 2. Git's file goes, then the directory with `rmdir`, which refuses one that
//!    holds anything. If it refuses, everything is kept and Git's file is written
//!    back; a failure to write it is not reported.
//! 3. Git's `locked` goes, then plain `git worktree remove` drops the
//!    registration. Never `--force`.
//!
//! Then `undo_registration` deletes the branch, only if Git made it for this
//! request and it still points where Git put it. `take_back` keeps the branch, as
//! plain Git does on Ctrl-C; it removes staging and scaffolding, journals the
//! steps `Undone`, and removes the record last. `abandon`, for when nothing is
//! registered (any more), also journals `Undone` before the record goes.
//!
//! # What is kept
//!
//! A failure or a cancel after registration stops running Git children and keeps
//! the worktree, staging and operation record. A cancel while the new directory
//! still holds only Git's `.git` file (every file still in private staging)
//! instead takes the worktree back, and the result is `Busy` (#629). The view of
//! a kept worktree reports `Coverage::Pending`. Nothing else is deleted by the
//! operation itself.
//!
//! A kept worktree keeps whichever of `index.lock` and `locked` the creation had
//! not released yet: both, until the move of a hidden build or `finish`. If
//! `finish` fails after releasing them (the marker cannot be written on a full
//! disk, say), the worktree is kept without locks. Its tree and index are complete
//! by then, so a commit there loses nothing; recovery finds the moved `HEAD`.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::Path;

use super::operation::{Cx, Fail};
use crate::backend::JournalReader;
use crate::clone::backend::admin::git_dir_of;
use crate::clone::backend::disk::{canon, exists};
use crate::clone::backend::git_calls::run_git;
use crate::clone::backend::guard::{release_init_lock, take_guard};
use crate::clone::journal::remove_op_record;
use crate::types::{BackendError, CommitId, JournalState};

impl Cx<'_> {
    /// Takes back the registration `register` just made: the worktree directory
    /// (only if it holds nothing but Git's `.git` file), its admin entry, and
    /// the branch Git created for it (only if it still points where Git put
    /// it, and did not exist before: a branch `-B` reset stays where Git reset
    /// it, and the plain Git that runs next resets it again). Anything else found is left as found and the failure says so.
    ///
    /// Never `git worktree remove --force`, which deletes whatever is in the
    /// folder: in-place, the folder is visible under its final name, and an
    /// editor watching the parent may write into it at any moment (#512 F9).
    /// Git's `.git` file goes, then the folder with `rmdir`, which refuses a
    /// folder that holds anything; then plain `git worktree remove` drops the
    /// admin entry of the now-missing folder, and refuses if one reappeared.
    pub(super) fn undo_registration(
        &self,
        anchor: &Path,
        wt: &Path,
        branch: Option<&str>,
        head: &CommitId,
    ) -> Result<(), Fail> {
        let held_more = || {
            Fail::Other(
                "start point moved, but the new worktree holds more than Git's own file".into(),
            )
        };
        let only_git_file = fs::read_dir(wt)
            .map(|d| d.flatten().all(|e| e.file_name() == ".git"))
            .unwrap_or(false);
        if !only_git_file {
            return Err(held_more());
        }
        self.hook("undo-checked");
        let admin = git_dir_of(wt);
        let dot_git = wt.join(".git");
        let link = fs::read(&dot_git)
            .map_err(|e| Fail::Other(format!("start point moved; worktree .git: {}", e.kind())))?;
        fs::remove_file(&dot_git)
            .map_err(|e| Fail::Other(format!("start point moved; worktree .git: {}", e.kind())))?;
        if fs::remove_dir(wt).is_err() {
            // Something was written in since the check: put Git's file back, so the
            // folder stays the worktree Git lists, and keep everything.
            let _ = fs::write(&dot_git, &link);
            return Err(held_more());
        }
        // Git refuses to remove a worktree that is still locked `initializing`.
        if let Some(admin) = &admin {
            release_init_lock(admin)
                .map_err(|e| Fail::Other(format!("start point moved; unlock: {}", e.kind())))?;
        }
        self.git(
            anchor,
            &[OsStr::new("worktree"), OsStr::new("remove"), wt.as_os_str()],
            None,
        )?;
        if let Some(name) = branch.filter(|_| !self.branch_args.existed) {
            let ours = self
                .git
                .rev_parse(anchor, &format!("refs/heads/{name}"))
                .ok()
                .flatten()
                .is_some_and(|c| c == *head);
            if ours {
                self.git(
                    anchor,
                    &[
                        OsStr::new("branch"),
                        OsStr::new("-D"),
                        OsStr::new("--quiet"),
                        OsStr::new(name),
                    ],
                    None,
                )?;
            }
        }
        Ok(())
    }

    /// Steps journaled for this operation that are not yet `Undone`, set
    /// `Undone`: the operation built nothing that remains.
    fn journal_undone(&self) {
        let mut steps: Vec<String> = Vec::new();
        for e in self.journal.entries().unwrap_or_default() {
            if e.op_id != self.op {
                continue;
            }
            steps.retain(|s| *s != e.step);
            if e.state != JournalState::Undone {
                steps.push(e.step);
            }
        }
        if steps.is_empty() {
            steps.push("register".to_owned());
        }
        for step in steps {
            let _ = self.journal.append(&self.op, &step, JournalState::Undone);
        }
    }

    /// A cancel (the shim's SIGINT or SIGTERM) arrived while the worktree was
    /// half made. Plain Git, stopped this way, removes the new worktree and
    /// keeps the branch it made; this does the same when it can prove the
    /// directory holds nothing but Git's `.git` file (every file is still in
    /// private staging): the directory, Git's registration, the operation's
    /// scaffolding and its record go, the branch stays. Anything else, and
    /// nothing is taken: the worktree stays guarded and recorded for recovery
    /// (#629). True when it was taken back.
    ///
    /// The directory goes as in `undo_registration`: Git's file, then `rmdir`,
    /// which refuses a directory that holds anything (#512 F9), then plain
    /// `git worktree remove` of the missing directory. Never `--force`.
    pub(super) fn take_back(&self, anchor: &Path) -> bool {
        let wt = self.layout.worktree.as_path();
        let only_git_file = fs::read_dir(wt)
            .map(|d| d.flatten().all(|e| e.file_name() == ".git"))
            .unwrap_or(false);
        let Some(admin) = git_dir_of(wt).filter(|_| only_git_file) else {
            return false;
        };
        let dot_git = wt.join(".git");
        let Ok(link) = fs::read(&dot_git) else {
            return false;
        };
        if fs::remove_file(&dot_git).is_err() {
            return false;
        }
        if fs::remove_dir(wt).is_err() {
            // Something was written in since the check: put Git's file back and
            // keep everything.
            let _ = fs::write(&dot_git, &link);
            return false;
        }
        // The directory is gone. Git refuses to remove a locked worktree; the
        // lock is the operation's own. The cancel token is set, so this Git
        // runs without it.
        let removed = release_init_lock(&admin).is_ok()
            && run_git(
                &self.git.without_cancel(),
                anchor,
                &[OsStr::new("worktree"), OsStr::new("remove"), wt.as_os_str()],
                None,
                None,
            )
            .is_ok_and(|o| o.code == Some(0));
        if !removed {
            // A registration without its directory: the record stays, and
            // recovery rolls it back as a worktree removed from outside.
            return false;
        }
        // Staging is private and the operation's own; the scaffolding is empty.
        match fs::remove_dir_all(&self.layout.stage) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return false,
            _ => {}
        }
        if let Some(holder) = &self.layout.holder {
            let _ = fs::remove_dir(holder);
        }
        let _ = fs::remove_dir(&self.layout.op_dir);
        self.journal_undone();
        let _ = remove_op_record(&self.common, &self.op);
        true
    }

    /// Cleans up after a failed `register`: if Git left nothing behind the
    /// attempt is undone and reported precisely; otherwise it stays visible.
    pub(super) fn fail_registration(
        &self,
        anchor: &Path,
        wt: &Path,
        branch: Option<&str>,
        fail: Fail,
    ) -> BackendError {
        // The creation's own handle carries the cancel token, which a cancel has
        // already set: it would start nothing, and a failed look must not read
        // as "registered" (#565). One short read-only call with a handle that
        // is not cancelled; if even that fails, stay visible (the safe side).
        let registered = self
            .git
            .without_cancel()
            .worktree_list(anchor)
            .map(|l| l.iter().any(|w| canon(&w.path) == canon(wt)))
            .unwrap_or(true);
        if !registered && !exists(wt) {
            self.abandon();
            return match fail {
                Fail::NoSpace => BackendError::NoSpace,
                Fail::Cancelled => BackendError::Busy,
                // A Git the cancel stopped says so in its own words; nothing
                // was left either way.
                Fail::Other(_) if self.cancelled() => BackendError::Busy,
                Fail::Other(m) => registration_error(m, branch),
                Fail::Preserved(_) | Fail::StartMoved => BackendError::NeedsRecovery {
                    op_id: self.op.clone(),
                },
            };
        }
        if registered && self.cancelled() && self.take_back(anchor) {
            return BackendError::Busy;
        }
        // Kept: whatever stopped registration before the index lock was taken,
        // a registered worktree with no index never stays unguarded (#629).
        if registered && exists(&wt.join(".git")) {
            if let Some(admin) = git_dir_of(wt) {
                if !exists(&admin.join("index.lock")) && !exists(&admin.join("index")) {
                    let _ = take_guard(&admin, &self.op);
                }
            }
        }
        self.record_cause(&fail);
        match fail {
            Fail::NoSpace => BackendError::NoSpace,
            Fail::Cancelled | Fail::Other(_) | Fail::Preserved(_) | Fail::StartMoved => {
                BackendError::NeedsRecovery {
                    op_id: self.op.clone(),
                }
            }
        }
    }

    /// Nothing was registered and nothing was built: the journal says the
    /// registration was undone, and our empty scaffolding and record go.
    pub(super) fn abandon(&self) {
        let _ = self
            .journal
            .append(&self.op, "register", JournalState::Undone);
        if let Some(holder) = &self.layout.holder {
            // Ours, empty: nothing of anyone else's is removed.
            let _ = fs::remove_dir(holder);
            let _ = fs::remove_dir(&self.layout.op_dir);
        }
        let _ = remove_op_record(&self.common, &self.op);
    }
}

/// Maps what Git said when registration failed outside our lock (another
/// process won the race) onto the typed errors.
fn registration_error(message: String, branch: Option<&str>) -> BackendError {
    if message.contains("already exists") {
        if let Some(name) = branch.filter(|n| message.contains(&format!("'{n}'"))) {
            return BackendError::BranchInUse {
                name: name.to_owned(),
            };
        }
    }
    BackendError::Internal(message)
}
