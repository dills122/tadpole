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
    /// `--no-optional-locks` so it never refreshes the index on disk. Changes in submodules are
    /// listed even when the repository's config hides them (`submodule.<name>.ignore`): callers
    /// ask what a removal would delete.
    ///
    /// Always runs the pinned Git, never [`Git::spawn_path`]: status runs clean
    /// filters, and they must answer as they do under plain Git (#949).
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
                OsStr::new("--ignore-submodules=none"),
            ],
            RunOpts {
                pinned: true,
                ..RunOpts::default()
            },
        )?;
        parse_status(&out)
    }
}

fn xy(field: &[u8]) -> Result<(StatusCode, StatusCode), GitError> {
    match field {
        [a, b] if a.is_ascii() && b.is_ascii() => Ok((
            StatusCode::from_char(char::from(*a)),
            StatusCode::from_char(char::from(*b)),
        )),
        _ => Err(parse_err("status", "XY is not two ASCII characters")),
    }
}

fn submodule(field: &[u8]) -> Result<Option<SubmoduleState>, GitError> {
    match field {
        b"N..." => Ok(None),
        [b'S', c, m, u] => Ok(Some(SubmoduleState {
            commit_changed: *c == b'C',
            tracked_changes: *m == b'M',
            untracked_changes: *u == b'U',
        })),
        _ => Err(parse_err("status", "submodule field is malformed")),
    }
}

/// Splits `bytes` into exactly `n` space-separated fields; the last field keeps
/// any further spaces (it is the path). `None` when there are fewer than `n`.
fn fields<const N: usize>(bytes: &[u8]) -> Option<[&[u8]; N]> {
    let mut out = [&bytes[..0]; N];
    let mut rest = bytes;
    for slot in out.iter_mut().take(N - 1) {
        let i = rest.iter().position(|b| *b == b' ')?;
        *slot = &rest[..i];
        rest = &rest[i + 1..];
    }
    out[N - 1] = rest;
    Some(out)
}

/// Parses `status --porcelain=v2 -z --branch` on raw bytes. Only the ASCII
/// header fields are decoded; paths go straight from bytes to `PathBuf`, so
/// names that are not valid UTF-8 survive intact. Fields are space-separated
/// with the path last (so it may contain spaces); entries are NUL-terminated;
/// a rename entry is followed by one more NUL-terminated field, the original
/// path.
fn parse_status(out: &[u8]) -> Result<Status, GitError> {
    let bad = |what: &str| parse_err("status", what.to_string());
    let mut status = Status::default();
    let mut recs = split_nul(out).into_iter();
    while let Some(rec) = recs.next() {
        let Some(sp) = rec.iter().position(|b| *b == b' ') else {
            return Err(bad("record without a tag"));
        };
        let (tag, rest) = (&rec[..sp], &rec[sp + 1..]);
        match tag {
            b"#" => {
                // Headers hold ASCII plus a branch or upstream name; names are
                // text for display, never used to reach a file.
                let line = text(rest);
                let (key, value) = line.split_once(' ').unwrap_or((&line, ""));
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
            b"1" => {
                let p =
                    fields::<8>(rest).ok_or_else(|| bad("ordinary entry has too few fields"))?;
                let (index, worktree) = xy(p[0])?;
                status.entries.push(StatusEntry::Changed {
                    index,
                    worktree,
                    submodule: submodule(p[1])?,
                    path: path(p[7]),
                });
            }
            b"2" => {
                let p = fields::<9>(rest).ok_or_else(|| bad("rename entry has too few fields"))?;
                let orig = recs
                    .next()
                    .ok_or_else(|| bad("rename entry without original path"))?;
                let (index, worktree) = xy(p[0])?;
                status.entries.push(StatusEntry::Renamed {
                    index,
                    worktree,
                    submodule: submodule(p[1])?,
                    path: path(p[8]),
                    orig_path: path(orig),
                });
            }
            b"u" => {
                let p =
                    fields::<10>(rest).ok_or_else(|| bad("unmerged entry has too few fields"))?;
                let (index, worktree) = xy(p[0])?;
                status.entries.push(StatusEntry::Unmerged {
                    index,
                    worktree,
                    path: path(p[9]),
                });
            }
            b"?" => status
                .entries
                .push(StatusEntry::Untracked { path: path(rest) }),
            b"!" => status
                .entries
                .push(StatusEntry::Ignored { path: path(rest) }),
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
        assert!(!normal.is_clean(), "an untracked file is not clean");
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
        assert!(!every.is_clean());
    }

    #[test]
    fn ignored_only_repo_is_clean() {
        let r = TestRepo::with_commit("st-ignored-only");
        r.write(".gitignore", "*.log\n");
        r.commit_all("ignore");
        r.write("noise.log", "n\n");
        let s = r
            .git()
            .status(
                &r.dir,
                StatusOptions {
                    untracked: UntrackedMode::Normal,
                    ignored: true,
                },
            )
            .unwrap();
        assert_eq!(
            s.entries,
            vec![StatusEntry::Ignored {
                path: "noise.log".into()
            }]
        );
        assert!(s.is_clean(), "ignored files do not make a repo dirty");
    }

    #[test]
    fn type_change_reports_type_changed() {
        let r = TestRepo::with_commit("st-typechange");
        std::fs::remove_file(r.dir.join("README")).unwrap();
        std::os::unix::fs::symlink("sp ace/f.txt", r.dir.join("README")).unwrap();
        let s = r.git().status(&r.dir, StatusOptions::default()).unwrap();
        assert!(
            s.entries.contains(&StatusEntry::Changed {
                index: StatusCode::Unmodified,
                worktree: StatusCode::TypeChanged,
                submodule: None,
                path: "README".into(),
            }),
            "expected a type change entry, got {:?}",
            s.entries
        );
    }

    #[test]
    fn deletions_report_deleted_in_worktree_and_index() {
        let r = TestRepo::with_commit("st-delete");
        std::fs::remove_file(r.dir.join("README")).unwrap();
        let s = r.git().status(&r.dir, StatusOptions::default()).unwrap();
        assert!(
            s.entries.contains(&StatusEntry::Changed {
                index: StatusCode::Unmodified,
                worktree: StatusCode::Deleted,
                submodule: None,
                path: "README".into(),
            }),
            "expected a worktree deletion, got {:?}",
            s.entries
        );
        r.g(&["add", "-u"]);
        let s = r.git().status(&r.dir, StatusOptions::default()).unwrap();
        assert!(
            s.entries.contains(&StatusEntry::Changed {
                index: StatusCode::Deleted,
                worktree: StatusCode::Unmodified,
                submodule: None,
                path: "README".into(),
            }),
            "expected a staged deletion, got {:?}",
            s.entries
        );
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
            [StatusEntry::Unmerged { index, worktree, path }]
                if path == Path::new("README")
                    && *index == StatusCode::Other('U')
                    && *worktree == StatusCode::Other('U')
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
                assert!(
                    !sm.tracked_changes,
                    "a clean nested repo has no tracked changes"
                );
                assert!(!sm.untracked_changes);
            }
            other => panic!("expected submodule change, got {other:?}"),
        }
        // Dirty tracked content inside the nested repo sets the `M` sub flag.
        std::fs::write(sub.join("x"), "changed\n").unwrap();
        let s = r.git().status(&r.dir, StatusOptions::default()).unwrap();
        match &s.entries[0] {
            StatusEntry::Changed {
                submodule: Some(sm),
                ..
            } => {
                assert!(sm.tracked_changes, "a modified nested tracked file sets M");
                assert!(!sm.untracked_changes);
            }
            other => panic!("expected submodule change, got {other:?}"),
        }
        // An untracked file inside the nested repo sets the `U` sub flag.
        std::fs::write(sub.join("new"), "new\n").unwrap();
        let s = r.git().status(&r.dir, StatusOptions::default()).unwrap();
        match &s.entries[0] {
            StatusEntry::Changed {
                submodule: Some(sm),
                ..
            } => {
                assert!(sm.tracked_changes);
                assert!(sm.untracked_changes, "an untracked nested file sets U");
            }
            other => panic!("expected submodule change, got {other:?}"),
        }
    }

    #[test]
    fn parse_status_rejects_unknown_record_tag() {
        let err = parse_status(b"X mystery\0").unwrap_err();
        assert!(
            matches!(
                err,
                GitError::Parse {
                    command: "status",
                    ..
                }
            ),
            "expected a parse error, got {err:?}"
        );
    }

    #[test]
    fn parse_status_rejects_rename_without_original_path() {
        let valid = b"2 R. N... 100644 100644 100644 aaa bbb R100 new\0old\0";
        assert_eq!(parse_status(valid).unwrap().entries.len(), 1);
        let mut out = valid.to_vec();
        out.extend_from_slice(b"2 R. N... 100644 100644 100644 aaa bbb R100 lost\0");
        let err = parse_status(&out).unwrap_err();
        assert!(
            matches!(
                err,
                GitError::Parse {
                    command: "status",
                    ..
                }
            ),
            "expected a parse error, got {err:?}"
        );
    }

    /// APFS refuses non-UTF-8 file names, so plant them straight in the index.
    fn index_only(r: &TestRepo, mode: &str, blob: &str, name: &[u8]) {
        use std::os::unix::ffi::OsStrExt;
        let mut c = crate::git::testutil::git_cmd(
            &r.home(),
            &r.dir,
            &[
                std::ffi::OsStr::new("update-index"),
                std::ffi::OsStr::new("--add"),
                std::ffi::OsStr::new("--cacheinfo"),
            ],
        );
        let mut spec = format!("{mode},{blob},").into_bytes();
        spec.extend_from_slice(name);
        c.arg(std::ffi::OsStr::from_bytes(&spec));
        let out = c.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn non_utf8_paths_survive_byte_for_byte() {
        use std::os::unix::ffi::OsStrExt;
        let r = TestRepo::with_commit("st-bytes");
        let blob = r.g(&["rev-parse", "HEAD:README"]);
        let latin1: &[u8] = b"caf\xe9 d\xe9j\xe0.txt";
        index_only(&r, "100644", &blob, latin1);
        r.g(&["commit", "-q", "-m", "latin1 name"]);
        // The file is committed but absent on disk: a worktree deletion.
        let s = r.git().status(&r.dir, StatusOptions::default()).unwrap();
        let paths: Vec<&[u8]> = s
            .entries
            .iter()
            .filter_map(|e| match e {
                StatusEntry::Changed { path, .. } => Some(path.as_os_str().as_bytes()),
                _ => None,
            })
            .collect();
        assert_eq!(paths, vec![latin1]);

        // Staged rename between two non-UTF-8 names keeps both paths intact.
        let renamed: &[u8] = b"r\xe9nomm\xe9 \xff.txt";
        {
            let mut c = crate::git::testutil::git_cmd(
                &r.home(),
                &r.dir,
                &[
                    std::ffi::OsStr::new("update-index"),
                    std::ffi::OsStr::new("--force-remove"),
                    std::ffi::OsStr::new("--"),
                ],
            );
            c.arg(std::ffi::OsStr::from_bytes(latin1));
            assert!(c.output().unwrap().status.success());
        }
        index_only(&r, "100644", &blob, renamed);
        let s = r.git().status(&r.dir, StatusOptions::default()).unwrap();
        let rename = s
            .entries
            .iter()
            .find_map(|e| match e {
                StatusEntry::Renamed {
                    path, orig_path, ..
                } => Some((path, orig_path)),
                _ => None,
            })
            .expect("a rename entry");
        assert_eq!(rename.0.as_os_str().as_bytes(), renamed);
        assert_eq!(rename.1.as_os_str().as_bytes(), latin1);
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

    /// A committed `config` behind a clean filter that drops the line naming the current
    /// `SDKROOT`. Apple's launcher sets that variable for filters; the real Git does not
    /// (#630, #949). Returns the repository and the SDK path plain Git sees.
    #[cfg(target_os = "macos")]
    fn sdk_filtered(label: &str) -> (TestRepo, String) {
        let r = TestRepo::with_commit(label);
        r.g(&[
            "config",
            "filter.sdk.clean",
            "grep -vF \"SDKROOT=$SDKROOT\"",
        ]);
        r.write(".gitattributes", "config filter=sdk\n");
        r.write("config", "name=demo\n");
        r.commit_all("filtered");
        let sdk = r.g(&["-c", "alias.e=!printf %s \"$SDKROOT\"", "e"]);
        assert!(!sdk.is_empty(), "plain Git sets SDKROOT on this host");
        r.write("config", &format!("name=demo\nSDKROOT={sdk}\n"));
        r.g(&["add", "config"]);
        (r, sdk)
    }

    /// Sets a fixed old mtime, so Git has to run the filter again without the test
    /// waiting on the clock.
    #[cfg(target_os = "macos")]
    fn age(r: &TestRepo, rel: &str) {
        std::fs::File::options()
            .write(true)
            .open(r.dir.join(rel))
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000))
            .unwrap();
    }

    /// #949: a same-size edit that only plain Git's filter run keeps must not read as clean.
    #[test]
    #[cfg(target_os = "macos")]
    fn a_filtered_edit_plain_git_sees_is_not_reported_clean() {
        let (r, sdk) = sdk_filtered("st-sdk-dirty");
        r.write(
            "config",
            &format!("name=demo\nSDKROOT={}\n", "x".repeat(sdk.len())),
        );
        age(&r, "config");
        assert_eq!(
            r.g(&["--no-optional-locks", "status", "--porcelain"]),
            " M config"
        );
        let s = r.git().status(&r.dir, StatusOptions::default()).unwrap();
        assert_eq!(
            s.entries,
            vec![StatusEntry::Changed {
                index: StatusCode::Unmodified,
                worktree: StatusCode::Modified,
                submodule: None,
                path: "config".into(),
            }]
        );
    }

    /// The control: content the filter drops under plain Git stays clean.
    #[test]
    #[cfg(target_os = "macos")]
    fn a_filtered_line_plain_git_drops_is_reported_clean() {
        let (r, _) = sdk_filtered("st-sdk-clean");
        age(&r, "config");
        assert_eq!(r.g(&["--no-optional-locks", "status", "--porcelain"]), "");
        let s = r.git().status(&r.dir, StatusOptions::default()).unwrap();
        assert!(s.is_clean(), "{:?}", s.entries);
    }

    /// A pinned Git other than the default is the one that runs, never swapped for the
    /// launcher.
    #[test]
    fn a_custom_git_runs_status_itself() {
        use std::os::unix::fs::PermissionsExt;
        let r = TestRepo::with_commit("st-custom");
        let log = r.scratch.path().join("calls");
        let wrapper = r.scratch.path().join("custom-git");
        std::fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\necho \"$*\" >> '{}'\nexec /usr/bin/git \"$@\"\n",
                log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        r.write("README", "changed\n");
        let s = r
            .git()
            .program(&wrapper)
            .status(&r.dir, StatusOptions::default())
            .unwrap();
        assert!(!s.is_clean());
        let calls = std::fs::read_to_string(log).unwrap();
        assert_eq!(calls.lines().count(), 1, "{calls}");
        assert!(calls.contains("status --porcelain=v2"), "{calls}");
    }
}
