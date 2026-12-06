//! Clone backend (backlog item 1.5): `CloneBackend: StorageBackend`.
//!
//! New worktrees share storage with an existing checkout of the same
//! repository by APFS clones. Git still owns registration, refs and the index.
//! This module implements `probe`, `create_view`, `inspect` and `release`.
//! `reshare_candidates` and `estimate_reclaim` are real; `reshare` checks its
//! expectation and then declines (`SkipReason::Unsupported`) until item 1.10,
//! and `recover` only reports from the journal until item 1.11.
//!
//! # Creation path
//!
//! [`CloneBackend::create`] follows the design's creation sequence:
//!
//! 1. **Eligibility before any mutation.** Facts come from the Git inspector
//!    and [`decide`] answers. `Delegate` is returned as
//!    [`CreateOutcome::Delegate`] with a typed [`DelegateCause`]; nothing was
//!    created and the caller runs plain Git. So are "no checkout to share with",
//!    "volume cannot clone" and "start point moved".
//! 2. **Register** with `git worktree add --no-checkout` under the
//!    per-repository lock (an `flock` on `<common>/treepool/lock`, so it holds
//!    across threads and processes). The branch name and path are re-checked
//!    under the lock: one of several racing requests wins, the rest get
//!    `BranchInUse` or `PathExists`. An operation record is written first, so a
//!    registered but unfinished worktree is never chosen as a clone source.
//!    The lock is dropped after registration; cloning runs in parallel.
//! 3. **Stage.** Verified clones ([`clone_file`]) of the clone set from a
//!    ranked source checkout (same volume, HEAD at the target commit first) go
//!    into private staging next to the worktree. Every file is checked against
//!    its expected blob, so a mutable or edited source only costs sharing.
//! 4. **Publish** staged files into the worktree with exclusive hard links.
//!    Nothing existing is overwritten.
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
//! (`<common>/treepool/journal.log`), written as it happens. A failure or a
//! [`CancelToken`] after registration stops running Git children, keeps the
//! worktree, staging and operation record, and returns `NeedsRecovery`
//! (`NoSpace` when the disk is full). The view then reports
//! `Coverage::Pending`. Nothing is deleted automatically. Recovery proper is
//! item 1.11; the journal format here is the seam it reads.
//!
//! # Limits
//!
//! - Publishing walks the worktree by path, not by descriptor. The worktree is
//!   unannounced until creation returns, but a hostile local process could race
//!   it. The staging side is descriptor-relative (item 1.2).
//! - `inspect` measures tracked regular files only, against the same path in
//!   the repository's other worktrees. Ignored and untracked files are not
//!   counted. A non-empty file whose extents cannot be mapped counts as private
//!   at its allocated size, an upper bound, because `ViewReport` has no slot for
//!   "unmeasurable". Production space accounting is item 4.1.
//!
//! No file contents are read into logs, errors or the journal.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::ops::Range;
use std::os::fd::AsRawFd;
use std::os::macos::fs::MetadataExt as MacMetadataExt;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::backend::{JournalReader, StorageBackend};
use crate::clone::eligibility::{
    decide, gather_facts, AddFlags, CloneEntry, Decision, DelegateReason, FileMode,
};
use crate::clone::primitive::{clone_file, BlobExpect, CloneError, Dir, Oid};
use crate::clone::probe;
use crate::clone::reshare::{self, IdleCheck, ReshareConfig};
use crate::git::{Git, GitError, Worktree};
use crate::types::{
    BackendError, BackendId, Candidate, Capability, CommitId, Coverage, CreateRequest, Expectation,
    JournalEntry, JournalState, OpId, PendingReason, ReclaimEstimate, RecoveryReport,
    ReleaseReport, RepoId, ReshareOutcome, SkipReason, Support, Target, UnsupportedReason,
    ViewHandle, ViewReport,
};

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
    /// still name the request's commit, or the request is delegated.
    pub start_point: Option<String>,
    /// Interrupt switch. See [`CancelToken`].
    pub cancel: Option<CancelToken>,
}

/// Why a request must be run by plain Git. Nothing was created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DelegateCause {
    /// The eligibility engine said so.
    Eligibility(DelegateReason),
    /// Facts about the repository could not be read.
    FactsUnavailable,
    /// The destination volume is not APFS or cannot clone.
    CloneUnsupported(UnsupportedReason),
    /// The destination volume could not be classified.
    VolumeUnknown,
    /// No other checkout of this repository on the destination volume.
    NoSource,
    /// The typed start point no longer names the request's commit.
    StartPointMoved,
}

impl std::fmt::Display for DelegateCause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Eligibility(r) => write!(f, "{r}"),
            Self::FactsUnavailable => f.write_str("repository facts unavailable"),
            Self::CloneUnsupported(r) => write!(f, "volume cannot clone: {r:?}"),
            Self::VolumeUnknown => f.write_str("volume could not be classified"),
            Self::NoSource => f.write_str("no checkout of the repository to share with"),
            Self::StartPointMoved => f.write_str("start point moved since it was resolved"),
        }
    }
}

/// Result of [`CloneBackend::create`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreateOutcome {
    /// The worktree exists, is registered with Git and is ready.
    Created(ViewHandle),
    /// Nothing was changed. The caller runs plain Git with the original
    /// arguments.
    Delegate(DelegateCause),
}

/// The append-only, file-backed journal of one repository
/// (`<common>/treepool/journal.log`): one `op_id TAB step TAB state` line per
/// entry. Ids, step names and states only.
#[derive(Debug, Clone)]
pub struct FileJournal {
    path: PathBuf,
}

impl FileJournal {
    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends one entry and makes it durable (`fsync`) before returning, so an
    /// `Intent` is on disk before the step it announces runs. A previous torn
    /// tail (a crash or a full disk left an unterminated line) is closed with a
    /// newline first, so the new entry never glues onto it.
    pub(crate) fn append(
        &self,
        op: &OpId,
        step: &str,
        state: JournalState,
    ) -> Result<(), BackendError> {
        let word = match state {
            JournalState::Intent => "intent",
            JournalState::Done => "done",
            JournalState::Undone => "undone",
        };
        let io = |what: &'static str| {
            move |e: io::Error| BackendError::Journal(format!("{what}: {}", e.kind()))
        };
        let mut f = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&self.path)
            .map_err(io("open"))?;
        // Appenders take turns (and so can repair a torn tail without cutting
        // off each other's entries).
        loop {
            // SAFETY: valid descriptor owned by `f`.
            if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } == 0 {
                break;
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(io("lock")(e));
            }
        }
        let len = f.metadata().map_err(io("stat"))?.len();
        if len > 0 {
            let mut last = [0u8; 1];
            // `read_at` leaves the append offset alone.
            let got = std::os::unix::fs::FileExt::read_at(&f, &mut last, len - 1)
                .map_err(io("read tail"))?;
            if got == 1 && last[0] != b'\n' {
                // A crash or a full disk cut the last line. It was never
                // acknowledged: drop it so the new entry starts a clean line.
                let mut all = Vec::new();
                f.read_to_end(&mut all).map_err(io("read"))?;
                let keep = all.iter().rposition(|b| *b == b'\n').map_or(0, |p| p + 1);
                f.set_len(keep as u64).map_err(io("repair tail"))?;
            }
        }
        let line = format!("{op}\t{step}\t{word}\n");
        // One write call: an entry is whole or absent.
        f.write_all(line.as_bytes()).map_err(io("append"))?;
        f.sync_all().map_err(io("sync"))
    }
}

impl JournalReader for FileJournal {
    fn entries(&self) -> Result<Vec<JournalEntry>, BackendError> {
        let text = match fs::read(&self.path) {
            Ok(t) => t,
            // No file yet means nothing was ever journaled.
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(BackendError::Journal(format!("read: {}", e.kind()))),
        };
        let text = String::from_utf8_lossy(&text);
        let mut lines: Vec<&str> = text.split('\n').collect();
        // The text after the last newline is a torn tail (or empty): a crash or
        // a full disk cut the line. It was never acknowledged, so it is dropped.
        lines.pop();
        lines
            .into_iter()
            .enumerate()
            .map(|(n, line)| {
                let bad = || BackendError::Journal(format!("malformed journal line {}", n + 1));
                let mut it = line.split('\t');
                let (Some(op), Some(step), Some(state), None) =
                    (it.next(), it.next(), it.next(), it.next())
                else {
                    return Err(bad());
                };
                let state = match state {
                    "intent" => JournalState::Intent,
                    "done" => JournalState::Done,
                    "undone" => JournalState::Undone,
                    _ => return Err(bad()),
                };
                if op.is_empty() || step.is_empty() {
                    return Err(bad());
                }
                Ok(JournalEntry {
                    op_id: OpId::new(op),
                    step: step.to_owned(),
                    state,
                })
            })
            .collect()
    }
}

/// The clone backend.
pub struct CloneBackend {
    resolver: Arc<dyn RepoResolver>,
    git: Git,
    reshare_cfg: ReshareConfig,
    idle: IdleCheck,
    #[cfg(test)]
    reshare_hook: std::sync::Mutex<Option<ReshareHook>>,
    #[cfg(test)]
    scan_override: std::sync::Mutex<Option<ScanOverride>>,
    #[cfg(test)]
    step_hook: std::sync::Mutex<Option<StepHook>>,
}

/// Test seam: called with each step name right after its `Intent` is journaled.
#[cfg(test)]
type StepHook = Box<dyn Fn(&str) + Send + Sync>;

#[cfg(test)]
type ScanOverride =
    Box<dyn Fn(&HashSet<reshare::FileId>, bool) -> reshare::HolderScan + Send + Sync>;

#[cfg(test)]
type ReshareHook = Box<dyn Fn(reshare::Phase, &Path) + Send + Sync>;

static OP_COUNTER: AtomicU64 = AtomicU64::new(0);

impl CloneBackend {
    /// A backend using `/usr/bin/git`. See [`CloneBackend::with_git`].
    pub fn new(resolver: Arc<dyn RepoResolver>) -> Self {
        Self {
            resolver,
            git: Git::new(),
            reshare_cfg: ReshareConfig::default(),
            idle: reshare::strict_idle(),
            #[cfg(test)]
            reshare_hook: std::sync::Mutex::new(None),
            #[cfg(test)]
            scan_override: std::sync::Mutex::new(None),
            #[cfg(test)]
            step_hook: std::sync::Mutex::new(None),
        }
    }

    /// Pins another Git (and environment policy) for every command.
    #[must_use]
    pub fn with_git(mut self, git: Git) -> Self {
        self.git = git;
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

    #[cfg(test)]
    pub(crate) fn set_step_hook(&self, hook: StepHook) {
        *self.step_hook.lock().unwrap() = Some(hook);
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
            return Ok(delegate(DelegateCause::NoSource));
        }

        // 1. Eligibility, read-only and outside the lock.
        let facts = match gather_facts(&git, &anchor, commit, opts.add_flags) {
            Ok(f) => f,
            Err(_) => return Ok(delegate(DelegateCause::FactsUnavailable)),
        };
        let clone_set = match decide(req, &facts) {
            Decision::Eligible { clone_set } => clone_set,
            Decision::Delegate { reason } => {
                return Ok(delegate(DelegateCause::Eligibility(reason)))
            }
        };
        if let Some(sp) = &opts.start_point {
            match git.rev_parse(&anchor, sp) {
                Ok(Some(c)) if c == *commit => {}
                Ok(_) => return Ok(delegate(DelegateCause::StartPointMoved)),
                Err(e) => return Err(map_git("resolve start point", &e)),
            }
        }
        let dst_anchor = nearest_existing(&req.worktree_path);
        let cap = probe::probe(&dst_anchor)?;
        match cap.support {
            Support::Supported => {}
            Support::Unsupported(r) => return Ok(delegate(DelegateCause::CloneUnsupported(r))),
            Support::Unknown => return Ok(delegate(DelegateCause::VolumeUnknown)),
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
        let busy = in_progress_paths(&common);
        let sources = rank_sources(&listed, commit, &busy, cap.volume.0);
        if sources.is_empty() {
            return Ok(delegate(DelegateCause::NoSource));
        }

        let op = new_op_id();
        let journal = FileJournal::at(state_dir(&common).join("journal.log"));
        let staging = req
            .worktree_path
            .parent()
            .unwrap_or(&dst_anchor)
            .join(format!(".treepool-stage-{op}"));
        write_op_record(&common, &op, &req.worktree_path, &staging, "create", &[])?;
        let cx = Cx {
            backend: self,
            git: &git,
            op: op.clone(),
            journal,
            common: common.clone(),
            cancel: opts.cancel.clone(),
        };
        cx.intent("register")?;
        let start = opts.start_point.as_deref().unwrap_or(commit.as_str());
        let reg = cx.register(&anchor, &req.worktree_path, branch, start, commit);
        if let Err(fail) = reg {
            return Err(cx.fail_registration(&anchor, &req.worktree_path, branch, fail));
        }
        cx.done("register")?;
        drop(lock);

        // 3 to 6. Everything below runs without the repository lock.
        match cx.populate(&req.worktree_path, &staging, &clone_set, &sources) {
            Ok(()) => Ok(CreateOutcome::Created(ViewHandle {
                backend: self.id(),
                repo: req.repo.clone(),
                path: req.worktree_path.clone(),
            })),
            Err(Fail::NoSpace) => Err(BackendError::NoSpace),
            Err(Fail::Cancelled | Fail::Other(_)) => Err(BackendError::NeedsRecovery { op_id: op }),
        }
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
                .check_attr_cached(&view.path, &reshare::CHECKOUT_ATTRS, &paths)
                .map_err(|e| map_git("read attributes", &e))?;
            let transformed = reshare::transformed_paths(&attrs);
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
        let busy = in_progress_paths(&l.common);
        let volume = fs::metadata(&view.path).map(|m| m.dev()).ok();
        let others: Vec<&Worktree> = l
            .all
            .iter()
            .filter(|w| {
                !matches!(w.head, crate::git::WorktreeHead::Bare)
                    && w.prunable.is_none()
                    && canon(&w.path) != me
                    && !busy.contains(&canon(&w.path))
                    && w.path.is_dir()
            })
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
                // No room even for bookkeeping: nothing was touched.
                Err(BackendError::Io {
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
        if in_progress_paths(&common).contains(&want) {
            return Ok(Located {
                common,
                admin,
                state: LocatedState::Pending,
                all,
            });
        }
        if !admin.join(MARKER).is_file() {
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

    fn measure(&self, view: &ViewHandle, l: &Located) -> Result<(u64, u64), BackendError> {
        let files = tracked_files(&self.git, &view.path)?;
        let me = canon(&view.path);
        let siblings: Vec<&Worktree> = l
            .all
            .iter()
            .filter(|w| canon(&w.path) != me && w.path.is_dir() && w.prunable.is_none())
            .collect();
        let (mut shared, mut private) = (0u64, 0u64);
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
                // Unmeasurable: allocated size is an upper bound, counted private.
                None => private += meta.st_blocks() * 512,
            }
        }
        Ok((shared, private))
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

fn delegate(cause: DelegateCause) -> CreateOutcome {
    CreateOutcome::Delegate(cause)
}

impl StorageBackend for CloneBackend {
    fn id(&self) -> BackendId {
        BackendId::new("clone")
    }

    fn probe(&self, volume: &Path) -> Result<Capability, BackendError> {
        probe::probe(volume)
    }

    /// Creates a worktree with default options. A request that must go to
    /// plain Git is `InvalidRequest("delegate: ...")` here, because the frozen
    /// trait has no typed delegation; callers that can act on it use
    /// [`CloneBackend::create`].
    fn create_view(&self, req: &CreateRequest) -> Result<ViewHandle, BackendError> {
        match self.create(req, &CreateOptions::default())? {
            CreateOutcome::Created(v) => Ok(v),
            CreateOutcome::Delegate(DelegateCause::CloneUnsupported(r)) => {
                Err(BackendError::Unsupported(r))
            }
            CreateOutcome::Delegate(c) => Err(BackendError::InvalidRequest(format!(
                "delegate to plain git: {c}"
            ))),
        }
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
            }),
            // A missing path is never deletion: report it as unknown.
            LocatedState::Missing => Ok(ViewReport {
                coverage: Coverage::Unknown,
                shared_bytes: 0,
                private_bytes: 0,
            }),
            LocatedState::Managed => {
                let (shared_bytes, private_bytes) = self.measure(view, &l)?;
                Ok(ViewReport {
                    coverage: Coverage::Managed,
                    shared_bytes,
                    private_bytes,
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
        let (_, private) = self.measure(view, &l)?;
        Ok(ReclaimEstimate {
            reclaimable_bytes: private,
        })
    }

    /// Clones are ordinary files, so nothing moves: the marker goes away and
    /// Git's state is verified. The worktree stays registered.
    fn release(&self, view: &ViewHandle) -> Result<ReleaseReport, BackendError> {
        let l = self.locate_ready(view)?;
        let op = new_op_id();
        let journal = FileJournal::at(state_dir(&l.common).join("journal.log"));
        journal.append(&op, "release", JournalState::Intent)?;
        fs::remove_file(l.admin.join(MARKER)).map_err(|e| BackendError::Io {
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
    /// Rolling back is item 1.11.
    fn recover(&self, journal: &dyn JournalReader) -> Result<RecoveryReport, BackendError> {
        let entries = journal.entries()?;
        let mut order: Vec<&OpId> = Vec::new();
        let mut steps: HashMap<&OpId, HashMap<&str, JournalState>> = HashMap::new();
        for e in &entries {
            if !steps.contains_key(&e.op_id) {
                order.push(&e.op_id);
            }
            steps
                .entry(&e.op_id)
                .or_default()
                .insert(e.step.as_str(), e.state);
        }
        let mut report = RecoveryReport::default();
        for op in order {
            let latest: Vec<JournalState> = steps[op].values().copied().collect();
            let has = |s| latest.contains(&s);
            if has(JournalState::Intent) || (has(JournalState::Done) && has(JournalState::Undone)) {
                report.needs_attention.push(op.clone());
            } else if has(JournalState::Done) {
                report.completed.push(op.clone());
            } else {
                report.rolled_back.push(op.clone());
            }
        }
        Ok(report)
    }
}

// ---------------------------------------------------------------------------
// Operation context and steps
// ---------------------------------------------------------------------------

const MARKER: &str = "treepool-managed";

/// Why a step after registration stopped.
#[derive(Debug)]
enum Fail {
    Cancelled,
    NoSpace,
    Other(String),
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
}

impl Cx<'_> {
    fn intent(&self, step: &str) -> Result<(), BackendError> {
        self.journal.append(&self.op, step, JournalState::Intent)
    }

    fn done(&self, step: &str) -> Result<(), BackendError> {
        self.journal.append(&self.op, step, JournalState::Done)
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
        #[cfg(test)]
        if let Some(h) = self.backend.step_hook.lock().unwrap().as_ref() {
            h(name);
        }
        self.check()?;
        let out = body()?;
        self.done(name)?;
        Ok(out)
    }

    /// Runs Git; a kill on cancel, `NoSpace` on a full disk.
    fn git(&self, cwd: &Path, args: &[&OsStr], stdin: Option<&[u8]>) -> Result<Vec<u8>, Fail> {
        match run_git(self.git, cwd, args, stdin, self.cancel.as_deref()) {
            Ok(out) if out.code == Some(0) => Ok(out.stdout),
            Ok(out) if out.stderr.contains("No space left on device") => Err(Fail::NoSpace),
            Ok(out) => Err(Fail::Other(format!(
                "git {} exited {:?}: {}",
                args.first()
                    .map(|a| a.to_string_lossy())
                    .unwrap_or_default(),
                out.code,
                out.stderr.lines().next().unwrap_or_default()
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
        start: &str,
        commit: &CommitId,
    ) -> Result<(), Fail> {
        self.check()?;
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
        args.push(OsStr::new(start));
        self.git(anchor, &args, None)?;
        // Re-read the registered HEAD and verify the intended target.
        match self.git_head(wt) {
            Some(h) if h == *commit => Ok(()),
            _ => Err(Fail::Other("registered HEAD is not the target".into())),
        }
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
            let _ = self
                .journal
                .append(&self.op, "register", JournalState::Undone);
            let _ = fs::remove_file(op_record(&self.common, &self.op));
            return match fail {
                Fail::NoSpace => BackendError::NoSpace,
                Fail::Cancelled => BackendError::Busy,
                Fail::Other(m) => registration_error(m, branch),
            };
        }
        match fail {
            Fail::NoSpace => BackendError::NoSpace,
            Fail::Cancelled | Fail::Other(_) => BackendError::NeedsRecovery {
                op_id: self.op.clone(),
            },
        }
    }

    fn populate(
        &self,
        wt: &Path,
        staging: &Path,
        clone_set: &[CloneEntry],
        sources: &[PathBuf],
    ) -> Result<(), Fail> {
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
                Ok(o) => Err(Fail::Other(format!("update-index exited {:?}", o.code))),
                Err(RunError::Cancelled) => Err(Fail::Cancelled),
                Err(RunError::Io(k)) => Err(Fail::Other(format!("git io error: {k}"))),
            }
        })?;
        self.step("finish", || self.finish(wt))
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
        let srcs: Vec<Dir> = sources.iter().filter_map(|s| Dir::open(s).ok()).collect();
        let mut staged: Vec<PathBuf> = Vec::new();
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
            for src in &srcs {
                match clone_file(src, &entry.path, &dst, &expect) {
                    Ok(_) => {
                        staged.push(entry.path.clone());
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
        if bail {
            staged.clear();
        }
        staged.retain(|p| !p.ancestors().any(|a| withheld.contains(a)));
        let sizes = clone_set
            .iter()
            .filter_map(|e| sizes.get(&e.blob).map(|n| (e.path.clone(), *n)))
            .collect();
        Ok(Staged {
            files: staged,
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

    /// Hard-links staged files into the worktree, exclusively: an existing
    /// name is never overwritten.
    fn publish(
        &self,
        wt: &Path,
        staging: &Path,
        staged: &Staged,
    ) -> Result<HashSet<PathBuf>, Fail> {
        let mut published = HashSet::new();
        for (i, rel) in staged.files.iter().enumerate() {
            if i % 64 == 0 {
                self.check()?;
            }
            let dst = wt.join(rel);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent).map_err(|e| {
                    if is_enospc(&e) {
                        Fail::NoSpace
                    } else {
                        Fail::Other(format!("publish dir: {}", e.kind()))
                    }
                })?;
            }
            match fs::hard_link(staging.join(rel), &dst) {
                Ok(()) => {
                    published.insert(rel.clone());
                }
                // Left for Git to write.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) if is_enospc(&e) => return Err(Fail::NoSpace),
                Err(e) => return Err(Fail::Other(format!("publish: {}", e.kind()))),
            }
        }
        // The staged names have done their job. Drop them now: unlinking a hard
        // link changes the ctime of the published file, so doing it after the
        // index refresh would leave every published entry stale. Staging is
        // ours alone: private and created by this operation.
        match fs::remove_dir_all(staging) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(Fail::Other(format!("staging cleanup: {}", e.kind()))),
        }
        Ok(published)
    }

    /// Git builds the index, then writes every path we did not publish.
    fn fill(
        &self,
        wt: &Path,
        staging: &Path,
        published: &HashSet<PathBuf>,
        sizes: &HashMap<PathBuf, u64>,
    ) -> Result<(), Fail> {
        self.git(wt, &[OsStr::new("read-tree"), OsStr::new("HEAD")], None)?;
        let listing = self.git(wt, &[OsStr::new("ls-files"), OsStr::new("-z")], None)?;
        let mut remaining: Vec<u8> = Vec::new();
        let mut any = false;
        let mut needed = 0u64;
        for path in listing.split(|b| *b == 0).filter(|p| !p.is_empty()) {
            let rel = Path::new(OsStr::from_bytes(path));
            if !published.contains(rel) {
                remaining.extend_from_slice(path);
                remaining.push(0);
                needed += sizes.get(rel).copied().unwrap_or(0);
                any = true;
            }
        }
        if any {
            let wrote = self.git(
                wt,
                &[
                    OsStr::new("checkout-index"),
                    OsStr::new("-f"),
                    OsStr::new("-z"),
                    OsStr::new("--stdin"),
                ],
                Some(&remaining),
            );
            // Git reports a failed write without the system error and removes
            // the partial file. If the volume cannot hold what was needed, that
            // is a full disk.
            return match wrote {
                Err(Fail::Other(_)) if lacks_room(staging.parent().unwrap_or(wt), needed) => {
                    Err(Fail::NoSpace)
                }
                Err(e) => Err(e),
                Ok(_) => Ok(()),
            };
        }
        Ok(())
    }

    fn finish(&self, wt: &Path) -> Result<(), Fail> {
        let admin = git_dir_of(wt).ok_or_else(|| Fail::Other("worktree .git unreadable".into()))?;
        fs::write(
            admin.join(MARKER),
            format!("backend=clone\nop={}\n", self.op),
        )
        .map_err(|e| {
            if is_enospc(&e) {
                Fail::NoSpace
            } else {
                Fail::Other(format!("marker: {}", e.kind()))
            }
        })?;
        // Staging was removed after publish (see `publish`).
        fs::remove_file(op_record(&self.common, &self.op))
            .map_err(|e| Fail::Other(format!("operation record: {}", e.kind())))?;
        Ok(())
    }
}

struct Staged {
    files: Vec<PathBuf>,
    /// Blob size of every file in the clone set, by path.
    sizes: HashMap<PathBuf, u64>,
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

/// `<common>/treepool`, invisible to Git.
fn state_dir(common: &Path) -> PathBuf {
    common.join("treepool")
}

struct RepoLock {
    _file: File,
}

impl RepoLock {
    /// Blocks until this process holds the repository's exclusive `flock`.
    /// Released when dropped, including when the process dies.
    fn acquire(common: &Path) -> Result<Self, BackendError> {
        let dir = state_dir(common);
        let io = |context: &str| {
            let context = context.to_owned();
            move |e: io::Error| BackendError::Io {
                kind: e.kind(),
                context,
            }
        };
        fs::create_dir_all(dir.join("ops")).map_err(io("create state directory"))?;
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

fn new_op_id() -> OpId {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    OpId::new(format!(
        "{:x}-{:x}-{:x}",
        std::process::id(),
        nanos,
        OP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

fn op_record(common: &Path, op: &OpId) -> PathBuf {
    state_dir(common).join("ops").join(op.as_str())
}

/// `worktree NUL <path> NUL staging NUL <path> NUL kind NUL create|reshare NUL`,
/// then any `file NUL <relative path> NUL` pairs a re-share batch adds. Written
/// to a temporary name, synced and renamed into place, so a reader sees the old
/// record or the new one and never half of one.
fn write_op_record(
    common: &Path,
    op: &OpId,
    wt: &Path,
    staging: &Path,
    kind: &str,
    files: &[&Path],
) -> Result<(), BackendError> {
    let mut bytes = Vec::new();
    let mut put = |k: &str, v: &[u8]| {
        bytes.extend_from_slice(k.as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(v);
        bytes.push(0);
    };
    put("worktree", wt.as_os_str().as_bytes());
    put("staging", staging.as_os_str().as_bytes());
    put("kind", kind.as_bytes());
    for f in files {
        put("file", f.as_os_str().as_bytes());
    }
    let io = |e: io::Error| BackendError::Io {
        kind: e.kind(),
        context: "write operation record".into(),
    };
    let dir = state_dir(common).join("ops");
    let tmp = dir.join(format!(".tmp-{op}"));
    let written = File::create(&tmp).and_then(|mut f| {
        f.write_all(&bytes)?;
        f.sync_all()
    });
    let result = written.and_then(|()| fs::rename(&tmp, op_record(common, op)));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(io)
}

fn parse_op_record(bytes: &[u8]) -> Option<(PathBuf, PathBuf)> {
    let mut fields = bytes.split(|b| *b == 0);
    let (mut wt, mut staging) = (None, None);
    while let (Some(k), Some(v)) = (fields.next(), fields.next()) {
        let p = PathBuf::from(OsString::from_vec(v.to_vec()));
        match k {
            b"worktree" => wt = Some(p),
            b"staging" => staging = Some(p),
            _ => {}
        }
    }
    Some((wt?, staging?))
}

/// Canonical worktree paths of operations that have not finished.
fn in_progress_paths(common: &Path) -> HashSet<PathBuf> {
    let Ok(rd) = fs::read_dir(state_dir(common).join("ops")) else {
        return HashSet::new();
    };
    rd.filter_map(|e| e.ok())
        .filter(|e| !e.file_name().to_string_lossy().starts_with(".tmp-"))
        .filter_map(|e| fs::read(e.path()).ok())
        .filter_map(|b| parse_op_record(&b))
        .map(|(wt, _)| canon(&wt))
        .collect()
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

enum RunError {
    Cancelled,
    Io(io::ErrorKind),
}

struct RunOut {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: String,
}

/// Runs the pinned Git with its environment policy, feeding `stdin`, and kills
/// the child if `cancel` is set while it runs.
fn run_git(
    git: &Git,
    cwd: &Path,
    args: &[&OsStr],
    stdin: Option<&[u8]>,
    cancel: Option<&AtomicBool>,
) -> Result<RunOut, RunError> {
    let mut child = Command::new(git.program_path())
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
        let status = loop {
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
fn anchor_of(git: &Git, common: &Path) -> Result<(Vec<Worktree>, PathBuf), BackendError> {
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

fn rank_sources(
    listed: &[Worktree],
    commit: &CommitId,
    busy: &HashSet<PathBuf>,
    volume: u64,
) -> Vec<PathBuf> {
    let mut usable: Vec<&Worktree> = listed
        .iter()
        .filter(|w| {
            !matches!(w.head, crate::git::WorktreeHead::Bare)
                && w.prunable.is_none()
                && !busy.contains(&canon(&w.path))
                && fs::metadata(&w.path).is_ok_and(|m| m.is_dir() && m.dev() == volume)
        })
        .collect();
    // Same commit first; a stable sort keeps Git's order otherwise.
    usable.sort_by_key(|w| w.head_commit.as_ref() != Some(commit));
    usable.into_iter().take(3).map(|w| w.path.clone()).collect()
}

/// The Git directory a linked worktree's `.git` file points at.
fn git_dir_of(wt: &Path) -> Option<PathBuf> {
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

fn exists(p: &Path) -> bool {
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

fn is_enospc(e: &io::Error) -> bool {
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
