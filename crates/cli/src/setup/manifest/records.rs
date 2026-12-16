//! Version two uses the absolute logical filename as the stable line ID. A launcher
//! references that ID, never a copy of its ownership flags or a reference count.
use super::{LauncherRecord, Manifest, PathLine, PATH_LINE_MECHANISM};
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
        v1_view(self.path_line.as_ref(), &self.launchers)
    }
}

/// The version-1 fields as shell records: the single line is `legacy`, because a version-1
/// record cannot prove who wrote it, and a launcher whose file and line differ is unresolved.
pub(super) fn v1_view(
    path_line: Option<&PathLine>,
    launchers: &BTreeMap<String, LauncherRecord>,
) -> Records {
    let mut records = Records::default();
    if let Some(p) = path_line {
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
    for (id, r) in launchers {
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

/// Shell records in the version-1 layout (#871): what stays in `path_line` and `launchers`,
/// and what goes into the carrier entry.
pub(crate) struct Split {
    pub path_line: Option<PathLine>,
    pub launchers: BTreeMap<String, LauncherRecord>,
    pub carrier: Records,
}

impl Records {
    /// The version-1 layout of these records, or why it would lose something. The one `legacy`
    /// line goes back into `path_line`, with the launchers that rely on it alone. Every other
    /// line and launcher goes into the carrier, unchanged. Reading the result back gives the
    /// same records.
    pub(crate) fn split(&self) -> Result<Split, String> {
        if self.pending.is_some() {
            return Err("An interrupted PATH change needs review first. Preview the shell plan to resolve it.".into());
        }
        let legacy = self
            .lines
            .values()
            .filter(|l| l.origin == Origin::Legacy)
            .count();
        if legacy > 1 {
            return Err("More than one earlier PATH line needs review first.".into());
        }
        let split = self.split_unchecked();
        let mut back = v1_view(split.path_line.as_ref(), &split.launchers);
        if !split.carrier.lines.is_empty() || !split.carrier.launchers.is_empty() {
            back = Records::merge_carrier(back, &split.carrier.json()).ok_or(
                "These PATH records cannot be kept in the older layout. Stay on this version.",
            )?;
        }
        if back != *self {
            return Err(
                "These PATH records cannot be kept in the older layout. Stay on this version."
                    .into(),
            );
        }
        Ok(split)
    }

    /// [`Records::split`] without its checks. Only for records that passed them, or were read
    /// from that layout.
    pub(crate) fn split_unchecked(&self) -> Split {
        let legacy = self.lines.iter().find(|(_, l)| l.origin == Origin::Legacy);
        let path_line = legacy.map(|(file, l)| PathLine {
            file: file.clone(),
            line: l.line.clone(),
            created: l.created,
            by_launchers: !l.setup,
            added_newline: None,
        });
        let mut launchers = BTreeMap::new();
        let mut carrier = Records {
            pending: self.pending.clone(),
            ..Records::default()
        };
        for (id, d) in &self.launchers {
            let only_legacy = legacy.filter(|(file, _)| {
                d.unresolved.is_none() && d.files.len() == 1 && d.files.contains(*file)
            });
            let single = match (&d.unresolved, only_legacy) {
                (Some((file, line)), _) => Some((file.clone(), line.clone())),
                (None, Some((file, l))) => Some((file.clone(), l.line.clone())),
                _ => None,
            };
            match single {
                Some((file, line)) => {
                    launchers.insert(
                        id.clone(),
                        LauncherRecord {
                            mechanism: PATH_LINE_MECHANISM.into(),
                            file,
                            line,
                            set_up_at: d.set_up_at.clone(),
                            relaunch_required: d.relaunch_required,
                        },
                    );
                }
                None => {
                    carrier.launchers.insert(id.clone(), d.clone());
                }
            }
        }
        for (file, l) in &self.lines {
            if l.origin != Origin::Legacy {
                carrier.lines.insert(file.clone(), l.clone());
            }
        }
        Split {
            path_line,
            launchers,
            carrier,
        }
    }

    /// The version-1 records with the carrier entry's records added. `None` when the carrier
    /// is malformed, overlaps the version-1 fields, holds a `legacy` line, or would not be
    /// written back exactly.
    pub(crate) fn merge_carrier(base: Records, carrier: &Value) -> Option<Records> {
        let entry = carrier.get("records").unwrap_or(carrier);
        let lines = entry["lines"].as_object()?;
        let launchers = entry["launchers"].as_object()?;
        if entry.as_object()?.len() != 3
            || lines.is_empty() && launchers.is_empty()
            || lines.keys().any(|f| base.lines.contains_key(f))
            || launchers.keys().any(|id| base.launchers.contains_key(id))
            || lines.values().any(|l| l["origin"] == "legacy")
        {
            return None;
        }
        let mut merged = base.json();
        for (file, l) in lines {
            merged["lines"][file] = l.clone();
        }
        for (id, d) in launchers {
            merged["launchers"][id] = d.clone();
        }
        merged["pending"] = entry["pending"].clone();
        Records::decode(&merged)
    }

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
