use serde_json::{json, Value};
use tadpole_core::classify::groups::{Classification, Group, LocalItem, Protection, Reason};
use tadpole_core::classify::merge::{MergeAssessment, Note};
use tadpole_core::clone::idle::Busy;

use crate::server::repos::rfc3339;

// ---------------------------------------------------------------------------
// Classification to the wire
// ---------------------------------------------------------------------------

/// Whether a check could not run or the directory is not there.
fn is_unavailable(r: &Reason) -> bool {
    matches!(
        r,
        Reason::DirectoryMissing
            | Reason::PresenceUnknown
            | Reason::ProtectionUnknown(_)
            | Reason::IdleNotChecked
            | Reason::IdleUnknown(_)
            | Reason::ActivityUnknown(_)
            | Reason::HeadNotObserved
            | Reason::LocalDataUnknown(_)
    )
}

/// The reason a not-ready worktree is `skipped`.
pub(super) fn removal_reason(c: &Classification) -> &'static str {
    if c.reasons.iter().any(|r| matches!(r, Reason::InUse(_))) {
        "busy"
    } else if c.reasons.iter().any(is_unavailable) {
        "unavailable"
    } else {
        "protected"
    }
}

/// `blockers` of a preview: what stops removal whatever the user confirms.
pub(super) fn blockers_of(c: &Classification) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    let mut add = |b: &'static str| {
        if !out.contains(&b) {
            out.push(b);
        }
    };
    if matches!(c.protection, Some(Protection::MainCheckout)) {
        add("main");
    }
    if matches!(c.protection, Some(Protection::Locked)) {
        add("locked");
    }
    for r in &c.reasons {
        match r {
            Reason::MainCheckout => add("main"),
            Reason::Locked => add("locked"),
            Reason::InUse(Busy::RecentChange) => add("changing"),
            Reason::InUse(_) => add("busy"),
            r if is_unavailable(r) => add("unavailable"),
            _ => {}
        }
    }
    out
}

pub(super) fn cleanup_group(g: Group) -> &'static str {
    match g {
        Group::Current => "current",
        Group::ReadyToRemove => "ready_to_remove",
        // Nothing unanswered is ever offered as ready; it stays visible for review.
        Group::NeedsReview | Group::Unknown => "needs_review",
    }
}

fn cleanup_reasons(c: &Classification) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    let mut add = |s: &'static str| {
        if !out.contains(&s) {
            out.push(s);
        }
    };
    for r in &c.reasons {
        match r {
            Reason::RecentActivity { .. } => add("recently_active"),
            Reason::Inactive { .. } => add("idle_beyond_threshold"),
            Reason::IncludedInTarget => add("integration_confirmed"),
            Reason::MergeNotConfirmed => add("integration_unconfirmed"),
            Reason::MergeNotChecked | Reason::MergeUnknown(_) | Reason::HeadMoved { .. } => {
                add("integration_unknown");
            }
            Reason::LocalData(LocalItem::CommitsAtRisk) => add("commits_at_risk"),
            Reason::LocalData(_) => add("local_data"),
            Reason::IdleNotChecked | Reason::IdleUnknown(_) | Reason::ActivityUnknown(_) => {
                add("activity_unknown");
            }
            Reason::InUse(_) => add("busy"),
            Reason::DirectoryMissing
            | Reason::PresenceUnknown
            | Reason::ProtectionUnknown(_)
            | Reason::HeadNotObserved
            | Reason::LocalDataUnknown(_) => add("unavailable"),
            Reason::MainCheckout | Reason::Locked => add("protected"),
            Reason::NeverAdvanced | Reason::HistoryUnproven => add("new_branch_at_old_commit"),
            Reason::IdleChecked | Reason::BranchAdvanced => {}
        }
    }
    if c.protection.is_some() {
        add("protected");
    }
    out
}

// ---------------------------------------------------------------------------
// The list's state fields, from the same classification
// ---------------------------------------------------------------------------

/// Fills `local_changes`, `merge`, `activity` and `cleanup` of a worktree value from one
/// classification, the one `cleanup.candidates` and the removal methods use. The list and
/// the cleanup screen therefore cannot disagree.
///
/// Everything is read from the classification's reasons:
/// - `local_changes`: `changes` when tracked or untracked files were found, `clean` when
///   both checks ran and found nothing, `unknown` when a check could not run. Staged and
///   unstaged are not told apart by the engine, so both stay `null`. `ignored` is `true`
///   only for ignored files that need review (names that look like secrets), else `null`.
/// - `merge`: `included`, `not_confirmed` or `unknown`. With the assessment (the list and
///   inspect have it) the target and freshness are exact; without it the answer is marked
///   `stale`, because how fresh the target was is not known here.
/// - `activity`: `active` for use or recent activity, `idle` when quiet for the threshold
///   and the idle check agreed, otherwise `unknown`.
pub(super) fn apply_classification(
    value: &mut Value,
    c: &Classification,
    merge: Option<&MergeAssessment>,
    now: i64,
) {
    let has = |r: Reason| c.reasons.contains(&r);
    let check = |item: LocalItem| {
        if has(Reason::LocalData(item)) {
            Some(true)
        } else if has(Reason::LocalDataUnknown(item)) {
            None
        } else {
            Some(false)
        }
    };
    let (tracked, untracked) = (
        check(LocalItem::TrackedChanges),
        check(LocalItem::Untracked),
    );
    let state = if tracked == Some(true) || untracked == Some(true) {
        "changes"
    } else if tracked.is_none() || untracked.is_none() {
        "unknown"
    } else {
        "clean"
    };
    value["local_changes"] = json!({
        "state": state,
        "staged": null,
        "unstaged": null,
        "untracked": untracked,
        "ignored": (check(LocalItem::Ignored) == Some(true)).then_some(true),
    });

    let merge_state = if has(Reason::IncludedInTarget) {
        "included"
    } else if has(Reason::MergeNotConfirmed) {
        "not_confirmed"
    } else {
        "unknown"
    };
    let target = merge
        .and_then(|m| m.target.as_ref())
        .map_or_else(|| value["merge"]["target"].clone(), |t| json!(t.reference));
    let stale = merge_state == "unknown"
        || merge.is_none_or(|m| {
            m.notes
                .iter()
                .any(|n| matches!(n, Note::StaleTarget { .. } | Note::FreshnessUnknown))
        });
    value["merge"] = json!({
        "state": merge_state,
        "target": target,
        "checked_at": (merge_state != "unknown").then(|| rfc3339(now)),
        "stale": stale,
    });

    let idle_unanswered = c
        .reasons
        .iter()
        .any(|r| matches!(r, Reason::IdleNotChecked | Reason::IdleUnknown(_)));
    let in_use = c.reasons.iter().any(|r| matches!(r, Reason::InUse(_)));
    let recent = c.reasons.iter().find_map(|r| match r {
        Reason::RecentActivity { days, .. } => Some(*days),
        _ => None,
    });
    let quiet = c.reasons.iter().find_map(|r| match r {
        Reason::Inactive { days, .. } => Some(*days),
        _ => None,
    });
    let (activity_state, days) = match (in_use, recent, quiet) {
        (true, _, _) => ("active", None),
        (_, Some(d), _) => ("active", Some(d)),
        (_, _, Some(d)) if !idle_unanswered => ("idle", Some(d)),
        _ => ("unknown", None),
    };
    value["activity"]["state"] = json!(activity_state);
    value["activity"]["inactive_days"] = json!(days);

    value["cleanup"] = json!({ "group": cleanup_group(c.group), "reasons": cleanup_reasons(c) });
}

/// Shows what the worktree's own history and files said about its last activity, when the
/// registry has no time: `last_observed`, and `inactive_days` where the state is `unknown`
/// (a time only they gave is never called `active`). Never changes the state.
pub(super) fn apply_observed(value: &mut Value, observed: Option<i64>, now: i64) {
    let Some(at) = observed else { return };
    if value["activity"]["last_observed"].is_null() {
        value["activity"]["last_observed"] = json!(rfc3339(at));
    }
    if value["activity"]["state"] == "unknown" && value["activity"]["inactive_days"].is_null() {
        value["activity"]["inactive_days"] = json!((now - at).max(0) / 86_400);
    }
}

/// What the list says about a worktree nobody could look at: the service does not touch a
/// paused repository or one on an absent volume, and Git may not list the path. Never
/// `current`, which would read as healthy; the main checkout is protected whatever Git says.
pub(super) fn apply_unchecked(value: &mut Value) {
    let main = value["kind"] == "main";
    value["cleanup"] = if main {
        json!({ "group": "current", "reasons": ["protected"] })
    } else {
        json!({ "group": "needs_review", "reasons": ["unavailable"] })
    };
}
