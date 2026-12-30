//! Runs one supported `worktree add`, from the first gate to the exit status.
//!
//! # Order
//!
//! 1. **Gates, which only read:** the repository, bare, the marker, the names as
//!    UTF-8, the path, the message locale, a cancel, the automatic branch name,
//!    the commit, `-B`, tracking, `--track`. The first that says no decides the
//!    recorded code. The marker is read before a bare repository is turned away,
//!    because without it that decline would not reach the spool (`record`).
//! 2. **The `post-checkout` hook** Git would run, and its `GIT_PREFIX`. Still only
//!    reading; any doubt passes through. Where the caller disabled file hooks,
//!    this also changes the Git that step 3 and the dependency hook use, and may
//!    name the checkout step 4 registers from.
//! 3. **Settle** what a dead process left unfinished. Unless file hooks are
//!    disabled, the backend that would settle is asked first whether that could
//!    run a hook the caller's Git would not; then it waits. The result of
//!    settling is dropped and the request goes on.
//! 4. **Create** (`engine`). Of its answers only `Delegate` and `NothingChanged`
//!    still pass through.
//! 5. **After a creation:** record it, ask whether Git set up tracking, print
//!    Git's lines (not with `-q`), lock for `--lock`, run the hook, then the
//!    dependency hook. A lock that fails ends the add with 128 and a hook that
//!    fails with its status; what would come next is skipped and the worktree
//!    stays. **After a failure:** record it, print one `fatal:` line, 128.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use tadpole_core::clone::backend::{CloneBackend, CreateOptions, RepoResolver};
use tadpole_core::clone::post_checkout::HookLookup;
use tadpole_core::types::{BackendError, CommitId, CreateRequest, RepoId, Target};

use super::branch::{auto_branch_is_new, auto_branch_name, reset_plan, AutoBranch};
use super::engine::{create, leftovers, Created};
use super::git_calls::{git_read, repo_facts, resolve_commit, run_read};
use super::marker::Marker;
use super::post_checkout::{run_post_checkout, show_prefix};
use super::record::Rec;
use super::tracking::{is_tracking, remote_maps, tracking_plan, tracks_by_default, Tracking};
use super::words::{announce, messages_in_english};
use crate::dispatch::Context;
use crate::parse::{AddTarget, WorktreeAdd};
use crate::report::{delegate_wire_name, Form, Outcome};

// Test-only seam for the cancellation window: run once immediately before the
// handler consults the cancel token. A unit test can deliver a cancellation
// deterministically between the repository read and that check; a real signal
// cannot be timed there. Only compiled for this crate's tests, so production
// behaviour is unchanged.
#[cfg(test)]
thread_local! {
    pub(super) static BEFORE_CANCEL: std::cell::RefCell<Option<fn(&Context)>> =
        const { std::cell::RefCell::new(None) };
}

/// Exit status of a failure after work began, as Git's own `fatal:`.
const EXIT_FATAL: u8 = 128;

/// Resolves the one repository the shim already found.
struct FixedResolver {
    common: PathBuf,
}

impl RepoResolver for FixedResolver {
    fn common_dir(&self, _repo: &RepoId) -> Result<PathBuf, BackendError> {
        Ok(self.common.clone())
    }
}

/// Locks `path` with the reason Git uses for `--lock` when none is given.
fn lock_worktree(ctx: &Context, dir: &Path, path: &Path, reason: Option<&OsStr>) -> bool {
    let mut cmd = git_read(ctx, dir);
    cmd.args(["worktree", "lock", "--reason"])
        .arg(reason.unwrap_or_else(|| OsStr::new("added with --lock")))
        .arg(path);
    matches!(run_read(ctx, cmd), Some((Some(0), _)))
}

/// `Some(exit status)` when this process finished the request, `None` to pass
/// through. Before a `None` this request has made no worktree that is still
/// there, but an earlier unfinished one may have been settled (step 3 above).
pub(super) fn attempt(ctx: &Context, add: &WorktreeAdd, rec: &mut Rec) -> Option<u8> {
    let dir = ctx.globals.base_dir(&ctx.cwd);
    // The repository, and whether it is ours to take over. One Git call.
    let Some((common, is_bare)) = repo_facts(ctx, &dir) else {
        return rec.decline("repo_unreadable");
    };
    let marker = rec.enable_if_marked(&common);
    if is_bare {
        return rec.decline("bare_repository");
    }
    match marker {
        Marker::Enabled => {}
        Marker::Paused => return rec.decline("paused"),
        Marker::Off => return rec.decline("not_enrolled"),
    }
    // What the request names: the commit-ish as typed (`None` is Git's
    // implicit `HEAD`), the branch, and which form it was.
    let (typed, explicit_branch, form) = match &add.target {
        AddTarget::Detached { commit } => (commit.as_deref(), None, None),
        AddTarget::NewBranch { name, commit } => (commit.as_deref(), Some(name.as_os_str()), None),
        AddTarget::AutoBranch => (None, None, Some(Form::AutoBranch)),
    };
    let Some(typed_commit) = (match typed {
        None => Some("HEAD"),
        Some(c) => c.to_str(),
    }) else {
        return rec.decline("not_utf8");
    };
    let form = form.unwrap_or(if typed.is_some() {
        Form::ExplicitCommit
    } else {
        Form::ImplicitHead
    });
    let mut branch: Option<String> = match explicit_branch {
        None => None,
        Some(n) => match n.to_str() {
            Some(n) => Some(n.to_owned()),
            None => return rec.decline("not_utf8"),
        },
    };

    let Some(worktree_path) = absolute_path(&dir, &add.path) else {
        return rec.decline("path_form");
    };

    if !messages_in_english(&|name| std::env::var_os(name)) {
        return rec.decline("message_locale");
    }
    #[cfg(test)]
    BEFORE_CANCEL.with(|hook| {
        if let Some(hook) = *hook.borrow() {
            hook(ctx);
        }
    });
    if ctx.cancel.load(std::sync::atomic::Ordering::SeqCst) {
        return rec.decline("cancelled");
    }

    if form == Form::AutoBranch {
        // `add <path>`: Git names the branch after the path's last component and
        // checks an existing branch out instead. Only a new, plainly named
        // branch is ours.
        let name = match auto_branch_name(&add.path) {
            Some(n) => n,
            None => return rec.decline("not_utf8"),
        };
        match auto_branch_is_new(ctx, &dir, &name) {
            Some(AutoBranch::New) => {}
            Some(AutoBranch::Invalid) => return rec.decline("branch_name_invalid"),
            Some(AutoBranch::Exists) => return rec.decline("branch_exists"),
            Some(AutoBranch::RemoteHasIt) => return rec.decline("remote_branch_guess"),
            None => return rec.decline("repo_unreadable"),
        }
        branch = Some(name);
    }

    // The request, resolved here so the backend works on object ids.
    let Some(commit) = resolve_commit(ctx, &dir, typed_commit) else {
        return rec.decline("not_resolvable");
    };
    // Git resolves a symbolic `HEAD` to its branch when it sets up tracking, so the
    // implicit start point is checked like any typed one.
    let mut tracking = Tracking::Off;
    // `-B`: whether Git will reset an existing branch, and from where, for its
    // "Preparing worktree" line.
    let mut reset_from: Option<CommitId> = None;
    if add.reset_branch {
        let Some(name) = &branch else {
            return rec.decline("unsupported_form");
        };
        match reset_plan(ctx, &dir, name) {
            Some(Ok(from)) => reset_from = from,
            Some(Err(why)) => return rec.decline(why),
            None => return rec.decline("repo_unreadable"),
        }
    }
    // `--no-track`: Git sets up no upstream, whatever the start point and settings.
    if let Some(name) = branch.as_ref().filter(|_| !add.no_track) {
        match tracking_plan(ctx, &dir, typed_commit, name) {
            Some(Tracking::Decline(why)) => return rec.decline(why),
            Some(plan) => tracking = plan,
            None => return rec.decline("tracking_unknown"),
        }
    }
    // `--track` equals the default only where Git already tracks a remote-tracking
    // start point that a remote's fetch refspec maps; anywhere else (a local
    // branch, an object id, `simple`, `false`, a ref nothing fetches) it changes what Git does, and plain Git does it.
    if add.track {
        let ok = match &tracking {
            Tracking::Remote { short } => {
                tracks_by_default(ctx, &dir) && remote_maps(ctx, &dir, short)
            }
            _ => false,
        };
        if !ok {
            return rec.decline("track_flag");
        }
    }
    let req = CreateRequest {
        repo: RepoId::new(common.to_string_lossy()),
        worktree_path: worktree_path.clone(),
        target: match &branch {
            Some(name) => Target::NewBranch {
                name: name.clone(),
                at: commit.clone(),
            },
            None => Target::Detached(commit.clone()),
        },
    };
    let mut opts = CreateOptions {
        git_config: ctx.globals.config.clone(),
        // The typed start point only when there is one; an implicit `HEAD`
        // stays `None`.
        start_point: branch.as_ref().and(typed).map(|_| typed_commit.to_owned()),
        cancel: Some(ctx.cancel.clone()),
        force_branch: add.reset_branch,
        no_track: add.no_track,
        ..CreateOptions::default()
    };
    let make_backend = |git| {
        CloneBackend::new(Arc::new(FixedResolver {
            common: common.clone(),
        }))
        .with_git(git)
    };
    let backend = make_backend(ctx.git());

    // The repository's `post-checkout` hook is ours to run, after the worktree is
    // complete: ask Git which file it would run from this directory (nothing is
    // changed yet), and hand the request to plain Git on any doubt.
    // The hook's `GIT_PREFIX` is read here too, for the same reason.
    let mut maintenance_git = ctx.git();
    // Set by the `/dev/null` lookup: its own checks cover every worktree's
    // settings, and settling then runs with file hooks off.
    let mut hooks_disabled = false;
    let hook = match backend.resolve_post_checkout(&dir, &ctx.globals.config) {
        HookLookup::Absent => None,
        HookLookup::Disabled { registration_root } => {
            opts.registration_root = registration_root;
            hooks_disabled = true;
            // Recovery refreshes an earlier index before create applies its -c
            // options. Git can run an FSMonitor script outside hooksPath, so
            // force a full scan for this repair. Never forward caller scripts.
            maintenance_git = maintenance_git.env(
                "GIT_CONFIG_PARAMETERS",
                "'core.hooksPath'='/dev/null' 'core.fsmonitor'='false'",
            );
            None
        }
        HookLookup::Found(file) => match show_prefix(ctx, &dir) {
            Some(prefix) => Some((file, prefix)),
            None => {
                rec.note(Outcome::Delegated {
                    reason: "hooks_unresolved",
                });
                return None;
            }
        },
        HookLookup::Unknown => {
            rec.note(Outcome::Delegated {
                reason: "hooks_unresolved",
            });
            return None;
        }
    };
    opts.caller_runs_post_checkout = true;

    // A creation an earlier process left unfinished (killed, or stopped by a
    // failure) is finished or rolled back before this one starts, so a retry
    // meets a settled repository. Best effort and silent: it never changes what
    // Git is told, and an operation that cannot be proven safe stays reported.
    // Settling runs Git in that operation's worktree, so it also waits when a
    // hook only that worktree sees would run (#905).
    let settler = make_backend(maintenance_git.clone());
    if hooks_disabled || settler.settling_is_safe(&req.repo, &dir, &ctx.globals.config) {
        let _ = settler.settle_unfinished(&req.repo);
    }

    let check = || leftovers(ctx, &dir, &worktree_path);
    match create(&backend, &req, &opts, &check, ctx.indexed.present()) {
        Created::Yes => {
            rec.note(Outcome::Created {
                path: worktree_path.clone(),
                branch: branch.clone(),
                form,
            });
            // Git wrote the tracking configuration itself (the backend gave it the
            // start point as typed); say what Git says about it.
            let tracked = match (&tracking, &branch) {
                (Tracking::Remote { short }, Some(name)) if is_tracking(ctx, &dir, name) => {
                    Some((name.as_str(), short.as_str()))
                }
                _ => None,
            };
            if !add.quiet {
                announce(
                    ctx,
                    &dir,
                    &commit,
                    branch.as_deref(),
                    reset_from.as_ref(),
                    tracked,
                );
            }
            // `--lock`: Git writes the lock file during the add; `worktree lock`
            // writes the same file once the worktree is in place.
            if let Some(reason) = &add.lock {
                if !lock_worktree(ctx, &dir, &worktree_path, reason.as_deref()) {
                    eprintln!(
                        "fatal: could not lock the worktree '{}'",
                        Path::new(&add.path).display()
                    );
                    return Some(EXIT_FATAL);
                }
            }
            // Git runs `post-checkout` after its own lines; a failing hook keeps the
            // worktree and gives the add its status.
            if let Some((file, prefix)) = &hook {
                let code = run_post_checkout(ctx, file, prefix, &worktree_path, commit.as_str());
                if code != 0 {
                    return Some(code);
                }
            }
            // Tier B (opt-in, off by default): after Git's own lines, never changes them.
            crate::deps_hook::after_create(ctx, &common, &worktree_path, &maintenance_git);
            Some(0)
        }
        Created::Delegate(reason) => {
            rec.note(Outcome::Delegated {
                reason: delegate_wire_name(reason),
            });
            None
        }
        Created::NothingChanged(why) => rec.decline(why),
        Created::Failed {
            op,
            no_space,
            cause,
        } => {
            rec.note(Outcome::Failed {
                path: worktree_path.clone(),
                op: op.clone(),
                no_space,
                cause: cause.clone(),
            });
            let shown = Path::new(&add.path).display();
            let what = if no_space {
                "no space left on the device"
            } else {
                "it could not be completed"
            };
            let op = op.map(|o| format!(" (operation {o})")).unwrap_or_default();
            let why = cause.map(|c| format!(": {c}")).unwrap_or_default();
            eprintln!(
                "fatal: Tadpole started creating the worktree '{shown}' but {what}{op}{why}; \
                 the unfinished worktree was kept and recorded so it can be recovered \
                 (Tadpole settles it the next time the service starts or Git runs in this \
                 repository; `tadpole doctor` says how), and plain Git was not run over it"
            );
            Some(EXIT_FATAL)
        }
        Created::Unknown => {
            rec.note(Outcome::Failed {
                path: worktree_path.clone(),
                op: None,
                no_space: false,
                cause: None,
            });
            let shown = Path::new(&add.path).display();
            eprintln!(
                "fatal: Tadpole could not tell whether the worktree '{shown}' was created; \
                 plain Git was not run over it"
            );
            Some(EXIT_FATAL)
        }
    }
}

/// `path` as an absolute path, or `None` for a form this shim leaves to Git: a
/// trailing or doubled slash, a `.` component, or a `..` that cannot be
/// resolved against what exists.
///
/// Like Git, a `..` is resolved physically: everything before it is resolved
/// through symlinks, then its last component is dropped. A path without `..`
/// is returned as typed (Git registers it itself).
pub(super) fn absolute_path(dir: &Path, path: &OsStr) -> Option<PathBuf> {
    let bytes = path.as_bytes();
    if bytes.is_empty() || bytes.ends_with(b"/") || bytes.windows(2).any(|w| w == b"//") {
        return None;
    }
    let joined = dir.join(path);
    if !joined.is_absolute() {
        return None;
    }
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::RootDir => out.push("/"),
            Component::Normal(n) => out.push(n),
            Component::ParentDir => {
                out = std::fs::canonicalize(&out).ok()?;
                if !out.pop() {
                    return None;
                }
            }
            Component::CurDir | Component::Prefix(_) => return None,
        }
    }
    Some(out)
}
