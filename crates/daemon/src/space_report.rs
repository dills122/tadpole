//! Space numbers for `worktrees.list` and `worktrees.inspect` (backlog item 4.1).
//!
//! The daemon used to answer `0` for every space field, which a reader cannot tell from
//! "no bytes". This module measures with the E24 extent inventory
//! (`tadpole_core::space::measure`) and keeps the work cheap:
//!
//! - **On demand, per repository.** A measurement covers all worktrees of one repository
//!   in one scan (the main checkout must be scanned or every clone looks externally
//!   held), and its result is fresh for [`CACHE_TTL`] [design choice, not measured]. A
//!   list call for N worktrees scans once; calls inside the window read the cache.
//!   A changed set of worktrees (ids and paths) makes the cached numbers not fresh.
//! - **Never waited for by a screen (2026-12-08, owner bug: the first `worktrees.list` after
//!   the cache expired took 11 s on a 19-worktree repository with large `target/`
//!   directories, and the app's request times out at 10 s).** `worktrees.list` and
//!   `worktrees.inspect` use [`SpaceReporter::snapshot_after`]: the last known numbers come
//!   back at once, however old; an expired or missing result starts one scan per repository
//!   on a background thread, and nothing known yet is the "not measured" value below. A scan
//!   that changes numbers is announced as `events.worktreeChanged` with `fields: ["space"]`.
//!   At most one scan runs at a time in the whole daemon. No lock of the registry is held by
//!   a scan.
//! - **After the looks (issue #638).** A scan first lets the queued and running looks end
//!   (its [`Turn`]), so the two do not load the machine together and the scan's open
//!   directories do not make a look report a worktree as in use. Looks never wait for a
//!   scan. A scan waits until 30 seconds after it was queued at the latest, time at the
//!   gate included; looks queued while it runs run beside it.
//! - **Advisory for removal (#638).** A removal starts no scan: one holds files open in the
//!   worktrees, which the idle check can read as in use. It takes fresh numbers for exactly
//!   its set of worktrees, waiting at most [`ESTIMATE_WAIT`] in one call for scans a list
//!   already started; otherwise the estimate is unknown (zero on the wire). Nothing about
//!   whether a removal is safe depends on these numbers.
//! - **Bounded.** One scan visits at most [`MAX_FILES`] files across the repository
//!   [design choice]. A scan that goes over it is not repeated for [`TOO_LARGE_RETRY`]
//!   (issue #929), or for [`CACHE_TTL`] once the set of worktrees changes: a repository
//!   with many worktrees changes often. A scan runs at background I/O priority.
//! - **Dependencies (Tier B, T2b).** When the repository has seed directories under
//!   `<git common dir>/tadpole/deps/seeds`, they are one more owner in the same scan (so
//!   cloned `node_modules` read as shared) and the file budget grows by an allowance worked
//!   out from the seed markers, capped at `deps_report::DEP_FILES_CAP`. See [`crate::deps_report`].
//! - **Contained.** Only below each worktree's own root; symlinks are neither followed
//!   nor entered; another worktree nested inside one is not counted in it.
//!
//! **Wire encoding of "not measured"** (owner decision in the D3c approval, item 5; no
//! schema change). The schema's `WorktreeSpace` has four required numbers and no state, so:
//!
//! - NOT MEASURED (missing path, over the file budget, I/O failure, or no scan has finished
//!   yet): every byte field `0` and `unmeasurable.files` `0`, all zero.
//! - PARTLY measured: the real numbers plus `unmeasurable.files >= 1` and
//!   `allocated_upper_bound_bytes` where known.
//! - Measured: real numbers. A worktree with tracked files has `shared + private > 0` or
//!   `unmeasurable.files > 0`, so all-zero means "not measured" in practice. The one
//!   exception is a truly empty worktree, which is measured and also all-zero.
//!
//! This is the one place that encoding lives ([`wire`]); see docs/gates/evidence/4.1.md.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tadpole_core::space::measure::{
    measure_for_display, MeasureOptions, NotMeasured, SpaceState, Tree,
};

use crate::deps_report;
use crate::registry::{RepoRecord, WorktreeRecord};
use crate::server::lock;

/// How long a repository's measurement is reused [design choice, not measured]. Was 30 s;
/// raised for issue #929, where a list refreshed every 30 s rescanned every repository each
/// time. A changed set of worktrees is measured again at once whatever the age.
pub const CACHE_TTL: Duration = Duration::from_secs(5 * 60);
/// How long a repository over the file budget ([`MAX_FILES`]) is left alone before it is
/// scanned again [design choice, not measured]. Such a scan opens every file up to the budget
/// and then reports "not measured", so repeating it every [`CACHE_TTL`] only costs CPU
/// (issue #929). A changed set of worktrees is measured again after [`CACHE_TTL`].
pub const TOO_LARGE_RETRY: Duration = Duration::from_secs(30 * 60);
/// Longest one removal or cleanup call waits for space numbers, however many worktrees and
/// repositories it covers (#638).
pub const ESTIMATE_WAIT: Duration = Duration::from_secs(2);
/// Files one scan may visit across a repository's worktrees.
pub const MAX_FILES: u64 = 200_000;
/// Repositories kept in the cache before it is cleared.
const MAX_CACHED_REPOS: usize = 64;

/// What identifies a measurement: the worktrees (id, path) it covered.
type SetKey = Vec<(String, PathBuf)>;
type Results = BTreeMap<String, SpaceState>;

struct Measurement {
    rows: Results,
    too_large: bool,
}

/// Taken under the registry lock, before looks and seed probes can reorder RPCs.
/// Only relative order matters. No cache lock is needed under the registry lock.
pub(crate) fn read_order() -> u64 {
    static READS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    READS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

struct Entry {
    latest_read: u64,
    at: Instant,
    set: Arc<SetKey>,
    result: Arc<Results>,
    /// The scan went over the file budget: kept for [`TOO_LARGE_RETRY`], not the TTL.
    too_large: bool,
}

type Clock = Box<dyn Fn() -> Instant + Send + Sync>;
type Scanner = Box<dyn Fn(&[Tree], &MeasureOptions) -> Results + Send + Sync>;

/// Called once, from the scan's own thread, when a background scan that changed some
/// worktree's numbers is done. It gets the ids of those worktrees. It must not block.
pub type Notify = Box<dyn FnOnce(Vec<String>) + Send + 'static>;

/// Runs on the scan's own thread, before it measures and with the one-scan gate held, and
/// returns when the scan may start. It is given a check for a removal or cleanup waiting
/// for a number: once that says yes it must return. It must not wait without limit.
pub type Turn = Box<dyn FnOnce(&dyn Fn() -> bool) + Send + 'static>;

#[derive(Default)]
struct State {
    cache: HashMap<PathBuf, Entry>,
    /// One worker per common directory. Only the latest requested membership is retained.
    inflight: HashMap<PathBuf, Request>,
    /// Calls now waiting in [`SpaceReporter::removal_estimate`]. A scan waiting for its
    /// turn starts at once while there is one.
    estimates_waiting: usize,
}

struct Inner {
    ttl: Duration,
    opts: MeasureOptions,
    clock: Clock,
    scanner: Scanner,
    state: Mutex<State>,
    /// Signalled with `state` when a background scan ends.
    finished: Condvar,
    /// [`ESTIMATE_WAIT`], shorter or longer in tests.
    estimate_wait: Duration,
    /// Held for the length of one scan, so at most one scan runs at a time in the whole
    /// daemon, however many repositories or callers ask. Never wait for the gate while
    /// holding `state` or the registry.
    gate: Mutex<()>,
    scans: std::sync::atomic::AtomicU64,
    #[cfg(test)]
    plans: std::sync::atomic::AtomicU64,
    #[cfg(test)]
    seed_probes: std::sync::atomic::AtomicU64,
}

/// What one scan will cover.
struct Plan {
    common_dir: PathBuf,
    trees: Vec<Tree>,
    opts: MeasureOptions,
    set: Arc<SetKey>,
}

struct Request {
    latest_read: u64,
    plan: Arc<Plan>,
    /// First demand for a different set during a walk sets the next deadline.
    next_turn: Option<Turn>,
    notify: Notify,
}

/// All rows in one reply see the same result, even if a scan finishes between rows.
pub(crate) struct Snapshot(Option<Arc<Results>>);

impl Snapshot {
    fn get(&self, w: &WorktreeRecord) -> Option<&SpaceState> {
        self.0.as_ref()?.get(w.id.as_str())
    }

    pub(crate) fn value(&self, w: &WorktreeRecord) -> Value {
        let missing = SpaceState::NotMeasured(NotMeasured::Missing);
        wire(self.get(w).unwrap_or(&missing))
    }
}

pub struct SpaceReporter {
    inner: Arc<Inner>,
}

impl SpaceReporter {
    pub fn new(ttl: Duration, opts: MeasureOptions) -> Self {
        Self::build(
            ttl,
            opts,
            Box::new(Instant::now),
            Box::new(measure_for_display),
        )
    }

    fn build(ttl: Duration, opts: MeasureOptions, clock: Clock, scanner: Scanner) -> Self {
        Self {
            inner: Arc::new(Inner {
                ttl,
                opts,
                clock,
                scanner,
                state: Mutex::new(State::default()),
                finished: Condvar::new(),
                estimate_wait: ESTIMATE_WAIT,
                gate: Mutex::new(()),
                scans: std::sync::atomic::AtomicU64::new(0),
                #[cfg(test)]
                plans: std::sync::atomic::AtomicU64::new(0),
                #[cfg(test)]
                seed_probes: std::sync::atomic::AtomicU64::new(0),
            }),
        }
    }

    /// A reporter with an injected clock and scanner, so tests can make a scan outlast
    /// the TTL without waiting.
    #[cfg(test)]
    pub(crate) fn with_hooks(
        ttl: Duration,
        opts: MeasureOptions,
        clock: Clock,
        scanner: Scanner,
    ) -> Self {
        Self::build(ttl, opts, clock, scanner)
    }

    /// A different [`ESTIMATE_WAIT`] for tests. Call before the first scan.
    #[cfg(test)]
    pub(crate) fn with_estimate_wait(mut self, wait: Duration) -> Self {
        Arc::get_mut(&mut self.inner)
            .expect("no scan has started yet")
            .estimate_wait = wait;
        self
    }

    /// Scans done so far (tests assert on this instead of clocks).
    #[cfg(test)]
    pub(crate) fn scans(&self) -> u64 {
        self.inner.scans.load(std::sync::atomic::Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(crate) fn planning_counts(&self) -> (u64, u64) {
        use std::sync::atomic::Ordering::Relaxed;
        (
            self.inner.plans.load(Relaxed),
            self.inner.seed_probes.load(Relaxed),
        )
    }

    fn plan(&self, repo: &RepoRecord, siblings: &[WorktreeRecord]) -> Plan {
        #[cfg(test)]
        self.inner
            .plans
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut trees: Vec<Tree> = siblings
            .iter()
            .map(|w| Tree {
                id: w.id.as_str().to_owned(),
                root: w.path.clone(),
            })
            .collect();
        // Tier B (design 6.3): the seeds are one more owner of the same scan, or every cloned
        // dependency directory would look held outside it, and the dependency files get their
        // own extra budget. No seed: nothing is added and the scan is what it always was.
        let mut opts = self.inner.opts.clone();
        #[cfg(test)]
        self.inner
            .seed_probes
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Some(plan) = deps_report::plan(&repo.common_dir, siblings.len()) {
            opts.max_files = opts.max_files.saturating_add(plan.extra_files);
            trees.push(plan.tree);
        }
        let mut set: SetKey = trees
            .iter()
            .map(|t| (t.id.clone(), t.root.clone()))
            .collect();
        set.sort();
        Plan {
            common_dir: repo.common_dir.clone(),
            trees,
            opts,
            set: Arc::new(set),
        }
    }

    /// What one removal or cleanup call may spend waiting in [`Self::removal_estimate`].
    pub(crate) fn estimate_budget(&self) -> Duration {
        self.inner.estimate_wait
    }

    /// Removal's advisory estimate (#638): fresh numbers for exactly this worktree set.
    /// `0` means unknown. It starts no scan; it waits for one already queued or running,
    /// taking the time waited from `wait_left`, which the whole call shares.
    pub(crate) fn removal_estimate(
        &self,
        repo: &RepoRecord,
        siblings: &[WorktreeRecord],
        wanted: &WorktreeRecord,
        wait_left: &mut Duration,
    ) -> u64 {
        let plan = self.plan(repo, siblings);
        let mut st = lock(&self.inner.state);
        let waits = |st: &State| {
            st.inflight
                .get(&plan.common_dir)
                .is_some_and(|request| request.plan.set == plan.set)
                && self.inner.current(st, &plan).is_none()
        };
        let waiting = !wait_left.is_zero() && waits(&st);
        if waiting {
            st.estimates_waiting += 1;
        }
        while !wait_left.is_zero() && waits(&st) {
            let from = Instant::now();
            st = self
                .inner
                .finished
                .wait_timeout(st, *wait_left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
            *wait_left = wait_left.saturating_sub(from.elapsed());
        }
        if waiting {
            st.estimates_waiting -= 1;
        }
        match self
            .inner
            .current(&st, &plan)
            .and_then(|e| e.result.get(wanted.id.as_str()))
        {
            Some(SpaceState::Measured(m)) => m.reclaimable_bytes,
            _ => 0,
        }
    }

    /// Wait for a fresh measurement in scanner tests.
    #[cfg(test)]
    fn state_of(
        &self,
        repo: &RepoRecord,
        siblings: &[WorktreeRecord],
        wanted: &WorktreeRecord,
    ) -> SpaceState {
        let plan = self.plan(repo, siblings);
        let gate = lock(&self.inner.gate);
        if let Some(result) = self.inner.scan(&plan, &gate) {
            self.inner
                .store(&mut lock(&self.inner.state), &plan, result, read_order());
        }
        self.inner
            .current(&lock(&self.inner.state), &plan)
            .and_then(|e| e.result.get(wanted.id.as_str()).cloned())
            .unwrap_or(SpaceState::NotMeasured(NotMeasured::Missing))
    }

    /// Read one row in scanner tests, without a turn to wait for.
    #[cfg(test)]
    pub fn peek(
        &self,
        repo: &RepoRecord,
        siblings: &[WorktreeRecord],
        wanted: &WorktreeRecord,
        notify: Notify,
    ) -> Option<SpaceState> {
        self.snapshot_after(
            repo,
            siblings,
            read_order(),
            Box::new(|_: &dyn Fn() -> bool| {}),
            notify,
        )
        .get(wanted)
        .cloned()
    }

    /// One plan and one cached result per repository, without waiting for a scan.
    ///
    /// - Fresh numbers for this worktree set: returned.
    /// - Older numbers, expired or from a smaller set: returned as they are, and one scan
    ///   per repository is started on a background thread (none if one already runs).
    /// - Nothing known yet: an empty snapshot and the same background scan.
    ///
    /// `notify` is called from the scan thread once it has finished, with the ids whose
    /// numbers differ from before. A newer request for a different set replaces the
    /// outstanding plan and notification, preserving the original queue deadline.
    pub(crate) fn snapshot_after(
        &self,
        repo: &RepoRecord,
        siblings: &[WorktreeRecord],
        order: u64,
        turn: Turn,
        notify: Notify,
    ) -> Snapshot {
        let plan = self.plan(repo, siblings);
        let mut st = lock(&self.inner.state);
        let entry = st.cache.get_mut(&plan.common_dir);
        let known = Snapshot(entry.as_ref().map(|e| Arc::clone(&e.result)));
        let fresh = if let Some(e) = entry {
            if order < e.latest_read {
                return known;
            }
            e.latest_read = order;
            self.inner.is_fresh(e, &plan.set)
        } else {
            false
        };
        if let Some(request) = st.inflight.get_mut(&plan.common_dir) {
            if order < request.latest_read {
                return known;
            }
            request.latest_read = order;
            if request.plan.set != plan.set {
                request.plan = Arc::new(plan);
                request.notify = notify;
                request.next_turn.get_or_insert(turn);
                // A waiter for the old set can no longer use the queued result.
                if st.estimates_waiting != 0 {
                    self.inner.finished.notify_all();
                }
            }
        } else if !fresh {
            let inner = Arc::clone(&self.inner);
            let key = plan.common_dir.clone();
            let worker_key = key.clone();
            st.inflight.insert(
                key.clone(),
                Request {
                    latest_read: order,
                    plan: Arc::new(plan),
                    next_turn: None,
                    notify,
                },
            );
            let spawned = std::thread::Builder::new()
                .name("tadpole-space-scan".into())
                .spawn(move || inner.run(&worker_key, turn));
            if spawned.is_err() {
                st.inflight.remove(&key);
            }
        }
        known
    }
}

impl SpaceReporter {
    /// Whether a client has asked for this repository's space (a list or inspect peeked
    /// it): only those are kept measured by the live loop's refresh.
    #[cfg(test)]
    pub(crate) fn was_measured(&self, common_dir: &std::path::Path) -> bool {
        let st = lock(&self.inner.state);
        st.cache.contains_key(common_dir) || st.inflight.contains_key(common_dir)
    }
}

impl Inner {
    /// Whether `e` puts off another scan for the worktrees in `set`. It does not say the
    /// numbers are of that set: see [`Inner::current`].
    fn is_fresh(&self, e: &Entry, set: &SetKey) -> bool {
        let ttl = match (e.too_large, e.set.as_ref() == set) {
            (false, true) => self.ttl,
            (false, false) => return false,
            (true, true) => TOO_LARGE_RETRY.max(self.ttl),
            // A changed set may now fit the budget, but not on every change (#638).
            (true, false) => self.ttl,
        };
        (self.clock)()
            .checked_duration_since(e.at)
            .is_some_and(|d| d < ttl)
    }

    /// The fresh cache entry measured over exactly `plan`'s worktrees. An over-budget
    /// scan still has numbers for the volumes done first, and those change with the set.
    fn current<'a>(&self, st: &'a State, plan: &Plan) -> Option<&'a Entry> {
        st.cache
            .get(&plan.common_dir)
            .filter(|e| e.set == plan.set && self.is_fresh(e, &plan.set))
    }

    fn run(&self, key: &Path, mut turn: Turn) {
        let mut clear = Inflight {
            inner: self,
            key,
            active: true,
        };
        loop {
            let gate = lock(&self.gate);
            turn(&|| lock(&self.state).estimates_waiting > 0);
            // Coalesce all requests made while queued into this same turn.
            let plan = {
                let mut st = lock(&self.state);
                let request = st.inflight.get_mut(key).expect("worker owns its request");
                request.next_turn = None;
                Arc::clone(&request.plan)
            };
            let mut result = self.scan(&plan, &gate);
            let mut st = lock(&self.state);
            // Revalidate under the same lock as replacement. If membership changed
            // and returned to the same set during the walk, its result still fits.
            let pending = &st.inflight[key];
            if pending.plan.set != plan.set {
                if let Some(over) = result.as_mut().filter(|m| m.too_large) {
                    // Even a discarded walk spent the budget. Retain its retry
                    // time and set, but discard its partial numbers. Mark only
                    // previously measured rows still in the latest request so
                    // store announces the loss of their displayed numbers.
                    over.rows.clear();
                    if let Some(before) = st.cache.get(key) {
                        for tree in &pending.plan.trees {
                            if matches!(before.result.get(&tree.id), Some(SpaceState::Measured(_)))
                            {
                                over.rows.insert(
                                    tree.id.clone(),
                                    SpaceState::NotMeasured(NotMeasured::TooLarge {
                                        limit: plan.opts.max_files,
                                    }),
                                );
                            }
                        }
                    }
                } else if st
                    .cache
                    .get(key)
                    .is_some_and(|e| self.is_fresh(e, &pending.plan.set))
                {
                    result = None;
                } else {
                    let pending = st.inflight.get_mut(key).expect("worker owns its request");
                    turn = pending
                        .next_turn
                        .take()
                        .expect("changed set requested a turn");
                    continue;
                }
            }
            let request = st.inflight.remove(key).expect("worker owns its request");
            clear.active = false;
            let changed = result.map(|r| self.store(&mut st, &plan, r, request.latest_read));
            drop(st);
            drop(gate);
            self.finished.notify_all();
            if let Some(ids) = changed.filter(|ids| !ids.is_empty()) {
                (request.notify)(ids);
            }
            return;
        }
    }

    /// After waiting for the gate, recheck whether the scan is still needed.
    fn scan(&self, plan: &Plan, _gate: &MutexGuard<'_, ()>) -> Option<Measurement> {
        if lock(&self.state)
            .cache
            .get(&plan.common_dir)
            .is_some_and(|e| self.is_fresh(e, &plan.set))
        {
            return None;
        }
        self.scans
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // No lock but the gate is held while the volume is walked.
        let mut rows = (self.scanner)(&plan.trees, &plan.opts);
        rows.remove(deps_report::SEEDS_TREE_ID);
        let too_large = rows
            .values()
            .any(|s| matches!(s, SpaceState::NotMeasured(NotMeasured::TooLarge { .. })));
        Some(Measurement { rows, too_large })
    }

    fn store(&self, st: &mut State, plan: &Plan, result: Measurement, order: u64) -> Vec<String> {
        if st.cache.len() >= MAX_CACHED_REPOS && !st.cache.contains_key(&plan.common_dir) {
            st.cache.clear();
        }
        let before = st.cache.get(&plan.common_dir).map(|e| &e.result);
        let changed: Vec<String> = result
            .rows
            .iter()
            .filter(|(id, now)| before.and_then(|b| b.get(*id)) != Some(*now))
            .map(|(id, _)| id.clone())
            .collect();
        st.cache.insert(
            plan.common_dir.clone(),
            Entry {
                latest_read: order,
                at: (self.clock)(),
                set: Arc::clone(&plan.set),
                result: Arc::new(result.rows),
                too_large: result.too_large,
            },
        );
        changed
    }
}

/// Clear a failed worker's request even if the scanner panics.
struct Inflight<'a> {
    inner: &'a Inner,
    key: &'a Path,
    active: bool,
}

impl Drop for Inflight<'_> {
    fn drop(&mut self) {
        if self.active {
            lock(&self.inner.state).inflight.remove(self.key);
            self.inner.finished.notify_all();
        }
    }
}

/// The one reporter the daemon uses.
pub fn shared() -> &'static SpaceReporter {
    static R: OnceLock<SpaceReporter> = OnceLock::new();
    R.get_or_init(|| {
        SpaceReporter::new(
            CACHE_TTL,
            MeasureOptions {
                max_files: MAX_FILES,
                background_io: true,
            },
        )
    })
}

/// The one place "not measured" is encoded for the wire (see the module docs).
pub fn wire(state: &SpaceState) -> Value {
    match state {
        SpaceState::Measured(m) => json!({
            "shared_bytes": m.shared_bytes,
            "private_bytes": m.private_bytes,
            "estimated_reclaimable_bytes": m.reclaimable_bytes,
            "unmeasurable": {
                "files": m.unmeasurable_files,
                "allocated_upper_bound_bytes": m.unmeasurable_upper_bound_bytes,
            },
        }),
        // All zero: see the module docs. Deliberately the same value as a truly empty tree.
        SpaceState::NotMeasured(_) => json!({
            "shared_bytes": 0,
            "private_bytes": 0,
            "estimated_reclaimable_bytes": 0,
            "unmeasurable": { "files": 0, "allocated_upper_bound_bytes": 0 },
        }),
    }
}

/// A scanner tests drive by hand (no real timings): it says when it has started and
/// waits to be released, and its answer is whatever number the test last set.
#[cfg(test)]
pub(crate) mod controlled {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc::{channel, Receiver, Sender};
    use tadpole_core::space::measure::Measured;

    pub(crate) struct Control {
        /// One `()` per scan that has started.
        pub entered: Mutex<Receiver<()>>,
        /// One `()` lets one blocked scan finish.
        release: Mutex<Sender<()>>,
        /// The private and reclaimable bytes the next scan reports for every tree.
        pub answer: Arc<AtomicU64>,
        /// Scans running right now, and the most that ever ran together.
        pub running: Arc<AtomicU64>,
        pub peak: Arc<AtomicU64>,
        base: Instant,
        offset: Mutex<Duration>,
    }

    impl Control {
        pub(crate) fn release(&self) {
            self.release.lock().unwrap().send(()).unwrap();
        }
        /// Wait (bounded) until a scan has started.
        pub(crate) fn wait_started(&self) {
            self.entered
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .expect("a scan should have started");
        }
        pub(crate) fn advance(&self, d: Duration) {
            *self.offset.lock().unwrap() += d;
        }
        fn now(&self) -> Instant {
            self.base + *self.offset.lock().unwrap()
        }
    }

    /// A reporter whose scans block until `release()`.
    pub(crate) fn blocking(ttl: Duration) -> (Arc<Control>, SpaceReporter) {
        let (entered_tx, entered_rx) = channel();
        let (release_tx, release_rx) = channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let entered_tx = Mutex::new(entered_tx);
        let control = Arc::new(Control {
            entered: Mutex::new(entered_rx),
            release: Mutex::new(release_tx),
            answer: Arc::new(AtomicU64::new(1)),
            running: Arc::new(AtomicU64::new(0)),
            peak: Arc::new(AtomicU64::new(0)),
            base: Instant::now(),
            offset: Mutex::new(Duration::ZERO),
        });
        let (c_clock, c_scan) = (control.clone(), control.clone());
        let reporter = SpaceReporter::with_hooks(
            ttl,
            MeasureOptions::default(),
            Box::new(move || c_clock.now()),
            Box::new(move |trees, _| {
                let now = c_scan.running.fetch_add(1, Ordering::SeqCst) + 1;
                c_scan.peak.fetch_max(now, Ordering::SeqCst);
                entered_tx.lock().unwrap().send(()).unwrap();
                release_rx
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10))
                    .expect("the test should release the scan");
                c_scan.running.fetch_sub(1, Ordering::SeqCst);
                let private = c_scan.answer.load(Ordering::SeqCst);
                trees
                    .iter()
                    .map(|t| {
                        (
                            t.id.clone(),
                            SpaceState::Measured(Measured {
                                private_bytes: private,
                                reclaimable_bytes: private,
                                ..Measured::default()
                            }),
                        )
                    })
                    .collect()
            }),
        );
        (control, reporter)
    }

    pub(crate) fn private_of(state: &Option<SpaceState>) -> Option<u64> {
        match state {
            Some(SpaceState::Measured(m)) => Some(m.private_bytes),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{Availability, Head, Management, Presence, WorktreeId};
    use tadpole_core::space::measure::{measure, Measured};
    use tadpole_core::types::{BackendId, CommitId, Coverage, RepoId, VolumeId};

    fn wt(id: &str, path: &std::path::Path) -> WorktreeRecord {
        WorktreeRecord {
            id: WorktreeId::new(id.to_owned()),
            repo: RepoId::new("repo_x".to_owned()),
            path: path.to_path_buf(),
            admin_id: String::new(),
            head: Head::Detached(CommitId::new("0".repeat(40))),
            backend: BackendId::new("plain".to_owned()),
            coverage: Coverage::Unmanaged,
            presence: Presence::Present,
            last_activity: None,
        }
    }

    fn repo(dir: &std::path::Path) -> RepoRecord {
        RepoRecord {
            id: RepoId::new("repo_x"),
            display_name: "x".into(),
            common_dir: dir.join("common"),
            primary_path: dir.to_path_buf(),
            volume: VolumeId(1),
            volume_uuid: None,
            backend: BackendId::new("clone"),
            management: Management::Enabled,
            availability: Availability::Available,
        }
    }

    #[test]
    fn measured_values_go_to_the_wire_unchanged() {
        let v = wire(&SpaceState::Measured(Measured {
            shared_bytes: 5,
            private_bytes: 7,
            reclaimable_bytes: 9,
            // Not on the wire: the frozen schema has no field for it yet (#508).
            uncertain_bytes: 0,
            unmeasurable_files: 2,
            unmeasurable_upper_bound_bytes: 4096,
        }));
        assert_eq!(
            v,
            json!({"shared_bytes": 5, "private_bytes": 7, "estimated_reclaimable_bytes": 9,
                   "unmeasurable": {"files": 2, "allocated_upper_bound_bytes": 4096}})
        );
    }

    fn all_zero(v: &Value) -> bool {
        v["shared_bytes"] == 0
            && v["private_bytes"] == 0
            && v["estimated_reclaimable_bytes"] == 0
            && v["unmeasurable"]["files"] == 0
            && v["unmeasurable"]["allocated_upper_bound_bytes"] == 0
    }

    #[test]
    fn not_measured_is_all_zero_whatever_the_reason() {
        for why in [
            NotMeasured::Missing,
            NotMeasured::TooLarge { limit: 1 },
            NotMeasured::Failed("x".into()),
        ] {
            assert!(all_zero(&wire(&SpaceState::NotMeasured(why))));
        }
    }

    #[test]
    fn a_measured_worktree_with_files_never_serializes_as_all_zero() {
        // Partly measured: no measurable bytes, but unmeasurable files are said.
        let only_unmeasurable = wire(&SpaceState::Measured(Measured {
            unmeasurable_files: 3,
            ..Measured::default()
        }));
        assert!(!all_zero(&only_unmeasurable));
        assert_eq!(only_unmeasurable["unmeasurable"]["files"], 3);
        // Real files on disk, through the reporter and the wire.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("a")).unwrap();
        std::fs::write(dir.path().join("a/f"), vec![1u8; 9000]).unwrap();
        std::fs::write(dir.path().join("a/empty"), b"").unwrap();
        let w = wt("wt_a", &dir.path().join("a"));
        let r = SpaceReporter::new(CACHE_TTL, MeasureOptions::default());
        let st = r.state_of(&repo(dir.path()), std::slice::from_ref(&w), &w);
        assert!(matches!(st, SpaceState::Measured(_)));
        assert!(!all_zero(&wire(&st)), "{st:?}");
        // The documented exception: a truly empty worktree is measured and all-zero.
        assert!(all_zero(&wire(&SpaceState::Measured(Measured::default()))));
    }

    /// A clock tests move by hand, and a scanner that costs `scan_cost` of that time.
    struct Fake {
        base: Instant,
        offset: Mutex<Duration>,
    }

    impl Fake {
        fn advance(&self, d: Duration) {
            *self.offset.lock().unwrap() += d;
        }
        fn now(&self) -> Instant {
            self.base + *self.offset.lock().unwrap()
        }
    }

    fn fake_reporter(ttl: Duration, scan_cost: Duration) -> (std::sync::Arc<Fake>, SpaceReporter) {
        fake_reporter_with(ttl, MeasureOptions::default(), scan_cost)
    }

    fn fake_reporter_with(
        ttl: Duration,
        opts: MeasureOptions,
        scan_cost: Duration,
    ) -> (std::sync::Arc<Fake>, SpaceReporter) {
        let fake = std::sync::Arc::new(Fake {
            base: Instant::now(),
            offset: Mutex::new(Duration::ZERO),
        });
        let (c, sc) = (fake.clone(), fake.clone());
        let r = SpaceReporter::with_hooks(
            ttl,
            opts,
            Box::new(move || c.now()),
            Box::new(move |trees, opts| {
                let out = measure(trees, opts);
                sc.advance(scan_cost);
                out
            }),
        );
        (fake, r)
    }

    fn two_worktrees(dir: &std::path::Path) -> (RepoRecord, WorktreeRecord, WorktreeRecord) {
        for n in ["a", "b"] {
            std::fs::create_dir_all(dir.join(n)).unwrap();
            std::fs::write(dir.join(n).join("f"), vec![1u8; 9000]).unwrap();
        }
        (
            repo(dir),
            wt("wt_a", &dir.join("a")),
            wt("wt_b", &dir.join("b")),
        )
    }

    #[test]
    fn one_scan_serves_every_worktree_of_a_repository_until_it_expires_or_changes() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b.clone()];
        let (clock, r) = fake_reporter(Duration::from_secs(10), Duration::ZERO);
        r.state_of(&repo, &both, &a);
        clock.advance(Duration::from_secs(1));
        r.state_of(&repo, &both, &b);
        assert_eq!(r.scans(), 1, "second worktree reads the cache");
        clock.advance(Duration::from_secs(10));
        r.state_of(&repo, &both, &a);
        assert_eq!(r.scans(), 2, "expired");
        clock.advance(Duration::from_secs(1));
        r.state_of(&repo, std::slice::from_ref(&a), &a);
        assert_eq!(r.scans(), 3, "a changed worktree set is a new measurement");
    }

    /// A reporter whose budget (one file) the two worktrees of `two_worktrees` exceed.
    fn over_budget_reporter() -> (std::sync::Arc<Fake>, SpaceReporter) {
        let opts = MeasureOptions {
            max_files: 1,
            ..MeasureOptions::default()
        };
        fake_reporter_with(CACHE_TTL, opts, Duration::ZERO)
    }

    fn too_large(st: &SpaceState) -> bool {
        matches!(st, SpaceState::NotMeasured(NotMeasured::TooLarge { .. }))
    }

    /// Issue #929: a repository over the file budget was scanned again every TTL, opening
    /// every file up to the budget only to report "not measured" once more.
    #[test]
    fn an_over_budget_repository_is_not_scanned_again_until_the_retry_time() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b];
        let (clock, r) = over_budget_reporter();
        assert!(too_large(&r.state_of(&repo, &both, &a)));
        assert_eq!(r.scans(), 1);
        clock.advance(CACHE_TTL);
        assert!(too_large(&r.state_of(&repo, &both, &a)));
        assert_eq!(r.scans(), 1, "an over-budget result is kept past the TTL");
        clock.advance(TOO_LARGE_RETRY - CACHE_TTL - Duration::from_secs(1));
        r.state_of(&repo, &both, &a);
        assert_eq!(r.scans(), 1, "one second before the retry time");
        clock.advance(Duration::from_secs(1));
        r.state_of(&repo, &both, &a);
        assert_eq!(r.scans(), 2, "at the retry time it is measured again");
    }

    #[test]
    fn an_over_budget_repository_is_scanned_again_a_ttl_after_its_worktrees_change() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let one = std::slice::from_ref(&a);
        let (clock, r) = over_budget_reporter();
        assert!(too_large(&r.state_of(&repo, &[a.clone(), b], &a)));
        assert_eq!(r.scans(), 1);
        clock.advance(CACHE_TTL - Duration::from_secs(1));
        r.state_of(&repo, one, &a);
        assert_eq!(r.scans(), 1, "not on every change (#638)");
        clock.advance(Duration::from_secs(1));
        r.state_of(&repo, one, &a);
        assert_eq!(
            r.scans(),
            2,
            "a changed set does not wait for the whole retry"
        );
    }

    #[test]
    fn a_measured_repository_still_expires_at_the_ttl() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b];
        let (clock, r) = fake_reporter(CACHE_TTL, Duration::ZERO);
        assert!(matches!(
            r.state_of(&repo, &both, &a),
            SpaceState::Measured(_)
        ));
        clock.advance(CACHE_TTL);
        r.state_of(&repo, &both, &a);
        assert_eq!(
            r.scans(),
            2,
            "only an over-budget result waits for the retry time"
        );
    }

    #[test]
    fn a_cached_scan_expires_at_exactly_the_ttl() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b];
        let ttl = Duration::from_secs(10);
        let (clock, r) = fake_reporter(ttl, Duration::ZERO);
        r.state_of(&repo, &both, &a);
        assert_eq!(r.scans(), 1);
        clock.advance(ttl - Duration::from_secs(1));
        r.state_of(&repo, &both, &a);
        assert_eq!(r.scans(), 1, "one second before the TTL it is still fresh");
        clock.advance(Duration::from_secs(1));
        r.state_of(&repo, &both, &a);
        assert_eq!(r.scans(), 2, "at exactly the TTL the cached scan is stale");
    }

    #[test]
    fn a_scan_that_outlasts_the_ttl_is_still_reused_by_the_next_worktree_of_the_list() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b.clone()];
        // The scan takes three times the TTL on the injected clock.
        let ttl = Duration::from_secs(30);
        let (_clock, r) = fake_reporter(ttl, ttl * 3);
        // One list call: each worktree in turn, as `worktrees_list` renders them.
        for w in [&a, &b, &a, &b] {
            let st = r.state_of(&repo, &both, w);
            assert!(matches!(st, SpaceState::Measured(_)));
        }
        assert_eq!(
            r.scans(),
            1,
            "one scan for the whole list, not one per worktree"
        );
    }

    #[test]
    fn a_measured_tree_with_allocated_blocks_never_reports_zero_private_and_shared() {
        // A file and its own clone: blocks shared only inside the tree (E24 shared_within).
        let dir = tempfile::tempdir().unwrap();
        let w = dir.path().join("w");
        std::fs::create_dir_all(&w).unwrap();
        std::fs::write(w.join("orig"), vec![7u8; 20_000]).unwrap();
        let (s, d) = (w.join("orig"), w.join("copy"));
        let (cs, cd) = (
            std::ffi::CString::new(s.to_str().unwrap()).unwrap(),
            std::ffi::CString::new(d.to_str().unwrap()).unwrap(),
        );
        // SAFETY: valid NUL-terminated paths.
        if unsafe { libc::clonefile(cs.as_ptr(), cd.as_ptr(), 0) } != 0 {
            return; // not APFS: no clones to test
        }
        let rec = wt("wt_w", &w);
        let r = SpaceReporter::new(CACHE_TTL, MeasureOptions::default());
        let v = wire(&r.state_of(&repo(dir.path()), std::slice::from_ref(&rec), &rec));
        assert!(
            v["private_bytes"].as_u64().unwrap() + v["shared_bytes"].as_u64().unwrap() > 0,
            "{v}"
        );
    }

    #[test]
    fn a_folder_that_may_not_be_listed_leaves_the_other_worktrees_measured() {
        // #979: the daemon's numbers are only shown, so one locked folder must
        // not make every worktree of the repository read "not measured".
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let closed = std::path::Path::new(&b.path).join("closed");
        std::fs::create_dir(&closed).unwrap();
        let mode = |m| std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(m));
        mode(0o000).unwrap();
        let r = SpaceReporter::new(CACHE_TTL, MeasureOptions::default());
        let state = r.state_of(&repo, &[a.clone(), b.clone()], &a);
        mode(0o755).unwrap();
        assert!(matches!(state, SpaceState::Measured(_)), "{state:?}");
    }

    #[test]
    fn a_row_with_bytes_held_back_for_an_unlisted_folder_reads_not_measured() {
        // #979: `a` holds a clone pair of its own beside a file it shares with `b`.
        // With a folder of `b` unlisted, the pair cannot be claimed, and the wire has
        // no field to say so: a smaller figure would read as fact. `c` really frees
        // nothing and `d` has only its own file: both read as before.
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let c = wt("wt_c", &dir.path().join("c"));
        let d = wt("wt_d", &dir.path().join("d"));
        std::fs::create_dir_all(&c.path).unwrap();
        std::fs::create_dir_all(&d.path).unwrap();
        let synced = |p: &std::path::Path, byte: u8| {
            use std::io::Write;
            let mut f = std::fs::File::create(p).unwrap();
            f.write_all(&vec![byte; 20_000]).unwrap();
            f.sync_all().unwrap();
        };
        let clone = |from: &std::path::Path, to: &std::path::Path| {
            let c = |p: &std::path::Path| std::ffi::CString::new(p.to_str().unwrap()).unwrap();
            // SAFETY: valid NUL-terminated paths.
            unsafe { libc::clonefile(c(from).as_ptr(), c(to).as_ptr(), 0) == 0 }
        };
        synced(&a.path.join("pair"), 2);
        synced(&a.path.join("both"), 3);
        synced(&b.path.join("base"), 4);
        synced(&d.path.join("own"), 5);
        if !clone(&a.path.join("pair"), &a.path.join("pair2"))
            || !clone(&a.path.join("both"), &b.path.join("both"))
            || !clone(&b.path.join("base"), &c.path.join("base"))
        {
            return; // not APFS: no clones to test
        }
        let closed = b.path.join("closed");
        std::fs::create_dir(&closed).unwrap();
        let mode = |m| std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(m));
        let all = [a.clone(), b.clone(), c.clone(), d.clone()];
        let rows = || {
            let r = SpaceReporter::new(CACHE_TTL, MeasureOptions::default());
            [&a, &c, &d].map(|w| wire(&r.state_of(&repo, &all, w)))
        };
        let [a_before, c_before, d_before] = rows();
        mode(0o000).unwrap();
        let [a_after, c_after, d_after] = rows();
        mode(0o755).unwrap();
        assert!(
            a_before["estimated_reclaimable_bytes"].as_u64() > Some(0),
            "{a_before}"
        );
        assert!(
            all_zero(&a_after),
            "unknown, not a smaller figure: {a_after}"
        );
        assert_eq!(c_after["estimated_reclaimable_bytes"], 0, "{c_after}");
        assert!(!all_zero(&c_after), "a real zero is not unknown: {c_after}");
        assert_eq!(c_after, c_before);
        assert!(
            d_after["estimated_reclaimable_bytes"].as_u64() > Some(0),
            "{d_after}"
        );
        assert_eq!(d_after, d_before);
    }

    #[test]
    fn a_missing_worktree_is_not_measured_and_names_no_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let repo = repo(dir.path());
        let gone = wt("wt_gone", &dir.path().join("gone"));
        let r = SpaceReporter::new(CACHE_TTL, MeasureOptions::default());
        let st = r.state_of(&repo, std::slice::from_ref(&gone), &gone);
        assert_eq!(st, SpaceState::NotMeasured(NotMeasured::Missing));
    }

    // ---- stale-while-revalidate (`peek`) ----

    use super::controlled::{blocking, private_of};
    use std::sync::mpsc::{channel, Sender};

    /// A notify that reports the ids it was called with.
    fn notifier() -> (Notify, std::sync::mpsc::Receiver<Vec<String>>) {
        let (tx, rx): (Sender<Vec<String>>, _) = channel();
        (Box::new(move |ids| tx.send(ids).unwrap()), rx)
    }

    fn done(rx: &std::sync::mpsc::Receiver<Vec<String>>) -> Vec<String> {
        rx.recv_timeout(Duration::from_secs(10))
            .expect("the scan should finish and notify")
    }

    #[test]
    fn the_first_peek_returns_at_once_with_nothing_and_the_scan_fills_it_in() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b.clone()];
        let (ctl, r) = blocking(CACHE_TTL);
        let (notify, rx) = notifier();
        // The scanner is blocked: if `peek` waited for it, this would time out.
        assert_eq!(r.peek(&repo, &both, &a, notify), None, "not measured yet");
        ctl.wait_started();
        ctl.release();
        let mut ids = done(&rx);
        ids.sort();
        assert_eq!(ids, ["wt_a", "wt_b"]);
        assert_eq!(private_of(&r.peek(&repo, &both, &a, notifier().0)), Some(1));
        assert_eq!(r.scans(), 1, "fresh numbers start no scan");
    }

    #[test]
    fn a_peek_during_a_scan_returns_the_stale_numbers_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b];
        let (ctl, r) = blocking(Duration::from_secs(30));
        let (notify, rx) = notifier();
        r.peek(&repo, &both, &a, notify);
        ctl.wait_started();
        ctl.release();
        done(&rx);
        // Expired, and the next scan will say 7. While it is blocked the old 1 is returned.
        ctl.advance(Duration::from_secs(31));
        ctl.answer.store(7, std::sync::atomic::Ordering::SeqCst);
        let (notify, rx) = notifier();
        let snapshot = r.snapshot_after(&repo, &both, read_order(), Box::new(|_| {}), notify);
        assert_eq!(snapshot.value(&a)["private_bytes"], 1);
        ctl.wait_started();
        assert_eq!(
            private_of(&r.peek(&repo, &both, &a, notifier().0)),
            Some(1),
            "still the stale numbers while the scan runs"
        );
        ctl.release();
        assert_eq!(done(&rx).len(), 2, "both rows changed");
        assert_eq!(
            snapshot.value(&both[1])["private_bytes"],
            1,
            "the same reply must not mix scan generations"
        );
        assert_eq!(private_of(&r.peek(&repo, &both, &a, notifier().0)), Some(7));
    }

    #[test]
    fn an_older_registry_read_cannot_replace_a_newer_scan_or_cache_entry() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let one = std::slice::from_ref(&a);
        let both = [a.clone(), b];
        for cached in [false, true] {
            let (ctl, r) = blocking(CACHE_TTL);
            if cached {
                let (notify, rx) = notifier();
                r.peek(&repo, one, &a, notify);
                ctl.wait_started();
                ctl.release();
                assert_eq!(done(&rx), ["wt_a"]);
            }

            // Two older calls saw only a, but their looks finish after b is registered.
            let slow = read_order();
            let slower = read_order();
            let (notify, rx) = notifier();
            r.peek(&repo, &both, &a, notify);
            ctl.wait_started();
            let late = |order| {
                let (notify, rx) = notifier();
                r.snapshot_after(&repo, one, order, Box::new(|_| {}), notify);
                assert!(matches!(
                    rx.try_recv(),
                    Err(std::sync::mpsc::TryRecvError::Disconnected)
                ));
            };
            late(slow);
            ctl.release();
            if cached {
                assert_eq!(done(&rx), ["wt_b"]);
            } else {
                assert_eq!(done(&rx), ["wt_a", "wt_b"]);
            }
            late(slower);
            assert_eq!(
                private_of(&r.peek(&repo, &both, &both[1], notifier().0)),
                Some(1)
            );
            assert_eq!(r.scans(), 1 + u64::from(cached));
        }
    }

    #[test]
    fn returning_to_a_fresh_set_during_a_walk_needs_no_second_turn() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let one = std::slice::from_ref(&a);
        let both = [a.clone(), b];
        let (ctl, r) = blocking(CACHE_TTL);
        let (notify, rx) = notifier();
        r.peek(&repo, one, &a, notify);
        ctl.wait_started();
        ctl.release();
        done(&rx);

        let (old, old_events) = notifier();
        r.peek(&repo, &both, &a, old);
        ctl.wait_started();
        let (new, new_events) = notifier();
        let (turn_tx, turn_rx) = channel();
        let turn: Turn = Box::new(move |_| turn_tx.send(()).unwrap());
        r.snapshot_after(&repo, one, read_order(), turn, new);
        ctl.answer.store(7, std::sync::atomic::Ordering::SeqCst);
        ctl.release();
        for rx in [old_events, new_events] {
            assert!(matches!(
                rx.recv_timeout(Duration::from_secs(10)),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
            ));
        }
        assert!(turn_rx.try_recv().is_err());
        assert_eq!(private_of(&r.peek(&repo, one, &a, notifier().0)), Some(1));
        assert_eq!(r.scans(), 2);
    }

    #[test]
    fn membership_changed_during_the_turn_skips_the_obsolete_walk() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b];
        let (ctl, r) = blocking(CACHE_TTL);
        let (waiting, started) = channel();
        let (resume, paused) = channel();
        let turn: Turn = Box::new(move |_| {
            waiting.send(()).unwrap();
            paused.recv_timeout(Duration::from_secs(10)).unwrap();
        });
        let (old, old_events) = notifier();
        r.snapshot_after(&repo, std::slice::from_ref(&a), read_order(), turn, old);
        started.recv_timeout(Duration::from_secs(10)).unwrap();
        let (new, new_events) = notifier();
        let restart: Turn = Box::new(|_| panic!("the original turn already waited"));
        r.snapshot_after(&repo, &both, read_order(), restart, new);
        resume.send(()).unwrap();
        ctl.release();
        assert!(matches!(
            old_events.recv_timeout(Duration::from_secs(10)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        ));
        assert_eq!(done(&new_events), ["wt_a", "wt_b"]);
        assert_eq!(r.scans(), 1);
    }

    #[test]
    fn changed_membership_replaces_a_late_scan_without_publishing_it() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b];
        let (ctl, r) = blocking(CACHE_TTL);
        let (old, old_events) = notifier();
        r.peek(&repo, std::slice::from_ref(&a), &a, old);
        ctl.wait_started();
        let (new, new_events) = notifier();
        assert_eq!(r.peek(&repo, &both, &a, new), None);
        ctl.release();
        assert!(matches!(
            old_events.recv_timeout(Duration::from_secs(10)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        ));
        ctl.wait_started();
        assert_eq!(r.peek(&repo, &both, &a, notifier().0), None);
        // A preview for the superseded set must not spend the call's shared
        // estimate budget waiting for a scan it cannot use.
        let mut budget = r.estimate_budget();
        let one = std::slice::from_ref(&a);
        assert_eq!(r.removal_estimate(&repo, one, &a, &mut budget), 0);
        assert_eq!(budget, r.estimate_budget());
        ctl.answer.store(7, std::sync::atomic::Ordering::SeqCst);
        ctl.release();
        assert_eq!(done(&new_events), ["wt_a", "wt_b"]);
        assert_eq!(private_of(&r.peek(&repo, &both, &a, notifier().0)), Some(7));
        let mut wait = Duration::ZERO;
        assert_eq!(r.removal_estimate(&repo, &both, &a, &mut wait), 7);
        assert_eq!(r.removal_estimate(&repo, one, &a, &mut wait), 0);
        assert_eq!(r.scans(), 2);
        assert_eq!(ctl.peak.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    fn over_budget_with_b() -> (Arc<controlled::Control>, SpaceReporter) {
        let (ctl, mut r) = blocking(CACHE_TTL);
        let inner = Arc::get_mut(&mut r.inner).unwrap();
        let scan = std::mem::replace(&mut inner.scanner, Box::new(measure));
        inner.scanner = Box::new(move |trees, opts| {
            let mut result = scan(trees, opts);
            if let Some(b) = result.get_mut("wt_b") {
                *b = SpaceState::NotMeasured(NotMeasured::TooLarge { limit: 1 });
            }
            result
        });
        (ctl, r)
    }

    #[test]
    fn superseded_over_budget_walk_notifies_only_rows_losing_numbers() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let all = [a.clone(), b, wt("wt_c", &dir.path().join("c"))];
        let (ctl, r) = over_budget_with_b();
        let (first, events) = notifier();
        r.peek(&repo, &all[..1], &a, first);
        ctl.wait_started();
        ctl.release();
        assert_eq!(done(&events), ["wt_a"]);

        let (old, old_events) = notifier();
        r.peek(&repo, &all[..2], &a, old);
        ctl.wait_started();
        let (new, new_events) = notifier();
        assert_eq!(private_of(&r.peek(&repo, &all, &a, new)), Some(1));
        ctl.release();
        assert_eq!(done(&new_events), ["wt_a"]);
        assert!(matches!(
            old_events.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        ));
        let snapshot = r.snapshot_after(&repo, &all, read_order(), Box::new(|_| {}), notifier().0);
        for row in &all {
            assert!(all_zero(&snapshot.value(row)));
        }
        let mut wait = Duration::ZERO;
        assert_eq!(r.removal_estimate(&repo, &all[..2], &a, &mut wait), 0);
        assert_eq!(r.scans(), 2);
    }

    #[test]
    fn superseded_over_budget_walk_keeps_backoff_without_exposing_partial_numbers() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b];
        let one = std::slice::from_ref(&a);
        let (ctl, r) = over_budget_with_b();
        let (old, old_events) = notifier();
        r.peek(&repo, &both, &a, old);
        ctl.wait_started();
        let (new, new_events) = notifier();
        r.peek(&repo, one, &a, new);
        ctl.release();
        for rx in [old_events, new_events] {
            assert!(matches!(
                rx.recv_timeout(Duration::from_secs(10)),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
            ));
        }
        assert_eq!(r.peek(&repo, one, &a, notifier().0), None);
        assert_eq!(r.peek(&repo, &both, &a, notifier().0), None);
        assert_eq!(r.scans(), 1);
        ctl.advance(CACHE_TTL);
        let (notify, rx) = notifier();
        r.peek(&repo, one, &a, notify);
        ctl.release();
        assert_eq!(done(&rx), ["wt_a"]);
        assert_eq!(r.scans(), 2);
    }

    #[test]
    fn failed_scan_releases_the_repository_for_the_next_request() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b];
        let fail = std::sync::atomic::AtomicBool::new(true);
        let r = SpaceReporter::with_hooks(
            CACHE_TTL,
            MeasureOptions::default(),
            Box::new(Instant::now),
            Box::new(move |trees, opts| {
                assert!(!fail.swap(false, std::sync::atomic::Ordering::SeqCst));
                measure(trees, opts)
            }),
        );
        let (notify, rx) = notifier();
        assert_eq!(r.peek(&repo, &both, &a, notify), None);
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(10)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        ));
        let (notify, rx) = notifier();
        assert_eq!(r.peek(&repo, &both, &a, notify), None);
        assert_eq!(done(&rx), ["wt_a", "wt_b"]);
        assert_eq!(r.scans(), 2);
    }

    #[test]
    fn concurrent_peeks_start_one_scan() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b];
        let (ctl, r) = blocking(CACHE_TTL);
        let (notify, rx) = notifier();
        r.peek(&repo, &both, &a, notify);
        ctl.wait_started();
        for _ in 0..5 {
            assert_eq!(r.peek(&repo, &both, &a, notifier().0), None);
        }
        ctl.release();
        done(&rx);
        assert_eq!(r.scans(), 1);
        assert_eq!(
            ctl.peak.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "never two scans of one repository"
        );
    }

    #[test]
    fn removal_reads_a_scan_made_after_a_panic_poisoned_the_gate() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b];
        let (ctl, r) = blocking(CACHE_TTL);
        std::thread::scope(|scope| {
            let scan = scope.spawn(|| {
                let _gate = lock(&r.inner.gate);
                panic!("scan failed while holding the gate");
            });
            assert!(scan.join().is_err());
        });
        let (notify, rx) = notifier();
        r.peek(&repo, &both, &a, notify);
        ctl.release();
        done(&rx);
        let mut wait = Duration::ZERO;
        assert_eq!(r.removal_estimate(&repo, &both, &a, &mut wait), 1);
    }

    /// Issue #638: the preview measured its repository itself, for 40 s and more.
    #[test]
    fn removal_starts_no_scan() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let (_ctl, r) = blocking(CACHE_TTL);
        let mut wait = r.estimate_budget();
        assert_eq!(r.removal_estimate(&repo, &[a.clone(), b], &a, &mut wait), 0);
        assert!(!r.was_measured(&repo.common_dir), "no scan was queued");
        assert_eq!(wait, ESTIMATE_WAIT, "and there was nothing to wait for");
    }

    #[test]
    fn removals_of_one_call_share_one_wait_for_running_scans() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b];
        let mut other = repo.clone();
        other.common_dir = dir.path().join("other");
        let (ctl, r) = blocking(CACHE_TTL);
        let r = r.with_estimate_wait(Duration::from_millis(20));
        let (first, rx1) = notifier();
        let (second, rx2) = notifier();
        r.peek(&repo, &both, &a, first);
        r.peek(&other, &both, &a, second);
        // Neither scan is released, so these calls return only if the wait is bounded.
        let mut wait = r.estimate_budget();
        assert_eq!(
            r.removal_estimate(&repo, &both, &a, &mut wait),
            0,
            "unknown"
        );
        assert_eq!(wait, Duration::ZERO, "the first one used it up");
        assert_eq!(r.removal_estimate(&other, &both, &a, &mut wait), 0);
        ctl.release();
        ctl.release();
        done(&rx1);
        done(&rx2);
        assert_eq!(r.removal_estimate(&repo, &both, &a, &mut wait), 1);
    }

    #[test]
    fn removal_waits_for_a_scan_that_is_about_to_finish() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b];
        let (ctl, r) = blocking(CACHE_TTL);
        // The call returns when the scan does; the long wait is only a ceiling.
        let r = r.with_estimate_wait(Duration::from_secs(10));
        let (notify, rx) = notifier();
        r.peek(&repo, &both, &a, notify);
        ctl.wait_started();
        let mut wait = r.estimate_budget();
        std::thread::scope(|scope| {
            let estimate = scope.spawn(|| r.removal_estimate(&repo, &both, &a, &mut wait));
            ctl.release();
            assert_eq!(estimate.join().unwrap(), 1);
        });
        // The scan thread announces its numbers after waking the estimate.
        done(&rx);
    }

    #[test]
    fn a_removal_waiting_for_a_number_ends_a_scans_wait_for_its_turn() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b];
        let (ctl, r) = blocking(CACHE_TTL);
        ctl.release();
        // Waits far longer than this test may run, unless somebody is waiting for it.
        let turn: Turn = Box::new(|hurried: &dyn Fn() -> bool| {
            let began = Instant::now();
            while !hurried() {
                assert!(began.elapsed() < Duration::from_secs(120), "never hurried");
                std::thread::yield_now();
            }
        });
        let (notify, rx) = notifier();
        r.snapshot_after(&repo, &both, read_order(), turn, notify);
        let mut wait = Duration::from_secs(120);
        assert_eq!(r.removal_estimate(&repo, &both, &a, &mut wait), 1);
        done(&rx);
    }

    #[test]
    fn removal_uses_only_fresh_numbers_of_the_same_worktrees() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b];
        let (ctl, r) = blocking(CACHE_TTL);
        let (notify, rx) = notifier();
        r.peek(&repo, &both, &a, notify);
        ctl.release();
        done(&rx);
        let mut wait = Duration::ZERO;
        assert_eq!(r.removal_estimate(&repo, &both, &a, &mut wait), 1);
        let one = std::slice::from_ref(&a);
        assert_eq!(r.removal_estimate(&repo, one, &a, &mut wait), 0);
        ctl.advance(CACHE_TTL);
        assert_eq!(r.removal_estimate(&repo, &both, &a, &mut wait), 0);
    }

    /// An over-budget scan can have measured one volume before another went over. A new
    /// worktree may share those blocks, so the old number must not be offered as freed.
    #[test]
    fn an_over_budget_result_gives_no_estimate_once_the_worktrees_change() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b.clone()];
        let r = SpaceReporter::with_hooks(
            CACHE_TTL,
            MeasureOptions::default(),
            Box::new(Instant::now),
            Box::new(|trees, _| {
                trees
                    .iter()
                    .map(|t| {
                        let state = if t.id == "wt_a" {
                            SpaceState::Measured(Measured {
                                reclaimable_bytes: 7,
                                ..Measured::default()
                            })
                        } else {
                            SpaceState::NotMeasured(NotMeasured::TooLarge { limit: 1 })
                        };
                        (t.id.clone(), state)
                    })
                    .collect()
            }),
        );
        r.state_of(&repo, &both, &a);
        let mut wait = Duration::ZERO;
        assert_eq!(r.removal_estimate(&repo, &both, &a, &mut wait), 7);
        let clone = wt("wt_c", &b.path);
        let three = [a.clone(), b, clone];
        assert_eq!(r.removal_estimate(&repo, &three, &a, &mut wait), 0);
    }

    #[test]
    fn only_one_scan_runs_at_a_time_across_repositories() {
        let dir = tempfile::tempdir().unwrap();
        let (mut repo1, a, _) = two_worktrees(dir.path());
        let mut repo2 = repo1.clone();
        repo1.common_dir = dir.path().join("common1");
        repo2.common_dir = dir.path().join("common2");
        let (ctl, r) = blocking(CACHE_TTL);
        let (n1, rx1) = notifier();
        let (n2, rx2) = notifier();
        r.peek(&repo1, std::slice::from_ref(&a), &a, n1);
        r.peek(&repo2, std::slice::from_ref(&a), &a, n2);
        ctl.wait_started();
        // The second repository's scan is waiting for the gate, not running beside the first.
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(ctl.running.load(std::sync::atomic::Ordering::SeqCst), 1);
        // Whichever repository got the gate first finishes; only then does the other start.
        ctl.release();
        ctl.wait_started();
        ctl.release();
        done(&rx1);
        done(&rx2);
        assert_eq!(ctl.peak.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(r.scans(), 2);
    }

    #[test]
    fn a_scan_that_changed_nothing_notifies_nobody() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b];
        let (ctl, r) = blocking(Duration::from_secs(30));
        let (notify, rx) = notifier();
        r.peek(&repo, &both, &a, notify);
        ctl.wait_started();
        ctl.release();
        done(&rx);
        ctl.advance(Duration::from_secs(31));
        let (notify, rx) = notifier();
        r.peek(&repo, &both, &a, notify);
        ctl.wait_started();
        ctl.release();
        // Same numbers: the notify is dropped unused, so the receiver sees a closed channel.
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(10)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        ));
        assert_eq!(r.scans(), 2);
    }

    #[test]
    fn a_blocking_state_of_waits_for_the_running_scan_and_reuses_it() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b];
        let (ctl, r) = blocking(CACHE_TTL);
        let (notify, rx) = notifier();
        r.peek(&repo, &both, &a, notify);
        ctl.wait_started();
        let st = std::thread::scope(|s| {
            let waiter = s.spawn(|| r.state_of(&repo, &both, &a));
            std::thread::sleep(Duration::from_millis(100));
            ctl.release();
            waiter.join().unwrap()
        });
        done(&rx);
        assert!(matches!(st, SpaceState::Measured(_)));
        assert_eq!(r.scans(), 1, "the waiter reused the background scan");
    }

    // ---- Tier B (T2b): seeds in the scan and the dependency file budget ----

    fn write_seed(common: &std::path::Path, key: &str, entries: u64) -> PathBuf {
        let store = tadpole_core::deps::stage::Store::new(common);
        store.ensure().unwrap();
        let dir = store.seed_dir(key);
        std::fs::create_dir_all(dir.join("tree")).unwrap();
        let marker = json!({
            "version": 1, "key": {}, "key_hash": key, "targets": ["node_modules"],
            "shape_hash": "s", "target_shapes": {"node_modules": "s"}, "content_hash": "c",
            "entries": entries, "bytes": 1, "end_artefact": "e",
            "check": {"exit": 0, "flags": []}, "source_id": "x", "created_unix": 1,
            "node_version": "v20", "pm_version": "10", "tool": "t",
        });
        std::fs::write(dir.join("marker.json"), marker.to_string()).unwrap();
        dir
    }

    fn clone_dir(src: &std::path::Path, dst: &std::path::Path) -> bool {
        let (cs, cd) = (
            std::ffi::CString::new(src.to_str().unwrap()).unwrap(),
            std::ffi::CString::new(dst.to_str().unwrap()).unwrap(),
        );
        // SAFETY: valid NUL-terminated paths.
        unsafe { libc::clonefile(cs.as_ptr(), cd.as_ptr(), 0) == 0 }
    }

    /// The tree ids and file budget of each scan a recording reporter made.
    type Seen = std::sync::Arc<Mutex<Vec<(Vec<String>, u64)>>>;

    /// A reporter whose scanner records the tree ids and the file budget of each scan.
    fn recording_reporter() -> (Seen, SpaceReporter) {
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let s2 = seen.clone();
        let r = SpaceReporter::with_hooks(
            CACHE_TTL,
            MeasureOptions {
                max_files: MAX_FILES,
                background_io: false,
            },
            Box::new(Instant::now),
            Box::new(move |trees, opts| {
                s2.lock()
                    .unwrap()
                    .push((trees.iter().map(|t| t.id.clone()).collect(), opts.max_files));
                BTreeMap::new()
            }),
        );
        (seen, r)
    }

    #[test]
    fn without_a_seed_the_scan_is_exactly_what_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let (seen, r) = recording_reporter();
        r.state_of(&repo, &[a, b], &repo_wt(&repo));
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, vec!["wt_a".to_owned(), "wt_b".to_owned()]);
        assert_eq!(seen[0].1, MAX_FILES, "no extra budget");
    }

    fn repo_wt(_r: &RepoRecord) -> WorktreeRecord {
        wt("wt_a", std::path::Path::new("/nonexistent/a"))
    }

    #[test]
    fn the_cache_is_cleared_when_a_65th_repository_would_overflow_it() {
        let dir = tempfile::tempdir().unwrap();
        let (_seen, r) = recording_reporter();
        let w = wt("wt_a", std::path::Path::new("/nonexistent/a"));
        let repo_n = |i: usize| {
            let mut r = repo(dir.path());
            r.common_dir = dir.path().join(format!("common_{i}"));
            r
        };
        for i in 0..64 {
            r.state_of(&repo_n(i), std::slice::from_ref(&w), &w);
        }
        assert_eq!(r.scans(), 64);
        // Exactly 64 repositories fit: the first one is still a cache hit.
        r.state_of(&repo_n(0), std::slice::from_ref(&w), &w);
        assert_eq!(r.scans(), 64, "the 64th repository still fits");
        // A 65th distinct repository clears the cache before inserting itself.
        r.state_of(&repo_n(64), std::slice::from_ref(&w), &w);
        assert_eq!(r.scans(), 65);
        // Repository 0 was evicted by the clear, so asking again rescans it.
        r.state_of(&repo_n(0), std::slice::from_ref(&w), &w);
        assert_eq!(r.scans(), 66, "the cache cleared at MAX_CACHED_REPOS (64)");
    }

    #[test]
    fn a_seed_is_one_more_owner_and_a_150k_file_seed_raises_the_budget_to_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        // The marker of a seed of 150,000 entries (the size the design cares about); the
        // scan itself is recorded, not run.
        write_seed(&repo.common_dir, &"a".repeat(64), 150_000);
        let (seen, r) = recording_reporter();
        r.state_of(&repo, &[a.clone(), b], &a);
        let seen = seen.lock().unwrap();
        assert_eq!(
            seen[0].0,
            vec![
                "wt_a".to_owned(),
                "wt_b".to_owned(),
                deps_report::SEEDS_TREE_ID.to_owned()
            ]
        );
        // 150,000 x (1 seed + 3 copies) is over the cap: the budget is the base plus the cap.
        assert_eq!(seen[0].1, MAX_FILES + deps_report::DEP_FILES_CAP);
    }

    #[test]
    fn a_seed_appearing_invalidates_the_cached_scan() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b];
        let (_seen, r) = recording_reporter();
        r.state_of(&repo, &both, &a);
        r.state_of(&repo, &both, &a);
        assert_eq!(r.scans(), 1);
        write_seed(&repo.common_dir, &"a".repeat(64), 10);
        r.state_of(&repo, &both, &a);
        assert_eq!(r.scans(), 2, "the owner set changed: new measurement");
    }

    /// Real files: a worktree set that is over the old budget is measured once the seed's
    /// markers grant the allowance, and a seed plus two clones classify correctly.
    #[test]
    fn a_seed_and_two_clones_are_shared_and_a_scan_over_the_old_budget_is_measured() {
        let dir = tempfile::tempdir().unwrap();
        let repo = repo(dir.path());
        // The seed: 30 files of 20,000 bytes each.
        let key = "a".repeat(64);
        let seed = write_seed(&repo.common_dir, &key, 30);
        let src = seed.join("tree/node_modules");
        std::fs::create_dir_all(&src).unwrap();
        for i in 0..30 {
            std::fs::write(src.join(format!("f{i}")), vec![i as u8 + 1; 20_000]).unwrap();
        }
        let mut wts = Vec::new();
        for n in ["a", "b"] {
            let w = dir.path().join(n);
            std::fs::create_dir_all(&w).unwrap();
            std::fs::write(w.join("tracked.txt"), vec![9u8; 5_000]).unwrap();
            if !clone_dir(&src, &w.join("node_modules")) {
                return; // not APFS: no clones to classify
            }
            wts.push(wt(&format!("wt_{n}"), &w));
        }
        // A third worktree with its own, independent install: its bytes are private.
        let c = dir.path().join("c");
        std::fs::create_dir_all(c.join("node_modules")).unwrap();
        for i in 0..30 {
            std::fs::write(
                c.join("node_modules").join(format!("g{i}")),
                vec![200 - i as u8; 20_000],
            )
            .unwrap();
        }
        wts.push(wt("wt_c", &c));

        // Old budget would be 40 files: 3 worktrees alone visit 61 and the seed 30 more.
        let opts = MeasureOptions {
            max_files: 40,
            background_io: false,
        };
        let r = SpaceReporter::new(CACHE_TTL, opts.clone());
        let a = r.state_of(&repo, &wts, &wts[0]);
        let b = r.state_of(&repo, &wts, &wts[1]);
        let c = r.state_of(&repo, &wts, &wts[2]);
        let (SpaceState::Measured(a), SpaceState::Measured(b), SpaceState::Measured(c)) = (a, b, c)
        else {
            panic!("expected measured");
        };
        // The clones: their dependency bytes are held by the seed and each other.
        assert!(a.shared_bytes >= 30 * 20_000, "{a:?}");
        assert!(b.shared_bytes >= 30 * 20_000, "{b:?}");
        assert!(
            a.private_bytes < 30 * 20_000 && b.private_bytes < 30 * 20_000,
            "{a:?} {b:?}"
        );
        assert_eq!(a.reclaimable_bytes, a.private_bytes, "{a:?}");
        // The independent install is private.
        assert!(c.private_bytes >= 30 * 20_000, "{c:?}");
        assert_eq!(c.shared_bytes, 0, "{c:?}");

        // And without a seed in the picture the same budget is "too large" (the old
        // behaviour this item fixes): remove the marker so no plan is made.
        std::fs::remove_file(seed.join("marker.json")).unwrap();
        let r2 = SpaceReporter::new(CACHE_TTL, opts);
        assert_eq!(
            r2.state_of(&repo, &wts, &wts[0]),
            SpaceState::NotMeasured(NotMeasured::TooLarge { limit: 40 })
        );
    }

    /// How long does a scan of dependency-sized trees take? Run by hand, once, to set
    /// `deps_report::DEP_FILES_CAP` (the numbers are in that constant's documentation):
    /// `cargo test --release -p tadpole-daemon scan_rate -- --ignored --nocapture`.
    #[test]
    #[ignore = "measurement, creates 100,000 files"]
    fn scan_rate_of_dependency_files() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("src");
        for d in 0..100 {
            let p = base.join(format!("pkg{d}"));
            std::fs::create_dir_all(&p).unwrap();
            for f in 0..1000 {
                std::fs::write(p.join(format!("f{f}.js")), vec![(f % 250) as u8 + 1; 3000])
                    .unwrap();
            }
        }
        let mut trees = vec![Tree {
            id: "t0".into(),
            root: base.clone(),
        }];
        for i in 1..=5 {
            let dst = dir.path().join(format!("c{i}"));
            assert!(clone_dir(&base, &dst), "needs APFS");
            trees.push(Tree {
                id: format!("t{i}"),
                root: dst,
            });
        }
        for n in [1usize, 2, 4, 6] {
            let started = Instant::now();
            let out = measure(
                &trees[..n],
                &MeasureOptions {
                    max_files: u64::MAX,
                    background_io: true,
                },
            );
            let secs = started.elapsed().as_secs_f64();
            let files = 100_000 * n as u64;
            println!(
                "SCAN trees={n} files={files} secs={secs:.2} files_per_sec={:.0} measured={}",
                files as f64 / secs,
                out.values().all(|s| matches!(s, SpaceState::Measured(_)))
            );
        }
    }
}
