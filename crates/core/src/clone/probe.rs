//! Volume probe (backlog item 1.1).
//!
//! Answers one question about a path: can this volume host clone-backed worktrees?
//! The answer is a [`Capability`] from the frozen contract. Internally the probe
//! keeps `{ apfs, clone_ok, volume_id }` and maps it:
//!
//! | apfs | clone test | `Support` |
//! |---|---|---|
//! | no | not run | `Unsupported(NotApfs)` |
//! | yes | `clonefile` works | `Supported` |
//! | yes | `clonefile` says unsupported | `Unsupported(CloneUnsupported)` |
//! | yes | could not run (read-only, no space, permissions) | `Unknown` |
//!
//! A path that cannot be examined at all (missing, unmounted, unreadable) is
//! `Err(BackendError::VolumeOffline)`. That is a statement about this call only:
//! callers must never read it as "the worktree is gone" or prune anything on it.
//!
//! Cross-volume is a property of a pair of paths, so it lives in
//! [`probe_same_volume`], not [`probe`].
//!
//! The clone test creates a private scratch directory inside the probed directory
//! (it must be on the same volume), writes a few bytes, clones them and removes the
//! directory again, also on failure. Nothing else in the probed directory is read.

use crate::types::{BackendError, Capability, Support, UnsupportedReason, VolumeId};
use std::ffi::CStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Internal probe result. `clone_ok` is `None` when the clone test could not run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProbeResult {
    pub apfs: bool,
    pub clone_ok: Option<bool>,
    pub volume_id: VolumeId,
}

impl ProbeResult {
    fn capability(self) -> Capability {
        let support = if !self.apfs {
            Support::Unsupported(UnsupportedReason::NotApfs)
        } else {
            match self.clone_ok {
                Some(true) => Support::Supported,
                Some(false) => Support::Unsupported(UnsupportedReason::CloneUnsupported),
                None => Support::Unknown,
            }
        };
        Capability {
            volume: self.volume_id,
            support,
        }
    }
}

/// Probes the volume `path` lives on. A file path probes its parent directory.
pub fn probe(path: &Path) -> Result<Capability, BackendError> {
    probe_raw(path).map(ProbeResult::capability)
}

/// Probes `dst` and also requires `src` to be on the same volume.
///
/// A problem with `dst` itself (not APFS, clone refused, unknown) is reported first.
/// Otherwise `Unsupported(CrossVolume)` (with `dst`'s volume) when the volumes differ.
/// If either path cannot be examined the result is `Err(VolumeOffline)`.
pub fn probe_same_volume(src: &Path, dst: &Path) -> Result<Capability, BackendError> {
    let s = probe_raw(src)?;
    let d = probe_raw(dst)?;
    let cap = d.capability();
    if cap.support == Support::Supported && s.volume_id != d.volume_id {
        return Ok(Capability {
            volume: d.volume_id,
            support: Support::Unsupported(UnsupportedReason::CrossVolume),
        });
    }
    Ok(cap)
}

pub(crate) fn probe_raw(path: &Path) -> Result<ProbeResult, BackendError> {
    let meta = fs::metadata(path).map_err(|_| BackendError::VolumeOffline)?;
    let dir: PathBuf = if meta.is_dir() {
        path.to_path_buf()
    } else {
        match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        }
    };
    let volume_id = VolumeId(meta.dev());
    let apfs = fs_is_apfs(&dir)?;
    let clone_ok = if apfs { clone_test(&dir) } else { Some(false) };
    Ok(ProbeResult {
        apfs,
        clone_ok,
        volume_id,
    })
}

fn fs_is_apfs(dir: &Path) -> Result<bool, BackendError> {
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes())
        .map_err(|_| BackendError::VolumeOffline)?;
    let mut st = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `c` is a valid NUL-terminated path and `st` is a valid out pointer.
    let rc = unsafe { libc::statfs(c.as_ptr(), st.as_mut_ptr()) };
    if rc != 0 {
        return Err(BackendError::VolumeOffline);
    }
    // SAFETY: statfs succeeded, so the struct is initialized.
    let st = unsafe { st.assume_init() };
    // SAFETY: f_fstypename is a NUL-terminated C string inside the struct.
    let name = unsafe { CStr::from_ptr(st.f_fstypename.as_ptr()) };
    Ok(name.to_bytes() == b"apfs")
}

/// Removes the scratch directory on drop, on every path out of the clone test.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// `Some(true)` clone worked, `Some(false)` the volume refuses clones, `None` the
/// test could not run (read-only, no space, permissions): the answer is unknown.
fn clone_test(dir: &Path) -> Option<bool> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let name = format!(
        ".treepool-probe-{}-{}-{}",
        std::process::id(),
        nanos,
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let scratch = dir.join(name);
    fs::DirBuilder::new().mode(0o700).create(&scratch).ok()?;
    let _guard = Scratch(scratch.clone());

    let src = scratch.join("a");
    let dst = scratch.join("b");
    let payload = [0x5a_u8; 4096];
    fs::write(&src, payload).ok()?;

    let csrc = std::ffi::CString::new(src.as_os_str().as_bytes()).ok()?;
    let cdst = std::ffi::CString::new(dst.as_os_str().as_bytes()).ok()?;
    // SAFETY: both are valid NUL-terminated paths.
    let rc = unsafe { libc::clonefile(csrc.as_ptr(), cdst.as_ptr(), 0) };
    if rc == 0 {
        // Confirm the clone is a real, same-size file.
        return Some(fs::metadata(&dst).is_ok_and(|m| m.len() == payload.len() as u64));
    }
    match io::Error::last_os_error().raw_os_error() {
        Some(libc::ENOTSUP) => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Support, UnsupportedReason};
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::PathBuf;
    use std::process::Command;
    use tempfile::TempDir;

    /// A disk image mounted inside a temp dir. Detached on drop, including on panic.
    struct Image {
        mount: PathBuf,
        // Dropped after `Drop::drop` has detached.
        _dir: TempDir,
    }

    impl Image {
        fn attach(fs_name: &str) -> Image {
            let dir = tempfile::Builder::new()
                .prefix("tp-img-")
                .tempdir()
                .unwrap();
            let img = dir.path().join("vol.dmg");
            let mount = dir.path().join("mnt");
            fs::create_dir(&mount).unwrap();
            let st = Command::new("hdiutil")
                .args(["create", "-quiet", "-size", "16m", "-fs", fs_name])
                .args(["-volname", "tpprobe"])
                .arg(&img)
                .status()
                .expect("hdiutil create");
            assert!(st.success(), "hdiutil create {fs_name}");
            let st = Command::new("hdiutil")
                .args(["attach", "-quiet", "-nobrowse", "-noverify", "-mountpoint"])
                .arg(&mount)
                .arg(&img)
                .status()
                .expect("hdiutil attach");
            assert!(st.success(), "hdiutil attach {fs_name}");
            Image { mount, _dir: dir }
        }

        fn detach(&self) {
            let _ = Command::new("hdiutil")
                .args(["detach", "-quiet", "-force"])
                .arg(&self.mount)
                .status();
        }
    }

    impl Drop for Image {
        fn drop(&mut self) {
            self.detach();
        }
    }

    fn dev_of(p: &Path) -> u64 {
        fs::metadata(p).unwrap().dev()
    }

    fn scratch() -> TempDir {
        tempfile::Builder::new()
            .prefix("tp-probe-")
            .tempdir()
            .unwrap()
    }

    #[test]
    fn real_clone_in_scratch_dir_is_supported() {
        let d = scratch();
        let cap = probe(d.path()).unwrap();
        assert_eq!(cap.support, Support::Supported);
        assert_eq!(cap.volume, VolumeId(dev_of(d.path())));
        let raw = probe_raw(d.path()).unwrap();
        assert_eq!(
            raw,
            ProbeResult {
                apfs: true,
                clone_ok: Some(true),
                volume_id: VolumeId(dev_of(d.path()))
            }
        );
    }

    #[test]
    fn probe_leaves_no_trace_in_the_probed_dir() {
        let d = scratch();
        fs::write(d.path().join("keep"), b"x").unwrap();
        probe(d.path()).unwrap();
        probe(d.path()).unwrap();
        let names: Vec<_> = fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("keep")]);
    }

    #[test]
    fn probing_a_file_path_probes_its_parent_dir() {
        let d = scratch();
        let f = d.path().join("file");
        fs::write(&f, b"x").unwrap();
        assert_eq!(probe(&f).unwrap().support, Support::Supported);
    }

    #[test]
    fn hfs_image_is_unsupported_not_apfs() {
        let img = Image::attach("HFS+");
        let cap = probe(&img.mount).unwrap();
        assert_eq!(
            cap.support,
            Support::Unsupported(UnsupportedReason::NotApfs)
        );
        assert_eq!(cap.volume, VolumeId(dev_of(&img.mount)));
        let raw = probe_raw(&img.mount).unwrap();
        assert!(!raw.apfs && raw.clone_ok == Some(false));
    }

    #[test]
    fn exfat_image_is_unsupported_not_apfs() {
        let img = Image::attach("ExFAT");
        assert_eq!(
            probe(&img.mount).unwrap().support,
            Support::Unsupported(UnsupportedReason::NotApfs)
        );
    }

    #[test]
    fn other_apfs_volume_is_supported_alone_but_cross_volume_as_a_pair() {
        let img = Image::attach("APFS");
        let d = scratch();
        let alone = probe(&img.mount).unwrap();
        assert_eq!(alone.support, Support::Supported);
        assert_ne!(alone.volume, probe(d.path()).unwrap().volume);

        let pair = probe_same_volume(d.path(), &img.mount).unwrap();
        assert_eq!(
            pair.support,
            Support::Unsupported(UnsupportedReason::CrossVolume)
        );
        assert_eq!(pair.volume, alone.volume);

        let d2 = scratch();
        assert_eq!(
            probe_same_volume(d.path(), d2.path()).unwrap().support,
            Support::Supported
        );
    }

    #[test]
    fn pair_reports_the_destination_problem_when_it_is_not_apfs() {
        let img = Image::attach("HFS+");
        let d = scratch();
        assert_eq!(
            probe_same_volume(d.path(), &img.mount).unwrap().support,
            Support::Unsupported(UnsupportedReason::NotApfs)
        );
    }

    #[test]
    fn missing_path_is_volume_offline_not_a_deletion_signal() {
        let d = scratch();
        let err = probe(&d.path().join("nope/deeper")).unwrap_err();
        assert_eq!(err, BackendError::VolumeOffline);
    }

    #[test]
    fn detached_volume_path_is_volume_offline_and_nothing_is_created() {
        let img = Image::attach("APFS");
        let repo = img.mount.join("repo");
        fs::create_dir(&repo).unwrap();
        assert_eq!(probe(&repo).unwrap().support, Support::Supported);
        img.detach();
        assert_eq!(probe(&repo).unwrap_err(), BackendError::VolumeOffline);
        // The now-empty mount point on the parent volume must not gain a scratch dir.
        assert_eq!(fs::read_dir(&img.mount).unwrap().count(), 0);
    }

    #[test]
    fn unreadable_parent_is_volume_offline() {
        let d = scratch();
        let locked = d.path().join("locked");
        let inner = locked.join("inner");
        fs::create_dir_all(&inner).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let res = probe(&inner);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(res.unwrap_err(), BackendError::VolumeOffline);
    }

    #[test]
    fn read_only_dir_cannot_run_the_clone_test_so_support_is_unknown() {
        let d = scratch();
        let ro = d.path().join("ro");
        fs::create_dir(&ro).unwrap();
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
        let cap = probe(&ro);
        let raw = probe_raw(&ro);
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o755)).unwrap();
        let cap = cap.unwrap();
        assert_eq!(cap.support, Support::Unknown);
        assert_eq!(cap.volume, VolumeId(dev_of(d.path())));
        assert_eq!(raw.unwrap().clone_ok, None);
    }
}
