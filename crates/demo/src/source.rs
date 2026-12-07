//! Checks on the source repository, all read-only.
//!
//! The demo never changes the source. It reads it with Git (no optional
//! locks) and with `lstat`, and refuses states that would make the copy a
//! surprise: not a repository, bare, shallow, no commit yet, an operation in
//! progress, or uncommitted changes to tracked files (unless the caller said
//! `--allow-dirty`, in which case the copy is of `HEAD` and says so).

use std::collections::HashSet;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::gitcmd::PlainGit;
use crate::DemoError;

/// Facts about a source repository that passed [`inspect`].
#[derive(Debug, Clone)]
pub struct Source {
    /// Top level of the working tree (canonical).
    pub toplevel: PathBuf,
    /// The Git common directory (canonical).
    pub common_dir: PathBuf,
    /// `HEAD` as a full commit id.
    pub head: String,
    /// Tracked files at `HEAD` that exist in the working tree.
    pub tracked_files: u64,
    /// Bytes allocated to those files (`st_blocks * 512`, each inode once).
    pub tracked_alloc_bytes: u64,
    /// Bytes allocated to the Git common directory.
    pub git_alloc_bytes: u64,
    /// Uncommitted changes to tracked files were present and allowed.
    pub dirty_allowed: bool,
}

impl Source {
    /// What a copy of this repository costs: object store plus checkout.
    pub fn repo_bytes(&self) -> u64 {
        self.git_alloc_bytes
            .saturating_add(self.tracked_alloc_bytes)
    }
}

/// Files inside the Git directory that mean an operation is in progress.
const IN_PROGRESS: [&str; 7] = [
    "MERGE_HEAD",
    "rebase-merge",
    "rebase-apply",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "BISECT_LOG",
    "index.lock",
];

/// Validates `path` as a source repository. Writes nothing.
pub fn inspect(git: &PlainGit, path: &Path, allow_dirty: bool) -> Result<Source, DemoError> {
    let refuse = |why: String| DemoError::Refused(why);
    let meta = std::fs::metadata(path)
        .map_err(|e| refuse(format!("cannot read {}: {e}", path.display())))?;
    if !meta.is_dir() {
        return Err(refuse(format!("{} is not a directory", path.display())));
    }
    let top = git
        .run(path, &["rev-parse", "--show-toplevel"])
        .map_err(|_| refuse(format!("{} is not a Git repository", path.display())))?;
    let toplevel = std::fs::canonicalize(top.trim())
        .map_err(|e| refuse(format!("cannot resolve the repository top level: {e}")))?;
    if git
        .run(&toplevel, &["rev-parse", "--is-bare-repository"])?
        .trim()
        == "true"
    {
        return Err(refuse("a bare repository has no checkout to copy".into()));
    }
    if git
        .run(&toplevel, &["rev-parse", "--is-shallow-repository"])?
        .trim()
        == "true"
    {
        return Err(refuse(
            "a shallow repository is not supported by the demo".into(),
        ));
    }
    let head = git
        .run(&toplevel, &["rev-parse", "--verify", "HEAD^{commit}"])
        .map_err(|_| refuse("the repository has no commit yet".into()))?
        .trim()
        .to_string();
    let git_dir = abs(
        &toplevel,
        git.run(&toplevel, &["rev-parse", "--git-dir"])?.trim(),
    );
    let common_dir = std::fs::canonicalize(abs(
        &toplevel,
        git.run(&toplevel, &["rev-parse", "--git-common-dir"])?
            .trim(),
    ))
    .map_err(|e| refuse(format!("cannot resolve the Git directory: {e}")))?;
    for name in IN_PROGRESS {
        if git_dir.join(name).exists() || common_dir.join(name).exists() {
            return Err(refuse(format!(
                "the repository has an operation in progress ({name}); finish or abort it first"
            )));
        }
    }
    let changes = git.run(
        &toplevel,
        &["status", "--porcelain=v1", "--untracked-files=no"],
    )?;
    let dirty = !changes.trim().is_empty();
    if dirty && !allow_dirty {
        return Err(refuse(
            "tracked files have uncommitted changes. The demo copies the last commit only; \
             commit or stash them, or pass --allow-dirty to copy HEAD anyway"
                .into(),
        ));
    }

    let listed = git.run_bytes(&toplevel, &["ls-files", "-z"])?;
    let mut seen = HashSet::new();
    let (mut files, mut alloc) = (0u64, 0u64);
    for rel in listed.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let p = toplevel.join(std::ffi::OsStr::from_bytes(rel));
        if let Ok(m) = std::fs::symlink_metadata(&p) {
            if m.is_file() && seen.insert((m.dev(), m.ino())) {
                files += 1;
                alloc = alloc.saturating_add(m.blocks().saturating_mul(512));
            }
        }
    }
    Ok(Source {
        toplevel,
        git_alloc_bytes: dir_alloc(&common_dir),
        common_dir,
        head,
        tracked_files: files,
        tracked_alloc_bytes: alloc,
        dirty_allowed: dirty,
    })
}

fn abs(base: &Path, p: &str) -> PathBuf {
    let p = Path::new(p);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    }
}

/// Bytes allocated to regular files under `dir`, each inode once. Does not
/// follow symlinks. Unreadable entries count as zero.
pub fn dir_alloc(dir: &Path) -> u64 {
    let mut seen = HashSet::new();
    let mut total = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for entry in rd.flatten() {
            let Ok(m) = std::fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if m.is_dir() {
                stack.push(entry.path());
            } else if m.is_file() && seen.insert((m.dev(), m.ino())) {
                total = total.saturating_add(m.blocks().saturating_mul(512));
            }
        }
    }
    total
}
