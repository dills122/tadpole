//! The per-repository enabled marker (backlog item 2.2b).
//!
//! The git shim (item 1.6b) decides whether to create a worktree itself by reading one
//! small file in the repository's Git common directory:
//!
//! ```text
//! <git common dir>/tadpole/enabled
//! ```
//!
//! The content is exactly the ASCII word `enabled` or `paused`, with no newline. A reader
//! may also accept one trailing `\n`. A missing, unreadable, empty or unknown marker means
//! "not enabled": the shim passes the command through to real Git. The daemon is the only
//! writer. The format is documented in `docs/gates/evidence/2.2b.md`; keep both in sync
//! with `docs/gates/evidence/1.6b.md`.
//!
//! Writes are atomic (a temporary file in the same directory, flushed, then renamed over
//! the marker) so a reader never sees a half-written word. This module never deletes the
//! marker, never creates anything under a Git directory that does not exist, and never
//! follows a symlinked `tadpole` directory.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::registry::Management;

/// Directory under the Git common directory that holds Tadpole's own files.
pub const DIR: &str = "tadpole";
/// File name of the marker inside [`DIR`].
pub const FILE: &str = "enabled";

/// What the marker says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    Enabled,
    Paused,
}

impl Marker {
    /// The exact bytes written to the file.
    pub fn as_text(self) -> &'static str {
        match self {
            Self::Enabled => "enabled",
            Self::Paused => "paused",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text.strip_suffix('\n').unwrap_or(text) {
            "enabled" => Some(Self::Enabled),
            "paused" => Some(Self::Paused),
            _ => None,
        }
    }
}

impl From<Management> for Marker {
    fn from(m: Management) -> Self {
        match m {
            Management::Enabled => Self::Enabled,
            Management::Paused => Self::Paused,
        }
    }
}

/// Where the marker of the repository with this Git common directory lives.
pub fn path(common_dir: &Path) -> PathBuf {
    common_dir.join(DIR).join(FILE)
}

/// Read the marker. `None` for missing, unreadable, empty or unrecognized content, which
/// all mean "not enabled".
pub fn read(common_dir: &Path) -> Option<Marker> {
    let bytes = fs::read(path(common_dir)).ok()?;
    Marker::parse(std::str::from_utf8(&bytes).ok()?)
}

/// Write the marker atomically.
///
/// Fails with `NotFound` when `common_dir` is not an existing directory (nothing is
/// created), and with `InvalidInput` when `<common_dir>/tadpole` exists but is not a real
/// directory (for example a symlink).
pub fn write(common_dir: &Path, marker: Marker) -> io::Result<()> {
    if !common_dir.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "git common directory does not exist",
        ));
    }
    // Old-name state is moved first, by the same atomic rename the daemon does at start (a
    // released repository is not in the registry then, so enrolling it again must not wait for
    // a restart). Only when the move is ambiguous (both exist, or the old entry is not a plain
    // directory) is nothing written: never create against half-moved state.
    if let crate::migrate::RepoMove::NeedsAttention(why) = crate::migrate::migrate_repo(common_dir)
    {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, why));
    }
    let dir = common_dir.join(DIR);
    match fs::symlink_metadata(&dir) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "marker directory is not a plain directory",
            ))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&dir)?;
        }
        Err(e) => return Err(e),
    }
    let tmp = dir.join(format!("{FILE}.tmp-{}", std::process::id()));
    // A leftover from a crashed write of this process id is ours to replace.
    match fs::remove_file(&tmp) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let result = (|| {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(marker.as_text().as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, dir.join(FILE))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn write_then_read_round_trips_with_the_exact_bytes() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path()), None, "missing means not enabled");
        write(dir.path(), Marker::Enabled).unwrap();
        assert_eq!(fs::read(path(dir.path())).unwrap(), b"enabled");
        assert_eq!(read(dir.path()), Some(Marker::Enabled));
        write(dir.path(), Marker::Paused).unwrap();
        assert_eq!(fs::read(path(dir.path())).unwrap(), b"paused");
        assert_eq!(read(dir.path()), Some(Marker::Paused));
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir.path().join(DIR)), 0o700);
        assert_eq!(mode(&path(dir.path())), 0o600);
        let names: Vec<_> = fs::read_dir(dir.path().join(DIR))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, [FILE], "no temporary file is left behind");
    }

    #[test]
    fn readers_treat_anything_else_as_not_enabled() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(DIR)).unwrap();
        for (text, want) in [
            ("enabled\n", Some(Marker::Enabled)),
            ("paused\n", Some(Marker::Paused)),
            ("", None),
            ("Enabled", None),
            ("enabled\n\n", None),
            ("enabled and more", None),
            (" enabled", None),
        ] {
            fs::write(path(dir.path()), text).unwrap();
            assert_eq!(read(dir.path()), want, "{text:?}");
        }
        fs::write(path(dir.path()), [0xff, 0xfe]).unwrap();
        assert_eq!(read(dir.path()), None, "not UTF-8");
    }

    #[test]
    fn a_missing_git_dir_is_never_created() {
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("nope/.git");
        let e = write(&gone, Marker::Paused).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
        assert!(!dir.path().join("nope").exists());
    }

    #[test]
    fn a_git_dir_that_is_a_plain_file_is_refused_without_touching_it() {
        let dir = tempfile::tempdir().unwrap();
        let common = dir.path().join("common");
        fs::write(&common, "keep").unwrap();
        let e = write(&common, Marker::Enabled).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
        assert_eq!(fs::read(&common).unwrap(), b"keep");
        assert_eq!(
            fs::read_dir(dir.path()).unwrap().count(),
            1,
            "nothing is created beside the file"
        );
    }

    #[test]
    fn a_failed_rename_removes_the_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let tadpole = dir.path().join(DIR);
        fs::create_dir(&tadpole).unwrap();
        fs::create_dir(path(dir.path())).unwrap();
        let e = write(dir.path(), Marker::Enabled).unwrap_err();
        assert!(path(dir.path()).is_dir(), "{e}");
        let names: Vec<_> = fs::read_dir(&tadpole)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, [FILE], "no temporary file is left behind");
    }

    #[test]
    fn a_symlinked_marker_directory_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), dir.path().join(DIR)).unwrap();
        let e = write(dir.path(), Marker::Enabled).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_symlinked_marker_file_is_replaced_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let target = elsewhere.path().join("victim");
        fs::write(&target, "keep").unwrap();
        fs::create_dir(dir.path().join(DIR)).unwrap();
        std::os::unix::fs::symlink(&target, path(dir.path())).unwrap();
        write(dir.path(), Marker::Paused).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"keep");
        assert_eq!(read(dir.path()), Some(Marker::Paused));
    }

    #[test]
    fn management_maps_to_the_marker_words() {
        assert_eq!(Marker::from(Management::Enabled).as_text(), "enabled");
        assert_eq!(Marker::from(Management::Paused).as_text(), "paused");
    }
}
