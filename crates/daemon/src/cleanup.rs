//! Bulk cleanup (backlog item 5.2; scenario S12).
//!
//! Offers worktrees that are `Ready to remove` right now, lets the caller select some of
//! them, shows a combined estimate, and removes the selection one worktree at a time
//! through the single-item engine ([`Remover`], item 5.1). It adds no way to delete: every
//! removal is a normal `git worktree remove` that the engine allows only after a fresh
//! classification.
//!
//! # Flow
//!
//! 1. [`Cleaner::offer`] previews each candidate. Only a worktree whose classification is
//!    selectable (`Ready to remove`, no protection) is [`Offer::ready`]. Everything else is
//!    [`Offer::not_offered`] with the evidence that decided it. Age alone, unknown or
//!    missing state, local files, unconfirmed integration, main and locked worktrees never
//!    reach `ready` (S12).
//! 2. [`Offer::select`] picks entries of the offer by path. A path that is not in the offer
//!    cannot be selected.
//! 3. [`Cleaner::estimate`] sums what removing the selection frees.
//! 4. [`Cleaner::run`] removes each selected worktree. The engine re-reads every input for
//!    each one, and the caller supplies a **fresh** last-activity lookup (the registry's
//!    value now, not the one captured at offer time), so activity that resumed after the
//!    offer, whether a live process or a recorded one that already exited, refuses that
//!    entry ([`Skipped`]), and an entry that differs from what was offered is withdrawn
//!    ([`SkipReason::Withdrawn`]). Both leave the worktree untouched. A Git failure is
//!    [`Failed`] and is never retried with force. One entry never stops the others.
//!
//! # Idle policy
//!
//! Owner decision 2026-12-08 ("Yes"): the daemon builds its [`Remover`] with
//! `Settings::lenient_idle_when_ready`, so a worktree for which the strict idle check says
//! Unknown (other users' processes cannot be read, as on a stock Mac) is still offered,
//! but only when it passes every other gate; see `crate::remove`. Everything else here is
//! unchanged: [`Cleaner::run`] re-reads each worktree under the same rules.
//!
//! # Evidence labels
//!
//! The estimate is [modeled]: it comes from physical extents of the scanned trees (the
//! repository's primary checkout and the offered worktrees only). A worktree outside that
//! set that shares blocks is not counted as an owner, so the figure is a lower bound. A
//! tree that could not be measured is counted in [`Estimate::not_measured`], never as zero.
//!
//! # Not covered
//!
//! No force, no bulk force, no branch deletion and no registry writes: those belong to
//! items 5.3, 5.4 and the reconcile pass. Nothing here is served over RPC yet.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use tadpole_core::space::measure::{measure, MeasureOptions, SpaceState, Tree};

use crate::remove::{Changed, Confirmation, Outcome, Preview, Refused, Removed, Remover, Request};

/// One worktree to look at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// The repository's primary checkout. Git runs here.
    pub repo_dir: PathBuf,
    pub worktree: PathBuf,
    /// Last observed activity as the registry holds it (seconds since the epoch).
    pub last_activity: Option<i64>,
}

impl Item {
    fn request(&self) -> Request<'_> {
        Request {
            repo_dir: &self.repo_dir,
            worktree: &self.worktree,
            last_activity: self.last_activity,
        }
    }
}

/// A worktree that was ready when previewed.
#[derive(Debug, Clone)]
pub struct Offered {
    pub item: Item,
    #[allow(dead_code)] // Not used outside tests.
    pub preview: Preview,
    confirmation: Confirmation,
}

/// A worktree that is not offered, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotOffered {
    pub item: Item,
    /// `NotReady` carries the classification (group, protection, reasons).
    pub why: Refused,
}

/// What cleanup may remove now, and what it may not.
#[derive(Debug, Clone, Default)]
pub struct Offer {
    pub ready: Vec<Offered>,
    pub not_offered: Vec<NotOffered>,
}

/// Paths asked for that the offer does not contain.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg(test)] // Not used outside tests.
pub struct NotInOffer(pub Vec<PathBuf>);

impl Offer {
    /// The offered entries at `paths`. All or nothing: a path the offer does not hold (a
    /// worktree that is not ready, or never looked at) fails the whole selection.
    #[cfg(test)] // Not used outside tests.
    pub fn select(&self, paths: &[PathBuf]) -> Result<Selection, NotInOffer> {
        let wanted: BTreeSet<&Path> = paths.iter().map(PathBuf::as_path).collect();
        let entries: Vec<Offered> = self
            .ready
            .iter()
            .filter(|o| wanted.contains(o.item.worktree.as_path()))
            .cloned()
            .collect();
        let missing: Vec<PathBuf> = paths
            .iter()
            .filter(|p| !entries.iter().any(|o| o.item.worktree == **p))
            .cloned()
            .collect();
        if missing.is_empty() {
            Ok(Selection { entries })
        } else {
            Err(NotInOffer(missing))
        }
    }

    /// Every offered entry.
    pub fn select_all(&self) -> Selection {
        Selection {
            entries: self.ready.clone(),
        }
    }
}

/// Entries chosen from an [`Offer`]. It is the only input [`Cleaner::run`] accepts.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    entries: Vec<Offered>,
}

impl Selection {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)] // Not used outside tests.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// The combined estimate for a selection. [modeled]; see the module docs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Estimate {
    pub worktrees: usize,
    /// Bytes removal frees, summed over the measured worktrees. A lower bound.
    pub reclaimable_bytes: u64,
    /// Worktrees with no measurement (missing, too large, scan failed). Not zero bytes.
    pub not_measured: usize,
    /// Files in the measured worktrees that are in no byte count.
    pub unmeasurable_files: u64,
}

/// Why a selected worktree was not removed. Nothing was changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipReason {
    /// The fresh check no longer says ready (activity resumed, a file appeared, ...).
    Refused(Refused),
    /// Still ready, but different from what was offered.
    Withdrawn(Vec<Changed>),
    /// Still ready, but the removal could not be journaled first, so Git was never called
    /// (issue #531 F8). The words say why.
    NotJournaled(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub path: PathBuf,
    pub why: SkipReason,
}

/// Git did not remove the worktree, or stopped part-way. Never retried with force.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    pub path: PathBuf,
    pub detail: String,
    pub still_registered: Option<bool>,
    /// Git began removing and stopped part-way: some files may be gone (issue #528).
    pub partly_removed: bool,
}

/// A worktree the run removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cleared {
    /// The selected item's path, as the caller gave it (as in [`Skipped`] and [`Failed`]);
    /// Git may spell the same place differently in `removed.path` (issue #531 F7).
    pub path: PathBuf,
    pub removed: Removed,
}

/// The per-item result of a run, in selection order within each list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub removed: Vec<Cleared>,
    pub skipped: Vec<Skipped>,
    pub failed: Vec<Failed>,
}

/// Bulk cleanup over the single-item engine.
pub struct Cleaner<'a> {
    remover: Remover<'a>,
    measure: MeasureOptions,
}

impl<'a> Cleaner<'a> {
    pub fn new(remover: Remover<'a>) -> Self {
        Self {
            remover,
            measure: MeasureOptions::default(),
        }
    }

    /// Previews every item and keeps only the ones that are ready now.
    pub fn offer(&self, items: &[Item]) -> Offer {
        let mut offer = Offer::default();
        let mut seen = BTreeSet::new();
        for item in items {
            if !seen.insert(item.worktree.clone()) {
                continue;
            }
            match self.remover.preview(&item.request()) {
                Err(why) => offer.not_offered.push(NotOffered {
                    item: item.clone(),
                    why,
                }),
                Ok(preview) => match Confirmation::from_preview(&preview) {
                    Some(confirmation) => offer.ready.push(Offered {
                        item: item.clone(),
                        preview,
                        confirmation,
                    }),
                    None => offer.not_offered.push(NotOffered {
                        item: item.clone(),
                        why: Refused::NotReady(preview.classification),
                    }),
                },
            }
        }
        offer
    }

    /// What removing `selection` would free, summed over the selected worktrees.
    pub fn estimate(&self, selection: &Selection) -> Estimate {
        let mut est = Estimate {
            worktrees: selection.len(),
            ..Estimate::default()
        };
        // One measurement per repository: its primary checkout is scanned as an owner so
        // the clones do not look externally held.
        let mut by_repo: BTreeMap<&Path, Vec<&Offered>> = BTreeMap::new();
        for o in &selection.entries {
            by_repo
                .entry(o.item.repo_dir.as_path())
                .or_default()
                .push(o);
        }
        for (repo, entries) in by_repo {
            let mut trees = vec![Tree {
                id: "primary".to_owned(),
                root: repo.to_path_buf(),
            }];
            trees.extend(entries.iter().enumerate().map(|(i, o)| Tree {
                id: format!("wt{i}"),
                root: o.item.worktree.clone(),
            }));
            let measured = measure(&trees, &self.measure);
            for i in 0..entries.len() {
                match measured.get(&format!("wt{i}")) {
                    Some(SpaceState::Measured(m)) => {
                        est.reclaimable_bytes += m.reclaimable_bytes;
                        est.unmeasurable_files += m.unmeasurable_files;
                    }
                    _ => est.not_measured += 1,
                }
            }
        }
        est
    }

    /// Removes the selection, one worktree at a time. Each removal re-reads the worktree;
    /// see the module docs. `last_activity` gives the registry's current value for a
    /// worktree path, read at removal time. The value captured in [`Item`] at offer time is
    /// never used here: activity recorded since the offer must reach the recheck.
    pub fn run(
        &self,
        selection: &Selection,
        last_activity: impl Fn(&Path) -> Option<i64>,
    ) -> Report {
        let mut report = Report::default();
        for o in &selection.entries {
            let path = o.item.worktree.clone();
            let req = Request {
                last_activity: last_activity(&path),
                ..o.item.request()
            };
            match self.remover.remove(&req, &o.confirmation) {
                Outcome::Removed(removed) => report.removed.push(Cleared { path, removed }),
                Outcome::NotJournaled { detail } => report.skipped.push(Skipped {
                    path,
                    why: SkipReason::NotJournaled(detail),
                }),
                Outcome::Refused(why) => report.skipped.push(Skipped {
                    path,
                    why: SkipReason::Refused(why),
                }),
                Outcome::Withdrawn(changed) => report.skipped.push(Skipped {
                    path,
                    why: SkipReason::Withdrawn(changed),
                }),
                Outcome::Failed {
                    detail,
                    still_registered,
                } => report.failed.push(Failed {
                    path,
                    detail,
                    still_registered,
                    partly_removed: false,
                }),
                Outcome::PartlyRemoved {
                    detail,
                    still_registered,
                    ..
                } => report.failed.push(Failed {
                    path,
                    detail,
                    still_registered: Some(still_registered),
                    partly_removed: true,
                }),
            }
        }
        report
    }
}

#[cfg(test)]
mod tests {
    //! Repositories live in temp directories; Git runs with an empty HOME and no global
    //! or system config. Refusals come first: each asserts the directories are still there.

    use super::*;
    use crate::testsupport::{removals_run, stop_group_during_removal, Sandbox};
    use std::fs;
    use std::sync::{Arc, Mutex};
    use tadpole_core::classify::activity::{Clock, ManualClock};
    use tadpole_core::classify::groups::{Group, Protection, Reason};
    use tadpole_core::clone::idle::{Busy, Idle};

    const T0: i64 = 1_800_000_000;
    const DAY: i64 = 86_400;
    /// Long enough ago to pass the 30-day default.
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

        fn repo(&self) -> PathBuf {
            self.0.repo("main-repo")
        }
    }

    fn item(repo: &Path, wt: &Path) -> Item {
        Item {
            repo_dir: repo.to_path_buf(),
            worktree: wt.to_path_buf(),
            last_activity: QUIET,
        }
    }

    fn cleaner<'a>(fx: &Fx, clock: &'a ManualClock) -> Cleaner<'a> {
        Cleaner::new(Remover::scrubbed(fx.home(), clock).with_idle_probe(|_, _, _| Idle::Yes))
    }

    fn group_of(n: &NotOffered) -> Group {
        match &n.why {
            Refused::NotReady(c) => c.group,
            other => panic!("expected a classification, got {other:?}"),
        }
    }

    // ---- what is offered -------------------------------------------------------

    #[test]
    fn only_ready_worktrees_are_offered_and_the_rest_say_why() {
        let fx = Fx::new();
        let main = fx.repo();
        let ready = fx.merged(&main, "done", "done");
        let unmerged = fx.unmerged(&main, "wip", "wip"); // old and quiet, but not merged
        let locked = fx.merged(&main, "held", "held");
        fx.git(&main, &["worktree", "lock", locked.to_str().unwrap()]);
        let dirty = fx.merged(&main, "dirty", "dirty");
        fs::write(dirty.join("scratch.txt"), "mine\n").unwrap(); // untracked local file

        let clk = ManualClock::at(T0);
        let c = cleaner(&fx, &clk);
        let offer = c.offer(&[
            item(&main, &ready),
            item(&main, &unmerged),
            item(&main, &locked),
            item(&main, &dirty),
            item(&main, &main),
        ]);

        let offered: Vec<&Path> = offer
            .ready
            .iter()
            .map(|o| o.item.worktree.as_path())
            .collect();
        assert_eq!(offered, vec![ready.as_path()], "{:?}", offer.not_offered);
        assert_eq!(offer.not_offered.len(), 4);
        for n in &offer.not_offered {
            assert_ne!(group_of(n), Group::ReadyToRemove, "{n:?}");
        }
        let why = |p: &Path| {
            offer
                .not_offered
                .iter()
                .find(|n| n.item.worktree == p)
                .map(|n| match &n.why {
                    Refused::NotReady(c) => c.clone(),
                    other => panic!("{other:?}"),
                })
                .unwrap()
        };
        assert_eq!(why(&locked).protection, Some(Protection::Locked));
        assert_eq!(why(&main).protection, Some(Protection::MainCheckout));
        assert!(why(&dirty)
            .reasons
            .iter()
            .any(|r| matches!(r, Reason::LocalData(_))));
        assert_eq!(why(&unmerged).group, Group::NeedsReview);
    }

    #[test]
    fn age_alone_and_unknown_activity_are_never_offered() {
        let fx = Fx::new();
        let main = fx.repo();
        let merged = fx.merged(&main, "done", "done");
        let unmerged = fx.unmerged(&main, "wip", "wip");
        let clk = ManualClock::at(T0);
        let c = cleaner(&fx, &clk);

        // No recorded activity: merged, but nothing says it was quiet.
        let unknown = Item {
            last_activity: None,
            ..item(&main, &merged)
        };
        // Years old, but unmerged.
        let ancient = Item {
            last_activity: Some(T0 - 3000 * DAY),
            ..item(&main, &unmerged)
        };
        let offer = c.offer(&[unknown, ancient]);
        assert!(offer.ready.is_empty(), "{:?}", offer.ready);
        assert_eq!(offer.not_offered.len(), 2);
        assert!(offer.select_all().is_empty());
        assert!(merged.exists() && unmerged.exists());
    }

    #[test]
    fn a_path_git_does_not_list_is_not_offered() {
        let fx = Fx::new();
        let main = fx.repo();
        let stranger = fx.root.join("elsewhere");
        fs::create_dir_all(&stranger).unwrap();
        let clk = ManualClock::at(T0);
        let offer = cleaner(&fx, &clk).offer(&[item(&main, &stranger)]);
        assert!(offer.ready.is_empty());
        assert_eq!(offer.not_offered[0].why, Refused::NotRegistered);
        assert!(stranger.exists());
    }

    #[test]
    fn selecting_a_path_that_is_not_offered_fails_the_whole_selection() {
        let fx = Fx::new();
        let main = fx.repo();
        let ready = fx.merged(&main, "done", "done");
        let unmerged = fx.unmerged(&main, "wip", "wip");
        let clk = ManualClock::at(T0);
        let offer = cleaner(&fx, &clk).offer(&[item(&main, &ready), item(&main, &unmerged)]);
        assert_eq!(
            offer
                .select(&[ready.clone(), unmerged.clone()])
                .unwrap_err(),
            NotInOffer(vec![unmerged])
        );
        assert_eq!(offer.select(&[ready]).unwrap().len(), 1);
    }

    // ---- squash merges whose upstream is gone, and observed activity -------------

    use crate::remove::Settings;
    use std::time::Duration;
    use tadpole_core::classify::activity::DEFAULT_SETTLE;
    use tadpole_core::classify::groups::{Classification, LocalItem};

    /// Real time plus `days`, so file and reflog times made by the fixture (now) are that
    /// old to the engine's clock.
    fn clock_in(days: i64) -> ManualClock {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        ManualClock::at(now + days * DAY)
    }

    fn evidence_cleaner<'a>(fx: &Fx, clock: &'a ManualClock) -> Cleaner<'a> {
        Cleaner::new(
            Remover::scrubbed(fx.home(), clock)
                .with_settings(Settings {
                    observe_activity: true,
                    gone_upstream_evidence: true,
                    ..Settings::default()
                })
                .with_idle_probe(|_, _, _| Idle::Yes),
        )
    }

    /// An item the registry never saw activity for.
    fn unobserved(repo: &Path, wt: &Path) -> Item {
        Item {
            last_activity: None,
            ..item(repo, wt)
        }
    }

    impl Fx {
        /// Bare `origin`, a primary checkout cloned from it with one pushed commit, and
        /// `origin/HEAD` set, as a real clone has.
        fn with_origin(&self) -> PathBuf {
            let origin = self.root.join("origin.git");
            fs::create_dir_all(&origin).unwrap();
            self.git(&origin, &["init", "-q", "--bare", "-b", "main"]);
            let main = self.root.join("main-repo");
            self.git(
                &self.root,
                &["clone", "-q", origin.to_str().unwrap(), "main-repo"],
            );
            self.git(&main, &["checkout", "-q", "-b", "main"]);
            self.commit_file(&main, "README", "hello\n");
            self.git(&main, &["push", "-q", "-u", "origin", "main"]);
            self.git(&main, &["remote", "set-head", "origin", "main"]);
            main
        }

        /// A worktree on a new branch cut from `origin/main`, with one commit, pushed.
        fn pushed(&self, main: &Path, name: &str) -> PathBuf {
            let at = self.root.join(name);
            self.git(
                main,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    name,
                    at.to_str().unwrap(),
                    "origin/main",
                ],
            );
            self.commit_file(&at, &format!("{name}.txt"), "work\n");
            self.git(&at, &["push", "-q", "-u", "origin", name]);
            at
        }

        /// What a hosted squash merge does: main gains one squashed commit and the
        /// branch is deleted on the remote. The local `main` of `main` stays behind.
        fn squash_on_origin(&self, main: &Path, name: &str) {
            let other = self.root.join("other");
            if !other.exists() {
                let origin = self.root.join("origin.git");
                self.git(
                    &self.root,
                    &["clone", "-q", origin.to_str().unwrap(), "other"],
                );
            }
            self.git(&other, &["fetch", "-q", "origin"]);
            self.git(
                &other,
                &["merge", "-q", "--squash", &format!("origin/{name}")],
            );
            self.git(&other, &["commit", "-q", "-m", &format!("squash {name}")]);
            self.git(&other, &["push", "-q", "origin", "main"]);
            self.git(&other, &["push", "-q", "origin", "--delete", name]);
            self.git(main, &["fetch", "-q", "--prune", "origin"]);
        }
    }

    #[test]
    fn a_squash_merged_clean_worktree_with_its_upstream_gone_becomes_ready() {
        let fx = Fx::new();
        let main = fx.with_origin();
        let done = fx.pushed(&main, "done");
        fx.squash_on_origin(&main, "done");
        assert!(fx.git(&main, &["branch", "-vv"]).contains(": gone]"));
        // The primary's own `main` is behind origin: the decision cannot lean on it.
        assert_ne!(
            fx.git(&main, &["rev-parse", "main"]),
            fx.git(&main, &["rev-parse", "origin/main"])
        );

        // 40 days on, with no activity ever recorded by the registry.
        let clk = clock_in(40);
        let offer = evidence_cleaner(&fx, &clk).offer(&[unobserved(&main, &done)]);
        assert_eq!(offer.ready.len(), 1, "{:?}", offer.not_offered);
        let c = &offer.ready[0].preview.classification;
        assert!(c
            .reasons
            .iter()
            .any(|r| matches!(r, Reason::Inactive { days, .. } if *days >= 39)));
        assert!(c.reasons.contains(&Reason::IncludedInTarget));
        let target = offer.ready[0]
            .preview
            .merge
            .as_ref()
            .unwrap()
            .target
            .clone();
        assert_eq!(target.unwrap().reference, "refs/remotes/origin/main");

        // Without the opt-in the same worktree is not offered, as before.
        let plain = cleaner(&fx, &clk).offer(&[unobserved(&main, &done)]);
        assert!(plain.ready.is_empty());
    }

    #[test]
    fn an_unpushed_commit_keeps_a_gone_upstream_worktree_out_of_the_offer() {
        let fx = Fx::new();
        let main = fx.with_origin();
        let late = fx.pushed(&main, "late");
        fx.squash_on_origin(&main, "late");
        fx.commit_file(&late, "extra.txt", "never pushed\n");

        let clk = clock_in(40);
        let offer = evidence_cleaner(&fx, &clk).offer(&[unobserved(&main, &late)]);
        assert!(offer.ready.is_empty(), "{:?}", offer.ready);
        let c = match &offer.not_offered[0].why {
            Refused::NotReady(c) => c,
            other => panic!("{other:?}"),
        };
        assert_eq!(c.group, Group::NeedsReview);
        assert!(c.reasons.contains(&Reason::MergeNotConfirmed), "{c:?}");
        assert!(late.join("extra.txt").exists());
    }

    #[test]
    fn a_dirty_worktree_with_its_upstream_gone_stays_refused() {
        let fx = Fx::new();
        let main = fx.with_origin();
        let wt = fx.pushed(&main, "wip");
        fx.squash_on_origin(&main, "wip");
        fs::write(wt.join("scratch.txt"), "mine\n").unwrap();

        let clk = clock_in(40);
        let offer = evidence_cleaner(&fx, &clk).offer(&[unobserved(&main, &wt)]);
        assert!(offer.ready.is_empty());
        let c = match &offer.not_offered[0].why {
            Refused::NotReady(c) => c,
            other => panic!("{other:?}"),
        };
        assert!(c.reasons.iter().any(|r| matches!(r, Reason::LocalData(_))));
        // The dirty tree is not called integrated either.
        assert!(!c.reasons.contains(&Reason::IncludedInTarget), "{c:?}");
    }

    #[test]
    fn observed_activity_only_ever_holds_a_worktree_back() {
        let fx = Fx::new();
        let main = fx.with_origin();
        let wt = fx.pushed(&main, "fresh");
        fx.squash_on_origin(&main, "fresh");

        // Worked on moments ago (the fixture just created it): not offered, and not
        // called "active" either, because only its own files said so.
        let clk = clock_in(1);
        let offer = evidence_cleaner(&fx, &clk).offer(&[unobserved(&main, &wt)]);
        assert!(offer.ready.is_empty());
        let c = match &offer.not_offered[0].why {
            Refused::NotReady(c) => c,
            other => panic!("{other:?}"),
        };
        assert_ne!(c.group, Group::ReadyToRemove);
        assert!(c.reasons.contains(&Reason::ActivityUnknown(Some(
            tadpole_core::classify::activity::UnknownCause::NoRecord
        ))));
        assert!(!c
            .reasons
            .iter()
            .any(|r| matches!(r, Reason::RecentActivity { .. })));

        // A registry time that says "recent" still wins over old files.
        let clk = clock_in(40);
        let recent = Item {
            // Recorded one day before the engine's clock, whatever the files say.
            last_activity: Some(clk.now_secs() - DAY),
            ..item(&main, &wt)
        };
        let offer = evidence_cleaner(&fx, &clk).offer(&[recent]);
        assert!(offer.ready.is_empty());
    }

    // ---- the lenient idle policy for bulk cleanup (owner decision 2026-12-08) -------

    use std::sync::atomic::{AtomicUsize, Ordering};
    use tadpole_core::clone::idle::{IdlePolicy, UnknownReason};

    fn lenient_settings(settle: Duration) -> Settings {
        Settings {
            settle,
            lenient_idle_when_ready: true,
            ..Settings::default()
        }
    }

    /// A probe that is strict-Unknown on this "Mac" and answers `lenient` under the
    /// relaxed policy; counts how often the relaxed policy was asked.
    fn mac_probe(
        lenient: Idle,
        asked: Arc<AtomicUsize>,
    ) -> impl Fn(&Path, Duration, IdlePolicy) -> Idle {
        move |_, _, policy| match policy {
            IdlePolicy::Strict => Idle::Unknown(UnknownReason::Permission),
            _ => {
                asked.fetch_add(1, Ordering::SeqCst);
                lenient
            }
        }
    }

    fn lenient_cleaner<'a>(
        fx: &Fx,
        clk: &'a ManualClock,
        settings: Settings,
        lenient: Idle,
        asked: &Arc<AtomicUsize>,
    ) -> Cleaner<'a> {
        Cleaner::new(
            Remover::scrubbed(fx.home(), clk)
                .with_settings(settings)
                .with_idle_probe(mac_probe(lenient, Arc::clone(asked))),
        )
    }

    fn not_ready(offer: &Offer, wt: &Path) -> Classification {
        match &offer
            .not_offered
            .iter()
            .find(|n| n.item.worktree == wt)
            .unwrap_or_else(|| panic!("{wt:?} was offered: {:?}", offer.ready))
            .why
        {
            Refused::NotReady(c) => c.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_lenient_policy_applies_only_when_every_other_gate_passes() {
        let fx = Fx::new();
        let main = fx.repo();
        let clk = ManualClock::at(T0);
        let asked = Arc::new(AtomicUsize::new(0));
        let strict = || Settings::default();

        // Strict is Unknown and nothing is offered, as before.
        let ready = fx.merged(&main, "done", "done");
        let c = lenient_cleaner(&fx, &clk, strict(), Idle::Yes, &asked);
        let offer = c.offer(&[item(&main, &ready)]);
        assert!(offer.ready.is_empty());
        assert_eq!(not_ready(&offer, &ready).group, Group::Unknown);
        assert_eq!(asked.load(Ordering::SeqCst), 0);

        // Every gate passes: the relaxed answer is used, once.
        let c = lenient_cleaner(
            &fx,
            &clk,
            lenient_settings(DEFAULT_SETTLE),
            Idle::Yes,
            &asked,
        );
        let offer = c.offer(&[item(&main, &ready)]);
        assert_eq!(offer.ready.len(), 1, "{:?}", offer.not_offered);
        assert_eq!(asked.load(Ordering::SeqCst), 1);

        // The relaxed policy still blocks a readable holder, and an unreadable process
        // it does not ignore.
        for answer in [
            Idle::No(Busy::Cwd { pid: 1 }),
            Idle::No(Busy::OpenFile { pid: 1 }),
            Idle::Unknown(UnknownReason::Permission),
        ] {
            let c = lenient_cleaner(&fx, &clk, lenient_settings(DEFAULT_SETTLE), answer, &asked);
            let offer = c.offer(&[item(&main, &ready)]);
            assert!(offer.ready.is_empty(), "{answer:?}");
            assert_ne!(not_ready(&offer, &ready).group, Group::ReadyToRemove);
        }
    }

    #[test]
    fn every_other_gate_failing_keeps_the_strict_result_and_never_asks_the_relaxed_policy() {
        let fx = Fx::new();
        let main = fx.repo();
        let clk = ManualClock::at(T0);

        let dirty = fx.merged(&main, "dirty", "dirty");
        fs::write(dirty.join("scratch.txt"), "mine\n").unwrap();
        let tracked = fx.merged(&main, "tracked", "tracked");
        fs::write(tracked.join("tracked.txt"), "edited\n").unwrap();
        let unmerged = fx.unmerged(&main, "wip", "wip");
        let locked = fx.merged(&main, "held", "held");
        fx.git(&main, &["worktree", "lock", locked.to_str().unwrap()]);
        let recent = fx.merged(&main, "recent", "recent");
        let detached = fx.merged(&main, "detached", "detached");
        fx.git(&detached, &["checkout", "-q", "--detach"]);
        let no_record = fx.merged(&main, "norecord", "norecord");

        let items = [
            item(&main, &dirty),
            item(&main, &tracked),
            item(&main, &unmerged),
            item(&main, &locked),
            item(&main, &main), // the primary worktree
            Item {
                last_activity: Some(T0 - DAY), // inside the 30 days
                ..item(&main, &recent)
            },
            item(&main, &detached),
            Item {
                last_activity: None,
                ..item(&main, &no_record)
            },
        ];
        let asked = Arc::new(AtomicUsize::new(0));
        let c = lenient_cleaner(
            &fx,
            &clk,
            lenient_settings(DEFAULT_SETTLE),
            Idle::Yes,
            &asked,
        );
        let offer = c.offer(&items);
        assert!(offer.ready.is_empty(), "{:?}", offer.ready);
        assert_eq!(offer.not_offered.len(), items.len());
        // Not one of them reached the relaxed question.
        assert_eq!(asked.load(Ordering::SeqCst), 0);
        for n in &offer.not_offered {
            let Refused::NotReady(c) = &n.why else {
                panic!("{n:?}")
            };
            assert_ne!(c.group, Group::ReadyToRemove, "{n:?}");
        }
        assert!(not_ready(&offer, &locked).protection == Some(Protection::Locked));
        assert!(not_ready(&offer, &main).protection == Some(Protection::MainCheckout));
    }

    /// The real idle scan, no injected answer: on a Mac where strict answers Unknown for
    /// other users' processes this is the relaxed policy at work; elsewhere strict says Yes.
    #[test]
    fn with_the_real_scan_a_quiet_clean_merged_worktree_is_selectable_and_the_rest_are_not() {
        let fx = Fx::new();
        let main = fx.repo();
        let ready = fx.merged(&main, "done", "done");
        let dirty = fx.merged(&main, "dirty", "dirty");
        fs::write(dirty.join("scratch.txt"), "mine\n").unwrap();
        let at_risk = fx.merged(&main, "risk", "risk");
        fx.git(&at_risk, &["checkout", "-q", "--detach"]);
        let held = fx.merged(&main, "held", "held");
        let holder = crate::test_child::TestChild::spawn(
            std::process::Command::new("sleep")
                .arg("120")
                .current_dir(&held),
        );
        // Files made just now must be older than the settle period.
        std::thread::sleep(Duration::from_millis(2200));

        let clk = ManualClock::at(T0);
        let c = Cleaner::new(
            Remover::scrubbed(fx.home(), &clk)
                .with_settings(lenient_settings(Duration::from_secs(1))),
        );
        let offer = c.offer(&[
            item(&main, &ready),
            item(&main, &dirty),
            item(&main, &at_risk),
            item(&main, &held),
        ]);
        drop(holder);

        let offered: Vec<&Path> = offer
            .ready
            .iter()
            .map(|o| o.item.worktree.as_path())
            .collect();
        assert_eq!(offered, vec![ready.as_path()], "{:?}", offer.not_offered);
        assert!(not_ready(&offer, &dirty)
            .reasons
            .iter()
            .any(|r| matches!(r, Reason::LocalData(_))));
        assert!(not_ready(&offer, &at_risk)
            .reasons
            .contains(&Reason::LocalData(LocalItem::CommitsAtRisk)));
        assert!(not_ready(&offer, &held)
            .reasons
            .iter()
            .any(|r| matches!(r, Reason::InUse(Busy::Cwd { .. }))));
    }

    // ---- the service stops mid-removal (issue #1014) ---------------------------

    #[test]
    fn held_removal_child() {
        let Some((sb, git)) = crate::testsupport::held_removal_child() else {
            return;
        };
        let main = sb.root.join("main-repo");
        let (first, second) = (sb.root.join("first"), sb.root.join("second"));
        let fx = Fx(sb);
        let clk = ManualClock::at(T0);
        let c = Cleaner::new(
            Remover::scrubbed(fx.home(), &clk)
                .with_idle_probe(|_, _, _| Idle::Yes)
                .with_git_program(&git),
        );
        let selection = c
            .offer(&[item(&main, &first), item(&main, &second)])
            .select_all();
        assert_eq!(selection.len(), 2);
        let _ = c.run(&selection, |_| QUIET);
    }

    #[test]
    fn a_group_kill_finishes_the_running_removal_and_starts_no_other() {
        let fx = Fx::new();
        let main = fx.repo();
        let first = fx.merged(&main, "first", "first");
        let second = fx.merged(&main, "second", "second");
        stop_group_during_removal(&fx, "cleanup::tests::held_removal_child");
        assert!(!first.exists() && !fx.registered(&main, &first));
        assert!(second.join("second.txt").exists() && fx.registered(&main, &second));
        assert_eq!(removals_run(&fx), 1);
    }

    // ---- running ---------------------------------------------------------------

    #[test]
    fn selected_worktrees_are_removed_and_the_rest_stay() {
        let fx = Fx::new();
        let main = fx.repo();
        let a = fx.merged(&main, "a", "a");
        let b = fx.merged(&main, "b", "b");
        let keep = fx.merged(&main, "keep", "keep");
        let clk = ManualClock::at(T0);
        let c = cleaner(&fx, &clk);
        let offer = c.offer(&[item(&main, &a), item(&main, &b), item(&main, &keep)]);
        assert_eq!(offer.ready.len(), 3);

        let selection = offer.select(&[a.clone(), b.clone()]).unwrap();
        let est = c.estimate(&selection);
        assert_eq!(est.worktrees, 2);
        assert_eq!(est.not_measured, 0);

        let report = c.run(&selection, |_| QUIET);
        assert_eq!(report.removed.len(), 2, "{report:?}");
        assert!(report.skipped.is_empty() && report.failed.is_empty());
        assert!(report
            .removed
            .iter()
            .all(|r| r.removed.branch_intact == Some(true)));
        assert!(!a.exists() && !b.exists());
        assert!(!fx.registered(&main, &a) && !fx.registered(&main, &b));
        assert!(keep.join("keep.txt").exists() && fx.registered(&main, &keep));
        // Branches are left alone.
        assert!(!fx
            .git(&main, &["branch", "--list", "a", "b", "keep"])
            .is_empty());
    }

    #[test]
    fn activity_that_resumes_before_confirm_skips_only_that_entry() {
        let fx = Fx::new();
        let main = fx.repo();
        let a = fx.merged(&main, "a", "a");
        let b = fx.merged(&main, "b", "b");
        let clk = ManualClock::at(T0);
        let busy: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
        let probe_busy = Arc::clone(&busy);
        let c = Cleaner::new(
            Remover::scrubbed(fx.home(), &clk).with_idle_probe(move |p, _, _| {
                if probe_busy.lock().unwrap().iter().any(|b| b == p) {
                    Idle::No(Busy::Cwd { pid: 1 })
                } else {
                    Idle::Yes
                }
            }),
        );
        let offer = c.offer(&[item(&main, &a), item(&main, &b)]);
        let selection = offer.select_all();
        assert_eq!(selection.len(), 2);

        // A process starts working in `a` after it was offered.
        busy.lock().unwrap().push(a.clone());
        let report = c.run(&selection, |_| QUIET);

        assert_eq!(report.removed.len(), 1, "{report:?}");
        assert_eq!(report.removed[0].path, b);
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.skipped[0].path, a);
        match &report.skipped[0].why {
            SkipReason::Refused(Refused::NotReady(c)) => {
                assert_eq!(c.group, Group::Current);
                assert!(c.reasons.iter().any(|r| matches!(r, Reason::InUse(_))));
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
        assert!(report.failed.is_empty());
        assert!(a.join("a.txt").exists() && fx.registered(&main, &a));
        assert!(!b.exists());
    }

    #[test]
    fn activity_recorded_after_the_offer_skips_the_entry_even_when_the_probe_says_idle() {
        let fx = Fx::new();
        let main = fx.repo();
        let wt = fx.merged(&main, "feat", "feat");
        let clk = ManualClock::at(T0);
        let c = cleaner(&fx, &clk); // the idle probe always says Idle::Yes
        let selection = c.offer(&[item(&main, &wt)]).select_all();
        assert_eq!(selection.len(), 1);

        // An agent ran and exited after the offer: the registry now holds a recent value.
        let report = c.run(&selection, |_| Some(T0 - 60));

        assert!(
            report.removed.is_empty() && report.failed.is_empty(),
            "{report:?}"
        );
        assert_eq!(report.skipped.len(), 1);
        match &report.skipped[0].why {
            SkipReason::Refused(Refused::NotReady(c)) => assert_eq!(c.group, Group::Current),
            other => panic!("expected a refusal, got {other:?}"),
        }
        assert!(wt.join("feat.txt").exists() && fx.registered(&main, &wt));
    }

    #[test]
    fn an_entry_that_changed_since_the_offer_is_withdrawn() {
        let fx = Fx::new();
        let main = fx.repo();
        let wt = fx.merged(&main, "feat", "feat");
        fx.commit_file(&wt, ".gitignore", "target/\ndist/\n");
        fx.git(&main, &["merge", "-q", "--no-ff", "-m", "merge2", "feat"]);
        fs::create_dir_all(wt.join("target")).unwrap();
        fs::write(wt.join("target/out"), "x").unwrap();
        let clk = ManualClock::at(T0);
        let c = cleaner(&fx, &clk);
        let offer = c.offer(&[item(&main, &wt)]);
        assert_eq!(offer.ready.len(), 1, "{:?}", offer.not_offered);
        let selection = offer.select_all();

        fs::create_dir_all(wt.join("dist")).unwrap();
        fs::write(wt.join("dist/bundle"), "new").unwrap();
        let report = c.run(&selection, |_| QUIET);

        assert!(report.removed.is_empty() && report.failed.is_empty());
        assert_eq!(
            report.skipped,
            vec![Skipped {
                path: wt.clone(),
                why: SkipReason::Withdrawn(vec![Changed::IgnoredEntries]),
            }]
        );
        assert!(wt.join("dist/bundle").exists() && fx.registered(&main, &wt));
    }

    #[test]
    fn a_file_added_after_the_offer_is_refused_not_removed() {
        let fx = Fx::new();
        let main = fx.repo();
        let wt = fx.merged(&main, "feat", "feat");
        let clk = ManualClock::at(T0);
        let c = cleaner(&fx, &clk);
        let selection = c.offer(&[item(&main, &wt)]).select_all();
        fs::write(wt.join("notes.txt"), "new work\n").unwrap();
        let report = c.run(&selection, |_| QUIET);
        assert!(report.removed.is_empty());
        assert_eq!(report.skipped.len(), 1);
        assert!(matches!(
            report.skipped[0].why,
            SkipReason::Refused(Refused::NotReady(_))
        ));
        assert!(wt.join("notes.txt").exists());
    }

    /// Audit A F1: a repository inside an ignored directory is not offered, and one that
    /// appears after the offer is skipped at removal. The other worktree still goes.
    #[test]
    fn a_repository_inside_an_ignored_directory_is_never_removed_by_cleanup() {
        let fx = Fx::new();
        let main = fx.repo();
        let plain = fx.merged(&main, "plain", "plain");
        let held = fx.merged(&main, "held", "held");
        fx.commit_file(&held, ".gitignore", "vendor/\n");
        fx.git(&main, &["merge", "-q", "--no-ff", "-m", "ignore", "held"]);
        let clk = ManualClock::at(T0);
        let c = cleaner(&fx, &clk);
        let items = [item(&main, &plain), item(&main, &held)];
        let selection = c.offer(&items).select_all();
        assert_eq!(selection.len(), 2, "premise: both ready");

        let dep = held.join("vendor/dep");
        fs::create_dir_all(&dep).unwrap();
        fx.git(&dep, &["init", "-q", "-b", "main"]);
        fs::write(dep.join("only-here.txt"), "unpushed\n").unwrap();
        fx.git(&dep, &["add", "-A"]);
        fx.git(&dep, &["commit", "-q", "-m", "unpushed"]);

        let offer = c.offer(&items);
        assert_eq!(offer.ready.len(), 1);
        let refused = offer
            .not_offered
            .iter()
            .find(|n| n.item.worktree == held)
            .expect("the held worktree is listed as not offered");
        assert!(matches!(&refused.why, Refused::NotReady(c)
            if c.reasons.contains(&Reason::LocalData(LocalItem::Ignored))));

        let report = c.run(&selection, |_| QUIET);
        assert_eq!(report.removed.len(), 1, "{report:?}");
        assert_eq!(report.skipped.len(), 1, "{report:?}");
        assert!(!plain.exists());
        assert!(dep.join("only-here.txt").exists() && fx.registered(&main, &held));
    }

    #[test]
    fn an_estimate_counts_what_removal_frees() {
        let fx = Fx::new();
        let main = fx.repo();
        let wt = fx.merged(&main, "feat", "feat");
        fx.commit_file(&wt, ".gitignore", "big/\n");
        fx.git(&main, &["merge", "-q", "--no-ff", "-m", "merge2", "feat"]);
        fs::create_dir_all(wt.join("big")).unwrap();
        fs::write(wt.join("big/blob"), vec![7u8; 4 << 20]).unwrap();
        let clk = ManualClock::at(T0);
        let c = cleaner(&fx, &clk);
        let selection = c.offer(&[item(&main, &wt)]).select_all();
        let est = c.estimate(&selection);
        assert_eq!(est.worktrees, 1);
        // Measured, and either the 4 MiB file is counted or the volume gave no extents (in
        // which case it is reported as unmeasurable, not as zero).
        assert_eq!(est.not_measured, 0, "{est:?}");
        assert!(
            est.reclaimable_bytes >= 4 << 20 || est.unmeasurable_files > 0,
            "{est:?}"
        );
        assert_eq!(c.estimate(&Selection::default()), Estimate::default());
    }
}
