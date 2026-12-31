//! Changes one thing through the service: `enroll`, `pause`, `resume` and `settings set`.
//! `settings` only reads, and is kept beside the command that sets.
//!
//! `pause` without a running service has an error of its own (#631): the repository is then not
//! paused, and the shim goes on taking over new worktrees.

use serde_json::{json, Value};

use super::find::{absolute, resolve_repo};
use super::{str_of, Output};
use crate::client::Client;
use crate::error::CliError;
use crate::render;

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
