//! Coverage tests (item 2.6, scenario S10). Every repository, worktree and database lives
//! in a temp directory; Git runs with an empty HOME and no global or system config.

use super::*;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;
use tadpole_core::backend::StorageBackend;
use tadpole_core::clone::backend::{CloneBackend, PathRepoResolver};
use tadpole_core::git::Git;
use tadpole_core::types::{
    Capability, CommitId, CreateOutcome, CreateRequest, Support, Target, VolumeId,
};

use crate::enroll::{EnrollOutcome, Enroller};
use crate::install_epoch;
use crate::marker::{self, Marker};
use crate::reconcile::Reconciler;
use crate::registry::{RepoRecord, WorktreeRecord};

// ---- helpers --------------------------------------------------------------

struct Sandbox {
    root: PathBuf,
    _dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("home")).unwrap();
        std::fs::create_dir_all(root.join("db")).unwrap();
        Sandbox { root, _dir: dir }
    }

    fn git(&self) -> Git {
        Git::new().scrubbed(self.root.join("home"))
    }

    fn registry(&self) -> Registry {
        Registry::open(&self.root.join("db/registry.db")).unwrap()
    }

    fn run(&self, cwd: &Path, args: &[&str]) -> String {
        crate::testsupport::git(self.root.join("home"), cwd, args)
    }

    fn repo(&self, rel: &str) -> PathBuf {
        let dir = self.root.join(rel);
        std::fs::create_dir_all(&dir).unwrap();
        self.run(&dir, &["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("README"), "hello\n").unwrap();
        self.run(&dir, &["add", "-A"]);
        self.run(&dir, &["commit", "-q", "-m", "first"]);
        dir
    }

    /// A linked worktree made by plain Git: the shim was bypassed.
    fn bypass(&self, repo: &Path, rel: &str, branch: &str) -> PathBuf {
        let at = self.root.join(rel);
        self.run(
            repo,
            &["worktree", "add", "-q", "-b", branch, at.to_str().unwrap()],
        );
        at
    }

    /// A linked worktree made through the clone backend, the code path the shim runs.
    fn through_shim(&self, repo: &Path, rel: &str, branch: &str) -> PathBuf {
        let backend = CloneBackend::new(Arc::new(PathRepoResolver::with_git(self.git())))
            .with_git(self.git());
        let head = CommitId::new(self.run(repo, &["rev-parse", "HEAD"]));
        let made = backend
            .create_view(&CreateRequest {
                repo: RepoId::new(repo.to_string_lossy()),
                worktree_path: self.root.join(rel),
                target: Target::NewBranch {
                    name: branch.into(),
                    at: head,
                },
            })
            .expect("create through the backend");
        let CreateOutcome::Created(view) = made else {
            panic!("the backend delegated: {made:?}");
        };
        view.path
    }

    fn enroll(&self, reg: &mut Registry, path: &Path) -> RepoRecord {
        let enroller = Enroller::with_probe(
            self.git(),
            Box::new(|p| {
                use std::os::unix::fs::MetadataExt;
                Ok(Capability {
                    volume: VolumeId(std::fs::metadata(p).unwrap().dev()),
                    support: Support::Supported,
                })
            }),
        );
        match enroller.enroll(reg, path).expect("enroll") {
            EnrollOutcome::Enrolled { repo, .. } | EnrollOutcome::AlreadyEnrolled { repo, .. } => {
                repo
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    /// Reconcile everything, then apply coverage from what the pass saw.
    fn pass(&self, reg: &mut Registry) -> Vec<Change> {
        let report = Reconciler::new(self.git()).reconcile_all(reg).unwrap();
        apply_pass(reg, &report).unwrap()
    }
}

fn row_at(reg: &Registry, repo: &RepoRecord, path: &Path) -> WorktreeRecord {
    reg.worktrees(&repo.id)
        .unwrap()
        .into_iter()
        .find(|w| w.path == path)
        .unwrap_or_else(|| panic!("no row for {}", path.display()))
}

fn enabled(repo: &RepoRecord) {
    marker::write(&repo.common_dir, Marker::Enabled).unwrap();
}

// ---- S10: a bypass is flagged ---------------------------------------------------

#[test]
fn s10_bypassing_the_shim_once_flags_the_worktree() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let repo = sb.enroll(&mut reg, &main);
    enabled(&repo);

    let through = sb.through_shim(&main, "wts/through", "through");
    let bypassed = sb.bypass(&main, "wts/bypassed", "bypassed"); // plain Git, once

    let changes = sb.pass(&mut reg);

    assert_eq!(row_at(&reg, &repo, &through).coverage, Coverage::Managed);
    assert_eq!(
        row_at(&reg, &repo, &bypassed).coverage,
        Coverage::Missed,
        "the worktree that never went through the shim is flagged"
    );
    assert_eq!(
        row_at(&reg, &repo, &main).coverage,
        Coverage::Unmanaged,
        "the main checkout is never shim-created and is not a miss"
    );
    let missed: Vec<_> = changes
        .iter()
        .filter(|c| c.to == Coverage::Missed)
        .collect();
    assert_eq!(missed.len(), 1);
    assert_eq!(missed[0].why, Why::FoundWhileEnabled);
    assert_eq!(missed[0].worktree, row_at(&reg, &repo, &bypassed).id);

    // The same facts a second time change nothing, and Git and the disk are untouched.
    assert!(sb.pass(&mut reg).is_empty(), "idempotent");
    assert_eq!(row_at(&reg, &repo, &bypassed).coverage, Coverage::Missed);
}

#[test]
fn coverage_is_not_claimed_before_a_pass_observes_it() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let repo = sb.enroll(&mut reg, &main);
    enabled(&repo);
    let through = sb.through_shim(&main, "wts/through", "through");
    // Reconcile alone records the facts and claims nothing.
    Reconciler::new(sb.git()).reconcile_all(&mut reg).unwrap();
    assert_eq!(row_at(&reg, &repo, &through).coverage, Coverage::Unknown);
}

// ---- pause and resume do not rewrite history -------------------------------------

#[test]
fn a_miss_survives_pause_and_a_paused_creation_is_not_a_miss_on_resume() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let repo = sb.enroll(&mut reg, &main);
    enabled(&repo);
    let missed = sb.bypass(&main, "wts/missed", "missed");
    sb.pass(&mut reg);
    assert_eq!(row_at(&reg, &repo, &missed).coverage, Coverage::Missed);

    marker::write(&repo.common_dir, Marker::Paused).unwrap();
    let while_paused = sb.bypass(&main, "wts/paused", "paused");
    sb.pass(&mut reg);
    assert_eq!(
        row_at(&reg, &repo, &missed).coverage,
        Coverage::Missed,
        "pausing does not erase a miss"
    );
    assert_eq!(
        row_at(&reg, &repo, &while_paused).coverage,
        Coverage::Unmanaged
    );

    enabled(&repo);
    sb.pass(&mut reg);
    assert_eq!(
        row_at(&reg, &repo, &while_paused).coverage,
        Coverage::Unmanaged,
        "resuming does not turn a paused-time creation into a miss"
    );
    assert_eq!(row_at(&reg, &repo, &missed).coverage, Coverage::Missed);
}

#[test]
fn an_unreadable_marker_makes_no_claim_about_a_found_worktree() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let repo = sb.enroll(&mut reg, &main);
    let found = sb.bypass(&main, "wts/found", "found");
    std::fs::remove_file(marker::path(&repo.common_dir)).ok();
    sb.pass(&mut reg);
    assert_eq!(row_at(&reg, &repo, &found).coverage, Coverage::Unknown);
}

#[test]
fn an_unfinished_creation_is_pending_not_missed() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let repo = sb.enroll(&mut reg, &main);
    enabled(&repo);
    let wt = sb.bypass(&main, "wts/half", "half");
    // The shim registered it and has not finished: an operation record, no marker.
    let ops = repo.common_dir.join("tadpole/ops");
    std::fs::create_dir_all(&ops).unwrap();
    let mut rec = Vec::new();
    for (k, v) in [
        ("worktree", wt.to_str().unwrap()),
        ("staging", "/nonexistent-staging"),
        ("kind", "create"),
    ] {
        rec.extend_from_slice(k.as_bytes());
        rec.push(0);
        rec.extend_from_slice(v.as_bytes());
        rec.push(0);
    }
    std::fs::write(ops.join("op-1"), rec).unwrap();
    sb.pass(&mut reg);
    assert_eq!(
        row_at(&reg, &repo, &wt).coverage,
        Coverage::Pending {
            reason: PendingReason::OperationInProgress
        }
    );
}

#[test]
fn a_missing_worktree_directory_keeps_its_coverage() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let repo = sb.enroll(&mut reg, &main);
    enabled(&repo);
    let wt = sb.bypass(&main, "wts/gone", "gone");
    sb.pass(&mut reg);
    assert_eq!(row_at(&reg, &repo, &wt).coverage, Coverage::Missed);
    std::fs::remove_dir_all(&wt).unwrap();
    sb.pass(&mut reg);
    assert_eq!(
        row_at(&reg, &repo, &wt).coverage,
        Coverage::Missed,
        "a deleted directory is not evidence the worktree was covered"
    );
}

// ---- classify table -------------------------------------------------------------

#[test]
fn classify_table() {
    use Coverage as C;
    let on = Some(Marker::Enabled);
    let off = Some(Marker::Paused);
    let shim = Origin::Shim { op: "o".into() };
    let creating = Origin::Creating { op: "o".into() };
    let pending = C::Pending {
        reason: PendingReason::OperationInProgress,
    };
    let c = |o: &Origin, cur, m| classify(o, cur, m).map(|(c, _)| c);

    assert_eq!(c(&shim, C::Unknown, None), Some(C::Managed));
    assert_eq!(c(&shim, C::Missed, off), Some(C::Managed), "evidence wins");
    assert_eq!(c(&creating, C::Unknown, on), Some(pending));
    assert_eq!(c(&Origin::Primary, C::Unknown, on), Some(C::Unmanaged));
    assert_eq!(c(&Origin::Unknown, C::Managed, on), None);
    assert_eq!(c(&Origin::FoundLater, C::Unknown, on), Some(C::Missed));
    assert_eq!(c(&Origin::FoundLater, C::Unknown, off), Some(C::Unmanaged));
    assert_eq!(c(&Origin::FoundLater, C::Unknown, None), None);
    assert_eq!(c(&Origin::FoundLater, C::Missed, off), None);
    assert_eq!(c(&Origin::FoundLater, C::Unmanaged, on), None);
    assert_eq!(
        c(&Origin::FoundLater, C::Managed, on),
        Some(C::Missed),
        "a worktree that lost its marker is no longer evidenced as managed"
    );
}

#[test]
fn found_later_worktrees_report_the_why_their_marker_gave() {
    assert_eq!(
        classify(&Origin::FoundLater, Coverage::Unknown, Some(Marker::Paused)),
        Some((Coverage::Unmanaged, Why::FoundWhilePaused)),
        "a paused repository's found-later worktree says why it is unmanaged"
    );
    assert_eq!(
        classify(
            &Origin::FoundLater,
            Coverage::Unknown,
            Some(Marker::Enabled)
        ),
        Some((Coverage::Missed, Why::FoundWhileEnabled))
    );
}

#[test]
fn classify_table_for_a_worktree_created_before_the_install() {
    use Coverage as C;
    let on = Some(Marker::Enabled);
    let shim = Origin::Shim { op: "o".into() };
    let c =
        |o: &Origin, cur, m| classify_legacy(o, cur, m, Some(install_epoch::Legacy::BeforeInstall));
    let legacy = Some((C::Unmanaged, Why::CreatedBeforeInstall));

    assert_eq!(c(&Origin::FoundLater, C::Unknown, on), legacy);
    assert_eq!(
        c(&Origin::FoundLater, C::Unknown, None),
        legacy,
        "no marker needed"
    );
    assert_eq!(
        c(&Origin::FoundLater, C::Missed, on),
        legacy,
        "an earlier miss is withdrawn"
    );
    assert_eq!(
        c(&Origin::FoundLater, C::Unmanaged, on),
        None,
        "already unmanaged: nothing to change"
    );
    // Evidence still wins: a worktree the shim made is managed whatever its age.
    assert_eq!(c(&shim, C::Unknown, on).map(|x| x.0), Some(C::Managed));
    assert_eq!(
        c(&Origin::Primary, C::Unknown, on).map(|x| x.1),
        Some(Why::PrimaryCheckout)
    );
    assert_eq!(c(&Origin::Unknown, C::Missed, on), None);
}

// ---- the install date (owner spec 2026-12-08) --------------------------------------

fn now_s() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

#[test]
fn a_worktree_made_before_the_install_date_is_unmanaged_not_missed() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let repo = sb.enroll(&mut reg, &main);
    enabled(&repo);
    let old = sb.bypass(&main, "wts/old", "old");
    // Tadpole was "installed" an hour after plain Git made it.
    reg.set_installed_at_once(now_s() + 3600).unwrap();

    let changes = sb.pass(&mut reg);

    assert_eq!(row_at(&reg, &repo, &old).coverage, Coverage::Unmanaged);
    assert!(changes.iter().all(|c| c.to != Coverage::Missed));
    assert!(changes
        .iter()
        .any(|c| c.why == Why::CreatedBeforeInstall && c.worktree == row_at(&reg, &repo, &old).id));
    assert!(sb.pass(&mut reg).is_empty(), "idempotent");
}

#[test]
fn a_worktree_made_after_the_install_date_is_missed_as_before() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let repo = sb.enroll(&mut reg, &main);
    enabled(&repo);
    reg.set_installed_at_once(now_s() - 3600).unwrap();
    let fresh = sb.bypass(&main, "wts/fresh", "fresh");
    sb.pass(&mut reg);
    assert_eq!(row_at(&reg, &repo, &fresh).coverage, Coverage::Missed);
}

#[test]
fn with_no_install_date_nothing_changes() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let repo = sb.enroll(&mut reg, &main);
    enabled(&repo);
    let wt = sb.bypass(&main, "wts/wt", "wt");
    assert_eq!(reg.installed_at().unwrap(), None);
    sb.pass(&mut reg);
    assert_eq!(row_at(&reg, &repo, &wt).coverage, Coverage::Missed);
}

#[test]
fn a_miss_recorded_before_the_date_was_known_is_withdrawn_for_an_old_worktree() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let repo = sb.enroll(&mut reg, &main);
    enabled(&repo);
    let old = sb.bypass(&main, "wts/old", "old");
    sb.pass(&mut reg);
    assert_eq!(row_at(&reg, &repo, &old).coverage, Coverage::Missed);
    // The upgrade records the date; the next pass clears the old miss.
    reg.set_installed_at_once(now_s() + 3600).unwrap();
    sb.pass(&mut reg);
    assert_eq!(row_at(&reg, &repo, &old).coverage, Coverage::Unmanaged);
}

#[test]
fn a_worktree_the_shim_made_is_managed_whatever_the_date_says() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let repo = sb.enroll(&mut reg, &main);
    enabled(&repo);
    let through = sb.through_shim(&main, "wts/through", "through");
    // A clock set far into the future at install: the date is later than everything.
    reg.set_installed_at_once(now_s() + 10 * 365 * 86_400)
        .unwrap();
    sb.pass(&mut reg);
    assert_eq!(row_at(&reg, &repo, &through).coverage, Coverage::Managed);
}

#[test]
fn a_clock_set_back_after_install_does_not_hide_a_new_miss() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let repo = sb.enroll(&mut reg, &main);
    enabled(&repo);
    // The date was recorded long ago; "now" on the disk is much later than it, whatever
    // the clock reads today.
    reg.set_installed_at_once(1_000).unwrap();
    let wt = sb.bypass(&main, "wts/wt", "wt");
    sb.pass(&mut reg);
    assert_eq!(row_at(&reg, &repo, &wt).coverage, Coverage::Missed);
}

#[test]
fn each_repository_has_its_own_cutoff_and_a_worktree_between_the_dates_is_legacy() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let (ma, mb) = (sb.repo("a"), sb.repo("b"));
    let (ra, rb) = (sb.enroll(&mut reg, &ma), sb.enroll(&mut reg, &mb));
    enabled(&ra);
    enabled(&rb);
    let (wa, wb) = (
        sb.bypass(&ma, "wts/a1", "a1"),
        sb.bypass(&mb, "wts/b1", "b1"),
    );
    // Installed an hour ago, so both worktrees are newer than the install. Repository A
    // was added before they were made; repository B only an hour from now.
    reg.set_installed_at_once(now_s() - 3600).unwrap();
    set_enrolled(&mut reg, &ra, now_s() - 1800);
    set_enrolled(&mut reg, &rb, now_s() + 3600);

    let changes = sb.pass(&mut reg);

    assert_eq!(row_at(&reg, &ra, &wa).coverage, Coverage::Missed);
    assert_eq!(row_at(&reg, &rb, &wb).coverage, Coverage::Unmanaged);
    let why = changes
        .iter()
        .find(|c| c.worktree == row_at(&reg, &rb, &wb).id)
        .unwrap()
        .why;
    assert_eq!(why, Why::CreatedBeforeRepository, "newer than the install");
}

#[test]
fn a_worktree_older_than_the_install_reads_before_install_whatever_the_repository_says() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("a");
    let repo = sb.enroll(&mut reg, &main);
    enabled(&repo);
    let wt = sb.bypass(&main, "wts/a1", "a1");
    reg.set_installed_at_once(now_s() + 3600).unwrap();
    set_enrolled(&mut reg, &repo, now_s() + 7200);
    let changes = sb.pass(&mut reg);
    assert_eq!(
        changes
            .iter()
            .find(|c| c.worktree == row_at(&reg, &repo, &wt).id)
            .unwrap()
            .why,
        Why::CreatedBeforeInstall
    );
}

#[test]
fn an_enrollment_date_earlier_than_the_install_changes_nothing() {
    // A clock that was wrong when the repository was added: the install date still rules.
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("a");
    let repo = sb.enroll(&mut reg, &main);
    enabled(&repo);
    let wt = sb.bypass(&main, "wts/a1", "a1");
    reg.set_installed_at_once(now_s() + 3600).unwrap();
    set_enrolled(&mut reg, &repo, 10);
    sb.pass(&mut reg);
    assert_eq!(row_at(&reg, &repo, &wt).coverage, Coverage::Unmanaged);
}

#[test]
fn an_unknown_enrollment_date_leaves_the_install_date_alone() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("a");
    let repo = sb.enroll(&mut reg, &main);
    enabled(&repo);
    let wt = sb.bypass(&main, "wts/a1", "a1");
    reg.set_installed_at_once(now_s() - 3600).unwrap();
    // The date is forgotten (a v1 or rebuilt row).
    clear_enrolled(&mut reg, &repo);
    sb.pass(&mut reg);
    assert_eq!(row_at(&reg, &repo, &wt).coverage, Coverage::Missed);
}

/// The enrollment date can be recorded once; tests that need a chosen one clear it first.
fn set_enrolled(reg: &mut Registry, repo: &RepoRecord, at: i64) {
    clear_enrolled(reg, repo);
    assert!(reg.set_enrolled_at_once(&repo.id, at).unwrap());
}

fn clear_enrolled(reg: &mut Registry, repo: &RepoRecord) {
    reg.clear_enrolled_at_for_test(&repo.id);
}

// ---- the counting window ---------------------------------------------------------

#[test]
fn the_window_is_seven_days_half_open_and_ignores_the_future() {
    let now = 10_000_000;
    assert_eq!(WINDOW_SECS, 604_800);
    assert!(in_window(now, now), "now is in");
    assert!(in_window(now - WINDOW_SECS + 1, now));
    assert!(
        !in_window(now - WINDOW_SECS, now),
        "exactly one window old is out"
    );
    assert!(!in_window(now + 1, now), "the future is not counted yet");
    assert!(in_window(i64::MIN + 1, i64::MIN + 1));
}

fn repo_id(s: &str) -> RepoId {
    RepoId::new(s)
}

#[test]
fn delegations_are_counted_per_repository_and_reason_inside_the_window() {
    let (a, b) = (repo_id("repo_a"), repo_id("repo_b"));
    let now = 2_000_000;
    let mut l = Ledger::new();
    l.record_delegated(&a, DelegateReason::PostCheckoutHook, now - 10, now);
    l.record_delegated(&a, DelegateReason::PostCheckoutHook, now - 5, now);
    l.record_delegated(&a, DelegateReason::ForceFlag, now - 5, now);
    l.record_delegated(&b, DelegateReason::NoSource, now, now);
    l.record_created(&a, now - 1, now);
    l.record_created(&a, now - 2, now);
    l.record_created(&a, now - 3, now);

    assert_eq!(
        l.counts(now),
        vec![
            DelegationCount {
                repo: a.clone(),
                reason: DelegateReason::ForceFlag,
                count: 1
            },
            DelegationCount {
                repo: a.clone(),
                reason: DelegateReason::PostCheckoutHook,
                count: 2
            },
            DelegationCount {
                repo: b.clone(),
                reason: DelegateReason::NoSource,
                count: 1
            },
        ]
    );
    let rate = l.rate(&a, now);
    assert_eq!(
        rate,
        Rate {
            created: 3,
            delegated: 3
        }
    );
    assert_eq!(rate.delegate_fraction(), Some(0.5));
    assert_eq!(Rate::default().delegate_fraction(), None);
    assert_eq!(l.rate(&repo_id("unknown"), now), Rate::default());
}

#[test]
fn events_age_out_at_the_window_edge_and_the_future_waits() {
    let a = repo_id("repo_a");
    let t0 = 1_000_000;
    let mut l = Ledger::new();
    l.record_delegated(&a, DelegateReason::Submodules, t0, t0);
    // Inside until exactly one window later.
    assert_eq!(l.counts(t0 + WINDOW_SECS - 1).len(), 1);
    assert!(l.counts(t0 + WINDOW_SECS).is_empty());
    // Before it happened: not counted.
    assert!(l.counts(t0 - 1).is_empty());
    // A newer event drops the aged one from memory too.
    let later = t0 + WINDOW_SECS + 5;
    l.record_delegated(&a, DelegateReason::Submodules, later, later);
    assert_eq!(l.events.len(), 1);
    assert_eq!(l.counts(later)[0].count, 1);
}

#[test]
fn the_ledger_is_bounded() {
    let a = repo_id("repo_a");
    let mut l = Ledger::new();
    for _ in 0..MAX_EVENTS + 10 {
        l.record_created(&a, 5, 5);
    }
    assert_eq!(l.events.len(), MAX_EVENTS);
}

#[test]
fn a_full_ledger_drops_the_oldest_event_first() {
    let oldest = repo_id("repo_oldest");
    let newest = repo_id("repo_newest");
    let now = 8_000_000;
    let mut l = Ledger::new();
    l.record_delegated(&oldest, DelegateReason::ForceFlag, now - 10, now);
    for _ in 0..MAX_EVENTS - 1 {
        l.record_delegated(&newest, DelegateReason::NoSource, now, now);
    }
    assert_eq!(l.events.len(), MAX_EVENTS);
    assert_eq!(
        l.counts(now)
            .iter()
            .map(|c| (c.repo.clone(), c.reason, c.count))
            .collect::<Vec<_>>(),
        vec![
            (
                newest.clone(),
                DelegateReason::NoSource,
                MAX_EVENTS as u64 - 1
            ),
            (oldest.clone(), DelegateReason::ForceFlag, 1),
        ],
        "at the cap both the oldest and the newest events are still kept"
    );

    // One event over the cap: the oldest goes, the newest stays.
    l.record_delegated(&newest, DelegateReason::NoSource, now, now);
    assert_eq!(l.events.len(), MAX_EVENTS);
    assert_eq!(
        l.counts(now),
        vec![DelegationCount {
            repo: newest,
            reason: DelegateReason::NoSource,
            count: MAX_EVENTS as u64,
        }],
        "the oldest event is the one dropped"
    );
}

// ---- launchers -----------------------------------------------------------------

#[test]
fn every_launcher_is_missed_until_observed_and_again_when_stale() {
    let now = 5_000_000;
    let mut book = LauncherBook::new();
    let all_missed = book.report(now);
    assert_eq!(all_missed.len(), Launcher::ALL.len());
    assert!(all_missed.iter().all(|(_, c)| *c == Coverage::Missed));

    book.observe(Launcher::ClaudeCli, now - 100, now);
    let r = book.report(now);
    assert_eq!(
        r.iter()
            .filter(|(_, c)| *c == Coverage::Managed)
            .map(|(l, _)| *l)
            .collect::<Vec<_>>(),
        vec![Launcher::ClaudeCli]
    );
    // Older observation does not move a newer one back.
    book.observe(Launcher::ClaudeCli, now - 200, now);
    assert_eq!(
        book.report(now)[1],
        (Launcher::ClaudeCli, Coverage::Managed)
    );
    // A week later with no new hit, it is Missed again.
    assert_eq!(
        book.report(now - 100 + WINDOW_SECS)[1],
        (Launcher::ClaudeCli, Coverage::Missed)
    );
}

#[test]
fn an_older_launcher_hit_does_not_replace_a_newer_one() {
    let now = 7_000_000;
    let mut book = LauncherBook::new();
    book.observe(Launcher::ClaudeCli, now - 100, now);
    book.observe(Launcher::ClaudeCli, now - 200, now);
    // Just before the newer hit ages out, the older hit is already stale: only the
    // newer one can keep the launcher Managed here.
    let query = now - 100 + WINDOW_SECS - 1;
    let claude = |book: &LauncherBook, at| {
        book.report(at)
            .into_iter()
            .find(|(l, _)| *l == Launcher::ClaudeCli)
            .unwrap()
            .1
    };
    assert_eq!(
        claude(&book, query),
        Coverage::Managed,
        "the newer hit was not overwritten by the older one"
    );
    assert_eq!(
        claude(&book, query + 1),
        Coverage::Missed,
        "once the newer hit ages out it is Missed"
    );
}

#[test]
fn the_launcher_names_are_the_catalog_names_and_the_first_four_keep_their_places() {
    // The first four are the first release's and keep their order (reports and tests index them).
    let first: Vec<&str> = Launcher::ALL[..4].iter().map(|l| l.wire_name()).collect();
    assert_eq!(
        first,
        [
            "orchestrator",
            "claude_cli",
            "codex_desktop",
            "plain_terminal"
        ]
    );
    let all: Vec<&str> = Launcher::ALL.iter().map(|l| l.wire_name()).collect();
    for want in [
        "claude_desktop",
        "codex_cli",
        "opencode",
        "cursor",
        "vscode",
        "jetbrains",
    ] {
        assert!(all.contains(&want), "{want}");
    }
    let unique: std::collections::HashSet<_> = all.iter().collect();
    assert_eq!(unique.len(), all.len());
}

// ---- wire forms ------------------------------------------------------------------

fn schema() -> Value {
    serde_json::from_str(include_str!("../../../../api/schema.json")).unwrap()
}

fn validate(def: &str, instance: &Value) {
    let s = schema();
    let composed = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$defs": s["$defs"],
        "$ref": format!("#/$defs/{def}"),
    });
    let v = jsonschema::validator_for(&composed).unwrap();
    let errors: Vec<String> = v.iter_errors(instance).map(|e| e.to_string()).collect();
    assert!(errors.is_empty(), "{def}: {errors:?} for {instance}");
}

const ALL_REASONS: [DelegateReason; 17] = [
    DelegateReason::ForceFlag,
    DelegateReason::ResetBranchFlag,
    DelegateReason::OrphanFlag,
    DelegateReason::NoCheckoutFlag,
    DelegateReason::SparseCheckout,
    DelegateReason::PartialClone,
    DelegateReason::Submodules,
    DelegateReason::TransformingAttributes,
    DelegateReason::TransformingConfig,
    DelegateReason::PostCheckoutHook,
    DelegateReason::HooksUnresolved,
    DelegateReason::StaleFacts,
    DelegateReason::FactsUnavailable,
    DelegateReason::StartPointMoved,
    DelegateReason::NoSource,
    DelegateReason::VolumeUnsupported,
    DelegateReason::VolumeUnknown,
];

#[test]
fn reason_names_are_exactly_the_schema_enum() {
    let s = schema();
    let mut declared: Vec<String> = s["$defs"]["DelegateReason"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    let mut ours: Vec<String> = ALL_REASONS
        .iter()
        .map(|r| reason_wire_name(*r).to_owned())
        .collect();
    declared.sort();
    ours.sort();
    assert_eq!(ours, declared);
}

#[test]
fn wire_values_validate_against_the_schema() {
    let a = RepoId::new("repo_0123456789abcdef0123456789abcdef");
    let now = 3_000_000;
    let mut l = Ledger::new();
    for r in ALL_REASONS {
        l.record_delegated(&a, r, now - 1, now);
    }
    let Value::Array(items) = l.to_value(now) else {
        panic!("array")
    };
    assert_eq!(items.len(), ALL_REASONS.len());
    for item in &items {
        validate("DelegationCount", item);
    }

    let mut book = LauncherBook::new();
    book.observe(Launcher::Orchestrator, now, now);
    let Value::Array(items) = book.to_value(now) else {
        panic!("array")
    };
    assert_eq!(items.len(), Launcher::ALL.len());
    for item in &items {
        validate("LauncherCoverage", item);
    }
    assert_eq!(items[0]["coverage"]["state"], "managed");
    assert_eq!(items[1]["coverage"]["state"], "missed");
}

// ---- a bad timestamp cannot rewrite the window (review of #83) ---------------------

#[test]
fn a_far_future_event_does_not_erase_earlier_ones() {
    let a = repo_id("repo_a");
    let now = 4_000_000;
    let mut l = Ledger::new();
    l.record_delegated(&a, DelegateReason::ForceFlag, now - 100, now);
    l.record_created(&a, now - 50, now);
    // Clock skew: stamped a year ahead.
    l.record_delegated(&a, DelegateReason::NoSource, now + 365 * 24 * 3600, now);
    l.record_created(&a, i64::MAX, now);

    // Real events still count, and the bad ones count as happening now.
    assert_eq!(
        l.rate(&a, now),
        Rate {
            created: 2,
            delegated: 2
        }
    );
    let by_reason: Vec<_> = l.counts(now).iter().map(|c| (c.reason, c.count)).collect();
    assert_eq!(
        by_reason,
        vec![
            (DelegateReason::ForceFlag, 1),
            (DelegateReason::NoSource, 1)
        ]
    );
    // And later, when the clock has caught up, nothing was lost early.
    assert_eq!(l.rate(&a, now + 3600).created, 2);
}

#[test]
fn a_future_launcher_hit_does_not_pin_last_seen() {
    let now = 6_000_000;
    let mut book = LauncherBook::new();
    book.observe(Launcher::CodexDesktop, now - 10, now);
    book.observe(Launcher::CodexDesktop, now + 100 * WINDOW_SECS, now);
    // Clamped to now: a week later it is stale like any other hit, not a century later.
    assert_eq!(
        book.report(now)[2],
        (Launcher::CodexDesktop, Coverage::Managed)
    );
    assert_eq!(
        book.report(now + WINDOW_SECS)[2],
        (Launcher::CodexDesktop, Coverage::Missed)
    );
}
