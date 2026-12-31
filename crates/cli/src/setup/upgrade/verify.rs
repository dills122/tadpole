//! The `upgrade-verify` step: check the new version against what was there before, then record it.
//!
//! It never goes back by itself. A failed check stops the run and says how to go back.
//!
//! What is written when the check passes, in this order: the hold is removed, `install.json` gets
//! the new version, and `before.json` gets its mark. A stop in between leaves an update that is
//! not marked as checked. The next plain `tadpole setup` checks it again; `--upgrade-only` takes
//! it for up to date once `install.json` has the new version (#1088).
//!
//! With `--no-service` nothing can be checked. An update made without the service is then written
//! down in the same order, with the mark `"skipped"`; any other waits for a run that has the
//! service.

use serde_json::json;

use super::gate::clear_hold;
use super::kept::{find_previous, prepared_without_service, write_record};
use super::programs::{is_upgrade, upgrade_pending};
use super::reinstall::reinstall;
use super::snapshot::Snapshot;
use super::version::early_alpha;
use crate::setup::{problem, Check, Ctx, Problem, Step};

/// Moves `install.json` to the version being installed, flushed to the disk, BEFORE the record
/// says the upgrade is done (audit C F13). A stop in between then leaves an upgrade that is not
/// marked done, which the next run checks again; the other order left the old version in
/// `install.json` for good, and the next upgrade kept the new programs under the old name. On
/// an error the engine puts the record in memory, and on disk, back as it was.
fn move_version_forward(ctx: &mut Ctx<'_>) -> Result<(), Problem> {
    ctx.manifest.version = ctx.version.to_string();
    if !ctx.manifest_on_disk {
        return Ok(());
    }
    let Some(path) = ctx.manifest_path() else {
        return Ok(());
    };
    ctx.manifest.save(&path).map_err(|e| {
        problem(
            format!("Cannot update {}: {e}.", ctx.tilde(&path)),
            "Check that your home folder has room, then run setup again.",
        )
    })
}

pub struct UpgradeVerify;

impl Step for UpgradeVerify {
    fn id(&self) -> &'static str {
        "upgrade-verify"
    }
    fn check(&self, ctx: &Ctx<'_>) -> Check {
        let unverified = find_previous(ctx).is_some_and(|p| p.record["verified"] == json!(false));
        // Audit C F8: an upgrade made in this run without the service is recorded as installed
        // but not checked (`verified: "skipped"`), so the next upgrade keeps this version, not the
        // one before it. An unverified record from an earlier run (a check that failed, or never
        // ran) is left as it is: only the service can settle it.
        if ctx.flags.no_service && upgrade_pending(ctx) {
            return Check::Todo(format!(
                "not checked: it needs the service (--no-service). Record version {} as installed but not checked",
                ctx.version
            ));
        }
        if ctx.flags.no_service && unverified {
            // The programs were replaced by an earlier call of a run without the service, which
            // is how `--only` splits an upgrade: this call settles that run, as a whole run would.
            if prepared_without_service(ctx) {
                return Check::Todo(format!(
                    "not checked: it needs the service (--no-service). Record version {} as installed but not checked",
                    ctx.version
                ));
            }
            return Check::Skip("not checked: it needs the service (--no-service)".into());
        }
        match find_previous(ctx) {
            Some(p) if p.record["verified"] == json!(false) => Check::Todo(format!(
                "check the new version against version {}: the service answers, doctor has no failing line, the counts and records are as before",
                p.version
            )),
            Some(_) | None if is_upgrade(ctx).is_some() => Check::Todo("check the new version after the upgrade".into()),
            _ => Check::Ok("no upgrade to check".into()),
        }
    }
    fn apply(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        let prev = find_previous(ctx).ok_or_else(|| {
            problem(
                "There is no record of the version before the upgrade.",
                "Run `tadpole doctor`.",
            )
        })?;
        let early = early_alpha(&prev.version);
        let back = match early {
            // The engine adds how to install that version again (`way_back_after_failure`).
            Some(_) => "Run `tadpole doctor` to see what it finds.".to_string(),
            None => format!(
                "Run `tadpole setup --rollback` to put version {} back.",
                prev.version
            ),
        };
        if ctx.flags.no_service {
            // Only reached when this run made the upgrade, or an earlier call of a run without
            // the service prepared it (see `check`).
            let mut record = prev.record.clone();
            record["verified"] = json!("skipped");
            // #909: the hold goes first; a failure to remove it leaves nothing half recorded.
            clear_hold(ctx)?;
            move_version_forward(ctx)?;
            write_record(&prev, &record)?;
            return Ok(format!(
                "version {} is installed but not checked: that needs the service (--no-service). {}",
                ctx.version,
                early
                    .map_or(back, |release| reinstall(ctx, &prev, release))
                    .trim_end_matches('.')
            ));
        }
        // A check with the service is being tried: whatever comes of it, the record no longer
        // belongs to a run without the service, so a later `--no-service` run cannot settle it.
        let mut prev = prev;
        if prev.record["prepared_without_service"] == json!(true) {
            prev.record["prepared_without_service"] = json!(false);
            write_record(&prev, &prev.record)?;
        }
        if !ctx.services.answers() {
            return Err(problem("The new service does not answer.", back));
        }
        let failing = ctx.upgrader.doctor_failures();
        if !failing.is_empty() {
            return Err(problem(
                format!("`tadpole doctor` has failing lines: {}", failing.join("; ")),
                back,
            ));
        }
        let before = prev
            .record
            .get("before")
            .filter(|v| !v.is_null())
            .map(Snapshot::from_json);
        if let (Some(before), Some(after)) = (before, ctx.upgrader.snapshot()) {
            let diff = before.differences(&after);
            if !diff.is_empty() {
                return Err(problem(
                    format!(
                        "The new version does not match what was there before: {}",
                        diff.join("; ")
                    ),
                    back,
                ));
            }
        }
        // #909: an upgrade that went through is the person's choice of this version again. The
        // hold goes BEFORE the version moves forward and the kept record says "verified": a
        // failure to remove it then leaves an unverified upgrade that the next run finishes.
        clear_hold(ctx)?;
        move_version_forward(ctx)?;
        let mut record = prev.record.clone();
        record["verified"] = json!(true);
        write_record(&prev, &record)?;
        Ok(format!(
            "version {} runs, and what was there before is still there",
            ctx.version
        ))
    }
    fn verify(&self, _ctx: &Ctx<'_>) -> Result<(), Problem> {
        Ok(())
    }
}
