//! Puts the clone backend's answer into the shim's terms.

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
    /// The backend declined with a typed reason; nothing was changed.
    Delegate(DelegateReason),
    /// A refusal before anything was registered; nothing was changed. The code
    /// is the spool's `why`.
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
        // Refused before registration: Git reports the same condition itself.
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
