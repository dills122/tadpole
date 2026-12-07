//! S2 idle-disk return at 10 worktrees (backlog item 1.7b).
//!
//! docs/use-cases.md S2: "Disk returns toward baseline after idle". Item 1.10
//! (re-share) is merged **dormant**: re-share is off by default and the strict
//! idle policy is the default (owner decisions of 2026-12-06, items 1 and 2).
//! This file measures two things and implies no pass line for either:
//!
//! * **Re-share OFF** (the product as shipped): 10 clone worktrees each rewrite
//!   and restore four 8 MiB files (S2), then sit idle. Nothing calls re-share.
//!   The expected result is that the disk does **not** return; the numbers say
//!   by how much.
//! * **Experiment, re-share ON** with the lenient test policy (and, as a third
//!   labelled arm, the strict default policy): the same scenario, then every
//!   candidate of every worktree is re-shared. This is an experiment on
//!   synthetic files. It is not a product claim: re-share stays off until E4
//!   and E5 resolve.
//!
//! Both arms use the 0.8 physical measure (`physical::cohort`, the extent
//! oracle) and the free space of an isolated `hdiutil` image. Every number is
//! a measurement of synthetic data in disposable directories.
//!
//! The reference line below was fixed before any run. It is the target of the
//! `#[ignore]`d case in `parity.rs` (within 2 MiB of the post-creation
//! baseline after one worktree's idle re-share), carried per worktree. A miss
//! is a result, not a failure of the suite, so the recorded runs assert only
//! that the measurement works and that no file was damaged.
//!
//! Run the recorder (slow, needs `hdiutil`):
//! `TREEPOOL_S2_OUT=docs/gates/data/s2-idle-disk cargo test -p treepool-conformance --test s2_idle_disk record_s2_idle_disk -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use treepool_conformance::fixtures::{Fixture, FixtureKind, FixtureOptions, Scale};
use treepool_conformance::physical::{cohort, IsolatedVolume, REQUIRE_VOLUME_ENV};
use treepool_core::backend::StorageBackend;
use treepool_core::clone::backend::{CloneBackend, CreateOptions, CreateOutcome, PathRepoResolver};
use treepool_core::clone::idle::{is_idle_with_policy, Idle, IdlePolicy};
use treepool_core::clone::reshare::{lenient_idle, ReshareConfig};
use treepool_core::git::Git;
use treepool_core::types::{
    CommitId, CreateRequest, RepoId, ReshareOutcome, SkipReason, Target, ViewHandle,
};

const MIB: u64 = 1024 * 1024;

/// Reference line, fixed before any run: after idle, free space is within
/// 2 MiB per worktree of the post-creation baseline. For 10 worktrees, 20 MiB.
const RETURN_LINE_PER_WORKTREE: u64 = 2 * MIB;

/// Settle period the re-share engine waits for (its default, 5 s) plus a
/// margin. Every arm idles at least this long after the last write, so the
/// arms differ only in whether re-share is called.
const IDLE_WAIT: Duration = Duration::from_secs(6);

/// Longest the recorder waits for the 1-minute load average to fall below
/// `LOAD_LIMIT` before a timed measurement (shared host rule).
const LOAD_WAIT: Duration = Duration::from_secs(300);
const LOAD_LIMIT: f64 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arm {
    /// Re-share is never called. The product as shipped.
    Off,
    /// Experiment: re-share with the lenient test policy.
    ReshareLenient,
    /// Experiment: re-share with the strict default policy.
    ReshareStrict,
    /// Experiment, an upper bound and not a product path: the idle gate is
    /// replaced by "always idle" and the open-file scan is lenient. On
    /// disposable synthetic data nobody is writing, so this shows what the
    /// engine can give back when the gate says yes. It bypasses the safety
    /// gate that the other arms keep, so no product claim may rest on it.
    ReshareIdleGateOverridden,
}

impl Arm {
    fn label(self) -> &'static str {
        match self {
            Self::Off => "reshare-off",
            Self::ReshareLenient => "experiment-reshare-lenient",
            Self::ReshareStrict => "experiment-reshare-strict",
            Self::ReshareIdleGateOverridden => "experiment-reshare-idle-gate-overridden",
        }
    }
    fn reshares(self) -> bool {
        self != Self::Off
    }
}

#[derive(Clone, Copy, Debug)]
struct Spec {
    worktrees: usize,
    /// Files rewritten (and restored) per worktree: `assets/a00.bin`, ...
    rewrites: usize,
    scale: Scale,
    image_mib: u64,
}

impl Spec {
    /// The measured configuration: 10 worktrees of the 20 x 8 MiB fixture,
    /// four files each (S2 as in `parity.rs`).
    fn ten() -> Self {
        Self {
            worktrees: 10,
            rewrites: 4,
            scale: Scale::Standard,
            image_mib: 1536,
        }
    }
    /// A fast shape for the always-on test.
    fn smoke() -> Self {
        Self {
            worktrees: 2,
            rewrites: 2,
            scale: Scale::Standard,
            image_mib: 1024,
        }
    }
    fn file_bytes(&self) -> u64 {
        match self.scale {
            Scale::Standard => 8 * MIB,
            Scale::Tiny => 64 * 1024,
        }
    }
    /// Bytes the rewrites leave private, if nothing shares them.
    fn private_bytes(&self) -> u64 {
        (self.worktrees * self.rewrites) as u64 * self.file_bytes()
    }
}

/// One measurement point.
#[derive(Clone, Debug)]
struct Snapshot {
    step: &'static str,
    /// Free bytes on the image.
    free: u64,
    /// Physical bytes of main plus every worktree (0.8 measure).
    distinct_all: u64,
    shared_all: u64,
    private_all: u64,
    /// Physical bytes of the main checkout alone.
    distinct_main: u64,
    unmeasurable: usize,
}

impl Snapshot {
    /// Physical bytes the worktrees add over the main checkout.
    fn added(&self) -> u64 {
        self.distinct_all.saturating_sub(self.distinct_main)
    }
    fn to_json(&self) -> Value {
        json!({
            "step": self.step,
            "free_bytes": self.free,
            "distinct_all_bytes": self.distinct_all,
            "shared_all_bytes": self.shared_all,
            "private_all_bytes": self.private_all,
            "distinct_main_bytes": self.distinct_main,
            "added_by_worktrees_bytes": self.added(),
            "unmeasurable_files": self.unmeasurable,
        })
    }
}

/// What one run found.
#[derive(Debug)]
struct Run {
    arm: Arm,
    spec: Spec,
    baseline: Snapshot,
    after_work: Snapshot,
    after_idle: Snapshot,
    /// Only for the re-share arms.
    after_reshare: Option<Snapshot>,
    reshare: Option<ReshareTally>,
    /// What the idle detector said about each worktree just before re-share,
    /// under the arm's policy (`Debug` text of the answer, counted).
    idle_probe: Option<BTreeMap<String, usize>>,
    /// Files whose bytes or Git status differed from plain Git's after the run.
    damaged: Vec<String>,
    load_start: f64,
    load_settled: bool,
    load_end: f64,
}

#[derive(Debug, Default)]
struct ReshareTally {
    candidates: usize,
    shared_files: usize,
    shared_bytes: u64,
    skipped: BTreeMap<String, usize>,
    failed: usize,
    wall_ms: f64,
}

impl Run {
    /// Growth the work caused, over the post-creation baseline.
    fn work_growth_free(&self) -> i64 {
        self.baseline.free as i64 - self.after_work.free as i64
    }
    fn to_json(&self, rep: usize, order: &str) -> Value {
        let last = self.after_reshare.as_ref().unwrap_or(&self.after_idle);
        let growth = self.work_growth_free();
        let remaining = self.baseline.free as i64 - last.free as i64;
        let line = RETURN_LINE_PER_WORKTREE as i64 * self.spec.worktrees as i64;
        let reshare = self.reshare.as_ref().map(|t| {
            json!({
                "candidates": t.candidates,
                "shared_files": t.shared_files,
                "shared_bytes": t.shared_bytes,
                "skipped": t.skipped,
                "failed": t.failed,
                "wall_ms": t.wall_ms,
            })
        });
        json!({
            "record": "run",
            "arm": self.arm.label(),
            "rep": rep,
            "order": order,
            "worktrees": self.spec.worktrees,
            "rewrites_per_worktree": self.spec.rewrites,
            "file_bytes": self.spec.file_bytes(),
            "expected_private_bytes": self.spec.private_bytes(),
            "steps": [
                self.baseline.to_json(),
                self.after_work.to_json(),
                self.after_idle.to_json(),
                self.after_reshare.as_ref().map_or(Value::Null, Snapshot::to_json),
            ],
            "work_growth_free_bytes": growth,
            "final_step": last.step,
            "remaining_above_baseline_free_bytes": remaining,
            "returned_fraction_free": if growth > 0 {
                json!(1.0 - remaining as f64 / growth as f64)
            } else {
                Value::Null
            },
            "remaining_above_baseline_physical_bytes":
                last.added() as i64 - self.baseline.added() as i64,
            "reference_line_bytes": line,
            "reference_line_met": remaining <= line,
            "reshare": reshare,
            "idle_probe_before_reshare": self.idle_probe,
            "damaged_files": self.damaged,
            "load_1min_start": self.load_start,
            "load_settled_below_4": self.load_settled,
            "load_1min_end": self.load_end,
        })
    }
}

// ---------------------------------------------------------------------------
// Measurement helpers
// ---------------------------------------------------------------------------

fn load_1min() -> f64 {
    // `sysctl -n vm.loadavg` prints `{ 1.23 4.56 7.89 }`.
    Command::new("sysctl")
        .args(["-n", "vm.loadavg"])
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .split_whitespace()
                .find_map(|t| t.parse::<f64>().ok())
        })
        .unwrap_or(f64::NAN)
}

/// Waits up to `LOAD_WAIT` for the 1-minute load to fall below `LOAD_LIMIT`.
/// Returns the load when it stopped waiting and whether it settled.
fn wait_for_load() -> (f64, bool) {
    let start = Instant::now();
    loop {
        let load = load_1min();
        if load < LOAD_LIMIT {
            return (load, true);
        }
        if start.elapsed() >= LOAD_WAIT {
            return (load, false);
        }
        std::thread::sleep(Duration::from_secs(10));
    }
}

fn snapshot(step: &'static str, vol: &IsolatedVolume, main: &Path, views: &[PathBuf]) -> Snapshot {
    let mut roots: Vec<&Path> = vec![main];
    roots.extend(views.iter().map(PathBuf::as_path));
    let all = cohort(&roots).expect("cohort of main and worktrees");
    let only_main = cohort(&[main]).expect("cohort of main");
    Snapshot {
        step,
        free: vol.free_bytes().expect("free bytes"),
        distinct_all: all.distinct_bytes,
        shared_all: all.shared_bytes,
        private_all: all.private_bytes,
        distinct_main: only_main.distinct_bytes,
        unmeasurable: all.unmeasurable.len(),
    }
}

fn git_in(dir: &Path, home: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .expect("spawn git");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

fn backend_for(arm: Arm, git: &Git) -> CloneBackend {
    let b =
        CloneBackend::new(Arc::new(PathRepoResolver::with_git(git.clone()))).with_git(git.clone());
    match arm {
        // Strict is the default: `strict_idle` and `ignore_unreadable: false`.
        Arm::Off | Arm::ReshareStrict => b,
        Arm::ReshareIdleGateOverridden => b
            .with_idle_check(Arc::new(|_, _| Idle::Yes))
            .with_reshare_config(ReshareConfig {
                ignore_unreadable: true,
                ..ReshareConfig::default()
            }),
        Arm::ReshareLenient => {
            b.with_idle_check(lenient_idle())
                .with_reshare_config(ReshareConfig {
                    ignore_unreadable: true,
                    ..ReshareConfig::default()
                })
        }
    }
}

fn skip_label(r: SkipReason) -> String {
    format!("{r:?}")
}

/// S2 in one worktree: edit, save again by atomic rename (new bytes), restore
/// from the index. The restore leaves Git's own bytes in a fresh private file.
fn s2_work(wt: &Path, home: &Path, rewrites: usize, bytes: u64) {
    for i in 0..rewrites {
        let rel = format!("assets/a{i:02}.bin");
        let tmp = wt.join(format!("assets/.a{i:02}.save"));
        fs::write(&tmp, vec![0xA5 ^ i as u8; bytes as usize]).unwrap();
        fs::rename(&tmp, wt.join(&rel)).unwrap();
        let (ok, _) = git_in(wt, home, &["restore", &rel]);
        assert!(ok, "git restore {rel} failed in a worktree");
    }
}

/// Plain Git's answer: clean status, rewritten files equal to main's.
fn damage(main: &Path, wt: &Path, home: &Path, rewrites: usize) -> Vec<String> {
    let mut bad = Vec::new();
    let (ok, status) = git_in(wt, home, &["status", "--porcelain"]);
    if !ok || !status.trim().is_empty() {
        bad.push(format!("{}: git status not clean", wt.display()));
    }
    for i in 0..rewrites {
        let rel = format!("assets/a{i:02}.bin");
        if fs::read(main.join(&rel)).ok() != fs::read(wt.join(&rel)).ok() {
            bad.push(format!("{}: {rel} differs from main", wt.display()));
        }
    }
    bad
}

fn run_scenario(arm: Arm, spec: Spec, vol: &IsolatedVolume, timed_load_rule: bool) -> Run {
    let load_start = load_1min();
    let fx = Fixture::try_build(
        FixtureKind::LargeAssets,
        &vol.mount_path().join("fx"),
        FixtureOptions {
            scale: spec.scale,
            ..FixtureOptions::default()
        },
    )
    .expect("fixture on the isolated volume");
    let home = vol.mount_path().join("fx/home");
    let git = Git::new().scrubbed(&home);
    let backend = backend_for(arm, &git);
    let main = fx.root.clone();

    let mut views: Vec<ViewHandle> = Vec::new();
    for i in 0..spec.worktrees {
        let req = CreateRequest {
            repo: RepoId::new(main.to_string_lossy()),
            worktree_path: vol.mount_path().join(format!("s2-{i:02}")),
            target: Target::NewBranch {
                name: format!("s2-{i:02}"),
                at: CommitId::new(fx.head.clone()),
            },
        };
        match backend.create(&req, &CreateOptions::default()) {
            Ok(CreateOutcome::Created(v)) => views.push(v),
            other => panic!("worktree {i} was not cloned: {other:?}"),
        }
    }
    let paths: Vec<PathBuf> = views.iter().map(|v| v.path.clone()).collect();

    let baseline = snapshot("baseline", vol, &main, &paths);
    for wt in &paths {
        s2_work(wt, &home, spec.rewrites, spec.file_bytes());
    }
    let after_work = snapshot("after_work", vol, &main, &paths);

    // Re-share is the only timed step. The shared-host rule: wait up to five
    // minutes for the 1-minute load average to fall below 4 first.
    let settled = if arm.reshares() && timed_load_rule {
        wait_for_load().1
    } else {
        load_1min() < LOAD_LIMIT
    };
    // Idle: the same quiet period in every arm, from the last write on.
    std::thread::sleep(IDLE_WAIT);
    let after_idle = snapshot("after_idle", vol, &main, &paths);

    let (mut after_reshare, mut tally, mut idle_probe) = (None, None, None);
    if arm.reshares() {
        let policy = match arm {
            Arm::ReshareLenient => IdlePolicy::IgnoreUnreadableOtherUid,
            _ => IdlePolicy::Strict,
        };
        let mut probe: BTreeMap<String, usize> = BTreeMap::new();
        for wt in &paths {
            let answer = is_idle_with_policy(wt, ReshareConfig::default().settle, policy);
            *probe.entry(format!("{answer:?}")).or_insert(0) += 1;
        }
        idle_probe = Some(probe);
        let mut t = ReshareTally::default();
        let started = Instant::now();
        for v in &views {
            let cands = backend.reshare_candidates(v).expect("candidates");
            t.candidates += cands.len();
            let items: Vec<_> = cands
                .iter()
                .map(|c| (c.rel_path.clone(), c.observed))
                .collect();
            match backend.reshare_many(v, &items) {
                Ok(outcomes) => {
                    for o in outcomes {
                        match o {
                            ReshareOutcome::Shared { bytes } => {
                                t.shared_files += 1;
                                t.shared_bytes += bytes;
                            }
                            ReshareOutcome::Skipped { reason } => {
                                *t.skipped.entry(skip_label(reason)).or_insert(0) += 1;
                            }
                            ReshareOutcome::Failed { .. } => t.failed += 1,
                        }
                    }
                }
                // A refused batch (for example Busy) counts every item as failed.
                Err(_) => t.failed += items.len(),
            }
        }
        t.wall_ms = started.elapsed().as_secs_f64() * 1000.0;
        after_reshare = Some(snapshot("after_reshare", vol, &main, &paths));
        tally = Some(t);
    }

    let mut damaged = Vec::new();
    for wt in &paths {
        damaged.extend(damage(&main, wt, &home, spec.rewrites));
    }
    Run {
        arm,
        spec,
        baseline,
        after_work,
        after_idle,
        after_reshare,
        reshare: tally,
        idle_probe,
        damaged,
        load_start,
        load_settled: settled,
        load_end: load_1min(),
    }
}

fn volume_for(spec: Spec) -> Option<IsolatedVolume> {
    match IsolatedVolume::create(spec.image_mib) {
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

// ---------------------------------------------------------------------------
// Always-on tests (2 worktrees, no pass line implied)
// ---------------------------------------------------------------------------

#[test]
fn off_arm_measures_the_work_and_nothing_returns_by_itself() {
    let Some(run) = try_run(Arm::Off, Spec::smoke()) else {
        return;
    };
    let spec = run.spec;
    // The measure works: the rewrites show up as private disk use. Fixed
    // before the run: at least 90% of the bytes rewritten.
    let growth = run.work_growth_free();
    assert!(
        growth as u64 >= spec.private_bytes() * 9 / 10,
        "work grew the disk by {growth} B, expected about {}",
        spec.private_bytes()
    );
    let physical = run.after_work.added() - run.baseline.added();
    assert!(
        physical >= spec.private_bytes() * 9 / 10,
        "physical growth {physical} B, expected about {}",
        spec.private_bytes()
    );
    // Re-share off: nothing calls it, so idle time alone gives nothing back.
    // The physical measure is exact; the free-space delta may move by metadata.
    assert_eq!(run.after_idle.added(), run.after_work.added());
    assert!(run.reshare.is_none() && run.after_reshare.is_none());
    assert!(run.damaged.is_empty(), "{:?}", run.damaged);
}

#[test]
fn lenient_experiment_reports_its_outcomes_and_keeps_every_file_intact() {
    let Some(run) = try_run(Arm::ReshareLenient, Spec::smoke()) else {
        return;
    };
    let tally = run.reshare.as_ref().expect("the experiment re-shares");
    // Every candidate is accounted for. Nothing here says how many are shared:
    // that is the result, not an assertion.
    let skipped: usize = tally.skipped.values().sum();
    assert_eq!(
        tally.candidates,
        tally.shared_files + skipped + tally.failed,
        "{tally:?}"
    );
    assert!(tally.candidates >= run.spec.worktrees * run.spec.rewrites);
    // Safety: whatever re-share did, bytes and Git status equal plain Git's.
    assert!(run.damaged.is_empty(), "{:?}", run.damaged);
    // The record carries both numbers and the reference line verdict.
    let j = run.to_json(0, "test");
    eprintln!("{j}");
    assert!(j["reference_line_met"].is_boolean());
    assert!(j["remaining_above_baseline_physical_bytes"].is_i64());
}

#[test]
fn idle_gate_override_is_labelled_and_keeps_every_file_intact() {
    let Some(run) = try_run(Arm::ReshareIdleGateOverridden, Spec::smoke()) else {
        return;
    };
    let tally = run.reshare.as_ref().expect("re-shares");
    let skipped: usize = tally.skipped.values().sum();
    assert_eq!(
        tally.candidates,
        tally.shared_files + skipped + tally.failed
    );
    assert!(run.damaged.is_empty(), "{:?}", run.damaged);
    let j = run.to_json(0, "test");
    assert_eq!(j["arm"], "experiment-reshare-idle-gate-overridden");
    eprintln!("{j}");
}

#[test]
fn the_recorded_json_labels_the_arm_and_never_claims_a_pass() {
    let run = fake_run(Arm::ReshareLenient);
    let j = run.to_json(1, "off-first");
    assert_eq!(j["arm"], "experiment-reshare-lenient");
    assert_eq!(j["rep"], 1);
    assert_eq!(j["final_step"], "after_reshare");
    // 10 worktrees x 2 MiB line = 20 MiB.
    assert_eq!(j["reference_line_bytes"], 20 * MIB as i64);
    assert!(j.get("pass").is_none() && j.get("passed").is_none());
    let off = fake_run(Arm::Off).to_json(0, "x");
    assert_eq!(off["arm"], "reshare-off");
    assert_eq!(off["final_step"], "after_idle");
    assert!(off["reshare"].is_null());
}

fn fake_snap(step: &'static str, free: u64, distinct_all: u64) -> Snapshot {
    Snapshot {
        step,
        free,
        distinct_all,
        shared_all: 0,
        private_all: 0,
        distinct_main: 100,
        unmeasurable: 0,
    }
}

fn fake_run(arm: Arm) -> Run {
    Run {
        arm,
        spec: Spec::ten(),
        baseline: fake_snap("baseline", 1000 * MIB, 100),
        after_work: fake_snap("after_work", 600 * MIB, 100 + 320 * MIB),
        after_idle: fake_snap("after_idle", 600 * MIB, 100 + 320 * MIB),
        after_reshare: arm
            .reshares()
            .then(|| fake_snap("after_reshare", 990 * MIB, 100 + 10 * MIB)),
        reshare: arm.reshares().then(ReshareTally::default),
        idle_probe: None,
        damaged: vec![],
        load_start: 1.0,
        load_settled: true,
        load_end: 1.0,
    }
}

fn try_run(arm: Arm, spec: Spec) -> Option<Run> {
    let vol = volume_for(spec)?;
    Some(run_scenario(arm, spec, &vol, false))
}

// ---------------------------------------------------------------------------
// The recorder (ignored: slow, needs hdiutil, waits for load)
// ---------------------------------------------------------------------------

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
        "rustc": tool("rustc", &["-V"]),
        "profile": if cfg!(debug_assertions) { "debug (cargo test)" } else { "release" },
        "idle_wait_s": IDLE_WAIT.as_secs(),
        "reference_line_per_worktree_bytes": RETURN_LINE_PER_WORKTREE,
    })
}

/// Raw values for 1.7b: `TREEPOOL_S2_REPS` repetitions (default 3), each a
/// fresh image per arm, arm order alternating by rep. `TREEPOOL_S2_OUT` is
/// the data directory.
#[test]
#[ignore = "records 1.7b numbers; slow, needs hdiutil"]
fn record_s2_idle_disk() {
    if volume_for(Spec::ten()).is_none() {
        return;
    }
    let reps: usize = std::env::var("TREEPOOL_S2_REPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    // Optional comma list of arm labels; default all four.
    let wanted = std::env::var("TREEPOOL_S2_ARMS").unwrap_or_default();
    let out_dir = PathBuf::from(
        std::env::var("TREEPOOL_S2_OUT").expect("set TREEPOOL_S2_OUT to the data directory"),
    );
    fs::create_dir_all(&out_dir).unwrap();
    fs::write(out_dir.join("host.json"), format!("{}\n", host_record())).unwrap();
    let mut runs = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out_dir.join("runs.jsonl"))
        .unwrap();
    for rep in 0..reps {
        let mut arms = vec![
            Arm::Off,
            Arm::ReshareLenient,
            Arm::ReshareStrict,
            Arm::ReshareIdleGateOverridden,
        ];
        arms.retain(|a| wanted.is_empty() || wanted.split(',').any(|w| w == a.label()));
        if rep % 2 == 1 {
            arms.reverse();
        }
        let order = arms.iter().map(|a| a.label()).collect::<Vec<_>>().join(">");
        for arm in arms {
            let vol = volume_for(Spec::ten()).expect("image");
            let run = run_scenario(arm, Spec::ten(), &vol, true);
            drop(vol);
            assert!(run.damaged.is_empty(), "{:?}", run.damaged);
            let j = run.to_json(rep, &order);
            eprintln!(
                "rep {rep} {}: remaining above baseline {} B (free), line met {}",
                arm.label(),
                j["remaining_above_baseline_free_bytes"],
                j["reference_line_met"]
            );
            writeln!(runs, "{j}").unwrap();
        }
    }
}
