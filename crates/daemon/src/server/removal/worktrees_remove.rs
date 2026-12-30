//! Answers `worktrees.remove`: a dry run keeps what it shows, and a real call removes only that.
//!
//! The order of the steps is what makes it safe:
//!
//! - The hold on the service's own looks is taken before the worktree is read and lives until
//!   the reply is made.
//! - `drained` is checked before the kept review is taken: a call that did not get the worktree
//!   to itself deletes nothing and leaves the review for another try.
//! - A real call takes the kept review **before** its fresh look, so the review is used up
//!   whatever that look finds (issue #531 F5). What the look finds is never confirmed.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tadpole_core::classify::activity::SystemClock;
use tadpole_core::git::{Git, StatusCode, StatusEntry, StatusOptions, UntrackedMode};

use super::classification::blockers_of;
use super::engines::Untouchable;
use super::results::{
    changed, dry_run_of, failed_reason, free_now, git_unreadable, protected, refusal, result_value,
    rise, with_measured, worktree_id_of,
};
use super::subject::Subject;
use crate::force::{self, ForceReview, Risk};
use crate::remove::{self, Confirmation, Held, Preview};
use crate::server::{lock, unknown_keys, Call, ErrorKind, Reply, RpcError, Server};

/// Counts for `local_data`. All four are `null` when Git could not say.
fn local_data(git: &Git, path: &Path) -> Value {
    let status = git.status(
        path,
        StatusOptions {
            untracked: UntrackedMode::Normal,
            ignored: true,
        },
    );
    let Ok(status) = status else {
        return json!({"staged_files": null, "unstaged_files": null,
                      "untracked_files": null, "ignored_files": null});
    };
    let (mut staged, mut unstaged, mut untracked, mut ignored) = (0u64, 0u64, 0u64, 0u64);
    for e in &status.entries {
        match e {
            StatusEntry::Changed {
                index, worktree, ..
            }
            | StatusEntry::Renamed {
                index, worktree, ..
            }
            | StatusEntry::Unmerged {
                index, worktree, ..
            } => {
                staged += u64::from(*index != StatusCode::Unmodified);
                unstaged += u64::from(*worktree != StatusCode::Unmodified);
            }
            StatusEntry::Untracked { .. } => untracked += 1,
            StatusEntry::Ignored { .. } => ignored += 1,
        }
    }
    json!({"staged_files": staged, "unstaged_files": unstaged,
           "untracked_files": untracked, "ignored_files": ignored})
}

impl Server {
    fn preview_value(
        &self,
        s: &Subject,
        p: &Preview,
        review: Option<&ForceReview>,
        estimate: u64,
    ) -> Value {
        let c = &p.classification;
        // Repositories anywhere in it (force's search) and the ones that hold a normal removal
        // (every preview), absolute as the schema says.
        let mut nested: Vec<PathBuf> = review
            .into_iter()
            .flat_map(|r| &r.risks)
            .filter_map(|risk| match risk {
                Risk::NestedRepositories(paths) => Some(paths),
                _ => None,
            })
            .flatten()
            .chain(
                p.at_risk
                    .ignored_held
                    .iter()
                    .filter(|h| h.held == Held::Repository)
                    .map(|h| &h.path),
            )
            .map(|rel| p.path.join(rel))
            .collect();
        nested.sort();
        nested.dedup();
        let nested: Vec<String> = nested
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        // A branch stays after removal, so its commits are not at risk. A detached HEAD's
        // commit may be on no branch; how many is not counted, so the count is unknown. The
        // same goes for the commits of a repository inside it, a submodule's too (#1057), and
        // for ignored folders nothing has looked all through.
        let not_searched = review.is_none()
            && p.at_risk
                .ignored_held
                .iter()
                .any(|h| matches!(h.held, Held::TooLarge | Held::Unreadable));
        let commits_at_risk = if p.branch.is_some() && nested.is_empty() && !not_searched {
            json!(0)
        } else {
            Value::Null
        };
        // A clean, settled worktree is offered although the classification says otherwise
        // (an unreadable process, recent activity): nothing blocks it. The same when force's
        // own review found no hard block: the risks are shown and only force can act (the
        // plain call is still refused by the plain engine).
        let blockers = if p.clean_settled || review.is_some() {
            Vec::new()
        } else {
            blockers_of(c)
        };
        let mut local_data = local_data(&self.git_for_removal(), &p.path);
        for risk in review.iter().flat_map(|r| &r.risks) {
            if let (Risk::InAbsentSubmodules(folders), Some(listed)) =
                (risk, local_data["untracked_files"].as_u64())
            {
                // One each, as Git counts an untracked folder.
                local_data["untracked_files"] = json!(listed + folders.len() as u64);
            }
        }
        json!({
            "worktree_id": s.id(),
            "path": p.path.to_string_lossy(),
            "local_data": local_data,
            "commits_at_risk": commits_at_risk,
            "blockers": blockers,
            "nested_repositories": nested,
            "estimated_reclaimable_bytes": estimate,
        })
    }

    pub(in crate::server) fn worktrees_remove(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &["worktree_id", "dry_run"], "")?;
        let id = worktree_id_of(call.params.get("worktree_id"), "worktree_id")?;
        let dry_run = dry_run_of(call.params)?;
        // An id the registry no longer holds is a worktree that changed since the list.
        let s = self.subject(&id).map_err(|e| {
            if e.kind == ErrorKind::WorktreeNotFound {
                changed(id.as_str())
            } else {
                e
            }
        })?;
        match Self::untouchable(&s.repo) {
            Some(Untouchable::Paused) => {
                return Err(protected(id.as_str(), "The repository is paused."))
            }
            Some(Untouchable::Offline) => {
                // Nothing can be read: say so, and do not touch Git or the disk.
                let reason = (!dry_run).then_some("unavailable");
                return Ok(Reply::ok(json!({
                    "dry_run": dry_run,
                    "preview": {
                        "worktree_id": s.id(),
                        "path": s.wt.path.to_string_lossy(),
                        "local_data": {"staged_files": null, "unstaged_files": null,
                                       "untracked_files": null, "ignored_files": null},
                        "commits_at_risk": null,
                        "blockers": ["unavailable"],
                        "nested_repositories": [],
                        "estimated_reclaimable_bytes": 0,
                    },
                    "result": reason.map(|r| result_value(s.id(), &s.wt.path, "skipped", Some(r), 0)),
                })));
            }
            None => {}
        }
        // Nothing of the service's own is inside the worktree while it is checked and
        // removed (issue #541).
        let own = self.hold_looks(std::slice::from_ref(&s.wt.path), self.own_look_deadline());
        if !dry_run && !own.drained {
            // The service's own look did not end in time: delete nothing, keep the review.
            return Ok(Reply::ok(json!({
                "dry_run": false,
                "preview": {
                    "worktree_id": s.id(),
                    "path": s.wt.path.to_string_lossy(),
                    "local_data": {"staged_files": null, "unstaged_files": null,
                                   "untracked_files": null, "ignored_files": null},
                    "commits_at_risk": null,
                    "blockers": ["busy"],
                    "nested_repositories": [],
                    "estimated_reclaimable_bytes": 0,
                },
                "result": result_value(s.id(), &s.wt.path, "skipped", Some("busy"), 0),
            })));
        }
        let clock = SystemClock;
        let remover = self
            .remover(&clock, s.settings.clone())
            .with_clean_settled_exception();
        let req = s.request();
        // A real call uses up the kept confirmation whatever its outcome (module docs), so
        // it is taken before the fresh look: a call the look refuses, or one whose look
        // fails, cannot leave it behind for a later call to remove on (issue #531 F5).
        let kept = if dry_run {
            None
        } else {
            lock(&self.removal.kept).normal.remove(id.as_str())
        };

        let mut wait = self.space.estimate_budget();
        let preview = remover.preview(&req).map_err(|e| match e {
            remove::Refused::NotRegistered => changed(id.as_str()),
            _ => git_unreadable(),
        })?;

        if dry_run {
            // Keep what is shown: the confirmation if normal removal would work, else
            // the force review if force can be offered.
            let mut review = None;
            let mut unreadable = false;
            let mut kept = lock(&self.removal.kept);
            kept.forget(call.conn.id, id.as_str());
            if let Some(confirm) = Confirmation::from_preview(&preview) {
                kept.normal.insert(id.as_str().to_owned(), confirm);
            } else {
                // Force is offered whenever its own review finds no hard block. Its idle
                // check is the relaxed one (Q35, #540), so the plain preview's blockers
                // (the strict check is unknown for most worktrees on a stock Mac) do not
                // decide it. The review applies every hard block itself.
                let forcer = self.force_remover(&clock, s.settings.clone());
                match forcer.review(&req) {
                    Ok(r) => {
                        let shown_to = (call.conn.id, id.as_str().to_owned());
                        kept.force.insert(shown_to, r.clone());
                        review = Some(r);
                    }
                    Err(e) => {
                        unreadable = matches!(
                            e,
                            force::Refused::StateUnreadable(_) | force::Refused::ListFailed(_)
                        );
                    }
                }
            }
            drop(kept);
            let estimate = s.estimate(self.space, &mut wait);
            let mut shown = self.preview_value(&s, &preview, review.as_ref(), estimate);
            if unreadable {
                // What force would delete could not be read, so nothing here may say "nothing".
                shown["blockers"] = json!(["unavailable"]);
                shown["commits_at_risk"] = Value::Null;
            }
            return Ok(Reply::ok(
                json!({"dry_run": true, "preview": shown, "result": null}),
            ));
        }

        let estimate = s.estimate(self.space, &mut wait);
        let mut free_before = None;
        let (status, reason) = if preview.removable() {
            // Only what was shown is confirmed, never what is found now. The kept
            // confirmation was used up by this call above.
            let Some(confirm) = kept else {
                return Err(changed(id.as_str()));
            };
            free_before = free_now(&s.repo);
            match remover.remove(&req, &confirm) {
                remove::Outcome::Removed(_) => ("removed", ""),
                remove::Outcome::Refused(r) => refusal(id.as_str(), &r)?,
                remove::Outcome::Withdrawn(_) => return Err(changed(id.as_str())),
                // Git never ran: nothing was touched (issue #531 F8).
                remove::Outcome::NotJournaled { .. } => ("skipped", "error"),
                remove::Outcome::Failed {
                    still_registered, ..
                } => ("failed", failed_reason(still_registered, false)),
                remove::Outcome::PartlyRemoved { .. } => ("failed", failed_reason(None, true)),
            }
        } else {
            refusal(
                id.as_str(),
                &remove::Refused::NotReady(preview.classification.clone()),
            )?
        };
        self.hint_repo(&s.repo.id);
        let reason = (!reason.is_empty()).then_some(reason);
        let estimated = if status == "removed" { estimate } else { 0 };
        Ok(Reply::ok(json!({
            "dry_run": false,
            "preview": self.preview_value(&s, &preview, None, estimate),
            "result": with_measured(
                result_value(s.id(), &s.wt.path, status, reason, estimated),
                if status == "removed" { rise(free_before, free_now(&s.repo)) } else { None },
            ),
        })))
    }
}
