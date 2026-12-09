//! Test helpers shared by the inventory and measure tests: deterministic
//! bytes, synced writes, a `clonefile` shim and an isolated APFS volume that
//! skips (or, with the require variable set, fails) when `hdiutil` cannot make one.

use std::ffi::CString;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use tadpole_conformance::physical::{IsolatedVolume, REQUIRE_VOLUME_ENV};

/// Deterministic incompressible-looking bytes (xorshift); no real data.
pub fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

pub fn write_synced(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut f = File::create(path).unwrap();
    f.write_all(bytes).unwrap();
    f.sync_all().unwrap();
}

/// `clonefile(2)` of `src` to `dst`, creating `dst`'s parent.
pub fn clone_path(src: &Path, dst: &Path) {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let s = CString::new(src.as_os_str().as_bytes()).unwrap();
    let d = CString::new(dst.as_os_str().as_bytes()).unwrap();
    // SAFETY: both are valid NUL-terminated paths.
    let rc = unsafe { libc::clonefile(s.as_ptr(), d.as_ptr(), 0) };
    assert_eq!(rc, 0, "clonefile: {}", std::io::Error::last_os_error());
}

/// An isolated APFS volume of `size_mib` MiB, or `None` (the test returns) when
/// `hdiutil` cannot make one. With `REQUIRE_VOLUME_ENV=1` that is a failure.
pub fn volume_or_skip(test: &str, size_mib: u64) -> Option<IsolatedVolume> {
    match IsolatedVolume::create(size_mib) {
        Ok(v) => Some(v),
        Err(e) => {
            if std::env::var(REQUIRE_VOLUME_ENV).as_deref() == Ok("1") {
                panic!("{test}: isolated APFS image required by {REQUIRE_VOLUME_ENV}=1 but hdiutil failed: {e}");
            }
            eprintln!(
                "SKIPPED {test}: cannot create isolated APFS image ({e}). Set {REQUIRE_VOLUME_ENV}=1 to make this a failure."
            );
            None
        }
    }
}
