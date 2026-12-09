//! E15: indexer load during a 10-wide creation burst (backlog v2 item E15).
//!
//! Samples the CPU time of Spotlight (`mds`, `mds_stores`, `mdworker*`), the
//! FSEvents daemon and any other process, from outside, with `ps` as the
//! current user (no `sudo`, no `powermetrics`), while the 1.8r burst runs on
//! the clone arm and on plain Git. The burst is the harness's own
//! (`tadpole_conformance::swarm`), not a copy of it.
//!
//! Two locations: an isolated APFS image mounted with `-nobrowse` (the 1.8r
//! setup) and a disposable directory on the user's data volume. Each is run
//! with and without a `.metadata_never_index` marker. The default tests check
//! the sampler and the window arithmetic. The measurement is the ignored
//! `record_e15`:
//!
//! ```text
//! TREEPOOL_E15_OUT=docs/gates/data/e15 \
//!   cargo test --release -p tadpole-conformance --test indexer record_e15 -- --ignored --nocapture --test-threads=1
//! ```
//!
//! What this cannot see, on purpose: processes that start and exit between two
//! samples lose their CPU (a lower bound for short-lived helpers), and CPU time
//! is not the same as I/O wait. The sampler's own `ps` is a cost on a loaded
//! machine; it is a separate process and shows up as `ps` in the harness list.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::json;
use tadpole_conformance::fixtures::{FixtureKind, Scale};
use tadpole_conformance::physical::{IsolatedVolume, REQUIRE_VOLUME_ENV};
use tadpole_conformance::runner::{FixtureName, ScaleName};
use tadpole_conformance::swarm::{
    clone_backend, median, run_s3_with, Arm, ArmMetrics, ArmOrder, ArmVolumes, BurstSpec,
    ScenarioReport,
};
use tadpole_core::backend::{JournalReader, StorageBackend};
use tadpole_core::types::{
    BackendError, BackendId, Candidate, Capability, CreateOutcome, CreateRequest, Expectation,
    ReclaimEstimate, RecoveryReport, ReleaseReport, ReshareOutcome, ViewHandle, ViewReport,
};

// ---------------------------------------------------------------------------
// Parsing `ps` output
// ---------------------------------------------------------------------------

/// One process at one instant: accumulated CPU time in centiseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Proc {
    pid: u32,
    name: String,
    cpu_cs: u64,
}

/// `ps -o time` text to centiseconds. Accepts `SS.cc`, `MM:SS.cc`,
/// `HH:MM:SS.cc` and `D-HH:MM:SS.cc`.
fn parse_cpu_time(text: &str) -> Option<u64> {
    let text = text.trim();
    let (days, rest) = match text.split_once('-') {
        Some((d, r)) => (d.parse::<u64>().ok()?, r),
        None => (0, text),
    };
    let (clock, frac) = match rest.split_once('.') {
        Some((c, f)) => (c, f),
        None => (rest, "0"),
    };
    // Hundredths: pad or cut the fraction to two digits.
    let hundredths: u64 = format!("{frac:0<2}")[..2].parse().ok()?;
    let mut secs = 0u64;
    let parts: Vec<&str> = clock.split(':').collect();
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    for p in &parts {
        secs = secs * 60 + p.parse::<u64>().ok()?;
    }
    Some((days * 86_400 + secs) * 100 + hundredths)
}

/// Output of `ps -axo pid=,time=,ucomm=`. Lines that do not parse are skipped.
fn parse_ps(text: &str) -> Vec<Proc> {
    text.lines()
        .filter_map(|line| {
            let mut it = line.split_whitespace();
            let pid = it.next()?.parse().ok()?;
            let cpu_cs = parse_cpu_time(it.next()?)?;
            let name = it.collect::<Vec<_>>().join(" ");
            (!name.is_empty()).then_some(Proc { pid, name, cpu_cs })
        })
        .collect()
}

/// The watched group a process name belongs to, if any.
fn group_of(name: &str) -> Option<&'static str> {
    Some(match name {
        "mds" => "mds",
        "mds_stores" => "mds_stores",
        "fseventsd" => "fseventsd",
        "corespotlightd" => "corespotlightd",
        "spotlightknowledged" => "spotlightknowledged",
        "backupd" => "backupd",
        "kernel_task" => "kernel_task",
        n if n.starts_with("mdworker") => "mdworker",
        _ => return None,
    })
}

const GROUPS: [&str; 8] = [
    "mds",
    "mds_stores",
    "mdworker",
    "fseventsd",
    "corespotlightd",
    "spotlightknowledged",
    "backupd",
    "kernel_task",
];

/// Processes the burst itself runs: Git children, this test binary, and the
/// sampler's `ps`. They are listed apart from background processes.
fn is_harness(name: &str, exe: &str) -> bool {
    name == "git"
        || name.starts_with("git-")
        || name == "ps"
        || (!name.is_empty() && exe.starts_with(name))
}

// ---------------------------------------------------------------------------
// Samples and windows
// ---------------------------------------------------------------------------

/// CPU used since the previous sample. Deltas are per process id; a process
/// that appeared since the last sample counts in full, one that exited loses
/// what it used since (a lower bound).
#[derive(Debug, Clone, PartialEq)]
struct Sample {
    /// Milliseconds since the sampler started, when `ps` returned.
    t_ms: f64,
    /// Milliseconds since the previous sample.
    dt_ms: f64,
    /// One-minute load average (`getloadavg`) at this sample.
    load1: f64,
    /// Centiseconds per watched group; every group is present in every sample.
    groups: BTreeMap<String, u64>,
    /// Centiseconds by process name for names with at least 5 cs (50 ms) in
    /// this interval, harness processes included.
    active: Vec<(String, u64)>,
    /// Centiseconds of every process together.
    all_cs: u64,
}

/// Per-process deltas between two snapshots, as a sample's payload.
fn delta_sample(
    prev: &HashMap<u32, u64>,
    now: &[Proc],
    t_ms: f64,
    dt_ms: f64,
    load1: f64,
) -> Sample {
    let mut groups: BTreeMap<String, u64> = GROUPS.iter().map(|g| ((*g).to_string(), 0)).collect();
    let mut by_name: BTreeMap<&str, u64> = BTreeMap::new();
    let mut all_cs = 0;
    for p in now {
        let before = prev.get(&p.pid).copied().unwrap_or(0);
        // A smaller value means the id was reused by a new process.
        let d = if p.cpu_cs >= before {
            p.cpu_cs - before
        } else {
            p.cpu_cs
        };
        all_cs += d;
        if let Some(g) = group_of(&p.name) {
            *groups.entry(g.to_string()).or_default() += d;
        }
        *by_name.entry(&p.name).or_default() += d;
    }
    let active = by_name
        .into_iter()
        .filter(|(_, d)| *d >= 5)
        .map(|(n, d)| (n.to_string(), d))
        .collect();
    Sample {
        t_ms,
        dt_ms,
        load1,
        groups,
        active,
        all_cs,
    }
}

/// CPU of one group over a window.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct GroupStat {
    /// CPU milliseconds in the window.
    cpu_ms: f64,
    /// Mean of one core, percent, over the covered time.
    mean_pct: f64,
    /// Largest single interval, percent of one core.
    peak_pct: f64,
}

#[derive(Debug, Clone, PartialEq, Default)]
struct WindowStats {
    /// Samples inside the window.
    samples: usize,
    /// Time the samples cover, ms. Not the window length: the sampler's
    /// resolution is its interval.
    covered_ms: f64,
    groups: BTreeMap<String, GroupStat>,
    /// Background processes (not the harness) by CPU ms, largest first.
    top: Vec<(String, f64)>,
    /// CPU ms of the harness (git, this test binary, `ps`).
    harness_cpu_ms: f64,
    /// CPU ms of every process together.
    all_cpu_ms: f64,
    load_mean: f64,
    load_max: f64,
}

/// Statistics over samples with `start_ms < t_ms <= end_ms`.
fn window_stats(samples: &[Sample], start_ms: f64, end_ms: f64, exe: &str) -> WindowStats {
    let inside: Vec<&Sample> = samples
        .iter()
        .filter(|s| s.t_ms > start_ms && s.t_ms <= end_ms)
        .collect();
    let mut w = WindowStats {
        samples: inside.len(),
        ..WindowStats::default()
    };
    if inside.is_empty() {
        return w;
    }
    w.covered_ms = inside.iter().map(|s| s.dt_ms).sum();
    let mut names: BTreeMap<String, u64> = BTreeMap::new();
    for g in GROUPS {
        let mut cs = 0u64;
        let mut peak = 0f64;
        for s in &inside {
            let d = s.groups.get(g).copied().unwrap_or(0);
            cs += d;
            if s.dt_ms > 0.0 {
                peak = peak.max(d as f64 * 10.0 / s.dt_ms * 100.0);
            }
        }
        let cpu_ms = cs as f64 * 10.0;
        w.groups.insert(
            g.to_string(),
            GroupStat {
                cpu_ms,
                mean_pct: if w.covered_ms > 0.0 {
                    cpu_ms / w.covered_ms * 100.0
                } else {
                    0.0
                },
                peak_pct: peak,
            },
        );
    }
    for s in &inside {
        for (n, d) in &s.active {
            *names.entry(n.clone()).or_default() += d;
        }
        w.all_cpu_ms += s.all_cs as f64 * 10.0;
    }
    for (n, d) in names {
        if is_harness(&n, exe) {
            w.harness_cpu_ms += d as f64 * 10.0;
        } else {
            w.top.push((n, d as f64 * 10.0));
        }
    }
    w.top
        .sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    w.top.truncate(8);
    w.load_mean = inside.iter().map(|s| s.load1).sum::<f64>() / inside.len() as f64;
    w.load_max = inside.iter().map(|s| s.load1).fold(0.0, f64::max);
    w
}

// ---------------------------------------------------------------------------
// The sampler
// ---------------------------------------------------------------------------

fn load1() -> f64 {
    let mut l = [0f64; 3];
    // SAFETY: a valid buffer of three doubles.
    if unsafe { libc::getloadavg(l.as_mut_ptr(), 3) } < 1 {
        return f64::NAN;
    }
    l[0]
}

fn ps_snapshot() -> Option<Vec<Proc>> {
    let out = Command::new("ps")
        .args(["-axo", "pid=,time=,ucomm="])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| parse_ps(&String::from_utf8_lossy(&out.stdout)))
}

struct Sampler {
    epoch: Instant,
    stop: Arc<AtomicBool>,
    /// Samples taken so far, readable while the sampler runs.
    count: Arc<AtomicUsize>,
    handle: JoinHandle<Vec<Sample>>,
}

impl Sampler {
    fn start(interval: Duration) -> Sampler {
        Sampler::start_with(interval, ps_snapshot)
    }

    /// `start` with the process snapshot injected, so a test can make it slow
    /// the way `ps` is on a loaded runner.
    fn start_with(interval: Duration, snapshot: fn() -> Option<Vec<Proc>>) -> Sampler {
        let epoch = Instant::now();
        let stop = Arc::new(AtomicBool::new(false));
        let count = Arc::new(AtomicUsize::new(0));
        let (flag, taken) = (Arc::clone(&stop), Arc::clone(&count));
        let handle = std::thread::spawn(move || {
            let mut out = Vec::new();
            let mut prev: Option<(HashMap<u32, u64>, f64)> = None;
            loop {
                let last = flag.load(Ordering::SeqCst);
                if let Some(now) = snapshot() {
                    let t_ms = epoch.elapsed().as_secs_f64() * 1000.0;
                    if let Some((before, t0)) = &prev {
                        out.push(delta_sample(before, &now, t_ms, t_ms - t0, load1()));
                        taken.store(out.len(), Ordering::SeqCst);
                    }
                    prev = Some((now.iter().map(|p| (p.pid, p.cpu_cs)).collect(), t_ms));
                }
                if last {
                    break;
                }
                std::thread::sleep(interval);
            }
            out
        });
        Sampler {
            epoch,
            stop,
            count,
            handle,
        }
    }

    fn samples_so_far(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }

    fn ms(&self, at: Instant) -> f64 {
        at.saturating_duration_since(self.epoch).as_secs_f64() * 1000.0
    }

    fn now_ms(&self) -> f64 {
        self.ms(Instant::now())
    }

    fn finish(self) -> Vec<Sample> {
        self.stop.store(true, Ordering::SeqCst);
        self.handle.join().expect("sampler thread")
    }
}

/// How long a run waits past its baseline for the sampler to take the samples
/// the baseline needs. [PROPOSED], not measured: far above what a `ps` snapshot
/// costs (about 25 ms here, much more on a loaded runner); if it is ever spent
/// the run says so by having too few samples, it is never padded.
const BASELINE_CAP: Duration = Duration::from_secs(30);

/// Sleeps for `baseline`, then keeps waiting (at most `cap` more) until the
/// sampler has taken `min_samples`, and returns the window end in ms. Samples
/// need two process snapshots each and a snapshot is slow on a loaded machine,
/// so a fixed sleep alone can end the baseline before it has any.
fn baseline_until(
    sampler: &Sampler,
    baseline: Duration,
    min_samples: usize,
    cap: Duration,
    interval: Duration,
) -> f64 {
    let started = Instant::now();
    baseline_until_on(
        sampler,
        baseline,
        min_samples,
        cap,
        interval,
        &|| started.elapsed(),
        &std::thread::sleep,
    )
}

/// [`baseline_until`] on a given clock: `now` is the time since an arbitrary origin and
/// `sleep` waits. A test passes a virtual one, so the cap can be proved from how many
/// polls were made, never from how long a loaded machine took.
fn baseline_until_on(
    sampler: &Sampler,
    baseline: Duration,
    min_samples: usize,
    cap: Duration,
    interval: Duration,
    now: &dyn Fn() -> Duration,
    sleep: &dyn Fn(Duration),
) -> f64 {
    sleep(baseline);
    let waited = now();
    while sampler.samples_so_far() < min_samples && now() - waited < cap {
        sleep(interval);
    }
    sampler.now_ms()
}

// ---------------------------------------------------------------------------
// Marking where each arm's burst began
// ---------------------------------------------------------------------------

/// Wraps the clone backend and notes when the first create call began and when
/// the last one returned, so the sampler's series can be cut at the burst.
struct Timed<'a> {
    inner: &'a dyn StorageBackend,
    first_call: Mutex<Option<Instant>>,
}

impl StorageBackend for Timed<'_> {
    fn id(&self) -> BackendId {
        self.inner.id()
    }
    fn probe(&self, volume: &Path) -> Result<Capability, BackendError> {
        self.inner.probe(volume)
    }
    fn create_view(&self, req: &CreateRequest) -> Result<CreateOutcome, BackendError> {
        self.first_call
            .lock()
            .unwrap()
            .get_or_insert_with(Instant::now);
        self.inner.create_view(req)
    }
    fn inspect(&self, view: &ViewHandle) -> Result<ViewReport, BackendError> {
        self.inner.inspect(view)
    }
    fn reshare_candidates(&self, view: &ViewHandle) -> Result<Vec<Candidate>, BackendError> {
        self.inner.reshare_candidates(view)
    }
    fn reshare(&self, c: &Candidate, exp: &Expectation) -> Result<ReshareOutcome, BackendError> {
        self.inner.reshare(c, exp)
    }
    fn estimate_reclaim(&self, view: &ViewHandle) -> Result<ReclaimEstimate, BackendError> {
        self.inner.estimate_reclaim(view)
    }
    fn release(&self, view: &ViewHandle) -> Result<ReleaseReport, BackendError> {
        self.inner.release(view)
    }
    fn recover(&self, journal: &dyn JournalReader) -> Result<RecoveryReport, BackendError> {
        self.inner.recover(journal)
    }
}

/// Polls for `path` to exist and returns the instant it first did.
fn watch_for(path: PathBuf, stop: Arc<AtomicBool>) -> JoinHandle<Option<Instant>> {
    std::thread::spawn(move || loop {
        if path.exists() {
            return Some(Instant::now());
        }
        if stop.load(Ordering::SeqCst) {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    })
}

// ---------------------------------------------------------------------------
// Load gate
// ---------------------------------------------------------------------------

/// Outcome of waiting for the machine to quiet down before a timed run.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Gate {
    load_at_start: f64,
    load_at_release: f64,
    waited_s: f64,
    /// True when the wait ran out with the load still at the limit.
    noisy: bool,
}

const LOAD_LIMIT: f64 = 4.0;

/// A load below the limit. An unreadable load (NaN) is never quiet.
fn quiet(load: f64) -> bool {
    load < LOAD_LIMIT
}

/// Waits up to `max_wait` for `read()` to fall below `LOAD_LIMIT`, checking
/// every `step`. `sleep` is injected so the logic can be tested without time.
fn gate_with(
    mut read: impl FnMut() -> f64,
    mut sleep: impl FnMut(Duration),
    max_wait: Duration,
    step: Duration,
) -> Gate {
    let start = read();
    let (mut now, mut waited) = (start, Duration::ZERO);
    while !quiet(now) && waited < max_wait {
        sleep(step);
        waited += step;
        now = read();
    }
    Gate {
        load_at_start: start,
        load_at_release: now,
        waited_s: waited.as_secs_f64(),
        noisy: !quiet(now),
    }
}

fn gate() -> Gate {
    gate_with(
        load1,
        std::thread::sleep,
        Duration::from_secs(300),
        Duration::from_secs(10),
    )
}

// ---------------------------------------------------------------------------
// One run
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Location {
    /// A fresh 1 GiB APFS image mounted with `-nobrowse` in the temp dir (the
    /// 1.8r setup). The marker is at the volume root.
    Image,
    /// A disposable directory under the user's home, on the data volume where
    /// real worktrees live. The marker is a file in that directory (a folder
    /// marker: whether Spotlight honours one is part of what is measured).
    HomeDir,
    /// A disposable directory in the system temp dir. Smoke test only.
    TempDir,
}

impl Location {
    fn label(self) -> &'static str {
        match self {
            Location::Image => "image",
            Location::HomeDir => "home-dir",
            Location::TempDir => "temp-dir",
        }
    }
}

/// Removes a directory tree on drop, including on a panic.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// How long each phase of a run lasts.
#[derive(Debug, Clone, Copy)]
struct Timing {
    baseline: Duration,
    settle: Duration,
    tail: Duration,
    interval: Duration,
    /// Samples the baseline must hold before the run goes on; 0 for real runs.
    min_baseline_samples: usize,
    /// Wait for the load to fall before the run (off in the smoke test).
    gated: bool,
}

impl Timing {
    fn measurement() -> Timing {
        Timing {
            baseline: Duration::from_secs(8),
            settle: Duration::from_secs(5),
            tail: Duration::from_secs(15),
            interval: Duration::from_millis(200),
            min_baseline_samples: 0,
            gated: true,
        }
    }
}

/// The 10-wide burst at 2,000 files, the 1.8r `files-2000` setup, observer off.
fn files_2000_spec() -> BurstSpec {
    let mut spec = BurstSpec::s03();
    spec.fixture = FixtureName::SmallFiles;
    spec.scale = ScaleName::Standard;
    spec.revisions = vec!["main".into(), "main~1".into()];
    spec.pre_advance = 1;
    spec.poll_interval_ms = 0;
    spec
}

fn fixture_kind(name: FixtureName) -> FixtureKind {
    match name {
        FixtureName::SmallFiles => FixtureKind::SmallFiles,
        FixtureName::MultiRevision => FixtureKind::MultiRevision,
        other => panic!("fixture {other:?} is not used by E15"),
    }
}

fn scale_of(name: ScaleName) -> Scale {
    match name {
        ScaleName::Tiny => Scale::Tiny,
        ScaleName::Standard => Scale::Standard,
    }
}

fn tool(program: &str, args: &[&str]) -> String {
    Command::new(program)
        .args(args)
        .output()
        .map(|o| {
            let mut t = String::from_utf8_lossy(&o.stdout).trim().to_string();
            t.push_str(String::from_utf8_lossy(&o.stderr).trim());
            t
        })
        .unwrap_or_else(|e| format!("unavailable: {e}"))
}

/// First regular file inside the first worktree under `wts`, outside `.git`.
fn first_file(wts: &Path) -> Option<PathBuf> {
    let mut dirs = fs::read_dir(wts)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .filter(|p| {
            !p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("rival"))
        })
        .collect::<Vec<_>>();
    dirs.sort();
    let wt = dirs.into_iter().next()?;
    let mut stack = vec![wt];
    while let Some(d) = stack.pop() {
        let mut entries: Vec<_> = fs::read_dir(&d).ok()?.filter_map(Result::ok).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            if e.file_name() == ".git" {
                continue;
            }
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// What `mdls` prints for `file`. **Not an indexing test**: it answered for a
/// file inside a `.noindex` folder, which Spotlight does not index. Kept in
/// each run's record for the reader's information; [`indexed_count`] is the
/// test.
fn spotlight_knows(file: &Path) -> String {
    tool("mdls", &["-name", "kMDItemFSName", &file.to_string_lossy()])
}

fn stats_json(w: &WindowStats) -> serde_json::Value {
    let groups: BTreeMap<_, _> = w
        .groups
        .iter()
        .map(|(g, s)| {
            (
                g.clone(),
                json!({"cpu_ms": s.cpu_ms, "mean_pct": s.mean_pct, "peak_pct": s.peak_pct}),
            )
        })
        .collect();
    json!({
        "samples": w.samples,
        "covered_ms": w.covered_ms,
        "groups": groups,
        "top_background": w.top.iter().map(|(n, c)| json!([n, c])).collect::<Vec<_>>(),
        "harness_cpu_ms": w.harness_cpu_ms,
        "all_cpu_ms": w.all_cpu_ms,
        "load_mean": w.load_mean,
        "load_max": w.load_max,
    })
}

fn arm_json(m: &ArmMetrics) -> serde_json::Value {
    json!({
        "backend": m.backend,
        "wins": m.wins,
        "rejected": m.rejected,
        "burst_wall_ms": m.burst_wall_ms,
        "last_agent_ready_ms": m.last_agent_ready_ms,
        "winner_ready_median_ms": median(&m.winner_ready_ms()),
        "winner_ready_ms": m.winner_ready_ms(),
        "max_in_flight": m.max_in_flight,
        "cpu_user_ms": m.cpu.map(|c| c.user_ms),
        "cpu_sys_ms": m.cpu.map(|c| c.sys_ms),
    })
}

/// One run: wait for a quiet machine, sample a baseline, build both arms in
/// `location`, settle, run the 1.8r burst on plain Git and on the clone arm in
/// the order given, keep sampling for the tail, then probe whether Spotlight
/// has anything for a created file. Returns the run's record; the sampler
/// series goes to `series_path`.
#[allow(clippy::too_many_arguments)]
fn one_run(
    seq: usize,
    location: Location,
    marker: bool,
    pair: usize,
    order: ArmOrder,
    spec: &BurstSpec,
    timing: Timing,
    series_path: Option<&Path>,
) -> serde_json::Value {
    let gate = if timing.gated {
        gate()
    } else {
        Gate {
            load_at_start: load1(),
            load_at_release: load1(),
            waited_s: 0.0,
            noisy: false,
        }
    };
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let sampler = Sampler::start(timing.interval);
    let t_base_end = baseline_until(
        &sampler,
        timing.baseline,
        timing.min_baseline_samples,
        BASELINE_CAP,
        timing.interval,
    );

    // Where the arms live.
    let (_volume, _scratch, root): (Option<IsolatedVolume>, Option<Scratch>, PathBuf) =
        match location {
            Location::Image => {
                let vol = IsolatedVolume::create(1024).expect("isolated image");
                let marker_path = vol.mount_path().join(".metadata_never_index");
                if !marker {
                    fs::remove_file(&marker_path).expect("remove the marker");
                }
                assert_eq!(marker_path.exists(), marker);
                let root = vol.mount_path().to_path_buf();
                (Some(vol), None, root)
            }
            Location::HomeDir | Location::TempDir => {
                let base = if location == Location::HomeDir {
                    PathBuf::from(std::env::var("HOME").expect("HOME"))
                } else {
                    fs::canonicalize(std::env::temp_dir()).expect("temp dir")
                };
                let dir = base.join(format!("tadpole-e15-{}-{seq}", std::process::id()));
                fs::create_dir_all(&dir).expect("scratch dir");
                let scratch = Scratch(dir.clone());
                if marker {
                    fs::File::create(dir.join(".metadata_never_index")).expect("marker");
                }
                (None, Some(scratch), dir)
            }
        };
    let mdutil = tool("mdutil", &["-s", &root.to_string_lossy()]);

    let kind = fixture_kind(spec.fixture);
    let scale = scale_of(spec.scale);
    let mut oracle = Arm::build(&root, "oracle", kind, scale).expect("oracle arm");
    let mut subject = Arm::build(&root, "subject", kind, scale).expect("subject arm");
    for arm in [&mut oracle, &mut subject] {
        if spec.pre_advance > 0 {
            arm.fixture.advance_main(spec.pre_advance).expect("advance");
        }
    }
    let t_setup_end = sampler.now_ms();
    std::thread::sleep(timing.settle);

    let inner = clone_backend(&subject);
    let backend = Timed {
        inner: &inner,
        first_call: Mutex::new(None),
    };
    let worktrees_dir = oracle.root.join(".git").join("worktrees");
    assert!(!worktrees_dir.exists(), "plain Git's marker already exists");
    let watch_stop = Arc::new(AtomicBool::new(false));
    let watch = watch_for(worktrees_dir, Arc::clone(&watch_stop));
    let t_burst_begin = sampler.now_ms();
    let volumes = match &_volume {
        Some(v) => ArmVolumes::shared(Some(v)),
        None => ArmVolumes::default(),
    };
    let report: ScenarioReport =
        run_s3_with(spec, &backend, &mut oracle, &mut subject, volumes, order)
            .unwrap_or_else(|e| panic!("run {seq}: {e}"));
    let t_burst_return = sampler.now_ms();
    watch_stop.store(true, Ordering::SeqCst);
    let oracle_start = watch.join().expect("watcher");
    let subject_start = *backend.first_call.lock().unwrap();

    std::thread::sleep(timing.tail);
    let probe_oracle = first_file(&oracle.wts).map(|f| spotlight_knows(&f));
    let probe_subject = first_file(&subject.wts).map(|f| spotlight_knows(&f));
    let t_tail_end = sampler.now_ms();
    let oracle_start_ms = oracle_start.map(|i| sampler.ms(i));
    let subject_start_ms = subject_start.map(|i| sampler.ms(i));
    let samples = sampler.finish();

    // Arm windows: from the first request to the slowest agent's first clean
    // status (or the last request returning, whichever is later).
    let arm_window = |start: Option<f64>, m: &ArmMetrics| {
        start.map(|s| {
            let len = m.burst_wall_ms.max(m.last_agent_ready_ms.unwrap_or(0.0));
            (s, s + len)
        })
    };
    let o_win = arm_window(oracle_start_ms, &report.oracle);
    let s_win = arm_window(subject_start_ms, &report.subject);
    let mut windows = serde_json::Map::new();
    let mut add = |name: &str, w: Option<(f64, f64)>| {
        let v = match w {
            Some((a, b)) => json!({
                "start_ms": a,
                "end_ms": b,
                "stats": stats_json(&window_stats(&samples, a, b, &exe)),
            }),
            None => json!(null),
        };
        windows.insert(name.to_string(), v);
    };
    add("baseline", Some((0.0, t_base_end)));
    add("build", Some((t_base_end, t_setup_end)));
    add("settle", Some((t_setup_end, t_burst_begin)));
    add("oracle", o_win);
    add("subject", s_win);
    add("burst_call", Some((t_burst_begin, t_burst_return)));
    add("tail", Some((t_burst_return, t_tail_end)));

    if let Some(path) = series_path {
        let mut f = fs::File::create(path).expect("series file");
        writeln!(
            f,
            "{}",
            json!({"record": "marks", "t_base_end_ms": t_base_end,
            "t_setup_end_ms": t_setup_end, "t_burst_begin_ms": t_burst_begin,
            "t_burst_return_ms": t_burst_return, "t_tail_end_ms": t_tail_end,
            "oracle_start_ms": oracle_start_ms, "subject_start_ms": subject_start_ms})
        )
        .unwrap();
        for s in &samples {
            writeln!(
                f,
                "{}",
                json!({"t_ms": s.t_ms, "dt_ms": s.dt_ms, "load1": s.load1,
                    "groups": s.groups, "active": s.active, "all_cs": s.all_cs})
            )
            .unwrap();
        }
    }

    json!({
        "record": "run",
        "seq": seq,
        "location": location.label(),
        "marker": marker,
        "pair": pair,
        "arm_order": order.label(),
        "gate": {"load_at_start": gate.load_at_start, "load_at_release": gate.load_at_release,
                 "waited_s": gate.waited_s, "noisy": gate.noisy},
        "mdutil": mdutil,
        "spotlight_probe": {"oracle_file": probe_oracle, "subject_file": probe_subject},
        "passed": report.passed(),
        "failures": report.failures,
        "oracle_lost_names": report.oracle_lost_names,
        "agents": {"oracle": arm_json(&report.oracle), "subject": arm_json(&report.subject)},
        "windows": windows,
        "samples": samples.len(),
    })
}

fn volume_required(test: &str) -> bool {
    match IsolatedVolume::create(64) {
        Ok(_) => true,
        Err(e) => {
            assert!(
                std::env::var(REQUIRE_VOLUME_ENV).as_deref() != Ok("1"),
                "{test}: isolated APFS image required: {e}"
            );
            eprintln!("SKIPPED {test}: cannot create an isolated APFS image ({e}).");
            false
        }
    }
}

fn host_record() -> serde_json::Value {
    json!({
        "record": "host",
        "macos": tool("sw_vers", &["-productVersion"]),
        "build": tool("sw_vers", &["-buildVersion"]),
        "cpu": tool("sysctl", &["-n", "machdep.cpu.brand_string"]),
        "ncpu": tool("sysctl", &["-n", "hw.ncpu"]),
        "memory_bytes": tool("sysctl", &["-n", "hw.memsize"]),
        "git": tool("git", &["--version"]),
        "rustc": tool("rustc", &["-V"]),
        "profile": if cfg!(debug_assertions) { "debug (cargo test)" } else { "release" },
        "mdutil_all": tool("mdutil", &["-a", "-s"]),
        "sampler": "ps -axo pid=,time=,ucomm= every 200 ms (plus ps run time), current user, no sudo",
    })
}

/// Raw values for E15. `TREEPOOL_E15_PAIRS` (default 4) pairs per location; each
/// pair runs the marker and no-marker states back to back, and the order of
/// the marker states and of the arms alternates, so four pairs cover every
/// combination. `TREEPOOL_E15_OUT` is an absolute path (the test runs in the
/// crate directory);
/// `TREEPOOL_E15_LOCATIONS` is a comma list of `image`, `home-dir` (default
/// both).
#[test]
#[ignore = "records E15 numbers; slow, needs hdiutil and about an hour"]
fn record_e15() {
    if !volume_required("record_e15") {
        return;
    }
    let pairs: usize = std::env::var("TREEPOOL_E15_PAIRS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4);
    let wanted = std::env::var("TREEPOOL_E15_LOCATIONS").unwrap_or_default();
    let out_dir = PathBuf::from(
        std::env::var("TREEPOOL_E15_OUT").expect("set TREEPOOL_E15_OUT to the data directory"),
    );
    fs::create_dir_all(out_dir.join("series")).unwrap();
    fs::write(out_dir.join("host.json"), format!("{}\n", host_record())).unwrap();
    let mut runs = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out_dir.join("runs.jsonl"))
        .unwrap();
    let spec = files_2000_spec();
    // Runs already on disk are kept and skipped, so a stopped measurement
    // resumes where it left off. Locations alternate within each pair, so
    // stopping early still leaves both locations with the same pairs.
    let done: Vec<Json> = fs::read_to_string(out_dir.join("runs.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let mut seq = done.len();
    for pair in 0..pairs {
        let order = ArmOrder::for_pair(pair);
        let markers = if (pair / 2) % 2 == 0 {
            [true, false]
        } else {
            [false, true]
        };
        for location in [Location::Image, Location::HomeDir] {
            if !wanted.is_empty() && !wanted.split(',').any(|w| w == location.label()) {
                continue;
            }
            for marker in markers {
                if done.iter().any(|r| {
                    r["location"] == json!(location.label())
                        && r["marker"] == json!(marker)
                        && r["pair"] == json!(pair)
                }) {
                    continue;
                }
                let series = out_dir.join("series").join(format!(
                    "{seq:03}-{}-{}-p{pair}.jsonl",
                    location.label(),
                    if marker { "marker" } else { "nomarker" }
                ));
                let run = one_run(
                    seq,
                    location,
                    marker,
                    pair,
                    order,
                    &spec,
                    Timing::measurement(),
                    Some(&series),
                );
                eprintln!(
                    "{} {} pair {pair} {}: passed={} load {:.1}->{:.1}{}",
                    location.label(),
                    if marker { "marker" } else { "no marker" },
                    order.label(),
                    run["passed"],
                    run["gate"]["load_at_start"].as_f64().unwrap_or(f64::NAN),
                    run["gate"]["load_at_release"].as_f64().unwrap_or(f64::NAN),
                    if run["gate"]["noisy"] == json!(true) {
                        " NOISY"
                    } else {
                        ""
                    },
                );
                writeln!(runs, "{run}").unwrap();
                runs.flush().unwrap();
                seq += 1;
                // Let the removal of the run's files and image settle.
                std::thread::sleep(Duration::from_secs(5));
            }
        }
    }
}

/// Files with `token` in their name that Spotlight lists (a global `mdfind`).
/// This is the indexing test: a file Spotlight lists is in the index.
/// `mdls` is not: it answered for a file inside a `.noindex` folder too.
fn indexed_count(token: &str) -> usize {
    Command::new("mdfind")
        .arg(format!("kMDItemFSName == '{token}*'"))
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| !l.trim().is_empty())
                .count()
        })
        .unwrap_or(0)
}

/// One probe cell: create `files` uniquely named files where `location` says
/// (with or without the marker, or in a `.noindex` folder as a control) and
/// poll Spotlight until it lists them all or `wait` is over.
fn probe_cell(
    cell: &str,
    location: Location,
    marker: bool,
    noindex_folder: bool,
    rep: usize,
    wait: Duration,
) -> Json {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let token = format!("e15probe{}x{rep}x{nanos}x", std::process::id());
    let files = 50usize;
    let (_volume, _scratch, root): (Option<IsolatedVolume>, Option<Scratch>, PathBuf) =
        match location {
            Location::Image => {
                let vol = IsolatedVolume::create(64).expect("isolated image");
                if !marker {
                    fs::remove_file(vol.mount_path().join(".metadata_never_index"))
                        .expect("remove the marker");
                }
                let root = vol.mount_path().to_path_buf();
                (Some(vol), None, root)
            }
            _ => {
                let home = PathBuf::from(std::env::var("HOME").expect("HOME"));
                let name = format!(
                    "tadpole-e15probe-{}-{rep}{}",
                    std::process::id(),
                    if noindex_folder { ".noindex" } else { "" }
                );
                let dir = home.join(name);
                fs::create_dir_all(&dir).expect("probe dir");
                let scratch = Scratch(dir.clone());
                if marker {
                    fs::File::create(dir.join(".metadata_never_index")).expect("marker");
                }
                (None, Some(scratch), dir)
            }
        };
    for n in 0..files {
        let sub = root.join(format!("d{}", n % 5));
        fs::create_dir_all(&sub).expect("subdir");
        fs::write(sub.join(format!("{token}{n}.txt")), format!("probe {n}\n")).expect("file");
    }
    let t0 = Instant::now();
    let (mut first_seen_s, mut series) = (None, Vec::new());
    let mut count;
    loop {
        count = indexed_count(&token);
        let t = t0.elapsed().as_secs_f64();
        series.push(json!([t, count]));
        if count > 0 && first_seen_s.is_none() {
            first_seen_s = Some(t);
        }
        if count >= files || t0.elapsed() >= wait {
            break;
        }
        std::thread::sleep(Duration::from_secs(3));
    }
    json!({
        "record": "probe",
        "cell": cell,
        "location": location.label(),
        "marker": marker,
        "noindex_folder": noindex_folder,
        "rep": rep,
        "files": files,
        "listed_at_end": count,
        "first_seen_s": first_seen_s,
        "series": series,
        "mdutil": tool("mdutil", &["-s", &root.to_string_lossy()]),
        "load1": load1(),
    })
}

/// Does Spotlight index files where the marker is, and where it is not?
/// Cells: image with and without the marker, a home directory with and without
/// a marker file in it, and a home directory named `*.noindex` as a control
/// that must not be indexed. `TREEPOOL_E15_PROBE_REPS` (default 3).
#[test]
#[ignore = "records the E15 indexing probe; needs hdiutil and a few minutes"]
fn record_e15_probe() {
    if !volume_required("record_e15_probe") {
        return;
    }
    let reps: usize = std::env::var("TREEPOOL_E15_PROBE_REPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    let out_dir = PathBuf::from(
        std::env::var("TREEPOOL_E15_OUT").expect("set TREEPOOL_E15_OUT to the data directory"),
    );
    fs::create_dir_all(&out_dir).unwrap();
    let mut rows = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out_dir.join("probe.jsonl"))
        .unwrap();
    let cells = [
        ("image, marker", Location::Image, true, false),
        ("image, no marker", Location::Image, false, false),
        (
            "home dir, marker file in the folder",
            Location::HomeDir,
            true,
            false,
        ),
        ("home dir, no marker", Location::HomeDir, false, false),
        (
            "home dir, folder named *.noindex (control)",
            Location::HomeDir,
            false,
            true,
        ),
    ];
    for rep in 0..reps {
        for (cell, location, marker, noindex) in cells {
            let row = probe_cell(
                cell,
                location,
                marker,
                noindex,
                rep,
                Duration::from_secs(60),
            );
            eprintln!(
                "{cell} rep {rep}: listed {} of 50, first seen {:?} s",
                row["listed_at_end"], row["first_seen_s"]
            );
            writeln!(rows, "{row}").unwrap();
            rows.flush().unwrap();
        }
    }
}

fn summarize_probe(rows: &[Json]) -> String {
    let rows: Vec<&Json> = rows.iter().filter(|r| r["record"] == "probe").collect();
    let mut cells: Vec<String> = rows
        .iter()
        .filter_map(|r| r["cell"].as_str().map(str::to_string))
        .collect();
    cells.dedup();
    let mut seen = std::collections::BTreeSet::new();
    cells.retain(|c| seen.insert(c.clone()));
    let mut out = String::from(
        "### Does Spotlight index the files? (global `mdfind` by name, up to 60 s, 50 files per rep)\n\n| Cell | Reps | Reps with every file listed | Files listed at the end (median [min to max]) | First listed after, s (median [min to max]) |\n|---|---|---|---|---|\n",
    );
    for cell in cells {
        let rs: Vec<&&Json> = rows.iter().filter(|r| r["cell"] == json!(cell)).collect();
        let all = rs
            .iter()
            .filter(|r| r["listed_at_end"] == r["files"])
            .count();
        out.push_str(&format!(
            "| {cell} | {} | {all} | {} | {} |\n",
            rs.len(),
            spread(
                rs.iter().filter_map(|r| num(&r["listed_at_end"])).collect(),
                0
            ),
            spread(
                rs.iter().filter_map(|r| num(&r["first_seen_s"])).collect(),
                0
            ),
        ));
    }
    out
}

/// A small real run in a temp dir: both arms, the sampler, every window.
#[test]
fn a_small_run_finds_both_burst_windows() {
    let mut spec = BurstSpec::s03();
    spec.poll_interval_ms = 0;
    let timing = Timing {
        baseline: Duration::from_millis(400),
        settle: Duration::from_millis(200),
        tail: Duration::from_millis(400),
        interval: Duration::from_millis(100),
        min_baseline_samples: 2,
        gated: false,
    };
    let run = one_run(
        0,
        Location::TempDir,
        false,
        0,
        ArmOrder::SubjectFirst,
        &spec,
        timing,
        None,
    );
    assert_eq!(run["passed"], json!(true), "{run}");
    for name in ["baseline", "build", "settle", "oracle", "subject", "tail"] {
        let w = &run["windows"][name];
        assert!(w.is_object(), "window {name} missing: {run}");
        assert!(w["end_ms"].as_f64() > w["start_ms"].as_f64(), "{name}: {w}");
    }
    // Subject first: its window opens before plain Git's.
    assert!(
        run["windows"]["subject"]["start_ms"].as_f64()
            < run["windows"]["oracle"]["start_ms"].as_f64()
    );
    assert!(run["windows"]["baseline"]["stats"]["samples"].as_u64() >= Some(2));
    assert_eq!(run["agents"]["subject"]["wins"], json!(10));
    // Plain Git is the reference, not the test: under a burst it sometimes
    // loses a name nobody else asked for (1.8r records it), so only the clone
    // arm is held to all ten.
    let oracle_wins = run["agents"]["oracle"]["wins"].as_u64().unwrap_or(0);
    assert!((1..=10).contains(&oracle_wins), "{run}");
}

// ---------------------------------------------------------------------------
// Summary
// ---------------------------------------------------------------------------

type Json = serde_json::Value;

fn sorted(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    v
}

/// `median [min to max]` of the values, or `n/a`.
fn spread(v: Vec<f64>, digits: usize) -> String {
    let v = sorted(v);
    match (median(&v), v.first(), v.last()) {
        (Some(m), Some(lo), Some(hi)) => format!("{m:.digits$} [{lo:.digits$} to {hi:.digits$}]"),
        _ => "n/a".to_string(),
    }
}

fn num(v: &Json) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite())
}

fn group_pct(run: &Json, window: &str, group: &str) -> Option<f64> {
    num(&run["windows"][window]["stats"]["groups"][group]["mean_pct"])
}

/// Spotlight's three processes together, percent of one core.
fn spotlight_pct(run: &Json, window: &str) -> Option<f64> {
    ["mds", "mds_stores", "mdworker"]
        .iter()
        .map(|g| group_pct(run, window, g))
        .sum()
}

/// CPU seconds a window used above the same run's own baseline rate, for the
/// groups named. Negative when the baseline was busier. A modeled number: the
/// baseline is eight seconds taken before the run's image or folder existed.
fn extra_cpu_s(run: &Json, window: &str, groups: &[&str]) -> Option<f64> {
    let covered_s = num(&run["windows"][window]["stats"]["covered_ms"])? / 1000.0;
    let rate = |w: &str| -> Option<f64> { groups.iter().map(|g| group_pct(run, w, g)).sum() };
    Some((rate(window)? - rate("baseline")?) / 100.0 * covered_s)
}

/// Markdown tables from the run records. Cells are `median [min to max]` over
/// the runs of a cell; every run is included, noisy ones too (they are
/// counted).
fn summarize_e15(runs: &[Json]) -> String {
    let runs: Vec<&Json> = runs.iter().filter(|r| r["record"] == "run").collect();
    let mut out = String::new();
    let cells: Vec<(String, bool)> = {
        let mut c: Vec<(String, bool)> = runs
            .iter()
            .map(|r| {
                (
                    r["location"].as_str().unwrap_or("?").to_string(),
                    r["marker"] == json!(true),
                )
            })
            .collect();
        c.sort();
        c.dedup();
        c
    };
    let in_cell = |loc: &str, marker: bool| -> Vec<&Json> {
        runs.iter()
            .copied()
            .filter(|r| r["location"] == json!(loc) && (r["marker"] == json!(true)) == marker)
            .collect()
    };

    out.push_str("### CPU by process group, percent of one core, mean over the window\n\n");
    out.push_str("Cells: median [min to max] over the runs of the row's cell. `Spotlight` is `mds` + `mds_stores` + `mdworker*`.\n\n");
    out.push_str("| Location | Marker | Window | Runs | Spotlight | mds | mds_stores | mdworker | fseventsd | corespotlightd | kernel_task |\n|---|---|---|---|---|---|---|---|---|---|---|\n");
    for (loc, marker) in &cells {
        let rs = in_cell(loc, *marker);
        for window in ["baseline", "oracle", "subject", "tail"] {
            let col = |g: &str| {
                spread(
                    rs.iter().filter_map(|r| group_pct(r, window, g)).collect(),
                    1,
                )
            };
            out.push_str(&format!(
                "| {loc} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
                if *marker { "yes" } else { "no" },
                match window {
                    "oracle" => "plain Git burst",
                    "subject" => "clone burst",
                    "tail" => "after (15 s)",
                    w => w,
                },
                rs.len(),
                spread(
                    rs.iter().filter_map(|r| spotlight_pct(r, window)).collect(),
                    1
                ),
                col("mds"),
                col("mds_stores"),
                col("mdworker"),
                col("fseventsd"),
                col("corespotlightd"),
                col("kernel_task"),
            ));
        }
    }

    out.push_str(
        "\n### CPU above each run's own baseline during the burst, CPU seconds [modeled]\n\n",
    );
    out.push_str("(window mean percent minus the run's baseline percent) times the window length. Cells: median [min to max].\n\n");
    out.push_str("| Location | Marker | Arm | Runs | Window length, s | fseventsd | Spotlight (mds, mds_stores, mdworker) |\n|---|---|---|---|---|---|---|\n");
    for (loc, marker) in &cells {
        let rs = in_cell(loc, *marker);
        for (window, arm) in [("oracle", "plain Git"), ("subject", "clone")] {
            out.push_str(&format!(
                "| {loc} | {} | {arm} | {} | {} | {} | {} |\n",
                if *marker { "yes" } else { "no" },
                rs.len(),
                spread(
                    rs.iter()
                        .filter_map(|r| num(&r["windows"][window]["stats"]["covered_ms"]))
                        .map(|ms| ms / 1000.0)
                        .collect(),
                    0
                ),
                spread(
                    rs.iter()
                        .filter_map(|r| extra_cpu_s(r, window, &["fseventsd"]))
                        .collect(),
                    1
                ),
                spread(
                    rs.iter()
                        .filter_map(|r| extra_cpu_s(r, window, &["mds", "mds_stores", "mdworker"]))
                        .collect(),
                    1
                ),
            ));
        }
    }

    out.push_str("\n### Agents: time to the slowest agent's first clean `git status`, ms\n\n");
    out.push_str("| Location | Marker | Arm | Runs | Last agent ready | Winner ready (median of winners) | Burst wall | Noisy runs |\n|---|---|---|---|---|---|---|---|\n");
    for (loc, marker) in &cells {
        let rs = in_cell(loc, *marker);
        let noisy = rs
            .iter()
            .filter(|r| r["gate"]["noisy"] == json!(true))
            .count();
        for arm in ["oracle", "subject"] {
            let col = |f: &str| {
                spread(
                    rs.iter()
                        .filter_map(|r| num(&r["agents"][arm][f]))
                        .collect(),
                    0,
                )
            };
            out.push_str(&format!(
                "| {loc} | {} | {} | {} | {} | {} | {} | {noisy} of {} |\n",
                if *marker { "yes" } else { "no" },
                if arm == "oracle" {
                    "plain Git"
                } else {
                    "clone"
                },
                rs.len(),
                col("last_agent_ready_ms"),
                col("winner_ready_median_ms"),
                col("burst_wall_ms"),
                rs.len(),
            ));
        }
    }

    out.push_str("\n### Marker minus no marker, same pair (back to back)\n\n");
    out.push_str(
        "Positive means larger with the marker. Cells: median [min to max] over pairs.\n\n",
    );
    out.push_str("| Location | Pairs | Last agent ready, plain Git (ms) | Last agent ready, clone (ms) | fseventsd, plain Git burst (pct points) | fseventsd, clone burst (pct points) | Spotlight, plain Git burst (pct points) | Spotlight, clone burst (pct points) |\n|---|---|---|---|---|---|---|---|\n");
    let mut locs: Vec<&str> = cells.iter().map(|(l, _)| l.as_str()).collect();
    locs.dedup();
    for loc in locs {
        let with = in_cell(loc, true);
        let without = in_cell(loc, false);
        let pairs: Vec<(&Json, &Json)> = with
            .iter()
            .filter_map(|a| {
                without
                    .iter()
                    .find(|b| b["pair"] == a["pair"])
                    .map(|b| (*a, *b))
            })
            .collect();
        let d = |f: &dyn Fn(&Json) -> Option<f64>, digits: usize| {
            spread(
                pairs
                    .iter()
                    .filter_map(|(a, b)| Some(f(a)? - f(b)?))
                    .collect(),
                digits,
            )
        };
        out.push_str(&format!(
            "| {loc} | {} | {} | {} | {} | {} | {} | {} |\n",
            pairs.len(),
            d(&|r| num(&r["agents"]["oracle"]["last_agent_ready_ms"]), 0),
            d(&|r| num(&r["agents"]["subject"]["last_agent_ready_ms"]), 0),
            d(&|r| group_pct(r, "oracle", "fseventsd"), 1),
            d(&|r| group_pct(r, "subject", "fseventsd"), 1),
            d(&|r| spotlight_pct(r, "oracle"), 1),
            d(&|r| spotlight_pct(r, "subject"), 1),
        ));
    }

    out.push_str("\n### Machine load\n\n");
    out.push_str("| Location | Marker | Load at start of wait | Load when released | Waited (s) | Load during clone burst (max) |\n|---|---|---|---|---|---|\n");
    for (loc, marker) in &cells {
        let rs = in_cell(loc, *marker);
        out.push_str(&format!(
            "| {loc} | {} | {} | {} | {} | {} |\n",
            if *marker { "yes" } else { "no" },
            spread(
                rs.iter()
                    .filter_map(|r| num(&r["gate"]["load_at_start"]))
                    .collect(),
                1
            ),
            spread(
                rs.iter()
                    .filter_map(|r| num(&r["gate"]["load_at_release"]))
                    .collect(),
                1
            ),
            spread(
                rs.iter()
                    .filter_map(|r| num(&r["gate"]["waited_s"]))
                    .collect(),
                0
            ),
            spread(
                rs.iter()
                    .filter_map(|r| num(&r["windows"]["subject"]["stats"]["load_max"]))
                    .collect(),
                1
            ),
        ));
    }

    out.push_str(
        "\n### Largest background CPU users in the burst windows (not Git, not this test)\n\n",
    );
    out.push_str("CPU ms in the window, median over the cell's runs, top five names by the sum over runs.\n\n");
    for (loc, marker) in &cells {
        let rs = in_cell(loc, *marker);
        for window in ["oracle", "subject"] {
            let mut by_name: BTreeMap<String, Vec<f64>> = BTreeMap::new();
            for r in &rs {
                if let Some(top) = r["windows"][window]["stats"]["top_background"].as_array() {
                    for e in top {
                        if let (Some(n), Some(c)) = (e[0].as_str(), num(&e[1])) {
                            by_name.entry(n.to_string()).or_default().push(c);
                        }
                    }
                }
            }
            let mut names: Vec<(String, f64, usize)> = by_name
                .into_iter()
                .map(|(n, v)| (n, v.iter().sum::<f64>(), v.len()))
                .collect();
            names.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            let line: Vec<String> = names
                .iter()
                .take(5)
                .map(|(n, sum, k)| {
                    format!(
                        "{n} ({:.0} ms mean over the {k} runs that listed it)",
                        sum / *k as f64
                    )
                })
                .collect();
            out.push_str(&format!(
                "- {loc}, marker {}, {}: {}\n",
                if *marker { "yes" } else { "no" },
                if window == "oracle" {
                    "plain Git burst"
                } else {
                    "clone burst"
                },
                if line.is_empty() {
                    "none".into()
                } else {
                    line.join("; ")
                }
            ));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Tests of the pieces
// ---------------------------------------------------------------------------

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn cpu_time_formats() {
        assert_eq!(parse_cpu_time("0:00.05"), Some(5));
        assert_eq!(parse_cpu_time("52:29.44"), Some(52 * 6000 + 29 * 100 + 44));
        assert_eq!(
            parse_cpu_time("1:02:03.04"),
            Some((3600 + 120 + 3) * 100 + 4)
        );
        assert_eq!(
            parse_cpu_time("2-00:00:01.50"),
            Some((2 * 86_400 + 1) * 100 + 50)
        );
        assert_eq!(parse_cpu_time("0:01"), Some(100));
        assert_eq!(parse_cpu_time("0:01.5"), Some(150));
        assert_eq!(parse_cpu_time("junk"), None);
        assert_eq!(parse_cpu_time(""), None);
    }

    #[test]
    fn ps_lines_with_spaces_in_names_and_junk_lines() {
        let text = "  358  52:29.44 fseventsd\n  383  10:47.29 mds\n 9  0:00.10 Google Chrome Helper\nnot a line\n 77  zz mds\n";
        let p = parse_ps(text);
        assert_eq!(p.len(), 3);
        assert_eq!(p[0].name, "fseventsd");
        assert_eq!(p[0].cpu_cs, 52 * 6000 + 2944);
        assert_eq!(p[2].name, "Google Chrome Helper");
    }

    fn proc(pid: u32, name: &str, cs: u64) -> Proc {
        Proc {
            pid,
            name: name.into(),
            cpu_cs: cs,
        }
    }

    #[test]
    fn deltas_count_new_processes_in_full_and_reused_ids_from_zero() {
        let prev: HashMap<u32, u64> = [(1, 100), (2, 500), (3, 40)].into();
        let now = [
            proc(1, "mds", 130),            // +30
            proc(2, "mdworker_shared", 20), // id reused: 20 from zero
            proc(4, "mdworker", 7),         // new: 7
            proc(3, "git", 40),             // no change
        ];
        let s = delta_sample(&prev, &now, 1000.0, 200.0, 2.0);
        assert_eq!(s.groups["mds"], 30);
        assert_eq!(s.groups["mdworker"], 27);
        assert_eq!(s.groups["fseventsd"], 0);
        assert_eq!(s.all_cs, 57);
        // Names under 50 ms are not listed.
        assert_eq!(
            s.active,
            vec![
                ("mds".to_string(), 30),
                ("mdworker".to_string(), 7),
                ("mdworker_shared".to_string(), 20)
            ]
        );
    }

    fn sample(t: f64, dt: f64, mds: u64, load: f64, active: &[(&str, u64)]) -> Sample {
        let mut groups: BTreeMap<String, u64> =
            GROUPS.iter().map(|g| ((*g).to_string(), 0)).collect();
        groups.insert("mds".into(), mds);
        Sample {
            t_ms: t,
            dt_ms: dt,
            load1: load,
            groups,
            active: active.iter().map(|(n, d)| ((*n).into(), *d)).collect(),
            all_cs: active.iter().map(|(_, d)| d).sum(),
        }
    }

    #[test]
    fn window_takes_samples_after_start_through_end_only() {
        let s = [
            sample(200.0, 200.0, 100, 1.0, &[]),
            sample(
                400.0,
                200.0,
                20,
                2.0,
                &[("mds", 20), ("git", 50), ("Dock", 4)],
            ),
            sample(600.0, 200.0, 10, 6.0, &[("mds", 10), ("git", 5)]),
            sample(800.0, 200.0, 99, 1.0, &[]),
        ];
        let w = window_stats(&s, 200.0, 600.0, "indexer-abc");
        assert_eq!(w.samples, 2);
        assert!((w.covered_ms - 400.0).abs() < 1e-9);
        let mds = w.groups["mds"];
        assert!((mds.cpu_ms - 300.0).abs() < 1e-9);
        assert!((mds.mean_pct - 75.0).abs() < 1e-9);
        assert!((mds.peak_pct - 100.0).abs() < 1e-9);
        assert!((w.load_mean - 4.0).abs() < 1e-9 && (w.load_max - 6.0).abs() < 1e-9);
        // git is the harness; mds and Dock are background.
        assert!((w.harness_cpu_ms - 550.0).abs() < 1e-9);
        assert_eq!(w.top[0], ("mds".to_string(), 300.0));
        assert_eq!(w.top[1], ("Dock".to_string(), 40.0));
        assert_eq!(window_stats(&s, 900.0, 1000.0, "x").samples, 0);
    }

    #[test]
    fn the_test_binary_counts_as_harness_by_its_truncated_name() {
        assert!(is_harness("indexer-0123abcd", "indexer-0123abcdef4567"));
        assert!(is_harness("git", "x"));
        assert!(is_harness("ps", "x"));
        assert!(!is_harness("mds", "indexer-0123abcdef"));
    }

    #[test]
    fn the_gate_waits_then_gives_up_and_says_so() {
        // Settles on the third read.
        let mut reads = [9.0, 6.0, 3.0].into_iter();
        let mut slept = Duration::ZERO;
        let g = gate_with(
            || reads.next().unwrap(),
            |d| slept += d,
            Duration::from_secs(300),
            Duration::from_secs(10),
        );
        assert!(!g.noisy);
        assert_eq!((g.load_at_start, g.load_at_release), (9.0, 3.0));
        assert_eq!(slept, Duration::from_secs(20));
        // Never settles: waits the maximum and flags the run noisy.
        let g = gate_with(
            || 12.0,
            |_| {},
            Duration::from_secs(300),
            Duration::from_secs(10),
        );
        assert!(g.noisy);
        assert_eq!(g.waited_s, 300.0);
        // Already quiet: no wait.
        let g = gate_with(
            || 1.5,
            |_| panic!("no wait"),
            Duration::from_secs(300),
            Duration::from_secs(10),
        );
        assert!(!g.noisy && g.waited_s == 0.0);
    }

    /// CI (PR #95, rust job): `a_small_run_finds_both_burst_windows` found fewer
    /// than 2 samples in its 400 ms baseline. A sample needs two `ps`
    /// snapshots; when a snapshot is slow the fixed sleep ends first. A snapshot
    /// that takes 300 ms makes that deterministic: with a plain sleep the
    /// baseline holds none.
    #[test]
    fn a_slow_snapshot_still_leaves_the_baseline_its_samples() {
        fn slow() -> Option<Vec<Proc>> {
            std::thread::sleep(Duration::from_millis(300));
            Some(Vec::new())
        }
        let sampler = Sampler::start_with(Duration::from_millis(50), slow);
        let end = baseline_until(
            &sampler,
            Duration::from_millis(400),
            2,
            Duration::from_secs(30),
            Duration::from_millis(50),
        );
        let samples = sampler.finish();
        let base = window_stats(&samples, 0.0, end, "x");
        assert!(base.samples >= 2, "{} samples by {end} ms", base.samples);
    }

    /// And the wait is bounded: a sampler that never gets a sample does not
    /// hold the run for ever, and the shortfall stays visible.
    #[test]
    fn the_baseline_wait_gives_up_at_its_cap_and_does_not_pad_the_count() {
        fn never() -> Option<Vec<Proc>> {
            None
        }
        let sampler = Sampler::start_with(Duration::from_millis(20), never);
        // Virtual time: `sleep` only advances it and is counted. The cap is then exactly
        // 300 ms / 20 ms = 15 polls after the one baseline sleep, however loaded the
        // machine is (the old form asserted `elapsed < 5 s`).
        let (clock, sleeps) = (
            std::cell::Cell::new(Duration::ZERO),
            std::cell::RefCell::new(Vec::new()),
        );
        let end = baseline_until_on(
            &sampler,
            Duration::from_millis(50),
            2,
            Duration::from_millis(300),
            Duration::from_millis(20),
            &|| clock.get(),
            &|d| {
                clock.set(clock.get() + d);
                sleeps.borrow_mut().push(d);
            },
        );
        let sleeps = sleeps.into_inner();
        assert_eq!(sleeps.len(), 1 + 15, "{sleeps:?}");
        assert_eq!(sleeps[0], Duration::from_millis(50), "the baseline first");
        assert!(sleeps[1..].iter().all(|d| *d == Duration::from_millis(20)));
        assert_eq!(clock.get(), Duration::from_millis(50 + 300));
        let samples = sampler.finish();
        assert_eq!(window_stats(&samples, 0.0, end, "x").samples, 0);
    }

    /// Samples the burner must stay alive for. At a 100 ms interval and one busy core that
    /// is about 300 ms of CPU; the test asks for more than 100.
    const BURN_SAMPLES: usize = 3;

    /// A child shell spinning on one core, killed and reaped when this is dropped, also when
    /// the test panics.
    struct Burner(std::process::Child);

    impl Burner {
        fn start() -> Burner {
            Burner(
                Command::new("sh")
                    .args(["-c", "while :; do :; done"])
                    .spawn()
                    .unwrap(),
            )
        }
    }

    impl Drop for Burner {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    fn the_sampler_sees_a_cpu_burner_and_cuts_windows() {
        let sampler = Sampler::start(Duration::from_millis(100));
        // The quiet window must hold a sample however slow `ps` is.
        let a = baseline_until(
            &sampler,
            Duration::from_millis(300),
            1,
            BASELINE_CAP,
            Duration::from_millis(100),
        );
        // A child that burns CPU until the sampler has taken `BURN_SAMPLES` more samples.
        // It used to run a fixed 60,000-iteration shell loop, which takes about a second on
        // a slow machine and about 60 ms of CPU on a fast runner (#457, run 48241783550:
        // `all_cpu_ms` 60 against the `> 100` below). The burn is now tied to what the
        // sampler has seen, not to how fast the machine counts, so it always spans enough
        // samples to be above the bar.
        let burner = Burner::start();
        let seen = sampler.samples_so_far();
        let started = Instant::now();
        while sampler.samples_so_far() < seen + BURN_SAMPLES && started.elapsed() < BASELINE_CAP {
            std::thread::sleep(Duration::from_millis(20));
        }
        let b = sampler.now_ms();
        drop(burner);
        let samples = sampler.finish();
        assert!(samples.len() >= 3, "{} samples", samples.len());
        assert!(samples.windows(2).all(|w| w[0].t_ms < w[1].t_ms));
        let busy = window_stats(&samples, a, b + 150.0, "indexer");
        assert!(busy.all_cpu_ms > 100.0, "{busy:?}");
        assert!(busy.covered_ms > 0.0);
        let quiet = window_stats(&samples, 0.0, a, "indexer");
        assert!(quiet.samples >= 1);
    }

    fn fake_run(loc: &str, marker: bool, pair: u64, fsevents: f64, last_clone: f64) -> Json {
        let w = |fs: f64, mds: f64| {
            json!({"stats": {"groups": {
                "mds": {"mean_pct": mds}, "mds_stores": {"mean_pct": 0.0},
                "mdworker": {"mean_pct": 0.0}, "fseventsd": {"mean_pct": fs},
                "corespotlightd": {"mean_pct": 0.0}, "kernel_task": {"mean_pct": 1.0}},
                "top_background": [["mds", 120.0]], "load_max": 5.0, "covered_ms": 10000.0}})
        };
        json!({"record": "run", "location": loc, "marker": marker, "pair": pair,
            "gate": {"noisy": true, "load_at_start": 9.0, "load_at_release": 8.0, "waited_s": 300.0},
            "spotlight_probe": {"subject_file": "kMDItemFSName = (null)"},
            "agents": {"oracle": {"last_agent_ready_ms": 3000.0, "winner_ready_median_ms": 2900.0, "burst_wall_ms": 2800.0},
                       "subject": {"last_agent_ready_ms": last_clone, "winner_ready_median_ms": 12000.0, "burst_wall_ms": 15000.0}},
            "windows": {"baseline": w(1.0, 0.5), "oracle": w(fsevents, 2.0), "subject": w(fsevents, 4.0), "tail": w(1.0, 0.5)}})
    }

    #[test]
    fn the_summary_pairs_marker_runs_and_counts_noisy_ones() {
        let runs = vec![
            fake_run("image", true, 0, 5.0, 16_000.0),
            fake_run("image", false, 0, 7.0, 20_000.0),
            fake_run("image", true, 1, 5.0, 17_000.0),
            fake_run("image", false, 1, 6.0, 18_000.0),
        ];
        let text = summarize_e15(&runs);
        // Marker minus no marker: clone last agent ready -4000 and -1000.
        assert!(
            text.contains("| image | 2 | 0 [0 to 0] | -2500 [-4000 to -1000] |"),
            "{text}"
        );
        // fseventsd on the clone burst: -2.0 and -1.0 points.
        assert!(text.contains("-1.5 [-2.0 to -1.0]"), "{text}");
        // fseventsd above baseline: (5.0 - 1.0)% of 10 s = 0.4 s with the marker.
        assert!(
            text.contains("| image | yes | clone | 2 | 10 [10 to 10] | 0.4 [0.4 to 0.4] |"),
            "{text}"
        );
        // Both arms of both cells report 2 of 2 noisy runs.
        assert!(text.contains("| 2 of 2 |"), "{text}");
    }
}

/// Regenerates `summary.md` from the committed raw values.
#[test]
#[ignore = "reads TREEPOOL_E15_OUT"]
fn summarize_e15_data() {
    let dir = PathBuf::from(std::env::var("TREEPOOL_E15_OUT").expect("set TREEPOOL_E15_OUT"));
    let runs: Vec<Json> = fs::read_to_string(dir.join("runs.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("a JSON line"))
        .collect();
    let probe: Vec<Json> = fs::read_to_string(dir.join("probe.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let mut text = summarize_e15(&runs);
    if !probe.is_empty() {
        text.push('\n');
        text.push_str(&summarize_probe(&probe));
    }
    fs::write(dir.join("summary.md"), &text).unwrap();
    eprintln!("{text}");
}
