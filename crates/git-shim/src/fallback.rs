//! Fail open: the next real `git` when the shim has no usable pin.
//!
//! A shim first on a login shell's `PATH` sits in front of every tool's Git.
//! If its config is lost or wrong, refusing to run would break Git for the
//! whole machine, so the shim runs the next `git` instead and does nothing else.
//!
//! The search never picks the shim: it skips any `PATH` entry whose `git` is
//! the same file (device and inode) as the running executable, and any entry
//! that is the executable's own directory. A copy of the shim with its own
//! inode is not recognised; the recursion guard ends that chain.

use std::ffi::OsStr;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Tried after `PATH`, in order, when `PATH` holds nothing usable.
pub const FIXED_FALLBACKS: &[&str] = &["/usr/bin/git"];

/// True when both paths name the same file (symlinks followed).
pub fn is_same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

/// An existing regular file with an execute bit (symlinks followed).
pub fn is_runnable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

fn same_dir(a: &Path, b: &Path) -> bool {
    a == b
        || match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
}

/// The first `git` on `path_var`, then on `fixed`, that is runnable and is not
/// the shim `exe`. Empty `PATH` entries are skipped.
pub fn find_with(path_var: Option<&OsStr>, exe: Option<&Path>, fixed: &[&str]) -> Option<PathBuf> {
    let exe_dir = exe.and_then(Path::parent);
    let usable = |candidate: &Path| {
        is_runnable(candidate) && !exe.is_some_and(|exe| is_same_file(candidate, exe))
    };
    if let Some(path_var) = path_var {
        for dir in std::env::split_paths(path_var) {
            if dir.as_os_str().is_empty() || exe_dir.is_some_and(|d| same_dir(&dir, d)) {
                continue;
            }
            let candidate = dir.join("git");
            if usable(&candidate) {
                return Some(candidate);
            }
        }
    }
    fixed.iter().map(PathBuf::from).find(|c| usable(c))
}

/// [`find_with`] on the process's `PATH` and [`FIXED_FALLBACKS`].
pub fn find(exe: Option<&Path>) -> Option<PathBuf> {
    find_with(std::env::var_os("PATH").as_deref(), exe, FIXED_FALLBACKS)
}

/// The refusal printed when there is nothing to fall back to.
pub fn none_found_message(why: &str) -> String {
    format!("treepool git shim is not configured ({why}) and no other git was found on PATH")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::fs;

    fn exe_file(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        fs::write(&p, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    fn join(dirs: &[&Path]) -> OsString {
        std::env::join_paths(dirs).unwrap()
    }

    #[test]
    fn picks_the_first_runnable_git_on_path() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let first = exe_file(&a, "git");
        exe_file(&b, "git");
        let shim = exe_file(t.path(), "shim");
        assert_eq!(
            find_with(Some(&join(&[&a, &b])), Some(&shim), &[]),
            Some(first)
        );
    }

    #[test]
    fn skips_the_shim_by_inode_by_directory_and_non_runnable_entries() {
        let t = tempfile::tempdir().unwrap();
        let (own, link, plain) = (
            t.path().join("own"),
            t.path().join("link"),
            t.path().join("plain"),
        );
        for d in [&own, &link, &plain] {
            fs::create_dir_all(d).unwrap();
        }
        let shim = exe_file(&own, "git");
        fs::hard_link(&shim, link.join("git")).unwrap(); // same inode elsewhere
        fs::write(plain.join("git"), "x").unwrap(); // not executable
        let real_dir = t.path().join("real");
        fs::create_dir_all(&real_dir).unwrap();
        let real = exe_file(&real_dir, "git");
        let path = join(&[&own, &link, &plain, Path::new(""), &real_dir]);
        assert_eq!(find_with(Some(&path), Some(&shim), &[]), Some(real));
    }

    #[test]
    fn a_symlink_to_the_shim_is_skipped_and_a_directory_named_git_is_not_runnable() {
        let t = tempfile::tempdir().unwrap();
        let (own, via, dirs) = (
            t.path().join("own"),
            t.path().join("via"),
            t.path().join("dirs"),
        );
        for d in [&own, &via, &dirs] {
            fs::create_dir_all(d).unwrap();
        }
        let shim = exe_file(&own, "git");
        std::os::unix::fs::symlink(&shim, via.join("git")).unwrap();
        fs::create_dir_all(dirs.join("git")).unwrap();
        assert_eq!(
            find_with(Some(&join(&[&via, &dirs])), Some(&shim), &[]),
            None
        );
    }

    #[test]
    fn only_the_shim_on_path_falls_to_the_fixed_list_and_then_to_nothing() {
        let t = tempfile::tempdir().unwrap();
        let shim = exe_file(t.path(), "git");
        let fx = t.path().join("fx");
        fs::create_dir_all(&fx).unwrap();
        let fixed = exe_file(&fx, "fixed-git-for-test");
        let fixed_str = fixed.to_str().unwrap();
        let found = find_with(Some(&join(&[t.path()])), Some(&shim), &[fixed_str]);
        assert_eq!(found, Some(fixed.clone()));
        fs::remove_file(&fixed).unwrap();
        assert_eq!(
            find_with(Some(&join(&[t.path()])), Some(&shim), &[fixed_str]),
            None
        );
        // A fixed entry that is the shim itself is not used either.
        let shim_str = shim.to_str().unwrap();
        assert_eq!(find_with(None, Some(&shim), &[shim_str]), None);
    }

    #[test]
    fn an_unknown_exe_still_finds_a_git() {
        let t = tempfile::tempdir().unwrap();
        let git = exe_file(t.path(), "git");
        assert_eq!(find_with(Some(&join(&[t.path()])), None, &[]), Some(git));
    }

    #[test]
    fn the_refusal_names_the_cause() {
        let m = none_found_message("cannot read /x: NotFound");
        assert!(m.contains("not configured") && m.contains("cannot read /x"));
        assert!(m.contains("no other git"));
    }
}
