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
//!    refuses; a worktree that differs from what was shown withdraws. It then journals the
//!    removal and, after the journal's flushes, checks the file contents one last time (an
//!    edit made while the journal was written withdraws it; issue #531 F6). Only then does
//!    it run `git worktree remove --force`.
//!
//! # Hard blocks (never overridden by force)
//!
//! The main checkout, a locked worktree (Git would need a second `--force`; this module
//! never gives one), anything using the directory now (a process, a change inside the
//! settle period), a missing or unreadable directory, and any check that could not run
//! (so what would be lost cannot be shown). The match in [`blocks`] lists every
//! [`Reason`] so a new one cannot be added without a decision here.
//!
//! # The idle check is the relaxed one (owner decision Q35, 2026-12-10, issue #540)
//!
//! Force asks the idle question with [`FORCE_IDLE_POLICY`]
//! ([`IdlePolicy::IgnoreUnreadableOtherUidOrSystem`], the same allow-list single removal's
//! clean-and-settled exception and bulk cleanup use), in the review and again in the
//! recheck. The strict policy answers "unknown" on a stock Mac (system agents of the
//! caller's own uid refuse the libproc query), which is a hard block, so force never
//! removed anything there. Nothing else is loosened: a process that can be described with
//! its working directory or an open file inside, and a change inside the settle period,
//! still block ([`Reason::InUse`]); an unreadable process of the caller's own uid outside
//! the system allow-list, or any other failure, is still unknown and still blocks. The
//! policy is set here, not by the caller's [`Settings`], and only this module uses it:
//! [`crate::remove::Remover`] without the clean-and-settled exception (normal removal of a
//! worktree with work in it, bulk cleanup) keeps the strict policy.
//!
//! What force does override is the evidence that something is worth keeping: local data,
//! unmerged or unproven history, and recorded activity inside the inactivity period. Each
//! is shown as a [`Risk`] before the user types anything.
//!
//! # Known limits
//!
//! - "Activity unknown" is a hard block ([`blocks`]). The service records no activity time
//!   (#370), so for a worktree edited within the inactivity period the engine reads the
//!   worktree's own file times and, when they are recent, answers unknown on purpose. Force
//!   therefore does not remove a recently edited worktree. Whether it should is an open
//!   owner decision (Gate 5 record, run 7).
//! - Confirmation is bound to everything on disk (`LocalState`): each file's content or its
//!   size, times and inode, so any write to any file withdraws it, one that changed nothing too.
//! - Listings are capped by the preview ([`remove::Listing::shown`]); totals are exact. Repositories
//!   are searched for in the whole worktree ([`Scan`]), except in regenerated tool output that
//!   Git ignores (`remove::is_regenerated`). An edit to a file marked `assume-unchanged` before
//!   the review is not shown, as `git status` does not show it.
//! - Time of check to time of use, as in `remove.rs`: a process can start, or an edit can
//!   land, between the last content check and the Git call. That check runs after the
//!   journal's flushes, so the window is only the time it takes and the time to the Git call.
//! - The branch is never touched. A detached HEAD's commit is reported
//!   ([`ForceRemoved::detached_commit`]) so it can be kept with `git branch`; it stays
//!   in the object database until Git prunes it (the worktree's own reflog is deleted with it).

use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tadpole_core::classify::activity::Clock;
use tadpole_core::classify::groups::Reason;
use tadpole_core::clone::backend::git_dir_of;
use tadpole_core::clone::idle::{Idle, IdlePolicy};
use tadpole_core::clone::removals::folder_present;
use tadpole_core::git::Git;
use tadpole_core::types::CommitId;

use crate::removal_journal::{After, Entry};
use crate::remove::{self, Held, Preview, Remover, Request, Settings};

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
    /// Files in the folders of submodules that are not checked out. Git lists none of them.
    InAbsentSubmodules(Vec<PathBuf>),
    /// Git repositories inside the worktree, wherever they are, bare ones and submodules too.
    /// Their commits and branches are deleted with them. Relative to the worktree, or absolute
    /// for the repository of a submodule that is not checked out there (it is in Git's own
    /// directory for the worktree).
    NestedRepositories(Vec<PathBuf>),
    /// Ignored files (build output, caches, local config) are deleted.
    Ignored {
        total: usize,
    },
    /// Some ignored names look like credentials (`.env`, keys). They are deleted.
    IgnoredLooksLikeSecrets,
    /// Ignored paths that could not be checked for a repository or a secret: too large,
    /// unreadable, or a link out of the worktree (`remove::Held`). They are deleted unseen.
    IgnoredNotChecked(Vec<PathBuf>),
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

/// A digest of everything force would delete: what Git says differs from HEAD, the index, the
/// content of every untracked file, and the size, times and inode of every file on disk
/// ([`Scan`]). The listings alone are not enough: Git shows nothing of what is in a submodule's
/// folder, in a repository over tracked files, or in a file it was told not to look at (#1057).
/// A confirmation is tied to it, because `--force` removes Git's own dirty-state guard.
///
/// Limit: a 64-bit digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LocalState(u64);

/// What force would do, for the screen. Read-only; made by [`ForceRemover::review`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForceReview {
    preview: Preview,
    /// Everything that will be lost, named. Never empty: when no specific risk applies,
    /// [`Risk::NotProvenSafe`] says normal removal still refused.
    pub risks: Vec<Risk>,
    /// The text the user must type to confirm: the worktree's full path.
    pub phrase: String,
    /// What the files held when this was made. See [`LocalState`].
    local: LocalState,
}

impl ForceReview {
    /// The listings of what removal deletes (capped lists, exact totals).
    #[cfg(test)] // Not used outside tests.
    pub fn preview(&self) -> &Preview {
        &self.preview
    }

    /// The branch is left in place by force removal.
    #[cfg(test)] // Not used outside tests.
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
    local: LocalState,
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
            local: review.local,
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
    /// The content of the worktree's files could not be read, so a later change could not
    /// be detected. Force never runs blind.
    StateUnreadable(String),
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
    /// A file's content differs from what was reviewed (an edit that adds no path).
    LocalContent,
}

/// The idle policy of every force review and recheck. See the module docs.
pub const FORCE_IDLE_POLICY: IdlePolicy = IdlePolicy::IgnoreUnreadableOtherUidOrSystem;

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
    /// The removal could not be journaled first, so Git was never called and nothing was
    /// changed (issue #531 F8); see [`remove::Outcome::NotJournaled`].
    NotJournaled {
        detail: String,
    },
    /// Git did not remove it, or its answer could not be checked.
    Failed {
        detail: String,
        still_registered: Option<bool>,
    },
    /// Git began removing and stopped part-way (issue #528); see
    /// [`remove::Outcome::PartlyRemoved`]. The journal's `Intent` stays open.
    PartlyRemoved {
        detail: String,
        still_registered: bool,
        folder_left: bool,
    },
}

/// The force-removal engine. Wraps a [`Remover`] for reading; owns the one forced call.
pub struct ForceRemover<'a> {
    remover: Remover<'a>,
    git: Git,
    /// See [`SCAN_BUDGET`].
    scan_budget: usize,
    /// Replaces the journal's directory flush. For tests that act while it runs.
    #[cfg(test)]
    journal_flush: Option<Box<JournalFlush<'a>>>,
}

/// A replacement for the journal's directory flush, for tests.
#[cfg(test)]
type JournalFlush<'a> = dyn Fn(&Path) -> std::io::Result<()> + 'a;

impl<'a> ForceRemover<'a> {
    /// Git with the caller's environment minus repository-selecting variables.
    pub fn inherit(clock: &'a dyn Clock) -> Self {
        Self {
            remover: Remover::inherit(clock).with_settings(relaxed(Settings::default())),
            git: Git::new(),
            scan_budget: SCAN_BUDGET,
            #[cfg(test)]
            journal_flush: None,
        }
    }

    /// Git with a scrubbed environment: no global or system config, `HOME=home`.
    pub fn scrubbed(home: impl Into<PathBuf>, clock: &'a dyn Clock) -> Self {
        let home = home.into();
        Self {
            remover: Remover::scrubbed(home.clone(), clock)
                .with_settings(relaxed(Settings::default())),
            git: Git::new().scrubbed(home),
            scan_budget: SCAN_BUDGET,
            #[cfg(test)]
            journal_flush: None,
        }
    }

    #[must_use]
    pub fn with_settings(mut self, settings: Settings) -> Self {
        // Force's idle policy is its own, whatever the caller's settings say.
        self.remover = self.remover.with_settings(relaxed(settings));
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

    /// See [`Remover::with_git_program`].
    #[cfg(test)]
    #[must_use]
    fn with_git_program(mut self, program: &Path) -> Self {
        self.remover = self.remover.with_git_program(program);
        self.git = self.git.program(program);
        self
    }

    /// Replaces the journal's directory flush with `flush`. It runs while the journal is
    /// written, after the recheck of the worktree and before the final content check.
    #[cfg(test)]
    #[must_use]
    fn with_journal_flush(mut self, flush: impl Fn(&Path) -> std::io::Result<()> + 'a) -> Self {
        self.journal_flush = Some(Box::new(flush));
        self
    }

    /// Writes the journal's `Intent` for removing `wt` (see [`Entry::begin`]).
    fn begin_journal(&self, repo_dir: &Path, wt: &Path) -> Result<Entry, String> {
        #[cfg(test)]
        if let Some(flush) = &self.journal_flush {
            return Entry::begin_with(&self.git, repo_dir, "force-remove", wt, flush);
        }
        Entry::begin(&self.git, repo_dir, "force-remove", wt)
    }

    /// See [`Remover::with_ignored_walk_budget`].
    #[cfg(test)]
    #[must_use]
    fn with_ignored_walk_budget(mut self, budget: usize) -> Self {
        self.remover = self.remover.with_ignored_walk_budget(budget);
        self
    }

    /// What force would delete, and what the user must type. Read-only.
    pub fn review(&self, req: &Request<'_>) -> Result<ForceReview, Refused> {
        let preview = self.read(req)?;
        if preview.removable() {
            return Err(Refused::NotNeeded);
        }
        let contents = self
            .contents(&preview.path)
            .map_err(Refused::StateUnreadable)?;
        Ok(ForceReview {
            local: contents.state,
            risks: risks_of(&preview, contents),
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
        // Journal before acting (tenet 3): no line on disk, no removal.
        let entry = match self.begin_journal(req.repo_dir, &now.path) {
            Ok(entry) => entry,
            Err(detail) => return Outcome::NotJournaled { detail },
        };
        // Last read before the forced call, after the journal's flushes (issue #531 F6):
        // `--force` turns off Git's own dirty check, so the files must still hold what was
        // reviewed right up to the call. An edit made while the journal was written is seen
        // here. Git was not called: the line is closed `undone`.
        match self.contents(&now.path) {
            Ok(contents) if contents.state == confirm.local => {}
            Ok(_) => {
                entry.not_attempted();
                return Outcome::Withdrawn(vec![Changed::LocalContent]);
            }
            Err(e) => {
                entry.not_attempted();
                return Outcome::Refused(Refused::StateUnreadable(e));
            }
        }
        let git_result = self.git_force_remove(req.repo_dir, &now.path);
        // Plain Git is the oracle: believe the listing and the disk, not the exit code.
        let registered = self.remover.is_registered(req.repo_dir, &now.path);
        let after = entry.settle(
            git_result.as_ref().err().map(String::as_str),
            registered,
            folder_present(&now.path),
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
                    detail: result
                        .err()
                        .unwrap_or_else(|| remove::partly_detail(folder_left)),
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
                }
            }
            (Ok(()), After::Unknown) => {
                return Outcome::Failed {
                    detail:
                        "Git reported success but the worktree list or its folder could not be read"
                            .into(),
                    still_registered: registered,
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

    /// What the worktree holds now. `Err` when Git or the disk would not say.
    fn contents(&self, wt: &Path) -> Result<Contents, String> {
        let mut h = DefaultHasher::new();
        let diff = self.git_output(
            wt,
            // `diff-index`, not `diff`: it prints the same patch and never refreshes the
            // index, which `git diff` rewrites (even with `--no-optional-locks`, Git 2.50.1)
            // when a file's stat data is stale. A new index time reads as recent activity
            // to the next look, so a review that wrote it made the recheck refuse
            // (Gate 5 rehearsal, issue #540).
            &[
                "diff-index",
                "-p",
                "--binary",
                "--no-ext-diff",
                "--no-textconv",
                "HEAD",
            ],
        )?;
        diff.hash(&mut h);
        // The patch is of the files. A version that is only staged is in the index alone.
        let index = self.index(wt)?;
        index.hash(&mut h);
        let others = ["ls-files", "--others", "--exclude-standard", "--directory"];
        let untracked = self.git_output(wt, &[&others[..], &["-z"]].concat())?;
        for entry in entries(&untracked) {
            hash_file(&wt.join(OsStr::from_bytes(entry)), &mut h)?;
        }
        let ignored = self.git_output(wt, &[&others[..], &["--ignored", "-z"]].concat())?;

        let mut scan = Scan {
            h,
            budget: self.scan_budget,
            ignored: entries(&ignored)
                .map(|e| PathBuf::from(OsStr::from_bytes(e)))
                .collect(),
            repositories: Vec::new(),
        };
        scan.folder(wt, Path::new(""), false, true)?;
        let modules = git_dir_of(wt)
            .ok_or("could not find the worktree's Git directory")?
            .join("modules");
        scan.folder(&modules, Path::new(""), false, false)?;

        let mut repositories = scan.repositories;
        let mut unlisted = Vec::new();
        self.absent_submodules(wt, Path::new(""), &index, &repositories, &mut unlisted)?;
        let checked_out: Vec<PathBuf> = repositories
            .iter()
            .filter_map(|r| fs::canonicalize(git_dir_of(&wt.join(r))?).ok())
            .collect();
        stored_submodules(&modules, &checked_out, &mut repositories)
            .map_err(|e| format!("could not look for submodules: {e}"))?;
        repositories.sort();
        Ok(Contents {
            state: LocalState(scan.h.finish()),
            repositories,
            unlisted,
        })
    }

    fn index(&self, checkout: &Path) -> Result<Vec<u8>, String> {
        self.git_output(checkout, &["ls-files", "--stage", "-z"])
    }

    /// Adds the folders of submodules in `at`, a folder of `wt` with this `index`, that are not
    /// checked out and still hold something. The same for the submodules inside the ones that are.
    fn absent_submodules(
        &self,
        wt: &Path,
        at: &Path,
        index: &[u8],
        repositories: &[PathBuf],
        found: &mut Vec<PathBuf>,
    ) -> Result<(), String> {
        for entry in entries(index).filter(|e| e.starts_with(b"160000 ")) {
            let Some(tab) = entry.iter().position(|b| *b == b'\t') else {
                continue;
            };
            let name = at.join(OsStr::from_bytes(&entry[tab + 1..]));
            let dir = wt.join(&name);
            if repositories.contains(&name) {
                let index = self.index(&dir)?;
                self.absent_submodules(wt, &name, &index, repositories, found)?;
            // The scan has read it, so an error only says it is not a folder any more.
            } else if fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir())
                && fs::read_dir(&dir).is_ok_and(|mut d| d.next().is_some())
                && !found.contains(&name)
            {
                found.push(name);
            }
        }
        Ok(())
    }

    /// Stdout of a read-only Git command run in `cwd`, with `--no-optional-locks` so it
    /// does not refresh the index where Git honours that.
    fn git_output(&self, cwd: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
        let out = self
            .remover
            .git_command(cwd)
            .arg("--no-optional-locks")
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("could not run Git: {e}"))?;
        if out.status.success() {
            Ok(out.stdout)
        } else {
            let text = String::from_utf8_lossy(&out.stderr);
            Err(text.trim().chars().take(DETAIL_MAX).collect())
        }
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
    /// two: a locked worktree is a hard block before this is reached. Its own process group,
    /// as the plain removal has (issue #1014).
    fn git_force_remove(&self, repo_dir: &Path, path: &Path) -> Result<(), String> {
        let out = self
            .remover
            .forced_git_command(repo_dir)
            .args(force_args(path))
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
}

/// `settings` with force's idle policy: [`FORCE_IDLE_POLICY`].
fn relaxed(settings: Settings) -> Settings {
    Settings {
        idle_policy: FORCE_IDLE_POLICY,
        ..settings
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

fn risks_of(preview: &Preview, contents: Contents) -> Vec<Risk> {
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
    if !contents.unlisted.is_empty() {
        risks.push(Risk::InAbsentSubmodules(contents.unlisted));
    }
    let held = |which: &[Held]| -> Vec<PathBuf> {
        at.ignored_held
            .iter()
            .filter(|h| which.contains(&h.held))
            .map(|h| h.path.clone())
            .collect()
    };
    if !contents.repositories.is_empty() {
        risks.push(Risk::NestedRepositories(contents.repositories));
    }
    if at.ignored.total > 0 {
        risks.push(Risk::Ignored {
            total: at.ignored.total,
        });
    }
    if !held(&[Held::LooksLikeSecret]).is_empty() {
        risks.push(Risk::IgnoredLooksLikeSecrets);
    }
    let unchecked = held(&[Held::TooLarge, Held::Unreadable, Held::LinkOutside]);
    if !unchecked.is_empty() {
        risks.push(Risk::IgnoredNotChecked(unchecked));
    }
    let reasons = &preview.classification.reasons;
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

/// The NUL-separated names of a `-z` listing.
fn entries(listing: &[u8]) -> impl Iterator<Item = &[u8]> {
    listing.split(|b| *b == 0).filter(|e| !e.is_empty())
}

/// Hashes the content of `path` if it is a file. The rest is the [`Scan`]'s.
fn hash_file(path: &Path, h: &mut DefaultHasher) -> Result<(), String> {
    let unread = |e: io::Error| format!("could not read {}: {e}", path.display());
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => {}
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(unread(e)),
        _ => return Ok(()),
    }
    let mut file = fs::File::open(path).map_err(unread)?;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(unread)?;
        if n == 0 {
            return Ok(());
        }
        buf[..n].hash(h);
    }
}

/// What a worktree holds, as the disk has it.
struct Contents {
    state: LocalState,
    /// Every repository in it, as in [`Risk::NestedRepositories`]. Sorted.
    repositories: Vec<PathBuf>,
    /// See [`Risk::InAbsentSubmodules`].
    unlisted: Vec<PathBuf>,
}

/// Most files and folders read in one worktree. Past it force refuses: what was not read could
/// have changed. Far above a large package tree [inferred], and there to end a look at all.
const SCAN_BUDGET: usize = 2_000_000;

/// Reads the names and metadata of everything below a folder. Links are not followed.
struct Scan {
    h: DefaultHasher,
    budget: usize,
    /// The entries Git ignores in the worktree, as it lists them.
    ignored: HashSet<PathBuf>,
    /// The repositories found, relative to the folder the scan began at.
    repositories: Vec<PathBuf>,
}

impl Scan {
    /// Reads `rel`, a folder below `root`. `ignored`: Git ignores it. `name`: add the
    /// repositories at and below it to [`Scan::repositories`].
    fn folder(&mut self, root: &Path, rel: &Path, ignored: bool, name: bool) -> Result<(), String> {
        let dir = root.join(rel);
        let unread = |e: io::Error| format!("could not read {}: {e}", dir.display());
        let mut children = match fs::read_dir(&dir) {
            // It went after it was listed, or there are no `modules`.
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            children => children
                .and_then(Iterator::collect::<io::Result<Vec<_>>>)
                .map_err(unread)?,
        };
        children.sort_by_key(fs::DirEntry::file_name);
        let bare = remove::is_bare_repository(&dir).map_err(unread)?;
        let below_top = !rel.as_os_str().is_empty();
        if name && below_top && (bare || children.iter().any(|c| c.file_name() == ".git")) {
            self.repositories.push(rel.to_path_buf());
        }
        for child in children {
            self.budget = self
                .budget
                .checked_sub(1)
                .ok_or_else(|| format!("{} holds too many files to check", root.display()))?;
            let file_name = child.file_name();
            file_name.hash(&mut self.h);
            let meta = match child.metadata() {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                meta => meta.map_err(unread)?,
            };
            if !meta.is_dir() {
                // The change time moves with every write and cannot be set back.
                let times = (
                    meta.mtime(),
                    meta.mtime_nsec(),
                    meta.ctime(),
                    meta.ctime_nsec(),
                );
                (meta.mode(), meta.len(), meta.ino(), times).hash(&mut self.h);
                continue;
            }
            let rel = rel.join(&file_name);
            let ignored = ignored || self.ignored.contains(&rel);
            let name = name
                && !bare
                && file_name != ".git"
                && !(ignored && remove::is_regenerated(&root.join(&rel)));
            self.folder(root, &rel, ignored, name)?;
        }
        // Ends the folder, so that a file cannot move out of it unseen.
        0u8.hash(&mut self.h);
        Ok(())
    }
}

/// Adds the path of every repository below `dir`, a `modules` directory of Git's, that is not
/// one of `checked_out` (canonical). The names there say nothing about where one is checked out:
/// a submodule keeps its name when it moves, and another may take its folder. A name may hold
/// slashes, and a submodule keeps its own submodules in a `modules` directory of its own.
fn stored_submodules(
    dir: &Path,
    checked_out: &[PathBuf],
    found: &mut Vec<PathBuf>,
) -> io::Result<()> {
    let children = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        children => children?,
    };
    for child in children {
        let child = child?;
        if !child.file_type()?.is_dir() {
            continue;
        }
        let path = child.path();
        if fs::symlink_metadata(path.join("HEAD")).is_err() {
            stored_submodules(&path, checked_out, found)?;
            continue;
        }
        stored_submodules(&path.join("modules"), checked_out, found)?;
        if !checked_out.contains(&fs::canonicalize(&path)?) {
            found.push(path);
        }
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    //! Every repository and worktree lives in a temp directory; Git runs with an empty HOME
    //! and no global or system config. Refusals come first: each asserts the directory and
    //! its contents are still there afterwards.

    use super::*;
    use crate::testsupport::{removals_run, stop_group_during_removal, Sandbox};
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tadpole_core::classify::activity::ManualClock;
    use tadpole_core::clone::idle::Busy;

    const T0: i64 = 1_800_000_000;
    const DAY: i64 = 86_400;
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

    fn typed(review: &ForceReview) -> ForceConfirmation {
        ForceConfirmation::new(review, &review.phrase).unwrap()
    }

    fn blocked(r: Result<ForceReview, Refused>) -> Vec<Reason> {
        match r {
            Err(Refused::Blocked(reasons)) => reasons,
            other => panic!("expected a hard block, got {other:?}"),
        }
    }

    // ---- #1057: `--force` deletes a submodule's repository, commits and all -------------------

    /// Adds a submodule at `at` and makes a commit in it that exists nowhere else. The worktree
    /// commits the result, so its own `git status` is clean.
    fn submodule_with_own_commit(fx: &Fx, wt: &Path, at: &str) {
        let lib = fx.repo(&format!("lib-{}", at.replace('/', "-")));
        let lib = lib.to_str().unwrap();
        let allow = ["-c", "protocol.file.allow=always"];
        fx.git(
            wt,
            &[&allow[..], &["submodule", "add", "-q", lib, at]].concat(),
        );
        fx.commit_file(&wt.join(at), "only-here.txt", "unpushed\n");
        fx.git(wt, &["add", "-A"]);
        fx.git(wt, &["commit", "-q", "-m", "use the submodule"]);
        assert_eq!(fx.git(wt, &["status", "--porcelain"]), "");
    }

    /// Leaves the submodule `dep` as in a worktree that never checked it out: an empty folder.
    fn uninitialise(fx: &Fx, wt: &Path) {
        fx.git(wt, &["submodule", "--quiet", "deinit", "-f", "dep"]);
        let admin = fx.git(wt, &["rev-parse", "--absolute-git-dir"]);
        fs::remove_dir_all(Path::new(&admin).join("modules")).unwrap();
    }

    /// A repository at `at` with a commit that exists nowhere else.
    fn own_repository(fx: &Fx, at: &Path) {
        fs::create_dir_all(at).unwrap();
        fx.git(at, &["init", "-q", "-b", "main"]);
        fx.commit_file(at, "only-here.txt", "unpushed\n");
    }

    /// `at` holds ordinary files of the checkout `root`, and is a repository of its own too.
    fn repository_over_tracked_files(fx: &Fx, root: &Path, at: &str) {
        fs::create_dir(root.join(at)).unwrap();
        fx.commit_file(root, &format!("{at}/README"), "both have it\n");
        fx.git(&root.join(at), &["init", "-q", "-b", "main"]);
        fx.commit_file(&root.join(at), "README", "both have it\n");
    }

    fn named_repositories(review: &ForceReview) -> Vec<PathBuf> {
        review
            .risks
            .iter()
            .filter_map(|r| match r {
                Risk::NestedRepositories(paths) => Some(paths.clone()),
                _ => None,
            })
            .flatten()
            .collect()
    }

    #[test]
    fn a_submodule_repository_is_named_however_it_got_there() {
        let clk = clock();
        type Setup = fn(&Fx, &Path) -> Vec<PathBuf>;
        let cases: [(&str, Setup); 14] = [
            ("a clean submodule", |fx, wt| {
                submodule_with_own_commit(fx, wt, "libs/dep");
                vec!["libs/dep".into()]
            }),
            ("one inside another", |fx, wt| {
                submodule_with_own_commit(fx, wt, "dep");
                submodule_with_own_commit(fx, &wt.join("dep"), "inner");
                fx.git(wt, &["commit", "-qam", "inner"]);
                vec!["dep".into(), "dep/inner".into()]
            }),
            // Git keeps the repository when the submodule goes from the branch.
            ("removed from the branch", |fx, wt| {
                submodule_with_own_commit(fx, wt, "dep");
                fx.git(wt, &["rm", "-qf", "dep", ".gitmodules"]);
                fx.git(wt, &["commit", "-q", "-m", "drop it"]);
                let admin = fx.git(wt, &["rev-parse", "--absolute-git-dir"]);
                vec![Path::new(&admin).join("modules/dep")]
            }),
            // The repository keeps the name of the first folder.
            ("moved to another folder", |fx, wt| {
                submodule_with_own_commit(fx, wt, "dep");
                fs::create_dir(wt.join("third")).unwrap();
                fx.git(wt, &["mv", "dep", "third/dep"]);
                fx.git(wt, &["commit", "-qm", "move it"]);
                vec!["third/dep".into()]
            }),
            // The folder is the new one's: the old one must not be taken for it.
            ("replaced by another at the same path", |fx, wt| {
                submodule_with_own_commit(fx, wt, "dep");
                fx.git(wt, &["rm", "-qf", "dep", ".gitmodules"]);
                fx.git(wt, &["commit", "-q", "-m", "drop it"]);
                let new = fx.repo("new-lib");
                let mut add = vec!["-c", "protocol.file.allow=always", "submodule", "add", "-q"];
                add.extend(["--name", "new", new.to_str().unwrap(), "dep"]);
                fx.git(wt, &add);
                fx.git(wt, &["commit", "-qm", "another"]);
                let admin = fx.git(wt, &["rev-parse", "--absolute-git-dir"]);
                vec!["dep".into(), Path::new(&admin).join("modules/dep")]
            }),
            ("a clone added inside a submodule", |fx, wt| {
                submodule_with_own_commit(fx, wt, "dep");
                let inner = wt.join("dep/inner");
                fs::create_dir(&inner).unwrap();
                fx.git(&inner, &["init", "-q", "-b", "main"]);
                fx.commit_file(&inner, "only-here.txt", "unpushed\n");
                fx.git(&wt.join("dep"), &["add", "inner"]);
                fx.git(&wt.join("dep"), &["commit", "-qm", "inner"]);
                fx.git(wt, &["commit", "-qam", "inner"]);
                vec!["dep".into(), "dep/inner".into()]
            }),
            // `git add` of a clone made inside the worktree: no `.gitmodules`, and `.git` is
            // a folder in the worktree.
            ("an added clone", |fx, wt| {
                let dep = wt.join("vendor/dep");
                fs::create_dir_all(&dep).unwrap();
                fx.git(&dep, &["init", "-q", "-b", "main"]);
                fx.commit_file(&dep, "only-here.txt", "unpushed\n");
                fx.git(wt, &["add", "vendor/dep"]);
                fx.git(wt, &["commit", "-q", "-m", "vendor"]);
                vec!["vendor/dep".into()]
            }),
            // Never checked out here: there is no repository to lose.
            ("an uninitialised submodule", |fx, wt| {
                submodule_with_own_commit(fx, wt, "dep");
                uninitialise(fx, wt);
                vec![]
            }),
            // Git lists nothing below a submodule's folder, checked out or not.
            ("in the folder of one that is not checked out", |fx, wt| {
                submodule_with_own_commit(fx, wt, "dep");
                uninitialise(fx, wt);
                own_repository(fx, &wt.join("dep/other"));
                vec!["dep/other".into()]
            }),
            ("among a submodule's own files", |fx, wt| {
                submodule_with_own_commit(fx, wt, "dep");
                repository_over_tracked_files(fx, &wt.join("dep"), "other");
                fx.git(wt, &["commit", "-qam", "other"]);
                vec!["dep".into(), "dep/other".into()]
            }),
            ("among the worktree's own files", |fx, wt| {
                repository_over_tracked_files(fx, wt, "vendor");
                vec!["vendor".into()]
            }),
            ("two in one untracked folder", |fx, wt| {
                own_repository(fx, &wt.join("vendor/a"));
                own_repository(fx, &wt.join("vendor/b"));
                vec!["vendor/a".into(), "vendor/b".into()]
            }),
            ("a bare one", |fx, wt| {
                fx.git(wt, &["init", "-q", "--bare", "backup.git"]);
                vec!["backup.git".into()]
            }),
            // A tool made these again and again; naming them would hide the ones that matter.
            ("in regenerated tool output", |fx, wt| {
                fx.commit_file(wt, ".gitignore", ".build/\ncache/\n");
                own_repository(fx, &wt.join(".build/checkouts/x"));
                own_repository(fx, &wt.join("cache/x"));
                vec!["cache/x".into()]
            }),
        ];
        let mut wrong = Vec::new();
        for (what, setup) in cases {
            let fx = Fx::new();
            let (main, wt) = fx.unmerged();
            let mut want = setup(&fx, &wt);
            want.sort();
            let review = fx.remover(&clk).review(&req(&main, &wt)).unwrap();
            let mut named = named_repositories(&review);
            named.sort();
            if named != want {
                wrong.push(format!("{what}: {named:?}, not {want:?}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Stages a version of `file` that is nowhere else, then puts `body` back in the file.
    fn stage_only(fx: &Fx, checkout: &Path, file: &str, body: &str) {
        fs::write(checkout.join(file), "only in the index\n").unwrap();
        fx.git(checkout, &["add", file]);
        fs::write(checkout.join(file), body).unwrap();
    }

    /// Commits `.gitmodules` telling `git status` and `git diff` to hide changes in `dep`.
    fn hide_changes(fx: &Fx, wt: &Path, ignore: &str) {
        let set = ["config", "-f", ".gitmodules", "submodule.dep.ignore"];
        fx.git(wt, &[&set[..], &[ignore]].concat());
        fx.git(wt, &["commit", "-qam", "hide changes"]);
    }

    /// Work done in a submodule after the review was never shown, and the worktree's own
    /// `git status` misses most of it.
    #[test]
    fn any_change_in_a_submodule_after_the_review_withdraws_the_confirmation() {
        let clk = clock();
        type Act = fn(&Fx, &Path);
        let cases: [(&str, Act, Act); 12] = [
            // Git says `-dirty` both times.
            (
                "another edit",
                |_, wt| fs::write(wt.join("dep/only-here.txt"), "one\n").unwrap(),
                |_, wt| fs::write(wt.join("dep/only-here.txt"), "two\n").unwrap(),
            ),
            (
                "an edit that is hidden",
                |fx, wt| hide_changes(fx, wt, "dirty"),
                |_, wt| fs::write(wt.join("dep/only-here.txt"), "two\n").unwrap(),
            ),
            (
                "a commit that is hidden",
                |fx, wt| hide_changes(fx, wt, "all"),
                |fx, wt| fx.commit_file(&wt.join("dep"), "later.txt", "x\n"),
            ),
            (
                "a commit on another branch",
                |_, _| {},
                |fx, wt| {
                    let dep = wt.join("dep");
                    fx.git(&dep, &["checkout", "-q", "-b", "other"]);
                    fx.commit_file(&dep, "later.txt", "x\n");
                    fx.git(&dep, &["checkout", "-q", "-"]);
                },
            ),
            // Only the submodule's own log of HEAD still has it.
            (
                "a commit on no branch",
                |_, _| {},
                |fx, wt| {
                    let dep = wt.join("dep");
                    fx.git(&dep, &["checkout", "-q", "--detach"]);
                    fx.commit_file(&dep, "later.txt", "x\n");
                    fx.git(&dep, &["checkout", "-q", "main"]);
                },
            ),
            (
                "a commit in a repository that is not checked out",
                |fx, wt| {
                    fx.git(wt, &["rm", "-qf", "dep", ".gitmodules"]);
                    fx.git(wt, &["commit", "-qm", "drop it"]);
                },
                |fx, wt| {
                    let admin = fx.git(wt, &["rev-parse", "--absolute-git-dir"]);
                    let dep = Path::new(&admin).join("modules/dep");
                    let bare = ["--git-dir=.", "--work-tree=."];
                    let tree = ["commit-tree", "-m", "later", "HEAD^{tree}"];
                    let made = fx.git(&dep, &[&bare[..], &tree].concat());
                    let keep = ["update-ref", "refs/heads/later", &made];
                    fx.git(&dep, &[&bare[..], &keep].concat());
                },
            ),
            (
                "a submodule checked out for the first time",
                uninitialise,
                |fx, wt| {
                    let dep = wt.join("dep");
                    fx.git(&dep, &["init", "-q", "-b", "main"]);
                    fx.commit_file(&dep, "later.txt", "x\n");
                },
            ),
            (
                "a file in the folder of a submodule that is not checked out",
                |fx, wt| {
                    uninitialise(fx, wt);
                    fs::write(wt.join("dep/notes"), "one\n").unwrap();
                },
                |_, wt| fs::write(wt.join("dep/notes"), "two\n").unwrap(),
            ),
            // The file itself is as it was: only the index has the other version.
            (
                "a staged version of a submodule's file",
                |_, wt| fs::write(wt.join("dep/only-here.txt"), "reviewed\n").unwrap(),
                |fx, wt| stage_only(fx, &wt.join("dep"), "only-here.txt", "reviewed\n"),
            ),
            (
                "a staged version of the worktree's file",
                |_, wt| fs::write(wt.join("feature.txt"), "reviewed\n").unwrap(),
                |fx, wt| stage_only(fx, wt, "feature.txt", "reviewed\n"),
            ),
            (
                "an edit Git was told not to look for",
                |fx, wt| {
                    let hide = ["update-index", "--assume-unchanged", "only-here.txt"];
                    fx.git(&wt.join("dep"), &hide);
                },
                |_, wt| fs::write(wt.join("dep/only-here.txt"), "two\n").unwrap(),
            ),
            (
                "a branch in a repository among a submodule's own files",
                |fx, wt| {
                    repository_over_tracked_files(fx, &wt.join("dep"), "other");
                    fx.git(wt, &["commit", "-qam", "other"]);
                },
                |fx, wt| {
                    let other = wt.join("dep/other");
                    let made = fx.git(&other, &["commit-tree", "-m", "x", "HEAD^{tree}"]);
                    fx.git(&other, &["update-ref", "refs/heads/private", &made]);
                },
            ),
        ];
        let mut wrong = Vec::new();
        for (what, before, after) in cases {
            let fx = Fx::new();
            let (main, wt) = fx.unmerged();
            submodule_with_own_commit(&fx, &wt, "dep");
            before(&fx, &wt);
            let remover = fx.remover(&clk);
            let confirm = typed(&remover.review(&req(&main, &wt)).unwrap());
            after(&fx, &wt);
            let out = remover.force_remove(&req(&main, &wt), &confirm);
            if !matches!(out, Outcome::Withdrawn(_)) || !wt.is_dir() {
                wrong.push(format!("{what}: {out:?}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");

        // Nothing changed: what was confirmed goes.
        let fx = Fx::new();
        let (main, wt) = fx.unmerged();
        submodule_with_own_commit(&fx, &wt, "dep");
        fs::write(wt.join("dep/only-here.txt"), "one\n").unwrap();
        let remover = fx.remover(&clk);
        let confirm = typed(&remover.review(&req(&main, &wt)).unwrap());
        let out = remover.force_remove(&req(&main, &wt), &confirm);
        assert!(matches!(out, Outcome::Removed(_)), "{out:?}");
        assert!(!wt.exists());
    }

    /// A look that stops part-way has not seen what comes after.
    #[test]
    fn a_worktree_with_more_files_than_are_read_is_never_forced() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        let entries = fs::read_dir(&wt).unwrap().count();
        let mut r = fx.remover(&clk);
        r.scan_budget = entries;
        let confirm = typed(&r.review(&req(&main, &wt)).unwrap());
        r.scan_budget = entries - 1;
        let refused = r.review(&req(&main, &wt)).unwrap_err();
        assert!(
            matches!(refused, Refused::StateUnreadable(_)),
            "{refused:?}"
        );
        let out = r.force_remove(&req(&main, &wt), &confirm);
        assert_eq!(out, Outcome::Refused(refused));
        assert!(wt.join("scratch.txt").exists());
    }

    /// 50,000 is how many files below one entry the check used to read.
    #[test]
    fn a_commit_made_past_many_files_withdraws_the_confirmation() {
        let clk = clock();
        let fx = Fx::new();
        let (main, wt) = fx.unmerged();
        own_repository(&fx, &wt.join("build/z"));
        for i in 0..50_000 {
            fs::File::create(wt.join(format!("build/a{i}"))).unwrap();
        }
        let remover = fx.remover(&clk);
        let confirm = typed(&remover.review(&req(&main, &wt)).unwrap());
        fx.commit_file(&wt.join("build/z"), "later.txt", "x\n");
        let out = remover.force_remove(&req(&main, &wt), &confirm);
        assert!(matches!(out, Outcome::Withdrawn(_)), "{out:?}");
    }

    #[test]
    fn only_the_forced_call_uses_spawn_path() {
        let fx = Fx::new();
        let clk = clock();
        let remover = fx.remover(&clk);
        assert_eq!(
            remover.remover.forced_git_command(&fx.root).get_program(),
            remover.git.spawn_path().as_os_str()
        );
        assert_eq!(
            remover.remover.git_command(&fx.root).get_program(),
            remover.git.program_path().as_os_str()
        );

        let custom = fx.root.join("custom-git");
        let remover = remover.with_git_program(&custom);
        assert_eq!(
            remover.remover.forced_git_command(&fx.root).get_program(),
            custom.as_os_str()
        );
        assert_eq!(
            remover.remover.git_command(&fx.root).get_program(),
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

    /// #630: an edit made after the review, visible to plain Git's filter run only, still
    /// withdraws the confirmation.
    #[test]
    #[cfg(target_os = "macos")]
    fn an_edit_only_plain_git_sees_through_a_filter_withdraws_the_confirmation() {
        let fx = Fx::new();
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
        let sdk = fx.git(&wt, &["-c", "alias.e=!printf %s \"$SDKROOT\"", "e"]);
        assert!(!sdk.is_empty(), "plain Git sets SDKROOT on this host");
        fs::write(wt.join("config"), format!("name=demo\nSDKROOT={sdk}\n")).unwrap();
        fx.git(&wt, &["add", "config"]);
        write_sdk_line(&wt, &sdk, 'x', 1_000_000);

        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let review = r.review(&rq).unwrap();
        // #949: the review names the edit among what force would delete.
        assert_eq!(
            review.preview().at_risk.tracked_changes.shown,
            [PathBuf::from("config")]
        );
        write_sdk_line(&wt, &sdk, 'y', 2_000_000);

        let outcome = r.force_remove(&rq, &typed(&review));
        assert!(
            matches!(&outcome, Outcome::Withdrawn(c) if c == &[Changed::LocalContent]),
            "{outcome:?}"
        );
        assert!(wt.join("config").exists() && fx.registered(&main, &wt));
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
        // #573 F22: a prefix of the path (its folder, or the path cut short) is not the path.
        let parent = wt.parent().unwrap().to_str().unwrap();
        let cut = &review.phrase[..review.phrase.len() - 1];
        for prefix in [parent, cut] {
            assert_eq!(ForceConfirmation::new(&review, prefix), Err(NotConfirmed));
        }
        // Cancelling is not confirming: nothing was touched.
        assert!(wt.join("scratch.txt").exists() && fx.registered(&main, &wt));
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
        assert!(wt.join("scratch.txt").exists() && fx.registered(&main, &wt));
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
        let child = crate::test_child::TestChild::spawn(
            Command::new("/bin/sleep").arg("30").current_dir(&wt),
        );
        let result = r.review(&req(&main, &wt));
        drop(child);
        let reasons = blocked(result);
        assert!(reasons
            .iter()
            .any(|x| matches!(x, Reason::InUse(Busy::Cwd { .. }))));
        assert!(wt.join("scratch.txt").exists() && fx.registered(&main, &wt));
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
        assert!(wt.join("scratch.txt").exists() && fx.registered(&main, &wt));
    }

    #[test]
    fn an_unreadable_state_is_not_forced_through() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        // No idle answer: nothing shows the directory is not in use.
        let r = ForceRemover::scrubbed(fx.home(), &clk).with_idle_probe(|_, _, _| {
            Idle::Unknown(tadpole_core::clone::idle::UnknownReason::Permission)
        });
        let reasons = blocked(r.review(&req(&main, &wt)));
        assert!(reasons.iter().any(|x| matches!(x, Reason::IdleUnknown(_))));

        // A missing directory is a stale registration or an offline volume: never touched.
        let gone = fx.root.join("wt-gone");
        let gone_wt = fx.linked(&main, "wt-gone", "gone");
        fs::remove_dir_all(&gone).unwrap();
        let reasons = blocked(fx.remover(&clk).review(&req(&main, &gone_wt)));
        assert!(reasons.contains(&Reason::DirectoryMissing));
        assert!(fx.registered(&main, &gone_wt));
    }

    // ---- the relaxed idle policy (owner decision Q35, 2026-12-10, issue #540) -----------

    /// The idle detector of a stock Mac: the strict policy cannot describe some system
    /// processes (unknown); the relaxed one answers `relaxed`. Records every policy asked.
    struct StockMac {
        relaxed: std::sync::Mutex<Idle>,
        asked: std::sync::Mutex<Vec<IdlePolicy>>,
    }

    impl StockMac {
        fn new(relaxed: Idle) -> Self {
            Self {
                relaxed: std::sync::Mutex::new(relaxed),
                asked: std::sync::Mutex::default(),
            }
        }

        fn answer(&self, policy: IdlePolicy) -> Idle {
            self.asked.lock().unwrap().push(policy);
            match policy {
                IdlePolicy::Strict => {
                    Idle::Unknown(tadpole_core::clone::idle::UnknownReason::Permission)
                }
                IdlePolicy::IgnoreUnreadableOtherUid
                | IdlePolicy::IgnoreUnreadableOtherUidOrSystem => *self.relaxed.lock().unwrap(),
            }
        }

        fn set(&self, relaxed: Idle) {
            *self.relaxed.lock().unwrap() = relaxed;
        }

        /// Every question was the relaxed one, and at least one was asked.
        fn only_relaxed(&self) -> bool {
            let asked = self.asked.lock().unwrap();
            !asked.is_empty()
                && asked
                    .iter()
                    .all(|p| *p == IdlePolicy::IgnoreUnreadableOtherUidOrSystem)
        }
    }

    fn on_a_stock_mac<'a>(fx: &Fx, clk: &'a ManualClock, mac: &'a StockMac) -> ForceRemover<'a> {
        ForceRemover::scrubbed(fx.home(), clk).with_idle_probe(move |_, _, p| mac.answer(p))
    }

    #[test]
    fn force_removes_on_a_stock_mac_where_the_strict_idle_check_cannot_answer() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        let mac = StockMac::new(Idle::Yes);
        let r = on_a_stock_mac(&fx, &clk, &mac);
        let rq = req(&main, &wt);

        // The review lists the risks (it does not stop at an unknown idle answer).
        let review = r.review(&rq).unwrap();
        assert!(
            review
                .risks
                .iter()
                .any(|x| matches!(x, Risk::Untracked { total: 1 })),
            "{:?}",
            review.risks
        );
        // And the recheck, which asks again, removes after the exact typed path.
        let out = r.force_remove(&rq, &typed(&review));
        assert!(matches!(out, Outcome::Removed(_)), "{out:?}");
        assert!(!wt.exists() && !fx.registered(&main, &wt));
        assert!(
            mac.only_relaxed(),
            "force asked: {:?}",
            mac.asked.lock().unwrap()
        );
    }

    #[test]
    fn the_relaxed_policy_is_force_own_whatever_settings_the_caller_gives() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        let strict = || crate::remove::Settings {
            idle_policy: IdlePolicy::Strict,
            ..crate::remove::Settings::default()
        };
        // Settings before and after the probe: both orders.
        let mac = StockMac::new(Idle::Yes);
        let r = ForceRemover::scrubbed(fx.home(), &clk)
            .with_settings(strict())
            .with_idle_probe(|_, _, p| mac.answer(p));
        r.review(&req(&main, &wt)).unwrap();
        assert!(mac.only_relaxed());
        let mac = StockMac::new(Idle::Yes);
        let r = ForceRemover::scrubbed(fx.home(), &clk)
            .with_idle_probe(|_, _, p| mac.answer(p))
            .with_settings(strict());
        r.review(&req(&main, &wt)).unwrap();
        assert!(mac.only_relaxed());
        assert!(wt.exists(), "a review deletes nothing");
    }

    #[test]
    fn a_readable_process_inside_still_blocks_force_on_a_stock_mac() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        for held in [Busy::Cwd { pid: 7 }, Busy::OpenFile { pid: 7 }] {
            let mac = StockMac::new(Idle::No(held));
            let reasons = blocked(on_a_stock_mac(&fx, &clk, &mac).review(&req(&main, &wt)));
            assert!(reasons.contains(&Reason::InUse(held)), "{reasons:?}");
        }
        // A holder that appears after the review withdraws the removal: the recheck asks
        // the relaxed question again, and a process it can describe blocks.
        let mac = StockMac::new(Idle::Yes);
        let r = on_a_stock_mac(&fx, &clk, &mac);
        let rq = req(&main, &wt);
        let confirm = typed(&r.review(&rq).unwrap());
        mac.set(Idle::No(Busy::Cwd { pid: 7 }));
        match r.force_remove(&rq, &confirm) {
            Outcome::Refused(Refused::Blocked(reasons)) => {
                assert!(reasons.contains(&Reason::InUse(Busy::Cwd { pid: 7 })));
            }
            other => panic!("expected a block, got {other:?}"),
        }
        assert!(wt.join("scratch.txt").exists() && fx.registered(&main, &wt));
    }

    #[test]
    fn an_unreadable_process_the_relaxed_policy_does_not_ignore_still_blocks_force() {
        // A refused process of the caller's own uid outside the system allow-list, or any
        // other failure, is still unknown under the relaxed policy.
        use tadpole_core::clone::idle::UnknownReason;
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        for why in [UnknownReason::Permission, UnknownReason::Other] {
            let mac = StockMac::new(Idle::Unknown(why));
            let r = on_a_stock_mac(&fx, &clk, &mac);
            let reasons = blocked(r.review(&req(&main, &wt)));
            assert!(
                reasons.iter().any(|x| matches!(x, Reason::IdleUnknown(_))),
                "{reasons:?}"
            );
            // An answer that flips to unknown after the review refuses the recheck as well.
            let ok = StockMac::new(Idle::Yes);
            let rr = on_a_stock_mac(&fx, &clk, &ok);
            let confirm = typed(&rr.review(&req(&main, &wt)).unwrap());
            ok.set(Idle::Unknown(why));
            assert!(matches!(
                rr.force_remove(&req(&main, &wt), &confirm),
                Outcome::Refused(Refused::Blocked(_))
            ));
        }
        assert!(wt.join("scratch.txt").exists() && fx.registered(&main, &wt));
    }

    #[test]
    fn the_review_does_not_touch_the_worktrees_index() {
        // `git diff` refreshes and rewrites the index unless told not to, which gives the
        // index a new modification time. The engine reads that time as recent activity
        // (`ActivityUnknown`, a hard block), so a review that wrote it made the recheck of
        // the same worktree refuse (found by the Gate 5 rehearsal, issue #540). A review is
        // read-only.
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let index = PathBuf::from(
            fx.git(
                &wt,
                &["rev-parse", "--path-format=absolute", "--git-path", "index"],
            )
            .trim(),
        );
        // Make the index's stat data stale (a tracked file touched after `git add`) and
        // give the index an old time to compare against.
        let old = "202001010000";
        for f in [&wt.join("feature.txt"), &index] {
            let ok = Command::new("touch")
                .args(["-t", old])
                .arg(f)
                .status()
                .unwrap();
            assert!(ok.success());
        }
        let before = fs::metadata(&index).unwrap().modified().unwrap();
        let clk = clock();
        let mac = StockMac::new(Idle::Yes);
        let r = on_a_stock_mac(&fx, &clk, &mac);
        let review = r.review(&req(&main, &wt)).unwrap();
        assert_eq!(
            fs::metadata(&index).unwrap().modified().unwrap(),
            before,
            "the review rewrote the index"
        );
        // The same holds for the recheck that follows the confirmation.
        let out = r.force_remove(&req(&main, &wt), &typed(&review));
        assert!(matches!(out, Outcome::Removed(_)), "{out:?}");
    }

    #[test]
    fn every_hard_block_holds_on_its_own_and_review_evidence_does_not() {
        // Several hard blocks only ever arrive together in a real preview (no directory
        // means no idle check, no head, no local data), so each one is checked alone here:
        // dropping any of them from `blocks` must fail this test (#567).
        use tadpole_core::classify::activity::UnknownCause;
        use tadpole_core::classify::groups::{LocalItem, Protection};
        use tadpole_core::clone::idle::UnknownReason;
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        let base = fx
            .remover(&clk)
            .review(&req(&main, &wt))
            .unwrap()
            .preview()
            .clone();
        let alone = |reason: Reason| {
            let mut p = base.clone();
            p.classification.reasons = vec![reason];
            p.classification.protection = None;
            blocks(&p)
        };
        for hard in [
            Reason::MainCheckout,
            Reason::Locked,
            Reason::ProtectionUnknown(Protection::MainCheckout),
            Reason::ProtectionUnknown(Protection::Locked),
            Reason::InUse(Busy::RecentChange),
            Reason::DirectoryMissing,
            Reason::PresenceUnknown,
            Reason::IdleNotChecked,
            Reason::IdleUnknown(UnknownReason::Permission),
            Reason::ActivityUnknown(None),
            Reason::ActivityUnknown(Some(UnknownCause::NoRecord)),
            Reason::HeadNotObserved,
            Reason::LocalDataUnknown(LocalItem::Untracked),
            Reason::LocalDataUnknown(LocalItem::Conflicts),
        ] {
            assert_eq!(alone(hard.clone()), vec![hard.clone()], "{hard:?}");
        }
        for soft in [
            Reason::IdleChecked,
            Reason::MergeNotChecked,
            Reason::MergeNotConfirmed,
            Reason::IncludedInTarget,
            Reason::BranchAdvanced,
            Reason::NeverAdvanced,
            Reason::HistoryUnproven,
            Reason::LocalData(LocalItem::Untracked),
            Reason::LocalData(LocalItem::TrackedChanges),
        ] {
            assert_eq!(alone(soft.clone()), Vec::<Reason>::new(), "{soft:?}");
        }
    }

    #[test]
    fn a_worktree_with_no_activity_record_is_never_forced() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        let r = fx.remover(&clk);
        let confirm = typed(&r.review(&req(&main, &wt)).unwrap());
        // The registry has no time for it and nothing else is read: use is unknown.
        let unknown = Request {
            last_activity: None,
            ..req(&main, &wt)
        };
        let reasons = blocked(r.review(&unknown));
        assert!(
            reasons
                .iter()
                .any(|x| matches!(x, Reason::ActivityUnknown(_))),
            "{reasons:?}"
        );
        let out = r.force_remove(&unknown, &confirm);
        assert!(
            matches!(out, Outcome::Refused(Refused::Blocked(_))),
            "{out:?}"
        );
        assert!(wt.join("scratch.txt").exists() && fx.registered(&main, &wt));
    }

    #[test]
    fn local_data_that_cannot_be_checked_is_never_forced() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        let confirm = typed(&fx.remover(&clk).review(&req(&main, &wt)).unwrap());
        // The unfinished-operation probe fails: conflicts are unknown.
        let git = fx.git_wrapper("*\" --git-path \"*) exit 128;;");
        let r = fx.remover(&clk).with_git_program(&git);
        let reasons = blocked(r.review(&req(&main, &wt)));
        assert!(
            reasons.contains(&Reason::LocalDataUnknown(
                tadpole_core::classify::groups::LocalItem::Conflicts
            )),
            "{reasons:?}"
        );
        let out = r.force_remove(&req(&main, &wt), &confirm);
        assert!(
            matches!(out, Outcome::Refused(Refused::Blocked(_))),
            "{out:?}"
        );
        assert!(wt.join("scratch.txt").exists() && fx.registered(&main, &wt));
    }

    #[test]
    fn a_worktree_whose_git_link_is_gone_is_never_forced() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        // The folder is there but its `.git` file is not: it may not be the worktree Git
        // lists any more.
        fs::remove_file(wt.join(".git")).unwrap();
        let clk = clock();
        let reasons = blocked(fx.remover(&clk).review(&req(&main, &wt)));
        assert!(reasons.contains(&Reason::PresenceUnknown), "{reasons:?}");
        assert!(reasons.contains(&Reason::IdleNotChecked), "{reasons:?}");
        assert!(wt.join("scratch.txt").exists() && fx.registered(&main, &wt));
    }

    #[test]
    fn a_path_inside_untracked_data_that_cannot_be_read_is_not_forced_through() {
        use std::os::unix::fs::PermissionsExt;
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        // Readable names, but the entries below cannot be looked at (no search permission).
        let sub = wt.join("notes/private");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("draft.txt"), "unsaved\n").unwrap();
        struct Restore(PathBuf);
        impl Drop for Restore {
            fn drop(&mut self) {
                let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
            }
        }
        let _restore = Restore(sub.clone());
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o600)).unwrap();
        let clk = clock();
        let out = fx.remover(&clk).review(&req(&main, &wt));
        assert!(
            matches!(out, Err(Refused::StateUnreadable(_))),
            "an unreadable path is not hashed as absent: {out:?}"
        );
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(sub.join("draft.txt").exists() && fx.registered(&main, &wt));
    }

    #[test]
    fn a_last_read_that_fails_refuses_the_force() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        let flag = fx.root.join("fail-diff");
        // Fails only the content read force makes, and only once the flag exists.
        let git = fx.git_wrapper(&format!(
            "*\" diff-index -p --binary \"*) [ -e '{}' ] && exit 128;;",
            flag.display()
        ));
        let r = fx.remover(&clk).with_git_program(&git);
        let rq = req(&main, &wt);
        let confirm = typed(&r.review(&rq).unwrap());
        fs::write(&flag, "").unwrap();
        let out = r.force_remove(&rq, &confirm);
        assert!(
            matches!(out, Outcome::Refused(Refused::StateUnreadable(_))),
            "{out:?}"
        );
        assert!(wt.join("scratch.txt").exists() && fx.registered(&main, &wt));
    }

    #[test]
    fn a_classification_that_moved_withdraws_the_removal() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let confirm = typed(&r.review(&rq).unwrap());
        // Same path, head, branch, files and lists; only the evidence's day count moved.
        clk.advance_days(1);
        assert_eq!(
            r.force_remove(&rq, &confirm),
            Outcome::Withdrawn(vec![Changed::Assessment])
        );
        assert!(wt.join("scratch.txt").exists() && fx.registered(&main, &wt));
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
    fn an_edit_that_adds_no_path_withdraws_the_removal() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        // Already dirty before the review: a tracked file and an untracked one.
        fs::write(wt.join("feature.txt"), "first edit\n").unwrap();
        let clk = clock();
        // The idle probe always says idle: the settle period is long past.
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let review = r.review(&rq).unwrap();
        let confirm = typed(&review);

        // Same file, same path list, new content.
        fs::write(wt.join("feature.txt"), "second, longer edit\n").unwrap();
        assert_eq!(
            r.force_remove(&rq, &confirm),
            Outcome::Withdrawn(vec![Changed::LocalContent])
        );
        assert_eq!(
            fs::read_to_string(wt.join("feature.txt")).unwrap(),
            "second, longer edit\n"
        );

        // The same for an untracked file edited in place.
        let confirm = typed(&r.review(&rq).unwrap());
        fs::write(wt.join("scratch.txt"), "different bytes\n").unwrap();
        assert_eq!(
            r.force_remove(&rq, &confirm),
            Outcome::Withdrawn(vec![Changed::LocalContent])
        );
        assert!(wt.join("scratch.txt").exists() && fx.registered(&main, &wt));

        // Unchanged since the last review: removal goes ahead.
        let confirm = typed(&r.review(&rq).unwrap());
        assert!(matches!(r.force_remove(&rq, &confirm), Outcome::Removed(_)));
    }

    /// #573 F23: a top-level untracked file is compared by content, not just its size and
    /// modification time. An edit that keeps both still withdraws the removal.
    #[test]
    fn an_untracked_edit_that_keeps_size_and_time_still_withdraws() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let path = wt.join("scratch.txt");
        let review = r.review(&rq).unwrap();
        let confirm = typed(&review);

        let before = fs::metadata(&path).unwrap().modified().unwrap();
        let original = fs::read_to_string(&path).unwrap();
        let edited = original.to_uppercase();
        assert_eq!(edited.len(), original.len(), "premise: same size");
        assert_ne!(edited, original, "premise: different bytes");
        fs::write(&path, &edited).unwrap();
        // Put the modification time back, so only the content differs.
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(before))
            .unwrap();
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), before);

        assert_eq!(
            r.force_remove(&rq, &confirm),
            Outcome::Withdrawn(vec![Changed::LocalContent])
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), edited);
        assert!(fx.registered(&main, &wt));
    }

    /// A merged worktree that ignores `patterns`; normal removal works until something is put
    /// inside them.
    fn merged_ignoring(fx: &Fx, patterns: &str) -> (PathBuf, PathBuf) {
        let (main, wt) = fx.unmerged();
        fx.commit_file(&wt, ".gitignore", patterns);
        fx.git(&main, &["merge", "-q", "--no-ff", "-m", "merge", "feat"]);
        (main, wt)
    }

    #[test]
    fn a_repository_inside_an_ignored_directory_is_named_and_can_still_be_forced() {
        let fx = Fx::new();
        let (main, wt) = merged_ignoring(&fx, "vendor/\n");
        let dep = wt.join("vendor/dep");
        fs::create_dir_all(&dep).unwrap();
        fx.git(&dep, &["init", "-q", "-b", "main"]);
        fs::write(dep.join("f"), "x").unwrap();
        fx.git(&dep, &["add", "-A"]);
        fx.git(&dep, &["commit", "-q", "-m", "unpushed"]);
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);

        let review = r.review(&rq).unwrap();
        assert!(
            review
                .risks
                .contains(&Risk::NestedRepositories(vec![PathBuf::from("vendor/dep")])),
            "{:?}",
            review.risks
        );
        assert!(!review.risks.contains(&Risk::IgnoredLooksLikeSecrets));
        assert!(dep.join("f").exists());
        assert!(matches!(
            r.force_remove(&rq, &typed(&review)),
            Outcome::Removed(_)
        ));
        assert!(!wt.exists() && !fx.registered(&main, &wt));
    }

    #[test]
    fn an_ignored_directory_that_was_not_checked_is_named_and_can_still_be_forced() {
        let fx = Fx::new();
        let (main, wt) = merged_ignoring(&fx, "build/\n");
        fs::create_dir_all(wt.join("build")).unwrap();
        for i in 0..4 {
            fs::write(wt.join(format!("build/f{i}")), "o\n").unwrap();
        }
        let clk = clock();
        let r = fx.remover(&clk).with_ignored_walk_budget(2);
        let rq = req(&main, &wt);

        let review = r.review(&rq).unwrap();
        assert!(
            review
                .risks
                .contains(&Risk::IgnoredNotChecked(vec![PathBuf::from("build/")])),
            "{:?}",
            review.risks
        );
        assert!(wt.join("build/f0").exists());
        assert!(matches!(
            r.force_remove(&rq, &typed(&review)),
            Outcome::Removed(_)
        ));
        assert!(!wt.exists());
    }

    /// Audit A F4 (M2): the digest must look inside untracked and ignored directories.
    #[test]
    fn an_edit_inside_an_untracked_or_ignored_directory_withdraws_the_removal() {
        let fx = Fx::new();
        let (main, wt) = merged_ignoring(&fx, "build/\n");
        fs::create_dir_all(wt.join("scratch")).unwrap();
        fs::write(wt.join("scratch/a.txt"), "draft\n").unwrap();
        fs::create_dir_all(wt.join("build")).unwrap();
        fs::write(wt.join("build/b.txt"), "out\n").unwrap();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);

        // Same path list, new content, inside an untracked directory.
        let confirm = typed(&r.review(&rq).unwrap());
        fs::write(wt.join("scratch/a.txt"), "a longer second draft\n").unwrap();
        assert_eq!(
            r.force_remove(&rq, &confirm),
            Outcome::Withdrawn(vec![Changed::LocalContent])
        );
        assert!(wt.join("scratch/a.txt").exists() && fx.registered(&main, &wt));

        // The same inside an ignored directory.
        let confirm = typed(&r.review(&rq).unwrap());
        fs::write(wt.join("build/b.txt"), "rebuilt, longer output\n").unwrap();
        assert_eq!(
            r.force_remove(&rq, &confirm),
            Outcome::Withdrawn(vec![Changed::LocalContent])
        );
        assert!(wt.join("build/b.txt").exists() && fx.registered(&main, &wt));

        let confirm = typed(&r.review(&rq).unwrap());
        assert!(matches!(r.force_remove(&rq, &confirm), Outcome::Removed(_)));
    }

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
        assert!(wt.join("late.txt").exists() && fx.registered(&main, &wt));

        // A new commit moves HEAD.
        let confirm = typed(&r.review(&rq).unwrap());
        fx.commit_file(&wt, "more.txt", "more\n");
        match r.force_remove(&rq, &confirm) {
            Outcome::Withdrawn(changed) => assert!(changed.contains(&Changed::Head)),
            other => panic!("expected withdrawal, got {other:?}"),
        }
        assert!(wt.join("more.txt").exists() && fx.registered(&main, &wt));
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
        let rq = req(&main, &wt);
        let review = r.review(&rq).unwrap();
        let _ = r.force_remove(&rq, &typed(&review));
    }

    #[test]
    fn a_group_kill_does_not_cut_off_a_running_forced_removal() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        stop_group_during_removal(&fx, "force::tests::held_removal_child");
        assert!(!wt.exists() && !fx.registered(&main, &wt));
        assert_eq!(removals_run(&fx), 1);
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
        assert!(!wt.exists() && !fx.registered(&main, &wt));
        assert!(!fx
            .git(&main, &["rev-parse", "--verify", "refs/heads/feat"])
            .is_empty());
    }

    #[test]
    fn a_forced_removal_is_journaled_as_intent_then_done() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let review = r.review(&rq).unwrap();
        assert!(matches!(
            r.force_remove(&rq, &typed(&review)),
            Outcome::Removed(_)
        ));
        let text = fs::read_to_string(main.join(".git/tadpole/removals.log")).unwrap();
        let lines: Vec<Vec<&str>> = text.lines().map(|l| l.split('\t').collect()).collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert_eq!(lines[0][0], lines[1][0], "one operation id");
        assert_eq!(lines[0][1..], ["force-remove", "intent"]);
        assert_eq!(lines[1][1..], ["force-remove", "done"]);
    }

    /// Issue #528 for force: a read-only folder Git cannot empty. `--force` deletes what it
    /// can, unregisters the worktree and exits non-zero. That is not "Git refused".
    #[test]
    fn a_forced_removal_git_stops_part_way_is_partly_removed_and_the_intent_stays_open() {
        use std::os::unix::fs::PermissionsExt;
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let ro = wt.join("scratch-dir/ro");
        fs::create_dir_all(&ro).unwrap();
        fs::write(ro.join("f"), "x").unwrap();
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let review = r.review(&rq).unwrap();
        let out = r.force_remove(&rq, &typed(&review));
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o755)).unwrap();

        assert!(!fx.registered(&main, &wt));
        assert!(ro.join("f").exists());
        match &out {
            Outcome::PartlyRemoved {
                still_registered,
                folder_left,
                ..
            } => assert_eq!((*still_registered, *folder_left), (false, true)),
            other => panic!("expected a partial removal, got {other:?}"),
        }
        let text = fs::read_to_string(main.join(".git/tadpole/removals.log")).unwrap();
        let states: Vec<&str> = text
            .lines()
            .map(|l| l.split('\t').nth(2).unwrap())
            .collect();
        assert_eq!(states, ["intent"], "{text}");
    }

    #[test]
    fn nothing_is_force_removed_when_the_journal_cannot_be_written() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        let r = fx.remover(&clk);
        let rq = req(&main, &wt);
        let review = r.review(&rq).unwrap();
        fs::create_dir_all(main.join(".git/tadpole/removals.log")).unwrap();
        // Issue #531 F8: Git never ran, so this is not a Git failure.
        match r.force_remove(&rq, &typed(&review)) {
            Outcome::NotJournaled { detail } => {
                assert!(detail.contains("nothing was removed"), "{detail}")
            }
            other => panic!("expected NotJournaled, got {other:?}"),
        }
        assert!(wt.exists() && fx.registered(&main, &wt));
    }

    /// Issue #531 F6: the last content check runs after the journal is on disk, so an edit
    /// made while the journal is being flushed is seen and the removal is withdrawn. The
    /// journal is closed `undone`: Git never ran.
    #[test]
    fn an_edit_made_while_the_journal_is_flushed_withdraws_the_removal() {
        let fx = Fx::new();
        let (main, wt) = fx.dirty();
        let clk = clock();
        let rq = req(&main, &wt);
        let review = fx.remover(&clk).review(&rq).unwrap();
        let scratch = wt.join("scratch.txt");
        let edit = scratch.clone();
        let r = fx.remover(&clk).with_journal_flush(move |dir| {
            fs::write(&edit, "saved by an editor during the flush\n")?;
            tadpole_core::clone::journal::sync_dir(dir)
        });
        assert_eq!(
            r.force_remove(&rq, &typed(&review)),
            Outcome::Withdrawn(vec![Changed::LocalContent])
        );
        assert_eq!(
            fs::read_to_string(&scratch).unwrap(),
            "saved by an editor during the flush\n"
        );
        assert!(fx.registered(&main, &wt));
        let text = fs::read_to_string(main.join(".git/tadpole/removals.log")).unwrap();
        let states: Vec<&str> = text
            .lines()
            .map(|l| l.split('\t').nth(2).unwrap())
            .collect();
        assert_eq!(states, ["intent", "undone"], "{text}");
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
        let merge = crate::testsupport::try_git(fx.home(), &wt, &["merge", "feat"]);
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
        assert!(!wt.exists() && !fx.registered(&main, &wt));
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
