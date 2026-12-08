//! Space numbers for `worktrees.list` and `worktrees.inspect` (backlog item 4.1).
//!
//! The daemon used to answer `0` for every space field, which a reader cannot tell from
//! "no bytes". This module measures with the E24 extent inventory
//! (`treepool_core::space::measure`) and keeps the work cheap:
//!
//! - **On demand, per repository.** A measurement covers all worktrees of one repository
//!   in one scan (the main checkout must be scanned or every clone looks externally
//!   held), and its result is cached for [`CACHE_TTL`] [design choice, not measured]. A
//!   list call for N worktrees scans once; calls inside the window read the cache.
//!   The cache is dropped when the set of worktrees (ids and paths) changes.
//! - **Bounded.** One scan visits at most [`MAX_FILES`] files across the repository
//!   [design choice]; beyond that every worktree of the repository is not measured. A
//!   scan runs at background I/O priority.
//! - **Dependencies (Tier B, T2b).** When the repository has seed directories under
//!   `<git common dir>/treepool/deps/seeds`, they are one more owner in the same scan (so
//!   cloned `node_modules` read as shared) and the file budget grows by an allowance worked
//!   out from the seed markers, capped at `deps_report::DEP_FILES_CAP`. See [`crate::deps_report`].
//! - **Contained.** Only below each worktree's own root; symlinks are neither followed
//!   nor entered; another worktree nested inside one is not counted in it.
//!
//! **Wire encoding of "not measured"** (owner decision in the D3c approval, item 5; no
//! schema change). The schema's `WorktreeSpace` has four required numbers and no state, so:
//!
//! - NOT MEASURED (missing path, over the file budget, I/O failure): every byte field `0`
//!   and `unmeasurable.files` `0`, all zero.
//! - PARTLY measured: the real numbers plus `unmeasurable.files >= 1` and
//!   `allocated_upper_bound_bytes` where known.
//! - Measured: real numbers. A worktree with tracked files has `shared + private > 0` or
//!   `unmeasurable.files > 0`, so all-zero means "not measured" in practice. The one
//!   exception is a truly empty worktree, which is measured and also all-zero.
//!
//! This is the one place that encoding lives ([`wire`]); see docs/gates/evidence/4.1.md.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use treepool_core::space::measure::{measure, MeasureOptions, NotMeasured, SpaceState, Tree};

use crate::deps_report;
use crate::registry::{RepoRecord, WorktreeRecord};

/// How long a repository's measurement is reused.
pub const CACHE_TTL: Duration = Duration::from_secs(30);
/// Files one scan may visit across a repository's worktrees.
pub const MAX_FILES: u64 = 200_000;
/// Repositories kept in the cache before it is cleared.
const MAX_CACHED_REPOS: usize = 64;

/// What identifies a measurement: the worktrees (id, path) it covered.
type SetKey = Vec<(String, PathBuf)>;

struct Entry {
    at: Instant,
    set: SetKey,
    result: BTreeMap<String, SpaceState>,
}

type Clock = Box<dyn Fn() -> Instant + Send + Sync>;
type Scanner = Box<dyn Fn(&[Tree], &MeasureOptions) -> BTreeMap<String, SpaceState> + Send + Sync>;

pub struct SpaceReporter {
    ttl: Duration,
    opts: MeasureOptions,
    clock: Clock,
    scanner: Scanner,
    cache: Mutex<HashMap<PathBuf, Entry>>,
    scans: std::sync::atomic::AtomicU64,
}

impl SpaceReporter {
    pub fn new(ttl: Duration, opts: MeasureOptions) -> Self {
        Self {
            ttl,
            opts,
            clock: Box::new(Instant::now),
            scanner: Box::new(measure),
            cache: Mutex::new(HashMap::new()),
            scans: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// A reporter with an injected clock and scanner, so tests can make a scan outlast
    /// the TTL without waiting.
    #[cfg(test)]
    fn with_hooks(ttl: Duration, opts: MeasureOptions, clock: Clock, scanner: Scanner) -> Self {
        Self {
            clock,
            scanner,
            ..Self::new(ttl, opts)
        }
    }

    /// Scans done so far (tests assert on this instead of clocks).
    #[cfg(test)]
    fn scans(&self) -> u64 {
        self.scans.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The state of `wanted` among `siblings` (all worktrees of `repo`, `wanted` included).
    ///
    /// The cache is stamped when the scan **completes**, not when it starts: a scan that
    /// outlasts the TTL is still reusable by the next sibling of the same list call, so one
    /// list is one scan per repository, never one per worktree.
    pub fn state_of(
        &self,
        repo: &RepoRecord,
        siblings: &[WorktreeRecord],
        wanted: &WorktreeRecord,
    ) -> SpaceState {
        let mut trees: Vec<Tree> = siblings
            .iter()
            .map(|w| Tree {
                id: w.id.as_str().to_owned(),
                root: w.path.clone(),
            })
            .collect();
        // Tier B (design 6.3): the seeds are one more owner of the same scan, or every cloned
        // dependency directory would look held outside it, and the dependency files get their
        // own extra budget. No seed: nothing is added and the scan is what it always was.
        let mut opts = self.opts.clone();
        if let Some(plan) = deps_report::plan(&repo.common_dir, siblings.len()) {
            opts.max_files = opts.max_files.saturating_add(plan.extra_files);
            trees.push(plan.tree);
        }
        let mut set: SetKey = trees
            .iter()
            .map(|t| (t.id.clone(), t.root.clone()))
            .collect();
        set.sort();
        let mut cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        let now = (self.clock)();
        let fresh = cache.get(&repo.common_dir).is_some_and(|e| {
            e.set == set
                && now
                    .checked_duration_since(e.at)
                    .is_some_and(|d| d < self.ttl)
        });
        if !fresh {
            if cache.len() >= MAX_CACHED_REPOS {
                cache.clear();
            }
            self.scans
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let mut result = (self.scanner)(&trees, &opts);
            result.remove(deps_report::SEEDS_TREE_ID);
            cache.insert(
                repo.common_dir.clone(),
                Entry {
                    at: (self.clock)(),
                    set,
                    result,
                },
            );
        }
        cache
            .get(&repo.common_dir)
            .and_then(|e| e.result.get(wanted.id.as_str()).cloned())
            .unwrap_or(SpaceState::NotMeasured(NotMeasured::Missing))
    }
}

fn reporter() -> &'static SpaceReporter {
    static R: OnceLock<SpaceReporter> = OnceLock::new();
    R.get_or_init(|| {
        SpaceReporter::new(
            CACHE_TTL,
            MeasureOptions {
                max_files: MAX_FILES,
                background_io: true,
            },
        )
    })
}

/// The `space` object of one worktree. `siblings` is every worktree of the repository.
pub fn space_value(
    repo: &RepoRecord,
    siblings: &[WorktreeRecord],
    wanted: &WorktreeRecord,
) -> Value {
    wire(&reporter().state_of(repo, siblings, wanted))
}

/// The one place "not measured" is encoded for the wire (see the module docs).
pub fn wire(state: &SpaceState) -> Value {
    match state {
        SpaceState::Measured(m) => json!({
            "shared_bytes": m.shared_bytes,
            "private_bytes": m.private_bytes,
            "estimated_reclaimable_bytes": m.reclaimable_bytes,
            "unmeasurable": {
                "files": m.unmeasurable_files,
                "allocated_upper_bound_bytes": m.unmeasurable_upper_bound_bytes,
            },
        }),
        // All zero: see the module docs. Deliberately the same value as a truly empty tree.
        SpaceState::NotMeasured(_) => json!({
            "shared_bytes": 0,
            "private_bytes": 0,
            "estimated_reclaimable_bytes": 0,
            "unmeasurable": { "files": 0, "allocated_upper_bound_bytes": 0 },
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{Availability, Head, Management, Presence, WorktreeId};
    use treepool_core::space::measure::Measured;
    use treepool_core::types::{BackendId, CommitId, Coverage, RepoId, VolumeId};

    fn wt(id: &str, path: &std::path::Path) -> WorktreeRecord {
        WorktreeRecord {
            id: WorktreeId::new(id.to_owned()),
            repo: RepoId::new("repo_x".to_owned()),
            path: path.to_path_buf(),
            admin_id: String::new(),
            head: Head::Detached(CommitId::new("0".repeat(40))),
            backend: BackendId::new("plain".to_owned()),
            coverage: Coverage::Unmanaged,
            presence: Presence::Present,
            last_activity: None,
        }
    }

    fn repo(dir: &std::path::Path) -> RepoRecord {
        RepoRecord {
            id: RepoId::new("repo_x"),
            display_name: "x".into(),
            common_dir: dir.join("common"),
            primary_path: dir.to_path_buf(),
            volume: VolumeId(1),
            backend: BackendId::new("clone"),
            management: Management::Enabled,
            availability: Availability::Available,
        }
    }

    #[test]
    fn measured_values_go_to_the_wire_unchanged() {
        let v = wire(&SpaceState::Measured(Measured {
            shared_bytes: 5,
            private_bytes: 7,
            reclaimable_bytes: 9,
            unmeasurable_files: 2,
            unmeasurable_upper_bound_bytes: 4096,
        }));
        assert_eq!(
            v,
            json!({"shared_bytes": 5, "private_bytes": 7, "estimated_reclaimable_bytes": 9,
                   "unmeasurable": {"files": 2, "allocated_upper_bound_bytes": 4096}})
        );
    }

    fn all_zero(v: &Value) -> bool {
        v["shared_bytes"] == 0
            && v["private_bytes"] == 0
            && v["estimated_reclaimable_bytes"] == 0
            && v["unmeasurable"]["files"] == 0
            && v["unmeasurable"]["allocated_upper_bound_bytes"] == 0
    }

    #[test]
    fn not_measured_is_all_zero_whatever_the_reason() {
        for why in [
            NotMeasured::Missing,
            NotMeasured::TooLarge { limit: 1 },
            NotMeasured::Failed("x".into()),
        ] {
            assert!(all_zero(&wire(&SpaceState::NotMeasured(why))));
        }
    }

    #[test]
    fn a_measured_worktree_with_files_never_serializes_as_all_zero() {
        // Partly measured: no measurable bytes, but unmeasurable files are said.
        let only_unmeasurable = wire(&SpaceState::Measured(Measured {
            unmeasurable_files: 3,
            ..Measured::default()
        }));
        assert!(!all_zero(&only_unmeasurable));
        assert_eq!(only_unmeasurable["unmeasurable"]["files"], 3);
        // Real files on disk, through the reporter and the wire.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("a")).unwrap();
        std::fs::write(dir.path().join("a/f"), vec![1u8; 9000]).unwrap();
        std::fs::write(dir.path().join("a/empty"), b"").unwrap();
        let w = wt("wt_a", &dir.path().join("a"));
        let r = SpaceReporter::new(CACHE_TTL, MeasureOptions::default());
        let st = r.state_of(&repo(dir.path()), std::slice::from_ref(&w), &w);
        assert!(matches!(st, SpaceState::Measured(_)));
        assert!(!all_zero(&wire(&st)), "{st:?}");
        // The documented exception: a truly empty worktree is measured and all-zero.
        assert!(all_zero(&wire(&SpaceState::Measured(Measured::default()))));
    }

    /// A clock tests move by hand, and a scanner that costs `scan_cost` of that time.
    struct Fake {
        base: Instant,
        offset: Mutex<Duration>,
    }

    impl Fake {
        fn advance(&self, d: Duration) {
            *self.offset.lock().unwrap() += d;
        }
        fn now(&self) -> Instant {
            self.base + *self.offset.lock().unwrap()
        }
    }

    fn fake_reporter(ttl: Duration, scan_cost: Duration) -> (std::sync::Arc<Fake>, SpaceReporter) {
        let fake = std::sync::Arc::new(Fake {
            base: Instant::now(),
            offset: Mutex::new(Duration::ZERO),
        });
        let (c, sc) = (fake.clone(), fake.clone());
        let r = SpaceReporter::with_hooks(
            ttl,
            MeasureOptions::default(),
            Box::new(move || c.now()),
            Box::new(move |trees, opts| {
                let out = measure(trees, opts);
                sc.advance(scan_cost);
                out
            }),
        );
        (fake, r)
    }

    fn two_worktrees(dir: &std::path::Path) -> (RepoRecord, WorktreeRecord, WorktreeRecord) {
        for n in ["a", "b"] {
            std::fs::create_dir_all(dir.join(n)).unwrap();
            std::fs::write(dir.join(n).join("f"), vec![1u8; 9000]).unwrap();
        }
        (
            repo(dir),
            wt("wt_a", &dir.join("a")),
            wt("wt_b", &dir.join("b")),
        )
    }

    #[test]
    fn one_scan_serves_every_worktree_of_a_repository_until_it_expires_or_changes() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b.clone()];
        let (clock, r) = fake_reporter(Duration::from_secs(10), Duration::ZERO);
        r.state_of(&repo, &both, &a);
        clock.advance(Duration::from_secs(1));
        r.state_of(&repo, &both, &b);
        assert_eq!(r.scans(), 1, "second worktree reads the cache");
        clock.advance(Duration::from_secs(10));
        r.state_of(&repo, &both, &a);
        assert_eq!(r.scans(), 2, "expired");
        clock.advance(Duration::from_secs(1));
        r.state_of(&repo, std::slice::from_ref(&a), &a);
        assert_eq!(r.scans(), 3, "a changed worktree set is a new measurement");
    }

    #[test]
    fn a_scan_that_outlasts_the_ttl_is_still_reused_by_the_next_worktree_of_the_list() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b.clone()];
        // The scan takes three times the TTL on the injected clock.
        let ttl = Duration::from_secs(30);
        let (_clock, r) = fake_reporter(ttl, ttl * 3);
        // One list call: each worktree in turn, as `worktrees_list` renders them.
        for w in [&a, &b, &a, &b] {
            let st = r.state_of(&repo, &both, w);
            assert!(matches!(st, SpaceState::Measured(_)));
        }
        assert_eq!(
            r.scans(),
            1,
            "one scan for the whole list, not one per worktree"
        );
    }

    #[test]
    fn a_measured_tree_with_allocated_blocks_never_reports_zero_private_and_shared() {
        // A file and its own clone: blocks shared only inside the tree (E24 shared_within).
        let dir = tempfile::tempdir().unwrap();
        let w = dir.path().join("w");
        std::fs::create_dir_all(&w).unwrap();
        std::fs::write(w.join("orig"), vec![7u8; 20_000]).unwrap();
        let (s, d) = (w.join("orig"), w.join("copy"));
        let (cs, cd) = (
            std::ffi::CString::new(s.to_str().unwrap()).unwrap(),
            std::ffi::CString::new(d.to_str().unwrap()).unwrap(),
        );
        // SAFETY: valid NUL-terminated paths.
        if unsafe { libc::clonefile(cs.as_ptr(), cd.as_ptr(), 0) } != 0 {
            return; // not APFS: no clones to test
        }
        let rec = wt("wt_w", &w);
        let r = SpaceReporter::new(CACHE_TTL, MeasureOptions::default());
        let v = wire(&r.state_of(&repo(dir.path()), std::slice::from_ref(&rec), &rec));
        assert!(
            v["private_bytes"].as_u64().unwrap() + v["shared_bytes"].as_u64().unwrap() > 0,
            "{v}"
        );
    }

    #[test]
    fn a_missing_worktree_is_not_measured_and_names_no_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let repo = repo(dir.path());
        let gone = wt("wt_gone", &dir.path().join("gone"));
        let r = SpaceReporter::new(CACHE_TTL, MeasureOptions::default());
        let st = r.state_of(&repo, std::slice::from_ref(&gone), &gone);
        assert_eq!(st, SpaceState::NotMeasured(NotMeasured::Missing));
    }

    // ---- Tier B (T2b): seeds in the scan and the dependency file budget ----

    fn write_seed(common: &std::path::Path, key: &str, entries: u64) -> PathBuf {
        let store = treepool_core::deps::stage::Store::new(common);
        store.ensure().unwrap();
        let dir = store.seed_dir(key);
        std::fs::create_dir_all(dir.join("tree")).unwrap();
        let marker = json!({
            "version": 1, "key": {}, "key_hash": key, "targets": ["node_modules"],
            "shape_hash": "s", "target_shapes": {"node_modules": "s"}, "content_hash": "c",
            "entries": entries, "bytes": 1, "end_artefact": "e",
            "check": {"exit": 0, "flags": []}, "source_id": "x", "created_unix": 1,
            "node_version": "v20", "pm_version": "10", "tool": "t",
        });
        std::fs::write(dir.join("marker.json"), marker.to_string()).unwrap();
        dir
    }

    fn clone_dir(src: &std::path::Path, dst: &std::path::Path) -> bool {
        let (cs, cd) = (
            std::ffi::CString::new(src.to_str().unwrap()).unwrap(),
            std::ffi::CString::new(dst.to_str().unwrap()).unwrap(),
        );
        // SAFETY: valid NUL-terminated paths.
        unsafe { libc::clonefile(cs.as_ptr(), cd.as_ptr(), 0) == 0 }
    }

    /// The tree ids and file budget of each scan a recording reporter made.
    type Seen = std::sync::Arc<Mutex<Vec<(Vec<String>, u64)>>>;

    /// A reporter whose scanner records the tree ids and the file budget of each scan.
    fn recording_reporter() -> (Seen, SpaceReporter) {
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let s2 = seen.clone();
        let r = SpaceReporter::with_hooks(
            CACHE_TTL,
            MeasureOptions {
                max_files: MAX_FILES,
                background_io: false,
            },
            Box::new(Instant::now),
            Box::new(move |trees, opts| {
                s2.lock()
                    .unwrap()
                    .push((trees.iter().map(|t| t.id.clone()).collect(), opts.max_files));
                BTreeMap::new()
            }),
        );
        (seen, r)
    }

    #[test]
    fn without_a_seed_the_scan_is_exactly_what_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let (seen, r) = recording_reporter();
        r.state_of(&repo, &[a, b], &repo_wt(&repo));
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, vec!["wt_a".to_owned(), "wt_b".to_owned()]);
        assert_eq!(seen[0].1, MAX_FILES, "no extra budget");
    }

    fn repo_wt(_r: &RepoRecord) -> WorktreeRecord {
        wt("wt_a", std::path::Path::new("/nonexistent/a"))
    }

    #[test]
    fn a_seed_is_one_more_owner_and_a_150k_file_seed_raises_the_budget_to_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        // The marker of a seed of 150,000 entries (the size the design cares about); the
        // scan itself is recorded, not run.
        write_seed(&repo.common_dir, &"a".repeat(64), 150_000);
        let (seen, r) = recording_reporter();
        r.state_of(&repo, &[a.clone(), b], &a);
        let seen = seen.lock().unwrap();
        assert_eq!(
            seen[0].0,
            vec![
                "wt_a".to_owned(),
                "wt_b".to_owned(),
                deps_report::SEEDS_TREE_ID.to_owned()
            ]
        );
        // 150,000 x (1 seed + 3 copies) is over the cap: the budget is the base plus the cap.
        assert_eq!(seen[0].1, MAX_FILES + deps_report::DEP_FILES_CAP);
    }

    #[test]
    fn a_seed_appearing_invalidates_the_cached_scan() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, a, b) = two_worktrees(dir.path());
        let both = [a.clone(), b];
        let (_seen, r) = recording_reporter();
        r.state_of(&repo, &both, &a);
        r.state_of(&repo, &both, &a);
        assert_eq!(r.scans(), 1);
        write_seed(&repo.common_dir, &"a".repeat(64), 10);
        r.state_of(&repo, &both, &a);
        assert_eq!(r.scans(), 2, "the owner set changed: new measurement");
    }

    /// Real files: a worktree set that is over the old budget is measured once the seed's
    /// markers grant the allowance, and a seed plus two clones classify correctly.
    #[test]
    fn a_seed_and_two_clones_are_shared_and_a_scan_over_the_old_budget_is_measured() {
        let dir = tempfile::tempdir().unwrap();
        let repo = repo(dir.path());
        // The seed: 30 files of 20,000 bytes each.
        let key = "a".repeat(64);
        let seed = write_seed(&repo.common_dir, &key, 30);
        let src = seed.join("tree/node_modules");
        std::fs::create_dir_all(&src).unwrap();
        for i in 0..30 {
            std::fs::write(src.join(format!("f{i}")), vec![i as u8 + 1; 20_000]).unwrap();
        }
        let mut wts = Vec::new();
        for n in ["a", "b"] {
            let w = dir.path().join(n);
            std::fs::create_dir_all(&w).unwrap();
            std::fs::write(w.join("tracked.txt"), vec![9u8; 5_000]).unwrap();
            if !clone_dir(&src, &w.join("node_modules")) {
                return; // not APFS: no clones to classify
            }
            wts.push(wt(&format!("wt_{n}"), &w));
        }
        // A third worktree with its own, independent install: its bytes are private.
        let c = dir.path().join("c");
        std::fs::create_dir_all(c.join("node_modules")).unwrap();
        for i in 0..30 {
            std::fs::write(
                c.join("node_modules").join(format!("g{i}")),
                vec![200 - i as u8; 20_000],
            )
            .unwrap();
        }
        wts.push(wt("wt_c", &c));

        // Old budget would be 40 files: 3 worktrees alone visit 61 and the seed 30 more.
        let opts = MeasureOptions {
            max_files: 40,
            background_io: false,
        };
        let r = SpaceReporter::new(CACHE_TTL, opts.clone());
        let a = r.state_of(&repo, &wts, &wts[0]);
        let b = r.state_of(&repo, &wts, &wts[1]);
        let c = r.state_of(&repo, &wts, &wts[2]);
        let (SpaceState::Measured(a), SpaceState::Measured(b), SpaceState::Measured(c)) = (a, b, c)
        else {
            panic!("expected measured");
        };
        // The clones: their dependency bytes are held by the seed and each other.
        assert!(a.shared_bytes >= 30 * 20_000, "{a:?}");
        assert!(b.shared_bytes >= 30 * 20_000, "{b:?}");
        assert!(
            a.private_bytes < 30 * 20_000 && b.private_bytes < 30 * 20_000,
            "{a:?} {b:?}"
        );
        assert_eq!(a.reclaimable_bytes, a.private_bytes, "{a:?}");
        // The independent install is private.
        assert!(c.private_bytes >= 30 * 20_000, "{c:?}");
        assert_eq!(c.shared_bytes, 0, "{c:?}");

        // And without a seed in the picture the same budget is "too large" (the old
        // behaviour this item fixes): remove the marker so no plan is made.
        std::fs::remove_file(seed.join("marker.json")).unwrap();
        let r2 = SpaceReporter::new(CACHE_TTL, opts);
        assert_eq!(
            r2.state_of(&repo, &wts, &wts[0]),
            SpaceState::NotMeasured(NotMeasured::TooLarge { limit: 40 })
        );
    }

    /// How long does a scan of dependency-sized trees take? Run by hand, once, to set
    /// `deps_report::DEP_FILES_CAP` (the numbers are in that constant's documentation):
    /// `cargo test --release -p treepool-daemon scan_rate -- --ignored --nocapture`.
    #[test]
    #[ignore = "measurement, creates 100,000 files"]
    fn scan_rate_of_dependency_files() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("src");
        for d in 0..100 {
            let p = base.join(format!("pkg{d}"));
            std::fs::create_dir_all(&p).unwrap();
            for f in 0..1000 {
                std::fs::write(p.join(format!("f{f}.js")), vec![(f % 250) as u8 + 1; 3000])
                    .unwrap();
            }
        }
        let mut trees = vec![Tree {
            id: "t0".into(),
            root: base.clone(),
        }];
        for i in 1..=5 {
            let dst = dir.path().join(format!("c{i}"));
            assert!(clone_dir(&base, &dst), "needs APFS");
            trees.push(Tree {
                id: format!("t{i}"),
                root: dst,
            });
        }
        for n in [1usize, 2, 4, 6] {
            let started = Instant::now();
            let out = measure(
                &trees[..n],
                &MeasureOptions {
                    max_files: u64::MAX,
                    background_io: true,
                },
            );
            let secs = started.elapsed().as_secs_f64();
            let files = 100_000 * n as u64;
            println!(
                "SCAN trees={n} files={files} secs={secs:.2} files_per_sec={:.0} measured={}",
                files as f64 / secs,
                out.values().all(|s| matches!(s, SpaceState::Measured(_)))
            );
        }
    }
}
