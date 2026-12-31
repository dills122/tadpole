//! Repository, worktree and diagnostics handlers (backlog item 2.2b).
//!
//! Built on the registry (2.1), enrollment (2.3) and the marker file (`crate::marker`).
//! Nothing here deletes or prunes anything on disk or in the registry because a path is
//! missing; `repos.remove` only deregisters.
//!
//! **Values the daemon does not know yet are reported as unknown, never guessed.** Local
//! changes, merge status and the file counts of `worktrees.inspect` are `unknown` or
//! `null`. The `needs_review` and `ready_to_remove` counts of `repos.list` come from the same
//! look at each worktree that `worktrees.list` and `cleanup.candidates` take
//! (`removal/look_requests.rs`, [`Server::review_counts`]). Space fields come
//! from `crate::space_report` (item 4.1): measured from the volume, cached, bounded; a
//! worktree that cannot be measured is encoded as documented there, never as a plain 0.
//! **Neither the look nor the space scan is waited for** by `worktrees.list` and
//! `repos.list`: both answer from what is known (a first call waits about a second for the
//! first looks, then shows rows as not looked at yet), refresh in the background one
//! worktree or repository at a time, and announce changes with `events.worktreeChanged`.
//! `diagnostics.status` reports `launchers` and `delegations` from the shim spool, which
//! the daemon's spool watcher reads every second (`live.rs`).
//!
//! **Marker ordering.** Pausing and removing write the `paused` marker first and change
//! the registry second, so a failure between the two leaves the shim on plain Git (the
//! safe side). Enrolling and resuming change the registry first and write `enabled`
//! second, for the same reason. A marker that cannot be written is an `internal_error`
//! that says so; calling the same method again repairs it.

mod attention;
mod coverage;
mod diagnostics;
mod membership;
mod rows;
mod view;
mod volumes;
mod worktrees;

pub(super) use super::clock::{now_secs, rfc3339};
pub(super) use attention::{refresh_attention, Attention};
pub(super) use rows::{worktree_value, RowSettings};
pub(super) use volumes::free_bytes_of;
#[cfg(test)]
pub(super) use volumes::FreeFn;

// Children name these through `super`, as they did when they were this file.
use super::{removal, Hub, API_VERSION};

/// The methods item 2.2b wires, for tests that tell them from the rest.
#[cfg(test)]
pub(super) const WIRED_2_2B: [&str; 8] = [
    "repos.list",
    "repos.enroll",
    "repos.pause",
    "repos.resume",
    "repos.remove",
    "worktrees.list",
    "worktrees.inspect",
    "diagnostics.status",
];
