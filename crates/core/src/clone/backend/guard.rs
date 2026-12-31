//! Keeps other Git processes from committing in an unfinished worktree (#629).
//!
//! `git worktree add --no-checkout` leaves a registered worktree with no index.
//! A `git commit` there records a tree with every file deleted. Plain Git, in
//! that state, holds two files, and a creation keeps the same two:
//!
//! - **`index.lock` stops the commit.** The creation takes it as soon as
//!   `git worktree add` returns and holds it until `finish`, when the tree and its
//!   index are complete.
//! - **`locked` (`initializing`) does not stop a commit.** It keeps Git from
//!   removing, moving or pruning the worktree. Git writes it itself (`--lock
//!   --reason initializing`). It goes in `finish`, or for a hidden build just
//!   before its `git worktree move`.
//!
//! # Order
//!
//! - Each lock is removed only while it still says it is ours: `index.lock` names
//!   the operation, `locked` still says `initializing`.
//! - Where both go together, `index.lock` goes first, as in plain Git.
//! - [`refresh_held`] works on a private copy of the index and replaces the index
//!   only when Git exited 0 or 1 **and** the lock still names the operation.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use super::git_calls::{run_git, RunError, RunOut};
use crate::clone::publish;
use crate::git::Git;
use crate::types::OpId;

/// What Git writes into a worktree's `locked` file while `git worktree add`
/// runs; a creation keeps it there until it is finished.
pub(super) const INITIALIZING: &str = "initializing";

/// The content of the `index.lock` operation `op` holds.
fn guard_text(op: &OpId) -> String {
    format!("tadpole-op={op}\n")
}

/// The `index.lock` in `admin` is the one operation `op` took.
pub(in crate::clone) fn holds_guard(admin: &Path, op: &OpId) -> bool {
    fs::read(admin.join("index.lock")).is_ok_and(|b| b == guard_text(op).as_bytes())
}

/// Takes `index.lock` in `admin` for `op`. Exclusive: an existing lock is
/// another Git's (`AlreadyExists`). Written aside and linked into place, so
/// the lock is never seen without its owner's name.
pub(super) fn take_guard(admin: &Path, op: &OpId) -> io::Result<()> {
    let aside = admin.join(format!("index.lock.tadpole-{op}"));
    let _ = fs::remove_file(&aside);
    fs::write(&aside, guard_text(op))?;
    let linked = publish::link_exclusive(&aside, &admin.join("index.lock"));
    let _ = fs::remove_file(&aside);
    linked
}

/// Removes `index.lock` from `admin` only if `op` took it.
pub(in crate::clone) fn release_guard(admin: &Path, op: &OpId) -> io::Result<()> {
    if !holds_guard(admin, op) {
        return Ok(());
    }
    match fs::remove_file(admin.join("index.lock")) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Removes Git's `locked` file from `admin` only while it still says
/// [`INITIALIZING`]: a lock someone set with their own reason stays.
pub(in crate::clone) fn release_init_lock(admin: &Path) -> io::Result<()> {
    let file = admin.join("locked");
    match fs::read(&file) {
        Ok(b) if b.strip_suffix(b"\n").unwrap_or(&b) == INITIALIZING.as_bytes() => {
            match fs::remove_file(&file) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Why [`refresh_held`] did not run Git to the end.
pub(in crate::clone) enum HeldRefresh {
    Cancelled,
    /// A file operation failed: what, and the error.
    Io(&'static str, io::Error),
    /// The index lock is no longer the operation's: another Git may be
    /// writing the index, which is then left alone.
    NotOurs,
    Git(io::ErrorKind),
}

/// `git update-index -q --refresh` while operation `op` holds the index lock:
/// Git refreshes a private copy of the index, which then replaces the index,
/// as a lock holder does. Returns Git's own outcome; the index is replaced
/// only when Git exited 0 or 1 ("some file differs", status, not failure).
pub(in crate::clone) fn refresh_held(
    git: &Git,
    wt: &Path,
    admin: &Path,
    op: &OpId,
    cancel: Option<&AtomicBool>,
) -> Result<RunOut, HeldRefresh> {
    let index = admin.join("index");
    let private = admin.join(format!("index.tadpole-{op}"));
    let _ = fs::remove_file(&private);
    fs::hard_link(&index, &private).map_err(|e| HeldRefresh::Io("copy index", e))?;
    let run = run_git(
        &git.clone().env("GIT_INDEX_FILE", &private),
        wt,
        &["update-index", "-q", "--refresh"].map(OsStr::new),
        None,
        cancel,
    );
    let out = match run {
        Ok(o) => o,
        Err(e) => {
            let _ = fs::remove_file(&private);
            return Err(match e {
                RunError::Cancelled => HeldRefresh::Cancelled,
                RunError::Io(k) => HeldRefresh::Git(k),
            });
        }
    };
    if matches!(out.code, Some(0 | 1)) {
        if !holds_guard(admin, op) {
            let _ = fs::remove_file(&private);
            return Err(HeldRefresh::NotOurs);
        }
        // An index Git did not rewrite is still a link to the index itself:
        // the rename then does nothing and the extra link goes below.
        fs::rename(&private, &index).map_err(|e| HeldRefresh::Io("replace index", e))?;
    }
    let _ = fs::remove_file(&private);
    Ok(out)
}
