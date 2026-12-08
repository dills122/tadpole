//! `treepool service start|stop`: run `treepoold` as an ordinary background child process.
//!
//! Never launchd, never a login item, never started on its own. Everything the service
//! writes lives in one directory the user can see and delete: its socket, registry, log and
//! the pid file this module keeps. The default directory is `~/Library/Application Support/Treepool`,
//! the same place the CLI and the app look for the socket, so `status` finds a service started
//! without `--dir`. `--dir` still picks another directory (tests and disposable runs).

use std::fs::{self, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::commands::Output;
use crate::error::CliError;

const DAEMON_NAME: &str = "treepoold";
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
            socket: dir.join("treepool.sock"),
            db: dir.join("registry.db"),
            log: dir.join("treepoold.log"),
            pid: dir.join("treepoold.pid"),
            dir,
        }
    }
}

/// `--dir` if given (made absolute), else the per-user location the CLI and the app look in.
pub fn resolve_dir(given: Option<&str>) -> Result<PathBuf, CliError> {
    resolve_dir_with(given, std::env::var_os("HOME").map(PathBuf::from))
}

/// The per-user service directory. The R1 rename will move this later; keep it in step with
/// `default_socket` in `main.rs` and the daemon's own default.
fn resolve_dir_with(given: Option<&str>, home: Option<PathBuf>) -> Result<PathBuf, CliError> {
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
            Ok(home.join("Library/Application Support/Treepool"))
        }
    }
}

fn local(message: String) -> CliError {
    CliError::Local(message)
}

fn can_connect(socket: &Path) -> bool {
    UnixStream::connect(socket).is_ok()
}

/// The process ids in the pid file that are alive and are a `treepoold`.
fn running_pid(paths: &Paths) -> Option<u32> {
    let pid: u32 = fs::read_to_string(&paths.pid).ok()?.trim().parse().ok()?;
    is_our_daemon(pid).then_some(pid)
}

/// Is `pid` alive and a `treepoold`? Checked by name so a recycled pid is never signalled.
fn is_our_daemon(pid: u32) -> bool {
    Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "command="])
        .output()
        .map(|o| {
            o.status.success()
                && String::from_utf8_lossy(&o.stdout)
                    .split_whitespace()
                    // argv0, or argv1 when the daemon is a script run through an interpreter.
                    .take(2)
                    .filter_map(|word| Path::new(word).file_name())
                    .any(|n| n == DAEMON_NAME)
        })
        .unwrap_or(false)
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
            "There is no `treepoold` at {}.\n\
             Build it with `cargo build --release -p treepool-daemon`, or pass --daemon <path>.",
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
        return "`treepool status` and the Tadpole app find it without any setting. Stop it with `treepool service stop`.".to_string();
    }
    format!(
        "In a terminal where you want to use it, run:\n  export TREEPOOL_SOCKET='{}'\n(or pass --socket to each command). Stop it with `treepool service stop --dir '{}'`.",
        paths.socket.display(),
        paths.dir.display()
    )
}

pub fn start(dir: Option<&str>, daemon: Option<&str>) -> Result<Output, CliError> {
    let paths = Paths::new(resolve_dir(dir)?);
    if paths.socket.as_os_str().len() > MAX_SOCKET_PATH {
        return Err(local(format!(
            "The socket path {} is too long for a Unix socket (limit about 100 bytes).\n\
             Choose a shorter directory with --dir.",
            paths.socket.display()
        )));
    }
    let json_of = |state: &str, pid: Option<u32>| {
        json!({
            "state": state, "pid": pid,
            "dir": paths.dir, "socket": paths.socket, "registry": paths.db,
            "log": paths.log, "pid_file": paths.pid,
        })
    };

    if let Some(pid) = running_pid(&paths) {
        let text = format!(
            "The Tadpole service is already running (process {pid}). Nothing was started.\n{}\n{}",
            explain(&paths),
            use_line(&paths, dir.is_none())
        );
        return Ok(Output::ok(json_of("already_running", Some(pid)), text));
    }
    if can_connect(&paths.socket) {
        let text = format!(
            "Something is already listening on {}. Nothing was started.\n\
             If it is a Tadpole service you started yourself, use it as it is.",
            paths.socket.display()
        );
        return Ok(Output::ok(json_of("already_running", None), text));
    }
    let daemon = daemon_binary(daemon)?;

    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&paths.dir)
        .map_err(|e| local(format!("Cannot create {}: {e}.", paths.dir.display())))?;
    // A socket file nobody listens on is left over from a service that stopped.
    let _ = fs::remove_file(&paths.socket);
    let _ = fs::remove_file(&paths.pid);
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
        "Started the Tadpole service (process {pid}) as a background process.\n{}\n\
         It is not a login item and not a launchd job: it ends when you stop it or restart the Mac.\n{}",
        explain(&paths),
        use_line(&paths, dir.is_none())
    );
    Ok(Output::ok(json_of("started", Some(pid)), text))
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

pub fn stop(dir: Option<&str>) -> Result<Output, CliError> {
    let paths = Paths::new(resolve_dir(dir)?);
    let json_of = |state: &str| json!({ "state": state, "dir": paths.dir, "socket": paths.socket });
    let Some(pid) = running_pid(&paths) else {
        let _ = fs::remove_file(&paths.pid);
        let note = if can_connect(&paths.socket) {
            format!(
                "A service answers on {} but this command did not start it (no pid file for a treepoold here), so it left it alone.",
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
    // Only the socket this module's directory owns.
    let _ = fs::remove_file(&paths.socket);
    Ok(Output::ok(
        json_of("stopped"),
        format!(
            "Stopped the Tadpole service (process {pid}).\nIts files stay in {} (registry, log); delete the directory to remove them.\nRepositories are untouched; plain Git keeps working.",
            paths.dir.display()
        ),
    ))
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
        assert_eq!(d, home.join("Library/Application Support/Treepool"));
        // The socket the service opens is the one `default_socket` in main.rs looks for.
        assert_eq!(
            Paths::new(d).socket,
            home.join("Library/Application Support/Treepool/treepool.sock")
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
}
