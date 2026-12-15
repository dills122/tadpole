//! Tier B accounting for the daemon (item T2b, design 6.3): what the space scan needs to
//! see dependency seeds, and a coverage-style count of Tier B outcomes.
//!
//! Everything here **reads**: seed markers and the `events` log through
//! `tadpole_core::deps::status`, which takes no lock, follows no symlink and writes nothing.
//! No process starts, no package manager runs.
//!
//! **The space scan.** A cloned `node_modules` shows as "shared" only if the seed it was cloned
//! from is one of the owners in the same scan (design 6.3): otherwise the blocks look held
//! outside the scan. [`plan`] returns the seeds directory as an extra tree and the extra file
//! budget the dependency directories need, because one scan visits every file of the main
//! checkout, the seed and each clone and the old fixed budget (`MAX_FILES`) would be spent by
//! the second worktree of the repository Tier B exists for.
//!
//! **No wire change.** The schema is frozen: [`counts`] is not on the wire (a field for it is
//! CR-DEPS-2, drafted, not made). `tadpole deps status` prints the same numbers locally.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::SystemTime;

use tadpole_core::deps::status::{self as seed_status, StoreState};
use tadpole_core::space::measure::Tree;

/// The id of the seeds tree in a scan. Worktree ids look like `wt_...`, so it cannot collide.
pub const SEEDS_TREE_ID: &str = "deps:seeds";

/// The most files the dependency allowance may add to one scan.
///
/// **Measured** (one run, release build, 100,000 small files per tree, the others APFS clones
/// of it, scan at background priority, host load average about 5, 2026-12-08; reproduce with
/// `scan_rate_of_dependency_files` in `space_report.rs`): 1 tree 13.9 s (7.2k files/s), 2 trees
/// 32.5 s (6.2k/s), 4 trees 88.7 s (4.5k/s), 6 trees 150.5 s (4.0k/s). The rate falls as trees
/// are added. So the cost of a scan is about 0.15 to 0.25 ms per file and **grows faster than
/// the file count**: the allowance is a latency bound, not only a memory one. 200,000 extra
/// files (about 400,000 in all) is the most this item allows; at the measured rates that is a
/// scan of roughly 45 to 90 s, which is longer than the CLI's 30 s reply wait, so the first
/// list call of such a repository can time out on the client while the scan finishes and is
/// cached (the next call reads the cache). [measured rates; the 45 to 90 s is modeled from them]
/// Above the cap the repository is "not measured", as before Tier B.
pub const DEP_FILES_CAP: u64 = 200_000;

/// What a scan adds when the repository has seeds.
#[derive(Debug, Clone)]
pub struct Plan {
    /// The seeds directory, measured as one more owner.
    pub tree: Tree,
    /// Files added to the scan's budget (never more than [`DEP_FILES_CAP`]).
    pub extra_files: u64,
}

/// The extra file budget for dependency directories: every seed's files once, plus one more
/// copy of the largest seed for each worktree (`worktrees` counts the main checkout, which
/// the registry lists with the linked ones). An over-estimate by design: the scan itself
/// enforces the real budget, this only decides how much it may spend.
pub fn allowance(seed_entries: &[u64], worktrees: usize) -> u64 {
    let all = seed_entries.iter().fold(0u64, |a, e| a.saturating_add(*e));
    let largest = seed_entries.iter().copied().max().unwrap_or(0);
    all.saturating_add(largest.saturating_mul(worktrees as u64))
        .min(DEP_FILES_CAP)
}

/// The seeds tree and budget for a repository, or `None` when it has no complete seed (then
/// the scan is exactly what it was before Tier B).
pub fn plan(common_dir: &Path, worktrees: usize) -> Option<Plan> {
    let (state, seeds, _) = seed_status::seeds(common_dir);
    if state != StoreState::Present || seeds.is_empty() {
        return None;
    }
    let entries: Vec<u64> = seeds.iter().map(|s| s.entries).collect();
    Some(Plan {
        tree: Tree {
            id: SEEDS_TREE_ID.to_owned(),
            root: tadpole_core::deps::stage::Store::new(common_dir).seeds(),
        },
        extra_files: allowance(&entries, worktrees),
    })
}

/// Tier B outcome counts for one repository, in the shape of the coverage screen's counts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DepsCounts {
    pub seeded: u64,
    pub materialized: u64,
    pub published_partial: u64,
    pub rolled_back: u64,
    pub refused: u64,
    /// Refused attempts by design 4.6 reason code.
    pub refusals: BTreeMap<String, u64>,
}

/// Counts from `<common>/tadpole/deps/events`. All zero when there is no store or log.
// Used by T2c once CR-DEPS-2 gives it a place on the wire; tested here.
#[allow(dead_code)]
pub fn counts(common_dir: &Path, now: SystemTime) -> DepsCounts {
    let ev = seed_status::status(common_dir, now).events;
    DepsCounts {
        seeded: ev.outcome("seeded"),
        materialized: ev.outcome("materialized"),
        published_partial: ev.outcome("published_partial"),
        rolled_back: ev.outcome("rolled_back"),
        refused: ev.outcome("refused"),
        refusals: ev.refusals,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tadpole_core::deps::events::{self, Event, Kind};
    use tadpole_core::deps::stage::Store;

    fn seed_dir_with_marker(common: &Path, key: &str, entries: u64) {
        let s = Store::new(common);
        s.ensure().unwrap();
        let dir = s.seed_dir(key);
        fs::create_dir_all(dir.join("tree/node_modules")).unwrap();
        let marker = serde_json::json!({
            "version": 1, "key": {}, "key_hash": key, "targets": ["node_modules"],
            "shape_hash": "s", "target_shapes": {"node_modules": "s"}, "content_hash": "c",
            "entries": entries, "bytes": 10, "end_artefact": "e",
            "check": {"exit": 0, "flags": []}, "source_id": "x", "created_unix": 1,
            "node_version": "v20", "pm_version": "10", "tool": "t",
        });
        fs::write(dir.join("marker.json"), marker.to_string()).unwrap();
    }

    #[test]
    fn allowance_covers_the_seed_the_checkout_and_every_worktree() {
        // The design's smaller spike repository has 52,939 files: the main checkout and two
        // worktrees (3 listed) plus the seed are 4 copies, 211,756 files: the allowance is the
        // cap, and the base budget (200,000) makes up the rest.
        assert_eq!(allowance(&[52_939], 3), DEP_FILES_CAP);
        let copies: u64 = [52_939u64; 4].iter().sum();
        assert!(copies <= 200_000 + allowance(&[52_939], 3));
        assert_eq!(allowance(&[10_000], 3), 40_000);
        assert_eq!(allowance(&[], 3), 0);
        // Two seeds: both exist once, clones are of the larger.
        assert_eq!(allowance(&[10, 30], 2), 40 + 30 * 2);
    }

    #[test]
    fn allowance_is_capped_and_cannot_overflow() {
        assert_eq!(allowance(&[150_000], 3), DEP_FILES_CAP);
        assert_eq!(allowance(&[u64::MAX, u64::MAX], usize::MAX), DEP_FILES_CAP);
    }

    #[test]
    fn a_repository_without_a_complete_seed_has_no_plan() {
        let d = tempfile::tempdir().unwrap();
        assert!(plan(d.path(), 3).is_none(), "no store");
        Store::new(d.path()).ensure().unwrap();
        assert!(plan(d.path(), 3).is_none(), "store, no seed");
        fs::create_dir_all(Store::new(d.path()).partial_dir(&"a".repeat(64))).unwrap();
        assert!(plan(d.path(), 3).is_none(), "a partial seed is not a seed");
    }

    #[test]
    fn a_seed_makes_the_seeds_directory_an_owner_with_a_budget() {
        let d = tempfile::tempdir().unwrap();
        seed_dir_with_marker(d.path(), &"a".repeat(64), 150_000);
        let p = plan(d.path(), 2).expect("a plan");
        assert_eq!(p.tree.id, SEEDS_TREE_ID);
        assert_eq!(p.tree.root, d.path().join("tadpole/deps/seeds"));
        assert_eq!(p.extra_files, DEP_FILES_CAP.min(150_000 * 3));
    }

    #[test]
    fn a_small_seed_budget_counts_one_extra_copy_per_worktree() {
        // A seed too small for DEP_FILES_CAP to mask the count: 2 listed worktrees (the main
        // checkout and one linked worktree) are one seed copy plus one clone per worktree, 30.
        // An off-by-one worktree count would make this 40.
        let d = tempfile::tempdir().unwrap();
        seed_dir_with_marker(d.path(), &"b".repeat(64), 10);
        let p = plan(d.path(), 2).expect("a plan");
        assert_eq!(p.extra_files, 30);
    }

    #[test]
    fn counts_read_the_events_log() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(counts(d.path(), SystemTime::now()), DepsCounts::default());
        let s = Store::new(d.path());
        s.ensure().unwrap();
        for (outcome, reason) in [
            ("seeded", None),
            ("materialized", None),
            ("materialized", None),
            ("published_partial", None),
            ("rolled_back", Some("pm_check_failed")),
            ("refused", Some("scripts_needed")),
            ("refused", Some("scripts_needed")),
            ("swept", None),
        ] {
            let mut e = Event::new(Kind::Materialize, outcome);
            e.reason = reason.map(str::to_owned);
            events::append(&s.events_file(), &e, 1).unwrap();
        }
        let c = counts(d.path(), SystemTime::now());
        assert_eq!(
            (
                c.seeded,
                c.materialized,
                c.published_partial,
                c.rolled_back,
                c.refused
            ),
            (1, 2, 1, 1, 2)
        );
        assert_eq!(c.refusals.get("scripts_needed"), Some(&2));
        assert_eq!(c.refusals.len(), 1);
    }
}
