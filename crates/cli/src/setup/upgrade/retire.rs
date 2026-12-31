//! `tadpole setup --retire-rollback`: move the kept version to `~/.tadpole/retired/`. It is moved,
//! never deleted here; `tadpole uninstall` deletes that folder.
//!
//! The lock covers the install record only, so once it is held the kept version is looked at again
//! too.

use std::fs;

use serde_json::json;

use super::kept::{find_previous, interrupted_upgrade, several_kept, Previous};
use super::version::early_alpha;
use crate::commands::Output;
use crate::error::{exit, CliError};
use crate::setup::Ctx;

/// `tadpole setup --retire-rollback` (#871, option C): stop keeping the previous version for
/// `--rollback`, by moving its folder to `~/.tadpole/retired/`, never deleting it. Needed
/// before a shell-record write when a rollback to the kept helper would lose the record.
/// Moving the folder back restores the rollback.
pub fn retire(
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
            "No previous version is kept for rollback (~/.tadpole/previous is empty). Nothing was changed.".into(),
        ));
    };
    // Unfinished means what `interrupted_upgrade` and the verify step mean: an upgrade not
    // checked yet (`verified: false`) or a rollback under way. An upgrade made without the
    // service is settled as `verified: "skipped"` and nothing will revisit it, so it counts as
    // done (#871 review). A rollback to an early alpha cannot be finished; only what
    // `interrupted_upgrade` would still repair is waited for.
    let early = early_alpha(&prev.version).is_some();
    let unfinished = |p: &Previous| {
        if early {
            return interrupted_upgrade(ctx).is_some();
        }
        p.record["verified"] == json!(false) || p.record["rolling_back"] == json!(true)
    };
    if unfinished(&prev) {
        return Ok(refused(format!(
            "The last upgrade or rollback has not finished. Run `tadpole setup`{} to finish it first. Nothing was changed.",
            if early { "" } else { " (or `tadpole setup --rollback` again)" }
        )));
    }
    let Some(home) = ctx.install_dir() else {
        return Err(CliError::Usage("HOME is not set.".into()));
    };
    let stamp = super::manifest::rfc3339_utc(std::time::SystemTime::now()).replace([':', '-'], "");
    let dest = home
        .join("retired")
        .join(format!("{}-{stamp}", prev.version));
    let (from, to, v) = (ctx.tilde(&prev.dir), ctx.tilde(&dest), &prev.version);
    let plan = if early {
        format!("Stop keeping version {v}, which setup does not go back to: move {from} to {to}. Nothing else changes.")
    } else {
        format!("Stop keeping version {v} for `tadpole setup --rollback`: move {from} to {to}. You can no longer roll back to {v} with setup; moving the folder back restores that. Nothing else changes.")
    };
    let doc = |outcome: &str| json!({"outcome": outcome, "dry_run": dry_run, "version": prev.version, "retired_to": dest.display().to_string()});
    if dry_run {
        return Ok(Output::ok(
            doc("would_change"),
            format!("{plan}\nNothing was changed."),
        ));
    }
    if !yes {
        if !interactive {
            return Err(CliError::Usage(format!("{plan}\nNothing was changed: there is no terminal to ask you, and `--yes` was not given.\nRun it in a terminal, or add `--yes`.")));
        }
        eprintln!("{plan}");
        if !ask("Stop keeping it? [y/N] ")? {
            return Ok(Output::ok(
                json!({"outcome": "declined"}),
                "Nothing was changed.".into(),
            ));
        }
    }
    let _held = match super::lock_and_recheck(ctx) {
        Ok(held) => held,
        Err(why) => {
            return Ok(Output {
                json: json!({"outcome": "stopped", "reason": why}),
                text: format!("Stopped: {why} Nothing was changed. Run `tadpole setup --retire-rollback` again to see the new plan."),
                code: exit::FAILURE,
            })
        }
    };
    match find_previous(ctx) {
        Some(now) if now.dir == prev.dir && now.record == prev.record && !unfinished(&now) => {}
        _ => {
            return Ok(Output {
                json: json!({"outcome": "stopped", "reason": "the kept version changed"}),
                text: "Stopped: ~/.tadpole/previous changed after this plan was made. Nothing was changed. Run `tadpole setup --retire-rollback` again to see the new plan.".into(),
                code: exit::FAILURE,
            })
        }
    }
    let moved = (|| {
        let retired = home.join("retired");
        fs::create_dir_all(&retired)?;
        fs::rename(&prev.dir, &dest)?;
        fs::File::open(&retired)?.sync_all()?;
        fs::File::open(prev.dir.parent().unwrap_or(&home))?.sync_all()
    })();
    if let Err(e) = moved {
        return Ok(Output {
            json: json!({"outcome": "failed", "reason": e.to_string()}),
            text: format!(
                "Could not move {}: {}. Check ~/.tadpole/previous and ~/.tadpole/retired.",
                ctx.tilde(&prev.dir),
                super::manifest::plain(&e)
            ),
            code: exit::FAILURE,
        });
    }
    Ok(Output::ok(
        doc("retired"),
        format!(
            "Version {} is no longer kept for rollback. Its copy is in {}.",
            prev.version,
            ctx.tilde(&dest)
        ),
    ))
}
