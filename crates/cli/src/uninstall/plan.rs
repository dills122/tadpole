//! The steps of uninstall, in the order they run, and how each is done. Making the plan only
//! reads.
//!
//! 1. `repos` (`--purge`) is first: a repository that is refused must stop the run while
//!    everything else is still there (#1041). It needs the service, so it also has to come before
//!    the service stops.
//! 2. `path-line`, `app`, `service-login` and `service`. When the record lists shell lines per
//!    file, `run` puts a `path-line` step for each of them here.
//! 3. `shim` and `binaries` (`placed`).
//! 4. `purge` (`--purge`): the two folders of `purge_dirs`, and nothing else.
//! 5. `record` is last. With `install.json` go everything in `~/.tadpole/previous/` and
//!    `~/.tadpole/retired/`, what an update that stopped half way left beside them, and the hold
//!    after a rollback. The plan's text does not name `retired` or those leftovers yet (#1083).
//!
//! `service` is in the plan only when the service answers while the plan is made. So a later step
//! must not take for granted that the service has been stopped. `purge` does not check it (#1088).
//!
//! A login agent of the service that is not in the record is removed only when it is ours and runs
//! the program that setup placed (`service_agent_left_behind`).

use std::fs;
use std::path::{Path, PathBuf};

use super::placed::{files_in, remove_placed};
use super::repos::gone;
use super::words::{dependants, hiding_bash_profile};
use super::{purge_dirs, same_file, tilde, Done, Env};
use crate::setup::manifest::Manifest;
use crate::setup::path_line::{self, Removal};

const SERVICE_LABEL: &str = crate::launchd::SERVICE_LABEL;

const APP_LABEL: &str = crate::launchd::APP_LABEL;

pub(super) fn save(env: &Env<'_>, m: &Manifest) -> Result<(), String> {
    m.save(&env.home.join(".tadpole/install.json"))
        .map_err(|e| format!("cannot update ~/.tadpole/install.json: {e}"))
}

/// What one step does: read the machine, change the manifest, say what happened.
type Action = Box<dyn Fn(&Env<'_>, &mut Manifest) -> Result<Done, String>>;

/// One planned step: what it is called, a sentence for the dry run, and how to do it.
pub(super) struct Planned {
    pub(super) id: &'static str,
    pub(super) plan: String,
    pub(super) run: Action,
}

pub(super) fn plan(env: &Env<'_>, m: &Manifest, purge: bool) -> Vec<Planned> {
    let mut out: Vec<Planned> = Vec::new();
    let bin = env.home.join(".tadpole/bin");
    let shimbin = env.home.join(".tadpole/shimbin");

    if purge && !m.repos.is_empty() {
        let repos = m.repos.clone();
        out.push(Planned {
            id: "repos",
            plan: format!(
                "release {} repositor{} setup enrolled and remove {} Tadpole state folder (never your worktrees or the repositories)",
                repos.len(),
                if repos.len() == 1 { "y" } else { "ies" },
                if repos.len() == 1 { "its" } else { "their" },
            ),
            run: Box::new(|env, m| {
                let (mut ok, mut clean, mut lost, mut refused) = (0, vec![], vec![], vec![]);
                for r in m.repos.clone() {
                    if gone(Path::new(&r)) {
                        lost.push(r);
                        continue;
                    }
                    match env.purger.release_purge(Path::new(&r)) {
                        Ok(true) => ok += 1,
                        Ok(false) => clean.push(r.clone()),
                        Err(why) => {
                            refused.push(format!("{r}: {}", why.lines().next().unwrap_or("")));
                            continue;
                        }
                    }
                    m.repos.retain(|x| *x != r);
                }
                let lost_note = if lost.is_empty() {
                    String::new()
                } else {
                    format!(
                        "; no repository was found at {} (if you moved it, Tadpole's folder is still in it, at `.git/tadpole`)",
                        lost.join(", ")
                    )
                };
                if !refused.is_empty() {
                    // A step that stops the run does not save; these are released all the same.
                    // The ones that were not found stay in the record, for the next run to say.
                    save(env, m)?;
                    return Err(format!(
                        "released {ok}; not released (the service refused, or is not running): {}{lost_note}. Nothing else was removed. To uninstall and leave these repositories' `.git/tadpole` folders, the registry and the log in place, run `tadpole uninstall` without `--purge`.",
                        refused.join("; ")
                    ));
                }
                let mut said = format!("released {ok} and removed their state folders");
                if !clean.is_empty() {
                    said.push_str(&format!("; nothing of Tadpole's was left in {}", clean.join(", ")));
                }
                said.push_str(&lost_note);
                m.repos.clear();
                Ok(Done::Removed(said))
            }),
        });
    }
    if let Some(pl) = &m.path_line {
        let (file, line, created) = (PathBuf::from(&pl.file), pl.line.clone(), pl.created);
        let added_newline = pl.added_newline.clone();
        let uncertain = !m.appended && !pl.by_launchers && !pl.created;
        // The line and every launcher record that relies on it go together (audit G11): a stop
        // later in the run must not leave `launchers list` saying "wired" to a line that is gone.
        let drop_line = {
            let (file, line) = (pl.file.clone(), pl.line.clone());
            move |m: &mut Manifest| {
                m.path_line = None;
                m.appended = false;
                m.launchers
                    .retain(|_, r| !(r.file == file && r.line == line));
            }
        };
        let review = crate::setup::shell_inventory::write::legacy_removal(&env.home, &file, &line);
        if uncertain || review.is_err() {
            let why = if uncertain {
                "An older setup may only have noted a line already there."
            } else {
                "The earlier record cannot prove that this target is safe to edit."
            };
            let note = format!(
                "Leave {} for manual review. {why}{}",
                tilde(&env.home, &file),
                dependants(m)
            );
            out.push(Planned {
                id: "path-line",
                plan: note.clone(),
                run: Box::new(move |_, m| {
                    drop_line(m);
                    Ok(Done::Left(note.clone()))
                }),
            });
        } else {
            out.push(Planned {
            id: "path-line",
            plan: format!(
                "remove the one line setup added to {} (only if it is still exactly that line){}{}",
                tilde(&env.home, &file),
                if created { ", and the file itself if setup created it and nothing else is in it" } else { "" },
                dependants(m)
            ),
            run: Box::new(move |env, m| {
                let now=crate::setup::shell_inventory::write::legacy_removal(&env.home,&file,&line)?;
                if review.as_ref().map_err(Clone::clone)? != &now {return Err("The startup file changed. Review it again.".into());}
                let removal=if now.is_none(){Removal::NotFound}else{path_line::remove_line(&file,&line,created,added_newline.as_deref())?};
            match removal {
                Removal::Removed => {
                    drop_line(m);
                    Ok(Done::Removed(format!(
                        "removed the line from {}{}",
                        tilde(&env.home, &file),
                        hiding_bash_profile(&env.home, &file)
                    )))
                }
                Removal::RemovedFile => {
                    drop_line(m);
                    Ok(Done::Removed(format!(
                        "removed the line and {}, which setup had created for it and which held nothing else",
                        tilde(&env.home, &file)
                    )))
                }
                Removal::NotFound => {
                    drop_line(m);
                    Ok(Done::Left(format!(
                        "left {} alone: the line is no longer in it exactly as setup wrote it. If you want it gone, look for `# added by Tadpole` there",
                        tilde(&env.home, &file)
                    )))
                }
            }
            }),
        });
        }
    }
    let has_app_agent = m.agents.iter().any(|a| a.label == APP_LABEL);
    if has_app_agent || m.app_path.is_some() {
        let app = m.app_path.clone();
        out.push(Planned {
            id: "app",
            plan: match (has_app_agent, app.is_some()) {
                (true, true) => "stop opening the app at login (remove its launchd agent) and quit the app if it is running".into(),
                (true, false) => "stop opening the app at login (remove its launchd agent)".into(),
                _ => "quit the app if it is running (setup installed no login agent for it)".into(),
            },
            run: Box::new(move |env, m| {
                // The agent is removed only if setup installed it; the app is asked to quit
                // whenever setup knows where it is, agent or not.
                let had_agent = m.agents.iter().any(|a| a.label == APP_LABEL);
                if had_agent {
                    env.services.uninstall_app_login()?;
                    m.agents.retain(|a| a.label != APP_LABEL);
                }
                if let Some(app) = &app {
                    // The app itself stays; it is only asked to quit.
                    env.services.quit_app(Path::new(app))?;
                }
                Ok(Done::Removed(if had_agent {
                    "removed the app's login agent".into()
                } else {
                    "asked the app to quit if it was running".into()
                }))
            }),
        });
    }
    let service_recorded = m.agents.iter().any(|a| a.label == SERVICE_LABEL);
    if service_recorded || service_agent_left_behind(env, m) {
        out.push(Planned {
            id: "service-login",
            plan: if service_recorded {
                "remove the service's launchd agent".into()
            } else {
                "remove the service's launchd agent: it is not in the record (most likely launchd would not load it when setup ran), but it runs ~/.tadpole/bin/tadpoled, which this removes, so it could not work afterwards".into()
            },
            run: Box::new(|env, m| {
                env.services.uninstall_agent()?;
                m.agents.retain(|a| a.label != SERVICE_LABEL);
                Ok(Done::Removed("removed the service's login agent".into()))
            }),
        });
    }
    if env.services.answers() {
        out.push(Planned {
            id: "service",
            plan: "stop the service".into(),
            run: Box::new(|env, _| {
                env.services.stop_service()?;
                Ok(Done::Removed("stopped the service".into()))
            }),
        });
    }
    if !files_in(m, &shimbin).is_empty() {
        out.push(Planned {
            id: "shim",
            plan: "remove the Git shim and its config from ~/.tadpole/shimbin (only the files setup placed, unchanged)".into(),
            run: Box::new(move |env, m| remove_placed(env, m, &shimbin)),
        });
    }
    if !files_in(m, &bin).is_empty() {
        out.push(Planned {
            id: "binaries",
            plan: "remove tadpole and tadpoled from ~/.tadpole/bin (only the files setup placed, unchanged)".into(),
            run: Box::new(move |env, m| remove_placed(env, m, &bin)),
        });
    }
    if purge {
        out.push(Planned {
            id: "purge",
            plan: format!(
                "remove {} and {} (the registry, `installed_at` and the log)",
                tilde(&env.home, &purge_dirs(&env.home)[0]),
                tilde(&env.home, &purge_dirs(&env.home)[1])
            ),
            run: Box::new(|env, _| {
                let mut gone = 0;
                for d in purge_dirs(&env.home) {
                    if d.exists() {
                        fs::remove_dir_all(&d)
                            .map_err(|e| format!("cannot remove {}: {e}", tilde(&env.home, &d)))?;
                        gone += 1;
                    }
                }
                Ok(Done::Removed(format!("removed {gone} state folder(s)")))
            }),
        });
    }
    let kept = if env.home.join(".tadpole/previous").exists() {
        ", the version kept from before the last update with its copy of the service's data (~/.tadpole/previous)"
    } else {
        ""
    };
    out.push(Planned {
        id: "record",
        plan: format!(
            "remove ~/.tadpole/install.json{kept}, and ~/.tadpole itself if nothing else is in it"
        ),
        run: Box::new(|env, _| {
            let dir = env.home.join(".tadpole");
            // The one previous version that an upgrade keeps is setup's own, and goes with it,
            // as does a copy `setup --retire-rollback` moved aside (#871).
            let _ = fs::remove_dir_all(dir.join("previous"));
            let _ = fs::remove_dir_all(dir.join(crate::setup::upgrade::UNFINISHED_COPY));
            let _ = fs::remove_dir_all(dir.join(crate::setup::upgrade::REPLACED_COPY));
            let _ = fs::remove_dir_all(dir.join("retired"));
            // The hold a rollback wrote (#909) is setup's own too.
            let _ = fs::remove_file(dir.join(crate::setup::upgrade::HOLD_FILE));
            // Empty folders left by an interrupted run (never one with something in it).
            for sub in ["bin", "shimbin"] {
                let _ = fs::remove_dir(dir.join(sub));
            }
            let record = dir.join("install.json");
            match fs::remove_file(&record) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("cannot remove ~/.tadpole/install.json: {e}")),
            }
            Ok(if fs::remove_dir(&dir).is_ok() {
                Done::Removed("removed ~/.tadpole".into())
            } else {
                Done::Left("left ~/.tadpole: something else is in it".into())
            })
        }),
    });
    out
}

/// Is there a service agent setup wrote but could not record (#518)? `service install` writes
/// the agent file first and then asks launchd to load it; when the load (or the check after
/// it) fails, the setup step fails and is left out of the record, but the file stays, and
/// launchd would try it at every login after uninstall deletes the program it runs.
///
/// Only an agent file that carries Tadpole's owner line (`read_ours`) and runs exactly the
/// `~/.tadpole/bin/tadpoled` setup placed and recorded counts: uninstall removes that program,
/// so the agent cannot work afterwards. Any other agent (another program, a file someone else
/// wrote) is left alone, as before.
fn service_agent_left_behind(env: &Env<'_>, m: &Manifest) -> bool {
    let daemon = env.home.join(".tadpole/bin/tadpoled");
    let key = daemon.display().to_string();
    if !m.files.iter().any(|f| f.path == key) {
        return false;
    }
    let plist = env
        .home
        .join("Library/LaunchAgents")
        .join(format!("{SERVICE_LABEL}.plist"));
    let Ok(Some(text)) = crate::launchd::read_ours(&plist) else {
        return false;
    };
    let Some(program) = crate::launchd::program_arguments(&text).into_iter().next() else {
        return false;
    };
    let program = PathBuf::from(program);
    program == daemon || same_file(&program, &daemon)
}
