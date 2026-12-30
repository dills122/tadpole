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
//!   to that list. Git collapses an ignored directory to one entry, so [`review_ignored`]
//!   walks inside each one (bounded, links not followed): a repository or worktree (`.git`),
//!   a name that looks like a secret ([`ignored_needs_review`]), or anything it could not
//!   check (too large, unreadable, a link out of the worktree) holds the removal back and
//!   is named in [`AtRisk::ignored_held`] (audit A F1). Force can still remove it. Other
//!   ignored data (a local database, say) does not block; whether it should is a policy
//!   question for the owner.
//! - Regenerated tool output ([`REGENERATED_NAMES`]: `node_modules`, `target`, `.build`, and
//!   directories holding a `CACHEDIR.TAG` or `pyvenv.cfg`) is not walked, so a repository
//!   or a key file placed inside one by hand is not seen. A directory Git does not list at
//!   all (one whose only content is a `.git` or an unreadable directory) is not walked
//!   either; Git's own removal then fails on what it cannot read rather than deleting it.
//! - The default idle detector is strict ([`IdlePolicy::Strict`]): on a stock Mac any
//!   process libproc will not describe makes the answer unknown, and unknown is never
//!   ready. [`Settings::idle_policy`] selects the relaxed policy; this module does not.
//!   Two exceptions: the clean, settled worktree below, and
//!   [`Settings::lenient_idle_when_ready`] (next section).
//!
//! # The relaxed idle policy for bulk cleanup (owner decision 2026-12-08)
//!
//! The owner said "Yes" on 2026-12-08: bulk cleanup may use
//! [`IdlePolicy::IgnoreUnreadableOtherUidOrSystem`] (the system-executable allow-list
//! only), **only for a worktree that otherwise passes every gate**: merge included and the
//! branch advanced (ancestry against the repository's remote default, or the upstream-gone
//! evidence), quiet for at least the configured `inactivity_days` (the 14-day default since
//! 2026-12-08, #166), local state clean, not locked, not the primary worktree. A readable process
//! with its working directory or an open file inside still blocks, and so does an
//! unreadable process of the caller's own uid that is not under the allow-list (still
//! Unknown). A worktree failing any gate keeps the strict result and the relaxed question
//! is not even asked. The dry run and the kept-review recheck are untouched: the
//! confirmation is bound to what was previewed and refuses if anything changed.
//! Before this decision, bulk cleanup was strict and on a stock Mac nothing was ever ready.
//!
//! # Clean and settled worktrees (single removal only)
//!
//! Owner decision 2026-12-08 (usability blocker B1). Bulk cleanup was strict at the time, so
//! on a stock Mac nothing was ever ready and a person could not remove a worktree they were
//! done with (bulk cleanup has since gained the relaxed policy above, behind every gate).
//! A [`Remover`] built with [`Remover::with_clean_settled_exception`] therefore also offers
//! removal (still preview, then explicit confirmation, then the same recheck) for a worktree
//! that is **clean**: no staged, unstaged or untracked change, no conflict, submodule,
//! ignored entry held back by [`review_ignored`] or commit at risk (a detached HEAD is at risk), not the main
//! checkout, not locked. It must also be **idle under the lenient policy**
//! ([`IdlePolicy::IgnoreUnreadableOtherUidOrSystem`]): nothing changed inside it within
//! the settle period, and no process that can be described has its working directory or a
//! file open inside it. Processes of other users that libproc will not describe are not
//! counted. A refused process of the caller's own uid still blocks, **unless** its
//! executable path (`proc_pidpath`) is under the fixed system allow-list
//! (`SYSTEM_EXE_PREFIXES` in `tadpole_core::clone::idle`: `/System`, `/usr` except
//! `/usr/local`, `/sbin`, `/bin`, `/Library/Apple`); a permission-refused path held by such
//! a system process is ignored the same way. If that path cannot be read or is anywhere
//! else, the refusal blocks. Any other failure also blocks. The 14-day
//! inactivity and the merge checks are **not** required on this path. It is never taken by a
//! remover without the exception ([`Preview::clean_settled`] is then always false), so
//! `cleanup.*` keeps its rules. A dirty worktree, or one with commits at risk, keeps the
//! strict behaviour above.
//! - A branch checked out in the worktree counts as no commit at risk (the branch is kept).
//!   A detached HEAD always counts as at risk, because this module cannot prove which refs
//!   reach it.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use tadpole_core::classify::activity::{
    self, ActiveReason, Activity, Clock, InactivityPolicy, Observation, UnknownCause,
    DEFAULT_SETTLE,
};
use tadpole_core::classify::groups::{
    classify, Check, Classification, Evidence, LocalData, Presence, Protections,
};
use tadpole_core::classify::merge::{self, MergeAssessment, MergeRequest, TargetSpec};
use tadpole_core::clone::idle::{self, Idle, IdlePolicy, UnknownReason};
use tadpole_core::clone::removals::folder_present;
use tadpole_core::git::{
    Git, Status, StatusEntry, StatusOptions, UntrackedMode, Worktree, WorktreeHead, REPO_ENV_VARS,
};
use tadpole_core::types::CommitId;

use crate::removal_journal::{After, Entry};

/// How many paths of each kind a preview names. The total is always exact.
const SHOWN: usize = 50;

/// Most directory entries [`review_ignored`] reads in one worktree, over all its ignored
/// directories. Past it, what is left is [`Held::TooLarge`]: not checked, so not removed.
pub(crate) const IGNORED_WALK_BUDGET: usize = 50_000;

/// Deepest directory level [`review_ignored`] goes below an ignored entry. Deeper is
/// [`Held::TooLarge`].
const IGNORED_WALK_DEPTH: usize = 32;

/// Ignored directories of regenerated tool output, by name. They are not walked: a package
/// tree ships `.pem` test certificates and `.env.example` files, and is far larger than the
/// walk's budget. A tool rebuilds them; nothing in them is the user's only copy.
const REGENERATED_NAMES: [&str; 3] = ["node_modules", "target", ".build"];

/// Files that mark a directory as regenerated tool output: the Cache Directory Tagging
/// file (Cargo writes one in `target`) and a Python virtual environment's config.
const REGENERATED_MARKERS: [&str; 2] = ["CACHEDIR.TAG", "pyvenv.cfg"];

/// Whether the directory at `path` is regenerated tool output.
pub(crate) fn is_regenerated(path: &Path) -> bool {
    path.file_name()
        .and_then(OsStr::to_str)
        .is_some_and(|n| REGENERATED_NAMES.contains(&n))
        || REGENERATED_MARKERS
            .iter()
            .any(|m| fs::symlink_metadata(path.join(m)).is_ok_and(|m| m.is_file()))
}

/// Whether `dir` is itself what a `.git` directory is: a repository without a checkout.
pub(crate) fn is_bare_repository(dir: &Path) -> io::Result<bool> {
    for part in ["HEAD", "objects", "refs"] {
        match fs::symlink_metadata(dir.join(part)) {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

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
    /// When the registry has no activity time for a worktree, read the worktree's own
    /// (HEAD reflog, index, newest commit, sampled file times; `classify::observed`). Inside
    /// the period it reads as "unknown", never "active", so it only delays readiness. Off by
    /// default; the daemon's handlers turn it on.
    pub observe_activity: bool,
    /// Count a branch whose upstream is gone and whose changes the target already holds
    /// (a squash or rebase merge) as integrated, but only for a worktree with no tracked
    /// changes and no untracked files. Off by default; the daemon's handlers turn it on.
    pub gone_upstream_evidence: bool,
    /// Owner decision 2026-12-08 ("Yes"): when the strict idle check answers Unknown, ask
    /// again under [`IdlePolicy::IgnoreUnreadableOtherUidOrSystem`] (the system-executable
    /// allow-list only), **but only for a worktree that passes every other gate** (merge
    /// included and advanced, quiet for the configured period, clean, not locked, not the
    /// primary worktree). A readable holder, or an unreadable process the relaxed policy
    /// does not ignore, still blocks. Any worktree failing any gate keeps the strict
    /// result, and the relaxed question is never asked for it. Off by default.
    pub lenient_idle_when_ready: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            policy: InactivityPolicy::default(),
            target: TargetSpec::Auto,
            settle: DEFAULT_SETTLE,
            idle_policy: IdlePolicy::Strict,
            observe_activity: false,
            gone_upstream_evidence: false,
            lenient_idle_when_ready: false,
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
    /// What inside the ignored entries holds the removal back, each named (see
    /// [`review_ignored`]), and any repository over tracked files, which no listing shows
    /// either. Empty when nothing does. Sorted by path.
    pub ignored_held: Vec<IgnoredHold>,
    pub submodules: Listing,
    /// An unfinished merge, rebase, cherry-pick or conflicted index.
    pub conflicts: bool,
    /// The commit only a detached HEAD holds, if the worktree is detached.
    pub detached_head: Option<CommitId>,
}

/// Why something among the ignored entries holds a removal back. Normal removal and
/// cleanup refuse; force names it and can still go ahead after the typed confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Held {
    /// Another repository, bare or with a `.git` directory or file, or another worktree, whose
    /// commits or changes would be deleted with it.
    Repository,
    /// A name that looks like a credential (`.env`, a key).
    LooksLikeSecret,
    /// More entries, or deeper, than the walk reads ([`IGNORED_WALK_BUDGET`],
    /// [`IGNORED_WALK_DEPTH`]). Not checked, so not safe.
    TooLarge,
    /// An entry that could not be read. Not checked, so not safe.
    Unreadable,
    /// A symbolic link to somewhere outside the worktree. Not followed, so not checked.
    LinkOutside,
}

/// One ignored path that holds a removal back, and why. The path is relative to the
/// worktree.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct IgnoredHold {
    pub path: PathBuf,
    pub held: Held,
}

impl std::fmt::Display for IgnoredHold {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let why = match self.held {
            Held::Repository => "another repository or worktree; its commits would be deleted",
            Held::LooksLikeSecret => "looks like a password or key file",
            Held::TooLarge => "too many files to check, so it was not checked",
            Held::Unreadable => "could not be read, so it was not checked",
            Held::LinkOutside => "a link to a place outside the worktree; it was not checked",
        };
        write!(f, "{}: {why}", self.path.display())
    }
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
    /// The merge assessment the classification was made from (target, freshness notes), for
    /// callers that show it. Read-only; it decides nothing here.
    pub merge: Option<MergeAssessment>,
    pub at_risk: AtRisk,
    /// Removal is offered only because the worktree is clean and settled and no process
    /// that can be described is using it ([`Remover::with_clean_settled_exception`]); the
    /// classification alone would not allow it. Always false without the exception.
    pub clean_settled: bool,
    /// The time the worktree's own history and files gave (`classify::observed`), when the
    /// registry had none and [`Settings::observe_activity`] is on. A review hint only.
    pub observed_activity: Option<i64>,
    fingerprint: Fingerprint,
}

impl Preview {
    /// Whether ordinary removal may be offered. Rechecked at removal.
    pub fn removable(&self) -> bool {
        self.classification.selectable() || self.clean_settled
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
    /// The recheck passed but the removal could not be journaled first (tenet 3), so Git
    /// was never called and nothing was changed (issue #531 F8). `detail` says why.
    NotJournaled {
        detail: String,
    },
    /// The recheck passed but Git did not remove it (or its answer could not be checked).
    /// Never retried with force.
    Failed {
        detail: String,
        /// Git still lists the worktree.
        still_registered: Option<bool>,
    },
    /// Git began removing and stopped part-way (issue #528): it unregistered the worktree
    /// and left its folder, or deleted the folder and kept the registration, or said it
    /// failed to delete something. Some files may be gone. The journal's `Intent` stays
    /// open, so `tadpole doctor` keeps reporting it. Never retried with force.
    PartlyRemoved {
        detail: String,
        /// Git still lists the worktree.
        still_registered: bool,
        /// The worktree's folder is still there.
        folder_left: bool,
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
    /// See [`Preview::clean_settled`].
    clean_settled: bool,
    /// See [`Preview::observed_activity`].
    observed_activity: Option<i64>,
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
    /// Offer removal of a clean, settled worktree whose only unknown is an unreadable
    /// process. Off unless the caller asks (single removal does; bulk cleanup does not, it has its own rule above).
    clean_settled_exception: bool,
    /// [`IGNORED_WALK_BUDGET`]; tests lower it.
    ignored_walk_budget: usize,
    /// Check ignored files only for a worktree that could otherwise be ready (see
    /// [`Remover::deferring_ignored_check`]). Off: every preview checks them.
    defer_ignored: bool,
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
            clean_settled_exception: false,
            ignored_walk_budget: IGNORED_WALK_BUDGET,
            defer_ignored: false,
        }
    }

    /// Runs Git through another program (a wrapper script that fails one command), so a
    /// test can make local data unreadable.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_git_program(mut self, program: &Path) -> Self {
        self.git = self.git.program(program);
        self
    }

    /// Lowers the ignored-directory walk budget, so a test can reach it with a few files.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_ignored_walk_budget(mut self, budget: usize) -> Self {
        self.ignored_walk_budget = budget;
        self
    }

    /// Also allows removal of a clean worktree that has settled, when the only thing the
    /// strict idle check could not do is describe other users' processes. See the module
    /// docs. For `worktrees.remove` only.
    #[must_use]
    pub fn with_clean_settled_exception(mut self) -> Self {
        self.clean_settled_exception = true;
        self
    }

    /// For the background glances behind the lists only (issue #929), never for a removal:
    /// `git status` does not list ignored files and they are not walked unless everything
    /// else says the worktree is ready to remove. Ignored data can only hold a removal back,
    /// so a worktree that is not ready without it stays not ready, and a ready one gets the
    /// same check a full preview makes. For a worktree that cannot be ready the ignored
    /// check is not made, and the preview does not name ignored data among its reasons.
    #[must_use]
    pub fn deferring_ignored_check(mut self) -> Self {
        self.defer_ignored = true;
        self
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
            merge: g.evidence.merge.clone(),
            at_risk: g.at_risk.clone(),
            clean_settled: g.clean_settled,
            observed_activity: g.observed_activity,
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
        if !classification.selectable() && !g.clean_settled {
            return Outcome::Refused(Refused::NotReady(classification));
        }
        let changed = differences(&confirm.fingerprint, &fingerprint(worktree, &g));
        if !changed.is_empty() {
            return Outcome::Withdrawn(changed);
        }

        let branch = branch_ref(worktree);
        // Journal before acting (tenet 3): no line on disk, no removal.
        let entry = match Entry::begin(&self.git, req.repo_dir, "remove", &worktree.path) {
            Ok(entry) => entry,
            Err(detail) => return Outcome::NotJournaled { detail },
        };
        let git_result = self.git_remove(req.repo_dir, &worktree.path);
        // Plain Git is the oracle: believe the listing and the disk, not the exit code.
        let registered = self.is_registered(req.repo_dir, &worktree.path);
        let after = entry.settle(
            git_result.as_ref().err().map(String::as_str),
            registered,
            folder_present(&worktree.path),
        );
        match (git_result, after) {
            (
                result,
                After::Partly {
                    still_registered,
                    folder_left,
                },
            ) => {
                return Outcome::PartlyRemoved {
                    detail: result.err().unwrap_or_else(|| partly_detail(folder_left)),
                    still_registered,
                    folder_left,
                };
            }
            (Err(detail), _) => {
                return Outcome::Failed {
                    detail,
                    still_registered: registered,
                };
            }
            (Ok(()), After::Removed) => {}
            (Ok(()), After::NotRemoved) => {
                return Outcome::Failed {
                    detail: "Git reported success but still lists the worktree".into(),
                    still_registered: Some(true),
                };
            }
            (Ok(()), After::Unknown) => {
                return Outcome::Failed {
                    detail:
                        "Git reported success but the worktree list or its folder could not be read"
                            .into(),
                    still_registered: registered,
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
            clean_settled: false,
            observed_activity: None,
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
            // Local data first: the gone-upstream rule needs to know the worktree is clean.
            self.gather_local(&mut g, &worktree, !self.defer_ignored);
            self.gather_merge(&mut g, &worktree);
            if self.defer_ignored && self.could_be_ready(&g, req) {
                // Ready unless ignored data says otherwise: check it as a full preview does,
                // before the relaxed idle check below reads the classification.
                g.ignored_all.clear();
                self.gather_local(&mut g, &worktree, true);
            }
            self.relax_idle_when_ready(&mut g, req, wt);
            if self.clean_settled_exception {
                g.clean_settled = self.clean_and_settled(&g, wt);
            }
        }
        g.registration = Registration::Listed(worktree);
        g
    }

    /// The clean-and-settled exception (module docs). Reads the evidence already gathered;
    /// asks the idle detector again, leniently, only when the strict answer was a refusal to
    /// describe a process.
    fn clean_and_settled(&self, g: &Gathered, wt: &Path) -> bool {
        let ev = &g.evidence;
        let l = &ev.local;
        let clean = [
            l.tracked_changes,
            l.untracked,
            l.ignored,
            l.commits_at_risk,
            l.submodules,
            l.conflicts,
        ]
        .iter()
        .all(|c| *c == Check::Clear);
        if !clean
            || ev.presence != Presence::Present
            || ev.protections.main_checkout != Check::Clear
            || ev.protections.locked != Check::Clear
        {
            return false;
        }
        match ev.idle {
            Some(Idle::Yes) => true,
            Some(Idle::Unknown(UnknownReason::Permission)) => {
                (self.idle)(
                    wt,
                    self.settings.settle,
                    IdlePolicy::IgnoreUnreadableOtherUidOrSystem,
                ) == Idle::Yes
            }
            _ => false,
        }
    }

    fn gather_activity(&self, g: &mut Gathered, req: &Request<'_>, wt: &Path) {
        let idle = (self.idle)(wt, self.settings.settle, self.settings.idle_policy);
        g.evidence.idle = Some(idle);
        // Only when the registry has no time of its own ("when no better source exists").
        g.observed_activity = if self.settings.observe_activity && req.last_activity.is_none() {
            activity_observed(&self.git, wt)
        } else {
            None
        };
        g.evidence.activity = Some(self.activity_verdict(req, g.observed_activity, idle));
    }

    fn activity_verdict(&self, req: &Request<'_>, observed: Option<i64>, idle: Idle) -> Activity {
        let obs = Observation {
            last_activity: req.last_activity.or(observed),
            idle: Some(idle),
        };
        let verdict = activity::assess(&obs, &self.settings.policy, self.clock);
        // A time that only the worktree's own files and history gave is never claimed as
        // "active": inside the period it is "unknown", which is just as far from ready.
        if observed.is_some()
            && matches!(
                verdict,
                Activity::Active(ActiveReason::WithinThreshold { .. })
            )
        {
            return Activity::Unknown(UnknownCause::NoRecord);
        }
        verdict
    }

    /// [`Settings::lenient_idle_when_ready`]. Runs after everything else is gathered. The
    /// relaxed question is asked only if the worktree would be ready were the strict
    /// answer "idle"; then only an answer of `Idle::Yes` changes anything.
    fn relax_idle_when_ready(&self, g: &mut Gathered, req: &Request<'_>, wt: &Path) {
        let relaxed = IdlePolicy::IgnoreUnreadableOtherUidOrSystem;
        let Some(if_idle) = self.relaxable(g, req) else {
            return;
        };
        if !classify(&if_idle).selectable() {
            return;
        }
        if (self.idle)(wt, self.settings.settle, relaxed) == Idle::Yes {
            g.evidence = if_idle;
        }
    }

    /// The evidence as it would be if the relaxed idle check answered yes, when that check
    /// may run at all (see [`Remover::relax_idle_when_ready`]).
    fn relaxable(&self, g: &Gathered, req: &Request<'_>) -> Option<Evidence> {
        if !self.settings.lenient_idle_when_ready
            || self.settings.idle_policy != IdlePolicy::Strict
            || !matches!(g.evidence.idle, Some(Idle::Unknown(_)))
        {
            return None;
        }
        let mut if_idle = g.evidence.clone();
        if_idle.idle = Some(Idle::Yes);
        if_idle.activity = Some(self.activity_verdict(req, g.observed_activity, Idle::Yes));
        Some(if_idle)
    }

    /// Whether the worktree is ready to remove now, or would be after the relaxed idle check,
    /// with ignored data assumed clear. Only such a worktree needs the ignored check for its
    /// classification ([`Remover::deferring_ignored_check`]).
    fn could_be_ready(&self, g: &Gathered, req: &Request<'_>) -> bool {
        classify(&g.evidence).selectable()
            || self
                .relaxable(g, req)
                .is_some_and(|e| classify(&e).selectable())
    }

    fn gather_merge(&self, g: &mut Gathered, worktree: &Worktree) {
        // The branch's full ref gives the reflog the "was it ever advanced" check needs.
        let head = branch_ref(worktree).unwrap_or_else(|| "HEAD".to_owned());
        let l = &g.evidence.local;
        let clean = l.tracked_changes == Check::Clear && l.untracked == Check::Clear;
        let req = MergeRequest::new(&worktree.path, &head)
            .with_target(self.settings.target.clone())
            .with_gone_upstream_evidence(self.settings.gone_upstream_evidence && clean);
        g.evidence.merge = Some(merge::assess(&self.git, &req));
    }

    /// `with_ignored`: list and walk ignored files. Without it the ignored check is not
    /// made and counts as clear, which only [`Remover::deferring_ignored_check`] allows.
    fn gather_local(&self, g: &mut Gathered, worktree: &Worktree, with_ignored: bool) {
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
                ignored: with_ignored,
            },
        );
        let status_ok = match status {
            Ok(status) => {
                sort_status(&status, &mut local, &mut g.at_risk, &mut g.ignored_all);
                g.at_risk.ignored = Listing::from_paths(&g.ignored_all);
                // Git collapses an ignored directory to one entry; look inside it for a
                // repository or a secret before anything counts as clear (tenet 3).
                let mut among_tracked = Some(Vec::new());
                if with_ignored {
                    let held = &mut g.at_risk.ignored_held;
                    *held = review_ignored(wt, &g.ignored_all, self.ignored_walk_budget);
                    among_tracked = self.repositories_among_tracked(wt);
                    held.extend(among_tracked.iter().flatten().cloned());
                    held.sort();
                }
                local.ignored = match among_tracked {
                    None => Check::Unknown,
                    Some(_) => bool_check(!g.at_risk.ignored_held.is_empty()),
                };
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

    /// The repositories whose checkout is also a folder of tracked files (#1057). `git status`
    /// is clean with one there, and plain Git deletes it. `None` when that could not be read.
    fn repositories_among_tracked(&self, wt: &Path) -> Option<Vec<IgnoredHold>> {
        let files = self
            .git_command(wt)
            .args(["ls-files", "-z"])
            .stdin(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        let mut folders = BTreeSet::new();
        for file in files.stdout.split(|b| *b == 0) {
            let mut folder = Path::new(OsStr::from_bytes(file)).parent();
            while let Some(f) = folder.filter(|f| !f.as_os_str().is_empty()) {
                if !folders.insert(f.to_path_buf()) {
                    break;
                }
                folder = f.parent();
            }
        }
        let mut found = Vec::new();
        for path in folders {
            match fs::symlink_metadata(wt.join(&path).join(".git")) {
                Ok(_) => found.push(IgnoredHold {
                    path,
                    held: Held::Repository,
                }),
                // A tracked folder may be gone, or be a file now.
                Err(e) if is_absent(&e) => {}
                Err(_) => return None,
            }
        }
        Some(found)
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
    ///
    /// Git leads its own process group: launchd kills what is left in the service's group
    /// when the service stops, and a removal cut off part-way leaves files half deleted
    /// (issue #1014).
    fn git_remove(&self, repo_dir: &Path, path: &Path) -> Result<(), String> {
        let out = self
            .git_command(repo_dir)
            .args(remove_args(path))
            .stdin(Stdio::null())
            .process_group(0)
            .output()
            .map_err(|e| format!("could not run Git: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            let text = String::from_utf8_lossy(&out.stderr);
            Err(text.trim().chars().take(DETAIL_MAX).collect())
        }
    }

    /// The one place a Git command for this remover is built; `force` reuses it. It runs the
    /// pinned Git, not [`Git::spawn_path`], for removal and for force's content checks: clean
    /// filters see variables that only Apple's launcher sets (#630), so skipping it can turn
    /// an edit into "clean" and delete it. Core's `Git::status`, which the preview reads,
    /// runs the pinned Git for the same reason (#949).
    pub(crate) fn git_command(&self, cwd: &Path) -> Command {
        self.command_with(self.git.program_path(), cwd)
    }

    /// The same command on [`Git::spawn_path`], only for `worktree remove --force`, which
    /// reads no worktree content and starts no filter or hook. When in doubt use
    /// [`Remover::git_command`].
    pub(crate) fn forced_git_command(&self, cwd: &Path) -> Command {
        self.command_with(self.git.spawn_path(), cwd)
    }

    fn command_with(&self, program: &Path, cwd: &Path) -> Command {
        let mut cmd = Command::new(program);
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
    pub(crate) fn is_registered(&self, repo_dir: &Path, path: &Path) -> Option<bool> {
        self.git
            .worktree_list(repo_dir)
            .ok()
            .map(|list| list.iter().any(|w| same_path(&w.path, path)))
    }
}

/// Words for a partial removal Git reported as a success (issue #528).
pub(crate) fn partly_detail(folder_left: bool) -> String {
    if folder_left {
        "Git reported success but the worktree's folder is still there".into()
    } else {
        "Git reported success but still lists the worktree, and its folder is gone".into()
    }
}

/// The arguments of the one destructive Git call. There is no force flag, here or anywhere
/// in this module.
/// The worktree's own last activity, from Git and the disk (`classify::observed`).
fn activity_observed(git: &Git, wt: &Path) -> Option<i64> {
    tadpole_core::classify::observed::last_observed(git, wt)
}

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

fn is_absent(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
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

/// What inside the ignored `entries` (relative to `wt`, as `git status` lists them) holds a
/// removal back (audit A F1). `git status` collapses an ignored directory to one entry and
/// plain `git worktree remove` deletes it whole, so each one is walked: links are never
/// followed, at most `budget` entries are read in all, at most [`IGNORED_WALK_DEPTH`] levels
/// deep. A repository, another worktree or a secret-looking name holds the removal back, and so
/// does anything the walk could not check (tenet 3: unknown is never yes). Regenerated tool
/// output ([`is_regenerated`]) is not walked. Sorted by path.
fn review_ignored(wt: &Path, entries: &[PathBuf], budget: usize) -> Vec<IgnoredHold> {
    let mut walk = IgnoredWalk {
        wt,
        root: wt.canonicalize().ok(),
        budget,
        held: Vec::new(),
    };
    for entry in entries {
        if walk.visit(entry, IGNORED_WALK_DEPTH).is_err() {
            walk.hold(entry, Held::TooLarge);
        }
    }
    walk.held.sort();
    walk.held
}

/// The walk ran out of budget or depth below the entry it was on.
struct OutOfBounds;

struct IgnoredWalk<'a> {
    wt: &'a Path,
    /// The worktree's real path, for links. `None` makes every link count as outside.
    root: Option<PathBuf>,
    budget: usize,
    held: Vec<IgnoredHold>,
}

impl IgnoredWalk<'_> {
    fn hold(&mut self, path: &Path, held: Held) {
        self.held.push(IgnoredHold {
            path: path.to_path_buf(),
            held,
        });
    }

    fn visit(&mut self, rel: &Path, depth: usize) -> Result<(), OutOfBounds> {
        if ignored_needs_review(rel) {
            self.hold(rel, Held::LooksLikeSecret);
            return Ok(());
        }
        if rel
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|n| REGENERATED_NAMES.contains(&n))
        {
            return Ok(());
        }
        let path = self.wt.join(rel);
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            // Gone since Git listed it: nothing there to lose.
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(_) => {
                self.hold(rel, Held::Unreadable);
                return Ok(());
            }
        };
        let kind = meta.file_type();
        if kind.is_symlink() {
            if self.points_outside(&path) {
                self.hold(rel, Held::LinkOutside);
            }
            return Ok(());
        }
        if !kind.is_dir() {
            return Ok(());
        }
        let repository = match fs::symlink_metadata(path.join(".git")) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => is_bare_repository(&path),
            Err(e) => Err(e),
        };
        match repository {
            Ok(false) => {}
            Ok(true) => {
                self.hold(rel, Held::Repository);
                return Ok(());
            }
            Err(_) => {
                self.hold(rel, Held::Unreadable);
                return Ok(());
            }
        }
        if is_regenerated(&path) {
            return Ok(());
        }
        let Ok(children) = fs::read_dir(&path) else {
            self.hold(rel, Held::Unreadable);
            return Ok(());
        };
        for child in children {
            let Ok(child) = child else {
                self.hold(rel, Held::Unreadable);
                return Ok(());
            };
            if self.budget == 0 || depth == 0 {
                return Err(OutOfBounds);
            }
            self.budget -= 1;
            self.visit(&rel.join(child.file_name()), depth - 1)?;
        }
        Ok(())
    }

    /// Whether the link resolves to somewhere outside the worktree. A link to nothing only
    /// deletes itself; a link that cannot be resolved counts as outside.
    fn points_outside(&self, link: &Path) -> bool {
        match (fs::canonicalize(link), &self.root) {
            (Ok(target), Some(root)) => !target.starts_with(root),
            (Err(e), _) if e.kind() == io::ErrorKind::NotFound => false,
            _ => true,
        }
    }
}

/// Sorts status entries into the local-data checks and the preview lists. `local.ignored`
/// is set by the caller, after [`review_ignored`].
fn sort_status(
    status: &Status,
    local: &mut LocalData,
    at_risk: &mut AtRisk,
    ignored_all: &mut Vec<PathBuf>,
) {
    let (mut tracked, mut untracked, mut submodules) = (Vec::new(), Vec::new(), Vec::new());
    let mut unmerged = false;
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
            StatusEntry::Ignored { path } => ignored_all.push(path.clone()),
        }
    }
    local.tracked_changes = bool_check(!tracked.is_empty());
    local.untracked = bool_check(!untracked.is_empty());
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
    use crate::testsupport::{removals_run, stop_group_during_removal, Sandbox};
    use std::sync::atomic::{AtomicBool, Ordering};
    use tadpole_core::classify::activity::ManualClock;
    use tadpole_core::classify::groups::{Group, LocalItem, Protection, Reason};
    use tadpole_core::clone::idle::Busy;
    use tadpole_core::clone::removals::{folder_present, observe, open_removals, Observed};

    const T0: i64 = 1_800_000_000;
    const DAY: i64 = 86_400;
    /// Long enough ago to pass the 14-day default.
    const QUIET: Option<i64> = Some(T0 - 40 * DAY);

    struct Fx(Sandbox);

    impl std::ops::Deref for Fx {
        type Target = Sandbox;
        fn deref(&self) -> &Sandbox {
            &self.0
        }
    }

    impl Fx {
        fn new() -> Self {
            Fx(Sandbox::new())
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

    #[test]
    fn content_checks_stay_on_the_pinned_git() {
        let fx = Fx::new();
        let clk = clock();
        let remover = fx.remover(&clk);
        assert_eq!(
            remover.git_command(&fx.root).get_program(),
            remover.git.program_path().as_os_str()
        );

        let custom = fx.root.join("custom-git");
        let remover = remover.with_git_program(&custom);
        assert_eq!(
            remover.git_command(&fx.root).get_program(),
            custom.as_os_str()
        );
    }

    /// Writes `config` with one local `SDKROOT=` line of a fixed length, and a fixed old
    /// mtime so Git has to look at it again without the test waiting on the clock.
    #[cfg(target_os = "macos")]
    fn write_sdk_line(wt: &Path, sdk: &str, fill: char, mtime: u64) {
        let value: String = std::iter::repeat_n(fill, sdk.len()).collect();
        let path = wt.join("config");
        fs::write(&path, format!("name=demo\nSDKROOT={value}\n")).unwrap();
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(mtime))
            .unwrap();
    }

    /// A merged, ready worktree whose committed `config` sits behind a clean filter that
    /// drops the line naming the current `SDKROOT` (#630). The filter drops the line for the
    /// real SDK path, so recording it stages nothing but leaves the index holding this
    /// file's size. Returns the repository, the worktree and the SDK path plain Git sees.
    #[cfg(target_os = "macos")]
    fn sdk_filtered(fx: &Fx) -> (PathBuf, PathBuf, String) {
        let main = fx.repo("main-repo");
        fx.git(
            &main,
            &[
                "config",
                "filter.sdk.clean",
                "grep -vF \"SDKROOT=$SDKROOT\"",
            ],
        );
        fs::write(main.join(".gitattributes"), "config filter=sdk\n").unwrap();
        fx.commit_file(&main, "config", "name=demo\n");
        let wt = fx.linked(&main, "wt-feat", "feat");
        fx.commit_file(&wt, "feature.txt", "work\n");
        fx.git(&main, &["merge", "-q", "--no-ff", "-m", "merge", "feat"]);
        let sdk = fx.git(&wt, &["-c", "alias.e=!printf %s \"$SDKROOT\"", "e"]);
        assert!(!sdk.is_empty(), "plain Git sets SDKROOT on this host");
        fs::write(wt.join("config"), format!("name=demo\nSDKROOT={sdk}\n")).unwrap();
        fx.git(&wt, &["add", "config"]);
        (main, wt, sdk)
    }

    /// #630: the launcher sets `SDKROOT` for filters and the real Git does not, so only
    /// the launcher still calls this edit a change. Removal must answer like plain Git.
    #[test]
    #[cfg(target_os = "macos")]
    fn an_edit_only_plain_git_sees_through_a_filter_is_not_removed() {
        let fx = Fx::new();
        let (main, wt, sdk) = sdk_filtered(&fx);

        // Confirm while every Git calls it clean, then edit: the recheck or Git's own
        // removal check must refuse.
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let confirm = ready_confirmation(&r, &rq);
        write_sdk_line(&wt, &sdk, 'x', 1_000_000);
        assert_eq!(
            fx.git(&wt, &["--no-optional-locks", "status", "--porcelain"]),
            " M config"
        );

        let outcome = r.remove(&rq, &confirm);
        assert!(!matches!(outcome, Outcome::Removed(_)), "{outcome:?}");
        assert!(wt.join("config").exists() && fx.registered(&main, &wt));
    }

    /// #949: the preview answers like plain Git, so the edit is at risk and not eligible.
    #[test]
    #[cfg(target_os = "macos")]
    fn the_preview_shows_an_edit_only_plain_git_sees_through_a_filter() {
        let fx = Fx::new();
        let (main, wt, sdk) = sdk_filtered(&fx);
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);

        // Control: an old mtime alone makes Git run the filter again, and it is clean.
        write_sdk_line(&wt, &sdk, 'x', 1_000_000);
        fs::write(wt.join("config"), format!("name=demo\nSDKROOT={sdk}\n")).unwrap();
        let clean = r.preview(&rq).unwrap();
        assert_eq!(
            clean.classification.group,
            Group::ReadyToRemove,
            "{clean:?}"
        );
        assert_eq!(clean.at_risk.tracked_changes.total, 0);

        write_sdk_line(&wt, &sdk, 'x', 1_000_000);
        let dirty = r.preview(&rq).unwrap();
        assert_eq!(
            dirty.at_risk.tracked_changes.shown,
            [PathBuf::from("config")]
        );
        assert!(!dirty.classification.selectable(), "{dirty:?}");
        assert!(Confirmation::from_preview(&dirty).is_none());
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
        assert!(wt.join("feature.txt").exists() && fx.registered(&main, &wt));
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
        let child = crate::test_child::TestChild::spawn(
            Command::new("/bin/sleep").arg("30").current_dir(&wt),
        );
        let rq = req(&main, &wt);
        let preview = r.preview(&rq).unwrap();
        drop(child);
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
        assert!(wt.join("feature.txt").exists() && fx.registered(&main, &wt));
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
        assert!(wt.join("feature.txt").exists() && fx.registered(&main, &wt));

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

    // ---- local data that cannot be read (#568) -----------------------------------

    /// Previews and removes with `r` and a confirmation made while the worktree was
    /// ready: both refuse with every `unknown` reason, and nothing is deleted.
    fn assert_unknown_refuses(
        fx: &Fx,
        r: &Remover<'_>,
        main: &Path,
        wt: &Path,
        confirm: &Confirmation,
        unknown: &[LocalItem],
    ) {
        let rq = req(main, wt);
        let preview = r.preview(&rq).unwrap();
        for item in unknown {
            assert!(
                preview
                    .classification
                    .reasons
                    .contains(&Reason::LocalDataUnknown(*item)),
                "{item:?}: {preview:?}"
            );
        }
        assert!(!preview.removable());
        assert_ne!(preview.classification.group, Group::ReadyToRemove);
        let out = r.remove(&rq, confirm);
        for item in unknown {
            assert!(
                not_ready(&out)
                    .reasons
                    .contains(&Reason::LocalDataUnknown(*item)),
                "{item:?}: {out:?}"
            );
        }
        // Restore anything the wrapper did before looking.
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(wt, fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(wt.join("feature.txt").exists() && fx.registered(main, wt));
    }

    #[test]
    fn a_git_status_that_fails_leaves_local_data_unknown_and_refuses() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        let confirm = ready_confirmation(&fx.remover(&clk), &req(&main, &wt));
        let git = fx.git_wrapper("*\" status \"*) echo 'fatal: index unreadable' >&2; exit 128;;");
        let r = fx.remover(&clk).with_git_program(&git);
        assert_unknown_refuses(
            &fx,
            &r,
            &main,
            &wt,
            &confirm,
            &[
                LocalItem::TrackedChanges,
                LocalItem::Untracked,
                LocalItem::Ignored,
                LocalItem::Submodules,
                LocalItem::Conflicts,
            ],
        );
    }

    #[test]
    fn a_gitmodules_that_cannot_be_checked_leaves_submodules_unknown_and_refuses() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        let confirm = ready_confirmation(&fx.remover(&clk), &req(&main, &wt));
        // `git status` reads fine, then the worktree folder can no longer be searched, so
        // the `.gitmodules` look fails with EACCES, not NotFound.
        struct Searchable(PathBuf);
        impl Drop for Searchable {
            fn drop(&mut self) {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
            }
        }
        let _restore = Searchable(wt.clone());
        let git =
            fx.git_wrapper("*\" status \"*) /usr/bin/git \"$@\"; rc=$?; chmod 600 .; exit $rc;;");
        let r = fx.remover(&clk).with_git_program(&git);
        assert_unknown_refuses(&fx, &r, &main, &wt, &confirm, &[LocalItem::Submodules]);
    }

    #[test]
    fn an_unfinished_operation_probe_that_fails_leaves_conflicts_unknown_and_refuses() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        let confirm = ready_confirmation(&fx.remover(&clk), &req(&main, &wt));
        let git = fx.git_wrapper("*\" --git-path \"*) exit 128;;");
        let r = fx.remover(&clk).with_git_program(&git);
        assert_unknown_refuses(&fx, &r, &main, &wt, &confirm, &[LocalItem::Conflicts]);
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

    // ---- glances: the ignored check only where it can matter (issue #929) ---------

    /// A Git wrapper that notes every status that lists ignored files in `log`.
    fn logging_ignored_status(fx: &Fx) -> (PathBuf, PathBuf) {
        let log = fx.root.join("ignored-status.log");
        let git = fx.git_wrapper(&format!(
            "*\" status \"*--ignored=traditional*) echo listed >> '{}';;",
            log.display()
        ));
        (git, log)
    }

    fn ignored_listings(log: &Path) -> usize {
        fs::read_to_string(log).map_or(0, |s| s.lines().count())
    }

    #[test]
    fn a_glance_of_a_worktree_that_cannot_be_ready_does_not_list_ignored_files() {
        let fx = Fx::new();
        let (main, wt) = merged_ignoring(&fx, "target/\n");
        fs::create_dir_all(wt.join("target")).unwrap();
        fs::write(wt.join("target/out"), "build output").unwrap();
        // A tracked change: never ready, whatever the ignored files hold.
        fs::write(wt.join("feature.txt"), "edited\n").unwrap();
        let (git, log) = logging_ignored_status(&fx);
        let clk = clock();

        let glance = fx
            .remover(&clk)
            .with_git_program(&git)
            .deferring_ignored_check()
            .preview(&req(&main, &wt))
            .unwrap();
        assert_ne!(glance.classification.group, Group::ReadyToRemove);
        assert!(!glance.removable());
        assert_eq!(ignored_listings(&log), 0, "the glance listed ignored files");

        // A full preview (removal, inspect) still lists them.
        let full = fx
            .remover(&clk)
            .with_git_program(&git)
            .preview(&req(&main, &wt))
            .unwrap();
        assert_eq!(ignored_listings(&log), 1);
        assert_eq!(full.classification.group, glance.classification.group);
    }

    #[test]
    fn a_glance_of_a_worktree_that_could_be_ready_still_checks_ignored_data() {
        let fx = Fx::new();
        let (main, wt) = merged_ignoring(&fx, ".env\n");
        fs::write(wt.join(".env"), "TOKEN=1\n").unwrap();
        let (git, log) = logging_ignored_status(&fx);
        let clk = clock();
        let glance = fx
            .remover(&clk)
            .with_git_program(&git)
            .deferring_ignored_check()
            .preview(&req(&main, &wt))
            .unwrap();
        assert_eq!(ignored_listings(&log), 1);
        assert!(glance
            .classification
            .reasons
            .contains(&Reason::LocalData(LocalItem::Ignored)));
        assert!(!glance.removable());
        assert_ne!(glance.classification.group, Group::ReadyToRemove);
        assert_eq!(glance.at_risk.ignored.total, 1);
    }

    #[test]
    fn a_glance_and_a_full_preview_agree_on_a_ready_worktree() {
        let fx = Fx::new();
        let (main, wt) = merged_ignoring(&fx, "target/\n");
        fs::create_dir_all(wt.join("target")).unwrap();
        fs::write(wt.join("target/out"), "build output").unwrap();
        let clk = clock();
        let full = fx.remover(&clk).preview(&req(&main, &wt)).unwrap();
        let glance = fx
            .remover(&clk)
            .deferring_ignored_check()
            .preview(&req(&main, &wt))
            .unwrap();
        assert!(full.removable(), "{full:?}");
        assert_eq!(glance.classification, full.classification);
        assert_eq!(glance.at_risk.ignored.shown, [PathBuf::from("target/")]);
    }

    /// With the bulk-cleanup leniency, a worktree that is ready only after the relaxed idle
    /// check is still a candidate: the glance checks its ignored data first, and agrees with a
    /// full preview (the secret holds it back, and the relaxed check is not asked).
    #[test]
    fn a_glance_checks_ignored_data_before_the_relaxed_idle_check() {
        let fx = Fx::new();
        let (main, wt) = merged_ignoring(&fx, ".env\n");
        fs::write(wt.join(".env"), "TOKEN=1\n").unwrap();
        let clk = clock();
        let previews = [false, true].map(|glance| {
            let relaxed_asked = std::sync::Mutex::new(0);
            let r = Remover::scrubbed(fx.home(), &clk)
                .with_settings(Settings {
                    lenient_idle_when_ready: true,
                    ..Settings::default()
                })
                .with_idle_probe(|_, _, policy| {
                    if policy == IdlePolicy::Strict {
                        Idle::Unknown(UnknownReason::Permission)
                    } else {
                        *relaxed_asked.lock().unwrap() += 1;
                        Idle::Yes
                    }
                });
            let r = if glance {
                r.deferring_ignored_check()
            } else {
                r
            };
            let p = r.preview(&req(&main, &wt)).unwrap();
            let asked = *relaxed_asked.lock().unwrap();
            (p, asked)
        });
        let [(full, full_asked), (glance, glance_asked)] = previews;
        assert!(!glance.removable(), "{glance:?}");
        assert!(glance
            .classification
            .reasons
            .contains(&Reason::LocalData(LocalItem::Ignored)));
        assert_eq!(glance.classification, full.classification);
        assert_eq!((glance_asked, full_asked), (0, 0));
    }

    // ---- inside ignored directories (audit A F1) ---------------------------------

    /// A merged, quiet worktree whose `.gitignore` holds `patterns`: ready to remove until
    /// something is put inside them.
    fn merged_ignoring(fx: &Fx, patterns: &str) -> (PathBuf, PathBuf) {
        let (main, wt) = fx.merged();
        fx.commit_file(&wt, ".gitignore", patterns);
        fx.git(&main, &["merge", "-q", "--no-ff", "-m", "merge2", "feat"]);
        (main, wt)
    }

    /// A repository at `dir` with one commit that exists nowhere else.
    fn nested_repository(fx: &Fx, dir: &Path) {
        fs::create_dir_all(dir).unwrap();
        fx.git(dir, &["init", "-q", "-b", "main"]);
        fs::write(dir.join("only-here.txt"), "unpushed work\n").unwrap();
        fx.git(dir, &["add", "-A"]);
        fx.git(dir, &["commit", "-q", "-m", "unpushed"]);
    }

    fn held(p: &Preview) -> Vec<(PathBuf, Held)> {
        p.at_risk
            .ignored_held
            .iter()
            .map(|h| (h.path.clone(), h.held))
            .collect()
    }

    /// The preview refuses with the ignored-data reason, and a confirmation made while the
    /// worktree was still ready is refused at removal: nothing is deleted.
    fn assert_held_back(fx: &Fx, main: &Path, wt: &Path, confirm: &Confirmation) -> Preview {
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(main, wt);
        let preview = r.preview(&rq).unwrap();
        assert!(
            preview
                .classification
                .reasons
                .contains(&Reason::LocalData(LocalItem::Ignored)),
            "{preview:?}"
        );
        assert!(!preview.removable());
        assert_ne!(preview.classification.group, Group::ReadyToRemove);
        let out = r.remove(&rq, confirm);
        assert!(
            not_ready(&out)
                .reasons
                .contains(&Reason::LocalData(LocalItem::Ignored)),
            "{out:?}"
        );
        assert!(wt.exists() && fx.registered(main, wt));
        preview
    }

    #[test]
    fn a_repository_inside_an_ignored_directory_holds_removal_back() {
        let fx = Fx::new();
        let (main, wt) = merged_ignoring(&fx, "vendor/\n");
        let clk = clock();
        let confirm = ready_confirmation(&fx.remover(&clk), &req(&main, &wt));
        nested_repository(&fx, &wt.join("vendor/dep"));

        let preview = assert_held_back(&fx, &main, &wt, &confirm);
        assert_eq!(
            held(&preview),
            [(PathBuf::from("vendor/dep"), Held::Repository)]
        );
        assert_eq!(
            preview.at_risk.ignored_held[0].to_string(),
            "vendor/dep: another repository or worktree; its commits would be deleted"
        );
        assert!(wt.join("vendor/dep/.git").is_dir());
        assert!(wt.join("vendor/dep/only-here.txt").exists());
    }

    #[test]
    fn another_worktree_inside_an_ignored_directory_holds_removal_back() {
        let fx = Fx::new();
        let (main, wt) = merged_ignoring(&fx, ".worktrees/\n");
        let clk = clock();
        let confirm = ready_confirmation(&fx.remover(&clk), &req(&main, &wt));
        let inner = wt.join(".worktrees/other");
        fx.git(
            &main,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "other",
                inner.to_str().unwrap(),
            ],
        );
        fs::write(inner.join("README"), "unsaved edit\n").unwrap();

        let preview = assert_held_back(&fx, &main, &wt, &confirm);
        assert_eq!(
            held(&preview),
            [(PathBuf::from(".worktrees/other"), Held::Repository)]
        );
        assert_eq!(
            fs::read_to_string(inner.join("README")).unwrap(),
            "unsaved edit\n"
        );
    }

    #[test]
    fn a_secret_inside_an_ignored_directory_holds_removal_back() {
        let fx = Fx::new();
        let (main, wt) = merged_ignoring(&fx, "local/\n");
        let clk = clock();
        let confirm = ready_confirmation(&fx.remover(&clk), &req(&main, &wt));
        fs::create_dir_all(wt.join("local/conf")).unwrap();
        fs::write(wt.join("local/conf/.env"), "TOKEN=1\n").unwrap();
        fs::write(wt.join("local/notes.txt"), "x\n").unwrap();

        let preview = assert_held_back(&fx, &main, &wt, &confirm);
        assert_eq!(
            held(&preview),
            [(PathBuf::from("local/conf/.env"), Held::LooksLikeSecret)]
        );
        assert!(wt.join("local/conf/.env").exists());
    }

    #[test]
    fn every_secret_looking_name_holds_removal_back_at_the_top_and_inside_a_folder() {
        // The owner's list (#538, #569). Each name once as a top-level ignored file and
        // once inside an ignored folder.
        for name in [
            ".env",
            ".env.local",
            "server.pem",
            "tls.key",
            "id_rsa",
            "id_rsa.pub",
            "id_ed25519",
            "id_ed25519.pub",
        ] {
            let fx = Fx::new();
            let (main, wt) = merged_ignoring(&fx, &format!("/{name}\nlocal/\n"));
            let clk = clock();
            let confirm = ready_confirmation(&fx.remover(&clk), &req(&main, &wt));
            fs::create_dir_all(wt.join("local")).unwrap();
            fs::write(wt.join(name), "SECRET=1\n").unwrap();
            fs::write(wt.join("local").join(name), "SECRET=1\n").unwrap();

            let preview = assert_held_back(&fx, &main, &wt, &confirm);
            let mut want = vec![
                (PathBuf::from(name), Held::LooksLikeSecret),
                (Path::new("local").join(name), Held::LooksLikeSecret),
            ];
            want.sort();
            assert_eq!(held(&preview), want, "{name}");
            assert!(wt.join(name).exists() && wt.join("local").join(name).exists());
        }
    }

    #[test]
    fn an_ordinary_ignored_name_does_not_look_like_a_secret() {
        let fx = Fx::new();
        let (main, wt) = merged_ignoring(&fx, "/notes.txt\nlocal/\n");
        fs::create_dir_all(wt.join("local")).unwrap();
        fs::write(wt.join("notes.txt"), "x\n").unwrap();
        fs::write(wt.join("local/notes.txt"), "x\n").unwrap();
        let clk = clock();
        let preview = fx.remover(&clk).preview(&req(&main, &wt)).unwrap();
        assert!(held(&preview).is_empty(), "{:?}", held(&preview));
        assert_eq!(preview.classification.group, Group::ReadyToRemove);
    }

    #[test]
    fn an_ignored_directory_larger_than_the_walk_is_not_checked_and_holds_back() {
        let fx = Fx::new();
        let (main, wt) = merged_ignoring(&fx, "build/\n");
        fs::create_dir_all(wt.join("build/deep")).unwrap();
        for i in 0..6 {
            fs::write(wt.join(format!("build/deep/f{i}")), "o\n").unwrap();
        }
        let clk = clock();
        let rq = req(&main, &wt);
        // Within the budget: ordinary output, nothing holds it back.
        assert!(held(
            &fx.remover(&clk)
                .with_ignored_walk_budget(7)
                .preview(&rq)
                .unwrap()
        )
        .is_empty());

        // One entry past the budget: not checked, so held back, named at the ignored entry.
        let small = fx.remover(&clk).with_ignored_walk_budget(6);
        let confirm = ready_confirmation(&fx.remover(&clk), &rq);
        let preview = small.preview(&rq).unwrap();
        assert_eq!(held(&preview), [(PathBuf::from("build/"), Held::TooLarge)]);
        assert!(!preview.removable());
        assert!(not_ready(&small.remove(&rq, &confirm))
            .reasons
            .contains(&Reason::LocalData(LocalItem::Ignored)));
        assert!(wt.join("build/deep/f0").exists() && fx.registered(&main, &wt));
    }

    #[test]
    fn an_unreadable_directory_inside_an_ignored_one_holds_removal_back() {
        use std::os::unix::fs::PermissionsExt;
        let fx = Fx::new();
        let (main, wt) = merged_ignoring(&fx, "cache/\n");
        let clk = clock();
        let confirm = ready_confirmation(&fx.remover(&clk), &req(&main, &wt));
        let locked = wt.join("cache/locked");
        fs::create_dir_all(&locked).unwrap();
        fs::write(locked.join("f"), "x").unwrap();
        // Can be entered but not listed.
        let unlisted = wt.join("cache/unlisted");
        fs::create_dir_all(&unlisted).unwrap();
        fs::write(unlisted.join("g"), "x").unwrap();
        // Git lists `cache/` only when it can see a file in it.
        fs::write(wt.join("cache/index"), "x").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        fs::set_permissions(&unlisted, fs::Permissions::from_mode(0o311)).unwrap();

        let preview = assert_held_back(&fx, &main, &wt, &confirm);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&unlisted, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            held(&preview),
            [
                (PathBuf::from("cache/locked"), Held::Unreadable),
                (PathBuf::from("cache/unlisted"), Held::Unreadable),
            ]
        );
        assert!(locked.join("f").exists() && unlisted.join("g").exists());
    }

    #[test]
    fn a_link_out_of_the_worktree_inside_an_ignored_directory_holds_removal_back() {
        let fx = Fx::new();
        let (main, wt) = merged_ignoring(&fx, "local/\n");
        let clk = clock();
        let confirm = ready_confirmation(&fx.remover(&clk), &req(&main, &wt));
        let outside = fx.root.join("elsewhere");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("data"), "kept\n").unwrap();
        fs::create_dir_all(wt.join("local")).unwrap();
        std::os::unix::fs::symlink(&outside, wt.join("local/out")).unwrap();
        // A link that stays inside the worktree, and one to nothing, hold nothing back.
        std::os::unix::fs::symlink("../README", wt.join("local/in")).unwrap();
        std::os::unix::fs::symlink("gone", wt.join("local/dangling")).unwrap();

        let preview = assert_held_back(&fx, &main, &wt, &confirm);
        assert_eq!(
            held(&preview),
            [(PathBuf::from("local/out"), Held::LinkOutside)]
        );
        assert!(outside.join("data").exists());
    }

    #[test]
    fn regenerated_tool_output_is_not_walked_and_removal_goes_ahead() {
        let fx = Fx::new();
        let (main, wt) = merged_ignoring(&fx, "node_modules/\ntarget/\n.build/\n.venv/\nbuild/\n");
        // Package trees ship key-looking and env-looking files, and some keep a `.git`.
        let pkg = wt.join("node_modules/some-pkg");
        fs::create_dir_all(pkg.join(".git")).unwrap();
        fs::write(pkg.join("test.pem"), "fixture\n").unwrap();
        fs::write(pkg.join(".env.example"), "A=\n").unwrap();
        fs::create_dir_all(wt.join("target/debug")).unwrap();
        fs::write(wt.join("target/debug/server.key"), "fixture\n").unwrap();
        fs::create_dir_all(wt.join(".build/checkouts/dep/.git")).unwrap();
        fs::write(wt.join(".build/checkouts/dep/.git/HEAD"), "ref: x\n").unwrap();
        fs::write(wt.join(".build/debug.yaml"), "x\n").unwrap();
        fs::create_dir_all(wt.join(".venv/lib/certifi")).unwrap();
        fs::write(wt.join(".venv/pyvenv.cfg"), "home = /usr/bin\n").unwrap();
        fs::write(wt.join(".venv/lib/certifi/cacert.pem"), "bundle\n").unwrap();
        // Ordinary ignored output is walked and holds nothing.
        fs::create_dir_all(wt.join("build/out")).unwrap();
        fs::write(wt.join("build/out/app.js"), "x\n").unwrap();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);

        let preview = r.preview(&rq).unwrap();
        assert!(held(&preview).is_empty(), "{:?}", held(&preview));
        assert_eq!(preview.classification.group, Group::ReadyToRemove);
        assert_eq!(preview.at_risk.ignored.total, 5);
        assert!(matches!(confirm_and_remove(&r, &rq), Outcome::Removed(_)));
        assert!(!wt.exists() && !fx.registered(&main, &wt));
    }

    /// #573 D27: a `CACHEDIR.TAG` or `pyvenv.cfg` that is a folder, not a file, does not mark
    /// the folder as regenerated tool output: it is walked, and a key-looking file in it
    /// holds the removal.
    #[test]
    fn a_marker_name_that_is_a_folder_does_not_mark_tool_output() {
        for marker in ["CACHEDIR.TAG", "pyvenv.cfg"] {
            let fx = Fx::new();
            let (main, wt) = merged_ignoring(&fx, "out/\n");
            fs::create_dir_all(wt.join("out").join(marker)).unwrap();
            fs::write(wt.join("out/server.key"), "fixture\n").unwrap();
            let clk = clock();
            let r = fx.remover(&clk);
            let preview = r.preview(&req(&main, &wt)).unwrap();
            assert!(!held(&preview).is_empty(), "{marker}: {preview:?}");
            assert!(wt.join("out/server.key").exists());
        }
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
        assert!(fx.registered(&main, &wt));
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
        assert!(wt.join("late.txt").exists() && fx.registered(&main, &wt));
    }

    // ---- the service stops mid-removal (issue #1014) ---------------------------

    #[test]
    fn held_removal_child() {
        let Some((sb, git)) = crate::testsupport::held_removal_child() else {
            return;
        };
        let (main, wt) = (sb.root.join("main-repo"), sb.root.join("wt-feat"));
        let fx = Fx(sb);
        let clk = clock();
        let r = fx.remover(&clk).with_git_program(&git);
        let _ = confirm_and_remove(&r, &req(&main, &wt));
    }

    #[test]
    fn a_group_kill_does_not_cut_off_a_running_removal() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        stop_group_during_removal(&fx, "remove::tests::held_removal_child");
        assert!(!wt.exists() && !fx.registered(&main, &wt));
        assert_eq!(removals_run(&fx), 1);
        // Nobody was left to close the journal; `doctor` reads this as a finished removal.
        let open = open_removals(&main.join(".git")).open;
        assert_eq!(open.len(), 1, "{open:?}");
        assert_eq!(open[0].path.as_deref(), Some(wt.as_path()));
        assert_eq!(
            observe(Some(fx.registered(&main, &wt)), folder_present(&wt)),
            Observed::Gone
        );
    }

    // ---- the removal journal (issue #373) --------------------------------------

    /// `(op id, step, state)` of every line in the repository's removal journal.
    fn removal_journal(repo: &Path) -> Vec<(String, String, String)> {
        let path = repo.join(".git/tadpole/removals.log");
        match fs::read_to_string(path) {
            Ok(text) => text
                .lines()
                .map(|l| {
                    let f: Vec<&str> = l.split('\t').collect();
                    assert_eq!(f.len(), 3, "journal line {l:?}");
                    (f[0].to_owned(), f[1].to_owned(), f[2].to_owned())
                })
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    #[test]
    fn a_removal_is_journaled_as_intent_then_done() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        let r = fx.remover(&clk);
        let out = confirm_and_remove(&r, &req(&main, &wt));
        assert!(matches!(out, Outcome::Removed(_)), "{out:?}");

        let lines = removal_journal(&main);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[0].0, lines[1].0, "one operation id: {lines:?}");
        assert_eq!(
            (lines[0].1.as_str(), lines[0].2.as_str()),
            ("remove", "intent")
        );
        assert_eq!(
            (lines[1].1.as_str(), lines[1].2.as_str()),
            ("remove", "done")
        );
    }

    #[test]
    fn a_refused_removal_writes_no_journal() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let confirm = ready_confirmation(&r, &rq);
        fs::write(wt.join("late.txt"), "arrived after the preview\n").unwrap();
        assert!(!matches!(r.remove(&rq, &confirm), Outcome::Removed(_)));
        assert!(wt.exists() && fx.registered(&main, &wt));
        assert!(removal_journal(&main).is_empty());
    }

    #[test]
    fn nothing_is_removed_when_the_journal_cannot_be_written() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let confirm = ready_confirmation(&r, &rq);
        // A directory where the journal file should be: it cannot be opened for appending.
        fs::create_dir_all(main.join(".git/tadpole/removals.log")).unwrap();

        // Issue #531 F8: Git never ran, so this is not a Git failure.
        match r.remove(&rq, &confirm) {
            Outcome::NotJournaled { detail } => {
                assert!(detail.contains("nothing was removed"), "{detail}")
            }
            other => panic!("expected NotJournaled, got {other:?}"),
        }
        assert!(wt.exists() && fx.registered(&main, &wt));
    }

    /// Issue #528: a read-only folder inside an ignored one. Plain Git deletes what it can,
    /// unregisters the worktree, and exits non-zero; the folder stays with some files in it.
    #[test]
    fn git_stopping_part_way_is_partly_removed_not_refused_and_the_intent_stays_open() {
        use std::os::unix::fs::PermissionsExt;
        let fx = Fx::new();
        let (main, wt) = merged_ignoring(&fx, "cache/\n");
        let ro = wt.join("cache/ro");
        fs::create_dir_all(&ro).unwrap();
        fs::write(ro.join("f"), "x").unwrap();
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
        let clk = clock();
        let r = fx.remover(&clk);
        let out = confirm_and_remove(&r, &req(&main, &wt));
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o755)).unwrap();

        // Plain Git's own answer: the registration is gone, the folder is not.
        assert!(!fx.registered(&main, &wt));
        assert!(ro.join("f").exists());
        assert_eq!(
            out,
            Outcome::PartlyRemoved {
                detail: match &out {
                    Outcome::PartlyRemoved { detail, .. } => detail.clone(),
                    other => panic!("expected a partial removal, got {other:?}"),
                },
                still_registered: false,
                folder_left: true,
            }
        );
        // Neither `done` (removed) nor `undone` (nothing removed): the Intent stays open,
        // so `tadpole doctor` keeps saying so while the folder is there.
        let states: Vec<String> = removal_journal(&main).into_iter().map(|l| l.2).collect();
        assert_eq!(states, ["intent"]);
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
        assert!(wt.join("target/out").exists() && fx.registered(&main, &wt));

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
        assert!(!fx.registered(&main, &wt));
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

    // ---- clean and settled: unreadable processes do not block (single removal only) ---

    use std::sync::Mutex;
    use tadpole_core::clone::idle::UnknownReason;

    /// What the strict policy and the lenient one answer, and every call made.
    struct Probe {
        strict: Idle,
        lenient: Idle,
        calls: Mutex<Vec<(Duration, IdlePolicy)>>,
    }

    impl Probe {
        fn new(strict: Idle, lenient: Idle) -> Self {
            Self {
                strict,
                lenient,
                calls: Mutex::default(),
            }
        }

        /// A stock Mac: root-owned processes cannot be described, nothing else is using it.
        fn unreadable_only() -> Self {
            Self::new(Idle::Unknown(UnknownReason::Permission), Idle::Yes)
        }

        fn answer(&self, settle: Duration, policy: IdlePolicy) -> Idle {
            self.calls.lock().unwrap().push((settle, policy));
            match policy {
                IdlePolicy::Strict => self.strict,
                IdlePolicy::IgnoreUnreadableOtherUid
                | IdlePolicy::IgnoreUnreadableOtherUidOrSystem => self.lenient,
            }
        }

        fn policies(&self) -> Vec<IdlePolicy> {
            self.calls.lock().unwrap().iter().map(|c| c.1).collect()
        }
    }

    /// A clean worktree on a new branch that is not merged and was active a minute ago:
    /// not ready by any cleanup rule.
    fn fresh(fx: &Fx) -> (PathBuf, PathBuf) {
        let main = fx.repo("main-repo");
        let wt = fx.linked(&main, "wt-fresh", "fresh");
        (main, wt)
    }

    fn recent<'a>(repo: &'a Path, wt: &'a Path) -> Request<'a> {
        Request {
            repo_dir: repo,
            worktree: wt,
            last_activity: Some(T0 - 60),
        }
    }

    fn exception<'a>(fx: &Fx, clk: &'a ManualClock, probe: &'a Probe) -> Remover<'a> {
        Remover::scrubbed(fx.home(), clk)
            .with_clean_settled_exception()
            .with_idle_probe(move |_, settle, policy| probe.answer(settle, policy))
    }

    #[test]
    fn clean_settled_worktree_with_only_unreadable_processes_is_removable_after_confirmation() {
        let fx = Fx::new();
        let (main, wt) = fresh(&fx);
        let clk = clock();
        let probe = Probe::unreadable_only();
        let r = exception(&fx, &clk, &probe);
        let rq = recent(&main, &wt);

        let preview = r.preview(&rq).unwrap();
        // Not ready by the cleanup rules (recent activity, never advanced), yet removable.
        assert_ne!(preview.classification.group, Group::ReadyToRemove);
        assert!(preview.clean_settled && preview.removable(), "{preview:?}");
        assert!(
            wt.exists() && fx.registered(&main, &wt),
            "preview is read-only"
        );

        let confirm = Confirmation::from_preview(&preview).expect("confirmable");
        let out = r.remove(&rq, &confirm);
        assert!(matches!(out, Outcome::Removed(_)), "{out:?}");
        assert!(!wt.exists() && !fx.registered(&main, &wt));
        assert_eq!(
            fx.git(&main, &["rev-parse", "--verify", "refs/heads/fresh"]),
            fx.git(&main, &["rev-parse", "main"]),
            "the branch is kept"
        );
        // The settle was handed to both probes, and the lenient one asked only after strict
        // could not answer.
        let calls = probe.calls.lock().unwrap().clone();
        assert!(calls.iter().all(|c| c.0 == DEFAULT_SETTLE), "{calls:?}");
        assert_eq!(
            probe.policies()[..2],
            [
                IdlePolicy::Strict,
                IdlePolicy::IgnoreUnreadableOtherUidOrSystem
            ]
        );
    }

    #[test]
    fn without_the_exception_the_same_worktree_is_refused() {
        // Bulk cleanup builds its Remover this way: nothing changes for it.
        let fx = Fx::new();
        let (main, wt) = fresh(&fx);
        let clk = clock();
        let probe = Probe::unreadable_only();
        let r = Remover::scrubbed(fx.home(), &clk)
            .with_idle_probe(|_, settle, policy| probe.answer(settle, policy));
        let rq = recent(&main, &wt);
        let preview = r.preview(&rq).unwrap();
        assert!(!preview.clean_settled && !preview.removable());
        assert!(Confirmation::from_preview(&preview).is_none());
        assert_eq!(probe.policies(), [IdlePolicy::Strict], "no lenient look");
        // A confirmation forged from an exception remover is refused too.
        let probe2 = Probe::unreadable_only();
        let forged =
            Confirmation::from_preview(&exception(&fx, &clk, &probe2).preview(&rq).unwrap())
                .unwrap();
        assert!(matches!(
            r.remove(&rq, &forged),
            Outcome::Refused(Refused::NotReady(_))
        ));
        assert!(wt.exists() && fx.registered(&main, &wt));
    }

    #[test]
    fn a_readable_holder_still_blocks() {
        let fx = Fx::new();
        let (main, wt) = fresh(&fx);
        let clk = clock();
        let rq = recent(&main, &wt);
        for lenient in [
            Idle::No(Busy::Cwd { pid: 7 }),
            Idle::No(Busy::OpenFile { pid: 7 }),
            Idle::No(Busy::RecentChange),
        ] {
            let probe = Probe::new(Idle::Unknown(UnknownReason::Permission), lenient);
            let r = exception(&fx, &clk, &probe);
            let preview = r.preview(&rq).unwrap();
            assert!(!preview.removable(), "{lenient:?}");
            assert!(Confirmation::from_preview(&preview).is_none());
        }
        // Strict already saw a holder: refused, and the lenient policy is not consulted.
        let probe = Probe::new(Idle::No(Busy::Cwd { pid: 7 }), Idle::Yes);
        let r = exception(&fx, &clk, &probe);
        assert!(!r.preview(&rq).unwrap().removable());
        assert_eq!(probe.policies(), [IdlePolicy::Strict]);
        assert!(wt.exists() && fx.registered(&main, &wt));
    }

    #[test]
    fn normal_removal_never_uses_the_relaxed_policy_for_a_worktree_with_work_in_it() {
        // Force removal asks the relaxed idle question (owner decision Q35, 2026-12-10,
        // issue #540); normal removal and cleanup must not. A dirty worktree on a stock
        // Mac stays refused by the strict answer, with and without the clean-settled
        // exception, and the relaxed policy is never even asked.
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        fs::write(wt.join("scratch.txt"), "not saved anywhere\n").unwrap();
        let clk = clock();
        let rq = req(&main, &wt);
        let plain_probe = Probe::unreadable_only();
        let plain = Remover::scrubbed(fx.home(), &clk)
            .with_idle_probe(|_, settle, policy| plain_probe.answer(settle, policy));
        let preview = plain.preview(&rq).unwrap();
        assert!(
            !preview.removable() && !preview.clean_settled,
            "{preview:?}"
        );
        assert!(Confirmation::from_preview(&preview).is_none());
        assert_eq!(plain_probe.policies(), [IdlePolicy::Strict]);

        let probe = Probe::unreadable_only();
        let preview = exception(&fx, &clk, &probe).preview(&rq).unwrap();
        assert!(
            !preview.removable() && !preview.clean_settled,
            "{preview:?}"
        );
        assert!(wt.join("scratch.txt").exists() && fx.registered(&main, &wt));
    }

    #[test]
    fn a_same_user_or_other_failure_still_blocks() {
        // The lenient policy answers Unknown for a refused process of the caller's own
        // uid and for any non-permission failure; the exception honors that.
        let fx = Fx::new();
        let (main, wt) = fresh(&fx);
        let clk = clock();
        let rq = recent(&main, &wt);
        for why in [UnknownReason::Permission, UnknownReason::Other] {
            let probe = Probe::new(Idle::Unknown(UnknownReason::Permission), Idle::Unknown(why));
            assert!(!exception(&fx, &clk, &probe)
                .preview(&rq)
                .unwrap()
                .removable());
        }
        let probe = Probe::new(Idle::Unknown(UnknownReason::Other), Idle::Yes);
        assert!(!exception(&fx, &clk, &probe)
            .preview(&rq)
            .unwrap()
            .removable());
        assert_eq!(probe.policies(), [IdlePolicy::Strict]);
    }

    #[test]
    fn dirty_or_unsafe_worktrees_keep_the_strict_behaviour() {
        let fx = Fx::new();
        let (main, wt) = fresh(&fx);
        let clk = clock();
        let rq = recent(&main, &wt);
        let probe = Probe::unreadable_only();
        let r = exception(&fx, &clk, &probe);
        assert!(
            r.preview(&rq).unwrap().removable(),
            "premise: clean is removable"
        );

        // Untracked file.
        fs::write(wt.join("notes.txt"), "mine\n").unwrap();
        assert!(!r.preview(&rq).unwrap().removable());
        fs::remove_file(wt.join("notes.txt")).unwrap();
        // Unstaged change to a tracked file.
        fs::write(wt.join("README"), "changed\n").unwrap();
        assert!(!r.preview(&rq).unwrap().removable());
        // Staged change.
        fx.git(&wt, &["add", "README"]);
        assert!(!r.preview(&rq).unwrap().removable());
        fx.git(&wt, &["reset", "-q", "--hard"]);
        assert!(r.preview(&rq).unwrap().removable());

        // A detached HEAD: its commits may be on no branch.
        fx.commit_file(&wt, "x.txt", "x\n");
        fx.git(&wt, &["checkout", "-q", "--detach"]);
        let p = r.preview(&rq).unwrap();
        assert!(p.at_risk.detached_head.is_some() && !p.removable());
        fx.git(&wt, &["checkout", "-q", "fresh"]);
        assert!(r.preview(&rq).unwrap().removable());

        // A lock, the main checkout.
        fx.git(&main, &["worktree", "lock", wt.to_str().unwrap()]);
        assert!(!r.preview(&rq).unwrap().removable());
        fx.git(&main, &["worktree", "unlock", wt.to_str().unwrap()]);
        assert!(!r.preview(&recent(&main, &main)).unwrap().removable());
        assert!(wt.join("x.txt").exists() && fx.registered(&main, &wt));
    }

    /// Audit A F4 (M1): each of these drops out of the "clean" list in
    /// [`Remover::clean_and_settled`] without any other test noticing.
    #[test]
    fn ignored_data_submodules_and_unfinished_operations_are_not_clean() {
        let fx = Fx::new();
        let (main, wt) = fresh(&fx);
        fx.commit_file(&wt, ".gitignore", ".env\nvendor/\n");
        let clk = clock();
        let rq = recent(&main, &wt);
        let probe = Probe::unreadable_only();
        let r = exception(&fx, &clk, &probe);
        let premise = r.preview(&rq).unwrap();
        assert!(
            premise.clean_settled && premise.removable(),
            "premise: clean is removable: {premise:?}"
        );
        assert_ne!(premise.classification.group, Group::ReadyToRemove);

        // A secret-looking ignored file.
        fs::write(wt.join(".env"), "TOKEN=1\n").unwrap();
        let p = r.preview(&rq).unwrap();
        assert!(!p.clean_settled && !p.removable(), "{p:?}");
        fs::remove_file(wt.join(".env")).unwrap();
        // A repository inside an ignored directory (audit A F1).
        nested_repository(&fx, &wt.join("vendor/dep"));
        let p = r.preview(&rq).unwrap();
        assert!(!p.clean_settled && !p.removable(), "{p:?}");
        let confirm = Confirmation::from_preview(&premise).unwrap();
        assert!(matches!(
            r.remove(&rq, &confirm),
            Outcome::Refused(Refused::NotReady(_))
        ));
        assert!(wt.join("vendor/dep/only-here.txt").exists() && fx.registered(&main, &wt));
        fs::remove_dir_all(wt.join("vendor")).unwrap();
        assert!(r.preview(&rq).unwrap().removable());

        // A submodule (`.gitmodules` committed, so nothing is untracked).
        fx.commit_file(
            &wt,
            ".gitmodules",
            "[submodule \"x\"]\n\tpath = x\n\turl = ./x\n",
        );
        let p = r.preview(&rq).unwrap();
        assert!(!p.clean_settled && !p.removable(), "{p:?}");
        fx.git(&wt, &["rm", "-q", ".gitmodules"]);
        fx.git(&wt, &["commit", "-q", "-m", "no submodules"]);
        assert!(r.preview(&rq).unwrap().removable());

        // An unfinished merge: only the state file, the index is clean.
        let merge_head = fx.git(&wt, &["rev-parse", "--git-path", "MERGE_HEAD"]);
        let merge_head = wt.join(merge_head);
        let head = fx.git(&wt, &["rev-parse", "HEAD"]);
        fs::write(&merge_head, format!("{head}\n")).unwrap();
        let p = r.preview(&rq).unwrap();
        assert!(!p.clean_settled && !p.removable(), "{p:?}");
        fs::remove_file(&merge_head).unwrap();
        assert!(r.preview(&rq).unwrap().removable());
        assert!(fx.registered(&main, &wt));
    }

    #[test]
    fn dirt_after_the_preview_refuses_and_a_moved_head_withdraws() {
        let fx = Fx::new();
        let (main, wt) = fresh(&fx);
        let clk = clock();
        let rq = recent(&main, &wt);
        let probe = Probe::unreadable_only();
        let r = exception(&fx, &clk, &probe);
        let confirm = Confirmation::from_preview(&r.preview(&rq).unwrap()).unwrap();

        fs::write(wt.join("late.txt"), "new\n").unwrap();
        let out = r.remove(&rq, &confirm);
        assert!(
            matches!(out, Outcome::Refused(Refused::NotReady(_))),
            "{out:?}"
        );
        assert!(wt.join("late.txt").exists() && fx.registered(&main, &wt));
        fs::remove_file(wt.join("late.txt")).unwrap();

        fx.commit_file(&wt, "more.txt", "more\n");
        assert_eq!(
            r.remove(&rq, &confirm),
            Outcome::Withdrawn(vec![Changed::Head])
        );
        assert!(wt.join("more.txt").exists() && fx.registered(&main, &wt));
    }

    // ---- #573: fingerprints, policies, truthful results and the ignored walk ----

    /// #573 D01: a different branch at the same commit is a different worktree to remove,
    /// so the confirmed preview no longer applies (invariant 10).
    #[test]
    fn a_branch_switch_at_the_same_commit_withdraws_the_removal() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let confirm = ready_confirmation(&r, &rq);
        // Same commit, same clean tree, a different checked-out branch.
        fx.git(&wt, &["branch", "-m", "feat-renamed"]);
        assert_eq!(
            r.remove(&rq, &confirm),
            Outcome::Withdrawn(vec![Changed::Branch])
        );
        assert!(wt.join("feature.txt").exists() && fx.registered(&main, &wt));
    }

    /// #573 D18: the second, relaxed idle question belongs to the clean-settled exception's
    /// "strict policy" case only. A caller already running a relaxed policy must not have it
    /// asked again behind the strict answer it never used.
    #[test]
    fn the_second_relaxed_idle_look_is_strict_policy_only() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        let rq = req(&main, &wt);
        let calls = Mutex::new(Vec::new());
        let r = Remover::scrubbed(fx.home(), &clk)
            .with_settings(Settings {
                idle_policy: IdlePolicy::IgnoreUnreadableOtherUid,
                lenient_idle_when_ready: true,
                ..Settings::default()
            })
            .with_idle_probe(|_, settle, policy| {
                calls.lock().unwrap().push((settle, policy));
                if policy == IdlePolicy::IgnoreUnreadableOtherUidOrSystem {
                    Idle::Yes
                } else {
                    Idle::Unknown(UnknownReason::Permission)
                }
            });
        let preview = r.preview(&rq).unwrap();
        assert!(!preview.removable(), "{preview:?}");
        assert_eq!(
            calls
                .lock()
                .unwrap()
                .iter()
                .map(|c| c.1)
                .collect::<Vec<_>>(),
            [IdlePolicy::IgnoreUnreadableOtherUid]
        );
    }

    /// #573 D23: plain Git is the oracle, not the exit status. A Git that exits zero while
    /// still listing the worktree has removed nothing and must not be reported as removed.
    #[test]
    fn git_exiting_zero_without_removing_is_not_reported_removed() {
        let fx = Fx::new();
        let (main, wt) = fx.merged();
        let clk = clock();
        let git = fx.git_wrapper("*\" worktree remove \"*) exit 0;;");
        let r = fx.remover(&clk).with_git_program(&git);
        let rq = req(&main, &wt);
        let confirm = ready_confirmation(&r, &rq);
        match r.remove(&rq, &confirm) {
            Outcome::Failed {
                detail,
                still_registered,
            } => {
                assert!(detail.contains("still lists"), "{detail}");
                assert_eq!(still_registered, Some(true));
            }
            other => panic!("expected Failed, got {other:?}"),
        }
        assert!(wt.join("feature.txt").exists() && fx.registered(&main, &wt));
    }

    /// A walk over `wt` with one ignored entry and the stock budget.
    fn walk(wt: &Path, entry: &str) -> Vec<IgnoredHold> {
        review_ignored(wt, &[PathBuf::from(entry)], IGNORED_WALK_BUDGET)
    }

    /// #573 D24: a link that cannot be resolved (permission denied on its target) is not
    /// known to stay inside, so it counts as outside and holds the removal.
    #[test]
    fn a_link_that_cannot_be_resolved_counts_as_outside() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let wt = dir.path().join("wt");
        fs::create_dir_all(wt.join("local")).unwrap();
        let secret = dir.path().join("secret");
        fs::create_dir_all(&secret).unwrap();
        fs::write(secret.join("target"), "kept\n").unwrap();
        fs::set_permissions(&secret, fs::Permissions::from_mode(0o000)).unwrap();
        std::os::unix::fs::symlink(secret.join("target"), wt.join("local/via-secret")).unwrap();
        let held = walk(&wt, "local/via-secret");
        fs::set_permissions(&secret, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            held,
            [IgnoredHold {
                path: PathBuf::from("local/via-secret"),
                held: Held::LinkOutside,
            }]
        );
    }

    /// #573 D25: an ignored entry whose own metadata cannot be read is not checked, so it
    /// is held (tenet 3: unknown is never yes).
    #[test]
    fn an_ignored_entry_that_cannot_be_read_is_held() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let wt = dir.path().join("wt");
        let cache = wt.join("cache");
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("f"), "x").unwrap();
        // Git can name the entry through the readable directory, but its metadata needs
        // search permission, which is gone.
        fs::set_permissions(&cache, fs::Permissions::from_mode(0o400)).unwrap();
        let held = walk(&wt, "cache/f");
        fs::set_permissions(&cache, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            held,
            [IgnoredHold {
                path: PathBuf::from("cache/f"),
                held: Held::Unreadable,
            }]
        );
    }

    /// #573 D26: an ignored folder whose `.git` probe cannot be read is not checked, so the
    /// folder is held rather than assumed to hold no repository.
    #[test]
    fn an_unreadable_git_probe_in_an_ignored_folder_is_held() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let wt = dir.path().join("wt");
        let nested = wt.join("cache/nested");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("HEAD"), "ref: x\n").unwrap();
        // A directory that can be seen but not searched: `nested/.git` cannot be probed.
        fs::set_permissions(&nested, fs::Permissions::from_mode(0o400)).unwrap();
        let held = walk(&wt, "cache");
        fs::set_permissions(&nested, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            held,
            [IgnoredHold {
                path: PathBuf::from("cache/nested"),
                held: Held::Unreadable,
            }]
        );
    }

    /// `git status` is clean for a repository made over tracked files, and says nothing about
    /// one without a checkout inside an ignored folder. Plain Git deletes both.
    #[test]
    fn a_repository_no_listing_shows_holds_the_removal() {
        type Setup = fn(&Fx, &Path) -> &'static str;
        let cases: [Setup; 2] = [
            |fx, wt| {
                fx.git(&wt.join("vendor"), &["init", "-q", "-b", "main"]);
                fx.commit_file(&wt.join("vendor"), "README", "both have it\n");
                "vendor"
            },
            |fx, wt| {
                fx.git(wt, &["init", "-q", "--bare", "cache/backup.git"]);
                "cache/backup.git"
            },
        ];
        for setup in cases {
            let fx = Fx::new();
            let (main, wt) = fx.merged();
            fs::create_dir(wt.join("vendor")).unwrap();
            fx.commit_file(&wt, "vendor/README", "both have it\n");
            fx.commit_file(&wt, ".gitignore", "cache/\n");
            fx.git(&main, &["merge", "-q", "--no-ff", "-m", "merge", "feat"]);
            let clk = clock();
            let r = fx.remover(&clk);
            let rq = req(&main, &wt);
            let confirm = ready_confirmation(&r, &rq);
            let at = setup(&fx, &wt);
            let preview = r.preview(&rq).unwrap();
            let want = IgnoredHold {
                path: at.into(),
                held: Held::Repository,
            };
            assert_eq!(preview.at_risk.ignored_held, [want]);
            assert!(!preview.removable());
            let out = r.remove(&rq, &confirm);
            assert!(matches!(out, Outcome::Refused(_)), "{out:?}");
            assert!(wt.join(at).exists());
        }
    }
}
