//! `git ls-tree` and `git read-tree`.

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

impl TreeEntry {
    pub fn is_gitlink(&self) -> bool {
        self.mode == 0o160000
    }

    pub fn is_symlink(&self) -> bool {
        self.mode == 0o120000
    }
}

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

    /// Reads `treeish` into a fresh index file at `index_file` (absolute path)
    /// without touching the repository's own index or working tree. Refuses
    /// any symlink and any path that is an index Git uses for this repository or one of its
    /// worktrees.
    pub fn read_tree_into(
        &self,
        cwd: &Path,
        treeish: &str,
        index_file: &Path,
    ) -> Result<(), GitError> {
        check_rev(treeish)?;
        if !index_file.is_absolute() {
            return Err(GitError::Refused("index file path must be absolute"));
        }
        // Git's lockfile follows symlinks, so a link with an innocent name could
        // lead `read-tree` into a real index. Refuse any link, even a dangling one.
        if index_file
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink())
        {
            return Err(GitError::Refused("target is a symlink"));
        }
        // Compare through the file system so `..` spellings of a real index are
        // caught. The target may not exist yet: resolve its directory instead.
        let resolve = |p: &Path| -> PathBuf {
            let name = p.file_name().map(PathBuf::from).unwrap_or_default();
            match p.parent().and_then(|d| d.canonicalize().ok()) {
                Some(dir) => dir.join(name),
                None => p.to_path_buf(),
            }
        };
        let target = resolve(index_file);
        let mut real = vec![self.git_path(cwd, "index")?];
        for w in self.worktree_list(cwd)? {
            if w.path.exists() {
                real.push(self.git_path(&w.path, "index")?);
            }
        }
        if real.iter().any(|r| resolve(r) == target) {
            return Err(GitError::Refused("target is a repository index"));
        }
        self.run_ok(
            cwd,
            &[OsStr::new("read-tree"), OsStr::new(treeish)],
            RunOpts {
                extra_env: &[("GIT_INDEX_FILE", index_file.as_os_str())],
                ..RunOpts::default()
            },
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::testutil::{git_raw, TestRepo};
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
        assert!(find("link").is_symlink());
        assert!(find("vendor/lib").is_gitlink());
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

    #[test]
    fn read_tree_into_fills_a_private_index_only() {
        let r = TestRepo::with_commit("rt");
        let old = r.head();
        r.write("later.txt", "later\n");
        r.commit_all("later");
        // Dirty state that a careless read-tree would clobber.
        r.write("README", "dirty\n");
        r.g(&["add", "README"]);
        let real_index = std::fs::read(r.dir.join(".git/index")).unwrap();
        let readme = std::fs::read(r.dir.join("README")).unwrap();

        let tmp = r.scratch.path().join("private.index");
        r.git().read_tree_into(&r.dir, &old, &tmp).unwrap();

        // Verify through Git itself, pointed at the private index.
        let mut c = crate::git::testutil::git_cmd(&r.home(), &r.dir, &["ls-files", "-z"]);
        c.env("GIT_INDEX_FILE", &tmp);
        let out = c.output().unwrap();
        let names: Vec<&str> = std::str::from_utf8(&out.stdout)
            .unwrap()
            .split('\0')
            .filter(|s| !s.is_empty())
            .collect();
        assert_eq!(names, vec!["README", "sp ace/f.txt", "ü/ö.txt"]);
        assert_eq!(std::fs::read(r.dir.join(".git/index")).unwrap(), real_index);
        assert_eq!(std::fs::read(r.dir.join("README")).unwrap(), readme);
        assert_eq!(
            git_raw(&r.home(), &r.dir, &["diff", "--cached", "--name-only"]),
            "README"
        );
    }

    #[test]
    fn read_tree_into_ignores_a_caller_git_index_file() {
        let r = TestRepo::with_commit("rt-env");
        let hostile = r.scratch.path().join("hostile.index");
        let tmp = r.scratch.path().join("private.index");
        r.git()
            .caller_env([("GIT_INDEX_FILE", hostile.as_os_str())])
            .read_tree_into(&r.dir, "HEAD", &tmp)
            .unwrap();
        assert!(tmp.exists());
        assert!(!hostile.exists());
    }

    #[test]
    fn read_tree_into_refuses_real_indexes_and_relative_paths() {
        let r = TestRepo::with_commit("rt-refuse");
        let w = r.scratch.path().join("linked");
        r.g(&["worktree", "add", "-q", "--detach", w.to_str().unwrap()]);
        let g = r.git();
        let linked_index = g.git_path(&w, "index").unwrap();
        for target in [
            r.dir.join(".git/index"),
            linked_index,
            PathBuf::from("rel.index"),
        ] {
            let before = std::fs::read(&target).ok();
            assert!(
                matches!(
                    g.read_tree_into(&r.dir, "HEAD", &target),
                    Err(GitError::Refused(_))
                ),
                "{target:?}"
            );
            assert_eq!(std::fs::read(&target).ok(), before);
        }
        // A symlink with an innocent name that points at a real index is refused too,
        // for the main worktree and a linked one, and the index stays intact.
        for (i, real) in [r.dir.join(".git/index"), g.git_path(&w, "index").unwrap()]
            .into_iter()
            .enumerate()
        {
            let link = r.scratch.path().join(format!("private-{i}.index"));
            symlink(&real, &link).unwrap();
            let before = std::fs::read(&real).unwrap();
            assert!(
                matches!(
                    g.read_tree_into(&r.dir, "HEAD", &link),
                    Err(GitError::Refused(_))
                ),
                "symlink to {real:?}"
            );
            assert_eq!(std::fs::read(&real).unwrap(), before);
        }
        // Also refused when reached through a different spelling of the same file.
        let alias = r.dir.join(".git/../.git/index");
        assert!(matches!(
            g.read_tree_into(&r.dir, "HEAD", &alias),
            Err(GitError::Refused(_))
        ));
        // Refuses without disturbing the failed-to-read case.
        assert!(matches!(
            g.read_tree_into(&r.dir, "nope", &r.scratch.path().join("x.index")),
            Err(GitError::Failed { .. })
        ));
    }
}
