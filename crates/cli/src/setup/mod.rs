//! `tadpole setup`: the engine behind the command and the app's first-run screen.
//!
//! Setup is a list of named steps. Every step can **check** whether it is already true (and say
//! what it would do if not), **apply** it, **verify** it by reading it back, and **undo** it.
//! The engine refuses before it writes, shows the plan, asks (or takes `--yes`), applies the
//! steps in order, and records each finished step in the install manifest. A failed step stops
//! the run and is not recorded; the next run picks up where this one stopped. Setup never
//! downloads anything and never uses `sudo`.

mod enrol;
pub(crate) mod manifest;
pub(crate) mod path_line;
mod preflight;
#[allow(dead_code)] // used by the `binaries` step and `tadpole uninstall`
pub(crate) mod sha256;
pub(crate) mod shell_inventory;
mod steps_files;
mod steps_service;
mod stopped;
#[cfg(test)]
mod tests;
pub(crate) mod upgrade;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::{json, Value};

use crate::commands::Output;
use crate::error::{exit, CliError};
pub use enrol::{Enroller, RealEnroller};
use manifest::Manifest;
pub use preflight::{RealHost, SetupHost};
pub use steps_service::RealServices;
pub use upgrade::{RealUpgrader, Upgrader};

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
    /// With `--rollback` to a version-1 helper: remove the newer PATH lines Tadpole wrote
    /// first, instead of carrying them (`--remove-added-shell-lines`, #871).
    pub remove_added_shell_lines: bool,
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
    #[allow(dead_code)]
    fn uninstall_agent(&self) -> Result<(), String>;
    #[allow(dead_code)]
    fn stop_service(&self) -> Result<(), String>;
    #[allow(dead_code)]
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
/// [`steps`] and take part in the same dry run, manifest and undo.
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
    /// Take back what `apply` did, as recorded in the manifest. Used by `tadpole uninstall`.
    #[allow(dead_code)] // consumed by `tadpole uninstall` (#339)
    fn undo(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem>;
}

/// Step 2, `manifest`: create `~/.tadpole/install.json`, the record every later step adds to.
struct ManifestStep;

impl ManifestStep {
    fn problem(&self, ctx: &Ctx<'_>, why: &str) -> Problem {
        let shown = ctx
            .manifest_path()
            .map(|p| ctx.tilde(&p))
            .unwrap_or_else(|| "~/.tadpole/install.json".into());
        Problem {
            what: format!("{shown} is there but Tadpole cannot use it: {why}."),
            fix: format!("Setup will not overwrite it. Move it aside (for example `mv {shown} {shown}.old`) and run `tadpole setup` again."),
        }
    }
}

impl Step for ManifestStep {
    fn id(&self) -> &'static str {
        "manifest"
    }
    fn check(&self, ctx: &Ctx<'_>) -> Check {
        let Some(path) = ctx.manifest_path() else {
            return Check::Refuse(Problem {
                what: "HOME is not set.".into(),
                fix: "Run setup from a normal terminal window.".into(),
            });
        };
        if let Some(home) = ctx.home.as_deref() {
            if let Err(why) = crate::install_permissions::validate(home, &path) {
                return Check::Refuse(self.problem(ctx, &why));
            }
        }
        if let Some(dir) = path.parent() {
            if let Ok(meta) = std::fs::symlink_metadata(dir) {
                if !meta.is_dir() && !meta.file_type().is_symlink() {
                    return Check::Refuse(Problem {
                        what: format!("{} exists but is not a folder.", ctx.tilde(dir)),
                        fix: "Move it aside, then run `tadpole setup` again.".into(),
                    });
                }
            }
        }
        match Manifest::load(&path) {
            Ok(Some(_))
                if ctx.home.as_deref().is_some_and(|home| {
                    crate::install_permissions::needs_tightening(home, &path)
                }) =>
            {
                Check::Todo(
                    "tighten group/other writable permissions on ~/.tadpole and its install record"
                        .into(),
                )
            }
            Ok(Some(m)) => Check::Done(format!(
                "{} (set up by Tadpole {})",
                ctx.tilde(&path),
                m.version
            )),
            Ok(None) => Check::Todo(format!(
                "write {}, the record of what setup does (so it can be undone)",
                ctx.tilde(&path)
            )),
            Err(why) => Check::Refuse(self.problem(ctx, &why)),
        }
    }
    fn apply(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        let path = ctx.manifest_path().expect("checked by `check`");
        let home = ctx.home.as_deref().expect("manifest check requires HOME");
        let mut changes = crate::install_permissions::directory(home, &home.join(".tadpole"))
            .map_err(|why| self.problem(ctx, &why))?;
        if path.exists() {
            changes.extend(
                crate::install_permissions::repair_file(home, &path, 0o644)
                    .map_err(|why| self.problem(ctx, &why))?,
            );
        }
        ctx.manifest.save(&path).map_err(|e| Problem {
            what: format!("Cannot write {}: {e}.", ctx.tilde(&path)),
            fix: "Check that your home folder has room and is writable, then run setup again."
                .into(),
        })?;
        ctx.manifest_on_disk = true;
        Ok(format!(
            "wrote {}{}",
            ctx.tilde(&path),
            if changes.is_empty() {
                String::new()
            } else {
                format!("; {}", changes.join("; "))
            }
        ))
    }
    fn verify(&self, ctx: &Ctx<'_>) -> Result<(), Problem> {
        let path = ctx.manifest_path().expect("checked by `check`");
        match Manifest::load(&path) {
            Ok(Some(m)) if m == ctx.manifest => Ok(()),
            Ok(_) => Err(Problem {
                what: format!("{} does not read back as written.", ctx.tilde(&path)),
                fix: "Run `tadpole setup` again.".into(),
            }),
            Err(why) => Err(self.problem(ctx, &why)),
        }
    }
    fn undo(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        let path = ctx.manifest_path().expect("manifest step has a home");
        std::fs::remove_file(&path).map_err(|e| Problem {
            what: format!("Cannot remove {}: {e}.", ctx.tilde(&path)),
            fix: "Remove it by hand.".into(),
        })?;
        ctx.manifest_on_disk = false;
        Ok(format!("removed {}", ctx.tilde(&path)))
    }
}

/// The steps, in the order they run. New steps are added here.
fn steps() -> Vec<Box<dyn Step>> {
    vec![
        Box::new(preflight::Preflight),
        Box::new(ManifestStep),
        Box::new(upgrade::UpgradePrep),
        Box::new(steps_files::Binaries),
        Box::new(steps_files::Shim),
        Box::new(path_line::PathLine),
        Box::new(steps_service::ServiceLogin),
        Box::new(steps_service::ServiceNow),
        Box::new(upgrade::UpgradeVerify),
        Box::new(enrol::Enrol),
        Box::new(enrol::SelfTest),
        Box::new(steps_service::AppPath),
        Box::new(steps_service::AppLogin),
    ]
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Ok,
    AlreadyDone,
    WouldDo,
    Done,
    Refused,
    Failed,
    NotChecked,
    Skipped,
}

impl Status {
    fn key(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::AlreadyDone => "already_done",
            Status::WouldDo => "would_do",
            Status::Done => "done",
            Status::Refused => "refused",
            Status::Failed => "failed",
            Status::NotChecked => "not_checked",
            Status::Skipped => "skipped",
        }
    }
    fn word(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::AlreadyDone => "already done",
            Status::WouldDo => "would do",
            Status::Done => "done",
            Status::Refused => "REFUSED",
            Status::Failed => "FAILED",
            Status::NotChecked => "not checked",
            Status::Skipped => "skipped",
        }
    }
}

struct Line {
    /// The step's own number (1-based), kept when `--only` leaves other steps out of the report.
    n: usize,
    /// Whether the report shows it (all of them, except the steps `--only` left out).
    shown: bool,
    id: &'static str,
    status: Status,
    detail: String,
    fix: Option<String>,
    data: Option<Value>,
}

/// Run setup for the account in `ctx`. `interactive` says whether a person can answer `ask`.
pub fn run(
    ctx: &mut Ctx<'_>,
    opts: Options,
    interactive: bool,
    ask: &mut dyn FnMut(&str) -> Result<bool, CliError>,
) -> Result<Output, CliError> {
    if ctx.flags.rollback {
        return upgrade::rollback(ctx, opts.yes, opts.dry_run, interactive, ask);
    }
    if ctx.flags.retire_rollback {
        return upgrade::retire(ctx, opts.yes, opts.dry_run, interactive, ask);
    }
    run_steps(&steps(), ctx, opts, interactive, ask)
}

fn run_steps(
    steps: &[Box<dyn Step>],
    ctx: &mut Ctx<'_>,
    opts: Options,
    interactive: bool,
    ask: &mut dyn FnMut(&str) -> Result<bool, CliError>,
) -> Result<Output, CliError> {
    // `--only` names steps; a name that is not a step is a mistake, said before anything is read.
    if let Some(bad) = ctx
        .flags
        .only
        .iter()
        .find(|o| !steps.iter().any(|s| s.id() == o.as_str()))
    {
        let ids: Vec<&str> = steps.iter().map(|s| s.id()).collect();
        return Err(CliError::Usage(format!(
            "`{bad}` is not a setup step (for `--only`). The steps are: {}.",
            ids.join(", ")
        )));
    }
    // The record on disk, so the `update` object is worked out before anything runs (#909).
    load_record(ctx);
    let update = upgrade::update_object(ctx);
    if ctx.flags.upgrade_only {
        let mut out = run_upgrade_only(steps, ctx, opts, interactive, ask)?;
        out.json["update"] = update;
        return Ok(out);
    }
    let only_mode = !ctx.flags.only.is_empty();
    let mode = if only_mode { Mode::Only } else { Mode::All };
    let mut out = run_selected(steps, ctx, opts, interactive, ask, mode)?;
    out.json["update"] = update;
    if only_mode {
        let ids: Vec<&str> = steps
            .iter()
            .map(|s| s.id())
            .filter(|id| ctx.flags.only.iter().any(|o| o == id))
            .collect();
        out.json["only"] = json!(ids);
    }
    Ok(out)
}

/// Which steps a run applies: all of them, the ones `--only` names, or the upgrade steps.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    All,
    Only,
    UpgradeOnly,
}

/// The steps `--upgrade-only` runs (finish-updating.md section 13.2). Never `path-line`,
/// `enrol`, `selftest`, `app` or `app-login`.
const UPGRADE_STEPS: [&str; 8] = [
    "preflight",
    "manifest",
    "upgrade-prep",
    "binaries",
    "shim",
    "service-login",
    "service",
    "upgrade-verify",
];

/// Start from the record already on disk, so later steps see what earlier runs did and add to
/// it. A missing or unreadable file is left to the `manifest` step, which reports it.
fn load_record(ctx: &mut Ctx<'_>) {
    if let Some(path) = ctx.manifest_path() {
        if let Ok(Some(existing)) = Manifest::load(&path) {
            ctx.manifest = existing;
            ctx.manifest_on_disk = true;
        }
    }
}

/// The `finish` object of `--upgrade-only` (section 13.3).
fn finish_json(
    ctx: &Ctx<'_>,
    from: Option<&str>,
    result: &str,
    kind: Option<&str>,
    retry: Option<&str>,
    restarted: bool,
    reason: Option<String>,
) -> Value {
    json!({
        "result": result,
        "needs_attention_kind": kind,
        "retry_reason": retry,
        "service_restarted": restarted,
        "reason": reason,
        "from": from,
        "to": ctx.version,
    })
}

/// `tadpole setup --upgrade-only` (#909): the gates, then only the upgrade steps, then what is
/// true afterwards in `finish`. The app reads `finish.result`, not the exit code.
fn run_upgrade_only(
    steps: &[Box<dyn Step>],
    ctx: &mut Ctx<'_>,
    opts: Options,
    interactive: bool,
    ask: &mut dyn FnMut(&str) -> Result<bool, CliError>,
) -> Result<Output, CliError> {
    let from = ctx.manifest_on_disk.then(|| ctx.manifest.version.clone());
    let heading = format!("Tadpole setup {} (finish an update)", ctx.version);
    let stop = |ctx: &Ctx<'_>, kind: &str, p: Problem| Output {
        json: json!({
            "dry_run": false, "outcome": "refused", "changed": false, "steps": [],
            "finish": finish_json(ctx, from.as_deref(), "refused_needs_decision", Some(kind), None, false,
                Some(format!("{} {}", p.what, p.fix))),
        }),
        text: format!("{heading}\n{}\nHow to fix: {}", p.what, p.fix),
        code: exit::REFUSED,
    };
    match upgrade::upgrade_only_gate(ctx) {
        Some(upgrade::Gate::UpToDate) => {
            return Ok(Output {
                json: json!({
                    "dry_run": false, "outcome": "nothing_to_do", "changed": false, "steps": [],
                    "finish": finish_json(ctx, from.as_deref(), "up_to_date", None, None, false, None),
                }),
                text: format!(
                    "{heading}\nNothing to finish: the programs in ~/.tadpole are already this version's."
                ),
                code: exit::OK,
            });
        }
        Some(upgrade::Gate::Needs(kind, p)) => return Ok(stop(ctx, kind, p)),
        None => {}
    }
    // The person chose to update again after a rollback: record it before anything else.
    if ctx.flags.release_hold {
        if let Err(p) = upgrade::clear_hold(ctx) {
            return Ok(stop(ctx, "other", p));
        }
    }
    let mut out = run_selected(steps, ctx, opts, interactive, ask, Mode::UpgradeOnly)?;
    out.json["finish"] = classify_finish(ctx, &out, from.as_deref());
    Ok(out)
}

/// What a finished `--upgrade-only` run means for the app (section 13.3), from the report and
/// from where `upgrade-prep` stopped.
fn classify_finish(ctx: &Ctx<'_>, out: &Output, from: Option<&str>) -> Value {
    let lines: Vec<&Value> = out.json["steps"]
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    let with = |status: &str| lines.iter().copied().find(|l| l["status"] == status);
    let reason = |l: &Value| {
        let what = l["detail"].as_str().unwrap_or_default();
        match l["fix"].as_str() {
            Some(fix) => format!("{what} {fix}"),
            None => what.to_string(),
        }
    };
    let f = |result: &str,
             kind: Option<&str>,
             retry: Option<&str>,
             restarted: bool,
             why: Option<String>| {
        finish_json(ctx, from, result, kind, retry, restarted, why)
    };
    match out.json["outcome"].as_str().unwrap_or_default() {
        "done" => f("done", None, None, false, None),
        "nothing_to_do" | "skipped" => f("up_to_date", None, None, false, None),
        "refused" => match with("refused") {
            Some(l) if l["id"] == "upgrade-prep" => f(
                "refused_retryable",
                None,
                Some("worktree_being_created"),
                false,
                Some(reason(l)),
            ),
            Some(l) => f("refused_needs_decision", Some("other"), None, false, Some(reason(l))),
            None => f("refused_needs_decision", Some("other"), None, false, None),
        },
        "stopped" => match with("failed") {
            None => f(
                "refused_retryable",
                None,
                Some("another_setup_running"),
                false,
                Some("Another Tadpole command was changing ~/.tadpole/install.json. Nothing was changed.".into()),
            ),
            Some(l) => {
                let why = Some(reason(l));
                match l["id"].as_str().unwrap_or_default() {
                    "preflight" | "manifest" => {
                        f("refused_needs_decision", Some("other"), None, false, why)
                    }
                    "upgrade-prep" => match ctx.prep_failure {
                        Some(PrepFailure::AppDidNotQuit) => {
                            f("refused_retryable", None, Some("app_did_not_quit"), false, why)
                        }
                        Some(PrepFailure::NotStopped) => {
                            f("refused_retryable", None, Some("service_did_not_stop"), false, why)
                        }
                        Some(PrepFailure::AfterStop { restarted }) => {
                            f("failed_before_replace", None, None, restarted, why)
                        }
                        None => f("failed_before_replace", None, None, false, why),
                    },
                    _ => f("failed_after_replace", None, None, false, why),
                }
            }
        },
        _ => f("refused_needs_decision", Some("other"), None, false, None),
    }
}

/// An earlier step that was left out by `--only` still has to be in place for a later one.
fn blocks_later_steps(check: &Check, own_consent: bool) -> bool {
    match check {
        Check::Refuse(_) => true,
        Check::Todo(_) => !own_consent,
        _ => false,
    }
}

fn run_selected(
    steps: &[Box<dyn Step>],
    ctx: &mut Ctx<'_>,
    opts: Options,
    interactive: bool,
    ask: &mut dyn FnMut(&str) -> Result<bool, CliError>,
    mode: Mode,
) -> Result<Output, CliError> {
    let only_mode = mode != Mode::All;
    let selected: Vec<bool> = steps
        .iter()
        .map(|s| match mode {
            Mode::All => true,
            Mode::Only => ctx.flags.only.iter().any(|o| o == s.id()),
            Mode::UpgradeOnly => UPGRADE_STEPS.contains(&s.id()),
        })
        .collect();
    // What to run again after a stop: the same chosen steps in `--only` mode (H8), else the whole run.
    let again = if mode == Mode::UpgradeOnly {
        "tadpole setup --upgrade-only".to_string()
    } else if only_mode {
        let ids: Vec<String> = steps
            .iter()
            .zip(&selected)
            .filter(|(_, &sel)| sel)
            .map(|(s, _)| format!("--only {}", s.id()))
            .collect();
        format!("tadpole setup {}", ids.join(" "))
    } else {
        "tadpole setup".to_string()
    };
    // 0. Start from the record already on disk.
    load_record(ctx);
    // 1. Look at every step first. Nothing is written until all of them have been looked at.
    //    With `--only` every step is still looked at (reading only), so a chosen step can say
    //    which earlier one it needs; only the chosen steps are reported and applied.
    let mut lines: Vec<Line> = Vec::new();
    let mut checks: Vec<Check> = Vec::new();
    let mut asks: Vec<bool> = Vec::new();
    let mut own: Vec<bool> = Vec::new();
    let mut refused = false;
    for (index, step) in steps.iter().enumerate() {
        let n = index + 1;
        let shown = selected[index];
        if refused && !only_mode {
            lines.push(Line {
                n,
                shown,
                id: step.id(),
                status: Status::NotChecked,
                detail: "not looked at: an earlier step was refused".into(),
                fix: None,
                data: None,
            });
            checks.push(Check::Ok(String::new()));
            asks.push(false);
            own.push(false);
            continue;
        }
        let mut check = step.check(ctx);
        let mut ask_first = false;
        let mut own_consent = false;
        if matches!(check, Check::Todo(_)) {
            if let Consent::Own {
                granted,
                skipped_note,
                ..
            } = step.consent(ctx)
            {
                own_consent = true;
                if !granted {
                    // `--upgrade-only` never asks for, or adds, anything the person has not
                    // chosen before (review of #910): a login agent not chosen stays left out.
                    if opts.yes || !interactive || mode == Mode::UpgradeOnly {
                        check = Check::Skip(skipped_note);
                    } else {
                        ask_first = true;
                    }
                }
            }
        }
        asks.push(ask_first);
        own.push(own_consent);
        let data = if matches!(check, Check::Refuse(_)) {
            None
        } else {
            step.data(ctx)
        };
        let line = match &check {
            Check::Ok(d) => Line {
                n,
                shown,
                id: step.id(),
                status: Status::Ok,
                detail: d.clone(),
                fix: None,
                data,
            },
            Check::Done(d) => Line {
                n,
                shown,
                id: step.id(),
                status: Status::AlreadyDone,
                detail: d.clone(),
                fix: None,
                data,
            },
            Check::Todo(d) => Line {
                n,
                shown,
                id: step.id(),
                status: Status::WouldDo,
                detail: if ask_first {
                    format!("{d} (asks first)")
                } else {
                    d.clone()
                },
                fix: None,
                data,
            },
            Check::Skip(d) => Line {
                n,
                shown,
                id: step.id(),
                status: Status::Skipped,
                detail: d.clone(),
                fix: None,
                data,
            },
            Check::Refuse(p) => {
                refused = true;
                Line {
                    n,
                    shown,
                    id: step.id(),
                    status: Status::Refused,
                    detail: p.what.clone(),
                    fix: Some(p.fix.clone()),
                    data: None,
                }
            }
        };
        lines.push(line);
        checks.push(check);
    }
    if only_mode {
        // A chosen step that needs an earlier step which is neither chosen nor in place says so.
        for i in 0..steps.len() {
            if !selected[i] || lines[i].status == Status::Refused {
                continue;
            }
            let needed = (0..i).find(|&j| {
                !selected[j]
                    && blocks_later_steps(&checks[j], own[j])
                    // Prepared by an earlier `--only upgrade-prep` call: its check says "to do"
                    // for as long as the old programs are in place, but it must not run twice.
                    // Only a "to do" is excused, never a refusal (a freeze after the preparation).
                    && !(steps[j].id() == "upgrade-prep"
                        && matches!(checks[j], Check::Todo(_))
                        && upgrade::prep_done(ctx))
                    // The PATH line is never part of finishing an update, nor needed by it.
                    && !(mode == Mode::UpgradeOnly && steps[j].id() == "path-line")
            });
            if let Some(j) = needed {
                let id = steps[j].id();
                let why = match &checks[j] {
                    // The refusal's own sentence ends in a full stop; the text below adds one.
                    Check::Refuse(p) => format!("it is refused: {}", p.what.trim_end_matches('.')),
                    _ => "it is not done yet".to_string(),
                };
                lines[i].status = Status::Refused;
                lines[i].detail = format!("this step needs the step `{id}` first, and {why}.");
                lines[i].fix = Some(format!(
                    "Run `tadpole setup --only {id}` first, or `tadpole setup` to run every step."
                ));
                lines[i].data = None;
                checks[i] = Check::Refuse(Problem {
                    what: lines[i].detail.clone(),
                    fix: lines[i].fix.clone().unwrap_or_default(),
                });
            }
        }
        refused = lines
            .iter()
            .zip(&selected)
            .any(|(l, &sel)| sel && l.status == Status::Refused);
    }
    let todo = checks
        .iter()
        .zip(&selected)
        .filter(|(c, &sel)| sel && matches!(c, Check::Todo(_)))
        .count();
    // `--only`: a chosen step that was skipped (it needs its own flag or answer, or cannot run
    // here) is not "everything is already set up" (#609). Only chosen steps count.
    let skipped: Vec<&str> = if mode == Mode::Only {
        lines
            .iter()
            .zip(&selected)
            .filter(|(l, &sel)| sel && l.status == Status::Skipped)
            .map(|(l, _)| l.id)
            .collect()
    } else {
        Vec::new()
    };
    let version = ctx.version;
    let heading = if opts.dry_run {
        format!("Tadpole setup {version} (dry run: nothing will be changed)")
    } else {
        format!("Tadpole setup {version}")
    };

    if refused {
        return Ok(report(
            &heading,
            &lines,
            "refused",
            opts,
            false,
            "Nothing was changed.",
            exit::REFUSED,
        ));
    }
    if opts.dry_run {
        let outcome = if todo == 0 && !skipped.is_empty() {
            "skipped"
        } else if todo == 0 {
            "nothing_to_do"
        } else {
            "would_change"
        };
        let tail = if todo == 0 && !skipped.is_empty() {
            format!("{} Nothing was changed.", skipped_tail(&skipped))
        } else if todo == 0 {
            "Nothing to do: everything is already set up. Nothing was changed.".to_string()
        } else {
            "Nothing was changed.".to_string()
        };
        return Ok(report(
            &heading,
            &lines,
            outcome,
            opts,
            false,
            &tail,
            exit::OK,
        ));
    }
    if todo == 0 {
        let (outcome, tail) = if skipped.is_empty() {
            (
                "nothing_to_do",
                "Nothing to do: everything is already set up.".to_string(),
            )
        } else {
            ("skipped", skipped_tail(&skipped))
        };
        let out = report(&heading, &lines, outcome, opts, false, &tail, exit::OK);
        return Ok(finish(ctx, out, mode == Mode::Only));
    }

    // 2. Consent. `--yes` answers the question; without a terminal and without it, nothing runs.
    if !opts.yes {
        if !interactive {
            let plan = report(&heading, &lines, "would_change", opts, false, "", exit::OK).text;
            return Err(CliError::Usage(format!(
                "{}\nNothing was changed: there is no terminal to ask you, and `--yes` was not given.\n\
                 Run `tadpole setup` in a terminal, or add `--yes` to go ahead.",
                plan.trim_end()
            )));
        }
        let plan = report(&heading, &lines, "would_change", opts, false, "", exit::OK).text;
        eprintln!("{}", plan.trim_end());
        if !ask("Make these changes? [y/N] ")? {
            return Ok(report(
                &heading,
                &lines,
                "declined",
                opts,
                false,
                "Nothing was changed.",
                exit::OK,
            ));
        }
    }

    // 3. Apply in order, under the record lock, from the record the plan was made from (#581
    //    item 1, #605, audit G2): a `tadpole launchers setup` or `undo`, or another setup, may have
    //    written it while the question was open. Each applied step is read back, then recorded;
    //    a failure stops here.
    let mut held = match lock_and_recheck(ctx) {
        Ok(held) => Some(held),
        Err(why) => {
            for l in lines.iter_mut() {
                if l.status == Status::WouldDo {
                    l.status = Status::NotChecked;
                    l.detail = "not run: setup stopped before it changed anything".into();
                }
            }
            return Ok(report(
                &heading,
                &lines,
                "stopped",
                opts,
                false,
                &format!(
                    "Stopped: {why} Nothing was changed. Run `{again}` again to see the new plan."
                ),
                exit::FAILURE,
            ));
        }
    };
    let mut changed = false;
    // `--events` (#909): the steps that will run, then each one as it starts and ends.
    let planned: Vec<&'static str> = steps
        .iter()
        .zip(&checks)
        .zip(&selected)
        .filter(|((_, c), &sel)| sel && matches!(c, Check::Todo(_)))
        .map(|((s, _), _)| s.id())
        .collect();
    let of = planned.len();
    ctx.emit(json!({"event": "plan", "of": of, "ids": planned}));
    let mut seq = 0usize;
    for (n, (step, check)) in steps.iter().zip(&checks).enumerate() {
        if !selected[n] || !matches!(check, Check::Todo(_)) {
            continue;
        }
        seq += 1;
        let event = |state: &str| json!({"event": "step", "n": seq, "of": of, "id": step.id(), "state": state});
        ctx.emit(event("started"));
        if asks[n] {
            if let Consent::Own { question, .. } = step.consent(ctx) {
                // The lock is never held while a person thinks: let it go for the question, then
                // take it again and read the record again before anything else is written.
                drop(held.take());
                let answer = ask(&question)?;
                match lock_and_recheck(ctx) {
                    Ok(again) => held = Some(again),
                    Err(why) => {
                        for l in lines.iter_mut().skip(n) {
                            if l.status == Status::WouldDo {
                                l.status = Status::NotChecked;
                                l.detail = "not run: setup stopped here".into();
                            }
                        }
                        let tail = if changed {
                            format!("STOPPED at step {}: {why} The steps above that say done are kept. Run `{again}` again to see the new plan.", n + 1)
                        } else {
                            format!("Stopped: {why} Nothing was changed. Run `{again}` again to see the new plan.")
                        };
                        return Ok(report(
                            &heading,
                            &lines,
                            "stopped",
                            opts,
                            changed,
                            &tail,
                            exit::FAILURE,
                        ));
                    }
                }
                if !answer {
                    lines[n].status = Status::Skipped;
                    lines[n].detail = "left out, as you answered".into();
                    ctx.emit(event("skipped"));
                    continue;
                }
            }
        }
        let before = ctx.manifest.clone();
        // Both PATH writers persist ownership before publishing the shell file.
        let journaled = step.id() == "path-line";
        let apply = step.apply_reviewed(ctx, lines[n].data.as_ref(), &mut changed);
        let outcome = apply
            .and_then(|done| step.verify(ctx).map(|()| done))
            .and_then(|done| {
                if !journaled && ctx.manifest_on_disk && step.id() != "manifest" {
                    let path = ctx.manifest_path().expect("manifest is on disk");
                    ctx.manifest.save(&path).map_err(|e| Problem {
                        what: format!("Cannot update {}: {e}.", ctx.tilde(&path)),
                        fix: "Check that your home folder has room, then run setup again.".into(),
                    })?;
                }
                Ok(done)
            });
        match outcome {
            Ok(done) => {
                ctx.emit(event("done"));
                changed = true;
                lines[n].status = Status::Done;
                lines[n].detail = done;
                // What was looked at before the change is no longer true: read it again now
                // that the step has been applied and read back.
                lines[n].data = step.data(ctx);
            }
            Err(p) => {
                ctx.emit(event("failed"));
                // The failed step is not recorded: put the record back as it was.
                // A durable PATH intent is the recovery authority even on failure.
                if !journaled {
                    ctx.manifest = before;
                }
                if !journaled && ctx.manifest_on_disk {
                    if let Some(path) = ctx.manifest_path() {
                        let _ = ctx.manifest.save(&path);
                    }
                }
                lines[n].status = Status::Failed;
                lines[n].detail = p.what;
                lines[n].fix = Some(p.fix);
                for l in lines.iter_mut().skip(n + 1) {
                    if l.status == Status::WouldDo {
                        l.status = Status::NotChecked;
                        l.detail = "not run: an earlier step failed".into();
                    }
                }
                let tail = format!(
                    "STOPPED at step {}. Fix the problem above and run `{again}` again: finished steps are kept and skipped.",
                    n + 1
                );
                return Ok(report(
                    &heading,
                    &lines,
                    "stopped",
                    opts,
                    changed,
                    &tail,
                    exit::FAILURE,
                ));
            }
        }
    }
    let out = report(
        &heading,
        &lines,
        "done",
        opts,
        changed,
        "Setup finished.",
        exit::OK,
    );
    Ok(finish(ctx, out, mode == Mode::Only))
}

/// Take the shared record lock (`manifest::lock`, the one `tadpole launchers` and `tadpole
/// uninstall` take) and check that `install.json` is still the record this run is working from:
/// the same record when it was on disk, still absent when it was not. `Err` is the reason in
/// plain words; nothing was written. Creates `~/.tadpole` first (setup would anyway), since the
/// lock is taken on that folder.
pub(crate) fn lock_and_recheck(ctx: &Ctx<'_>) -> Result<std::fs::File, String> {
    let (Some(home), Some(path)) = (ctx.home.as_deref(), ctx.manifest_path()) else {
        return Err("HOME is not set.".into());
    };
    crate::install_permissions::validate(home, &path)?;
    let dir = home.join(".tadpole");
    if !dir.exists() {
        crate::install_permissions::directory(home, &dir)?;
    }
    let held = manifest::lock(home)?;
    let same = match Manifest::load(&path) {
        Ok(Some(now)) => ctx.manifest_on_disk && now == ctx.manifest,
        Ok(None) => !ctx.manifest_on_disk,
        Err(_) => false,
    };
    if same {
        Ok(held)
    } else {
        Err("~/.tadpole/install.json changed after this plan was made (another Tadpole command, such as `tadpole launchers setup`, wrote it).".into())
    }
}

/// A run that went through ends with the doctor and what to do now. A run of chosen steps
/// (`--only`) is one piece of a longer job, so it does not: the caller asks for those itself.
fn finish(ctx: &Ctx<'_>, out: Output, only_mode: bool) -> Output {
    if only_mode {
        out
    } else {
        with_epilogue(ctx, out)
    }
}

/// After a run that went through: what `tadpole doctor` says (shown whatever it says, never
/// hidden), and what to do now. Exit codes stay those of setup's own steps.
fn with_epilogue(ctx: &Ctx<'_>, mut out: Output) -> Output {
    let (doctor, code) = ctx.enroller.doctor();
    let now = enrol::what_now(!ctx.manifest.shell_records().lines.is_empty());
    out.text.push_str("\n\nDoctor:\n");
    out.text.push_str(doctor.trim_end());
    if code != 0 {
        out.text
            .push_str("\n(Doctor found something to look at; the lines above say what.)");
    }
    out.text.push_str("\n\nWhat now:\n");
    for (n, line) in now.iter().enumerate() {
        out.text.push_str(&format!("  {}. {line}\n", n + 1));
    }
    out.json["doctor"] = json!({"exit_code": code, "text": doctor});
    out.json["what_now"] = json!(now);
    out
}

/// The closing line when every chosen step was left out and none has work to do.
fn skipped_tail(ids: &[&str]) -> String {
    let named: Vec<String> = ids.iter().map(|id| format!("`{id}`")).collect();
    let (what, verb) = if ids.len() == 1 {
        ("Step", "was")
    } else {
        ("Steps", "were")
    };
    format!(
        "{what} {} {verb} skipped, so it is not done. The line above says what it needs.",
        named.join(", ")
    )
}

fn report(
    heading: &str,
    lines: &[Line],
    outcome: &str,
    opts: Options,
    changed: bool,
    tail: &str,
    code: u8,
) -> Output {
    let mut text = String::new();
    text.push_str(heading);
    text.push('\n');
    for l in lines.iter().filter(|l| l.shown) {
        text.push_str(&format!(
            "  {} {:<13} {:<13} {}\n",
            l.n,
            l.id,
            l.status.word(),
            l.detail
        ));
        if let Some(fix) = &l.fix {
            text.push_str(&format!("{:>35}How to fix: {fix}\n", ""));
        }
    }
    if !tail.is_empty() {
        text.push_str(tail);
    }
    let steps: Vec<Value> = lines
        .iter()
        .filter(|l| l.shown)
        .map(|l| {
            let mut v = json!({"n": l.n, "id": l.id, "status": l.status.key(), "detail": l.detail});
            if let Some(fix) = &l.fix {
                v["fix"] = json!(fix);
            }
            if let Some(data) = &l.data {
                v["data"] = data.clone();
            }
            v
        })
        .collect();
    Output {
        json: json!({
            "dry_run": opts.dry_run,
            "outcome": outcome,
            "changed": changed,
            "steps": steps,
        }),
        text,
        code,
    }
}
