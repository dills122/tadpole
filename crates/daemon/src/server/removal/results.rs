use std::path::Path;

use serde_json::{json, Map, Value};

use super::classification::removal_reason;
use crate::registry::{RepoRecord, WorktreeId};
use crate::remove;
use crate::server::{id_with_prefix, ErrorKind, RpcError};

// ---------------------------------------------------------------------------
// Params and errors
// ---------------------------------------------------------------------------

pub(super) fn worktree_id_of(v: Option<&Value>, field: &str) -> Result<WorktreeId, RpcError> {
    match v {
        Some(Value::String(s)) if id_with_prefix(s, "wt_") => Ok(WorktreeId::new(s.clone())),
        _ => Err(RpcError::invalid_params(field, "Needs a worktree id.")),
    }
}

pub(super) fn dry_run_of(params: &Map<String, Value>) -> Result<bool, RpcError> {
    match params.get("dry_run") {
        None => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(RpcError::invalid_params(
            "dry_run",
            "Must be true or false.",
        )),
    }
}

pub(super) fn with_ids(e: RpcError, ids: &[&str]) -> RpcError {
    e.with_details(json!({ "worktree_ids": ids }))
}

pub(super) fn protected(id: &str, message: &str) -> RpcError {
    with_ids(RpcError::new(ErrorKind::Protected, message), &[id])
}

pub(super) fn changed(id: &str) -> RpcError {
    with_ids(
        RpcError::new(
            ErrorKind::Changed,
            "The worktree changed since it was reviewed. Review it again.",
        ),
        &[id],
    )
}

pub(super) fn not_found(ids: &[&str]) -> RpcError {
    RpcError::new(ErrorKind::WorktreeNotFound, "The worktree id is unknown.")
        .with_details(json!({ "worktree_ids": ids, "field": "worktree_id" }))
}

/// An id the registry does not hold, for the cleanup methods, which do not declare
/// `worktree_not_found`: a bad parameter.
pub(super) fn unknown_id(field: &str, ids: &[&str]) -> RpcError {
    RpcError::new(ErrorKind::InvalidParams, "The worktree id is unknown.")
        .with_details(json!({ "field": field, "worktree_ids": ids }))
}

pub(super) fn git_unreadable() -> RpcError {
    RpcError::new(
        ErrorKind::InternalError,
        "Git could not list the repository's worktrees.",
    )
}

/// The wire reason of a removal that reached Git and did not finish (issue #528). `git_refused`
/// only when Git still lists the worktree and did not begin deleting it; anything else
/// (stopped part-way, an outcome that could not be read) is `error`.
pub(super) fn failed_reason(still_registered: Option<bool>, partly_removed: bool) -> &'static str {
    if !partly_removed && still_registered == Some(true) {
        "git_refused"
    } else {
        "error"
    }
}

/// The same result with a measured figure: the drop in disk use seen as a rise in the
/// volume's free bytes across the removal. `None` stays `null` (not measured).
pub(super) fn with_measured(mut result: Value, measured: Option<u64>) -> Value {
    result["measured_reclaimed_bytes"] = json!(measured);
    result
}

/// Free bytes on the volume of `repo` now, for a before-and-after reading.
pub(super) fn free_now(repo: &RepoRecord) -> Option<u64> {
    super::repos::free_bytes_of(&repo.primary_path)
}

/// The rise in free bytes between two readings (never negative), when both exist.
pub(super) fn rise(before: Option<u64>, after: Option<u64>) -> Option<u64> {
    Some(after?.saturating_sub(before?))
}

pub(super) fn result_value(
    id: &str,
    path: &Path,
    status: &str,
    reason: Option<&str>,
    estimated: u64,
) -> Value {
    json!({
        "worktree_id": id,
        "path": path.to_string_lossy(),
        "status": status,
        "reason": reason,
        "estimated_bytes": estimated,
        "measured_reclaimed_bytes": null,
        "pending_free_bytes": 0,
    })
}

/// How a normal-removal refusal reads on the wire: an error or a `skipped`/`failed`
/// result with its reason.
pub(super) fn refusal(
    id: &str,
    refused: &remove::Refused,
) -> Result<(&'static str, &'static str), RpcError> {
    match refused {
        remove::Refused::NotReady(c) if c.protection.is_some() => Err(protected(
            id,
            "The main checkout and locked worktrees cannot be removed.",
        )),
        remove::Refused::NotReady(c) => Ok(("skipped", removal_reason(c))),
        remove::Refused::NotRegistered => Ok(("skipped", "unavailable")),
        remove::Refused::ListFailed(_) => Ok(("failed", "error")),
    }
}
