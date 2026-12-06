//! `git worktree list --porcelain -z`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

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
    pub fn worktree_list(&self, cwd: &Path) -> Result<Vec<Worktree>, GitError> {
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
        assert!(g.prunable.is_some(), "missing dir is reported prunable");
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
        let list = r.git().worktree_list(&bare).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].head, WorktreeHead::Bare);
        assert_eq!(list[0].head_commit, None);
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
}
