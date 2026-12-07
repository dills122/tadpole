//! One arm of the comparison: a fresh arena, a copy of the repository, N
//! worktrees, a measurement and a snapshot of every worktree.
//!
//! The adapter to the storage backend is [`create_clone`]: it is the only place
//! that knows how a clone creation is requested and how a delegation is read.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use treepool_conformance::clone_arm::{AddResult, CloneArm};
use treepool_conformance::fixtures::ScratchDir;
use treepool_conformance::oracle::{self, Snapshot};
use treepool_conformance::physical::{self, IsolatedVolume};
use treepool_core::clone::backend::CreateOptions;
use treepool_core::types::{CommitId, CreateRequest, RepoId, Target};

use crate::gitcmd::PlainGit;
use crate::source::Source;
use crate::{check_stop, DemoError};

/// Which way worktrees are made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmKind {
    /// `git worktree add`.
    Plain,
    /// The clone backend, with plain Git as the fallback.
    Clone,
}

/// How a worktree came to exist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Via {
    /// Made by the clone backend.
    Clone,
    /// Made by `git worktree add` (the plain arm, or a delegation, with the
    /// reason as the backend prints it).
    PlainGit(Option<String>),
}

/// What the physical-disk figure is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Measure {
    /// Free-space delta of an isolated APFS image, after a flush.
    FreeSpace,
    /// Physical extents (`F_LOG2PHYS_EXT`) of the new worktrees; a lower bound
    /// when some files could not be mapped.
    Extents,
}

/// Where an arm runs and what removes it.
pub enum Arena {
    Image(IsolatedVolume),
    Scratch(ScratchDir),
}

impl Arena {
    /// An isolated image of `image_mib`, or a scratch directory when
    /// `no_image` is set or `hdiutil` cannot make one. The note says why.
    pub fn create(image_mib: u64, no_image: bool) -> Result<(Arena, Option<String>), DemoError> {
        if !no_image {
            match IsolatedVolume::create(image_mib) {
                Ok(v) => return Ok((Arena::Image(v), None)),
                Err(e) => {
                    let s =
                        ScratchDir::new("demo-arena").map_err(|e| DemoError::Io(e.to_string()))?;
                    return Ok((
                        Arena::Scratch(s),
                        Some(format!(
                            "could not make an isolated disk image ({e}); \
                             disk use was measured from physical extents instead"
                        )),
                    ));
                }
            }
        }
        let s = ScratchDir::new("demo-arena").map_err(|e| DemoError::Io(e.to_string()))?;
        Ok((Arena::Scratch(s), None))
    }

    pub fn root(&self) -> &Path {
        match self {
            Arena::Image(v) => v.mount_path(),
            Arena::Scratch(s) => s.path(),
        }
    }

    /// Gives up cleanup (for `--keep`) and returns the root.
    pub fn keep(self) -> PathBuf {
        let root = self.root().to_path_buf();
        std::mem::forget(self);
        root
    }
}

/// Everything one arm produced.
pub struct ArmResult {
    pub kind: ArmKind,
    pub create_ms: Vec<f64>,
    pub via: Vec<Via>,
    /// Physical bytes the N worktrees (and their Git bookkeeping) added.
    /// `None` when it could not be measured.
    pub used_bytes: Option<u64>,
    pub measure: Measure,
    /// Files whose extents could not be mapped (`Extents` only).
    pub unmeasurable_files: usize,
    pub snaps: Vec<Snapshot>,
}

/// Runs one arm in `arena`.
pub fn run_arm(
    kind: ArmKind,
    git: &PlainGit,
    src: &Source,
    n: usize,
    arena: &Arena,
    stop: &AtomicBool,
) -> Result<ArmResult, DemoError> {
    let root = arena.root();
    let copy = root.join("repo");
    git.run(
        root,
        &[
            "clone",
            "--quiet",
            "--no-hardlinks",
            &src.toplevel.to_string_lossy(),
            "repo",
        ],
    )?;
    // The copy must be at the source's HEAD even when the source is on a
    // detached HEAD or a branch the clone did not pick.
    if git.run(&copy, &["rev-parse", "HEAD"])?.trim() != src.head {
        git.run(&copy, &["checkout", "--quiet", "--detach", &src.head])?;
    }
    check_stop(stop)?;

    let (measure, baseline) = match arena {
        Arena::Image(v) => (
            Measure::FreeSpace,
            Baseline::Free(v.free_bytes().map_err(|e| DemoError::Io(e.to_string()))?),
        ),
        Arena::Scratch(_) => (
            Measure::Extents,
            Baseline::Extents(
                physical::cohort(&[&copy])
                    .map(|c| c.distinct_bytes)
                    .map_err(|e| DemoError::Io(format!("physical measure: {e:?}")))?,
            ),
        ),
    };

    let clone_arm = (kind == ArmKind::Clone).then(CloneArm::new);
    let mut create_ms = Vec::with_capacity(n);
    let mut via = Vec::with_capacity(n);
    let mut paths = Vec::with_capacity(n);
    for i in 1..=n {
        check_stop(stop)?;
        let path = root.join(format!("wt-{i}"));
        let branch = format!("demo-{i}");
        let started = Instant::now();
        let how = match &clone_arm {
            Some(arm) => match create_clone(arm, &copy, &path, &branch, &src.head)? {
                None => Via::Clone,
                Some(reason) => {
                    plain_add(git, &copy, &path, &branch, &src.head)?;
                    Via::PlainGit(Some(reason))
                }
            },
            None => {
                plain_add(git, &copy, &path, &branch, &src.head)?;
                Via::PlainGit(None)
            }
        };
        create_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        via.push(how);
        paths.push(path);
    }

    let (used_bytes, unmeasurable_files) = match (arena, baseline) {
        (Arena::Image(v), Baseline::Free(before)) => {
            let after = v.free_bytes().map_err(|e| DemoError::Io(e.to_string()))?;
            (Some(before.saturating_sub(after)), 0)
        }
        (_, Baseline::Extents(before)) => {
            let mut roots: Vec<&Path> = vec![copy.as_path()];
            roots.extend(paths.iter().map(PathBuf::as_path));
            match physical::cohort(&roots) {
                Ok(c) => (
                    Some(c.distinct_bytes.saturating_sub(before)),
                    c.unmeasurable.len(),
                ),
                Err(_) => (None, 0),
            }
        }
        (_, Baseline::Free(_)) => (None, 0),
    };

    let mut snaps = Vec::with_capacity(n);
    for p in &paths {
        check_stop(stop)?;
        snaps.push(oracle::snapshot(p).map_err(|e| DemoError::Io(format!("oracle: {e}")))?);
    }
    Ok(ArmResult {
        kind,
        create_ms,
        via,
        used_bytes,
        measure,
        unmeasurable_files,
        snaps,
    })
}

enum Baseline {
    Free(u64),
    Extents(u64),
}

fn plain_add(
    git: &PlainGit,
    repo: &Path,
    path: &Path,
    branch: &str,
    head: &str,
) -> Result<(), DemoError> {
    git.run(
        repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            branch,
            &path.to_string_lossy(),
            head,
        ],
    )
    .map(drop)
}

/// The adapter to the storage backend. `Ok(None)` means the clone backend made
/// the worktree; `Ok(Some(reason))` means it delegated (nothing was created)
/// and the caller must run plain Git; a refusal is an error.
fn create_clone(
    arm: &CloneArm,
    repo: &Path,
    path: &Path,
    branch: &str,
    head: &str,
) -> Result<Option<String>, DemoError> {
    let req = CreateRequest {
        repo: RepoId::new(repo.to_string_lossy()),
        worktree_path: path.to_path_buf(),
        target: Target::NewBranch {
            name: branch.to_string(),
            at: CommitId::new(head),
        },
    };
    match arm.add(&req, &CreateOptions::default()) {
        AddResult::Created(_) => Ok(None),
        AddResult::Delegated(cause) => Ok(Some(cause.to_string())),
        AddResult::Refused(e) => Err(DemoError::Backend(format!(
            "the clone backend refused to create {branch}: {e}"
        ))),
    }
}
