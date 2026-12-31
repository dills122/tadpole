//! The commands that only read: `status`, `inventory`, `space` and `coverage`.
//!
//! The text is not always the `--json` document in words. `status` and `coverage` leave out
//! programs that are not installed, and `status` and `inventory` use the dates the service wrote
//! beside its socket (`service_epochs`), which the document does not have.

use serde_json::{json, Value};

use super::find::resolve_repo;
use super::{repos_of, str_of, Output};
use crate::client::Client;
use crate::error::CliError;
use crate::render;

/// The install date and each repository's "managed since", as the service wrote them next
/// to its registry. The wire has no field for them, so this is text only.
pub(super) fn service_epochs(client: &Client) -> Option<crate::install_epoch::Epochs> {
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

pub fn coverage(client: &Client) -> Result<Output, CliError> {
    let result = client.call("diagnostics.status", json!({}))?;
    // The text leaves out programs that are not installed; `--json` is the service's answer as it is.
    let text = render::coverage_report(&crate::launchers::hide_not_installed(
        &result,
        &crate::launchers::RealHost::PASSIVE,
    ));
    Ok(Output::ok(result, text))
}
