//! R1 (rename to Tadpole): the daemon-only move of old-name state to the new names.
//!
//! Specified in `docs/change-requests/r1-rename-to-tadpole.md`, section 3 and 7.4.
//! One rule: **state moves once, atomically, by the daemon; anything unclear means plain
//! Git.** The shim never migrates; it treats a repository with old-name state as not enabled.
//!
//! [`migrate_repo`] renames the old state directory under the Git common directory to `tadpole` (same parent, same
//! filesystem, one `rename(2)`). Nothing inside is rewritten, so the journal, the operation
//! records, the spool and the dependency directory move together. If both exist, or the old
//! one is not a real directory, nothing is touched and [`RepoMove::NeedsAttention`] says why.
//!
//! The old per-user directory is no longer moved or read (S147): no release ever wrote it.

use std::fs;
use std::io;
use std::path::Path;

use crate::registry::Registry;

/// Per-repository state directory, under the Git common directory.
const NEW_REPO_DIR: &str = "tadpole";
const OLD_REPO_DIR: &str = "treepool"; // legacy-name: the state directory of the build before the rename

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
