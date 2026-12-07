//! Scenario runner (backlog item 0.6).
//!
//! A [`Trace`] is data: a TOML list of steps (ordinary Git commands and file
//! operations) with the fixture it starts from. [`run_trace`] builds the same
//! fixture twice, makes one worktree with plain Git (the oracle arm) and one
//! through the backend under test, applies every step to both, and after each
//! step compares the oracle's [`snapshot`] of the two worktrees (bytes, modes,
//! index, staged and unstaged diffs, status, branch, head) plus the Git exit
//! code and output. Physical allocation is deliberately not compared: a sharing
//! backend is meant to differ there. The first difference stops the run.
//!
//! Rules this module keeps:
//!
//! - Disposable only. Everything lives in a [`ScratchDir`] removed on drop
//!   (docs/spikes/README.md).
//! - Deterministic. Both arms use fixed identity and clock, so equal commits
//!   have equal ids across arms.
//! - No file contents in a [`TraceReport`]: only step labels, field names,
//!   exit codes and error text from Git or the backend.
//! - Reading the worktree goes through [`snapshot`], which works on a private
//!   copy of the index because `git diff` rewrites `.git/index`.
//!
//! [`PlainGit`] is a [`StorageBackend`] that does what ordinary Git does. It
//! is the arm that must pass against itself, and it builds the oracle worktree
//! of every run. `CreateRequest::repo` is, for this runner, the path of the
//! fixture repository (`RepoId::new(path)`); `PlainGit` reads it as a path.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use serde::Deserialize;
use treepool_core::backend::{JournalReader, StorageBackend};
use treepool_core::types::{
    BackendError, BackendId, Candidate, Capability, CommitId, Coverage, CreateOutcome,
    CreateRequest, Expectation, ReclaimEstimate, RecoveryReport, ReleaseReport, RepoId,
    ReshareOutcome, SkipReason, Support, Target, Unmeasurable, ViewHandle, ViewReport, VolumeId,
};

use crate::fixtures::{Fixture, FixtureKind, FixtureOptions, Scale, ScratchDir};
use crate::oracle::{self, Snapshot};

/// 2026-01-01T00:00:00Z, the fixture clock origin. Step `n` runs at
/// `BASE_EPOCH + 60 * (STEP_TICK_BASE + n)`.
const BASE_EPOCH: u64 = 1_767_225_600;
const STEP_TICK_BASE: u64 = 10_000;

// ---------------------------------------------------------------------------
// Traces
// ---------------------------------------------------------------------------

/// A scenario as data. Load one with [`Trace::from_toml_str`] or take a bundled
/// one ([`Trace::s01`], [`Trace::s02`]).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trace {
    pub name: String,
    /// Scenario id from docs/use-cases.md, for example `"S1"`.
    pub scenario: String,
    /// Fixture the worktree starts from.
    pub fixture: FixtureName,
    #[serde(default)]
    pub scale: ScaleName,
    /// Fixture seed. Defaults to the fixture default.
    #[serde(default)]
    pub seed: Option<u64>,
    /// New branch the worktree is created on, at the fixture's `main`.
    pub branch: String,
    #[serde(rename = "step", default)]
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FixtureName {
    SmallFiles,
    LargeAssets,
    BuildHeavy,
    MultiRevision,
    Transforming,
    Submodule,
}

impl FixtureName {
    fn kind(self) -> FixtureKind {
        match self {
            Self::SmallFiles => FixtureKind::SmallFiles,
            Self::LargeAssets => FixtureKind::LargeAssets,
            Self::BuildHeavy => FixtureKind::BuildHeavy,
            Self::MultiRevision => FixtureKind::MultiRevision,
            Self::Transforming => FixtureKind::Transforming,
            Self::Submodule => FixtureKind::Submodule,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScaleName {
    #[default]
    Tiny,
    Standard,
}

/// One step. Paths are relative to the worktree root. File text is literal
/// and synthetic.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    /// Run `git <args>` in the worktree. The oracle must exit with
    /// `expect_exit` (default 0), so a step that fails in both arms by
    /// mistake cannot pass; the arms must then agree on it.
    Git {
        args: Vec<String>,
        #[serde(default)]
        expect_exit: Option<i32>,
    },
    /// Create or truncate and write in place. An existing file keeps its mode.
    Write {
        path: String,
        text: String,
    },
    /// Append in place, creating the file if needed.
    Append {
        path: String,
        text: String,
    },
    /// Editor-style save: write a temporary sibling, then rename over the
    /// target. The target becomes a new file with `mode` (octal, default 0644).
    AtomicWrite {
        path: String,
        text: String,
        #[serde(default)]
        mode: Option<String>,
    },
    Delete {
        path: String,
    },
    /// Install a hook in the repository's common hooks directory, which both
    /// the main and linked worktrees use.
    Hook {
        name: String,
        script: String,
    },
}

impl Step {
    /// Short description for reports. Holds command arguments and paths only,
    /// never file text.
    pub fn label(&self) -> String {
        match self {
            Self::Git { args, .. } => format!("git {}", args.join(" ")),
            Self::Write { path, .. } => format!("write {path}"),
            Self::Append { path, .. } => format!("append {path}"),
            Self::AtomicWrite { path, .. } => format!("atomic_write {path}"),
            Self::Delete { path } => format!("delete {path}"),
            Self::Hook { name, .. } => format!("hook {name}"),
        }
    }
}

/// Why a trace was refused.
#[derive(Debug)]
pub enum TraceError {
    Parse(String),
    Invalid(String),
}

impl fmt::Display for TraceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(m) => write!(f, "trace does not parse: {m}"),
            Self::Invalid(m) => write!(f, "trace is invalid: {m}"),
        }
    }
}

impl std::error::Error for TraceError {}

impl Trace {
    /// Parses and validates a trace. Rejects unknown fields and operations,
    /// paths that are absolute or climb out of the worktree, and bad modes.
    pub fn from_toml_str(text: &str) -> Result<Trace, TraceError> {
        let trace: Trace = toml::from_str(text).map_err(|e| TraceError::Parse(e.to_string()))?;
        trace.validate()?;
        Ok(trace)
    }

    /// Reads a trace file.
    pub fn load(path: &Path) -> Result<Trace, TraceError> {
        let text = fs::read_to_string(path)
            .map_err(|e| TraceError::Parse(format!("read {}: {e}", path.display())))?;
        Self::from_toml_str(&text)
    }

    /// S1 Manual flow, `traces/s01.toml`.
    pub fn s01() -> Trace {
        Self::from_toml_str(include_str!("../traces/s01.toml")).expect("bundled trace s01 parses")
    }

    /// S2 Restore and rewrite, `traces/s02.toml`.
    pub fn s02() -> Trace {
        Self::from_toml_str(include_str!("../traces/s02.toml")).expect("bundled trace s02 parses")
    }

    fn validate(&self) -> Result<(), TraceError> {
        let bad = |m: String| Err(TraceError::Invalid(m));
        if self.branch.is_empty() {
            return bad("branch is empty".into());
        }
        for (i, step) in self.steps.iter().enumerate() {
            let n = i + 1;
            match step {
                Step::Git { args, .. } => {
                    if args.is_empty() {
                        return bad(format!("step {n}: git has no arguments"));
                    }
                }
                Step::Write { path, .. }
                | Step::Append { path, .. }
                | Step::Delete { path }
                | Step::AtomicWrite { path, .. } => {
                    if !is_worktree_relative(path) {
                        return bad(format!("step {n}: path {path:?} leaves the worktree"));
                    }
                }
                Step::Hook { name, .. } => {
                    if name.is_empty() || name.contains('/') || name == ".." || name == "." {
                        return bad(format!("step {n}: hook name {name:?} is not a plain name"));
                    }
                }
            }
            if let Step::AtomicWrite {
                mode: Some(mode), ..
            } = step
            {
                if parse_mode(mode).is_none() {
                    return bad(format!("step {n}: mode {mode:?} is not octal 0..0777"));
                }
            }
        }
        Ok(())
    }
}

fn is_worktree_relative(path: &str) -> bool {
    let p = Path::new(path);
    !path.is_empty() && p.components().all(|c| matches!(c, Component::Normal(_)))
}

fn parse_mode(text: &str) -> Option<u32> {
    let digits = text.strip_prefix("0o").unwrap_or(text);
    if digits.is_empty() || digits.len() > 4 {
        return None;
    }
    u32::from_str_radix(digits, 8).ok().filter(|m| *m <= 0o777)
}

// ---------------------------------------------------------------------------
// Reports
// ---------------------------------------------------------------------------

/// Which arm failed to run (not the same as the arms differing).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The plain-Git reference worktree.
    Oracle,
    /// The backend under test.
    Subject,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepOutcome {
    /// Every compared field is equal.
    Match,
    /// Both arms ran and differ in these fields: `exit_code`, `stdout`,
    /// `stderr`, and the oracle fields (`bytes`, `modes`, `index`,
    /// `staged_diff`, `unstaged_diff`, `status`, `branch`, `head`).
    Mismatch { fields: Vec<String> },
    /// One arm could not run the step or be read. Message holds paths, Git
    /// status and backend error text, never file contents.
    Error { side: Side, message: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepReport {
    /// 0 is `create_view`, 1..=n are the trace steps, then `release`.
    pub index: usize,
    pub label: String,
    pub outcome: StepOutcome,
}

#[derive(Debug, Clone)]
pub struct TraceReport {
    pub trace: String,
    pub scenario: String,
    pub backend: BackendId,
    /// Steps a full run has: `create_view`, the trace steps and `release`.
    pub total_steps: usize,
    /// Steps that ran, in order. Ends at the first failure.
    pub steps: Vec<StepReport>,
    /// Failure before the first step (fixture or oracle worktree).
    pub setup_error: Option<String>,
}

impl TraceReport {
    /// True only if setup worked and every step ran and matched.
    pub fn passed(&self) -> bool {
        self.setup_error.is_none()
            && self.steps.len() == self.total_steps
            && self.steps.iter().all(|s| s.outcome == StepOutcome::Match)
    }

    pub fn first_failure(&self) -> Option<&StepReport> {
        self.steps.iter().find(|s| s.outcome != StepOutcome::Match)
    }
}

impl fmt::Display for TraceReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "trace {} ({}) on backend {}: {}",
            self.trace,
            self.scenario,
            self.backend,
            if self.passed() { "pass" } else { "FAIL" }
        )?;
        if let Some(e) = &self.setup_error {
            writeln!(f, "  setup failed: {e}")?;
        }
        for s in &self.steps {
            match &s.outcome {
                StepOutcome::Match => writeln!(f, "  ok   {:>3} {}", s.index, s.label)?,
                StepOutcome::Mismatch { fields } => writeln!(
                    f,
                    "  DIFF {:>3} {}: {}",
                    s.index,
                    s.label,
                    fields.join(", ")
                )?,
                StepOutcome::Error { side, message } => {
                    writeln!(f, "  ERR  {:>3} {} ({side:?}): {message}", s.index, s.label)?
                }
            }
        }
        if self.setup_error.is_none() && self.steps.len() < self.total_steps {
            writeln!(
                f,
                "  stopped after {} of {} steps",
                self.steps.len(),
                self.total_steps
            )?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Running
// ---------------------------------------------------------------------------

/// A Git executable and the extra environment it needs.
#[derive(Debug, Clone)]
pub struct GitProgram {
    /// Executable run instead of `git` from `PATH`.
    pub path: PathBuf,
    /// Variables added to the runner's scrubbed environment for this program
    /// only (for example the shim's config location).
    pub env: Vec<(OsString, OsString)>,
}

impl GitProgram {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        GitProgram {
            path: path.into(),
            env: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }
}

/// Options for [`run_trace_with`]. The default is what [`run_trace`] uses.
#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    /// Run every Git command of the subject arm (trace steps and the hook
    /// lookup) through this program, for example the `git-shim` binary. The
    /// oracle arm, the snapshots and `create_view` are unaffected: the backend
    /// under test owns how it creates the worktree.
    pub subject_git: Option<GitProgram>,
}

/// Runs `trace` against `backend` and compares every step to plain Git.
/// Never panics on a backend or Git failure: those become the report.
pub fn run_trace(backend: &dyn StorageBackend, trace: &Trace) -> TraceReport {
    run_trace_with(backend, trace, &RunOptions::default())
}

/// [`run_trace`] with options.
pub fn run_trace_with(
    backend: &dyn StorageBackend,
    trace: &Trace,
    options: &RunOptions,
) -> TraceReport {
    let mut report = TraceReport {
        trace: trace.name.clone(),
        scenario: trace.scenario.clone(),
        backend: backend.id(),
        total_steps: trace.steps.len() + 2,
        steps: Vec::new(),
        setup_error: None,
    };
    if let Err(e) = run_inner(backend, trace, options, &mut report) {
        report.setup_error = Some(e);
    }
    report
}

/// One side of the comparison.
struct Arm {
    /// Directory holding everything of this arm.
    dir: PathBuf,
    home: PathBuf,
    /// The worktree under test.
    wt: PathBuf,
    view: Option<ViewHandle>,
    fixture: Fixture,
    /// Git used for this arm's steps; `None` is `git` from `PATH`.
    program: Option<GitProgram>,
}

impl Arm {
    fn build(trace: &Trace, dir: PathBuf) -> Result<Arm, String> {
        let opts = FixtureOptions {
            seed: trace.seed.unwrap_or(FixtureOptions::default().seed),
            scale: match trace.scale {
                ScaleName::Tiny => Scale::Tiny,
                ScaleName::Standard => Scale::Standard,
            },
        };
        let fixture = Fixture::try_build(trace.fixture.kind(), &dir, opts)
            .map_err(|e| format!("fixture: {e}"))?;
        Ok(Arm {
            home: dir.join("home"),
            wt: dir.join("wt"),
            dir,
            view: None,
            fixture,
            program: None,
        })
    }

    fn request(&self, trace: &Trace) -> CreateRequest {
        CreateRequest {
            repo: RepoId::new(self.fixture.root.to_string_lossy()),
            worktree_path: self.wt.clone(),
            target: Target::NewBranch {
                name: trace.branch.clone(),
                at: CommitId::new(self.fixture.head.clone()),
            },
        }
    }

    fn git(&self, tick: u64, args: &[String]) -> Result<RunOutput, String> {
        run_git(self.program.as_ref(), &self.wt, &self.home, tick, args)
    }

    /// Replaces this arm's directory in Git output so arms compare equal.
    fn normalize(&self, bytes: &[u8]) -> String {
        let text = String::from_utf8_lossy(bytes).into_owned();
        let canon = fs::canonicalize(&self.dir).unwrap_or_else(|_| self.dir.clone());
        text.replace(&*canon.to_string_lossy(), "<arm>")
            .replace(&*self.dir.to_string_lossy(), "<arm>")
    }

    /// Applies one step. Git steps return their output; file steps return none.
    fn apply(&self, step: &Step, tick: u64) -> Result<Option<Normalized>, String> {
        match step {
            Step::Git { args, .. } => {
                let out = self.git(tick, args)?;
                Ok(Some(Normalized {
                    code: out.code,
                    stdout: self.normalize(&out.stdout),
                    stderr: self.normalize(&out.stderr),
                }))
            }
            Step::Write { path, text } => {
                let target = self.wt.join(path);
                make_parent(&target)?;
                fs::write(&target, text).map_err(|e| format!("write {path}: {e}"))?;
                Ok(None)
            }
            Step::Append { path, text } => {
                let target = self.wt.join(path);
                make_parent(&target)?;
                let mut f = fs::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .open(&target)
                    .map_err(|e| format!("append {path}: {e}"))?;
                f.write_all(text.as_bytes())
                    .map_err(|e| format!("append {path}: {e}"))?;
                Ok(None)
            }
            Step::AtomicWrite { path, text, mode } => {
                let target = self.wt.join(path);
                make_parent(&target)?;
                let mode = mode.as_deref().and_then(parse_mode).unwrap_or(0o644);
                let tmp = target.with_extension("treepool-save-tmp");
                let write = || -> std::io::Result<()> {
                    let mut f = fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .mode(mode)
                        .open(&tmp)?;
                    f.write_all(text.as_bytes())?;
                    f.sync_all()?;
                    // The umask may have cut the creation mode.
                    fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
                    fs::rename(&tmp, &target)
                };
                write().map_err(|e| {
                    let _ = fs::remove_file(&tmp);
                    format!("atomic_write {path}: {e}")
                })?;
                Ok(None)
            }
            Step::Delete { path } => {
                fs::remove_file(self.wt.join(path)).map_err(|e| format!("delete {path}: {e}"))?;
                Ok(None)
            }
            Step::Hook { name, script } => {
                let common = run_git(
                    self.program.as_ref(),
                    &self.wt,
                    &self.home,
                    tick,
                    &[
                        "rev-parse".into(),
                        "--path-format=absolute".into(),
                        "--git-common-dir".into(),
                    ],
                )?;
                let common = String::from_utf8_lossy(&common.stdout).trim().to_string();
                let hooks = Path::new(&common).join("hooks");
                fs::create_dir_all(&hooks).map_err(|e| format!("hook {name}: {e}"))?;
                let target = hooks.join(name);
                fs::write(&target, script).map_err(|e| format!("hook {name}: {e}"))?;
                fs::set_permissions(&target, fs::Permissions::from_mode(0o755))
                    .map_err(|e| format!("hook {name}: {e}"))?;
                Ok(None)
            }
        }
    }
}

fn make_parent(target: &Path) -> Result<(), String> {
    match target.parent() {
        Some(p) => fs::create_dir_all(p).map_err(|e| format!("create {}: {e}", p.display())),
        None => Ok(()),
    }
}

/// Git result with the arm directory masked, held in memory only.
#[derive(PartialEq)]
struct Normalized {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn run_inner(
    backend: &dyn StorageBackend,
    trace: &Trace,
    options: &RunOptions,
    report: &mut TraceReport,
) -> Result<(), String> {
    let scratch = ScratchDir::new("trace").map_err(|e| format!("scratch dir: {e}"))?;
    let mut oracle_arm = Arm::build(trace, scratch.path().join("oracle"))?;
    let mut subject = Arm::build(trace, scratch.path().join("subject"))?;
    subject.program = options.subject_git.clone();
    if oracle_arm.fixture.head != subject.fixture.head {
        return Err("fixtures differ between arms; seed is not deterministic here".into());
    }

    oracle_arm.view = Some(created(
        PlainGit
            .create_view(&oracle_arm.request(trace))
            .map_err(|e| format!("oracle create_view: {e}"))?,
        "oracle create_view",
    )?);

    // Step 0: the backend creates its view.
    let created = backend.create_view(&subject.request(trace));
    match created {
        Ok(CreateOutcome::Created(handle)) => subject.view = Some(handle),
        Ok(CreateOutcome::Delegate(reason)) => {
            report.steps.push(StepReport {
                index: 0,
                label: "create_view".into(),
                outcome: StepOutcome::Error {
                    side: Side::Subject,
                    message: format!("subject delegated: {reason}"),
                },
            });
            return Ok(());
        }
        Err(e) => {
            report.steps.push(StepReport {
                index: 0,
                label: "create_view".into(),
                outcome: StepOutcome::Error {
                    side: Side::Subject,
                    message: e.to_string(),
                },
            });
            return Ok(());
        }
    }
    if !push_snapshot_compare(report, 0, "create_view".into(), &oracle_arm, &subject, &[]) {
        return Ok(());
    }

    for (i, step) in trace.steps.iter().enumerate() {
        let index = i + 1;
        let tick = STEP_TICK_BASE + index as u64;
        let label = step.label();
        let oracle_out = match oracle_arm.apply(step, tick) {
            Ok(o) => o,
            Err(message) => {
                push_error(report, index, label, Side::Oracle, message);
                return Ok(());
            }
        };
        if let (Step::Git { expect_exit, .. }, Some(out)) = (step, &oracle_out) {
            let want = expect_exit.unwrap_or(0);
            if out.code != Some(want) {
                let message = format!("git exited with {:?}, trace expects {want}", out.code);
                push_error(report, index, label, Side::Oracle, message);
                return Ok(());
            }
        }
        let subject_out = match subject.apply(step, tick) {
            Ok(o) => o,
            Err(message) => {
                push_error(report, index, label, Side::Subject, message);
                return Ok(());
            }
        };
        let mut fields = Vec::new();
        if let (Some(a), Some(b)) = (&oracle_out, &subject_out) {
            if a.code != b.code {
                fields.push("exit_code".to_string());
            }
            if a.stdout != b.stdout {
                fields.push("stdout".to_string());
            }
            if a.stderr != b.stderr {
                fields.push("stderr".to_string());
            }
        }
        if !push_snapshot_compare(report, index, label, &oracle_arm, &subject, &fields) {
            return Ok(());
        }
    }

    // Final step: the backend lets go; the worktree must still equal Git's.
    let index = trace.steps.len() + 1;
    let (Some(ov), Some(sv)) = (oracle_arm.view.clone(), subject.view.clone()) else {
        return Err("internal: arm without a view".into());
    };
    if let Err(e) = PlainGit.release(&ov) {
        push_error(report, index, "release".into(), Side::Oracle, e.to_string());
        return Ok(());
    }
    if let Err(e) = backend.release(&sv) {
        push_error(
            report,
            index,
            "release".into(),
            Side::Subject,
            e.to_string(),
        );
        return Ok(());
    }
    push_snapshot_compare(report, index, "release".into(), &oracle_arm, &subject, &[]);
    Ok(())
}

fn push_error(report: &mut TraceReport, index: usize, label: String, side: Side, message: String) {
    report.steps.push(StepReport {
        index,
        label,
        outcome: StepOutcome::Error { side, message },
    });
}

/// Snapshots both arms, compares them (allocation excluded), pushes one step
/// report and returns whether it matched. `fields` holds differences found
/// before the snapshot, such as exit code.
fn push_snapshot_compare(
    report: &mut TraceReport,
    index: usize,
    label: String,
    oracle_arm: &Arm,
    subject: &Arm,
    fields: &[String],
) -> bool {
    let a = match oracle::snapshot(&oracle_arm.wt) {
        Ok(s) => s,
        Err(e) => {
            push_error(report, index, label, Side::Oracle, e.to_string());
            return false;
        }
    };
    let b = match oracle::snapshot(&subject.wt) {
        Ok(s) => s,
        Err(e) => {
            push_error(report, index, label, Side::Subject, e.to_string());
            return false;
        }
    };
    let mut all = fields.to_vec();
    all.extend(differing_fields(&a, &b));
    let outcome = if all.is_empty() {
        StepOutcome::Match
    } else {
        StepOutcome::Mismatch { fields: all }
    };
    let matched = outcome == StepOutcome::Match;
    report.steps.push(StepReport {
        index,
        label,
        outcome,
    });
    matched
}

/// Oracle fields that differ. Allocation is a measurement, not a contract: a
/// sharing backend is supposed to use less disk than plain Git.
fn differing_fields(a: &Snapshot, b: &Snapshot) -> Vec<String> {
    a.changed_fields(b)
        .into_iter()
        .filter(|f| *f != "allocation")
        .map(String::from)
        .collect()
}

// ---------------------------------------------------------------------------
// Git
// ---------------------------------------------------------------------------

struct RunOutput {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// Ordinary Git with a clean environment: no user or system config, fixed
/// identity, and a clock fixed per `tick` so equal work gives equal ids.
///
/// `program` replaces `git` from `PATH` and may add variables of its own.
/// The handle of a `Created` outcome. A `Delegate` from an arm that must create
/// is a failure of the run, named by `what`.
fn created(outcome: CreateOutcome, what: &str) -> Result<ViewHandle, String> {
    match outcome {
        CreateOutcome::Created(v) => Ok(v),
        CreateOutcome::Delegate(reason) => Err(format!("{what}: delegated: {reason}")),
    }
}

fn run_git(
    program: Option<&GitProgram>,
    cwd: &Path,
    home: &Path,
    tick: u64,
    args: &[String],
) -> Result<RunOutput, String> {
    let stamp = format!("{} +0000", BASE_EPOCH + 60 * tick);
    let exe: &OsStr = program.map_or(OsStr::new("git"), |p| p.path.as_os_str());
    let mut command = Command::new(exe);
    command
        .current_dir(cwd)
        .args(args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        .env("GIT_PAGER", "cat")
        .env("GIT_AUTHOR_NAME", "Treepool Runner")
        .env("GIT_AUTHOR_EMAIL", "runner@example.invalid")
        .env("GIT_COMMITTER_NAME", "Treepool Runner")
        .env("GIT_COMMITTER_EMAIL", "runner@example.invalid")
        .env("GIT_AUTHOR_DATE", &stamp)
        .env("GIT_COMMITTER_DATE", &stamp)
        .env("LC_ALL", "C")
        .env("TZ", "UTC");
    if let Some(program) = program {
        command.envs(program.env.iter().map(|(k, v)| (k, v)));
    }
    // Git shows a progress meter on a non-terminal stderr once a checkout
    // outlasts this many seconds (2 by default). Whether an arm crosses that
    // line depends on machine load, so it must never reach the comparison. Set
    // last so a program's own environment cannot undo it.
    command.env("GIT_PROGRESS_DELAY", "3600");
    let out = command
        .output()
        .map_err(|e| format!("spawn git {}: {e}", args.first().map_or("", String::as_str)))?;
    Ok(RunOutput {
        code: out.status.code(),
        stdout: out.stdout,
        stderr: out.stderr,
    })
}

// ---------------------------------------------------------------------------
// PlainGit
// ---------------------------------------------------------------------------

/// The plain-Git arm: a [`StorageBackend`] that adds worktrees with `git
/// worktree add` and shares nothing. It is the oracle's own worktree builder
/// and the backend that must pass every trace against itself.
///
/// `CreateRequest::repo` holds the repository path (`RepoId::new(path)`).
#[derive(Debug, Clone, Copy, Default)]
pub struct PlainGit;

impl StorageBackend for PlainGit {
    fn id(&self) -> BackendId {
        BackendId::new("plain-git")
    }

    fn probe(&self, volume: &Path) -> Result<Capability, BackendError> {
        Ok(match fs::metadata(volume) {
            Ok(m) => Capability {
                volume: VolumeId(m.dev()),
                support: Support::Supported,
            },
            Err(_) => Capability {
                volume: VolumeId(0),
                support: Support::Unknown,
            },
        })
    }

    fn create_view(&self, req: &CreateRequest) -> Result<CreateOutcome, BackendError> {
        if req.worktree_path.exists() {
            return Err(BackendError::PathExists {
                path: req.worktree_path.clone(),
            });
        }
        let repo = Path::new(req.repo.as_str());
        let tmp = std::env::temp_dir();
        let git = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            run_git(None, repo, &tmp, 0, &args)
        };
        let internal = |m: String| BackendError::Internal(m);
        let path = req.worktree_path.to_string_lossy().into_owned();
        let out = match &req.target {
            Target::Detached(commit) => {
                git(&["worktree", "add", "--detach", &path, commit.as_str()])
            }
            Target::NewBranch { name, at } => {
                if name.is_empty() {
                    return Err(BackendError::InvalidRequest("empty branch name".into()));
                }
                let reference = format!("refs/heads/{name}");
                let taken =
                    git(&["show-ref", "--verify", "--quiet", &reference]).map_err(internal)?;
                if taken.code == Some(0) {
                    return Err(BackendError::BranchInUse { name: name.clone() });
                }
                git(&["worktree", "add", "-b", name, &path, at.as_str()])
            }
        }
        .map_err(BackendError::Internal)?;
        if out.code != Some(0) {
            return Err(BackendError::Internal(format!(
                "git worktree add exited with {:?}",
                out.code
            )));
        }
        Ok(CreateOutcome::Created(ViewHandle {
            backend: self.id(),
            repo: req.repo.clone(),
            path: req.worktree_path.clone(),
        }))
    }

    fn inspect(&self, view: &ViewHandle) -> Result<ViewReport, BackendError> {
        if !view.path.exists() {
            return Err(BackendError::ViewNotFound {
                path: view.path.clone(),
            });
        }
        Ok(ViewReport {
            coverage: Coverage::Unmanaged,
            shared_bytes: 0,
            private_bytes: 0,
            unmeasurable: Unmeasurable::default(),
        })
    }

    fn reshare_candidates(&self, _view: &ViewHandle) -> Result<Vec<Candidate>, BackendError> {
        Ok(Vec::new())
    }

    fn reshare(&self, _c: &Candidate, _exp: &Expectation) -> Result<ReshareOutcome, BackendError> {
        Ok(ReshareOutcome::Skipped {
            reason: SkipReason::Unsupported,
        })
    }

    fn estimate_reclaim(&self, _view: &ViewHandle) -> Result<ReclaimEstimate, BackendError> {
        Ok(ReclaimEstimate::default())
    }

    fn release(&self, _view: &ViewHandle) -> Result<ReleaseReport, BackendError> {
        Ok(ReleaseReport::default())
    }

    fn recover(&self, journal: &dyn JournalReader) -> Result<RecoveryReport, BackendError> {
        journal.entries()?;
        Ok(RecoveryReport::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use treepool_core::backend::{MockBackend, StorageBackend};
    use treepool_core::types::{CreateRequest, ViewHandle};

    #[test]
    fn bundled_traces_parse() {
        let s1 = Trace::s01();
        let s2 = Trace::s02();
        assert_eq!(s1.scenario, "S1");
        assert_eq!(s2.scenario, "S2");
        assert!(s1.steps.len() > 20);
        assert!(s2.steps.len() > 10);
    }

    #[test]
    fn plain_git_passes_s1_against_itself() {
        let report = run_trace(&PlainGit, &Trace::s01());
        assert!(report.passed(), "{report}");
        assert_eq!(report.steps.len(), report.total_steps);
    }

    #[test]
    fn subject_git_option_routes_only_the_subject_arm_through_the_program() {
        // The wrapper execs the same `git` the oracle arm resolves from PATH. A
        // hardcoded /usr/bin/git can be a different Git version than PATH's on a
        // runner (Apple vs Homebrew), and the arms then differ in `git rebase`
        // stderr for reasons that have nothing to do with the runner.
        use std::os::unix::fs::PermissionsExt;
        let scratch = ScratchDir::new("subject-git-test").unwrap();
        let log = scratch.path().join("hits.log");
        let wrapper = scratch.path().join("git");
        fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$PWD\" >> '{}'\nexec git \"$@\"\n",
                log.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();

        let trace = Trace::s01();
        let report = run_trace_with(
            &PlainGit,
            &trace,
            &RunOptions {
                subject_git: Some(GitProgram::new(&wrapper)),
            },
        );
        assert!(report.passed(), "{report}");

        let hits = fs::read_to_string(&log).expect("subject arm never used the program");
        let git_steps = trace
            .steps
            .iter()
            .filter(|s| matches!(s, Step::Git { .. }))
            .count();
        assert!(hits.lines().count() >= git_steps, "{hits}");
        assert!(
            hits.lines().all(|l| l.contains("/subject/")),
            "oracle arm used the program: {hits}"
        );
    }

    #[test]
    fn git_progress_meter_timing_cannot_make_the_arms_differ() {
        // Git prints "Updating files: N%" to a non-terminal stderr once a
        // checkout outlasts GIT_PROGRESS_DELAY (2 s by default). On a loaded
        // machine one arm can cross that line and the other not. A delay of 0
        // makes every checkout cross it; the runner must not let that show.
        let options = RunOptions {
            subject_git: Some(GitProgram::new("git").with_env("GIT_PROGRESS_DELAY", "0")),
        };
        let report = run_trace_with(&PlainGit, &Trace::s01(), &options);
        assert!(report.passed(), "{report}");
    }

    #[test]
    fn default_options_leave_run_trace_unchanged() {
        assert!(RunOptions::default().subject_git.is_none());
    }

    #[test]
    fn plain_git_passes_s2_against_itself() {
        let report = run_trace(&PlainGit, &Trace::s02());
        assert!(report.passed(), "{report}");
        assert_eq!(report.steps.len(), report.total_steps);
    }

    #[test]
    fn mock_backend_fails_on_purpose() {
        // The mock creates no files, so its worktree cannot equal Git's.
        let report = run_trace(&MockBackend::new(), &Trace::s01());
        assert!(!report.passed(), "runner missed a backend with no worktree");
        let failure = report.first_failure().expect("a failing step");
        assert_eq!(failure.label, "create_view");
        assert!(matches!(
            failure.outcome,
            StepOutcome::Error {
                side: Side::Subject,
                ..
            }
        ));
    }

    /// Plain Git plus one stray file in the worktree: the field-level diff must
    /// name what differs.
    struct Tampering(PlainGit);

    impl StorageBackend for Tampering {
        fn id(&self) -> treepool_core::types::BackendId {
            treepool_core::types::BackendId::new("tampering")
        }
        fn probe(
            &self,
            v: &Path,
        ) -> Result<treepool_core::types::Capability, treepool_core::types::BackendError> {
            self.0.probe(v)
        }
        fn create_view(
            &self,
            req: &CreateRequest,
        ) -> Result<CreateOutcome, treepool_core::types::BackendError> {
            let h = self.0.create_view(req)?;
            std::fs::write(req.worktree_path.join("stray.txt"), b"x").unwrap();
            Ok(h)
        }
        fn inspect(
            &self,
            v: &ViewHandle,
        ) -> Result<treepool_core::types::ViewReport, treepool_core::types::BackendError> {
            self.0.inspect(v)
        }
        fn reshare_candidates(
            &self,
            v: &ViewHandle,
        ) -> Result<Vec<treepool_core::types::Candidate>, treepool_core::types::BackendError>
        {
            self.0.reshare_candidates(v)
        }
        fn reshare(
            &self,
            c: &treepool_core::types::Candidate,
            e: &treepool_core::types::Expectation,
        ) -> Result<treepool_core::types::ReshareOutcome, treepool_core::types::BackendError>
        {
            self.0.reshare(c, e)
        }
        fn estimate_reclaim(
            &self,
            v: &ViewHandle,
        ) -> Result<treepool_core::types::ReclaimEstimate, treepool_core::types::BackendError>
        {
            self.0.estimate_reclaim(v)
        }
        fn release(
            &self,
            v: &ViewHandle,
        ) -> Result<treepool_core::types::ReleaseReport, treepool_core::types::BackendError>
        {
            self.0.release(v)
        }
        fn recover(
            &self,
            j: &dyn treepool_core::backend::JournalReader,
        ) -> Result<treepool_core::types::RecoveryReport, treepool_core::types::BackendError>
        {
            self.0.recover(j)
        }
    }

    #[test]
    fn tampered_worktree_is_named_field_by_field() {
        let report = run_trace(&Tampering(PlainGit), &Trace::s02());
        let failure = report.first_failure().expect("tampering must be caught");
        assert_eq!(failure.label, "create_view");
        match &failure.outcome {
            StepOutcome::Mismatch { fields } => {
                assert!(fields.iter().any(|f| f == "bytes"), "{fields:?}");
                assert!(fields.iter().any(|f| f == "status"), "{fields:?}");
                assert!(!fields.iter().any(|f| f == "allocation"));
            }
            other => panic!("expected a mismatch, got {other:?}"),
        }
        // Fail fast: nothing after the first failure ran.
        assert_eq!(report.steps.len(), 1);
    }

    #[test]
    fn report_never_carries_file_contents() {
        let text = "needle-content-1f9a";
        let toml = format!(
            "name='t'\nscenario='S1'\nfixture='small_files'\nbranch='b'\n\
             [[step]]\nop='write'\npath='a.txt'\ntext='{text}'\n\
             [[step]]\nop='git'\nargs=['status','--short']\n"
        );
        let report = run_trace(&PlainGit, &Trace::from_toml_str(&toml).unwrap());
        assert!(report.passed(), "{report}");
        let shown = format!("{report} {report:?}");
        assert!(!shown.contains(text));
    }

    #[test]
    fn a_git_step_that_fails_in_both_arms_is_a_trace_bug() {
        let head = "name='t'\nscenario='S1'\nfixture='small_files'\nbranch='b'\n";
        let failing = |extra: &str| {
            format!("{head}[[step]]\nop='git'\nargs=['switch','no-such-branch']\n{extra}")
        };
        let report = run_trace(&PlainGit, &Trace::from_toml_str(&failing("")).unwrap());
        let failure = report.first_failure().expect("must not pass silently");
        assert!(matches!(
            failure.outcome,
            StepOutcome::Error {
                side: Side::Oracle,
                ..
            }
        ));
        // Declared, the same failure is part of the comparison and passes.
        let declared = failing("expect_exit=128\n");
        let report = run_trace(&PlainGit, &Trace::from_toml_str(&declared).unwrap());
        assert!(report.passed(), "{report}");
    }

    #[test]
    fn bad_traces_are_rejected() {
        let head = "name='t'\nscenario='S1'\nfixture='small_files'\nbranch='b'\n";
        let bad = [
            format!("{head}[[step]]\nop='write'\npath='../escape'\ntext=''\n"),
            format!("{head}[[step]]\nop='write'\npath='/abs'\ntext=''\n"),
            format!("{head}[[step]]\nop='hook'\nname='a/b'\nscript=''\n"),
            format!("{head}[[step]]\nop='explode'\n"),
            format!("{head}[[step]]\nop='atomic_write'\npath='a'\ntext=''\nmode='rwx'\n"),
            "name='t'\nscenario='S1'\nfixture='nope'\nbranch='b'\n".to_string(),
        ];
        for t in bad {
            assert!(Trace::from_toml_str(&t).is_err(), "accepted: {t}");
        }
    }
}
