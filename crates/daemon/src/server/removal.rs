//! Removal and cleanup handlers (backlog item WIRE-1).
//!
//! Wires the merged engines to the RPC methods `worktrees.remove`, `worktrees.forceRemove`,
//! `cleanup.candidates` and `cleanup.remove`. Params and results are exactly those pinned
//! in `api/schema.json`; this module adds no field and no method.
//!
//! **The engines decide.** A handler gathers ids and settings from the registry, drops the
//! registry lock, and asks the engine ([`crate::remove`], [`crate::cleanup`],
//! [`crate::force`]), which reads Git and the disk fresh. Nothing is deleted without the
//! engine's own classification, and the registry is never written here: the next reconcile
//! pass, hinted after every removal, observes the result through Git.
//!
//! # Where things are
//!
//! A module may use the ones before it in this list, never one after it (tests aside). Most
//! calls between them go through `impl Server` blocks, which no `use` line shows, so check
//! this list too.
//!
//! - [`classification`]: puts a classification in the words of the API.
//! - [`results`]: the parameters, errors and result rows the methods share.
//! - [`engines`]: how, if at all, an engine may run on a repository.
//! - [`own_looks`]: keeps the service's own looks out of a worktree being removed.
//! - [`look`]: one look at a worktree, with what it was judged under.
//! - [`look_queue`]: which looks wait, in what order.
//! - [`state`]: what is kept between calls. **The lock order is written there.**
//! - [`look_worker`]: queues, makes and drops the background looks.
//! - [`look_requests`]: answers a request from the kept looks.
//! - [`subject`]: readies one named worktree for an engine.
//! - [`worktrees_remove`], [`worktrees_force_remove`], [`cleanup_candidates`] and
//!   [`cleanup_remove`]: one method each. The three that remove explain the order of their steps.
//!
//! The looks ([`own_looks`], [`look`], [`look_queue`], [`look_worker`], [`look_requests`])
//! delete nothing, and the repository list, the settings, the live loop and the space scans
//! use them too. They are here because [`RemovalState`] holds the state of both. A later step
//! could split it, move them to `server/looks/`, and give the queue methods for what its
//! worker now does to its fields.
//!
//! # Mapping to the wire
//!
//! - `dry_run` defaults to **false** (the golden `cleanup.remove` request omits it and its
//!   response says `dry_run: false`). The app always sends it explicitly.
//! - A worktree the engine will not remove is a `skipped` result, never an error, with
//!   `reason`: `busy` (something is using it), `unavailable` (missing, an absent volume, or
//!   a check could not run), `protected` (kept for review: local data, unmerged or unproven
//!   history, recent activity, a paused repository) or `changed` (it is not what was
//!   reviewed). Only `worktrees.remove` has errors for the main checkout and locked
//!   worktrees (`protected`, also for a paused repository) and for a worktree that differs
//!   from what was checked, or is no longer known (`changed`). `worktrees.forceRemove` never
//!   answers with anything but `confirmation_mismatch`, `invalid_params` and `skipped` or
//!   `failed` results, because the schema declares nothing else for it.
//! - Git refusing is a `failed` result with `git_refused`: only when Git still lists the
//!   worktree afterwards (and did not say it began deleting). A removal Git stopped
//!   part-way (it unregistered the worktree and left its folder, say) and one whose
//!   outcome could not be read are `failed` with `error`: Git did not refuse them, and some
//!   files may be gone (issue #528). One that could not be journaled first never reached
//!   Git and touched nothing: `skipped` with `error` (issue #531 F8).
//! - A paused repository is not touched, and a repository on an absent volume is not read.
//! - An unknown id is `changed` for `worktrees.remove`, `confirmation_mismatch` for
//!   `worktrees.forceRemove` (the typed path cannot match a worktree that is not there)
//!   and `invalid_params` for the two cleanup methods: their declared errors have nothing
//!   closer.
//!
//! # Destructive calls are bound to what the user was shown
//!
//! Requests are stateless and the schema has no review token, so the daemon keeps the
//! review itself. A dry run (`worktrees.remove` or `cleanup.remove` with `dry_run`) keeps,
//! per worktree, the engine's confirmation of exactly what it showed: the fingerprint of
//! a normal removal, the file-content digest of a force review, the offered entry of a
//! cleanup. The real call uses only that kept confirmation, and the engine rechecks the
//! worktree against it. **Nothing is confirmed during execution.** With no kept review (never
//! previewed, a daemon restart, already used) or a worktree that differs from it, the call
//! deletes nothing and answers `changed` (`worktrees.remove`) or `skipped` with `changed`
//! (force and cleanup): the user previews again. A force review answers only for the
//! connection it was shown on, and goes with it: with one review per worktree, a second
//! client's look would confirm for the first what the first never saw (#1057). The other two
//! are not tied to a connection, because the command line opens one per call.
//! A kept review is used up by the call that
//! uses it, whatever its outcome, so a withdrawn request cannot be retried on the old
//! review. A call that stops before it uses the review leaves it in place: for a paused
//! repository or one on an absent volume, when the service's own look of the worktree did not
//! end in time, and, for force, on a wrong typed path. A worktree that another process is using
//! is found only after the review is used up.
//!
//! A dry run of `worktrees.remove` that normal removal cannot confirm also asks force's own
//! review (owner decision Q35, 2026-12-10, issue #540), whatever the plain preview's
//! blockers say: the strict idle check the plain engine uses is unknown for most worktrees
//! on a stock Mac, and force does not use it. When that review finds no hard block, the
//! preview's `blockers` is `[]` and the risks are shown; the plain call is still refused by
//! the plain engine, and force is the way on. When it finds one (main checkout, locked, a
//! process using the worktree, an unreadable state), the plain preview's blockers stay.
//!
//! # Not covered here
//!
//! `measured_reclaimed_bytes` is the rise in the volume's free bytes across the removal: a
//! single removal reports it for its item; a cleanup reports it only as the total (the
//! rise cannot be attributed to one worktree, so each item stays `null`, and a dry run
//! measures nothing). It is a reading of free space, so other activity on the volume moves
//! it. The schema makes the cleanup total an integer, so a volume that cannot be asked
//! reads `0` there, which then means "not measured" and not "nothing freed".
//! `pending_free_bytes` is `0`. The idle detector runs with the engine's default (strict)
//! policy, which on a stock Mac answers unknown, and unknown is never ready, except for a
//! worktree that passes every other gate: owner decision 2026-12-08, see
//! `Settings::lenient_idle_when_ready` in [`crate::remove`]. Force removal is the exception
//! to that: its engine asks the relaxed policy itself (owner decision Q35, 2026-12-10, issue
//! #540; see [`crate::force`]). The plain engine, the one `worktrees.remove` and
//! `cleanup.*` act with, never does.
//!
//! # Clean, settled worktrees (owner decision 2026-12-08, usability blocker B1)
//!
//! Only `worktrees.remove` builds its engine with the clean-and-settled exception
//! ([`crate::remove`] module docs): a worktree Git reports clean, with no commit at risk,
//! that nothing has changed for the settle period and that no describable process uses, is
//! removable after a dry run and a confirmation even if libproc could not describe other
//! users' processes, and without the 30-day and merge rules. `cleanup.*` and
//! `worktrees.forceRemove` are unchanged by it. The schema has no text field, so the preview says
//! it only through its existing fields: `blockers` is `[]`, `local_data` is all zero and
//! `commits_at_risk` is `0`. The app writes the sentence from those (follow-up for the app).

mod classification;
mod cleanup_candidates;
mod cleanup_remove;
mod engines;
mod look;
mod look_queue;
mod look_requests;
mod look_worker;
mod own_looks;
#[cfg(test)]
mod probes;
mod results;
mod state;
mod subject;
mod worktrees_force_remove;
mod worktrees_remove;

#[cfg(test)]
pub use engines::{IdleFn, RemovalEnv};
pub(super) use look::apply_look;
#[cfg(test)]
pub(super) use look_queue::LookJob;
pub(super) use look_requests::Look;
pub(super) use state::RemovalState;

// Children name these through `super`, as they did when they were this file.
#[cfg(test)]
use super::waits;
use super::{repos, Conn};

/// The methods item WIRE-1 wires, for tests that tell them from the rest.
#[cfg(test)]
pub(super) const WIRED_WIRE1: [&str; 4] = [
    "worktrees.remove",
    "worktrees.forceRemove",
    "cleanup.candidates",
    "cleanup.remove",
];
