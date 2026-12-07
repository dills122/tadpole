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
        let mut set: SetKey = siblings
            .iter()
            .map(|w| (w.id.as_str().to_owned(), w.path.clone()))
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
            let trees: Vec<Tree> = siblings
                .iter()
                .map(|w| Tree {
                    id: w.id.as_str().to_owned(),
                    root: w.path.clone(),
                })
                .collect();
            self.scans
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let result = (self.scanner)(&trees, &self.opts);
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
}
