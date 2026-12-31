//! One running creation: its journal, its cancel switch and the way it runs Git.
//!
//! # Order
//!
//! [`Cx::step`] journals `Intent`, looks at the cancel token, runs the step, then
//! journals `Done`. A failure or a cancel leaves the `Intent` as the last word on
//! the step. Recovery reads that together with the disk, and the disk decides how
//! far the step got. Two steps journal their own lines: `register`, because an
//! `Intent` that cannot be written there means the record must go again, and
//! `finish`, because its `Done` belongs between the marker and the removal of the
//! record.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use crate::clone::backend::git_calls::{is_transient_git_lock, run_git, stderr_summary, RunError};
use crate::clone::backend::{CancelToken, CloneBackend};
use crate::clone::journal::{write_failure_cause, FileJournal};
use crate::clone::publish::{self, Layout};
use crate::git::Git;
use crate::types::{BackendError, CommitId, JournalState, OpId};

/// Why a step after registration stopped.
#[derive(Debug)]
pub(super) enum Fail {
    Cancelled,
    NoSpace,
    Other(String),
    /// Something this operation did not write occupies a name it needed
    /// (E20). Those names are untouched; the operation stops and stays
    /// visible as unfinished. The names are kept for the day `BackendError`
    /// (frozen) can carry them; today the caller learns only `NeedsRecovery`.
    Preserved(Vec<PathBuf>),
    /// The start point moved between eligibility and registration: Git
    /// registered the worktree at a commit other than the one the clone set
    /// was planned for. `register` took its own registration back; the request
    /// belongs to plain Git.
    StartMoved,
}

impl Fail {
    /// The cause in words, for the failure record. No file contents.
    fn describe(&self) -> String {
        match self {
            Fail::Cancelled => "cancelled".to_owned(),
            Fail::NoSpace => "no space left on the device".to_owned(),
            Fail::Other(m) => m.clone(),
            Fail::Preserved(paths) => format!(
                "{} path(s) hold something this operation did not write; they were left untouched",
                paths.len()
            ),
            Fail::StartMoved => {
                "the start point moved while the worktree was registered".to_owned()
            }
        }
    }
}

impl From<publish::MoveError> for Fail {
    fn from(e: publish::MoveError) -> Self {
        if e.no_space {
            Fail::NoSpace
        } else {
            Fail::Other(e.what)
        }
    }
}

impl From<BackendError> for Fail {
    fn from(e: BackendError) -> Self {
        match e {
            BackendError::NoSpace => Fail::NoSpace,
            other => Fail::Other(other.to_string()),
        }
    }
}

pub(super) struct Cx<'a> {
    pub(super) backend: &'a CloneBackend,
    pub(super) git: &'a Git,
    pub(super) op: OpId,
    pub(super) journal: FileJournal,
    pub(super) common: PathBuf,
    pub(super) cancel: Option<CancelToken>,
    pub(super) layout: Layout,
    pub(super) branch_args: BranchArgs,
}

/// How registration names a new branch to Git.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct BranchArgs {
    /// `-B` rather than `-b`.
    pub(super) force: bool,
    /// `--no-track`.
    pub(super) no_track: bool,
    /// The branch existed under the lock before registration (`-B` resets it):
    /// a take-back never deletes it.
    pub(super) existed: bool,
}

impl Cx<'_> {
    // A Git wrapper can echo credentials. Preserve transient-lock handling
    // without copying any child text into the failure record or explain line.
    pub(super) fn git_diagnostic(&self, stderr: &str) -> String {
        if !self.backend.git.has_explicit_config_count() {
            return stderr_summary(stderr);
        }
        if is_transient_git_lock(stderr) {
            return "could not lock".into();
        }
        "Git output omitted to keep injected settings private".into()
    }

    pub(super) fn intent(&self, step: &str) -> Result<(), BackendError> {
        self.journal.append(&self.op, step, JournalState::Intent)?;
        #[cfg(test)]
        if let Some(h) = self.backend.step_hook.lock().unwrap().as_ref() {
            h(step);
        }
        Ok(())
    }

    pub(super) fn done(&self, step: &str) -> Result<(), BackendError> {
        self.journal.append(&self.op, step, JournalState::Done)?;
        #[cfg(test)]
        if let Some(h) = self.backend.done_hook.lock().unwrap().as_ref() {
            h(step);
        }
        Ok(())
    }

    /// Test seam: a point inside a step's body (see `point_hook`).
    #[cfg_attr(not(test), allow(unused_variables))]
    pub(super) fn hook(&self, point: &str) {
        #[cfg(test)]
        if let Some(h) = self.backend.point_hook.lock().unwrap().as_ref() {
            h(point);
        }
    }

    pub(super) fn cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::SeqCst))
    }

    pub(super) fn check(&self) -> Result<(), Fail> {
        if self.cancelled() {
            Err(Fail::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Journals `Intent`, runs `body`, journals `Done`. A failure leaves the
    /// `Intent` as the last word on the step.
    pub(super) fn step<T>(
        &self,
        name: &str,
        body: impl FnOnce() -> Result<T, Fail>,
    ) -> Result<T, Fail> {
        self.intent(name)?;
        self.check()?;
        let out = body()?;
        self.done(name)?;
        Ok(out)
    }

    /// Runs Git; stopped on cancel, `NoSpace` on a full disk.
    pub(super) fn git(
        &self,
        cwd: &Path,
        args: &[&OsStr],
        stdin: Option<&[u8]>,
    ) -> Result<Vec<u8>, Fail> {
        self.git_as(self.git, cwd, args, stdin)
    }

    pub(super) fn git_as(
        &self,
        git: &Git,
        cwd: &Path,
        args: &[&OsStr],
        stdin: Option<&[u8]>,
    ) -> Result<Vec<u8>, Fail> {
        match run_git(git, cwd, args, stdin, self.cancel.as_deref()) {
            Ok(out) if out.code == Some(0) => Ok(out.stdout),
            Ok(out) if out.stderr.contains("No space left on device") => Err(Fail::NoSpace),
            Ok(out) => Err(Fail::Other(format!(
                "git {} exited {}: {}",
                args.first()
                    .map(|a| a.to_string_lossy())
                    .unwrap_or_default(),
                out.code
                    .map_or_else(|| "by a signal".to_owned(), |c| c.to_string()),
                self.git_diagnostic(&out.stderr)
            ))),
            Err(RunError::Cancelled) => Err(Fail::Cancelled),
            Err(RunError::Io(k)) => Err(Fail::Other(format!("git io error: {k}"))),
        }
    }

    pub(super) fn git_head(&self, wt: &Path) -> Option<CommitId> {
        self.git.rev_parse(wt, "HEAD").ok().flatten()
    }

    /// Writes why the operation stopped next to its journal, so the caller and
    /// `doctor` can say it in words. Diagnostic only.
    pub(super) fn record_cause(&self, fail: &Fail) {
        write_failure_cause(&self.common, &self.op, &fail.describe());
    }
}
