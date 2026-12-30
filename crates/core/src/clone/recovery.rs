//! Crash recovery of creations (backlog item 1.11), and a report of what a retired re-share left.
//!
//! [`CloneBackend::recover_repo`](crate::clone::backend::CloneBackend::recover_repo)
//! settles what a dead process left in one repository. The file journal and the
//! operation records ([`crate::clone::journal`]) say *which* operations were
//! interrupted and what they meant to do; **the disk says how far each got**.
//! Recovery acts on what it can prove from the disk and the journal, and leaves
//! everything else exactly as found, reported.
//!
//! # The rules
//!
//! 1. **Only a dead owner's operation is touched.** An operation id starts with
//!    its process id and a timestamp ([`owner_of`]). A live process, or an
//!    operation this process is running on another thread ([`Active`]), is left
//!    alone. A process id that now belongs to a process that started *after* the
//!    operation did is recycled, not the owner. An id that cannot be read is
//!    reported.
//! 2. **Nothing is deleted without proof.** What recovery deletes: scaffolding
//!    named after the dead operation (its staging directory, its private index
//!    file, its empty hidden-build directories); the operation's own record, only
//!    when the operation is settled. Nothing else is ever unlinked: not an edit, not a staged change,
//!    not a half-written file, not Git's registration.
//! 3. **Nothing is guessed from the journal alone.** A journal `Done` is a claim
//!    the disk must back. The journal is annotated afterwards: every step recovery
//!    settled is closed (`Done`, or `Undone` for a rollback), so the trait-level
//!    report and a second run agree. A journal failure is returned, never
//!    swallowed; every action is idempotent from the disk, so the retry finishes.
//!
//! # A creation
//!
//! | what the disk shows | action |
//! |---|---|
//! | nothing registered, nothing on disk, `register` never `Done` | **rolled back**: our scaffolding and the record go; `register` is `Undone` |
//! | registered or `register Done`, but the tree is gone and its parent exists on the volume whose UUID the record names | **rolled back**: someone removed it outside the service; Git's registration is left for Git (never pruned here) |
//! | the same, but the parent is gone, is on another volume (a mount point left by an unmounted volume), or the record names no UUID (an older build's device number does not count, #935) or none can be read | **left pending**: an offline volume is never a deletion cue |
//! | the same, the volume matches, but either path cannot be looked at (permissions, I/O), or a tree has appeared | **reported** (`Failed`); nothing touched |
//! | a directory at our name or hidden path that Git does not list | **reported** (`Unregistered`); nothing touched |
//! | a hidden build moved but its links not yet repaired (`git worktree move` cut in half) | `git worktree repair`, then as below |
//! | registered, tree present, `HEAD` not the commit it was registered at | **reported** (`HeadMoved`, #629): a commit made in the unfinished worktree is never finished over; nothing touched |
//! | registered, tree present | **resume**, below |
//!
//! **Resume.** Staging is ours and is dropped. The index is built privately and
//! published by exclusive link, as creation does; an existing index must equal
//! `HEAD` (before `fill` was `Done`, anything else is somebody's staged work and
//! is **reported**). After the stat data is refreshed, every tracked file must
//! either match the index or be missing: a missing one is written by
//! `checkout-index` **without `-f`**; one that differs is an edit or a torn write,
//! **kept and reported** (the creation then stays `Pending` until a person
//! resolves it, after which recovery finishes it). After `fill` was `Done`, any
//! difference is an edit made since, and finishing does not look at it. A hidden
//! build is then moved to its final name (an occupied name is **reported**), the
//! managed marker is written and the record removed, in creation's own order.
//! A stale `index.lock` is **reported**, never removed: another Git may hold it.
//! The one exception is the dead operation's own guard (#629), an `index.lock`
//! that names the operation: the resume works under it (the refresh on a
//! private copy of the index) and releases it, with Git's `locked`
//! (`initializing`), once the tree is complete. A rollback of a tree someone
//! removed releases both too, so `git worktree prune` can take the
//! registration as it would plain Git's.
//!
//! The commit the worktree was registered at comes from the record; a record
//! an older build wrote names none, and then the worktree's `ORIG_HEAD`
//! (registration's soft reset, which a commit does not move) is used.
//!
//! # A leftover re-share record
//!
//! The re-share lane was retired on 2026-12-09 (archive tag
//! `archive/reshare-lane-2026-12-09`); it never ran in the product. A repository
//! could still hold a `reshare` record and a kept original at
//! `<state>/swap/<op>/<i>` only if someone ran the lane in an old build. Recovery
//! **never settles one and never deletes a kept copy**: the file at the path and
//! the kept original are both left on disk, and the files are **reported**
//! (`BothCopies`). A record whose swap directory is empty or absent has nothing
//! to keep and is closed, unless the worktree is missing too: such a record names
//! no volume, so it is **left pending**. Reading the old record is all that
//! remains of the lane.
//!
//! # Limits
//!
//! - The frozen trait method [`StorageBackend::recover`](crate::backend::StorageBackend::recover)
//!   receives only a journal, which names no repository, so it cannot act: it
//!   reports. `recover_repo` is the acting entry point and needs the repository.
//! - Recovery runs Git without the caller's `-c` overrides, which the record does
//!   not keep. It writes only files that are missing, and refuses to when the
//!   effective configuration or attributes would transform them.
//! - A tree at the final name that Git lists is taken to be the dead operation's
//!   because the record says so. If someone removed it and made another worktree
//!   of the same name before recovery ran, that one would be finished (marked
//!   managed) as well; before `fill` was `Done` its index must still equal `HEAD`.
//! - A branch that `git worktree add -b` created before the process died is not
//!   removed by a rollback; a retry then reports `BranchInUse`, visibly.
//! - Process identity is the id and start time. A clock set back across a crash
//!   could make a dead owner look alive (the safe direction).
//! - Power-loss behaviour is the journal's ([`crate::clone::journal`]); recovery
//!   adds no new durability claim. [unverified]: no test cuts power.

use std::collections::BTreeSet;
use std::ffi::{CString, OsStr};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::backend::JournalReader;
use crate::clone::backend::{
    admin_dir, anchor_of, canon, existing_marker, exists, git_dir_of, holds_guard, is_enospc,
    nul_list, refresh_held, release_guard, release_init_lock, run_git, HeldRefresh, RepoLock,
    RunError, RunOut, MARKER,
};
use crate::clone::eligibility;
use crate::clone::journal::{
    classify, ensure_state_dirs, read_failure_cause, remove_failure_cause, remove_op_record,
    scan_op_records, state_dir, write_durable, FileJournal, OpRecord, RecordState,
    TMP_RECORD_PREFIX,
};
use crate::clone::publish;
use crate::git::{Git, Worktree};
use crate::types::{BackendError, JournalEntry, JournalState, OpId, RecoveryReport};

/// What recovery did with one operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// A creation was completed (published, marker written, record removed), or
    /// a leftover re-share record with nothing kept was closed. The operation is over.
    Finished,
    /// The operation had built nothing that still exists. Its scaffolding and
    /// record are gone and its steps are `Undone`.
    RolledBack,
    /// Not touched: a live owner, or an offline volume.
    LeftPending(Pending),
    /// Needs a person. Everything it touched is as it was found.
    Reported(Reason),
}

/// Why an operation was left alone, untouched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pending {
    /// The process that started it is running (or this process is running it).
    OwnerRunning,
    /// Its worktree's parent is unreachable: possibly an offline volume.
    VolumeOffline,
}

/// Why an operation needs a person. Paths are relative to the worktree unless
/// the final name itself is meant. No file contents, ever.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// The record or the operation id cannot be read or is not plausible.
    UnreadableRecord,
    /// Files (or the final name) that hold something recovery did not write.
    Preserved(Vec<PathBuf>),
    /// The index holds changes that are not `HEAD`.
    StagedChange,
    /// `index.lock` exists and is not the dead operation's own: possibly a live Git.
    IndexLocked,
    /// The worktree's `HEAD` is not the commit it was registered at: something
    /// was committed (or reset) in the unfinished worktree (#629). Finishing
    /// over it could hide a commit that deletes files.
    HeadMoved,
    /// A directory is at our name but Git does not list it.
    Unregistered,
    /// Files a retired re-share left with both copies kept (or entries recovery
    /// does not understand), relative to the worktree. Nothing was deleted.
    BothCopies(Vec<PathBuf>),
    /// The files to write would be transformed by configuration or attributes.
    Transformed,
    /// Anything else that stopped recovery, in words.
    Failed(String),
}

/// One operation and what was done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handled {
    pub op_id: OpId,
    pub action: Action,
}

/// Result of [`CloneBackend::recover_repo`](crate::clone::backend::CloneBackend::recover_repo).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recovered {
    /// Every operation in the journal, settled as the journal now says. An
    /// operation recovery could not settle is in `needs_attention`.
    pub report: RecoveryReport,
    /// What this run did, per operation it had to act on. A second run on a
    /// settled repository has nothing here.
    pub handled: Vec<Handled>,
}

/// A creation whose process is gone and which nobody has settled yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unfinished {
    pub op_id: OpId,
    /// The worktree it was making, as the caller named it.
    pub worktree: PathBuf,
    /// Why it stopped, when the failing process recorded it.
    pub cause: Option<String>,
}

/// The creations of the repository at `common` that a dead process left behind,
/// read from the operation records alone. Nothing is changed. A creation whose
/// owner is still running is not listed: it is not unfinished, just slow.
pub fn unfinished_creations(common: &Path) -> Vec<Unfinished> {
    let mut found: Vec<Unfinished> = scan_op_records(common)
        .records
        .into_iter()
        .filter_map(|(op, record)| match record {
            RecordState::Known(r) if r.kind == "create" && owner_of(&op) != Owner::Alive => {
                Some(Unfinished {
                    cause: read_failure_cause(common, &op),
                    op_id: op,
                    worktree: r.worktree,
                })
            }
            _ => None,
        })
        .collect();
    found.sort_by(|a, b| a.op_id.as_str().cmp(b.op_id.as_str()));
    found
}

pub(crate) struct Env<'a> {
    pub git: &'a Git,
    pub common: &'a Path,
}

// ---------------------------------------------------------------------------
// Who owns an operation
// ---------------------------------------------------------------------------

/// Who runs an operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Owner {
    /// Provably not running.
    Dead,
    /// Running, or not provably dead.
    Alive,
    /// The id does not parse.
    Unknown,
}

static ACTIVE: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Marks an operation of this process as running until dropped. A creation that
/// returned (even with `NeedsRecovery`) is no longer running.
pub(crate) struct Active(String);

impl Active {
    pub(crate) fn enter(op: &OpId) -> Active {
        ACTIVE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(op.to_string());
        Active(op.to_string())
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        let mut v = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(i) = v.iter().position(|o| *o == self.0) {
            v.swap_remove(i);
        }
    }
}

fn is_active(op: &OpId) -> bool {
    ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .any(|o| o == op.as_str())
}

/// `pid-nanos-counter` (hex), as `new_op_id` writes it.
fn parse_op_id(op: &OpId) -> Option<(u32, u128)> {
    let mut it = op.as_str().split('-');
    let (pid, nanos, _, None) = (it.next()?, it.next()?, it.next()?, it.next()) else {
        return None;
    };
    let pid = u32::from_str_radix(pid, 16).ok()?;
    let nanos = u128::from_str_radix(nanos, 16).ok()?;
    (pid != 0 && pid <= i32::MAX as u32).then_some((pid, nanos))
}

/// Start time of `pid` in nanoseconds since the epoch, and whether it is a
/// zombie (dead, waiting to be reaped). `None` if the kernel will not say.
fn process_start(pid: u32) -> Option<(u128, bool)> {
    // SAFETY: a zeroed plain-data struct the kernel fills.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: `info` is `size` bytes and lives for the call.
    let got = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDTBSDINFO,
            0,
            std::ptr::addr_of_mut!(info).cast(),
            size,
        )
    };
    if got != size {
        return None;
    }
    let start = u128::from(info.pbi_start_tvsec) * 1_000_000_000
        + u128::from(info.pbi_start_tvusec) * 1_000;
    // `SZOMB`.
    Some((start, info.pbi_status == 5))
}

pub(crate) fn owner_of(op: &OpId) -> Owner {
    let Some((pid, nanos)) = parse_op_id(op) else {
        return Owner::Unknown;
    };
    if pid == std::process::id() {
        // Our own operations: running only if some thread of ours is in it.
        return if is_active(op) {
            Owner::Alive
        } else {
            Owner::Dead
        };
    }
    // SAFETY: signal 0 only asks whether the process exists.
    if unsafe { libc::kill(pid as libc::pid_t, 0) } != 0 {
        return match io::Error::last_os_error().raw_os_error() {
            Some(libc::ESRCH) => Owner::Dead,
            // EPERM: it exists, and is somebody else's.
            _ => Owner::Alive,
        };
    }
    match process_start(pid) {
        // Dead and unreaped, or a process that started after the operation did:
        // the id was recycled.
        Some((start, zombie)) if zombie || start > nanos => Owner::Dead,
        _ => Owner::Alive,
    }
}

// ---------------------------------------------------------------------------
// The run
// ---------------------------------------------------------------------------

/// Why a handler stopped before the operation was settled.
enum Stop {
    Report(Reason),
    Pending(Pending),
    Fatal(BackendError),
}

impl From<BackendError> for Stop {
    fn from(e: BackendError) -> Self {
        Stop::Fatal(e)
    }
}

impl From<Reason> for Stop {
    fn from(r: Reason) -> Self {
        Stop::Report(r)
    }
}

fn fail(what: impl std::fmt::Display) -> Stop {
    Stop::Report(Reason::Failed(what.to_string()))
}

fn io_fail(context: &str, e: &io::Error) -> Stop {
    fail(format!("{context}: {}", e.kind()))
}

type Step<T> = Result<T, Stop>;

/// What the journal says about one operation: its steps in first-seen order,
/// each with its latest state.
struct Steps(Vec<(String, JournalState)>);

impl Steps {
    fn of(entries: &[JournalEntry], op: &OpId) -> Steps {
        let mut v: Vec<(String, JournalState)> = Vec::new();
        for e in entries.iter().filter(|e| e.op_id == *op) {
            match v.iter_mut().find(|(s, _)| *s == e.step) {
                Some((_, st)) => *st = e.state,
                None => v.push((e.step.clone(), e.state)),
            }
        }
        Steps(v)
    }

    fn done(&self, step: &str) -> bool {
        self.0
            .iter()
            .any(|(s, st)| s == step && *st == JournalState::Done)
    }
}

struct Rx<'a> {
    env: &'a Env<'a>,
    journal: FileJournal,
    anchor: PathBuf,
}

impl Rx<'_> {
    fn list(&self) -> Step<Vec<Worktree>> {
        self.env
            .git
            .worktree_list(&self.anchor)
            .map_err(|e| fail(format!("list worktrees: {e}")))
    }

    fn git_in(&self, git: &Git, cwd: &Path, args: &[&str], stdin: Option<&[u8]>) -> Step<RunOut> {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        match run_git(git, cwd, &args, stdin, None) {
            Ok(out) => Ok(out),
            Err(RunError::Cancelled) => Err(fail("git cancelled")),
            Err(RunError::Io(k)) => Err(fail(format!("git io error: {k}"))),
        }
    }

    /// Runs Git; anything but exit 0 stops recovery on this operation.
    fn git_ok(&self, cwd: &Path, args: &[&str], stdin: Option<&[u8]>) -> Step<Vec<u8>> {
        let out = self.git_in(self.env.git, cwd, args, stdin)?;
        if out.code == Some(0) {
            Ok(out.stdout)
        } else {
            Err(fail(format!(
                "git {} exited {:?}: {}",
                args.first().copied().unwrap_or_default(),
                out.code,
                out.stderr.lines().next().unwrap_or_default()
            )))
        }
    }

    fn append(&self, op: &OpId, step: &str, state: JournalState) -> Result<(), BackendError> {
        self.journal.append(op, step, state)
    }

    /// The operation is over: every step still at `Intent` is settled, and the
    /// terminal step is `Done`, so the trait-level report calls it complete.
    fn close_completed(
        &self,
        op: &OpId,
        steps: &Steps,
        terminal: &str,
    ) -> Result<(), BackendError> {
        for (step, state) in &steps.0 {
            if *state == JournalState::Intent && step != terminal {
                self.append(op, step, JournalState::Done)?;
            }
        }
        if !steps.done(terminal) {
            self.append(op, terminal, JournalState::Done)?;
        }
        Ok(())
    }

    /// The operation built nothing that remains: every step is `Undone`.
    fn close_rolled_back(&self, op: &OpId, steps: &Steps) -> Result<(), BackendError> {
        if steps.0.is_empty() {
            return self.append(op, "register", JournalState::Undone);
        }
        for (step, state) in &steps.0 {
            if *state != JournalState::Undone {
                self.append(op, step, JournalState::Undone)?;
            }
        }
        Ok(())
    }
}

/// Serializes recoveries of one repository, across threads and processes.
struct RecoveryLock {
    _file: File,
}

impl RecoveryLock {
    fn acquire(common: &Path) -> Result<Self, BackendError> {
        let io = |context: &'static str| {
            move |e: io::Error| BackendError::Io {
                kind: e.kind(),
                context: context.into(),
            }
        };
        ensure_state_dirs(common).map_err(io("create state directory"))?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(state_dir(common).join("recovery.lock"))
            .map_err(io("open recovery lock"))?;
        loop {
            // SAFETY: valid descriptor owned by `file`.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
                return Ok(Self { _file: file });
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(io("take recovery lock")(e));
            }
        }
    }
}

pub(crate) fn run(env: &Env<'_>) -> Result<Recovered, BackendError> {
    let state = state_dir(env.common);
    let journal = FileJournal::at(state.join("journal.log"));
    if !state.is_dir() {
        // Nothing was ever journaled here.
        return Ok(Recovered {
            report: classify(&journal.entries()?),
            handled: Vec::new(),
        });
    }
    let _lock = RecoveryLock::acquire(env.common)?;
    let scan = scan_op_records(env.common);
    if scan.unreadable_dir {
        return Err(BackendError::Journal("read: operation records".into()));
    }
    // A damaged journal is an error: nothing is guessed from it.
    let logged = journal.logged()?;
    let (_, anchor) = anchor_of(env.git, env.common)?;
    let rx = Rx {
        env,
        journal,
        anchor,
    };

    let mut handled: Vec<Handled> = Vec::new();
    for (op, record) in &scan.records {
        let steps = Steps::of(&logged, op);
        let outcome = match owner_of(op) {
            Owner::Alive => Err(Stop::Pending(Pending::OwnerRunning)),
            Owner::Unknown => Err(Stop::Report(Reason::UnreadableRecord)),
            Owner::Dead => match record {
                RecordState::Unknown => Err(Stop::Report(Reason::UnreadableRecord)),
                RecordState::Known(r) if r.kind == "create" => create_op(&rx, op, r, &steps),
                RecordState::Known(r) => leftover_reshare_op(&rx, op, r, &steps),
            },
        };
        let action = match outcome {
            Ok(a) => a,
            Err(Stop::Report(r)) => Action::Reported(r),
            Err(Stop::Pending(p)) => Action::LeftPending(p),
            Err(Stop::Fatal(e)) => return Err(e),
        };
        handled.push(Handled {
            op_id: op.clone(),
            action,
        });
    }
    finish_journal_only(&rx, &logged, &scan.records, &mut handled)?;
    orphan_swap_dirs(&rx, &scan.records, &mut handled);
    remove_dead_temp_records(env.common);

    // The report is the journal as it now stands; an operation recovery could
    // not settle is never reported complete.
    let mut report = classify(&rx.journal.entries()?);
    for h in &handled {
        if matches!(h.action, Action::LeftPending(_) | Action::Reported(_)) {
            report.completed.retain(|o| *o != h.op_id);
            report.rolled_back.retain(|o| *o != h.op_id);
            if !report.needs_attention.contains(&h.op_id) {
                report.needs_attention.push(h.op_id.clone());
            }
        }
    }
    Ok(Recovered { report, handled })
}

// ---------------------------------------------------------------------------
// A creation
// ---------------------------------------------------------------------------

fn lstat(p: &Path) -> io::Result<fs::Metadata> {
    fs::symlink_metadata(p)
}

fn create_op(rx: &Rx<'_>, op: &OpId, rec: &OpRecord, steps: &Steps) -> Step<Action> {
    let final_path = rec.worktree.as_path();
    let op_dir = rec.staging.as_path();
    let common = rx.env.common;
    // The record is ours only if it says what creation writes: a scratch
    // directory named for this operation beside the final path.
    let Some(name) = final_path.file_name() else {
        return Err(Reason::UnreadableRecord.into());
    };
    // An operation record an old build wrote names the stage directory with the old prefix; the daemon's
    // migration moved the record without rewriting it (R1 change request 3, rule 5).
    let want = format!(".tadpole-stage-{op}");
    let want_old = format!(".treepool-stage-{op}"); // legacy-name: temp directory of an old operation
    let named = op_dir.file_name() == Some(OsStr::new(&want))
        || op_dir.file_name() == Some(OsStr::new(&want_old));
    if !named || op_dir.parent() != final_path.parent() {
        return Err(Reason::UnreadableRecord.into());
    }
    let holder = op_dir.join("tree");
    let hidden_tree = holder.join(name);

    let mut listed = rx.list()?;
    let at = |listed: &[Worktree], p: &Path| listed.iter().any(|w| canon(&w.path) == canon(p));
    // `git worktree move` renames the directory and then fixes the links. If the
    // process died between, the tree is at the final name and Git still lists
    // the hidden one: `repair` rewrites the links from the worktree's own `.git`.
    if at(&listed, &hidden_tree)
        && !exists(&hidden_tree)
        && exists(final_path)
        && !at(&listed, final_path)
    {
        rx.git_ok(
            &rx.anchor,
            &["worktree", "repair", &final_path.to_string_lossy()],
            None,
        )?;
        listed = rx.list()?;
    }
    let (reg_final, reg_hidden) = (at(&listed, final_path), at(&listed, &hidden_tree));
    let (on_final, on_hidden) = (exists(final_path), exists(&hidden_tree));
    let tree = if reg_hidden && on_hidden {
        Some((hidden_tree.clone(), true))
    } else if reg_final && on_final {
        Some((final_path.to_path_buf(), false))
    } else {
        None
    };
    let Some((tree, hidden)) = tree else {
        if on_final || on_hidden {
            // A directory is at our name and Git does not list it: theirs.
            return Err(Reason::Unregistered.into());
        }
        let registered = reg_final || reg_hidden;
        if !registered && !steps.done("register") {
            return roll_back(rx, op, rec, steps, &hidden_tree);
        }
        // Registered or once registered, and the tree is gone. If the place it
        // lived in is still there on the volume the record names, someone
        // removed it: nothing is left to build. If not, the volume may be
        // offline, which is never a deletion cue. A folder at the parent's path
        // alone proves nothing: a mount point stays behind when its volume is
        // unmounted (#510). A record that names no volume cannot tell.
        return if parent_on_recorded_volume(final_path, rec.volume_uuid) {
            // `exists` above reads any error as "not there". Before a guard is
            // released, the file system has to say so itself, on the volume
            // just identified.
            confirm_absent(final_path)?;
            // In place, staging writes straight into the operation directory,
            // so a tracked top-level file named `tree` sits where a hidden
            // build keeps its holder. Nothing can be under a regular file.
            let holder_is_file = hidden_tree
                .parent()
                .is_some_and(|h| lstat(h).is_ok_and(|m| m.is_file()));
            if reg_hidden || !holder_is_file {
                confirm_absent(&hidden_tree)?;
            }
            // Git's registration is left for Git, as plain Git leaves it: only
            // the locks this operation set go, so `git worktree prune` can take it.
            for p in [final_path, hidden_tree.as_path()] {
                if !at(&listed, p) {
                    continue;
                }
                if let Some(admin) = admin_dir(p, common) {
                    release_guard(&admin, op)
                        .and_then(|()| release_init_lock(&admin))
                        .map_err(|e| io_fail("unlock", &e))?;
                }
            }
            roll_back(rx, op, rec, steps, &hidden_tree)
        } else {
            Err(Stop::Pending(Pending::VolumeOffline))
        };
    };

    let admin = git_dir_of(&tree).ok_or_else(|| fail("worktree .git unreadable"))?;
    // The creation already finished on disk: `finish` writes this operation's
    // marker only once the tree is complete and its locks are released. Only the
    // bookkeeping is left (the process died before the record went, or could
    // not remove it). The worktree is in use: a commit made in it since is the
    // user's and is not looked at.
    if marks(&admin, op) {
        release_guard(&admin, op)
            .and_then(|()| release_init_lock(&admin))
            .map_err(|e| io_fail("unlock", &e))?;
        rx.close_completed(op, steps, "finish")?;
        remove_record(common, op)?;
        drop_scaffolding(op_dir, &hidden_tree).map_err(|e| io_fail("scaffolding", &e))?;
        return Ok(Action::Finished);
    }
    // The worktree must still be at the commit it was registered at (#629). A
    // record an older build wrote names no commit; registration's soft reset
    // left `ORIG_HEAD` there, which a commit does not move.
    let registered_at = match &rec.commit {
        Some(c) => Some(c.clone()),
        None => rx.env.git.rev_parse(&tree, "ORIG_HEAD").ok().flatten(),
    };
    if let Some(want) = registered_at {
        match rx.env.git.rev_parse(&tree, "HEAD") {
            Ok(Some(head)) if head == want => {}
            Ok(_) => return Err(Reason::HeadMoved.into()),
            Err(e) => return Err(fail(format!("read HEAD: {e}"))),
        }
    }
    // The dead operation's own index lock is its guard, not another Git: the
    // resume works under it and releases it once the tree is complete.
    let guarded = holds_guard(&admin, op);
    if !guarded && exists(&admin.join("index.lock")) {
        return Err(Reason::IndexLocked.into());
    }
    let guard = guarded.then_some((admin.as_path(), op));
    drop_scaffolding(op_dir, &hidden_tree).map_err(|e| io_fail("staging cleanup", &e))?;
    let fill_done = steps.done("fill");
    build_index(rx, op, &tree, &admin, fill_done)?;
    // Staging links are gone, so the refresh sees the final stat data.
    refresh(rx, &tree, guard)?;
    if !fill_done {
        complete_files(rx, &tree, guard)?;
    }
    // Complete: the index lock and Git's `locked` go, in plain Git's order
    // (Git refuses to move a locked worktree).
    release_guard(&admin, op)
        .and_then(|()| release_init_lock(&admin))
        .map_err(|e| io_fail("unlock", &e))?;

    // Publish.
    let tree = if hidden {
        let _lock = RepoLock::acquire(common)?;
        if exists(final_path) {
            return Err(Reason::Preserved(vec![final_path.to_path_buf()]).into());
        }
        rx.git_ok(
            &rx.anchor,
            &[
                "worktree",
                "move",
                &tree.to_string_lossy(),
                &final_path.to_string_lossy(),
            ],
            None,
        )?;
        final_path.to_path_buf()
    } else {
        tree
    };
    let admin = git_dir_of(&tree).ok_or_else(|| fail("worktree .git unreadable"))?;
    // Creation's own last step, in its own order: marker, journal, then record.
    write_durable(
        &admin.join(MARKER),
        format!("backend=clone\nop={op}\n").as_bytes(),
        "marker",
    )
    .map_err(|e| io_fail("managed marker", &e))?;
    // The journal is closed while the record still exists: a failure here leaves
    // the operation visible, and the retry does this again. Closing it after the
    // record was removed would leave a complete tree that nothing re-examines.
    rx.close_completed(op, steps, "finish")?;
    remove_record(common, op)?;
    drop_scaffolding(op_dir, &hidden_tree).map_err(|e| io_fail("scaffolding", &e))?;
    Ok(Action::Finished)
}

/// Nothing is at `p`, as the file system says. Any other error, or something
/// there after all, is not proof.
fn confirm_absent(p: &Path) -> Step<()> {
    match lstat(p) {
        Ok(_) => Err(fail("the worktree appeared during recovery")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_fail("cannot confirm the worktree is gone", &e)),
    }
}

/// The final path's parent is a directory on the volume the record names. A
/// record that names none, or a volume whose UUID cannot be read now, is not
/// proof. The device number is never consulted (#935).
fn parent_on_recorded_volume(final_path: &Path, recorded: Option<u128>) -> bool {
    let (Some(parent), Some(id)) = (final_path.parent(), recorded) else {
        return false;
    };
    parent.is_dir() && volume_uuid(parent) == Some(id)
}

/// The UUID of the volume `path` is on (following links), which unlike `st_dev`
/// stays the same across remounts and reboots. `None` when it cannot be read.
pub(crate) fn volume_uuid(path: &Path) -> Option<u128> {
    // Darwin packs the reply: length, returned attribute masks, then the bytes.
    #[repr(C)]
    #[derive(Default)]
    struct Reply {
        length: u32,
        returned: [u32; 5],
        uuid: [u8; 16],
    }
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut attrs = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: libc::ATTR_CMN_RETURNED_ATTRS,
        volattr: libc::ATTR_VOL_INFO | libc::ATTR_VOL_UUID,
        dirattr: 0,
        fileattr: 0,
        forkattr: 0,
    };
    let mut reply = Reply::default();
    let size = std::mem::size_of::<Reply>();
    // SAFETY: `path` is NUL-terminated, `attrs` and `reply` are live, aligned C
    // structures, and `size` bounds the writable buffer. No pointer escapes.
    let rc = unsafe {
        libc::getattrlist(
            path.as_ptr(),
            (&raw mut attrs).cast(),
            (&raw mut reply).cast(),
            size,
            0,
        )
    };
    let id = u128::from_be_bytes(reply.uuid);
    (rc == 0
        && reply.length as usize == size
        && reply.returned[1] & libc::ATTR_VOL_UUID != 0
        && id != 0)
        .then_some(id)
}

fn remove_record(common: &Path, op: &OpId) -> Step<()> {
    // The operation is settled: its recorded cause has nothing left to explain.
    remove_failure_cause(common, op);
    match remove_op_record(common, op) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_fail("operation record", &e)),
    }
}

/// Nothing built remains: take our scaffolding and the record away.
fn roll_back(
    rx: &Rx<'_>,
    op: &OpId,
    rec: &OpRecord,
    steps: &Steps,
    hidden_tree: &Path,
) -> Step<Action> {
    drop_scaffolding(&rec.staging, hidden_tree).map_err(|e| io_fail("scaffolding", &e))?;
    rx.close_rolled_back(op, steps)?;
    remove_record(rx.env.common, op)?;
    Ok(Action::RolledBack)
}

/// Removes the scratch space of one operation. It is named for the operation,
/// beside the final path, and holds only our staged clones and (hidden) empty
/// directories; the hidden tree itself is never inside what is removed.
fn drop_scaffolding(op_dir: &Path, hidden_tree: &Path) -> io::Result<()> {
    if lstat(op_dir).is_err() {
        return Ok(());
    }
    // Present, absent, or cannot tell. "Cannot tell" (EACCES, EIO) may be a tree in
    // there, so it counts as present: unknown never selects the larger deletion (#512 F10).
    let tree_may_be_there = match lstat(hidden_tree) {
        Ok(_) => true,
        Err(e) => e.kind() != io::ErrorKind::NotFound,
    };
    let result = if tree_may_be_there {
        // The tree still lives in here: only the staging area goes.
        let stage = op_dir.join("stage");
        if lstat(&stage).is_ok() {
            fs::remove_dir_all(stage)
        } else {
            Ok(())
        }
    } else {
        fs::remove_dir_all(op_dir)
    };
    match result {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The index is built privately and published by exclusive link, as creation
/// does. An index that exists is somebody's, or ours; before `fill` was `Done`
/// it must equal `HEAD` to be treated as ours.
fn build_index(rx: &Rx<'_>, op: &OpId, tree: &Path, admin: &Path, fill_done: bool) -> Step<()> {
    let index = admin.join("index");
    let private = admin.join(format!("index.tadpole-{op}"));
    // Named for this operation, derived from `HEAD`, never read by anyone. One an old build
    // left (the old prefix) is ours too and goes the same way.
    let _ = fs::remove_file(&private);
    // A Git killed while it held the private index's lock left it: named for
    // this dead operation, so it is ours.
    let _ = fs::remove_file(admin.join(format!("index.tadpole-{op}.lock")));
    let _ = fs::remove_file(admin.join(format!("index.treepool-{op}"))); // legacy-name: private index of an old operation
    if !exists(&index) {
        if fill_done {
            return Err(fail("index missing after fill"));
        }
        let git = rx.env.git.clone().env("GIT_INDEX_FILE", &private);
        let built = rx
            .git_in(&git, tree, &["read-tree", "HEAD"], None)
            .and_then(|out| {
                if out.code == Some(0) {
                    Ok(())
                } else {
                    Err(fail(format!("read-tree exited {:?}", out.code)))
                }
            });
        let linked = built.and_then(|()| match publish::link_exclusive(&private, &index) {
            Ok(()) => Ok(()),
            // Somebody staged something first. It is theirs.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                Err(Stop::Report(Reason::StagedChange))
            }
            Err(e) if is_enospc(&e) => Err(fail("no space left on device")),
            Err(e) => Err(io_fail("publish index", &e)),
        });
        let _ = fs::remove_file(&private);
        return linked;
    }
    if fill_done {
        return Ok(());
    }
    let out = rx.git_in(
        rx.env.git,
        tree,
        &["diff-index", "--cached", "--quiet", "HEAD"],
        None,
    )?;
    match out.code {
        Some(0) => Ok(()),
        Some(1) => Err(Reason::StagedChange.into()),
        other => Err(fail(format!("diff-index exited {other:?}"))),
    }
}

/// `update-index --refresh`. Exit 1 means "some file differs from the index",
/// which is status, not failure. `guard` is the admin directory and the dead
/// operation whose index lock is still held: the refresh then works on a
/// private copy, as creation's does (#629).
fn refresh(rx: &Rx<'_>, tree: &Path, guard: Option<(&Path, &OpId)>) -> Step<()> {
    let out = match guard {
        None => rx.git_in(rx.env.git, tree, &["update-index", "-q", "--refresh"], None)?,
        Some((admin, op)) => match refresh_held(rx.env.git, tree, admin, op, None) {
            Ok(out) => out,
            Err(HeldRefresh::Cancelled) => return Err(fail("git cancelled")),
            Err(HeldRefresh::Git(k)) => return Err(fail(format!("git io error: {k}"))),
            Err(HeldRefresh::Io(what, e)) => return Err(io_fail(what, &e)),
            Err(HeldRefresh::NotOurs) => return Err(Reason::IndexLocked.into()),
        },
    };
    match out.code {
        Some(0 | 1) => Ok(()),
        other => Err(fail(format!(
            "update-index exited {other:?}: {}",
            out.stderr.lines().next().unwrap_or_default()
        ))),
    }
}

/// Tracked files that differ from the index: `(missing, differing)`, by path.
fn differences(rx: &Rx<'_>, tree: &Path) -> Step<(Vec<PathBuf>, Vec<PathBuf>)> {
    let out = rx.git_ok(tree, &["diff-files", "--name-only", "-z"], None)?;
    let (mut missing, mut differing) = (Vec::new(), Vec::new());
    for raw in out.split(|b| *b == 0).filter(|p| !p.is_empty()) {
        let rel = PathBuf::from(OsStr::from_bytes(raw));
        match lstat(&tree.join(&rel)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => missing.push(rel),
            // Present (an edit, a torn write) or blocked by a file where a
            // directory is needed: somebody else's.
            _ => differing.push(rel),
        }
    }
    Ok((missing, differing))
}

/// Before `fill` was `Done`: write what is missing, never what is there.
fn complete_files(rx: &Rx<'_>, tree: &Path, guard: Option<(&Path, &OpId)>) -> Step<()> {
    let (missing, differing) = differences(rx, tree)?;
    if !differing.is_empty() {
        return Err(Reason::Preserved(differing).into());
    }
    if !missing.is_empty() {
        let config = rx
            .env
            .git
            .effective_config(tree)
            .map_err(|e| fail(format!("read config: {e}")))?;
        let transforms = config.get_bool("core.autocrlf") == Some(true)
            || config
                .get_str("core.eol")
                .is_some_and(|v| v.eq_ignore_ascii_case("crlf"));
        let attrs = rx
            .env
            .git
            .check_attr_cached(tree, &eligibility::CHECKOUT_ATTRS, &missing)
            .map_err(|e| fail(format!("read attributes: {e}")))?;
        if transforms || !eligibility::transformed_paths(&attrs).is_empty() {
            return Err(Reason::Transformed.into());
        }
        let list = nul_list(&missing);
        // No `-f`: Git creates each file exclusively and refuses an occupied name.
        rx.git_ok(tree, &["checkout-index", "-z", "--stdin"], Some(&list))?;
        refresh(rx, tree, guard)?;
    }
    let (missing, differing) = differences(rx, tree)?;
    if missing.is_empty() && differing.is_empty() {
        Ok(())
    } else {
        Err(fail("tree differs from the index after fill"))
    }
}

// ---------------------------------------------------------------------------
// A re-share batch
// ---------------------------------------------------------------------------

/// A path inside a worktree: relative, no `..`, nothing absolute.
fn safe_rel(p: &Path) -> bool {
    !p.as_os_str().is_empty() && p.components().all(|c| matches!(c, Component::Normal(_)))
}

/// A `reshare` record left by the retired re-share lane. Report-only: it never
/// compares, swaps or deletes a kept copy. With nothing kept the record is closed.
fn leftover_reshare_op(rx: &Rx<'_>, op: &OpId, rec: &OpRecord, steps: &Steps) -> Step<Action> {
    let wt = rec.worktree.as_path();
    if !rec.files.iter().all(|f| safe_rel(f)) {
        // A record that names a path outside the worktree is not one we wrote.
        return Err(Reason::UnreadableRecord.into());
    }
    // A missing worktree may be on a volume that is away: only its identity says
    // otherwise, and no build recorded one for a re-share (#935).
    if lstat(wt).is_err() && !parent_on_recorded_volume(wt, rec.volume_uuid) {
        return Err(Stop::Pending(Pending::VolumeOffline));
    }
    let swap = state_dir(rx.env.common).join("swap").join(op.as_str());
    // Everything in the swap directory is a kept copy or something recovery does
    // not understand: both are named, neither is touched.
    let mut kept: BTreeSet<usize> = BTreeSet::new();
    let mut extra: Vec<PathBuf> = Vec::new();
    match fs::read_dir(&swap) {
        Ok(rd) => {
            for e in rd.flatten() {
                let name = e.file_name();
                match name
                    .to_str()
                    .and_then(|n| n.parse::<usize>().ok())
                    .filter(|&i| i < rec.files.len())
                {
                    Some(i) => {
                        kept.insert(i);
                    }
                    None => extra.push(PathBuf::from("swap").join(name)),
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(io_fail("swap directory", &e)),
    }
    if kept.is_empty() && extra.is_empty() {
        match fs::remove_dir(&swap) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_fail("swap directory", &e)),
        }
        rx.close_completed(op, steps, "verify")?;
        remove_record(rx.env.common, op)?;
        return Ok(Action::Finished);
    }
    extra.sort();
    let mut named: Vec<PathBuf> = kept.iter().map(|&i| rec.files[i].clone()).collect();
    named.extend(extra);
    Err(Reason::BothCopies(named).into())
}

/// A creation whose `finish` wrote the marker and removed the record but never
/// got `finish` journaled `Done`: the journal says `finish` `Intent`, there is no
/// record, every other step is `Done`. Today's creation leaves this when the last
/// append fails (a full volume); an older build, which removed the record before
/// journaling `Done`, left it when killed in between.
///
/// The record's absence is not proof on its own (#511): it is closed as finished
/// only when a worktree's admin directory holds the managed marker this operation
/// wrote. Otherwise it is reported and the journal is left as it is.
///
/// Also a lone `register` `Intent` with no record (#512 F7): closed as rolled back,
/// journal only (see the comment in the loop).
fn finish_journal_only(
    rx: &Rx<'_>,
    logged: &[JournalEntry],
    records: &[(OpId, RecordState)],
    handled: &mut Vec<Handled>,
) -> Result<(), BackendError> {
    let mut seen: Vec<&OpId> = Vec::new();
    for e in logged {
        if !seen.contains(&&e.op_id) {
            seen.push(&e.op_id);
        }
    }
    for op in seen {
        if records.iter().any(|(o, _)| o == op) || owner_of(op) != Owner::Dead {
            continue;
        }
        let steps = Steps::of(logged, op);
        let finish_open = steps
            .0
            .iter()
            .any(|(s, st)| s == "finish" && *st == JournalState::Intent);
        let rest_done = steps
            .0
            .iter()
            .all(|(s, st)| s == "finish" || *st == JournalState::Done);
        // A creation whose registration was taken back, or never made, and whose closing
        // `register Undone` could not be written (a full volume; #512 F7). Creation removes
        // the record only once it has seen that nothing was registered, so a lone
        // `register` `Intent` with no record built nothing: it is closed as rolled back,
        // once, rather than reported as needing attention forever. Nothing is deleted.
        if matches!(steps.0.as_slice(), [(s, JournalState::Intent)] if s == "register")
            && !marked_by(rx.env.common, op)
        {
            rx.close_rolled_back(op, &steps)?;
            handled.push(Handled {
                op_id: op.clone(),
                action: Action::RolledBack,
            });
            continue;
        }
        if finish_open && rest_done && steps.done("register") {
            let action = if marked_by(rx.env.common, op) {
                rx.close_completed(op, &steps, "finish")?;
                Action::Finished
            } else {
                Action::Reported(Reason::Failed(
                    "the journal says the worktree was being finished, but no worktree \
                     carries the mark that it was"
                        .to_owned(),
                ))
            };
            handled.push(Handled {
                op_id: op.clone(),
                action,
            });
        }
    }
    Ok(())
}

/// A `.tmp-<op>` file is an operation record that was being written and never renamed
/// into place (#512 F11): nothing reads it. A dead writer's can never be renamed now, so it
/// goes. A live or unknown writer's is left alone. Best effort: a failure costs only time.
fn remove_dead_temp_records(common: &Path) {
    let Ok(rd) = fs::read_dir(state_dir(common).join("ops")) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name();
        let Some(op) = name.as_bytes().strip_prefix(TMP_RECORD_PREFIX) else {
            continue;
        };
        let Ok(op) = std::str::from_utf8(op) else {
            continue;
        };
        if owner_of(&OpId::new(op)) == Owner::Dead && e.file_type().is_ok_and(|t| t.is_file()) {
            let _ = fs::remove_file(e.path());
        }
    }
}

/// Whether a worktree admin directory of the repository at `common` holds the
/// managed marker that creation `op` wrote (`op=<op>` in it).
fn marked_by(common: &Path, op: &OpId) -> bool {
    let Ok(rd) = fs::read_dir(common.join("worktrees")) else {
        return false;
    };
    rd.flatten().any(|e| marks(&e.path(), op))
}

/// The admin directory `admin` holds the managed marker operation `op` wrote.
fn marks(admin: &Path, op: &OpId) -> bool {
    let line = format!("op={op}");
    existing_marker(admin)
        .and_then(|m| fs::read_to_string(m).ok())
        .is_some_and(|text| text.lines().any(|l| l == line))
}

/// A swap directory whose operation has no record: both copies are on disk and
/// nothing says which files they are. Only a dead owner's is looked at: reported,
/// never touched; an empty one is ours and goes. A live owner's is skipped (its
/// record may postdate this run's snapshot), and an id that does not parse is
/// reported and left whole.
fn orphan_swap_dirs(rx: &Rx<'_>, records: &[(OpId, RecordState)], handled: &mut Vec<Handled>) {
    let Ok(rd) = fs::read_dir(state_dir(rx.env.common).join("swap")) else {
        return;
    };
    let mut names: Vec<String> = rd
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .collect();
    names.sort();
    for name in names {
        let op = OpId::new(&name);
        if records.iter().any(|(o, _)| *o == op) {
            continue;
        }
        let dir = state_dir(rx.env.common).join("swap").join(&name);
        match owner_of(&op) {
            // Its record may simply have been written after this run took its
            // snapshot: not an orphan, not ours to touch.
            Owner::Alive => continue,
            // An id that cannot be read has no provable owner: report it and
            // remove nothing, not even an empty directory.
            Owner::Unknown => {}
            Owner::Dead => {
                if fs::remove_dir(&dir).is_ok() {
                    continue;
                }
            }
        }
        handled.push(Handled {
            op_id: op,
            action: Action::Reported(Reason::BothCopies(Vec::new())),
        });
    }
}

// ---------------------------------------------------------------------------
// Tests (S8): written before the implementation
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    mod legacy_names;

    use super::*;
    use crate::backend::StorageBackend;
    use crate::clone::backend::tests::{compare_plain_git, created, Fx};
    use crate::clone::backend::{CloneBackend, CreateOptions, PathRepoResolver, Publication};
    use crate::clone::journal::RecordState;
    use crate::clone::journal::{
        read_op_record, scan_op_records, state_dir, write_op_record, Anchors,
    };
    use crate::types::{Coverage, JournalState, PendingReason};
    use std::fs;
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::process::ExitStatusExt;
    use std::process::Command;
    use std::sync::Arc;

    const CHILD_ENV: &str = "TREEPOOL_S8_CHILD";
    const A: &str = "src/a.txt";
    const B: &str = "src/b.txt";

    impl Fx {
        fn records(&self) -> Vec<String> {
            let dir = self.common_dir().join("tadpole/ops");
            let mut v: Vec<String> = fs::read_dir(dir)
                .map(|rd| {
                    rd.flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            v.sort();
            v
        }

        /// The hidden tree of an unfinished hidden creation, if any.
        fn hidden_tree(&self, name: &str) -> Option<PathBuf> {
            fs::read_dir(self.root.join("wts"))
                .ok()?
                .flatten()
                .map(|e| e.path().join("tree").join(name))
                .find(|p| p.exists())
        }

        fn journal_lines(&self) -> Vec<String> {
            self.journal_text().lines().map(str::to_owned).collect()
        }
    }

    fn mode_word(m: Publication) -> &'static str {
        match m {
            Publication::InPlace => "in-place",
            Publication::Hidden => "hidden",
        }
    }

    fn mode_of(word: &str) -> Publication {
        if word == "hidden" {
            Publication::Hidden
        } else {
            Publication::InPlace
        }
    }

    fn die() -> ! {
        // SAFETY: killing our own process.
        unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
        loop {
            std::thread::park();
        }
    }

    /// Runs in a child process and kills itself with SIGKILL at the point named
    /// by the parent. Does nothing unless the parent asks through `CHILD_ENV`.
    #[test]
    fn s8_child() {
        let Ok(spec) = std::env::var(CHILD_ENV) else {
            return;
        };
        let p: Vec<&str> = spec.split(';').collect();
        let ctx = Fx::reopen(Path::new(p[0]));
        match p[1] {
            "create" => {
                let (name, step, when) = (p[2], p[3].to_owned(), p[4]);
                let b = ctx.backend_with(mode_of(p[5]));
                let req = match p.get(6) {
                    Some(branch) => ctx.branch(name, branch),
                    None => ctx.detached(name),
                };
                let at = move |s: &str| {
                    if s == step {
                        die();
                    }
                };
                match when {
                    "inside" => b.set_step_hook(Box::new(move |s| at(s))),
                    "point" => b.set_point_hook(Box::new(move |s| at(s))),
                    _ => b.set_done_hook(Box::new(move |s| at(s))),
                }
                let _ = b.create(&req, &CreateOptions::default());
                std::process::exit(3);
            }
            other => panic!("unknown child kind {other}"),
        }
    }

    fn killed(spec: String) {
        let st = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "clone::recovery::tests::s8_child",
                "--test-threads=1",
                "--nocapture",
            ])
            .env(CHILD_ENV, &spec)
            .output()
            .expect("spawn child")
            .status;
        assert_eq!(
            st.signal(),
            Some(libc::SIGKILL),
            "{spec}: child must die by SIGKILL, got {st:?}"
        );
    }

    fn kill_create(ctx: &Fx, name: &str, step: &str, when: &str, mode: Publication) {
        killed(format!(
            "{};create;{name};{step};{when};{}",
            ctx.root.display(),
            mode_word(mode)
        ));
    }

    /// The journal's operation: the last entry's id.
    fn last_op(ctx: &Fx, b: &CloneBackend) -> OpId {
        b.journal(&ctx.repo_id())
            .unwrap()
            .entries()
            .unwrap()
            .last()
            .unwrap()
            .op_id
            .clone()
    }

    fn last_entry(ctx: &Fx, op: &OpId) -> (String, JournalState) {
        let lines = ctx.journal_lines();
        let l = lines
            .iter()
            .rev()
            .find(|l| l.starts_with(op.as_str()))
            .unwrap();
        let mut it = l.split('\t').skip(1);
        let step = it.next().unwrap().to_owned();
        let state = match it.next().unwrap() {
            "intent" => JournalState::Intent,
            "done" => JournalState::Done,
            _ => JournalState::Undone,
        };
        (step, state)
    }

    /// Same bytes, modes, names, index and status as plain Git.
    fn assert_plain_git(ctx: &Fx, dir: &Path) {
        let plain = ctx.root.join(format!(
            "plain-{}",
            dir.file_name().unwrap().to_string_lossy()
        ));
        compare_plain_git(ctx, dir, &plain);
        // Not left registered: the comparison tree is ours.
        ctx.g(
            &ctx.main,
            &["worktree", "remove", "--force", plain.to_str().unwrap()],
        );
    }

    fn no_scaffolding(ctx: &Fx) {
        assert_eq!(
            ctx.records(),
            Vec::<String>::new(),
            "operation records left"
        );
        if let Ok(rd) = fs::read_dir(ctx.root.join("wts")) {
            for e in rd.flatten() {
                assert!(
                    !e.file_name()
                        .to_string_lossy()
                        .starts_with(".tadpole-stage-"),
                    "scaffolding left: {:?}",
                    e.file_name()
                );
            }
        }
    }

    // -----------------------------------------------------------------------
    // Creation: kill at each step, restart twice
    // -----------------------------------------------------------------------

    fn steps_of(mode: Publication) -> Vec<&'static str> {
        let mut v = vec!["register", "stage", "publish", "fill", "refresh"];
        if mode == Publication::Hidden {
            v.push("move");
        }
        v.push("finish");
        v
    }

    fn kill_matrix(mode: Publication) {
        for step in steps_of(mode) {
            for when in ["inside", "between"] {
                let tag = format!("{} {step}/{when}", mode_word(mode));
                let fx = Fx::new("s8-matrix");
                let ctx = Fx::reopen(&fx.root);
                kill_create(&ctx, "killed", step, when, mode);
                let b = ctx.backend_with(mode);
                let op = last_op(&ctx, &b);
                let (last_step, last_state) = last_entry(&ctx, &op);
                assert_eq!(last_step, step, "{tag}");
                assert_eq!(
                    last_state,
                    if when == "inside" {
                        JournalState::Intent
                    } else {
                        JournalState::Done
                    },
                    "{tag}"
                );

                // Restart twice.
                let r1 = b.recover_repo(&ctx.repo_id()).unwrap();
                let r2 = b.recover_repo(&ctx.repo_id()).unwrap();
                assert_eq!(
                    r1.report, r2.report,
                    "{tag}: second restart changes nothing"
                );
                assert!(r2.handled.is_empty(), "{tag}: {:?}", r2.handled);
                let r3 = b.recover_repo(&ctx.repo_id()).unwrap();
                assert_eq!(r2, r3, "{tag}");

                let path = ctx.wt("killed");
                if (step, when) == ("register", "inside") {
                    // Nothing was registered: rolled back, and the name is free.
                    assert_eq!(r1.report.rolled_back, vec![op.clone()], "{tag}: {r1:?}");
                    assert!(r1.report.completed.is_empty() && r1.report.needs_attention.is_empty());
                    assert_eq!(
                        r1.handled,
                        vec![Handled {
                            op_id: op.clone(),
                            action: Action::RolledBack
                        }],
                        "{tag}"
                    );
                    assert!(!path.exists(), "{tag}");
                    assert_eq!(ctx.listed().len(), 1, "{tag}: no registration");
                    no_scaffolding(&ctx);
                    let v = created(
                        b.create(&ctx.detached("killed"), &CreateOptions::default())
                            .unwrap(),
                    );
                    assert_eq!(b.inspect(&v).unwrap().coverage, Coverage::Managed, "{tag}");
                    continue;
                }
                assert_eq!(r1.report.completed, vec![op.clone()], "{tag}: {r1:?}");
                assert!(r1.report.needs_attention.is_empty(), "{tag}: {r1:?}");
                if (step, when) == ("finish", "between") {
                    assert!(r1.handled.is_empty(), "{tag}: already complete");
                } else {
                    assert_eq!(
                        r1.handled,
                        vec![Handled {
                            op_id: op.clone(),
                            action: Action::Finished
                        }],
                        "{tag}"
                    );
                }
                // The view: Managed, registered once, equal to plain Git.
                assert_eq!(
                    b.inspect(&ctx.view("killed")).unwrap().coverage,
                    Coverage::Managed,
                    "{tag}"
                );
                assert_eq!(ctx.listed().len(), 2, "{tag}: one registration");
                assert_eq!(
                    ctx.listed().iter().filter(|p| **p == path).count(),
                    1,
                    "{tag}"
                );
                assert_plain_git(&ctx, &path);
                no_scaffolding(&ctx);
                assert_eq!(
                    last_entry(&ctx, &op),
                    ("finish".to_owned(), JournalState::Done),
                    "{tag}"
                );
                // The trait-level report agrees.
                let j = b.journal(&ctx.repo_id()).unwrap();
                assert_eq!(b.recover(&j).unwrap(), r1.report, "{tag}");
                // A retry is refused, never a second registration.
                assert!(
                    matches!(
                        b.create(&ctx.detached("killed"), &CreateOptions::default()),
                        Err(crate::types::BackendError::PathExists { .. })
                    ),
                    "{tag}"
                );
                assert_eq!(ctx.listed().len(), 2, "{tag}");
            }
        }
    }

    #[test]
    fn a_creation_killed_at_every_step_recovers_in_place() {
        kill_matrix(Publication::InPlace);
    }

    #[test]
    fn a_creation_killed_at_every_step_recovers_hidden() {
        kill_matrix(Publication::Hidden);
    }

    #[test]
    fn a_branch_creation_killed_midway_recovers_with_one_registration_and_one_branch() {
        for step in ["register", "stage", "fill", "move"] {
            let fx = Fx::new("s8-branch");
            let ctx = Fx::reopen(&fx.root);
            let mode = if step == "move" {
                Publication::Hidden
            } else {
                Publication::InPlace
            };
            killed(format!(
                "{};create;killed;{step};between;{};feat/one",
                ctx.root.display(),
                mode_word(mode)
            ));
            let b = ctx.backend_with(mode);
            let op = last_op(&ctx, &b);
            let r = b.recover_repo(&ctx.repo_id()).unwrap();
            assert_eq!(r.report.completed, vec![op], "{step}: {r:?}");
            assert_eq!(ctx.listed().len(), 2, "{step}");
            assert_eq!(
                ctx.g(&ctx.wt("killed"), &["rev-parse", "--abbrev-ref", "HEAD"]),
                "feat/one"
            );
            assert_eq!(
                ctx.g(&ctx.main, &["branch", "--list", "feat/one"])
                    .lines()
                    .count(),
                1
            );
            assert!(matches!(
                b.create(&ctx.branch("other", "feat/one"), &CreateOptions::default()),
                Err(crate::types::BackendError::BranchInUse { .. })
            ));
        }
    }

    /// The live failure of 2026-12-08: the process stopped after Git registered
    /// the worktree and before `register` was journaled `Done`. The journal's
    /// last word is `register intent`, and a registered, empty worktree is on
    /// disk. Recovery must finish it, not wait for a person.
    #[test]
    fn a_creation_killed_after_git_registered_but_before_register_was_done_is_finished() {
        for mode in [Publication::InPlace, Publication::Hidden] {
            for branch in [None, Some("feat/late")] {
                let tag = format!("{} {branch:?}", mode_word(mode));
                let fx = Fx::new("s8-registered");
                let ctx = Fx::reopen(&fx.root);
                let spec = format!(
                    "{};create;killed;registered;inside;{}{}",
                    ctx.root.display(),
                    mode_word(mode),
                    branch.map(|b| format!(";{b}")).unwrap_or_default()
                );
                killed(spec);
                let b = ctx.backend_with(mode);
                let op = last_op(&ctx, &b);
                assert_eq!(
                    last_entry(&ctx, &op),
                    ("register".to_owned(), JournalState::Intent),
                    "{tag}"
                );
                assert!(
                    ctx.listed().len() == 2,
                    "{tag}: Git registered the worktree: {:?}",
                    ctx.listed()
                );
                // `doctor` can see it without the service.
                let seen = unfinished_creations(&ctx.common_dir());
                assert_eq!(seen.len(), 1, "{tag}: {seen:?}");
                assert_eq!(seen[0].op_id, op, "{tag}");
                assert_eq!(seen[0].worktree, ctx.wt("killed"), "{tag}");

                // The next creation in this repository settles it first.
                let settled = b
                    .settle_unfinished(&ctx.repo_id())
                    .unwrap()
                    .expect("there was something to settle");
                assert_eq!(
                    settled.report.completed,
                    vec![op.clone()],
                    "{tag}: {settled:?}"
                );
                assert!(unfinished_creations(&ctx.common_dir()).is_empty(), "{tag}");
                assert_eq!(ctx.listed().len(), 2, "{tag}");
                assert_eq!(
                    ctx.g(&ctx.wt("killed"), &["status", "--porcelain"]),
                    "",
                    "{tag}"
                );
                assert_eq!(
                    fs::read(ctx.wt("killed").join("README")).unwrap(),
                    b"readme\n",
                    "{tag}"
                );
                // Plain Git agrees the registration is sound.
                ctx.g(&ctx.main, &["worktree", "list", "--porcelain"]);
                ctx.g(&ctx.main, &["fsck", "--no-dangling"]);
                // Nothing left to settle: a second call is one directory read.
                assert!(
                    b.settle_unfinished(&ctx.repo_id()).unwrap().is_none(),
                    "{tag}"
                );
            }
        }
    }

    #[test]
    fn a_creation_that_is_still_running_is_not_unfinished() {
        let fx = Fx::new("s8-running");
        let ctx = Fx::reopen(&fx.root);
        let b = ctx.backend_with(Publication::InPlace);
        let common = ctx.common_dir();
        let seen = std::sync::Mutex::new(None);
        let seen = std::sync::Arc::new(seen);
        let (c2, s2) = (common.clone(), seen.clone());
        b.set_step_hook(Box::new(move |step| {
            if step == "stage" {
                *s2.lock().unwrap() = Some(unfinished_creations(&c2));
            }
        }));
        let _ = b
            .create(&ctx.detached("alive"), &CreateOptions::default())
            .unwrap();
        assert_eq!(*seen.lock().unwrap(), Some(Vec::new()));
        assert!(unfinished_creations(&common).is_empty());
    }

    // -----------------------------------------------------------------------
    // Creation: nothing a person wrote is lost, nothing is deleted unproven
    // -----------------------------------------------------------------------

    fn save_atomically(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let tmp = path.with_extension("editor-tmp");
        fs::write(&tmp, bytes).unwrap();
        fs::rename(&tmp, path).unwrap();
    }

    fn reported(r: &Recovered, op: &OpId) -> Reason {
        match r.handled.iter().find(|h| h.op_id == *op).map(|h| &h.action) {
            Some(Action::Reported(reason)) => reason.clone(),
            other => panic!("expected Reported for {op}, got {other:?} in {r:?}"),
        }
    }

    /// What a person does when Git refuses with "Unable to create
    /// '.../index.lock': File exists": removes the lock, as Git's message says.
    /// The creation's guard (#629) is then gone and recovery treats the
    /// worktree as one someone works in.
    fn remove_index_lock_as_git_says(path: &Path) {
        let admin = git_dir_of(path).unwrap();
        fs::remove_file(admin.join("index.lock")).unwrap();
    }

    #[test]
    fn an_edit_saved_before_recovery_is_kept_and_reported_until_the_owner_resolves_it() {
        let fx = Fx::new("s8-edit");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "stage", "between", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        let path = ctx.wt("killed");
        let edit = b"my edit, saved by an editor\n";
        save_atomically(&path.join(B), edit);
        let journal_before = ctx.journal_lines();

        for _ in 0..2 {
            let r = b.recover_repo(&ctx.repo_id()).unwrap();
            assert_eq!(r.report.needs_attention, vec![op.clone()], "{r:?}");
            assert_eq!(reported(&r, &op), Reason::Preserved(vec![PathBuf::from(B)]));
            assert_eq!(
                fs::read(path.join(B)).unwrap(),
                edit,
                "edit kept byte for byte"
            );
            assert_eq!(ctx.journal_lines(), journal_before, "no entry guessed");
            assert_eq!(ctx.records(), vec![op.to_string()], "record kept");
            assert_eq!(
                b.inspect(&ctx.view("killed")).unwrap().coverage,
                Coverage::Pending {
                    reason: PendingReason::OperationInProgress
                }
            );
        }
        // The owner resolves it by restoring the file with plain Git. The index
        // is still locked by the unfinished creation (#629), so `git checkout`
        // is refused; the committed bytes come from `git show`.
        let committed = Command::new("/usr/bin/git")
            .current_dir(&path)
            .env_clear()
            .env("HOME", &ctx.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args(["show", &format!("HEAD:{B}")])
            .output()
            .unwrap();
        assert!(committed.status.success());
        save_atomically(&path.join(B), &committed.stdout);
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        assert_eq!(r.report.completed, vec![op.clone()], "{r:?}");
        assert_plain_git(&ctx, &path);
        no_scaffolding(&ctx);
    }

    #[test]
    fn a_staged_change_saved_before_recovery_is_never_reset() {
        let fx = Fx::new("s8-staged");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "stage", "between", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        let path = ctx.wt("killed");
        fs::write(path.join("new.txt"), b"staged by a client\n").unwrap();
        remove_index_lock_as_git_says(&path);
        ctx.g(&path, &["add", "new.txt"]);
        let admin = fs::read_to_string(path.join(".git")).unwrap();
        let admin = PathBuf::from(admin.trim().strip_prefix("gitdir: ").unwrap());
        let index = fs::read(admin.join("index")).unwrap();
        for _ in 0..2 {
            let r = b.recover_repo(&ctx.repo_id()).unwrap();
            assert_eq!(reported(&r, &op), Reason::StagedChange, "{r:?}");
            assert_eq!(
                fs::read(admin.join("index")).unwrap(),
                index,
                "index untouched"
            );
            assert_eq!(
                fs::read(path.join("new.txt")).unwrap(),
                b"staged by a client\n"
            );
        }
    }

    #[test]
    fn an_edit_made_after_the_tree_was_complete_is_kept_and_the_creation_finishes() {
        let fx = Fx::new("s8-late-edit");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "refresh", "inside", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        let path = ctx.wt("killed");
        fs::write(path.join(B), b"edited after fill\n").unwrap();
        remove_index_lock_as_git_says(&path);
        ctx.g(&path, &["add", B]);
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        assert_eq!(r.report.completed, vec![op], "{r:?}");
        assert_eq!(fs::read(path.join(B)).unwrap(), b"edited after fill\n");
        assert_eq!(
            ctx.g(&path, &["status", "--porcelain=v1"]),
            format!("M  {B}")
        );
        assert_eq!(
            b.inspect(&ctx.view("killed")).unwrap().coverage,
            Coverage::Managed
        );
    }

    #[test]
    fn a_half_written_file_is_never_overwritten_or_guessed_complete() {
        let fx = Fx::new("s8-torn");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "fill", "inside", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        let path = ctx.wt("killed");
        let whole = fs::read(ctx.main.join(A)).unwrap();
        let torn = &whole[..100];
        fs::create_dir_all(path.join("src")).unwrap();
        fs::write(path.join(A), torn).unwrap();
        for _ in 0..2 {
            let r = b.recover_repo(&ctx.repo_id()).unwrap();
            assert_eq!(reported(&r, &op), Reason::Preserved(vec![PathBuf::from(A)]));
            assert_eq!(fs::read(path.join(A)).unwrap(), torn);
        }
    }

    #[test]
    fn a_stale_index_lock_is_reported_not_removed() {
        let fx = Fx::new("s8-lock");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "stage", "between", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        let lock = ctx.common_dir().join("worktrees/killed/index.lock");
        fs::write(&lock, b"someone's lock").unwrap();
        for _ in 0..2 {
            let r = b.recover_repo(&ctx.repo_id()).unwrap();
            assert_eq!(reported(&r, &op), Reason::IndexLocked);
            assert_eq!(fs::read(&lock).unwrap(), b"someone's lock");
        }
    }

    /// The tree an unfinished creation is building: the hidden one, or the final name.
    fn building(ctx: &Fx, name: &str, mode: Publication) -> PathBuf {
        match mode {
            Publication::Hidden => ctx.hidden_tree(name).expect("hidden tree"),
            Publication::InPlace => ctx.wt(name),
        }
    }

    /// #629: a creation whose process was killed (SIGKILL: nothing of its own
    /// runs) leaves a worktree guarded the way plain Git leaves its own: locked
    /// `initializing`, index locked, so no commit can record a tree with every
    /// file deleted. `doctor` lists it; the next settle finishes it and the
    /// guard is gone.
    #[test]
    fn a_killed_creation_refuses_commits_until_recovery_finishes_it() {
        for mode in [Publication::InPlace, Publication::Hidden] {
            for step in ["register", "stage", "fill", "refresh"] {
                let tag = format!("{} {step}", mode_word(mode));
                let fx = Fx::new("s8-guard");
                let ctx = Fx::reopen(&fx.root);
                killed(format!(
                    "{};create;killed;{step};between;{};feat/guard",
                    ctx.root.display(),
                    mode_word(mode)
                ));
                let b = ctx.backend_with(mode);
                let op = last_op(&ctx, &b);
                let tree = building(&ctx, "killed", mode);
                crate::clone::backend::tests::assert_guarded(&fx, &tree, &tag);
                let seen = unfinished_creations(&ctx.common_dir());
                assert_eq!(seen.len(), 1, "{tag}: doctor lists it: {seen:?}");
                assert_eq!(seen[0].op_id, op, "{tag}");

                let r = b.settle_unfinished(&ctx.repo_id()).unwrap().unwrap();
                assert_eq!(r.report.completed, vec![op.clone()], "{tag}: {r:?}");
                let path = ctx.wt("killed");
                let admin = git_dir_of(&path).unwrap();
                assert!(!admin.join("locked").exists(), "{tag}: still locked");
                assert!(!admin.join("index.lock").exists(), "{tag}: index locked");
                let private: Vec<_> = fs::read_dir(&admin)
                    .unwrap()
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| n.starts_with("index."))
                    .collect();
                assert!(private.is_empty(), "{tag}: {private:?}");
                assert_plain_git(&ctx, &path);
                assert!(unfinished_creations(&ctx.common_dir()).is_empty(), "{tag}");
                // The finished worktree takes commits like any other.
                ctx.g(&path, &["commit", "-q", "--allow-empty", "-m", "works"]);
            }
        }
    }

    /// Takes the guard away as Git's own message suggests and commits: the
    /// commit records a tree with every file deleted, as in issue #629.
    fn commit_over_the_guard(ctx: &Fx, tree: &Path) {
        let admin = git_dir_of(tree).unwrap();
        fs::remove_file(admin.join("index.lock")).unwrap();
        ctx.g(tree, &["commit", "-q", "-m", "oops-all-deleted"]);
    }

    /// #629, part 3: a commit made in an unfinished worktree (its branch moved
    /// since registration) is never finished over and never closed as done.
    /// It is reported, stays listed for `doctor`, and nothing is changed.
    #[test]
    fn a_branch_that_moved_since_registration_is_reported_and_never_finished() {
        for legacy_record in [false, true] {
            let tag = format!("legacy record {legacy_record}");
            let fx = Fx::new("s8-moved");
            let ctx = Fx::reopen(&fx.root);
            killed(format!(
                "{};create;killed;stage;between;in-place;feat/moved",
                ctx.root.display()
            ));
            let b = ctx.backend_with(Publication::InPlace);
            let op = last_op(&ctx, &b);
            let path = ctx.wt("killed");
            if legacy_record {
                // A record an older build wrote names no commit: the worktree's
                // own `ORIG_HEAD` (registration's soft reset) is the witness.
                let file = ctx.common_dir().join("tadpole/ops").join(op.as_str());
                let bytes = fs::read(&file).unwrap();
                let key = b"commit\0";
                let at = bytes
                    .windows(key.len())
                    .position(|w| w == key)
                    .expect("record names the commit");
                let end = at + key.len() + ctx.commit.as_str().len() + 1;
                let mut old = bytes[..at].to_vec();
                old.extend_from_slice(&bytes[end..]);
                fs::write(&file, old).unwrap();
            }
            commit_over_the_guard(&ctx, &path);
            let moved = ctx.g(&ctx.main, &["rev-parse", "feat/moved"]);
            assert_ne!(moved, ctx.commit.as_str(), "{tag}");
            assert_eq!(ctx.g(&ctx.main, &["ls-tree", "-r", "feat/moved"]), "");
            let admin = git_dir_of(&path).unwrap();
            let index_before = fs::read(admin.join("index")).ok();
            for _ in 0..2 {
                let r = b.settle_unfinished(&ctx.repo_id()).unwrap().unwrap();
                assert_eq!(reported(&r, &op), Reason::HeadMoved, "{tag}");
                assert!(r.report.completed.is_empty(), "{tag}: {r:?}");
                assert!(r.report.needs_attention.contains(&op), "{tag}");
                let seen = unfinished_creations(&ctx.common_dir());
                assert_eq!(seen.len(), 1, "{tag}: doctor still lists it");
                assert!(!marked_by(&ctx.common_dir(), &op), "{tag}: never marked");
                assert_eq!(
                    ctx.g(&ctx.main, &["rev-parse", "feat/moved"]),
                    moved,
                    "{tag}: branch untouched"
                );
                assert_eq!(
                    fs::read(admin.join("index")).ok(),
                    index_before,
                    "{tag}: index untouched"
                );
                assert!(
                    fs::read_dir(&path)
                        .unwrap()
                        .flatten()
                        .all(|e| e.file_name() == ".git"),
                    "{tag}: nothing written over the user's commit"
                );
            }
        }
    }

    #[test]
    fn a_worktree_removed_outside_the_service_is_rolled_back_without_deleting_anything_else() {
        let fx = Fx::new("s8-removed");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "stage", "between", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        let path = ctx.wt("killed");
        fs::remove_dir_all(&path).unwrap();
        // Something else in the same parent stays.
        fs::write(ctx.root.join("wts/neighbour.txt"), b"keep").unwrap();
        for _ in 0..2 {
            let r = b.recover_repo(&ctx.repo_id()).unwrap();
            assert_eq!(r.report.rolled_back, vec![op.clone()], "{r:?}");
            assert_eq!(
                fs::read(ctx.root.join("wts/neighbour.txt")).unwrap(),
                b"keep"
            );
        }
        no_scaffolding(&ctx);
        // Git's own bookkeeping is Git's: prune, then the name is free again.
        ctx.g(&ctx.main, &["worktree", "prune"]);
        created(
            b.create(&ctx.detached("killed"), &CreateOptions::default())
                .unwrap(),
        );
    }

    #[test]
    fn a_repository_with_only_removal_journal_lines_recovers_as_nothing_to_do() {
        // The daemon creates `<common>/tadpole` for its removal journal (`removals.log`),
        // so the "no state directory" shortcut no longer applies to such a repository.
        // Recovery must still find nothing, change nothing and leave the file alone.
        let fx = Fx::new("s8-removals-only");
        let ctx = Fx::reopen(&fx.root);
        let b = ctx.backend_with(Publication::InPlace);
        let dir = state_dir(&ctx.common_dir());
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("removals.log");
        std::fs::write(
            &log,
            "op-1\tremove\tintent\nop-1\tremove\tdone\nop-2\tforce-remove\tintent\n",
        )
        .unwrap();
        // The path side record sits in the same directory (issue #423).
        let paths = dir.join("removals.paths");
        std::fs::write(&paths, "op-2\t/w/x\n").unwrap();
        let before = std::fs::read(&log).unwrap();
        let paths_before = std::fs::read(&paths).unwrap();
        for _ in 0..2 {
            let r = b.recover_repo(&ctx.repo_id()).unwrap();
            assert!(r.handled.is_empty(), "{r:?}");
            assert_eq!(r.report, RecoveryReport::default(), "{r:?}");
        }
        assert!(b.settle_unfinished(&ctx.repo_id()).unwrap().is_none());
        assert_eq!(
            std::fs::read(&log).unwrap(),
            before,
            "the removal journal is untouched"
        );
        assert_eq!(std::fs::read(&paths).unwrap(), paths_before);
        assert!(
            !dir.join("journal.log").exists(),
            "no creation journal appears"
        );
        assert_eq!(ctx.listed().len(), 1, "the repository is as it was");
    }

    #[test]
    fn git_worktree_remove_outside_the_service_leaves_nothing_to_recover() {
        // Review focus 4: removal by plain Git while a creation is unfinished.
        for mode in [Publication::InPlace, Publication::Hidden] {
            let fx = Fx::new("s8-git-remove");
            let ctx = Fx::reopen(&fx.root);
            kill_create(&ctx, "killed", "fill", "between", mode);
            let b = ctx.backend_with(mode);
            let op = last_op(&ctx, &b);
            let tree = match mode {
                Publication::InPlace => ctx.wt("killed"),
                Publication::Hidden => ctx.hidden_tree("killed").unwrap(),
            };
            // The unfinished worktree is locked `initializing` as plain Git's own
            // half-made one is (#629): Git asks for `-f -f` to remove it.
            ctx.g(
                &ctx.main,
                &["worktree", "remove", "-f", "-f", tree.to_str().unwrap()],
            );
            for _ in 0..2 {
                let r = b.recover_repo(&ctx.repo_id()).unwrap();
                assert_eq!(r.report.rolled_back, vec![op.clone()], "{mode:?}: {r:?}");
            }
            assert_eq!(ctx.listed().len(), 1, "{mode:?}");
            no_scaffolding(&ctx);
            created(
                b.create(&ctx.detached("killed"), &CreateOptions::default())
                    .unwrap(),
            );
        }
    }

    #[test]
    fn a_missing_parent_may_be_an_offline_volume_and_is_never_a_deletion_cue() {
        let fx = Fx::new("s8-offline");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "stage", "between", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        let wts = ctx.root.join("wts");
        let away = ctx.root.join("wts-away");
        fs::rename(&wts, &away).unwrap();
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        assert_eq!(
            r.handled,
            vec![Handled {
                op_id: op.clone(),
                action: Action::LeftPending(Pending::VolumeOffline)
            }]
        );
        assert_eq!(ctx.records(), vec![op.to_string()]);
        fs::rename(&away, &wts).unwrap();
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        assert_eq!(r.report.completed, vec![op]);
    }

    #[test]
    fn a_parent_on_another_volume_than_the_record_names_is_never_a_deletion_cue() {
        // #510: a mount point survives an unmount, so the parent folder existing
        // does not prove the volume is online. Simulated: the tree is away (its
        // volume unmounted) and the record names another device than the one the
        // parent's path now sits on.
        let fx = Fx::new("s8-mountpoint");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "stage", "between", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        let common = ctx.common_dir();
        let RecordState::Known(rec) =
            read_op_record(&state_dir(&common).join("ops").join(op.as_str()))
        else {
            panic!("record unreadable");
        };
        let here = volume_uuid(&ctx.root.join("wts")).expect("the fixture volume has a UUID");
        assert_eq!(
            rec.volume_uuid,
            Some(here),
            "creation notes the parent's volume"
        );
        let rewrite = |volume_uuid: Option<u128>| {
            let files: Vec<&Path> = rec.files.iter().map(PathBuf::as_path).collect();
            write_op_record(
                &common,
                &op,
                &rec.worktree,
                &rec.staging,
                &rec.kind,
                &files,
                Anchors {
                    volume_uuid,
                    commit: rec.commit.as_ref(),
                },
            )
            .unwrap();
        };
        let path = ctx.wt("killed");
        let away = ctx.root.join("killed-away");
        fs::rename(&path, &away).unwrap();
        // Another volume, and a record that never noted one (an older build):
        // neither can tell the volume is online.
        for volume in [Some(here ^ 1), None] {
            rewrite(volume);
            for _ in 0..2 {
                let r = b.recover_repo(&ctx.repo_id()).unwrap();
                assert_eq!(
                    r.handled,
                    vec![Handled {
                        op_id: op.clone(),
                        action: Action::LeftPending(Pending::VolumeOffline)
                    }],
                    "{volume:?}"
                );
                assert_eq!(
                    ctx.records(),
                    vec![op.to_string()],
                    "{volume:?}: record kept"
                );
                assert!(rec.staging.exists(), "{volume:?}: scaffolding kept");
            }
        }
        // The volume is back: the creation is finished from the disk.
        rewrite(Some(here));
        fs::rename(&away, &path).unwrap();
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        assert_eq!(r.report.completed, vec![op.clone()], "{r:?}");
        assert_eq!(
            b.inspect(&ctx.view("killed")).unwrap().coverage,
            Coverage::Managed
        );
        no_scaffolding(&ctx);
    }

    /// Rewrites the volume fields of `op`'s record as raw bytes, so a test can
    /// write what any build, old or new, could have left (#935).
    fn set_volume_fields(ctx: &Fx, op: &OpId, fields: &[(&str, String)]) {
        let path = state_dir(&ctx.common_dir()).join("ops").join(op.as_str());
        let bytes = fs::read(&path).unwrap();
        let parts: Vec<&[u8]> = bytes
            .strip_suffix(&[0])
            .unwrap()
            .split(|b| *b == 0)
            .collect();
        let mut out = Vec::new();
        let kept = parts
            .chunks(2)
            .filter(|p| p[0] != b"volume" && p[0] != b"volume_uuid")
            .map(|p| (p[0], p[1]));
        let added = fields.iter().map(|(k, v)| (k.as_bytes(), v.as_bytes()));
        for (k, v) in kept.chain(added) {
            out.extend_from_slice(k);
            out.push(0);
            out.extend_from_slice(v);
            out.push(0);
        }
        fs::write(path, out).unwrap();
    }

    /// Git's `locked` file and the operation's index guard are both in place.
    fn guards(ctx: &Fx, name: &str) -> (bool, bool) {
        let admin = ctx.common_dir().join("worktrees").join(name);
        (
            admin.join("locked").exists(),
            admin.join("index.lock").exists(),
        )
    }

    fn left_offline(op: &OpId) -> Vec<Handled> {
        vec![Handled {
            op_id: op.clone(),
            action: Action::LeftPending(Pending::VolumeOffline),
        }]
    }

    #[test]
    fn a_legacy_record_is_never_a_deletion_cue_even_when_its_device_number_matches() {
        // #935: macOS gives a device number to whatever mounts next, so a match
        // proves nothing. A record from an older build names only that number.
        let fx = Fx::new("s8-legacy-dev");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "stage", "between", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        let here = fs::metadata(ctx.root.join("wts")).unwrap().dev();
        set_volume_fields(&ctx, &op, &[("volume", here.to_string())]);
        fs::remove_dir_all(ctx.wt("killed")).unwrap();
        let before = (ctx.records(), ctx.journal_lines(), guards(&ctx, "killed"));
        assert_eq!(before.2, (true, true), "fixture holds both guards");
        let staging = fs::read_dir(ctx.root.join("wts")).unwrap().count();
        for _ in 0..2 {
            let r = b.recover_repo(&ctx.repo_id()).unwrap();
            assert_eq!(r.handled, left_offline(&op));
        }
        assert_eq!(
            (ctx.records(), ctx.journal_lines(), guards(&ctx, "killed")),
            before
        );
        assert_eq!(
            fs::read_dir(ctx.root.join("wts")).unwrap().count(),
            staging,
            "scaffolding kept"
        );
    }

    /// A disposable disk image attached at `mount`; ejected on drop.
    struct Image {
        /// Taken (and kept on disk) when ejection cannot be confirmed: deleting
        /// the backing file of an image that is still a device strands it.
        dir: Option<tempfile::TempDir>,
        file: PathBuf,
        mount: PathBuf,
        attached: bool,
    }

    impl Image {
        fn create(name: &str, mount: &Path) -> Image {
            use tadpole_conformance::physical;
            // Named for this process, so a later run sweeps what a killed one left.
            physical::sweep_orphaned_volumes();
            let dir = tempfile::Builder::new()
                .prefix(&physical::volume_dir_prefix(std::process::id()))
                .tempdir()
                .unwrap();
            let file = dir.path().join("vol.sparseimage");
            fs::create_dir_all(mount).unwrap();
            physical::create_and_attach_image(&file, mount, 32, name)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            Image {
                dir: Some(dir),
                file,
                mount: mount.to_path_buf(),
                attached: true,
            }
        }

        fn attach(&mut self, mount: &Path) {
            fs::create_dir_all(mount).unwrap();
            tadpole_conformance::physical::attach_image(&self.file, mount).unwrap();
            self.mount = mount.to_path_buf();
            self.attached = true;
        }

        fn detach(&mut self) -> Result<(), String> {
            tadpole_conformance::physical::detach_and_confirm(&self.mount, &self.file)?;
            self.attached = false;
            Ok(())
        }
    }

    impl Drop for Image {
        fn drop(&mut self) {
            if !self.attached {
                return;
            }
            if let Err(e) = self.detach() {
                if let Some(dir) = self.dir.take() {
                    eprintln!(
                        "could not eject {} ({e}); leaving {}",
                        self.mount.display(),
                        dir.path().display()
                    );
                    let _ = dir.keep();
                }
            }
        }
    }

    #[test]
    fn a_remounted_volume_is_known_by_its_uuid_not_its_device_number() {
        // #935, on two disposable images. The repository stays on the temp
        // volume; the worktrees' parent is the mount point, which stays behind
        // as an empty folder when the image is detached (#510).
        let fx = Fx::new("s8-remount");
        let ctx = Fx::reopen(&fx.root);
        let wts = ctx.root.join("wts");
        let parking = ctx.root.join("parking");
        let mut mine = Image::create("tp935mine", &wts);
        let source = ctx.wt("source").to_string_lossy().into_owned();
        ctx.g(
            &ctx.main,
            &["worktree", "add", "--detach", "-q", &source, "HEAD"],
        );
        kill_create(&ctx, "killed", "stage", "between", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        let dev = |p: &Path| fs::metadata(p).unwrap().dev();
        let first = dev(&wts);
        // Someone removed the unfinished tree, then the disk went away.
        fs::remove_dir_all(ctx.wt("killed")).unwrap();
        mine.detach().unwrap();
        let before = (ctx.records(), ctx.journal_lines(), guards(&ctx, "killed"));

        // Another disk takes the mount point, and with it (usually) the number.
        let mut other = Image::create("tp935other", &wts);
        eprintln!(
            "device: mine {first}, other at the same mount {}",
            dev(&wts)
        );
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        assert_eq!(r.handled, left_offline(&op), "another disk");
        assert_eq!(
            (ctx.records(), ctx.journal_lines(), guards(&ctx, "killed")),
            before
        );
        other.detach().unwrap();

        // Mine comes back while the other holds a device number.
        other.attach(&parking);
        mine.attach(&wts);
        eprintln!("device: mine {first} before, {} after", dev(&wts));
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        assert_eq!(r.report.rolled_back, vec![op], "{r:?}");
        assert!(ctx.records().is_empty());
        assert_eq!(guards(&ctx, "killed"), (false, false));
        assert!(
            ctx.common_dir().join("worktrees/killed").is_dir(),
            "registration left for Git"
        );
        assert!(ctx.wt("source").join(A).is_file(), "other work untouched");
    }

    #[test]
    fn a_changed_device_number_does_not_hide_a_removed_tree_on_the_recorded_volume() {
        // #935: what a remount looks like to a record that names both.
        let fx = Fx::new("s8-renumbered");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "stage", "between", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        let wts = ctx.root.join("wts");
        let other = fs::metadata(&wts).unwrap().dev().wrapping_add(1);
        let id = format!("{:032x}", volume_uuid(&wts).unwrap());
        set_volume_fields(
            &ctx,
            &op,
            &[("volume", other.to_string()), ("volume_uuid", id)],
        );
        fs::remove_dir_all(ctx.wt("killed")).unwrap();
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        assert_eq!(r.report.rolled_back, vec![op], "{r:?}");
        assert!(ctx.records().is_empty());
        assert_eq!(guards(&ctx, "killed"), (false, false));
        assert!(ctx.common_dir().join("worktrees/killed").is_dir());
    }

    #[test]
    fn a_tracked_file_named_tree_in_the_staging_does_not_block_a_removed_tree() {
        // #935 review: in place, staged files sit directly in the operation
        // directory, so this one is where a hidden build keeps its holder.
        let dir = tempfile::tempdir().unwrap();
        let fx = Fx::on(dir.path(), &[("tree", b"a file\n".to_vec())]);
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "stage", "between", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        let staged = ctx.root.join(format!("wts/.tadpole-stage-{op}/tree"));
        assert!(fs::symlink_metadata(&staged).unwrap().is_file());
        fs::remove_dir_all(ctx.wt("killed")).unwrap();
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        assert_eq!(r.report.rolled_back, vec![op], "{r:?}");
        assert!(ctx.records().is_empty());
        assert_eq!(guards(&ctx, "killed"), (false, false));
        assert!(ctx.common_dir().join("worktrees/killed").is_dir());
    }

    #[test]
    fn a_hidden_tree_that_cannot_be_looked_at_is_not_gone() {
        // #935 review: the volume matches, but "permission denied" is no proof
        // of absence. Guards, registration and record all stay.
        use std::os::unix::fs::PermissionsExt;
        // SAFETY: reads our own user id.
        if unsafe { libc::geteuid() } == 0 {
            return; // root can search anything
        }
        let fx = Fx::new("s8-unsearchable");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "stage", "between", Publication::Hidden);
        let b = ctx.backend_with(Publication::Hidden);
        let op = last_op(&ctx, &b);
        let tree = ctx.hidden_tree("killed").expect("a hidden tree");
        let holder = tree.parent().unwrap().to_path_buf();
        let mode = |m: u32| fs::set_permissions(&holder, fs::Permissions::from_mode(m)).unwrap();
        let before = (ctx.records(), ctx.journal_lines(), guards(&ctx, "killed"));
        assert_eq!(before.2, (true, true), "fixture holds both guards");
        mode(0o000);
        let r = b.recover_repo(&ctx.repo_id());
        mode(0o700);
        let r = r.unwrap();
        assert!(matches!(reported(&r, &op), Reason::Failed(_)), "{r:?}");
        assert_eq!(
            (ctx.records(), ctx.journal_lines(), guards(&ctx, "killed")),
            before
        );
        assert!(tree.exists(), "the tree is kept");
        // Readable again: the creation is finished from the disk.
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        assert_eq!(r.report.completed, vec![op], "{r:?}");
    }

    #[test]
    fn a_hidden_tree_whose_move_was_cut_in_half_is_repaired_and_finished() {
        let fx = Fx::new("s8-halfmove");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "move", "inside", Publication::Hidden);
        let b = ctx.backend_with(Publication::Hidden);
        let op = last_op(&ctx, &b);
        // `git worktree move` renames the directory first and fixes the links
        // after: stop between the two.
        let tree = ctx.hidden_tree("killed").unwrap();
        fs::rename(&tree, ctx.wt("killed")).unwrap();
        for _ in 0..2 {
            let r = b.recover_repo(&ctx.repo_id()).unwrap();
            assert_eq!(r.report.completed, vec![op.clone()], "{r:?}");
        }
        assert_eq!(ctx.listed().len(), 2);
        assert!(ctx
            .listed()
            .contains(&ctx.wt("killed").canonicalize().unwrap()));
        assert_plain_git(&ctx, &ctx.wt("killed"));
        no_scaffolding(&ctx);
    }

    #[test]
    fn a_name_taken_during_a_hidden_build_is_kept_and_the_finished_tree_waits() {
        let fx = Fx::new("s8-taken");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "move", "inside", Publication::Hidden);
        let b = ctx.backend_with(Publication::Hidden);
        let op = last_op(&ctx, &b);
        let final_path = ctx.wt("killed");
        fs::create_dir_all(&final_path).unwrap();
        fs::write(final_path.join("mine.txt"), b"someone else's").unwrap();
        let tree = ctx.hidden_tree("killed").unwrap();
        for _ in 0..2 {
            let r = b.recover_repo(&ctx.repo_id()).unwrap();
            assert_eq!(
                reported(&r, &op),
                Reason::Preserved(vec![final_path.clone()]),
                "{r:?}"
            );
            assert_eq!(
                fs::read(final_path.join("mine.txt")).unwrap(),
                b"someone else's"
            );
            assert!(tree.join(".git").exists(), "the finished tree is kept");
        }
        // The owner moves their directory away; recovery then publishes.
        fs::remove_dir_all(&final_path).unwrap();
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        assert_eq!(r.report.completed, vec![op]);
        assert_plain_git(&ctx, &final_path);
    }

    #[test]
    fn a_full_journal_during_recovery_is_an_error_and_the_retry_finishes() {
        let fx = Fx::new("s8-journal-full");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "fill", "between", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        // The next append (recovery closing the operation) hits a full volume.
        crate::clone::journal::seam::fail_append(0, 5);
        assert!(matches!(
            b.recover_repo(&ctx.repo_id()),
            Err(crate::types::BackendError::NoSpace)
        ));
        // The operation is still visible, never reported complete.
        assert_eq!(ctx.records(), vec![op.to_string()]);
        let j = b.journal(&ctx.repo_id()).unwrap();
        assert_eq!(b.recover(&j).unwrap().needs_attention, vec![op.clone()]);
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        assert_eq!(r.report.completed, vec![op]);
        assert_plain_git(&ctx, &ctx.wt("killed"));
        no_scaffolding(&ctx);
    }

    #[test]
    fn an_interrupted_creation_with_relative_worktree_paths_is_finished() {
        // #1056: Git 2.48's `worktree.useRelativePaths` writes `gitdir: ../..`.
        for step in ["register", "stage", "publish", "fill"] {
            let fx = Fx::new("s8-relative");
            let ctx = Fx::reopen(&fx.root);
            ctx.use_relative_paths();
            kill_create(&ctx, "killed", step, "between", Publication::InPlace);
            let b = ctx.backend_with(Publication::InPlace);
            let op = last_op(&ctx, &b);
            let r = b.recover_repo(&ctx.repo_id()).unwrap();
            assert_eq!(r.report.completed, vec![op], "{step}: {r:?}");
            assert_plain_git(&ctx, &ctx.wt("killed"));
            no_scaffolding(&ctx);
        }
    }

    #[test]
    fn two_recoveries_at_once_settle_the_operation_once() {
        let fx = Fx::new("s8-concurrent");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "stage", "between", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        let results: Vec<Recovered> = std::thread::scope(|s| {
            let hs: Vec<_> = (0..3)
                .map(|_| s.spawn(|| b.recover_repo(&ctx.repo_id()).unwrap()))
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let finished = results
            .iter()
            .filter(|r| {
                r.handled
                    == vec![Handled {
                        op_id: op.clone(),
                        action: Action::Finished,
                    }]
            })
            .count();
        assert_eq!(finished, 1, "{results:?}");
        for r in &results {
            assert_eq!(r.report.completed, vec![op.clone()]);
        }
        assert_eq!(ctx.listed().len(), 2);
        assert_plain_git(&ctx, &ctx.wt("killed"));
    }

    #[test]
    fn a_creation_that_died_after_its_finish_body_is_closed_from_the_journal() {
        let fx = Fx::new("s8-finish-open");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "finish", "between", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        // Cut the last line: the marker is written and the record removed, but
        // `finish` was never journaled `Done`.
        let journal = ctx.common_dir().join("tadpole/journal.log");
        let text = fs::read_to_string(&journal).unwrap();
        let cut = text.trim_end_matches('\n').rfind('\n').unwrap() + 1;
        fs::write(&journal, &text[..cut]).unwrap();
        assert_eq!(
            last_entry(&ctx, &op),
            ("finish".to_owned(), JournalState::Intent)
        );
        let j = b.journal(&ctx.repo_id()).unwrap();
        assert_eq!(b.recover(&j).unwrap().needs_attention, vec![op.clone()]);
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        assert_eq!(
            r.handled,
            vec![Handled {
                op_id: op.clone(),
                action: Action::Finished
            }]
        );
        assert_eq!(r.report.completed, vec![op.clone()]);
        assert_eq!(
            last_entry(&ctx, &op),
            ("finish".to_owned(), JournalState::Done)
        );
        assert!(b.recover_repo(&ctx.repo_id()).unwrap().handled.is_empty());
    }

    #[test]
    fn a_creation_with_no_record_and_no_marker_is_never_closed_as_finished() {
        // #511: the same journal as above, but nothing on disk proves the tree was
        // finished: the managed marker is missing. That is reported, not completed.
        let fx = Fx::new("s8-finish-nomarker");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "finish", "between", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        let journal = ctx.common_dir().join("tadpole/journal.log");
        let text = fs::read_to_string(&journal).unwrap();
        let cut = text.trim_end_matches('\n').rfind('\n').unwrap() + 1;
        fs::write(&journal, &text[..cut]).unwrap();
        let admin = git_dir_of(&ctx.wt("killed")).unwrap();
        fs::remove_file(admin.join(MARKER)).unwrap();
        let before = ctx.journal_lines();

        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        assert!(
            matches!(
                r.handled.as_slice(),
                [Handled { op_id, action: Action::Reported(Reason::Failed(_)) }] if *op_id == op
            ),
            "{r:?}"
        );
        assert!(r.report.completed.is_empty(), "{r:?}");
        assert_eq!(r.report.needs_attention, vec![op.clone()], "{r:?}");
        assert_eq!(ctx.journal_lines(), before, "the journal is not closed");
        assert_eq!(
            last_entry(&ctx, &op),
            ("finish".to_owned(), JournalState::Intent)
        );
        assert!(
            existing_marker(&admin).is_none(),
            "nothing claims the tree is managed"
        );
    }

    #[test]
    fn a_creation_killed_inside_its_finish_body_is_finished_from_the_disk() {
        // #511: kill after the marker is written (`marked`) and after the journal
        // says `finish Done` (`closed`), both before the record goes. The record
        // is still there, so recovery proves the tree from the disk.
        // With `commit_first`, the finished worktree is used (a commit is made in
        // it) before anything settles the record: that is the user's commit, not
        // a moved start (#629), and the creation is still closed as finished.
        for mode in [Publication::InPlace, Publication::Hidden] {
            for (point, commit_first) in [
                ("marked", false),
                ("closed", false),
                ("marked", true),
                ("closed", true),
            ] {
                let tag = format!("{} {point} commit {commit_first}", mode_word(mode));
                let fx = Fx::new("s8-finish-body");
                let ctx = Fx::reopen(&fx.root);
                kill_create(&ctx, "killed", point, "point", mode);
                let b = ctx.backend_with(mode);
                let op = last_op(&ctx, &b);
                assert_eq!(ctx.records(), vec![op.to_string()], "{tag}: record kept");
                let admin = git_dir_of(&ctx.wt("killed")).unwrap();
                assert!(existing_marker(&admin).is_some(), "{tag}: marker written");
                let path = ctx.wt("killed");
                let users = commit_first.then(|| {
                    fs::write(path.join("work.txt"), b"the user's work\n").unwrap();
                    ctx.g(&path, &["add", "work.txt"]);
                    ctx.g(&path, &["commit", "-q", "-m", "work"]);
                    ctx.g(&path, &["rev-parse", "HEAD"])
                });
                let want = if point == "marked" {
                    JournalState::Intent
                } else {
                    JournalState::Done
                };
                assert_eq!(last_entry(&ctx, &op), ("finish".to_owned(), want), "{tag}");

                let r = b.recover_repo(&ctx.repo_id()).unwrap();
                assert_eq!(
                    r.handled,
                    vec![Handled {
                        op_id: op.clone(),
                        action: Action::Finished
                    }],
                    "{tag}"
                );
                assert_eq!(r.report.completed, vec![op.clone()], "{tag}");
                assert!(
                    b.recover_repo(&ctx.repo_id()).unwrap().handled.is_empty(),
                    "{tag}"
                );
                assert_eq!(
                    b.inspect(&ctx.view("killed")).unwrap().coverage,
                    Coverage::Managed,
                    "{tag}"
                );
                assert!(unfinished_creations(&ctx.common_dir()).is_empty(), "{tag}");
                match users {
                    None => assert_plain_git(&ctx, &path),
                    Some(head) => {
                        assert_eq!(ctx.g(&path, &["rev-parse", "HEAD"]), head, "{tag}");
                        assert_eq!(ctx.g(&path, &["status", "--porcelain"]), "", "{tag}");
                        assert_eq!(
                            fs::read(path.join("work.txt")).unwrap(),
                            b"the user's work\n",
                            "{tag}"
                        );
                    }
                }
                no_scaffolding(&ctx);
            }
        }
    }

    // -----------------------------------------------------------------------
    // Who owns an operation
    // -----------------------------------------------------------------------

    fn now_nanos() -> u128 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    }

    fn fake_op(ctx: &Fx, id: &str) -> OpId {
        let op = OpId::new(id);
        let common = ctx.common_dir();
        crate::clone::journal::ensure_state_dirs(&common).unwrap();
        let wt = ctx.wt("never");
        let stage = ctx.root.join("wts").join(format!(".tadpole-stage-{id}"));
        write_op_record(
            &common,
            &op,
            &wt,
            &stage,
            "create",
            &[Path::new("README")],
            Anchors::default(),
        )
        .unwrap();
        FileJournal::at(state_dir(&common).join("journal.log"))
            .append(&op, "register", JournalState::Intent)
            .unwrap();
        op
    }

    #[test]
    fn an_operation_whose_owner_is_still_running_is_left_alone() {
        let fx = Fx::new("s8-alive");
        let ctx = Fx::reopen(&fx.root);
        let sleeper = crate::test_child::TestChild::spawn(Command::new("/bin/sleep").arg("60"));
        // The process started before the operation did: it may be the owner.
        let op = fake_op(&ctx, &format!("{:x}-{:x}-0", sleeper.id(), now_nanos()));
        let b = ctx.backend_with(Publication::InPlace);
        let before = (ctx.journal_lines(), ctx.records());
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        drop(sleeper);
        assert_eq!(
            r.handled,
            vec![Handled {
                op_id: op.clone(),
                action: Action::LeftPending(Pending::OwnerRunning)
            }]
        );
        assert_eq!(r.report.needs_attention, vec![op]);
        assert_eq!(
            (ctx.journal_lines(), ctx.records()),
            before,
            "nothing touched"
        );
    }

    #[test]
    fn a_recycled_process_id_is_not_an_owner() {
        let fx = Fx::new("s8-recycled");
        let ctx = Fx::reopen(&fx.root);
        let sleeper = crate::test_child::TestChild::spawn(Command::new("/bin/sleep").arg("60"));
        // The operation is older than the process that now holds its id.
        let op = fake_op(&ctx, &format!("{:x}-1-0", sleeper.id()));
        assert_eq!(owner_of(&op), Owner::Dead);
        let b = ctx.backend_with(Publication::InPlace);
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        drop(sleeper);
        assert_eq!(r.report.rolled_back, vec![op], "{r:?}");
    }

    /// #512 F11: a `.tmp-<op>` record whose writer died between writing it and renaming it
    /// into place never became a record. The check before every creation does not take it
    /// for unfinished work, and recovery removes a dead owner's. A live owner's stays.
    #[test]
    fn a_leftover_temporary_record_is_not_unfinished_work_and_a_dead_owners_goes() {
        let fx = Fx::new("s8-tmp-record");
        let ctx = Fx::reopen(&fx.root);
        let common = ctx.common_dir();
        crate::clone::journal::ensure_state_dirs(&common).unwrap();
        let ops = state_dir(&common).join("ops");
        let sleeper = crate::test_child::TestChild::spawn(Command::new("/bin/sleep").arg("60"));
        // This process, not in the operation: dead. The sleeper started before: alive.
        let dead = ops.join(format!(".tmp-{:x}-{:x}-0", std::process::id(), now_nanos()));
        let live = ops.join(format!(".tmp-{:x}-{:x}-0", sleeper.id(), now_nanos()));
        fs::write(&dead, b"worktree\0").unwrap();
        fs::write(&live, b"worktree\0").unwrap();
        let b = ctx.backend_with(Publication::InPlace);
        let settled = b.settle_unfinished(&ctx.repo_id());
        let r = b.recover_repo(&ctx.repo_id());
        let live_kept = live.exists();
        drop(sleeper);
        assert!(matches!(settled, Ok(None)), "{settled:?}");
        let r = r.unwrap();
        assert!(r.handled.is_empty(), "{r:?}");
        assert!(!dead.exists(), "a dead owner's temporary record goes");
        assert!(live_kept, "a live owner's is left alone");
    }

    /// #573 R07: a folder at the name a dead creation was building toward, that Git does not
    /// list, is someone else's: reported as `Unregistered`, and the folder, the record and
    /// the scaffolding are left as they are (never rolled back).
    #[test]
    fn a_folder_git_does_not_list_at_our_name_is_reported_and_nothing_is_touched() {
        let fx = Fx::new("s8-unregistered");
        let ctx = Fx::reopen(&fx.root);
        // This process, not in the operation: a dead owner.
        let op = fake_op(&ctx, &format!("{:x}-1-0", std::process::id()));
        let theirs = ctx.wt("never");
        fs::create_dir_all(&theirs).unwrap();
        fs::write(theirs.join("notes.txt"), "theirs").unwrap();
        let before = (ctx.journal_lines(), ctx.records());
        let r = ctx
            .backend_with(Publication::InPlace)
            .recover_repo(&ctx.repo_id())
            .unwrap();
        assert_eq!(
            r.handled,
            vec![Handled {
                op_id: op.clone(),
                action: Action::Reported(Reason::Unregistered)
            }]
        );
        assert_eq!(r.report.needs_attention, vec![op], "{r:?}");
        assert_eq!(
            fs::read_to_string(theirs.join("notes.txt")).unwrap(),
            "theirs"
        );
        assert_eq!(
            (ctx.journal_lines(), ctx.records()),
            before,
            "nothing settled"
        );
    }

    /// #512 F10: when whether the hidden tree is there cannot be read, it may be: only the
    /// staging area goes, never the operation directory that may hold the tree.
    #[test]
    fn scaffolding_whose_tree_cannot_be_looked_at_keeps_the_tree() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let op_dir = dir.path().join(".tadpole-stage-x");
        let holder = op_dir.join("tree");
        fs::create_dir_all(holder.join("wt")).unwrap();
        fs::create_dir_all(op_dir.join("stage/sub")).unwrap();
        fs::write(holder.join("wt/kept.txt"), b"user work").unwrap();
        fs::set_permissions(&holder, fs::Permissions::from_mode(0o000)).unwrap();
        let result = drop_scaffolding(&op_dir, &holder.join("wt"));
        fs::set_permissions(&holder, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(fs::read(holder.join("wt/kept.txt")).unwrap(), b"user work");
        assert!(
            !op_dir.join("stage").exists(),
            "the staging area still goes"
        );
        // A tree that is really absent still lets the whole directory go.
        fs::remove_dir_all(&holder).unwrap();
        drop_scaffolding(&op_dir, &holder.join("wt")).unwrap();
        assert!(!op_dir.exists());
    }

    #[test]
    fn owners_are_told_apart() {
        let me = std::process::id();
        let mine = OpId::new(format!("{me:x}-1-0"));
        assert_eq!(
            owner_of(&mine),
            Owner::Dead,
            "this process is not running it"
        );
        {
            let _running = Active::enter(&mine);
            assert_eq!(owner_of(&mine), Owner::Alive);
        }
        assert_eq!(owner_of(&mine), Owner::Dead);
        let mut child = Command::new("/bin/sleep").arg("60").spawn().unwrap();
        let pid = child.id();
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(
            owner_of(&OpId::new(format!("{pid:x}-{:x}-0", now_nanos()))),
            Owner::Dead
        );
        assert_eq!(owner_of(&OpId::new("not-an-id")), Owner::Unknown);
        assert_eq!(owner_of(&OpId::new("")), Owner::Unknown);
    }

    #[test]
    fn an_operation_running_in_this_process_is_never_recovered_under_it() {
        let fx = Fx::new("s8-active");
        let ctx = Fx::reopen(&fx.root);
        let b = Arc::new(ctx.backend_with(Publication::InPlace));
        let (reached_tx, reached_rx) = std::sync::mpsc::channel::<()>();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let (reached_tx, go_rx) = (
            std::sync::Mutex::new(reached_tx),
            std::sync::Mutex::new(go_rx),
        );
        b.set_step_hook(Box::new(move |s| {
            if s == "fill" {
                reached_tx.lock().unwrap().send(()).unwrap();
                go_rx.lock().unwrap().recv().unwrap();
            }
        }));
        // Releases the creating thread however this test ends, so a failed
        // assertion cannot hang the scope.
        struct Release(std::sync::mpsc::Sender<()>);
        impl Drop for Release {
            fn drop(&mut self) {
                let _ = self.0.send(());
            }
        }
        std::thread::scope(|scope| {
            let creating =
                scope.spawn(|| b.create(&ctx.detached("busy"), &CreateOptions::default()));
            reached_rx.recv().unwrap();
            let release = Release(go_tx.clone());
            let before = (ctx.journal_lines(), ctx.records());
            let r = b.recover_repo(&ctx.repo_id()).unwrap();
            assert_eq!(r.handled.len(), 1, "{r:?}");
            assert_eq!(
                r.handled[0].action,
                Action::LeftPending(Pending::OwnerRunning)
            );
            assert_eq!((ctx.journal_lines(), ctx.records()), before);
            drop(release);
            created(creating.join().unwrap().unwrap());
        });
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        assert!(r.handled.is_empty(), "{r:?}");
        assert_plain_git(&ctx, &ctx.wt("busy"));
    }

    #[test]
    fn a_record_that_cannot_be_read_is_reported_and_kept() {
        let fx = Fx::new("s8-unknown");
        let ctx = Fx::reopen(&fx.root);
        let common = ctx.common_dir();
        crate::clone::journal::ensure_state_dirs(&common).unwrap();
        let id = format!("{:x}-1-0", std::process::id());
        let rec = state_dir(&common).join("ops").join(&id);
        fs::write(&rec, b"garbage").unwrap();
        let b = ctx.backend_with(Publication::InPlace);
        for _ in 0..2 {
            let r = b.recover_repo(&ctx.repo_id()).unwrap();
            assert_eq!(reported(&r, &OpId::new(&id)), Reason::UnreadableRecord);
            assert_eq!(r.report.needs_attention, vec![OpId::new(&id)]);
            assert_eq!(fs::read(&rec).unwrap(), b"garbage");
        }
    }

    #[test]
    fn a_repository_that_never_ran_an_operation_recovers_to_nothing() {
        let fx = Fx::new("s8-empty");
        let ctx = Fx::reopen(&fx.root);
        let r = ctx
            .backend_with(Publication::InPlace)
            .recover_repo(&ctx.repo_id())
            .unwrap();
        assert_eq!(r.report, RecoveryReport::default());
        assert!(r.handled.is_empty());
        assert!(
            !ctx.common_dir().join("tadpole").exists(),
            "nothing was created"
        );
    }

    #[test]
    fn a_damaged_journal_is_an_error_and_nothing_is_touched() {
        let fx = Fx::new("s8-damaged");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "stage", "between", Publication::InPlace);
        let journal = ctx.common_dir().join("tadpole/journal.log");
        let mut text = fs::read_to_string(&journal).unwrap();
        text = text.replacen('\n', "\ngarbage\n", 1);
        fs::write(&journal, &text).unwrap();
        let before = (
            ctx.records(),
            fs::read_dir(ctx.wt("killed")).unwrap().count(),
        );
        let b = ctx.backend_with(Publication::InPlace);
        assert!(matches!(
            b.recover_repo(&ctx.repo_id()),
            Err(crate::types::BackendError::Journal(_))
        ));
        assert_eq!(
            (
                ctx.records(),
                fs::read_dir(ctx.wt("killed")).unwrap().count()
            ),
            before
        );
    }

    // Ownership and readability proofs (#572)
    // -----------------------------------------------------------------------

    #[test]
    fn an_operation_of_another_users_live_process_is_left_alone() {
        // Process 1 always exists and belongs to root: `kill(1, 0)` answers EPERM
        // for a normal user. EPERM means "alive, somebody else's", never dead.
        let fx = Fx::new("s8-eperm");
        let ctx = Fx::reopen(&fx.root);
        let op = fake_op(&ctx, &format!("1-{:x}-0", now_nanos()));
        assert_eq!(owner_of(&op), Owner::Alive);
        let b = ctx.backend_with(Publication::InPlace);
        let before = (ctx.journal_lines(), ctx.records());
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        assert_eq!(
            r.handled,
            vec![Handled {
                op_id: op.clone(),
                action: Action::LeftPending(Pending::OwnerRunning)
            }]
        );
        assert_eq!(r.report.needs_attention, vec![op]);
        assert_eq!((ctx.journal_lines(), ctx.records()), before);
    }

    #[test]
    fn a_finish_never_preceded_by_a_finished_register_is_not_closed() {
        // The journal-only close (#511) needs `register` done. Here the finish
        // body ran and the marker is on disk, but the journal has no `register`
        // line at all: nothing proves the worktree was ever registered.
        let fx = Fx::new("s8-finish-noregister");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "finish", "between", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        let journal = ctx.common_dir().join("tadpole/journal.log");
        let text = fs::read_to_string(&journal).unwrap();
        let cut = text.trim_end_matches('\n').rfind('\n').unwrap() + 1;
        let register = format!("{op}\tregister\t");
        let kept: String = text[..cut]
            .lines()
            .filter(|l| !l.starts_with(&register))
            .map(|l| format!("{l}\n"))
            .collect();
        assert_ne!(kept, text[..cut], "the journal had register lines");
        fs::write(&journal, &kept).unwrap();
        assert_eq!(
            last_entry(&ctx, &op),
            ("finish".to_owned(), JournalState::Intent)
        );
        assert!(ctx.records().is_empty(), "the record is gone");
        let before = ctx.journal_lines();

        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        assert!(
            r.handled.iter().all(|h| h.op_id != op),
            "nothing is decided about it: {r:?}"
        );
        assert!(!r.report.completed.contains(&op), "{r:?}");
        assert_eq!(ctx.journal_lines(), before, "the journal is not closed");
    }

    /// Makes a directory unreadable until dropped.
    struct Unreadable(PathBuf);
    impl Unreadable {
        fn new(dir: PathBuf) -> Unreadable {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
            Unreadable(dir)
        }
    }
    impl Drop for Unreadable {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        }
    }

    #[test]
    fn an_unreadable_operation_records_folder_stops_recovery_and_hides_nothing() {
        // The same journal-only finish as above, with `register` done: recovery
        // would close it. With `ops/` unreadable it must not judge anything.
        let fx = Fx::new("s8-ops-unreadable");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "finish", "between", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        let journal = ctx.common_dir().join("tadpole/journal.log");
        let text = fs::read_to_string(&journal).unwrap();
        let cut = text.trim_end_matches('\n').rfind('\n').unwrap() + 1;
        fs::write(&journal, &text[..cut]).unwrap();
        // A record of a live operation stays in `ops/`, so the folder is not empty.
        let sleeper = crate::test_child::TestChild::spawn(Command::new("/bin/sleep").arg("60"));
        let live = fake_op(&ctx, &format!("{:x}-{:x}-0", sleeper.id(), now_nanos()));
        let before = ctx.journal_lines();
        let ops = ctx.common_dir().join("tadpole/ops");
        {
            let _guard = Unreadable::new(ops.clone());
            if fs::read_dir(&ops).is_ok() {
                // Running as root: permissions do not apply, nothing to test.
                drop(sleeper);
                return;
            }
            assert!(scan_op_records(&ctx.common_dir()).has_unknown());
            let j = FileJournal::at(journal.clone());
            assert!(
                matches!(j.entries(), Err(BackendError::Journal(_))),
                "an unreadable folder is not an empty one"
            );
            assert!(matches!(
                b.recover_repo(&ctx.repo_id()),
                Err(BackendError::Journal(_))
            ));
            assert_eq!(ctx.journal_lines(), before, "nothing was closed");
        }
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        drop(sleeper);
        assert!(r.report.completed.contains(&op), "{r:?}");
        assert!(r.report.needs_attention.contains(&live), "{r:?}");
    }

    #[test]
    fn an_index_staged_while_recovery_builds_its_own_is_kept() {
        // Someone stages between recovery's "no index yet" check and its
        // exclusive link: their index wins and recovery stops.
        let fx = Fx::new("s8-index-race");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "stage", "between", Publication::InPlace);
        let op = last_op(&ctx, &ctx.backend_with(Publication::InPlace));
        let admin = git_dir_of(&ctx.wt("killed")).unwrap();
        assert!(!admin.join("index").exists(), "no index before recovery");
        // A Git that, right after recovery's `read-tree` into its private
        // index, does what a client's `git add` would: a real index, with one
        // more staged file, at the real name.
        let wrapper = ctx.root.join("git-then-stage");
        fs::write(
            &wrapper,
            "#!/bin/sh\n/usr/bin/git \"$@\"\nrc=$?\n\
             case \"$GIT_INDEX_FILE\" in *index.tadpole-*)\n\
             d=\"${GIT_INDEX_FILE%/*}\"\n\
             blob=$(printf 'theirs\\n' | /usr/bin/git hash-object -w --stdin)\n\
             cp \"$GIT_INDEX_FILE\" \"$d/index.theirs\"\n\
             GIT_INDEX_FILE=\"$d/index.theirs\" /usr/bin/git update-index --add \
             --cacheinfo \"100644,$blob,staged.txt\"\n\
             mv \"$d/index.theirs\" \"$d/index\";;\nesac\nexit $rc\n",
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let git = ctx.git().program(&wrapper);
        let b = CloneBackend::new(Arc::new(PathRepoResolver::with_git(git.clone())))
            .with_git(git)
            .with_publication(Publication::InPlace);
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        assert_eq!(reported(&r, &op), Reason::StagedChange, "{r:?}");
        let staged = ctx.g(
            &ctx.wt("killed"),
            &["ls-files", "--stage", "--", "staged.txt"],
        );
        assert!(staged.contains("staged.txt"), "their index is kept");
        assert_eq!(ctx.records(), vec![op.to_string()], "record kept");
    }

    // -----------------------------------------------------------------------
    // A leftover re-share record (the lane is retired): reported, never settled
    // -----------------------------------------------------------------------

    struct Batch {
        fx: Fx,
        ctx: Fx,
    }

    /// A repository with one view and no operation running.
    fn batch(label: &str) -> Batch {
        let fx = Fx::new(label);
        let ctx = Fx::reopen(&fx.root);
        let b = ctx.backend_with(Publication::InPlace);
        created(
            b.create(&ctx.detached("v"), &CreateOptions::default())
                .unwrap(),
        );
        Batch { fx, ctx }
    }

    impl Batch {
        fn swap_dir(&self, op: &OpId) -> PathBuf {
            self.ctx.common_dir().join("tadpole/swap").join(op.as_str())
        }

        /// A `reshare` record of a dead process, as an old build would have left it.
        fn leftover(&self, serial: u32, files: &[&str]) -> OpId {
            let op = OpId::new(format!("{:x}-{serial}-1", std::process::id()));
            let wt = self.ctx.wt("v");
            let rels: Vec<&Path> = files.iter().map(Path::new).collect();
            write_op_record(
                &self.ctx.common_dir(),
                &op,
                &wt,
                &wt,
                "reshare",
                &rels,
                Anchors::default(),
            )
            .unwrap();
            op
        }
    }

    #[test]
    fn a_leftover_reshare_record_with_kept_copies_is_reported_and_nothing_is_deleted() {
        let s = batch("s8-reshare-kept");
        let (kept_a, kept_b) = (
            b"kept original of a".to_vec(),
            b"kept original of b".to_vec(),
        );
        let op = s.leftover(1, &[A, B]);
        let swap = s.swap_dir(&op);
        fs::create_dir_all(swap.join("1.d")).unwrap();
        fs::write(swap.join("0"), &kept_a).unwrap();
        fs::write(swap.join("1"), &kept_b).unwrap();
        fs::write(swap.join("1.d/half-made"), b"half made").unwrap();
        let on_disk = fs::read(s.ctx.wt("v").join(A)).unwrap();
        let b = s.ctx.backend_with(Publication::InPlace);
        for round in 0..2 {
            let r = b.recover_repo(&s.ctx.repo_id()).unwrap();
            assert_eq!(
                reported(&r, &op),
                Reason::BothCopies(vec![
                    PathBuf::from(A),
                    PathBuf::from(B),
                    PathBuf::from("swap/1.d")
                ]),
                "round {round}"
            );
            assert!(r.report.needs_attention.contains(&op), "{r:?}");
            assert_eq!(fs::read(swap.join("0")).unwrap(), kept_a);
            assert_eq!(fs::read(swap.join("1")).unwrap(), kept_b);
            assert_eq!(fs::read(swap.join("1.d/half-made")).unwrap(), b"half made");
            assert_eq!(fs::read(s.ctx.wt("v").join(A)).unwrap(), on_disk);
            assert_eq!(
                s.ctx.records().len(),
                1,
                "the record stays until a person settles it"
            );
        }
    }

    #[test]
    fn a_tampered_record_cannot_reach_outside_the_worktree() {
        let s = batch("s8-reshare-escape");
        let victim = s.ctx.root.join("victim.txt");
        fs::write(&victim, b"not yours").unwrap();
        let common = s.ctx.common_dir();
        let id = format!("{:x}-1-1", std::process::id());
        let op = OpId::new(&id);
        let wt = s.ctx.wt("v");
        write_op_record(
            &common,
            &op,
            &wt,
            &wt,
            "reshare",
            &[Path::new("../../victim.txt")],
            Anchors::default(),
        )
        .unwrap();
        let swap = s.swap_dir(&op);
        fs::create_dir_all(&swap).unwrap();
        fs::write(swap.join("0"), b"not yours").unwrap();
        let r = s
            .ctx
            .backend_with(Publication::InPlace)
            .recover_repo(&s.ctx.repo_id())
            .unwrap();
        assert_eq!(reported(&r, &op), Reason::UnreadableRecord);
        assert_eq!(fs::read(&victim).unwrap(), b"not yours");
        assert_eq!(fs::read(swap.join("0")).unwrap(), b"not yours");
    }

    /// A dead owner's `create` record whose staging folder is not the one
    /// creation makes: recovery reports it and deletes nothing (#571).
    fn a_create_record_naming(ctx: &Fx, serial: u32, staging: impl Fn(&OpId) -> PathBuf) {
        let common = ctx.common_dir();
        crate::clone::journal::ensure_state_dirs(&common).unwrap();
        // This process, not running it: a dead owner.
        let op = OpId::new(format!("{:x}-{serial}-2", std::process::id()));
        assert_eq!(owner_of(&op), Owner::Dead);
        let stage = staging(&op);
        fs::create_dir_all(&stage).unwrap();
        fs::write(stage.join("work.txt"), b"someone's work").unwrap();
        write_op_record(
            &common,
            &op,
            &ctx.wt("never"),
            &stage,
            "create",
            &[Path::new("README")],
            Anchors::default(),
        )
        .unwrap();
        let r = ctx
            .backend_with(Publication::InPlace)
            .recover_repo(&ctx.repo_id())
            .unwrap();
        assert_eq!(reported(&r, &op), Reason::UnreadableRecord, "{r:?}");
        assert!(r.report.needs_attention.contains(&op), "{r:?}");
        assert_eq!(
            fs::read(stage.join("work.txt")).unwrap(),
            b"someone's work",
            "{} was deleted",
            stage.display()
        );
    }

    #[test]
    fn a_create_record_whose_staging_folder_has_another_name_deletes_nothing() {
        let fx = Fx::new("s8-stage-name");
        let ctx = Fx::reopen(&fx.root);
        // Beside the final path, but not named for the operation.
        a_create_record_naming(&ctx, 1, |_| ctx.wt("someone-elses-work"));
    }

    #[test]
    fn a_create_record_whose_staging_folder_is_elsewhere_deletes_nothing() {
        let fx = Fx::new("s8-stage-place");
        let ctx = Fx::reopen(&fx.root);
        // Named for the operation, but not beside the final path.
        a_create_record_naming(&ctx, 2, |op| {
            ctx.root
                .join("elsewhere")
                .join(format!(".tadpole-stage-{op}"))
        });
    }

    #[test]
    fn a_swap_directory_without_a_record_follows_the_owner_rule() {
        let fx = Fx::new("s8-orphan-swap");
        let ctx = Fx::reopen(&fx.root);
        let common = ctx.common_dir();
        crate::clone::journal::ensure_state_dirs(&common).unwrap();
        let swap = state_dir(&common).join("swap");
        let me = std::process::id();
        let running = OpId::new(format!("{me:x}-5-0"));
        let dead = OpId::new(format!("{me:x}-6-0"));
        let dead_full = OpId::new(format!("{me:x}-7-0"));
        for op in [&running, &dead, &dead_full] {
            fs::create_dir_all(swap.join(op.as_str())).unwrap();
        }
        fs::create_dir_all(swap.join("not-an-op-id")).unwrap();
        fs::write(swap.join(dead_full.as_str()).join("0"), b"kept original").unwrap();
        fs::write(swap.join("not-an-op-id").join("0"), b"unknown owner").unwrap();
        // A reshare of this process that has not written its record yet, or
        // whose record this run's snapshot did not see.
        let _running = Active::enter(&running);
        let b = ctx.backend_with(Publication::InPlace);
        for _ in 0..2 {
            let r = b.recover_repo(&ctx.repo_id()).unwrap();
            assert!(
                swap.join(running.as_str()).is_dir(),
                "a running operation's directory stays"
            );
            assert!(
                !swap.join(dead.as_str()).exists(),
                "an empty one of a dead owner is ours"
            );
            assert_eq!(
                fs::read(swap.join(dead_full.as_str()).join("0")).unwrap(),
                b"kept original"
            );
            assert_eq!(
                fs::read(swap.join("not-an-op-id/0")).unwrap(),
                b"unknown owner"
            );
            let named: Vec<_> = r
                .handled
                .iter()
                .map(|h| h.op_id.as_str().to_owned())
                .collect();
            assert!(!named.contains(&running.to_string()), "{r:?}");
            assert!(!r.report.needs_attention.contains(&running), "{r:?}");
            assert!(named.contains(&dead_full.to_string()), "{r:?}");
            assert!(named.contains(&"not-an-op-id".to_owned()), "{r:?}");
        }
    }

    #[test]
    fn a_reshare_that_never_swapped_anything_recovers_to_a_closed_record() {
        let s = batch("s8-reshare-noop");
        let b = s.ctx.backend_with(Publication::InPlace);
        let op = s.leftover(2, &[]);
        let r = b.recover_repo(&s.ctx.repo_id()).unwrap();
        assert!(r.report.completed.contains(&op), "{r:?}");
        assert_eq!(r.handled.len(), 1, "{r:?}");
        assert_eq!(s.ctx.records(), Vec::<String>::new());
    }

    #[test]
    fn records_name_what_they_work_on() {
        // A leftover record lists the batch's files in order, so file `i` is
        // `swap/<op>/<i>`; recovery names files by that rule.
        let s = batch("s8-record-files");
        let op = s.leftover(3, &[A, B]);
        let scan = scan_op_records(&s.ctx.common_dir());
        let (id, rec) = &scan.records[0];
        assert_eq!(id, &op);
        let RecordState::Known(rec) = rec else {
            panic!("record unreadable")
        };
        assert_eq!(rec.files, vec![PathBuf::from(A), PathBuf::from(B)]);
        assert_eq!(
            read_op_record(&s.ctx.common_dir().join("tadpole/ops").join(op.as_str())),
            RecordState::Known(rec.clone())
        );
        let _ = s.fx;
    }

    #[test]
    fn recovery_never_fills_a_file_that_needs_a_checkout_transform() {
        // #573 R13: a checkout that would transform the bytes (here core.autocrlf) is not
        // the creation's own fill. The missing file stays missing and the person is told.
        let fx = Fx::new("s8-transformed");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "fill", "inside", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        let path = ctx.wt("killed");
        ctx.g(&path, &["config", "core.autocrlf", "true"]);
        fs::remove_file(path.join(A)).unwrap();
        for round in 0..2 {
            let r = b.recover_repo(&ctx.repo_id()).unwrap();
            assert_eq!(reported(&r, &op), Reason::Transformed, "round {round}");
            assert!(
                !path.join(A).exists(),
                "round {round}: nothing was filled in"
            );
        }
    }

    #[test]
    fn an_unreadable_tracked_path_is_not_counted_as_missing() {
        // #573 R20: a file that is there but cannot be looked at is somebody else's, never
        // one the creation may write. Only "not found" is missing.
        let fx = Fx::new("s8-unreadable-file");
        let ctx = Fx::reopen(&fx.root);
        kill_create(&ctx, "killed", "fill", "inside", Publication::InPlace);
        let b = ctx.backend_with(Publication::InPlace);
        let op = last_op(&ctx, &b);
        let path = ctx.wt("killed");
        // A file where the folder holding the tracked files must be: the paths are there and
        // cannot be looked at, which is not the same as gone.
        fs::remove_dir_all(path.join("src")).unwrap();
        fs::write(path.join("src"), b"not a folder").unwrap();
        let r = b.recover_repo(&ctx.repo_id()).unwrap();
        assert_eq!(
            reported(&r, &op),
            Reason::Preserved(vec![PathBuf::from(A), PathBuf::from(B)]),
            "{r:?}"
        );
    }

    #[test]
    fn a_leftover_reshare_on_an_absent_volume_is_left_pending_not_settled() {
        // #573 R21: a missing worktree whose parent is gone too may be an unmounted volume.
        // That is never a deletion cue and never "settled".
        let s = batch("s8-reshare-offline");
        let common = s.ctx.common_dir();
        crate::clone::journal::ensure_state_dirs(&common).unwrap();
        // This process, not running it: a dead owner.
        let op = OpId::new(format!("{:x}-9-2", std::process::id()));
        assert_eq!(owner_of(&op), Owner::Dead);
        let gone = s.ctx.root.join("absent-volume").join("v");
        write_op_record(
            &common,
            &op,
            &gone,
            &gone,
            "reshare",
            &[],
            Anchors::default(),
        )
        .unwrap();
        let b = s.ctx.backend_with(Publication::InPlace);
        let before = (s.ctx.journal_lines(), s.ctx.records());
        let r = b.recover_repo(&s.ctx.repo_id()).unwrap();
        assert_eq!(
            r.handled,
            vec![Handled {
                op_id: op.clone(),
                action: Action::LeftPending(Pending::VolumeOffline)
            }]
        );
        assert!(r.report.needs_attention.contains(&op), "{r:?}");
        assert!(!r.report.completed.contains(&op), "{r:?}");
        assert_eq!(
            (s.ctx.journal_lines(), s.ctx.records()),
            before,
            "nothing was settled and nothing was written"
        );
    }

    #[test]
    fn a_leftover_reshare_with_no_volume_identity_keeps_its_record_when_the_tree_is_gone() {
        // #935: a parent folder alone does not prove the volume is the same one.
        let s = batch("s8-reshare-mountpoint");
        let common = s.ctx.common_dir();
        crate::clone::journal::ensure_state_dirs(&common).unwrap();
        let op = OpId::new(format!("{:x}-9-3", std::process::id()));
        let gone = s.ctx.root.join("wts/never-there");
        assert!(gone.parent().unwrap().is_dir());
        write_op_record(
            &common,
            &op,
            &gone,
            &gone,
            "reshare",
            &[],
            Anchors::default(),
        )
        .unwrap();
        let b = s.ctx.backend_with(Publication::InPlace);
        let before = (s.ctx.journal_lines(), s.ctx.records());
        let r = b.recover_repo(&s.ctx.repo_id()).unwrap();
        assert_eq!(r.handled, left_offline(&op));
        assert_eq!((s.ctx.journal_lines(), s.ctx.records()), before);
    }

    #[test]
    fn an_orphan_swap_directory_keeps_its_operation_out_of_completed() {
        // #573 R18: the journal says the operation is over, but a swap directory with a kept
        // file is still there. Recovery reports it, so it is not in `completed` too.
        let s = batch("s8-orphan-swap");
        let b = s.ctx.backend_with(Publication::InPlace);
        let op = last_op(&s.ctx, &b);
        let swap = s.swap_dir(&op);
        fs::create_dir_all(&swap).unwrap();
        fs::write(swap.join("0"), b"kept").unwrap();
        let r = b.recover_repo(&s.ctx.repo_id()).unwrap();
        assert_eq!(reported(&r, &op), Reason::BothCopies(Vec::new()), "{r:?}");
        assert!(
            !r.report.completed.contains(&op),
            "an unsettled operation is never also complete: {r:?}"
        );
        assert!(r.report.needs_attention.contains(&op), "{r:?}");
        assert_eq!(fs::read(swap.join("0")).unwrap(), b"kept");
    }
}
