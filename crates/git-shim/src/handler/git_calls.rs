//! Runs the pinned Git for the handler and puts what it says into types.
//!
//! The handler has two ways, both with the pinned Git and both guard variables:
//!
//! - [`git_read`], run by [`run_read`], [`run_read_stderr`] or [`stdout_of`], for
//!   the handler's own short questions. The child keeps the caller's environment
//!   and gets the caller's `-c` options. One write goes this way too:
//!   `git worktree lock`, in `attempt`.
//! - `Context::git`, core's runner, for the clone backend and the dependency
//!   hook. Core drops the settings a caller puts in the environment (`GIT_CONFIG`,
//!   `GIT_CONFIG_PARAMETERS`, `GIT_CONFIG_COUNT` with its keys and values); the
//!   indexed ones the shim has checked are put back here. The `-c` options are not in it: the
//!   backend is given them separately.
//!
//! # Rules of a run
//!
//! - The cancel token is looked at before the child starts and again and again
//!   while it runs. On a cancel the shim tries to kill the child's whole process
//!   group (SIGKILL), waits for the child, and the answer is `None`.
//! - Only one of the child's two output streams is kept. A thread reads it while
//!   the child runs, so a full pipe cannot hold the child up.
//! - `None` means "could not tell". Before a creation every caller makes a
//!   pass-through of it.

use std::ffi::OsStr;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use tadpole_core::git::Git;
use tadpole_core::types::CommitId;

use crate::dispatch::Context;
use crate::guard::{LEGACY_MARKER_ENV, MARKER_ENV};

impl Context {
    /// The same pinned runner for the clone backend and the optional deps hook.
    pub(super) fn git(&self) -> Git {
        self.indexed
            .apply(Git::new())
            .program(&self.real_git)
            .env(MARKER_ENV, &self.child_marker)
            .env(LEGACY_MARKER_ENV, &self.child_marker)
            .with_cancel(self.cancel.clone())
    }
}

/// A Git command for reads: the pinned Git, the caller's `-c` overrides, the
/// recursion marker, no optional locks, nothing on stdin or stderr.
pub(super) fn git_read(ctx: &Context, dir: &Path) -> Command {
    let mut cmd = Command::new(&ctx.real_git);
    cmd.current_dir(dir)
        .env(MARKER_ENV, &ctx.child_marker)
        .env(LEGACY_MARKER_ENV, &ctx.child_marker)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .arg("--no-optional-locks");
    for c in &ctx.globals.config {
        cmd.arg("-c").arg(c);
    }
    cmd
}

/// How often a running read-only Git is checked against the cancel token.
const POLL: std::time::Duration = std::time::Duration::from_millis(10);

/// Runs `cmd` to completion and returns its exit code and stdout. Stops it, and
/// returns `None`, as soon as the shim's cancel token is set (SIGINT or SIGTERM,
/// item E22): the child leads its own process group and the whole group is
/// killed, so nothing outlives the shim.
pub(super) fn run_read(ctx: &Context, cmd: Command) -> Option<(Option<i32>, Vec<u8>)> {
    run_read_stream(ctx, cmd, false)
}

/// [`run_read`], keeping standard error instead of standard output.
pub(super) fn run_read_stderr(ctx: &Context, mut cmd: Command) -> Option<(Option<i32>, Vec<u8>)> {
    cmd.stdout(Stdio::null()).stderr(Stdio::piped());
    run_read_stream(ctx, cmd, true)
}

fn run_read_stream(
    ctx: &Context,
    mut cmd: Command,
    stderr: bool,
) -> Option<(Option<i32>, Vec<u8>)> {
    use std::os::unix::process::CommandExt;
    use std::sync::atomic::Ordering;
    if ctx.cancel.load(Ordering::SeqCst) {
        return None;
    }
    cmd.process_group(0);
    let mut child = cmd.spawn().ok()?;
    let mut pipe: Box<dyn Read + Send> = if stderr {
        Box::new(child.stderr.take()?)
    } else {
        Box::new(child.stdout.take()?)
    };
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = pipe.read_to_end(&mut buf);
        buf
    });
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) => {}
            Err(_) => return None,
        }
        if ctx.cancel.load(Ordering::SeqCst) {
            if let Ok(pid) = i32::try_from(child.id()) {
                // SAFETY: signals the child's own process group, which this
                // function created above.
                unsafe { libc::kill(-pid, libc::SIGKILL) };
            }
            let _ = child.wait();
            let _ = reader.join();
            return None;
        }
        std::thread::sleep(POLL);
    };
    Some((code, reader.join().ok()?))
}

/// Runs `cmd`; `Some(stdout)` only on exit status 0 (see [`run_read`]).
pub(super) fn stdout_of(ctx: &Context, cmd: Command) -> Option<Vec<u8>> {
    match run_read(ctx, cmd)? {
        (Some(0), out) => Some(out),
        _ => None,
    }
}

/// The Git common directory and whether the repository is bare.
pub(super) fn repo_facts(ctx: &Context, dir: &Path) -> Option<(PathBuf, bool)> {
    read_repo_facts(ctx, git_read(ctx, dir))
}

pub(super) fn read_repo_facts(ctx: &Context, mut cmd: Command) -> Option<(PathBuf, bool)> {
    cmd.args([
        "rev-parse",
        "--path-format=absolute",
        "--git-common-dir",
        "--is-bare-repository",
    ]);
    let out = stdout_of(ctx, cmd)?;
    let text = out.strip_suffix(b"\n")?;
    let mut lines = text.split(|b| *b == b'\n');
    let common = lines.next()?;
    let bare = lines.next()?;
    if lines.next().is_some() || common.is_empty() {
        return None;
    }
    let common = PathBuf::from(OsStr::from_bytes(common));
    if !common.is_absolute() {
        return None;
    }
    let bare = match bare {
        b"true" => true,
        b"false" => false,
        _ => return None,
    };
    Some((common, bare))
}

/// The commit `typed` names, as a full object id. `None` when it names none:
/// Git then says so itself.
pub(super) fn resolve_commit(ctx: &Context, dir: &Path, typed: &str) -> Option<CommitId> {
    let spec = format!("{typed}^{{commit}}");
    let mut cmd = git_read(ctx, dir);
    cmd.args(["rev-parse", "--verify", "--quiet", "--end-of-options"])
        .arg(&spec);
    let out = stdout_of(ctx, cmd)?;
    let id = std::str::from_utf8(&out).ok()?.trim_end_matches('\n');
    let valid = matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit());
    valid.then(|| CommitId::new(id))
}
