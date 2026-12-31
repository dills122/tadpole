//! The attention list: what is on it, the list last published, and the event when it changes.
//!
//! The order of its locks is at [`refresh_attention`]. [`attention_inputs`] runs with the
//! registry locked and reads the disk too: when a missed worktree was created, and whether
//! state under the old name is still there.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use serde_json::{json, Value};
use tadpole_core::types::Coverage;

use super::coverage::reported_coverage;
use super::volumes::{volumes_of, FreeFn};
use crate::enroll::{reach, Reach};
use crate::install_epoch;
use crate::registry::{Availability, Registry, RepoRecord, WorktreeId};
use crate::server::error::RpcError;
use crate::server::events::Topic;
use crate::server::{lock, Server};
use crate::space_policy::Policy;

/// What the attention list needs from the registry: a repository and the worktrees whose
/// coverage was missed. Read under the registry lock; [`attention_items`] then needs no lock.
struct AttentionInput {
    repo: RepoRecord,
    missed: Vec<WorktreeId>,
    /// Old-name state is still present next to (or instead of) the new one: the daemon's
    /// move could not be done safely and nothing was touched (R1 change request 7.4).
    unmoved_state: bool,
}

pub(super) struct AttentionInputs {
    repos: Vec<AttentionInput>,
    /// The stored `app.low_space` setting; its per-volume minimums are what "low" means.
    policy: Policy,
}

pub(super) fn attention_inputs(reg: &Registry) -> Result<AttentionInputs, RpcError> {
    let mut repos = Vec::new();
    for repo in reg.repos()? {
        let cutoff = install_epoch::cutoff_for(reg, &repo.id)?;
        // A worktree created before Tadpole was installed is not Tadpole's to manage; it is
        // never an attention item, even while an older build's `missed` row awaits a pass.
        // Neither is one whose directory is gone ([`reported_coverage`]).
        let missed = reg
            .worktrees(&repo.id)?
            .into_iter()
            .filter(|w| reported_coverage(w) == Coverage::Missed)
            .filter(|w| !install_epoch::is_legacy_row(&repo.common_dir, w, cutoff))
            .map(|w| w.id)
            .collect();
        let unmoved_state = crate::migrate::legacy_state_present(&repo.common_dir);
        repos.push(AttentionInput {
            repo,
            missed,
            unmoved_state,
        });
    }
    // A setting the schema does not allow cannot be read as a minimum: no volume is low.
    let policy = Policy::from_setting(reg.app_setting("low_space")?.as_ref()).unwrap_or_else(|e| {
        eprintln!("tadpoled: low space setting ignored: {}", e.0);
        Policy::default()
    });
    Ok(AttentionInputs { repos, policy })
}

/// The `attention` list of `diagnostics.status` and of `events.attentionChanged`: one
/// definition, so the event always carries what the status call would say.
///
/// `low_space`: an online volume whose free bytes are below the minimum the owner set for
/// it in `app.low_space` (warn or decline mode alike; exactly the minimum is not low, as in
/// the policy's own floor). A volume with no minimum is never low: no number was chosen
/// [S43]. A volume whose free space cannot be read is not reported.
/// `daemon_trouble`: the reconcile loop's passes keep failing ([`Attention::in_trouble`]).
pub(super) fn attention_items(inputs: &AttentionInputs, ctx: &Attention) -> Vec<Value> {
    let mut attention = Vec::new();
    for AttentionInput {
        repo,
        missed,
        unmoved_state,
    } in &inputs.repos
    {
        for id in missed {
            attention.push(json!({
                "kind": "missed_coverage", "repo_id": repo.id.as_str(),
                "worktree_id": id.as_str(), "volume_id": null,
            }));
        }
        if *unmoved_state {
            // `daemon_trouble` for this repository: the schema has no kind for "state
            // directory needs attention" and this change adds none.
            attention.push(json!({
                "kind": "daemon_trouble", "repo_id": repo.id.as_str(),
                "worktree_id": null, "volume_id": null,
            }));
        }
        if repo.availability == Availability::Moved {
            attention.push(json!({
                "kind": "repo_moved", "repo_id": repo.id.as_str(),
                "worktree_id": null, "volume_id": null,
            }));
        }
        if reach(repo) == Reach::VolumeOffline {
            attention.push(json!({
                "kind": "volume_offline", "repo_id": repo.id.as_str(),
                "worktree_id": null, "volume_id": repo.volume_key(),
            }));
        }
    }
    if inputs.policy.has_minimums() {
        let repos: Vec<RepoRecord> = inputs.repos.iter().map(|i| i.repo.clone()).collect();
        for v in volumes_of(&repos, ctx.free.as_ref()) {
            let low = match (v.online, v.free_bytes, inputs.policy.minimum_for(&v.id)) {
                (true, Some(free), Some(minimum)) => free < minimum,
                _ => false,
            };
            if low {
                attention.push(json!({
                    "kind": "low_space", "repo_id": null,
                    "worktree_id": null, "volume_id": v.id,
                }));
            }
        }
    }
    if ctx.in_trouble() {
        attention.push(trouble_item());
    }
    attention
}

fn trouble_item() -> Value {
    json!({"kind": "daemon_trouble", "repo_id": null, "worktree_id": null, "volume_id": null})
}

/// Passes in a row that must fail before the daemon says it is in trouble. One or two can
/// be a passing hiccup (a busy registry); three in a row, at the pass interval, is not.
const TROUBLE_AFTER: u32 = 3;

/// What `refresh_attention` remembers and reads besides the registry.
#[derive(Default)]
pub(in crate::server) struct Attention {
    /// The list last published (or seeded). `None` until first looked at, which counts as
    /// an empty list.
    last: Mutex<Option<Vec<Value>>>,
    /// Reconcile passes that failed since the last good one.
    failures: AtomicU32,
    /// Free bytes of a volume, if not asked of the kernel (tests).
    pub(super) free: Option<FreeFn>,
}

impl Attention {
    #[cfg(test)]
    pub(in crate::server) fn with_free(free: FreeFn) -> Self {
        Self {
            free: Some(free),
            ..Self::default()
        }
    }

    /// A reconcile pass failed.
    pub(in crate::server) fn pass_failed(&self) {
        let _ = self
            .failures
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                Some(n.saturating_add(1))
            });
    }

    /// A reconcile pass worked.
    pub(in crate::server) fn pass_succeeded(&self) {
        self.failures.store(0, Ordering::SeqCst);
    }

    fn in_trouble(&self) -> bool {
        self.failures.load(Ordering::SeqCst) >= TROUBLE_AFTER
    }
}

impl Server {
    /// Publish `events.attentionChanged` when the attention list is not what was last
    /// published (or seeded). Called after every reconcile pass and every `repos.*` change,
    /// never with the registry locked. The registry is read, then dropped, before the stat
    /// that finds an offline volume. A poll of `diagnostics.status` never calls it.
    pub(in crate::server) fn refresh_attention(&self) {
        refresh_attention(&self.registry, &self.hub, &self.attention, true);
    }

    /// Record the attention list as it is, without telling anyone. Run when the live parts
    /// start, so the first pass is compared with startup, not with an empty list.
    pub(in crate::server) fn seed_attention(&self) {
        refresh_attention(&self.registry, &self.hub, &self.attention, false);
    }
}

/// Compare the attention list with the one last recorded, record it, and (unless
/// `publish` is false, which is how it is seeded) publish `events.attentionChanged` with
/// the current items when they differ. A list never looked at counts as empty.
///
/// `ctx.last` is held across the read and the publish, so two refreshes cannot publish out
/// of order. The registry is locked only to read, and never by a caller that is waiting
/// for `ctx.last`, so the order is always `last` first, then the registry or the hub.
pub(in crate::server) fn refresh_attention(
    registry: &Mutex<Registry>,
    hub: &Mutex<super::Hub>,
    ctx: &Attention,
    publish: bool,
) {
    let mut last = lock(&ctx.last);
    let inputs = {
        let reg = lock(registry);
        attention_inputs(&reg)
    };
    let items = match inputs {
        // The stat that finds an offline volume or a low one runs with the registry unlocked.
        Ok(inputs) => attention_items(&inputs, ctx),
        // A registry that cannot be read says nothing about coverage, so no "all clear" is
        // published from it. If passes have kept failing, that is itself the news.
        Err(e) if ctx.in_trouble() => {
            eprintln!("tadpoled: attention list unavailable: {}", e.message);
            vec![trouble_item()]
        }
        Err(e) => {
            eprintln!("tadpoled: attention list unavailable: {}", e.message);
            return;
        }
    };
    let changed = last
        .as_ref()
        .map_or(!items.is_empty(), |before| *before != items);
    *last = Some(items.clone());
    if publish && changed {
        lock(hub).publish(
            Topic::Attention,
            "events.attentionChanged",
            &json!({ "attention": items }),
        );
    }
}
