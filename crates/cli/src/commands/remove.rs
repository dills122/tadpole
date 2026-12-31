//! `tadpole remove`: the plain removal of one worktree.
//!
//! Never forced: the requests here carry the worktree's id and whether it is a dry run, nothing
//! else. `remove_blocker` judges the dry run before the question, and is stricter than the
//! service on purpose: a number of files or commits the dry run could not give is a reason to
//! refuse. Ignored files are no reason to refuse here: the preview counts them and they go with
//! the worktree. The real request needs the typed folder name, or `--yes`.

use std::path::Path;

use serde_json::{json, Value};

use super::find::find_worktree;
use super::{str_of, Output};
use crate::client::Client;
use crate::error::{exit, CliError};
use crate::render;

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
