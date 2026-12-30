//! The handler that creates worktrees in-process (backlog item 1.6b).
//!
//! [`CloneHandler`] implements [`AddHandler`]. For a supported `worktree add`
//! form in an **enabled** repository it calls `CloneBackend::create`, with the
//! backend's own journal, per-repository lock, signal handling and early-writer
//! rules. Everything else, and anything it is unsure about, is
//! `Dispatch::Passthrough`: the shim then runs the pinned Git with the original
//! arguments, so Git's own output and exit status are exactly what the caller
//! would have had. A pass-through request changes nothing itself; on the handled
//! path, after the read-only gates and before `create`, `settle_unfinished` runs
//! first and can finish or take back an earlier half-made worktree in the
//! repository (#634). It waits when settling would run a hook the caller's Git
//! would not (#905).
//!
//! The decision (D2: in-process, daemon-optional) needs no daemon. The daemon
//! (item 2.2b) only writes the enabled marker.
//!
//! # The enabled marker
//!
//! `<git common dir>/tadpole/enabled`, a regular file (not a symlink, in a
//! directory that is not a symlink) of at most [`MARKER_MAX_LEN`] bytes whose
//! content, after dropping **one** trailing `\n`, is exactly one of:
//!
//! | content | meaning |
//! |---|---|
//! | `enabled` | the repository is enrolled and not paused: create through the clone backend |
//! | `paused` | enrolled but paused: plain Git |
//!
//! A missing, unreadable, oversized, non-regular or unrecognised marker is
//! plain Git (`Off`). The match is exact and case-sensitive; no other text, no
//! extra whitespace, no second line. The marker is read once per invocation. A
//! pause does not interrupt a creation that already began.
//!
//! # What is handled, what passes through
//!
//! Handled: the forms the parser admits, with `-q`, `--lock [--reason]`,
//! `--track` and `--no-track` (`-b|-B <branch> <path> [<commit>]`,
//! `--detach <path> [<commit>]` and `<path>`; the commit-ish may be a
//! remote-tracking branch, see below), when the clone backend's own eligibility says
//! yes. Passed through, nothing changed:
//!
//! - no marker, `paused`, or a marker that is not exactly as above;
//! - a message locale that may not be English (see [`messages_in_english`]):
//!   the shim prints Git's lines in English only, so a translated Git words
//!   them itself (audit C F12, tenet 1);
//! - a bare repository, a repository Git cannot read, a commit-ish that does
//!   not name a commit, a path with a trailing or doubled slash, a `.` component
//!   or a `..` that cannot be resolved, a non-UTF-8 start point, branch name or
//!   automatic branch name;
//! - a start point that names a local branch while `branch.autoSetupMerge` is
//!   set, an ambiguous name, or a remote-tracking branch in a case whose
//!   "set up to track" line this shim does not word: `branch.autoSetupMerge`
//!   other than unset, `true`,
//!   `always`, `false` or `simple`, any `branch.autoSetupRebase`, tracking
//!   settings already present for the new branch name, or a Git older than
//!   [`MIN_TRACKING_WORDING_GIT`]. (`--track` is taken only where Git already tracks, see [`tracks_by_default`]; with `--no-track` Git sets up no upstream, so none of this is asked.)
//! - `-B` with a name Git would read as anything but the one branch it names
//!   (see [`reset_plan`]), or an existing branch another worktree has checked
//!   out (the backend refuses before anything changes; plain Git then says so);
//!   For a remote-tracking start point outside those, the clone backend gives
//!   Git the start point as typed, so Git writes `branch.<new>.remote`,
//!   `branch.<new>.merge` and the branch reflog itself; the shim then prints
//!   `branch '<new>' set up to track '<origin/main>'.` on stdout, before `HEAD
//!   is now at`, when the setting made Git track;
//! - the backend's `Delegate` outcome (hooks, sparse checkout, transforming
//!   attributes or config, submodules, partial clone, no checkout to share with,
//!   a volume that cannot clone, a start point that moved);
//! - the backend's refusals that happen before it registers anything
//!   (`PathExists`, `BranchInUse`, `InvalidRequest`, `VolumeOffline`, `Busy`,
//!   and any other error after which nothing exists): plain Git then reports
//!   the same condition in its own words, with its own exit status.
//!
//! After work began there is no plain Git left to hand over to: the request is
//! `Handled(128)` with a `fatal:` line on stderr and the unfinished worktree
//! kept, journaled and `Pending` (see the clone backend's module docs).
//!
//! # Output
//!
//! On success the shim prints what Git prints, in Git's words: on stderr
//! `Preparing worktree (new branch '<name>')` or
//! `Preparing worktree (detached HEAD <abbrev>)`, on stdout
//! `HEAD is now at <abbrev> <subject>`; exit status 0. The abbreviation and
//! subject are asked of the pinned Git, so `core.abbrev` and the like hold.
//!
//! # Adapter for the typed outcome
//!
//! [`create`] is the only function that touches `CreateOutcome` and
//! `BackendError`. D3c made the outcome the core type
//! (`tadpole_core::types::CreateOutcome`, `Delegate(DelegateReason)`); this is
//! the one place that reads it. Any `Delegate`, whatever its reason, means
//! nothing was changed and plain Git runs with the original arguments.

use crate::dispatch::{AddHandler, Context, Dispatch};
use crate::parse::WorktreeAdd;
use crate::report::Outcome;
use crate::spool;

mod attempt;
mod branch;
mod engine;
mod git_calls;
mod marker;
mod post_checkout;
mod record;
#[cfg(test)]
mod tests;
mod tracking;
mod words;

use attempt::{absolute_path, attempt};
use git_calls::{git_read, read_repo_facts, repo_facts};
use marker::{read_marker, Marker};
use record::Rec;

/// Creates worktrees with the clone backend in enabled repositories.
#[derive(Debug, Clone, Copy, Default)]
pub struct CloneHandler;

impl AddHandler for CloneHandler {
    fn worktree_add(&self, ctx: &Context, add: &WorktreeAdd) -> Dispatch {
        let mut rec = Rec::new(ctx);
        match attempt(ctx, add, &mut rec) {
            Some(code) => Dispatch::Handled(code),
            None => Dispatch::Passthrough,
        }
    }

    fn early_decline(
        &self,
        ctx: &Context,
        why: &'static str,
        key: Option<&str>,
        add: Option<&WorktreeAdd>,
    ) {
        let dir = ctx.globals.base_dir(&ctx.cwd);
        let mut cmd = git_read(ctx, &dir);
        // A malformed count can prevent even rev-parse from starting. Ignore
        // rejected config only for this read-only probe, keeping repository
        // selectors (especially GIT_DIR). The final exec inherits everything.
        if why != "unsupported_form" {
            cmd.env_remove("GIT_CONFIG_COUNT")
                .env_remove("GIT_CONFIG_PARAMETERS")
                .env_remove("GIT_CONFIG");
        }
        if let Some((common, _)) = read_repo_facts(ctx, cmd) {
            if read_marker(&common) == Marker::Enabled {
                let path = if why == "injected_config_not_allowed" {
                    add.and_then(|add| absolute_path(&dir, &add.path))
                } else {
                    None
                };
                spool::record_early_decline(&common, why, key, path.as_deref());
            }
        }
    }

    fn unreproducible_flag(&self, ctx: &Context, reason: &'static str) {
        let mut rec = Rec::new(ctx);
        let dir = ctx.globals.base_dir(&ctx.cwd);
        let Some((common, _)) = repo_facts(ctx, &dir) else {
            return;
        };
        match rec.enable_if_marked(&common) {
            Marker::Enabled => rec.note(Outcome::Delegated { reason }),
            Marker::Paused => rec.note(Outcome::Declined { why: "paused" }),
            Marker::Off => rec.note(Outcome::Declined {
                why: "not_enrolled",
            }),
        }
    }
}
