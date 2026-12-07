//! Normal removal engine (backlog item 5.1; scenario S12, review focus 4 and 5).
//!
//! Removes **one** linked worktree through plain `git worktree remove`, after a preview, a
//! confirmation and a fresh recheck. It never forces, never prunes and never touches the
//! branch.
//!
//! # Flow
//!
//! 1. [`Remover::preview`] reads Git and the disk, classifies the worktree with the cleanup
//!    groups (item 4.5, [`classify`]) and lists what removal would lose: local and ignored
//!    data, commits at risk ([`AtRisk`]). The preview is read-only.
//! 2. [`Confirmation::from_preview`] exists only for a preview whose classification is
//!    selectable (`Ready to remove` with no protection). A refused preview cannot be turned
//!    into a confirmation.
//! 3. [`Remover::remove`] **re-gathers every input**, classifies again, and only then acts.
//!    "Labels describe the last check": nothing from the preview is trusted.
//!
//! # Rules (S12)
//!
//! - **No deletion without classification.** The only path to `git worktree remove` is
//!   through a fresh [`classify`] answer that is [`Classification::selectable`]. Anything
//!   else is [`Outcome::Refused`], with the evidence ([`Reason`]) that decided it. That
//!   covers the main checkout, locked worktrees, busy or recently changed ones, unknown
//!   or missing state, unmerged or never-advanced branches, detached HEADs, local files,
//!   ignored files that look like secrets, conflicts and submodules.
//! - **Dirty or unmerged work is never deleted.** This engine has no force path. Git is a
//!   second oracle: `git worktree remove` is run without `--force`, so Git itself refuses a
//!   worktree that changed between the recheck and the call (an untracked file, a lock).
//!   That refusal is reported as [`Outcome::Failed`] and is never retried with force
//!   (force is item 5.3: separate, single-item, separately confirmed).
//! - **A changed worktree is withdrawn.** If the fresh check still says ready but differs
//!   from what the user saw (another HEAD, another branch, a different set of ignored
//!   entries, a different path), the removal is [`Outcome::Withdrawn`] and nothing happens.
//! - **Only registered worktrees.** The path must be listed by `git worktree list` for the
//!   named repository. A path Git does not list is [`Refused::NotRegistered`]; a Git that
//!   cannot answer is [`Refused::ListFailed`]. The primary checkout is always protected.
//! - **A missing directory is not removed or pruned.** It classifies as `Unknown`
//!   (a stale registration or an offline volume; telling them apart is the reconcile
//!   item's job) and is refused. Collection of such registrations is item 5.4.
//! - **The branch is left intact.** After removal the branch ref is checked and
//!   [`Removed::branch_intact`] says whether it still resolves.
//! - **Registry untouched.** This module never writes the registry. The next reconcile pass
//!   observes the removal through Git.
//!
//! # Evidence
//!
//! Every input comes from Git or the disk now: `git worktree list` (main entry, lock),
//! `git status` with untracked and ignored files, `rev-parse HEAD`, the merge assessment
//! of item 4.3, the idle detector of item 1.9, the inactivity assessment of item 4.4 (the
//! caller supplies the recorded last activity), and the existence of the per-worktree
//! merge, rebase, cherry-pick, revert and bisect state files.
//!
//! # Known limits
//!
//! - Time of check to time of use: a process can start using the worktree between the
//!   recheck and `git worktree remove`. Git's own refusal covers files it can see
//!   (tracked changes, untracked files, locks); an open file or a working directory is not
//!   something Git checks.
//! - Ignored files are deleted. They are listed in the preview and the confirmation is tied
//!   to that list, but only names that look like secrets ([`ignored_needs_review`]) hold a
//!   removal back. Whether other ignored data (a local database, say) should block is a
//!   policy question for the owner.
//! - The default idle detector is strict ([`IdlePolicy::Strict`]): on a stock Mac any
//!   process libproc will not describe makes the answer unknown, and unknown is never
//!   ready. [`Settings::idle_policy`] selects the relaxed policy; this module does not.
//! - A branch checked out in the worktree counts as no commit at risk (the branch is kept).
//!   A detached HEAD always counts as at risk, because this module cannot prove which refs
//!   reach it.

#![allow(dead_code)] // Not served over RPC yet; bulk (5.2) and the screens (5.5) call it.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use treepool_core::classify::activity::{
    self, Clock, InactivityPolicy, Observation, DEFAULT_SETTLE,
};
use treepool_core::classify::groups::{
    classify, Check, Classification, Evidence, LocalData, Presence, Protections,
};
use treepool_core::classify::merge::{self, MergeRequest, TargetSpec};
use treepool_core::clone::idle::{self, Idle, IdlePolicy};
use treepool_core::git::{
    Git, Status, StatusEntry, StatusOptions, UntrackedMode, Worktree, WorktreeHead, REPO_ENV_VARS,
};
use treepool_core::types::CommitId;

/// How many paths of each kind a preview names. The total is always exact.
const SHOWN: usize = 50;

/// Most characters of Git's stderr kept in a failure.
const DETAIL_MAX: usize = 300;

/// Per-worktree files whose presence means an operation is unfinished.
const STATE_PATHS: [&str; 6] = [
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "rebase-merge",
    "rebase-apply",
    "BISECT_LOG",
];

/// The checks that decide what is ready, as settings.
#[derive(Debug, Clone)]
pub struct Settings {
    /// App default and repository override for the inactivity period.
    pub policy: InactivityPolicy,
    /// The merge target for the repository.
    pub target: TargetSpec,
    /// A change inside this period counts as use.
    pub settle: Duration,
    /// What an unreadable process means to the idle detector. Strict by default.
    pub idle_policy: IdlePolicy,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            policy: InactivityPolicy::default(),
            target: TargetSpec::Auto,
            settle: DEFAULT_SETTLE,
            idle_policy: IdlePolicy::Strict,
        }
    }
}

/// Which worktree to look at.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    /// The repository's primary checkout. Git runs here, never inside the worktree being
    /// removed.
    pub repo_dir: &'a Path,
    /// The linked worktree to remove.
    pub worktree: &'a Path,
    /// Last observed activity as the registry holds it (seconds since the epoch).
    pub last_activity: Option<i64>,
}

/// A count and the first paths. The count is exact, the list is capped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub total: usize,
    pub shown: Vec<PathBuf>,
}

impl Listing {
    fn from_paths(paths: &[PathBuf]) -> Self {
        Self {
            total: paths.len(),
            shown: paths.iter().take(SHOWN).cloned().collect(),
        }
    }
}

/// What removal would lose, for the preview. Everything here is what the checks found, so
/// a field that is empty because a check could not run is shown by the classification
/// (`Reason::LocalDataUnknown`), not by an empty list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AtRisk {
    /// Staged or unstaged changes to tracked files.
    pub tracked_changes: Listing,
    pub untracked: Listing,
    /// Ignored entries as Git reports them (an ignored directory is one entry). Removal
    /// deletes these.
    pub ignored: Listing,
    pub submodules: Listing,
    /// An unfinished merge, rebase, cherry-pick or conflicted index.
    pub conflicts: bool,
    /// The commit only a detached HEAD holds, if the worktree is detached.
    pub detached_head: Option<CommitId>,
}

/// What the user was shown: a later removal must find the same thing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    path: PathBuf,
    head: Option<CommitId>,
    branch: Option<String>,
    ignored: Vec<PathBuf>,
}

/// A read-only look at one worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub path: PathBuf,
    /// The branch checked out, as a full ref. `None` when detached.
    pub branch: Option<String>,
    pub head: Option<CommitId>,
    pub classification: Classification,
    pub at_risk: AtRisk,
    fingerprint: Fingerprint,
}

impl Preview {
    /// Whether ordinary removal may be offered. Rechecked at removal.
    pub fn removable(&self) -> bool {
        self.classification.selectable()
    }
}

/// The user's explicit confirmation of one previewed removal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirmation {
    fingerprint: Fingerprint,
}

impl Confirmation {
    /// Confirms what `preview` showed. `None` when the preview is not removable: a refused
    /// worktree has nothing to confirm.
    pub fn from_preview(preview: &Preview) -> Option<Self> {
        preview.removable().then(|| Self {
            fingerprint: preview.fingerprint.clone(),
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
    /// The fresh classification is not selectable. Carries the evidence.
    NotReady(Classification),
}

/// What changed between the preview and the recheck.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Changed {
    Path,
    Head,
    Branch,
    IgnoredEntries,
}

/// A worktree that was removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    pub path: PathBuf,
    /// The branch the worktree had checked out, as a full ref.
    pub branch: Option<String>,
    /// The branch still resolves after the removal. `None` when there was no branch.
    pub branch_intact: Option<bool>,
}

/// The result of one removal request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Removed(Removed),
    /// The recheck did not allow it. Nothing was changed.
    Refused(Refused),
    /// The worktree differs from what was confirmed. Nothing was changed.
    Withdrawn(Vec<Changed>),
    /// The recheck passed but Git did not remove it (or its answer could not be checked).
    /// Never retried with force.
    Failed {
        detail: String,
        /// Git still lists the worktree.
        still_registered: Option<bool>,
    },
}

/// The registration of a worktree in the repository's own listing.
enum Registration {
    Listed(Worktree),
    NotListed,
    ListFailed(String),
}

/// One consistent reading of a worktree.
struct Gathered {
    registration: Registration,
    evidence: Evidence,
    at_risk: AtRisk,
    ignored_all: Vec<PathBuf>,
}

type IdleProbe<'a> = Box<dyn Fn(&Path, Duration, IdlePolicy) -> Idle + 'a>;

/// The removal engine.
pub struct Remover<'a> {
    git: Git,
    /// `Some` when Git runs with a scrubbed environment and this `HOME`.
    git_home: Option<PathBuf>,
    settings: Settings,
    clock: &'a dyn Clock,
    idle: IdleProbe<'a>,
}

impl<'a> Remover<'a> {
    /// Git with the caller's environment minus repository-selecting variables.
    pub fn inherit(clock: &'a dyn Clock) -> Self {
        Self::build(Git::new(), None, clock)
    }

    /// Git with a scrubbed environment: no global or system config, `HOME=home`.
    pub fn scrubbed(home: impl Into<PathBuf>, clock: &'a dyn Clock) -> Self {
        let home = home.into();
        Self::build(Git::new().scrubbed(home.clone()), Some(home), clock)
    }

    fn build(git: Git, git_home: Option<PathBuf>, clock: &'a dyn Clock) -> Self {
        Self {
            git,
            git_home,
            settings: Settings::default(),
            clock,
            idle: Box::new(idle::is_idle_with_policy),
        }
    }

    #[must_use]
    pub fn with_settings(mut self, settings: Settings) -> Self {
        self.settings = settings;
        self
    }

    /// Replaces the idle detector. For tests that need a deterministic answer.
    #[must_use]
    pub fn with_idle_probe(
        mut self,
        probe: impl Fn(&Path, Duration, IdlePolicy) -> Idle + 'a,
    ) -> Self {
        self.idle = Box::new(probe);
        self
    }

    /// A read-only look at the worktree: classification, what removal would lose, and the
    /// fingerprint a confirmation is tied to. `Err` when Git does not list the path.
    pub fn preview(&self, req: &Request<'_>) -> Result<Preview, Refused> {
        let g = self.gather(req);
        let worktree = listed(&g.registration)?;
        Ok(Self::preview_of(worktree, &g))
    }

    fn preview_of(worktree: &Worktree, g: &Gathered) -> Preview {
        let classification = classify(&g.evidence);
        Preview {
            path: worktree.path.clone(),
            branch: branch_ref(worktree),
            head: g.evidence.live_head.clone(),
            classification,
            at_risk: g.at_risk.clone(),
            fingerprint: fingerprint(worktree, g),
        }
    }

    /// Removes the worktree if, and only if, a fresh check still allows it and it is what
    /// `confirm` was made from. See the module docs for the rules.
    pub fn remove(&self, req: &Request<'_>, confirm: &Confirmation) -> Outcome {
        // Everything is read again: nothing from the preview is trusted.
        let g = self.gather(req);
        let worktree = match listed(&g.registration) {
            Ok(w) => w,
            Err(refused) => return Outcome::Refused(refused),
        };
        let classification = classify(&g.evidence);
        if !classification.selectable() {
            return Outcome::Refused(Refused::NotReady(classification));
        }
        let changed = differences(&confirm.fingerprint, &fingerprint(worktree, &g));
        if !changed.is_empty() {
            return Outcome::Withdrawn(changed);
        }

        let branch = branch_ref(worktree);
        if let Err(detail) = self.git_remove(req.repo_dir, &worktree.path) {
            return Outcome::Failed {
                detail,
                still_registered: self.is_registered(req.repo_dir, &worktree.path),
            };
        }
        // Plain Git is the oracle: believe the listing, not the exit code.
        match self.is_registered(req.repo_dir, &worktree.path) {
            Some(false) => {}
            Some(true) => {
                return Outcome::Failed {
                    detail: "Git reported success but still lists the worktree".into(),
                    still_registered: Some(true),
                };
            }
            None => {
                return Outcome::Failed {
                    detail: "Git reported success but the worktree list could not be read".into(),
                    still_registered: None,
                };
            }
        }
        let branch_intact = branch
            .as_deref()
            .map(|b| matches!(self.git.rev_parse(req.repo_dir, b), Ok(Some(_))));
        Outcome::Removed(Removed {
            path: worktree.path.clone(),
            branch,
            branch_intact,
        })
    }

    // ---- gathering -------------------------------------------------------------

    fn gather(&self, req: &Request<'_>) -> Gathered {
        let mut g = Gathered {
            registration: Registration::NotListed,
            evidence: Evidence::default(),
            at_risk: AtRisk::default(),
            ignored_all: Vec::new(),
        };
        let list = match self.git.worktree_list(req.repo_dir) {
            Ok(list) => list,
            Err(e) => {
                g.registration = Registration::ListFailed(e.to_string());
                return g;
            }
        };
        let Some(index) = list.iter().position(|w| same_path(&w.path, req.worktree)) else {
            return g;
        };
        let worktree = list[index].clone();
        let wt = worktree.path.as_path();

        g.evidence.protections = Protections {
            main_checkout: bool_check(index == 0 || worktree.head == WorktreeHead::Bare),
            locked: bool_check(worktree.locked.is_some()),
        };
        g.evidence.presence = presence(wt);

        if g.evidence.presence == Presence::Present {
            g.evidence.live_head = self.git.rev_parse(wt, "HEAD").unwrap_or_default();
            self.gather_activity(&mut g, req, wt);
            self.gather_merge(&mut g, &worktree);
            self.gather_local(&mut g, &worktree);
        }
        g.registration = Registration::Listed(worktree);
        g
    }

    fn gather_activity(&self, g: &mut Gathered, req: &Request<'_>, wt: &Path) {
        let idle = (self.idle)(wt, self.settings.settle, self.settings.idle_policy);
        g.evidence.idle = Some(idle);
        let obs = Observation {
            last_activity: req.last_activity,
            idle: Some(idle),
        };
        g.evidence.activity = Some(activity::assess(&obs, &self.settings.policy, self.clock));
    }

    fn gather_merge(&self, g: &mut Gathered, worktree: &Worktree) {
        // The branch's full ref gives the reflog the "was it ever advanced" check needs.
        let head = branch_ref(worktree).unwrap_or_else(|| "HEAD".to_owned());
        let req =
            MergeRequest::new(&worktree.path, &head).with_target(self.settings.target.clone());
        g.evidence.merge = Some(merge::assess(&self.git, &req));
    }

    fn gather_local(&self, g: &mut Gathered, worktree: &Worktree) {
        let wt = worktree.path.as_path();
        let mut local = LocalData {
            // A checked-out branch stays, so its commits are not at risk. A detached HEAD
            // might be the only thing reaching its commits, and nothing here proves not.
            commits_at_risk: bool_check(!matches!(worktree.head, WorktreeHead::Branch(_))),
            ..LocalData::default()
        };
        if matches!(worktree.head, WorktreeHead::Detached) {
            g.at_risk.detached_head = worktree.head_commit.clone();
        }

        let status = self.git.status(
            wt,
            StatusOptions {
                // Collapsed: an untracked or ignored directory is one entry, so a
                // `node_modules` is not a hundred thousand lines.
                untracked: UntrackedMode::Normal,
                ignored: true,
            },
        );
        let status_ok = match status {
            Ok(status) => {
                sort_status(&status, &mut local, &mut g.at_risk, &mut g.ignored_all);
                g.at_risk.ignored = Listing::from_paths(&g.ignored_all);
                true
            }
            Err(_) => false, // every status-derived field stays Unknown
        };

        // `.gitmodules` or a registered submodule: Git refuses to remove those unforced, and
        // so does this engine.
        match fs::symlink_metadata(wt.join(".gitmodules")) {
            Ok(_) => {
                local.submodules = Check::Found;
                if g.at_risk.submodules.total == 0 {
                    g.at_risk.submodules = Listing::from_paths(&[PathBuf::from(".gitmodules")]);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => {
                if local.submodules != Check::Found {
                    local.submodules = Check::Unknown;
                }
            }
        }

        // Unfinished operations. Unmerged index entries were found above.
        if local.conflicts != Check::Found {
            local.conflicts = if status_ok {
                self.operation_in_progress(wt)
            } else {
                Check::Unknown
            };
        }
        g.at_risk.conflicts = local.conflicts == Check::Found;
        g.evidence.local = local;
    }

    /// Whether a merge, rebase, cherry-pick, revert or bisect is unfinished.
    fn operation_in_progress(&self, wt: &Path) -> Check {
        let mut answer = Check::Clear;
        for name in STATE_PATHS {
            match self.git.git_path(wt, name) {
                Ok(p) => match fs::symlink_metadata(p) {
                    Ok(_) => return Check::Found,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(_) => answer = Check::Unknown,
                },
                Err(_) => answer = Check::Unknown,
            }
        }
        answer
    }

    // ---- acting ----------------------------------------------------------------

    /// `git worktree remove -- <path>` in the primary checkout. Never forced.
    fn git_remove(&self, repo_dir: &Path, path: &Path) -> Result<(), String> {
        let out = self
            .git_command(repo_dir)
            .args(remove_args(path))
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

/// The arguments of the one destructive Git call. There is no force flag, here or anywhere
/// in this module.
fn remove_args(path: &Path) -> Vec<OsString> {
    vec![
        "worktree".into(),
        "remove".into(),
        "--".into(),
        path.as_os_str().to_owned(),
    ]
}

fn listed(reg: &Registration) -> Result<&Worktree, Refused> {
    match reg {
        Registration::Listed(w) => Ok(w),
        Registration::NotListed => Err(Refused::NotRegistered),
        Registration::ListFailed(e) => Err(Refused::ListFailed(e.clone())),
    }
}

fn branch_ref(w: &Worktree) -> Option<String> {
    match &w.head {
        WorktreeHead::Branch(r) => Some(r.clone()),
        WorktreeHead::Detached | WorktreeHead::Bare => None,
    }
}

fn fingerprint(w: &Worktree, g: &Gathered) -> Fingerprint {
    let mut ignored = g.ignored_all.clone();
    ignored.sort();
    Fingerprint {
        path: w.path.clone(),
        head: g.evidence.live_head.clone(),
        branch: branch_ref(w),
        ignored,
    }
}

fn differences(seen: &Fingerprint, now: &Fingerprint) -> Vec<Changed> {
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
    if seen.ignored != now.ignored {
        changed.push(Changed::IgnoredEntries);
    }
    changed
}

fn bool_check(found: bool) -> Check {
    if found {
        Check::Found
    } else {
        Check::Clear
    }
}

/// Both paths resolved when possible (macOS `/var` is a link), else compared as given.
fn same_path(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// Whether the directory is there to be inspected. A missing path is `Missing`; a path
/// that cannot be read, or has no `.git` entry where a worktree was (an empty mount
/// point), is `Unknown`. Neither is ever a reason to act.
fn presence(wt: &Path) -> Presence {
    match fs::symlink_metadata(wt) {
        Ok(m) if m.is_dir() => match fs::symlink_metadata(wt.join(".git")) {
            Ok(_) => Presence::Present,
            Err(_) => Presence::Unknown,
        },
        Ok(_) => Presence::Unknown,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Presence::Missing,
        Err(_) => Presence::Unknown,
    }
}

/// Ignored names that look like credentials. They hold a removal back.
fn ignored_needs_review(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(OsStr::to_str) else {
        return false;
    };
    let name = name.to_ascii_lowercase();
    name == ".env"
        || name.starts_with(".env.")
        || name.ends_with(".pem")
        || name.ends_with(".key")
        || name.starts_with("id_rsa")
        || name.starts_with("id_ed25519")
}

/// Sorts status entries into the local-data checks and the preview lists.
fn sort_status(
    status: &Status,
    local: &mut LocalData,
    at_risk: &mut AtRisk,
    ignored_all: &mut Vec<PathBuf>,
) {
    let (mut tracked, mut untracked, mut submodules) = (Vec::new(), Vec::new(), Vec::new());
    let (mut unmerged, mut review_ignored) = (false, false);
    for entry in &status.entries {
        match entry {
            StatusEntry::Changed {
                submodule: Some(_),
                path,
                ..
            } => submodules.push(path.clone()),
            StatusEntry::Changed { path, .. } | StatusEntry::Renamed { path, .. } => {
                tracked.push(path.clone());
            }
            StatusEntry::Unmerged { path, .. } => {
                unmerged = true;
                tracked.push(path.clone());
            }
            StatusEntry::Untracked { path } => untracked.push(path.clone()),
            StatusEntry::Ignored { path } => {
                review_ignored |= ignored_needs_review(path);
                ignored_all.push(path.clone());
            }
        }
    }
    local.tracked_changes = bool_check(!tracked.is_empty());
    local.untracked = bool_check(!untracked.is_empty());
    local.ignored = bool_check(review_ignored);
    local.submodules = bool_check(!submodules.is_empty());
    local.conflicts = bool_check(unmerged);
    at_risk.tracked_changes = Listing::from_paths(&tracked);
    at_risk.untracked = Listing::from_paths(&untracked);
    at_risk.submodules = Listing::from_paths(&submodules);
}

#[cfg(test)]
mod tests {
    //! Every repository, worktree and Git config lives in a temp directory; Git runs with
    //! an empty HOME and no global or system config. Refusal paths come first: each one
    //! asserts the directory and its contents are still there afterwards.

    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use treepool_core::classify::activity::ManualClock;
    use treepool_core::classify::groups::{Group, LocalItem, Protection, Reason};
    use treepool_core::clone::idle::Busy;

    const T0: i64 = 1_800_000_000;
    const DAY: i64 = 86_400;
    /// Long enough ago to pass the 30-day default.
    const QUIET: Option<i64> = Some(T0 - 40 * DAY);

    struct Fx {
        root: PathBuf,
        _dir: tempfile::TempDir,
    }

    impl Fx {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            // Git prints real paths; /var is a symlink to /private/var on macOS.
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

        /// A repository `<root>/<name>` with one commit on `main`.
        fn repo(&self, name: &str) -> PathBuf {
            let dir = self.root.join(name);
            fs::create_dir_all(&dir).unwrap();
            self.git(&dir, &["init", "-q", "-b", "main"]);
            fs::write(dir.join("README"), "hello\n").unwrap();
            self.git(&dir, &["add", "-A"]);
            self.git(&dir, &["commit", "-q", "-m", "first"]);
            dir
        }

        /// A linked worktree on a new branch, created by plain Git.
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

        /// A worktree whose branch gained a commit and was merged into `main`: the one
        /// shape that can be ready to remove.
        fn merged(&self) -> (PathBuf, PathBuf) {
            let main = self.repo("main-repo");
            let wt = self.linked(&main, "wt-feat", "feat");
            self.commit_file(&wt, "feature.txt", "work\n");
            self.git(&main, &["merge", "-q", "--no-ff", "-m", "merge", "feat"]);
            (main, wt)
        }

        fn remover<'a>(&self, clock: &'a ManualClock) -> Remover<'a> {
            Remover::scrubbed(self.home(), clock).with_idle_probe(|_, _, _| Idle::Yes)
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

    /// The listing Git itself gives, to prove nothing was removed or pruned.
    fn registered(fx: &Fx, repo: &Path, wt: &Path) -> bool {
        fx.git(repo, &["worktree", "list", "--porcelain"])
            .lines()
            .any(|l| l.strip_prefix("worktree ").map(Path::new) == Some(wt))
    }

    fn not_ready(outcome: &Outcome) -> &Classification {
        match outcome {
            Outcome::Refused(Refused::NotReady(c)) => c,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    /// Previews, confirms if the preview allows it, and removes.
    fn confirm_and_remove(r: &Remover<'_>, rq: &Request<'_>) -> Outcome {
        let preview = r.preview(rq).unwrap();
        let confirm = Confirmation::from_preview(&preview).expect("preview must be removable");
        r.remove(rq, &confirm)
    }

    /// For a refusal test: a confirmation made while the worktree was ready, then the
    /// worktree changes, then removal is tried with the old confirmation.
    fn ready_confirmation(r: &Remover<'_>, rq: &Request<'_>) -> Confirmation {
        let p = r.preview(rq).unwrap();
        assert_eq!(p.classification.group, Group::ReadyToRemove, "{p:?}");
        Confirmation::from_preview(&p).unwrap()
    }

    // ---- refusals --------------------------------------------------------------

    #[test]
    fn the_main_checkout_is_never_removed() {
        let fx = Fx::new();
        let (main, _wt) = fx.merged();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &main);
        let preview = r.preview(&rq).unwrap();
        assert_eq!(
            preview.classification.protection,
            Some(Protection::MainCheckout)
        );
        assert!(!preview.removable());
        assert!(Confirmation::from_preview(&preview).is_none());

        // Even a confirmation forged from another worktree's preview cannot reach it.
        let fx2 = Fx::new();
        let (m2, w2) = fx2.merged();
        let forged = ready_confirmation(&fx2.remover(&clock()), &req(&m2, &w2));
        let out = r.remove(&rq, &forged);
        let c = not_ready(&out);
        assert!(c.reasons.contains(&Reason::MainCheckout));
        assert!(main.join(".git").is_dir() && main.join("README").exists());
    }

    #[test]
    fn a_locked_worktree_is_refused() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let confirm = ready_confirmation(&r, &rq);
        fx.git(&main, &["worktree", "lock", wt.to_str().unwrap()]);
        let out = r.remove(&rq, &confirm);
        let c = not_ready(&out);
        assert_eq!(c.protection, Some(Protection::Locked));
        assert!(c.reasons.contains(&Reason::Locked));
        assert!(wt.join("feature.txt").exists() && registered(&fx, &main, &wt));
    }

    #[test]
    fn a_worktree_a_process_is_working_in_is_refused() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        // The real detector: a child process with its working directory in the worktree.
        let r = Remover::scrubbed(fx.home(), &clk).with_settings(Settings {
            settle: Duration::ZERO, // so only the process can make it busy
            ..Settings::default()
        });
        let mut child = Command::new("/bin/sleep")
            .arg("30")
            .current_dir(&wt)
            .spawn()
            .unwrap();
        let rq = req(&main, &wt);
        let preview = r.preview(&rq).unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(preview.classification.group, Group::Current);
        assert!(preview
            .classification
            .reasons
            .iter()
            .any(|x| matches!(x, Reason::InUse(Busy::Cwd { .. }))));
        assert!(!preview.removable());
        assert!(wt.join("feature.txt").exists());
    }

    #[test]
    fn a_worktree_that_changed_recently_is_refused() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        // The real detector with the default five-minute settle: the files were just written.
        let r = Remover::scrubbed(fx.home(), &clk);
        let out = r.remove(
            &req(&main, &wt),
            &Confirmation {
                fingerprint: r.preview(&req(&main, &wt)).unwrap().fingerprint,
            },
        );
        let c = not_ready(&out);
        assert_eq!(c.group, Group::Current);
        assert!(c.reasons.contains(&Reason::InUse(Busy::RecentChange)));
        assert!(wt.join("feature.txt").exists() && registered(&fx, &main, &wt));
    }

    #[test]
    fn activity_that_resumes_after_the_preview_withdraws_the_removal() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        let busy = AtomicBool::new(false);
        let r = Remover::scrubbed(fx.home(), &clk).with_idle_probe(|_, _, _| {
            if busy.load(Ordering::SeqCst) {
                Idle::No(Busy::RecentChange)
            } else {
                Idle::Yes
            }
        });
        let rq = req(&main, &wt);
        let confirm = ready_confirmation(&r, &rq);
        busy.store(true, Ordering::SeqCst);
        let out = r.remove(&rq, &confirm);
        assert_eq!(not_ready(&out).group, Group::Current);
        assert!(wt.join("feature.txt").exists() && registered(&fx, &main, &wt));

        // Quiet again: removal is allowed, nothing sticky.
        busy.store(false, Ordering::SeqCst);
        assert!(matches!(r.remove(&rq, &confirm), Outcome::Removed(_)));
    }

    #[test]
    fn newer_recorded_activity_clears_readiness() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        let r = fx.remover(&clk);
        let confirm = ready_confirmation(&r, &req(&main, &wt));
        let resumed = Request {
            last_activity: Some(T0 - DAY),
            ..req(&main, &wt)
        };
        let out = r.remove(&resumed, &confirm);
        assert_eq!(not_ready(&out).group, Group::Current);
        assert!(wt.join("feature.txt").exists());
    }

    #[test]
    fn age_alone_is_not_enough() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        // The detector was never able to answer; the recorded time is old.
        let r = Remover::scrubbed(fx.home(), &clk)
            .with_idle_probe(|_, _, _| Idle::Unknown(idle::UnknownReason::Permission));
        let preview = r.preview(&req(&main, &wt)).unwrap();
        assert_eq!(preview.classification.group, Group::Unknown);
        assert!(!preview.removable());
        assert!(wt.join("feature.txt").exists());
    }

    #[test]
    fn dirty_tracked_files_are_refused_and_kept() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let confirm = ready_confirmation(&r, &rq);
        fs::write(wt.join("feature.txt"), "edited, not committed\n").unwrap();
        let out = r.remove(&rq, &confirm);
        let c = not_ready(&out);
        assert_eq!(c.group, Group::NeedsReview);
        assert!(c
            .reasons
            .contains(&Reason::LocalData(LocalItem::TrackedChanges)));
        assert_eq!(
            fs::read_to_string(wt.join("feature.txt")).unwrap(),
            "edited, not committed\n"
        );
        let p = r.preview(&rq).unwrap();
        assert_eq!(p.at_risk.tracked_changes.total, 1);
    }

    #[test]
    fn untracked_files_are_refused_and_kept() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let confirm = ready_confirmation(&r, &rq);
        fs::write(wt.join("scratch.txt"), "mine\n").unwrap();
        let out = r.remove(&rq, &confirm);
        assert!(not_ready(&out)
            .reasons
            .contains(&Reason::LocalData(LocalItem::Untracked)));
        assert!(wt.join("scratch.txt").exists());
    }

    #[test]
    fn a_secret_looking_ignored_file_holds_removal_back() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        fx.commit_file(&wt, ".gitignore", ".env\n");
        fx.git(&main, &["merge", "-q", "--no-ff", "-m", "merge2", "feat"]);
        fs::write(wt.join(".env"), "TOKEN=1\n").unwrap();
        let clk = clock();
        let r = fx.remover(&clk);
        let preview = r.preview(&req(&main, &wt)).unwrap();
        assert!(preview
            .classification
            .reasons
            .contains(&Reason::LocalData(LocalItem::Ignored)));
        assert!(!preview.removable());
        assert_eq!(preview.at_risk.ignored.total, 1);
        assert!(wt.join(".env").exists());
    }

    #[test]
    fn an_unmerged_branch_is_refused() {
        let fx = Fx::new();
        let main = fx.repo("main-repo");
        let wt = fx.linked(&main, "wt-feat", "feat");
        fx.commit_file(&wt, "feature.txt", "unmerged\n");
        let clk = clock();
        let r = fx.remover(&clk);
        let preview = r.preview(&req(&main, &wt)).unwrap();
        assert_eq!(preview.classification.group, Group::NeedsReview);
        assert!(preview
            .classification
            .reasons
            .contains(&Reason::MergeNotConfirmed));
        assert!(Confirmation::from_preview(&preview).is_none());
        assert!(wt.join("feature.txt").exists());
    }

    #[test]
    fn a_branch_that_never_moved_is_not_finished_work() {
        let fx = Fx::new();
        let main = fx.repo("main-repo");
        let wt = fx.linked(&main, "wt-new", "fresh");
        let clk = clock();
        let preview = fx.remover(&clk).preview(&req(&main, &wt)).unwrap();
        assert_eq!(preview.classification.group, Group::NeedsReview);
        assert!(preview
            .classification
            .reasons
            .contains(&Reason::NeverAdvanced));
        assert!(wt.join("README").exists());
    }

    #[test]
    fn a_detached_head_is_refused_with_its_commit_named() {
        let fx = Fx::new();
        let main = fx.repo("main-repo");
        let wt = fx.root.join("wt-detached");
        fx.git(
            &main,
            &["worktree", "add", "-q", "--detach", wt.to_str().unwrap()],
        );
        fx.commit_file(&wt, "loose.txt", "only here\n");
        let clk = clock();
        let preview = fx.remover(&clk).preview(&req(&main, &wt)).unwrap();
        assert!(!preview.removable());
        assert!(preview
            .classification
            .reasons
            .contains(&Reason::LocalData(LocalItem::CommitsAtRisk)));
        assert_eq!(preview.at_risk.detached_head, preview.head);
        assert!(wt.join("loose.txt").exists());
    }

    #[test]
    fn an_unfinished_operation_is_refused() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let confirm = ready_confirmation(&r, &rq);
        let head = fx.git(&wt, &["rev-parse", "HEAD"]);
        let merge_head = fx.git(
            &wt,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "MERGE_HEAD",
            ],
        );
        fs::write(&merge_head, format!("{head}\n")).unwrap();
        let out = r.remove(&rq, &confirm);
        assert!(not_ready(&out)
            .reasons
            .contains(&Reason::LocalData(LocalItem::Conflicts)));
        assert!(wt.join("feature.txt").exists());
    }

    #[test]
    fn submodules_are_refused() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        fx.commit_file(
            &wt,
            ".gitmodules",
            "[submodule \"x\"]\n\tpath = x\n\turl = ./x\n",
        );
        fx.git(&main, &["merge", "-q", "--no-ff", "-m", "merge2", "feat"]);
        let clk = clock();
        let preview = fx.remover(&clk).preview(&req(&main, &wt)).unwrap();
        assert!(preview
            .classification
            .reasons
            .contains(&Reason::LocalData(LocalItem::Submodules)));
        assert!(!preview.removable());
        assert_eq!(preview.at_risk.submodules.total, 1);
    }

    #[test]
    fn a_path_git_does_not_list_is_not_registered() {
        let fx = Fx::new();
        let (main, _wt) = fx.merged();
        let stray = fx.root.join("not-a-worktree");
        fs::create_dir_all(&stray).unwrap();
        fs::write(stray.join("precious"), "data").unwrap();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &stray);
        assert_eq!(r.preview(&rq), Err(Refused::NotRegistered));

        // A worktree of another repository is not this repository's.
        let other = fx.repo("other-repo");
        let other_wt = fx.linked(&other, "other-wt", "o");
        assert_eq!(
            r.preview(&req(&main, &other_wt)),
            Err(Refused::NotRegistered)
        );
        let (_, w) = (&main, &other_wt);
        let confirm = Confirmation {
            fingerprint: Fingerprint {
                path: stray.clone(),
                head: None,
                branch: None,
                ignored: vec![],
            },
        };
        assert_eq!(
            r.remove(&rq, &confirm),
            Outcome::Refused(Refused::NotRegistered)
        );
        assert!(stray.join("precious").exists() && w.join("README").exists());
    }

    #[test]
    fn a_repository_git_cannot_read_is_refused() {
        let fx = Fx::new();
        let not_a_repo = fx.root.join("plain");
        fs::create_dir_all(&not_a_repo).unwrap();
        let clk = clock();
        let r = fx.remover(&clk);
        let out = r.preview(&req(&not_a_repo, &not_a_repo));
        assert!(matches!(out, Err(Refused::ListFailed(_))), "{out:?}");
    }

    #[test]
    fn a_missing_directory_is_refused_and_not_pruned() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let confirm = ready_confirmation(&r, &rq);
        fs::remove_dir_all(&wt).unwrap(); // removed outside our service
        let out = r.remove(&rq, &confirm);
        let c = not_ready(&out);
        assert_eq!(c.group, Group::Unknown);
        assert!(c.reasons.contains(&Reason::DirectoryMissing));
        // Git still lists it: nothing pruned it.
        assert!(registered(&fx, &main, &wt));
    }

    // ---- withdrawn: ready, but not what was confirmed --------------------------

    #[test]
    fn a_different_set_of_ignored_entries_withdraws_the_removal() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        fx.commit_file(&wt, ".gitignore", "target/\ndist/\n");
        fx.git(&main, &["merge", "-q", "--no-ff", "-m", "merge2", "feat"]);
        fs::create_dir_all(wt.join("target")).unwrap();
        fs::write(wt.join("target/out"), "x").unwrap();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let confirm = ready_confirmation(&r, &rq);
        fs::create_dir_all(wt.join("dist")).unwrap();
        fs::write(wt.join("dist/bundle"), "new").unwrap();
        assert_eq!(
            r.remove(&rq, &confirm),
            Outcome::Withdrawn(vec![Changed::IgnoredEntries])
        );
        assert!(wt.join("dist/bundle").exists() && wt.join("target/out").exists());
    }

    #[test]
    fn a_confirmation_for_another_worktree_does_not_apply() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        fx.git(&main, &["checkout", "-q", "-b", "keep"]);
        let second = fx.linked(&main, "wt-second", "second");
        fx.commit_file(&second, "s.txt", "s\n");
        fx.git(&main, &["checkout", "-q", "main"]);
        fx.git(&main, &["merge", "-q", "--no-ff", "-m", "m3", "second"]);
        let clk = clock();
        let r = fx.remover(&clk);
        let for_second = ready_confirmation(&r, &req(&main, &second));
        let out = r.remove(&req(&main, &wt), &for_second);
        match out {
            Outcome::Withdrawn(changed) => assert!(changed.contains(&Changed::Path)),
            other => panic!("expected withdrawn, got {other:?}"),
        }
        assert!(wt.join("feature.txt").exists() && second.join("s.txt").exists());
    }

    // ---- git is the second oracle ----------------------------------------------

    #[test]
    fn the_remove_call_has_no_force_flag() {
        let args = remove_args(Path::new("/x/wt"));
        let args: Vec<_> = args.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args, ["worktree", "remove", "--", "/x/wt"]);
        let source = include_str!("remove.rs");
        let code = source.split("#[cfg(test)]").next().unwrap();
        for forbidden in ["\"--force\"", "\"-f\""] {
            assert!(!code.contains(forbidden), "{forbidden} in the engine");
        }
    }

    #[test]
    fn git_itself_refuses_a_dirty_worktree_and_the_engine_never_escalates() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        // What the recheck cannot see in time: the file appears after it. Straight to the
        // destructive step, as the engine would run it.
        fs::write(wt.join("late.txt"), "arrived after the recheck\n").unwrap();
        let clk = clock();
        let r = fx.remover(&clk);
        let err = r.git_remove(&main, &wt).unwrap_err();
        assert!(!err.is_empty());
        assert!(wt.join("late.txt").exists() && registered(&fx, &main, &wt));
    }

    // ---- the one path that removes ---------------------------------------------

    #[test]
    fn a_ready_worktree_is_removed_and_its_branch_kept() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        fx.commit_file(&wt, ".gitignore", "target/\n");
        fx.git(&main, &["merge", "-q", "--no-ff", "-m", "merge2", "feat"]);
        fs::create_dir_all(wt.join("target")).unwrap();
        fs::write(wt.join("target/out"), "build output").unwrap();
        let branch_tip = fx.git(&main, &["rev-parse", "refs/heads/feat"]);
        let main_tip = fx.git(&main, &["rev-parse", "main"]);
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);

        let preview = r.preview(&rq).unwrap();
        assert!(preview.removable(), "{preview:?}");
        assert_eq!(preview.classification.group, Group::ReadyToRemove);
        assert_eq!(preview.branch.as_deref(), Some("refs/heads/feat"));
        assert_eq!(preview.at_risk.ignored.shown, [PathBuf::from("target/")]);
        // The preview is read-only.
        assert!(wt.join("target/out").exists() && registered(&fx, &main, &wt));

        let confirm = Confirmation::from_preview(&preview).unwrap();
        let out = r.remove(&rq, &confirm);
        assert_eq!(
            out,
            Outcome::Removed(Removed {
                path: wt.clone(),
                branch: Some("refs/heads/feat".into()),
                branch_intact: Some(true),
            })
        );
        assert!(!wt.exists(), "directory is gone");
        assert!(!registered(&fx, &main, &wt));
        assert_eq!(fx.git(&main, &["rev-parse", "refs/heads/feat"]), branch_tip);
        assert_eq!(fx.git(&main, &["rev-parse", "main"]), main_tip);
        assert!(main.join("README").exists() && main.join("feature.txt").exists());

        // A second attempt finds nothing registered and does nothing.
        assert_eq!(
            r.remove(&rq, &confirm),
            Outcome::Refused(Refused::NotRegistered)
        );
    }

    #[test]
    fn removal_works_through_a_path_that_spells_the_location_differently() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        let r = fx.remover(&clk);
        let via_dots = wt.join("..").join("wt-feat");
        let rq = req(&main, &via_dots);
        let out = confirm_and_remove(&r, &rq);
        assert!(matches!(out, Outcome::Removed(_)), "{out:?}");
        assert!(!wt.exists());
    }
}
