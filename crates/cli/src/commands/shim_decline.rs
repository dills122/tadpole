//! Reads why the shim last passed a new worktree to plain Git, for one hint in `doctor`.
//!
//! The shim's event files are not trusted:
//!
//! - the `tadpole` and `spool` folders and the file itself must not be links, and the file must
//!   be a regular one;
//! - of a large file only the last part is read, and a very long line is skipped;
//! - only the reasons listed in `decline_hint` are put into words;
//! - the setting's name is checked again and the path is quoted. Both are only shown: nothing
//!   from the file is run or opened.

use std::path::Path;

use serde_json::Value;

use super::str_of;

/// Read at most the two capped v1 spool files, newest complete line first.
/// A requested path does not establish that Git completed the add.
pub(super) fn last_shim_decline(common: &Path) -> Option<String> {
    use std::fs::{symlink_metadata, OpenOptions};
    use std::io::{Read, Seek, SeekFrom};
    use std::os::unix::fs::OpenOptionsExt;

    // Rotation precedes the append, so one final line can cross the cap.
    const MAX_LINE: usize = 2048;
    const MAX_READ: u64 = 256 * 1024 + MAX_LINE as u64;

    let state = common.join("tadpole");
    let dir = state.join("spool");
    if !common.is_absolute()
        || !symlink_metadata(&state).ok()?.is_dir()
        || !symlink_metadata(&dir).ok()?.is_dir()
    {
        return None;
    }
    ["events.jsonl", "events.old.jsonl"]
        .iter()
        .find_map(|name| {
            let mut file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(dir.join(name))
                .ok()?;
            let meta = file.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            let start = meta.len().saturating_sub(MAX_READ);
            file.seek(SeekFrom::Start(start)).ok()?;
            let mut bytes = Vec::new();
            file.take(MAX_READ).read_to_end(&mut bytes).ok()?;
            let mut lines = bytes.split(|b| *b == b'\n');
            if start > 0 {
                lines.next(); // The first line may start before the window.
            }
            lines.next_back(); // Ignore an incomplete final line.
            lines.rev().find_map(|line| {
                if line.len() >= MAX_LINE {
                    return None;
                }
                let event: Value = serde_json::from_slice(line).ok()?;
                if event["v"] != 1 || event["kind"] != "declined" {
                    return None;
                }
                decline_hint(&event)
            })
        })
}

fn decline_hint(event: &Value) -> Option<String> {
    let why = str_of(event, "why");
    let reason = match why {
        "injected_config_not_allowed" => "injected Git config outside the allowed list",
        "malformed_injected_config" => "incomplete or invalid injected Git config",
        "redirected_environment" => "a Git environment override",
        "unsupported_form" => "an unsupported worktree add form",
        _ => return None,
    };
    let mut hint = format!("{reason}.");
    if why == "injected_config_not_allowed" {
        // The spool is untrusted. Revalidate the name and quote the path for
        // display only. Neither field is a command or a filesystem input.
        if let Some(key) = tadpole_core::git::diagnostic_key_name(str_of(event, "key")) {
            hint.push_str(&format!(" The first rejected key was {key}."));
        }
        let path = str_of(event, "path");
        if Path::new(path).is_absolute() && path.len() <= 512 && !path.contains(char::is_control) {
            hint.push_str(&format!(" The requested worktree was {path:?}."));
            return Some(hint);
        }
    }
    hint.push_str(" The record does not identify the worktree.");
    Some(hint)
}
