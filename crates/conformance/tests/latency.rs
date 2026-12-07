//! E1: creation-speed reconciliation (backlog v2 item E1).
//!
//! The question: the committed spike data says a direct clone creates a
//! worktree in 0.43 to 0.86 times plain Git's time; one 1.8r run says the real
//! backend takes about 6 times longer. This file measures both arms, and the
//! spike's own method, on one harness, one width at a time, then profiles the
//! phases of the real backend.
//!
//! Everything runs on isolated `hdiutil` images (a fresh image per arm per
//! pair) or in disposable directories. The default tests are fast
//! correctness tests of the harness and of the "trust a matching source stat"
//! prototype. The measurements are ignored tests that write raw values:
//!
//! ```text
//! TREEPOOL_E1_OUT=docs/gates/data/e1 \
//!   cargo test --release -p treepool-conformance --test latency record_e1 -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Timing rule: this machine is shared. Before every timed pair the 1-minute
//! load average is read and the run waits up to five minutes for it to fall
//! below [`LOAD_LIMIT`]. The load is recorded with every measurement and a pair
//! that did not settle is marked `noisy`, never dropped.

use std::ffi::{CString, OsStr};
use std::fs;
use std::io::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use treepool_conformance::fixtures::ScratchDir;
use treepool_conformance::physical::IsolatedVolume;
use treepool_conformance::runner::PlainGit;
use treepool_conformance::swarm::GitEnv;
use treepool_core::backend::StorageBackend;
use treepool_core::clone::backend::{CloneBackend, PathRepoResolver};
use treepool_core::git::Git;
use treepool_core::types::{CommitId, CreateOutcome, CreateRequest, RepoId, Target};

// ---------------------------------------------------------------------------
// Load gate (timing rule)
// ---------------------------------------------------------------------------

/// A pair starts only when the 1-minute load average is below this.
const LOAD_LIMIT: f64 = 4.0;
/// How long to wait for the load to fall below [`LOAD_LIMIT`].
const LOAD_WAIT: Duration = Duration::from_secs(300);

/// The 1-minute load average, `None` if the system will not say.
fn load1() -> Option<f64> {
    let mut a = [0f64; 3];
    // SAFETY: `a` has room for the three samples asked for.
    let n = unsafe { libc::getloadavg(a.as_mut_ptr(), 3) };
    (n >= 1).then_some(a[0])
}

/// Result of waiting for a quiet machine.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Settled {
    load: Option<f64>,
    settled: bool,
    waited_s: f64,
}

/// Waits until `read` reports a load below `limit`, for at most `wait`,
/// sleeping `step` between reads. A load that cannot be read counts as not
/// settled. `sleep` is injected so the loop is testable without waiting.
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

/// The shared timing lock (orchestrator rule, 2026-12-06): one timed pair at a
/// time across every worker, taken with `mkdir` and released with `rmdir`.
const TIMING_LOCK: &str = "/tmp/tp-timing.lock";
/// How long to wait for the lock before skipping the pair.
const TIMING_LOCK_WAIT: Duration = Duration::from_secs(30 * 60);

/// Holds [`TIMING_LOCK`]; released on drop, including on a panic. While held a
/// marker file (`TREEPOOL_E1_LOCK_MARK`, if set) lets the driver script release
/// the lock if this process is killed.
struct TimingLock {
    waited_s: f64,
}

impl TimingLock {
    fn acquire() -> Option<TimingLock> {
        let t = Instant::now();
        loop {
            match fs::create_dir(TIMING_LOCK) {
                Ok(()) => {
                    if let Some(m) = std::env::var_os("TREEPOOL_E1_LOCK_MARK") {
                        let _ = fs::write(m, b"held");
                    }
                    return Some(TimingLock {
                        waited_s: t.elapsed().as_secs_f64(),
                    });
                }
                Err(_) if t.elapsed() < TIMING_LOCK_WAIT => {
                    std::thread::sleep(Duration::from_secs(15));
                }
                Err(_) => return None,
            }
        }
    }
}

impl Drop for TimingLock {
    fn drop(&mut self) {
        let _ = fs::remove_dir(TIMING_LOCK);
        if let Some(m) = std::env::var_os("TREEPOOL_E1_LOCK_MARK") {
            let _ = fs::remove_file(m);
        }
    }
}

fn settle_machine() -> Settled {
    // Exploration only: the recorded runs use the full wait.
    let wait = std::env::var("TREEPOOL_E1_LOAD_WAIT_S")
        .ok()
        .and_then(|v| v.parse().ok())
        .map_or(LOAD_WAIT, Duration::from_secs);
    wait_for_load(
        load1,
        std::thread::sleep,
        LOAD_LIMIT,
        wait,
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

/// (min, max) of the values.
fn range(values: &[f64]) -> Option<(f64, f64)> {
    let v = sorted(values);
    Some((*v.first()?, *v.last()?))
}

/// The harness reproduces itself when the medians of two independent repeats
/// differ by no more than `tolerance` of the larger one.
fn reproduces(a: f64, b: f64, tolerance: f64) -> bool {
    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
    hi <= 0.0 || (hi - lo) / hi <= tolerance
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

// ---------------------------------------------------------------------------
// The repository under test
// ---------------------------------------------------------------------------

/// A tiny deterministic text generator, so two builds of the same size hold
/// the same bytes (and so the same Git blobs).
struct Xor(u64);

impl Xor {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// `len` bytes of printable text.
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

/// The 1.8r "small files" shape at any size: `files` files of `size` bytes in
/// 20 directories, one script, one symlink, `.gitignore`. Returns the commit.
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

/// One arm's repository on its own image (or directory).
struct Rig {
    root: PathBuf,
    wts: PathBuf,
    home: PathBuf,
    head: String,
    build_ms: f64,
}

impl Rig {
    fn build(parent: &Path, label: &str, files: usize) -> Result<Rig, String> {
        Self::build_sized(parent, label, files, file_bytes())
    }

    fn build_sized(parent: &Path, label: &str, files: usize, bytes: usize) -> Result<Rig, String> {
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

/// Bytes per file of the generated fixture: 2 KiB (the 1.8r small-files shape)
/// unless `TREEPOOL_E1_FILE_BYTES` says otherwise (the spike's large shape was
/// 20 files of 8 MiB).
fn file_bytes() -> usize {
    std::env::var("TREEPOOL_E1_FILE_BYTES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2048)
}

/// How many sequential adds a width-1 run makes (the spike made 5).
fn seq_len() -> usize {
    std::env::var("TREEPOOL_E1_SEQ")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5)
}

fn volume_mib(files: usize, width: usize) -> u64 {
    // Plain Git writes every file in a 4 KiB block: about 8 MiB per 1,000 files
    // per worktree, plus the repository and headroom.
    if let Some(mib) = std::env::var("TREEPOOL_E1_VOLUME_MIB")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return mib;
    }
    let per_wt = (files as u64 * 4096) >> 20;
    (256 + per_wt * (width as u64 + 3)).max(256)
}

// ---------------------------------------------------------------------------
// Arms
// ---------------------------------------------------------------------------

/// A sample counts as created only when the backend created a worktree. A
/// delegation made nothing, so it is an error here, never a silent success.
fn created_only(outcome: CreateOutcome) -> Result<(), String> {
    match outcome {
        CreateOutcome::Created(_) => Ok(()),
        CreateOutcome::Delegate(reason) => Err(format!("delegated: {reason}")),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArmKind {
    /// `git worktree add -b` through the conformance adapter.
    Plain,
    /// `CloneBackend::create_view`.
    Clone,
    /// The same, with every `F_FULLFSYNC` the process issues turned into a
    /// no-op by the test-only interposer ([`INTERPOSER_C`]). An ablation that
    /// attributes time to the journal's syncs. Not a candidate.
    CloneNoSync,
    /// The spike's "native" method: register without checkout, `clonefile`
    /// each top-level entry, `read-tree`, `update-index --refresh`. It does not
    /// verify the cloned bytes. A reference for the comparison, not a candidate.
    SpikeNative,
}

impl ArmKind {
    fn label(self) -> &'static str {
        match self {
            ArmKind::Plain => "plain",
            ArmKind::Clone => "clone",
            ArmKind::CloneNoSync => "clone_nosync",
            ArmKind::SpikeNative => "spike_native",
        }
    }
}

/// `CLONE_NOFOLLOW` from `<sys/clonefile.h>`: clone a symlink, not its target.
const CLONE_NOFOLLOW: u32 = 0x0001;

/// Clones every top-level entry of `src` except `.git` into `dst` with
/// `clonefile`, as the spike's native variant did.
fn clone_top_level(src: &Path, dst: &Path) -> Result<(), String> {
    for entry in fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.file_name() == OsStr::new(".git") {
            continue;
        }
        let a = CString::new(entry.path().as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        let b = CString::new(dst.join(entry.file_name()).as_os_str().as_bytes())
            .map_err(|e| e.to_string())?;
        // SAFETY: both are NUL-terminated paths.
        if unsafe { libc::clonefile(a.as_ptr(), b.as_ptr(), CLONE_NOFOLLOW) } != 0 {
            return Err(format!("clonefile: {}", std::io::Error::last_os_error()));
        }
    }
    Ok(())
}

fn spike_native_create(rig: &Rig, branch: &str, path: &Path) -> Result<(), String> {
    let git = rig.git();
    let p = path.to_string_lossy().into_owned();
    let run = |cwd: &Path, args: &[&str]| -> Result<(), String> {
        let out = git.run(cwd, 0, args)?;
        if out.code == Some(0) {
            Ok(())
        } else {
            Err(format!("git {} exited {:?}", args.join(" "), out.code))
        }
    };
    run(
        &rig.root,
        &[
            "worktree",
            "add",
            "--no-checkout",
            "-b",
            branch,
            &p,
            &rig.head,
        ],
    )?;
    clone_top_level(&rig.root, path)?;
    run(path, &["read-tree", "HEAD"])?;
    // Exit 1 means "some file differs", which status would report.
    let out = git.run(path, 0, &["update-index", "-q", "--refresh"])?;
    if !matches!(out.code, Some(0 | 1)) {
        return Err(format!("update-index exited {:?}", out.code));
    }
    Ok(())
}

/// How many `git status` runs to allow while waiting for a clean answer.
const STATUS_TRIES: u32 = 40;
const STATUS_WAIT: Duration = Duration::from_millis(5);

/// What an agent sees first: the time until `git status` exits 0 with nothing
/// to report. Returns whether it did, and the runs used.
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

/// One timed creation.
#[derive(Debug, Clone)]
struct Sample {
    /// Request to first clean `git status`.
    ready_ms: f64,
    /// The creation call alone.
    call_ms: f64,
    clean: bool,
    status_runs: u32,
    /// Empty when the creation succeeded.
    error: String,
}

fn timed_create(
    kind: ArmKind,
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
    let result: Result<(), String> = match kind {
        ArmKind::Plain => PlainGit
            .create_view(&req)
            .map_err(|e| e.to_string())
            .and_then(created_only),
        ArmKind::Clone | ArmKind::CloneNoSync => backend
            .expect("clone arm needs a backend")
            .create_view(&req)
            .map_err(|e| e.to_string())
            .and_then(created_only),
        ArmKind::SpikeNative => spike_native_create(rig, branch, path),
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

/// `n` creations one after another (the spike's sequential adds).
fn run_sequential(kind: ArmKind, rig: &Rig, n: usize) -> Vec<Sample> {
    let backend =
        matches!(kind, ArmKind::Clone | ArmKind::CloneNoSync).then(|| rig.clone_backend());
    (0..n)
        .map(|i| {
            timed_create(
                kind,
                rig,
                backend.as_ref(),
                &format!("seq/{i}"),
                &rig.wts.join(format!("w{i:02}")),
            )
        })
        .collect()
}

/// `width` creations released at one barrier, distinct branch names and paths,
/// no rivals and no commits on main. This is the TIMING path: nothing in it is
/// ever serialized.
fn run_burst(kind: ArmKind, rig: &Rig, width: usize) -> (Vec<Sample>, f64) {
    run_burst_gated(kind, rig, width, None)
}

/// Runs `create` alone when a `gate` is given, and at once with its rivals
/// when it is not. Only correctness tests pass a gate (see
/// [`bare_git_gate`]); `measure_pair` goes through [`run_burst`], which never
/// does.
fn one_at_a_time<T>(gate: Option<&std::sync::Mutex<()>>, create: impl FnOnce() -> T) -> T {
    let _alone = gate.map(|g| g.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    create()
}

/// A gate for the arms whose creation is a bare `git worktree add`, `None` for
/// the clone arm (which holds its own per-repository `flock`, so it is already
/// one at a time and is the subject of the test, left fully concurrent).
///
/// Plain Git run three or more wide on one repository sometimes dies with
/// `fatal: failed to read .git/worktrees/<id>/commondir` while a sibling add
/// is half made: exit 128, no retry in Git (docs/gates/evidence/flakes.md,
/// section 17). A correctness test that needs every creation to succeed takes
/// those adds one at a time; a timing run must not.
fn bare_git_gate(kind: ArmKind, gate: &std::sync::Mutex<()>) -> Option<&std::sync::Mutex<()>> {
    matches!(kind, ArmKind::Plain | ArmKind::SpikeNative).then_some(gate)
}

fn run_burst_gated(
    kind: ArmKind,
    rig: &Rig,
    width: usize,
    gate: Option<&std::sync::Mutex<()>>,
) -> (Vec<Sample>, f64) {
    let backend =
        matches!(kind, ArmKind::Clone | ArmKind::CloneNoSync).then(|| rig.clone_backend());
    let barrier = Barrier::new(width + 1);
    let t0 = Instant::now();
    let samples: Vec<Sample> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..width)
            .map(|i| {
                let (barrier, backend) = (&barrier, backend.as_ref());
                s.spawn(move || {
                    barrier.wait();
                    one_at_a_time(gate, || {
                        timed_create(
                            kind,
                            rig,
                            backend,
                            &format!("burst/{i}"),
                            &rig.wts.join(format!("w{i:02}")),
                        )
                    })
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

fn out_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("TREEPOOL_E1_OUT")?);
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

fn samples_json(samples: &[Sample]) -> Value {
    json!({
        "latency_ms": samples.iter().map(|s| round1(s.ready_ms)).collect::<Vec<_>>(),
        "call_ms": samples.iter().map(|s| round1(s.call_ms)).collect::<Vec<_>>(),
        "clean": samples.iter().map(|s| s.clean).collect::<Vec<_>>(),
        "status_runs": samples.iter().map(|s| s.status_runs).collect::<Vec<_>>(),
        "errors": samples.iter().filter(|s| !s.error.is_empty()).map(|s| s.error.clone()).collect::<Vec<_>>(),
    })
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// One pair at one (files, width): every arm on its own fresh image, the order
/// rotated by `pair`. Writes one raw record per arm.
fn measure_pair(
    out: Option<&Path>,
    set: &str,
    files: usize,
    width: usize,
    pair: usize,
    arms: &[ArmKind],
) -> Result<Vec<(ArmKind, Vec<Sample>, f64)>, String> {
    // One timed pair at a time on the whole machine; the load check comes after
    // the lock is held. A pair that cannot get the lock in 30 minutes is skipped
    // (and said so), never run unlocked.
    let Some(lock) = TimingLock::acquire() else {
        eprintln!("SKIPPED files={files} width={width} pair={pair}: timing lock not obtained in 30 minutes");
        return Ok(Vec::new());
    };
    let settle = settle_machine();
    let mut order: Vec<ArmKind> = arms.to_vec();
    order.rotate_left(pair % arms.len());
    let mut results = Vec::new();
    for (position, kind) in order.iter().copied().enumerate() {
        let vol = IsolatedVolume::create(volume_mib(files, width.max(5)))
            .map_err(|e| format!("image: {e}"))?;
        let rig = Rig::build(vol.mount_path(), kind.label(), files)?;
        let load_before = load1();
        // Let writes from the build settle before timing.
        // SAFETY: sync takes no arguments.
        unsafe { libc::sync() };
        native::reset();
        native::set_skip(kind == ArmKind::CloneNoSync);
        let (samples, wall) = if width == 1 {
            let t = Instant::now();
            let s = run_sequential(kind, &rig, seq_len());
            (s, ms(t.elapsed()))
        } else {
            run_burst(kind, &rig, width)
        };
        let load_after = load1();
        let sync = native::stats();
        native::set_skip(false);
        if let Some(dir) = out {
            let mut rec = json!({
                "set": set,
                "files": files,
                "file_bytes": file_bytes(),
                "width": width,
                "arm": kind.label(),
                "pair": pair,
                "position_in_pair": position,
                "order": order.iter().map(|k| k.label()).collect::<Vec<_>>(),
                "temperature": "warm",
                "load1_pair_start": settle.load,
                "load1_before_arm": load_before,
                "load1_after_arm": load_after,
                "settled": settle.settled,
                "waited_s": settle.waited_s,
                "lock_wait_s": round1(lock.waited_s),
                "noisy": !settle.settled,
                "wall_ms": round1(wall),
                "fixture_build_ms": round1(rig.build_ms),
                "head": rig.head,
                "sync": sync.map_or(Value::Null, |st| json!({
                    "fullsync_calls": st.fullsync_calls,
                    "fullsync_ms": round1(st.fullsync_ns as f64 / 1e6),
                    "flock_calls": st.flock_calls,
                    "flock_wait_ms": round1(st.flock_ns as f64 / 1e6),
                })),
            });
            for (k, v) in samples_json(&samples).as_object().unwrap() {
                rec[k] = v.clone();
            }
            append_jsonl(dir, "latency.jsonl", &rec);
        }
        results.push((kind, samples, wall));
        drop(rig);
        drop(vol);
    }
    Ok(results)
}

#[test]
#[ignore = "measurement: writes raw values; see the module comment"]
fn record_e1_latency() {
    if !native::run_interposed("record_e1_latency") {
        return;
    }
    let out = out_dir();
    if let Some(dir) = &out {
        fs::write(dir.join("host.json"), host_json().to_string()).unwrap();
    }
    let pairs: usize = std::env::var("TREEPOOL_E1_PAIRS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    let sizes: Vec<usize> = std::env::var("TREEPOOL_E1_FILES")
        .ok()
        .map(|v| v.split(',').filter_map(|n| n.parse().ok()).collect())
        .unwrap_or_else(|| vec![2000, 20000]);
    let widths: Vec<usize> = std::env::var("TREEPOOL_E1_WIDTHS")
        .ok()
        .map(|v| v.split(',').filter_map(|n| n.parse().ok()).collect())
        .unwrap_or_else(|| vec![1, 10]);
    let wanted: Option<Vec<String>> = std::env::var("TREEPOOL_E1_ARMS")
        .ok()
        .map(|v| v.split(',').map(str::to_string).collect());
    let arms: Vec<ArmKind> = [
        ArmKind::Plain,
        ArmKind::Clone,
        ArmKind::CloneNoSync,
        ArmKind::SpikeNative,
    ]
    .into_iter()
    .filter(|a| {
        wanted
            .as_ref()
            .is_none_or(|w| w.iter().any(|n| n == a.label()))
    })
    .collect();
    let set = std::env::var("TREEPOOL_E1_SET").unwrap_or_else(|_| "main".into());
    for &files in &sizes {
        for &width in &widths {
            for pair in 0..pairs {
                let res =
                    measure_pair(out.as_deref(), &set, files, width, pair, &arms).expect("pair");
                for (kind, samples, wall) in res {
                    let ready: Vec<f64> = samples.iter().map(|s| s.ready_ms).collect();
                    eprintln!(
                        "files={files} width={width} pair={pair} arm={:<12} median_ready_ms={:>9.1} last_ms={:>9.1} wall_ms={:>9.1} clean={}/{} load1={:?}",
                        kind.label(),
                        median(&ready).unwrap_or(f64::NAN),
                        range(&ready).map_or(f64::NAN, |r| r.1),
                        wall,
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
// Harness tests (fast)
// ---------------------------------------------------------------------------

#[test]
fn load_gate_returns_at_once_when_quiet() {
    let mut slept = 0;
    let s = wait_for_load(
        || Some(1.5),
        |_| slept += 1,
        4.0,
        Duration::from_secs(300),
        Duration::from_secs(5),
    );
    assert!(s.settled);
    assert_eq!(slept, 0);
    assert_eq!(s.load, Some(1.5));
}

#[test]
fn load_gate_waits_for_the_load_to_fall() {
    let mut loads = vec![6.0, 5.0, 3.9].into_iter();
    let mut slept = Duration::ZERO;
    let s = wait_for_load(
        || loads.next(),
        |d| slept += d,
        4.0,
        Duration::from_secs(300),
        Duration::from_secs(5),
    );
    assert!(s.settled);
    assert_eq!(slept, Duration::from_secs(10));
    assert_eq!(s.waited_s, 10.0);
}

#[test]
fn load_gate_gives_up_after_the_wait_and_marks_the_pair_not_settled() {
    let mut slept = Duration::ZERO;
    let s = wait_for_load(
        || Some(9.0),
        |d| slept += d,
        4.0,
        Duration::from_secs(300),
        Duration::from_secs(5),
    );
    assert!(!s.settled, "a busy machine must be reported, not hidden");
    assert_eq!(slept, Duration::from_secs(300));
    assert_eq!(s.load, Some(9.0));
}

#[test]
fn load_gate_treats_an_unreadable_load_as_not_settled() {
    let s = wait_for_load(
        || None,
        |_| {},
        4.0,
        Duration::from_secs(10),
        Duration::from_secs(5),
    );
    assert!(!s.settled);
}

#[test]
fn spread_helpers() {
    assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
    assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), Some(2.5));
    assert_eq!(median(&[]), None);
    assert_eq!(range(&[3.0, 1.0, 2.0]), Some((1.0, 3.0)));
    assert!(reproduces(100.0, 90.0, 0.15));
    assert!(!reproduces(100.0, 60.0, 0.15));
}

#[test]
fn fixture_is_deterministic_and_has_the_stated_size() {
    let scratch = ScratchDir::new("e1-fixture").unwrap();
    let base = fs::canonicalize(scratch.path()).unwrap();
    let a = build_repo(&base.join("a/repo"), &base.join("a/home"), 40, 2048).unwrap();
    let b = build_repo(&base.join("b/repo"), &base.join("b/home"), 40, 2048).unwrap();
    // Commits carry fixed dates, so equal content gives equal ids.
    assert_eq!(a, b);
    let git = GitEnv::new(&base.join("a/home"));
    let out = git
        .run(&base.join("a/repo"), 0, &["ls-files"])
        .unwrap()
        .stdout;
    // 40 data files, .gitignore, scripts/run.sh, latest.
    assert_eq!(out.lines().count(), 43);
}

/// Every arm yields a worktree whose first status is clean, on a plain
/// directory (no image needed).
#[test]
fn every_arm_makes_a_clean_worktree_in_both_shapes() {
    let scratch = ScratchDir::new("e1-arms").unwrap();
    let base = fs::canonicalize(scratch.path()).unwrap();
    for kind in [ArmKind::Plain, ArmKind::Clone, ArmKind::SpikeNative] {
        let rig = Rig::build(&base, kind.label(), 60).unwrap();
        let seq = run_sequential(kind, &rig, 2);
        assert!(
            seq.iter().all(|s| s.clean && s.error.is_empty()),
            "{kind:?} sequential: {seq:?}"
        );
        let rig2 = Rig::build(&base, &format!("{}-b", kind.label()), 60).unwrap();
        // Correctness, not timing: the bare-Git arms take their adds one at a
        // time so Git's own `commondir` race cannot fail the test.
        let gate = std::sync::Mutex::new(());
        let (burst, wall) = run_burst_gated(kind, &rig2, 3, bare_git_gate(kind, &gate));
        assert!(
            burst.iter().all(|s| s.clean && s.error.is_empty()),
            "{kind:?} burst: {burst:?}"
        );
        assert!(wall > 0.0);
    }
}

/// The gate that keeps a correctness test clear of Git's `commondir` race
/// really does run creations one at a time, no gate really does run them
/// together, and only the bare-Git arms are given one.
#[test]
fn the_correctness_gate_serializes_only_the_bare_git_arms() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let peak_of = |gate: Option<&std::sync::Mutex<()>>| {
        let (now, peak, entered) = (
            AtomicUsize::new(0),
            AtomicUsize::new(0),
            AtomicUsize::new(0),
        );
        let barrier = Barrier::new(4);
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    barrier.wait();
                    one_at_a_time(gate, || {
                        peak.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                        if gate.is_none() {
                            // Ungated: stay inside until all four are inside (a rendezvous, not
                            // a sleep that a loaded machine could outrun). 10 s is only a guard
                            // against hanging when the creations were somehow serialized.
                            // `entered` only grows, so a thread that has already left cannot
                            // make a slower one wait for a count that fell back.
                            entered.fetch_add(1, Ordering::SeqCst);
                            let guard = Instant::now();
                            while entered.load(Ordering::SeqCst) < 4
                                && guard.elapsed() < Duration::from_secs(10)
                            {
                                std::thread::yield_now();
                            }
                        } else {
                            // Gated: a window in which a broken gate would be seen. It can
                            // only miss a violation, never report one that is not there.
                            std::thread::sleep(Duration::from_millis(60));
                        }
                        now.fetch_sub(1, Ordering::SeqCst);
                    });
                });
            }
        });
        peak.load(Ordering::SeqCst)
    };
    let gate = std::sync::Mutex::new(());
    assert_eq!(
        peak_of(Some(&gate)),
        1,
        "a gated creation ran beside another"
    );
    assert_eq!(
        peak_of(None),
        4,
        "no gate must leave the creations concurrent"
    );

    assert!(bare_git_gate(ArmKind::Plain, &gate).is_some());
    assert!(bare_git_gate(ArmKind::SpikeNative, &gate).is_some());
    assert!(bare_git_gate(ArmKind::Clone, &gate).is_none());
    assert!(bare_git_gate(ArmKind::CloneNoSync, &gate).is_none());
}

#[test]
fn clone_arm_worktree_equals_plain_git_tree() {
    let scratch = ScratchDir::new("e1-equal").unwrap();
    let base = fs::canonicalize(scratch.path()).unwrap();
    let rig = Rig::build(&base, "r", 60).unwrap();
    let backend = rig.clone_backend();
    let s = timed_create(
        ArmKind::Clone,
        &rig,
        Some(&backend),
        "x",
        &rig.wts.join("x"),
    );
    assert!(s.clean, "{s:?}");
    let git = rig.git();
    let tree = |p: &Path| git.run(p, 0, &["ls-files", "-s"]).unwrap().stdout;
    assert_eq!(tree(&rig.root), tree(&rig.wts.join("x")));
}

// ---------------------------------------------------------------------------
// Test-only native helpers (compiled with the system `cc` into a temp dir)
// ---------------------------------------------------------------------------

/// A dylib loaded with `DYLD_INSERT_LIBRARIES` into the test process only. It
/// interposes `fcntl` (to count and time `F_FULLFSYNC`, or to skip it), and
/// `flock` (to time the wait for the journal lock). It changes nothing in the
/// code under test. Git children are SIP-protected and ignore the variable.
const INTERPOSER_C: &str = r#"
#include <fcntl.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <sys/file.h>
#include <time.h>
static atomic_llong sync_calls, sync_ns, lock_calls, lock_ns;
static atomic_int skip;
static long long now_ns(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC_RAW, &t);
    return t.tv_sec * 1000000000LL + t.tv_nsec;
}
int e1_fcntl(int fd, int cmd, ...) {
    va_list ap;
    va_start(ap, cmd);
    long arg = va_arg(ap, long);
    va_end(ap);
    if (cmd == F_FULLFSYNC) {
        atomic_fetch_add(&sync_calls, 1);
        if (atomic_load(&skip)) return 0;
        long long t = now_ns();
        int r = fcntl(fd, cmd, arg);
        atomic_fetch_add(&sync_ns, now_ns() - t);
        return r;
    }
    return fcntl(fd, cmd, arg);
}
int e1_flock(int fd, int op) {
    long long t = now_ns();
    int r = flock(fd, op);
    if (!(op & LOCK_UN)) {
        atomic_fetch_add(&lock_calls, 1);
        atomic_fetch_add(&lock_ns, now_ns() - t);
    }
    return r;
}
#define INTERPOSE(rep, old) \
    __attribute__((used)) static struct { const void *r; const void *o; } \
    interpose_##old __attribute__((section("__DATA,__interpose"))) = \
    { (const void *)(unsigned long)&rep, (const void *)(unsigned long)&old }
INTERPOSE(e1_fcntl, fcntl);
INTERPOSE(e1_flock, flock);
void e1_stats(long long *o) {
    o[0] = atomic_load(&sync_calls); o[1] = atomic_load(&sync_ns);
    o[2] = atomic_load(&lock_calls); o[3] = atomic_load(&lock_ns);
}
void e1_reset(void) {
    atomic_store(&sync_calls, 0); atomic_store(&sync_ns, 0);
    atomic_store(&lock_calls, 0); atomic_store(&lock_ns, 0);
}
void e1_set_skip(int v) { atomic_store(&skip, v); }
"#;

/// A `git` stand-in that runs the real one and appends
/// `start_epoch end_epoch exit_code cwd first_subcommand` to `$E1_GIT_LOG`.
const GIT_WRAPPER_C: &str = r#"
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>
static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_REALTIME, &t);
    return t.tv_sec + t.tv_nsec / 1e9;
}
int main(int argc, char **argv) {
    const char *cmd = "";
    for (int i = 1; i < argc; i++) {
        if (!strcmp(argv[i], "-c") || !strcmp(argv[i], "-C")) { i++; continue; }
        cmd = argv[i];
        break;
    }
    char cwd[1024];
    if (!getcwd(cwd, sizeof cwd)) strcpy(cwd, "?");
    double s = now();
    pid_t pid = fork();
    if (pid == 0) {
        argv[0] = "/usr/bin/git";
        execv("/usr/bin/git", argv);
        _exit(127);
    }
    int st = 0;
    waitpid(pid, &st, 0);
    double e = now();
    int rc = WIFEXITED(st) ? WEXITSTATUS(st) : 128 + WTERMSIG(st);
    const char *log = getenv("E1_GIT_LOG");
    if (log) {
        char line[2048];
        int n = snprintf(line, sizeof line, "%.6f %.6f %d %s %s\n", s, e, rc, cwd, cmd);
        int fd = open(log, O_WRONLY | O_APPEND | O_CREAT, 0644);
        if (fd >= 0) { if (write(fd, line, n) < 0) {} close(fd); }
    }
    return rc;
}
"#;

mod native {
    use super::*;

    /// Process-wide counters read from the interposer.
    #[derive(Debug, Clone, Copy)]
    pub struct SyncStats {
        pub fullsync_calls: i64,
        pub fullsync_ns: i64,
        pub flock_calls: i64,
        pub flock_ns: i64,
    }

    fn sym<T>(name: &str) -> Option<T> {
        let c = CString::new(name).ok()?;
        // SAFETY: RTLD_DEFAULT lookup of a NUL-terminated name.
        let p = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c.as_ptr()) };
        // SAFETY: the symbol has the signature the caller asks for.
        (!p.is_null()).then(|| unsafe { std::mem::transmute_copy::<*mut libc::c_void, T>(&p) })
    }

    pub fn stats() -> Option<SyncStats> {
        let f: extern "C" fn(*mut i64) = sym("e1_stats")?;
        let mut o = [0i64; 4];
        f(o.as_mut_ptr());
        Some(SyncStats {
            fullsync_calls: o[0],
            fullsync_ns: o[1],
            flock_calls: o[2],
            flock_ns: o[3],
        })
    }

    pub fn reset() {
        if let Some(f) = sym::<extern "C" fn()>("e1_reset") {
            f();
        }
    }

    pub fn set_skip(on: bool) {
        if let Some(f) = sym::<extern "C" fn(i32)>("e1_set_skip") {
            f(i32::from(on));
        }
    }

    pub fn interposed() -> bool {
        sym::<extern "C" fn()>("e1_reset").is_some()
    }

    pub fn compile(
        dir: &Path,
        name: &str,
        source: &str,
        extra: &[&str],
    ) -> Result<PathBuf, String> {
        let src = dir.join(format!("{name}.c"));
        fs::write(&src, source).map_err(|e| e.to_string())?;
        let out = dir.join(name);
        let status = Command::new("cc")
            .args(["-O2", "-o"])
            .arg(&out)
            .arg(&src)
            .args(extra)
            .status()
            .map_err(|e| format!("cc: {e}"))?;
        if status.success() {
            Ok(out)
        } else {
            Err(format!("cc failed building {name}"))
        }
    }

    /// Returns `true` when the caller should run its measurement: this process
    /// already has the interposer. Otherwise it re-runs itself with the
    /// interposer loaded, waits, and returns `false` (the work was done there).
    pub fn run_interposed(test: &str) -> bool {
        if interposed() {
            return true;
        }
        let scratch = ScratchDir::new("e1-native").expect("scratch");
        let dylib = compile(
            scratch.path(),
            "e1interpose.dylib",
            INTERPOSER_C,
            &["-dynamiclib"],
        )
        .expect("build interposer");
        let status = Command::new(std::env::current_exe().expect("exe"))
            .args([
                "--ignored",
                "--nocapture",
                "--test-threads=1",
                "--exact",
                test,
            ])
            .env("DYLD_INSERT_LIBRARIES", &dylib)
            .status()
            .expect("re-run with interposer");
        assert!(status.success(), "interposed run failed: {status:?}");
        false
    }
}

// ---------------------------------------------------------------------------
// Phase profile of the real backend (no change to the backend)
// ---------------------------------------------------------------------------
//
// Three views of one creation, none of which edits `backend.rs`:
//   1. a journal timeline: the file `<repo>/.git/treepool/journal.log` gains a
//      line at every step boundary; a poller stamps each line when it appears;
//   2. a git timeline: a stand-in `git` ([`GIT_WRAPPER_C`]) stamps every Git
//      process the backend starts;
//   3. process counters from the interposer: how many `F_FULLFSYNC`, how long
//      they took, how long the journal lock was waited for.

fn epoch() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

#[derive(Debug, Clone)]
struct JournalStamp {
    at: f64,
    op: String,
    step: String,
    state: String,
}

/// Polls `path` until `stop`, stamping each new complete line when first seen.
fn poll_journal(path: &Path, stop: &std::sync::atomic::AtomicBool) -> Vec<JournalStamp> {
    use std::sync::atomic::Ordering;
    let mut seen = 0usize;
    let mut out = Vec::new();
    loop {
        let last = stop.load(Ordering::SeqCst);
        if let Ok(text) = fs::read_to_string(path) {
            let lines: Vec<&str> = text
                .split_inclusive('\n')
                .filter(|l| l.ends_with('\n'))
                .collect();
            if lines.len() > seen {
                let at = epoch();
                for l in &lines[seen..] {
                    let mut it = l.trim_end().split('\t');
                    if let (Some(op), Some(step), Some(state)) = (it.next(), it.next(), it.next()) {
                        out.push(JournalStamp {
                            at,
                            op: op.into(),
                            step: step.into(),
                            state: state.into(),
                        });
                    }
                }
                seen = lines.len();
            }
        }
        if last {
            return out;
        }
        std::thread::sleep(Duration::from_micros(200));
    }
}

#[derive(Debug, Clone)]
struct GitStamp {
    start: f64,
    end: f64,
    rc: i32,
    cwd: String,
    cmd: String,
}

fn read_git_log(path: &Path) -> Vec<GitStamp> {
    let text = fs::read_to_string(path).unwrap_or_default();
    let mut v: Vec<GitStamp> = text
        .lines()
        .filter_map(|l| {
            let mut it = l.splitn(5, ' ');
            Some(GitStamp {
                start: it.next()?.parse().ok()?,
                end: it.next()?.parse().ok()?,
                rc: it.next()?.parse().ok()?,
                cwd: it.next()?.to_string(),
                cmd: it.next()?.to_string(),
            })
        })
        .collect();
    v.sort_by(|a, b| a.start.total_cmp(&b.start));
    v
}

/// One request's timeline split into intervals bounded by journal lines.
/// Each interval is named by the journal line that opens it; the first is
/// `request`, the last `after_<last line>` up to the call's return, and
/// `status` is the agent's wait for a clean `git status`.
fn intervals(
    t_start: f64,
    t_call_end: f64,
    t_ready: f64,
    stamps: &[JournalStamp],
    git: &[GitStamp],
    wt: &Path,
) -> Vec<Value> {
    let mut bounds: Vec<(String, f64)> = vec![("request".into(), t_start)];
    for s in stamps {
        bounds.push((format!("{} {}", s.step, s.state), s.at));
    }
    bounds.push(("return".into(), t_call_end));
    let wt = wt.to_string_lossy().into_owned();
    let mut out = Vec::new();
    for w in bounds.windows(2) {
        let (name, a) = (&w[0].0, w[0].1);
        let (next, b) = (&w[1].0, w[1].1);
        let calls: Vec<&GitStamp> = git
            .iter()
            .filter(|g| {
                g.start >= a && g.start < b && (g.cwd.starts_with(&wt) || g.cwd.ends_with("/repo"))
            })
            .collect();
        let git_ms: f64 = calls.iter().map(|g| (g.end - g.start) * 1e3).sum();
        out.push(json!({
            "from": name,
            "to": next,
            "ms": round1((b - a) * 1e3),
            "git_ms": round1(git_ms),
            "git": calls.iter().map(|g| json!([g.cmd, round1((g.end - g.start) * 1e3), g.rc])).collect::<Vec<_>>(),
        }));
    }
    out.push(json!({
        "from": "return",
        "to": "first clean status",
        "ms": round1((t_ready - t_call_end) * 1e3),
        "git_ms": Value::Null,
        "git": [],
    }));
    out
}

/// One profiled creation at `width` on a fresh image, through the wrapper
/// when `wrap` is set (the wrapper itself costs time, so a run without it is
/// the reference for the total).
fn profile_once(
    files: usize,
    width: usize,
    wrap: bool,
    pair: usize,
    out: Option<&Path>,
) -> Result<Value, String> {
    let settle = settle_machine();
    let vol = IsolatedVolume::create(volume_mib(files, width.max(5))).map_err(|e| e.to_string())?;
    let rig = Rig::build(vol.mount_path(), "clone", files)?;
    let scratch = ScratchDir::new("e1-wrap").map_err(|e| e.to_string())?;
    let log = scratch.path().join("git.log");
    let mut git = Git::new().scrubbed(&rig.home);
    if wrap {
        let w = native::compile(scratch.path(), "git", GIT_WRAPPER_C, &[])?;
        git = git.program(w).env("E1_GIT_LOG", log.as_os_str());
    }
    let backend =
        CloneBackend::new(Arc::new(PathRepoResolver::with_git(git.clone()))).with_git(git);
    let journal = rig.root.join(".git/treepool/journal.log");
    // SAFETY: sync takes no arguments.
    unsafe { libc::sync() };
    let load_before = load1();
    native::reset();
    let stop = std::sync::atomic::AtomicBool::new(false);
    let barrier = Barrier::new(width + 1);
    let (results, stamps) = std::thread::scope(|s| {
        let poller = s.spawn(|| poll_journal(&journal, &stop));
        let hs: Vec<_> = (0..width)
            .map(|i| {
                let (barrier, backend, rig) = (&barrier, &backend, &rig);
                s.spawn(move || {
                    let path = rig.wts.join(format!("w{i:02}"));
                    let req = CreateRequest {
                        repo: rig.repo_id(),
                        worktree_path: path.clone(),
                        target: Target::NewBranch {
                            name: format!("burst/{i}"),
                            at: CommitId::new(rig.head.clone()),
                        },
                    };
                    barrier.wait();
                    let t0 = epoch();
                    let r = backend
                        .create_view(&req)
                        .map_err(|e| e.to_string())
                        .and_then(created_only);
                    let t1 = epoch();
                    let (clean, _) = first_clean_status(&rig.git(), &path);
                    (path, t0, t1, epoch(), clean, r)
                })
            })
            .collect();
        barrier.wait();
        let results: Vec<_> = hs.into_iter().map(|h| h.join().unwrap()).collect();
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        (results, poller.join().unwrap())
    });
    let load_after = load1();
    let sync = native::stats();
    let gitlog = read_git_log(&log);
    let t_first = results.iter().map(|r| r.1).fold(f64::MAX, f64::min);
    let t_last = results.iter().map(|r| r.3).fold(0.0, f64::max);
    // Journal lines per operation, in the order they appeared.
    let mut ops: Vec<String> = Vec::new();
    for s in &stamps {
        if !ops.contains(&s.op) {
            ops.push(s.op.clone());
        }
    }
    // Assign each op to the request whose window holds its first line.
    let mut requests = Vec::new();
    for (path, t0, t1, t2, clean, r) in &results {
        let mine: Vec<JournalStamp> = ops
            .iter()
            .find(|op| {
                stamps
                    .iter()
                    .find(|s| &s.op == *op)
                    .is_some_and(|s| s.at >= *t0 && s.at <= *t1)
                    && !requests_taken(&requests, op)
            })
            .map(|op| stamps.iter().filter(|s| &s.op == op).cloned().collect())
            .unwrap_or_default();
        let op_id = mine.first().map(|s| s.op.clone()).unwrap_or_default();
        requests.push(json!({
            "path_tail": path.file_name().map(|n| n.to_string_lossy().into_owned()),
            "op": op_id,
            "ok": r.is_ok(),
            "error": r.as_ref().err().cloned().unwrap_or_default(),
            "clean": clean,
            "call_ms": round1((t1 - t0) * 1e3),
            "ready_ms": round1((t2 - t0) * 1e3),
            "intervals": if width == 1 { intervals(*t0, *t1, *t2, &mine, &gitlog, path) } else { Vec::new() },
            "journal_lines": mine.len(),
        }));
    }
    let rec = json!({
        "kind": "profile",
        "files": files,
        "width": width,
        "wrapped": wrap,
        "pair": pair,
        "load1_pair_start": settle.load,
        "load1_before": load_before,
        "load1_after": load_after,
        "settled": settle.settled,
        "noisy": !settle.settled,
        "wall_ms": round1((t_last - t_first) * 1e3),
        "git_processes": gitlog.len(),
        "git_total_ms": round1(gitlog.iter().map(|g| (g.end - g.start) * 1e3).sum()),
        "sync": sync.map_or(Value::Null, |st| json!({
            "fullsync_calls": st.fullsync_calls,
            "fullsync_ms_total": round1(st.fullsync_ns as f64 / 1e6),
            "flock_calls": st.flock_calls,
            "flock_wait_ms_total": round1(st.flock_ns as f64 / 1e6),
        })),
        "requests": requests,
        "git_calls": gitlog.iter().map(|g| json!([round1((g.start - t_first) * 1e3), round1((g.end - g.start) * 1e3), g.rc, g.cmd, g.cwd.rsplit('/').next()])).collect::<Vec<_>>(),
        "fixture_build_ms": round1(rig.build_ms),
    });
    if let Some(dir) = out {
        append_jsonl(dir, "profile.jsonl", &rec);
    }
    Ok(rec)
}

fn requests_taken(requests: &[Value], op: &str) -> bool {
    requests.iter().any(|r| r["op"] == op)
}

#[test]
#[ignore = "measurement: writes raw values; see the module comment"]
fn record_e1_profile() {
    if !native::run_interposed("record_e1_profile") {
        return;
    }
    let out = out_dir();
    let reps: usize = std::env::var("TREEPOOL_E1_PAIRS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    let sizes: Vec<usize> = std::env::var("TREEPOOL_E1_FILES")
        .ok()
        .map(|v| v.split(',').filter_map(|n| n.parse().ok()).collect())
        .unwrap_or_else(|| vec![2000, 20000]);
    let widths: Vec<usize> = std::env::var("TREEPOOL_E1_WIDTHS")
        .ok()
        .map(|v| v.split(',').filter_map(|n| n.parse().ok()).collect())
        .unwrap_or_else(|| vec![1, 10]);
    for &files in &sizes {
        for &width in &widths {
            for rep in 0..reps {
                // Alternate wrapped and unwrapped, so the wrapper's own cost is
                // paired with a run that has none.
                for wrap in if rep % 2 == 0 {
                    [true, false]
                } else {
                    [false, true]
                } {
                    let r = profile_once(files, width, wrap, rep, out.as_deref()).expect("profile");
                    eprintln!(
                        "profile files={files} width={width} rep={rep} wrap={wrap} wall_ms={} fullsync={} load1={:?}",
                        r["wall_ms"], r["sync"], r["load1_before"]
                    );
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Prototype: "trust a matching source stat" (a proposal, not backend code)
// ---------------------------------------------------------------------------
//
// The rule is Git's own. Git does not re-read a file whose stat equals its
// index entry, unless the entry is "racily clean" (its mtime is not older than
// the index file's own mtime, so a later write could have left the same stat).
// A racy or differing entry is hashed. This prototype applies that rule to the
// source file of a clone: if the source's index entry says the blob is the
// expected one and the file's stat equals the entry and the entry is not racy,
// the clone may skip hashing; otherwise it must hash, as the backend does now.
// To close the window between the stat and the clone, the source descriptor is
// stat-ed again after the clone and the clone is dropped if anything moved.
//
// It lives here because `primitive.rs` is another item's file. It compares
// MORE fields than Git does by default (it also compares the device and the
// type bits), so it never trusts a file Git would not.

mod trust {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    /// Why a file must be hashed.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Hash {
        /// The source index has no stage-0 entry for the path.
        NoEntry,
        /// The entry names a different blob than the one wanted.
        OtherBlob,
        /// The file's stat differs from the entry (any of the fields below).
        StatDiffers,
        /// The entry is not older than the index file: Git would re-read it.
        Racy,
        /// The entry is not a regular file of the expected mode.
        Mode,
        /// The file moved between the stat and the clone.
        ChangedDuringClone,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Verdict {
        Trusted,
        MustHash(Hash),
    }

    /// One stage-0 index entry with the stat Git recorded.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Entry {
        pub mode: u32,
        pub oid: String,
        pub ctime: (i64, i64),
        pub mtime: (i64, i64),
        pub dev: u64,
        pub ino: u64,
        pub uid: u32,
        pub gid: u32,
        pub size: u64,
    }

    /// The source worktree's index entries by path, and its own mtime.
    pub struct SourceIndex {
        pub entries: std::collections::HashMap<String, Entry>,
        pub index_mtime: (i64, i64),
    }

    fn pair(text: &str) -> Option<(i64, i64)> {
        let (a, b) = text.trim().split_once(':')?;
        Some((a.parse().ok()?, b.parse().ok()?))
    }

    /// Reads `git ls-files -s --debug` of `worktree`.
    pub fn read_index(git: &GitEnv, worktree: &Path) -> Result<SourceIndex, String> {
        let out = git.run(worktree, 0, &["ls-files", "-s", "--debug"])?;
        if out.code != Some(0) {
            return Err(format!("ls-files exited {:?}", out.code));
        }
        let mut entries = std::collections::HashMap::new();
        let mut cur: Option<(String, Entry)> = None;
        for line in out.stdout.lines() {
            // Debug lines are indented; an entry line starts with its mode.
            let entry_line = if line.starts_with(' ') {
                None
            } else {
                line.split_once('\t')
            };
            if let Some((meta, path)) = entry_line {
                if let Some((p, e)) = cur.take() {
                    entries.insert(p, e);
                }
                let mut it = meta.split_whitespace();
                let (mode, oid, stage) = (it.next(), it.next(), it.next());
                if stage != Some("0") {
                    continue;
                }
                cur = Some((
                    path.to_string(),
                    Entry {
                        mode: u32::from_str_radix(mode.ok_or("mode")?, 8)
                            .map_err(|e| e.to_string())?,
                        oid: oid.ok_or("oid")?.to_string(),
                        ctime: (0, 0),
                        mtime: (0, 0),
                        dev: 0,
                        ino: 0,
                        uid: 0,
                        gid: 0,
                        size: 0,
                    },
                ));
            } else if let Some((_, e)) = cur.as_mut() {
                let l = line.trim();
                if let Some(v) = l.strip_prefix("ctime: ") {
                    e.ctime = pair(v).ok_or("ctime")?;
                } else if let Some(v) = l.strip_prefix("mtime: ") {
                    e.mtime = pair(v).ok_or("mtime")?;
                } else if let Some(v) = l.strip_prefix("dev: ") {
                    // `dev: N<TAB>ino: M`
                    let (d, i) = v.split_once("ino:").ok_or("dev/ino")?;
                    e.dev = d.trim().parse().map_err(|_| "dev")?;
                    e.ino = i.trim().parse().map_err(|_| "ino")?;
                } else if let Some(v) = l.strip_prefix("uid: ") {
                    let (u, g) = v.split_once("gid:").ok_or("uid/gid")?;
                    e.uid = u.trim().parse().map_err(|_| "uid")?;
                    e.gid = g.trim().parse().map_err(|_| "gid")?;
                } else if let Some(v) = l.strip_prefix("size: ") {
                    let (z, _) = v.split_once("flags:").ok_or("size/flags")?;
                    e.size = z.trim().parse().map_err(|_| "size")?;
                }
            }
        }
        if let Some((p, e)) = cur.take() {
            entries.insert(p, e);
        }
        let idx = git
            .run(worktree, 0, &["rev-parse", "--git-path", "index"])?
            .stdout;
        let idx = idx.trim();
        let idx = if Path::new(idx).is_absolute() {
            PathBuf::from(idx)
        } else {
            worktree.join(idx)
        };
        let m = fs::metadata(&idx).map_err(|e| format!("stat index: {e}"))?;
        Ok(SourceIndex {
            entries,
            index_mtime: (m.mtime(), m.mtime_nsec()),
        })
    }

    fn stat_equals(e: &Entry, m: &fs::Metadata) -> bool {
        // Git's default: mtime and ctime (sec and nsec), ino, uid, gid, size.
        // Added here: the device. Git keeps ino, dev and size in 32 bits, so
        // the comparison is on the low 32 bits, as Git's is.
        e.mtime == (m.mtime(), m.mtime_nsec())
            && e.ctime == (m.ctime(), m.ctime_nsec())
            && e.ino == m.ino() & 0xFFFF_FFFF
            && e.dev == m.dev() & 0xFFFF_FFFF
            && e.uid == m.uid()
            && e.gid == m.gid()
            && e.size == m.size() & 0xFFFF_FFFF
    }

    /// Decides from one stat of the file. Pure: no hashing, no clone.
    pub fn decide(index: &SourceIndex, rel: &str, want_oid: &str, m: &fs::Metadata) -> Verdict {
        let Some(e) = index.entries.get(rel) else {
            return Verdict::MustHash(Hash::NoEntry);
        };
        if e.oid != want_oid {
            return Verdict::MustHash(Hash::OtherBlob);
        }
        let exec = m.mode() & 0o111 != 0;
        if !m.is_file() || (e.mode == 0o100755) != exec {
            return Verdict::MustHash(Hash::Mode);
        }
        if !stat_equals(e, m) {
            return Verdict::MustHash(Hash::StatDiffers);
        }
        // Git's `is_racy_timestamp`: an entry not older than the index file.
        if e.mtime >= index.index_mtime {
            return Verdict::MustHash(Hash::Racy);
        }
        Verdict::Trusted
    }

    /// Clones `src/rel` to `dst/rel` without reading it when the rule trusts
    /// it. `between` runs after the first stat and before the clone, so a test
    /// can change the file in that window. Returns the verdict; on
    /// `MustHash` nothing was cloned (a clone made in the window is removed).
    pub fn clone_if_trusted(
        index: &SourceIndex,
        src_root: &Path,
        dst_root: &Path,
        rel: &str,
        want_oid: &str,
        between: &mut dyn FnMut(),
    ) -> Result<Verdict, String> {
        let src = src_root.join(rel);
        let before = fs::symlink_metadata(&src).map_err(|e| format!("stat: {e}"))?;
        let v = decide(index, rel, want_oid, &before);
        if v != Verdict::Trusted {
            return Ok(v);
        }
        between();
        let dst = dst_root.join(rel);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("mkdir: {e}"))?;
        }
        let a = CString::new(src.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        let b = CString::new(dst.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        // SAFETY: NUL-terminated paths; CLONE_NOFOLLOW refuses a symlink.
        if unsafe { libc::clonefile(a.as_ptr(), b.as_ptr(), CLONE_NOFOLLOW) } != 0 {
            return Err(format!("clonefile: {}", std::io::Error::last_os_error()));
        }
        // The stat must be the same after the clone as before it, and still
        // equal the entry; otherwise drop the clone and hash instead.
        let after = fs::symlink_metadata(&src).map_err(|e| format!("restat: {e}"))?;
        if decide(index, rel, want_oid, &after) != Verdict::Trusted {
            let _ = fs::remove_file(&dst);
            return Ok(Verdict::MustHash(Hash::ChangedDuringClone));
        }
        Ok(Verdict::Trusted)
    }
}

/// A source worktree with a refreshed index, old enough that no entry is racy.
fn trust_fixture(label: &str) -> (ScratchDir, PathBuf, GitEnv, String) {
    let scratch = ScratchDir::new(label).unwrap();
    let base = fs::canonicalize(scratch.path()).unwrap();
    let root = base.join("repo");
    let home = base.join("home");
    build_repo(&root, &home, 30, 2048).unwrap();
    let git = GitEnv::new(&home);
    // Let the files age past the index file: entries must be older than it.
    std::thread::sleep(Duration::from_millis(1100));
    let ok = git
        .run(&root, 0, &["update-index", "-q", "--really-refresh"])
        .unwrap();
    assert_eq!(ok.code, Some(0));
    // Rewrite the index now so its mtime is after every entry's mtime.
    git.run(
        &root,
        0,
        &["update-index", "--add", "--chmod=-x", "scripts/run.sh"],
    )
    .unwrap();
    git.run(&root, 0, &["update-index", "--chmod=+x", "scripts/run.sh"])
        .unwrap();
    let oid = git
        .run(&root, 0, &["rev-parse", "HEAD:data/d01/f00001.txt"])
        .unwrap()
        .stdout
        .trim()
        .to_string();
    (scratch, root, git, oid)
}

fn set_mtime(path: &Path, sec: i64, nsec: i64) {
    let c = CString::new(path.as_os_str().as_bytes()).unwrap();
    let times = [
        libc::timespec {
            tv_sec: sec as _,
            tv_nsec: nsec as _,
        },
        libc::timespec {
            tv_sec: sec as _,
            tv_nsec: nsec as _,
        },
    ];
    // SAFETY: valid path and two timespecs.
    assert_eq!(
        unsafe { libc::utimensat(libc::AT_FDCWD, c.as_ptr(), times.as_ptr(), 0) },
        0
    );
}

const F: &str = "data/d01/f00001.txt";

#[test]
fn trust_accepts_an_unchanged_old_file() {
    let (_s, root, git, oid) = trust_fixture("e1-trust-ok");
    let idx = trust::read_index(&git, &root).unwrap();
    let m = fs::symlink_metadata(root.join(F)).unwrap();
    assert_eq!(trust::decide(&idx, F, &oid, &m), trust::Verdict::Trusted);
}

#[test]
fn trust_rejects_a_dirty_source_with_new_content_and_size() {
    let (_s, root, git, oid) = trust_fixture("e1-trust-size");
    let idx = trust::read_index(&git, &root).unwrap();
    fs::write(root.join(F), b"edited, and shorter\n").unwrap();
    let m = fs::symlink_metadata(root.join(F)).unwrap();
    assert_eq!(
        trust::decide(&idx, F, &oid, &m),
        trust::Verdict::MustHash(trust::Hash::StatDiffers)
    );
}

#[test]
fn trust_rejects_a_same_size_edit_that_restores_the_mtime() {
    // The classic trap: same length, mtime put back. The ctime still moves, and
    // Git compares ctime, so the entry no longer matches.
    let (_s, root, git, oid) = trust_fixture("e1-trust-mtime");
    let idx = trust::read_index(&git, &root).unwrap();
    let p = root.join(F);
    let before = fs::metadata(&p).unwrap();
    let mut bytes = fs::read(&p).unwrap();
    bytes[0] ^= 0x01;
    fs::write(&p, &bytes).unwrap();
    set_mtime(
        &p,
        std::os::unix::fs::MetadataExt::mtime(&before),
        std::os::unix::fs::MetadataExt::mtime_nsec(&before),
    );
    let m = fs::symlink_metadata(&p).unwrap();
    assert_eq!(
        trust::decide(&idx, F, &oid, &m),
        trust::Verdict::MustHash(trust::Hash::StatDiffers)
    );
}

#[test]
fn trust_rejects_a_racy_entry() {
    // An entry whose mtime is not older than the index file is racy: a later
    // same-size write could keep the same stat. Git re-reads it, so must we.
    let (_s, root, git, oid) = trust_fixture("e1-trust-racy");
    let p = root.join(F);
    // An mtime in the future, recorded by a refresh, is newer than the index.
    let future = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
        + 3600;
    set_mtime(&p, future, 0);
    git.run(&root, 0, &["update-index", "-q", "--really-refresh"])
        .unwrap();
    let idx = trust::read_index(&git, &root).unwrap();
    let m = fs::symlink_metadata(&p).unwrap();
    assert_eq!(
        trust::decide(&idx, F, &oid, &m),
        trust::Verdict::MustHash(trust::Hash::Racy)
    );
}

#[test]
fn trust_rejects_a_path_without_an_entry_or_with_another_blob() {
    let (_s, root, git, oid) = trust_fixture("e1-trust-entry");
    let idx = trust::read_index(&git, &root).unwrap();
    fs::write(root.join("untracked.txt"), b"x").unwrap();
    let m = fs::symlink_metadata(root.join("untracked.txt")).unwrap();
    assert_eq!(
        trust::decide(&idx, "untracked.txt", &oid, &m),
        trust::Verdict::MustHash(trust::Hash::NoEntry)
    );
    let m = fs::symlink_metadata(root.join(F)).unwrap();
    let other = "0".repeat(40);
    assert_eq!(
        trust::decide(&idx, F, &other, &m),
        trust::Verdict::MustHash(trust::Hash::OtherBlob)
    );
}

#[test]
fn trust_rejects_a_changed_mode() {
    let (_s, root, git, oid) = trust_fixture("e1-trust-mode");
    let idx = trust::read_index(&git, &root).unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(root.join(F), fs::Permissions::from_mode(0o755)).unwrap();
    let m = fs::symlink_metadata(root.join(F)).unwrap();
    assert_eq!(
        trust::decide(&idx, F, &oid, &m),
        trust::Verdict::MustHash(trust::Hash::Mode)
    );
}

#[test]
fn trusted_clone_drops_the_clone_when_the_source_changes_in_the_window() {
    let (scratch, root, git, oid) = trust_fixture("e1-trust-window");
    let idx = trust::read_index(&git, &root).unwrap();
    let dst = fs::canonicalize(scratch.path()).unwrap().join("dst");
    fs::create_dir_all(&dst).unwrap();
    // Unchanged: trusted, and the clone has the source's bytes.
    let v = trust::clone_if_trusted(&idx, &root, &dst, F, &oid, &mut || {}).unwrap();
    assert_eq!(v, trust::Verdict::Trusted);
    assert_eq!(
        fs::read(dst.join(F)).unwrap(),
        fs::read(root.join(F)).unwrap()
    );
    // A writer lands between the stat and the clone: nothing may be kept.
    let dst2 = fs::canonicalize(scratch.path()).unwrap().join("dst2");
    fs::create_dir_all(&dst2).unwrap();
    let p = root.join(F);
    let v = trust::clone_if_trusted(&idx, &root, &dst2, F, &oid, &mut || {
        let mut b = fs::read(&p).unwrap();
        b[1] ^= 0x01;
        fs::write(&p, b).unwrap();
    })
    .unwrap();
    assert_eq!(v, trust::Verdict::MustHash(trust::Hash::ChangedDuringClone));
    assert!(
        !dst2.join(F).exists(),
        "a clone of a moved file must not stay"
    );
}

#[test]
fn trusted_clone_of_a_dirty_source_never_returns_dirty_bytes_as_the_committed_blob() {
    // End to end: the source is dirty (content differs from the commit). The
    // blob wanted is the committed one. No path through the rule may hand back
    // the dirty bytes as trusted.
    let (scratch, root, git, oid) = trust_fixture("e1-trust-dirty");
    let dst = fs::canonicalize(scratch.path()).unwrap().join("dst");
    fs::create_dir_all(&dst).unwrap();
    let p = root.join(F);
    let committed = git
        .run(&root, 0, &["show", &format!("HEAD:{F}")])
        .unwrap()
        .stdout;
    let mut dirty = committed.clone().into_bytes();
    dirty[5] = b'#';
    fs::write(&p, &dirty).unwrap();
    let idx = trust::read_index(&git, &root).unwrap();
    let v = trust::clone_if_trusted(&idx, &root, &dst, F, &oid, &mut || {}).unwrap();
    assert!(matches!(v, trust::Verdict::MustHash(_)), "{v:?}");
    assert!(!dst.join(F).exists());
}

// ---------------------------------------------------------------------------
// Stage split: the per-file and per-Git-call costs, outside the backend
// ---------------------------------------------------------------------------
//
// A shadow of the backend's pipeline built from its public parts, timed
// phase by phase, to split what the journal timeline can only show as "stage"
// and "publish". It repeats the backend's order: register without checkout,
// verified clone of every file into staging, hard-link into the worktree and
// remove staging, `read-tree`, `ls-files`, `update-index --refresh`, `status`.
// It is a model of the backend, not the backend: the residual against the
// end-to-end run is reported with it.

use treepool_core::clone::primitive::{clone_file, BlobExpect, Dir, Oid};

#[derive(Debug, Clone)]
struct TrackedFile {
    rel: PathBuf,
    oid: String,
    size: u64,
    executable: bool,
}

fn tracked_files(rig: &Rig) -> Vec<TrackedFile> {
    let git = rig.git();
    let text = git
        .run(&rig.root, 0, &["ls-files", "-s", "-z"])
        .unwrap()
        .stdout;
    text.split('\0')
        .filter(|r| !r.is_empty())
        .filter_map(|rec| {
            let (meta, path) = rec.split_once('\t')?;
            let mut it = meta.split_whitespace();
            let (mode, oid) = (it.next()?, it.next()?);
            if mode == "120000" {
                return None;
            }
            let rel = PathBuf::from(path);
            let size = fs::metadata(rig.root.join(&rel)).ok()?.len();
            Some(TrackedFile {
                rel,
                oid: oid.to_string(),
                size,
                executable: mode == "100755",
            })
        })
        .collect()
}

fn time<T>(f: impl FnOnce() -> T) -> (T, f64) {
    let t = Instant::now();
    let v = f();
    (v, ms(t.elapsed()))
}

fn git_ok(git: &GitEnv, cwd: &Path, args: &[&str]) -> String {
    let out = git.run(cwd, 0, args).expect("spawn git");
    assert!(
        matches!(out.code, Some(0 | 1)),
        "git {args:?} exited {:?}: {}",
        out.code,
        out.stderr.trim()
    );
    out.stdout
}

/// One shadow pass; returns phase name to milliseconds.
fn shadow_pass(rig: &Rig, files: &[TrackedFile], n: usize) -> Vec<(&'static str, f64)> {
    let git = rig.git();
    let wt = rig.wts.join(format!("s{n:02}"));
    let staging = rig.wts.join(format!(".stage{n:02}"));
    let mut phases = Vec::new();
    let head = rig.head.as_str();
    let (_, t) = time(|| {
        git_ok(
            &git,
            &rig.root,
            &[
                "worktree",
                "add",
                "--no-checkout",
                "-b",
                &format!("shadow/{n}"),
                wt.to_str().unwrap(),
                head,
            ],
        )
    });
    phases.push(("git worktree add --no-checkout", t));
    let (_, t) = time(|| {
        let mut input = String::new();
        for f in files {
            input.push_str(&f.oid);
            input.push('\n');
        }
        let mut child = Command::new("git")
            .current_dir(&wt)
            .args(["cat-file", "--batch-check"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // Feed stdin from a thread: the answers fill the pipe back to us.
        let mut stdin = child.stdin.take().unwrap();
        let feeder = std::thread::spawn(move || stdin.write_all(input.as_bytes()).unwrap());
        child.wait_with_output().unwrap();
        feeder.join().unwrap();
    });
    phases.push(("git cat-file --batch-check", t));
    fs::create_dir(&staging).unwrap();
    let (_, t) = time(|| {
        let src = Dir::open(&rig.root).unwrap();
        let dst = Dir::open(&staging).unwrap();
        for f in files {
            let expect = BlobExpect {
                oid: Oid::from_hex(&f.oid).unwrap(),
                size: f.size,
                executable: f.executable,
            };
            clone_file(&src, &f.rel, &dst, &expect).expect("clone_file");
        }
    });
    phases.push(("stage: clone_file (verified) x N", t));
    let (_, t) = time(|| {
        for f in files {
            let dst = wt.join(&f.rel);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::hard_link(staging.join(&f.rel), &dst).unwrap();
        }
    });
    phases.push(("publish: create_dir_all + hard_link x N", t));
    let (_, t) = time(|| fs::remove_dir_all(&staging).unwrap());
    phases.push(("publish: remove staging tree", t));
    let (_, t) = time(|| git_ok(&git, &wt, &["read-tree", "HEAD"]));
    phases.push(("git read-tree HEAD", t));
    let (_, t) = time(|| git_ok(&git, &wt, &["ls-files", "-z"]));
    phases.push(("git ls-files -z", t));
    let (_, t) = time(|| git_ok(&git, &wt, &["update-index", "-q", "--refresh"]));
    phases.push(("git update-index --refresh", t));
    let (_, t) = time(|| git_ok(&git, &wt, &["status", "--porcelain"]));
    phases.push(("git status --porcelain", t));
    phases
}

/// Per-file costs of the primitives alone, on the source tree.
fn primitive_costs(rig: &Rig, files: &[TrackedFile], n: usize) -> Vec<(&'static str, f64)> {
    let mut out = Vec::new();
    let (_, t) = time(|| {
        for f in files {
            let _ = fs::symlink_metadata(rig.root.join(&f.rel));
        }
    });
    out.push(("lstat x N", t));
    let (_, t) = time(|| {
        let mut buf = vec![0u8; 256 * 1024];
        for f in files {
            use std::io::Read;
            if let Ok(mut h) = fs::File::open(rig.root.join(&f.rel)) {
                while h.read(&mut buf).unwrap_or(0) > 0 {}
            }
        }
    });
    out.push(("open + read + close x N", t));
    let raw = rig.wts.join(format!(".raw{n:02}"));
    fs::create_dir(&raw).unwrap();
    let (_, t) = time(|| {
        for f in files {
            let dst = raw.join(&f.rel);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            let a = CString::new(rig.root.join(&f.rel).as_os_str().as_bytes()).unwrap();
            let b = CString::new(dst.as_os_str().as_bytes()).unwrap();
            // SAFETY: NUL-terminated paths.
            assert_eq!(
                unsafe { libc::clonefile(a.as_ptr(), b.as_ptr(), CLONE_NOFOLLOW) },
                0
            );
        }
    });
    out.push(("clonefile (path, no verify) x N", t));
    let (_, t) = time(|| fs::remove_dir_all(&raw).unwrap());
    out.push(("remove cloned tree", t));
    // The stat-trust prototype, on a source whose index is old enough: it is
    // the same loop as `clone_file` without the read, hash and metadata checks.
    let git = rig.git();
    let idx = trust::read_index(&git, &rig.root).unwrap();
    let dst = rig.wts.join(format!(".trust{n:02}"));
    fs::create_dir(&dst).unwrap();
    let mut verdicts: BTreeMapCount = BTreeMapCount::default();
    let (_, t) = time(|| {
        for f in files {
            let rel = f.rel.to_string_lossy();
            let v = trust::clone_if_trusted(&idx, &rig.root, &dst, &rel, &f.oid, &mut || {})
                .expect("trusted clone");
            verdicts.add(format!("{v:?}"));
        }
    });
    out.push(("prototype: stat-trust clone x N", t));
    let _ = fs::remove_dir_all(&dst);
    out.push(("(prototype verdicts)", verdicts.total_trusted() as f64));
    out
}

#[derive(Default)]
struct BTreeMapCount(std::collections::BTreeMap<String, usize>);

impl BTreeMapCount {
    fn add(&mut self, k: String) {
        *self.0.entry(k).or_default() += 1;
    }
    fn total_trusted(&self) -> usize {
        self.0.get("Trusted").copied().unwrap_or(0)
    }
}

#[test]
#[ignore = "measurement: writes raw values; see the module comment"]
fn record_e1_stages() {
    let out = out_dir();
    let reps: usize = std::env::var("TREEPOOL_E1_PAIRS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    let sizes: Vec<usize> = std::env::var("TREEPOOL_E1_FILES")
        .ok()
        .map(|v| v.split(',').filter_map(|n| n.parse().ok()).collect())
        .unwrap_or_else(|| vec![2000, 20000]);
    for &nfiles in &sizes {
        let settle = settle_machine();
        let vol = IsolatedVolume::create(volume_mib(nfiles, 8)).expect("image");
        let rig = Rig::build(vol.mount_path(), "stages", nfiles).expect("rig");
        // Age the source's files past its index so the prototype can trust them.
        std::thread::sleep(Duration::from_millis(1100));
        git_ok(
            &rig.git(),
            &rig.root,
            &["update-index", "-q", "--really-refresh"],
        );
        git_ok(
            &rig.git(),
            &rig.root,
            &["update-index", "--chmod=+x", "scripts/run.sh"],
        );
        let files = tracked_files(&rig);
        for rep in 0..reps {
            let load = load1();
            let mut rec = json!({
                "kind": "stages",
                "files": nfiles,
                "tracked_regular": files.len(),
                "rep": rep,
                "load1_start": settle.load,
                "load1_rep": load,
                "noisy": !settle.settled,
            });
            let phases: Vec<(&str, f64)> = shadow_pass(&rig, &files, rep)
                .into_iter()
                .chain(primitive_costs(&rig, &files, rep))
                .collect();
            let obj = rec.as_object_mut().unwrap();
            let mut m = serde_json::Map::new();
            for (k, v) in &phases {
                m.insert((*k).to_string(), json!(round1(*v)));
            }
            obj.insert("phases_ms".into(), Value::Object(m));
            eprintln!("stages files={nfiles} rep={rep} load1={load:?}");
            for (k, v) in &phases {
                eprintln!("    {k:<45} {v:>10.1}");
            }
            if let Some(dir) = &out {
                append_jsonl(dir, "stages.jsonl", &rec);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Where `clone_file` spends its time: external sampling
// ---------------------------------------------------------------------------
//
// `sample` (a macOS tool, no privilege for a process of one's own user) takes
// stack samples of this process every millisecond while one thread runs
// `clone_file` over a tree in a loop. The raw report is committed; the summary
// is read from its "Sort by top of stack" section.

#[test]
#[ignore = "measurement: writes raw values; see the module comment"]
fn record_e1_sample() {
    let Some(out) = out_dir() else {
        eprintln!("TREEPOOL_E1_OUT is not set: nothing to write");
        return;
    };
    let nfiles: usize = std::env::var("TREEPOOL_E1_FILES")
        .ok()
        .and_then(|v| v.split(',').next().and_then(|n| n.parse().ok()))
        .unwrap_or(2000);
    let seconds = 6u64;
    let settle = settle_machine();
    let vol = IsolatedVolume::create(volume_mib(nfiles, 8)).expect("image");
    let rig = Rig::build(vol.mount_path(), "sample", nfiles).expect("rig");
    let files = tracked_files(&rig);
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let done_passes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let worker = {
        let (stop, done_passes) = (stop.clone(), done_passes.clone());
        let (root, wts, files) = (rig.root.clone(), rig.wts.clone(), files.clone());
        std::thread::Builder::new()
            .name("e1-clone-file-loop".into())
            .spawn(move || {
                let src = Dir::open(&root).unwrap();
                let mut n = 0;
                while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                    let staging = wts.join(format!(".s{n}"));
                    fs::create_dir(&staging).unwrap();
                    let dst = Dir::open(&staging).unwrap();
                    for f in &files {
                        let expect = BlobExpect {
                            oid: Oid::from_hex(&f.oid).unwrap(),
                            size: f.size,
                            executable: f.executable,
                        };
                        clone_file(&src, &f.rel, &dst, &expect).unwrap();
                    }
                    fs::remove_dir_all(&staging).unwrap();
                    done_passes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    n += 1;
                }
            })
            .unwrap()
    };
    std::thread::sleep(Duration::from_millis(500));
    let report = out.join(format!("sample-clone-file-{nfiles}.txt"));
    let status = Command::new("sample")
        .arg(std::process::id().to_string())
        .arg(seconds.to_string())
        .arg("1")
        .arg("-file")
        .arg(&report)
        .output()
        .expect("run sample");
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    worker.join().unwrap();
    assert!(
        status.status.success(),
        "sample failed: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    append_jsonl(
        &out,
        "sample.jsonl",
        &json!({
            "kind": "sample",
            "files": nfiles,
            "seconds": seconds,
            "interval_ms": 1,
            "passes_completed": done_passes.load(std::sync::atomic::Ordering::SeqCst),
            "load1_start": settle.load,
            "noisy": !settle.settled,
            "report": report.file_name().unwrap().to_string_lossy(),
        }),
    );
}

// ---------------------------------------------------------------------------
// Summary: raw JSONL to tables (arithmetic on the committed data only)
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

fn cell(values: &[f64]) -> String {
    match (median(values), range(values)) {
        (Some(m), Some((lo, hi))) => format!("{m:.0} [{lo:.0} to {hi:.0}]"),
        _ => "n/a".into(),
    }
}

fn cell2(values: &[f64]) -> String {
    match (median(values), range(values)) {
        (Some(m), Some((lo, hi))) => format!("{m:.2} [{lo:.2} to {hi:.2}]"),
        _ => "n/a".into(),
    }
}

/// One pair's figure for one arm: the median of its samples (width 1: the
/// median of the sequential adds; width 10: the median over the 10 agents).
fn pair_median(r: &Value) -> Option<f64> {
    median(&floats(&r["latency_ms"]))
}

/// The line-2 rule of Gate 1: at most max(1.5 x plain, plain + 250 ms).
fn line2_limit(plain_ms: f64) -> f64 {
    (plain_ms * 1.5).max(plain_ms + 250.0)
}

fn summarize_latency(records: &[Value], out: &mut String) {
    use std::collections::BTreeMap;
    let mut keys: BTreeMap<(u64, u64, u64, String), Vec<&Value>> = BTreeMap::new();
    for r in records {
        keys.entry((
            r["file_bytes"].as_u64().unwrap_or(2048),
            r["files"].as_u64().unwrap_or(0),
            r["width"].as_u64().unwrap_or(0),
            r["set"].as_str().unwrap_or("").to_string(),
        ))
        .or_default()
        .push(r);
    }
    for ((bytes, files, width, _set), rs) in keys {
        let sets: std::collections::BTreeSet<&str> =
            rs.iter().filter_map(|r| r["set"].as_str()).collect();
        out.push_str(&format!(
            "\n### {files} files of {bytes} bytes, width {width} (sets: {})\n\n",
            sets.into_iter().collect::<Vec<_>>().join(", ")
        ));
        out.push_str("| Arm | Pairs (noisy) | Median ready per pair, ms | Last agent ready, ms | First add / later adds, ms | Ratio to plain, per pair | Meets line 2 (pairs) | F_FULLFSYNC per request | fullsync ms per request | Lock wait ms per request | Load1 at pair start | Load1 after arm, max |\n|---|---|---|---|---|---|---|---|---|---|---|---|\n");
        let arms = ["plain", "clone", "clone_nosync", "spike_native"];
        for arm in arms {
            let mine: Vec<&&Value> = rs.iter().filter(|r| r["arm"] == arm).collect();
            if mine.is_empty() {
                continue;
            }
            let noisy = mine.iter().filter(|r| r["noisy"] == true).count();
            let per_pair: Vec<f64> = mine.iter().filter_map(|r| pair_median(r)).collect();
            let last: Vec<f64> = mine
                .iter()
                .filter_map(|r| range(&floats(&r["latency_ms"])).map(|x| x.1))
                .collect();
            let first: Vec<f64> = mine
                .iter()
                .filter_map(|r| floats(&r["latency_ms"]).first().copied())
                .collect();
            let later: Vec<f64> = mine
                .iter()
                .filter_map(|r| {
                    median(
                        &floats(&r["latency_ms"])
                            .into_iter()
                            .skip(1)
                            .collect::<Vec<_>>(),
                    )
                })
                .collect();
            let (mut ratios, mut passes, mut total) = (Vec::new(), 0, 0);
            for r in &mine {
                let plain = rs.iter().find(|p| {
                    p["arm"] == "plain" && p["pair"] == r["pair"] && p["set"] == r["set"]
                });
                if let (Some(p), Some(m)) = (plain.and_then(|p| pair_median(p)), pair_median(r)) {
                    if arm != "plain" {
                        ratios.push(m / p);
                        total += 1;
                        if m <= line2_limit(p) {
                            passes += 1;
                        }
                    }
                }
            }
            let n = mine.len() as f64;
            let sum = |k: &str| {
                mine.iter()
                    .filter_map(|r| r["sync"][k].as_f64())
                    .sum::<f64>()
            };
            let reqs = if width == 1 {
                floats(&mine[0]["latency_ms"]).len() as f64
            } else {
                width as f64
            };
            let sync_cols = if mine[0]["sync"].is_null() {
                "n/a | n/a | n/a".to_string()
            } else {
                format!(
                    "{:.1} | {:.1} | {:.1}",
                    sum("fullsync_calls") / n / reqs,
                    sum("fullsync_ms") / n / reqs,
                    sum("flock_wait_ms") / n / reqs
                )
            };
            let loads: Vec<f64> = mine
                .iter()
                .filter_map(|r| r["load1_pair_start"].as_f64())
                .collect();
            let after_max = mine
                .iter()
                .filter_map(|r| r["load1_after_arm"].as_f64())
                .fold(0.0, f64::max);
            out.push_str(&format!(
                "| {arm} | {} ({noisy}) | {} | {} | {} / {} | {} | {} | {} | {} | {after_max:.1} |\n",
                mine.len(),
                cell(&per_pair),
                cell(&last),
                cell(&first),
                cell(&later),
                if arm == "plain" {
                    "1.00".into()
                } else {
                    cell2(&ratios)
                },
                if arm == "plain" {
                    "n/a".into()
                } else {
                    format!("{passes} of {total}")
                },
                sync_cols,
                cell2(&loads),
            ));
        }
        let clean_bad = rs
            .iter()
            .filter(|r| {
                floats(&r["latency_ms"]).len()
                    != r["clean"]
                        .as_array()
                        .map_or(0, |c| c.iter().filter(|b| **b == true).count())
            })
            .count();
        out.push_str(&format!(
            "\nRuns where some creation was not clean or failed: {clean_bad} of {}.\n",
            rs.len()
        ));
    }
}

/// The harness reproduces itself: for every (shape, width, arm) with a second,
/// independent set named `repeat`, compare the median of the per-pair medians.
fn summarize_repeat(records: &[Value], out: &mut String) {
    use std::collections::BTreeMap;
    let mut by: BTreeMap<(u64, u64, u64, String, String), Vec<f64>> = BTreeMap::new();
    for r in records {
        if let Some(m) = pair_median(r) {
            by.entry((
                r["file_bytes"].as_u64().unwrap_or(2048),
                r["files"].as_u64().unwrap_or(0),
                r["width"].as_u64().unwrap_or(0),
                r["arm"].as_str().unwrap_or("").to_string(),
                r["set"].as_str().unwrap_or("").to_string(),
            ))
            .or_default()
            .push(m);
        }
    }
    let tolerance = 0.15;
    out.push_str(&format!(
        "\n## Does the harness reproduce itself?\n\nMedian of the per-pair medians of the set `main` against the independent set `repeat` (same recipe, run later). Reproduced when they differ by at most {:.0}% of the larger.\n\n| Files x bytes | Width | Arm | Repeat set | main, ms | repeat, ms | Difference | Reproduced |\n|---|---|---|---|---|---|---|---|\n",
        tolerance * 100.0
    ));
    let noisy_sets: std::collections::BTreeSet<(String, u64, u64, u64)> = records
        .iter()
        .filter(|r| r["noisy"] == true)
        .map(|r| {
            (
                r["set"].as_str().unwrap_or("").to_string(),
                r["file_bytes"].as_u64().unwrap_or(2048),
                r["files"].as_u64().unwrap_or(0),
                r["width"].as_u64().unwrap_or(0),
            )
        })
        .collect();
    for ((bytes, files, width, arm, set), v) in &by {
        if set != "main" {
            continue;
        }
        for ((b2, f2, w2, a2, other), w) in &by {
            if !other.starts_with("repeat") || (b2, f2, w2, a2) != (bytes, files, width, arm) {
                continue;
            }
            let (a, b) = (median(v).unwrap(), median(w).unwrap());
            let noisy = noisy_sets.contains(&(other.clone(), *bytes, *files, *width));
            out.push_str(&format!(
                "| {files} x {bytes} | {width} | {arm} | {other}{} | {a:.0} | {b:.0} | {:.1}% | {} |\n",
                if noisy { " (some pairs noisy)" } else { "" },
                100.0 * (a - b).abs() / a.max(b),
                if reproduces(a, b, tolerance) { "yes" } else { "no" }
            ));
        }
    }
}

/// Profile and stage records carry no byte size; the two shapes recorded are
/// told apart by file count (20 files is the 8 MiB large shape).
fn shape_label(files: u64) -> String {
    if files <= 100 {
        format!("{files} files of 8 MiB (the spike's large shape)")
    } else {
        format!("{files} files of 2 KiB")
    }
}

fn summarize_profile(records: &[Value], out: &mut String) {
    use std::collections::BTreeMap;
    out.push_str("\n## Journal timeline, width 1 (one creation per image)\n\nEach row is the time between two journal lines as the poller saw them appear (a line is visible when written; its `F_FULLFSYNC` follows). Medians over the repeats. The wrapped runs also stamp every Git process; the unwrapped runs do not, and are the reference for the total.\n");
    let mut by_size: BTreeMap<u64, Vec<&Value>> = BTreeMap::new();
    for r in records.iter().filter(|r| r["width"] == 1) {
        by_size
            .entry(r["files"].as_u64().unwrap_or(0))
            .or_default()
            .push(r);
    }
    for (files, rs) in by_size {
        for wrapped in [false, true] {
            let mine: Vec<&&Value> = rs.iter().filter(|r| r["wrapped"] == wrapped).collect();
            if mine.is_empty() {
                continue;
            }
            out.push_str(&format!(
                "\n### {}, {} ({} runs, {} noisy)\n\n| Interval | ms (median [range]) | Share of ready | Git ms inside |\n|---|---|---|---|\n",
                shape_label(files),
                if wrapped { "wrapped (Git stamped)" } else { "unwrapped" },
                mine.len(),
                mine.iter().filter(|r| r["noisy"] == true).count()
            ));
            let mut rows: Vec<(String, Vec<f64>, Vec<f64>)> = Vec::new();
            let mut totals = Vec::new();
            for r in &mine {
                let req = &r["requests"][0];
                totals.push(req["ready_ms"].as_f64().unwrap_or(0.0));
                for (i, iv) in req["intervals"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .enumerate()
                {
                    let name = format!(
                        "{} to {}",
                        iv["from"].as_str().unwrap_or(""),
                        iv["to"].as_str().unwrap_or("")
                    );
                    if rows.len() <= i {
                        rows.push((name, Vec::new(), Vec::new()));
                    }
                    rows[i].1.push(iv["ms"].as_f64().unwrap_or(0.0));
                    rows[i].2.push(iv["git_ms"].as_f64().unwrap_or(0.0));
                }
            }
            let total = median(&totals).unwrap_or(f64::NAN);
            for (name, ms_, git) in rows {
                out.push_str(&format!(
                    "| {name} | {} | {:.0}% | {} |\n",
                    cell(&ms_),
                    100.0 * median(&ms_).unwrap_or(0.0) / total,
                    if wrapped { cell(&git) } else { "n/a".into() }
                ));
            }
            out.push_str(&format!(
                "| **request to first clean status** | {} | 100% | |\n",
                cell(&totals)
            ));
            let procs: Vec<f64> = mine
                .iter()
                .filter_map(|r| r["git_processes"].as_f64())
                .collect();
            if wrapped {
                out.push_str(&format!(
                    "\nGit processes started per creation: {}.\n",
                    cell(&procs)
                ));
            }
            let fs_calls: Vec<f64> = mine
                .iter()
                .filter_map(|r| r["sync"]["fullsync_calls"].as_f64())
                .collect();
            let fs_ms: Vec<f64> = mine
                .iter()
                .filter_map(|r| r["sync"]["fullsync_ms_total"].as_f64())
                .collect();
            out.push_str(&format!(
                "`F_FULLFSYNC` calls per creation: {}; time in them, ms: {}.\n",
                cell(&fs_calls),
                cell(&fs_ms)
            ));
        }
    }
    out.push_str("\n## Burst totals, width 10 (journal lock and syncs, whole burst)\n\n| Files | Wrapped | Runs | Wall ms | F_FULLFSYNC calls | Time inside F_FULLFSYNC, ms (summed over threads) | Journal lock wait, ms (summed over threads) |\n|---|---|---|---|---|---|---|\n");
    let mut wide: BTreeMap<(u64, bool), Vec<&Value>> = BTreeMap::new();
    for r in records
        .iter()
        .filter(|r| r["width"].as_u64().unwrap_or(0) > 1)
    {
        wide.entry((r["files"].as_u64().unwrap_or(0), r["wrapped"] == true))
            .or_default()
            .push(r);
    }
    for ((files, wrapped), rs) in wide {
        let col = |k: &str| {
            cell(
                &rs.iter()
                    .filter_map(|r| r["sync"][k].as_f64())
                    .collect::<Vec<_>>(),
            )
        };
        out.push_str(&format!(
            "| {files} | {wrapped} | {} | {} | {} | {} | {} |\n",
            rs.len(),
            cell(
                &rs.iter()
                    .filter_map(|r| r["wall_ms"].as_f64())
                    .collect::<Vec<_>>()
            ),
            col("fullsync_calls"),
            col("fullsync_ms_total"),
            col("flock_wait_ms_total"),
        ));
    }
}

fn summarize_stages(records: &[Value], out: &mut String) {
    use std::collections::BTreeMap;
    out.push_str("\n## Stage split: phases of a shadow pipeline, outside the backend\n\nMedians over repeats, ms. Source tree is the repository's own worktree. The \"verified clone\" is `primitive::clone_file` (open, clone, read, hash, metadata checks). The prototype is the stat-trust clone below; it skips the read, the hash and E23's metadata checks, so it is a bound on what trusting a stat can save, not a like-for-like replacement.\n");
    let mut by_size: BTreeMap<u64, Vec<&Value>> = BTreeMap::new();
    for r in records {
        by_size
            .entry(r["files"].as_u64().unwrap_or(0))
            .or_default()
            .push(r);
    }
    for (files, rs) in by_size {
        out.push_str(&format!(
            "\n### {} ({} repeats, {} noisy)\n\n| Phase | ms (median [range]) | ms per file |\n|---|---|---|\n",
            shape_label(files),
            rs.len(),
            rs.iter().filter(|r| r["noisy"] == true).count()
        ));
        // Fixed order: the backend's order first, then the primitives.
        const ORDER: [&str; 14] = [
            "git worktree add --no-checkout",
            "git cat-file --batch-check",
            "stage: clone_file (verified) x N",
            "publish: create_dir_all + hard_link x N",
            "publish: remove staging tree",
            "git read-tree HEAD",
            "git ls-files -z",
            "git update-index --refresh",
            "git status --porcelain",
            "lstat x N",
            "open + read + close x N",
            "clonefile (path, no verify) x N",
            "remove cloned tree",
            "prototype: stat-trust clone x N",
        ];
        let mut shadow_total = 0.0;
        for (i, name) in ORDER.iter().enumerate() {
            let vals: Vec<f64> = rs
                .iter()
                .filter_map(|r| r["phases_ms"][*name].as_f64())
                .collect();
            let m = median(&vals).unwrap_or(0.0);
            let per_file = if name.contains("x N") || name.contains("tree") {
                format!("{:.3}", m / files as f64)
            } else {
                String::new()
            };
            if i < 9 {
                shadow_total += m;
            }
            out.push_str(&format!("| {name} | {} | {per_file} |\n", cell(&vals)));
        }
        out.push_str(&format!(
            "\nSum of the shadow pipeline's phases (register to status): {shadow_total:.0} ms.\n"
        ));
    }
}

#[test]
#[ignore = "reads raw data and writes summary.md; set TREEPOOL_E1_OUT"]
fn summarize_e1() {
    let Some(dir) = out_dir() else {
        eprintln!("TREEPOOL_E1_OUT is not set: nothing to summarize");
        return;
    };
    let mut out = String::from("# E1 raw-data summary\n\nGenerated by `summarize_e1` in `crates/conformance/tests/latency.rs` from the JSONL files in this directory. Arithmetic only: medians and ranges over the recorded runs.\n\n## Latency: request to first clean `git status`\n");
    let latency = read_jsonl(&dir.join("latency.jsonl"));
    summarize_latency(&latency, &mut out);
    summarize_repeat(&latency, &mut out);
    summarize_profile(&read_jsonl(&dir.join("profile.jsonl")), &mut out);
    summarize_stages(&read_jsonl(&dir.join("stages.jsonl")), &mut out);
    fs::write(dir.join("summary.md"), out).expect("write summary");
}

#[test]
fn line2_limit_is_the_larger_of_the_two_allowances() {
    assert_eq!(line2_limit(100.0), 350.0); // plain + 250 beats 1.5x
    assert_eq!(line2_limit(1000.0), 1500.0); // 1.5x beats plain + 250
    assert_eq!(line2_limit(500.0), 750.0); // equal at 500
}
