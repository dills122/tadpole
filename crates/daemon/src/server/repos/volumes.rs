//! What the service can say about the volumes that hold repositories.
//!
//! Asking reads the disk. `repos.list` asks with no lock held, `refresh_attention` with only
//! the attention list's lock, and `diagnostics.status` with the registry locked.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Value};

use crate::enroll::{reach, Reach};
use crate::registry::RepoRecord;

/// What the daemon can say about a volume, from the repositories that live on it.
pub(super) struct VolumeInfo {
    pub(super) id: String,
    mount_path: PathBuf,
    pub(super) online: bool,
    apfs: Option<bool>,
    pub(super) free_bytes: Option<u64>,
}

impl VolumeInfo {
    pub(super) fn to_value(&self) -> Value {
        json!({
            "id": self.id,
            "mount_path": self.mount_path.to_string_lossy(),
            "online": self.online,
            "apfs": self.apfs,
            "free_bytes": self.free_bytes,
        })
    }
}

/// Mount point, file system and free bytes of the volume holding `path`, if it can be
/// asked. Read-only.
#[cfg(target_os = "macos")]
fn statfs_of(path: &Path) -> Option<(PathBuf, bool, u64)> {
    use std::ffi::{CStr, CString, OsStr};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let c = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut s = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `c` is a valid NUL-terminated path and `s` is a valid out pointer; the
    // struct is only read after statfs reports success.
    let s = unsafe {
        if libc::statfs(c.as_ptr(), s.as_mut_ptr()) != 0 {
            return None;
        }
        s.assume_init()
    };
    // SAFETY: statfs fills both name fields with NUL-terminated strings.
    let (mount, fstype) = unsafe {
        (
            CStr::from_ptr(s.f_mntonname.as_ptr()).to_bytes().to_vec(),
            CStr::from_ptr(s.f_fstypename.as_ptr()).to_bytes().to_vec(),
        )
    };
    let free = u64::from(s.f_bsize).saturating_mul(s.f_bavail);
    Some((
        PathBuf::from(std::ffi::OsString::from_vec(mount)),
        OsStr::from_bytes(&fstype) == "apfs",
        free,
    ))
}

#[cfg(not(target_os = "macos"))]
fn statfs_of(_path: &Path) -> Option<(PathBuf, bool, u64)> {
    None
}

/// Free bytes on the volume holding `path`, if it can be asked. Read-only.
pub(in crate::server) fn free_bytes_of(path: &Path) -> Option<u64> {
    statfs_of(path).map(|(_, _, free)| free)
}

/// Where a volume's free bytes come from. The daemon asks the kernel; tests pass a fake.
pub(in crate::server) type FreeFn = Arc<dyn Fn(&Path) -> Option<u64> + Send + Sync>;

fn volume_info(repo: &RepoRecord, free: Option<&FreeFn>) -> VolumeInfo {
    let mut info = volume_info_from_kernel(repo);
    if let (Some(free), true) = (free, info.online) {
        info.free_bytes = free(&repo.common_dir);
    }
    info
}

fn volume_info_from_kernel(repo: &RepoRecord) -> VolumeInfo {
    let online = reach(repo) != Reach::VolumeOffline;
    if online {
        // The nearest existing ancestor is on the repository's volume (reach checked it
        // for a vanished path; a present path is on it by definition).
        let mut probe = Some(repo.common_dir.as_path());
        while let Some(p) = probe {
            if p.exists() {
                if let Some((mount_path, apfs, free)) = statfs_of(p) {
                    return VolumeInfo {
                        id: repo.volume_key(),
                        mount_path,
                        online: true,
                        apfs: Some(apfs),
                        free_bytes: Some(free),
                    };
                }
                break;
            }
            probe = p.parent();
        }
    }
    // Offline, or not askable. The mount point is a best guess from the path.
    let mount_path = repo
        .common_dir
        .strip_prefix("/Volumes")
        .ok()
        .and_then(|rest| rest.components().next())
        .map_or_else(
            || PathBuf::from("/"),
            |name| Path::new("/Volumes").join(name),
        );
    VolumeInfo {
        id: repo.volume_key(),
        mount_path,
        online,
        apfs: None,
        free_bytes: None,
    }
}

/// One entry per volume that holds an enrolled repository, ordered by id. When several
/// repositories share a volume, one that could be asked wins.
pub(super) fn volumes_of(repos: &[RepoRecord], free: Option<&FreeFn>) -> Vec<VolumeInfo> {
    let mut out: Vec<VolumeInfo> = Vec::new();
    for repo in repos {
        let info = volume_info(repo, free);
        match out.iter_mut().find(|v| v.id == info.id) {
            Some(existing) if !existing.online && info.online => *existing = info,
            Some(_) => {}
            None => out.push(info),
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}
