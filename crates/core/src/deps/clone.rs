//! The three filesystem primitives of Tier B behind one trait, so tests can inject a full
//! disk, a writer that wins a race, or another volume without touching a real one.
//!
//! * `clonefile(2)` of a whole directory (`CLONE_NOFOLLOW`): a copy-on-write snapshot, same
//!   volume only.
//! * `renamex_np(..., RENAME_EXCL)`: an atomic move that **fails if the name exists**.
//! * the volume question: device number and whether the filesystem is APFS.

use std::ffi::CString;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// `CLONE_NOFOLLOW` from `<sys/clonefile.h>`: a symlink at the source is cloned as a link.
const CLONE_NOFOLLOW: u32 = 0x0001;

extern "C" {
    fn clonefile(src: *const libc::c_char, dst: *const libc::c_char, flags: u32) -> libc::c_int;
}

/// What the filesystem says about a path's volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeInfo {
    pub dev: u64,
    pub apfs: bool,
}

/// The operations the seed store performs on the real filesystem.
pub trait FsOps {
    /// Device and filesystem type of `p` (which must exist).
    fn volume(&self, p: &Path) -> io::Result<VolumeInfo>;
    /// Clones directory `src` to the new name `dst` (which must not exist), recursively.
    fn clone_dir(&self, src: &Path, dst: &Path) -> io::Result<()>;
    /// Renames `from` to `to`; fails with `AlreadyExists` if `to` exists. Never replaces.
    fn rename_excl(&self, from: &Path, to: &Path) -> io::Result<()>;
}

/// The real thing.
#[derive(Debug, Default, Clone, Copy)]
pub struct SysOps;

fn cstr(p: &Path) -> io::Result<CString> {
    CString::new(p.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path has a NUL"))
}

impl FsOps for SysOps {
    fn volume(&self, p: &Path) -> io::Result<VolumeInfo> {
        let dev = std::fs::metadata(p)?.dev();
        let c = cstr(p)?;
        let mut st = std::mem::MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: `c` is a valid NUL-terminated path and `st` a valid out pointer.
        if unsafe { libc::statfs(c.as_ptr(), st.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: statfs succeeded and initialised `st`.
        let st = unsafe { st.assume_init() };
        // SAFETY: `f_fstypename` is a NUL-terminated array filled in by the kernel.
        let name = unsafe { std::ffi::CStr::from_ptr(st.f_fstypename.as_ptr()) };
        Ok(VolumeInfo {
            dev,
            apfs: name.to_bytes() == b"apfs",
        })
    }

    fn clone_dir(&self, src: &Path, dst: &Path) -> io::Result<()> {
        let (s, d) = (cstr(src)?, cstr(dst)?);
        // SAFETY: two valid NUL-terminated paths.
        if unsafe { clonefile(s.as_ptr(), d.as_ptr(), CLONE_NOFOLLOW) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    fn rename_excl(&self, from: &Path, to: &Path) -> io::Result<()> {
        let (f, t) = (cstr(from)?, cstr(to)?);
        // SAFETY: two valid NUL-terminated paths.
        let rc = unsafe { libc::renamex_np(f.as_ptr(), t.as_ptr(), libc::RENAME_EXCL) };
        if rc == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}
