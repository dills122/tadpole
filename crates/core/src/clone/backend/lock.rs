//! The per-repository lock: an `flock` on `<common>/tadpole/lock`, so it holds
//! across threads and processes and goes when its owner dies.
//!
//! It is held while a creation registers its worktree, and again for the moment
//! a hidden build takes its final name. Cloning never runs under it, so several
//! creations proceed in parallel.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::path::Path;

use crate::clone::journal::{ensure_state_dirs, state_dir};
use crate::types::BackendError;

pub(in crate::clone) struct RepoLock {
    _file: File,
}

impl RepoLock {
    /// Blocks until this process holds the repository's exclusive `flock`.
    /// Released when dropped, including when the process dies.
    pub(in crate::clone) fn acquire(common: &Path) -> Result<Self, BackendError> {
        let dir = state_dir(common);
        let io = |context: &str| {
            let context = context.to_owned();
            move |e: io::Error| BackendError::Io {
                kind: e.kind(),
                context,
            }
        };
        ensure_state_dirs(common).map_err(io("create state directory"))?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("lock"))
            .map_err(io("open repository lock"))?;
        loop {
            // SAFETY: valid descriptor owned by `file`.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
            if rc == 0 {
                return Ok(Self { _file: file });
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(io("take repository lock")(e));
            }
        }
    }
}
