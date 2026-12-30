//! Which existing checkouts a creation may clone from.
//!
//! A worktree another operation is still building is never a source, and while an
//! operation record cannot be read, only the main checkout and worktrees marked
//! as managed are.

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::admin::{admin_dir, existing_marker};
use super::disk::canon;
use crate::clone::journal::{OpScan, RecordState};
use crate::git::Worktree;
use crate::types::CommitId;

/// Whether worktree number `idx` of `listed` (Git lists the main checkout
/// first) may serve as a base. A busy one never. While some operation record is
/// `Unknown` a half-built worktree could be any of them, so only the main
/// checkout and managed worktrees count.
fn settled(
    idx: usize,
    w: &Worktree,
    scan: &OpScan,
    busy: &HashSet<PathBuf>,
    common: &Path,
) -> bool {
    if busy.contains(&canon(&w.path)) || inside_operation_dir(scan, &canon(&w.path)) {
        return false;
    }
    if idx == 0 || !scan.has_unknown() {
        return true;
    }
    admin_dir(&w.path, common).is_some_and(|a| existing_marker(&a).is_some())
}

/// Whether `path` lies inside the scratch directory of an unfinished operation.
/// A hidden build is registered there, under a name that is not the caller's.
pub(super) fn inside_operation_dir(scan: &OpScan, path: &Path) -> bool {
    scan.records.iter().any(|(_, r)| match r {
        RecordState::Known(r) => path.starts_with(canon(&r.staging)),
        RecordState::Unknown => false,
    })
}

pub(super) fn rank_sources(
    listed: &[Worktree],
    commit: &CommitId,
    scan: &OpScan,
    common: &Path,
    volume: u64,
) -> Vec<PathBuf> {
    let busy = scan.busy_paths();
    let mut usable: Vec<&Worktree> = listed
        .iter()
        .enumerate()
        .filter(|(i, w)| {
            !matches!(w.head, crate::git::WorktreeHead::Bare)
                && w.prunable.is_none()
                && settled(*i, w, scan, &busy, common)
                && fs::metadata(&w.path).is_ok_and(|m| m.is_dir() && m.dev() == volume)
        })
        .map(|(_, w)| w)
        .collect();
    // Same commit first; a stable sort keeps Git's order otherwise.
    usable.sort_by_key(|w| w.head_commit.as_ref() != Some(commit));
    usable.into_iter().take(3).map(|w| w.path.clone()).collect()
}
