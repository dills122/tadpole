//! Process entry: guard, config, dispatch, then `exec` of the pinned Git.

use std::ffi::OsString;
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitCode};

use treepool_core::git::launcher;

use crate::config::{config_path, Config, CONFIG_ENV};
use crate::dispatch::{decide, explain, AddHandler, Decision, Pinned};
use crate::guard::{Guard, MARKER_ENV};
use crate::report::{explain_enabled, explain_line, Outcome, Report, EXPLAIN_ENV};
use crate::signals::{self, CancelToken};

/// Exit status when the shim cannot find or run the pinned Git, as a shell
/// reports a command it cannot run.
const EXIT_CANNOT_RUN: u8 = 127;
/// Exit status when shims are nested beyond the limit.
const EXIT_TOO_DEEP: u8 = 126;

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
    let guard = Guard::from_marker(std::env::var_os(MARKER_ENV).as_deref());
    if guard.too_deep() {
        return fail(EXIT_TOO_DEEP, "treepool git shim nested too deeply");
    }

    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            return fail(
                EXIT_CANNOT_RUN,
                &format!("treepool git shim is not configured (cannot locate itself: {e})"),
            )
        }
    };
    let path = config_path(std::env::var_os(CONFIG_ENV), &exe);
    let config = match std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {}", path.display(), e.kind()))
        .and_then(|text| Config::parse(&text).map_err(|e| format!("{}: {e}", path.display())))
    {
        Ok(config) => config,
        Err(why) => {
            return fail(
                EXIT_CANNOT_RUN,
                &format!(
                "treepool git shim is not configured ({why}); refusing to guess which git to run"
            ),
            )
        }
    };
    if is_same_file(&config.real_git, &exe) {
        return fail(
            EXIT_CANNOT_RUN,
            &format!(
                "configured real_git {} is the shim itself; refusing to run",
                config.real_git.display()
            ),
        );
    }

    // Apple's /usr/bin/git launcher costs an extra process per call. When the
    // pinned Git is the launcher, run the real Git behind it (same version, see
    // `treepool_core::git::launcher`); anything uncertain keeps the pin as is.
    // Done after the self-check above, once, and used for every Git this run starts.
    let real_git = launcher::resolve_unverified(&config.real_git);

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
            let pinned = Pinned {
                real_git: real_git.clone(),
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
    // Replaces this process: same argv tail, cwd, stdio and environment, plus
    // the marker. Only returns on failure.
    let err = Command::new(&real_git)
        .args(&args)
        .env(MARKER_ENV, guard.child_marker())
        .exec();
    fail(
        EXIT_CANNOT_RUN,
        &format!("cannot run pinned git {}: {err}", real_git.display()),
    )
}

/// The explain line (opt-in, `TREEPOOL_GIT_SHIM_EXPLAIN=1`): one line on stderr.
fn print_explain(report: &Report) {
    let outcome = report
        .get()
        .unwrap_or(Outcome::Declined { why: "no_decision" });
    let _ = writeln!(std::io::stderr().lock(), "{}", explain_line(&outcome));
}

/// True when both paths name the same file (symlinks followed).
fn is_same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}
