//! The rebuild input: Git facts as plain data.
//!
//! The registry owns these types. The Git inspector (item 1.3) and the reconcile loop
//! (item 2.4) fill them from `git` and the disk, and hand them to
//! [`Registry::apply_facts`](super::Registry::apply_facts) or implement
//! [`GitFactsSource`]. Nothing here carries file contents, only paths Git already shows.

use std::path::PathBuf;

use treepool_core::types::VolumeId;

use super::{Availability, Head, Presence, RegistryError};

/// Everything observed about the enrolled repositories at one moment.
///
/// A source must return a complete observation or an error. An empty or partial list
/// that hides a failure would look like "Git forgot everything".
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GitFacts {
    pub repos: Vec<RepoFacts>,
}

/// One repository as Git and the disk show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoFacts {
    /// Absolute Git common directory. Identity comes from this path.
    pub common_dir: PathBuf,
    /// Path of the primary checkout.
    pub primary_path: PathBuf,
    pub volume: VolumeId,
    /// `Available` only when Git answered for this repository. For `VolumeOffline`,
    /// `Moved` or `Unknown` the listing below is not authoritative and no registry row
    /// is removed because of it.
    pub availability: Availability,
    pub worktrees: Vec<WorktreeFacts>,
}

/// One worktree as `git worktree list` and the disk show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeFacts {
    pub path: PathBuf,
    /// The linked worktree's admin directory name under `<common>/worktrees/`.
    /// `None` for the primary checkout.
    pub admin_id: Option<String>,
    pub head: Head,
    /// Whether the directory exists. Git still lists a worktree deleted by hand, so
    /// `Missing` means flagged, never pruned.
    pub presence: Presence,
}

/// Supplies [`GitFacts`]. Item 2.4 implements this over the real Git inspector.
pub trait GitFactsSource {
    /// Observe now. Must fail rather than return a partial result.
    fn observe(&self) -> Result<GitFacts, RegistryError>;
}
