//! Process entry: guard, config, dispatch, then `exec` of the pinned Git.

use std::ffi::OsString;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitCode};

use crate::config::{config_path, Config, CONFIG_ENV};
use crate::dispatch::{decide, AddHandler, Decision};
use crate::guard::{Guard, MARKER_ENV};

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
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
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

    if !guard.nested() {
        if let Ok(cwd) = std::env::current_dir() {
            let has_env = |name: &str| std::env::var_os(name).is_some();
            if let Decision::Handled(code) = decide(&args, &cwd, &has_env, handler) {
                return ExitCode::from(code);
            }
        }
    }

    // Replaces this process: same argv tail, cwd, stdio and environment, plus
    // the marker. Only returns on failure.
    let err = Command::new(&config.real_git)
        .args(&args)
        .env(MARKER_ENV, guard.child_marker())
        .exec();
    fail(
        EXIT_CANNOT_RUN,
        &format!("cannot run pinned git {}: {err}", config.real_git.display()),
    )
}

/// True when both paths name the same file (symlinks followed).
fn is_same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}
