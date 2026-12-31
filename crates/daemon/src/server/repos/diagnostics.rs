//! Answers `diagnostics.status`. The attention list in it is the one `events.attentionChanged`
//! carries, but asking for the status neither records nor publishes it.

use std::time::UNIX_EPOCH;

use serde_json::{json, Value};

use super::attention::{attention_inputs, attention_items};
use super::coverage::{reported_coverage, CoverageCounts};
use super::volumes::{volumes_of, VolumeInfo};
use crate::server::call::{unknown_keys, Call, Reply};
use crate::server::clock::{now_secs, rfc3339};
use crate::server::error::RpcError;
use crate::server::Server;

impl Server {
    // ---- diagnostics.status -------------------------------------------------

    pub(in crate::server) fn diagnostics_status(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &[], "")?;
        let now = now_secs();
        let started = self
            .started
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
        let reg = self.registry();
        let schema_version = reg.schema_version()?;
        let repos = reg.repos()?;
        let mut counts = CoverageCounts::default();
        for repo in &repos {
            for w in reg.worktrees(&repo.id)? {
                counts.add(reported_coverage(&w));
            }
        }
        let attention = attention_items(&attention_inputs(&reg)?, &self.attention);
        let volumes: Vec<Value> = volumes_of(&repos, self.attention.free.as_ref())
            .iter()
            .map(VolumeInfo::to_value)
            .collect();
        let (launchers, delegations) = self.observed_values(now);
        Ok(Reply::ok(json!({
            "api_version": super::API_VERSION,
            "daemon": {
                "version": env!("CARGO_PKG_VERSION"),
                "pid": std::process::id(),
                "started_at": rfc3339(started),
                "uptime_seconds": (now - started).max(0),
            },
            "socket_path": self.socket_path.to_string_lossy(),
            "registry": { "state": "ok", "schema_version": schema_version },
            "volumes": volumes,
            "counts": {
                "repos": repos.len(),
                "worktrees": counts.worktrees,
                "managed": counts.managed,
                "pending": counts.pending,
                "missed": counts.missed,
                "unmanaged": counts.unmanaged,
                "unknown": counts.unknown,
            },
            // From the shim spool (live.rs). Empty until the daemon reads it.
            "launchers": launchers,
            "delegations": delegations,
            "attention": attention,
        })))
    }
}
