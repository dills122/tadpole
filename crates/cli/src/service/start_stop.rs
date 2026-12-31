//! `service start` and `service stop`, by hand or through the launchd agent.
//!
//! `start` looks before it acts: at the agent's process, at the pid file and at whether anything
//! answers on the socket. If one of them shows something running, it starts nothing. With an
//! agent installed for this directory launchd starts the service; otherwise `tadpoled` runs as a
//! child. Its pid file is written at once, so that `stop` works after an interrupted start. If
//! the socket does not open in time, the child is stopped again and the pid file removed.
//!
//! By hand, `stop` sends `TERM` and waits; a process that stays is reported and never killed.
//! Once it is gone, `stop` deletes the pid file and the socket, without the checks `clean_stale`
//! makes. It also deletes the pid file when it recognises no `tadpoled`, and a failed `ps` counts
//! as that (#1085). `stop_for_upgrade` leaves the socket to `setup`, which first checks who else
//! holds it (#627).

use std::fs::{self, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::json;

use super::paths::{check_socket_len, explain, resolve_dir_with, Paths};
use super::probe::{agent_for, alive, can_connect, clean_stale, running_pid, wait_for_socket};
use super::{local, DAEMON_NAME};
use crate::commands::Output;
use crate::error::CliError;
use crate::launchd::{AgentEnv, SERVICE_LABEL};

const READY_WAIT: Duration = Duration::from_secs(10);
const STOP_WAIT: Duration = Duration::from_secs(5);

fn daemon_binary(given: Option<&str>) -> Result<PathBuf, CliError> {
    let path = match given {
        Some(p) => PathBuf::from(p),
        None => std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|d| d.join(DAEMON_NAME)))
            .ok_or_else(|| {
                local("Cannot tell where this program lives; pass --daemon <path>.".into())
            })?,
    };
    if !path.is_file() {
        return Err(local(format!(
            "There is no `tadpoled` at {}.\n\
             Build it with `cargo build --release -p tadpole-daemon`, or pass --daemon <path>.",
            path.display()
        )));
    }
    Ok(path)
}

/// How to reach the service. With the default directory nothing is needed: `status` and the
/// app already look there.
fn use_line(paths: &Paths, default_dir: bool) -> String {
    if default_dir {
        return "`tadpole status` and the Tadpole app find it without any setting. Stop it with `tadpole service stop`.".to_string();
    }
    format!(
        "In a terminal where you want to use it, run:\n  export TADPOLE_SOCKET='{}'\n(or pass --socket to each command). Stop it with `tadpole service stop --dir '{}'`.",
        paths.socket.display(),
        paths.dir.display()
    )
}

pub fn start(env: &AgentEnv, dir: Option<&str>, daemon: Option<&str>) -> Result<Output, CliError> {
    let paths = Paths::new(resolve_dir_with(dir, env.home.clone())?);
    check_socket_len(&paths)?;
    let json_of = |state: &str, pid: Option<u32>, how: &str, cleaned: &[String]| {
        json!({
            "state": state, "pid": pid, "how": how, "cleaned": cleaned,
            "dir": paths.dir, "socket": paths.socket, "registry": paths.db,
            "log": paths.log, "pid_file": paths.pid,
        })
    };

    let agent = agent_for(env, &paths);
    if agent.is_some() {
        if let Some(pid) = env
            .host
            .print(&env.domain(), SERVICE_LABEL)
            .and_then(|j| j.pid)
        {
            let text = format!(
                "The Tadpole service is already running through its launchd agent (process {pid}). Nothing was started.\n{}",
                explain(&paths)
            );
            return Ok(Output::ok(
                json_of("already_running", Some(pid), "launchd_agent", &[]),
                text,
            ));
        }
    }
    if let Some(pid) = running_pid(&paths) {
        let text = format!(
            "The Tadpole service is already running (process {pid}). Nothing was started.\n{}\n{}",
            explain(&paths),
            use_line(&paths, dir.is_none())
        );
        return Ok(Output::ok(
            json_of("already_running", Some(pid), "manual", &[]),
            text,
        ));
    }
    if can_connect(&paths.socket) {
        let text = format!(
            "Something is already listening on {}. Nothing was started.\n\
             If it is a Tadpole service you started yourself, use it as it is.",
            paths.socket.display()
        );
        return Ok(Output::ok(
            json_of("already_running", None, "unknown", &[]),
            text,
        ));
    }
    if agent.is_some() {
        return start_through_agent(env, &paths, json_of);
    }
    let daemon = daemon_binary(daemon)?;

    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&paths.dir)
        .map_err(|e| local(format!("Cannot create {}: {e}.", paths.dir.display())))?;
    // A socket or pid file left by a service that died is removed (never a live one).
    let cleaned = clean_stale(&paths)?;
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&paths.log)
        .map_err(|e| local(format!("Cannot open the log {}: {e}.", paths.log.display())))?;
    let log_err = log
        .try_clone()
        .map_err(|e| local(format!("Cannot open the log: {e}.")))?;

    let mut child = Command::new(&daemon)
        .arg("--socket")
        .arg(&paths.socket)
        .arg("--db")
        .arg(&paths.db)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err))
        // Its own process group: a Ctrl-C in this terminal must not take the service down.
        .process_group(0)
        .spawn()
        .map_err(|e| local(format!("Cannot run {}: {e}.", daemon.display())))?;
    let pid = child.id();
    // Written at once, so an interrupted start still leaves a way to stop the daemon.
    if let Err(e) = fs::write(&paths.pid, format!("{pid}\n")) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(local(format!(
            "Cannot write the pid file {}: {e}. The service was stopped again.",
            paths.pid.display()
        )));
    }

    let started = Instant::now();
    loop {
        if can_connect(&paths.socket) {
            break;
        }
        if let Ok(Some(status)) = child.try_wait() {
            let _ = fs::remove_file(&paths.pid);
            return Err(local(format!(
                "The service exited right away ({status}). The end of its log, {}:\n{}",
                paths.log.display(),
                log_tail(&paths.log)
            )));
        }
        if started.elapsed() > READY_WAIT {
            // Leave nothing half-started behind.
            let _ = child.kill();
            let _ = child.wait();
            let _ = fs::remove_file(&paths.pid);
            return Err(local(format!(
                "The service did not open {} within {} seconds, so it was stopped. Its log, {}:\n{}",
                paths.socket.display(),
                READY_WAIT.as_secs(),
                paths.log.display(),
                log_tail(&paths.log)
            )));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // The child keeps running after this command exits; do not wait for it.
    drop(child);

    let text = format!(
        "{}Started the Tadpole service (process {pid}) as a background process.\n{}\n\
         It is not a login item and not a launchd job: it ends when you stop it or restart the Mac.\n\
         To have it start by itself after a restart, run `tadpole service install` (undo: `tadpole service uninstall`).\n{}",
        cleaned_lines(&cleaned),
        explain(&paths),
        use_line(&paths, dir.is_none())
    );
    Ok(Output::ok(
        json_of("started", Some(pid), "manual", &cleaned),
        text,
    ))
}

fn log_tail(log: &Path) -> String {
    let text = fs::read_to_string(log).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    let tail = &lines[lines.len().saturating_sub(8)..];
    if tail.is_empty() {
        "  (empty)".into()
    } else {
        tail.iter()
            .map(|l| format!("  {l}"))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

pub fn stop(env: &AgentEnv, dir: Option<&str>) -> Result<Output, CliError> {
    stop_inner(env, dir, true)
}

/// Setup checks socket holders before removing stale state itself (#627).
pub(crate) fn stop_for_upgrade(env: &AgentEnv) -> Result<Output, CliError> {
    stop_inner(env, None, false)
}

fn stop_inner(env: &AgentEnv, dir: Option<&str>, cleanup: bool) -> Result<Output, CliError> {
    let paths = Paths::new(resolve_dir_with(dir, env.home.clone())?);
    let json_of = |state: &str| json!({ "state": state, "dir": paths.dir, "socket": paths.socket });
    if agent_for(env, &paths).is_some() && env.host.print(&env.domain(), SERVICE_LABEL).is_some() {
        env.host
            .bootout(&env.domain(), SERVICE_LABEL)
            .map_err(|e| local(format!("Could not stop the launchd agent: {e}")))?;
        if cleanup {
            let _ = clean_stale(&paths);
        }
        let mut out = json_of("stopped");
        out["how"] = json!("launchd_agent");
        return Ok(Output::ok(
            out,
            format!(
                "Stopped the Tadpole service through its launchd agent.\n\
                 The agent stays installed: the service starts again at your next login, or now with `tadpole service start`.\n\
                 To remove the agent, run `tadpole service uninstall`.\n\
                 Its files stay in {} (registry, log); repositories are untouched; plain Git keeps working.",
                paths.dir.display()
            ),
        ));
    }
    let Some(pid) = running_pid(&paths) else {
        let _ = fs::remove_file(&paths.pid);
        let note = if can_connect(&paths.socket) {
            format!(
                "A service answers on {} but this command did not start it (no pid file for a tadpoled here), so it left it alone.",
                paths.socket.display()
            )
        } else {
            "The Tadpole service is not running there. Nothing to stop.".into()
        };
        return Ok(Output::ok(
            json_of("not_running"),
            format!("{note}\nLooked in {}.", paths.dir.display()),
        ));
    };
    Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .map_err(|e| local(format!("Cannot signal process {pid}: {e}.")))?;
    let started = Instant::now();
    while alive(pid) {
        if started.elapsed() > STOP_WAIT {
            return Err(local(format!(
                "Process {pid} did not stop within {} seconds. Stop it yourself with `kill {pid}`.",
                STOP_WAIT.as_secs()
            )));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = fs::remove_file(&paths.pid);
    // Setup defers socket cleanup until it has also checked for other holders.
    if cleanup {
        let _ = fs::remove_file(&paths.socket);
    }
    Ok(Output::ok(
        json_of("stopped"),
        format!(
            "Stopped the Tadpole service (process {pid}).\nIts files stay in {} (registry, log); delete the directory to remove them.\nRepositories are untouched; plain Git keeps working.",
            paths.dir.display()
        ),
    ))
}

fn cleaned_lines(cleaned: &[String]) -> String {
    cleaned
        .iter()
        .map(|c| format!("Cleaned up first: {c}.\n"))
        .collect()
}

/// `service start` when the launchd agent is installed: load it if it is not loaded, then
/// kickstart it (a no-op when it already runs).
fn start_through_agent(
    env: &AgentEnv,
    paths: &Paths,
    json_of: impl Fn(&str, Option<u32>, &str, &[String]) -> serde_json::Value,
) -> Result<Output, CliError> {
    let cleaned = clean_stale(paths)?;
    let domain = env.domain();
    if env.host.print(&domain, SERVICE_LABEL).is_none() {
        let plist = env.plist_path(SERVICE_LABEL).unwrap_or_default();
        env.host
            .bootstrap(&domain, &plist)
            .map_err(|e| local(format!("Could not load the launchd agent: {e}")))?;
    }
    env.host
        .kickstart(&domain, SERVICE_LABEL)
        .map_err(|e| local(format!("Could not start the launchd agent: {e}")))?;
    let pid = env.host.print(&domain, SERVICE_LABEL).and_then(|j| j.pid);
    let answers = wait_for_socket(&paths.socket, env.ready_wait);
    let log = env
        .logs_dir()
        .map(|d| d.join("service.log"))
        .unwrap_or_default();
    let head = if answers {
        "Started the Tadpole service through its launchd agent".to_string()
    } else {
        "Asked launchd to start the Tadpole service, but it is not answering yet".to_string()
    };
    let text = format!(
        "{}{head}{}.\n{}\nIt is the launchd agent that runs it, so it also starts at login. Stop it with `tadpole service stop`; remove the agent with `tadpole service uninstall`.{}",
        cleaned_lines(&cleaned),
        pid.map(|p| format!(" (process {p})")).unwrap_or_default(),
        explain(paths),
        if answers {
            String::new()
        } else {
            format!("\nIf it stays down, look at its log, {}:\n{}", log.display(), log_tail(&log))
        }
    );
    Ok(Output::ok(
        json_of(
            if answers { "started" } else { "starting" },
            pid,
            "launchd_agent",
            &cleaned,
        ),
        text,
    ))
}
