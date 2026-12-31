//! Runs the steps. The order is what makes a run safe:
//!
//! 1. **Look.** Nothing is written until the steps have been looked at. When a step that is to run
//!    is refused, the run ends here; so do a dry run and a plan with nothing to do.
//! 2. **Ask.** `--yes` answers this question. It does not stand in for a step's own consent
//!    ([`Consent::Own`]): a step whose option was not given is then left out.
//! 3. **Lock.** Only after the question is the record locked and read again (`record`). When a
//!    step has a question of its own the lock is let go for it, then taken again with the same
//!    check.
//! 4. **Apply.** Each step is applied, read back and only then recorded. When one fails, the
//!    record is put back as it was before that step and the run stops there. Only the record: files
//!    the step has already replaced stay replaced.
//!
//! Three steps write `install.json` themselves, inside 4. `manifest` makes it, `upgrade-verify`
//! moves the version forward, and `path-line` writes what it is about to do before it touches the
//! shell file. For `path-line` the engine puts nothing back: that is the step's own job, and what
//! it leaves in the record is there for the repair.

use serde_json::json;

use super::record::{load_record, lock_and_recheck};
use super::report::{report, skipped_tail, Line, Status};
use super::step::{Check, Consent, Ctx, Options, Problem, Step};
use super::{enrol, upgrade};
use crate::commands::Output;
use crate::error::{exit, CliError};

/// Which steps a run applies: all of them, the ones `--only` names, or the upgrade steps.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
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

/// An earlier step that was left out by `--only` still has to be in place for a later one.
fn blocks_later_steps(check: &Check, own_consent: bool) -> bool {
    match check {
        Check::Refuse(_) => true,
        Check::Todo(_) => !own_consent,
        _ => false,
    }
}

pub(super) fn run_selected(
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
                lines[n].fix = Some(match upgrade::way_back_after_failure(ctx) {
                    Some(back) => format!("{} {back}", p.fix),
                    None => p.fix,
                });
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
