//! Reader for the shim's per-repository spool (backlog item DAEMON-1; feeds item 2.6).
//!
//! The git shim appends one JSON line per event to `<git common dir>/tadpole/spool/
//! events.jsonl` (and, after one rotation, `events.old.jsonl`). The format is
//! `docs/gates/evidence/shim-spool.md` (SHIM-1); this module is the reader its "Reading
//! rules for the daemon" ask for. The daemon never writes or deletes a spool file, and
//! what it reads is a hint about launcher activity and delegation counts, never the truth
//! about a worktree: Git and the disk decide that (reconcile).
//!
//! # Reading rules, as implemented
//!
//! 1. Every byte is untrusted. Files are opened `O_NOFOLLOW | O_NONBLOCK` and must be
//!    regular files; a symlinked spool directory is not followed. At most
//!    [`MAX_READ`] bytes are read per file per poll.
//! 2. Only whole lines. A final fragment without a newline is left for the next poll and
//!    the cursor does not move past it.
//! 3. Skip, never abort. A line that is not UTF-8 JSON, is not an object, is longer than
//!    [`MAX_LINE`], has a `v` other than 1, an unknown `kind`, or a missing or wrongly
//!    typed required field is skipped and counted in [`Poll::skipped`]. Extra fields,
//!    unknown `declined.why` codes and unknown launcher facts are accepted.
//! 4. The cursor is `(device, inode, offset)` per repository. Same inode as remembered:
//!    read on from the offset (a shorter file restarts at 0). A different inode means a
//!    rotation: the rest of the remembered file (now `events.old.jsonl`) is read, then
//!    the new `events.jsonl` from 0. When nothing matches (first poll, or the daemon was
//!    down through a rotation) `events.old.jsonl` is read and then `events.jsonl`, both
//!    from 0. A line whose `id` was already seen (the last [`SEEN_IDS`] ids) is dropped,
//!    so a re-read is harmless.
//! 5. `at` is clamped to now by the caller (`coverage::Ledger`), which also ignores
//!    events older than the 7-day window.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde_json::Value;
use tadpole_core::types::DelegateReason;

use crate::coverage::Launcher;

/// Most bytes read from one file in one poll (the shim caps a file at 256 KiB).
pub const MAX_READ: u64 = 256 * 1024 + 2048;
/// Longest line accepted, in bytes, newline included.
pub const MAX_LINE: usize = 2048;
/// The only format version this reader understands.
pub const VERSION: i64 = 1;
/// How many event ids are remembered to drop re-read lines.
pub const SEEN_IDS: usize = 4096;

const CURRENT: &str = "events.jsonl";
const OLD: &str = "events.old.jsonl";

/// Where a repository's spool lives.
pub fn spool_dir(common_dir: &Path) -> PathBuf {
    common_dir.join("tadpole").join("spool")
}

/// What one spool line says happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The shim created a worktree through the clone backend.
    Created,
    /// The shim handed the request to plain Git, for this typed reason.
    Delegated(DelegateReason),
    /// Plain Git ran for a reason that is not a typed delegation. Counts nowhere.
    Declined,
    /// Work began and did not finish. Counts nowhere.
    Failed,
}

/// The facts the shim recorded about its caller. The daemon decides what they mean
/// ([`name_launcher`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LauncherFacts {
    pub label: Option<String>,
    pub shim_dir: Option<String>,
    pub parent_exe: Option<String>,
    /// The app bundle's folder name (`Claude.app`), when the parent ran inside one. Added
    /// 2026-12-09; an older line has none.
    pub app: Option<String>,
}

/// One event read from the spool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub id: String,
    /// Seconds since the Unix epoch, as the shim stamped it.
    pub at: i64,
    pub kind: Kind,
    pub launcher: LauncherFacts,
}

/// The result of one poll of one repository's spool.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Poll {
    pub events: Vec<Event>,
    /// Lines that were not understood and were skipped.
    pub skipped: usize,
}

/// The inverse of `coverage::reason_wire_name`; a round-trip test over every core reason
/// keeps the two in step.
pub fn reason_from_wire(name: &str) -> Option<DelegateReason> {
    use DelegateReason as R;
    Some(match name {
        "force_flag" => R::ForceFlag,
        "reset_branch_flag" => R::ResetBranchFlag,
        "orphan_flag" => R::OrphanFlag,
        "no_checkout_flag" => R::NoCheckoutFlag,
        "sparse_checkout" => R::SparseCheckout,
        "partial_clone" => R::PartialClone,
        "submodules" => R::Submodules,
        "transforming_attributes" => R::TransformingAttributes,
        "transforming_config" => R::TransformingConfig,
        "post_checkout_hook" => R::PostCheckoutHook,
        "hooks_unresolved" => R::HooksUnresolved,
        "stale_facts" => R::StaleFacts,
        "facts_unavailable" => R::FactsUnavailable,
        "start_point_moved" => R::StartPointMoved,
        "no_source" => R::NoSource,
        "volume_unsupported" => R::VolumeUnsupported,
        "volume_unknown" => R::VolumeUnknown,
        _ => return None,
    })
}

fn launcher_from_wire(name: &str) -> Option<Launcher> {
    Launcher::ALL.into_iter().find(|l| l.wire_name() == name)
}

/// Which launcher the facts name, first match wins (shim-spool.md "Launcher identity"):
/// an explicit label, then the shim's directory name, then the parent process.
/// `None` when no rule fits: the event still counts, and no launcher is observed.
pub fn name_launcher(f: &LauncherFacts) -> Option<Launcher> {
    if let Some(l) = f.label.as_deref().and_then(launcher_from_wire) {
        return Some(l);
    }
    if let Some(l) = f
        .shim_dir
        .as_deref()
        .and_then(|d| Path::new(d).file_name())
        .and_then(|n| n.to_str())
        .and_then(launcher_from_wire)
    {
        return Some(l);
    }
    // A command-line program the catalog knows by name is named by that, even when it sits inside
    // an app (the Codex command-line program bundled in the ChatGPT app is `codex_cli`).
    let exe = f.parent_exe.as_deref();
    match exe {
        Some("claude") => return Some(Launcher::ClaudeCli),
        Some("codex") => return Some(Launcher::CodexCli),
        Some(n) if n == "ao" || n.starts_with("ao-") => return Some(Launcher::Orchestrator),
        _ => {}
    }
    // Then the app the parent ran inside. A node or Electron parent could be anything, so the app
    // name is what names it [unverified: whether the parent of a Codex or Claude desktop `git`
    // call is a process inside the `.app`].
    if let Some(l) = f.app.as_deref().and_then(launcher_from_app) {
        return Some(l);
    }
    match exe? {
        "zsh" | "bash" | "fish" | "sh" | "dash" => Some(Launcher::PlainTerminal),
        _ => None,
    }
}

/// The launcher an app bundle name belongs to. The shim records the name only; this table is the
/// daemon's policy (docs/design/launcher-setup.md section 8). JetBrains has one app per IDE.
fn launcher_from_app(app: &str) -> Option<Launcher> {
    Some(match app {
        "ChatGPT.app" => Launcher::CodexDesktop,
        "Claude.app" => Launcher::ClaudeDesktop,
        "Agent Orchestrator.app" => Launcher::Orchestrator,
        "Cursor.app" => Launcher::Cursor,
        "Visual Studio Code.app" => Launcher::VsCode,
        "OpenCode.app" => Launcher::OpenCode,
        "IntelliJ IDEA.app"
        | "IntelliJ IDEA CE.app"
        | "IntelliJ IDEA Ultimate.app"
        | "WebStorm.app"
        | "PyCharm.app"
        | "PyCharm CE.app"
        | "GoLand.app"
        | "CLion.app"
        | "Rider.app"
        | "RustRover.app"
        | "PhpStorm.app"
        | "RubyMine.app"
        | "DataGrip.app"
        | "DataSpell.app" => Launcher::Jetbrains,
        _ => return None,
    })
}

/// One line to one event, or `None` when it is not understood.
pub fn parse_line(line: &str) -> Option<Event> {
    let v: Value = serde_json::from_str(line).ok()?;
    let obj = v.as_object()?;
    if obj.get("v")?.as_i64()? != VERSION {
        return None;
    }
    let id = obj.get("id")?.as_str()?.to_owned();
    let at = obj.get("at")?.as_i64()?;
    let kind = match obj.get("kind")?.as_str()? {
        "created" => Kind::Created,
        "delegated" => Kind::Delegated(reason_from_wire(obj.get("reason")?.as_str()?)?),
        "declined" => Kind::Declined,
        "failed" => Kind::Failed,
        _ => return None,
    };
    let text = |o: &serde_json::Map<String, Value>, k: &str| {
        o.get(k).and_then(Value::as_str).map(str::to_owned)
    };
    let launcher = obj
        .get("launcher")
        .and_then(Value::as_object)
        .map(|o| LauncherFacts {
            label: text(o, "label"),
            shim_dir: text(o, "shim_dir"),
            parent_exe: text(o, "parent_exe"),
            app: text(o, "app"),
        })
        .unwrap_or_default();
    Some(Event {
        id,
        at,
        kind,
        launcher,
    })
}

/// Where one repository's reading stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cursor {
    dev: u64,
    ino: u64,
    offset: u64,
}

/// A spool file opened without following links, with its identity.
struct Opened {
    file: File,
    dev: u64,
    ino: u64,
    len: u64,
}

fn open_regular(path: &Path) -> Option<Opened> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    meta.is_file().then(|| Opened {
        file,
        dev: meta.dev(),
        ino: meta.ino(),
        len: meta.len(),
    })
}

/// Remembers how far each repository's spool has been read and which event ids were seen.
/// Memory only: a restart reads both files again, which rebuilds the ledger.
#[derive(Debug, Default)]
pub struct SpoolReader {
    cursors: HashMap<PathBuf, Cursor>,
    seen: HashSet<String>,
    seen_order: VecDeque<String>,
}

impl SpoolReader {
    pub fn new() -> Self {
        Self::default()
    }

    /// Read what is new in the spool of the repository whose Git common directory is
    /// `common_dir`.
    pub fn poll(&mut self, common_dir: &Path) -> Poll {
        let mut out = Poll::default();
        let dir = spool_dir(common_dir);
        // A symlinked spool directory is not followed.
        match std::fs::symlink_metadata(&dir) {
            Ok(m) if m.is_dir() => {}
            _ => return out,
        }
        let current = open_regular(&dir.join(CURRENT));
        let old = open_regular(&dir.join(OLD));
        let known = self.cursors.get(common_dir).copied();
        let same = |o: &Opened, c: &Cursor| o.dev == c.dev && o.ino == c.ino;

        let mut raw: Vec<String> = Vec::new();
        let mut next = known;
        match (known, &current) {
            // The file we were reading: carry on.
            (Some(c), Some(cur)) if same(cur, &c) => {
                let off = read_lines(cur, c.offset, &mut raw, &mut out.skipped);
                next = Some(Cursor { offset: off, ..c });
            }
            // Rotated, or never seen: the old file's remainder, then the new file whole.
            _ => {
                if let Some(o) = &old {
                    let from = known.filter(|c| same(o, c)).map_or(0, |c| c.offset);
                    read_lines(o, from, &mut raw, &mut out.skipped);
                }
                if let Some(cur) = &current {
                    let off = read_lines(cur, 0, &mut raw, &mut out.skipped);
                    next = Some(Cursor {
                        dev: cur.dev,
                        ino: cur.ino,
                        offset: off,
                    });
                }
            }
        }
        if let Some(c) = next {
            self.cursors.insert(common_dir.to_path_buf(), c);
        }
        for line in raw {
            match parse_line(&line) {
                Some(e) if self.first_sight(&e.id) => out.events.push(e),
                Some(_) => {}
                None => out.skipped += 1,
            }
        }
        out
    }

    fn first_sight(&mut self, id: &str) -> bool {
        if !self.seen.insert(id.to_owned()) {
            return false;
        }
        self.seen_order.push_back(id.to_owned());
        while self.seen_order.len() > SEEN_IDS {
            if let Some(old) = self.seen_order.pop_front() {
                self.seen.remove(&old);
            }
        }
        true
    }
}

/// Read whole lines of `f` from `offset` (restarting at 0 if the file got shorter) into
/// `lines`, up to the read cap. Returns the offset after the last whole line. An
/// over-long line is skipped and counted. A first read of a file bigger than the cap
/// starts at its tail, at a line start.
fn read_lines(f: &Opened, offset: u64, lines: &mut Vec<String>, skipped: &mut usize) -> u64 {
    let mut start = if offset <= f.len { offset } else { 0 };
    let mut tail_cut = false;
    if f.len - start > MAX_READ && offset == 0 {
        start = f.len - MAX_READ;
        tail_cut = true;
    }
    let mut file = &f.file;
    if file.seek(SeekFrom::Start(start)).is_err() {
        return offset;
    }
    let mut buf = Vec::new();
    if file.take(MAX_READ).read_to_end(&mut buf).is_err() {
        return offset;
    }
    let Some(last_nl) = buf.iter().rposition(|b| *b == b'\n') else {
        // No whole line. If the cap was hit without one, a runaway line would stall the
        // file for good: step past what was read.
        if buf.len() as u64 >= MAX_READ {
            *skipped += 1;
            return start + buf.len() as u64;
        }
        return start;
    };
    let mut chunk = &buf[..=last_nl];
    if tail_cut {
        // Started inside a line: drop the fragment.
        if let Some(i) = chunk.iter().position(|b| *b == b'\n') {
            chunk = &chunk[i + 1..];
        }
    }
    for raw in chunk.split(|b| *b == b'\n').filter(|r| !r.is_empty()) {
        if raw.len() + 1 > MAX_LINE {
            *skipped += 1;
        } else if let Ok(text) = std::str::from_utf8(raw) {
            lines.push(text.to_owned());
        } else {
            *skipped += 1;
        }
    }
    start + last_nl as u64 + 1
}

#[cfg(test)]
mod tests;
