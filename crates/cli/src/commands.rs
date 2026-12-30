//! The commands. Each one is a few RPC calls and a rendering; none touches a repository.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::client::{Client, API_VERSION};
use crate::error::{exit, CliError};
use crate::render;

/// What a command produced: the document for `--json`, the text for people, the exit code.
#[derive(Debug)]
pub struct Output {
    pub json: Value,
    pub text: String,
    pub code: u8,
}

impl Output {
    pub(crate) fn ok(json: Value, text: String) -> Output {
        Output {
            json,
            text,
            code: exit::OK,
        }
    }
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn repos_of(result: &Value) -> Vec<Value> {
    result
        .get("repos")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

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
fn spellings(path: &Path) -> Vec<PathBuf> {
    let mut out = vec![path.to_path_buf()];
    if let Ok(real) = path.canonicalize() {
        if real != path {
            out.push(real);
        }
    }
    out
}

fn looks_like_path(reference: &str) -> bool {
    reference.contains('/') || reference.starts_with('.') || reference.starts_with('~')
}

fn not_found(what: &str) -> CliError {
    CliError::Refused {
        kind: "repo_not_found".into(),
        message: format!("Tadpole does not know {what}."),
        details: Value::Null,
    }
}

/// Find the repository a person means: an id, a name, or a path inside it. `None` means
/// the current directory. Returns the repository object from `repos.list`.
fn resolve_repo(client: &Client, reference: Option<&str>) -> Result<Value, CliError> {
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
pub(crate) fn git_common_dir(dir: &Path) -> Option<PathBuf> {
    git_path(dir, "--git-common-dir")
}

/// The Git directory of the repository whose top folder is `path`. Git answers for any folder
/// inside a repository, so this is `None` for one that is only inside another repository.
fn own_common_dir(path: &Path) -> Option<PathBuf> {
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

pub fn enroll(client: &Client, path: Option<&str>) -> Result<Output, CliError> {
    let given = absolute(path.unwrap_or("."))?;
    // Resolve symlinks when the path exists; the daemon decides what is a repository.
    let sent = given.canonicalize().unwrap_or(given);
    let result = client.call("repos.enroll", json!({ "path": sent }))?;
    let repo = result.get("repo").cloned().unwrap_or(Value::Null);
    let name = str_of(&repo, "display_name");
    let text = if result.get("already_enrolled") == Some(&json!(true)) {
        format!("{name} is already enrolled.\n{}", render::repo_line(&repo))
    } else {
        format!(
            "Enrolled {name}. Worktrees created from now on use Tadpole.\n{}",
            render::repo_line(&repo)
        )
    };
    Ok(Output::ok(result, text))
}

pub fn pause(client: &Client, reference: Option<&str>) -> Result<Output, CliError> {
    // No service means the marker cannot be paused, so the shim still takes over creates.
    // Say that, not the general "plain Git keeps working" (#631 option 4).
    pause_via_service(client, reference).map_err(|e| match e {
        CliError::NotRunning { socket, detail } => CliError::NotRunningPause { socket, detail },
        other => other,
    })
}

fn pause_via_service(client: &Client, reference: Option<&str>) -> Result<Output, CliError> {
    let repo = resolve_repo(client, reference)?;
    let result = client.call("repos.pause", json!({ "repo_id": str_of(&repo, "id") }))?;
    let name = str_of(&repo, "display_name");
    let text = format!(
        "Paused {name}. New worktrees there use plain Git until you run `tadpole resume {name}`.\nExisting worktrees are untouched."
    );
    Ok(Output::ok(result, text))
}

pub fn resume(client: &Client, reference: Option<&str>) -> Result<Output, CliError> {
    let repo = resolve_repo(client, reference)?;
    let result = client.call("repos.resume", json!({ "repo_id": str_of(&repo, "id") }))?;
    let name = str_of(&repo, "display_name");
    let mut text = format!("Resumed {name}. New worktrees there use Tadpole again.");
    if result.get("reconcile_started") == Some(&json!(true)) {
        text.push_str("\nTadpole is re-checking the repository now.");
    }
    Ok(Output::ok(result, text))
}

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

/// The install date and each repository's "managed since", as the service wrote them next
/// to its registry. The wire has no field for them, so this is text only.
fn service_epochs(client: &Client) -> Option<crate::install_epoch::Epochs> {
    crate::install_epoch::read(client.socket().parent()?)
}

pub fn status(client: &Client) -> Result<Output, CliError> {
    let result = client.call("diagnostics.status", json!({}))?;
    let mut text = render::status(&crate::launchers::hide_not_installed(
        &result,
        &crate::launchers::RealHost::PASSIVE,
    ));
    if let Some(e) = service_epochs(client) {
        text.push('\n');
        text.push_str(&crate::install_epoch::summary(&e).join("\n"));
    }
    Ok(Output::ok(result, text))
}

/// The repositories and the worktrees of one repository (`reference`) or of all of them.
fn repos_and_worktrees(
    client: &Client,
    reference: Option<&str>,
) -> Result<(Vec<Value>, Vec<Value>), CliError> {
    let (repos, worktrees) = if reference.is_some() {
        let repo = resolve_repo(client, reference)?;
        let result = client.call("worktrees.list", json!({ "repo_id": str_of(&repo, "id") }))?;
        (vec![repo], result)
    } else {
        let repos = repos_of(&client.call("repos.list", json!({}))?);
        (repos, client.call("worktrees.list", json!({}))?)
    };
    let worktrees: Vec<Value> = worktrees
        .get("worktrees")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok((repos, worktrees))
}

/// `tadpole space [<repo>]`: what each worktree uses and what removing it could free.
/// Reads only.
pub fn space(client: &Client, reference: Option<&str>) -> Result<Output, CliError> {
    let (repos, worktrees) = repos_and_worktrees(client, reference)?;
    let could_free_bytes: u64 = repos
        .iter()
        .map(|r| render::could_free(&worktrees, str_of(r, "id")).0)
        .sum();
    let text = render::space_report(&repos, &worktrees);
    Ok(Output::ok(
        json!({ "repos": repos, "worktrees": worktrees, "could_free_bytes": could_free_bytes }),
        text,
    ))
}

pub fn inventory(client: &Client, reference: Option<&str>) -> Result<Output, CliError> {
    let (repos, worktrees) = repos_and_worktrees(client, reference)?;
    // The service decides what is unmanaged; the words for "created before Tadpole was
    // installed" come from the install date in its directory.
    let legacy = service_epochs(client)
        .map(|e| crate::install_epoch::legacy_reasons(&e, &worktrees))
        .unwrap_or_default();
    let text = render::inventory(&repos, &worktrees, &legacy);
    Ok(Output::ok(
        json!({ "repos": repos, "worktrees": worktrees }),
        text,
    ))
}

/// The ids of the candidates the service offers for removal: selectable and ready.
fn ready_ids(candidates: &[Value]) -> Vec<String> {
    candidates
        .iter()
        .filter(|c| c.get("selectable").and_then(Value::as_bool) == Some(true))
        .filter_map(|c| c.get("worktree"))
        .filter(|w| {
            w.get("cleanup")
                .and_then(|c| c.get("group"))
                .and_then(Value::as_str)
                == Some("ready_to_remove")
        })
        .map(|w| str_of(w, "id").to_string())
        .collect()
}

/// The `worktree_id`s of one list (`removed`, `skipped`, `failed`) of a `cleanup.remove` answer.
fn result_ids(answer: &Value, list: &str) -> Vec<String> {
    answer
        .get(list)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|r| str_of(r, "worktree_id").to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// `tadpole cleanup [<repo>] [--dry-run | --apply [--yes]]`.
///
/// Lists what the service offers, asks it for a dry run over the candidates it marks selectable
/// and ready, and shows that. Only with `--apply`, and only after the typed answer
/// `remove <n>` (or `--yes`), does it send the real request, carrying exactly the worktrees the
/// dry run said it would remove. The service keeps its own review of each worktree and
/// withdraws a removal whose worktree changed since the dry run. Branches stay.
pub fn cleanup(
    client: &Client,
    reference: Option<&str>,
    apply: bool,
    yes: bool,
    mut confirm: impl FnMut(&str, &str) -> Result<bool, CliError>,
) -> Result<Output, CliError> {
    let repo_id: Option<String> = match reference {
        Some(_) => Some(str_of(&resolve_repo(client, reference)?, "id").to_string()),
        None => None,
    };
    let params = match &repo_id {
        Some(id) => json!({ "repo_id": id }),
        None => json!({}),
    };
    let listed = client.call("cleanup.candidates", params)?;
    let candidates: Vec<Value> = listed
        .get("candidates")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut text = render::cleanup_list(&candidates);
    let ids = ready_ids(&candidates);
    let doc = |preview: Option<&Value>, result: Option<&Value>, applied: bool| {
        json!({
            "candidates": candidates, "preview": preview, "result": result, "applied": applied,
        })
    };
    if ids.is_empty() {
        text.push_str("\nNothing is ready to remove. Nothing was changed.");
        return Ok(Output::ok(doc(None, None, false), text));
    }
    let preview = client.call(
        "cleanup.remove",
        json!({ "worktree_ids": ids, "dry_run": true }),
    )?;
    text.push_str("\n\n");
    text.push_str(&render::cleanup_preview(&preview));
    let would = result_ids(&preview, "removed");
    // The hint keeps the repository the list was for: a bare `--apply` would cover every
    // enrolled repository.
    let scope = match &repo_id {
        Some(id) => format!(" {id}"),
        None => String::new(),
    };
    if !apply {
        text.push_str(&format!(
            "\nNothing was removed. To remove them, run `tadpole cleanup --apply{scope}`."
        ));
        return Ok(Output::ok(doc(Some(&preview), None, false), text));
    }
    if would.is_empty() {
        text.push_str("\nNothing would be removed, so nothing was changed.");
        return Ok(Output::ok(doc(Some(&preview), None, false), text));
    }
    // What the person confirms is on screen with the question: the list and the dry run are
    // part of it, and only the result follows once they answer.
    let mut shown_before = false;
    if !yes {
        let n = would.len();
        let phrase = format!("remove {n}");
        let question = format!(
            "\n{text}\n\n{n} worktree{} will be removed. Their branches stay. Type `{phrase}` to confirm: ",
            if n == 1 { "" } else { "s" }
        );
        if !confirm(&question, &phrase)? {
            text.push_str("\nNothing was changed.");
            return Ok(Output::ok(doc(Some(&preview), None, false), text));
        }
        shown_before = true;
    }
    let result = client.call(
        "cleanup.remove",
        json!({ "worktree_ids": would, "dry_run": false }),
    )?;
    if shown_before {
        text.clear();
    } else {
        text.push_str("\n\n");
    }
    text.push_str(&render::cleanup_result(&result));
    let mut out = Output::ok(doc(Some(&preview), Some(&result), true), text);
    // A removal Git refused or failed is not a success for a script (`&&`), whatever else
    // was removed. The details stay in the text and the JSON.
    if !result_ids(&result, "failed").is_empty() {
        out.code = exit::REFUSED;
    }
    Ok(out)
}

/// `tadpole settings [get [<repo>]]`. Reads only.
pub fn settings(client: &Client, reference: Option<&str>) -> Result<Output, CliError> {
    let repo = match reference {
        Some(_) => Some(resolve_repo(client, reference)?),
        None => None,
    };
    let params = match &repo {
        Some(r) => json!({ "repo_id": str_of(r, "id") }),
        None => json!({}),
    };
    let result = client.call("settings.get", params)?;
    let text = render::settings(&result, repo.as_ref());
    Ok(Output::ok(result, text))
}

/// `tadpole settings set inactivity_days <days|default> [--repo <repo>]`. The line was
/// checked when it was parsed; the service checks it again.
pub fn settings_set(
    client: &Client,
    key: &str,
    value: &str,
    reference: Option<&str>,
) -> Result<Output, CliError> {
    debug_assert_eq!(key, "inactivity_days");
    let days: Value = if value == "default" {
        Value::Null
    } else {
        json!(value.parse::<u64>().map_err(|_| {
            CliError::Usage(format!(
                "`inactivity_days` needs a whole number, got `{value}`."
            ))
        })?)
    };
    let (params, said) = match reference {
        Some(_) => {
            let repo = resolve_repo(client, reference)?;
            let said = match days.as_u64() {
                Some(d) => format!(
                    "{} now uses its own {d} days of inactivity.",
                    str_of(&repo, "display_name")
                ),
                None => format!(
                    "{} uses the app default again.",
                    str_of(&repo, "display_name")
                ),
            };
            (
                json!({"repo_override": {"repo_id": str_of(&repo, "id"), "inactivity_days": days}}),
                said,
            )
        }
        None => (
            json!({"app": {"inactivity_days": days}}),
            format!(
                "The app default is now {} days of inactivity.",
                days.as_u64().unwrap_or_default()
            ),
        ),
    };
    let result = client.call("settings.set", params)?;
    Ok(Output::ok(result, said))
}

/// The worktree a person means by `target`: its id, or its folder (the worktree's own root,
/// never a folder inside it). From `worktrees.list`.
fn find_worktree(client: &Client, target: &str) -> Result<Value, CliError> {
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

/// Why a previewed worktree must not be removed from here, or `None`. This is stricter than
/// the service on purpose: the command line only ever does the plain, unforced removal.
///
/// The reasons the person can act on come first (issue #543): local changes, commits at
/// risk, a commit on no branch, another repository inside. On a real Mac the service's
/// strict idle check is unknown for every worktree that is not clean, so its `blockers`
/// say `unavailable` for all of them; that blocker is still named, after the real reason.
/// It refuses in exactly the cases it did before; only the words changed.
fn remove_blocker(w: &Value, preview: &Value) -> Option<String> {
    if str_of(w, "kind") == "main" {
        return Some("This is the main checkout. It cannot be removed.".into());
    }
    let blockers: Vec<&str> = preview
        .get("blockers")
        .and_then(Value::as_array)
        .map(|b| b.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    // What is known to be at risk, and what could not be told.
    let mut found: Vec<String> = Vec::new();
    let mut unknown: Vec<String> = Vec::new();
    let local = preview.get("local_data").cloned().unwrap_or(Value::Null);
    for (key, what) in [
        ("staged_files", "staged"),
        ("unstaged_files", "unstaged"),
        ("untracked_files", "untracked"),
    ] {
        match local.get(key).and_then(Value::as_u64) {
            Some(0) => {}
            Some(n) => found.push(format!(
                "It has {n} {what} file{}.",
                if n == 1 { "" } else { "s" }
            )),
            None => unknown.push(format!(
                "Tadpole could not tell whether it has {what} files."
            )),
        }
    }
    match preview.get("commits_at_risk").and_then(Value::as_u64) {
        Some(0) => {}
        Some(n) => found.push(format!(
            "It has {n} commit{} that exist nowhere else.",
            if n == 1 { "" } else { "s" }
        )),
        // A detached HEAD: its commit may be on no branch, and how many is not counted.
        None if w.get("detached") == Some(&Value::Bool(true)) => {
            found.push("Its HEAD is not on a branch, so its commits may exist nowhere else.".into())
        }
        None => unknown.push("Tadpole could not tell whether it has commits at risk.".into()),
    }
    if preview
        .get("nested_repositories")
        .and_then(Value::as_array)
        .is_some_and(|n| !n.is_empty())
    {
        found.push("It contains another repository.".into());
    }
    let blocked = (!blockers.is_empty()).then(|| blockers.join(", "));
    match (found.is_empty(), blocked) {
        (false, Some(b)) => Some(format!(
            "{} It is also not removable now: {b}.",
            found.join(" ")
        )),
        (false, None) => Some(found.join(" ")),
        (true, Some(b)) => Some(format!("It is not removable now: {b}.")),
        (true, None) if !unknown.is_empty() => Some(unknown.join(" ")),
        (true, None) => None,
    }
}

/// `tadpole remove <path|id> [--yes]`: the plain removal of one worktree, after a dry run.
/// Never forced. Refuses before any real request when the preview shows a blocker, changes, a
/// commit at risk or a nested repository. The real request is sent only after the typed folder
/// name (or `--yes`). The branch stays.
pub fn remove(
    client: &Client,
    target: &str,
    yes: bool,
    mut confirm: impl FnMut(&str, &str) -> Result<bool, CliError>,
) -> Result<Output, CliError> {
    let w = find_worktree(client, target)?;
    let id = str_of(&w, "id").to_string();
    let path = str_of(&w, "path").to_string();
    if str_of(&w, "kind") == "main" {
        return Err(CliError::Refused {
            kind: "protected".into(),
            message: "This is the main checkout. It cannot be removed. Nothing was removed.".into(),
            details: Value::Null,
        });
    }
    let dry = client.call(
        "worktrees.remove",
        json!({ "worktree_id": id, "dry_run": true }),
    )?;
    let preview = dry.get("preview").cloned().unwrap_or(Value::Null);
    let shown = render::remove_preview(&path, &preview);
    if let Some(why) = remove_blocker(&w, &preview) {
        return Err(CliError::Refused {
            kind: "protected".into(),
            message: format!("{shown}\n{why} Nothing was removed."),
            details: json!({ "worktree_ids": [id] }),
        });
    }
    let name = Path::new(&path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.clone());
    if !yes {
        let question =
            format!("\n{shown}\nThe branch stays. Type `{name}` to remove this worktree: ");
        if !confirm(&question, &name)? {
            return Ok(Output::ok(
                json!({ "removed": false, "preview": preview, "result": null }),
                format!("{shown}\nNothing was changed."),
            ));
        }
    }
    let real = client.call(
        "worktrees.remove",
        json!({ "worktree_id": id, "dry_run": false }),
    )?;
    let result = real.get("result").cloned().unwrap_or(Value::Null);
    let status = str_of(&result, "status").to_string();
    let text = render::remove_result(&path, &result);
    let removed = status == "removed";
    let mut out = Output::ok(
        json!({ "removed": removed, "preview": preview, "result": result }),
        format!("{shown}\n{text}"),
    );
    if !removed {
        out.code = exit::REFUSED;
    }
    Ok(out)
}

/// One line of the doctor report.
pub(crate) struct Check {
    pub name: &'static str,
    /// `pass`, `warn` or `fail`.
    pub status: &'static str,
    pub detail: String,
}

impl Check {
    pub fn pass(name: &'static str, detail: String) -> Check {
        Check {
            name,
            status: "pass",
            detail,
        }
    }
    pub fn warn(name: &'static str, detail: String) -> Check {
        Check {
            name,
            status: "warn",
            detail,
        }
    }
    pub fn fail(name: &'static str, detail: String) -> Check {
        Check {
            name,
            status: "fail",
            detail,
        }
    }
}

fn doctor_output(
    checks: Vec<Check>,
    code: u8,
    restart: &crate::restart::Inputs,
    steps: &[crate::restart::Step],
) -> Output {
    // A step that is missing is something to look at, even when every check above passed.
    let code = if code == exit::OK && !steps.is_empty() {
        exit::ATTENTION
    } else {
        code
    };
    let ok = checks.iter().all(|c| c.status == "pass") && steps.is_empty();
    let mut lines: Vec<String> = checks
        .iter()
        .map(|c| {
            let mark = match c.status {
                "pass" => "ok  ",
                "warn" => "look",
                _ => "FAIL",
            };
            format!("[{mark}] {}: {}", c.name, c.detail)
        })
        .collect();
    lines.push(crate::restart::render(restart, steps));
    lines.push(if ok {
        "Everything checks out.".into()
    } else {
        "Something needs a look; see the lines above.".into()
    });
    let json = json!({
        "ok": ok,
        "checks": checks.iter().map(|c| json!({
            "name": c.name, "status": c.status, "detail": c.detail,
        })).collect::<Vec<_>>(),
        "after_restart": crate::restart::to_json(restart, steps),
    });
    Output {
        json,
        text: lines.join("\n"),
        code,
    }
}

/// Both the new and the older per-user data folder hold state: the service refuses to start
/// (it never opens a fresh registry while an old one exists) and `tadpole doctor` says why,
/// reading only the two folders. Not a check at all when the socket is not in the default
/// folder or when there is nothing older next to it.
fn unmoved_service_dir_check(socket: &std::path::Path) -> Option<Check> {
    let new = socket.parent()?;
    if new.file_name()? != "Tadpole" {
        return None;
    }
    let old = new.parent()?.join("Treepool"); // legacy-name: the data folder before the rename
    let has_state = |d: &std::path::Path| {
        ["registry.db", "installed_at", "epochs.json"]
            .iter()
            .any(|f| std::fs::symlink_metadata(d.join(f)).is_ok())
    };
    let old_meta = std::fs::symlink_metadata(&old).ok()?;
    if old_meta.is_dir() && !has_state(new) {
        return None; // the service moves it by itself at its next start
    }
    Some(Check::fail(
        "state",
        format!(
            "the service will not start: the older data folder {} and the new one {} both exist and neither was touched. Look at both, keep the one you want and move the other aside by hand.",
            old.display(),
            new.display()
        ),
    ))
}

pub fn doctor(
    client: &Client,
    path: Option<&std::ffi::OsStr>,
    shim_dir: Option<&str>,
    probe: &crate::restart::Probe,
) -> Result<Output, CliError> {
    let finish = |mut checks: Vec<Check>, code: u8, service: crate::restart::ServiceState| {
        if let Some(home) = probe.home.as_deref() {
            let dir = shim_dir.map(PathBuf::from).or_else(|| {
                crate::shim::path_dirs(path)
                    .into_iter()
                    .find(|d| d.join("git-shim.conf").is_file())
            });
            let shim = dir.map(|d| d.join("git"));
            checks.extend(crate::install_permissions::checks(home, shim.as_deref()));
            checks.extend(crate::setup::shell_inventory::write::doctor(home));
        }
        let code = if code == exit::OK && checks.iter().any(|c| c.status != "pass") {
            exit::ATTENTION
        } else {
            code
        };
        let unfinished = checks
            .iter()
            .any(|c| c.name == "unfinished" && c.status != "pass");
        let inputs = crate::restart::gather(probe, service, unfinished, path, shim_dir);
        let steps = crate::restart::steps(&inputs);
        doctor_output(checks, code, &inputs, &steps)
    };
    let status = match client.call("diagnostics.status", json!({})) {
        Ok(s) => s,
        Err(
            e @ (CliError::NotRunning { .. }
            | CliError::SocketDenied { .. }
            | CliError::Refused { .. }
            | CliError::Protocol(_)
            | CliError::NotAnswering { .. }),
        ) => {
            // Not running keeps its own code; any other answer is something doctor found.
            let code = match e {
                CliError::NotRunning { .. } | CliError::SocketDenied { .. } => e.exit_code(),
                _ => exit::ATTENTION,
            };
            // A service that accepts connections and does not answer is hung, not stopped:
            // the "After a restart" footer must give the same stop-then-start advice (#869).
            let service = match &e {
                CliError::NotAnswering { .. } => crate::restart::ServiceState::NotAnswering,
                _ => crate::restart::ServiceState::Stopped,
            };
            // The shim checks need no service, so they still run.
            let mut checks = vec![Check::fail("service", e.human())];
            // Also without the service: a start refused because the old data folder was not
            // moved (R1 change request 3, rule 6; 7.5) is explained here, in one line.
            checks.extend(unmoved_service_dir_check(client.socket()));
            checks.extend(crate::shim::doctor_checks(path, shim_dir));
            checks.extend(programs_check(probe.home.as_deref()));
            return Ok(finish(checks, code, service));
        }
        Err(e) => return Err(e),
    };
    let mut checks = Vec::new();
    let daemon = status.get("daemon").cloned().unwrap_or(Value::Null);
    checks.push(Check::pass(
        "service",
        format!(
            "running, version {}, process {}",
            str_of(&daemon, "version"),
            daemon.get("pid").and_then(Value::as_u64).unwrap_or(0)
        ),
    ));
    let api = str_of(&status, "api_version");
    checks.push(if api == API_VERSION {
        Check::pass("protocol", format!("{api}, same as this command"))
    } else {
        Check::fail(
            "protocol",
            format!(
                "service speaks `{api}`, this command speaks `{API_VERSION}`; update the older one"
            ),
        )
    });
    let registry_state = status
        .get("registry")
        .map(|r| str_of(r, "state"))
        .unwrap_or("");
    checks.push(if registry_state == "ok" {
        Check::pass("registry", "readable".into())
    } else {
        Check::fail(
            "registry",
            format!("state is `{registry_state}`; the service cannot rely on its records"),
        )
    });
    let volumes = status
        .get("volumes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let problems: Vec<String> = volumes
        .iter()
        .filter_map(|v| {
            let path = str_of(v, "mount_path");
            if v.get("online") != Some(&json!(true)) {
                Some(format!("{path} is offline"))
            } else if v.get("apfs") == Some(&json!(false)) {
                Some(format!("{path} is not APFS, so Tadpole cannot clone there"))
            } else {
                None
            }
        })
        .collect();
    checks.push(if problems.is_empty() {
        Check::pass("volumes", format!("{} online and usable", volumes.len()))
    } else {
        Check::warn("volumes", problems.join("; "))
    });
    match client.call("repos.list", json!({})) {
        Ok(list) => {
            let repos = repos_of(&list);
            let odd: Vec<String> = repos
                .iter()
                .filter(|r| str_of(r, "availability") != "available")
                .map(|r| {
                    format!(
                        "{} is {}",
                        str_of(r, "display_name"),
                        str_of(r, "availability").replace('_', " ")
                    )
                })
                .collect();
            checks.push(if odd.is_empty() {
                Check::pass(
                    "repositories",
                    format!("{} enrolled, all available", repos.len()),
                )
            } else {
                Check::warn("repositories", odd.join("; "))
            });
            checks.push(marker_check(&repos));
            checks.push(unfinished_check(&repos));
            checks.push(removals_check(&repos, &git_worktree_paths));
        }
        Err(e) => checks.push(Check::warn(
            "repositories",
            format!("could not list them: {}", e.human().replace('\n', " ")),
        )),
    }
    let attention = status
        .get("attention")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    checks.push(if attention.is_empty() {
        Check::pass("attention", "nothing waiting".into())
    } else {
        // One line per item, with the branch and path of the worktree instead of its id.
        // Names are looked up only when something needs them; a failed lookup falls back
        // to the ids.
        let worktrees = client
            .call("worktrees.list", json!({}))
            .ok()
            .and_then(|r| r.get("worktrees").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let repos = client
            .call("repos.list", json!({}))
            .map(|r| repos_of(&r))
            .unwrap_or_default();
        let mut lines = render::attention_lines(&attention, &repos, &worktrees);
        for repo in &repos {
            if str_of(repo, "management") == "enabled"
                && str_of(repo, "availability") == "available"
                && attention.iter().any(|a| {
                    str_of(a, "kind") == "missed_coverage"
                        && str_of(a, "repo_id") == str_of(repo, "id")
                })
            {
                if let Some(hint) = last_shim_decline(Path::new(str_of(repo, "common_dir"))) {
                    lines.push(format!(
                        "The shim in {} passed an add to plain Git because of {hint}",
                        str_of(repo, "display_name")
                    ));
                }
            }
        }
        Check::warn("attention", lines.join("\n        "))
    });
    // R1: the daemon could not move a repository's state from the older name (3, rule 2; 7.4).
    // It is reported as `daemon_trouble` for that repository; this line says what it means.
    let unmoved: Vec<String> = attention
        .iter()
        .filter(|a| str_of(a, "kind") == "daemon_trouble")
        .filter_map(|a| a.get("repo_id").and_then(Value::as_str))
        .map(str::to_owned)
        .collect();
    if !unmoved.is_empty() {
        let names = client
            .call("repos.list", json!({}))
            .map(|r| repos_of(&r))
            .unwrap_or_default();
        let named: Vec<String> = unmoved
            .iter()
            .map(|id| {
                names
                    .iter()
                    .find(|r| str_of(r, "id") == id)
                    .map_or_else(|| id.clone(), |r| str_of(r, "display_name").to_owned())
            })
            .collect();
        checks.push(Check::warn("state", format!(
                "{}: state from an older Tadpole was not moved to its new name (both exist, or the old one is not a plain directory). Nothing was changed and plain Git is used there; the service log says which folder.",
                named.join(", ")
            )));
    }
    // Read-only information, never a warning: when each date was set.
    if let Some(e) = service_epochs(client) {
        checks.push(Check::pass(
            "dates",
            crate::install_epoch::summary(&e).join("\n        "),
        ));
    }
    checks.extend(crate::shim::doctor_checks(path, shim_dir));
    checks.extend(programs_check(probe.home.as_deref()));
    let code = if checks.iter().all(|c| c.status == "pass") {
        exit::OK
    } else {
        exit::ATTENTION
    };
    Ok(finish(checks, code, crate::restart::ServiceState::Running))
}

/// Read at most the two capped v1 spool files, newest complete line first.
/// A requested path does not establish that Git completed the add.
fn last_shim_decline(common: &Path) -> Option<String> {
    use std::fs::{symlink_metadata, OpenOptions};
    use std::io::{Read, Seek, SeekFrom};
    use std::os::unix::fs::OpenOptionsExt;

    // Rotation precedes the append, so one final line can cross the cap.
    const MAX_LINE: usize = 2048;
    const MAX_READ: u64 = 256 * 1024 + MAX_LINE as u64;

    let state = common.join("tadpole");
    let dir = state.join("spool");
    if !common.is_absolute()
        || !symlink_metadata(&state).ok()?.is_dir()
        || !symlink_metadata(&dir).ok()?.is_dir()
    {
        return None;
    }
    ["events.jsonl", "events.old.jsonl"]
        .iter()
        .find_map(|name| {
            let mut file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(dir.join(name))
                .ok()?;
            let meta = file.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            let start = meta.len().saturating_sub(MAX_READ);
            file.seek(SeekFrom::Start(start)).ok()?;
            let mut bytes = Vec::new();
            file.take(MAX_READ).read_to_end(&mut bytes).ok()?;
            let mut lines = bytes.split(|b| *b == b'\n');
            if start > 0 {
                lines.next(); // The first line may start before the window.
            }
            lines.next_back(); // Ignore an incomplete final line.
            lines.rev().find_map(|line| {
                if line.len() >= MAX_LINE {
                    return None;
                }
                let event: Value = serde_json::from_slice(line).ok()?;
                if event["v"] != 1 || event["kind"] != "declined" {
                    return None;
                }
                decline_hint(&event)
            })
        })
}

fn decline_hint(event: &Value) -> Option<String> {
    let why = str_of(event, "why");
    let reason = match why {
        "injected_config_not_allowed" => "injected Git config outside the allowed list",
        "malformed_injected_config" => "incomplete or invalid injected Git config",
        "redirected_environment" => "a Git environment override",
        "unsupported_form" => "an unsupported worktree add form",
        _ => return None,
    };
    let mut hint = format!("{reason}.");
    if why == "injected_config_not_allowed" {
        // The spool is untrusted. Revalidate the name and quote the path for
        // display only. Neither field is a command or a filesystem input.
        if let Some(key) = tadpole_core::git::diagnostic_key_name(str_of(event, "key")) {
            hint.push_str(&format!(" The first rejected key was {key}."));
        }
        let path = str_of(event, "path");
        if Path::new(path).is_absolute() && path.len() <= 512 && !path.contains(char::is_control) {
            hint.push_str(&format!(" The requested worktree was {path:?}."));
            return Some(hint);
        }
    }
    hint.push_str(" The record does not identify the worktree.");
    Some(hint)
}

/// Does each available repository's marker file say what the registry says? The shim reads
/// only the marker, so a mismatch means the shim does not do what `tadpole status` shows.
fn marker_check(repos: &[Value]) -> Check {
    let mut checked = 0;
    let mut problems = Vec::new();
    for repo in repos {
        if str_of(repo, "availability") != "available" {
            continue;
        }
        let name = str_of(repo, "display_name");
        let want = str_of(repo, "management");
        let marker = Path::new(str_of(repo, "common_dir"))
            .join("tadpole")
            .join("enabled");
        checked += 1;
        match std::fs::read_to_string(&marker) {
            Ok(text) if text.trim() == want => {}
            Ok(text) => problems.push(format!(
                "{name}: the service says {want} but the marker says `{}`. Fix: `tadpole {} {name}` rewrites it",
                text.trim(),
                if want == "paused" { "pause" } else { "resume" }
            )),
            Err(_) => problems.push(format!(
                "{name}: the service says {want} but there is no marker, so the shim passes every create to plain Git. Fix: `tadpole resume {name}` writes it"
            )),
        }
    }
    if problems.is_empty() {
        Check::pass(
            "markers",
            format!("{checked} repository marker(s) match the service"),
        )
    } else {
        Check::warn("markers", problems.join("; "))
    }
}

/// Is a worktree creation stopped half-way in any available repository? Read from
/// the repository's own records, so it works with the service in any state. Tadpole
/// settles such a creation by itself; this says so, says what stopped it and says
/// how to have it done now.
/// A look-at-it line when the installed programs differ from the ones in the app (#259).
fn programs_check(home: Option<&Path>) -> Option<Check> {
    crate::setup::upgrade::programs_differ(home?).map(|detail| Check::warn("programs", detail))
}

fn unfinished_check(repos: &[Value]) -> Check {
    let mut lines = Vec::new();
    let mut checked = 0;
    for repo in repos {
        if str_of(repo, "availability") != "available" {
            continue;
        }
        checked += 1;
        let name = str_of(repo, "display_name");
        for u in tadpole_core::clone::recovery::unfinished_creations(Path::new(str_of(
            repo,
            "common_dir",
        ))) {
            lines.push(format!(
                "{name}: creating {} did not finish (operation {}{}). Tadpole finishes it, \
                 or takes it back without touching anything of yours, the next time a worktree \
                 is created in this repository or the service starts. If it holds files Tadpole \
                 did not write, it stays reported: remove them or restore them to what Git \
                 committed, and the next creation or service restart finishes it. To have it \
                 done now run `tadpole service stop` and then `tadpole service start`",
                u.worktree.display(),
                u.op_id,
                u.cause
                    .map(|c| format!("; it stopped because: {c}"))
                    .unwrap_or_default()
            ));
        }
    }
    if lines.is_empty() {
        Check::pass(
            "unfinished",
            format!("no half-made worktree in {checked} repository(ies)"),
        )
    } else {
        Check::warn("unfinished", lines.join("\n        "))
    }
}

/// Is a removal begun and never closed in any available repository? Read from the
/// repository's removal journal, then settled from the real state, read-only (issues #529
/// and #542): for each open `Intent` with a recorded path, Git's own list (`git worktree
/// list`, run here) and the disk say what the removal left. Nothing is closed, repaired or
/// deleted. A removal Git finished (not listed, folder gone) is counted, not warned about;
/// every other one is reported with what is known, and "unknown" is never "finished".
fn removals_check(repos: &[Value], list: &dyn Fn(&Path) -> Option<Vec<PathBuf>>) -> Check {
    use tadpole_core::clone::removals::{
        absent_is_vouched, folder_present, observe, open_removals, Observed,
    };
    let mut lines = Vec::new();
    let mut checked = 0;
    let mut finished = 0;
    for repo in repos {
        if str_of(repo, "availability") != "available" {
            continue;
        }
        checked += 1;
        let name = str_of(repo, "display_name");
        let common = Path::new(str_of(repo, "common_dir"));
        let found = open_removals(common);
        if let Some(why) = found.unreadable {
            lines.push(format!(
                "{name}: the removal journal could not be read ({why}); nothing was changed"
            ));
        }
        if found.damaged_lines > 0 {
            lines.push(format!(
                "{name}: {} line(s) of the removal journal could not be read, so an unfinished \
                 removal may not be listed here. Doctor did not change anything. Run `git \
                 worktree list` in the repository; if a worktree you removed is still listed, \
                 or its folder is still there, check its files before removing it again",
                found.damaged_lines
            ));
        }
        // Git's list, read once per repository and only when something is open.
        let mut listed: Option<Option<Vec<PathBuf>>> = None;
        for r in found.open {
            let id = &r.op_id;
            let Some(path) = &r.path else {
                lines.push(format!(
                    "{name}: a removal (the path was not recorded) was begun and never recorded \
                     as finished (operation {id}). It may be running now, or it stopped \
                     part-way, so a folder may be partly deleted. Doctor did not change \
                     anything. Run `git worktree list` in the repository; if a worktree you \
                     removed is still listed, check its files before removing it again"
                ));
                continue;
            };
            let paths = listed.get_or_insert_with(|| {
                let primary = Path::new(str_of(repo, "primary_path"));
                list(if primary.is_dir() { primary } else { common })
            });
            let still_listed = paths
                .as_ref()
                .map(|ps| ps.iter().any(|p| same_place(p, path)));
            let shown = path.display();
            let folder = folder_present(path);
            // Nothing at the path is only "gone" when the disk it was on is known to be
            // attached (the same evidence reconcile asks); otherwise its files may still be
            // on a disk that is not connected, and that is never "finished".
            if let (Some(false), Some(listed)) = (folder, still_listed) {
                if !absent_is_vouched(path) {
                    let git = if listed {
                        "Git still lists it"
                    } else {
                        "Git no longer lists it"
                    };
                    lines.push(format!(
                        "{name}: removing {shown} was begun and never recorded as finished \
                         (operation {id}). Nothing is at that path now and {git}, but doctor \
                         cannot tell that the disk it was on is attached, so its files may \
                         still be on a disk that is not connected. Doctor did not change \
                         anything. Attach that disk and run `tadpole doctor` again, or check \
                         with `git worktree list` in the repository"
                    ));
                    continue;
                }
            }
            let line = match observe(still_listed, folder) {
                Observed::Gone => {
                    finished += 1;
                    continue;
                }
                Observed::Listed => format!(
                    "{name}: removing {shown} was begun and never recorded as finished \
                     (operation {id}). Git still lists it and its folder is there. The removal \
                     may be running now, or it stopped part-way, so the folder may be partly \
                     deleted. Doctor did not change anything. Check its files before removing \
                     it again, and run `git worktree list` in the repository to see it"
                ),
                Observed::Partly {
                    still_listed: false,
                } => format!(
                    "{name}: removing {shown} stopped part-way (operation {id}). Git no longer \
                     lists it, but its folder is still at {shown} and may hold some of its \
                     files. Doctor did not change anything. Look in the folder and keep what \
                     you need before you delete it yourself; `git worktree list` in the \
                     repository no longer shows it"
                ),
                Observed::Partly { still_listed: true } => format!(
                    "{name}: removing {shown} stopped part-way, or is still running \
                     (operation {id}). Its folder is gone but Git still lists it. Doctor did not \
                     change anything. Run `git worktree list` in the repository to see the entry"
                ),
                Observed::Unknown => format!(
                    "{name}: removing {shown} was begun and never recorded as finished \
                     (operation {id}). Git's list or the folder could not be read, so it may be \
                     running now, or it stopped part-way and the folder may be partly deleted. \
                     Doctor did not change anything. Run `git worktree list` in the repository; \
                     if the worktree is still listed, check its files before removing it again"
                ),
            };
            lines.push(line);
        }
    }
    let settled = match finished {
        0 => String::new(),
        n => format!(
            "; {n} removal(s) the journal left open are finished (Git no longer lists them and \
             their folders are gone)"
        ),
    };
    if lines.is_empty() {
        Check::pass(
            "removals",
            format!("no unfinished removal in {checked} repository(ies){settled}"),
        )
    } else {
        Check::warn("removals", lines.join("\n        "))
    }
}

/// The worktree paths Git lists for the repository at `cwd`, or `None` when Git cannot say.
/// Plain `/usr/bin/git`, as the service runs it; read-only.
fn git_worktree_paths(cwd: &Path) -> Option<Vec<PathBuf>> {
    tadpole_core::git::Git::new()
        .worktree_list(cwd)
        .ok()
        .map(|ws| ws.into_iter().map(|w| w.path).collect())
}

/// The same path, spelled the same or resolving to the same place.
fn same_place(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (std::fs::canonicalize(a), std::fs::canonicalize(b)),
            (Ok(x), Ok(y)) if x == y
        )
}

pub fn coverage(client: &Client) -> Result<Output, CliError> {
    let result = client.call("diagnostics.status", json!({}))?;
    // The text leaves out programs that are not installed; `--json` is the service's answer as it is.
    let text = render::coverage_report(&crate::launchers::hide_not_installed(
        &result,
        &crate::launchers::RealHost::PASSIVE,
    ));
    Ok(Output::ok(result, text))
}

#[cfg(test)]
mod unfinished_tests {
    use super::*;

    fn repo(common: &Path) -> Value {
        json!({"availability": "available", "display_name": "demo", "common_dir": common})
    }

    #[test]
    fn a_creation_a_dead_process_left_is_reported_with_its_cause_and_the_command() {
        let tmp = tempfile::tempdir().unwrap();
        let common = tmp.path();
        let state = common.join("tadpole");
        std::fs::create_dir_all(state.join("ops")).unwrap();
        std::fs::create_dir_all(state.join("failures")).unwrap();
        // The owner's process id does not exist.
        let op = "3fffffe-18ef60addf1c93f0-0";
        std::fs::write(
            state.join("ops").join(op),
            b"worktree\0/w/tadpole-159\0staging\0/w/.tadpole-stage-x\0kind\0create\0",
        )
        .unwrap();
        std::fs::write(
            state.join("failures").join(op),
            "git worktree exited 255: fatal: cannot lock ref",
        )
        .unwrap();
        let c = unfinished_check(&[repo(common)]);
        assert_eq!(c.status, "warn");
        assert!(
            c.detail
                .contains("demo: creating /w/tadpole-159 did not finish"),
            "{}",
            c.detail
        );
        assert!(c.detail.contains(op), "{}", c.detail);
        assert!(c.detail.contains("cannot lock ref"), "{}", c.detail);
        assert!(
            c.detail
                .contains("`tadpole service stop` and then `tadpole service start`"),
            "{}",
            c.detail
        );
    }

    #[test]
    fn nothing_unfinished_passes() {
        let tmp = tempfile::tempdir().unwrap();
        let c = unfinished_check(&[repo(tmp.path())]);
        assert_eq!(c.status, "pass");
    }

    #[test]
    fn a_creation_whose_process_is_alive_is_not_reported() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path().join("tadpole/ops");
        std::fs::create_dir_all(&ops).unwrap();
        // A running process owns it (a start time in the far future cannot be
        // "recycled").
        let child =
            crate::test_child::TestChild::spawn(std::process::Command::new("/bin/sleep").arg("30"));
        let live = format!("{:x}-ffffffffffffffffffff-0", child.id());
        std::fs::write(
            ops.join(&live),
            b"worktree\0/w/x\0staging\0/w/.tadpole-stage-y\0kind\0create\0",
        )
        .unwrap();
        let c = unfinished_check(&[repo(tmp.path())]);
        drop(child);
        assert_eq!(c.status, "pass", "{}", c.detail);
    }

    #[test]
    fn an_open_removal_is_reported_with_its_path_and_nothing_is_repaired() {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("tadpole");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(
            state.join("removals.log"),
            "a\tremove\tintent\na\tremove\tdone\nb\tforce-remove\tintent\n",
        )
        .unwrap();
        std::fs::write(state.join("removals.paths"), "a\t/w/done\nb\t/w/stuck\n").unwrap();
        let before = std::fs::read(state.join("removals.log")).unwrap();
        let c = removals_check(&[repo(tmp.path())], &no_list);
        assert_eq!(c.name, "removals");
        assert_eq!(c.status, "warn");
        assert!(c.detail.contains("demo: removing /w/stuck"), "{}", c.detail);
        assert!(c.detail.contains("(operation b)"), "{}", c.detail);
        assert!(c.detail.contains("git worktree list"), "{}", c.detail);
        assert!(!c.detail.contains("/w/done"), "{}", c.detail);
        assert_eq!(std::fs::read(state.join("removals.log")).unwrap(), before);
    }

    #[test]
    fn an_open_removal_from_an_older_log_is_reported_without_a_path() {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("tadpole");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(state.join("removals.log"), "old-1\tremove\tintent\n").unwrap();
        let c = removals_check(&[repo(tmp.path())], &no_list);
        assert_eq!(c.status, "warn");
        assert!(c.detail.contains("demo: a removal"), "{}", c.detail);
        assert!(c.detail.contains("path was not recorded"), "{}", c.detail);
        assert!(c.detail.contains("old-1"), "{}", c.detail);
    }

    #[test]
    fn closed_removals_and_no_journal_pass() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(removals_check(&[repo(tmp.path())], &no_list).status, "pass");
        let state = tmp.path().join("tadpole");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(
            state.join("removals.log"),
            "a\tremove\tintent\na\tremove\tundone\n",
        )
        .unwrap();
        assert_eq!(removals_check(&[repo(tmp.path())], &no_list).status, "pass");
    }

    #[test]
    fn an_unreadable_journal_is_a_look_not_a_pass() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("tadpole/removals.log")).unwrap();
        let c = removals_check(&[repo(tmp.path())], &no_list);
        assert_eq!(c.status, "warn");
        assert!(c.detail.contains("could not be read"), "{}", c.detail);
    }

    /// Issue #531 F9: a journal line that cannot be read may have been an `intent`, so it
    /// is a warning, never "no unfinished removal".
    #[test]
    fn a_damaged_journal_line_is_a_warning_not_a_pass() {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("tadpole");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(
            state.join("removals.log"),
            b"a\tremove\tintent\na\tremove\tdone\n\xffb\tremove\tintent\n",
        )
        .unwrap();
        let before = std::fs::read(state.join("removals.log")).unwrap();
        let c = removals_check(&[repo(tmp.path())], &no_list);
        assert_eq!(c.status, "warn", "{}", c.detail);
        assert!(
            c.detail
                .contains("demo: 1 line(s) of the removal journal could not be read"),
            "{}",
            c.detail
        );
        assert!(
            c.detail.contains("Doctor did not change anything"),
            "{}",
            c.detail
        );
        assert_eq!(std::fs::read(state.join("removals.log")).unwrap(), before);
    }

    /// Git's listing could not be read: what an open removal looked like before #542.
    fn no_list(_: &Path) -> Option<Vec<PathBuf>> {
        None
    }

    /// An open `remove` Intent for `wt` (operation `op`) in a repository at `tmp`.
    fn open_intent(tmp: &Path, op: &str, wt: &Path) {
        let state = tmp.join("tadpole");
        std::fs::create_dir_all(&state).unwrap();
        let mut log = std::fs::read_to_string(state.join("removals.log")).unwrap_or_default();
        log.push_str(&format!("{op}\tremove\tintent\n"));
        std::fs::write(state.join("removals.log"), log).unwrap();
        let mut paths = std::fs::read_to_string(state.join("removals.paths")).unwrap_or_default();
        paths.push_str(&format!("{op}\t{}\n", wt.display()));
        std::fs::write(state.join("removals.paths"), paths).unwrap();
    }

    /// Issue #542 (KILL-3): the service was killed after Git removed the worktree and
    /// before the closing line. Git no longer lists it and the folder is gone: finished.
    #[test]
    fn an_open_removal_git_finished_is_settled_as_finished_and_not_warned_about() {
        let tmp = tempfile::tempdir().unwrap();
        let gone = tmp.path().join("wts/k3");
        std::fs::create_dir_all(tmp.path().join("wts/k1")).unwrap(); // the disk is there
        open_intent(tmp.path(), "k3-op", &gone);
        let before = std::fs::read(tmp.path().join("tadpole/removals.log")).unwrap();
        let c = removals_check(&[repo(tmp.path())], &|_| Some(Vec::new()));
        assert_eq!(c.status, "pass", "{}", c.detail);
        assert!(c.detail.contains("1 removal"), "{}", c.detail);
        assert!(c.detail.contains("finished"), "{}", c.detail);
        // Read-only: doctor writes no closing line.
        assert_eq!(
            std::fs::read(tmp.path().join("tadpole/removals.log")).unwrap(),
            before
        );
    }

    /// Issue #542 (KILL-2): killed before Git acted, then removed by a later retry. The
    /// first Intent stays open in the log, but Git and the disk say the worktree is gone.
    #[test]
    fn an_open_removal_a_later_retry_finished_is_not_warned_about() {
        let tmp = tempfile::tempdir().unwrap();
        let k2 = tmp.path().join("wts/k2");
        std::fs::create_dir_all(tmp.path().join("wts/k1")).unwrap(); // the disk is there
        open_intent(tmp.path(), "first", &k2);
        open_intent(tmp.path(), "retry", &k2);
        let log = tmp.path().join("tadpole/removals.log");
        let mut text = std::fs::read_to_string(&log).unwrap();
        text.push_str("retry\tremove\tdone\n");
        std::fs::write(&log, text).unwrap();
        let c = removals_check(&[repo(tmp.path())], &|_| Some(Vec::new()));
        assert_eq!(c.status, "pass", "{}", c.detail);
    }

    /// Issue #529: Git still lists the worktree. The line says the folder may be partly
    /// deleted, and that it was doctor that changed nothing.
    #[test]
    fn an_open_removal_git_still_lists_says_the_folder_may_be_partly_deleted() {
        let tmp = tempfile::tempdir().unwrap();
        let wt = tmp.path().join("wts/k2");
        std::fs::create_dir_all(&wt).unwrap();
        open_intent(tmp.path(), "k2-op", &wt);
        let listed = wt.clone();
        let c = removals_check(&[repo(tmp.path())], &move |_| Some(vec![listed.clone()]));
        assert_eq!(c.status, "warn");
        assert!(!c.detail.contains("Nothing was changed"), "{}", c.detail);
        assert!(c.detail.contains("may be partly deleted"), "{}", c.detail);
        assert!(c.detail.contains("Git still lists it"), "{}", c.detail);
        assert!(
            c.detail.contains("Doctor did not change anything"),
            "{}",
            c.detail
        );
        assert!(c.detail.contains("(operation k2-op)"), "{}", c.detail);
    }

    /// Issue #528: Git stopped part-way. It no longer lists the worktree but the folder is
    /// still there, so the leftover files are named here and never dropped silently.
    #[test]
    fn a_folder_git_no_longer_lists_is_reported_as_partly_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let wt = tmp.path().join("wts/ro");
        std::fs::create_dir_all(wt.join("cache")).unwrap();
        open_intent(tmp.path(), "ro-op", &wt);
        let c = removals_check(&[repo(tmp.path())], &|_| Some(Vec::new()));
        assert_eq!(c.status, "warn");
        assert!(c.detail.contains("stopped part-way"), "{}", c.detail);
        assert!(c.detail.contains("Git no longer lists it"), "{}", c.detail);
        assert!(
            c.detail.contains(&format!("still at {}", wt.display())),
            "{}",
            c.detail
        );
        assert!(!c.detail.contains("Nothing was changed"), "{}", c.detail);
    }

    #[test]
    fn a_worktree_git_still_lists_whose_folder_is_gone_is_reported() {
        let tmp = tempfile::tempdir().unwrap();
        let wt = tmp.path().join("wts/half");
        std::fs::create_dir_all(tmp.path().join("wts/other")).unwrap(); // the disk is there
        open_intent(tmp.path(), "half-op", &wt);
        let listed = wt.clone();
        let c = removals_check(&[repo(tmp.path())], &move |_| Some(vec![listed.clone()]));
        assert_eq!(c.status, "warn");
        assert!(c.detail.contains("folder is gone"), "{}", c.detail);
        assert!(c.detail.contains("Git still lists it"), "{}", c.detail);
    }

    /// Review of #542: a worktree on a disk that is not attached. Git no longer lists it
    /// and nothing is at its path, but the parent is gone (or an empty mount-point folder),
    /// so nothing vouches that the files are gone. It is reported, never settled.
    #[test]
    fn a_removal_whose_disk_may_not_be_attached_is_not_settled_as_finished() {
        let tmp = tempfile::tempdir().unwrap();
        for (op, wt) in [
            ("unplugged", tmp.path().join("Volumes/X/wt")),
            ("empty-mount", tmp.path().join("mnt/wt")),
        ] {
            open_intent(tmp.path(), op, &wt);
        }
        std::fs::create_dir_all(tmp.path().join("mnt")).unwrap();
        let c = removals_check(&[repo(tmp.path())], &|_| Some(Vec::new()));
        assert_eq!(c.status, "warn", "{}", c.detail);
        assert!(
            !c.detail.contains("finished (Git no longer"),
            "{}",
            c.detail
        );
        for op in ["unplugged", "empty-mount"] {
            assert!(
                c.detail.contains(&format!("(operation {op})")),
                "{}",
                c.detail
            );
        }
        assert!(
            c.detail
                .contains("cannot tell that the disk it was on is attached"),
            "{}",
            c.detail
        );
        assert!(c.detail.contains("Git no longer lists it"), "{}", c.detail);
        assert!(!c.detail.contains("Nothing was changed"), "{}", c.detail);
    }

    /// Git's list could not be read: the removal stays reported, worded honestly.
    #[test]
    fn an_open_removal_with_an_unreadable_listing_stays_reported_without_nothing_was_changed() {
        let tmp = tempfile::tempdir().unwrap();
        let gone = tmp.path().join("wts/k3");
        open_intent(tmp.path(), "k3-op", &gone);
        let c = removals_check(&[repo(tmp.path())], &no_list);
        assert_eq!(c.status, "warn");
        assert!(!c.detail.contains("Nothing was changed"), "{}", c.detail);
        assert!(c.detail.contains("may be partly deleted"), "{}", c.detail);
        assert!(
            c.detail.contains("Doctor did not change anything"),
            "{}",
            c.detail
        );
    }

    /// The unreadable-journal line keeps its wording (#529 acceptance).
    #[test]
    fn the_unreadable_journal_line_is_worded_as_before() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("tadpole/removals.log")).unwrap();
        let c = removals_check(&[repo(tmp.path())], &no_list);
        assert!(
            c.detail
                .starts_with("demo: the removal journal could not be read ("),
            "{}",
            c.detail
        );
        assert!(c.detail.ends_with("); nothing was changed"), "{}", c.detail);
    }

    #[test]
    fn a_repository_that_is_not_available_is_not_read() {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("tadpole");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(state.join("removals.log"), "a\tremove\tintent\n").unwrap();
        let r = json!({"availability": "volume_offline", "display_name": "demo", "common_dir": tmp.path()});
        assert_eq!(removals_check(&[r], &no_list).status, "pass");
    }
}
