//! Activity and inactivity (backlog item 4.4).
//!
//! Answers one question about a worktree for the cleanup screens: has it been quiet for
//! at least the configured period? The period is the inactivity setting [S49]:
//!
//! 1. the repository's override, if one is set,
//! 2. else the app default, if one is set,
//! 3. else [`DEFAULT_INACTIVITY_DAYS`] (14; owner decision 2026-12-08, #166, was 30).
//!
//! Layers are resolved by [`InactivityPolicy`] from the raw setting values the registry
//! holds (`Registry::resolve_setting(Some(repo), "inactivity_days")` gives the app value
//! and the override). A value that is not a whole number of days in
//! `1..=`[`MAX_INACTIVITY_DAYS`] is skipped, so a bad override falls back to the app
//! default and a bad app default falls back to 14. The policy remembers which layer won
//! ([`ThresholdSource`]) so a screen can say "14 days (repository setting)".
//!
//! [`assess`] combines three inputs into an [`Activity`]:
//!
//! * the idle detector's answer for the directory ([`Idle`], item 1.9), if it was asked,
//! * the last observed activity time the registry holds, if any,
//! * the current time from a [`Clock`] (a [`ManualClock`] in tests, so a month passes
//!   without waiting).
//!
//! Rules, in order:
//!
//! 1. The idle detector says something is using the worktree (a process cwd, an open
//!    file, a change within the settle period): [`Activity::Active`], whatever the
//!    recorded time says. Activity resuming therefore clears a prior `Inactive` at the
//!    next assessment.
//! 2. The idle detector could not finish: [`Activity::Unknown`]. Unknown is never read
//!    as inactive.
//! 3. No recorded time: `Unknown`. A worktree nobody has observed is not "old".
//! 4. A recorded time later than now (clock skew or a bad record): `Unknown`.
//! 5. Elapsed time below the threshold: `Active`; at or above it: [`Activity::Inactive`].
//!
//! **Age alone never yields readiness.** This module has no "ready" output. `Inactive`
//! is a review hint and one necessary input to the cleanup classification (item 4.5), which
//! also needs merge status, local-file checks and protections. [`Activity::clears_activity_check`]
//! is the single place that reads `Inactive` as "this check passes"; it is necessary,
//! never sufficient.
//!
//! Nothing here reads file contents or touches the registry: the daemon passes settings
//! values and the last-activity time in.

use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::clone::idle::{is_idle_with_policy, Busy, Idle, IdlePolicy, UnknownReason};

/// The built-in threshold when neither the app nor the repository sets one [S49].
pub const DEFAULT_INACTIVITY_DAYS: u32 = 14;

/// Largest accepted setting, about 27 years. Keeps the arithmetic far from overflow.
pub const MAX_INACTIVITY_DAYS: u32 = 10_000;

/// Settle period handed to the idle detector by [`assess_worktree`]: a change inside the
/// last five minutes counts as use.
pub const DEFAULT_SETTLE: Duration = Duration::from_secs(5 * 60);

const SECS_PER_DAY: i64 = 86_400;

/// Which layer supplied the effective threshold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThresholdSource {
    /// The repository's own setting.
    Repository,
    /// The app-wide default.
    App,
    /// The built-in 14 days.
    BuiltIn,
}

/// The effective inactivity period and where it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Threshold {
    pub days: u32,
    pub source: ThresholdSource,
}

/// The inactivity setting with its inheritance: repository override over app default
/// over the built-in 14 days.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InactivityPolicy {
    app_default: Option<u32>,
    repo_override: Option<u32>,
}

fn valid_days(raw: i64) -> Option<u32> {
    u32::try_from(raw)
        .ok()
        .filter(|d| (1..=MAX_INACTIVITY_DAYS).contains(d))
}

impl InactivityPolicy {
    /// Build from the raw values the registry holds. `None` means "not set"; an invalid
    /// value is treated as not set (see the module notes).
    pub fn from_settings(app_default: Option<i64>, repo_override: Option<i64>) -> Self {
        Self {
            app_default: app_default.and_then(valid_days),
            repo_override: repo_override.and_then(valid_days),
        }
    }

    /// The effective threshold: override, else app default, else 14.
    pub fn threshold(&self) -> Threshold {
        match (self.repo_override, self.app_default) {
            (Some(days), _) => Threshold {
                days,
                source: ThresholdSource::Repository,
            },
            (None, Some(days)) => Threshold {
                days,
                source: ThresholdSource::App,
            },
            (None, None) => Threshold {
                days: DEFAULT_INACTIVITY_DAYS,
                source: ThresholdSource::BuiltIn,
            },
        }
    }
}

/// A source of "now", in whole seconds since the Unix epoch.
pub trait Clock {
    fn now_secs(&self) -> i64;
}

/// The system clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_secs(&self) -> i64 {
        match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
            Err(e) => -i64::try_from(e.duration().as_secs()).unwrap_or(i64::MAX),
        }
    }
}

/// A clock that moves only when told to. Interior mutability, so one clock can be shared
/// by reference while a test advances it.
#[derive(Debug, Default)]
pub struct ManualClock(AtomicI64);

impl ManualClock {
    pub fn at(secs: i64) -> Self {
        Self(AtomicI64::new(secs))
    }

    pub fn set(&self, secs: i64) {
        self.0.store(secs, Ordering::SeqCst);
    }

    pub fn advance_secs(&self, secs: i64) {
        self.0.fetch_add(secs, Ordering::SeqCst);
    }

    pub fn advance_days(&self, days: i64) {
        self.advance_secs(days * SECS_PER_DAY);
    }
}

impl Clock for ManualClock {
    fn now_secs(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// Why activity is unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnknownCause {
    /// The registry holds no last-activity time and the detector found nothing in use.
    NoRecord,
    /// The recorded time is later than now.
    FutureRecord,
    /// The idle detector could not finish.
    Detector(UnknownReason),
}

/// The activity verdict for one worktree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    /// In use, or used within the threshold.
    Active(ActiveReason),
    /// Quiet for at least the threshold. A review hint, never readiness.
    Inactive {
        /// Whole days since the last observed activity.
        inactive_days: u32,
        threshold: Threshold,
    },
    /// Cannot tell. Never read as inactive.
    Unknown(UnknownCause),
}

/// Why a worktree counts as active.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveReason {
    /// The idle detector found it in use right now.
    InUse(Busy),
    /// The last observed activity is younger than the threshold.
    WithinThreshold {
        inactive_days: u32,
        threshold: Threshold,
    },
}

impl Activity {
    /// Whether the activity check of the cleanup classification (item 4.5) is satisfied.
    /// True only for `Inactive`. **Necessary, never sufficient**: age alone does not make
    /// a worktree ready to remove.
    pub fn clears_activity_check(&self) -> bool {
        matches!(self, Activity::Inactive { .. })
    }
}

/// What was observed about a worktree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Observation {
    /// Last observed activity, seconds since the Unix epoch, as the registry holds it.
    pub last_activity: Option<i64>,
    /// The idle detector's answer, or `None` if it was not asked.
    pub idle: Option<Idle>,
}

/// Combine an observation, the policy and the clock into an [`Activity`].
pub fn assess(obs: &Observation, policy: &InactivityPolicy, clock: &dyn Clock) -> Activity {
    match obs.idle {
        Some(Idle::No(busy)) => return Activity::Active(ActiveReason::InUse(busy)),
        Some(Idle::Unknown(reason)) => return Activity::Unknown(UnknownCause::Detector(reason)),
        Some(Idle::Yes) | None => {}
    }
    let Some(at) = obs.last_activity else {
        return Activity::Unknown(UnknownCause::NoRecord);
    };
    let elapsed = clock.now_secs().saturating_sub(at);
    if elapsed < 0 {
        return Activity::Unknown(UnknownCause::FutureRecord);
    }
    let threshold = policy.threshold();
    let inactive_days = u32::try_from(elapsed / SECS_PER_DAY).unwrap_or(u32::MAX);
    if elapsed >= i64::from(threshold.days) * SECS_PER_DAY {
        Activity::Inactive {
            inactive_days,
            threshold,
        }
    } else {
        Activity::Active(ActiveReason::WithinThreshold {
            inactive_days,
            threshold,
        })
    }
}

/// Ask the live idle detector about `worktree` (with [`DEFAULT_SETTLE`]) and assess.
pub fn assess_worktree(
    worktree: &Path,
    last_activity: Option<i64>,
    policy: &InactivityPolicy,
    clock: &dyn Clock,
) -> Activity {
    assess_worktree_with_settle(worktree, last_activity, policy, clock, DEFAULT_SETTLE)
}

/// Like [`assess_worktree`] with an explicit settle period.
fn assess_worktree_with_settle(
    worktree: &Path,
    last_activity: Option<i64>,
    policy: &InactivityPolicy,
    clock: &dyn Clock,
    settle: Duration,
) -> Activity {
    assess_worktree_with_settle_and_policy(
        worktree,
        last_activity,
        policy,
        clock,
        settle,
        IdlePolicy::default(),
    )
}

/// Like [`assess_worktree_with_settle`] with an explicit idle policy.
fn assess_worktree_with_settle_and_policy(
    worktree: &Path,
    last_activity: Option<i64>,
    policy: &InactivityPolicy,
    clock: &dyn Clock,
    settle: Duration,
    idle_policy: IdlePolicy,
) -> Activity {
    assess_worktree_with_detector(worktree, last_activity, policy, clock, |worktree| {
        is_idle_with_policy(worktree, settle, idle_policy)
    })
}

/// Combine `last_activity` with the detector's answer for `worktree` and assess.
fn assess_worktree_with_detector(
    worktree: &Path,
    last_activity: Option<i64>,
    policy: &InactivityPolicy,
    clock: &dyn Clock,
    detect: impl FnOnce(&Path) -> Idle,
) -> Activity {
    let obs = Observation {
        last_activity,
        idle: Some(detect(worktree)),
    };
    assess(&obs, policy, clock)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = SECS_PER_DAY;
    const T0: i64 = 1_800_000_000;

    fn obs(last: Option<i64>, idle: Option<Idle>) -> Observation {
        Observation {
            last_activity: last,
            idle,
        }
    }

    // ---- inheritance and override ------------------------------------------------

    #[test]
    fn nothing_set_gives_fourteen_days_built_in() {
        let t = InactivityPolicy::from_settings(None, None).threshold();
        assert_eq!(t.days, 14);
        assert_eq!(t.source, ThresholdSource::BuiltIn);
        assert_eq!(InactivityPolicy::default().threshold(), t);
    }

    #[test]
    fn app_default_beats_built_in() {
        let t = InactivityPolicy::from_settings(Some(45), None).threshold();
        assert_eq!((t.days, t.source), (45, ThresholdSource::App));
    }

    #[test]
    fn repo_override_beats_app_default() {
        let t = InactivityPolicy::from_settings(Some(45), Some(14)).threshold();
        assert_eq!((t.days, t.source), (14, ThresholdSource::Repository));
    }

    #[test]
    fn repo_override_beats_built_in_when_no_app_default() {
        let t = InactivityPolicy::from_settings(None, Some(7)).threshold();
        assert_eq!((t.days, t.source), (7, ThresholdSource::Repository));
    }

    #[test]
    fn clearing_the_override_restores_inheritance() {
        let with = InactivityPolicy::from_settings(Some(60), Some(14));
        let cleared = InactivityPolicy::from_settings(Some(60), None);
        assert_eq!(with.threshold().days, 14);
        assert_eq!(cleared.threshold().days, 60);
        assert_eq!(cleared.threshold().source, ThresholdSource::App);
    }

    #[test]
    fn invalid_values_are_skipped_not_trusted() {
        // Bad override falls back to the app value, bad app value to 14.
        for bad in [0, -1, -30, i64::from(MAX_INACTIVITY_DAYS) + 1, i64::MAX] {
            let t = InactivityPolicy::from_settings(Some(45), Some(bad)).threshold();
            assert_eq!((t.days, t.source), (45, ThresholdSource::App), "{bad}");
            let t = InactivityPolicy::from_settings(Some(bad), None).threshold();
            assert_eq!((t.days, t.source), (14, ThresholdSource::BuiltIn), "{bad}");
        }
        let edge = InactivityPolicy::from_settings(None, Some(i64::from(MAX_INACTIVITY_DAYS)));
        assert_eq!(edge.threshold().days, MAX_INACTIVITY_DAYS);
        let one = InactivityPolicy::from_settings(None, Some(1));
        assert_eq!(one.threshold().days, 1);
    }

    // ---- simulated clock -----------------------------------------------------------

    #[test]
    fn the_built_in_default_is_fourteen_days() {
        // Owner decision 2026-12-08 (#166): 14 days, was 30.
        assert_eq!(DEFAULT_INACTIVITY_DAYS, 14);
        let t = InactivityPolicy::default().threshold();
        assert_eq!((t.days, t.source), (14, ThresholdSource::BuiltIn));
    }

    #[test]
    fn fourteen_days_is_the_default_boundary() {
        let clock = ManualClock::at(T0);
        let policy = InactivityPolicy::default();
        let o = obs(Some(T0), Some(Idle::Yes));

        clock.advance_days(13);
        clock.advance_secs(DAY - 1); // 13 days 23:59:59
        assert!(matches!(
            assess(&o, &policy, &clock),
            Activity::Active(ActiveReason::WithinThreshold {
                inactive_days: 13,
                ..
            })
        ));

        clock.advance_secs(1); // exactly 14 days
        match assess(&o, &policy, &clock) {
            Activity::Inactive {
                inactive_days,
                threshold,
            } => {
                assert_eq!(inactive_days, 14);
                assert_eq!(threshold.days, 14);
            }
            other => panic!("expected Inactive, got {other:?}"),
        }
    }

    #[test]
    fn day_length_is_pinned_to_real_seconds() {
        // Literal seconds, not DAY: 14 days is exactly 14 * 86_400 seconds.
        let clock = ManualClock::at(T0);
        let policy = InactivityPolicy::default();
        let o = obs(Some(T0), Some(Idle::Yes));
        clock.set(T0 + 14 * 86_400 - 1);
        assert!(matches!(
            assess(&o, &policy, &clock),
            Activity::Active(ActiveReason::WithinThreshold {
                inactive_days: 13,
                ..
            })
        ));
        clock.set(T0 + 14 * 86_400);
        assert!(matches!(
            assess(&o, &policy, &clock),
            Activity::Inactive {
                inactive_days: 14,
                ..
            }
        ));
    }

    #[test]
    fn settle_period_is_five_minutes() {
        // The settle period is handed to the idle detector; a change inside the last
        // five minutes counts as use.
        assert_eq!(DEFAULT_SETTLE, Duration::from_secs(300));
    }

    #[test]
    fn per_repo_override_changes_the_boundary_for_the_same_worktree() {
        let clock = ManualClock::at(T0);
        let o = obs(Some(T0), None);
        clock.advance_days(20);
        let app = InactivityPolicy::from_settings(None, None);
        let repo30 = InactivityPolicy::from_settings(None, Some(30));
        let repo60 = InactivityPolicy::from_settings(None, Some(60));
        // 20 days is past the 14-day built-in default but inside a 30-day override.
        assert!(matches!(
            assess(&o, &app, &clock),
            Activity::Inactive {
                inactive_days: 20,
                ..
            }
        ));
        assert!(matches!(assess(&o, &repo30, &clock), Activity::Active(_)));
        assert!(matches!(assess(&o, &repo60, &clock), Activity::Active(_)));
    }

    #[test]
    fn changing_the_period_applies_on_the_next_assessment() {
        let clock = ManualClock::at(T0);
        let o = obs(Some(T0), None);
        clock.advance_days(10);
        assert!(matches!(
            assess(&o, &InactivityPolicy::from_settings(Some(30), None), &clock),
            Activity::Active(_)
        ));
        assert!(matches!(
            assess(&o, &InactivityPolicy::from_settings(Some(7), None), &clock),
            Activity::Inactive { .. }
        ));
    }

    #[test]
    fn inactive_reports_the_winning_layer() {
        let clock = ManualClock::at(T0);
        clock.advance_days(100);
        let p = InactivityPolicy::from_settings(Some(60), Some(14));
        match assess(&obs(Some(T0), None), &p, &clock) {
            Activity::Inactive {
                inactive_days,
                threshold,
            } => {
                assert_eq!(inactive_days, 100);
                assert_eq!(threshold.source, ThresholdSource::Repository);
            }
            other => panic!("{other:?}"),
        }
    }

    // ---- age alone never yields readiness ------------------------------------------

    #[test]
    fn unknown_never_clears_the_activity_check() {
        let clock = ManualClock::at(T0 + 3650 * DAY);
        let p = InactivityPolicy::default();
        // No record, however old the clock.
        let a = assess(&obs(None, None), &p, &clock);
        assert_eq!(a, Activity::Unknown(UnknownCause::NoRecord));
        assert!(!a.clears_activity_check());
        // Detector could not finish, even with a very old record.
        for reason in [
            UnknownReason::Other,
            UnknownReason::Vanished,
            UnknownReason::Permission,
        ] {
            let a = assess(&obs(Some(T0), Some(Idle::Unknown(reason))), &p, &clock);
            assert_eq!(a, Activity::Unknown(UnknownCause::Detector(reason)));
            assert!(!a.clears_activity_check());
        }
    }

    #[test]
    fn a_future_record_is_unknown_not_inactive_or_active() {
        let clock = ManualClock::at(T0);
        let a = assess(
            &obs(Some(T0 + 1), None),
            &InactivityPolicy::default(),
            &clock,
        );
        assert_eq!(a, Activity::Unknown(UnknownCause::FutureRecord));
        assert!(!a.clears_activity_check());
    }

    #[test]
    fn active_never_clears_the_activity_check() {
        let clock = ManualClock::at(T0);
        let a = assess(
            &obs(Some(T0), Some(Idle::Yes)),
            &InactivityPolicy::default(),
            &clock,
        );
        assert!(matches!(a, Activity::Active(_)));
        assert!(!a.clears_activity_check());
    }

    #[test]
    fn inactive_only_clears_this_one_check() {
        // The type has no Ready: Inactive is the strongest thing this module can say.
        let clock = ManualClock::at(T0 + 400 * DAY);
        let a = assess(
            &obs(Some(T0), Some(Idle::Yes)),
            &InactivityPolicy::default(),
            &clock,
        );
        assert!(matches!(a, Activity::Inactive { .. }));
        assert!(a.clears_activity_check());
    }

    // ---- the idle detector wins ----------------------------------------------------

    #[test]
    fn a_busy_worktree_is_active_whatever_the_recorded_age() {
        let clock = ManualClock::at(T0 + 400 * DAY);
        let p = InactivityPolicy::default();
        for busy in [
            Busy::Cwd { pid: 7 },
            Busy::OpenFile { pid: 8 },
            Busy::RecentChange,
        ] {
            for last in [None, Some(T0), Some(T0 + 500 * DAY)] {
                let a = assess(&obs(last, Some(Idle::No(busy))), &p, &clock);
                assert_eq!(a, Activity::Active(ActiveReason::InUse(busy)));
            }
        }
    }

    #[test]
    fn activity_resuming_clears_a_prior_inactive() {
        let clock = ManualClock::at(T0 + 90 * DAY);
        let p = InactivityPolicy::default();
        let before = assess(&obs(Some(T0), Some(Idle::Yes)), &p, &clock);
        assert!(before.clears_activity_check());
        // A process now has it open.
        let during = assess(
            &obs(Some(T0), Some(Idle::No(Busy::OpenFile { pid: 1 }))),
            &p,
            &clock,
        );
        assert!(!during.clears_activity_check());
        // The registry records new activity; the detector is quiet again.
        let after = assess(&obs(Some(clock.now_secs()), Some(Idle::Yes)), &p, &clock);
        assert!(matches!(after, Activity::Active(_)));
        assert!(!after.clears_activity_check());
    }

    #[test]
    fn detector_unknown_beats_an_old_record() {
        // An old record plus an unreadable process table must not read as inactive.
        let clock = ManualClock::at(T0 + 400 * DAY);
        let a = assess(
            &obs(Some(T0), Some(Idle::Unknown(UnknownReason::Permission))),
            &InactivityPolicy::default(),
            &clock,
        );
        assert!(!a.clears_activity_check());
    }

    // ---- clocks ----------------------------------------------------------------------

    #[test]
    fn manual_clock_moves_only_when_told() {
        let c = ManualClock::at(100);
        assert_eq!(c.now_secs(), 100);
        c.advance_secs(5);
        c.advance_days(1);
        assert_eq!(c.now_secs(), 105 + DAY);
        c.set(7);
        assert_eq!(c.now_secs(), 7);
    }

    #[test]
    fn system_clock_is_after_2024() {
        assert!(SystemClock.now_secs() > 1_700_000_000);
    }

    // ---- live detector ---------------------------------------------------------------

    #[test]
    fn live_detector_sees_a_fresh_change_and_a_missing_directory() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("f"), b"x").unwrap();
        // The file was just written: a change inside the settle period, so Active,
        // even though the recorded time is a year old and the clock is far ahead.
        let clock = SystemClock;
        let old = clock.now_secs() - 365 * DAY;
        let a = assess_worktree(dir.path(), Some(old), &InactivityPolicy::default(), &clock);
        assert_eq!(a, Activity::Active(ActiveReason::InUse(Busy::RecentChange)));

        // A missing directory cannot be examined: Unknown, not Inactive.
        let gone = dir.path().join("gone");
        let a = assess_worktree(&gone, Some(old), &InactivityPolicy::default(), &clock);
        assert!(
            matches!(a, Activity::Unknown(UnknownCause::Detector(_))),
            "{a:?}"
        );
        assert!(!a.clears_activity_check());
    }

    #[test]
    fn assess_worktree_passes_the_callers_last_activity_through() {
        let dir = tempfile::tempdir().unwrap();
        let clock = ManualClock::at(T0 + 20 * DAY);
        let policy = InactivityPolicy::default();
        // Zero settle and the system policy: the fresh temp directory is idle, so the
        // caller's record decides the verdict.
        let idle_policy = IdlePolicy::IgnoreUnreadableOtherUidOrSystem;
        let a = assess_worktree_with_settle_and_policy(
            dir.path(),
            Some(T0),
            &policy,
            &clock,
            Duration::ZERO,
            idle_policy,
        );
        match a {
            Activity::Inactive {
                inactive_days,
                threshold,
            } => {
                assert_eq!(inactive_days, 20);
                assert_eq!(threshold.days, 14);
            }
            other => panic!("expected Inactive, got {other:?}"),
        }
        let a = assess_worktree_with_settle_and_policy(
            dir.path(),
            None,
            &policy,
            &clock,
            Duration::ZERO,
            idle_policy,
        );
        assert_eq!(a, Activity::Unknown(UnknownCause::NoRecord));
    }
}
