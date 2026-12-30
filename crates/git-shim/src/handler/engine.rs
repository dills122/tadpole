//! Puts the clone backend's answer into the shim's terms.
//!
//! [`create`] is the only function that reads `CreateOutcome` and the error
//! `CloneBackend::create` returns. D3c made the outcome the core type
//! (`tadpole_core::types::CreateOutcome`, `Delegate(DelegateReason)`).
//!
//! # What may go to plain Git
//!
//! - `Delegate`, whatever its reason, and `NothingChanged`: no worktree was made.
//!   Where the backend had already registered one (a start point that moved, a
//!   cancel) it has taken it back; the branch may stay. `Busy` is always a
//!   cancel here, and then plain Git does not run after all: the shim ends by the
//!   signal first (`entry`).
//! - Never `Failed` or `Unknown`: something is there, or may be.
//! - An error that says nothing about when it happened may come from before or
//!   after registration. Only for such an error is [`leftovers`] asked, and
//!   "cannot tell" becomes `Unknown`. It sees that something is at the path or
//!   registered there, not who put it there: a registration left from before the
//!   request counts as well.
//!
//! The text of such an error is left out when the caller supplied indexed
//! settings, because it can repeat them.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use tadpole_core::clone::backend::{CloneBackend, CreateOptions};
use tadpole_core::types::{BackendError, CreateOutcome, CreateRequest, DelegateReason};

use super::git_calls::{git_read, stdout_of};
use crate::dispatch::Context;

/// How one backend call ended, in the shim's terms.
pub(super) enum Created {
    Yes,
    /// The backend declined with a typed reason and left no worktree.
    Delegate(DelegateReason),
    /// A refusal that left no worktree: before anything was registered, or after
    /// the backend took it back. The code is the spool's `why`.
    NothingChanged(&'static str),
    /// Work began and did not finish. `op` is the operation id, if any.
    Failed {
        op: Option<String>,
        no_space: bool,
        /// Why it stopped, from the backend's failure record.
        cause: Option<String>,
    },
    /// An error after which the shim cannot say whether anything exists.
    Unknown,
}

/// The one place that reads the backend's typed outcome (see the module docs).
pub(super) fn create(
    backend: &CloneBackend,
    req: &CreateRequest,
    opts: &CreateOptions,
    leftovers: &dyn Fn() -> Option<bool>,
    indexed_config: bool,
) -> Created {
    match backend.create(req, opts) {
        Ok(CreateOutcome::Created(_)) => Created::Yes,
        Ok(CreateOutcome::Delegate(reason)) => Created::Delegate(reason),
        // Refusals that left no worktree: Git reports the same condition itself. (`Busy`: a cancel.)
        Err(BackendError::PathExists { .. }) => Created::NothingChanged("refused_path_exists"),
        Err(BackendError::BranchInUse { .. }) => Created::NothingChanged("refused_branch_in_use"),
        Err(BackendError::InvalidRequest(_)) => Created::NothingChanged("refused_invalid_request"),
        Err(BackendError::VolumeOffline) => Created::NothingChanged("refused_volume_offline"),
        Err(BackendError::Busy) => Created::NothingChanged("refused_busy"),
        Err(BackendError::NeedsRecovery { op_id }) => Created::Failed {
            cause: backend.failure_cause(&req.repo, &op_id),
            op: Some(op_id.to_string()),
            no_space: false,
        },
        Err(other) => {
            let no_space = matches!(other, BackendError::NoSpace);
            // Anything else may have happened before or after registration:
            // plain Git runs only when nothing exists under the name.
            match leftovers() {
                Some(false) => Created::NothingChanged("refused_other"),
                Some(true) => Created::Failed {
                    op: None,
                    no_space,
                    // Before a journal exists, even a failed worktree list
                    // can reflect credentials in its stderr.
                    cause: (!no_space && !indexed_config).then(|| other.to_string()),
                },
                None => Created::Unknown,
            }
        }
    }
}

/// Whether anything exists for the request after a failed creation: the path,
/// or a registration of it. `None` when that cannot be read.
pub(super) fn leftovers(ctx: &Context, dir: &Path, path: &Path) -> Option<bool> {
    if std::fs::symlink_metadata(path).is_ok() {
        return Some(true);
    }
    let mut cmd = git_read(ctx, dir);
    cmd.args(["worktree", "list", "--porcelain"]);
    let out = stdout_of(ctx, cmd)?;
    Some(out.split(|b| *b == b'\n').any(|line| {
        line.strip_prefix(b"worktree ")
            .is_some_and(|p| Path::new(OsStr::from_bytes(p)) == path)
    }))
}
