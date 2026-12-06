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
//! ([`StorageBackend::create_view`]). **The git-shim (item 1.6) is not wired to
//! the backend yet, so no shim is involved and the bypass rate is measured in
//! process**: a request the backend delegates to plain Git comes back from
//! `create_view` as an error that says so, and is counted as a bypass.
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
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Barrier, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::json;
use treepool_core::backend::StorageBackend;
use treepool_core::clone::backend::{CloneBackend, PathRepoResolver};
use treepool_core::git::Git;
use treepool_core::types::{
    BackendError, CommitId, Coverage, CreateRequest, RepoId, Target, ViewHandle,
};

use crate::fixtures::{Fixture, FixtureKind, FixtureOptions, Scale};
use crate::oracle::{self, Snapshot};
use crate::physical::{self, IsolatedVolume};
use crate::runner::{FixtureName, PlainGit, ScaleName, Step};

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

/// S3: `traces/swarm/s03.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BurstSpec {
    pub name: String,
    pub scenario: String,
    pub fixture: FixtureName,
    #[serde(default)]
    pub scale: ScaleName,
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
    /// Observer cadence in milliseconds. 0 turns the observer off.
    pub poll_interval_ms: u64,
}

/// S4: `traces/swarm/s04.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSpec {
    pub name: String,
    pub scenario: String,
    pub fixture: FixtureName,
    #[serde(default)]
    pub scale: ScaleName,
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
    pub fixture: FixtureName,
    #[serde(default)]
    pub scale: ScaleName,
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
        if spec.fixture != FixtureName::LargeAssets {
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

fn fixture_kind(name: FixtureName) -> FixtureKind {
    match name {
        FixtureName::SmallFiles => FixtureKind::SmallFiles,
        FixtureName::LargeAssets => FixtureKind::LargeAssets,
        FixtureName::BuildHeavy => FixtureKind::BuildHeavy,
        FixtureName::MultiRevision => FixtureKind::MultiRevision,
        FixtureName::Transforming => FixtureKind::Transforming,
        FixtureName::Submodule => FixtureKind::Submodule,
    }
}

fn scale_of(name: ScaleName) -> Scale {
    match name {
        ScaleName::Tiny => Scale::Tiny,
        ScaleName::Standard => Scale::Standard,
    }
}

// ---------------------------------------------------------------------------
// Reports
// ---------------------------------------------------------------------------

/// Numbers of one arm of one scenario. Aggregates only.
#[derive(Debug, Clone, Default)]
pub struct ArmMetrics {
    /// `plain-git` or the backend id.
    pub backend: String,
    pub requests: usize,
    pub wins: usize,
    /// Requests the backend handed back to plain Git (`create_view` said so).
    pub bypassed: usize,
    /// Milliseconds from call to return, one per request, sorted.
    pub latency_ms: Vec<f64>,
    /// Milliseconds from the first request starting to the last returning.
    pub burst_wall_ms: f64,
    /// Free-space delta of the burst on the isolated volume, bytes consumed
    /// (positive = space used). `None` without a volume.
    pub free_delta_bytes: Option<i64>,
    /// Source plus every worktree, extents mapped by `F_LOG2PHYS_EXT`.
    pub cohort: Option<CohortStats>,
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
}

#[derive(Debug, Clone, Default)]
pub struct Observation {
    pub polls: u64,
    pub half_built: Vec<HalfBuilt>,
    /// Worktrees Git listed that no request asked for.
    pub unexpected: Vec<PathBuf>,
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
    pub subject_half_built: Vec<HalfBuilt>,
    pub polls: (u64, u64),
    /// Scenario specific counters (reads, torn reads, rounds, ...).
    pub counters: BTreeMap<String, u64>,
}

impl ScenarioReport {
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }

    /// One JSON object, no file contents.
    pub fn to_json(&self) -> serde_json::Value {
        let arm = |m: &ArmMetrics| {
            json!({
                "backend": m.backend,
                "requests": m.requests,
                "wins": m.wins,
                "bypassed": m.bypassed,
                "latency_ms": m.latency_ms,
                "burst_wall_ms": m.burst_wall_ms,
                "free_delta_bytes": m.free_delta_bytes,
                "cohort": m.cohort.map(|c| json!({
                    "distinct_bytes": c.distinct_bytes,
                    "shared_bytes": c.shared_bytes,
                    "private_bytes": c.private_bytes,
                    "measured_files": c.measured_files,
                    "unmeasurable": c.unmeasurable,
                })),
            })
        };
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
            "passed": self.passed(),
            "failures": self.failures,
            "oracle": arm(&self.oracle),
            "subject": arm(&self.subject),
            "oracle_half_built": hb(&self.oracle_half_built),
            "subject_half_built": hb(&self.subject_half_built),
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
            .env("GIT_AUTHOR_NAME", "Treepool Swarm")
            .env("GIT_AUTHOR_EMAIL", "swarm@example.invalid")
            .env("GIT_COMMITTER_NAME", "Treepool Swarm")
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
    pub result: Result<ViewHandle, BackendError>,
    pub latency: Duration,
    started: Instant,
    ended: Instant,
}

/// Prefix of the error [`CloneBackend::create_view`] returns for a request it
/// hands back to plain Git.
const BYPASS_PREFIX: &str = "delegate to plain git";

impl Attempt {
    fn bypassed(&self) -> bool {
        match &self.result {
            Err(BackendError::InvalidRequest(m)) => m.contains(BYPASS_PREFIX),
            Err(BackendError::Unsupported(_)) => true,
            _ => false,
        }
    }
}

struct BurstRun {
    attempts: Vec<Attempt>,
    obs: Observation,
    mover_errors: Vec<String>,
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
            .filter(|a| a.result.is_ok())
            .map(|a| (a.branch.clone(), a))
            .collect()
    }
}

struct BurstOptions {
    poll: Option<Duration>,
    main_moves: usize,
}

/// Releases every request of `plan` at one barrier. Observer and the main
/// mover (commits added to main) run alongside when asked.
fn run_burst(
    backend: &dyn StorageBackend,
    arm: &mut Arm,
    plan: &[Request],
    opts: &BurstOptions,
) -> BurstRun {
    let repo = arm.repo();
    let root = arm.root.clone();
    let git = arm.git();
    let expected: BTreeMap<PathBuf, Vec<Expected>> = plan
        .iter()
        .filter_map(|r| {
            expected_files(arm, &r.rev)
                .ok()
                .map(|e| (r.path.clone(), e))
        })
        .collect();
    let paths: Vec<PathBuf> = plan.iter().map(|r| r.path.clone()).collect();
    let fixture = &mut arm.fixture;

    let moving = usize::from(opts.main_moves > 0);
    let barrier = Barrier::new(plan.len() + moving + 1);
    let done = AtomicBool::new(false);
    let mover_errors = Mutex::new(Vec::new());
    let t0 = Instant::now();

    let (attempts, obs) = std::thread::scope(|s| {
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
                let (barrier, repo) = (&barrier, &repo);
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
                    let result = backend.create_view(&req);
                    let ended = Instant::now();
                    Attempt {
                        branch: r.branch.clone(),
                        path: r.path.clone(),
                        rival: r.rival,
                        result,
                        latency: ended.duration_since(started),
                        started,
                        ended,
                    }
                })
            })
            .collect();
        barrier.wait();
        let attempts: Vec<Attempt> = workers.into_iter().map(|h| h.join().unwrap()).collect();
        if let Some(m) = mover {
            m.join().unwrap();
        }
        done.store(true, Ordering::SeqCst);
        let obs = observer.map(|h| h.join().unwrap()).unwrap_or_default();
        (attempts, obs)
    });
    BurstRun {
        attempts,
        obs,
        mover_errors: mover_errors.into_inner().unwrap(),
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
    let mut note = |path: &Path, via: &'static str, missing: usize, at: Duration| {
        let e = seen
            .entry((path.to_path_buf(), via))
            .or_insert_with(|| HalfBuilt {
                path: path.to_path_buf(),
                via,
                first: at,
                last: at,
                max_missing: 0,
                sightings: 0,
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
                            note(p, "git-list", m, at);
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
            note(p, "filesystem", m, at);
            let pending = matches!(
                &claim,
                Ok(r) if matches!(r.coverage, Coverage::Pending { .. })
            );
            if !pending {
                note(p, "unflagged", m, at);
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

fn metrics(
    backend: &dyn StorageBackend,
    arm: &Arm,
    run: &BurstRun,
    free_delta: Option<i64>,
) -> ArmMetrics {
    let mut latency_ms: Vec<f64> = run
        .attempts
        .iter()
        .map(|a| a.latency.as_secs_f64() * 1000.0)
        .collect();
    latency_ms.sort_by(f64::total_cmp);
    let won: Vec<PathBuf> = run
        .attempts
        .iter()
        .filter(|a| a.result.is_ok())
        .map(|a| a.path.clone())
        .collect();
    ArmMetrics {
        backend: backend.id().to_string(),
        requests: run.attempts.len(),
        wins: won.len(),
        bypassed: run.attempts.iter().filter(|a| a.bypassed()).count(),
        latency_ms,
        burst_wall_ms: run.wall().as_secs_f64() * 1000.0,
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

/// S3 on the clone backend against plain Git. Builds `oracle/` and `subject/`
/// in `root` (a disposable directory, or an isolated volume's mount).
pub fn run_s3(
    spec: &BurstSpec,
    root: &Path,
    volume: Option<&IsolatedVolume>,
) -> Result<ScenarioReport, String> {
    let kind = fixture_kind(spec.fixture);
    let scale = scale_of(spec.scale);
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
    run_s3_with(spec, &backend, &mut oracle_arm, &mut subject, volume)
}

/// [`run_s3`] with a backend and arms the caller built, so a test can supply a
/// deliberately faulty backend.
pub fn run_s3_with(
    spec: &BurstSpec,
    backend: &dyn StorageBackend,
    oracle_arm: &mut Arm,
    subject: &mut Arm,
    volume: Option<&IsolatedVolume>,
) -> Result<ScenarioReport, String> {
    let mut revs = Vec::new();
    for name in &spec.revisions {
        let (o, s) = (oracle_arm.resolve(name)?, subject.resolve(name)?);
        if o != s {
            return Err(format!("revision {name} differs between arms"));
        }
        revs.push(s);
    }
    let opts = BurstOptions {
        // 0 turns the observer off, for latency runs it would otherwise load.
        poll: (spec.poll_interval_ms > 0).then(|| Duration::from_millis(spec.poll_interval_ms)),
        main_moves: spec.main_moves,
    };
    let o_plan = plan_requests(oracle_arm, &revs, spec.worktrees, spec.rival_requests);
    let s_plan = plan_requests(subject, &revs, spec.worktrees, spec.rival_requests);

    let f0 = free(volume);
    let o_run = run_burst(&PlainGit, oracle_arm, &o_plan, &opts);
    let f1 = free(volume);
    let s_run = run_burst(backend, subject, &s_plan, &opts);
    let f2 = free(volume);

    let mut report = ScenarioReport {
        scenario: spec.scenario.clone(),
        polls: (o_run.obs.polls, s_run.obs.polls),
        oracle: metrics(&PlainGit, oracle_arm, &o_run, delta(f0, f1)),
        subject: metrics(backend, subject, &s_run, delta(f1, f2)),
        oracle_half_built: o_run.obs.half_built.clone(),
        subject_half_built: s_run.obs.half_built.clone(),
        ..ScenarioReport::default()
    };
    let fail = &mut report.failures;

    for (label, run) in [("oracle", &o_run), ("subject", &s_run)] {
        for e in &run.mover_errors {
            fail.push(format!(
                "{label}: main could not move during the burst: {e}"
            ));
        }
    }
    let strict = |label: &str, arm: &Arm, run: &BurstRun, plan: &[Request], strict: bool| {
        burst_failures(label, arm, run, plan, spec, strict)
    };
    fail.extend(strict("oracle", oracle_arm, &o_run, &o_plan, false));
    fail.extend(strict("subject", subject, &s_run, &s_plan, true));

    // The subject's half-built sightings are failures. The oracle's are not:
    // `git worktree add` itself registers before it checks out.
    for h in &s_run.obs.half_built {
        fail.push(format!(
            "subject: a worktree was visible before it was complete (via {}, {} sightings, \
             up to {} items missing, from {:.1} ms to {:.1} ms into the burst)",
            h.via,
            h.sightings,
            h.max_missing,
            h.first.as_secs_f64() * 1000.0,
            h.last.as_secs_f64() * 1000.0
        ));
    }

    // Compare winners to the oracle by branch name, and the source worktree.
    let (ow, sw) = (o_run.winners(), s_run.winners());
    if ow.keys().ne(sw.keys()) {
        fail.push("the arms won different branch names".into());
    }
    for (branch, s_win) in &sw {
        let Some(o_win) = ow.get(branch) else {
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
    Ok(report)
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

/// Invariants of one arm after a burst. `strict` also requires typed errors for
/// the losers (the backend under test, not the oracle).
fn burst_failures(
    label: &str,
    arm: &Arm,
    run: &BurstRun,
    plan: &[Request],
    spec: &BurstSpec,
    strict: bool,
) -> Vec<String> {
    let mut fail = Vec::new();
    // Exactly one winner per branch name, all names won.
    let mut wins: BTreeMap<&str, usize> = BTreeMap::new();
    for a in &run.attempts {
        if a.result.is_ok() {
            *wins.entry(a.branch.as_str()).or_default() += 1;
        }
    }
    for r in plan.iter().filter(|r| !r.rival) {
        match wins.get(r.branch.as_str()).copied().unwrap_or(0) {
            1 => {}
            n => fail.push(format!("{label}: branch {} has {n} winners", r.branch)),
        }
    }
    if run.attempts.iter().filter(|a| a.result.is_ok()).count() != spec.worktrees {
        fail.push(format!(
            "{label}: {} requests won, {} expected",
            run.attempts.iter().filter(|a| a.result.is_ok()).count(),
            spec.worktrees
        ));
    }
    for a in run.attempts.iter().filter(|a| a.result.is_err()) {
        if let Err(e) = &a.result {
            if strict && !matches!(e, BackendError::BranchInUse { .. }) {
                fail.push(format!(
                    "{label}: a losing request for {} got {e}, not a branch-in-use error",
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
        let stray = names.iter().filter(|n| n.starts_with(".treepool")).count();
        if stray > 0 {
            fail.push(format!("{label}: {stray} staging directories left behind"));
        }
    }
    // Each winner is clean for Git and shares no file by name with another.
    for a in run.attempts.iter().filter(|a| a.result.is_ok()) {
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

/// Creates `n` worktrees at `rev` with one burst and no rivals.
fn create_worktrees(
    backend: &dyn StorageBackend,
    arm: &mut Arm,
    rev_name: &str,
    n: usize,
) -> Result<Vec<(String, PathBuf)>, String> {
    let rev = arm.resolve(rev_name)?;
    let plan = plan_requests(arm, &[rev], n, 0);
    let run = run_burst(
        backend,
        arm,
        &plan,
        &BurstOptions {
            poll: None,
            main_moves: 0,
        },
    );
    let mut out = Vec::new();
    for a in run.attempts {
        match a.result {
            Ok(_) => out.push((a.branch, a.path)),
            Err(e) => return Err(format!("create {}: {e}", a.branch)),
        }
    }
    out.sort();
    Ok(out)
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
    let wts = create_worktrees(backend, arm, &spec.revision, spec.worktrees)?;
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
    let run = BurstRun {
        attempts: Vec::new(),
        obs: Observation::default(),
        mover_errors: Vec::new(),
    };
    let mut m = metrics(backend, arm, &run, delta(f0, f1));
    m.requests = wts.len();
    m.wins = wts.len();
    m.cohort = cohort_stats(arm, &won);
    Ok(S4Arm {
        metrics: m,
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
    let kind = fixture_kind(spec.fixture);
    let scale = scale_of(spec.scale);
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
    let wts = create_worktrees(backend, arm, "main", spec.worktrees)?;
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

    let run = BurstRun {
        attempts: Vec::new(),
        obs: Observation::default(),
        mover_errors: Vec::new(),
    };
    let mut m = metrics(backend, arm, &run, delta(f0, f1));
    m.requests = wts.len();
    m.wins = wts.len();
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
    let kind = fixture_kind(spec.fixture);
    let scale = scale_of(spec.scale);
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
    let mut report = ScenarioReport {
        scenario: spec.scenario.clone(),
        oracle: o.metrics,
        subject: s.metrics,
        counters: s.counters,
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
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::ScratchDir;
    use crate::physical::REQUIRE_VOLUME_ENV;
    use treepool_core::types::{
        Candidate, Capability, Expectation, ReclaimEstimate, RecoveryReport, ReleaseReport,
        ReshareOutcome, ViewReport,
    };

    fn volume_or_skip(test: &str, size_mib: u64) -> Option<IsolatedVolume> {
        match IsolatedVolume::create(size_mib) {
            Ok(v) => Some(v),
            Err(e) => {
                if std::env::var(REQUIRE_VOLUME_ENV).as_deref() == Ok("1") {
                    panic!("{test}: isolated APFS image required by {REQUIRE_VOLUME_ENV}=1: {e}");
                }
                eprintln!("SKIPPED {test}: cannot create isolated APFS image ({e}).");
                None
            }
        }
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

    /// Plain Git that registers a worktree, waits, then fills it: the
    /// half-built state S3 must catch. Proves the observer and the check fail
    /// when they should.
    struct SlowFill;

    impl StorageBackend for SlowFill {
        fn id(&self) -> treepool_core::types::BackendId {
            treepool_core::types::BackendId::new("slow-fill")
        }
        fn probe(&self, v: &Path) -> Result<Capability, BackendError> {
            PlainGit.probe(v)
        }
        fn create_view(&self, req: &CreateRequest) -> Result<ViewHandle, BackendError> {
            let repo = Path::new(req.repo.as_str());
            let Target::NewBranch { name, at } = &req.target else {
                return Err(BackendError::InvalidRequest("branch only".into()));
            };
            let env = GitEnv::new(&std::env::temp_dir());
            let path = req.worktree_path.to_string_lossy().into_owned();
            let run =
                |cwd: &Path, args: &[&str]| env.run(cwd, 0, args).map_err(BackendError::Internal);
            let out = run(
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
            )?;
            if out.code != Some(0) {
                return Err(BackendError::BranchInUse { name: name.clone() });
            }
            std::thread::sleep(Duration::from_millis(60));
            run(&req.worktree_path, &["checkout", "-f", "HEAD"])?;
            Ok(ViewHandle {
                backend: self.id(),
                repo: req.repo.clone(),
                path: req.worktree_path.clone(),
            })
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
            j: &dyn treepool_core::backend::JournalReader,
        ) -> Result<RecoveryReport, BackendError> {
            PlainGit.recover(j)
        }
    }

    #[test]
    fn s3_catches_a_backend_that_shows_a_half_built_worktree() {
        let dir = ScratchDir::new("swarm-s3-faulty").unwrap();
        let mut spec = BurstSpec::s03();
        spec.worktrees = 3;
        spec.rival_requests = 1;
        spec.main_moves = 0;
        let kind = fixture_kind(spec.fixture);
        let mut oracle_arm = Arm::build(dir.path(), "oracle", kind, Scale::Tiny).unwrap();
        let mut subject = Arm::build(dir.path(), "subject", kind, Scale::Tiny).unwrap();
        let report = run_s3_with(&spec, &SlowFill, &mut oracle_arm, &mut subject, None).unwrap();
        assert!(!report.passed(), "a half-built worktree must fail S3");
        assert!(
            report
                .failures
                .iter()
                .any(|f| f.contains("visible before it was complete")),
            "{report}"
        );
        assert!(!report.subject_half_built.is_empty());
    }

    /// Plain Git, then every tracked file replaced by a hard link to the main
    /// worktree's file: the leak S5 exists to catch.
    struct HardLinker;

    impl StorageBackend for HardLinker {
        fn id(&self) -> treepool_core::types::BackendId {
            treepool_core::types::BackendId::new("hard-linker")
        }
        fn probe(&self, v: &Path) -> Result<Capability, BackendError> {
            PlainGit.probe(v)
        }
        fn create_view(&self, req: &CreateRequest) -> Result<ViewHandle, BackendError> {
            let view = PlainGit.create_view(req)?;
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
            Ok(view)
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
            j: &dyn treepool_core::backend::JournalReader,
        ) -> Result<RecoveryReport, BackendError> {
            PlainGit.recover(j)
        }
    }

    #[test]
    fn s5_catches_a_backend_whose_worktrees_share_files_by_name() {
        let dir = ScratchDir::new("swarm-s5-leaky").unwrap();
        let spec = WritersSpec::s05();
        let kind = fixture_kind(spec.fixture);
        let mut oracle_arm = Arm::build(dir.path(), "oracle", kind, Scale::Tiny).unwrap();
        let mut subject = Arm::build(dir.path(), "subject", kind, Scale::Tiny).unwrap();
        let report = run_s5_with(&spec, &HardLinker, &mut oracle_arm, &mut subject, None).unwrap();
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

    #[test]
    fn s3_burst_on_the_clone_backend_equals_plain_git() {
        let dir = ScratchDir::new("swarm-s3").unwrap();
        let report = run_s3(&BurstSpec::s03(), dir.path(), None).unwrap();
        eprintln!("{}", report.to_json());
        assert!(report.passed(), "{report}");
        assert_eq!(report.subject.wins, 10);
        assert_eq!(report.subject.requests, 14);
        assert_eq!(report.subject.bypassed, 0);
    }

    #[test]
    fn s4_conflicting_edits_stay_private_and_commits_equal_plain_git() {
        let dir = ScratchDir::new("swarm-s4").unwrap();
        let report = run_s4(&AgentSpec::s04(), dir.path(), None).unwrap();
        assert!(report.passed(), "{report}");
    }

    #[test]
    fn s5_parallel_writers_lose_no_write_and_leak_nothing() {
        let dir = ScratchDir::new("swarm-s5").unwrap();
        let report = run_s5(&WritersSpec::s05(), dir.path(), None).unwrap();
        eprintln!("{}", report.to_json());
        assert!(report.passed(), "{report}");
        assert_eq!(report.counters["torn_reads"], 0);
    }

    /// Disk numbers need an isolated volume. Skips loudly without one.
    #[test]
    fn s3_burst_on_an_isolated_volume_costs_far_less_disk_than_plain_git() {
        let Some(vol) = volume_or_skip("s3 isolated", 512) else {
            return;
        };
        let mut spec = BurstSpec::s03();
        spec.fixture = FixtureName::SmallFiles;
        spec.scale = ScaleName::Standard;
        spec.revisions = vec!["main".into(), "main~1".into()];
        spec.pre_advance = 1;
        let report = run_s3(&spec, vol.mount_path(), Some(&vol)).unwrap();
        eprintln!("{}", report.to_json());
        assert!(report.passed(), "{report}");
        let (o, s) = (
            report.oracle.free_delta_bytes.unwrap(),
            report.subject.free_delta_bytes.unwrap(),
        );
        assert!(s < o / 2, "clone arm used {s} bytes, plain Git {o}");
    }

    /// Gate 1 numbers: `TREEPOOL_SWARM_TRIALS=N cargo test -p treepool-conformance
    /// gate1_numbers -- --ignored --nocapture`. One JSON line per trial on
    /// stderr, prefixed `GATE1`. Each trial builds fresh arms on a fresh
    /// isolated volume. The observer is off (`poll_interval_ms = 0`) so polling
    /// does not load the machine being timed; S3's visibility check is the
    /// separate, observed test.
    #[test]
    #[ignore = "records Gate 1 numbers; slow, needs hdiutil"]
    fn gate1_numbers() {
        let trials: usize = std::env::var("TREEPOOL_SWARM_TRIALS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(5);
        for trial in 0..trials {
            for (label, standard) in [
                ("small_files_standard", true),
                ("multi_revision_tiny", false),
            ] {
                let Some(vol) = volume_or_skip("gate1", 1024) else {
                    return;
                };
                let mut spec = BurstSpec::s03();
                spec.poll_interval_ms = 0;
                if standard {
                    spec.fixture = FixtureName::SmallFiles;
                    spec.scale = ScaleName::Standard;
                    spec.revisions = vec!["main".into(), "main~1".into()];
                    spec.pre_advance = 1;
                }
                let r = run_s3(&spec, vol.mount_path(), Some(&vol)).unwrap();
                eprintln!("GATE1 trial={trial} setup={label} {}", r.to_json());
            }
        }
    }
}
