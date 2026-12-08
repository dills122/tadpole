//! Registry and journal store (backlog item 2.1).
//!
//! One SQLite database in WAL mode holds the repositories, worktrees, pending
//! adoptions, the operation journal, settings with per-repository overrides and
//! counters. The caller supplies the database path.
//!
//! **Git stays authoritative.** Repository identity, worktree paths, admin ids, HEAD and
//! presence are facts the registry mirrors, and [`Registry::apply_facts`] /
//! [`Registry::rebuild_from`] recreate them from a [`GitFacts`] observation. State only
//! the owner or the service knows (paused or enabled, backend, coverage, last activity,
//! pending adoptions, settings, counters, journal) cannot come from Git. After a
//! rebuild it is back at a conservative default: repositories `Paused`, coverage
//! `Unknown`, nothing journaled. Reconcile (item 2.4) re-observes the rest.
//!
//! The journal stores the frozen `JournalEntry { op_id, step, state }` shape: ids and
//! step names, never file contents. [`Registry`] implements `JournalReader`.
//!
//! Writes that touch several rows run in one transaction. Nothing here deletes data on
//! disk, and no method prunes a worktree because a path is missing.

mod facts;
mod schema;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use treepool_core::backend::JournalReader;
use treepool_core::types::{
    BackendError, BackendId, CommitId, Coverage, JournalEntry, JournalState, OpId, PendingReason,
    RepoId, VolumeId,
};

// `RepoFacts` and `WorktreeFacts` are the types item 2.4 builds; only tests use them here.
#[allow(unused_imports)]
pub use facts::{GitFacts, GitFactsSource, RepoFacts, WorktreeFacts};

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Registry failure. Messages hold ids, paths Git shows and numbers, never file contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryError {
    /// SQLite reported an error.
    Sqlite(String),
    /// The database was written by a newer build. Refused, never downgraded.
    SchemaTooNew { found: u32, supported: u32 },
    /// A stored value is not one this build can read.
    Corrupt(String),
    /// The id or key named does not exist.
    NotFound(String),
    /// The write would break a uniqueness rule.
    Conflict(String),
    /// The input is not acceptable, for example an empty journal id.
    Invalid(String),
    /// A [`GitFactsSource`] could not observe Git.
    Facts(String),
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(m) => write!(f, "registry database error: {m}"),
            Self::SchemaTooNew { found, supported } => write!(
                f,
                "registry schema {found} is newer than this build supports ({supported})"
            ),
            Self::Corrupt(m) => write!(f, "registry value unreadable: {m}"),
            Self::NotFound(m) => write!(f, "not found in registry: {m}"),
            Self::Conflict(m) => write!(f, "registry conflict: {m}"),
            Self::Invalid(m) => write!(f, "invalid registry input: {m}"),
            Self::Facts(m) => write!(f, "could not observe git: {m}"),
        }
    }
}

impl std::error::Error for RegistryError {}

impl From<rusqlite::Error> for RegistryError {
    fn from(e: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode::ConstraintViolation;
        match &e {
            rusqlite::Error::SqliteFailure(err, _) if err.code == ConstraintViolation => {
                Self::Conflict(e.to_string())
            }
            _ => Self::Sqlite(e.to_string()),
        }
    }
}

type Result<T> = std::result::Result<T, RegistryError>;

// ---------------------------------------------------------------------------
// Records
// ---------------------------------------------------------------------------

macro_rules! text_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($variant),+ }

        impl $name {
            fn as_text(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }

            fn from_text(text: &str) -> Result<Self> {
                match text {
                    $($text => Ok(Self::$variant),)+
                    other => Err(RegistryError::Corrupt(format!(
                        "unknown {} {other:?}", stringify!($name)
                    ))),
                }
            }
        }
    };
}

text_enum! {
    /// Whether the service enrolls and adopts new worktrees of a repository.
    Management { Enabled => "enabled", Paused => "paused" }
}
text_enum! {
    /// Whether Git answered for a repository on the last observation.
    Availability {
        Available => "available",
        Moved => "moved",
        VolumeOffline => "volume_offline",
        Unknown => "unknown",
    }
}
text_enum! {
    /// Whether a worktree directory was found. `Missing` is a flag, never a deletion cue.
    Presence {
        Present => "present",
        Missing => "missing",
        VolumeOffline => "volume_offline",
        Unknown => "unknown",
    }
}

/// Opaque worktree id, `wt_` plus hex. Derived from the repository and admin id.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WorktreeId(String);

impl WorktreeId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for WorktreeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a worktree's HEAD points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Head {
    /// On a branch. `commit` is `None` for an unborn branch.
    Branch {
        name: String,
        commit: Option<CommitId>,
    },
    Detached(CommitId),
}

/// An enrolled repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoRecord {
    pub id: RepoId,
    pub display_name: String,
    pub common_dir: PathBuf,
    pub primary_path: PathBuf,
    pub volume: VolumeId,
    pub backend: BackendId,
    pub management: Management,
    pub availability: Availability,
}

/// One worktree of an enrolled repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeRecord {
    pub id: WorktreeId,
    pub repo: RepoId,
    pub path: PathBuf,
    /// Admin directory name; empty for the primary checkout.
    pub admin_id: String,
    pub head: Head,
    pub backend: BackendId,
    pub coverage: Coverage,
    pub presence: Presence,
    /// Last observed activity, seconds since the Unix epoch. The registry has no clock.
    pub last_activity: Option<i64>,
}

/// A worktree seen but not yet adopted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingAdoption {
    pub repo: RepoId,
    pub path: PathBuf,
    pub reason: PendingReason,
    pub op_id: Option<OpId>,
}

/// A setting resolved for a repository: the repository override wins over the app value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSetting {
    pub effective: Option<Value>,
    pub app_default: Option<Value>,
    pub repo_override: Option<Value>,
}

/// A per-repository part of a [`SettingsChange`]: `Some(value)` sets an override,
/// `None` clears it so the app value applies again.
#[derive(Debug, Clone, PartialEq)]
pub struct RepoSettingsChange {
    pub repo: RepoId,
    pub changes: Vec<(String, Option<Value>)>,
}

/// Several settings written together by [`Registry::apply_settings`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SettingsChange {
    /// App-level values to set.
    pub app: Vec<(String, Value)>,
    pub repo: Option<RepoSettingsChange>,
}

/// Everything in the registry that lives in the Git-derived tables, owner state included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub repos: Vec<RepoRecord>,
    pub worktrees: Vec<WorktreeRecord>,
}

/// Only the columns [`GitFacts`] can supply. Two registries with equal `GitView`s agree
/// on everything Git and the disk can tell; the rest is owner state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitView {
    pub repos: Vec<GitRepoView>,
    pub worktrees: Vec<GitWorktreeView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitRepoView {
    pub id: RepoId,
    pub common_dir: PathBuf,
    pub primary_path: PathBuf,
    pub volume: VolumeId,
    pub availability: Availability,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitWorktreeView {
    pub id: WorktreeId,
    pub repo: RepoId,
    pub path: PathBuf,
    pub admin_id: String,
    pub head: Head,
    pub presence: Presence,
}

/// Defaults for rows [`Registry::apply_facts`] creates because Git showed something the
/// registry never enrolled (the rebuild case).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RebuildDefaults {
    pub backend: BackendId,
}

/// What [`Registry::apply_facts`] changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ApplyReport {
    pub repos_added: usize,
    pub repos_updated: usize,
    pub worktrees_added: usize,
    pub worktrees_updated: usize,
    pub worktrees_removed: usize,
}

// ---------------------------------------------------------------------------
// Ids
// ---------------------------------------------------------------------------

/// 128-bit FNV-1a as 32 hex digits. A stable, dependency-free identity hash: ids are
/// names, not secrets, and the inputs are not adversarial.
fn hash_hex(parts: &[&[u8]]) -> String {
    const OFFSET: u128 = 0x6c62272e07bb014262b821756295c58d;
    const PRIME: u128 = 0x0000000001000000000000000000013b;
    let mut h = OFFSET;
    for part in parts {
        for byte in part.iter().chain(std::iter::once(&0u8)) {
            h ^= u128::from(*byte);
            h = h.wrapping_mul(PRIME);
        }
    }
    format!("{h:032x}")
}

/// Repository id from the absolute Git common directory: `repo_` plus hex. Derived once
/// at enrollment. A later move keeps the stored id (see [`Registry::move_repo`]).
pub fn derive_repo_id(common_dir: &Path) -> RepoId {
    RepoId::new(format!(
        "repo_{}",
        hash_hex(&[common_dir.as_os_str().as_bytes()])
    ))
}

/// Worktree id from its repository and admin id: `wt_` plus hex. The primary checkout
/// uses the empty admin id.
pub fn derive_worktree_id(repo: &RepoId, admin_id: &str) -> WorktreeId {
    WorktreeId::new(format!(
        "wt_{}",
        hash_hex(&[repo.as_str().as_bytes(), admin_id.as_bytes()])
    ))
}

fn display_name_for(primary_path: &Path) -> String {
    primary_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| primary_path.to_string_lossy().into_owned())
}

// ---------------------------------------------------------------------------
// Storage encodings
// ---------------------------------------------------------------------------

fn path_blob(p: &Path) -> &[u8] {
    p.as_os_str().as_bytes()
}

fn blob_path(b: Vec<u8>) -> PathBuf {
    PathBuf::from(OsString::from_vec(b))
}

fn volume_to_sql(v: VolumeId) -> i64 {
    v.0 as i64
}

fn volume_from_sql(v: i64) -> VolumeId {
    VolumeId(v as u64)
}

fn pending_reason_text(r: PendingReason) -> &'static str {
    match r {
        PendingReason::WriterActive => "writer_active",
        PendingReason::Settling => "settling",
        PendingReason::IdleUnknown => "idle_unknown",
        PendingReason::OperationInProgress => "operation_in_progress",
    }
}

fn pending_reason_from(text: &str) -> Result<PendingReason> {
    Ok(match text {
        "writer_active" => PendingReason::WriterActive,
        "settling" => PendingReason::Settling,
        "idle_unknown" => PendingReason::IdleUnknown,
        "operation_in_progress" => PendingReason::OperationInProgress,
        other => return Err(RegistryError::Corrupt(format!("pending reason {other:?}"))),
    })
}

fn coverage_to_sql(c: Coverage) -> (&'static str, Option<&'static str>) {
    match c {
        Coverage::Managed => ("managed", None),
        Coverage::Pending { reason } => ("pending", Some(pending_reason_text(reason))),
        Coverage::Missed => ("missed", None),
        Coverage::Unmanaged => ("unmanaged", None),
        Coverage::Unknown => ("unknown", None),
    }
}

fn coverage_from_sql(state: &str, reason: Option<&str>) -> Result<Coverage> {
    Ok(match (state, reason) {
        ("managed", None) => Coverage::Managed,
        ("pending", Some(r)) => Coverage::Pending {
            reason: pending_reason_from(r)?,
        },
        ("missed", None) => Coverage::Missed,
        ("unmanaged", None) => Coverage::Unmanaged,
        ("unknown", None) => Coverage::Unknown,
        _ => return Err(RegistryError::Corrupt(format!("coverage {state:?}"))),
    })
}

fn head_to_sql(h: &Head) -> (&'static str, Option<&str>, Option<&str>) {
    match h {
        Head::Branch { name, commit } => (
            "branch",
            Some(name.as_str()),
            commit.as_ref().map(CommitId::as_str),
        ),
        Head::Detached(c) => ("detached", None, Some(c.as_str())),
    }
}

fn head_from_sql(kind: &str, name: Option<String>, commit: Option<String>) -> Result<Head> {
    match (kind, name, commit) {
        ("branch", Some(name), commit) => Ok(Head::Branch {
            name,
            commit: commit.map(CommitId::new),
        }),
        ("detached", None, Some(c)) => Ok(Head::Detached(CommitId::new(c))),
        _ => Err(RegistryError::Corrupt(format!("head kind {kind:?}"))),
    }
}

fn journal_state_text(s: JournalState) -> &'static str {
    match s {
        JournalState::Intent => "intent",
        JournalState::Done => "done",
        JournalState::Undone => "undone",
    }
}

fn journal_state_from(text: &str) -> Result<JournalState> {
    Ok(match text {
        "intent" => JournalState::Intent,
        "done" => JournalState::Done,
        "undone" => JournalState::Undone,
        other => return Err(RegistryError::Corrupt(format!("journal state {other:?}"))),
    })
}

const REPO_COLUMNS: &str =
    "repo_id, common_dir, primary_path, display_name, volume_id, backend, management, availability";

fn repo_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<RepoRecord>> {
    let id: String = row.get(0)?;
    let common_dir: Vec<u8> = row.get(1)?;
    let primary_path: Vec<u8> = row.get(2)?;
    let display_name: String = row.get(3)?;
    let volume: i64 = row.get(4)?;
    let backend: String = row.get(5)?;
    let management: String = row.get(6)?;
    let availability: String = row.get(7)?;
    Ok((|| {
        Ok(RepoRecord {
            id: RepoId::new(id),
            display_name,
            common_dir: blob_path(common_dir),
            primary_path: blob_path(primary_path),
            volume: volume_from_sql(volume),
            backend: BackendId::new(backend),
            management: Management::from_text(&management)?,
            availability: Availability::from_text(&availability)?,
        })
    })())
}

const WORKTREE_COLUMNS: &str = "worktree_id, repo_id, path, admin_id, head_kind, head_ref, \
     head_commit, backend, coverage, coverage_reason, presence, last_activity";

fn worktree_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<WorktreeRecord>> {
    let id: String = row.get(0)?;
    let repo: String = row.get(1)?;
    let path: Vec<u8> = row.get(2)?;
    let admin_id: String = row.get(3)?;
    let head_kind: String = row.get(4)?;
    let head_ref: Option<String> = row.get(5)?;
    let head_commit: Option<String> = row.get(6)?;
    let backend: String = row.get(7)?;
    let coverage: String = row.get(8)?;
    let reason: Option<String> = row.get(9)?;
    let presence: String = row.get(10)?;
    let last_activity: Option<i64> = row.get(11)?;
    Ok((|| {
        Ok(WorktreeRecord {
            id: WorktreeId::new(id),
            repo: RepoId::new(repo),
            path: blob_path(path),
            admin_id,
            head: head_from_sql(&head_kind, head_ref, head_commit)?,
            backend: BackendId::new(backend),
            coverage: coverage_from_sql(&coverage, reason.as_deref())?,
            presence: Presence::from_text(&presence)?,
            last_activity,
        })
    })())
}

fn collect<T>(rows: impl Iterator<Item = rusqlite::Result<Result<T>>>) -> Result<Vec<T>> {
    rows.map(|r| r?).collect()
}

// ---------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------

/// The registry and journal store. Single connection; the daemon wraps it in a lock.
#[derive(Debug)]
pub struct Registry {
    conn: Connection,
}

/// `app_setting` key of the install date. Not one of the user-facing settings.
const INSTALLED_AT_KEY: &str = "internal.installed_at";

impl Registry {
    /// Open or create the database at `path` and migrate it to the newest schema.
    /// Refuses a database from a newer build with [`RegistryError::SchemaTooNew`].
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        schema::configure(&conn)?;
        schema::migrate_up(&conn, &schema::MIGRATIONS, schema::LATEST)?;
        Ok(Self { conn })
    }

    /// Schema version stored in the database.
    pub fn schema_version(&self) -> Result<u32> {
        schema::user_version(&self.conn)
    }

    /// Migrate to the newest schema.
    pub fn migrate_up(&mut self) -> Result<()> {
        schema::migrate_up(&self.conn, &schema::MIGRATIONS, schema::LATEST)
    }

    /// Roll the schema back to `target`. Drops the data of every table those steps
    /// created. For tests and manual repair, never an automatic path.
    pub fn migrate_down(&mut self, target: u32) -> Result<()> {
        schema::migrate_down(&self.conn, &schema::MIGRATIONS, target)
    }

    /// The SQLite journal mode in force, expected to be `wal`.
    pub fn journal_mode(&self) -> Result<String> {
        Ok(self
            .conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))?)
    }

    #[cfg(test)]
    fn pragma_int(&self, name: &str) -> Result<i64> {
        Ok(self
            .conn
            .query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))?)
    }

    #[cfg(test)]
    fn table_exists(&self, name: &str) -> Result<bool> {
        let n: i64 = self.conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    /// Forget a repository's enrollment date, so a test can pick one.
    #[cfg(test)]
    pub(crate) fn clear_enrolled_at_for_test(&mut self, id: &RepoId) {
        self.conn
            .execute(
                "UPDATE repository SET enrolled_at = NULL WHERE repo_id = ?1",
                [id.as_str()],
            )
            .expect("clear enrolled_at");
    }

    #[cfg(test)]
    fn break_journal_for_test(&self) {
        self.conn
            .execute_batch("DROP TABLE journal")
            .expect("drop journal");
    }

    // ---- repositories -----------------------------------------------------

    /// Insert or replace a repository by id. A different id claiming the same common
    /// directory is a [`RegistryError::Conflict`].
    pub fn upsert_repo(&mut self, repo: &RepoRecord) -> Result<()> {
        upsert_repo(&self.conn, repo)
    }

    pub fn repo(&self, id: &RepoId) -> Result<Option<RepoRecord>> {
        let sql = format!("SELECT {REPO_COLUMNS} FROM repository WHERE repo_id = ?1");
        self.conn
            .query_row(&sql, [id.as_str()], repo_from_row)
            .optional()?
            .transpose()
    }

    /// All repositories, ordered by id.
    pub fn repos(&self) -> Result<Vec<RepoRecord>> {
        let sql = format!("SELECT {REPO_COLUMNS} FROM repository ORDER BY repo_id");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], repo_from_row)?;
        collect(rows)
    }

    pub fn set_management(&mut self, id: &RepoId, management: Management) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE repository SET management = ?2 WHERE repo_id = ?1",
            params![id.as_str(), management.as_text()],
        )?;
        require_one(n, || format!("repository {id}"))
    }

    /// Record that a repository now lives at a new path. The id and every dependent row
    /// stay: a moved repository is the same repository, not a duplicate.
    pub fn move_repo(&mut self, id: &RepoId, common_dir: &Path, primary_path: &Path) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE repository SET common_dir = ?2, primary_path = ?3 WHERE repo_id = ?1",
            params![id.as_str(), path_blob(common_dir), path_blob(primary_path)],
        )?;
        require_one(n, || format!("repository {id}"))
    }

    /// Remove a repository and its worktrees, pending adoptions and overrides. The
    /// journal stays: it records operations, not enrollment. Touches nothing on disk.
    pub fn remove_repo(&mut self, id: &RepoId) -> Result<()> {
        let n = self
            .conn
            .execute("DELETE FROM repository WHERE repo_id = ?1", [id.as_str()])?;
        require_one(n, || format!("repository {id}"))
    }

    // ---- worktrees --------------------------------------------------------

    /// Insert or replace a worktree by id. The repository must exist.
    pub fn upsert_worktree(&mut self, w: &WorktreeRecord) -> Result<()> {
        self.require_repo(&w.repo)?;
        upsert_worktree(&self.conn, w)
    }

    pub fn worktree(&self, id: &WorktreeId) -> Result<Option<WorktreeRecord>> {
        let sql = format!("SELECT {WORKTREE_COLUMNS} FROM worktree WHERE worktree_id = ?1");
        self.conn
            .query_row(&sql, [id.as_str()], worktree_from_row)
            .optional()?
            .transpose()
    }

    /// Worktrees of one repository, ordered by id.
    pub fn worktrees(&self, repo: &RepoId) -> Result<Vec<WorktreeRecord>> {
        let sql = format!(
            "SELECT {WORKTREE_COLUMNS} FROM worktree WHERE repo_id = ?1 ORDER BY worktree_id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([repo.as_str()], worktree_from_row)?;
        collect(rows)
    }

    pub fn set_coverage(&mut self, id: &WorktreeId, coverage: Coverage) -> Result<()> {
        let (state, reason) = coverage_to_sql(coverage);
        let n = self.conn.execute(
            "UPDATE worktree SET coverage = ?2, coverage_reason = ?3 WHERE worktree_id = ?1",
            params![id.as_str(), state, reason],
        )?;
        require_one(n, || format!("worktree {id}"))
    }

    pub fn set_last_activity(&mut self, id: &WorktreeId, at: Option<i64>) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE worktree SET last_activity = ?2 WHERE worktree_id = ?1",
            params![id.as_str(), at],
        )?;
        require_one(n, || format!("worktree {id}"))
    }

    // ---- pending adoption ---------------------------------------------------

    /// Record a worktree seen but not adopted. The same path again updates the row.
    pub fn add_pending_adoption(
        &mut self,
        repo: &RepoId,
        path: &Path,
        reason: PendingReason,
        op_id: Option<&OpId>,
    ) -> Result<()> {
        self.require_repo(repo)?;
        self.conn.execute(
            "INSERT INTO pending_adoption (repo_id, path, reason, op_id)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (repo_id, path) DO UPDATE SET reason = ?3, op_id = ?4",
            params![
                repo.as_str(),
                path_blob(path),
                pending_reason_text(reason),
                op_id.map(OpId::as_str)
            ],
        )?;
        Ok(())
    }

    pub fn pending_adoptions(&self, repo: &RepoId) -> Result<Vec<PendingAdoption>> {
        let mut stmt = self.conn.prepare(
            "SELECT path, reason, op_id FROM pending_adoption WHERE repo_id = ?1 ORDER BY path",
        )?;
        let rows = stmt.query_map([repo.as_str()], |row| {
            let path: Vec<u8> = row.get(0)?;
            let reason: String = row.get(1)?;
            let op_id: Option<String> = row.get(2)?;
            Ok((path, reason, op_id))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (path, reason, op_id) = row?;
            out.push(PendingAdoption {
                repo: repo.clone(),
                path: blob_path(path),
                reason: pending_reason_from(&reason)?,
                op_id: op_id.map(OpId::new),
            });
        }
        Ok(out)
    }

    /// Drop a pending adoption. `false` when there was none.
    pub fn resolve_pending_adoption(&mut self, repo: &RepoId, path: &Path) -> Result<bool> {
        let n = self.conn.execute(
            "DELETE FROM pending_adoption WHERE repo_id = ?1 AND path = ?2",
            params![repo.as_str(), path_blob(path)],
        )?;
        Ok(n > 0)
    }

    // ---- journal ------------------------------------------------------------

    /// Append one entry. The journal is append-only: a step's current state is its
    /// latest entry. Ids and step names only, with length limits as a guard against
    /// parking content in it.
    pub fn append_journal(&self, entry: &JournalEntry) -> Result<()> {
        if entry.op_id.as_str().is_empty() || entry.step.is_empty() {
            return Err(RegistryError::Invalid("empty journal op id or step".into()));
        }
        self.conn
            .execute(
                "INSERT INTO journal (op_id, step, state) VALUES (?1, ?2, ?3)",
                params![
                    entry.op_id.as_str(),
                    entry.step,
                    journal_state_text(entry.state)
                ],
            )
            .map_err(|e| match RegistryError::from(e) {
                RegistryError::Conflict(m) => RegistryError::Invalid(format!(
                    "journal entry rejected (op id over 128 or step over 64 chars?): {m}"
                )),
                other => other,
            })?;
        Ok(())
    }

    /// Entries of one operation, oldest first.
    pub fn journal_for_op(&self, op: &OpId) -> Result<Vec<JournalEntry>> {
        let mut stmt = self
            .conn
            .prepare("SELECT op_id, step, state FROM journal WHERE op_id = ?1 ORDER BY seq")?;
        read_journal(&mut stmt, [op.as_str()])
    }

    // ---- settings -------------------------------------------------------------

    pub fn set_app_setting(&mut self, key: &str, value: &Value) -> Result<()> {
        self.conn.execute(
            "INSERT INTO app_setting (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = ?2",
            params![key, value.to_string()],
        )?;
        Ok(())
    }

    pub fn app_setting(&self, key: &str) -> Result<Option<Value>> {
        let text: Option<String> = self
            .conn
            .query_row("SELECT value FROM app_setting WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?;
        text.map(|t| parse_value(&t)).transpose()
    }

    /// The install date (epoch seconds), recorded once at the first service start ever on
    /// this account. Kept under an internal key that no settings call lists. A rebuilt
    /// registry starts without it; [`crate::install_epoch::ensure`] restores it from the
    /// sidecar file.
    pub fn installed_at(&self) -> Result<Option<i64>> {
        Ok(self.app_setting(INSTALLED_AT_KEY)?.and_then(|v| v.as_i64()))
    }

    /// Record the install date unless one is already recorded. Never overwrites: returns
    /// `true` only when this call wrote it.
    pub fn set_installed_at_once(&mut self, at: i64) -> Result<bool> {
        let n = self.conn.execute(
            "INSERT INTO app_setting (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO NOTHING",
            params![INSTALLED_AT_KEY, at.to_string()],
        )?;
        Ok(n == 1)
    }

    /// When the repository was first enrolled (epoch seconds), or `None` if unknown (a row
    /// from a v1 registry, or one rebuilt from Git). Registry-owned: it survives upserts,
    /// pause and resume and a move, and goes with the row on `remove_repo`, so enrolling
    /// the same repository again after a release starts a new date.
    pub fn repo_enrolled_at(&self, id: &RepoId) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT enrolled_at FROM repository WHERE repo_id = ?1",
                [id.as_str()],
                |r| r.get::<_, Option<i64>>(0),
            )
            .optional()?
            .flatten())
    }

    /// Record the enrollment date unless one is already recorded. Returns `true` only when
    /// this call wrote it; an unknown repository is `false`.
    pub fn set_enrolled_at_once(&mut self, id: &RepoId, at: i64) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE repository SET enrolled_at = ?2 WHERE repo_id = ?1 AND enrolled_at IS NULL",
            params![id.as_str(), at],
        )?;
        Ok(n == 1)
    }

    /// Set a per-repository override. The repository must exist.
    pub fn set_repo_setting(&mut self, repo: &RepoId, key: &str, value: &Value) -> Result<()> {
        self.require_repo(repo)?;
        self.conn.execute(
            "INSERT INTO repo_setting (repo_id, key, value) VALUES (?1, ?2, ?3)
             ON CONFLICT (repo_id, key) DO UPDATE SET value = ?3",
            params![repo.as_str(), key, value.to_string()],
        )?;
        Ok(())
    }

    /// Remove a per-repository override so the app value applies again.
    pub fn clear_repo_setting(&mut self, repo: &RepoId, key: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM repo_setting WHERE repo_id = ?1 AND key = ?2",
            params![repo.as_str(), key],
        )?;
        Ok(())
    }

    /// Write app settings and one repository's overrides in a single transaction. Either
    /// every change lands or none does. The repository must exist, otherwise nothing is
    /// written and the error is [`RegistryError::NotFound`].
    pub fn apply_settings(&mut self, change: &SettingsChange) -> Result<()> {
        let tx = self.conn.transaction()?;
        if let Some(r) = &change.repo {
            let n: i64 = tx.query_row(
                "SELECT count(*) FROM repository WHERE repo_id = ?1",
                [r.repo.as_str()],
                |row| row.get(0),
            )?;
            require_one(n as usize, || format!("repository {}", r.repo))?;
        }
        for (key, value) in &change.app {
            tx.execute(
                "INSERT INTO app_setting (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = ?2",
                params![key, value.to_string()],
            )?;
        }
        if let Some(r) = &change.repo {
            for (key, value) in &r.changes {
                match value {
                    Some(v) => tx.execute(
                        "INSERT INTO repo_setting (repo_id, key, value) VALUES (?1, ?2, ?3)
                         ON CONFLICT (repo_id, key) DO UPDATE SET value = ?3",
                        params![r.repo.as_str(), key, v.to_string()],
                    )?,
                    None => tx.execute(
                        "DELETE FROM repo_setting WHERE repo_id = ?1 AND key = ?2",
                        params![r.repo.as_str(), key],
                    )?,
                };
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// All overrides of one repository.
    pub fn repo_settings(&self, repo: &RepoId) -> Result<BTreeMap<String, Value>> {
        let mut stmt = self
            .conn
            .prepare("SELECT key, value FROM repo_setting WHERE repo_id = ?1")?;
        let rows = stmt.query_map([repo.as_str()], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut out = BTreeMap::new();
        for row in rows {
            let (key, text) = row?;
            out.insert(key, parse_value(&text)?);
        }
        Ok(out)
    }

    /// Resolve `key`: the repository override if set, else the app value, else none.
    pub fn resolve_setting(&self, repo: Option<&RepoId>, key: &str) -> Result<ResolvedSetting> {
        let app_default = self.app_setting(key)?;
        let repo_override = match repo {
            Some(r) => {
                let text: Option<String> = self
                    .conn
                    .query_row(
                        "SELECT value FROM repo_setting WHERE repo_id = ?1 AND key = ?2",
                        params![r.as_str(), key],
                        |row| row.get(0),
                    )
                    .optional()?;
                text.map(|t| parse_value(&t)).transpose()?
            }
            None => None,
        };
        Ok(ResolvedSetting {
            effective: repo_override.clone().or_else(|| app_default.clone()),
            app_default,
            repo_override,
        })
    }

    // ---- counters ---------------------------------------------------------------

    /// Add `delta` to a counter, creating it at zero first. Returns the new value.
    pub fn add_counter(&self, name: &str, delta: i64) -> Result<i64> {
        Ok(self.conn.query_row(
            "INSERT INTO counter (name, value) VALUES (?1, ?2)
             ON CONFLICT (name) DO UPDATE SET value = value + ?2
             RETURNING value",
            params![name, delta],
            |r| r.get(0),
        )?)
    }

    /// A counter's value, zero when never set.
    pub fn counter(&self, name: &str) -> Result<i64> {
        Ok(self
            .conn
            .query_row("SELECT value FROM counter WHERE name = ?1", [name], |r| {
                r.get(0)
            })
            .optional()?
            .unwrap_or(0))
    }

    pub fn counters(&self) -> Result<BTreeMap<String, i64>> {
        let mut stmt = self.conn.prepare("SELECT name, value FROM counter")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- facts and rebuild --------------------------------------------------

    /// Mirror an observation of Git and the disk into the registry, in one transaction.
    ///
    /// - A repository is matched by common directory. Known ones get their paths,
    ///   volume and availability refreshed; owner state is kept. Unknown ones are
    ///   created `Paused` with `defaults.backend`: the registry never starts managing
    ///   something it did not see enrolled.
    /// - A worktree is matched by (repository, admin id). Known ones get path, HEAD and
    ///   presence refreshed; coverage and activity are kept. New ones start with
    ///   `Coverage::Unknown`, never `Managed` without an observation.
    /// - When the repository is `Available`, worktrees Git no longer lists are removed
    ///   (Git deregistered them). A repository that is offline, moved or unknown is
    ///   never pruned. A directory deleted by hand is still listed by Git, so it stays
    ///   with `Presence::Missing`.
    /// - Repositories absent from `facts` are left alone.
    pub fn apply_facts(
        &mut self,
        facts: &GitFacts,
        defaults: &RebuildDefaults,
    ) -> Result<ApplyReport> {
        let tx = self.conn.transaction()?;
        let mut report = ApplyReport::default();
        for rf in &facts.repos {
            let existing = tx
                .query_row(
                    &format!("SELECT {REPO_COLUMNS} FROM repository WHERE common_dir = ?1"),
                    [path_blob(&rf.common_dir)],
                    repo_from_row,
                )
                .optional()?
                .transpose()?;
            let repo = match existing {
                Some(mut repo) => {
                    repo.primary_path = rf.primary_path.clone();
                    repo.volume = rf.volume;
                    repo.availability = rf.availability;
                    report.repos_updated += 1;
                    repo
                }
                None => {
                    report.repos_added += 1;
                    RepoRecord {
                        id: derive_repo_id(&rf.common_dir),
                        display_name: display_name_for(&rf.primary_path),
                        common_dir: rf.common_dir.clone(),
                        primary_path: rf.primary_path.clone(),
                        volume: rf.volume,
                        backend: defaults.backend.clone(),
                        management: Management::Paused,
                        availability: rf.availability,
                    }
                }
            };
            upsert_repo(&tx, &repo)?;

            let mut listed = Vec::with_capacity(rf.worktrees.len());
            for wf in &rf.worktrees {
                let admin_id = wf.admin_id.clone().unwrap_or_default();
                let id = derive_worktree_id(&repo.id, &admin_id);
                let sql = format!("SELECT {WORKTREE_COLUMNS} FROM worktree WHERE worktree_id = ?1");
                let existing = tx
                    .query_row(&sql, [id.as_str()], worktree_from_row)
                    .optional()?
                    .transpose()?;
                let record = match existing {
                    Some(mut w) => {
                        w.path = wf.path.clone();
                        w.head = wf.head.clone();
                        w.presence = wf.presence;
                        report.worktrees_updated += 1;
                        w
                    }
                    None => {
                        report.worktrees_added += 1;
                        WorktreeRecord {
                            id: id.clone(),
                            repo: repo.id.clone(),
                            path: wf.path.clone(),
                            admin_id,
                            head: wf.head.clone(),
                            backend: repo.backend.clone(),
                            coverage: Coverage::Unknown,
                            presence: wf.presence,
                            last_activity: None,
                        }
                    }
                };
                upsert_worktree(&tx, &record)?;
                listed.push(id);
            }

            if rf.availability == Availability::Available {
                let mut stmt = tx.prepare("SELECT worktree_id FROM worktree WHERE repo_id = ?1")?;
                let stored: Vec<String> = stmt
                    .query_map([repo.id.as_str()], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                drop(stmt);
                for id in stored {
                    if !listed.iter().any(|l| l.as_str() == id) {
                        tx.execute("DELETE FROM worktree WHERE worktree_id = ?1", [&id])?;
                        report.worktrees_removed += 1;
                    }
                }
            }
        }
        tx.commit()?;
        Ok(report)
    }

    /// Observe through `source` and apply the result. If the observation fails the
    /// registry is left untouched. On an empty database this is the rebuild.
    pub fn rebuild_from(
        &mut self,
        source: &dyn GitFactsSource,
        defaults: &RebuildDefaults,
    ) -> Result<ApplyReport> {
        let facts = source.observe()?;
        self.apply_facts(&facts, defaults)
    }

    /// Full copy of repositories and worktrees, ordered by id.
    pub fn snapshot(&self) -> Result<Snapshot> {
        let repos = self.repos()?;
        let mut worktrees = Vec::new();
        for repo in &repos {
            worktrees.extend(self.worktrees(&repo.id)?);
        }
        Ok(Snapshot { repos, worktrees })
    }

    /// The Git-derivable part of [`Registry::snapshot`], for comparing a rebuilt
    /// registry with the original.
    pub fn git_view(&self) -> Result<GitView> {
        let snap = self.snapshot()?;
        Ok(GitView {
            repos: snap
                .repos
                .into_iter()
                .map(|r| GitRepoView {
                    id: r.id,
                    common_dir: r.common_dir,
                    primary_path: r.primary_path,
                    volume: r.volume,
                    availability: r.availability,
                })
                .collect(),
            worktrees: snap
                .worktrees
                .into_iter()
                .map(|w| GitWorktreeView {
                    id: w.id,
                    repo: w.repo,
                    path: w.path,
                    admin_id: w.admin_id,
                    head: w.head,
                    presence: w.presence,
                })
                .collect(),
        })
    }

    fn require_repo(&self, id: &RepoId) -> Result<()> {
        let n: i64 = self.conn.query_row(
            "SELECT count(*) FROM repository WHERE repo_id = ?1",
            [id.as_str()],
            |r| r.get(0),
        )?;
        require_one(n as usize, || format!("repository {id}"))
    }
}

impl JournalReader for Registry {
    fn entries(&self) -> std::result::Result<Vec<JournalEntry>, BackendError> {
        let read = || -> Result<Vec<JournalEntry>> {
            let mut stmt = self
                .conn
                .prepare("SELECT op_id, step, state FROM journal ORDER BY seq")?;
            read_journal(&mut stmt, [])
        };
        read().map_err(|e| BackendError::Journal(e.to_string()))
    }
}

fn read_journal(
    stmt: &mut rusqlite::Statement<'_>,
    params: impl rusqlite::Params,
) -> Result<Vec<JournalEntry>> {
    let rows = stmt.query_map(params, |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (op, step, state) = row?;
        out.push(JournalEntry {
            op_id: OpId::new(op),
            step,
            state: journal_state_from(&state)?,
        });
    }
    Ok(out)
}

fn parse_value(text: &str) -> Result<Value> {
    serde_json::from_str(text).map_err(|e| RegistryError::Corrupt(format!("setting value: {e}")))
}

fn require_one(n: usize, what: impl FnOnce() -> String) -> Result<()> {
    if n == 0 {
        Err(RegistryError::NotFound(what()))
    } else {
        Ok(())
    }
}

fn upsert_repo(conn: &Connection, r: &RepoRecord) -> Result<()> {
    conn.execute(
        "INSERT INTO repository
            (repo_id, common_dir, primary_path, display_name, volume_id, backend,
             management, availability)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT (repo_id) DO UPDATE SET
            common_dir = ?2, primary_path = ?3, display_name = ?4, volume_id = ?5,
            backend = ?6, management = ?7, availability = ?8",
        params![
            r.id.as_str(),
            path_blob(&r.common_dir),
            path_blob(&r.primary_path),
            r.display_name,
            volume_to_sql(r.volume),
            r.backend.as_str(),
            r.management.as_text(),
            r.availability.as_text(),
        ],
    )?;
    Ok(())
}

fn upsert_worktree(conn: &Connection, w: &WorktreeRecord) -> Result<()> {
    let (head_kind, head_ref, head_commit) = head_to_sql(&w.head);
    let (coverage, reason) = coverage_to_sql(w.coverage);
    conn.execute(
        "INSERT INTO worktree
            (worktree_id, repo_id, path, admin_id, head_kind, head_ref, head_commit,
             backend, coverage, coverage_reason, presence, last_activity)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
         ON CONFLICT (worktree_id) DO UPDATE SET
            repo_id = ?2, path = ?3, admin_id = ?4, head_kind = ?5, head_ref = ?6,
            head_commit = ?7, backend = ?8, coverage = ?9, coverage_reason = ?10,
            presence = ?11, last_activity = ?12",
        params![
            w.id.as_str(),
            w.repo.as_str(),
            path_blob(&w.path),
            w.admin_id,
            head_kind,
            head_ref,
            head_commit,
            w.backend.as_str(),
            coverage,
            reason,
            w.presence.as_text(),
            w.last_activity,
        ],
    )?;
    Ok(())
}
