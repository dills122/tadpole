//! Runs `tadpole uninstall`:
//!
//! 1. Refuse when the record cannot be read, or holds something that this version cannot undo or
//!    that has to be settled first.
//! 2. Make the plan. A dry run shows it and ends here.
//! 3. Ask. `--yes` answers the first question and the one for `--purge`. It does not answer for a
//!    startup file that needs a look (a link, say): that takes a person at a terminal.
//! 4. Take the lock, after the last question, and hold it to the end. Stop when the record is no
//!    longer the one the plan was made from.
//! 5. Carry out the steps, and save the record after each one but the last. A step that fails
//!    stops the run, and what it did itself is not saved here. `repos` and the `path-line` steps of
//!    a record that lists lines per file save their own. When such a `path-line` step fails half
//!    way, uninstall refuses until that change is settled.

use serde_json::{json, Value};

use super::plan::{plan, save, Planned};
use super::repos::other_enrollments;
use super::words::{add_note, add_reopen, apps_wired, leaves, shim_gone_note};
use super::{purge_dirs, tilde, Done, Env, Options};
use crate::commands::Output;
use crate::error::{exit, CliError};
use crate::setup::manifest::Manifest;

struct Line {
    id: &'static str,
    status: &'static str,
    detail: String,
}

pub fn run(
    env: &Env<'_>,
    opts: Options,
    interactive: bool,
    ask: &mut dyn FnMut(&str) -> Result<bool, CliError>,
) -> Result<Output, CliError> {
    let record = env.home.join(".tadpole/install.json");
    let mut manifest = match Manifest::load(&record) {
        Ok(Some(m)) => m,
        Ok(None) => {
            return Ok(Output::ok(
                json!({"dry_run": opts.dry_run, "outcome": "nothing_to_do", "steps": []}),
                "Nothing to uninstall: ~/.tadpole/install.json is not there (setup has not run, or uninstall already finished). Nothing was changed.".into(),
            ))
        }
        Err(why) => {
            return Ok(Output {
                json: json!({"dry_run": opts.dry_run, "outcome": "refused", "steps": [], "reason": why}),
                text: format!(
                    "Cannot uninstall: ~/.tadpole/install.json is there but unusable: {why}.\nHow to fix: setup will not guess what it placed. Remove Tadpole by hand (the files under ~/.tadpole, and the lines marked `# added by Tadpole`). Nothing was changed."
                ),
                code: exit::REFUSED,
            })
        }
    };
    let removals = if manifest.records.is_some() {
        match crate::setup::shell_inventory::write::removals(&env.home, &manifest) {
            Ok(v) => v,
            Err(why) => {
                return Ok(Output {
                    json: json!({"outcome":"refused","reason":why,"dry_run":opts.dry_run,"steps":[]}),
                    text: format!("Cannot uninstall. {why} Nothing was changed."),
                    code: exit::REFUSED,
                })
            }
        }
    } else {
        vec![]
    };
    // #581 item 3: a program a newer Tadpole wired in a way this version does not know cannot be
    // undone here, and removing the record that lists it would leave it wired with no record.
    let newer: Vec<&str> = manifest
        .foreign_launchers()
        .map(crate::launchers::display_name)
        .collect();
    if !newer.is_empty() {
        let why = format!(
            "it lists programs that a newer Tadpole set up in a way this version does not know: {}",
            newer.join(", ")
        );
        return Ok(Output {
            json: json!({"dry_run": opts.dry_run, "outcome": "refused", "steps": [], "reason": why}),
            text: format!(
                "Cannot uninstall: ~/.tadpole/install.json {why}.\nHow to fix: run `tadpole uninstall` with that newer Tadpole, or undo those programs with its `tadpole launchers undo` first. Nothing was changed."
            ),
            code: exit::REFUSED,
        });
    }
    let to_confirm: Vec<_> = removals
        .iter()
        .filter(|r| r.confirm)
        .map(|r| r.detail.clone())
        .collect();
    let mut planned = plan(env, &manifest, opts.purge);
    // Releasing the repositories stays first: it is the step that may stop the run, and it
    // must do so before anything else is gone (#1041).
    let after_repos = usize::from(planned.first().is_some_and(|p| p.id == "repos"));
    planned.splice(
        after_repos..after_repos,
        removals.into_iter().map(|r| Planned {
            id: "path-line",
            plan: r.detail.clone(),
            run: Box::new(move |env, m| {
                if r.run(&env.home, m)? {
                    Ok(Done::Removed(r.detail.clone()))
                } else {
                    Ok(Done::Left(format!("Left for you. {}", r.detail)))
                }
            }),
        }),
    );
    let dirs = purge_dirs(&env.home);
    let heading = if opts.dry_run {
        "Tadpole uninstall (dry run: nothing will be changed)"
    } else {
        "Tadpole uninstall"
    };
    let mut lines: Vec<Line> = planned
        .iter()
        .map(|p| Line {
            id: p.id,
            status: "would do",
            detail: p.plan.clone(),
        })
        .collect();
    let mut left = leaves(&env.home, opts.purge);
    if opts.purge {
        let notes = other_enrollments(env.purger, &manifest);
        // Interactive runs already print the plan before confirmation. Show
        // this advice before registry removal on an unattended run as well.
        if opts.yes && !opts.dry_run {
            for note in &notes {
                eprintln!("{note}");
            }
        }
        left.extend(notes);
    }
    let render = |lines: &[Line], tail: &str| -> String {
        let mut t = format!("{heading}\n");
        for (n, l) in lines.iter().enumerate() {
            t.push_str(&format!(
                "  {} {:<13} {:<13} {}\n",
                n + 1,
                l.id,
                l.status,
                l.detail
            ));
        }
        t.push_str("It leaves, and does not touch:\n");
        for l in &left {
            t.push_str(&format!("  - {l}\n"));
        }
        t.push_str(tail);
        t
    };
    let doc = |lines: &[Line], outcome: &str, changed: bool| {
        json!({
            "dry_run": opts.dry_run, "outcome": outcome, "changed": changed,
            "steps": lines.iter().enumerate().map(|(n, l)| json!({"n": n + 1, "id": l.id, "status": l.status.replace(' ', "_"), "detail": l.detail})).collect::<Vec<Value>>(),
            "left": left,
        })
    };
    if opts.dry_run {
        return Ok(Output::ok(
            doc(&lines, "would_change", false),
            render(&lines, "Nothing was changed."),
        ));
    }

    if !opts.yes {
        if !interactive {
            return Err(CliError::Usage(format!(
                "{}\nNothing was changed: there is no terminal to ask you, and `--yes` was not given.\nRun `tadpole uninstall` in a terminal, or add `--yes` to go ahead.",
                render(&lines, "").trim_end()
            )));
        }
        eprintln!("{}", render(&lines, "").trim_end());
        if !ask("Remove these? [y/N] ")? {
            return Ok(Output::ok(
                doc(&lines, "declined", false),
                render(&lines, "Nothing was changed."),
            ));
        }
        if opts.purge
            && !ask(&format!(
                "--purge also deletes {} and {}: the service's registry and log. Your repositories and worktrees stay. Delete them? [y/N] ",
                tilde(&env.home, &dirs[0]),
                tilde(&env.home, &dirs[1])
            ))?
        {
            return Ok(Output::ok(doc(&lines, "declined", false), render(&lines, "Nothing was changed.")));
        }
    }

    for detail in to_confirm {
        if !interactive || opts.yes {
            return Ok(Output {
                json: doc(&lines, "refused", false),
                text: render(
                    &lines,
                    "Run uninstall in a terminal without --yes to confirm the startup file that is a link or was replaced, or delete the line ending in `# added by Tadpole` from it yourself and run this again.",
                ),
                code: exit::REFUSED,
            });
        }
        if !ask(&format!("{detail}\nEdit this file? [y/N] "))? {
            return Ok(Output::ok(
                doc(&lines, "declined", false),
                render(&lines, "Nothing was changed."),
            ));
        }
    }
    // Apply under the record lock, from the record as it is now (#581 item 1, audit G2): a
    // `tadpole launchers setup` or `undo` (or another setup) may have written it while the
    // question was open. The plan shown is carried out only when the record is still the one it
    // was made from; otherwise nothing is changed. The lock is held until the record is gone.
    let stop_unchanged = |why: &str| {
        let mut json = doc(&lines, "stopped", false);
        json["reason"] = json!(why);
        Output {
            json,
            text: render(
                &lines,
                &format!("Stopped: {why} Nothing was changed. Run `tadpole uninstall` again to see the new plan."),
            ),
            code: exit::FAILURE,
        }
    };
    let _held = match crate::setup::manifest::lock(&env.home) {
        Ok(held) => held,
        Err(why) => return Ok(stop_unchanged(&why)),
    };
    match Manifest::load(&record) {
        Ok(Some(now)) if now == manifest => {}
        _ => {
            return Ok(stop_unchanged(
                "~/.tadpole/install.json changed after this plan was made (another Tadpole command, such as `tadpole launchers setup`, wrote it).",
            ))
        }
    }

    // Named before the run changes the record (the path-line step clears the launchers).
    let apps = apps_wired(&manifest);
    let mut changed = false;
    let mut shim_step_ran = false;
    for (n, p) in planned.iter().enumerate() {
        let result = (p.run)(env, &mut manifest);
        shim_step_ran |= p.id == "shim";
        match result {
            Ok(done) => {
                changed = true;
                let (status, detail) = match done {
                    Done::Removed(d) => ("done", d),
                    Done::Left(d) => ("left", d),
                };
                lines[n].status = status;
                lines[n].detail = detail;
                // Progress is kept before the next step; the record itself goes last.
                if p.id != "record" && record.exists() {
                    if let Err(e) = save(env, &manifest) {
                        lines[n].status = "FAILED";
                        lines[n].detail = e;
                        let note = shim_gone_note(&env.home, shim_step_ran);
                        let mut out = stopped(&lines, n, &render, &doc, note, opts.purge);
                        add_reopen(&mut out.json, &mut out.text, note.is_some(), &apps);
                        return Ok(out);
                    }
                }
            }
            Err(e) => {
                lines[n].status = "FAILED";
                lines[n].detail = e;
                let note = shim_gone_note(&env.home, shim_step_ran);
                let mut out = stopped(&lines, n, &render, &doc, note, opts.purge);
                add_reopen(&mut out.json, &mut out.text, note.is_some(), &apps);
                return Ok(out);
            }
        }
    }
    let mut json = doc(&lines, "done", changed);
    let mut text = render(&lines, "Tadpole is uninstalled.");
    let note = shim_gone_note(&env.home, shim_step_ran);
    add_note(&mut json, &mut text, note);
    add_reopen(&mut json, &mut text, note.is_some(), &apps);
    Ok(Output::ok(json, text))
}

fn stopped(
    lines: &[Line],
    n: usize,
    render: &dyn Fn(&[Line], &str) -> String,
    doc: &dyn Fn(&[Line], &str, bool) -> Value,
    note: Option<&str>,
    purge: bool,
) -> Output {
    let again = if purge { " --purge" } else { "" };
    let mut json = doc(lines, "stopped", true);
    let mut text = render(
        lines,
        &format!("STOPPED at step {}. Fix the problem above and run `tadpole uninstall{again}` again: finished steps are kept and skipped.", n + 1),
    );
    add_note(&mut json, &mut text, note);
    Output {
        json,
        text,
        code: exit::FAILURE,
    }
}
