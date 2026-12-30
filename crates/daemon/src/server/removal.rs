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
//! review. Only a wrong typed path leaves a force review in place.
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

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use tadpole_core::classify::activity::{InactivityPolicy, SystemClock};
use tadpole_core::classify::groups::{Classification, Group, LocalItem, Protection, Reason};
use tadpole_core::classify::merge::{MergeAssessment, Note, TargetSpec};
use tadpole_core::clone::idle::{Busy, Idle, IdleBatch, IdleLook, IdlePolicy};
use tadpole_core::git::{Git, StatusCode, StatusEntry, StatusOptions, UntrackedMode};
use tadpole_core::types::RepoId;

use super::look_pace::{pacer, Entry, Lane, LANE_WAIT};
use super::repos::{now_secs, rfc3339, worktree_value, RowSettings};
use super::{
    id_with_prefix, lock, unknown_keys, Call, ErrorKind, Hub, Reply, RpcError, Server, Topic,
};
use crate::cleanup::{Cleaner, Item, Offer, Offered, SkipReason};
use crate::enroll::{reach, Reach};
use crate::force::{self, ForceConfirmation, ForceRemover, ForceReview, Risk};
use crate::registry::{Management, Registry, RepoRecord, WorktreeId, WorktreeRecord};
use crate::remove::{self, Confirmation, Held, Preview, Remover, Request, Settings};

/// The methods item WIRE-1 wires, for tests that tell them from the rest.
#[cfg(test)]
pub(super) const WIRED_WIRE1: [&str; 4] = [
    "worktrees.remove",
    "worktrees.forceRemove",
    "cleanup.candidates",
    "cleanup.remove",
];

/// A replacement for the idle detector. Tests give a deterministic one.
pub type IdleFn = Arc<dyn Fn(&Path, Duration, IdlePolicy) -> Idle + Send + Sync>;

/// How the removal engines run. The default is the daemon's own: the caller's Git
/// environment and the real idle detector.
#[derive(Clone, Default)]
pub struct RemovalEnv {
    /// Run Git with a scrubbed environment and this `HOME`. For tests.
    pub git_home: Option<PathBuf>,
    /// Replace the idle detector for a batch of previews or a test.
    pub idle: Option<IdleFn>,
}

/// What the removal handlers keep between calls.
pub(super) struct RemovalState {
    env: RemovalEnv,
    /// What each dry run showed, by worktree id. A destructive call is made only against
    /// an entry kept here; see the module docs.
    kept: Mutex<Kept>,
    /// The classifications `worktrees.list` showed lately, by worktree path. See
    /// [`Server::classify_into`].
    glances: Arc<Mutex<HashMap<PathBuf, Glance>>>,
    /// When a look at a worktree last failed (Git did not list it, say), by path. Kept as
    /// long as a good look is, so a worktree nobody can look at is not queued and waited
    /// for again on every call.
    failed: Arc<Mutex<HashMap<PathBuf, Instant>>>,
    /// What a list last showed for each worktree, so the worker announces a look only when
    /// it changes what somebody was shown.
    served: Arc<Mutex<HashMap<PathBuf, Value>>>,
    /// Looks waiting for, or being made by, the background workers.
    looks: Arc<Mutex<Looks>>,
    /// The looks running inside each worktree now, and the removals holding them off.
    own: Arc<OwnLooks>,
    /// Where the refreshes of shown looks take turns ([`super::look_pace`]).
    lane: Arc<Lane>,
    /// How long a removal waits for them ([`OWN_LOOK_WAIT`]; tests change it).
    own_wait: Duration,
    /// How long looks may hold back a space scan ([`SCAN_WAIT_LIMIT`]; tests change it).
    scan_limit: Duration,
    /// Times a waiting scan found looks in its way (tests).
    #[cfg(test)]
    scan_held: Arc<AtomicUsize>,
    /// Counts finished background looks; waiters sleep on it.
    settled: Arc<(Mutex<u64>, Condvar)>,
    /// How long one `worktrees.list` or `repos.list` call waits, in all, for looks that
    /// have never been made. Longer than that, the rows show "not looked at yet" and the
    /// worker's `events.worktreeChanged` fills them in.
    wait: Duration,
    /// How long after a failed look the next one is not started (see `failed`).
    retry_failed: Duration,
    /// Rows a request has waited for although it had an older look to show (tests).
    #[cfg(test)]
    stale_waits: AtomicUsize,
    /// Requests that reached the wait for a look (tests).
    #[cfg(test)]
    waits_begun: AtomicUsize,
    /// Worktree rows read from the registry to queue looks (tests).
    #[cfg(test)]
    rows_read: AtomicUsize,
    /// Times a caller has locked the registry (tests).
    #[cfg(test)]
    pub(super) holds: AtomicUsize,
    /// Most rows judged in one registry hold ([`ROWS_PER_HOLD`]; tests change it).
    rows_per_hold: usize,
    /// How long a shown look is served without asking for a new one ([`GLANCE_TTL`]).
    ttl: Duration,
    /// How old a shown look may be before a request waits for a new one ([`STALE_LOOK`];
    /// tests change both).
    stale_after: Duration,
}

impl Default for RemovalState {
    fn default() -> Self {
        Self {
            env: RemovalEnv::default(),
            kept: Mutex::default(),
            glances: Arc::default(),
            failed: Arc::default(),
            served: Arc::default(),
            looks: Arc::default(),
            own: Arc::default(),
            lane: Arc::default(),
            own_wait: OWN_LOOK_WAIT,
            scan_limit: SCAN_WAIT_LIMIT,
            #[cfg(test)]
            scan_held: Arc::default(),
            settled: Arc::default(),
            retry_failed: FAILED_LOOK_RETRY,
            #[cfg(test)]
            stale_waits: AtomicUsize::new(0),
            #[cfg(test)]
            waits_begun: AtomicUsize::new(0),
            #[cfg(test)]
            rows_read: AtomicUsize::new(0),
            #[cfg(test)]
            holds: AtomicUsize::new(0),
            rows_per_hold: ROWS_PER_HOLD,
            ttl: GLANCE_TTL,
            stale_after: STALE_LOOK,
            // Tests drive small repositories and want each first call to be complete, so
            // they wait long; the daemon waits a second (owner bug report 2026-12-08).
            wait: if cfg!(test) {
                Duration::from_secs(30)
            } else {
                FIRST_LOOK_WAIT
            },
        }
    }
}

/// Rows of one repository judged in one registry hold. A list of thousands is read in
/// several short holds, so another call gets the registry in between (#998).
const ROWS_PER_HOLD: usize = 256;

/// How long no look must be queued or running before a space scan starts: long enough for
/// the next list of a client that reads its repositories one after another. Tests take their
/// lists from one thread, so they need none.
const SCAN_QUIET: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 500 });

/// The longest a space scan is held back by looks, counted from when it is queued, so a
/// scan behind others at the one-scan gate does not start a new wait. After it the scan
/// runs beside the looks: a client that never stops asking cannot starve the space numbers.
const SCAN_WAIT_LIMIT: Duration = Duration::from_secs(30);

/// How often a waiting scan asks again.
const SCAN_SLICE: Duration = Duration::from_millis(if cfg!(test) { 2 } else { 100 });

/// Returns once no look has been queued or running for `quiet`, once somebody waits for a
/// number (`hurried`), or at `until`. Looks never wait for this. `busy` is called each
/// time it finds looks in the way.
fn wait_for_quiet(
    looks: &Mutex<Looks>,
    quiet: Duration,
    until: Instant,
    hurried: &dyn Fn() -> bool,
    busy: &dyn Fn(),
) {
    let mut quiet_since = None;
    while Instant::now() < until && !hurried() {
        // Queued paths stay in `queued` until their look has finished.
        let looking = lock(looks).repos.values().any(|q| !q.queued.is_empty());
        if looking {
            quiet_since = None;
            busy();
        } else if quiet_since.get_or_insert_with(Instant::now).elapsed() >= quiet {
            return;
        }
        std::thread::sleep(SCAN_SLICE);
    }
}

/// The look queues, one per repository (by repository id).
#[derive(Default)]
struct Looks {
    repos: HashMap<String, LookQueue>,
}

/// Jobs waiting, one a path, in the order they are to be taken, and found by path without
/// a walk: a repository can have thousands waiting, and requests add to them with the
/// registry held (#998).
struct Pending<J> {
    order: VecDeque<PathBuf>,
    jobs: HashMap<PathBuf, J>,
}

impl<J> Default for Pending<J> {
    fn default() -> Self {
        Self {
            order: VecDeque::new(),
            jobs: HashMap::new(),
        }
    }
}

impl<J> Pending<J> {
    fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.jobs.len()
    }

    fn contains(&self, path: &Path) -> bool {
        self.jobs.contains_key(path)
    }

    /// The job waiting for `path`, to be replaced where it is.
    fn get_mut(&mut self, path: &Path) -> Option<&mut J> {
        self.jobs.get_mut(path)
    }

    /// Whether any waiting path passes `f`.
    fn any(&self, f: impl Fn(&Path) -> bool) -> bool {
        self.order.iter().any(|p| f(p))
    }

    /// `path` must not be waiting already.
    fn push_back(&mut self, path: PathBuf, job: J) {
        self.order.push_back(path.clone());
        self.jobs.insert(path, job);
    }

    /// `path` must not be waiting already.
    fn push_front(&mut self, path: PathBuf, job: J) {
        self.order.push_front(path.clone());
        self.jobs.insert(path, job);
    }

    /// Takes the first job whose path passes `first`, else the oldest.
    fn take(&mut self, first: impl Fn(&Path) -> bool) -> Option<J> {
        let at = self.order.iter().position(|p| first(p)).unwrap_or(0);
        let path = self.order.remove(at)?;
        self.jobs.remove(&path)
    }

    fn clear(&mut self) {
        self.order.clear();
        self.jobs.clear();
    }
}

/// One repository's background looks: the pending jobs, the paths queued or running (one
/// look per worktree at a time), and whether its worker thread is alive. One worker per
/// repository means at most one worktree of a repository is walked at a time, however many
/// screens ask, and a slow repository never holds up the first looks of another.
#[derive(Default)]
struct LookQueue {
    pending: Pending<LookJob>,
    queued: HashSet<PathBuf>,
    running: bool,
    /// What the worker holds now, out of `pending`, and when it was read.
    taking: Option<(PathBuf, u64)>,
    /// The newest question asked about each path.
    asked: HashMap<PathBuf, Asked>,
    /// Queued paths a request is waiting for, whether their job is still pending or
    /// already taken: without limit (`None`: never looked at) or until its deadline.
    wanted: HashMap<PathBuf, Option<Instant>>,
    /// A look somebody waits for is pending, so the worker does not dawdle.
    urgent: Arc<AtomicBool>,
    /// The stamp of the pause or removal that last emptied this queue
    /// ([`LookQueue::drop_queued`]): work read before it is refused.
    dropped_before: u64,
    /// Looks ever queued here (tests).
    #[cfg(test)]
    queued_total: usize,
}

/// The newest question about one path. A batch is stamped when the registry is read
/// ([`crate::space_report::read_order`]) and reaches the queue with the registry free, so
/// batches can arrive in another order than they were read.
struct Asked {
    basis: Basis,
    /// The first read that asked this: a look read before it answers another question.
    since: u64,
    /// The latest read that asked it: a batch read before it is late.
    newest: u64,
}

/// Whether a request is still waiting for `path`, by [`LookQueue::wanted`].
fn awaited(wanted: &HashMap<PathBuf, Option<Instant>>, path: &Path, now: Instant) -> bool {
    wanted
        .get(path)
        .is_some_and(|until| until.is_none_or(|t| now < t))
}

impl LookQueue {
    fn any_pending_awaited(&self, now: Instant) -> bool {
        self.pending.any(|p| awaited(&self.wanted, p, now))
    }

    /// Notes the question about `path` read at `order`. `false`: a later read has asked
    /// already, so this one is late.
    fn note(&mut self, path: &Path, basis: &Basis, order: u64) -> bool {
        match self.asked.get_mut(path) {
            Some(a) if order < a.newest => return false,
            Some(a) => {
                if a.basis != *basis {
                    a.basis = basis.clone();
                    a.since = order;
                }
                a.newest = order;
            }
            None => {
                let first = Asked {
                    basis: basis.clone(),
                    since: order,
                    newest: order,
                };
                self.asked.insert(path.to_path_buf(), first);
            }
        }
        true
    }

    /// Whether a look read at `order` answers a question since replaced.
    fn replaced(&self, path: &Path, order: u64) -> bool {
        self.asked.get(path).is_some_and(|a| order < a.since)
    }

    /// Queue a look, unless the same question is already queued or being answered, or
    /// a later read has asked already. A newer question replaces one not started yet,
    /// and follows one already started, whose answer is then thrown away (issue #969).
    fn add(&mut self, job: LookJob) {
        if job.order < self.dropped_before
            || !self.note(&job.w.path, &Basis::of(&job.w, &job.settings), job.order)
        {
            return;
        }
        if let Some(held) = self.pending.get_mut(&job.w.path) {
            *held = job;
            return;
        }
        let outdated = self
            .taking
            .as_ref()
            .is_some_and(|(path, order)| *path == job.w.path && self.replaced(path, *order));
        if self.queued.insert(job.w.path.clone()) || outdated {
            #[cfg(test)]
            {
                self.queued_total += 1;
            }
            self.pending.push_back(job.w.path.clone(), job);
        }
    }

    /// The repository was paused or removed, at `order`: forgets what waits, and refuses
    /// what was read before then however late it arrives (#1017). A look already running
    /// is left to end, and its answer is not kept.
    fn drop_queued(&mut self, order: u64) {
        self.dropped_before = order;
        self.pending.clear();
        self.queued.clear();
        self.wanted.clear();
        self.urgent.store(false, Ordering::Relaxed);
    }
}

pub(super) struct LookJob {
    pub(super) repo: RepoRecord,
    pub(super) w: WorktreeRecord,
    pub(super) settings: Settings,
    /// When the row and settings were read from the registry
    /// ([`crate::space_report::read_order`]).
    pub(super) order: u64,
}

/// The service's own looks running inside each worktree now, and the removals that hold
/// them off (issue #541).
///
/// A look runs `git status` and walks the worktree, so while it runs the service itself has
/// a process (and open directories) inside. A removal's idle check made at that moment saw
/// them and answered `busy`. So a removal first stops new looks of its worktrees from
/// starting, then waits for the running ones to end, and only then reads Git and checks the
/// worktree; the looks start again when it is done. The idle check itself is unchanged:
/// every other process is judged exactly as before. It also keeps the service's own Git
/// from running inside a worktree while `git worktree remove` deletes it.
///
/// Waiting is bounded by [`OWN_LOOK_WAIT`] per call (a cleanup over several repositories
/// shares one deadline), well inside the app's 10 s request timeout
/// (`DaemonClient`) and the CLI's 30 s, so a removal never starts after its caller has
/// given up. If the looks have not ended by then, a destructive call does not go ahead: it
/// answers `skipped`/`busy` (the service itself is still reading the worktree), deletes
/// nothing and leaves the kept review in place, so trying again works. A dry run only reads,
/// so it goes ahead and may show `busy`.
#[derive(Default)]
pub(super) struct OwnLooks {
    state: Mutex<OwnUse>,
    changed: Condvar,
    /// Live previews somebody is waiting for now (`worktrees.inspect`).
    previews: AtomicUsize,
}

/// A foreground preview; see [`OwnLooks::preview`].
struct OwnPreview<'a>(&'a AtomicUsize);

impl Drop for OwnPreview<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct OwnUse {
    /// Looks running now, by worktree path.
    looks: HashMap<PathBuf, usize>,
    /// Removals under way, by worktree path.
    removals: HashMap<PathBuf, usize>,
    /// Removals waiting for a look to end (tests).
    waiting: usize,
    /// Looks waiting for a removal to end (tests).
    looks_waiting: usize,
}

/// How long a removal waits for the service's own looks of its worktrees to end. Short on
/// purpose: the app gives a request 10 s in all, and the removal still has to run.
const OWN_LOOK_WAIT: Duration = Duration::from_secs(3);

impl OwnLooks {
    /// A look at `path` starts. Waits while a removal of `path` is under way.
    fn look(self: &Arc<Self>, path: &Path) -> OwnLook {
        let mut st = lock(&self.state);
        if st.removals.get(path).is_some_and(|n| *n > 0) {
            st.looks_waiting += 1;
            while st.removals.get(path).is_some_and(|n| *n > 0) {
                st = self
                    .changed
                    .wait(st)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            st.looks_waiting -= 1;
        }
        *st.looks.entry(path.to_path_buf()).or_default() += 1;
        OwnLook {
            own: Arc::clone(self),
            path: path.to_path_buf(),
        }
    }

    /// A removal of `paths` starts: no new look of them starts until the guard is dropped,
    /// and this waits up to `limit` for the running ones to end.
    fn hold(self: &Arc<Self>, paths: &[PathBuf], limit: Duration) -> OwnHold {
        let deadline = Instant::now() + limit;
        let mut st = lock(&self.state);
        for p in paths {
            *st.removals.entry(p.clone()).or_default() += 1;
        }
        let running = |st: &OwnUse| {
            paths
                .iter()
                .any(|p| st.looks.get(p).is_some_and(|n| *n > 0))
        };
        if running(&st) {
            st.waiting += 1;
            while running(&st) {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                st = self
                    .changed
                    .wait_timeout(st, left)
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .0;
            }
            st.waiting -= 1;
        }
        OwnHold {
            drained: !running(&st),
            own: Arc::clone(self),
            paths: paths.to_vec(),
        }
    }

    /// A foreground preview starts. It does not hold looks off, but its idle check sees a
    /// running look as a process inside the worktree, so looks must not linger meanwhile.
    fn preview(&self) -> OwnPreview<'_> {
        self.previews.fetch_add(1, Ordering::Relaxed);
        OwnPreview(&self.previews)
    }

    /// Whether a removal of `path` or any preview is under way, so a look of it should
    /// finish quickly.
    fn wanted(&self, path: &Path) -> bool {
        self.previews.load(Ordering::Relaxed) > 0
            || lock(&self.state).removals.get(path).is_some_and(|n| *n > 0)
    }

    #[cfg(test)]
    fn waiting(&self) -> usize {
        lock(&self.state).waiting
    }

    /// Looks running now, over every worktree (tests).
    #[cfg(test)]
    fn running(&self) -> usize {
        lock(&self.state).looks.values().sum()
    }
}

/// A running look; ends when dropped.
struct OwnLook {
    own: Arc<OwnLooks>,
    path: PathBuf,
}

impl Drop for OwnLook {
    fn drop(&mut self) {
        let mut st = lock(&self.own.state);
        if let Some(n) = st.looks.get_mut(&self.path) {
            *n -= 1;
            if *n == 0 {
                st.looks.remove(&self.path);
            }
        }
        drop(st);
        self.own.changed.notify_all();
    }
}

/// A removal under way; lets looks of its worktrees start again when dropped.
pub(super) struct OwnHold {
    /// Every look of these worktrees had ended when the hold was taken. When false, a
    /// destructive call must not go ahead (see [`OwnLooks`]).
    pub(super) drained: bool,
    own: Arc<OwnLooks>,
    paths: Vec<PathBuf>,
}

impl Drop for OwnHold {
    fn drop(&mut self) {
        let mut st = lock(&self.own.state);
        for p in &self.paths {
            if let Some(n) = st.removals.get_mut(p) {
                *n -= 1;
                if *n == 0 {
                    st.removals.remove(p);
                }
            }
        }
        drop(st);
        self.own.changed.notify_all();
    }
}

/// How long a call with nothing looked at yet waits for the first looks, in all.
const FIRST_LOOK_WAIT: Duration = Duration::from_secs(1);

/// How a handler wants a worktree looked at.
#[derive(Clone, Copy)]
pub(super) enum Look {
    /// A fresh look now, however long it takes (`worktrees.inspect`).
    Fresh,
    /// The last look, at once, however old; an old or missing one is refreshed in the
    /// background. Nothing looked at yet: wait for the first look until the instant given,
    /// then answer without it.
    Cached { wait_until: Instant },
}

/// How long `worktrees.list` reuses a classification. The look reads Git and walks the
/// whole worktree for the idle check, which is far too slow to repeat on every refresh of
/// a screen. Short, so a label is never old news; removal and cleanup never use it.
const GLANCE_TTL: Duration = Duration::from_secs(30);

/// How old a shown look may be before a list call waits, within its one budget, for a new
/// one [design choice, not measured]. Nothing looks again on a timer: a quiet worktree is
/// walked only when somebody asks, so the first answer after a long quiet spell would
/// otherwise be hours old, and a command-line call gets no second one.
const STALE_LOOK: Duration = Duration::from_secs(5 * 60);

/// How long after a look failed the next one is left alone. A failure (Git does not list the
/// path, as for a volume that is not mounted) is kept for this long, so a screen that
/// refreshes at every event does not start a failing Git call each time, and no call
/// waits for one. Short, so a worktree that comes back is looked at soon.
const FAILED_LOOK_RETRY: Duration = Duration::from_secs(10);

/// The settings that decide eligibility, as they apply to one repository.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Policy {
    /// The idle period that applies, whichever setting supplies it.
    inactivity_days: u32,
    target: TargetSpec,
}

impl Policy {
    fn of(settings: &Settings) -> Self {
        Self {
            inactivity_days: settings.policy.threshold().days,
            target: settings.target.clone(),
        }
    }
}

/// What a look is judged under. A look made under anything else does not answer the
/// question asked now, however young it is (issue #969).
#[derive(Clone, PartialEq, Eq)]
struct Basis {
    /// The recorded activity; a change moves the classification.
    last_activity: Option<i64>,
    policy: Policy,
}

impl Basis {
    /// Whether this is what `w` is judged under now.
    fn is(&self, w: &WorktreeRecord, policy: &Policy) -> bool {
        self.last_activity == w.last_activity && self.policy == *policy
    }

    fn of(w: &WorktreeRecord, settings: &Settings) -> Self {
        Self {
            last_activity: w.last_activity,
            policy: Policy::of(settings),
        }
    }
}

/// One look at a worktree, kept for [`GLANCE_TTL`].
#[derive(Clone)]
pub(super) struct Glance {
    at: Instant,
    /// Wall-clock seconds of the look, shown as `merge.checked_at`.
    taken: i64,
    /// What the look was judged under; a change makes the look unusable.
    basis: Basis,
    classification: Classification,
    merge: Option<MergeAssessment>,
    /// The worktree's own last activity, when the registry had none (a hint, see
    /// [`apply_observed`]).
    observed: Option<i64>,
}

/// The reviews a dry run keeps. One entry per worktree and kind (and connection, for force); a
/// new dry run of a worktree replaces its entries, and an entry is used up by the call that
/// uses it.
#[derive(Default)]
struct Kept {
    /// `worktrees.remove`: the confirmation of a preview that was removable.
    normal: HashMap<String, Confirmation>,
    /// `worktrees.forceRemove`: the review of a preview normal removal would refuse, by the
    /// connection it was shown on.
    force: HashMap<(u64, String), ForceReview>,
    /// `cleanup.remove`: the offered entries of a preview that were ready.
    offered: HashMap<String, Offered>,
}

impl Kept {
    fn forget(&mut self, conn: u64, id: &str) {
        self.normal.remove(id);
        self.force.remove(&(conn, id.to_owned()));
        self.offered.remove(id);
    }
}

impl RemovalState {
    #[cfg(test)]
    pub(super) fn with_env(env: RemovalEnv) -> Self {
        Self {
            env,
            ..Self::default()
        }
    }

    /// How long a failed look is left alone before the next one (tests).
    #[cfg(test)]
    pub(super) fn with_failed_retry(mut self, after: Duration) -> Self {
        self.retry_failed = after;
        self
    }

    /// How long a removal waits for the service's own looks to end (tests).
    #[cfg(test)]
    pub(super) fn with_own_look_wait(mut self, wait: Duration) -> Self {
        self.own_wait = wait;
        self
    }

    /// How long a call waits for looks never made before (tests).
    #[cfg(test)]
    pub(super) fn with_look_wait(mut self, wait: Duration) -> Self {
        self.wait = wait;
        self
    }

    /// How long looks may hold back a space scan (tests).
    #[cfg(test)]
    pub(super) fn with_scan_limit(mut self, limit: Duration) -> Self {
        self.scan_limit = limit;
        self
    }

    /// How long a shown look is served, and how old it may be before a request waits for
    /// a new one (tests).
    #[cfg(test)]
    pub(super) fn with_look_age(mut self, ttl: Duration, stale_after: Duration) -> Self {
        self.ttl = ttl;
        self.stale_after = stale_after;
        self
    }

    /// How many rows one registry hold judges (tests).
    #[cfg(test)]
    pub(super) fn with_rows_per_hold(mut self, rows: usize) -> Self {
        self.rows_per_hold = rows;
        self
    }
}

/// Why the service will not look at a repository's worktrees.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Untouchable {
    Paused,
    Offline,
}

impl Untouchable {
    /// The `skipped` reason on the wire.
    fn reason(self) -> &'static str {
        match self {
            Self::Paused => "protected",
            Self::Offline => "unavailable",
        }
    }
}

/// A worktree the registry names, with what the engines need to look at it.
struct Subject {
    repo: RepoRecord,
    wt: WorktreeRecord,
    /// Every worktree of the repository, for the space estimate.
    siblings: Vec<WorktreeRecord>,
    settings: Settings,
}

impl Subject {
    fn request(&self) -> Request<'_> {
        Request {
            repo_dir: &self.repo.primary_path,
            worktree: &self.wt.path,
            last_activity: self.wt.last_activity,
        }
    }

    /// Advisory; see [`crate::space_report::SpaceReporter::removal_estimate`].
    fn estimate(
        &self,
        space: &crate::space_report::SpaceReporter,
        wait_left: &mut Duration,
    ) -> u64 {
        space.removal_estimate(&self.repo, &self.siblings, &self.wt, wait_left)
    }

    fn id(&self) -> &str {
        self.wt.id.as_str()
    }

    fn item(&self) -> Item {
        Item {
            repo_dir: self.repo.primary_path.clone(),
            worktree: self.wt.path.clone(),
            last_activity: self.wt.last_activity,
        }
    }
}

// ---------------------------------------------------------------------------
// Params and errors
// ---------------------------------------------------------------------------

fn worktree_id_of(v: Option<&Value>, field: &str) -> Result<WorktreeId, RpcError> {
    match v {
        Some(Value::String(s)) if id_with_prefix(s, "wt_") => Ok(WorktreeId::new(s.clone())),
        _ => Err(RpcError::invalid_params(field, "Needs a worktree id.")),
    }
}

fn dry_run_of(params: &Map<String, Value>) -> Result<bool, RpcError> {
    match params.get("dry_run") {
        None => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(RpcError::invalid_params(
            "dry_run",
            "Must be true or false.",
        )),
    }
}

fn with_ids(e: RpcError, ids: &[&str]) -> RpcError {
    e.with_details(json!({ "worktree_ids": ids }))
}

fn protected(id: &str, message: &str) -> RpcError {
    with_ids(RpcError::new(ErrorKind::Protected, message), &[id])
}

fn changed(id: &str) -> RpcError {
    with_ids(
        RpcError::new(
            ErrorKind::Changed,
            "The worktree changed since it was reviewed. Review it again.",
        ),
        &[id],
    )
}

fn not_found(ids: &[&str]) -> RpcError {
    RpcError::new(ErrorKind::WorktreeNotFound, "The worktree id is unknown.")
        .with_details(json!({ "worktree_ids": ids, "field": "worktree_id" }))
}

/// An id the registry does not hold, for the cleanup methods, which do not declare
/// `worktree_not_found`: a bad parameter.
fn unknown_id(field: &str, ids: &[&str]) -> RpcError {
    RpcError::new(ErrorKind::InvalidParams, "The worktree id is unknown.")
        .with_details(json!({ "field": field, "worktree_ids": ids }))
}

fn git_unreadable() -> RpcError {
    RpcError::new(
        ErrorKind::InternalError,
        "Git could not list the repository's worktrees.",
    )
}

// ---------------------------------------------------------------------------
// Classification to the wire
// ---------------------------------------------------------------------------

/// Whether a check could not run or the directory is not there.
fn is_unavailable(r: &Reason) -> bool {
    matches!(
        r,
        Reason::DirectoryMissing
            | Reason::PresenceUnknown
            | Reason::ProtectionUnknown(_)
            | Reason::IdleNotChecked
            | Reason::IdleUnknown(_)
            | Reason::ActivityUnknown(_)
            | Reason::HeadNotObserved
            | Reason::LocalDataUnknown(_)
    )
}

/// The reason a not-ready worktree is `skipped`.
fn removal_reason(c: &Classification) -> &'static str {
    if c.reasons.iter().any(|r| matches!(r, Reason::InUse(_))) {
        "busy"
    } else if c.reasons.iter().any(is_unavailable) {
        "unavailable"
    } else {
        "protected"
    }
}

/// `blockers` of a preview: what stops removal whatever the user confirms.
fn blockers_of(c: &Classification) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    let mut add = |b: &'static str| {
        if !out.contains(&b) {
            out.push(b);
        }
    };
    if matches!(c.protection, Some(Protection::MainCheckout)) {
        add("main");
    }
    if matches!(c.protection, Some(Protection::Locked)) {
        add("locked");
    }
    for r in &c.reasons {
        match r {
            Reason::MainCheckout => add("main"),
            Reason::Locked => add("locked"),
            Reason::InUse(Busy::RecentChange) => add("changing"),
            Reason::InUse(_) => add("busy"),
            r if is_unavailable(r) => add("unavailable"),
            _ => {}
        }
    }
    out
}

fn cleanup_group(g: Group) -> &'static str {
    match g {
        Group::Current => "current",
        Group::ReadyToRemove => "ready_to_remove",
        // Nothing unanswered is ever offered as ready; it stays visible for review.
        Group::NeedsReview | Group::Unknown => "needs_review",
    }
}

fn cleanup_reasons(c: &Classification) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    let mut add = |s: &'static str| {
        if !out.contains(&s) {
            out.push(s);
        }
    };
    for r in &c.reasons {
        match r {
            Reason::RecentActivity { .. } => add("recently_active"),
            Reason::Inactive { .. } => add("idle_beyond_threshold"),
            Reason::IncludedInTarget => add("integration_confirmed"),
            Reason::MergeNotConfirmed => add("integration_unconfirmed"),
            Reason::MergeNotChecked | Reason::MergeUnknown(_) | Reason::HeadMoved { .. } => {
                add("integration_unknown");
            }
            Reason::LocalData(LocalItem::CommitsAtRisk) => add("commits_at_risk"),
            Reason::LocalData(_) => add("local_data"),
            Reason::IdleNotChecked | Reason::IdleUnknown(_) | Reason::ActivityUnknown(_) => {
                add("activity_unknown");
            }
            Reason::InUse(_) => add("busy"),
            Reason::DirectoryMissing
            | Reason::PresenceUnknown
            | Reason::ProtectionUnknown(_)
            | Reason::HeadNotObserved
            | Reason::LocalDataUnknown(_) => add("unavailable"),
            Reason::MainCheckout | Reason::Locked => add("protected"),
            Reason::NeverAdvanced | Reason::HistoryUnproven => add("new_branch_at_old_commit"),
            Reason::IdleChecked | Reason::BranchAdvanced => {}
        }
    }
    if c.protection.is_some() {
        add("protected");
    }
    out
}

// ---------------------------------------------------------------------------
// The list's state fields, from the same classification
// ---------------------------------------------------------------------------

/// Fills `local_changes`, `merge`, `activity` and `cleanup` of a worktree value from one
/// classification, the one `cleanup.candidates` and the removal methods use. The list and
/// the cleanup screen therefore cannot disagree.
///
/// Everything is read from the classification's reasons:
/// - `local_changes`: `changes` when tracked or untracked files were found, `clean` when
///   both checks ran and found nothing, `unknown` when a check could not run. Staged and
///   unstaged are not told apart by the engine, so both stay `null`. `ignored` is `true`
///   only for ignored files that need review (names that look like secrets), else `null`.
/// - `merge`: `included`, `not_confirmed` or `unknown`. With the assessment (the list and
///   inspect have it) the target and freshness are exact; without it the answer is marked
///   `stale`, because how fresh the target was is not known here.
/// - `activity`: `active` for use or recent activity, `idle` when quiet for the threshold
///   and the idle check agreed, otherwise `unknown`.
pub(super) fn apply_classification(
    value: &mut Value,
    c: &Classification,
    merge: Option<&MergeAssessment>,
    now: i64,
) {
    let has = |r: Reason| c.reasons.contains(&r);
    let check = |item: LocalItem| {
        if has(Reason::LocalData(item)) {
            Some(true)
        } else if has(Reason::LocalDataUnknown(item)) {
            None
        } else {
            Some(false)
        }
    };
    let (tracked, untracked) = (
        check(LocalItem::TrackedChanges),
        check(LocalItem::Untracked),
    );
    let state = if tracked == Some(true) || untracked == Some(true) {
        "changes"
    } else if tracked.is_none() || untracked.is_none() {
        "unknown"
    } else {
        "clean"
    };
    value["local_changes"] = json!({
        "state": state,
        "staged": null,
        "unstaged": null,
        "untracked": untracked,
        "ignored": (check(LocalItem::Ignored) == Some(true)).then_some(true),
    });

    let merge_state = if has(Reason::IncludedInTarget) {
        "included"
    } else if has(Reason::MergeNotConfirmed) {
        "not_confirmed"
    } else {
        "unknown"
    };
    let target = merge
        .and_then(|m| m.target.as_ref())
        .map_or_else(|| value["merge"]["target"].clone(), |t| json!(t.reference));
    let stale = merge_state == "unknown"
        || merge.is_none_or(|m| {
            m.notes
                .iter()
                .any(|n| matches!(n, Note::StaleTarget { .. } | Note::FreshnessUnknown))
        });
    value["merge"] = json!({
        "state": merge_state,
        "target": target,
        "checked_at": (merge_state != "unknown").then(|| rfc3339(now)),
        "stale": stale,
    });

    let idle_unanswered = c
        .reasons
        .iter()
        .any(|r| matches!(r, Reason::IdleNotChecked | Reason::IdleUnknown(_)));
    let in_use = c.reasons.iter().any(|r| matches!(r, Reason::InUse(_)));
    let recent = c.reasons.iter().find_map(|r| match r {
        Reason::RecentActivity { days, .. } => Some(*days),
        _ => None,
    });
    let quiet = c.reasons.iter().find_map(|r| match r {
        Reason::Inactive { days, .. } => Some(*days),
        _ => None,
    });
    let (activity_state, days) = match (in_use, recent, quiet) {
        (true, _, _) => ("active", None),
        (_, Some(d), _) => ("active", Some(d)),
        (_, _, Some(d)) if !idle_unanswered => ("idle", Some(d)),
        _ => ("unknown", None),
    };
    value["activity"]["state"] = json!(activity_state);
    value["activity"]["inactive_days"] = json!(days);

    value["cleanup"] = json!({ "group": cleanup_group(c.group), "reasons": cleanup_reasons(c) });
}

/// Shows what the worktree's own history and files said about its last activity, when the
/// registry has no time: `last_observed`, and `inactive_days` where the state is `unknown`
/// (a time only they gave is never called `active`). Never changes the state.
pub(super) fn apply_observed(value: &mut Value, observed: Option<i64>, now: i64) {
    let Some(at) = observed else { return };
    if value["activity"]["last_observed"].is_null() {
        value["activity"]["last_observed"] = json!(rfc3339(at));
    }
    if value["activity"]["state"] == "unknown" && value["activity"]["inactive_days"].is_null() {
        value["activity"]["inactive_days"] = json!((now - at).max(0) / 86_400);
    }
}

fn store_glance(glances: &Mutex<HashMap<PathBuf, Glance>>, path: &Path, glance: Glance) {
    let mut glances = lock(glances);
    // Keep stale looks: they are what a screen shows while the new one is made. Forget
    // only those of worktrees long gone (a day).
    glances.retain(|_, g| g.at.elapsed() < Duration::from_secs(24 * 60 * 60));
    glances.insert(path.to_path_buf(), glance);
}

/// How thorough a look is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Depth {
    /// The background look behind the lists: ignored files are checked only when they
    /// could decide readiness ([`Remover::deferring_ignored_check`], issue #929).
    Glance,
    /// Everything a removal preview checks (`worktrees.inspect`).
    Full,
}

/// One look at a worktree through the removal engine. Runs Git and the idle check, so the
/// look is counted as running inside the worktree (`_running`, issue #541).
fn take_look(
    env: &RemovalEnv,
    _running: &OwnLook,
    repo: &RepoRecord,
    w: &WorktreeRecord,
    settings: &Settings,
    now: i64,
    depth: Depth,
) -> Option<Glance> {
    let clock = SystemClock;
    let remover = remover_with(env, &clock, settings.clone());
    let remover = match depth {
        Depth::Glance => remover.deferring_ignored_check(),
        Depth::Full => remover,
    };
    let request = Request {
        repo_dir: &repo.primary_path,
        worktree: &w.path,
        last_activity: w.last_activity,
    };
    let p = remover.preview(&request).ok()?;
    Some(Glance {
        at: Instant::now(),
        taken: now,
        basis: Basis::of(w, settings),
        classification: p.classification,
        merge: p.merge,
        observed: p.observed_activity,
    })
}

fn remover_with<'a>(env: &RemovalEnv, clock: &'a SystemClock, settings: Settings) -> Remover<'a> {
    let remover = match &env.git_home {
        Some(home) => Remover::scrubbed(home.clone(), clock),
        None => Remover::inherit(clock),
    }
    .with_settings(settings);
    match env.idle.clone() {
        Some(f) => remover.with_idle_probe(move |p, d, pol| f(p, d, pol)),
        None => remover,
    }
}

fn kind_of(w: &WorktreeRecord) -> &'static str {
    if w.admin_id.is_empty() {
        "main"
    } else {
        "linked"
    }
}

/// What a client sees of a look, to tell a look that changed something from one that did
/// not (the time of the look is left out).
fn shown(kind: &str, g: Option<&Glance>) -> Value {
    let mut v = json!({ "kind": kind, "merge": { "target": null } });
    match g {
        Some(g) => apply_classification(&mut v, &g.classification, g.merge.as_ref(), 0),
        None => apply_unchecked(&mut v),
    }
    v
}

/// The background thread that makes the looks `look` queued, one at a time. It holds no
/// registry lock and ends when the queue is empty.
pub(super) struct LookWorker {
    /// The repository whose queue this worker serves.
    repo: String,
    env: RemovalEnv,
    glances: Arc<Mutex<HashMap<PathBuf, Glance>>>,
    failed: Arc<Mutex<HashMap<PathBuf, Instant>>>,
    served: Arc<Mutex<HashMap<PathBuf, Value>>>,
    looks: Arc<Mutex<Looks>>,
    own: Arc<OwnLooks>,
    lane: Arc<Lane>,
    settled: Arc<(Mutex<u64>, Condvar)>,
    hub: Arc<Mutex<Hub>>,
}

/// The shared look queues and stores, without the server: what the live loop needs to
/// queue looks after a pass ([`Looker::refresh_shown`]).
#[derive(Clone)]
pub(super) struct Looker {
    env: RemovalEnv,
    glances: Arc<Mutex<HashMap<PathBuf, Glance>>>,
    failed: Arc<Mutex<HashMap<PathBuf, Instant>>>,
    served: Arc<Mutex<HashMap<PathBuf, Value>>>,
    looks: Arc<Mutex<Looks>>,
    own: Arc<OwnLooks>,
    lane: Arc<Lane>,
    settled: Arc<(Mutex<u64>, Condvar)>,
    hub: Arc<Mutex<Hub>>,
    stale_after: Duration,
    retry_failed: Duration,
}

impl Looker {
    fn worker(&self, repo: &RepoId) -> LookWorker {
        LookWorker {
            repo: repo.as_str().to_owned(),
            env: self.env.clone(),
            glances: Arc::clone(&self.glances),
            failed: Arc::clone(&self.failed),
            served: Arc::clone(&self.served),
            looks: Arc::clone(&self.looks),
            own: Arc::clone(&self.own),
            lane: Arc::clone(&self.lane),
            settled: Arc::clone(&self.settled),
            hub: Arc::clone(&self.hub),
        }
    }

    /// Enqueue a repository's rows together so the worker sees the whole batch.
    /// Skip any path that is already waiting or running.
    ///
    /// `request`: the deadline of the client call that asks, if one does. A row it asks
    /// for that was never looked at (with its recorded activity) is waited for, and one
    /// whose look is stale is waited for until the deadline: those go first and are not
    /// paced. Every other look is a background one ([`super::look_pace`]).
    pub(super) fn queue(
        &self,
        repo: &RepoRecord,
        rows: &[WorktreeRecord],
        settings: &Settings,
        order: u64,
        request: Option<Instant>,
    ) {
        let waits: Vec<Option<Option<Instant>>> = {
            let glances = lock(&self.glances);
            let failed = lock(&self.failed);
            rows.iter()
                .map(|w| {
                    let deadline = request?;
                    if failed.contains_key(&w.path) {
                        return None;
                    }
                    match glances
                        .get(&w.path)
                        .filter(|g| g.basis == Basis::of(w, settings))
                    {
                        None => Some(None),
                        Some(g) => (g.at.elapsed() >= self.stale_after).then_some(Some(deadline)),
                    }
                })
                .collect()
        };
        let now = Instant::now();
        let mut looks = lock(&self.looks);
        let q = looks.repos.entry(repo.id.as_str().to_owned()).or_default();
        for (w, wait) in rows.iter().zip(waits) {
            q.add(LookJob {
                repo: repo.clone(),
                w: w.clone(),
                settings: settings.clone(),
                order,
            });
            // A late batch can leave a path with nothing queued to wait for.
            if let Some(until) = wait.filter(|_| q.queued.contains(&w.path)) {
                q.wanted
                    .entry(w.path.clone())
                    // The longest wait anybody has asked for; `None` is without limit.
                    .and_modify(|held| *held = held.zip(until).map(|(a, b)| a.max(b)))
                    .or_insert(until);
                if awaited(&q.wanted, &w.path, now) {
                    q.urgent.store(true, Ordering::Relaxed);
                }
            }
        }
        if q.running || q.pending.is_empty() {
            return;
        }
        q.running = true;
        let worker = self.worker(&repo.id);
        let spawned = std::thread::Builder::new()
            .name("tadpole-look".into())
            .spawn(move || worker.run());
        if spawned.is_err() {
            q.running = false;
            q.pending.clear();
            q.queued.clear();
            q.wanted.clear();
            q.taking = None;
        }
    }

    /// After a reconcile pass, while a client listens for repository or worktree events,
    /// look again at the worktrees a client was shown whose recorded activity moved since
    /// their look (the shim's spool moves it; a pass does not announce it), or whose last
    /// look failed longer ago than the failed-look retry time (a failure drops the look,
    /// so nothing else would ever try again).
    ///
    /// Age alone queues nothing, and no space scan is started here: a quiet worktree is
    /// walked only when somebody asks (a list call looks again at what is older than
    /// [`GLANCE_TTL`]). Nobody listening: nothing is done. Reads and stamps with the
    /// registry held and queues with it free, as [`Server::queue_looks`] does.
    pub(super) fn refresh_shown(&self, registry: &Mutex<Registry>) {
        let listening = {
            let hub = lock(&self.hub);
            hub.listens(Topic::Repos) || hub.listens(Topic::Worktrees)
        };
        if !listening {
            return;
        }
        type Seen = HashMap<PathBuf, Option<i64>>;
        let (retry, seen): (HashSet<PathBuf>, Seen) = {
            let served = lock(&self.served);
            let glances = lock(&self.glances);
            let failed = lock(&self.failed);
            let retry = served
                .keys()
                .filter(|p| {
                    !glances.contains_key(*p)
                        && failed
                            .get(*p)
                            .is_some_and(|at| at.elapsed() >= self.retry_failed)
                })
                .cloned()
                .collect();
            let seen = served
                .keys()
                .filter_map(|p| glances.get(p).map(|g| (p.clone(), g.basis.last_activity)))
                .collect();
            (retry, seen)
        };
        if retry.is_empty() && seen.is_empty() {
            return;
        }
        let mut batches = Vec::new();
        {
            let reg = lock(registry);
            let Ok(repos) = reg.repos() else { return };
            for r in repos
                .into_iter()
                .filter(|r| Server::untouchable(r).is_none())
            {
                let Ok(rows) = reg.worktrees(&r.id) else {
                    continue;
                };
                let due: Vec<WorktreeRecord> = rows
                    .into_iter()
                    .filter(|w| {
                        retry.contains(&w.path)
                            || seen.get(&w.path).is_some_and(|a| *a != w.last_activity)
                    })
                    .collect();
                if !due.is_empty() {
                    if let Ok(settings) = Server::removal_settings(&reg, &r) {
                        let order = crate::space_report::read_order();
                        batches.push((r, due, settings, order));
                    }
                }
            }
        }
        for (repo, due, settings, order) in batches {
            self.queue(&repo, &due, &settings, order, None);
        }
    }
}

impl LookWorker {
    fn run(self) {
        let _alive = Alive(Arc::clone(&self.looks), self.repo.clone());
        // The process table is shared by the looks of this run, for a bounded time.
        let processes = Arc::new(IdleBatch::default());
        loop {
            // Looks somebody waits for go first. Paths stay in queued until finish.
            let (job, urgent, background) = {
                let mut looks = lock(&self.looks);
                let q = looks.repos.entry(self.repo.clone()).or_default();
                let now = Instant::now();
                let wanted = &q.wanted;
                let Some(job) = q.pending.take(|p| awaited(wanted, p, now)) else {
                    q.running = false;
                    return;
                };
                let background = !awaited(&q.wanted, &job.w.path, now);
                q.taking = Some((job.w.path.clone(), job.order));
                q.urgent
                    .store(q.any_pending_awaited(now), Ordering::Relaxed);
                (job, Arc::clone(&q.urgent), background)
            };
            let _turn = if background {
                let waited_for = || urgent.load(Ordering::Relaxed);
                match self.lane.enter(waited_for, LANE_WAIT) {
                    Entry::Turn(turn) => Some(turn),
                    Entry::Stuck => None,
                    Entry::Wanted => {
                        let mut looks = lock(&self.looks);
                        let q = looks.repos.entry(self.repo.clone()).or_default();
                        q.taking = None;
                        // A newer question may have followed while this one waited, or
                        // the repository's work was dropped.
                        if q.pending.contains(&job.w.path) || job.order < q.dropped_before {
                            drop(looks);
                            self.settle(&job.w.path);
                        } else {
                            q.pending.push_front(job.w.path.clone(), job);
                        }
                        continue;
                    }
                }
            } else {
                None
            };
            // Counted as running inside the worktree until the read is over (issue #541).
            // This waits while a removal or its dry run holds the worktree.
            let running = self.own.look(&job.w.path);
            // Asked after that wait: a newer question, a pause or a removal may have
            // arrived during it, and then nothing is read (#1017).
            if self.superseded(&job) {
                self.settle(&job.w.path);
                continue;
            }
            let mut env = self.env.clone();
            env.idle.get_or_insert_with(|| {
                let pause: Box<dyn Fn() + Send + Sync> = if background {
                    let (own, path) = (Arc::clone(&self.own), job.w.path.clone());
                    Box::new(pacer(move || {
                        urgent.load(Ordering::Relaxed) || own.wanted(&path)
                    }))
                } else {
                    Box::new(|| {})
                };
                let look = IdleLook::new(Arc::clone(&processes), pause);
                Arc::new(move |path, settle, policy| look.check(path, settle, policy))
            });
            let after = take_look(
                &env,
                &running,
                &job.repo,
                &job.w,
                &job.settings,
                now_secs(),
                Depth::Glance,
            );
            drop(running);
            self.finish(&job, after);
        }
    }

    /// Record the outcome of one look. A look that could not be taken (Git failing for the
    /// repository, say) does not leave the last good look in place: it is dropped, so lists
    /// show the worktree as not looked at, as an expired look that failed always did, and
    /// that change is announced like any other. The answer to a question since replaced
    /// by a newer one is neither kept nor announced.
    pub(super) fn finish(&self, job: &LookJob, after: Option<Glance>) {
        let changed = {
            let mut served = lock(&self.served);
            if self.superseded(job) {
                drop(served);
                self.settle(&job.w.path);
                return;
            }
            let now = shown(kind_of(&job.w), after.as_ref());
            let changed = served.get(&job.w.path).is_some_and(|was| *was != now);
            if changed {
                // What is announced is what the client will see when it reads again, so
                // the next look compares with that. Otherwise a failure followed by a
                // recovery to the first answer would announce the failure only (#929).
                served.insert(job.w.path.clone(), now);
            }
            match after {
                Some(g) => {
                    lock(&self.failed).remove(&job.w.path);
                    store_glance(&self.glances, &job.w.path, g);
                }
                None => {
                    lock(&self.glances).remove(&job.w.path);
                    lock(&self.failed).insert(job.w.path.clone(), Instant::now());
                }
            }
            changed
        };
        self.settle(&job.w.path);
        if changed {
            announce(&mut lock(&self.hub), &job.repo.id, &job.w.id);
        }
    }

    /// Whether a newer question about the job's path is queued behind it, or has been
    /// answered without it, or the repository's work was dropped since the job was read.
    fn superseded(&self, job: &LookJob) -> bool {
        lock(&self.looks).repos.get(&self.repo).is_some_and(|q| {
            job.order < q.dropped_before
                || q.pending.contains(&job.w.path)
                || q.replaced(&job.w.path, job.order)
        })
    }

    /// The worker is done with the look it took. A path with a newer question queued stays
    /// queued and waited for. Wakes the callers that wait.
    fn settle(&self, path: &Path) {
        if let Some(q) = lock(&self.looks).repos.get_mut(&self.repo) {
            q.taking = None;
            if !q.pending.contains(path) {
                q.queued.remove(path);
                q.wanted.remove(path);
            }
        }
        let (counter, wake) = &*self.settled;
        *lock(counter) += 1;
        wake.notify_all();
    }
}

/// Tell listeners that what a list says about a worktree changed.
fn announce(hub: &mut Hub, repo: &RepoId, worktree: &WorktreeId) {
    hub.publish(
        Topic::Worktrees,
        "events.worktreeChanged",
        &json!({
            "change": "updated",
            "repo_id": repo.as_str(),
            "worktree_id": worktree.as_str(),
            "fields": ["local_changes", "merge", "cleanup"],
        }),
    );
    // The repository row's review counts come from the same looks.
    hub.publish(
        Topic::Repos,
        "events.repoChanged",
        &json!({ "change": "updated", "repo_id": repo.as_str() }),
    );
}

/// If the worker thread dies by a panic, forget what it had queued so the next look starts
/// a new worker instead of waiting for a dead one.
struct Alive(Arc<Mutex<Looks>>, String);

impl Drop for Alive {
    fn drop(&mut self) {
        if std::thread::panicking() {
            if let Some(q) = lock(&self.0).repos.get_mut(&self.1) {
                q.running = false;
                q.pending.clear();
                q.queued.clear();
                q.wanted.clear();
                q.taking = None;
            }
        }
    }
}

/// Fill a row's state fields from its look.
pub(super) fn apply_look(value: &mut Value, look: Option<Glance>) {
    match look {
        Some(g) => {
            apply_classification(value, &g.classification, g.merge.as_ref(), g.taken);
            apply_observed(value, g.observed, g.taken);
        }
        None => apply_unchecked(value),
    }
}

/// What one call has asked about rows of one repository: [`Server::ask`] queues,
/// [`Server::answer`] waits and reads.
pub(super) struct Asking<'a> {
    repo: &'a RepoRecord,
    /// A paused or absent repository: nothing is read or queued.
    untouched: bool,
    rows: Vec<&'a WorktreeRecord>,
    /// The rows waited for: their place in `rows`, and when the look there was to show
    /// then was made.
    waiting: Vec<(usize, Option<Instant>)>,
    wait_until: Instant,
}

/// The rows of one repository that its counts are made of.
pub(super) struct Counted {
    repo: RepoRecord,
    rows: Vec<WorktreeRecord>,
    cutoff: Option<i64>,
}

/// What the list says about a worktree nobody could look at: the service does not touch a
/// paused repository or one on an absent volume, and Git may not list the path. Never
/// `current`, which would read as healthy; the main checkout is protected whatever Git says.
fn apply_unchecked(value: &mut Value) {
    let main = value["kind"] == "main";
    value["cleanup"] = if main {
        json!({ "group": "current", "reasons": ["protected"] })
    } else {
        json!({ "group": "needs_review", "reasons": ["unavailable"] })
    };
}

/// The wire reason of a removal that reached Git and did not finish (issue #528). `git_refused`
/// only when Git still lists the worktree and did not begin deleting it; anything else
/// (stopped part-way, an outcome that could not be read) is `error`.
fn failed_reason(still_registered: Option<bool>, partly_removed: bool) -> &'static str {
    if !partly_removed && still_registered == Some(true) {
        "git_refused"
    } else {
        "error"
    }
}

/// The same result with a measured figure: the drop in disk use seen as a rise in the
/// volume's free bytes across the removal. `None` stays `null` (not measured).
fn with_measured(mut result: Value, measured: Option<u64>) -> Value {
    result["measured_reclaimed_bytes"] = json!(measured);
    result
}

/// Free bytes on the volume of `repo` now, for a before-and-after reading.
fn free_now(repo: &RepoRecord) -> Option<u64> {
    super::repos::free_bytes_of(&repo.primary_path)
}

/// The rise in free bytes between two readings (never negative), when both exist.
fn rise(before: Option<u64>, after: Option<u64>) -> Option<u64> {
    Some(after?.saturating_sub(before?))
}

fn result_value(
    id: &str,
    path: &Path,
    status: &str,
    reason: Option<&str>,
    estimated: u64,
) -> Value {
    json!({
        "worktree_id": id,
        "path": path.to_string_lossy(),
        "status": status,
        "reason": reason,
        "estimated_bytes": estimated,
        "measured_reclaimed_bytes": null,
        "pending_free_bytes": 0,
    })
}

/// How a normal-removal refusal reads on the wire: an error or a `skipped`/`failed`
/// result with its reason.
fn refusal(id: &str, refused: &remove::Refused) -> Result<(&'static str, &'static str), RpcError> {
    match refused {
        remove::Refused::NotReady(c) if c.protection.is_some() => Err(protected(
            id,
            "The main checkout and locked worktrees cannot be removed.",
        )),
        remove::Refused::NotReady(c) => Ok(("skipped", removal_reason(c))),
        remove::Refused::NotRegistered => Ok(("skipped", "unavailable")),
        remove::Refused::ListFailed(_) => Ok(("failed", "error")),
    }
}

/// A force refusal is always a result, never an error: `worktrees.forceRemove` declares
/// only `confirmation_mismatch`, and `RemovalReason` has the words for the rest.
fn force_refusal(refused: &force::Refused) -> (&'static str, &'static str) {
    match refused {
        force::Refused::Blocked(reasons) => {
            if reasons
                .iter()
                .any(|r| matches!(r, Reason::MainCheckout | Reason::Locked))
            {
                ("skipped", "protected")
            } else if reasons.iter().any(|r| matches!(r, Reason::InUse(_))) {
                ("skipped", "busy")
            } else {
                ("skipped", "unavailable")
            }
        }
        force::Refused::NotRegistered => ("skipped", "unavailable"),
        // Normal removal would work now: the worktree is no longer what was reviewed.
        force::Refused::NotNeeded => ("skipped", "changed"),
        force::Refused::ListFailed(_) | force::Refused::StateUnreadable(_) => ("failed", "error"),
    }
}

// ---------------------------------------------------------------------------
// Preview
// ---------------------------------------------------------------------------

/// Counts for `local_data`. All four are `null` when Git could not say.
fn local_data(git: &Git, path: &Path) -> Value {
    let status = git.status(
        path,
        StatusOptions {
            untracked: UntrackedMode::Normal,
            ignored: true,
        },
    );
    let Ok(status) = status else {
        return json!({"staged_files": null, "unstaged_files": null,
                      "untracked_files": null, "ignored_files": null});
    };
    let (mut staged, mut unstaged, mut untracked, mut ignored) = (0u64, 0u64, 0u64, 0u64);
    for e in &status.entries {
        match e {
            StatusEntry::Changed {
                index, worktree, ..
            }
            | StatusEntry::Renamed {
                index, worktree, ..
            }
            | StatusEntry::Unmerged {
                index, worktree, ..
            } => {
                staged += u64::from(*index != StatusCode::Unmodified);
                unstaged += u64::from(*worktree != StatusCode::Unmodified);
            }
            StatusEntry::Untracked { .. } => untracked += 1,
            StatusEntry::Ignored { .. } => ignored += 1,
        }
    }
    json!({"staged_files": staged, "unstaged_files": unstaged,
           "untracked_files": untracked, "ignored_files": ignored})
}

impl Server {
    fn git_for_removal(&self) -> Git {
        match &self.removal.env.git_home {
            Some(home) => Git::new().scrubbed(home.clone()),
            None => Git::new(),
        }
    }

    fn remover<'a>(&self, clock: &'a SystemClock, settings: Settings) -> Remover<'a> {
        remover_with(&self.removal.env, clock, settings)
    }

    fn force_remover<'a>(&self, clock: &'a SystemClock, settings: Settings) -> ForceRemover<'a> {
        let remover = match &self.removal.env.git_home {
            Some(home) => ForceRemover::scrubbed(home.clone(), clock),
            None => ForceRemover::inherit(clock),
        }
        .with_settings(settings);
        match self.removal.env.idle.clone() {
            Some(f) => remover.with_idle_probe(move |p, d, pol| f(p, d, pol)),
            None => remover,
        }
    }

    /// Looks at one worktree through the removal engine (the same preview as
    /// `cleanup.candidates`) and fills its state fields. Runs Git and the idle check, so the
    /// registry must not be locked by the caller.
    ///
    /// With [`Look::Cached`] (the list) the last look is shown at once, however old, and
    /// an old one is refreshed on the background worker; `checked_at` stays the time of
    /// the look shown. [`Look::Fresh`] (`worktrees.inspect`) makes a new look and waits.
    pub(super) fn classify_into(
        &self,
        repo: &RepoRecord,
        w: &WorktreeRecord,
        settings: &Settings,
        value: &mut Value,
        now: i64,
        how: Look,
    ) {
        apply_look(value, self.look(repo, w, settings, now, how));
    }

    /// The deadline for the first looks of one call.
    pub(super) fn first_look_deadline(&self) -> Look {
        Look::Cached {
            wait_until: Instant::now() + self.removal.wait,
        }
    }

    /// The one look at a worktree that the list, the repository counts and the cleanup
    /// screen take, so they cannot disagree. A call over many rows takes it a repository at
    /// a time ([`Server::ask`], [`Server::answer`]); this is the same for one row.
    /// `None`: nobody could look (paused or absent repository, the engine could not, or
    /// the first look is not done yet).
    /// Runs Git and the idle check: the registry must not be locked by the caller.
    fn look(
        &self,
        repo: &RepoRecord,
        w: &WorktreeRecord,
        settings: &Settings,
        now: i64,
        how: Look,
    ) -> Option<Glance> {
        if matches!(how, Look::Fresh) {
            if Self::untouchable(repo).is_some() {
                return None;
            }
            let _preview = self.removal.own.preview();
            let running = self.removal.own.look(&w.path);
            let glance = take_look(
                &self.removal.env,
                &running,
                repo,
                w,
                settings,
                now,
                Depth::Full,
            );
            drop(running);
            let glance = glance?;
            lock(&self.removal.failed).remove(&w.path);
            // Not kept over a newer check if the policy moved while this one was made.
            let reg = self.registry();
            let mut changed = false;
            if Self::removal_settings(&reg, repo)
                .is_ok_and(|s| Policy::of(&s) == glance.basis.policy)
            {
                // It stands as of now: a batch read before this, and still on its way
                // or waiting, must not replace it (#998). `served` is held so a worker
                // cannot check and store around these two.
                let mut served = lock(&self.removal.served);
                if reg
                    .worktree(&w.id)
                    .is_ok_and(|r| r.is_some_and(|r| r.last_activity == w.last_activity))
                {
                    lock(&self.removal.looks)
                        .repos
                        .entry(repo.id.as_str().to_owned())
                        .or_default()
                        .note(&w.path, &glance.basis, crate::space_report::read_order());
                    // A look this one replaces ends without a word, so a row shown
                    // otherwise is announced from here.
                    let now = shown(kind_of(w), Some(&glance));
                    changed = served.get(&w.path).is_some_and(|was| *was != now);
                    if changed {
                        served.insert(w.path.clone(), now);
                    }
                }
                store_glance(&self.removal.glances, &w.path, glance.clone());
            }
            drop(reg);
            if changed {
                announce(&mut lock(&self.hub), &repo.id, &w.id);
            }
            return Some(glance);
        }
        self.answer(self.ask(repo, vec![w], how)).pop().flatten()
    }

    /// The first half of one call's look at rows of one repository. Rows whose look is
    /// missing or older than the cache time are queued in one batch, those the call waits
    /// for first and linked worktrees before the main checkout. A call over several
    /// repositories asks about every one before it waits, so its one budget is waited once.
    pub(super) fn ask<'a>(
        &self,
        repo: &'a RepoRecord,
        rows: Vec<&'a WorktreeRecord>,
        how: Look,
    ) -> Asking<'a> {
        // A fresh look is made by its own caller: the worker has nothing to do for it.
        let wait_until = match how {
            Look::Cached { wait_until } => Some(wait_until),
            Look::Fresh => None,
        };
        let mut asking = Asking {
            repo,
            untouched: wait_until.is_none() || Self::untouchable(repo).is_some(),
            rows,
            waiting: Vec::new(),
            wait_until: wait_until.unwrap_or_else(Instant::now),
        };
        if asking.untouched {
            return asking;
        }
        let kept = self.kept(repo, &asking.rows);
        let (mut first, mut behind) = (Vec::new(), Vec::new());
        {
            let failed = lock(&self.removal.failed);
            for (at, (w, g)) in asking.rows.iter().zip(&kept).enumerate() {
                match g {
                    Some(g) if g.at.elapsed() < self.removal.ttl => {}
                    // A young enough look is shown while the new one is made.
                    Some(g) if g.at.elapsed() < self.removal.stale_after => behind.push(*w),
                    // A look that failed lately is not waited for and not repeated yet: the
                    // row says "not looked at", and the retry after the cache time runs in
                    // the background.
                    None if failed.contains_key(&w.path) => {
                        if failed[&w.path].elapsed() >= self.removal.retry_failed {
                            behind.push(*w);
                        }
                    }
                    // Otherwise the worker has until the deadline: then the old look, or
                    // "not looked at", is shown.
                    g => {
                        asking.waiting.push((at, g.as_ref().map(|g| g.at)));
                        first.push(*w);
                    }
                }
            }
        }
        first.sort_by_key(|w| w.admin_id.is_empty());
        first.append(&mut behind);
        if !first.is_empty() {
            self.queue_looks(repo, &first, Some(asking.wait_until));
        }
        asking
    }

    /// The second half: waits, within the call's one budget, for what it asked about, then
    /// reads what is shown, in the order of the rows.
    pub(super) fn answer(&self, asking: Asking<'_>) -> Vec<Option<Glance>> {
        let Asking {
            repo,
            untouched,
            rows,
            waiting,
            wait_until,
        } = asking;
        if untouched {
            return rows.iter().map(|_| None).collect();
        }
        self.wait_for(repo, &rows, waiting, wait_until);
        let (looks, overtaken) = self.show_rows(repo, &rows);
        // A check that ran under an old policy may have ended before its row was ever
        // shown, so nothing announced it. Ask again: its end is announced now that the
        // row is in `served`.
        if !overtaken.is_empty() {
            self.queue_looks(repo, &overtaken, Some(wait_until));
        }
        looks
    }

    /// Each row's kept look, if it was judged under what applies now. Only such a look can
    /// be shown, however young: a changed activity, idle period or merge target changes the
    /// classification, and an out-of-date "ready to remove" must never be shown. Age alone
    /// only asks for a new one. The policy is read from the registry each time, not from
    /// what the call read when it started.
    fn kept(&self, repo: &RepoRecord, rows: &[&WorktreeRecord]) -> Vec<Option<Glance>> {
        let mut out = Vec::with_capacity(rows.len());
        for some in rows.chunks(self.removal.rows_per_hold) {
            let reg = self.registry();
            let policy = Self::removal_settings(&reg, repo)
                .ok()
                .map(|s| Policy::of(&s));
            let glances = lock(&self.removal.glances);
            out.extend(some.iter().map(|w| {
                let policy = policy.as_ref()?;
                glances
                    .get(&w.path)
                    .filter(|g| g.basis.is(w, policy))
                    .cloned()
            }));
        }
        out
    }

    /// Waits until each of `waiting` has an answer or the deadline passes. A check that
    /// ended under a policy that has since changed is asked for once more. Rows are waited
    /// for one after another, so a wake costs one row however many are still open.
    fn wait_for(
        &self,
        repo: &RepoRecord,
        rows: &[&WorktreeRecord],
        waiting: Vec<(usize, Option<Instant>)>,
        wait_until: Instant,
    ) {
        #[cfg(test)]
        {
            let stale = waiting.iter().filter(|(_, old)| old.is_some()).count();
            self.removal.stale_waits.fetch_add(stale, Ordering::SeqCst);
            self.removal
                .waits_begun
                .fetch_add(waiting.len(), Ordering::SeqCst);
        }
        let policy = || {
            Self::removal_settings(&self.registry(), repo)
                .ok()
                .map(|s| Policy::of(&s))
        };
        let (counter, wake) = &*self.removal.settled;
        for (at, old) in waiting {
            let w = rows[at];
            let mut asked_again = false;
            loop {
                // Read before the checks: a look that ends while they run is not slept
                // through.
                let seen = *lock(counter);
                if Instant::now() >= wait_until {
                    return;
                }
                let queued = || {
                    lock(&self.removal.looks)
                        .repos
                        .get(repo.id.as_str())
                        .is_some_and(|q| q.queued.contains(&w.path))
                };
                let was_queued = queued();
                let held = lock(&self.removal.glances)
                    .get(&w.path)
                    .map(|g| (g.at, g.basis.clone()));
                // A newer look than the one there was to show, judged under what applies.
                if held.as_ref().is_some_and(|(made, basis)| {
                    Some(*made) != old && policy().is_some_and(|p| basis.is(w, &p))
                }) {
                    break;
                }
                if !was_queued {
                    let overtaken = !asked_again
                        && held
                            .is_some_and(|(_, basis)| policy().is_some_and(|p| basis.policy != p));
                    if !overtaken {
                        break;
                    }
                    asked_again = true;
                    self.queue_looks(repo, &[w], Some(wait_until));
                    continue;
                }
                let now_seen = lock(counter);
                // Measured here: the checks above can wait for the registry.
                let left = wait_until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return;
                }
                // Asked again with the counter held: a pause empties the queue without
                // finishing a look, and takes the counter before it wakes the waiters.
                if *now_seen == seen && queued() {
                    drop(
                        wake.wait_timeout(now_seen, left)
                            .unwrap_or_else(std::sync::PoisonError::into_inner),
                    );
                }
            }
        }
    }

    /// Reads the looks shown and records them as one step against the worker's
    /// store-and-compare (it holds `served` for both), so a look finished just as a call
    /// gives up waiting is either seen by the call or announced to it. The registry is held
    /// too: a settings write either comes first and applies here, or finds the row in
    /// `served` and announces it. A few rows a hold.
    ///
    /// Also returns the rows whose kept look was judged under a policy since changed.
    fn show_rows<'a>(
        &self,
        repo: &RepoRecord,
        rows: &[&'a WorktreeRecord],
    ) -> (Vec<Option<Glance>>, Vec<&'a WorktreeRecord>) {
        let mut out = Vec::with_capacity(rows.len());
        let mut overtaken = Vec::new();
        for some in rows.chunks(self.removal.rows_per_hold) {
            let reg = self.registry();
            let policy = Self::removal_settings(&reg, repo)
                .ok()
                .map(|s| Policy::of(&s));
            let mut served = lock(&self.removal.served);
            let glances = lock(&self.removal.glances);
            for w in some {
                let held = glances.get(&w.path);
                let look = held
                    .filter(|g| policy.as_ref().is_some_and(|p| g.basis.is(w, p)))
                    .cloned();
                served.insert(w.path.clone(), shown(kind_of(w), look.as_ref()));
                if look.is_none()
                    && held.is_some_and(|g| policy.as_ref().is_some_and(|p| g.basis.policy != *p))
                {
                    overtaken.push(*w);
                }
                out.push(look);
            }
        }
        (out, overtaken)
    }

    /// What [`Server::review_counts`] counts in a repository, read in one hold.
    pub(super) fn counted(&self, id: &RepoId) -> Result<Option<Counted>, RpcError> {
        let reg = self.registry();
        let Some(repo) = reg.repo(id)? else {
            return Ok(None);
        };
        // A registry that cannot say what applies fails the call, as for the rows.
        Self::removal_settings(&reg, &repo)?;
        let mut rows = reg.worktrees(id)?;
        rows.retain(|w| !w.admin_id.is_empty());
        let cutoff = crate::install_epoch::cutoff_for(&reg, id)?;
        Ok(Some(Counted { repo, rows, cutoff }))
    }

    /// The policy of every repository the service looks at.
    pub(super) fn policies(reg: &Registry) -> Vec<(RepoId, Policy)> {
        let Ok(repos) = reg.repos() else {
            return Vec::new();
        };
        repos
            .iter()
            .filter(|r| Self::untouchable(r).is_none())
            .filter_map(|r| {
                let settings = Self::removal_settings(reg, r).ok()?;
                Some((r.id.clone(), Policy::of(&settings)))
            })
            .collect()
    }

    /// After a settings write: says which shown worktrees are now judged differently from
    /// `before`, so a screen reads again (the Cleanup screen reads on this event only).
    /// Nothing is looked at here; the next request does that (issue #969).
    pub(super) fn announce_rejudged(&self, before: &[(RepoId, Policy)]) {
        let rows: Vec<(RepoId, WorktreeRecord)> = {
            let reg = self.registry();
            Self::policies(&reg)
                .into_iter()
                .filter(|(repo, now)| before.iter().any(|(r, was)| r == repo && was != now))
                .filter_map(|(repo, _)| {
                    let rows = reg.worktrees(&repo).ok()?;
                    Some(rows.into_iter().map(move |w| (repo.clone(), w)))
                })
                .flatten()
                .collect()
        };
        let shown: Vec<(RepoId, WorktreeRecord)> = {
            let served = lock(&self.removal.served);
            rows.into_iter()
                .filter(|(_, w)| served.contains_key(&w.path))
                .collect()
        };
        let mut hub = lock(&self.hub);
        for (repo, w) in &shown {
            announce(&mut hub, repo, &w.id);
        }
    }

    /// Drops the queued looks of a repository that was paused or removed (#1017). Call it
    /// in the registry hold that wrote the change, so that every batch read before the
    /// change carries an older stamp.
    pub(super) fn drop_looks(&self, repo: &RepoId) {
        lock(&self.removal.looks)
            .repos
            .entry(repo.as_str().to_owned())
            .or_default()
            .drop_queued(crate::space_report::read_order());
        // Callers waiting for one of them stop now.
        let (counter, wake) = &*self.removal.settled;
        drop(lock(counter));
        wake.notify_all();
    }

    /// Stops the service's own looks of `paths` and waits for the running ones to end, so
    /// a removal's idle check never sees the service's own Git (issue #541). Hold the guard
    /// until the removal is done.
    fn hold_looks(&self, paths: &[PathBuf], deadline: Instant) -> OwnHold {
        self.removal
            .own
            .hold(paths, deadline.saturating_duration_since(Instant::now()))
    }

    /// When a removal call must stop waiting for the service's own looks: one deadline for
    /// the whole call, however many repositories it covers, so the call as a whole waits at
    /// most [`OWN_LOOK_WAIT`].
    fn own_look_deadline(&self) -> Instant {
        Instant::now() + self.removal.own_wait
    }

    /// How many of the service's own looks are running now. For tests.
    #[cfg(test)]
    pub(super) fn own_looks_running(&self) -> usize {
        self.removal.own.running()
    }

    /// How many removals are waiting for the service's own looks to end. For tests.
    #[cfg(test)]
    pub(super) fn removals_waiting(&self) -> usize {
        self.removal.own.waiting()
    }

    /// Looks waiting for a removal to let go of their worktree. For tests.
    #[cfg(test)]
    pub(super) fn looks_held_off(&self) -> usize {
        lock(&self.removal.own.state).looks_waiting
    }

    /// Looks queued and not yet taken by a worker (tests).
    #[cfg(test)]
    pub(super) fn looks_pending(&self) -> usize {
        lock(&self.removal.looks)
            .repos
            .values()
            .map(|q| q.pending.len())
            .sum()
    }

    /// Looks a request is waiting for now (tests).
    #[cfg(test)]
    pub(super) fn looks_awaited(&self) -> usize {
        lock(&self.removal.looks)
            .repos
            .values()
            .map(|q| q.wanted.len())
            .sum()
    }

    /// Times a caller has locked the registry (tests).
    #[cfg(test)]
    pub(super) fn registry_holds(&self) -> usize {
        self.removal.holds.load(Ordering::SeqCst)
    }

    /// Worktree rows read from the registry to queue looks (tests).
    #[cfg(test)]
    pub(super) fn rows_read_to_queue(&self) -> usize {
        self.removal.rows_read.load(Ordering::SeqCst)
    }

    /// Requests that reached the wait for a look (tests).
    #[cfg(test)]
    pub(super) fn waits_begun(&self) -> usize {
        self.removal.waits_begun.load(Ordering::SeqCst)
    }

    /// Rows waited for although an older look was there to show (tests).
    #[cfg(test)]
    pub(super) fn stale_waits(&self) -> usize {
        self.removal.stale_waits.load(Ordering::SeqCst)
    }

    /// Makes every kept look `by` older, as if that time had passed (tests).
    #[cfg(test)]
    pub(super) fn age_looks(&self, by: Duration) {
        for g in lock(&self.removal.glances).values_mut() {
            g.at =
                g.at.checked_sub(by)
                    .expect("the clock reaches that far back");
        }
    }

    /// The lane background refreshes take turns in. For tests.
    #[cfg(test)]
    pub(super) fn look_lane(&self) -> Arc<Lane> {
        Arc::clone(&self.removal.lane)
    }

    /// How many background looks have finished, whatever their outcome. For tests.
    #[cfg(test)]
    pub(super) fn looks_finished(&self) -> u64 {
        *lock(&self.removal.settled.0)
    }

    /// Looks ever queued, by any caller (tests).
    #[cfg(test)]
    pub(super) fn looks_queued(&self) -> usize {
        lock(&self.removal.looks)
            .repos
            .values()
            .map(|q| q.queued_total)
            .sum()
    }

    /// Tests: block until at least `at_least` background looks have finished (see
    /// [`Server::looks_finished`]). It waits on the worker's own signal, not a clock; the
    /// guard only turns a lost signal into a failure that says so.
    #[cfg(test)]
    pub(super) fn wait_for_looks_finished(&self, at_least: u64) {
        let (counter, wake) = &*self.removal.settled;
        let mut seen = lock(counter);
        while *seen < at_least {
            let (next, out) = wake
                .wait_timeout(seen, super::waits::HANG_GUARD)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            seen = next;
            assert!(
                !out.timed_out() || *seen >= at_least,
                "only {} looks finished, waiting for {at_least}",
                *seen
            );
        }
    }

    /// A worker for `repo`'s queue (tests call its `finish` directly).
    #[cfg(test)]
    pub(super) fn look_worker(&self, repo: &RepoId) -> LookWorker {
        self.looker().worker(repo)
    }

    /// The turn a space scan takes before it measures: it lets the looks queued or running
    /// finish first ([`wait_for_quiet`]), so the two do not load the machine together and
    /// the scan's open directories do not make a look report a worktree as in use.
    pub(super) fn scan_turn(&self) -> crate::space_report::Turn {
        let looks = Arc::clone(&self.removal.looks);
        // Now, as the scan is queued: not when it reaches the front of the gate.
        let until = Instant::now() + self.removal.scan_limit;
        #[cfg(test)]
        let held = Arc::clone(&self.removal.scan_held);
        Box::new(move |hurried: &dyn Fn() -> bool| {
            let busy = || {
                #[cfg(test)]
                held.fetch_add(1, Ordering::SeqCst);
            };
            wait_for_quiet(&looks, SCAN_QUIET, until, hurried, &busy);
        })
    }

    /// Times a waiting space scan has found looks in its way (tests).
    #[cfg(test)]
    pub(super) fn scan_held(&self) -> usize {
        self.removal.scan_held.load(Ordering::SeqCst)
    }

    /// The look queues and stores, to queue looks from outside a request (the live loop).
    pub(super) fn looker(&self) -> Looker {
        Looker {
            env: self.removal.env.clone(),
            glances: Arc::clone(&self.removal.glances),
            failed: Arc::clone(&self.removal.failed),
            served: Arc::clone(&self.removal.served),
            looks: Arc::clone(&self.removal.looks),
            own: Arc::clone(&self.removal.own),
            lane: Arc::clone(&self.removal.lane),
            settled: Arc::clone(&self.removal.settled),
            hub: Arc::clone(&self.hub),
            stale_after: self.removal.stale_after,
            retry_failed: self.removal.retry_failed,
        }
    }

    /// Queues the looks of `rows` in one batch: the rows still there and the settings are
    /// read in one hold and stamped, then queued with the registry free. The stamp, not the
    /// lock, orders batches (#969, #998).
    fn queue_looks(&self, repo: &RepoRecord, rows: &[&WorktreeRecord], request: Option<Instant>) {
        let (settings, found, order) = {
            let reg = self.registry();
            // Read again in the hold that stamps the batch: the caller's record may be
            // from before a pause or removal, whose dropped work must stay dropped (#1017).
            let managed = reg.repo(&repo.id);
            if !managed.is_ok_and(|r| r.is_some_and(|r| r.management == Management::Enabled)) {
                return;
            }
            let Ok(settings) = Self::removal_settings(&reg, repo) else {
                return;
            };
            // One row is read by itself, more are read with their repository.
            let found = if let [one] = rows {
                reg.worktree(&one.id).map(|w| w.into_iter().collect())
            } else {
                reg.worktrees(&repo.id)
            };
            let Ok(found): Result<Vec<WorktreeRecord>, _> = found else {
                return;
            };
            (settings, found, crate::space_report::read_order())
        };
        #[cfg(test)]
        self.removal
            .rows_read
            .fetch_add(found.len(), Ordering::SeqCst);
        // The rows asked about that are still there, in the order they were asked about.
        let mut there: HashMap<PathBuf, WorktreeRecord> = found
            .into_iter()
            .filter(|w| w.repo == repo.id)
            .map(|w| (w.path.clone(), w))
            .collect();
        let current: Vec<WorktreeRecord> =
            rows.iter().filter_map(|r| there.remove(&r.path)).collect();
        self.looker()
            .queue(repo, &current, &settings, order, request);
    }

    /// Queue the first look of every linked worktree of every repository, in the
    /// background: paced, one at a time, and a screen that asks for one moves it up. Run
    /// once when the daemon starts serving, so the first screen to ask finds the looks done
    /// or under way. A main checkout is never counted and may be large, so it is looked at
    /// only when a list asks for it. Takes the registry only to read, and makes
    /// no look itself.
    pub fn prewarm_looks(&self) {
        let work: Vec<_> = {
            let reg = self.registry();
            let Ok(repos) = reg.repos() else { return };
            repos
                .into_iter()
                .filter(|r| Self::untouchable(r).is_none())
                .filter_map(|r| {
                    let mut rows = reg.worktrees(&r.id).ok()?;
                    rows.retain(|w| !w.admin_id.is_empty());
                    Some((r, rows))
                })
                .collect()
        };
        for (repo, rows) in &work {
            self.queue_looks(repo, &rows.iter().collect::<Vec<_>>(), None);
        }
    }

    /// How many of a repository's worktrees `worktrees.list` shows as `needs_review` and as
    /// `ready_to_remove` (the `repos.list` counts, issue #202). Each worktree gets the
    /// list's own look, through the same short-lived cache, so a repository row and the
    /// list agree, and the ready count is the cleanup screen's. A worktree nobody could look
    /// at counts as the list shows it (`needs_review`): never a measured zero. The main
    /// checkout is protected, so it is never counted and is not looked at here.
    pub(super) fn review_counts(&self, counted: &Counted, asking: Asking<'_>) -> (u64, u64) {
        let (mut review, mut ready) = (0, 0);
        for (w, look) in counted.rows.iter().zip(self.answer(asking)) {
            let group = match look {
                Some(g) => cleanup_group(g.classification.group),
                None => "needs_review",
            };
            match group {
                // A worktree created before Tadpole was installed is still listed with its
                // group and removable by the same rules, but it is not Tadpole's to count
                // as needing attention.
                "needs_review"
                    if !crate::install_epoch::is_legacy_row(
                        &counted.repo.common_dir,
                        w,
                        counted.cutoff,
                    ) =>
                {
                    review += 1
                }
                "ready_to_remove" => ready += 1,
                _ => {}
            }
        }
        (review, ready)
    }

    /// [`Server::ask`] for the rows [`Server::review_counts`] counts.
    pub(super) fn ask_counts<'a>(&self, counted: &'a Counted, how: Look) -> Asking<'a> {
        self.ask(&counted.repo, counted.rows.iter().collect(), how)
    }

    /// The repository's settings as the engines take them.
    pub(super) fn removal_settings(
        reg: &Registry,
        repo: &RepoRecord,
    ) -> Result<Settings, RpcError> {
        let days = reg.resolve_setting(Some(&repo.id), "inactivity_days")?;
        let policy = InactivityPolicy::from_settings(
            days.app_default.and_then(|v| v.as_i64()),
            days.repo_override.and_then(|v| v.as_i64()),
        );
        let target = reg
            .resolve_setting(Some(&repo.id), "merge_target")?
            .repo_override
            .and_then(|v| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned))
            .map_or(TargetSpec::Auto, TargetSpec::Ref);
        Ok(Settings {
            policy,
            target,
            // What the daemon adds to the engine's defaults: activity read from the
            // worktree itself, and squash or rebase merges recognised by a gone upstream.
            // Both only matter to what is offered; every removal re-reads them.
            observe_activity: true,
            gone_upstream_evidence: true,
            // Owner decision 2026-12-08: the relaxed idle policy, only for a worktree that
            // passes every other gate (see `Settings::lenient_idle_when_ready`).
            lenient_idle_when_ready: true,
            ..Settings::default()
        })
    }

    /// The service does not touch a paused repository or one on an absent volume.
    fn untouchable(repo: &RepoRecord) -> Option<Untouchable> {
        if repo.management != Management::Enabled {
            Some(Untouchable::Paused)
        } else if reach(repo) == Reach::VolumeOffline {
            Some(Untouchable::Offline)
        } else {
            None
        }
    }

    fn subject(&self, id: &WorktreeId) -> Result<Subject, RpcError> {
        let reg = self.registry();
        let wt = reg.worktree(id)?.ok_or_else(|| not_found(&[id.as_str()]))?;
        let repo = reg
            .repo(&wt.repo)?
            .ok_or_else(|| not_found(&[id.as_str()]))?;
        let siblings = reg.worktrees(&repo.id)?;
        let settings = Self::removal_settings(&reg, &repo)?;
        Ok(Subject {
            repo,
            wt,
            siblings,
            settings,
        })
    }

    fn preview_value(
        &self,
        s: &Subject,
        p: &Preview,
        review: Option<&ForceReview>,
        estimate: u64,
    ) -> Value {
        let c = &p.classification;
        // Repositories anywhere in it (force's search) and the ones that hold a normal removal
        // (every preview), absolute as the schema says.
        let mut nested: Vec<PathBuf> = review
            .into_iter()
            .flat_map(|r| &r.risks)
            .filter_map(|risk| match risk {
                Risk::NestedRepositories(paths) => Some(paths),
                _ => None,
            })
            .flatten()
            .chain(
                p.at_risk
                    .ignored_held
                    .iter()
                    .filter(|h| h.held == Held::Repository)
                    .map(|h| &h.path),
            )
            .map(|rel| p.path.join(rel))
            .collect();
        nested.sort();
        nested.dedup();
        let nested: Vec<String> = nested
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        // A branch stays after removal, so its commits are not at risk. A detached HEAD's
        // commit may be on no branch; how many is not counted, so the count is unknown. The
        // same goes for the commits of a repository inside it, a submodule's too (#1057), and
        // for ignored folders nothing has looked all through.
        let not_searched = review.is_none()
            && p.at_risk
                .ignored_held
                .iter()
                .any(|h| matches!(h.held, Held::TooLarge | Held::Unreadable));
        let commits_at_risk = if p.branch.is_some() && nested.is_empty() && !not_searched {
            json!(0)
        } else {
            Value::Null
        };
        // A clean, settled worktree is offered although the classification says otherwise
        // (an unreadable process, recent activity): nothing blocks it. The same when force's
        // own review found no hard block: the risks are shown and only force can act (the
        // plain call is still refused by the plain engine).
        let blockers = if p.clean_settled || review.is_some() {
            Vec::new()
        } else {
            blockers_of(c)
        };
        let mut local_data = local_data(&self.git_for_removal(), &p.path);
        for risk in review.iter().flat_map(|r| &r.risks) {
            if let (Risk::InAbsentSubmodules(folders), Some(listed)) =
                (risk, local_data["untracked_files"].as_u64())
            {
                // One each, as Git counts an untracked folder.
                local_data["untracked_files"] = json!(listed + folders.len() as u64);
            }
        }
        json!({
            "worktree_id": s.id(),
            "path": p.path.to_string_lossy(),
            "local_data": local_data,
            "commits_at_risk": commits_at_risk,
            "blockers": blockers,
            "nested_repositories": nested,
            "estimated_reclaimable_bytes": estimate,
        })
    }

    // ---- worktrees.remove ---------------------------------------------------

    pub(super) fn worktrees_remove(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &["worktree_id", "dry_run"], "")?;
        let id = worktree_id_of(call.params.get("worktree_id"), "worktree_id")?;
        let dry_run = dry_run_of(call.params)?;
        // An id the registry no longer holds is a worktree that changed since the list.
        let s = self.subject(&id).map_err(|e| {
            if e.kind == ErrorKind::WorktreeNotFound {
                changed(id.as_str())
            } else {
                e
            }
        })?;
        match Self::untouchable(&s.repo) {
            Some(Untouchable::Paused) => {
                return Err(protected(id.as_str(), "The repository is paused."))
            }
            Some(Untouchable::Offline) => {
                // Nothing can be read: say so, and do not touch Git or the disk.
                let reason = (!dry_run).then_some("unavailable");
                return Ok(Reply::ok(json!({
                    "dry_run": dry_run,
                    "preview": {
                        "worktree_id": s.id(),
                        "path": s.wt.path.to_string_lossy(),
                        "local_data": {"staged_files": null, "unstaged_files": null,
                                       "untracked_files": null, "ignored_files": null},
                        "commits_at_risk": null,
                        "blockers": ["unavailable"],
                        "nested_repositories": [],
                        "estimated_reclaimable_bytes": 0,
                    },
                    "result": reason.map(|r| result_value(s.id(), &s.wt.path, "skipped", Some(r), 0)),
                })));
            }
            None => {}
        }
        // Nothing of the service's own is inside the worktree while it is checked and
        // removed (issue #541).
        let own = self.hold_looks(std::slice::from_ref(&s.wt.path), self.own_look_deadline());
        if !dry_run && !own.drained {
            // The service's own look did not end in time: delete nothing, keep the review.
            return Ok(Reply::ok(json!({
                "dry_run": false,
                "preview": {
                    "worktree_id": s.id(),
                    "path": s.wt.path.to_string_lossy(),
                    "local_data": {"staged_files": null, "unstaged_files": null,
                                   "untracked_files": null, "ignored_files": null},
                    "commits_at_risk": null,
                    "blockers": ["busy"],
                    "nested_repositories": [],
                    "estimated_reclaimable_bytes": 0,
                },
                "result": result_value(s.id(), &s.wt.path, "skipped", Some("busy"), 0),
            })));
        }
        let clock = SystemClock;
        let remover = self
            .remover(&clock, s.settings.clone())
            .with_clean_settled_exception();
        let req = s.request();
        // A real call uses up the kept confirmation whatever its outcome (module docs), so
        // it is taken before the fresh look: a call the look refuses, or one whose look
        // fails, cannot leave it behind for a later call to remove on (issue #531 F5).
        let kept = if dry_run {
            None
        } else {
            lock(&self.removal.kept).normal.remove(id.as_str())
        };

        let mut wait = self.space.estimate_budget();
        let preview = remover.preview(&req).map_err(|e| match e {
            remove::Refused::NotRegistered => changed(id.as_str()),
            _ => git_unreadable(),
        })?;

        if dry_run {
            // Keep what is shown: the confirmation if normal removal would work, else
            // the force review if force can be offered.
            let mut review = None;
            let mut unreadable = false;
            let mut kept = lock(&self.removal.kept);
            kept.forget(call.conn.id, id.as_str());
            if let Some(confirm) = Confirmation::from_preview(&preview) {
                kept.normal.insert(id.as_str().to_owned(), confirm);
            } else {
                // Force is offered whenever its own review finds no hard block. Its idle
                // check is the relaxed one (Q35, #540), so the plain preview's blockers
                // (the strict check is unknown for most worktrees on a stock Mac) do not
                // decide it. The review applies every hard block itself.
                let forcer = self.force_remover(&clock, s.settings.clone());
                match forcer.review(&req) {
                    Ok(r) => {
                        let shown_to = (call.conn.id, id.as_str().to_owned());
                        kept.force.insert(shown_to, r.clone());
                        review = Some(r);
                    }
                    Err(e) => {
                        unreadable = matches!(
                            e,
                            force::Refused::StateUnreadable(_) | force::Refused::ListFailed(_)
                        );
                    }
                }
            }
            drop(kept);
            let estimate = s.estimate(self.space, &mut wait);
            let mut shown = self.preview_value(&s, &preview, review.as_ref(), estimate);
            if unreadable {
                // What force would delete could not be read, so nothing here may say "nothing".
                shown["blockers"] = json!(["unavailable"]);
                shown["commits_at_risk"] = Value::Null;
            }
            return Ok(Reply::ok(
                json!({"dry_run": true, "preview": shown, "result": null}),
            ));
        }

        let estimate = s.estimate(self.space, &mut wait);
        let mut free_before = None;
        let (status, reason) = if preview.removable() {
            // Only what was shown is confirmed, never what is found now. The kept
            // confirmation was used up by this call above.
            let Some(confirm) = kept else {
                return Err(changed(id.as_str()));
            };
            free_before = free_now(&s.repo);
            match remover.remove(&req, &confirm) {
                remove::Outcome::Removed(_) => ("removed", ""),
                remove::Outcome::Refused(r) => refusal(id.as_str(), &r)?,
                remove::Outcome::Withdrawn(_) => return Err(changed(id.as_str())),
                // Git never ran: nothing was touched (issue #531 F8).
                remove::Outcome::NotJournaled { .. } => ("skipped", "error"),
                remove::Outcome::Failed {
                    still_registered, ..
                } => ("failed", failed_reason(still_registered, false)),
                remove::Outcome::PartlyRemoved { .. } => ("failed", failed_reason(None, true)),
            }
        } else {
            refusal(
                id.as_str(),
                &remove::Refused::NotReady(preview.classification.clone()),
            )?
        };
        self.hint_repo(&s.repo.id);
        let reason = (!reason.is_empty()).then_some(reason);
        let estimated = if status == "removed" { estimate } else { 0 };
        Ok(Reply::ok(json!({
            "dry_run": false,
            "preview": self.preview_value(&s, &preview, None, estimate),
            "result": with_measured(
                result_value(s.id(), &s.wt.path, status, reason, estimated),
                if status == "removed" { rise(free_before, free_now(&s.repo)) } else { None },
            ),
        })))
    }

    // ---- worktrees.forceRemove ----------------------------------------------

    pub(super) fn forget_reviews(&self, conn: &super::Conn) {
        let mut kept = lock(&self.removal.kept);
        kept.force.retain(|(shown_to, _), _| *shown_to != conn.id);
    }

    pub(super) fn worktrees_force_remove(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &["worktree_id", "confirm_path"], "")?;
        let id = worktree_id_of(call.params.get("worktree_id"), "worktree_id")?;
        let typed = match call.params.get("confirm_path") {
            Some(Value::String(p)) if p.starts_with('/') => p.clone(),
            _ => {
                return Err(RpcError::invalid_params(
                    "confirm_path",
                    "Needs the absolute path of the worktree.",
                ))
            }
        };
        // No such worktree: the typed path cannot match one.
        let s = self.subject(&id).map_err(|e| {
            if e.kind == ErrorKind::WorktreeNotFound {
                with_ids(
                    RpcError::new(
                        ErrorKind::ConfirmationMismatch,
                        "No such worktree. Nothing was deleted.",
                    ),
                    &[id.as_str()],
                )
            } else {
                e
            }
        })?;
        let clock = SystemClock;
        let forcer = self.force_remover(&clock, s.settings.clone());
        let req = s.request();
        let estimate = s.estimate(self.space, &mut self.space.estimate_budget());
        let skipped = |status: &str, reason: &str| {
            Reply::ok(json!({
                "result": result_value(s.id(), &s.wt.path, status, Some(reason), 0),
            }))
        };

        if let Some(why) = Self::untouchable(&s.repo) {
            return Ok(skipped("skipped", why.reason()));
        }
        // See `worktrees_remove` (issue #541).
        let own = self.hold_looks(std::slice::from_ref(&s.wt.path), self.own_look_deadline());
        // Only the review the user was shown can be confirmed. None kept (never
        // previewed, a restart, already used): nothing is reviewed or deleted now.
        let mismatch = || {
            // A wrong typed path leaves the review in place for another try.
            with_ids(
                RpcError::new(
                    ErrorKind::ConfirmationMismatch,
                    "The typed path does not match the worktree path. Nothing was deleted.",
                ),
                &[id.as_str()],
            )
        };
        if typed != s.wt.path.to_string_lossy() {
            return Err(mismatch());
        }
        let shown_to = (call.conn.id, id.as_str().to_owned());
        let kept = lock(&self.removal.kept).force.get(&shown_to).cloned();
        let Some(review) = kept else {
            // A read-only look says why, but it is never confirmed: the answer is
            // `changed` unless something blocks the worktree outright.
            let (status, reason) = match forcer.review(&req) {
                Err(refused) => force_refusal(&refused),
                Ok(_) => ("skipped", "changed"),
            };
            return Ok(skipped(status, reason));
        };
        let Ok(confirm) = ForceConfirmation::new(&review, &typed) else {
            return Err(mismatch());
        };
        if !own.drained {
            // The service's own look did not end in time: delete nothing, keep the review.
            return Ok(skipped("skipped", "busy"));
        }
        lock(&self.removal.kept).force.remove(&shown_to);

        let free_before = free_now(&s.repo);
        let (status, reason) = match forcer.force_remove(&req, &confirm) {
            force::Outcome::Removed(_) => ("removed", None),
            force::Outcome::Refused(r) => {
                let (st, re) = force_refusal(&r);
                (st, Some(re))
            }
            // The files are not what was reviewed. Nothing was deleted; review again.
            force::Outcome::Withdrawn(_) => ("skipped", Some("changed")),
            // Git never ran: nothing was touched (issue #531 F8).
            force::Outcome::NotJournaled { .. } => ("skipped", Some("error")),
            force::Outcome::Failed {
                still_registered, ..
            } => ("failed", Some(failed_reason(still_registered, false))),
            force::Outcome::PartlyRemoved { .. } => ("failed", Some(failed_reason(None, true))),
        };
        self.hint_repo(&s.repo.id);
        let estimated = if status == "removed" { estimate } else { 0 };
        Ok(Reply::ok(json!({
            "result": with_measured(
                result_value(s.id(), &s.wt.path, status, reason, estimated),
                if status == "removed" { rise(free_before, free_now(&s.repo)) } else { None },
            ),
        })))
    }

    // ---- cleanup.candidates -------------------------------------------------

    pub(super) fn cleanup_candidates(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &["repo_id", "groups"], "")?;
        let only = match call.params.get("repo_id") {
            None => None,
            Some(Value::String(s)) if id_with_prefix(s, "repo_") => Some(s.clone()),
            Some(_) => return Err(RpcError::invalid_params("repo_id", "Needs a repo id.")),
        };
        let wanted: Vec<&str> = match call.params.get("groups") {
            None => vec!["needs_review", "ready_to_remove"],
            Some(Value::Array(list)) if !list.is_empty() => {
                let mut out: Vec<&str> = Vec::new();
                for g in list {
                    match g.as_str() {
                        Some(g @ ("current" | "needs_review" | "ready_to_remove"))
                            if !out.contains(&g) =>
                        {
                            out.push(g);
                        }
                        _ => {
                            return Err(RpcError::invalid_params(
                                "groups",
                                "Groups must be unique and known.",
                            ))
                        }
                    }
                }
                out
            }
            Some(_) => {
                return Err(RpcError::invalid_params(
                    "groups",
                    "Give at least one group.",
                ))
            }
        };

        // Registry first, with the lock held only for reading.
        struct Entry {
            repo: RepoRecord,
            /// Every worktree of the repository, the main checkout included.
            all: Vec<WorktreeRecord>,
            // Index into `all`, in the registry's original order.
            rows: Vec<(usize, Value)>,
        }
        let now = now_secs();
        let mut read = Vec::new();
        let order;
        {
            let reg = self.registry();
            order = crate::space_report::read_order();
            let repos = match &only {
                None => reg.repos()?,
                Some(id) => vec![reg.repo(&RepoId::new(id.clone()))?.ok_or_else(|| {
                    RpcError::new(ErrorKind::InvalidParams, "The repository id is unknown.")
                        .with_details(json!({ "field": "repo_id", "repo_id": id }))
                })?],
            };
            for repo in repos {
                if repo.management != Management::Enabled {
                    continue;
                }
                let settings = Self::removal_settings(&reg, &repo)?;
                let all = reg.worktrees(&repo.id)?;
                // The main checkout is never a candidate.
                if all.iter().all(|w| w.admin_id.is_empty()) {
                    continue;
                }
                let shown = RowSettings::read(&reg, &repo, settings.policy)?;
                read.push((repo, shown, all));
            }
        }
        // Whether the volume is there is asked, and the rows are built, with the registry
        // free: both read the file system.
        let entries: Vec<Entry> = read
            .into_iter()
            .filter(|(repo, ..)| reach(repo) != Reach::VolumeOffline)
            .map(|(repo, shown, all)| {
                let rows = all
                    .iter()
                    .enumerate()
                    .filter(|(_, w)| !w.admin_id.is_empty())
                    .map(|(index, w)| (index, worktree_value(&repo, w, &shown, now)))
                    .collect();
                Entry { repo, all, rows }
            })
            .collect();

        // The same look `worktrees.list` shows (module docs of `look`): the last one, at
        // once, however old, refreshed in the background. One budget for the whole call, so
        // a first call never waits on a scan for more than a moment; a worktree not looked
        // at yet is shown as the list shows it (`needs_review`, not selectable) and the
        // worker's `events.worktreeChanged` fills it in. Nothing is removed from what is
        // shown here: `cleanup.remove` re-reads everything.
        let how = self.first_look_deadline();
        let asked: Vec<Asking<'_>> = entries
            .iter()
            .map(|e| {
                let rows = e.rows.iter().map(|(index, _)| &e.all[*index]).collect();
                self.ask(&e.repo, rows, how)
            })
            .collect();
        // Every look before any space, so a scan waits for the refreshes queued above.
        let looked: Vec<Vec<Option<Glance>>> = asked.into_iter().map(|a| self.answer(a)).collect();
        let mut candidates = Vec::new();
        let mut combined = 0u64;
        for (e, looked) in entries.into_iter().zip(looked) {
            let space = self.space_snapshot(&e.repo, &e.all, order);
            for ((index, mut value), glance) in e.rows.into_iter().zip(looked) {
                let (group, selectable) = match glance {
                    Some(g) => {
                        apply_classification(
                            &mut value,
                            &g.classification,
                            g.merge.as_ref(),
                            g.taken,
                        );
                        apply_observed(&mut value, g.observed, g.taken);
                        (
                            cleanup_group(g.classification.group),
                            g.classification.selectable(),
                        )
                    }
                    None => {
                        apply_unchecked(&mut value);
                        ("needs_review", false)
                    }
                };
                if !wanted.contains(&group) {
                    continue;
                }
                value["space"] = space.value(&e.all[index]);
                if selectable {
                    // The row's own cached space figure; a worktree not measured yet
                    // counts as zero, the documented "not measured" value.
                    combined += value["space"]["estimated_reclaimable_bytes"]
                        .as_u64()
                        .unwrap_or(0);
                }
                candidates.push(json!({ "worktree": value, "selectable": selectable }));
            }
        }
        Ok(Reply::ok(json!({
            "generated_at": rfc3339(now),
            "candidates": candidates,
            "combined_estimate_bytes": combined,
        })))
    }

    // ---- cleanup.remove -----------------------------------------------------

    pub(super) fn cleanup_remove(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &["worktree_ids", "dry_run"], "")?;
        let dry_run = dry_run_of(call.params)?;
        let list = call
            .params
            .get("worktree_ids")
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty())
            .ok_or_else(|| RpcError::invalid_params("worktree_ids", "Give at least one id."))?;
        let mut ids: Vec<WorktreeId> = Vec::new();
        for v in list {
            let id = worktree_id_of(Some(v), "worktree_ids")?;
            if ids.contains(&id) {
                return Err(RpcError::invalid_params(
                    "worktree_ids",
                    "Ids must be unique.",
                ));
            }
            ids.push(id);
        }
        let mut subjects = Vec::new();
        let mut unknown: Vec<&str> = Vec::new();
        for id in &ids {
            match self.subject(id) {
                Ok(s) => subjects.push(s),
                Err(e) if e.kind == ErrorKind::WorktreeNotFound => unknown.push(id.as_str()),
                Err(e) => return Err(e),
            }
        }
        if !unknown.is_empty() {
            return Err(unknown_id("worktree_ids", &unknown));
        }

        let mut removed = Vec::new();
        let mut skipped = Vec::new();
        let mut failed = Vec::new();
        let mut combined = 0u64;
        let mut measured = 0u64;
        let clock = SystemClock;
        let mut by_repo: BTreeMap<String, Vec<&Subject>> = BTreeMap::new();
        for s in &subjects {
            // A paused repository or an absent volume is skipped, not looked at.
            if let Some(why) = Self::untouchable(&s.repo) {
                skipped.push(result_value(
                    s.id(),
                    &s.wt.path,
                    "skipped",
                    Some(why.reason()),
                    0,
                ));
                continue;
            }
            by_repo
                .entry(s.repo.id.as_str().to_owned())
                .or_default()
                .push(s);
        }
        // One wait budget for the whole call, shared by every repository (issue #541).
        let own_deadline = self.own_look_deadline();
        // One wait for space numbers, however many repositories (#638).
        let mut wait = self.space.estimate_budget();
        for group in by_repo.values() {
            let repo = &group[0].repo;
            // See `worktrees_remove` (issue #541). Only what is left of the call's budget.
            let paths: Vec<PathBuf> = group.iter().map(|s| s.wt.path.clone()).collect();
            let own = self.hold_looks(&paths, own_deadline);
            if !dry_run && !own.drained {
                // The service's own look did not end in time: delete nothing in this
                // repository, and keep what its dry run offered for another try.
                for s in group {
                    skipped.push(result_value(s.id(), &s.wt.path, "skipped", Some("busy"), 0));
                }
                continue;
            }
            let cleaner = Cleaner::new(self.remover(&clock, group[0].settings.clone()));
            let subject_of = |path: &Path| group.iter().find(|s| s.wt.path == path).copied();
            let skip = |s: &Subject, reason: &str| {
                result_value(s.id(), &s.wt.path, "skipped", Some(reason), 0)
            };
            let selection = if dry_run {
                let items: Vec<Item> = group.iter().map(|s| s.item()).collect();
                let offer = cleaner.offer(&items);
                for n in &offer.not_offered {
                    let Some(s) = subject_of(&n.item.worktree) else {
                        continue;
                    };
                    // A refusal that is an error elsewhere (main, locked) is a skip here:
                    // one entry never stops the others.
                    let (status, reason) =
                        refusal(s.id(), &n.why).unwrap_or(("skipped", "protected"));
                    let v = result_value(s.id(), &s.wt.path, status, Some(reason), 0);
                    if status == "failed" {
                        failed.push(v);
                    } else {
                        skipped.push(v);
                    }
                }
                // Keep what was offered: the real call removes only these entries.
                let mut kept = lock(&self.removal.kept);
                for s in group {
                    kept.forget(call.conn.id, s.id());
                }
                for o in &offer.ready {
                    if let Some(s) = subject_of(&o.item.worktree) {
                        kept.offered.insert(s.id().to_owned(), o.clone());
                        removed.push(result_value(
                            s.id(),
                            &s.wt.path,
                            "removed",
                            None,
                            s.estimate(self.space, &mut wait),
                        ));
                    }
                }
                drop(kept);
                combined += cleaner.estimate(&offer.select_all()).reclaimable_bytes;
                continue;
            } else {
                // Only entries the user was shown are removed: each is looked up in what
                // a dry run kept, and used up by this call. No entry is made now.
                let mut ready = Vec::new();
                let mut unshown: Vec<&Subject> = Vec::new();
                {
                    let mut kept = lock(&self.removal.kept);
                    for s in group {
                        match kept.offered.remove(s.id()) {
                            Some(o) => ready.push(o),
                            None => unshown.push(s),
                        }
                    }
                }
                // A read-only look says why an entry that was not shown is skipped:
                // what blocks it, else `changed`. It is never removed.
                let items: Vec<Item> = unshown.iter().map(|s| s.item()).collect();
                let looked = cleaner.offer(&items);
                for s in &unshown {
                    let reason = looked
                        .not_offered
                        .iter()
                        .find(|n| n.item.worktree == s.wt.path)
                        .and_then(|n| refusal(s.id(), &n.why).ok())
                        .map_or("changed", |(_, reason)| reason);
                    skipped.push(skip(s, reason));
                }
                Offer {
                    ready,
                    not_offered: Vec::new(),
                }
                .select_all()
            };
            combined += cleaner.estimate(&selection).reclaimable_bytes;
            // Activity is read again now, not taken from the offer.
            let free_before = free_now(repo);
            let report = cleaner.run(&selection, |path| {
                let reg = lock(&self.registry);
                reg.worktrees(&repo.id)
                    .ok()?
                    .into_iter()
                    .find(|w| w.path == path)
                    .and_then(|w| w.last_activity)
            });
            // By the registry's path, as skipped and failed items are: Git's spelling of
            // the same place may differ (issue #531 F7).
            for r in &report.removed {
                if let Some(s) = subject_of(&r.path) {
                    removed.push(result_value(
                        s.id(),
                        &s.wt.path,
                        "removed",
                        None,
                        s.estimate(self.space, &mut wait),
                    ));
                }
            }
            for k in &report.skipped {
                if let Some(s) = subject_of(&k.path) {
                    let reason = match &k.why {
                        SkipReason::Refused(remove::Refused::NotReady(c)) => removal_reason(c),
                        SkipReason::Refused(remove::Refused::NotRegistered) => "unavailable",
                        SkipReason::Refused(remove::Refused::ListFailed(_)) => "error",
                        SkipReason::Withdrawn(_) => "changed",
                        SkipReason::NotJournaled(_) => "error",
                    };
                    skipped.push(skip(s, reason));
                }
            }
            for f in &report.failed {
                if let Some(s) = subject_of(&f.path) {
                    failed.push(result_value(
                        s.id(),
                        &s.wt.path,
                        "failed",
                        Some(failed_reason(f.still_registered, f.partly_removed)),
                        0,
                    ));
                }
            }
            // The total is the rise in the volume's free bytes across the run: measured,
            // not summed from estimates, and not attributable to one worktree (each item
            // stays `null`). If the volume cannot be asked, the schema (an integer) leaves
            // only 0, which the module docs name as "not measured".
            measured += rise(free_before, free_now(repo)).unwrap_or(0);
            self.hint_repo(&repo.id);
        }
        Ok(Reply::ok(json!({
            "dry_run": dry_run,
            "removed": removed,
            "skipped": skipped,
            "failed": failed,
            "combined_estimate_bytes": combined,
            "measured_reclaimed_bytes": measured,
        })))
    }
}

#[cfg(test)]
mod own_looks_tests {
    //! The hold between the service's own looks and a removal (issue #541). Threads are
    //! ordered by the waiting counters, never by the clock.
    use super::*;

    fn spin_until(f: impl Fn() -> bool) {
        while !f() {
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_removal_waits_for_a_running_look_of_its_worktree_and_not_of_another() {
        let own = Arc::new(OwnLooks::default());
        let (p, other) = (PathBuf::from("/w/a"), PathBuf::from("/w/b"));
        // A look of another worktree does not hold the removal up.
        let elsewhere = own.look(&other);
        drop(own.hold(std::slice::from_ref(&p), Duration::from_secs(3600)));
        assert_eq!(own.waiting(), 0);
        drop(elsewhere);

        let look = own.look(&p);
        let removal = {
            let (own, p) = (Arc::clone(&own), p.clone());
            std::thread::spawn(move || drop(own.hold(&[p], Duration::from_secs(3600))))
        };
        spin_until(|| own.waiting() == 1);
        assert!(!removal.is_finished());
        drop(look);
        removal.join().unwrap();
        assert_eq!(own.waiting(), 0);
    }

    #[test]
    fn no_look_of_a_worktree_starts_while_it_is_being_removed() {
        let own = Arc::new(OwnLooks::default());
        let p = PathBuf::from("/w/a");
        let hold = own.hold(std::slice::from_ref(&p), Duration::from_secs(3600));
        let look = {
            let (own, p) = (Arc::clone(&own), p.clone());
            std::thread::spawn(move || drop(own.look(&p)))
        };
        spin_until(|| lock(&own.state).looks_waiting == 1);
        assert!(
            lock(&own.state).looks.is_empty(),
            "the look has not started"
        );
        drop(hold);
        look.join().unwrap();
        let st = lock(&own.state);
        assert!(st.looks.is_empty() && st.removals.is_empty());
    }

    #[test]
    fn a_hold_whose_looks_did_not_end_in_time_says_so() {
        let own = Arc::new(OwnLooks::default());
        let (p, other) = (PathBuf::from("/w/a"), PathBuf::from("/w/b"));
        assert!(own.hold(std::slice::from_ref(&p), Duration::ZERO).drained);
        let look = own.look(&p);
        // The limit passes with the look still running: not drained, and no wait left over.
        assert!(!own.hold(std::slice::from_ref(&p), Duration::ZERO).drained);
        assert_eq!(own.waiting(), 0);
        // A look of another worktree does not count.
        assert!(
            own.hold(std::slice::from_ref(&other), Duration::ZERO)
                .drained
        );
        drop(look);
        assert!(own.hold(&[p], Duration::ZERO).drained);
    }
}

#[cfg(test)]
mod pending_tests {
    use super::*;

    /// The pending looks keep one job a path in the order they are to be taken: a newer
    /// question takes the older one's place, a wanted one is taken out of turn, and one put
    /// back goes to the front.
    #[test]
    fn pending_looks_keep_their_order_when_replaced_taken_or_put_back() {
        let at = |n: &str| PathBuf::from(format!("/w/{n}"));
        let mut pending = Pending::default();
        assert!(pending.is_empty());
        for (n, job) in [("a", 1), ("b", 2), ("c", 3), ("d", 4)] {
            pending.push_back(at(n), job);
        }
        *pending.get_mut(&at("b")).unwrap() = 20;
        assert_eq!(pending.len(), 4);
        assert!(pending.contains(&at("b")) && !pending.contains(&at("e")));
        assert!(pending.get_mut(&at("e")).is_none());
        assert!(pending.any(|p| p == at("d")) && !pending.any(|p| p == at("e")));

        assert_eq!(pending.take(|p| p == at("c")), Some(3), "the wanted one");
        assert!(!pending.contains(&at("c")));
        pending.push_front(at("e"), 5);
        // Nothing wanted: the order they are in.
        let rest: Vec<_> = std::iter::from_fn(|| pending.take(|_| false)).collect();
        assert_eq!(rest, [5, 1, 20, 4]);
        assert!(pending.is_empty());

        pending.push_back(at("a"), 1);
        pending.clear();
        assert!(!pending.contains(&at("a")) && pending.take(|_| true).is_none());
    }
}

#[cfg(test)]
mod own_look_tests {
    use super::*;

    #[test]
    fn a_request_waits_one_second_and_the_ages_are_thirty_seconds_and_five_minutes() {
        assert_eq!(FIRST_LOOK_WAIT, Duration::from_secs(1));
        assert_eq!(GLANCE_TTL, Duration::from_secs(30));
        assert_eq!(STALE_LOOK, Duration::from_secs(5 * 60));
    }

    #[test]
    fn a_removal_or_a_preview_hurries_a_look() {
        let own = Arc::new(OwnLooks::default());
        let (a, b) = (Path::new("/a"), Path::new("/b"));
        assert!(!own.wanted(a));
        let hold = own.hold(&[a.to_path_buf()], Duration::ZERO);
        assert!(own.wanted(a) && !own.wanted(b));
        drop(hold);
        let preview = own.preview();
        assert!(own.wanted(a) && own.wanted(b));
        drop(preview);
        assert!(!own.wanted(a));
    }
}
