//! Reversible re-share (backlog item 1.10).
//!
//! Turns a private duplicate of a file back into a clone of an identical base
//! file, without ever being able to lose a write. This is the clone backend's
//! answer to restores and rewrites that allocate new blocks (design: "Re-sharing
//! on clones"). It never runs on a busy worktree and it keeps the original until
//! the result has been checked.
//!
//! # Protocol, per batch of files in one worktree
//!
//! 1. **Gate.** The idle check ([`IdleCheck`], by default the strict
//!    [`idle::is_idle`] detector) must say `Yes` for the worktree with the
//!    configured settle period. `No` is `NotIdle`, `Unknown` is `IdleUnknown`,
//!    and nothing is touched.
//! 2. **Prepare, per file.** The file must be a regular, singly linked file
//!    owned by us, with no extended attributes or flags, still equal to the
//!    caller's [`Expectation`], not already sharing extents with a base, and not
//!    transformed by Git attributes or config. It is hashed (Git blob id), and
//!    a verified clone ([`clone_file`]) of an identical file in another checkout
//!    of the repository is made into a temp file *in the same directory*. The
//!    temp file gets the original's permission bits and mtime, so build tools
//!    see no edit.
//! 3. **Swap.** `renameatx_np(RENAME_SWAP)` exchanges the temp file and the
//!    original atomically. The original is kept, under the temp name. Its state
//!    is re-read at once: if it is not the file that was observed (a writer got
//!    in between the last check and the swap), the swap is undone on the spot.
//! 4. **Grace.** One wait for the whole batch.
//! 5. **Check, per file.** One scan of every process's open files and
//!    writable file mappings (libproc, matching by device and inode, so
//!    renames and names do not matter) says who holds the original and who
//!    holds the new copy. Then the
//!    original's size, mtime and ctime and the new copy's identity and stat data
//!    are compared with what they were right after the swap:
//!
//!    | original changed | new copy changed | action |
//!    |---|---|---|
//!    | no, and not held | no | delete the original (after one last stat check). `Shared` |
//!    | yes, or held | no | swap back; the new copy is deleted only if a fresh scan shows nobody holds it and it is unchanged, otherwise it is kept aside as a conflict copy under `<state>/conflicts/<op>/` |
//!    | no, not held | yes (edited, replaced, deleted) | drop the original, which is a stale duplicate. `ChangedDuringSwap` |
//!    | no, held | yes | keep the original aside as a conflict copy under `<state>/conflicts/<op>/` |
//!    | yes | deleted | put the original back. `ChangedDuringSwap` |
//!    | yes | yes | **conflict**: the newer copy (by mtime) stays at the path, the other is kept aside as `<state>/conflicts/<op>/<idx>-<name>` (`<state>` is `<common>/tadpole`), and `Conflict` is reported |
//!
//!    A scan that could not see everything (a process of this user that libproc
//!    refused to describe) counts every file as held. Processes of other users
//!    are not counted: they cannot write files only we can write.
//!
//! The rule behind the table: a file is unlinked only when its contents are
//! known to exist elsewhere or to be unreferenced, and when nobody can still be
//! holding it. Anything else is kept beside the path, named, and reported.
//!
//! Why no write can be lost: a writer that opened the original before the swap
//! still holds it at step 5, so the scan sees it and the original is not
//! deleted; one that wrote and closed changed size, mtime or ctime; one that
//! opens the path after the swap gets the new copy, and a held new copy is never
//! deleted either. The original is deleted only after the scan and a final stat
//! while its name is hidden, so nobody can open it afresh. Everything unlinked
//! is identified by inode first.
//!
//! A writable shared mapping counts as a holder even after its descriptor is
//! closed: a store through it changes no size, mtime or ctime until much later
//! and would otherwise land in the deleted original (the idle detector, item
//! 1.9, documents that limit for itself; the scan here closes it for the swap).
//! Walking every address space is the expensive part, so the processes are
//! inspected on several threads.
//!
//! What it cannot see: a process the kernel will not describe (counted as
//! unreadable: held under the strict policy, ignored under the lenient one), a
//! root or other-user process writing through permissions, and clock tampering.
//!
//! On a stock Mac (E18, `docs/gates/evidence/e18.md`): every process of this
//! user could be listed and every address space of this user could be walked, so
//! a writable mapping in a same-user process is seen. What the kernel refuses is
//! individual file descriptors of a few same-user system agents (62 descriptors
//! in 7 processes in the recorded run), which is why the strict scan is
//! inconclusive on that machine and the default answers `IdleUnknown`. Under
//! the lenient policy a mapping held by a process the scan cannot describe is a
//! lost write (`blind_spot_lenient_policy_loses_a_store_from_a_process_the_scan_cannot_describe`).
//! The lenient policy is for tests; nothing outside them uses it.
//!
//! # After a crash
//!
//! Each batch is journaled as `swap` and `verify` steps (`Intent`, then `Done`)
//! and has an operation record (`kind` `reshare`) that makes the view `Pending`.
//! A crash leaves, per file, either the original in place, or the new copy at
//! the path with the original beside it as `.tadpole-swap-<op>-<n>`. Both hold
//! all the data. Rolling forward or back is item 1.11.
//!
//! No file contents are logged or returned.

use std::collections::{HashMap, HashSet};
use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::macos::fs::MetadataExt as MacMetadataExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sha1::{Digest, Sha1};
use sha2::Sha256;

use crate::clone::backend::{extents, overlap_bytes, span_bytes, FileJournal};
use crate::clone::idle::{self, Idle, IdlePolicy};
use crate::clone::primitive::{clone_file, BlobExpect, CloneError, Dir, Oid};
use crate::git::{Attr, AttrEntry};
use crate::types::{BackendError, Expectation, JournalState, OpId, SkipReason};

/// Timing of a re-share. Defaults are starting points, not product targets:
/// numeric targets are fixed before a measurement run, not here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReshareConfig {
    /// Nothing in the worktree may have changed for this long before a swap.
    pub settle: Duration,
    /// How long a swapped original is kept before it is checked and deleted.
    pub grace: Duration,
    /// Lenient policy for the per-file scan of open files: ignore open files
    /// the kernel will not describe (permission) instead of treating them as
    /// possibly ours. Strict (`false`) is the default; it matches the idle
    /// detector's "unknown is never yes". On a normal Mac some system agents
    /// of the same user hold files in protected cache directories, so strict
    /// refuses to hold anything as certainly idle there.
    pub ignore_unreadable: bool,
}

impl Default for ReshareConfig {
    fn default() -> Self {
        Self {
            settle: Duration::from_secs(5),
            grace: Duration::from_secs(2),
            ignore_unreadable: false,
        }
    }
}

/// Answers whether a worktree is idle, given the settle period. Injectable so a
/// policy (strict, or lenient about unreadable processes) is chosen by the
/// caller, and so tests can drive the window deterministically.
pub type IdleCheck = Arc<dyn Fn(&Path, Duration) -> Idle + Send + Sync>;

/// The strict detector: an unreadable process makes the answer `Unknown`.
pub fn strict_idle() -> IdleCheck {
    Arc::new(idle::is_idle)
}

/// The detector with [`IdlePolicy::IgnoreUnreadableOtherUid`]: processes of
/// other users that libproc refuses to describe are ignored. Meant for this
/// module, which has its own later safety net (the per-file scan and the stat
/// checks).
pub fn lenient_idle() -> IdleCheck {
    Arc::new(|wt, settle| {
        idle::is_idle_with_policy(wt, settle, IdlePolicy::IgnoreUnreadableOtherUid)
    })
}

/// Points inside a run where tests act as a concurrent writer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    /// The verified temp copy exists; the swap has not happened.
    BeforeSwap,
    /// The exchange has happened; nothing has been read about it yet.
    AfterRename,
    /// Just after the swap of one file.
    AfterSwap,
    /// Every check passed; the original is about to be deleted.
    BeforeUnlink,
}

/// One file to try.
pub(crate) struct Job {
    pub rel: PathBuf,
    pub expect: Expectation,
    /// The repository uses SHA-256 object ids.
    pub sha256: bool,
}

#[derive(Debug)]
pub(crate) enum Outcome {
    Shared(u64),
    Skipped(SkipReason),
    /// Both copies changed. Holds the path at which the newer one stays.
    Conflict(PathBuf),
    Failed(BackendError),
}

pub(crate) struct Env<'a> {
    pub wt: &'a Path,
    /// `<common>/tadpole`: where kept originals and conflict copies live, out
    /// of reach of anything that sweeps the worktree.
    pub state: &'a Path,
    pub cfg: ReshareConfig,
    pub idle: &'a IdleCheck,
    pub journal: &'a FileJournal,
    pub op: &'a OpId,
    pub hook: &'a dyn Fn(Phase, &Path),
    /// Who holds which files. The real scan, or a fake in tests.
    pub scan: &'a dyn Fn(&HashSet<FileId>, bool) -> HolderScan,
}

/// Attributes that decide whether a checkout writes different bytes than the
/// blob holds. Same set the eligibility engine reads.
pub(crate) const CHECKOUT_ATTRS: [&str; 5] =
    ["text", "eol", "filter", "ident", "working-tree-encoding"];

/// Paths among `attrs` whose checkout is transformed. Mirrors the eligibility
/// engine's rule: a filter, `ident`, an encoding, or an `eol` other than `lf`
/// unless the file is binary. Plain `text` and `text=auto` write the blob
/// unchanged.
pub(crate) fn transformed_paths(attrs: &[AttrEntry]) -> HashSet<PathBuf> {
    #[derive(Default)]
    struct Seen {
        text: Option<Attr>,
        eol: Option<Attr>,
        filter: Option<Attr>,
        ident: Option<Attr>,
        encoding: Option<Attr>,
    }
    let mut by: HashMap<&Path, Seen> = HashMap::new();
    for a in attrs {
        let slot = by.entry(a.path.as_path()).or_default();
        let v = Some(a.value.clone());
        match a.attr.as_str() {
            "text" => slot.text = v,
            "eol" => slot.eol = v,
            "filter" => slot.filter = v,
            "ident" => slot.ident = v,
            "working-tree-encoding" => slot.encoding = v,
            _ => {}
        }
    }
    by.into_iter()
        .filter(|(_, s)| {
            let un = Attr::Unspecified;
            let get = |x: &Option<Attr>| x.clone().unwrap_or_else(|| un.clone());
            let (text, eol) = (get(&s.text), get(&s.eol));
            let filter = matches!(get(&s.filter), Attr::Set | Attr::Value(_));
            let ident = get(&s.ident) == Attr::Set;
            let encoding = matches!(get(&s.encoding), Attr::Set | Attr::Value(_));
            let eol = match eol {
                Attr::Value(v) => v != "lf" && text != Attr::Unset,
                Attr::Set => text != Attr::Unset,
                Attr::Unset | Attr::Unspecified => false,
            };
            filter || ident || encoding || eol
        })
        .map(|(p, _)| p.to_path_buf())
        .collect()
}

// ---------------------------------------------------------------------------
// Small file-system helpers
// ---------------------------------------------------------------------------

/// What `lstat` says about a path, enough to tell whether it is the same file in
/// the same state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Snap {
    dev: u64,
    ino: u64,
    regular: bool,
    size: u64,
    mtime_ns: i64,
    ctime_ns: i64,
}

fn snap_of(m: &fs::Metadata) -> Snap {
    Snap {
        dev: m.dev(),
        ino: m.ino(),
        regular: m.is_file(),
        size: m.len(),
        mtime_ns: m.mtime() * 1_000_000_000 + m.mtime_nsec(),
        ctime_ns: m.ctime() * 1_000_000_000 + m.ctime_nsec(),
    }
}

fn snap(path: &Path) -> Option<Snap> {
    fs::symlink_metadata(path).ok().map(|m| snap_of(&m))
}

fn cstr(s: &OsStr) -> io::Result<CString> {
    CString::new(s.as_bytes()).map_err(|_| io::ErrorKind::InvalidInput.into())
}

/// An open directory used for the renames and unlinks of one file. Opened
/// without following symlinks and checked against the directory's identity
/// recorded when the work began, so a replaced or moved directory is refused.
/// Short-lived: the idle detector counts our own descriptors, so none is held
/// across a grace period.
struct DirFd(OwnedFd);

impl DirFd {
    fn open(path: &Path, id: (u64, u64)) -> io::Result<Self> {
        let c = cstr(path.as_os_str())?;
        // SAFETY: valid NUL-terminated path.
        let fd = unsafe {
            libc::open(
                c.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: fresh descriptor we own.
        let owned = unsafe { OwnedFd::from_raw_fd(fd) };
        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: valid descriptor and out pointer.
        if unsafe { libc::fstat(owned.as_raw_fd(), st.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: fstat succeeded.
        let st = unsafe { st.assume_init() };
        if (st.st_dev as u64, st.st_ino) != id {
            return Err(io::Error::other("directory was replaced"));
        }
        Ok(Self(owned))
    }

    /// `renameatx_np` from a name in this directory to a name in `to_dir`.
    fn rename_to(
        &self,
        from: &OsStr,
        to_dir: &DirFd,
        to: &OsStr,
        flags: libc::c_uint,
    ) -> io::Result<()> {
        let (f, t) = (cstr(from)?, cstr(to)?);
        // SAFETY: valid descriptors and NUL-terminated names.
        let rc = unsafe {
            libc::renameatx_np(
                self.0.as_raw_fd(),
                f.as_ptr(),
                to_dir.0.as_raw_fd(),
                t.as_ptr(),
                flags,
            )
        };
        if rc == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// Atomically exchanges a name here with a name in `other` (same volume).
    fn swap_with(&self, a: &OsStr, other: &DirFd, b: &OsStr) -> io::Result<()> {
        self.rename_to(a, other, b, libc::RENAME_SWAP)
    }

    /// Moves a name to `to_dir`, refusing to replace an existing name.
    fn move_excl(&self, from: &OsStr, to_dir: &DirFd, to: &OsStr) -> io::Result<()> {
        self.rename_to(from, to_dir, to, libc::RENAME_EXCL)
    }

    fn unlink(&self, name: &OsStr) -> io::Result<()> {
        let n = cstr(name)?;
        // SAFETY: valid descriptor and NUL-terminated name.
        if unsafe { libc::unlinkat(self.0.as_raw_fd(), n.as_ptr(), 0) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

/// Extended attributes of `path` (not following a final symlink), sorted by
/// name. `None` if they cannot be read.
fn xattrs(path: &Path) -> Option<Vec<(Vec<u8>, Vec<u8>)>> {
    let c = cstr(path.as_os_str()).ok()?;
    let opt = libc::XATTR_NOFOLLOW;
    // SAFETY: valid path; a null buffer with size 0 asks for the needed size.
    let need = unsafe { libc::listxattr(c.as_ptr(), std::ptr::null_mut(), 0, opt) };
    if need < 0 {
        return None;
    }
    if need == 0 {
        return Some(Vec::new());
    }
    let mut names = vec![0u8; need as usize];
    // SAFETY: `names` has `need` writable bytes.
    let got = unsafe { libc::listxattr(c.as_ptr(), names.as_mut_ptr().cast(), names.len(), opt) };
    if got < 0 {
        return None;
    }
    names.truncate(got as usize);
    let mut out = Vec::new();
    for name in names.split(|b| *b == 0).filter(|n| !n.is_empty()) {
        let n = CString::new(name).ok()?;
        // SAFETY: valid path and name; null buffer asks for the size.
        let len =
            unsafe { libc::getxattr(c.as_ptr(), n.as_ptr(), std::ptr::null_mut(), 0, 0, opt) };
        if len < 0 {
            return None;
        }
        let mut value = vec![0u8; len as usize];
        // SAFETY: `value` has `len` writable bytes.
        let got = unsafe {
            libc::getxattr(
                c.as_ptr(),
                n.as_ptr(),
                value.as_mut_ptr().cast(),
                value.len(),
                0,
                opt,
            )
        };
        if got < 0 || got as usize != value.len() {
            return None;
        }
        out.push((name.to_vec(), value));
    }
    out.sort();
    Some(out)
}

/// Makes the extended attributes of `to` exactly those of `from`: a clone
/// carries the base file's, the swapped-in file must carry the original's.
/// Verified by reading them back.
fn copy_xattrs(from: &Path, to: &Path) -> io::Result<()> {
    let want = xattrs(from).ok_or_else(|| io::Error::other("cannot read extended attributes"))?;
    let have = xattrs(to).ok_or_else(|| io::Error::other("cannot read extended attributes"))?;
    if want == have {
        return Ok(());
    }
    let c = cstr(to.as_os_str())?;
    let opt = libc::XATTR_NOFOLLOW;
    for (name, _) in &have {
        let n =
            CString::new(name.clone()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        // SAFETY: valid path and name.
        if unsafe { libc::removexattr(c.as_ptr(), n.as_ptr(), opt) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    for (name, value) in &want {
        let n =
            CString::new(name.clone()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        // SAFETY: `value` is readable for its length.
        let rc = unsafe {
            libc::setxattr(
                c.as_ptr(),
                n.as_ptr(),
                value.as_ptr().cast(),
                value.len(),
                0,
                opt,
            )
        };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    if xattrs(to).as_ref() == Some(&want) {
        Ok(())
    } else {
        Err(io::Error::other("extended attributes differ after copy"))
    }
}

fn blob_oid(path: &Path, size: u64, sha256: bool) -> io::Result<Oid> {
    let mut f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)?;
    let header = format!("blob {size}\0");
    enum H {
        One(Sha1),
        Two(Sha256),
    }
    let mut h = if sha256 {
        let mut x = Sha256::new();
        x.update(header.as_bytes());
        H::Two(x)
    } else {
        let mut x = Sha1::new();
        x.update(header.as_bytes());
        H::One(x)
    };
    let mut buf = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        let n = match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        total += n as u64;
        match &mut h {
            H::One(x) => x.update(&buf[..n]),
            H::Two(x) => x.update(&buf[..n]),
        }
    }
    if total != size {
        return Err(io::Error::other("size changed while hashing"));
    }
    Ok(match h {
        H::One(x) => Oid::Sha1(x.finalize().into()),
        H::Two(x) => Oid::Sha256(x.finalize().into()),
    })
}

/// Gives the temp file the original's permission bits, times and extended
/// attributes.
fn copy_attributes(tmp: &Path, original: &Path, from: &fs::Metadata) -> io::Result<()> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(tmp)?;
    let fd = f.as_raw_fd();
    // SAFETY: valid descriptor.
    if unsafe { libc::fchmod(fd, (from.mode() & 0o7777) as libc::mode_t) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // The group too: a clone is created with the directory's group.
    // SAFETY: valid descriptor; an owner of u32::MAX (-1) is left unchanged.
    if unsafe { libc::fchown(fd, u32::MAX, from.gid()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let times = [
        libc::timespec {
            tv_sec: from.atime(),
            tv_nsec: from.atime_nsec(),
        },
        libc::timespec {
            tv_sec: from.mtime(),
            tv_nsec: from.mtime_nsec(),
        },
    ];
    // SAFETY: valid descriptor and a two-element timespec array.
    if unsafe { libc::futimens(fd, times.as_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    copy_xattrs(original, tmp)
}

fn io_failed(context: &str, e: &io::Error) -> Outcome {
    Outcome::Failed(
        if matches!(e.raw_os_error(), Some(libc::ENOSPC | libc::EDQUOT)) {
            BackendError::NoSpace
        } else {
            BackendError::Io {
                kind: e.kind(),
                context: context.to_owned(),
            }
        },
    )
}

// ---------------------------------------------------------------------------
// Who holds which file open
// ---------------------------------------------------------------------------

/// `struct proc_fileinfo` from `<sys/proc_info.h>`.
#[repr(C)]
struct ProcFileInfo {
    _openflags: u32,
    _status: u32,
    _offset: i64,
    _type: i32,
    _guardflags: u32,
}

/// `struct vnode_fdinfo` from `<sys/proc_info.h>` (not in `libc`): the
/// identity of an open vnode, without its path. The path flavor needs access to
/// the path, which the kernel refuses for files inside other apps' protected
/// containers; identity is all this scan needs.
#[repr(C)]
struct VnodeFdInfo {
    _pfi: ProcFileInfo,
    pvi: libc::vnode_info,
}

const PROC_ALL_PIDS: u32 = 1;
const PROC_PIDFDVNODEINFO: libc::c_int = 1;

/// Device and inode: how the scan names a file.
pub(crate) type FileId = (u32, u64);

fn file_id(s: &Snap) -> FileId {
    (s.dev as u32, s.ino)
}

/// Result of one scan of all processes' open files.
pub(crate) struct HolderScan {
    pub(crate) held: HashSet<FileId>,
    /// The scan failed for a reason other than permission (the process list, a
    /// listing that errored): nothing can be said about any file.
    pub(crate) broken: bool,
    /// Open files the kernel refused to describe (permission). They belong to
    /// processes of this user in protected locations, or to processes of
    /// others; the scan cannot tell whether one is ours.
    pub(crate) unreadable: usize,
    /// The policy: count unreadable files as not ours (lenient) or as possibly
    /// ours (strict, the default).
    pub(crate) ignore_unreadable: bool,
}

impl HolderScan {
    /// The scan cannot say who holds what: it broke, or it met files it may not
    /// look at and the policy is strict.
    pub(crate) fn inconclusive(&self) -> bool {
        self.broken || (self.unreadable > 0 && !self.ignore_unreadable)
    }

    /// Is the file possibly open somewhere?
    fn holds(&self, s: &Snap) -> bool {
        self.inconclusive() || self.held.contains(&file_id(s))
    }
}

fn libproc_errno() -> i32 {
    io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

fn clear_errno() {
    // SAFETY: `__error` returns the calling thread's errno slot, always valid.
    unsafe { *libc::__error() = 0 };
}

/// Lists the open files of `pid`. `Ok(None)`: the process vanished.
fn list_fds(pid: i32) -> Result<Option<Vec<libc::proc_fdinfo>>, i32> {
    let entry = std::mem::size_of::<libc::proc_fdinfo>();
    clear_errno();
    // SAFETY: a null buffer with size 0 asks for the required size only.
    let mut need =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
    for _ in 0..4 {
        if need < 0 || (need == 0 && libproc_errno() != 0) {
            let e = libproc_errno();
            return if e == libc::ESRCH { Ok(None) } else { Err(e) };
        }
        if need == 0 {
            return Ok(Some(Vec::new()));
        }
        let slots = need as usize / entry + 32;
        // SAFETY: proc_fdinfo is plain data; all-zero is valid.
        let mut buf: Vec<libc::proc_fdinfo> =
            (0..slots).map(|_| unsafe { std::mem::zeroed() }).collect();
        clear_errno();
        // SAFETY: `buf` is `slots * entry` writable bytes and that is the size passed.
        let got = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDLISTFDS,
                0,
                buf.as_mut_ptr().cast(),
                (slots * entry) as libc::c_int,
            )
        };
        if got < 0 || (got == 0 && libproc_errno() != 0) {
            let e = libproc_errno();
            return if e == libc::ESRCH { Ok(None) } else { Err(e) };
        }
        let count = got as usize / entry;
        if count < slots {
            buf.truncate(count);
            return Ok(Some(buf));
        }
        need = got.saturating_mul(2);
    }
    Err(libc::EIO)
}

/// Owner of `pid`, if libproc will say. The short form of the process info is
/// readable for processes of other users, where the full one is not.
fn owner_of(pid: i32) -> Option<u32> {
    // SAFETY: proc_bsdshortinfo is plain data; all-zero is valid.
    let mut info: libc::proc_bsdshortinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdshortinfo>() as libc::c_int;
    // SAFETY: `info` is `size` writable bytes.
    let got = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDT_SHORTBSDINFO,
            0,
            (&raw mut info).cast(),
            size,
        )
    };
    (got == size).then_some(info.pbsi_uid)
}

/// `struct proc_regioninfo` from `<sys/proc_info.h>` (not in `libc`).
#[repr(C)]
struct ProcRegionInfo {
    _protection: u32,
    max_protection: u32,
    _inheritance: u32,
    _flags: u32,
    _offset: u64,
    _behavior: u32,
    _user_wired_count: u32,
    _user_tag: u32,
    _pages_resident: u32,
    _pages_shared_now_private: u32,
    _pages_swapped_out: u32,
    _pages_dirtied: u32,
    _ref_count: u32,
    _shadow_depth: u32,
    _share_mode: u32,
    _private_pages_resident: u32,
    _shared_pages_resident: u32,
    _obj_id: u32,
    _depth: u32,
    address: u64,
    size: u64,
}

/// `struct proc_regionwithpathinfo` (1272 bytes), asserted below.
#[repr(C)]
struct RegionWithPath {
    pri: ProcRegionInfo,
    vip: libc::vnode_info_path,
}

const _: () = assert!(std::mem::size_of::<ProcRegionInfo>() == 96);
const _: () = assert!(std::mem::size_of::<RegionWithPath>() == 1272);

const PROC_PIDREGIONPATHINFO: libc::c_int = 8;
/// `VM_PROT_WRITE`.
const VM_PROT_WRITE: u32 = 0x2;

/// What one process contributed to a scan.
#[derive(Default)]
struct PidScan {
    held: Vec<FileId>,
    unreadable: usize,
    broken: bool,
}

/// Open files and file mappings of one process, restricted to `ids`.
///
/// A file mapped writable and shared keeps working after its descriptor is
/// closed and after the file is unlinked, and a store through it changes no
/// size, mtime or ctime until much later. Such a mapping is a holder like an
/// open descriptor. Read-only mappings only ever read the bytes the clone also
/// has, and are ignored.
fn scan_pid(pid: i32, ids: &HashSet<FileId>, me: u32) -> PidScan {
    let mut out = PidScan::default();
    let fds = match list_fds(pid) {
        Ok(Some(f)) => f,
        Ok(None) => return out,
        Err(e) => {
            // Another user's process cannot write files only we can write.
            if owner_of(pid).is_none_or(|uid| uid == me) {
                if matches!(e, libc::EPERM | libc::EACCES) {
                    out.unreadable += 1;
                } else {
                    out.broken = true;
                }
            }
            return out;
        }
    };
    for fd in fds
        .iter()
        .filter(|f| f.proc_fdtype == libc::PROX_FDTYPE_VNODE as u32)
    {
        // SAFETY: plain data; all-zero is valid.
        let mut info: VnodeFdInfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<VnodeFdInfo>() as libc::c_int;
        clear_errno();
        // SAFETY: `info` is `size` writable bytes.
        let got = unsafe {
            libc::proc_pidfdinfo(
                pid,
                fd.proc_fd,
                PROC_PIDFDVNODEINFO,
                (&raw mut info).cast(),
                size,
            )
        };
        if got != size {
            match libproc_errno() {
                // Closed since the list was taken, or the process left.
                libc::EBADF | libc::ENOENT | libc::ESRCH => {}
                libc::EPERM | libc::EACCES => out.unreadable += 1,
                _ => out.broken = true,
            }
            continue;
        }
        let id = (info.pvi.vi_stat.vst_dev, info.pvi.vi_stat.vst_ino);
        if ids.contains(&id) {
            out.held.push(id);
        }
    }

    // Mappings: walk the address space region by region.
    let mut addr: u64 = 0;
    loop {
        // SAFETY: plain data; all-zero is valid.
        let mut info: RegionWithPath = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<RegionWithPath>() as libc::c_int;
        clear_errno();
        // SAFETY: `info` is `size` writable bytes.
        let got = unsafe {
            libc::proc_pidinfo(
                pid,
                PROC_PIDREGIONPATHINFO,
                addr,
                (&raw mut info).cast(),
                size,
            )
        };
        if got != size {
            // No more regions, or the process left. Permission is the one
            // failure that says "there may be mappings I cannot see".
            if matches!(libproc_errno(), libc::EPERM | libc::EACCES)
                && owner_of(pid).is_none_or(|uid| uid == me)
            {
                out.unreadable += 1;
            }
            break;
        }
        let id = (
            info.vip.vip_vi.vi_stat.vst_dev,
            info.vip.vip_vi.vi_stat.vst_ino,
        );
        if info.pri.max_protection & VM_PROT_WRITE != 0 && ids.contains(&id) {
            out.held.push(id);
        }
        let next = info.pri.address.saturating_add(info.pri.size);
        if next <= addr {
            break;
        }
        addr = next;
    }
    out
}

/// Which of `ids` are held by some process, as an open file or a writable
/// mapping. Processes of other users that cannot be inspected are skipped: they
/// cannot write files only this user can write. The processes are inspected on a
/// few threads, because walking every address space on a busy machine is slow.
pub(crate) fn scan_holders(ids: &HashSet<FileId>, ignore_unreadable: bool) -> HolderScan {
    let mut scan = HolderScan {
        held: HashSet::new(),
        broken: false,
        unreadable: 0,
        ignore_unreadable,
    };
    // SAFETY: a null buffer with size 0 asks for the required size only.
    let need = unsafe { libc::proc_listpids(PROC_ALL_PIDS, 0, std::ptr::null_mut(), 0) };
    if need <= 0 {
        scan.broken = true;
        return scan;
    }
    let slots = need as usize / std::mem::size_of::<i32>() + 256;
    let mut pids = vec![0i32; slots];
    // SAFETY: `pids` is `slots * 4` writable bytes and that is the size passed.
    let got = unsafe {
        libc::proc_listpids(
            PROC_ALL_PIDS,
            0,
            pids.as_mut_ptr().cast(),
            (slots * std::mem::size_of::<i32>()) as libc::c_int,
        )
    };
    if got <= 0 {
        scan.broken = true;
        return scan;
    }
    pids.truncate(got as usize / std::mem::size_of::<i32>());
    pids.retain(|&p| p > 0);
    // SAFETY: geteuid has no arguments.
    let me = unsafe { libc::geteuid() };
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 12));
    let parts: Vec<PidScan> = std::thread::scope(|sc| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                sc.spawn(|| {
                    let mut mine = PidScan::default();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(&pid) = pids.get(i) else { break };
                        let one = scan_pid(pid, ids, me);
                        mine.held.extend(one.held);
                        mine.unreadable += one.unreadable;
                        mine.broken |= one.broken;
                    }
                    mine
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join().unwrap_or(PidScan {
                    broken: true,
                    ..PidScan::default()
                })
            })
            .collect()
    });
    for p in parts {
        scan.held.extend(p.held);
        scan.unreadable += p.unreadable;
        scan.broken |= p.broken;
    }
    scan
}

// ---------------------------------------------------------------------------
// The run
// ---------------------------------------------------------------------------

/// A file that has been swapped and is waiting for its check.
struct Swapped {
    idx: usize,
    rel: PathBuf,
    parent: PathBuf,
    parent_id: (u64, u64),
    name: OsString,
    /// Where the original is kept: `<state>/swap/<op>/<idx>`.
    swap_dir: PathBuf,
    swap_id: (u64, u64),
    tmp: OsString,
    expect: Expectation,
    /// Git blob id of the original's bytes, to rehash before it is deleted.
    oid: Oid,
    sha256: bool,
    /// The original, at the temp name, right after the swap.
    orig: Snap,
    /// The new copy, at the path, right after the swap.
    clone: Snap,
}

impl Swapped {
    fn tmp_path(&self) -> PathBuf {
        self.swap_dir.join(&self.tmp)
    }

    fn target(&self) -> PathBuf {
        self.parent.join(&self.name)
    }

    /// The worktree directory and the swap directory, opened for one action.
    fn dirs(&self) -> io::Result<(DirFd, DirFd)> {
        Ok((
            DirFd::open(&self.parent, self.parent_id)?,
            DirFd::open(&self.swap_dir, self.swap_id)?,
        ))
    }
}

/// Re-shares `jobs` against `bases` (other checkouts of the repository on the
/// same volume). One outcome per job, in order. See the module docs.
pub(crate) fn run(env: &Env<'_>, jobs: &[Job], bases: &[PathBuf]) -> Vec<Outcome> {
    let mut out: Vec<Option<Outcome>> = jobs.iter().map(|_| None).collect();
    // Read-only refusals first, whatever the worktree is doing.
    for (idx, job) in jobs.iter().enumerate() {
        if let Err(o) = precheck(env, job, bases) {
            out[idx] = Some(o);
        }
    }
    if out.iter().any(Option::is_none) {
        let refusal = match (env.idle)(env.wt, env.cfg.settle) {
            Idle::Yes => None,
            Idle::No(_) => Some(SkipReason::NotIdle),
            Idle::Unknown(_) => Some(SkipReason::IdleUnknown),
        };
        if let Some(reason) = refusal {
            for slot in out.iter_mut().filter(|o| o.is_none()) {
                *slot = Some(Outcome::Skipped(reason));
            }
        }
    }
    pre_swap_scan(env, jobs, &mut out);

    let mut swapped: Vec<Swapped> = Vec::new();
    let mut started = false;
    for (idx, job) in jobs.iter().enumerate() {
        if out[idx].is_some() {
            continue;
        }
        match prepare_and_swap(env, job, idx, bases, &mut started) {
            Ok(sw) => swapped.push(sw),
            Err(o) => out[idx] = Some(o),
        }
    }
    if started {
        let _ = env.journal.append(env.op, "swap", JournalState::Done);
    }
    if !swapped.is_empty() {
        if let Err(e) = env.journal.append(env.op, "verify", JournalState::Intent) {
            // Nothing can be said about the swapped files; keep them reversible
            // by checking them anyway, then report the journal failure.
            let outs = check_all(env, swapped);
            for (idx, o) in outs {
                out[idx] = Some(match o {
                    Outcome::Shared(_) | Outcome::Skipped(_) => Outcome::Failed(e.clone()),
                    other => other,
                });
            }
        } else {
            std::thread::sleep(env.cfg.grace);
            for (idx, o) in check_all(env, swapped) {
                out[idx] = Some(o);
            }
            let _ = env.journal.append(env.op, "verify", JournalState::Done);
        }
    }
    // The operation's swap directory is empty when everything was settled.
    let _ = fs::remove_dir(env.state.join("swap").join(env.op.as_str()));
    out.into_iter()
        .map(|o| o.unwrap_or(Outcome::Failed(BackendError::Internal("no outcome".into()))))
        .collect()
}

/// One scan before anything is cloned or swapped. If it cannot say who holds
/// what, every pending file is `IdleUnknown`; a file somebody holds is
/// `NotIdle`. Nothing has been touched or journaled yet.
fn pre_swap_scan(env: &Env<'_>, jobs: &[Job], out: &mut [Option<Outcome>]) {
    let pending: Vec<(usize, Snap)> = jobs
        .iter()
        .enumerate()
        .filter(|(i, _)| out[*i].is_none())
        .filter_map(|(i, j)| snap(&env.wt.join(&j.rel)).map(|s| (i, s)))
        .collect();
    if pending.is_empty() {
        return;
    }
    let ids: HashSet<FileId> = pending.iter().map(|(_, s)| file_id(s)).collect();
    let scan = (env.scan)(&ids, env.cfg.ignore_unreadable);
    if scan.inconclusive() {
        for (i, _) in &pending {
            out[*i] = Some(Outcome::Skipped(SkipReason::IdleUnknown));
        }
        return;
    }
    for (i, s) in &pending {
        if scan.held.contains(&file_id(s)) {
            out[*i] = Some(Outcome::Skipped(SkipReason::NotIdle));
        }
    }
}

fn check_all(env: &Env<'_>, swapped: Vec<Swapped>) -> Vec<(usize, Outcome)> {
    // One scan for the whole batch. Our own descriptors are all closed by now.
    let ids: HashSet<FileId> = swapped
        .iter()
        .flat_map(|sw| [file_id(&sw.orig), file_id(&sw.clone)])
        .collect();
    let holders = (env.scan)(&ids, env.cfg.ignore_unreadable);
    swapped
        .into_iter()
        .map(|sw| {
            let idx = sw.idx;
            (idx, settle(env, sw, &holders))
        })
        .collect()
}

/// Every refusal that needs only reading: not a regular file, not what the
/// caller observed, something that makes a swap unsafe, nothing to share, or
/// already sharing with a base. Run before the idle gate, so a stale request is
/// answered as stale whatever the worktree is doing.
fn precheck(env: &Env<'_>, job: &Job, bases: &[PathBuf]) -> Result<(), Outcome> {
    let skip = |r| Err(Outcome::Skipped(r));
    let target = env.wt.join(&job.rel);
    if target.parent().is_none() || target.file_name().is_none() {
        return skip(SkipReason::NotACandidate);
    }
    let Ok(meta) = fs::symlink_metadata(&target) else {
        return skip(SkipReason::ChangedSinceObserved);
    };
    if !meta.is_file() {
        return skip(SkipReason::NotRegularFile);
    }
    if crate::clone::backend::expectation_of(&meta) != job.expect {
        return skip(SkipReason::ChangedSinceObserved);
    }
    // Swapping would change what other names, owners or flags see. (Extended
    // attributes are copied onto the new file instead.)
    // SAFETY: geteuid has no arguments.
    if meta.nlink() > 1 || meta.uid() != unsafe { libc::geteuid() } || meta.st_flags() != 0 {
        return skip(SkipReason::Unsupported);
    }
    if meta.len() == 0 {
        return skip(SkipReason::NoMatchingBase);
    }
    // Already the same blocks as a base?
    if let Some(mine) = extents(&target) {
        let span = span_bytes(&mine);
        for base in bases {
            if let Some(theirs) = extents(&base.join(&job.rel)) {
                if span > 0 && overlap_bytes(&mine, &theirs) == span {
                    return skip(SkipReason::AlreadyShared);
                }
            }
        }
    }
    Ok(())
}

/// Everything up to and including the swap of one file. `Err` is the file's
/// final outcome; nothing is left behind in that case.
fn prepare_and_swap(
    env: &Env<'_>,
    job: &Job,
    idx: usize,
    bases: &[PathBuf],
    started: &mut bool,
) -> Result<Swapped, Outcome> {
    let skip = |r| Err(Outcome::Skipped(r));
    let target = env.wt.join(&job.rel);
    let (Some(parent), Some(name)) = (target.parent(), target.file_name()) else {
        return skip(SkipReason::NotACandidate);
    };
    let Ok(meta) = fs::symlink_metadata(&target) else {
        return skip(SkipReason::ChangedSinceObserved);
    };
    let observed = |m: &fs::Metadata| crate::clone::backend::expectation_of(m);
    precheck(env, job, bases)?;
    let Ok(parent_meta) = fs::symlink_metadata(parent) else {
        return skip(SkipReason::ChangedSinceObserved);
    };
    if !parent_meta.is_dir() {
        return skip(SkipReason::NotACandidate);
    }
    let parent_id = (parent_meta.dev(), parent_meta.ino());

    let oid = match blob_oid(&target, meta.len(), job.sha256) {
        Ok(o) => o,
        Err(_) => return skip(SkipReason::ChangedSinceObserved),
    };
    if fs::symlink_metadata(&target).map(|m| observed(&m)).ok() != Some(job.expect) {
        return skip(SkipReason::ChangedSinceObserved);
    }

    // First mutation: the swap directory. Journal the intent before it exists.
    if !*started {
        if let Err(e) = env.journal.append(env.op, "swap", JournalState::Intent) {
            return Err(Outcome::Failed(e));
        }
        *started = true;
    }
    let swap_dir = env.state.join("swap").join(env.op.as_str());
    let made = fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&swap_dir);
    if let Err(e) = made {
        return Err(io_failed("create swap directory", &e));
    }
    let swap_meta = match fs::symlink_metadata(&swap_dir) {
        Ok(m) if m.is_dir() => m,
        _ => return skip(SkipReason::ChangedSinceObserved),
    };
    // The exchange needs both names on one volume.
    if swap_meta.dev() != parent_meta.dev() {
        let _ = fs::remove_dir(&swap_dir);
        return skip(SkipReason::CrossVolume);
    }
    let swap_id = (swap_meta.dev(), swap_meta.ino());
    let tmp_name = OsString::from(idx.to_string());
    let tmp_path = swap_dir.join(&tmp_name);
    let expect_blob = BlobExpect {
        oid,
        size: meta.len(),
        executable: meta.mode() & 0o111 != 0,
    };
    let cloned = clone_into_temp(bases, &job.rel, &swap_dir, &tmp_name, &expect_blob);
    if let Err(o) = cloned {
        remove_quietly(&swap_dir, swap_id, &tmp_name);
        return Err(o);
    }
    if let Err(e) = copy_attributes(&tmp_path, &target, &meta) {
        remove_quietly(&swap_dir, swap_id, &tmp_name);
        return Err(io_failed("prepare shared copy", &e));
    }

    (env.hook)(Phase::BeforeSwap, &job.rel);

    // Last look before the swap.
    if fs::symlink_metadata(&target).map(|m| observed(&m)).ok() != Some(job.expect) {
        remove_quietly(&swap_dir, swap_id, &tmp_name);
        return skip(SkipReason::ChangedSinceObserved);
    }
    let dirs = DirFd::open(parent, parent_id)
        .and_then(|p| DirFd::open(&swap_dir, swap_id).map(|s| (p, s)));
    let (pdir, sdir) = match dirs {
        Ok(d) => d,
        Err(e) => {
            remove_quietly(&swap_dir, swap_id, &tmp_name);
            return Err(io_failed("open directory", &e));
        }
    };
    if let Err(e) = pdir.swap_with(name, &sdir, &tmp_name) {
        drop((pdir, sdir));
        remove_quietly(&swap_dir, swap_id, &tmp_name);
        return Err(io_failed("swap", &e));
    }
    drop((pdir, sdir));
    (env.hook)(Phase::AfterRename, &job.rel);
    // After the swap the original is in the swap directory.
    let (Some(orig), Some(clone)) = (snap(&tmp_path), snap(&target)) else {
        // Something removed a name already. Nothing more to do safely.
        return Err(Outcome::Skipped(SkipReason::ChangedDuringSwap));
    };
    let sw = Swapped {
        idx,
        rel: job.rel.clone(),
        parent: parent.to_path_buf(),
        parent_id,
        name: name.to_os_string(),
        swap_dir,
        swap_id,
        tmp: tmp_name,
        expect: job.expect,
        oid,
        sha256: job.sha256,
        orig,
        clone,
    };
    // Not the file that was observed (written between the last look and the
    // swap): undo at once.
    if orig.ino != meta.ino()
        || orig.size != job.expect.size
        || orig.mtime_ns != job.expect.mtime_ns
    {
        return Err(swap_back(env, &sw, SkipReason::ChangedDuringSwap));
    }
    (env.hook)(Phase::AfterSwap, &job.rel);
    Ok(sw)
}

/// Verified clone of the file from the first base that has identical bytes,
/// left at `parent/tmp_name`. The primitive clones to the same relative path,
/// so the clone is made in a private stage directory next to the file (same
/// volume) and moved to its temp name; the stage directory is removed again.
fn clone_into_temp(
    bases: &[PathBuf],
    rel: &Path,
    parent: &Path,
    tmp_name: &OsStr,
    expect: &BlobExpect,
) -> Result<(), Outcome> {
    let mut stage_name = tmp_name.to_os_string();
    stage_name.push(".d");
    let stage = parent.join(&stage_name);
    let made = fs::DirBuilder::new().mode(0o700).create(&stage);
    if let Err(e) = made {
        return Err(io_failed("create stage directory", &e));
    }
    let result = clone_from_bases(bases, rel, &stage, expect).and_then(|()| {
        fs::rename(stage.join(rel), parent.join(tmp_name))
            .map_err(|e| io_failed("move shared copy into place", &e))
    });
    // The stage directory is ours alone and holds nothing but our clone.
    let _ = fs::remove_dir_all(&stage);
    result
}

fn clone_from_bases(
    bases: &[PathBuf],
    rel: &Path,
    stage: &Path,
    expect: &BlobExpect,
) -> Result<(), Outcome> {
    let Ok(dst) = Dir::open(stage) else {
        return Err(Outcome::Skipped(SkipReason::ChangedSinceObserved));
    };
    let (mut mismatch, mut cross) = (false, false);
    for base in bases {
        let Ok(src) = Dir::open(base) else { continue };
        match clone_file(&src, rel, &dst, expect) {
            Ok(_) => return Ok(()),
            Err(
                CloneError::SourceMissing | CloneError::SymlinkRefused | CloneError::NotRegularFile,
            ) => {}
            Err(CloneError::ContentMismatch | CloneError::ModeMismatch) => mismatch = true,
            Err(CloneError::CrossVolume) => cross = true,
            Err(CloneError::NoSpace) => {
                return Err(Outcome::Skipped(SkipReason::InsufficientSpace))
            }
            Err(CloneError::Unsupported) => return Err(Outcome::Skipped(SkipReason::Unsupported)),
            Err(e) => {
                return Err(Outcome::Failed(BackendError::Internal(format!(
                    "clone for re-share: {e}"
                ))))
            }
        }
    }
    Err(Outcome::Skipped(if mismatch {
        SkipReason::ContentMismatch
    } else if cross {
        SkipReason::CrossVolume
    } else {
        SkipReason::NoMatchingBase
    }))
}

/// Removes our own temp file from the swap directory, if it is still there.
fn remove_quietly(swap_dir: &Path, id: (u64, u64), name: &OsStr) {
    if let Ok(dir) = DirFd::open(swap_dir, id) {
        let _ = dir.unlink(name);
    }
}

/// Keeps the file in the swap directory beside nothing the worktree can see: it
/// moves to `<state>/conflicts/<op>/<idx>-<name>`, with `<idx>.rel` naming the
/// path it belongs to. Git never sweeps it; the outcome says a conflict exists.
fn keep_aside(env: &Env<'_>, sw: &Swapped) -> Outcome {
    let target = sw.target();
    let cdir_path = env.state.join("conflicts").join(env.op.as_str());
    if let Err(e) = fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&cdir_path)
    {
        return io_failed("create conflicts directory", &e);
    }
    let Ok(cmeta) = fs::symlink_metadata(&cdir_path) else {
        return Outcome::Failed(BackendError::Internal(
            "conflicts directory vanished".into(),
        ));
    };
    let (sdir, cdir) = match DirFd::open(&sw.swap_dir, sw.swap_id)
        .and_then(|s| DirFd::open(&cdir_path, (cmeta.dev(), cmeta.ino())).map(|c| (s, c)))
    {
        Ok(d) => d,
        Err(e) => return io_failed("open directory", &e),
    };
    let mut name = OsString::from(format!("{}-", sw.idx));
    name.push(&sw.name);
    // Say where it belongs before it moves, so it is never anonymous.
    let _ = fs::write(
        cdir_path.join(format!("{}.rel", sw.idx)),
        sw.rel.as_os_str().as_bytes(),
    );
    match sdir.move_excl(&sw.tmp, &cdir, &name) {
        Ok(()) => Outcome::Conflict(target),
        // It stays in the swap directory: nothing is lost, and the failure says so.
        Err(e) => io_failed("keep a copy aside", &e),
    }
}

/// Puts the original back. The new copy, now in the swap directory, is deleted
/// only if a fresh scan shows nobody holds it and it is unchanged; otherwise it
/// is kept aside. `reason` is the skip reported when everything is clean.
fn swap_back(env: &Env<'_>, sw: &Swapped, reason: SkipReason) -> Outcome {
    let (pdir, sdir) = match sw.dirs() {
        Ok(d) => d,
        Err(e) => return io_failed("reopen directory", &e),
    };
    if let Err(e) = pdir.swap_with(&sw.name, &sdir, &sw.tmp) {
        return io_failed("swap back", &e);
    }
    drop((pdir, sdir));
    // The new copy is unreachable by name now; whoever held it already does.
    let now = snap(&sw.tmp_path());
    // A rename changes ctime by itself, so compare identity, size and mtime.
    let unchanged = now.is_some_and(|n| {
        (n.dev, n.ino, n.regular, n.size, n.mtime_ns)
            == (
                sw.clone.dev,
                sw.clone.ino,
                sw.clone.regular,
                sw.clone.size,
                sw.clone.mtime_ns,
            )
    });
    let ids: HashSet<FileId> = [file_id(&sw.clone)].into();
    if unchanged && !(env.scan)(&ids, env.cfg.ignore_unreadable).holds(&sw.clone) {
        remove_quietly(&sw.swap_dir, sw.swap_id, &sw.tmp);
        return Outcome::Skipped(reason);
    }
    if now.is_some() {
        return keep_aside(env, sw);
    }
    Outcome::Skipped(reason)
}

/// Decides one swapped file after the grace period. See the module docs.
fn settle(env: &Env<'_>, sw: Swapped, holders: &HolderScan) -> Outcome {
    let target = sw.target();
    let tmp_path = sw.tmp_path();
    let (o2, t2) = (snap(&tmp_path), snap(&target));

    // The original is gone (deleted outside the service). Whatever sits at the
    // path is either our copy of the same bytes or someone's newer file.
    let Some(o2) = o2 else {
        return Outcome::Skipped(SkipReason::ChangedDuringSwap);
    };
    let orig_changed =
        o2 != sw.orig || sw.orig.size != sw.expect.size || sw.orig.mtime_ns != sw.expect.mtime_ns;
    let orig_held = holders.holds(&o2);
    let clone_changed = t2 != Some(sw.clone);

    match (orig_changed, t2, clone_changed) {
        // Nothing changed.
        (false, _, false) => {
            if orig_held {
                // A writer holds the original and has not written yet: give it
                // back to them.
                return swap_back(env, &sw, SkipReason::NotIdle);
            }
            (env.hook)(Phase::BeforeUnlink, &sw.rel);
            if snap(&tmp_path) != Some(o2) {
                return swap_back(env, &sw, SkipReason::ChangedDuringSwap);
            }
            // The stat data says nothing changed; the bytes must say so too.
            // This makes the check independent of timestamps.
            if blob_oid(&tmp_path, sw.expect.size, sw.sha256).ok() != Some(sw.oid) {
                return swap_back(env, &sw, SkipReason::ChangedDuringSwap);
            }
            let Ok((_pdir, sdir)) = sw.dirs() else {
                return Outcome::Failed(BackendError::Internal("reopen directory".into()));
            };
            match sdir.unlink(&sw.tmp) {
                Ok(()) => Outcome::Shared(sw.expect.size),
                Err(e) => io_failed("delete the original", &e),
            }
        }
        // A write reached the original: undo.
        (true, _, false) => swap_back(env, &sw, SkipReason::ChangedDuringSwap),
        // The new copy was edited, replaced or deleted. The original is the
        // observed bytes: a stale duplicate, unless a writer still holds it.
        (false, _, true) => {
            if orig_held {
                return keep_aside(env, &sw);
            }
            remove_quietly(&sw.swap_dir, sw.swap_id, &sw.tmp);
            Outcome::Skipped(SkipReason::ChangedDuringSwap)
        }
        // The original has an edit and the new copy is gone: put the edit back.
        (true, None, true) => {
            if let Ok((pdir, sdir)) = sw.dirs() {
                let _ = sdir.move_excl(&sw.tmp, &pdir, &sw.name);
            }
            Outcome::Skipped(SkipReason::ChangedDuringSwap)
        }
        // Both changed: keep the newer at the path, the other aside.
        (true, Some(t2), true) => conflict(env, &sw, &o2, &t2),
    }
}

fn conflict(env: &Env<'_>, sw: &Swapped, o2: &Snap, t2: &Snap) -> Outcome {
    // Ties keep the original: it is the file the user's tools were writing.
    if o2.mtime_ns >= t2.mtime_ns {
        let swapped = sw
            .dirs()
            .and_then(|(p, s)| p.swap_with(&sw.name, &s, &sw.tmp));
        if let Err(e) = swapped {
            return io_failed("keep the newer copy", &e);
        }
    }
    keep_aside(env, sw)
}

#[cfg(test)]
mod tests;
