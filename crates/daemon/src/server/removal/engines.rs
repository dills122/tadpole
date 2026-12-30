//! How, if at all, an engine may run on a repository: the environment it gets, the settings that
//! apply, and whether the service may touch the repository.
//!
//! Nothing here reads [`RemovalState`](super::RemovalState), which holds the environment; what
//! needs it (the engines of one call) is in [`subject`](super::subject).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tadpole_core::classify::activity::{InactivityPolicy, SystemClock};
use tadpole_core::classify::merge::TargetSpec;
use tadpole_core::clone::idle::{Idle, IdlePolicy};

use crate::enroll::{reach, Reach};
use crate::registry::{Management, Registry, RepoRecord};
use crate::remove::{Remover, Settings};
use crate::server::{RpcError, Server};

/// A replacement for the idle detector. Tests give a deterministic one.
pub type IdleFn = Arc<dyn Fn(&Path, Duration, IdlePolicy) -> Idle + Send + Sync>;

/// How the removal engines run. The default is the daemon's own: the caller's Git
/// environment and the real idle detector.
#[derive(Clone, Default)]
pub struct RemovalEnv {
    /// Run Git with a scrubbed environment and this `HOME`. For tests.
    pub git_home: Option<PathBuf>,
    /// Replace the idle detector for a batch of previews or a test.
    pub idle: Option<IdleFn>,
}

/// Why the service will not look at a repository's worktrees.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Untouchable {
    Paused,
    Offline,
}

impl Untouchable {
    /// The `skipped` reason on the wire.
    pub(super) fn reason(self) -> &'static str {
        match self {
            Self::Paused => "protected",
            Self::Offline => "unavailable",
        }
    }
}

pub(super) fn remover_with<'a>(
    env: &RemovalEnv,
    clock: &'a SystemClock,
    settings: Settings,
) -> Remover<'a> {
    let remover = match &env.git_home {
        Some(home) => Remover::scrubbed(home.clone(), clock),
        None => Remover::inherit(clock),
    }
    .with_settings(settings);
    match env.idle.clone() {
        Some(f) => remover.with_idle_probe(move |p, d, pol| f(p, d, pol)),
        None => remover,
    }
}

impl Server {
    /// The repository's settings as the engines take them.
    pub(in crate::server) fn removal_settings(
        reg: &Registry,
        repo: &RepoRecord,
    ) -> Result<Settings, RpcError> {
        let days = reg.resolve_setting(Some(&repo.id), "inactivity_days")?;
        let policy = InactivityPolicy::from_settings(
            days.app_default.and_then(|v| v.as_i64()),
            days.repo_override.and_then(|v| v.as_i64()),
        );
        let target = reg
            .resolve_setting(Some(&repo.id), "merge_target")?
            .repo_override
            .and_then(|v| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned))
            .map_or(TargetSpec::Auto, TargetSpec::Ref);
        Ok(Settings {
            policy,
            target,
            // What the daemon adds to the engine's defaults: activity read from the
            // worktree itself, and squash or rebase merges recognised by a gone upstream.
            // Both only matter to what is offered; every removal re-reads them.
            observe_activity: true,
            gone_upstream_evidence: true,
            // Owner decision 2026-12-08: the relaxed idle policy, only for a worktree that
            // passes every other gate (see `Settings::lenient_idle_when_ready`).
            lenient_idle_when_ready: true,
            ..Settings::default()
        })
    }

    /// The service does not touch a paused repository or one on an absent volume.
    pub(super) fn untouchable(repo: &RepoRecord) -> Option<Untouchable> {
        if repo.management != Management::Enabled {
            Some(Untouchable::Paused)
        } else if reach(repo) == Reach::VolumeOffline {
            Some(Untouchable::Offline)
        } else {
            None
        }
    }
}
