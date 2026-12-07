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
    /// Files in the checkout the demo materializes: the larger of the files
    /// present in the working tree and the blobs in `HEAD`'s tree.
    pub tracked_files: u64,
    /// Conservative size of that checkout: the larger of the allocation of the
    /// tracked files now present (`st_blocks * 512`, each inode once) and the
    /// allocation of every blob in `HEAD`'s tree (uncompressed size rounded up
    /// to a 4 KiB block). The copy is made from `HEAD`, so a sparse checkout or
    /// a deleted or truncated file (`--allow-dirty`) must not shrink it.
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
    // A partial clone may lack the blobs that sizing and copying need, and
    // asking Git for them would fetch from the promisor remote into the
    // source. Refuse before any command that reads objects (status, ls-files,
    // ls-tree).
    if is_partial_clone(git, &toplevel, &common_dir)? {
        return Err(refuse(
            "the repository is a partial clone (some objects are fetched on demand); \
             the demo would download into it, so it will not run on it. \
             Use a full clone"
                .into(),
        ));
    }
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
    let tree = git.run_bytes(&toplevel, &["ls-tree", "-r", "-l", "-z", "HEAD"])?;
    let (head_files, head_alloc) = head_checkout_size(&tree).ok_or_else(|| {
        refuse("could not read the size of every file in HEAD; the demo will not guess".into())
    })?;
    Ok(Source {
        toplevel,
        git_alloc_bytes: dir_alloc(&common_dir),
        common_dir,
        head,
        tracked_files: files.max(head_files),
        tracked_alloc_bytes: alloc.max(head_alloc),
        dirty_allowed: dirty,
    })
}

/// True when the repository has a promisor remote: `extensions.partialclone`,
/// a `remote.<name>.promisor=true`, or a `.promisor` pack file. Reads only
/// configuration and a directory listing, never an object.
fn is_partial_clone(git: &PlainGit, toplevel: &Path, common_dir: &Path) -> Result<bool, DemoError> {
    let cfg = git.run(toplevel, &["config", "--list", "--local"])?;
    let by_config = cfg.lines().any(|l| {
        let l = l.trim().to_ascii_lowercase();
        l.starts_with("extensions.partialclone=")
            || l.starts_with("extensions.partialclonefilter=")
            || (l.starts_with("remote.") && l.ends_with(".promisor=true"))
    });
    let by_pack = std::fs::read_dir(common_dir.join("objects").join("pack"))
        .map(|rd| {
            rd.flatten()
                .any(|e| e.file_name().to_string_lossy().ends_with(".promisor"))
        })
        .unwrap_or(false);
    Ok(by_config || by_pack)
}

/// Allocation unit assumed for a file of `HEAD`'s tree (APFS block).
const BLOCK: u64 = 4096;

/// `(files, bytes)` of the checkout described by `git ls-tree -r -l -z`
/// output: every blob counted at its uncompressed size rounded up to a block
/// (an empty blob takes none). Submodule entries (no blob size) are skipped.
/// A blob whose size is missing or unreadable (Git prints `-` for an object it
/// does not have) makes the whole answer `None`: the estimate fails closed
/// rather than under-count. Compression on disk can only make the real
/// allocation smaller, so a result is an upper bound.
pub fn head_checkout_size(ls_tree: &[u8]) -> Option<(u64, u64)> {
    let (mut files, mut bytes) = (0u64, 0u64);
    for rec in ls_tree.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let tab = rec.iter().position(|b| *b == b'\t')?;
        let meta = String::from_utf8_lossy(&rec[..tab]);
        let mut f = meta.split_whitespace();
        let (_mode, kind, _oid, size) = (f.next(), f.next(), f.next(), f.next());
        if kind != Some("blob") {
            continue;
        }
        let size = size.and_then(|s| s.parse::<u64>().ok())?;
        files += 1;
        bytes = bytes.saturating_add(size.div_ceil(BLOCK).saturating_mul(BLOCK));
    }
    Some((files, bytes))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head_size_rounds_blobs_up_and_skips_submodules() {
        let out = b"100644 blob aaaa       1\ta.txt\0\
                    100755 blob bbbb    4096\tdir/b.sh\0\
                    100644 blob cccc    4097\tc\0\
                    100644 blob dddd       0\tempty\0\
                    160000 commit eeee       -\tsub\0\
                    120000 blob ffff      11\tlink\0";
        let (files, bytes) = head_checkout_size(out).unwrap();
        assert_eq!(files, 5);
        // a.txt, b.sh, c (two blocks), link; the empty blob takes none.
        assert_eq!(bytes, 4096 + 4096 + 8192 + 4096);
    }

    #[test]
    fn head_size_fails_closed_on_a_missing_or_unparsable_size() {
        assert_eq!(head_checkout_size(b""), Some((0, 0)));
        // Git prints `-` for a blob it does not have; a record with no tab or a
        // non-numeric size is not skipped, the whole answer is withheld.
        assert_eq!(
            head_checkout_size(b"100644 blob aaaa       -\tgone\0"),
            None
        );
        assert_eq!(head_checkout_size(b"no tab here\0"), None);
        assert_eq!(head_checkout_size(b"100644 blob x notanumber\tp\0"), None);
        let ok_then_bad = b"100644 blob a 5\tp\x00100644 blob b -\tq\x00";
        assert_eq!(head_checkout_size(ok_then_bad), None);
    }
}
