//! The commands. Each one is a few RPC calls and a rendering; none touches a repository.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::client::{Client, API_VERSION};
use crate::error::{exit, CliError};
use crate::render;

/// What a command produced: the document for `--json`, the text for people, the exit code.
pub struct Output {
    pub json: Value,
    pub text: String,
    pub code: u8,
}

impl Output {
    fn ok(json: Value, text: String) -> Output {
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
fn absolute(path: &str) -> Result<PathBuf, CliError> {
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
    if let Some(repo) = repo_of_worktree_path(client, &repos, &wanted) {
        return Ok(repo);
    }
    Err(not_found(&format!(
        "a repository containing {}. Run `treepool inventory` to list them or `treepool enroll` to add one",
        given.display()
    )))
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
    let repo = resolve_repo(client, reference)?;
    let result = client.call("repos.pause", json!({ "repo_id": str_of(&repo, "id") }))?;
    let name = str_of(&repo, "display_name");
    let text = format!(
        "Paused {name}. New worktrees there use plain Git until you run `treepool resume {name}`.\nExisting worktrees are untouched."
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

pub fn release(client: &Client, reference: Option<&str>) -> Result<Output, CliError> {
    let repo = resolve_repo(client, reference)?;
    let result = client.call("repos.remove", json!({ "repo_id": str_of(&repo, "id") }))?;
    let name = str_of(&repo, "display_name");
    let count = result
        .get("released_worktrees")
        .and_then(Value::as_u64)
        .map(|c| c.to_string())
        .unwrap_or_else(|| "unknown".into());
    let text = format!(
        "Released {name}: Tadpole no longer manages it ({count} worktrees released).\nNothing was deleted. Git works on the repository exactly as before."
    );
    Ok(Output::ok(result, text))
}

pub fn status(client: &Client) -> Result<Output, CliError> {
    let result = client.call("diagnostics.status", json!({}))?;
    let text = render::status(&result);
    Ok(Output::ok(result, text))
}

pub fn inventory(client: &Client, reference: Option<&str>) -> Result<Output, CliError> {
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
    let text = render::inventory(&repos, &worktrees);
    Ok(Output::ok(
        json!({ "repos": repos, "worktrees": worktrees }),
        text,
    ))
}

/// One line of the doctor report.
struct Check {
    name: &'static str,
    /// `pass`, `warn` or `fail`.
    status: &'static str,
    detail: String,
}

fn doctor_output(checks: Vec<Check>, code: u8) -> Output {
    let ok = checks.iter().all(|c| c.status == "pass");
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
    });
    Output {
        json,
        text: lines.join("\n"),
        code,
    }
}

pub fn doctor(client: &Client) -> Result<Output, CliError> {
    let status = match client.call("diagnostics.status", json!({})) {
        Ok(s) => s,
        Err(
            e @ (CliError::NotRunning { .. }
            | CliError::SocketDenied { .. }
            | CliError::Refused { .. }
            | CliError::Protocol(_)),
        ) => {
            // Not running keeps its own code; any other answer is something doctor found.
            let code = match e {
                CliError::NotRunning { .. } | CliError::SocketDenied { .. } => e.exit_code(),
                _ => exit::ATTENTION,
            };
            let check = Check {
                name: "service",
                status: "fail",
                detail: e.human(),
            };
            return Ok(doctor_output(vec![check], code));
        }
        Err(e) => return Err(e),
    };
    let mut checks = Vec::new();
    let daemon = status.get("daemon").cloned().unwrap_or(Value::Null);
    checks.push(Check {
        name: "service",
        status: "pass",
        detail: format!(
            "running, version {}, process {}",
            str_of(&daemon, "version"),
            daemon.get("pid").and_then(Value::as_u64).unwrap_or(0)
        ),
    });
    let api = str_of(&status, "api_version");
    checks.push(if api == API_VERSION {
        Check {
            name: "protocol",
            status: "pass",
            detail: format!("{api}, same as this command"),
        }
    } else {
        Check {
            name: "protocol",
            status: "fail",
            detail: format!(
                "service speaks `{api}`, this command speaks `{API_VERSION}`; update the older one"
            ),
        }
    });
    let registry_state = status
        .get("registry")
        .map(|r| str_of(r, "state"))
        .unwrap_or("");
    checks.push(if registry_state == "ok" {
        Check {
            name: "registry",
            status: "pass",
            detail: "readable".into(),
        }
    } else {
        Check {
            name: "registry",
            status: "fail",
            detail: format!("state is `{registry_state}`; the service cannot rely on its records"),
        }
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
        Check {
            name: "volumes",
            status: "pass",
            detail: format!("{} online and usable", volumes.len()),
        }
    } else {
        Check {
            name: "volumes",
            status: "warn",
            detail: problems.join("; "),
        }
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
                Check {
                    name: "repositories",
                    status: "pass",
                    detail: format!("{} enrolled, all available", repos.len()),
                }
            } else {
                Check {
                    name: "repositories",
                    status: "warn",
                    detail: odd.join("; "),
                }
            });
        }
        Err(e) => checks.push(Check {
            name: "repositories",
            status: "warn",
            detail: format!("could not list them: {}", e.human().replace('\n', " ")),
        }),
    }
    let attention = status
        .get("attention")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    checks.push(if attention.is_empty() {
        Check {
            name: "attention",
            status: "pass",
            detail: "nothing waiting".into(),
        }
    } else {
        Check {
            name: "attention",
            status: "warn",
            detail: attention
                .iter()
                .map(render::attention_line)
                .collect::<Vec<_>>()
                .join("; "),
        }
    });
    let code = if checks.iter().all(|c| c.status == "pass") {
        exit::OK
    } else {
        exit::ATTENTION
    };
    Ok(doctor_output(checks, code))
}
