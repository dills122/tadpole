//! Cleanup groups (backlog item 4.5, first-release spec "Cleanup groups" [S48]).
//!
//! Combines the answers of 4.3 ([`merge`](super::merge)) and 4.4
//! ([`activity`](super::activity)) with local-data checks and protections into one of
//! four groups for a worktree:
//!
//! * [`Group::Current`]: keep out of cleanup suggestions (in use, active within the
//!   threshold, or a protected worktree).
//! * [`Group::NeedsReview`]: long idle but something is unconfirmed or needs a look
//!   (merge not confirmed, local data, an untouched branch). Never in bulk removal.
//! * [`Group::ReadyToRemove`]: every check passed.
//! * [`Group::Unknown`]: at least one input could not be answered.
//!
//! # Safety rules (S12)
//!
//! Grouping is **advisory only**. It never removes anything and never authorizes a
//! removal: item 5.x rechecks everything just before acting ("labels describe the last
//! check"). Inside that:
//!
//! 1. **Unknown is never Ready.** Every input starts as unknown ([`Evidence::default`])
//!    and a missing, unanswered or failed input yields [`Group::Unknown`] (or
//!    [`Group::Current`] when other evidence already proves the worktree is in use).
//! 2. **Age alone is never Ready.** `Ready` needs an `Inactive` activity *and* a positive
//!    idle check ([`Evidence::idle`] is `Some(Idle::Yes)`; `activity::assess` can say
//!    `Inactive` from a recorded time with no check run) *and* a
//!    verified inclusion *and* a proven-advanced branch *and* clean local data.
//! 3. **Inclusion must come from a fresh HEAD check.** [`MergeAssessment`] answers for the
//!    commit it was asked about. If the worktree's HEAD moved after that (a commit, a
//!    checkout), the old `Included` says nothing about the new tip. The caller passes the
//!    worktree's *current* HEAD in [`Evidence::live_head`]; unless it equals the head the
//!    assessment resolved, the merge answer is discarded as [`Reason::HeadMoved`]. A cached
//!    row commit is not a fresh check. (Found on PR 101: a worktree at an included commit A
//!    gained an unmerged commit B before the next pass and still read `included`.)
//! 4. **Inclusion is not completion.** An included branch that never advanced past its
//!    creation (or whose history is unproven, such as a detached HEAD or a missing reflog)
//!    is a review item, not Ready.
//! 5. **Activity resuming clears readiness.** `Active` beats everything else.
//! 6. Main checkout and locked worktrees carry a [`Protection`] and are never selectable.
//!
//! Pure functions over values: no Git, no clock, no registry. The caller (daemon) gathers
//! the evidence.

use crate::clone::idle::{Busy, Idle, UnknownReason};
use crate::types::CommitId;

use super::activity::{ActiveReason, Activity, UnknownCause};
use super::merge::{BranchHistory, MergeAssessment, MergeVerdict, Note};

/// A yes/no question that may not have been answered. The default is `Unknown`, so a
/// field nobody filled in can never read as safe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Check {
    /// Asked and answered: nothing found.
    Clear,
    /// Asked and answered: found.
    Found,
    /// Not asked, or the check could not finish.
    #[default]
    Unknown,
}

/// Whether the worktree directory is there to be inspected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Presence {
    Present,
    /// The registration exists but the directory is gone (stale registration, or an
    /// offline volume; telling them apart is not this module's job).
    Missing,
    #[default]
    Unknown,
}

/// Why a worktree cannot be selected whatever else is true.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protection {
    MainCheckout,
    Locked,
}

/// The protections the caller checked. `Found` means the worktree is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Protections {
    pub main_checkout: Check,
    pub locked: Check,
}

/// Local data that removal could lose. `Found` means there is something to look at. The
/// caller decides what counts for `ignored` (build output is normal; set `Found` only for
/// ignored content that needs review).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LocalData {
    /// Staged or unstaged changes to tracked files.
    pub tracked_changes: Check,
    pub untracked: Check,
    pub ignored: Check,
    /// Commits reachable only from this worktree's detached HEAD or an unmerged branch
    /// that removal would orphan.
    pub commits_at_risk: Check,
    pub submodules: Check,
    /// An unfinished merge, rebase, cherry-pick or conflicted index.
    pub conflicts: Check,
}

/// One item of [`LocalData`], for reasons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalItem {
    TrackedChanges,
    Untracked,
    Ignored,
    CommitsAtRisk,
    Submodules,
    Conflicts,
}

impl LocalData {
    fn items(&self) -> [(LocalItem, Check); 6] {
        [
            (LocalItem::TrackedChanges, self.tracked_changes),
            (LocalItem::Untracked, self.untracked),
            (LocalItem::Ignored, self.ignored),
            (LocalItem::CommitsAtRisk, self.commits_at_risk),
            (LocalItem::Submodules, self.submodules),
            (LocalItem::Conflicts, self.conflicts),
        ]
    }
}

/// Everything known about one worktree. `Default` is "nothing known": classifies as
/// [`Group::Unknown`].
#[derive(Debug, Clone, Default)]
pub struct Evidence {
    /// From [`activity::assess`](super::activity::assess). `None` if not assessed.
    pub activity: Option<Activity>,
    /// The idle detector's answer for this worktree, kept apart from `activity` because
    /// [`activity::assess`](super::activity::assess) can return `Inactive` from a recorded
    /// time alone when no idle check ran. Ready needs `Some(Idle::Yes)`: a check that was
    /// not performed, or could not finish, blocks readiness. `None` if not asked.
    pub idle: Option<Idle>,
    /// From [`merge::assess`](super::merge::assess) on this worktree's head. `None` if not
    /// assessed.
    pub merge: Option<MergeAssessment>,
    /// The worktree's HEAD commit read now, for this classification. **Not** a cached
    /// registry value. `None` if it could not be read.
    pub live_head: Option<CommitId>,
    pub presence: Presence,
    pub protections: Protections,
    pub local: LocalData,
}

/// The four groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Current,
    NeedsReview,
    ReadyToRemove,
    Unknown,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Self::Current => "Current",
            Self::NeedsReview => "Needs review",
            Self::ReadyToRemove => "Ready to remove",
            Self::Unknown => "Unknown",
        }
    }
}

/// One piece of evidence behind a group, or one unresolved check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    MainCheckout,
    Locked,
    /// Could not tell whether the worktree is protected.
    ProtectionUnknown(Protection),
    /// Something is using the worktree now.
    InUse(Busy),
    /// Observed activity inside the threshold.
    RecentActivity {
        days: u32,
        threshold_days: u32,
    },
    /// Quiet for at least the threshold. Necessary, never sufficient.
    Inactive {
        days: u32,
        threshold_days: u32,
    },
    /// The idle detector ran and found nothing using the directory.
    IdleChecked,
    /// No idle check was performed, so nothing shows the directory is not in use.
    IdleNotChecked,
    /// The idle check could not finish.
    IdleUnknown(UnknownReason),
    /// `None` when activity was not assessed at all.
    ActivityUnknown(Option<UnknownCause>),
    DirectoryMissing,
    PresenceUnknown,
    /// No merge assessment was supplied.
    MergeNotChecked,
    /// The worktree's current HEAD could not be read.
    HeadNotObserved,
    /// The merge check was made on a different commit than the worktree has now.
    HeadMoved {
        checked: CommitId,
        live: CommitId,
    },
    /// The merge check could not answer. Carries its own notes.
    MergeUnknown(Vec<Note>),
    /// Ancestry negative on fresh history. A squash or rebase may still have merged it.
    MergeNotConfirmed,
    IncludedInTarget,
    /// Included, and the branch moved after it was created.
    BranchAdvanced,
    /// Included only because it was created at an old commit and never advanced.
    NeverAdvanced,
    /// Included, but nothing proves the branch ever moved (detached, no reflog).
    HistoryUnproven,
    /// Something to look at before removal.
    LocalData(LocalItem),
    /// Could not check for this kind of local data.
    LocalDataUnknown(LocalItem),
}

/// The result: a group, any protection, and the evidence in display order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classification {
    pub group: Group,
    pub protection: Option<Protection>,
    pub reasons: Vec<Reason>,
}

impl Classification {
    /// Whether the entry may be offered for selection. Only `ReadyToRemove` without a
    /// protection. Selection is still rechecked by item 5.x before anything happens.
    pub fn selectable(&self) -> bool {
        self.group == Group::ReadyToRemove && self.protection.is_none()
    }
}

impl Reason {
    /// Plain text for the screen.
    pub fn explain(&self) -> String {
        match self {
            Self::MainCheckout => "This is the main checkout. It cannot be removed.".into(),
            Self::Locked => "This worktree is locked. Unlock it in Git first.".into(),
            Self::ProtectionUnknown(p) => match p {
                Protection::MainCheckout => "Could not tell whether this is the main checkout.",
                Protection::Locked => "Could not tell whether this worktree is locked.",
            }
            .into(),
            Self::InUse(_) => "Something is using this worktree right now.".into(),
            Self::RecentActivity {
                days,
                threshold_days,
            } => format!("Last active {days} days ago, inside the {threshold_days}-day period."),
            Self::Inactive {
                days,
                threshold_days,
            } => format!(
                "No activity for {days} days (the period is {threshold_days}). \
                 Inactivity alone never makes a worktree ready."
            ),
            Self::IdleChecked => "Nothing is using this worktree right now.".into(),
            Self::IdleNotChecked => {
                "Whether anything is using this worktree was not checked.".into()
            }
            Self::IdleUnknown(_) => {
                "Could not finish checking whether anything is using this worktree.".into()
            }
            Self::ActivityUnknown(_) => "Could not tell whether this worktree is in use.".into(),
            Self::DirectoryMissing => {
                "The directory is missing: the registration may be stale or the volume offline."
                    .into()
            }
            Self::PresenceUnknown => "Could not check that the directory exists.".into(),
            Self::MergeNotChecked => "The merge status has not been checked.".into(),
            Self::HeadNotObserved => "Could not read the worktree's current commit.".into(),
            Self::HeadMoved { .. } => {
                "The worktree moved to a different commit after the merge check. Check again."
                    .into()
            }
            Self::MergeUnknown(notes) => match notes.first() {
                Some(n) => format!("Merge status is unknown. {}", n.explain()),
                None => "Merge status is unknown.".into(),
            },
            Self::MergeNotConfirmed => {
                "The current commit is not in the target. A squash or rebase merge would look \
                 the same, so check by hand."
                    .into()
            }
            Self::IncludedInTarget => "The current commit is included in the target.".into(),
            Self::BranchAdvanced => "The branch had work added after it was created.".into(),
            Self::NeverAdvanced => {
                "The branch was created here and never moved, so it is included only because \
                 it started from the target. That is not finished work."
                    .into()
            }
            Self::HistoryUnproven => {
                "Cannot show the branch ever had work added (detached, or no history record)."
                    .into()
            }
            Self::LocalData(item) => format!("{} to look at before removal.", item.noun()),
            Self::LocalDataUnknown(item) => format!("Could not check {}.", item.noun_lower()),
        }
    }
}

impl LocalItem {
    fn noun(self) -> &'static str {
        match self {
            Self::TrackedChanges => "Changes to tracked files",
            Self::Untracked => "Untracked files",
            Self::Ignored => "Ignored files that need review",
            Self::CommitsAtRisk => "Commits that only this worktree reaches",
            Self::Submodules => "Submodules",
            Self::Conflicts => "An unfinished merge, rebase or conflict",
        }
    }
    fn noun_lower(self) -> &'static str {
        match self {
            Self::TrackedChanges => "changes to tracked files",
            Self::Untracked => "untracked files",
            Self::Ignored => "ignored files",
            Self::CommitsAtRisk => "commits that only this worktree reaches",
            Self::Submodules => "submodules",
            Self::Conflicts => "for an unfinished merge, rebase or conflict",
        }
    }
}

impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.explain())
    }
}

/// Evidence sorted by what it says about the worktree.
#[derive(Default)]
struct Sorted {
    /// Definite: in use, recently active, protected.
    current: Vec<Reason>,
    /// An input that could not be answered.
    unknown: Vec<Reason>,
    /// Answered, and not a pass.
    review: Vec<Reason>,
    /// Answered, and a pass.
    ok: Vec<Reason>,
}

/// Classify one worktree. Pure and total; see the module docs for the rules.
pub fn classify(ev: &Evidence) -> Classification {
    let mut s = Sorted::default();
    let mut protection = None;

    // Protections.
    for (check, which, reason) in [
        (
            ev.protections.main_checkout,
            Protection::MainCheckout,
            Reason::MainCheckout,
        ),
        (ev.protections.locked, Protection::Locked, Reason::Locked),
    ] {
        match check {
            Check::Clear => {}
            Check::Found => {
                protection.get_or_insert(which);
                s.current.push(reason);
            }
            Check::Unknown => s.unknown.push(Reason::ProtectionUnknown(which)),
        }
    }

    // The directory.
    match ev.presence {
        Presence::Present => {}
        Presence::Missing => s.unknown.push(Reason::DirectoryMissing),
        Presence::Unknown => s.unknown.push(Reason::PresenceUnknown),
    }

    // Activity. Only `Inactive` passes, and it passes as evidence, not as readiness.
    match ev.activity {
        None => s.unknown.push(Reason::ActivityUnknown(None)),
        Some(Activity::Unknown(cause)) => s.unknown.push(Reason::ActivityUnknown(Some(cause))),
        Some(Activity::Active(ActiveReason::InUse(busy))) => s.current.push(Reason::InUse(busy)),
        Some(Activity::Active(ActiveReason::WithinThreshold {
            inactive_days,
            threshold,
        })) => s.current.push(Reason::RecentActivity {
            days: inactive_days,
            threshold_days: threshold.days,
        }),
        Some(Activity::Inactive {
            inactive_days,
            threshold,
        }) => s.ok.push(Reason::Inactive {
            days: inactive_days,
            threshold_days: threshold.days,
        }),
    }

    // The idle check, separate from the recorded time: `Inactive` can be returned with no
    // check at all, and only a positive check shows nothing holds the directory.
    match ev.idle {
        None => s.unknown.push(Reason::IdleNotChecked),
        Some(Idle::Unknown(why)) => s.unknown.push(Reason::IdleUnknown(why)),
        Some(Idle::No(busy)) => {
            let reason = Reason::InUse(busy);
            if !s.current.contains(&reason) {
                s.current.push(reason);
            }
        }
        Some(Idle::Yes) => s.ok.push(Reason::IdleChecked),
    }

    merge_evidence(ev, &mut s);

    // Local data.
    for (item, check) in ev.local.items() {
        match check {
            Check::Clear => {}
            Check::Found => s.review.push(Reason::LocalData(item)),
            Check::Unknown => s.unknown.push(Reason::LocalDataUnknown(item)),
        }
    }

    let group = if !s.current.is_empty() {
        Group::Current
    } else if !s.unknown.is_empty() {
        Group::Unknown
    } else if !s.review.is_empty() {
        Group::NeedsReview
    } else if ready_gate(ev) {
        Group::ReadyToRemove
    } else {
        // Unreachable while the passes above are complete; fail closed if they are not.
        Group::Unknown
    };

    let mut reasons = s.current;
    reasons.extend(s.unknown);
    reasons.extend(s.review);
    reasons.extend(s.ok);
    Classification {
        group,
        protection,
        reasons,
    }
}

/// The merge half: sort the assessment by whether it is a fresh check of *this* HEAD.
fn merge_evidence(ev: &Evidence, s: &mut Sorted) {
    let Some(m) = &ev.merge else {
        s.unknown.push(Reason::MergeNotChecked);
        return;
    };
    let Some(checked) = &m.head else {
        // The assessment never resolved a commit (no target, missing head, Git failure).
        // Its notes say why and what to do; "the head moved" would be false.
        s.unknown.push(Reason::MergeUnknown(m.notes.clone()));
        if ev.live_head.is_none() {
            s.unknown.push(Reason::HeadNotObserved);
        }
        return;
    };
    let Some(live) = &ev.live_head else {
        s.unknown.push(Reason::HeadNotObserved);
        return;
    };
    if checked != live {
        // Two resolved, different commits. Ancestry of the old one says nothing about
        // the new one, in either direction.
        s.unknown.push(Reason::HeadMoved {
            checked: checked.clone(),
            live: live.clone(),
        });
        return;
    }
    match m.verdict {
        MergeVerdict::Unknown => s.unknown.push(Reason::MergeUnknown(m.notes.clone())),
        MergeVerdict::NotConfirmed => s.review.push(Reason::MergeNotConfirmed),
        MergeVerdict::Included => match m.branch_history {
            BranchHistory::Advanced => {
                s.ok.push(Reason::IncludedInTarget);
                s.ok.push(Reason::BranchAdvanced);
            }
            BranchHistory::NeverAdvanced => {
                s.ok.push(Reason::IncludedInTarget);
                s.review.push(Reason::NeverAdvanced);
            }
            BranchHistory::Unknown => {
                s.ok.push(Reason::IncludedInTarget);
                s.review.push(Reason::HistoryUnproven);
            }
        },
    }
}

/// The single place that grants `Ready`, written out in full rather than inferred from
/// the sorting above, so the rule can be read in one piece and a bug in the sorting
/// fails closed.
fn ready_gate(ev: &Evidence) -> bool {
    let activity_ok = matches!(ev.activity, Some(a) if a.clears_activity_check());
    let merge_ok = match (&ev.merge, &ev.live_head) {
        (Some(m), Some(live)) => {
            m.verdict == MergeVerdict::Included
                && m.branch_history == BranchHistory::Advanced
                && m.head.as_ref() == Some(live)
        }
        _ => false,
    };
    let idle_ok = ev.idle == Some(Idle::Yes);
    activity_ok
        && idle_ok
        && merge_ok
        && ev.presence == Presence::Present
        && ev.protections.main_checkout == Check::Clear
        && ev.protections.locked == Check::Clear
        && ev.local.items().iter().all(|(_, c)| *c == Check::Clear)
}

#[cfg(test)]
mod tests {
    //! S12 (cleanup safety, classification half). Unit tests use fabricated assessments
    //! and observations; the S12 scenarios and the stale-ancestry regression run real Git
    //! in disposable temp directories with a scrubbed environment.
    use super::super::activity::{
        assess as assess_activity, InactivityPolicy, ManualClock, Observation,
    };
    use super::super::merge::{assess as assess_merge, MergeRequest, TargetInfo, TargetSpec};
    use super::*;
    use crate::clone::idle::{Idle, UnknownReason};
    use crate::git::Git;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    const DAY: i64 = 86_400;

    fn id(s: &str) -> CommitId {
        CommitId::new(s)
    }

    fn assessment(verdict: MergeVerdict, head: &str, history: BranchHistory) -> MergeAssessment {
        MergeAssessment {
            verdict,
            target: None::<TargetInfo>,
            head: Some(id(head)),
            branch_history: history,
            notes: Vec::new(),
        }
    }

    /// Quiet for 40 days against the 14-day default.
    fn inactive() -> Activity {
        let obs = Observation {
            last_activity: Some(60 * DAY),
            idle: Some(Idle::Yes),
        };
        let a = assess_activity(
            &obs,
            &InactivityPolicy::default(),
            &ManualClock::at(100 * DAY),
        );
        assert!(a.clears_activity_check());
        a
    }

    /// Last seen a day ago.
    fn active() -> Activity {
        let obs = Observation {
            last_activity: Some(99 * DAY),
            idle: Some(Idle::Yes),
        };
        let a = assess_activity(
            &obs,
            &InactivityPolicy::default(),
            &ManualClock::at(100 * DAY),
        );
        assert!(matches!(a, Activity::Active(_)));
        a
    }

    fn clear_local() -> LocalData {
        LocalData {
            tracked_changes: Check::Clear,
            untracked: Check::Clear,
            ignored: Check::Clear,
            commits_at_risk: Check::Clear,
            submodules: Check::Clear,
            conflicts: Check::Clear,
        }
    }

    /// Every check passes: the one shape that may be Ready.
    fn ready_evidence() -> Evidence {
        Evidence {
            activity: Some(inactive()),
            idle: Some(Idle::Yes),
            merge: Some(assessment(
                MergeVerdict::Included,
                "aaa",
                BranchHistory::Advanced,
            )),
            live_head: Some(id("aaa")),
            presence: Presence::Present,
            protections: Protections {
                main_checkout: Check::Clear,
                locked: Check::Clear,
            },
            local: clear_local(),
        }
    }

    #[test]
    fn all_checks_passing_is_ready_and_selectable() {
        let c = classify(&ready_evidence());
        assert_eq!(c.group, Group::ReadyToRemove, "{:?}", c.reasons);
        assert!(c.selectable());
        assert!(c.reasons.contains(&Reason::IncludedInTarget));
        assert!(c.reasons.contains(&Reason::BranchAdvanced));
        assert!(c
            .reasons
            .iter()
            .any(|r| matches!(r, Reason::Inactive { .. })));
    }

    #[test]
    fn g6_selectable_requires_no_protection_even_for_a_ready_group() {
        let protected = Classification {
            group: Group::ReadyToRemove,
            protection: Some(Protection::MainCheckout),
            reasons: vec![],
        };
        assert!(!protected.selectable());
        let unprotected = Classification {
            group: Group::ReadyToRemove,
            protection: None,
            reasons: vec![],
        };
        assert!(unprotected.selectable());
    }

    #[test]
    fn g7_same_busy_source_from_activity_and_idle_is_reported_once() {
        let ev = Evidence {
            activity: Some(Activity::Active(ActiveReason::InUse(Busy::RecentChange))),
            idle: Some(Idle::No(Busy::RecentChange)),
            ..ready_evidence()
        };
        let c = classify(&ev);
        assert_eq!(c.group, Group::Current);
        assert_eq!(
            c.reasons
                .iter()
                .filter(|r| matches!(r, Reason::InUse(_)))
                .count(),
            1,
            "{:?}",
            c.reasons
        );
    }

    #[test]
    fn nothing_known_is_unknown_never_ready() {
        let c = classify(&Evidence::default());
        assert_eq!(c.group, Group::Unknown);
        assert!(!c.selectable());
    }

    #[test]
    fn every_single_unknown_input_blocks_ready() {
        // Each mutation turns exactly one input of the Ready baseline into "unknown".
        type Mutate = fn(&mut Evidence);
        let cases: Vec<(&str, Mutate)> = vec![
            ("activity not assessed", |e| e.activity = None),
            ("idle check not performed", |e| e.idle = None),
            ("idle check unknown", |e| {
                e.idle = Some(Idle::Unknown(UnknownReason::Permission))
            }),
            ("activity unknown", |e| {
                e.activity = Some(Activity::Unknown(UnknownCause::NoRecord))
            }),
            ("merge not assessed", |e| e.merge = None),
            ("merge unknown", |e| {
                e.merge = Some(assessment(
                    MergeVerdict::Unknown,
                    "aaa",
                    BranchHistory::Unknown,
                ))
            }),
            ("live head unread", |e| e.live_head = None),
            ("presence unknown", |e| e.presence = Presence::Unknown),
            ("directory missing", |e| e.presence = Presence::Missing),
            ("main unknown", |e| {
                e.protections.main_checkout = Check::Unknown
            }),
            ("locked unknown", |e| e.protections.locked = Check::Unknown),
            ("tracked unknown", |e| {
                e.local.tracked_changes = Check::Unknown
            }),
            ("untracked unknown", |e| e.local.untracked = Check::Unknown),
            ("ignored unknown", |e| e.local.ignored = Check::Unknown),
            ("commits at risk unknown", |e| {
                e.local.commits_at_risk = Check::Unknown
            }),
            ("submodules unknown", |e| {
                e.local.submodules = Check::Unknown
            }),
            ("conflicts unknown", |e| e.local.conflicts = Check::Unknown),
        ];
        for (name, mutate) in cases {
            let mut ev = ready_evidence();
            mutate(&mut ev);
            let c = classify(&ev);
            assert_eq!(c.group, Group::Unknown, "{name}: {:?}", c.reasons);
            assert!(!c.selectable(), "{name}");
        }
    }

    #[test]
    fn inactive_from_a_time_alone_without_an_idle_check_is_not_ready() {
        // Review finding: `activity::assess` returns Inactive for an old recorded time
        // with no idle check at all. A process may still hold the directory.
        let obs = Observation {
            last_activity: Some(60 * DAY),
            idle: None,
        };
        let a = assess_activity(
            &obs,
            &InactivityPolicy::default(),
            &ManualClock::at(100 * DAY),
        );
        assert!(a.clears_activity_check(), "premise: assess says Inactive");
        let ev = Evidence {
            activity: Some(a),
            idle: None,
            ..ready_evidence()
        };
        let c = classify(&ev);
        assert_eq!(c.group, Group::Unknown, "{:?}", c.reasons);
        assert!(!c.selectable());
        assert!(c.reasons.contains(&Reason::IdleNotChecked));
    }

    #[test]
    fn a_busy_idle_result_is_current_even_if_the_time_says_inactive() {
        let ev = Evidence {
            idle: Some(Idle::No(Busy::OpenFile { pid: 7 })),
            ..ready_evidence()
        };
        let c = classify(&ev);
        assert_eq!(c.group, Group::Current);
        assert!(c
            .reasons
            .contains(&Reason::InUse(Busy::OpenFile { pid: 7 })));
        assert!(!c.selectable());
    }

    #[test]
    fn unknown_idle_result_is_unknown_and_says_why() {
        let ev = Evidence {
            idle: Some(Idle::Unknown(UnknownReason::Permission)),
            ..ready_evidence()
        };
        let c = classify(&ev);
        assert_eq!(c.group, Group::Unknown);
        assert!(c
            .reasons
            .contains(&Reason::IdleUnknown(UnknownReason::Permission)));
    }

    #[test]
    fn age_alone_is_never_ready() {
        // Inactive for 40 days, everything else unverified.
        let ev = Evidence {
            activity: Some(inactive()),
            ..Evidence::default()
        };
        assert_ne!(classify(&ev).group, Group::ReadyToRemove);
        // Inactive and the merge is not confirmed.
        let ev = Evidence {
            merge: Some(assessment(
                MergeVerdict::NotConfirmed,
                "aaa",
                BranchHistory::Unknown,
            )),
            ..ready_evidence()
        };
        assert_eq!(classify(&ev).group, Group::NeedsReview);
    }

    #[test]
    fn g1_unanswered_input_wins_over_a_review_finding() {
        let ev = Evidence {
            merge: Some(assessment(
                MergeVerdict::NotConfirmed,
                "aaa",
                BranchHistory::Unknown,
            )),
            idle: None,
            ..ready_evidence()
        };
        let c = classify(&ev);
        assert_eq!(c.group, Group::Unknown, "{:?}", c.reasons);
        assert!(c.reasons.contains(&Reason::MergeNotConfirmed));
        assert!(c.reasons.contains(&Reason::IdleNotChecked));
    }

    #[test]
    fn not_confirmed_merge_needs_review_and_says_so() {
        let ev = Evidence {
            merge: Some(assessment(
                MergeVerdict::NotConfirmed,
                "aaa",
                BranchHistory::Unknown,
            )),
            ..ready_evidence()
        };
        let c = classify(&ev);
        assert_eq!(c.group, Group::NeedsReview);
        assert!(c.reasons.contains(&Reason::MergeNotConfirmed));
        assert!(!c.selectable());
    }

    #[test]
    fn included_but_never_advanced_needs_review() {
        let ev = Evidence {
            merge: Some(assessment(
                MergeVerdict::Included,
                "aaa",
                BranchHistory::NeverAdvanced,
            )),
            ..ready_evidence()
        };
        let c = classify(&ev);
        assert_eq!(c.group, Group::NeedsReview);
        assert!(c.reasons.contains(&Reason::NeverAdvanced));
    }

    #[test]
    fn included_with_unproven_history_needs_review() {
        // A detached HEAD or a missing reflog: not proven advanced.
        let ev = Evidence {
            merge: Some(assessment(
                MergeVerdict::Included,
                "aaa",
                BranchHistory::Unknown,
            )),
            ..ready_evidence()
        };
        let c = classify(&ev);
        assert_eq!(c.group, Group::NeedsReview);
        assert!(c.reasons.contains(&Reason::HistoryUnproven));
    }

    #[test]
    fn each_local_data_finding_needs_review() {
        type Mutate = fn(&mut LocalData);
        let cases: Vec<(LocalItem, Mutate)> = vec![
            (LocalItem::TrackedChanges, |l| {
                l.tracked_changes = Check::Found
            }),
            (LocalItem::Untracked, |l| l.untracked = Check::Found),
            (LocalItem::Ignored, |l| l.ignored = Check::Found),
            (LocalItem::CommitsAtRisk, |l| {
                l.commits_at_risk = Check::Found
            }),
            (LocalItem::Submodules, |l| l.submodules = Check::Found),
            (LocalItem::Conflicts, |l| l.conflicts = Check::Found),
        ];
        for (item, mutate) in cases {
            let mut ev = ready_evidence();
            mutate(&mut ev.local);
            let c = classify(&ev);
            assert_eq!(c.group, Group::NeedsReview, "{item:?}");
            assert!(c.reasons.contains(&Reason::LocalData(item)), "{item:?}");
            assert!(!c.selectable());
        }
    }

    #[test]
    fn activity_resuming_moves_ready_back_to_current() {
        let ready = ready_evidence();
        assert_eq!(classify(&ready).group, Group::ReadyToRemove);
        let busy = Evidence {
            activity: Some(Activity::Active(ActiveReason::InUse(Busy::RecentChange))),
            ..ready.clone()
        };
        let c = classify(&busy);
        assert_eq!(c.group, Group::Current);
        assert!(c.reasons.contains(&Reason::InUse(Busy::RecentChange)));
        assert!(!c.selectable());
        let recent = Evidence {
            activity: Some(active()),
            ..ready
        };
        assert_eq!(classify(&recent).group, Group::Current);
    }

    #[test]
    fn busy_beats_unknown_elsewhere() {
        // In use is definite; unknown merge does not hide it.
        let ev = Evidence {
            activity: Some(Activity::Active(ActiveReason::InUse(Busy::Cwd { pid: 1 }))),
            ..Evidence::default()
        };
        assert_eq!(classify(&ev).group, Group::Current);
    }

    #[test]
    fn main_checkout_and_locked_are_protected_and_never_selectable() {
        for (prot, reason) in [
            (Protection::MainCheckout, Reason::MainCheckout),
            (Protection::Locked, Reason::Locked),
        ] {
            let mut ev = ready_evidence();
            match prot {
                Protection::MainCheckout => ev.protections.main_checkout = Check::Found,
                Protection::Locked => ev.protections.locked = Check::Found,
            }
            let c = classify(&ev);
            assert_eq!(c.protection, Some(prot));
            assert_ne!(c.group, Group::ReadyToRemove, "{prot:?}");
            assert!(!c.selectable());
            assert!(c.reasons.contains(&reason));
        }
    }

    #[test]
    fn g3_protected_worktrees_are_current_not_review() {
        for (prot, reason) in [
            (Protection::MainCheckout, Reason::MainCheckout),
            (Protection::Locked, Reason::Locked),
        ] {
            let mut ev = ready_evidence();
            match prot {
                Protection::MainCheckout => ev.protections.main_checkout = Check::Found,
                Protection::Locked => ev.protections.locked = Check::Found,
            }
            let c = classify(&ev);
            assert_eq!(c.group, Group::Current, "{prot:?}: {:?}", c.reasons);
            assert!(c.reasons.contains(&reason));
        }
    }

    #[test]
    fn g4_first_protection_wins_when_both_are_found() {
        let mut ev = ready_evidence();
        ev.protections.main_checkout = Check::Found;
        ev.protections.locked = Check::Found;
        let c = classify(&ev);
        assert_eq!(c.protection, Some(Protection::MainCheckout));
        assert!(c.reasons.contains(&Reason::MainCheckout));
        assert!(c.reasons.contains(&Reason::Locked));
    }

    #[test]
    fn head_moved_since_merge_check_discards_included() {
        // The PR 101 finding: assessed at A (included), worktree is at B now.
        let ev = Evidence {
            live_head: Some(id("bbb")),
            ..ready_evidence()
        };
        let c = classify(&ev);
        assert_eq!(c.group, Group::Unknown);
        assert!(
            c.reasons.contains(&Reason::HeadMoved {
                checked: id("aaa"),
                live: id("bbb")
            }),
            "{:?}",
            c.reasons
        );
        // A NotConfirmed from a different head is equally untrusted.
        let ev = Evidence {
            merge: Some(assessment(
                MergeVerdict::NotConfirmed,
                "aaa",
                BranchHistory::Unknown,
            )),
            live_head: Some(id("bbb")),
            ..ready_evidence()
        };
        assert_eq!(classify(&ev).group, Group::Unknown);
    }

    #[test]
    fn missing_target_keeps_its_note_and_is_not_head_moved() {
        // merge::assess returns early with head None and a TargetMissing/NoTarget note.
        // The actionable note must survive; "head moved, check again" would be false.
        for note in [
            Note::NoTarget,
            Note::TargetMissing {
                reference: "origin/main".into(),
            },
        ] {
            let mut merge = assessment(MergeVerdict::Unknown, "aaa", BranchHistory::Unknown);
            merge.head = None;
            merge.notes = vec![note.clone()];
            let ev = Evidence {
                merge: Some(merge),
                ..ready_evidence()
            };
            let c = classify(&ev);
            assert_eq!(c.group, Group::Unknown, "{note:?}");
            assert!(c
                .reasons
                .contains(&Reason::MergeUnknown(vec![note.clone()])));
            assert!(
                !c.reasons
                    .iter()
                    .any(|r| matches!(r, Reason::HeadMoved { .. })),
                "{:?}",
                c.reasons
            );
            assert!(c.reasons.iter().any(|r| r.explain().contains("target")));
        }
    }

    #[test]
    fn head_moved_is_only_for_two_resolved_different_commits() {
        // Resolved and equal: no HeadMoved. Resolved and different: HeadMoved. One side
        // unresolved: never HeadMoved.
        let same = classify(&ready_evidence());
        assert!(!same
            .reasons
            .iter()
            .any(|r| matches!(r, Reason::HeadMoved { .. })));
        let diff = classify(&Evidence {
            live_head: Some(id("bbb")),
            ..ready_evidence()
        });
        assert!(diff
            .reasons
            .iter()
            .any(|r| matches!(r, Reason::HeadMoved { .. })));
        let mut no_head = assessment(MergeVerdict::Included, "aaa", BranchHistory::Advanced);
        no_head.head = None;
        let c = classify(&Evidence {
            merge: Some(no_head),
            ..ready_evidence()
        });
        assert!(!c
            .reasons
            .iter()
            .any(|r| matches!(r, Reason::HeadMoved { .. })));
    }

    #[test]
    fn assessment_without_a_head_is_not_a_head_check() {
        let mut merge = assessment(MergeVerdict::Included, "aaa", BranchHistory::Advanced);
        merge.head = None;
        let ev = Evidence {
            merge: Some(merge),
            ..ready_evidence()
        };
        assert_eq!(classify(&ev).group, Group::Unknown);
    }

    #[test]
    fn g5_head_not_observed_is_reported_with_an_unresolved_assessment_head() {
        let mut merge = assessment(MergeVerdict::Unknown, "aaa", BranchHistory::Unknown);
        merge.head = None;
        merge.notes = vec![Note::NoTarget];
        let ev = Evidence {
            merge: Some(merge),
            live_head: None,
            ..ready_evidence()
        };
        let c = classify(&ev);
        assert_eq!(c.group, Group::Unknown);
        assert!(c
            .reasons
            .contains(&Reason::MergeUnknown(vec![Note::NoTarget])));
        assert!(c.reasons.contains(&Reason::HeadNotObserved));
    }

    #[test]
    fn unknown_merge_carries_its_notes() {
        let mut merge = assessment(MergeVerdict::Unknown, "aaa", BranchHistory::Unknown);
        merge.notes = vec![Note::ShallowHistory];
        let ev = Evidence {
            merge: Some(merge),
            ..ready_evidence()
        };
        let c = classify(&ev);
        assert!(c
            .reasons
            .contains(&Reason::MergeUnknown(vec![Note::ShallowHistory])));
    }

    #[test]
    fn ready_if_and_only_if_every_condition_holds() {
        // Exhaustive over a small domain: Ready exactly when the conditions all hold.
        let activities = [
            None,
            Some(Activity::Active(ActiveReason::InUse(Busy::RecentChange))),
            Some(inactive()),
            Some(Activity::Unknown(UnknownCause::NoRecord)),
        ];
        let idles = [
            None,
            Some(Idle::Yes),
            Some(Idle::No(Busy::RecentChange)),
            Some(Idle::Unknown(UnknownReason::Other)),
        ];
        let verdicts = [
            None,
            Some((MergeVerdict::Included, BranchHistory::Advanced)),
            Some((MergeVerdict::Included, BranchHistory::NeverAdvanced)),
            Some((MergeVerdict::Included, BranchHistory::Unknown)),
            Some((MergeVerdict::NotConfirmed, BranchHistory::Unknown)),
            Some((MergeVerdict::Unknown, BranchHistory::Unknown)),
        ];
        let heads = [None, Some("aaa"), Some("bbb")];
        let checks = [Check::Clear, Check::Found, Check::Unknown];
        let presences = [Presence::Present, Presence::Missing, Presence::Unknown];
        let mut local_variants = vec![clear_local()];
        for i in 0..6 {
            for c in [Check::Found, Check::Unknown] {
                let mut l = clear_local();
                let slot = [
                    &mut l.tracked_changes,
                    &mut l.untracked,
                    &mut l.ignored,
                    &mut l.commits_at_risk,
                    &mut l.submodules,
                    &mut l.conflicts,
                ]
                .into_iter()
                .nth(i)
                .unwrap();
                *slot = c;
                local_variants.push(l);
            }
        }
        let mut ready_seen = 0;
        for activity in activities {
            for idle in idles {
                for verdict in verdicts {
                    for head in heads {
                        for presence in presences {
                            for main in checks {
                                for locked in checks {
                                    for local in &local_variants {
                                        let ev = Evidence {
                                            activity,
                                            idle,
                                            merge: verdict.map(|(v, h)| assessment(v, "aaa", h)),
                                            live_head: head.map(id),
                                            presence,
                                            protections: Protections {
                                                main_checkout: main,
                                                locked,
                                            },
                                            local: *local,
                                        };
                                        let all_hold =
                                            matches!(activity, Some(Activity::Inactive { .. }))
                                                && verdict
                                                    == Some((
                                                        MergeVerdict::Included,
                                                        BranchHistory::Advanced,
                                                    ))
                                                && idle == Some(Idle::Yes)
                                                && head == Some("aaa")
                                                && presence == Presence::Present
                                                && main == Check::Clear
                                                && locked == Check::Clear
                                                && *local == clear_local();
                                        let c = classify(&ev);
                                        let is_ready = c.group == Group::ReadyToRemove;
                                        assert_eq!(is_ready, all_hold, "{ev:?} -> {c:?}");
                                        assert_eq!(c.selectable(), all_hold);
                                        ready_seen += usize::from(is_ready);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(ready_seen, 1);
    }

    #[test]
    fn labels_match_the_spec() {
        assert_eq!(Group::Current.label(), "Current");
        assert_eq!(Group::NeedsReview.label(), "Needs review");
        assert_eq!(Group::ReadyToRemove.label(), "Ready to remove");
        assert_eq!(Group::Unknown.label(), "Unknown");
    }

    // ---- S12 scenarios on real Git ------------------------------------------------

    static N: AtomicU64 = AtomicU64::new(0);

    struct Sandbox {
        root: PathBuf,
    }

    impl Sandbox {
        fn new(label: &str) -> Self {
            let n = N.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir()
                .join(format!("tadpole-groups-{label}-{}-{n}", std::process::id()));
            fs::create_dir_all(root.join("home")).unwrap();
            Self {
                root: root.canonicalize().unwrap(),
            }
        }
        fn git(&self) -> Git {
            Git::new().scrubbed(self.root.join("home"))
        }
        fn p(&self, name: &str) -> PathBuf {
            self.root.join(name)
        }
        fn g(&self, cwd: &Path, args: &[&str]) -> String {
            crate::git::testutil::git_raw_undated(&self.root.join("home"), cwd, args)
        }
        fn commit(&self, repo: &Path, file: &str, msg: &str) -> String {
            fs::write(repo.join(file), msg).unwrap();
            self.g(repo, &["add", "-A"]);
            self.g(repo, &["commit", "-q", "-m", msg]);
            self.g(repo, &["rev-parse", "HEAD"])
        }
        /// Bare origin plus working clone `a` on `main`, one pushed commit.
        fn with_origin(&self) -> PathBuf {
            let origin = self.p("origin.git");
            fs::create_dir_all(&origin).unwrap();
            self.g(&origin, &["init", "-q", "--bare", "-b", "main"]);
            let a = self.p("a");
            self.g(&self.root, &["clone", "-q", origin.to_str().unwrap(), "a"]);
            self.g(&a, &["checkout", "-q", "-b", "main"]);
            self.commit(&a, "base.txt", "base");
            self.g(&a, &["push", "-q", "-u", "origin", "main"]);
            self.g(&a, &["remote", "set-head", "origin", "main"]);
            self.g(&a, &["fetch", "-q", "origin"]);
            a
        }
        /// Assess `head` for the worktree at `repo` and gather evidence with the given
        /// activity. `live` is the head read now.
        fn evidence(&self, repo: &Path, head: &str, activity: Activity) -> Evidence {
            let merge = assess_merge(&self.git(), &MergeRequest::new(repo, head));
            let live = self.g(repo, &["rev-parse", "HEAD"]);
            Evidence {
                activity: Some(activity),
                idle: Some(Idle::Yes),
                merge: Some(merge),
                live_head: Some(id(&live)),
                presence: Presence::Present,
                protections: Protections {
                    main_checkout: Check::Clear,
                    locked: Check::Clear,
                },
                local: clear_local(),
            }
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn s12_integrated_idle_branch_is_ready() {
        let sb = Sandbox::new("integrated");
        let a = sb.with_origin();
        sb.g(&a, &["checkout", "-q", "-b", "feature"]);
        sb.commit(&a, "f.txt", "feature work");
        let head = sb.g(&a, &["rev-parse", "HEAD"]);
        sb.g(&a, &["checkout", "-q", "main"]);
        sb.g(&a, &["merge", "-q", "--no-ff", "-m", "merge", "feature"]);
        sb.g(&a, &["push", "-q", "origin", "main"]);
        sb.g(&a, &["checkout", "-q", "feature"]);

        let c = classify(&sb.evidence(&a, "feature", inactive()));
        assert_eq!(c.group, Group::ReadyToRemove, "{:?}", c.reasons);
        assert_eq!(head, sb.g(&a, &["rev-parse", "HEAD"]));
    }

    #[test]
    fn s12_pushed_only_branch_needs_review() {
        let sb = Sandbox::new("pushed");
        let a = sb.with_origin();
        sb.g(&a, &["checkout", "-q", "-b", "feature"]);
        sb.commit(&a, "f.txt", "feature work");
        sb.g(&a, &["push", "-q", "-u", "origin", "feature"]);
        sb.g(&a, &["fetch", "-q", "origin"]);
        let c = classify(&sb.evidence(&a, "feature", inactive()));
        assert_eq!(c.group, Group::NeedsReview, "{:?}", c.reasons);
        assert!(c.reasons.contains(&Reason::MergeNotConfirmed));
    }

    #[test]
    fn s12_squash_merged_branch_needs_review() {
        let sb = Sandbox::new("squash");
        let a = sb.with_origin();
        sb.g(&a, &["checkout", "-q", "-b", "feature"]);
        sb.commit(&a, "f.txt", "feature work");
        sb.g(&a, &["checkout", "-q", "main"]);
        sb.g(&a, &["merge", "-q", "--squash", "feature"]);
        sb.g(&a, &["commit", "-q", "-m", "squashed"]);
        sb.g(&a, &["push", "-q", "origin", "main"]);
        sb.g(&a, &["checkout", "-q", "feature"]);
        let c = classify(&sb.evidence(&a, "feature", inactive()));
        assert_eq!(c.group, Group::NeedsReview, "{:?}", c.reasons);
    }

    #[test]
    fn s12_dirty_merged_branch_needs_review() {
        let sb = Sandbox::new("dirty");
        let a = sb.with_origin();
        sb.g(&a, &["checkout", "-q", "-b", "feature"]);
        sb.commit(&a, "f.txt", "feature work");
        sb.g(&a, &["checkout", "-q", "main"]);
        sb.g(&a, &["merge", "-q", "--no-ff", "-m", "merge", "feature"]);
        sb.g(&a, &["push", "-q", "origin", "main"]);
        sb.g(&a, &["checkout", "-q", "feature"]);
        let mut ev = sb.evidence(&a, "feature", inactive());
        assert_eq!(classify(&ev).group, Group::ReadyToRemove);
        ev.local.untracked = Check::Found; // a stray file appeared
        let c = classify(&ev);
        assert_eq!(c.group, Group::NeedsReview);
        assert!(c.reasons.contains(&Reason::LocalData(LocalItem::Untracked)));
    }

    #[test]
    fn s12_new_checkout_of_an_old_commit_is_current_then_review_never_ready() {
        let sb = Sandbox::new("oldcommit");
        let a = sb.with_origin();
        sb.commit(&a, "more.txt", "later work on main");
        sb.g(&a, &["push", "-q", "origin", "main"]);
        sb.g(&a, &["branch", "fresh", "HEAD~1"]);
        sb.g(&a, &["checkout", "-q", "fresh"]);
        // Just created: active, so Current.
        let c = classify(&sb.evidence(&a, "fresh", active()));
        assert_eq!(c.group, Group::Current, "{:?}", c.reasons);
        // Long idle but never moved: inclusion is not completion.
        let c = classify(&sb.evidence(&a, "fresh", inactive()));
        assert_eq!(c.group, Group::NeedsReview, "{:?}", c.reasons);
        assert!(c.reasons.contains(&Reason::NeverAdvanced));
    }

    #[test]
    fn s12_stale_ancestry_after_a_new_commit_is_not_ready() {
        // PR 101: the cached commit A is included in main; the worktree has since
        // committed B, which is not. A check that trusts the cached commit says Included.
        let sb = Sandbox::new("stale");
        let a = sb.with_origin();
        sb.g(&a, &["checkout", "-q", "-b", "feature"]);
        let cached = sb.commit(&a, "f.txt", "feature work");
        sb.g(&a, &["checkout", "-q", "main"]);
        sb.g(&a, &["merge", "-q", "--no-ff", "-m", "merge", "feature"]);
        sb.g(&a, &["push", "-q", "origin", "main"]);
        sb.g(&a, &["checkout", "-q", "feature"]);

        // Assessed at A: Included, advanced, Ready.
        let at_a = sb.evidence(&a, "feature", inactive());
        assert_eq!(classify(&at_a).group, Group::ReadyToRemove);
        assert_eq!(at_a.merge.as_ref().unwrap().head, Some(id(&cached)));

        // Then the agent commits again in the worktree.
        sb.commit(&a, "g.txt", "unmerged follow-up");
        let live = sb.g(&a, &["rev-parse", "HEAD"]);
        assert_ne!(live, cached);
        let stale = Evidence {
            live_head: Some(id(&live)),
            ..at_a
        };
        let c = classify(&stale);
        assert_ne!(c.group, Group::ReadyToRemove, "{:?}", c.reasons);
        assert!(!c.selectable());
        assert!(c
            .reasons
            .iter()
            .any(|r| matches!(r, Reason::HeadMoved { .. })));

        // Same through a merge check run on the cached commit id: the check is true of A
        // ("Included") but it is not a check of the worktree's HEAD.
        let on_cached = sb.evidence(&a, &cached, inactive());
        let on_cached = Evidence {
            live_head: Some(id(&live)),
            ..on_cached
        };
        assert_eq!(
            on_cached.merge.as_ref().unwrap().verdict,
            MergeVerdict::Included
        );
        let c = classify(&on_cached);
        assert_eq!(c.group, Group::Unknown, "{:?}", c.reasons);
    }

    #[test]
    fn s12_missing_merge_target_explains_the_target_not_a_moved_head() {
        let sb = Sandbox::new("notarget");
        let a = sb.with_origin();
        sb.g(&a, &["checkout", "-q", "-b", "feature"]);
        sb.commit(&a, "f.txt", "feature work");
        let merge = assess_merge(
            &sb.git(),
            &MergeRequest::new(&a, "feature")
                .with_target(TargetSpec::Ref("refs/remotes/origin/nope".into())),
        );
        assert_eq!(merge.head, None, "premise: no head resolved");
        let live = sb.g(&a, &["rev-parse", "HEAD"]);
        let ev = Evidence {
            activity: Some(inactive()),
            idle: Some(Idle::Yes),
            merge: Some(merge),
            live_head: Some(id(&live)),
            presence: Presence::Present,
            protections: Protections {
                main_checkout: Check::Clear,
                locked: Check::Clear,
            },
            local: clear_local(),
        };
        let c = classify(&ev);
        assert_eq!(c.group, Group::Unknown, "{:?}", c.reasons);
        assert!(c.reasons.iter().any(|r| matches!(
            r,
            Reason::MergeUnknown(n) if matches!(n.as_slice(), [Note::TargetMissing { .. }])
        )));
        assert!(!c
            .reasons
            .iter()
            .any(|r| matches!(r, Reason::HeadMoved { .. })));
    }

    #[test]
    fn s12_shallow_history_unknown_merge_is_not_ready() {
        let sb = Sandbox::new("shallow");
        let a = sb.with_origin();
        sb.g(&a, &["checkout", "-q", "-b", "feature"]);
        sb.commit(&a, "f.txt", "feature work");
        fs::write(a.join(".git").join("shallow"), "").unwrap();
        let c = classify(&sb.evidence(&a, "feature", inactive()));
        assert_ne!(c.group, Group::ReadyToRemove);
        assert_eq!(c.group, Group::Unknown, "{:?}", c.reasons);
    }
}
