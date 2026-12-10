//! Reconcile loop (backlog item 2.4; scenario S10, review focus 4 and 5).
//!
//! [`Reconciler`] keeps the registry's Git-derived columns true by re-reading **Git**
//! (`git worktree list --porcelain`, through the Git inspector in `tadpole_core::git`)
//! and **the disk**, then handing the result to
//! [`Registry::apply_facts`](crate::registry::Registry::apply_facts). It runs in two
//! ways: a full pass on a timer, and a pass limited to the repositories an event named.
//!
//! # Rules
//!
//! - **Events are hints, never truth.** A [`Hint`] only picks which repositories to look
//!   at sooner. Nothing in a hint is written to the registry; every pass re-reads Git and
//!   the disk. A hint that names nothing enrolled is dropped: reconcile never enrolls.
//!   A change no event announced is caught by the periodic pass.
//! - **It never deletes anything and never prunes a registration.** Reconcile runs only
//!   read-only Git (`worktree list`) and never writes to a worktree, to Git's admin
//!   directories, or to locks. A worktree whose directory is gone stays registered and
//!   is reported [`Presence::Missing`]; it is never `git worktree prune`d, removed or
//!   recreated. A `locked` or `prunable` mark is *recorded* in the report
//!   ([`WorktreeObs`]) and never changed: the lock decision belongs to the item that
//!   owns removal (the E13 evidence says to record, not to lock here).
//! - **An unreachable volume is `Unknown`, not `Missing`.** The disk observation
//!   ([`Reconciler::presence`]) answers `Missing` only when the path is gone *and* the
//!   volume it was on is demonstrably mounted. A path that cannot be read, a directory
//!   without a `.git` entry where a worktree was (the empty mount point an unmount leaves,
//!   or another volume mounted there) and a volume whose device changed all answer
//!   `Unknown` or `VolumeOffline`. A repository whose directory is gone from a mounted
//!   volume is `Moved`; on a volume that is not mounted it is `VolumeOffline`; one Git
//!   cannot read is `Unknown`. For all three Git's listing is not authoritative: the
//!   registry keeps every row and only the presence is set.
//! - **A moved repository is flagged, never duplicated.** Reconcile works only on
//!   registered repositories and matches them by their stored Git common directory, so a
//!   copy or a new location never creates a second row. Re-enrolling at the new path is
//!   the enroll item's job (`MovedCandidate`, `confirm_move`).
//! - **A registration Git no longer lists** is dropped from the registry only when the
//!   disk shows the volume is there: the directory is present, or it is `Missing` and
//!   that is vouched for ([`Reconciler::vouches_for_missing`]: the device was seen this
//!   run, or the parent directory is populated and on the repository's volume). If the
//!   path is `Unknown`, `VolumeOffline` or unvouched `Missing` the row is kept as
//!   `Unknown`: the cause may be Git's own prune of a worktree on a volume that went
//!   away (E13), and that is never a deletion by anyone we know of. After a restart the
//!   device memory is empty, so a worktree Git removed from an empty directory lingers
//!   as `Unknown` rather than risk dropping state for an offline volume. The report
//!   lists what was dropped ([`RemovedRow`]).
//! - **Registry state that only the owner holds is kept** (coverage, activity,
//!   management, settings): [`apply_facts`] already preserves it, and new rows start
//!   `Coverage::Unknown`. Reconcile never claims `Managed`.
//!
//! # Where a worktree came from
//!
//! Each observed worktree carries an [`Origin`]: the primary checkout; created through
//! the service (the `tadpole-managed` marker the clone backend writes in the worktree's
//! Git admin directory, naming the operation, which the file journal records); created
//! through the service but not finished (an operation record on disk); or found later,
//! with no such evidence. It is read from files on the repository's own volume on every
//! pass and is not stored: the coverage item (2.6) consumes it from the report.
//!
//! # Concurrency
//!
//! Git can be slow, so the registry lock is never held while Git runs
//! ([`Reconciler::pass`]): a pass reads rows under the lock, observes without it, and
//! commits under the lock again. If the repository's rows or path changed in between
//! (enrollment, a confirmed move) the stale plan is skipped ([`RepoOutcome::raced`]) and
//! the next pass redoes it. Without that check, applying a stale listing would delete a
//! row another component just added.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tadpole_core::git::{Git, Marker, Worktree, WorktreeHead};
use tadpole_core::types::{RepoId, VolumeId};

use crate::enroll::canonical;
use crate::registry::{
    derive_worktree_id, ApplyReport, Availability, GitFacts, Head, Presence, RebuildDefaults,
    Registry, RegistryError, RepoFacts, RepoRecord, WorktreeFacts, WorktreeId, WorktreeRecord,
};
use crate::server::lock;

#[cfg(test)]
mod tests;

/// File the clone backend writes in a worktree's Git admin directory when creation
/// finished. Its text is `backend=<id>\nop=<operation id>\n`.
pub(crate) const MANAGED_MARKER: &str = "tadpole-managed";

// ---------------------------------------------------------------------------
// Results
// ---------------------------------------------------------------------------

/// Where a worktree came from, as far as files on disk show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// The repository's primary checkout.
    Primary,
    /// Created through the service. `op` is the creation's operation id (empty if the
    /// marker did not hold one).
    Shim { op: String },
    /// The service registered it and has not finished (an operation record exists, no
    /// marker yet).
    Creating { op: String },
    /// Registered with Git and never seen going through the service.
    FoundLater,
    /// Git no longer lists it, so there is no admin directory to read.
    Unknown,
}

/// One worktree as this pass saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeObs {
    pub id: WorktreeId,
    pub path: PathBuf,
    pub presence: Presence,
    pub origin: Origin,
    /// Git lists it as locked (by anyone), with Git's reason. Recorded, never changed.
    pub locked: Option<Marker>,
    /// Git calls the entry stale. Recorded, never acted on.
    pub prunable: Option<Marker>,
    /// `false` for a row kept although Git no longer lists it.
    pub listed_by_git: bool,
}

/// A registry row dropped because Git no longer lists it and the volume is reachable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovedRow {
    pub id: WorktreeId,
    pub path: PathBuf,
    pub presence: Presence,
}

/// What one repository's reconcile saw and did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoOutcome {
    pub repo: RepoId,
    pub availability: Availability,
    /// Why Git's answer was not used (`Unknown` repositories), or what was seen.
    pub reason: Option<String>,
    pub worktrees: Vec<WorktreeObs>,
    pub removed: Vec<RemovedRow>,
    /// What the registry changed. `None` when the plan was skipped.
    pub applied: Option<ApplyReport>,
    /// The registry changed under the plan, so it was skipped; the next pass redoes it.
    pub raced: bool,
}

/// The result of one pass over one or more repositories.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PassReport {
    pub repos: Vec<RepoOutcome>,
}

/// An event that suggests something changed. It selects what to look at; it is never
/// read as a fact about the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hint {
    /// A registered repository.
    Repo(RepoId),
    /// A path somewhere inside a registered repository or one of its worktrees. A path
    /// that belongs to no registered repository is ignored.
    #[allow(dead_code)]
    // The daemon hints by repository; paths are for tests and later events.
    Path(PathBuf),
}

/// Observation made without the registry lock, ready to be applied.
#[derive(Debug)]
pub struct Plan {
    repo: RepoRecord,
    row_ids: HashSet<String>,
    facts: RepoFacts,
    outcome: RepoOutcome,
}

// ---------------------------------------------------------------------------
// Reconciler
// ---------------------------------------------------------------------------

/// Reconciles registered repositories against Git and the disk.
pub struct Reconciler {
    git: Git,
    /// Device each worktree directory was last seen on, to tell "the volume went away"
    /// from "the directory was deleted". Memory only: after a restart a worktree is
    /// expected on its repository's volume until it is seen again.
    seen_devices: Mutex<HashMap<PathBuf, u64>>,
}

impl Reconciler {
    pub fn new(git: Git) -> Self {
        Self {
            git,
            seen_devices: Mutex::new(HashMap::new()),
        }
    }

    // ---- passes -----------------------------------------------------------

    /// Reconcile every registered repository.
    #[cfg(test)] // Single-threaded variants for tests; the daemon uses `pass`.
    pub fn reconcile_all(&self, reg: &mut Registry) -> Result<PassReport, RegistryError> {
        let targets = targets(reg, None)?;
        let mut report = PassReport::default();
        for (repo, rows) in targets {
            let plan = self.plan(repo, rows);
            report.repos.push(self.commit(reg, plan)?);
        }
        Ok(report)
    }

    /// Reconcile only the repositories `hints` point at. Unknown hints are ignored.
    #[cfg(test)] // See `reconcile_all`.
    pub fn reconcile_hinted(
        &self,
        reg: &mut Registry,
        hints: &[Hint],
    ) -> Result<PassReport, RegistryError> {
        let ids = resolve_hints(reg, hints)?;
        let targets = targets(reg, Some(&ids))?;
        let mut report = PassReport::default();
        for (repo, rows) in targets {
            let plan = self.plan(repo, rows);
            report.repos.push(self.commit(reg, plan)?);
        }
        Ok(report)
    }

    /// Reconcile one repository. `None` when it is not registered.
    #[allow(dead_code)] // See `reconcile_all`.
    pub fn reconcile_repo(
        &self,
        reg: &mut Registry,
        id: &RepoId,
    ) -> Result<Option<RepoOutcome>, RegistryError> {
        match self.plan_repo(reg, id)? {
            Some(plan) => Ok(Some(self.commit(reg, plan)?)),
            None => Ok(None),
        }
    }

    /// A pass over a registry that other threads use. The lock is held only to read
    /// rows and to apply, never while Git runs. `hints` of `None` means every repository.
    pub fn pass(
        &self,
        reg: &Mutex<Registry>,
        hints: Option<&[Hint]>,
    ) -> Result<PassReport, RegistryError> {
        let targets = {
            let r = lock(reg);
            let ids = match hints {
                Some(h) => Some(resolve_hints(&r, h)?),
                None => None,
            };
            targets(&r, ids.as_deref())?
        };
        let mut report = PassReport::default();
        for (repo, rows) in targets {
            let plan = self.plan(repo, rows);
            let mut r = lock(reg);
            report.repos.push(self.commit(&mut r, plan)?);
        }
        Ok(report)
    }

    /// Observe one repository. Runs Git; call it without holding a shared registry lock.
    #[allow(dead_code)] // See `reconcile_all`.
    pub fn plan_repo(&self, reg: &Registry, id: &RepoId) -> Result<Option<Plan>, RegistryError> {
        let Some(repo) = reg.repo(id)? else {
            return Ok(None);
        };
        let rows = reg.worktrees(id)?;
        Ok(Some(self.plan(repo, rows)))
    }

    /// Apply a plan, unless the registry changed under it.
    pub fn commit(&self, reg: &mut Registry, plan: Plan) -> Result<RepoOutcome, RegistryError> {
        let Plan {
            repo,
            row_ids,
            facts,
            mut outcome,
        } = plan;
        let current = reg.repo(&repo.id)?;
        let same_repo = current
            .as_ref()
            .is_some_and(|c| c.common_dir == repo.common_dir);
        let same_rows = same_repo && {
            let now: HashSet<String> = reg
                .worktrees(&repo.id)?
                .into_iter()
                .map(|w| w.id.as_str().to_owned())
                .collect();
            now == row_ids
        };
        if !same_rows {
            outcome.raced = true;
            outcome.applied = None;
            return Ok(outcome);
        }
        let defaults = RebuildDefaults {
            backend: repo.backend.clone(),
        };
        outcome.applied = Some(reg.apply_facts(&GitFacts { repos: vec![facts] }, &defaults)?);
        Ok(outcome)
    }

    // ---- observation ------------------------------------------------------

    /// Observe one repository from its stored record and rows. Read-only on Git and disk.
    fn plan(&self, repo: RepoRecord, rows: Vec<WorktreeRecord>) -> Plan {
        let row_ids = rows.iter().map(|w| w.id.as_str().to_owned()).collect();
        let (availability, listing) = match repo_reach(&repo) {
            Reach::Present => match self.list(&repo) {
                Ok(l) => (Availability::Available, Ok(l)),
                Err(why) => (Availability::Unknown, Err(why)),
            },
            Reach::Gone => (
                Availability::Moved,
                Err("repository directory is gone from a mounted volume".to_owned()),
            ),
            Reach::VolumeOffline => (
                Availability::VolumeOffline,
                Err("repository volume is not mounted".to_owned()),
            ),
        };
        let mut outcome = RepoOutcome {
            repo: repo.id.clone(),
            availability,
            reason: None,
            worktrees: Vec::new(),
            removed: Vec::new(),
            applied: None,
            raced: false,
        };
        let (primary_path, wfacts) = match listing {
            Ok(listing) => {
                let wfacts = self.observe_listed(&repo, &rows, &listing, &mut outcome);
                let primary = listing
                    .entries
                    .first()
                    .map_or_else(|| repo.primary_path.clone(), |(w, _)| w.path.clone());
                (primary, wfacts)
            }
            Err(why) => {
                outcome.reason = Some(why);
                let wfacts = self.observe_degraded(&rows, availability, &mut outcome);
                (repo.primary_path.clone(), wfacts)
            }
        };
        let facts = RepoFacts {
            common_dir: repo.common_dir.clone(),
            primary_path,
            volume: repo.volume,
            availability,
            worktrees: wfacts,
        };
        Plan {
            repo,
            row_ids,
            facts,
            outcome,
        }
    }

    /// Git's answer with the admin id of every linked entry.
    fn list(&self, repo: &RepoRecord) -> Result<Listing, String> {
        let list = self
            .git
            .worktree_list(&repo.common_dir)
            .map_err(|e| format!("git worktree list failed: {e}"))?;
        if list.is_empty() {
            return Err("git listed no worktrees".to_owned());
        }
        let ids = admin_ids(&repo.common_dir);
        let mut entries = Vec::with_capacity(list.len());
        for (i, w) in list.into_iter().enumerate() {
            let admin = if i == 0 {
                None
            } else {
                let name = ids
                    .get(&w.path)
                    .or_else(|| ids.get(&canonical(&w.path)))
                    .ok_or_else(|| {
                        format!(
                            "no admin directory for listed worktree {}",
                            w.path.display()
                        )
                    })?;
                Some(name.clone())
            };
            head_of(&w)?;
            entries.push((w, admin));
        }
        Ok(Listing { entries })
    }

    fn observe_listed(
        &self,
        repo: &RepoRecord,
        rows: &[WorktreeRecord],
        listing: &Listing,
        out: &mut RepoOutcome,
    ) -> Vec<WorktreeFacts> {
        let unfinished = unfinished_creations(&repo.common_dir);
        let mut facts = Vec::new();
        let mut listed: HashSet<WorktreeId> = HashSet::new();
        for (w, admin) in &listing.entries {
            let presence = self.presence(&w.path, repo.volume);
            let id = derive_worktree_id(&repo.id, admin.as_deref().unwrap_or_default());
            out.worktrees.push(WorktreeObs {
                id: id.clone(),
                path: w.path.clone(),
                presence,
                origin: origin_of(&repo.common_dir, admin.as_deref(), &w.path, &unfinished),
                locked: w.locked.clone(),
                prunable: w.prunable.clone(),
                listed_by_git: true,
            });
            listed.insert(id);
            facts.push(WorktreeFacts {
                path: w.path.clone(),
                admin_id: admin.clone(),
                head: head_of(w).expect("checked in list"),
                presence,
            });
        }
        for row in rows.iter().filter(|r| !listed.contains(&r.id)) {
            let mut presence = self.presence(&row.path, repo.volume);
            // Dropping a row is the one irreversible thing reconcile does, so `Missing`
            // must be vouched for before it counts (see `vouches_for_missing`).
            if presence == Presence::Missing && !self.vouches_for_missing(&row.path, repo.volume) {
                presence = Presence::Unknown;
            }
            match presence {
                // The volume cannot be vouched for: Git's prune of a worktree whose
                // volume went away looks exactly like this (E13). Keep the record.
                Presence::Unknown | Presence::VolumeOffline => {
                    out.worktrees.push(WorktreeObs {
                        id: row.id.clone(),
                        path: row.path.clone(),
                        presence,
                        origin: Origin::Unknown,
                        locked: None,
                        prunable: None,
                        listed_by_git: false,
                    });
                    facts.push(row_facts(row, presence));
                }
                Presence::Present | Presence::Missing => out.removed.push(RemovedRow {
                    id: row.id.clone(),
                    path: row.path.clone(),
                    presence,
                }),
            }
        }
        facts
    }

    /// Git's listing is not authoritative: keep every row, set only the presence.
    fn observe_degraded(
        &self,
        rows: &[WorktreeRecord],
        availability: Availability,
        out: &mut RepoOutcome,
    ) -> Vec<WorktreeFacts> {
        let presence = if availability == Availability::VolumeOffline {
            Presence::VolumeOffline
        } else {
            Presence::Unknown
        };
        rows.iter()
            .map(|row| {
                out.worktrees.push(WorktreeObs {
                    id: row.id.clone(),
                    path: row.path.clone(),
                    presence,
                    origin: Origin::Unknown,
                    locked: None,
                    prunable: None,
                    listed_by_git: false,
                });
                row_facts(row, presence)
            })
            .collect()
    }

    /// Whether the worktree directory at `path` is there.
    ///
    /// - `Present`: a directory holding a `.git` entry.
    /// - `Missing`: the path is gone and the nearest directory that still exists is on
    ///   the volume the worktree was on, so the volume is mounted and the directory is
    ///   deleted. Also, when no device was remembered for the path, the path is gone from
    ///   a live parent directory (see [`parent_is_live`]) on another device: an online
    ///   volume that is not the repository's own.
    /// - `VolumeOffline`: the path is gone and what is left is on another device than
    ///   the worktree was seen on (an unmounted volume and its leftover mount point).
    /// - `Unknown`: anything else, including an unreadable path and a directory without
    ///   `.git` where the worktree was.
    pub fn presence(&self, path: &Path, repo_volume: VolumeId) -> Presence {
        match fs::metadata(path) {
            Ok(meta) => {
                if meta.is_dir() && fs::symlink_metadata(path.join(".git")).is_ok() {
                    lock(&self.seen_devices).insert(path.to_path_buf(), meta.dev());
                    Presence::Present
                } else {
                    Presence::Unknown
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let remembered = lock(&self.seen_devices).get(path).copied();
                let expected = remembered.unwrap_or(repo_volume.0);
                match nearest_existing_dev(path) {
                    Some(dev) if dev == expected => Presence::Missing,
                    // Another device and no memory of the path's own device: either an
                    // unmounted volume's leftover mount point or a mounted volume that is
                    // not the repository's own (a restart forgot the device, #289). A
                    // live parent tells them apart. A remembered device that no longer
                    // matches stays offline: something else may be mounted there now.
                    Some(_) if remembered.is_none() && parent_is_live(path) => Presence::Missing,
                    Some(_) => Presence::VolumeOffline,
                    None => Presence::Unknown,
                }
            }
            Err(_) => Presence::Unknown,
        }
    }

    /// Whether `Missing` for `path` is safe to act on by dropping a row. It is when this
    /// run saw the worktree on a device that is still the one the path resolves to (then
    /// the volume is mounted and the directory was deleted), or, with no such memory
    /// (after a restart), when the parent directory holds other entries on the
    /// repository's own device, or is itself a live directory on another device
    /// ([`parent_is_live`]: the root of a mounted volume, or one with entries). An empty
    /// parent that is not a mount root may be the mount point an unmounted volume leaves
    /// behind, which says nothing about the directory.
    fn vouches_for_missing(&self, path: &Path, repo_volume: VolumeId) -> bool {
        if lock(&self.seen_devices).contains_key(path) {
            return true;
        }
        let Some(parent) = path.parent() else {
            return false;
        };
        let same_device = fs::metadata(parent).is_ok_and(|m| m.dev() == repo_volume.0);
        let populated = fs::read_dir(parent).is_ok_and(|mut entries| entries.next().is_some());
        (same_device && populated) || parent_is_live(path)
    }

    // ---- loop -------------------------------------------------------------

    /// Run the reconcile loop on its own thread: a full pass every `interval`, and a
    /// pass limited to the hinted repositories whenever hints arrive (hints queued while
    /// a pass runs are merged into the next one). No pass runs at start; call
    /// [`Reconciler::pass`] once at startup if one is wanted. `on_pass` receives each
    /// report (the daemon turns it into events). The daemon itself runs
    /// [`Reconciler::spawn_watched`]; this one ignores a pass that could not run.
    #[cfg(test)]
    pub fn spawn(
        self: Arc<Self>,
        reg: Arc<Mutex<Registry>>,
        interval: Duration,
        on_pass: impl Fn(&PassReport) + Send + 'static,
    ) -> LoopHandle {
        self.spawn_watched(reg, interval, on_pass, |_| {})
    }

    /// [`Reconciler::spawn`] that also tells `on_error` when a pass could not run (the
    /// registry could not be read or written), so the daemon can say it is in trouble.
    pub fn spawn_watched(
        self: Arc<Self>,
        reg: Arc<Mutex<Registry>>,
        interval: Duration,
        on_pass: impl Fn(&PassReport) + Send + 'static,
        on_error: impl Fn(&RegistryError) + Send + 'static,
    ) -> LoopHandle {
        let (tx, rx) = mpsc::channel();
        let join = std::thread::spawn(move || {
            let mut due = Instant::now() + interval;
            loop {
                let wait = due.saturating_duration_since(Instant::now());
                // Tests: who is waiting for this round to finish (see `LoopHandle::tick`).
                #[cfg(test)]
                let mut waiting: Vec<mpsc::Sender<()>> = Vec::new();
                #[cfg(test)]
                let mut full = false;
                let hints = match rx.recv_timeout(wait) {
                    Err(RecvTimeoutError::Timeout) => {
                        due = Instant::now() + interval;
                        None
                    }
                    Err(RecvTimeoutError::Disconnected) | Ok(Msg::Stop) => return,
                    Ok(Msg::Hint(first)) => {
                        let mut hints = vec![first];
                        while let Ok(more) = rx.try_recv() {
                            match more {
                                Msg::Hint(h) => hints.push(h),
                                Msg::Stop => return,
                                #[cfg(test)]
                                Msg::Tick(done) => {
                                    full = true;
                                    waiting.push(done);
                                }
                                #[cfg(test)]
                                Msg::Sync(done) => waiting.push(done),
                            }
                        }
                        Some(hints)
                    }
                    // The interval elapsing, without the wait.
                    #[cfg(test)]
                    Ok(Msg::Tick(done)) => {
                        waiting.push(done);
                        None
                    }
                    // Nothing queued before this is still to be done.
                    #[cfg(test)]
                    Ok(Msg::Sync(done)) => {
                        let _ = done.send(());
                        continue;
                    }
                };
                #[cfg(test)]
                let hints = if full { None } else { hints };
                match self.pass(&reg, hints.as_deref()) {
                    Ok(report) => on_pass(&report),
                    Err(e) => {
                        eprintln!("tadpoled: reconcile: {e}");
                        on_error(&e);
                    }
                }
                #[cfg(test)]
                for done in waiting {
                    let _ = done.send(());
                }
            }
        });
        LoopHandle {
            tx,
            join: Mutex::new(Some(join)),
        }
    }
}

enum Msg {
    Hint(Hint),
    Stop,
    /// Tests: the interval has elapsed. A full pass runs now; the sender is told when it
    /// has ended (and its `on_pass` has run).
    #[cfg(test)]
    Tick(mpsc::Sender<()>),
    /// Tests: tell the sender once every message sent before this one has been handled.
    #[cfg(test)]
    Sync(mpsc::Sender<()>),
}

/// Control of a running reconcile loop. Dropping it stops the loop.
pub struct LoopHandle {
    tx: mpsc::Sender<Msg>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl LoopHandle {
    /// Suggest that something changed. Cheap, never blocks, never trusted.
    pub fn hint(&self, hint: Hint) {
        let _ = self.tx.send(Msg::Hint(hint));
    }

    /// Tests: make the interval elapse now, and return when that full pass is done. Hints
    /// sent earlier are handled first or in the same pass. With a long `interval` this is
    /// the only way the periodic pass runs, so a test needs no clock.
    #[cfg(test)]
    pub fn tick(&self) {
        let (done, wait) = mpsc::channel();
        self.tx.send(Msg::Tick(done)).expect("the loop is running");
        wait.recv().expect("the loop ended before the pass did");
    }

    /// Tests: return when every hint sent before this call has been acted on.
    #[cfg(test)]
    pub fn sync(&self) {
        let (done, wait) = mpsc::channel();
        self.tx.send(Msg::Sync(done)).expect("the loop is running");
        wait.recv().expect("the loop ended before it caught up");
    }

    /// Stop after the current pass and wait for the thread.
    #[cfg(test)] // Dropping the handle stops the loop; this names the intent.
    pub fn stop(self) {
        drop(self);
    }
}

impl Drop for LoopHandle {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
        if let Some(join) = lock(&self.join).take() {
            let _ = join.join();
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

struct Listing {
    /// Every entry Git listed, with the admin directory name of linked ones.
    entries: Vec<(Worktree, Option<String>)>,
}

/// Where a registered repository stands on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Present,
    /// The path is gone while its volume is mounted.
    Gone,
    /// The path is gone and what remains is on another device than the repository was.
    VolumeOffline,
}

fn repo_reach(repo: &RepoRecord) -> Reach {
    match fs::metadata(&repo.common_dir) {
        Ok(_) => Reach::Present,
        // Unreadable but there: let Git answer (it reports Unknown on failure).
        Err(e) if e.kind() != io::ErrorKind::NotFound => Reach::Present,
        Err(_) => match nearest_existing_dev(&repo.common_dir) {
            Some(dev) if dev == repo.volume.0 => Reach::Gone,
            _ => Reach::VolumeOffline,
        },
    }
}

/// Device of the nearest ancestor of `path` that exists and can be inspected.
/// Whether the directory `path` should be in exists and is evidence of an online volume:
/// it is the root of a mounted volume (its device differs from its own parent's), or it
/// holds entries. The empty mount point an unmounted volume leaves behind is neither: it
/// is a plain empty directory on its parent's device.
fn parent_is_live(path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    let Ok(meta) = fs::metadata(parent) else {
        return false;
    };
    if !meta.is_dir() {
        return false;
    }
    let mount_root = parent
        .parent()
        .and_then(|gp| fs::metadata(gp).ok())
        .is_some_and(|g| g.dev() != meta.dev());
    mount_root || fs::read_dir(parent).is_ok_and(|mut entries| entries.next().is_some())
}

fn nearest_existing_dev(path: &Path) -> Option<u64> {
    let mut dir = path.parent();
    while let Some(d) = dir {
        match fs::metadata(d) {
            Ok(meta) => return Some(meta.dev()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => dir = d.parent(),
            Err(_) => return None,
        }
    }
    None
}

fn targets(
    reg: &Registry,
    only: Option<&[RepoId]>,
) -> Result<Vec<(RepoRecord, Vec<WorktreeRecord>)>, RegistryError> {
    let mut out = Vec::new();
    for repo in reg.repos()? {
        if only.is_some_and(|ids| !ids.contains(&repo.id)) {
            continue;
        }
        let rows = reg.worktrees(&repo.id)?;
        out.push((repo, rows));
    }
    Ok(out)
}

/// The registered repositories `hints` point at, each once. A hint selects; it is not
/// believed.
fn resolve_hints(reg: &Registry, hints: &[Hint]) -> Result<Vec<RepoId>, RegistryError> {
    let repos = reg.repos()?;
    let mut ids: Vec<RepoId> = Vec::new();
    let mut add = |id: &RepoId| {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    };
    for hint in hints {
        match hint {
            Hint::Repo(id) => {
                if repos.iter().any(|r| &r.id == id) {
                    add(id);
                }
            }
            Hint::Path(p) => {
                let forms = [p.clone(), canonical(p)];
                let common = common_dir_named_by(p);
                for repo in &repos {
                    let rows = reg.worktrees(&repo.id)?;
                    let inside = |root: &Path| forms.iter().any(|f| f.starts_with(root));
                    if inside(&repo.common_dir)
                        || common.as_ref().is_some_and(|c| {
                            *c == repo.common_dir || canonical(c) == repo.common_dir
                        })
                        || inside(&repo.primary_path)
                        || rows.iter().any(|w| inside(&w.path))
                    {
                        add(&repo.id);
                    }
                }
            }
        }
    }
    Ok(ids)
}

/// The Git common directory a path says it belongs to, from the nearest `.git` entry at
/// or above it: a `.git` directory is the common directory; a `.git` file of a linked
/// worktree points at `<common>/worktrees/<id>`. Reads at most 4 KiB; the answer is only
/// ever compared with registered repositories.
fn common_dir_named_by(path: &Path) -> Option<PathBuf> {
    use std::io::Read;
    let mut dir = Some(path);
    while let Some(d) = dir {
        let dot_git = d.join(".git");
        match fs::symlink_metadata(&dot_git) {
            Ok(m) if m.is_dir() => return Some(dot_git),
            Ok(m) if m.is_file() => {
                let mut buf = Vec::new();
                fs::File::open(&dot_git)
                    .ok()?
                    .take(4096)
                    .read_to_end(&mut buf)
                    .ok()?;
                let text = buf.strip_prefix(b"gitdir: ")?;
                let text = text.strip_suffix(b"\n").unwrap_or(text);
                let admin = PathBuf::from(OsStr::from_bytes(text));
                return admin.parent()?.parent().map(Path::to_path_buf);
            }
            _ => dir = d.parent(),
        }
    }
    None
}

fn row_facts(row: &WorktreeRecord, presence: Presence) -> WorktreeFacts {
    WorktreeFacts {
        path: row.path.clone(),
        admin_id: (!row.admin_id.is_empty()).then(|| row.admin_id.clone()),
        head: row.head.clone(),
        presence,
    }
}

fn head_of(w: &Worktree) -> Result<Head, String> {
    match &w.head {
        WorktreeHead::Branch(r) => Ok(Head::Branch {
            name: r.strip_prefix("refs/heads/").unwrap_or(r).to_owned(),
            commit: w.head_commit.clone(),
        }),
        WorktreeHead::Detached => w
            .head_commit
            .clone()
            .map(Head::Detached)
            .ok_or_else(|| "detached worktree without a commit".to_owned()),
        WorktreeHead::Bare => Err("bare entry among worktrees".to_owned()),
    }
}

/// Admin directory name of every linked worktree, keyed by the worktree path Git
/// registered, read from Git's own `<common>/worktrees/<id>/gitdir` files.
fn admin_ids(common_dir: &Path) -> HashMap<PathBuf, String> {
    let mut map = HashMap::new();
    let Ok(entries) = fs::read_dir(common_dir.join("worktrees")) else {
        return map;
    };
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Ok(text) = fs::read(entry.path().join("gitdir")) else {
            continue;
        };
        let text = text.strip_suffix(b"\n").unwrap_or(&text);
        let gitfile = PathBuf::from(OsStr::from_bytes(text));
        if let Some(wt) = gitfile.parent() {
            map.insert(wt.to_path_buf(), name.clone());
            map.insert(canonical(wt), name);
        }
    }
    map
}

/// Worktree path (raw and canonical) to operation id, for creations the service has
/// registered and not finished: records under `<common>/tadpole/ops/` of kind
/// `create`. A record that does not parse is skipped here; the backend's own recovery
/// keeps it visible.
fn unfinished_creations(common_dir: &Path) -> HashMap<PathBuf, String> {
    let mut map = HashMap::new();
    let Ok(dir) = fs::read_dir(common_dir.join("tadpole/ops")) else {
        return map;
    };
    for entry in dir.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.starts_with(".tmp-") {
            continue;
        }
        let Ok(bytes) = fs::read(entry.path()) else {
            continue;
        };
        if let Some(wt) = create_record_worktree(&bytes) {
            map.insert(canonical(&wt), name.clone());
            map.insert(wt, name);
        }
    }
    map
}

/// The worktree of an operation record of kind `create`. The format is
/// `key NUL value NUL` pairs (see `tadpole_core::clone::journal`).
fn create_record_worktree(bytes: &[u8]) -> Option<PathBuf> {
    let body = bytes.strip_suffix(&[0])?;
    let mut fields = body.split(|b| *b == 0);
    let (mut worktree, mut kind) = (None, None);
    while let Some(key) = fields.next() {
        let value = fields.next()?;
        match key {
            b"worktree" => worktree = Some(PathBuf::from(OsStr::from_bytes(value))),
            b"kind" => kind = Some(value),
            _ => {}
        }
    }
    (kind == Some(b"create".as_slice()))
        .then_some(worktree)
        .flatten()
}

fn origin_of(
    common_dir: &Path,
    admin: Option<&str>,
    path: &Path,
    unfinished: &HashMap<PathBuf, String>,
) -> Origin {
    let Some(admin) = admin else {
        return Origin::Primary;
    };
    // A worktree made before the rename carries the old marker name; both count (R1 7.1).
    let marker =
        tadpole_core::clone::backend::existing_marker(&common_dir.join("worktrees").join(admin))
            .unwrap_or_else(|| {
                common_dir
                    .join("worktrees")
                    .join(admin)
                    .join(MANAGED_MARKER)
            });
    if let Ok(text) = fs::read(&marker) {
        let op = String::from_utf8_lossy(&text)
            .lines()
            .find_map(|l| l.strip_prefix("op=").map(str::to_owned))
            .unwrap_or_default();
        return Origin::Shim { op };
    }
    match unfinished
        .get(path)
        .or_else(|| unfinished.get(&canonical(path)))
    {
        Some(op) => Origin::Creating { op: op.clone() },
        None => Origin::FoundLater,
    }
}
