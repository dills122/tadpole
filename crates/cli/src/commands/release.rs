//! Takes a repository out of Tadpole. With `--purge` it also deletes Tadpole's folder in the
//! repository: the only thing the code under `commands` deletes itself.
//!
//! What keeps that safe:
//!
//! - The folder is `tadpole` in the repository's Git directory, and only when that directory
//!   has a `HEAD` and an `objects` folder (`purge_target`).
//! - `purge_blocker` says why it must stay: an unfinished creation, kept copies of files, or a
//!   removal that is unfinished or cannot be read. It is asked before anything changes, and
//!   again just before the delete.
//! - The person is asked too, unless the caller already said yes. Only then is the service told
//!   to let the repository go, and only when it has done so is the folder deleted.
//! - `purge_state` deletes only a plain folder, never a link. It looks after the release: when
//!   it refuses, the repository is released, the folder stays, and the text and the exit code
//!   say so.
//!
//! An `ops/` folder that cannot be read does not stop a purge today (#1071).
//!
//! `purge_released` does the same, without the release, for a repository the service does not
//! list: usually one it let go of earlier.
//! `purge_recorded` is for `uninstall` and asks nothing: it takes only the repository whose top
//! folder is the path given, never one around it.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::find::{
    absolute, git_common_dir, looks_like_path, not_found, own_common_dir, resolve_repo, spellings,
};
use super::{str_of, Output};
use crate::client::Client;
use crate::error::{exit, CliError};

pub fn release(
    client: &Client,
    reference: Option<&str>,
    purge: bool,
    yes: bool,
    mut confirm: impl FnMut(&str) -> Result<bool, CliError>,
) -> Result<Output, CliError> {
    let repo = match resolve_repo(client, reference) {
        Ok(repo) => repo,
        // `release`, then `release --purge`: the service no longer knows the repository, but
        // its state directory is still there. A path (or the current directory) says where.
        Err(CliError::Refused { kind, .. })
            if purge && kind == "repo_not_found" && reference.is_none_or(looks_like_path) =>
        {
            return purge_released(reference, yes, confirm);
        }
        Err(e) => return Err(e),
    };
    let name = str_of(&repo, "display_name");
    // Decide about the purge before anything changes: a refused question changes nothing.
    let purge_dir = if purge {
        let dir = purge_target(&repo)?;
        // Refuse before anything changes: a release that then cannot purge is a surprise.
        if let Some(why) = purge_blocker(&dir) {
            return Err(CliError::Local(format!(
                "Not purging {}: {why} Nothing was changed.",
                dir.display()
            )));
        }
        if !yes {
            let question = format!(
                "This removes {} (Tadpole's journal and on/off marker for {name}, and nothing else).\n\
                 Your worktrees and the repository are not touched. Remove it? [y/N] ",
                dir.display()
            );
            if !confirm(&question)? {
                return Ok(Output::ok(
                    json!({ "released": false, "purged": false }),
                    format!("Nothing was changed: {name} is still enrolled."),
                ));
            }
        }
        Some(dir)
    } else {
        None
    };
    let mut result = client.call("repos.remove", json!({ "repo_id": str_of(&repo, "id") }))?;
    let count = result
        .get("released_worktrees")
        .and_then(Value::as_u64)
        .map(|c| c.to_string())
        .unwrap_or_else(|| "unknown".into());
    let mut text = format!(
        "Released {name}: Tadpole no longer manages it ({count} worktrees released).\nNothing was deleted. Git works on the repository exactly as before."
    );
    if let Some(dir) = purge_dir {
        // The service accepted the release, so the repository is no longer enrolled.
        match purge_state(&dir) {
            Ok(()) => {
                text.push_str(&format!(
                    "\nRemoved {}. A later `tadpole enroll` starts from a clean slate.",
                    dir.display()
                ));
                result["purged"] = json!(dir);
            }
            Err(e) => {
                text.push_str(&format!(
                    "\nThe repository is released, but {} was NOT removed: {e}",
                    dir.display()
                ));
                result["purged"] = json!(false);
                result["purge_error"] = json!(e);
            }
        }
    }
    let code = if result.get("purge_error").is_some() {
        exit::FAILURE
    } else {
        exit::OK
    };
    Ok(Output {
        json: result,
        text,
        code,
    })
}

/// `release --purge` for the repository a setup record names, with nobody there to ask. A person
/// may mean the repository around a path ([`resolve_repo`]); a record never does, so only the
/// repository whose top folder this is counts, by its Git directory. `None`: it was released
/// before, so the service does not manage it and Tadpole's folder is not in it.
pub fn purge_recorded(client: &Client, path: &Path) -> Result<Option<Output>, CliError> {
    let common = own_common_dir(path).ok_or_else(|| {
        CliError::Local("Git does not find a repository there (it may be on a disk that is not connected). Nothing was changed.".into())
    })?;
    let listed = client.call("repos.list", json!({}))?;
    let repos = listed["repos"]
        .as_array()
        .ok_or_else(|| CliError::Protocol("the service did not list its repositories".into()))?;
    let ours = spellings(&common);
    let is_ours = |repo: &&Value| {
        let theirs = spellings(Path::new(str_of(repo, "common_dir")));
        theirs.iter().any(|c| ours.contains(c))
    };
    let mut found = repos.iter().filter(is_ours);
    let no_question = |_: &str| Ok(false);
    match (found.next(), found.next()) {
        (Some(repo), None) => {
            release(client, Some(str_of(repo, "id")), true, true, no_question).map(Some)
        }
        (Some(_), Some(_)) => Err(CliError::Local(
            "The service lists this repository more than once. Nothing was changed.".into(),
        )),
        (None, _) => match std::fs::symlink_metadata(common.join("tadpole")) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            _ => {
                let path = path.display().to_string();
                purge_released(Some(&path), true, no_question).map(Some)
            }
        },
    }
}

/// `release --purge` for a repository the service already let go of: remove what the earlier
/// plain `release` left in `<git common dir>/tadpole`. Nothing is released (there is nothing
/// to release); the same checks and the same question apply as for a purge after a release.
fn purge_released(
    reference: Option<&str>,
    yes: bool,
    mut confirm: impl FnMut(&str) -> Result<bool, CliError>,
) -> Result<Output, CliError> {
    let given = match reference {
        Some(r) => absolute(r)?,
        None => std::env::current_dir()
            .map_err(|e| CliError::Local(format!("cannot read the current directory: {e}")))?,
    };
    let none_here = || {
        not_found(&format!(
            "a repository containing {}, and no Git repository there has a Tadpole state directory to remove. Run `tadpole inventory` to list the repositories Tadpole knows",
            given.display()
        ))
    };
    let common = git_common_dir(&given).ok_or_else(none_here)?;
    let dir = purge_target(&json!({ "common_dir": common }))?;
    if std::fs::symlink_metadata(&dir).is_err() {
        return Err(none_here());
    }
    if let Some(why) = purge_blocker(&dir) {
        return Err(CliError::Local(format!(
            "Not purging {}: {why} Nothing was changed.",
            dir.display()
        )));
    }
    if !yes {
        let question = format!(
            "Tadpole already let go of this repository. This removes {} (what the earlier release left: Tadpole's journal and on/off marker, and nothing else).\n\
             Your worktrees and the repository are not touched. Remove it? [y/N] ",
            dir.display()
        );
        if !confirm(&question)? {
            return Ok(Output::ok(
                json!({ "released": false, "purged": false }),
                "Nothing was changed.".to_string(),
            ));
        }
    }
    match purge_state(&dir) {
        Ok(()) => Ok(Output::ok(
            json!({ "released": false, "purged": dir }),
            format!(
                "Tadpole no longer managed this repository. Removed {}. A later `tadpole enroll` starts from a clean slate.",
                dir.display()
            ),
        )),
        Err(e) => Err(CliError::Local(format!(
            "{} was NOT removed: {e}",
            dir.display()
        ))),
    }
}

/// The directory `release --purge` removes: `<git common dir>/tadpole`, only when the common
/// directory really is a Git directory.
fn purge_target(repo: &Value) -> Result<PathBuf, CliError> {
    let common = Path::new(str_of(repo, "common_dir"));
    if common.as_os_str().is_empty() || !common.is_absolute() {
        return Err(CliError::Local(
            "The service did not say where this repository's Git directory is, so nothing can be purged. Nothing was changed."
                .into(),
        ));
    }
    if !common.join("HEAD").is_file() || !common.join("objects").is_dir() {
        return Err(CliError::Local(format!(
            "{} does not look like a Git directory (no HEAD or objects), so Tadpole will not remove anything there. Nothing was changed.",
            common.display()
        )));
    }
    Ok(common.join("tadpole"))
}

/// Why `dir` must not be removed yet, if it must not. Unfinished operation records are how an
/// interrupted create is recovered. `conflicts/` and `swap/` hold the other version of a file
/// a reshare could not settle, which may be the only copy: the core calls these "reported,
/// never touched". The removal journal is the only record of a removal that may have stopped
/// part-way (issue #531 F10). Anything unreadable counts as holding something.
fn purge_blocker(dir: &Path) -> Option<String> {
    if let Some(why) = dir
        .parent()
        .and_then(tadpole_core::clone::removals::purge_blocker)
    {
        return Some(why);
    }
    let has_entries = |sub: &str| {
        std::fs::read_dir(dir.join(sub))
            .map(|mut e| e.next().is_some())
            .unwrap_or(false)
    };
    if has_entries("ops") {
        return Some(
            "a worktree creation is recorded as unfinished (see `ops/`). Let it finish or recover, then purge again."
                .into(),
        );
    }
    for sub in ["conflicts", "swap"] {
        if holds_files(&dir.join(sub)) {
            return Some(format!(
                "kept copies of your files are in {}. Move them out first, then purge again.",
                dir.join(sub).display()
            ));
        }
    }
    None
}

/// Does `dir` hold anything but empty directories? A missing directory holds nothing; one that
/// cannot be read is assumed to hold something.
fn holds_files(dir: &Path) -> bool {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => return e.kind() != std::io::ErrorKind::NotFound,
    };
    for entry in entries {
        let Ok(entry) = entry else { return true };
        match entry.file_type() {
            Ok(t) if t.is_dir() => {
                if holds_files(&entry.path()) {
                    return true;
                }
            }
            _ => return true,
        }
    }
    false
}

/// Remove the state directory. Refuses a symbolic link and anything `purge_blocker` names.
fn purge_state(dir: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
        Ok(m) if m.file_type().is_symlink() || !m.is_dir() => {
            return Err("it is not a plain directory".into())
        }
        Ok(_) => {}
    }
    if let Some(why) = purge_blocker(dir) {
        return Err(why);
    }
    std::fs::remove_dir_all(dir).map_err(|e| e.to_string())
}
