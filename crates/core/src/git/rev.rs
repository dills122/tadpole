//! `git rev-parse` wrappers.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::types::CommitId;

use super::command::{check_rev, parse_err, path, text, RunOpts};
use super::{Git, GitError};

/// Drops the single trailing newline `rev-parse` prints (other bytes, including
/// spaces at the end of a path, stay).
fn trim_newline(bytes: &[u8]) -> &[u8] {
    bytes.strip_suffix(b"\n").unwrap_or(bytes)
}

/// Locations Git reports for the repository around a directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoPaths {
    /// Per-worktree Git directory (`.git`, or `.git/worktrees/<name>`).
    pub git_dir: PathBuf,
    /// Shared Git directory. Equal to `git_dir` for a main worktree.
    pub common_dir: PathBuf,
    /// Worktree root. `None` in a bare repository or inside the Git directory.
    pub toplevel: Option<PathBuf>,
    pub is_bare: bool,
}

impl Git {
    /// Resolves `rev` to a commit id, peeling tags. `Ok(None)` when `rev` does
    /// not name a commit. Revisions starting with `-` are refused.
    pub fn rev_parse(&self, cwd: &Path, rev: &str) -> Result<Option<CommitId>, GitError> {
        check_rev(rev)?;
        let spec = format!("{rev}^{{commit}}");
        let out = self.run(
            cwd,
            &[
                OsStr::new("rev-parse"),
                OsStr::new("--verify"),
                OsStr::new("--quiet"),
                OsStr::new("--end-of-options"),
                OsStr::new(&spec),
            ],
            RunOpts::default(),
        )?;
        match out.code {
            Some(0) => {
                let id = text(&out.stdout).trim().to_string();
                if id.is_empty() {
                    Err(parse_err("rev-parse", "empty object id"))
                } else {
                    Ok(Some(CommitId::new(id)))
                }
            }
            // `--verify`: exit 1 means "does not name a commit" (unknown name, or
            // an object that is not a commit, which Git also explains on stderr).
            // Other failures, such as exit 128 outside a repository, stay errors.
            Some(1) => Ok(None),
            _ => Err(out.failed()),
        }
    }

    /// Absolute Git directory, common directory and worktree root for `cwd`.
    pub fn repo_paths(&self, cwd: &Path) -> Result<RepoPaths, GitError> {
        // One process answers all five questions when the directory is inside a
        // working tree, which is the usual case. Anything else (a bare
        // repository, the Git directory itself, a path with a newline in it,
        // output that is not exactly five lines) takes the one-question-per-
        // process route below, whose answers are the reference.
        if let Ok(out) = self.run(
            cwd,
            &[
                OsStr::new("rev-parse"),
                OsStr::new("--path-format=absolute"),
                OsStr::new("--is-bare-repository"),
                OsStr::new("--git-dir"),
                OsStr::new("--git-common-dir"),
                OsStr::new("--is-inside-work-tree"),
                OsStr::new("--show-toplevel"),
            ],
            RunOpts::default(),
        ) {
            if out.code == Some(0) {
                let lines: Vec<&[u8]> = out.stdout.split(|b| *b == b'\n').collect();
                // Five answers, each ended by a newline, so a sixth empty piece.
                if lines.len() == 6
                    && lines[5].is_empty()
                    && lines[0] == b"false"
                    && lines[3] == b"true"
                {
                    return Ok(RepoPaths {
                        git_dir: path(lines[1]),
                        common_dir: path(lines[2]),
                        toplevel: Some(path(lines[4])),
                        is_bare: false,
                    });
                }
            }
        }
        let one = |flag: &str| -> Result<PathBuf, GitError> {
            let out = self.run_ok(
                cwd,
                &[
                    OsStr::new("rev-parse"),
                    OsStr::new("--path-format=absolute"),
                    OsStr::new(flag),
                ],
                RunOpts::default(),
            )?;
            Ok(path(trim_newline(&out)))
        };
        let is_bare = {
            let out = self.run_ok(
                cwd,
                &[OsStr::new("rev-parse"), OsStr::new("--is-bare-repository")],
                RunOpts::default(),
            )?;
            match trim_newline(&out) {
                b"true" => true,
                b"false" => false,
                other => return Err(parse_err("rev-parse", format!("is-bare: {}", text(other)))),
            }
        };
        let git_dir = one("--git-dir")?;
        let common_dir = one("--git-common-dir")?;
        let inside_git_dir = {
            let out = self.run_ok(
                cwd,
                &[OsStr::new("rev-parse"), OsStr::new("--is-inside-work-tree")],
                RunOpts::default(),
            )?;
            trim_newline(&out) == b"true"
        };
        let toplevel = if is_bare || !inside_git_dir {
            None
        } else {
            Some(one("--show-toplevel")?)
        };
        Ok(RepoPaths {
            git_dir,
            common_dir,
            toplevel,
            is_bare,
        })
    }

    /// Whether commit `ancestor` is reachable from `descendant` (a commit is its
    /// own ancestor). `Ok(false)` is Git's clean "no"; an unknown revision is an
    /// error, never `false`.
    pub fn merge_base_is_ancestor(
        &self,
        cwd: &Path,
        ancestor: &str,
        descendant: &str,
    ) -> Result<bool, GitError> {
        check_rev(ancestor)?;
        check_rev(descendant)?;
        let out = self.run(
            cwd,
            &[
                OsStr::new("merge-base"),
                OsStr::new("--is-ancestor"),
                OsStr::new("--end-of-options"),
                OsStr::new(ancestor),
                OsStr::new(descendant),
            ],
            RunOpts::default(),
        )?;
        match out.code {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(out.failed()),
        }
    }

    /// Absolute path of a file inside the Git directory (`rev-parse --git-path`),
    /// resolved per worktree, for example `index`.
    pub fn git_path(&self, cwd: &Path, name: &str) -> Result<PathBuf, GitError> {
        check_rev(name)?;
        let out = self.run_ok(
            cwd,
            &[
                OsStr::new("rev-parse"),
                OsStr::new("--path-format=absolute"),
                OsStr::new("--git-path"),
                OsStr::new(name),
            ],
            RunOpts::default(),
        )?;
        Ok(path(trim_newline(&out)))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::super::testutil::{git_cmd, Scratch, TestRepo};
    use super::*;

    #[test]
    fn resolves_head_branch_tag_and_abbreviation() {
        let r = TestRepo::with_commit("rp-resolve");
        let head = r.head();
        r.g(&["tag", "-a", "-m", "annotated", "v1"]);
        let g = r.git();
        let want = Some(CommitId::new(head.clone()));
        assert_eq!(g.rev_parse(&r.dir, "HEAD").unwrap(), want);
        assert_eq!(g.rev_parse(&r.dir, "main").unwrap(), want);
        assert_eq!(
            g.rev_parse(&r.dir, "v1").unwrap(),
            want,
            "tag peels to commit"
        );
        assert_eq!(g.rev_parse(&r.dir, &head[..10]).unwrap(), want);
        assert_eq!(g.rev_parse(&r.dir, "HEAD~0").unwrap(), want);
    }

    #[test]
    fn unknown_or_non_commit_is_none() {
        let r = TestRepo::with_commit("rp-none");
        let g = r.git();
        assert_eq!(g.rev_parse(&r.dir, "no-such-branch").unwrap(), None);
        assert_eq!(g.rev_parse(&r.dir, "HEAD^{tree}").unwrap(), None);
        let unborn = TestRepo::unborn("rp-unborn");
        assert_eq!(unborn.git().rev_parse(&unborn.dir, "HEAD").unwrap(), None);
    }

    #[test]
    fn rev_parse_empty_output_after_exit_zero_is_a_parse_error() {
        let s = Scratch::new("rp-empty");
        let program = s.path().join("fake-git");
        fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let dir = s.path().join("repo");
        fs::create_dir(&dir).unwrap();
        let g = Git::new().program(program).scrubbed(s.home());
        assert!(matches!(
            g.rev_parse(&dir, "HEAD"),
            Err(GitError::Parse {
                command: "rev-parse",
                ..
            })
        ));
    }

    #[test]
    fn rev_parse_outside_a_repository_reports_exit_128() {
        let s = Scratch::new("rp-outside");
        let dir = s.path().join("not-a-repo");
        fs::create_dir(&dir).unwrap();
        let g = Git::new().scrubbed(s.home());
        assert!(matches!(
            g.rev_parse(&dir, "HEAD"),
            Err(GitError::Failed {
                code: Some(128),
                ..
            })
        ));
    }

    #[test]
    fn option_like_revisions_are_refused() {
        let r = TestRepo::with_commit("rp-refuse");
        for bad in ["--all", "-h", "", "a\0b"] {
            assert!(matches!(
                r.git().rev_parse(&r.dir, bad),
                Err(GitError::Refused(_))
            ));
        }
    }

    #[test]
    fn repo_paths_main_linked_and_bare() {
        let r = TestRepo::with_commit("rp-paths");
        let w = r.scratch.path().join("linked");
        r.g(&["worktree", "add", "-q", "--detach", w.to_str().unwrap()]);
        let g = r.git();

        let main = g.repo_paths(&r.dir).unwrap();
        assert_eq!(main.git_dir, r.dir.join(".git"));
        assert_eq!(main.common_dir, r.dir.join(".git"));
        assert_eq!(main.toplevel, Some(r.dir.clone()));
        assert!(!main.is_bare);

        let sub = g.repo_paths(&r.dir.join("sp ace")).unwrap();
        assert_eq!(
            sub.toplevel,
            Some(r.dir.clone()),
            "toplevel from a subdirectory"
        );

        let linked = g.repo_paths(&w).unwrap();
        assert_eq!(linked.common_dir, r.dir.join(".git"));
        assert_ne!(linked.git_dir, linked.common_dir);
        assert_eq!(linked.toplevel, Some(w.clone()));

        let bare = r.scratch.path().join("bare.git");
        r.g(&["init", "-q", "--bare", bare.to_str().unwrap()]);
        let b = g.repo_paths(&bare).unwrap();
        assert!(b.is_bare);
        assert_eq!(b.toplevel, None);
        assert_eq!(b.git_dir, bare);
    }

    #[test]
    fn repo_paths_linked_worktree_with_newline_in_path() {
        let r = TestRepo::with_commit("rp-paths-nl");
        // A linked worktree whose path ends in a newline: the combined output
        // splits into seven pieces, so repo_paths must take the fallback and
        // keep the trailing newline in toplevel.
        let w = r.scratch.path().join("linked\n");
        r.g(&["worktree", "add", "-q", "--detach", w.to_str().unwrap()]);
        let g = r.git();
        let linked = g.repo_paths(&w).unwrap();
        assert_eq!(linked.toplevel, Some(w.clone()));
        assert_eq!(linked.common_dir, r.dir.join(".git"));
        assert_ne!(linked.git_dir, linked.common_dir);
        assert!(!linked.is_bare);

        let raw = git_cmd(
            &r.home(),
            &w,
            &["rev-parse", "--path-format=absolute", "--git-dir"],
        )
        .output()
        .unwrap();
        assert!(
            raw.status.success(),
            "raw git rev-parse --git-dir failed: {}",
            String::from_utf8_lossy(&raw.stderr)
        );
        let out = String::from_utf8(raw.stdout).unwrap();
        let raw_git_dir = out.strip_suffix('\n').unwrap_or(&out);
        assert_eq!(linked.git_dir, PathBuf::from(raw_git_dir));
    }

    #[test]
    fn ancestry_true_false_same_and_unknown() {
        let r = TestRepo::with_commit("rp-anc");
        let first = r.head();
        r.write("two", "2\n");
        let second = r.commit_all("two");
        r.g(&["checkout", "-q", "-b", "side", &first]);
        r.write("side", "s\n");
        let side = r.commit_all("side");
        let g = r.git();
        assert!(g.merge_base_is_ancestor(&r.dir, &first, &second).unwrap());
        assert!(!g.merge_base_is_ancestor(&r.dir, &second, &first).unwrap());
        assert!(g.merge_base_is_ancestor(&r.dir, &second, &second).unwrap());
        assert!(!g.merge_base_is_ancestor(&r.dir, &second, &side).unwrap());
        assert!(g.merge_base_is_ancestor(&r.dir, "main", "main").unwrap());
        // Unknown revisions and option-like input are errors, not "false".
        assert!(matches!(
            g.merge_base_is_ancestor(&r.dir, "nope", &second),
            Err(GitError::Failed {
                code: Some(128),
                ..
            })
        ));
        assert!(matches!(
            g.merge_base_is_ancestor(&r.dir, "--all", &second),
            Err(GitError::Refused(_))
        ));
        assert!(matches!(
            g.merge_base_is_ancestor(&r.dir, "main", "--all"),
            Err(GitError::Refused(_))
        ));
    }

    #[test]
    fn git_path_is_per_worktree() {
        let r = TestRepo::with_commit("rp-gitpath");
        let w = r.scratch.path().join("linked");
        r.g(&["worktree", "add", "-q", "--detach", w.to_str().unwrap()]);
        let g = r.git();
        assert_eq!(
            g.git_path(&r.dir, "index").unwrap(),
            r.dir.join(".git/index")
        );
        let linked_index = g.git_path(&w, "index").unwrap();
        assert_ne!(linked_index, r.dir.join(".git/index"));
        assert!(linked_index.starts_with(r.dir.join(".git/worktrees")));
        for bad in ["--all", "-h"] {
            assert!(matches!(g.git_path(&r.dir, bad), Err(GitError::Refused(_))));
        }
    }
}
