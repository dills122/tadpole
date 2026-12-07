//! V.1: read-only NFSv3 passthrough of pinned source trees.
//!
//! One server process exports several "views". A view is a read-only
//! passthrough of a source directory. The directory is a pinned snapshot that
//! nothing writes while the server runs, so file attributes are cached after
//! the first `lstat`. Each view can carry a synthetic `.git` file (a one-line
//! `gitdir:` pointer to a git dir that lives outside the mount), so ordinary
//! Git works in the view with its index and lock files outside the mount.
//!
//! This is a first-cut passthrough. It makes no attempt to be fast beyond
//! caching attributes and a bounded set of open file descriptors. See
//! docs/gates/vfs-v1.md and vfs/DIAGNOSIS.md.
//!
//! V.2 prototype (docs/gates/evidence/v2-prototype.md): with
//! [`PassthroughFs::open`] the logical file ids and the file handles survive a
//! server restart. They are kept in a journal in a private state directory and
//! checked against the pinned source on every cold resolution. Still read-only.

pub mod identity;
pub mod rpcclient;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::OsStr;
use std::fs::{File, Metadata};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, FileTypeExt, MetadataExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use async_trait::async_trait;
use nfsserve::nfs::{
    fattr3, fileid3, filename3, ftype3, nfs_fh3, nfspath3, nfsstat3, nfstime3, sattr3, specdata3,
};
use nfsserve::vfs::{DirEntry, NFSFileSystem, ReadDirResult, VFSCapabilities};

use identity::{ExportError, Journal, Key, Persisted, Rec, Recovery, Stamp, ViewRec, ROOT_VID};

/// Id of the synthetic directory that lists the views.
pub const ROOT_ID: fileid3 = 1;
const FSID: u64 = 0x7470_7631; // "tpv1"
/// Logical id of the synthetic `.git` file of the view with persistent id `vid`.
const GIT_ID_BASE: u64 = 0x1_0000;
/// First id handed out to a real file. Everything below is reserved.
const FIRST_ID: u64 = 0x10_0000;
/// macOS refuses a soft RLIMIT_NOFILE above OPEN_MAX even when the hard limit is higher.
const OPEN_MAX: u64 = 10240;

/// One exported view.
#[derive(Clone, Debug)]
pub struct ViewSpec {
    /// Name under the export root, for example `nfs-3`.
    pub name: String,
    /// Source directory served read-only.
    pub src: PathBuf,
    /// Absolute git dir to point the synthetic `.git` file at, if any.
    pub git_dir: Option<PathBuf>,
}

/// Sorted (name, id) pairs of one directory.
type Listing = Arc<Vec<(Vec<u8>, fileid3)>>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Root,
    Dir,
    Other,
    GitFile,
}

struct Node {
    /// (st_dev, st_ino) of the source file: the key of the descriptor cache, shared by all views.
    src_key: (u64, u64),
    /// Position in `PassthroughFs::views`.
    view: usize,
    path: PathBuf,
    parent: fileid3,
    kind: Kind,
    attr: fattr3,
    /// What the source looked like when this node was made. A read re-checks it.
    stamp: Stamp,
    entries: OnceLock<Listing>,
}

/// The logical-id table and the warm node cache, behind one lock so the hot
/// path (`node`) is one read lock and one hash lookup, as in V.1.
struct Core {
    /// Every id ever issued (persistent with a state directory).
    recs: HashMap<fileid3, Rec>,
    /// (persistent view id, source inode) to id: one id per source file.
    by_ino: HashMap<(u16, u64), fileid3>,
    /// Nodes validated against the source in this process.
    nodes: HashMap<fileid3, Arc<Node>>,
    next_id: u64,
    journal: Option<Journal>,
}

pub struct PassthroughFs {
    views: Vec<ViewSpec>,
    /// `st_dev` of each view root when the server started.
    root_dev: Vec<u64>,
    /// Persistent view id of each view, by position.
    vids: Vec<u16>,
    vid_pos: HashMap<u16, usize>,
    git_files: Vec<Option<Vec<u8>>>,
    git_stamps: Vec<Option<Stamp>>,
    core: RwLock<Core>,
    fds: Mutex<FdCache>,
    /// Open files alive right now: cached ones plus any a reader still holds.
    live_fds: Arc<AtomicUsize>,
    fd_override: Option<(usize, usize)>,
    key: Key,
    uid: u32,
    gid: u32,
    /// Creation time of the export; fixed across restarts with a state directory.
    started: nfstime3,
    recovery: Recovery,
    state_dir: Option<PathBuf>,
    /// Counts of protocol-level calls, for the results file.
    pub stats: Arc<Stats>,
}

/// Protocol operations that are counted and timed.
#[derive(Clone, Copy, Debug)]
pub enum Op {
    Lookup,
    Getattr,
    Read,
    Readdir,
    Readlink,
}
const OP_NAMES: [&str; 5] = ["lookup", "getattr", "read", "readdir", "readlink"];

#[derive(Default)]
struct OpStat {
    count: AtomicU64,
    total_ns: AtomicU64,
    max_ns: AtomicU64,
}

/// Per-operation counts and latency, errors by NFS status, and descriptor
/// failures. Cheap enough to leave on: a few atomic adds per operation.
#[derive(Default)]
pub struct Stats {
    ops: [OpStat; 5],
    errors: Mutex<BTreeMap<String, u64>>,
    pub read_bytes: AtomicU64,
    pub fd_open_failures: AtomicU64,
    pub fd_last_errno: AtomicI64,
    pub fd_cache_clears: AtomicU64,
    pub fd_budget_refusals: AtomicU64,
    /// Handles resolved without a warm node (after a restart or first touch).
    pub cold_resolves: AtomicU64,
    /// STALE replies: handle or node no longer matches the pinned source.
    pub stale_returns: AtomicU64,
    /// Source files seen changed under a running server (contract violation).
    pub pinned_violations: AtomicU64,
    /// Entries hidden because they are on another device than the view root.
    pub crossdev_hidden: AtomicU64,
}

impl Stats {
    pub fn record<T>(&self, op: Op, t0: std::time::Instant, r: &Result<T, nfsstat3>) {
        let ns = t0.elapsed().as_nanos() as u64;
        let o = &self.ops[op as usize];
        o.count.fetch_add(1, Ordering::Relaxed);
        o.total_ns.fetch_add(ns, Ordering::Relaxed);
        o.max_ns.fetch_max(ns, Ordering::Relaxed);
        if let Err(e) = r {
            *self
                .errors
                .lock()
                .unwrap()
                .entry(format!("{}:{:?}", OP_NAMES[op as usize], e))
                .or_default() += 1;
        }
    }

    fn write_attempt(&self) {
        *self
            .errors
            .lock()
            .unwrap()
            .entry("write_op:NFS3ERR_ROFS".to_string())
            .or_default() += 1;
    }

    /// Total operations counted so far.
    pub fn total_ops(&self) -> u64 {
        self.ops
            .iter()
            .map(|o| o.count.load(Ordering::Relaxed))
            .sum()
    }

    /// Count of one operation.
    pub fn count(&self, op: Op) -> u64 {
        self.ops[op as usize].count.load(Ordering::Relaxed)
    }

    /// Stats as one JSON object (hand-written; no serde dependency).
    pub fn to_json(&self) -> String {
        let mut ops = Vec::new();
        for (i, name) in OP_NAMES.iter().enumerate() {
            let o = &self.ops[i];
            let c = o.count.load(Ordering::Relaxed);
            let t = o.total_ns.load(Ordering::Relaxed);
            let mean_us = if c == 0 {
                0.0
            } else {
                t as f64 / c as f64 / 1000.0
            };
            ops.push(format!(
                "\"{name}\":{{\"count\":{c},\"mean_us\":{mean_us:.2},\"max_us\":{:.2},\"total_ms\":{:.1}}}",
                o.max_ns.load(Ordering::Relaxed) as f64 / 1000.0,
                t as f64 / 1e6
            ));
        }
        let errs: Vec<String> = self
            .errors
            .lock()
            .unwrap()
            .iter()
            .map(|(k, v)| format!("\"{k}\":{v}"))
            .collect();
        format!(
            "{{\"ops\":{{{}}},\"errors\":{{{}}},\"read_bytes\":{},\"fd_open_failures\":{},\"fd_last_errno\":{},\"fd_cache_clears\":{},\"fd_budget_refusals\":{},\"cold_resolves\":{},\"stale_returns\":{},\"pinned_violations\":{},\"crossdev_hidden\":{}}}",
            ops.join(","),
            errs.join(","),
            self.read_bytes.load(Ordering::Relaxed),
            self.fd_open_failures.load(Ordering::Relaxed),
            self.fd_last_errno.load(Ordering::Relaxed),
            self.fd_cache_clears.load(Ordering::Relaxed),
            self.fd_budget_refusals.load(Ordering::Relaxed),
            self.cold_resolves.load(Ordering::Relaxed),
            self.stale_returns.load(Ordering::Relaxed),
            self.pinned_violations.load(Ordering::Relaxed),
            self.crossdev_hidden.load(Ordering::Relaxed),
        )
    }
}

/// An open file that counts itself against the descriptor budget while it is alive, whether
/// it sits in the cache or a reader still holds it.
struct OpenFile {
    file: File,
    live: Arc<AtomicUsize>,
}

impl Drop for OpenFile {
    fn drop(&mut self) {
        self.live.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Bounded cache of open files keyed by source (st_dev, st_ino): first in, first out.
/// All views of the same source file share one entry.
#[derive(Default)]
struct FdCache {
    map: HashMap<(u64, u64), Arc<OpenFile>>,
    order: VecDeque<(u64, u64)>,
}

/// Current soft and hard RLIMIT_NOFILE.
pub fn nofile_limits() -> (u64, u64) {
    let mut rl = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: valid pointer to a rlimit struct.
    unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut rl) };
    (rl.rlim_cur, rl.rlim_max)
}

/// Raises the soft RLIMIT_NOFILE to `min(hard, OPEN_MAX)` (never lowers it).
/// Returns (soft before, soft after, hard). The macOS default soft limit is 256.
pub fn raise_nofile_limit() -> (u64, u64, u64) {
    let (soft, hard) = nofile_limits();
    let want = hard.min(OPEN_MAX);
    if want > soft {
        let rl = libc::rlimit {
            rlim_cur: want,
            rlim_max: hard,
        };
        // SAFETY: valid pointer to a rlimit struct.
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &rl) };
    }
    let (after, hard) = nofile_limits();
    (soft, after, hard)
}

/// Cache size and budget for the current soft limit, read at each use so a changed limit is
/// honoured: the cache holds at most a quarter of it (8 to 1,024 files) and at most half of it
/// (16 to 4,096) may be open at once, cached or held by readers. The rest is left for sockets
/// and directory walks.
fn fd_limits_now() -> (usize, usize) {
    let soft = nofile_limits().0 as usize;
    ((soft / 4).clamp(8, 1024), (soft / 2).clamp(16, 4096))
}

/// This process's CPU time (user, system, in seconds) and peak resident memory in bytes.
pub fn self_rusage() -> (f64, f64, u64) {
    // SAFETY: zeroed rusage is a valid out-parameter; the call fills it.
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: valid pointer.
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    let tv = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    // ru_maxrss is in bytes on macOS.
    (tv(ru.ru_utime), tv(ru.ru_stime), ru.ru_maxrss as u64)
}

/// Fills `buf` with cryptographically random bytes.
pub fn random_bytes(buf: &mut [u8]) {
    // SAFETY: arc4random_buf writes exactly buf.len() bytes into buf.
    unsafe { libc::arc4random_buf(buf.as_mut_ptr().cast(), buf.len()) };
}

fn to_time(sec: i64, nsec: i64) -> nfstime3 {
    nfstime3 {
        seconds: sec.max(0) as u32,
        nseconds: nsec.max(0) as u32,
    }
}

fn io_err(e: &std::io::Error) -> nfsstat3 {
    use std::io::ErrorKind::*;
    match e.kind() {
        NotFound => nfsstat3::NFS3ERR_NOENT,
        PermissionDenied => nfsstat3::NFS3ERR_ACCES,
        _ => match e.raw_os_error() {
            Some(libc::ENOTDIR) => nfsstat3::NFS3ERR_NOTDIR,
            Some(libc::ENAMETOOLONG) => nfsstat3::NFS3ERR_NAMETOOLONG,
            // Out of descriptors is temporary. JUKEBOX asks the client to try again.
            Some(libc::EMFILE | libc::ENFILE) => nfsstat3::NFS3ERR_JUKEBOX,
            Some(libc::ELOOP) => nfsstat3::NFS3ERR_IO,
            _ => nfsstat3::NFS3ERR_IO,
        },
    }
}

/// Filesystems a pinned source may live on. Network, FUSE and FAT-family volumes
/// do not give stable inodes, nanosecond times or reliable ctime.
const ALLOWED_FS: [&str; 2] = ["apfs", "hfs"];

fn fs_type(path: &Path) -> std::io::Result<String> {
    let c = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    // SAFETY: zeroed statfs is a valid out-parameter; `c` is NUL-terminated.
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(st
        .f_fstypename
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8 as char)
        .collect())
}

fn unsupported(path: &Path, reason: impl Into<String>) -> ExportError {
    ExportError::UnsupportedRoot {
        path: path.to_path_buf(),
        reason: reason.into(),
    }
}

/// Checks that `src` can be a pinned source and returns its canonical path and
/// `st_dev`. The root itself must not be a symlink.
fn validate_root(src: &Path) -> Result<(PathBuf, u64), ExportError> {
    let md = std::fs::symlink_metadata(src)
        .map_err(|e| unsupported(src, format!("cannot stat it: {e}")))?;
    if md.file_type().is_symlink() {
        return Err(unsupported(src, "it is a symlink"));
    }
    if !md.is_dir() {
        return Err(unsupported(src, "it is not a directory"));
    }
    let canon = std::fs::canonicalize(src).map_err(|e| unsupported(src, e.to_string()))?;
    let ty = fs_type(&canon).map_err(|e| unsupported(src, format!("statfs failed: {e}")))?;
    if !ALLOWED_FS.contains(&ty.as_str()) {
        return Err(unsupported(
            src,
            format!("filesystem type {ty:?} is not one of {ALLOWED_FS:?}"),
        ));
    }
    std::fs::read_dir(&canon).map_err(|e| unsupported(src, format!("cannot list it: {e}")))?;
    let dev = std::fs::metadata(&canon)
        .map_err(|e| unsupported(src, e.to_string()))?
        .dev();
    Ok((canon, dev))
}

/// Canonical form of a path that may not exist yet: the deepest existing
/// ancestor is canonicalized and the rest is appended.
fn resolve_lenient(p: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut cur = p.to_path_buf();
    if cur.is_relative() {
        if let Ok(cwd) = std::env::current_dir() {
            cur = cwd.join(cur);
        }
    }
    loop {
        if let Ok(c) = std::fs::canonicalize(&cur) {
            let mut out = c;
            for r in rest.iter().rev() {
                out.push(r);
            }
            return out;
        }
        match (cur.file_name().map(|s| s.to_owned()), cur.parent()) {
            (Some(n), Some(par)) => {
                rest.push(n);
                cur = par.to_path_buf();
            }
            _ => return p.to_path_buf(),
        }
    }
}

/// True if every component of `rel` is a plain name (no `..`, no root).
fn rel_is_plain(rel: &[u8]) -> bool {
    Path::new(OsStr::from_bytes(rel))
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
}

impl PassthroughFs {
    /// V.1 behavior: ids and handles live only as long as this process.
    pub fn new(views: Vec<ViewSpec>) -> std::io::Result<Self> {
        Self::build(views, None).map_err(|e| match e {
            ExportError::Io(e) => e,
            e => std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string()),
        })
    }

    /// V.2 prototype: ids and handles are kept in `state_dir` and keep working
    /// after a restart on the same export. `state_dir` must not be inside any
    /// view's source.
    pub fn open(views: Vec<ViewSpec>, state_dir: &Path) -> Result<Self, ExportError> {
        Self::build(views, Some(state_dir))
    }

    /// What opening the state directory found (for the evidence file).
    pub fn recovery(&self) -> &Recovery {
        &self.recovery
    }

    pub fn state_dir(&self) -> Option<&Path> {
        self.state_dir.as_deref()
    }

    fn build(mut views: Vec<ViewSpec>, state: Option<&Path>) -> Result<Self, ExportError> {
        if views.len() >= ROOT_VID as usize - 1 {
            return Err(ExportError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "too many views",
            )));
        }
        let mut root_dev = Vec::new();
        for v in views.iter_mut() {
            let (canon, dev) = validate_root(&v.src)?;
            v.src = canon;
            root_dev.push(dev);
        }
        for (i, v) in views.iter().enumerate() {
            if v.name.is_empty()
                || v.name.contains('/')
                || views[..i].iter().any(|w| w.name == v.name)
            {
                return Err(ExportError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("bad or duplicate view name {:?}", v.name),
                )));
            }
        }
        // Nothing we write may land inside a pinned source.
        let mut outside: Vec<PathBuf> = views
            .iter()
            .filter_map(|v| v.git_dir.as_deref().map(resolve_lenient))
            .collect();
        if let Some(d) = state {
            outside.push(resolve_lenient(d));
        }
        for p in &outside {
            for v in &views {
                if p.starts_with(&v.src) {
                    return Err(ExportError::InsideSource {
                        path: p.clone(),
                        src: v.src.clone(),
                    });
                }
            }
        }

        let persisted: Option<Persisted> = match state {
            Some(d) => Some(identity::open_state(d)?),
            None => None,
        };
        let (key, created, mut journal, jviews, jrecs, mut recovery, state_dir) = match persisted {
            Some(p) => (
                p.key,
                p.created,
                Some(p.journal),
                p.views,
                p.recs,
                p.recovery,
                Some(p.dir),
            ),
            None => (
                identity::ephemeral_key(),
                identity::now_pair(),
                None,
                Vec::new(),
                Vec::new(),
                Recovery::default(),
                None,
            ),
        };

        // Persistent view ids: a view keeps its id while its name and source
        // path are unchanged. A new or changed view gets the next id.
        let mut next_vid = jviews.iter().map(|v| v.vid).max().unwrap_or(0) + 1;
        let mut vids = Vec::new();
        for v in &views {
            let name = v.name.as_bytes().to_vec();
            let src = v.src.as_os_str().as_bytes().to_vec();
            match jviews.iter().find(|j| j.name == name && j.src == src) {
                Some(j) => vids.push(j.vid),
                None => {
                    let vr = ViewRec {
                        vid: next_vid,
                        name,
                        src,
                    };
                    next_vid += 1;
                    if let Some(j) = journal.as_mut() {
                        j.append_view(&vr)?;
                    }
                    vids.push(vr.vid);
                }
            }
        }
        let vid_pos: HashMap<u16, usize> = vids.iter().enumerate().map(|(i, v)| (*v, i)).collect();

        let mut recs = HashMap::new();
        let mut by_ino = HashMap::new();
        let mut next_id = FIRST_ID;
        let mut dev_changed = 0;
        for r in jrecs {
            next_id = next_id.max(r.id + 1);
            if let Some(&pos) = vid_pos.get(&r.vid) {
                by_ino.insert((r.vid, r.stamp.ino), r.id);
                if r.dev != root_dev[pos] {
                    dev_changed += 1;
                }
            }
            recs.insert(r.id, r);
        }
        recovery.dev_changed_recs = dev_changed;

        // SAFETY: getuid and getgid have no preconditions.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        let git_files: Vec<Option<Vec<u8>>> = views
            .iter()
            .map(|v| {
                v.git_dir
                    .as_ref()
                    .map(|g| format!("gitdir: {}\n", g.display()).into_bytes())
            })
            .collect();
        let git_stamps = git_files
            .iter()
            .map(|c| c.as_deref().map(Stamp::synthetic))
            .collect();
        let fs = PassthroughFs {
            views,
            root_dev,
            vids,
            vid_pos,
            git_files,
            git_stamps,
            core: RwLock::new(Core {
                recs,
                by_ino,
                nodes: HashMap::new(),
                next_id,
                journal,
            }),
            fds: Mutex::new(FdCache::default()),
            live_fds: Arc::new(AtomicUsize::new(0)),
            fd_override: None,
            key,
            uid,
            gid,
            started: to_time(created.0, created.1 as i64),
            recovery,
            state_dir,
            stats: Arc::new(Stats::default()),
        };
        let root_attr = fattr3 {
            ftype: ftype3::NF3DIR,
            mode: 0o555,
            nlink: 2 + fs.views.len() as u32,
            uid,
            gid,
            size: 512,
            used: 512,
            rdev: specdata3::default(),
            fsid: FSID,
            fileid: ROOT_ID,
            atime: fs.started,
            mtime: fs.started,
            ctime: fs.started,
        };
        fs.core.write().unwrap().nodes.insert(
            ROOT_ID,
            Arc::new(Node {
                src_key: (0, 0),
                view: 0,
                path: PathBuf::new(),
                parent: ROOT_ID,
                kind: Kind::Root,
                attr: root_attr,
                stamp: Stamp::default(),
                entries: OnceLock::new(),
            }),
        );
        Ok(fs)
    }

    fn attr_from(&self, id: fileid3, md: &Metadata) -> fattr3 {
        let ft = md.file_type();
        let ftype = if ft.is_dir() {
            ftype3::NF3DIR
        } else if ft.is_symlink() {
            ftype3::NF3LNK
        } else if ft.is_file() {
            ftype3::NF3REG
        } else if ft.is_block_device() {
            ftype3::NF3BLK
        } else if ft.is_char_device() {
            ftype3::NF3CHR
        } else if ft.is_fifo() {
            ftype3::NF3FIFO
        } else {
            ftype3::NF3SOCK
        };
        fattr3 {
            ftype,
            mode: md.mode() & 0o7777,
            nlink: md.nlink() as u32,
            uid: md.uid(),
            gid: md.gid(),
            size: md.size(),
            used: md.blocks() * 512,
            rdev: specdata3::default(),
            fsid: FSID,
            fileid: id,
            atime: to_time(md.atime(), md.atime_nsec()),
            mtime: to_time(md.mtime(), md.mtime_nsec()),
            ctime: to_time(md.ctime(), md.ctime_nsec()),
        }
    }

    fn stale(&self) -> nfsstat3 {
        self.stats.stale_returns.fetch_add(1, Ordering::Relaxed);
        nfsstat3::NFS3ERR_STALE
    }

    fn make_node(
        &self,
        id: fileid3,
        view: usize,
        path: PathBuf,
        parent: fileid3,
        md: &Metadata,
    ) -> Arc<Node> {
        Arc::new(Node {
            src_key: (md.dev(), md.ino()),
            view,
            path,
            parent,
            kind: if md.is_dir() { Kind::Dir } else { Kind::Other },
            attr: self.attr_from(id, md),
            stamp: Stamp::from_md(md),
            entries: OnceLock::new(),
        })
    }

    fn node(&self, id: fileid3) -> Result<Arc<Node>, nfsstat3> {
        if let Some(n) = self.core.read().unwrap().nodes.get(&id) {
            return Ok(n.clone());
        }
        self.cold_node(id)
    }

    /// Builds the node for `id` from the journal row and the live source, with
    /// no warm state. Fails with STALE unless the source file at the recorded
    /// path still has the recorded identity.
    fn cold_node(&self, id: fileid3) -> Result<Arc<Node>, nfsstat3> {
        if (GIT_ID_BASE..GIT_ID_BASE + 0x1_0000).contains(&id) {
            let pos = self
                .vid_pos
                .get(&((id - GIT_ID_BASE) as u16))
                .copied()
                .ok_or_else(|| self.stale())?;
            if self.git_files[pos].is_none() {
                return Err(self.stale());
            }
            let root = self.view_root(pos)?;
            return self
                .git_node(pos, root.attr.fileid)
                .ok_or_else(|| self.stale());
        }
        let rec = self
            .core
            .read()
            .unwrap()
            .recs
            .get(&id)
            .cloned()
            .ok_or_else(|| self.stale())?;
        let pos = *self.vid_pos.get(&rec.vid).ok_or_else(|| self.stale())?;
        if !rel_is_plain(&rec.path) {
            return Err(self.stale());
        }
        let rel = PathBuf::from(OsStr::from_bytes(&rec.path));
        let md = match std::fs::symlink_metadata(self.views[pos].src.join(&rel)) {
            Ok(m) => m,
            Err(e) if matches!(e.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR)) => {
                return Err(self.stale());
            }
            Err(e) => return Err(io_err(&e)),
        };
        if md.dev() != self.root_dev[pos] || Stamp::from_md(&md) != rec.stamp {
            return Err(self.stale());
        }
        self.stats.cold_resolves.fetch_add(1, Ordering::Relaxed);
        let mut c = self.core.write().unwrap();
        if let Some(n) = c.nodes.get(&id) {
            return Ok(n.clone());
        }
        let node = self.make_node(id, pos, rel, rec.parent, &md);
        c.nodes.insert(id, node.clone());
        Ok(node)
    }

    /// Gives the file at `rel` a logical id (a new one, or the one its inode
    /// already has) and a warm node. The id is in the journal before this
    /// returns, so a reply that carries it can never outrun the journal.
    fn intern(
        &self,
        view: usize,
        rel: PathBuf,
        parent: fileid3,
        md: &Metadata,
    ) -> Result<Arc<Node>, nfsstat3> {
        if md.dev() != self.root_dev[view] {
            // A mount point or another volume inside the tree: inode numbers
            // are only unique per device, so it cannot be named safely.
            self.stats.crossdev_hidden.fetch_add(1, Ordering::Relaxed);
            return Err(nfsstat3::NFS3ERR_NOENT);
        }
        let vid = self.vids[view];
        let stamp = Stamp::from_md(md);
        {
            let c = self.core.read().unwrap();
            if let Some(id) = c.by_ino.get(&(vid, stamp.ino)) {
                if let (Some(n), Some(r)) = (c.nodes.get(id), c.recs.get(id)) {
                    if r.stamp == stamp && n.stamp == stamp {
                        // Hard links inside a tree share an inode; keep the first path.
                        return Ok(n.clone());
                    }
                }
            }
        }
        let mut c = self.core.write().unwrap();
        let existing = c.by_ino.get(&(vid, stamp.ino)).copied();
        let id = match existing {
            Some(id) => id,
            None => {
                let id = c.next_id;
                c.next_id += 1;
                id
            }
        };
        let mut rec = Rec {
            id,
            vid,
            parent,
            kind: if md.is_dir() { 0 } else { 1 },
            dev: md.dev(),
            stamp,
            path: rel.as_os_str().as_bytes().to_vec(),
        };
        let mut changed_stamp = false;
        if let Some(old) = c.recs.get(&id) {
            changed_stamp = old.stamp != stamp;
            if old.path != rec.path
                && rel_is_plain(&old.path)
                && std::fs::symlink_metadata(
                    self.views[view].src.join(OsStr::from_bytes(&old.path)),
                )
                .map(|m| m.ino() == stamp.ino && m.dev() == md.dev())
                .unwrap_or(false)
            {
                // The recorded path still names this inode (a hard link): keep it.
                rec.path = old.path.clone();
                rec.parent = old.parent;
            }
            if *old == rec {
                // Known row, no node yet (first touch after a restart).
                let node = self.make_node(
                    id,
                    view,
                    PathBuf::from(OsStr::from_bytes(&rec.path)),
                    rec.parent,
                    md,
                );
                c.nodes.insert(id, node.clone());
                return Ok(node);
            }
        }
        if changed_stamp {
            // The pinned source changed under us. The row is rewritten, so
            // handles issued for the old content stop verifying.
            self.stats.pinned_violations.fetch_add(1, Ordering::Relaxed);
            let mut fds = self.fds.lock().unwrap();
            fds.map.remove(&(md.dev(), md.ino()));
        }
        if let Some(j) = c.journal.as_mut() {
            j.append_rec(&rec).map_err(|e| io_err(&e))?;
        }
        let node = self.make_node(
            id,
            view,
            PathBuf::from(OsStr::from_bytes(&rec.path)),
            rec.parent,
            md,
        );
        c.nodes.insert(id, node.clone());
        c.by_ino.insert((vid, stamp.ino), id);
        c.recs.insert(id, rec);
        Ok(node)
    }

    fn git_node(&self, view: usize, parent: fileid3) -> Option<Arc<Node>> {
        let content = self.git_files[view].as_ref()?;
        let id = GIT_ID_BASE + self.vids[view] as u64;
        if let Some(n) = self.core.read().unwrap().nodes.get(&id) {
            return Some(n.clone());
        }
        let node = Arc::new(Node {
            src_key: (0, 0),
            view,
            path: PathBuf::from(".git"),
            parent,
            kind: Kind::GitFile,
            attr: fattr3 {
                ftype: ftype3::NF3REG,
                mode: 0o444,
                nlink: 1,
                uid: self.uid,
                gid: self.gid,
                size: content.len() as u64,
                used: 4096,
                rdev: specdata3::default(),
                fsid: FSID,
                fileid: id,
                atime: self.started,
                mtime: self.started,
                ctime: self.started,
            },
            stamp: self.git_stamps[view].unwrap_or_default(),
            entries: OnceLock::new(),
        });
        self.core.write().unwrap().nodes.insert(id, node.clone());
        Some(node)
    }

    fn view_root(&self, view: usize) -> Result<Arc<Node>, nfsstat3> {
        let md = std::fs::symlink_metadata(&self.views[view].src).map_err(|e| io_err(&e))?;
        self.intern(view, PathBuf::new(), ROOT_ID, &md)
    }

    fn list(&self, dir_id: fileid3, dir: &Node) -> Result<Listing, nfsstat3> {
        if let Some(e) = dir.entries.get() {
            return Ok(e.clone());
        }
        let mut out: Vec<(Vec<u8>, fileid3)> = Vec::new();
        match dir.kind {
            Kind::Root => {
                for (i, v) in self.views.iter().enumerate() {
                    let n = self.view_root(i)?;
                    out.push((v.name.clone().into_bytes(), n.attr.fileid));
                }
            }
            Kind::Dir => {
                let src = self.views[dir.view].src.join(&dir.path);
                for ent in std::fs::read_dir(&src).map_err(|e| io_err(&e))? {
                    let ent = ent.map_err(|e| io_err(&e))?;
                    let md = ent.metadata().map_err(|e| io_err(&e))?;
                    let name = ent.file_name();
                    match self.intern(dir.view, dir.path.join(&name), dir_id, &md) {
                        Ok(n) => out.push((name.as_bytes().to_vec(), n.attr.fileid)),
                        Err(nfsstat3::NFS3ERR_NOENT) => {} // other device: hidden, counted
                        Err(e) => return Err(e),
                    }
                }
                if dir.path.as_os_str().is_empty() {
                    if let Some(g) = self.git_node(dir.view, dir_id) {
                        out.push((b".git".to_vec(), g.attr.fileid));
                    }
                }
            }
            _ => return Err(nfsstat3::NFS3ERR_NOTDIR),
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        let arc = Arc::new(out);
        let _ = dir.entries.set(arc.clone());
        Ok(arc)
    }

    fn fd_limits(&self) -> (usize, usize) {
        self.fd_override.unwrap_or_else(fd_limits_now)
    }

    /// Takes every cached file out of the cache. The caller drops the result after the lock is
    /// released, so closing descriptors never happens under the cache lock.
    fn take_cached(&self) -> Vec<Arc<OpenFile>> {
        let mut c = self.fds.lock().unwrap();
        c.order.clear();
        c.map.drain().map(|(_, f)| f).collect()
    }

    fn open_fd(&self, node: &Node) -> Result<Arc<OpenFile>, nfsstat3> {
        let key = node.src_key;
        if let Some(f) = self.fds.lock().unwrap().map.get(&key) {
            return Ok(f.clone());
        }
        let (cap, budget) = self.fd_limits();
        // Budget the outstanding opens, not only the cached ones: readers hold files too.
        if self.live_fds.load(Ordering::Relaxed) >= budget {
            drop(self.take_cached());
            if self.live_fds.load(Ordering::Relaxed) >= budget {
                self.stats
                    .fd_budget_refusals
                    .fetch_add(1, Ordering::Relaxed);
                return Err(nfsstat3::NFS3ERR_JUKEBOX);
            }
        }
        let path = self.views[node.view].src.join(&node.path);
        let opened = match File::open(&path) {
            Err(e) if matches!(e.raw_os_error(), Some(libc::EMFILE | libc::ENFILE)) => {
                // Out of descriptors: drop every cached one and try once more. Files that
                // readers still hold stay open until they finish, so this can still fail;
                // the error then reaches the client as JUKEBOX and it retries.
                self.stats.fd_cache_clears.fetch_add(1, Ordering::Relaxed);
                drop(self.take_cached());
                File::open(&path)
            }
            other => other,
        };
        let file = match opened {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // The node was valid when it was made; its file is gone.
                self.stats.pinned_violations.fetch_add(1, Ordering::Relaxed);
                return Err(self.stale());
            }
            Err(e) => {
                self.stats.fd_open_failures.fetch_add(1, Ordering::Relaxed);
                self.stats
                    .fd_last_errno
                    .store(e.raw_os_error().unwrap_or(-1) as i64, Ordering::Relaxed);
                return Err(io_err(&e));
            }
        };
        self.live_fds.fetch_add(1, Ordering::Relaxed);
        let of = Arc::new(OpenFile {
            file,
            live: self.live_fds.clone(),
        });
        let mut evicted = Vec::new();
        let mut c = self.fds.lock().unwrap();
        if let Some(existing) = c.map.get(&key) {
            // Another reader opened the same file meanwhile: share theirs, close ours.
            let existing = existing.clone();
            drop(c);
            drop(of);
            return Ok(existing);
        }
        while c.map.len() >= cap {
            match c.order.pop_front() {
                Some(old) => {
                    if let Some(f) = c.map.remove(&old) {
                        evicted.push(f);
                    }
                }
                None => break,
            }
        }
        c.map.insert(key, of.clone());
        c.order.push_back(key);
        drop(c);
        drop(evicted); // closed outside the lock
        Ok(of)
    }

    /// Test hook: overrides the cache size and the open-file budget.
    #[doc(hidden)]
    pub fn with_fd_limits(mut self, cap: usize, budget: usize) -> Self {
        self.fd_override = Some((cap, budget));
        self
    }

    /// Test hook: opens a file and returns a guard that keeps it open.
    #[doc(hidden)]
    pub fn hold_open(&self, id: fileid3) -> Result<Box<dyn std::any::Any + Send + Sync>, nfsstat3> {
        let node = self.node(id)?;
        Ok(Box::new(self.open_fd(&node)?))
    }

    /// Open files alive now (cached plus held).
    pub fn live_fds(&self) -> usize {
        self.live_fds.load(Ordering::Relaxed)
    }

    /// The id's persistent view id and the stamp its handle is bound to.
    fn identity_of(&self, id: fileid3) -> Option<(u16, Stamp)> {
        if id == ROOT_ID {
            return Some((ROOT_VID, Stamp::default()));
        }
        if (GIT_ID_BASE..GIT_ID_BASE + 0x1_0000).contains(&id) {
            let vid = (id - GIT_ID_BASE) as u16;
            let pos = *self.vid_pos.get(&vid)?;
            return Some((vid, self.git_stamps[pos]?));
        }
        self.core
            .read()
            .unwrap()
            .recs
            .get(&id)
            .map(|r| (r.vid, r.stamp))
    }
}

impl PassthroughFs {
    fn lookup_impl(&self, dirid: fileid3, filename: &filename3) -> Result<fileid3, nfsstat3> {
        let dir = self.node(dirid)?;
        let name: &[u8] = filename.as_ref();
        if name == b"." {
            return Ok(dirid);
        }
        if name == b".." {
            return Ok(dir.parent);
        }
        if name.is_empty() || name.contains(&b'/') {
            return Err(nfsstat3::NFS3ERR_NOENT);
        }
        match dir.kind {
            Kind::Root => {
                let v = self
                    .views
                    .iter()
                    .position(|v| v.name.as_bytes() == name)
                    .ok_or(nfsstat3::NFS3ERR_NOENT)?;
                Ok(self.view_root(v)?.attr.fileid)
            }
            Kind::Dir => {
                if let Some(entries) = dir.entries.get() {
                    // Exact match is the fast path. A miss falls through to
                    // lstat so the source volume decides case and Unicode
                    // equivalence (APFS: insensitive, preserving).
                    if let Ok(i) = entries.binary_search_by(|e| e.0.as_slice().cmp(name)) {
                        return Ok(entries[i].1);
                    }
                }
                if dir.path.as_os_str().is_empty() && name == b".git" {
                    return self
                        .git_node(dir.view, dirid)
                        .map(|n| n.attr.fileid)
                        .ok_or(nfsstat3::NFS3ERR_NOENT);
                }
                let rel = dir.path.join(OsStr::from_bytes(name));
                let md = std::fs::symlink_metadata(self.views[dir.view].src.join(&rel))
                    .map_err(|e| io_err(&e))?;
                Ok(self.intern(dir.view, rel, dirid, &md)?.attr.fileid)
            }
            _ => Err(nfsstat3::NFS3ERR_NOTDIR),
        }
    }

    fn getattr_impl(&self, id: fileid3) -> Result<fattr3, nfsstat3> {
        Ok(self.node(id)?.attr)
    }

    fn read_impl(&self, id: fileid3, offset: u64, count: u32) -> Result<(Vec<u8>, bool), nfsstat3> {
        let node = self.node(id)?;
        match node.kind {
            Kind::GitFile => {
                let c = self.git_files[node.view]
                    .as_ref()
                    .ok_or(nfsstat3::NFS3ERR_IO)?;
                let start = (offset as usize).min(c.len());
                let end = (start + count as usize).min(c.len());
                return Ok((c[start..end].to_vec(), end == c.len()));
            }
            Kind::Other => {}
            Kind::Dir | Kind::Root => return Err(nfsstat3::NFS3ERR_ISDIR),
        }
        if !matches!(node.attr.ftype, ftype3::NF3REG) {
            return Err(nfsstat3::NFS3ERR_INVAL);
        }
        let f = self.open_fd(&node)?;
        // Pinned-source check, on every read: the open file must still be the
        // file this node was made from. A replaced or modified source is an
        // error (STALE), never other bytes under this id.
        let md = f.file.metadata().map_err(|e| io_err(&e))?;
        if Stamp::from_md(&md) != node.stamp {
            self.stats.pinned_violations.fetch_add(1, Ordering::Relaxed);
            self.fds.lock().unwrap().map.remove(&node.src_key);
            return Err(self.stale());
        }
        let size = node.attr.size;
        if offset >= size {
            return Ok((Vec::new(), true));
        }
        let want = (count as u64).min(size - offset) as usize;
        let mut buf = vec![0u8; want];
        let mut got = 0;
        while got < want {
            match f.file.read_at(&mut buf[got..], offset + got as u64) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(io_err(&e)),
            }
        }
        buf.truncate(got);
        self.stats
            .read_bytes
            .fetch_add(got as u64, Ordering::Relaxed);
        Ok((buf, offset + got as u64 >= size))
    }

    fn readdir_impl(
        &self,
        dirid: fileid3,
        start_after: fileid3,
        max_entries: usize,
    ) -> Result<ReadDirResult, nfsstat3> {
        let dir = self.node(dirid)?;
        let entries = self.list(dirid, &dir)?;
        let start = if start_after == 0 {
            0
        } else {
            entries
                .iter()
                .position(|e| e.1 == start_after)
                .map(|i| i + 1)
                .ok_or(nfsstat3::NFS3ERR_BAD_COOKIE)?
        };
        let max = max_entries.max(1);
        let mut out = ReadDirResult::default();
        for (name, id) in entries.iter().skip(start).take(max) {
            let attr = self.node(*id)?.attr;
            out.entries.push(DirEntry {
                fileid: *id,
                name: name.clone().into(),
                attr,
            });
        }
        out.end = start + out.entries.len() >= entries.len();
        Ok(out)
    }

    fn readlink_impl(&self, id: fileid3) -> Result<nfspath3, nfsstat3> {
        let node = self.node(id)?;
        if node.kind != Kind::Other {
            return Err(nfsstat3::NFS3ERR_INVAL);
        }
        let full = self.views[node.view].src.join(&node.path);
        let md = std::fs::symlink_metadata(&full).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => self.stale(),
            _ => io_err(&e),
        })?;
        if Stamp::from_md(&md) != node.stamp {
            self.stats.pinned_violations.fetch_add(1, Ordering::Relaxed);
            return Err(self.stale());
        }
        let t = std::fs::read_link(&full).map_err(|e| io_err(&e))?;
        Ok(t.as_os_str().as_bytes().to_vec().into())
    }
}

#[async_trait]
impl NFSFileSystem for PassthroughFs {
    fn capabilities(&self) -> VFSCapabilities {
        VFSCapabilities::ReadOnly
    }

    fn root_dir(&self) -> fileid3 {
        ROOT_ID
    }

    async fn lookup(&self, dirid: fileid3, filename: &filename3) -> Result<fileid3, nfsstat3> {
        let t = std::time::Instant::now();
        let r = self.lookup_impl(dirid, filename);
        self.stats.record(Op::Lookup, t, &r);
        r
    }

    async fn getattr(&self, id: fileid3) -> Result<fattr3, nfsstat3> {
        let t = std::time::Instant::now();
        let r = self.getattr_impl(id);
        self.stats.record(Op::Getattr, t, &r);
        r
    }

    async fn setattr(&self, _id: fileid3, _setattr: sattr3) -> Result<fattr3, nfsstat3> {
        self.stats.write_attempt();
        Err(nfsstat3::NFS3ERR_ROFS)
    }

    async fn read(
        &self,
        id: fileid3,
        offset: u64,
        count: u32,
    ) -> Result<(Vec<u8>, bool), nfsstat3> {
        let t = std::time::Instant::now();
        let r = self.read_impl(id, offset, count);
        self.stats.record(Op::Read, t, &r);
        r
    }

    async fn write(&self, _id: fileid3, _offset: u64, _data: &[u8]) -> Result<fattr3, nfsstat3> {
        self.stats.write_attempt();
        Err(nfsstat3::NFS3ERR_ROFS)
    }

    async fn create(
        &self,
        _dirid: fileid3,
        _filename: &filename3,
        _attr: sattr3,
    ) -> Result<(fileid3, fattr3), nfsstat3> {
        self.stats.write_attempt();
        Err(nfsstat3::NFS3ERR_ROFS)
    }

    async fn create_exclusive(
        &self,
        _dirid: fileid3,
        _filename: &filename3,
    ) -> Result<fileid3, nfsstat3> {
        self.stats.write_attempt();
        Err(nfsstat3::NFS3ERR_ROFS)
    }

    async fn mkdir(
        &self,
        _dirid: fileid3,
        _dirname: &filename3,
    ) -> Result<(fileid3, fattr3), nfsstat3> {
        self.stats.write_attempt();
        Err(nfsstat3::NFS3ERR_ROFS)
    }

    async fn remove(&self, _dirid: fileid3, _filename: &filename3) -> Result<(), nfsstat3> {
        self.stats.write_attempt();
        Err(nfsstat3::NFS3ERR_ROFS)
    }

    async fn rename(
        &self,
        _from_dirid: fileid3,
        _from_filename: &filename3,
        _to_dirid: fileid3,
        _to_filename: &filename3,
    ) -> Result<(), nfsstat3> {
        self.stats.write_attempt();
        Err(nfsstat3::NFS3ERR_ROFS)
    }

    async fn readdir(
        &self,
        dirid: fileid3,
        start_after: fileid3,
        max_entries: usize,
    ) -> Result<ReadDirResult, nfsstat3> {
        let t = std::time::Instant::now();
        let r = self.readdir_impl(dirid, start_after, max_entries);
        self.stats.record(Op::Readdir, t, &r);
        r
    }

    async fn symlink(
        &self,
        _dirid: fileid3,
        _linkname: &filename3,
        _symlink: &nfspath3,
        _attr: &sattr3,
    ) -> Result<(fileid3, fattr3), nfsstat3> {
        self.stats.write_attempt();
        Err(nfsstat3::NFS3ERR_ROFS)
    }

    async fn readlink(&self, id: fileid3) -> Result<nfspath3, nfsstat3> {
        let t = std::time::Instant::now();
        let r = self.readlink_impl(id);
        self.stats.record(Op::Readlink, t, &r);
        r
    }

    // Handle: version || view id || logical id || HMAC tag (see identity.rs). The
    // tag is bound to the identity stamp in the id table, so a handle stops
    // verifying when the file behind its id has changed.
    fn id_to_fh(&self, id: fileid3) -> nfs_fh3 {
        let data = match self.identity_of(id) {
            Some((vid, stamp)) => self.key.issue(vid, id, &stamp),
            // Not an id this server issued: a handle that can never verify.
            None => self.key.issue(0xFFFE, id, &Stamp::default()),
        };
        nfs_fh3 { data }
    }

    fn fh_to_id(&self, fh: &nfs_fh3) -> Result<fileid3, nfsstat3> {
        let (vid, id, tag) = Key::parse(&fh.data).ok_or(nfsstat3::NFS3ERR_BADHANDLE)?;
        match self.identity_of(id) {
            Some((v, stamp)) if v == vid && self.key.verify(vid, id, &stamp, tag) => Ok(id),
            _ => Err(self.stale()),
        }
    }
}
