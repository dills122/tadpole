//! The private staging directory, from its creation to its removal: verified
//! clones go in, and what may be published moves out.
//!
//! # Order
//!
//! 1. **Stage.** Verified clones ([`clone_batch`]) of the clone set from the
//!    ranked source checkouts (same volume, HEAD at the target commit first) go
//!    into private staging next to the worktree. Every file is checked against
//!    its expected blob, so a mutable or edited source only costs sharing.
//! 2. **Discard first.** What must not be published leaves staging before
//!    anything moves, so a directory can be moved whole. If a removal fails,
//!    directories are no longer moved whole.
//! 3. **Publish** the staged trees and files into the worktree by moving them
//!    with `renameatx_np(RENAME_EXCL)`, which fails instead of replacing a name
//!    that already exists. Nothing existing is overwritten.
//! 4. Staging is removed before `publish` is journaled `Done`.
//!
//! # Collisions
//!
//! Case-only and Unicode-normalization collisions inside the tree are found by
//! the volume itself (two spellings that resolve to one inode in staging).
//! Every path involved is withheld from publishing so Git writes them in its
//! own order, exactly as plain Git would. Any other anomaly while staging means
//! nothing is published and Git writes everything.
//!
//! # Limits
//!
//! Publishing walks the worktree by path, not by descriptor. The worktree is
//! unannounced until creation returns, but a hostile local process could race
//! it. The staging side is descriptor-relative (item 1.2).

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

use super::operation::{Cx, Fail};
use crate::clone::backend::disk::is_enospc;
use crate::clone::eligibility::{CloneEntry, FileMode};
use crate::clone::primitive::{
    clone_batch, verify_threads, BatchError, BlobExpect, CloneOpts, Dir, Oid,
};
use crate::clone::publish;

pub(super) struct Staged {
    files: Vec<PathBuf>,
    /// Cloned files that must not be published (withheld by a collision or by a
    /// bail-out). They are removed from staging before anything is moved.
    discard: Vec<PathBuf>,
    /// Directories staging created, parents before children.
    created_dirs: Vec<PathBuf>,
    /// Blob size of every file in the clone set, by path.
    pub(super) sizes: HashMap<PathBuf, u64>,
}

impl Cx<'_> {
    /// Verified clones into private staging. Returns what may be published.
    pub(super) fn stage(
        &self,
        wt: &Path,
        staging: &Path,
        clone_set: &[CloneEntry],
        sources: &[PathBuf],
    ) -> Result<Staged, Fail> {
        let io = |e: io::Error| Fail::Other(format!("staging: {}", e.kind()));
        match fs::DirBuilder::new().mode(0o700).create(staging) {
            Ok(()) => {}
            Err(e) => return Err(if is_enospc(&e) { Fail::NoSpace } else { io(e) }),
        }
        let sizes = self.blob_sizes(wt, clone_set)?;
        let dst = Dir::open(staging).map_err(io)?;
        let srcs: Vec<Dir> = sources.iter().filter_map(|s| Dir::open(s).ok()).collect();
        let wanted: Vec<(&Path, BlobExpect)> = clone_set
            .iter()
            .filter_map(|entry| {
                let (Some(oid), Some(size)) = (Oid::from_hex(&entry.blob), sizes.get(&entry.blob))
                else {
                    return None;
                };
                let expect = BlobExpect {
                    oid,
                    size: *size,
                    executable: entry.mode == FileMode::Executable,
                };
                Some((entry.path.as_path(), expect))
            })
            .collect();
        let mut withheld: HashSet<PathBuf> = HashSet::new();
        let mut bail = false;
        let batch = clone_batch(
            &srcs,
            &dst,
            &wanted,
            // Directories are made as Git makes them; staging itself is
            // private (0700) and is never published.
            &CloneOpts { dir_mode: 0o777 },
            verify_threads(),
            &mut || self.check(),
            &mut |path| {
                // The volume says this name is another spelling of one
                // already staged. Withhold both: Git writes them in its own
                // order, as plain Git would.
                withheld.insert(path.to_path_buf());
                match colliding_peer(staging, path) {
                    Some(peer) => {
                        withheld.insert(peer);
                    }
                    None => bail = true,
                }
            },
        )
        .map_err(|e| match e {
            BatchError::Stopped(fail) => fail,
            BatchError::NoSpace => Fail::NoSpace,
        })?;
        // Anything unexpected: publish nothing, let Git write the whole tree.
        let bail = bail || batch.refused;
        let (files, discard): (Vec<PathBuf>, Vec<PathBuf>) = batch
            .cloned
            .into_iter()
            .partition(|p| !bail && !p.ancestors().any(|a| withheld.contains(a)));
        let sizes = clone_set
            .iter()
            .filter_map(|e| sizes.get(&e.blob).map(|n| (e.path.clone(), *n)))
            .collect();
        Ok(Staged {
            files,
            discard,
            created_dirs: batch.created,
            sizes,
        })
    }

    fn blob_sizes(
        &self,
        wt: &Path,
        clone_set: &[CloneEntry],
    ) -> Result<HashMap<String, u64>, Fail> {
        let mut input = Vec::new();
        for e in clone_set {
            input.extend_from_slice(e.blob.as_bytes());
            input.push(b'\n');
        }
        let out = self.git(
            wt,
            &[OsStr::new("cat-file"), OsStr::new("--batch-check")],
            Some(&input),
        )?;
        let mut sizes = HashMap::new();
        for line in String::from_utf8_lossy(&out).lines() {
            let mut it = line.split(' ');
            if let (Some(oid), Some(_kind), Some(size)) = (it.next(), it.next(), it.next()) {
                if let Ok(n) = size.parse::<u64>() {
                    sizes.insert(oid.to_owned(), n);
                }
            }
        }
        Ok(sizes)
    }

    /// Moves staged files into the worktree, exclusively: an existing name is
    /// never overwritten.
    ///
    /// Staging holds exactly the verified files (everything else was removed
    /// first), so a directory that does not exist in the worktree is moved with
    /// **one** `renameatx_np(RENAME_EXCL)` and carries all its files with it.
    /// A name that does exist (an early editor's file or directory, or another
    /// spelling of one) is never replaced: a file is left for Git, which then
    /// refuses it and the creation fails visibly; a directory is entered and
    /// its entries are moved one by one under the same rule. Per-file hard
    /// links and the staging tree's unlink pass are gone.
    pub(super) fn publish(
        &self,
        wt: &Path,
        staging: &Path,
        staged: &Staged,
    ) -> Result<HashSet<PathBuf>, Fail> {
        let fail = |what: &str, e: &io::Error| {
            if is_enospc(e) {
                Fail::NoSpace
            } else {
                Fail::Other(format!("{what}: {}", e.kind()))
            }
        };
        // What is not to be published goes first, so what remains in staging is
        // exactly the files to move and the directories that hold them. If any
        // removal fails, directories are no longer moved whole.
        let mut exact = true;
        for p in &staged.discard {
            match fs::remove_file(staging.join(p)) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(_) => exact = false,
            }
        }
        let live: HashSet<&Path> = staged
            .files
            .iter()
            .flat_map(|p| p.ancestors().skip(1))
            .filter(|a| !a.as_os_str().is_empty())
            .collect();
        for d in staged.created_dirs.iter().rev() {
            if !live.contains(d.as_path()) {
                match fs::remove_dir(staging.join(d)) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(_) => exact = false,
                }
            }
        }
        let mut tree = publish::Node::default();
        for p in &staged.files {
            tree.insert(p);
        }
        let from = Dir::open(staging).map_err(|e| fail("open staging", &e))?;
        let to = Dir::open(wt).map_err(|e| fail("open worktree", &e))?;
        let mut published = HashSet::new();
        let mut moved = 0usize;
        publish::move_tree(
            &from,
            staging,
            &to,
            &tree,
            Path::new(""),
            exact,
            &mut published,
            &mut || {
                moved += 1;
                if moved.is_multiple_of(64) {
                    self.check()
                } else {
                    Ok(())
                }
            },
        )?;
        // Whatever is left in staging was not published (a name that was taken)
        // or is an emptied directory. Staging is ours alone: private and created
        // by this operation.
        match fs::remove_dir_all(staging) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(Fail::Other(format!("staging cleanup: {}", e.kind()))),
        }
        Ok(published)
    }
}

/// The name the volume gives a staged entry that collides with `rel`: the entry
/// in the same directory with the same inode. `None` if it cannot be found.
fn colliding_peer(staging: &Path, rel: &Path) -> Option<PathBuf> {
    let full = staging.join(rel);
    let ino = fs::symlink_metadata(&full).ok()?.ino();
    let parent_rel = rel.parent().unwrap_or(Path::new(""));
    let name = rel.file_name()?;
    for e in fs::read_dir(staging.join(parent_rel)).ok()? {
        let e = e.ok()?;
        if e.file_name() != name && e.metadata().ok()?.ino() == ino {
            return Some(parent_rel.join(e.file_name()));
        }
    }
    None
}
