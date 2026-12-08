//! The reasons Tier B does nothing, and the append-only `events` log (design 4.1 and 4.6).
//!
//! [`Reason`] is the section 4.6 refusal set as the seed store produces it: the T1a reasons
//! ([`Refusal`], wrapped, code unchanged) plus the ones only capture, materialize and
//! verification can reach. A reason is **never** shown to Git's user; it goes to the log.
//!
//! The log is `<deps>/events`: one JSON object per line, written with one `O_APPEND` write,
//! so two processes never interleave inside a line. It holds codes, counts and times and
//! **no path, no file name and no repository text** (a test pins that).

use std::fmt;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use serde_json::{json, Value};

use super::Refusal;

/// Why a capture or a materialize did nothing (or stopped).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// Detection, versions, workspace shape, scripts policy or a file read, from T1a.
    Pm(Refusal),
    /// No seed exists for this key (the normal first-worktree case; not an error).
    NoSeed,
    /// The source's own key differs from the new worktree's (lockfile, node, PM, config...).
    KeyDiffers,
    /// The root `node_modules` does not exist or is not a real directory.
    NoNodeModules,
    /// A target is not ignored by Git.
    TargetNotIgnored,
    /// A target path exists in the new worktree (a writer was first), or an ancestor is not a
    /// real directory.
    TargetExists,
    /// The package manager's end-of-install file is missing.
    EndArtefactMissing,
    /// A top-level dot entry we do not know (npm's retired-package folders, tool caches).
    UnknownDotEntry,
    /// The idle detector said not idle or unknown.
    SourceBusy,
    /// The source's shape changed between the start and the end of the capture.
    SourceChangedDuringCapture,
    /// An absolute symlink, one that leaves the project, or a spelling that is not canonical.
    UnsafeSymlink,
    /// A file with more than one hard link, or a device, socket or fifo.
    UnsafeEntry,
    /// A directory without a readable, matching marker.
    SeedIncomplete,
    /// The seed's current shape differs from the marker's.
    SeedShapeDiffers,
    /// The seed's current bytes differ from the marker's content hash.
    SeedContentDiffers,
    /// Another volume, or not APFS.
    VolumeUnsupported(&'static str),
    /// The cancel flag was set.
    Cancelled,
    /// The time budget ran out.
    BudgetExceeded,
    /// The read-only check's verdict on the clone differs from the recorded one, or it failed.
    PmCheckFailed,
    /// The read-only check changed the tree.
    PmCheckModifiedTree,
    /// `ENOSPC` or `EDQUOT`.
    DiskFull,
    /// Another capture, eviction or sweep holds the lock.
    LockBusy,
    /// Anything else the filesystem said.
    IoError(String),
}

impl Reason {
    /// The stable code of design section 4.6.
    pub fn code(&self) -> &'static str {
        match self {
            Reason::Pm(r) => r.code(),
            Reason::NoSeed => "no_seed",
            Reason::KeyDiffers => "key_differs",
            Reason::NoNodeModules => "no_node_modules",
            Reason::TargetNotIgnored => "target_not_ignored",
            Reason::TargetExists => "target_exists",
            Reason::EndArtefactMissing => "end_artefact_missing",
            Reason::UnknownDotEntry => "unknown_dot_entry",
            Reason::SourceBusy => "source_busy",
            Reason::SourceChangedDuringCapture => "source_changed_during_capture",
            Reason::UnsafeSymlink => "unsafe_symlink",
            Reason::UnsafeEntry => "unsafe_entry",
            Reason::SeedIncomplete => "seed_incomplete",
            Reason::SeedShapeDiffers => "seed_shape_differs",
            Reason::SeedContentDiffers => "seed_content_differs",
            Reason::VolumeUnsupported(_) => "volume_unsupported",
            Reason::Cancelled => "cancelled",
            Reason::BudgetExceeded => "budget_exceeded",
            Reason::PmCheckFailed => "pm_check_failed",
            Reason::PmCheckModifiedTree => "pm_check_modified_tree",
            Reason::DiskFull => "disk_full",
            Reason::LockBusy => "lock_busy",
            Reason::IoError(_) => "io_error",
        }
    }

    /// Maps an I/O error: `ENOSPC` and `EDQUOT` are [`Reason::DiskFull`].
    pub fn from_io(e: &std::io::Error) -> Reason {
        match e.raw_os_error() {
            Some(libc::ENOSPC | libc::EDQUOT) => Reason::DiskFull,
            _ => Reason::IoError(e.kind().to_string()),
        }
    }
}

impl From<Refusal> for Reason {
    fn from(r: Refusal) -> Self {
        Reason::Pm(r)
    }
}

impl From<std::io::Error> for Reason {
    fn from(e: std::io::Error) -> Self {
        Reason::from_io(&e)
    }
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Reason::Pm(r) => write!(f, "{r}"),
            Reason::VolumeUnsupported(why) => write!(f, "volume_unsupported: {why}"),
            Reason::IoError(why) => write!(f, "io_error: {why}"),
            other => f.write_str(other.code()),
        }
    }
}

impl std::error::Error for Reason {}

/// What kind of attempt a log line records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Capture,
    Materialize,
    Sweep,
    Evict,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Capture => "capture",
            Kind::Materialize => "materialize",
            Kind::Sweep => "sweep",
            Kind::Evict => "evict",
        }
    }
}

/// One line of the log.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub kind: Kind,
    /// `seeded`, `materialized`, `published_partial`, `rolled_back`, `refused`, `swept`,
    /// `evicted`, `killed`.
    pub outcome: &'static str,
    pub reason: Option<String>,
    /// First 12 hex characters of the key hash, when there is one.
    pub key: Option<String>,
    pub dirs: u64,
    pub entries: u64,
    pub bytes: u64,
    pub ms: u64,
    /// A free-text count or note without paths (for example `left_in_place=1`).
    pub note: Option<String>,
}

impl Event {
    pub fn new(kind: Kind, outcome: &'static str) -> Self {
        Event {
            kind,
            outcome,
            reason: None,
            key: None,
            dirs: 0,
            entries: 0,
            bytes: 0,
            ms: 0,
            note: None,
        }
    }

    /// The JSON line, without the newline. `now_unix` is seconds since the epoch.
    pub fn to_json(&self, now_unix: u64) -> Value {
        json!({
            "ts": now_unix,
            "kind": self.kind.as_str(),
            "outcome": self.outcome,
            "reason": self.reason,
            "key": self.key,
            "dirs": self.dirs,
            "entries": self.entries,
            "bytes": self.bytes,
            "ms": self.ms,
            "note": self.note,
        })
    }
}

/// Appends `event` to `events_file`. A write error is returned and must be ignored by
/// callers: the log is never a reason to fail anything.
pub fn append(events_file: &Path, event: &Event, now_unix: u64) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(&event.to_json(now_unix)).expect("json serializes");
    line.push(b'\n');
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(events_file)?;
    // One write call: `O_APPEND` makes it atomic for a line this short.
    f.write_all(&line)
}

/// Every parsed line of the log, oldest first; a line that does not parse is skipped.
pub fn read_all(events_file: &Path) -> Vec<Value> {
    std::fs::read_to_string(events_file)
        .map(|t| {
            t.lines()
                .filter_map(|l| serde_json::from_str(l).ok())
                .collect()
        })
        .unwrap_or_default()
}
