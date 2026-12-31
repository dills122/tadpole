//! The `upgrade-prep` step: stop what runs and keep the old version, before any program is
//! replaced.
//!
//! The order in `apply`:
//!
//! 1. Refuse when the kept version must not be replaced (`kept`).
//! 2. Take the snapshot, while the old service can still answer.
//! 3. Ask the app to quit (not with `--keep-app`), stop the service, and wait until it has
//!    stopped.
//! 4. Only then keep the old version: `keep_previous` deletes the whole `previous` folder, with
//!    the older kept version and any `state-at-rollback` copy in it (#1088), copies the programs
//!    and the service's state, and writes `before.json` last, because a folder without one does
//!    not count as a kept version. After an interrupted update the copy that is there stays, and
//!    only its record changes.
//!
//! `apply` looks at the kept version again. It does not ask `freeze_problems` again (#1088).
//!
//! With `--no-service` the service is stopped all the same, and stays stopped.
//!
//! When `keep_previous` fails no program has been replaced yet, so the old service is started
//! again if it ran before (not with `--no-service`). After an interrupted update it is not
//! started, because its programs may be mixed.
//!
//! Known gap: when the service's state folder cannot be read, or part of it cannot,
//! `keep_previous` does not notice, and `before.json` still marks the copy as complete (#1084).

use std::fs;
use std::path::Path;

use serde_json::{json, Value};

use super::kept::{
    find_previous, interrupted_upgrade, kept_copy_at_risk, previous_dir, several_kept, state_dir,
    write_record, Previous, KEPT,
};
use super::programs::is_upgrade;
use super::snapshot::Snapshot;
use crate::setup::steps_files::copy_checked;
use crate::setup::{problem, Check, Ctx, Problem, Step};

/// Added to the plan and the result of `upgrade-prep` when `--keep-app` leaves the app open.
const APP_STAYS_OPEN: &str = ". The app stays open (--keep-app); restart it when this is done";

/// Keep the one previous version in `root`: the old programs, the shim and its config, and a
/// copy of the service's state, then the record. The service is already stopped.
fn keep_previous(ctx: &Ctx<'_>, root: &Path, before: Option<&Snapshot>) -> Result<String, Problem> {
    // One previous version: the older copy goes first.
    let home = ctx.install_dir().expect("checked");
    let version = ctx.manifest.version.clone();
    let _ = fs::remove_dir_all(root);
    let dir = root.join(&version);
    fs::create_dir_all(dir.join("state")).map_err(|e| {
        problem(
            format!("Cannot create {}: {e}.", dir.display()),
            "Check that your home folder has room.",
        )
    })?;
    for rel in KEPT {
        let src = home.join(rel);
        if src.is_file() {
            copy_checked(&src, &dir.join(rel), 0o755).map_err(|e| {
                problem(
                    e,
                    "Check that your home folder has room, then run setup again.",
                )
            })?;
        }
    }
    if let Some(state) = state_dir(ctx) {
        if let Ok(rd) = fs::read_dir(&state) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                // Files only, and never the socket or the pid of the service just stopped.
                if e.path().is_file() && !name.ends_with(".sock") && !name.ends_with(".pid") {
                    copy_checked(&e.path(), &dir.join("state").join(&name), 0o600)
                        .map_err(|e| problem(e, "Check that your home folder has room."))?;
                }
            }
        }
    }
    let prev = Previous {
        dir: dir.clone(),
        version: version.clone(),
        record: Value::Null,
    };
    write_record(
        &prev,
        &json!({
            "from_version": version,
            "to_version": ctx.version,
            "verified": false,
            "prepared_without_service": ctx.flags.no_service,
            "before": before.map(Snapshot::to_json),
        }),
    )?;
    Ok(format!(
        "stopped the service and kept version {version} in {}{}",
        ctx.tilde(&dir),
        if ctx.flags.keep_app {
            APP_STAYS_OPEN
        } else {
            ""
        }
    ))
}

/// After `upgrade-prep` stopped the service and failed before any program was replaced: start
/// the old service again from the untouched programs, and say so in `p`. `true` when it answers.
fn restart_old(ctx: &Ctx<'_>, p: &mut Problem) -> bool {
    let Some(daemon) = ctx.install_dir().map(|d| d.join("bin/tadpoled")) else {
        return false;
    };
    let what = p.what.trim_end().trim_end_matches('.').to_string();
    match ctx.services.start_plain(&daemon) {
        Ok(()) if ctx.services.answers() => {
            p.what = format!("{what}. Nothing was replaced; the old service was started again.");
            true
        }
        Ok(()) => {
            p.what = format!("{what}. Nothing was replaced; the old service was started again but does not answer.");
            false
        }
        Err(e) => {
            p.what = format!(
                "{what}. Nothing was replaced; the old service could not be started again: {e}"
            );
            false
        }
    }
}

pub struct UpgradePrep;

impl Step for UpgradePrep {
    fn id(&self) -> &'static str {
        "upgrade-prep"
    }
    fn check(&self, ctx: &Ctx<'_>) -> Check {
        if is_upgrade(ctx).is_none() {
            return Check::Ok("not an upgrade: nothing to keep".into());
        }
        let freeze = ctx.upgrader.freeze_problems();
        if !freeze.is_empty() {
            return Check::Refuse(problem(
                format!("Not a good moment to upgrade: {}", freeze.join("; ")),
                "Let it finish (or settle it with the version that is installed now), then run `tadpole setup` again. Nothing was changed.",
            ));
        }
        // #435: with --keep-app nothing asks the app to quit, so the plan says so instead.
        let (stop, app) = if ctx.flags.keep_app {
            ("stop the service", APP_STAYS_OPEN)
        } else {
            ("stop the app and the service", "")
        };
        if let Some(p) = several_kept(ctx) {
            return Check::Refuse(p);
        }
        if let Some(prev) = interrupted_upgrade(ctx) {
            return Check::Todo(format!(
                "finish an interrupted upgrade from {} to {}: {stop}, leave the copy of version {} that the first try kept in ~/.tadpole/previous as it is, then replace the programs{app}",
                prev.version, ctx.version, prev.version
            ));
        }
        if let Some(p) = kept_copy_at_risk(ctx) {
            return Check::Refuse(p);
        }
        Check::Todo(format!(
            "upgrade from {} to {}: {stop}, keep the old programs and a copy of the service's state in ~/.tadpole/previous (one version only), then replace the programs{app}",
            ctx.manifest.version, ctx.version
        ))
    }
    fn apply(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        let root = previous_dir(ctx)
            .ok_or_else(|| problem("HOME is not set.", "Run setup from a normal terminal."))?;
        if let Some(p) = several_kept(ctx) {
            return Err(p);
        }
        // #514: never replace a kept copy that may be the only complete one (the check refused
        // already; this holds even if the step is run without it).
        if interrupted_upgrade(ctx).is_none() {
            if let Some(p) = kept_copy_at_risk(ctx) {
                return Err(p);
            }
        }
        let before = ctx.upgrader.snapshot();
        // Stop first: the files are replaced and the agent reloaded only with the old service gone.
        // With --keep-app the app is left running (#435): setup may have been started from it.
        let app_to_quit = ctx
            .manifest
            .app_path
            .clone()
            .filter(|_| !ctx.flags.keep_app);
        if let Some(app) = app_to_quit {
            if let Err(e) = ctx.services.quit_app(Path::new(&app)) {
                ctx.prep_failure = Some(super::PrepFailure::AppDidNotQuit);
                return Err(problem(
                    format!("Could not quit the app: {e}"),
                    "Quit Tadpole yourself, then run setup again.",
                ));
            }
        }
        let was_running = ctx.services.answers();
        if was_running {
            if let Err(e) = ctx.services.stop_service() {
                ctx.prep_failure = Some(super::PrepFailure::NotStopped);
                return Err(problem(
                    format!("Could not stop the service: {e}"),
                    "Run `tadpole service stop`, then setup again.",
                ));
            }
        }
        ctx.emit(json!({"event": "waiting", "id": "upgrade-prep", "for": "service_stop"}));
        if let Err(why) = ctx.services.wait_stopped() {
            ctx.prep_failure = Some(super::PrepFailure::NotStopped);
            return Err(problem(
                why,
                "Run `tadpole service status`, stop the reported process, then run setup again. Nothing has been replaced.",
            ));
        }
        // #494: an upgrade that was interrupted already kept the complete old set. The installed
        // programs may be a mix of old and new now, so they are NOT copied over it: it stays,
        // and `--rollback` still goes back to it. Its programs may be mixed, so a failure here
        // does not start them again.
        if let Some(prev) = interrupted_upgrade(ctx) {
            let mut record = prev.record.clone();
            // A stopped rollback to an early alpha ends here: from now on it is an update again.
            record["verified"] = json!(false);
            if let Some(fields) = record.as_object_mut() {
                fields.remove("rolling_back");
                fields.remove("rolled_back");
            }
            record["to_version"] = json!(ctx.version);
            record["prepared_without_service"] = json!(ctx.flags.no_service);
            // What is there NOW is what the check compares with: the old service may have run
            // again since the first try (a reboot, launchd), and work done in that time is not
            // a difference. A missing snapshot makes the check skip the comparison, as before.
            record["before"] = before
                .as_ref()
                .map(Snapshot::to_json)
                .unwrap_or(Value::Null);
            if let Err(p) = write_record(&prev, &record) {
                ctx.prep_failure = Some(super::PrepFailure::AfterStop { restarted: false });
                return Err(p);
            }
            return Ok(format!(
                "stopped the service and kept the copy of version {} that the interrupted upgrade made in {}, as it was{}",
                prev.version,
                ctx.tilde(&prev.dir),
                if ctx.flags.keep_app { APP_STAYS_OPEN } else { "" }
            ));
        }
        match keep_previous(ctx, &root, before.as_ref()) {
            Ok(done) => Ok(done),
            Err(mut p) => {
                // #909: nothing was replaced yet, so the old programs are whole. Start the old
                // service again rather than leave Git without it until the next run.
                let restarted = was_running && !ctx.flags.no_service && restart_old(ctx, &mut p);
                ctx.prep_failure = Some(super::PrepFailure::AfterStop { restarted });
                Err(p)
            }
        }
    }
    fn verify(&self, ctx: &Ctx<'_>) -> Result<(), Problem> {
        match find_previous(ctx) {
            Some(p) if p.dir.join("bin").is_dir() || p.dir.join("shimbin").is_dir() => Ok(()),
            _ => Err(problem(
                "The copy of the old version is not in ~/.tadpole/previous.",
                "Run setup again.",
            )),
        }
    }
}
