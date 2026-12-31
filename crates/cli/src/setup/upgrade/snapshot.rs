//! What is true of the installation, taken before an upgrade and compared after it.
//!
//! It starts from the service's list of repositories. When the service cannot be asked there is no
//! snapshot, and the comparison afterwards is left out; `freeze_problems` then finds nothing
//! either.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::setup::steps_files::sha_of;

/// What was true of the installation before the upgrade, to compare with afterwards.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub repos: Option<u64>,
    pub worktrees: Option<u64>,
    /// The bytes of the service's `installed_at` file.
    pub installed_at: Option<String>,
    /// Each enrolled repository's `tadpole/` marker files, by path, with their sha256.
    pub markers: BTreeMap<String, String>,
}

impl Snapshot {
    pub(super) fn to_json(&self) -> Value {
        json!({"repos": self.repos, "worktrees": self.worktrees,
               "installed_at": self.installed_at, "markers": self.markers})
    }
    pub(super) fn from_json(v: &Value) -> Snapshot {
        Snapshot {
            repos: v.get("repos").and_then(Value::as_u64),
            worktrees: v.get("worktrees").and_then(Value::as_u64),
            installed_at: v
                .get("installed_at")
                .and_then(Value::as_str)
                .map(str::to_string),
            markers: v
                .get("markers")
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    /// What differs between this (before) and `after`, in plain words. Counts are compared only
    /// when both sides have them.
    pub(super) fn differences(&self, after: &Snapshot) -> Vec<String> {
        let mut out = Vec::new();
        for (what, a, b) in [
            ("repositories", self.repos, after.repos),
            ("worktrees", self.worktrees, after.worktrees),
        ] {
            if let (Some(a), Some(b)) = (a, b) {
                if a != b {
                    out.push(format!("the number of {what} was {a} and is now {b}"));
                }
            }
        }
        if self.installed_at.is_some() && self.installed_at != after.installed_at {
            out.push("the service's `installed_at` record changed".into());
        }
        for (path, sha) in &self.markers {
            if after.markers.get(path) != Some(sha) {
                out.push(format!("the repository marker {path} changed"));
            }
        }
        out
    }
}

/// What the service and the repositories say. The real one asks the running service; tests
/// use a fake.
pub trait Upgrader {
    /// Reasons not to start now: a creation that did not finish (a `git worktree add` still
    /// running leaves exactly that record until it is done).
    fn freeze_problems(&self) -> Vec<String>;
    /// The numbers and records to compare. `None` when the service cannot be asked.
    fn snapshot(&self) -> Option<Snapshot>;
    /// `tadpole doctor` lines that are failing (not the ones that only ask for a look).
    fn doctor_failures(&self) -> Vec<String>;
}

// ---- the real thing ---------------------------------------------------------------------------

/// The real service and repositories. Only `main.rs` builds it; tests never do.
pub struct RealUpgrader<'a> {
    pub client: &'a crate::client::Client,
    pub home: Option<PathBuf>,
}

impl RealUpgrader<'_> {
    fn repos(&self) -> Option<Vec<Value>> {
        let result = self.client.call("repos.list", json!({})).ok()?;
        result.get("repos")?.as_array().cloned()
    }
}

impl Upgrader for RealUpgrader<'_> {
    fn freeze_problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        for repo in self.repos().unwrap_or_default() {
            let name = repo
                .get("display_name")
                .and_then(Value::as_str)
                .unwrap_or("a repository");
            let common = repo.get("common_dir").and_then(Value::as_str).unwrap_or("");
            if repo.get("availability").and_then(Value::as_str) != Some("available") {
                continue;
            }
            if !tadpole_core::clone::recovery::unfinished_creations(Path::new(common)).is_empty() {
                out.push(format!("a worktree creation in {name} did not finish (settle it with the version that is installed now: `tadpole doctor` says how)"));
            }
        }
        out
    }
    fn snapshot(&self) -> Option<Snapshot> {
        let repos = self.repos()?;
        let worktrees = repos
            .iter()
            .filter_map(|r| r.pointer("/counts/worktrees").and_then(Value::as_u64))
            .sum();
        let mut markers = BTreeMap::new();
        for r in &repos {
            if let Some(common) = r.get("common_dir").and_then(Value::as_str) {
                let marker = Path::new(common).join("tadpole/enabled");
                if let Some(sha) = sha_of(&marker) {
                    markers.insert(marker.display().to_string(), sha);
                }
            }
        }
        let installed_at = self.home.as_ref().and_then(|h| {
            fs::read_to_string(h.join("Library/Application Support/Tadpole/installed_at")).ok()
        });
        Some(Snapshot {
            repos: Some(repos.len() as u64),
            worktrees: Some(worktrees),
            installed_at,
            markers,
        })
    }
    fn doctor_failures(&self) -> Vec<String> {
        let probe = crate::restart::Probe {
            home: self.home.clone(),
            app_running: &crate::restart::app_running,
        };
        let path = std::env::var_os("PATH");
        let json = match crate::commands::doctor(self.client, path.as_deref(), None, &probe) {
            Ok(out) => out.json,
            Err(e) => return vec![e.human().replace('\n', " ")],
        };
        json.get("checks")
            .and_then(Value::as_array)
            .map(|checks| {
                checks
                    .iter()
                    .filter(|c| c.get("status").and_then(Value::as_str) == Some("fail"))
                    .map(|c| {
                        format!(
                            "{}: {}",
                            c.get("name").and_then(Value::as_str).unwrap_or(""),
                            c.get("detail")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .replace('\n', " ")
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}
