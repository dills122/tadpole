//! Coverage as the API says it. The rows, the counts and the attention list all take it from
//! [`reported_coverage`], so a worktree whose directory is gone is a miss in none of them (#257).

use serde_json::{json, Value};
use tadpole_core::types::{Coverage, PendingReason};

use crate::registry::{Presence, WorktreeRecord};

fn pending_text(r: PendingReason) -> &'static str {
    match r {
        PendingReason::WriterActive => "busy_process",
        PendingReason::Settling | PendingReason::OperationInProgress => "awaiting_settle",
        PendingReason::IdleUnknown => "permission_unknown",
    }
}

pub(super) fn coverage_value(c: Coverage) -> Value {
    let (state, reason) = match c {
        Coverage::Managed => ("managed", Value::Null),
        Coverage::Pending { reason } => ("pending", json!(pending_text(reason))),
        Coverage::Missed => ("missed", Value::Null),
        Coverage::Unmanaged => ("unmanaged", Value::Null),
        Coverage::Unknown => ("unknown", Value::Null),
    };
    json!({ "state": state, "reason": reason })
}

/// The coverage the daemon reports for a row. A worktree whose directory is gone cannot
/// have been missed by Tadpole and there is nothing left for anyone to fix, so it is
/// reported as `unmanaged`, not `missed`: it is not counted as a miss and is no attention
/// item (#257). The row itself still says `presence: missing`, and the stored value is
/// kept, so a directory that comes back is a miss again. A row on an offline volume has
/// presence `volume_offline`, not `missing`, and is left as it is.
pub(super) fn reported_coverage(w: &WorktreeRecord) -> Coverage {
    if w.presence == Presence::Missing && w.coverage == Coverage::Missed {
        Coverage::Unmanaged
    } else {
        w.coverage
    }
}

#[derive(Default)]
pub(super) struct CoverageCounts {
    pub(super) worktrees: u64,
    pub(super) managed: u64,
    pub(super) pending: u64,
    pub(super) missed: u64,
    pub(super) unmanaged: u64,
    pub(super) unknown: u64,
}

impl CoverageCounts {
    pub(super) fn add(&mut self, c: Coverage) {
        self.worktrees += 1;
        match c {
            Coverage::Managed => self.managed += 1,
            Coverage::Pending { .. } => self.pending += 1,
            Coverage::Missed => self.missed += 1,
            Coverage::Unmanaged => self.unmanaged += 1,
            Coverage::Unknown => self.unknown += 1,
        }
    }
}
