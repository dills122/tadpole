//! Fixture generator (backlog item 0.4).
//!
//! Builds disposable, secret-free Git repositories with the Git CLI. Output is
//! deterministic by seed: file bytes come from a seeded generator, and the
//! author, committer, dates and branch name are fixed, so the same seed gives
//! the same tree and commit ids wherever it is built.
//!
//! Layout inside the directory handed to [`Fixture::build`]:
//!
//! - `repo/`: the fixture repository (`Fixture::root`)
//! - `home/`: temporary HOME for the Git subprocesses (global and system
//!   config disabled)
//! - `sub-origin/`: the dependency repository, `Submodule` only
//!
//! Run fixtures only in disposable temp directories (docs/spikes/README.md);
//! [`ScratchDir`] makes one.

mod git;
mod kinds;
mod rng;
mod scratch;

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use git::Git;
pub use git::{dated_git, pinned_git};
pub use scratch::ScratchDir;

/// Seed used by [`Fixture::build`].
pub const DEFAULT_SEED: u64 = 0x7472_6565_706f_6f6c;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FixtureKind {
    /// 2,000 small text files, an executable and a symlink.
    SmallFiles,
    /// 20 incompressible 8 MiB binaries.
    LargeAssets,
    /// A dependency-free Rust crate with a real build and a known output.
    BuildHeavy,
    /// Long history with renames and deletes, release and side branches, a merge.
    MultiRevision,
    /// `eol`, `filter`, `ident` and `export-subst` attributes. Must fall back to plain Git.
    Transforming,
    /// A superproject with one submodule. Must fall back to plain Git.
    Submodule,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scale {
    /// Sizes that match the research spikes.
    Standard,
    /// Same shapes at a size that keeps unit tests fast.
    Tiny,
}

impl Scale {
    /// What a trace or spec file means when it names no scale. Not the
    /// [`FixtureOptions`] default: trace files have always started tiny.
    pub fn trace_default() -> Scale {
        Scale::Tiny
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FixtureOptions {
    pub seed: u64,
    pub scale: Scale,
}

impl Default for FixtureOptions {
    fn default() -> Self {
        Self {
            seed: DEFAULT_SEED,
            scale: Scale::Standard,
        }
    }
}

#[derive(Debug)]
pub enum FixtureError {
    Io(String, std::io::Error),
    Git {
        args: String,
        status: String,
        stderr: String,
    },
    /// The target directory exists and holds something already.
    NotEmpty(PathBuf),
}

impl fmt::Display for FixtureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(what, e) => write!(f, "{what}: {e}"),
            Self::Git {
                args,
                status,
                stderr,
            } => {
                write!(f, "git {args} failed ({status}): {stderr}")
            }
            Self::NotEmpty(p) => write!(f, "fixture directory {} is not empty", p.display()),
        }
    }
}

impl std::error::Error for FixtureError {}

/// A built fixture repository.
pub struct Fixture {
    pub kind: FixtureKind,
    pub seed: u64,
    pub scale: Scale,
    /// The repository working tree (`<dir>/repo`).
    pub root: PathBuf,
    /// Commit id of `main`.
    pub head: String,
    /// Tree id of `main`'s commit. Equal across builds of the same kind and seed.
    pub tree: String,
    /// Extra named commits (`MultiRevision`: `release/1`, `topic/side`).
    pub branches: BTreeMap<String, String>,
    /// What running the built program must print (`BuildHeavy` only).
    pub expected_output: Option<String>,
    git: Git,
    advanced: u64,
}

impl Fixture {
    /// Builds a standard-scale fixture with [`DEFAULT_SEED`].
    ///
    /// Panics if Git fails or `dir` is not empty; use [`Fixture::try_build`] to
    /// handle errors.
    pub fn build(kind: FixtureKind, dir: &Path) -> Fixture {
        Self::try_build(kind, dir, FixtureOptions::default())
            .unwrap_or_else(|e| panic!("fixture {kind:?} failed: {e}"))
    }

    /// Builds into `dir`, which must be absent or empty, and writes nothing
    /// outside it.
    pub fn try_build(
        kind: FixtureKind,
        dir: &Path,
        opts: FixtureOptions,
    ) -> Result<Fixture, FixtureError> {
        let io = |what: &str| {
            let what = what.to_string();
            move |e| FixtureError::Io(what, e)
        };
        std::fs::create_dir_all(dir).map_err(io("create fixture dir"))?;
        let occupied = std::fs::read_dir(dir)
            .map_err(io("read fixture dir"))?
            .next()
            .is_some();
        if occupied {
            return Err(FixtureError::NotEmpty(dir.to_path_buf()));
        }
        let home = dir.join("home");
        std::fs::create_dir_all(&home).map_err(io("create home"))?;
        let repo = dir.join("repo");
        let git = Git::new(&home, 0);
        git.init(&repo)?;
        git.run(&repo, &["config", "core.autocrlf", "false"])?;

        let ctx = kinds::Ctx {
            git: &git,
            repo: &repo,
            dir,
            seed: opts.seed,
            scale: opts.scale,
        };
        let extras = match kind {
            FixtureKind::SmallFiles => kinds::small_files(&ctx)?,
            FixtureKind::LargeAssets => kinds::large_assets(&ctx)?,
            FixtureKind::BuildHeavy => kinds::build_heavy(&ctx)?,
            FixtureKind::MultiRevision => kinds::multi_revision(&ctx)?,
            FixtureKind::Transforming => kinds::transforming(&ctx)?,
            FixtureKind::Submodule => kinds::submodule(&ctx)?,
        };
        let mut f = Fixture {
            kind,
            seed: opts.seed,
            scale: opts.scale,
            root: repo,
            head: String::new(),
            tree: String::new(),
            branches: extras.branches,
            expected_output: extras.expected_output,
            git,
            advanced: 0,
        };
        f.refresh()?;
        Ok(f)
    }

    /// Runs `git <args>` in the repository with the fixture's isolated
    /// environment (no user or system config).
    pub fn git(&self, args: &[&str]) -> Result<String, FixtureError> {
        self.git.run(&self.root, args)
    }

    /// Adds `commits` deterministic commits to `main`, which must be checked out
    /// in `root`. Models a moving main for scenarios that create worktrees first.
    pub fn advance_main(&mut self, commits: usize) -> Result<(), FixtureError> {
        let ctx = kinds::Ctx {
            git: &self.git,
            repo: &self.root,
            dir: self.root.parent().unwrap_or(&self.root),
            seed: self.seed,
            scale: self.scale,
        };
        for _ in 0..commits {
            self.advanced += 1;
            let n = self.advanced;
            kinds::advance_step(&ctx, n)?;
        }
        self.refresh()
    }

    fn refresh(&mut self) -> Result<(), FixtureError> {
        self.head = self.git.run(&self.root, &["rev-parse", "main"])?;
        self.tree = self.git.run(&self.root, &["rev-parse", "main^{tree}"])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
