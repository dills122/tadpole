//! Clone backend (backlog item 1.5): `CloneBackend: StorageBackend`.
//!
//! New worktrees share storage with an existing checkout of the same
//! repository by APFS clones. Git still owns registration, refs and the index.
//! This module implements `probe`, `create_view`, `inspect` and `release`.
//! `reshare_candidates`, `estimate_reclaim` and `reshare` are real: `reshare`
//! checks its expectation and then runs the re-share engine (`reshare_many`,
//! item 1.10); no shipped program calls it yet. The trait's `recover` only
//! reports from the journal. Acting on an
//! interrupted operation is [`CloneBackend::recover_repo`] (item 1.11).
//!
//! # Creation path
//!
//! [`CloneBackend::create`] follows the design's creation sequence:
//!
//! 1. **Eligibility before any mutation.** Facts come from the Git inspector
//!    and [`decide`] answers. `Delegate` is returned as
//!    [`CreateOutcome::Delegate`] with a typed [`DelegateReason`]; nothing was
//!    created and the caller runs plain Git. So are "no checkout to share with",
//!    "volume cannot clone" and "start point moved".
//! 2. **Register** with `git worktree add --no-checkout` under the
//!    per-repository lock (an `flock` on `<common>/tadpole/lock`, so it holds
//!    across threads and processes). The branch name and path are re-checked
//!    under the lock: one of several racing requests wins, the rest get
//!    `BranchInUse` or `PathExists`. An operation record is written first, so a
//!    registered but unfinished worktree is never chosen as a clone source.
//!    Registration also leaves what plain Git's own `reset --hard` leaves
//!    (`ORIG_HEAD`, the first `HEAD` reflog line), by a soft reset.
//!    The lock is dropped after registration; cloning runs in parallel.
//! 3. **Stage.** Verified clones ([`clone_file`]) of the clone set from a
//!    ranked source checkout (same volume, HEAD at the target commit first) go
//!    into private staging next to the worktree. Every file is checked against
//!    its expected blob, so a mutable or edited source only costs sharing.
//! 4. **Publish** the staged trees and files into the worktree by moving them
//!    with `renameatx_np(RENAME_EXCL)`, which fails instead of replacing a name
//!    that already exists. Nothing existing is overwritten.
//! 5. **Fill and refresh.** Git reads the tree into the worktree's index,
//!    writes every path we did not publish (`checkout-index -f`), and refreshes
//!    the index (`update-index --refresh`). We never write the index ourselves.
//! 6. **Finish.** A marker in the worktree's Git admin directory says the view
//!    is managed. Staging and the operation record are removed. Success is
//!    returned only now.
//!
//! Case-only and Unicode-normalization collisions inside the tree are found by
//! the volume itself (two spellings that resolve to one inode in staging).
//! Every path involved is withheld from publishing so Git writes them in its
//! own order, exactly as plain Git would. Any other anomaly while staging means
//! nothing is published and Git writes everything.
//!
//! # Interruption and failure
//!
//! Every step is journaled `Intent` then `Done` through [`FileJournal`]
//! (`<common>/tadpole/journal.log`), written as it happens. A failure or a
//! [`CancelToken`] after registration stops running Git children, keeps the
//! worktree, staging and operation record, and returns `NeedsRecovery`
//! (`NoSpace` when the disk is full). The view then reports
//! `Coverage::Pending`. Nothing is deleted by the operation itself.
//! [`CloneBackend::recover_repo`] settles what a dead process left (rules and
//! limits in [`crate::clone::recovery`]); the journal format here is the seam it
//! reads. The journal and
//! the operation records live in [`crate::clone::journal`], which also states
//! the process-crash and power-loss guarantees and why the file journal, not
//! SQLite, decides what an interrupted operation did. `recover` calls an
//! operation complete only when its last entry is the `Done` of a terminal step.
//!
//! # Limits
//!
//! - Publishing walks the worktree by path, not by descriptor. The worktree is
//!   unannounced until creation returns, but a hostile local process could race
//!   it. The staging side is descriptor-relative (item 1.2).
//! - `inspect` measures tracked regular files only, against the same path in
//!   the repository's other worktrees. Ignored and untracked files are not
//!   counted. A non-empty file whose extents cannot be mapped is counted in the
//!   report's `unmeasurable` slot (files, and `st_blocks * 512` as an upper
//!   bound, a hard-linked file once). It is in no other number: not shared, not
//!   private, not reclaimable. Zero-length files are exactly zero bytes and are
//!   not in the slot. Production space accounting is item 4.1.
//!
//! No file contents are read into logs, errors or the journal.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::ops::Range;
use std::os::fd::AsRawFd;
use std::os::macos::fs::MetadataExt as MacMetadataExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::backend::{JournalReader, StorageBackend};
use crate::clone::eligibility::{
    self, decide, gather_facts, AddFlags, CloneEntry, Decision, FileMode,
};
use crate::clone::journal::{
    classify, ensure_state_dirs, in_progress_paths, new_op_id, op_record, read_failure_cause,
    remove_op_record, scan_op_records, state_dir, write_durable, write_failure_cause,
    write_op_record, OpScan, RecordState,
};
use crate::clone::post_checkout;
use crate::clone::primitive::{
    clone_file_walked, BlobExpect, CloneError, CloneOpts, Dir, DirWalk, Oid,
};
use crate::clone::probe;
pub use crate::clone::publish::Publication;
use crate::clone::publish::{self, Layout};
use crate::clone::recovery;
use crate::clone::reshare::{self, IdleCheck, ReshareConfig};
use crate::git::{Git, GitError, Worktree};
pub use crate::types::CreateOutcome;
use crate::types::{
    BackendError, BackendId, Candidate, Capability, CommitId, Coverage, CreateRequest,
    DelegateReason, Expectation, JournalState, OpId, PendingReason, ReclaimEstimate,
    RecoveryReport, ReleaseReport, RepoId, ReshareOutcome, SkipReason, Support, Target,
    Unmeasurable, ViewHandle, ViewReport,
};

pub use crate::clone::journal::FileJournal;

#[cfg(test)]
pub(crate) mod tests;

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// Resolves a repository id to its Git common directory. The backend is
/// constructed with one (gate 0 decision, item 1.5). The registry supplies the
/// real one; the conformance runner supplies [`PathRepoResolver`].
pub trait RepoResolver: Send + Sync {
    fn common_dir(&self, repo: &RepoId) -> Result<PathBuf, BackendError>;
}

/// Treats the repository id as a path to the repository: its working tree, a
/// linked worktree or its Git directory. This is how the conformance runner
/// names repositories.
#[derive(Debug, Clone, Default)]
pub struct PathRepoResolver {
    git: Git,
}

impl PathRepoResolver {
    pub fn new() -> Self {
        Self::default()
    }

    /// Uses a specific (for example pinned or scrubbed) Git.
    pub fn with_git(git: Git) -> Self {
        Self { git }
    }
}

impl RepoResolver for PathRepoResolver {
    fn common_dir(&self, repo: &RepoId) -> Result<PathBuf, BackendError> {
        let dir = Path::new(repo.as_str());
        if !dir.is_dir() {
            // An unreachable path may be an offline volume: never a deletion cue.
            return Err(BackendError::VolumeOffline);
        }
        self.git
            .repo_paths(dir)
            .map(|p| p.common_dir)
            .map_err(|e| match e {
                GitError::Failed { .. } => {
                    BackendError::InvalidRequest(format!("not a repository: {repo}"))
                }
                other => map_git("resolve repository", &other),
            })
    }
}

/// Set to `true` to ask a running creation to stop at the next safe point.
/// Running Git children are killed. Whatever exists stays, journaled.
pub type CancelToken = Arc<AtomicBool>;

/// What the caller knows about the invocation besides the frozen
/// [`CreateRequest`]. The shim fills it from its parsed command line.
#[derive(Debug, Clone, Default)]
pub struct CreateOptions {
    /// Options of the original `git worktree add` the clone flow cannot
    /// reproduce. Any of them makes the request a delegation.
    pub add_flags: AddFlags,
    /// Every `-c name=value` the caller was given, in order. Applied to every
    /// Git this operation runs, so launcher overrides (hooks path, tracking
    /// setup, line endings) hold exactly as they would for plain Git. A bare
    /// `-c name` is passed as `true`.
    pub git_config: Vec<OsString>,
    /// The start point as typed (`origin/main`). Given to Git so branch
    /// tracking (`branch.autoSetupMerge`) behaves exactly as plain Git. It must
    /// still name the request's commit, or the request is delegated. `None`
    /// means the command line had no start point (`-b <new> <path>`, `<path>`):
    /// Git starts at `HEAD`, and the new branch's reflog says "Created from HEAD".
    /// A commit id typed on the command line is a start point like any other.
    pub start_point: Option<String>,
    /// Interrupt switch. See [`CancelToken`].
    pub cancel: Option<CancelToken>,
    /// The caller resolved the repository's `post-checkout` hook with
    /// [`CloneBackend::resolve_post_checkout`] before this call (it found no
    /// doubt), and will run it with [`crate::clone::post_checkout::run`] once
    /// this call returns `Created`. The default, `false`, keeps delegating on an
    /// enabled `post-checkout` hook: the backend never starts user code.
    pub caller_runs_post_checkout: bool,
}

/// The clone backend.
pub struct CloneBackend {
    resolver: Arc<dyn RepoResolver>,
    git: Git,
    reshare_cfg: ReshareConfig,
    idle: IdleCheck,
    publication: Publication,
    #[cfg(test)]
    reshare_hook: std::sync::Mutex<Option<ReshareHook>>,
    #[cfg(test)]
    scan_override: std::sync::Mutex<Option<ScanOverride>>,
    #[cfg(test)]
    step_hook: std::sync::Mutex<Option<StepHook>>,
    #[cfg(test)]
    done_hook: std::sync::Mutex<Option<StepHook>>,
}

/// Test seams: `step_hook` is called with each step name right after its
/// `Intent` is journaled, `done_hook` right after its `Done`.
#[cfg(test)]
type StepHook = Box<dyn Fn(&str) + Send + Sync>;

#[cfg(test)]
type ScanOverride =
    Box<dyn Fn(&HashSet<reshare::FileId>, bool) -> reshare::HolderScan + Send + Sync>;

#[cfg(test)]
type ReshareHook = Box<dyn Fn(reshare::Phase, &Path) + Send + Sync>;

impl CloneBackend {
    /// A backend using `/usr/bin/git`. See [`CloneBackend::with_git`].
    pub fn new(resolver: Arc<dyn RepoResolver>) -> Self {
        Self {
            resolver,
            git: Git::new(),
            reshare_cfg: ReshareConfig::default(),
            idle: reshare::strict_idle(),
            publication: Publication::default(),
            #[cfg(test)]
            reshare_hook: std::sync::Mutex::new(None),
            #[cfg(test)]
            scan_override: std::sync::Mutex::new(None),
            #[cfg(test)]
            step_hook: std::sync::Mutex::new(None),
            #[cfg(test)]
            done_hook: std::sync::Mutex::new(None),
        }
    }

    /// Pins another Git (and environment policy) for every command.
    #[must_use]
    pub fn with_git(mut self, git: Git) -> Self {
        self.git = git;
        self
    }

    /// Where creations are built when the request does not say. See
    /// [`Publication`].
    #[must_use]
    pub fn with_publication(mut self, publication: Publication) -> Self {
        self.publication = publication;
        self
    }

    /// Settle and grace periods for re-sharing. See [`ReshareConfig`].
    #[must_use]
    pub fn with_reshare_config(mut self, cfg: ReshareConfig) -> Self {
        self.reshare_cfg = cfg;
        self
    }

    /// Replaces the idle check that gates re-sharing. The default is the
    /// strict detector (`idle::is_idle`): anything it cannot read is `Unknown`
    /// and nothing is touched.
    #[must_use]
    pub fn with_idle_check(mut self, idle: IdleCheck) -> Self {
        self.idle = idle;
        self
    }

    #[cfg(test)]
    pub(crate) fn set_scan_override(&self, f: ScanOverride) {
        *self.scan_override.lock().unwrap() = Some(f);
    }

    #[cfg(test)]
    pub(crate) fn set_reshare_hook(&self, hook: ReshareHook) {
        *self.reshare_hook.lock().unwrap() = Some(hook);
    }

    /// The journal of `repo`. Pass it to [`StorageBackend::recover`].
    pub fn journal(&self, repo: &RepoId) -> Result<FileJournal, BackendError> {
        let common = self.resolver.common_dir(repo)?;
        Ok(FileJournal::at(state_dir(&common).join("journal.log")))
    }

    /// Settles what a dead process left in `repo`: finishes a creation that is
    /// provably complete, rolls back one that never registered anything, settles a
    /// re-share batch whose two copies are provably identical, and reports
    /// (leaving everything as found) any operation it cannot prove. Idempotent.
    /// See [`crate::clone::recovery`] for the rules.
    ///
    /// This is the acting counterpart of [`StorageBackend::recover`]. The frozen
    /// trait method receives only a journal, which names no repository, so it can
    /// report but not act; a caller that knows the repository (the shim at start
    /// and the daemon at restart) calls this.
    pub fn recover_repo(&self, repo: &RepoId) -> Result<recovery::Recovered, BackendError> {
        let common = self.resolver.common_dir(repo)?;
        #[cfg(test)]
        let scan_guard = self.scan_override.lock().unwrap();
        let scan = |ids: &HashSet<reshare::FileId>, ignore: bool| {
            #[cfg(test)]
            if let Some(f) = scan_guard.as_ref() {
                return f(ids, ignore);
            }
            reshare::scan_holders(ids, ignore)
        };
        recovery::run(&recovery::Env {
            git: &self.git,
            common: &common,
            ignore_unreadable: self.reshare_cfg.ignore_unreadable,
            scan: &scan,
        })
    }

    /// [`recover_repo`](Self::recover_repo) when a dead process left a creation
    /// unfinished in `repo`, and nothing otherwise. One directory read when
    /// there is nothing to do, so a caller can run it before every creation.
    /// `None` when there was nothing to settle.
    pub fn settle_unfinished(
        &self,
        repo: &RepoId,
    ) -> Result<Option<recovery::Recovered>, BackendError> {
        let common = self.resolver.common_dir(repo)?;
        let has_records = fs::read_dir(state_dir(&common).join("ops"))
            .map(|mut d| d.next().is_some())
            .unwrap_or(false);
        if !has_records {
            return Ok(None);
        }
        self.recover_repo(repo).map(Some)
    }

    #[cfg(test)]
    pub(crate) fn set_step_hook(&self, hook: StepHook) {
        *self.step_hook.lock().unwrap() = Some(hook);
    }

    #[cfg(test)]
    pub(crate) fn set_done_hook(&self, hook: StepHook) {
        *self.done_hook.lock().unwrap() = Some(hook);
    }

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
            check_branch_name(&git, &common, name)?;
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
        if let Some(name) = branch {
            if branch_exists(&git, &anchor, name)? {
                return Err(BackendError::BranchInUse {
                    name: name.to_owned(),
                });
            }
        }
        // Source selection sees the world as it is under the lock.
        let listed = git
            .worktree_list(&anchor)
            .map_err(|e| map_git("list worktrees", &e))?;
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
        // The record names the caller's final path and the operation's own
        // directory, which holds the staging area and, when hidden, the tree.
        write_op_record(
            &common,
            &op,
            &req.worktree_path,
            &layout.op_dir,
            "create",
            &files,
        )?;
        let cx = Cx {
            backend: self,
            git: &git,
            op: op.clone(),
            journal,
            common: common.clone(),
            cancel: opts.cancel.clone(),
            layout: layout.clone(),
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
            Err(Fail::NoSpace) => Err(BackendError::NoSpace),
            Err(fail) => {
                cx.record_cause(&fail);
                Err(BackendError::NeedsRecovery { op_id: op })
            }
        }
    }

    /// Why `op` stopped, in words, when it recorded a cause. The frozen
    /// `BackendError::NeedsRecovery` carries only the operation id; this is the
    /// side channel for the message the caller shows.
    pub fn failure_cause(&self, repo: &RepoId, op: &OpId) -> Option<String> {
        let common = self.resolver.common_dir(repo).ok()?;
        read_failure_cause(&common, op)
    }

    /// Re-shares several files of one view in one batch: one idle gate, every
    /// swap, one grace period, then every check. Outcomes are in `items` order.
    /// `Busy` if another operation is running on the view. See [`reshare`].
    pub fn reshare_many(
        &self,
        view: &ViewHandle,
        items: &[(PathBuf, Expectation)],
    ) -> Result<Vec<ReshareOutcome>, BackendError> {
        let l = self.locate_ready(view)?;
        let op = new_op_id();
        let _running = recovery::Active::enter(&op);
        {
            // One operation per view at a time; the record makes it visible.
            let _lock = RepoLock::acquire(&l.common)?;
            if in_progress_paths(&l.common).contains(&canon(&view.path)) {
                return Err(BackendError::Busy);
            }
            write_op_record(&l.common, &op, &view.path, &view.path, "reshare", &[])?;
        }
        let _record = RemoveOnDrop(op_record(&l.common, &op));
        let journal = FileJournal::at(state_dir(&l.common).join("journal.log"));

        let skipped = |reason| ReshareOutcome::Skipped { reason };
        let mut results: Vec<Option<ReshareOutcome>> = items.iter().map(|_| None).collect();

        // Which items can be tried at all.
        let tracked = tracked_files(&self.git, &view.path)?;
        let config = self
            .git
            .effective_config(&view.path)
            .map_err(|e| map_git("read config", &e))?;
        let config_transforms = config.get_bool("core.autocrlf") == Some(true)
            || config
                .get_str("core.eol")
                .is_some_and(|v| v.eq_ignore_ascii_case("crlf"));
        let mut tryable: Vec<usize> = Vec::new();
        for (i, (rel, _)) in items.iter().enumerate() {
            let safe = !rel.is_absolute()
                && rel
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)));
            if !safe || !tracked.iter().any(|f| f.rel == *rel) {
                results[i] = Some(skipped(SkipReason::NotACandidate));
            } else if config_transforms {
                results[i] = Some(skipped(SkipReason::Transformed));
            } else {
                tryable.push(i);
            }
        }
        if !tryable.is_empty() {
            let paths: Vec<PathBuf> = tryable.iter().map(|&i| items[i].0.clone()).collect();
            let attrs = self
                .git
                .check_attr_cached(&view.path, &eligibility::CHECKOUT_ATTRS, &paths)
                .map_err(|e| map_git("read attributes", &e))?;
            let transformed = eligibility::transformed_paths(&attrs);
            tryable.retain(|&i| {
                if transformed.contains(&items[i].0) {
                    results[i] = Some(skipped(SkipReason::Transformed));
                    false
                } else {
                    true
                }
            });
        }

        // Bases: other finished checkouts of the repository.
        let me = canon(&view.path);
        let scan = scan_op_records(&l.common);
        let busy = scan.busy_paths();
        let volume = fs::metadata(&view.path).map(|m| m.dev()).ok();
        let others: Vec<&Worktree> = l
            .all
            .iter()
            .enumerate()
            .filter(|(i, w)| {
                !matches!(w.head, crate::git::WorktreeHead::Bare)
                    && w.prunable.is_none()
                    && canon(&w.path) != me
                    && settled(*i, w, &scan, &busy, &l.common)
                    && w.path.is_dir()
            })
            .map(|(_, w)| w)
            .collect();
        let bases: Vec<PathBuf> = others
            .iter()
            .filter(|w| fs::metadata(&w.path).map(|m| m.dev()).ok() == volume)
            .map(|w| w.path.clone())
            .collect();
        if bases.is_empty() && !tryable.is_empty() {
            let reason = if others.is_empty() {
                SkipReason::NoMatchingBase
            } else {
                SkipReason::CrossVolume
            };
            for &i in &tryable {
                results[i] = Some(skipped(reason));
            }
            tryable.clear();
        }

        if !tryable.is_empty() {
            // Name every file of the batch before anything moves, so a crash can
            // be paired up again.
            let rels: Vec<&Path> = tryable.iter().map(|&i| items[i].0.as_path()).collect();
            match write_op_record(&l.common, &op, &view.path, &view.path, "reshare", &rels) {
                Ok(()) => {}
                // No room even for bookkeeping: nothing was touched. A full
                // volume is `NoSpace` (`StorageFull` kept for other writers).
                Err(BackendError::NoSpace)
                | Err(BackendError::Io {
                    kind: io::ErrorKind::StorageFull,
                    ..
                }) => {
                    for &i in &tryable {
                        results[i] = Some(skipped(SkipReason::InsufficientSpace));
                    }
                    tryable.clear();
                }
                Err(e) => return Err(e),
            }
            let jobs: Vec<reshare::Job> = tryable
                .iter()
                .map(|&i| reshare::Job {
                    rel: items[i].0.clone(),
                    expect: items[i].1,
                    sha256: tracked
                        .iter()
                        .find(|f| f.rel == items[i].0)
                        .is_some_and(|f| f.sha256),
                })
                .collect();
            #[cfg(test)]
            let hook_guard = self.reshare_hook.lock().unwrap();
            let hook = |phase: reshare::Phase, rel: &Path| {
                #[cfg(test)]
                if let Some(h) = hook_guard.as_ref() {
                    h(phase, rel);
                }
                #[cfg(not(test))]
                let _ = (phase, rel);
            };
            #[cfg(test)]
            let scan_guard = self.scan_override.lock().unwrap();
            let scan = |ids: &HashSet<reshare::FileId>, ignore: bool| {
                #[cfg(test)]
                if let Some(f) = scan_guard.as_ref() {
                    return f(ids, ignore);
                }
                reshare::scan_holders(ids, ignore)
            };
            let state = state_dir(&l.common);
            let env = reshare::Env {
                wt: &view.path,
                state: &state,
                cfg: self.reshare_cfg,
                idle: &self.idle,
                journal: &journal,
                op: &op,
                hook: &hook,
                scan: &scan,
            };
            let outcomes = reshare::run(&env, &jobs, &bases);
            #[cfg(test)]
            if let Some(h) = self.done_hook.lock().unwrap().as_ref() {
                h("reshare-end");
            }
            for (&i, o) in tryable.iter().zip(outcomes) {
                results[i] = Some(match o {
                    reshare::Outcome::Shared(bytes) => ReshareOutcome::Shared { bytes },
                    reshare::Outcome::Skipped(reason) => skipped(reason),
                    reshare::Outcome::Conflict(path) => ReshareOutcome::Failed {
                        error: BackendError::Conflict { path },
                    },
                    reshare::Outcome::Failed(error) => ReshareOutcome::Failed { error },
                });
            }
        }
        // A swap gives the file a new inode and ctime. Refresh Git's stat data so
        // a later `reset --hard` keeps the shared file instead of rewriting it.
        // Best effort, and not while another Git holds the index.
        if results
            .iter()
            .any(|r| matches!(r, Some(ReshareOutcome::Shared { .. })))
            && !l.admin.join("index.lock").exists()
        {
            let _ = run_git(
                &self.git,
                &view.path,
                &[
                    OsStr::new("update-index"),
                    OsStr::new("-q"),
                    OsStr::new("--refresh"),
                ],
                None,
                None,
            );
        }
        Ok(results.into_iter().flatten().collect())
    }

    /// `self.git` with `-c` values passed as `GIT_CONFIG_*` variables.
    /// Which `post-checkout` file plain `git worktree add` would run when
    /// invoked in `invoking_dir` with the caller's `-c` options `git_config`.
    /// Read-only. See [`crate::clone::post_checkout`].
    pub fn resolve_post_checkout(
        &self,
        invoking_dir: &Path,
        git_config: &[OsString],
    ) -> post_checkout::HookLookup {
        post_checkout::resolve(&self.git_with(git_config), invoking_dir)
    }

    fn git_with(&self, config: &[OsString]) -> Git {
        let mut git = self.git.clone();
        if config.is_empty() {
            return git;
        }
        git = git.env("GIT_CONFIG_COUNT", config.len().to_string());
        for (i, entry) in config.iter().enumerate() {
            let bytes = entry.as_bytes();
            let (key, value) = match bytes.iter().position(|b| *b == b'=') {
                Some(p) => (&bytes[..p], &bytes[p + 1..]),
                None => (bytes, &b"true"[..]),
            };
            git = git
                .env(format!("GIT_CONFIG_KEY_{i}"), OsStr::from_bytes(key))
                .env(format!("GIT_CONFIG_VALUE_{i}"), OsStr::from_bytes(value));
        }
        git
    }

    /// Finds `view` among the repository's registered worktrees and reads its
    /// state. `ViewNotFound` unless this backend manages it.
    fn locate(&self, view: &ViewHandle) -> Result<Located, BackendError> {
        let not_found = || BackendError::ViewNotFound {
            path: view.path.clone(),
        };
        if view.backend != self.id() {
            return Err(not_found());
        }
        let common = self.resolver.common_dir(&view.repo)?;
        let (listed, _) = anchor_of(&self.git, &common)?;
        let want = canon(&view.path);
        if listed.is_empty() {
            return Err(not_found());
        }
        let all = listed;
        let wt = all
            .iter()
            .find(|w| canon(&w.path) == want)
            .ok_or_else(not_found)?;
        let admin = admin_dir(&wt.path, &common).ok_or_else(not_found)?;
        let scan = scan_op_records(&common);
        let managed = existing_marker(&admin).is_some();
        // An operation record that cannot be read may belong to this very
        // worktree. Until it is dealt with, an unmarked worktree is pending,
        // never "not ours".
        if scan.busy_paths().contains(&want)
            || inside_operation_dir(&scan, &want)
            || (!managed && scan.has_unknown())
        {
            return Ok(Located {
                common,
                admin,
                state: LocatedState::Pending,
                all,
            });
        }
        if !managed {
            return Err(not_found());
        }
        let state = if view.path.is_dir() {
            LocatedState::Managed
        } else {
            LocatedState::Missing
        };
        Ok(Located {
            common,
            admin,
            state,
            all,
        })
    }

    /// Like `locate`, for calls that need a ready view.
    fn locate_ready(&self, view: &ViewHandle) -> Result<Located, BackendError> {
        let l = self.locate(view)?;
        match l.state {
            LocatedState::Managed => Ok(l),
            LocatedState::Pending | LocatedState::Missing => Err(BackendError::Busy),
        }
    }

    fn measure(
        &self,
        view: &ViewHandle,
        l: &Located,
    ) -> Result<(u64, u64, Unmeasurable), BackendError> {
        let files = tracked_files(&self.git, &view.path)?;
        let me = canon(&view.path);
        let siblings: Vec<&Worktree> = l
            .all
            .iter()
            .filter(|w| canon(&w.path) != me && w.path.is_dir() && w.prunable.is_none())
            .collect();
        let (mut shared, mut private) = (0u64, 0u64);
        let mut unmeasurable = Unmeasurable::default();
        // A hard-linked file is one file: count each inode once.
        let mut seen_unmeasurable: HashSet<(u64, u64)> = HashSet::new();
        for f in &files {
            let path = view.path.join(&f.rel);
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file() || meta.len() == 0 {
                continue;
            }
            match extents(&path) {
                Some(mine) => {
                    let mut others = Vec::new();
                    for s in &siblings {
                        if let Some(e) = extents(&s.path.join(&f.rel)) {
                            others.extend(e);
                        }
                    }
                    let others = merge(others);
                    let total = span_bytes(&mine);
                    let both = overlap_bytes(&mine, &others);
                    shared += both;
                    private += total - both;
                }
                // Unmeasurable: in no total. Counted once per inode, with the
                // allocated size as a display-only upper bound.
                None => {
                    if seen_unmeasurable.insert((meta.dev(), meta.ino())) {
                        unmeasurable.files += 1;
                        unmeasurable.allocated_upper_bound_bytes += meta.st_blocks() * 512;
                    }
                }
            }
        }
        Ok((shared, private, unmeasurable))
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

fn delegate(reason: DelegateReason) -> CreateOutcome {
    CreateOutcome::Delegate(reason)
}

impl StorageBackend for CloneBackend {
    fn id(&self) -> BackendId {
        BackendId::new("clone")
    }

    fn probe(&self, volume: &Path) -> Result<Capability, BackendError> {
        probe::probe(volume)
    }

    /// Creates a worktree with default options. A request that must go to plain
    /// Git is `Ok(CreateOutcome::Delegate(reason))`. Callers that need other
    /// options use [`CloneBackend::create`].
    fn create_view(&self, req: &CreateRequest) -> Result<CreateOutcome, BackendError> {
        self.create(req, &CreateOptions::default())
    }

    fn inspect(&self, view: &ViewHandle) -> Result<ViewReport, BackendError> {
        let l = self.locate(view)?;
        match l.state {
            LocatedState::Pending => Ok(ViewReport {
                coverage: Coverage::Pending {
                    reason: PendingReason::OperationInProgress,
                },
                shared_bytes: 0,
                private_bytes: 0,
                unmeasurable: Unmeasurable::default(),
            }),
            // A missing path is never deletion: report it as unknown.
            LocatedState::Missing => Ok(ViewReport {
                coverage: Coverage::Unknown,
                shared_bytes: 0,
                private_bytes: 0,
                unmeasurable: Unmeasurable::default(),
            }),
            LocatedState::Managed => {
                let (shared_bytes, private_bytes, unmeasurable) = self.measure(view, &l)?;
                Ok(ViewReport {
                    coverage: Coverage::Managed,
                    shared_bytes,
                    private_bytes,
                    unmeasurable,
                })
            }
        }
    }

    fn reshare_candidates(&self, view: &ViewHandle) -> Result<Vec<Candidate>, BackendError> {
        self.locate_ready(view)?;
        let mut out = Vec::new();
        for f in tracked_files(&self.git, &view.path)? {
            let Ok(meta) = fs::symlink_metadata(view.path.join(&f.rel)) else {
                continue;
            };
            if meta.is_file() {
                out.push(Candidate {
                    view: view.clone(),
                    rel_path: f.rel,
                    observed: expectation_of(&meta),
                });
            }
        }
        Ok(out)
    }

    fn reshare(&self, c: &Candidate, exp: &Expectation) -> Result<ReshareOutcome, BackendError> {
        let mut out = self.reshare_many(&c.view, &[(c.rel_path.clone(), *exp)])?;
        Ok(out.remove(0))
    }

    fn estimate_reclaim(&self, view: &ViewHandle) -> Result<ReclaimEstimate, BackendError> {
        let l = self.locate_ready(view)?;
        let (_, private, unmeasurable) = self.measure(view, &l)?;
        Ok(ReclaimEstimate {
            reclaimable_bytes: private,
            unmeasurable,
        })
    }

    /// Clones are ordinary files, so nothing moves: the marker goes away and
    /// Git's state is verified. The worktree stays registered.
    fn release(&self, view: &ViewHandle) -> Result<ReleaseReport, BackendError> {
        let l = self.locate_ready(view)?;
        let op = new_op_id();
        let journal = FileJournal::at(state_dir(&l.common).join("journal.log"));
        journal.append(&op, "release", JournalState::Intent)?;
        remove_marker(&l.admin).map_err(|e| BackendError::Io {
            kind: e.kind(),
            context: "remove managed marker".into(),
        })?;
        // The worktree must still be sound for plain Git.
        let head = self
            .git
            .rev_parse(&view.path, "HEAD")
            .map_err(|e| map_git("verify HEAD after release", &e))?;
        if head.is_none() {
            return Err(BackendError::Internal(
                "HEAD unreadable after release".into(),
            ));
        }
        journal.append(&op, "release", JournalState::Done)?;
        Ok(ReleaseReport::default())
    }

    /// Reports from the journal without changing anything: complete operations
    /// are `completed`, fully undone ones `rolled_back`, and anything
    /// unfinished is `needs_attention`, left visible and never guessed at.
    /// The frozen signature carries a journal and no repository, so it cannot
    /// act; settling interrupted operations is [`CloneBackend::recover_repo`].
    fn recover(&self, journal: &dyn JournalReader) -> Result<RecoveryReport, BackendError> {
        Ok(classify(&journal.entries()?))
    }
}

// ---------------------------------------------------------------------------
// Operation context and steps
// ---------------------------------------------------------------------------

pub(crate) const MARKER: &str = "tadpole-managed";

/// What worktrees made before the rename carry in Git's admin directory. Readers accept both
/// names; nothing writes this one; removal deletes whichever exists (R1 change request 7.1).
pub const LEGACY_MARKER: &str = "treepool-managed"; // legacy-name: worktrees made before the rename carry it

/// The marker file of this worktree's admin directory, whichever name it has (new first).
pub fn existing_marker(admin: &Path) -> Option<PathBuf> {
    [MARKER, LEGACY_MARKER]
        .into_iter()
        .map(|n| admin.join(n))
        .find(|p| p.is_file())
}

/// Delete the marker, whichever name it has. `NotFound` only when neither exists.
pub fn remove_marker(admin: &Path) -> io::Result<()> {
    let mut removed = false;
    let mut missing = None;
    for name in [MARKER, LEGACY_MARKER] {
        match fs::remove_file(admin.join(name)) {
            Ok(()) => removed = true,
            Err(e) if e.kind() == io::ErrorKind::NotFound => missing = Some(e),
            Err(e) => return Err(e),
        }
    }
    match (removed, missing) {
        (false, Some(e)) => Err(e),
        _ => Ok(()),
    }
}

/// Why a step after registration stopped.
#[derive(Debug)]
enum Fail {
    Cancelled,
    NoSpace,
    Other(String),
    /// Something this operation did not write occupies a name it needed
    /// (E20). Those names are untouched; the operation stops and stays
    /// visible as unfinished. The names are kept for the day `BackendError`
    /// (frozen) can carry them; today the caller learns only `NeedsRecovery`.
    Preserved(Vec<PathBuf>),
    /// The start point moved between eligibility and registration: Git
    /// registered the worktree at a commit other than the one the clone set
    /// was planned for. `register` took its own registration back; the request
    /// belongs to plain Git.
    StartMoved,
}

impl Fail {
    /// The cause in words, for the failure record. No file contents.
    fn describe(&self) -> String {
        match self {
            Fail::Cancelled => "cancelled".to_owned(),
            Fail::NoSpace => "no space left on the device".to_owned(),
            Fail::Other(m) => m.clone(),
            Fail::Preserved(paths) => format!(
                "{} path(s) hold something this operation did not write; they were left untouched",
                paths.len()
            ),
            Fail::StartMoved => {
                "the start point moved while the worktree was registered".to_owned()
            }
        }
    }
}

/// The first few lines of Git's stderr on one line, bounded.
fn stderr_summary(stderr: &str) -> String {
    let joined = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(4)
        .collect::<Vec<_>>()
        .join(" | ");
    if joined.is_empty() {
        return "Git printed nothing".to_owned();
    }
    let mut end = joined.len().min(500);
    while !joined.is_char_boundary(end) {
        end -= 1;
    }
    joined[..end].to_owned()
}

/// Git's own transient refusals: another process holds a lock Git wanted.
fn is_transient_git_lock(message: &str) -> bool {
    message.contains("Unable to create") && message.contains(".lock")
        || message.contains("cannot lock ref")
        || message.contains("could not lock")
        || message.contains("another git process")
}

/// Attempts at registration, and the pause before each retry.
const REGISTER_RETRIES: [std::time::Duration; 3] = [
    std::time::Duration::from_millis(60),
    std::time::Duration::from_millis(200),
    std::time::Duration::from_millis(600),
];

impl From<publish::MoveError> for Fail {
    fn from(e: publish::MoveError) -> Self {
        if e.no_space {
            Fail::NoSpace
        } else {
            Fail::Other(e.what)
        }
    }
}

impl From<BackendError> for Fail {
    fn from(e: BackendError) -> Self {
        match e {
            BackendError::NoSpace => Fail::NoSpace,
            other => Fail::Other(other.to_string()),
        }
    }
}

struct Cx<'a> {
    #[cfg_attr(not(test), allow(dead_code))]
    backend: &'a CloneBackend,
    git: &'a Git,
    op: OpId,
    journal: FileJournal,
    common: PathBuf,
    cancel: Option<CancelToken>,
    layout: Layout,
}

impl Cx<'_> {
    fn intent(&self, step: &str) -> Result<(), BackendError> {
        self.journal.append(&self.op, step, JournalState::Intent)?;
        #[cfg(test)]
        if let Some(h) = self.backend.step_hook.lock().unwrap().as_ref() {
            h(step);
        }
        Ok(())
    }

    fn done(&self, step: &str) -> Result<(), BackendError> {
        self.journal.append(&self.op, step, JournalState::Done)?;
        #[cfg(test)]
        if let Some(h) = self.backend.done_hook.lock().unwrap().as_ref() {
            h(step);
        }
        Ok(())
    }

    fn cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::SeqCst))
    }

    fn check(&self) -> Result<(), Fail> {
        if self.cancelled() {
            Err(Fail::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Journals `Intent`, runs `body`, journals `Done`. A failure leaves the
    /// `Intent` as the last word on the step.
    fn step<T>(&self, name: &str, body: impl FnOnce() -> Result<T, Fail>) -> Result<T, Fail> {
        self.intent(name)?;
        self.check()?;
        let out = body()?;
        self.done(name)?;
        Ok(out)
    }

    /// Runs Git; a kill on cancel, `NoSpace` on a full disk.
    fn git(&self, cwd: &Path, args: &[&OsStr], stdin: Option<&[u8]>) -> Result<Vec<u8>, Fail> {
        self.git_as(self.git, cwd, args, stdin)
    }

    fn git_as(
        &self,
        git: &Git,
        cwd: &Path,
        args: &[&OsStr],
        stdin: Option<&[u8]>,
    ) -> Result<Vec<u8>, Fail> {
        match run_git(git, cwd, args, stdin, self.cancel.as_deref()) {
            Ok(out) if out.code == Some(0) => Ok(out.stdout),
            Ok(out) if out.stderr.contains("No space left on device") => Err(Fail::NoSpace),
            Ok(out) => Err(Fail::Other(format!(
                "git {} exited {}: {}",
                args.first()
                    .map(|a| a.to_string_lossy())
                    .unwrap_or_default(),
                out.code
                    .map_or_else(|| "by a signal".to_owned(), |c| c.to_string()),
                stderr_summary(&out.stderr)
            ))),
            Err(RunError::Cancelled) => Err(Fail::Cancelled),
            Err(RunError::Io(k)) => Err(Fail::Other(format!("git io error: {k}"))),
        }
    }

    fn register(
        &self,
        anchor: &Path,
        wt: &Path,
        branch: Option<&str>,
        start: Option<&str>,
        commit: &CommitId,
    ) -> Result<(), Fail> {
        self.check()?;
        if let Some(holder) = &self.layout.holder {
            // Hidden publication: the operation's own directory exists before
            // Git is asked to register anything inside it.
            let io = |e: io::Error| {
                if is_enospc(&e) {
                    Fail::NoSpace
                } else {
                    Fail::Other(format!("operation directory: {}", e.kind()))
                }
            };
            if let Some(parent) = self.layout.op_dir.parent() {
                fs::create_dir_all(parent).map_err(io)?;
            }
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&self.layout.op_dir)
                .map_err(io)?;
            fs::create_dir(holder).map_err(io)?;
        }
        let mut args: Vec<&OsStr> = vec![
            OsStr::new("worktree"),
            OsStr::new("add"),
            OsStr::new("--no-checkout"),
        ];
        match branch {
            Some(name) => {
                args.push(OsStr::new("-b"));
                args.push(OsStr::new(name));
            }
            None => args.push(OsStr::new("--detach")),
        }
        args.push(wt.as_os_str());
        // No typed start point means the command line had none: Git starts at
        // `HEAD` and the new branch's reflog says "Created from HEAD". Only when
        // the checkout Git runs in has that very commit at `HEAD`; otherwise
        // (a request made from another worktree) the commit id is the start.
        let implicit_head = start.is_none()
            && branch.is_some()
            && self.git_head(anchor).is_some_and(|h| h == *commit);
        args.push(OsStr::new(match start {
            Some(s) => s,
            None if implicit_head => "HEAD",
            None => commit.as_str(),
        }));
        self.add_worktree(anchor, wt, branch, &args)?;
        #[cfg(test)]
        if let Some(h) = self.backend.step_hook.lock().unwrap().as_ref() {
            h("registered");
        }
        // Re-read the registered HEAD and verify the intended target.
        let head = self.git_head(wt);
        if !matches!(&head, Some(h) if *h == *commit) {
            // Git resolved the start point by name again, and it no longer names
            // the commit eligibility read (a `git fetch` is enough, and it may
            // move again before anything here looks). That is a lost race, not
            // a fault: take back exactly what was just registered and let plain
            // Git do the request. A start given as a commit id cannot move, so a
            // mismatch there is a real fault and stays visible.
            let by_name = start.is_some() || implicit_head;
            return match &head {
                Some(h) if by_name => {
                    self.undo_registration(anchor, wt, branch, h)?;
                    Err(Fail::StartMoved)
                }
                _ => Err(Fail::Other(format!(
                    "registered HEAD {} is not the target {}",
                    head.as_ref().map_or("(unreadable)", |h| h.as_str()),
                    commit.as_str()
                ))),
            };
        }
        // Plain Git finishes `worktree add` with `git reset --hard` in the new
        // worktree. That leaves `ORIG_HEAD` and, on a branch, the reflog line
        // `reset: moving to HEAD`. `--no-checkout` skips it, and the files are
        // written by the later steps, so make the same two records here. A soft
        // reset touches neither the index nor any file.
        self.check()?;
        // Idempotent, so a lock another process holds for a moment (the branch
        // ref is locked to move it) is waited out the same way.
        let mut retries = REGISTER_RETRIES.iter();
        loop {
            let reset = self.git(
                wt,
                &[
                    OsStr::new("reset"),
                    OsStr::new("--soft"),
                    OsStr::new("--quiet"),
                    OsStr::new("HEAD"),
                ],
                None,
            );
            match (reset, retries.next()) {
                (Ok(_), _) => return Ok(()),
                (Err(Fail::Other(m)), Some(pause)) if is_transient_git_lock(&m) => {
                    self.check()?;
                    std::thread::sleep(*pause);
                }
                (Err(e), _) => return Err(e),
            }
        }
    }

    /// `git worktree add`, retried a few times when another process holds a
    /// lock Git wanted (Git's own refusal is transient). A retry happens only
    /// when the failed attempt left nothing behind.
    fn add_worktree(
        &self,
        anchor: &Path,
        wt: &Path,
        branch: Option<&str>,
        args: &[&OsStr],
    ) -> Result<(), Fail> {
        let mut retries = REGISTER_RETRIES.iter();
        loop {
            let failure = match self.git(anchor, args, None) {
                Ok(_) => return Ok(()),
                Err(Fail::Other(m)) if is_transient_git_lock(&m) => m,
                Err(other) => return Err(other),
            };
            let left_something = exists(wt)
                || self
                    .git
                    .worktree_list(anchor)
                    .map(|l| l.iter().any(|w| canon(&w.path) == canon(wt)))
                    .unwrap_or(true)
                || branch.is_some_and(|b| branch_exists(self.git, anchor, b).unwrap_or(true));
            let Some(pause) = retries.next().filter(|_| !left_something) else {
                return Err(Fail::Other(failure));
            };
            self.check()?;
            std::thread::sleep(*pause);
        }
    }

    /// Takes back the registration `register` just made: the worktree directory
    /// (only if it holds nothing but Git's `.git` file), its admin entry, and
    /// the branch Git created for it (only if it still points where Git put
    /// it). Anything else found is left as found and the failure says so.
    fn undo_registration(
        &self,
        anchor: &Path,
        wt: &Path,
        branch: Option<&str>,
        head: &CommitId,
    ) -> Result<(), Fail> {
        let only_git_file = fs::read_dir(wt)
            .map(|d| d.flatten().all(|e| e.file_name() == ".git"))
            .unwrap_or(false);
        if !only_git_file {
            return Err(Fail::Other(
                "start point moved, but the new worktree holds more than Git's own file".into(),
            ));
        }
        self.git(
            anchor,
            &[
                OsStr::new("worktree"),
                OsStr::new("remove"),
                OsStr::new("--force"),
                wt.as_os_str(),
            ],
            None,
        )?;
        if let Some(name) = branch {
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

    fn git_head(&self, wt: &Path) -> Option<CommitId> {
        self.git.rev_parse(wt, "HEAD").ok().flatten()
    }

    /// Cleans up after a failed `register`: if Git left nothing behind the
    /// attempt is undone and reported precisely; otherwise it stays visible.
    fn fail_registration(
        &self,
        anchor: &Path,
        wt: &Path,
        branch: Option<&str>,
        fail: Fail,
    ) -> BackendError {
        let registered = self
            .git
            .worktree_list(anchor)
            .map(|l| l.iter().any(|w| canon(&w.path) == canon(wt)))
            .unwrap_or(true);
        if !registered && !exists(wt) {
            self.abandon();
            return match fail {
                Fail::NoSpace => BackendError::NoSpace,
                Fail::Cancelled => BackendError::Busy,
                Fail::Other(m) => registration_error(m, branch),
                Fail::Preserved(_) | Fail::StartMoved => BackendError::NeedsRecovery {
                    op_id: self.op.clone(),
                },
            };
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
    fn abandon(&self) {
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

    /// Writes why the operation stopped next to its journal, so the caller and
    /// `doctor` can say it in words. Diagnostic only.
    fn record_cause(&self, fail: &Fail) {
        write_failure_cause(&self.common, &self.op, &fail.describe());
    }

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
            // Exit 1 means "some file differs from the index": plain Git reports
            // that in status, so it is not a failure here.
            match run_git(
                self.git,
                wt,
                &[
                    OsStr::new("update-index"),
                    OsStr::new("-q"),
                    OsStr::new("--refresh"),
                ],
                None,
                self.cancel.as_deref(),
            ) {
                Ok(o) if matches!(o.code, Some(0 | 1)) => Ok(()),
                Ok(o) if o.stderr.contains("No space left on device") => Err(Fail::NoSpace),
                Ok(o) => Err(Fail::Other(format!(
                    "git update-index exited {}: {}",
                    o.code
                        .map_or_else(|| "by a signal".to_owned(), |c| c.to_string()),
                    stderr_summary(&o.stderr)
                ))),
                Err(RunError::Cancelled) => Err(Fail::Cancelled),
                Err(RunError::Io(k)) => Err(Fail::Other(format!("git io error: {k}"))),
            }
        })?;
        if self.layout.holder.is_some() {
            self.step("move", || self.relocate(anchor, final_path))?;
        }
        self.step("finish", || self.finish(final_path))
    }

    /// Hidden publication, last step: take the caller's name with
    /// `git worktree move`. Nothing is replaced: an existing name, even an empty
    /// directory, fails the step and is left as found. The finished tree stays
    /// where it was built, registered and complete, until recovery moves it.
    fn relocate(&self, anchor: &Path, final_path: &Path) -> Result<(), Fail> {
        let holder = self.layout.holder.as_deref().expect("hidden publication");
        let _lock = RepoLock::acquire(&self.common)?;
        if exists(final_path) {
            return Err(Fail::Preserved(vec![final_path.to_path_buf()]));
        }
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

    /// Verified clones into private staging. Returns what may be published.
    fn stage(
        &self,
        wt: &Path,
        staging: &Path,
        clone_set: &[CloneEntry],
        sources: &[PathBuf],
    ) -> Result<Staged, Fail> {
        let io = |e: io::Error| Fail::Other(format!("staging: {}", e.kind()));
        match fs::DirBuilder::new().mode(0o700).create(staging) {
            Ok(()) => {}
            Err(e) => return Err(if is_enospc(&e) { Fail::NoSpace } else { io(e) }),
        }
        let sizes = self.blob_sizes(wt, clone_set)?;
        let dst = Dir::open(staging).map_err(io)?;
        let mut dst_walk = DirWalk::new();
        let mut srcs: Vec<Source> = sources
            .iter()
            .filter_map(|s| {
                Some(Source {
                    dir: Dir::open(s).ok()?,
                    walk: DirWalk::new(),
                })
            })
            .collect();
        let mut cloned: Vec<PathBuf> = Vec::new();
        let mut withheld: HashSet<PathBuf> = HashSet::new();
        let mut bail = false;
        'files: for (i, entry) in clone_set.iter().enumerate() {
            if i % 64 == 0 {
                self.check()?;
            }
            let (Some(oid), Some(size)) = (Oid::from_hex(&entry.blob), sizes.get(&entry.blob))
            else {
                continue;
            };
            let expect = BlobExpect {
                oid,
                size: *size,
                executable: entry.mode == FileMode::Executable,
            };
            for src in &mut srcs {
                let opts = CloneOpts {
                    // Directories are made as Git makes them; staging itself
                    // is private (0700) and is never published.
                    dir_mode: 0o777,
                };
                match clone_file_walked(
                    &mut src.walk,
                    &src.dir,
                    &entry.path,
                    &mut dst_walk,
                    &dst,
                    &expect,
                    &opts,
                ) {
                    Ok(_) => {
                        cloned.push(entry.path.clone());
                        continue 'files;
                    }
                    // This source cannot supply the file: try the next, or let
                    // Git write it.
                    Err(
                        CloneError::SourceMissing
                        | CloneError::SymlinkRefused
                        | CloneError::NotRegularFile
                        | CloneError::ContentMismatch
                        | CloneError::ModeMismatch
                        | CloneError::CrossVolume,
                    ) => {}
                    Err(CloneError::NoSpace) => return Err(Fail::NoSpace),
                    Err(CloneError::Collision(_)) => {
                        // The volume says this name is another spelling of one
                        // already staged. Withhold both: Git writes them in its
                        // own order, as plain Git would.
                        withheld.insert(entry.path.clone());
                        if let Some(peer) = colliding_peer(staging, &entry.path) {
                            withheld.insert(peer);
                        } else {
                            bail = true;
                        }
                        continue 'files;
                    }
                    // Anything else is unexpected: publish nothing, let Git
                    // write the whole tree.
                    Err(_) => {
                        bail = true;
                        continue 'files;
                    }
                }
            }
        }
        let (files, discard): (Vec<PathBuf>, Vec<PathBuf>) = cloned
            .into_iter()
            .partition(|p| !bail && !p.ancestors().any(|a| withheld.contains(a)));
        let sizes = clone_set
            .iter()
            .filter_map(|e| sizes.get(&e.blob).map(|n| (e.path.clone(), *n)))
            .collect();
        Ok(Staged {
            files,
            discard,
            created_dirs: dst_walk.created().to_vec(),
            sizes,
        })
    }

    fn blob_sizes(
        &self,
        wt: &Path,
        clone_set: &[CloneEntry],
    ) -> Result<HashMap<String, u64>, Fail> {
        let mut input = Vec::new();
        for e in clone_set {
            input.extend_from_slice(e.blob.as_bytes());
            input.push(b'\n');
        }
        let out = self.git(
            wt,
            &[OsStr::new("cat-file"), OsStr::new("--batch-check")],
            Some(&input),
        )?;
        let mut sizes = HashMap::new();
        for line in String::from_utf8_lossy(&out).lines() {
            let mut it = line.split(' ');
            if let (Some(oid), Some(_kind), Some(size)) = (it.next(), it.next(), it.next()) {
                if let Ok(n) = size.parse::<u64>() {
                    sizes.insert(oid.to_owned(), n);
                }
            }
        }
        Ok(sizes)
    }

    /// Moves staged files into the worktree, exclusively: an existing name is
    /// never overwritten.
    ///
    /// Staging holds exactly the verified files (everything else was removed
    /// first), so a directory that does not exist in the worktree is moved with
    /// **one** `renameatx_np(RENAME_EXCL)` and carries all its files with it.
    /// A name that does exist (an early editor's file or directory, or another
    /// spelling of one) is never replaced: a file is left for Git, which then
    /// refuses it and the creation fails visibly; a directory is entered and
    /// its entries are moved one by one under the same rule. Per-file hard
    /// links and the staging tree's unlink pass are gone.
    fn publish(
        &self,
        wt: &Path,
        staging: &Path,
        staged: &Staged,
    ) -> Result<HashSet<PathBuf>, Fail> {
        let fail = |what: &str, e: &io::Error| {
            if is_enospc(e) {
                Fail::NoSpace
            } else {
                Fail::Other(format!("{what}: {}", e.kind()))
            }
        };
        // What is not to be published goes first, so what remains in staging is
        // exactly the files to move and the directories that hold them. If any
        // removal fails, directories are no longer moved whole.
        let mut exact = true;
        for p in &staged.discard {
            match fs::remove_file(staging.join(p)) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(_) => exact = false,
            }
        }
        let live: HashSet<&Path> = staged
            .files
            .iter()
            .flat_map(|p| p.ancestors().skip(1))
            .filter(|a| !a.as_os_str().is_empty())
            .collect();
        for d in staged.created_dirs.iter().rev() {
            if !live.contains(d.as_path()) {
                match fs::remove_dir(staging.join(d)) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(_) => exact = false,
                }
            }
        }
        let mut tree = publish::Node::default();
        for p in &staged.files {
            tree.insert(p);
        }
        let from = Dir::open(staging).map_err(|e| fail("open staging", &e))?;
        let to = Dir::open(wt).map_err(|e| fail("open worktree", &e))?;
        let mut published = HashSet::new();
        let mut moved = 0usize;
        publish::move_tree(
            &from,
            staging,
            &to,
            &tree,
            Path::new(""),
            exact,
            &mut published,
            &mut || {
                moved += 1;
                if moved.is_multiple_of(64) {
                    self.check()
                } else {
                    Ok(())
                }
            },
        )?;
        // Whatever is left in staging was not published (a name that was taken)
        // or is an emptied directory. Staging is ours alone: private and created
        // by this operation.
        match fs::remove_dir_all(staging) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(Fail::Other(format!("staging cleanup: {}", e.kind()))),
        }
        Ok(published)
    }

    /// Git builds the index, then writes every path we did not publish.
    ///
    /// Nothing here replaces a name that is not ours (E20, see
    /// [`crate::clone::publish`]): the index is built privately and published
    /// with an exclusive link, and files are written without `-f`.
    fn fill(
        &self,
        wt: &Path,
        staging: &Path,
        published: &HashSet<PathBuf>,
        sizes: &HashMap<PathBuf, u64>,
    ) -> Result<(), Fail> {
        let admin = git_dir_of(wt).ok_or_else(|| Fail::Other("worktree .git unreadable".into()))?;
        let private = admin.join(format!("index.tadpole-{}", self.op));
        let _ = fs::remove_file(&private);
        let git = self.git.clone().env("GIT_INDEX_FILE", &private);
        let built = self
            .git_as(
                &git,
                wt,
                &[OsStr::new("read-tree"), OsStr::new("HEAD")],
                None,
            )
            .and_then(
                |_| match publish::link_exclusive(&private, &admin.join("index")) {
                    Ok(()) => Ok(()),
                    // Somebody staged something here first. It is theirs.
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        Err(Fail::Preserved(vec![admin.join("index")]))
                    }
                    Err(e) if is_enospc(&e) => Err(Fail::NoSpace),
                    Err(e) => Err(Fail::Other(format!("publish index: {}", e.kind()))),
                },
            );
        let _ = fs::remove_file(&private);
        built?;
        let listing = self.git(wt, &[OsStr::new("ls-files"), OsStr::new("-z")], None)?;
        let mut wanted: Vec<PathBuf> = Vec::new();
        let mut needed = 0u64;
        for path in listing.split(|b| *b == 0).filter(|p| !p.is_empty()) {
            let rel = Path::new(OsStr::from_bytes(path));
            if !published.contains(rel) {
                wanted.push(rel.to_path_buf());
                needed += sizes.get(rel).copied().unwrap_or(0);
            }
        }
        if wanted.is_empty() {
            return Ok(());
        }
        let before =
            publish::without_aliases_of_published(wt, publish::occupied(wt, &wanted), published);
        // Everything this run may have written: the collision check below must
        // see a published spelling as well as a wanted one.
        let ours: Vec<PathBuf> = wanted.iter().chain(published.iter()).cloned().collect();
        let out = match run_git(
            self.git,
            wt,
            &[
                OsStr::new("checkout-index"),
                OsStr::new("-z"),
                OsStr::new("--stdin"),
            ],
            Some(&nul_list(&wanted)),
            self.cancel.as_deref(),
        ) {
            Ok(o) => o,
            Err(RunError::Cancelled) => return Err(Fail::Cancelled),
            Err(RunError::Io(k)) => return Err(Fail::Other(format!("git io error: {k}"))),
        };
        if out.code == Some(0) {
            return Ok(());
        }
        let (refused, other) = publish::refused_paths(&out.stderr);
        let sorted = publish::classify_refusals(wt, &refused, &before, &ours);
        // Another spelling of a file Git just wrote in this very run: plain
        // Git's own order, for these names only.
        if !sorted.collisions.is_empty() {
            self.git(
                wt,
                &[
                    OsStr::new("checkout-index"),
                    OsStr::new("-f"),
                    OsStr::new("-z"),
                    OsStr::new("--stdin"),
                ],
                Some(&nul_list(&sorted.collisions)),
            )?;
        }
        let mut kept = sorted.preserved;
        let extra: Vec<PathBuf> = before.into_iter().filter(|p| !kept.contains(p)).collect();
        kept.extend(extra);
        if !kept.is_empty() {
            return Err(Fail::Preserved(kept));
        }
        if out.stderr.contains("No space left on device") {
            return Err(Fail::NoSpace);
        }
        if other {
            // Git reports a failed write without the system error and removes
            // the partial file. If the volume cannot hold what was needed, that
            // is a full disk.
            return Err(if lacks_room(staging.parent().unwrap_or(wt), needed) {
                Fail::NoSpace
            } else {
                Fail::Other(format!(
                    "git checkout-index exited {}: {}",
                    out.code
                        .map_or_else(|| "by a signal".to_owned(), |c| c.to_string()),
                    stderr_summary(&out.stderr)
                ))
            });
        }
        Ok(())
    }

    fn finish(&self, wt: &Path) -> Result<(), Fail> {
        let admin = git_dir_of(wt).ok_or_else(|| Fail::Other("worktree .git unreadable".into()))?;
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
        // Staging was removed after publish (see `publish`).
        remove_op_record(&self.common, &self.op)
            .map_err(|e| Fail::Other(format!("operation record: {}", e.kind())))?;
        Ok(())
    }
}

struct Staged {
    files: Vec<PathBuf>,
    /// Cloned files that must not be published (withheld by a collision or by a
    /// bail-out). They are removed from staging before anything is moved.
    discard: Vec<PathBuf>,
    /// Directories staging created, parents before children.
    created_dirs: Vec<PathBuf>,
    /// Blob size of every file in the clone set, by path.
    sizes: HashMap<PathBuf, u64>,
}

/// One clone source with its kept directory walk.
struct Source {
    dir: Dir,
    walk: DirWalk,
}

struct Located {
    common: PathBuf,
    admin: PathBuf,
    state: LocatedState,
    all: Vec<Worktree>,
}

enum LocatedState {
    Managed,
    Pending,
    /// Registered and ours, but the directory is gone or offline.
    Missing,
}

/// `path NUL path NUL ...` for `-z --stdin`.
fn nul_list(paths: &[PathBuf]) -> Vec<u8> {
    let mut out = Vec::new();
    for p in paths {
        out.extend_from_slice(p.as_os_str().as_bytes());
        out.push(0);
    }
    out
}

/// The name the volume gives a staged entry that collides with `rel`: the entry
/// in the same directory with the same inode. `None` if it cannot be found.
fn colliding_peer(staging: &Path, rel: &Path) -> Option<PathBuf> {
    let full = staging.join(rel);
    let ino = fs::symlink_metadata(&full).ok()?.ino();
    let parent_rel = rel.parent().unwrap_or(Path::new(""));
    let name = rel.file_name()?;
    for e in fs::read_dir(staging.join(parent_rel)).ok()? {
        let e = e.ok()?;
        if e.file_name() != name && e.metadata().ok()?.ino() == ino {
            return Some(parent_rel.join(e.file_name()));
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Per-repository state: lock, operation records
// ---------------------------------------------------------------------------

pub(crate) struct RepoLock {
    _file: File,
}

impl RepoLock {
    /// Blocks until this process holds the repository's exclusive `flock`.
    /// Released when dropped, including when the process dies.
    pub(crate) fn acquire(common: &Path) -> Result<Self, BackendError> {
        let dir = state_dir(common);
        let io = |context: &str| {
            let context = context.to_owned();
            move |e: io::Error| BackendError::Io {
                kind: e.kind(),
                context,
            }
        };
        ensure_state_dirs(common).map_err(io("create state directory"))?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("lock"))
            .map_err(io("open repository lock"))?;
        loop {
            // SAFETY: valid descriptor owned by `file`.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
            if rc == 0 {
                return Ok(Self { _file: file });
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(io("take repository lock")(e));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Git helpers
// ---------------------------------------------------------------------------

fn map_git(context: &str, e: &GitError) -> BackendError {
    match e {
        GitError::Spawn { kind, .. } | GitError::Io { kind, .. } => BackendError::Io {
            kind: *kind,
            context: context.to_owned(),
        },
        GitError::Failed { stderr, .. } if stderr.contains("No space left on device") => {
            BackendError::NoSpace
        }
        other => BackendError::Internal(format!("{context}: {other}")),
    }
}

pub(crate) enum RunError {
    Cancelled,
    Io(io::ErrorKind),
}

pub(crate) struct RunOut {
    pub(crate) code: Option<i32>,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: String,
}

/// Runs the pinned Git with its environment policy, feeding `stdin`, and kills
/// the child if `cancel` is set while it runs.
pub(crate) fn run_git(
    git: &Git,
    cwd: &Path,
    args: &[&OsStr],
    stdin: Option<&[u8]>,
    cancel: Option<&AtomicBool>,
) -> Result<RunOut, RunError> {
    let mut child = Command::new(git.spawn_path())
        .current_dir(cwd)
        .env_clear()
        .envs(git.child_env())
        .args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| RunError::Io(e.kind()))?;
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let mut in_pipe = child.stdin.take();
    let (status, stdout, stderr) = std::thread::scope(|s| {
        let out = s.spawn(move || {
            let mut buf = Vec::new();
            if let Some(p) = out_pipe.as_mut() {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        });
        let err = s.spawn(move || {
            let mut buf = Vec::new();
            if let Some(p) = err_pipe.as_mut() {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        });
        if let (Some(mut pipe), Some(data)) = (in_pipe.take(), stdin) {
            s.spawn(move || {
                // Git may exit before reading everything.
                let _ = pipe.write_all(data);
            });
        }
        let status = if cancel.is_none() {
            // Nothing can ask for a kill: block until the child exits instead
            // of polling for it (E1b: a poll adds up to its interval to every
            // one of the creation's Git processes).
            Some(child.wait())
        } else {
            loop {
                if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                match child.try_wait() {
                    Ok(Some(st)) => break Some(Ok(st)),
                    Ok(None) => std::thread::sleep(Duration::from_millis(2)),
                    Err(e) => break Some(Err(e)),
                }
            }
        };
        (
            status,
            out.join().unwrap_or_default(),
            err.join().unwrap_or_default(),
        )
    });
    match status {
        None => Err(RunError::Cancelled),
        Some(Err(e)) => Err(RunError::Io(e.kind())),
        Some(Ok(st)) => Ok(RunOut {
            code: st.code(),
            stdout,
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        }),
    }
}

/// The registered worktrees and a directory Git can run in. For a repository
/// with no existing checkout the anchor is the Git directory itself and the
/// returned list is empty.
pub(crate) fn anchor_of(
    git: &Git,
    common: &Path,
) -> Result<(Vec<Worktree>, PathBuf), BackendError> {
    let listed = git
        .worktree_list(common)
        .map_err(|e| map_git("list worktrees", &e))?;
    let anchor = listed
        .iter()
        .find(|w| !matches!(w.head, crate::git::WorktreeHead::Bare) && w.path.is_dir())
        .map(|w| w.path.clone());
    match anchor {
        Some(a) => Ok((listed, a)),
        None => Ok((Vec::new(), common.to_path_buf())),
    }
}

fn check_branch_name(git: &Git, common: &Path, name: &str) -> Result<(), BackendError> {
    let invalid = || BackendError::InvalidRequest(format!("invalid branch name: {name:?}"));
    if name.is_empty() || name.starts_with('-') || name.contains('\0') {
        return Err(invalid());
    }
    let out = run_git(
        git,
        common,
        &[
            OsStr::new("check-ref-format"),
            OsStr::new("--branch"),
            OsStr::new(name),
        ],
        None,
        None,
    )
    .map_err(|e| match e {
        RunError::Io(kind) => BackendError::Io {
            kind,
            context: "check branch name".into(),
        },
        RunError::Cancelled => BackendError::Busy,
    })?;
    if out.code == Some(0) {
        Ok(())
    } else {
        Err(invalid())
    }
}

fn branch_exists(git: &Git, cwd: &Path, name: &str) -> Result<bool, BackendError> {
    let full = format!("refs/heads/{name}");
    let out = run_git(
        git,
        cwd,
        &[
            OsStr::new("rev-parse"),
            OsStr::new("--verify"),
            OsStr::new("--quiet"),
            OsStr::new(&full),
        ],
        None,
        None,
    )
    .map_err(|_| BackendError::Internal("check branch".into()))?;
    Ok(out.code == Some(0))
}

pub(crate) struct Tracked {
    pub(crate) rel: PathBuf,
    /// The repository uses SHA-256 object ids.
    pub(crate) sha256: bool,
}

/// Regular files (`100644`, `100755`) in the index of the worktree at `wt`.
fn tracked_files(git: &Git, wt: &Path) -> Result<Vec<Tracked>, BackendError> {
    let out = run_git(
        git,
        wt,
        &[OsStr::new("ls-files"), OsStr::new("-s"), OsStr::new("-z")],
        None,
        None,
    )
    .map_err(|_| BackendError::Internal("list tracked files".into()))?;
    if out.code != Some(0) {
        return Err(BackendError::Internal("list tracked files failed".into()));
    }
    let mut files = Vec::new();
    for rec in out.stdout.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let Some(tab) = rec.iter().position(|b| *b == b'\t') else {
            continue;
        };
        let meta = &rec[..tab];
        if meta.starts_with(b"100644 ") || meta.starts_with(b"100755 ") {
            let oid_len = meta.split(|b| *b == b' ').nth(1).map_or(0, <[u8]>::len);
            files.push(Tracked {
                rel: PathBuf::from(OsStr::from_bytes(&rec[tab + 1..])),
                sha256: oid_len == 64,
            });
        }
    }
    Ok(files)
}

/// Whether worktree number `idx` of `listed` (Git lists the main checkout
/// first) may serve as a base. A busy one never. While some operation record is
/// `Unknown` a half-built worktree could be any of them, so only the main
/// checkout and managed worktrees count.
fn settled(
    idx: usize,
    w: &Worktree,
    scan: &OpScan,
    busy: &HashSet<PathBuf>,
    common: &Path,
) -> bool {
    if busy.contains(&canon(&w.path)) || inside_operation_dir(scan, &canon(&w.path)) {
        return false;
    }
    if idx == 0 || !scan.has_unknown() {
        return true;
    }
    admin_dir(&w.path, common).is_some_and(|a| existing_marker(&a).is_some())
}

/// Whether `path` lies inside the scratch directory of an unfinished operation.
/// A hidden build is registered there, under a name that is not the caller's.
fn inside_operation_dir(scan: &OpScan, path: &Path) -> bool {
    scan.records.iter().any(|(_, r)| match r {
        RecordState::Known(r) => path.starts_with(canon(&r.staging)),
        RecordState::Unknown => false,
    })
}

fn rank_sources(
    listed: &[Worktree],
    commit: &CommitId,
    scan: &OpScan,
    common: &Path,
    volume: u64,
) -> Vec<PathBuf> {
    let busy = scan.busy_paths();
    let mut usable: Vec<&Worktree> = listed
        .iter()
        .enumerate()
        .filter(|(i, w)| {
            !matches!(w.head, crate::git::WorktreeHead::Bare)
                && w.prunable.is_none()
                && settled(*i, w, scan, &busy, common)
                && fs::metadata(&w.path).is_ok_and(|m| m.is_dir() && m.dev() == volume)
        })
        .map(|(_, w)| w)
        .collect();
    // Same commit first; a stable sort keeps Git's order otherwise.
    usable.sort_by_key(|w| w.head_commit.as_ref() != Some(commit));
    usable.into_iter().take(3).map(|w| w.path.clone()).collect()
}

/// The Git directory a linked worktree's `.git` file points at.
pub(crate) fn git_dir_of(wt: &Path) -> Option<PathBuf> {
    let text = fs::read(wt.join(".git")).ok()?;
    let text = text.strip_suffix(b"\n").unwrap_or(&text);
    let rest = text.strip_prefix(b"gitdir: ")?;
    Some(PathBuf::from(OsStr::from_bytes(rest)))
}

/// Admin directory of a registered worktree: from its `.git` file when the
/// directory is reachable, otherwise by matching `<common>/worktrees/*/gitdir`.
fn admin_dir(wt: &Path, common: &Path) -> Option<PathBuf> {
    if let Some(d) = git_dir_of(wt) {
        return Some(d);
    }
    let want = canon(wt);
    for e in fs::read_dir(common.join("worktrees")).ok()?.flatten() {
        let Ok(text) = fs::read(e.path().join("gitdir")) else {
            continue;
        };
        let text = text.strip_suffix(b"\n").unwrap_or(&text);
        let dotgit = PathBuf::from(OsStr::from_bytes(text));
        if dotgit.parent().is_some_and(|p| canon(p) == want) {
            return Some(e.path());
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Paths and metadata
// ---------------------------------------------------------------------------

pub(crate) fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// The path with symlinks resolved as far as it exists.
pub(crate) fn canon(p: &Path) -> PathBuf {
    if let Ok(c) = p.canonicalize() {
        return c;
    }
    match (p.parent(), p.file_name()) {
        (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => canon(parent).join(name),
        _ => p.to_path_buf(),
    }
}

fn nearest_existing(p: &Path) -> PathBuf {
    let mut cur = p.to_path_buf();
    while !cur.exists() {
        match cur.parent() {
            Some(parent) => cur = parent.to_path_buf(),
            None => break,
        }
    }
    cur
}

/// Whether the volume holding `dir` cannot allocate `bytes` more. Asks the
/// file system to reserve the space for a scratch file in `dir` (no data is
/// written) and removes the file again. `statvfs` free space overstates what
/// APFS will really hand out, so it is not used for this.
fn lacks_room(dir: &Path, bytes: u64) -> bool {
    if bytes == 0 {
        return false;
    }
    let path = dir.join(".room-probe");
    let Ok(file) = OpenOptions::new().write(true).create_new(true).open(&path) else {
        return false;
    };
    let mut store = libc::fstore_t {
        fst_flags: libc::F_ALLOCATEALL,
        fst_posmode: libc::F_PEOFPOSMODE,
        fst_offset: 0,
        fst_length: bytes.min(i64::MAX as u64) as libc::off_t,
        fst_bytesalloc: 0,
    };
    // SAFETY: F_PREALLOCATE reads and writes a `fstore_t`; `store` is one.
    let rc = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_PREALLOCATE, &mut store) };
    let full = rc == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ENOSPC);
    drop(file);
    let _ = fs::remove_file(&path);
    full
}

pub(crate) fn is_enospc(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(libc::ENOSPC | libc::EDQUOT))
}

pub(crate) fn expectation_of(m: &fs::Metadata) -> Expectation {
    Expectation {
        size: m.len(),
        mtime_ns: m.mtime() * 1_000_000_000 + m.mtime_nsec(),
        ctime_ns: m.ctime() * 1_000_000_000 + m.ctime_nsec(),
    }
}

// ---------------------------------------------------------------------------
// Physical extents (used by `inspect` only)
// ---------------------------------------------------------------------------

/// Device byte ranges of a regular file's data, merged and sorted, or `None`
/// when they cannot be trusted (compressed, sparse, unmappable). Reads sizes
/// and offsets only, never contents.
pub(crate) fn extents(path: &Path) -> Option<Vec<Range<u64>>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.st_flags() & libc::UF_COMPRESSED != 0 {
        return None;
    }
    let size = meta.len();
    if size == 0 {
        return Some(Vec::new());
    }
    let mut st = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: valid descriptor and out pointer.
    if unsafe { libc::fstatvfs(file.as_raw_fd(), st.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: statvfs succeeded.
    let bs = unsafe { st.assume_init() }.f_frsize;
    if bs == 0 {
        return None;
    }
    // SAFETY: valid descriptor; lseek has no memory arguments.
    let hole = unsafe { libc::lseek(file.as_raw_fd(), 0, libc::SEEK_HOLE) };
    if hole < 0 || (hole as u64) < size {
        return None;
    }
    let mut ranges = Vec::new();
    let mut pos = 0u64;
    while pos < size {
        let mut l2p = libc::log2phys {
            l2p_flags: 0,
            l2p_contigbytes: (size - pos) as libc::off_t,
            l2p_devoffset: pos as libc::off_t,
        };
        // SAFETY: F_LOG2PHYS_EXT reads and writes a `struct log2phys`; `l2p` is
        // one and outlives the call.
        let rc = unsafe {
            libc::fcntl(
                file.as_raw_fd(),
                libc::F_LOG2PHYS_EXT,
                &mut l2p as *mut libc::log2phys,
            )
        };
        if rc == -1 || l2p.l2p_contigbytes <= 0 || l2p.l2p_devoffset < 0 {
            return None;
        }
        let (len, dev) = (l2p.l2p_contigbytes as u64, l2p.l2p_devoffset as u64);
        if dev % bs != 0 {
            return None;
        }
        let take = len.min(size - pos);
        ranges.push(dev..dev + take.div_ceil(bs) * bs);
        pos += take;
    }
    // Unchanged size means the mapping described the whole file.
    if file.metadata().ok()?.len() != size {
        return None;
    }
    Some(merge(ranges))
}

pub(crate) fn merge(mut ranges: Vec<Range<u64>>) -> Vec<Range<u64>> {
    ranges.retain(|r| r.start < r.end);
    ranges.sort_by_key(|r| (r.start, r.end));
    let mut out: Vec<Range<u64>> = Vec::with_capacity(ranges.len());
    for r in ranges {
        match out.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

pub(crate) fn span_bytes(a: &[Range<u64>]) -> u64 {
    a.iter().map(|r| r.end - r.start).sum()
}

/// Bytes covered by both sorted, merged range lists.
pub(crate) fn overlap_bytes(a: &[Range<u64>], b: &[Range<u64>]) -> u64 {
    let (mut i, mut j, mut total) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        let lo = a[i].start.max(b[j].start);
        let hi = a[i].end.min(b[j].end);
        if lo < hi {
            total += hi - lo;
        }
        if a[i].end < b[j].end {
            i += 1;
        } else {
            j += 1;
        }
    }
    total
}

/// Removes a file when dropped, whatever path leaves the scope.
struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn range_helpers_merge_and_overlap() {
        let a = merge(vec![0..10, 5..20, 30..40]);
        assert_eq!(a, vec![0..20, 30..40]);
        let b = merge(std::iter::once(15..35).collect());
        assert_eq!(overlap_bytes(&a, &b), 5 + 5);
        assert_eq!(span_bytes(&a), 30);
        assert_eq!(overlap_bytes(&a, &[]), 0);
    }
}
