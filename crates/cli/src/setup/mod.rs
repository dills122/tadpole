//! `tadpole setup`: the engine behind the command and the app's first-run screen.
//!
//! Setup is a list of named steps. Every step can **check** whether it is already true (and say
//! what it would do if not), **apply** it, and **verify** it by reading it back. Taking the
//! steps back is `tadpole uninstall`, which works from the manifest.
//! The engine refuses before it writes, shows the plan, asks (or takes `--yes`), applies the
//! steps in order, and records each finished step in the install manifest. A failed step stops
//! the run and is not recorded; the next run picks up where this one stopped. Setup never
//! downloads anything and never uses `sudo`.

mod engine;
mod enrol;
pub(crate) mod manifest;
pub(crate) mod path_line;
mod preflight;
mod record;
mod report;
pub(crate) mod sha256;
pub(crate) mod shell_inventory;
mod step;
mod steps_files;
mod steps_manifest;
mod steps_service;
mod stopped;
#[cfg(test)]
mod tests;
pub(crate) mod upgrade;
mod upgrade_only;

use serde_json::json;

use crate::commands::Output;
use crate::error::CliError;
use engine::{run_selected, Mode};
pub use enrol::RealEnroller;
pub use preflight::RealHost;
use record::load_record;
use step::problem;
pub use step::{Check, Consent, Ctx, Flags, Options, PrepFailure, Problem, Services, Step};
use steps_manifest::ManifestStep;
pub use steps_service::RealServices;
pub use upgrade::RealUpgrader;
use upgrade_only::run_upgrade_only;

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
