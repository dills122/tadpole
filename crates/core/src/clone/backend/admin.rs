use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::disk::canon;

// ---------------------------------------------------------------------------
// Operation context and steps
// ---------------------------------------------------------------------------

pub(in crate::clone) const MARKER: &str = "tadpole-managed";

/// What worktrees made before the rename carry in Git's admin directory. Readers accept both
/// names; nothing writes this one; removal deletes whichever exists (R1 change request 7.1).
pub(super) const LEGACY_MARKER: &str = "treepool-managed"; // legacy-name: worktrees made before the rename carry it

/// The marker file of this worktree's admin directory, whichever name it has (new first).
pub fn existing_marker(admin: &Path) -> Option<PathBuf> {
    [MARKER, LEGACY_MARKER]
        .into_iter()
        .map(|n| admin.join(n))
        .find(|p| p.is_file())
}

/// Delete the marker, whichever name it has. `NotFound` only when neither exists.
pub(super) fn remove_marker(admin: &Path) -> io::Result<()> {
    let mut removed = false;
    let mut missing = None;
    for name in [MARKER, LEGACY_MARKER] {
        match fs::remove_file(admin.join(name)) {
            Ok(()) => removed = true,
            Err(e) if e.kind() == io::ErrorKind::NotFound => missing = Some(e),
            Err(e) => return Err(e),
        }
    }
    match (removed, missing) {
        (false, Some(e)) => Err(e),
        _ => Ok(()),
    }
}

/// The path one of Git's two worktree pointer files holds. A relative one starts at `from`, the
/// directory the file is in (`worktree.useRelativePaths`, Git 2.48 and later, #1056). It is
/// resolved here, not joined: callers use it after they have removed the worktree's folder, and
/// `<removed folder>/../..` no longer leads anywhere.
fn pointer(text: &[u8], from: &Path) -> PathBuf {
    let path = Path::new(OsStr::from_bytes(text.strip_suffix(b"\n").unwrap_or(text)));
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        canon(&from.join(path))
    }
}

/// The Git directory a linked worktree's `.git` file points at.
pub fn git_dir_of(wt: &Path) -> Option<PathBuf> {
    let text = fs::read(wt.join(".git")).ok()?;
    Some(pointer(text.strip_prefix(b"gitdir: ")?, wt))
}

/// The worktree that `admin`, a `<common>/worktrees/<id>` directory, belongs to: from its
/// `gitdir` file, so also when the worktree itself is gone.
pub fn registered_worktree(admin: &Path) -> Option<PathBuf> {
    let text = fs::read(admin.join("gitdir")).ok()?;
    pointer(&text, admin).parent().map(Path::to_path_buf)
}

/// Admin directory of a registered worktree: from its `.git` file when the
/// directory is reachable, otherwise by matching `<common>/worktrees/*/gitdir`.
pub(in crate::clone) fn admin_dir(wt: &Path, common: &Path) -> Option<PathBuf> {
    if let Some(d) = git_dir_of(wt) {
        return Some(d);
    }
    let want = canon(wt);
    fs::read_dir(common.join("worktrees"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|admin| registered_worktree(admin).is_some_and(|p| canon(&p) == want))
}
