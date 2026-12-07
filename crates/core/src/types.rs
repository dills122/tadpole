//! Domain types shared by every storage backend.
//!
//! **Frozen at Gate 0** (backlog item 0.2). After the freeze, any change here is a
//! change request to the owner of item 0.2, not an edit.
//!
//! Rules every type here follows:
//!
//! - Plain data. No behaviour beyond constructors and `Display`.
//! - Standard library only. No serialization derives: the RPC layer (item 0.3) maps
//!   these types, so the wire format can change without touching the contract.
//! - Nothing here carries file contents. Paths are paths Git already shows.
//! - Enums are deliberately exhaustive (not `#[non_exhaustive]`): adding a variant
//!   is a contract change and must break every `match` so each caller decides.

use std::fmt;
use std::io;
use std::path::PathBuf;

// ---------------------------------------------------------------------------
// Identifiers
// ---------------------------------------------------------------------------

macro_rules! string_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            /// Wraps an opaque identifier. No validation: the producer owns the format.
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            /// The identifier as text.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

string_id! {
    /// Which backend implementation a value belongs to, for example `"clone"` or `"vfs"`.
    BackendId
}
string_id! {
    /// Repository identity, derived from the Git common directory by the registry.
    RepoId
}
string_id! {
    /// A Git object id for a commit, as the full hex string Git prints.
    CommitId
}
string_id! {
    /// Operation id. Links journal entries, errors and recovery reports for one operation.
    OpId
}

/// Identity of the volume a path lives on (the device id on macOS).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VolumeId(pub u64);

// ---------------------------------------------------------------------------
// Probe
// ---------------------------------------------------------------------------

/// Why a backend cannot be used on a volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsupportedReason {
    /// The volume is not APFS.
    NotApfs,
    /// The volume is APFS but a real clone test failed.
    CloneUnsupported,
    /// Source and destination are on different volumes.
    CrossVolume,
    /// The backend needs a mount that is not available.
    MountUnavailable,
}

/// Whether a backend can work on a volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Support {
    Supported,
    Unsupported(UnsupportedReason),
    /// Could not tell, for example an unmounted or unreadable path. Never treat
    /// `Unknown` as a reason to delete or prune anything.
    Unknown,
}

/// Result of `StorageBackend::probe`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capability {
    pub volume: VolumeId,
    pub support: Support,
}

// ---------------------------------------------------------------------------
// Views
// ---------------------------------------------------------------------------

/// What a new worktree should point at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Detached at a commit.
    Detached(CommitId),
    /// A new branch `name` starting at `at`.
    NewBranch { name: String, at: CommitId },
}

/// Request to create one managed worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateRequest {
    pub repo: RepoId,
    /// Where the worktree appears. Must not exist yet.
    pub worktree_path: PathBuf,
    pub target: Target,
}

/// Handle to a worktree a backend manages. Returned by `create_view`; backends also
/// accept handles rebuilt from the registry.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ViewHandle {
    pub backend: BackendId,
    pub repo: RepoId,
    pub path: PathBuf,
}

/// Why a request was handed to plain Git. Nothing was created when a backend
/// returns one of these. Payload-free so it can key a counter and cross the
/// wire as a plain string. A backend may use only the reasons that describe it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DelegateReason {
    // Flags the backend cannot reproduce.
    ForceFlag,
    ResetBranchFlag,
    OrphanFlag,
    NoCheckoutFlag,
    // Repository shape.
    SparseCheckout,
    PartialClone,
    Submodules,
    TransformingAttributes,
    TransformingConfig,
    PostCheckoutHook,
    /// Hooks could not be listed, so an enabled `post-checkout` cannot be ruled out.
    HooksUnresolved,
    // The request against the facts.
    /// The facts describe a different commit than the request names.
    StaleFacts,
    /// Facts about the repository could not be read.
    FactsUnavailable,
    /// The typed start point no longer names the request's commit.
    StartPointMoved,
    // Source and volume.
    /// No other checkout of this repository on the destination volume.
    NoSource,
    /// The destination volume is not APFS or cannot clone.
    VolumeUnsupported,
    /// The destination volume could not be classified.
    VolumeUnknown,
}

impl fmt::Display for DelegateReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ForceFlag => "--force requested",
            Self::ResetBranchFlag => "-B requested",
            Self::OrphanFlag => "--orphan requested",
            Self::NoCheckoutFlag => "--no-checkout requested",
            Self::SparseCheckout => "sparse checkout enabled",
            Self::PartialClone => "partial clone",
            Self::Submodules => "submodule(s) in the tree",
            Self::TransformingAttributes => "path(s) transformed by attributes on checkout",
            Self::TransformingConfig => "config transforms checkout",
            Self::PostCheckoutHook => "post-checkout hook is enabled",
            Self::HooksUnresolved => "hooks directory could not be resolved",
            Self::StaleFacts => "facts describe another commit",
            Self::FactsUnavailable => "repository facts unavailable",
            Self::StartPointMoved => "start point moved since it was resolved",
            Self::NoSource => "no checkout of the repository to share with",
            Self::VolumeUnsupported => "volume cannot clone",
            Self::VolumeUnknown => "volume could not be classified",
        })
    }
}

/// Result of `StorageBackend::create_view`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "a Delegate outcome means plain Git must run the request"]
pub enum CreateOutcome {
    /// The worktree exists, is registered with Git and is ready.
    Created(ViewHandle),
    /// Nothing was changed: no worktree, no branch, no journal entry, no
    /// staging. The caller runs plain Git with the original arguments.
    Delegate(DelegateReason),
}

/// Why a view is not yet fully managed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingReason {
    /// A process holds a file or working directory in the worktree.
    WriterActive,
    /// A recent change; waiting out the settle period.
    Settling,
    /// Activity could not be determined, so the view is left untouched.
    IdleUnknown,
    /// A create or adoption operation for this view has not finished.
    OperationInProgress,
}

/// How far the service manages a worktree. Never claim `Managed` without observing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    Managed,
    Pending {
        reason: PendingReason,
    },
    /// Created without going through the service although it should have been.
    Missed,
    /// Not managed, by choice or because the repository is paused.
    Unmanaged,
    Unknown,
}

/// Files a measurement could not place on the volume (compressed, sparse,
/// unreadable, mapping failed, changed while measured). They are in no other
/// number of the report that carries this slot: not zero, not private, not
/// reclaimable. A hard-linked file counts once.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Unmeasurable {
    pub files: u64,
    /// Sum of `st_blocks * 512` over those files. An upper bound for display
    /// only. It is part of no total.
    pub allocated_upper_bound_bytes: u64,
}

/// Result of `StorageBackend::inspect`. Shared data is counted once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewReport {
    pub coverage: Coverage,
    pub shared_bytes: u64,
    /// Excludes unmeasurable files.
    pub private_bytes: u64,
    /// Meaningful only when `coverage` is `Managed`; otherwise default.
    pub unmeasurable: Unmeasurable,
}

/// Result of `StorageBackend::estimate_reclaim`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReclaimEstimate {
    /// Bytes the volume would regain if this view's worktree were removed now.
    /// Excludes data other views still share. An estimate, never a promise.
    /// Excludes unmeasurable files, so it is a lower bound when
    /// `unmeasurable.files > 0`.
    pub reclaimable_bytes: u64,
    pub unmeasurable: Unmeasurable,
}

/// Result of `StorageBackend::release`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReleaseReport {
    /// Files turned back into ordinary, independent files.
    pub materialized_files: u64,
    pub materialized_bytes: u64,
}

// ---------------------------------------------------------------------------
// Re-sharing
// ---------------------------------------------------------------------------

/// File state the caller last observed: the guard for `reshare`.
/// A backend re-reads the state and refuses unless it still matches exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Expectation {
    pub size: u64,
    /// Modification time in nanoseconds since the Unix epoch.
    pub mtime_ns: i64,
    /// Status-change time in nanoseconds since the Unix epoch.
    pub ctime_ns: i64,
}

/// A file a backend could share with another copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub view: ViewHandle,
    /// Path relative to the worktree root.
    pub rel_path: PathBuf,
    /// State at enumeration time. Pass it (or a newer observation) to `reshare`.
    pub observed: Expectation,
}

/// Why a re-share did not happen. Every skip has a typed reason, never free text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// A process has the file open for writing or the worktree is busy.
    NotIdle,
    /// Activity could not be determined, so the file was left untouched.
    IdleUnknown,
    /// No identical base file to share with.
    NoMatchingBase,
    /// Content differs from the base.
    ContentMismatch,
    /// The file is changed by Git filters or attributes on checkout.
    Transformed,
    /// Not a regular file (symlink, directory, device).
    NotRegularFile,
    /// The only base is on another volume.
    CrossVolume,
    /// Already shares storage with the base.
    AlreadyShared,
    /// State differs from the `Expectation` the caller passed.
    ChangedSinceObserved,
    /// Changed during the swap window; the original was restored.
    ChangedDuringSwap,
    /// Not enough free space to stage the clone.
    InsufficientSpace,
    /// The path is not a candidate of this view.
    NotACandidate,
    /// The backend does not re-share this kind of view.
    Unsupported,
}

/// Result of `StorageBackend::reshare`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReshareOutcome {
    /// Storage is now shared; `bytes` is the amount no longer duplicated.
    Shared {
        bytes: u64,
    },
    Skipped {
        reason: SkipReason,
    },
    Failed {
        error: BackendError,
    },
}

// ---------------------------------------------------------------------------
// Journal and recovery
// ---------------------------------------------------------------------------

/// State of one journaled step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JournalState {
    /// Written before the step runs.
    Intent,
    /// The step finished.
    Done,
    /// The step was rolled back.
    Undone,
}

/// One journal record. Holds ids and step names only, never file contents.
///
/// The journal is append-only: a step normally appears as `Intent` then `Done`.
/// The latest entry for an (`op_id`, `step`) pair is that step's current state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalEntry {
    pub op_id: OpId,
    /// Backend-defined step name, for example `"register"` or `"publish"`.
    pub step: String,
    pub state: JournalState,
}

/// Result of `StorageBackend::recover`. Each operation id appears in at most one list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecoveryReport {
    /// Operations found complete.
    pub completed: Vec<OpId>,
    /// Operations that were interrupted and are now rolled back.
    pub rolled_back: Vec<OpId>,
    /// Operations recovery could not settle. Left visible for the owner, never guessed.
    pub needs_attention: Vec<OpId>,
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Error from a backend call. Cloneable and comparable so it can sit inside
/// `ReshareOutcome::Failed`. Messages hold ids, paths Git already shows and
/// numbers, never file contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendError {
    /// The volume cannot host this backend.
    Unsupported(UnsupportedReason),
    /// The volume is offline or unreadable. This is never a reason to delete anything.
    VolumeOffline,
    /// The request is malformed, for example an empty branch name.
    InvalidRequest(String),
    /// The worktree path already exists.
    PathExists { path: PathBuf },
    /// Another view already uses this branch name. One request wins, the rest get this.
    BranchInUse { name: String },
    /// The backend does not manage this view.
    ViewNotFound { path: PathBuf },
    /// The view is busy; retry later.
    Busy,
    /// Out of space. Whatever was started is journaled and visible.
    NoSpace,
    /// Both the original and the shared copy changed during a re-share. Both
    /// copies are preserved and the newer one is kept (spec: MVP design,
    /// Re-sharing step 3). Nothing is lost; the conflict is reported, not hidden.
    Conflict { path: PathBuf },
    /// An operation did not finish. Partial state exists and is visible;
    /// run `recover`.
    NeedsRecovery { op_id: OpId },
    /// The journal could not be read or written.
    Journal(String),
    /// An operating system error. `context` names the step, not file contents.
    Io {
        kind: io::ErrorKind,
        context: String,
    },
    /// A bug or an unexpected state in the backend.
    Internal(String),
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(r) => write!(f, "volume unsupported: {r:?}"),
            Self::VolumeOffline => f.write_str("volume offline or unreadable"),
            Self::InvalidRequest(m) => write!(f, "invalid request: {m}"),
            Self::PathExists { path } => write!(f, "path already exists: {}", path.display()),
            Self::BranchInUse { name } => write!(f, "branch name already in use: {name}"),
            Self::ViewNotFound { path } => write!(f, "view not found: {}", path.display()),
            Self::Busy => f.write_str("view is busy"),
            Self::NoSpace => f.write_str("no space left on volume"),
            Self::Conflict { path } => write!(f, "both copies changed: {}", path.display()),
            Self::NeedsRecovery { op_id } => {
                write!(f, "operation {op_id} did not finish; recovery needed")
            }
            Self::Journal(m) => write!(f, "journal error: {m}"),
            Self::Io { kind, context } => write!(f, "io error ({kind}) during {context}"),
            Self::Internal(m) => write!(f, "internal error: {m}"),
        }
    }
}

impl std::error::Error for BackendError {}
