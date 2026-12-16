//! The install manifest, `~/.tadpole/install.json`: what setup did, so uninstall can undo
//! exactly that and nothing else. Install state owned by the command line; the daemon never
//! reads it. It lists only what was actually done: a step that failed is never in it.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

pub mod records;
use records::Records;

const SCHEMA: u64 = 2;
pub const NEEDS_WRITER: &str = "This installation records PATH lines by file. Use the Tadpole version that set them up to change or remove them.";

/// Inspect the kept binary without running it. This deliberately distinct marker
/// must also survive in the reader build used as a rollback destination.
pub fn reads_shell_records(program: &Path) -> bool {
    fs::metadata(program).is_ok_and(|m| m.is_file())
        && fs::read(program).is_ok_and(|bytes| has_reader_marker(&bytes))
}

pub(super) fn has_reader_marker(bytes: &[u8]) -> bool {
    const MARKER: &[u8] = b"Tadpole:install.json:shell-records:v2";
    bytes.windows(MARKER.len()).any(|w| w == MARKER)
}

/// The id of the one launcher entry that carries the newer PATH lines in a version-1 record
/// (#871). A helper that does not know the mechanism shows this id in its refusal.
pub const CARRIER_ID: &str = "PATH lines that a newer Tadpole recorded";
/// The mechanism of that entry. Version-1 helpers from 0.1.0-alpha.2 keep any entry with a
/// mechanism they do not know, byte for byte, and refuse `uninstall` and `launchers` while it
/// is listed (#581 item 3).
pub const CARRIER_MECHANISM: &str = "shell_records";

/// Whether a kept helper keeps launcher entries it does not know (0.1.0-alpha.2 and later).
/// Read from the program's own refusal text, without running it. 0.1.0-alpha.1 lacks it.
pub fn keeps_newer_entries(program: &Path) -> bool {
    fs::metadata(program).is_ok_and(|m| m.is_file())
        && fs::read(program).is_ok_and(|bytes| has_keeper_marker(&bytes))
}

pub(super) fn has_keeper_marker(bytes: &[u8]) -> bool {
    const MARKER: &[u8] = b"set up in a way this version does not know";
    bytes.windows(MARKER.len()).any(|w| w == MARKER)
}

/// What a helper program must be able to do before it may be installed over this record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// A plain version-1 record: any helper reads it.
    Nothing,
    /// A version-2 record: only a helper that reads shell records.
    Reader,
    /// A version-1 record with the carrier entry: a reader, or a helper that keeps it unchanged.
    Keeper,
}

impl Need {
    pub fn accepts(self, bytes: &[u8]) -> bool {
        match self {
            Need::Nothing => true,
            Need::Reader => has_reader_marker(bytes),
            Need::Keeper => has_reader_marker(bytes) || has_keeper_marker(bytes),
        }
    }

    pub fn accepts_program(self, program: &Path) -> bool {
        self == Need::Nothing
            || (fs::metadata(program).is_ok_and(|m| m.is_file())
                && fs::read(program).is_ok_and(|bytes| self.accepts(&bytes)))
    }
}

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
    /// Digest of the file before we supplied a missing final newline. Older
    /// records have no proof that the separator belongs to us.
    pub added_newline: Option<String>,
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

/// The version-1 shell fields of a carried record, exactly as read or as a rollback wrote
/// them: `path_line` and every `path_line` launcher entry, plus the carrier entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Carried {
    path_line: Value,
    launchers: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub version: String,
    pub created_at: String,
    pub created_by: String,
    pub files: Vec<FileEntry>,
    pub path_line: Option<PathLine>,
    pub records: Option<Records>,
    /// The record keeps the version-1 layout on disk (#871): the single line in `path_line`,
    /// the launchers that rely only on it in `launchers`, and every other shell record in one
    /// carrier entry. A rollback to a version-1 helper writes it. In memory, `records` holds
    /// what those fields mean; the fields themselves are kept as read and written back
    /// unchanged, so a save of unrelated state never rewrites them. The next shell-record
    /// write changes the layout to version 2.
    carried: Option<Carried>,
    /// Only a successful v1 append provides this evidence. Older setup could
    /// merely note an existing line, without writing anything.
    pub appended: bool,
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
            records: None,
            carried: None,
            appended: false,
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

    /// Whether the record keeps the version-1 layout with the carrier entry.
    pub fn carried(&self) -> bool {
        self.carried.is_some()
    }

    /// Which helper programs can be installed over this record without losing any of it.
    pub fn need(&self) -> Need {
        match (&self.records, &self.carried) {
            (None, _) => Need::Nothing,
            (Some(_), None) => Need::Reader,
            (Some(_), Some(_)) => Need::Keeper,
        }
    }

    /// Hand the shell records back in the version-1 layout, for a rollback to a helper that
    /// keeps unknown launcher entries (#871). Refuses, changing nothing, when the records cannot
    /// be expressed that way without losing something. When nothing needs the carrier, the
    /// record becomes a plain version-1 record.
    pub fn project_v1(&mut self) -> Result<(), String> {
        let Some(records) = &self.records else {
            return Ok(());
        };
        let split = records.split()?;
        let mut plain = self.clone();
        plain.records = None;
        plain.carried = None;
        plain.appended = false;
        plain.path_line = split.path_line;
        plain.launchers = split.launchers;
        if split.carrier.is_none() {
            *self = plain;
            return Ok(());
        }
        let doc = plain.to_json();
        let mut launchers = doc["launchers"].as_object().cloned().unwrap_or_default();
        for id in self.foreign.keys() {
            launchers.remove(id);
        }
        launchers.insert(CARRIER_ID.into(), split.carrier.unwrap_or_default());
        self.carried = Some(Carried {
            path_line: doc["path_line"].clone(),
            launchers,
        });
        self.path_line = None;
        self.appended = false;
        self.launchers.clear();
        Ok(())
    }

    /// Mark the record for the version-2 layout. Callers keep a recovery copy first.
    pub(crate) fn promote(&mut self) {
        self.carried = None;
    }

    pub fn to_json(&self) -> Value {
        if let Some(carried) = &self.carried {
            let mut plain = self.clone();
            plain.records = None;
            plain.carried = None;
            plain.path_line = None;
            plain.appended = false;
            plain.launchers.clear();
            let mut doc = plain.to_json();
            doc["path_line"] = carried.path_line.clone();
            for (id, v) in &carried.launchers {
                doc["launchers"][id] = v.clone();
            }
            return doc;
        }
        let mut doc = json!({
            "schema": if self.records.is_some() { SCHEMA } else { 1 },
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
        });
        if self.appended && self.path_line.is_some() {
            doc["path_line"]["appended"] = json!(true);
        }
        if let Some(before) = self
            .path_line
            .as_ref()
            .and_then(|p| p.added_newline.as_ref())
        {
            doc["path_line"]["added_newline"] = json!(true);
            doc["path_line"]["before_sha256"] = json!(before);
        }
        if let Some(records) = &self.records {
            doc["shell_records"] = records.json();
        }
        doc
    }

    /// Strict: a file that is not this layout is an error, never a guess.
    pub fn from_json(text: &str) -> Result<Manifest, String> {
        let doc: Value =
            serde_json::from_str(text).map_err(|e| format!("it is not valid JSON ({e})"))?;
        let schema = doc.get("schema").and_then(Value::as_u64);
        if !matches!(schema, Some(1 | SCHEMA)) {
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
                    added_newline: v["before_sha256"]
                        .as_str()
                        .filter(|_| v["added_newline"] == true)
                        .map(str::to_owned),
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
        let carrier = match foreign.get(CARRIER_ID) {
            Some(v) if schema == Some(1) && v["mechanism"] == CARRIER_MECHANISM => {
                foreign.remove(CARRIER_ID)
            }
            _ => None,
        };
        let records = match (schema, doc.get("shell_records")) {
            (Some(1), None) if carrier.is_some() => {
                let carrier = carrier.as_ref().expect("checked");
                let review = "its carried shell records need review";
                // Only the four fields every version-1 helper writes. Anything else beside the
                // carrier was not written by the helper a rollback handed this record to.
                if doc["path_line"].as_object().is_some_and(|o| {
                    o.keys()
                        .any(|k| !["file", "line", "created", "by_launchers"].contains(&k.as_str()))
                }) {
                    return Err(review.into());
                }
                let merged =
                    records::read_carried(path_line.as_ref(), &launchers, carrier).ok_or(review)?;
                if merged.launchers.keys().any(|id| foreign.contains_key(id)) {
                    return Err("a program has conflicting setup records".into());
                }
                Some(merged)
            }
            (Some(1), None) => None,
            (Some(SCHEMA), Some(raw)) if path_line.is_none() && launchers.is_empty() => {
                let records = Records::decode(raw).ok_or("its shell records need review")?;
                if records.launchers.keys().any(|id| foreign.contains_key(id)) {
                    return Err("a program has conflicting setup records".into());
                }
                Some(records)
            }
            _ => return Err("its shell records do not match the layout".into()),
        };
        let carried = carrier.map(|entry| {
            let mut launchers = doc["launchers"].as_object().cloned().unwrap_or_default();
            for id in foreign.keys() {
                launchers.remove(id);
            }
            launchers.insert(CARRIER_ID.into(), entry);
            Carried {
                path_line: doc["path_line"].clone(),
                launchers,
            }
        });
        let (path_line, launchers) = if carried.is_some() {
            (None, BTreeMap::new())
        } else {
            (path_line, launchers)
        };
        let manifest = Manifest {
            appended: carried.is_none() && doc["path_line"]["appended"] == true,
            carried,
            records,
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
        };
        if manifest.records.is_some() && manifest.to_json() != doc {
            return Err("the install record contains fields this version cannot keep".into());
        }
        Ok(manifest)
    }

    /// Read the manifest at `path`. `Ok(None)` when there is none; `Err` (the reason, in plain
    /// words) when something is there that is not a manifest this build can read, including a
    /// link: a manifest is never followed through a link or overwritten.
    pub fn load(path: &Path) -> Result<Option<Manifest>, String> {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("it cannot be read ({e})")),
            Ok(m) if m.file_type().is_symlink() => {
                return Err(
                    "it is a link to another file, and Tadpole does not follow links here".into(),
                )
            }
            Ok(m) if !m.is_file() => return Err("it is not a regular file".into()),
            Ok(_) => {}
        }
        let text = fs::read_to_string(path).map_err(|e| format!("it cannot be read ({e})"))?;
        Manifest::from_json(&text).map(Some)
    }

    /// Write the manifest atomically: a temporary file in the same folder, flushed to disk,
    /// renamed over the name, then the folder flushed (the helpers of `durable.rs`, #519). A
    /// crash leaves the old manifest or the new one, never half. An existing file keeps its mode.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if self.records.is_some() && (self.path_line.is_some() || !self.launchers.is_empty()) {
            return Err(std::io::Error::other(NEEDS_WRITER));
        }
        let dir = path
            .parent()
            .ok_or_else(|| std::io::Error::other("the manifest path has no folder"))?;
        fs::create_dir_all(dir)?;
        let tmp = dir.join(format!(".install.json.tmp-{}", std::process::id()));
        let mut body =
            serde_json::to_string_pretty(&self.to_json()).map_err(std::io::Error::other)?;
        body.push('\n');
        // The older layout is written back as read. If the records changed in memory without
        // the change to version 2, writing would lose that change: refuse instead.
        if self.carried.is_some()
            && Manifest::from_json(&body).map(|m| m.records) != Ok(self.records.clone())
        {
            return Err(std::io::Error::other(
                "The install record changed in a way its older layout cannot hold.",
            ));
        }
        let mode = fs::symlink_metadata(path)
            .ok()
            .filter(|m| m.is_file())
            .map(|m| m.permissions().mode() & 0o644)
            .unwrap_or(0o644);
        let written = crate::durable::write_synced(&tmp, body.as_bytes(), mode)
            .and_then(|()| crate::durable::rename_synced(&tmp, path));
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        written
    }
}

/// Only one Tadpole command changes `install.json` (and the shell file it records) at a time:
/// an exclusive `flock` on the `~/.tadpole` folder itself (no lock file is left behind). Every
/// read-modify-write of the record takes it: `launchers setup` and `undo`, `setup`, `setup
/// --rollback` and `uninstall`, each once the record is read again after its question, and holds
/// it until its last write; it is released when the returned handle is dropped. Another holder
/// is waited for a short, bounded time (a launchers change takes milliseconds), then this one
/// stops without writing. `~/.tadpole` must exist.
pub fn lock(home: &Path) -> Result<fs::File, String> {
    let dir = fs::File::open(home.join(".tadpole"))
        .map_err(|e| format!("Tadpole could not open ~/.tadpole ({}).", plain(&e)))?;
    for _ in 0..LOCK_TRIES {
        match dir.try_lock() {
            Ok(()) => return Ok(dir),
            Err(fs::TryLockError::WouldBlock) => std::thread::sleep(LOCK_PAUSE),
            Err(fs::TryLockError::Error(e)) => {
                return Err(format!(
                    "Tadpole could not take its lock on ~/.tadpole ({}).",
                    plain(&e)
                ))
            }
        }
    }
    Err("another Tadpole change is running on this account.".into())
}

const LOCK_TRIES: u32 = 40;
const LOCK_PAUSE: std::time::Duration = std::time::Duration::from_millis(50);

/// Test builds only: whether `~/.tadpole` is locked right now by someone else (another handle of
/// this process included), found by trying it from a fresh handle.
#[cfg(test)]
pub fn is_locked(home: &Path) -> bool {
    fs::File::open(home.join(".tadpole"))
        .map(|f| matches!(f.try_lock(), Err(fs::TryLockError::WouldBlock)))
        .unwrap_or(false)
}

/// An I/O failure in plain words, never the system's own text (review checklist 5.1).
pub fn plain(e: &std::io::Error) -> &'static str {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::PermissionDenied => "permission denied",
        K::NotFound => "it is not there",
        K::IsADirectory => "it is a folder, not a file",
        K::StorageFull => "the disk is full",
        K::ReadOnlyFilesystem => "the disk is read-only",
        _ => "it could not be read or written",
    }
}

/// `(year, month, day, seconds into the day)` in UTC for seconds since the Unix epoch (days to
/// date by the civil calendar rule, Howard Hinnant's algorithm).
pub fn civil_utc(secs: i64) -> (i64, i64, i64, i64) {
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day, rem)
}

/// `2026-12-09T14:03:07Z` for a moment in time (UTC).
pub fn rfc3339_utc(t: SystemTime) -> String {
    let secs = t
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as i64;
    let (year, month, day, rem) = civil_utc(secs);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
#[rustfmt::skip]
pub(crate) mod alpha3_codec;
#[cfg(test)]
mod records_tests;
