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
    Image(ImageArena),
    Scratch(ScratchDir),
}

/// An [`IsolatedVolume`] plus a backstop for its cleanup. The volume detaches
/// and deletes itself on drop, but a detach that reports failure after the
/// image is already gone (`hdiutil detach failed - No such file or directory`,
/// seen on CI) leaves its directory behind. After the volume's own drop this
/// removes that directory if, and only if, nothing is mounted there.
pub struct ImageArena {
    vol: Option<IsolatedVolume>,
    mount: PathBuf,
}

impl ImageArena {
    fn new(vol: IsolatedVolume) -> Self {
        Self {
            mount: vol.mount_path().to_path_buf(),
            vol: Some(vol),
        }
    }

    /// Exact free bytes on the image.
    pub fn free_bytes(&self) -> std::io::Result<u64> {
        match &self.vol {
            Some(v) => v.free_bytes(),
            None => Err(std::io::Error::other("volume already released")),
        }
    }
}

impl Drop for ImageArena {
    fn drop(&mut self) {
        drop(self.vol.take());
        if let Some(dir) = self.mount.parent() {
            remove_dir_if_unmounted(&self.mount, dir);
        }
    }
}

/// Removes the leftover directory `dir` of an isolated image whose mount point
/// is `mount` (`<dir>/mnt`), but only when `dir` is named like one of ours and
/// no volume is mounted at `mount` and its image is not attached as a device. A mounted
/// volume is never touched. Returns
/// whether `dir` was removed.
pub fn remove_dir_if_unmounted(mount: &Path, dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let ours = dir
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("treepool-volume-"))
        && mount == dir.join("mnt");
    if !ours || !dir.exists() {
        return false;
    }
    let mounted = match (std::fs::metadata(mount), std::fs::metadata(dir)) {
        // A different device under the mount point than under its parent.
        (Ok(m), Ok(d)) => m.dev() != d.dev(),
        // Missing mount point: nothing is mounted there.
        (Err(e), _) if e.kind() == std::io::ErrorKind::NotFound => false,
        // Anything unreadable: do not guess.
        _ => true,
    };
    if mounted {
        return false;
    }
    // Unmounted is not detached: an image whose volume was unmounted can still be attached
    // as a device, and deleting its backing file then strands the device. An unreadable
    // `hdiutil info` is not a confirmation either.
    let image = dir.join("vol.sparseimage");
    if image.exists() && !matches!(physical::image_attached(&image), Ok(false)) {
        return false;
    }
    std::fs::remove_dir_all(dir).is_ok()
}

impl Arena {
    /// An isolated image of `image_mib`, or a scratch directory when
    /// `no_image` is set or `hdiutil` cannot make one. The note says why.
    pub fn create(image_mib: u64, no_image: bool) -> Result<(Arena, Option<String>), DemoError> {
        if !no_image {
            match IsolatedVolume::create(image_mib) {
                Ok(v) => return Ok((Arena::Image(ImageArena::new(v)), None)),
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
            Arena::Image(v) => &v.mount,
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

    // Names absent from the copy. Both arms clone the same source, so they
    // see the same branches and get the same names.
    let existing: std::collections::HashSet<String> = git
        .run(
            &copy,
            &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
        )?
        .lines()
        .map(str::to_string)
        .collect();
    let branches = pick_branch_names(&existing, n);

    let clone_arm = (kind == ArmKind::Clone).then(CloneArm::new);
    let mut create_ms = Vec::with_capacity(n);
    let mut via = Vec::with_capacity(n);
    let mut paths = Vec::with_capacity(n);
    for i in 1..=n {
        check_stop(stop)?;
        let path = root.join(format!("wt-{i}"));
        let branch = branches[i - 1].as_str();
        let started = Instant::now();
        let how = match &clone_arm {
            Some(arm) => match create_clone(arm, &copy, &path, branch, &src.head)? {
                None => Via::Clone,
                Some(reason) => {
                    plain_add(git, &copy, &path, branch, &src.head)?;
                    Via::PlainGit(Some(reason))
                }
            },
            None => {
                plain_add(git, &copy, &path, branch, &src.head)?;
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

/// `n` branch names for the demo worktrees that cannot collide with `existing`
/// local branches: no name equal to one, and none that is a directory of one
/// (`demo-2/x` blocks `demo-2`). Starts at `demo-1..demo-n` and, on any
/// collision, moves to `demo-run1-1..`, `demo-run2-1..`. Deterministic.
pub fn pick_branch_names(existing: &std::collections::HashSet<String>, n: usize) -> Vec<String> {
    let clashes = |name: &str| {
        existing
            .iter()
            .any(|e| e == name || e.strip_prefix(name).is_some_and(|r| r.starts_with('/')))
    };
    for attempt in 0.. {
        let prefix = if attempt == 0 {
            "demo-".to_string()
        } else {
            format!("demo-run{attempt}-")
        };
        let names: Vec<String> = (1..=n).map(|i| format!("{prefix}{i}")).collect();
        if !names.iter().any(|x| clashes(x)) {
            return names;
        }
    }
    unreachable!("an unbounded range always ends in a free prefix")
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

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> std::collections::HashSet<String> {
        names.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn branch_names_default_to_demo_n() {
        assert_eq!(
            pick_branch_names(&set(&["main"]), 3),
            ["demo-1", "demo-2", "demo-3"]
        );
    }

    #[test]
    fn branch_names_avoid_existing_branches_and_ref_conflicts() {
        // An existing branch with a requested name, and one that would make
        // the name a directory conflict (`demo-2/x` blocks `demo-2`).
        for existing in [&["demo-1"][..], &["demo-2/x"][..], &["main", "demo-3"][..]] {
            let names = pick_branch_names(&set(existing), 3);
            assert_eq!(names.len(), 3);
            for n in &names {
                assert!(
                    !existing
                        .iter()
                        .any(|e| e == n || e.starts_with(&format!("{n}/"))),
                    "{n} collides with {existing:?}"
                );
            }
        }
    }

    #[test]
    fn branch_names_are_deterministic_so_both_arms_agree() {
        let e = set(&["demo-1", "demo-run1-2"]);
        assert_eq!(pick_branch_names(&e, 4), pick_branch_names(&e, 4));
    }
}
