//! Process entry: guard, config, dispatch, then `exec` of the pinned Git.

use std::ffi::OsString;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use tadpole_core::git::launcher;

use crate::config::{config_path, Config, CONFIG_ENV};
use crate::dispatch::{decide, explain, AddHandler, Decision, Pinned};
use crate::fallback::{self, is_runnable, is_same_file};
use crate::guard::{Guard, LEGACY_MARKER_ENV, MARKER_ENV};
use crate::report::{explain_enabled, explain_line, Outcome, Report, EXPLAIN_ENV};
use crate::signals::{self, CancelToken};

/// Exit status when the shim cannot find or run the pinned Git, as a shell
/// reports a command it cannot run.
const EXIT_CANNOT_RUN: u8 = 127;
/// Exit status when shims are nested beyond the limit and no Git that is not a
/// shim can be run.
const EXIT_TOO_DEEP: u8 = 126;
const TOO_DEEP: &str = "tadpole git shim nested too deeply";

fn fail(code: u8, message: &str) -> ExitCode {
    eprintln!("git: {message}");
    ExitCode::from(code)
}

/// Runs one invocation. Returns only when it did not `exec`: after a handler
/// finished the work, or on an error. Never returns after a successful `exec`.
pub fn run(handler: &dyn AddHandler) -> ExitCode {
    run_args(std::env::args_os().skip(1).collect(), handler)
}

/// [`run`] with the argument list given (without the program name).
///
/// SIGINT and SIGTERM handlers are installed only when `args` are a supported
/// form, so a handler can stop its work. A passthrough never sees them: `exec`
/// resets caught signals to their defaults. If a signal arrived while the
/// handler ran, the process ends by that signal after the handler returned,
/// whether the handler finished, failed or declined.
pub fn run_args(args: Vec<OsString>, handler: &dyn AddHandler) -> ExitCode {
    let guard = Guard::from_markers(
        std::env::var_os(MARKER_ENV).as_deref(),
        std::env::var_os(LEGACY_MARKER_ENV).as_deref(),
    );
    if guard.too_deep() {
        return too_deep(&args, &guard);
    }

    // Without a usable pin the shim fails open: the next real Git runs, so a
    // lost config cannot break Git for everything behind the shim on PATH.
    let exe = std::env::current_exe().ok();
    let real_git = match exe
        .as_deref()
        .ok_or_else(|| "cannot locate itself".to_string())
        .and_then(pinned_git)
    {
        Ok(real_git) => real_git,
        Err(why) => return fail_open(&args, &guard, exe.as_deref(), &why, &[]),
    };

    let explain_on = explain_enabled(std::env::var_os(EXPLAIN_ENV).as_deref());
    let report = Report::default();
    if guard.nested() {
        report.set(Outcome::Declined { why: "nested" });
    } else {
        if let Ok(cwd) = std::env::current_dir() {
            let has_env = |name: &str| std::env::var_os(name).is_some();
            let cancel = if explain(&args, &has_env).is_none() {
                // A failed install must not stop the shim: it then runs without
                // cancellation, as before.
                signals::install().unwrap_or_default()
            } else {
                CancelToken::default()
            };
            // Apple's /usr/bin/git launcher costs an extra process per call, so
            // the Git calls a handler makes run the real Git behind it (same
            // version, see `tadpole_core::git::launcher`). Resolved only when a
            // handler is asked: the pass-through below runs the pin as
            // configured, so what Git starts sees the launcher's environment
            // exactly as under plain Git (#630).
            let pinned = Pinned {
                real_git: real_git.clone(),
                spawn_git: launcher::resolve_unverified,
                child_marker: guard.child_marker(),
                report: report.clone(),
            };
            if let Decision::Handled(code) =
                decide(&args, &cwd, &has_env, handler, &cancel, &pinned)
            {
                if explain_on {
                    print_explain(&report);
                }
                signals::die_if_signalled();
                return ExitCode::from(code);
            }
            // A signal that arrived while the handler declined is honoured
            // here rather than lost to the `exec` below.
            signals::die_if_signalled();
        }
    }

    if explain_on {
        print_explain(&report);
    }
    // Replaces this process with the pin as configured (never the Git behind
    // Apple's launcher, #630): same argv tail, cwd, stdio and environment, plus
    // the recursion guard (`MARKER_ENV` and its pre-rename `LEGACY_MARKER_ENV`).
    // Only returns on failure.
    let err = Command::new(&real_git)
        .args(&args)
        .env(MARKER_ENV, guard.child_marker())
        .env(LEGACY_MARKER_ENV, guard.child_marker())
        .exec();
    // The pin passed the checks above but cannot be run (removed since, or not
    // executable): open the same way as for a bad config.
    fail_open(
        &args,
        &guard,
        exe.as_deref(),
        &format!("cannot run pinned git {}: {err}", real_git.display()),
        &[real_git],
    )
}

/// Past the depth limit (audit C F10): a deep hook or alias chain still gets
/// plain Git, and a chain of shims still ends. Runs the first Git that is not a
/// shim (not this file, not a byte copy of it, no shim config beside it): the
/// pin, then `PATH`, then the fixed list. The child gets the next marker, so a
/// shim it reaches again counts on. Refuses (exit 126) only at the hard limit
/// or when every candidate is a shim. Off the hot path: only a too-deep marker
/// gets here.
fn too_deep(args: &[OsString], guard: &Guard) -> ExitCode {
    if guard.at_hard_limit() {
        return fail(EXIT_TOO_DEEP, TOO_DEEP);
    }
    let exe = std::env::current_exe().ok();
    let exe = exe.as_deref();
    let mut list: Vec<PathBuf> = exe.and_then(|e| pinned_git(e).ok()).into_iter().collect();
    list.extend(fallback::candidates(exe, &list));
    let list = fallback::not_shims(list, exe);
    // `exec` returns only when it failed; on success this never comes back.
    fallback::try_each(&list, |git| {
        Command::new(git)
            .args(args)
            .env(MARKER_ENV, guard.child_marker())
            .env(LEGACY_MARKER_ENV, guard.child_marker())
            .exec()
    });
    fail(
        EXIT_TOO_DEEP,
        &format!("{TOO_DEEP} and no git that is not a shim could be run"),
    )
}

/// The pinned Git named by the config, or why there is none: the config is
/// missing, unreadable or invalid, or the pin is missing, not runnable, or the
/// shim itself.
fn pinned_git(exe: &Path) -> Result<PathBuf, String> {
    let path = config_path(std::env::var_os(CONFIG_ENV), exe);
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {}", path.display(), e.kind()))?;
    let config = Config::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    if is_same_file(&config.real_git, exe) {
        return Err(format!(
            "configured real_git {} is the shim itself",
            config.real_git.display()
        ));
    }
    if !is_runnable(&config.real_git) {
        return Err(format!(
            "configured real_git {} is missing or not runnable",
            config.real_git.display()
        ));
    }
    Ok(config.real_git)
}

/// Runs the next `git` that is not this shim, with argv, environment and stdio
/// unchanged and nothing printed. A candidate that cannot be started (an
/// `exec` error, for example a script whose interpreter is gone) is skipped for
/// the next one, and so is `failed` (a pin that already could not be started).
/// Only when none can run: a clear refusal, exit 127. `why` is for that
/// refusal only.
fn fail_open(
    args: &[OsString],
    guard: &Guard,
    exe: Option<&Path>,
    why: &str,
    failed: &[PathBuf],
) -> ExitCode {
    let candidates = fallback::candidates(exe, failed);
    // `exec` returns only when it failed; on success this never comes back.
    let failures = fallback::try_each(&candidates, |git| {
        Command::new(git)
            .args(args)
            .env(MARKER_ENV, guard.child_marker())
            .env(LEGACY_MARKER_ENV, guard.child_marker())
            .exec()
    });
    fail(
        EXIT_CANNOT_RUN,
        &fallback::none_found_message(why, &failures),
    )
}

/// The explain line (opt-in, `TADPOLE_GIT_SHIM_EXPLAIN=1`): one line on stderr.
fn print_explain(report: &Report) {
    let outcome = report
        .get()
        .unwrap_or(Outcome::Declined { why: "no_decision" });
    let _ = writeln!(std::io::stderr().lock(), "{}", explain_line(&outcome));
}
