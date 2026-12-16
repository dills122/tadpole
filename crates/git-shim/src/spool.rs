//! The spool: one JSON line per event, appended for the daemon to read.
//!
//! The format, the reading rules and the reasons are in
//! `docs/gates/evidence/shim-spool.md`; that document is the contract.
//!
//! This module is best-effort and silent. [`record`] never returns an error,
//! never panics on bad input, never waits on a lock, a FIFO or the daemon, and
//! never writes anywhere but `<git common dir>/tadpole/spool/`, which it
//! reaches only through real directories and regular files (no symlink is
//! followed). The caller records only for an enabled repository.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::report::Outcome;

/// Cap of one spool file. At or above it the next append rotates first.
pub const FILE_CAP: u64 = 256 * 1024;
/// Longest line, newline included.
pub const MAX_LINE: usize = 2048;
/// Longest string value; longer ones are cut at a character boundary.
pub const MAX_STR: usize = 512;
/// Environment variable a launcher may set to name itself.
pub const LAUNCHER_ENV: &str = "TADPOLE_LAUNCHER";

const CURRENT: &str = "events.jsonl";
const OLD: &str = "events.old.jsonl";

/// Who called, as facts (the daemon maps them to a launcher name).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launcher {
    pub label: Option<String>,
    pub shim_dir: Option<String>,
    pub parent_pid: u32,
    pub parent_exe: Option<String>,
    /// The name (never the path) of the first `<Name>.app` folder in the parent's resolved
    /// executable path, for example `Claude.app`. `None` when the parent is not inside an app.
    pub app: Option<String>,
}

impl Launcher {
    /// Reads this process's facts. Nothing is run and no process table is
    /// walked: the parent's executable name only.
    pub fn current() -> Launcher {
        let parent_pid = unsafe { libc::getppid() }.max(0) as u32;
        let path = parent_path(parent_pid);
        Launcher {
            label: std::env::var(LAUNCHER_ENV).ok().filter(|v| valid_label(v)),
            shim_dir: std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|d| d.to_string_lossy().into_owned())),
            parent_pid,
            parent_exe: path.as_deref().and_then(parent_exe_from_path),
            app: path.as_deref().and_then(app_from_path),
        }
    }
}

/// `[A-Za-z0-9._-]{1,64}`.
pub fn valid_label(v: &str) -> bool {
    (1..=64).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

#[cfg(target_os = "macos")]
fn parent_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let mut buf = vec![0u8; 4096];
    // SAFETY: `buf` is valid for `buf.len()` bytes; the call writes a path of at
    // most that many and returns its length, or 0 or less on failure.
    let n = unsafe {
        libc::proc_pidpath(
            i32::try_from(pid).ok()?,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
        )
    };
    if n <= 0 {
        return None;
    }
    buf.truncate(n as usize);
    Some(String::from_utf8_lossy(&buf).into_owned())
}

#[cfg(not(target_os = "macos"))]
fn parent_path(pid: u32) -> Option<String> {
    let path = fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    Some(path.to_string_lossy().into_owned())
}

/// Longest app name recorded. A longer one is left out, so the line stays well under
/// [`MAX_LINE`].
const MAX_APP: usize = 100;

/// The first `<Name>.app` folder in a path, as the name only (`ChatGPT.app`), or `None`.
///
/// The daemon maps the name to a launcher; the path is never recorded. A component must have
/// a non-empty name before `.app` (`/x/.app/y` is not a bundle).
fn app_from_path(path: &str) -> Option<String> {
    path.split('/')
        .find(|c| c.len() > ".app".len() && c.ends_with(".app"))
        .filter(|c| c.len() <= MAX_APP)
        .map(str::to_owned)
}

/// The name the daemon sees for a parent's executable path.
///
/// Normally the last path component. One exception: Claude Code installs itself as
/// `<dir>/claude/versions/<version>` and `~/.local/bin/claude` is a symlink to it, so the
/// resolved path (what the process table reports) ends in a version number, never in
/// `claude`. A path whose last two directories are exactly `claude/versions` is named
/// `claude`. Anything else is unchanged, and nothing here can fail a request: no match
/// means the old answer.
fn parent_exe_from_path(path: &str) -> Option<String> {
    let name = last_component(path)?;
    let mut dirs = path.rsplit('/').skip(1);
    if dirs.next() == Some("versions") && dirs.next() == Some("claude") {
        return Some("claude".to_owned());
    }
    Some(name)
}

fn last_component(path: &str) -> Option<String> {
    let name = path.rsplit('/').next()?;
    (!name.is_empty()).then(|| name.to_owned())
}

/// Appends the line for `outcome` to the spool of the repository whose Git
/// common directory is `common`. Every failure is dropped.
pub fn record(common: &Path, outcome: &Outcome, launcher: &Launcher) {
    let (now_ms, pid, seq) = stamp();
    if let Some(line) = build_line(common, outcome, launcher, now_ms, pid, seq) {
        append(&common.join("tadpole").join("spool"), line.as_bytes());
    }
}

fn stamp() -> (u128, u32, u32) {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    (now_ms, std::process::id(), seq)
}

/// Per-process counter: two events of one process never share an id.
static SEQ: AtomicU32 = AtomicU32::new(0);

fn header(kind: &str, now_ms: u128, pid: u32, seq: u32) -> String {
    let mut out = String::with_capacity(512);
    out.push_str("{\"v\":1,\"id\":");
    string(&mut out, &format!("{now_ms}-{pid}-{seq}"));
    out.push_str(&format!(",\"at\":{}", now_ms / 1000));
    out.push_str(",\"kind\":");
    string(&mut out, kind);
    out
}

/// The spool location identifies the repository. Never persist a redirect
/// (such as GIT_DIR) or launcher metadata on an early handoff.
pub(crate) fn record_early_decline(
    common: &Path,
    why: &'static str,
    key: Option<&str>,
    path: Option<&Path>,
) {
    let (now_ms, pid, seq) = stamp();
    let mut out = header("declined", now_ms, pid, seq);
    out.push_str(",\"why\":");
    string(&mut out, why);
    if why == "injected_config_not_allowed" {
        if let Some(name) = key {
            out.push_str(",\"key\":");
            string(&mut out, name);
        }
        // A truncated path could name a different worktree.
        if let Some(path) = path
            .and_then(Path::to_str)
            .filter(|s| s.len() <= MAX_STR && !s.contains(char::is_control))
        {
            out.push_str(",\"path\":");
            string(&mut out, path);
        }
    }
    out.push_str("}\n");
    if out.len() <= MAX_LINE {
        append(&common.join("tadpole").join("spool"), out.as_bytes());
    }
}

/// The finished line (with its newline), or `None` if it would exceed
/// [`MAX_LINE`]. `now_ms` is unix milliseconds.
pub fn build_line(
    common: &Path,
    outcome: &Outcome,
    launcher: &Launcher,
    now_ms: u128,
    pid: u32,
    seq: u32,
) -> Option<String> {
    let kind = match outcome {
        Outcome::Created { .. } => "created",
        Outcome::Delegated { .. } => "delegated",
        Outcome::Declined { .. } => "declined",
        Outcome::Failed { .. } => "failed",
    };
    let mut out = header(kind, now_ms, pid, seq);
    // The spool location identifies the repository. An early pass-through
    // must not persist a redirect (such as GIT_DIR) or any launcher paths.
    if let Outcome::Declined { why } = outcome {
        if matches!(
            *why,
            "injected_config_not_allowed"
                | "malformed_injected_config"
                | "redirected_environment"
                | "unsupported_form"
                | "not_utf8"
                | "path_form"
        ) {
            out.push_str(",\"why\":");
            string(&mut out, why);
            out.push_str("}\n");
            return Some(out);
        }
    }
    out.push_str(",\"repo\":");
    string(&mut out, &common.to_string_lossy());
    out.push_str(",\"launcher\":{\"label\":");
    opt_string(&mut out, launcher.label.as_deref());
    out.push_str(",\"shim_dir\":");
    opt_string(&mut out, launcher.shim_dir.as_deref());
    out.push_str(&format!(",\"parent_pid\":{}", launcher.parent_pid));
    out.push_str(",\"parent_exe\":");
    opt_string(&mut out, launcher.parent_exe.as_deref());
    // Additive (2026-12-09): present only when the parent runs inside an app bundle.
    if let Some(app) = launcher.app.as_deref() {
        out.push_str(",\"app\":");
        string(&mut out, app);
    }
    out.push('}');
    match outcome {
        Outcome::Created { path, branch, form } => {
            out.push_str(",\"path\":");
            string(&mut out, &path.to_string_lossy());
            out.push_str(",\"target\":");
            string(
                &mut out,
                if branch.is_some() {
                    "new_branch"
                } else {
                    "detached"
                },
            );
            if let Some(b) = branch {
                out.push_str(",\"branch\":");
                string(&mut out, b);
            }
            out.push_str(",\"form\":");
            string(&mut out, form.wire_name());
        }
        Outcome::Delegated { reason } => {
            out.push_str(",\"reason\":");
            string(&mut out, reason);
        }
        Outcome::Declined { why } => {
            out.push_str(",\"why\":");
            string(&mut out, why);
        }
        Outcome::Failed {
            path,
            op,
            no_space,
            cause,
        } => {
            out.push_str(",\"path\":");
            string(&mut out, &path.to_string_lossy());
            if let Some(op) = op {
                out.push_str(",\"op\":");
                string(&mut out, op);
            }
            out.push_str(&format!(",\"no_space\":{no_space}"));
            if let Some(cause) = cause {
                out.push_str(",\"cause\":");
                string(&mut out, cause);
            }
        }
    }
    out.push_str("}\n");
    (out.len() <= MAX_LINE).then_some(out)
}

fn opt_string(out: &mut String, v: Option<&str>) {
    match v {
        Some(s) => string(out, s),
        None => out.push_str("null"),
    }
}

/// A JSON string, cut at [`MAX_STR`] bytes on a character boundary.
fn string(out: &mut String, s: &str) {
    let mut end = s.len().min(MAX_STR);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    out.push('"');
    for c in s[..end].chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Creates the spool directory if needed (a real directory only), rotates a
/// full file, and appends `line` in one `write`. Silent on every failure.
fn append(dir: &Path, line: &[u8]) {
    let _ = try_append(dir, line);
}

fn try_append(dir: &Path, line: &[u8]) -> Option<()> {
    match fs::symlink_metadata(dir) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return None,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::DirBuilder::new().mode(0o700).create(dir).ok()?;
            if !fs::symlink_metadata(dir).ok()?.is_dir() {
                return None;
            }
        }
        Err(_) => return None,
    }
    let current = dir.join(CURRENT);
    match fs::symlink_metadata(&current) {
        Ok(m) if m.is_file() => {
            if m.len() >= FILE_CAP {
                rotate(dir, &current, &m);
            }
        }
        Ok(_) => return None,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    // No symlink and no FIFO: O_NOFOLLOW refuses a link, O_NONBLOCK keeps a
    // FIFO without a reader from blocking the open, and the file type is
    // checked on the descriptor itself.
    let mut file: File = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&current)
        .ok()?;
    let meta = file.metadata().ok()?;
    // Fail closed: a file still at the cap means rotation did not happen (a
    // read-only directory, a directory at `events.old.jsonl`, a lost race).
    if !meta.is_file() || meta.len() >= FILE_CAP {
        return None;
    }
    file.write_all(line).ok()
}

/// Renames the full file to `events.old.jsonl`, unless it is no longer the file
/// that was measured.
fn rotate(dir: &Path, current: &Path, measured: &fs::Metadata) {
    let Ok(now) = fs::symlink_metadata(current) else {
        return;
    };
    if now.dev() != measured.dev() || now.ino() != measured.ino() {
        return;
    }
    let _ = fs::rename(current, dir.join(OLD));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::Form;
    use std::path::PathBuf;

    fn launcher() -> Launcher {
        Launcher {
            label: Some("claude_cli".into()),
            shim_dir: Some("/s/claude_cli".into()),
            parent_pid: 7,
            parent_exe: Some("claude".into()),
            app: None,
        }
    }

    fn created() -> Outcome {
        Outcome::Created {
            path: PathBuf::from("/w/wt"),
            branch: Some("feat".into()),
            form: Form::ImplicitHead,
        }
    }

    #[test]
    fn a_created_line_has_the_documented_shape() {
        let line = build_line(
            Path::new("/r/.git"),
            &created(),
            &launcher(),
            1_765_065_600_123,
            42,
            0,
        )
        .unwrap();
        assert_eq!(
            line,
            "{\"v\":1,\"id\":\"1765065600123-42-0\",\"at\":1765065600,\"kind\":\"created\",\
\"repo\":\"/r/.git\",\"launcher\":{\"label\":\"claude_cli\",\"shim_dir\":\"/s/claude_cli\",\
\"parent_pid\":7,\"parent_exe\":\"claude\"},\"path\":\"/w/wt\",\"target\":\"new_branch\",\
\"branch\":\"feat\",\"form\":\"implicit_head\"}\n"
        );
    }

    #[test]
    fn other_kinds_carry_their_own_fields_and_nulls_are_null() {
        let l = Launcher {
            label: None,
            shim_dir: None,
            parent_pid: 1,
            parent_exe: None,
            app: None,
        };
        let c = Path::new("/r/.git");
        let d = build_line(
            c,
            &Outcome::Delegated {
                reason: "force_flag",
            },
            &l,
            5000,
            1,
            0,
        )
        .unwrap();
        assert!(d.contains("\"kind\":\"delegated\"") && d.contains("\"reason\":\"force_flag\""));
        assert!(d.contains("\"label\":null,\"shim_dir\":null"));
        assert!(d.contains("\"parent_exe\":null"));
        let n = build_line(
            c,
            &Outcome::Declined {
                why: "refused_busy",
            },
            &l,
            5000,
            1,
            0,
        )
        .unwrap();
        assert!(n.contains("\"kind\":\"declined\"") && n.contains("\"why\":\"refused_busy\""));
        let f = build_line(
            c,
            &Outcome::Failed {
                path: "/w/x".into(),
                op: Some("op-1".into()),
                no_space: true,
                cause: Some("git worktree exited 255: fatal: cannot lock ref".into()),
            },
            &l,
            5000,
            1,
            0,
        )
        .unwrap();
        assert!(f.contains("\"kind\":\"failed\"") && f.contains("\"op\":\"op-1\""));
        assert!(f.contains("\"no_space\":true"));
        assert!(f.contains("\"cause\":\"git worktree exited 255: fatal: cannot lock ref\""));
        let detached = build_line(
            c,
            &Outcome::Created {
                path: "/w/y".into(),
                branch: None,
                form: Form::ExplicitCommit,
            },
            &l,
            5000,
            1,
            0,
        )
        .unwrap();
        assert!(detached.contains("\"target\":\"detached\"") && !detached.contains("branch"));
    }

    #[test]
    fn strings_are_escaped_and_cut_on_a_character_boundary() {
        let weird = Outcome::Created {
            path: PathBuf::from("/w/q\"uote\\back\nnew\u{1}\u{7f}é"),
            branch: None,
            form: Form::ExplicitCommit,
        };
        let line = build_line(Path::new("/r"), &weird, &launcher(), 1000, 1, 0).unwrap();
        assert!(
            line.ends_with("}\n") && line.matches('\n').count() == 1,
            "{line:?}"
        );
        let v: serde_json::Value = serde_json::from_str(&line).expect(&line);
        assert_eq!(v["kind"], "created");
        assert_eq!(v["path"], "/w/q\"uote\\back\nnew\u{1}\u{7f}é");
        // 600 two-byte characters: cut at 512 bytes, never inside a character.
        let long = Outcome::Created {
            path: PathBuf::from("é".repeat(600)),
            branch: None,
            form: Form::ExplicitCommit,
        };
        let line = build_line(Path::new("/r"), &long, &launcher(), 1000, 1, 0).unwrap();
        let start = line.find("\"path\":\"").unwrap() + 8;
        let end = line[start..].find('"').unwrap();
        assert_eq!(line[start..start + end].len(), 512);
    }

    #[test]
    fn a_line_that_cannot_fit_is_dropped() {
        let big = Launcher {
            label: Some("l".repeat(64)),
            shim_dir: Some("d".repeat(MAX_STR)),
            parent_pid: u32::MAX,
            parent_exe: Some("e".repeat(MAX_STR)),
            app: None,
        };
        let out = Outcome::Created {
            path: PathBuf::from("p".repeat(MAX_STR)),
            branch: Some("b".repeat(MAX_STR)),
            form: Form::ExplicitCommit,
        };
        // repo + shim_dir + exe + path + branch at 512 each is 2.5 KiB.
        assert!(build_line(Path::new(&"r".repeat(600)), &out, &big, 1, 1, 0).is_none());
    }

    #[test]
    fn the_app_name_is_added_only_when_there_is_one_and_old_lines_are_unchanged() {
        let base = build_line(Path::new("/r/.git"), &created(), &launcher(), 1, 1, 0).unwrap();
        assert!(!base.contains("\"app\""), "no app, no field: {base}");
        let with = Launcher {
            app: Some("Claude.app".into()),
            ..launcher()
        };
        let line = build_line(Path::new("/r/.git"), &created(), &with, 1, 1, 0).unwrap();
        assert!(
            line.contains("\"parent_exe\":\"claude\",\"app\":\"Claude.app\"},"),
            "{line}"
        );
        // Everything but the one extra field is the line it was.
        assert_eq!(line.replace(",\"app\":\"Claude.app\"", ""), base);
        let v: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["launcher"]["app"], "Claude.app");
    }

    #[test]
    fn the_app_name_is_the_first_app_folder_in_the_path_and_never_a_path() {
        for (p, want) in [
            ("/Applications/ChatGPT.app/Contents/MacOS/ChatGPT", Some("ChatGPT.app")),
            (
                "/Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper.app/Contents/MacOS/Code Helper",
                Some("Visual Studio Code.app"),
            ),
            (
                "/Applications/Agent Orchestrator.app/Contents/Resources/daemon/ao",
                Some("Agent Orchestrator.app"),
            ),
            ("/Users/u/Applications/Cursor.app/Contents/MacOS/Cursor", Some("Cursor.app")),
            ("/bin/zsh", None),
            ("/Users/u/.local/share/claude/versions/2.1.341", None),
            // A folder that merely ends in `app`, or a file named `.app`, is not an app bundle.
            ("/opt/myapp/bin/tool", None),
            ("/x/.app/y", None),
            ("", None),
        ] {
            assert_eq!(app_from_path(p).as_deref(), want, "{p}");
        }
        // An absurdly long name is not recorded: the line stays small.
        let long = format!("/Applications/{}.app/Contents/MacOS/x", "n".repeat(200));
        assert_eq!(app_from_path(&long), None);
    }

    fn id_of(line: &str) -> String {
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        v["id"].as_str().unwrap().to_owned()
    }

    #[test]
    fn ids_differ_for_the_same_millisecond_across_pids_and_within_one_process() {
        let c = Path::new("/r/.git");
        let (o, l) = (created(), launcher());
        let mut ids = std::collections::HashSet::new();
        // Same millisecond: different shims (pids) and one shim's own events.
        for pid in [100u32, 101, 102] {
            for seq in 0..3u32 {
                let line = build_line(c, &o, &l, 1_765_065_600_123, pid, seq).unwrap();
                assert!(
                    ids.insert(id_of(&line)),
                    "duplicate id for pid {pid} seq {seq}"
                );
            }
        }
        // Rotation does not enter the id: the same inputs would collide, the
        // distinct ones above cannot, in either file.
        assert_eq!(ids.len(), 9);
    }

    #[test]
    fn record_gives_each_event_of_a_process_a_fresh_sequence_number() {
        let tmp = tempdir("seq");
        fs::create_dir_all(tmp.join("tadpole")).unwrap();
        for _ in 0..5 {
            record(&tmp, &created(), &launcher());
        }
        let text = fs::read_to_string(tmp.join("tadpole/spool").join(CURRENT)).unwrap();
        let ids: std::collections::HashSet<_> = text.lines().map(id_of).collect();
        assert_eq!(ids.len(), 5, "{text}");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn launcher_labels_are_plain_names() {
        for ok in ["orchestrator", "a", "x.y-z_1", &"l".repeat(64)] {
            assert!(valid_label(ok), "{ok}");
        }
        for bad in ["", "a b", "x/y", "é", "a\n", &"l".repeat(65)] {
            assert!(!valid_label(bad), "{bad:?}");
        }
    }

    #[test]
    fn the_parent_is_a_name_not_a_path() {
        let l = Launcher::current();
        assert!(l.parent_pid > 0);
        if let Some(exe) = l.parent_exe {
            assert!(!exe.contains('/') && !exe.is_empty(), "{exe}");
        }
        assert_eq!(last_component("/a/b/claude").as_deref(), Some("claude"));
        assert_eq!(last_component("/a/b/"), None);
    }

    #[test]
    fn a_versioned_claude_binary_is_named_claude() {
        // `proc_pidpath` gives the resolved path: `~/.local/bin/claude` is a symlink to
        // `~/.local/share/claude/versions/<version>`, so the last component is a version.
        for p in [
            "/Users/u/.local/share/claude/versions/2.1.341",
            "/Users/u/.local/share/claude/versions/2.1.337",
            "/opt/claude/versions/9.9.9",
        ] {
            assert_eq!(parent_exe_from_path(p).as_deref(), Some("claude"), "{p}");
        }
    }

    #[test]
    fn other_parents_keep_their_last_component() {
        for (p, want) in [
            ("/Users/u/.local/bin/claude", "claude"),
            ("/bin/zsh", "zsh"),
            (
                "/Applications/Agent Orchestrator.app/Contents/Resources/daemon/ao",
                "ao",
            ),
            // `versions` under some other program is not Claude.
            ("/usr/local/share/node/versions/20.1.0", "20.1.0"),
            // Only the exact two directories count, not a deeper path.
            ("/x/claude/versions/2.1.341/bin/tool", "tool"),
            ("/claude-extras/versions/1.0.0", "1.0.0"),
        ] {
            assert_eq!(parent_exe_from_path(p).as_deref(), Some(want), "{p}");
        }
        // Fails open: nothing to name stays nothing.
        assert_eq!(parent_exe_from_path("/a/b/"), None);
        assert_eq!(parent_exe_from_path(""), None);
        assert_eq!(parent_exe_from_path("claude"), Some("claude".into()));
        assert_eq!(parent_exe_from_path("versions/1.0"), Some("1.0".into()));
    }

    #[test]
    fn append_creates_the_directory_and_rotates_at_the_cap() {
        let tmp = tempdir("append");
        let dir = tmp.join("tadpole/spool");
        fs::create_dir_all(tmp.join("tadpole")).unwrap();
        append(&dir, b"one\n");
        append(&dir, b"two\n");
        assert_eq!(fs::read_to_string(dir.join(CURRENT)).unwrap(), "one\ntwo\n");
        assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);
        assert_eq!(
            fs::metadata(dir.join(CURRENT)).unwrap().mode() & 0o777,
            0o600
        );
        let full = vec![b'x'; FILE_CAP as usize];
        fs::write(dir.join(CURRENT), &full).unwrap();
        append(&dir, b"three\n");
        assert_eq!(fs::read(dir.join(OLD)).unwrap(), full);
        assert_eq!(fs::read_to_string(dir.join(CURRENT)).unwrap(), "three\n");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_full_file_that_cannot_be_rotated_drops_the_event_and_stays_at_the_cap() {
        use std::os::unix::fs::PermissionsExt;
        // (label, how rotation is made to fail)
        type Break = &'static dyn Fn(&Path);
        let cases: &[(&str, Break)] = &[
            ("read-only spool directory", &|dir| {
                fs::set_permissions(dir, fs::Permissions::from_mode(0o500)).unwrap();
            }),
            ("a directory at events.old.jsonl", &|dir| {
                fs::create_dir_all(dir.join(OLD)).unwrap();
            }),
        ];
        for (label, break_rotation) in cases {
            let tmp = tempdir("norotate");
            let dir = tmp.join("tadpole/spool");
            fs::create_dir_all(&dir).unwrap();
            let full = vec![b'x'; FILE_CAP as usize];
            fs::write(dir.join(CURRENT), &full).unwrap();
            // The file itself stays writable; only rotating it away fails.
            break_rotation(&dir);
            for _ in 0..3 {
                append(&dir, b"one more event\n");
            }
            let len = fs::metadata(dir.join(CURRENT)).unwrap().len();
            assert_eq!(
                len, FILE_CAP,
                "{label}: the file must not grow past the cap"
            );
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
            let _ = fs::remove_dir_all(&tmp);
        }
    }

    #[test]
    fn append_refuses_links_and_other_file_types() {
        use std::os::unix::fs::symlink;
        let tmp = tempdir("refuse");
        let dir = tmp.join("spool");
        fs::create_dir_all(tmp.join("elsewhere")).unwrap();
        symlink(tmp.join("elsewhere"), &dir).unwrap();
        append(&dir, b"x\n");
        assert!(fs::read_dir(tmp.join("elsewhere"))
            .unwrap()
            .next()
            .is_none());
        fs::remove_file(&dir).unwrap();
        fs::create_dir_all(dir.join(CURRENT)).unwrap();
        append(&dir, b"x\n");
        assert!(fs::read_dir(dir.join(CURRENT)).unwrap().next().is_none());
        let _ = fs::remove_dir_all(&tmp);
    }

    fn tempdir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tp-spool-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::canonicalize(dir).unwrap()
    }
}
