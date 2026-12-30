//! `git ls-tree`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::command::{check_rev, parse_err, path, split_nul, text, RunOpts};
use super::{Git, GitError};

/// Type of a tree entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectKind {
    Blob,
    /// A gitlink (submodule), mode `160000`.
    Commit,
    Tree,
}

/// One entry of `git ls-tree -r`: files, symlinks and gitlinks, never directories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEntry {
    /// Octal mode as Git prints it: `100644`, `100755`, `120000`, `160000`.
    pub mode: u32,
    pub kind: ObjectKind,
    /// Full object id.
    pub oid: String,
    pub path: PathBuf,
}

impl TreeEntry {}

impl Git {
    /// Every non-directory entry of `treeish`, recursively, with paths from
    /// the repository root regardless of `cwd`.
    pub fn ls_tree(&self, cwd: &Path, treeish: &str) -> Result<Vec<TreeEntry>, GitError> {
        check_rev(treeish)?;
        let spec = format!("{treeish}^{{tree}}");
        let out = self.run_ok(
            cwd,
            &[
                OsStr::new("ls-tree"),
                OsStr::new("-r"),
                OsStr::new("-z"),
                OsStr::new("--full-tree"),
                OsStr::new(&spec),
            ],
            RunOpts::default(),
        )?;
        split_nul(&out)
            .into_iter()
            .map(|rec| {
                // `<mode> SP <type> SP <oid> TAB <path>`
                let tab = rec
                    .iter()
                    .position(|b| *b == b'\t')
                    .ok_or_else(|| parse_err("ls-tree", "record without tab"))?;
                let meta = text(&rec[..tab]);
                let mut it = meta.split(' ');
                let (mode, kind, oid) = match (it.next(), it.next(), it.next(), it.next()) {
                    (Some(m), Some(k), Some(o), None) => (m, k, o),
                    _ => return Err(parse_err("ls-tree", "record header is not mode/type/oid")),
                };
                let mode = u32::from_str_radix(mode, 8)
                    .map_err(|_| parse_err("ls-tree", "mode is not octal"))?;
                let kind = match kind {
                    "blob" => ObjectKind::Blob,
                    "commit" => ObjectKind::Commit,
                    "tree" => ObjectKind::Tree,
                    _ => return Err(parse_err("ls-tree", "unknown object type")),
                };
                Ok(TreeEntry {
                    mode,
                    kind,
                    oid: oid.to_string(),
                    path: path(&rec[tab + 1..]),
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::testutil::TestRepo;
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn ls_tree_lists_files_modes_symlinks_and_gitlinks() {
        let r = TestRepo::with_commit("lt");
        r.write("bin/run.sh", "#!/bin/sh\n");
        std::fs::set_permissions(
            r.dir.join("bin/run.sh"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        symlink("README", r.dir.join("link")).unwrap();
        let head = r.head();
        r.g(&["add", "-A"]);
        r.g(&[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{head},vendor/lib"),
        ]);
        r.g(&["commit", "-q", "-m", "more"]);

        let entries = r.git().ls_tree(&r.dir, "HEAD").unwrap();
        let find = |p: &str| {
            entries
                .iter()
                .find(|e| e.path == Path::new(p))
                .unwrap_or_else(|| panic!("{p}"))
        };
        assert_eq!(find("README").mode, 0o100644);
        assert_eq!(find("README").kind, ObjectKind::Blob);
        assert_eq!(find("bin/run.sh").mode, 0o100755);
        assert_eq!(find("link").mode, 0o120000);
        assert_eq!(find("vendor/lib").mode, 0o160000);
        assert_eq!(find("vendor/lib").kind, ObjectKind::Commit);
        assert_eq!(find("vendor/lib").oid, head);
        assert_eq!(find("sp ace/f.txt").oid.len(), 40);
        assert!(find("ü/ö.txt").path.to_str().is_some());
        assert!(entries.iter().all(|e| e.kind != ObjectKind::Tree));
        assert_eq!(entries.len(), 6);
    }

    #[test]
    fn ls_tree_is_rooted_even_from_a_subdirectory_and_rejects_bad_input() {
        let r = TestRepo::with_commit("lt-root");
        let g = r.git();
        let from_sub = g.ls_tree(&r.dir.join("sp ace"), "HEAD").unwrap();
        assert_eq!(from_sub, g.ls_tree(&r.dir, "HEAD").unwrap());
        assert!(matches!(
            g.ls_tree(&r.dir, "--all"),
            Err(GitError::Refused(_))
        ));
        assert!(matches!(
            g.ls_tree(&r.dir, "nope"),
            Err(GitError::Failed { .. })
        ));
    }
}
