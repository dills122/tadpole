//! E7: snapshots and purgeable space (backlog v2 item E7).
//!
//! Question: where does "freed X" diverge from the free space the volume
//! really gives back when something other than the scanned worktrees still
//! holds the blocks (an APFS local snapshot, a Time Machine local snapshot, a
//! copy outside the scan)? The noise-floor rule (64 MiB, decided 2026-12-06
//! [S88]) is kept: a reclaim below it is never claimed.
//!
//! **Unprivileged only.** Everything runs on an isolated `hdiutil` APFS image
//! ([`IsolatedVolume`]); nothing touches the host volume, `tmutil`, or any
//! system setting. Creating a real APFS snapshot needs root (probed below:
//! `fs_snapshot_create` answers `EPERM` for a normal user on a user-mounted
//! image), so the default tests use a **stand-in holder**: an APFS clone of
//! the removed tree kept outside the scan. A snapshot and a held clone both pin
//! blocks after the name is removed; whether they behave alike on free space is
//! what the privileged test (`real_snapshot_holds_blocks_after_removal`,
//! ignored, needs root) would show. Until it runs, snapshot behaviour is
//! [unverified] (docs/gates/evidence/e7.md).
//!
//! Raw data: `docs/gates/data/e7/`.
//!
//! ```text
//! TREEPOOL_E7_OUT=$PWD/docs/gates/data/e7 \
//!   cargo test --release -p treepool-conformance --test snapshots record_e7 -- --ignored --nocapture --test-threads=1
//! # privileged (owner or CI with sudo; never run by the swarm):
//! sudo TREEPOOL_E7_PRIVILEGED=1 cargo test -p treepool-conformance --test snapshots real_snapshot -- --ignored --nocapture
//! ```

use std::ffi::CString;
use std::fs;
use std::io::Write as _;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::{json, Value};
use treepool_conformance::physical::{cohort, IsolatedVolume, REQUIRE_VOLUME_ENV};

const MIB: u64 = 1024 * 1024;
/// 64 MiB, decided 2026-12-06 [S88].
const NOISE_FLOOR_BYTES: u64 = 64 * MIB;
/// How far a measured delta may sit from the prediction and still count as
/// agreeing. [PROPOSED], not decided: E24 saw 4,096 B on one run; 2 MiB leaves
/// room for APFS metadata growth and is far below the floor.
const AGREE_TOLERANCE_BYTES: u64 = 2 * MIB;
/// Private data written into the removed view: above the noise floor, so a
/// claim is allowed when the delta agrees.
const VIEW_PRIVATE_BYTES: u64 = 96 * MIB;
const BASE_FILES: u64 = 4;
const BASE_FILE_BYTES: u64 = 4 * MIB;
const IMAGE_MIB: u64 = 512;

// ---------------------------------------------------------------------------
// The verdict (pure)
// ---------------------------------------------------------------------------

/// What may be said about a removal after comparing the predicted reclaim with
/// the measured free-space delta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// The prediction is below the noise floor: no claim, the record shows the
    /// estimate and says it cannot be confirmed.
    BelowFloor,
    /// The delta is within the tolerance of the prediction: "freed X" is true.
    Confirmed,
    /// The delta differs by more than the tolerance. `shortfall` is
    /// `predicted - delta`: positive when less came back than predicted.
    Diverged { shortfall: i64 },
}

fn verdict(predicted: u64, delta: i64) -> Verdict {
    if predicted < NOISE_FLOOR_BYTES {
        return Verdict::BelowFloor;
    }
    let shortfall = predicted as i64 - delta;
    if shortfall.unsigned_abs() <= AGREE_TOLERANCE_BYTES {
        Verdict::Confirmed
    } else {
        Verdict::Diverged { shortfall }
    }
}

#[test]
fn a_prediction_below_the_floor_is_never_claimed() {
    assert_eq!(verdict(10 * MIB, (10 * MIB) as i64), Verdict::BelowFloor);
    assert_eq!(verdict(NOISE_FLOOR_BYTES - 1, 0), Verdict::BelowFloor);
}

#[test]
fn a_delta_near_the_prediction_above_the_floor_is_confirmed() {
    let p = 96 * MIB;
    assert_eq!(verdict(p, p as i64), Verdict::Confirmed);
    assert_eq!(verdict(p, p as i64 + 4096), Verdict::Confirmed);
    assert_eq!(
        verdict(NOISE_FLOOR_BYTES, NOISE_FLOOR_BYTES as i64),
        Verdict::Confirmed
    );
}

#[test]
fn a_delta_far_below_the_prediction_diverges_with_the_shortfall() {
    let p = 96 * MIB;
    assert_eq!(
        verdict(p, 0),
        Verdict::Diverged {
            shortfall: p as i64
        }
    );
    assert_eq!(
        verdict(p, (p - 10 * MIB) as i64),
        Verdict::Diverged {
            shortfall: (10 * MIB) as i64
        }
    );
}

#[test]
fn a_delta_far_above_the_prediction_also_diverges() {
    let p = 96 * MIB;
    assert_eq!(
        verdict(p, (p + 10 * MIB) as i64),
        Verdict::Diverged {
            shortfall: -((10 * MIB) as i64)
        }
    );
}

// ---------------------------------------------------------------------------
// Snapshot primitives (libSystem; no privilege is requested or used)
// ---------------------------------------------------------------------------

extern "C" {
    fn fs_snapshot_create(dirfd: libc::c_int, name: *const libc::c_char, flags: u32)
        -> libc::c_int;
    fn fs_snapshot_delete(dirfd: libc::c_int, name: *const libc::c_char, flags: u32)
        -> libc::c_int;
}

/// Try to create an APFS snapshot of the volume mounted at `mount`.
/// `Err(errno)` when the kernel refuses (expected for a normal user).
fn snapshot_create(mount: &Path, name: &str) -> Result<(), i32> {
    snapshot_call(mount, name, fs_snapshot_create)
}

fn snapshot_delete(mount: &Path, name: &str) -> Result<(), i32> {
    snapshot_call(mount, name, fs_snapshot_delete)
}

fn snapshot_call(
    mount: &Path,
    name: &str,
    f: unsafe extern "C" fn(libc::c_int, *const libc::c_char, u32) -> libc::c_int,
) -> Result<(), i32> {
    let dir = fs::File::open(mount).map_err(|e| e.raw_os_error().unwrap_or(-1))?;
    let name = CString::new(name).expect("no NUL in snapshot name");
    // SAFETY: `dir` is an open descriptor for the call's duration and `name`
    // is a valid NUL-terminated string.
    let r = unsafe { f(dir.as_raw_fd(), name.as_ptr(), 0) };
    if r == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(-1))
    }
}

/// `diskutil apfs listSnapshots` text for the mounted volume.
fn list_snapshots(mount: &Path) -> String {
    let out = Command::new("diskutil")
        .args(["apfs", "listSnapshots"])
        .arg(mount)
        .output()
        .expect("diskutil runs");
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn has_no_snapshots(listing: &str) -> bool {
    listing.contains("No snapshots")
}

#[test]
fn the_snapshot_listing_parser_knows_the_empty_answer() {
    assert!(has_no_snapshots("No snapshots for disk5s1\n"));
    assert!(!has_no_snapshots(
        "Snapshots for disk3s1s1 (1 found)\n|\n+-- X\n"
    ));
}

// ---------------------------------------------------------------------------
// Scenario
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holder {
    /// Nothing holds the view's blocks: the baseline.
    None,
    /// An APFS clone of the view kept outside the scan (stand-in for a snapshot).
    HeldClone,
    /// A real APFS snapshot. Needs root; refused for a normal user.
    Snapshot,
}

impl Holder {
    fn label(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::HeldClone => "held-clone (stand-in)",
            Self::Snapshot => "apfs-snapshot",
        }
    }
}

#[derive(Debug)]
struct Run {
    holder: Holder,
    predicted_reclaim: u64,
    /// Free-space delta right after the view is removed (signed).
    delta_at_removal: i64,
    /// Further delta after the holder is released (signed).
    delta_at_release: i64,
}

impl Run {
    fn at_removal(&self) -> Verdict {
        verdict(self.predicted_reclaim, self.delta_at_removal)
    }
    fn at_release(&self) -> Verdict {
        verdict(self.predicted_reclaim, self.delta_at_release)
    }
    fn to_json(&self, rep: usize) -> Value {
        json!({
            "record": "run",
            "rep": rep,
            "holder": self.holder.label(),
            "predicted_reclaim_bytes": self.predicted_reclaim,
            "free_delta_at_removal_bytes": self.delta_at_removal,
            "free_delta_at_release_bytes": self.delta_at_release,
            "verdict_at_removal": format!("{:?}", self.at_removal()),
            "verdict_at_release": format!("{:?}", self.at_release()),
            "noise_floor_bytes": NOISE_FLOOR_BYTES,
            "tolerance_bytes": AGREE_TOLERANCE_BYTES,
            "label": "[measured] one isolated image per run; free space is statvfs after sync",
        })
    }
}

fn volume() -> Option<IsolatedVolume> {
    match IsolatedVolume::create(IMAGE_MIB) {
        Ok(v) => Some(v),
        Err(e) => {
            assert!(
                std::env::var(REQUIRE_VOLUME_ENV).as_deref() != Ok("1"),
                "isolated APFS image required by {REQUIRE_VOLUME_ENV}=1: {e}"
            );
            eprintln!("SKIPPED: cannot create an isolated APFS image ({e}).");
            None
        }
    }
}

/// Free bytes once two readings 200 ms apart agree (APFS settles late).
fn settled_free(vol: &IsolatedVolume) -> u64 {
    let mut last = vol.free_bytes().expect("statvfs");
    for _ in 0..25 {
        std::thread::sleep(Duration::from_millis(200));
        let now = vol.free_bytes().expect("statvfs");
        if now == last {
            return now;
        }
        last = now;
    }
    last
}

/// `bytes` of data no other file shares: a xorshift stream seeded by `seed`,
/// so no two files (and no two runs of one file) share content or compress.
fn write_private(path: &Path, bytes: u64, seed: u64) {
    let mut f = fs::File::create(path).expect("create");
    let mut s = seed | 1;
    let mut chunk = vec![0u8; MIB as usize];
    let mut left = bytes;
    while left > 0 {
        for b in chunk.chunks_exact_mut(8) {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            b.copy_from_slice(&s.to_le_bytes());
        }
        let n = left.min(MIB) as usize;
        f.write_all(&chunk[..n]).expect("write");
        left -= n as u64;
    }
    f.sync_all().expect("fsync");
}

/// APFS clone of a whole tree (`cp -c -R`: `clonefile`, no data copied).
fn clone_tree(src: &Path, dst: &Path) {
    let st = Command::new("cp")
        .args(["-c", "-R"])
        .arg(src)
        .arg(dst)
        .status()
        .expect("cp runs");
    assert!(st.success(), "cp -c -R {src:?} {dst:?}");
}

fn distinct(roots: &[&Path]) -> u64 {
    let r = cohort(roots).expect("cohort");
    assert!(r.unmeasurable.is_empty(), "{:?}", r.unmeasurable);
    r.distinct_bytes
}

/// One removal on `vol`: a base tree (`main`), a clone view of it with
/// `VIEW_PRIVATE_BYTES` of its own data, an optional holder, the removal of the
/// view, then the release of the holder. The prediction is the extent
/// accounting of item 0.8 over `{main, view}` minus `{main}`: what leaves the
/// volume if nothing outside the scan holds the view.
///
/// `Err(errno)` when the holder is a snapshot and the kernel refuses it.
fn removal(vol: &IsolatedVolume, holder: Holder) -> Result<Run, i32> {
    let root = vol.mount_path().join(format!("e7-{:?}", holder));
    let (main, view, held) = (root.join("main"), root.join("view"), root.join("held"));
    fs::create_dir_all(&main).unwrap();
    for i in 0..BASE_FILES {
        write_private(
            &main.join(format!("base{i}.bin")),
            BASE_FILE_BYTES,
            0xe7 + i,
        );
    }
    clone_tree(&main, &view);
    write_private(&view.join("build.bin"), VIEW_PRIVATE_BYTES, 0x5eed);
    let predicted = distinct(&[&main, &view]) - distinct(&[&main]);

    let snap = "e7-holder";
    match holder {
        Holder::None => {}
        Holder::HeldClone => clone_tree(&view, &held),
        Holder::Snapshot => snapshot_create(vol.mount_path(), snap)?,
    }

    let before = settled_free(vol) as i64;
    fs::remove_dir_all(&view).unwrap();
    let after_removal = settled_free(vol) as i64;

    match holder {
        Holder::None => {}
        Holder::HeldClone => fs::remove_dir_all(&held).unwrap(),
        Holder::Snapshot => snapshot_delete(vol.mount_path(), snap).expect("delete our snapshot"),
    }
    let after_release = settled_free(vol) as i64;
    fs::remove_dir_all(&root).unwrap();

    Ok(Run {
        holder,
        predicted_reclaim: predicted,
        delta_at_removal: after_removal - before,
        delta_at_release: after_release - after_removal,
    })
}

// ---------------------------------------------------------------------------
// Tests on an isolated image
// ---------------------------------------------------------------------------

#[test]
fn a_fresh_image_has_no_snapshots() {
    let Some(vol) = volume() else { return };
    let listing = list_snapshots(vol.mount_path());
    assert!(has_no_snapshots(&listing), "{listing}");
}

#[test]
fn with_no_holder_the_freed_claim_is_confirmed() {
    let Some(vol) = volume() else { return };
    let run = removal(&vol, Holder::None).expect("no privilege needed");
    assert!(run.predicted_reclaim >= VIEW_PRIVATE_BYTES, "{run:?}");
    assert_eq!(run.at_removal(), Verdict::Confirmed, "{run:?}");
}

#[test]
fn a_clone_held_outside_the_scan_makes_the_freed_claim_false_until_it_is_released() {
    let Some(vol) = volume() else { return };
    let run = removal(&vol, Holder::HeldClone).expect("no privilege needed");
    // Removal gave back (almost) nothing although the scan predicted 96 MiB ...
    assert!(
        matches!(run.at_removal(), Verdict::Diverged { shortfall } if shortfall > (VIEW_PRIVATE_BYTES - AGREE_TOLERANCE_BYTES) as i64),
        "{run:?}"
    );
    // ... and the space comes back when the holder goes.
    assert_eq!(run.at_release(), Verdict::Confirmed, "{run:?}");
}

#[test]
fn creating_a_snapshot_as_a_normal_user_is_refused_and_leaves_none_behind() {
    let Some(vol) = volume() else { return };
    // SAFETY: geteuid takes no arguments.
    let root = unsafe { libc::geteuid() } == 0;
    match snapshot_create(vol.mount_path(), "e7-probe") {
        Err(errno) => {
            assert!(!root, "root was refused too (errno {errno})");
            assert_eq!(errno, libc::EPERM, "errno {errno}");
        }
        Ok(()) => {
            assert!(
                root,
                "a normal user created a snapshot: privilege model changed"
            );
            snapshot_delete(vol.mount_path(), "e7-probe").expect("delete");
        }
    }
    let listing = list_snapshots(vol.mount_path());
    assert!(has_no_snapshots(&listing), "{listing}");
}

/// Needs root (`sudo`), so it is ignored and never runs in the swarm or in CI.
/// Set `TREEPOOL_E7_PRIVILEGED=1` as well, so a stray `--ignored` run does not
/// fail on a machine that cannot do it. [unverified]: written without being
/// run; the only part exercised is the refusal path.
#[test]
#[ignore = "needs root: creates an APFS snapshot on an isolated image"]
fn real_snapshot_holds_blocks_after_removal() {
    assert_eq!(
        std::env::var("TREEPOOL_E7_PRIVILEGED").as_deref(),
        Ok("1"),
        "set TREEPOOL_E7_PRIVILEGED=1 and run as root"
    );
    let vol = volume().expect("image");
    let run = removal(&vol, Holder::Snapshot)
        .unwrap_or_else(|errno| panic!("snapshot refused (errno {errno}): this check needs root"));
    assert!(
        matches!(run.at_removal(), Verdict::Diverged { shortfall } if shortfall > (VIEW_PRIVATE_BYTES - AGREE_TOLERANCE_BYTES) as i64),
        "a snapshot should have held the blocks: {run:?}"
    );
    assert_eq!(run.at_release(), Verdict::Confirmed, "{run:?}");
}

// ---------------------------------------------------------------------------
// The recorder
// ---------------------------------------------------------------------------

fn tool(program: &str, args: &[&str]) -> String {
    Command::new(program)
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|e| format!("unavailable: {e}"))
}

/// `TREEPOOL_E7_REPS` repetitions (default 5) per holder, each on a fresh
/// image; `TREEPOOL_E7_OUT` is the data directory.
#[test]
#[ignore = "records E7 numbers; needs hdiutil"]
fn record_e7() {
    let Some(probe_vol) = volume() else { return };
    let reps: usize = std::env::var("TREEPOOL_E7_REPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    let out = PathBuf::from(std::env::var("TREEPOOL_E7_OUT").expect("set TREEPOOL_E7_OUT"));
    fs::create_dir_all(&out).unwrap();
    fs::write(
        out.join("host.json"),
        format!(
            "{}\n",
            json!({
                "record": "host",
                "macos": tool("sw_vers", &["-productVersion"]),
                "build": tool("sw_vers", &["-buildVersion"]),
                "ncpu": tool("sysctl", &["-n", "hw.ncpu"]),
                "rustc": tool("rustc", &["-V"]),
                "load_1min_at_start": tool("sh", &["-c", "sysctl -n vm.loadavg"]),
                "image_mib": IMAGE_MIB,
                "view_private_bytes": VIEW_PRIVATE_BYTES,
                "euid": unsafe { libc::geteuid() },
            })
        ),
    )
    .unwrap();

    let mut runs = fs::File::create(out.join("runs.jsonl")).unwrap();
    // The snapshot attempt on its own image: refused or created, never faked.
    let attempt = match snapshot_create(probe_vol.mount_path(), "e7-probe") {
        Ok(()) => {
            snapshot_delete(probe_vol.mount_path(), "e7-probe").unwrap();
            json!({"record": "snapshot-attempt", "outcome": "created"})
        }
        Err(errno) => json!({
            "record": "snapshot-attempt",
            "outcome": "refused",
            "errno": errno,
            "message": std::io::Error::from_raw_os_error(errno).to_string(),
        }),
    };
    writeln!(runs, "{attempt}").unwrap();
    drop(probe_vol);

    for rep in 0..reps {
        let mut order = [Holder::None, Holder::HeldClone];
        if rep % 2 == 1 {
            order.reverse();
        }
        for holder in order {
            let vol = volume().expect("image");
            let run = removal(&vol, holder).expect("no privilege needed");
            eprintln!(
                "rep {rep} {}: predicted {} B, delta at removal {} B ({:?}), at release {} B",
                holder.label(),
                run.predicted_reclaim,
                run.delta_at_removal,
                run.at_removal(),
                run.delta_at_release
            );
            writeln!(runs, "{}", run.to_json(rep)).unwrap();
        }
    }
}
