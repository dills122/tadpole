//! Clone backend (backlog item 1.5): `CloneBackend: StorageBackend`.
//!
//! New worktrees share storage with an existing checkout of the same
//! repository by APFS clones. Git still owns registration, refs and the index.
//! This module implements `probe`, `create_view`, `inspect` and `release`.
//! `reshare_candidates` and `estimate_reclaim` are real. `reshare` is retired
//! (2026-12-09, archive tag `archive/reshare-lane-2026-12-09`): the trait method
//! stays because the trait is frozen, and it always answers `Skipped` with
//! `Unsupported` after checking that the view is ours. The trait's `recover` only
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
//!    "volume cannot clone" and a typed "start point moved". A request with no
//!    typed start point that finds `HEAD` moved during registration retries
//!    once by commit id, which cannot move (#736).
//! 2. **Register** with `git worktree add --no-checkout --lock --reason
//!    initializing` under the per-repository lock (an `flock` on
//!    `<common>/tadpole/lock`, so it holds across threads and processes). The
//!    branch name and path are re-checked under the lock: one of several racing
//!    requests wins, the rest get `BranchInUse` or `PathExists`. An operation
//!    record (anchored on the parent volume and target commit) is written first,
//!    so a registered but unfinished worktree is never chosen as a clone source.
//!    Registration also leaves what plain Git's own `reset --hard` leaves
//!    (`ORIG_HEAD`, the first `HEAD` reflog line), by a soft reset.
//!    A registration started by name (a typed start point, or an implicit `HEAD`)
//!    whose HEAD is not the target is taken back (`undo_registration`) and
//!    returns `StartMoved` (delegated for a typed start point, retried once by
//!    commit id otherwise). A mismatch on a by-id registration is a failure.
//!    The new worktree keeps plain Git's guards of a half-made worktree until
//!    `finish` (#629): Git's `locked` file (`--lock --reason initializing`) and
//!    an `index.lock` the operation takes as soon as Git returns, so no
//!    `git commit` there can record a tree with every file deleted.
//!    The lock is dropped after registration; cloning runs in parallel.
//! 3. **Stage.** Verified clones ([`clone_file`]) of the clone set from a
//!    ranked source checkout (same volume, HEAD at the target commit first) go
//!    into private staging next to the worktree. Every file is checked against
//!    its expected blob, so a mutable or edited source only costs sharing.
//! 4. **Publish** the staged trees and files into the worktree by moving them
//!    with `renameatx_np(RENAME_EXCL)`, which fails instead of replacing a name
//!    that already exists. Nothing existing is overwritten.
//! 5. **Fill and refresh.** Git builds the index from the tree (`read-tree`
//!    into a private file, published with an exclusive hard link), writes every
//!    path we did not publish with `checkout-index -z --stdin` (only names that
//!    collide inside this run are re-written with `-f`), and refreshes the index
//!    (`update-index -q --refresh` on a private copy that replaces the index only
//!    on exit 0 or 1, since the operation holds `index.lock`). Tadpole never
//!    writes index contents.
//! 6. **Finish.** The operation's `index.lock` and Git's `locked` go (for a
//!    hidden build `locked` goes just before `git worktree move`, which refuses
//!    a locked worktree). A marker in the worktree's Git admin directory says
//!    the view is managed. Then `finish` is journaled `Done` and the operation
//!    record is removed (staging went after publishing). Success is returned
//!    only now; once the marker is durable, a failure of the journal append or
//!    record removal no longer makes the creation fail, because the tree is
//!    complete and recovery closes what is left from the marker (#509, #511).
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
//! (`NoSpace` when the disk is full). A cancel while the new directory still
//! holds only Git's `.git` file (every file still in private staging) instead
//! takes the worktree back as plain Git does on Ctrl-C: directory, registration,
//! scaffolding and record go, a branch Git made stays, and the result is `Busy`
//! (#629). A kept worktree stays locked `initializing` with its index locked.
//! The view then reports `Coverage::Pending`. Nothing is deleted by the operation itself.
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
//! - `inspect` measures every worktree of the repository in one E24 space
//!   inventory (the same scan as item 4.1), the main checkout included as the
//!   clones' source: files at any path, tracked or untracked, and the kernel's
//!   clone attributes. Blocks that a copy at another path, or outside the
//!   scanned worktrees, shares are shared, not private. A scan that cannot
//!   finish (the root is gone, over the file budget, I/O) is an error, never a
//!   zero report. A non-empty file whose extents cannot be mapped is counted in
//!   the report's `unmeasurable` slot (files, and `st_blocks * 512` as an upper
//!   bound, a hard-linked file once). It is in no other number: not shared, not
//!   private, not reclaimable. Zero-length files are exactly zero bytes and are
//!   not in the slot. Bytes whose sharing no kernel signal could check
//!   (`uncertain_bytes`) are in no number either; the frozen report has no slot
//!   for them, and they are never counted as reclaimable.
//!
//! No file contents are read into logs, errors or the journal.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use crate::clone::eligibility::AddFlags;
use crate::clone::journal::{read_failure_cause, state_dir, TMP_RECORD_PREFIX};
use crate::clone::post_checkout;
use crate::clone::recovery;
use crate::git::{Git, GitError};
use crate::types::{BackendError, OpId, RepoId};

mod admin;
mod create;
mod disk;
#[cfg(test)]
mod extents;
mod git_calls;
mod guard;
mod lock;
mod sources;
#[cfg(test)]
pub(crate) mod tests;
mod view;

pub use crate::clone::journal::FileJournal;
pub use crate::clone::publish::Publication;
pub use crate::types::CreateOutcome;
pub use admin::{existing_marker, git_dir_of, registered_worktree};

pub(in crate::clone) use admin::{admin_dir, MARKER};
pub(in crate::clone) use disk::{canon, exists, is_enospc};
pub(in crate::clone) use git_calls::{anchor_of, nul_list, run_git, RunError, RunOut};
pub(in crate::clone) use guard::{
    holds_guard, refresh_held, release_guard, release_init_lock, HeldRefresh,
};
pub(in crate::clone) use lock::RepoLock;

#[cfg(test)]
use extents::{extents, merge, overlap_bytes, span_bytes};
use git_calls::map_git;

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
/// Running Git children are stopped (SIGTERM, then SIGKILL after a grace).
/// Whatever exists stays, journaled.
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
    /// For worktree-specific configuration, check eligibility and register
    /// from the caller's checkout so Git copies the same persistent settings.
    pub registration_root: Option<PathBuf>,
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
    /// `-B` instead of `-b` for a [`Target::NewBranch`]: registration runs
    /// `git worktree add -B`, so Git creates the branch or resets an existing
    /// one, with its own reflog text. An existing branch that a registered
    /// worktree has checked out is `BranchInUse` before anything is changed
    /// (Git refuses it too); any other refusal of Git's (a branch being rebased
    /// or bisected) stops registration with nothing created. A take-back after
    /// a lost start-point race never deletes a branch that existed before.
    /// Unlike `add_flags.reset_branch`, which only asks for a delegation.
    pub force_branch: bool,
    /// `--no-track` for a [`Target::NewBranch`]: given to Git's registration,
    /// so Git sets up no upstream whatever `branch.autoSetupMerge` says.
    pub no_track: bool,
}

/// The clone backend.
pub struct CloneBackend {
    resolver: Arc<dyn RepoResolver>,
    git: Git,
    publication: Publication,
    #[cfg(test)]
    step_hook: std::sync::Mutex<Option<StepHook>>,
    #[cfg(test)]
    done_hook: std::sync::Mutex<Option<StepHook>>,
    #[cfg(test)]
    point_hook: std::sync::Mutex<Option<StepHook>>,
}

/// Test seams: `step_hook` is called with each step name right after its
/// `Intent` is journaled (and with `registered` inside `register`), `done_hook`
/// right after its `Done` (for `finish`, once the whole step is over and the
/// record is removed). `point_hook` is called at points inside `finish`:
/// `marked` once the marker is durable, `closed` once `finish` is `Done`; and
/// `undo-checked` inside `undo_registration`, after its "only `.git`" check.
#[cfg(test)]
type StepHook = Box<dyn Fn(&str) + Send + Sync>;

impl CloneBackend {
    /// A backend using `/usr/bin/git`. See [`CloneBackend::with_git`].
    pub fn new(resolver: Arc<dyn RepoResolver>) -> Self {
        Self {
            resolver,
            git: Git::new(),
            publication: Publication::default(),
            #[cfg(test)]
            step_hook: std::sync::Mutex::new(None),
            #[cfg(test)]
            done_hook: std::sync::Mutex::new(None),
            #[cfg(test)]
            point_hook: std::sync::Mutex::new(None),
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
        recovery::run(&recovery::Env {
            git: &self.git,
            common: &common,
        })
    }

    /// [`recover_repo`](Self::recover_repo) when a dead process left a creation
    /// unfinished in `repo`, and nothing otherwise. One directory read when
    /// there is nothing to do, so a caller can run it before every creation.
    /// `None` when there was nothing to settle. A `.tmp-<op>` file is a record
    /// that was never renamed into place, not an operation (#512 F11): on its
    /// own it does not make every creation run recovery. An entry that cannot
    /// be read counts as a record.
    pub fn settle_unfinished(
        &self,
        repo: &RepoId,
    ) -> Result<Option<recovery::Recovered>, BackendError> {
        let common = self.resolver.common_dir(repo)?;
        let has_records = fs::read_dir(state_dir(&common).join("ops"))
            .map(|mut d| {
                d.any(|e| {
                    e.map_or(true, |e| {
                        !e.file_name().as_bytes().starts_with(TMP_RECORD_PREFIX)
                    })
                })
            })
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

    #[cfg(test)]
    pub(crate) fn set_point_hook(&self, hook: StepHook) {
        *self.point_hook.lock().unwrap() = Some(hook);
    }

    /// Why `op` stopped, in words, when it recorded a cause. The frozen
    /// `BackendError::NeedsRecovery` carries only the operation id; this is the
    /// side channel for the message the caller shows.
    pub fn failure_cause(&self, repo: &RepoId, op: &OpId) -> Option<String> {
        let common = self.resolver.common_dir(repo).ok()?;
        read_failure_cause(&common, op)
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

    /// Whether [`Self::settle_unfinished`] on this backend can run no hook that
    /// plain Git run in `invoking_dir` with `git_config` would not. Ask the
    /// backend that will settle. Read-only. See
    /// [`crate::clone::post_checkout`].
    pub fn settling_is_safe(
        &self,
        repo: &RepoId,
        invoking_dir: &Path,
        git_config: &[OsString],
    ) -> bool {
        self.resolver.common_dir(repo).is_ok_and(|common| {
            let caller = self.git_with(git_config);
            post_checkout::settling_is_safe(&self.git, &caller, invoking_dir, &common)
        })
    }

    fn git_with(&self, config: &[OsString]) -> Git {
        let mut git = self.git.clone();
        if config.is_empty() {
            return git;
        }
        // Git reads command-line overrides after indexed config. Keep the
        // validated count, keys and values byte-exact, even in a hook.
        if git.has_explicit_config_count() {
            use std::os::unix::ffi::OsStringExt;
            let params = config
                .iter()
                .map(|c| post_checkout::quote_config(c.as_bytes()))
                .collect::<Vec<_>>()
                .join(&b' ');
            return git.env("GIT_CONFIG_PARAMETERS", OsString::from_vec(params));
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
