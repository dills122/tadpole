//! `tadpole cleanup`: removes the worktrees the service says are ready.
//!
//! The order in `cleanup` is the safeguard: the candidates, a dry run over the ready ones, the
//! person's answer (or `--yes`), the real request. Without `--apply` it ends after the dry run.
//! The real request carries the ids the dry run named (`would`), not the ones it was asked about
//! (`ids`).

use serde_json::{json, Value};

use super::find::resolve_repo;
use super::{str_of, Output};
use crate::client::Client;
use crate::error::{exit, CliError};
use crate::render;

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
