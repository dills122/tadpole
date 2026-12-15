//! Low-space policy (backlog item 4.2; owner decision [S43], scenario S11).
//!
//! **Warn by default. An optional minimum free-space setting per volume declines new
//! managed worktrees below the limit. Running tasks continue.** This module is the pure
//! decision: given the stored `app.low_space` setting, a volume's free bytes and what one
//! new checkout could cost, answer [`Decision::Allow`], [`Decision::Warn`] or
//! [`Decision::Decline`]. It reads no settings, asks the kernel for nothing and changes
//! nothing, so the caller (the create path, later) owns the I/O.
//!
//! # Rules
//!
//! | Setting | Free space after the request | Answer |
//! |---|---|---|
//! | `warn` (the default) | below the volume's minimum, or the request does not fit | `Warn`, request proceeds |
//! | `decline`, volume has a minimum | below that minimum | `Decline` with [`Declined`] |
//! | `decline`, volume has **no** minimum | the request does not fit | `Warn` (no numeric reserve is selected, so there is nothing to decline against) |
//! | any | free space unknown | `Warn(FreeUnknown)`: never declines on a number it does not have |
//! | any | at or above the minimum, and it fits | `Allow` |
//!
//! "After the request" means `free - needed - in_flight`; the minimum is a floor, so
//! exactly equal is allowed. `in_flight` is the worst-case bytes of requests this module
//! already admitted that have not yet written their data: without it, a burst of requests
//! all read the same free number and all pass.
//!
//! **Worst case for a request that is not a managed clone.** What a request costs depends
//! on how it is served. A managed clone costs only [`Path::Managed`]'s estimate [modeled,
//! caller-supplied]. A request that plain Git will run (a *delegated* one) or that the
//! service never saw (a *missed* one) writes a whole checkout, and nothing shares bytes
//! with the source. [`Path::Whole`] therefore counts the **whole checkout** as the need;
//! it is an upper bound on purpose. [`checkout_upper_bound`] computes that bound.
//!
//! **Never silent, never retroactive.** A decline is a typed error ([`Declined`], wire
//! kind `low_space`) with the numbers in it, never a quiet fallback to plain Git. This
//! module has no way to stop, pause or remove anything, so running tasks are untouched
//! by construction; it answers about *new* requests only.
//!
//! Not done here: the call site, the volume's free reading and the reserve are the
//! caller's. No numeric reserve is selected by the owner.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path as FsPath, PathBuf};

use serde_json::{json, Value};
use tadpole_core::types::VolumeId;

/// How the stored setting reacts below a minimum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Warn,
    Decline,
}

/// Why a request is not a managed clone, for the message and the evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whole {
    /// The shim saw it and handed it to plain Git.
    Delegated,
    /// The service never saw it (a launcher bypassed the shim).
    Missed,
}

/// How one request would be served, and so what it can cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Path {
    /// A managed clone: costs this estimate [modeled, from the caller].
    Managed { estimate_bytes: u64 },
    /// Plain Git or an unseen creation: a whole checkout, as the worst case.
    Whole { checkout_bytes: u64, because: Whole },
}

impl Path {
    fn needed(self) -> u64 {
        match self {
            Self::Managed { estimate_bytes } => estimate_bytes,
            Self::Whole { checkout_bytes, .. } => checkout_bytes,
        }
    }
}

/// One new-request question.
#[derive(Debug, Clone, Copy)]
pub struct Request {
    pub volume: VolumeId,
    /// Free bytes on the volume now; `None` when it could not be read.
    pub free_bytes: Option<u64>,
    pub path: Path,
    /// Worst-case bytes already admitted and not yet visible in `free_bytes`.
    pub in_flight_bytes: u64,
}

/// What a warning is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarnKind {
    /// Free space after the request would be under the volume's minimum.
    BelowMinimum,
    /// No minimum applies, but the request does not fit in the free space.
    WouldNotFit,
    /// The volume's free space could not be read, so nothing was checked.
    FreeUnknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    pub kind: WarnKind,
    pub volume: VolumeId,
    pub free_bytes: Option<u64>,
    pub needed_bytes: u64,
    pub minimum_bytes: Option<u64>,
}

impl Warning {
    /// One plain sentence for a notification or a log line.
    pub fn message(&self) -> String {
        let vol = wire_id(self.volume);
        match self.kind {
            WarnKind::FreeUnknown => {
                format!("Free space on volume {vol} could not be read, so it was not checked.")
            }
            WarnKind::BelowMinimum => format!(
                "Free space on volume {vol} is low: {} free, up to {} needed, minimum {}.",
                human(self.free_bytes.unwrap_or(0)),
                human(self.needed_bytes),
                human(self.minimum_bytes.unwrap_or(0)),
            ),
            WarnKind::WouldNotFit => format!(
                "Free space on volume {vol} is low: {} free, up to {} needed.",
                human(self.free_bytes.unwrap_or(0)),
                human(self.needed_bytes),
            ),
        }
    }
}

/// A refused new request. Carries the numbers; it is the daemon's `low_space` error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declined {
    pub volume: VolumeId,
    pub free_bytes: u64,
    pub needed_bytes: u64,
    pub minimum_bytes: u64,
}

impl Declined {
    /// Text for the typed error: what happened, what did not, what to do.
    pub fn message(&self) -> String {
        format!(
            "Not enough free space on volume {} to create this worktree: {} free, up to {} \
             needed, and {} must stay free. Running tasks are not affected. Free some space \
             or lower the minimum in Settings.",
            wire_id(self.volume),
            human(self.free_bytes),
            human(self.needed_bytes),
            human(self.minimum_bytes),
        )
    }

    /// `ErrorDetails` of the schema: only `volume_id`, `needed_bytes`, `available_bytes`.
    pub fn details(&self) -> Value {
        json!({
            "volume_id": wire_id(self.volume),
            "needed_bytes": self.needed_bytes,
            "available_bytes": self.free_bytes,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Allow,
    /// The request proceeds; the caller shows the warning.
    Warn(Warning),
    /// The request must not run. Nothing is created and nothing falls back to plain Git.
    Decline(Declined),
}

/// The stored `app.low_space` setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    mode: Mode,
    /// Wire volume id (`vol_<hex>`) to minimum free bytes.
    minimums: BTreeMap<String, u64>,
}

impl Default for Policy {
    /// Warn, no minimums: the owner's default [S43].
    fn default() -> Self {
        Self {
            mode: Mode::Warn,
            minimums: BTreeMap::new(),
        }
    }
}

/// The stored setting is not the shape the schema allows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadSetting(pub String);

impl Policy {
    /// Read the setting the registry stores (`{"mode", "volume_minimums"}`). A missing
    /// value is the default; a malformed one is an error, never a silent default that
    /// would turn a configured decline into a warn.
    pub fn from_setting(v: Option<&Value>) -> Result<Self, BadSetting> {
        let Some(v) = v else {
            return Ok(Self::default());
        };
        let bad = |why: &str| BadSetting(format!("app.low_space: {why}"));
        let obj = v.as_object().ok_or_else(|| bad("not an object"))?;
        let mode = match obj.get("mode").and_then(Value::as_str) {
            Some("warn") => Mode::Warn,
            Some("decline") => Mode::Decline,
            _ => return Err(bad("mode must be warn or decline")),
        };
        let mut minimums = BTreeMap::new();
        for e in obj
            .get("volume_minimums")
            .and_then(Value::as_array)
            .ok_or_else(|| bad("volume_minimums must be a list"))?
        {
            let id = e.get("volume_id").and_then(Value::as_str);
            let min = e.get("minimum_free_bytes").and_then(Value::as_u64);
            let (Some(id), Some(min)) = (id, min) else {
                return Err(bad("each minimum needs a volume_id and whole bytes"));
            };
            // A later entry for the same volume replaces an earlier one.
            minimums.insert(id.to_owned(), min);
        }
        Ok(Self { mode, minimums })
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Whether any volume has a minimum. Without one, nothing is ever "low" and nothing
    /// needs asking about free space.
    pub fn has_minimums(&self) -> bool {
        !self.minimums.is_empty()
    }

    pub fn minimum_for(&self, volume: VolumeId) -> Option<u64> {
        self.minimums.get(&wire_id(volume)).copied()
    }

    /// Admit, warn about or decline one new request. See the module table.
    pub fn admit(&self, req: &Request) -> Decision {
        let needed = req.path.needed();
        let minimum = self.minimum_for(req.volume);
        let Some(free) = req.free_bytes else {
            return Decision::Warn(Warning {
                kind: WarnKind::FreeUnknown,
                volume: req.volume,
                free_bytes: None,
                needed_bytes: needed,
                minimum_bytes: minimum,
            });
        };
        let floor = minimum.unwrap_or(0);
        // `free < need + in_flight + floor`, exact in u128: a saturating u64 sum would
        // clamp both sides to the same value and let an impossible request through.
        let wanted = u128::from(needed) + u128::from(req.in_flight_bytes) + u128::from(floor);
        let short = u128::from(free) < wanted;
        let total_need = needed.saturating_add(req.in_flight_bytes);
        if !short {
            return Decision::Allow;
        }
        if self.mode == Mode::Decline {
            if let Some(minimum_bytes) = minimum {
                return Decision::Decline(Declined {
                    volume: req.volume,
                    free_bytes: free,
                    needed_bytes: total_need,
                    minimum_bytes,
                });
            }
        }
        Decision::Warn(Warning {
            kind: if floor > 0 {
                WarnKind::BelowMinimum
            } else {
                WarnKind::WouldNotFit
            },
            volume: req.volume,
            free_bytes: Some(free),
            needed_bytes: total_need,
            minimum_bytes: minimum,
        })
    }
}

/// Same text the daemon puts on the wire (`vol_<hex>`); `repos.rs` keeps the original.
fn wire_id(v: VolumeId) -> String {
    format!("vol_{:x}", v.0)
}

fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Why [`checkout_upper_bound`] gave no number.
#[derive(Debug)]
pub enum BoundError {
    /// The tree has more files than the budget; no partial number is given.
    TooManyFiles { limit: u64 },
    /// A path could not be read, so the sum would not be an upper bound.
    Io {
        path: PathBuf,
        error: std::io::Error,
    },
}

/// Worst-case bytes of a whole checkout of `root` (a source checkout of the same
/// repository): the **allocated** size of every regular file, as `st_blocks * 512`,
/// summed with no credit for clones or hard links, so it is an upper bound on what a
/// plain `git worktree add` of the same tree writes [modeled: a fresh checkout of the same
/// commit writes about these files, not these exact ones]. The top-level `.git` is skipped
/// (the object store is shared, not rewritten, by a new worktree). Symlinks are counted
/// as nothing and never followed. Visits at most `max_files` files.
pub fn checkout_upper_bound(root: &FsPath, max_files: u64) -> Result<u64, BoundError> {
    let io = |path: &FsPath, error| BoundError::Io {
        path: path.to_path_buf(),
        error,
    };
    let mut total: u64 = 0;
    let mut files: u64 = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).map_err(|e| io(&dir, e))? {
            let entry = entry.map_err(|e| io(&dir, e))?;
            let path = entry.path();
            if dir == root && entry.file_name() == ".git" {
                continue;
            }
            let ty = entry.file_type().map_err(|e| io(&path, e))?;
            if ty.is_dir() {
                stack.push(path);
            } else if ty.is_file() {
                files += 1;
                if files > max_files {
                    return Err(BoundError::TooManyFiles { limit: max_files });
                }
                let md = entry.metadata().map_err(|e| io(&path, e))?;
                total = total.saturating_add(md.blocks().saturating_mul(512));
            }
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;
    const VOL: VolumeId = VolumeId(0x2a);
    const OTHER: VolumeId = VolumeId(7);

    fn setting(mode: &str, mins: &[(&str, u64)]) -> Value {
        json!({
            "mode": mode,
            "volume_minimums": mins
                .iter()
                .map(|(v, b)| json!({"volume_id": v, "minimum_free_bytes": b}))
                .collect::<Vec<_>>(),
        })
    }

    fn policy(mode: &str, mins: &[(&str, u64)]) -> Policy {
        Policy::from_setting(Some(&setting(mode, mins))).unwrap()
    }

    fn managed(free: Option<u64>, estimate: u64) -> Request {
        Request {
            volume: VOL,
            free_bytes: free,
            path: Path::Managed {
                estimate_bytes: estimate,
            },
            in_flight_bytes: 0,
        }
    }

    fn whole(free: Option<u64>, checkout: u64, because: Whole) -> Request {
        Request {
            path: Path::Whole {
                checkout_bytes: checkout,
                because,
            },
            ..managed(free, 0)
        }
    }

    // --- defaults and parsing -------------------------------------------------------

    #[test]
    fn the_default_is_warn_with_no_minimum() {
        let p = Policy::default();
        assert_eq!(p.mode(), Mode::Warn);
        assert_eq!(p.minimum_for(VOL), None);
        assert_eq!(Policy::from_setting(None).unwrap(), p);
        // The value the daemon seeds for an unset setting parses to the default.
        let seeded = json!({"mode": "warn", "volume_minimums": []});
        assert_eq!(Policy::from_setting(Some(&seeded)).unwrap(), p);
    }

    #[test]
    fn a_malformed_setting_is_an_error_not_a_default() {
        for bad in [
            json!("warn"),
            json!({"mode": "panic", "volume_minimums": []}),
            json!({"volume_minimums": []}),
            json!({"mode": "decline"}),
            json!({"mode": "decline", "volume_minimums": [{"volume_id": "vol_1"}]}),
            json!({"mode": "decline", "volume_minimums": [{"volume_id": "vol_1", "minimum_free_bytes": -1}]}),
            json!({"mode": "decline", "volume_minimums": [{"minimum_free_bytes": 1}]}),
            json!({"mode": "decline", "volume_minimums": [{"volume_id": 1, "minimum_free_bytes": 1}]}),
        ] {
            assert!(Policy::from_setting(Some(&bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn minimums_are_per_volume() {
        let p = policy("decline", &[("vol_2a", 10 * MIB)]);
        assert_eq!(p.minimum_for(VOL), Some(10 * MIB));
        assert_eq!(p.minimum_for(OTHER), None);
    }

    #[test]
    fn a_later_minimum_for_the_same_volume_replaces_an_earlier_one() {
        let dup = json!({
            "mode": "decline",
            "volume_minimums": [
                {"volume_id": "vol_2a", "minimum_free_bytes": 1},
                {"volume_id": "vol_2a", "minimum_free_bytes": 2},
            ],
        });
        let p = Policy::from_setting(Some(&dup)).unwrap();
        assert_eq!(
            p.minimum_for(VOL),
            Some(2),
            "a later entry for the same volume replaces an earlier one"
        );
    }

    // --- warn mode ------------------------------------------------------------------

    #[test]
    fn warn_mode_never_declines_even_far_below_the_minimum() {
        let p = policy("warn", &[("vol_2a", 100 * MIB)]);
        let d = p.admit(&managed(Some(MIB), 0));
        match d {
            Decision::Warn(w) => {
                assert_eq!(w.kind, WarnKind::BelowMinimum);
                assert_eq!(w.minimum_bytes, Some(100 * MIB));
            }
            other => panic!("expected a warning, got {other:?}"),
        }
    }

    #[test]
    fn warn_mode_with_no_minimum_warns_only_when_the_request_does_not_fit() {
        let p = Policy::default();
        assert_eq!(p.admit(&managed(Some(50 * MIB), 10 * MIB)), Decision::Allow);
        match p.admit(&whole(Some(5 * MIB), 10 * MIB, Whole::Delegated)) {
            Decision::Warn(w) => assert_eq!(w.kind, WarnKind::WouldNotFit),
            other => panic!("expected a warning, got {other:?}"),
        }
    }

    // --- decline mode ---------------------------------------------------------------

    #[test]
    fn decline_below_the_minimum_carries_the_numbers() {
        let p = policy("decline", &[("vol_2a", 100 * MIB)]);
        match p.admit(&managed(Some(105 * MIB), 10 * MIB)) {
            Decision::Decline(d) => {
                assert_eq!(d.free_bytes, 105 * MIB);
                assert_eq!(d.needed_bytes, 10 * MIB);
                assert_eq!(d.minimum_bytes, 100 * MIB);
                let m = d.message();
                assert!(m.contains("vol_2a"), "{m}");
                assert!(m.contains("Running tasks are not affected"), "{m}");
                // Only keys the schema's ErrorDetails allows.
                assert_eq!(
                    d.details(),
                    json!({
                        "volume_id": "vol_2a",
                        "needed_bytes": 10 * MIB,
                        "available_bytes": 105 * MIB,
                    })
                );
            }
            other => panic!("expected a decline, got {other:?}"),
        }
    }

    #[test]
    fn the_minimum_is_a_floor_exactly_equal_is_allowed() {
        let p = policy("decline", &[("vol_2a", 100 * MIB)]);
        // free - needed == minimum: allowed. One byte less: declined.
        assert_eq!(
            p.admit(&managed(Some(110 * MIB), 10 * MIB)),
            Decision::Allow
        );
        assert!(matches!(
            p.admit(&managed(Some(110 * MIB - 1), 10 * MIB)),
            Decision::Decline(_)
        ));
    }

    #[test]
    fn decline_mode_applies_only_to_the_volume_with_a_minimum() {
        let p = policy("decline", &[("vol_2a", 100 * MIB)]);
        let mut other = managed(Some(MIB), 0);
        other.volume = OTHER;
        // No minimum on this volume: warn at most, never decline.
        assert_eq!(p.admit(&other), Decision::Allow);
        other.path = Path::Whole {
            checkout_bytes: 10 * MIB,
            because: Whole::Missed,
        };
        assert!(matches!(p.admit(&other), Decision::Warn(_)));
    }

    #[test]
    fn decline_with_no_minimum_selected_does_not_decline() {
        let p = policy("decline", &[]);
        assert!(matches!(
            p.admit(&whole(Some(MIB), 10 * MIB, Whole::Delegated)),
            Decision::Warn(_)
        ));
    }

    // --- worst case -----------------------------------------------------------------

    #[test]
    fn a_delegated_or_missed_request_counts_a_whole_checkout() {
        let p = policy("decline", &[("vol_2a", 100 * MIB)]);
        // 150 MiB free: a managed clone (1 MiB) leaves 149 and is allowed; a whole
        // checkout of 80 MiB leaves 70, under the 100 MiB floor.
        assert_eq!(p.admit(&managed(Some(150 * MIB), MIB)), Decision::Allow);
        for because in [Whole::Delegated, Whole::Missed] {
            match p.admit(&whole(Some(150 * MIB), 80 * MIB, because)) {
                Decision::Decline(d) => assert_eq!(d.needed_bytes, 80 * MIB),
                other => panic!("{because:?}: expected a decline, got {other:?}"),
            }
        }
    }

    #[test]
    fn in_flight_bytes_stop_a_burst_from_each_seeing_the_same_free_space() {
        let p = policy("decline", &[("vol_2a", 50 * MIB)]);
        let mut req = managed(Some(100 * MIB), 20 * MIB);
        let mut admitted = 0;
        // Each admitted request reserves its worst case; free space is not re-read.
        while let Decision::Allow = p.admit(&req) {
            admitted += 1;
            req.in_flight_bytes += 20 * MIB;
        }
        assert_eq!(admitted, 2, "100 - 50 floor = 50 MiB for 20 MiB each");
    }

    #[test]
    fn huge_numbers_do_not_overflow() {
        let p = policy("decline", &[("vol_2a", u64::MAX)]);
        let mut req = whole(Some(u64::MAX), u64::MAX, Whole::Missed);
        req.in_flight_bytes = u64::MAX;
        assert!(matches!(p.admit(&req), Decision::Decline(_)));
    }

    // --- unknown free space ---------------------------------------------------------

    #[test]
    fn unknown_free_space_warns_and_never_declines() {
        for mode in ["warn", "decline"] {
            let p = policy(mode, &[("vol_2a", 100 * MIB)]);
            match p.admit(&managed(None, 10 * MIB)) {
                Decision::Warn(w) => {
                    assert_eq!(w.kind, WarnKind::FreeUnknown);
                    assert_eq!(w.free_bytes, None);
                    assert!(w.message().contains("could not be read"));
                }
                other => panic!("{mode}: expected a warning, got {other:?}"),
            }
        }
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human(0), "0 B");
        assert_eq!(human(1023), "1023 B");
        assert_eq!(human(1536), "1.5 KiB");
        assert_eq!(human(100 * MIB), "100.0 MiB");
    }

    // --- checkout upper bound (the S11 part that runs without a disk image) ---------

    fn write(p: &FsPath, len: usize) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, vec![7u8; len]).unwrap();
    }

    fn apparent_sum(root: &FsPath) -> u64 {
        let mut total = 0;
        let mut stack = vec![root.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(d).unwrap() {
                let e = e.unwrap();
                let ty = e.file_type().unwrap();
                if ty.is_dir() {
                    stack.push(e.path());
                } else if ty.is_file() {
                    total += e.metadata().unwrap().len();
                }
            }
        }
        total
    }

    #[test]
    fn the_bound_is_at_least_the_apparent_size_and_skips_git_and_symlinks() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("repo");
        write(&root.join("a.txt"), 5_000);
        write(&root.join("src/b.rs"), 70_000);
        write(&root.join("src/deep/c.rs"), 1);
        write(&root.join(".git/objects/big"), 9_000_000);
        // A directory symlink and a file symlink to bytes outside the tree.
        let outside = t.path().join("outside");
        write(&outside.join("huge"), 8_000_000);
        std::os::unix::fs::symlink(&outside, root.join("link_dir")).unwrap();
        std::os::unix::fs::symlink(outside.join("huge"), root.join("link_file")).unwrap();

        let bound = checkout_upper_bound(&root, 100).unwrap();
        let apparent = 5_000 + 70_000 + 1;
        assert!(bound >= apparent, "bound {bound} < apparent {apparent}");
        // Block rounding adds at most one 64 KiB unit per file here; the 9 MB `.git`
        // object and the 8 MB behind the symlinks would blow far past this.
        assert!(bound < apparent + 3 * 65_536, "bound {bound} too large");
    }

    #[test]
    fn a_clone_of_the_tree_is_counted_whole_not_as_shared() {
        // S11, worst-case half: sharing between source and copy is not credited, so the
        // bound of the copy equals the bound of the source (st_blocks is logical).
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("src");
        write(&src.join("one"), 300_000);
        write(&src.join("d/two"), 4_097);
        let dst = t.path().join("dst");
        for rel in ["one", "d/two"] {
            write(&dst.join(rel), 1); // placeholder so parents exist
            fs::copy(src.join(rel), dst.join(rel)).unwrap(); // clonefile on APFS where std does
        }
        assert_eq!(
            checkout_upper_bound(&dst, 100).unwrap(),
            checkout_upper_bound(&src, 100).unwrap()
        );
        assert!(checkout_upper_bound(&src, 100).unwrap() >= apparent_sum(&src));
    }

    #[test]
    fn a_tree_over_the_file_budget_gives_no_number() {
        let t = tempfile::tempdir().unwrap();
        for i in 0..5 {
            write(&t.path().join(format!("f{i}")), 10);
        }
        assert!(matches!(
            checkout_upper_bound(t.path(), 4),
            Err(BoundError::TooManyFiles { limit: 4 })
        ));
        assert!(checkout_upper_bound(t.path(), 5).is_ok());
    }

    #[test]
    fn an_unreadable_root_gives_no_number() {
        let t = tempfile::tempdir().unwrap();
        assert!(matches!(
            checkout_upper_bound(&t.path().join("missing"), 10),
            Err(BoundError::Io { .. })
        ));
    }

    #[test]
    fn the_bound_feeds_admission_end_to_end() {
        let t = tempfile::tempdir().unwrap();
        write(&t.path().join("big"), 2 * MIB as usize);
        let bound = checkout_upper_bound(t.path(), 10).unwrap();
        assert!(bound >= 2 * MIB);
        let p = policy("decline", &[("vol_2a", MIB)]);
        // Free = bound + floor exactly: allowed. One byte less: declined, with the
        // measured bound as the need.
        let ok = whole(Some(bound + MIB), bound, Whole::Missed);
        assert_eq!(p.admit(&ok), Decision::Allow);
        let tight = whole(Some(bound + MIB - 1), bound, Whole::Missed);
        match p.admit(&tight) {
            Decision::Decline(d) => assert_eq!(d.needed_bytes, bound),
            other => panic!("expected a decline, got {other:?}"),
        }
    }
}
