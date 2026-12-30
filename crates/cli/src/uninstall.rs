//! `tadpole uninstall [--dry-run] [--yes] [--purge]`: undo what `tadpole setup` did, as recorded
//! in `~/.tadpole/install.json`, and nothing else. A file setup placed is removed only while it
//! is still byte for byte what setup recorded; anything else is left, and said. It is safe to
//! stop half way and to run again: each step records its progress in the manifest, and the
//! manifest itself goes last. It never deletes a repository or a worktree.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::commands::Output;
use crate::error::{exit, CliError};
use crate::setup::manifest::{FileEntry, Manifest};
use crate::setup::path_line::{self, Removal};
use crate::setup::sha256;
use crate::setup::Services;

/// What the user asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    pub dry_run: bool,
    pub yes: bool,
    pub purge: bool,
}

/// Releases a repository and removes its state folder, while the service is up.
pub trait Purger {
    /// Read-only repos.list result, before uninstall stops the service.
    fn enrolled(&self) -> Option<Value> {
        None
    }
    /// Whether there was anything to release. `Err` whenever that is not certain.
    fn release_purge(&self, repo: &Path) -> Result<bool, String>;
}

/// Releases a repository and removes its `tadpole/` folder through the service.
pub struct RealPurger<'a> {
    pub client: &'a crate::client::Client,
}

/// What a `release --purge` answer means. The command can release a repository and still fail
/// to remove its state folder: that comes back as an answer with a non-zero code, and it is a
/// failure here, so the repository is reported as skipped and stays in the record.
fn release_outcome(result: Result<Output, CliError>) -> Result<(), String> {
    match result {
        Ok(out) if out.code == exit::OK => Ok(()),
        // The text starts with what did work.
        Ok(out) => Err(out
            .text
            .lines()
            .find(|l| l.contains("was NOT removed"))
            .unwrap_or(&out.text)
            .to_string()),
        Err(e) => Err(e.human()),
    }
}

impl Purger for RealPurger<'_> {
    fn enrolled(&self) -> Option<Value> {
        self.client.call("repos.list", json!({})).ok()
    }

    fn release_purge(&self, repo: &Path) -> Result<bool, String> {
        let result = crate::commands::purge_recorded(self.client, repo).transpose();
        result.map_or(Ok(false), |r| release_outcome(r).map(|()| true))
    }
}

/// This account and this machine.
pub struct Env<'a> {
    pub home: PathBuf,
    pub services: &'a dyn Services,
    pub purger: &'a dyn Purger,
}

const SERVICE_LABEL: &str = crate::launchd::SERVICE_LABEL;
const APP_LABEL: &str = crate::launchd::APP_LABEL;

/// What one step of uninstall did.
enum Done {
    Removed(String),
    /// Left in place on purpose (it changed, or was never ours), and why.
    Left(String),
}

struct Line {
    id: &'static str,
    status: &'static str,
    detail: String,
}

fn tilde(home: &Path, path: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

fn sha_of(path: &Path) -> Option<String> {
    fs::read(path).ok().map(|b| sha256::hex(&b))
}

/// The manifest's files under `dir`.
fn files_in<'a>(m: &'a Manifest, dir: &Path) -> Vec<&'a FileEntry> {
    m.files
        .iter()
        .filter(|f| Path::new(&f.path).parent() == Some(dir))
        .collect()
}

/// Remove the recorded files that are still exactly what setup placed; leave the rest.
fn remove_placed(env: &Env<'_>, m: &mut Manifest, dir: &Path) -> Result<Done, String> {
    let entries: Vec<FileEntry> = files_in(m, dir).into_iter().cloned().collect();
    let (mut removed, mut left) = (0, Vec::new());
    for f in entries {
        let path = PathBuf::from(&f.path);
        match fs::symlink_metadata(&path) {
            Err(_) => {} // already gone
            Ok(meta) if meta.is_file() && sha_of(&path).as_deref() == Some(f.sha256.as_str()) => {
                fs::remove_file(&path)
                    .map_err(|e| format!("cannot remove {}: {e}", tilde(&env.home, &path)))?;
                removed += 1;
            }
            Ok(_) => left.push(tilde(&env.home, &path)),
        }
        m.files.retain(|x| x.path != f.path);
    }
    // The folder goes only when nothing else is in it.
    let _ = fs::remove_dir(dir);
    if left.is_empty() {
        Ok(Done::Removed(format!(
            "removed {removed} file(s) from {}",
            tilde(&env.home, dir)
        )))
    } else {
        Ok(Done::Left(format!(
            "removed {removed}; left {} because it is not the file setup placed (changed since, or not ours)",
            left.join(", ")
        )))
    }
}

fn save(env: &Env<'_>, m: &Manifest) -> Result<(), String> {
    m.save(&env.home.join(".tadpole/install.json"))
        .map_err(|e| format!("cannot update ~/.tadpole/install.json: {e}"))
}

/// Said when the line came out of a `~/.bash_profile` that is now empty while a `~/.profile` or
/// `~/.bash_login` is next to it (audit G9): bash reads only the first of those three, so the
/// empty file hides the others. Tadpole 0.1.0-alpha.1 always made that file (#516) and did not
/// record so, so it is kept, never guessed away, and the words say what it does.
fn hiding_bash_profile(home: &Path, file: &Path) -> String {
    let is_bash_profile = file == home.join(".bash_profile");
    let empty = fs::read(file).is_ok_and(|b| b.iter().all(u8::is_ascii_whitespace));
    let hidden: Vec<&str> = [".bash_login", ".profile"]
        .into_iter()
        .filter(|n| home.join(n).exists())
        .collect();
    if !is_bash_profile || !empty || hidden.is_empty() {
        return String::new();
    }
    format!(
        ". ~/.bash_profile is empty now and was kept (Tadpole cannot tell whether it made it; version 0.1.0-alpha.1 always did). While it is there, bash login shells do not read ~/{}. If you do not use it, remove it: rm ~/.bash_profile",
        hidden.join(" or ~/")
    )
}

/// What one step does: read the machine, change the manifest, say what happened.
type Action = Box<dyn Fn(&Env<'_>, &mut Manifest) -> Result<Done, String>>;

/// One planned step: what it is called, a sentence for the dry run, and how to do it.
struct Planned {
    id: &'static str,
    plan: String,
    run: Action,
}

/// The programs `tadpole launchers setup` wired to the PATH line, named before the line goes
/// (`docs/design/launcher-setup.md` 4.1: uninstall lists every dependant first). An app among
/// them is not "fine until restarted" (#596): an open one may keep the path to the shim, which
/// this uninstall removes, so it is told to quit and reopen it.
fn dependants(m: &Manifest) -> String {
    if m.launchers.is_empty() {
        return String::new();
    }
    let names: Vec<&str> = m
        .launchers
        .keys()
        .map(|id| crate::launchers::display_name(id))
        .collect();
    let mut text = format!(". These programs rely on it: {}.", names.join(", "));
    let apps = apps_wired(m);
    if !apps.is_empty() {
        let (verb, them) = if apps.len() == 1 {
            ("is", "it")
        } else {
            ("are", "them")
        };
        text.push_str(&format!(
            " If {} {verb} open, quit and reopen {them} after this: an open app may keep using the path to Tadpole's Git, which this removes, and Git in it then fails until it is reopened",
            and_list(&apps)
        ));
    }
    text
}

/// The recorded programs that are apps (they read the login shell's PATH when they open), by
/// name, in the record's order.
fn apps_wired(m: &Manifest) -> Vec<String> {
    m.shell_records()
        .launchers
        .keys()
        .filter(|id| crate::launchers::is_app(id))
        .map(|id| crate::launchers::display_name(id).to_string())
        .collect()
}

/// `A`, `A and B`, `A, B and C`.
fn and_list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn missing(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// Whether there is no repository at `repo` any more: it was deleted, or moved with Tadpole's
/// folder in it. Not when the way there ends at a link to nothing or at a folder disks are
/// mounted in (`/Volumes`, `/`): the disk it is on may just not be connected.
fn gone(repo: &Path) -> bool {
    // A checkout has a `.git`, a bare repository a `HEAD`.
    let nearest = || repo.ancestors().find(|p| !missing(p));
    missing(&repo.join(".git"))
        && missing(&repo.join("HEAD"))
        && nearest()
            .is_some_and(|p| p.is_dir() && ![Path::new("/Volumes"), Path::new("/")].contains(&p))
}

fn plan(env: &Env<'_>, m: &Manifest, purge: bool) -> Vec<Planned> {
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

/// The same file on disk (a path through `/tmp` and one through `/private/tmp`, say).
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}

fn purge_dirs(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join("Library/Application Support/Tadpole"),
        home.join("Library/Logs/Tadpole"),
    ]
}

/// The same directory after resolving links (a path through `/tmp` and one through
/// `/private/tmp`, say).
fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// Whether `repo` (one `repos.list` entry) is the repository a setup record path names.
///
/// Setup records the Git top level of the folder it enrolled, which can be a linked worktree,
/// while `repos.list` gives the repository's primary checkout. Different paths can still be
/// the same repository: compare the Git common directories they resolve to (read from files,
/// never by running Git). When that cannot be resolved (a path that is gone), only the exact
/// path and same-file matches count, so an unknown path never hides a repository that really
/// is outside the record.
fn is_recorded_repo(recorded: &str, repo: &Value) -> bool {
    let primary = repo["primary_path"].as_str().unwrap_or_default();
    if recorded == primary || same_file(Path::new(recorded), Path::new(primary)) {
        return true;
    }
    // What is read below is then the repository around it.
    if gone(Path::new(recorded)) {
        return false;
    }
    let Ok(recorded_common) = crate::deps::common_git_dir(Path::new(recorded)) else {
        return false;
    };
    [Some(primary), repo["common_dir"].as_str()]
        .into_iter()
        .flatten()
        .any(|path| {
            crate::deps::common_git_dir(Path::new(path))
                .is_ok_and(|common| same_dir(&common, &recorded_common))
        })
}

/// The registry is advisory only. Never turn a listing into permission to delete.
fn other_enrollments(purger: &dyn Purger, m: &Manifest) -> Vec<String> {
    let result = purger.enrolled();
    let repos = result.as_ref().and_then(|v| v["repos"].as_array());
    let mut incomplete = repos.is_none();
    let mut notes = Vec::new();
    for repo in repos.into_iter().flatten() {
        let (Some(path), Some(id)) = (repo["primary_path"].as_str(), repo["id"].as_str()) else {
            incomplete = true;
            continue;
        };
        // A path may contain shell syntax or terminal controls. Use the service's
        // stable id for the command, and the path only as a display name.
        if !Path::new(path).is_absolute()
            || !id
                .strip_prefix("repo_")
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            incomplete = true;
            continue;
        }
        if m.repos.iter().any(|r| is_recorded_repo(r, repo)) {
            continue;
        }
        let name = path.replace(char::is_control, "�");
        notes.push(format!(
            "{name} is outside the setup record. To remove its Tadpole files, run `tadpole release --purge {id}` before uninstalling, while the service is running."
        ));
    }
    if incomplete {
        notes.push("Tadpole could not check all enrolled repositories. Start the service and run `tadpole uninstall --purge --dry-run` before uninstalling to check what stays.".into());
    }
    notes
}

/// What uninstall never removes, so the text can say so.
fn leaves(home: &Path, purge: bool) -> Vec<String> {
    let mut v = vec![
        "your repositories and every worktree (they are ordinary files)".to_string(),
        "the Tadpole app, wherever you put it".to_string(),
    ];
    v.push(format!(
        "the app's own settings (first-launch flag, sort order, the update-check switch) in `{}`, and, once you have checked for updates, the update client's cache under `{}` and `{}` for that name; `tadpole uninstall`, even with `--purge`, does not remove the app's own files; delete them with the app if you want them gone",
        tilde(
            home,
            &home.join("Library/Preferences/io.github.dills122.tadpole.plist")
        ),
        tilde(home, &home.join("Library/Caches")),
        tilde(home, &home.join("Library/HTTPStorages")),
    ));
    if purge {
        v.push(
            "the `.git/tadpole` folder of every repository enrolled with `tadpole enroll` (setup has no record of those; run `tadpole release --purge <repo>` in each first, while the service is up)"
                .into(),
        );
    } else {
        v.push(format!(
            "{}, {} (the registry and the log) and each enrolled repository's `.git/tadpole` marker; `tadpole uninstall --purge` removes the registry and the log, and the markers of the repositories setup enrolled (for one enrolled with `tadpole enroll`, run `tadpole release --purge <repo>`)",
            tilde(home, &purge_dirs(home)[0]),
            tilde(home, &purge_dirs(home)[1])
        ));
    }
    v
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

/// Said once the shim is gone (audit C F9 [measured]): bash remembers where it
/// found `git`, so in a bash terminal that was already open `git` fails with
/// "No such file or directory" (exit 127) until the shell forgets it.
const SHIM_GONE_NOTE: &str = "Terminals that were already open may still remember the removed shim: in bash, `git` then fails with \"No such file or directory\" (exit 127). Run `hash -r` there, or open a new terminal.";

/// The note, when this run removed the shim's `git`.
fn shim_gone_note(home: &Path, shim_step_ran: bool) -> Option<&'static str> {
    let gone = fs::symlink_metadata(home.join(".tadpole/shimbin/git")).is_err();
    (shim_step_ran && gone).then_some(SHIM_GONE_NOTE)
}

/// Said once the shim is gone and apps were wired through the line (#596). VS Code finds Git
/// once when it opens (`which git`) and runs that path from then on [measured: VS Code 1.150.0's
/// Git extension]; once the shim is deleted that path fails (ENOENT) [measured], while a new
/// PATH lookup falls through to the next Git. Other apps may do the same [inferred], so all are
/// named, with "may".
fn add_reopen(json: &mut Value, text: &mut String, shim_gone: bool, apps: &[String]) {
    if !shim_gone || apps.is_empty() {
        return;
    }
    let they = if apps.len() == 1 { "it is" } else { "they are" };
    let note = format!(
        "Quit and reopen {} if {they} open: an app that was already open may still run Tadpole's Git from the path it found when it opened (VS Code does), and that Git is gone now, so Git in it fails until it is reopened.",
        and_list(apps)
    );
    json["reopen"] = json!(apps);
    json["reopen_note"] = json!(note);
    text.push('\n');
    text.push_str(&note);
}

fn add_note(json: &mut Value, text: &mut String, note: Option<&str>) {
    if let Some(note) = note {
        json["note"] = json!(note);
        text.push('\n');
        text.push_str(note);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::manifest::{AgentEntry, PathLine};
    use std::cell::{Cell, RefCell};
    use std::os::unix::fs::PermissionsExt;
    use std::time::UNIX_EPOCH;

    #[derive(Default)]
    struct Fake {
        calls: RefCell<Vec<String>>,
        answering: Cell<bool>,
        refuse: RefCell<Vec<String>>,
        enrolled: Option<Value>,
        fail_agent: Cell<bool>,
        /// A home whose `~/.tadpole` lock is looked at each time a step changes something.
        lock_probe: RefCell<Option<PathBuf>>,
        locked_at: RefCell<Vec<bool>>,
        /// The socket of a stand-in service: repositories are released through the real client.
        service: Option<PathBuf>,
    }

    impl Fake {
        fn probe(&self) {
            if let Some(home) = self.lock_probe.borrow().as_ref() {
                self.locked_at
                    .borrow_mut()
                    .push(crate::setup::manifest::is_locked(home));
            }
        }
    }

    impl Services for Fake {
        fn answers(&self) -> bool {
            self.answering.get()
        }
        fn manual_running(&self) -> bool {
            false
        }
        fn stop_manual(&self) -> Result<(), String> {
            Ok(())
        }
        fn agent_runs(&self, _: &Path) -> bool {
            false
        }
        fn install_agent(&self, _: &Path) -> Result<(), String> {
            Ok(())
        }
        fn start_plain(&self, _: &Path) -> Result<(), String> {
            Ok(())
        }
        fn app_login_installed(&self, _: &Path) -> bool {
            false
        }
        fn install_app_login(&self, _: &Path) -> Result<(), String> {
            Ok(())
        }
        fn uninstall_agent(&self) -> Result<(), String> {
            self.probe();
            self.calls.borrow_mut().push("uninstall_agent".into());
            if self.fail_agent.get() {
                return Err("launchd said no".into());
            }
            Ok(())
        }
        fn stop_service(&self) -> Result<(), String> {
            self.probe();
            self.calls.borrow_mut().push("stop_service".into());
            self.answering.set(false);
            Ok(())
        }
        fn uninstall_app_login(&self) -> Result<(), String> {
            self.calls.borrow_mut().push("uninstall_app_login".into());
            Ok(())
        }
        fn quit_app(&self, app: &Path) -> Result<(), String> {
            self.probe();
            self.calls
                .borrow_mut()
                .push(format!("quit_app {}", app.display()));
            Ok(())
        }
    }

    impl Purger for Fake {
        fn enrolled(&self) -> Option<Value> {
            self.enrolled.clone()
        }
        fn release_purge(&self, repo: &Path) -> Result<bool, String> {
            if let Some(socket) = &self.service {
                let client = &crate::client::Client::new(socket.clone());
                return RealPurger { client }.release_purge(repo);
            }
            let name = repo.display().to_string();
            if self.refuse.borrow().contains(&name) {
                return Err("unfinished operations are still in it".into());
            }
            self.calls
                .borrow_mut()
                .push(format!("release_purge {name}"));
            Ok(true)
        }
    }

    /// A scratch home with setup's files placed and recorded.
    fn placed(home: &Path) -> Manifest {
        let mut m = Manifest::new("1.0.0", UNIX_EPOCH);
        for (rel, body) in [
            (".tadpole/bin/tadpole", "tadpole"),
            (".tadpole/bin/tadpoled", "tadpoled"),
            (".tadpole/shimbin/git", "shim"),
            (".tadpole/shimbin/git-shim.conf", "real_git = /x"),
        ] {
            let p = home.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, body).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
            m.files.push(FileEntry {
                path: p.display().to_string(),
                sha256: sha256::hex(body.as_bytes()),
            });
        }
        m.save(&home.join(".tadpole/install.json")).unwrap();
        m
    }

    fn go(
        home: &Path,
        fake: &Fake,
        opts: Options,
        interactive: bool,
        ask: &mut dyn FnMut(&str) -> Result<bool, CliError>,
    ) -> Output {
        let env = Env {
            home: home.to_path_buf(),
            services: fake,
            purger: fake,
        };
        run(&env, opts, interactive, ask).unwrap()
    }

    fn uninstall_yes(home: &Path, fake: &Fake) -> Output {
        go(home, fake, yes(), false, &mut |q| panic!("asked: {q}"))
    }

    fn yes() -> Options {
        Options {
            yes: true,
            ..Options::default()
        }
    }

    #[test]
    fn a_record_a_rollback_left_in_the_older_layout_uninstalls_from_the_newer_version() {
        use crate::setup::manifest::records::{Line, Origin};
        use crate::setup::path_line::Shell;
        // #871: after rollback and an update again, the carrier is this version's record, not
        // an unknown program: uninstall reads it and leaves lines it did not write.
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let mut m = placed(h);
        let fish = Shell::Fish.file(h);
        fs::create_dir_all(fish.parent().unwrap()).unwrap();
        fs::write(&fish, format!("{}\n", Shell::Fish.line())).unwrap();
        let zsh = h.join(".zprofile");
        fs::write(&zsh, format!("# mine\n{}\n", Shell::Zsh.line())).unwrap();
        m.path_line = Some(crate::setup::manifest::PathLine {
            file: fish.display().to_string(),
            line: Shell::Fish.line().into(),
            created: false,
            by_launchers: false,
            added_newline: None,
        });
        let mut records = m.shell_records();
        records.lines.insert(
            zsh.display().to_string(),
            Line {
                shell: Some(Shell::Zsh),
                line: Shell::Zsh.line().into(),
                created: false,
                setup: true,
                origin: Origin::External,
                placement: None,
            },
        );
        m.path_line = None;
        m.records = Some(records);
        m.project_v1().unwrap();
        assert!(m.carried());
        let path = h.join(".tadpole/install.json");
        m.save(&path).unwrap();
        let (fish_before, zsh_before) = (fs::read(&fish).unwrap(), fs::read(&zsh).unwrap());
        let fake = Fake::default();
        let dry = go(
            h,
            &fake,
            Options {
                dry_run: true,
                yes: false,
                purge: false,
            },
            false,
            &mut |_| panic!(),
        );
        assert_eq!(dry.code, exit::OK, "{}", dry.text);
        assert!(dry.text.contains(".zprofile"), "{}", dry.text);
        assert!(!dry.text.contains("newer Tadpole"), "{}", dry.text);
        let out = go(h, &fake, yes(), false, &mut |_| panic!());
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert!(!path.exists());
        assert_eq!(fs::read(&fish).unwrap(), fish_before);
        assert_eq!(fs::read(&zsh).unwrap(), zsh_before);
    }

    #[test]
    fn pending_shell_records_block_uninstall_before_any_removal() {
        let home = tempfile::tempdir().unwrap();
        let mut m = placed(home.path());
        let mut records = m.shell_records();
        records.pending = Some(json!({"unknown": "future operation"}));
        m.records = Some(records);
        let path = home.path().join(".tadpole/install.json");
        m.save(&path).unwrap();
        let before = fs::read(&path).unwrap();
        let fake = Fake::default();
        let out = go(home.path(), &fake, yes(), false, &mut |_| panic!());
        assert_eq!(out.code, exit::REFUSED, "{}", out.text);
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(fake.calls.borrow().is_empty());
        assert!(home.path().join(".tadpole/shimbin/git").is_file());
    }

    #[test]
    fn agents_are_removed_the_service_stopped_and_the_app_asked_to_quit_in_the_right_order() {
        let home = tempfile::tempdir().unwrap();
        let mut m = placed(home.path());
        m.agents.push(AgentEntry {
            label: APP_LABEL.into(),
            plist: "a".into(),
        });
        m.agents.push(AgentEntry {
            label: SERVICE_LABEL.into(),
            plist: "b".into(),
        });
        m.app_path = Some("/Applications/Tadpole.app".into());
        m.save(&home.path().join(".tadpole/install.json")).unwrap();
        let fake = Fake::default();
        fake.answering.set(true);
        let out = uninstall_yes(home.path(), &fake);
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert_eq!(
            *fake.calls.borrow(),
            [
                "uninstall_app_login",
                "quit_app /Applications/Tadpole.app",
                "uninstall_agent",
                "stop_service"
            ]
        );
        assert!(!home.path().join(".tadpole").exists());
    }

    #[test]
    fn a_login_agent_setup_did_not_install_is_never_removed() {
        let home = tempfile::tempdir().unwrap();
        placed(home.path()); // no agents recorded
        let fake = Fake::default();
        let out = uninstall_yes(home.path(), &fake);
        assert_eq!(out.code, exit::OK);
        assert!(fake.calls.borrow().is_empty(), "{:?}", fake.calls.borrow());
    }

    #[test]
    fn a_failure_stops_the_run_keeps_the_record_and_a_second_run_finishes() {
        let home = tempfile::tempdir().unwrap();
        let mut m = placed(home.path());
        m.agents.push(AgentEntry {
            label: SERVICE_LABEL.into(),
            plist: "b".into(),
        });
        m.save(&home.path().join(".tadpole/install.json")).unwrap();
        let fake = Fake::default();
        fake.fail_agent.set(true);
        let out = uninstall_yes(home.path(), &fake);
        assert_eq!(out.code, exit::FAILURE, "{}", out.text);
        assert!(
            out.text.contains("STOPPED at step 1") && out.text.contains("launchd said no"),
            "{}",
            out.text
        );
        // Nothing after the failed step ran, and the record is still there.
        assert!(home.path().join(".tadpole/bin/tadpole").exists());
        assert!(home.path().join(".tadpole/install.json").exists());
        // Next time it works.
        fake.fail_agent.set(false);
        let out = uninstall_yes(home.path(), &fake);
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert!(!home.path().join(".tadpole").exists());
    }

    #[test]
    fn a_half_finished_uninstall_is_continued_from_the_record() {
        let home = tempfile::tempdir().unwrap();
        placed(home.path());
        // A first run got as far as removing the shim files (and updating the record).
        let mut m = Manifest::load(&home.path().join(".tadpole/install.json"))
            .unwrap()
            .unwrap();
        for name in ["git", "git-shim.conf"] {
            fs::remove_file(home.path().join(".tadpole/shimbin").join(name)).unwrap();
        }
        m.files.retain(|f| !f.path.contains("shimbin"));
        m.save(&home.path().join(".tadpole/install.json")).unwrap();
        let out = uninstall_yes(home.path(), &Fake::default());
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert!(
            !out.text.contains("shim "),
            "no shim step is planned again: {}",
            out.text
        );
        assert!(!home.path().join(".tadpole").exists());
    }

    fn purge_yes(home: &Path, fake: &Fake) -> Output {
        let opts = Options {
            purge: true,
            ..yes()
        };
        go(home, fake, opts, false, &mut |q| panic!("asked: {q}"))
    }

    /// Setup's files, its zsh line, the service's state folder and these enrolled repositories.
    fn placed_with_repos(home: &Path, repos: &[&str]) -> (PathBuf, PathBuf) {
        use crate::setup::manifest::records::{Line, Origin, Placement};
        use crate::setup::path_line::Shell;
        use std::os::unix::fs::MetadataExt;
        let mut m = placed(home);
        m.repos = repos.iter().map(|r| r.to_string()).collect();
        let zsh = home.join(".zprofile");
        fs::write(&zsh, format!("# mine\n{}\n", Shell::Zsh.line())).unwrap();
        let mut records = m.shell_records();
        records.lines.insert(
            zsh.display().to_string(),
            Line {
                shell: Some(Shell::Zsh),
                line: Shell::Zsh.line().into(),
                created: false,
                setup: true,
                origin: Origin::Tadpole,
                placement: Some(Placement {
                    target: zsh.canonicalize().unwrap().display().to_string(),
                    device: 1,
                    inode: fs::metadata(&zsh).unwrap().ino(),
                    separator: false,
                    before: "ab".repeat(32),
                    after: "cd".repeat(32),
                }),
            },
        );
        m.records = Some(records);
        m.save(&home.join(".tadpole/install.json")).unwrap();
        let support = home.join("Library/Application Support/Tadpole");
        fs::create_dir_all(&support).unwrap();
        fs::write(support.join("registry.db"), "x").unwrap();
        (zsh, support)
    }

    /// #1041: the state folders and the record are what a retry needs, so a repository that
    /// cannot be released stops the run while all of them, and the service, are still there.
    #[test]
    fn purge_stops_before_anything_else_goes_when_a_repository_refuses_and_can_be_run_again() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let (zsh, support) = placed_with_repos(h, &["/r/one", "/r/two"]);
        let line = fs::read(&zsh).unwrap();
        let fake = Fake::default();
        fake.answering.set(true);
        fake.refuse.borrow_mut().push("/r/two".into());

        let out = purge_yes(h, &fake);
        assert_eq!(out.code, exit::FAILURE, "{}", out.text);
        assert_eq!(out.json["outcome"], "stopped", "{}", out.text);
        assert!(!out.text.contains("Tadpole is uninstalled"), "{}", out.text);
        for said in [
            "/r/two: unfinished operations are still in it",
            "`tadpole uninstall --purge` again",
            "without `--purge`",
        ] {
            assert!(out.text.contains(said), "{said}: {}", out.text);
        }
        assert_eq!(
            *fake.calls.borrow(),
            ["release_purge /r/one"],
            "the service was not stopped"
        );
        assert!(support.join("registry.db").exists());
        assert!(h.join(".tadpole/shimbin/git").exists());
        assert_eq!(fs::read(&zsh).unwrap(), line, "the PATH line stays too");
        let left = Manifest::load(&h.join(".tadpole/install.json"))
            .unwrap()
            .unwrap();
        assert_eq!(
            left.repos,
            ["/r/two"],
            "the released one is not tried again"
        );

        fake.refuse.borrow_mut().clear();
        fake.calls.borrow_mut().clear();
        let out = purge_yes(h, &fake);
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert_eq!(fake.calls.borrow()[0], "release_purge /r/two");
        assert!(!support.exists() && !h.join(".tadpole").exists());
        assert_eq!(fs::read_to_string(&zsh).unwrap(), "# mine\n");
    }

    /// A repository that is gone could never be released, so stopping for it would stop every
    /// run. It may also have been moved, with Tadpole's folder in it, so nothing says it is
    /// clean. One on a disk that is not connected is still there.
    #[test]
    fn purge_goes_on_only_past_a_repository_that_is_gone() {
        for (rel, said) in [
            ("gone", Some("no repository was found at")),
            // The folder is still there, without a repository in it.
            ("emptied", Some("no repository was found at")),
            ("/Volumes/no such disk/repo", None),
            ("refused", None),
            ("refused-bare", None),
        ] {
            let home = tempfile::tempdir().unwrap();
            let h = home.path();
            let root = h.join(rel);
            let git = if rel == "refused-bare" {
                root.clone()
            } else {
                root.join(".git")
            };
            if rel == "emptied" {
                fs::create_dir(&root).unwrap();
            }
            if rel.starts_with("re") {
                fs::create_dir_all(git.join("objects")).unwrap();
                fs::create_dir_all(git.join("refs")).unwrap();
                fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
            }
            if rel.starts_with("refused") {
                fs::create_dir_all(git.join("tadpole")).unwrap();
            }
            let repo = root.display().to_string();
            let (_, support) = placed_with_repos(h, &[&repo]);
            let fake = Fake::default();
            fake.refuse.borrow_mut().push(repo.clone());
            let out = purge_yes(h, &fake);
            let want = if said.is_some() {
                exit::OK
            } else {
                exit::FAILURE
            };
            assert_eq!(out.code, want, "{rel}: {}", out.text);
            assert_eq!(support.exists(), said.is_none(), "{rel}");
            let line = format!("{} {repo}", said.unwrap_or("not running):"));
            assert!(out.text.contains(&line), "{rel}: {}", out.text);
        }
    }

    /// The service answers for the repository around a path it does not know, so asking about
    /// one that is gone could release another one.
    #[test]
    fn purge_never_asks_the_service_to_release_a_repository_that_is_gone() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let outer = h.join("outer").display().to_string();
        let gone = h.join("outer/gone").display().to_string();
        fs::create_dir_all(h.join("outer/.git")).unwrap();
        fs::create_dir(&gone).unwrap();
        placed_with_repos(h, &[&gone]);
        let fake = Fake {
            enrolled: Some(json!({"repos": [{"id": "repo_a", "primary_path": outer}]})),
            ..Fake::default()
        };
        let out = purge_yes(h, &fake);
        assert_eq!(out.code, exit::OK, "{}", out.text);
        let said = format!("{outer} is outside the setup record");
        assert!(out.text.contains(&said), "{}", out.text);
        let calls = fake.calls.borrow();
        assert!(!calls.iter().any(|c| c.starts_with("release")), "{calls:?}");
    }

    fn git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .env("HOME", dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
    }

    /// A repository at `at` with Tadpole's folder in it.
    fn enrolled_repo(at: &Path) {
        fs::create_dir_all(at).unwrap();
        git(at, &["init", "-q"]);
        git(at, &["commit", "-q", "--allow-empty", "-m", "one"]);
        fs::create_dir(at.join(".git/tadpole")).unwrap();
    }

    /// A service that lists `repos` (id, primary checkout) and answers `repos.remove` with
    /// `refusal`, or by releasing. Gives its socket and the ids it was asked to release.
    fn service(
        dir: &Path,
        repos: &[(&str, &Path)],
        refusal: Option<&'static str>,
    ) -> (PathBuf, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{BufRead, BufReader, Write};
        let list: Vec<Value> = repos
            .iter()
            .map(|(id, at)| {
                let at = at.canonicalize().unwrap();
                json!({"id": id, "display_name": id, "primary_path": at, "common_dir": at.join(".git")})
            })
            .collect();
        let socket = dir.join("s.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                let Ok(call) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                let mut reply = json!({"id": call["id"], "result": {"repos": list}});
                if call["method"] == "repos.remove" {
                    let id = call["params"]["repo_id"].as_str().unwrap();
                    log.lock().unwrap().push(id.to_string());
                    reply["result"] = json!({"released_worktrees": 0});
                    if let Some(why) = refusal {
                        reply = json!({"id": call["id"], "error": {"message": why}});
                    }
                }
                let _ = writeln!(stream, "{reply}");
            }
        });
        (socket, asked)
    }

    /// The repository around a recorded path is another one: its state is not ours to remove.
    #[test]
    fn purge_releases_the_recorded_repository_and_never_the_one_around_it() {
        type Setup = fn(&Path, &Path);
        let cases: [(&str, Setup, &[&str], &str); 4] = [
            (
                "a linked worktree of another repository",
                |root, inner| {
                    enrolled_repo(&root.join("b"));
                    let to = inner.to_str().unwrap();
                    git(&root.join("b"), &["worktree", "add", "-q", "--detach", to]);
                },
                &["repo_b"],
                "released 1",
            ),
            (
                "released before",
                |_, inner| {
                    enrolled_repo(inner);
                    fs::remove_dir(inner.join(".git/tadpole")).unwrap();
                },
                &[],
                "nothing of Tadpole's was left in",
            ),
            (
                "released before, with the folder left",
                |_, inner| enrolled_repo(inner),
                &[],
                "released 1",
            ),
            (
                "deleted with the folder it was in",
                |_, _| {},
                &[],
                "no repository was found at",
            ),
        ];
        for (what, setup, want, said) in cases {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            let (a, inner) = (root.join("a"), root.join("a/x/inner"));
            enrolled_repo(&a);
            setup(&root, &inner);
            let mut listed = vec![("repo_a", a.as_path())];
            let b = root.join("b");
            if b.exists() {
                listed.push(("repo_b", b.as_path()));
            }
            let (socket, asked) = service(&root, &listed, None);
            let home = tempfile::tempdir().unwrap();
            placed_with_repos(home.path(), &[inner.to_str().unwrap()]);
            let fake = Fake {
                service: Some(socket),
                ..Fake::default()
            };
            let out = purge_yes(home.path(), &fake);
            assert_eq!(*asked.lock().unwrap(), want, "{what}: {}", out.text);
            assert_eq!(out.code, exit::OK, "{what}: {}", out.text);
            assert!(out.text.contains(said), "{what}: {}", out.text);
            assert!(a.join(".git/tadpole").is_dir(), "{what}");
            for released in [b.join(".git/tadpole"), inner.join(".git/tadpole")] {
                assert!(!released.exists(), "{what}");
            }
        }
    }

    /// No Tadpole folder does not mean released: the service still has the repository.
    #[test]
    fn a_refused_release_stops_purge_when_the_state_folder_is_missing_too() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("r");
        enrolled_repo(&repo);
        fs::remove_dir(repo.join(".git/tadpole")).unwrap();
        let (socket, asked) = service(tmp.path(), &[("repo_a", &repo)], Some("It is busy."));
        let home = tempfile::tempdir().unwrap();
        let (_, support) = placed_with_repos(home.path(), &[repo.to_str().unwrap()]);
        let fake = Fake {
            service: Some(socket),
            ..Fake::default()
        };
        let out = purge_yes(home.path(), &fake);
        assert_eq!(*asked.lock().unwrap(), ["repo_a"], "{}", out.text);
        assert_eq!(out.code, exit::FAILURE, "{}", out.text);
        assert!(out.text.contains("It is busy."), "{}", out.text);
        assert!(support.exists());
        assert!(home.path().join(".tadpole/install.json").exists());
    }

    /// What is told only once must be told by the run that stops, and by the one that ends.
    #[test]
    fn a_stopped_purge_still_names_the_repositories_it_did_not_find() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let moved = h.join("moved").display().to_string();
        placed_with_repos(h, &[&moved, "/r/two"]);
        let fake = Fake::default();
        fake.refuse.borrow_mut().push("/r/two".into());
        let said = format!("no repository was found at {moved} (if you moved it");
        for code in [exit::FAILURE, exit::OK] {
            let out = purge_yes(h, &fake);
            assert_eq!(out.code, code, "{}", out.text);
            assert!(out.text.contains(&said), "{}", out.text);
            assert!(out.json.to_string().contains(&said), "{}", out.json);
            fake.refuse.borrow_mut().clear();
        }
    }

    #[test]
    fn a_missing_repository_is_gone_unless_its_disk_may_be_away() {
        let tmp = tempfile::tempdir().unwrap();
        let h = tmp.path();
        std::os::unix::fs::symlink("/Volumes/no such disk", h.join("link")).unwrap();
        for (path, want) in [
            (h.join("repo"), true),
            (h.join("batch/of/repos/repo"), true),
            (h.join("link/repo"), false),
            ("/Volumes/no such disk/code/repo".into(), false),
            ("/no such mount/repo".into(), false),
        ] {
            assert_eq!(gone(&path), want, "{path:?}");
        }
    }

    #[test]
    fn a_release_that_left_the_state_folder_gives_that_as_the_reason() {
        let left = "The repository is released, but /r/.git/tadpole was NOT removed: denied";
        let text =
            format!("Released r: Tadpole no longer manages it.\nNothing was deleted.\n{left}");
        let out = Output {
            json: json!({}),
            text,
            code: exit::FAILURE,
        };
        assert_eq!(release_outcome(Ok(out)), Err(left.to_string()));
    }

    #[test]
    fn without_purge_no_repository_is_released() {
        let home = tempfile::tempdir().unwrap();
        let (_, support) = placed_with_repos(home.path(), &["/r/one"]);
        let fake = Fake::default();
        fake.refuse.borrow_mut().push("/r/one".into());
        let out = uninstall_yes(home.path(), &fake);
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert!(fake.calls.borrow().is_empty());
        assert!(support.exists());
    }

    #[test]
    fn purge_asks_a_second_question_that_names_the_folders_and_a_no_removes_nothing() {
        let home = tempfile::tempdir().unwrap();
        placed(home.path());
        let support = home.path().join("Library/Application Support/Tadpole");
        fs::create_dir_all(&support).unwrap();
        let mut questions = Vec::new();
        let out = go(
            home.path(),
            &Fake::default(),
            Options {
                purge: true,
                ..Options::default()
            },
            true,
            &mut |q| {
                questions.push(q.to_string());
                Ok(questions.len() == 1) // yes to the first, no to the second
            },
        );
        assert_eq!(out.code, exit::OK);
        assert_eq!(questions.len(), 2, "{questions:?}");
        assert!(
            questions[1].contains("Application Support/Tadpole")
                && questions[1].contains("Logs/Tadpole"),
            "{}",
            questions[1]
        );
        assert!(
            support.exists() && home.path().join(".tadpole/install.json").exists(),
            "a no to the second question changes nothing"
        );
        assert!(out.text.contains("Nothing was changed"));
    }

    #[test]
    fn the_path_line_is_removed_only_if_it_is_still_exactly_the_line() {
        let home = tempfile::tempdir().unwrap();
        let mut m = placed(home.path());
        let rc = home.path().join(".zprofile");
        let line = "export PATH=\"$HOME/.tadpole/shimbin:$PATH\" # added by Tadpole";
        fs::write(&rc, format!("# mine\n{line}\nalias g=git\n")).unwrap();
        m.appended = true;
        m.path_line = Some(PathLine {
            file: rc.display().to_string(),
            line: line.into(),
            created: false,
            by_launchers: false,
            added_newline: None,
        });
        m.save(&home.path().join(".tadpole/install.json")).unwrap();
        uninstall_yes(home.path(), &Fake::default());
        assert_eq!(fs::read_to_string(&rc).unwrap(), "# mine\nalias g=git\n");
    }

    #[test]
    fn the_programs_that_rely_on_the_line_are_named_before_it_goes() {
        let home = tempfile::tempdir().unwrap();
        let mut m = placed(home.path());
        let rc = home.path().join(".zprofile");
        let line = "export PATH=\"$HOME/.tadpole/shimbin:$PATH\" # added by Tadpole";
        fs::write(&rc, format!("{line}\n")).unwrap();
        m.path_line = Some(PathLine {
            file: rc.display().to_string(),
            line: line.into(),
            created: false,
            by_launchers: true,
            added_newline: None,
        });
        m.launchers.insert(
            "claude_desktop".into(),
            crate::setup::manifest::LauncherRecord {
                mechanism: "path_line".into(),
                file: rc.display().to_string(),
                line: line.into(),
                set_up_at: "2027-01-15T08:00:00Z".into(),
                relaunch_required: false,
            },
        );
        m.save(&home.path().join(".tadpole/install.json")).unwrap();
        let dry = Options {
            dry_run: true,
            ..yes()
        };
        let out = go(home.path(), &Fake::default(), dry, false, &mut |q| {
            panic!("asked: {q}")
        });
        assert!(
            out.text
                .contains("These programs rely on it: Claude (desktop)."),
            "{}",
            out.text
        );
        // #596: never "keeps working until restarted": an open app may hold the shim's path.
        assert!(
            !out.text.contains("once they are restarted"),
            "{}",
            out.text
        );
        assert!(
            out.text
                .contains("If Claude (desktop) is open, quit and reopen it after this"),
            "{}",
            out.text
        );
        uninstall_yes(home.path(), &Fake::default());
        assert_eq!(fs::read_to_string(&rc).unwrap(), "");
    }

    /// Write a service agent file at the known path, running `program`, carrying our owner line
    /// or not.
    fn agent_file(home: &Path, program: &Path, ours: bool) -> PathBuf {
        let plist = home
            .join("Library/LaunchAgents")
            .join(format!("{SERVICE_LABEL}.plist"));
        fs::create_dir_all(plist.parent().unwrap()).unwrap();
        let mut text = crate::launchd::service_plist(
            program,
            Path::new("/s.sock"),
            Path::new("/r.db"),
            Path::new("/l.log"),
        );
        if !ours {
            text = text.replace(crate::launchd::OWNER_MARK, "someone else's");
        }
        fs::write(&plist, text).unwrap();
        plist
    }

    #[test]
    fn a_service_agent_left_out_of_the_record_is_removed_only_when_it_runs_the_program_setup_placed(
    ) {
        // #518: setup writes the agent file before launchd loads it; a failed load leaves the
        // file but no record. Uninstall removes it only when it is ours and runs exactly the
        // ~/.tadpole/bin/tadpoled that setup placed (and that this uninstall deletes).
        let home = tempfile::tempdir().unwrap();
        placed(home.path()); // no agents recorded
        let daemon = home.path().join(".tadpole/bin/tadpoled");
        agent_file(home.path(), &daemon, true);
        let fake = Fake::default();
        let out = uninstall_yes(home.path(), &fake);
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert_eq!(*fake.calls.borrow(), ["uninstall_agent"], "{}", out.text);

        // Not ours, another program, or a program setup did not place: left alone.
        for case in ["not ours", "another program", "not placed by setup"] {
            let home = tempfile::tempdir().unwrap();
            let mut m = placed(home.path());
            let daemon = home.path().join(".tadpole/bin/tadpoled");
            match case {
                "not ours" => {
                    agent_file(home.path(), &daemon, false);
                }
                "another program" => {
                    agent_file(home.path(), Path::new("/opt/tadpole/tadpoled"), true);
                }
                _ => {
                    agent_file(home.path(), &daemon, true);
                    let key = daemon.display().to_string();
                    m.files.retain(|f| f.path != key);
                    m.save(&home.path().join(".tadpole/install.json")).unwrap();
                }
            }
            let fake = Fake::default();
            let out = uninstall_yes(home.path(), &fake);
            assert_eq!(out.code, exit::OK, "{case}: {}", out.text);
            assert!(
                fake.calls.borrow().is_empty(),
                "{case}: {:?}",
                fake.calls.borrow()
            );
        }
    }

    #[test]
    fn the_app_is_asked_to_quit_even_when_setup_installed_no_login_agent() {
        // Review of #424: declining app-at-login leaves no agent, but the app still runs.
        let home = tempfile::tempdir().unwrap();
        let mut m = placed(home.path());
        m.app_path = Some("/Applications/Tadpole.app".into());
        m.save(&home.path().join(".tadpole/install.json")).unwrap();
        let fake = Fake::default();
        let out = uninstall_yes(home.path(), &fake);
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert_eq!(
            *fake.calls.borrow(),
            ["quit_app /Applications/Tadpole.app"],
            "no agent was installed, so none is removed"
        );
    }

    #[test]
    fn a_failed_purge_keeps_the_record_so_a_retry_finishes_the_job() {
        let home = tempfile::tempdir().unwrap();
        placed(home.path());
        let support = home.path().join("Library/Application Support/Tadpole");
        fs::create_dir_all(&support).unwrap();
        fs::write(support.join("registry.db"), "x").unwrap();
        // A folder that cannot be emptied: its parent is not writable.
        fs::set_permissions(&support, fs::Permissions::from_mode(0o500)).unwrap();
        let purge = Options {
            purge: true,
            yes: true,
            ..Options::default()
        };
        let out = go(home.path(), &Fake::default(), purge, false, &mut |q| {
            panic!("asked: {q}")
        });
        fs::set_permissions(&support, fs::Permissions::from_mode(0o700)).unwrap();
        if out.code == exit::OK {
            return; // running as a user who ignores modes (root): nothing to prove
        }
        assert_eq!(out.code, exit::FAILURE, "{}", out.text);
        assert!(
            home.path().join(".tadpole/install.json").exists(),
            "the record stays until the purge is done"
        );
        // Fixed, the same command finishes it (it does not say there is nothing to do).
        let out = go(home.path(), &Fake::default(), purge, false, &mut |q| {
            panic!("asked: {q}")
        });
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert!(!support.exists() && !home.path().join(".tadpole").exists());
    }

    #[test]
    fn a_release_that_could_not_remove_the_state_folder_is_a_failure_not_a_success() {
        let ok = Output::ok(json!({}), "released".into());
        assert_eq!(release_outcome(Ok(ok)), Ok(()));
        let failed = Output {
            json: json!({"purge_error": "permission denied"}),
            text: "Released acme, but could not remove its state folder: permission denied".into(),
            code: exit::FAILURE,
        };
        let err = release_outcome(Ok(failed)).unwrap_err();
        assert!(err.contains("permission denied"), "{err}");
        assert!(release_outcome(Err(CliError::Local("nope".into()))).is_err());
    }

    #[test]
    fn both_modes_of_leaves_name_the_apps_preferences_and_update_caches() {
        let home = tempfile::tempdir().unwrap();
        for purge in [false, true] {
            let text = leaves(home.path(), purge).join("\n");
            for path in [
                "~/Library/Preferences/io.github.dills122.tadpole.plist",
                "~/Library/Caches",
                "~/Library/HTTPStorages",
            ] {
                assert!(text.contains(path), "purge={purge}: {path}\n{text}");
            }
        }
    }

    #[test]
    fn the_previous_version_an_upgrade_kept_goes_with_the_install() {
        let home = tempfile::tempdir().unwrap();
        placed(home.path());
        let prev = home.path().join(".tadpole/previous/0.9.0/bin");
        fs::create_dir_all(&prev).unwrap();
        fs::write(prev.join("tadpole"), "old").unwrap();
        let out = uninstall_yes(home.path(), &Fake::default());
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert!(!home.path().join(".tadpole").exists(), "{}", out.text);
    }

    #[test]
    fn the_hold_a_rollback_wrote_goes_with_the_install() {
        let home = tempfile::tempdir().unwrap();
        placed(home.path());
        fs::write(
            home.path()
                .join(".tadpole")
                .join(crate::setup::upgrade::HOLD_FILE),
            "{\"schema\": 1}\n",
        )
        .unwrap();
        let out = uninstall_yes(home.path(), &Fake::default());
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert!(!home.path().join(".tadpole").exists(), "{}", out.text);
    }

    #[test]
    fn removing_the_shim_tells_open_bash_terminals_to_forget_it() {
        // Audit C F9 [measured]: an open bash keeps the hashed shim path and `git`
        // then fails with 127 until `hash -r`.
        let home = tempfile::tempdir().unwrap();
        placed(home.path());
        let out = uninstall_yes(home.path(), &Fake::default());
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert!(out.text.contains("hash -r"), "{}", out.text);
        assert!(out.text.contains("open a new terminal"), "{}", out.text);
        assert_eq!(out.json["note"], json!(SHIM_GONE_NOTE));

        // No shim was placed: no such note.
        let home = tempfile::tempdir().unwrap();
        let mut m = placed(home.path());
        m.files.retain(|f| !f.path.contains("shimbin"));
        m.save(&home.path().join(".tadpole/install.json")).unwrap();
        let out = uninstall_yes(home.path(), &Fake::default());
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert!(!out.text.contains("hash -r"), "{}", out.text);
        assert!(out.json.get("note").is_none(), "{}", out.json);
    }

    #[test]
    fn a_run_that_stops_after_removing_the_shim_still_says_how_to_forget_it() {
        let home = tempfile::tempdir().unwrap();
        placed(home.path());
        // The binaries step comes after the shim step; a read-only folder fails it.
        let bin = home.path().join(".tadpole/bin");
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o555)).unwrap();
        if fs::write(bin.join("probe"), "").is_ok() {
            return; // root writes into a read-only folder
        }
        let out = uninstall_yes(home.path(), &Fake::default());
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(out.code, exit::FAILURE, "{}", out.text);
        assert!(out.text.contains("STOPPED"), "{}", out.text);
        assert!(out.text.contains("hash -r"), "{}", out.text);
        assert_eq!(out.json["note"], json!(SHIM_GONE_NOTE));

        // A dry run removes nothing and says nothing about it.
        let home = tempfile::tempdir().unwrap();
        placed(home.path());
        let dry = go(
            home.path(),
            &Fake::default(),
            Options {
                dry_run: true,
                ..Options::default()
            },
            false,
            &mut |q| panic!("asked: {q}"),
        );
        assert!(!dry.text.contains("hash -r"), "{}", dry.text);
    }

    // ---- the record lock (#581 item 1, audit G2) ---------------------------------------------

    const ZLINE: &str =
        "export PATH=\"$HOME/.tadpole/shimbin:$HOME/.tadpole/bin:$PATH\" # added by Tadpole";

    /// What `tadpole launchers setup claude_desktop --add-path-line` writes, record first, then
    /// the line (`launchers/wire.rs`), done here by hand so the test controls the moment.
    fn launchers_setup_by_hand(home: &Path) {
        let path = home.join(".tadpole/install.json");
        let rc = home.join(".zprofile");
        let mut m = Manifest::load(&path).unwrap().unwrap();
        m.path_line = Some(PathLine {
            file: rc.display().to_string(),
            line: ZLINE.into(),
            created: true,
            by_launchers: true,
            added_newline: None,
        });
        m.launchers.insert(
            "claude_desktop".into(),
            crate::setup::manifest::LauncherRecord {
                mechanism: "path_line".into(),
                file: rc.display().to_string(),
                line: ZLINE.into(),
                set_up_at: "2027-01-15T08:00:00Z".into(),
                relaunch_required: false,
            },
        );
        m.save(&path).unwrap();
        fs::write(&rc, format!("{ZLINE}\n")).unwrap();
    }

    fn assert_untouched_with_the_new_record(home: &Path, out: &Output) {
        assert_eq!(out.code, exit::FAILURE, "{}", out.text);
        assert_eq!(out.json["outcome"], "stopped", "{}", out.json);
        assert_eq!(out.json["changed"], false, "{}", out.json);
        assert!(out.text.contains("Nothing was changed"), "{}", out.text);
        // Nothing of setup's went, and the launchers record and its line are both still there:
        // never a line that no record owns.
        assert!(home.join(".tadpole/shimbin/git").exists());
        assert!(home.join(".tadpole/bin/tadpole").exists());
        let m = Manifest::load(&home.join(".tadpole/install.json"))
            .unwrap()
            .expect("the record is kept");
        assert!(m.launchers.contains_key("claude_desktop"), "{m:?}");
        assert!(m.path_line.is_some(), "{m:?}");
        assert_eq!(
            fs::read_to_string(home.join(".zprofile")).unwrap(),
            format!("{ZLINE}\n")
        );
    }

    #[test]
    fn a_launchers_setup_while_uninstall_asks_stops_the_uninstall_and_loses_no_record() {
        let home = tempfile::tempdir().unwrap();
        placed(home.path());
        let h = home.path().to_path_buf();
        let out = go(
            home.path(),
            &Fake::default(),
            Options::default(),
            true,
            &mut |_| {
                launchers_setup_by_hand(&h);
                Ok(true)
            },
        );
        assert!(out.text.contains("changed after"), "{}", out.text);
        assert_untouched_with_the_new_record(home.path(), &out);
    }

    #[test]
    fn uninstall_waits_for_a_launchers_change_under_way_and_then_stops_on_its_record() {
        // Two threads: one holds the record lock the way `launchers setup` does while it
        // writes; uninstall is answered during that, so it has to wait for the lock, then see
        // the new record and stop. If the other change took longer than the bounded wait,
        // uninstall stops without the lock instead; either way it changes nothing.
        let home = tempfile::tempdir().unwrap();
        placed(home.path());
        let h = home.path().to_path_buf();
        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let other = std::thread::spawn(move || {
            let held = crate::setup::manifest::lock(&h).unwrap();
            locked_tx.send(()).unwrap();
            go_rx.recv().unwrap();
            // Uninstall has its answer now; it either waits for this lock or has not reached it
            // yet. Both orders end the same: it reads the new record under the lock and stops.
            launchers_setup_by_hand(&h);
            drop(held);
        });
        locked_rx.recv().unwrap();
        let out = go(
            home.path(),
            &Fake::default(),
            Options::default(),
            true,
            &mut |_| {
                go_tx.send(()).unwrap();
                Ok(true)
            },
        );
        other.join().unwrap();
        assert_untouched_with_the_new_record(home.path(), &out);
    }

    #[test]
    fn uninstall_holds_the_record_lock_while_it_changes_things() {
        let home = tempfile::tempdir().unwrap();
        let mut m = placed(home.path());
        m.agents.push(AgentEntry {
            label: SERVICE_LABEL.into(),
            plist: "/x".into(),
        });
        m.app_path = Some("/Applications/Tadpole.app".into());
        m.save(&home.path().join(".tadpole/install.json")).unwrap();
        let fake = Fake::default();
        fake.answering.set(true);
        *fake.lock_probe.borrow_mut() = Some(home.path().to_path_buf());
        let out = uninstall_yes(home.path(), &fake);
        assert_eq!(out.code, exit::OK, "{}", out.text);
        let seen = fake.locked_at.borrow().clone();
        assert_eq!(
            seen,
            vec![true, true, true],
            "quit_app, uninstall_agent, stop_service"
        );
    }

    #[test]
    fn a_launcher_a_newer_tadpole_wired_another_way_is_refused_in_plain_words_not_dropped() {
        // #581 item 3: a later build may add a mechanism without `file`/`line` under layout 1.
        // This build cannot undo it, so it does not remove the record that lists it.
        let home = tempfile::tempdir().unwrap();
        placed(home.path());
        let path = home.path().join(".tadpole/install.json");
        let mut doc: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        doc["launchers"] = json!({"vscode": {"mechanism": "launchctl_setenv", "set_up_at": "x"}});
        fs::write(&path, doc.to_string()).unwrap();
        let before = fs::read(&path).unwrap();
        for opts in [
            yes(),
            Options {
                dry_run: true,
                ..Options::default()
            },
        ] {
            let out = go(home.path(), &Fake::default(), opts, false, &mut |q| {
                panic!("asked: {q}")
            });
            assert_eq!(out.code, exit::REFUSED, "{}", out.text);
            assert_eq!(out.json["outcome"], "refused");
            assert!(
                out.text.contains("VS Code") && out.text.contains("newer Tadpole"),
                "{}",
                out.text
            );
            assert!(out.text.contains("Nothing was changed"), "{}", out.text);
            assert!(!out.text.contains("os error"), "{}", out.text);
        }
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(home.path().join(".tadpole/shimbin/git").exists());
    }

    /// A record with these launchers wired through the PATH line.
    fn wired(home: &Path, ids: &[&str]) {
        let mut m = Manifest::load(&home.join(".tadpole/install.json"))
            .unwrap()
            .unwrap();
        let rc = home.join(".zprofile");
        fs::write(&rc, format!("{ZLINE}\n")).unwrap();
        m.path_line = Some(PathLine {
            file: rc.display().to_string(),
            line: ZLINE.into(),
            created: true,
            by_launchers: true,
            added_newline: None,
        });
        for id in ids {
            m.launchers.insert(
                (*id).into(),
                crate::setup::manifest::LauncherRecord {
                    mechanism: "path_line".into(),
                    file: rc.display().to_string(),
                    line: ZLINE.into(),
                    set_up_at: "2027-01-15T08:00:00Z".into(),
                    relaunch_required: false,
                },
            );
        }
        m.save(&home.join(".tadpole/install.json")).unwrap();
    }

    #[test]
    fn removing_the_shim_names_the_open_apps_that_may_still_use_it_596() {
        // #596 [measured, see the PR]: VS Code finds Git once (`which git`) and then runs that
        // path; once the shim is deleted, that path fails (ENOENT) until VS Code is reopened,
        // while a fresh PATH lookup falls through to the next Git. So the words name the
        // apps wired through the line (not the terminal programs, which look Git up again and
        // are told about `hash -r`), after the shim goes.
        let home = tempfile::tempdir().unwrap();
        placed(home.path());
        wired(home.path(), &["claude_cli", "cursor", "vscode"]);
        let preview = go(
            home.path(),
            &Fake::default(),
            Options {
                dry_run: true,
                ..Options::default()
            },
            false,
            &mut |q| panic!("asked: {q}"),
        );
        assert!(
            preview
                .text
                .contains("These programs rely on it: Claude Code (terminal), Cursor, VS Code.")
                && preview
                    .text
                    .contains("If Cursor and VS Code are open, quit and reopen them after this"),
            "{}",
            preview.text
        );
        assert!(preview.json.get("reopen").is_none(), "nothing removed yet");

        let out = uninstall_yes(home.path(), &Fake::default());
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert_eq!(out.json["reopen"], json!(["Cursor", "VS Code"]));
        let note = out.json["reopen_note"].as_str().unwrap();
        assert!(
            note.starts_with("Quit and reopen Cursor and VS Code"),
            "{note}"
        );
        assert!(note.contains("until"), "{note}");
        let shim_at = out.text.find("shimbin").unwrap();
        assert!(
            out.text.rfind(note).unwrap() > shim_at,
            "said after the shim step: {}",
            out.text
        );
        // The terminal note still comes too.
        assert_eq!(out.json["note"], json!(SHIM_GONE_NOTE));

        // Only terminal programs wired: no app to reopen.
        let home = tempfile::tempdir().unwrap();
        placed(home.path());
        wired(home.path(), &["claude_cli"]);
        let out = uninstall_yes(home.path(), &Fake::default());
        assert!(out.json.get("reopen").is_none(), "{}", out.json);

        // The shim was not removed (it changed since setup placed it): no such note either.
        let home = tempfile::tempdir().unwrap();
        placed(home.path());
        wired(home.path(), &["vscode"]);
        fs::write(home.path().join(".tadpole/shimbin/git"), "changed").unwrap();
        let out = uninstall_yes(home.path(), &Fake::default());
        assert!(home.path().join(".tadpole/shimbin/git").exists());
        assert!(out.json.get("reopen").is_none(), "{}", out.json);
    }

    #[test]
    fn a_run_that_stops_after_the_line_went_keeps_no_launcher_record_of_it_g11() {
        // Audit G11: the launchers that relied on the line go with it, so a stop later in the
        // run never leaves `launchers list` saying "wired" for a line that is gone.
        for line_there in [true, false] {
            let home = tempfile::tempdir().unwrap();
            let mut m = placed(home.path());
            m.agents.push(AgentEntry {
                label: SERVICE_LABEL.into(),
                plist: "/x".into(),
            });
            m.save(&home.path().join(".tadpole/install.json")).unwrap();
            wired(home.path(), &["vscode", "claude_cli"]);
            if !line_there {
                fs::write(home.path().join(".zprofile"), "# mine\n").unwrap();
            }
            let fake = Fake::default();
            fake.fail_agent.set(true);
            let out = uninstall_yes(home.path(), &fake);
            assert_eq!(out.code, exit::FAILURE, "{}", out.text);
            let m = Manifest::load(&home.path().join(".tadpole/install.json"))
                .unwrap()
                .unwrap();
            assert!(m.path_line.is_none(), "{m:?}");
            assert!(m.launchers.is_empty(), "line there: {line_there}: {m:?}");
        }
    }

    #[test]
    fn uninstall_leaves_a_legacy_link_for_review_without_blocking_other_steps() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        placed(h);
        wired(h, &["vscode"]);
        let file = h.join(".zprofile");
        let real = h.join("actual");
        fs::rename(&file, &real).unwrap();
        std::os::unix::fs::symlink(&real, &file).unwrap();
        for dry_run in [true, false] {
            let out = go(
                h,
                &Fake::default(),
                Options { dry_run, ..yes() },
                false,
                &mut |_| panic!(),
            );
            assert_eq!(out.code, exit::OK, "{}", out.text);
            assert!(out.text.contains("manual review"));
            assert!(file.is_symlink());
            assert_eq!(fs::read_to_string(&real).unwrap(), format!("{ZLINE}\n"));
            assert_eq!(h.join(".tadpole/install.json").exists(), dry_run);
        }
    }

    #[test]
    fn uninstall_does_not_claim_a_marker_merely_noted_in_a_legacy_record() {
        let home = tempfile::tempdir().unwrap();
        let mut m = placed(home.path());
        let file = home.path().join(".bash_profile");
        let before = format!("# my choice\r\n{ZLINE}\n");
        fs::write(&file, &before).unwrap();
        m.path_line = Some(PathLine {
            file: file.display().to_string(),
            line: ZLINE.into(),
            created: false,
            by_launchers: false,
            added_newline: None,
        });
        m.save(&home.path().join(".tadpole/install.json")).unwrap();
        let out = go(
            home.path(),
            &Fake::default(),
            yes(),
            false,
            &mut |_| panic!(),
        );
        assert_eq!(out.code, exit::OK);
        assert!(out.text.contains("manual review"));
        assert_eq!(fs::read(&file).unwrap(), before.as_bytes());
    }

    #[test]
    fn an_emptied_bash_profile_that_hides_profile_is_said_and_kept_g9() {
        // Audit G9: alpha.1 always made ~/.bash_profile (#516) and recorded no `created`, so
        // uninstall cannot tell it made the file. It keeps it, and says what it does to bash.
        for (other, expect) in [
            (Some(".profile"), true),
            (Some(".bash_login"), true),
            (None, false),
        ] {
            let home = tempfile::tempdir().unwrap();
            let mut m = placed(home.path());
            let rc = home.path().join(".bash_profile");
            fs::write(&rc, format!("{ZLINE}\n")).unwrap();
            if let Some(o) = other {
                fs::write(home.path().join(o), "export A=1\n").unwrap();
            }
            // Proof of adding the line is separate from proof of creating the file.
            m.appended = true;
            m.path_line = Some(PathLine {
                file: rc.display().to_string(),
                line: ZLINE.into(),
                created: false,
                by_launchers: false,
                added_newline: None,
            });
            m.save(&home.path().join(".tadpole/install.json")).unwrap();
            let out = uninstall_yes(home.path(), &Fake::default());
            assert_eq!(out.code, exit::OK, "{}", out.text);
            assert_eq!(fs::read(&rc).unwrap(), b"", "kept, never deleted");
            let said = out.text.contains("~/.bash_profile is empty now")
                && out.text.contains(&format!(
                    "bash login shells do not read ~/{}",
                    other.unwrap_or(".profile")
                ));
            assert_eq!(said, expect, "{other:?}: {}", out.text);
        }
    }

    #[test]
    fn a_line_still_there_after_the_rewrite_is_a_failure_and_its_record_is_kept_g3() {
        // Audit G3: the read-back after the rewrite (#582) is what stops uninstall from saying
        // "removed" and dropping the record of a line that is still in the file. The fault seam
        // writes the file back unchanged, as a rewrite that did not take would leave it.
        let home = tempfile::tempdir().unwrap();
        placed(home.path());
        wired(home.path(), &["vscode"]);
        let rc = home.path().join(".zprofile");
        fs::write(&rc, format!("# mine\n{ZLINE}\n")).unwrap();
        path_line::REWRITE_KEEPS_LINE.with(|c| c.set(true));
        let out = uninstall_yes(home.path(), &Fake::default());
        path_line::REWRITE_KEEPS_LINE.with(|c| c.set(false));
        assert_eq!(out.code, exit::FAILURE, "{}", out.text);
        assert!(out.text.contains("still in"), "{}", out.text);
        let m = Manifest::load(&home.path().join(".tadpole/install.json"))
            .unwrap()
            .unwrap();
        assert!(m.path_line.is_some(), "{m:?}");
        assert!(m.launchers.contains_key("vscode"), "{m:?}");
        assert!(fs::read_to_string(&rc).unwrap().contains(ZLINE));
    }

    #[test]
    fn purge_names_each_enrollment_outside_setup_without_releasing_it() {
        let home = tempfile::tempdir().unwrap();
        let mut m = placed(home.path());
        m.repos.push("/r/setup".into());
        m.save(&home.path().join(".tadpole/install.json")).unwrap();
        let fake = Fake {
            enrolled: Some(json!({"repos":[
                {"primary_path":"/r/setup","id":"repo_a"},
                {"primary_path":"/r/user's project","id":"repo_b"},
                {"primary_path":"/r/other","id":"repo_c"}
            ]})),
            ..Fake::default()
        };
        for dry_run in [true, false] {
            let out = go(
                home.path(),
                &fake,
                Options {
                    purge: true,
                    dry_run,
                    yes: true,
                },
                false,
                &mut |q| panic!("asked: {q}"),
            );
            assert_eq!(out.code, exit::OK, "{}", out.text);
            let left = out.json["left"].as_array().unwrap();
            for (name, id) in [("/r/user's project", "repo_b"), ("/r/other", "repo_c")] {
                let cmd = format!("tadpole release --purge {id}");
                assert!(
                    out.text.contains(name) && out.text.contains(&cmd),
                    "{}",
                    out.text
                );
                assert!(left.iter().any(|l| l
                    .as_str()
                    .is_some_and(|s| s.contains(name) && s.contains(&cmd))));
            }
            assert!(!out.text.contains("release --purge repo_a"));
            if dry_run {
                assert!(fake.calls.borrow().is_empty());
            }
        }
        assert_eq!(*fake.calls.borrow(), ["release_purge /r/setup"]);
    }

    /// A scratch Git repository and a linked worktree of it. Returns the main checkout, the
    /// linked worktree path, and the root Git reports from inside the worktree, which is what
    /// setup records in `install.json` (#836).
    fn repo_with_linked_worktree(tmp: &Path) -> (PathBuf, PathBuf, String) {
        let main = tmp.join("main");
        let linked = tmp.join("linked");
        fs::create_dir_all(&main).unwrap();
        let git = |dir: &Path, args: &[&str]| -> String {
            let out = std::process::Command::new("git")
                .env("HOME", tmp)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .arg("-C")
                .arg(dir)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        git(&main, &["init", "-q"]);
        git(
            &main,
            &[
                "-c",
                "user.name=Tadpole test",
                "-c",
                "user.email=test@invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "one",
            ],
        );
        git(
            &main,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                linked.to_str().unwrap(),
            ],
        );
        let recorded = git(&linked, &["rev-parse", "--show-toplevel"]);
        (main, linked, recorded)
    }

    #[test]
    fn purge_preview_does_not_flag_a_repo_setup_enrolled_from_a_linked_worktree() {
        // #836: setup records the Git top level of the folder it enrolled, so a repository
        // enrolled from inside a linked worktree is recorded by the worktree path. The preview
        // must still recognise the enrolled repository (its primary checkout) as in the record,
        // while a repository that really is outside it is still named.
        let scratch = tempfile::tempdir().unwrap();
        let (main, _linked, recorded) = repo_with_linked_worktree(scratch.path());
        let main = main.canonicalize().unwrap();
        let home = tempfile::tempdir().unwrap();
        let mut m = placed(home.path());
        m.repos.push(recorded.clone());
        m.save(&home.path().join(".tadpole/install.json")).unwrap();
        let fake = Fake {
            enrolled: Some(json!({"repos":[
                {
                    "primary_path": main.display().to_string(),
                    "common_dir": main.join(".git").display().to_string(),
                    "id": "repo_a"
                },
                {"primary_path": "/r/outside", "id": "repo_b"}
            ]})),
            ..Fake::default()
        };
        let out = go(
            home.path(),
            &fake,
            Options {
                purge: true,
                dry_run: true,
                yes: true,
            },
            false,
            &mut |q| panic!("asked: {q}"),
        );
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert!(
            !out.text.contains("release --purge repo_a") && !out.text.contains(&recorded),
            "the linked worktree's repository is in the record: {}",
            out.text
        );
        assert!(
            out.text.contains("/r/outside is outside the setup record")
                && out.text.contains("tadpole release --purge repo_b"),
            "the control repository is still named: {}",
            out.text
        );
        assert!(fake.calls.borrow().is_empty(), "preview changes nothing");
    }

    #[test]
    fn uninstall_reports_a_failed_shell_rewrite_in_plain_words_and_keeps_the_record() {
        let home = tempfile::tempdir().unwrap();
        placed(home.path());
        wired(home.path(), &["vscode"]);
        let rc = home.path().join(".zprofile");
        let body = format!("# mine\n{ZLINE}\n");
        fs::write(&rc, &body).unwrap();
        let occupied = rc.with_extension(format!("tadpole-tmp-{}", std::process::id()));
        fs::write(&occupied, "keep").unwrap();
        let out = uninstall_yes(home.path(), &Fake::default());
        assert_eq!(out.code, exit::FAILURE, "{}", out.text);
        assert!(
            !out.text.contains("os error") && !out.json.to_string().contains("os error"),
            "{}",
            out.text
        );
        assert!(out.text.contains(".zprofile"));
        assert_eq!(fs::read_to_string(&rc).unwrap(), body);
        assert_eq!(fs::read_to_string(&occupied).unwrap(), "keep");
        assert!(Manifest::load(&home.path().join(".tadpole/install.json"))
            .unwrap()
            .unwrap()
            .path_line
            .is_some());
    }

    #[test]
    fn purge_warns_when_the_service_cannot_give_a_complete_list() {
        let home = tempfile::tempdir().unwrap();
        placed(home.path());
        for enrolled in [
            None,
            Some(json!({"repos":[{"primary_path":"/r/not safe","id":"repo_a;echo"}]})),
        ] {
            let fake = Fake {
                enrolled,
                ..Fake::default()
            };
            let dry = go(
                home.path(),
                &fake,
                Options {
                    dry_run: true,
                    purge: true,
                    ..yes()
                },
                false,
                &mut |_| unreachable!(),
            );
            assert!(
                dry.text
                    .contains("could not check all enrolled repositories"),
                "{}",
                dry.text
            );
            assert!(!dry.text.contains("repo_a;echo"));
            assert!(fake.calls.borrow().is_empty());
        }
    }
}
