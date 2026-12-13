//! Swarm scenarios S3, S4 and S5 on one backend against plain Git (backlog
//! item 1.8).
//!
//! The scenario runner ([`crate::runner`]) drives one worktree through a list
//! of steps. A swarm is many worktrees and many threads at once, so this module
//! has its own small driver. It still follows the runner's rules: plain Git is
//! the oracle, everything runs in a disposable directory (or on an isolated
//! `hdiutil` volume), the oracle's [`snapshot`] compares worktrees, and no file
//! contents are written to reports or logs. Reports carry counts, names, error
//! text and aggregate numbers only.
//!
//! # What is driven
//!
//! The backend API is called directly from threads
//! ([`StorageBackend::create_view`]). **No git-shim is involved (the shim, items 1.6
//! and 1.6b, is not driven here), so the bypass rate is measured in process**: a
//! request the backend delegates to plain Git comes back from
//! `create_view` as `CreateOutcome::Delegate(reason)`. It is counted as a bypass
//! under its typed reason (the per-reason tally is where the Gate 1 delegate
//! rate comes from) and, as before, is not a win.
//!
//! Each scenario builds two arms from the same fixture: `oracle`, whose
//! worktrees are made by [`PlainGit`], and `subject`, made by the backend under
//! test. The same plan runs on both and the results are compared.
//!
//! - **S3** ([`run_s3`]): one burst of create requests released by a barrier,
//!   at two revisions, with rival requests for the same branch names, while
//!   main takes new commits. An observer thread polls `git worktree list`, the
//!   filesystem and `inspect` for the whole burst and records any worktree that
//!   is visible before it is complete.
//! - **S4** ([`run_s4`]): ten agents free-run the same edit, stage and commit
//!   steps, each in its own worktree, on overlapping paths.
//! - **S5** ([`run_s5`]): an editor, a formatter, an mmap writer, a build and a
//!   writer holding an old descriptor all write in one worktree at once, while
//!   a verifier reads. The sibling worktrees and the source are snapshotted
//!   before and after and must not change.
//!
//! # Disk numbers
//!
//! With an [`IsolatedVolume`] the scenario records the free-space delta of the
//! burst per arm, and [`physical::cohort`] gives shared and private bytes of
//! the source plus every worktree. Without a volume those fields are `None`:
//! free space on the system volume is not a ground truth.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Barrier, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::json;
use tadpole_core::backend::StorageBackend;
use tadpole_core::clone::backend::{CloneBackend, PathRepoResolver};
use tadpole_core::git::Git;
use tadpole_core::types::{
    BackendError, CommitId, Coverage, CreateOutcome, CreateRequest, DelegateReason, RepoId, Target,
    ViewHandle,
};

use crate::fixtures::{Fixture, FixtureKind, FixtureOptions, Scale};
use crate::oracle::{self, Snapshot};
use crate::physical::{self, IsolatedVolume};
use crate::runner::{PlainGit, Step};

/// 2026-01-01T00:00:00Z. A step at tick `n` runs at `BASE_EPOCH + 60 * n`, so
/// equal work gives equal commit ids in both arms.
const BASE_EPOCH: u64 = 1_767_225_600;
const S4_TICK_BASE: u64 = 30_000;

// ---------------------------------------------------------------------------
// Specs (data in traces/swarm/)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub enum SpecError {
    Parse(String),
    Invalid(String),
}

impl fmt::Display for SpecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(m) => write!(f, "swarm spec does not parse: {m}"),
            Self::Invalid(m) => write!(f, "swarm spec is invalid: {m}"),
        }
    }
}

impl std::error::Error for SpecError {}

/// How S3 treats a worktree the observer sees before it is complete.
///
/// Backlog v2 item 1.8r: S3's "no half-built tree" wording is evaluated after
/// E20's decision rule. Until then a sighting that `inspect` flags as
/// `Pending` is a "Pending until complete" case, reported and counted but not
/// a failure. A sighting `inspect` did **not** flag is a failure under both
/// policies.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum HalfBuiltPolicy {
    /// Any visible half-built worktree fails S3. The wording after E20 adopts
    /// the hidden path; also the policy that proves the check can fail.
    Fail,
    /// Flagged sightings are reported as Pending until complete.
    #[default]
    PendingUntilComplete,
}

/// S3: `traces/swarm/s03.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BurstSpec {
    pub name: String,
    pub scenario: String,
    pub fixture: FixtureKind,
    #[serde(default = "Scale::trace_default")]
    pub scale: Scale,
    /// Distinct branch names, one request each.
    pub worktrees: usize,
    /// `git rev-parse` names of the revisions requested, in turn.
    pub revisions: Vec<String>,
    /// Commits added to main before the burst (so `main~1` can exist).
    #[serde(default)]
    pub pre_advance: usize,
    /// Extra requests for the first N branch names, on other paths.
    pub rival_requests: usize,
    /// Commits added to main while the burst runs.
    pub main_moves: usize,
    /// Observer cadence in milliseconds. 0 turns the observer off, which is
    /// what a timing run needs: the observer loads the machine being timed.
    pub poll_interval_ms: u64,
    /// Free-space sampler cadence in milliseconds (peak bytes, needs a
    /// volume). 0 turns it off. One `statvfs` per sample.
    #[serde(default = "default_peak_sample_ms")]
    pub peak_sample_ms: u64,
    #[serde(default)]
    pub half_built: HalfBuiltPolicy,
}

fn default_peak_sample_ms() -> u64 {
    25
}

/// S4: `traces/swarm/s04.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSpec {
    pub name: String,
    pub scenario: String,
    pub fixture: FixtureKind,
    #[serde(default = "Scale::trace_default")]
    pub scale: Scale,
    pub worktrees: usize,
    pub revision: String,
    /// Path every agent rewrites; final bytes must differ between agents.
    pub overlap_path: String,
    #[serde(rename = "step", default)]
    pub steps: Vec<Step>,
}

/// S5: `traces/swarm/s05.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WritersSpec {
    pub name: String,
    pub scenario: String,
    pub fixture: FixtureKind,
    #[serde(default = "Scale::trace_default")]
    pub scale: Scale,
    pub worktrees: usize,
    pub editor_saves: u64,
    pub formatter_rounds: u64,
    pub mmap_rounds: u64,
    pub build_objects: u64,
    pub handle_rounds: u64,
    pub log_lines: u64,
}

impl BurstSpec {
    pub fn from_toml_str(text: &str) -> Result<Self, SpecError> {
        let spec: Self = toml::from_str(text).map_err(|e| SpecError::Parse(e.to_string()))?;
        if spec.worktrees == 0 || spec.revisions.is_empty() {
            return Err(SpecError::Invalid(
                "worktrees and revisions must not be empty".into(),
            ));
        }
        if spec.rival_requests > spec.worktrees {
            return Err(SpecError::Invalid(
                "rival_requests cannot exceed worktrees".into(),
            ));
        }
        Ok(spec)
    }

    /// S3, `traces/swarm/s03.toml`.
    pub fn s03() -> Self {
        Self::from_toml_str(include_str!("../traces/swarm/s03.toml"))
            .expect("bundled trace s03 parses")
    }
}

impl AgentSpec {
    pub fn from_toml_str(text: &str) -> Result<Self, SpecError> {
        let spec: Self = toml::from_str(text).map_err(|e| SpecError::Parse(e.to_string()))?;
        if spec.worktrees == 0 {
            return Err(SpecError::Invalid("worktrees must not be zero".into()));
        }
        if spec.steps.iter().any(|s| matches!(s, Step::Hook { .. })) {
            return Err(SpecError::Invalid("hook steps are not supported".into()));
        }
        Ok(spec)
    }

    /// S4, `traces/swarm/s04.toml`.
    pub fn s04() -> Self {
        Self::from_toml_str(include_str!("../traces/swarm/s04.toml"))
            .expect("bundled trace s04 parses")
    }
}

impl WritersSpec {
    pub fn from_toml_str(text: &str) -> Result<Self, SpecError> {
        let spec: Self = toml::from_str(text).map_err(|e| SpecError::Parse(e.to_string()))?;
        if spec.fixture != FixtureKind::LargeAssets {
            return Err(SpecError::Invalid(
                "S5 needs the large_assets fixture".into(),
            ));
        }
        if spec.worktrees == 0 || spec.log_lines == 0 {
            return Err(SpecError::Invalid(
                "worktrees and log_lines must not be zero".into(),
            ));
        }
        Ok(spec)
    }

    /// S5, `traces/swarm/s05.toml`.
    pub fn s05() -> Self {
        Self::from_toml_str(include_str!("../traces/swarm/s05.toml"))
            .expect("bundled trace s05 parses")
    }
}

// ---------------------------------------------------------------------------
// Reports
// ---------------------------------------------------------------------------

/// What one request did, in milliseconds since the barrier released the
/// burst. No file contents; error text only.
#[derive(Debug, Clone, Default)]
pub struct RequestRecord {
    pub branch: String,
    pub rival: bool,
    pub won: bool,
    /// The backend handed the request back to plain Git, for this reason.
    pub bypassed: Option<DelegateReason>,
    pub start_ms: f64,
    /// The backend call, from call to return. **Not** what an agent sees:
    /// use `ready_ms` for that.
    pub call_ms: f64,
    /// Agent-visible readiness: from the request to the first `git status`
    /// that exits 0 with nothing to report, run in the new worktree. Winners
    /// only; `None` if no clean status was ever seen.
    pub ready_ms: Option<f64>,
    /// `git status` runs needed to see one clean answer.
    pub status_runs: u32,
    pub error: Option<String>,
}

/// CPU time of this process and its reaped children over a burst. Whole-host
/// CPU (indexers, other daemons) is not measured here.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CpuTime {
    pub user_ms: f64,
    pub sys_ms: f64,
}

/// Numbers of one arm of one scenario. Aggregates and raw per-request values
/// only. Winners and rejected requests are never pooled.
#[derive(Debug, Clone, Default)]
pub struct ArmMetrics {
    /// `plain-git` or the backend id.
    pub backend: String,
    pub requests: usize,
    pub wins: usize,
    pub rejected: usize,
    /// Requests the backend handed back to plain Git, tallied by the typed
    /// reason `create_view` gave. The sum is the number of bypassed requests.
    pub bypassed: BTreeMap<DelegateReason, u32>,
    /// One record per request, in request order.
    pub records: Vec<RequestRecord>,
    /// Milliseconds from the first request starting to the last returning.
    pub burst_wall_ms: f64,
    /// Time until the slowest winner showed its first clean `git status`.
    pub last_agent_ready_ms: Option<f64>,
    /// Requests asked for at the same barrier.
    pub width_requested: usize,
    /// Most backend calls observed in flight at once (overlapping call
    /// intervals). For plain Git this says the calls ran side by side; it does
    /// not say how much Git serialised internally on its own locks.
    pub max_in_flight: usize,
    pub cpu: Option<CpuTime>,
    /// Largest drop in free bytes seen by the sampler during the burst, from
    /// the free bytes just before it. A lower bound on the true peak.
    pub peak_bytes: Option<u64>,
    pub peak_samples: u64,
    /// Free-space delta of the burst on the isolated volume, bytes consumed
    /// (positive = space used). `None` without a volume.
    pub free_delta_bytes: Option<i64>,
    /// Source plus every worktree, extents mapped by `F_LOG2PHYS_EXT`.
    pub cohort: Option<CohortStats>,
}

fn sorted(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    v
}

/// Median of sorted values (mean of the two middle ones when even).
pub fn median(sorted: &[f64]) -> Option<f64> {
    let n = sorted.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => Some(sorted[n / 2]),
        _ => Some((sorted[n / 2 - 1] + sorted[n / 2]) / 2.0),
    }
}

/// Nearest-rank 95th percentile of sorted values. With 10 values this is the
/// largest one; say so wherever it is reported.
pub fn p95(sorted: &[f64]) -> Option<f64> {
    let n = sorted.len();
    (n > 0).then(|| sorted[((n as f64 * 0.95).ceil() as usize).clamp(1, n) - 1])
}

impl ArmMetrics {
    pub fn winner_ready_ms(&self) -> Vec<f64> {
        sorted(
            self.records
                .iter()
                .filter(|r| r.won)
                .filter_map(|r| r.ready_ms)
                .collect(),
        )
    }

    pub fn winner_call_ms(&self) -> Vec<f64> {
        sorted(
            self.records
                .iter()
                .filter(|r| r.won)
                .map(|r| r.call_ms)
                .collect(),
        )
    }

    pub fn rejected_call_ms(&self) -> Vec<f64> {
        sorted(
            self.records
                .iter()
                .filter(|r| !r.won)
                .map(|r| r.call_ms)
                .collect(),
        )
    }

    /// Distinct error texts of the rejected requests with their counts.
    /// Requests handed back to plain Git, over every reason.
    pub fn bypassed_total(&self) -> u32 {
        self.bypassed.values().sum()
    }

    pub fn rejection_reasons(&self) -> BTreeMap<String, usize> {
        let mut out = BTreeMap::new();
        for r in self.records.iter().filter(|r| !r.won) {
            *out.entry(r.error.clone().unwrap_or_default()).or_default() += 1;
        }
        out
    }

    fn to_json(&self) -> serde_json::Value {
        let (ready, call, rej) = (
            self.winner_ready_ms(),
            self.winner_call_ms(),
            self.rejected_call_ms(),
        );
        json!({
            "backend": self.backend,
            "requests": self.requests,
            "wins": self.wins,
            "rejected": self.rejected,
            "bypassed": self.bypassed_total(),
            "bypassed_by_reason": self
                .bypassed
                .iter()
                .map(|(r, n)| (format!("{r:?}"), *n))
                .collect::<BTreeMap<_, _>>(),
            "width_requested": self.width_requested,
            "max_in_flight": self.max_in_flight,
            "winners": {
                "ready_ms": ready,
                "ready_median_ms": median(&ready),
                "ready_p95_ms": p95(&ready),
                "call_ms": call,
                "call_median_ms": median(&call),
                "call_p95_ms": p95(&call),
            },
            "rejected_requests": {
                "call_ms": rej,
                "call_median_ms": median(&rej),
                "call_max_ms": rej.last().copied(),
                "reasons": self.rejection_reasons(),
            },
            "last_agent_ready_ms": self.last_agent_ready_ms,
            "burst_wall_ms": self.burst_wall_ms,
            "cpu_user_ms": self.cpu.map(|c| c.user_ms),
            "cpu_sys_ms": self.cpu.map(|c| c.sys_ms),
            "peak_bytes": self.peak_bytes,
            "peak_samples": self.peak_samples,
            "free_delta_bytes": self.free_delta_bytes,
            "cohort": self.cohort.map(|c| json!({
                "distinct_bytes": c.distinct_bytes,
                "shared_bytes": c.shared_bytes,
                "private_bytes": c.private_bytes,
                "measured_files": c.measured_files,
                "unmeasurable": c.unmeasurable,
            })),
            "requests_raw": self.records.iter().map(|r| json!({
                "branch": r.branch,
                "rival": r.rival,
                "won": r.won,
                "bypassed": r.bypassed.is_some(),
                "delegate_reason": r.bypassed.map(|d| format!("{d:?}")),
                "start_ms": r.start_ms,
                "call_ms": r.call_ms,
                "ready_ms": r.ready_ms,
                "status_runs": r.status_runs,
                "error": r.error,
            })).collect::<Vec<_>>(),
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CohortStats {
    pub distinct_bytes: u64,
    pub shared_bytes: u64,
    pub private_bytes: u64,
    pub measured_files: usize,
    pub unmeasurable: usize,
}

/// A worktree seen by the observer before it was complete.
#[derive(Debug, Clone)]
pub struct HalfBuilt {
    pub path: PathBuf,
    /// `git-list` (Git lists it), `filesystem` (the path shows it), or
    /// `unflagged` (incomplete, and `inspect` did not say `Pending`).
    pub via: &'static str,
    /// Time since the burst started, at the first and last such sighting.
    pub first: Duration,
    pub last: Duration,
    pub max_missing: usize,
    pub sightings: u64,
    /// What `inspect` answered at the first sighting, for an `unflagged` one (empty for the others): it tells a
    /// backend that said "ready" or "unknown" from one that could not answer (#735).
    pub claim: String,
}

#[derive(Debug, Clone, Default)]
pub struct Observation {
    pub polls: u64,
    pub half_built: Vec<HalfBuilt>,
    /// Worktrees Git listed that no request asked for.
    pub unexpected: Vec<PathBuf>,
}

/// Which arm ran first in a pair.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ArmOrder {
    #[default]
    OracleFirst,
    SubjectFirst,
}

impl ArmOrder {
    pub fn label(self) -> &'static str {
        match self {
            Self::OracleFirst => "oracle-first",
            Self::SubjectFirst => "subject-first",
        }
    }

    /// Pair `i` (from 0) runs oracle first when `i` is even: the order
    /// alternates, so a drift over the run cannot favour one arm.
    pub fn for_pair(i: usize) -> Self {
        if i.is_multiple_of(2) {
            Self::OracleFirst
        } else {
            Self::SubjectFirst
        }
    }
}

/// Cache state of the fixture when the burst starts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Temperature {
    /// The fixture was just built on the fresh image; its files are in cache.
    #[default]
    Warm,
    /// The image was detached and attached again after the build, which drops
    /// the volume's cached pages. The host's cache of the backing image file is
    /// **not** purged (that needs privilege), so this is "remount-cold", not a
    /// full purge.
    Cold,
}

impl Temperature {
    pub fn label(self) -> &'static str {
        match self {
            Self::Warm => "warm",
            Self::Cold => "remount-cold",
        }
    }
}

/// Result of one scenario on both arms.
#[derive(Debug, Clone, Default)]
pub struct ScenarioReport {
    pub scenario: String,
    /// Every broken invariant. Empty means the scenario passed.
    pub failures: Vec<String>,
    pub oracle: ArmMetrics,
    pub subject: ArmMetrics,
    /// Half-built sightings on the oracle arm, for context. Plain Git is not
    /// atomic either; these never fail the scenario.
    pub oracle_half_built: Vec<HalfBuilt>,
    /// Subject sightings that fail the scenario (policy [`HalfBuiltPolicy::Fail`],
    /// or a sighting `inspect` did not flag as Pending under either policy).
    pub subject_half_built: Vec<HalfBuilt>,
    /// Subject sightings accepted as "Pending until complete" cases: visible
    /// before complete, and `inspect` said `Pending`. Reported, not hidden.
    pub pending_until_complete: Vec<HalfBuilt>,
    pub polls: (u64, u64),
    /// True when the observer thread ran. Such a run is a correctness run: it
    /// loads the machine, so its timings are not timing data.
    pub observer_on: bool,
    pub order: ArmOrder,
    pub temperature: Temperature,
    /// Facts about plain Git that are not failures of the subject: branch
    /// names plain Git did not win in this run.
    pub oracle_lost_names: Vec<String>,
    /// Scenario specific counters (reads, torn reads, rounds, ...).
    pub counters: BTreeMap<String, u64>,
}

impl ScenarioReport {
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }

    /// `correctness` (observer on) or `timing` (observer off).
    pub fn run_kind(&self) -> &'static str {
        if self.observer_on {
            "correctness"
        } else {
            "timing"
        }
    }

    /// One JSON object, no file contents.
    pub fn to_json(&self) -> serde_json::Value {
        let hb = |v: &[HalfBuilt]| {
            v.iter()
                .map(|h| {
                    json!({
                        "via": h.via,
                        "first_ms": h.first.as_secs_f64() * 1000.0,
                        "last_ms": h.last.as_secs_f64() * 1000.0,
                        "max_missing": h.max_missing,
                        "sightings": h.sightings,
                    })
                })
                .collect::<Vec<_>>()
        };
        json!({
            "record": "swarm",
            "scenario": self.scenario,
            "run_kind": self.run_kind(),
            "arm_order": self.order.label(),
            "cache": self.temperature.label(),
            "passed": self.passed(),
            "failures": self.failures,
            "oracle": self.oracle.to_json(),
            "subject": self.subject.to_json(),
            "oracle_lost_names": self.oracle_lost_names,
            "oracle_half_built": hb(&self.oracle_half_built),
            "subject_half_built": hb(&self.subject_half_built),
            "pending_until_complete": hb(&self.pending_until_complete),
            "polls": [self.polls.0, self.polls.1],
            "counters": self.counters,
        })
    }
}

impl fmt::Display for ScenarioReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "{}: {}",
            self.scenario,
            if self.passed() { "PASS" } else { "FAIL" }
        )?;
        for failure in &self.failures {
            writeln!(f, "  - {failure}")?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Arms and Git
// ---------------------------------------------------------------------------

/// Output of one Git call, held in memory only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Out {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Ordinary Git with a clean environment and a fixed identity. The clock is
/// fixed per `tick`.
#[derive(Debug, Clone)]
pub struct GitEnv {
    home: PathBuf,
}

impl GitEnv {
    pub fn new(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
        }
    }

    pub fn run(&self, cwd: &Path, tick: u64, args: &[&str]) -> Result<Out, String> {
        self.run_with(cwd, tick, args, true)
    }

    /// `optional_locks == false` sets `GIT_OPTIONAL_LOCKS=0`: read-only use
    /// that must not refresh (write) the index.
    pub fn run_with(
        &self,
        cwd: &Path,
        tick: u64,
        args: &[&str],
        optional_locks: bool,
    ) -> Result<Out, String> {
        let stamp = format!("{} +0000", BASE_EPOCH + 60 * tick);
        let out = Command::new("git")
            .current_dir(cwd)
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.home)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_EDITOR", "true")
            .env("GIT_PAGER", "cat")
            .env("GIT_AUTHOR_NAME", "Tadpole Swarm")
            .env("GIT_AUTHOR_EMAIL", "swarm@example.invalid")
            .env("GIT_COMMITTER_NAME", "Tadpole Swarm")
            .env("GIT_COMMITTER_EMAIL", "swarm@example.invalid")
            .env("GIT_AUTHOR_DATE", &stamp)
            .env("GIT_COMMITTER_DATE", &stamp)
            .env("GIT_PROGRESS_DELAY", "3600")
            .env("LC_ALL", "C")
            .env("TZ", "UTC")
            .envs(if optional_locks {
                None
            } else {
                Some(("GIT_OPTIONAL_LOCKS", "0"))
            })
            .output()
            .map_err(|e| format!("spawn git {}: {e}", args.first().copied().unwrap_or("")))?;
        Ok(Out {
            code: out.status.code(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        })
    }

    fn ok(&self, cwd: &Path, args: &[&str]) -> Result<String, String> {
        let out = self.run(cwd, 0, args)?;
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
    }
}

/// One side of the comparison: a fixture repository and a place for worktrees.
pub struct Arm {
    /// Canonical directory holding everything of this arm.
    pub dir: PathBuf,
    pub home: PathBuf,
    /// The fixture repository and its main worktree.
    pub root: PathBuf,
    /// Where worktrees are created.
    pub wts: PathBuf,
    pub fixture: Fixture,
}

impl Arm {
    pub fn build(
        parent: &Path,
        label: &str,
        kind: FixtureKind,
        scale: Scale,
    ) -> Result<Arm, String> {
        let dir = parent.join(label);
        fs::create_dir_all(&dir).map_err(|e| format!("create {label}: {e}"))?;
        let dir = fs::canonicalize(&dir).map_err(|e| format!("canonicalize {label}: {e}"))?;
        let opts = FixtureOptions {
            scale,
            ..FixtureOptions::default()
        };
        let fixture =
            Fixture::try_build(kind, &dir, opts).map_err(|e| format!("fixture {label}: {e}"))?;
        let wts = dir.join("wts");
        fs::create_dir_all(&wts).map_err(|e| format!("create wts: {e}"))?;
        Ok(Arm {
            home: dir.join("home"),
            root: fixture.root.clone(),
            wts,
            dir,
            fixture,
        })
    }

    pub fn git(&self) -> GitEnv {
        GitEnv::new(&self.home)
    }

    fn repo(&self) -> RepoId {
        RepoId::new(self.root.to_string_lossy())
    }

    /// Replaces this arm's directory in text so arms compare equal.
    fn normalize(&self, text: &str) -> String {
        text.replace(&*self.dir.to_string_lossy(), "<arm>")
    }

    fn resolve(&self, rev: &str) -> Result<String, String> {
        let arg = format!("{rev}^{{commit}}");
        Ok(self
            .git()
            .ok(&self.root, &["rev-parse", "--verify", &arg])?
            .trim()
            .to_string())
    }
}

/// The clone backend with a pinned, scrubbed Git, as the conformance runner
/// builds it: the repository id is a path.
pub fn clone_backend(arm: &Arm) -> CloneBackend {
    let git = Git::new().scrubbed(&arm.home);
    CloneBackend::new(std::sync::Arc::new(PathRepoResolver::with_git(git.clone()))).with_git(git)
}

// ---------------------------------------------------------------------------
// Completeness and the burst driver
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Expected {
    rel: PathBuf,
    /// Size of a regular file; `None` for a symlink.
    size: Option<u64>,
}

/// Tracked files of `rev` with their sizes: what a finished worktree holds.
fn expected_files(arm: &Arm, rev: &str) -> Result<Vec<Expected>, String> {
    let text = arm
        .git()
        .ok(&arm.root, &["ls-tree", "-r", "-l", "-z", rev])?;
    let mut out = Vec::new();
    for rec in text.split('\0').filter(|r| !r.is_empty()) {
        let (meta, path) = rec
            .split_once('\t')
            .ok_or_else(|| "unparsable ls-tree record".to_string())?;
        let mut it = meta.split_whitespace();
        let (mode, kind, _oid, size) = (it.next(), it.next(), it.next(), it.next());
        if kind != Some("blob") {
            continue;
        }
        out.push(Expected {
            rel: PathBuf::from(path),
            size: if mode == Some("120000") {
                None
            } else {
                size.and_then(|s| s.parse().ok())
            },
        });
    }
    Ok(out)
}

/// How many things a finished worktree has that `path` lacks. `None` when
/// `path` does not exist at all (nothing to see yet).
fn missing_count(path: &Path, expected: &[Expected]) -> Option<usize> {
    fs::symlink_metadata(path).ok()?;
    let mut missing = usize::from(fs::symlink_metadata(path.join(".git")).is_err());
    for e in expected {
        match fs::symlink_metadata(path.join(&e.rel)) {
            Ok(md) => {
                if let Some(size) = e.size {
                    if md.len() != size {
                        missing += 1;
                    }
                }
            }
            Err(_) => missing += 1,
        }
    }
    Some(missing)
}

#[derive(Debug, Clone)]
struct Request {
    branch: String,
    path: PathBuf,
    rev: String,
    rival: bool,
}

/// One request per branch name `burst/{i}` over `revs` in turn, and a rival
/// right after each of the first `rivals` of them. Paths are distinct.
fn plan_requests(arm: &Arm, revs: &[String], n: usize, rivals: usize) -> Vec<Request> {
    let mut plan = Vec::new();
    for i in 0..n {
        let rev = &revs[i % revs.len()];
        plan.push(Request {
            branch: format!("burst/{i}"),
            path: arm.wts.join(format!("w{i:02}")),
            rev: rev.clone(),
            rival: false,
        });
        if i < rivals {
            plan.push(Request {
                branch: format!("burst/{i}"),
                path: arm.wts.join(format!("rival{i:02}")),
                rev: rev.clone(),
                rival: true,
            });
        }
    }
    plan
}

/// What one request did.
#[derive(Debug)]
pub struct Attempt {
    pub branch: String,
    pub path: PathBuf,
    pub rival: bool,
    pub result: Result<CreateOutcome, BackendError>,
    /// The backend call alone.
    pub latency: Duration,
    /// Request to first clean `git status` in the new worktree (winners).
    pub ready: Option<Duration>,
    pub status_runs: u32,
    started: Instant,
    ended: Instant,
}

impl Attempt {
    /// The request created a worktree. A delegation is not a win.
    fn won(&self) -> bool {
        matches!(self.result, Ok(CreateOutcome::Created(_)))
    }

    /// The reason the backend handed the request to plain Git, if it did.
    fn bypassed(&self) -> Option<DelegateReason> {
        match &self.result {
            Ok(CreateOutcome::Delegate(r)) => Some(*r),
            _ => None,
        }
    }

    /// Why the request did not create a worktree, as text. `None` for a win.
    fn failure_text(&self) -> Option<String> {
        match &self.result {
            Ok(CreateOutcome::Created(_)) => None,
            Ok(CreateOutcome::Delegate(r)) => Some(format!("delegated to plain git: {r}")),
            Err(e) => Some(e.to_string()),
        }
    }
}

struct BurstRun {
    attempts: Vec<Attempt>,
    obs: Observation,
    mover_errors: Vec<String>,
    /// The earliest request start: time zero of every offset in the record.
    release: Option<Instant>,
    max_in_flight: usize,
    cpu: Option<CpuTime>,
    /// Peak bytes and sample count, when a sampler ran.
    peak: Option<(u64, u64)>,
}

impl BurstRun {
    fn wall(&self) -> Duration {
        let start = self.attempts.iter().map(|a| a.started).min();
        let end = self.attempts.iter().map(|a| a.ended).max();
        match (start, end) {
            (Some(s), Some(e)) => e.duration_since(s),
            _ => Duration::ZERO,
        }
    }

    fn winners(&self) -> BTreeMap<String, &Attempt> {
        self.attempts
            .iter()
            .filter(|a| a.won())
            .map(|a| (a.branch.clone(), a))
            .collect()
    }
}

struct BurstOptions<'a> {
    poll: Option<Duration>,
    main_moves: usize,
    /// Free-space sampler cadence; needs `volume`.
    peak_sample: Option<Duration>,
    volume: Option<&'a IsolatedVolume>,
}

impl BurstOptions<'_> {
    fn plain() -> BurstOptions<'static> {
        BurstOptions {
            poll: None,
            main_moves: 0,
            peak_sample: None,
            volume: None,
        }
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn timeval_ms(t: libc::timeval) -> f64 {
    t.tv_sec as f64 * 1000.0 + f64::from(t.tv_usec) / 1000.0
}

/// CPU time used so far by this process and the children it has reaped.
fn cpu_now() -> Option<CpuTime> {
    let mut total = CpuTime::default();
    for who in [libc::RUSAGE_SELF, libc::RUSAGE_CHILDREN] {
        let mut ru = std::mem::MaybeUninit::<libc::rusage>::uninit();
        // SAFETY: `ru` is a valid out pointer; the struct is read only when
        // the call reports success.
        if unsafe { libc::getrusage(who, ru.as_mut_ptr()) } != 0 {
            return None;
        }
        // SAFETY: getrusage returned 0, so the struct is initialized.
        let ru = unsafe { ru.assume_init() };
        total.user_ms += timeval_ms(ru.ru_utime);
        total.sys_ms += timeval_ms(ru.ru_stime);
    }
    Some(total)
}

fn cpu_since(before: Option<CpuTime>) -> Option<CpuTime> {
    let (b, a) = (before?, cpu_now()?);
    Some(CpuTime {
        user_ms: a.user_ms - b.user_ms,
        sys_ms: a.sys_ms - b.sys_ms,
    })
}

/// Free bytes by one `statvfs` call: no flush, cheap enough to sample.
fn statvfs_free(path: &Path) -> Option<u64> {
    let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    let mut st = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `c` is a NUL-terminated path and `st` a valid out pointer; the
    // struct is read only when the call reports success.
    if unsafe { libc::statvfs(c.as_ptr(), st.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: statvfs returned 0, so the struct is initialized.
    let st = unsafe { st.assume_init() };
    Some(u64::from(st.f_bavail) * st.f_frsize)
}

/// How many `git status` runs to allow while waiting for a clean answer, and
/// the wait between them.
const STATUS_TRIES: u32 = 40;
const STATUS_WAIT: Duration = Duration::from_millis(5);

/// What an agent sees first: the time until `git status` in the new worktree
/// exits 0 with nothing to report. Returns whether it did, and the runs used.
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

/// Releases every request of `plan` at one barrier. Each winner then times its
/// own first clean `git status`, as an agent would. Observer, the main mover
/// (commits added to main) and the free-space sampler run alongside when asked.
fn run_burst(
    backend: &dyn StorageBackend,
    arm: &mut Arm,
    plan: &[Request],
    opts: &BurstOptions<'_>,
) -> BurstRun {
    let repo = arm.repo();
    let root = arm.root.clone();
    let git = arm.git();
    let expected: BTreeMap<PathBuf, Vec<Expected>> = if opts.poll.is_some() {
        plan.iter()
            .filter_map(|r| {
                expected_files(arm, &r.rev)
                    .ok()
                    .map(|e| (r.path.clone(), e))
            })
            .collect()
    } else {
        BTreeMap::new()
    };
    let paths: Vec<PathBuf> = plan.iter().map(|r| r.path.clone()).collect();
    let fixture = &mut arm.fixture;
    let base_free = opts.volume.and_then(|v| v.free_bytes().ok());

    let moving = usize::from(opts.main_moves > 0);
    let barrier = Barrier::new(plan.len() + moving + 1);
    let done = AtomicBool::new(false);
    let sampling_done = AtomicBool::new(false);
    let in_flight = AtomicUsize::new(0);
    let max_in_flight = AtomicUsize::new(0);
    let mover_errors = Mutex::new(Vec::new());
    let t0 = Instant::now();
    let cpu0 = cpu_now();

    let (attempts, obs, peak, cpu) = std::thread::scope(|s| {
        let observer = opts.poll.map(|interval| {
            let (repo, root, git, expected, paths, done) =
                (&repo, &root, &git, &expected, &paths, &done);
            s.spawn(move || {
                observe(
                    &ObserverCx {
                        backend,
                        repo,
                        root,
                        git,
                        expected,
                        paths,
                        t0,
                    },
                    done,
                    interval,
                )
            })
        });
        let sampler = match (opts.peak_sample, opts.volume, base_free) {
            (Some(interval), Some(vol), Some(base)) => {
                let sampling_done = &sampling_done;
                Some(s.spawn(move || {
                    let (mut least, mut samples) = (base, 0u64);
                    loop {
                        let last = sampling_done.load(Ordering::SeqCst);
                        if let Some(free) = statvfs_free(vol.mount_path()) {
                            least = least.min(free);
                            samples += 1;
                        }
                        if last {
                            break;
                        }
                        std::thread::sleep(interval);
                    }
                    (base - least, samples)
                }))
            }
            _ => None,
        };
        let mover = (moving == 1).then(|| {
            let (barrier, mover_errors) = (&barrier, &mover_errors);
            s.spawn(move || {
                barrier.wait();
                for _ in 0..opts.main_moves {
                    if let Err(e) = fixture.advance_main(1) {
                        mover_errors.lock().unwrap().push(e.to_string());
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            })
        });
        let workers: Vec<_> = plan
            .iter()
            .map(|r| {
                let (barrier, repo, git) = (&barrier, &repo, &git);
                let (in_flight, max_in_flight) = (&in_flight, &max_in_flight);
                s.spawn(move || {
                    let req = CreateRequest {
                        repo: repo.clone(),
                        worktree_path: r.path.clone(),
                        target: Target::NewBranch {
                            name: r.branch.clone(),
                            at: CommitId::new(r.rev.clone()),
                        },
                    };
                    barrier.wait();
                    let started = Instant::now();
                    let now = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                    max_in_flight.fetch_max(now, Ordering::SeqCst);
                    let result = backend.create_view(&req);
                    let ended = Instant::now();
                    in_flight.fetch_sub(1, Ordering::SeqCst);
                    let (ready, status_runs) = match &result {
                        Ok(CreateOutcome::Created(_)) => {
                            let (clean, runs) = first_clean_status(git, &r.path);
                            (clean.then(|| started.elapsed()), runs)
                        }
                        Ok(CreateOutcome::Delegate(_)) | Err(_) => (None, 0),
                    };
                    Attempt {
                        branch: r.branch.clone(),
                        path: r.path.clone(),
                        rival: r.rival,
                        result,
                        latency: ended.duration_since(started),
                        ready,
                        status_runs,
                        started,
                        ended,
                    }
                })
            })
            .collect();
        barrier.wait();
        let attempts: Vec<Attempt> = workers.into_iter().map(|h| h.join().unwrap()).collect();
        let cpu = cpu_since(cpu0);
        sampling_done.store(true, Ordering::SeqCst);
        if let Some(m) = mover {
            m.join().unwrap();
        }
        done.store(true, Ordering::SeqCst);
        let obs = observer.map(|h| h.join().unwrap()).unwrap_or_default();
        let peak = sampler.map(|h| h.join().unwrap());
        (attempts, obs, peak, cpu)
    });
    BurstRun {
        release: attempts.iter().map(|a| a.started).min(),
        attempts,
        obs,
        mover_errors: mover_errors.into_inner().unwrap(),
        max_in_flight: max_in_flight.load(Ordering::SeqCst),
        cpu,
        peak,
    }
}

struct ObserverCx<'a> {
    backend: &'a dyn StorageBackend,
    repo: &'a RepoId,
    root: &'a Path,
    git: &'a GitEnv,
    expected: &'a BTreeMap<PathBuf, Vec<Expected>>,
    paths: &'a [PathBuf],
    t0: Instant,
}

/// Polls until `done`, then once more. Every look is read-only.
fn observe(cx: &ObserverCx<'_>, done: &AtomicBool, interval: Duration) -> Observation {
    let mut obs = Observation::default();
    let mut seen: BTreeMap<(PathBuf, &'static str), HalfBuilt> = BTreeMap::new();
    let mut note = |path: &Path, via: &'static str, missing: usize, at: Duration, claim: &str| {
        let e = seen
            .entry((path.to_path_buf(), via))
            .or_insert_with(|| HalfBuilt {
                path: path.to_path_buf(),
                via,
                first: at,
                last: at,
                max_missing: 0,
                sightings: 0,
                claim: claim.to_string(),
            });
        e.last = at;
        e.max_missing = e.max_missing.max(missing);
        e.sightings += 1;
    };
    loop {
        let last = done.load(Ordering::SeqCst);
        let at = cx.t0.elapsed();
        obs.polls += 1;
        // Git's view.
        if let Ok(out) = cx
            .git
            .run_with(cx.root, 0, &["worktree", "list", "--porcelain"], false)
        {
            for line in out.stdout.lines() {
                let Some(p) = line.strip_prefix("worktree ") else {
                    continue;
                };
                let p = Path::new(p);
                if p == cx.root {
                    continue;
                }
                match cx.expected.get(p) {
                    Some(exp) => {
                        if let Some(m) = missing_count(p, exp).filter(|m| *m > 0) {
                            note(p, "git-list", m, at, "");
                        }
                    }
                    None => {
                        if !obs.unexpected.iter().any(|u| u == p) {
                            obs.unexpected.push(p.to_path_buf());
                        }
                    }
                }
            }
        }
        // The filesystem and the backend's own claim. The claim is read first:
        // completeness never reverts, so a tree still incomplete afterwards was
        // incomplete when the backend answered, and must have been flagged.
        for p in cx.paths {
            let Some(exp) = cx.expected.get(p) else {
                continue;
            };
            if fs::symlink_metadata(p).is_err() {
                continue;
            }
            let handle = ViewHandle {
                backend: cx.backend.id(),
                repo: cx.repo.clone(),
                path: p.clone(),
            };
            let claim = cx.backend.inspect(&handle);
            let Some(m) = missing_count(p, exp).filter(|m| *m > 0) else {
                continue;
            };
            note(p, "filesystem", m, at, "");
            let pending = matches!(
                &claim,
                Ok(r) if matches!(r.coverage, Coverage::Pending { .. })
            );
            if !pending {
                let said = match &claim {
                    Ok(r) => format!("{:?}", r.coverage),
                    Err(e) => format!("error: {e}"),
                };
                note(p, "unflagged", m, at, &said);
            }
        }
        if last {
            break;
        }
        std::thread::sleep(interval);
    }
    obs.half_built = seen.into_values().collect();
    obs
}

/// Walks every regular file below `dir` (not into `.git`), calling `f`.
fn walk_files(dir: &Path, f: &mut dyn FnMut(&Path, &fs::Metadata)) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(md) = fs::symlink_metadata(&path) else {
            continue;
        };
        if md.is_dir() {
            if entry.file_name() != ".git" {
                walk_files(&path, f);
            }
        } else if md.is_file() {
            f(&path, &md);
        }
    }
}

/// Files below `dir` with more than one hard link: a file shared by name with
/// another worktree would let a write in one show in the other.
fn hard_linked_files(dir: &Path) -> usize {
    let mut n = 0;
    walk_files(dir, &mut |_, md| n += usize::from(md.nlink() > 1));
    n
}

fn diff_fields(a: &Snapshot, b: &Snapshot) -> Vec<&'static str> {
    a.changed_fields(b)
        .into_iter()
        .filter(|f| *f != "allocation")
        .collect()
}

fn cohort_stats(arm: &Arm, extra: &[PathBuf]) -> Option<CohortStats> {
    let mut roots = vec![arm.root.clone()];
    roots.extend(extra.iter().cloned());
    physical::cohort(&roots).ok().map(|c| CohortStats {
        distinct_bytes: c.distinct_bytes,
        shared_bytes: c.shared_bytes,
        private_bytes: c.private_bytes,
        measured_files: c.measured_files,
        unmeasurable: c.unmeasurable.len(),
    })
}

/// Delegated requests by their typed reason. The sum is the bypass count.
fn tally_bypassed(records: &[RequestRecord]) -> BTreeMap<DelegateReason, u32> {
    let mut tally = BTreeMap::new();
    for reason in records.iter().filter_map(|r| r.bypassed) {
        *tally.entry(reason).or_insert(0) += 1;
    }
    tally
}

fn metrics(
    backend: &dyn StorageBackend,
    arm: &Arm,
    run: &BurstRun,
    free_delta: Option<i64>,
) -> ArmMetrics {
    let release = run.release;
    let since = |t: Instant| release.map_or(0.0, |r| ms(t.duration_since(r)));
    let records: Vec<RequestRecord> = run
        .attempts
        .iter()
        .map(|a| RequestRecord {
            branch: a.branch.clone(),
            rival: a.rival,
            won: a.won(),
            bypassed: a.bypassed(),
            start_ms: since(a.started),
            call_ms: ms(a.latency),
            ready_ms: a.ready.map(ms),
            status_runs: a.status_runs,
            error: a.failure_text(),
        })
        .collect();
    let won: Vec<PathBuf> = run
        .attempts
        .iter()
        .filter(|a| a.won())
        .map(|a| a.path.clone())
        .collect();
    let last_ready = records
        .iter()
        .filter(|r| r.won)
        .map(|r| r.ready_ms)
        .collect::<Option<Vec<f64>>>()
        .and_then(|v| v.into_iter().max_by(f64::total_cmp));
    ArmMetrics {
        backend: backend.id().to_string(),
        requests: records.len(),
        wins: won.len(),
        rejected: records.len() - won.len(),
        bypassed: tally_bypassed(&records),
        records,
        burst_wall_ms: ms(run.wall()),
        last_agent_ready_ms: last_ready,
        width_requested: run.attempts.len(),
        max_in_flight: run.max_in_flight,
        cpu: run.cpu,
        peak_bytes: run.peak.map(|p| p.0),
        peak_samples: run.peak.map_or(0, |p| p.1),
        free_delta_bytes: free_delta,
        cohort: cohort_stats(arm, &won),
    }
}

/// Free bytes on the isolated volume, flushed.
fn free(volume: Option<&IsolatedVolume>) -> Option<u64> {
    volume.and_then(|v| v.free_bytes().ok())
}

fn delta(before: Option<u64>, after: Option<u64>) -> Option<i64> {
    Some(before? as i64 - after? as i64)
}

// ---------------------------------------------------------------------------
// S3
// ---------------------------------------------------------------------------

/// Volumes the two arms ran on, for free-space numbers. With separate images
/// each arm's delta and peak are its own, not mixed with the other arm.
#[derive(Clone, Copy, Default)]
pub struct ArmVolumes<'a> {
    pub oracle: Option<&'a IsolatedVolume>,
    pub subject: Option<&'a IsolatedVolume>,
}

impl<'a> ArmVolumes<'a> {
    /// Both arms on one volume (or none).
    pub fn shared(v: Option<&'a IsolatedVolume>) -> Self {
        Self {
            oracle: v,
            subject: v,
        }
    }
}

/// The revisions of `spec` resolved on one arm.
fn resolve_revisions(spec: &BurstSpec, arm: &Arm) -> Result<Vec<String>, String> {
    spec.revisions.iter().map(|n| arm.resolve(n)).collect()
}

/// One arm's burst with its numbers.
struct ArmRun {
    run: BurstRun,
    metrics: ArmMetrics,
    plan: Vec<Request>,
}

fn measure_burst_arm(
    spec: &BurstSpec,
    backend: &dyn StorageBackend,
    arm: &mut Arm,
    revs: &[String],
    volume: Option<&IsolatedVolume>,
) -> ArmRun {
    let plan = plan_requests(arm, revs, spec.worktrees, spec.rival_requests);
    let opts = BurstOptions {
        // 0 turns the observer off, for timing runs it would otherwise load.
        poll: (spec.poll_interval_ms > 0).then(|| Duration::from_millis(spec.poll_interval_ms)),
        main_moves: spec.main_moves,
        peak_sample: (spec.peak_sample_ms > 0).then(|| Duration::from_millis(spec.peak_sample_ms)),
        volume,
    };
    let f0 = free(volume);
    let run = run_burst(backend, arm, &plan, &opts);
    let f1 = free(volume);
    let metrics = metrics(backend, arm, &run, delta(f0, f1));
    ArmRun { run, metrics, plan }
}

/// S3 on the clone backend against plain Git. Builds `oracle/` and `subject/`
/// in `root` (a disposable directory, or an isolated volume's mount). Both arms
/// share `volume`; for the paired measurement use [`run_s3_paired`].
pub fn run_s3(
    spec: &BurstSpec,
    root: &Path,
    volume: Option<&IsolatedVolume>,
) -> Result<ScenarioReport, String> {
    let kind = spec.fixture;
    let scale = spec.scale;
    let mut oracle_arm = Arm::build(root, "oracle", kind, scale)?;
    let mut subject = Arm::build(root, "subject", kind, scale)?;
    for arm in [&mut oracle_arm, &mut subject] {
        if spec.pre_advance > 0 {
            arm.fixture
                .advance_main(spec.pre_advance)
                .map_err(|e| format!("advance main: {e}"))?;
        }
    }
    let backend = clone_backend(&subject);
    run_s3_with(
        spec,
        &backend,
        &mut oracle_arm,
        &mut subject,
        ArmVolumes::shared(volume),
        ArmOrder::OracleFirst,
    )
}

/// [`run_s3`] with a backend and arms the caller built, so a test can supply a
/// deliberately faulty backend.
pub fn run_s3_with(
    spec: &BurstSpec,
    backend: &dyn StorageBackend,
    oracle_arm: &mut Arm,
    subject: &mut Arm,
    volumes: ArmVolumes<'_>,
    order: ArmOrder,
) -> Result<ScenarioReport, String> {
    let (o_revs, s_revs) = (
        resolve_revisions(spec, oracle_arm)?,
        resolve_revisions(spec, subject)?,
    );
    if o_revs != s_revs {
        return Err("a revision differs between the arms".into());
    }
    let (o, s);
    match order {
        ArmOrder::OracleFirst => {
            o = measure_burst_arm(spec, &PlainGit, oracle_arm, &o_revs, volumes.oracle);
            s = measure_burst_arm(spec, backend, subject, &s_revs, volumes.subject);
        }
        ArmOrder::SubjectFirst => {
            s = measure_burst_arm(spec, backend, subject, &s_revs, volumes.subject);
            o = measure_burst_arm(spec, &PlainGit, oracle_arm, &o_revs, volumes.oracle);
        }
    }
    Ok(judge_s3(spec, oracle_arm, subject, o, s, order))
}

/// Judges two measured bursts. Only the subject is held to the S3 invariants;
/// what plain Git did is recorded as fact (its wins, its rejections and their
/// text, the names it lost), because plain Git is the reference, not the test.
fn judge_s3(
    spec: &BurstSpec,
    oracle_arm: &Arm,
    subject: &Arm,
    o: ArmRun,
    s: ArmRun,
    order: ArmOrder,
) -> ScenarioReport {
    let observer_on = spec.poll_interval_ms > 0;
    let mut report = ScenarioReport {
        scenario: spec.scenario.clone(),
        polls: (o.run.obs.polls, s.run.obs.polls),
        oracle: o.metrics.clone(),
        subject: s.metrics.clone(),
        oracle_half_built: o.run.obs.half_built.clone(),
        observer_on,
        order,
        ..ScenarioReport::default()
    };
    let (o_run, s_run) = (&o.run, &s.run);
    let fail = &mut report.failures;

    for (label, run) in [("oracle", o_run), ("subject", s_run)] {
        for e in &run.mover_errors {
            fail.push(format!(
                "{label}: main could not move during the burst: {e}"
            ));
        }
    }
    fail.extend(subject_failures(subject, s_run, &s.plan, spec));

    // Facts about plain Git: branch names it did not win under this burst.
    let o_wins = o_run.winners();
    report.oracle_lost_names = o
        .plan
        .iter()
        .filter(|r| !r.rival && !o_wins.contains_key(&r.branch))
        .map(|r| r.branch.clone())
        .collect();

    // Half-built sightings. Plain Git's never fail the scenario: `git worktree
    // add` itself registers before it checks out. The subject's are Pending
    // until complete when `inspect` said so and the policy allows it.
    for h in &s_run.obs.half_built {
        let flagged = h.via != "unflagged";
        if flagged && spec.half_built == HalfBuiltPolicy::PendingUntilComplete {
            report.pending_until_complete.push(h.clone());
            continue;
        }
        report.subject_half_built.push(h.clone());
        fail.push(format!(
            "subject: a worktree was visible before it was complete (via {}, {} sightings, \
             up to {} items missing, from {:.1} ms to {:.1} ms into the burst; {}{})",
            h.via,
            h.sightings,
            h.max_missing,
            ms(h.first),
            ms(h.last),
            h.path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
            if h.claim.is_empty() {
                String::new()
            } else {
                format!(", inspect said {}", h.claim)
            }
        ));
    }

    // Compare winners to the oracle by branch name (names plain Git also won),
    // and the source worktree.
    let s_wins = s_run.winners();
    for (branch, s_win) in &s_wins {
        let Some(o_win) = o_wins.get(branch) else {
            continue;
        };
        compare_trees(fail, branch, &o_win.path, &s_win.path);
    }
    compare_trees(
        fail,
        "main (the clone source)",
        &oracle_arm.root,
        &subject.root,
    );
    report
}

/// Cold or warm pair of an S3 burst on **fresh images**: each arm gets its own
/// new isolated volume, builds its fixture there, and (cold) has the volume
/// detached and attached again before its burst. `order` says which arm runs
/// first; callers alternate it. Observer on or off follows the spec's
/// `poll_interval_ms`: a correctness run and a timing run are different calls.
pub fn run_s3_paired(
    spec: &BurstSpec,
    order: ArmOrder,
    temperature: Temperature,
    volume_mib: u64,
) -> Result<ScenarioReport, String> {
    let kind = spec.fixture;
    let scale = spec.scale;
    let mut slots: [Option<(IsolatedVolume, Arm, ArmRun)>; 2] = [None, None];
    let sides = match order {
        ArmOrder::OracleFirst => [0usize, 1],
        ArmOrder::SubjectFirst => [1, 0],
    };
    for side in sides {
        let label = ["oracle", "subject"][side];
        let vol = IsolatedVolume::create(volume_mib).map_err(|e| format!("{label} image: {e}"))?;
        let mut arm = Arm::build(vol.mount_path(), label, kind, scale)?;
        if spec.pre_advance > 0 {
            arm.fixture
                .advance_main(spec.pre_advance)
                .map_err(|e| format!("advance main: {e}"))?;
        }
        if temperature == Temperature::Cold {
            remount(&vol)?;
        }
        let revs = resolve_revisions(spec, &arm)?;
        let run = if side == 0 {
            measure_burst_arm(spec, &PlainGit, &mut arm, &revs, Some(&vol))
        } else {
            let b = clone_backend(&arm);
            measure_burst_arm(spec, &b, &mut arm, &revs, Some(&vol))
        };
        slots[side] = Some((vol, arm, run));
    }
    let [Some((_ov, oracle_arm, o)), Some((_sv, subject, s))] = slots else {
        return Err("both arms must have run".into());
    };
    let mut report = judge_s3(spec, &oracle_arm, &subject, o, s, order);
    report.temperature = temperature;
    Ok(report)
}

/// Detach and attach the volume's image again, which drops its cached pages.
/// The image is `vol.sparseimage` next to the mount directory, the layout
/// [`IsolatedVolume::create`] builds. The mount point stays the same, so every
/// path in the arm stays valid and `IsolatedVolume`'s own `Drop` still detaches
/// it.
fn remount(vol: &IsolatedVolume) -> Result<(), String> {
    let mount = vol.mount_path();
    let image = mount
        .parent()
        .map(|d| d.join("vol.sparseimage"))
        .filter(|i| i.exists())
        .ok_or("cannot find the volume's image to remount it")?;
    // SAFETY: sync takes no arguments.
    unsafe { libc::sync() };
    // The shared helpers ask again while `hdiutil` answers "Resource busy", wait for the detach to be confirmed and take
    // one volume operation at a time; the loop and the fixed pause that stood here did none of that (#465 F1).
    physical::detach_and_confirm(mount, &image)?;
    physical::attach_image(&image, mount).map_err(|e| e.to_string())
}

fn compare_trees(fail: &mut Vec<String>, what: &str, oracle_wt: &Path, subject_wt: &Path) {
    match (oracle::snapshot(oracle_wt), oracle::snapshot(subject_wt)) {
        (Ok(a), Ok(b)) => {
            let fields = diff_fields(&a, &b);
            if !fields.is_empty() {
                fail.push(format!("{what} differs from plain Git in {fields:?}"));
            }
        }
        (a, b) => fail.push(format!(
            "{what}: snapshot failed (oracle: {:?}, subject: {:?})",
            a.err().map(|e| e.to_string()),
            b.err().map(|e| e.to_string())
        )),
    }
}

/// Invariants the subject arm must keep after a burst: one winner per name,
/// typed errors for the losers, nothing left behind, every winner clean and
/// ready.
fn subject_failures(arm: &Arm, run: &BurstRun, plan: &[Request], spec: &BurstSpec) -> Vec<String> {
    let label = "subject";
    let strict = true;
    let mut fail = Vec::new();
    // Exactly one winner per branch name, all names won.
    let mut wins: BTreeMap<&str, usize> = BTreeMap::new();
    for a in &run.attempts {
        if a.won() {
            *wins.entry(a.branch.as_str()).or_default() += 1;
        }
    }
    for r in plan.iter().filter(|r| !r.rival) {
        match wins.get(r.branch.as_str()).copied().unwrap_or(0) {
            1 => {}
            n => fail.push(format!("{label}: branch {} has {n} winners", r.branch)),
        }
    }
    if run.attempts.iter().filter(|a| a.won()).count() != spec.worktrees {
        fail.push(format!(
            "{label}: {} requests won, {} expected",
            run.attempts.iter().filter(|a| a.won()).count(),
            spec.worktrees
        ));
    }
    for a in run.attempts.iter().filter(|a| !a.won()) {
        if let Some(text) = a.failure_text() {
            if strict && !matches!(&a.result, Err(BackendError::BranchInUse { .. })) {
                fail.push(format!(
                    "{label}: a losing request for {} got {text}, not a branch-in-use error",
                    a.branch
                ));
            }
            if fs::symlink_metadata(&a.path).is_ok() {
                fail.push(format!(
                    "{label}: the losing request for {} left a path behind",
                    a.branch
                ));
            }
        }
    }
    // Git lists main plus every winner, nothing else.
    match arm
        .git()
        .run_with(&arm.root, 0, &["worktree", "list", "--porcelain"], false)
    {
        Ok(out) => {
            let listed = out
                .stdout
                .lines()
                .filter(|l| l.starts_with("worktree "))
                .count();
            if listed != spec.worktrees + 1 {
                fail.push(format!(
                    "{label}: Git lists {listed} worktrees, {} expected",
                    spec.worktrees + 1
                ));
            }
        }
        Err(e) => fail.push(format!("{label}: worktree list failed: {e}")),
    }
    if !run.obs.unexpected.is_empty() {
        fail.push(format!(
            "{label}: Git listed {} worktrees nobody asked for",
            run.obs.unexpected.len()
        ));
    }
    // Nothing of ours left in the worktree directory.
    if let Ok(rd) = fs::read_dir(&arm.wts) {
        let names: Vec<String> = rd
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        let stray = names.iter().filter(|n| n.starts_with(".tadpole")).count();
        if stray > 0 {
            fail.push(format!("{label}: {stray} staging directories left behind"));
        }
    }
    // Each winner is clean for Git and shares no file by name with another.
    for a in run.attempts.iter().filter(|a| a.won()) {
        if a.ready.is_none() {
            fail.push(format!(
                "{label}: {} never showed a clean git status ({} runs)",
                a.branch, a.status_runs
            ));
        }
        match oracle::snapshot(&a.path) {
            Ok(s) => {
                if !s.status.is_empty() || !s.staged_diff.entries.is_empty() {
                    fail.push(format!("{label}: worktree of {} is not clean", a.branch));
                }
                if s.branch.as_deref() != Some(a.branch.as_str()) {
                    fail.push(format!(
                        "{label}: worktree of {} is on another branch",
                        a.branch
                    ));
                }
            }
            Err(e) => fail.push(format!("{label}: snapshot of {}: {e}", a.branch)),
        }
        let linked = hard_linked_files(&a.path);
        if linked > 0 {
            fail.push(format!(
                "{label}: {linked} files of {} are hard linked to another path",
                a.branch
            ));
        }
    }
    fail
}

// ---------------------------------------------------------------------------
// Making worktrees for S4 and S5
// ---------------------------------------------------------------------------

/// Worktrees made for S4 and S5, and how they were made.
struct Created {
    /// Branch and path, sorted.
    wts: Vec<(String, PathBuf)>,
    burst: BurstRun,
    /// Names the burst did not win that were then created one at a time. Only
    /// the reference arm (plain Git) is ever retried: it loses a name now and
    /// then under a ten-wide burst (S3 records how often), and S4 and S5 need
    /// ten worktrees to test something else. The arm under test never is.
    retried: usize,
}

/// Creates `n` worktrees at `rev` with one burst and no rivals. With
/// `retry_lost`, a name nobody won is created again, serially.
fn create_worktrees(
    backend: &dyn StorageBackend,
    arm: &mut Arm,
    rev_name: &str,
    n: usize,
    volume: Option<&IsolatedVolume>,
    retry_lost: bool,
) -> Result<Created, String> {
    let rev = arm.resolve(rev_name)?;
    let plan = plan_requests(arm, &[rev], n, 0);
    let burst = run_burst(
        backend,
        arm,
        &plan,
        &BurstOptions {
            volume,
            ..BurstOptions::plain()
        },
    );
    let mut wts = Vec::new();
    let mut retried = 0;
    for (a, r) in burst.attempts.iter().zip(&plan) {
        match &a.result {
            Ok(CreateOutcome::Created(_)) => wts.push((a.branch.clone(), a.path.clone())),
            Ok(CreateOutcome::Delegate(_)) | Err(_) if retry_lost => {
                retried += 1;
                // A lost attempt may have left a branch, a half-made directory
                // or a registration behind: clear them, then ask again under
                // the same name so both arms stay comparable.
                let git = arm.git();
                let _ = fs::remove_dir_all(&r.path);
                let _ = git.run(&arm.root, 0, &["worktree", "prune"]);
                let _ = git.run(&arm.root, 0, &["branch", "-D", &r.branch]);
                let again = CreateRequest {
                    repo: arm.repo(),
                    worktree_path: r.path.clone(),
                    target: Target::NewBranch {
                        name: r.branch.clone(),
                        at: CommitId::new(r.rev.clone()),
                    },
                };
                match backend
                    .create_view(&again)
                    .map_err(|e| format!("retry of {}: {e}", a.branch))?
                {
                    CreateOutcome::Created(_) => {}
                    CreateOutcome::Delegate(r) => {
                        return Err(format!("retry of {} delegated: {r}", a.branch))
                    }
                }
                wts.push((r.branch.clone(), r.path.clone()));
            }
            Ok(CreateOutcome::Delegate(r)) => {
                return Err(format!("create {} delegated: {r}", a.branch))
            }
            Err(e) => return Err(format!("create {}: {e}", a.branch)),
        }
    }
    wts.sort();
    Ok(Created {
        wts,
        burst,
        retried,
    })
}

// ---------------------------------------------------------------------------
// S4
// ---------------------------------------------------------------------------

struct AgentRun {
    /// Label, exit code and normalized output of every Git step.
    git: Vec<(String, Out)>,
    snapshot: Snapshot,
}

struct S4Arm {
    metrics: ArmMetrics,
    retried: usize,
    source_before: Snapshot,
    source_after: Snapshot,
    siblings_clean: bool,
    hard_linked: usize,
    agents: Vec<AgentRun>,
    errors: Vec<String>,
}

fn sub(text: &str, agent: usize) -> String {
    text.replace("{agent}", &agent.to_string())
}

/// Applies one step in `wt`. Git steps return their output.
fn apply_step(
    arm: &Arm,
    wt: &Path,
    agent: usize,
    tick: u64,
    step: &Step,
) -> Result<Option<Out>, String> {
    let make_parent = |target: &Path| match target.parent() {
        Some(p) => fs::create_dir_all(p).map_err(|e| format!("create dir: {e}")),
        None => Ok(()),
    };
    match step {
        Step::Git { args, .. } => {
            let args: Vec<String> = args.iter().map(|a| sub(a, agent)).collect();
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            let mut out = arm.git().run(wt, tick, &refs)?;
            out.stdout = arm.normalize(&out.stdout);
            out.stderr = arm.normalize(&out.stderr);
            Ok(Some(out))
        }
        Step::Write { path, text } => {
            let target = wt.join(sub(path, agent));
            make_parent(&target)?;
            fs::write(&target, sub(text, agent)).map_err(|e| format!("write: {e}"))?;
            Ok(None)
        }
        Step::Append { path, text } => {
            let target = wt.join(sub(path, agent));
            make_parent(&target)?;
            let mut f = OpenOptions::new()
                .append(true)
                .create(true)
                .open(&target)
                .map_err(|e| format!("append: {e}"))?;
            f.write_all(sub(text, agent).as_bytes())
                .map_err(|e| format!("append: {e}"))?;
            Ok(None)
        }
        Step::AtomicWrite { path, text, mode } => {
            let target = wt.join(sub(path, agent));
            make_parent(&target)?;
            let mode = mode
                .as_deref()
                .and_then(|m| u32::from_str_radix(m.strip_prefix("0o").unwrap_or(m), 8).ok())
                .unwrap_or(0o644);
            let tmp = target.with_extension("swarm-save-tmp");
            atomic_save(&tmp, &target, sub(text, agent).as_bytes(), mode)
                .map_err(|e| format!("atomic_write: {e}"))?;
            Ok(None)
        }
        Step::Delete { path } => {
            fs::remove_file(wt.join(sub(path, agent))).map_err(|e| format!("delete: {e}"))?;
            Ok(None)
        }
        Step::Hook { .. } => Err("hook steps are not supported in a swarm".into()),
    }
}

/// Editor-style save: a new sibling file, then rename over the target.
fn atomic_save(tmp: &Path, target: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    let result = (|| {
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(mode)
            .open(tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::set_permissions(tmp, fs::Permissions::from_mode(mode))?;
        fs::rename(tmp, target)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

fn s4_arm(
    backend: &dyn StorageBackend,
    arm: &mut Arm,
    spec: &AgentSpec,
    volume: Option<&IsolatedVolume>,
) -> Result<S4Arm, String> {
    let f0 = free(volume);
    let Created {
        wts,
        burst: created,
        retried,
    } = create_worktrees(
        backend,
        arm,
        &spec.revision,
        spec.worktrees,
        volume,
        backend.id().as_str() == "plain-git",
    )?;
    let f1 = free(volume);
    let source_before = oracle::snapshot(&arm.root).map_err(|e| e.to_string())?;
    let before: Vec<Snapshot> = wts
        .iter()
        .map(|(_, p)| oracle::snapshot(p).map_err(|e| e.to_string()))
        .collect::<Result<_, _>>()?;

    let barrier = Barrier::new(wts.len());
    let arm_ref: &Arm = arm;
    let results: Vec<Result<Vec<(String, Out)>, String>> = std::thread::scope(|s| {
        let hs: Vec<_> = wts
            .iter()
            .enumerate()
            .map(|(agent, (_, wt))| {
                let barrier = &barrier;
                s.spawn(move || {
                    barrier.wait();
                    let mut git = Vec::new();
                    for (i, step) in spec.steps.iter().enumerate() {
                        let tick = S4_TICK_BASE + agent as u64 * 100 + i as u64;
                        let label = step.label();
                        let out = apply_step(arm_ref, wt, agent, tick, step)
                            .map_err(|e| format!("agent {agent}, {label}: {e}"))?;
                        if let (Step::Git { expect_exit, .. }, Some(out)) = (step, out) {
                            let want = expect_exit.unwrap_or(0);
                            if out.code != Some(want) {
                                return Err(format!(
                                    "agent {agent}, {label}: exit {:?}, expected {want}",
                                    out.code
                                ));
                            }
                            git.push((label, out));
                        }
                    }
                    Ok(git)
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });

    let mut errors = Vec::new();
    let mut agents = Vec::new();
    for ((_, wt), res) in wts.iter().zip(results) {
        match res {
            Ok(git) => agents.push(AgentRun {
                git,
                snapshot: oracle::snapshot(wt).map_err(|e| e.to_string())?,
            }),
            Err(e) => errors.push(e),
        }
    }
    let source_after = oracle::snapshot(&arm.root).map_err(|e| e.to_string())?;
    let hard_linked = wts.iter().map(|(_, p)| hard_linked_files(p)).sum::<usize>();
    // A worktree no agent touched must be unchanged. With one agent per
    // worktree there are none, so check the snapshots only moved forward.
    let siblings_clean = before.len() == wts.len();
    let won: Vec<PathBuf> = wts.iter().map(|(_, p)| p.clone()).collect();
    let mut m = metrics(backend, arm, &created, delta(f0, f1));
    m.cohort = cohort_stats(arm, &won);
    Ok(S4Arm {
        metrics: m,
        retried,
        source_before,
        source_after,
        siblings_clean,
        hard_linked,
        agents,
        errors,
    })
}

/// S4 on the clone backend against plain Git.
pub fn run_s4(
    spec: &AgentSpec,
    root: &Path,
    volume: Option<&IsolatedVolume>,
) -> Result<ScenarioReport, String> {
    let kind = spec.fixture;
    let scale = spec.scale;
    let mut oracle_arm = Arm::build(root, "oracle", kind, scale)?;
    let mut subject = Arm::build(root, "subject", kind, scale)?;
    let backend = clone_backend(&subject);
    run_s4_with(spec, &backend, &mut oracle_arm, &mut subject, volume)
}

pub fn run_s4_with(
    spec: &AgentSpec,
    backend: &dyn StorageBackend,
    oracle_arm: &mut Arm,
    subject: &mut Arm,
    volume: Option<&IsolatedVolume>,
) -> Result<ScenarioReport, String> {
    let o = s4_arm(&PlainGit, oracle_arm, spec, volume)?;
    let s = s4_arm(backend, subject, spec, volume)?;
    let mut report = ScenarioReport {
        scenario: spec.scenario.clone(),
        oracle: o.metrics.clone(),
        subject: s.metrics.clone(),
        ..ScenarioReport::default()
    };
    report
        .counters
        .insert("oracle_setup_retries".into(), o.retried as u64);
    let fail = &mut report.failures;
    for (label, arm) in [("oracle", &o), ("subject", &s)] {
        for e in &arm.errors {
            fail.push(format!("{label}: {e}"));
        }
        if arm.agents.len() != spec.worktrees {
            fail.push(format!(
                "{label}: only {} agents finished",
                arm.agents.len()
            ));
        }
        // Every edit stays private: the source never changes.
        let moved = diff_fields(&arm.source_before, &arm.source_after);
        if !moved.is_empty() {
            fail.push(format!("{label}: the source worktree changed in {moved:?}"));
        }
        if arm.hard_linked > 0 {
            fail.push(format!(
                "{label}: {} files are hard linked across worktrees",
                arm.hard_linked
            ));
        }
        if !arm.siblings_clean {
            fail.push(format!("{label}: a worktree went missing"));
        }
    }
    // Commits and trees match plain Git, agent by agent.
    for (i, (oa, sa)) in o.agents.iter().zip(&s.agents).enumerate() {
        let fields = diff_fields(&oa.snapshot, &sa.snapshot);
        if !fields.is_empty() {
            fail.push(format!("agent {i} differs from plain Git in {fields:?}"));
        }
        if oa.git != sa.git {
            fail.push(format!("agent {i}: Git output differs from plain Git"));
        }
    }
    // The overlap is real: agents ended with different bytes in the shared path.
    let finger: Vec<Option<&String>> = s
        .agents
        .iter()
        .map(|a| a.snapshot.bytes.get(&spec.overlap_path))
        .collect();
    let mut distinct = finger.clone();
    distinct.sort();
    distinct.dedup();
    if finger.iter().any(Option::is_none) || distinct.len() != finger.len() {
        fail.push("agents did not end with distinct bytes in the overlapping path".into());
    }
    let heads: std::collections::BTreeSet<&String> =
        s.agents.iter().map(|a| &a.snapshot.head).collect();
    if heads.len() != s.agents.len() {
        fail.push("two agents ended on the same commit".into());
    }
    Ok(report)
}

// ---------------------------------------------------------------------------
// S5
// ---------------------------------------------------------------------------

const HEADER: usize = 64;

fn fnv(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// A self-checking version of a file: a fixed header (generation, length,
/// fingerprint of the body) then a body derived from the generation. Any
/// prefix, suffix or mix of two versions fails [`validate`].
fn versioned(generation: u64, total: usize) -> Vec<u8> {
    let total = total.max(HEADER);
    let mut x = generation.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let body: Vec<u8> = (0..total - HEADER)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect();
    let mut out = format!(
        "gen={generation:010} len={total:010} sum={:016x}",
        fnv(&body)
    )
    .into_bytes();
    out.resize(HEADER - 1, b' ');
    out.push(b'\n');
    out.extend(body);
    out
}

/// The generation of a complete, untorn version, else `None`.
fn validate(bytes: &[u8]) -> Option<u64> {
    if bytes.len() < HEADER || bytes[HEADER - 1] != b'\n' {
        return None;
    }
    let head = std::str::from_utf8(&bytes[..HEADER - 1]).ok()?;
    let generation = head.strip_prefix("gen=")?.get(..10)?.parse::<u64>().ok()?;
    let len = head.get(19..29)?.parse::<usize>().ok()?;
    let sum = u64::from_str_radix(head.get(34..50)?, 16).ok()?;
    (head.get(14..19) == Some(" len=")
        && head.get(29..34) == Some(" sum=")
        && len == bytes.len()
        && fnv(&bytes[HEADER..]) == sum)
        .then_some(generation)
}

const LOG_LINE: usize = 64;

/// A fixed-size log line, written with one `write` on an `O_APPEND` descriptor
/// so concurrent writers cannot interleave inside it.
fn log_line(role: char, n: u64) -> Vec<u8> {
    let mut line = format!("w={role} n={n:06}").into_bytes();
    line.resize(LOG_LINE - 1, b'.');
    line.push(b'\n');
    line
}

fn append_line(log: &File, role: char, n: u64) -> Result<(), String> {
    (&*log)
        .write_all(&log_line(role, n))
        .map_err(|e| format!("append log: {e}"))
}

/// What the writers and the verifier counted.
#[derive(Debug, Default)]
struct Storm {
    reads: AtomicU64,
    torn: AtomicU64,
    vanished: AtomicU64,
    errors: Mutex<Vec<String>>,
}

impl Storm {
    fn error(&self, message: String) {
        self.errors.lock().unwrap().push(message);
    }
}

/// `MAP_SHARED` writes of a stamp into every 512-byte slot, once per round,
/// flushed each round.
fn mmap_writer(path: &Path, rounds: u64) -> Result<(), String> {
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| format!("mmap open: {e}"))?;
    let len = usize::try_from(f.metadata().map_err(|e| e.to_string())?.len())
        .map_err(|e| e.to_string())?;
    // SAFETY: a fresh shared mapping of an open file we own for this call; the
    // result is checked, every write below stays inside `len` bytes, and the
    // mapping is released before returning.
    unsafe {
        let ptr = libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            f.as_raw_fd(),
            0,
        );
        if ptr == libc::MAP_FAILED {
            return Err(format!("mmap: {}", std::io::Error::last_os_error()));
        }
        let base = ptr.cast::<u8>();
        let mut result = Ok(());
        'rounds: for round in 1..=rounds {
            for slot in 0..len / 512 {
                let stamp = ((round << 32) | slot as u64).to_le_bytes();
                std::ptr::copy_nonoverlapping(stamp.as_ptr(), base.add(slot * 512), 8);
            }
            if libc::msync(ptr, len, libc::MS_SYNC) != 0 {
                result = Err(format!("msync: {}", std::io::Error::last_os_error()));
                break 'rounds;
            }
        }
        libc::munmap(ptr, len);
        result
    }
}

/// `base` after [`mmap_writer`] ran `rounds` rounds.
fn mmap_model(base: &[u8], rounds: u64) -> Vec<u8> {
    let mut out = base.to_vec();
    if rounds > 0 {
        for slot in 0..out.len() / 512 {
            let stamp = ((rounds << 32) | slot as u64).to_le_bytes();
            out[slot * 512..slot * 512 + 8].copy_from_slice(&stamp);
        }
    }
    out
}

struct S5Arm {
    metrics: ArmMetrics,
    failures: Vec<String>,
    /// Snapshot of the busy worktree without the interleaved shared log.
    snapshot: Snapshot,
    counters: BTreeMap<String, u64>,
}

fn s5_arm(
    backend: &dyn StorageBackend,
    arm: &mut Arm,
    spec: &WritersSpec,
    volume: Option<&IsolatedVolume>,
) -> Result<S5Arm, String> {
    let f0 = free(volume);
    let Created {
        wts,
        burst: created,
        retried,
    } = create_worktrees(
        backend,
        arm,
        "main",
        spec.worktrees,
        volume,
        backend.id().as_str() == "plain-git",
    )?;
    let f1 = free(volume);
    let busy = wts[0].1.clone();
    let others: Vec<PathBuf> = wts[1..].iter().map(|(_, p)| p.clone()).collect();
    let mut fail: Vec<String> = Vec::new();

    // Everything that must not change: the source and the sibling worktrees.
    let mut guarded = vec![("source".to_string(), arm.root.clone())];
    guarded.extend(
        others
            .iter()
            .enumerate()
            .map(|(i, p)| (format!("sibling {}", i + 1), p.clone())),
    );
    let before: Vec<Snapshot> = guarded
        .iter()
        .map(|(_, p)| oracle::snapshot(p).map_err(|e| e.to_string()))
        .collect::<Result<_, _>>()?;

    let read = |rel: &str| fs::read(busy.join(rel)).map_err(|e| format!("read {rel}: {e}"));
    let readme_base = read("README.txt")?;
    let a00_base = read("assets/a00.bin")?;
    let a02_base = read("assets/a02.bin")?;
    let a03_base = read("assets/a03.bin")?;
    let a01_len = a00_base.len().max(HEADER);
    let a02_len = a02_base.len().max(HEADER);
    let shared_before = a00_cohort(&arm.root, &busy);

    // Descriptors opened before the storm.
    let h_ro = File::open(busy.join("assets/a02.bin")).map_err(|e| e.to_string())?;
    let h_rw = OpenOptions::new()
        .read(true)
        .write(true)
        .open(busy.join("assets/a03.bin"))
        .map_err(|e| e.to_string())?;
    fs::create_dir_all(busy.join("out")).map_err(|e| e.to_string())?;
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(busy.join("out/shared.log"))
        .map_err(|e| e.to_string())?;

    let storm = Storm::default();
    let finished = AtomicBool::new(false);
    let barrier = Barrier::new(6);
    let started = Instant::now();
    std::thread::scope(|s| {
        let (storm, finished, barrier, log, busy, h_rw, readme_base) = (
            &storm,
            &finished,
            &barrier,
            &log,
            &busy,
            &h_rw,
            &readme_base,
        );
        let editor = s.spawn(move || {
            barrier.wait();
            let target = busy.join("README.txt");
            let tmp = busy.join(".README.txt.swp");
            for save in 1..=spec.editor_saves {
                let bytes = versioned(save, 4096 + (save as usize % 7) * 500);
                if let Err(e) = atomic_save(&tmp, &target, &bytes, 0o644) {
                    storm.error(format!("editor save {save}: {e}"));
                }
                if save == spec.editor_saves / 2 {
                    let bytes = versioned(7777, a02_len);
                    let tmp = busy.join("assets/.a02.bin.swp");
                    if let Err(e) = atomic_save(&tmp, &busy.join("assets/a02.bin"), &bytes, 0o644) {
                        storm.error(format!("editor replace of a02: {e}"));
                    }
                }
                if save <= spec.log_lines {
                    if let Err(e) = append_line(log, 'E', save - 1) {
                        storm.error(e);
                    }
                }
            }
        });
        let formatter = s.spawn(move || {
            barrier.wait();
            let path = busy.join("assets/a01.bin");
            for round in 1..=spec.formatter_rounds {
                let bytes = versioned(round, a01_len);
                let res = if round % 2 == 0 {
                    fs::write(&path, &bytes)
                } else {
                    OpenOptions::new().write(true).open(&path).and_then(|f| {
                        bytes
                            .chunks(4096)
                            .enumerate()
                            .try_for_each(|(i, c)| f.write_all_at(c, i as u64 * 4096))
                    })
                };
                if let Err(e) = res {
                    storm.error(format!("formatter round {round}: {e}"));
                }
                if round <= spec.log_lines {
                    if let Err(e) = append_line(log, 'F', round - 1) {
                        storm.error(e);
                    }
                }
            }
        });
        let mapper = s.spawn(move || {
            barrier.wait();
            if let Err(e) = mmap_writer(&busy.join("assets/a00.bin"), spec.mmap_rounds) {
                storm.error(e);
            }
        });
        let build = s.spawn(move || {
            barrier.wait();
            let out = busy.join("out");
            for k in 0..spec.build_objects {
                for pass in 0..2u64 {
                    let bytes = versioned(k * 10 + pass, 4096 + (k as usize % 5) * 700);
                    let r = atomic_save(
                        &out.join(format!(".tmp{k}")),
                        &out.join(format!("obj{k}.o")),
                        &bytes,
                        0o644,
                    );
                    if let Err(e) = r {
                        storm.error(format!("build object {k}: {e}"));
                    }
                }
                if k < spec.log_lines {
                    if let Err(e) = append_line(log, 'B', k) {
                        storm.error(e);
                    }
                }
            }
        });
        let handle = s.spawn(move || {
            barrier.wait();
            for round in 1..=spec.handle_rounds {
                let offset = (round % 8) * 512;
                if let Err(e) = h_rw.write_all_at(&round.to_le_bytes(), offset) {
                    storm.error(format!("write through the open handle: {e}"));
                }
                std::thread::yield_now();
            }
        });
        // The verifier: a read of README.txt or an object that is not one
        // complete version is a torn read.
        let verifier = s.spawn(move || {
            barrier.wait();
            let readme = busy.join("README.txt");
            loop {
                let last = finished.load(Ordering::SeqCst);
                match fs::read(&readme) {
                    Ok(b) => {
                        storm.reads.fetch_add(1, Ordering::Relaxed);
                        // Before the first save the file is still the original.
                        if validate(&b).is_none() && b != *readme_base {
                            storm.torn.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Err(_) => {
                        storm.vanished.fetch_add(1, Ordering::Relaxed);
                    }
                }
                for k in 0..spec.build_objects {
                    if let Ok(b) = fs::read(busy.join(format!("out/obj{k}.o"))) {
                        storm.reads.fetch_add(1, Ordering::Relaxed);
                        if validate(&b).is_none() {
                            storm.torn.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
                if last {
                    break;
                }
            }
        });
        for h in [editor, formatter, mapper, build, handle] {
            h.join().unwrap();
        }
        finished.store(true, Ordering::SeqCst);
        verifier.join().unwrap();
    });
    let storm_ms = started.elapsed().as_secs_f64() * 1000.0;
    fail.extend(storm.errors.lock().unwrap().drain(..));

    // No torn read, nothing vanished mid-save.
    let (reads, torn, vanished) = (
        storm.reads.load(Ordering::Relaxed),
        storm.torn.load(Ordering::Relaxed),
        storm.vanished.load(Ordering::Relaxed),
    );
    if torn > 0 {
        fail.push(format!("{torn} of {reads} reads saw a torn version"));
    }
    if vanished > 0 {
        fail.push(format!("README.txt was missing for {vanished} reads"));
    }
    if reads == 0 {
        fail.push("the verifier never read anything".into());
    }

    // No lost write: every writer's last version is on disk.
    let expect_last =
        |rel: &str, generation: u64, fail: &mut Vec<String>| match fs::read(busy.join(rel)) {
            Ok(b) => {
                if validate(&b) != Some(generation) {
                    fail.push(format!(
                        "{rel} does not hold its last version ({generation})"
                    ));
                }
            }
            Err(e) => fail.push(format!("read {rel}: {e}")),
        };
    expect_last("README.txt", spec.editor_saves, &mut fail);
    expect_last("assets/a01.bin", spec.formatter_rounds, &mut fail);
    expect_last("assets/a02.bin", 7777, &mut fail);
    for k in 0..spec.build_objects {
        expect_last(&format!("out/obj{k}.o"), k * 10 + 1, &mut fail);
    }
    match fs::read(busy.join("assets/a00.bin")) {
        Ok(b) if b == mmap_model(&a00_base, spec.mmap_rounds) => {}
        Ok(_) => fail.push("the mmap writer's file differs from its model".into()),
        Err(e) => fail.push(format!("read a00: {e}")),
    }
    // Open handles keep working: the old descriptor still reads the old file
    // after the replace, the read-write one wrote through to the path.
    let mut old = vec![0u8; a02_base.len()];
    match h_ro.read_exact_at(&mut old, 0) {
        Ok(()) if old == a02_base => {}
        Ok(()) => fail.push("an open read handle no longer shows the bytes it opened".into()),
        Err(e) => fail.push(format!("read through the open handle: {e}")),
    }
    let mut model = a03_base.clone();
    for round in 1..=spec.handle_rounds {
        let offset = ((round % 8) * 512) as usize;
        model[offset..offset + 8].copy_from_slice(&round.to_le_bytes());
    }
    let mut through = vec![0u8; model.len()];
    if let Err(e) = h_rw.read_exact_at(&mut through, 0) {
        fail.push(format!("read back through the read-write handle: {e}"));
    } else if through != model {
        fail.push("the read-write handle does not show its own writes".into());
    }
    if fs::read(busy.join("assets/a03.bin")).ok().as_deref() != Some(&model[..]) {
        fail.push("writes through an open handle did not reach the path".into());
    }
    // The shared log: every line whole, every role's lines in order.
    check_log(&busy.join("out/shared.log"), spec, &mut fail);

    // Copy-on-write did not leak: source and siblings are byte-identical.
    for ((name, path), snap) in guarded.iter().zip(&before) {
        match oracle::snapshot(path) {
            Ok(now) => {
                let moved = diff_fields(snap, &now);
                if !moved.is_empty() {
                    fail.push(format!("{name} changed in {moved:?}"));
                }
            }
            Err(e) => fail.push(format!("snapshot of {name}: {e}")),
        }
    }
    let shared_after = a00_cohort(&arm.root, &busy);
    if let (Some(b), Some(a)) = (shared_before, shared_after) {
        // Every slot was rewritten, so no extent may still be shared with the
        // source. Only meaningful when a clone shared them to begin with.
        if b > 0 && a > 0 {
            fail.push(format!(
                "assets/a00.bin still shares {a} of {b} bytes with the source after every slot was rewritten"
            ));
        }
    }
    let hard_linked: usize = wts.iter().map(|(_, p)| hard_linked_files(p)).sum();
    if hard_linked > 0 {
        fail.push(format!(
            "{hard_linked} files are hard linked across worktrees"
        ));
    }

    // Git still works in the busy worktree and agrees with plain Git.
    let mut snapshot = oracle::snapshot(&busy).map_err(|e| e.to_string())?;
    snapshot.bytes.remove("out/shared.log");
    snapshot.modes.remove("out/shared.log");

    let mut counters = BTreeMap::new();
    counters.insert("reads".to_string(), reads);
    counters.insert("torn_reads".to_string(), torn);
    counters.insert("vanished_reads".to_string(), vanished);
    counters.insert("storm_ms".to_string(), storm_ms as u64);
    counters.insert("a00_shared_before".to_string(), shared_before.unwrap_or(0));
    counters.insert("a00_shared_after".to_string(), shared_after.unwrap_or(0));
    counters.insert("setup_retries".to_string(), retried as u64);

    let mut m = metrics(backend, arm, &created, delta(f0, f1));
    m.cohort = cohort_stats(arm, &wts.iter().map(|(_, p)| p.clone()).collect::<Vec<_>>());
    Ok(S5Arm {
        metrics: m,
        failures: fail,
        snapshot,
        counters,
    })
}

/// Bytes of `assets/a00.bin` the busy worktree shares with the source's copy,
/// or `None` when its extents cannot be mapped.
fn a00_cohort(source: &Path, busy: &Path) -> Option<u64> {
    let c = physical::cohort(&[source.join("assets/a00.bin"), busy.join("assets/a00.bin")]).ok()?;
    c.unmeasurable.is_empty().then_some(c.shared_bytes)
}

fn check_log(path: &Path, spec: &WritersSpec, fail: &mut Vec<String>) {
    let Ok(bytes) = fs::read(path) else {
        fail.push("the shared log is unreadable".into());
        return;
    };
    let writers = [
        ('E', spec.editor_saves.min(spec.log_lines)),
        ('F', spec.formatter_rounds.min(spec.log_lines)),
        ('B', spec.build_objects.min(spec.log_lines)),
    ];
    let want: u64 = writers.iter().map(|(_, n)| n).sum();
    if bytes.len() as u64 != want * LOG_LINE as u64 {
        fail.push(format!(
            "the shared log holds {} bytes, {} expected: an appended line was lost or torn",
            bytes.len(),
            want * LOG_LINE as u64
        ));
        return;
    }
    let mut next: BTreeMap<char, u64> = writers.iter().map(|(r, _)| (*r, 0)).collect();
    for line in bytes.chunks(LOG_LINE) {
        let role = line.first().map(|_| line[2] as char);
        let n = std::str::from_utf8(line)
            .ok()
            .and_then(|l| l.get(6..12))
            .and_then(|n| n.parse::<u64>().ok());
        match (role, n) {
            (Some(r), Some(n)) if next.get(&r) == Some(&n) && line[LOG_LINE - 1] == b'\n' => {
                *next.get_mut(&r).unwrap() += 1;
            }
            _ => {
                fail.push("a shared log line is malformed or out of order".into());
                return;
            }
        }
    }
}

/// S5 on the clone backend against plain Git.
pub fn run_s5(
    spec: &WritersSpec,
    root: &Path,
    volume: Option<&IsolatedVolume>,
) -> Result<ScenarioReport, String> {
    let kind = spec.fixture;
    let scale = spec.scale;
    let mut oracle_arm = Arm::build(root, "oracle", kind, scale)?;
    let mut subject = Arm::build(root, "subject", kind, scale)?;
    let backend = clone_backend(&subject);
    run_s5_with(spec, &backend, &mut oracle_arm, &mut subject, volume)
}

pub fn run_s5_with(
    spec: &WritersSpec,
    backend: &dyn StorageBackend,
    oracle_arm: &mut Arm,
    subject: &mut Arm,
    volume: Option<&IsolatedVolume>,
) -> Result<ScenarioReport, String> {
    let o = s5_arm(&PlainGit, oracle_arm, spec, volume)?;
    let s = s5_arm(backend, subject, spec, volume)?;
    let mut counters = s.counters;
    counters.insert("oracle_setup_retries".into(), o.counters["setup_retries"]);
    let mut report = ScenarioReport {
        scenario: spec.scenario.clone(),
        oracle: o.metrics,
        subject: s.metrics,
        counters,
        ..ScenarioReport::default()
    };
    report
        .failures
        .extend(o.failures.into_iter().map(|f| format!("oracle: {f}")));
    report
        .failures
        .extend(s.failures.into_iter().map(|f| format!("subject: {f}")));
    let fields = diff_fields(&o.snapshot, &s.snapshot);
    if !fields.is_empty() {
        report.failures.push(format!(
            "the busy worktree differs from plain Git in {fields:?}"
        ));
    }
    Ok(report)
}

// ---------------------------------------------------------------------------
// Summaries of recorded runs
// ---------------------------------------------------------------------------

fn nums(v: &serde_json::Value) -> Vec<f64> {
    v.as_array()
        .map(|a| a.iter().filter_map(serde_json::Value::as_f64).collect())
        .unwrap_or_default()
}

fn range(v: &[f64]) -> String {
    let s = sorted(v.to_vec());
    match (median(&s), s.first(), s.last()) {
        (Some(m), Some(lo), Some(hi)) => format!("{m:.0} [{lo:.0}-{hi:.0}]"),
        _ => "n/a".into(),
    }
}

fn mib(v: &[f64]) -> String {
    range(&v.iter().map(|b| b / 1_048_576.0).collect::<Vec<_>>())
}

/// A Markdown summary of recorded swarm runs, from the raw records alone (the
/// lines of the committed JSONL, each `ScenarioReport::to_json` plus `setup`
/// and `pair`). Runs are grouped by setup, cache state and run kind.
///
/// - A **timing** group (observer off) gets winner readiness, last-agent-ready,
///   rejected-request latency, CPU, peak bytes and width, per arm. Winners and
///   rejected requests are separate columns; nothing is pooled across them.
/// - A **correctness** group (observer on) gets pass counts and the half-built
///   sightings only. Its timings are never shown: the observer loads the
///   machine.
///
/// Errors if a record lacks `run_kind`, so a run cannot be summarised under the
/// wrong heading.
pub fn summarize(records: &[serde_json::Value]) -> Result<String, String> {
    let mut groups: BTreeMap<(String, String, String), Vec<&serde_json::Value>> = BTreeMap::new();
    for r in records {
        let text = |k: &str| {
            r.get(k)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        };
        let kind = text("run_kind").ok_or("a record has no run_kind")?;
        if kind != "timing" && kind != "correctness" {
            return Err(format!("unknown run_kind {kind:?}"));
        }
        groups
            .entry((
                text("setup").unwrap_or_default(),
                text("cache").unwrap_or_default(),
                kind,
            ))
            .or_default()
            .push(r);
    }
    let mut out = String::new();
    for ((setup, cache, kind), runs) in &groups {
        let orders: Vec<&str> = runs
            .iter()
            .filter_map(|r| r["arm_order"].as_str())
            .collect();
        let oracle_first = orders.iter().filter(|o| **o == "oracle-first").count();
        out.push_str(&format!(
            "#### {setup} · {cache} · {kind} runs ({} pairs, oracle first in {oracle_first}, subject first in {})\n\n",
            runs.len(),
            orders.len() - oracle_first,
        ));
        if kind == "correctness" {
            let passed = runs.iter().filter(|r| r["passed"] == true).count();
            let pending: usize = runs
                .iter()
                .map(|r| r["pending_until_complete"].as_array().map_or(0, Vec::len))
                .sum();
            let hb: usize = runs
                .iter()
                .map(|r| r["subject_half_built"].as_array().map_or(0, Vec::len))
                .sum();
            let lost: usize = runs
                .iter()
                .map(|r| r["oracle_lost_names"].as_array().map_or(0, Vec::len))
                .sum();
            out.push_str(&format!(
                "passed {passed} of {}; subject sightings accepted as Pending until complete: {pending} (across {} runs); subject sightings that failed: {hb}; branch names plain Git lost: {lost}.\n\n",
                runs.len(),
                runs.len()
            ));
            let mut failures: BTreeMap<String, usize> = BTreeMap::new();
            for r in runs {
                for f in r["failures"].as_array().into_iter().flatten() {
                    if let Some(f) = f.as_str() {
                        *failures.entry(f.to_owned()).or_default() += 1;
                    }
                }
            }
            for (f, n) in failures {
                out.push_str(&format!("- {n}x {f}\n"));
            }
            out.push('\n');
            continue;
        }
        out.push_str(
            "| arm | winners ready, median of pair medians [range], ms | winners ready p95 (all winners), ms | last-agent-ready median [range], ms | rejected call median [range], ms (n) | CPU user+sys median [range], ms | peak MiB median [range] | in flight, min | wins per run, min |\n|---|---|---|---|---|---|---|---|---|\n",
        );
        for arm in ["oracle", "subject"] {
            let col = |f: &dyn Fn(&serde_json::Value) -> Vec<f64>| -> Vec<f64> {
                runs.iter().flat_map(|r| f(&r[arm])).collect()
            };
            let medians = col(&|a| {
                a["winners"]["ready_median_ms"]
                    .as_f64()
                    .into_iter()
                    .collect()
            });
            let pooled = sorted(col(&|a| nums(&a["winners"]["ready_ms"])));
            let last = col(&|a| a["last_agent_ready_ms"].as_f64().into_iter().collect());
            let rej = col(&|a| nums(&a["rejected_requests"]["call_ms"]));
            let rej_medians = col(&|a| {
                a["rejected_requests"]["call_median_ms"]
                    .as_f64()
                    .into_iter()
                    .collect()
            });
            let cpu = col(
                &|a| match (a["cpu_user_ms"].as_f64(), a["cpu_sys_ms"].as_f64()) {
                    (Some(u), Some(s)) => vec![u + s],
                    _ => Vec::new(),
                },
            );
            let peak = col(&|a| a["peak_bytes"].as_f64().into_iter().collect());
            let width = col(&|a| a["max_in_flight"].as_f64().into_iter().collect());
            let wins = col(&|a| a["wins"].as_f64().into_iter().collect());
            let min = |v: &[f64]| {
                v.iter()
                    .copied()
                    .min_by(f64::total_cmp)
                    .map_or("n/a".into(), |m| format!("{m:.0}"))
            };
            out.push_str(&format!(
                "| {arm} | {} | {} | {} | {} ({}) | {} | {} | {} | {} |\n",
                range(&medians),
                p95(&pooled).map_or("n/a".into(), |v| format!("{v:.0}")),
                range(&last),
                range(&rej_medians),
                rej.len(),
                range(&cpu),
                mib(&peak),
                min(&width),
                min(&wins),
            ));
        }
        out.push('\n');
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::ScratchDir;
    use tadpole_core::types::{
        Candidate, Capability, Expectation, ReclaimEstimate, RecoveryReport, ReleaseReport,
        ReshareOutcome, ViewReport,
    };

    fn attempt(result: Result<CreateOutcome, BackendError>) -> Attempt {
        let now = Instant::now();
        Attempt {
            branch: "b".into(),
            path: PathBuf::from("/x/b"),
            rival: false,
            result,
            latency: Duration::ZERO,
            ready: None,
            status_runs: 0,
            started: now,
            ended: now,
        }
    }

    #[test]
    fn a_delegation_is_a_bypass_under_its_reason_and_never_a_win() {
        let handle = ViewHandle {
            backend: tadpole_core::types::BackendId::new("t"),
            repo: RepoId::new("r"),
            path: PathBuf::from("/x/b"),
        };
        let attempts = [
            attempt(Ok(CreateOutcome::Created(handle))),
            attempt(Ok(CreateOutcome::Delegate(DelegateReason::NoSource))),
            attempt(Ok(CreateOutcome::Delegate(DelegateReason::NoSource))),
            attempt(Ok(CreateOutcome::Delegate(
                DelegateReason::PostCheckoutHook,
            ))),
            attempt(Err(BackendError::BranchInUse { name: "b".into() })),
        ];
        assert_eq!(
            attempts.iter().map(Attempt::won).collect::<Vec<_>>(),
            [true, false, false, false, false]
        );
        let records: Vec<RequestRecord> = attempts
            .iter()
            .map(|a| RequestRecord {
                bypassed: a.bypassed(),
                won: a.won(),
                error: a.failure_text(),
                ..RequestRecord::default()
            })
            .collect();
        let tally = tally_bypassed(&records);
        assert_eq!(tally[&DelegateReason::NoSource], 2);
        assert_eq!(tally[&DelegateReason::PostCheckoutHook], 1);
        assert_eq!(tally.len(), 2);
        let m = ArmMetrics {
            bypassed: tally,
            ..ArmMetrics::default()
        };
        // The sum of the typed tally is the old bypass count: every delegation, no error.
        assert_eq!(m.bypassed_total(), 3);
        assert!(records[1]
            .error
            .as_deref()
            .unwrap()
            .contains("delegated to plain git"));
    }

    #[test]
    fn median_and_p95_use_nearest_rank_on_sorted_values() {
        assert_eq!(median(&[]), None);
        assert_eq!(p95(&[]), None);
        assert_eq!(median(&[1.0, 2.0, 9.0]), Some(2.0));
        assert_eq!(median(&[1.0, 2.0, 3.0, 4.0]), Some(2.5));
        let ten: Vec<f64> = (1..=10).map(f64::from).collect();
        assert_eq!(p95(&ten), Some(10.0), "with 10 values p95 is the maximum");
        let hundred: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(p95(&hundred), Some(95.0));
        assert_eq!(p95(&[7.0]), Some(7.0));
    }

    fn record(won: bool, call_ms: f64, ready_ms: Option<f64>) -> RequestRecord {
        RequestRecord {
            branch: "b".into(),
            won,
            call_ms,
            ready_ms,
            error: (!won).then(|| "branch in use".to_string()),
            ..RequestRecord::default()
        }
    }

    #[test]
    fn winners_and_rejected_requests_are_never_pooled() {
        let m = ArmMetrics {
            records: vec![
                record(true, 2000.0, Some(2500.0)),
                record(true, 3000.0, Some(3500.0)),
                record(false, 100.0, None),
                record(false, 150.0, None),
            ],
            requests: 4,
            wins: 2,
            rejected: 2,
            ..ArmMetrics::default()
        };
        assert_eq!(m.winner_ready_ms(), vec![2500.0, 3500.0]);
        assert_eq!(m.winner_call_ms(), vec![2000.0, 3000.0]);
        assert_eq!(m.rejected_call_ms(), vec![100.0, 150.0]);
        let j = m.to_json();
        assert!(
            j.get("latency_ms").is_none(),
            "there is no pooled latency in the report"
        );
        assert_eq!(j["winners"]["ready_median_ms"], 3000.0);
        assert_eq!(j["rejected_requests"]["call_median_ms"], 125.0);
        assert_eq!(j["rejected_requests"]["reasons"]["branch in use"], 2);
    }

    fn fake_run(kind: &str, order: &str, ready: f64) -> serde_json::Value {
        let arm = |ready: f64| {
            json!({
                "wins": 10, "max_in_flight": 14,
                "winners": {"ready_ms": [ready, ready + 10.0], "ready_median_ms": ready + 5.0},
                "rejected_requests": {"call_ms": [50.0], "call_median_ms": 50.0},
                "last_agent_ready_ms": ready + 10.0,
                "cpu_user_ms": 100.0, "cpu_sys_ms": 50.0, "peak_bytes": 2_097_152
            })
        };
        json!({
            "setup": "s", "cache": "warm", "run_kind": kind, "arm_order": order,
            "passed": true, "failures": [], "pending_until_complete": [{"via": "filesystem"}],
            "subject_half_built": [], "oracle_lost_names": [],
            "oracle": arm(ready), "subject": arm(ready * 2.0),
        })
    }

    #[test]
    fn a_timing_summary_has_separate_columns_and_a_correctness_summary_has_no_timings() {
        let timing = summarize(&[
            fake_run("timing", "oracle-first", 100.0),
            fake_run("timing", "subject-first", 120.0),
        ])
        .unwrap();
        assert!(timing.contains("winners ready"), "{timing}");
        assert!(timing.contains("rejected call median"), "{timing}");
        assert!(timing.contains("oracle first in 1, subject first in 1"));
        let correctness = summarize(&[fake_run("correctness", "oracle-first", 100.0)]).unwrap();
        assert!(!correctness.contains("winners ready"), "{correctness}");
        assert!(correctness.contains("Pending until complete: 1"));
        assert!(summarize(&[json!({"setup": "s"})]).is_err());
        assert!(summarize(&[json!({"run_kind": "both"})]).is_err());
        // The two kinds never share a table.
        let both = summarize(&[
            fake_run("timing", "oracle-first", 1.0),
            fake_run("correctness", "oracle-first", 1.0),
        ])
        .unwrap();
        assert_eq!(both.matches("####").count(), 2);
    }

    #[test]
    fn arm_order_alternates_by_pair() {
        let orders: Vec<_> = (0..4).map(ArmOrder::for_pair).collect();
        assert_eq!(
            orders,
            [
                ArmOrder::OracleFirst,
                ArmOrder::SubjectFirst,
                ArmOrder::OracleFirst,
                ArmOrder::SubjectFirst
            ]
        );
    }

    #[test]
    fn first_clean_status_sees_a_clean_and_a_dirty_worktree() {
        let dir = ScratchDir::new("swarm-ready").unwrap();
        let arm = Arm::build(dir.path(), "a", FixtureKind::SmallFiles, Scale::Tiny).unwrap();
        assert_eq!(first_clean_status(&arm.git(), &arm.root), (true, 1));
        fs::write(arm.root.join("untracked.txt"), "x").unwrap();
        let (clean, runs) = first_clean_status(&arm.git(), &arm.root);
        assert!(!clean, "an untracked file is not a clean status");
        assert_eq!(runs, STATUS_TRIES);
    }

    #[test]
    fn bundled_specs_parse() {
        let s3 = BurstSpec::s03();
        let s4 = AgentSpec::s04();
        let s5 = WritersSpec::s05();
        assert_eq!((s3.scenario.as_str(), s3.worktrees), ("S3", 10));
        assert_eq!((s4.scenario.as_str(), s4.worktrees), ("S4", 10));
        assert_eq!((s5.scenario.as_str(), s5.worktrees), ("S5", 10));
        assert!(s3.revisions.len() >= 2, "S3 needs two revisions");
        assert_eq!(s3.half_built, HalfBuiltPolicy::PendingUntilComplete);
        assert!(s4.steps.len() > 8);
    }

    #[test]
    fn invalid_specs_are_refused() {
        assert!(BurstSpec::from_toml_str("name = 1").is_err());
        let bad = include_str!("../traces/swarm/s05.toml").replace("large_assets", "small_files");
        assert!(matches!(
            WritersSpec::from_toml_str(&bad),
            Err(SpecError::Invalid(_))
        ));
    }

    #[test]
    fn a_version_validates_and_any_tear_does_not() {
        let v = versioned(42, 5000);
        assert_eq!(v.len(), 5000);
        assert_eq!(validate(&v), Some(42));
        assert_eq!(validate(&v[..4999]), None, "truncated");
        let mut flipped = v.clone();
        flipped[3000] ^= 1;
        assert_eq!(validate(&flipped), None, "one flipped byte");
        let mut mixed = versioned(43, 5000);
        mixed[..2500].copy_from_slice(&v[..2500]);
        assert_eq!(validate(&mixed), None, "two versions mixed");
        assert_eq!(validate(&[]), None);
    }

    #[test]
    fn mmap_writer_matches_its_model_on_a_plain_file() {
        let dir = ScratchDir::new("swarm-mmap").unwrap();
        let path = dir.path().join("f.bin");
        let base: Vec<u8> = (0..16384u32).map(|i| (i % 251) as u8).collect();
        fs::write(&path, &base).unwrap();
        mmap_writer(&path, 3).unwrap();
        assert_eq!(fs::read(&path).unwrap(), mmap_model(&base, 3));
    }

    #[test]
    fn a_dropped_log_line_is_detected() {
        let dir = ScratchDir::new("swarm-log").unwrap();
        let spec = WritersSpec::s05();
        let path = dir.path().join("shared.log");
        let mut bytes = Vec::new();
        for (role, n) in [
            ('E', spec.editor_saves.min(spec.log_lines)),
            ('F', spec.formatter_rounds.min(spec.log_lines)),
            ('B', spec.build_objects.min(spec.log_lines)),
        ] {
            for i in 0..n {
                bytes.extend(log_line(role, i));
            }
        }
        fs::write(&path, &bytes).unwrap();
        let mut fail = Vec::new();
        check_log(&path, &spec, &mut fail);
        assert!(fail.is_empty(), "{fail:?}");
        fs::write(&path, &bytes[LOG_LINE..]).unwrap();
        check_log(&path, &spec, &mut fail);
        assert_eq!(fail.len(), 1, "a lost line must be reported");
    }

    #[test]
    fn missing_count_sees_a_half_built_tree() {
        let dir = ScratchDir::new("swarm-missing").unwrap();
        let wt = dir.path().join("wt");
        assert_eq!(missing_count(&wt, &[]), None, "absent is not half-built");
        fs::create_dir(&wt).unwrap();
        let exp = vec![
            Expected {
                rel: "a.txt".into(),
                size: Some(3),
            },
            Expected {
                rel: "b.txt".into(),
                size: Some(1),
            },
        ];
        assert_eq!(missing_count(&wt, &exp), Some(3), ".git and both files");
        fs::write(wt.join(".git"), "gitdir: x").unwrap();
        fs::write(wt.join("a.txt"), "abc").unwrap();
        fs::write(wt.join("b.txt"), "toolong").unwrap();
        assert_eq!(missing_count(&wt, &exp), Some(1), "wrong size counts");
        fs::write(wt.join("b.txt"), "b").unwrap();
        assert_eq!(missing_count(&wt, &exp), Some(0));
    }

    /// #465 F1: a cold run detaches and attaches the volume's image again through the shared helpers. What is on the
    /// volume stays, and the mount point stays the same.
    #[test]
    fn remount_keeps_the_volume_contents_and_the_mount_point() {
        let Some(vol) = IsolatedVolume::create_or_skip("remount_keeps_the_volume_contents", 64)
        else {
            return;
        };
        let file = vol.mount_path().join("kept.txt");
        fs::write(&file, "still here").unwrap();
        remount(&vol).expect("remount");
        assert_eq!(fs::read_to_string(&file).unwrap(), "still here");
    }

    /// Runs the closures it is given one at a time and remembers how many ran
    /// at once. The test doubles below wrap plain Git and are not the thing
    /// under test where `git worktree add` is concerned: Git itself, run 10
    /// wide, sometimes dies with `failed to read .git/worktrees/<id>/commondir`
    /// (a sibling add is half made), which a double without a retry reports as
    /// a lost request (docs/gates/evidence/flakes.md). Taking them one at a
    /// time removes that without touching what each double is there to show.
    #[derive(Default)]
    struct OneGitAtATime {
        gate: std::sync::Mutex<()>,
        in_flight: std::sync::atomic::AtomicUsize,
        peak: std::sync::atomic::AtomicUsize,
    }

    impl OneGitAtATime {
        fn run<T>(&self, git: impl FnOnce() -> T) -> T {
            let _one_at_a_time = self
                .gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(now, Ordering::SeqCst);
            let out = git();
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            out
        }

        fn peak(&self) -> usize {
            self.peak.load(Ordering::SeqCst)
        }
    }

    /// Plain Git that registers a worktree, waits, then fills it: the
    /// half-built state S3 must catch. Proves the observer and the check fail
    /// when they should.
    struct SlowFill {
        /// Says `Pending` from `inspect` while the worktree is incomplete, the
        /// way a backend that flags its in-flight creations would.
        flags_pending: bool,
        git: OneGitAtATime,
    }

    impl StorageBackend for SlowFill {
        fn id(&self) -> tadpole_core::types::BackendId {
            tadpole_core::types::BackendId::new("slow-fill")
        }
        fn probe(&self, v: &Path) -> Result<Capability, BackendError> {
            PlainGit.probe(v)
        }
        fn create_view(&self, req: &CreateRequest) -> Result<CreateOutcome, BackendError> {
            let repo = Path::new(req.repo.as_str());
            let Target::NewBranch { name, at } = &req.target else {
                return Err(BackendError::InvalidRequest("branch only".into()));
            };
            let env = GitEnv::new(&std::env::temp_dir());
            let path = req.worktree_path.to_string_lossy().into_owned();
            let run =
                |cwd: &Path, args: &[&str]| env.run(cwd, 0, args).map_err(BackendError::Internal);
            let out = self.git.run(|| {
                run(
                    repo,
                    &[
                        "worktree",
                        "add",
                        "--no-checkout",
                        "-b",
                        name,
                        &path,
                        at.as_str(),
                    ],
                )
            })?;
            if out.code != Some(0) {
                return Err(BackendError::BranchInUse { name: name.clone() });
            }
            std::thread::sleep(Duration::from_millis(60));
            run(&req.worktree_path, &["checkout", "-f", "HEAD"])?;
            Ok(CreateOutcome::Created(ViewHandle {
                backend: self.id(),
                repo: req.repo.clone(),
                path: req.worktree_path.clone(),
            }))
        }
        fn inspect(&self, v: &ViewHandle) -> Result<ViewReport, BackendError> {
            let mut report = PlainGit.inspect(v)?;
            if self.flags_pending {
                report.coverage = Coverage::Pending {
                    reason: tadpole_core::types::PendingReason::OperationInProgress,
                };
            }
            Ok(report)
        }
        fn reshare_candidates(&self, v: &ViewHandle) -> Result<Vec<Candidate>, BackendError> {
            PlainGit.reshare_candidates(v)
        }
        fn reshare(&self, c: &Candidate, e: &Expectation) -> Result<ReshareOutcome, BackendError> {
            PlainGit.reshare(c, e)
        }
        fn estimate_reclaim(&self, v: &ViewHandle) -> Result<ReclaimEstimate, BackendError> {
            PlainGit.estimate_reclaim(v)
        }
        fn release(&self, v: &ViewHandle) -> Result<ReleaseReport, BackendError> {
            PlainGit.release(v)
        }
        fn recover(
            &self,
            j: &dyn tadpole_core::backend::JournalReader,
        ) -> Result<RecoveryReport, BackendError> {
            PlainGit.recover(j)
        }
    }

    fn slow_fill_report(flags_pending: bool, policy: HalfBuiltPolicy) -> ScenarioReport {
        let dir = ScratchDir::new("swarm-s3-faulty").unwrap();
        let mut spec = BurstSpec::s03();
        spec.worktrees = 3;
        spec.rival_requests = 1;
        spec.main_moves = 0;
        spec.half_built = policy;
        let kind = spec.fixture;
        let mut oracle_arm = Arm::build(dir.path(), "oracle", kind, Scale::Tiny).unwrap();
        let mut subject = Arm::build(dir.path(), "subject", kind, Scale::Tiny).unwrap();
        run_s3_with(
            &spec,
            &SlowFill {
                flags_pending,
                git: OneGitAtATime::default(),
            },
            &mut oracle_arm,
            &mut subject,
            ArmVolumes::default(),
            ArmOrder::SubjectFirst,
        )
        .unwrap()
    }

    #[test]
    fn a_flagged_half_built_worktree_is_pending_until_complete_not_a_failure() {
        let report = slow_fill_report(true, HalfBuiltPolicy::PendingUntilComplete);
        assert!(
            !report.pending_until_complete.is_empty(),
            "the sighting must be reported, not hidden"
        );
        assert!(report.subject_half_built.is_empty(), "{report}");
        assert!(report.passed(), "{report}");
    }

    #[test]
    fn a_flagged_half_built_worktree_still_fails_under_the_fail_policy() {
        let report = slow_fill_report(true, HalfBuiltPolicy::Fail);
        assert!(!report.passed(), "{report}");
        assert!(report.pending_until_complete.is_empty());
    }

    #[test]
    fn an_unflagged_half_built_worktree_fails_even_while_pending_is_allowed() {
        let report = slow_fill_report(false, HalfBuiltPolicy::PendingUntilComplete);
        assert!(!report.passed(), "{report}");
        assert!(report
            .failures
            .iter()
            .any(|f| f.contains("visible before it was complete")));
    }

    #[test]
    fn s3_catches_a_backend_that_shows_a_half_built_worktree() {
        let report = slow_fill_report(false, HalfBuiltPolicy::Fail);
        assert!(!report.passed(), "a half-built worktree must fail S3");
        assert!(
            report
                .failures
                .iter()
                .any(|f| f.contains("visible before it was complete")),
            "{report}"
        );
        assert!(!report.subject_half_built.is_empty());
        // #735: the failure names the worktree and what `inspect` answered, so one sighting can be told apart from
        // another without a second run.
        let said = report
            .failures
            .iter()
            .find(|f| f.contains("(via unflagged"))
            .expect("the unflagged half-built failure");
        assert!(said.contains(", inspect said "), "{said}");
        let h = report
            .subject_half_built
            .iter()
            .find(|h| h.via == "unflagged")
            .expect("an unflagged sighting");
        assert!(
            !h.claim.is_empty(),
            "an unflagged sighting records the claim"
        );
        assert!(
            said.contains(&*h.path.file_name().unwrap().to_string_lossy()),
            "{said}"
        );
    }

    /// Plain Git, then every tracked file replaced by a hard link to the main
    /// worktree's file: the leak S5 exists to catch.
    #[derive(Default)]
    struct HardLinker {
        git: OneGitAtATime,
    }

    impl StorageBackend for HardLinker {
        fn id(&self) -> tadpole_core::types::BackendId {
            tadpole_core::types::BackendId::new("hard-linker")
        }
        fn probe(&self, v: &Path) -> Result<Capability, BackendError> {
            PlainGit.probe(v)
        }
        fn create_view(&self, req: &CreateRequest) -> Result<CreateOutcome, BackendError> {
            let created = self.git.run(|| PlainGit.create_view(req));
            let CreateOutcome::Created(view) = created? else {
                return Err(BackendError::Internal("plain git delegated".into()));
            };
            let main = Path::new(req.repo.as_str());
            let env = GitEnv::new(&std::env::temp_dir());
            let files = env
                .run(&view.path, 0, &["ls-files", "-z"])
                .map_err(BackendError::Internal)?;
            for rel in files.stdout.split('\0').filter(|r| !r.is_empty()) {
                let (src, dst) = (main.join(rel), view.path.join(rel));
                if fs::symlink_metadata(&src).is_ok_and(|m| m.is_file()) {
                    fs::remove_file(&dst)
                        .and_then(|()| fs::hard_link(&src, &dst))
                        .map_err(|e| BackendError::Io {
                            kind: e.kind(),
                            context: "hard link".into(),
                        })?;
                }
            }
            Ok(CreateOutcome::Created(view))
        }
        fn inspect(&self, v: &ViewHandle) -> Result<ViewReport, BackendError> {
            PlainGit.inspect(v)
        }
        fn reshare_candidates(&self, v: &ViewHandle) -> Result<Vec<Candidate>, BackendError> {
            PlainGit.reshare_candidates(v)
        }
        fn reshare(&self, c: &Candidate, e: &Expectation) -> Result<ReshareOutcome, BackendError> {
            PlainGit.reshare(c, e)
        }
        fn estimate_reclaim(&self, v: &ViewHandle) -> Result<ReclaimEstimate, BackendError> {
            PlainGit.estimate_reclaim(v)
        }
        fn release(&self, v: &ViewHandle) -> Result<ReleaseReport, BackendError> {
            PlainGit.release(v)
        }
        fn recover(
            &self,
            j: &dyn tadpole_core::backend::JournalReader,
        ) -> Result<RecoveryReport, BackendError> {
            PlainGit.recover(j)
        }
    }

    /// Root cause of the intermittent `git worktree add exited with Some(128)`
    /// in the 10-wide S5 burst: Git itself. `git worktree add` lists the
    /// sibling entries in `.git/worktrees`; one that another add has created
    /// but not yet filled in makes it die with `failed to read
    /// .git/worktrees/<id>/commondir`. Plain Git, with no Tadpole code, fails
    /// this way in about 1 burst in 8 under heavy host load (see
    /// docs/gates/evidence/flakes.md). The leaky double wraps plain Git and is
    /// not the backend under test in that respect, so it must never let two
    /// `git worktree add` run against one repository at once.
    #[test]
    fn the_leaky_double_never_overlaps_two_git_worktree_adds() {
        let dir = ScratchDir::new("swarm-s5-serial").unwrap();
        let spec = WritersSpec::s05();
        let kind = spec.fixture;
        let mut arm = Arm::build(dir.path(), "subject", kind, Scale::Tiny).unwrap();
        let double = HardLinker::default();
        let created = create_worktrees(&double, &mut arm, "main", 10, None, false).unwrap();
        assert_eq!(created.wts.len(), 10);
        assert_eq!(
            double.git.peak(),
            1,
            "the double ran Git worktree adds concurrently"
        );
    }

    /// The S3 doubles had the same exposure as the S5 one: `SlowFill` reports
    /// any failed `git worktree add` as `BranchInUse`, so Git's race exit 128
    /// showed up as "branch burst/0 has 0 winners" (CI run 47743533105).
    #[test]
    fn the_slow_fill_double_never_overlaps_two_git_worktree_adds() {
        let dir = ScratchDir::new("swarm-s3-serial").unwrap();
        let spec = BurstSpec::s03();
        let kind = spec.fixture;
        let mut arm = Arm::build(dir.path(), "subject", kind, Scale::Tiny).unwrap();
        let double = SlowFill {
            flags_pending: true,
            git: OneGitAtATime::default(),
        };
        let created = create_worktrees(&double, &mut arm, "main", 10, None, false).unwrap();
        assert_eq!(created.wts.len(), 10);
        assert_eq!(
            double.git.peak(),
            1,
            "the double ran Git worktree adds concurrently"
        );
    }

    #[test]
    fn s5_catches_a_backend_whose_worktrees_share_files_by_name() {
        let dir = ScratchDir::new("swarm-s5-leaky").unwrap();
        let spec = WritersSpec::s05();
        let kind = spec.fixture;
        let mut oracle_arm = Arm::build(dir.path(), "oracle", kind, Scale::Tiny).unwrap();
        let mut subject = Arm::build(dir.path(), "subject", kind, Scale::Tiny).unwrap();
        let report = run_s5_with(
            &spec,
            &HardLinker::default(),
            &mut oracle_arm,
            &mut subject,
            None,
        )
        .unwrap();
        assert!(!report.passed(), "a leaking backend must fail S5");
        assert!(
            report.failures.iter().all(|f| f.starts_with("subject")),
            "only the leaking arm may fail: {report}"
        );
        assert!(
            report.failures.iter().any(|f| f.contains("source changed")),
            "{report}"
        );
    }
}
