//! Tadpole savings demo (`treepool-demo`).
//!
//! Shows what shared storage does for a repository, on a disposable copy:
//!
//! 1. Validate the source (read-only) and check there is room for the run.
//! 2. **Plain arm**: copy the repository onto a fresh isolated APFS image, then
//!    make N worktrees with `git worktree add`.
//! 3. **Clone arm**: the same on a second image, with every worktree created by
//!    [`treepool_core::clone::backend::CloneBackend`] (through the
//!    conformance crate's `CloneArm`, so a delegation falls back to plain Git
//!    exactly as a launcher would, and is counted).
//! 4. Report creation time, logical size, physical disk used (exact free-space
//!    delta on the image, or physical extents when no image can be made),
//!    savings and a parity check against plain Git.
//! 5. Remove everything, unless `--keep`.
//!
//! The source is never written to. Nothing is installed; PATH and Git
//! configuration are never touched. Every number on the screen was measured on
//! this run, on this host, and says so. See `docs/demo.md`.

pub mod args;
pub mod arm;
pub mod gitcmd;
pub mod report;
pub mod source;

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use treepool_conformance::fixtures::ScratchDir;
use treepool_conformance::oracle::{volume_free_bytes, Snapshot};

use crate::arm::{Arena, ArmKind};
use crate::gitcmd::PlainGit;
use crate::report::{ArmSummary, KeptArm, ParityRow, Report, SourceSummary};

/// Default number of worktrees per arm.
pub const DEFAULT_WORKTREES: usize = 5;
/// Largest number of worktrees per arm.
pub const MAX_WORKTREES: usize = 25;

const MIB: u64 = 1024 * 1024;

/// Why the demo stopped.
#[derive(Debug)]
pub enum DemoError {
    /// Bad command line.
    Usage(String),
    /// The demo declined to start (bad source, not enough space).
    Refused(String),
    /// A Git command failed.
    Git(String),
    /// A file-system step failed.
    Io(String),
    /// The clone backend refused a request (not a delegation).
    Backend(String),
    /// A signal asked the run to stop. Everything was cleaned up.
    Interrupted,
}

impl DemoError {
    /// Process exit code: 2 usage, 130 interrupted, 1 everything else.
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Usage(_) => 2,
            Self::Interrupted => 130,
            _ => 1,
        }
    }
}

impl fmt::Display for DemoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(m) | Self::Refused(m) | Self::Git(m) | Self::Io(m) | Self::Backend(m) => {
                f.write_str(m)
            }
            Self::Interrupted => f.write_str("interrupted; the demo cleaned up what it made"),
        }
    }
}

impl std::error::Error for DemoError {}

/// What to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub source: PathBuf,
    pub worktrees: usize,
    /// Leave the worktrees (and their images) for inspection.
    pub keep: bool,
    /// Copy `HEAD` even when tracked files have uncommitted changes.
    pub allow_dirty: bool,
    /// Do not make isolated images; measure physical extents instead.
    pub no_image: bool,
}

impl Options {
    pub fn new(source: impl Into<PathBuf>) -> Self {
        Self {
            source: source.into(),
            worktrees: DEFAULT_WORKTREES,
            keep: false,
            allow_dirty: false,
            no_image: false,
        }
    }
}

/// Free space the run needs, in bytes, and the capacity of each image in MiB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpacePlan {
    pub required_bytes: u64,
    pub image_mib: u64,
}

/// Worst case for one arm is a full copy plus N full checkouts: the plain arm
/// always, and the clone arm too when a request is delegated to plain Git (a
/// submodule, say). Without `--keep` the arms run one after the other and the
/// first is removed first, so the need is one arm. With `--keep` both stay, so
/// the need is two arms. The result is never below twice the repository size.
pub fn plan_space(repo_bytes: u64, tracked_bytes: u64, worktrees: usize, keep: bool) -> SpacePlan {
    let n = worktrees as u64;
    let plain_arm = repo_bytes.saturating_add(n.saturating_mul(tracked_bytes));
    let with_margin = plain_arm
        .saturating_add(plain_arm / 10)
        .saturating_add(64 * MIB);
    let need = if keep {
        with_margin.saturating_mul(2)
    } else {
        with_margin
    };
    SpacePlan {
        required_bytes: need.max(repo_bytes.saturating_mul(2)),
        image_mib: (plain_arm.saturating_add(plain_arm / 2) / MIB).saturating_add(256),
    }
}

fn check_stop(stop: &AtomicBool) -> Result<(), DemoError> {
    if stop.load(Ordering::SeqCst) {
        Err(DemoError::Interrupted)
    } else {
        Ok(())
    }
}

/// Runs the demo. `stop` is polled between steps; setting it makes the run
/// clean up and return [`DemoError::Interrupted`].
pub fn run(opts: &Options, stop: &AtomicBool) -> Result<Report, DemoError> {
    if opts.worktrees == 0 || opts.worktrees > MAX_WORKTREES {
        return Err(DemoError::Usage(format!(
            "--worktrees must be between 1 and {MAX_WORKTREES}"
        )));
    }
    let home = ScratchDir::new("demo-home").map_err(|e| DemoError::Io(e.to_string()))?;
    let git = PlainGit::new(home.path());
    let src = source::inspect(&git, &opts.source, opts.allow_dirty)?;
    check_stop(stop)?;

    let plan = plan_space(
        src.repo_bytes(),
        src.tracked_alloc_bytes,
        opts.worktrees,
        opts.keep,
    );
    let free = volume_free_bytes(&std::env::temp_dir())
        .map_err(|e| DemoError::Io(format!("cannot read free space: {e}")))?;
    if free < plan.required_bytes {
        return Err(DemoError::Refused(format!(
            "not enough free space: {} free, {} needed for {} worktrees of a {} repository \
             (at least twice the repository size). Use fewer worktrees or free some space",
            report::bytes(free),
            report::bytes(plan.required_bytes),
            opts.worktrees,
            report::bytes(src.repo_bytes()),
        )));
    }

    let mut notes = Vec::new();
    if src.dirty_allowed {
        notes.push(
            "tracked files in the source have uncommitted changes; the demo used the last commit (HEAD) only"
                .to_string(),
        );
    }

    let (plain_arena, plain_note) = Arena::create(plan.image_mib, opts.no_image)?;
    notes.extend(plain_note);
    let plain = arm::run_arm(
        ArmKind::Plain,
        &git,
        &src,
        opts.worktrees,
        &plain_arena,
        stop,
    )?;
    // Without --keep the first image goes before the second is made, so the
    // peak need is one arm.
    let mut kept = Vec::new();
    let plain_arena = if opts.keep {
        Some(plain_arena)
    } else {
        drop(plain_arena);
        None
    };
    check_stop(stop)?;

    let (clone_arena, clone_note) = Arena::create(plan.image_mib, opts.no_image)?;
    notes.extend(clone_note);
    let clone = arm::run_arm(
        ArmKind::Clone,
        &git,
        &src,
        opts.worktrees,
        &clone_arena,
        stop,
    )?;

    let parity = parity(&plain.snaps, &clone.snaps);
    let report = Report {
        source: SourceSummary {
            tracked_files: src.tracked_files,
            tracked_alloc_bytes: src.tracked_alloc_bytes,
            git_alloc_bytes: src.git_alloc_bytes,
        },
        worktrees: opts.worktrees,
        host_load_1m: host_load(),
        plain: ArmSummary::from_result(&plain),
        clone: ArmSummary::from_result(&clone),
        parity,
        notes,
        kept: Vec::new(),
    };
    let mut report = report;
    if opts.keep {
        if let Some(a) = plain_arena {
            kept.push(KeptArm {
                arm: "plain Git".to_string(),
                root: a.keep(),
            });
        }
        kept.push(KeptArm {
            arm: "Tadpole".to_string(),
            root: clone_arena.keep(),
        });
        report.kept = kept;
    }
    Ok(report)
}

/// Compares worktree `i` of each arm. Allocation differs by design and is the
/// point of the demo, so it is the one field not compared.
fn parity(plain: &[Snapshot], clone: &[Snapshot]) -> Vec<ParityRow> {
    plain
        .iter()
        .zip(clone)
        .enumerate()
        .map(|(i, (p, c))| {
            let differs: Vec<String> = p
                .changed_fields(c)
                .into_iter()
                .filter(|f| *f != "allocation")
                .map(str::to_string)
                .collect();
            ParityRow {
                index: i + 1,
                differs,
                status_clean: p.status.is_empty() && c.status.is_empty(),
                files: p.bytes.len(),
            }
        })
        .collect()
}

/// 1-minute load average, if the host reports it.
fn host_load() -> Option<f64> {
    let mut avg = [0f64; 1];
    // SAFETY: `avg` has room for the one sample requested.
    let n = unsafe { libc::getloadavg(avg.as_mut_ptr(), 1) };
    (n == 1).then_some(avg[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_plan_is_at_least_twice_the_repository() {
        let p = plan_space(100 * MIB, 40 * MIB, 1, false);
        assert!(p.required_bytes >= 200 * MIB);
    }

    #[test]
    fn space_plan_grows_with_worktrees_and_keep() {
        let few = plan_space(100 * MIB, 40 * MIB, 2, false);
        let many = plan_space(100 * MIB, 40 * MIB, 20, false);
        let kept = plan_space(100 * MIB, 40 * MIB, 20, true);
        assert!(many.required_bytes > few.required_bytes);
        assert!(kept.required_bytes > many.required_bytes);
        assert!(many.image_mib > few.image_mib);
    }

    #[test]
    fn keep_budgets_the_second_arm_for_the_plain_git_worst_case() {
        // A delegated request falls back to plain Git, so with --keep the
        // second arm can need a full copy plus N full checkouts too.
        let (repo, tracked, n) = (100 * MIB, 40 * MIB, 6usize);
        let plain_arm = repo + n as u64 * tracked;
        let kept = plan_space(repo, tracked, n, true);
        assert!(
            kept.required_bytes >= 2 * plain_arm,
            "need {} for two plain arms of {}",
            kept.required_bytes,
            plain_arm
        );
    }

    #[test]
    fn worktree_count_is_bounded() {
        let stop = AtomicBool::new(false);
        for n in [0, MAX_WORKTREES + 1] {
            let mut o = Options::new("/nonexistent");
            o.worktrees = n;
            assert!(matches!(run(&o, &stop), Err(DemoError::Usage(_))));
        }
    }
}
