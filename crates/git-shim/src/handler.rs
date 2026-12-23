//! The handler that creates worktrees in-process (backlog item 1.6b).
//!
//! [`CloneHandler`] implements [`AddHandler`]. For a supported `worktree add`
//! form in an **enabled** repository it calls `CloneBackend::create`, with the
//! backend's own journal, per-repository lock, signal handling and early-writer
//! rules. Everything else, and anything it is unsure about, is
//! `Dispatch::Passthrough`: the shim then runs the pinned Git with the original
//! arguments, so Git's own output and exit status are exactly what the caller
//! would have had. A pass-through request changes nothing itself; on the handled
//! path, after the read-only gates and before `create`, `settle_unfinished` runs
//! first and can finish or take back an earlier half-made worktree in the
//! repository (#634). It waits when settling would run a hook the caller's Git
//! would not (#905).
//!
//! The decision (D2: in-process, daemon-optional) needs no daemon. The daemon
//! (item 2.2b) only writes the enabled marker.
//!
//! # The enabled marker
//!
//! `<git common dir>/tadpole/enabled`, a regular file (not a symlink, in a
//! directory that is not a symlink) of at most [`MARKER_MAX_LEN`] bytes whose
//! content, after dropping **one** trailing `\n`, is exactly one of:
//!
//! | content | meaning |
//! |---|---|
//! | `enabled` | the repository is enrolled and not paused: create through the clone backend |
//! | `paused` | enrolled but paused: plain Git |
//!
//! A missing, unreadable, oversized, non-regular or unrecognised marker is
//! plain Git (`Off`). The match is exact and case-sensitive; no other text, no
//! extra whitespace, no second line. The marker is read once per invocation. A
//! pause does not interrupt a creation that already began.
//!
//! # What is handled, what passes through
//!
//! Handled: the forms the parser admits, with `-q`, `--lock [--reason]`,
//! `--track` and `--no-track` (`-b|-B <branch> <path> [<commit>]`,
//! `--detach <path> [<commit>]` and `<path>`; the commit-ish may be a
//! remote-tracking branch, see below), when the clone backend's own eligibility says
//! yes. Passed through, nothing changed:
//!
//! - no marker, `paused`, or a marker that is not exactly as above;
//! - a message locale that may not be English (see [`messages_in_english`]):
//!   the shim prints Git's lines in English only, so a translated Git words
//!   them itself (audit C F12, tenet 1);
//! - a bare repository, a repository Git cannot read, a commit-ish that does
//!   not name a commit, a path with a trailing or doubled slash, a `.` component
//!   or a `..` that cannot be resolved, a non-UTF-8 start point, branch name or
//!   automatic branch name;
//! - a start point that names a local branch while `branch.autoSetupMerge` is
//!   set, an ambiguous name, or a remote-tracking branch in a case whose
//!   "set up to track" line this shim does not word: `branch.autoSetupMerge`
//!   other than unset, `true`,
//!   `always`, `false` or `simple`, any `branch.autoSetupRebase`, tracking
//!   settings already present for the new branch name, or a Git older than
//!   [`MIN_TRACKING_WORDING_GIT`]. (`--track` is taken only where Git already tracks, see [`tracks_by_default`]; with `--no-track` Git sets up no upstream, so none of this is asked.)
//! - `-B` with a name Git would read as anything but the one branch it names
//!   (see [`reset_plan`]), or an existing branch another worktree has checked
//!   out (the backend refuses before anything changes; plain Git then says so);
//!   For a remote-tracking start point outside those, the clone backend gives
//!   Git the start point as typed, so Git writes `branch.<new>.remote`,
//!   `branch.<new>.merge` and the branch reflog itself; the shim then prints
//!   `branch '<new>' set up to track '<origin/main>'.` on stdout, before `HEAD
//!   is now at`, when the setting made Git track;
//! - the backend's `Delegate` outcome (hooks, sparse checkout, transforming
//!   attributes or config, submodules, partial clone, no checkout to share with,
//!   a volume that cannot clone, a start point that moved);
//! - the backend's refusals that happen before it registers anything
//!   (`PathExists`, `BranchInUse`, `InvalidRequest`, `VolumeOffline`, `Busy`,
//!   and any other error after which nothing exists): plain Git then reports
//!   the same condition in its own words, with its own exit status.
//!
//! After work began there is no plain Git left to hand over to: the request is
//! `Handled(128)` with a `fatal:` line on stderr and the unfinished worktree
//! kept, journaled and `Pending` (see the clone backend's module docs).
//!
//! # Output
//!
//! On success the shim prints what Git prints, in Git's words: on stderr
//! `Preparing worktree (new branch '<name>')` or
//! `Preparing worktree (detached HEAD <abbrev>)`, on stdout
//! `HEAD is now at <abbrev> <subject>`; exit status 0. The abbreviation and
//! subject are asked of the pinned Git, so `core.abbrev` and the like hold.
//!
//! # Adapter for the typed outcome
//!
//! [`create`] is the only function that touches `CreateOutcome` and
//! `BackendError`. D3c made the outcome the core type
//! (`tadpole_core::types::CreateOutcome`, `Delegate(DelegateReason)`); this is
//! the one place that reads it. Any `Delegate`, whatever its reason, means
//! nothing was changed and plain Git runs with the original arguments.

use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use tadpole_core::clone::backend::{CloneBackend, CreateOptions, RepoResolver};
use tadpole_core::clone::post_checkout::{self, HookLookup, HookRun, HookStatus};
use tadpole_core::git::Git;
use tadpole_core::types::{
    BackendError, CommitId, CreateOutcome, CreateRequest, DelegateReason, RepoId, Target,
};

use crate::dispatch::{AddHandler, Context, Dispatch};
use crate::guard::{LEGACY_MARKER_ENV, MARKER_ENV};
use crate::parse::{AddTarget, WorktreeAdd};
use crate::report::{delegate_wire_name, Form, Outcome};
use crate::spool;

/// Largest marker the shim reads. `enabled\n` is 8 bytes.
pub const MARKER_MAX_LEN: u64 = 16;

// Test-only seam for the cancellation window: run once immediately before the
// handler consults the cancel token. A unit test can deliver a cancellation
// deterministically between the repository read and that check; a real signal
// cannot be timed there. Only compiled for this crate's tests, so production
// behaviour is unchanged.
#[cfg(test)]
thread_local! {
    static BEFORE_CANCEL: std::cell::RefCell<Option<fn(&Context)>> =
        const { std::cell::RefCell::new(None) };
}

/// Exit status of a failure after work began, as Git's own `fatal:`.
pub const EXIT_FATAL: u8 = 128;

/// What the marker file says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    Enabled,
    Paused,
    /// Missing, unreadable or not in the documented format.
    Off,
}

/// The state directory name before the rename. An entry of this name, of any kind, means the
/// repository is not migrated.
const LEGACY_STATE_DIR: &str = "treepool"; // legacy-name: un-migrated state means plain Git

/// Reads `<common>/tadpole/enabled`. See the module docs for the format.
pub fn read_marker(common: &Path) -> Marker {
    // An old-name state entry (of any kind) means the repository is not migrated yet, or
    // could not be: plain Git. The shim never creates against half-moved state and never
    // migrates (R1 change request, section 3 rule 3). One extra `lstat` on the hot path.
    if std::fs::symlink_metadata(common.join(LEGACY_STATE_DIR)).is_ok() {
        return Marker::Off;
    }
    let dir = common.join("tadpole");
    let Ok(dir_meta) = std::fs::symlink_metadata(&dir) else {
        return Marker::Off;
    };
    if !dir_meta.is_dir() {
        return Marker::Off;
    }
    let file = dir.join("enabled");
    let Ok(meta) = std::fs::symlink_metadata(&file) else {
        return Marker::Off;
    };
    if !meta.is_file() || meta.len() > MARKER_MAX_LEN {
        return Marker::Off;
    }
    let Ok(f) = std::fs::File::open(&file) else {
        return Marker::Off;
    };
    // Read one byte more than allowed: a file that grew since the check is off.
    let mut bytes = Vec::new();
    if f.take(MARKER_MAX_LEN + 1).read_to_end(&mut bytes).is_err()
        || bytes.len() as u64 > MARKER_MAX_LEN
    {
        return Marker::Off;
    }
    parse_marker(&bytes)
}

/// The marker's content as the format defines it.
pub fn parse_marker(bytes: &[u8]) -> Marker {
    let body = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    match body {
        b"enabled" => Marker::Enabled,
        b"paused" => Marker::Paused,
        _ => Marker::Off,
    }
}

/// Resolves the one repository the shim already found.
struct FixedResolver {
    common: PathBuf,
}

impl RepoResolver for FixedResolver {
    fn common_dir(&self, _repo: &RepoId) -> Result<PathBuf, BackendError> {
        Ok(self.common.clone())
    }
}

impl Context {
    /// The same pinned runner for the clone backend and the optional deps hook.
    pub(crate) fn git(&self) -> Git {
        self.indexed
            .apply(Git::new())
            .program(&self.real_git)
            .env(MARKER_ENV, &self.child_marker)
            .env(LEGACY_MARKER_ENV, &self.child_marker)
            .with_cancel(self.cancel.clone())
    }
}

/// Creates worktrees with the clone backend in enabled repositories.
#[derive(Debug, Clone, Copy, Default)]
pub struct CloneHandler;

impl AddHandler for CloneHandler {
    fn worktree_add(&self, ctx: &Context, add: &WorktreeAdd) -> Dispatch {
        let mut rec = Rec::new(ctx);
        match attempt(ctx, add, &mut rec) {
            Some(code) => Dispatch::Handled(code),
            None => Dispatch::Passthrough,
        }
    }

    fn early_decline(
        &self,
        ctx: &Context,
        why: &'static str,
        key: Option<&str>,
        add: Option<&WorktreeAdd>,
    ) {
        let dir = ctx.globals.base_dir(&ctx.cwd);
        let mut cmd = git_read(ctx, &dir);
        // A malformed count can prevent even rev-parse from starting. Ignore
        // rejected config only for this read-only probe, keeping repository
        // selectors (especially GIT_DIR). The final exec inherits everything.
        if why != "unsupported_form" {
            cmd.env_remove("GIT_CONFIG_COUNT")
                .env_remove("GIT_CONFIG_PARAMETERS")
                .env_remove("GIT_CONFIG");
        }
        if let Some((common, _)) = read_repo_facts(ctx, cmd) {
            if read_marker(&common) == Marker::Enabled {
                let path = if why == "injected_config_not_allowed" {
                    add.and_then(|add| absolute_path(&dir, &add.path))
                } else {
                    None
                };
                spool::record_early_decline(&common, why, key, path.as_deref());
            }
        }
    }

    fn unreproducible_flag(&self, ctx: &Context, reason: &'static str) {
        let mut rec = Rec::new(ctx);
        let dir = ctx.globals.base_dir(&ctx.cwd);
        let Some((common, _)) = repo_facts(ctx, &dir) else {
            return;
        };
        match rec.enable_if_marked(&common) {
            Marker::Enabled => rec.note(Outcome::Delegated { reason }),
            Marker::Paused => rec.note(Outcome::Declined { why: "paused" }),
            Marker::Off => rec.note(Outcome::Declined {
                why: "not_enrolled",
            }),
        }
    }
}

/// Where this invocation's outcome goes: always the report (the explain line),
/// and the spool as well once the repository is known to be enabled.
struct Rec<'a> {
    ctx: &'a Context,
    /// The git common directory, once known to be enabled.
    spool_to: Option<PathBuf>,
}

impl<'a> Rec<'a> {
    fn new(ctx: &'a Context) -> Self {
        Rec {
            ctx,
            spool_to: None,
        }
    }

    /// Reads the marker of `common` and remembers `common` as the spool's home
    /// when it says `enabled`.
    fn enable_if_marked(&mut self, common: &Path) -> Marker {
        let marker = read_marker(common);
        self.spool_to = (marker == Marker::Enabled).then(|| common.to_path_buf());
        marker
    }

    fn note(&self, outcome: Outcome) {
        if let Some(common) = &self.spool_to {
            spool::record(common, &outcome, &spool::Launcher::current());
        }
        self.ctx.report.set(outcome);
    }

    /// Records a decline and answers `None` (pass through).
    fn decline<T>(&self, why: &'static str) -> Option<T> {
        self.note(Outcome::Declined { why });
        None
    }
}

/// Whether `branch.autoSetupMerge` leaves Git tracking a remote-tracking start
/// point without `--track`: unset, `true` or `always`.
fn tracks_by_default(ctx: &Context, dir: &Path) -> bool {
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
fn remote_maps(ctx: &Context, dir: &Path, short: &str) -> bool {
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

/// Locks `path` with the reason Git uses for `--lock` when none is given.
fn lock_worktree(ctx: &Context, dir: &Path, path: &Path, reason: Option<&OsStr>) -> bool {
    let mut cmd = git_read(ctx, dir);
    cmd.args(["worktree", "lock", "--reason"])
        .arg(reason.unwrap_or_else(|| OsStr::new("added with --lock")))
        .arg(path);
    matches!(run_read(ctx, cmd), Some((Some(0), _)))
}

/// `Some(exit status)` when this process finished the request, `None` to pass
/// through. Nothing is changed before a `None`.
fn attempt(ctx: &Context, add: &WorktreeAdd, rec: &mut Rec) -> Option<u8> {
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

/// Runs the hook as `git worktree add` does and returns the status the add exits
/// with. A hook that cannot be started is Git's `error:` and 255.
fn run_post_checkout(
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

/// How one backend call ended, in the shim's terms.
enum Created {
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
fn create(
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

/// What `add <path>` would do about the branch it names after the path.
enum AutoBranch {
    /// A valid name, no such branch, no remote-tracking branch of that name.
    New,
    Invalid,
    /// Git checks the existing branch out.
    Exists,
    /// With `worktree.guessRemote` Git would track a remote branch.
    RemoteHasIt,
}

/// The branch name `add <path>` derives: the last component of the path as
/// typed, trailing slashes ignored (the handler already declined those).
fn auto_branch_name(path: &OsStr) -> Option<String> {
    let bytes = path.as_bytes();
    let last = bytes.rsplit(|b| *b == b'/').next()?;
    std::str::from_utf8(last).ok().map(str::to_owned)
}

fn auto_branch_is_new(ctx: &Context, dir: &Path, name: &str) -> Option<AutoBranch> {
    // Names Git's branch rules reject, and names that would be read as
    // something else (`-x`, `@{-1}`, `@`), are Git's to refuse in its words.
    if name.is_empty() || name.starts_with('-') || name.starts_with('@') {
        return Some(AutoBranch::Invalid);
    }
    let mut cmd = git_read(ctx, dir);
    cmd.args(["check-ref-format", "--branch"]).arg(name);
    match run_read(ctx, cmd)? {
        (Some(0), out) if out.strip_suffix(b"\n") == Some(name.as_bytes()) => {}
        (Some(1 | 128), _) | (Some(0), _) => return Some(AutoBranch::Invalid),
        _ => return None,
    }
    let mut cmd = git_read(ctx, dir);
    cmd.args(["rev-parse", "--verify", "--quiet"])
        .arg(format!("refs/heads/{name}"));
    match run_read(ctx, cmd)?.0 {
        Some(0) => return Some(AutoBranch::Exists),
        Some(1) => {}
        _ => return None,
    }
    // `name` has no glob characters (it passed the branch-name rules).
    let mut cmd = git_read(ctx, dir);
    cmd.args(["for-each-ref", "--count=1", "--format=%(refname)"])
        .arg(format!("refs/remotes/*/{name}"));
    let out = stdout_of(ctx, cmd)?;
    Some(if out.is_empty() {
        AutoBranch::New
    } else {
        AutoBranch::RemoteHasIt
    })
}

/// Whether anything exists for the request after a failed creation: the path,
/// or a registration of it. `None` when that cannot be read.
fn leftovers(ctx: &Context, dir: &Path, path: &Path) -> Option<bool> {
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

/// A Git command for reads: the pinned Git, the caller's `-c` overrides, the
/// recursion marker, no optional locks, nothing on stdin or stderr.
fn git_read(ctx: &Context, dir: &Path) -> Command {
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
fn run_read(ctx: &Context, cmd: Command) -> Option<(Option<i32>, Vec<u8>)> {
    run_read_stream(ctx, cmd, false)
}

/// [`run_read`], keeping standard error instead of standard output.
fn run_read_stderr(ctx: &Context, mut cmd: Command) -> Option<(Option<i32>, Vec<u8>)> {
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
fn stdout_of(ctx: &Context, cmd: Command) -> Option<Vec<u8>> {
    match run_read(ctx, cmd)? {
        (Some(0), out) => Some(out),
        _ => None,
    }
}

/// What Git puts in a hook's `GIT_PREFIX` for a command given in `dir`: the
/// directory below the top of its worktree with a trailing slash, empty at the
/// top or inside the Git directory [measured against `worktree add`, #630].
/// `None` when Git cannot tell.
fn show_prefix(ctx: &Context, dir: &Path) -> Option<OsString> {
    let mut cmd = git_read(ctx, dir);
    cmd.args(["rev-parse", "--show-prefix"]);
    let out = stdout_of(ctx, cmd)?;
    let line = out.strip_suffix(b"\n")?;
    Some(OsStr::from_bytes(line).to_os_string())
}

/// The Git common directory and whether the repository is bare.
fn repo_facts(ctx: &Context, dir: &Path) -> Option<(PathBuf, bool)> {
    read_repo_facts(ctx, git_read(ctx, dir))
}

fn read_repo_facts(ctx: &Context, mut cmd: Command) -> Option<(PathBuf, bool)> {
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
fn resolve_commit(ctx: &Context, dir: &Path, typed: &str) -> Option<CommitId> {
    let spec = format!("{typed}^{{commit}}");
    let mut cmd = git_read(ctx, dir);
    cmd.args(["rev-parse", "--verify", "--quiet", "--end-of-options"])
        .arg(&spec);
    let out = stdout_of(ctx, cmd)?;
    let id = std::str::from_utf8(&out).ok()?.trim_end_matches('\n');
    let valid = matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit());
    valid.then(|| CommitId::new(id))
}

/// For `-B <name>`: `Ok(None)` when Git will create a new branch, `Ok(Some(old))`
/// when it will reset the existing branch from `old`, `Err(why)` for plain Git,
/// `None` when it could not be read.
///
/// Git words its first line by reading `<name>` as a revision, not as
/// `refs/heads/<name>` ("resetting branch 'x'; was at <abbrev>" whenever the
/// name resolves, a tag or a remote-tracking branch included), and warns on
/// stderr when the name is ambiguous. The shim words only the plain cases: no
/// such branch and the name resolves to nothing, or the branch exists and the
/// name resolves to it alone, with no warning.
fn reset_plan(
    ctx: &Context,
    dir: &Path,
    name: &str,
) -> Option<Result<Option<CommitId>, &'static str>> {
    let verify = |spec: &str| -> Option<Option<CommitId>> {
        let mut cmd = git_read(ctx, dir);
        cmd.args(["rev-parse", "--verify", "--quiet", "--end-of-options"])
            .arg(spec);
        match run_read(ctx, cmd)? {
            (Some(0), out) => {
                let id = std::str::from_utf8(&out).ok()?.trim_end_matches('\n');
                let valid =
                    matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit());
                valid.then(|| Some(CommitId::new(id)))
            }
            (Some(1), _) => Some(None),
            _ => None,
        }
    };
    let branch = verify(&format!("refs/heads/{name}"))?;
    let as_revision = verify(name)?;
    let Some(old) = branch else {
        // No such branch: a name that still resolves (a tag, a remote-tracking
        // branch, an object id) makes Git say "resetting".
        return Some(match as_revision {
            None => Ok(None),
            Some(_) => Err("branch_name_ambiguous"),
        });
    };
    if as_revision.as_ref() != Some(&old) {
        return Some(Err("branch_name_ambiguous"));
    }
    // Same commit, but Git may still warn (`refname 'x' is ambiguous`): any
    // stderr at all from the read Git makes is plain Git's to print.
    let mut cmd = git_read(ctx, dir);
    cmd.args(["rev-parse", "--verify", "--end-of-options"])
        .arg(name);
    match run_read_stderr(ctx, cmd)? {
        (Some(0), err) if err.is_empty() => {}
        (Some(0), _) => return Some(Err("branch_name_ambiguous")),
        _ => return None,
    }
    // The branch must name a commit for Git to word its line this way.
    let peeled = verify(&format!("refs/heads/{name}^{{commit}}"))?;
    if peeled.as_ref() != Some(&old) {
        return Some(Err("branch_name_ambiguous"));
    }
    Some(Ok(Some(old)))
}

/// What Git will do about tracking for a new branch started at the typed start
/// point.
enum Tracking {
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
const MIN_TRACKING_WORDING_GIT: (u32, u32) = (2, 50);

/// The tracking plan for `-b <new> <path> <typed>`; `None` when it could not be
/// determined.
fn tracking_plan(ctx: &Context, dir: &Path, typed: &str, new: &str) -> Option<Tracking> {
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
fn git_version(text: &str) -> Option<(u32, u32)> {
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
fn is_tracking(ctx: &Context, dir: &Path, branch: &str) -> bool {
    let mut cmd = git_read(ctx, dir);
    cmd.args(["config", "--get"])
        .arg(format!("branch.{branch}.merge"));
    matches!(run_read(ctx, cmd), Some((Some(0), _)))
}

/// `path` as an absolute path, or `None` for a form this shim leaves to Git: a
/// trailing or doubled slash, a `.` component, or a `..` that cannot be
/// resolved against what exists.
///
/// Like Git, a `..` is resolved physically: everything before it is resolved
/// through symlinks, then its last component is dropped. A path without `..`
/// is returned as typed (Git registers it itself).
fn absolute_path(dir: &Path, path: &OsStr) -> Option<PathBuf> {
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

/// Whether Git's messages are surely English here, so the lines [`announce`]
/// prints equal Git's own. `var` reads one environment variable.
///
/// gettext takes the message locale from the first non-empty of `LC_ALL`,
/// `LC_MESSAGES` and `LANG` (none means the C locale), and a non-C locale lets
/// `LANGUAGE` name a list of languages to try first. English means: that locale
/// is `C`, `C.<codeset>`, `POSIX` or `en*`, and every `LANGUAGE` entry is too.
/// Anything else, or a value that is not UTF-8, is "maybe translated": the
/// shim then passes through even where Git is built without translations,
/// because it cannot tell cheaply which Git it has.
pub fn messages_in_english(var: &dyn Fn(&str) -> Option<OsString>) -> bool {
    fn english_or_c(tag: &str) -> bool {
        tag == "C"
            || tag == "POSIX"
            || tag.starts_with("C.")
            || tag == "en"
            || ["en_", "en.", "en@"].iter().any(|p| tag.starts_with(p))
    }
    let set = |name: &str| var(name).filter(|v| !v.is_empty());
    let locale = set("LC_ALL")
        .or_else(|| set("LC_MESSAGES"))
        .or_else(|| set("LANG"));
    let locale_ok = locale.is_none_or(|l| l.to_str().is_some_and(english_or_c));
    let language_ok = set("LANGUAGE").is_none_or(|l| {
        l.to_str()
            .is_some_and(|l| l.split(':').filter(|t| !t.is_empty()).all(english_or_c))
    });
    locale_ok && language_ok
}

/// Prints what Git prints after creating a worktree, in Git's words.
///
/// `reset_from` is where an existing branch was before `-B` reset it.
/// `tracked` is `(new branch, tracking branch)` when Git set up tracking: its
/// line goes to standard output before "HEAD is now at", as Git's does.
fn announce(
    ctx: &Context,
    dir: &Path,
    commit: &CommitId,
    branch: Option<&str>,
    reset_from: Option<&CommitId>,
    tracked: Option<(&str, &str)>,
) {
    let (abbrev, subject) = abbrev_and_subject(ctx, dir, commit);
    let was_at = reset_from.map(|from| {
        abbrev_and_subject(ctx, dir, from)
            .0
            .unwrap_or_else(|| from.as_str().to_owned())
    });
    let mut err = std::io::stderr().lock();
    let _ = match (branch, was_at) {
        (Some(name), Some(was)) => writeln!(
            err,
            "Preparing worktree (resetting branch '{name}'; was at {was})"
        ),
        (Some(name), None) => writeln!(err, "Preparing worktree (new branch '{name}')"),
        (None, _) => writeln!(
            err,
            "Preparing worktree (detached HEAD {})",
            abbrev.as_deref().unwrap_or(commit.as_str())
        ),
    };
    let _ = err.flush();
    drop(err);
    if let Some((name, upstream)) = tracked {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "branch '{name}' set up to track '{upstream}'.");
        let _ = out.flush();
    }
    if let Some(abbrev) = abbrev {
        let mut out = std::io::stdout().lock();
        let _ = match subject {
            Some(s) => writeln!(out, "HEAD is now at {abbrev} {s}"),
            None => writeln!(out, "HEAD is now at {abbrev}"),
        };
        let _ = out.flush();
    }
}

/// The abbreviated id and one-line subject Git shows for `commit`.
fn abbrev_and_subject(
    ctx: &Context,
    dir: &Path,
    commit: &CommitId,
) -> (Option<String>, Option<String>) {
    let mut cmd = git_read(ctx, dir);
    cmd.args(["log", "-1", "--no-show-signature", "--format=%h%x00%s"])
        .arg(commit.as_str())
        .arg("--");
    let Some(out) = stdout_of(ctx, cmd) else {
        return (None, None);
    };
    let text = String::from_utf8_lossy(&out);
    let text = text.strip_suffix('\n').unwrap_or(&text);
    match text.split_once('\0') {
        Some((h, s)) if !h.is_empty() => (Some(h.to_owned()), Some(s.to_owned())),
        _ => (None, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn locale(pairs: &[(&str, &str)]) -> bool {
        let pairs: Vec<(String, OsString)> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), OsString::from(v)))
            .collect();
        messages_in_english(&|name| {
            pairs
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
        })
    }

    #[test]
    fn english_and_c_locales_are_english() {
        assert!(locale(&[]));
        for value in [
            "C",
            "POSIX",
            "C.UTF-8",
            "en",
            "en_US.UTF-8",
            "en_GB",
            "en.UTF-8",
        ] {
            assert!(locale(&[("LANG", value)]), "{value}");
            assert!(locale(&[("LC_ALL", value)]), "{value}");
        }
        assert!(locale(&[("LANG", "en_US.UTF-8"), ("LANGUAGE", "en_GB:en")]));
        assert!(locale(&[("LANG", ""), ("LC_ALL", "")]));
    }

    #[test]
    fn any_other_message_locale_declines() {
        for value in ["de_DE.UTF-8", "fr", "pt_BR", "eng", "c", "english"] {
            assert!(!locale(&[("LANG", value)]), "{value}");
        }
        // LC_ALL wins over LC_MESSAGES, which wins over LANG.
        assert!(!locale(&[
            ("LC_ALL", "de_DE.UTF-8"),
            ("LANG", "en_US.UTF-8")
        ]));
        assert!(!locale(&[("LC_MESSAGES", "de_DE"), ("LANG", "C")]));
        assert!(locale(&[("LC_ALL", "C"), ("LC_MESSAGES", "de_DE")]));
        // LANGUAGE can translate an English locale; any non-English entry declines.
        assert!(!locale(&[("LANG", "en_US.UTF-8"), ("LANGUAGE", "de")]));
        assert!(!locale(&[("LANG", "en_US.UTF-8"), ("LANGUAGE", "en:de")]));
        assert!(!locale(&[("LANGUAGE", "fr")]));
    }

    #[test]
    fn a_locale_that_is_not_utf8_declines() {
        use std::os::unix::ffi::OsStringExt;
        let bad = OsString::from_vec(vec![b'e', b'n', 0xff]);
        assert!(!messages_in_english(
            &|name| (name == "LANG").then(|| bad.clone())
        ));
    }

    #[test]
    fn the_marker_format_is_exact() {
        for (bytes, want) in [
            (&b"enabled"[..], Marker::Enabled),
            (b"enabled\n", Marker::Enabled),
            (b"paused", Marker::Paused),
            (b"paused\n", Marker::Paused),
            (b"", Marker::Off),
            (b"\n", Marker::Off),
            (b"Enabled\n", Marker::Off),
            (b"enabled\r\n", Marker::Off),
            (b"enabled\n\n", Marker::Off),
            (b" enabled", Marker::Off),
            (b"enabled ", Marker::Off),
            (b"enabled\0", Marker::Off),
            (b"enabledpaused", Marker::Off),
            (b"on", Marker::Off),
        ] {
            assert_eq!(parse_marker(bytes), want, "{bytes:?}");
        }
    }

    #[test]
    fn the_git_version_is_read_from_its_banner() {
        for (text, want) in [
            ("git version 2.50.1 (Apple Git-155)\n", Some((2, 50))),
            ("git version 2.54.0\n", Some((2, 54))),
            ("git version 2.39.5.windows.1", Some((2, 39))),
            ("git version 2.51.0-rc1", Some((2, 51))),
            ("git version 10.3", Some((10, 3))),
            ("git version", None),
            ("hg version 2.50", None),
            ("", None),
        ] {
            assert_eq!(git_version(text), want, "{text:?}");
        }
        assert!((2, 49) < MIN_TRACKING_WORDING_GIT && (2, 50) >= MIN_TRACKING_WORDING_GIT);
    }

    #[test]
    fn paths_resolve_like_git_or_pass_through() {
        let base = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        let root = base.join(format!("tp-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        let dir = root.join("a/b");
        assert_eq!(
            absolute_path(&dir, OsStr::new("wt/x")),
            Some(dir.join("wt/x"))
        );
        assert_eq!(
            absolute_path(&dir, OsStr::new("/abs/wt")),
            Some(PathBuf::from("/abs/wt"))
        );
        assert_eq!(
            absolute_path(&dir, OsStr::new("../wt")),
            Some(root.join("a/wt"))
        );
        assert_eq!(
            absolute_path(&dir, OsStr::new("../../wt")),
            Some(root.join("wt"))
        );
        // A symlink is followed before its `..`, as Git does.
        std::os::unix::fs::symlink(root.join("a/b"), root.join("link")).unwrap();
        assert_eq!(
            absolute_path(&root.join("link"), OsStr::new("../wt")),
            Some(root.join("a/wt"))
        );
        for bad in ["", "wt/", "/abs//wt", "wt//x", "nonexistent/../wt"] {
            assert_eq!(absolute_path(&dir, OsStr::new(bad)), None, "{bad:?}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_marker_is_read_only_from_a_plain_file() {
        use std::os::unix::fs::symlink;
        let tmp = std::env::temp_dir().join(format!("tp-marker-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("tadpole")).unwrap();
        assert_eq!(read_marker(&tmp), Marker::Off, "missing file");
        std::fs::write(tmp.join("tadpole/enabled"), "enabled\n").unwrap();
        assert_eq!(read_marker(&tmp), Marker::Enabled);
        std::fs::write(tmp.join("tadpole/enabled"), "paused\n").unwrap();
        assert_eq!(read_marker(&tmp), Marker::Paused);
        std::fs::write(tmp.join("tadpole/enabled"), vec![b'e'; 40]).unwrap();
        assert_eq!(read_marker(&tmp), Marker::Off, "oversized");
        std::fs::remove_file(tmp.join("tadpole/enabled")).unwrap();
        // A one-byte relative target (#573 H02): the link's own length is under
        // `MARKER_MAX_LEN`, so only the file-type check can turn it away.
        std::fs::write(tmp.join("tadpole/e"), "enabled\n").unwrap();
        symlink("e", tmp.join("tadpole/enabled")).unwrap();
        assert!(
            std::fs::symlink_metadata(tmp.join("tadpole/enabled"))
                .unwrap()
                .len()
                <= MARKER_MAX_LEN
        );
        assert_eq!(read_marker(&tmp), Marker::Off, "symlinked file");
        let _ = std::fs::remove_dir_all(&tmp);
        // A symlinked state directory is not followed either.
        let tmp = std::env::temp_dir().join(format!("tp-marker-d-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("real")).unwrap();
        std::fs::write(tmp.join("real/enabled"), "enabled\n").unwrap();
        symlink(tmp.join("real"), tmp.join("tadpole")).unwrap();
        assert_eq!(read_marker(&tmp), Marker::Off, "symlinked directory");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    // ---- declines the clone path must keep (#573 H09, H11) ---------------------

    fn run_git(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("/usr/bin/git")
            .args(args)
            .current_dir(dir)
            .env_clear()
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("HOME", dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// A script named `git` in `dir`, given the whole body after its `#!/bin/sh` line.
    fn fake_git(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("git");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn handler_context(cwd: &Path, real_git: &Path) -> Context {
        Context {
            cwd: cwd.to_path_buf(),
            indexed: Default::default(),
            globals: crate::parse::Globals::default(),
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            real_git: real_git.to_path_buf(),
            child_marker: OsString::from("1"),
            report: crate::report::Report::default(),
        }
    }

    /// An enabled repository with one commit on `main`.
    fn enabled_repository(dir: &Path) -> PathBuf {
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        run_git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("README"), "hello\n").unwrap();
        run_git(&repo, &["add", "-A"]);
        run_git(
            &repo,
            &[
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "-q",
                "-m",
                "first",
            ],
        );
        std::fs::create_dir_all(repo.join(".git/tadpole")).unwrap();
        std::fs::write(repo.join(".git/tadpole/enabled"), "enabled\n").unwrap();
        repo
    }

    /// #573 H09: when Git will not say whether it would set up tracking, the shim declines
    /// rather than guessing "off" and creating something plain Git would word differently.
    #[test]
    fn an_unknown_tracking_answer_declines_rather_than_guessing() {
        let dir = tempfile::tempdir().unwrap();
        let repo = enabled_repository(dir.path());
        // Every Git call is real, except the one tracking answer this test needs to fail.
        let fake = fake_git(
            dir.path(),
            "case \" $* \" in\n*\" config --get branch.autoSetupMerge \"*) exit 2;;\nesac\nexec /usr/bin/git \"$@\"",
        );
        let ctx = handler_context(&repo, &fake);
        let add = WorktreeAdd {
            path: OsString::from("wt"),
            target: AddTarget::NewBranch {
                name: OsString::from("feature"),
                commit: Some(OsString::from("main")),
            },
            quiet: true,
            lock: None,
            track: false,
            no_track: false,
            reset_branch: false,
        };
        assert_eq!(CloneHandler.worktree_add(&ctx, &add), Dispatch::Passthrough);
        assert_eq!(
            ctx.report.get(),
            Some(Outcome::Declined {
                why: "tracking_unknown"
            })
        );
        assert!(!repo.join("wt").exists());
    }

    /// #573 H11: Git's common directory must be absolute. A relative one is not a directory
    /// the shim can key a marker or worktree path off, so it is left to plain Git.
    #[test]
    fn a_relative_git_common_directory_is_not_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let fake = fake_git(dir.path(), "echo relative/path\necho false");
        let ctx = handler_context(dir.path(), &fake);
        assert!(repo_facts(&ctx, dir.path()).is_none());
        // Control: the same shape with an absolute common directory parses.
        let fake = fake_git(dir.path(), "echo /abs/common\necho false");
        let ctx = handler_context(dir.path(), &fake);
        assert_eq!(
            repo_facts(&ctx, dir.path()),
            Some((PathBuf::from("/abs/common"), false))
        );
    }

    /// #573 H05: a cancellation delivered after the repository was read but before the
    /// handler starts work declines as `cancelled`. `BEFORE_CANCEL` is this crate's
    /// test-only seam; a real signal cannot be timed into this window.
    #[test]
    fn a_cancel_between_the_repository_read_and_the_check_declines() {
        use std::sync::atomic::Ordering;

        /// Clears the seam even if an assertion below panics.
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                BEFORE_CANCEL.with(|hook| *hook.borrow_mut() = None);
            }
        }
        let _reset = Reset;

        let dir = tempfile::tempdir().unwrap();
        let repo = enabled_repository(dir.path());
        BEFORE_CANCEL.with(|hook| {
            *hook.borrow_mut() = Some(|ctx: &Context| ctx.cancel.store(true, Ordering::SeqCst));
        });
        let ctx = handler_context(&repo, Path::new("/usr/bin/git"));
        let add = WorktreeAdd {
            path: OsString::from("wt"),
            target: AddTarget::Detached {
                commit: Some(OsString::from("HEAD")),
            },
            quiet: true,
            lock: None,
            track: false,
            no_track: false,
            reset_branch: false,
        };
        assert_eq!(CloneHandler.worktree_add(&ctx, &add), Dispatch::Passthrough);
        assert_eq!(
            ctx.report.get(),
            Some(Outcome::Declined { why: "cancelled" })
        );
        assert!(!repo.join("wt").exists());
    }
}
