//! Removes the files setup placed, and only while they are still those files.
//!
//! A path is removed when it is a regular file, not a link, with the SHA-256 in the record.
//! Anything else stays and is named. Either way its entry leaves the record. The folder goes only
//! when it is empty.
//!
//! The installed programs and the shim are removed here and nowhere else in uninstall.

use std::fs;
use std::path::{Path, PathBuf};

use super::{tilde, Done, Env};
use crate::setup::manifest::{FileEntry, Manifest};
use crate::setup::sha256;

fn sha_of(path: &Path) -> Option<String> {
    fs::read(path).ok().map(|b| sha256::hex(&b))
}

/// The manifest's files under `dir`.
pub(super) fn files_in<'a>(m: &'a Manifest, dir: &Path) -> Vec<&'a FileEntry> {
    m.files
        .iter()
        .filter(|f| Path::new(&f.path).parent() == Some(dir))
        .collect()
}

/// Remove the recorded files that are still exactly what setup placed; leave the rest.
pub(super) fn remove_placed(env: &Env<'_>, m: &mut Manifest, dir: &Path) -> Result<Done, String> {
    let entries: Vec<FileEntry> = files_in(m, dir).into_iter().cloned().collect();
    let (mut removed, mut left) = (0, Vec::new());
    for f in entries {
        let path = PathBuf::from(&f.path);
        match fs::symlink_metadata(&path) {
            Err(_) => {} // already gone
            Ok(meta) if meta.is_file() && sha_of(&path).as_deref() == Some(f.sha256.as_str()) => {
                fs::remove_file(&path)
                    .map_err(|e| format!("cannot remove {}: {e}", tilde(&env.home, &path)))?;
                removed += 1;
            }
            Ok(_) => left.push(tilde(&env.home, &path)),
        }
        m.files.retain(|x| x.path != f.path);
    }
    // The folder goes only when nothing else is in it.
    let _ = fs::remove_dir(dir);
    if left.is_empty() {
        Ok(Done::Removed(format!(
            "removed {removed} file(s) from {}",
            tilde(&env.home, dir)
        )))
    } else {
        Ok(Done::Left(format!(
            "removed {removed}; left {} because it is not the file setup placed (changed since, or not ours)",
            left.join(", ")
        )))
    }
}
