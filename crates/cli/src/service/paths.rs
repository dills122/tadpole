//! The files of one service and the directory they are in. Only names: nothing here creates or
//! opens a file.

use std::path::{Path, PathBuf};

use super::local;
use crate::error::CliError;

/// Longest Unix socket path macOS accepts is 103 bytes plus the terminator.
const MAX_SOCKET_PATH: usize = 100;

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

pub(super) fn explain(paths: &Paths) -> String {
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

pub(super) fn check_socket_len(paths: &Paths) -> Result<(), CliError> {
    if paths.socket.as_os_str().len() > MAX_SOCKET_PATH {
        return Err(local(format!(
            "The socket path {} is too long for a Unix socket (limit about 100 bytes).\n\
             Choose a shorter directory with --dir.",
            paths.socket.display()
        )));
    }
    Ok(())
}
