//! The install date: the oldest a worktree can be and still be Tadpole's to manage.
//!
//! Owner spec (2026-12-08). Worktrees plain Git made before Tadpole existed on this Mac
//! are not Tadpole's to manage, so they must not show as `missed` coverage or inflate the
//! tray's attention count. This module owns three facts:
//!
//! 1. **The install date** (`installed_at`, epoch seconds): recorded once, at the first
//!    service start ever on this account, and **never updated afterwards**. It lives in the
//!    registry (`Registry::installed_at`) and in a sidecar file next to the registry
//!    ([`sidecar_path`]), so a rebuilt registry restores it from the sidecar.
//! 2. **A worktree's creation time** ([`created_at`]): the birth time of its admin
//!    directory `<git common dir>/worktrees/<name>/`, falling back to the mtime of the
//!    `gitdir` file inside it. Unknown stays unknown.
//! 3. **Legacy** ([`is_legacy`]): created strictly before the install date. Unknown on
//!    either side is never legacy, so nothing changes without evidence.
//!
//! # For an update path
//!
//! An update must keep the whole service directory (`registry.db` and the sidecar
//! `installed_at` beside it) or at least the sidecar. [`ensure`] is idempotent and never
//! lowers, raises or replaces a recorded date. Deleting the service directory is a fresh
//! install and starts a new date, which is what the stop message already promises.
//!
//! # Upgrading from a build that never recorded a date
//!
//! If neither the registry nor the sidecar has a date but the registry file already
//! existed, the date is that file's birth time (capped at now) instead of the moment of
//! the upgrade. Taking "now" there would hide worktrees made after the real install.
//!
//! # Clock caveats [inferred]
//!
//! The date is read from the clock once. A clock that was too early at first start only
//! makes fewer worktrees legacy (today's behavior). One that was too late at first start
//! can hide worktrees made just after the real install; nothing here detects that. A
//! clock set back later never moves the date.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;
use treepool_core::types::{Coverage, RepoId};

use crate::registry::{Registry, RegistryError, WorktreeRecord};

/// File name of the sidecar, in the registry's directory.
pub const SIDECAR_FILE: &str = "installed_at";

/// The sidecar next to the registry file at `db`: one line, the date in epoch seconds.
pub fn sidecar_path(db: &Path) -> PathBuf {
    db.parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join(SIDECAR_FILE)
}

fn secs(t: SystemTime) -> Option<i64> {
    let d = t.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(d.as_secs()).ok()
}

/// Birth time of the file at `db` in epoch seconds, or `None` if it is missing or the
/// platform does not report one. Read **before** opening the registry, which creates it.
pub fn db_birth(db: &Path) -> Option<i64> {
    secs(fs::metadata(db).ok()?.created().ok()?)
}

fn read_sidecar(db: &Path) -> Option<i64> {
    let text = fs::read_to_string(sidecar_path(db)).ok()?;
    text.trim().parse::<i64>().ok().filter(|v| *v >= 0)
}

/// Write the sidecar atomically (temporary file, then rename), mode 0600.
fn write_sidecar(db: &Path, at: i64) -> std::io::Result<()> {
    let path = sidecar_path(db);
    let tmp = path.with_extension("tmp");
    {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        writeln!(f, "{at}")?;
        f.sync_all()?;
    }
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    fs::rename(&tmp, &path)
}

/// Settle the install date at service start and return it.
///
/// Order: the date already in the registry; else the sidecar's; else (first start ever)
/// the registry file's own birth if it predates this build, else `now`. The result is
/// written to whichever of the two lacks it. A recorded date is never replaced.
/// `prior_db_birth` is [`db_birth`] taken before the registry was opened.
pub fn ensure(
    db: &Path,
    reg: &mut Registry,
    now: i64,
    prior_db_birth: Option<i64>,
) -> Result<i64, RegistryError> {
    let from_registry = reg.installed_at()?;
    let from_sidecar = read_sidecar(db);
    let at = from_registry.or(from_sidecar).unwrap_or_else(|| {
        prior_db_birth
            .filter(|b| *b >= 0)
            .map_or(now, |b| b.min(now))
    });
    if from_registry.is_none() {
        reg.set_installed_at_once(at)?;
    }
    if from_sidecar.is_none() {
        // The registry holds the date either way; a sidecar that cannot be written only
        // loses protection against a rebuild.
        if let Err(e) = write_sidecar(db, at) {
            eprintln!(
                "treepoold: install date file {}: {e}",
                sidecar_path(db).display()
            );
        }
    }
    Ok(at)
}

/// The best creation time from the two sources: the admin directory's birth, else the
/// `gitdir` file's mtime.
pub fn pick_created(birth: Option<i64>, gitdir_mtime: Option<i64>) -> Option<i64> {
    birth.or(gitdir_mtime)
}

/// When the linked worktree with admin name `admin_id` was created, in epoch seconds, or
/// `None` if that cannot be told (no admin directory, or the primary checkout's empty id).
pub fn created_at(common_dir: &Path, admin_id: &str) -> Option<i64> {
    if admin_id.is_empty() {
        return None;
    }
    let admin = common_dir.join("worktrees").join(admin_id);
    let birth = fs::metadata(&admin)
        .ok()
        .and_then(|m| m.created().ok())
        .and_then(secs);
    let mtime = fs::metadata(admin.join("gitdir"))
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(secs);
    pick_created(birth, mtime)
}

/// A repository's cutoff: the later of the app install date and the date the repository
/// was enrolled (never earlier than the install). An unknown date is skipped; both unknown
/// is no cutoff.
pub fn cutoff(installed: Option<i64>, enrolled: Option<i64>) -> Option<i64> {
    match (installed, enrolled) {
        (Some(i), Some(e)) => Some(i.max(e)),
        (i, e) => i.or(e),
    }
}

/// The cutoff of one registered repository, from the registry.
pub fn cutoff_for(reg: &Registry, repo: &RepoId) -> Result<Option<i64>, RegistryError> {
    Ok(cutoff(reg.installed_at()?, reg.repo_enrolled_at(repo)?))
}

/// Created strictly before the cutoff. Unknown on either side is not legacy.
pub fn is_legacy(created: Option<i64>, cutoff: Option<i64>) -> bool {
    matches!((created, cutoff), (Some(c), Some(i)) if c < i)
}

/// Why a worktree is legacy: the weaker claim is about the repository, the stronger one
/// about the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Legacy {
    /// Older than the app install itself.
    BeforeInstall,
    /// Newer than the install, older than the moment its repository was added.
    BeforeRepository,
}

/// [`is_legacy`] with the reason. Both reasons apply to a worktree older than the install;
/// that one reads [`Legacy::BeforeInstall`].
pub fn legacy_kind(
    created: Option<i64>,
    installed: Option<i64>,
    enrolled: Option<i64>,
) -> Option<Legacy> {
    if !is_legacy(created, cutoff(installed, enrolled)) {
        return None;
    }
    Some(if is_legacy(created, installed) {
        Legacy::BeforeInstall
    } else {
        Legacy::BeforeRepository
    })
}

/// Whether a registered worktree is a legacy one: a linked worktree that the shim did not
/// make (not `Managed`, not `Pending`) and that was created before its repository's
/// `cutoff` ([`cutoff_for`]). This
/// reads the disk (two `stat`s), never Git, so it is safe next to the registry lock.
pub fn is_legacy_row(common_dir: &Path, w: &WorktreeRecord, cutoff: Option<i64>) -> bool {
    !matches!(w.coverage, Coverage::Managed | Coverage::Pending { .. })
        && is_legacy(created_at(common_dir, &w.admin_id), cutoff)
}

/// The read-only copy of both dates the CLI reads, next to the socket: the wire has no
/// field for them (`Repo` and `diagnostics.status` are closed objects) and the CLI does not
/// open the database. The registry is the truth; this file is rewritten from it whenever a
/// repository is enrolled or released and at start, and only when its content changed.
pub const EXPORT_FILE: &str = "epochs.json";

/// Where the export goes: **beside the socket**, because that is the one place the CLI
/// knows (`--socket` and `--db` are independent). The durable `installed_at` sidecar stays
/// beside the registry.
pub fn export_path(socket: &Path) -> PathBuf {
    socket
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join(EXPORT_FILE)
}

/// Write [`EXPORT_FILE`] from the registry (atomic, 0600; skipped if unchanged).
pub fn export(reg: &Registry, path: &Path) -> Result<(), RegistryError> {
    let mut repos = Vec::new();
    for r in reg.repos()? {
        repos.push(json!({
            "id": r.id.as_str(),
            "name": r.display_name,
            "enrolled_at": reg.repo_enrolled_at(&r.id)?,
        }));
    }
    repos.sort_by_key(|v| v["id"].as_str().map(str::to_owned));
    let text = format!(
        "{}\n",
        json!({"installed_at": reg.installed_at()?, "repos": repos})
    );
    if fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(());
    }
    let tmp = path.with_extension("tmp");
    let write = || -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    };
    if let Err(e) = write() {
        // A failed export only leaves the CLI without the words; never a service error.
        eprintln!("treepoold: {}: {e}", path.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
