//! Launcher coverage reporting (backlog item 2.6; scenario S10, evidence E9 and E10).
//!
//! Three questions, answered from observation only:
//!
//! 1. **Did a worktree go through the shim?** [`apply_pass`] turns the reconcile pass's
//!    per-worktree [`Origin`] into the registry's [`Coverage`]. Reconcile never claims
//!    `Managed`; this module does, and only on evidence (the `tadpole-managed` marker the
//!    clone backend writes when a creation finished).
//! 2. **Which launchers reach the shim?** [`LauncherBook`]: the known launchers, each
//!    [`Coverage::Missed`] until a shim hit from it is observed.
//! 3. **How often was a request handed to plain Git, and why?** [`Ledger`]: counts of the
//!    typed [`DelegateReason`] (D3c) over one fixed counting window ([`WINDOW_SECS`]).
//!
//! # Coverage rules (worktrees)
//!
//! | Origin seen by reconcile | Coverage | Why |
//! |---|---|---|
//! | `Shim` (marker present) | `Managed` | observed: created through the service |
//! | `Creating` (operation record, no marker) | `Pending(OperationInProgress)` | the shim began and has not finished |
//! | `Primary` | `Unmanaged` | the main checkout is never created by the shim |
//! | `FoundLater`, repository `enabled` | `Missed` | registered with Git, never seen going through the shim |
//! | `FoundLater`, repository `paused` | `Unmanaged` | the repository was not meant to be intercepted |
//! | `FoundLater`, created before the repository's cutoff | `Unmanaged` | not Tadpole's to manage |
//! | `FoundLater`, marker missing or unreadable | unchanged | cannot say whether it should have been intercepted |
//! | `Unknown` (Git does not list it, volume offline) | unchanged | no observation, no claim |
//!
//! `Missed` and `Unmanaged` are **sticky for a found-later worktree**: once a worktree has
//! been classified, a later pause or resume does not reclassify it. Without this, pausing a
//! repository would erase its misses, and resuming it would turn a worktree made while
//! paused into a miss. Only evidence changes a classification: the marker appearing makes
//! it `Managed`.
//!
//! **A worktree created before Tadpole was installed is `Unmanaged`, not `Missed`** (owner
//! spec 2026-12-08). "Created" is the birth of its admin directory and "installed" is the
//! install date ([`crate::install_epoch`]); both must be known, else the rules above apply
//! unchanged. It is classified like a paused-repository worktree (`Unmanaged`, "not
//! Tadpole's to manage"), so it drops out of the missed count and the attention list, and
//! an earlier `Missed` row is withdrawn on the next pass. It stays in the inventory and is
//! removable by the same rules as any other worktree.
//!
//! **A found-later worktree created before its repository's cutoff is `Unmanaged`, not
//! `Missed`.** The cutoff is the later of the install date and the date the repository was
//! enrolled ("managed since"); when only one of the two is known it is that one
//! ([`crate::install_epoch`]). The two wordings are "created before Tadpole was installed"
//! ([`Why::CreatedBeforeInstall`]) and "created before this repository was added to
//! Tadpole" ([`Why::CreatedBeforeRepository`]); item 2.7r (adoption) is where "existing, so
//! not expected" is worded. A worktree the shim created is `Managed` whatever its age.
//!
//! **Bypass versus delegation.** A found-later worktree in an enabled repository means
//! *either* the shim never saw the request (a launcher bypassed it) *or* the shim saw it
//! and handed it to plain Git (a delegation). A delegation leaves no file behind (D3c:
//! nothing is changed), so the two look the same on disk. The daemon cannot tell them
//! apart until the shim records its delegations; [`Ledger`] is the place they go.
//! Until then the delegation counts are empty and every found-later worktree is `Missed`
//! (a conservative answer: it never claims coverage it did not see).
//!
//! # The counting window
//!
//! The wire's `DelegationCount` says "the counting window is defined by item 2.6". It is:
//!
//! - **Trailing 7 days**, [`WINDOW_SECS`] = 604,800 s, ending at the instant of the query.
//! - **Half-open: `(now - WINDOW_SECS, now]`.** An event exactly one window old is out.
//! - **A future timestamp is clamped, not trusted.** Recording takes `now`; an event
//!   stamped after it is taken as happening at `now`. Pruning runs against `now`, never
//!   against an event's own stamp, so one bad timestamp cannot age out real events or pin
//!   a launcher's last hit. (A query with a `now` earlier than an event, after the clock
//!   moved back, simply does not count it yet.)
//! - **One window for numerator and denominator.** A repository's delegate rate is
//!   `delegated / (created + delegated)` over the same window ([`Ledger::rate`]); both
//!   outcomes are recorded so the rate has a base. Requests that were refused before any
//!   work (a path that exists) are neither: plain Git reports those.
//! - **Per repository and per reason.** [`Ledger::counts`] is one entry per
//!   (repository, reason) with a non-zero count, sorted by repository then reason.
//! - **Memory only.** A daemon restart starts an empty window. That under-counts (never
//!   over-counts), and the report says nothing it did not see. A durable ledger needs the
//!   shim to write the events; that is an open question in `docs/gates/evidence/2.6.md`.
//! - Events older than the window are dropped as new ones arrive, and the ledger holds at
//!   most [`MAX_EVENTS`] (oldest dropped first) so a runaway writer cannot grow it.
//!
//! The launcher window is the same: a launcher counts as observed only if its last hit is
//! in `(now - WINDOW_SECS, now]`. A launcher not seen in a week is `Missed` again.
//!
//! This module reads the registry and the marker file and writes only
//! `Registry::set_coverage`. It never touches a worktree, Git, or any file on disk.

use std::collections::{HashMap, VecDeque};

use serde_json::{json, Value};
use tadpole_core::types::{Coverage, DelegateReason, PendingReason, RepoId};

use crate::install_epoch;
use crate::marker;
use crate::reconcile::{Origin, PassReport};
use crate::registry::{Registry, RegistryError, WorktreeId};

/// Length of the counting window, in seconds: 7 days.
pub const WINDOW_SECS: i64 = 7 * 24 * 60 * 60;

/// Most events the [`Ledger`] keeps.
pub const MAX_EVENTS: usize = 100_000;

/// Whether `at` is inside the window that ends at `now`: `(now - WINDOW_SECS, now]`.
pub fn in_window(at: i64, now: i64) -> bool {
    at <= now && at > now.saturating_sub(WINDOW_SECS)
}

// ---------------------------------------------------------------------------
// Worktree coverage
// ---------------------------------------------------------------------------

/// Why a worktree has the coverage it has. Lets a report split `Unmanaged` and `Missed`
/// by cause without a new state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The creation marker is present.
    CreatedThroughShim,
    /// An operation record exists and the creation has not finished.
    CreationUnfinished,
    /// The repository's main checkout.
    PrimaryCheckout,
    /// Found in Git, never through the shim, repository enabled.
    FoundWhileEnabled,
    /// Found in Git, never through the shim, repository paused.
    FoundWhilePaused,
    /// Found in Git, never through the shim, and created before Tadpole was installed
    /// (the install date, [`crate::install_epoch`]): not Tadpole's to manage.
    CreatedBeforeInstall,
    /// Same, but newer than the install: made before this repository was added to Tadpole.
    CreatedBeforeRepository,
}

/// What coverage a worktree gets from one observation, or `None` to leave it as it is.
///
/// `current` is the coverage already stored; `marker` is the repository's enabled marker
/// as the shim reads it (`None` for missing or unreadable).
#[cfg(test)]
pub fn classify(
    origin: &Origin,
    current: Coverage,
    marker: Option<marker::Marker>,
) -> Option<(Coverage, Why)> {
    classify_legacy(origin, current, marker, None)
}

/// [`classify`] with one more fact: `legacy`, the worktree was created before its
/// repository's cutoff (the install date or the date the repository was added). A found-later legacy worktree is `Unmanaged` whatever the marker says, and an
/// earlier `Missed` is withdrawn. Evidence of the shim (`Shim`, `Creating`) and the main
/// checkout are unaffected by age.
pub fn classify_legacy(
    origin: &Origin,
    current: Coverage,
    marker: Option<marker::Marker>,
    legacy: Option<install_epoch::Legacy>,
) -> Option<(Coverage, Why)> {
    match origin {
        Origin::Shim { .. } => Some((Coverage::Managed, Why::CreatedThroughShim)),
        Origin::Creating { .. } => Some((
            Coverage::Pending {
                reason: PendingReason::OperationInProgress,
            },
            Why::CreationUnfinished,
        )),
        Origin::Primary => Some((Coverage::Unmanaged, Why::PrimaryCheckout)),
        Origin::Unknown => None,
        Origin::FoundLater if legacy.is_some() => match current {
            Coverage::Unmanaged => None,
            _ => Some((
                Coverage::Unmanaged,
                match legacy {
                    Some(install_epoch::Legacy::BeforeRepository) => Why::CreatedBeforeRepository,
                    _ => Why::CreatedBeforeInstall,
                },
            )),
        },
        Origin::FoundLater => match (current, marker) {
            // Already classified as found-later: sticky.
            (Coverage::Missed | Coverage::Unmanaged, _) => None,
            (_, Some(marker::Marker::Enabled)) => Some((Coverage::Missed, Why::FoundWhileEnabled)),
            (_, Some(marker::Marker::Paused)) => Some((Coverage::Unmanaged, Why::FoundWhilePaused)),
            (_, None) => None,
        },
    }
}

/// One coverage change [`apply_pass`] made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub repo: RepoId,
    pub worktree: WorktreeId,
    pub from: Coverage,
    pub to: Coverage,
    pub why: Why,
}

/// Write the coverage a reconcile pass observed into the registry.
///
/// Only rows the pass saw in Git are touched; a repository whose plan was skipped because
/// the registry changed under it (`raced`) is left for the next pass. Returns the changes
/// made; a second call with the same report returns none.
pub fn apply_pass(reg: &mut Registry, report: &PassReport) -> Result<Vec<Change>, RegistryError> {
    let mut changes = Vec::new();
    let installed_at = reg.installed_at()?;
    for outcome in &report.repos {
        if outcome.raced || outcome.applied.is_none() {
            continue;
        }
        let Some(repo) = reg.repo(&outcome.repo)? else {
            continue;
        };
        let marker = marker::read(&repo.common_dir);
        let enrolled_at = reg.repo_enrolled_at(&repo.id)?;
        for obs in &outcome.worktrees {
            let Some(row) = reg.worktree(&obs.id)? else {
                continue;
            };
            // Only a found-later worktree is judged by age; its creation time and the
            // dates must be known, or nothing changes.
            let legacy = if matches!(obs.origin, Origin::FoundLater) {
                install_epoch::legacy_kind(
                    install_epoch::created_at(&repo.common_dir, &row.admin_id),
                    installed_at,
                    enrolled_at,
                )
            } else {
                None
            };
            let Some((to, why)) = classify_legacy(&obs.origin, row.coverage, marker, legacy) else {
                continue;
            };
            if to == row.coverage {
                continue;
            }
            reg.set_coverage(&obs.id, to)?;
            changes.push(Change {
                repo: outcome.repo.clone(),
                worktree: obs.id.clone(),
                from: row.coverage,
                to,
                why,
            });
        }
    }
    Ok(changes)
}

// ---------------------------------------------------------------------------
// Launchers
// ---------------------------------------------------------------------------

/// The launchers Tadpole reports on (`docs/launcher-check.md`; the six after the first four were
/// added 2026-12-09 on the owner's answers L3 and L8, `docs/design/launcher-setup.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Launcher {
    Orchestrator,
    ClaudeCli,
    CodexDesktop,
    PlainTerminal,
    ClaudeDesktop,
    CodexCli,
    OpenCode,
    Cursor,
    VsCode,
    Jetbrains,
}

impl Launcher {
    /// Every launcher, in the order a report lists them. The first four keep their places.
    pub const ALL: [Launcher; 10] = [
        Launcher::Orchestrator,
        Launcher::ClaudeCli,
        Launcher::CodexDesktop,
        Launcher::PlainTerminal,
        Launcher::ClaudeDesktop,
        Launcher::CodexCli,
        Launcher::OpenCode,
        Launcher::Cursor,
        Launcher::VsCode,
        Launcher::Jetbrains,
    ];

    /// The `launcher` string on the wire.
    pub fn wire_name(self) -> &'static str {
        match self {
            Self::Orchestrator => "orchestrator",
            Self::ClaudeCli => "claude_cli",
            Self::CodexDesktop => "codex_desktop",
            Self::PlainTerminal => "plain_terminal",
            Self::ClaudeDesktop => "claude_desktop",
            Self::CodexCli => "codex_cli",
            Self::OpenCode => "opencode",
            Self::Cursor => "cursor",
            Self::VsCode => "vscode",
            Self::Jetbrains => "jetbrains",
        }
    }
}

/// Which launchers have been seen reaching the shim. `Missed` until observed.
#[derive(Debug, Default, Clone)]
pub struct LauncherBook {
    last_seen: HashMap<Launcher, i64>,
}

impl LauncherBook {
    #[allow(dead_code)] // Tests; the daemon builds it with `Default`.
    pub fn new() -> Self {
        Self::default()
    }

    /// A shim hit from `launcher` at `at`, recorded at `now` (both seconds since the Unix
    /// epoch). A hit stamped after `now` (clock skew) is taken as happening at `now`, so
    /// one bad timestamp cannot pin the launcher's last-seen in the future.
    pub fn observe(&mut self, launcher: Launcher, at: i64, now: i64) {
        let at = at.min(now);
        let slot = self.last_seen.entry(launcher).or_insert(at);
        *slot = (*slot).max(at);
    }

    /// Every launcher with its coverage at `now`: `Managed` if a hit is inside the
    /// window, `Missed` otherwise.
    pub fn report(&self, now: i64) -> Vec<(Launcher, Coverage)> {
        Launcher::ALL
            .iter()
            .map(|l| {
                let seen = self.last_seen.get(l).is_some_and(|at| in_window(*at, now));
                (
                    *l,
                    if seen {
                        Coverage::Managed
                    } else {
                        Coverage::Missed
                    },
                )
            })
            .collect()
    }

    /// The wire form: the `launchers` array of `diagnostics.status`.
    pub fn to_value(&self, now: i64) -> Value {
        Value::Array(
            self.report(now)
                .into_iter()
                .map(|(l, c)| {
                    let state = if c == Coverage::Managed { "managed" } else { "missed" };
                    json!({ "launcher": l.wire_name(), "coverage": { "state": state, "reason": null } })
                })
                .collect(),
        )
    }
}

// ---------------------------------------------------------------------------
// Delegations
// ---------------------------------------------------------------------------

/// The wire name of a reason. Exhaustive: a new core variant fails to compile here until
/// it is named (and the schema test then fails until `api/schema.json` has it).
pub fn reason_wire_name(r: DelegateReason) -> &'static str {
    use DelegateReason as R;
    match r {
        R::ForceFlag => "force_flag",
        R::ResetBranchFlag => "reset_branch_flag",
        R::OrphanFlag => "orphan_flag",
        R::NoCheckoutFlag => "no_checkout_flag",
        R::SparseCheckout => "sparse_checkout",
        R::PartialClone => "partial_clone",
        R::Submodules => "submodules",
        R::TransformingAttributes => "transforming_attributes",
        R::TransformingConfig => "transforming_config",
        R::PostCheckoutHook => "post_checkout_hook",
        R::HooksUnresolved => "hooks_unresolved",
        R::StaleFacts => "stale_facts",
        R::FactsUnavailable => "facts_unavailable",
        R::StartPointMoved => "start_point_moved",
        R::NoSource => "no_source",
        R::VolumeUnsupported => "volume_unsupported",
        R::VolumeUnknown => "volume_unknown",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Created,
    Delegated(DelegateReason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Event {
    at: i64,
    repo: RepoId,
    kind: Kind,
}

/// One entry of the wire's `DelegationCount`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegationCount {
    pub repo: RepoId,
    pub reason: DelegateReason,
    pub count: u64,
}

/// A repository's requests over the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(dead_code)] // The per-repository rate is not on the wire yet.
pub struct Rate {
    pub created: u64,
    pub delegated: u64,
}

#[allow(dead_code)] // See `Rate`.
impl Rate {
    /// `delegated / (created + delegated)`, `None` when there were no requests.
    pub fn delegate_fraction(self) -> Option<f64> {
        let total = self.created + self.delegated;
        // Counts are small; the conversion is exact below 2^53.
        #[allow(clippy::cast_precision_loss)]
        (total > 0).then(|| self.delegated as f64 / total as f64)
    }
}

/// What the shim did with each request it took, over the counting window. See the module
/// docs for the window's definition.
#[derive(Debug, Default, Clone)]
pub struct Ledger {
    events: VecDeque<Event>,
}

impl Ledger {
    #[allow(dead_code)] // Tests; the daemon builds it with `Default`.
    pub fn new() -> Self {
        Self::default()
    }

    /// A request the shim created through the clone backend, stamped `at` and recorded
    /// at `now`. See [`Ledger::record_delegated`] for how `at` and `now` are used.
    pub fn record_created(&mut self, repo: &RepoId, at: i64, now: i64) {
        self.push(repo, at, now, Kind::Created);
    }

    /// A request the shim handed to plain Git, with the typed reason (D3c), stamped `at`
    /// and recorded at `now`. An `at` after `now` (clock skew, a bad timestamp) is taken
    /// as `now`: the request happened, so it is counted, and it cannot move the window.
    pub fn record_delegated(&mut self, repo: &RepoId, reason: DelegateReason, at: i64, now: i64) {
        self.push(repo, at, now, Kind::Delegated(reason));
    }

    fn push(&mut self, repo: &RepoId, at: i64, now: i64, kind: Kind) {
        self.events.push_back(Event {
            at: at.min(now),
            repo: repo.clone(),
            kind,
        });
        // Prune against `now`, never against an event's own timestamp, so no timestamp
        // can age out other events. Events are expected in time order; a late one that
        // stays behind a newer one is harmless because queries filter by time.
        let cutoff = now.saturating_sub(WINDOW_SECS);
        while self.events.front().is_some_and(|e| e.at <= cutoff) {
            self.events.pop_front();
        }
        while self.events.len() > MAX_EVENTS {
            self.events.pop_front();
        }
    }

    fn live(&self, now: i64) -> impl Iterator<Item = &Event> {
        self.events.iter().filter(move |e| in_window(e.at, now))
    }

    /// Delegations per (repository, reason) inside the window at `now`, sorted by
    /// repository then reason. Pairs with a zero count are absent.
    pub fn counts(&self, now: i64) -> Vec<DelegationCount> {
        let mut map: HashMap<(RepoId, DelegateReason), u64> = HashMap::new();
        for e in self.live(now) {
            if let Kind::Delegated(reason) = e.kind {
                *map.entry((e.repo.clone(), reason)).or_default() += 1;
            }
        }
        let mut out: Vec<DelegationCount> = map
            .into_iter()
            .map(|((repo, reason), count)| DelegationCount {
                repo,
                reason,
                count,
            })
            .collect();
        out.sort_by(|a, b| (a.repo.as_str(), a.reason).cmp(&(b.repo.as_str(), b.reason)));
        out
    }

    /// Created and delegated requests of one repository inside the window at `now`.
    #[allow(dead_code)] // The per-repository rate is not on the wire yet.
    pub fn rate(&self, repo: &RepoId, now: i64) -> Rate {
        let mut rate = Rate::default();
        for e in self.live(now).filter(|e| &e.repo == repo) {
            match e.kind {
                Kind::Created => rate.created += 1,
                Kind::Delegated(_) => rate.delegated += 1,
            }
        }
        rate
    }

    /// The wire form: the `delegations` array of `diagnostics.status`.
    pub fn to_value(&self, now: i64) -> Value {
        Value::Array(
            self.counts(now)
                .into_iter()
                .map(|c| {
                    json!({
                        "repo_id": c.repo.as_str(),
                        "reason": reason_wire_name(c.reason),
                        "count": c.count,
                    })
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests;
