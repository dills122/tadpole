//! Metadata slope at 1, 10 and 25 worktrees of a 100,000-file repository
//! (backlog v2 item E6-lite).
//!
//! One synthetic repository of many small tracked files is built on a fresh
//! isolated APFS image. Worktrees are then added one request at a time, on the
//! plain-Git arm (`git worktree add`, the oracle) and on the clone arm
//! (`CloneBackend::create`, no shim), and the image's free space is read at
//! each rung (1, 10 and 25 worktrees). One image per arm per pair, with the arm
//! order alternating between pairs. The rungs are cumulative on one image: a
//! rung's delta is free space before the first worktree minus free space at
//! the rung.
//!
//! What is recorded per rung (raw data, `rungs.jsonl`):
//!
//! - the free-space delta (the ground truth, `statvfs` after `sync`);
//! - the extent accounting of the whole cohort (item 0.8): distinct bytes,
//!   shared bytes and files that could not be mapped (counted, never zero);
//! - the Git index of every added worktree (size and allocated bytes) and the
//!   allocated bytes of the per-worktree admin directories;
//! - the residual: delta minus the growth of distinct extent bytes. It is what
//!   is left once file data and the index are accounted for, so it is the
//!   directory-entry, inode and B-tree cost [modeled].
//!
//! Numbers are claimed only above the noise floor (64 MiB, decided
//! 2026-12-06 [S88]); a smaller delta is recorded and flagged `below_floor`,
//! never turned into a per-file figure.
//!
//! Disposable directories and isolated `hdiutil` images only. The measurement
//! is the ignored `record_e6_lite`:
//!
//! ```text
//! TREEPOOL_E6_OUT=$PWD/docs/gates/data/e6-lite \
//!   cargo test --release -p treepool-conformance --test metadata_scale record_e6_lite -- --ignored --nocapture --test-threads=1
//! ```

use std::fs;
use std::io::Write as _;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use treepool_conformance::physical::{cohort, IsolatedVolume, REQUIRE_VOLUME_ENV};
use treepool_conformance::runner::PlainGit;
use treepool_conformance::swarm::{ArmOrder, GitEnv};
use treepool_core::backend::StorageBackend;
use treepool_core::clone::backend::{CloneBackend, CreateOptions, CreateOutcome, PathRepoResolver};
use treepool_core::git::Git;
use treepool_core::types::{CommitId, CreateRequest, RepoId, Target};

/// The noise floor for a claimed free-space number: 64 MiB, decided
/// 2026-12-06 [S88] (tech design, "A noise floor for freed X").
const NOISE_FLOOR_BYTES: u64 = 64 * 1024 * 1024;

/// Standard scale: the owner's 100,000-file repository, the three rungs.
const STANDARD_FILES: usize = 100_000;
const STANDARD_RUNGS: [usize; 3] = [1, 10, 25];
/// Capacity of the image. The backing file is sparse and grows with use; the
/// plain-Git arm needs about 12 GiB at 25 worktrees.
const STANDARD_VOLUME_MIB: u64 = 24 * 1024;
const STANDARD_PAIRS: usize = 3;

/// Tiny scale for the default tests.
const TINY_FILES: usize = 600;
const TINY_RUNGS: [usize; 3] = [1, 2, 3];
const TINY_VOLUME_MIB: u64 = 256;

// ---------------------------------------------------------------------------
// The noise-floor rule and the slopes (pure)
// ---------------------------------------------------------------------------

/// A free-space delta read through the noise-floor rule.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Claim {
    /// `|delta|` is at or above the floor: the number may be quoted.
    Above(f64),
    /// `|delta|` is below the floor: recorded, not quoted.
    BelowFloor,
}

/// Applies the floor to a signed byte delta.
fn claim(delta: i64, floor: u64) -> Claim {
    if delta.unsigned_abs() >= floor {
        Claim::Above(delta as f64)
    } else {
        Claim::BelowFloor
    }
}

/// Bytes per file of a delta spread over `trees` worktrees of `files` files,
/// or `None` when the delta is below the floor or there is nothing to divide.
fn per_file(delta: i64, trees: usize, files: usize, floor: u64) -> Option<f64> {
    if trees == 0 || files == 0 {
        return None;
    }
    match claim(delta, floor) {
        Claim::Above(d) => Some(d / (trees as f64 * files as f64)),
        Claim::BelowFloor => None,
    }
}

/// Slope between two rungs `(worktrees, delta)`: bytes per file per added
/// worktree. The floor applies to the difference of the two deltas, because
/// that is the quantity measured.
fn step_slope(a: (usize, i64), b: (usize, i64), files: usize, floor: u64) -> Option<f64> {
    if b.0 <= a.0 || files == 0 {
        return None;
    }
    match claim(b.1 - a.1, floor) {
        Claim::Above(d) => Some(d / ((b.0 - a.0) as f64 * files as f64)),
        Claim::BelowFloor => None,
    }
}

#[test]
fn the_floor_hides_a_small_delta_and_quotes_a_large_one() {
    let floor = NOISE_FLOOR_BYTES;
    assert_eq!(claim(0, floor), Claim::BelowFloor);
    assert_eq!(claim(floor as i64 - 1, floor), Claim::BelowFloor);
    assert_eq!(claim(-(floor as i64) + 1, floor), Claim::BelowFloor);
    assert_eq!(claim(floor as i64, floor), Claim::Above(floor as f64));
    assert_eq!(claim(-(floor as i64), floor), Claim::Above(-(floor as f64)));
}

#[test]
fn per_file_cost_needs_a_delta_above_the_floor_and_something_to_divide() {
    let floor = NOISE_FLOOR_BYTES;
    // 1 worktree of 100,000 files at 300 B each is 30 MB: below 64 MiB.
    assert_eq!(per_file(30_000_000, 1, 100_000, floor), None);
    // 10 worktrees at 300 B per file is 300 MB: above it.
    let p = per_file(300_000_000, 10, 100_000, floor).expect("above the floor");
    assert!((p - 300.0).abs() < 1e-9, "{p}");
    assert_eq!(per_file(300_000_000, 0, 100_000, floor), None);
    assert_eq!(per_file(300_000_000, 10, 0, floor), None);
}

#[test]
fn a_step_slope_uses_the_difference_of_two_rungs() {
    let floor = NOISE_FLOOR_BYTES;
    // Rung 1 is below the floor on its own, rung 10 is 300 MB, rung 25 is
    // 750 MB: the 10 to 25 step is 450 MB over 15 worktrees of 100,000 files.
    let s = step_slope((10, 300_000_000), (25, 750_000_000), 100_000, floor).expect("above");
    assert!((s - 300.0).abs() < 1e-9, "{s}");
    // A step whose difference is below the floor is not quoted even when both
    // rungs are large.
    assert_eq!(
        step_slope((10, 300_000_000), (11, 300_030_000), 100_000, floor),
        None
    );
    // Equal or reversed worktree counts have no slope.
    assert_eq!(step_slope((10, 1), (10, 2), 100_000, floor), None);
    assert_eq!(step_slope((25, 1), (10, 2), 100_000, floor), None);
}

// ---------------------------------------------------------------------------
// The shared timing lock
// ---------------------------------------------------------------------------

/// Several workers time at once on this host. By the orchestrator's rule of
/// 2026-12-06, a timed pair holds this lock directory (created with `mkdir`,
/// removed with `rmdir`) while it runs, one pair at a time, and waits up to 30
/// minutes for it.
const TIMING_LOCK: &str = "/tmp/tp-timing.lock";

/// The lock, held until dropped. A SIGINT or SIGTERM handler removes it too, so
/// a kill does not leave it behind.
struct TimingLock {
    path: PathBuf,
}

static HANDLER_LOCK_PATH: std::sync::OnceLock<std::ffi::CString> = std::sync::OnceLock::new();

extern "C" fn release_on_signal(sig: libc::c_int) {
    if let Some(p) = HANDLER_LOCK_PATH.get() {
        // SAFETY: `rmdir` and `_exit` are async-signal-safe; `p` is a valid
        // NUL-terminated string that lives for the whole process.
        unsafe {
            libc::rmdir(p.as_ptr());
            libc::_exit(128 + sig);
        }
    }
}

/// Tries to take the lock at `path`, polling every `poll` for up to `wait`.
/// Returns the lock (or `None` when it could not be taken in time) and how
/// long it waited.
fn acquire_lock_at(path: &Path, wait: Duration, poll: Duration) -> (Option<TimingLock>, Duration) {
    let started = Instant::now();
    loop {
        if fs::create_dir(path).is_ok() {
            return (
                Some(TimingLock {
                    path: path.to_path_buf(),
                }),
                started.elapsed(),
            );
        }
        if started.elapsed() >= wait {
            return (None, started.elapsed());
        }
        std::thread::sleep(poll);
    }
}

impl TimingLock {
    /// Arms the signal handlers for this lock (the measurement only).
    fn release_on_kill(&self) {
        if let Ok(c) = std::ffi::CString::new(self.path.as_os_str().as_encoded_bytes()) {
            let _ = HANDLER_LOCK_PATH.set(c);
            let handler = release_on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
            // SAFETY: installs a handler that only calls async-signal-safe
            // functions.
            unsafe {
                libc::signal(libc::SIGINT, handler);
                libc::signal(libc::SIGTERM, handler);
            }
        }
    }
}

impl Drop for TimingLock {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.path);
    }
}

#[test]
fn the_timing_lock_is_exclusive_and_released_on_drop() {
    let scratch = std::env::temp_dir().join(format!("tp-e6-lock-test-{}", std::process::id()));
    let (first, _) = acquire_lock_at(&scratch, Duration::ZERO, Duration::from_millis(1));
    let first = first.expect("a free lock is taken");
    assert!(scratch.exists());
    let (second, waited) = acquire_lock_at(
        &scratch,
        Duration::from_millis(30),
        Duration::from_millis(5),
    );
    assert!(second.is_none(), "a held lock is not taken twice");
    assert!(waited >= Duration::from_millis(30), "{waited:?}");
    drop(first);
    assert!(!scratch.exists(), "dropping the lock removes the directory");
    let (third, _) = acquire_lock_at(&scratch, Duration::ZERO, Duration::from_millis(1));
    assert!(third.is_some());
    drop(third);
    assert!(!scratch.exists());
}

// ---------------------------------------------------------------------------
// One arm on one image
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Plain `git worktree add`: the oracle.
    Oracle,
    /// The clone backend.
    Subject,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Oracle => "plain-git",
            Kind::Subject => "clone",
        }
    }
}

struct Cfg<'a> {
    kind: Kind,
    vol: &'a IsolatedVolume,
    files: usize,
    rungs: &'a [usize],
    pair: usize,
    order: ArmOrder,
    /// Wait for a quiet host before each timed phase (measurement), or not
    /// (default tests).
    wait: bool,
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn load_1m() -> Option<f64> {
    let mut l = [0f64; 1];
    // SAFETY: `l` has room for one sample, which is what is asked for.
    let n = unsafe { libc::getloadavg(l.as_mut_ptr(), 1) };
    (n >= 1).then_some(l[0])
}

/// Reads the 1-minute load average, waits up to 5 minutes for it to fall
/// below 4 when `wait` is set (another measurement may be running on this
/// host), and says what it saw. A phase that starts with `below_4` false is
/// noisy.
fn quiet_host(wait: bool) -> Value {
    let first = load_1m();
    let started = Instant::now();
    let mut now = first;
    while wait && now.is_some_and(|l| l >= 4.0) && started.elapsed() < Duration::from_secs(300) {
        std::thread::sleep(Duration::from_secs(10));
        now = load_1m();
    }
    json!({
        "load_1m_first": first,
        "load_1m_at_start": now,
        "waited_s": started.elapsed().as_secs(),
        "below_4": now.is_some_and(|l| l < 4.0),
    })
}

/// A small deterministic stream (xorshift64*), so file contents are fixed by
/// the file number alone.
struct Stream(u64);

impl Stream {
    fn new(i: u64) -> Self {
        Stream((i + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}

/// Where tracked file `i` lives: 100 files to a leaf directory, ten leaves to
/// a middle directory. Leaves 100,000 files in 1,000 leaf and 100 middle
/// directories.
fn file_rel(i: usize) -> PathBuf {
    let leaf = i / 100;
    PathBuf::from(format!("d{:03}/s{}/f{i:06}.dat", leaf / 10, leaf % 10))
}

/// Content of file `i`: 200 to 2,199 bytes of text unique to `i`. Every file
/// is smaller than an APFS allocation block's worth of several, so a
/// plain-Git worktree pays whole-block allocation per file.
fn file_body(i: usize) -> Vec<u8> {
    let mut s = Stream::new(i as u64);
    let len = 200 + (s.next() % 2000) as usize;
    let mut out = format!("file {i}\n").into_bytes();
    while out.len() < len {
        out.extend_from_slice(format!("{:016x}\n", s.next()).as_bytes());
    }
    out.truncate(len);
    out
}

/// Builds the synthetic repository: `files` tracked files, one commit on
/// `main`, packed, index fresh. Returns the commit id. No file of any real
/// project is read or copied.
fn make_repo(git: &GitEnv, repo: &Path, files: usize) -> Result<String, String> {
    fs::create_dir_all(repo).map_err(|e| format!("create repo: {e}"))?;
    let mut made_dir: Option<PathBuf> = None;
    for i in 0..files {
        let rel = file_rel(i);
        let dir = repo.join(rel.parent().expect("file has a directory"));
        if made_dir.as_deref() != Some(dir.as_path()) {
            fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
            made_dir = Some(dir);
        }
        let mut f = fs::File::create(repo.join(&rel)).map_err(|e| format!("create file: {e}"))?;
        f.write_all(&file_body(i))
            .map_err(|e| format!("write file: {e}"))?;
    }
    let ok = |args: &[&str]| -> Result<String, String> {
        let out = git.run(repo, 0, args)?;
        if out.code == Some(0) {
            Ok(out.stdout)
        } else {
            Err(format!(
                "git {} exited with {:?}: {}",
                args.join(" "),
                out.code,
                out.stderr.trim()
            ))
        }
    };
    ok(&["init", "-q", "-b", "main"])?;
    ok(&["add", "-A"])?;
    ok(&["commit", "-q", "-m", "synthetic repository"])?;
    ok(&["repack", "-a", "-d", "-q"])?;
    // The index is stat-fresh, so no later status call rewrites it.
    ok(&["status", "--porcelain"])?;
    Ok(ok(&["rev-parse", "HEAD"])?.trim().to_string())
}

/// Allocated bytes of a file: `st_blocks` in 512-byte units.
fn allocated(m: &fs::Metadata) -> u64 {
    m.blocks() * 512
}

/// What Git keeps per added worktree under `<repo>/.git/worktrees/`: the index
/// (size and allocated bytes) and everything else in the admin directory.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Admin {
    dirs: u64,
    index_size: u64,
    index_alloc: u64,
    other_alloc: u64,
}

fn admin_usage(repo: &Path) -> Admin {
    let mut a = Admin::default();
    let Ok(rd) = fs::read_dir(repo.join(".git/worktrees")) else {
        return a;
    };
    for dir in rd.flatten() {
        a.dirs += 1;
        let Ok(files) = fs::read_dir(dir.path()) else {
            continue;
        };
        for f in files.flatten() {
            let Ok(m) = f.metadata() else { continue };
            if f.file_name() == "index" {
                a.index_size += m.len();
                a.index_alloc += allocated(&m);
            } else {
                a.other_alloc += allocated(&m);
            }
        }
    }
    a
}

fn clone_backend_for(home: &Path) -> CloneBackend {
    let git = Git::new().scrubbed(home);
    CloneBackend::new(std::sync::Arc::new(PathRepoResolver::with_git(git.clone()))).with_git(git)
}

fn mib(bytes: f64) -> f64 {
    bytes / (1024.0 * 1024.0)
}

fn claim_label(delta: i64) -> &'static str {
    match claim(delta, NOISE_FLOOR_BYTES) {
        Claim::Above(_) => "above_floor",
        Claim::BelowFloor => "below_floor",
    }
}

/// Runs one arm on one fresh image: builds the repository, reads the baseline,
/// then adds worktrees up to each rung and records what the volume says. The
/// first record is the arm's, then one per rung; the arm record carries an
/// `error` if the run stopped early.
fn run_arm(cfg: &Cfg<'_>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut arm_failures: Vec<String> = Vec::new();
    let arm_load = quiet_host(cfg.wait);
    let order_position = match (cfg.kind, cfg.order) {
        (Kind::Oracle, ArmOrder::OracleFirst) | (Kind::Subject, ArmOrder::SubjectFirst) => 0,
        _ => 1,
    };
    let result = (|| -> Result<(), String> {
        let base = cfg.vol.mount_path().join(cfg.kind.label());
        let home = base.join("home");
        let repo = base.join("repo");
        let wts = base.join("wts");
        for d in [&home, &wts] {
            fs::create_dir_all(d).map_err(|e| format!("create {}: {e}", d.display()))?;
        }
        let git = GitEnv::new(&home);
        let backend = clone_backend_for(&home);

        let built = Instant::now();
        let head = make_repo(&git, &repo, cfg.files)?;
        let build_s = built.elapsed().as_secs_f64();
        let base_cohort = cohort(&[&repo]).map_err(|e| format!("baseline cohort: {e}"))?;
        let free0 = cfg
            .vol
            .free_bytes()
            .map_err(|e| format!("free space: {e}"))?;
        std::thread::sleep(Duration::from_secs(2));
        let free0_again = cfg
            .vol
            .free_bytes()
            .map_err(|e| format!("free space: {e}"))?;
        out.push(json!({
            "record": "arm",
            "pair": cfg.pair,
            "arm": cfg.kind.label(),
            "order": cfg.order.label(),
            "order_position": order_position,
            "files": cfg.files,
            "rungs": cfg.rungs,
            "volume_capacity_note": "sparse APFS image, one per arm per pair",
            "repo_build_s": build_s,
            "repo_distinct_bytes": base_cohort.distinct_bytes,
            "repo_measured_files": base_cohort.measured_files,
            "repo_unmeasurable": base_cohort.unmeasurable.len(),
            "free_bytes_baseline": free0,
            "baseline_drift_2s_bytes": free0_again as i64 - free0 as i64,
            "load_1m_first": arm_load["load_1m_first"],
            "load_1m_at_start": arm_load["load_1m_at_start"],
            "waited_s": arm_load["waited_s"],
            "noisy": !arm_load["below_4"].as_bool().unwrap_or(false),
        }));

        let mut wt_paths: Vec<PathBuf> = Vec::new();
        let mut delegated = 0usize;
        for &rung in cfg.rungs {
            let load = quiet_host(cfg.wait);
            let mut failures: Vec<String> = Vec::new();
            let mut create_ms: Vec<f64> = Vec::new();
            while wt_paths.len() < rung {
                let i = wt_paths.len();
                let req = CreateRequest {
                    repo: RepoId::new(repo.to_string_lossy()),
                    worktree_path: wts.join(format!("w{i}")),
                    target: Target::NewBranch {
                        name: format!("e6/{i}"),
                        at: CommitId::new(head.clone()),
                    },
                };
                let started = Instant::now();
                let created = match cfg.kind {
                    Kind::Oracle => PlainGit.create_view(&req).map(|_| ()),
                    Kind::Subject => match backend.create(&req, &CreateOptions::default()) {
                        Ok(CreateOutcome::Created(_)) => Ok(()),
                        Ok(CreateOutcome::Delegate(cause)) => {
                            delegated += 1;
                            failures.push(format!("create {i}: delegated to plain Git ({cause})"));
                            PlainGit.create_view(&req).map(|_| ())
                        }
                        Err(e) => Err(e),
                    },
                };
                create_ms.push(ms(started.elapsed()));
                created.map_err(|e| format!("create worktree {i}: {e}"))?;
                wt_paths.push(req.worktree_path);
            }
            let free1 = cfg
                .vol
                .free_bytes()
                .map_err(|e| format!("free space: {e}"))?;
            std::thread::sleep(Duration::from_secs(2));
            let free1_again = cfg
                .vol
                .free_bytes()
                .map_err(|e| format!("free space: {e}"))?;
            let delta = free0 as i64 - free1 as i64;
            let admin = admin_usage(&repo);

            let counted = Instant::now();
            let mut roots: Vec<&Path> = vec![&repo];
            roots.extend(wt_paths.iter().map(PathBuf::as_path));
            let c = cohort(&roots).map_err(|e| format!("cohort at rung {rung}: {e}"))?;
            let cohort_s = counted.elapsed().as_secs_f64();
            if (c.measured_files + c.unmeasurable.len()) < (rung + 1) * cfg.files {
                failures.push(format!(
                    "cohort saw {} files, fewer than {} trees of {} tracked files",
                    c.measured_files + c.unmeasurable.len(),
                    rung + 1,
                    cfg.files
                ));
            }
            if cfg.kind == Kind::Subject && c.shared_bytes == 0 {
                failures.push("the clone arm shares no extent: nothing was cloned".into());
            }
            let grew = c.distinct_bytes as i64 - base_cohort.distinct_bytes as i64;
            let residual = delta - grew;

            let newest = wt_paths.last().expect("a rung adds a worktree");
            let tracked = git
                .run(newest, 0, &["ls-files"])
                .map(|o| o.stdout.lines().count())
                .map_err(|e| format!("ls-files: {e}"))?;
            let status = git
                .run_with(newest, 0, &["status", "--porcelain"], false)
                .map_err(|e| format!("status: {e}"))?;
            let clean = status.code == Some(0) && status.stdout.is_empty();
            if !clean {
                failures.push(format!("newest worktree is not clean: {:?}", status.stdout));
            }
            if tracked != cfg.files {
                failures.push(format!(
                    "newest worktree tracks {tracked}, want {}",
                    cfg.files
                ));
            }

            out.push(json!({
                "record": "rung",
                "pair": cfg.pair,
                "arm": cfg.kind.label(),
                "order": cfg.order.label(),
                "order_position": order_position,
                "files": cfg.files,
                "rung": rung,
                "free_bytes_before": free0,
                "free_bytes_after": free1,
                "drift_2s_bytes": free1_again as i64 - free1 as i64,
                "delta_bytes": delta,
                "claim": claim_label(delta),
                "delta_per_file_bytes": per_file(delta, rung, cfg.files, NOISE_FLOOR_BYTES),
                "create_ms": create_ms,
                "delegated": delegated,
                "admin_dirs": admin.dirs,
                "index_size_bytes": admin.index_size,
                "index_alloc_bytes": admin.index_alloc,
                "admin_other_alloc_bytes": admin.other_alloc,
                "cohort": {
                    "distinct_bytes": c.distinct_bytes,
                    "shared_bytes": c.shared_bytes,
                    "private_bytes": c.private_bytes,
                    "measured_files": c.measured_files,
                    "unmeasurable": c.unmeasurable.len(),
                    "seconds": cohort_s,
                },
                "distinct_growth_bytes": grew,
                "residual_bytes": residual,
                "residual_claim": claim_label(residual),
                "residual_per_file_bytes": per_file(residual, rung, cfg.files, NOISE_FLOOR_BYTES),
                "newest_tracked_files": tracked,
                "newest_clean": clean,
                "load_1m_first": load["load_1m_first"],
                "load_1m_at_start": load["load_1m_at_start"],
                "waited_s": load["waited_s"],
                "noisy": !load["below_4"].as_bool().unwrap_or(false),
                "failures": failures,
            }));
            eprintln!(
                "pair {} {} rung {rung}: delta {:.1} MiB ({}), residual {:.1} MiB",
                cfg.pair,
                cfg.kind.label(),
                mib(delta as f64),
                claim_label(delta),
                mib(residual as f64)
            );
        }
        Ok(())
    })();
    if let Err(e) = result {
        arm_failures.push(e);
    }
    out.push(json!({
        "record": "arm_end",
        "pair": cfg.pair,
        "arm": cfg.kind.label(),
        "error": arm_failures,
    }));
    out
}

fn rung_records(records: &[Value]) -> Vec<&Value> {
    records.iter().filter(|r| r["record"] == "rung").collect()
}

fn assert_no_arm_error(records: &[Value]) {
    let end = records
        .iter()
        .find(|r| r["record"] == "arm_end")
        .expect("an arm_end record");
    assert_eq!(end["error"], json!([]), "{end:#}");
}

fn tiny_pair(order: ArmOrder) -> Option<Vec<Value>> {
    let vol = IsolatedVolume::create(TINY_VOLUME_MIB);
    let vol = match vol {
        Ok(v) => v,
        Err(e) => {
            assert!(
                std::env::var(REQUIRE_VOLUME_ENV).as_deref() != Ok("1"),
                "isolated APFS image required: {e}"
            );
            eprintln!(
                "SKIPPED metadata_scale tiny run: cannot create an isolated APFS image ({e})."
            );
            return None;
        }
    };
    let kind = match order {
        ArmOrder::OracleFirst => Kind::Oracle,
        ArmOrder::SubjectFirst => Kind::Subject,
    };
    Some(run_arm(&Cfg {
        kind,
        vol: &vol,
        files: TINY_FILES,
        rungs: &TINY_RUNGS,
        pair: 0,
        order,
        wait: false,
    }))
}

#[test]
fn the_oracle_arm_records_every_rung_and_shares_nothing() {
    let Some(records) = tiny_pair(ArmOrder::OracleFirst) else {
        return;
    };
    assert_no_arm_error(&records);
    let rungs = rung_records(&records);
    assert_eq!(rungs.len(), TINY_RUNGS.len(), "{records:#?}");
    for (r, want) in rungs.iter().zip(TINY_RUNGS) {
        assert_eq!(r["rung"], want);
        assert_eq!(r["failures"], json!([]), "{r:#}");
        assert!(r["delta_bytes"].as_i64().unwrap() > 0, "{r:#}");
        assert_eq!(r["cohort"]["shared_bytes"], 0, "{r:#}");
        // Every added tree holds every tracked file.
        assert_eq!(r["newest_tracked_files"], TINY_FILES, "{r:#}");
        assert_eq!(r["newest_clean"], true, "{r:#}");
    }
    // More worktrees cost more.
    let d: Vec<i64> = rungs
        .iter()
        .map(|r| r["delta_bytes"].as_i64().unwrap())
        .collect();
    assert!(d.windows(2).all(|w| w[0] < w[1]), "{d:?}");
}

#[test]
fn the_clone_arm_records_every_rung_shares_extents_and_costs_less() {
    let (Some(clone), Some(oracle)) = (
        tiny_pair(ArmOrder::SubjectFirst),
        tiny_pair(ArmOrder::OracleFirst),
    ) else {
        return;
    };
    assert_no_arm_error(&clone);
    assert_no_arm_error(&oracle);
    let rc = rung_records(&clone);
    let ro = rung_records(&oracle);
    assert_eq!(rc.len(), TINY_RUNGS.len(), "{clone:#?}");
    for r in &rc {
        assert_eq!(r["failures"], json!([]), "{r:#}");
        assert!(r["cohort"]["shared_bytes"].as_u64().unwrap() > 0, "{r:#}");
        assert_eq!(r["delegated"], 0, "{r:#}");
        assert_eq!(r["newest_tracked_files"], TINY_FILES, "{r:#}");
        assert_eq!(r["newest_clean"], true, "{r:#}");
    }
    let last = |v: &[&Value]| v.last().unwrap()["delta_bytes"].as_i64().unwrap();
    assert!(
        last(&rc) < last(&ro),
        "clone {} vs plain git {}",
        last(&rc),
        last(&ro)
    );
}

#[test]
fn arm_records_state_the_setup_and_the_load() {
    let Some(records) = tiny_pair(ArmOrder::OracleFirst) else {
        return;
    };
    let arm = records
        .iter()
        .find(|r| r["record"] == "arm")
        .expect("an arm record");
    assert_eq!(arm["arm"], "plain-git");
    assert_eq!(arm["files"], TINY_FILES);
    assert_eq!(arm["order"], "oracle-first");
    assert!(arm["repo_distinct_bytes"].as_u64().unwrap() > 0);
    assert!(arm.get("load_1m_at_start").is_some());
}

// ---------------------------------------------------------------------------
// The summary: raw records in, tables out (pure)
// ---------------------------------------------------------------------------

fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).expect("no NaN"));
    let n = v.len();
    Some(if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    })
}

/// `median [min to max]` with `digits` decimals, or `n/a`.
fn spread(v: &[f64], digits: usize) -> String {
    match median(v.to_vec()) {
        None => "n/a".into(),
        Some(m) => {
            let lo = v.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            format!("{m:.digits$} [{lo:.digits$} to {hi:.digits$}]")
        }
    }
}

fn rung_rows<'a>(records: &'a [Value], arm: &str, rung: usize) -> Vec<&'a Value> {
    records
        .iter()
        .filter(|r| r["record"] == "rung" && r["arm"] == arm && r["rung"] == rung)
        .collect()
}

fn f(v: &Value, key: &str) -> f64 {
    v[key].as_f64().unwrap_or(f64::NAN)
}

/// How many of `rows` have `key` set (a quoted number), as `k of n`.
fn quoted(rows: &[&Value], key: &str) -> String {
    format!(
        "{} of {}",
        rows.iter().filter(|r| !r[key].is_null()).count(),
        rows.len()
    )
}

fn summarize(records: &[Value], rungs: &[usize]) -> String {
    use std::fmt::Write as _;
    let mut s = String::new();
    let arms = ["plain-git", "clone"];
    let files = records
        .iter()
        .find(|r| r["record"] == "arm")
        .map_or(0, |r| r["files"].as_u64().unwrap_or(0) as usize);
    let _ = writeln!(
        s,
        "# E6-lite summary (generated from rungs.jsonl by `summarize_e6_lite`)\n\n\
         Files per tree: {files}. Noise floor: {} MiB. Median [min to max] over pairs. \
         A number is quoted only when its delta is at or above the floor; `k of n` says how many pairs were.\n",
        NOISE_FLOOR_BYTES / (1024 * 1024)
    );

    let _ = writeln!(s, "## Free-space delta per rung (MiB) and per file (B)\n");
    let _ = writeln!(
        s,
        "| Arm | Worktrees | Pairs | Delta MiB | Quoted | Per file per worktree, B | Drift 2 s later, MiB |\n|---|---|---|---|---|---|---|"
    );
    for arm in arms {
        for &rung in rungs {
            let rows = rung_rows(records, arm, rung);
            if rows.is_empty() {
                continue;
            }
            let d: Vec<f64> = rows.iter().map(|r| mib(f(r, "delta_bytes"))).collect();
            let pf: Vec<f64> = rows
                .iter()
                .filter_map(|r| r["delta_per_file_bytes"].as_f64())
                .collect();
            let dr: Vec<f64> = rows.iter().map(|r| mib(f(r, "drift_2s_bytes"))).collect();
            let _ = writeln!(
                s,
                "| {arm} | {rung} | {} | {} | {} | {} | {} |",
                rows.len(),
                spread(&d, 1),
                quoted(&rows, "delta_per_file_bytes"),
                spread(&pf, 0),
                spread(&dr, 2)
            );
        }
    }

    let _ = writeln!(
        s,
        "\n## Slope between rungs: bytes per file per added worktree\n\n\
         The floor applies to the difference of the two deltas. One row per pair of consecutive rungs.\n"
    );
    let _ = writeln!(
        s,
        "| Arm | From to | Pairs | Quoted | Slope, B per file per worktree |\n|---|---|---|---|---|"
    );
    for arm in arms {
        for w in rungs.windows(2) {
            let mut slopes = Vec::new();
            let mut n = 0;
            for r0 in rung_rows(records, arm, w[0]) {
                for r1 in rung_rows(records, arm, w[1]) {
                    if r0["pair"] != r1["pair"] {
                        continue;
                    }
                    n += 1;
                    if let Some(x) = step_slope(
                        (w[0], r0["delta_bytes"].as_i64().unwrap_or(0)),
                        (w[1], r1["delta_bytes"].as_i64().unwrap_or(0)),
                        files,
                        NOISE_FLOOR_BYTES,
                    ) {
                        slopes.push(x);
                    }
                }
            }
            if n == 0 {
                continue;
            }
            let _ = writeln!(
                s,
                "| {arm} | {} to {} | {n} | {} of {n} | {} |",
                w[0],
                w[1],
                slopes.len(),
                spread(&slopes, 0)
            );
        }
    }

    let _ = writeln!(
        s,
        "\n## Where the delta goes [modeled: arithmetic on measured parts]\n\n\
         `data growth` is the growth of distinct physical bytes from item 0.8's extent accounting (file data and every file Git keeps, the index included); \
         `residual` is the delta minus that growth: directory entries, inodes and B-tree space. \
         `index` is the allocated bytes of the added worktrees' Git index files, per worktree.\n"
    );
    let _ = writeln!(
        s,
        "| Arm | Worktrees | Data growth MiB | Residual MiB | Residual quoted | Residual per file per worktree, B | Index per worktree, KiB (size) | Index per worktree, KiB (allocated) | Unmeasurable files |\n|---|---|---|---|---|---|---|---|---|"
    );
    for arm in arms {
        for &rung in rungs {
            let rows = rung_rows(records, arm, rung);
            if rows.is_empty() {
                continue;
            }
            let g: Vec<f64> = rows
                .iter()
                .map(|r| mib(f(r, "distinct_growth_bytes")))
                .collect();
            let res: Vec<f64> = rows.iter().map(|r| mib(f(r, "residual_bytes"))).collect();
            let rp: Vec<f64> = rows
                .iter()
                .filter_map(|r| r["residual_per_file_bytes"].as_f64())
                .collect();
            let per = |key: &str| -> Vec<f64> {
                rows.iter()
                    .map(|r| f(r, key) / rung as f64 / 1024.0)
                    .collect()
            };
            let un: Vec<f64> = rows
                .iter()
                .map(|r| r["cohort"]["unmeasurable"].as_f64().unwrap_or(f64::NAN))
                .collect();
            let _ = writeln!(
                s,
                "| {arm} | {rung} | {} | {} | {} | {} | {} | {} | {} |",
                spread(&g, 1),
                spread(&res, 1),
                quoted(&rows, "residual_per_file_bytes"),
                spread(&rp, 0),
                spread(&per("index_size_bytes"), 0),
                spread(&per("index_alloc_bytes"), 0),
                spread(&un, 0)
            );
        }
    }

    let _ = writeln!(
        s,
        "\n## Clone over plain Git, same pair and rung [modeled]\n\n\
         Only where both deltas are at or above the floor.\n"
    );
    let _ = writeln!(s, "| Worktrees | Pairs | Ratio |\n|---|---|---|");
    for &rung in rungs {
        let mut ratios = Vec::new();
        let mut n = 0;
        for c in rung_rows(records, "clone", rung) {
            for p in rung_rows(records, "plain-git", rung) {
                if c["pair"] != p["pair"] {
                    continue;
                }
                n += 1;
                if !c["delta_per_file_bytes"].is_null() && !p["delta_per_file_bytes"].is_null() {
                    ratios.push(f(c, "delta_bytes") / f(p, "delta_bytes"));
                }
            }
        }
        if n > 0 {
            let _ = writeln!(
                s,
                "| {rung} | {} of {n} | {} |",
                ratios.len(),
                spread(&ratios, 3)
            );
        }
    }

    let _ = writeln!(s, "\n## Setup and host load\n");
    let _ = writeln!(
        s,
        "| Arm | Pair | Order | Load at arm start | Waited s | Noisy rungs | Failures | Create, one worktree, ms (median) |\n|---|---|---|---|---|---|---|---|"
    );
    for a in records.iter().filter(|r| r["record"] == "arm") {
        let rows: Vec<&Value> = records
            .iter()
            .filter(|r| r["record"] == "rung" && r["arm"] == a["arm"] && r["pair"] == a["pair"])
            .collect();
        let noisy = rows.iter().filter(|r| r["noisy"] == true).count();
        let fails: usize = rows
            .iter()
            .map(|r| r["failures"].as_array().map_or(0, Vec::len))
            .sum();
        let ms_all: Vec<f64> = rows
            .iter()
            .flat_map(|r| r["create_ms"].as_array().cloned().unwrap_or_default())
            .filter_map(|x| x.as_f64())
            .collect();
        let _ = writeln!(
            s,
            "| {} | {} | {} | {} | {} | {} of {} | {} | {} |",
            a["arm"].as_str().unwrap_or("?"),
            a["pair"],
            a["order"].as_str().unwrap_or("?"),
            a["load_1m_at_start"]
                .as_f64()
                .map_or("n/a".into(), |l| format!("{l:.2}")),
            a["waited_s"],
            noisy,
            rows.len(),
            fails,
            median(ms_all).map_or("n/a".into(), |m| format!("{m:.0}")),
        );
    }
    s
}

fn sample_rung(pair: usize, arm: &str, rung: usize, delta: i64) -> Value {
    json!({
        "record": "rung", "pair": pair, "arm": arm, "rung": rung, "files": 100_000,
        "delta_bytes": delta, "drift_2s_bytes": 0, "claim": claim_label(delta),
        "delta_per_file_bytes": per_file(delta, rung, 100_000, NOISE_FLOOR_BYTES),
        "distinct_growth_bytes": delta / 2, "residual_bytes": delta / 2,
        "residual_per_file_bytes": per_file(delta / 2, rung, 100_000, NOISE_FLOOR_BYTES),
        "index_size_bytes": 1000 * rung, "index_alloc_bytes": 4096 * rung,
        "cohort": {"unmeasurable": 0}, "create_ms": [100.0], "noisy": false, "failures": [],
    })
}

#[test]
fn the_summary_applies_the_floor_and_pairs_the_arms() {
    let mut recs = vec![
        json!({"record": "arm", "pair": 0, "arm": "clone", "files": 100_000,
        "order": "oracle-first", "load_1m_at_start": 1.0, "waited_s": 0}),
    ];
    // Clone: rung 1 is 30 MB (below the floor), rung 10 is 300 MB, rung 25 is 750 MB.
    for (rung, d) in [(1, 30_000_000), (10, 300_000_000), (25, 750_000_000)] {
        recs.push(sample_rung(0, "clone", rung, d));
        recs.push(sample_rung(0, "plain-git", rung, d * 10));
    }
    let text = summarize(&recs, &[1, 10, 25]);
    // Rung 1 of the clone arm is below the floor: delta shown, no per-file figure.
    assert!(
        text.contains("| clone | 1 | 1 | 28.6 [28.6 to 28.6] | 0 of 1 | n/a |"),
        "{text}"
    );
    // Rung 10: 300 MB over 10 trees of 100,000 files is 300 B per file.
    assert!(
        text.contains("| clone | 10 | 1 | 286.1 [286.1 to 286.1] | 1 of 1 | 300 [300 to 300] |"),
        "{text}"
    );
    // Step 10 to 25: 450 MB over 15 trees is 300 B per file per worktree.
    assert!(
        text.contains("| clone | 10 to 25 | 1 | 1 of 1 | 300 [300 to 300] |"),
        "{text}"
    );
    // Step 1 to 10 is 270 MB over 9 trees: also above the floor.
    assert!(
        text.contains("| clone | 1 to 10 | 1 | 1 of 1 | 300 [300 to 300] |"),
        "{text}"
    );
    // Ratio only where both arms are above the floor: rungs 1 (300 MB), 10, 25 all are for plain git, but clone rung 1 is not.
    assert!(text.contains("| 1 | 0 of 1 | n/a |"), "{text}");
    assert!(
        text.contains("| 10 | 1 of 1 | 0.100 [0.100 to 0.100] |"),
        "{text}"
    );
}

fn tool(program: &str, args: &[&str]) -> String {
    Command::new(program)
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|e| format!("unavailable: {e}"))
}

fn host_record() -> Value {
    json!({
        "record": "host",
        "macos": tool("sw_vers", &["-productVersion"]),
        "build": tool("sw_vers", &["-buildVersion"]),
        "cpu": tool("sysctl", &["-n", "machdep.cpu.brand_string"]),
        "ncpu": tool("sysctl", &["-n", "hw.ncpu"]),
        "memory_bytes": tool("sysctl", &["-n", "hw.memsize"]),
        "git": tool("git", &["--version"]),
        "profile": if cfg!(debug_assertions) { "debug (cargo test)" } else { "release" },
        "files": STANDARD_FILES,
        "rungs": STANDARD_RUNGS,
        "pairs": STANDARD_PAIRS,
        "volume_mib": STANDARD_VOLUME_MIB,
        "noise_floor_bytes": NOISE_FLOOR_BYTES,
    })
}

fn out_dir() -> PathBuf {
    let dir = std::env::var_os("TREEPOOL_E6_OUT")
        .map(PathBuf::from)
        .expect("set TREEPOOL_E6_OUT to the directory for the raw data");
    fs::create_dir_all(&dir).expect("create the output directory");
    dir
}

fn read_records(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
        .lines()
        .map(|l| serde_json::from_str(l).expect("a JSON line"))
        .collect()
}

#[test]
#[ignore = "slow measurement: needs hdiutil and about 12 GiB of scratch space (see the module docs)"]
fn record_e6_lite() {
    let dir = out_dir();
    let probe = IsolatedVolume::create(64);
    if let Err(e) = &probe {
        assert!(
            std::env::var(REQUIRE_VOLUME_ENV).as_deref() != Ok("1"),
            "record_e6_lite: isolated APFS image required: {e}"
        );
        eprintln!("SKIPPED record_e6_lite: cannot create an isolated APFS image ({e}).");
        return;
    }
    drop(probe);
    let path = dir.join("rungs.jsonl");
    let mut file = fs::File::create(&path).expect("create rungs.jsonl");
    let mut write = |v: &Value| {
        writeln!(file, "{v}").expect("write a record");
        file.flush().expect("flush");
    };
    write(&host_record());
    for pair in 0..STANDARD_PAIRS {
        // One pair at a time holds the shared timing lock (up to 30 minutes of
        // waiting; if it cannot be had, the pair runs without it and says so).
        let (lock, waited) = acquire_lock_at(
            Path::new(TIMING_LOCK),
            Duration::from_secs(30 * 60),
            Duration::from_secs(15),
        );
        if let Some(l) = &lock {
            l.release_on_kill();
        }
        write(&json!({
            "record": "lock",
            "pair": pair,
            "path": TIMING_LOCK,
            "acquired": lock.is_some(),
            "waited_s": waited.as_secs(),
        }));
        let order = ArmOrder::for_pair(pair);
        let kinds = match order {
            ArmOrder::OracleFirst => [Kind::Oracle, Kind::Subject],
            ArmOrder::SubjectFirst => [Kind::Subject, Kind::Oracle],
        };
        for kind in kinds {
            // A fresh image per arm per pair; detached and deleted when it
            // drops, before the next arm starts.
            let vol = IsolatedVolume::create(STANDARD_VOLUME_MIB).expect("isolated image");
            let records = run_arm(&Cfg {
                kind,
                vol: &vol,
                files: STANDARD_FILES,
                rungs: &STANDARD_RUNGS,
                pair,
                order,
                wait: true,
            });
            for r in &records {
                write(r);
            }
            drop(vol);
        }
        drop(lock);
    }
    let all = read_records(&path);
    fs::write(dir.join("summary.md"), summarize(&all, &STANDARD_RUNGS)).expect("write summary");
}

/// Rebuilds `summary.md` from the committed `rungs.jsonl`.
#[test]
#[ignore = "reads TREEPOOL_E6_OUT/rungs.jsonl and rewrites TREEPOOL_E6_OUT/summary.md"]
fn summarize_e6_lite() {
    let dir = out_dir();
    let all = read_records(&dir.join("rungs.jsonl"));
    fs::write(dir.join("summary.md"), summarize(&all, &STANDARD_RUNGS)).expect("write summary");
}

#[test]
fn the_scale_constants_are_the_backlog_item() {
    assert_eq!(STANDARD_FILES, 100_000);
    assert_eq!(STANDARD_RUNGS, [1, 10, 25]);
    assert_eq!(NOISE_FLOOR_BYTES, 64 * 1024 * 1024);
    // The 100,000 files really are laid out as the generator says.
    assert_eq!(file_rel(0), PathBuf::from("d000/s0/f000000.dat"));
    assert_eq!(file_rel(99_999), PathBuf::from("d099/s9/f099999.dat"));
}

#[test]
fn file_bodies_are_stable_unique_and_small() {
    assert_eq!(file_body(7), file_body(7));
    assert_ne!(file_body(7), file_body(8));
    for i in [0usize, 1, 99_999] {
        let n = file_body(i).len();
        assert!((200..2200).contains(&n), "{n}");
    }
}
