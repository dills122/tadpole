//! Force removal (backlog item 5.3; scenario S12).
//!
//! The separate, single-item path for a worktree that normal removal ([`crate::remove`])
//! refuses because it holds work: tracked changes, untracked or ignored files, a nested
//! repository, an unfinished merge or rebase, a submodule, a detached commit, or a branch
//! not confirmed merged. It is never automatic and never bulk: one worktree per call, and
//! only after the user typed the worktree's full path.
//!
//! # Flow
//!
//! 1. [`ForceRemover::review`] reads Git and the disk and returns a [`ForceReview`]: the
//!    exact path, the listings of what will be lost ([`ForceReview::preview`]), and the
//!    named [`Risk`]s. It is read-only. It refuses ([`Refused`]) when a hard block applies
//!    or when normal removal would already work (nothing to force).
//! 2. [`ForceConfirmation::new`] needs the text the user typed. Only the exact path
//!    ([`ForceReview::phrase`]) passes (a trailing newline is ignored, nothing else is).
//!    Anything else, including nothing, is [`NotConfirmed`]: cancelling is just not
//!    confirming, and nothing is touched.
//! 3. [`ForceRemover::force_remove`] **reads everything again**. A hard block found now
//!    refuses; a worktree that differs from what was shown withdraws. Only then does it run
//!    `git worktree remove --force`.
//!
//! # Hard blocks (never overridden by force)
//!
//! The main checkout, a locked worktree (Git would need a second `--force`; this module
//! never gives one), anything using the directory now (a process, a change inside the
//! settle period), a missing or unreadable directory, and any check that could not run
//! (so what would be lost cannot be shown). The match in [`blocks`] lists every
//! [`Reason`] so a new one cannot be added without a decision here.
//!
//! What force does override is the evidence that something is worth keeping: local data,
//! unmerged or unproven history, and recorded activity inside the inactivity period. Each
//! is shown as a [`Risk`] before the user types anything.
//!
//! # Known limits
//!
//! - Listings are capped by the preview ([`Listing::shown`]); totals are exact. Nested
//!   repositories are searched for below the shown untracked entries only, to a bounded depth
//!   and size.
//! - Time of check to time of use, as in `remove.rs`: a process can start between the last
//!   recheck and the Git call.
//! - The branch is never touched. A detached HEAD's commit is reported
//!   ([`ForceRemoved::detached_commit`]) so it can be kept with `git branch`; it stays
//!   in the object database until Git prunes it (the worktree's own reflog is deleted with it).

#![allow(dead_code)] // Not served over RPC yet; the removal screens (5.5) call it.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use treepool_core::classify::activity::Clock;
use treepool_core::classify::groups::{LocalItem, Reason};
use treepool_core::clone::idle::{Idle, IdlePolicy};
use treepool_core::git::{Git, REPO_ENV_VARS};
use treepool_core::types::CommitId;

use crate::remove::{self, Listing, Preview, Remover, Request, Settings};

/// Most characters of Git's stderr kept in a failure.
const DETAIL_MAX: usize = 300;

/// Something the removal will lose or cannot undo, named for the confirmation screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Risk {
    /// Staged or unstaged changes to tracked files are discarded.
    TrackedChanges {
        total: usize,
    },
    /// Files Git does not track are deleted.
    Untracked {
        total: usize,
    },
    /// Untracked directories that are Git repositories themselves. Their commits and
    /// branches are deleted with them.
    NestedRepositories(Vec<PathBuf>),
    /// Ignored files (build output, caches, local config) are deleted.
    Ignored {
        total: usize,
    },
    /// Some ignored names look like credentials (`.env`, keys). They are deleted.
    IgnoredLooksLikeSecrets,
    Submodules {
        total: usize,
    },
    /// An unfinished merge, rebase, cherry-pick or conflicted index is abandoned.
    UnfinishedOperation,
    /// A detached HEAD: this commit may be reachable from no branch.
    DetachedCommit(CommitId),
    /// The branch is not confirmed merged. It is kept, so its commits stay.
    BranchNotConfirmedMerged,
    /// Normal removal refuses and no more specific risk applies (for example history that
    /// could not be proven merged).
    NotProvenSafe,
    /// Activity was recorded inside the inactivity period.
    RecentActivity {
        days: u32,
        threshold_days: u32,
    },
}

/// What force would do, for the screen. Read-only; made by [`ForceRemover::review`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForceReview {
    preview: Preview,
    /// Everything that will be lost, named. Never empty: when no specific risk applies,
    /// [`Risk::NotProvenSafe`] says normal removal still refused.
    pub risks: Vec<Risk>,
    /// The text the user must type to confirm: the worktree's full path.
    pub phrase: String,
}

impl ForceReview {
    /// The listings of what removal deletes (capped lists, exact totals).
    pub fn preview(&self) -> &Preview {
        &self.preview
    }

    /// The branch is left in place by force removal.
    pub fn branch_is_kept(&self) -> bool {
        self.preview.branch.is_some()
    }
}

/// The typed text did not match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotConfirmed;

/// The user's typed confirmation of one reviewed worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForceConfirmation {
    shown: Preview,
}

impl ForceConfirmation {
    /// `typed` must equal [`ForceReview::phrase`] exactly (a trailing newline is ignored).
    pub fn new(review: &ForceReview, typed: &str) -> Result<Self, NotConfirmed> {
        let typed = typed.trim_end_matches(['\n', '\r']);
        if typed.is_empty() || typed != review.phrase {
            return Err(NotConfirmed);
        }
        Ok(Self {
            shown: review.preview.clone(),
        })
    }
}

/// Why nothing was done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// Git does not list the path as a worktree of this repository.
    NotRegistered,
    /// Git could not list the worktrees.
    ListFailed(String),
    /// A hard block applies. Carries the evidence.
    Blocked(Vec<Reason>),
    /// Normal removal would already work. Use it.
    NotNeeded,
}

/// What differs from what the user was shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Changed {
    Path,
    Head,
    Branch,
    /// A file, ignored entry or state that removal would lose is different.
    AtRisk,
    /// The classification or the full ignored list differs.
    Assessment,
}

/// A worktree that was force-removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForceRemoved {
    pub removed: remove::Removed,
    /// For a detached worktree: the commit it was on. Run `git branch <name> <commit>`
    /// to keep it.
    pub detached_commit: Option<CommitId>,
}

/// The result of one force-removal request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Removed(ForceRemoved),
    /// Refused on the recheck. Nothing was changed.
    Refused(Refused),
    /// The worktree differs from what was confirmed. Nothing was changed.
    Withdrawn(Vec<Changed>),
    /// Git did not remove it, or its answer could not be checked.
    Failed {
        detail: String,
        still_registered: Option<bool>,
    },
}

/// The force-removal engine. Wraps a [`Remover`] for reading; owns the one forced call.
pub struct ForceRemover<'a> {
    remover: Remover<'a>,
    git: Git,
    /// `Some` when Git runs with a scrubbed environment and this `HOME`.
    git_home: Option<PathBuf>,
}

impl<'a> ForceRemover<'a> {
    /// Git with the caller's environment minus repository-selecting variables.
    pub fn inherit(clock: &'a dyn Clock) -> Self {
        Self {
            remover: Remover::inherit(clock),
            git: Git::new(),
            git_home: None,
        }
    }

    /// Git with a scrubbed environment: no global or system config, `HOME=home`.
    pub fn scrubbed(home: impl Into<PathBuf>, clock: &'a dyn Clock) -> Self {
        let home = home.into();
        Self {
            remover: Remover::scrubbed(home.clone(), clock),
            git: Git::new().scrubbed(home.clone()),
            git_home: Some(home),
        }
    }

    #[must_use]
    pub fn with_settings(mut self, settings: Settings) -> Self {
        self.remover = self.remover.with_settings(settings);
        self
    }

    /// Replaces the idle detector. For tests that need a deterministic answer.
    #[must_use]
    pub fn with_idle_probe(
        mut self,
        probe: impl Fn(&Path, Duration, IdlePolicy) -> Idle + 'a,
    ) -> Self {
        self.remover = self.remover.with_idle_probe(probe);
        self
    }

    /// What force would delete, and what the user must type. Read-only.
    pub fn review(&self, req: &Request<'_>) -> Result<ForceReview, Refused> {
        let preview = self.read(req)?;
        if preview.removable() {
            return Err(Refused::NotNeeded);
        }
        Ok(ForceReview {
            risks: risks_of(&preview),
            phrase: preview.path.to_string_lossy().into_owned(),
            preview,
        })
    }

    /// Force-removes the worktree if, and only if, a fresh check finds no hard block and the
    /// worktree is what `confirm` was made from.
    pub fn force_remove(&self, req: &Request<'_>, confirm: &ForceConfirmation) -> Outcome {
        let now = match self.read(req) {
            Ok(p) => p,
            Err(refused) => return Outcome::Refused(refused),
        };
        let changed = differences(&confirm.shown, &now);
        if !changed.is_empty() {
            return Outcome::Withdrawn(changed);
        }

        let detached_commit = now.at_risk.detached_head.clone();
        if let Err(detail) = self.git_force_remove(req.repo_dir, &now.path) {
            return Outcome::Failed {
                detail,
                still_registered: self.is_registered(req.repo_dir, &now.path),
            };
        }
        // Plain Git is the oracle: believe the listing, not the exit code.
        match self.is_registered(req.repo_dir, &now.path) {
            Some(false) => {}
            Some(true) => {
                return Outcome::Failed {
                    detail: "Git reported success but still lists the worktree".into(),
                    still_registered: Some(true),
                }
            }
            None => {
                return Outcome::Failed {
                    detail: "Git reported success but the worktree list could not be read".into(),
                    still_registered: None,
                }
            }
        }
        let branch_intact = now
            .branch
            .as_deref()
            .map(|b| matches!(self.git.rev_parse(req.repo_dir, b), Ok(Some(_))));
        Outcome::Removed(ForceRemoved {
            removed: remove::Removed {
                path: now.path,
                branch: now.branch,
                branch_intact,
            },
            detached_commit,
        })
    }

    /// A fresh preview with the hard blocks applied.
    fn read(&self, req: &Request<'_>) -> Result<Preview, Refused> {
        let preview = self.remover.preview(req).map_err(|e| match e {
            remove::Refused::NotRegistered => Refused::NotRegistered,
            remove::Refused::ListFailed(m) => Refused::ListFailed(m),
            // `preview` does not produce this; fail closed if that ever changes.
            remove::Refused::NotReady(c) => Refused::Blocked(c.reasons),
        })?;
        let hard = blocks(&preview);
        if hard.is_empty() {
            Ok(preview)
        } else {
            Err(Refused::Blocked(hard))
        }
    }

    /// `git worktree remove --force -- <path>` in the primary checkout. One `--force`, never
    /// two: a locked worktree is a hard block before this is reached.
    fn git_force_remove(&self, repo_dir: &Path, path: &Path) -> Result<(), String> {
        let out = self
            .git_command(repo_dir)
            .args(force_args(path))
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("could not run Git: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            let text = String::from_utf8_lossy(&out.stderr);
            Err(text.trim().chars().take(DETAIL_MAX).collect())
        }
    }

    fn git_command(&self, cwd: &Path) -> Command {
        let mut cmd = Command::new(self.git.program_path());
        cmd.current_dir(cwd).env_clear();
        match &self.git_home {
            Some(home) => {
                cmd.env("PATH", "/usr/bin:/bin")
                    .env("HOME", home)
                    .env("XDG_CONFIG_HOME", home.join(".config"))
                    .env("GIT_CONFIG_GLOBAL", "/dev/null")
                    .env("GIT_CONFIG_SYSTEM", "/dev/null")
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .env("GIT_ATTR_NOSYSTEM", "1");
            }
            None => {
                cmd.envs(
                    std::env::vars_os()
                        .filter(|(k, _)| !REPO_ENV_VARS.iter().any(|v| OsStr::new(v) == k)),
                );
            }
        }
        cmd.env("GIT_TERMINAL_PROMPT", "0").env("LC_ALL", "C");
        cmd
    }

    /// Whether Git lists `path`. `None` when Git could not answer.
    fn is_registered(&self, repo_dir: &Path, path: &Path) -> Option<bool> {
        self.git
            .worktree_list(repo_dir)
            .ok()
            .map(|list| list.iter().any(|w| same_path(&w.path, path)))
    }
}

/// The arguments of the one destructive Git call: a single `--force`.
fn force_args(path: &Path) -> Vec<OsString> {
    vec![
        "worktree".into(),
        "remove".into(),
        "--force".into(),
        "--".into(),
        path.as_os_str().to_owned(),
    ]
}

/// The evidence force never overrides. Exhaustive on purpose.
fn blocks(preview: &Preview) -> Vec<Reason> {
    let mut hard: Vec<Reason> = preview
        .classification
        .reasons
        .iter()
        .filter(|r| match r {
            Reason::MainCheckout
            | Reason::Locked
            | Reason::ProtectionUnknown(_)
            | Reason::InUse(_)
            | Reason::DirectoryMissing
            | Reason::PresenceUnknown
            | Reason::IdleNotChecked
            | Reason::IdleUnknown(_)
            | Reason::ActivityUnknown(_)
            | Reason::HeadNotObserved
            | Reason::LocalDataUnknown(_) => true,
            Reason::RecentActivity { .. }
            | Reason::Inactive { .. }
            | Reason::IdleChecked
            | Reason::MergeNotChecked
            | Reason::HeadMoved { .. }
            | Reason::MergeUnknown(_)
            | Reason::MergeNotConfirmed
            | Reason::IncludedInTarget
            | Reason::BranchAdvanced
            | Reason::NeverAdvanced
            | Reason::HistoryUnproven
            | Reason::LocalData(_) => false,
        })
        .cloned()
        .collect();
    // A protection is a block even if no reason said so.
    if hard.is_empty() && preview.classification.protection.is_some() {
        hard.push(Reason::MainCheckout);
    }
    hard
}

fn risks_of(preview: &Preview) -> Vec<Risk> {
    let at = &preview.at_risk;
    let mut risks = Vec::new();
    if at.tracked_changes.total > 0 {
        risks.push(Risk::TrackedChanges {
            total: at.tracked_changes.total,
        });
    }
    if at.untracked.total > 0 {
        risks.push(Risk::Untracked {
            total: at.untracked.total,
        });
    }
    let nested = nested_repositories(&preview.path, &at.untracked);
    if !nested.is_empty() {
        risks.push(Risk::NestedRepositories(nested));
    }
    if at.ignored.total > 0 {
        risks.push(Risk::Ignored {
            total: at.ignored.total,
        });
    }
    let reasons = &preview.classification.reasons;
    if reasons.contains(&Reason::LocalData(LocalItem::Ignored)) {
        risks.push(Risk::IgnoredLooksLikeSecrets);
    }
    if at.submodules.total > 0 {
        risks.push(Risk::Submodules {
            total: at.submodules.total,
        });
    }
    if at.conflicts {
        risks.push(Risk::UnfinishedOperation);
    }
    if let Some(commit) = &at.detached_head {
        risks.push(Risk::DetachedCommit(commit.clone()));
    }
    if reasons
        .iter()
        .any(|r| matches!(r, Reason::MergeNotConfirmed | Reason::MergeUnknown(_)))
    {
        risks.push(Risk::BranchNotConfirmedMerged);
    }
    for r in reasons {
        if let Reason::RecentActivity {
            days,
            threshold_days,
        } = r
        {
            risks.push(Risk::RecentActivity {
                days: *days,
                threshold_days: *threshold_days,
            });
        }
    }
    if risks.is_empty() {
        risks.push(Risk::NotProvenSafe);
    }
    risks
}

/// Deepest directory level searched below a shown untracked entry.
const NESTED_DEPTH: usize = 8;
/// Most directory entries read per shown untracked entry.
const NESTED_BUDGET: usize = 20_000;

/// Repositories inside the shown untracked entries: the entry itself or a directory below it
/// that holds a `.git`. `git status` collapses an untracked directory to its top entry, so
/// the search goes down. It is bounded and does not follow symlinks.
fn nested_repositories(worktree: &Path, untracked: &Listing) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in &untracked.shown {
        let mut budget = NESTED_BUDGET;
        if let Some(repo) = find_repository(worktree, entry, NESTED_DEPTH, &mut budget) {
            found.push(repo);
        }
    }
    found
}

/// The first directory at or below `rel` (relative to `root`) that holds a `.git`.
fn find_repository(root: &Path, rel: &Path, depth: usize, budget: &mut usize) -> Option<PathBuf> {
    let dir = root.join(rel);
    match fs::symlink_metadata(&dir) {
        Ok(m) if m.is_dir() => {}
        _ => return None,
    }
    if fs::symlink_metadata(dir.join(".git")).is_ok() {
        return Some(rel.to_path_buf());
    }
    if depth == 0 {
        return None;
    }
    let mut children: Vec<_> = fs::read_dir(&dir).ok()?.flatten().collect();
    children.sort_by_key(|c| c.file_name());
    for child in children {
        if *budget == 0 {
            return None;
        }
        *budget -= 1;
        if child.file_type().is_ok_and(|t| t.is_dir()) {
            if let Some(found) =
                find_repository(root, &rel.join(child.file_name()), depth - 1, budget)
            {
                return Some(found);
            }
        }
    }
    None
}

fn differences(seen: &Preview, now: &Preview) -> Vec<Changed> {
    let mut changed = Vec::new();
    if seen.path != now.path {
        changed.push(Changed::Path);
    }
    if seen.head != now.head {
        changed.push(Changed::Head);
    }
    if seen.branch != now.branch {
        changed.push(Changed::Branch);
    }
    if seen.at_risk != now.at_risk {
        changed.push(Changed::AtRisk);
    }
    // Same visible facts but the classification or the uncapped ignored list moved.
    if changed.is_empty() && seen != now {
        changed.push(Changed::Assessment);
    }
    changed
}

/// Both paths resolved when possible (macOS `/var` is a link), else compared as given.
fn same_path(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    //! Every repository and worktree lives in a temp directory; Git runs with an empty HOME
    //! and no global or system config. Refusals come first: each asserts the directory and
    //! its contents are still there afterwards.

    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use treepool_core::classify::activity::ManualClock;
    use treepool_core::clone::idle::Busy;

    const T0: i64 = 1_800_000_000;
    const DAY: i64 = 86_400;
    const QUIET: Option<i64> = Some(T0 - 40 * DAY);

    struct Fx {
        root: PathBuf,
        _dir: tempfile::TempDir,
    }

    impl Fx {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            fs::create_dir_all(root.join("home")).unwrap();
            Fx { root, _dir: dir }
        }

        fn home(&self) -> PathBuf {
            self.root.join("home")
        }

        fn git(&self, cwd: &Path, args: &[&str]) -> String {
            let out = Command::new("/usr/bin/git")
                .args(args)
                .current_dir(cwd)
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("HOME", self.home())
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_SYSTEM", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_TERMINAL_PROMPT", "0")
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
                .env("LC_ALL", "C")
                .output()
                .expect("run git");
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim_end().to_owned()
        }

        fn repo(&self, name: &str) -> PathBuf {
            let dir = self.root.join(name);
            fs::create_dir_all(&dir).unwrap();
            self.git(&dir, &["init", "-q", "-b", "main"]);
            fs::write(dir.join("README"), "hello\n").unwrap();
            self.git(&dir, &["add", "-A"]);
            self.git(&dir, &["commit", "-q", "-m", "first"]);
            dir
        }

        fn linked(&self, repo: &Path, name: &str, branch: &str) -> PathBuf {
            let at = self.root.join(name);
            self.git(
                repo,
                &["worktree", "add", "-q", "-b", branch, at.to_str().unwrap()],
            );
            at
        }

        fn commit_file(&self, wt: &Path, file: &str, text: &str) {
            fs::write(wt.join(file), text).unwrap();
            self.git(wt, &["add", "-A"]);
            self.git(wt, &["commit", "-q", "-m", file]);
        }

        /// A worktree whose branch has a commit main does not: unmerged work.
        fn unmerged(&self) -> (PathBuf, PathBuf) {
            let main = self.repo("main-repo");
            let wt = self.linked(&main, "wt-feat", "feat");
            self.commit_file(&wt, "feature.txt", "work\n");
            (main, wt)
        }

        /// A merged worktree (normal removal works) made dirty with an untracked file.
        fn dirty(&self) -> (PathBuf, PathBuf) {
            let (main, wt) = self.unmerged();
            self.git(&main, &["merge", "-q", "--no-ff", "-m", "merge", "feat"]);
            fs::write(wt.join("scratch.txt"), "not saved anywhere\n").unwrap();
            (main, wt)
        }

        fn remover<'a>(&self, clock: &'a ManualClock) -> ForceRemover<'a> {
            ForceRemover::scrubbed(self.home(), clock).with_idle_probe(|_, _, _| Idle::Yes)
        }
    }

    fn clock() -> ManualClock {
        ManualClock::at(T0)
    }

    fn req<'a>(repo: &'a Path, wt: &'a Path) -> Request<'a> {
        Request {
            repo_dir: repo,
            worktree: wt,
            last_activity: QUIET,
        }
    }

    fn registered(fx: &Fx, repo: &Path, wt: &Path) -> bool {
        fx.git(repo, &["worktree", "list", "--porcelain"])
            .lines()
            .any(|l| l.strip_prefix("worktree ").map(Path::new) == Some(wt))
    }

    fn typed(review: &ForceReview) -> ForceConfirmation {
        ForceConfirmation::new(review, &review.phrase).unwrap()
    }

    fn blocked(r: Result<ForceReview, Refused>) -> Vec<Reason> {
        match r {
            Err(Refused::Blocked(reasons)) => reasons,
            other => panic!("expected a hard block, got {other:?}"),
        }
    }

    // ---- confirmation ----------------------------------------------------------

    #[test]
    fn nothing_is_removed_without_the_exact_typed_path() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        let r = fx.remover(&clk);
        let review = r.review(&req(&main, &wt)).unwrap();
        assert_eq!(review.phrase, wt.to_str().unwrap());

        let name = wt.file_name().unwrap().to_str().unwrap();
        for wrong in ["", " ", "yes", "FORCE", name, &review.phrase.to_uppercase()] {
            assert_eq!(ForceConfirmation::new(&review, wrong), Err(NotConfirmed));
        }
        let with_space = format!(" {}", review.phrase);
        assert_eq!(
            ForceConfirmation::new(&review, &with_space),
            Err(NotConfirmed)
        );
        // Cancelling is not confirming: nothing was touched.
        assert!(wt.join("scratch.txt").exists() && registered(&fx, &main, &wt));
        // A trailing newline from a text field is the one tolerated difference.
        let nl = format!("{}\n", review.phrase);
        assert!(ForceConfirmation::new(&review, &nl).is_ok());
    }

    #[test]
    fn a_clean_ready_worktree_does_not_need_force() {
        let fx = Fx::new();
        let (main, wt) = fx.unmerged();
        fx.git(&main, &["merge", "-q", "--no-ff", "-m", "merge", "feat"]);
        let clk = clock();
        let r = fx.remover(&clk);
        assert_eq!(r.review(&req(&main, &wt)), Err(Refused::NotNeeded));
        assert!(wt.join("feature.txt").exists());
    }

    // ---- hard blocks -----------------------------------------------------------

    #[test]
    fn the_main_checkout_is_never_forced() {
        let fx = Fx::new();
        let (main, _wt) = fx.dirty();
        let clk = clock();
        let r = fx.remover(&clk);
        let reasons = blocked(r.review(&req(&main, &main)));
        assert!(reasons.contains(&Reason::MainCheckout));

        // A confirmation made for another worktree cannot reach it.
        let (m2, w2) = (main.clone(), _wt.clone());
        let review = r.review(&req(&m2, &w2)).unwrap();
        let out = r.force_remove(&req(&main, &main), &typed(&review));
        assert!(
            matches!(out, Outcome::Refused(Refused::Blocked(_))),
            "{out:?}"
        );
        assert!(main.join(".git").is_dir() && main.join("README").exists());
    }

    #[test]
    fn a_locked_worktree_is_never_forced() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let review = r.review(&rq).unwrap();
        let confirm = typed(&review);
        fx.git(&main, &["worktree", "lock", wt.to_str().unwrap()]);

        let out = r.force_remove(&rq, &confirm);
        match out {
            Outcome::Refused(Refused::Blocked(reasons)) => {
                assert!(reasons.contains(&Reason::Locked));
            }
            other => panic!("expected a block, got {other:?}"),
        }
        let reasons = blocked(r.review(&rq));
        assert!(reasons.contains(&Reason::Locked));
        assert!(wt.join("scratch.txt").exists() && registered(&fx, &main, &wt));
    }

    #[test]
    fn a_worktree_a_process_is_working_in_is_never_forced() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        // The real detector: a child process with its working directory in the worktree.
        let r = ForceRemover::scrubbed(fx.home(), &clk).with_settings(Settings {
            settle: Duration::ZERO,
            ..Settings::default()
        });
        let mut child = Command::new("/bin/sleep")
            .arg("30")
            .current_dir(&wt)
            .spawn()
            .unwrap();
        let result = r.review(&req(&main, &wt));
        child.kill().unwrap();
        child.wait().unwrap();
        let reasons = blocked(result);
        assert!(reasons
            .iter()
            .any(|x| matches!(x, Reason::InUse(Busy::Cwd { .. }))));
        assert!(wt.join("scratch.txt").exists() && registered(&fx, &main, &wt));
    }

    #[test]
    fn activity_that_resumes_after_confirmation_refuses_the_force() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        let busy = AtomicBool::new(false);
        let r = ForceRemover::scrubbed(fx.home(), &clk).with_idle_probe(|_, _, _| {
            if busy.load(Ordering::SeqCst) {
                Idle::No(Busy::RecentChange)
            } else {
                Idle::Yes
            }
        });
        let rq = req(&main, &wt);
        let confirm = typed(&r.review(&rq).unwrap());
        busy.store(true, Ordering::SeqCst);

        let out = r.force_remove(&rq, &confirm);
        match out {
            Outcome::Refused(Refused::Blocked(reasons)) => {
                assert!(reasons.contains(&Reason::InUse(Busy::RecentChange)));
            }
            other => panic!("expected a block, got {other:?}"),
        }
        assert!(wt.join("scratch.txt").exists() && registered(&fx, &main, &wt));
    }

    #[test]
    fn an_unreadable_state_is_not_forced_through() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        // No idle answer: nothing shows the directory is not in use.
        let r = ForceRemover::scrubbed(fx.home(), &clk).with_idle_probe(|_, _, _| {
            Idle::Unknown(treepool_core::clone::idle::UnknownReason::Permission)
        });
        let reasons = blocked(r.review(&req(&main, &wt)));
        assert!(reasons.iter().any(|x| matches!(x, Reason::IdleUnknown(_))));

        // A missing directory is a stale registration or an offline volume: never touched.
        let gone = fx.root.join("wt-gone");
        let gone_wt = fx.linked(&main, "wt-gone", "gone");
        fs::remove_dir_all(&gone).unwrap();
        let reasons = blocked(fx.remover(&clk).review(&req(&main, &gone_wt)));
        assert!(reasons.contains(&Reason::DirectoryMissing));
        assert!(registered(&fx, &main, &gone_wt));
    }

    #[test]
    fn a_path_git_does_not_list_is_refused() {
        let fx = Fx::new();
        let (main, _wt) = fx.dirty();
        let stranger = fx.root.join("stranger");
        fs::create_dir_all(&stranger).unwrap();
        let clk = clock();
        let r = fx.remover(&clk);
        assert_eq!(
            r.review(&req(&main, &stranger)),
            Err(Refused::NotRegistered)
        );
        assert!(stranger.exists());
    }

    // ---- withdrawal ------------------------------------------------------------

    #[test]
    fn a_worktree_that_changed_after_confirmation_is_withdrawn() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let confirm = typed(&r.review(&rq).unwrap());

        // The user (or a tool) saves something new after the screen was shown.
        fs::write(wt.join("late.txt"), "new work\n").unwrap();
        let out = r.force_remove(&rq, &confirm);
        assert_eq!(out, Outcome::Withdrawn(vec![Changed::AtRisk]));
        assert!(wt.join("late.txt").exists() && registered(&fx, &main, &wt));

        // A new commit moves HEAD.
        let confirm = typed(&r.review(&rq).unwrap());
        fx.commit_file(&wt, "more.txt", "more\n");
        match r.force_remove(&rq, &confirm) {
            Outcome::Withdrawn(changed) => assert!(changed.contains(&Changed::Head)),
            other => panic!("expected withdrawal, got {other:?}"),
        }
        assert!(wt.join("more.txt").exists() && registered(&fx, &main, &wt));
    }

    // ---- the forced removal ----------------------------------------------------

    #[test]
    fn dirty_work_is_listed_then_removed_and_the_branch_is_kept() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        fs::write(wt.join("feature.txt"), "edited, never staged\n").unwrap();
        fs::write(wt.join(".env"), "TOKEN=x\n").unwrap();
        fs::write(wt.join(".gitignore"), "target/\n.env\n").unwrap();
        fs::create_dir_all(wt.join("target")).unwrap();
        fs::write(wt.join("target/out"), "o").unwrap();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);

        // Plain removal refuses it first.
        let plain = Remover::scrubbed(fx.home(), &clk).with_idle_probe(|_, _, _| Idle::Yes);
        assert!(!plain.preview(&rq).unwrap().removable());

        let review = r.review(&rq).unwrap();
        assert!(review.branch_is_kept());
        let at = &review.preview().at_risk;
        assert!(at
            .tracked_changes
            .shown
            .contains(&PathBuf::from("feature.txt")));
        assert!(at.untracked.shown.contains(&PathBuf::from("scratch.txt")));
        assert!(at.ignored.total >= 2);
        for risk in [
            Risk::TrackedChanges { total: 1 },
            Risk::Untracked {
                total: at.untracked.total,
            },
            Risk::Ignored {
                total: at.ignored.total,
            },
            Risk::IgnoredLooksLikeSecrets,
        ] {
            assert!(
                review.risks.contains(&risk),
                "missing {risk:?}: {:?}",
                review.risks
            );
        }

        let out = r.force_remove(&rq, &typed(&review));
        let Outcome::Removed(done) = out else {
            panic!("expected removal, got {out:?}");
        };
        assert_eq!(done.removed.branch.as_deref(), Some("refs/heads/feat"));
        assert_eq!(done.removed.branch_intact, Some(true));
        assert_eq!(done.detached_commit, None);
        assert!(!wt.exists() && !registered(&fx, &main, &wt));
        assert!(!fx
            .git(&main, &["rev-parse", "--verify", "refs/heads/feat"])
            .is_empty());
    }

    #[test]
    fn unmerged_commits_stay_on_the_kept_branch() {
        let fx = Fx::new();
        let (main, wt) = fx.unmerged();
        let tip = fx.git(&wt, &["rev-parse", "HEAD"]);
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let review = r.review(&rq).unwrap();
        assert!(review.risks.contains(&Risk::BranchNotConfirmedMerged));

        assert!(matches!(
            r.force_remove(&rq, &typed(&review)),
            Outcome::Removed(_)
        ));
        assert!(!wt.exists());
        assert_eq!(fx.git(&main, &["rev-parse", "refs/heads/feat"]), tip);
    }

    #[test]
    fn a_detached_commit_is_named_before_and_after() {
        let fx = Fx::new();
        let main = fx.repo("main-repo");
        let wt = fx.root.join("wt-detached");
        fx.git(
            &main,
            &["worktree", "add", "-q", "--detach", wt.to_str().unwrap()],
        );
        fx.commit_file(&wt, "only-here.txt", "x\n");
        let tip = fx.git(&wt, &["rev-parse", "HEAD"]);
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);

        let review = r.review(&rq).unwrap();
        assert!(review
            .risks
            .iter()
            .any(|x| matches!(x, Risk::DetachedCommit(c) if c.to_string() == tip)));
        assert!(!review.branch_is_kept());

        let Outcome::Removed(done) = r.force_remove(&rq, &typed(&review)) else {
            panic!("expected removal");
        };
        assert_eq!(
            done.detached_commit.map(|c| c.to_string()),
            Some(tip.clone())
        );
        // The commit object is still there to name with `git branch`.
        fx.git(&main, &["cat-file", "-e", &tip]);
    }

    #[test]
    fn a_nested_repository_is_named_before_removal() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let nested = wt.join("vendor-copy");
        fs::create_dir_all(&nested).unwrap();
        fx.git(&nested, &["init", "-q", "-b", "main"]);
        fs::write(nested.join("f"), "x").unwrap();
        fx.git(&nested, &["add", "-A"]);
        fx.git(&nested, &["commit", "-q", "-m", "unpushed"]);
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);

        let review = r.review(&rq).unwrap();
        assert!(review
            .risks
            .contains(&Risk::NestedRepositories(vec![PathBuf::from(
                "vendor-copy"
            )])));
        assert!(matches!(
            r.force_remove(&rq, &typed(&review)),
            Outcome::Removed(_)
        ));
        assert!(!wt.exists());
    }

    #[test]
    fn a_repository_below_a_collapsed_untracked_directory_is_named() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let deep = wt.join("tools/vendor/copy");
        fs::create_dir_all(&deep).unwrap();
        fx.git(&deep, &["init", "-q", "-b", "main"]);
        fs::write(deep.join("f"), "x").unwrap();
        fx.git(&deep, &["add", "-A"]);
        fx.git(&deep, &["commit", "-q", "-m", "unpushed"]);
        let clk = clock();
        let r = fx.remover(&clk);
        let review = r.review(&req(&main, &wt)).unwrap();
        assert!(review
            .risks
            .contains(&Risk::NestedRepositories(vec![PathBuf::from(
                "tools/vendor/copy"
            )])));
    }

    #[test]
    fn an_unfinished_merge_is_named_and_abandoned_only_when_confirmed() {
        let fx = Fx::new();
        let (main, wt) = fx.unmerged();
        fx.commit_file(&main, "feature.txt", "other side\n");
        fx.git(&wt, &["checkout", "-q", "-b", "side", "main"]);
        let merge = Command::new("/usr/bin/git")
            .args(["merge", "feat"])
            .current_dir(&wt)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", fx.home())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .unwrap();
        assert!(!merge.status.success());
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let review = r.review(&rq).unwrap();
        assert!(review.risks.contains(&Risk::UnfinishedOperation));
        assert!(ForceConfirmation::new(&review, "").is_err());
        assert!(wt.exists());
        assert!(matches!(
            r.force_remove(&rq, &typed(&review)),
            Outcome::Removed(_)
        ));
        assert!(!wt.exists() && !registered(&fx, &main, &wt));
    }

    #[test]
    fn force_uses_one_force_flag_and_no_pruning() {
        let args = force_args(Path::new("/x/y"));
        let text: Vec<_> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(text, ["worktree", "remove", "--force", "--", "/x/y"]);
    }
}
