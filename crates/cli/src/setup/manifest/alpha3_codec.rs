//! FROZEN TEST FIXTURE. Do not edit or reformat.
//!
//! Lines 1-257 of `crates/cli/src/setup/manifest.rs` at tag `v0.1.0-alpha.3` (blob
//! 2d8abb179ff0c93f515756936a686e347b0c1d09), copied byte for byte below the `---` marker, so
//! tests can prove what the alpha.3 (and alpha.2, whose codec differs in one comment) reader
//! does with a record that alpha.4 hands back on rollback (#871). Only a stub for
//! `rfc3339_utc` is added at the end, because `new` calls it.
#![allow(dead_code, unused_imports, clippy::all)]
// ---
//! The install manifest, `~/.tadpole/install.json`: what setup did, so uninstall can undo
//! exactly that and nothing else. Install state owned by the command line; the daemon never
//! reads it. It lists only what was actually done: a step that failed is never in it.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

/// The manifest layout this build reads and writes.
pub const SCHEMA: u64 = 1;

/// The one launcher mechanism this build knows: a program relies on the PATH line.
pub const PATH_LINE_MECHANISM: &str = "path_line";

/// One program setup placed, with the checksum it had when placed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub path: String,
    pub sha256: String,
}

/// The one line setup added to a shell file, kept whole so it can be removed by that exact line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathLine {
    pub file: String,
    pub line: String,
    /// Setup created `file` to hold the line (it did not exist before). Uninstall then removes
    /// the file too when, without the line, it is empty (#516). Absent in older manifests: false.
    pub created: bool,
    /// `tadpole launchers setup` added the line (not `tadpole setup`). `tadpole launchers undo`
    /// removes the line only then, and only when no other set-up program still relies on it.
    /// Absent in older manifests: false.
    pub by_launchers: bool,
}

/// One program `tadpole launchers setup` wired, and exactly how, so `tadpole launchers undo`
/// takes back only that (`docs/design/launcher-setup.md` 4.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LauncherRecord {
    /// How it was wired. The only one built is `path_line` (owner answer L1, 2026-12-09).
    pub mechanism: String,
    /// The shell file and the exact line the program relies on.
    pub file: String,
    pub line: String,
    /// When it was set up (UTC).
    pub set_up_at: String,
    /// The program was running when it was set up, so it needed to be quit and opened again.
    pub relaunch_required: bool,
}

/// A launchd agent setup installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentEntry {
    pub label: String,
    pub plist: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub version: String,
    pub created_at: String,
    pub created_by: String,
    pub files: Vec<FileEntry>,
    pub path_line: Option<PathLine>,
    pub agents: Vec<AgentEntry>,
    pub app_path: Option<String>,
    /// Repositories setup itself enrolled (not ones the user had already enrolled), by path.
    pub repos: Vec<String>,
    /// Programs `tadpole launchers setup` wired, by launcher id. Absent in older manifests.
    pub launchers: BTreeMap<String, LauncherRecord>,
    /// Launcher entries a newer Tadpole wrote with a mechanism this build does not know, kept
    /// exactly as read and written back unchanged (#581 item 3): the layout stays `1` for
    /// additive changes, so such an entry is not damage. This build never undoes them, so
    /// `tadpole uninstall` and `tadpole launchers` refuse, in plain words, while any is listed.
    foreign: BTreeMap<String, Value>,
}

impl Manifest {
    /// A new, empty record for this version of the command line.
    pub fn new(version: &str, now: SystemTime) -> Manifest {
        Manifest {
            version: version.to_string(),
            created_at: rfc3339_utc(now),
            created_by: format!("tadpole setup {version}"),
            files: Vec::new(),
            path_line: None,
            agents: Vec::new(),
            app_path: None,
            repos: Vec::new(),
            launchers: BTreeMap::new(),
            foreign: BTreeMap::new(),
        }
    }

    /// The ids of the launcher entries this build does not know how to undo (a newer mechanism).
    pub fn foreign_launchers(&self) -> impl Iterator<Item = &str> {
        self.foreign.keys().map(String::as_str)
    }

    pub fn to_json(&self) -> Value {
        json!({
            "schema": SCHEMA,
            "version": self.version,
            "created_at": self.created_at,
            "created_by": self.created_by,
            "files": self.files.iter()
                .map(|f| json!({"path": f.path, "sha256": f.sha256}))
                .collect::<Vec<_>>(),
            "path_line": self.path_line.as_ref()
                .map(|p| json!({"file": p.file, "line": p.line, "created": p.created, "by_launchers": p.by_launchers})),
            "agents": self.agents.iter()
                .map(|a| json!({"label": a.label, "plist": a.plist}))
                .collect::<Vec<_>>(),
            "app_path": self.app_path,
            "repos": self.repos,
            "launchers": self.launchers.iter()
                .map(|(id, r)| (id.clone(), json!({
                    "mechanism": r.mechanism,
                    "file": r.file,
                    "line": r.line,
                    "set_up_at": r.set_up_at,
                    "relaunch_required": r.relaunch_required,
                })))
                .chain(self.foreign.iter().map(|(id, v)| (id.clone(), v.clone())))
                .collect::<serde_json::Map<String, Value>>(),
        })
    }

    /// Strict: a file that is not this layout is an error, never a guess.
    pub fn from_json(text: &str) -> Result<Manifest, String> {
        let doc: Value =
            serde_json::from_str(text).map_err(|e| format!("it is not valid JSON ({e})"))?;
        let schema = doc.get("schema").and_then(Value::as_u64);
        if schema != Some(SCHEMA) {
            return Err(match schema {
                Some(n) if n > SCHEMA => {
                    format!("it was written by a newer Tadpole (layout {n}; this one reads layout {SCHEMA})")
                }
                _ => "it has no known layout number".to_string(),
            });
        }
        let text_field = |key: &str| -> Result<String, String> {
            doc.get(key)
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| format!("it has no `{key}`"))
        };
        let list = |key: &str| -> Result<Vec<Value>, String> {
            doc.get(key)
                .and_then(Value::as_array)
                .cloned()
                .ok_or_else(|| format!("it has no `{key}` list"))
        };
        let pair = |v: &Value, a: &str, b: &str, what: &str| -> Result<(String, String), String> {
            let get = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
            match (get(a), get(b)) {
                (Some(x), Some(y)) => Ok((x, y)),
                _ => Err(format!("a {what} entry is incomplete")),
            }
        };
        let files = list("files")?
            .iter()
            .map(|v| {
                pair(v, "path", "sha256", "file").map(|(path, sha256)| FileEntry { path, sha256 })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let agents = list("agents")?
            .iter()
            .map(|v| {
                pair(v, "label", "plist", "agent").map(|(label, plist)| AgentEntry { label, plist })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let path_line = match doc.get("path_line") {
            None | Some(Value::Null) => None,
            Some(v) => {
                let (file, line) = pair(v, "file", "line", "PATH line")?;
                let created = v.get("created").and_then(Value::as_bool).unwrap_or(false);
                let by_launchers = v
                    .get("by_launchers")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                Some(PathLine {
                    file,
                    line,
                    created,
                    by_launchers,
                })
            }
        };
        let mut launchers = BTreeMap::new();
        let mut foreign = BTreeMap::new();
        match doc.get("launchers") {
            // Absent in a manifest written before `tadpole launchers setup` existed.
            None | Some(Value::Null) => {}
            Some(Value::Object(map)) => {
                for (id, v) in map {
                    let get = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
                    let incomplete = || format!("the launcher entry `{id}` is incomplete");
                    match get("mechanism") {
                        None => return Err(incomplete()),
                        // A newer mechanism: kept as it is, never guessed at (#581 item 3).
                        Some(m) if m != PATH_LINE_MECHANISM => {
                            foreign.insert(id.clone(), v.clone());
                        }
                        Some(mechanism) => match (get("file"), get("line"), get("set_up_at")) {
                            (Some(file), Some(line), Some(set_up_at)) => {
                                launchers.insert(
                                    id.clone(),
                                    LauncherRecord {
                                        mechanism,
                                        file,
                                        line,
                                        set_up_at,
                                        relaunch_required: v
                                            .get("relaunch_required")
                                            .and_then(Value::as_bool)
                                            .unwrap_or(false),
                                    },
                                );
                            }
                            _ => return Err(incomplete()),
                        },
                    }
                }
            }
            Some(_) => return Err("its `launchers` entry is not a map".into()),
        }
        Ok(Manifest {
            version: text_field("version")?,
            created_at: text_field("created_at")?,
            created_by: text_field("created_by")?,
            files,
            path_line,
            agents,
            app_path: doc
                .get("app_path")
                .and_then(Value::as_str)
                .map(str::to_string),
            // Absent in a manifest written before setup could enrol repositories.
            repos: doc
                .get("repos")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            launchers,
            foreign,
        })
    }
}

fn rfc3339_utc(_: SystemTime) -> String {
    String::new()
}
