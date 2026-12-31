//! Runs the pinned Git and puts what it says into types.
//!
//! The Git children this backend starts itself go through [`run_git`]: they get
//! the pinned Git's environment policy, are fed and drained at the same time, and
//! can be stopped by a cancel token. Plain lookups use the wrappers in
//! [`crate::git`].

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use crate::git::{wait_or_cancel_polling, Git, GitError, Waited, Worktree};
use crate::types::BackendError;

pub(super) fn map_git(context: &str, e: &GitError) -> BackendError {
    match e {
        GitError::Spawn { kind, .. } | GitError::Io { kind, .. } => BackendError::Io {
            kind: *kind,
            context: context.to_owned(),
        },
        GitError::Failed { stderr, .. } if stderr.contains("No space left on device") => {
            BackendError::NoSpace
        }
        other => BackendError::Internal(format!("{context}: {other}")),
    }
}

pub(in crate::clone) enum RunError {
    Cancelled,
    Io(io::ErrorKind),
}

pub(in crate::clone) struct RunOut {
    pub(in crate::clone) code: Option<i32>,
    pub(in crate::clone) stdout: Vec<u8>,
    pub(in crate::clone) stderr: String,
}

/// How often a cancellable [`run_git`] looks at its child and its token. Every
/// Git call of a creation can wait up to this long after Git exits (E1b).
const RUN_POLL: Duration = Duration::from_millis(2);

/// Runs the pinned Git with its environment policy, feeding `stdin`. If
/// `cancel` is set while it runs, Git's whole process group gets SIGTERM and,
/// after a grace, SIGKILL (see `Git::run`).
pub(in crate::clone) fn run_git(
    git: &Git,
    cwd: &Path,
    args: &[&OsStr],
    stdin: Option<&[u8]>,
    cancel: Option<&AtomicBool>,
) -> Result<RunOut, RunError> {
    let mut cmd = Command::new(git.spawn_path());
    cmd.current_dir(cwd)
        .env_clear()
        .envs(git.child_env())
        .args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if cancel.is_some() {
        // Its own process group, so a cancel reaches everything it started.
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().map_err(|e| RunError::Io(e.kind()))?;
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let mut in_pipe = child.stdin.take();
    let (status, stdout, stderr) = std::thread::scope(|s| {
        let out = s.spawn(move || {
            let mut buf = Vec::new();
            if let Some(p) = out_pipe.as_mut() {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        });
        let err = s.spawn(move || {
            let mut buf = Vec::new();
            if let Some(p) = err_pipe.as_mut() {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        });
        if let (Some(mut pipe), Some(data)) = (in_pipe.take(), stdin) {
            s.spawn(move || {
                // Git may exit before reading everything.
                let _ = pipe.write_all(data);
            });
        }
        let status = match cancel {
            // Nothing can ask for a kill: block until the child exits instead
            // of polling for it (E1b: a poll adds up to its interval to every
            // one of the creation's Git processes).
            None => Some(child.wait()),
            // SIGTERM to the whole group, then SIGKILL after a grace, as every
            // other cancellable Git run: Git removes its own half-made work
            // (`worktree add` its new directories, any Git its lock files) on
            // SIGTERM, never on SIGKILL, and a helper it started that still
            // holds the output pipes cannot keep this call waiting.
            // Polled every 2 ms, as before (E1b).
            Some(cancel) => match wait_or_cancel_polling(&mut child, cancel, RUN_POLL) {
                Ok(Waited::Exited(st)) => Some(Ok(st)),
                Ok(Waited::Cancelled) => None,
                Err(e) => Some(Err(e)),
            },
        };
        (
            status,
            out.join().unwrap_or_default(),
            err.join().unwrap_or_default(),
        )
    });
    match status {
        None => Err(RunError::Cancelled),
        Some(Err(e)) => Err(RunError::Io(e.kind())),
        Some(Ok(st)) => Ok(RunOut {
            code: st.code(),
            stdout,
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        }),
    }
}

/// `path NUL path NUL ...` for `-z --stdin`.
pub(in crate::clone) fn nul_list(paths: &[PathBuf]) -> Vec<u8> {
    let mut out = Vec::new();
    for p in paths {
        out.extend_from_slice(p.as_os_str().as_bytes());
        out.push(0);
    }
    out
}

/// The first few lines of Git's stderr on one line, bounded.
pub(super) fn stderr_summary(stderr: &str) -> String {
    let joined = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(4)
        .collect::<Vec<_>>()
        .join(" | ");
    if joined.is_empty() {
        return "Git printed nothing".to_owned();
    }
    let mut end = joined.len().min(500);
    while !joined.is_char_boundary(end) {
        end -= 1;
    }
    joined[..end].to_owned()
}

/// Git's own transient refusals: another process holds a lock Git wanted.
pub(super) fn is_transient_git_lock(message: &str) -> bool {
    message.contains("Unable to create") && message.contains(".lock")
        || message.contains("cannot lock ref")
        || message.contains("could not lock")
        || message.contains("another git process")
}

/// The registered worktrees and a directory Git can run in. For a repository
/// with no existing checkout the anchor is the Git directory itself and the
/// returned list is empty.
pub(in crate::clone) fn anchor_of(
    git: &Git,
    common: &Path,
) -> Result<(Vec<Worktree>, PathBuf), BackendError> {
    let listed = git
        .worktree_list(common)
        .map_err(|e| map_git("list worktrees", &e))?;
    let anchor = listed
        .iter()
        .find(|w| !matches!(w.head, crate::git::WorktreeHead::Bare) && w.path.is_dir())
        .map(|w| w.path.clone());
    match anchor {
        Some(a) => Ok((listed, a)),
        None => Ok((Vec::new(), common.to_path_buf())),
    }
}

pub(super) fn check_branch_name(
    git: &Git,
    common: &Path,
    name: &str,
    cancel: Option<&AtomicBool>,
) -> Result<(), BackendError> {
    let invalid = || BackendError::InvalidRequest(format!("invalid branch name: {name:?}"));
    if name.is_empty() || name.starts_with('-') || name.contains('\0') {
        return Err(invalid());
    }
    let out = run_git(
        git,
        common,
        &["check-ref-format", "--branch", name].map(OsStr::new),
        None,
        cancel,
    )
    .map_err(|e| match e {
        RunError::Io(kind) => BackendError::Io {
            kind,
            context: "check branch name".into(),
        },
        RunError::Cancelled => BackendError::Busy,
    })?;
    if out.code == Some(0) {
        Ok(())
    } else {
        Err(invalid())
    }
}

pub(super) fn branch_exists(
    git: &Git,
    cwd: &Path,
    name: &str,
    cancel: Option<&AtomicBool>,
) -> Result<bool, BackendError> {
    let full = format!("refs/heads/{name}");
    let out = run_git(
        git,
        cwd,
        &["rev-parse", "--verify", "--quiet", full.as_str()].map(OsStr::new),
        None,
        cancel,
    )
    .map_err(|e| match e {
        RunError::Cancelled => BackendError::Busy,
        RunError::Io(_) => BackendError::Internal("check branch".into()),
    })?;
    Ok(out.code == Some(0))
}
