//! Bounded, on-demand space measurement of a set of worktrees (backlog item 4.1).
//!
//! Wraps [`Inventory`] (E24) for the daemon: one call measures every worktree of one
//! repository together, because the main checkout has to be scanned as an owner or every
//! clone would look externally held. The result is a [`SpaceState`] per tree:
//!
//! - [`SpaceState::Measured`]: numbers from the filesystem. Files with no trustworthy
//!   physical extents are counted in `unmeasurable_files` and are in no byte field
//!   (an empty file is not one of them: it holds no bytes, #215 and #228)
//!   (D3c's Unmeasurable slot). A volume that gives no extents at all therefore yields
//!   `Measured` with every file unmeasurable and zero bytes: honest, not a measured zero.
//!   Bytes the scan sees as private but no kernel clone signal could check (a volume
//!   without the APFS clone attributes) are in `uncertain_bytes`, never in private or
//!   reclaimable and never dropped (#508).
//! - [`SpaceState::NotMeasured`]: nothing is known (the tree is missing, the budget was
//!   exceeded, the scan failed). Never reported as zero bytes.
//!
//! Scope: each tree is walked with `read_dir`/`file_type` (symlinks are not entered and
//! not opened with `O_NOFOLLOW`), only below its own root, skipping a top-level `.git`
//! and any other tree's root nested inside it. Work is bounded by
//! [`MeasureOptions::max_files`] per call. Reading never touches file contents.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

use super::inventory::{Inventory, InventoryError, OwnerSpec, ScanOptions, UnmeasurableReason};

/// One tree to measure. `id` is the caller's key in the result.
#[derive(Debug, Clone)]
pub struct Tree {
    pub id: String,
    pub root: PathBuf,
}

#[derive(Debug, Clone)]
pub struct MeasureOptions {
    /// Regular files one call may visit across all trees; more and every tree of the
    /// call is [`NotMeasured::TooLarge`].
    pub max_files: u64,
    /// Lower the scanning thread's priority (see `ScanOptions::background_io`).
    pub background_io: bool,
}

impl Default for MeasureOptions {
    fn default() -> Self {
        Self {
            max_files: 200_000,
            background_io: true,
        }
    }
}

/// Numbers for one tree, taken from the volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Measured {
    /// Bytes this tree uses that deleting it would not free (shared with another tree or
    /// held outside the scan).
    pub shared_bytes: u64,
    /// Bytes only this tree references (including blocks shared only between its own files).
    pub private_bytes: u64,
    /// Bytes freed by removing this tree alone, as far as the volume proves it. A
    /// lower bound when `unmeasurable_files > 0` or `uncertain_bytes > 0`.
    pub reclaimable_bytes: u64,
    /// Bytes only this tree references as far as the scan can see, but which no
    /// kernel signal could check against copies outside the scan (the APFS clone
    /// attributes were unavailable, as on a non-APFS volume). Removing the tree may
    /// or may not free them, so they are in neither `private_bytes` nor
    /// `reclaimable_bytes`, and never silently dropped (#508).
    pub uncertain_bytes: u64,
    /// Files in none of the byte fields (compressed, sparse, unreadable, changed; not empty files).
    pub unmeasurable_files: u64,
    /// Upper bound on what those files occupy, for display only.
    pub unmeasurable_upper_bound_bytes: u64,
}

impl Measured {
    /// `reclaimable_bytes` plus the bytes whose fate cannot be told: at most this
    /// much is freed by removing the tree (`unmeasurable_files` aside).
    pub fn reclaimable_upper_bound_bytes(&self) -> u64 {
        self.reclaimable_bytes + self.uncertain_bytes
    }
}

/// Why nothing is known about a tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotMeasured {
    /// The root does not exist, is not a directory, or is a symlink.
    Missing,
    /// The call would have visited more than `limit` files.
    TooLarge { limit: u64 },
    /// The scan failed (I/O error text, no paths).
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpaceState {
    Measured(Measured),
    NotMeasured(NotMeasured),
}

/// Measure `trees` (one repository's worktrees, main checkout included). Every input id
/// is in the result. Trees on different volumes are scanned separately, since physical
/// offsets of different devices cannot be compared.
pub fn measure(trees: &[Tree], opts: &MeasureOptions) -> BTreeMap<String, SpaceState> {
    measure_scan(trees, opts, true)
}

/// [`measure`], with the kernel clone signals switchable: tests turn them off to see
/// what a volume without them reports.
fn measure_scan(
    trees: &[Tree],
    opts: &MeasureOptions,
    kernel_clone_signals: bool,
) -> BTreeMap<String, SpaceState> {
    let mut out = BTreeMap::new();
    let mut groups: BTreeMap<u64, Vec<&Tree>> = BTreeMap::new();
    for t in trees {
        // `symlink_metadata`: a symlinked root is not entered.
        match fs::symlink_metadata(&t.root) {
            Ok(m) if m.is_dir() => groups.entry(m.dev()).or_default().push(t),
            _ => {
                out.insert(t.id.clone(), SpaceState::NotMeasured(NotMeasured::Missing));
            }
        }
    }
    let mut budget = opts.max_files;
    for group in groups.values() {
        let specs: Vec<OwnerSpec> = group
            .iter()
            .map(|t| {
                let mut spec = OwnerSpec::tree(t.id.clone(), t.root.clone());
                spec.skip_dirs = group
                    .iter()
                    .filter(|o| o.root != t.root && o.root.starts_with(&t.root))
                    .map(|o| o.root.clone())
                    .collect();
                spec
            })
            .collect();
        let scan = ScanOptions {
            background_io: opts.background_io,
            max_files: Some(budget),
            kernel_clone_signals,
            ..ScanOptions::default()
        };
        match Inventory::scan(&specs, &scan) {
            Ok(inv) => {
                budget = budget.saturating_sub(inv.stats().files_seen);
                for (ix, (id, rep)) in inv.owner_ids().iter().zip(inv.owner_reports()).enumerate() {
                    // An empty file holds no bytes: nothing about it is unknown, so it is
                    // not "could not be measured" (#215, #228). One with blocks allocated
                    // stays in the count, because those bytes are unaccounted for.
                    let empty = inv
                        .unmeasurable()
                        .iter()
                        .filter(|u| {
                            u.owner == ix
                                && u.reason == UnmeasurableReason::ZeroLength
                                && u.allocated_bytes == 0
                        })
                        .count();
                    out.insert(
                        id.clone(),
                        SpaceState::Measured(Measured {
                            shared_bytes: rep.shared_bytes(),
                            // Blocks several files of this tree share and nothing else
                            // references are this tree's own bytes too.
                            private_bytes: rep.private_bytes + rep.shared_within_bytes,
                            reclaimable_bytes: rep.reclaim_bytes(),
                            uncertain_bytes: rep.uncertain_bytes,
                            unmeasurable_files: rep.unmeasurable_files.saturating_sub(empty) as u64,
                            unmeasurable_upper_bound_bytes: rep.unmeasurable_allocated_bytes,
                        }),
                    );
                }
            }
            Err(e) => {
                let why = match e {
                    InventoryError::TooManyFiles { .. } => {
                        budget = 0;
                        NotMeasured::TooLarge {
                            limit: opts.max_files,
                        }
                    }
                    // The error text of an I/O failure carries a path; keep only the cause.
                    InventoryError::Io(_, io) => NotMeasured::Failed(io.kind().to_string()),
                    InventoryError::MixedVolumes { .. } => {
                        NotMeasured::Failed("trees on different volumes".to_owned())
                    }
                    InventoryError::DuplicateOwner(_) => {
                        NotMeasured::Failed("duplicate tree id".to_owned())
                    }
                };
                for t in group {
                    out.insert(t.id.clone(), SpaceState::NotMeasured(why.clone()));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::space::testutil::{clone_path, noise, write_synced};
    use std::fs;
    use std::path::Path;
    use tadpole_conformance::physical::{cohort, volume_block_size, IsolatedVolume};

    fn volume_or_skip(test: &str) -> Option<IsolatedVolume> {
        crate::space::testutil::volume_or_skip(test, 128)
    }

    fn tree(id: &str, root: &Path) -> Tree {
        Tree {
            id: id.into(),
            root: root.to_path_buf(),
        }
    }

    fn measured(map: &BTreeMap<String, SpaceState>, id: &str) -> Measured {
        match &map[id] {
            SpaceState::Measured(m) => *m,
            other => panic!("{id}: expected Measured, got {other:?}"),
        }
    }

    /// main (4 files) cloned into `a` and `b`; `a` gets one private file and an edit.
    fn farm(root: &Path, bs: u64) {
        for (i, rel) in ["f1", "sub/f2", "f3", "f4"].iter().enumerate() {
            write_synced(
                &root.join("main").join(rel),
                &noise((bs * (4 + i as u64)) as usize, 7 + i as u64),
            );
        }
        clone_path(&root.join("main"), &root.join("a"));
        clone_path(&root.join("main"), &root.join("b"));
        write_synced(&root.join("a/own.bin"), &noise((bs * 3) as usize, 99));
        // A private copy in `b` of f3 (new bytes, same name).
        fs::remove_file(root.join("b/f3")).unwrap();
        write_synced(&root.join("b/f3"), &noise((bs * 6) as usize, 98));
    }

    #[test]
    fn clones_report_shared_and_private_equal_to_the_oracle_on_an_isolated_volume() {
        let Some(vol) = volume_or_skip("clones_report_shared_and_private") else {
            return;
        };
        let root = vol.mount_path().join("t");
        let bs = volume_block_size(vol.mount_path()).unwrap();
        farm(&root, bs);
        let trees = [
            tree("main", &root.join("main")),
            tree("a", &root.join("a")),
            tree("b", &root.join("b")),
        ];
        let got = measure(&trees, &MeasureOptions::default());
        assert_eq!(got.len(), 3);

        // Hand-derived: main = f1..f4 = (4+5+6+7)*bs = 22bs; a adds own.bin (3bs); b
        // replaces f3 (6bs) with 6bs of new bytes.
        let a = measured(&got, "a");
        assert_eq!((a.private_bytes, a.shared_bytes), (3 * bs, 22 * bs));
        assert_eq!(a.reclaimable_bytes, 3 * bs);
        let b = measured(&got, "b");
        assert_eq!((b.private_bytes, b.shared_bytes), (6 * bs, 16 * bs));
        assert_eq!(b.reclaimable_bytes, 6 * bs);
        let m = measured(&got, "main");
        assert_eq!((m.private_bytes, m.shared_bytes), (0, 22 * bs));
        assert_eq!(m.reclaimable_bytes, 0);
        for t in [&a, &b, &m] {
            assert_eq!(t.unmeasurable_files, 0);
        }
        // Independent oracle: each tree's footprint is private + shared.
        for (id, got) in [("a", a), ("b", b), ("main", m)] {
            let only = cohort(&[root.join(id)]).unwrap();
            assert_eq!(
                got.private_bytes + got.shared_bytes,
                only.distinct_bytes,
                "{id}: footprint"
            );
        }
        let all = cohort(&[root.join("main"), root.join("a"), root.join("b")]).unwrap();
        assert_eq!(all.distinct_bytes, (22 + 3 + 6) * bs);
    }

    #[test]
    fn blocks_shared_only_inside_one_worktree_count_as_its_private_bytes() {
        let Some(vol) = volume_or_skip("blocks_shared_only_inside_one_worktree") else {
            return;
        };
        let root = vol.mount_path().join("t");
        let bs = volume_block_size(vol.mount_path()).unwrap();
        write_synced(&root.join("wt/orig.bin"), &noise((4 * bs) as usize, 11));
        clone_path(&root.join("wt/orig.bin"), &root.join("wt/copy.bin"));
        write_synced(&root.join("wt/other.bin"), &noise((2 * bs) as usize, 12));
        let got = measure(&[tree("wt", &root.join("wt"))], &MeasureOptions::default());
        let m = measured(&got, "wt");
        // The clone pair holds 4 blocks once; nothing outside this tree references them.
        assert_eq!((m.private_bytes, m.shared_bytes), (6 * bs, 0));
        assert_eq!(m.reclaimable_bytes, 6 * bs);
        let only = cohort(&[root.join("wt")]).unwrap();
        assert_eq!(m.private_bytes + m.shared_bytes, only.distinct_bytes);
    }

    #[test]
    fn a_worktree_nested_in_another_is_not_counted_twice() {
        let Some(vol) = volume_or_skip("a_worktree_nested_in_another") else {
            return;
        };
        let root = vol.mount_path().join("t");
        let bs = volume_block_size(vol.mount_path()).unwrap();
        write_synced(&root.join("main/top.bin"), &noise((2 * bs) as usize, 1));
        write_synced(
            &root.join("main/wt/inner.bin"),
            &noise((5 * bs) as usize, 2),
        );
        let trees = [
            tree("main", &root.join("main")),
            tree("wt", &root.join("main/wt")),
        ];
        let got = measure(&trees, &MeasureOptions::default());
        assert_eq!(measured(&got, "main").private_bytes, 2 * bs);
        assert_eq!(measured(&got, "wt").private_bytes, 5 * bs);
    }

    #[test]
    fn symlinks_are_not_followed_out_of_the_tree() {
        let Some(vol) = volume_or_skip("symlinks_are_not_followed") else {
            return;
        };
        let root = vol.mount_path().join("t");
        let bs = volume_block_size(vol.mount_path()).unwrap();
        write_synced(&root.join("outside/big.bin"), &noise((9 * bs) as usize, 3));
        write_synced(&root.join("wt/own.bin"), &noise(bs as usize, 4));
        std::os::unix::fs::symlink(root.join("outside"), root.join("wt/dir-link")).unwrap();
        std::os::unix::fs::symlink(root.join("outside/big.bin"), root.join("wt/file-link"))
            .unwrap();
        let got = measure(&[tree("wt", &root.join("wt"))], &MeasureOptions::default());
        let m = measured(&got, "wt");
        assert_eq!((m.private_bytes, m.shared_bytes), (bs, 0));
    }

    #[test]
    fn a_symlink_root_is_not_measured() {
        let scratch = tadpole_conformance::fixtures::ScratchDir::new("sp-symroot").unwrap();
        let real = scratch.path().join("real");
        fs::create_dir_all(&real).unwrap();
        std::os::unix::fs::symlink(&real, scratch.path().join("link")).unwrap();
        let got = measure(
            &[tree("l", &scratch.path().join("link"))],
            &MeasureOptions::default(),
        );
        assert_eq!(got["l"], SpaceState::NotMeasured(NotMeasured::Missing));
    }

    #[test]
    fn a_missing_root_is_not_measured_and_does_not_hide_the_others() {
        let Some(vol) = volume_or_skip("a_missing_root") else {
            return;
        };
        let root = vol.mount_path().join("t");
        let bs = volume_block_size(vol.mount_path()).unwrap();
        write_synced(&root.join("here/x.bin"), &noise(bs as usize, 5));
        let got = measure(
            &[
                tree("here", &root.join("here")),
                tree("gone", &root.join("gone")),
            ],
            &MeasureOptions::default(),
        );
        assert_eq!(got["gone"], SpaceState::NotMeasured(NotMeasured::Missing));
        assert_eq!(measured(&got, "here").private_bytes, bs);
    }

    #[test]
    fn over_the_file_budget_nothing_is_reported_as_zero() {
        let scratch = tadpole_conformance::fixtures::ScratchDir::new("sp-budget").unwrap();
        for i in 0..5 {
            write_synced(&scratch.path().join(format!("wt/f{i}")), b"x");
        }
        let opts = MeasureOptions {
            max_files: 3,
            ..MeasureOptions::default()
        };
        let got = measure(&[tree("wt", &scratch.path().join("wt"))], &opts);
        assert_eq!(
            got["wt"],
            SpaceState::NotMeasured(NotMeasured::TooLarge { limit: 3 })
        );
        // At exactly the limit it is measured.
        let opts = MeasureOptions {
            max_files: 5,
            ..MeasureOptions::default()
        };
        let got = measure(&[tree("wt", &scratch.path().join("wt"))], &opts);
        assert!(matches!(got["wt"], SpaceState::Measured(_)));
    }

    #[test]
    fn empty_files_are_not_reported_as_unmeasurable() {
        // #215 and #228: an empty file holds no bytes, so nothing about it is unknown.
        // Superseded: earlier an empty file was counted unmeasurable ("not a measured
        // zero"), which put "N files could not be measured" on every normal repository
        // with a `.gitkeep` or an empty `__init__.py`.
        let scratch = tadpole_conformance::fixtures::ScratchDir::new("sp-empty").unwrap();
        write_synced(&scratch.path().join("wt/empty"), b"");
        write_synced(&scratch.path().join("wt/real.bin"), &vec![7u8; 64 * 1024]);
        let got = measure(
            &[tree("wt", &scratch.path().join("wt"))],
            &MeasureOptions::default(),
        );
        let m = measured(&got, "wt");
        assert_eq!(m.unmeasurable_files, 0, "{m:?}");
        assert_eq!(m.unmeasurable_upper_bound_bytes, 0, "{m:?}");
        assert!(
            m.private_bytes > 0,
            "the real file is still measured: {m:?}"
        );
    }

    #[test]
    fn a_tree_of_only_empty_files_has_nothing_unmeasurable_and_no_bytes() {
        let scratch = tadpole_conformance::fixtures::ScratchDir::new("sp-empty2").unwrap();
        write_synced(&scratch.path().join("wt/empty"), b"");
        let got = measure(
            &[tree("wt", &scratch.path().join("wt"))],
            &MeasureOptions::default(),
        );
        let m = measured(&got, "wt");
        assert_eq!(m.unmeasurable_files, 0);
        assert_eq!(
            (m.private_bytes, m.shared_bytes, m.reclaimable_bytes),
            (0, 0, 0)
        );
    }

    #[test]
    fn bytes_no_kernel_signal_can_vouch_for_are_uncertain_never_a_measured_zero() {
        // #508: with the APFS clone attributes unavailable (a non-APFS volume, say),
        // every sole-owner byte is "cannot tell". It must not vanish and read as a
        // measured 0 reclaimable.
        let scratch = tadpole_conformance::fixtures::ScratchDir::new("sp-uncertain").unwrap();
        write_synced(&scratch.path().join("wt/real.bin"), &noise(64 * 1024, 21));
        let trees = [tree("wt", &scratch.path().join("wt"))];
        let opts = MeasureOptions::default();
        let off = measured(&measure_scan(&trees, &opts, false), "wt");
        assert!(off.uncertain_bytes > 0, "{off:?}");
        assert_eq!(
            (
                off.private_bytes,
                off.reclaimable_bytes,
                off.unmeasurable_files
            ),
            (0, 0, 0),
            "nothing is proven private: {off:?}"
        );
        assert_eq!(
            off.reclaimable_upper_bound_bytes(),
            off.uncertain_bytes,
            "{off:?}"
        );
        // Every byte is in exactly one field: the same tree measured with the
        // signals on accounts for the same bytes.
        let on = measured(&measure(&trees, &opts), "wt");
        assert_eq!(
            on.private_bytes + on.shared_bytes + on.uncertain_bytes,
            off.private_bytes + off.shared_bytes + off.uncertain_bytes,
            "on {on:?} off {off:?}"
        );
        assert!(
            on.reclaimable_upper_bound_bytes() >= on.reclaimable_bytes,
            "{on:?}"
        );
    }

    #[test]
    fn trees_on_different_volumes_are_measured_separately() {
        let (Some(v1), Some(v2)) = (
            volume_or_skip("trees_on_different_volumes_1"),
            volume_or_skip("trees_on_different_volumes_2"),
        ) else {
            return;
        };
        let bs = volume_block_size(v1.mount_path()).unwrap();
        write_synced(&v1.mount_path().join("a/x"), &noise(bs as usize, 6));
        write_synced(&v2.mount_path().join("b/y"), &noise((2 * bs) as usize, 7));
        let got = measure(
            &[
                tree("a", &v1.mount_path().join("a")),
                tree("b", &v2.mount_path().join("b")),
            ],
            &MeasureOptions::default(),
        );
        assert_eq!(measured(&got, "a").private_bytes, bs);
        assert_eq!(measured(&got, "b").private_bytes, 2 * bs);
    }
}
