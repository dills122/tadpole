//! Enrollment, pause and resume (backlog item 2.3).
//!
//! [`Enroller`] turns a path the owner points at into one registry entry per repository,
//! using the Git inspector (`tadpole_core::git`) for facts and the registry (item 2.1)
//! for storage. It does not talk RPC: `repos.enroll`, `repos.pause` and `repos.resume`
//! call it from `server/repos.rs` (item 2.2b), which also writes the shim marker
//! (`crate::marker`). Errors are typed to map onto the schema's error kinds.
//!
//! - **One enrollment per repository.** Identity is the Git common directory. A folder,
//!   a subfolder or a linked checkout of the same repository all resolve to it; the
//!   second and later calls return [`EnrollOutcome::AlreadyEnrolled`] and change nothing.
//! - **A moved repository is flagged, not duplicated** (review focus 5). If the path
//!   does not match a registered repository but a registered one has vanished from its
//!   own, still-mounted volume and the evidence says it is the same repository, the old
//!   record is marked `Availability::Moved` and [`EnrollOutcome::MovedCandidate`] is
//!   returned. Nothing new is enrolled. The owner then calls `Enroller::confirm_move`
//!   (same id, settings and coverage) or removes the old entry first. Confirming a move
//!   is not exposed over RPC yet, so `confirm_move` is built for tests only. A
//!   repository on an unmounted volume is never called moved.
//! - **Pause** stops new enrollment and adoption only: it flips `Management::Paused` and
//!   touches nothing else. While paused, enrolling a path of that repository returns
//!   `AlreadyEnrolled` and adds no worktree row. `allows_new_work` (tests only for now)
//!   is the check for enrollment and adoption code.
//! - **Resume** reconciles the repository against Git and the disk, then enables it. If
//!   the volume is offline or the repository is gone, it changes nothing (a vanished
//!   path is only flagged `Moved`) and stays paused.
//!
//! Nothing here deletes, prunes or moves anything on disk, and no volume probe result
//! or missing path is ever read as "the worktree is gone".

use std::collections::HashMap;
use std::fmt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use tadpole_core::git::{Git, GitError, Worktree, WorktreeHead};
use tadpole_core::types::{
    BackendError, BackendId, Capability, CommitId, RepoId, Support, UnsupportedReason, VolumeId,
};

use crate::registry::{
    derive_repo_id, ApplyReport, Availability, GitFacts, Head, Management, Presence,
    RebuildDefaults, Registry, RegistryError, RepoFacts, RepoRecord, WorktreeFacts,
};

#[cfg(test)]
mod tests;

/// Probes whether a volume can host clone-backed worktrees. Defaults to the real probe.
pub type ProbeFn = Box<dyn Fn(&Path) -> Result<Capability, BackendError> + Send + Sync>;

// ---------------------------------------------------------------------------
// Results and errors
// ---------------------------------------------------------------------------

/// Why a registered repository looks like the one at a new path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveEvidence {
    /// A linked checkout registered for the old repository is listed by the repository
    /// at the new path. Git's own admin files tie them together.
    SharedWorktree(PathBuf),
    /// The old main checkout's HEAD commit exists in the new repository and the
    /// directory name is the same. Weaker; a false match only costs a confirmation.
    SameCommitAndName,
}

/// What [`Enroller::enroll`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnrollOutcome {
    /// A new repository entry was created, enabled.
    Enrolled {
        repo: RepoRecord,
        /// The path asked for when it was not the primary checkout itself.
        resolved_from: Option<PathBuf>,
    },
    /// The repository was already enrolled. Nothing changed.
    AlreadyEnrolled {
        repo: RepoRecord,
        resolved_from: Option<PathBuf>,
    },
    /// Not enrolled: a registered repository looks moved here. `existing` is its record,
    /// now flagged `Moved`.
    MovedCandidate {
        existing: RepoRecord,
        new_common_dir: PathBuf,
        new_primary_path: PathBuf,
        evidence: MoveEvidence,
    },
}

/// What [`Enroller::resume`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeOutcome {
    pub repo: RepoRecord,
    /// What the reconcile changed in the registry.
    pub report: ApplyReport,
}

/// Enrollment failure. Each variant maps to a schema error kind, or to `internal_error`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnrollError {
    /// `not_a_repository`: not inside a Git repository, a bare repository, or inside a
    /// Git directory.
    NotARepository {
        path: PathBuf,
    },
    /// `volume_unsupported`: the volume cannot host clones.
    VolumeUnsupported {
        volume: VolumeId,
        reason: UnsupportedReason,
    },
    /// The probe could not tell. Not enrolled; try again.
    VolumeUnknown {
        volume: VolumeId,
    },
    /// The probe could not examine the path at all.
    VolumeOffline,
    /// `repo_not_found`.
    RepoNotFound {
        repo: RepoId,
    },
    /// `volume_unavailable`: the repository's volume is offline. Nothing was changed.
    VolumeUnavailable {
        repo: RepoId,
        volume_uuid: Option<u128>,
        volume: VolumeId,
    },
    /// The repository's path is gone on a mounted volume. It is flagged `Moved`.
    Moved {
        repo: RepoId,
    },
    /// `Enroller::confirm_move` was called for a repository that is not flagged moved,
    /// or for a path that is not that repository.
    #[allow(dead_code)] // Built only by the test-only `confirm_move`; the server maps it.
    NotMoved {
        repo: RepoId,
    },
    /// Git could not be run or answered unexpectedly. Never file contents.
    Git(String),
    Registry(RegistryError),
}

impl fmt::Display for EnrollError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotARepository { path } => {
                write!(f, "not inside a Git repository: {}", path.display())
            }
            Self::VolumeUnsupported { volume, reason } => {
                write!(f, "volume {} cannot host clones: {reason:?}", volume.0)
            }
            Self::VolumeUnknown { volume } => write!(f, "volume {} could not be probed", volume.0),
            Self::VolumeOffline => f.write_str("volume offline or unreadable"),
            Self::RepoNotFound { repo } => write!(f, "unknown repository {repo}"),
            Self::VolumeUnavailable { repo, volume, .. } => {
                write!(f, "volume {} of repository {repo} is offline", volume.0)
            }
            Self::Moved { repo } => write!(f, "repository {repo} is no longer at its path"),
            Self::NotMoved { repo } => write!(f, "repository {repo} is not a confirmed move"),
            Self::Git(m) => write!(f, "git: {m}"),
            Self::Registry(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for EnrollError {}

impl From<RegistryError> for EnrollError {
    fn from(e: RegistryError) -> Self {
        Self::Registry(e)
    }
}

impl From<GitError> for EnrollError {
    fn from(e: GitError) -> Self {
        Self::Git(e.to_string())
    }
}

/// Enrollment and adoption are allowed only for an enabled repository that Git answered
/// for on the last observation.
#[cfg(test)]
pub fn allows_new_work(repo: &RepoRecord) -> bool {
    repo.management == Management::Enabled && repo.availability == Availability::Available
}

// ---------------------------------------------------------------------------
// Observation helpers
// ---------------------------------------------------------------------------

/// Where a registered repository stands on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reach {
    Present,
    /// The path is gone while its volume is mounted.
    Gone,
    /// The path is gone and the volume it was on is not what the path resolves to now.
    VolumeOffline,
}

/// Nearest existing ancestor's device, for telling a vanished directory on a mounted
/// volume from an unmounted volume.
pub(crate) fn reach(repo: &RepoRecord) -> Reach {
    if repo.common_dir.exists() {
        if let Some(known) = repo.volume_uuid {
            if crate::volume::probe(&repo.common_dir).is_some_and(|(_, uuid)| uuid != known) {
                return Reach::VolumeOffline;
            }
        }
        return Reach::Present;
    }
    let mut dir = repo.common_dir.parent();
    while let Some(d) = dir {
        if let Ok(meta) = std::fs::metadata(d) {
            return if repo.on_volume(d, meta.dev()) {
                Reach::Gone
            } else {
                Reach::VolumeOffline
            };
        }
        dir = d.parent();
    }
    Reach::VolumeOffline
}

pub(crate) fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// What Git says about the repository around a path.
struct Found {
    common_dir: PathBuf,
    primary_path: PathBuf,
    worktrees: Vec<Worktree>,
}

fn presence_of(path: &Path) -> Presence {
    if path.exists() {
        Presence::Present
    } else if path.parent().is_some_and(Path::exists) {
        Presence::Missing
    } else {
        // The parent is gone too: a deleted tree or an unmounted volume. Cannot tell.
        Presence::Unknown
    }
}

fn head_of(w: &Worktree) -> Result<Head, EnrollError> {
    match &w.head {
        WorktreeHead::Branch(r) => Ok(Head::Branch {
            name: r.strip_prefix("refs/heads/").unwrap_or(r).to_owned(),
            commit: w.head_commit.clone(),
        }),
        WorktreeHead::Detached => w
            .head_commit
            .clone()
            .map(Head::Detached)
            .ok_or_else(|| EnrollError::Git("detached worktree without a commit".into())),
        WorktreeHead::Bare => Err(EnrollError::Git("bare entry among worktrees".into())),
    }
}

/// Admin directory name of every linked worktree, keyed by the worktree path Git
/// registered. Read from Git's own `<common>/worktrees/<id>/gitdir` files.
fn admin_ids(common_dir: &Path) -> HashMap<PathBuf, String> {
    let mut map = HashMap::new();
    let Ok(entries) = std::fs::read_dir(common_dir.join("worktrees")) else {
        return map;
    };
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Ok(text) = std::fs::read(entry.path().join("gitdir")) else {
            continue;
        };
        use std::os::unix::ffi::OsStrExt;
        let text = text.strip_suffix(b"\n").unwrap_or(&text);
        let gitfile = PathBuf::from(std::ffi::OsStr::from_bytes(text));
        if let Some(wt) = gitfile.parent() {
            map.insert(wt.to_path_buf(), name.clone());
            map.insert(canonical(wt), name);
        }
    }
    map
}

fn facts_for(
    found: &Found,
    volume: VolumeId,
    volume_uuid: Option<u128>,
) -> Result<RepoFacts, EnrollError> {
    let ids = admin_ids(&found.common_dir);
    let mut worktrees = Vec::with_capacity(found.worktrees.len());
    for (i, w) in found.worktrees.iter().enumerate() {
        let admin_id = if i == 0 {
            None
        } else {
            let name = ids
                .get(&w.path)
                .or_else(|| ids.get(&canonical(&w.path)))
                .ok_or_else(|| {
                    EnrollError::Git(format!(
                        "no admin directory for worktree {}",
                        w.path.display()
                    ))
                })?;
            Some(name.clone())
        };
        worktrees.push(WorktreeFacts {
            path: w.path.clone(),
            admin_id,
            head: head_of(w)?,
            presence: presence_of(&w.path),
        });
    }
    Ok(RepoFacts {
        common_dir: found.common_dir.clone(),
        primary_path: found.primary_path.clone(),
        volume,
        volume_uuid,
        availability: Availability::Available,
        worktrees,
    })
}

/// An id for a repository at `common_dir` that no registered repository holds.
///
/// Normally `derive_repo_id(common_dir)`. A repository keeps its id when it moves, so a
/// different repository later created at the old location would derive the same id and
/// overwrite it. Then a counter is mixed into the hashed text until the id is free.
pub fn unused_repo_id(reg: &Registry, common_dir: &Path) -> Result<RepoId, EnrollError> {
    let base = derive_repo_id(common_dir);
    if reg.repo(&base)?.is_none() {
        return Ok(base);
    }
    for n in 2u32.. {
        use std::os::unix::ffi::OsStrExt;
        let mut salted = common_dir.as_os_str().as_bytes().to_vec();
        salted.extend_from_slice(format!("\0{n}").as_bytes());
        let id = derive_repo_id(Path::new(std::ffi::OsStr::from_bytes(&salted)));
        if reg.repo(&id)?.is_none() {
            return Ok(id);
        }
    }
    unreachable!("a free id exists")
}

// ---------------------------------------------------------------------------
// Enroller
// ---------------------------------------------------------------------------

/// Enrollment, pause and resume over a registry.
pub struct Enroller {
    git: Git,
    probe: ProbeFn,
    backend: BackendId,
    /// Epoch seconds "now", for the enrollment date. Replaced in tests.
    clock: ClockFn,
}

type ClockFn = Box<dyn Fn() -> i64 + Send + Sync>;

#[cfg(not(test))]
fn system_clock() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

/// In unit tests every enrollment is dated the epoch unless a test sets a clock
/// ([`Enroller::with_clock`]): a fixture that makes worktrees just before it enrolls them
/// would otherwise flip on a second boundary, because those worktrees now predate the
/// repository's cutoff.
#[cfg(test)]
fn system_clock() -> i64 {
    0
}

impl Enroller {
    /// Uses the real volume probe and the clone backend.
    pub fn new(git: Git) -> Self {
        Self::with_probe(git, Box::new(tadpole_core::clone::probe::probe))
    }

    /// Like [`Enroller::new`] with a chosen probe, for tests and other backends.
    pub fn with_probe(git: Git, probe: ProbeFn) -> Self {
        Self {
            git,
            probe,
            backend: BackendId::new("clone"),
            clock: Box::new(system_clock),
        }
    }

    /// Use `clock` (epoch seconds) for the enrollment date.
    #[cfg(test)]
    pub fn with_clock(mut self, clock: ClockFn) -> Self {
        self.clock = clock;
        self
    }

    fn defaults(&self) -> RebuildDefaults {
        RebuildDefaults {
            backend: self.backend.clone(),
        }
    }

    /// The volume `common_dir` lives on, if it can host clones. Used by enrollment and by
    /// a confirmed move, so a repository that moved to another volume is judged (and
    /// recorded) on the volume it is on now.
    fn probe_volume(&self, common_dir: &Path) -> Result<(VolumeId, Option<u128>), EnrollError> {
        let cap = (self.probe)(common_dir).map_err(|e| match e {
            BackendError::VolumeOffline => EnrollError::VolumeOffline,
            other => EnrollError::Git(other.to_string()),
        })?;
        match cap.support {
            Support::Supported => {
                let uuid = crate::volume::probe(common_dir)
                    .filter(|(dev, _)| *dev == cap.volume)
                    .map(|(_, uuid)| uuid);
                Ok((cap.volume, uuid))
            }
            Support::Unsupported(reason) => Err(EnrollError::VolumeUnsupported {
                volume: cap.volume,
                reason,
            }),
            Support::Unknown => Err(EnrollError::VolumeUnknown { volume: cap.volume }),
        }
    }

    /// Ask Git which repository `path` belongs to. Read-only.
    fn resolve(&self, path: &Path) -> Result<Found, EnrollError> {
        let not_a_repo = || EnrollError::NotARepository {
            path: path.to_path_buf(),
        };
        if !path.is_dir() {
            return Err(not_a_repo());
        }
        let paths = match self.git.repo_paths(path) {
            Ok(p) => p,
            Err(GitError::Failed {
                code: Some(128),
                ref stderr,
                ..
            }) if stderr.contains("not a git repository") => return Err(not_a_repo()),
            Err(e) => return Err(e.into()),
        };
        if paths.is_bare || paths.toplevel.is_none() {
            return Err(not_a_repo());
        }
        let worktrees = self.git.worktree_list(path)?;
        let primary = worktrees.first().ok_or_else(not_a_repo)?;
        if primary.head == WorktreeHead::Bare {
            return Err(not_a_repo());
        }
        Ok(Found {
            common_dir: canonical(&paths.common_dir),
            primary_path: primary.path.clone(),
            worktrees,
        })
    }

    /// Read a repository's worktrees from Git and the disk now and write what that shows
    /// (presence, then coverage) into the registry: the first pass, taken by the caller of
    /// [`Enroller::enroll`] so the repository is never `unknown` until the next timer. Same
    /// code as a reconcile pass; it changes nothing on disk.
    pub fn settle(&self, reg: &mut Registry, id: &RepoId) -> Result<(), RegistryError> {
        let reconciler = crate::reconcile::Reconciler::new(self.git.clone());
        if let Some(outcome) = reconciler.reconcile_repo(reg, id)? {
            let report = crate::reconcile::PassReport {
                repos: vec![outcome],
            };
            crate::coverage::apply_pass(reg, &report)?;
        }
        Ok(())
    }

    /// Enroll the repository `path` belongs to, once.
    pub fn enroll(&self, reg: &mut Registry, path: &Path) -> Result<EnrollOutcome, EnrollError> {
        let found = self.resolve(path)?;
        let resolved_from =
            (canonical(path) != canonical(&found.primary_path)).then(|| path.to_path_buf());
        let repos = reg.repos()?;

        if let Some(repo) = repos.iter().find(|r| r.common_dir == found.common_dir) {
            return Ok(EnrollOutcome::AlreadyEnrolled {
                repo: repo.clone(),
                resolved_from,
            });
        }

        if let Some((old, evidence)) = self.find_moved(reg, &repos, &found)? {
            let mut flagged = old.clone();
            flagged.availability = Availability::Moved;
            if flagged != old {
                reg.upsert_repo(&flagged)?;
            }
            return Ok(EnrollOutcome::MovedCandidate {
                existing: flagged,
                new_common_dir: found.common_dir,
                new_primary_path: found.primary_path,
                evidence,
            });
        }

        let (volume, volume_uuid) = self.probe_volume(&found.common_dir)?;
        let facts = facts_for(&found, volume, volume_uuid)?;
        // Create the entry under an id nothing else holds, then mirror the worktrees.
        // Starting `Paused` means a half-finished enrollment never adopts anything.
        let id = unused_repo_id(reg, &found.common_dir)?;
        reg.upsert_repo(&RepoRecord {
            id: id.clone(),
            display_name: found
                .primary_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            common_dir: found.common_dir.clone(),
            primary_path: found.primary_path.clone(),
            volume,
            volume_uuid,
            backend: self.backend.clone(),
            management: Management::Paused,
            availability: Availability::Available,
        })?;
        reg.apply_facts(&GitFacts { repos: vec![facts] }, &self.defaults())?;
        reg.set_management(&id, Management::Enabled)?;
        // "Managed since": the first enrollment of this repository. A release deletes the
        // row, so enrolling the same repository again starts a new date; pause, resume and
        // a repeated enroll leave it alone. Worktrees older than this are not Tadpole's.
        reg.set_enrolled_at_once(&id, (self.clock)())?;
        let repo = reg
            .repo(&id)?
            .ok_or(EnrollError::RepoNotFound { repo: id })?;
        Ok(EnrollOutcome::Enrolled {
            repo,
            resolved_from,
        })
    }

    /// A registered repository that vanished from a mounted volume and matches `found`.
    fn find_moved(
        &self,
        reg: &Registry,
        repos: &[RepoRecord],
        found: &Found,
    ) -> Result<Option<(RepoRecord, MoveEvidence)>, EnrollError> {
        for old in repos {
            if reach(old) != Reach::Gone {
                continue;
            }
            let rows = reg.worktrees(&old.id)?;
            let shared = rows
                .iter()
                .filter(|w| !w.admin_id.is_empty())
                .find(|w| found.worktrees.iter().any(|f| f.path == w.path));
            if let Some(w) = shared {
                return Ok(Some((
                    old.clone(),
                    MoveEvidence::SharedWorktree(w.path.clone()),
                )));
            }
            let same_name = old.primary_path.file_name() == found.primary_path.file_name();
            let old_head: Option<CommitId> =
                rows.iter()
                    .find(|w| w.admin_id.is_empty())
                    .and_then(|w| match &w.head {
                        Head::Branch { commit, .. } => commit.clone(),
                        Head::Detached(c) => Some(c.clone()),
                    });
            if same_name {
                if let Some(commit) = old_head {
                    let known = self.git.rev_parse(&found.primary_path, commit.as_str())?;
                    if known.is_some() {
                        return Ok(Some((old.clone(), MoveEvidence::SameCommitAndName)));
                    }
                }
            }
        }
        Ok(None)
    }

    /// Accept that the repository flagged `Moved` now lives at `new_path`. Keeps its id,
    /// settings, coverage and journal; refreshes paths and worktrees from Git.
    #[cfg(test)]
    pub fn confirm_move(
        &self,
        reg: &mut Registry,
        id: &RepoId,
        new_path: &Path,
    ) -> Result<RepoRecord, EnrollError> {
        let old = reg
            .repo(id)?
            .ok_or_else(|| EnrollError::RepoNotFound { repo: id.clone() })?;
        let not_moved = || EnrollError::NotMoved { repo: id.clone() };
        if old.availability != Availability::Moved {
            return Err(not_moved());
        }
        let found = self.resolve(new_path)?;
        let repos = reg.repos()?;
        if repos.iter().any(|r| r.common_dir == found.common_dir) {
            return Err(not_moved());
        }
        // The path must be the repository the evidence pointed at.
        match self.find_moved(reg, std::slice::from_ref(&old), &found)? {
            Some(_) => {}
            None => return Err(not_moved()),
        }
        // The new location may be on another volume: judge it, and record it, as enroll does.
        let (volume, volume_uuid) = self.probe_volume(&found.common_dir)?;
        let facts = facts_for(&found, volume, volume_uuid)?;
        reg.move_repo(id, &found.common_dir, &found.primary_path)?;
        reg.apply_facts(&GitFacts { repos: vec![facts] }, &self.defaults())?;
        reg.repo(id)?
            .ok_or_else(|| EnrollError::RepoNotFound { repo: id.clone() })
    }

    /// Stop new enrollment and adoption for a repository. Changes the management flag and
    /// nothing else. Idempotent.
    pub fn pause(&self, reg: &mut Registry, id: &RepoId) -> Result<RepoRecord, EnrollError> {
        match reg.set_management(id, Management::Paused) {
            Ok(()) => {}
            Err(RegistryError::NotFound(_)) => {
                return Err(EnrollError::RepoNotFound { repo: id.clone() })
            }
            Err(e) => return Err(e.into()),
        }
        reg.repo(id)?
            .ok_or_else(|| EnrollError::RepoNotFound { repo: id.clone() })
    }

    /// Reconcile a repository against Git and the disk, then enable it.
    ///
    /// Read first, write second: if the volume is offline or the repository's path is
    /// gone, nothing changes (a vanished path is flagged `Moved`, the repository stays
    /// paused). The reconcile is the same idempotent mirror the registry uses for a
    /// rebuild; coverage, activity and settings are kept.
    pub fn resume(&self, reg: &mut Registry, id: &RepoId) -> Result<ResumeOutcome, EnrollError> {
        let repo = reg
            .repo(id)?
            .ok_or_else(|| EnrollError::RepoNotFound { repo: id.clone() })?;
        match reach(&repo) {
            Reach::Present => {}
            Reach::VolumeOffline => {
                return Err(EnrollError::VolumeUnavailable {
                    repo: id.clone(),
                    volume: repo.volume,
                    volume_uuid: repo.volume_uuid,
                })
            }
            Reach::Gone => {
                if repo.availability != Availability::Moved {
                    let mut flagged = repo.clone();
                    flagged.availability = Availability::Moved;
                    reg.upsert_repo(&flagged)?;
                }
                return Err(EnrollError::Moved { repo: id.clone() });
            }
        }
        let worktrees = self.git.worktree_list(&repo.common_dir)?;
        let primary = worktrees
            .first()
            .ok_or_else(|| EnrollError::Moved { repo: id.clone() })?;
        let found = Found {
            common_dir: repo.common_dir.clone(),
            primary_path: primary.path.clone(),
            worktrees,
        };
        let (dev, uuid) = crate::volume::probe(&found.common_dir)
            .map_or((repo.volume, repo.volume_uuid), |(dev, id)| (dev, Some(id)));
        if repo.volume_uuid.is_some() && repo.volume_uuid != uuid {
            return Err(EnrollError::VolumeUnavailable {
                repo: id.clone(),
                volume: repo.volume,
                volume_uuid: repo.volume_uuid,
            });
        }
        let facts = facts_for(&found, dev, uuid)?;
        let report = reg.apply_facts(&GitFacts { repos: vec![facts] }, &self.defaults())?;
        reg.set_management(id, Management::Enabled)?;
        let repo = reg
            .repo(id)?
            .ok_or_else(|| EnrollError::RepoNotFound { repo: id.clone() })?;
        Ok(ResumeOutcome { repo, report })
    }
}
