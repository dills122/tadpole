use serde_json::{json, Value};
use tadpole_core::types::RepoId;

use super::coverage::{reported_coverage, CoverageCounts};
use super::rows::repo_setting;
use super::volumes::{volumes_of, VolumeInfo};
use crate::registry::{Availability, Management, Registry, RepoRecord};
use crate::server::call::{id_with_prefix, unknown_keys, Call, Reply};
use crate::server::error::RpcError;
use crate::server::Server;

// ---------------------------------------------------------------------------
// Views
// ---------------------------------------------------------------------------

fn availability_text(a: Availability) -> &'static str {
    match a {
        Availability::Available => "available",
        Availability::Moved => "moved",
        Availability::VolumeOffline => "volume_offline",
        Availability::Unknown => "unknown",
    }
}

fn management_text(m: Management) -> &'static str {
    match m {
        Management::Enabled => "enabled",
        Management::Paused => "paused",
    }
}

pub(super) fn repo_value(reg: &Registry, repo: &RepoRecord) -> Result<Value, RpcError> {
    let mut counts = CoverageCounts::default();
    for w in reg.worktrees(&repo.id)? {
        counts.add(reported_coverage(&w));
    }
    Ok(json!({
        "id": repo.id.as_str(),
        "display_name": repo.display_name,
        "common_dir": repo.common_dir.to_string_lossy(),
        "primary_path": repo.primary_path.to_string_lossy(),
        "volume_id": repo.volume_key(),
        "backend": repo.backend.as_str(),
        "management": management_text(repo.management),
        "availability": availability_text(repo.availability),
        "counts": {
            "worktrees": counts.worktrees,
            "managed": counts.managed,
            "pending": counts.pending,
            "missed": counts.missed,
            "unmanaged": counts.unmanaged,
            "unknown": counts.unknown,
            // Placeholders. Looking at a worktree runs Git, which never happens with the
            // registry locked, so the handlers fill these in afterwards
            // ([`Server::fill_review_counts`]).
            "needs_review": 0,
            "ready_to_remove": 0,
        },
        "merge_target": repo_setting(reg, &repo.id, "merge_target")?,
        "inactivity_days_override": repo_setting(reg, &repo.id, "inactivity_days")?,
    }))
}

/// Put a repository's counts in its view.
fn set_counts(view: &mut Value, review: u64, ready: u64) {
    view["counts"]["needs_review"] = json!(review);
    view["counts"]["ready_to_remove"] = json!(ready);
}

impl Server {
    /// Put the `needs_review` and `ready_to_remove` counts into a repository view, from the
    /// same look `worktrees.list` takes. Takes no registry lock while it looks.
    pub(super) fn fill_review_counts(&self, view: &mut Value) -> Result<(), RpcError> {
        let Some(id) = view["id"].as_str() else {
            return Ok(());
        };
        let counted = self.counted(&RepoId::new(id))?;
        let (review, ready) = counted.as_ref().map_or((0, 0), |c| {
            self.review_counts(c, self.ask_counts(c, self.first_look_deadline()))
        });
        set_counts(view, review, ready);
        Ok(())
    }

    // ---- repos.list ---------------------------------------------------------

    pub(in crate::server) fn repos_list(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &["volume_id"], "")?;
        let volume = match call.params.get("volume_id") {
            None => None,
            Some(Value::String(s)) if id_with_prefix(s, "vol_") => Some(s.clone()),
            Some(_) => return Err(RpcError::invalid_params("volume_id", "Needs a volume id.")),
        };
        let (repos, mut views) = {
            let reg = self.registry();
            let repos: Vec<RepoRecord> = reg
                .repos()?
                .into_iter()
                .filter(|r| volume.as_ref().is_none_or(|v| *v == r.volume_key()))
                .collect();
            let views = repos
                .iter()
                .map(|r| repo_value(&reg, r))
                .collect::<Result<Vec<_>, _>>()?;
            (repos, views)
        };
        // Git and the idle check run with no lock held.
        // One deadline for the whole call, however many repositories are cold, and every
        // repository is asked about before any is waited for.
        let how = self.first_look_deadline();
        let counted = repos
            .iter()
            .map(|repo| self.counted(&repo.id))
            .collect::<Result<Vec<_>, _>>()?;
        let asked: Vec<_> = counted
            .iter()
            .map(|c| c.as_ref().map(|c| self.ask_counts(c, how)))
            .collect();
        for ((view, counted), asking) in views.iter_mut().zip(&counted).zip(asked) {
            let (review, ready) = counted
                .as_ref()
                .zip(asking)
                .map_or((0, 0), |(c, a)| self.review_counts(c, a));
            set_counts(view, review, ready);
        }
        let volumes: Vec<Value> = volumes_of(&repos, self.attention.free.as_ref())
            .iter()
            .map(VolumeInfo::to_value)
            .collect();
        Ok(Reply::ok(json!({ "repos": views, "volumes": volumes })))
    }
}
