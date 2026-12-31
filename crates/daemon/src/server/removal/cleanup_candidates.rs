//! Answers `cleanup.candidates`: the Cleanup screen's list, from the looks `worktrees.list` shows.
//! Nothing here confirms or removes anything.

use serde_json::{json, Value};
use tadpole_core::types::RepoId;

use super::classification::{apply_classification, apply_observed, apply_unchecked, cleanup_group};
use super::look::Glance;
use super::look_requests::Asking;
use crate::enroll::{reach, Reach};
use crate::registry::{Management, RepoRecord, WorktreeRecord};
use crate::server::clock::{now_secs, rfc3339};
use crate::server::repos::{worktree_value, RowSettings};
use crate::server::{id_with_prefix, unknown_keys, Call, ErrorKind, Reply, RpcError, Server};

impl Server {
    pub(in crate::server) fn cleanup_candidates(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &["repo_id", "groups"], "")?;
        let only = match call.params.get("repo_id") {
            None => None,
            Some(Value::String(s)) if id_with_prefix(s, "repo_") => Some(s.clone()),
            Some(_) => return Err(RpcError::invalid_params("repo_id", "Needs a repo id.")),
        };
        let wanted: Vec<&str> = match call.params.get("groups") {
            None => vec!["needs_review", "ready_to_remove"],
            Some(Value::Array(list)) if !list.is_empty() => {
                let mut out: Vec<&str> = Vec::new();
                for g in list {
                    match g.as_str() {
                        Some(g @ ("current" | "needs_review" | "ready_to_remove"))
                            if !out.contains(&g) =>
                        {
                            out.push(g);
                        }
                        _ => {
                            return Err(RpcError::invalid_params(
                                "groups",
                                "Groups must be unique and known.",
                            ))
                        }
                    }
                }
                out
            }
            Some(_) => {
                return Err(RpcError::invalid_params(
                    "groups",
                    "Give at least one group.",
                ))
            }
        };

        // Registry first, with the lock held only for reading.
        struct Entry {
            repo: RepoRecord,
            /// Every worktree of the repository, the main checkout included.
            all: Vec<WorktreeRecord>,
            // Index into `all`, in the registry's original order.
            rows: Vec<(usize, Value)>,
        }
        let now = now_secs();
        let mut read = Vec::new();
        let order;
        {
            let reg = self.registry();
            order = crate::space_report::read_order();
            let repos = match &only {
                None => reg.repos()?,
                Some(id) => vec![reg.repo(&RepoId::new(id.clone()))?.ok_or_else(|| {
                    RpcError::new(ErrorKind::InvalidParams, "The repository id is unknown.")
                        .with_details(json!({ "field": "repo_id", "repo_id": id }))
                })?],
            };
            for repo in repos {
                if repo.management != Management::Enabled {
                    continue;
                }
                let settings = Self::removal_settings(&reg, &repo)?;
                let all = reg.worktrees(&repo.id)?;
                // The main checkout is never a candidate.
                if all.iter().all(|w| w.admin_id.is_empty()) {
                    continue;
                }
                let shown = RowSettings::read(&reg, &repo, settings.policy)?;
                read.push((repo, shown, all));
            }
        }
        // Whether the volume is there is asked, and the rows are built, with the registry
        // free: both read the file system.
        let entries: Vec<Entry> = read
            .into_iter()
            .filter(|(repo, ..)| reach(repo) != Reach::VolumeOffline)
            .map(|(repo, shown, all)| {
                let rows = all
                    .iter()
                    .enumerate()
                    .filter(|(_, w)| !w.admin_id.is_empty())
                    .map(|(index, w)| (index, worktree_value(&repo, w, &shown, now)))
                    .collect();
                Entry { repo, all, rows }
            })
            .collect();

        // The same look `worktrees.list` shows (`Server::look`, look_requests.rs): the last one, at
        // once, however old, refreshed in the background. One budget for the whole call, so
        // a first call never waits on a scan for more than a moment; a worktree not looked
        // at yet is shown as the list shows it (`needs_review`, not selectable) and the
        // worker's `events.worktreeChanged` fills it in. Nothing is removed from what is
        // shown here: `cleanup.remove` re-reads everything.
        let how = self.first_look_deadline();
        let asked: Vec<Asking<'_>> = entries
            .iter()
            .map(|e| {
                let rows = e.rows.iter().map(|(index, _)| &e.all[*index]).collect();
                self.ask(&e.repo, rows, how)
            })
            .collect();
        // Every look before any space, so a scan waits for the refreshes queued above.
        let looked: Vec<Vec<Option<Glance>>> = asked.into_iter().map(|a| self.answer(a)).collect();
        let mut candidates = Vec::new();
        let mut combined = 0u64;
        for (e, looked) in entries.into_iter().zip(looked) {
            let space = self.space_snapshot(&e.repo, &e.all, order);
            for ((index, mut value), glance) in e.rows.into_iter().zip(looked) {
                let (group, selectable) = match glance {
                    Some(g) => {
                        apply_classification(
                            &mut value,
                            &g.classification,
                            g.merge.as_ref(),
                            g.taken,
                        );
                        apply_observed(&mut value, g.observed, g.taken);
                        (
                            cleanup_group(g.classification.group),
                            g.classification.selectable(),
                        )
                    }
                    None => {
                        apply_unchecked(&mut value);
                        ("needs_review", false)
                    }
                };
                if !wanted.contains(&group) {
                    continue;
                }
                value["space"] = space.value(&e.all[index]);
                if selectable {
                    // The row's own cached space figure; a worktree not measured yet
                    // counts as zero, the documented "not measured" value.
                    combined += value["space"]["estimated_reclaimable_bytes"]
                        .as_u64()
                        .unwrap_or(0);
                }
                candidates.push(json!({ "worktree": value, "selectable": selectable }));
            }
        }
        Ok(Reply::ok(json!({
            "generated_at": rfc3339(now),
            "candidates": candidates,
            "combined_estimate_bytes": combined,
        })))
    }
}
