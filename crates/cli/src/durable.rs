//! Placing a file so a power loss cannot leave it empty (#515, #519).
//!
//! A file written to a temporary name and renamed over its target is only safe if its bytes
//! reach the disk before the rename does: without that, a power loss can keep the rename and
//! lose the data, and leave an empty file under the real name [inferred: APFS does not promise
//! that order without a full sync; unverified on a real Mac]. An empty `~/.tadpole/shimbin/git`
//! first on PATH runs as an empty shell script, so `git commit` exits 0 and does nothing
//! [measured 2026-12-09, audit C finding F3]. So every placement here is:
//!
//! 1. write the temporary file and set its mode,
//! 2. flush it to disk (`sync_all`, which on macOS issues `F_FULLFSYNC`),
//! 3. rename it over the target,
//! 4. flush the folder, so the rename itself is on disk.
//!
//! Tests see each flush and rename through a per-thread event log (test builds only), so a
//! call site that stops syncing fails a test.

use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

#[cfg(test)]
thread_local! {
    static FAIL_SYNC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static EVENTS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Note what just happened (test builds only; the closure is never run otherwise).
#[inline]
fn note(_what: impl FnOnce() -> String) {
    #[cfg(test)]
    EVENTS.with(|e| e.borrow_mut().push(_what()));
}

/// The flushes and renames this thread made since the last call, oldest first.
#[cfg(test)]
pub(crate) fn take_events() -> Vec<String> {
    EVENTS.with(|e| std::mem::take(&mut *e.borrow_mut()))
}

/// Exclusively create `tmp`, give it `mode`, write `bytes`, and flush it to disk.
/// A planted link or stale temporary file is never opened or truncated.
pub(crate) fn write_synced(tmp: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(tmp)?;
    // Clean up only after exclusive creation, and only while the name
    // still points at our open file. The bytes may be a private profile.
    write_and_sync(&mut f, bytes, mode).inspect_err(|_| {
        if let (Ok(ours), Ok(now)) = (f.metadata(), fs::symlink_metadata(tmp)) {
            if (ours.dev(), ours.ino()) == (now.dev(), now.ino()) {
                let _ = fs::remove_file(tmp);
            }
        }
    })?;
    note(|| format!("sync {}", tmp.display()));
    Ok(())
}

fn write_and_sync(f: &mut fs::File, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    f.set_permissions(fs::Permissions::from_mode(mode))?;
    f.write_all(bytes)?;
    #[cfg(test)]
    if FAIL_SYNC.with(|fail| fail.replace(false)) {
        return Err(std::io::ErrorKind::StorageFull.into());
    }
    f.sync_all()
}

/// Rename `tmp` (already flushed by [`write_synced`]) over `target`, then flush the folder
/// holding `target` so the new name is on disk too.
pub(crate) fn rename_synced(tmp: &Path, target: &Path) -> std::io::Result<()> {
    fs::rename(tmp, target)?;
    note(|| format!("rename {} -> {}", tmp.display(), target.display()));
    let dir = match target.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    fs::File::open(dir)?.sync_all()?;
    note(|| format!("sync dir {}", dir.display()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_failure_removes_only_our_temporary_copy() {
        let home = tempfile::tempdir().unwrap();
        let tmp = home.path().join(".profile.tmp");
        FAIL_SYNC.with(|fail| fail.set(true));
        assert!(write_synced(&tmp, b"private profile", 0o600).is_err());
        assert!(!tmp.exists());
        fs::write(&tmp, "other").unwrap();
        assert!(write_synced(&tmp, b"private profile", 0o600).is_err());
        assert_eq!(fs::read(&tmp).unwrap(), b"other");
    }

    #[test]
    fn a_planted_temporary_link_cannot_truncate_or_chmod_an_outside_file() {
        let home = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let target = outside.path().join("keep");
        fs::write(&target, "keep these bytes").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o666)).unwrap();
        let tmp = home.path().join(".git.tmp");
        std::os::unix::fs::symlink(&target, &tmp).unwrap();
        assert!(write_synced(&tmp, b"new", 0o755).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"keep these bytes");
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o666
        );
        fs::remove_file(&tmp).unwrap();
        fs::hard_link(&target, &tmp).unwrap();
        assert!(write_synced(&tmp, b"new", 0o755).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"keep these bytes");
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o666
        );
    }

    #[test]
    fn the_file_is_flushed_before_the_rename_and_the_folder_after_it() {
        let dir = tempfile::tempdir().unwrap();
        let (tmp, target) = (dir.path().join(".x.tmp"), dir.path().join("x"));
        std::fs::write(&target, "old").unwrap();
        take_events();
        write_synced(&tmp, b"new", 0o640).unwrap();
        rename_synced(&tmp, &target).unwrap();
        assert_eq!(
            take_events(),
            [
                format!("sync {}", tmp.display()),
                format!("rename {} -> {}", tmp.display(), target.display()),
                format!("sync dir {}", dir.path().display()),
            ]
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert_eq!(
            std::fs::metadata(&target).unwrap().permissions().mode() & 0o7777,
            0o640
        );
        assert!(!tmp.exists());
    }
}
