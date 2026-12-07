//! E17: cold versus warm cache (backlog v2 item E17), on the E1 harness.
//!
//! E1 ([`latency.rs`](latency.rs)) measured creation latency warm only. This
//! file adds the cold arm, for both the plain-Git arm and the clone arm, on the
//! same request, fixtures and "first clean `git status`" measure.
//!
//! # How the cold arm is made (no privilege)
//!
//! The system's disk-cache purge (`purge`) needs root and is a charter hard
//! stop, so it is not used. Instead every cell runs on a fresh, isolated
//! `hdiutil` sparse image. The cold cell builds the fixture, syncs, then
//! **detaches and re-attaches the image** before the timed run. Detaching
//! evicts the volume's cached pages, vnodes and metadata, so the first reads of
//! the fixture go to the device. [`record_e17_calibration`] measures how cold
//! that is: a read of the whole fixture before the remount, right after it, and
//! once more. What the method does not purge is stated in the evidence file.
//!
//! The four cells of a pair (plain or clone, warm or cold) each get their own
//! fresh image and their order rotates with the pair index.
//!
//! Timing rule (same as E1): this machine is shared. The 1-minute load average
//! is read, and the run waits up to five minutes for it to fall below
//! [`LOAD_LIMIT`], immediately before every timed section. The load is recorded
//! with every cell and a cell that did not settle is marked `noisy`, never
//! dropped.
//!
//! Shared lock (orchestrator rule, 2026-12-06): one timed pair at a time on the
//! machine. A pair (its four cells, fixture builds included) runs while this
//! process holds the directory `/tmp/tp-timing.lock` ([`TimingLock`], waits up
//! to 30 minutes, released on drop, on a panic and on SIGINT, SIGTERM and
//! SIGHUP). The 1-minute load average is still read after the lock is held.
//!
//! ```text
//! # TREEPOOL_E17_OUT must be an absolute path: cargo runs tests from the crate dir.
//! TREEPOOL_E17_OUT=$PWD/docs/gates/data/e17 \
//!   cargo test --release -p treepool-conformance --test latency_cold record_e17 -- --ignored --nocapture --test-threads=1
//! ```

use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use treepool_conformance::runner::PlainGit;
use treepool_conformance::swarm::GitEnv;
use treepool_core::backend::StorageBackend;
use treepool_core::clone::backend::{CloneBackend, PathRepoResolver};
use treepool_core::git::Git;
use treepool_core::types::{CommitId, CreateRequest, RepoId, Target};

// ---------------------------------------------------------------------------
// Load gate (timing rule), as in E1
// ---------------------------------------------------------------------------

const LOAD_LIMIT: f64 = 4.0;
const LOAD_WAIT: Duration = Duration::from_secs(300);

fn load1() -> Option<f64> {
    let mut a = [0f64; 3];
    // SAFETY: `a` has room for the three samples asked for.
    let n = unsafe { libc::getloadavg(a.as_mut_ptr(), 3) };
    (n >= 1).then_some(a[0])
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Settled {
    load: Option<f64>,
    settled: bool,
    waited_s: f64,
}

fn wait_for_load(
    mut read: impl FnMut() -> Option<f64>,
    mut sleep: impl FnMut(Duration),
    limit: f64,
    wait: Duration,
    step: Duration,
) -> Settled {
    let mut waited = Duration::ZERO;
    loop {
        let load = read();
        if load.is_some_and(|l| l < limit) {
            return Settled {
                load,
                settled: true,
                waited_s: waited.as_secs_f64(),
            };
        }
        if waited >= wait {
            return Settled {
                load,
                settled: false,
                waited_s: waited.as_secs_f64(),
            };
        }
        sleep(step);
        waited += step;
    }
}

fn settle_machine() -> Settled {
    wait_for_load(
        load1,
        std::thread::sleep,
        LOAD_LIMIT,
        LOAD_WAIT,
        Duration::from_secs(5),
    )
}

// ---------------------------------------------------------------------------
// Statistics
// ---------------------------------------------------------------------------

fn sorted(values: &[f64]) -> Vec<f64> {
    let mut v = values.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    v
}

fn median(values: &[f64]) -> Option<f64> {
    let v = sorted(values);
    match v.len() {
        0 => None,
        n if n % 2 == 1 => Some(v[n / 2]),
        n => Some((v[n / 2 - 1] + v[n / 2]) / 2.0),
    }
}

fn range(values: &[f64]) -> Option<(f64, f64)> {
    let v = sorted(values);
    Some((*v.first()?, *v.last()?))
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

// ---------------------------------------------------------------------------
// The repository under test (E1's generator, so the blobs are E1's blobs)
// ---------------------------------------------------------------------------

struct Xor(u64);

impl Xor {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn text(&mut self, len: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            let w = self.next();
            for k in 0..8 {
                if out.len() < len {
                    let b = (w >> (8 * k)) as u8;
                    out.push(if b % 16 == 15 { b'\n' } else { b' ' + (b % 95) });
                }
            }
        }
        out
    }
}

fn build_repo(root: &Path, home: &Path, files: usize, size: usize) -> Result<String, String> {
    fs::create_dir_all(root).map_err(|e| format!("create root: {e}"))?;
    fs::create_dir_all(home).map_err(|e| format!("create home: {e}"))?;
    let git = GitEnv::new(home);
    let ok = |args: &[&str]| -> Result<String, String> {
        let out = git.run(root, 0, args)?;
        if out.code == Some(0) {
            Ok(out.stdout)
        } else {
            Err(format!(
                "git {} exited {:?}: {}",
                args.join(" "),
                out.code,
                out.stderr.trim()
            ))
        }
    };
    ok(&["init", "-q", "-b", "main"])?;
    ok(&["config", "gc.auto", "0"])?;
    fs::write(root.join(".gitignore"), b"out/\n*.log\n").map_err(|e| e.to_string())?;
    for i in 0..files {
        let mut rng =
            Xor(0x9E37_79B9_7F4A_7C15 ^ ((i as u64 + 1).wrapping_mul(0xBF58_476D_1CE4_E5B9)));
        let dir = root.join(format!("data/d{:02}", i % 20));
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        fs::write(dir.join(format!("f{i:05}.txt")), rng.text(size)).map_err(|e| e.to_string())?;
    }
    fs::create_dir_all(root.join("scripts")).map_err(|e| e.to_string())?;
    fs::write(root.join("scripts/run.sh"), b"#!/bin/sh\necho ok\n").map_err(|e| e.to_string())?;
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            root.join("scripts/run.sh"),
            fs::Permissions::from_mode(0o755),
        )
        .map_err(|e| e.to_string())?;
    }
    std::os::unix::fs::symlink("data/d00/f00000.txt", root.join("latest"))
        .map_err(|e| e.to_string())?;
    ok(&["add", "-A"])?;
    ok(&["commit", "-q", "-m", "e1 fixture"])?;
    Ok(ok(&["rev-parse", "HEAD"])?.trim().to_string())
}

struct Rig {
    root: PathBuf,
    wts: PathBuf,
    home: PathBuf,
    head: String,
    build_ms: f64,
}

impl Rig {
    fn build(parent: &Path, label: &str, files: usize, bytes: usize) -> Result<Rig, String> {
        let dir = parent.join(label);
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let dir = fs::canonicalize(&dir).map_err(|e| e.to_string())?;
        let (root, home, wts) = (dir.join("repo"), dir.join("home"), dir.join("wts"));
        fs::create_dir_all(&wts).map_err(|e| e.to_string())?;
        let t = Instant::now();
        let head = build_repo(&root, &home, files, bytes)?;
        Ok(Rig {
            root,
            wts,
            home,
            head,
            build_ms: ms(t.elapsed()),
        })
    }

    fn git(&self) -> GitEnv {
        GitEnv::new(&self.home)
    }

    fn repo_id(&self) -> RepoId {
        RepoId::new(self.root.to_string_lossy())
    }

    fn clone_backend(&self) -> CloneBackend {
        let git = Git::new().scrubbed(&self.home);
        CloneBackend::new(Arc::new(PathRepoResolver::with_git(git.clone()))).with_git(git)
    }
}

/// Image size: plain Git writes every file in a whole number of 4 KiB blocks
/// in every worktree, plus the repository and headroom. The image is sparse.
fn volume_mib(files: usize, bytes: usize, width: usize) -> u64 {
    let per_file = (bytes.max(1).div_ceil(4096) * 4096) as u64;
    let per_wt = (files as u64 * per_file) >> 20;
    (256 + per_wt * (width.max(5) as u64 + 3)).max(256)
}

// ---------------------------------------------------------------------------
// An isolated volume that can be remounted
// ---------------------------------------------------------------------------

fn hdiutil(args: &[&std::ffi::OsStr]) -> Result<(), String> {
    let out = Command::new("hdiutil")
        .args(args)
        .output()
        .map_err(|e| format!("cannot run hdiutil: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "hdiutil {} failed ({}): {}",
            args.first()
                .map_or_else(String::new, |a| a.to_string_lossy().into_owned()),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// A fixed-size APFS sparse image under the temp dir, mounted without root,
/// that can be detached and attached again at the same mount point. Detached
/// and deleted on drop.
struct ColdVolume {
    dir: PathBuf,
    mount: PathBuf,
    image: PathBuf,
    attached: bool,
}

impl ColdVolume {
    fn create(size_mib: u64) -> Result<Self, String> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let base = fs::canonicalize(std::env::temp_dir()).map_err(|e| format!("temp dir: {e}"))?;
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = base.join(format!("treepool-e17-{}-{n}", std::process::id()));
        let mount = dir.join("mnt");
        let image = dir.join("vol.sparseimage");
        fs::create_dir_all(&mount).map_err(|e| format!("{}: {e}", mount.display()))?;
        let mut vol = Self {
            dir,
            mount,
            image,
            attached: false,
        };
        let size = format!("{size_mib}m");
        hdiutil(&[
            "create".as_ref(),
            "-size".as_ref(),
            size.as_ref(),
            "-fs".as_ref(),
            "APFS".as_ref(),
            "-volname".as_ref(),
            "treepool-e17".as_ref(),
            "-type".as_ref(),
            "SPARSE".as_ref(),
            vol.image.as_os_str(),
        ])?;
        vol.attach()?;
        fs::File::create(vol.mount.join(".metadata_never_index"))
            .map_err(|e| format!("marker file: {e}"))?;
        Ok(vol)
    }

    fn attach(&mut self) -> Result<(), String> {
        hdiutil(&[
            "attach".as_ref(),
            "-nobrowse".as_ref(),
            "-noverify".as_ref(),
            "-noautoopen".as_ref(),
            "-mountpoint".as_ref(),
            self.mount.as_os_str(),
            self.image.as_os_str(),
        ])?;
        self.attached = true;
        Ok(())
    }

    fn detach(&mut self) -> Result<(), String> {
        let mut last = String::new();
        for attempt in 0..6 {
            let mut args: Vec<&std::ffi::OsStr> = vec!["detach".as_ref()];
            if attempt >= 3 {
                args.push("-force".as_ref());
            }
            args.push(self.mount.as_os_str());
            match hdiutil(&args) {
                Ok(()) => {
                    self.attached = false;
                    return Ok(());
                }
                Err(e) => last = e,
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Err(last)
    }

    fn mount_path(&self) -> &Path {
        &self.mount
    }

    /// Flush, detach and attach the same image at the same mount point. Returns
    /// the milliseconds it took. Every cached page, vnode and metadata buffer of
    /// the volume is dropped by the unmount.
    fn remount(&mut self) -> Result<f64, String> {
        let t = Instant::now();
        // SAFETY: sync takes no arguments.
        unsafe { libc::sync() };
        self.detach()?;
        self.attach()?;
        Ok(ms(t.elapsed()))
    }
}

impl Drop for ColdVolume {
    fn drop(&mut self) {
        let detached = !self.attached || self.detach().is_ok();
        if detached {
            let _ = fs::remove_dir_all(&self.dir);
        } else {
            eprintln!(
                "treepool e17: could not detach {}; leaving {} for manual cleanup",
                self.mount.display(),
                self.dir.display()
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Shared timing lock (orchestrator rule: one timed pair at a time)
// ---------------------------------------------------------------------------

/// The orchestrator's lock directory. Every worker takes it with `mkdir` before
/// a timed pair and removes it with `rmdir` after.
const TIMING_LOCK: &str = "/tmp/tp-timing.lock";
const LOCK_WAIT: Duration = Duration::from_secs(30 * 60);

static LOCK_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static LOCK_C: std::sync::OnceLock<std::ffi::CString> = std::sync::OnceLock::new();

extern "C" fn release_on_signal(sig: libc::c_int) {
    if LOCK_HELD.swap(false, std::sync::atomic::Ordering::SeqCst) {
        if let Some(path) = LOCK_C.get() {
            // SAFETY: rmdir with a NUL-terminated path is async-signal-safe.
            unsafe { libc::rmdir(path.as_ptr()) };
        }
    }
    // SAFETY: restore the default action and re-raise so the exit status is the signal's.
    unsafe {
        libc::signal(sig, libc::SIG_DFL);
        libc::raise(sig);
    }
}

/// Holds the lock directory; removes it on drop (including a panic) and on
/// SIGINT, SIGTERM and SIGHUP.
struct TimingLock {
    path: PathBuf,
    waited: f64,
}

impl TimingLock {
    fn acquire(path: &Path, wait: Duration, step: Duration) -> Result<TimingLock, String> {
        let started = Instant::now();
        loop {
            match fs::create_dir(path) {
                Ok(()) => {
                    if let Ok(c) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) {
                        let _ = LOCK_C.set(c);
                    }
                    if LOCK_C
                        .get()
                        .is_some_and(|c| c.as_bytes() == path.as_os_str().as_encoded_bytes())
                    {
                        LOCK_HELD.store(true, std::sync::atomic::Ordering::SeqCst);
                        for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
                            // SAFETY: the handler only calls async-signal-safe functions.
                            unsafe {
                                libc::signal(
                                    sig,
                                    release_on_signal as *const () as libc::sighandler_t,
                                )
                            };
                        }
                    }
                    return Ok(TimingLock {
                        path: path.to_path_buf(),
                        waited: started.elapsed().as_secs_f64(),
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if started.elapsed() >= wait {
                        return Err(format!(
                            "timing lock {} still held after {:.0} s",
                            path.display(),
                            started.elapsed().as_secs_f64()
                        ));
                    }
                    std::thread::sleep(step);
                }
                Err(e) => return Err(format!("timing lock {}: {e}", path.display())),
            }
        }
    }

    /// Takes the shared lock: waits up to 30 minutes, polling every 15 s.
    fn shared() -> Result<TimingLock, String> {
        let path = std::env::var("TREEPOOL_E17_LOCK").unwrap_or_else(|_| TIMING_LOCK.into());
        Self::acquire(Path::new(&path), LOCK_WAIT, Duration::from_secs(15))
    }

    fn waited_s(&self) -> f64 {
        self.waited
    }
}

impl Drop for TimingLock {
    fn drop(&mut self) {
        LOCK_HELD.store(false, std::sync::atomic::Ordering::SeqCst);
        let _ = fs::remove_dir(&self.path);
    }
}

// ---------------------------------------------------------------------------
// Arms and the timed request (E1's, for the two candidate arms)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Arm {
    Plain,
    Clone,
}

impl Arm {
    fn label(self) -> &'static str {
        match self {
            Arm::Plain => "plain",
            Arm::Clone => "clone",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Temp {
    Warm,
    Cold,
}

impl Temp {
    fn label(self) -> &'static str {
        match self {
            Temp::Warm => "warm",
            Temp::Cold => "cold",
        }
    }
}

type CellKind = (Arm, Temp);

/// The four cells of one pair, in the order they run. The base order rotates
/// by the pair index, so over four pairs every cell runs at every position.
fn cell_order(pair: usize) -> Vec<CellKind> {
    let mut order = vec![
        (Arm::Plain, Temp::Warm),
        (Arm::Clone, Temp::Warm),
        (Arm::Plain, Temp::Cold),
        (Arm::Clone, Temp::Cold),
    ];
    order.rotate_left(pair % 4);
    order
}

/// `plain-cold,clone-warm`: the cells a resumed run is limited to.
fn parse_cell_filter(text: &str) -> Result<Vec<CellKind>, String> {
    text.split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| {
            let (a, w) = t.split_once('-').ok_or_else(|| format!("bad cell {t:?}"))?;
            let arm = match a {
                "plain" => Arm::Plain,
                "clone" => Arm::Clone,
                _ => return Err(format!("bad arm in {t:?}")),
            };
            let temp = match w {
                "warm" => Temp::Warm,
                "cold" => Temp::Cold,
                _ => return Err(format!("bad temperature in {t:?}")),
            };
            Ok((arm, temp))
        })
        .collect()
}

const STATUS_TRIES: u32 = 40;
const STATUS_WAIT: Duration = Duration::from_millis(5);

fn first_clean_status(git: &GitEnv, worktree: &Path) -> (bool, u32) {
    for run in 1..=STATUS_TRIES {
        if let Ok(out) = git.run(worktree, 0, &["status", "--porcelain"]) {
            if out.code == Some(0) && out.stdout.is_empty() {
                return (true, run);
            }
        }
        std::thread::sleep(STATUS_WAIT);
    }
    (false, STATUS_TRIES)
}

#[derive(Debug, Clone)]
struct Sample {
    ready_ms: f64,
    call_ms: f64,
    clean: bool,
    status_runs: u32,
    error: String,
}

fn timed_create(
    arm: Arm,
    rig: &Rig,
    backend: Option<&CloneBackend>,
    branch: &str,
    path: &Path,
) -> Sample {
    let git = rig.git();
    let started = Instant::now();
    let req = CreateRequest {
        repo: rig.repo_id(),
        worktree_path: path.to_path_buf(),
        target: Target::NewBranch {
            name: branch.to_string(),
            at: CommitId::new(rig.head.clone()),
        },
    };
    let result: Result<(), String> = match arm {
        Arm::Plain => PlainGit
            .create_view(&req)
            .map(|_| ())
            .map_err(|e| e.to_string()),
        Arm::Clone => backend
            .expect("clone arm needs a backend")
            .create_view(&req)
            .map(|_| ())
            .map_err(|e| e.to_string()),
    };
    let call = started.elapsed();
    match result {
        Ok(()) => {
            let (clean, runs) = first_clean_status(&git, path);
            Sample {
                ready_ms: ms(started.elapsed()),
                call_ms: ms(call),
                clean,
                status_runs: runs,
                error: String::new(),
            }
        }
        Err(e) => Sample {
            ready_ms: ms(started.elapsed()),
            call_ms: ms(call),
            clean: false,
            status_runs: 0,
            error: e,
        },
    }
}

fn run_sequential(arm: Arm, rig: &Rig, n: usize) -> Vec<Sample> {
    let backend = (arm == Arm::Clone).then(|| rig.clone_backend());
    (0..n)
        .map(|i| {
            timed_create(
                arm,
                rig,
                backend.as_ref(),
                &format!("seq/{i}"),
                &rig.wts.join(format!("w{i:02}")),
            )
        })
        .collect()
}

fn run_burst(arm: Arm, rig: &Rig, width: usize) -> (Vec<Sample>, f64) {
    let backend = (arm == Arm::Clone).then(|| rig.clone_backend());
    let barrier = Barrier::new(width + 1);
    let t0 = Instant::now();
    let samples: Vec<Sample> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..width)
            .map(|i| {
                let (barrier, backend) = (&barrier, backend.as_ref());
                s.spawn(move || {
                    barrier.wait();
                    timed_create(
                        arm,
                        rig,
                        backend,
                        &format!("burst/{i}"),
                        &rig.wts.join(format!("w{i:02}")),
                    )
                })
            })
            .collect();
        barrier.wait();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    (samples, ms(t0.elapsed()))
}

// ---------------------------------------------------------------------------
// Recording
// ---------------------------------------------------------------------------

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn env_list(name: &str, default: &[usize]) -> Vec<usize> {
    std::env::var(name)
        .ok()
        .map(|v| v.split(',').filter_map(|n| n.trim().parse().ok()).collect())
        .unwrap_or_else(|| default.to_vec())
}

/// `files x bytes` shapes: E1's small shape and its large shape.
fn shapes() -> Vec<(usize, usize)> {
    std::env::var("TREEPOOL_E17_SHAPES")
        .ok()
        .map(|v| {
            v.split(',')
                .filter_map(|s| {
                    let (f, b) = s.trim().split_once('x')?;
                    Some((f.parse().ok()?, b.parse().ok()?))
                })
                .collect()
        })
        .unwrap_or_else(|| vec![(2000, 2048), (20, 8 * 1024 * 1024)])
}

fn out_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("TREEPOOL_E17_OUT")?);
    fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn append_jsonl(dir: &Path, name: &str, value: &Value) {
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(name))
        .expect("open raw data file");
    writeln!(f, "{value}").expect("write raw data");
}

fn host_json() -> Value {
    let sh = |program: &str, args: &[&str]| -> String {
        Command::new(program)
            .args(args)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    };
    json!({
        "cpu": sh("sysctl", &["-n", "machdep.cpu.brand_string"]),
        "cores": sh("sysctl", &["-n", "hw.ncpu"]),
        "mem_bytes": sh("sysctl", &["-n", "hw.memsize"]),
        "os": sh("sw_vers", &["-productVersion"]),
        "os_build": sh("sw_vers", &["-buildVersion"]),
        "git": sh("git", &["--version"]),
        "rustc": sh("rustc", &["--version"]),
    })
}

fn samples_json(samples: &[Sample]) -> Value {
    json!({
        "latency_ms": samples.iter().map(|s| round1(s.ready_ms)).collect::<Vec<_>>(),
        "call_ms": samples.iter().map(|s| round1(s.call_ms)).collect::<Vec<_>>(),
        "clean": samples.iter().map(|s| s.clean).collect::<Vec<_>>(),
        "status_runs": samples.iter().map(|s| s.status_runs).collect::<Vec<_>>(),
        "errors": samples.iter().filter(|s| !s.error.is_empty()).map(|s| s.error.clone()).collect::<Vec<_>>(),
    })
}

/// One cell: a fresh image, the fixture built on it and synced; for a cold cell
/// the image is then remounted. The load gate runs immediately before timing.
#[allow(clippy::too_many_arguments)]
fn run_cell(
    out: Option<&Path>,
    set: &str,
    (files, bytes): (usize, usize),
    width: usize,
    pair: usize,
    order: &[CellKind],
    cell: CellKind,
    lock_wait_s: f64,
) -> Result<Vec<Sample>, String> {
    let (arm, temp) = cell;
    let load_start = load1();
    let mut vol = ColdVolume::create(volume_mib(files, bytes, width))?;
    let rig = Rig::build(vol.mount_path(), arm.label(), files, bytes)?;
    // SAFETY: sync takes no arguments.
    unsafe { libc::sync() };
    let remount_ms = if temp == Temp::Cold {
        Some(vol.remount()?)
    } else {
        None
    };
    let settle = settle_machine();
    let (samples, wall) = if width == 1 {
        let t = Instant::now();
        let s = run_sequential(arm, &rig, env_usize("TREEPOOL_E17_SEQ", 5));
        (s, ms(t.elapsed()))
    } else {
        run_burst(arm, &rig, width)
    };
    let load_after = load1();
    if let Some(dir) = out {
        let mut rec = json!({
            "set": set,
            "files": files,
            "file_bytes": bytes,
            "width": width,
            "arm": arm.label(),
            "temperature": temp.label(),
            "pair": pair,
            "position_in_pair": order.iter().position(|c| *c == cell),
            "order": order.iter().map(|(a, t)| format!("{}-{}", a.label(), t.label())).collect::<Vec<_>>(),
            "resumed": std::env::var("TREEPOOL_E17_RESUMED").is_ok(),
            "lock_wait_s": round1(lock_wait_s),
            "load1_cell_start": load_start,
            "load1_before_timing": settle.load,
            "load1_after": load_after,
            "settled": settle.settled,
            "waited_s": settle.waited_s,
            "noisy": !settle.settled,
            "wall_ms": round1(wall),
            "remount_ms": remount_ms.map(round1),
            "fixture_build_ms": round1(rig.build_ms),
            "head": rig.head,
        });
        for (k, v) in samples_json(&samples).as_object().unwrap() {
            rec[k] = v.clone();
        }
        append_jsonl(dir, "latency_cold.jsonl", &rec);
    }
    drop(rig);
    Ok(samples)
}

#[test]
#[ignore = "measurement: writes raw values; see the module comment"]
fn record_e17_latency() {
    let out = out_dir();
    if let Some(dir) = &out {
        fs::write(dir.join("host.json"), host_json().to_string()).unwrap();
    }
    let pairs = env_usize("TREEPOOL_E17_PAIRS", 5);
    // Resume support after an interrupted run: start at a pair index, and
    // optionally run only some cells of it; records carry `"resumed": true`.
    let pair_from = env_usize("TREEPOOL_E17_PAIR_FROM", 0);
    let only = parse_cell_filter(&std::env::var("TREEPOOL_E17_CELLS").unwrap_or_default())
        .expect("TREEPOOL_E17_CELLS");
    let widths = env_list("TREEPOOL_E17_WIDTHS", &[1, 10]);
    let set = std::env::var("TREEPOOL_E17_SET").unwrap_or_else(|_| "main".into());
    for shape in shapes() {
        for &width in &widths {
            for pair in pair_from..pairs {
                let order = cell_order(pair);
                // One pair at a time on the machine: the lock covers all four
                // cells (fixture builds included) and is released before the
                // next pair.
                let lock = TimingLock::shared().expect("timing lock");
                for &cell in &order {
                    if !only.is_empty() && !only.contains(&cell) {
                        continue;
                    }
                    let samples = run_cell(
                        out.as_deref(),
                        &set,
                        shape,
                        width,
                        pair,
                        &order,
                        cell,
                        lock.waited_s(),
                    )
                    .expect("cell");
                    let ready: Vec<f64> = samples.iter().map(|s| s.ready_ms).collect();
                    eprintln!(
                        "files={} bytes={} width={width} pair={pair} cell={}-{} median_ready_ms={:>9.1} first_ms={:>9.1} clean={}/{} load1={:?}",
                        shape.0,
                        shape.1,
                        cell.0.label(),
                        cell.1.label(),
                        median(&ready).unwrap_or(f64::NAN),
                        ready.first().copied().unwrap_or(f64::NAN),
                        samples.iter().filter(|s| s.clean).count(),
                        samples.len(),
                        load1(),
                    );
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Calibration: how cold is a remounted volume?
// ---------------------------------------------------------------------------

/// Reads every regular file under `dir` (skipping `skip` as a first path
/// component of `dir` when given). Returns (files, bytes, milliseconds).
fn read_all(dir: &Path, skip: Option<&str>) -> (u64, u64, f64) {
    fn walk(dir: &Path, skip: Option<&str>, files: &mut u64, bytes: &mut u64) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if skip.is_some_and(|s| e.file_name() == s) {
                    continue;
                }
                walk(&e.path(), None, files, bytes);
            } else if ft.is_file() {
                if let Ok(b) = fs::read(e.path()) {
                    *files += 1;
                    *bytes += b.len() as u64;
                }
            }
        }
    }
    let (mut files, mut bytes) = (0, 0);
    let t = Instant::now();
    walk(dir, skip, &mut files, &mut bytes);
    (files, bytes, ms(t.elapsed()))
}

#[test]
#[ignore = "measurement: writes raw values; see the module comment"]
fn record_e17_calibration() {
    let out = out_dir();
    let reps = env_usize("TREEPOOL_E17_CAL_REPS", 5);
    for (files, bytes) in shapes() {
        for rep in 0..reps {
            let lock = TimingLock::shared().expect("timing lock");
            let mut vol = ColdVolume::create(volume_mib(files, bytes, 1)).expect("volume");
            let rig = Rig::build(vol.mount_path(), "cal", files, bytes).expect("rig");
            // SAFETY: sync takes no arguments.
            unsafe { libc::sync() };
            let load_start = load1();
            let settle = settle_machine();
            let objects = rig.root.join(".git/objects");
            let measure = || {
                let tree = read_all(&rig.root, Some(".git"));
                let objs = read_all(&objects, None);
                (tree, objs)
            };
            let warm = measure();
            let remount_ms = vol.remount().expect("remount");
            let cold = measure();
            let rewarm = measure();
            let load_after = load1();
            let row = |(t, o): &((u64, u64, f64), (u64, u64, f64))| {
                json!({"tree_files": t.0, "tree_bytes": t.1, "tree_ms": round1(t.2),
                       "objects_files": o.0, "objects_bytes": o.1, "objects_ms": round1(o.2)})
            };
            let rec = json!({
                "files": files, "file_bytes": bytes, "rep": rep, "lock_wait_s": round1(lock.waited_s()),
                "load1_cell_start": load_start, "load1_before_timing": settle.load,
                "load1_after": load_after, "settled": settle.settled, "noisy": !settle.settled,
                "remount_ms": round1(remount_ms),
                "warm": row(&warm), "cold": row(&cold), "rewarm": row(&rewarm),
            });
            eprintln!("calibration {rec}");
            if let Some(dir) = &out {
                append_jsonl(dir, "calibration.jsonl", &rec);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Summary
// ---------------------------------------------------------------------------

fn read_jsonl(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn floats(v: &Value) -> Vec<f64> {
    v.as_array()
        .map(|a| a.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default()
}

/// Gate 1 line 2: at most max(1.5 x plain, plain + 250 ms).
fn line2_limit(plain_ms: f64) -> f64 {
    (plain_ms * 1.5).max(plain_ms + 250.0)
}

fn shape_label(files: u64, bytes: u64) -> String {
    let size = if bytes >= 1 << 20 {
        format!("{} MiB", bytes >> 20)
    } else {
        format!("{} KiB", bytes >> 10)
    };
    let n = if files >= 1000 {
        format!("{},{:03}", files / 1000, files % 1000)
    } else {
        files.to_string()
    };
    format!("{n} × {size}")
}

fn cell_str(values: &[f64], decimals: usize) -> String {
    match (median(values), range(values)) {
        (Some(m), Some((lo, hi))) => {
            format!("{m:.decimals$} [{lo:.decimals$} to {hi:.decimals$}]")
        }
        _ => "n/a".into(),
    }
}

/// One pair's figures for the four cells: the median of the pair's creations
/// (width 1: of the sequential adds; width 10: over the ten agents), and the
/// first creation alone.
#[derive(Default, Clone, Copy)]
struct PairCells {
    median: [[Option<f64>; 2]; 2],
    first: [[Option<f64>; 2]; 2],
}

fn idx(arm: &str, temp: &str) -> Option<(usize, usize)> {
    let a = match arm {
        "plain" => 0,
        "clone" => 1,
        _ => return None,
    };
    let t = match temp {
        "warm" => 0,
        "cold" => 1,
        _ => return None,
    };
    Some((a, t))
}

fn ratios(pairs: &[PairCells], f: impl Fn(&PairCells) -> Option<f64>) -> Vec<f64> {
    pairs.iter().filter_map(f).collect()
}

fn summarize_latency(records: &[Value], out: &mut String) {
    let mut groups: BTreeMap<(String, u64, u64, u64), BTreeMap<u64, PairCells>> = BTreeMap::new();
    let mut noisy = 0;
    for r in records {
        if r["noisy"].as_bool().unwrap_or(false) {
            noisy += 1;
        }
        let Some((a, t)) = idx(
            r["arm"].as_str().unwrap_or(""),
            r["temperature"].as_str().unwrap_or(""),
        ) else {
            continue;
        };
        let lat = floats(&r["latency_ms"]);
        let key = (
            r["set"].as_str().unwrap_or("").to_string(),
            r["file_bytes"].as_u64().unwrap_or(0),
            r["files"].as_u64().unwrap_or(0),
            r["width"].as_u64().unwrap_or(0),
        );
        let cells = groups
            .entry(key)
            .or_default()
            .entry(r["pair"].as_u64().unwrap_or(0))
            .or_default();
        cells.median[a][t] = median(&lat);
        cells.first[a][t] = lat.first().copied();
    }
    let sets: Vec<String> = {
        let mut v: Vec<String> = groups.keys().map(|k| k.0.clone()).collect();
        v.dedup();
        v
    };
    out.push_str("\n## Latency: request to first clean `git status`, warm and cold\n");
    for set in &sets {
        out.push_str(&format!(
            "\n### Set `{set}`: median of each pair's creations, ms\n\nMedian over pairs, range in brackets. Ratios are within one pair [modeled]; \"line 2\" is Gate 1's rule evaluated per pair and temperature on that pair's own plain figure.\n\n| Shape | Width | Plain warm | Plain cold | Clone warm | Clone cold | Cold ÷ warm, plain | Cold ÷ warm, clone | Clone ÷ plain, warm | Clone ÷ plain, cold | Line 2, warm | Line 2, cold | Pairs |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|\n"
        ));
        for (key, pairs) in groups.iter().filter(|(k, _)| &k.0 == set) {
            let pairs: Vec<PairCells> = pairs.values().copied().collect();
            let col = |a: usize, t: usize| ratios(&pairs, |p| p.median[a][t]);
            let ratio = |num: (usize, usize), den: (usize, usize)| {
                ratios(&pairs, |p| {
                    Some(p.median[num.0][num.1]? / p.median[den.0][den.1]?)
                })
            };
            let line2 = |t: usize| {
                let judged: Vec<bool> = pairs
                    .iter()
                    .filter_map(|p| Some(p.median[1][t]? <= line2_limit(p.median[0][t]?)))
                    .collect();
                format!(
                    "{} of {}",
                    judged.iter().filter(|&&b| b).count(),
                    judged.len()
                )
            };
            out.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
                shape_label(key.2, key.1),
                key.3,
                cell_str(&col(0, 0), 0),
                cell_str(&col(0, 1), 0),
                cell_str(&col(1, 0), 0),
                cell_str(&col(1, 1), 0),
                cell_str(&ratio((0, 1), (0, 0)), 2),
                cell_str(&ratio((1, 1), (1, 0)), 2),
                cell_str(&ratio((1, 0), (0, 0)), 2),
                cell_str(&ratio((1, 1), (0, 1)), 2),
                line2(0),
                line2(1),
                pairs.len(),
            ));
        }
        out.push_str(&format!(
            "\n### Set `{set}`: the first creation alone, ms (width 1: the first of the sequential adds; width 10: the first thread's)\n\n| Shape | Width | Plain warm | Plain cold | Clone warm | Clone cold | Cold ÷ warm, plain | Cold ÷ warm, clone |\n|---|---|---|---|---|---|---|---|\n"
        ));
        for (key, pairs) in groups.iter().filter(|(k, _)| &k.0 == set) {
            let pairs: Vec<PairCells> = pairs.values().copied().collect();
            let col = |a: usize, t: usize| ratios(&pairs, |p| p.first[a][t]);
            let ratio = |a: usize| ratios(&pairs, |p| Some(p.first[a][1]? / p.first[a][0]?));
            out.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} | {} | {} |\n",
                shape_label(key.2, key.1),
                key.3,
                cell_str(&col(0, 0), 0),
                cell_str(&col(0, 1), 0),
                cell_str(&col(1, 0), 0),
                cell_str(&col(1, 1), 0),
                cell_str(&ratio(0), 2),
                cell_str(&ratio(1), 2),
            ));
        }
    }
    let unclean = records
        .iter()
        .flat_map(|r| {
            r["clean"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|c| c.as_bool() == Some(false))
        })
        .count();
    out.push_str(&format!(
        "\nTotal cells: {}; noisy cells: {noisy} (load did not settle below {LOAD_LIMIT} within the wait; kept, flagged in the raw data); creations not clean or failed: {unclean}.\n",
        records.len()
    ));
}

fn summarize_calibration(records: &[Value], out: &mut String) {
    out.push_str("\n## Calibration: how cold is a remounted volume?\n\nMilliseconds to read every file of the working tree, and every loose object, of a fresh fixture: right after the build (warm), right after detach and attach (cold), and once more (re-warm). Median over repetitions, range in brackets; the last column is the median of the per-repetition cold ÷ warm ratios [modeled].\n\n| Shape | Data | Warm | Cold | Re-warm | Cold ÷ warm |\n|---|---|---|---|---|---|\n");
    let mut shapes: BTreeMap<(u64, u64), Vec<&Value>> = BTreeMap::new();
    for r in records {
        shapes
            .entry((
                r["file_bytes"].as_u64().unwrap_or(0),
                r["files"].as_u64().unwrap_or(0),
            ))
            .or_default()
            .push(r);
    }
    for ((bytes, files), recs) in &shapes {
        for (label, field) in [("working tree", "tree_ms"), ("loose objects", "objects_ms")] {
            let get = |phase: &str| -> Vec<f64> {
                recs.iter()
                    .filter_map(|r| r[phase][field].as_f64())
                    .collect()
            };
            let ratio: Vec<f64> = recs
                .iter()
                .filter_map(|r| Some(r["cold"][field].as_f64()? / r["warm"][field].as_f64()?))
                .collect();
            out.push_str(&format!(
                "| {} | {label} | {} | {} | {} | {} |\n",
                shape_label(*files, *bytes),
                cell_str(&get("warm"), 0),
                cell_str(&get("cold"), 0),
                cell_str(&get("rewarm"), 0),
                median(&ratio).map_or("n/a".into(), |m| format!("{m:.2}")),
            ));
        }
    }
    let remounts: Vec<f64> = records
        .iter()
        .filter_map(|r| r["remount_ms"].as_f64())
        .collect();
    let noisy = records
        .iter()
        .filter(|r| r["noisy"].as_bool().unwrap_or(false))
        .count();
    out.push_str(&format!(
        "\nRemount (sync, detach, attach): {} ms. Repetitions: {}; noisy: {noisy}.\n",
        cell_str(&remounts, 0),
        records.len()
    ));
}

#[test]
#[ignore = "reads raw data and writes summary.md; set TREEPOOL_E17_OUT"]
fn summarize_e17() {
    let Some(dir) = out_dir() else {
        eprintln!("TREEPOOL_E17_OUT is not set: nothing to summarize");
        return;
    };
    let mut out = String::from("# E17 raw-data summary\n\nGenerated by `summarize_e17` in `crates/conformance/tests/latency_cold.rs` from the JSONL files in this directory. Arithmetic only: medians and ranges over the recorded runs.\n");
    summarize_calibration(&read_jsonl(&dir.join("calibration.jsonl")), &mut out);
    summarize_latency(&read_jsonl(&dir.join("latency_cold.jsonl")), &mut out);
    fs::write(dir.join("summary.md"), out).expect("write summary");
}

// ---------------------------------------------------------------------------
// Harness tests (fast)
// ---------------------------------------------------------------------------

#[test]
fn load_gate_waits_then_gives_up_and_marks_not_settled() {
    let mut loads = vec![Some(9.0), Some(8.0), Some(3.0)].into_iter();
    let mut slept = 0;
    let s = wait_for_load(
        || loads.next().unwrap(),
        |_| slept += 1,
        4.0,
        Duration::from_secs(300),
        Duration::from_secs(5),
    );
    assert!(s.settled);
    assert_eq!(slept, 2);
    let s = wait_for_load(
        || Some(30.0),
        |_| {},
        4.0,
        Duration::from_secs(10),
        Duration::from_secs(5),
    );
    assert!(!s.settled);
    assert_eq!(s.waited_s, 10.0);
    let s = wait_for_load(|| None, |_| {}, 4.0, Duration::ZERO, Duration::from_secs(5));
    assert!(!s.settled);
}

#[test]
fn line2_limit_is_the_larger_of_the_two_allowances() {
    assert_eq!(line2_limit(100.0), 350.0);
    assert_eq!(line2_limit(1000.0), 1500.0);
}

#[test]
fn cell_order_has_all_four_cells_and_rotates_through_every_position() {
    let all = |o: &[CellKind]| {
        let mut v = o.to_vec();
        v.sort();
        v
    };
    let base = all(&cell_order(0));
    assert_eq!(base.len(), 4);
    for pair in 0..8 {
        assert_eq!(all(&cell_order(pair)), base, "pair {pair}");
    }
    for cell in &base {
        let positions: Vec<usize> = (0..4)
            .map(|p| cell_order(p).iter().position(|c| c == cell).unwrap())
            .collect();
        let mut sorted = positions.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, vec![0, 1, 2, 3], "{cell:?} {positions:?}");
    }
    assert_eq!(cell_order(4), cell_order(0));
    // Both temperatures lead in some pair, and both arms lead in some pair.
    let leads: Vec<CellKind> = (0..4).map(|p| cell_order(p)[0]).collect();
    assert!(leads.iter().any(|c| c.1 == Temp::Cold));
    assert!(leads.iter().any(|c| c.1 == Temp::Warm));
    assert!(leads.iter().any(|c| c.0 == Arm::Clone));
    assert!(leads.iter().any(|c| c.0 == Arm::Plain));
}

#[test]
fn timing_lock_excludes_a_second_holder_and_releases_on_drop() {
    let path = std::env::temp_dir().join(format!("tp-e17-lock-test-{}", std::process::id()));
    let _ = fs::remove_dir(&path);
    let first = TimingLock::acquire(&path, Duration::ZERO, Duration::from_millis(1)).expect("free");
    assert!(path.is_dir());
    let second = TimingLock::acquire(&path, Duration::from_millis(30), Duration::from_millis(10));
    assert!(second.is_err(), "held lock must not be taken");
    assert!(
        path.is_dir(),
        "a failed acquire must not release the holder's lock"
    );
    drop(first);
    assert!(!path.exists());
    let again =
        TimingLock::acquire(&path, Duration::ZERO, Duration::from_millis(1)).expect("free again");
    assert!(again.waited_s() < 1.0);
    drop(again);
    assert!(!path.exists());
}

#[test]
fn timing_lock_is_released_when_the_holder_panics() {
    let path = std::env::temp_dir().join(format!("tp-e17-lock-panic-{}", std::process::id()));
    let _ = fs::remove_dir(&path);
    let p2 = path.clone();
    let r = std::panic::catch_unwind(move || {
        let _lock = TimingLock::acquire(&p2, Duration::ZERO, Duration::from_millis(1)).unwrap();
        panic!("boom");
    });
    assert!(r.is_err());
    assert!(!path.exists());
}

#[test]
fn cell_filter_parses_arm_and_temperature_pairs() {
    assert_eq!(
        parse_cell_filter("plain-cold, clone-warm").unwrap(),
        vec![(Arm::Plain, Temp::Cold), (Arm::Clone, Temp::Warm)]
    );
    assert!(parse_cell_filter("plain-tepid").is_err());
    assert!(parse_cell_filter("nonsense").is_err());
    assert_eq!(parse_cell_filter("").unwrap(), vec![]);
}

#[test]
fn shape_labels() {
    assert_eq!(shape_label(2000, 2048), "2,000 × 2 KiB");
    assert_eq!(shape_label(20, 8 << 20), "20 × 8 MiB");
}

fn rec(arm: &str, temp: &str, pair: u64, latency: &[f64]) -> Value {
    json!({"set": "main", "files": 2000, "file_bytes": 2048, "width": 1, "arm": arm,
           "temperature": temp, "pair": pair, "latency_ms": latency, "noisy": false,
           "settled": true, "clean": latency.iter().map(|_| true).collect::<Vec<_>>()})
}

#[test]
fn summary_has_warm_and_cold_columns_for_both_arms_and_the_ratios() {
    let mut recs = Vec::new();
    for pair in 0..2u64 {
        recs.push(rec("plain", "warm", pair, &[100.0, 100.0, 100.0]));
        recs.push(rec("plain", "cold", pair, &[300.0, 120.0, 110.0]));
        recs.push(rec("clone", "warm", pair, &[500.0, 500.0, 500.0]));
        recs.push(rec("clone", "cold", pair, &[1500.0, 600.0, 500.0]));
    }
    let mut out = String::new();
    summarize_latency(&recs, &mut out);
    // Median over each pair's adds, then over pairs.
    assert!(out.contains("| 2,000 × 2 KiB | 1 | 100 [100 to 100] | 120 [120 to 120] | 500 [500 to 500] | 600 [600 to 600] |"), "{out}");
    // First add: cold is the first add alone.
    assert!(out.contains("300 [300 to 300]"), "{out}");
    assert!(out.contains("1500 [1500 to 1500]"), "{out}");
    // Cold over warm per pair: plain 1.20, clone 1.20; clone over plain: 5.00 warm, 5.00 cold.
    assert!(out.contains("1.20 [1.20 to 1.20]"), "{out}");
    assert!(out.contains("5.00 [5.00 to 5.00]"), "{out}");
    // Line 2: plain 100 -> limit 350; clone 500 misses in both temperatures.
    assert!(out.contains("0 of 2"), "{out}");
}

#[test]
fn summary_keeps_noisy_cells_and_counts_them() {
    let mut a = rec("plain", "warm", 0, &[100.0]);
    a["noisy"] = json!(true);
    let mut out = String::new();
    summarize_latency(&[a, rec("plain", "cold", 0, &[200.0])], &mut out);
    assert!(out.contains("noisy cells: 1"), "{out}");
    assert!(out.contains("100 [100 to 100]"), "{out}");
}

#[test]
fn calibration_summary_reports_cold_over_warm() {
    let row = |tree: f64, objs: f64| json!({"tree_files": 2000, "tree_bytes": 4096000, "tree_ms": tree, "objects_files": 2000, "objects_bytes": 4096000, "objects_ms": objs});
    let r = json!({"files": 2000, "file_bytes": 2048, "rep": 0, "noisy": false, "remount_ms": 900.0,
        "warm": row(50.0, 40.0), "cold": row(300.0, 200.0), "rewarm": row(40.0, 30.0)});
    let mut out = String::new();
    summarize_calibration(&[r], &mut out);
    assert!(out.contains("| 2,000 × 2 KiB | working tree | 50 [50 to 50] | 300 [300 to 300] | 40 [40 to 40] | 6.00 |"), "{out}");
    assert!(out.contains("| 2,000 × 2 KiB | loose objects | 40 [40 to 40] | 200 [200 to 200] | 30 [30 to 30] | 5.00 |"), "{out}");
}

#[test]
fn remount_keeps_the_data_and_the_mount_point_and_drop_detaches() {
    let (dir, mount);
    {
        let mut vol = ColdVolume::create(64).expect("volume");
        mount = vol.mount_path().to_path_buf();
        dir = vol.dir.clone();
        fs::write(mount.join("probe.txt"), b"before").unwrap();
        let took = vol.remount().expect("remount");
        assert!(took > 0.0);
        assert_eq!(vol.mount_path(), mount);
        assert_eq!(fs::read(mount.join("probe.txt")).unwrap(), b"before");
        assert!(mount.join(".metadata_never_index").exists());
    }
    assert!(!dir.exists(), "image directory removed on drop");
}

#[test]
fn read_all_counts_files_and_skips_the_named_directory() {
    let tmp = std::env::temp_dir().join(format!("e17-readall-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(tmp.join(".git")).unwrap();
    fs::create_dir_all(tmp.join("d")).unwrap();
    fs::write(tmp.join("a"), [0u8; 10]).unwrap();
    fs::write(tmp.join("d/b"), [0u8; 5]).unwrap();
    fs::write(tmp.join(".git/c"), [0u8; 99]).unwrap();
    let (f, b, _) = read_all(&tmp, Some(".git"));
    assert_eq!((f, b), (2, 15));
    let (f, b, _) = read_all(&tmp, None);
    assert_eq!((f, b), (3, 114));
    fs::remove_dir_all(&tmp).unwrap();
}

#[test]
fn volume_sizes_cover_the_large_shape_in_every_worktree() {
    assert!(volume_mib(20, 8 << 20, 10) >= 160 * 13);
    assert_eq!(volume_mib(100, 2048, 1), 256);
}
