//! Release a repository from the app (backlog item 2.9, scenario S9, leave half).
//!
//! Leaving gives the repository back to plain Git. It **never touches a worktree**: no
//! file in a worktree or in the Git directory (outside Tadpole's own `tadpole/` state
//! directory) is read, written, moved or deleted, so the index, staged, unstaged, ignored
//! and untracked content are byte-for-byte what they were. What changes:
//!
//! 1. the shim marker is set to `paused`, so the shim passes every command to real Git
//!    (the marker is never left on `enabled`; a missing marker means the same);
//! 2. the repository's registry rows go;
//! 3. only when the owner asked to purge: Tadpole's own state directory
//!    `<git common dir>/tadpole` is removed, with the same guards as `tadpole release
//!    --purge` in the CLI (an unfinished operation, a removal recorded as unfinished, or
//!    kept copies of files in `conflicts/` or `swap/`, block it).
//!
//! The order is the safe one, the same as `repos.remove`: everything that can refuse is
//! checked before anything changes, the marker is written before the registry changes
//! (a failure in between leaves the shim on plain Git), and a purge that fails after the
//! repository is released is reported, not rolled back.
//!
//! **Busy.** Leaving is refused, with the reason, while a worktree creation is recorded as
//! unfinished (`tadpole/ops/`, the journal recovery reads) or a worktree is pending
//! because a writer holds it or an operation on it has not finished. Nothing changes on a
//! refusal; the repository stays registered and the marker stays as it was.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use tadpole_core::types::{Coverage, PendingReason, RepoId};

use crate::marker::{self, Marker};
#[cfg(test)]
use crate::reconcile::MANAGED_MARKER;
use crate::registry::{Registry, RegistryError, RepoRecord};

/// Why a repository cannot be left right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Busy {
    /// A worktree creation is recorded as unfinished; recovery needs the journal.
    CreationUnfinished,
    /// A process holds this worktree.
    WriterActive(PathBuf),
    /// A create or adoption operation for this worktree has not finished.
    OperationInProgress(PathBuf),
}

impl fmt::Display for Busy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CreationUnfinished => {
                f.write_str("a worktree creation is recorded as unfinished")
            }
            Self::WriterActive(p) => write!(f, "{} is in use by a running process", p.display()),
            Self::OperationInProgress(p) => {
                write!(f, "an operation on {} has not finished", p.display())
            }
        }
    }
}

/// Why leaving did not happen. In every variant nothing was changed.
#[derive(Debug)]
pub enum LeaveError {
    NotFound(RepoId),
    Busy(Vec<Busy>),
    /// A purge was asked for and Tadpole's state directory cannot be removed safely.
    PurgeBlocked(String),
    /// The marker could not be written, so the shim could not be switched off.
    Marker(io::Error),
    Registry(RegistryError),
}

impl fmt::Display for LeaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(id) => write!(f, "no repository {} is enrolled", id.as_str()),
            Self::Busy(why) => {
                f.write_str("the repository is busy: ")?;
                for (i, b) in why.iter().enumerate() {
                    if i > 0 {
                        f.write_str("; ")?;
                    }
                    write!(f, "{b}")?;
                }
                f.write_str(". Try again when it is done. Nothing was changed.")
            }
            Self::PurgeBlocked(why) => write!(f, "not purging: {why} Nothing was changed."),
            Self::Marker(e) => write!(
                f,
                "the repository marker could not be written ({e}). Nothing was changed."
            ),
            Self::Registry(e) => write!(f, "the registry failed: {e}"),
        }
    }
}

impl std::error::Error for LeaveError {}

impl From<RegistryError> for LeaveError {
    fn from(e: RegistryError) -> Self {
        Self::Registry(e)
    }
}

/// What happened to Tadpole's state directory.
#[derive(Debug, PartialEq, Eq)]
pub enum Purged {
    /// A purge was not asked for; the directory is left as it is.
    NotAsked,
    /// Removed.
    Removed(PathBuf),
    /// Asked for, but there was no directory (or no Git directory) to remove.
    NothingThere,
    /// The repository is released, but the directory could not be removed.
    Failed(String),
}

/// A repository that was left.
#[derive(Debug)]
pub struct Left {
    #[allow(dead_code)] // Not used outside tests.
    pub repo: RepoRecord,
    /// Linked worktrees that are no longer tracked. Their files are untouched.
    pub released_worktrees: usize,
    #[allow(dead_code)] // Not used outside tests.
    pub purged: Purged,
}

/// Release `id` from the app. See the module docs for what changes and what never does.
pub fn leave(reg: &mut Registry, id: &RepoId, purge: bool) -> Result<Left, LeaveError> {
    let repo = reg
        .repo(id)?
        .ok_or_else(|| LeaveError::NotFound(id.clone()))?;
    let worktrees = reg.worktrees(id)?;

    // Everything that can refuse comes first.
    let busy = busy_reasons(&repo, &worktrees);
    if !busy.is_empty() {
        return Err(LeaveError::Busy(busy));
    }
    let purge_dir = if purge { purge_target(&repo)? } else { None };

    // Marker first: if it cannot be written the repository stays as it was.
    match marker::write(&repo.common_dir, Marker::Paused) {
        Ok(()) => {}
        // A Git directory that is gone has nothing to protect.
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(LeaveError::Marker(e)),
    }
    reg.remove_repo(id)?;
    let released_worktrees = worktrees.iter().filter(|w| !w.admin_id.is_empty()).count();

    let purged = match (purge, purge_dir) {
        (false, _) => Purged::NotAsked,
        (true, None) => Purged::NothingThere,
        (true, Some(dir)) => match purge_state(&dir) {
            Ok(()) => Purged::Removed(dir),
            Err(why) => Purged::Failed(why),
        },
    };
    Ok(Left {
        repo,
        released_worktrees,
        purged,
    })
}

fn busy_reasons(repo: &RepoRecord, worktrees: &[crate::registry::WorktreeRecord]) -> Vec<Busy> {
    let mut out = Vec::new();
    if has_entries(&state_dir(&repo.common_dir).join("ops")) {
        out.push(Busy::CreationUnfinished);
    }
    for w in worktrees {
        match w.coverage {
            Coverage::Pending {
                reason: PendingReason::WriterActive,
            } => out.push(Busy::WriterActive(w.path.clone())),
            // The stored row is only as new as the last reconcile pass: a pass that saw the
            // creation mid-flight leaves `OperationInProgress` until the next one. A
            // creation that has finished since wrote its managed marker and removed its
            // operation record, and the record is checked above, so the marker says the
            // row is stale. Not busy (#158).
            Coverage::Pending {
                reason: PendingReason::OperationInProgress,
            } if !creation_finished(&repo.common_dir, &w.admin_id) => {
                out.push(Busy::OperationInProgress(w.path.clone()));
            }
            _ => {}
        }
    }
    out
}

/// Whether the worktree's admin directory holds the marker the clone backend writes as it
/// finishes a creation. Unreadable or no admin directory (the primary checkout) is `false`:
/// when in doubt the worktree stays busy.
fn creation_finished(common: &Path, admin_id: &str) -> bool {
    let mut parts = Path::new(admin_id).components();
    match (parts.next(), parts.next()) {
        (Some(std::path::Component::Normal(_)), None) => {}
        _ => return false,
    }
    tadpole_core::clone::backend::existing_marker(&common.join("worktrees").join(admin_id))
        .is_some()
}

fn state_dir(common: &Path) -> PathBuf {
    common.join(marker::DIR)
}

/// The directory a purge would remove, checked before anything changes. `None` when there
/// is nothing to remove (the Git directory or the state directory does not exist).
fn purge_target(repo: &RepoRecord) -> Result<Option<PathBuf>, LeaveError> {
    let common = &repo.common_dir;
    if !common.is_absolute() {
        return Err(LeaveError::PurgeBlocked(
            "the Git directory is not a known absolute path.".into(),
        ));
    }
    match fs::symlink_metadata(common) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(LeaveError::PurgeBlocked(format!(
                "{}: {e}.",
                common.display()
            )))
        }
        Ok(_) => {}
    }
    if !common.join("HEAD").is_file() || !common.join("objects").is_dir() {
        return Err(LeaveError::PurgeBlocked(format!(
            "{} does not look like a Git directory (no HEAD or objects).",
            common.display()
        )));
    }
    let dir = state_dir(common);
    match fs::symlink_metadata(&dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(LeaveError::PurgeBlocked(format!("{}: {e}.", dir.display()))),
        Ok(m) if m.file_type().is_symlink() || !m.is_dir() => {
            return Err(LeaveError::PurgeBlocked(format!(
                "{} is not a plain directory.",
                dir.display()
            )))
        }
        Ok(_) => {}
    }
    match purge_blocker(&dir) {
        Some(why) => Err(LeaveError::PurgeBlocked(why)),
        None => Ok(Some(dir)),
    }
}

/// Why `dir` must not be removed yet, if it must not. `conflicts/` and `swap/` hold the
/// other version of a file a re-share could not settle, which may be the only copy. The
/// removal journal is the only record of a removal that may have stopped part-way (issue
/// #531 F10). Anything unreadable counts as holding something.
fn purge_blocker(dir: &Path) -> Option<String> {
    if let Some(why) = dir
        .parent()
        .and_then(tadpole_core::clone::removals::purge_blocker)
    {
        return Some(why);
    }
    if has_entries(&dir.join("ops")) {
        return Some(
            "a worktree creation is recorded as unfinished (see `ops/`). Let it finish or recover first."
                .into(),
        );
    }
    for sub in ["conflicts", "swap"] {
        if holds_files(&dir.join(sub)) {
            return Some(format!(
                "kept copies of your files are in {}. Move them out first.",
                dir.join(sub).display()
            ));
        }
    }
    None
}

fn purge_state(dir: &Path) -> Result<(), String> {
    match fs::symlink_metadata(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
        Ok(m) if m.file_type().is_symlink() || !m.is_dir() => {
            return Err("it is not a plain directory".into())
        }
        Ok(_) => {}
    }
    if let Some(why) = purge_blocker(dir) {
        return Err(why);
    }
    fs::remove_dir_all(dir).map_err(|e| e.to_string())
}

fn has_entries(dir: &Path) -> bool {
    match fs::read_dir(dir) {
        Ok(mut e) => e.next().is_some(),
        // Unreadable counts as holding something; a missing directory holds nothing.
        Err(e) => e.kind() != io::ErrorKind::NotFound,
    }
}

/// Does `dir` hold anything but empty directories? A missing directory holds nothing; one
/// that cannot be read is assumed to hold something.
fn holds_files(dir: &Path) -> bool {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => return e.kind() != io::ErrorKind::NotFound,
    };
    for entry in entries {
        let Ok(entry) = entry else { return true };
        match entry.file_type() {
            Ok(t) if t.is_dir() => {
                if holds_files(&entry.path()) {
                    return true;
                }
            }
            _ => return true,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    //! Repositories, worktrees and databases live in temp directories; Git runs with an
    //! empty HOME and no global or system config. The central check is a byte-level
    //! snapshot of the worktrees and the Git directory before and after leaving.

    use super::*;
    use std::os::unix::fs::MetadataExt;

    use tadpole_core::git::Git;
    use tadpole_core::types::{Capability, Support, VolumeId};

    use crate::enroll::{EnrollOutcome, Enroller};

    struct Sandbox {
        root: PathBuf,
        _dir: tempfile::TempDir,
    }

    impl Sandbox {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            fs::create_dir_all(root.join("home")).unwrap();
            fs::create_dir_all(root.join("db")).unwrap();
            Sandbox { root, _dir: dir }
        }

        fn registry(&self) -> Registry {
            Registry::open(&self.root.join("db/registry.db")).unwrap()
        }

        fn run(&self, cwd: &Path, args: &[&str]) -> String {
            crate::testsupport::git(self.root.join("home"), cwd, args)
        }

        /// A repository with one commit and a linked worktree, both dirty in every way.
        fn repo_with_worktree(&self) -> (PathBuf, PathBuf) {
            let main = self.root.join("proj");
            fs::create_dir_all(&main).unwrap();
            self.run(&main, &["init", "-q", "-b", "main"]);
            fs::write(main.join(".gitignore"), "ignored/\n").unwrap();
            fs::write(main.join("tracked.txt"), "one\n").unwrap();
            self.run(&main, &["add", "-A"]);
            self.run(&main, &["commit", "-q", "-m", "first"]);
            let wt = self.root.join("proj-wt");
            self.run(
                &main,
                &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()],
            );
            for dir in [&main, &wt] {
                fs::write(dir.join("staged.txt"), "staged\n").unwrap();
                self.run(dir, &["add", "staged.txt"]);
                fs::write(dir.join("tracked.txt"), "one\nunstaged edit\n").unwrap();
                fs::create_dir_all(dir.join("ignored")).unwrap();
                fs::write(dir.join("ignored/build.o"), "ignored bytes\n").unwrap();
                fs::write(dir.join("untracked.txt"), "untracked\n").unwrap();
            }
            (main, wt)
        }

        /// Enroll the way the server's handler does: registry, then the `enabled` marker.
        fn enroll(&self, reg: &mut Registry, path: &Path) -> RepoRecord {
            let enroller = Enroller::with_probe(
                Git::new().scrubbed(self.root.join("home")),
                Box::new(|p| {
                    Ok(Capability {
                        volume: VolumeId(fs::metadata(p).unwrap().dev()),
                        support: Support::Supported,
                    })
                }),
            );
            let repo = match enroller.enroll(reg, path).expect("enroll") {
                EnrollOutcome::Enrolled { repo, .. }
                | EnrollOutcome::AlreadyEnrolled { repo, .. } => repo,
                other => panic!("unexpected {other:?}"),
            };
            marker::write(&repo.common_dir, Marker::Enabled).unwrap();
            repo
        }
    }

    /// Every file, directory and symlink under `root` (skipping Tadpole's own state
    /// directory): kind, mode, size, mtime and content. A change to any of these differs.
    fn snapshot(root: &Path) -> Vec<String> {
        fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
            let mut entries: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap()).collect();
            entries.sort_by_key(|e| e.file_name());
            for e in entries {
                let p = e.path();
                let md = fs::symlink_metadata(&p).unwrap();
                let rel = p.strip_prefix(base).unwrap().display().to_string();
                if rel == ".git/tadpole" {
                    continue;
                }
                let kind = if md.file_type().is_symlink() {
                    format!("link->{:?}", fs::read_link(&p).unwrap())
                } else if md.is_dir() {
                    "dir".to_owned()
                } else {
                    format!("file:{:?}", fs::read(&p).unwrap())
                };
                if rel == ".git" {
                    // Its own size and mtime move when `tadpole/` is added or removed.
                    out.push(format!("{rel} {kind} mode={:o}", md.mode()));
                } else {
                    out.push(format!(
                        "{rel} {kind} mode={:o} size={} mtime={}.{}",
                        md.mode(),
                        md.len(),
                        md.mtime(),
                        md.mtime_nsec()
                    ));
                }
                if md.is_dir() {
                    walk(base, &p, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(root, root, &mut out);
        out
    }

    fn set_coverage(reg: &mut Registry, repo: &RepoId, coverage: Coverage) {
        for w in reg.worktrees(repo).unwrap() {
            if !w.admin_id.is_empty() {
                reg.set_coverage(&w.id, coverage).unwrap();
            }
        }
    }

    #[test]
    fn leaving_restores_plain_git_and_touches_no_worktree_byte() {
        let sb = Sandbox::new();
        let (main, wt) = sb.repo_with_worktree();
        let mut reg = sb.registry();
        let repo = sb.enroll(&mut reg, &main);
        // Settle Git's own index refresh, then look at everything.
        let status_main = sb.run(&main, &["status", "--porcelain=v1", "--ignored"]);
        let status_wt = sb.run(&wt, &["status", "--porcelain=v1", "--ignored"]);
        let index_wt = fs::read(repo.common_dir.join("worktrees/proj-wt/index")).unwrap();
        let (before_main, before_wt) = (snapshot(&main), snapshot(&wt));
        assert_eq!(marker::read(&repo.common_dir), Some(Marker::Enabled));

        let left = leave(&mut reg, &repo.id, false).expect("leave");

        assert_eq!(
            left.released_worktrees, 1,
            "the main checkout is not counted"
        );
        assert_eq!(left.purged, Purged::NotAsked);
        assert!(reg.repo(&repo.id).unwrap().is_none());
        assert!(reg.worktrees(&repo.id).unwrap().is_empty());
        // The shim is off: the marker says paused, never enabled.
        assert_eq!(marker::read(&repo.common_dir), Some(Marker::Paused));
        // Not one byte, mode or mtime changed in either worktree or in Git's files.
        assert_eq!(snapshot(&main), before_main);
        assert_eq!(snapshot(&wt), before_wt);
        // Ordinary Git resumes with the original index and files.
        assert_eq!(
            sb.run(&main, &["status", "--porcelain=v1", "--ignored"]),
            status_main
        );
        assert_eq!(
            sb.run(&wt, &["status", "--porcelain=v1", "--ignored"]),
            status_wt
        );
        assert_eq!(
            fs::read(repo.common_dir.join("worktrees/proj-wt/index")).unwrap(),
            index_wt
        );
        assert!(sb.run(&main, &["worktree", "list"]).contains("proj-wt"));
        assert_eq!(
            fs::read_to_string(wt.join("untracked.txt")).unwrap(),
            "untracked\n"
        );
    }

    #[test]
    fn leaving_twice_says_not_found_and_enrolling_again_works() {
        let sb = Sandbox::new();
        let (main, _wt) = sb.repo_with_worktree();
        let mut reg = sb.registry();
        let repo = sb.enroll(&mut reg, &main);
        leave(&mut reg, &repo.id, false).unwrap();
        assert!(matches!(
            leave(&mut reg, &repo.id, false),
            Err(LeaveError::NotFound(_))
        ));
        let again = sb.enroll(&mut reg, &main);
        assert_eq!(again.id, repo.id);
        assert_eq!(marker::read(&repo.common_dir), Some(Marker::Enabled));
    }

    #[test]
    fn a_busy_worktree_refuses_and_changes_nothing() {
        for reason in [
            PendingReason::WriterActive,
            PendingReason::OperationInProgress,
        ] {
            let sb = Sandbox::new();
            let (main, wt) = sb.repo_with_worktree();
            let mut reg = sb.registry();
            let repo = sb.enroll(&mut reg, &main);
            set_coverage(&mut reg, &repo.id, Coverage::Pending { reason });
            let before = (snapshot(&main), snapshot(&wt));

            let err = leave(&mut reg, &repo.id, true).expect_err("busy");

            let LeaveError::Busy(why) = &err else {
                panic!("expected Busy, got {err:?}")
            };
            assert_eq!(why.len(), 1);
            assert!(
                err.to_string().contains("proj-wt"),
                "names the worktree: {err}"
            );
            assert!(err.to_string().contains("Nothing was changed"));
            assert!(reg.repo(&repo.id).unwrap().is_some(), "still registered");
            assert_eq!(reg.worktrees(&repo.id).unwrap().len(), 2);
            assert_eq!(marker::read(&repo.common_dir), Some(Marker::Enabled));
            assert_eq!((snapshot(&main), snapshot(&wt)), before);
        }
    }

    /// #158: the registry row says `OperationInProgress` from a pass that saw the creation
    /// mid-flight, and stays so until the next pass. If the creation has finished since (the
    /// managed marker is there and no operation record is left) the row is stale: release
    /// must not call the worktree busy because of it. Red before the busy check read the
    /// marker. [measured]
    #[test]
    fn a_creation_that_finished_after_the_row_was_written_does_not_block_leaving() {
        let sb = Sandbox::new();
        let (main, _wt) = sb.repo_with_worktree();
        let mut reg = sb.registry();
        let repo = sb.enroll(&mut reg, &main);
        set_coverage(
            &mut reg,
            &repo.id,
            Coverage::Pending {
                reason: PendingReason::OperationInProgress,
            },
        );
        let linked: Vec<_> = reg
            .worktrees(&repo.id)
            .unwrap()
            .into_iter()
            .filter(|w| !w.admin_id.is_empty())
            .collect();
        assert_eq!(linked.len(), 1);
        fs::write(
            repo.common_dir
                .join("worktrees")
                .join(&linked[0].admin_id)
                .join(MANAGED_MARKER),
            "backend=clone\nop=op_1\n",
        )
        .unwrap();

        leave(&mut reg, &repo.id, false).expect("a finished creation is not busy");
        assert!(reg.repo(&repo.id).unwrap().is_none());
    }

    /// The same stale row with an operation record still on disk is a creation that has not
    /// finished: refused as `CreationUnfinished`, the record is the evidence.
    #[test]
    fn a_marker_does_not_hide_an_operation_record_that_is_still_there() {
        let sb = Sandbox::new();
        let (main, _wt) = sb.repo_with_worktree();
        let mut reg = sb.registry();
        let repo = sb.enroll(&mut reg, &main);
        set_coverage(
            &mut reg,
            &repo.id,
            Coverage::Pending {
                reason: PendingReason::OperationInProgress,
            },
        );
        for w in reg.worktrees(&repo.id).unwrap() {
            if !w.admin_id.is_empty() {
                fs::write(
                    repo.common_dir
                        .join("worktrees")
                        .join(&w.admin_id)
                        .join(MANAGED_MARKER),
                    "backend=clone\nop=op_1\n",
                )
                .unwrap();
            }
        }
        let ops = repo.common_dir.join("tadpole/ops");
        fs::create_dir_all(&ops).unwrap();
        fs::write(ops.join("op_1"), "record").unwrap();

        let err = leave(&mut reg, &repo.id, false).expect_err("busy");
        assert!(matches!(&err, LeaveError::Busy(w) if w == &[Busy::CreationUnfinished]));
    }

    #[test]
    fn a_settling_worktree_does_not_block_leaving() {
        // Leaving moves no bytes, so a recent change is not a reason to wait.
        let sb = Sandbox::new();
        let (main, _wt) = sb.repo_with_worktree();
        let mut reg = sb.registry();
        let repo = sb.enroll(&mut reg, &main);
        set_coverage(
            &mut reg,
            &repo.id,
            Coverage::Pending {
                reason: PendingReason::Settling,
            },
        );
        leave(&mut reg, &repo.id, false).expect("leave");
    }

    #[test]
    fn an_unfinished_creation_refuses_and_changes_nothing() {
        let sb = Sandbox::new();
        let (main, _wt) = sb.repo_with_worktree();
        let mut reg = sb.registry();
        let repo = sb.enroll(&mut reg, &main);
        let ops = repo.common_dir.join("tadpole/ops");
        fs::create_dir_all(&ops).unwrap();
        fs::write(ops.join("op_1"), "record").unwrap();

        let err = leave(&mut reg, &repo.id, false).expect_err("busy");

        assert!(matches!(&err, LeaveError::Busy(w) if w == &[Busy::CreationUnfinished]));
        assert!(reg.repo(&repo.id).unwrap().is_some());
        assert_eq!(marker::read(&repo.common_dir), Some(Marker::Enabled));
        assert!(ops.join("op_1").is_file());
    }

    #[test]
    fn a_marker_that_cannot_be_written_keeps_the_repository_registered() {
        let sb = Sandbox::new();
        let (main, _wt) = sb.repo_with_worktree();
        let mut reg = sb.registry();
        let repo = sb.enroll(&mut reg, &main);
        // The state directory is replaced by a symlink: the marker writer refuses it.
        let elsewhere = sb.root.join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        fs::remove_dir_all(repo.common_dir.join("tadpole")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, repo.common_dir.join("tadpole")).unwrap();

        let err = leave(&mut reg, &repo.id, false).expect_err("marker");

        assert!(matches!(err, LeaveError::Marker(_)), "{err:?}");
        assert!(err.to_string().contains("Nothing was changed"));
        assert!(reg.repo(&repo.id).unwrap().is_some(), "still registered");
        assert_eq!(
            fs::read_dir(&elsewhere).unwrap().count(),
            0,
            "nothing written through it"
        );
    }

    /// #814 item 3: an `admin_id` that is not a single plain path component can never
    /// count as a finished creation, even when a marker sits at the joined path outside
    /// `worktrees/`. When in doubt the worktree stays busy and nothing changes.
    #[test]
    fn a_malformed_admin_id_stays_busy_and_changes_nothing() {
        let sb = Sandbox::new();
        let (main, wt) = sb.repo_with_worktree();
        let mut reg = sb.registry();
        let repo = sb.enroll(&mut reg, &main);
        let linked = reg
            .worktrees(&repo.id)
            .unwrap()
            .into_iter()
            .find(|w| !w.admin_id.is_empty())
            .unwrap();
        let mut malformed = linked.clone();
        malformed.admin_id = "../outside".into();
        reg.upsert_worktree(&malformed).unwrap();
        reg.set_coverage(
            &malformed.id,
            Coverage::Pending {
                reason: PendingReason::OperationInProgress,
            },
        )
        .unwrap();
        // `worktrees/../outside` resolves here: the mutant would read this marker.
        let outside = repo.common_dir.join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join(MANAGED_MARKER), "backend=clone\nop=op_1\n").unwrap();
        let before_reg = reg.snapshot().unwrap();
        let before_fs = (snapshot(&main), snapshot(&wt));

        let err = leave(&mut reg, &repo.id, false).expect_err("malformed admin_id is busy");

        assert!(
            matches!(&err, LeaveError::Busy(why) if why == &[Busy::OperationInProgress(wt.clone())]),
            "{err:?}"
        );
        assert!(reg.repo(&repo.id).unwrap().is_some(), "still registered");
        assert_eq!(reg.snapshot().unwrap(), before_reg);
        assert_eq!(marker::read(&repo.common_dir), Some(Marker::Enabled));
        assert_eq!((snapshot(&main), snapshot(&wt)), before_fs);
        assert!(outside.join(MANAGED_MARKER).is_file());
    }

    #[test]
    fn purge_removes_only_the_state_directory() {
        let sb = Sandbox::new();
        let (main, wt) = sb.repo_with_worktree();
        let mut reg = sb.registry();
        let repo = sb.enroll(&mut reg, &main);
        let state = repo.common_dir.join("tadpole");
        fs::write(state.join("journal.log"), "entries").unwrap();
        fs::create_dir_all(state.join("conflicts/empty-dir")).unwrap();
        let (before_main, before_wt) = (snapshot(&main), snapshot(&wt));

        let left = leave(&mut reg, &repo.id, true).expect("leave");

        assert_eq!(left.purged, Purged::Removed(state.clone()));
        assert!(!state.exists());
        assert_eq!(marker::read(&repo.common_dir), None, "no marker: plain Git");
        assert!(reg.repo(&repo.id).unwrap().is_none());
        assert_eq!(snapshot(&main), before_main);
        assert_eq!(snapshot(&wt), before_wt);
        assert_eq!(
            sb.run(&main, &["status", "--porcelain=v1"]).lines().count(),
            3
        );
    }

    /// #814 item 7: both `conflicts/` and `swap/` hold kept copies, and either blocks a
    /// purge before anything changes.
    #[test]
    fn purge_is_refused_before_anything_changes_when_kept_copies_exist() {
        for sub in ["conflicts", "swap"] {
            let sb = Sandbox::new();
            let (main, _wt) = sb.repo_with_worktree();
            let mut reg = sb.registry();
            let repo = sb.enroll(&mut reg, &main);
            let state = repo.common_dir.join("tadpole");
            fs::create_dir_all(state.join(sub)).unwrap();
            let kept = state.join(sub).join("a.txt");
            fs::write(&kept, "the other version").unwrap();

            let err = leave(&mut reg, &repo.id, true).expect_err("blocked");

            assert!(
                matches!(&err, LeaveError::PurgeBlocked(_)),
                "{sub}: {err:?}"
            );
            assert!(
                reg.repo(&repo.id).unwrap().is_some(),
                "{sub}: still registered"
            );
            assert_eq!(marker::read(&repo.common_dir), Some(Marker::Enabled));
            assert_eq!(
                fs::read_to_string(&kept).unwrap(),
                "the other version",
                "{sub}: kept copy intact"
            );
            // Without a purge the same repository can still leave.
            let left = leave(&mut reg, &repo.id, false).expect("leave");
            assert_eq!(left.purged, Purged::NotAsked);
            assert!(kept.is_file(), "{sub}: kept copies stay");
        }
    }

    /// #814 item 8: a kept copy nested in a subdirectory of `conflicts/` is still a kept
    /// copy and blocks the purge.
    #[test]
    fn purge_is_refused_when_a_kept_copy_is_nested_in_a_subdirectory() {
        let sb = Sandbox::new();
        let (main, _wt) = sb.repo_with_worktree();
        let mut reg = sb.registry();
        let repo = sb.enroll(&mut reg, &main);
        let state = repo.common_dir.join("tadpole");
        let kept = state.join("conflicts/sub/a.txt");
        fs::create_dir_all(kept.parent().unwrap()).unwrap();
        fs::write(&kept, "the only copy").unwrap();

        let err = leave(&mut reg, &repo.id, true).expect_err("blocked");

        assert!(matches!(&err, LeaveError::PurgeBlocked(_)), "{err:?}");
        assert_eq!(fs::read_to_string(&kept).unwrap(), "the only copy");
        assert!(kept.is_file(), "nested kept copy intact");
        assert!(reg.repo(&repo.id).unwrap().is_some(), "still registered");
        assert_eq!(marker::read(&repo.common_dir), Some(Marker::Enabled));
    }

    /// #814 item 5: a missing `tadpole/` state directory means nothing to purge, not a
    /// refusal. The marker write recreates the directory with `paused`.
    #[test]
    fn purge_without_a_state_directory_reports_nothing_there() {
        let sb = Sandbox::new();
        let (main, wt) = sb.repo_with_worktree();
        let mut reg = sb.registry();
        let repo = sb.enroll(&mut reg, &main);
        fs::remove_dir_all(repo.common_dir.join("tadpole")).unwrap();
        let (before_main, before_wt) = (snapshot(&main), snapshot(&wt));

        let left = leave(&mut reg, &repo.id, true).expect("nothing to purge is not blocked");

        assert_eq!(left.purged, Purged::NothingThere);
        assert!(reg.repo(&repo.id).unwrap().is_none());
        assert_eq!(marker::read(&repo.common_dir), Some(Marker::Paused));
        assert_eq!((snapshot(&main), snapshot(&wt)), (before_main, before_wt));
        assert_eq!(
            fs::read_to_string(wt.join("untracked.txt")).unwrap(),
            "untracked\n"
        );
    }

    /// #814 item 6: a plain file named `tadpole` is refused before anything changes, not
    /// only a symlink.
    #[test]
    fn purge_refuses_a_plain_file_in_place_of_the_state_directory() {
        let sb = Sandbox::new();
        let (main, wt) = sb.repo_with_worktree();
        let mut reg = sb.registry();
        let repo = sb.enroll(&mut reg, &main);
        let state = repo.common_dir.join("tadpole");
        fs::remove_dir_all(&state).unwrap();
        fs::write(&state, "not a directory").unwrap();
        let before_reg = reg.snapshot().unwrap();
        let before_fs = (snapshot(&main), snapshot(&wt));

        // `leave` refuses before the purge target is examined: an unreadable
        // `tadpole/ops` counts as holding an unfinished creation.
        let err = leave(&mut reg, &repo.id, true).expect_err("blocked");
        assert!(matches!(err, LeaveError::Busy(_)), "{err:?}");
        assert_eq!(fs::read_to_string(&state).unwrap(), "not a directory");
        assert_eq!(marker::read(&repo.common_dir), None, "no marker written");
        assert!(reg.repo(&repo.id).unwrap().is_some(), "still registered");
        assert_eq!(reg.snapshot().unwrap(), before_reg);
        assert_eq!((snapshot(&main), snapshot(&wt)), before_fs);

        // The purge-target guard itself refuses a plain file, not only a symlink.
        let repo_now = reg.repo(&repo.id).unwrap().unwrap();
        let err = purge_target(&repo_now).expect_err("blocked");
        let LeaveError::PurgeBlocked(why) = &err else {
            panic!("{err:?}")
        };
        assert!(why.contains("is not a plain directory"), "{why}");
        assert_eq!(fs::read_to_string(&state).unwrap(), "not a directory");
        assert_eq!(marker::read(&repo.common_dir), None, "no marker written");
        assert!(repo.common_dir.join("HEAD").is_file());
        assert!(repo.common_dir.join("objects").is_dir());
    }

    /// Issue #531 F10: the removal journal is the only record that a removal stopped
    /// part-way. An open `intent` (or a line that cannot be read) blocks the purge, naming
    /// the worktree, before anything changes.
    #[test]
    fn purge_is_refused_while_a_removal_is_recorded_as_unfinished() {
        let sb = Sandbox::new();
        let (main, wt) = sb.repo_with_worktree();
        let mut reg = sb.registry();
        let repo = sb.enroll(&mut reg, &main);
        let state = repo.common_dir.join("tadpole");
        let log = state.join("removals.log");
        fs::write(&log, "op-1\tremove\tintent\n").unwrap();
        tadpole_core::clone::removals::record_path(
            &state,
            &tadpole_core::types::OpId::new("op-1"),
            &wt,
        )
        .unwrap();

        let err = leave(&mut reg, &repo.id, true).expect_err("blocked");

        let LeaveError::PurgeBlocked(why) = &err else {
            panic!("{err:?}")
        };
        assert!(why.contains(&wt.display().to_string()), "{why}");
        assert!(err.to_string().contains("Nothing was changed"), "{err}");
        assert!(reg.repo(&repo.id).unwrap().is_some(), "still registered");
        assert_eq!(marker::read(&repo.common_dir), Some(Marker::Enabled));
        assert_eq!(fs::read_to_string(&log).unwrap(), "op-1\tremove\tintent\n");

        // A damaged line may be an unfinished removal: it blocks too.
        fs::write(&log, b"op-1\tremove\tintent\nop-1\tremove\tdone\n\xff\n").unwrap();
        assert!(matches!(
            leave(&mut reg, &repo.id, true),
            Err(LeaveError::PurgeBlocked(_))
        ));
        // Closed removals do not block.
        fs::write(&log, "op-1\tremove\tintent\nop-1\tremove\tdone\n").unwrap();
        let left = leave(&mut reg, &repo.id, true).expect("leave");
        assert_eq!(left.purged, Purged::Removed(state.clone()));
    }

    /// #814 item 4: both `HEAD` (a file) and `objects/` (a directory) are required; a
    /// directory with only one of them is not a Git directory and nothing changes.
    #[test]
    fn purge_refuses_a_directory_that_is_not_a_git_directory() {
        enum Shape {
            Neither,
            HeadOnly,
            ObjectsOnly,
        }
        for shape in [Shape::Neither, Shape::HeadOnly, Shape::ObjectsOnly] {
            let sb = Sandbox::new();
            let (main, _wt) = sb.repo_with_worktree();
            let mut reg = sb.registry();
            let repo = sb.enroll(&mut reg, &main);
            let bogus = sb.root.join("not-git");
            fs::create_dir_all(bogus.join("tadpole")).unwrap();
            match shape {
                Shape::Neither => {}
                Shape::HeadOnly => fs::write(bogus.join("HEAD"), "ref: refs/heads/main\n").unwrap(),
                Shape::ObjectsOnly => fs::create_dir_all(bogus.join("objects")).unwrap(),
            }
            let state = bogus.join("tadpole/keep");
            fs::write(&state, "state").unwrap();
            let mut moved = repo.clone();
            moved.common_dir = bogus.clone();
            reg.upsert_repo(&moved).unwrap();
            let main_before = snapshot(&main);

            let err = leave(&mut reg, &repo.id, true).expect_err("blocked");

            let LeaveError::PurgeBlocked(why) = &err else {
                panic!("{err:?}")
            };
            assert!(why.contains("does not look like a Git directory"), "{why}");
            assert_eq!(fs::read_to_string(&state).unwrap(), "state");
            assert_eq!(marker::read(&bogus), None, "no marker written");
            assert!(reg.repo(&repo.id).unwrap().is_some(), "still registered");
            assert_eq!(snapshot(&main), main_before);
        }
    }
}
