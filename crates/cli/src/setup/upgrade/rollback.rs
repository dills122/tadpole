//! `tadpole setup --rollback`: put the kept version back and start it.
//!
//! The order:
//!
//! 1. Refuse what cannot work, then ask. A dry run ends here. Nothing has been changed so far.
//! 2. Lock the install record and read it again. The kept version is not looked at again (#1085).
//! 3. Ask the app to quit (not with `--keep-app`), stop the service, and wait until it has
//!    stopped.
//! 4. Write `rolling_back` to `before.json`. From here on a stop can be seen, and the same command
//!    finishes the rollback.
//! 5. Put the programs back.
//! 6. Start the old service. Its state is left alone, unless `--restore-state` was given (then the
//!    saved state goes back before the start) or the old service says that the state is newer than
//!    it can read (then it goes back after that failed start, and the service is started again).
//!    If the service does not run in the end, the rollback stops here, with `rolling_back` still
//!    set. With `--no-service` it is not started, though 3 did stop it.
//! 7. Write `install.json`, then `rolled_back`, then the hold. A hold that cannot be written is
//!    said, and does not undo the rollback.

use std::path::{Path, PathBuf};

use serde_json::json;

use super::gate::write_hold;
use super::kept::{find_previous, several_kept, write_record, KEPT};
use super::reinstall::reinstall;
use super::restore_state::restore_state;
use super::version::early_alpha;
use crate::commands::Output;
use crate::error::{exit, CliError};
use crate::setup::steps_files::record;
use crate::setup::Ctx;

/// What the old service prints when the registry was migrated by a newer build (the daemon's
/// `RegistryError::SchemaTooNew`, the last line of the start error). The one sign, short of the
/// person asking with `--restore-state`, that the old version needs the saved state (#513). A
/// slow start or any other error is doubt, not proof, and leaves the state as it is.
const SCHEMA_TOO_NEW: &str = "is newer than this build supports";

/// `tadpole setup --rollback`: put the kept version back and start it. The service's state copy
/// is put back only when the old service says the state is too new for it, or when the person
/// asks (`--restore-state`), and always after keeping a copy of the state as it is (#513).
pub fn rollback(
    ctx: &mut Ctx<'_>,
    yes: bool,
    dry_run: bool,
    interactive: bool,
    ask: &mut dyn FnMut(&str) -> Result<bool, CliError>,
) -> Result<Output, CliError> {
    let refused = |text: String| Output {
        json: json!({"outcome": "refused", "reason": text}),
        text,
        code: exit::REFUSED,
    };
    // Start from the record on disk: it holds the app path and the files placed.
    if let Some(path) = ctx.manifest_path() {
        match super::manifest::Manifest::load(&path) {
            Ok(Some(existing)) => {
                ctx.manifest = existing;
                ctx.manifest_on_disk = true;
            }
            Ok(None) => {}
            Err(why) => {
                return Ok(refused(format!(
                    "Cannot read the install record: {why}. Check ~/.tadpole/install.json with the version that wrote it. Nothing was changed."
                )))
            }
        }
    }
    if let Some(p) = several_kept(ctx) {
        return Ok(refused(format!("{} {}", p.what, p.fix)));
    }
    let Some(prev) = find_previous(ctx) else {
        return Ok(refused(
            "There is no previous version to go back to (~/.tadpole/previous is empty). Nothing was changed.".into(),
        ));
    };
    if let Some(release) = early_alpha(&prev.version) {
        return Ok(refused(format!(
            "{} Nothing was changed.",
            reinstall(ctx, &prev, release)
        )));
    }
    let home = ctx
        .install_dir()
        .ok_or_else(|| CliError::Usage("HOME is not set.".into()))?;
    if !ctx
        .manifest
        .need()
        .accepts_program(&prev.dir.join("bin/tadpole"))
    {
        return Ok(refused(
            "Cannot roll back: the previous version cannot keep the recorded PATH lines. Stay on this version. Nothing was changed.".into(),
        ));
    }
    let plan = format!(
        "Roll back to version {}: stop the service, put its programs and shim back from ~/.tadpole/previous/{}, and start it. The service's state is left as it is, unless {}; then a copy of it is kept in ~/.tadpole/previous/{}/ first, and the state saved before the upgrade is put back.",
        prev.version,
        prev.version,
        if ctx.flags.restore_state {
            "you asked for the saved state (--restore-state)"
        } else {
            "the old version says it is too new for it"
        },
        prev.version
    );
    if dry_run {
        return Ok(Output::ok(
            json!({"outcome": "would_change", "dry_run": true, "version": prev.version}),
            format!("{plan}\nNothing was changed."),
        ));
    }
    if !yes {
        if !interactive {
            return Err(CliError::Usage(format!("{plan}\nNothing was changed: there is no terminal to ask you, and `--yes` was not given.\nRun it in a terminal, or add `--yes`.")));
        }
        eprintln!("{plan}");
        if !ask("Roll back? [y/N] ")? {
            return Ok(Output::ok(
                json!({"outcome": "declined"}),
                "Nothing was changed.".into(),
            ));
        }
    }
    // Under the record lock from here to the record's last write, and only from the record the
    // plan was made from (#581 item 1, audit G2 (c)): a `tadpole launchers setup` that ran while
    // the question was open would otherwise lose its entry to the save at the end.
    let _held = match super::lock_and_recheck(ctx) {
        Ok(held) => held,
        Err(why) => {
            return Ok(Output {
                json: json!({"outcome": "stopped", "reason": why}),
                text: format!("Stopped: {why} Nothing was changed. Run `tadpole setup --rollback` again to see the new plan."),
                code: exit::FAILURE,
            })
        }
    };
    let fail = |what: String, state_restored: bool| {
        Output {
        json: json!({"outcome": "failed", "reason": what, "state_restored": state_restored}),
        text: format!("{what}\nThe old programs are put back as far as it got. Run `tadpole doctor` to see what is left."),
        code: exit::FAILURE,
    }
    };
    // #546: the app says no while a setup or a removal runs in it, or while a downloaded update waits for an answer (a
    // quit then would install it). Going on anyway would stop the service under that work, so stop here, unchanged.
    // #909: with --keep-app the app ran this itself ("Go back") and guards its own work.
    if let Some(app) = ctx
        .manifest
        .app_path
        .clone()
        .filter(|_| !ctx.flags.keep_app)
    {
        if let Err(e) = ctx.services.quit_app(Path::new(&app)) {
            return Ok(refused(format!(
                "The app did not quit ({e}). It may be setting up or removing something, or it may have just cancelled a downloaded update so that quitting would not install it. Nothing was changed.\nLet that finish, quit Tadpole, then run `tadpole setup --rollback` again."
            )));
        }
    }
    if ctx.services.answers() {
        if let Err(e) = ctx.services.stop_service() {
            return Ok(refused(format!("Could not stop the service: {e}\nNothing has been replaced. Run `tadpole service status`, then try rollback again.")));
        }
    }
    if let Err(why) = ctx.services.wait_stopped() {
        return Ok(refused(format!("{why} Nothing has been replaced. Run `tadpole service status`, stop the reported process, then try rollback again.")));
    }
    // #514: say on disk, before the first file is put back, that a rollback is under way. Until
    // it is done, `tadpole setup` leaves ~/.tadpole/previous alone and says to finish it.
    let mut under_way = prev.record.clone();
    under_way["rolling_back"] = json!(true);
    if let Err(p) = write_record(&prev, &under_way) {
        return Ok(fail(p.what, false));
    }
    for rel in KEPT {
        let kept = prev.dir.join(rel);
        if kept.is_file() {
            let mode = if rel.ends_with(".conf") { 0o644 } else { 0o755 };
            let need = if rel == "bin/tadpole" {
                ctx.manifest.need()
            } else {
                super::manifest::Need::Nothing
            };
            if let Err(e) = super::steps_files::copy_program(&kept, &home.join(rel), mode, need) {
                return Ok(fail(e, false));
            }
            if let Err(p) = record(ctx, &home.join(rel)) {
                return Ok(fail(p.what, false));
            }
        }
    }
    let daemon = home.join("bin/tadpoled");
    // Where the state as it was is kept, once the saved state is back.
    let mut kept_state: Option<PathBuf> = None;
    if ctx.flags.restore_state {
        // The person chose the saved state: it goes back before the old service starts on it.
        match restore_state(ctx, &prev) {
            Ok(keep) => kept_state = Some(keep),
            Err(why) => return Ok(fail(why, false)),
        }
    }
    if !ctx.flags.no_service {
        let started = ctx.services.start_plain(&daemon);
        if started.is_err() || !ctx.services.answers() {
            let head = match &started {
                Err(e) => format!("The old programs are back but the service did not start: {e}"),
                Ok(()) => "The old programs are back but the service does not answer.".into(),
            };
            // The daemon prints its error as the last line of its log, and the start error ends
            // with the log's tail; an older line may be from an earlier start, so only the last
            // one counts.
            let too_new = matches!(&started, Err(e) if e.lines().last().is_some_and(|l| l.contains(SCHEMA_TOO_NEW)));
            if let Some(keep) = &kept_state {
                return Ok(fail(
                    format!(
                        "{head}\nThe saved state was put back; the state as it was is kept in {}.",
                        ctx.tilde(keep)
                    ),
                    true,
                ));
            }
            if !too_new {
                return Ok(fail(
                    format!(
                        "{head}\nThe service's state was left as it is: nothing says the old version cannot read it. If it cannot, run `tadpole setup --rollback --restore-state --yes`: it keeps a copy of the current state in ~/.tadpole/previous/{}/ first, then puts back the state saved before the upgrade.",
                        prev.version
                    ),
                    false,
                ));
            }
            // The old service says the state is too new for it: put back the copy taken before.
            match restore_state(ctx, &prev) {
                Ok(keep) => kept_state = Some(keep),
                Err(why) => {
                    return Ok(fail(
                        format!("The old version cannot read the newer state, and the saved state was not put back: {why}"),
                        false,
                    ))
                }
            }
            let kept = kept_state
                .as_deref()
                .map(|k| ctx.tilde(k))
                .unwrap_or_default();
            if let Err(e) = ctx.services.start_plain(&daemon) {
                return Ok(fail(
                    format!("The old programs and the saved state are back (the state as it was is kept in {kept}) but the service did not start: {e}"),
                    true,
                ));
            }
            if !ctx.services.answers() {
                return Ok(fail(
                    format!("The old programs and the saved state are back (the state as it was is kept in {kept}) but the service does not answer."),
                    true,
                ));
            }
        }
    }
    let restored_state = kept_state.is_some();
    // The version being left is the one the upgrade went to: `install.json` names it only after a
    // finished upgrade (it moves forward in upgrade-verify), so after an interrupted one or a
    // failed check it still names the old version. The kept record says where it was going.
    let rolled_back_from = prev.record["to_version"]
        .as_str()
        .map(String::from)
        .unwrap_or_else(|| ctx.manifest.version.clone());
    ctx.manifest.version = prev.version.clone();
    if let Some(path) = ctx.manifest_path() {
        if let Err(e) = ctx.manifest.save(&path) {
            return Ok(fail(
                format!("Cannot update ~/.tadpole/install.json: {e}"),
                restored_state,
            ));
        }
    }
    let mut record = prev.record.clone();
    record["rolled_back"] = json!(true);
    if let Some(fields) = record.as_object_mut() {
        fields.remove("rolling_back");
    }
    if let Err(p) = write_record(&prev, &record) {
        return Ok(fail(
            format!(
                "Version {} is back, but the rollback could not be marked as done: {} Run `tadpole setup --rollback` again.",
                prev.version, p.what
            ),
            restored_state,
        ));
    }
    // #909: hold the update to the version just left, so the app's automatic finish does not
    // undo this choice at its next launch. A failure to write it does not undo the rollback.
    let hold = write_hold(ctx, &rolled_back_from, &prev.version);
    let failing = ctx.upgrader.doctor_failures();
    let state_line = match &kept_state {
        Some(keep) => format!(
            " {} The state as it was is kept in {}.",
            if ctx.flags.restore_state {
                "The saved state was put back, as you asked (--restore-state)."
            } else {
                "The old programs would not start on the newer state, so the saved state was put back."
            },
            ctx.tilde(keep)
        ),
        None => String::new(),
    };
    let mut text = format!(
        "Rolled back to version {}.{state_line}\n{}",
        prev.version,
        if ctx.flags.no_service {
            "The service was not started (--no-service)."
        } else {
            "The service is running again."
        }
    );
    if !failing.is_empty() {
        text.push_str(&format!(
            "\n`tadpole doctor` still has failing lines: {}",
            failing.join("; ")
        ));
    }
    match &hold {
        Ok(()) => text.push_str(&format!(
            "\nTadpole will not update its programs to version {rolled_back_from} again by itself: choose Update now in the app, or run `tadpole setup`, when you want it."
        )),
        Err(why) => text.push_str(&format!(
            "\nNote: the app may update to version {rolled_back_from} again at its next launch ({why})."
        )),
    }
    let json = json!({"outcome": "rolled_back", "version": prev.version, "state_restored": restored_state,
               "state_kept": kept_state.map(|k| k.display().to_string()), "doctor_failures": failing,
               "held": hold.is_ok()});
    Ok(Output::ok(json, text))
}
