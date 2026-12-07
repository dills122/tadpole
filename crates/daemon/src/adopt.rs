//! Detect-and-report for existing worktrees (backlog item 2.7r, scenario S9 reduced).
//!
//! **Adopting an existing worktree is unavailable while re-share is off** (owner decision 1,
//! 2026-12-06). Adoption would have to move bytes in a worktree somebody may be using, and
//! the engine that does that is dormant. So this module does the part that is safe and
//! useful: it **detects** the worktrees of enrolled repositories that were not created
//! through the service and **reports**, for each one, whether it could be shared if
//! re-share were on, and the reasons it cannot be shared now.
//!
//! # What it reads
//!
//! - The registry (repositories and worktree rows). It never writes it: no coverage
//!   change, no pending-adoption row. Coverage stays what [`crate::coverage`] recorded.
//! - Two facts from disk, by `stat` only: the device of the worktree directory, and
//!   whether Git's `locked` file exists in the worktree's admin directory.
//!
//! It never opens a file inside a worktree, never calls the re-share engine, never moves
//! or links a byte, and never runs Git. The sections of a worktree an agent may be writing
//! (staged, unstaged, ignored, untracked) are not inputs, so a held writer cannot change
//! the answer and the answer cannot change them. Tests check this with a byte-level
//! snapshot, and a source guard fails if a write or re-share call is added.
//!
//! # The verdict
//!
//! Each [`Finding`] has an ordered list of [`Reason`]s. [`Reason::ReshareOff`] is always
//! first: nothing is shared now. `candidate` is `true` when it is the **only** reason, that
//! is, nothing else stands in the way. A candidate is not a promise: whether the worktree
//! is idle is decided by the re-share engine at the moment it would act, never here
//! (`Unknown` never means yes). Which worktrees are listed: every row of an enrolled
//! repository that is not the main checkout and not [`Coverage::Managed`] or
//! [`Coverage::Pending`], that is, found later (`Missed`, `Unmanaged`, or not yet
//! classified).
//!
//! # Retrying quietly
//!
//! [`Adopter::refresh`] recomputes the report from the registry and disk and returns only
//! what changed ([`Delta`]); a refresh with nothing new returns an empty delta. The caller
//! refreshes after a reconcile pass (state change) and at startup. The report holds no
//! state a restart would lose: a fresh [`Adopter`] reaches the same answer from the same
//! registry and disk.
//!
//! The running daemon holds one [`Adopter`] (`server/live.rs`): it refreshes at startup and
//! after every reconcile pass (so after enroll, pause, resume, a lock and a restart) and
//! logs one line of counts when something changed. The report is reachable internally
//! (`Server::adoption_report`); no RPC returns it because the frozen wire schema has no
//! field for it ([2.7r evidence](../../../docs/gates/evidence/2.7r.md)).
//!
//! If re-share is later switched on by an owner decision (after E4 and E5), a follow-up
//! item adds the adoption path; this module has no switch for it by design.

use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Value};
use treepool_core::types::{Coverage, PendingReason, RepoId};

use crate::registry::{Availability, Management, Presence, Registry, RegistryError, WorktreeId};

/// Re-share is off in the first release, and enabling it is an owner decision. A constant
/// on purpose: there is nothing to flip from here.
const RESHARE: &str = "off";

/// Why an existing worktree is not shared now. Order is the order reasons are listed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    /// Re-share is off, so no existing worktree is shared. Always present.
    ReshareOff,
    /// The repository is paused; the service is not meant to touch its worktrees.
    RepoPaused,
    /// Git did not answer for the repository last time (moved, volume offline, unknown).
    RepoUnavailable,
    /// The worktree directory is missing.
    NotPresent,
    /// Its state could not be read (volume offline, stat failed, odd admin directory).
    StateUnreadable,
    /// The worktree is on a different volume than the repository; a clone cannot span it.
    OtherVolume,
    /// Git lists it as locked.
    Locked,
    /// Recorded as not managed (by choice, or made while the repository was paused), so
    /// nothing is claimed about sharing it.
    Unmanaged,
    /// Coverage was never decided for it, so nothing is claimed about it.
    NotClassified,
}

impl Reason {
    fn as_text(self) -> &'static str {
        match self {
            Self::ReshareOff => "ReshareOff",
            Self::RepoPaused => "RepoPaused",
            Self::RepoUnavailable => "RepoUnavailable",
            Self::NotPresent => "NotPresent",
            Self::StateUnreadable => "StateUnreadable",
            Self::OtherVolume => "OtherVolume",
            Self::Locked => "Locked",
            Self::Unmanaged => "Unmanaged",
            Self::NotClassified => "NotClassified",
        }
    }
}

/// What the report says about one existing worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub repo: RepoId,
    pub worktree: WorktreeId,
    pub path: PathBuf,
    /// Coverage as recorded; this module never changes it.
    pub coverage: Coverage,
    /// Nothing but [`Reason::ReshareOff`] stands in the way.
    pub candidate: bool,
    /// Never empty; [`Reason::ReshareOff`] first.
    pub reasons: Vec<Reason>,
}

/// What changed between two refreshes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Delta {
    pub added: Vec<WorktreeId>,
    pub changed: Vec<WorktreeId>,
    pub gone: Vec<WorktreeId>,
}

fn coverage_text(c: Coverage) -> &'static str {
    match c {
        Coverage::Managed => "managed",
        Coverage::Pending {
            reason: PendingReason::WriterActive,
        } => "pending:writer_active",
        Coverage::Pending {
            reason: PendingReason::Settling,
        } => "pending:settling",
        Coverage::Pending {
            reason: PendingReason::IdleUnknown,
        } => "pending:idle_unknown",
        Coverage::Pending {
            reason: PendingReason::OperationInProgress,
        } => "pending:operation_in_progress",
        Coverage::Missed => "missed",
        Coverage::Unmanaged => "unmanaged",
        Coverage::Unknown => "unknown",
    }
}

/// Whether Git's admin directory for the worktree holds a `locked` file. `None` when the
/// admin id is not a plain directory name (it never is for Git's own, so unreadable).
fn locked(common_dir: &Path, admin_id: &str) -> Option<bool> {
    let mut parts = Path::new(admin_id).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(_)), None) => {}
        _ => return None,
    }
    let lock = common_dir.join("worktrees").join(admin_id).join("locked");
    match std::fs::symlink_metadata(lock) {
        Ok(_) => Some(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

/// Look at every enrolled repository and list its existing worktrees with a verdict.
/// Sorted by repository, then path. Reads the registry and stats paths; changes nothing.
pub fn detect(reg: &Registry) -> Result<Vec<Finding>, RegistryError> {
    let mut out = Vec::new();
    for repo in reg.repos()? {
        for row in reg.worktrees(&repo.id)? {
            // The main checkout is never created by the service and never adopted.
            if row.admin_id.is_empty() {
                continue;
            }
            // Made through the service, or being made: nothing to adopt.
            if matches!(row.coverage, Coverage::Managed | Coverage::Pending { .. }) {
                continue;
            }
            let mut reasons = vec![Reason::ReshareOff];
            if repo.management == Management::Paused {
                reasons.push(Reason::RepoPaused);
            }
            if repo.availability != Availability::Available {
                reasons.push(Reason::RepoUnavailable);
            }
            match row.presence {
                Presence::Present => match std::fs::symlink_metadata(&row.path) {
                    // Only a real directory counts: a symlink or a file is not a worktree
                    // we can describe, so it is never a candidate.
                    Ok(md) if !md.is_dir() => reasons.push(Reason::StateUnreadable),
                    Ok(md) if md.dev() != repo.volume.0 => reasons.push(Reason::OtherVolume),
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        reasons.push(Reason::NotPresent);
                    }
                    Err(_) => reasons.push(Reason::StateUnreadable),
                },
                Presence::Missing => reasons.push(Reason::NotPresent),
                Presence::VolumeOffline | Presence::Unknown => {
                    reasons.push(Reason::StateUnreadable)
                }
            }
            match locked(&repo.common_dir, &row.admin_id) {
                Some(true) => reasons.push(Reason::Locked),
                Some(false) => {}
                None => {
                    if !reasons.contains(&Reason::StateUnreadable) {
                        reasons.push(Reason::StateUnreadable);
                    }
                }
            }
            // Only `Missed` is a positive finding. Anything else recorded is a reason.
            match row.coverage {
                Coverage::Missed => {}
                Coverage::Unmanaged => reasons.push(Reason::Unmanaged),
                _ => reasons.push(Reason::NotClassified),
            }
            reasons.sort();
            out.push(Finding {
                repo: repo.id.clone(),
                worktree: row.id,
                path: row.path,
                coverage: row.coverage,
                candidate: reasons == [Reason::ReshareOff],
                reasons,
            });
        }
    }
    out.sort_by(|a, b| (a.repo.as_str(), &a.path).cmp(&(b.repo.as_str(), &b.path)));
    Ok(out)
}

/// The report, kept between refreshes so a retry can say only what changed.
#[derive(Debug, Default)]
pub struct Adopter {
    last: BTreeMap<WorktreeId, Finding>,
}

impl Adopter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Recompute the report and return what changed since the last refresh. Call it after
    /// a reconcile pass and at startup; with nothing new it returns an empty [`Delta`].
    pub fn refresh(&mut self, reg: &Registry) -> Result<Delta, RegistryError> {
        let now: BTreeMap<WorktreeId, Finding> = detect(reg)?
            .into_iter()
            .map(|f| (f.worktree.clone(), f))
            .collect();
        let mut delta = Delta::default();
        for (id, f) in &now {
            match self.last.get(id) {
                None => delta.added.push(id.clone()),
                Some(old) if old != f => delta.changed.push(id.clone()),
                Some(_) => {}
            }
        }
        for id in self.last.keys() {
            if !now.contains_key(id) {
                delta.gone.push(id.clone());
            }
        }
        self.last = now;
        Ok(delta)
    }

    /// The current report, sorted by repository then path.
    pub fn findings(&self) -> Vec<Finding> {
        let mut all: Vec<Finding> = self.last.values().cloned().collect();
        all.sort_by(|a, b| (a.repo.as_str(), &a.path).cmp(&(b.repo.as_str(), &b.path)));
        all
    }

    /// The report as JSON for diagnostics: re-share state, a summary, and one entry per
    /// existing worktree with its recorded coverage, verdict and reasons.
    pub fn to_value(&self) -> Value {
        let all = self.findings();
        let worktrees: Vec<Value> = all
            .iter()
            .map(|f| {
                json!({
                    "repo": f.repo.as_str(),
                    "worktree": f.worktree.as_str(),
                    "path": f.path.to_string_lossy(),
                    "coverage": coverage_text(f.coverage),
                    "candidate": f.candidate,
                    "reasons": f.reasons.iter().map(|r| r.as_text()).collect::<Vec<_>>(),
                })
            })
            .collect();
        json!({
            "reshare": RESHARE,
            "summary": {
                "existing": all.len(),
                "candidates": all.iter().filter(|f| f.candidate).count(),
            },
            "worktrees": worktrees,
        })
    }
}

#[cfg(test)]
mod tests;
