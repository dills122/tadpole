//! Small questions to the file system: what is at a path, and whether an error
//! or a volume says the disk is full.
//!
//! [`exists`] reads "cannot tell" (permissions, I/O) as "nothing there". A caller
//! that would delete on the answer needs more proof than that.

use std::fs::{self, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

pub(in crate::clone) fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// The path with symlinks resolved as far as it exists.
pub(in crate::clone) fn canon(p: &Path) -> PathBuf {
    if let Ok(c) = p.canonicalize() {
        return c;
    }
    match (p.parent(), p.file_name()) {
        (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => canon(parent).join(name),
        _ => p.to_path_buf(),
    }
}

pub(super) fn nearest_existing(p: &Path) -> PathBuf {
    let mut cur = p.to_path_buf();
    while !cur.exists() {
        match cur.parent() {
            Some(parent) => cur = parent.to_path_buf(),
            None => break,
        }
    }
    cur
}

/// Whether the volume holding `dir` cannot allocate `bytes` more. Asks the
/// file system to reserve the space for a scratch file in `dir` (no data is
/// written) and removes the file again. `statvfs` free space overstates what
/// APFS will really hand out, so it is not used for this.
pub(super) fn lacks_room(dir: &Path, bytes: u64) -> bool {
    if bytes == 0 {
        return false;
    }
    let path = dir.join(".room-probe");
    let Ok(file) = OpenOptions::new().write(true).create_new(true).open(&path) else {
        return false;
    };
    let mut store = libc::fstore_t {
        fst_flags: libc::F_ALLOCATEALL,
        fst_posmode: libc::F_PEOFPOSMODE,
        fst_offset: 0,
        fst_length: bytes.min(i64::MAX as u64) as libc::off_t,
        fst_bytesalloc: 0,
    };
    // SAFETY: F_PREALLOCATE reads and writes a `fstore_t`; `store` is one.
    let rc = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_PREALLOCATE, &mut store) };
    let full = rc == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ENOSPC);
    drop(file);
    let _ = fs::remove_file(&path);
    full
}

pub(in crate::clone) fn is_enospc(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(libc::ENOSPC | libc::EDQUOT))
}
