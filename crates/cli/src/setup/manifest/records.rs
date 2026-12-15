//! Version two uses the absolute logical filename as the stable line ID. A launcher
//! references that ID, never a copy of its ownership flags or a reference count.
use super::{Manifest, PATH_LINE_MECHANISM};
use crate::setup::path_line::Shell;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Legacy,
    External,
    Tadpole,
}

impl Origin {
    pub fn name(self) -> &'static str {
        match self {
            Self::Legacy => "legacy",
            Self::External => "external",
            Self::Tadpole => "tadpole",
        }
    }
}

/// Evidence collected when placing the line. Legacy records have none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub target: String,
    pub device: u64,
    pub inode: u64,
    pub separator: bool,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub shell: Option<Shell>,
    pub line: String,
    pub created: bool,
    pub setup: bool,
    pub origin: Origin,
    pub placement: Option<Placement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    pub files: BTreeSet<String>,
    pub unresolved: Option<(String, String)>,
    pub set_up_at: String,
    pub relaunch_required: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Records {
    pub lines: BTreeMap<String, Line>,
    pub launchers: BTreeMap<String, Dependency>,
    /// Opaque while the compatible reader has no permission to replay an intent.
    pub pending: Option<Value>,
}

fn family(file: &str, line: &str) -> Option<Shell> {
    let path = Path::new(file);
    let shell = if path.ends_with(".zprofile") {
        Shell::Zsh
    } else if path.ends_with(".config/fish/config.fish") {
        Shell::Fish
    } else if [".bash_login", ".bash_profile", ".profile"]
        .iter()
        .any(|p| path.ends_with(p))
    {
        Shell::Bash
    } else {
        return None;
    };
    (shell.line() == line).then_some(shell)
}

impl Manifest {
    /// A view only. Neither discovery nor a save of unrelated state promotes v1.
    pub fn shell_records(&self) -> Records {
        if let Some(records) = &self.records {
            return records.clone();
        }
        let mut records = Records::default();
        if let Some(p) = &self.path_line {
            records.lines.insert(
                p.file.clone(),
                Line {
                    shell: family(&p.file, &p.line),
                    line: p.line.clone(),
                    created: p.created,
                    setup: !p.by_launchers,
                    // v1 could note an existing literal. Even a created flag cannot
                    // establish today's target identity after a symlink change.
                    origin: Origin::Legacy,
                    placement: None,
                },
            );
        }
        for (id, r) in &self.launchers {
            let matched = records.lines.get(&r.file).is_some_and(|p| p.line == r.line);
            records.launchers.insert(
                id.clone(),
                Dependency {
                    files: matched.then(|| r.file.clone()).into_iter().collect(),
                    unresolved: (!matched).then(|| (r.file.clone(), r.line.clone())),
                    set_up_at: r.set_up_at.clone(),
                    relaunch_required: r.relaunch_required,
                },
            );
        }
        records
    }
}

impl Records {
    pub fn dependants(&self, file: &str) -> Vec<&str> {
        self.launchers
            .iter()
            .filter(|(_, d)| d.files.contains(file))
            .map(|(id, _)| id.as_str())
            .collect()
    }

    pub(crate) fn json(&self) -> Value {
        let lines = self.lines.iter().map(|(file,p)| (file.clone(),json!({
            "shell": p.shell.map(Shell::name), "line":p.line, "created":p.created,
            "setup":p.setup, "origin":p.origin.name(),
            "placement": p.placement.as_ref().map(|v| json!({
                "target":v.target,"device":v.device,"inode":v.inode,"separator":v.separator,
                "before":v.before,"after":v.after
            }))
        }))).collect::<Map<_,_>>();
        let launchers = self
            .launchers
            .iter()
            .map(|(id, d)| {
                (
                    id.clone(),
                    json!({
                        "mechanism":PATH_LINE_MECHANISM,"files":d.files,"unresolved":d.unresolved,
                        "set_up_at":d.set_up_at,"relaunch_required":d.relaunch_required
                    }),
                )
            })
            .collect::<Map<_, _>>();
        json!({"lines":lines,"launchers":launchers,"pending":self.pending})
    }

    /// Require a lossless round trip. Extra safety fields, duplicate references,
    /// malformed booleans and unknown origins must never disappear on the next save.
    pub(crate) fn decode(value: &Value) -> Option<Self> {
        let mut records = Self::default();
        for (file, p) in value["lines"].as_object()? {
            let line = p["line"].as_str()?.to_owned();
            let shell = family(file, &line);
            let origin = match p["origin"].as_str()? {
                "legacy" => Origin::Legacy,
                "external" => Origin::External,
                "tadpole" => Origin::Tadpole,
                _ => return None,
            };
            let created = p["created"].as_bool()?;
            let placement = if origin == Origin::Tadpole {
                let v = &p["placement"];
                let target = v["target"].as_str()?.to_owned();
                let digest = |key: &str| {
                    v[key]
                        .as_str()
                        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                        .map(str::to_owned)
                };
                if shell.is_none()
                    || !Path::new(file).is_absolute()
                    || !Path::new(&target).is_absolute()
                {
                    return None;
                }
                Some(Placement {
                    target,
                    device: v["device"].as_u64()?,
                    inode: v["inode"].as_u64()?,
                    separator: v["separator"].as_bool()?,
                    before: digest("before")?,
                    after: digest("after")?,
                })
            } else {
                if origin == Origin::External && created {
                    return None;
                }
                None
            };
            records.lines.insert(
                file.clone(),
                Line {
                    shell,
                    line,
                    created,
                    origin,
                    placement,
                    setup: p["setup"].as_bool()?,
                },
            );
        }
        for (id, d) in value["launchers"].as_object()? {
            let files = d["files"]
                .as_array()?
                .iter()
                .map(|v| v.as_str().map(str::to_owned))
                .collect::<Option<BTreeSet<_>>>()?;
            let unresolved = if d["unresolved"].is_null() {
                None
            } else {
                Some((
                    d["unresolved"][0].as_str()?.into(),
                    d["unresolved"][1].as_str()?.into(),
                ))
            };
            if files.is_empty() != unresolved.is_some()
                || files.iter().any(|f| !records.lines.contains_key(f))
            {
                return None;
            }
            records.launchers.insert(
                id.clone(),
                Dependency {
                    files,
                    unresolved,
                    set_up_at: d["set_up_at"].as_str()?.into(),
                    relaunch_required: d["relaunch_required"].as_bool()?,
                },
            );
        }
        if value["pending"].is_object() {
            records.pending = Some(value["pending"].clone());
        }
        (records.json() == *value).then_some(records)
    }
}
