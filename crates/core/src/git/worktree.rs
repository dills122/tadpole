//! `git worktree list --porcelain -z`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::types::CommitId;

use super::command::{parse_err, path, split_nul, text, RunOpts};
use super::{Git, GitError};

/// A `locked` or `prunable` annotation, with Git's reason when it gave one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marker {
    pub reason: Option<String>,
}

/// What a worktree's HEAD points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeHead {
    /// On a branch. Holds the full ref, for example `refs/heads/main`.
    Branch(String),
    Detached,
    /// The main entry of a bare repository.
    Bare,
}

/// One entry of `git worktree list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    /// `None` for a bare entry or an unborn branch.
    pub head_commit: Option<CommitId>,
    pub head: WorktreeHead,
    pub locked: Option<Marker>,
    /// Git considers the entry stale, for example its directory is gone. Report
    /// only: never prune on this alone (a missing path or offline volume is
    /// never deletion).
    pub prunable: Option<Marker>,
}

impl Git {
    /// Lists the worktrees of the repository containing `cwd`, main entry first.
    ///
    /// A list that fails because another process is half way through, or just finishing,
    /// `git worktree add` (its admin directory exists before its `commondir` file does,
    /// and its "initializing" `locked` file goes away) is read again a few times; the read changes nothing. A directory that stays broken is still an
    /// error, never a partial list.
    pub fn worktree_list(&self, cwd: &Path) -> Result<Vec<Worktree>, GitError> {
        retrying(|| self.worktree_list_once(cwd), std::thread::sleep)
    }

    fn worktree_list_once(&self, cwd: &Path) -> Result<Vec<Worktree>, GitError> {
        let out = self.run_ok(
            cwd,
            &[
                OsStr::new("worktree"),
                OsStr::new("list"),
                OsStr::new("--porcelain"),
                OsStr::new("-z"),
            ],
            RunOpts::default(),
        )?;
        parse_worktrees(&out)
    }
}

/// Pauses before each re-read when a list raced a half-made sibling.
const RACE_RETRY_PAUSES: [Duration; 3] = [
    Duration::from_millis(20),
    Duration::from_millis(60),
    Duration::from_millis(200),
];

/// Git's own text when a read meets another process's `git worktree add` half way:
/// `fatal: failed to read worktrees/<id>/commondir` (the admin directory exists before its
/// files do) [measured: docs/gates/evidence/flakes.md sections 1 and 17], or
/// `fatal: failed to read '.git/worktrees/<id>/locked': No such file or directory` (the add
/// removes its "initializing" lock after the list saw it) [measured: main CI run
/// 48922381129, #716].
fn is_half_made_sibling(e: &GitError) -> bool {
    matches!(e, GitError::Failed { stderr, .. }
        if stderr.contains("failed to read")
            && (stderr.contains("/commondir") || stderr.contains("/locked")))
}

/// Runs `op`, and again after each pause while it fails with [`is_half_made_sibling`], at
/// most [`RACE_RETRY_PAUSES`] more times. `pause` is injected so tests never wait.
fn retrying<T>(
    mut op: impl FnMut() -> Result<T, GitError>,
    mut pause: impl FnMut(Duration),
) -> Result<T, GitError> {
    let mut pauses = RACE_RETRY_PAUSES.iter();
    loop {
        match op() {
            Err(e) if is_half_made_sibling(&e) => match pauses.next() {
                Some(p) => pause(*p),
                None => return Err(e),
            },
            other => return other,
        }
    }
}

/// Parses `worktree list --porcelain -z`: NUL-terminated attribute fields, an
/// empty field between entries.
fn parse_worktrees(out: &[u8]) -> Result<Vec<Worktree>, GitError> {
    const CMD: &str = "worktree";
    let mut list = Vec::new();
    let mut cur: Option<Worktree> = None;
    let mut bare = false;
    let flush = |cur: &mut Option<Worktree>, bare: &mut bool, list: &mut Vec<Worktree>| {
        if let Some(mut w) = cur.take() {
            if *bare {
                w.head = WorktreeHead::Bare;
            }
            list.push(w);
        }
        *bare = false;
    };
    // `split_nul` drops only the final empty field, so entry separators stay.
    let mut fields = split_nul(out);
    fields.push(b""); // sentinel closes the last entry
    for field in fields {
        if field.is_empty() {
            flush(&mut cur, &mut bare, &mut list);
            continue;
        }
        let (key, value) = match field.iter().position(|b| *b == b' ') {
            Some(i) => (&field[..i], Some(&field[i + 1..])),
            None => (field, None),
        };
        if key == b"worktree" {
            if cur.is_some() {
                return Err(parse_err(CMD, "entry without separator"));
            }
            let p = value.ok_or_else(|| parse_err(CMD, "worktree line without path"))?;
            cur = Some(Worktree {
                path: path(p),
                head_commit: None,
                head: WorktreeHead::Detached,
                locked: None,
                prunable: None,
            });
            continue;
        }
        let w = cur
            .as_mut()
            .ok_or_else(|| parse_err(CMD, "attribute before worktree line"))?;
        let reason = || Marker {
            reason: value.map(text).filter(|r| !r.is_empty()),
        };
        match key {
            b"HEAD" => {
                let oid = text(value.unwrap_or_default());
                // Git prints all zeros for an unborn branch.
                if !oid.is_empty() && oid.bytes().any(|b| b != b'0') {
                    w.head_commit = Some(CommitId::new(oid));
                }
            }
            b"branch" => w.head = WorktreeHead::Branch(text(value.unwrap_or_default())),
            b"detached" => w.head = WorktreeHead::Detached,
            b"bare" => bare = true,
            b"locked" => w.locked = Some(reason()),
            b"prunable" => w.prunable = Some(reason()),
            _ => {} // attributes added by newer Git are ignored
        }
    }
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::super::testutil::TestRepo;
    use super::*;

    #[test]
    fn lists_main_detached_branch_locked_and_prunable() {
        let r = TestRepo::with_commit("wt-list");
        let head = r.head();
        let sp = r.scratch.path().join("wt with space ü");
        let br = r.scratch.path().join("wt-branch");
        let gone = r.scratch.path().join("wt-gone");
        r.g(&["worktree", "add", "-q", "--detach", sp.to_str().unwrap()]);
        r.g(&["worktree", "add", "-q", "-b", "feat", br.to_str().unwrap()]);
        r.g(&[
            "worktree",
            "lock",
            "--reason",
            "on usb",
            br.to_str().unwrap(),
        ]);
        r.g(&["worktree", "add", "-q", "--detach", gone.to_str().unwrap()]);
        std::fs::remove_dir_all(&gone).unwrap();

        let list = r.git().worktree_list(&r.dir).unwrap();
        assert_eq!(list.len(), 4);
        assert_eq!(list[0].path, r.dir);
        assert_eq!(list[0].head, WorktreeHead::Branch("refs/heads/main".into()));
        assert_eq!(list[0].head_commit, Some(CommitId::new(head.clone())));
        assert_eq!(list[0].locked, None);

        let by = |p: &Path| list.iter().find(|w| w.path == p).expect("entry");
        assert_eq!(by(&sp).head, WorktreeHead::Detached);
        assert_eq!(by(&br).head, WorktreeHead::Branch("refs/heads/feat".into()));
        assert_eq!(
            by(&br).locked,
            Some(Marker {
                reason: Some("on usb".into())
            })
        );
        let g = by(&gone);
        assert_eq!(
            g.prunable,
            Some(Marker {
                reason: Some("gitdir file points to non-existent location".into())
            }),
            "missing dir is reported prunable with Git's reason"
        );
        // Reporting is not pruning: Git still lists it.
        assert_eq!(r.git().worktree_list(&r.dir).unwrap().len(), 4);
    }

    #[test]
    fn works_from_inside_a_linked_worktree() {
        let r = TestRepo::with_commit("wt-from-linked");
        let w = r.scratch.path().join("linked");
        r.g(&["worktree", "add", "-q", "--detach", w.to_str().unwrap()]);
        let list = r.git().worktree_list(&w).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].path, r.dir);
    }

    #[test]
    fn lock_without_reason_and_bare_repo() {
        let r = TestRepo::with_commit("wt-lock");
        let w = r.scratch.path().join("l2");
        r.g(&["worktree", "add", "-q", "--detach", w.to_str().unwrap()]);
        r.g(&["worktree", "lock", w.to_str().unwrap()]);
        let list = r.git().worktree_list(&r.dir).unwrap();
        assert_eq!(list[1].locked, Some(Marker { reason: None }));

        let bare = r.scratch.path().join("bare.git");
        r.g(&["init", "-q", "--bare", bare.to_str().unwrap()]);
        r.g(&["push", "-q", bare.to_str().unwrap(), "main:refs/heads/main"]);
        let linked = r.scratch.path().join("bare-linked");
        r.g_in(
            &bare,
            &["worktree", "add", "-q", linked.to_str().unwrap(), "main"],
        );
        let list = r.git().worktree_list(&bare).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].head, WorktreeHead::Bare);
        assert_eq!(list[0].head_commit, None);
        assert_eq!(list[1].path, linked);
        assert_eq!(
            list[1].head,
            WorktreeHead::Branch("refs/heads/main".into()),
            "the bare flag does not leak into the linked entry"
        );
    }

    #[test]
    fn a_worktree_entry_without_a_separator_is_a_parse_error() {
        let err = parse_worktrees(b"worktree /a\0worktree /b\0\0").unwrap_err();
        assert!(
            matches!(
                err,
                GitError::Parse {
                    command: "worktree",
                    ..
                }
            ),
            "{err:?}"
        );
    }

    #[test]
    fn non_utf8_worktree_path_survives_byte_for_byte() {
        use std::os::unix::ffi::OsStrExt;
        let raw: &[u8] = b"worktree /tmp/wt-\xff\0HEAD 1111111111111111111111111111111111111111\0branch refs/heads/main\0\0";
        let list = parse_worktrees(raw).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(
            list[0].path.as_os_str().as_bytes(),
            b"/tmp/wt-\xff".as_slice()
        );
        assert_eq!(list[0].head, WorktreeHead::Branch("refs/heads/main".into()));
    }

    #[test]
    fn half_made_sibling_needs_failed_to_read_and_a_race_hint() {
        let failed = |stderr: &str| GitError::Failed {
            command: "worktree".into(),
            code: Some(128),
            stderr: stderr.into(),
        };
        assert!(is_half_made_sibling(&failed(
            "fatal: failed to read worktrees/w3/commondir: Undefined error: 0"
        )));
        assert!(is_half_made_sibling(&failed(
            "fatal: failed to read '.git/worktrees/w09/locked': No such file or directory"
        )));
        assert!(!is_half_made_sibling(&failed(
            "fatal: failed to read config: Permission denied"
        )));
        assert!(!is_half_made_sibling(&failed(
            "fatal: cannot chdir to '.git/worktrees/w/locked': Not a directory"
        )));
        assert!(!is_half_made_sibling(&failed(
            "fatal: cannot open 'worktrees/w/commondir'"
        )));
    }

    #[test]
    fn unborn_branch_has_no_head_commit() {
        let r = TestRepo::unborn("wt-unborn");
        let list = r.git().worktree_list(&r.dir).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].head_commit, None);
        assert_eq!(list[0].head, WorktreeHead::Branch("refs/heads/main".into()));
    }

    #[test]
    fn not_a_repository_is_a_failed_error() {
        let s = super::super::testutil::Scratch::new("wt-none");
        let err = s.git().worktree_list(s.path()).unwrap_err();
        assert!(matches!(err, GitError::Failed { ref command, .. } if command == "worktree"));
    }

    // ---- a read that races a half-made sibling (issue #209) ------------------------

    fn commondir_failure() -> GitError {
        GitError::Failed {
            command: "worktree".into(),
            code: Some(128),
            stderr: "fatal: failed to read worktrees/w3/commondir: Undefined error: 0".into(),
        }
    }

    #[test]
    fn a_read_that_hit_a_half_made_sibling_is_tried_again() {
        let mut calls = 0;
        let mut pauses = 0;
        let got = retrying(
            || {
                calls += 1;
                if calls <= 2 {
                    Err(commondir_failure())
                } else {
                    Ok(calls)
                }
            },
            |_| pauses += 1,
        );
        assert_eq!(got, Ok(3));
        assert_eq!(pauses, 2);
    }

    #[test]
    fn any_other_failure_is_not_retried() {
        let mut calls = 0;
        let other = GitError::Failed {
            command: "worktree".into(),
            code: Some(128),
            stderr: "fatal: not a git repository".into(),
        };
        let got: Result<(), _> = retrying(
            || {
                calls += 1;
                Err(other.clone())
            },
            |_| panic!("no pause for an unrelated failure"),
        );
        assert_eq!(got, Err(other));
        assert_eq!(calls, 1);
    }

    #[test]
    fn the_retry_is_bounded_and_the_last_error_is_kept() {
        let mut calls = 0;
        let got: Result<(), _> = retrying(
            || {
                calls += 1;
                Err(commondir_failure())
            },
            |_| {},
        );
        assert_eq!(got, Err(commondir_failure()));
        assert_eq!(calls, 1 + RACE_RETRY_PAUSES.len());
    }

    fn locked_failure() -> GitError {
        GitError::Failed {
            command: "worktree".into(),
            code: Some(128),
            stderr: "fatal: failed to read '.git/worktrees/w09/locked': No such file or directory"
                .into(),
        }
    }

    #[test]
    fn a_read_that_lost_the_initializing_lock_to_a_finishing_add_is_tried_again() {
        // `git worktree add` removes its `locked` ("initializing") file when it ends; a list
        // that saw the file and then lost it prints this (main CI run 48922381129, #716).
        let mut calls = 0;
        let got = retrying(
            || {
                calls += 1;
                if calls == 1 {
                    Err(locked_failure())
                } else {
                    Ok(calls)
                }
            },
            |_| {},
        );
        assert_eq!(got, Ok(2));
    }

    #[test]
    fn a_locked_file_that_stays_unreadable_is_still_an_error_with_gits_own_words() {
        // The predicate must match what real Git prints, and it must fail closed.
        let r = TestRepo::with_commit("wt-locked-unreadable");
        r.git()
            .run_ok(
                &r.dir,
                &[
                    OsStr::new("worktree"),
                    OsStr::new("add"),
                    OsStr::new("-b"),
                    OsStr::new("side"),
                    r.dir.join("side").as_os_str(),
                ],
                RunOpts::default(),
            )
            .unwrap();
        let admin = r.dir.join(".git/worktrees/side");
        // A directory where the file should be: reading it fails the same way.
        std::fs::create_dir(admin.join("locked")).unwrap();
        let err = r.git().worktree_list(&r.dir).unwrap_err();
        assert!(is_half_made_sibling(&err), "{err:?}");
    }

    #[test]
    fn a_sibling_that_never_finishes_is_still_an_error_with_gits_own_words() {
        // The predicate must match what real Git prints, and a permanently broken admin
        // directory must stay an error (fail closed), not an empty or partial list.
        let r = TestRepo::with_commit("wt-half-made");
        // The state `git worktree add` passes through: the admin directory and its
        // `commondir` file exist, the file is still empty.
        let admin = r.dir.join(".git/worktrees/half");
        std::fs::create_dir_all(&admin).unwrap();
        std::fs::write(admin.join("gitdir"), "/nowhere/.git\n").unwrap();
        std::fs::write(admin.join("commondir"), "").unwrap();
        let err = r.git().worktree_list(&r.dir).unwrap_err();
        assert!(is_half_made_sibling(&err), "{err:?}");
    }
}
