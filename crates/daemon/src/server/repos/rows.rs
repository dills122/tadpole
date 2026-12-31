//! One worktree as the API shows it before any look: what the registry has, and Git's lock file.
//! `worktrees.list`, `worktrees.inspect` and `cleanup.candidates` start from the same row.

use serde_json::{json, Value};
use tadpole_core::classify::activity::{
    self, ActiveReason, Activity, Clock, InactivityPolicy, Observation,
};
use tadpole_core::types::RepoId;

use super::coverage::{coverage_value, reported_coverage};
use crate::registry::{Head, Presence, Registry, RepoRecord, WorktreeRecord};
use crate::server::clock::rfc3339;
use crate::server::error::RpcError;

/// Git's all-zero object id, shown for a branch with no commit yet.
const NULL_COMMIT: &str = "0000000000000000000000000000000000000000";

fn presence_text(p: Presence) -> &'static str {
    match p {
        Presence::Present => "present",
        Presence::Missing => "missing",
        Presence::VolumeOffline => "volume_offline",
        Presence::Unknown => "unknown",
    }
}

pub(super) fn repo_setting(reg: &Registry, id: &RepoId, key: &str) -> Result<Value, RpcError> {
    Ok(reg
        .repo_settings(id)?
        .get(key)
        .cloned()
        .unwrap_or(Value::Null))
}

/// Git's lock file for a linked worktree: present when locked, its text the reason.
pub(super) fn lock_state(repo: &RepoRecord, w: &WorktreeRecord) -> (bool, Option<String>) {
    use std::io::Read;
    if w.admin_id.is_empty() {
        return (false, None);
    }
    let path = repo
        .common_dir
        .join("worktrees")
        .join(&w.admin_id)
        .join("locked");
    let Ok(file) = std::fs::File::open(&path) else {
        return (false, None);
    };
    let mut text = String::new();
    // A lock reason is a short sentence; read a bounded amount.
    let _ = file.take(4096).read_to_string(&mut text);
    let reason = text.trim();
    (true, (!reason.is_empty()).then(|| reason.to_owned()))
}

/// The instant a request was handled at, as the classifier's clock.
struct At(i64);

impl Clock for At {
    fn now_secs(&self) -> i64 {
        self.0
    }
}

/// What a repository's rows are built from besides their records. Read in the same registry
/// hold as the records, so a reply is one view of both; the rows are then built with the
/// registry free.
pub(in crate::server) struct RowSettings {
    idle: InactivityPolicy,
    /// The stored override as it is, `null` when there is none.
    pub(super) merge_target: Value,
}

impl RowSettings {
    /// `idle` is the period of `Server::removal_settings` for the same repository.
    pub(in crate::server) fn read(
        reg: &Registry,
        repo: &RepoRecord,
        idle: InactivityPolicy,
    ) -> Result<Self, RpcError> {
        Ok(Self {
            idle,
            merge_target: repo_setting(reg, &repo.id, "merge_target")?,
        })
    }
}

/// The wire `activity` of a worktree, from the core classifier (item 4.4): the
/// repository's override, else the app default, else 30 days. The idle detector is not
/// asked (it walks the directory), so this is only a placeholder until a look answers
/// (`apply_classification` in `removal/classification.rs` overwrites it). A
/// recorded time can say "used within the threshold" (`active`), but never "idle": that
/// needs the idle check. An old time stays as history (`unknown` with its day count, shown
/// as "last used N days ago"), and a worktree nobody has observed is `unknown` with no
/// count (issue #940).
fn activity_value(policy: &InactivityPolicy, w: &WorktreeRecord, now: i64) -> Value {
    let observation = Observation {
        last_activity: w.last_activity,
        idle: None,
    };
    let verdict = activity::assess(&observation, policy, &At(now));
    let (state, days) = match verdict {
        Activity::Active(ActiveReason::WithinThreshold { inactive_days, .. }) => {
            ("active", Some(inactive_days))
        }
        // Quiet by the record alone, with no idle check behind it: history, not a claim.
        Activity::Inactive { inactive_days, .. } => ("unknown", Some(inactive_days)),
        Activity::Active(ActiveReason::InUse(_)) => ("active", None),
        Activity::Unknown(_) => ("unknown", None),
    };
    json!({
        "state": state,
        "last_observed": w.last_activity.map(rfc3339),
        "inactive_days": days,
    })
}

/// One row, before any look. Reads the worktree's lock file, so the registry must not be
/// locked by the caller.
pub(in crate::server) fn worktree_value(
    repo: &RepoRecord,
    w: &WorktreeRecord,
    settings: &RowSettings,
    now: i64,
) -> Value {
    row_value(repo, w, settings, lock_state(repo, w).0, now)
}

/// [`worktree_value`] for a caller that has read the lock file already.
pub(super) fn row_value(
    repo: &RepoRecord,
    w: &WorktreeRecord,
    settings: &RowSettings,
    locked: bool,
    now: i64,
) -> Value {
    let main = w.admin_id.is_empty();
    let (branch, commit, detached) = match &w.head {
        Head::Branch { name, commit } => (Some(name.clone()), commit.clone(), false),
        Head::Detached(c) => (None, Some(c.clone()), true),
    };
    let activity = activity_value(&settings.idle, w, now);
    let mut protections = Vec::new();
    if main {
        protections.push("main");
    }
    if locked {
        protections.push("locked");
    }
    json!({
        "id": w.id.as_str(),
        "repo_id": repo.id.as_str(),
        "path": w.path.to_string_lossy(),
        "kind": if main { "main" } else { "linked" },
        "branch": branch,
        "head": commit.as_ref().map_or(NULL_COMMIT, |c| c.as_str()),
        "detached": detached,
        "presence": presence_text(w.presence),
        "coverage": coverage_value(reported_coverage(w)),
        "local_changes": {
            "state": "unknown", "staged": null, "unstaged": null,
            "untracked": null, "ignored": null,
        },
        "merge": {
            "state": "unknown", "target": settings.merge_target,
            "checked_at": null, "stale": false,
        },
        "activity": activity,
        "protections": protections,
        "cleanup": { "group": "current", "reasons": [] },
        // Filled from the repository snapshot after the request's looks are queued.
        "space": Value::Null,
    })
}
