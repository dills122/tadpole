//! Tier B, item T2a: the dependency-sharing hook of the shim
//! ([design](../../../docs/design/tier-b-dependency-sharing.md), sections 4.3, 5, 6.1, 6.2).
//!
//! [`after_create`] runs once, **after** `CloneHandler` created a worktree through the clone
//! backend and printed Git's two lines. It is never reached for `Passthrough`, `Delegate`,
//! `Declined` or `Failed`: the single call site is in the `Created::Yes` arm.
//!
//! **The hook can never change what Git showed the caller.** It prints nothing (no `print!`,
//! no `eprint!`, no `exit`; a test greps this file for them), returns `()`, and its panics are
//! caught with the panic message silenced. Its outcome goes to
//! `<git common dir>/tadpole/deps/events`, written by `tadpole_core::deps`, not to the
//! spool, the explain line, stdout or stderr. A signal (SIGINT, SIGTERM) sets the shim's
//! cancel flag, which stops a running package-manager process group and the engine at its next
//! step; the shim then ends as it does today.
//!
//! # The opt-in marker
//!
//! `<git common dir>/tadpole/deps-share`, read exactly like the `enabled` marker (the
//! `tadpole` directory is not a symlink; the file is a regular file, not a symlink, of at
//! most [`MARKER_MAX_LEN`] bytes). After dropping **one** trailing `\n` the content must be
//! exactly `auto`. Everything else (missing, `Auto`, `auto\n\n`, `auto `, 17 bytes, a symlink,
//! a directory, unreadable) is [`DepsShare::Off`], the default. The hook also needs the
//! repository to be enabled; it is only reached from the enabled path.
//!
//! # What runs
//!
//! `tadpole_core::deps::seed::Engine::run` with the real filesystem, the real idle detector
//! and `git check-ignore`, and a package-manager runner ([`HookRunner`]) that starts nothing
//! but `node --version`, `<pm> --version` and the one read-only check, in a cleaned
//! environment, honouring the cancel flag and the time budget ([`BUDGET`]).
//!
//! **Nothing from the repository may execute.** The `PATH` the tools are looked up on is the
//! shim's own `PATH` with every entry removed that is not absolute or that lies inside the
//! repository (any worktree or the Git directory): a `node_modules/.bin` on `PATH` must not
//! become the `node` or `npm` the hook runs. If nothing is left, the hook does nothing.
//! The hook never runs an install.

use std::ffi::OsString;
use std::io::{self, Read};
use std::os::unix::process::CommandExt as _;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tadpole_core::clone::idle::Idle;
use tadpole_core::deps::events::{self, Event, Kind};
use tadpole_core::deps::pm::{PmCommand, PmOutput, PmRunner, SystemRunner};
use tadpole_core::deps::seed::{Engine, IdleCheck, Points};
use tadpole_core::deps::stage::Store;
use tadpole_core::git::Git;

use crate::dispatch::Context;
use crate::guard::{LEGACY_MARKER_ENV, MARKER_ENV};

/// Largest `deps-share` marker the shim reads. `auto\n` is 5 bytes.
pub const MARKER_MAX_LEN: u64 = 16;

/// The marker's file name under `<git common dir>/tadpole/`.
pub const MARKER_FILE: &str = "deps-share";

/// The whole hook's time budget (design 6.1: PROPOSED 30 s, not yet set from a measurement).
/// At the budget the engine stops with `budget_exceeded` and a running process group is killed.
pub const BUDGET: Duration = Duration::from_secs(30);

/// How often a running package-manager process is checked against cancel and the budget.
const POLL: Duration = Duration::from_millis(10);

/// Bytes kept of each of a package-manager process's stdout and stderr.
const MAX_OUTPUT: usize = 1 << 20;

/// Whether the repository opted in to Tier B.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DepsShare {
    Auto,
    /// Missing, unreadable, oversized, non-regular or not exactly `auto`. The default.
    Off,
}

/// Reads `<common>/tadpole/deps-share`. See the module docs for the format.
pub fn read_deps_share(common: &Path) -> DepsShare {
    let dir = common.join("tadpole");
    let Ok(dir_meta) = std::fs::symlink_metadata(&dir) else {
        return DepsShare::Off;
    };
    if !dir_meta.is_dir() {
        return DepsShare::Off;
    }
    let file = dir.join(MARKER_FILE);
    let Ok(meta) = std::fs::symlink_metadata(&file) else {
        return DepsShare::Off;
    };
    if !meta.is_file() || meta.len() > MARKER_MAX_LEN {
        return DepsShare::Off;
    }
    let Ok(f) = std::fs::File::open(&file) else {
        return DepsShare::Off;
    };
    // One byte more than allowed: a file that grew since the check is off.
    let mut bytes = Vec::new();
    if f.take(MARKER_MAX_LEN + 1).read_to_end(&mut bytes).is_err()
        || bytes.len() as u64 > MARKER_MAX_LEN
    {
        return DepsShare::Off;
    }
    parse_deps_share(&bytes)
}

/// The marker's content as the format defines it: exactly `auto`, after dropping one `\n`.
pub fn parse_deps_share(bytes: &[u8]) -> DepsShare {
    match bytes.strip_suffix(b"\n").unwrap_or(bytes) {
        b"auto" => DepsShare::Auto,
        _ => DepsShare::Off,
    }
}

/// What a run may be told besides the defaults. Only tests change it
/// ([`set_test_options`]).
#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub budget: Duration,
    /// Panic at the engine step of this name (a test of `catch_unwind`).
    pub panic_at: Option<&'static str>,
    /// Answer the idle question with this instead of looking at the process table.
    pub idle: Option<Idle>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            budget: BUDGET,
            panic_at: None,
            idle: None,
        }
    }
}

static TEST_OPTIONS: Mutex<Option<Options>> = Mutex::new(None);

/// Test seam: replaces the options of every later [`after_create`] in this process. Nothing in
/// the product calls it.
#[doc(hidden)]
pub fn set_test_options(options: Option<Options>) {
    if let Ok(mut g) = TEST_OPTIONS.lock() {
        *g = options;
    }
}

fn options() -> Options {
    TEST_OPTIONS
        .lock()
        .ok()
        .and_then(|g| *g)
        .unwrap_or_default()
}

/// The hook. Does nothing unless `<common>/tadpole/deps-share` says `auto`. Returns `()`,
/// prints nothing, and never lets a panic out.
pub fn after_create(ctx: &Context, common: &Path, worktree: &Path) {
    if read_deps_share(common) != DepsShare::Auto {
        return;
    }
    if ctx.cancel.load(Ordering::SeqCst) {
        return;
    }
    let opts = options();
    let panicked = guarded(|| run(ctx, common, worktree, &opts)).is_none();
    if panicked {
        // Best effort, only into a store that already exists; never a message.
        let store = Store::new(common);
        if store.root().is_dir() {
            let mut ev = Event::new(Kind::Materialize, "refused");
            ev.reason = Some("io_error".to_string());
            ev.note = Some("hook panicked".to_string());
            let _ = events::append(&store.events_file(), &ev, unix_now());
        }
    }
}

/// Runs `f` with the panic message silenced and the panic caught. `None` means it panicked.
fn guarded<R>(f: impl FnOnce() -> R) -> Option<R> {
    let prior = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let result = catch_unwind(AssertUnwindSafe(f));
    std::panic::set_hook(prior);
    result.ok()
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

struct FixedIdle(Idle);

impl IdleCheck for FixedIdle {
    fn idle(&self, _dir: &Path, _settle: Duration) -> Idle {
        self.0
    }
}

struct PanicAt(&'static str);

impl Points for PanicAt {
    fn at(&self, name: &'static str) -> bool {
        if name == self.0 {
            panic!("injected panic at {name}");
        }
        false
    }
}

fn run(ctx: &Context, common: &Path, worktree: &Path, opts: &Options) {
    let deadline = Instant::now() + opts.budget;
    let listed = worktrees(ctx, common);
    let mut deny: Vec<PathBuf> = listed.iter().map(|p| canon(p)).collect();
    deny.push(canon(common));
    deny.push(canon(worktree));
    let Some(path) = safe_path(std::env::var_os("PATH"), &deny) else {
        return;
    };
    // The clone source: the first listed worktree that is not the new one (the main checkout
    // in the usual layout; the backend's anchor is chosen the same way).
    let new = canon(worktree);
    let source = listed.iter().find(|p| p.is_dir() && canon(p) != new);

    let runner = HookRunner {
        cancel: &ctx.cancel,
        deadline,
    };
    let panic_points = opts.panic_at.map(PanicAt);
    let mut engine = Engine::new(common, &runner, path);
    engine.cancel = Some(&ctx.cancel);
    engine.deadline = Some(deadline);
    if let Some(p) = &panic_points {
        engine.points = p;
    }
    let fixed_idle = opts.idle.map(FixedIdle);
    if let Some(i) = &fixed_idle {
        engine.idle = i;
    }
    let _ = engine.run(worktree, source.map(PathBuf::as_path));
}

/// Paths of the repository's non-bare worktrees, main first. Empty when Git cannot say.
fn worktrees(ctx: &Context, common: &Path) -> Vec<PathBuf> {
    let git = Git::new()
        .program(&ctx.real_git)
        .env(MARKER_ENV, &ctx.child_marker)
        .env(LEGACY_MARKER_ENV, &ctx.child_marker)
        .with_cancel(ctx.cancel.clone());
    match git.worktree_list(common) {
        Ok(list) => list
            .into_iter()
            .filter(|w| !matches!(w.head, tadpole_core::git::WorktreeHead::Bare))
            .map(|w| w.path)
            .collect(),
        Err(_) => Vec::new(),
    }
}

fn canon(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// `raw` (a `PATH`) without every entry that is relative, not UTF-8, unresolvable, or inside
/// one of the `deny` roots. `None` if nothing is left.
pub fn safe_path(raw: Option<OsString>, deny: &[PathBuf]) -> Option<String> {
    let raw = raw?;
    let mut kept: Vec<String> = Vec::new();
    for entry in std::env::split_paths(&raw) {
        if !entry.is_absolute() {
            continue;
        }
        let Some(text) = entry.to_str() else { continue };
        if text.contains(':') {
            continue;
        }
        let Ok(real) = std::fs::canonicalize(&entry) else {
            continue;
        };
        if deny.iter().any(|d| real.starts_with(d)) {
            continue;
        }
        if !kept.iter().any(|k| k == text) {
            kept.push(text.to_string());
        }
    }
    (!kept.is_empty()).then(|| kept.join(":"))
}

// ---------------------------------------------------------------------------
// the runner
// ---------------------------------------------------------------------------

/// Starts the engine's few package-manager processes the way `SystemRunner` does (cleaned
/// environment, own process group, capped output) and also stops one, with its whole group,
/// when the shim's cancel flag is set or the budget is spent.
struct HookRunner<'a> {
    cancel: &'a AtomicBool,
    deadline: Instant,
}

impl HookRunner<'_> {
    fn stop(&self) -> bool {
        self.cancel.load(Ordering::SeqCst) || Instant::now() >= self.deadline
    }
}

fn drain(mut r: impl Read + Send + 'static) -> JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut buf = [0u8; 16 << 10];
        while let Ok(n) = r.read(&mut buf) {
            if n == 0 {
                break;
            }
            let room = MAX_OUTPUT.saturating_sub(kept.len());
            kept.extend_from_slice(&buf[..n.min(room)]);
        }
        kept
    })
}

impl PmRunner for HookRunner<'_> {
    fn run(&self, cmd: &PmCommand) -> io::Result<PmOutput> {
        if self.stop() {
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        let mut c = SystemRunner::default().build_command(cmd)?;
        c.stdin(Stdio::null()).process_group(0);
        let mut child = c.spawn()?;
        let out = drain(child.stdout.take().expect("piped"));
        let err = drain(child.stderr.take().expect("piped"));
        let (status, killed) = loop {
            if let Some(s) = child.try_wait()? {
                break (s.code(), false);
            }
            if self.stop() {
                // Its own process group: no grandchild survives the shim.
                if let Ok(pid) = i32::try_from(child.id()) {
                    // SAFETY: signals the process group this function created above.
                    unsafe { libc::kill(-pid, libc::SIGKILL) };
                }
                let _ = child.kill();
                let _ = child.wait();
                break (None, true);
            }
            std::thread::sleep(POLL);
        };
        let text = |h: JoinHandle<Vec<u8>>| {
            String::from_utf8_lossy(&h.join().unwrap_or_default()).into_owned()
        };
        Ok(PmOutput {
            status,
            stdout: text(out),
            stderr: text(err),
            timed_out: killed,
        })
    }
}
