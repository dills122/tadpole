//! Readies one worktree a caller named for an engine: its record and settings, the engine, and
//! the hold on the service's own looks of it.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use tadpole_core::classify::activity::SystemClock;
use tadpole_core::git::Git;

use super::engines::remover_with;
use super::own_looks::OwnHold;
use super::results::not_found;
use crate::cleanup::Item;
use crate::force::ForceRemover;
use crate::registry::{RepoRecord, WorktreeId, WorktreeRecord};
use crate::remove::{Remover, Request, Settings};
use crate::server::{RpcError, Server};

/// A worktree the registry names, with what the engines need to look at it.
pub(super) struct Subject {
    pub(super) repo: RepoRecord,
    pub(super) wt: WorktreeRecord,
    /// Every worktree of the repository, for the space estimate.
    siblings: Vec<WorktreeRecord>,
    pub(super) settings: Settings,
}

impl Subject {
    pub(super) fn request(&self) -> Request<'_> {
        Request {
            repo_dir: &self.repo.primary_path,
            worktree: &self.wt.path,
            last_activity: self.wt.last_activity,
        }
    }

    /// Advisory; see [`crate::space_report::SpaceReporter::removal_estimate`].
    pub(super) fn estimate(
        &self,
        space: &crate::space_report::SpaceReporter,
        wait_left: &mut Duration,
    ) -> u64 {
        space.removal_estimate(&self.repo, &self.siblings, &self.wt, wait_left)
    }

    pub(super) fn id(&self) -> &str {
        self.wt.id.as_str()
    }

    pub(super) fn item(&self) -> Item {
        Item {
            repo_dir: self.repo.primary_path.clone(),
            worktree: self.wt.path.clone(),
            last_activity: self.wt.last_activity,
        }
    }
}

impl Server {
    pub(super) fn git_for_removal(&self) -> Git {
        match &self.removal.env.git_home {
            Some(home) => Git::new().scrubbed(home.clone()),
            None => Git::new(),
        }
    }

    pub(super) fn remover<'a>(&self, clock: &'a SystemClock, settings: Settings) -> Remover<'a> {
        remover_with(&self.removal.env, clock, settings)
    }

    pub(super) fn force_remover<'a>(
        &self,
        clock: &'a SystemClock,
        settings: Settings,
    ) -> ForceRemover<'a> {
        let remover = match &self.removal.env.git_home {
            Some(home) => ForceRemover::scrubbed(home.clone(), clock),
            None => ForceRemover::inherit(clock),
        }
        .with_settings(settings);
        match self.removal.env.idle.clone() {
            Some(f) => remover.with_idle_probe(move |p, d, pol| f(p, d, pol)),
            None => remover,
        }
    }

    /// Stops the service's own looks of `paths` and waits for the running ones to end, so
    /// a removal's idle check never sees the service's own Git (issue #541). Hold the guard
    /// until the removal is done.
    pub(super) fn hold_looks(&self, paths: &[PathBuf], deadline: Instant) -> OwnHold {
        self.removal
            .own
            .hold(paths, deadline.saturating_duration_since(Instant::now()))
    }

    /// When a removal call must stop waiting for the service's own looks: one deadline for
    /// the whole call, however many repositories it covers, so the call as a whole waits at
    /// most [`OWN_LOOK_WAIT`](super::own_looks::OWN_LOOK_WAIT).
    pub(super) fn own_look_deadline(&self) -> Instant {
        Instant::now() + self.removal.own_wait
    }

    pub(super) fn subject(&self, id: &WorktreeId) -> Result<Subject, RpcError> {
        let reg = self.registry();
        let wt = reg.worktree(id)?.ok_or_else(|| not_found(&[id.as_str()]))?;
        let repo = reg
            .repo(&wt.repo)?
            .ok_or_else(|| not_found(&[id.as_str()]))?;
        let siblings = reg.worktrees(&repo.id)?;
        let settings = Self::removal_settings(&reg, &repo)?;
        Ok(Subject {
            repo,
            wt,
            siblings,
            settings,
        })
    }
}
