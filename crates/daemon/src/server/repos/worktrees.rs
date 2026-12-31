//! Answers `worktrees.list` and `worktrees.inspect`, and asks for the space numbers of a
//! repository's worktrees (`cleanup.candidates` uses that too).
//!
//! Both read what the answer is judged by (the rows, the settings and the `read_order` stamp)
//! in one registry hold, and release it before they look. `worktrees.inspect` has a short hold
//! before that one, to find the lock file it then reads with the registry free. Both ask for
//! space after the looks, because a scan gives way to looks that are queued or running
//! (`Server::scan_turn`).

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tadpole_core::classify::merge::{self, MergeRequest, MergeVerdict, Note, TargetSpec};
use tadpole_core::git::Git;
use tadpole_core::types::RepoId;

use super::rows::{lock_state, row_value, worktree_value, RowSettings};
use crate::registry::{Head, Registry, RepoRecord, WorktreeId, WorktreeRecord};
use crate::server::call::{id_with_prefix, unknown_keys, Call, Reply};
use crate::server::clock::{now_secs, rfc3339};
use crate::server::error::{ErrorKind, RpcError};
use crate::server::events::Topic;
use crate::server::removal::apply_look;
use crate::server::{lock, Server};

/// The wire `merge` of one worktree, asked of Git through the core classifier (item
/// 4.3), with its exact target and freshness. Only `worktrees.inspect` calls it; the list
/// takes the merge state from the removal engine's classification instead (the same look
/// `cleanup.candidates` takes). The repository's `merge_target` setting names the target, else Git's own
/// default is detected. `stale` is true when the answer leans on a target that may be out
/// of date or never fetched.
fn merge_value(w: &WorktreeRecord, target_setting: Value, now: i64) -> Value {
    let spec = match target_setting.as_str() {
        Some(r) if !r.is_empty() => TargetSpec::Ref(r.to_owned()),
        _ => TargetSpec::Auto,
    };
    // The registry's commit is as old as the last reconcile pass, and commits and
    // checkouts raise no hint. Ask the worktree for its own HEAD, so the answer is about
    // what is checked out now. If the worktree is gone, or its HEAD is not the commit the
    // row shows (the row is about to be refreshed), nothing can be said consistently: the
    // answer is `unknown`, never a cached commit's ancestry shown as a fresh check.
    let unknown = |target: Value| json!({"state": "unknown", "target": target, "checked_at": null, "stale": true});
    if !w.path.is_dir() {
        return unknown(target_setting);
    }
    let request = MergeRequest::new(&w.path, "HEAD").with_target(spec);
    let assessment = merge::assess(&Git::new(), &request);
    let cached = match &w.head {
        Head::Branch { commit, .. } => commit.as_ref(),
        Head::Detached(c) => Some(c),
    };
    if assessment.head.as_ref() != cached {
        return unknown(
            assessment
                .target
                .map_or(target_setting, |t| Value::from(t.reference)),
        );
    }
    let stale = assessment
        .notes
        .iter()
        .any(|n| matches!(n, Note::StaleTarget { .. } | Note::FreshnessUnknown));
    let state = match assessment.verdict {
        MergeVerdict::Included => "included",
        MergeVerdict::NotConfirmed => "not_confirmed",
        MergeVerdict::Unknown => "unknown",
    };
    let target = assessment.target.map(|t| t.reference);
    json!({
        "state": state,
        "target": target.map_or(target_setting, Value::from),
        "checked_at": rfc3339(now),
        "stale": stale,
    })
}

fn worktree_details(repo: &RepoRecord, w: &WorktreeRecord) -> Value {
    let (locked, reason) = lock_state(repo, w);
    json!({
        "admin_id": w.admin_id,
        "locked": locked,
        "lock_reason": reason,
        // Not scanned yet: an empty list is "none found by this daemon so far".
        "nested_repositories": [],
        "commits_at_risk": null,
        "local_data": {
            "staged_files": null, "unstaged_files": null,
            "untracked_files": null, "ignored_files": null,
        },
    })
}

impl Server {
    /// One snapshot for all rows of this repository in the request: the last
    /// known numbers, at once, never a wait for a scan. A repository whose numbers are
    /// missing or old is scanned on a background thread (one scan at a time, one per
    /// repository, no registry lock), and when the scan is done the worktrees whose numbers
    /// changed are announced as `events.worktreeChanged` with `fields: ["space"]`.
    /// Numbers not known yet are the documented "not measured" value (space_report.rs).
    ///
    /// The scan starts once no look is queued or running ([`Server::scan_turn`]), so call
    /// this after queueing the looks of the same request.
    pub(in crate::server) fn space_snapshot(
        &self,
        repo: &RepoRecord,
        siblings: &[WorktreeRecord],
        order: u64,
    ) -> crate::space_report::Snapshot {
        self.space.snapshot_after(
            repo,
            siblings,
            order,
            self.scan_turn(),
            space_notify(&self.hub, repo),
        )
    }

    // ---- worktrees.list -----------------------------------------------------

    pub(in crate::server) fn worktrees_list(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &["repo_id"], "")?;
        let only = match call.params.get("repo_id") {
            None => None,
            Some(Value::String(s)) if id_with_prefix(s, "repo_") => Some(RepoId::new(s.clone())),
            Some(_) => return Err(RpcError::invalid_params("repo_id", "Needs a repo id.")),
        };
        let now = now_secs();
        // Registry first, and only reads of it: repositories, rows and settings as they
        // are together. Everything else runs after the lock is released.
        let mut read = Vec::new();
        let order;
        {
            let reg = self.registry();
            order = crate::space_report::read_order();
            let repos = match &only {
                None => reg.repos()?,
                Some(id) => vec![reg
                    .repo(id)?
                    .ok_or_else(|| RpcError::repo_not_found(id.as_str()))?],
            };
            for repo in repos {
                let settings = Self::removal_settings(&reg, &repo)?;
                let records = reg.worktrees(&repo.id)?;
                if records.is_empty() {
                    continue;
                }
                let shown = RowSettings::read(&reg, &repo, settings.policy)?;
                read.push((repo, records, shown));
            }
        }
        let mut values: Vec<Vec<Value>> = read
            .iter()
            .map(|(repo, records, shown)| {
                records
                    .iter()
                    .map(|w| worktree_value(repo, w, shown, now))
                    .collect()
            })
            .collect();
        // The same look `cleanup.candidates` takes, so the two screens agree.
        // One budget for the whole call: a worktree never looked at is waited for only
        // until it runs out, then shown as not looked at (the worker's event fills it in).
        let how = self.first_look_deadline();
        let asked: Vec<_> = read
            .iter()
            .map(|(repo, records, _)| self.ask(repo, records.iter().collect(), how))
            .collect();
        for (asking, values) in asked.into_iter().zip(&mut values) {
            for (value, look) in values.iter_mut().zip(self.answer(asking)) {
                apply_look(value, look);
            }
        }
        // Space last: a scan it starts waits for every look queued above, the refreshes of
        // expired ones included.
        let mut out = Vec::with_capacity(read.iter().map(|e| e.1.len()).sum());
        for ((repo, records, _), values) in read.iter().zip(values) {
            let space = self.space_snapshot(repo, records, order);
            for (w, mut value) in records.iter().zip(values) {
                value["space"] = space.value(w);
                out.push(value);
            }
        }
        Ok(Reply::ok(json!({ "worktrees": out })))
    }

    // ---- worktrees.inspect --------------------------------------------------

    pub(in crate::server) fn worktrees_inspect(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &["worktree_id"], "")?;
        let id = match call.params.get("worktree_id") {
            Some(Value::String(s)) if id_with_prefix(s, "wt_") => WorktreeId::new(s.clone()),
            _ => {
                return Err(RpcError::invalid_params(
                    "worktree_id",
                    "Needs a worktree id.",
                ))
            }
        };
        let not_found = || {
            RpcError::new(ErrorKind::WorktreeNotFound, "The worktree id is unknown.")
                .with_details(json!({ "worktree_ids": [id.as_str()], "field": "worktree_id" }))
        };
        let find = |reg: &Registry| -> Result<(WorktreeRecord, RepoRecord), RpcError> {
            let w = reg.worktree(&id)?.ok_or_else(not_found)?;
            let repo = reg.repo(&w.repo)?.ok_or_else(not_found)?;
            Ok((w, repo))
        };
        // The lock file is read first, with the registry free, so a disk that is slow to
        // answer holds up no other call. Everything the answer is judged by is read after
        // it, in one hold: what was saved while that read waited applies.
        let (w, repo) = find(&self.registry())?;
        let locked = lock_state(&repo, &w).0;
        let reg = self.registry();
        let (w, repo) = find(&reg)?;
        let now = now_secs();
        let settings = Self::removal_settings(&reg, &repo)?;
        let shown = RowSettings::read(&reg, &repo, settings.policy)?;
        let siblings = reg.worktrees(&repo.id)?;
        let order = crate::space_report::read_order();
        // Git can be slow: never ask it with the registry locked.
        drop(reg);
        let mut worktree = row_value(&repo, &w, &shown, locked, now);
        let target_setting = shown.merge_target;
        // The list's look, then the merge answer with its exact target and freshness.
        self.classify_into(
            &repo,
            &w,
            &settings,
            &mut worktree,
            now,
            super::removal::Look::Fresh,
        );
        // After the fresh look, so a scan this starts does not run alongside it.
        worktree["space"] = self.space_snapshot(&repo, &siblings, order).value(&w);
        worktree["merge"] = merge_value(&w, target_setting, now);
        Ok(Reply::ok(json!({
            "worktree": worktree,
            "details": worktree_details(&repo, &w),
        })))
    }
}

/// What a background space scan of `repo` calls when it is done: each worktree whose
/// numbers changed is announced as `events.worktreeChanged` with `fields: ["space"]`.
fn space_notify(hub: &Arc<Mutex<super::Hub>>, repo: &RepoRecord) -> crate::space_report::Notify {
    let hub = Arc::clone(hub);
    let repo_id = repo.id.clone();
    Box::new(move |ids| {
        let mut hub = lock(&hub);
        for id in ids {
            hub.publish(
                Topic::Worktrees,
                "events.worktreeChanged",
                &json!({
                    "change": "updated",
                    "repo_id": repo_id.as_str(),
                    "worktree_id": id,
                    "fields": ["space"],
                }),
            );
        }
    })
}
