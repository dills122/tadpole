//! One look at a worktree, with what it was judged under.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tadpole_core::classify::activity::SystemClock;
use tadpole_core::classify::groups::Classification;
use tadpole_core::classify::merge::{MergeAssessment, TargetSpec};

use super::classification::{apply_classification, apply_observed, apply_unchecked};
use super::engines::{remover_with, RemovalEnv};
use super::own_looks::OwnLook;
use crate::registry::{RepoRecord, WorktreeRecord};
use crate::remove::{Request, Settings};
use crate::server::lock;

/// The settings that decide eligibility, as they apply to one repository.
#[derive(Clone, PartialEq, Eq)]
pub(in crate::server) struct Policy {
    /// The idle period that applies, whichever setting supplies it.
    inactivity_days: u32,
    target: TargetSpec,
}

impl Policy {
    pub(super) fn of(settings: &Settings) -> Self {
        Self {
            inactivity_days: settings.policy.threshold().days,
            target: settings.target.clone(),
        }
    }
}

/// What a look is judged under. A look made under anything else does not answer the
/// question asked now, however young it is (issue #969).
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Basis {
    /// The recorded activity; a change moves the classification.
    pub(super) last_activity: Option<i64>,
    pub(super) policy: Policy,
}

impl Basis {
    /// Whether this is what `w` is judged under now.
    pub(super) fn is(&self, w: &WorktreeRecord, policy: &Policy) -> bool {
        self.last_activity == w.last_activity && self.policy == *policy
    }

    pub(super) fn of(w: &WorktreeRecord, settings: &Settings) -> Self {
        Self {
            last_activity: w.last_activity,
            policy: Policy::of(settings),
        }
    }
}

/// One look at a worktree. It is shown for `GLANCE_TTL` (`state.rs`) before a request asks for a
/// new one, and kept for a day, to show meanwhile ([`store_glance`]).
#[derive(Clone)]
pub(in crate::server) struct Glance {
    pub(super) at: Instant,
    /// Wall-clock seconds of the look, shown as `merge.checked_at`.
    pub(super) taken: i64,
    /// What the look was judged under; a change makes the look unusable.
    pub(super) basis: Basis,
    pub(super) classification: Classification,
    pub(super) merge: Option<MergeAssessment>,
    /// The worktree's own last activity, when the registry had none (a hint, see
    /// [`apply_observed`]).
    pub(super) observed: Option<i64>,
}

pub(super) fn store_glance(glances: &Mutex<HashMap<PathBuf, Glance>>, path: &Path, glance: Glance) {
    let mut glances = lock(glances);
    // Keep stale looks: they are what a screen shows while the new one is made. Forget
    // only those of worktrees long gone (a day).
    glances.retain(|_, g| g.at.elapsed() < Duration::from_secs(24 * 60 * 60));
    glances.insert(path.to_path_buf(), glance);
}

/// How thorough a look is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Depth {
    /// The background look behind the lists: ignored files are checked only when they
    /// could decide readiness (issue #929; see
    /// [`Remover::deferring_ignored_check`](crate::remove::Remover::deferring_ignored_check)).
    Glance,
    /// Everything a removal preview checks (`worktrees.inspect`).
    Full,
}

/// One look at a worktree through the removal engine. Runs Git and the idle check, so the
/// look is counted as running inside the worktree (`_running`, issue #541).
pub(super) fn take_look(
    env: &RemovalEnv,
    _running: &OwnLook,
    repo: &RepoRecord,
    w: &WorktreeRecord,
    settings: &Settings,
    now: i64,
    depth: Depth,
) -> Option<Glance> {
    let clock = SystemClock;
    let remover = remover_with(env, &clock, settings.clone());
    let remover = match depth {
        Depth::Glance => remover.deferring_ignored_check(),
        Depth::Full => remover,
    };
    let request = Request {
        repo_dir: &repo.primary_path,
        worktree: &w.path,
        last_activity: w.last_activity,
    };
    let p = remover.preview(&request).ok()?;
    Some(Glance {
        at: Instant::now(),
        taken: now,
        basis: Basis::of(w, settings),
        classification: p.classification,
        merge: p.merge,
        observed: p.observed_activity,
    })
}

pub(super) fn kind_of(w: &WorktreeRecord) -> &'static str {
    if w.admin_id.is_empty() {
        "main"
    } else {
        "linked"
    }
}

/// What a client sees of a look, to tell a look that changed something from one that did
/// not (the time of the look is left out).
pub(super) fn shown(kind: &str, g: Option<&Glance>) -> Value {
    let mut v = json!({ "kind": kind, "merge": { "target": null } });
    match g {
        Some(g) => apply_classification(&mut v, &g.classification, g.merge.as_ref(), 0),
        None => apply_unchecked(&mut v),
    }
    v
}

/// Fill a row's state fields from its look.
pub(in crate::server) fn apply_look(value: &mut Value, look: Option<Glance>) {
    match look {
        Some(g) => {
            apply_classification(value, &g.classification, g.merge.as_ref(), g.taken);
            apply_observed(value, g.observed, g.taken);
        }
        None => apply_unchecked(value),
    }
}
