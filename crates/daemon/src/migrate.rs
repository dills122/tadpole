//! R1 (rename to Tadpole): the daemon-only move of old-name state to the new names.
//!
//! Specified in `docs/change-requests/r1-rename-to-tadpole.md`, section 3 and 7.4 to 7.6.
//! One rule: **state moves once, atomically, by the daemon; anything unclear means plain
//! Git.** The shim never migrates; it treats a repository with old-name state as not enabled.
//!
//! - [`migrate_repo`] renames the old state directory under the Git common directory to `tadpole` (same parent, same
//!   filesystem, one `rename(2)`). Nothing inside is rewritten, so the journal, the operation
//!   records, the spool and the dependency directory move together. If both exist, or the old
//!   one is not a real directory, nothing is touched and [`RepoMove::NeedsAttention`] says why.
//! - [`migrate_user_dir`] does the same for the old per-user directory. The new
//!   directory is usually created first by `tadpole service start` and the tray (log, pid and
//!   lock file), so an "empty" new directory (none of `registry.db`, `installed_at`,
//!   `epochs.json`, `tadpole.sock`) still counts as absent and is set aside, see below.
//! - [`migrate_if_default`] runs it only when the resolved socket and registry both sit
//!   directly in the default directory (7.6).
//!
//! # The user directory, step by step (7.5)
//!
//! 1. A socket in the old directory that still accepts a connection means an old daemon is
//!    alive: refuse, change nothing.
//! 2. If the new directory exists and is "empty", rename it to `Tadpole.pre-migrate` (atomic).
//! 3. Rename the old directory to the new name (atomic).
//! 4. Move the few files the CLI and the tray made (`tadpoled.log`, `tadpoled.pid`,
//!    `tray.lock`) from the aside directory into the new one; they keep the canonical name, a
//!    same-named file of the old directory (a stale `tray.lock`) becomes `<name>.previous`. Same volume, same inode: a log
//!    descriptor the CLI handed the daemon keeps working.
//! 5. Remove the aside directory if it is now empty; otherwise leave it and say so.
//! 6. Delete the stale old socket file.
//!
//! A crash between 2 and 3 leaves the old directory intact and the aside directory in place;
//! the next start finds the aside directory and repeats from 3. If `tadpole service start` has
//! made the target again in the meantime, its files are folded into the aside directory first
//! (the live file keeps its name, the earlier one becomes `<name>.previous`): no file of either
//! set is lost. Four invariants hold at every point: state moves atomically; the directories are
//! never both populated; a daemon never opens a new empty registry while a non-empty old one
//! exists; no data is lost.

use std::fs;
use std::io;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use crate::registry::Registry;

/// Per-repository state directory, under the Git common directory.
const NEW_REPO_DIR: &str = "tadpole";
const OLD_REPO_DIR: &str = "treepool"; // legacy-name: the state directory of the build before the rename

const NEW_USER_DIR: &str = "Tadpole";
const OLD_USER_DIR: &str = "Treepool"; // legacy-name: the per-user directory of the build before the rename
const OLD_SOCKET: &str = "treepool.sock"; // legacy-name: the old daemon's socket file name
const ASIDE_DIR: &str = "Tadpole.pre-migrate";

/// Files whose presence means the new per-user directory already holds state.
const STATE_FILES: [&str; 4] = ["registry.db", "installed_at", "epochs.json", "tadpole.sock"];

/// Result of looking at one repository's state directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoMove {
    NothingToDo,
    Moved,
    /// Nothing was touched; the text says why.
    NeedsAttention(String),
}

fn lstat(p: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(p) {
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// True when an old-name state entry (of any kind) is present in `common_dir`.
pub fn legacy_state_present(common_dir: &Path) -> bool {
    fs::symlink_metadata(common_dir.join(OLD_REPO_DIR)).is_ok()
}

/// Move the old state directory to `<common>/tadpole`, if and only if that is unambiguous.
pub fn migrate_repo(common_dir: &Path) -> RepoMove {
    let (old, new) = (common_dir.join(OLD_REPO_DIR), common_dir.join(NEW_REPO_DIR));
    let old_meta = match lstat(&old) {
        Ok(None) => return RepoMove::NothingToDo,
        Ok(Some(m)) => m,
        Err(e) => {
            return RepoMove::NeedsAttention(format!("cannot look at {}: {e}", old.display()))
        }
    };
    if !old_meta.is_dir() {
        return RepoMove::NeedsAttention(format!(
            "{} is not a plain directory, so it was left alone",
            old.display()
        ));
    }
    match lstat(&new) {
        Ok(None) => {}
        Ok(Some(_)) => {
            return RepoMove::NeedsAttention(format!(
                "both {} and {} exist, so neither was touched",
                old.display(),
                new.display()
            ))
        }
        Err(e) => {
            return RepoMove::NeedsAttention(format!("cannot look at {}: {e}", new.display()))
        }
    }
    match fs::rename(&old, &new) {
        Ok(()) => RepoMove::Moved,
        Err(e) => RepoMove::NeedsAttention(format!("cannot move {}: {e}", old.display())),
    }
}

/// Moves every registered repository's state directory, before restart recovery. Returns the
/// repositories that could not be moved, as `(repository id, reason)`. A repository whose
/// directory is gone is skipped here (the reconcile loop reports it as moved or offline).
pub fn migrate_registered(reg: &Registry) -> Vec<(String, String)> {
    let repos = match reg.repos() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("tadpoled: state migration: cannot read the registry: {e}");
            return Vec::new();
        }
    };
    let mut blocked = Vec::new();
    for repo in repos {
        if !repo.common_dir.is_dir() {
            continue;
        }
        match migrate_repo(&repo.common_dir) {
            RepoMove::NothingToDo => {}
            RepoMove::Moved => {
                eprintln!(
                    "tadpoled: moved the state of {} to {}",
                    repo.display_name,
                    repo.common_dir.join(NEW_REPO_DIR).display()
                );
            }
            RepoMove::NeedsAttention(why) => blocked.push((repo.id.as_str().to_owned(), why)),
        }
    }
    blocked
}

/// Result of looking at the per-user directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserDirMove {
    NothingToDo,
    Moved,
    /// An old daemon still answers on the old socket: nothing was changed.
    Refused(String),
    /// Both directories hold state, or an entry is not what it should be: nothing was changed.
    NeedsAttention(String),
}

/// Does something accept connections on this socket path?
fn socket_alive(path: &Path) -> bool {
    UnixStream::connect(path).is_ok()
}

fn holds_state(dir: &Path) -> io::Result<bool> {
    for f in STATE_FILES {
        if lstat(&dir.join(f))?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Rename an existing entry out of the way to `<name>.previous` (or `.previous.<n>`), so the
/// name is free and nothing is lost.
fn displace(path: &Path) -> io::Result<()> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut keep = dir.join(format!("{name}.previous"));
    let mut n = 1;
    while lstat(&keep)?.is_some() {
        keep = dir.join(format!("{name}.previous.{n}"));
        n += 1;
    }
    fs::rename(path, keep)
}

/// Move every entry of `new` (a directory that holds no state) into `aside`, then remove `new`.
/// An entry whose name `aside` already has takes the name; the one that was in `aside` is
/// displaced to `<name>.previous`, so no file of either set is lost.
fn merge_into_aside(new: &Path, aside: &Path) -> io::Result<()> {
    for e in fs::read_dir(new)?.flatten() {
        let target = aside.join(e.file_name());
        if lstat(&target)?.is_some() {
            displace(&target)?;
        }
        fs::rename(e.path(), &target)?;
    }
    fs::remove_dir(new)
}

/// Move the old per-user directory to `<app_support>/Tadpole` (see the module docs).
pub fn migrate_user_dir(app_support: &Path) -> UserDirMove {
    let io_err = |what: &str, e: io::Error| UserDirMove::NeedsAttention(format!("{what}: {e}"));
    let (old, new, aside) = (
        app_support.join(OLD_USER_DIR),
        app_support.join(NEW_USER_DIR),
        app_support.join(ASIDE_DIR),
    );
    match lstat(&old) {
        Ok(None) => return UserDirMove::NothingToDo,
        Ok(Some(m)) if m.is_dir() => {}
        Ok(Some(_)) => {
            return UserDirMove::NeedsAttention(format!(
                "{} is not a plain directory, so it was left alone",
                old.display()
            ))
        }
        Err(e) => return io_err(&old.display().to_string(), e),
    }
    if socket_alive(&old.join(OLD_SOCKET)) {
        return UserDirMove::Refused(format!(
            "an older service still answers on {}; stop it first",
            old.join(OLD_SOCKET).display()
        ));
    }
    let new_meta = match lstat(&new) {
        Ok(m) => m,
        Err(e) => return io_err(&new.display().to_string(), e),
    };
    let aside_present = matches!(lstat(&aside), Ok(Some(_)));
    match &new_meta {
        None => {}
        Some(m) if m.is_dir() => {
            match holds_state(&new) {
                Ok(false) => {}
                Ok(true) => {
                    return UserDirMove::NeedsAttention(format!(
                        "both {} and {} hold state, so neither was touched",
                        old.display(),
                        new.display()
                    ))
                }
                Err(e) => return io_err(&new.display().to_string(), e),
            }
            // Step 2. With an aside directory already there, an earlier attempt died between
            // steps 2 and 3 and `tadpole service start` has since made the target again: fold
            // the new files into the aside directory (a file of the same name that the live
            // process holds open wins, the earlier one is kept as `<name>.previous`), then go on
            // as if the target were absent.
            let set_aside = if aside_present {
                merge_into_aside(&new, &aside)
            } else {
                fs::rename(&new, &aside)
            };
            if let Err(e) = set_aside {
                return io_err(&format!("cannot set {} aside", new.display()), e);
            }
        }
        Some(_) => {
            return UserDirMove::NeedsAttention(format!(
                "{} is not a plain directory, so it was left alone",
                new.display()
            ))
        }
    }
    // Step 3.
    if let Err(e) = fs::rename(&old, &new) {
        return io_err(&format!("cannot move {}", old.display()), e);
    }
    // The old daemon is gone (step 1); its socket file is stale.
    let _ = fs::remove_file(new.join(OLD_SOCKET));
    // Steps 4 and 5: everything left in the aside directory moves into the new one unless the
    // new one already has that name; the aside directory goes only when it is empty.
    if matches!(lstat(&aside), Ok(Some(m)) if m.is_dir()) {
        if let Ok(entries) = fs::read_dir(&aside) {
            for e in entries.flatten() {
                // What the aside directory holds was made by the live CLI and tray (a lock
                // another process holds, the log it was handed): it keeps the canonical name,
                // and a same-named file of the old directory is displaced to `.previous`.
                let (from, to) = (e.path(), new.join(e.file_name()));
                let placed = match lstat(&to) {
                    Ok(None) => Ok(()),
                    _ => displace(&to),
                }
                .and_then(|()| fs::rename(&from, &to));
                if let Err(e) = placed {
                    eprintln!(
                        "tadpoled: cannot move {} into {}: {e}",
                        from.display(),
                        new.display()
                    );
                }
            }
        }
        if fs::remove_dir(&aside).is_err() {
            eprintln!(
                "tadpoled: {} still holds files and was left in place",
                aside.display()
            );
        }
    }
    UserDirMove::Moved
}

/// The directory both `socket` and `db` must sit directly in for a migration to run.
fn default_dir(home: &Path) -> PathBuf {
    home.join("Library/Application Support").join(NEW_USER_DIR)
}

/// Runs [`migrate_user_dir`] only when `socket` and `db` both sit directly in
/// `<home>/Library/Application Support/Tadpole` (7.6): a daemon started with other paths (a
/// test, `--dir <x>`, the alpha scripts) never migrates anything.
///
/// The caller stops with one line on `Refused` and `NeedsAttention`: the daemon must not go
/// on to open a new empty registry while an old one exists.
pub fn migrate_if_default(home: &Path, socket: &Path, db: &Path) -> Result<UserDirMove, String> {
    let dir = default_dir(home);
    if socket.parent() != Some(dir.as_path()) || db.parent() != Some(dir.as_path()) {
        return Ok(UserDirMove::NothingToDo);
    }
    Ok(migrate_user_dir(&home.join("Library/Application Support")))
}
