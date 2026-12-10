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
mod steps_files;
mod steps_service;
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
    /// Do it. Returns a short sentence on what was done.
    fn apply(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem>;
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
        ctx.manifest.save(&path).map_err(|e| Problem {
            what: format!("Cannot write {}: {e}.", ctx.tilde(&path)),
            fix: "Check that your home folder has room and is writable, then run setup again."
                .into(),
        })?;
        ctx.manifest_on_disk = true;
        Ok(format!("wrote {}", ctx.tilde(&path)))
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
    id: &'static str,
    status: Status,
    detail: String,
    fix: Option<String>,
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
    run_steps(&steps(), ctx, opts, interactive, ask)
}

fn run_steps(
    steps: &[Box<dyn Step>],
    ctx: &mut Ctx<'_>,
    opts: Options,
    interactive: bool,
    ask: &mut dyn FnMut(&str) -> Result<bool, CliError>,
) -> Result<Output, CliError> {
    // 0. Start from the record already on disk, so later steps see what earlier runs did and
    //    add to it. A missing or unreadable file is left to the `manifest` step, which reports it.
    if let Some(path) = ctx.manifest_path() {
        if let Ok(Some(existing)) = Manifest::load(&path) {
            ctx.manifest = existing;
            ctx.manifest_on_disk = true;
        }
    }
    // 1. Look at every step first. Nothing is written until all of them have been looked at.
    let mut lines: Vec<Line> = Vec::new();
    let mut checks: Vec<Check> = Vec::new();
    let mut asks: Vec<bool> = Vec::new();
    let mut refused = false;
    for step in steps {
        if refused {
            lines.push(Line {
                id: step.id(),
                status: Status::NotChecked,
                detail: "not looked at: an earlier step was refused".into(),
                fix: None,
            });
            checks.push(Check::Ok(String::new()));
            asks.push(false);
            continue;
        }
        let mut check = step.check(ctx);
        let mut ask_first = false;
        if matches!(check, Check::Todo(_)) {
            if let Consent::Own {
                granted: false,
                skipped_note,
                ..
            } = step.consent(ctx)
            {
                if opts.yes || !interactive {
                    check = Check::Skip(skipped_note);
                } else {
                    ask_first = true;
                }
            }
        }
        asks.push(ask_first);
        lines.push(match &check {
            Check::Ok(d) => Line {
                id: step.id(),
                status: Status::Ok,
                detail: d.clone(),
                fix: None,
            },
            Check::Done(d) => Line {
                id: step.id(),
                status: Status::AlreadyDone,
                detail: d.clone(),
                fix: None,
            },
            Check::Todo(d) => Line {
                id: step.id(),
                status: Status::WouldDo,
                detail: if ask_first {
                    format!("{d} (asks first)")
                } else {
                    d.clone()
                },
                fix: None,
            },
            Check::Skip(d) => Line {
                id: step.id(),
                status: Status::Skipped,
                detail: d.clone(),
                fix: None,
            },
            Check::Refuse(p) => {
                refused = true;
                Line {
                    id: step.id(),
                    status: Status::Refused,
                    detail: p.what.clone(),
                    fix: Some(p.fix.clone()),
                }
            }
        });
        checks.push(check);
    }
    let todo = checks
        .iter()
        .filter(|c| matches!(c, Check::Todo(_)))
        .count();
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
        let outcome = if todo == 0 {
            "nothing_to_do"
        } else {
            "would_change"
        };
        let tail = if todo == 0 {
            "Nothing to do: everything is already set up. Nothing was changed."
        } else {
            "Nothing was changed."
        };
        return Ok(report(
            &heading,
            &lines,
            outcome,
            opts,
            false,
            tail,
            exit::OK,
        ));
    }
    if todo == 0 {
        let out = report(
            &heading,
            &lines,
            "nothing_to_do",
            opts,
            false,
            "Nothing to do: everything is already set up.",
            exit::OK,
        );
        return Ok(with_epilogue(ctx, out));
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

    // 3. Apply in order. Each applied step is read back, then recorded; a failure stops here.
    let mut changed = false;
    for (n, (step, check)) in steps.iter().zip(&checks).enumerate() {
        if !matches!(check, Check::Todo(_)) {
            continue;
        }
        if asks[n] {
            if let Consent::Own { question, .. } = step.consent(ctx) {
                if !ask(&question)? {
                    lines[n].status = Status::Skipped;
                    lines[n].detail = "left out, as you answered".into();
                    continue;
                }
            }
        }
        let before = ctx.manifest.clone();
        let outcome = step
            .apply(ctx)
            .and_then(|done| step.verify(ctx).map(|()| done))
            .and_then(|done| {
                if ctx.manifest_on_disk && step.id() != "manifest" {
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
                changed = true;
                lines[n].status = Status::Done;
                lines[n].detail = done;
            }
            Err(p) => {
                // The failed step is not recorded: put the record back as it was.
                ctx.manifest = before;
                if ctx.manifest_on_disk {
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
                    "STOPPED at step {}. Fix the problem above and run `tadpole setup` again: finished steps are kept and skipped.",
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
    Ok(with_epilogue(ctx, out))
}

/// After a run that went through: what `tadpole doctor` says (shown whatever it says, never
/// hidden), and what to do now. Exit codes stay those of setup's own steps.
fn with_epilogue(ctx: &Ctx<'_>, mut out: Output) -> Output {
    let (doctor, code) = ctx.enroller.doctor();
    let now = enrol::what_now(ctx.manifest.path_line.is_some());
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
    for (n, l) in lines.iter().enumerate() {
        text.push_str(&format!(
            "  {} {:<13} {:<13} {}\n",
            n + 1,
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
        .enumerate()
        .map(|(n, l)| {
            let mut v =
                json!({"n": n + 1, "id": l.id, "status": l.status.key(), "detail": l.detail});
            if let Some(fix) = &l.fix {
                v["fix"] = json!(fix);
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
