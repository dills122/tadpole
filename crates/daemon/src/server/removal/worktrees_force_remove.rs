//! Answers `worktrees.forceRemove`: removes only what was reviewed on the same connection, under
//! the path the user typed.
//!
//! The order of the steps is what makes it safe:
//!
//! - The hold on the service's own looks is taken before the worktree is read and lives until
//!   the reply is made.
//! - A call that stops before it uses the kept review leaves it for another try. That is so for a
//!   paused repository or one on an absent volume, for a wrong typed path, and when the service's
//!   own look did not end in time (`drained`).
//! - From there the review is used up, whatever happens. A worktree that another process is using
//!   is answered `busy` too, but only after that: it needs a new review.
//! - With no kept review, a fresh one only says why the worktree is skipped. It is never
//!   confirmed.

use serde_json::{json, Value};
use tadpole_core::classify::activity::SystemClock;
use tadpole_core::classify::groups::Reason;

use super::results::{
    failed_reason, free_now, result_value, rise, with_ids, with_measured, worktree_id_of,
};
use crate::force::{self, ForceConfirmation};
use crate::server::{lock, unknown_keys, Call, ErrorKind, Reply, RpcError, Server};

/// A force refusal is always a result, never an error: `worktrees.forceRemove` declares
/// only `confirmation_mismatch`, and `RemovalReason` has the words for the rest.
fn force_refusal(refused: &force::Refused) -> (&'static str, &'static str) {
    match refused {
        force::Refused::Blocked(reasons) => {
            if reasons
                .iter()
                .any(|r| matches!(r, Reason::MainCheckout | Reason::Locked))
            {
                ("skipped", "protected")
            } else if reasons.iter().any(|r| matches!(r, Reason::InUse(_))) {
                ("skipped", "busy")
            } else {
                ("skipped", "unavailable")
            }
        }
        force::Refused::NotRegistered => ("skipped", "unavailable"),
        // Normal removal would work now: the worktree is no longer what was reviewed.
        force::Refused::NotNeeded => ("skipped", "changed"),
        force::Refused::ListFailed(_) | force::Refused::StateUnreadable(_) => ("failed", "error"),
    }
}

impl Server {
    pub(in crate::server) fn forget_reviews(&self, conn: &super::Conn) {
        let mut kept = lock(&self.removal.kept);
        kept.force.retain(|(shown_to, _), _| *shown_to != conn.id);
    }

    pub(in crate::server) fn worktrees_force_remove(
        &self,
        call: &Call<'_>,
    ) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &["worktree_id", "confirm_path"], "")?;
        let id = worktree_id_of(call.params.get("worktree_id"), "worktree_id")?;
        let typed = match call.params.get("confirm_path") {
            Some(Value::String(p)) if p.starts_with('/') => p.clone(),
            _ => {
                return Err(RpcError::invalid_params(
                    "confirm_path",
                    "Needs the absolute path of the worktree.",
                ))
            }
        };
        // No such worktree: the typed path cannot match one.
        let s = self.subject(&id).map_err(|e| {
            if e.kind == ErrorKind::WorktreeNotFound {
                with_ids(
                    RpcError::new(
                        ErrorKind::ConfirmationMismatch,
                        "No such worktree. Nothing was deleted.",
                    ),
                    &[id.as_str()],
                )
            } else {
                e
            }
        })?;
        let clock = SystemClock;
        let forcer = self.force_remover(&clock, s.settings.clone());
        let req = s.request();
        let estimate = s.estimate(self.space, &mut self.space.estimate_budget());
        let skipped = |status: &str, reason: &str| {
            Reply::ok(json!({
                "result": result_value(s.id(), &s.wt.path, status, Some(reason), 0),
            }))
        };

        if let Some(why) = Self::untouchable(&s.repo) {
            return Ok(skipped("skipped", why.reason()));
        }
        // See `worktrees_remove` (issue #541).
        let own = self.hold_looks(std::slice::from_ref(&s.wt.path), self.own_look_deadline());
        // Only the review the user was shown can be confirmed. None kept (never
        // previewed, a restart, already used): nothing is reviewed or deleted now.
        let mismatch = || {
            // A wrong typed path leaves the review in place for another try.
            with_ids(
                RpcError::new(
                    ErrorKind::ConfirmationMismatch,
                    "The typed path does not match the worktree path. Nothing was deleted.",
                ),
                &[id.as_str()],
            )
        };
        if typed != s.wt.path.to_string_lossy() {
            return Err(mismatch());
        }
        let shown_to = (call.conn.id, id.as_str().to_owned());
        let kept = lock(&self.removal.kept).force.get(&shown_to).cloned();
        let Some(review) = kept else {
            // A read-only look says why, but it is never confirmed: the answer is
            // `changed` unless something blocks the worktree outright.
            let (status, reason) = match forcer.review(&req) {
                Err(refused) => force_refusal(&refused),
                Ok(_) => ("skipped", "changed"),
            };
            return Ok(skipped(status, reason));
        };
        let Ok(confirm) = ForceConfirmation::new(&review, &typed) else {
            return Err(mismatch());
        };
        if !own.drained {
            // The service's own look did not end in time: delete nothing, keep the review.
            return Ok(skipped("skipped", "busy"));
        }
        lock(&self.removal.kept).force.remove(&shown_to);

        let free_before = free_now(&s.repo);
        let (status, reason) = match forcer.force_remove(&req, &confirm) {
            force::Outcome::Removed(_) => ("removed", None),
            force::Outcome::Refused(r) => {
                let (st, re) = force_refusal(&r);
                (st, Some(re))
            }
            // The files are not what was reviewed. Nothing was deleted; review again.
            force::Outcome::Withdrawn(_) => ("skipped", Some("changed")),
            // Git never ran: nothing was touched (issue #531 F8).
            force::Outcome::NotJournaled { .. } => ("skipped", Some("error")),
            force::Outcome::Failed {
                still_registered, ..
            } => ("failed", Some(failed_reason(still_registered, false))),
            force::Outcome::PartlyRemoved { .. } => ("failed", Some(failed_reason(None, true))),
        };
        self.hint_repo(&s.repo.id);
        let estimated = if status == "removed" { estimate } else { 0 };
        Ok(Reply::ok(json!({
            "result": with_measured(
                result_value(s.id(), &s.wt.path, status, reason, estimated),
                if status == "removed" { rise(free_before, free_now(&s.repo)) } else { None },
            ),
        })))
    }
}
