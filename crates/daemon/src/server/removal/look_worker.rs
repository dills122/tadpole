//! Queues, makes and drops the background looks: one worker for each repository, one worktree at a
//! time.
//!
//! The locks it takes, and their order, are in [`state`](super::state).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tadpole_core::clone::idle::{IdleBatch, IdleLook};
use tadpole_core::types::RepoId;

use super::engines::RemovalEnv;
use super::look::{kind_of, shown, store_glance, take_look, Basis, Depth, Glance};
use super::look_queue::{awaited, wait_for_quiet, LookJob, Looks, SCAN_QUIET};
use super::own_looks::OwnLooks;
use crate::registry::{Management, Registry, RepoRecord, WorktreeId, WorktreeRecord};
use crate::remove::Settings;
use crate::server::clock::now_secs;
use crate::server::look_pace::{pacer, Entry, Lane, LANE_WAIT};
use crate::server::{lock, Hub, Server, Topic};

/// The background thread that makes the looks `look` queued, one at a time. It holds no
/// registry lock and ends when the queue is empty.
pub(in crate::server) struct LookWorker {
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
pub(in crate::server) struct Looker {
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
    /// paced. Every other look is a background one ([`crate::server::look_pace`]).
    pub(in crate::server) fn queue(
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
    /// `GLANCE_TTL` in `state.rs`). Nobody listening: nothing is done. Reads and stamps with the
    /// registry held and queues with it free, as [`Server::queue_looks`] does.
    pub(in crate::server) fn refresh_shown(&self, registry: &Mutex<Registry>) {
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
    pub(in crate::server) fn finish(&self, job: &LookJob, after: Option<Glance>) {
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
pub(super) fn announce(hub: &mut Hub, repo: &RepoId, worktree: &WorktreeId) {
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

impl Server {
    /// Drops the queued looks of a repository that was paused or removed (#1017). Call it
    /// in the registry hold that wrote the change, so that every batch read before the
    /// change carries an older stamp.
    pub(in crate::server) fn drop_looks(&self, repo: &RepoId) {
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

    /// A worker for `repo`'s queue (tests call its `finish` directly).
    #[cfg(test)]
    pub(in crate::server) fn look_worker(&self, repo: &RepoId) -> LookWorker {
        self.looker().worker(repo)
    }

    /// The turn a space scan takes before it measures: it lets the looks queued or running
    /// finish first ([`wait_for_quiet`]), so the two do not load the machine together and
    /// the scan's open directories do not make a look report a worktree as in use.
    pub(in crate::server) fn scan_turn(&self) -> crate::space_report::Turn {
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

    /// The look queues and stores, to queue looks from outside a request (the live loop).
    pub(in crate::server) fn looker(&self) -> Looker {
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
    pub(super) fn queue_looks(
        &self,
        repo: &RepoRecord,
        rows: &[&WorktreeRecord],
        request: Option<Instant>,
    ) {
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
}
