//! "Trust a matching source stat" (backlog item E1b, from E1's change list).
//!
//! Verifying a clone means reading the file and hashing it (E1: the `read` and
//! the per-file calls around it are most of the stage). Git itself does not
//! re-read a file whose stat equals its index entry, unless the entry is
//! *racily clean*. This module reads the source worktree's index and hands out
//! a [`StatTrust`] only when Git's own rule would skip the read:
//!
//! - the source index has a stage-0 entry for the path, naming the wanted blob;
//! - the entry's mode is the wanted regular-file mode (`100644` or `100755`);
//! - the entry is **not racily clean**: its mtime is older than the index file's
//!   own mtime (Git's `is_racy_timestamp`, with nanoseconds).
//!
//! The primitive then compares the entry's stat with the opened file's stat
//! (mtime, ctime, inode, device, uid, gid, size: more than Git's default, never
//! fewer) and again after the clone. Anything else is hashed, as before. A
//! dirty source never qualifies: its stat differs from the entry. A same-size
//! edit that restores the mtime moves the ctime, which no user-space call can
//! set, so it differs too.
//!
//! The index is read with Git itself (`ls-files -s -z --debug`), so every index
//! format (v2 to v4, split, sparse) is Git's to parse. If Git cannot say, no
//! file is trusted.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::clone::primitive::StatTrust;

/// One stage-0 entry as `ls-files --debug` prints it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    mode: u32,
    oid: Vec<u8>,
    stat: StatTrust,
}

/// A source worktree's index, by path, with the index file's own mtime.
#[derive(Debug, Default)]
pub(crate) struct SourceIndex {
    entries: HashMap<Vec<u8>, Entry>,
    index_mtime: (i64, i64),
}

impl SourceIndex {
    /// Parses `git ls-files -s -z --debug` output. `index_mtime` is the mtime of
    /// the index file the listing came from. `None` if the output is malformed.
    pub(crate) fn parse(listing: &[u8], index_mtime: (i64, i64)) -> Option<SourceIndex> {
        let mut entries = HashMap::new();
        let mut rest = listing;
        while !rest.is_empty() {
            // `<mode> <oid> <stage>\t<path>\0`
            let nul = rest.iter().position(|b| *b == 0)?;
            let (head, tail) = (&rest[..nul], &rest[nul + 1..]);
            let tab = head.iter().position(|b| *b == b'\t')?;
            let (meta, path) = (&head[..tab], &head[tab + 1..]);
            let mut it = meta.split(|b| *b == b' ');
            let mode = u32::from_str_radix(std::str::from_utf8(it.next()?).ok()?, 8).ok()?;
            let oid = it.next()?.to_vec();
            let stage = it.next()?;
            // Five debug lines follow each entry, each ending in a newline.
            let mut lines = tail;
            let mut debug: [&[u8]; 5] = [&[]; 5];
            for slot in &mut debug {
                let nl = lines.iter().position(|b| *b == b'\n')?;
                *slot = &lines[..nl];
                lines = &lines[nl + 1..];
            }
            rest = lines;
            if stage != b"0" {
                continue;
            }
            let stat = parse_debug(&debug)?;
            entries.insert(path.to_vec(), Entry { mode, oid, stat });
        }
        Some(SourceIndex {
            entries,
            index_mtime,
        })
    }

    /// The stat to trust for `rel` if Git's rule would skip reading the file.
    pub(crate) fn trust(&self, rel: &Path, want_oid: &str, executable: bool) -> Option<StatTrust> {
        let e = self.entries.get(rel.as_os_str().as_bytes())?;
        let want_mode = if executable { 0o100755 } else { 0o100644 };
        if e.mode != want_mode || e.oid != want_oid.as_bytes() {
            return None;
        }
        // The index keeps the size in 32 bits. A size that may have wrapped is
        // not a size, and the blob size is taken from this entry.
        if e.stat.size >= 1 << 31 {
            return None;
        }
        // Git's `is_racy_timestamp`: an entry not older than the index file.
        if e.stat.mtime >= self.index_mtime {
            return None;
        }
        Some(e.stat)
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// `ctime`, `mtime`, `dev/ino`, `uid/gid`, `size/flags` lines.
fn parse_debug(lines: &[&[u8]; 5]) -> Option<StatTrust> {
    fn text(line: &[u8]) -> Option<&str> {
        std::str::from_utf8(line).ok().map(str::trim)
    }
    fn pair(v: &str) -> Option<(i64, i64)> {
        let (a, b) = v.split_once(':')?;
        Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
    }
    // `dev: N<TAB>ino: M` and the like.
    fn two<'a>(v: &'a str, second: &str) -> Option<(&'a str, &'a str)> {
        let (a, b) = v.split_once(second)?;
        Some((a.trim(), b.trim()))
    }
    let ctime = pair(text(lines[0])?.strip_prefix("ctime:")?)?;
    let mtime = pair(text(lines[1])?.strip_prefix("mtime:")?)?;
    let (dev, ino) = two(text(lines[2])?.strip_prefix("dev:")?, "ino:")?;
    let (uid, gid) = two(text(lines[3])?.strip_prefix("uid:")?, "gid:")?;
    let (size, _flags) = two(text(lines[4])?.strip_prefix("size:")?, "flags:")?;
    Some(StatTrust {
        mtime,
        ctime,
        dev: dev.parse().ok()?,
        ino: ino.parse().ok()?,
        uid: uid.parse().ok()?,
        gid: gid.parse().ok()?,
        size: size.parse().ok()?,
    })
}

/// Reads `index_file`'s mtime as Git sees it.
pub(crate) fn index_mtime(index_file: &Path) -> Option<(i64, i64)> {
    let m = std::fs::metadata(index_file).ok()?;
    Some((m.mtime(), m.mtime_nsec()))
}

/// The arguments that list a worktree's index with stat data.
pub(crate) const LS_FILES_ARGS: [&str; 4] = ["ls-files", "-s", "-z", "--debug"];

/// The index file of the worktree whose Git directory is `admin`.
pub(crate) fn index_path(admin: &Path) -> PathBuf {
    admin.join(OsStr::new("index"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, mode: &str, oid: &str, stage: &str, mtime: i64, size: u64) -> String {
        format!(
            "{mode} {oid} {stage}\t{path}\0  ctime: {mtime}:5\n  mtime: {mtime}:7\n  dev: 16777234\tino: 4242\n  uid: 501\tgid: 20\n  size: {size}\tflags: 0\n"
        )
    }

    const OID: &str = "0123456789012345678901234567890123456789";

    #[test]
    fn parses_entries_with_their_stat_and_skips_conflict_stages() {
        let mut text = entry("a b/c.txt", "100644", OID, "0", 100, 2048);
        text += &entry("conflict", "100644", OID, "2", 100, 5);
        text += &entry("x", "100755", OID, "0", 90, 1);
        let idx = SourceIndex::parse(text.as_bytes(), (200, 0)).unwrap();
        assert_eq!(idx.len(), 2);
        let t = idx.trust(Path::new("a b/c.txt"), OID, false).unwrap();
        assert_eq!(t.size, 2048);
        assert_eq!(t.mtime, (100, 7));
        assert_eq!(t.ino, 4242);
        assert!(idx.trust(Path::new("conflict"), OID, false).is_none());
        assert!(idx.trust(Path::new("x"), OID, true).is_some());
    }

    #[test]
    fn refuses_another_blob_a_changed_mode_and_a_missing_path() {
        let text = entry("f", "100644", OID, "0", 100, 3);
        let idx = SourceIndex::parse(text.as_bytes(), (200, 0)).unwrap();
        let other = "ffffffffffffffffffffffffffffffffffffffff";
        assert!(idx.trust(Path::new("f"), other, false).is_none());
        assert!(idx.trust(Path::new("f"), OID, true).is_none());
        assert!(idx.trust(Path::new("g"), OID, false).is_none());
    }

    #[test]
    fn a_racily_clean_entry_is_never_trusted() {
        let text = entry("f", "100644", OID, "0", 100, 3);
        // The entry's mtime is (100, 7); the index file is not newer.
        for index_mtime in [(100, 7), (100, 0), (99, 0)] {
            let idx = SourceIndex::parse(text.as_bytes(), index_mtime).unwrap();
            assert!(idx.trust(Path::new("f"), OID, false).is_none());
        }
        let idx = SourceIndex::parse(text.as_bytes(), (100, 8)).unwrap();
        assert!(idx.trust(Path::new("f"), OID, false).is_some());
    }

    #[test]
    fn malformed_output_trusts_nothing() {
        assert!(SourceIndex::parse(b"100644 abc 0\tf\0  ctime: x\n", (1, 0)).is_none());
        let truncated = entry("f", "100644", OID, "0", 1, 1);
        assert!(
            SourceIndex::parse(&truncated.as_bytes()[..truncated.len() - 12], (9, 0)).is_none()
        );
    }
}
