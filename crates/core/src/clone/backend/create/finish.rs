//! Takes the final name and declares the worktree finished.
//!
//! # Order
//!
//! `relocate` (hidden publication only) takes the per-repository lock, releases
//! Git's `locked` and no more, because `git worktree move` refuses a locked
//! worktree, and moves the tree. The operation still holds `index.lock`.
//!
//! `finish` then goes, in this order:
//!
//! 1. the operation's `index.lock`, then Git's `locked`;
//! 2. the marker in the worktree's Git admin directory, written durably: the view
//!    is managed;
//! 3. `finish` `Done` in the journal, while the record still exists;
//! 4. the operation record (staging went after publishing).
//!
//! Success is returned only now. Once the marker is durable, a failure of the
//! journal append or record removal no longer makes the creation fail, because
//! the tree is complete and recovery closes what is left from the marker (#509,
//! #511).

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::Path;

use super::operation::{Cx, Fail};
use crate::clone::backend::admin::{git_dir_of, MARKER};
use crate::clone::backend::disk::{exists, is_enospc};
use crate::clone::backend::guard::{release_guard, release_init_lock};
use crate::clone::backend::lock::RepoLock;
use crate::clone::journal::{remove_op_record, write_durable};
use crate::types::JournalState;

impl Cx<'_> {
    /// Hidden publication, last step: take the caller's name with
    /// `git worktree move`. Nothing is replaced: an existing name, even an empty
    /// directory, fails the step and is left as found. The finished tree stays
    /// where it was built, registered and complete, until recovery moves it.
    pub(super) fn relocate(&self, anchor: &Path, final_path: &Path) -> Result<(), Fail> {
        let holder = self.layout.holder.as_deref().expect("hidden publication");
        let _lock = RepoLock::acquire(&self.common)?;
        if exists(final_path) {
            return Err(Fail::Preserved(vec![final_path.to_path_buf()]));
        }
        // Git refuses to move a locked worktree. The tree is complete and the
        // index stays locked until `finish`, so only Git's `locked` goes now.
        let admin = git_dir_of(&self.layout.worktree)
            .ok_or_else(|| Fail::Other("worktree .git unreadable".into()))?;
        release_init_lock(&admin).map_err(|e| Fail::Other(format!("unlock: {}", e.kind())))?;
        self.git(
            anchor,
            &[
                OsStr::new("worktree"),
                OsStr::new("move"),
                self.layout.worktree.as_os_str(),
                final_path.as_os_str(),
            ],
            None,
        )?;
        // Scaffolding is ours and empty by now. `remove_dir` never removes
        // anything with content.
        for dir in [holder, self.layout.op_dir.as_path()] {
            match fs::remove_dir(dir) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(Fail::Other(format!("scaffolding: {}", e.kind()))),
            }
        }
        Ok(())
    }

    /// The last step, in this order: the managed marker, then `finish Done` in the
    /// journal while the record still exists, then the record goes (recovery's own
    /// order). Recovery closes a creation whose record is gone only when its marker
    /// proves the tree finished (#511).
    ///
    /// Once the marker is durable the worktree is complete and managed. A failure
    /// after that point (a full volume on the last journal append, a record that
    /// cannot be removed) does not make it unfinished, so it is not reported as a
    /// failure (#509): an open `finish` line with no record is closed by recovery
    /// from the marker, and a record left behind is finished by recovery from the
    /// disk.
    pub(super) fn finish(&self, wt: &Path) -> Result<(), Fail> {
        self.intent("finish")?;
        self.check()?;
        let admin = git_dir_of(wt).ok_or_else(|| Fail::Other("worktree .git unreadable".into()))?;
        // The tree and its index are complete: the index lock goes, then Git's
        // `locked`, in plain Git's order (#629). Only what this operation set.
        release_guard(&admin, &self.op)
            .and_then(|()| release_init_lock(&admin))
            .map_err(|e| Fail::Other(format!("unlock: {}", e.kind())))?;
        write_durable(
            &admin.join(MARKER),
            format!("backend=clone\nop={}\n", self.op).as_bytes(),
            "marker",
        )
        .map_err(|e| {
            if is_enospc(&e) {
                Fail::NoSpace
            } else {
                Fail::Other(format!("marker: {}", e.kind()))
            }
        })?;
        self.hook("marked");
        // From here on, nothing returns an error: the worktree is complete.
        let closed = self
            .journal
            .append(&self.op, "finish", JournalState::Done)
            .is_ok();
        if closed {
            self.hook("closed");
        }
        // Staging was removed after publish (see `publish`).
        let _ = remove_op_record(&self.common, &self.op);
        #[cfg(test)]
        if closed {
            if let Some(h) = self.backend.done_hook.lock().unwrap().as_ref() {
                h("finish");
            }
        }
        Ok(())
    }
}
