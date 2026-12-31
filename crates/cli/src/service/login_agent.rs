//! `service install` and `service uninstall`: the launchd agent that runs the service at login.
//!
//! There is one agent for the account, whichever directory it serves: `install --dir` for another
//! directory replaces it, and `uninstall --dir` removes it.
//!
//! - Both commands refuse as root and on anything but macOS (`AgentEnv::guard`).
//! - Only an agent file Tadpole wrote is replaced or deleted; `launchd::read_ours` looks for its
//!   mark. Another file of that name stops both commands before they change anything.
//! - `install` refuses before it writes: when the program is missing or inside an app bundle, or
//!   when the agent is not loaded and a service already runs for this directory.
//! - `uninstall` unloads the agent before it deletes the file. If unloading fails, the file stays.
//! - Without `--daemon`, `install` takes only `~/.tadpole/bin/tadpoled`, and only when setup's
//!   record names it.

use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use serde_json::json;

use super::local;
use super::paths::{check_socket_len, resolve_dir_with, Paths};
use super::probe::{can_connect, running_pid, wait_for_socket};
use crate::commands::Output;
use crate::error::CliError;
use crate::launchd::{self, AgentEnv, SERVICE_LABEL};

fn absolute_path(p: PathBuf) -> Result<PathBuf, CliError> {
    if p.is_absolute() {
        return Ok(p);
    }
    std::env::current_dir()
        .map(|c| c.join(p))
        .map_err(|e| local(format!("cannot read the current directory: {e}")))
}

/// What stays after an uninstall, said plainly.
fn what_stays(paths: &Paths, log: &Path) -> String {
    format!(
        "These stay, because they are yours: the service's state in {} (registry, its own log), \
         the launchd log {}, the git shim and your repositories.",
        paths.dir.display(),
        log.display()
    )
}

/// The service program setup recorded, independent of which CLI copy is running.
/// Only the pinned location is eligible: app updates must not replace a launchd program.
pub(crate) fn installed_daemon(home: &Path) -> Result<PathBuf, String> {
    let record = crate::setup::manifest::Manifest::load(&home.join(".tadpole/install.json"))
        .map_err(|_| "The Tadpole install record cannot be read. Run `tadpole setup` to repair it.".to_string())?
        .ok_or_else(|| "Tadpole has no install record. Run `tadpole setup` before installing the service at login.".to_string())?;
    let pinned = home.join(".tadpole/bin/tadpoled");
    if !record
        .files
        .iter()
        .any(|file| Path::new(&file.path) == pinned)
    {
        return Err("The install record does not name ~/.tadpole/bin/tadpoled. Run `tadpole setup` to repair it.".into());
    }
    refuse_bundle_program(&pinned)?;
    Ok(pinned)
}

fn refuse_bundle_program(path: &Path) -> Result<(), String> {
    let in_bundle = |p: &Path| {
        p.components().any(|c| {
            Path::new(c.as_os_str())
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        })
    };
    if in_bundle(path) || path.canonicalize().is_ok_and(|p| in_bundle(&p)) {
        return Err("The service cannot run at login from inside an app bundle. Run `tadpole setup` to copy the programs to ~/.tadpole/bin first. Nothing was changed.".into());
    }
    Ok(())
}

/// `tadpole service install`: write the launchd user agent and load it. Opt-in; `uninstall`
/// undoes exactly this.
pub fn install(
    env: &AgentEnv,
    dir: Option<&str>,
    daemon: Option<&str>,
) -> Result<Output, CliError> {
    env.guard()?;
    let paths = Paths::new(resolve_dir_with(dir, env.home.clone())?);
    check_socket_len(&paths)?;
    let daemon = match daemon {
        Some(given) => absolute_path(PathBuf::from(given))?,
        None => {
            let home = env.home.as_deref().ok_or_else(|| local("HOME is not set, so the installed service program cannot be found. Nothing was changed.".into()))?;
            installed_daemon(home).map_err(local)?
        }
    };
    refuse_bundle_program(&daemon).map_err(local)?;
    if !daemon.is_file() {
        return Err(local(format!("There is no `tadpoled` at {}. Run `tadpole setup` to repair the installed programs, or pass --daemon <path> outside an app bundle.", daemon.display())));
    }
    let plist_path = env.plist_path(SERVICE_LABEL).ok_or_else(|| {
        local("HOME is not set, so there is no ~/Library/LaunchAgents to use.".into())
    })?;
    let log = env
        .logs_dir()
        .map(|d| d.join("service.log"))
        .unwrap_or_default();
    let wanted = launchd::service_plist(&daemon, &paths.socket, &paths.db, &log);
    let existing = launchd::read_ours(&plist_path).map_err(local)?;
    let domain = env.domain();
    let loaded = env.host.print(&domain, SERVICE_LABEL);
    let json_of = |state: &str, pid: Option<u32>| {
        json!({
            "state": state, "label": SERVICE_LABEL, "plist": plist_path,
            "binary": daemon, "log": log, "pid": pid,
            "dir": paths.dir, "socket": paths.socket,
        })
    };
    if existing.as_deref() == Some(wanted.as_str()) {
        if let Some(job) = &loaded {
            return Ok(Output::ok(
                json_of("already_installed", job.pid),
                format!(
                    "The Tadpole service agent is already installed and loaded. Nothing changed.\n  agent file: {}\n  runs:       {}\n  log:        {}\nUndo: `tadpole service uninstall`.",
                    plist_path.display(),
                    daemon.display(),
                    log.display()
                ),
            ));
        }
    }
    if loaded.is_none() && (running_pid(&paths).is_some() || can_connect(&paths.socket)) {
        return Err(local(
            "A Tadpole service is already running as an ordinary process, and a second one cannot use the same socket.\n\
             Run `tadpole service stop`, then `tadpole service install` again. Nothing was changed."
                .into(),
        ));
    }
    if let Some(logs) = log.parent() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(logs)
            .map_err(|e| local(format!("Cannot create {}: {e}.", logs.display())))?;
    }
    launchd::write_plist(&plist_path, &wanted)?;
    if loaded.is_some() {
        // Changed command line: unload the old job so the new file is the one that runs.
        env.host
            .bootout(&domain, SERVICE_LABEL)
            .map_err(|e| local(format!("Could not unload the old agent: {e}")))?;
    }
    env.host.bootstrap(&domain, &plist_path).map_err(|e| {
        local(format!(
            "The agent file was written to {} but launchd would not load it: {e}\nUndo: `tadpole service uninstall`.",
            plist_path.display()
        ))
    })?;
    let pid = env.host.print(&domain, SERVICE_LABEL).and_then(|j| j.pid);
    let answers = wait_for_socket(&paths.socket, env.ready_wait);
    let state_line = if answers {
        "The service is running now.".to_string()
    } else {
        format!(
            "The service did not answer yet. If it stays down, look at the log {}.",
            log.display()
        )
    };
    let pinned = if daemon.components().any(|c| c.as_os_str() == "target") {
        "\nNote: that program is inside a Cargo `target` folder; a rebuild or `cargo clean` changes or removes it. Install from the pinned copy (for example ~/.tadpole/bin) to avoid that."
    } else {
        ""
    };
    Ok(Output::ok(
        json_of(if answers { "installed" } else { "installed_not_answering" }, pid),
        format!(
            "Installed the Tadpole service agent and loaded it. {state_line}\n  agent file: {}\n  runs:       {}\n  log:        {}\n\
             It starts at every login and restarts only if it fails. Run `tadpole setup` to repair the installed programs if they are moved or replaced.{pinned}\n\
             Undo: `tadpole service uninstall` (the manual `tadpole service start` and `stop` keep working).",
            plist_path.display(),
            daemon.display(),
            log.display()
        ),
    ))
}

/// `tadpole service uninstall`: unload the agent and remove the plist this program wrote.
pub fn uninstall(env: &AgentEnv, dir: Option<&str>) -> Result<Output, CliError> {
    env.guard()?;
    let paths = Paths::new(resolve_dir_with(dir, env.home.clone())?);
    let plist_path = env.plist_path(SERVICE_LABEL).ok_or_else(|| {
        local("HOME is not set, so there is no ~/Library/LaunchAgents to use.".into())
    })?;
    let log = env
        .logs_dir()
        .map(|d| d.join("service.log"))
        .unwrap_or_default();
    let json_of =
        |state: &str| json!({ "state": state, "label": SERVICE_LABEL, "plist": plist_path });
    let ours = launchd::read_ours(&plist_path).map_err(local)?;
    let domain = env.domain();
    let loaded = env.host.print(&domain, SERVICE_LABEL).is_some();
    if ours.is_none() && !loaded {
        return Ok(Output::ok(
            json_of("not_installed"),
            format!(
                "The Tadpole service agent is not installed ({} does not exist). Nothing to do.",
                plist_path.display()
            ),
        ));
    }
    if loaded {
        env.host
            .bootout(&domain, SERVICE_LABEL)
            .map_err(|e| local(format!("Could not unload the agent: {e}")))?;
    }
    if ours.is_some() {
        fs::remove_file(&plist_path)
            .map_err(|e| local(format!("Cannot remove {}: {e}.", plist_path.display())))?;
    }
    Ok(Output::ok(
        json_of("uninstalled"),
        format!(
            "Removed the Tadpole service agent{}{}. The service no longer starts at login and was stopped.\n{}\nStart it by hand with `tadpole service start`.",
            if loaded { ": unloaded it" } else { "" },
            if ours.is_some() {
                format!(" and deleted {}", plist_path.display())
            } else {
                String::new()
            },
            what_stays(&paths, &log)
        ),
    ))
}
