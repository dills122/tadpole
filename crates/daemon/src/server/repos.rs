//! Repository, worktree and diagnostics handlers (backlog item 2.2b).
//!
//! Built on the registry (2.1), enrollment (2.3) and the marker file (`crate::marker`).
//! Nothing here deletes or prunes anything on disk or in the registry because a path is
//! missing; `repos.remove` only deregisters.
//!
//! **Values the daemon does not know yet are reported as unknown, never guessed.** Local
//! changes and merge status are `unknown` until a look fills them in; the file counts in the
//! details of `worktrees.inspect` are always `null`. The `needs_review` and `ready_to_remove`
//! counts of `repos.list` come from the same look at each worktree that `worktrees.list` and
//! `cleanup.candidates` take (`removal/look_requests.rs`,
//! [`Server::review_counts`](super::Server::review_counts)). Space fields come from
//! `crate::space_report` (item 4.1): measured from the volume, cached, bounded. The API has
//! no word for "not measured" there; all zeros stand for it, as that module explains.
//!
//! **The lists never wait for a space scan, and only briefly for a look.** `worktrees.list`
//! and `repos.list` answer from what is known. Where a worktree has no look that still
//! applies, or one older than five minutes, the call waits, about a second in all, and then
//! shows the old look or "not looked at yet" (`Server::ask` has the exceptions). The rest is
//! refreshed in the background, and changes are announced with `events.worktreeChanged`.
//!
//! `diagnostics.status` reports `launchers` and `delegations` from the shim spool, which
//! the daemon's spool watcher reads every second (`live.rs`).
//!
//! # Where things are
//!
//! A module may use the ones before it in this list, never one after it (tests aside).
//!
//! - [`volumes`]: the volumes that hold repositories, and their free space.
//! - [`coverage`]: coverage as the API says it.
//! - [`rows`]: one worktree, before any look.
//! - [`attention`]: the attention list and its event.
//! - [`view`]: one repository, and `repos.list`.
//! - [`membership`]: `repos.enroll`, `repos.pause`, `repos.resume` and `repos.remove`. **The
//!   order of marker and registry is there.**
//! - [`worktrees`]: `worktrees.list` and `worktrees.inspect`.
//! - [`diagnostics`]: the answer to `diagnostics.status`.

mod attention;
mod coverage;
mod diagnostics;
mod membership;
mod rows;
mod view;
mod volumes;
mod worktrees;

#[cfg(test)]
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
