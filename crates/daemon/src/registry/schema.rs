//! SQLite schema and migrations.
//!
//! `PRAGMA user_version` holds the schema version. Each [`Migration`] has an `up` and a
//! `down` script. Every step runs in its own transaction together with the version bump,
//! so a failed step leaves the previous version intact.
//!
//! Layout notes:
//!
//! - Paths are `BLOB`s holding the exact bytes Git shows. No normalization: two Unicode
//!   forms of one name are two keys, and reconcile (item 2.4) decides what they mean.
//! - The journal is append-only and holds ids and short step names only. The `CHECK`
//!   length limits make it impossible to park file contents in it by accident.
//! - Git-derived columns (repository identity, worktree path, admin id, HEAD, presence)
//!   can be rebuilt from Git plus disk. Management, backend, coverage, last activity,
//!   pending adoptions, settings, counters and the journal are registry-owned state.

use rusqlite::Connection;

use super::RegistryError;

/// One schema step.
#[derive(Debug, Clone, Copy)]
pub struct Migration {
    pub up: &'static str,
    /// Read only by the test-only `migrate_down`. The scripts stay: migrations are
    /// expand-then-contract (brief U7) and the owner has not retired the down path.
    #[allow(dead_code)]
    pub down: &'static str,
}

/// All migrations, oldest first. Version `n` is the state after `MIGRATIONS[..n]`.
pub const MIGRATIONS: [Migration; 2] = [
    Migration {
        up: V1_UP,
        down: V1_DOWN,
    },
    Migration {
        up: V2_UP,
        down: V2_DOWN,
    },
];

/// The newest schema version this build understands.
pub const LATEST: u32 = MIGRATIONS.len() as u32;

const V1_UP: &str = "
CREATE TABLE repository (
    repo_id       TEXT    PRIMARY KEY NOT NULL,
    common_dir    BLOB    NOT NULL UNIQUE,
    primary_path  BLOB    NOT NULL,
    display_name  TEXT    NOT NULL,
    volume_id     INTEGER NOT NULL,
    backend       TEXT    NOT NULL,
    management    TEXT    NOT NULL CHECK (management IN ('enabled', 'paused')),
    availability  TEXT    NOT NULL
        CHECK (availability IN ('available', 'moved', 'volume_offline', 'unknown'))
) STRICT;

CREATE TABLE worktree (
    worktree_id      TEXT    PRIMARY KEY NOT NULL,
    repo_id          TEXT    NOT NULL REFERENCES repository (repo_id) ON DELETE CASCADE,
    path             BLOB    NOT NULL,
    admin_id         TEXT    NOT NULL,
    head_kind        TEXT    NOT NULL CHECK (head_kind IN ('branch', 'detached')),
    head_ref         TEXT,
    head_commit      TEXT,
    backend          TEXT    NOT NULL,
    coverage         TEXT    NOT NULL
        CHECK (coverage IN ('managed', 'pending', 'missed', 'unmanaged', 'unknown')),
    coverage_reason  TEXT,
    presence         TEXT    NOT NULL
        CHECK (presence IN ('present', 'missing', 'volume_offline', 'unknown')),
    last_activity    INTEGER,
    UNIQUE (repo_id, admin_id),
    CHECK ((coverage = 'pending') = (coverage_reason IS NOT NULL)),
    CHECK ((head_kind = 'branch') = (head_ref IS NOT NULL)),
    CHECK (head_kind = 'branch' OR head_commit IS NOT NULL)
) STRICT;
CREATE INDEX worktree_by_repo ON worktree (repo_id);

CREATE TABLE pending_adoption (
    repo_id  TEXT NOT NULL REFERENCES repository (repo_id) ON DELETE CASCADE,
    path     BLOB NOT NULL,
    reason   TEXT NOT NULL,
    op_id    TEXT,
    PRIMARY KEY (repo_id, path)
) STRICT;

CREATE TABLE journal (
    seq    INTEGER PRIMARY KEY AUTOINCREMENT,
    op_id  TEXT NOT NULL CHECK (length(op_id) BETWEEN 1 AND 128),
    step   TEXT NOT NULL CHECK (length(step) BETWEEN 1 AND 64),
    state  TEXT NOT NULL CHECK (state IN ('intent', 'done', 'undone'))
);
CREATE INDEX journal_by_op ON journal (op_id, seq);

CREATE TABLE app_setting (
    key    TEXT PRIMARY KEY NOT NULL,
    value  TEXT NOT NULL
) STRICT;

CREATE TABLE repo_setting (
    repo_id  TEXT NOT NULL REFERENCES repository (repo_id) ON DELETE CASCADE,
    key      TEXT NOT NULL,
    value    TEXT NOT NULL,
    PRIMARY KEY (repo_id, key)
) STRICT;

CREATE TABLE counter (
    name   TEXT    PRIMARY KEY NOT NULL,
    value  INTEGER NOT NULL
) STRICT;
";

const V1_DOWN: &str = "
DROP TABLE counter;
DROP TABLE repo_setting;
DROP TABLE app_setting;
DROP TABLE journal;
DROP TABLE pending_adoption;
DROP TABLE worktree;
DROP TABLE repository;
";

/// v2 (install-date item, 2026-12-08): when each repository was first enrolled, in epoch
/// seconds. `NULL` means unknown: rows from a v1 registry and rows rebuilt from Git. A
/// repository's cutoff is `max(app install date, enrolled_at)`, so `NULL` only means the
/// app install date applies. Registry-owned state, not derivable from Git.
const V2_UP: &str = "ALTER TABLE repository ADD COLUMN enrolled_at INTEGER;";

const V2_DOWN: &str = "ALTER TABLE repository DROP COLUMN enrolled_at;";

/// Connection settings every open applies: busy timeout first (so the later pragmas wait
/// for a concurrent opener instead of failing), WAL, enforced foreign keys.
///
/// Durability: the journal is a write-ahead intent log (append `Intent`, do the step,
/// append `Done`), so a committed row must survive power loss. WAL with
/// `synchronous=NORMAL` does not sync the log on commit and could lose an `Intent` whose
/// step already ran. `FULL` syncs on every commit; on macOS plain `fsync` does not reach
/// the platter, so `fullfsync` and `checkpoint_fullfsync` ask for `F_FULLFSYNC`.
pub fn configure(conn: &Connection) -> Result<(), RegistryError> {
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "FULL")?;
    conn.pragma_update(None, "fullfsync", "ON")?;
    conn.pragma_update(None, "checkpoint_fullfsync", "ON")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    Ok(())
}

/// The schema version stored in the database. `0` means empty.
pub fn user_version(conn: &Connection) -> Result<u32, RegistryError> {
    let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    u32::try_from(v).map_err(|_| RegistryError::Corrupt(format!("negative schema version {v}")))
}

fn check_known(current: u32, migrations: &[Migration]) -> Result<(), RegistryError> {
    let supported = migrations.len() as u32;
    if current > supported {
        return Err(RegistryError::SchemaTooNew {
            found: current,
            supported,
        });
    }
    Ok(())
}

/// Apply `up` scripts until the database is at `target`. A no-op when already there or
/// newer than `target`. Each step re-reads the version inside a write transaction, so two
/// connections opening at once cannot both run the same step.
pub fn migrate_up(
    conn: &Connection,
    migrations: &[Migration],
    target: u32,
) -> Result<(), RegistryError> {
    check_known(user_version(conn)?, migrations)?;
    let target = target.min(migrations.len() as u32);
    for version in 0..target {
        run_step(
            conn,
            migrations,
            version,
            migrations[version as usize].up,
            version + 1,
        )?;
    }
    Ok(())
}

/// Apply `down` scripts until the database is at `target`. Destroys the data of every
/// table a rolled-back step created. Tests and manual repair only.
#[cfg(test)]
pub fn migrate_down(
    conn: &Connection,
    migrations: &[Migration],
    target: u32,
) -> Result<(), RegistryError> {
    check_known(user_version(conn)?, migrations)?;
    for version in (target..migrations.len() as u32).rev() {
        run_step(
            conn,
            migrations,
            version + 1,
            migrations[version as usize].down,
            version,
        )?;
    }
    Ok(())
}

/// Run `script` if the database is at `from`, moving it to `to`. If another connection
/// already moved it (the version is no longer `from`) the step is skipped.
fn run_step(
    conn: &Connection,
    migrations: &[Migration],
    from: u32,
    script: &str,
    to: u32,
) -> Result<(), RegistryError> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let current = user_version(&tx)?;
    check_known(current, migrations)?;
    if current != from {
        return Ok(());
    }
    tx.execute_batch(script)?;
    tx.execute_batch(&format!("PRAGMA user_version = {to}"))?;
    tx.commit()?;
    Ok(())
}
