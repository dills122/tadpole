//! Runs one creation, from the first check to the finished worktree.
//!
//! # Order
//!
//! 1. **Eligibility before any mutation.** Facts come from the Git inspector
//!    and [`decide`] answers. `Delegate` is returned as
//!    [`CreateOutcome::Delegate`] with a typed [`DelegateReason`]; nothing was
//!    created and the caller runs plain Git. So are "no checkout to share with",
//!    "volume cannot clone" and a typed "start point moved".
//! 2. **Lock, then look again.** The branch name and path are re-checked under
//!    [`RepoLock`]: one of several racing requests wins, the rest get
//!    `BranchInUse` or `PathExists`. The sources are ranked under it too.
//! 3. **Record before acting.** The operation is marked as running in this
//!    process ([`recovery::Active`]) until `create` returns, so that recovery on
//!    another thread never takes it for a dead one. Then the operation record
//!    (anchored on the parent volume and target commit) is written, then
//!    `register` `Intent`, and only then does Git register anything, so a
//!    registered but unfinished worktree is never chosen as a clone source. If
//!    that `Intent` cannot be written, the record goes again.
//! 4. **Register**, journal it `Done`, and only then drop the lock. Everything
//!    after that runs in parallel with other creations.
//! 5. **Stage, publish, fill, refresh**, then **move** (hidden publication only),
//!    then **finish**: each a journaled step, in that order.
//!
//! A failure or a [`CancelToken`](super::CancelToken) after registration keeps
//! what exists and returns `NeedsRecovery` (`NoSpace` when the disk is full). A
//! cancel that `undo` can still take back returns `Busy` instead, and a journal
//! that cannot take `register` `Done` returns its own error.

use std::fs;
use std::path::{Path, PathBuf};

use super::admin::git_dir_of;
use super::disk::{canon, exists, is_enospc, nearest_existing};
use super::git_calls::{anchor_of, branch_exists, check_branch_name, map_git};
use super::guard::{refresh_held, HeldRefresh};
use super::lock::RepoLock;
use super::sources::rank_sources;
use super::{CloneBackend, CreateOptions};
use crate::backend::StorageBackend;
use crate::clone::eligibility::{decide, gather_facts, CloneEntry, Decision};
use crate::clone::journal::{
    new_op_id, remove_op_record, scan_op_records, state_dir, write_op_record, Anchors, FileJournal,
    RecordState,
};
use crate::clone::probe;
use crate::clone::publish::Layout;
use crate::clone::recovery;
use crate::types::{
    BackendError, CreateOutcome, CreateRequest, DelegateReason, Support, Target, ViewHandle,
};

mod fill;
mod finish;
mod operation;
mod register;
mod staging;
mod undo;

use operation::{BranchArgs, Cx, Fail};

impl CloneBackend {
    /// Creates one worktree, or says plain Git must. See the module docs.
    pub fn create(
        &self,
        req: &CreateRequest,
        opts: &CreateOptions,
    ) -> Result<CreateOutcome, BackendError> {
        let (commit, branch) = match &req.target {
            Target::Detached(c) => (c, None),
            Target::NewBranch { name, at } => (at, Some(name.as_str())),
        };
        if !req.worktree_path.is_absolute() {
            return Err(BackendError::InvalidRequest(
                "worktree path must be absolute".into(),
            ));
        }
        let common = self.resolver.common_dir(&req.repo)?;
        let git = self.git_with(&opts.git_config);
        if let Some(name) = branch {
            check_branch_name(&git, &common, name, opts.cancel.as_deref())?;
        }
        if exists(&req.worktree_path) {
            return Err(BackendError::PathExists {
                path: req.worktree_path.clone(),
            });
        }
        let (listed, anchor) = anchor_of(&git, &common)?;
        if listed.is_empty() {
            return Ok(delegate(DelegateReason::NoSource));
        }
        let anchor = match &opts.registration_root {
            Some(root)
                if listed.iter().any(|w| {
                    w.path == *root && !matches!(w.head, crate::git::WorktreeHead::Bare)
                }) =>
            {
                root.clone()
            }
            Some(_) => return Ok(delegate(DelegateReason::FactsUnavailable)),
            None => anchor,
        };

        // 1. Eligibility, read-only and outside the lock.
        let facts = match gather_facts(&git, &anchor, commit, opts.add_flags) {
            Ok(f) => f,
            Err(_) => return Ok(delegate(DelegateReason::FactsUnavailable)),
        };
        let mut facts = facts;
        facts.post_checkout_by_caller = opts.caller_runs_post_checkout;
        let clone_set = match decide(req, &facts) {
            Decision::Eligible { clone_set } => clone_set,
            Decision::Delegate { reason } => return Ok(delegate(reason.kind())),
        };
        if let Some(sp) = &opts.start_point {
            match git.rev_parse(&anchor, sp) {
                Ok(Some(c)) if c == *commit => {}
                Ok(_) => return Ok(delegate(DelegateReason::StartPointMoved)),
                Err(e) => return Err(map_git("resolve start point", &e)),
            }
        }
        let dst_anchor = nearest_existing(&req.worktree_path);
        let cap = probe::probe(&dst_anchor)?;
        match cap.support {
            Support::Supported => {}
            Support::Unsupported(_) => return Ok(delegate(DelegateReason::VolumeUnsupported)),
            Support::Unknown => return Ok(delegate(DelegateReason::VolumeUnknown)),
        }

        // 2. Register under the per-repository lock.
        let lock = RepoLock::acquire(&common)?;
        if exists(&req.worktree_path) {
            return Err(BackendError::PathExists {
                path: req.worktree_path.clone(),
            });
        }
        // Source selection sees the world as it is under the lock.
        let listed = git
            .worktree_list(&anchor)
            .map_err(|e| map_git("list worktrees", &e))?;
        let mut branch_existed = false;
        if let Some(name) = branch {
            if branch_exists(&git, &anchor, name, opts.cancel.as_deref())? {
                // `-B` resets an existing branch only where Git would: never one
                // a worktree has checked out.
                let full = format!("refs/heads/{name}");
                let checked_out = listed
                    .iter()
                    .any(|w| matches!(&w.head, crate::git::WorktreeHead::Branch(r) if *r == full));
                if !opts.force_branch || checked_out {
                    return Err(BackendError::BranchInUse {
                        name: name.to_owned(),
                    });
                }
                branch_existed = true;
            }
        }
        let scan = scan_op_records(&common);
        // A final name another unfinished operation is building toward is taken,
        // even while nothing exists under it yet (hidden publication).
        // (An operation that was killed before it registered anything has no
        // directory yet and reserves nothing.)
        let want = canon(&req.worktree_path);
        if scan.records.iter().any(|(_, r)| match r {
            RecordState::Known(r) => canon(&r.worktree) == want && exists(&r.staging),
            RecordState::Unknown => false,
        }) {
            return Err(BackendError::PathExists {
                path: req.worktree_path.clone(),
            });
        }
        let sources = rank_sources(&listed, commit, &scan, &common, cap.volume.0);
        if sources.is_empty() {
            return Ok(delegate(DelegateReason::NoSource));
        }

        let op = new_op_id();
        // Recovery never touches an operation a thread of this process is in.
        let _running = recovery::Active::enter(&op);
        let journal = FileJournal::at(state_dir(&common).join("journal.log"));
        let parent = req.worktree_path.parent().unwrap_or(&dst_anchor);
        let layout = Layout::new(self.publication, &req.worktree_path, parent, op.as_str());
        let files: Vec<&Path> = clone_set.iter().map(|c| c.path.as_path()).collect();
        // The volume the final path's parent is on, so recovery can tell an
        // unmounted volume (whose mount point may stay behind) from a worktree
        // someone removed (#510). Git creates missing parents, which then sit on
        // the nearest existing ancestor's volume. Named by UUID: a device number
        // does not survive a remount (#935).
        let volume_uuid = req
            .worktree_path
            .ancestors()
            .skip(1)
            .find(|a| fs::metadata(a).is_ok())
            .and_then(recovery::volume_uuid);
        // The record names the caller's final path and the operation's own
        // directory, which holds the staging area and, when hidden, the tree.
        write_op_record(
            &common,
            &op,
            &req.worktree_path,
            &layout.op_dir,
            "create",
            &files,
            Anchors {
                volume_uuid,
                commit: Some(commit),
            },
        )?;
        let cx = Cx {
            backend: self,
            git: &git,
            op: op.clone(),
            journal,
            common: common.clone(),
            cancel: opts.cancel.clone(),
            layout: layout.clone(),
            branch_args: BranchArgs {
                force: opts.force_branch,
                no_track: opts.no_track,
                existed: branch_existed,
            },
        };
        if let Err(e) = cx.intent("register") {
            // Nothing was registered and nothing is journaled: do not leave a
            // record that makes this path look busy forever.
            let _ = remove_op_record(&common, &op);
            return Err(e);
        }
        let reg = cx.register(
            &anchor,
            &layout.worktree,
            branch,
            opts.start_point.as_deref(),
            commit,
        );
        match reg {
            Ok(()) => {}
            Err(Fail::StartMoved) => {
                cx.abandon();
                return Ok(delegate(DelegateReason::StartPointMoved));
            }
            Err(fail) => {
                return Err(cx.fail_registration(&anchor, &layout.worktree, branch, fail));
            }
        }
        cx.done("register")?;
        drop(lock);

        // 3 to 6. Everything below runs without the repository lock.
        match cx.populate(&anchor, &req.worktree_path, &clone_set, &sources) {
            Ok(()) => Ok(CreateOutcome::Created(ViewHandle {
                backend: self.id(),
                repo: req.repo.clone(),
                path: req.worktree_path.clone(),
            })),
            // Stopped by a signal: taken back as plain Git does on Ctrl-C when
            // nothing but Git's own file is in the new directory (#629).
            Err(_) if cx.cancelled() && cx.take_back(&anchor) => Err(BackendError::Busy),
            Err(Fail::NoSpace) => Err(BackendError::NoSpace),
            Err(fail) => {
                cx.record_cause(&fail);
                Err(BackendError::NeedsRecovery { op_id: op })
            }
        }
    }
}

fn delegate(reason: DelegateReason) -> CreateOutcome {
    CreateOutcome::Delegate(reason)
}

impl Cx<'_> {
    /// Steps 3 to 6. `final_path` is the caller's name; the tree is built at
    /// `self.layout.worktree`, which is the same path unless publication is
    /// hidden.
    fn populate(
        &self,
        anchor: &Path,
        final_path: &Path,
        clone_set: &[CloneEntry],
        sources: &[PathBuf],
    ) -> Result<(), Fail> {
        let wt = self.layout.worktree.as_path();
        let staging = self.layout.stage.as_path();
        let staged = self.step("stage", || self.stage(wt, staging, clone_set, sources))?;
        let published = self.step("publish", || self.publish(wt, staging, &staged))?;
        self.step("fill", || self.fill(wt, staging, &published, &staged.sizes))?;
        self.step("refresh", || {
            self.check()?;
            let admin =
                git_dir_of(wt).ok_or_else(|| Fail::Other("worktree .git unreadable".into()))?;
            // Exit 1 means "some file differs from the index": plain Git reports
            // that in status, so it is not a failure here. The index lock is still
            // this operation's (#629): the refresh is made on a private copy.
            match refresh_held(self.git, wt, &admin, &self.op, self.cancel.as_deref()) {
                Ok(o) if matches!(o.code, Some(0 | 1)) => Ok(()),
                Ok(o) if o.stderr.contains("No space left on device") => Err(Fail::NoSpace),
                Ok(o) => Err(Fail::Other(format!(
                    "git update-index exited {}: {}",
                    o.code
                        .map_or_else(|| "by a signal".to_owned(), |c| c.to_string()),
                    self.git_diagnostic(&o.stderr)
                ))),
                Err(HeldRefresh::Cancelled) => Err(Fail::Cancelled),
                Err(HeldRefresh::Git(k)) => Err(Fail::Other(format!("git io error: {k}"))),
                Err(HeldRefresh::Io(_, e)) if is_enospc(&e) => Err(Fail::NoSpace),
                Err(HeldRefresh::Io(what, e)) => Err(Fail::Other(format!("{what}: {}", e.kind()))),
                Err(HeldRefresh::NotOurs) => Err(Fail::Other(
                    "the index lock is no longer Tadpole's; another Git may be writing the index"
                        .into(),
                )),
            }
        })?;
        if self.layout.holder.is_some() {
            self.step("move", || self.relocate(anchor, final_path))?;
        }
        self.finish(final_path)
    }
}
