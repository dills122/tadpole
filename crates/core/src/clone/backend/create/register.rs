//! Has Git register the new worktree at the target commit, with no files in it.
//!
//! `create` holds the per-repository lock around all of this.
//!
//! # Order
//!
//! 1. For a hidden build, the operation's own directory is made first.
//! 2. `git worktree add --no-checkout --lock --reason initializing`. Git's
//!    `locked` file stays until `finish`, or until the move of a hidden build.
//! 3. The operation takes `index.lock` **as soon as Git returns**, before
//!    anything is checked (#629, see `guard`).
//! 4. The registered `HEAD` is read again. A registration started by name (a
//!    typed start point, or an implicit `HEAD`) whose HEAD is not the target is
//!    taken back (`undo_registration`) and returns `StartMoved`: delegated for a
//!    typed start point, retried once by commit id otherwise, which cannot move
//!    (#736). A mismatch on a by-id registration is a failure.
//! 5. A soft reset leaves what plain Git's own `reset --hard` leaves
//!    (`ORIG_HEAD`, the first `HEAD` reflog line).
//!
//! Only Git's own transient lock refusals are retried, and `worktree add` only
//! when the failed attempt left nothing behind.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use super::operation::{Cx, Fail};
use crate::clone::backend::admin::git_dir_of;
use crate::clone::backend::disk::{canon, exists, is_enospc};
use crate::clone::backend::git_calls::{branch_exists, is_transient_git_lock};
use crate::clone::backend::guard::{take_guard, INITIALIZING};
use crate::types::CommitId;

/// Attempts at registration, and the pause before each retry.
const REGISTER_RETRIES: [std::time::Duration; 3] = [
    std::time::Duration::from_millis(60),
    std::time::Duration::from_millis(200),
    std::time::Duration::from_millis(600),
];

impl Cx<'_> {
    pub(super) fn register(
        &self,
        anchor: &Path,
        wt: &Path,
        branch: Option<&str>,
        start: Option<&str>,
        commit: &CommitId,
    ) -> Result<(), Fail> {
        self.check()?;
        if let Some(holder) = &self.layout.holder {
            // Hidden publication: the operation's own directory exists before
            // Git is asked to register anything inside it.
            let io = |e: io::Error| {
                if is_enospc(&e) {
                    Fail::NoSpace
                } else {
                    Fail::Other(format!("operation directory: {}", e.kind()))
                }
            };
            if let Some(parent) = self.layout.op_dir.parent() {
                fs::create_dir_all(parent).map_err(io)?;
            }
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&self.layout.op_dir)
                .map_err(io)?;
            fs::create_dir(holder).map_err(io)?;
        }
        match self.register_once(anchor, wt, branch, start, commit, true) {
            // No start point was typed and `HEAD` moved after the request was
            // read (an agent committed on the checked-out branch during a
            // burst). The request names `commit`, so it is made there, by id,
            // exactly as when `HEAD` had already moved at the check (#734). The
            // first attempt has been taken back; a commit id cannot move, so
            // this one cannot lose the race again.
            Err(Fail::StartMoved) if start.is_none() => {
                self.register_once(anchor, wt, branch, start, commit, false)
            }
            other => other,
        }
    }

    /// One `git worktree add` and the checks after it. `head_by_name` lets a
    /// request with no typed start point start at `HEAD` when the checkout Git
    /// runs in has `commit` there, for plain Git's reflog text.
    fn register_once(
        &self,
        anchor: &Path,
        wt: &Path,
        branch: Option<&str>,
        start: Option<&str>,
        commit: &CommitId,
        head_by_name: bool,
    ) -> Result<(), Fail> {
        // Git keeps its own `locked` (`initializing`) file, which it writes
        // before anything else and removes at the end of a plain add, until
        // `finish` removes it (#629).
        let mut args: Vec<&OsStr> = vec![
            OsStr::new("worktree"),
            OsStr::new("add"),
            OsStr::new("--no-checkout"),
            OsStr::new("--lock"),
            OsStr::new("--reason"),
            OsStr::new(INITIALIZING),
        ];
        match branch {
            Some(name) => {
                args.push(OsStr::new(if self.branch_args.force { "-B" } else { "-b" }));
                args.push(OsStr::new(name));
                if self.branch_args.no_track {
                    args.push(OsStr::new("--no-track"));
                }
            }
            None => args.push(OsStr::new("--detach")),
        }
        args.push(wt.as_os_str());
        // No typed start point means the command line had none: Git starts at
        // `HEAD` and the new branch's reflog says "Created from HEAD". Only when
        // the checkout Git runs in has that very commit at `HEAD`; otherwise
        // (a request made from another worktree) the commit id is the start.
        let implicit_head = head_by_name
            && start.is_none()
            && branch.is_some()
            && self.git_head(anchor).is_some_and(|h| h == *commit);
        args.push(OsStr::new(match start {
            Some(s) => s,
            None if implicit_head => "HEAD",
            None => commit.as_str(),
        }));
        self.hook("before-add");
        self.add_worktree(anchor, wt, branch, &args)?;
        // The worktree has no index yet: lock it at once, so no commit there can
        // record a tree with every file deleted (#629).
        self.guard(wt)?;
        #[cfg(test)]
        if let Some(h) = self.backend.step_hook.lock().unwrap().as_ref() {
            h("registered");
        }
        // Re-read the registered HEAD and verify the intended target.
        let head = self.git_head(wt);
        if !matches!(&head, Some(h) if *h == *commit) {
            // Git resolved the start point by name again, and it no longer names
            // the commit eligibility read (a `git fetch` is enough, and it may
            // move again before anything here looks). That is a lost race, not
            // a fault: take back exactly what was just registered and let plain
            // Git do the request. A start given as a commit id cannot move, so a
            // mismatch there is a real fault and stays visible.
            let by_name = start.is_some() || implicit_head;
            return match &head {
                Some(h) if by_name => {
                    self.undo_registration(anchor, wt, branch, h)?;
                    Err(Fail::StartMoved)
                }
                _ => Err(Fail::Other(format!(
                    "registered HEAD {} is not the target {}",
                    head.as_ref().map_or("(unreadable)", |h| h.as_str()),
                    commit.as_str()
                ))),
            };
        }
        // Plain Git finishes `worktree add` with `git reset --hard` in the new
        // worktree. That leaves `ORIG_HEAD` and, on a branch, the reflog line
        // `reset: moving to HEAD`. `--no-checkout` skips it, and the files are
        // written by the later steps, so make the same two records here. A soft
        // reset touches neither the index nor any file.
        self.check()?;
        // Idempotent, so a lock another process holds for a moment (the branch
        // ref is locked to move it) is waited out the same way.
        let mut retries = REGISTER_RETRIES.iter();
        loop {
            let reset = self.git(
                wt,
                &["reset", "--soft", "--quiet", "HEAD"].map(OsStr::new),
                None,
            );
            match (reset, retries.next()) {
                (Ok(_), _) => return Ok(()),
                (Err(Fail::Other(m)), Some(pause)) if is_transient_git_lock(&m) => {
                    self.check()?;
                    std::thread::sleep(*pause);
                }
                (Err(e), _) => return Err(e),
            }
        }
    }

    /// `git worktree add`, retried a few times when another process holds a
    /// lock Git wanted (Git's own refusal is transient). A retry happens only
    /// when the failed attempt left nothing behind.
    fn add_worktree(
        &self,
        anchor: &Path,
        wt: &Path,
        branch: Option<&str>,
        args: &[&OsStr],
    ) -> Result<(), Fail> {
        let mut retries = REGISTER_RETRIES.iter();
        loop {
            let failure = match self.git(anchor, args, None) {
                Ok(_) => return Ok(()),
                Err(Fail::Other(m)) if is_transient_git_lock(&m) => m,
                Err(other) => return Err(other),
            };
            let left_something = exists(wt)
                || self
                    .git
                    .worktree_list(anchor)
                    .map(|l| l.iter().any(|w| canon(&w.path) == canon(wt)))
                    .unwrap_or(true)
                || branch.is_some_and(|b| {
                    branch_exists(self.git, anchor, b, self.cancel.as_deref()).unwrap_or(true)
                });
            let Some(pause) = retries.next().filter(|_| !left_something) else {
                return Err(Fail::Other(failure));
            };
            self.check()?;
            std::thread::sleep(*pause);
        }
    }

    /// Takes this operation's index lock in `wt`'s admin directory (#629).
    fn guard(&self, wt: &Path) -> Result<(), Fail> {
        let admin = git_dir_of(wt).ok_or_else(|| Fail::Other("worktree .git unreadable".into()))?;
        take_guard(&admin, &self.op).map_err(|e| {
            if is_enospc(&e) {
                Fail::NoSpace
            } else {
                Fail::Other(format!("index lock: {}", e.kind()))
            }
        })
    }
}
