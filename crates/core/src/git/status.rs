//! `git status --porcelain=v2 -z --branch`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::types::CommitId;

use super::command::{parse_err, path, split_nul, text, RunOpts};
use super::{Git, GitError};

/// One side of the `XY` pair in a status entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusCode {
    Unmodified,
    Modified,
    TypeChanged,
    Added,
    Deleted,
    Renamed,
    Copied,
    /// Merge conflict marker (`U`) or a letter Git added after this was written.
    Other(char),
}

impl StatusCode {
    fn from_char(c: char) -> Self {
        match c {
            '.' => Self::Unmodified,
            'M' => Self::Modified,
            'T' => Self::TypeChanged,
            'A' => Self::Added,
            'D' => Self::Deleted,
            'R' => Self::Renamed,
            'C' => Self::Copied,
            other => Self::Other(other),
        }
    }
}

/// The four-character `sub` field. `None` when the entry is not a submodule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubmoduleState {
    pub commit_changed: bool,
    pub tracked_changes: bool,
    pub untracked_changes: bool,
}

/// One status line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusEntry {
    /// Changed, added or deleted, no rename.
    Changed {
        index: StatusCode,
        worktree: StatusCode,
        submodule: Option<SubmoduleState>,
        path: PathBuf,
    },
    /// Renamed or copied in the index.
    Renamed {
        index: StatusCode,
        worktree: StatusCode,
        submodule: Option<SubmoduleState>,
        path: PathBuf,
        orig_path: PathBuf,
    },
    Unmerged {
        index: StatusCode,
        worktree: StatusCode,
        path: PathBuf,
    },
    Untracked {
        path: PathBuf,
    },
    Ignored {
        path: PathBuf,
    },
}

/// The `# branch.*` headers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BranchInfo {
    /// `None` before the first commit.
    pub oid: Option<CommitId>,
    /// Short branch name. `None` when HEAD is detached.
    pub head: Option<String>,
    pub upstream: Option<String>,
    /// Commits ahead of and behind upstream, when one is set.
    pub ahead_behind: Option<(u32, u32)>,
}

/// Parsed status.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    pub branch: BranchInfo,
    pub entries: Vec<StatusEntry>,
}

impl Status {
    /// No tracked change and no untracked file. Ignored files do not count.
    pub fn is_clean(&self) -> bool {
        self.entries
            .iter()
            .all(|e| matches!(e, StatusEntry::Ignored { .. }))
    }
}

/// How untracked files are shown (`--untracked-files`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum UntrackedMode {
    No,
    /// Collapse untracked directories to one entry (Git's default).
    #[default]
    Normal,
    /// List every untracked file.
    All,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StatusOptions {
    pub untracked: UntrackedMode,
    /// Also list ignored files.
    pub ignored: bool,
}

impl Git {
    /// Status of the worktree at `cwd`. Runs with `core.fsmonitor=false` so it
    /// never starts a file-system monitor daemon, and with
    /// `--no-optional-locks` so it never refreshes the index on disk.
    pub fn status(&self, cwd: &Path, opts: StatusOptions) -> Result<Status, GitError> {
        let untracked = match opts.untracked {
            UntrackedMode::No => "--untracked-files=no",
            UntrackedMode::Normal => "--untracked-files=normal",
            UntrackedMode::All => "--untracked-files=all",
        };
        let ignored = if opts.ignored {
            "--ignored=traditional"
        } else {
            "--ignored=no"
        };
        let out = self.run_ok(
            cwd,
            &[
                OsStr::new("-c"),
                OsStr::new("core.fsmonitor=false"),
                OsStr::new("status"),
                OsStr::new("--porcelain=v2"),
                OsStr::new("-z"),
                OsStr::new("--branch"),
                OsStr::new(untracked),
                OsStr::new(ignored),
            ],
            RunOpts::default(),
        )?;
        parse_status(&out)
    }
}

fn xy(field: &str) -> Result<(StatusCode, StatusCode), GitError> {
    let mut c = field.chars();
    match (c.next(), c.next(), c.next()) {
        (Some(a), Some(b), None) => Ok((StatusCode::from_char(a), StatusCode::from_char(b))),
        _ => Err(parse_err("status", "XY is not two characters")),
    }
}

fn submodule(field: &str) -> Result<Option<SubmoduleState>, GitError> {
    let b = field.as_bytes();
    match b {
        [b'N', b'.', b'.', b'.'] => Ok(None),
        [b'S', c, m, u] => Ok(Some(SubmoduleState {
            commit_changed: *c == b'C',
            tracked_changes: *m == b'M',
            untracked_changes: *u == b'U',
        })),
        _ => Err(parse_err("status", "submodule field is malformed")),
    }
}

/// Parses `status --porcelain=v2 -z --branch`. Fields are space-separated with
/// the path last (so it may contain spaces); entries are NUL-terminated; a
/// rename entry is followed by one more NUL-terminated field, the original path.
fn parse_status(out: &[u8]) -> Result<Status, GitError> {
    let bad = |what: &str| parse_err("status", what.to_string());
    let mut status = Status::default();
    let mut fields = split_nul(out).into_iter();
    while let Some(rec) = fields.next() {
        let line = text(rec);
        let Some((tag, rest)) = line.split_once(' ') else {
            return Err(bad("record without a tag"));
        };
        match tag {
            "#" => {
                let (key, value) = rest.split_once(' ').unwrap_or((rest, ""));
                match key {
                    "branch.oid" if value != "(initial)" => {
                        status.branch.oid = Some(CommitId::new(value));
                    }
                    "branch.head" if value != "(detached)" => {
                        status.branch.head = Some(value.to_string());
                    }
                    "branch.upstream" => status.branch.upstream = Some(value.to_string()),
                    "branch.ab" => {
                        let parse = |s: &str, sign: char| s.strip_prefix(sign)?.parse::<u32>().ok();
                        let mut it = value.split(' ');
                        status.branch.ahead_behind = match (it.next(), it.next()) {
                            (Some(a), Some(b)) => parse(a, '+').zip(parse(b, '-')),
                            _ => None,
                        };
                    }
                    _ => {}
                }
            }
            "1" => {
                let p: Vec<&str> = rest.splitn(8, ' ').collect();
                if p.len() != 8 {
                    return Err(bad("ordinary entry has too few fields"));
                }
                let (index, worktree) = xy(p[0])?;
                status.entries.push(StatusEntry::Changed {
                    index,
                    worktree,
                    submodule: submodule(p[1])?,
                    path: path(p[7].as_bytes()),
                });
            }
            "2" => {
                let p: Vec<&str> = rest.splitn(9, ' ').collect();
                if p.len() != 9 {
                    return Err(bad("rename entry has too few fields"));
                }
                let orig = fields
                    .next()
                    .ok_or_else(|| bad("rename entry without original path"))?;
                let (index, worktree) = xy(p[0])?;
                status.entries.push(StatusEntry::Renamed {
                    index,
                    worktree,
                    submodule: submodule(p[1])?,
                    path: path(p[8].as_bytes()),
                    orig_path: path(orig),
                });
            }
            "u" => {
                let p: Vec<&str> = rest.splitn(10, ' ').collect();
                if p.len() != 10 {
                    return Err(bad("unmerged entry has too few fields"));
                }
                let (index, worktree) = xy(p[0])?;
                status.entries.push(StatusEntry::Unmerged {
                    index,
                    worktree,
                    path: path(p[9].as_bytes()),
                });
            }
            "?" => status.entries.push(StatusEntry::Untracked {
                path: path(rest.as_bytes()),
            }),
            "!" => status.entries.push(StatusEntry::Ignored {
                path: path(rest.as_bytes()),
            }),
            _ => return Err(bad("unknown record tag")),
        }
    }
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::super::testutil::TestRepo;
    use super::*;

    fn all() -> StatusOptions {
        StatusOptions {
            untracked: UntrackedMode::All,
            ignored: true,
        }
    }

    #[test]
    fn clean_repo_reports_branch_and_no_entries() {
        let r = TestRepo::with_commit("st-clean");
        let s = r.git().status(&r.dir, StatusOptions::default()).unwrap();
        assert!(s.is_clean());
        assert!(s.entries.is_empty());
        assert_eq!(s.branch.head.as_deref(), Some("main"));
        assert_eq!(s.branch.oid, Some(CommitId::new(r.head())));
        assert_eq!(s.branch.upstream, None);
    }

    #[test]
    fn unborn_and_detached_heads() {
        let r = TestRepo::unborn("st-unborn");
        let s = r.git().status(&r.dir, StatusOptions::default()).unwrap();
        assert_eq!(s.branch.oid, None);
        assert_eq!(s.branch.head.as_deref(), Some("main"));

        let d = TestRepo::with_commit("st-detached");
        d.g(&["checkout", "-q", "--detach"]);
        let s = d.git().status(&d.dir, StatusOptions::default()).unwrap();
        assert_eq!(s.branch.head, None);
        assert!(s.branch.oid.is_some());
    }

    #[test]
    fn modified_staged_untracked_and_ignored() {
        let r = TestRepo::with_commit("st-mixed");
        r.write(".gitignore", "*.log\n");
        r.commit_all("ignore");
        r.write("README", "changed\n");
        r.write("staged.txt", "new\n");
        r.g(&["add", "staged.txt"]);
        r.write("un tracked/dir file.txt", "u\n");
        r.write("noise.log", "n\n");
        let s = r.git().status(&r.dir, all()).unwrap();
        assert!(!s.is_clean());
        let has = |want: &StatusEntry| s.entries.contains(want);
        assert!(has(&StatusEntry::Changed {
            index: StatusCode::Unmodified,
            worktree: StatusCode::Modified,
            submodule: None,
            path: "README".into()
        }));
        assert!(has(&StatusEntry::Changed {
            index: StatusCode::Added,
            worktree: StatusCode::Unmodified,
            submodule: None,
            path: "staged.txt".into()
        }));
        assert!(has(&StatusEntry::Untracked {
            path: "un tracked/dir file.txt".into()
        }));
        assert!(has(&StatusEntry::Ignored {
            path: "noise.log".into()
        }));
    }

    #[test]
    fn untracked_modes_and_ignored_off_by_default() {
        let r = TestRepo::with_commit("st-modes");
        r.write(".gitignore", "*.log\n");
        r.commit_all("ignore");
        r.write("d/a.txt", "1\n");
        r.write("d/b.txt", "1\n");
        r.write("x.log", "1\n");
        let g = r.git();
        let normal = g.status(&r.dir, StatusOptions::default()).unwrap();
        assert_eq!(
            normal.entries,
            vec![StatusEntry::Untracked { path: "d/".into() }]
        );
        let none = g
            .status(
                &r.dir,
                StatusOptions {
                    untracked: UntrackedMode::No,
                    ignored: false,
                },
            )
            .unwrap();
        assert!(none.is_clean() && none.entries.is_empty());
        let every = g
            .status(
                &r.dir,
                StatusOptions {
                    untracked: UntrackedMode::All,
                    ignored: false,
                },
            )
            .unwrap();
        assert_eq!(every.entries.len(), 2);
    }

    #[test]
    fn renamed_entry_carries_original_path() {
        let r = TestRepo::with_commit("st-rename");
        r.g(&["mv", "README", "READ ME.md"]);
        let s = r.git().status(&r.dir, StatusOptions::default()).unwrap();
        assert_eq!(s.entries.len(), 1);
        match &s.entries[0] {
            StatusEntry::Renamed {
                index,
                path,
                orig_path,
                ..
            } => {
                assert_eq!(*index, StatusCode::Renamed);
                assert_eq!(path, Path::new("READ ME.md"));
                assert_eq!(orig_path, Path::new("README"));
            }
            other => panic!("expected rename, got {other:?}"),
        }
    }

    #[test]
    fn conflicts_are_unmerged() {
        let r = TestRepo::with_commit("st-conflict");
        r.g(&["checkout", "-q", "-b", "other"]);
        r.write("README", "other\n");
        r.commit_all("other");
        r.g(&["checkout", "-q", "main"]);
        r.write("README", "main\n");
        r.commit_all("main");
        let merge = crate::git::testutil::git_cmd(&r.home(), &r.dir, &["merge", "other"])
            .output()
            .unwrap();
        assert!(!merge.status.success());
        let s = r.git().status(&r.dir, StatusOptions::default()).unwrap();
        assert!(matches!(
            s.entries.as_slice(),
            [StatusEntry::Unmerged { path, .. }] if path == Path::new("README")
        ));
    }

    #[test]
    fn upstream_and_ahead_behind() {
        let r = TestRepo::with_commit("st-upstream");
        r.g(&["checkout", "-q", "-b", "feat", "--track", "main"]);
        r.write("f.txt", "f\n");
        r.commit_all("ahead");
        let s = r.git().status(&r.dir, StatusOptions::default()).unwrap();
        assert_eq!(s.branch.upstream.as_deref(), Some("main"));
        assert_eq!(s.branch.ahead_behind, Some((1, 0)));
    }

    #[test]
    fn gitlink_changes_set_submodule_state() {
        let r = TestRepo::with_commit("st-sub");
        let head = r.head();
        r.g(&[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{head},vendor/lib"),
        ]);
        r.g(&["commit", "-q", "-m", "gitlink"]);
        // A real nested repo at the gitlink path, one commit ahead of the recorded one.
        let sub = r.dir.join("vendor/lib");
        std::fs::create_dir_all(&sub).unwrap();
        r.g_in(&sub, &["init", "-q", "-b", "main"]);
        std::fs::write(sub.join("x"), "x").unwrap();
        r.g_in(&sub, &["add", "x"]);
        r.g_in(&sub, &["commit", "-q", "-m", "x"]);
        let s = r.git().status(&r.dir, StatusOptions::default()).unwrap();
        match &s.entries[0] {
            StatusEntry::Changed {
                submodule: Some(sm),
                path,
                ..
            } => {
                assert_eq!(path, Path::new("vendor/lib"));
                assert!(sm.commit_changed);
            }
            other => panic!("expected submodule change, got {other:?}"),
        }
    }

    #[test]
    fn status_leaves_the_index_file_untouched() {
        let r = TestRepo::with_commit("st-ro");
        // Racy timestamps make a plain `git status` want to refresh the index.
        r.write("README", "readme\n");
        let before = std::fs::read(r.dir.join(".git/index")).unwrap();
        r.git().status(&r.dir, StatusOptions::default()).unwrap();
        assert_eq!(std::fs::read(r.dir.join(".git/index")).unwrap(), before);
    }
}
