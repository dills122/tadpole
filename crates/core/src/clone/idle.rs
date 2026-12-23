//! Idle detector (backlog item 1.9).
//!
//! Answers one question about a worktree directory: is it safe to treat as idle, so a
//! later step (item 1.10) may re-share its files? [`is_idle`] returns:
//!
//! * [`Idle::No`] with a [`Busy`] reason when something is positively using it: a process
//!   has its working directory inside, a process has a file open inside, or something
//!   inside changed within the settle period.
//! * [`Idle::Yes`] only when every check ran to completion and found nothing.
//! * [`Idle::Unknown`] with an [`UnknownReason`] when a check could not run to
//!   completion: the worktree cannot be examined, a directory in it cannot be read, or
//!   libproc refused to describe a process (a process owned by another user, typically).
//!   **Unknown is never read as Yes.** A definite `No` found anywhere wins over an
//!   incomplete scan. When several things went wrong the most telling reason is kept:
//!   permission over vanished over other.
//!
//! [`IdlePolicy`] decides what an unreadable process means. [`IdlePolicy::Strict`], the
//! default and what [`is_idle`] uses, treats every one as Unknown. On a normal user
//! account that is common (about a quarter of all processes are root-owned and refuse
//! the query), so a caller that has its own later safety net may pick
//! [`IdlePolicy::IgnoreUnreadableOtherUid`] through [`is_idle_with_policy`]. It ignores a
//! process that was refused with a permission error **and** whose owner uid, real uid
//! and saved uid all differ from the caller's effective uid. A refused process that
//! shares any uid with the caller, or whose owner cannot be read, still gives Unknown
//! (one that has exited since it was refused holds nothing and is ignored),
//! and so does any non-permission failure.
//!
//! [`IdlePolicy::IgnoreUnreadableOtherUidOrSystem`] adds one more case on top of that
//! (FIX-3). On a real Mac, own-uid system agents (UserEventAgent, fskit, ...) refuse
//! the descriptor query, so the policy above answers Unknown for every directory. This
//! policy also ignores a permission-refused process whose executable path
//! (`proc_pidpath`) lies under a short fixed allow-list of system locations
//! ([`SYSTEM_EXE_PREFIXES`]). A refused process whose path cannot be read, or lies
//! anywhere else, still gives Unknown. Readable processes are judged as always.
//!
//! "Nothing changed during the settle period" is a look-back: no entry in the worktree
//! has an mtime or ctime newer than `now - settle`. The call itself does not sleep. A
//! timestamp in the future counts as a change. Reads (atime) do not count.
//!
//! Processes are inspected through libproc (`proc_listpids`, `proc_pidinfo` for the
//! working directory and the descriptor list, `proc_pidfdinfo` for each vnode
//! descriptor's path). That needs no dependency beyond `libc`, which core already uses:
//! it exports the functions and `proc_vnodepathinfo`, and the one struct it lacks
//! (`vnode_fdinfowithpath`) is declared here with a size test against the C header.
//!
//! Matching is by path prefix first. When the prefix does not match, a path on the same
//! volume is compared by file identity (device and inode of each ancestor), so a
//! different letter case or Unicode normalization of the same directory is still found.
//!
//! Known limits, deliberately not covered here: memory-mapped files whose descriptor is
//! closed, a running executable that lives in the worktree, and a process that opens a
//! file after the scan. Item 1.10 re-checks after its grace period.
//!
//! Nothing here reads file contents. Only paths and ids are inspected; the result carries
//! pids and no paths.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::{c_int, c_void};
use std::fs;
use std::io;
use std::mem::{size_of, zeroed};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Whether a worktree is idle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Idle {
    /// Every check completed and found nothing using the worktree.
    Yes,
    /// Something is using the worktree.
    No(Busy),
    /// A check could not complete. Never to be treated as `Yes`.
    Unknown(UnknownReason),
}

/// Why the answer is `Unknown`. Ordered by how telling it is: when several apply, the
/// greatest is reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum UnknownReason {
    /// Any other failure: an unexpected libproc or filesystem error, or a worktree path
    /// that is not a directory.
    Other,
    /// Something being examined was no longer there: the worktree path does not exist.
    /// A process that exits mid-scan is not this: it holds nothing and is skipped.
    Vanished,
    /// The system refused: a process libproc would not describe, or a directory that
    /// cannot be read.
    Permission,
}

/// What to do about processes libproc refuses to describe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IdlePolicy {
    /// Every refused process makes the answer Unknown. The default.
    #[default]
    Strict,
    /// A refused process that belongs to another uid (root included) is ignored. A
    /// refused process of the caller's own uid, or any other failure, still gives
    /// Unknown. Only for callers with their own later safety net.
    IgnoreUnreadableOtherUid,
    /// Everything [`IdlePolicy::IgnoreUnreadableOtherUid`] ignores, and also a refused
    /// process (permission error only) of any uid whose executable path, from
    /// `proc_pidpath`, is under [`SYSTEM_EXE_PREFIXES`]. A refused process whose path
    /// cannot be obtained or is outside the list still gives Unknown. For callers with
    /// their own later safety net, on machines where own-uid system agents refuse the
    /// query.
    IgnoreUnreadableOtherUidOrSystem,
}

/// Executable locations treated as "system" by
/// [`IdlePolicy::IgnoreUnreadableOtherUidOrSystem`]. Deliberately short and fixed. Only
/// OS-owned, not user-writable trees: never `/Applications`, `/Users`, `/opt`,
/// `/private/tmp`, `/Library` outside `/Library/Apple`, `/usr/local` (a package manager's
/// user-writable prefix, carved out of `/usr`), or `/System/Volumes` (the user data volume).
pub const SYSTEM_EXE_PREFIXES: &[&str] = &[
    "/System",
    "/usr",
    "/sbin",
    "/bin",
    "/Library/Apple",
    "/System/Library",
];

/// Prefixes under [`SYSTEM_EXE_PREFIXES`] that are still user-writable.
const SYSTEM_EXE_EXCLUDED: &[&str] = &["/usr/local", "/System/Volumes"];

/// True when `exe` is an absolute, `..`-free path under [`SYSTEM_EXE_PREFIXES`] and not
/// under [`SYSTEM_EXE_EXCLUDED`]. Matching is by whole path components.
fn is_system_exe(exe: &Path) -> bool {
    use std::path::Component;
    if !exe.is_absolute() || exe.components().any(|c| c == Component::ParentDir) {
        return false;
    }
    SYSTEM_EXE_PREFIXES.iter().any(|p| exe.starts_with(p))
        && !SYSTEM_EXE_EXCLUDED.iter().any(|p| exe.starts_with(p))
}

/// Why a worktree is not idle. Carries ids only, never paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    /// A process has its working directory in the worktree.
    Cwd { pid: i32 },
    /// A process has a file open in the worktree.
    OpenFile { pid: i32 },
    /// An entry in the worktree changed within the settle period.
    RecentChange,
}

/// Checks `worktree` against the live process table and the clock, with
/// [`IdlePolicy::Strict`].
pub fn is_idle(worktree: &Path, settle: Duration) -> Idle {
    is_idle_with_policy(worktree, settle, IdlePolicy::default())
}

/// Like [`is_idle`] with an explicit [`IdlePolicy`].
pub fn is_idle_with_policy(worktree: &Path, settle: Duration, policy: IdlePolicy) -> Idle {
    is_idle_with(worktree, settle, &LibprocSource, SystemTime::now(), policy)
}

/// How old a batch's process table may get before it is captured again. A paced batch of
/// looks can take far longer than this, and must not answer from a table that old.
const SNAPSHOT_MAX_AGE: Duration = Duration::from_secs(2);

/// How many entries a walk examines between two calls of its `pause` (see [`IdleLook`]).
const PAUSE_EVERY: usize = 64;

/// One finite batch of background previews. The first check that gets past the
/// settle window captures the process table, and later checks share it for at most
/// [`SNAPSHOT_MAX_AGE`]. Each check still walks its own worktree and applies its own
/// policy. Never reuse this for a removal decision.
#[derive(Default)]
pub struct IdleBatch {
    snapshot: Mutex<Option<(Instant, Arc<ProcessSnapshot>)>>,
}

impl IdleBatch {
    pub fn check(&self, worktree: &Path, settle: Duration, policy: IdlePolicy) -> Idle {
        self.check_with(worktree, settle, policy, &LibprocSource)
    }

    fn check_with(
        &self,
        worktree: &Path,
        settle: Duration,
        policy: IdlePolicy,
        source: &dyn ProcessSource,
    ) -> Idle {
        let walked = walk(worktree, settle, SystemTime::now(), &|| {});
        self.judge(&walked, policy, source)
    }

    fn judge(
        &self,
        walked: &Result<Walked, Idle>,
        policy: IdlePolicy,
        source: &dyn ProcessSource,
    ) -> Idle {
        match walked {
            Ok(walked) => judge(
                walked,
                policy,
                self.processes(source, Instant::now()).as_ref(),
            ),
            Err(answer) => *answer,
        }
    }

    fn processes(&self, source: &dyn ProcessSource, now: Instant) -> Arc<ProcessSnapshot> {
        let mut held = self.snapshot.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((taken, snapshot)) = held.as_ref() {
            if now.saturating_duration_since(*taken) <= SNAPSHOT_MAX_AGE {
                return Arc::clone(snapshot);
            }
        }
        let snapshot = Arc::new(ProcessSnapshot::capture(source));
        *held = Some((now, Arc::clone(&snapshot)));
        snapshot
    }
}

/// A completed walk, kept for the other questions of the same look.
struct Kept {
    worktree: PathBuf,
    settle: Duration,
    walked: Result<Walked, Idle>,
}

/// The idle checks of **one** background preview of one worktree. A preview may ask twice
/// (strict, then lenient); the tree is walked for the first question only, and both are
/// judged against that walk. `pause` is called every [`PAUSE_EVERY`] entries of the walk,
/// so a background caller can spread it out. Make a new one for every preview, and never
/// use it for a removal decision.
pub struct IdleLook {
    batch: Arc<IdleBatch>,
    pause: Box<dyn Fn() + Send + Sync>,
    kept: Mutex<Option<Kept>>,
}

impl IdleLook {
    pub fn new(batch: Arc<IdleBatch>, pause: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            batch,
            pause: Box::new(pause),
            kept: Mutex::new(None),
        }
    }

    pub fn check(&self, worktree: &Path, settle: Duration, policy: IdlePolicy) -> Idle {
        self.check_with(worktree, settle, policy, &LibprocSource)
    }

    fn check_with(
        &self,
        worktree: &Path,
        settle: Duration,
        policy: IdlePolicy,
        source: &dyn ProcessSource,
    ) -> Idle {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let kept = match &mut *kept {
            Some(k) if k.worktree == worktree && k.settle == settle => k,
            other => other.insert(Kept {
                worktree: worktree.to_path_buf(),
                settle,
                walked: walk(worktree, settle, SystemTime::now(), &*self.pause),
            }),
        };
        self.batch.judge(&kept.walked, policy, source)
    }
}

/// Why a process could not be described.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProcError {
    /// The process exited between listing and inspection. Nothing to report.
    Gone,
    /// Permission denied (EPERM, EACCES). The answer is not known.
    Denied,
    /// Any other failure. The answer is not known.
    Failed,
}

/// The uids a process runs as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Owner {
    euid: u32,
    ruid: u32,
    svuid: u32,
}

/// A path the kernel reports for a vnode, plus the device it lives on when known.
#[derive(Debug, Clone)]
struct VnodePath {
    path: PathBuf,
    dev: Option<u32>,
}

/// The process table, as far as this module needs it. Faked in tests.
trait ProcessSource {
    fn pids(&self) -> Result<Vec<i32>, ProcError>;
    /// `Ok(None)`: the process has no resolvable working directory.
    fn cwd(&self, pid: i32) -> Result<Option<VnodePath>, ProcError>;
    /// Paths of the process's open vnode descriptors.
    fn open_files(&self, pid: i32) -> Result<Cow<'_, [VnodePath]>, ProcError>;
    fn owner(&self, pid: i32) -> Result<Owner, ProcError>;
    /// The process's executable path (`proc_pidpath`).
    fn exe_path(&self, pid: i32) -> Result<PathBuf, ProcError>;
    fn self_uid(&self) -> u32;
}

/// Retain errors as well as paths, in the original PID order so the same busy
/// reason wins. The potentially large descriptor lists are borrowed on replay.
struct ProcessSnapshot {
    pids: Result<Vec<i32>, ProcError>,
    entries: HashMap<i32, ProcessEntry>,
    uid: u32,
}

struct ProcessEntry {
    cwd: Result<Option<VnodePath>, ProcError>,
    files: Result<Vec<VnodePath>, ProcError>,
    owner: Result<Owner, ProcError>,
    exe: Result<PathBuf, ProcError>,
}

impl ProcessSnapshot {
    fn capture(source: &dyn ProcessSource) -> Self {
        let pids = source.pids();
        let mut entries = HashMap::new();
        if let Ok(ids) = &pids {
            for &pid in ids.iter().filter(|&&pid| pid > 0) {
                entries.insert(
                    pid,
                    ProcessEntry {
                        cwd: source.cwd(pid),
                        files: source.open_files(pid).map(Cow::into_owned),
                        owner: source.owner(pid),
                        exe: source.exe_path(pid),
                    },
                );
            }
        }
        Self {
            pids,
            entries,
            uid: source.self_uid(),
        }
    }
}

impl ProcessSource for ProcessSnapshot {
    fn pids(&self) -> Result<Vec<i32>, ProcError> {
        self.pids.clone()
    }
    fn cwd(&self, pid: i32) -> Result<Option<VnodePath>, ProcError> {
        self.entries[&pid].cwd.clone()
    }
    fn open_files(&self, pid: i32) -> Result<Cow<'_, [VnodePath]>, ProcError> {
        self.entries[&pid]
            .files
            .as_deref()
            .map(Cow::Borrowed)
            .map_err(|&e| e)
    }
    fn owner(&self, pid: i32) -> Result<Owner, ProcError> {
        self.entries[&pid].owner
    }
    fn exe_path(&self, pid: i32) -> Result<PathBuf, ProcError> {
        self.entries[&pid].exe.clone()
    }
    fn self_uid(&self) -> u32 {
        self.uid
    }
}

fn is_idle_with(
    worktree: &Path,
    settle: Duration,
    procs: &dyn ProcessSource,
    now: SystemTime,
    policy: IdlePolicy,
) -> Idle {
    match walk(worktree, settle, now, &|| {}) {
        Ok(walked) => judge(&walked, policy, procs),
        Err(answer) => answer,
    }
}

/// What a walk of a worktree found, when the answer still depends on the processes.
struct Walked {
    root: PathBuf,
    dev: u64,
    ino: u64,
    incomplete: Option<UnknownReason>,
}

/// The filesystem half of the check. `Err` is an answer no process can change.
fn walk(
    worktree: &Path,
    settle: Duration,
    now: SystemTime,
    pause: &dyn Fn(),
) -> Result<Walked, Idle> {
    let root = fs::canonicalize(worktree).map_err(|e| Idle::Unknown(reason_of(&e)))?;
    let root_meta = fs::metadata(&root).map_err(|e| Idle::Unknown(reason_of(&e)))?;
    if !root_meta.is_dir() {
        return Err(Idle::Unknown(UnknownReason::Other));
    }
    let incomplete = match scan_changes(&root, &root_meta, settle, now, pause) {
        Scan::Busy => return Err(Idle::No(Busy::RecentChange)),
        Scan::Incomplete(r) => Some(r),
        Scan::Clear => None,
    };
    Ok(Walked {
        dev: root_meta.dev(),
        ino: root_meta.ino(),
        root,
        incomplete,
    })
}

/// The process half of the check, for a tree already walked.
fn judge(walked: &Walked, policy: IdlePolicy, procs: &dyn ProcessSource) -> Idle {
    let mut incomplete = walked.incomplete;
    let mut matcher = Matcher {
        root: &walked.root,
        root_dev: walked.dev as u32,
        root_id: (walked.dev, walked.ino),
        cache: HashMap::new(),
    };
    match scan_processes(procs, &mut matcher, policy) {
        Ok(Some(busy)) => return Idle::No(busy),
        Ok(None) => {}
        Err(r) => note(&mut incomplete, r),
    }

    match incomplete {
        Some(r) => Idle::Unknown(r),
        None => Idle::Yes,
    }
}

/// Keeps the most telling reason seen so far.
fn note(slot: &mut Option<UnknownReason>, r: UnknownReason) {
    *slot = Some(slot.map_or(r, |old| old.max(r)));
}

fn reason_of(e: &io::Error) -> UnknownReason {
    match e.kind() {
        io::ErrorKind::PermissionDenied => UnknownReason::Permission,
        io::ErrorKind::NotFound => UnknownReason::Vanished,
        _ => UnknownReason::Other,
    }
}

// ---- change scan -----------------------------------------------------------------

enum Scan {
    Clear,
    Busy,
    Incomplete(UnknownReason),
}

/// Walks the worktree without following symlinks, looking for a recent mtime or ctime.
/// An entry that vanishes mid-walk is itself a change.
fn scan_changes(
    root: &Path,
    root_meta: &fs::Metadata,
    settle: Duration,
    now: SystemTime,
    pause: &dyn Fn(),
) -> Scan {
    if recent(root_meta, settle, now) {
        return Scan::Busy;
    }
    let mut incomplete: Option<UnknownReason> = None;
    let mut stack = vec![root.to_path_buf()];
    let mut seen = 0usize;
    while let Some(dir) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Scan::Busy,
            Err(e) => {
                note(&mut incomplete, reason_of(&e));
                continue;
            }
        };
        for entry in entries {
            seen += 1;
            if seen.is_multiple_of(PAUSE_EVERY) {
                pause();
            }
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    note(&mut incomplete, reason_of(&e));
                    continue;
                }
            };
            // DirEntry::metadata does not follow symlinks.
            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Scan::Busy,
                Err(e) => {
                    note(&mut incomplete, reason_of(&e));
                    continue;
                }
            };
            if recent(&meta, settle, now) {
                return Scan::Busy;
            }
            if meta.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    match incomplete {
        Some(r) => Scan::Incomplete(r),
        None => Scan::Clear,
    }
}

fn recent(meta: &fs::Metadata, settle: Duration, now: SystemTime) -> bool {
    [
        (meta.mtime(), meta.mtime_nsec()),
        (meta.ctime(), meta.ctime_nsec()),
    ]
    .into_iter()
    .any(|(secs, nsec)| {
        let Ok(secs) = u64::try_from(secs) else {
            return false; // before 1970: old
        };
        let t = UNIX_EPOCH + Duration::new(secs, nsec.clamp(0, 999_999_999) as u32);
        match now.duration_since(t) {
            Ok(age) => age < settle,
            Err(_) => true, // in the future: do not trust it
        }
    })
}

// ---- process scan ----------------------------------------------------------------

/// `Ok(Some(_))`: positively busy. `Ok(None)`: saw everything, nothing found.
/// `Err(reason)`: nothing found, but not everything could be seen.
fn scan_processes(
    procs: &dyn ProcessSource,
    matcher: &mut Matcher<'_>,
    policy: IdlePolicy,
) -> Result<Option<Busy>, UnknownReason> {
    let Ok(pids) = procs.pids() else {
        return Err(UnknownReason::Other);
    };
    let mut incomplete: Option<UnknownReason> = None;
    for pid in pids.into_iter().filter(|&p| p > 0) {
        match procs.cwd(pid) {
            Ok(Some(v)) => match matcher.classify(&v) {
                Verdict::Inside => return Ok(Some(Busy::Cwd { pid })),
                Verdict::Undetermined(r) => {
                    unresolved(procs, pid, r, policy, &mut incomplete);
                }
                Verdict::Outside => {}
            },
            Ok(None) | Err(ProcError::Gone) => {}
            Err(e) => refused(procs, pid, e, policy, &mut incomplete),
        }
        match procs.open_files(pid) {
            Ok(files) => {
                for v in files.iter() {
                    match matcher.classify(v) {
                        Verdict::Inside => return Ok(Some(Busy::OpenFile { pid })),
                        Verdict::Undetermined(r) => {
                            unresolved(procs, pid, r, policy, &mut incomplete);
                        }
                        Verdict::Outside => {}
                    }
                }
            }
            Err(ProcError::Gone) => {}
            Err(e) => refused(procs, pid, e, policy, &mut incomplete),
        }
    }
    match incomplete {
        Some(r) => Err(r),
        None => Ok(None),
    }
}

/// Records that process `pid` could not be described (`err` is never `Gone`), unless the
/// policy lets it be ignored.
fn refused(
    procs: &dyn ProcessSource,
    pid: i32,
    err: ProcError,
    policy: IdlePolicy,
    incomplete: &mut Option<UnknownReason>,
) {
    if err == ProcError::Denied {
        let other_uid = || belongs_to_other_uid(procs, pid);
        let ignore = match policy {
            IdlePolicy::Strict => false,
            IdlePolicy::IgnoreUnreadableOtherUid => other_uid(),
            IdlePolicy::IgnoreUnreadableOtherUidOrSystem => {
                other_uid() || is_system_process(procs, pid)
            }
        };
        if ignore {
            return;
        }
    }
    note(
        incomplete,
        match err {
            ProcError::Denied => UnknownReason::Permission,
            ProcError::Failed | ProcError::Gone => UnknownReason::Other,
        },
    );
}

/// Records that a path held by process `pid` could not be resolved (`reason`), unless the
/// policy lets it be ignored. Under [`IdlePolicy::IgnoreUnreadableOtherUidOrSystem`] a
/// permission failure on a path held by a system process (for example a file under
/// `/private/var/db/biome/streams/restricted`, which this uid cannot `stat`) is ignored
/// like a refused system process: it is the same missing view into a system agent.
fn unresolved(
    procs: &dyn ProcessSource,
    pid: i32,
    reason: UnknownReason,
    policy: IdlePolicy,
    incomplete: &mut Option<UnknownReason>,
) {
    if reason == UnknownReason::Permission
        && policy == IdlePolicy::IgnoreUnreadableOtherUidOrSystem
        && is_system_process(procs, pid)
    {
        return;
    }
    note(incomplete, reason);
}

/// True when the process is known to belong to another uid, or has exited since it was
/// refused (it holds nothing). False when the owner cannot be read for any other reason,
/// or when any of its uids is the caller's.
fn belongs_to_other_uid(procs: &dyn ProcessSource, pid: i32) -> bool {
    let me = procs.self_uid();
    match procs.owner(pid) {
        Ok(o) => o.euid != me && o.ruid != me && o.svuid != me,
        Err(ProcError::Gone) => true,
        Err(ProcError::Denied | ProcError::Failed) => false,
    }
}

/// True when the process's executable path is readable and is a system location, or the
/// process has exited since it was refused (it holds nothing). False when the path cannot
/// be read for any other reason.
fn is_system_process(procs: &dyn ProcessSource, pid: i32) -> bool {
    match procs.exe_path(pid) {
        Ok(p) => is_system_exe(&p),
        Err(ProcError::Gone) => true,
        Err(ProcError::Denied | ProcError::Failed) => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Inside,
    Outside,
    /// A directory on the way could not be examined.
    Undetermined(UnknownReason),
}

struct Matcher<'a> {
    root: &'a Path,
    root_dev: u32,
    root_id: (u64, u64),
    cache: HashMap<PathBuf, Verdict>,
}

impl Matcher<'_> {
    fn classify(&mut self, v: &VnodePath) -> Verdict {
        if v.path.starts_with(self.root) {
            return Verdict::Inside;
        }
        if v.dev.is_some_and(|d| d != self.root_dev) {
            return Verdict::Outside;
        }
        self.by_identity(&v.path)
    }

    /// Walks up from `path` comparing each ancestor's (device, inode) with the root's.
    /// Results are remembered per path so many descriptors in one directory cost one walk.
    fn by_identity(&mut self, path: &Path) -> Verdict {
        let mut chain = Vec::new();
        let mut cur = Some(path);
        let verdict = loop {
            let Some(p) = cur else {
                break Verdict::Outside;
            };
            if let Some(&v) = self.cache.get(p) {
                break v;
            }
            chain.push(p.to_path_buf());
            match fs::symlink_metadata(p) {
                Ok(m) if (m.dev(), m.ino()) == self.root_id => break Verdict::Inside,
                Ok(_) => cur = p.parent(),
                // Gone: it cannot be inside a worktree that exists.
                Err(e) if e.kind() == io::ErrorKind::NotFound => break Verdict::Outside,
                Err(e) => break Verdict::Undetermined(reason_of(&e)),
            }
        };
        for p in chain {
            self.cache.insert(p, verdict);
        }
        verdict
    }
}

// ---- libproc ---------------------------------------------------------------------

const PROC_ALL_PIDS: u32 = 1;
const PROC_PIDFDVNODEPATHINFO: c_int = 2;
const MAXPATHLEN: usize = 1024;
/// `PROC_PIDPATHINFO_MAXSIZE` from `<libproc.h>`: `4 * MAXPATHLEN`.
const PROC_PIDPATHINFO_MAXSIZE: usize = 4 * MAXPATHLEN;

/// `struct proc_fileinfo` from `<sys/proc_info.h>`.
#[repr(C)]
struct ProcFileInfo {
    _fi_openflags: u32,
    _fi_status: u32,
    _fi_offset: i64,
    _fi_type: i32,
    _fi_guardflags: u32,
}

/// `struct vnode_fdinfowithpath` from `<sys/proc_info.h>`. Not exported by `libc`.
#[repr(C)]
struct VnodeFdInfoWithPath {
    _pfi: ProcFileInfo,
    pvip: libc::vnode_info_path,
}

struct LibprocSource;

fn errno() -> i32 {
    io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

fn clear_errno() {
    // SAFETY: `__error` returns the calling thread's errno slot, always valid.
    unsafe { *libc::__error() = 0 };
}

/// Maps a failed libproc call to a [`ProcError`].
fn proc_error(code: i32) -> ProcError {
    match code {
        libc::ESRCH => ProcError::Gone,
        libc::EPERM | libc::EACCES => ProcError::Denied,
        _ => ProcError::Failed,
    }
}

/// The NUL-terminated path in a `vnode_info_path`, or `None` if empty or unterminated.
fn vnode_path(v: &libc::vnode_info_path) -> Option<PathBuf> {
    // SAFETY: `vip_path` is `MAXPATHLEN` contiguous bytes of plain data.
    let bytes = unsafe {
        std::slice::from_raw_parts(v.vip_path.as_ptr().cast::<u8>(), size_of_val(&v.vip_path))
    };
    debug_assert_eq!(bytes.len(), MAXPATHLEN);
    let len = bytes.iter().position(|&b| b == 0)?;
    if len == 0 {
        return None;
    }
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(&bytes[..len])))
}

impl ProcessSource for LibprocSource {
    fn pids(&self) -> Result<Vec<i32>, ProcError> {
        // SAFETY: a null buffer with size 0 asks for the required size only.
        let mut need = unsafe { libc::proc_listpids(PROC_ALL_PIDS, 0, std::ptr::null_mut(), 0) };
        for _ in 0..4 {
            if need <= 0 {
                return Err(ProcError::Failed);
            }
            // Headroom: processes can start between the size query and the fill.
            let slots = need as usize / size_of::<i32>() + 128;
            let mut buf = vec![0i32; slots];
            // SAFETY: `buf` is `slots * 4` writable bytes and that is the size passed.
            let got = unsafe {
                libc::proc_listpids(
                    PROC_ALL_PIDS,
                    0,
                    buf.as_mut_ptr().cast::<c_void>(),
                    (slots * size_of::<i32>()) as c_int,
                )
            };
            if got <= 0 {
                return Err(ProcError::Failed);
            }
            let count = got as usize / size_of::<i32>();
            if count < slots {
                buf.truncate(count);
                return Ok(buf);
            }
            need = got.saturating_mul(2); // buffer was full: it may have been cut short
        }
        Err(ProcError::Failed)
    }

    fn cwd(&self, pid: i32) -> Result<Option<VnodePath>, ProcError> {
        // SAFETY: proc_vnodepathinfo is plain data; all-zero is a valid value.
        let mut info: libc::proc_vnodepathinfo = unsafe { zeroed() };
        let size = size_of::<libc::proc_vnodepathinfo>() as c_int;
        clear_errno();
        // SAFETY: `info` is `size` writable bytes.
        let got = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDVNODEPATHINFO,
                0,
                (&raw mut info).cast::<c_void>(),
                size,
            )
        };
        if got != size {
            return Err(proc_error(errno()));
        }
        Ok(vnode_path(&info.pvi_cdir).map(|path| VnodePath {
            path,
            dev: Some(info.pvi_cdir.vip_vi.vi_stat.vst_dev),
        }))
    }

    fn owner(&self, pid: i32) -> Result<Owner, ProcError> {
        // SAFETY: proc_bsdshortinfo is plain data; all-zero is valid.
        let mut info: libc::proc_bsdshortinfo = unsafe { zeroed() };
        let size = size_of::<libc::proc_bsdshortinfo>() as c_int;
        clear_errno();
        // SAFETY: `info` is `size` writable bytes.
        let got = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDT_SHORTBSDINFO,
                0,
                (&raw mut info).cast::<c_void>(),
                size,
            )
        };
        if got != size {
            return Err(proc_error(errno()));
        }
        Ok(Owner {
            euid: info.pbsi_uid,
            ruid: info.pbsi_ruid,
            svuid: info.pbsi_svuid,
        })
    }

    fn exe_path(&self, pid: i32) -> Result<PathBuf, ProcError> {
        let mut buf = vec![0u8; PROC_PIDPATHINFO_MAXSIZE];
        clear_errno();
        // SAFETY: `buf` is `buf.len()` writable bytes and that is the size passed.
        let got =
            unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast::<c_void>(), buf.len() as u32) };
        if got <= 0 {
            return Err(match errno() {
                0 => ProcError::Failed,
                e => proc_error(e),
            });
        }
        buf.truncate(got as usize);
        Ok(PathBuf::from(std::ffi::OsStr::from_bytes(&buf)))
    }

    fn self_uid(&self) -> u32 {
        // SAFETY: geteuid has no preconditions.
        unsafe { libc::geteuid() }
    }

    fn open_files(&self, pid: i32) -> Result<Cow<'_, [VnodePath]>, ProcError> {
        let fds = list_fds(pid)?;
        let mut out = Vec::new();
        for fd in fds
            .iter()
            .filter(|f| f.proc_fdtype == libc::PROX_FDTYPE_VNODE as u32)
        {
            // SAFETY: plain data; all-zero is valid.
            let mut info: VnodeFdInfoWithPath = unsafe { zeroed() };
            let size = size_of::<VnodeFdInfoWithPath>() as c_int;
            clear_errno();
            // SAFETY: `info` is `size` writable bytes.
            let got = unsafe {
                libc::proc_pidfdinfo(
                    pid,
                    fd.proc_fd,
                    PROC_PIDFDVNODEPATHINFO,
                    (&raw mut info).cast::<c_void>(),
                    size,
                )
            };
            if got != size {
                match errno() {
                    // Descriptor closed since the list was taken.
                    libc::EBADF | libc::ENOENT => continue,
                    e => return Err(proc_error(e)),
                }
            }
            if let Some(path) = vnode_path(&info.pvip) {
                out.push(VnodePath {
                    path,
                    dev: Some(info.pvip.vip_vi.vi_stat.vst_dev),
                });
            }
        }
        Ok(Cow::Owned(out))
    }
}

fn list_fds(pid: i32) -> Result<Vec<libc::proc_fdinfo>, ProcError> {
    let entry = size_of::<libc::proc_fdinfo>();
    clear_errno();
    // SAFETY: a null buffer with size 0 asks for the required size only.
    let mut need =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
    for _ in 0..4 {
        if need < 0 || (need == 0 && errno() != 0) {
            return Err(proc_error(errno()));
        }
        if need == 0 {
            return Ok(Vec::new());
        }
        // Headroom: descriptors can be opened between the two calls.
        let slots = need as usize / entry + 32;
        // SAFETY: proc_fdinfo is plain data; all-zero is valid.
        let mut buf: Vec<libc::proc_fdinfo> = (0..slots).map(|_| unsafe { zeroed() }).collect();
        clear_errno();
        // SAFETY: `buf` is `slots * entry` writable bytes and that is the size passed.
        let got = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDLISTFDS,
                0,
                buf.as_mut_ptr().cast::<c_void>(),
                (slots * entry) as c_int,
            )
        };
        if got < 0 || (got == 0 && errno() != 0) {
            return Err(proc_error(errno()));
        }
        let count = got as usize / entry;
        if count < slots {
            buf.truncate(count);
            return Ok(buf);
        }
        need = got.saturating_mul(2);
    }
    Err(ProcError::Failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::fs::{self, File};
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Child, Command, Stdio};

    const OLD: Duration = Duration::ZERO;
    const HOUR: Duration = Duration::from_secs(3600);

    /// Kills and reaps a spawned child on every path out of a test.
    struct Guard(Child);
    impl Guard {
        fn pid(&self) -> i32 {
            self.0.id() as i32
        }
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Calls `f` until `ok` accepts its answer (at most about a second). Other tests in
    /// this binary, and other modules' tests, fork children that briefly inherit
    /// descriptors before they exec. The detector rightly reports such a child as holding
    /// a file, so a real-process test polls until that transient is gone. The detector
    /// is never softened: a wrong answer that persists still fails.
    fn eventually(mut f: impl FnMut() -> Idle, ok: impl Fn(&Idle) -> bool) -> Idle {
        let mut last = f();
        for _ in 0..200 {
            if ok(&last) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
            last = f();
        }
        last
    }

    fn sleeper() -> Command {
        let mut c = Command::new("sleep");
        c.arg("300")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        c
    }

    /// A temp worktree with one file in it.
    fn worktree() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let wt = tmp.path().join("wt dir");
        fs::create_dir(&wt).unwrap();
        let file = wt.join("a.txt");
        fs::write(&file, b"x").unwrap();
        (tmp, wt, file)
    }

    /// Scripted process table. Anything not listed is "gone".
    #[derive(Default)]
    struct Fake {
        lists: std::cell::Cell<usize>,
        file_reads: std::cell::Cell<usize>,
        procs: HashMap<i32, FakeProc>,
        list_fails: bool,
        owners: HashMap<i32, Result<Owner, ProcError>>,
        exes: HashMap<i32, Result<PathBuf, ProcError>>,
    }
    /// The uid the fake "daemon" runs as.
    const ME: u32 = 501;
    fn uid(u: u32) -> Owner {
        Owner {
            euid: u,
            ruid: u,
            svuid: u,
        }
    }
    #[derive(Default, Clone)]
    struct FakeProc {
        cwd: Option<Result<Option<VnodePath>, ProcError>>,
        files: Option<Result<Vec<VnodePath>, ProcError>>,
    }
    fn vp(path: &Path) -> VnodePath {
        VnodePath {
            path: path.to_path_buf(),
            dev: None,
        }
    }
    impl ProcessSource for Fake {
        fn pids(&self) -> Result<Vec<i32>, ProcError> {
            self.lists.set(self.lists.get() + 1);
            if self.list_fails {
                return Err(ProcError::Failed);
            }
            Ok(self.procs.keys().copied().collect())
        }
        fn cwd(&self, pid: i32) -> Result<Option<VnodePath>, ProcError> {
            match self.procs.get(&pid) {
                Some(p) => p.cwd.clone().unwrap_or(Ok(None)),
                None => Err(ProcError::Gone),
            }
        }
        fn open_files(&self, pid: i32) -> Result<Cow<'_, [VnodePath]>, ProcError> {
            self.file_reads.set(self.file_reads.get() + 1);
            match self.procs.get(&pid) {
                Some(p) => p.files.clone().unwrap_or(Ok(vec![])).map(Cow::Owned),
                None => Err(ProcError::Gone),
            }
        }
        fn owner(&self, pid: i32) -> Result<Owner, ProcError> {
            self.owners
                .get(&pid)
                .copied()
                .unwrap_or(Err(ProcError::Failed))
        }
        fn exe_path(&self, pid: i32) -> Result<PathBuf, ProcError> {
            self.exes
                .get(&pid)
                .cloned()
                .unwrap_or(Err(ProcError::Failed))
        }
        fn self_uid(&self) -> u32 {
            ME
        }
    }
    fn fake_one(p: FakeProc) -> Fake {
        let mut f = Fake::default();
        f.procs.insert(4242, p);
        f
    }
    fn check(wt: &Path, settle: Duration, f: &Fake) -> Idle {
        check_with(wt, settle, f, IdlePolicy::Strict)
    }
    fn check_with(wt: &Path, settle: Duration, f: &Fake, policy: IdlePolicy) -> Idle {
        is_idle_with(wt, settle, f, SystemTime::now(), policy)
    }

    // ---- real libproc -------------------------------------------------------------

    #[test]
    fn real_held_file_handle_is_no() {
        let (_tmp, wt, file) = worktree();
        let child = Guard(sleeper().stdin(File::open(&file).unwrap()).spawn().unwrap());
        let want = Idle::No(Busy::OpenFile { pid: child.pid() });
        assert_eq!(eventually(|| is_idle(&wt, OLD), |r| *r == want), want);
    }

    #[test]
    fn real_held_cwd_is_no() {
        let (_tmp, wt, _file) = worktree();
        let child = Guard(sleeper().current_dir(&wt).spawn().unwrap());
        let want = Idle::No(Busy::Cwd { pid: child.pid() });
        assert_eq!(eventually(|| is_idle(&wt, OLD), |r| *r == want), want);
    }

    #[test]
    fn real_held_cwd_in_subdirectory_is_no() {
        let (_tmp, wt, _file) = worktree();
        let sub = wt.join("deep").join("er");
        fs::create_dir_all(&sub).unwrap();
        let child = Guard(sleeper().current_dir(&sub).spawn().unwrap());
        let want = Idle::No(Busy::Cwd { pid: child.pid() });
        assert_eq!(eventually(|| is_idle(&wt, OLD), |r| *r == want), want);
    }

    #[test]
    fn real_recent_write_is_no() {
        let (_tmp, wt, file) = worktree();
        fs::write(&file, b"changed").unwrap();
        assert_eq!(is_idle(&wt, HOUR), Idle::No(Busy::RecentChange));
    }

    #[test]
    fn real_untouched_worktree_is_never_no_and_never_panics() {
        // On a normal user account some root-owned processes are unreadable, so the
        // honest answer here is Yes or Unknown. It must not be No.
        let (_tmp, wt, _file) = worktree();
        let r = eventually(|| is_idle(&wt, OLD), |r| !matches!(r, Idle::No(_)));
        assert!(matches!(r, Idle::Yes | Idle::Unknown(_)), "{r:?}");
    }

    // ---- recent change ------------------------------------------------------------

    fn strict_idle_after(wt: &Path, seconds: u64) -> Idle {
        let later = SystemTime::now() + Duration::from_secs(seconds);
        is_idle_with(
            wt,
            Duration::from_secs(60),
            &Fake::default(),
            later,
            IdlePolicy::Strict,
        )
    }

    #[test]
    fn old_enough_change_is_not_recent() {
        let (_tmp, wt, _file) = worktree();
        let r = strict_idle_after(&wt, 120);
        assert_eq!(r, Idle::Yes);
    }

    #[test]
    fn change_inside_settle_window_is_recent() {
        let (_tmp, wt, _file) = worktree();
        let r = strict_idle_after(&wt, 30);
        assert_eq!(r, Idle::No(Busy::RecentChange));
    }

    #[test]
    fn modification_time_in_the_future_counts_as_recent() {
        let (_tmp, wt, _file) = worktree();
        let earlier = SystemTime::now() - Duration::from_secs(600);
        let r = is_idle_with(&wt, OLD, &Fake::default(), earlier, IdlePolicy::Strict);
        assert_eq!(r, Idle::No(Busy::RecentChange));
    }

    #[test]
    fn recent_change_deep_in_tree_is_found() {
        let (_tmp, wt, _file) = worktree();
        let sub = wt.join("a").join("b");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("f"), b"1").unwrap();
        let r = strict_idle_after(&wt, 30);
        assert_eq!(r, Idle::No(Busy::RecentChange));
    }

    #[test]
    fn unreadable_subdirectory_is_unknown_not_yes() {
        let (_tmp, wt, _file) = worktree();
        let locked = wt.join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let r = check(&wt, OLD, &Fake::default());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(r, Idle::Unknown(UnknownReason::Permission));
    }

    #[test]
    fn missing_worktree_is_unknown_vanished() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            check(&tmp.path().join("gone"), OLD, &Fake::default()),
            Idle::Unknown(UnknownReason::Vanished)
        );
    }

    #[test]
    fn file_instead_of_directory_is_unknown() {
        let (_tmp, _wt, file) = worktree();
        assert_eq!(
            check(&file, OLD, &Fake::default()),
            Idle::Unknown(UnknownReason::Other)
        );
    }

    // ---- scripted process table ---------------------------------------------------

    #[test]
    fn no_processes_means_yes() {
        let (_tmp, wt, _file) = worktree();
        assert_eq!(check(&wt, OLD, &Fake::default()), Idle::Yes);
    }

    #[test]
    fn process_elsewhere_means_yes() {
        let (tmp, wt, _file) = worktree();
        let other = tmp.path().join("elsewhere");
        fs::create_dir(&other).unwrap();
        let f = fake_one(FakeProc {
            cwd: Some(Ok(Some(vp(&other)))),
            files: Some(Ok(vec![vp(&other.join("f"))])),
        });
        assert_eq!(check(&wt, OLD, &f), Idle::Yes);
    }

    #[test]
    fn sibling_with_same_prefix_is_not_inside() {
        let (tmp, wt, _file) = worktree();
        let sibling = tmp.path().join("wt dir2");
        fs::create_dir(&sibling).unwrap();
        let f = fake_one(FakeProc {
            cwd: Some(Ok(Some(vp(&sibling)))),
            ..Default::default()
        });
        assert_eq!(check(&wt, OLD, &f), Idle::Yes);
    }

    #[test]
    fn process_cwd_above_worktree_is_not_inside() {
        let (tmp, wt, _file) = worktree();
        let f = fake_one(FakeProc {
            cwd: Some(Ok(Some(vp(tmp.path())))),
            ..Default::default()
        });
        assert_eq!(check(&wt, OLD, &f), Idle::Yes);
    }

    #[test]
    fn cwd_inside_is_no() {
        let (_tmp, wt, _file) = worktree();
        let f = fake_one(FakeProc {
            cwd: Some(Ok(Some(vp(&wt)))),
            ..Default::default()
        });
        assert_eq!(check(&wt, OLD, &f), Idle::No(Busy::Cwd { pid: 4242 }));
    }

    #[test]
    fn open_file_inside_is_no() {
        let (_tmp, wt, file) = worktree();
        let f = fake_one(FakeProc {
            files: Some(Ok(vec![vp(&file)])),
            ..Default::default()
        });
        assert_eq!(check(&wt, OLD, &f), Idle::No(Busy::OpenFile { pid: 4242 }));
    }

    #[test]
    fn path_reached_through_a_symlinked_worktree_is_matched() {
        let (tmp, wt, file) = worktree();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&wt, &link).unwrap();
        let f = fake_one(FakeProc {
            files: Some(Ok(vec![vp(&file)])),
            ..Default::default()
        });
        assert_eq!(
            check(&link, OLD, &f),
            Idle::No(Busy::OpenFile { pid: 4242 })
        );
    }

    #[test]
    fn different_letter_case_on_a_case_insensitive_volume_is_matched() {
        let (_tmp, wt, file) = worktree();
        let upper = PathBuf::from(file.to_string_lossy().to_uppercase());
        if !upper.exists() || upper == file {
            return; // case-sensitive volume: the two paths really are different files
        }
        let f = fake_one(FakeProc {
            files: Some(Ok(vec![vp(&upper)])),
            ..Default::default()
        });
        assert_eq!(check(&wt, OLD, &f), Idle::No(Busy::OpenFile { pid: 4242 }));
    }

    #[test]
    fn unreadable_cwd_is_unknown_never_yes() {
        let (_tmp, wt, _file) = worktree();
        let f = fake_one(FakeProc {
            cwd: Some(Err(ProcError::Denied)),
            ..Default::default()
        });
        assert_eq!(
            check(&wt, OLD, &f),
            Idle::Unknown(UnknownReason::Permission)
        );
    }

    #[test]
    fn unreadable_open_files_is_unknown_never_yes() {
        let (_tmp, wt, _file) = worktree();
        let f = fake_one(FakeProc {
            files: Some(Err(ProcError::Denied)),
            ..Default::default()
        });
        assert_eq!(
            check(&wt, OLD, &f),
            Idle::Unknown(UnknownReason::Permission)
        );
    }

    #[test]
    fn failure_to_list_processes_is_unknown() {
        let (_tmp, wt, _file) = worktree();
        let f = Fake {
            list_fails: true,
            ..Default::default()
        };
        assert_eq!(check(&wt, OLD, &f), Idle::Unknown(UnknownReason::Other));
    }

    #[test]
    fn a_failed_snapshot_stays_unknown_until_the_next_batch() {
        let (_tmp, wt, _) = worktree();
        let mut f = Fake {
            list_fails: true,
            ..Default::default()
        };
        let batch = IdleBatch::default();
        let unknown = Idle::Unknown(UnknownReason::Other);
        assert_eq!(batch.check_with(&wt, OLD, IdlePolicy::Strict, &f), unknown);
        f.list_fails = false;
        assert_eq!(batch.check_with(&wt, OLD, LENIENT, &f), unknown);
        assert_eq!(f.lists.get(), 1);
        assert_eq!(
            IdleBatch::default().check_with(&wt, OLD, LENIENT, &f),
            Idle::Yes
        );
    }

    #[test]
    fn a_definite_busy_beats_an_unreadable_process() {
        let (_tmp, wt, _file) = worktree();
        let mut f = Fake::default();
        f.procs.insert(
            1,
            FakeProc {
                cwd: Some(Err(ProcError::Denied)),
                ..Default::default()
            },
        );
        f.procs.insert(
            2,
            FakeProc {
                cwd: Some(Ok(Some(vp(&wt)))),
                ..Default::default()
            },
        );
        assert_eq!(check(&wt, OLD, &f), Idle::No(Busy::Cwd { pid: 2 }));
    }

    #[test]
    fn process_that_exited_mid_scan_is_ignored() {
        let (_tmp, wt, _file) = worktree();
        let f = fake_one(FakeProc {
            cwd: Some(Err(ProcError::Gone)),
            files: Some(Err(ProcError::Gone)),
        });
        assert_eq!(check(&wt, OLD, &f), Idle::Yes);
    }

    #[test]
    fn pid_zero_and_negative_are_skipped() {
        let (_tmp, wt, _file) = worktree();
        let mut f = Fake::default();
        f.procs.insert(
            0,
            FakeProc {
                cwd: Some(Err(ProcError::Denied)),
                ..Default::default()
            },
        );
        assert_eq!(check(&wt, OLD, &f), Idle::Yes);
    }

    // ---- policy and reasons -------------------------------------------------------

    fn proc_denied() -> FakeProc {
        FakeProc {
            cwd: Some(Err(ProcError::Denied)),
            files: Some(Err(ProcError::Denied)),
        }
    }
    fn proc_outside(dir: &Path) -> FakeProc {
        FakeProc {
            cwd: Some(Ok(Some(vp(dir)))),
            files: Some(Ok(vec![])),
        }
    }
    /// A table with one entry per `(pid, proc, owner)`.
    fn table(entries: Vec<(i32, FakeProc, Result<Owner, ProcError>)>) -> Fake {
        let mut f = Fake::default();
        for (pid, p, o) in entries {
            f.procs.insert(pid, p);
            f.owners.insert(pid, o);
        }
        f
    }
    const LENIENT: IdlePolicy = IdlePolicy::IgnoreUnreadableOtherUid;

    #[test]
    fn one_process_snapshot_per_batch_but_each_root_and_policy_is_checked() {
        let (_a, a, _) = worktree();
        let (_b, b, file) = worktree();
        let (_c, c, _) = worktree();
        let held = FakeProc {
            cwd: Some(Ok(Some(vp(&a)))),
            files: Some(Ok(vec![vp(&file)])),
        };
        let mut f = table(vec![(1, held, Ok(uid(ME))), (2, proc_denied(), Ok(uid(0)))]);
        {
            let batch = IdleBatch::default();
            assert_eq!(
                batch.check_with(&a, Duration::from_secs(3600), IdlePolicy::Strict, &f),
                Idle::No(Busy::RecentChange)
            );
            assert_eq!(f.lists.get(), 0);
            let check_batch = |wt: &Path, policy| batch.check_with(wt, OLD, policy, &f);
            assert_eq!(
                check_batch(&a, IdlePolicy::Strict),
                Idle::No(Busy::Cwd { pid: 1 })
            );
            assert_eq!(
                check_batch(&b, LENIENT),
                Idle::No(Busy::OpenFile { pid: 1 })
            );
            assert_eq!(
                check_batch(&c, IdlePolicy::Strict),
                Idle::Unknown(UnknownReason::Permission)
            );
            assert_eq!(check_batch(&c, LENIENT), Idle::Yes);
            assert_eq!(f.lists.get(), 1);
            assert_eq!(f.file_reads.get(), 2);
        }
        f.procs.clear();
        assert_eq!(
            IdleBatch::default().check_with(&a, OLD, IdlePolicy::Strict, &f),
            Idle::Yes
        );
        assert_eq!(f.lists.get(), 2);
    }

    #[test]
    fn one_look_walks_once_for_both_policies() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (_tmp, wt, _file) = worktree();
        for i in 0..3 * PAUSE_EVERY {
            fs::write(wt.join(format!("f{i}")), "x").unwrap();
        }
        let f = table(vec![(2, proc_denied(), Ok(uid(0)))]);
        let pauses = Arc::new(AtomicUsize::new(0));
        let look = |pauses: &Arc<AtomicUsize>| {
            let pauses = Arc::clone(pauses);
            IdleLook::new(Arc::default(), move || {
                pauses.fetch_add(1, Ordering::SeqCst);
            })
        };
        let first = look(&pauses);
        assert_eq!(
            first.check_with(&wt, OLD, IdlePolicy::Strict, &f),
            Idle::Unknown(UnknownReason::Permission)
        );
        let one_walk = pauses.load(Ordering::SeqCst);
        assert!(one_walk >= 3, "{one_walk}");
        assert_eq!(first.check_with(&wt, OLD, LENIENT, &f), Idle::Yes);
        assert_eq!(pauses.load(Ordering::SeqCst), one_walk, "walked again");

        // Another question (a different settle period) is not answered from that walk,
        // and neither is the next look.
        let hour = Duration::from_secs(3600);
        assert_eq!(
            first.check_with(&wt, hour, LENIENT, &f),
            Idle::No(Busy::RecentChange)
        );
        assert_eq!(look(&pauses).check_with(&wt, OLD, LENIENT, &f), Idle::Yes);
        assert_eq!(pauses.load(Ordering::SeqCst), 2 * one_walk);
    }

    #[test]
    fn a_batch_captures_the_process_table_again_once_it_is_old() {
        let f = table(vec![]);
        let batch = IdleBatch::default();
        let start = Instant::now();
        batch.processes(&f, start);
        batch.processes(&f, start + SNAPSHOT_MAX_AGE);
        assert_eq!(f.lists.get(), 1);
        batch.processes(&f, start + SNAPSHOT_MAX_AGE + Duration::from_millis(1));
        assert_eq!(f.lists.get(), 2);
    }

    #[test]
    fn the_default_policy_is_strict() {
        assert_eq!(IdlePolicy::default(), IdlePolicy::Strict);
    }

    #[test]
    fn strict_still_says_unknown_for_an_unreadable_other_uid_process() {
        let (_tmp, wt, _file) = worktree();
        let f = table(vec![(10, proc_denied(), Ok(uid(0)))]);
        assert_eq!(
            check_with(&wt, OLD, &f, IdlePolicy::Strict),
            Idle::Unknown(UnknownReason::Permission)
        );
    }

    #[test]
    fn lenient_ignores_an_unreadable_root_process() {
        let (_tmp, wt, _file) = worktree();
        let f = table(vec![(10, proc_denied(), Ok(uid(0)))]);
        assert_eq!(check_with(&wt, OLD, &f, LENIENT), Idle::Yes);
    }

    #[test]
    fn lenient_ignores_an_unreadable_process_of_another_user() {
        let (_tmp, wt, _file) = worktree();
        let f = table(vec![(10, proc_denied(), Ok(uid(ME + 1)))]);
        assert_eq!(check_with(&wt, OLD, &f, LENIENT), Idle::Yes);
    }

    #[test]
    fn lenient_still_says_unknown_for_an_unreadable_process_of_the_same_uid() {
        let (_tmp, wt, _file) = worktree();
        let f = table(vec![(10, proc_denied(), Ok(uid(ME)))]);
        assert_eq!(
            check_with(&wt, OLD, &f, LENIENT),
            Idle::Unknown(UnknownReason::Permission)
        );
    }

    #[test]
    fn lenient_treats_any_matching_uid_as_ours() {
        // A setuid-style process: effective uid is root but it was started by us (or
        // saved our uid). It is not "another user's" process.
        let (_tmp, wt, _file) = worktree();
        for owner in [
            Owner {
                euid: 0,
                ruid: ME,
                svuid: 0,
            },
            Owner {
                euid: 0,
                ruid: 0,
                svuid: ME,
            },
        ] {
            let f = table(vec![(10, proc_denied(), Ok(owner))]);
            assert_eq!(
                check_with(&wt, OLD, &f, LENIENT),
                Idle::Unknown(UnknownReason::Permission),
                "{owner:?}"
            );
        }
    }

    #[test]
    fn lenient_with_an_unknown_owner_is_unknown() {
        let (_tmp, wt, _file) = worktree();
        let f = table(vec![(10, proc_denied(), Err(ProcError::Denied))]);
        assert_eq!(
            check_with(&wt, OLD, &f, LENIENT),
            Idle::Unknown(UnknownReason::Permission)
        );
        let f = table(vec![(10, proc_denied(), Err(ProcError::Failed))]);
        assert_eq!(
            check_with(&wt, OLD, &f, LENIENT),
            Idle::Unknown(UnknownReason::Permission)
        );
    }

    #[test]
    fn lenient_ignores_a_refused_process_that_exits_before_its_owner_is_read() {
        // Refused at the cwd query, gone by the time the owner is looked up: it holds
        // nothing, exactly like any process that exits mid-scan.
        let (_tmp, wt, _file) = worktree();
        let f = table(vec![(10, proc_denied(), Err(ProcError::Gone))]);
        assert_eq!(check_with(&wt, OLD, &f, LENIENT), Idle::Yes);
    }

    #[test]
    fn lenient_gone_owner_does_not_hide_a_readable_busy_process() {
        let (_tmp, wt, _file) = worktree();
        let mut f = table(vec![(10, proc_denied(), Err(ProcError::Gone))]);
        f.procs.insert(
            11,
            FakeProc {
                cwd: Some(Ok(Some(vp(&wt)))),
                ..Default::default()
            },
        );
        assert_eq!(
            check_with(&wt, OLD, &f, LENIENT),
            Idle::No(Busy::Cwd { pid: 11 })
        );
    }

    #[test]
    fn lenient_does_not_ignore_a_non_permission_failure_of_another_uid() {
        let (_tmp, wt, _file) = worktree();
        let broken = FakeProc {
            cwd: Some(Err(ProcError::Failed)),
            ..Default::default()
        };
        let f = table(vec![(10, broken, Ok(uid(0)))]);
        assert_eq!(
            check_with(&wt, OLD, &f, LENIENT),
            Idle::Unknown(UnknownReason::Other)
        );
    }

    #[test]
    fn mixed_table_strict_vs_lenient() {
        let (tmp, wt, _file) = worktree();
        let elsewhere = tmp.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        let mut f = table(vec![
            (10, proc_outside(&elsewhere), Ok(uid(ME))), // readable, ours
            (11, proc_denied(), Ok(uid(0))),             // unreadable, root
            (12, proc_denied(), Ok(uid(ME + 7))),        // unreadable, another user
        ]);
        assert_eq!(
            check_with(&wt, OLD, &f, IdlePolicy::Strict),
            Idle::Unknown(UnknownReason::Permission)
        );
        assert_eq!(check_with(&wt, OLD, &f, LENIENT), Idle::Yes);

        // One unreadable process of our own uid spoils the lenient answer.
        f.procs.insert(13, proc_denied());
        f.owners.insert(13, Ok(uid(ME)));
        assert_eq!(
            check_with(&wt, OLD, &f, LENIENT),
            Idle::Unknown(UnknownReason::Permission)
        );

        // A definite No still beats everything.
        f.procs.insert(
            14,
            FakeProc {
                cwd: Some(Ok(Some(vp(&wt)))),
                ..Default::default()
            },
        );
        for policy in [IdlePolicy::Strict, LENIENT] {
            assert_eq!(
                check_with(&wt, OLD, &f, policy),
                Idle::No(Busy::Cwd { pid: 14 })
            );
        }
    }

    #[test]
    fn permission_outranks_other_when_both_happened() {
        let (_tmp, wt, _file) = worktree();
        let broken = FakeProc {
            cwd: Some(Err(ProcError::Failed)),
            ..Default::default()
        };
        let f = table(vec![
            (10, broken, Ok(uid(0))),
            (11, proc_denied(), Ok(uid(0))),
        ]);
        assert_eq!(
            check(&wt, OLD, &f),
            Idle::Unknown(UnknownReason::Permission)
        );
    }

    #[test]
    fn real_held_cwd_is_no_under_both_policies() {
        let (_tmp, wt, _file) = worktree();
        let child = Guard(sleeper().current_dir(&wt).spawn().unwrap());
        for policy in [IdlePolicy::Strict, LENIENT] {
            let want = Idle::No(Busy::Cwd { pid: child.pid() });
            let r = eventually(|| is_idle_with_policy(&wt, OLD, policy), |r| *r == want);
            assert_eq!(r, want);
        }
    }

    #[test]
    fn real_untouched_worktree_under_lenient_is_never_no() {
        let (_tmp, wt, _file) = worktree();
        let r = eventually(
            || is_idle_with_policy(&wt, OLD, LENIENT),
            |r| !matches!(r, Idle::No(_)),
        );
        assert!(matches!(r, Idle::Yes | Idle::Unknown(_)), "{r:?}");
    }

    #[test]
    fn real_owner_lookup_reports_this_process_and_launchd() {
        let src = LibprocSource;
        let me = src.owner(std::process::id() as i32).unwrap();
        assert_eq!(me.euid, src.self_uid());
        // launchd runs as root and is readable by anyone.
        assert_eq!(src.owner(1).unwrap().euid, 0);
    }

    #[test]
    fn real_owner_lookup_of_a_missing_process_is_gone() {
        // A child that has exited and been reaped: its pid is free.
        let mut c = Command::new("true").spawn().unwrap();
        let pid = c.id() as i32;
        c.wait().unwrap();
        assert_eq!(LibprocSource.owner(pid), Err(ProcError::Gone));
    }

    #[test]
    fn real_other_uid_processes_can_be_told_apart_from_ours() {
        // Every process the kernel refuses to describe to us must still have a readable
        // owner; otherwise the lenient policy could never apply on this machine.
        let src = LibprocSource;
        for pid in src.pids().unwrap().into_iter().filter(|&p| p > 0) {
            if matches!(src.cwd(pid), Err(ProcError::Denied)) {
                match src.owner(pid) {
                    Ok(_) | Err(ProcError::Gone) => {}
                    Err(e) => panic!("pid {pid}: owner unreadable: {e:?}"),
                }
            }
        }
    }

    // ---- FIX-3: system-agent EPERM -------------------------------------------------

    const SYSTEM: IdlePolicy = IdlePolicy::IgnoreUnreadableOtherUidOrSystem;

    /// One refused process of our own uid with the given `proc_pidpath` answer.
    fn refused_with_exe(exe: Result<PathBuf, ProcError>) -> Fake {
        let mut f = table(vec![(10, proc_denied(), Ok(uid(ME)))]);
        f.exes.insert(10, exe);
        f
    }
    fn exe(p: &str) -> Result<PathBuf, ProcError> {
        Ok(PathBuf::from(p))
    }

    #[test]
    fn system_policy_ignores_a_refused_own_uid_process_under_a_system_path() {
        let (_tmp, wt, _file) = worktree();
        for p in [
            "/usr/libexec/UserEventAgent",
            "/System/Library/CoreServices/fskitd",
            "/System/Library/PrivateFrameworks/X.framework/Versions/A/XPCServices/y",
            "/Library/Apple/System/Library/CoreServices/z",
            "/sbin/launchd",
            "/bin/sh",
            "/usr/sbin/cfprefsd",
        ] {
            let f = refused_with_exe(exe(p));
            assert_eq!(check_with(&wt, OLD, &f, SYSTEM), Idle::Yes, "{p}");
        }
    }

    #[test]
    fn existing_policies_still_block_on_a_refused_own_uid_system_process() {
        let (_tmp, wt, _file) = worktree();
        let f = refused_with_exe(exe("/usr/libexec/UserEventAgent"));
        for policy in [IdlePolicy::Strict, LENIENT] {
            assert_eq!(
                check_with(&wt, OLD, &f, policy),
                Idle::Unknown(UnknownReason::Permission),
                "{policy:?}"
            );
        }
    }

    #[test]
    fn system_policy_blocks_when_the_path_cannot_be_obtained() {
        let (_tmp, wt, _file) = worktree();
        for e in [ProcError::Denied, ProcError::Failed] {
            let f = refused_with_exe(Err(e));
            assert_eq!(
                check_with(&wt, OLD, &f, SYSTEM),
                Idle::Unknown(UnknownReason::Permission),
                "{e:?}"
            );
        }
    }

    #[test]
    fn system_policy_blocks_on_a_path_outside_the_allow_list() {
        let (_tmp, wt, _file) = worktree();
        for p in [
            "/Applications/Some.app/Contents/MacOS/Some",
            "/Users/me/bin/agent",
            "/opt/homebrew/bin/agent",
            "/usr/local/bin/agent",
            "/System/Volumes/Data/Users/me/agent",
            "/private/tmp/agent",
            "/tmp/agent",
            "/Library/Foo/agent",
            "/Library/Apple2/agent",
            "/usrx/agent",
            "/Systemx/agent",
            "/usr/../Users/me/agent",
            "usr/bin/agent",
            "",
        ] {
            let f = refused_with_exe(exe(p));
            assert_eq!(
                check_with(&wt, OLD, &f, SYSTEM),
                Idle::Unknown(UnknownReason::Permission),
                "{p:?}"
            );
        }
    }

    #[test]
    fn system_policy_does_not_hide_a_non_permission_failure() {
        let (_tmp, wt, _file) = worktree();
        let broken = FakeProc {
            cwd: Some(Err(ProcError::Failed)),
            ..Default::default()
        };
        let mut f = table(vec![(10, broken, Ok(uid(ME)))]);
        f.exes.insert(10, exe("/usr/libexec/UserEventAgent"));
        assert_eq!(
            check_with(&wt, OLD, &f, SYSTEM),
            Idle::Unknown(UnknownReason::Other)
        );
    }

    #[test]
    fn system_policy_keeps_the_other_uid_rule() {
        let (_tmp, wt, _file) = worktree();
        let f = table(vec![(10, proc_denied(), Ok(uid(0)))]);
        assert_eq!(check_with(&wt, OLD, &f, SYSTEM), Idle::Yes);
    }

    #[test]
    fn system_policy_readable_holders_still_block() {
        let (_tmp, wt, file) = worktree();
        let mut f = refused_with_exe(exe("/usr/libexec/UserEventAgent"));
        f.procs.insert(
            11,
            FakeProc {
                cwd: Some(Ok(Some(vp(&wt)))),
                ..Default::default()
            },
        );
        assert_eq!(
            check_with(&wt, OLD, &f, SYSTEM),
            Idle::No(Busy::Cwd { pid: 11 })
        );
        f.procs.insert(
            11,
            FakeProc {
                files: Some(Ok(vec![vp(&file)])),
                ..Default::default()
            },
        );
        assert_eq!(
            check_with(&wt, OLD, &f, SYSTEM),
            Idle::No(Busy::OpenFile { pid: 11 })
        );
    }

    #[test]
    fn system_policy_one_unlisted_refusal_spoils_the_answer() {
        let (_tmp, wt, _file) = worktree();
        let mut f = refused_with_exe(exe("/usr/libexec/UserEventAgent"));
        f.procs.insert(12, proc_denied());
        f.owners.insert(12, Ok(uid(ME)));
        f.exes.insert(12, exe("/Users/me/agent"));
        assert_eq!(
            check_with(&wt, OLD, &f, SYSTEM),
            Idle::Unknown(UnknownReason::Permission)
        );
    }

    #[test]
    fn system_policy_ignores_an_unresolvable_path_held_by_a_system_process_only() {
        // A readable process holds a path in a directory this uid cannot examine.
        let (tmp, wt, _file) = worktree();
        let locked = tmp.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::write(locked.join("f"), b"x").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let holder = || FakeProc {
            files: Some(Ok(vec![vp(&locked.join("f"))])),
            ..Default::default()
        };
        let mut f = table(vec![(10, holder(), Ok(uid(ME)))]);
        f.exes
            .insert(10, exe("/System/Library/PrivateFrameworks/X/agent"));
        let seen = (
            check_with(&wt, OLD, &f, SYSTEM),
            check_with(&wt, OLD, &f, LENIENT),
        );
        f.exes.insert(10, exe("/Users/me/agent"));
        let user_proc = check_with(&wt, OLD, &f, SYSTEM);
        f.exes.insert(10, Err(ProcError::Failed));
        let no_path = check_with(&wt, OLD, &f, SYSTEM);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(seen.0, Idle::Yes);
        assert_eq!(seen.1, Idle::Unknown(UnknownReason::Permission));
        assert_eq!(user_proc, Idle::Unknown(UnknownReason::Permission));
        assert_eq!(no_path, Idle::Unknown(UnknownReason::Permission));
    }

    #[test]
    fn system_exe_allow_list_is_short_and_fixed() {
        assert_eq!(
            SYSTEM_EXE_PREFIXES,
            [
                "/System",
                "/usr",
                "/sbin",
                "/bin",
                "/Library/Apple",
                "/System/Library"
            ]
        );
        assert!(!is_system_exe(Path::new("/usr/local/bin/x")));
        assert!(is_system_exe(Path::new("/usr/bin/x")));
    }

    // ---- FIX-3: real scan on this host (no injected process table) -----------------

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }

    #[test]
    fn real_scan_judges_an_empty_temp_dir_idle_under_the_system_policy() {
        let tmp = tempfile::tempdir().unwrap();
        let r = eventually(
            || is_idle_with_policy(tmp.path(), OLD, SYSTEM),
            |r| *r == Idle::Yes,
        );
        assert_eq!(r, Idle::Yes);
    }

    #[test]
    fn real_scan_judges_a_clean_fresh_git_worktree_idle_under_the_system_policy() {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("main");
        fs::create_dir(&main).unwrap();
        git(&main, &["init", "-q", "-b", "main"]);
        fs::write(main.join("a.txt"), b"x").unwrap();
        git(&main, &["add", "a.txt"]);
        git(&main, &["commit", "-q", "-m", "init"]);
        let wt = tmp.path().join("wt");
        git(
            &main,
            &["worktree", "add", "-q", "-b", "topic", wt.to_str().unwrap()],
        );
        let r = eventually(
            || is_idle_with_policy(&wt, OLD, SYSTEM),
            |r| *r == Idle::Yes,
        );
        assert_eq!(r, Idle::Yes);
    }

    #[test]
    fn real_scan_judges_a_dir_held_as_cwd_by_a_child_busy_under_the_system_policy() {
        let tmp = tempfile::tempdir().unwrap();
        let child = Guard(sleeper().current_dir(tmp.path()).spawn().unwrap());
        let want = Idle::No(Busy::Cwd { pid: child.pid() });
        let r = eventually(
            || is_idle_with_policy(tmp.path(), OLD, SYSTEM),
            |r| *r == want,
        );
        assert_eq!(r, want);
    }

    #[test]
    fn real_exe_path_of_this_process_and_launchd() {
        let src = LibprocSource;
        let me = src.exe_path(std::process::id() as i32).unwrap();
        assert_eq!(me, std::env::current_exe().unwrap().canonicalize().unwrap());
        assert!(is_system_exe(&src.exe_path(1).unwrap()));
        assert!(
            !is_system_exe(&me),
            "a cargo test binary is not a system path"
        );
    }

    #[test]
    fn real_exe_path_of_a_missing_process_is_gone() {
        let mut c = Command::new("true").spawn().unwrap();
        let pid = c.id() as i32;
        c.wait().unwrap();
        assert_eq!(LibprocSource.exe_path(pid), Err(ProcError::Gone));
    }

    #[test]
    fn libproc_file_info_layout_matches_the_c_header() {
        assert_eq!(std::mem::size_of::<VnodeFdInfoWithPath>(), 1200);
    }
}
