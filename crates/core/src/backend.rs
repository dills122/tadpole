//! The `StorageBackend` contract, an in-memory `MockBackend`, and the
//! `backend_contract` suite every backend must pass.
//!
//! **Frozen at Gate 0** (backlog item 0.2). After the freeze, any change here is a
//! change request to the owner of item 0.2, not an edit. The clone backend
//! (item 1.5) and the VFS backend (item V.5) both implement this trait and both
//! run `backend_contract::run_all`. Real backends must pass
//! `ContractOptions::real_backend()` (the default); see `ContractOptions`.
//!
//! Rules for every implementation:
//!
//! - **Never delete or prune on uncertainty.** An offline volume or unreadable path
//!   yields `Support::Unknown`, `BackendError::VolumeOffline` or `Coverage::Unknown`.
//! - **No half-built view is visible.** A failed `create_view` leaves either nothing
//!   or journaled state that `recover` settles; it reports `NeedsRecovery`.
//! - **Every skip has a typed reason** (`SkipReason`). No free-text skips.
//! - **No file contents in errors or logs.**
//! - Methods take `&self` and may be called from several threads; a backend
//!   serializes what it must (for example a per-repository lock).

use crate::types::Coverage;
use crate::types::{
    BackendError, BackendId, Candidate, Capability, CreateOutcome, CreateRequest, DelegateReason,
    Expectation, JournalEntry, JournalState, OpId, ReclaimEstimate, RecoveryReport, ReleaseReport,
    ReshareOutcome, SkipReason, Support, Target, Unmeasurable, ViewHandle, ViewReport, VolumeId,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Read access to the operation journal. Item 1.11 provides a file-backed
/// implementation and item 2.1 a SQLite one, without changing this trait.
pub trait JournalReader {
    /// All entries, oldest first. A read failure is an error, never an empty list.
    fn entries(&self) -> Result<Vec<JournalEntry>, BackendError>;
}

/// One way to share storage between worktrees of a repository.
pub trait StorageBackend: Send + Sync {
    /// Stable identifier of this backend. Same value on every call.
    fn id(&self) -> BackendId;

    /// Whether this backend works on `volume`. Read-only: creates nothing that
    /// outlives the call. An unreadable path is `Support::Unknown`, not a deletion cue.
    fn probe(&self, volume: &Path) -> Result<Capability, BackendError>;

    /// Create one worktree at `req.worktree_path`, or say that plain Git must.
    /// `Delegate` is returned before any change is made and leaves nothing to
    /// recover. Fails with `PathExists` if the
    /// path exists and with `BranchInUse` if the new branch name is taken; exactly
    /// one of several concurrent requests for the same name wins. On failure after
    /// work began, returns `NeedsRecovery` (or `NoSpace`) with state journaled.
    fn create_view(&self, req: &CreateRequest) -> Result<CreateOutcome, BackendError>;

    /// Coverage and byte counts for a view, shared data counted once.
    /// `ViewNotFound` if the backend does not manage `view`.
    fn inspect(&self, view: &ViewHandle) -> Result<ViewReport, BackendError>;

    /// Files of `view` that could be shared. Read-only. May be empty.
    fn reshare_candidates(&self, view: &ViewHandle) -> Result<Vec<Candidate>, BackendError>;

    /// Try to share one candidate. Re-reads the file and refuses (`Skipped`
    /// with `ChangedSinceObserved`) unless it still equals `exp`. Must never
    /// lose a write: on any doubt the original stays in place.
    fn reshare(&self, c: &Candidate, exp: &Expectation) -> Result<ReshareOutcome, BackendError>;

    /// Estimate of what removing this view would give back. Read-only.
    fn estimate_reclaim(&self, view: &ViewHandle) -> Result<ReclaimEstimate, BackendError>;

    /// Return the view to ordinary, independent files and stop managing it. The
    /// worktree stays usable with plain Git. Afterwards `inspect` either fails
    /// with `ViewNotFound` or reports a coverage other than `Managed`.
    fn release(&self, view: &ViewHandle) -> Result<ReleaseReport, BackendError>;

    /// Settle operations left in `journal`, judging each step by its latest entry
    /// (the journal is append-only, so `Intent` then `Done` means the step finished).
    /// Idempotent: running it again changes nothing. A journal read failure is
    /// returned as an error, never swallowed.
    fn recover(&self, journal: &dyn JournalReader) -> Result<RecoveryReport, BackendError>;
}

// ---------------------------------------------------------------------------
// MockBackend
// ---------------------------------------------------------------------------

/// In-memory backend. Touches no files. Models just enough (views, branch names,
/// a fixed set of candidate files, shared and private bytes) for the contract and
/// for conformance runners to exercise the trait. It is not a model of Git.
#[derive(Debug)]
pub struct MockBackend {
    candidate_sizes: Vec<u64>,
    /// When set, `create_view` hands every request to plain Git for this reason.
    delegate: Option<DelegateReason>,
    state: Mutex<MockState>,
}

#[derive(Debug, Default)]
struct MockState {
    views: HashMap<PathBuf, MockView>,
    branches: HashSet<(String, String)>,
}

#[derive(Debug)]
struct MockView {
    handle: ViewHandle,
    candidates: Vec<MockFile>,
    shared: HashSet<PathBuf>,
    shared_bytes: u64,
    private_bytes: u64,
}

#[derive(Debug)]
struct MockFile {
    rel_path: PathBuf,
    observed: Expectation,
}

impl MockBackend {
    /// Two candidate files of 4096 and 8192 bytes per view.
    pub fn new() -> Self {
        Self::with_candidate_sizes(&[4096, 8192])
    }

    /// Each created view gets one candidate file per entry, of that size.
    pub fn with_candidate_sizes(sizes: &[u64]) -> Self {
        Self {
            candidate_sizes: sizes.to_vec(),
            delegate: None,
            state: Mutex::new(MockState::default()),
        }
    }

    /// A backend that delegates every `create_view` to plain Git for `reason`
    /// and creates nothing. Exercises the `Delegate` side of the contract.
    pub fn delegating(reason: DelegateReason) -> Self {
        Self {
            delegate: Some(reason),
            ..Self::new()
        }
    }

    fn lock(&self) -> MutexGuard<'_, MockState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Default for MockBackend {
    fn default() -> Self {
        Self::new()
    }
}

fn not_found(view: &ViewHandle) -> BackendError {
    BackendError::ViewNotFound {
        path: view.path.clone(),
    }
}

impl StorageBackend for MockBackend {
    fn id(&self) -> BackendId {
        BackendId::new("mock")
    }

    fn probe(&self, _volume: &Path) -> Result<Capability, BackendError> {
        Ok(Capability {
            volume: VolumeId(0),
            support: Support::Supported,
        })
    }

    fn create_view(&self, req: &CreateRequest) -> Result<CreateOutcome, BackendError> {
        let mut state = self.lock();
        if let Some(reason) = self.delegate {
            return Ok(CreateOutcome::Delegate(reason));
        }
        if let Target::NewBranch { name, .. } = &req.target {
            if name.is_empty() {
                return Err(BackendError::InvalidRequest("empty branch name".into()));
            }
        }
        if state.views.contains_key(&req.worktree_path) {
            return Err(BackendError::PathExists {
                path: req.worktree_path.clone(),
            });
        }
        if let Target::NewBranch { name, .. } = &req.target {
            let key = (req.repo.as_str().to_owned(), name.clone());
            if !state.branches.insert(key) {
                return Err(BackendError::BranchInUse { name: name.clone() });
            }
        }
        let handle = ViewHandle {
            backend: self.id(),
            repo: req.repo.clone(),
            path: req.worktree_path.clone(),
        };
        let candidates = self
            .candidate_sizes
            .iter()
            .zip(1_i64..)
            .map(|(size, n)| MockFile {
                rel_path: PathBuf::from(format!("file-{n}.bin")),
                observed: Expectation {
                    size: *size,
                    mtime_ns: n,
                    ctime_ns: n,
                },
            })
            .collect();
        state.views.insert(
            req.worktree_path.clone(),
            MockView {
                handle: handle.clone(),
                candidates,
                shared: HashSet::new(),
                shared_bytes: 0,
                private_bytes: self.candidate_sizes.iter().sum(),
            },
        );
        Ok(CreateOutcome::Created(handle))
    }

    fn inspect(&self, view: &ViewHandle) -> Result<ViewReport, BackendError> {
        let state = self.lock();
        let v = state.views.get(&view.path).ok_or_else(|| not_found(view))?;
        Ok(ViewReport {
            coverage: Coverage::Managed,
            shared_bytes: v.shared_bytes,
            private_bytes: v.private_bytes,
            unmeasurable: Unmeasurable::default(),
        })
    }

    fn reshare_candidates(&self, view: &ViewHandle) -> Result<Vec<Candidate>, BackendError> {
        let state = self.lock();
        let v = state.views.get(&view.path).ok_or_else(|| not_found(view))?;
        Ok(v.candidates
            .iter()
            .map(|f| Candidate {
                view: v.handle.clone(),
                rel_path: f.rel_path.clone(),
                observed: f.observed,
            })
            .collect())
    }

    fn reshare(&self, c: &Candidate, exp: &Expectation) -> Result<ReshareOutcome, BackendError> {
        let mut state = self.lock();
        let v = state
            .views
            .get_mut(&c.view.path)
            .ok_or_else(|| not_found(&c.view))?;
        let skip = |reason| Ok(ReshareOutcome::Skipped { reason });
        if v.shared.contains(&c.rel_path) {
            return skip(SkipReason::AlreadyShared);
        }
        let Some(pos) = v.candidates.iter().position(|f| f.rel_path == c.rel_path) else {
            return skip(SkipReason::NotACandidate);
        };
        if v.candidates[pos].observed != *exp {
            return skip(SkipReason::ChangedSinceObserved);
        }
        let file = v.candidates.remove(pos);
        let bytes = file.observed.size;
        v.shared.insert(file.rel_path);
        v.shared_bytes += bytes;
        v.private_bytes -= bytes;
        Ok(ReshareOutcome::Shared { bytes })
    }

    fn estimate_reclaim(&self, view: &ViewHandle) -> Result<ReclaimEstimate, BackendError> {
        let state = self.lock();
        let v = state.views.get(&view.path).ok_or_else(|| not_found(view))?;
        Ok(ReclaimEstimate {
            reclaimable_bytes: v.private_bytes,
            unmeasurable: Unmeasurable::default(),
        })
    }

    fn release(&self, view: &ViewHandle) -> Result<ReleaseReport, BackendError> {
        let mut state = self.lock();
        let v = state
            .views
            .remove(&view.path)
            .ok_or_else(|| not_found(view))?;
        Ok(ReleaseReport {
            materialized_files: v.shared.len() as u64,
            materialized_bytes: v.shared_bytes,
        })
    }

    fn recover(&self, journal: &dyn JournalReader) -> Result<RecoveryReport, BackendError> {
        let entries = journal.entries()?;
        // The journal is append-only: the last entry per (op, step) is that step's state.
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
            let has = |x| latest.contains(&x);
            if has(JournalState::Intent) {
                report.rolled_back.push(op.clone());
            } else if has(JournalState::Done) && has(JournalState::Undone) {
                report.needs_attention.push(op.clone());
            } else if has(JournalState::Done) {
                report.completed.push(op.clone());
            }
        }
        Ok(report)
    }
}

// ---------------------------------------------------------------------------
// The contract every backend must pass
// ---------------------------------------------------------------------------

/// The generic `backend_contract` suite. Public so other crates and lanes can run
/// it against their backend:
/// `backend_contract::run_all(&backend, &fixture, &ContractOptions::real_backend())`.
///
/// **Real backends must pass `expect_candidates = true`** (the `Default`): a
/// real fixture always has at least one reshare candidate, and a backend that
/// offers none must fail the stale-expectation check, not skip it.
///
/// Each check panics with a stable message on violation. The suite only asserts
/// behaviour the trait documents; it does not know how a backend stores data.
pub mod backend_contract {
    use super::*;
    use crate::types::CommitId;
    use crate::types::RepoId;

    /// Unwraps a `Created` outcome. A `Delegate` here means the backend handed a
    /// request to plain Git that the caller expected it to create; `what` names
    /// the request. Panics with a stable message.
    pub fn expect_created(outcome: CreateOutcome, what: &str) -> ViewHandle {
        match outcome {
            CreateOutcome::Created(v) => v,
            CreateOutcome::Delegate(r) => {
                panic!("{what}: backend delegated to plain git instead of creating: {r}")
            }
        }
    }

    /// What a backend needs to be exercised. A real backend supplies a real
    /// repository on a supported volume; `MockBackend` accepts any paths.
    #[derive(Debug, Clone)]
    pub struct ContractFixture {
        /// A volume path `probe` can read.
        pub volume: PathBuf,
        pub repo: RepoId,
        /// A commit that exists in `repo`.
        pub commit: CommitId,
        /// Directory under which each check creates worktrees with unique names.
        pub worktrees: PathBuf,
    }

    impl ContractFixture {
        fn detached(&self, name: &str) -> CreateRequest {
            CreateRequest {
                repo: self.repo.clone(),
                worktree_path: self.worktrees.join(name),
                target: Target::Detached(self.commit.clone()),
            }
        }

        fn branch(&self, name: &str, branch: &str) -> CreateRequest {
            CreateRequest {
                target: Target::NewBranch {
                    name: branch.to_owned(),
                    at: self.commit.clone(),
                },
                ..self.detached(name)
            }
        }

        fn never_created(&self, backend: BackendId) -> ViewHandle {
            ViewHandle {
                backend,
                repo: self.repo.clone(),
                path: self.worktrees.join("contract-never-created"),
            }
        }
    }

    /// Knobs for `run_all`. Build one with `ContractOptions::real_backend()`,
    /// `ContractOptions::tolerate_no_candidates()` or `Default` (the strict one).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ContractOptions {
        /// When true, the fixture view must offer at least one reshare candidate,
        /// so the stale-expectation check always runs. A backend with zero
        /// candidates then FAILS the contract instead of skipping the check.
        /// **Every real backend must run with this set to true.** Set it to false
        /// only for a stub that has no data to share.
        pub expect_candidates: bool,
    }

    impl ContractOptions {
        /// Strict options for real backends (clone, VFS): candidates are required.
        pub const fn real_backend() -> Self {
            Self {
                expect_candidates: true,
            }
        }

        /// Lenient options: a backend with zero candidates skips the
        /// stale-expectation check. Not for real backends.
        pub const fn tolerate_no_candidates() -> Self {
            Self {
                expect_candidates: false,
            }
        }
    }

    impl Default for ContractOptions {
        /// Strict: same as `real_backend()`.
        fn default() -> Self {
            Self::real_backend()
        }
    }

    struct EmptyJournal;
    impl JournalReader for EmptyJournal {
        fn entries(&self) -> Result<Vec<JournalEntry>, BackendError> {
            Ok(Vec::new())
        }
    }

    struct BrokenJournal;
    impl JournalReader for BrokenJournal {
        fn entries(&self) -> Result<Vec<JournalEntry>, BackendError> {
            Err(BackendError::Journal("contract: unreadable".into()))
        }
    }

    /// Runs every check below against `backend`. Real backends pass
    /// `&ContractOptions::real_backend()`.
    pub fn run_all<T: StorageBackend>(backend: &T, fx: &ContractFixture, opts: &ContractOptions) {
        id_is_stable_and_non_empty(backend);
        probe_is_repeatable(backend, fx);
        create_reports_managed_view(backend, fx);
        create_refuses_existing_path(backend, fx);
        create_refuses_used_branch_name(backend, fx);
        unknown_view_is_not_found(backend, fx);
        candidates_belong_to_their_view(backend, fx);
        stale_expectation_is_never_shared(backend, fx, opts);
        release_ends_management(backend, fx);
        unmeasurable_slot_is_consistent(backend, fx);
        recover_is_repeatable_and_surfaces_journal_errors(backend);
    }

    pub fn id_is_stable_and_non_empty<T: StorageBackend>(b: &T) {
        assert!(!b.id().as_str().is_empty(), "backend id must not be empty");
        assert_eq!(b.id(), b.id(), "backend id must be stable");
    }

    pub fn probe_is_repeatable<T: StorageBackend>(b: &T, fx: &ContractFixture) {
        let first = b
            .probe(&fx.volume)
            .expect("probe must succeed on the fixture volume");
        let second = b.probe(&fx.volume).expect("probe must succeed twice");
        assert_eq!(
            first, second,
            "probe must be repeatable and side-effect free"
        );
    }

    pub fn create_reports_managed_view<T: StorageBackend>(b: &T, fx: &ContractFixture) {
        let req = fx.detached("contract-create");
        let view = expect_created(
            b.create_view(&req).expect("create_view must succeed"),
            "create_view must create the fixture view",
        );
        assert_eq!(
            view.path, req.worktree_path,
            "handle must point at the requested path"
        );
        assert_eq!(view.repo, req.repo, "handle must name the requested repo");
        assert_eq!(
            view.backend,
            b.id(),
            "handle must name the creating backend"
        );
        let report = b
            .inspect(&view)
            .expect("inspect of a created view must succeed");
        assert_eq!(
            report.coverage,
            Coverage::Managed,
            "a created view must be Managed"
        );
    }

    pub fn create_refuses_existing_path<T: StorageBackend>(b: &T, fx: &ContractFixture) {
        let first = expect_created(
            b.create_view(&fx.branch("contract-path", "contract/path-a"))
                .expect("first create_view must succeed"),
            "first create_view on a path",
        );
        let second = b.create_view(&fx.branch("contract-path", "contract/path-b"));
        assert!(
            second.is_err(),
            "second create_view on an existing path must fail"
        );
        let report = b
            .inspect(&first)
            .expect("first view must survive a refused create");
        assert_eq!(
            report.coverage,
            Coverage::Managed,
            "first view must stay Managed"
        );
    }

    pub fn create_refuses_used_branch_name<T: StorageBackend>(b: &T, fx: &ContractFixture) {
        expect_created(
            b.create_view(&fx.branch("contract-branch-1", "contract/same"))
                .expect("first create_view with a new branch must succeed"),
            "first create_view with a new branch",
        );
        let second = b.create_view(&fx.branch("contract-branch-2", "contract/same"));
        assert!(
            second.is_err(),
            "second create_view with a used branch name must fail"
        );
    }

    pub fn unknown_view_is_not_found<T: StorageBackend>(b: &T, fx: &ContractFixture) {
        let ghost = fx.never_created(b.id());
        assert!(
            matches!(b.inspect(&ghost), Err(BackendError::ViewNotFound { .. })),
            "inspect of a never-created view must fail with ViewNotFound"
        );
        assert!(
            matches!(
                b.reshare_candidates(&ghost),
                Err(BackendError::ViewNotFound { .. })
            ),
            "reshare_candidates of a never-created view must fail with ViewNotFound"
        );
        assert!(
            matches!(
                b.estimate_reclaim(&ghost),
                Err(BackendError::ViewNotFound { .. })
            ),
            "estimate_reclaim of a never-created view must fail with ViewNotFound"
        );
        assert!(
            matches!(b.release(&ghost), Err(BackendError::ViewNotFound { .. })),
            "release of a never-created view must fail with ViewNotFound"
        );
    }

    pub fn candidates_belong_to_their_view<T: StorageBackend>(b: &T, fx: &ContractFixture) {
        let view = expect_created(
            b.create_view(&fx.detached("contract-candidates"))
                .expect("create_view must succeed"),
            "candidates fixture view",
        );
        let candidates = b
            .reshare_candidates(&view)
            .expect("reshare_candidates must succeed on a managed view");
        for c in &candidates {
            assert_eq!(c.view, view, "a candidate must name the view it came from");
            assert!(
                c.rel_path.is_relative(),
                "a candidate path must be relative"
            );
        }
    }

    /// With `opts.expect_candidates` the view must offer a candidate, so the check
    /// always runs and zero candidates fails. Without it, zero candidates skips the
    /// check; only stubs may use that.
    pub fn stale_expectation_is_never_shared<T: StorageBackend>(
        b: &T,
        fx: &ContractFixture,
        opts: &ContractOptions,
    ) {
        let view = expect_created(
            b.create_view(&fx.detached("contract-stale"))
                .expect("create_view must succeed"),
            "stale-expectation fixture view",
        );
        let Some(c) = b
            .reshare_candidates(&view)
            .expect("reshare_candidates must succeed")
            .into_iter()
            .next()
        else {
            assert!(
                !opts.expect_candidates,
                "backend offered no reshare candidate on the fixture view, but \
                 expect_candidates is true (real backends must offer one)"
            );
            return;
        };
        let stale = Expectation {
            size: c.observed.size + 1,
            mtime_ns: c.observed.mtime_ns + 1,
            ctime_ns: c.observed.ctime_ns + 1,
        };
        let outcome = b.reshare(&c, &stale);
        assert!(
            !matches!(outcome, Ok(ReshareOutcome::Shared { .. })),
            "a stale expectation must never be reported as Shared"
        );
    }

    pub fn release_ends_management<T: StorageBackend>(b: &T, fx: &ContractFixture) {
        let view = expect_created(
            b.create_view(&fx.detached("contract-release"))
                .expect("create_view must succeed"),
            "release fixture view",
        );
        b.estimate_reclaim(&view)
            .expect("estimate_reclaim must succeed on a managed view");
        b.release(&view)
            .expect("release must succeed on a managed view");
        match b.inspect(&view) {
            Err(BackendError::ViewNotFound { .. }) => {}
            Ok(r) => assert!(
                r.coverage != Coverage::Managed,
                "a released view must not report Managed"
            ),
            Err(e) => panic!("inspect after release failed unexpectedly: {e}"),
        }
    }

    /// `inspect` and `estimate_reclaim` never report an upper bound of unmeasurable
    /// bytes without a file to carry it. Runs on a fresh fixture view.
    pub fn unmeasurable_slot_is_consistent<T: StorageBackend>(b: &T, fx: &ContractFixture) {
        let view = expect_created(
            b.create_view(&fx.detached("contract-unmeasurable"))
                .expect("create_view must succeed"),
            "unmeasurable fixture view",
        );
        let report = b
            .inspect(&view)
            .expect("inspect of a created view must succeed");
        assert!(
            report.unmeasurable.files > 0 || report.unmeasurable.allocated_upper_bound_bytes == 0,
            "inspect reported unmeasurable bytes without unmeasurable files"
        );
        let estimate = b
            .estimate_reclaim(&view)
            .expect("estimate_reclaim must succeed on a managed view");
        assert!(
            estimate.unmeasurable.files > 0
                || estimate.unmeasurable.allocated_upper_bound_bytes == 0,
            "estimate_reclaim reported unmeasurable bytes without unmeasurable files"
        );
    }

    /// A delegated request leaves nothing behind. `req` must be a request the
    /// backend delegates for `expected` (a real backend needs a fixture it knows
    /// delegates, so this is not part of `run_all`). Asserts that the outcome is
    /// `Delegate(expected)`, that nothing exists at the worktree path, that
    /// `inspect` of that path does not report a managed view, and that a second
    /// identical call gives the same reason.
    pub fn delegation_leaves_nothing_behind<T: StorageBackend>(
        b: &T,
        req: &CreateRequest,
        expected: DelegateReason,
    ) {
        let outcome = b
            .create_view(req)
            .expect("a delegated create_view must be Ok(Delegate), not an error");
        assert_eq!(
            outcome,
            CreateOutcome::Delegate(expected),
            "create_view must delegate with the expected reason"
        );
        assert!(
            !req.worktree_path.exists(),
            "a delegated create_view must leave no worktree path"
        );
        let ghost = ViewHandle {
            backend: b.id(),
            repo: req.repo.clone(),
            path: req.worktree_path.clone(),
        };
        match b.inspect(&ghost) {
            Err(BackendError::ViewNotFound { .. }) => {}
            Ok(r) => assert!(
                r.coverage != Coverage::Managed,
                "a delegated create_view must not leave a managed view"
            ),
            Err(e) => panic!("inspect after a delegation failed unexpectedly: {e}"),
        }
        assert_eq!(
            b.create_view(req)
                .expect("a repeated delegated create_view must be Ok(Delegate)"),
            CreateOutcome::Delegate(expected),
            "a repeated delegated request must give the same reason"
        );
    }

    pub fn recover_is_repeatable_and_surfaces_journal_errors<T: StorageBackend>(b: &T) {
        let first = b
            .recover(&EmptyJournal)
            .expect("recover of an empty journal must succeed");
        assert_eq!(
            first,
            RecoveryReport::default(),
            "an empty journal has nothing to recover"
        );
        let second = b
            .recover(&EmptyJournal)
            .expect("recover must be repeatable");
        assert_eq!(first, second, "recover must be idempotent");
        assert!(
            b.recover(&BrokenJournal).is_err(),
            "recover must surface a journal read failure"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::backend_contract::{self, ContractFixture, ContractOptions};
    use super::*;
    use crate::types::*;
    use std::path::{Path, PathBuf};

    fn fixture() -> ContractFixture {
        ContractFixture {
            volume: PathBuf::from("/vol"),
            repo: RepoId::new("repo-1"),
            commit: CommitId::new("0123456789abcdef0123456789abcdef01234567"),
            worktrees: PathBuf::from("/vol/worktrees"),
        }
    }

    #[test]
    fn mock_backend_passes_the_contract() {
        backend_contract::run_all(&MockBackend::new(), &fixture(), &ContractOptions::default());
    }

    #[test]
    fn mock_backend_passes_with_candidates_expected_explicitly() {
        let opts = ContractOptions {
            expect_candidates: true,
        };
        backend_contract::run_all(&MockBackend::new(), &fixture(), &opts);
    }

    #[test]
    fn default_options_expect_candidates() {
        assert!(ContractOptions::default().expect_candidates);
        assert_eq!(ContractOptions::default(), ContractOptions::real_backend());
        assert!(!ContractOptions::tolerate_no_candidates().expect_candidates);
    }

    #[test]
    #[should_panic(expected = "backend offered no reshare candidate")]
    fn contract_fails_a_backend_with_zero_candidates_when_candidates_are_expected() {
        let none = MockBackend::with_candidate_sizes(&[]);
        backend_contract::run_all(&none, &fixture(), &ContractOptions::real_backend());
    }

    #[test]
    fn contract_tolerates_zero_candidates_only_when_not_expected() {
        let none = MockBackend::with_candidate_sizes(&[]);
        backend_contract::run_all(
            &none,
            &fixture(),
            &ContractOptions::tolerate_no_candidates(),
        );
    }

    /// A `MockBackend` with exactly one deliberate flaw. Each flaw must be caught
    /// by the contract, proving the contract has teeth.
    #[derive(Clone, Copy)]
    enum Fault {
        ClobbersExistingPath,
        AllowsDuplicateBranch,
        ReshareIgnoresExpectation,
        ReleaseKeepsManaged,
        InspectInventsUnknownViews,
        RecoverSwallowsJournalError,
        /// Reports `Delegate` but has already created the view.
        DelegateRegistersView,
        /// Reports an upper bound of unmeasurable bytes with zero files.
        BytesWithoutFiles,
    }

    struct Faulty {
        inner: MockBackend,
        fault: Fault,
    }

    impl Faulty {
        fn new(fault: Fault) -> Self {
            Self {
                inner: MockBackend::new(),
                fault,
            }
        }
    }

    impl StorageBackend for Faulty {
        fn id(&self) -> BackendId {
            self.inner.id()
        }
        fn probe(&self, volume: &Path) -> Result<Capability, BackendError> {
            self.inner.probe(volume)
        }
        fn create_view(&self, req: &CreateRequest) -> Result<CreateOutcome, BackendError> {
            match (self.inner.create_view(req), self.fault) {
                (Err(BackendError::PathExists { .. }), Fault::ClobbersExistingPath)
                | (Err(BackendError::BranchInUse { .. }), Fault::AllowsDuplicateBranch) => {
                    Ok(CreateOutcome::Created(ViewHandle {
                        backend: self.id(),
                        repo: req.repo.clone(),
                        path: req.worktree_path.clone(),
                    }))
                }
                (Ok(CreateOutcome::Created(_)), Fault::DelegateRegistersView) => {
                    Ok(CreateOutcome::Delegate(DelegateReason::NoSource))
                }
                (other, _) => other,
            }
        }
        fn inspect(&self, view: &ViewHandle) -> Result<ViewReport, BackendError> {
            match (self.inner.inspect(view), self.fault) {
                (Err(BackendError::ViewNotFound { .. }), Fault::InspectInventsUnknownViews) => {
                    Ok(ViewReport {
                        coverage: Coverage::Managed,
                        shared_bytes: 0,
                        private_bytes: 0,
                        unmeasurable: Unmeasurable::default(),
                    })
                }
                (Ok(mut r), Fault::BytesWithoutFiles) => {
                    r.unmeasurable.allocated_upper_bound_bytes = 4096;
                    Ok(r)
                }
                (other, _) => other,
            }
        }
        fn reshare_candidates(&self, view: &ViewHandle) -> Result<Vec<Candidate>, BackendError> {
            self.inner.reshare_candidates(view)
        }
        fn reshare(
            &self,
            c: &Candidate,
            exp: &Expectation,
        ) -> Result<ReshareOutcome, BackendError> {
            match (self.inner.reshare(c, exp), self.fault) {
                (
                    Ok(ReshareOutcome::Skipped {
                        reason: SkipReason::ChangedSinceObserved,
                    }),
                    Fault::ReshareIgnoresExpectation,
                ) => Ok(ReshareOutcome::Shared { bytes: 1 }),
                (other, _) => other,
            }
        }
        fn estimate_reclaim(&self, view: &ViewHandle) -> Result<ReclaimEstimate, BackendError> {
            self.inner.estimate_reclaim(view)
        }
        fn release(&self, view: &ViewHandle) -> Result<ReleaseReport, BackendError> {
            if matches!(self.fault, Fault::ReleaseKeepsManaged) {
                // Pretend to release a known view without ending management.
                self.inner.inspect(view)?;
                return Ok(ReleaseReport::default());
            }
            self.inner.release(view)
        }
        fn recover(&self, journal: &dyn JournalReader) -> Result<RecoveryReport, BackendError> {
            match (self.inner.recover(journal), self.fault) {
                (Err(_), Fault::RecoverSwallowsJournalError) => Ok(RecoveryReport::default()),
                (other, _) => other,
            }
        }
    }

    fn assert_contract_rejects(fault: Fault) {
        backend_contract::run_all(&Faulty::new(fault), &fixture(), &ContractOptions::default());
    }

    fn delegating_request() -> CreateRequest {
        let fx = fixture();
        CreateRequest {
            repo: fx.repo.clone(),
            worktree_path: fx.worktrees.join("delegated"),
            target: Target::Detached(fx.commit.clone()),
        }
    }

    #[test]
    #[should_panic(expected = "second create_view on an existing path must fail")]
    fn contract_catches_clobbering_an_existing_path() {
        assert_contract_rejects(Fault::ClobbersExistingPath);
    }

    #[test]
    #[should_panic(expected = "second create_view with a used branch name must fail")]
    fn contract_catches_duplicate_branch_names() {
        assert_contract_rejects(Fault::AllowsDuplicateBranch);
    }

    #[test]
    #[should_panic(expected = "a stale expectation must never be reported as Shared")]
    fn contract_catches_ignored_expectations() {
        assert_contract_rejects(Fault::ReshareIgnoresExpectation);
    }

    #[test]
    #[should_panic(expected = "a released view must not report Managed")]
    fn contract_catches_release_that_keeps_management() {
        assert_contract_rejects(Fault::ReleaseKeepsManaged);
    }

    #[test]
    #[should_panic(expected = "inspect of a never-created view must fail with ViewNotFound")]
    fn contract_catches_invented_views() {
        assert_contract_rejects(Fault::InspectInventsUnknownViews);
    }

    #[test]
    #[should_panic(expected = "recover must surface a journal read failure")]
    fn contract_catches_swallowed_journal_errors() {
        assert_contract_rejects(Fault::RecoverSwallowsJournalError);
    }

    #[test]
    #[should_panic(expected = "a delegated create_view must not leave a managed view")]
    fn contract_catches_a_delegation_that_registered_a_view() {
        backend_contract::delegation_leaves_nothing_behind(
            &Faulty::new(Fault::DelegateRegistersView),
            &delegating_request(),
            DelegateReason::NoSource,
        );
    }

    #[test]
    #[should_panic(expected = "inspect reported unmeasurable bytes without unmeasurable files")]
    fn contract_catches_unmeasurable_bytes_without_files() {
        assert_contract_rejects(Fault::BytesWithoutFiles);
    }

    #[test]
    fn mock_delegation_leaves_nothing_behind() {
        backend_contract::delegation_leaves_nothing_behind(
            &MockBackend::delegating(DelegateReason::PostCheckoutHook),
            &delegating_request(),
            DelegateReason::PostCheckoutHook,
        );
    }

    #[test]
    #[should_panic(expected = "create_view must delegate with the expected reason")]
    fn delegation_check_rejects_a_different_reason() {
        backend_contract::delegation_leaves_nothing_behind(
            &MockBackend::delegating(DelegateReason::NoSource),
            &delegating_request(),
            DelegateReason::PostCheckoutHook,
        );
    }

    #[test]
    #[should_panic(expected = "backend delegated to plain git instead of creating: no checkout")]
    fn expect_created_names_the_delegation_reason() {
        let b = MockBackend::delegating(DelegateReason::NoSource);
        backend_contract::expect_created(
            b.create_view(&delegating_request()).unwrap(),
            "a request that should create",
        );
    }

    #[test]
    fn delegate_reason_display_keeps_the_parity_substrings() {
        let text = |r: DelegateReason| r.to_string();
        assert!(text(DelegateReason::ResetBranchFlag).contains("-B"));
        assert!(text(DelegateReason::TransformingAttributes).contains("attributes"));
        assert!(text(DelegateReason::PostCheckoutHook).contains("post-checkout"));
        assert!(text(DelegateReason::NoCheckoutFlag).contains("no-checkout"));
        assert!(
            text(DelegateReason::HooksUnresolved).contains("hooks directory could not be resolved")
        );
    }

    // ---- MockBackend behaviour beyond the generic contract ----

    fn new_view(b: &MockBackend, name: &str) -> ViewHandle {
        let fx = fixture();
        backend_contract::expect_created(
            b.create_view(&CreateRequest {
                repo: fx.repo.clone(),
                worktree_path: fx.worktrees.join(name),
                target: Target::Detached(fx.commit.clone()),
            })
            .unwrap(),
            name,
        )
    }

    #[test]
    fn mock_reshare_moves_bytes_from_private_to_shared() {
        let b = MockBackend::with_candidate_sizes(&[100, 200]);
        let v = new_view(&b, "w");
        let before = b.inspect(&v).unwrap();
        assert_eq!((before.shared_bytes, before.private_bytes), (0, 300));

        let cands = b.reshare_candidates(&v).unwrap();
        assert_eq!(cands.len(), 2);
        let out = b.reshare(&cands[0], &cands[0].observed).unwrap();
        assert_eq!(out, ReshareOutcome::Shared { bytes: 100 });

        let after = b.inspect(&v).unwrap();
        assert_eq!((after.shared_bytes, after.private_bytes), (100, 200));
        assert_eq!(b.reshare_candidates(&v).unwrap().len(), 1);
        assert_eq!(b.estimate_reclaim(&v).unwrap().reclaimable_bytes, 200);
    }

    #[test]
    fn mock_reshare_twice_is_skipped_as_already_shared() {
        let b = MockBackend::with_candidate_sizes(&[10]);
        let v = new_view(&b, "w");
        let c = b.reshare_candidates(&v).unwrap().remove(0);
        b.reshare(&c, &c.observed).unwrap();
        assert_eq!(
            b.reshare(&c, &c.observed).unwrap(),
            ReshareOutcome::Skipped {
                reason: SkipReason::AlreadyShared
            }
        );
    }

    #[test]
    fn mock_reshare_of_unknown_path_is_not_a_candidate() {
        let b = MockBackend::with_candidate_sizes(&[10]);
        let v = new_view(&b, "w");
        let mut c = b.reshare_candidates(&v).unwrap().remove(0);
        c.rel_path = PathBuf::from("nope.bin");
        assert_eq!(
            b.reshare(&c, &c.observed).unwrap(),
            ReshareOutcome::Skipped {
                reason: SkipReason::NotACandidate
            }
        );
    }

    #[test]
    fn mock_rejects_empty_branch_name() {
        let fx = fixture();
        let err = MockBackend::new()
            .create_view(&CreateRequest {
                repo: fx.repo.clone(),
                worktree_path: fx.worktrees.join("w"),
                target: Target::NewBranch {
                    name: String::new(),
                    at: fx.commit.clone(),
                },
            })
            .unwrap_err();
        assert!(matches!(err, BackendError::InvalidRequest(_)), "{err:?}");
    }

    #[test]
    fn mock_recover_classifies_operations_by_journal_state() {
        struct J(Vec<JournalEntry>);
        impl JournalReader for J {
            fn entries(&self) -> Result<Vec<JournalEntry>, BackendError> {
                Ok(self.0.clone())
            }
        }
        let e = |op: &str, step: &str, state| JournalEntry {
            op_id: OpId::new(op),
            step: step.to_string(),
            state,
        };
        let journal = J(vec![
            e("done", "register", JournalState::Done),
            e("done", "publish", JournalState::Done),
            e("torn", "register", JournalState::Done),
            e("torn", "publish", JournalState::Intent),
            e("undone", "register", JournalState::Undone),
        ]);
        let report = MockBackend::new().recover(&journal).unwrap();
        assert_eq!(report.completed, vec![OpId::new("done")]);
        assert_eq!(report.rolled_back, vec![OpId::new("torn")]);
        assert!(report.needs_attention.is_empty());
    }

    #[test]
    fn mock_recover_uses_the_latest_state_per_step() {
        struct J(Vec<JournalEntry>);
        impl JournalReader for J {
            fn entries(&self) -> Result<Vec<JournalEntry>, BackendError> {
                Ok(self.0.clone())
            }
        }
        let e = |op: &str, step: &str, state| JournalEntry {
            op_id: OpId::new(op),
            step: step.to_string(),
            state,
        };
        use JournalState::{Done, Intent, Undone};
        let journal = J(vec![
            // Normal append-only history of a finished operation.
            e("finished", "register", Intent),
            e("finished", "register", Done),
            e("finished", "publish", Intent),
            e("finished", "publish", Done),
            // Second step started but never finished.
            e("torn", "register", Intent),
            e("torn", "register", Done),
            e("torn", "publish", Intent),
            // One step finished, another was rolled back: cannot be settled.
            e("mixed", "register", Intent),
            e("mixed", "register", Done),
            e("mixed", "publish", Intent),
            e("mixed", "publish", Undone),
            // Fully rolled back already: nothing to report.
            e("gone", "register", Intent),
            e("gone", "register", Undone),
        ]);
        let report = MockBackend::new().recover(&journal).unwrap();
        assert_eq!(report.completed, vec![OpId::new("finished")]);
        assert_eq!(report.rolled_back, vec![OpId::new("torn")]);
        assert_eq!(report.needs_attention, vec![OpId::new("mixed")]);
    }

    #[test]
    fn backend_error_display_names_the_operation_to_recover() {
        let e = BackendError::NeedsRecovery {
            op_id: OpId::new("op-7"),
        };
        assert!(e.to_string().contains("op-7"), "{e}");
    }

    #[test]
    fn backend_error_is_a_std_error() {
        fn takes_error(_: &dyn std::error::Error) {}
        takes_error(&BackendError::NoSpace);
    }
}
