//! Which repository or worktree a person means.
//!
//! A repository is named by its id, its name or a path in it; with nothing given it is the
//! current directory. A path is compared with the repositories the service knows, then Git is
//! asked, and only then the service's list of worktrees, which is slow on a big repository.
//! So a path inside a managed checkout means that repository, even when Git says it belongs to
//! another one (#1086).
//!
//! A worktree is named by its id or by its own top folder. A folder inside it does not count:
//! `remove` acts on the answer.
//!
//! Git is asked with `git rev-parse` only, without the caller's `GIT_DIR` and the like, so the
//! answer is about the path given.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::{repos_of, str_of};
use crate::client::Client;
use crate::error::CliError;

/// Make `path` absolute against the working directory, without requiring it to exist.
pub(crate) fn absolute(path: &str) -> Result<PathBuf, CliError> {
    let p = Path::new(path);
    if p.is_absolute() {
        return Ok(p.to_path_buf());
    }
    let cwd = std::env::current_dir()
        .map_err(|e| CliError::Local(format!("cannot read the current directory: {e}")))?;
    Ok(cwd.join(p))
}

/// The spellings of a path worth comparing: as given, and with symlinks resolved.
pub(super) fn spellings(path: &Path) -> Vec<PathBuf> {
    let mut out = vec![path.to_path_buf()];
    if let Ok(real) = path.canonicalize() {
        if real != path {
            out.push(real);
        }
    }
    out
}

pub(super) fn looks_like_path(reference: &str) -> bool {
    reference.contains('/') || reference.starts_with('.') || reference.starts_with('~')
}

pub(super) fn not_found(what: &str) -> CliError {
    CliError::Refused {
        kind: "repo_not_found".into(),
        message: format!("Tadpole does not know {what}."),
        details: Value::Null,
    }
}

/// Find the repository a person means: an id, a name, or a path inside it. `None` means
/// the current directory. Returns the repository object from `repos.list`.
pub(super) fn resolve_repo(client: &Client, reference: Option<&str>) -> Result<Value, CliError> {
    let repos = repos_of(&client.call("repos.list", json!({}))?);
    if let Some(r) = reference.filter(|r| !looks_like_path(r)) {
        if let Some(repo) = repos.iter().find(|x| str_of(x, "id") == r) {
            return Ok(repo.clone());
        }
        let named: Vec<&Value> = repos
            .iter()
            .filter(|x| str_of(x, "display_name") == r)
            .collect();
        return match named.as_slice() {
            [one] => Ok((*one).clone()),
            [] => Err(not_found(&format!("a repository called `{r}`"))),
            many => Err(CliError::Usage(format!(
                "More than one repository is called `{r}`. Use an id instead: {}.",
                many.iter()
                    .map(|x| str_of(x, "id"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ))),
        };
    }
    let given = match reference {
        Some(r) => absolute(r)?,
        None => std::env::current_dir()
            .map_err(|e| CliError::Local(format!("cannot read the current directory: {e}")))?,
    };
    let wanted = spellings(&given);
    // The deepest repository containing the path wins (a repository nested in another).
    let best = repos
        .iter()
        .filter_map(|repo| {
            ["primary_path", "common_dir"]
                .iter()
                .flat_map(|key| spellings(Path::new(str_of(repo, key))))
                .filter(|root| !root.as_os_str().is_empty())
                .filter(|root| wanted.iter().any(|w| w.starts_with(root)))
                .map(|root| root.components().count())
                .max()
                .map(|depth| (depth, repo))
        })
        .max_by_key(|(depth, _)| *depth);
    if let Some((_, repo)) = best {
        return Ok(repo.clone());
    }
    // Not in a primary checkout or `.git`: it may be inside a linked worktree, which can
    // live anywhere. The daemon lists every worktree path with its repository.
    // Git answers that for a path that exists, with no work for the service. Only a path Git
    // cannot read (a worktree that was deleted) asks the service, whose list also looks at
    // every worktree's state and is slow on a big repository.
    if let Some(repo) = repo_of_git_path(&repos, &given) {
        return Ok(repo);
    }
    if let Some(repo) = repo_of_worktree_path(client, &repos, &wanted) {
        return Ok(repo);
    }
    Err(not_found(&format!(
        "a repository containing {}. Run `tadpole inventory` to list them or `tadpole enroll` to add one",
        given.display()
    )))
}

/// The Git directory `dir` belongs to (a primary checkout's `.git`, shared by its linked
/// worktrees), asked of Git. The caller's repository-selecting variables are dropped so the
/// answer is about `dir`, not about `GIT_DIR`. `None` when Git cannot say.
pub(super) fn git_common_dir(dir: &Path) -> Option<PathBuf> {
    git_path(dir, "--git-common-dir")
}

/// The Git directory of the repository whose top folder is `path`. Git answers for any folder
/// inside a repository, so this is `None` for one that is only inside another repository.
pub(super) fn own_common_dir(path: &Path) -> Option<PathBuf> {
    let common = git_path(path, "--git-common-dir")?;
    // A bare repository has no checkout: it is its own Git directory.
    let top = git_path(path, "--show-toplevel").unwrap_or_else(|| common.clone());
    (top.canonicalize().ok()? == path.canonicalize().ok()?).then_some(common)
}

/// One path `git rev-parse` gives for `dir`.
fn git_path(dir: &Path, which: &str) -> Option<PathBuf> {
    let out = std::process::Command::new("git")
        .args(["rev-parse", "--path-format=absolute", which])
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
}

/// The enrolled repository whose Git directory is the one `path` belongs to, asked of Git.
/// `None` when Git cannot say (not a repository, path missing) or no enrolled repository has
/// that Git directory.
fn repo_of_git_path(repos: &[Value], path: &Path) -> Option<Value> {
    let wanted = spellings(&git_common_dir(path)?);
    repos
        .iter()
        .find(|repo| {
            spellings(Path::new(str_of(repo, "common_dir")))
                .iter()
                .any(|c| wanted.contains(c))
        })
        .cloned()
}

/// The repository owning the deepest linked worktree that contains one of `wanted`.
/// A daemon that cannot list worktrees just means no match here.
fn repo_of_worktree_path(client: &Client, repos: &[Value], wanted: &[PathBuf]) -> Option<Value> {
    let list = client.call("worktrees.list", json!({})).ok()?;
    let (_, repo_id) = list
        .get("worktrees")?
        .as_array()?
        .iter()
        .filter_map(|w| {
            spellings(Path::new(str_of(w, "path")))
                .into_iter()
                .filter(|root| !root.as_os_str().is_empty())
                .filter(|root| wanted.iter().any(|p| p.starts_with(root)))
                .map(|root| root.components().count())
                .max()
                .map(|depth| (depth, str_of(w, "repo_id")))
        })
        .max_by_key(|(depth, _)| *depth)?;
    repos.iter().find(|r| str_of(r, "id") == repo_id).cloned()
}

/// The worktree a person means by `target`: its id, or its folder (the worktree's own root,
/// never a folder inside it). From `worktrees.list`.
pub(super) fn find_worktree(client: &Client, target: &str) -> Result<Value, CliError> {
    let list = client.call("worktrees.list", json!({}))?;
    let all = list
        .get("worktrees")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    // Not an id: the folder, as given, resolved against the current directory (so a bare
    // `fix-login` run from the parent folder works). Only a worktree's own root matches.
    let wanted = spellings(&absolute(target)?);
    all.into_iter()
        .find(|w| {
            str_of(w, "id") == target
                || spellings(Path::new(str_of(w, "path")))
                    .iter()
                    .any(|p| wanted.contains(p))
        })
        .ok_or_else(|| CliError::Refused {
            kind: "worktree_not_found".into(),
            message: format!(
                "Tadpole does not know a worktree at `{target}`. Give the worktree's own folder or its id (see `tadpole inventory`). Nothing was removed."
            ),
            details: Value::Null,
        })
}
