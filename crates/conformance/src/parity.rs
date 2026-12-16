//! Parity cases on the clone arm (backlog item 1.7).
//!
//! The scenario runner ([`crate::runner`]) builds both worktrees from a clean
//! fixture. The 15 cases of `docs/spikes/parity.py` need more: state in the
//! *source* repository before the worktree is made (staged and unstaged edits,
//! ignored files, `assume-unchanged`, attributes, hooks, extended attributes, a
//! build output), unusual `git worktree add` arguments (`--no-checkout`, `-B`,
//! `-c core.hooksPath=...`, a typed start point), an occupied target and five
//! creations at once. A [`ParityCase`] is that as data (TOML in
//! `traces/parity/`), and [`run_parity`] runs it the way the runner runs a
//! trace: same fixture built twice, one worktree made by plain Git (the
//! oracle) and one by the [`CloneArm`], every step applied to both, and after
//! each step the oracle [`snapshot`] of every worktree involved compared
//! (bytes, modes, index, staged and unstaged diffs, status, branch, head) plus
//! the step's exit code and output. The first difference stops the run.
//!
//! Rules this module keeps (the same as the runner's):
//!
//! - Disposable only: everything is inside one [`ScratchDir`].
//! - Deterministic: fixed identity and a clock fixed per step.
//! - No file contents in a [`ParityReport`]: labels, field names, exit codes,
//!   byte counts and error text only.
//! - Physical allocation is never compared, only measured ([`Sharing`]).
//!
//! What a case says about the clone backend's decision (`expect`) is checked
//! too, so a case that must be cloned cannot pass by plain Git doing the work,
//! and a case that must be delegated (transforming attributes, a hook, `-B`)
//! has to show the delegation and still equal the oracle.
//!
//! Output of `git worktree add` itself is not compared: the clone backend is
//! silent, a launcher's wrapper prints what Git prints. Exit status, the
//! branch, registration and the worktree are.
//!
//! The step operations mirror the runner's `Step` plus `run`, `show` and
//! `add_worktree`. The runner owns no pre-create seam yet, so this module has
//! its own driver; folding the two together is a change request to the runner.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use serde::Deserialize;
use tadpole_core::clone::backend::CreateOptions;
use tadpole_core::clone::eligibility::AddFlags;
use tadpole_core::clone::post_checkout::{self, run as run_hook, HookLookup, HookRun};
use tadpole_core::types::{CommitId, CreateRequest, RepoId, Target, ViewHandle};

use crate::clone_arm::{AddResult, CloneArm, Decided};
use crate::fixtures::{Fixture, FixtureKind, FixtureOptions, Scale, ScratchDir};
use crate::oracle::{self, Snapshot};
use crate::physical;
use crate::runner::{PlainGit, Side, StepOutcome};
use tadpole_core::backend::StorageBackend;

/// 2026-01-01T00:00:00Z, the fixture clock origin. Step `n` runs at
/// `BASE_EPOCH + 60 * (tick base + n)`.
const BASE_EPOCH: u64 = 1_767_225_600;
const SETUP_TICK_BASE: u64 = 1_000;
const ADD_TICK: u64 = 2_000;
const STEP_TICK_BASE: u64 = 10_000;

// ---------------------------------------------------------------------------
// Cases
// ---------------------------------------------------------------------------

/// One parity case as data. See the module docs and `traces/parity/`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParityCase {
    pub name: String,
    /// Case id in `docs/spikes/parity.py`, for example `"dirty"`.
    pub case: String,
    /// Scenario id from `docs/use-cases.md` the case belongs to.
    pub scenario: String,
    pub fixture: FixtureKind,
    #[serde(default = "Scale::trace_default")]
    pub scale: Scale,
    #[serde(default)]
    pub seed: Option<u64>,
    /// What the clone backend must decide for the `add`.
    pub expect: Expect,
    /// Text the delegation cause must contain (`expect = "delegate"` only).
    #[serde(default)]
    pub reason: Option<String>,
    pub add: AddSpec,
    /// Operations on the source repository before the worktree is made. They
    /// run in the repository root unless they say otherwise (`in`).
    #[serde(rename = "setup", default)]
    pub setup: Vec<Op>,
    /// Operations after the worktree exists. They run in the worktree unless
    /// they say otherwise.
    #[serde(rename = "step", default)]
    pub steps: Vec<Op>,
}

/// The clone backend's decision for the worktree creation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Expect {
    /// Made by clones.
    Created,
    /// Plain Git must run the command.
    Delegate,
    /// Refused for a typed reason; plain Git then reports its own failure.
    Refused,
}

/// Options of `git worktree add` the clone flow knows about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AddFlag {
    Force,
    ResetBranch,
    NoCheckout,
}

/// The `git worktree add` under test.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddSpec {
    /// New branch. `None` makes a detached worktree. `{i}` is the instance.
    #[serde(default)]
    pub branch: Option<String>,
    /// Revision in the source repository, resolved after `setup`.
    #[serde(default = "default_at")]
    pub at: String,
    /// The start point as typed on the command line, `{id}` standing for the
    /// resolved commit id. Defaults to the id itself.
    #[serde(default)]
    pub start_point: Option<String>,
    /// The command line has no start point at all (`-b <new> <path>`,
    /// `--detach <path>`), so Git starts at `HEAD` and a new branch's reflog says
    /// `Created from HEAD`. The clone arm is then given no start point either.
    #[serde(default)]
    pub implicit_head: bool,
    /// `git worktree add <path>` alone: no `-b` and no `--detach`, Git names the
    /// new branch after the path's last component. Needs `implicit_head` and a
    /// `branch` equal to that name.
    #[serde(default)]
    pub bare_path: bool,
    /// Target path relative to the arm directory. `{i}` is the instance.
    #[serde(default = "default_path")]
    pub path: String,
    #[serde(default)]
    pub flags: Vec<AddFlag>,
    /// `-c name=value`, in order. `{arm}` and the other tokens of [`Op`] work.
    #[serde(default)]
    pub config: Vec<String>,
    /// `--no-track`. Plain Git only: the clone flow never sets up tracking.
    #[serde(default)]
    pub no_track: bool,
    /// Instances made at the same time (`1` is an ordinary add).
    #[serde(default = "one")]
    pub count: u32,
    /// Exit status plain Git must give.
    #[serde(default)]
    pub expect_exit: i32,
}

fn default_at() -> String {
    "HEAD".into()
}
fn default_path() -> String {
    "out/task with space".into()
}
fn one() -> u32 {
    1
}

/// One operation. Paths are relative to the area (`in`): `repo`, `wt` (the
/// first created worktree), `arm` (the directory holding both) or any other
/// path under the arm directory. Text and arguments may use `{arm}`, `{repo}`,
/// `{wt}` and `{id}` (the resolved start commit).
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    /// `git <args>`. The oracle must exit with `expect_exit` (default 0); the
    /// arms must then agree.
    Git {
        args: Vec<String>,
        #[serde(default)]
        expect_exit: Option<i32>,
        #[serde(default, rename = "in")]
        area: Option<String>,
    },
    /// Any other program (`make`, `xattr`, a built binary), same rules.
    Run {
        program: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        expect_exit: Option<i32>,
        #[serde(default, rename = "in")]
        area: Option<String>,
    },
    Write {
        path: String,
        text: String,
        #[serde(default, rename = "in")]
        area: Option<String>,
    },
    Append {
        path: String,
        text: String,
        #[serde(default, rename = "in")]
        area: Option<String>,
    },
    /// Editor-style save: temporary sibling, then rename over the target.
    AtomicWrite {
        path: String,
        text: String,
        #[serde(default)]
        mode: Option<String>,
        #[serde(default, rename = "in")]
        area: Option<String>,
    },
    Delete {
        path: String,
        #[serde(default, rename = "in")]
        area: Option<String>,
    },
    /// Installs a hook in the repository's hooks directory.
    Hook { name: String, script: String },
    /// Compares the text of `<arm>/<file>` (`absent` when missing), for files
    /// a hook writes outside the worktree. The text is never reported.
    Show { file: String },
    /// Makes one more worktree at `path` (under the arm directory) at the
    /// case's commit, through the arm under test. The clone backend must clone
    /// it. `branch` omitted makes it detached.
    AddWorktree {
        path: String,
        #[serde(default)]
        branch: Option<String>,
    },
}

impl Op {
    /// Description for reports: arguments and paths, never file text.
    pub fn label(&self) -> String {
        match self {
            Self::Git { args, .. } => format!("git {}", args.join(" ")),
            Self::Run { program, args, .. } => format!("run {program} {}", args.join(" ")),
            Self::Write { path, .. } => format!("write {path}"),
            Self::Append { path, .. } => format!("append {path}"),
            Self::AtomicWrite { path, .. } => format!("atomic_write {path}"),
            Self::Delete { path, .. } => format!("delete {path}"),
            Self::Hook { name, .. } => format!("hook {name}"),
            Self::Show { file } => format!("show {file}"),
            Self::AddWorktree { path, .. } => format!("add_worktree {path}"),
        }
    }

    fn area(&self) -> Option<&str> {
        match self {
            Self::Git { area, .. }
            | Self::Run { area, .. }
            | Self::Write { area, .. }
            | Self::Append { area, .. }
            | Self::AtomicWrite { area, .. }
            | Self::Delete { area, .. } => area.as_deref(),
            _ => None,
        }
    }
}

/// Why a case was refused.
#[derive(Debug)]
pub enum CaseError {
    Parse(String),
    Invalid(String),
}

impl fmt::Display for CaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(m) => write!(f, "parity case does not parse: {m}"),
            Self::Invalid(m) => write!(f, "parity case is invalid: {m}"),
        }
    }
}

impl std::error::Error for CaseError {}

/// The 15 cases of `docs/spikes/parity.py`, in its order, as bundled TOML.
const BUNDLED: [(&str, &str); 15] = [
    ("lifecycle", include_str!("../traces/parity/lifecycle.toml")),
    ("dirty", include_str!("../traces/parity/dirty.toml")),
    ("hidden", include_str!("../traces/parity/hidden.toml")),
    ("other", include_str!("../traces/parity/other.toml")),
    ("eol", include_str!("../traces/parity/eol.toml")),
    ("filter", include_str!("../traces/parity/filter.toml")),
    ("hook", include_str!("../traces/parity/hook.toml")),
    ("hookfail", include_str!("../traces/parity/hookfail.toml")),
    ("disabled", include_str!("../traces/parity/disabled.toml")),
    (
        "no-checkout",
        include_str!("../traces/parity/no-checkout.toml"),
    ),
    ("claude", include_str!("../traces/parity/claude.toml")),
    ("collision", include_str!("../traces/parity/collision.toml")),
    ("xattr", include_str!("../traces/parity/xattr.toml")),
    ("parallel", include_str!("../traces/parity/parallel.toml")),
    ("build", include_str!("../traces/parity/build.toml")),
];

/// Cases beyond the spike's 15 that pin a behaviour the 15 leave open.
const EXTRA: [(&str, &str); 6] = [
    (
        "disabled-dir",
        include_str!("../traces/parity/disabled-dir.toml"),
    ),
    (
        "bookkeeping-new-branch",
        include_str!("../traces/parity/bookkeeping-new-branch.toml"),
    ),
    (
        "bookkeeping-bare-path",
        include_str!("../traces/parity/bookkeeping-bare-path.toml"),
    ),
    (
        "bookkeeping-detached",
        include_str!("../traces/parity/bookkeeping-detached.toml"),
    ),
    (
        "bookkeeping-remote-ref",
        include_str!("../traces/parity/bookkeeping-remote-ref.toml"),
    ),
    (
        "bookkeeping-sibling",
        include_str!("../traces/parity/bookkeeping-sibling.toml"),
    ),
];

impl ParityCase {
    /// Parses and validates a case: unknown fields and operations, paths that
    /// leave their area, bad modes and an empty count are refused.
    pub fn from_toml_str(text: &str) -> Result<ParityCase, CaseError> {
        let case: ParityCase = toml::from_str(text).map_err(|e| CaseError::Parse(e.to_string()))?;
        case.validate()?;
        Ok(case)
    }

    /// Reads a case file.
    pub fn load(path: &Path) -> Result<ParityCase, CaseError> {
        let text = fs::read_to_string(path)
            .map_err(|e| CaseError::Parse(format!("read {}: {e}", path.display())))?;
        Self::from_toml_str(&text)
    }

    /// The 15 bundled cases, in the order of `docs/spikes/parity.py`.
    pub fn bundled() -> Vec<ParityCase> {
        Self::parse_all(&BUNDLED)
    }

    /// Bundled cases that are not in the spike (see `EXTRA`).
    pub fn bundled_extra() -> Vec<ParityCase> {
        Self::parse_all(&EXTRA)
    }

    fn parse_all(files: &[(&str, &str)]) -> Vec<ParityCase> {
        files
            .iter()
            .map(|(name, text)| {
                let case = Self::from_toml_str(text)
                    .unwrap_or_else(|e| panic!("bundled parity case {name}: {e}"));
                assert_eq!(&case.case, name, "bundled case file and id disagree");
                case
            })
            .collect()
    }

    fn validate(&self) -> Result<(), CaseError> {
        let bad = |m: String| Err(CaseError::Invalid(m));
        if self.add.count == 0 || self.add.count > 16 {
            return bad("add.count must be 1..=16".into());
        }
        if self.add.count > 1 && !(self.add.path.contains("{i}")) {
            return bad("add.path needs {i} when count > 1".into());
        }
        if !is_relative(&self.add.path.replace("{i}", "0")) {
            return bad(format!("add.path {:?} leaves the arm", self.add.path));
        }
        if self.add.flags.contains(&AddFlag::ResetBranch) && self.add.branch.is_none() {
            return bad("reset_branch needs a branch".into());
        }
        if self.add.bare_path {
            let last = Path::new(&self.add.path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned());
            if !self.add.implicit_head
                || !self.add.flags.is_empty()
                || self.add.branch.is_none()
                || self.add.branch != last
                || self.add.count != 1
            {
                return bad(
                    "bare_path needs implicit_head, no flags, count 1 and a branch equal to the path's last component"
                        .into(),
                );
            }
        }
        if self.add.implicit_head && self.add.start_point.is_some() {
            return bad("implicit_head and start_point exclude each other".into());
        }
        if self.reason.is_some() && self.expect != Expect::Delegate {
            return bad("reason only goes with expect = delegate".into());
        }
        for (what, ops) in [("setup", &self.setup), ("step", &self.steps)] {
            for (i, op) in ops.iter().enumerate() {
                let n = i + 1;
                let ctx = |m: String| CaseError::Invalid(format!("{what} {n}: {m}"));
                if let Some(a) = op.area() {
                    if !matches!(a, "repo" | "wt" | "arm") && !is_relative(a) {
                        return Err(ctx(format!("area {a:?} leaves the arm")));
                    }
                }
                match op {
                    Op::Git { args, .. } if args.is_empty() => {
                        return Err(ctx("git has no arguments".into()))
                    }
                    Op::Run { program, .. } if program.is_empty() => {
                        return Err(ctx("run has no program".into()))
                    }
                    Op::Write { path, .. }
                    | Op::Append { path, .. }
                    | Op::AtomicWrite { path, .. }
                    | Op::Delete { path, .. }
                        if !is_relative(path) =>
                    {
                        return Err(ctx(format!("path {path:?} leaves its area")))
                    }
                    Op::AtomicWrite {
                        mode: Some(mode), ..
                    } if parse_mode(mode).is_none() => {
                        return Err(ctx(format!("mode {mode:?} is not octal 0..0777")))
                    }
                    Op::Hook { name, .. } if !is_plain_name(name) => {
                        return Err(ctx(format!("hook name {name:?} is not a plain name")))
                    }
                    Op::Show { file } if !is_plain_name(file) => {
                        return Err(ctx(format!("file {file:?} is not a plain name")))
                    }
                    Op::AddWorktree { path, .. } if !is_relative(path) => {
                        return Err(ctx(format!("path {path:?} leaves the arm")))
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

fn is_relative(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

fn is_plain_name(name: &str) -> bool {
    !name.is_empty() && !name.contains('/') && name != "." && name != ".."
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

/// How much of a new worktree's data sits on blocks the source checkout
/// already uses, measured with the extent oracle ([`physical`]) over tracked
/// regular files at creation time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sharing {
    /// Physical bytes of the new worktree's tracked files.
    pub worktree_bytes: u64,
    /// Bytes the new worktree adds beyond the source checkout's own.
    pub added_bytes: u64,
    /// Files the oracle could not map (empty files, inline data); they are in
    /// neither figure.
    pub unmeasurable: usize,
}

/// One step of a run: the index (0 is `add`, then the operations, then
/// `release`), its label and what was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParityStep {
    pub index: usize,
    pub label: String,
    pub outcome: StepOutcome,
}

/// One creation per instance: both arms' exit codes and plain Git's stderr,
/// kept so a failed run shows why the oracle failed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CreationTrace {
    index: u32,
    oracle_exit: Option<i32>,
    clone_exit: Option<i32>,
    oracle_stderr: String,
}

#[derive(Debug, Clone)]
pub struct ParityReport {
    pub name: String,
    pub case: String,
    pub scenario: String,
    /// Steps a full run has: `add`, the operations and `release`.
    pub total_steps: usize,
    pub steps: Vec<ParityStep>,
    /// Failure before the first step (fixture, setup or oracle).
    pub setup_error: Option<String>,
    /// What the clone backend decided for each creation, in order.
    pub decisions: Vec<Decided>,
    /// Sharing of the first created worktree, per arm: `(oracle, clone arm)`.
    pub sharing: Option<(Sharing, Sharing)>,
    /// Creation results per instance, shown when a step fails.
    creations: Vec<CreationTrace>,
    /// `present()` names of both arms at the last comparison or after creation,
    /// shown when a step fails.
    present_names: Option<(Vec<String>, Vec<String>)>,
}

impl ParityReport {
    pub fn passed(&self) -> bool {
        self.setup_error.is_none()
            && self.steps.len() == self.total_steps
            && self.steps.iter().all(|s| s.outcome == StepOutcome::Match)
    }

    pub fn first_failure(&self) -> Option<&ParityStep> {
        self.steps.iter().find(|s| s.outcome != StepOutcome::Match)
    }
}

impl fmt::Display for ParityReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "parity {} ({}, {}) on the clone arm: {}",
            self.name,
            self.case,
            self.scenario,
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
        if !self.decisions.is_empty() {
            writeln!(f, "  clone arm decided: {:?}", self.decisions)?;
        }
        if !self.passed() {
            self.write_failure_detail(f)?;
        }
        Ok(())
    }
}

impl ParityReport {
    /// Prints per-instance creation exit codes and plain Git's stderr, and the
    /// relative names both arms' `present()` reported, when a step failed.
    fn write_failure_detail(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.creations.is_empty() {
            writeln!(f, "  creations:")?;
            for c in &self.creations {
                writeln!(
                    f,
                    "    [{}] oracle exit {:?}, clone exit {:?}, oracle stderr: {}",
                    c.index,
                    c.oracle_exit,
                    c.clone_exit,
                    one_line(&c.oracle_stderr)
                )?;
            }
        }
        if let Some((oracle, subject)) = &self.present_names {
            writeln!(f, "  oracle present: {}", list_names(oracle))?;
            writeln!(f, "  clone present:  {}", list_names(subject))?;
        }
        Ok(())
    }
}

/// Trims Git error text and folds it onto one line for the failure report.
fn one_line(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return "(empty)".into();
    }
    trimmed
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join(" | ")
}

fn list_names(names: &[String]) -> String {
    if names.is_empty() {
        "(none)".into()
    } else {
        names.join(", ")
    }
}

// ---------------------------------------------------------------------------
// Running
// ---------------------------------------------------------------------------

/// Result of one command with the arm directory masked, held in memory only.
#[derive(PartialEq)]
struct Normalized {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

struct Output {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// One side of the comparison.
struct Arm {
    dir: PathBuf,
    home: PathBuf,
    repo: PathBuf,
    fixture: Fixture,
    /// Resolved id of `add.at`, set after `setup`.
    commit: String,
    /// Directories whose snapshots are compared after every step, besides the
    /// repository: every worktree this arm made, by path.
    worktrees: Vec<PathBuf>,
    /// Handles of worktrees made by the clone arm.
    handles: Vec<ViewHandle>,
}

impl Arm {
    fn build(case: &ParityCase, dir: PathBuf) -> Result<Arm, String> {
        let opts = FixtureOptions {
            seed: case.seed.unwrap_or(FixtureOptions::default().seed),
            scale: case.scale,
        };
        let fixture =
            Fixture::try_build(case.fixture, &dir, opts).map_err(|e| format!("fixture: {e}"))?;
        Ok(Arm {
            home: dir.join("home"),
            repo: fixture.root.clone(),
            dir,
            fixture,
            commit: String::new(),
            worktrees: Vec::new(),
            handles: Vec::new(),
        })
    }

    fn target_path(&self, case: &ParityCase, i: u32) -> PathBuf {
        self.dir.join(case.add.path.replace("{i}", &i.to_string()))
    }

    fn area_dir(&self, case: &ParityCase, area: Option<&str>, default: &str) -> PathBuf {
        match area.unwrap_or(default) {
            "repo" => self.repo.clone(),
            "wt" => self.target_path(case, 0),
            "arm" => self.dir.clone(),
            other => self.dir.join(other),
        }
    }

    /// `{arm}`, `{repo}`, `{wt}` and `{id}` (the resolved start commit) replaced.
    fn subst(&self, case: &ParityCase, text: &str) -> String {
        text.replace("{arm}", &self.dir.to_string_lossy())
            .replace("{repo}", &self.repo.to_string_lossy())
            .replace("{wt}", &self.target_path(case, 0).to_string_lossy())
            .replace("{id}", &self.commit)
    }

    /// Replaces this arm's directory in command output so arms compare equal.
    fn normalize(&self, bytes: &[u8]) -> String {
        let text = String::from_utf8_lossy(bytes).into_owned();
        text.replace(&*self.dir.to_string_lossy(), "<arm>")
    }

    fn git(&self, cwd: &Path, tick: u64, args: &[String]) -> Result<Output, String> {
        run_git(cwd, &self.home, tick, args)
    }

    fn norm(&self, out: Output) -> Normalized {
        Normalized {
            code: out.code,
            stdout: self.normalize(&out.stdout),
            stderr: self.normalize(&out.stderr),
        }
    }

    /// Applies one operation. Commands return their normalized result; file
    /// operations return none. `add_worktree` is handled by the caller.
    fn apply(
        &self,
        case: &ParityCase,
        op: &Op,
        default_area: &str,
        tick: u64,
    ) -> Result<Option<Normalized>, String> {
        let dir = self.area_dir(case, op.area(), default_area);
        let sub = |s: &str| self.subst(case, s);
        match op {
            Op::Git { args, .. } => {
                let args: Vec<String> = args.iter().map(|a| sub(a)).collect();
                Ok(Some(self.norm(self.git(&dir, tick, &args)?)))
            }
            Op::Run { program, args, .. } => {
                let args: Vec<String> = args.iter().map(|a| sub(a)).collect();
                let out = run_program(&sub(program), &dir, &self.home, &args)?;
                Ok(Some(self.norm(out)))
            }
            Op::Write { path, text, .. } => {
                let target = dir.join(path);
                make_parent(&target)?;
                fs::write(&target, sub(text)).map_err(|e| format!("write {path}: {e}"))?;
                Ok(None)
            }
            Op::Append { path, text, .. } => {
                let target = dir.join(path);
                make_parent(&target)?;
                let mut f = fs::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .open(&target)
                    .map_err(|e| format!("append {path}: {e}"))?;
                f.write_all(sub(text).as_bytes())
                    .map_err(|e| format!("append {path}: {e}"))?;
                Ok(None)
            }
            Op::AtomicWrite {
                path, text, mode, ..
            } => {
                let target = dir.join(path);
                make_parent(&target)?;
                let mode = mode.as_deref().and_then(parse_mode).unwrap_or(0o644);
                let tmp = target.with_extension("tadpole-save-tmp");
                let write = || -> std::io::Result<()> {
                    let mut f = fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .mode(mode)
                        .open(&tmp)?;
                    f.write_all(sub(text).as_bytes())?;
                    f.sync_all()?;
                    fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
                    fs::rename(&tmp, &target)
                };
                write().map_err(|e| {
                    let _ = fs::remove_file(&tmp);
                    format!("atomic_write {path}: {e}")
                })?;
                Ok(None)
            }
            Op::Delete { path, .. } => {
                fs::remove_file(dir.join(path)).map_err(|e| format!("delete {path}: {e}"))?;
                Ok(None)
            }
            Op::Hook { name, script } => {
                let hooks = self.repo.join(".git").join("hooks");
                fs::create_dir_all(&hooks).map_err(|e| format!("hook {name}: {e}"))?;
                let target = hooks.join(name);
                fs::write(&target, sub(script)).map_err(|e| format!("hook {name}: {e}"))?;
                fs::set_permissions(&target, fs::Permissions::from_mode(0o755))
                    .map_err(|e| format!("hook {name}: {e}"))?;
                Ok(None)
            }
            Op::Show { file } => {
                let text = fs::read(self.dir.join(file)).ok();
                Ok(Some(Normalized {
                    code: Some(0),
                    stdout: text
                        .map(|t| self.normalize(&t))
                        .unwrap_or_else(|| "absent".into()),
                    stderr: String::new(),
                }))
            }
            Op::AddWorktree { .. } => Err("internal: add_worktree is handled by the driver".into()),
        }
    }

    /// Worktrees that currently exist, as paths relative to the arm directory.
    fn present(&self) -> Vec<(String, PathBuf)> {
        self.worktrees
            .iter()
            .filter(|p| p.join(".git").exists())
            .map(|p| {
                let rel = p.strip_prefix(&self.dir).unwrap_or(p);
                (rel.to_string_lossy().into_owned(), p.clone())
            })
            .collect()
    }
}

fn make_parent(target: &Path) -> Result<(), String> {
    match target.parent() {
        Some(p) => fs::create_dir_all(p).map_err(|e| format!("create {}: {e}", p.display())),
        None => Ok(()),
    }
}

/// What one creation left behind, per arm.
#[derive(PartialEq)]
struct Created {
    code: Option<i32>,
    /// Git's error text, masked; shown only when the exit status is wrong.
    stderr: String,
    branch: bool,
    registered: bool,
}

/// Runs `case` against the oracle and the clone arm.
///
/// Never panics on a backend or Git failure: those become the report.
pub fn run_parity(clone: &CloneArm, case: &ParityCase) -> ParityReport {
    let mut report = ParityReport {
        name: case.name.clone(),
        case: case.case.clone(),
        scenario: case.scenario.clone(),
        total_steps: case.steps.len() + 2,
        steps: Vec::new(),
        setup_error: None,
        decisions: Vec::new(),
        sharing: None,
        creations: Vec::new(),
        present_names: None,
    };
    if let Err(e) = run_inner(clone, case, &mut report) {
        report.setup_error = Some(e);
    }
    report
}

fn run_inner(clone: &CloneArm, case: &ParityCase, report: &mut ParityReport) -> Result<(), String> {
    let scratch = ScratchDir::new("parity").map_err(|e| format!("scratch dir: {e}"))?;
    let root = fs::canonicalize(scratch.path()).map_err(|e| format!("scratch dir: {e}"))?;
    let mut oracle_arm = Arm::build(case, root.join("oracle"))?;
    let mut subject = Arm::build(case, root.join("subject"))?;
    if oracle_arm.fixture.head != subject.fixture.head {
        return Err("fixtures differ between arms; seed is not deterministic here".into());
    }

    // Setup on the source repository, both arms.
    for arm in [&mut oracle_arm, &mut subject] {
        for (i, op) in case.setup.iter().enumerate() {
            let tick = SETUP_TICK_BASE + i as u64;
            let out = arm
                .apply(case, op, "repo", tick)
                .map_err(|e| format!("setup {} ({}): {e}", i + 1, op.label()))?;
            if let (Some(out), Some(want)) = (&out, expected_exit(op)) {
                if out.code != Some(want) {
                    return Err(format!(
                        "setup {} ({}) exited with {:?}, case expects {want}",
                        i + 1,
                        op.label(),
                        out.code
                    ));
                }
            }
        }
        let rev = arm.git(
            &arm.repo,
            ADD_TICK,
            &["rev-parse".into(), format!("{}^{{commit}}", case.add.at)],
        )?;
        if rev.code != Some(0) {
            return Err(format!("cannot resolve add.at {:?}", case.add.at));
        }
        arm.commit = String::from_utf8_lossy(&rev.stdout).trim().to_string();
    }
    if oracle_arm.commit != subject.commit {
        return Err("arms disagree on the start commit".into());
    }

    // Step 0: the creation(s).
    let created = create_all(clone, case, &mut oracle_arm, &mut subject);
    let (oracle_made, subject_made) = match created {
        Ok(v) => v,
        Err((side, message)) => {
            push(
                report,
                0,
                "add".into(),
                StepOutcome::Error { side, message },
            );
            return Ok(());
        }
    };
    report.decisions = clone.decisions();
    report.creations = oracle_made
        .iter()
        .zip(&subject_made)
        .enumerate()
        .map(|(i, (oracle, subject))| CreationTrace {
            index: i as u32,
            oracle_exit: oracle.code,
            clone_exit: subject.code,
            oracle_stderr: oracle.stderr.clone(),
        })
        .collect();
    report.present_names = Some((
        names_of(&oracle_arm.present()),
        names_of(&subject.present()),
    ));
    let mut fields = Vec::new();
    if oracle_made.len() != subject_made.len() {
        fields.push("created".to_string());
    }
    for (a, b) in oracle_made.iter().zip(&subject_made) {
        if a.code != b.code {
            fields.push("exit_code".to_string());
        }
        if a.branch != b.branch {
            fields.push("branch".to_string());
        }
        if a.registered != b.registered {
            fields.push("registered".to_string());
        }
    }
    fields.dedup();
    if let Some(first) = oracle_made.first() {
        if first.code != Some(case.add.expect_exit) {
            let message = format!(
                "git worktree add exited with {:?}, case expects {}: {}",
                first.code,
                case.add.expect_exit,
                first.stderr.trim()
            );
            push(
                report,
                0,
                "add".into(),
                StepOutcome::Error {
                    side: Side::Oracle,
                    message,
                },
            );
            return Ok(());
        }
    }
    if let Err(message) = check_decision(case, &report.decisions) {
        push(
            report,
            0,
            "add".into(),
            StepOutcome::Error {
                side: Side::Subject,
                message,
            },
        );
        return Ok(());
    }
    if !compare_all(report, 0, "add".into(), &oracle_arm, &subject, fields) {
        return Ok(());
    }
    report.sharing = measure_sharing(case, &oracle_arm, &subject);

    // The operations.
    for (i, op) in case.steps.iter().enumerate() {
        let index = i + 1;
        let tick = STEP_TICK_BASE + index as u64;
        let label = op.label();
        let (o, s) = if let Op::AddWorktree { path, branch } = op {
            let o = add_worktree_oracle(case, &oracle_arm, path, branch.as_deref(), tick);
            let s = add_worktree_subject(clone, case, &mut subject, path, branch.as_deref(), tick);
            if o.is_ok() {
                oracle_arm.worktrees.push(oracle_arm.dir.join(path));
            }
            (o, s)
        } else {
            let o = oracle_arm.apply(case, op, "wt", tick);
            let s = if o.is_ok() {
                subject.apply(case, op, "wt", tick)
            } else {
                Ok(None)
            };
            (o, s)
        };
        let o = match o {
            Ok(o) => o,
            Err(message) => {
                push(
                    report,
                    index,
                    label,
                    StepOutcome::Error {
                        side: Side::Oracle,
                        message,
                    },
                );
                return Ok(());
            }
        };
        if let (Some(out), Some(want)) = (&o, expected_exit(op)) {
            if out.code != Some(want) {
                let message = format!("exited with {:?}, case expects {want}", out.code);
                push(
                    report,
                    index,
                    label,
                    StepOutcome::Error {
                        side: Side::Oracle,
                        message,
                    },
                );
                return Ok(());
            }
        }
        let s = match s {
            Ok(s) => s,
            Err(message) => {
                push(
                    report,
                    index,
                    label,
                    StepOutcome::Error {
                        side: Side::Subject,
                        message,
                    },
                );
                return Ok(());
            }
        };
        let mut fields = Vec::new();
        if let (Some(a), Some(b)) = (&o, &s) {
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
        if !compare_all(report, index, label, &oracle_arm, &subject, fields) {
            return Ok(());
        }
    }

    // Last step: the backend lets go of every worktree it made that still
    // exists. Each must still equal Git's.
    let index = case.steps.len() + 1;
    for view in subject.handles.clone() {
        if !view.path.join(".git").exists() {
            continue;
        }
        if let Err(e) = clone.release(&view) {
            push(
                report,
                index,
                "release".into(),
                StepOutcome::Error {
                    side: Side::Subject,
                    message: e.to_string(),
                },
            );
            return Ok(());
        }
    }
    for p in oracle_arm.present() {
        let view = ViewHandle {
            backend: PlainGit.id(),
            repo: RepoId::new(oracle_arm.repo.to_string_lossy()),
            path: p.1,
        };
        if let Err(e) = PlainGit.release(&view) {
            push(
                report,
                index,
                "release".into(),
                StepOutcome::Error {
                    side: Side::Oracle,
                    message: e.to_string(),
                },
            );
            return Ok(());
        }
    }
    compare_all(
        report,
        index,
        "release".into(),
        &oracle_arm,
        &subject,
        vec![],
    );
    Ok(())
}

fn expected_exit(op: &Op) -> Option<i32> {
    match op {
        Op::Git { expect_exit, .. } | Op::Run { expect_exit, .. } => Some(expect_exit.unwrap_or(0)),
        _ => None,
    }
}

fn push(report: &mut ParityReport, index: usize, label: String, outcome: StepOutcome) {
    report.steps.push(ParityStep {
        index,
        label,
        outcome,
    });
}

/// The clone arm's decisions against what the case says.
fn check_decision(case: &ParityCase, decisions: &[Decided]) -> Result<(), String> {
    let want = case.add.count as usize;
    if decisions.len() < want {
        return Err(format!(
            "clone arm decided {} time(s), case makes {want}",
            decisions.len()
        ));
    }
    for d in &decisions[..want] {
        let ok = match (case.expect, d) {
            (Expect::Created, Decided::Created) => true,
            (Expect::Delegate, Decided::Delegated(cause)) => case
                .reason
                .as_deref()
                .is_none_or(|needle| cause.contains(needle)),
            (Expect::Refused, Decided::Refused(_)) => true,
            _ => false,
        };
        if !ok {
            return Err(format!(
                "case expects {:?}{}, clone arm decided {d:?}",
                case.expect,
                case.reason
                    .as_deref()
                    .map(|r| format!(" ({r})"))
                    .unwrap_or_default()
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Creation
// ---------------------------------------------------------------------------

/// `git [-c ...] worktree add ...` for instance `i`.
fn add_args(case: &ParityCase, arm: &Arm, i: u32) -> Vec<String> {
    let spec = &case.add;
    let mut args: Vec<String> = Vec::new();
    for c in &spec.config {
        args.push("-c".into());
        args.push(arm.subst(case, c));
    }
    args.push("worktree".into());
    args.push("add".into());
    if spec.no_track {
        args.push("--no-track".into());
    }
    for flag in &spec.flags {
        match flag {
            AddFlag::Force => args.push("--force".into()),
            AddFlag::NoCheckout => args.push("--no-checkout".into()),
            AddFlag::ResetBranch => {}
        }
    }
    let branch = spec
        .branch
        .as_ref()
        .map(|b| b.replace("{i}", &i.to_string()));
    match branch {
        Some(_) if spec.bare_path => {}
        Some(b) if spec.flags.contains(&AddFlag::ResetBranch) => {
            args.push("-B".into());
            args.push(b);
        }
        Some(b) => {
            args.push("-b".into());
            args.push(b);
        }
        None => args.push("--detach".into()),
    }
    args.push(arm.target_path(case, i).to_string_lossy().into_owned());
    if !spec.implicit_head {
        args.push(typed_start(case, arm));
    }
    args
}

fn typed_start(case: &ParityCase, arm: &Arm) -> String {
    match &case.add.start_point {
        Some(t) => t.replace("{id}", &arm.commit),
        None => arm.commit.clone(),
    }
}

fn request(case: &ParityCase, arm: &Arm, i: u32) -> CreateRequest {
    let target = match &case.add.branch {
        Some(b) => Target::NewBranch {
            name: b.replace("{i}", &i.to_string()),
            at: CommitId::new(arm.commit.clone()),
        },
        None => Target::Detached(CommitId::new(arm.commit.clone())),
    };
    CreateRequest {
        repo: RepoId::new(arm.repo.to_string_lossy()),
        worktree_path: arm.target_path(case, i),
        target,
    }
}

fn options(case: &ParityCase, arm: &Arm) -> CreateOptions {
    let has = |f| case.add.flags.contains(&f);
    CreateOptions {
        add_flags: AddFlags {
            force: has(AddFlag::Force),
            reset_branch: has(AddFlag::ResetBranch),
            orphan: false,
            no_checkout: has(AddFlag::NoCheckout),
        },
        git_config: case
            .add
            .config
            .iter()
            .map(|c| OsString::from(arm.subst(case, c)))
            .collect(),
        // `None` is the implicit `HEAD`; an id typed on the command line is a
        // start point like any other.
        start_point: (!case.add.implicit_head).then(|| typed_start(case, arm)),
        registration_root: None,
        cancel: None,
        caller_runs_post_checkout: false,
        // `-B` stays a delegation here (`add_flags.reset_branch`), and
        // `--no-track` is plain Git only in this harness.
        force_branch: false,
        no_track: false,
    }
}

/// Runs the hook the way the shim does, after the clone arm created the
/// worktree; returns the status `git worktree add` would exit with.
fn run_post_checkout(
    arm: &Arm,
    req: &CreateRequest,
    opts: &CreateOptions,
    hook: &Path,
) -> Result<i32, (Side, String)> {
    let commit = arm.commit.clone();
    run_hook(&HookRun {
        hook,
        worktree: &req.worktree_path,
        commit: &commit,
        git_program: Path::new("/usr/bin/git"),
        git_config: &opts.git_config,
        // Every case runs `worktree add` from the repository top.
        prefix: std::ffi::OsStr::new(""),
        extra_env: &[],
        cancel: None,
    })
    .map(post_checkout::HookStatus::exit_code)
    .map_err(|e| (Side::Subject, format!("post-checkout hook: {e}")))
}

fn outcome_of(arm: &Arm, case: &ParityCase, i: u32, out: Option<&Output>) -> Created {
    let code = out.map_or(Some(0), |o| o.code);
    let stderr = out.map_or_else(String::new, |o| arm.normalize(&o.stderr));
    let name = case
        .add
        .branch
        .as_ref()
        .map(|b| b.replace("{i}", &i.to_string()));
    let branch = name.is_some_and(|n| {
        arm.git(&arm.repo, ADD_TICK, &["branch".into(), "--list".into(), n])
            .map(|o| !o.stdout.is_empty())
            .unwrap_or(false)
    });
    Created {
        code,
        stderr,
        branch,
        registered: arm.target_path(case, i).join(".git").exists(),
    }
}

type Side2<T> = Result<T, (Side, String)>;
/// A creation by the clone arm: what was left, and the handle when cloned.
type Subject = Side2<(Created, Option<ViewHandle>)>;

/// Makes every instance in both arms: plain Git for the oracle; the clone arm
/// first, then plain Git with the same arguments when it delegated or refused.
fn create_all(
    clone: &CloneArm,
    case: &ParityCase,
    oracle_arm: &mut Arm,
    subject: &mut Arm,
) -> Side2<(Vec<Created>, Vec<Created>)> {
    let n = case.add.count;
    let oracle_ref: &Arm = oracle_arm;
    let subject_ref: &Arm = subject;

    let run_oracle = |i: u32| -> Side2<Created> {
        let out = oracle_ref
            .git(
                &oracle_ref.repo,
                ADD_TICK + u64::from(i),
                &add_args(case, oracle_ref, i),
            )
            .map_err(|e| (Side::Oracle, e))?;
        Ok(outcome_of(oracle_ref, case, i, Some(&out)))
    };
    let run_subject = |i: u32| -> Subject {
        let req = request(case, subject_ref, i);
        let mut opts = options(case, subject_ref);
        // Like the shim: resolve `post-checkout` before creating, run it after.
        let hook = clone
            .backend()
            .resolve_post_checkout(&subject_ref.repo, &opts.git_config);
        opts.caller_runs_post_checkout = hook != HookLookup::Unknown;
        if let HookLookup::Disabled { registration_root } = &hook {
            opts.registration_root.clone_from(registration_root);
        }
        match clone.add(&req, &opts) {
            AddResult::Created(v) => {
                let mut created = outcome_of(subject_ref, case, i, None);
                if let HookLookup::Found(file) = &hook {
                    created.code = Some(run_post_checkout(subject_ref, &req, &opts, file)?);
                }
                Ok((created, Some(v)))
            }
            AddResult::Delegated(_) | AddResult::Refused(_) => {
                let out = subject_ref
                    .git(
                        &subject_ref.repo,
                        ADD_TICK + u64::from(i),
                        &add_args(case, subject_ref, i),
                    )
                    .map_err(|e| (Side::Subject, e))?;
                Ok((outcome_of(subject_ref, case, i, Some(&out)), None))
            }
        }
    };

    let (oracle_runs, subject_runs): (Vec<Side2<Created>>, Vec<Subject>) = if n == 1 {
        (vec![run_oracle(0)], vec![run_subject(0)])
    } else {
        std::thread::scope(|s| {
            let o: Vec<_> = (0..n).map(|i| s.spawn(move || run_oracle(i))).collect();
            let su: Vec<_> = (0..n).map(|i| s.spawn(move || run_subject(i))).collect();
            (
                o.into_iter()
                    .map(|h| h.join().expect("oracle creation thread"))
                    .collect(),
                su.into_iter()
                    .map(|h| h.join().expect("clone arm creation thread"))
                    .collect(),
            )
        })
    };
    let mut o_all = Vec::new();
    for r in oracle_runs {
        o_all.push(r?);
    }
    let mut s_all = Vec::new();
    let mut handles = Vec::new();
    for r in subject_runs {
        let (c, v) = r?;
        s_all.push(c);
        handles.extend(v);
    }
    for i in 0..n {
        oracle_arm.worktrees.push(oracle_arm.target_path(case, i));
        subject.worktrees.push(subject.target_path(case, i));
    }
    subject.handles.extend(handles);
    Ok((o_all, s_all))
}

fn add_worktree_args(arm: &Arm, path: &str, branch: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = vec!["worktree".into(), "add".into()];
    match branch {
        Some(b) => args.extend(["-b".into(), b.into()]),
        None => args.push("--detach".into()),
    }
    args.push(arm.dir.join(path).to_string_lossy().into_owned());
    args.push(arm.commit.clone());
    args
}

fn add_worktree_oracle(
    _case: &ParityCase,
    arm: &Arm,
    path: &str,
    branch: Option<&str>,
    tick: u64,
) -> Result<Option<Normalized>, String> {
    let out = arm.git(&arm.repo, tick, &add_worktree_args(arm, path, branch))?;
    if out.code != Some(0) {
        return Err(format!("git worktree add exited with {:?}", out.code));
    }
    Ok(Some(Normalized {
        code: Some(0),
        stdout: String::new(),
        stderr: String::new(),
    }))
}

fn add_worktree_subject(
    clone: &CloneArm,
    _case: &ParityCase,
    arm: &mut Arm,
    path: &str,
    branch: Option<&str>,
    _tick: u64,
) -> Result<Option<Normalized>, String> {
    let target = arm.dir.join(path);
    let commit = CommitId::new(arm.commit.clone());
    let req = CreateRequest {
        repo: RepoId::new(arm.repo.to_string_lossy()),
        worktree_path: target.clone(),
        target: match branch {
            Some(b) => Target::NewBranch {
                name: b.to_owned(),
                at: commit,
            },
            None => Target::Detached(commit),
        },
    };
    // The oracle types the commit id, so the clone arm is given it as typed.
    let opts = CreateOptions {
        start_point: Some(arm.commit.clone()),
        ..CreateOptions::default()
    };
    match clone.add(&req, &opts) {
        AddResult::Created(v) => {
            arm.handles.push(v);
            arm.worktrees.push(target);
            Ok(Some(Normalized {
                code: Some(0),
                stdout: String::new(),
                stderr: String::new(),
            }))
        }
        other => Err(format!(
            "clone arm did not clone the extra worktree: {:?}",
            other.decided()
        )),
    }
}

// ---------------------------------------------------------------------------
// Comparing
// ---------------------------------------------------------------------------

fn names_of(present: &[(String, PathBuf)]) -> Vec<String> {
    present.iter().map(|(name, _)| name.clone()).collect()
}

/// Pairs both arms' existing worktrees by relative name, never by rank. A name
/// present in only one arm becomes one `worktrees` field naming that arm's
/// missing worktree; it is not paired with another worktree. Pairs keep the
/// oracle's `present()` order, so matching name lists pair as they always did.
fn pair_worktrees(
    oracle: &[(String, PathBuf)],
    subject: &[(String, PathBuf)],
) -> (Vec<(String, PathBuf, PathBuf)>, Vec<String>) {
    let in_oracle: HashSet<&str> = oracle.iter().map(|(name, _)| name.as_str()).collect();
    let by_subject: HashMap<&str, &PathBuf> = subject
        .iter()
        .map(|(name, path)| (name.as_str(), path))
        .collect();
    let mut pairs = Vec::new();
    let mut missing = Vec::new();
    for (name, oracle_path) in oracle {
        match by_subject.get(name.as_str()) {
            Some(subject_path) => {
                pairs.push((name.clone(), oracle_path.clone(), (*subject_path).clone()))
            }
            None => missing.push(format!("worktrees: {name} missing on subject")),
        }
    }
    for (name, _) in subject {
        if !in_oracle.contains(name.as_str()) {
            missing.push(format!("worktrees: {name} missing on oracle"));
        }
    }
    (pairs, missing)
}

/// Snapshots the repository and every existing worktree of both arms, compares
/// them (allocation excluded), pushes one step report and returns whether it
/// matched. `fields` holds differences found before the snapshots.
fn compare_all(
    report: &mut ParityReport,
    index: usize,
    label: String,
    oracle_arm: &Arm,
    subject: &Arm,
    mut fields: Vec<String>,
) -> bool {
    let a_present = oracle_arm.present();
    let b_present = subject.present();
    report.present_names = Some((names_of(&a_present), names_of(&b_present)));
    let (worktree_pairs, missing) = pair_worktrees(&a_present, &b_present);
    fields.extend(missing);
    let mut pairs: Vec<(String, PathBuf, PathBuf)> = vec![(
        "repo".to_string(),
        oracle_arm.repo.clone(),
        subject.repo.clone(),
    )];
    pairs.extend(worktree_pairs);
    for (name, a, b) in pairs {
        let sa = match oracle::snapshot(&a) {
            Ok(s) => s,
            Err(e) => {
                push(
                    report,
                    index,
                    label,
                    StepOutcome::Error {
                        side: Side::Oracle,
                        message: format!("{name}: {e}"),
                    },
                );
                return false;
            }
        };
        let sb = match oracle::snapshot(&b) {
            Ok(s) => s,
            Err(e) => {
                push(
                    report,
                    index,
                    label,
                    StepOutcome::Error {
                        side: Side::Subject,
                        message: format!("{name}: {e}"),
                    },
                );
                return false;
            }
        };
        fields.extend(differing(&name, &sa, &sb));
        if name != "repo" {
            match (bookkeeping(&a), bookkeeping(&b)) {
                (Ok(x), Ok(y)) => fields.extend(x.differing(&name, &y)),
                (Err(e), _) | (_, Err(e)) => {
                    push(
                        report,
                        index,
                        label,
                        StepOutcome::Error {
                            side: Side::Subject,
                            message: format!("{name}: bookkeeping: {e}"),
                        },
                    );
                    return false;
                }
            }
        }
    }
    let outcome = if fields.is_empty() {
        StepOutcome::Match
    } else {
        StepOutcome::Mismatch { fields }
    };
    let matched = outcome == StepOutcome::Match;
    push(report, index, label, outcome);
    matched
}

/// Oracle fields that differ, prefixed with the tree they are in (`wt:bytes`).
/// Allocation is a measurement, not a contract.
fn differing(tree: &str, a: &Snapshot, b: &Snapshot) -> Vec<String> {
    a.changed_fields(b)
        .into_iter()
        .filter(|f| *f != "allocation")
        .map(|f| format!("{tree}:{f}"))
        .collect()
}

/// What Git itself keeps about a worktree, besides its files: the entries of
/// its administrative directory, `ORIG_HEAD`, and the reflogs of `HEAD` and of
/// the branch it is on. Reflog lines are compared as old id, new id and message
/// (the identity and the time on them are the machine's, not Git's logic).
///
/// Tadpole's own `tadpole-managed` marker is left out: it is the one entry the
/// clone path adds on purpose (issue #164, F5).
#[derive(Debug, PartialEq, Eq)]
struct Bookkeeping {
    entries: Vec<String>,
    orig_head: Option<String>,
    head_reflog: Vec<String>,
    /// `None` when `HEAD` is detached.
    branch_reflog: Option<Vec<String>>,
}

/// Tadpole's marker file in a worktree's administrative directory.
const MANAGED_MARKER: &str = "tadpole-managed";

fn bookkeeping(wt: &Path) -> Result<Bookkeeping, String> {
    let link = fs::read_to_string(wt.join(".git")).map_err(|e| format!("read .git: {e}"))?;
    let admin = PathBuf::from(
        link.trim()
            .strip_prefix("gitdir:")
            .ok_or("`.git` is not a gitdir file")?
            .trim(),
    );
    let mut entries: Vec<String> = fs::read_dir(&admin)
        .map_err(|e| format!("read admin dir: {e}"))?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n != MANAGED_MARKER)
        .collect();
    entries.sort();
    let text = |p: PathBuf| fs::read_to_string(p).ok();
    let head = text(admin.join("HEAD")).ok_or("read HEAD")?;
    let branch_reflog = match head.trim().strip_prefix("ref: refs/heads/") {
        Some(name) => {
            let common = text(admin.join("commondir")).ok_or("read commondir")?;
            let common = admin.join(common.trim());
            Some(reflog_lines(&common.join("logs/refs/heads").join(name)))
        }
        None => None,
    };
    Ok(Bookkeeping {
        entries,
        orig_head: text(admin.join("ORIG_HEAD")),
        head_reflog: reflog_lines(&admin.join("logs/HEAD")),
        branch_reflog,
    })
}

/// `<old> <new> <message>` per line of a reflog file; empty when absent.
fn reflog_lines(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| {
            let (head, message) = line.split_once('\t').unwrap_or((line, ""));
            let mut ids = head.split(' ');
            format!(
                "{} {} {message}",
                ids.next().unwrap_or_default(),
                ids.next().unwrap_or_default()
            )
        })
        .collect()
}

impl Bookkeeping {
    /// Field names that differ, prefixed with the tree (`wt:head_reflog`).
    fn differing(&self, tree: &str, other: &Bookkeeping) -> Vec<String> {
        let mut out = Vec::new();
        let mut note = |same: bool, field: &str| {
            if !same {
                out.push(format!("{tree}:{field}"));
            }
        };
        note(self.entries == other.entries, "admin_entries");
        note(self.orig_head == other.orig_head, "orig_head");
        note(self.head_reflog == other.head_reflog, "head_reflog");
        note(self.branch_reflog == other.branch_reflog, "branch_reflog");
        out
    }
}

// ---------------------------------------------------------------------------
// Sharing at creation
// ---------------------------------------------------------------------------

fn measure_sharing(
    case: &ParityCase,
    oracle_arm: &Arm,
    subject: &Arm,
) -> Option<(Sharing, Sharing)> {
    if case.add.count != 1 {
        return None;
    }
    Some((sharing_of(case, oracle_arm)?, sharing_of(case, subject)?))
}

/// Tracked regular files of the new worktree against the same paths in the
/// source checkout.
fn sharing_of(case: &ParityCase, arm: &Arm) -> Option<Sharing> {
    let wt = arm.target_path(case, 0);
    if !wt.join(".git").exists() {
        return None;
    }
    let listed = arm
        .git(&wt, ADD_TICK, &["ls-files".into(), "-z".into()])
        .ok()?;
    let rels: Vec<PathBuf> = listed
        .stdout
        .split(|b| *b == 0)
        .filter(|r| !r.is_empty())
        .map(|r| PathBuf::from(OsStr::from_bytes(r)))
        .collect();
    let regular = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.is_file());
    let in_wt: Vec<PathBuf> = rels
        .iter()
        .map(|r| wt.join(r))
        .filter(|p| regular(p))
        .collect();
    let in_repo: Vec<PathBuf> = rels
        .iter()
        .map(|r| arm.repo.join(r))
        .filter(|p| regular(p))
        .collect();
    let only_wt = physical::cohort(&in_wt).ok()?;
    let only_repo = physical::cohort(&in_repo).ok()?;
    let both: Vec<PathBuf> = in_repo.iter().chain(&in_wt).cloned().collect();
    let both = physical::cohort(&both).ok()?;
    Some(Sharing {
        worktree_bytes: only_wt.distinct_bytes,
        added_bytes: both.distinct_bytes.saturating_sub(only_repo.distinct_bytes),
        unmeasurable: both.unmeasurable.len(),
    })
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// Ordinary Git with a clean environment: no user or system config, fixed
/// identity, and a clock fixed per `tick` so equal work gives equal ids.
fn run_git(cwd: &Path, home: &Path, tick: u64, args: &[String]) -> Result<Output, String> {
    let stamp = format!("{} +0000", BASE_EPOCH + 60 * tick);
    let mut command = Command::new("git");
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
        .env("GIT_AUTHOR_NAME", "Tadpole Runner")
        .env("GIT_AUTHOR_EMAIL", "runner@example.invalid")
        .env("GIT_COMMITTER_NAME", "Tadpole Runner")
        .env("GIT_COMMITTER_EMAIL", "runner@example.invalid")
        .env("GIT_AUTHOR_DATE", &stamp)
        .env("GIT_COMMITTER_DATE", &stamp)
        .env("LC_ALL", "C")
        .env("TZ", "UTC")
        // A checkout that outlasts this prints a progress meter on stderr;
        // whether an arm crosses that line depends on machine load.
        .env("GIT_PROGRESS_DELAY", "3600");
    let out = command
        .output()
        .map_err(|e| format!("spawn git {}: {e}", args.first().map_or("", String::as_str)))?;
    Ok(Output {
        code: out.status.code(),
        stdout: out.stdout,
        stderr: out.stderr,
    })
}

/// Any other program, same clean environment.
fn run_program(program: &str, cwd: &Path, home: &Path, args: &[String]) -> Result<Output, String> {
    let out = Command::new(program)
        .current_dir(cwd)
        .args(args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("LC_ALL", "C")
        .env("TZ", "UTC")
        .output()
        .map_err(|e| format!("spawn {program}: {e}"))?;
    Ok(Output {
        code: out.status.code(),
        stdout: out.stdout,
        stderr: out.stderr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn present(names: &[&str]) -> Vec<(String, PathBuf)> {
        names
            .iter()
            .map(|name| ((*name).to_owned(), PathBuf::from("/arm").join(name)))
            .collect()
    }

    fn paired_names(pairs: &[(String, PathBuf, PathBuf)]) -> Vec<&str> {
        pairs.iter().map(|(name, _, _)| name.as_str()).collect()
    }

    fn assert_paired_with_own_counterpart(pairs: &[(String, PathBuf, PathBuf)]) {
        for (name, oracle_path, subject_path) in pairs {
            assert_eq!(oracle_path.strip_prefix("/arm").unwrap(), Path::new(name));
            assert_eq!(subject_path.strip_prefix("/arm").unwrap(), Path::new(name));
        }
    }

    #[test]
    fn pairs_matching_worktree_names_as_before() {
        let oracle = present(&["out/0", "out/1", "out/2", "out/3", "out/4"]);
        let subject = oracle.clone();
        let (pairs, missing) = pair_worktrees(&oracle, &subject);
        let expected: Vec<_> = oracle
            .iter()
            .map(|(name, path)| (name.clone(), path.clone(), path.clone()))
            .collect();
        assert_eq!(pairs, expected);
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    fn a_worktree_missing_on_the_oracle_is_reported_once_and_never_mispaired() {
        let oracle = present(&["out/0", "out/1", "out/3", "out/4"]);
        let subject = present(&["out/0", "out/1", "out/2", "out/3", "out/4"]);
        let (pairs, missing) = pair_worktrees(&oracle, &subject);
        assert_eq!(missing, vec!["worktrees: out/2 missing on oracle"]);
        assert_eq!(
            paired_names(&pairs),
            vec!["out/0", "out/1", "out/3", "out/4"]
        );
        assert_paired_with_own_counterpart(&pairs);
    }

    #[test]
    fn a_worktree_missing_on_the_subject_is_reported_once_and_never_mispaired() {
        let oracle = present(&["out/0", "out/1", "out/2", "out/3", "out/4"]);
        let subject = present(&["out/0", "out/1", "out/3", "out/4"]);
        let (pairs, missing) = pair_worktrees(&oracle, &subject);
        assert_eq!(missing, vec!["worktrees: out/2 missing on subject"]);
        assert_eq!(
            paired_names(&pairs),
            vec!["out/0", "out/1", "out/3", "out/4"]
        );
        assert_paired_with_own_counterpart(&pairs);
    }

    fn mismatched_report(
        creations: Vec<CreationTrace>,
        present_names: Option<(Vec<String>, Vec<String>)>,
    ) -> ParityReport {
        ParityReport {
            name: "parallel".into(),
            case: "parallel".into(),
            scenario: "S1".into(),
            total_steps: 4,
            steps: vec![ParityStep {
                index: 0,
                label: "add".into(),
                outcome: StepOutcome::Mismatch {
                    fields: vec!["worktrees: out/2 missing on oracle".into()],
                },
            }],
            setup_error: None,
            decisions: Vec::new(),
            sharing: None,
            creations,
            present_names,
        }
    }

    #[test]
    fn a_failed_report_shows_each_instance_and_both_present_lists() {
        let report = mismatched_report(
            vec![
                CreationTrace {
                    index: 0,
                    oracle_exit: Some(0),
                    clone_exit: Some(0),
                    oracle_stderr: String::new(),
                },
                CreationTrace {
                    index: 2,
                    oracle_exit: Some(128),
                    clone_exit: Some(0),
                    oracle_stderr: "fatal: could not lock\n".into(),
                },
            ],
            Some((
                vec!["out/0".into(), "out/1".into(), "out/3".into()],
                vec![
                    "out/0".into(),
                    "out/1".into(),
                    "out/2".into(),
                    "out/3".into(),
                ],
            )),
        );
        let shown = report.to_string();
        assert!(
            shown.contains("[0] oracle exit Some(0), clone exit Some(0), oracle stderr: (empty)"),
            "{shown}"
        );
        assert!(
            shown.contains(
                "[2] oracle exit Some(128), clone exit Some(0), oracle stderr: fatal: could not lock"
            ),
            "{shown}"
        );
        assert!(
            shown.contains("oracle present: out/0, out/1, out/3"),
            "{shown}"
        );
        assert!(
            shown.contains("clone present:  out/0, out/1, out/2, out/3"),
            "{shown}"
        );
    }
}
