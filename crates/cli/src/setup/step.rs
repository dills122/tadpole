//! What a setup step is ([`Step`]), what it finds ([`Check`]), what it needs beyond the overall
//! yes ([`Consent`]), and the machine and the record it works on ([`Ctx`]).
//!
//! `check`, `consent` and `data` run before the person is asked, and in a dry run too, so they
//! must only read. Changes belong in `apply` (or `apply_reviewed`).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

use super::enrol::Enroller;
use super::manifest::Manifest;
use super::preflight::{RealHost, SetupHost};
use super::stopped;
use super::upgrade::Upgrader;

/// What the user asked for on the command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Options {
    pub dry_run: bool,
    pub yes: bool,
}

/// The options that choose or allow things. A step that changes something outside `~/.tadpole`
/// (the PATH line, the login agents) only runs without a question when its own flag is given.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Flags {
    /// The folder holding `tadpole` and `tadpoled` (and the shim), instead of this program's own.
    pub from: Option<String>,
    /// Where `Tadpole.app` is.
    pub app: Option<String>,
    /// The real Git to pin, instead of the first one found.
    pub git: Option<String>,
    /// The shell whose startup file gets the PATH line (`zsh`, `bash` or `fish`).
    pub shell: Option<String>,
    pub add_path_line: bool,
    pub login_service: bool,
    pub login_app: bool,
    pub no_service: bool,
    /// Repositories to enrol (`--repo`, repeatable).
    pub repos: Vec<String>,
    /// Run the throwaway self-test.
    pub self_test: bool,
    /// Put the previous version back (`--rollback`).
    pub rollback: bool,
    /// With `--rollback`: put the saved state back even without a sign that the old version
    /// needs it, after keeping a copy of the current one (`--restore-state`).
    pub restore_state: bool,
    /// During an upgrade, do not ask the running app to quit (`--keep-app`).
    pub keep_app: bool,
    /// Stop keeping the previous version for rollback (`--retire-rollback`, #871).
    pub retire_rollback: bool,
    /// Run only these steps, by id (`--only`, repeatable). Empty means every step.
    pub only: Vec<String>,
    /// Finish an update and nothing else (`--upgrade-only`, #909): only the upgrade steps, after
    /// gates that stop for anything a person must decide; the result in `finish`.
    pub upgrade_only: bool,
    /// Print progress as JSON Lines on stderr (`--events`, #909).
    pub events: bool,
    /// With `--upgrade-only`: the person chose to update again after a rollback (`--release-hold`).
    pub release_hold: bool,
}

/// Where `upgrade-prep` stopped when it failed, for the `finish` object of `--upgrade-only`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrepFailure {
    /// The app did not quit (only without `--keep-app`). Nothing was changed.
    AppDidNotQuit,
    /// The service could not be stopped, or still answered after the wait. Nothing was replaced.
    NotStopped,
    /// The service was stopped, then keeping the old version failed. Nothing was replaced;
    /// `restarted` says whether the old service answers again.
    AfterStop { restarted: bool },
}

/// What is wrong, and what to do about it, in plain words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub what: String,
    pub fix: String,
}

pub(super) fn problem(what: impl Into<String>, fix: impl Into<String>) -> Problem {
    Problem {
        what: what.into(),
        fix: fix.into(),
    }
}

/// What a step finds when it looks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    /// A read-only step that always runs, and what it found.
    Ok(String),
    /// Already true; nothing to do.
    Done(String),
    /// Not yet true. The sentence says what applying would do.
    Todo(String),
    /// Cannot go ahead. Nothing has been written.
    Refuse(Problem),
    /// Left out, and why: the user's own choice or something this Mac does not have.
    Skip(String),
}

/// Whether a step needs more than the overall yes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Consent {
    /// The overall yes covers it.
    Default,
    /// It changes something the user owns outside `~/.tadpole`. Without its own flag it is asked
    /// about in a terminal, and left out (with `skipped_note`) everywhere else, `--yes` included.
    Own {
        granted: bool,
        question: String,
        skipped_note: String,
    },
}

/// The service and the login agents, as setup sees them. The real one drives the existing
/// `service` and `app` commands; tests use a fake so no real service or launchd is touched.
pub trait Services {
    /// Does something answer on the service socket?
    fn answers(&self) -> bool;
    /// Wait until the stopped service no longer owns its socket or state.
    fn wait_stopped(&self) -> Result<(), String> {
        let start = std::time::Instant::now();
        stopped::wait(
            || {
                if self.answers() {
                    Err("Something still answers on the service's socket.".into())
                } else {
                    Ok(())
                }
            },
            || start.elapsed(),
            std::thread::sleep,
        )
    }
    /// Is a plain-process service (not the launchd agent) running?
    fn manual_running(&self) -> bool;
    fn stop_manual(&self) -> Result<(), String>;
    /// Is our service agent installed, loaded, and recording exactly this program?
    fn agent_runs(&self, daemon: &Path) -> bool;
    fn install_agent(&self, daemon: &Path) -> Result<(), String>;
    fn start_plain(&self, daemon: &Path) -> Result<(), String>;
    /// Does our app login agent open exactly this app?
    fn app_login_installed(&self, app: &Path) -> bool;
    fn install_app_login(&self, app: &Path) -> Result<(), String>;
    /// The three undo calls, for `tadpole uninstall` (#339).
    fn uninstall_agent(&self) -> Result<(), String>;
    fn stop_service(&self) -> Result<(), String>;
    fn uninstall_app_login(&self) -> Result<(), String>;
    /// Ask the app to quit, only when it is running (never starts it).
    fn quit_app(&self, app: &Path) -> Result<(), String>;
}

/// Everything a step may look at or change.
pub struct Ctx<'a> {
    pub home: Option<PathBuf>,
    pub path_env: Option<OsString>,
    pub host: &'a dyn SetupHost,
    pub services: &'a dyn Services,
    pub enroller: &'a dyn Enroller,
    pub upgrader: &'a dyn Upgrader,
    pub flags: Flags,
    /// The folder setup was started in.
    pub cwd: Option<PathBuf>,
    /// The folder this program runs from (`Tadpole.app/Contents/Helpers` or `target/release`).
    pub exe_dir: Option<PathBuf>,
    /// `$SHELL`.
    pub shell_env: Option<String>,
    pub version: &'a str,
    /// The record being built. Written to disk by the `manifest` step and after each later step.
    pub manifest: Manifest,
    /// Whether `install.json` exists on disk yet.
    pub manifest_on_disk: bool,
    /// Where progress events go (`--events`); `None` prints none.
    pub events: Option<&'a dyn Fn(&Value)>,
    /// Set by `upgrade-prep` when it fails, so `--upgrade-only` can say what is true afterwards.
    pub prep_failure: Option<PrepFailure>,
}

impl<'a> Ctx<'a> {
    /// This account, this machine. Only `main.rs` calls it.
    pub fn real(
        host: &'a RealHost,
        services: &'a dyn Services,
        enroller: &'a dyn Enroller,
        upgrader: &'a dyn Upgrader,
        flags: Flags,
    ) -> Ctx<'a> {
        let now = SystemTime::now();
        Ctx {
            home: std::env::var_os("HOME")
                .filter(|h| !h.is_empty())
                .map(PathBuf::from),
            path_env: std::env::var_os("PATH"),
            host,
            services,
            enroller,
            upgrader,
            flags,
            cwd: std::env::current_dir().ok(),
            exe_dir: std::env::current_exe()
                .ok()
                .and_then(|e| e.parent().map(Path::to_path_buf)),
            shell_env: std::env::var("SHELL").ok().filter(|s| !s.is_empty()),
            version: env!("CARGO_PKG_VERSION"),
            manifest: Manifest::new(env!("CARGO_PKG_VERSION"), now),
            manifest_on_disk: false,
            events: None,
            prep_failure: None,
        }
    }

    /// Print one progress event, when `--events` asked for them.
    pub fn emit(&self, event: Value) {
        if let Some(sink) = self.events {
            sink(&event);
        }
    }

    pub fn install_dir(&self) -> Option<PathBuf> {
        self.home.as_ref().map(|h| h.join(".tadpole"))
    }
    pub fn manifest_path(&self) -> Option<PathBuf> {
        self.install_dir().map(|d| d.join("install.json"))
    }
    /// `~/...` for a path under the home folder, for text people read.
    pub fn tilde(&self, path: &Path) -> String {
        match self.home.as_deref().and_then(|h| path.strip_prefix(h).ok()) {
            Some(rest) => format!("~/{}", rest.display()),
            None => path.display().to_string(),
        }
    }
}

/// One named piece of setup. Later steps (programs, shim, PATH line, service, ...) are added to
/// `setup::steps` and take part in the same dry run and manifest.
pub trait Step {
    fn id(&self) -> &'static str;
    /// Is it already true, and if not what would applying do? Reads only.
    fn check(&self, ctx: &Ctx<'_>) -> Check;
    /// What this step needs beyond the overall yes.
    fn consent(&self, _ctx: &Ctx<'_>) -> Consent {
        Consent::Default
    }
    /// Facts about this step for programs that read `--json`, so they need not read them out of
    /// the sentence. Added to the step as `data`; most steps have none.
    fn data(&self, _ctx: &Ctx<'_>) -> Option<Value> {
        None
    }
    /// Do it. Returns a short sentence on what was done.
    fn apply(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem>;
    /// A step that writes a reviewed file must use the same snapshot it checks.
    /// Mark the run changed if publication succeeds but a later check fails.
    fn apply_reviewed(
        &self,
        ctx: &mut Ctx<'_>,
        _data: Option<&Value>,
        _changed: &mut bool,
    ) -> Result<String, Problem> {
        self.apply(ctx)
    }
    /// Read the result back.
    fn verify(&self, ctx: &Ctx<'_>) -> Result<(), Problem>;
}
