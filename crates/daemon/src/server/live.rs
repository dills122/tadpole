//! The live parts of the running daemon (backlog item DAEMON-1).
//!
//! Three things run beside the RPC server, none of them started by the RPC handlers
//! themselves except as a hint:
//!
//! 1. **The reconcile loop** ([`crate::reconcile::Reconciler::spawn`]): a full pass over
//!    every registered repository on a timer, plus a pass limited to the repositories a
//!    hint names. After each pass the coverage item's [`apply_pass`] turns what reconcile
//!    saw into coverage (the `tadpole-managed` marker the clone backend writes is the
//!    evidence for `managed`; see `docs/gates/evidence/daemon-live.md`), and subscribers
//!    are told what changed. So a worktree the shim made shows up in `worktrees.list` and
//!    `diagnostics.status` without a pause and resume.
//! 2. **The spool watcher**: every second it reads what the shim appended to each
//!    repository's spool ([`crate::spool`]), feeds the delegation ledger and the launcher
//!    book, and hints the reconcile loop that the repository changed. A hint only picks
//!    what to look at sooner; Git and the disk still decide what is true.
//! 3. **Explicit hints**: `repos.enroll`, `repos.resume` and `repos.pause` hint the loop
//!    ([`Server::hint_repo`]) so coverage is settled right after the call.
//!
//! Nothing here deletes anything, prunes a registration because a path is missing, or
//! writes to a repository. Unknown stays unknown: a worktree with no evidence either way
//! keeps whatever coverage it had.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::{json, Value};
use tadpole_core::git::Git;
use tadpole_core::types::{Coverage, RepoId};

use super::repos::now_secs;
use super::{lock, Hub, Server, Topic};
use crate::adopt::Adopter;
use crate::collect::{Collected, Collector, Request as CollectRequest, Volume, VolumeKind};
use crate::coverage::{apply_pass, LauncherBook, Ledger};
use crate::enroll::{reach, Reach};
use crate::reconcile::{Hint, LoopHandle, PassReport, Reconciler};
use crate::registry::{
    Head, Management, Presence, Registry, RegistryError, WorktreeId, WorktreeRecord,
};
use crate::spool::{name_launcher, Kind, SpoolReader};

/// What the spool has shown: delegation counts and launcher sightings, for
/// `diagnostics.status`. Memory only; a restart rebuilds it by reading the spool again.
#[derive(Debug, Default)]
pub(super) struct Observed {
    pub ledger: Ledger,
    pub launchers: LauncherBook,
    /// The report on existing worktrees (item 2.7r): refreshed at startup and after every
    /// reconcile pass. Rebuilt from the registry and disk, so a restart repeats it.
    pub adoption: Adopter,
}

/// Recompute the adoption report and say, in one line with counts only, when it changed.
/// Read-only: the report reads the registry and stats paths and writes nothing.
fn refresh_adoption(reg: &Registry, observed: &Mutex<Observed>) {
    let delta = lock(observed).adoption.refresh(reg);
    match delta {
        Ok(d) if d == crate::adopt::Delta::default() => {}
        Ok(d) => eprintln!(
            "tadpoled: existing worktrees (re-share is off): {} new, {} changed, {} gone",
            d.added.len(),
            d.changed.len(),
            d.gone.len()
        ),
        Err(e) => eprintln!("tadpoled: adoption report: {e}"),
    }
}

/// How often the live parts work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveConfig {
    /// Full reconcile pass interval.
    pub reconcile_every: Duration,
    /// Spool poll interval.
    pub spool_every: Duration,
}

impl Default for LiveConfig {
    fn default() -> Self {
        Self {
            reconcile_every: Duration::from_secs(30),
            spool_every: Duration::from_secs(1),
        }
    }
}

/// What the spool watcher can be told.
enum Watch {
    Stop,
    /// Tests: poll the spools now, as if `spool_every` had elapsed, and tell the sender when
    /// the poll is done.
    #[cfg(test)]
    Poll(mpsc::Sender<()>),
}

/// The running loop and watcher. Dropping it stops both and waits for them.
pub(super) struct Live {
    reconcile: Arc<LoopHandle>,
    stop: mpsc::Sender<Watch>,
    watcher: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.stop.send(Watch::Stop);
        if let Some(join) = lock(&self.watcher).take() {
            let _ = join.join();
        }
        // `reconcile` stops (and joins its thread) when the last handle goes.
    }
}

impl Live {
    fn hint(&self, repo: &RepoId) {
        self.reconcile.hint(Hint::Repo(repo.clone()));
    }
}

/// What the worktrees topic needs to tell a change from no change, per worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Snap {
    path: PathBuf,
    head: Head,
    presence: Presence,
    coverage: Coverage,
}

impl Snap {
    fn of(w: WorktreeRecord) -> (WorktreeId, Snap) {
        (
            w.id,
            Snap {
                path: w.path,
                head: w.head,
                presence: w.presence,
                coverage: w.coverage,
            },
        )
    }
}

/// The rows each repository had after the last pass. Memory only; a repository seen for
/// the first time is recorded without notifications (its `repoChanged` said it arrived).
#[derive(Debug, Default)]
struct Snapshots(HashMap<RepoId, HashMap<WorktreeId, Snap>>);

/// One `events.worktreeChanged` to send.
#[derive(Debug, PartialEq, Eq)]
struct WtEvent {
    repo: RepoId,
    worktree: WorktreeId,
    change: &'static str,
    fields: Vec<&'static str>,
}

/// Every field a client would refetch for a new worktree.
const ALL_FIELDS: [&str; 7] = [
    "presence",
    "coverage",
    "local_changes",
    "merge",
    "activity",
    "cleanup",
    "space",
];

/// The fields of a row that changed. The wire's field list has no head or branch, so a
/// moved HEAD names what is derived from it: the local changes, the merge status and the
/// cleanup grouping.
fn changed_fields(old: &Snap, new: &Snap) -> Vec<&'static str> {
    let mut f = Vec::new();
    // A moved worktree keeps its id and changes only its path. The wire has no path
    // field, so it is announced as `presence` (whether the path is there), which is what a
    // client refetches the row for.
    if old.presence != new.presence || old.path != new.path {
        f.push("presence");
    }
    if old.coverage != new.coverage {
        f.push("coverage");
    }
    if old.head != new.head {
        f.extend(["local_changes", "merge", "cleanup"]);
    }
    f
}

/// Compare the registry's rows for the repositories `report` covered with what the last
/// pass left, and say what changed: rows added, rows gone, and rows whose presence,
/// HEAD or coverage moved. Updates the snapshot. Holds the registry only to read it.
fn diff_pass(reg: &Registry, report: &PassReport, snaps: &mut Snapshots) -> Vec<WtEvent> {
    let mut events = Vec::new();
    for outcome in &report.repos {
        if outcome.raced || outcome.applied.is_none() {
            continue;
        }
        let Ok(rows) = reg.worktrees(&outcome.repo) else {
            continue;
        };
        let now: HashMap<WorktreeId, Snap> = rows.into_iter().map(Snap::of).collect();
        if let Some(before) = snaps.0.get(&outcome.repo) {
            let mut added: Vec<&WorktreeId> =
                now.keys().filter(|id| !before.contains_key(*id)).collect();
            let mut gone: Vec<&WorktreeId> =
                before.keys().filter(|id| !now.contains_key(*id)).collect();
            added.sort();
            gone.sort();
            let mut kept: Vec<&WorktreeId> =
                now.keys().filter(|id| before.contains_key(*id)).collect();
            kept.sort();
            for id in added {
                events.push(WtEvent {
                    repo: outcome.repo.clone(),
                    worktree: id.clone(),
                    change: "added",
                    fields: ALL_FIELDS.to_vec(),
                });
            }
            for id in kept {
                let fields = changed_fields(&before[id], &now[id]);
                if !fields.is_empty() {
                    events.push(WtEvent {
                        repo: outcome.repo.clone(),
                        worktree: id.clone(),
                        change: "updated",
                        fields,
                    });
                }
            }
            for id in gone {
                events.push(WtEvent {
                    repo: outcome.repo.clone(),
                    worktree: id.clone(),
                    change: "removed",
                    fields: Vec::new(),
                });
            }
        }
        snaps.0.insert(outcome.repo.clone(), now);
    }
    events
}

/// The rows as they are now, so the first pass after startup compares against something.
fn seed_snapshots(reg: &Registry) -> Snapshots {
    let mut snaps = Snapshots::default();
    for repo in reg.repos().unwrap_or_default() {
        let rows = reg.worktrees(&repo.id).unwrap_or_default();
        snaps
            .0
            .insert(repo.id, rows.into_iter().map(Snap::of).collect());
    }
    snaps
}

/// Publish what a pass changed. Called with no registry lock held.
fn announce(hub: &Mutex<Hub>, report: &PassReport, events: &[WtEvent]) {
    let mut hub = lock(hub);
    for outcome in &report.repos {
        let changed = outcome.applied.is_some_and(|a| {
            a.repos_added
                + a.repos_updated
                + a.worktrees_added
                + a.worktrees_updated
                + a.worktrees_removed
                > 0
        });
        if changed {
            hub.publish(
                Topic::Repos,
                "events.repoChanged",
                &json!({ "change": "updated", "repo_id": outcome.repo.as_str() }),
            );
        }
    }
    for e in events {
        hub.publish(
            Topic::Worktrees,
            "events.worktreeChanged",
            &json!({
                "change": e.change,
                "repo_id": e.repo.as_str(),
                "worktree_id": e.worktree.as_str(),
                "fields": e.fields,
            }),
        );
    }
}

/// Collect Tadpole's own bookkeeping for worktrees that left Git (item 5.4). Runs after a
/// pass, for the rows that pass dropped. The collector looks again at Git and the disk and
/// touches no directory, branch or registry row; a path that is still there, a volume that
/// is away, or a registration Git may have pruned collects nothing.
///
/// No volume-kind probe exists yet, so a repository under `/Volumes` is treated as
/// removable (nothing is collected for a missing path) and any other as internal.
fn collect_removed(reg: &mut Registry, report: &PassReport, collector: &Collector) {
    for outcome in &report.repos {
        if outcome.raced || outcome.applied.is_none() || outcome.removed.is_empty() {
            continue;
        }
        let Ok(Some(repo)) = reg.repo(&outcome.repo) else {
            continue;
        };
        let volume = Volume {
            kind: if repo.common_dir.starts_with("/Volumes") {
                VolumeKind::Removable
            } else {
                VolumeKind::Internal
            },
            mounted: reach(&repo) != Reach::VolumeOffline,
        };
        for row in &outcome.removed {
            let req = CollectRequest {
                repo_dir: &repo.primary_path,
                worktree: &row.path,
                volume,
            };
            match collector.collect(reg, &outcome.repo, &req) {
                Ok(Collected::Collected {
                    pending_adoption: true,
                }) => eprintln!("tadpoled: collected a pending adoption for a removed worktree"),
                Ok(_) => {}
                Err(e) => eprintln!("tadpoled: collection: {e}"),
            }
        }
    }
}

/// One spool poll over every enabled repository: feed the ledger and the launcher book,
/// and return the repositories that had events (their worktrees may have changed, so
/// reconcile is hinted). A paused repository's spool is not read: an event says nothing
/// about enrollment.
fn poll_spools(
    reg: &Mutex<Registry>,
    reader: &mut SpoolReader,
    observed: &Mutex<Observed>,
) -> Vec<RepoId> {
    let repos: Vec<(RepoId, PathBuf)> = match lock(reg).repos() {
        Ok(r) => r
            .into_iter()
            .filter(|r| r.management == Management::Enabled)
            .map(|r| (r.id, r.common_dir))
            .collect(),
        Err(e) => {
            eprintln!("tadpoled: spool poll skipped: {e}");
            return Vec::new();
        }
    };
    let mut touched = Vec::new();
    for (id, common_dir) in repos {
        // Files are read with no lock held.
        let poll = reader.poll(&common_dir);
        if poll.skipped > 0 {
            eprintln!(
                "tadpoled: {} spool line(s) not understood in {}",
                poll.skipped,
                common_dir.display()
            );
        }
        if poll.events.is_empty() {
            continue;
        }
        let now = now_secs();
        let mut o = lock(observed);
        for e in &poll.events {
            // Only `created` and typed delegations count; `declined` and `failed` are
            // hints to look again (shim-spool.md, reading rule 6).
            match e.kind {
                Kind::Created => o.ledger.record_created(&id, e.at, now),
                Kind::Delegated(reason) => o.ledger.record_delegated(&id, reason, e.at, now),
                Kind::Declined | Kind::Failed => {}
            }
            if let Some(l) = name_launcher(&e.launcher) {
                o.launchers.observe(l, e.at, now);
            }
        }
        drop(o);
        touched.push(id);
    }
    touched
}

impl Server {
    /// Start the reconcile loop and the spool watcher. Does nothing if already started.
    /// The daemon binary calls this after `sync_markers`; unit tests of the RPC handlers
    /// do not, and so stay free of background threads.
    pub fn start_live(&self, config: LiveConfig, git: Git) {
        let registry = Arc::clone(&self.registry);
        let hub = Arc::clone(&self.hub);
        let observed = Arc::clone(&self.observed);
        let attention = Arc::clone(&self.attention);
        // The first pass is compared with how things were at startup.
        self.seed_attention();

        let reconciler = Arc::new(Reconciler::new(git));
        let collector = Collector::inherit();
        // The report exists from the first moment, before any pass has run.
        refresh_adoption(&lock(&registry), &observed);
        let on_pass = {
            let registry = Arc::clone(&registry);
            let hub = Arc::clone(&hub);
            let observed = Arc::clone(&observed);
            let attention = Arc::clone(&attention);
            let snaps = Arc::new(Mutex::new(seed_snapshots(&lock(&registry))));
            move |report: &PassReport| {
                let events = {
                    let mut reg = lock(&registry);
                    if let Err(e) = apply_pass(&mut reg, report) {
                        eprintln!("tadpoled: coverage: {e}");
                    }
                    collect_removed(&mut reg, report, &collector);
                    // After coverage is applied, so the report sees what this pass settled.
                    refresh_adoption(&reg, &observed);
                    diff_pass(&reg, report, &mut lock(&snaps))
                };
                announce(&hub, report, &events);
                // After every pass, with no registry lock held: a pass is what moves
                // coverage, and what finds a moved repository or an absent volume.
                attention.pass_succeeded();
                super::repos::refresh_attention(&registry, &hub, &attention, true);
            }
        };
        let on_error = {
            let registry = Arc::clone(&registry);
            let hub = Arc::clone(&hub);
            let attention = Arc::clone(&attention);
            move |_: &RegistryError| {
                // A pass that cannot run counts toward daemon trouble; the list is
                // re-read so the news goes out when the third one fails.
                attention.pass_failed();
                super::repos::refresh_attention(&registry, &hub, &attention, true);
            }
        };
        let handle = Arc::new(reconciler.spawn_watched(
            Arc::clone(&registry),
            config.reconcile_every,
            on_pass,
            on_error,
        ));

        // Every registered repository gets one pass at startup.
        if let Ok(repos) = lock(&registry).repos() {
            for r in repos {
                handle.hint(Hint::Repo(r.id));
            }
        }

        let (stop, stopped) = mpsc::channel::<Watch>();
        let watcher = {
            let handle = Arc::clone(&handle);
            std::thread::spawn(move || {
                let mut reader = SpoolReader::new();
                #[cfg(test)]
                let mut polled: Option<mpsc::Sender<()>> = None;
                loop {
                    for id in poll_spools(&registry, &mut reader, &observed) {
                        handle.hint(Hint::Repo(id));
                    }
                    #[cfg(test)]
                    if let Some(done) = polled.take() {
                        let _ = done.send(());
                    }
                    match stopped.recv_timeout(config.spool_every) {
                        Err(RecvTimeoutError::Timeout) => {}
                        Ok(Watch::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                        #[cfg(test)]
                        Ok(Watch::Poll(done)) => polled = Some(done),
                    }
                }
            })
        };
        let live = Live {
            reconcile: handle,
            stop,
            watcher: Mutex::new(Some(watcher)),
        };
        // A second call keeps the first; the extra loop stops as `live` drops.
        let _ = self.live.set(live);
    }

    /// Tests: the spool poll that `spool_every` would have started, now. Returns when the
    /// poll is done and the passes its hints asked for have run, so a test that appended a
    /// spool line needs no clock. Does nothing before `start_live`.
    #[cfg(test)]
    pub(super) fn spool_poll_now(&self) {
        let Some(live) = self.live.get() else { return };
        let (done, wait) = mpsc::channel();
        live.stop.send(Watch::Poll(done)).expect("the watcher runs");
        wait.recv().expect("the watcher ended before it polled");
        live.reconcile.sync();
    }

    /// Tests: the full pass that `reconcile_every` would have started, now. Returns when it
    /// is done and its events are published. Does nothing before `start_live`.
    #[cfg(test)]
    pub(super) fn reconcile_now(&self) {
        if let Some(live) = self.live.get() {
            live.reconcile.tick();
        }
    }

    /// Suggest that `repo` changed. Cheap; a no-op until `start_live` has run.
    pub(super) fn hint_repo(&self, repo: &RepoId) {
        if let Some(live) = self.live.get() {
            live.hint(repo);
        }
    }

    /// The adoption report as JSON: re-share state, a summary, and one entry per existing
    /// worktree with its verdict and reasons. Internal for now: the frozen wire schema has
    /// no field for it (see `docs/gates/evidence/2.7r.md`), so no RPC returns it.
    #[cfg(test)] // No RPC returns it until the schema has a field; tests read it.
    pub fn adoption_report(&self) -> Value {
        lock(&self.observed).adoption.to_value()
    }

    /// The `launchers` and `delegations` of `diagnostics.status`. Before the spool is
    /// being read (`start_live` not run) both are empty: nothing is known, so nothing is
    /// claimed. After it, every launcher is listed, `missed` until a hit is seen.
    pub(super) fn observed_values(&self, now: i64) -> (Value, Value) {
        if self.live.get().is_none() {
            return (json!([]), json!([]));
        }
        let o = lock(&self.observed);
        (o.launchers.to_value(now), o.ledger.to_value(now))
    }
}
