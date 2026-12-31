//! Which repositories `--purge` releases, and which it only names.
//!
//! Only the ones in setup's record are released. The service's own list gives advice: a repository
//! that is on it and not in the record is named, never touched.

use std::fs;
use std::path::Path;

use serde_json::{json, Value};

use super::same_file;
use crate::commands::Output;
use crate::error::{exit, CliError};
use crate::setup::manifest::Manifest;

/// Releases a repository and removes its state folder, while the service is up.
pub trait Purger {
    /// Read-only repos.list result, before uninstall stops the service.
    fn enrolled(&self) -> Option<Value> {
        None
    }
    /// Whether there was anything to release. `Err` whenever that is not certain.
    fn release_purge(&self, repo: &Path) -> Result<bool, String>;
}

/// Releases a repository and removes its `tadpole/` folder through the service.
pub struct RealPurger<'a> {
    pub client: &'a crate::client::Client,
}

/// What a `release --purge` answer means. The command can release a repository and still fail
/// to remove its state folder: that comes back as an answer with a non-zero code, and it is a
/// failure here, so the repository is reported as skipped and stays in the record.
pub(super) fn release_outcome(result: Result<Output, CliError>) -> Result<(), String> {
    match result {
        Ok(out) if out.code == exit::OK => Ok(()),
        // The text starts with what did work.
        Ok(out) => Err(out
            .text
            .lines()
            .find(|l| l.contains("was NOT removed"))
            .unwrap_or(&out.text)
            .to_string()),
        Err(e) => Err(e.human()),
    }
}

impl Purger for RealPurger<'_> {
    fn enrolled(&self) -> Option<Value> {
        self.client.call("repos.list", json!({})).ok()
    }

    fn release_purge(&self, repo: &Path) -> Result<bool, String> {
        let result = crate::commands::purge_recorded(self.client, repo).transpose();
        result.map_or(Ok(false), |r| release_outcome(r).map(|()| true))
    }
}

fn missing(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// Whether there is no repository at `repo` any more: it was deleted, or moved with Tadpole's
/// folder in it. Not when the way there ends at a link to nothing or at a folder disks are
/// mounted in (`/Volumes`, `/`): the disk it is on may just not be connected.
pub(super) fn gone(repo: &Path) -> bool {
    // A checkout has a `.git`, a bare repository a `HEAD`.
    let nearest = || repo.ancestors().find(|p| !missing(p));
    missing(&repo.join(".git"))
        && missing(&repo.join("HEAD"))
        && nearest()
            .is_some_and(|p| p.is_dir() && ![Path::new("/Volumes"), Path::new("/")].contains(&p))
}

/// The same directory after resolving links (a path through `/tmp` and one through
/// `/private/tmp`, say).
fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// Whether `repo` (one `repos.list` entry) is the repository a setup record path names.
///
/// Setup records the Git top level of the folder it enrolled, which can be a linked worktree,
/// while `repos.list` gives the repository's primary checkout. Different paths can still be
/// the same repository: compare the Git common directories they resolve to (read from files,
/// never by running Git). When that cannot be resolved (a path that is gone), only the exact
/// path and same-file matches count, so an unknown path never hides a repository that really
/// is outside the record.
fn is_recorded_repo(recorded: &str, repo: &Value) -> bool {
    let primary = repo["primary_path"].as_str().unwrap_or_default();
    if recorded == primary || same_file(Path::new(recorded), Path::new(primary)) {
        return true;
    }
    // What is read below is then the repository around it.
    if gone(Path::new(recorded)) {
        return false;
    }
    let Ok(recorded_common) = crate::deps::common_git_dir(Path::new(recorded)) else {
        return false;
    };
    [Some(primary), repo["common_dir"].as_str()]
        .into_iter()
        .flatten()
        .any(|path| {
            crate::deps::common_git_dir(Path::new(path))
                .is_ok_and(|common| same_dir(&common, &recorded_common))
        })
}

/// The registry is advisory only. Never turn a listing into permission to delete.
pub(super) fn other_enrollments(purger: &dyn Purger, m: &Manifest) -> Vec<String> {
    let result = purger.enrolled();
    let repos = result.as_ref().and_then(|v| v["repos"].as_array());
    let mut incomplete = repos.is_none();
    let mut notes = Vec::new();
    for repo in repos.into_iter().flatten() {
        let (Some(path), Some(id)) = (repo["primary_path"].as_str(), repo["id"].as_str()) else {
            incomplete = true;
            continue;
        };
        // A path may contain shell syntax or terminal controls. Use the service's
        // stable id for the command, and the path only as a display name.
        if !Path::new(path).is_absolute()
            || !id
                .strip_prefix("repo_")
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            incomplete = true;
            continue;
        }
        if m.repos.iter().any(|r| is_recorded_repo(r, repo)) {
            continue;
        }
        let name = path.replace(char::is_control, "�");
        notes.push(format!(
            "{name} is outside the setup record. To remove its Tadpole files, run `tadpole release --purge {id}` before uninstalling, while the service is running."
        ));
    }
    if incomplete {
        notes.push("Tadpole could not check all enrolled repositories. Start the service and run `tadpole uninstall --purge --dry-run` before uninstalling to check what stays.".into());
    }
    notes
}
