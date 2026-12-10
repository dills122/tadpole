//! Fail open: the next real `git` when the shim has no usable pin.
//!
//! A shim first on a login shell's `PATH` sits in front of every tool's Git.
//! If its config is lost or wrong, refusing to run would break Git for the
//! whole machine, so the shim runs the next `git` instead and does nothing else.
//!
//! The search never picks the shim: it skips any `PATH` entry whose `git` is
//! the same file (device and inode) as the running executable, and any entry
//! that is the executable's own directory. A copy of the shim with its own
//! inode is not recognised there; the recursion guard ends that chain, and past
//! its depth limit [`not_shims`] drops copies by content.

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

/// Every eligible `git`, in order: those on `path_var`, then `fixed`. Eligible
/// means runnable and not the shim `exe`, and not the same file as an earlier
/// candidate or as anything in `exclude` (a pin that already failed to run).
/// Empty `PATH` entries and the shim's own directory are skipped.
pub fn candidates_with(
    path_var: Option<&OsStr>,
    exe: Option<&Path>,
    fixed: &[&str],
    exclude: &[PathBuf],
) -> Vec<PathBuf> {
    let exe_dir = exe.and_then(Path::parent);
    let mut out: Vec<PathBuf> = Vec::new();
    let mut consider = |candidate: PathBuf| {
        let taken = |other: &PathBuf| *other == candidate || is_same_file(other, &candidate);
        if is_runnable(&candidate)
            && !exe.is_some_and(|exe| is_same_file(&candidate, exe))
            && !exclude.iter().any(taken)
            && !out.iter().any(taken)
        {
            out.push(candidate);
        }
    };
    if let Some(path_var) = path_var {
        for dir in std::env::split_paths(path_var) {
            if dir.as_os_str().is_empty() || exe_dir.is_some_and(|d| same_dir(&dir, d)) {
                continue;
            }
            consider(dir.join("git"));
        }
    }
    for f in fixed {
        consider(PathBuf::from(f));
    }
    out
}

/// [`candidates_with`] on the process's `PATH` and [`FIXED_FALLBACKS`].
pub fn candidates(exe: Option<&Path>, exclude: &[PathBuf]) -> Vec<PathBuf> {
    candidates_with(
        std::env::var_os("PATH").as_deref(),
        exe,
        FIXED_FALLBACKS,
        exclude,
    )
}

/// True when both files hold the same bytes: a copy of the shim under another
/// inode. Any read error counts as "not the same".
pub fn same_contents(a: &Path, b: &Path) -> bool {
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(ma), Ok(mb)) if ma.len() == mb.len() => {
            matches!((std::fs::read(a), std::fs::read(b)), (Ok(x), Ok(y)) if x == y)
        }
        _ => false,
    }
}

/// True when a shim config (`git-shim.conf`) sits next to `candidate`: an
/// installed shim, whatever its build.
fn beside_a_shim_config(candidate: &Path) -> bool {
    std::fs::symlink_metadata(candidate.with_file_name(crate::config::CONFIG_FILE)).is_ok()
}

/// `candidates` without any that is a shim: the same file or the same bytes as
/// `exe`, or a `git` with a shim config next to it. Used only past the recursion
/// guard's depth limit (audit C F10), where reading whole files is affordable.
pub fn not_shims(candidates: Vec<PathBuf>, exe: Option<&Path>) -> Vec<PathBuf> {
    candidates
        .into_iter()
        .filter(|c| {
            !beside_a_shim_config(c)
                && !exe.is_some_and(|exe| is_same_file(c, exe) || same_contents(c, exe))
        })
        .collect()
}

/// Calls `run` on each candidate until it succeeds. `run` is an `exec`, so it
/// returns only when the program could not be started; the next candidate is
/// then tried. Returns each failure, in order, when every candidate failed
/// (empty when there was no candidate).
pub fn try_each(
    candidates: &[PathBuf],
    mut run: impl FnMut(&Path) -> std::io::Error,
) -> Vec<(PathBuf, std::io::Error)> {
    candidates.iter().map(|c| (c.clone(), run(c))).collect()
}

/// The refusal printed when nothing could be run: `why` is the lost pin,
/// `failures` the candidates that were tried and could not start.
pub fn none_found_message(why: &str, failures: &[(PathBuf, std::io::Error)]) -> String {
    if failures.is_empty() {
        return format!(
            "tadpole git shim is not configured ({why}) and no other git was found on PATH"
        );
    }
    let tried: Vec<String> = failures
        .iter()
        .map(|(p, e)| format!("{}: {e}", p.display()))
        .collect();
    format!(
        "tadpole git shim is not configured ({why}) and no other git could be run ({})",
        tried.join("; ")
    )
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

    fn first(p: Option<&OsStr>, exe: Option<&Path>, fixed: &[&str]) -> Option<PathBuf> {
        candidates_with(p, exe, fixed, &[]).into_iter().next()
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
            candidates_with(Some(&join(&[&a, &b])), Some(&shim), &[], &[])
                .first()
                .cloned(),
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
        assert_eq!(first(Some(&path), Some(&shim), &[]), Some(real));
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
        assert_eq!(first(Some(&join(&[&via, &dirs])), Some(&shim), &[]), None);
    }

    #[test]
    fn only_the_shim_on_path_falls_to_the_fixed_list_and_then_to_nothing() {
        let t = tempfile::tempdir().unwrap();
        let shim = exe_file(t.path(), "git");
        let fx = t.path().join("fx");
        fs::create_dir_all(&fx).unwrap();
        let fixed = exe_file(&fx, "fixed-git-for-test");
        let fixed_str = fixed.to_str().unwrap();
        let found = first(Some(&join(&[t.path()])), Some(&shim), &[fixed_str]);
        assert_eq!(found, Some(fixed.clone()));
        fs::remove_file(&fixed).unwrap();
        assert_eq!(
            first(Some(&join(&[t.path()])), Some(&shim), &[fixed_str]),
            None
        );
        // A fixed entry that is the shim itself is not used either.
        let shim_str = shim.to_str().unwrap();
        assert_eq!(first(None, Some(&shim), &[shim_str]), None);
    }

    #[test]
    fn an_unknown_exe_still_finds_a_git() {
        let t = tempfile::tempdir().unwrap();
        let git = exe_file(t.path(), "git");
        assert_eq!(first(Some(&join(&[t.path()])), None, &[]), Some(git));
    }

    #[test]
    fn the_refusal_names_the_cause() {
        let m = none_found_message("cannot read /x: NotFound", &[]);
        assert!(m.contains("not configured") && m.contains("cannot read /x"));
        assert!(m.contains("no other git was found"));
        let failed = [(
            PathBuf::from("/a/git"),
            std::io::Error::from(std::io::ErrorKind::NotFound),
        )];
        let m = none_found_message("why", &failed);
        assert!(
            m.contains("no other git could be run") && m.contains("/a/git"),
            "{m}"
        );
    }

    #[test]
    fn every_eligible_candidate_is_listed_in_order_without_repeats_or_excluded_pins() {
        let t = tempfile::tempdir().unwrap();
        let mut dirs = Vec::new();
        for n in ["own", "a", "b", "c"] {
            let d = t.path().join(n);
            fs::create_dir_all(&d).unwrap();
            dirs.push(d);
        }
        let shim = exe_file(&dirs[0], "git");
        let a = exe_file(&dirs[1], "git");
        let b = exe_file(&dirs[2], "git");
        let c = exe_file(&dirs[3], "git");
        let path = join(&[&dirs[0], &dirs[1], &dirs[2], &dirs[1], &dirs[3]]);
        assert_eq!(
            candidates_with(Some(&path), Some(&shim), &[], &[]),
            vec![a.clone(), b.clone(), c.clone()]
        );
        // A failed pin is left out, by path and as the same file under another name.
        let alias = t.path().join("alias-of-a");
        std::os::unix::fs::symlink(&a, &alias).unwrap();
        assert_eq!(
            candidates_with(Some(&path), Some(&shim), &[], &[alias]),
            vec![b, c]
        );
    }

    #[test]
    fn not_shims_drops_copies_of_the_shim_and_gits_next_to_a_shim_config() {
        let t = tempfile::tempdir().unwrap();
        let dirs: Vec<PathBuf> = ["own", "copy", "installed", "real"]
            .iter()
            .map(|n| {
                let d = t.path().join(n);
                fs::create_dir_all(&d).unwrap();
                d
            })
            .collect();
        let shim = dirs[0].join("git");
        fs::write(&shim, "#!/bin/sh\n# the shim\n").unwrap();
        let copy = dirs[1].join("git");
        fs::copy(&shim, &copy).unwrap();
        let installed = exe_file(&dirs[2], "git"); // other bytes, but a config beside it
        fs::write(dirs[2].join("git-shim.conf"), "real_git = /usr/bin/git\n").unwrap();
        let real = exe_file(&dirs[3], "git");
        // Same length as the shim, other bytes: kept.
        let same_len = t.path().join("same-len-git");
        fs::write(&same_len, "#!/bin/sh\n# not shim\n").unwrap();
        let all = vec![
            shim.clone(),
            copy,
            installed,
            real.clone(),
            same_len.clone(),
        ];
        assert_eq!(
            not_shims(all.clone(), Some(&shim)),
            vec![real.clone(), same_len.clone()]
        );
        // Without knowing the shim, only the config rule applies.
        assert_eq!(not_shims(all, None).len(), 4);
    }

    #[test]
    fn same_contents_compares_bytes_and_a_missing_file_is_never_the_same() {
        let t = tempfile::tempdir().unwrap();
        let (a, b, c) = (t.path().join("a"), t.path().join("b"), t.path().join("c"));
        fs::write(&a, "abc").unwrap();
        fs::write(&b, "abc").unwrap();
        fs::write(&c, "abd").unwrap();
        assert!(same_contents(&a, &b));
        assert!(!same_contents(&a, &c));
        assert!(!same_contents(&a, &t.path().join("missing")));
    }

    #[test]
    fn try_each_moves_on_after_a_failure_and_reports_all_when_every_one_failed() {
        let c = [PathBuf::from("/x/1"), PathBuf::from("/x/2")];
        let mut seen = Vec::new();
        let failures = try_each(&c, |p| {
            seen.push(p.to_path_buf());
            std::io::Error::from(std::io::ErrorKind::NotFound)
        });
        assert_eq!(seen, c.to_vec());
        assert_eq!(failures.len(), 2);
        assert!(try_each(&[], |_| unreachable!()).is_empty());
    }
}
