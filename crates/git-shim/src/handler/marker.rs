//! Reads the enabled marker of a repository.
//!
//! # The enabled marker
//!
//! `<git common dir>/tadpole/enabled`, a regular file (not a symlink, in a
//! directory that is not a symlink) of at most [`MARKER_MAX_LEN`] bytes whose
//! content, after dropping **one** trailing `\n`, is exactly one of:
//!
//! | content | meaning |
//! |---|---|
//! | `enabled` | the repository is enrolled and not paused: create through the clone backend |
//! | `paused` | enrolled but paused: plain Git |
//!
//! A missing, unreadable, oversized, non-regular or unrecognised marker is
//! plain Git (`Off`). The match is exact and case-sensitive; no other text, no
//! extra whitespace, no second line. The marker is read once per invocation. A
//! pause does not interrupt a creation that already began.
//!
//! # Order
//!
//! The state directory's old name is looked for first: with an entry of that
//! name the marker is not read at all. Then kind and size are checked before the
//! file is opened, and one byte more than allowed is asked for, so a file that
//! grew in between is `Off` too.

use std::io::Read;
use std::path::Path;

/// Largest marker the shim reads. `enabled\n` is 8 bytes.
pub(super) const MARKER_MAX_LEN: u64 = 16;

/// What the marker file says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Marker {
    Enabled,
    Paused,
    /// Missing, unreadable or not in the documented format.
    Off,
}

/// The state directory name before the rename. An entry of this name, of any kind, means the
/// repository is not migrated.
const LEGACY_STATE_DIR: &str = "treepool"; // legacy-name: un-migrated state means plain Git

/// Reads `<common>/tadpole/enabled`. See the module docs for the format.
pub(super) fn read_marker(common: &Path) -> Marker {
    // An old-name state entry (of any kind) means the repository is not migrated yet, or
    // could not be: plain Git. The shim never creates against half-moved state and never
    // migrates (R1 change request, section 3 rule 3). One extra `lstat` on the hot path.
    if std::fs::symlink_metadata(common.join(LEGACY_STATE_DIR)).is_ok() {
        return Marker::Off;
    }
    let dir = common.join("tadpole");
    let Ok(dir_meta) = std::fs::symlink_metadata(&dir) else {
        return Marker::Off;
    };
    if !dir_meta.is_dir() {
        return Marker::Off;
    }
    let file = dir.join("enabled");
    let Ok(meta) = std::fs::symlink_metadata(&file) else {
        return Marker::Off;
    };
    if !meta.is_file() || meta.len() > MARKER_MAX_LEN {
        return Marker::Off;
    }
    let Ok(f) = std::fs::File::open(&file) else {
        return Marker::Off;
    };
    // Read one byte more than allowed: a file that grew since the check is off.
    let mut bytes = Vec::new();
    if f.take(MARKER_MAX_LEN + 1).read_to_end(&mut bytes).is_err()
        || bytes.len() as u64 > MARKER_MAX_LEN
    {
        return Marker::Off;
    }
    parse_marker(&bytes)
}

/// The marker's content as the format defines it.
pub(super) fn parse_marker(bytes: &[u8]) -> Marker {
    let body = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    match body {
        b"enabled" => Marker::Enabled,
        b"paused" => Marker::Paused,
        _ => Marker::Off,
    }
}
