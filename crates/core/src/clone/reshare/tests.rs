//! Tests for reversible re-share (item 1.10). All run in disposable
//! directories or isolated `hdiutil` images.

use super::*;
use crate::backend::StorageBackend;
use crate::clone::backend::tests::{created, noise, volume_or_skip, Fx};
use crate::clone::backend::{expectation_of, CloneBackend, CreateOptions};
use crate::clone::idle::{self, Busy, Idle, IdlePolicy, UnknownReason};
use crate::types::{BackendError, Candidate, JournalState, ReshareOutcome, SkipReason, ViewHandle};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use treepool_conformance::physical::physical_extents;

const A: &str = "src/a.txt"; // 70,000 bytes of noise(1, ..), also in the main checkout
const B: &str = "src/b.txt"; // 5,000 bytes of noise(2, ..)

fn fast() -> ReshareConfig {
    ReshareConfig {
        settle: Duration::ZERO,
        grace: Duration::from_millis(40),
        // The lenient policy: system agents of this user hold files in
        // protected caches that the kernel will not describe.
        ignore_unreadable: true,
    }
}

/// Everything is idle: only the stat checks guard the swap.
fn yes() -> IdleCheck {
    Arc::new(|_, _| Idle::Yes)
}

/// The real detector with `IdlePolicy::IgnoreUnreadableOtherUid`, and what is
/// still `Unknown` read as `Yes`. The policy alone still answers `Unknown`
/// on a Mac where system agents of the same user hold files in protected
/// caches (see `lenient_policy_alone_is_unknown_on_this_machine`); a positive
/// `No` still wins. The per-file scan, run with `ignore_unreadable`, is what
/// guards each swap.
fn lenient() -> IdleCheck {
    Arc::new(|wt, settle| {
        match idle::is_idle_with_policy(wt, settle, IdlePolicy::IgnoreUnreadableOtherUid) {
            Idle::No(b) => Idle::No(b),
            _ => Idle::Yes,
        }
    })
}

struct Setup {
    fx: Fx,
    b: CloneBackend,
    view: ViewHandle,
    _gate: Gate,
}

/// Keeps two kinds of test apart. A child parked before its `exec` (see
/// `Lingering`) holds a copy of every descriptor open in the process at its
/// fork, for as long as it is parked; every other test here must not have a
/// file open then, or its file looks held for the whole time. Ordinary tests
/// hold the gate shared for their life, the parking tests hold it exclusively.
/// (Other modules' tests fork too, but only for milliseconds and never hold
/// these files; that is the transient the retries below absorb.)
static FORK_GATE: std::sync::RwLock<()> = std::sync::RwLock::new(());

thread_local! {
    static HOLDS_GATE_EXCLUSIVELY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

enum Gate {
    Shared(#[allow(dead_code)] std::sync::RwLockReadGuard<'static, ()>),
    /// This thread already holds the gate exclusively.
    Covered,
}

impl Gate {
    fn shared() -> Self {
        if HOLDS_GATE_EXCLUSIVELY.get() {
            Gate::Covered
        } else {
            Gate::Shared(
                FORK_GATE
                    .read()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            )
        }
    }
}

struct ExclusiveGate(#[allow(dead_code)] std::sync::RwLockWriteGuard<'static, ()>);

fn exclusive_gate() -> ExclusiveGate {
    let guard = FORK_GATE
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    HOLDS_GATE_EXCLUSIVELY.set(true);
    ExclusiveGate(guard)
}

impl Drop for ExclusiveGate {
    fn drop(&mut self) {
        HOLDS_GATE_EXCLUSIVELY.set(false);
    }
}

fn setup(label: &str, idle: IdleCheck) -> Setup {
    let fx = Fx::new(label);
    let b = fx
        .backend()
        .with_reshare_config(fast())
        .with_idle_check(idle);
    let view = created(
        b.create(&fx.detached("v"), &CreateOptions::default())
            .unwrap(),
    );
    Setup {
        fx,
        b,
        view,
        _gate: Gate::shared(),
    }
}

impl Setup {
    fn path(&self, rel: &str) -> PathBuf {
        self.view.path.join(rel)
    }

    /// Breaks sharing the way a restore or rewrite does: same bytes, new file.
    fn duplicate(&self, rel: &str) -> Candidate {
        let p = self.path(rel);
        let bytes = fs::read(&p).unwrap();
        let mode = fs::metadata(&p).unwrap().mode();
        fs::remove_file(&p).unwrap();
        fs::write(&p, &bytes).unwrap();
        fs::set_permissions(
            &p,
            std::os::unix::fs::PermissionsExt::from_mode(mode & 0o7777),
        )
        .unwrap();
        self.candidate(rel)
    }

    fn candidate(&self, rel: &str) -> Candidate {
        Candidate {
            view: self.view.clone(),
            rel_path: PathBuf::from(rel),
            observed: expectation_of(&fs::symlink_metadata(self.path(rel)).unwrap()),
        }
    }

    fn reshare(&self, c: &Candidate) -> ReshareOutcome {
        self.b.reshare(c, &c.observed).unwrap()
    }

    fn shares_with_main(&self, rel: &str) -> bool {
        physical_extents(&self.path(rel)).unwrap()
            == physical_extents(&self.fx.main.join(rel)).unwrap()
    }

    fn swap_root(&self) -> PathBuf {
        self.fx.common_dir().join("treepool/swap")
    }

    fn conflict_root(&self) -> PathBuf {
        self.fx.common_dir().join("treepool/conflicts")
    }

    /// Files in a directory tree, not directories.
    fn files_under(root: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(d) = stack.pop() {
            let Ok(rd) = fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    stack.push(e.path());
                } else {
                    out.push(e.path());
                }
            }
        }
        out.sort();
        out
    }

    /// Originals kept aside right now.
    fn swapped_files(&self) -> Vec<PathBuf> {
        Self::files_under(&self.swap_root())
    }

    fn leftovers(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![self.view.path.clone()];
        while let Some(d) = stack.pop() {
            let Ok(rd) = fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name == ".git" {
                    continue;
                }
                if name.starts_with(".treepool-") {
                    out.push(name.clone());
                }
                if e.file_type().unwrap().is_dir() {
                    stack.push(e.path());
                }
            }
        }
        if !self.swapped_files().is_empty() {
            out.push("original left in the swap directory".into());
        }
        let ops = self.fx.common_dir().join("treepool/ops");
        if fs::read_dir(&ops).map_or(0, Iterator::count) != 0 {
            out.push("operation record".into());
        }
        out
    }

    /// The file at `rel` and every conflict copy of it, as bytes.
    fn copies(&self, rel: &str) -> Vec<Vec<u8>> {
        let target = self.path(rel);
        let name = target.file_name().unwrap().to_string_lossy().into_owned();
        let mut out = Vec::new();
        if let Ok(b) = fs::read(&target) {
            out.push(b);
        }
        for f in Self::files_under(&self.conflict_root()) {
            let n = f.file_name().unwrap().to_string_lossy().into_owned();
            if n.ends_with(&format!("-{name}")) {
                out.push(fs::read(f).unwrap());
            }
        }
        out
    }
}

fn set_hook(s: &Setup, f: impl Fn(Phase, &Path) + Send + Sync + 'static) {
    s.b.set_reshare_hook(Box::new(f));
}

/// How many fresh fixtures a scenario may use while the file looks held.
///
/// Why a file can look held for a moment: `reshare` scans every process's open
/// files, and a test thread in this same binary may `fork` a child (`git`, a
/// helper) while the file is open. Until that child `exec`s it holds a copy of
/// every descriptor, and the scan rightly reports the file as held. The window
/// is the time `Command::spawn` takes to return (fork to exec): measured at
/// median 1.0 ms, p99 2.3 ms, max 6.1 ms over 1,600 spawns at load average 28
/// to 31 (docs/gates/evidence/flakes.md [measured]). A fresh fixture takes far
/// longer than that to build, so a second attempt is already outside the
/// window; five is the bound. A holder that is really there (the next test)
/// holds on every attempt, so the answer is never softened.
const TRANSIENT_HOLD_ATTEMPTS: usize = 5;

/// Runs `step` on a fresh fixture until its outcome is not `NotIdle`, at most
/// `TRANSIENT_HOLD_ATTEMPTS` times, and returns the last fixture, outcome and
/// what the step reported. A fresh fixture each time, not a second `reshare`
/// on the same one: a refusal after the swap has already journaled it and
/// changed ctime, and the callers assert the journal of exactly one operation.
fn until_not_transiently_held<T>(
    label: &str,
    mut step: impl FnMut(&Setup, usize) -> (ReshareOutcome, T),
) -> (Setup, ReshareOutcome, T) {
    let mut attempt = 0;
    loop {
        let s = setup(label, yes());
        let (out, extra) = step(&s, attempt);
        attempt += 1;
        let held = matches!(
            out,
            ReshareOutcome::Skipped {
                reason: SkipReason::NotIdle
            }
        );
        if !held || attempt == TRANSIENT_HOLD_ATTEMPTS {
            if held {
                eprintln!("{label}: still NotIdle after {attempt} fresh fixtures");
            }
            return (s, out, extra);
        }
        eprintln!("{label}: NotIdle on attempt {attempt}, trying a fresh fixture");
    }
}

fn append(path: &Path, text: &[u8]) {
    let mut f = OpenOptions::new().append(true).open(path).unwrap();
    f.write_all(text).unwrap();
}

fn a_bytes() -> Vec<u8> {
    noise(1, 70_000)
}

fn b_bytes() -> Vec<u8> {
    noise(2, 5_000)
}

// ---------------------------------------------------------------------------
// The happy path
// ---------------------------------------------------------------------------

#[test]
fn a_rewritten_copy_is_shared_again_and_nothing_is_left_behind() {
    let (s, out, (before, main_before)) = until_not_transiently_held("happy", |s, _| {
        let c = s.duplicate(A);
        assert!(
            !s.shares_with_main(A),
            "the rewrite must have broken sharing"
        );
        let before = fs::metadata(s.path(A)).unwrap();
        let main_before = fs::read(s.fx.main.join(A)).unwrap();
        (s.reshare(&c), (before, main_before))
    });
    assert_eq!(out, ReshareOutcome::Shared { bytes: 70_000 });

    assert!(s.shares_with_main(A), "must share extents with the base");
    assert_eq!(fs::read(s.path(A)).unwrap(), a_bytes());
    let after = fs::metadata(s.path(A)).unwrap();
    assert_eq!(after.mode(), before.mode(), "mode preserved");
    assert_eq!(
        (after.mtime(), after.mtime_nsec()),
        (before.mtime(), before.mtime_nsec()),
        "mtime preserved so build tools see no edit"
    );
    assert_eq!(
        fs::read(s.fx.main.join(A)).unwrap(),
        main_before,
        "base untouched"
    );
    assert_eq!(s.leftovers(), Vec::<String>::new());
    assert_eq!(s.fx.g(&s.view.path, &["status", "--porcelain=v1"]), "");
    // Journaled: swap then verify, each Intent then Done, one operation.
    let entries = s.b.journal(&s.fx.repo_id()).unwrap();
    let steps: Vec<(String, JournalState)> = crate::backend::JournalReader::entries(&entries)
        .unwrap()
        .into_iter()
        .skip(12) // the creation operation
        .map(|e| (e.step, e.state))
        .collect();
    assert_eq!(
        steps,
        vec![
            ("swap".to_string(), JournalState::Intent),
            ("swap".to_string(), JournalState::Done),
            ("verify".to_string(), JournalState::Intent),
            ("verify".to_string(), JournalState::Done),
        ]
    );
}

#[test]
fn executable_files_keep_their_mode() {
    let s = setup("exec", yes());
    let c = s.duplicate("bin/run.sh");
    // Tiny files may have no mappable extents; the swap still has to be safe.
    let out = s.reshare(&c);
    assert!(
        matches!(
            out,
            ReshareOutcome::Shared { .. } | ReshareOutcome::Skipped { .. }
        ),
        "{out:?}"
    );
    assert_eq!(
        fs::metadata(s.path("bin/run.sh")).unwrap().mode() & 0o7777,
        0o755
    );
    assert_eq!(
        fs::read(s.path("bin/run.sh")).unwrap(),
        b"#!/bin/sh\necho hi\n"
    );
}

#[test]
fn a_batch_shares_every_file_in_one_swap_and_one_verify_step() {
    let s = setup("batch", yes());
    let ca = s.duplicate(A);
    let cb = s.duplicate(B);
    let outs =
        s.b.reshare_many(
            &s.view,
            &[
                (ca.rel_path.clone(), ca.observed),
                (cb.rel_path.clone(), cb.observed),
            ],
        )
        .unwrap();
    assert_eq!(
        outs,
        vec![
            ReshareOutcome::Shared { bytes: 70_000 },
            ReshareOutcome::Shared { bytes: 5_000 }
        ]
    );
    assert!(s.shares_with_main(A) && s.shares_with_main(B));
    assert_eq!(s.leftovers(), Vec::<String>::new());
    // One operation for both files: a single swap step and a single verify
    // step, so one grace period and one scan, not one per file.
    let journal = s.b.journal(&s.fx.repo_id()).unwrap();
    let steps: Vec<(String, JournalState)> = crate::backend::JournalReader::entries(&journal)
        .unwrap()
        .into_iter()
        .skip(12)
        .map(|e| (e.step, e.state))
        .collect();
    assert_eq!(
        steps,
        vec![
            ("swap".to_string(), JournalState::Intent),
            ("swap".to_string(), JournalState::Done),
            ("verify".to_string(), JournalState::Intent),
            ("verify".to_string(), JournalState::Done),
        ]
    );
}

// ---------------------------------------------------------------------------
// Refusals: every skip is typed and nothing is touched
// ---------------------------------------------------------------------------

fn untouched(s: &Setup, rel: &str, c: &Candidate) {
    let m = fs::symlink_metadata(s.path(rel)).unwrap();
    assert_eq!(
        expectation_of(&m),
        c.observed,
        "{rel} must not have been touched"
    );
    assert_eq!(s.leftovers(), Vec::<String>::new());
}

#[test]
fn a_busy_or_unreadable_worktree_is_never_touched() {
    let s = setup("gate", Arc::new(|_, _| Idle::No(Busy::RecentChange)));
    let c = s.duplicate(A);
    let ino = fs::metadata(s.path(A)).unwrap().ino();
    assert_eq!(
        s.reshare(&c),
        ReshareOutcome::Skipped {
            reason: SkipReason::NotIdle
        }
    );
    let s2 = Setup {
        b: s.fx
            .backend()
            .with_reshare_config(fast())
            .with_idle_check(Arc::new(|_, _| Idle::Unknown(UnknownReason::Permission))),
        ..s
    };
    assert_eq!(
        s2.reshare(&c),
        ReshareOutcome::Skipped {
            reason: SkipReason::IdleUnknown
        }
    );
    assert_eq!(fs::metadata(s2.path(A)).unwrap().ino(), ino);
    untouched(&s2, A, &c);
}

#[test]
fn a_held_file_handle_is_seen_by_the_real_detector() {
    let s = setup("held", lenient());
    let c = s.duplicate(A);
    let held = OpenOptions::new().read(true).open(s.path(A)).unwrap();
    assert_eq!(
        s.reshare(&c),
        ReshareOutcome::Skipped {
            reason: SkipReason::NotIdle
        }
    );
    untouched(&s, A, &c);
    drop(held);
    assert_eq!(s.reshare(&c), ReshareOutcome::Shared { bytes: 70_000 });
}

#[test]
fn stale_expectations_and_non_candidates_are_refused() {
    let s = setup("refuse", yes());
    let c = s.duplicate(A);
    let stale = Expectation {
        size: c.observed.size + 1,
        ..c.observed
    };
    assert_eq!(
        s.b.reshare(&c, &stale).unwrap(),
        ReshareOutcome::Skipped {
            reason: SkipReason::ChangedSinceObserved
        }
    );
    // Changed on disk after it was observed.
    append(&s.path(A), b"x");
    assert_eq!(
        s.reshare(&c),
        ReshareOutcome::Skipped {
            reason: SkipReason::ChangedSinceObserved
        }
    );
    let ghost = Candidate {
        rel_path: PathBuf::from("untracked.txt"),
        ..c.clone()
    };
    fs::write(s.path("untracked.txt"), b"x").unwrap();
    assert_eq!(
        s.reshare(&ghost),
        ReshareOutcome::Skipped {
            reason: SkipReason::NotACandidate
        }
    );
    let escape = Candidate {
        rel_path: PathBuf::from("../v2/x"),
        ..c
    };
    assert_eq!(
        s.reshare(&escape),
        ReshareOutcome::Skipped {
            reason: SkipReason::NotACandidate
        }
    );
}

#[test]
fn files_without_an_identical_base_are_skipped_with_the_right_reason() {
    let s = setup("bases", yes());
    // Edited: a base exists at the path but differs.
    append(&s.path(B), b"edit");
    let edited = s.candidate(B);
    assert_eq!(
        s.reshare(&edited),
        ReshareOutcome::Skipped {
            reason: SkipReason::ContentMismatch
        }
    );
    untouched(&s, B, &edited);
    // Tracked only here: nowhere to share from.
    fs::write(s.path("only-here.txt"), noise(9, 9_000)).unwrap();
    s.fx.g(&s.view.path, &["add", "only-here.txt"]);
    let only = s.candidate("only-here.txt");
    assert_eq!(
        s.reshare(&only),
        ReshareOutcome::Skipped {
            reason: SkipReason::NoMatchingBase
        }
    );
    // Already shared by creation.
    assert_eq!(
        s.reshare(&s.candidate(A)),
        ReshareOutcome::Skipped {
            reason: SkipReason::AlreadyShared
        }
    );
    // Empty file: nothing to share.
    assert_eq!(
        s.reshare(&s.candidate("empty.txt")),
        ReshareOutcome::Skipped {
            reason: SkipReason::NoMatchingBase
        }
    );
}

#[test]
fn transformed_files_and_hard_links_are_skipped() {
    let s = setup("transform", yes());
    let c = s.duplicate(A);
    fs::write(s.path(".gitattributes"), "*.txt filter=lfs\n").unwrap();
    s.fx.g(&s.view.path, &["add", ".gitattributes"]);
    assert_eq!(
        s.reshare(&c),
        ReshareOutcome::Skipped {
            reason: SkipReason::Transformed
        }
    );
    untouched(&s, A, &c);
    s.fx.g(&s.view.path, &["rm", "-q", "--cached", ".gitattributes"]);
    fs::remove_file(s.path(".gitattributes")).unwrap();
    // A second name for the file: swapping would break the link.
    fs::hard_link(s.path(A), s.path("link-to-a")).unwrap();
    let c = s.candidate(A);
    assert_eq!(
        s.reshare(&c),
        ReshareOutcome::Skipped {
            reason: SkipReason::Unsupported
        }
    );
    untouched(&s, A, &c);
}

#[test]
fn a_symlink_is_not_a_regular_file() {
    let s = setup("symlink", yes());
    let c = s.duplicate(A);
    fs::remove_file(s.path(A)).unwrap();
    std::os::unix::fs::symlink("b.txt", s.path(A)).unwrap();
    assert_eq!(
        s.b.reshare(&c, &c.observed).unwrap(),
        ReshareOutcome::Skipped {
            reason: SkipReason::NotRegularFile
        }
    );
}

#[test]
fn two_operations_on_one_view_never_overlap() {
    use std::sync::mpsc;
    let s = setup("overlap", yes());
    let c1 = s.duplicate(A);
    let c2 = s.candidate(B);
    let (in_window_tx, in_window_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let (in_window_tx, release_rx) = (Mutex::new(in_window_tx), Mutex::new(release_rx));
    let first = AtomicBool::new(true);
    set_hook(&s, move |phase, _| {
        if phase == Phase::AfterSwap && first.swap(false, Ordering::SeqCst) {
            // The other caller runs while this swap is in flight.
            in_window_tx.lock().unwrap().send(()).unwrap();
            let _ = release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10));
        }
    });
    std::thread::scope(|sc| {
        let h = sc.spawn(|| s.b.reshare(&c1, &c1.observed));
        in_window_rx
            .recv_timeout(Duration::from_secs(120))
            .expect("the first operation never reached its swap");
        let second = s.b.reshare(&c2, &c2.observed);
        release_tx.send(()).unwrap();
        assert!(matches!(second, Err(BackendError::Busy)), "{second:?}");
        assert_eq!(
            h.join().unwrap().unwrap(),
            ReshareOutcome::Shared { bytes: 70_000 }
        );
    });
    assert_eq!(s.leftovers(), Vec::<String>::new());
}

// ---------------------------------------------------------------------------
// Races inside the window (review focus 2 and 4): no lost write, no lost data
// ---------------------------------------------------------------------------

/// What one run of the held-writer scenario saw.
struct HeldWriter {
    out: ReshareOutcome,
    /// Whether the swap began: the `BeforeSwap` hook ran, so the writer opened
    /// the file. A refusal before that (the idle gate or the scan found the
    /// file held) tested nothing about a write through a handle.
    started: bool,
    content: Vec<u8>,
    leftovers: Vec<String>,
}

/// A writer that opened the file before the swap writes into the original
/// after it. `before_reshare` runs just before the request (for a disturbance).
fn held_writer_once(idle: IdleCheck, before_reshare: impl FnOnce(&Setup)) -> HeldWriter {
    let s = setup("held-writer", idle);
    let c = s.duplicate(A);
    let target = s.path(A);
    let fd: Arc<Mutex<Option<fs::File>>> = Arc::new(Mutex::new(None));
    let started = Arc::new(AtomicBool::new(false));
    let (f2, flag) = (Arc::clone(&fd), Arc::clone(&started));
    set_hook(&s, move |phase, _| match phase {
        Phase::BeforeSwap => {
            flag.store(true, Ordering::SeqCst);
            *f2.lock().unwrap() = Some(OpenOptions::new().append(true).open(&target).unwrap());
        }
        Phase::AfterSwap => {
            f2.lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .write_all(b"<w1>")
                .unwrap();
        }
        _ => {}
    });
    before_reshare(&s);
    let out = s.reshare(&c);
    let content = fs::read(s.path(A)).unwrap();
    drop(fd.lock().unwrap().take());
    HeldWriter {
        out,
        started: started.load(Ordering::SeqCst),
        content,
        leftovers: s.leftovers(),
    }
}

/// `held_writer_once`, again on a fresh fixture while the request was refused
/// as `NotIdle` before the swap began (see `TRANSIENT_HOLD_ATTEMPTS`). A
/// refusal after the swap began is a result and is returned at once.
fn held_writer(
    make_idle: fn() -> IdleCheck,
    mut before_reshare: impl FnMut(&Setup, usize),
) -> HeldWriter {
    let mut attempt = 0;
    loop {
        let run = held_writer_once(make_idle(), |s| before_reshare(s, attempt));
        attempt += 1;
        let refused_early = !run.started
            && matches!(
                run.out,
                ReshareOutcome::Skipped {
                    reason: SkipReason::NotIdle
                }
            );
        if !refused_early || attempt == TRANSIENT_HOLD_ATTEMPTS {
            return run;
        }
        eprintln!(
            "held-writer: refused before the swap on attempt {attempt}, trying a fresh fixture"
        );
    }
}

fn assert_held_writer_undone(r: &HeldWriter) {
    assert!(
        r.started,
        "refused before the swap on every attempt, nothing was tested: {:?}",
        r.out
    );
    // The stat check and the open-file scan each catch it; either may report.
    assert!(
        matches!(
            r.out,
            ReshareOutcome::Skipped {
                reason: SkipReason::ChangedDuringSwap | SkipReason::NotIdle
            }
        ),
        "{:?}",
        r.out
    );
    let mut want = a_bytes();
    want.extend_from_slice(b"<w1>");
    assert_eq!(r.content, want, "the write is in the file");
    assert_eq!(r.leftovers, Vec::<String>::new());
}

#[test]
fn a_write_through_a_handle_opened_before_the_swap_undoes_the_swap() {
    for make_idle in [yes as fn() -> IdleCheck, lenient] {
        assert_held_writer_undone(&held_writer(make_idle, |_, _| {}));
    }
}

/// CI run 47744920787 failed this test with the outcome accepted but the write
/// missing: the file was held for a moment (a forked child that had not
/// `exec`'d), the request was refused before the swap, the hooks never ran,
/// and nothing was written. Such a run is no evidence either way.
#[test]
fn a_refusal_before_the_swap_is_retried_not_judged_in_the_held_writer_scenario() {
    let _alone = exclusive_gate();
    let mut parked = Vec::new();
    let r = held_writer(lenient, |s, attempt| {
        if attempt == 0 {
            parked.push(Lingering::start(&s.path(A)));
        }
    });
    assert_held_writer_undone(&r);
    for child in parked {
        child.finish();
    }
}

/// The narrowest window: a write reaches the hidden original after every check
/// has passed (nothing held it, nothing had changed). The last stat check
/// before the delete must see it and undo the swap.
#[test]
fn a_write_just_before_the_original_is_deleted_is_caught() {
    let s = setup("before-unlink", yes());
    let c = s.duplicate(A);
    let swap_root = s.swap_root();
    set_hook(&s, move |phase, _| {
        if phase == Phase::BeforeUnlink {
            for f in Setup::files_under(&swap_root) {
                append(&f, b"<late>");
            }
        }
    });
    let out = s.reshare(&c);
    assert_eq!(
        out,
        ReshareOutcome::Skipped {
            reason: SkipReason::ChangedDuringSwap
        }
    );
    let mut want = a_bytes();
    want.extend_from_slice(b"<late>");
    assert_eq!(fs::read(s.path(A)).unwrap(), want);
    assert_eq!(s.leftovers(), Vec::<String>::new());
}

/// A handle opened on the new copy right after the swap and not yet written
/// through: the copy must never be deleted from under it.
#[test]
fn a_handle_on_the_new_copy_is_never_orphaned() {
    let s = setup("held-clone", yes());
    let c = s.duplicate(A);
    let target = s.path(A);
    let fd: Arc<Mutex<Option<fs::File>>> = Arc::new(Mutex::new(None));
    let f2 = Arc::clone(&fd);
    set_hook(&s, move |phase, _| {
        if phase == Phase::AfterSwap {
            *f2.lock().unwrap() = Some(OpenOptions::new().append(true).open(&target).unwrap());
        }
    });
    // The original is not held and unchanged, so the swap stands.
    assert_eq!(s.reshare(&c), ReshareOutcome::Shared { bytes: 70_000 });
    // The late write goes into the file at the path.
    fd.lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .write_all(b"<held>")
        .unwrap();
    let mut want = a_bytes();
    want.extend_from_slice(b"<held>");
    assert_eq!(fs::read(s.path(A)).unwrap(), want);
}

/// Both copies held open, nothing written yet: neither may be deleted.
#[test]
fn when_both_copies_are_held_both_are_kept() {
    let s = setup("held-both", yes());
    let c = s.duplicate(A);
    let target = s.path(A);
    let fds: Arc<Mutex<Vec<fs::File>>> = Arc::new(Mutex::new(Vec::new()));
    let f2 = Arc::clone(&fds);
    let t2 = target.clone();
    set_hook(&s, move |phase, _| match phase {
        Phase::BeforeSwap => f2
            .lock()
            .unwrap()
            .push(OpenOptions::new().append(true).open(&t2).unwrap()),
        Phase::AfterSwap => f2
            .lock()
            .unwrap()
            .push(OpenOptions::new().append(true).open(&t2).unwrap()),
        _ => {}
    });
    let out = s.reshare(&c);
    assert!(
        matches!(
            out,
            ReshareOutcome::Failed {
                error: BackendError::Conflict { .. }
            }
        ),
        "{out:?}"
    );
    // Writes through either handle land in a file that still exists.
    for f in fds.lock().unwrap().iter_mut() {
        f.write_all(b"<x>").unwrap();
    }
    let copies = s.copies(A);
    assert_eq!(copies.len(), 2, "both copies are kept");
    assert!(copies.iter().all(|c| c.ends_with(b"<x>")));
    assert_eq!(s.leftovers(), Vec::<String>::new());
}

/// A writer that goes through the path after the swap writes into the shared
/// copy: its write stays, the original is dropped, nothing is lost.
#[test]
fn a_write_to_the_new_copy_is_kept() {
    let s = setup("new-copy", yes());
    let c = s.duplicate(A);
    let target = s.path(A);
    set_hook(&s, move |phase, _| {
        if phase == Phase::AfterSwap {
            append(&target, b"<n>");
        }
    });
    assert_eq!(
        s.reshare(&c),
        ReshareOutcome::Skipped {
            reason: SkipReason::ChangedDuringSwap
        }
    );
    let mut want = a_bytes();
    want.extend_from_slice(b"<n>");
    assert_eq!(fs::read(s.path(A)).unwrap(), want);
    assert_eq!(s.leftovers(), Vec::<String>::new());
    // The edited copy no longer matches the base: it must not claim sharing.
    assert!(!s.shares_with_main(A));
}

#[test]
fn both_copies_changed_is_a_conflict_that_keeps_both_and_names_the_newer() {
    let s = setup("conflict", yes());
    let c = s.duplicate(A);
    let target = s.path(A);
    let fd: Arc<Mutex<Option<fs::File>>> = Arc::new(Mutex::new(None));
    let f2 = Arc::clone(&fd);
    let t2 = target.clone();
    set_hook(&s, move |phase, _| match phase {
        Phase::BeforeSwap => {
            *f2.lock().unwrap() = Some(OpenOptions::new().append(true).open(&t2).unwrap());
        }
        Phase::AfterSwap => {
            f2.lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .write_all(b"<orig>")
                .unwrap();
            std::thread::sleep(Duration::from_millis(5));
            append(&t2, b"<clone>"); // newer
        }
        _ => {}
    });
    let out = s.reshare(&c);
    assert_eq!(
        out,
        ReshareOutcome::Failed {
            error: BackendError::Conflict {
                path: target.clone()
            }
        }
    );
    let mut with_orig = a_bytes();
    with_orig.extend_from_slice(b"<orig>");
    let mut with_clone = a_bytes();
    with_clone.extend_from_slice(b"<clone>");
    // The newer copy stays at the path; the other one is kept beside it.
    assert_eq!(fs::read(&target).unwrap(), with_clone);
    let copies = s.copies(A);
    assert_eq!(copies.len(), 2, "both copies are on disk");
    assert!(copies.contains(&with_orig) && copies.contains(&with_clone));
    assert_eq!(s.leftovers(), Vec::<String>::new());
    drop(fd.lock().unwrap().take());
}

#[test]
fn deleting_the_new_copy_outside_the_service_loses_nothing() {
    let s = setup("rm-target", yes());
    let c = s.duplicate(A);
    let target = s.path(A);
    set_hook(&s, move |phase, _| {
        if phase == Phase::AfterSwap {
            fs::remove_file(&target).unwrap();
        }
    });
    assert_eq!(
        s.reshare(&c),
        ReshareOutcome::Skipped {
            reason: SkipReason::ChangedDuringSwap
        }
    );
    // The user's delete stands; the bytes are still in the base and in git.
    assert!(!s.path(A).exists());
    assert_eq!(fs::read(s.fx.main.join(A)).unwrap(), a_bytes());
    assert_eq!(s.leftovers(), Vec::<String>::new());
}

#[test]
fn deleting_the_new_copy_after_the_original_was_edited_restores_the_edit() {
    let s = setup("rm-target-edit", yes());
    let c = s.duplicate(A);
    let target = s.path(A);
    let fd: Arc<Mutex<Option<fs::File>>> = Arc::new(Mutex::new(None));
    let f2 = Arc::clone(&fd);
    let t2 = target.clone();
    set_hook(&s, move |phase, _| match phase {
        Phase::BeforeSwap => {
            *f2.lock().unwrap() = Some(OpenOptions::new().append(true).open(&t2).unwrap());
        }
        Phase::AfterSwap => {
            f2.lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .write_all(b"<edit>")
                .unwrap();
            fs::remove_file(&t2).unwrap();
        }
        _ => {}
    });
    assert_eq!(
        s.reshare(&c),
        ReshareOutcome::Skipped {
            reason: SkipReason::ChangedDuringSwap
        }
    );
    let mut want = a_bytes();
    want.extend_from_slice(b"<edit>");
    assert_eq!(fs::read(s.path(A)).unwrap(), want, "the edit must survive");
    drop(fd.lock().unwrap().take());
}

#[test]
fn a_branch_switch_replacing_the_file_mid_swap_is_not_overwritten() {
    let s = setup("switch", yes());
    let c = s.duplicate(A);
    let target = s.path(A);
    set_hook(&s, move |phase, _| {
        if phase == Phase::AfterSwap {
            // What `git checkout other` does: write the new content aside, rename over.
            let new = target.with_file_name("a.txt.git-new");
            fs::write(&new, b"content from the other branch").unwrap();
            fs::rename(&new, &target).unwrap();
        }
    });
    assert_eq!(
        s.reshare(&c),
        ReshareOutcome::Skipped {
            reason: SkipReason::ChangedDuringSwap
        }
    );
    assert_eq!(
        fs::read(s.path(A)).unwrap(),
        b"content from the other branch"
    );
    assert_eq!(s.leftovers(), Vec::<String>::new());
}

#[test]
fn removing_the_worktree_mid_swap_does_not_touch_anything_else() {
    let s = setup("rm-rf", yes());
    let c = s.duplicate(A);
    let root = s.view.path.clone();
    set_hook(&s, move |phase, _| {
        if phase == Phase::AfterSwap {
            fs::remove_dir_all(&root).unwrap();
        }
    });
    let out = s.b.reshare(&c, &c.observed);
    assert!(!matches!(out, Ok(ReshareOutcome::Shared { .. })), "{out:?}");
    assert!(!s.view.path.exists(), "the owner's delete stands");
    assert_eq!(fs::read(s.fx.main.join(A)).unwrap(), a_bytes());
    assert_eq!(s.fx.g(&s.fx.main, &["status", "--porcelain=v1"]), "");
}

#[test]
fn removing_the_original_by_name_outside_the_service_keeps_the_shared_copy_correct() {
    let s = setup("rm-orig", yes());
    let c = s.duplicate(A);
    let swap_root = s.swap_root();
    set_hook(&s, move |phase, _| {
        if phase == Phase::AfterSwap {
            // Someone sweeps the kept original away by name.
            for f in Setup::files_under(&swap_root) {
                fs::remove_file(f).unwrap();
            }
        }
    });
    assert_eq!(
        s.reshare(&c),
        ReshareOutcome::Skipped {
            reason: SkipReason::ChangedDuringSwap
        }
    );
    assert_eq!(fs::read(s.path(A)).unwrap(), a_bytes());
    assert_eq!(s.leftovers(), Vec::<String>::new());
}

/// A process maps the file writable, closes its descriptor and keeps the
/// mapping (editors, databases, build tools do this). There is no open file for
/// a descriptor scan to see, and a store through the mapping does not change
/// size, mtime or ctime until much later. The store happens after the re-share
/// returned; it must be in the file at the path.
#[test]
fn a_store_through_a_writable_mapping_with_a_closed_descriptor_is_not_lost() {
    use std::os::fd::AsRawFd;
    let s = setup("mmap", yes());
    let c = s.duplicate(A);
    let len = a_bytes().len();
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(s.path(A))
        .unwrap();
    // SAFETY: a shared writable mapping of a file we own, `len` bytes long; the
    // pointer is used only below, before `munmap`.
    let map = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            file.as_raw_fd(),
            0,
        )
    };
    assert_ne!(map, libc::MAP_FAILED, "mmap failed");
    drop(file); // the descriptor is gone; the mapping stays

    let out = s.reshare(&c);
    eprintln!("mmap trial: reshare returned {out:?}");

    // The store after the swap returned, then flushed.
    // SAFETY: `map` is `len` bytes, still mapped.
    unsafe {
        *map.cast::<u8>().add(10) ^= 0xff;
        assert_eq!(libc::msync(map, len, libc::MS_SYNC), 0);
    }
    let mut want = a_bytes();
    want[10] ^= 0xff;
    // SAFETY: unmapping the region mapped above, once.
    unsafe { libc::munmap(map, len) };
    let at_path = s.copies(A);
    assert!(
        at_path.contains(&want),
        "the acknowledged store through the mapping is not in the file at the path or any kept copy; reshare said {out:?}"
    );
}

// ---------------------------------------------------------------------------
// Review findings (four independent reviews of the design and this branch)
// ---------------------------------------------------------------------------

/// The kept original is not in the worktree: a sweep by `git add -A` or
/// `git clean` while a batch is in flight sees nothing of ours.
#[test]
fn the_kept_original_is_invisible_to_git_while_a_batch_is_in_flight() {
    let s = setup("hidden", yes());
    let c = s.duplicate(A);
    let (home, view) = (s.fx.home.clone(), s.view.path.clone());
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = Arc::clone(&seen);
    set_hook(&s, move |phase, _| {
        if phase == Phase::AfterSwap {
            let g = |args: &[&str]| crate::clone::backend::tests::raw(&home, &view, args);
            let mut sink = sink.lock().unwrap();
            sink.push(g(&["status", "--porcelain=v1", "--untracked-files=all"]));
            g(&["add", "-A"]);
            sink.push(g(&["diff", "--cached", "--name-only"]));
            sink.push(g(&["clean", "-nd"]));
        }
    });
    assert_eq!(s.reshare(&c), ReshareOutcome::Shared { bytes: 70_000 });
    assert_eq!(*seen.lock().unwrap(), vec![String::new(); 3]);
    assert!(s.shares_with_main(A));
}

/// Conflict copies are kept outside the worktree too, in an operation-owned
/// place that Git never sweeps, and nothing untracked shows up.
#[test]
fn conflict_copies_are_kept_outside_the_worktree() {
    let s = setup("conflict-home", yes());
    let c = s.duplicate(A);
    let target = s.path(A);
    let fd: Arc<Mutex<Option<fs::File>>> = Arc::default();
    let f2 = Arc::clone(&fd);
    let t2 = target.clone();
    set_hook(&s, move |phase, _| match phase {
        Phase::BeforeSwap => {
            *f2.lock().unwrap() = Some(OpenOptions::new().append(true).open(&t2).unwrap());
        }
        Phase::AfterSwap => {
            f2.lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .write_all(b"<o>")
                .unwrap();
            append(&t2, b"<c>");
        }
        _ => {}
    });
    let out = s.reshare(&c);
    assert!(
        matches!(
            out,
            ReshareOutcome::Failed {
                error: BackendError::Conflict { .. }
            }
        ),
        "{out:?}"
    );
    assert_eq!(s.copies(A).len(), 2);
    // The path holds an edit (tracked, modified), but nothing untracked of ours.
    let status = s.fx.g(
        &s.view.path,
        &["status", "--porcelain=v1", "--untracked-files=all"],
    );
    assert!(
        !status.lines().any(|l| l.starts_with("??")),
        "no litter in the worktree: {status}"
    );
    drop(fd.lock().unwrap().take());
}

/// A swap changes the inode and ctime, so the index entry must be refreshed or a
/// later `reset --hard` rewrites the file and the sharing is gone again.
#[test]
fn resharing_refreshes_the_index_so_reset_hard_keeps_the_sharing() {
    let (s, out, ()) = until_not_transiently_held("refresh", |s, _| {
        let c = s.duplicate(A);
        (s.reshare(&c), ())
    });
    assert_eq!(out, ReshareOutcome::Shared { bytes: 70_000 });
    s.fx.g(&s.view.path, &["reset", "--hard", "-q"]);
    assert!(
        s.shares_with_main(A),
        "reset --hard must not rewrite a refreshed file"
    );
}

/// If the scan cannot say who holds what, nothing is touched: no clone, no swap,
/// no journal entry, and the reason is the typed one.
#[test]
fn an_inconclusive_scan_before_the_swap_touches_nothing() {
    use crate::clone::reshare::HolderScan;
    let s = setup("inconclusive", yes());
    let c = s.duplicate(A);
    let ino = fs::metadata(s.path(A)).unwrap().ino();
    let journal = s.fx.common_dir().join("treepool/journal.log");
    let before = fs::read_to_string(&journal).unwrap();
    // Strict: unreadable processes count as possible holders.
    let strict =
        s.fx.backend()
            .with_reshare_config(ReshareConfig {
                ignore_unreadable: false,
                ..fast()
            })
            .with_idle_check(yes());
    strict.set_scan_override(Box::new(|_, ignore| HolderScan {
        held: Default::default(),
        broken: false,
        unreadable: 3,
        ignore_unreadable: ignore,
    }));
    assert_eq!(
        strict.reshare(&c, &c.observed).unwrap(),
        ReshareOutcome::Skipped {
            reason: SkipReason::IdleUnknown
        }
    );
    assert_eq!(fs::metadata(s.path(A)).unwrap().ino(), ino);
    untouched(&s, A, &c);
    assert_eq!(
        before,
        fs::read_to_string(&journal).unwrap(),
        "nothing journaled"
    );
}

/// A holder found before the swap means no clone is made and no swap happens.
#[test]
fn a_holder_found_before_the_swap_means_nothing_is_swapped() {
    let s = setup("pre-holder", yes());
    let c = s.duplicate(A);
    let held = OpenOptions::new()
        .read(true)
        .write(true)
        .open(s.path(A))
        .unwrap();
    let journal = s.fx.common_dir().join("treepool/journal.log");
    let before = fs::read_to_string(&journal).unwrap();
    assert_eq!(
        s.reshare(&c),
        ReshareOutcome::Skipped {
            reason: SkipReason::NotIdle
        }
    );
    untouched(&s, A, &c);
    assert_eq!(before, fs::read_to_string(&journal).unwrap());
    drop(held);
}

/// A write that restores the timestamps and lands in the instant between the
/// exchange and the baseline: only the hash can tell.
#[test]
fn a_change_that_hides_its_timestamps_is_caught_by_rehashing_the_original() {
    let s = setup("rehash", yes());
    let c = s.duplicate(A);
    let swap_root = s.swap_root();
    let mtime = fs::metadata(s.path(A)).unwrap().modified().unwrap();
    set_hook(&s, move |phase, _| {
        if phase == Phase::AfterRename {
            for f in Setup::files_under(&swap_root) {
                let mut bytes = fs::read(&f).unwrap();
                bytes[5] ^= 0xff; // same size
                fs::write(&f, &bytes).unwrap();
                let file = OpenOptions::new().write(true).open(&f).unwrap();
                file.set_modified(mtime).unwrap(); // timestamps look untouched
            }
        }
    });
    let out = s.reshare(&c);
    assert_eq!(
        out,
        ReshareOutcome::Skipped {
            reason: SkipReason::ChangedDuringSwap
        },
        "the rewritten original must not be deleted"
    );
    let mut want = a_bytes();
    want[5] ^= 0xff;
    assert_eq!(
        fs::read(s.path(A)).unwrap(),
        want,
        "the change is back at the path"
    );
}

/// The operation record names every file of the batch, so a crash can be paired
/// up again without scanning for temp names.
#[test]
fn the_operation_record_lists_the_files_of_the_batch() {
    let s = setup("record", yes());
    let ca = s.duplicate(A);
    let cb = s.duplicate(B);
    let ops = s.fx.common_dir().join("treepool/ops");
    let seen: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
    let sink = Arc::clone(&seen);
    set_hook(&s, move |phase, _| {
        if phase == Phase::BeforeSwap {
            for f in Setup::files_under(&ops) {
                sink.lock().unwrap().push(fs::read(f).unwrap());
            }
        }
    });
    s.b.reshare_many(
        &s.view,
        &[
            (ca.rel_path.clone(), ca.observed),
            (cb.rel_path.clone(), cb.observed),
        ],
    )
    .unwrap();
    let record = seen.lock().unwrap()[0].clone();
    let has = |needle: &[u8]| record.windows(needle.len()).any(|w| w == needle);
    assert!(has(b"src/a.txt") && has(b"src/b.txt") && has(b"reshare"));
}

/// The reviewers' variant: a process maps the file and closes its descriptor
/// just before the swap (so the scan before the swap saw nothing), and stores
/// inside the window with no msync. The scan after the grace period must see
/// the mapping and undo the swap.
#[test]
fn an_unflushed_store_through_a_closed_descriptor_mapping_is_not_lost() {
    use std::os::fd::AsRawFd;
    let s = setup("mmap-window", yes());
    let c = s.duplicate(A);
    let len = a_bytes().len();
    let path = s.path(A);
    let addr = Arc::new(Mutex::new(0usize));
    let a2 = Arc::clone(&addr);
    set_hook(&s, move |phase, _| match phase {
        Phase::BeforeSwap => {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&path)
                .unwrap();
            // SAFETY: shared writable mapping of `len` bytes of a file we own.
            let map = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    len,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    file.as_raw_fd(),
                    0,
                )
            };
            assert_ne!(map, libc::MAP_FAILED);
            *a2.lock().unwrap() = map as usize;
            // the descriptor closes here; the mapping stays
        }
        Phase::AfterSwap => {
            let addr = *a2.lock().unwrap();
            // SAFETY: the mapping is `len` bytes and stays mapped until the end of the test.
            unsafe { *(addr as *mut u8).add(20) ^= 0xff };
        }
        _ => {}
    });
    let out = s.reshare(&c);
    let map = *addr.lock().unwrap() as *mut libc::c_void;
    let mut want = a_bytes();
    want[20] ^= 0xff;
    // SAFETY: unmapping the region mapped above, once; unflushed stores are written back.
    unsafe {
        libc::msync(map, len, libc::MS_SYNC);
        libc::munmap(map, len);
    }
    assert!(
        s.copies(A).contains(&want),
        "the unflushed store is nowhere on disk; reshare said {out:?}"
    );
    assert_eq!(
        out,
        ReshareOutcome::Skipped {
            reason: SkipReason::NotIdle
        },
        "the swap must have been undone"
    );
}

// ---------------------------------------------------------------------------
// Adversarial writers inside the window, many trials
// ---------------------------------------------------------------------------

/// Trials of the stress run (override with `TREEPOOL_RESHARE_TRIALS`). Stated in the PR.
const DEFAULT_TRIALS: usize = 30;

fn trials() -> usize {
    std::env::var("TREEPOOL_RESHARE_TRIALS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_TRIALS)
}

fn xorshift(seed: u64) -> impl FnMut() -> u64 {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    }
}

/// Writers start at random moments around a real `reshare` (the idle gate
/// runs the real libproc detector, `Unknown` read as `Yes`). Four writer
/// styles: append through the path, hold a handle and write later, an
/// editor-style atomic save, and a writable mapping whose descriptor is closed. Every acknowledged write must be on disk when
/// the trial ends: in the file or in a conflict copy.
#[test]
fn adversarial_writers_never_lose_a_write() {
    let s = setup("stress", lenient());
    let rel = B;
    let target = s.path(rel);
    let base = b_bytes();
    let mut outcomes: HashMap<String, usize> = HashMap::new();
    let mut lost = 0usize;
    let mut acknowledged = 0usize;
    let mut attempted = 0usize;
    let (mut swap_backs, mut kept_copy, mut conflicts) = (0usize, 0usize, 0usize);
    let started = Instant::now();

    let total = trials();
    for trial in 0..total {
        // A fresh duplicate with the original bytes every time.
        for e in fs::read_dir(s.path("src")).unwrap().flatten() {
            if e.file_name()
                .to_string_lossy()
                .contains("treepool-conflict")
            {
                fs::remove_file(e.path()).unwrap();
            }
        }
        fs::remove_file(&target).unwrap();
        fs::write(&target, &base).unwrap();
        let cand = s.candidate(rel);
        let original_ino = fs::metadata(&target).unwrap().ino();

        let mut rng = xorshift(trial as u64 + 1);
        // Measured from the moment the verified copy is ready, just before the
        // swap, across the grace period and the final scan.
        let delay = Duration::from_micros(rng() % 2_000_000);
        let hold_for = Duration::from_micros(rng() % 2_000_000);
        let style = trial % 4;
        // Half of the handle and mapping writers open at the swap, so they
        // hold the original; the rest open at a random later moment.
        let open_at_once = style % 2 == 1 && (trial / 4) % 2 == 0;
        let marker = format!("<m{trial}>").into_bytes();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let go_tx = Mutex::new(go_tx);
        set_hook(&s, move |phase, _| {
            if phase == Phase::BeforeSwap {
                let _ = go_tx.lock().unwrap().send(());
            }
        });
        let ack = Arc::new(AtomicBool::new(false));
        let tried = Arc::new(AtomicBool::new(false));
        let writer = {
            let (target, ack, tried, marker) = (
                target.clone(),
                Arc::clone(&ack),
                Arc::clone(&tried),
                marker.clone(),
            );
            std::thread::spawn(move || {
                // If the run never reaches a swap, act anyway after a while.
                let _ = go_rx.recv_timeout(Duration::from_secs(20));
                if !open_at_once {
                    std::thread::sleep(delay);
                }
                match style {
                    0 => {
                        if let Ok(mut f) = OpenOptions::new().append(true).open(&target) {
                            tried.store(true, Ordering::SeqCst);
                            if f.write_all(&marker).is_ok() {
                                ack.store(true, Ordering::SeqCst);
                            }
                        }
                    }
                    1 => {
                        if let Ok(mut f) = OpenOptions::new().append(true).open(&target) {
                            std::thread::sleep(hold_for);
                            tried.store(true, Ordering::SeqCst);
                            if f.write_all(&marker).is_ok() {
                                ack.store(true, Ordering::SeqCst);
                            }
                        }
                    }
                    3 => {
                        // Map the file writable, close the descriptor, store later.
                        use std::os::fd::AsRawFd;
                        let Ok(f) = OpenOptions::new().read(true).write(true).open(&target) else {
                            return;
                        };
                        let len = f.metadata().map_or(0, |m| m.len() as usize);
                        if len < 2_000 {
                            return;
                        }
                        // SAFETY: shared writable mapping of `len` bytes of a file we
                        // own; used only below and unmapped before the thread ends.
                        let map = unsafe {
                            libc::mmap(
                                std::ptr::null_mut(),
                                len,
                                libc::PROT_READ | libc::PROT_WRITE,
                                libc::MAP_SHARED,
                                f.as_raw_fd(),
                                0,
                            )
                        };
                        drop(f);
                        if map == libc::MAP_FAILED {
                            return;
                        }
                        std::thread::sleep(hold_for);
                        tried.store(true, Ordering::SeqCst);
                        // SAFETY: offset 1000 + marker length is inside the mapping.
                        unsafe {
                            std::ptr::copy_nonoverlapping(
                                marker.as_ptr(),
                                map.cast::<u8>().add(1000),
                                marker.len(),
                            );
                            if libc::msync(map, len, libc::MS_SYNC) == 0 {
                                ack.store(true, Ordering::SeqCst);
                            }
                            libc::munmap(map, len);
                        }
                    }
                    _ => {
                        if let Ok(mut old) = fs::read(&target) {
                            old.extend_from_slice(&marker);
                            tried.store(true, Ordering::SeqCst);
                            let tmp = target.with_file_name(".save.tmp");
                            if fs::write(&tmp, &old).is_ok() && fs::rename(&tmp, &target).is_ok() {
                                ack.store(true, Ordering::SeqCst);
                            }
                        }
                    }
                }
            })
        };
        let out = s.b.reshare(&cand, &cand.observed);
        writer.join().unwrap();

        let key = match &out {
            Ok(ReshareOutcome::Shared { .. }) => "shared".to_string(),
            Ok(ReshareOutcome::Skipped { reason }) => format!("skipped:{reason:?}"),
            Ok(ReshareOutcome::Failed { error }) => format!("failed:{error:?}")
                .split('{')
                .next()
                .unwrap_or("failed")
                .to_string(),
            Err(e) => format!("error:{e}"),
        };
        *outcomes.entry(key).or_default() += 1;
        assert!(
            out.is_ok(),
            "trial {trial}: reshare must not error: {out:?}"
        );

        if tried.load(Ordering::SeqCst) {
            attempted += 1;
        }
        let now_ino = fs::metadata(&target).unwrap().ino();
        match &out {
            Ok(ReshareOutcome::Skipped {
                reason: SkipReason::ChangedDuringSwap | SkipReason::NotIdle,
            }) if now_ino == original_ino => swap_backs += 1,
            Ok(ReshareOutcome::Skipped {
                reason: SkipReason::ChangedDuringSwap,
            }) => kept_copy += 1,
            Ok(ReshareOutcome::Failed {
                error: BackendError::Conflict { .. },
            }) => conflicts += 1,
            _ => {}
        }
        if ack.load(Ordering::SeqCst) {
            acknowledged += 1;
            let present = s
                .copies(rel)
                .iter()
                .any(|c| c.windows(marker.len()).any(|w| w == marker.as_slice()));
            if !present {
                lost += 1;
                eprintln!("LOST WRITE in trial {trial} (style {style}): {out:?}");
            }
        }
        // The path never holds anything but the original bytes plus our marker.
        let at_path = fs::read(&target).unwrap();
        if style == 3 {
            assert_eq!(
                at_path.len(),
                base.len(),
                "trial {trial}: mapping writes in place"
            );
        } else {
            assert!(
                at_path == base || at_path.starts_with(&base),
                "trial {trial}: file content is not the original plus writes"
            );
        }
        assert_eq!(s.leftovers(), Vec::<String>::new(), "trial {trial}");
    }
    let mut report: Vec<_> = outcomes.iter().collect();
    report.sort();
    eprintln!(
        "stress: {total} trials in {:.1?}; writes attempted {attempted}, acknowledged {acknowledged}, lost {lost}; swap-backs {swap_backs}, new copy kept after an edit {kept_copy}, conflicts {conflicts}; outcomes {report:?}",
        started.elapsed()
    );
    assert_eq!(lost, 0, "zero lost writes across {total} trials");
    assert!(
        outcomes.get("shared").copied().unwrap_or(0) > 0,
        "the stress run must also exercise successful swaps"
    );
}

// ---------------------------------------------------------------------------
// Disk full, and the disk coming back
// ---------------------------------------------------------------------------

#[test]
fn disk_full_while_staging_the_copy_leaves_the_original() {
    let Some(vol) = volume_or_skip("disk_full_while_staging_the_copy_leaves_the_original", 48)
    else {
        return;
    };
    let fx = Fx::on(vol.mount_path(), &[]);
    let b = fx
        .backend()
        .with_reshare_config(fast())
        .with_idle_check(yes());
    let view = created(
        b.create(&fx.detached("v"), &CreateOptions::default())
            .unwrap(),
    );
    let s = Setup {
        fx,
        b,
        view,
        _gate: Gate::shared(),
    };
    let c = s.duplicate(A);
    let ino = fs::metadata(s.path(A)).unwrap().ino();
    // Fill the volume, then give back just enough for bookkeeping.
    let mut fillers = Vec::new();
    for (i, size) in [256 * 1024usize, 16 * 1024, 1024, 1]
        .into_iter()
        .enumerate()
    {
        loop {
            let p = s.fx.root.join(format!("fill-{i}-{}", fillers.len()));
            if fs::write(&p, vec![7u8; size]).is_err() {
                let _ = fs::remove_file(&p);
                break;
            }
            fillers.push(p);
        }
    }
    for p in fillers.iter().rev().take(3) {
        fs::remove_file(p).unwrap();
    }
    let out = s.b.reshare(&c, &c.observed);
    eprintln!("disk full outcome: {out:?}");
    assert!(
        !matches!(out, Ok(ReshareOutcome::Shared { .. })),
        "must not report sharing on a full disk: {out:?}"
    );
    // The original is the same file with the same bytes, nothing is left over.
    assert_eq!(fs::metadata(s.path(A)).unwrap().ino(), ino);
    assert_eq!(fs::read(s.path(A)).unwrap(), a_bytes());
    assert_eq!(
        expectation_of(&fs::symlink_metadata(s.path(A)).unwrap()),
        c.observed
    );
    let names: Vec<String> = fs::read_dir(s.path("src"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names.iter().all(|n| !n.starts_with(".treepool-swap-")),
        "{names:?}"
    );
    // And once there is room again the same request works.
    for p in &fillers {
        let _ = fs::remove_file(p);
    }
    assert_eq!(s.reshare(&c), ReshareOutcome::Shared { bytes: 70_000 });
}

#[test]
fn resharing_returns_the_duplicated_bytes_to_the_volume() {
    let Some(vol) = volume_or_skip("resharing_returns_the_duplicated_bytes_to_the_volume", 96)
    else {
        return;
    };
    let files: Vec<(String, Vec<u8>)> = (0..8)
        .map(|i| (format!("assets/f{i}.bin"), noise(200 + i, 1024 * 1024)))
        .collect();
    let extra: Vec<(&str, Vec<u8>)> = files.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
    let fx = Fx::on(vol.mount_path(), &extra);
    let b = fx
        .backend()
        .with_reshare_config(fast())
        .with_idle_check(yes());
    let view = created(
        b.create(&fx.detached("v"), &CreateOptions::default())
            .unwrap(),
    );
    let s = Setup {
        fx,
        b,
        view,
        _gate: Gate::shared(),
    };
    let baseline = vol.free_bytes().unwrap();
    let cands: Vec<Candidate> = files.iter().map(|(n, _)| s.duplicate(n)).collect();
    let duplicated = vol.free_bytes().unwrap();
    let outs =
        s.b.reshare_many(
            &s.view,
            &cands
                .iter()
                .map(|c| (c.rel_path.clone(), c.observed))
                .collect::<Vec<_>>(),
        )
        .unwrap();
    assert!(
        outs.iter()
            .all(|o| matches!(o, ReshareOutcome::Shared { .. })),
        "{outs:?}"
    );
    let after = vol.free_bytes().unwrap();
    eprintln!(
        "reshare disk: baseline free {baseline}, duplicated free {duplicated} (-{}), after reshare free {after} (+{} back; {} short of baseline)",
        baseline - duplicated,
        after - duplicated,
        baseline.saturating_sub(after)
    );
    assert!(
        duplicated + 7 * 1024 * 1024 < after,
        "at least 7 of the 8 MiB must come back"
    );
    let r = s.b.inspect(&s.view).unwrap();
    assert!(
        r.shared_bytes >= 8 * 1024 * 1024 && r.private_bytes < 64 * 1024,
        "{r:?}"
    );
}

/// Records what the real detector says about an idle worktree here, with each
/// policy. Not an assertion about the machine: it pins that the answer is never
/// `No` for an idle worktree, and prints the rest for the PR.
#[test]
fn lenient_policy_alone_is_unknown_on_this_machine() {
    let s = setup("policy", yes());
    std::thread::sleep(Duration::from_millis(20));
    let strict = idle::is_idle(&s.view.path, Duration::ZERO);
    let lenient = idle::is_idle_with_policy(
        &s.view.path,
        Duration::ZERO,
        IdlePolicy::IgnoreUnreadableOtherUid,
    );
    eprintln!("idle policy probe on an idle worktree: strict {strict:?}, lenient {lenient:?}");
    assert!(!matches!(strict, Idle::No(_)) && !matches!(lenient, Idle::No(_)));
}

/// What the shipped defaults (strict idle check, strict scan) do on this
/// machine. On a Mac where system agents of the same user hold files in
/// protected caches the answer is `IdleUnknown` and nothing is touched; on a
/// quiet machine it shares. Either is correct; the point is that it is never a
/// swap that cannot be justified, and the numbers go in the PR.
#[test]
fn the_default_policy_either_shares_or_refuses_cleanly() {
    let fx = Fx::new("defaults");
    let b = fx.backend(); // default ReshareConfig and strict idle check
    let view = created(
        b.create(&fx.detached("v"), &CreateOptions::default())
            .unwrap(),
    );
    let s = Setup {
        fx,
        b,
        view,
        _gate: Gate::shared(),
    };
    let c = s.duplicate(A);
    // Let the settle period pass so only the process scan can refuse.
    std::thread::sleep(Duration::from_millis(5200));
    let out = s.reshare(&c);
    eprintln!("default policy outcome on this machine: {out:?}");
    assert!(
        matches!(
            out,
            ReshareOutcome::Shared { .. }
                | ReshareOutcome::Skipped {
                    reason: SkipReason::IdleUnknown
                }
        ),
        "{out:?}"
    );
    assert_eq!(s.leftovers(), Vec::<String>::new());
    assert_eq!(fs::read(s.path(A)).unwrap(), a_bytes());
}

// ---------------------------------------------------------------------------
// A child that has forked but not yet exec'd holds the file
// ---------------------------------------------------------------------------

/// Re-asks until the file stops looking held, for at most one second (the
/// measured fork-to-exec window is at most 6.1 ms, see
/// `TRANSIENT_HOLD_ATTEMPTS`). For a scenario whose only claim is that the
/// file ends up shared once a holder has gone: a fresh candidate each time,
/// because a refusal after the swap changes ctime, so the old expectation no
/// longer matches. Nothing here makes a persistent holder pass.
fn reshare_once_not_held(s: &Setup, rel: &str) -> ReshareOutcome {
    let started = Instant::now();
    loop {
        let out = s.reshare(&s.candidate(rel));
        let held = matches!(
            out,
            ReshareOutcome::Skipped {
                reason: SkipReason::NotIdle
            }
        );
        if !held || started.elapsed() > Duration::from_secs(1) {
            return out;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A forked child that has not exec'd yet, and holds `file` open.
struct Lingering {
    release: libc::c_int,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Lingering {
    /// Forks a child that holds the descriptor `File::open` made (close on
    /// exec, so only a pre-exec child keeps it) and stays before its exec until
    /// `finish`. Returns once the child exists: it says so on a pipe from
    /// `pre_exec`, and waits for the release on another, so no delay is
    /// guessed in either direction.
    fn start(file: &Path) -> Self {
        use std::os::unix::process::CommandExt;
        let f = fs::File::open(file).unwrap();
        let pipe = || {
            let mut fds = [0 as libc::c_int; 2];
            // SAFETY: `fds` has room for the two descriptors `pipe` writes.
            assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
            for fd in fds {
                // SAFETY: valid descriptors just made.
                unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
            }
            (fds[0], fds[1])
        };
        let (ready_r, ready_w) = pipe();
        let (release_r, release_w) = pipe();
        let thread = std::thread::spawn(move || {
            let mut cmd = std::process::Command::new("/usr/bin/true");
            // SAFETY: only write(2) and read(2) between fork and exec.
            unsafe {
                cmd.pre_exec(move || {
                    let mut byte = 0u8;
                    libc::write(ready_w, b"x".as_ptr().cast(), 1);
                    libc::read(release_r, (&raw mut byte).cast(), 1);
                    Ok(())
                });
            }
            let mut child = cmd.spawn().unwrap();
            child.wait().unwrap();
            drop(f);
        });
        let mut byte = 0u8;
        // SAFETY: one byte into a one-byte buffer, from the pipe made above.
        let got = unsafe { libc::read(ready_r, (&raw mut byte).cast(), 1) };
        assert_eq!(got, 1, "the child never started");
        // SAFETY: ours, and no longer needed by this thread.
        unsafe {
            libc::close(ready_r);
            libc::close(ready_w);
            libc::close(release_r);
        }
        Self {
            release: release_w,
            thread: Some(thread),
        }
    }

    /// Lets the child exec and waits for it to be gone.
    fn finish(self) {
        drop(self);
    }
}

/// A test that fails before `finish` must still release the child: a parked
/// child holds the test binary's output pipe open, so cargo would wait for it
/// for ever.
impl Drop for Lingering {
    fn drop(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        // SAFETY: the write end of the release pipe, closed once here.
        unsafe {
            libc::write(self.release, b"x".as_ptr().cast(), 1);
            libc::close(self.release);
        }
        let _ = thread.join();
    }
}

/// The mechanism behind the intermittent `Skipped { NotIdle }` (CI run
/// 47731580237): the gate is right, the file is held, for a moment.
#[test]
fn a_forked_child_that_has_not_exec_d_yet_makes_the_file_look_held_then_not() {
    let _alone = exclusive_gate();
    let s = setup("forked", yes());
    let c = s.duplicate(A);
    let child = Lingering::start(&s.path(A));
    assert_eq!(
        s.reshare(&c),
        ReshareOutcome::Skipped {
            reason: SkipReason::NotIdle
        },
        "a pre-exec child holds a copy of the descriptor"
    );
    untouched(&s, A, &c);
    child.finish();
    assert_eq!(
        reshare_once_not_held(&s, A),
        ReshareOutcome::Shared { bytes: 70_000 }
    );
}

#[test]
fn a_hold_that_goes_away_costs_one_fresh_fixture_not_a_failure() {
    let _alone = exclusive_gate();
    let mut children = Vec::new();
    let (s, out, c) = until_not_transiently_held("transient", |s, attempt| {
        let c = s.duplicate(A);
        if attempt == 0 {
            children.push(Lingering::start(&s.path(A)));
        }
        (s.reshare(&c), c)
    });
    assert_eq!(out, ReshareOutcome::Shared { bytes: 70_000 }, "{c:?}");
    assert!(s.shares_with_main(A));
    for child in children {
        child.finish();
    }
}

#[test]
fn a_hold_that_stays_is_still_reported_after_every_attempt() {
    struct Reaper(Vec<std::process::Child>);
    impl Drop for Reaper {
        fn drop(&mut self) {
            for c in &mut self.0 {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
    let mut reaper = Reaper(Vec::new());
    let mut attempts = 0;
    let (_s, out, ()) = until_not_transiently_held("persistent", |s, _| {
        attempts += 1;
        let c = s.duplicate(A);
        reaper.0.push(
            std::process::Command::new("/bin/sleep")
                .arg("300")
                .stdin(fs::File::open(s.path(A)).unwrap())
                .spawn()
                .unwrap(),
        );
        (s.reshare(&c), ())
    });
    assert_eq!(attempts, TRANSIENT_HOLD_ATTEMPTS);
    assert_eq!(
        out,
        ReshareOutcome::Skipped {
            reason: SkipReason::NotIdle
        },
        "a real holder must never be softened"
    );
}

/// Measurement, not a check: how long a child stays between `fork` and `exec`,
/// which is how long it holds a copy of every descriptor the process has open.
/// `Command::spawn` returns only after the exec, so its latency is that
/// window. Four threads spawn `git --version` 400 times each (the way
/// `Fx::g` does: own directory, cleared environment). Run on purpose, under
/// load, and keep the output:
/// `cargo test -p treepool-core --lib measure_fork_to_exec_window -- --ignored --nocapture`
#[test]
#[ignore = "measurement; run on purpose and record the load average"]
fn measure_fork_to_exec_window() {
    let dir = std::env::temp_dir();
    let all: Vec<Vec<f64>> = std::thread::scope(|sc| {
        let workers: Vec<_> = (0..4)
            .map(|_| {
                sc.spawn(|| {
                    let mut ms = Vec::new();
                    for _ in 0..400 {
                        let t = Instant::now();
                        let mut c = std::process::Command::new("/usr/bin/git")
                            .current_dir(&dir)
                            .env_clear()
                            .env("PATH", "/usr/bin:/bin")
                            .arg("--version")
                            .stdout(std::process::Stdio::null())
                            .spawn()
                            .unwrap();
                        ms.push(t.elapsed().as_secs_f64() * 1000.0);
                        c.wait().unwrap();
                    }
                    ms
                })
            })
            .collect();
        workers.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let mut v: Vec<f64> = all.into_iter().flatten().collect();
    v.sort_by(f64::total_cmp);
    let q = |p: f64| v[((v.len() - 1) as f64 * p) as usize];
    eprintln!(
        "fork-to-exec ms: n={} median={:.1} p99={:.1} p999={:.1} max={:.1}",
        v.len(),
        q(0.5),
        q(0.99),
        q(0.999),
        v[v.len() - 1]
    );
}
