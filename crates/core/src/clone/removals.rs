//! Reading the removal journal, and the path side record (issue #423).
//!
//! The daemon writes `<common>/tadpole/removals.log` before it removes a worktree (see the
//! daemon's `removal_journal`): `op_id TAB step TAB state` lines, `state` one of `intent`,
//! `done`, `undone`. That file's format is **unchanged**. It has no path field, and adding
//! one would make every older reader refuse the new lines.
//!
//! The path goes in a **side record**, `<common>/tadpole/removals.paths`: one
//! `op_id TAB escaped path` line per removal, written before the `Intent`. It is
//! informational only: nothing decides anything from it, and a removal does not wait on it.
//! A removal with no path line (an older log, or a record that could not be written) is
//! still listed; it just has no path.
//!
//! [`open_removals`] is the read side for `tadpole doctor`. It **only reads**: it never
//! repairs, closes or deletes a line, and a line it cannot parse is skipped, never guessed
//! at, but counted ([`Removals::damaged_lines`]), so a damaged `intent` is never read as
//! "no unfinished removal" (issue #531 F9). An operation is *open* when its last line is an
//! `intent`.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use crate::clone::journal::append_line;
use crate::types::OpId;

/// The removal journal, inside `<common>/tadpole/`.
pub const FILE: &str = "removals.log";

/// The path side record, inside `<common>/tadpole/`.
pub const PATHS_FILE: &str = "removals.paths";

/// Appends `op_id TAB escaped path` to the side record in `state_dir` (`<common>/tadpole`).
/// It appends the way the journal does (#512 F6): under a lock, after cutting off a torn
/// tail a crash or a full disk left (so the new line never glues onto it and names a path
/// that never existed), in one write call, flushed with `F_FULLFSYNC`, and the directory too
/// when the file is new. The reader ignores a torn tail the next append has not cut yet.
pub fn record_path(state_dir: &Path, op: &OpId, path: &Path) -> io::Result<()> {
    let mut line = Vec::new();
    line.extend_from_slice(op.as_str().as_bytes());
    line.push(b'\t');
    line.extend_from_slice(&escape(path.as_os_str().as_bytes()));
    line.push(b'\n');
    append_line(
        &state_dir.join(PATHS_FILE),
        &line,
        "removal-paths",
        "removal-paths-dir",
    )
    .map_err(|(_, e)| e)
}

/// A removal that was begun and never closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenRemoval {
    pub op_id: OpId,
    /// `remove` or `force-remove`.
    pub step: String,
    /// The worktree it was removing, when the side record has it.
    pub path: Option<PathBuf>,
}

/// What reading the journal found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Removals {
    /// Open removals, in the order they were begun.
    pub open: Vec<OpenRemoval>,
    /// Set when the journal exists but could not be read (the reason, for the person).
    pub unreadable: Option<String>,
    /// Whole lines that could not be parsed and were skipped. One of them may have been an
    /// `intent`, so any count above zero means "an unfinished removal may be hidden". A torn
    /// tail (no newline yet) was never acknowledged and is not counted.
    pub damaged_lines: usize,
}

/// What Git's listing and the disk say, now, about a worktree a removal was begun on
/// (issues #528 and #542). Git's listing alone is not enough: `git worktree remove` that
/// fails part-way can unregister a worktree and leave its folder, or delete the folder and
/// keep the registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observed {
    /// Git does not list it and its folder is gone: the removal finished.
    Gone,
    /// Git lists it and its folder is there. Nothing says whether files in it were deleted.
    Listed,
    /// One of the two is gone and the other is not: the removal stopped part-way.
    Partly {
        /// Git still lists the worktree (and its folder is gone); otherwise Git no longer
        /// lists it and the folder is still there.
        still_listed: bool,
    },
    /// Git's listing or the folder could not be read.
    Unknown,
}

/// Combines Git's listing (`still_listed`) and [`folder_present`]. `None` in either is
/// [`Observed::Unknown`]: unknown never reads as finished.
pub fn observe(still_listed: Option<bool>, folder: Option<bool>) -> Observed {
    match (still_listed, folder) {
        (Some(false), Some(false)) => Observed::Gone,
        (Some(true), Some(true)) => Observed::Listed,
        (Some(still_listed), Some(_)) => Observed::Partly { still_listed },
        _ => Observed::Unknown,
    }
}

/// Whether anything is at `path` (not following a final link). `None` when that cannot be
/// read (a parent the account cannot search, say).
pub fn folder_present(path: &Path) -> Option<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Some(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

/// Whether an absent `path` can be believed gone, rather than on a disk that is not
/// attached (review of #542). The same evidence the daemon's reconcile asks before it
/// drops a missing worktree (`parent_is_live`): the parent directory exists and either holds
/// something or is itself the root of a mounted volume. An unmounted volume leaves no
/// parent, or an empty mount-point folder, so neither vouches. Read-only.
pub fn absent_is_vouched(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Some(parent) = path.parent() else {
        return false;
    };
    let Ok(meta) = fs::metadata(parent) else {
        return false;
    };
    if !meta.is_dir() {
        return false;
    }
    let mount_root = parent
        .parent()
        .and_then(|gp| fs::metadata(gp).ok())
        .is_some_and(|g| g.dev() != meta.dev());
    mount_root || fs::read_dir(parent).is_ok_and(|mut entries| entries.next().is_some())
}

/// The removals of the repository at `common` that have an `Intent` and no closing line.
/// No journal means none. Read-only.
pub fn open_removals(common: &Path) -> Removals {
    let dir = common.join("tadpole");
    let log = match fs::read(dir.join(FILE)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Removals::default(),
        Err(e) => {
            return Removals {
                open: Vec::new(),
                unreadable: Some(e.kind().to_string()),
                damaged_lines: 0,
            }
        }
    };
    // Order of first appearance, and the last word on each operation.
    let mut order: Vec<String> = Vec::new();
    let mut last: HashMap<String, (String, bool)> = HashMap::new();
    let mut damaged_lines = 0;
    for fields in complete_lines(&log) {
        let (Some(op), Some(step), Some(state)) = (
            fields.first().and_then(|f| text(f)),
            fields.get(1).and_then(|f| text(f)),
            fields.get(2).and_then(|f| text(f)),
        ) else {
            damaged_lines += 1;
            continue;
        };
        if op.is_empty() || step.is_empty() {
            damaged_lines += 1;
            continue;
        }
        let open = match state {
            "intent" => true,
            "done" | "undone" => false,
            _ => {
                damaged_lines += 1;
                continue;
            }
        };
        if !last.contains_key(op) {
            order.push(op.to_owned());
        }
        last.insert(op.to_owned(), (step.to_owned(), open));
    }
    // A side record that cannot be read only costs the paths.
    let mut paths: HashMap<String, PathBuf> = HashMap::new();
    if let Ok(bytes) = fs::read(dir.join(PATHS_FILE)) {
        for fields in complete_lines(&bytes) {
            if let (Some(op), Some(raw)) = (fields.first().and_then(|f| text(f)), fields.get(1)) {
                paths.insert(
                    op.to_owned(),
                    PathBuf::from(OsString::from_vec(unescape(raw))),
                );
            }
        }
    }
    let open = order
        .into_iter()
        .filter_map(|op| {
            let (step, open) = last.remove(&op)?;
            open.then(|| OpenRemoval {
                path: paths.remove(&op),
                op_id: OpId::new(op),
                step,
            })
        })
        .collect();
    Removals {
        open,
        unreadable: None,
        damaged_lines,
    }
}

/// Why removing the state directory `<common>/tadpole` (a purge) must wait, or `None`
/// (issue #531 F10). The removal journal is the only record that a removal may have
/// stopped part-way, so an open `intent`, a journal that cannot be read, or a line that
/// cannot be read (it may be an `intent`) blocks it. Read-only. The words end with a full
/// stop and say what to do.
pub fn purge_blocker(common: &Path) -> Option<String> {
    let log = common.join("tadpole").join(FILE);
    let found = open_removals(common);
    if let Some(why) = found.unreadable {
        return Some(format!(
            "the removal journal {} could not be read ({why}), so an unfinished removal may be \
             recorded in it.",
            log.display()
        ));
    }
    if found.damaged_lines > 0 {
        return Some(format!(
            "{} line(s) of the removal journal {} could not be read, and one may record an \
             unfinished removal. Run `tadpole doctor`; when you have checked, move the file out \
             and purge again.",
            found.damaged_lines,
            log.display()
        ));
    }
    if found.open.is_empty() {
        return None;
    }
    let what: Vec<String> = found
        .open
        .iter()
        .map(|o| match &o.path {
            Some(p) => p.display().to_string(),
            None => format!("operation {}, path not recorded", o.op_id),
        })
        .collect();
    Some(format!(
        "a worktree removal is recorded as unfinished ({}) in {}. Run `tadpole doctor` to see \
         what it left; when you have checked its files, move the file out and purge again.",
        what.join("; "),
        log.display()
    ))
}

/// The acknowledged lines (those ended by a newline; a torn tail is dropped), each split on
/// tabs. Extra fields are kept, so a later format that appends a field still reads.
fn complete_lines(bytes: &[u8]) -> Vec<Vec<&[u8]>> {
    let mut lines: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
    lines.pop();
    lines
        .into_iter()
        .map(|l| l.split(|b| *b == b'\t').collect())
        .collect()
}

fn text(field: &[u8]) -> Option<&str> {
    std::str::from_utf8(field).ok()
}

/// `%XX` for `%`, every control byte (tab, newline, return among them) and DEL; every
/// other byte as it is, so a path round-trips whatever bytes it holds.
fn escape(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    for &b in raw {
        if b == b'%' || b < 0x20 || b == 0x7f {
            out.extend_from_slice(format!("%{b:02X}").as_bytes());
        } else {
            out.push(b);
        }
    }
    out
}

fn unescape(raw: &[u8]) -> Vec<u8> {
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' && i + 2 < raw.len() {
            if let (Some(h), Some(l)) = (hex(raw[i + 1]), hex(raw[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(raw[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn common() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("tadpole")).unwrap();
        dir
    }

    fn write(common: &Path, file: &str, text: &[u8]) {
        fs::write(common.join("tadpole").join(file), text).unwrap();
    }

    #[test]
    fn no_journal_means_nothing_open() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(open_removals(dir.path()), Removals::default());
        let dir = common();
        assert_eq!(open_removals(dir.path()), Removals::default());
    }

    #[test]
    fn an_intent_with_no_closing_line_is_open_and_closed_ones_are_not() {
        let dir = common();
        write(
            dir.path(),
            FILE,
            b"a\tremove\tintent\na\tremove\tdone\nb\tforce-remove\tintent\nc\tremove\tintent\nc\tremove\tundone\nd\tremove\tintent\n",
        );
        let r = open_removals(dir.path());
        let open: Vec<(&str, &str)> = r
            .open
            .iter()
            .map(|o| (o.op_id.as_str(), o.step.as_str()))
            .collect();
        assert_eq!(open, [("b", "force-remove"), ("d", "remove")]);
        assert!(r.unreadable.is_none());
    }

    #[test]
    fn old_lines_without_any_path_still_parse_and_have_no_path() {
        // The format every earlier build wrote: three fields, no side record.
        let dir = common();
        write(dir.path(), FILE, b"op-1\tremove\tintent\n");
        let r = open_removals(dir.path());
        assert_eq!(r.open.len(), 1);
        assert_eq!(r.open[0].path, None);
    }

    #[test]
    fn a_line_with_extra_fields_still_reads_by_its_first_three() {
        let dir = common();
        write(dir.path(), FILE, b"op-1\tremove\tintent\tsomething-later\n");
        assert_eq!(open_removals(dir.path()).open.len(), 1);
    }

    #[test]
    fn a_torn_tail_and_unparsable_lines_are_skipped_not_guessed() {
        let dir = common();
        write(
            dir.path(),
            FILE,
            b"garbage\n\tremove\tintent\nx\t\tintent\ny\tremove\tmaybe\n\xff\tremove\tintent\nok\tremove\tintent\ntorn\tremove\tint",
        );
        let r = open_removals(dir.path());
        assert_eq!(
            r.open.iter().map(|o| o.op_id.as_str()).collect::<Vec<_>>(),
            ["ok"]
        );
        // Issue #531 F9: each skipped whole line is counted, so a damaged `intent` never
        // reads as "no unfinished removal". The torn tail was never acknowledged and is
        // not counted.
        assert_eq!(r.damaged_lines, 5, "{r:?}");
    }

    #[test]
    fn an_open_removal_a_damaged_line_or_an_unreadable_journal_blocks_a_purge() {
        let dir = common();
        assert_eq!(purge_blocker(dir.path()), None, "no journal");
        let state = dir.path().join("tadpole");
        write(dir.path(), FILE, b"a\tremove\tintent\nb\tremove\tintent\n");
        record_path(&state, &OpId::new("a"), Path::new("/w/half")).unwrap();
        let why = purge_blocker(dir.path()).unwrap();
        assert!(why.contains("/w/half"), "{why}");
        assert!(why.contains("operation b, path not recorded"), "{why}");
        assert!(why.contains(FILE) && why.ends_with('.'), "{why}");
        write(dir.path(), FILE, b"a\tremove\tintent\na\tremove\tdone\n");
        assert_eq!(purge_blocker(dir.path()), None, "closed");
        write(dir.path(), FILE, b"a\tremove\tdone\n\xff\n");
        assert!(purge_blocker(dir.path())
            .unwrap()
            .contains("could not be read"));
        fs::remove_file(state.join(FILE)).unwrap();
        fs::create_dir(state.join(FILE)).unwrap();
        assert!(purge_blocker(dir.path())
            .unwrap()
            .contains("could not be read"));
    }

    #[test]
    fn a_damaged_line_alone_is_counted_and_a_clean_journal_counts_none() {
        let dir = common();
        write(
            dir.path(),
            FILE,
            b"a\tremove\tdone\n\xffop\tremove\tintent\n",
        );
        let r = open_removals(dir.path());
        assert!(r.open.is_empty());
        assert_eq!(r.damaged_lines, 1);
        write(dir.path(), FILE, b"a\tremove\tintent\na\tremove\tdone\n");
        assert_eq!(open_removals(dir.path()).damaged_lines, 0);
    }

    #[test]
    fn the_path_is_found_by_operation_id_and_survives_tabs_newlines_and_percent() {
        let dir = common();
        let state = dir.path().join("tadpole");
        write(dir.path(), FILE, b"a\tremove\tintent\nb\tremove\tintent\n");
        let odd = Path::new("/w/a\tb\nc%41\rd e");
        record_path(&state, &OpId::new("a"), odd).unwrap();
        record_path(&state, &OpId::new("b"), Path::new("/w/plain")).unwrap();
        let raw = fs::read(state.join(PATHS_FILE)).unwrap();
        assert_eq!(
            raw.iter().filter(|b| **b == b'\n').count(),
            2,
            "one line per record: no raw newline from the path"
        );
        let r = open_removals(dir.path());
        assert_eq!(r.open[0].path.as_deref(), Some(odd));
        assert_eq!(r.open[1].path.as_deref(), Some(Path::new("/w/plain")));
    }

    #[test]
    fn a_path_that_is_not_utf8_round_trips() {
        let dir = common();
        let state = dir.path().join("tadpole");
        write(dir.path(), FILE, b"a\tremove\tintent\n");
        let odd = PathBuf::from(OsString::from_vec(b"/w/\xff\xfe".to_vec()));
        record_path(&state, &OpId::new("a"), &odd).unwrap();
        assert_eq!(open_removals(dir.path()).open[0].path, Some(odd));
    }

    #[test]
    fn a_torn_path_line_is_ignored() {
        let dir = common();
        write(dir.path(), FILE, b"a\tremove\tintent\n");
        write(dir.path(), PATHS_FILE, b"a\t/w/cut");
        assert_eq!(open_removals(dir.path()).open[0].path, None);
    }

    /// #512 F6: a line a full disk cut short is cut off before the next record, so the next
    /// record never glues onto it (`a\t/w/cu` + `b\t/w/x` must not read as op `a` at
    /// `/w/cub\t/w/x`, with op `b` losing its path).
    #[test]
    fn a_torn_path_line_is_cut_off_before_the_next_record_so_nothing_glues_onto_it() {
        use crate::clone::journal::seam;
        let dir = common();
        let state = dir.path().join("tadpole");
        write(dir.path(), FILE, b"a\tremove\tintent\nb\tremove\tintent\n");
        write(dir.path(), PATHS_FILE, b"a\t/w/cu");
        record_path(&state, &OpId::new("b"), Path::new("/w/x")).unwrap();
        assert_eq!(fs::read(state.join(PATHS_FILE)).unwrap(), b"b\t/w/x\n");
        let paths = |r: Removals| -> Vec<(String, Option<PathBuf>)> {
            r.open
                .into_iter()
                .map(|o| (o.op_id.as_str().to_owned(), o.path))
                .collect()
        };
        assert_eq!(
            paths(open_removals(dir.path())),
            [
                ("a".to_owned(), None),
                ("b".to_owned(), Some("/w/x".into()))
            ]
        );

        // The same through a real short write: the volume fills partway through `c`'s line.
        write(dir.path(), FILE, b"c\tremove\tintent\nd\tremove\tintent\n");
        fs::remove_file(state.join(PATHS_FILE)).unwrap();
        seam::fail_append(0, 4);
        assert!(record_path(&state, &OpId::new("c"), Path::new("/w/long")).is_err());
        record_path(&state, &OpId::new("d"), Path::new("/w/d")).unwrap();
        assert_eq!(
            paths(open_removals(dir.path())),
            [
                ("c".to_owned(), None),
                ("d".to_owned(), Some("/w/d".into()))
            ]
        );
    }

    /// #512 F6: the record is flushed like the journal (`F_FULLFSYNC`), and so is its
    /// directory when the file is first created.
    #[test]
    fn a_path_record_and_a_new_record_files_name_are_flushed() {
        use crate::clone::journal::seam;
        let dir = common();
        let state = dir.path().join("tadpole");
        seam::take_syncs();
        record_path(&state, &OpId::new("a"), Path::new("/w/a")).unwrap();
        assert_eq!(seam::take_syncs(), ["removal-paths", "removal-paths-dir"]);
        record_path(&state, &OpId::new("b"), Path::new("/w/b")).unwrap();
        assert_eq!(seam::take_syncs(), ["removal-paths"]);
    }

    #[test]
    fn an_unreadable_journal_is_said_so_and_nothing_is_changed() {
        let dir = common();
        // A directory where the file should be: a read error that is not "not found".
        fs::create_dir_all(dir.path().join("tadpole").join(FILE)).unwrap();
        let r = open_removals(dir.path());
        assert!(r.open.is_empty());
        assert!(r.unreadable.is_some());
        assert!(dir.path().join("tadpole").join(FILE).is_dir());
    }

    #[test]
    fn only_a_worktree_git_dropped_and_whose_folder_is_gone_reads_as_finished() {
        assert_eq!(observe(Some(false), Some(false)), Observed::Gone);
        assert_eq!(observe(Some(true), Some(true)), Observed::Listed);
        assert_eq!(
            observe(Some(false), Some(true)),
            Observed::Partly {
                still_listed: false
            }
        );
        assert_eq!(
            observe(Some(true), Some(false)),
            Observed::Partly { still_listed: true }
        );
        for unknown in [
            (None, Some(false)),
            (None, Some(true)),
            (Some(false), None),
            (Some(true), None),
            (None, None),
        ] {
            assert_eq!(
                observe(unknown.0, unknown.1),
                Observed::Unknown,
                "{unknown:?}"
            );
        }
    }

    #[test]
    fn a_folder_is_present_missing_or_unknown() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(folder_present(dir.path()), Some(true));
        assert_eq!(folder_present(&dir.path().join("nope")), Some(false));
        // A link to nothing is still something at the path.
        std::os::unix::fs::symlink("nowhere", dir.path().join("link")).unwrap();
        assert_eq!(folder_present(&dir.path().join("link")), Some(true));
        // A parent that cannot be searched: not known (root can search anything).
        let shut = dir.path().join("shut");
        fs::create_dir_all(shut.join("inner")).unwrap();
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
        let seen = folder_present(&shut.join("inner"));
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o755)).unwrap();
        if unsafe { libc::geteuid() } != 0 {
            assert_eq!(seen, None);
        }
    }

    #[test]
    fn an_absent_path_is_believed_gone_only_from_a_parent_that_is_there_and_live() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // A populated parent: believed.
        fs::create_dir_all(root.join("wts/other")).unwrap();
        assert!(absent_is_vouched(&root.join("wts/gone")));
        // No parent (the volume it was on is not mounted): not believed.
        assert!(!absent_is_vouched(&root.join("Volumes/X/wt")));
        // An empty folder where a volume would be mounted: not believed.
        fs::create_dir_all(root.join("empty")).unwrap();
        assert!(!absent_is_vouched(&root.join("empty/wt")));
        // A parent that is a file: not believed.
        fs::write(root.join("file"), "x").unwrap();
        assert!(!absent_is_vouched(&root.join("file/wt")));
    }

    #[test]
    fn reading_never_changes_either_file() {
        let dir = common();
        write(dir.path(), FILE, b"a\tremove\tintent\ntorn");
        write(dir.path(), PATHS_FILE, b"a\t/w/x\nbad");
        let before = (
            fs::read(dir.path().join("tadpole").join(FILE)).unwrap(),
            fs::read(dir.path().join("tadpole").join(PATHS_FILE)).unwrap(),
        );
        let _ = open_removals(dir.path());
        let after = (
            fs::read(dir.path().join("tadpole").join(FILE)).unwrap(),
            fs::read(dir.path().join("tadpole").join(PATHS_FILE)).unwrap(),
        );
        assert_eq!(before, after);
    }
}
