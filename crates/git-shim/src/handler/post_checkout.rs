//! Runs the repository's `post-checkout` hook the way `git worktree add` does.
//!
//! # Order
//!
//! - Before the creation, `attempt` asks the backend which file Git would run,
//!   and [`show_prefix`] asks what Git would put in the hook's `GIT_PREFIX`.
//!   Either can be in doubt, and until the creation plain Git can still take the
//!   request.
//! - [`run_post_checkout`] comes last but for the dependency hook: after the
//!   worktree is complete, after Git's lines and after `--lock`. Nothing is rolled
//!   back when the hook fails; its status is the add's.
//!
//! The cancel token goes along: when a signal arrives while core's
//! `post_checkout::run` waits for the hook, it tries to stop the hook with SIGTERM
//! and goes on waiting for it. A signal that came earlier, while Git's lines were
//! printed, say, does not stop the hook. Both guard variables are set, so a `git` the hook starts through `PATH` passes straight through a shim.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use tadpole_core::clone::post_checkout::{self, HookRun, HookStatus};

use super::git_calls::{git_read, stdout_of};
use crate::dispatch::Context;
use crate::guard::{LEGACY_MARKER_ENV, MARKER_ENV};

/// What Git puts in a hook's `GIT_PREFIX` for a command given in `dir`: the
/// directory below the top of its worktree with a trailing slash, empty at the
/// top or inside the Git directory [measured against `worktree add`, #630].
/// `None` when Git cannot tell.
pub(super) fn show_prefix(ctx: &Context, dir: &Path) -> Option<OsString> {
    let mut cmd = git_read(ctx, dir);
    cmd.args(["rev-parse", "--show-prefix"]);
    let out = stdout_of(ctx, cmd)?;
    let line = out.strip_suffix(b"\n")?;
    Some(OsStr::from_bytes(line).to_os_string())
}

/// Runs the hook as `git worktree add` does and returns the status the add exits
/// with. A hook that cannot be started gives an `error:` line and 255.
pub(super) fn run_post_checkout(
    ctx: &Context,
    hook: &Path,
    prefix: &OsStr,
    worktree: &Path,
    commit: &str,
) -> u8 {
    let marker = [
        (OsString::from(MARKER_ENV), ctx.child_marker.clone()),
        (OsString::from(LEGACY_MARKER_ENV), ctx.child_marker.clone()),
    ];
    let run = HookRun {
        hook,
        worktree,
        commit,
        git_program: &ctx.real_git,
        git_config: &ctx.globals.config,
        prefix,
        extra_env: &marker,
        cancel: Some(&ctx.cancel),
    };
    match post_checkout::run(&run) {
        Ok(HookStatus::Exited(code)) => u8::try_from(code).unwrap_or(255),
        Ok(HookStatus::Signaled(sig)) => {
            eprintln!("error: {} died of signal {sig}", hook.display());
            u8::try_from(128 + sig).unwrap_or(255)
        }
        Err(e) => {
            eprintln!("error: cannot run {}: {e}", hook.display());
            255
        }
    }
}
