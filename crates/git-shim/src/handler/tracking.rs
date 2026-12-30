//! What Git does about upstream tracking for a new branch.
//!
//! Nothing here writes a setting. The clone backend gives Git the start point as
//! typed and Git writes `branch.<new>.remote` and `branch.<new>.merge` itself.
//! The shim only has to say so in Git's words, and takes the request only for the
//! settings whose words were checked.
//!
//! # Order
//!
//! - [`tracking_plan`] is asked before the creation. For a remote-tracking start
//!   point it leaves a name that already has tracking settings to plain Git,
//!   because [`is_tracking`] later takes the setting it finds for one Git has
//!   just written.
//! - [`tracks_by_default`] and [`remote_maps`] matter for `--track` only, once the
//!   plan says the start point is a remote-tracking branch.
//! - [`is_tracking`] is asked after the creation. When it cannot tell, the line is
//!   left out.

use std::path::Path;

use super::git_calls::{git_read, run_read, stdout_of};
use crate::dispatch::Context;

/// Whether `branch.autoSetupMerge` leaves Git tracking a remote-tracking start
/// point without `--track`: unset, `true` or `always`.
pub(super) fn tracks_by_default(ctx: &Context, dir: &Path) -> bool {
    let mut cmd = git_read(ctx, dir);
    cmd.args(["config", "--get", "branch.autoSetupMerge"]);
    match run_read(ctx, cmd) {
        Some((Some(1), _)) => true,
        Some((Some(0), value)) => matches!(
            value.strip_suffix(b"\n").unwrap_or(&value),
            b"true" | b"always"
        ),
        _ => false,
    }
}

/// Whether a configured remote's fetch refspec maps `refs/remotes/<short>`.
/// Git ties explicit `--track` to that: for a remote-tracking ref nothing
/// fetches into, `--track` is a fatal error where the default just skips
/// tracking. Any refspec this does not understand (negative, several `*`)
/// counts as "not mapped" (a negative refspec anywhere vetoes all), so plain Git decides.
pub(super) fn remote_maps(ctx: &Context, dir: &Path, short: &str) -> bool {
    let mut cmd = git_read(ctx, dir);
    cmd.args(["config", "--get-regexp", r"^remote\..*\.fetch$"]);
    let Some((Some(0), out)) = run_read(ctx, cmd) else {
        return false;
    };
    let text = String::from_utf8_lossy(&out);
    let spec_of = |line: &str| line.split_once(' ').map(|(_, spec)| spec.to_owned());
    // A negative refspec can exclude a ref a positive one maps; Git checks them
    // together, and so would have to this, so any one is plain Git's.
    if text
        .lines()
        .filter_map(spec_of)
        .any(|spec| spec.starts_with('^'))
    {
        return false;
    }
    let full = format!("refs/remotes/{short}");
    text.lines().any(|line| {
        let Some((_, spec)) = line.split_once(' ') else {
            return false;
        };
        let spec = spec.strip_prefix('+').unwrap_or(spec);
        let Some((_, dst)) = spec.split_once(':') else {
            return false;
        };
        match dst.matches('*').count() {
            0 => dst == full,
            1 => {
                let (pre, post) = dst.split_once('*').unwrap_or((dst, ""));
                full.len() >= pre.len() + post.len()
                    && full.starts_with(pre)
                    && full.ends_with(post)
            }
            _ => false,
        }
    })
}

/// What Git will do about tracking for a new branch started at the typed start
/// point.
pub(super) enum Tracking {
    /// No "set up to track" line is possible: the start point is an object id,
    /// a tag, a detached `HEAD`, or a local branch with no tracking setting.
    Off,
    /// The start point is a remote-tracking branch (`short` is its name without
    /// `refs/remotes/`, `origin/main`). Git sets up tracking, or not, by
    /// `branch.autoSetupMerge`; the backend gives Git the start point as typed,
    /// so Git itself writes the configuration. Only the line it prints is the
    /// shim's: Git's words, once the worktree exists.
    Remote { short: String },
    /// Plain Git does this: the code is the spool's `why`.
    Decline(&'static str),
}

/// Oldest Git whose "set up to track" wording was checked against this shim
/// (`git version 2.50.1` in the twin tests of `clone_create.rs` [measured]; the
/// wording alone on `2.54.0`, run by hand [measured]).
/// Earlier versions word it differently ("... track remote branch ... from ...").
pub(super) const MIN_TRACKING_WORDING_GIT: (u32, u32) = (2, 50);

/// The tracking plan for `-b <new> <path> <typed>`; `None` when it could not be
/// determined.
pub(super) fn tracking_plan(ctx: &Context, dir: &Path, typed: &str, new: &str) -> Option<Tracking> {
    let mut cmd = git_read(ctx, dir);
    // No `--end-of-options`: this mode would echo it. The parser never hands
    // over a commit-ish that starts with `-`.
    if typed.starts_with('-') {
        return None;
    }
    cmd.args(["rev-parse", "--symbolic-full-name"]).arg(typed);
    let out = stdout_of(ctx, cmd)?;
    let name = String::from_utf8(out).ok()?;
    let name = name.trim_end_matches('\n');
    if name.is_empty() {
        // An object id, not a ref: nothing to track.
        return Some(Tracking::Off);
    }
    if name.contains('\n') {
        // Ambiguous: more than one ref answers to the name.
        return Some(Tracking::Decline("tracking_possible"));
    }
    if let Some(short) = name.strip_prefix("refs/remotes/") {
        return remote_plan(ctx, dir, short, new);
    }
    if name.starts_with("refs/heads/") {
        let mut cmd = git_read(ctx, dir);
        cmd.args(["config", "--get", "branch.autoSetupMerge"]);
        // Exit 1 means "not set"; anything set can change what Git prints.
        return match run_read(ctx, cmd)?.0 {
            Some(0) => Some(Tracking::Decline("tracking_possible")),
            Some(1) => Some(Tracking::Off),
            _ => None,
        };
    }
    Some(Tracking::Off)
}

/// A remote-tracking start point (`short` is `origin/main`; `rev-parse
/// --symbolic-full-name` already resolved a symbolic ref such as `origin/HEAD`,
/// and Git names the same branch). The shim words Git's line itself only for the
/// settings it has checked against Git's output; any other is plain Git's.
fn remote_plan(ctx: &Context, dir: &Path, short: &str, new: &str) -> Option<Tracking> {
    // `branch.autoSetupMerge`: unset and `true`, `always`, `false`, `simple` are
    // the checked values. `inherit` makes Git warn on stderr; anything else is
    // Git's to judge.
    let mut cmd = git_read(ctx, dir);
    cmd.args(["config", "--get", "branch.autoSetupMerge"]);
    match run_read(ctx, cmd)? {
        (Some(1), _) => {}
        (Some(0), value) => match value.strip_suffix(b"\n").unwrap_or(&value) {
            b"true" | b"always" | b"false" | b"simple" => {}
            _ => return Some(Tracking::Decline("tracking_setting")),
        },
        _ => return None,
    }
    // `branch.autoSetupRebase` adds "by rebasing" and a rebase setting.
    let mut cmd = git_read(ctx, dir);
    cmd.args(["config", "--get", "branch.autoSetupRebase"]);
    match run_read(ctx, cmd)?.0 {
        Some(1) => {}
        Some(0) => return Some(Tracking::Decline("tracking_rebase")),
        _ => return None,
    }
    // Tracking settings already present for the new name are Git's to keep or
    // replace; and the shim reads "tracking was set up" from what Git wrote.
    for key in ["remote", "merge"] {
        let mut cmd = git_read(ctx, dir);
        cmd.args(["config", "--get-all"])
            .arg(format!("branch.{new}.{key}"));
        match run_read(ctx, cmd)?.0 {
            Some(1) => {}
            Some(0) => return Some(Tracking::Decline("branch_config_present")),
            _ => return None,
        }
    }
    let mut cmd = git_read(ctx, dir);
    cmd.arg("--version");
    let out = stdout_of(ctx, cmd)?;
    let version = std::str::from_utf8(&out).ok()?;
    match git_version(version) {
        Some(v) if v >= MIN_TRACKING_WORDING_GIT => Some(Tracking::Remote {
            short: short.to_owned(),
        }),
        Some(_) => Some(Tracking::Decline("git_version_unverified")),
        None => None,
    }
}

/// `(major, minor)` of `git version 2.50.1 (Apple Git-155)`.
pub(super) fn git_version(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.trim().strip_prefix("git version ")?.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts
        .next()?
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()?;
    Some((major, minor))
}

/// Whether Git set up tracking for `branch`: it writes `branch.<name>.merge`.
pub(super) fn is_tracking(ctx: &Context, dir: &Path, branch: &str) -> bool {
    let mut cmd = git_read(ctx, dir);
    cmd.args(["config", "--get"])
        .arg(format!("branch.{branch}.merge"));
    matches!(run_read(ctx, cmd), Some((Some(0), _)))
}
