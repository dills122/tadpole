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
//! caching attributes and open file descriptors. See docs/gates/vfs-v1.md.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{File, Metadata};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, FileTypeExt, MetadataExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use async_trait::async_trait;
use nfsserve::nfs::{
    fattr3, fileid3, filename3, ftype3, nfs_fh3, nfspath3, nfsstat3, nfstime3, sattr3, specdata3,
};
use nfsserve::vfs::{DirEntry, NFSFileSystem, ReadDirResult, VFSCapabilities};

/// Id of the synthetic directory that lists the views.
pub const ROOT_ID: fileid3 = 1;
const FSID: u64 = 0x7470_7631; // "tpv1"
const GIT_FILE_BIT: u64 = 1 << 55;
const MAX_FD_CACHE: usize = 2048;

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
    fds: Mutex<HashMap<fileid3, Arc<File>>>,
    secret: [u8; 16],
    uid: u32,
    gid: u32,
    started: nfstime3,
    /// Counts of protocol-level calls, for the results file.
    pub stats: Stats,
}

#[derive(Default)]
pub struct Stats {
    pub lookups: AtomicU64,
    pub getattrs: AtomicU64,
    pub readdirs: AtomicU64,
    pub reads: AtomicU64,
    pub read_bytes: AtomicU64,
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
            fds: Mutex::new(HashMap::new()),
            secret,
            uid,
            gid,
            started: to_time(now.as_secs() as i64, now.subsec_nanos() as i64),
            stats: Stats::default(),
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

    fn open(&self, id: fileid3, node: &Node) -> Result<Arc<File>, nfsstat3> {
        if let Some(f) = self.fds.lock().unwrap().get(&id) {
            return Ok(f.clone());
        }
        let f = Arc::new(
            File::open(self.views[node.view].src.join(&node.path)).map_err(|e| io_err(&e))?,
        );
        let mut fds = self.fds.lock().unwrap();
        if fds.len() >= MAX_FD_CACHE {
            fds.clear();
        }
        fds.insert(id, f.clone());
        Ok(f)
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
        self.stats.lookups.fetch_add(1, Ordering::Relaxed);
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

    async fn getattr(&self, id: fileid3) -> Result<fattr3, nfsstat3> {
        self.stats.getattrs.fetch_add(1, Ordering::Relaxed);
        Ok(self.node(id)?.attr)
    }

    async fn setattr(&self, _id: fileid3, _setattr: sattr3) -> Result<fattr3, nfsstat3> {
        Err(nfsstat3::NFS3ERR_ROFS)
    }

    async fn read(
        &self,
        id: fileid3,
        offset: u64,
        count: u32,
    ) -> Result<(Vec<u8>, bool), nfsstat3> {
        self.stats.reads.fetch_add(1, Ordering::Relaxed);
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
        let f = self.open(id, &node)?;
        let size = node.attr.size;
        if offset >= size {
            return Ok((Vec::new(), true));
        }
        let want = (count as u64).min(size - offset) as usize;
        let mut buf = vec![0u8; want];
        let mut got = 0;
        while got < want {
            match f.read_at(&mut buf[got..], offset + got as u64) {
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

    async fn write(&self, _id: fileid3, _offset: u64, _data: &[u8]) -> Result<fattr3, nfsstat3> {
        Err(nfsstat3::NFS3ERR_ROFS)
    }

    async fn create(
        &self,
        _dirid: fileid3,
        _filename: &filename3,
        _attr: sattr3,
    ) -> Result<(fileid3, fattr3), nfsstat3> {
        Err(nfsstat3::NFS3ERR_ROFS)
    }

    async fn create_exclusive(
        &self,
        _dirid: fileid3,
        _filename: &filename3,
    ) -> Result<fileid3, nfsstat3> {
        Err(nfsstat3::NFS3ERR_ROFS)
    }

    async fn mkdir(
        &self,
        _dirid: fileid3,
        _dirname: &filename3,
    ) -> Result<(fileid3, fattr3), nfsstat3> {
        Err(nfsstat3::NFS3ERR_ROFS)
    }

    async fn remove(&self, _dirid: fileid3, _filename: &filename3) -> Result<(), nfsstat3> {
        Err(nfsstat3::NFS3ERR_ROFS)
    }

    async fn rename(
        &self,
        _from_dirid: fileid3,
        _from_filename: &filename3,
        _to_dirid: fileid3,
        _to_filename: &filename3,
    ) -> Result<(), nfsstat3> {
        Err(nfsstat3::NFS3ERR_ROFS)
    }

    async fn readdir(
        &self,
        dirid: fileid3,
        start_after: fileid3,
        max_entries: usize,
    ) -> Result<ReadDirResult, nfsstat3> {
        self.stats.readdirs.fetch_add(1, Ordering::Relaxed);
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

    async fn symlink(
        &self,
        _dirid: fileid3,
        _linkname: &filename3,
        _symlink: &nfspath3,
        _attr: &sattr3,
    ) -> Result<(fileid3, fattr3), nfsstat3> {
        Err(nfsstat3::NFS3ERR_ROFS)
    }

    async fn readlink(&self, id: fileid3) -> Result<nfspath3, nfsstat3> {
        let node = self.node(id)?;
        if node.kind != Kind::Other {
            return Err(nfsstat3::NFS3ERR_INVAL);
        }
        let t = std::fs::read_link(self.views[node.view].src.join(&node.path))
            .map_err(|e| io_err(&e))?;
        Ok(t.as_os_str().as_bytes().to_vec().into())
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
