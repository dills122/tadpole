//! `tadpole doctor`: runs the checks and puts them in one report.
//!
//! When the service does not answer, the checks that do not need it still run. A check that did
//! not pass, or a step still to do after a restart, turns exit code 0 into "attention"; a service
//! that is not running keeps its own code.
//!
//! `setup` runs this command, and this command asks `setup` whether the installed programs and
//! the shell files are as they should be. The two modules used each other before this file was
//! split off.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::repo_checks::{git_worktree_paths, marker_check, removals_check, unfinished_check};
use super::shim_decline::last_shim_decline;
use super::show::service_epochs;
use super::{repos_of, str_of, Check, Output};
use crate::client::{Client, API_VERSION};
use crate::error::{exit, CliError};
use crate::render;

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

/// A look-at-it line when the installed programs differ from the ones in the app (#259).
fn programs_check(home: Option<&Path>) -> Option<Check> {
    crate::setup::upgrade::programs_differ(home?).map(|detail| Check::warn("programs", detail))
}
