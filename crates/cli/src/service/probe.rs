//! What is there: does a service run for this directory, and is its launchd agent installed?
//!
//! `clean_stale` is the only function here that deletes, and it deletes two files at most:
//!
//! - the socket, when it is a socket and refuses a connection. One that answers is left. When
//!   it cannot tell, or something else is at that path, it leaves it and returns an error;
//! - the pid file, when it names no running `tadpoled`.
//!
//! The number in a pid file may belong to another program by now. `stop` therefore takes it from
//! `running_pid`, which gives it only when `ps` shows a `tadpoled` under that number.
//!
//! When `ps` fails, `is_our_daemon` says no, and `clean_stale` deletes the pid file even if the
//! service is alive (#1085). `daemon_identity` keeps the two cases apart; `setup` uses that.

use std::fs;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::paths::Paths;
use super::{local, DAEMON_NAME};
use crate::error::CliError;
use crate::launchd::{self, AgentEnv, SERVICE_LABEL};

pub(super) fn can_connect(socket: &Path) -> bool {
    UnixStream::connect(socket).is_ok()
}

/// The process ids in the pid file that are alive and are a `tadpoled`.
pub(super) fn running_pid(paths: &Paths) -> Option<u32> {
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

pub(super) fn alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// The launchd agent for this service directory, if one of ours is installed for it and this
/// account may use it (macOS, not root). Returns the plist text.
pub(super) fn agent_for(env: &AgentEnv, paths: &Paths) -> Option<String> {
    env.guard().ok()?;
    let plist = env.plist_path(SERVICE_LABEL)?;
    let text = launchd::read_ours(&plist).ok().flatten()?;
    text.contains(&format!("<string>{}</string>", paths.socket.display()))
        .then_some(text)
}

/// Remove what a service that died left behind: a socket nobody listens on and a pid file
/// that names no running `tadpoled`. A live socket or a live daemon's pid file is never
/// touched, and neither is anything that is not a socket. Returns what it removed.
pub(super) fn clean_stale(paths: &Paths) -> Result<Vec<String>, CliError> {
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

pub(super) fn wait_for_socket(socket: &Path, wait: Duration) -> bool {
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
