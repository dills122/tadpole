//! `tadpole service start|stop|status|install|uninstall`.
//!
//! By default `start` runs `tadpoled` as an ordinary background child process: no launchd, no
//! login item, never started on its own. Only after the owner opts in with `service install`
//! (a launchd user agent, see `launchd.rs`) do `start` and `stop` go through that agent, and
//! they say so. Everything the service
//! writes lives in one directory the user can see and delete: its socket, registry, log and
//! the pid file this module keeps. The default directory is `~/Library/Application Support/Tadpole`,
//! the same place the CLI and the app look for the socket, so `status` finds a service started
//! without `--dir`. `--dir` still picks another directory (tests and disposable runs).

use std::fs::{self, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::commands::Output;
use crate::error::{exit, CliError};
use crate::launchd::{self, AgentEnv, SERVICE_LABEL};

const DAEMON_NAME: &str = "tadpoled";
/// Longest Unix socket path macOS accepts is 103 bytes plus the terminator.
const MAX_SOCKET_PATH: usize = 100;
const READY_WAIT: Duration = Duration::from_secs(10);
const STOP_WAIT: Duration = Duration::from_secs(5);

/// The files of one service instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub dir: PathBuf,
    pub socket: PathBuf,
    pub db: PathBuf,
    pub log: PathBuf,
    pub pid: PathBuf,
}

impl Paths {
    pub fn new(dir: PathBuf) -> Paths {
        Paths {
            socket: dir.join("tadpole.sock"),
            db: dir.join("registry.db"),
            log: dir.join("tadpoled.log"),
            pid: dir.join("tadpoled.pid"),
            dir,
        }
    }
}

/// The per-user service directory. Keep it in step with
/// `default_socket` in `main.rs` and the daemon's own default.
pub(crate) fn resolve_dir_with(
    given: Option<&str>,
    home: Option<PathBuf>,
) -> Result<PathBuf, CliError> {
    match given {
        Some(d) => {
            let p = Path::new(d);
            if p.is_absolute() {
                Ok(p.to_path_buf())
            } else {
                let cwd = std::env::current_dir().map_err(|e| {
                    CliError::Local(format!("cannot read the current directory: {e}"))
                })?;
                Ok(cwd.join(p))
            }
        }
        None => {
            let home = home.filter(|h| !h.as_os_str().is_empty()).ok_or_else(|| {
                CliError::Usage(
                    "HOME is not set, so there is no default service directory. Pass --dir <dir>."
                        .into(),
                )
            })?;
            Ok(home.join("Library/Application Support/Tadpole"))
        }
    }
}

fn local(message: String) -> CliError {
    CliError::Local(message)
}

fn can_connect(socket: &Path) -> bool {
    UnixStream::connect(socket).is_ok()
}

/// The process ids in the pid file that are alive and are a `tadpoled`.
fn running_pid(paths: &Paths) -> Option<u32> {
    let pid: u32 = fs::read_to_string(&paths.pid).ok()?.trim().parse().ok()?;
    is_our_daemon(pid).then_some(pid)
}

/// Is `pid` alive and a `tadpoled`? Checked by name so a recycled pid is never signalled.
fn is_our_daemon(pid: u32) -> bool {
    daemon_identity(pid).unwrap_or(false)
}

/// Setup must distinguish a foreign recycled pid from a failed identity check.
pub(crate) fn daemon_identity(pid: u32) -> Result<bool, String> {
    let out = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "command="])
        .output()
        .map_err(|e| format!("Cannot identify process {pid}: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "Cannot identify process {pid}; its process information is unavailable."
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        // argv0, or argv1 when the daemon is a script run through an interpreter.
        .take(2)
        .filter_map(|word| Path::new(word).file_name())
        .any(|n| n == DAEMON_NAME))
}

fn alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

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

fn explain(paths: &Paths) -> String {
    format!(
        "  directory: {dir}\n\
         \x20 socket:    {sock}\n\
         \x20 registry:  {db}\n\
         \x20 log:       {log}\n\
         \x20 pid file:  {pid}",
        dir = paths.dir.display(),
        sock = paths.socket.display(),
        db = paths.db.display(),
        log = paths.log.display(),
        pid = paths.pid.display(),
    )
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

/// The launchd agent for this service directory, if one of ours is installed for it and this
/// account may use it (macOS, not root). Returns the plist text.
fn agent_for(env: &AgentEnv, paths: &Paths) -> Option<String> {
    env.guard().ok()?;
    let plist = env.plist_path(SERVICE_LABEL)?;
    let text = launchd::read_ours(&plist).ok().flatten()?;
    text.contains(&format!("<string>{}</string>", paths.socket.display()))
        .then_some(text)
}

fn cleaned_lines(cleaned: &[String]) -> String {
    cleaned
        .iter()
        .map(|c| format!("Cleaned up first: {c}.\n"))
        .collect()
}

/// Remove what a service that died left behind: a socket nobody listens on and a pid file
/// that names no running `tadpoled`. A live socket or a live daemon's pid file is never
/// touched, and neither is anything that is not a socket. Returns what it removed.
fn clean_stale(paths: &Paths) -> Result<Vec<String>, CliError> {
    let mut cleaned = Vec::new();
    match fs::read_to_string(&paths.pid) {
        Ok(text) => {
            let pid = text.trim().parse::<u32>().ok();
            if !pid.is_some_and(is_our_daemon) {
                fs::remove_file(&paths.pid)
                    .map_err(|e| local(format!("Cannot remove {}: {e}.", paths.pid.display())))?;
                cleaned.push(match pid {
                    Some(p) => format!(
                        "removed the stale pid file {} (process {p} is not a running Tadpole service)",
                        paths.pid.display()
                    ),
                    None => format!(
                        "removed the pid file {} (it held no process number)",
                        paths.pid.display()
                    ),
                });
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(local(format!("Cannot read {}: {e}.", paths.pid.display()))),
    }
    match fs::symlink_metadata(&paths.socket) {
        Ok(m) if m.file_type().is_socket() => match UnixStream::connect(&paths.socket) {
            Ok(_) => {} // answers: a live service, leave it
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                fs::remove_file(&paths.socket).map_err(|e| {
                    local(format!("Cannot remove {}: {e}.", paths.socket.display()))
                })?;
                cleaned.push(format!(
                    "removed the stale socket {} (nothing was listening on it)",
                    paths.socket.display()
                ));
            }
            Err(e) => {
                return Err(local(format!(
                    "Cannot tell whether the socket {} is live ({e}), so it was left alone.",
                    paths.socket.display()
                )))
            }
        },
        Ok(_) => {
            return Err(local(format!(
            "{} exists and is not a socket, so it was left alone. Move it away, then start again.",
            paths.socket.display()
        )))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(local(format!(
                "Cannot look at {}: {e}.",
                paths.socket.display()
            )))
        }
    }
    Ok(cleaned)
}

fn wait_for_socket(socket: &Path, wait: Duration) -> bool {
    let started = Instant::now();
    loop {
        if can_connect(socket) {
            return true;
        }
        if started.elapsed() >= wait {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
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

fn absolute_path(p: PathBuf) -> Result<PathBuf, CliError> {
    if p.is_absolute() {
        return Ok(p);
    }
    std::env::current_dir()
        .map(|c| c.join(p))
        .map_err(|e| local(format!("cannot read the current directory: {e}")))
}

fn check_socket_len(paths: &Paths) -> Result<(), CliError> {
    if paths.socket.as_os_str().len() > MAX_SOCKET_PATH {
        return Err(local(format!(
            "The socket path {} is too long for a Unix socket (limit about 100 bytes).\n\
             Choose a shorter directory with --dir.",
            paths.socket.display()
        )));
    }
    Ok(())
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

/// `tadpole service status`: is it running, how, and since when.
pub fn status(env: &AgentEnv, dir: Option<&str>) -> Result<Output, CliError> {
    let paths = Paths::new(resolve_dir_with(dir, env.home.clone())?);
    let agent = agent_for(env, &paths).is_some();
    let job = agent
        .then(|| env.host.print(&env.domain(), SERVICE_LABEL))
        .flatten();
    let agent_line = match (agent, &job) {
        (true, Some(_)) => "launchd agent: installed and loaded (starts at login)".to_string(),
        (true, None) => "launchd agent: installed but not loaded (after `tadpole service stop`; it loads at your next login, or run `tadpole service start`)".to_string(),
        _ => "launchd agent: not installed (`tadpole service install` makes the service start by itself after a restart)".to_string(),
    };
    let (running, how, pid, note): (bool, &str, Option<u32>, String) =
        if let Some(pid) = job.as_ref().and_then(|j| j.pid) {
            (true, "launchd_agent", Some(pid), "the launchd agent".into())
        } else if let Some(pid) = running_pid(&paths) {
            (
                true,
                "manual",
                Some(pid),
                "a manual background process (`tadpole service start` without the agent)".into(),
            )
        } else if can_connect(&paths.socket) {
            (
                true,
                "unknown",
                None,
                "a process this command did not start".into(),
            )
        } else {
            (false, "none", None, String::new())
        };
    let since = pid.and_then(|p| env.host.process_started(p));
    let text = if running {
        format!(
            "The Tadpole service is running, started by {note}{}{}.\n{agent_line}\n{}",
            pid.map(|p| format!(", process {p}")).unwrap_or_default(),
            since
                .as_ref()
                .map(|s| format!(", since {s}"))
                .unwrap_or_default(),
            explain(&paths)
        )
    } else {
        format!(
            "The Tadpole service is not running. Plain Git keeps working; coverage, inventory and the app are blind until it runs.\nStart it with `tadpole service start`.\n{agent_line}\n{}",
            explain(&paths)
        )
    };
    let mut out = Output::ok(
        json!({
            "running": running, "how": how, "pid": pid, "since": since,
            "agent_installed": agent, "agent_loaded": job.is_some(),
            "dir": paths.dir, "socket": paths.socket,
        }),
        text,
    );
    if !running {
        out.code = exit::NOT_RUNNING;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_all_live_in_one_directory() {
        let p = Paths::new("/t/x".into());
        for f in [&p.socket, &p.db, &p.log, &p.pid] {
            assert_eq!(f.parent().unwrap(), Path::new("/t/x"));
        }
    }

    #[test]
    fn default_dir_is_the_per_user_location_the_cli_and_app_use() {
        let home = PathBuf::from("/Users/a");
        let d = resolve_dir_with(None, Some(home.clone())).unwrap();
        assert_eq!(d, home.join("Library/Application Support/Tadpole"));
        // The socket the service opens is the one `default_socket` in main.rs looks for.
        assert_eq!(
            Paths::new(d).socket,
            home.join("Library/Application Support/Tadpole/tadpole.sock")
        );
    }

    #[test]
    fn default_dir_without_home_asks_for_dir() {
        let err = resolve_dir_with(None, None).unwrap_err();
        assert!(format!("{err:?}").contains("--dir"), "{err:?}");
    }

    #[test]
    fn explicit_dir_still_wins() {
        let d = resolve_dir_with(Some("/t/x"), Some("/Users/a".into())).unwrap();
        assert_eq!(d, Path::new("/t/x"));
    }

    // ---- launchd agent and stale state: a temporary home and a fake launchctl, never the real ones

    use crate::launchd::testing::*;
    use std::os::unix::net::UnixListener;

    struct Fixture {
        home: tempfile::TempDir,
        dir: PathBuf,
        daemon: PathBuf,
        host: FakeHost,
    }

    fn fixture() -> Fixture {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("svc");
        let daemon = home.path().join("bin/tadpoled");
        fs::create_dir_all(daemon.parent().unwrap()).unwrap();
        fs::write(&daemon, "#!/bin/sh\n").unwrap();
        Fixture {
            home,
            dir,
            daemon,
            host: FakeHost::default(),
        }
    }

    impl Fixture {
        fn env(&self) -> AgentEnv<'_> {
            env_in(self.home.path(), &self.host)
        }
        fn plist(&self) -> PathBuf {
            self.home
                .path()
                .join(format!("Library/LaunchAgents/{SERVICE_LABEL}.plist"))
        }
        fn install(&self) -> Result<Output, CliError> {
            install(&self.env(), self.dir.to_str(), self.daemon.to_str())
        }
    }

    fn record_daemon(f: &Fixture) -> PathBuf {
        use crate::setup::manifest::{FileEntry, Manifest};
        let pinned = f.home.path().join(".tadpole/bin/tadpoled");
        fs::create_dir_all(pinned.parent().unwrap()).unwrap();
        fs::write(&pinned, "#!/bin/sh\n").unwrap();
        let mut record = Manifest::new("test", std::time::SystemTime::UNIX_EPOCH);
        record.files.push(FileEntry {
            path: pinned.display().to_string(),
            sha256: "fake".into(),
        });
        record
            .save(&f.home.path().join(".tadpole/install.json"))
            .unwrap();
        pinned
    }

    #[test]
    fn default_install_uses_the_recorded_copy_with_fake_launchctl() {
        let f = fixture();
        let pinned = record_daemon(&f);
        let out = install(&f.env(), f.dir.to_str(), None).unwrap();
        assert_eq!(out.json["binary"], pinned.display().to_string());
        assert_eq!(
            launchd::program_arguments(&fs::read_to_string(f.plist()).unwrap())[0],
            pinned.display().to_string()
        );
        assert_eq!(
            f.host.calls(),
            vec![format!("bootstrap gui/501 {}", f.plist().display())]
        );
    }

    #[test]
    fn install_refuses_a_bundle_path_without_changing_the_agent() {
        let f = fixture();
        let bundle = f
            .home
            .path()
            .join("Applications/Tadpole.app/Contents/Helpers/tadpoled");
        fs::create_dir_all(bundle.parent().unwrap()).unwrap();
        fs::write(&bundle, "#!/bin/sh\n").unwrap();
        let error = install(&f.env(), f.dir.to_str(), bundle.to_str())
            .unwrap_err()
            .human();
        assert!(error.contains("tadpole setup"), "{error}");
        assert!(!f.plist().exists());
        assert!(f.host.calls().is_empty());
    }

    #[test]
    fn default_install_refuses_an_unusable_record_without_launchctl() {
        for state in ["absent", "broken", "unrecorded", "missing"] {
            let f = fixture();
            let pinned = record_daemon(&f);
            let record = f.home.path().join(".tadpole/install.json");
            match state {
                "absent" => fs::remove_file(&record).unwrap(),
                "broken" => fs::write(&record, "not json").unwrap(),
                "unrecorded" => {
                    let mut m = crate::setup::manifest::Manifest::load(&record)
                        .unwrap()
                        .unwrap();
                    m.files.clear();
                    m.save(&record).unwrap();
                }
                "missing" => fs::remove_file(pinned).unwrap(),
                _ => unreachable!(),
            }
            let before = fs::read(&record).ok();
            let error = install(&f.env(), f.dir.to_str(), None).unwrap_err().human();
            assert!(error.contains("tadpole setup"), "{state}: {error}");
            assert!(!f.plist().exists());
            assert!(f.host.calls().is_empty());
            assert_eq!(fs::read(&record).ok(), before);
        }
    }

    #[test]
    fn install_refuses_a_symlink_into_a_bundle_even_at_the_recorded_location() {
        use std::os::unix::fs::symlink;
        let f = fixture();
        let pinned = record_daemon(&f);
        let bundle = f
            .home
            .path()
            .join("Apps/Tadpole.app/Contents/Helpers/tadpoled");
        fs::create_dir_all(bundle.parent().unwrap()).unwrap();
        fs::rename(&pinned, &bundle).unwrap();
        symlink(&bundle, &pinned).unwrap();
        for daemon in [None, pinned.to_str()] {
            let error = install(&f.env(), f.dir.to_str(), daemon)
                .unwrap_err()
                .human();
            assert!(error.contains("inside an app bundle"), "{error}");
            assert!(!f.plist().exists());
            assert!(f.host.calls().is_empty());
        }
    }

    #[test]
    fn install_writes_the_plist_loads_it_and_a_second_install_changes_nothing() {
        let f = fixture();
        let out = f.install().unwrap();
        assert_eq!(out.json["state"], "installed_not_answering", "{}", out.text);
        let text = fs::read_to_string(f.plist()).unwrap();
        assert!(text.contains(&format!("<string>{}</string>", f.daemon.display())));
        assert!(text.contains(&format!(
            "<string>{}</string>",
            f.dir.join("tadpole.sock").display()
        )));
        assert!(text.contains("Library/Logs/Tadpole/service.log"));
        assert!(f.home.path().join("Library/Logs/Tadpole").is_dir());
        assert_eq!(
            f.host.calls(),
            vec![format!("bootstrap gui/501 {}", f.plist().display())]
        );
        // Again: no new launchctl call, plain message.
        let again = f.install().unwrap();
        assert_eq!(again.json["state"], "already_installed");
        assert!(again.text.contains("already installed"), "{}", again.text);
        assert_eq!(f.host.calls().len(), 1);
    }

    #[test]
    fn install_with_a_different_binary_reloads_the_agent() {
        let f = fixture();
        f.install().unwrap();
        let other = f.home.path().join("bin/other-tadpoled");
        fs::write(&other, "#!/bin/sh\n").unwrap();
        install(&f.env(), f.dir.to_str(), other.to_str()).unwrap();
        let calls = f.host.calls();
        assert_eq!(calls.len(), 3, "{calls:?}");
        assert_eq!(calls[1], format!("bootout gui/501/{SERVICE_LABEL}"));
        assert!(fs::read_to_string(f.plist())
            .unwrap()
            .contains("other-tadpoled"));
    }

    #[test]
    fn install_refuses_root_other_platforms_and_a_missing_binary_changing_nothing() {
        let f = fixture();
        let mut env = f.env();
        env.uid = Some(0);
        assert!(install(&env, f.dir.to_str(), f.daemon.to_str())
            .unwrap_err()
            .human()
            .contains("root"));
        env.uid = Some(501);
        env.is_macos = false;
        assert!(install(&env, f.dir.to_str(), f.daemon.to_str())
            .unwrap_err()
            .human()
            .contains("macOS"));
        env.is_macos = true;
        let err = install(&env, f.dir.to_str(), Some("/nonexistent/tadpoled"))
            .unwrap_err()
            .human();
        assert!(
            err.contains("There is no `tadpoled` at /nonexistent/tadpoled"),
            "{err}"
        );
        assert!(!f.home.path().join("Library").exists());
        assert!(f.host.calls().is_empty());
    }

    #[test]
    fn install_leaves_a_plist_it_did_not_write_alone() {
        let f = fixture();
        fs::create_dir_all(f.plist().parent().unwrap()).unwrap();
        fs::write(f.plist(), "<plist>mine</plist>").unwrap();
        assert!(f.install().is_err());
        assert_eq!(
            fs::read_to_string(f.plist()).unwrap(),
            "<plist>mine</plist>"
        );
        assert!(f.host.calls().is_empty());
    }

    #[test]
    fn install_refuses_while_a_manual_service_holds_the_socket() {
        let _serial = serial();
        let f = fixture();
        fs::create_dir_all(&f.dir).unwrap();
        let _live = UnixListener::bind(f.dir.join("tadpole.sock")).unwrap();
        let err = f.install().unwrap_err().human();
        assert!(err.contains("tadpole service stop"), "{err}");
        assert!(!f.plist().exists());
        assert!(f.host.calls().is_empty());
    }

    #[test]
    fn uninstall_unloads_removes_only_its_plist_and_says_what_stays() {
        let f = fixture();
        f.install().unwrap();
        // Something else in the same folder must survive.
        let neighbour = f.plist().with_file_name("com.example.other.plist");
        fs::write(&neighbour, "x").unwrap();
        let out = uninstall(&f.env(), f.dir.to_str()).unwrap();
        assert_eq!(out.json["state"], "uninstalled");
        assert!(!f.plist().exists());
        assert!(neighbour.exists());
        assert_eq!(
            f.host.calls().last().unwrap(),
            &format!("bootout gui/501/{SERVICE_LABEL}")
        );
        for word in [
            "registry",
            "service.log",
            "git shim",
            "repositories",
            "tadpole service start",
        ] {
            assert!(out.text.contains(word), "{word}: {}", out.text);
        }
        // Nothing installed any more: a clear no-op, no launchctl call.
        let calls = f.host.calls().len();
        let again = uninstall(&f.env(), f.dir.to_str()).unwrap();
        assert_eq!(again.json["state"], "not_installed");
        assert_eq!(f.host.calls().len(), calls);
    }

    #[test]
    fn uninstall_refuses_root_and_a_plist_that_is_not_ours() {
        let f = fixture();
        let mut env = f.env();
        env.uid = Some(0);
        assert!(uninstall(&env, f.dir.to_str()).is_err());
        fs::create_dir_all(f.plist().parent().unwrap()).unwrap();
        fs::write(f.plist(), "<plist>mine</plist>").unwrap();
        assert!(uninstall(&f.env(), f.dir.to_str()).is_err());
        assert!(f.plist().exists());
    }

    #[test]
    fn with_the_agent_installed_start_and_stop_go_through_launchd_and_say_so() {
        let f = fixture();
        f.install().unwrap();
        // After `install` + a manual stop the job is not loaded.
        f.host.loaded.borrow_mut().clear();
        f.host.calls.borrow_mut().clear();
        let out = start(&f.env(), f.dir.to_str(), f.daemon.to_str()).unwrap();
        assert_eq!(out.json["how"], "launchd_agent");
        assert!(out.text.contains("launchd agent"), "{}", out.text);
        assert_eq!(
            f.host.calls(),
            vec![
                format!("bootstrap gui/501 {}", f.plist().display()),
                format!("kickstart gui/501/{SERVICE_LABEL}")
            ]
        );
        // Loaded and running: start is a no-op that says so.
        f.host.calls.borrow_mut().clear();
        f.host.load(SERVICE_LABEL, Some(777));
        let again = start(&f.env(), f.dir.to_str(), f.daemon.to_str()).unwrap();
        assert_eq!(again.json["state"], "already_running");
        assert!(f.host.calls().is_empty());
        // Stop goes through launchctl and keeps the agent installed.
        let stop = stop(&f.env(), f.dir.to_str()).unwrap();
        assert_eq!(stop.json["how"], "launchd_agent");
        assert!(stop.text.contains("agent stays installed"), "{}", stop.text);
        assert_eq!(
            f.host.calls(),
            vec![format!("bootout gui/501/{SERVICE_LABEL}")]
        );
        assert!(f.plist().exists());
    }

    #[test]
    fn the_agent_is_only_used_for_the_directory_it_was_installed_for() {
        let f = fixture();
        f.install().unwrap();
        let elsewhere = f.home.path().join("other");
        assert!(agent_for(&f.env(), &Paths::new(elsewhere)).is_none());
        assert!(agent_for(&f.env(), &Paths::new(f.dir.clone())).is_some());
        let mut root = f.env();
        root.uid = Some(0);
        assert!(agent_for(&root, &Paths::new(f.dir.clone())).is_none());
    }

    #[test]
    fn status_says_how_it_runs_and_since_when() {
        let _serial = serial();
        let f = fixture();
        // Not running, no agent.
        let out = status(&f.env(), f.dir.to_str()).unwrap();
        assert_eq!(out.code, exit::NOT_RUNNING);
        assert_eq!(out.json["running"], false);
        assert!(out.text.contains("not installed"), "{}", out.text);
        // Agent installed and running.
        f.install().unwrap();
        f.host.load(SERVICE_LABEL, Some(4242));
        let out = status(&f.env(), f.dir.to_str()).unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.json["how"], "launchd_agent");
        assert_eq!(out.json["pid"], 4242);
        assert!(
            out.text
                .contains("the launchd agent, process 4242, since started-for-4242"),
            "{}",
            out.text
        );
        // Agent installed but not loaded.
        f.host.loaded.borrow_mut().clear();
        let out = status(&f.env(), f.dir.to_str()).unwrap();
        assert_eq!(out.code, exit::NOT_RUNNING);
        assert!(
            out.text.contains("installed but not loaded"),
            "{}",
            out.text
        );
        // Something answers that this command did not start.
        fs::create_dir_all(&f.dir).unwrap();
        let _live = UnixListener::bind(f.dir.join("tadpole.sock")).unwrap();
        let out = status(&f.env(), f.dir.to_str()).unwrap();
        assert_eq!(out.json["how"], "unknown");
    }

    // ---- stale state

    /// A process spawned while another test holds a listening socket briefly shares that socket
    /// (until it execs), which would make a dead socket look live. Tests that bind a socket or
    /// spawn a process take this lock.
    static SPAWN_AND_SOCKET: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn serial() -> std::sync::MutexGuard<'static, ()> {
        SPAWN_AND_SOCKET.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn paths_in(dir: &Path) -> Paths {
        fs::create_dir_all(dir).unwrap();
        Paths::new(dir.to_path_buf())
    }

    /// Leave a socket file that nobody answers on. macOS has no atomic close-on-exec for
    /// sockets: a process another test thread forks between a listener's `socket()` and its
    /// close-on-exec flag keeps the descriptor, so a dropped listener can still answer (#533).
    /// Connect after the drop; only a refused connection counts as stale, otherwise the
    /// file is replaced with a fresh socket (which no other fork can have inherited yet).
    fn settle_stale_socket(path: &Path) {
        const ATTEMPTS: usize = 100;
        for _ in 0..ATTEMPTS {
            drop(UnixListener::bind(path).unwrap());
            match UnixStream::connect(path) {
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => return,
                _ => fs::remove_file(path).unwrap(),
            }
        }
        panic!("no stale socket after {ATTEMPTS} tries: every listener was still held open");
    }

    #[test]
    fn a_socket_nobody_listens_on_is_removed_with_a_note() {
        let _serial = serial();
        let t = tempfile::tempdir().unwrap();
        let p = paths_in(t.path());
        settle_stale_socket(&p.socket);
        assert!(p.socket.exists());
        let cleaned = clean_stale(&p).unwrap();
        assert!(!p.socket.exists());
        assert_eq!(cleaned.len(), 1);
        assert!(cleaned[0].contains("stale socket"), "{cleaned:?}");
    }

    #[test]
    fn a_live_socket_is_never_removed() {
        let _serial = serial();
        let t = tempfile::tempdir().unwrap();
        let p = paths_in(t.path());
        let _live = UnixListener::bind(&p.socket).unwrap();
        assert!(clean_stale(&p).unwrap().is_empty());
        assert!(p.socket.exists());
    }

    #[test]
    fn a_path_that_is_not_a_socket_is_refused_and_untouched() {
        let _serial = serial();
        let t = tempfile::tempdir().unwrap();
        let p = paths_in(t.path());
        fs::write(&p.socket, "precious").unwrap();
        let err = clean_stale(&p).unwrap_err().human();
        assert!(err.contains("not a socket"), "{err}");
        assert_eq!(fs::read_to_string(&p.socket).unwrap(), "precious");
    }

    #[test]
    fn a_pid_file_for_a_dead_or_foreign_process_is_removed_a_live_daemons_is_kept() {
        let _serial = serial();
        let t = tempfile::tempdir().unwrap();
        let p = paths_in(t.path());
        // A process that ended.
        let mut child = Command::new("true").spawn().unwrap();
        let dead = child.id();
        child.wait().unwrap();
        fs::write(&p.pid, format!("{dead}\n")).unwrap();
        let cleaned = clean_stale(&p).unwrap();
        assert!(!p.pid.exists());
        assert!(cleaned[0].contains("stale pid file"), "{cleaned:?}");
        // This test process is alive but is not a `tadpoled`: the file is stale, the process
        // is left alone (nothing is signalled).
        fs::write(&p.pid, format!("{}\n", std::process::id())).unwrap();
        clean_stale(&p).unwrap();
        assert!(!p.pid.exists());
        // Junk.
        fs::write(&p.pid, "not a number").unwrap();
        assert!(clean_stale(&p).unwrap()[0].contains("no process number"));
        // A live `tadpoled`: a script named tadpoled waiting on our input pipe.
        let bin = t.path().join("tadpoled");
        fs::write(&bin, "#!/bin/sh\nread line\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        let live = crate::test_child::TestChild::spawn(Command::new(&bin).stdin(Stdio::piped()));
        fs::write(&p.pid, format!("{}\n", live.id())).unwrap();
        let cleaned = clean_stale(&p).unwrap();
        drop(live);
        assert!(cleaned.is_empty(), "{cleaned:?}");
        assert!(p.pid.exists());
    }

    #[test]
    fn nothing_to_clean_is_a_quiet_no_op() {
        let t = tempfile::tempdir().unwrap();
        assert!(clean_stale(&paths_in(t.path())).unwrap().is_empty());
    }
}
