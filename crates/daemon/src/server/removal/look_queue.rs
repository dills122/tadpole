//! Which looks wait, in what order, and which of them are out of date.
//!
//! The worker ([`look_worker`](super::look_worker)) changes the fields of a queue directly, so
//! the two files are read together.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::look::Basis;
use crate::registry::{RepoRecord, WorktreeRecord};
use crate::remove::Settings;
use crate::server::lock;

/// How long no look must be queued or running before a space scan starts: long enough for
/// the next list of a client that reads its repositories one after another. Tests take their
/// lists from one thread, so they need none.
pub(super) const SCAN_QUIET: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 500 });

/// The longest a space scan is held back by looks, counted from when it is queued, so a
/// scan behind others at the one-scan gate does not start a new wait. After it the scan
/// runs beside the looks: a client that never stops asking cannot starve the space numbers.
pub(super) const SCAN_WAIT_LIMIT: Duration = Duration::from_secs(30);

/// How often a waiting scan asks again.
const SCAN_SLICE: Duration = Duration::from_millis(if cfg!(test) { 2 } else { 100 });

/// Returns once no look has been queued or running for `quiet`, once somebody waits for a
/// number (`hurried`), or at `until`. Looks never wait for this. `busy` is called each
/// time it finds looks in the way.
pub(super) fn wait_for_quiet(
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
pub(super) struct Looks {
    pub(super) repos: HashMap<String, LookQueue>,
}

/// Jobs waiting, one a path, in the order they are to be taken, and found by path without
/// a walk: a repository can have thousands waiting, and requests add to them with the queues
/// of every repository locked (#998).
pub(super) struct Pending<J> {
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
    pub(super) fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.jobs.len()
    }

    pub(super) fn contains(&self, path: &Path) -> bool {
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
    pub(super) fn push_front(&mut self, path: PathBuf, job: J) {
        self.order.push_front(path.clone());
        self.jobs.insert(path, job);
    }

    /// Takes the first job whose path passes `first`, else the oldest.
    pub(super) fn take(&mut self, first: impl Fn(&Path) -> bool) -> Option<J> {
        let at = self.order.iter().position(|p| first(p)).unwrap_or(0);
        let path = self.order.remove(at)?;
        self.jobs.remove(&path)
    }

    pub(super) fn clear(&mut self) {
        self.order.clear();
        self.jobs.clear();
    }
}

/// One repository's background looks: the pending jobs, the paths queued or running (one
/// look per worktree at a time), and whether its worker thread is alive. One worker per
/// repository means at most one worktree of a repository is walked at a time, however many
/// screens ask, and a slow repository never holds up the first looks of another.
#[derive(Default)]
pub(super) struct LookQueue {
    pub(super) pending: Pending<LookJob>,
    pub(super) queued: HashSet<PathBuf>,
    pub(super) running: bool,
    /// What the worker holds now, out of `pending`, and when it was read.
    pub(super) taking: Option<(PathBuf, u64)>,
    /// The newest question asked about each path.
    asked: HashMap<PathBuf, Asked>,
    /// Queued paths a request is waiting for, whether their job is still pending or
    /// already taken: without limit (`None`: never looked at) or until its deadline.
    pub(super) wanted: HashMap<PathBuf, Option<Instant>>,
    /// A look somebody waits for is pending, so the worker does not dawdle.
    pub(super) urgent: Arc<AtomicBool>,
    /// The stamp of the pause or removal that last emptied this queue
    /// ([`LookQueue::drop_queued`]): work read before it is refused.
    pub(super) dropped_before: u64,
    /// Looks ever queued here (tests).
    #[cfg(test)]
    pub(super) queued_total: usize,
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
pub(super) fn awaited(
    wanted: &HashMap<PathBuf, Option<Instant>>,
    path: &Path,
    now: Instant,
) -> bool {
    wanted
        .get(path)
        .is_some_and(|until| until.is_none_or(|t| now < t))
}

impl LookQueue {
    pub(super) fn any_pending_awaited(&self, now: Instant) -> bool {
        self.pending.any(|p| awaited(&self.wanted, p, now))
    }

    /// Notes the question about `path` read at `order`. `false`: a later read has asked
    /// already, so this one is late.
    pub(super) fn note(&mut self, path: &Path, basis: &Basis, order: u64) -> bool {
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
    pub(super) fn replaced(&self, path: &Path, order: u64) -> bool {
        self.asked.get(path).is_some_and(|a| order < a.since)
    }

    /// Queue a look, unless the same question is already queued or being answered, or
    /// a later read has asked already. A newer question replaces one not started yet,
    /// and follows one already started, whose answer is then thrown away (issue #969).
    pub(super) fn add(&mut self, job: LookJob) {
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
    pub(super) fn drop_queued(&mut self, order: u64) {
        self.dropped_before = order;
        self.pending.clear();
        self.queued.clear();
        self.wanted.clear();
        self.urgent.store(false, Ordering::Relaxed);
    }
}

pub(in crate::server) struct LookJob {
    pub(in crate::server) repo: RepoRecord,
    pub(in crate::server) w: WorktreeRecord,
    pub(in crate::server) settings: Settings,
    /// When the row and settings were read from the registry
    /// ([`crate::space_report::read_order`]).
    pub(in crate::server) order: u64,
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
