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

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::OsStr;
use std::fs::{File, Metadata};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, FileTypeExt, MetadataExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use async_trait::async_trait;
use nfsserve::nfs::{
    fattr3, fileid3, filename3, ftype3, nfs_fh3, nfspath3, nfsstat3, nfstime3, sattr3, specdata3,
};
use nfsserve::vfs::{DirEntry, NFSFileSystem, ReadDirResult, VFSCapabilities};

pub mod rpcclient;

/// Id of the synthetic directory that lists the views.
pub const ROOT_ID: fileid3 = 1;
const FSID: u64 = 0x7470_7631; // "tpv1"
const GIT_FILE_BIT: u64 = 1 << 55;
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
    view: usize,
    path: PathBuf,
    parent: fileid3,
    kind: Kind,
    attr: fattr3,
    entries: OnceLock<Listing>,
}

pub struct PassthroughFs {
    views: Vec<ViewSpec>,
    git_files: Vec<Option<Vec<u8>>>,
    nodes: RwLock<HashMap<fileid3, Arc<Node>>>,
    fds: Mutex<FdCache>,
    /// Open files alive right now: cached ones plus any a reader still holds.
    live_fds: Arc<AtomicUsize>,
    fd_override: Option<(usize, usize)>,
    secret: [u8; 16],
    uid: u32,
    gid: u32,
    started: nfstime3,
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
            "{{\"ops\":{{{}}},\"errors\":{{{}}},\"read_bytes\":{},\"fd_open_failures\":{},\"fd_last_errno\":{},\"fd_cache_clears\":{},\"fd_budget_refusals\":{}}}",
            ops.join(","),
            errs.join(","),
            self.read_bytes.load(Ordering::Relaxed),
            self.fd_open_failures.load(Ordering::Relaxed),
            self.fd_last_errno.load(Ordering::Relaxed),
            self.fd_cache_clears.load(Ordering::Relaxed),
            self.fd_budget_refusals.load(Ordering::Relaxed),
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

impl PassthroughFs {
    pub fn new(views: Vec<ViewSpec>) -> std::io::Result<Self> {
        assert!(views.len() < 120, "view index must fit the id encoding");
        let mut secret = [0u8; 16];
        random_bytes(&mut secret);
        // SAFETY: getuid and getgid have no preconditions.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let git_files = views
            .iter()
            .map(|v| {
                v.git_dir
                    .as_ref()
                    .map(|g| format!("gitdir: {}\n", g.display()).into_bytes())
            })
            .collect();
        let fs = PassthroughFs {
            views,
            git_files,
            nodes: RwLock::new(HashMap::new()),
            fds: Mutex::new(FdCache::default()),
            live_fds: Arc::new(AtomicUsize::new(0)),
            fd_override: None,
            secret,
            uid,
            gid,
            started: to_time(now.as_secs() as i64, now.subsec_nanos() as i64),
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
        fs.nodes.write().unwrap().insert(
            ROOT_ID,
            Arc::new(Node {
                src_key: (0, 0),
                view: 0,
                path: PathBuf::new(),
                parent: ROOT_ID,
                kind: Kind::Root,
                attr: root_attr,
                entries: OnceLock::new(),
            }),
        );
        Ok(fs)
    }

    fn view_base(view: usize) -> u64 {
        (view as u64 + 1) << 56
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

    fn node(&self, id: fileid3) -> Result<Arc<Node>, nfsstat3> {
        self.nodes
            .read()
            .unwrap()
            .get(&id)
            .cloned()
            .ok_or(nfsstat3::NFS3ERR_STALE)
    }

    /// Stats `view`'s `rel` path and interns a node for it.
    fn intern(&self, view: usize, rel: PathBuf, parent: fileid3, md: &Metadata) -> Arc<Node> {
        let ino = md.ino();
        assert!(ino < GIT_FILE_BIT, "inode too large for the id encoding");
        let id = Self::view_base(view) | ino;
        if let Some(n) = self.nodes.read().unwrap().get(&id) {
            // Hard links inside a tree share an inode; keep the first path.
            return n.clone();
        }
        let kind = if md.is_dir() { Kind::Dir } else { Kind::Other };
        let node = Arc::new(Node {
            src_key: (md.dev(), ino),
            view,
            path: rel,
            parent,
            kind,
            attr: self.attr_from(id, md),
            entries: OnceLock::new(),
        });
        self.nodes.write().unwrap().insert(id, node.clone());
        node
    }

    fn git_node(&self, view: usize, parent: fileid3) -> Option<Arc<Node>> {
        let content = self.git_files[view].as_ref()?;
        let id = Self::view_base(view) | GIT_FILE_BIT;
        if let Some(n) = self.nodes.read().unwrap().get(&id) {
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
            entries: OnceLock::new(),
        });
        self.nodes.write().unwrap().insert(id, node.clone());
        Some(node)
    }

    fn view_root(&self, view: usize) -> Result<Arc<Node>, nfsstat3> {
        let md = std::fs::symlink_metadata(&self.views[view].src).map_err(|e| io_err(&e))?;
        Ok(self.intern(view, PathBuf::new(), ROOT_ID, &md))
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
                    let n = self.intern(dir.view, dir.path.join(&name), dir_id, &md);
                    out.push((name.as_bytes().to_vec(), n.attr.fileid));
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

    fn open(&self, node: &Node) -> Result<Arc<OpenFile>, nfsstat3> {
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
        Ok(Box::new(self.open(&node)?))
    }

    /// Open files alive now (cached plus held).
    pub fn live_fds(&self) -> usize {
        self.live_fds.load(Ordering::Relaxed)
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
                Ok(self.intern(dir.view, rel, dirid, &md).attr.fileid)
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
        let f = self.open(&node)?;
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
        let t = std::fs::read_link(self.views[node.view].src.join(&node.path))
            .map_err(|e| io_err(&e))?;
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

    // File handles carry a per-run random secret, so a local process that did
    // not receive a handle from the mount protocol cannot forge one.
    fn id_to_fh(&self, id: fileid3) -> nfs_fh3 {
        let mut d = Vec::with_capacity(24);
        d.extend_from_slice(&self.secret);
        d.extend_from_slice(&id.to_le_bytes());
        nfs_fh3 { data: d }
    }

    fn fh_to_id(&self, fh: &nfs_fh3) -> Result<fileid3, nfsstat3> {
        if fh.data.len() != 24 {
            return Err(nfsstat3::NFS3ERR_BADHANDLE);
        }
        if fh.data[..16] != self.secret {
            return Err(nfsstat3::NFS3ERR_STALE);
        }
        Ok(u64::from_le_bytes(fh.data[16..24].try_into().unwrap()))
    }
}
