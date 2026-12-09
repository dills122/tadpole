//! R1 (rename to Tadpole): the daemon-only move of old-name state to the new names
//! (change request `docs/change-requests/r1-rename-to-tadpole.md`, section 3 and 7.4 to 7.6).
//!
//! STUB in the test-first commit: every function reports "nothing to do" so the tests in
//! `legacy_names_tests.rs` fail on their assertions. The next commit implements it.

use std::path::Path;

use crate::registry::Registry;

/// Result of looking at one repository's state directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoMove {
    NothingToDo,
    Moved,
    /// Nothing was touched; the text says why.
    NeedsAttention(String),
}

pub fn migrate_repo(_common_dir: &Path) -> RepoMove {
    RepoMove::NothingToDo
}

/// True when an old-name state entry is still present in `common_dir`.
pub fn legacy_state_present(_common_dir: &Path) -> bool {
    false
}

/// Moves every registered repository's state directory. Returns the repositories that could
/// not be moved, with the reason.
pub fn migrate_registered(_reg: &Registry) -> Vec<(String, String)> {
    Vec::new()
}

/// Result of looking at the per-user directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserDirMove {
    NothingToDo,
    Moved,
    /// An old daemon still answers on the old socket: nothing was changed.
    Refused(String),
    /// Both directories hold state: nothing was changed.
    NeedsAttention(String),
}

pub fn migrate_user_dir(_app_support: &Path) -> UserDirMove {
    UserDirMove::NothingToDo
}

/// Runs [`migrate_user_dir`] only when `socket` and `db` both sit directly in
/// `<home>/Library/Application Support/Tadpole`.
pub fn migrate_if_default(_home: &Path, _socket: &Path, _db: &Path) -> Result<UserDirMove, String> {
    Ok(UserDirMove::NothingToDo)
}
