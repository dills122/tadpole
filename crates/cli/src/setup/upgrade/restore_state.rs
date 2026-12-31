//! Puts back the service's state that was saved before an upgrade. Only `rollback` uses it.
//!
//! The live state changes last (part 4 of [`restore_state`]). By then the service has stopped, the
//! state as it is now has been copied to a new folder, and the saved files lie ready beside the
//! live ones. An error in that last part can leave some files old and some new; it then names the
//! folder with the copy.

use std::fs;
use std::path::{Path, PathBuf};

use super::kept::{state_dir, Previous};
use crate::setup::steps_files::copy_checked;
use crate::setup::Ctx;

/// The end of the temporary names the saved state is staged under, beside the live files.
const RESTORING: &str = ".rollback-restore";

/// The files of a state folder that are copied: files only, never the socket or the pid of a
/// service, and never a temporary file of a copy or of a restore.
fn state_files(dir: &Path) -> std::io::Result<Vec<(String, PathBuf)>> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        let temporary =
            name.starts_with('.') && (name.ends_with(RESTORING) || name.contains(".tmp-"));
        if e.path().is_file() && !name.ends_with(".sock") && !name.ends_with(".pid") && !temporary {
            out.push((name, e.path()));
        }
    }
    out.sort();
    Ok(out)
}

/// `copy_checked`, then the copy is flushed to the disk: a state copy is what a person goes back
/// to, so it must survive a power loss.
fn copy_synced(src: &Path, dst: &Path) -> Result<(), String> {
    copy_checked(src, dst, 0o600)?;
    fs::File::open(dst)
        .and_then(|f| f.sync_all())
        .map_err(|e| format!("Cannot flush {} to the disk: {e}.", dst.display()))
}

/// Flush a folder's names (the files just made or renamed in it). Best effort: not every file
/// system can flush a folder, and the files themselves are flushed already.
fn sync_dir(dir: &Path) {
    if let Ok(f) = fs::File::open(dir) {
        let _ = f.sync_all();
    }
}

/// `dir/base`, or `dir/base-2`, `-3` and so on: the first name not taken. A copy kept by an
/// earlier rollback is never overwritten.
fn free_name(dir: &Path, base: &str) -> PathBuf {
    let mut n = 1;
    loop {
        let path = if n == 1 {
            dir.join(base)
        } else {
            dir.join(format!("{base}-{n}"))
        };
        if fs::symlink_metadata(&path).is_err() {
            return path;
        }
        n += 1;
    }
}

/// #513: put the service's state saved before the upgrade back, and return where the state as it
/// was is kept. In order: stop the service and make sure nothing answers; copy every file of the
/// current state, checked and flushed, to a new folder in the kept version
/// (`state-at-rollback`); copy the saved files beside the live ones under temporary names,
/// checked and flushed; and only then change the live state: remove the database's `-wal`,
/// `-shm` and `-journal` files that the saved set does not have (beside the old registry, SQLite
/// would apply the newer version's changes to it), and rename each saved file into place. Any
/// error before that last part leaves the live state as it was; every error says what happened.
pub(super) fn restore_state(ctx: &Ctx<'_>, prev: &Previous) -> Result<PathBuf, String> {
    const UNCHANGED: &str = "The service's state was not changed.";
    let state = state_dir(ctx).ok_or_else(|| format!("HOME is not set. {UNCHANGED}"))?;
    let saved_dir = prev.dir.join("state");
    let saved = state_files(&saved_dir).map_err(|e| {
        format!(
            "Cannot read the saved state in {}: {e}. {UNCHANGED}",
            ctx.tilde(&saved_dir)
        )
    })?;
    if saved.is_empty() {
        return Err(format!(
            "There is no saved state in {}. {UNCHANGED}",
            ctx.tilde(&saved_dir)
        ));
    }
    // 1. Nothing may have the state open.
    ctx.services
        .stop_service()
        .map_err(|e| format!("Could not stop the service: {e}. {UNCHANGED}"))?;
    ctx.services
        .wait_stopped()
        .map_err(|why| format!("{why} {UNCHANGED}"))?;
    // 2. Keep the state as it is now.
    let live = state_files(&state)
        .map_err(|e| format!("Cannot read {}: {e}. {UNCHANGED}", ctx.tilde(&state)))?;
    let keep = free_name(&prev.dir, "state-at-rollback");
    for (name, path) in &live {
        copy_synced(path, &keep.join(name)).map_err(|e| {
            format!(
                "Cannot keep a copy of the current state: {e} {UNCHANGED} The part copied so far is in {}.",
                ctx.tilde(&keep)
            )
        })?;
    }
    sync_dir(&keep);
    sync_dir(&prev.dir);
    // 3. Stage the saved files beside the live ones.
    let mut staged: Vec<(&str, PathBuf)> = Vec::new();
    let unstage = |staged: &[(&str, PathBuf)]| {
        for (_, tmp) in staged {
            let _ = fs::remove_file(tmp);
        }
    };
    for (name, path) in &saved {
        let tmp = state.join(format!(".{name}{RESTORING}"));
        staged.push((name, tmp.clone()));
        if let Err(e) = copy_synced(path, &tmp) {
            unstage(&staged);
            return Err(format!(
                "Cannot put the saved state back: {e} {UNCHANGED} A copy of it is also in {}.",
                ctx.tilde(&keep)
            ));
        }
    }
    // 4. Only now does the live state change.
    let partly = |what: String| {
        unstage(&staged);
        format!(
            "{what} The saved state was not fully put back. The state as it was is kept in {}.",
            ctx.tilde(&keep)
        )
    };
    for (name, path) in &live {
        let sidecar = ["-wal", "-shm", "-journal"]
            .iter()
            .any(|end| name.ends_with(end));
        if sidecar && !saved.iter().any(|(n, _)| n == name) {
            fs::remove_file(path)
                .map_err(|e| partly(format!("Cannot remove {}: {e}.", ctx.tilde(path))))?;
        }
    }
    for (name, tmp) in &staged {
        fs::rename(tmp, state.join(name))
            .map_err(|e| partly(format!("Cannot put {name} back: {e}.")))?;
    }
    sync_dir(&state);
    Ok(keep)
}
