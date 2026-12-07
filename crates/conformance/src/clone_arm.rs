//! The clone arm (backlog item 1.7): [`CloneBackend`] as the scenario runner
//! sees it.
//!
//! The runner needs a [`StorageBackend`] that always yields a worktree, the way
//! a launcher does: the git shim asks the clone backend first and, when it
//! delegates or refuses, lets plain Git run the original command. [`CloneArm`]
//! is that stand-in. It owns a [`CloneBackend`] built with
//! [`PathRepoResolver`] (the runner names a repository by its path) and a Git
//! with no user or system config, and it records what the backend decided for
//! every request, so a test can tell "cloned" from "plain Git did it" and a
//! delegation can never pass for sharing.
//!
//! - [`CloneArm::add`] is one request with [`CreateOptions`]; it returns the
//!   typed [`AddResult`] and leaves the fallback to the caller.
//! - [`StorageBackend::create_view`] is the runner's entry: it falls back to
//!   [`PlainGit`] on a delegation, and returns a refusal (path taken, branch in
//!   use, disk full) unchanged, because plain Git would refuse the same
//!   request.
//! - Every later call goes to whichever backend made the view, by the handle's
//!   backend id.
//!
//! Disposable directories only (docs/spikes/README.md). No file contents are
//! read here.

use std::path::Path;
use std::sync::Mutex;

use treepool_core::backend::{JournalReader, StorageBackend};
use treepool_core::clone::backend::{CloneBackend, CreateOptions, PathRepoResolver};
use treepool_core::git::Git;
use treepool_core::types::{
    BackendError, BackendId, Candidate, Capability, CreateOutcome, CreateRequest, DelegateReason,
    Expectation, ReclaimEstimate, RecoveryReport, ReleaseReport, ReshareOutcome, ViewHandle,
    ViewReport,
};

use crate::fixtures::ScratchDir;
use crate::runner::PlainGit;

/// What the clone backend did with one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddResult {
    /// The worktree exists, made by clones.
    Created(ViewHandle),
    /// Nothing was created; plain Git must run the command.
    Delegated(DelegateReason),
    /// Nothing was created and the request is refused for a typed reason.
    Refused(BackendError),
}

/// Compact record of an [`AddResult`], kept in order of arrival.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decided {
    Created,
    /// The cause as the backend prints it.
    Delegated(String),
    Refused(String),
}

impl AddResult {
    pub fn decided(&self) -> Decided {
        match self {
            Self::Created(_) => Decided::Created,
            Self::Delegated(c) => Decided::Delegated(c.to_string()),
            Self::Refused(e) => Decided::Refused(e.to_string()),
        }
    }
}

/// [`CloneBackend`] plus the plain-Git fallback of a launcher. See the module
/// docs.
pub struct CloneArm {
    backend: CloneBackend,
    log: Mutex<Vec<Decided>>,
    /// Holds the `HOME` of the scrubbed Git. Removed on drop.
    _home: ScratchDir,
}

impl CloneArm {
    pub fn new() -> Self {
        let home = ScratchDir::new("clone-arm-home").expect("scratch HOME for the clone arm");
        let git = Git::new().scrubbed(home.path());
        let backend =
            CloneBackend::new(std::sync::Arc::new(PathRepoResolver::with_git(git.clone())))
                .with_git(git);
        Self {
            backend,
            log: Mutex::new(Vec::new()),
            _home: home,
        }
    }

    /// The wrapped backend, for calls the runner does not make (journal,
    /// typed create).
    pub fn backend(&self) -> &CloneBackend {
        &self.backend
    }

    /// Runs one request through the clone backend and records the decision.
    pub fn add(&self, req: &CreateRequest, opts: &CreateOptions) -> AddResult {
        let result = match self.backend.create(req, opts) {
            Ok(CreateOutcome::Created(v)) => AddResult::Created(v),
            Ok(CreateOutcome::Delegate(c)) => AddResult::Delegated(c),
            Err(e) => AddResult::Refused(e),
        };
        self.log
            .lock()
            .expect("decision log")
            .push(result.decided());
        result
    }

    /// Every decision so far, in order.
    pub fn decisions(&self) -> Vec<Decided> {
        self.log.lock().expect("decision log").clone()
    }

    fn route(&self, view: &ViewHandle) -> &dyn StorageBackend {
        if view.backend == self.backend.id() {
            &self.backend
        } else {
            &PlainGit
        }
    }
}

impl Default for CloneArm {
    fn default() -> Self {
        Self::new()
    }
}

impl StorageBackend for CloneArm {
    fn id(&self) -> BackendId {
        self.backend.id()
    }

    fn probe(&self, volume: &Path) -> Result<Capability, BackendError> {
        self.backend.probe(volume)
    }

    fn create_view(&self, req: &CreateRequest) -> Result<CreateOutcome, BackendError> {
        match self.add(req, &CreateOptions::default()) {
            AddResult::Created(v) => Ok(CreateOutcome::Created(v)),
            AddResult::Delegated(_) => PlainGit.create_view(req),
            AddResult::Refused(e) => Err(e),
        }
    }

    fn inspect(&self, view: &ViewHandle) -> Result<ViewReport, BackendError> {
        self.route(view).inspect(view)
    }

    fn reshare_candidates(&self, view: &ViewHandle) -> Result<Vec<Candidate>, BackendError> {
        self.route(view).reshare_candidates(view)
    }

    fn reshare(&self, c: &Candidate, exp: &Expectation) -> Result<ReshareOutcome, BackendError> {
        self.route(&c.view).reshare(c, exp)
    }

    fn estimate_reclaim(&self, view: &ViewHandle) -> Result<ReclaimEstimate, BackendError> {
        self.route(view).estimate_reclaim(view)
    }

    fn release(&self, view: &ViewHandle) -> Result<ReleaseReport, BackendError> {
        self.route(view).release(view)
    }

    fn recover(&self, journal: &dyn JournalReader) -> Result<RecoveryReport, BackendError> {
        self.backend.recover(journal)
    }
}
