//! Answers `cleanup.remove`: removes only the entries a dry run offered, a repository at a time.
//!
//! The order of the steps is what makes it safe:
//!
//! - The hold on the service's own looks is taken before a repository's worktrees are read and
//!   lives until its turn is over. One deadline covers the whole call.
//! - `drained` is checked before the kept entries are taken: a repository whose looks did not
//!   end in time is skipped and keeps its offer for another try.
//! - Each kept entry is used up as it is looked up. A worktree with none is looked at only to
//!   say why it is skipped.
//!
//! `measured_reclaimed_bytes` is one figure for the whole call; `0` also stands for "not
//! measured", when the volume cannot be asked.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tadpole_core::classify::activity::SystemClock;

use super::classification::removal_reason;
use super::results::{
    dry_run_of, failed_reason, free_now, refusal, result_value, rise, unknown_id, worktree_id_of,
};
use super::subject::Subject;
use crate::cleanup::{Cleaner, Item, Offer, SkipReason};
use crate::registry::WorktreeId;
use crate::remove;
use crate::server::{lock, unknown_keys, Call, ErrorKind, Reply, RpcError, Server};

impl Server {
    pub(in crate::server) fn cleanup_remove(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &["worktree_ids", "dry_run"], "")?;
        let dry_run = dry_run_of(call.params)?;
        let list = call
            .params
            .get("worktree_ids")
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty())
            .ok_or_else(|| RpcError::invalid_params("worktree_ids", "Give at least one id."))?;
        let mut ids: Vec<WorktreeId> = Vec::new();
        for v in list {
            let id = worktree_id_of(Some(v), "worktree_ids")?;
            if ids.contains(&id) {
                return Err(RpcError::invalid_params(
                    "worktree_ids",
                    "Ids must be unique.",
                ));
            }
            ids.push(id);
        }
        let mut subjects = Vec::new();
        let mut unknown: Vec<&str> = Vec::new();
        for id in &ids {
            match self.subject(id) {
                Ok(s) => subjects.push(s),
                Err(e) if e.kind == ErrorKind::WorktreeNotFound => unknown.push(id.as_str()),
                Err(e) => return Err(e),
            }
        }
        if !unknown.is_empty() {
            return Err(unknown_id("worktree_ids", &unknown));
        }

        let mut removed = Vec::new();
        let mut skipped = Vec::new();
        let mut failed = Vec::new();
        let mut combined = 0u64;
        let mut measured = 0u64;
        let clock = SystemClock;
        let mut by_repo: BTreeMap<String, Vec<&Subject>> = BTreeMap::new();
        for s in &subjects {
            // A paused repository or an absent volume is skipped, not looked at.
            if let Some(why) = Self::untouchable(&s.repo) {
                skipped.push(result_value(
                    s.id(),
                    &s.wt.path,
                    "skipped",
                    Some(why.reason()),
                    0,
                ));
                continue;
            }
            by_repo
                .entry(s.repo.id.as_str().to_owned())
                .or_default()
                .push(s);
        }
        // One wait budget for the whole call, shared by every repository (issue #541).
        let own_deadline = self.own_look_deadline();
        // One wait for space numbers, however many repositories (#638).
        let mut wait = self.space.estimate_budget();
        for group in by_repo.values() {
            let repo = &group[0].repo;
            // See `worktrees_remove` (issue #541). Only what is left of the call's budget.
            let paths: Vec<PathBuf> = group.iter().map(|s| s.wt.path.clone()).collect();
            let own = self.hold_looks(&paths, own_deadline);
            if !dry_run && !own.drained {
                // The service's own look did not end in time: delete nothing in this
                // repository, and keep what its dry run offered for another try.
                for s in group {
                    skipped.push(result_value(s.id(), &s.wt.path, "skipped", Some("busy"), 0));
                }
                continue;
            }
            let cleaner = Cleaner::new(self.remover(&clock, group[0].settings.clone()));
            let subject_of = |path: &Path| group.iter().find(|s| s.wt.path == path).copied();
            let skip = |s: &Subject, reason: &str| {
                result_value(s.id(), &s.wt.path, "skipped", Some(reason), 0)
            };
            let selection = if dry_run {
                let items: Vec<Item> = group.iter().map(|s| s.item()).collect();
                let offer = cleaner.offer(&items);
                for n in &offer.not_offered {
                    let Some(s) = subject_of(&n.item.worktree) else {
                        continue;
                    };
                    // A refusal that is an error elsewhere (main, locked) is a skip here:
                    // one entry never stops the others.
                    let (status, reason) =
                        refusal(s.id(), &n.why).unwrap_or(("skipped", "protected"));
                    let v = result_value(s.id(), &s.wt.path, status, Some(reason), 0);
                    if status == "failed" {
                        failed.push(v);
                    } else {
                        skipped.push(v);
                    }
                }
                // Keep what was offered: the real call removes only these entries.
                let mut kept = lock(&self.removal.kept);
                for s in group {
                    kept.forget(call.conn.id, s.id());
                }
                for o in &offer.ready {
                    if let Some(s) = subject_of(&o.item.worktree) {
                        kept.offered.insert(s.id().to_owned(), o.clone());
                        removed.push(result_value(
                            s.id(),
                            &s.wt.path,
                            "removed",
                            None,
                            s.estimate(self.space, &mut wait),
                        ));
                    }
                }
                drop(kept);
                combined += cleaner.estimate(&offer.select_all()).reclaimable_bytes;
                continue;
            } else {
                // Only entries the user was shown are removed: each is looked up in what
                // a dry run kept, and used up by this call. No entry is made now.
                let mut ready = Vec::new();
                let mut unshown: Vec<&Subject> = Vec::new();
                {
                    let mut kept = lock(&self.removal.kept);
                    for s in group {
                        match kept.offered.remove(s.id()) {
                            Some(o) => ready.push(o),
                            None => unshown.push(s),
                        }
                    }
                }
                // A read-only look says why an entry that was not shown is skipped:
                // what blocks it, else `changed`. It is never removed.
                let items: Vec<Item> = unshown.iter().map(|s| s.item()).collect();
                let looked = cleaner.offer(&items);
                for s in &unshown {
                    let reason = looked
                        .not_offered
                        .iter()
                        .find(|n| n.item.worktree == s.wt.path)
                        .and_then(|n| refusal(s.id(), &n.why).ok())
                        .map_or("changed", |(_, reason)| reason);
                    skipped.push(skip(s, reason));
                }
                Offer {
                    ready,
                    not_offered: Vec::new(),
                }
                .select_all()
            };
            combined += cleaner.estimate(&selection).reclaimable_bytes;
            // Activity is read again now, not taken from the offer.
            let free_before = free_now(repo);
            let report = cleaner.run(&selection, |path| {
                let reg = lock(&self.registry);
                reg.worktrees(&repo.id)
                    .ok()?
                    .into_iter()
                    .find(|w| w.path == path)
                    .and_then(|w| w.last_activity)
            });
            // By the registry's path, as skipped and failed items are: Git's spelling of
            // the same place may differ (issue #531 F7).
            for r in &report.removed {
                if let Some(s) = subject_of(&r.path) {
                    removed.push(result_value(
                        s.id(),
                        &s.wt.path,
                        "removed",
                        None,
                        s.estimate(self.space, &mut wait),
                    ));
                }
            }
            for k in &report.skipped {
                if let Some(s) = subject_of(&k.path) {
                    let reason = match &k.why {
                        SkipReason::Refused(remove::Refused::NotReady(c)) => removal_reason(c),
                        SkipReason::Refused(remove::Refused::NotRegistered) => "unavailable",
                        SkipReason::Refused(remove::Refused::ListFailed(_)) => "error",
                        SkipReason::Withdrawn(_) => "changed",
                        SkipReason::NotJournaled(_) => "error",
                    };
                    skipped.push(skip(s, reason));
                }
            }
            for f in &report.failed {
                if let Some(s) = subject_of(&f.path) {
                    failed.push(result_value(
                        s.id(),
                        &s.wt.path,
                        "failed",
                        Some(failed_reason(f.still_registered, f.partly_removed)),
                        0,
                    ));
                }
            }
            // The total is the rise in the volume's free bytes across the run: measured,
            // not summed from estimates, and not attributable to one worktree (each item
            // stays `null`). If the volume cannot be asked, the schema (an integer) leaves
            // only 0, which the module docs name as "not measured".
            measured += rise(free_before, free_now(repo)).unwrap_or(0);
            self.hint_repo(&repo.id);
        }
        Ok(Reply::ok(json!({
            "dry_run": dry_run,
            "removed": removed,
            "skipped": skipped,
            "failed": failed,
            "combined_estimate_bytes": combined,
            "measured_reclaimed_bytes": measured,
        })))
    }
}
