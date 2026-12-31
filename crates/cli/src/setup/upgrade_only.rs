//! `tadpole setup --upgrade-only` (#909): finish an update, and nothing else.
//!
//! The gates come first and only read; one that needs a person stops the run with nothing changed.
//! `--release-hold` then removes the hold, before the plan, its question and the lock: the choice
//! is kept even when the run stops later. (What the run then says about it is not right yet:
//! #1085.) Then `engine` runs the upgrade steps.

use serde_json::{json, Value};

use super::engine::{run_selected, Mode};
use super::step::{Ctx, Options, PrepFailure, Problem, Step};
use super::upgrade;
use crate::commands::Output;
use crate::error::{exit, CliError};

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
pub(super) fn run_upgrade_only(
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
