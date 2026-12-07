//! Shared helpers for the restart tests: a minimal in-process NFSv3 and MOUNT
//! client over TCP (the same wire code as `src/bin/tpv1-bench.rs`, plus MNT,
//! READDIR and typed replies), an in-process server that can be killed, and a
//! source-tree snapshot used to prove nothing wrote to the pinned source.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use nfsserve::tcp::{NFSTcp, NFSTcpListener};
use treepool_vfs_v1::identity::ExportError;
use treepool_vfs_v1::{PassthroughFs, ViewSpec};

pub const NFS3_OK: u32 = 0;
pub const NFS3ERR_STALE: u32 = 70;
pub const NFS3ERR_BADHANDLE: u32 = 10001;
pub const EXPORT: &str = "tpv2";

fn put_u32(b: &mut Vec<u8>, v: u32) {
    b.extend_from_slice(&v.to_be_bytes());
}
fn put_u64(b: &mut Vec<u8>, v: u64) {
    b.extend_from_slice(&v.to_be_bytes());
}
fn put_opaque(b: &mut Vec<u8>, d: &[u8]) {
    put_u32(b, d.len() as u32);
    b.extend_from_slice(d);
    b.resize(b.len() + (4 - d.len() % 4) % 4, 0);
}

/// A cursor over reply bytes.
pub struct Cur<'a>(&'a [u8], usize);
impl<'a> Cur<'a> {
    pub fn u32(&mut self) -> u32 {
        let v = u32::from_be_bytes(self.0[self.1..self.1 + 4].try_into().unwrap());
        self.1 += 4;
        v
    }
    pub fn u64(&mut self) -> u64 {
        let v = u64::from_be_bytes(self.0[self.1..self.1 + 8].try_into().unwrap());
        self.1 += 8;
        v
    }
    pub fn opaque(&mut self) -> Vec<u8> {
        let n = self.u32() as usize;
        let v = self.0[self.1..self.1 + n].to_vec();
        self.1 += n + (4 - n % 4) % 4;
        v
    }
    pub fn skip(&mut self, n: usize) {
        self.1 += n;
    }
    /// post_op_attr: returns the attributes if present.
    pub fn post_op_attr(&mut self) -> Option<Attr> {
        if self.u32() == 1 {
            Some(self.fattr3())
        } else {
            None
        }
    }
    pub fn fattr3(&mut self) -> Attr {
        let ftype = self.u32();
        let mode = self.u32();
        let nlink = self.u32();
        self.skip(8); // uid gid
        let size = self.u64();
        self.skip(8 + 8 + 8); // used rdev fsid
        let fileid = self.u64();
        self.skip(8); // atime
        let mtime = (self.u32(), self.u32());
        let ctime = (self.u32(), self.u32());
        Attr {
            ftype,
            mode,
            nlink,
            size,
            fileid,
            mtime,
            ctime,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attr {
    pub ftype: u32,
    pub mode: u32,
    pub nlink: u32,
    pub size: u64,
    pub fileid: u64,
    pub mtime: (u32, u32),
    pub ctime: (u32, u32),
}

pub struct Rpc {
    s: TcpStream,
    xid: u32,
}

impl Rpc {
    pub fn connect(port: u16) -> std::io::Result<Rpc> {
        let s = TcpStream::connect(("127.0.0.1", port))?;
        s.set_nodelay(true)?;
        s.set_read_timeout(Some(Duration::from_secs(20)))?;
        Ok(Rpc { s, xid: 1 })
    }

    /// One ONC RPC call. Returns the result bytes after the accepted-reply header.
    pub fn call(
        &mut self,
        prog: u32,
        vers: u32,
        procn: u32,
        args: &[u8],
    ) -> std::io::Result<Vec<u8>> {
        self.xid += 1;
        let mut m = Vec::with_capacity(64 + args.len());
        for v in [self.xid, 0, 2, prog, vers, procn, 0, 0, 0, 0] {
            put_u32(&mut m, v);
        }
        m.extend_from_slice(args);
        let mut out = ((m.len() as u32) | 0x8000_0000).to_be_bytes().to_vec();
        out.extend_from_slice(&m);
        self.s.write_all(&out)?;
        let mut reply = Vec::new();
        loop {
            let mut h = [0u8; 4];
            self.s.read_exact(&mut h)?;
            let h = u32::from_be_bytes(h);
            let n = (h & 0x7fff_ffff) as usize;
            let at = reply.len();
            reply.resize(at + n, 0);
            self.s.read_exact(&mut reply[at..])?;
            if h & 0x8000_0000 != 0 {
                break;
            }
        }
        let u = |o: usize| u32::from_be_bytes(reply[o..o + 4].try_into().unwrap());
        assert_eq!(u(0), self.xid, "xid");
        assert_eq!((u(4), u(8)), (1, 0), "reply accepted");
        let vlen = u(16) as usize;
        let acc = 20 + vlen + (4 - vlen % 4) % 4;
        assert_eq!(u(acc), 0, "accept status");
        Ok(reply.split_off(acc + 4))
    }

    fn nfs(&mut self, procn: u32, args: &[u8]) -> std::io::Result<Vec<u8>> {
        self.call(100003, 3, procn, args)
    }

    /// MOUNT MNT of `/<EXPORT>/<path>`: the root handle of that view.
    pub fn mnt(&mut self, export: &str, path: &str) -> std::io::Result<Result<Vec<u8>, u32>> {
        let mut a = Vec::new();
        put_opaque(&mut a, format!("/{export}/{path}").as_bytes());
        let r = self.call(100005, 3, 1, &a)?;
        let mut c = Cur(&r, 0);
        Ok(match c.u32() {
            0 => Ok(c.opaque()),
            e => Err(e),
        })
    }

    pub fn getattr(&mut self, fh: &[u8]) -> std::io::Result<Result<Attr, u32>> {
        let mut a = Vec::new();
        put_opaque(&mut a, fh);
        let r = self.nfs(1, &a)?;
        let mut c = Cur(&r, 0);
        Ok(match c.u32() {
            0 => Ok(c.fattr3()),
            e => Err(e),
        })
    }

    pub fn lookup(
        &mut self,
        dir: &[u8],
        name: &str,
    ) -> std::io::Result<Result<(Vec<u8>, u64), u32>> {
        let mut a = Vec::new();
        put_opaque(&mut a, dir);
        put_opaque(&mut a, name.as_bytes());
        let r = self.nfs(3, &a)?;
        let mut c = Cur(&r, 0);
        Ok(match c.u32() {
            0 => {
                let fh = c.opaque();
                let attr = c.post_op_attr().expect("lookup returns attributes");
                Ok((fh, attr.fileid))
            }
            e => Err(e),
        })
    }

    /// READ one chunk: (bytes, eof).
    pub fn read(
        &mut self,
        fh: &[u8],
        off: u64,
        count: u32,
    ) -> std::io::Result<Result<(Vec<u8>, bool), u32>> {
        let mut a = Vec::new();
        put_opaque(&mut a, fh);
        put_u64(&mut a, off);
        put_u32(&mut a, count);
        let r = self.nfs(6, &a)?;
        let mut c = Cur(&r, 0);
        Ok(match c.u32() {
            0 => {
                c.post_op_attr();
                let _n = c.u32();
                let eof = c.u32() == 1;
                Ok((c.opaque(), eof))
            }
            e => Err(e),
        })
    }

    /// Reads a whole file in 32 KiB chunks.
    pub fn read_all(&mut self, fh: &[u8]) -> std::io::Result<Result<Vec<u8>, u32>> {
        let mut out = Vec::new();
        loop {
            match self.read(fh, out.len() as u64, 32768)? {
                Ok((d, eof)) => {
                    out.extend_from_slice(&d);
                    if eof {
                        return Ok(Ok(out));
                    }
                    assert!(!d.is_empty(), "no progress");
                }
                Err(e) => return Ok(Err(e)),
            }
        }
    }

    /// READDIR of a small directory in one reply: (name, fileid) pairs.
    pub fn readdir(&mut self, dir: &[u8]) -> std::io::Result<Result<Vec<(String, u64)>, u32>> {
        let mut a = Vec::new();
        put_opaque(&mut a, dir);
        put_u64(&mut a, 0);
        a.extend_from_slice(&[0u8; 8]);
        put_u32(&mut a, 1 << 20);
        let r = self.nfs(16, &a)?;
        let mut c = Cur(&r, 0);
        let st = c.u32();
        if st != 0 {
            return Ok(Err(st));
        }
        c.post_op_attr();
        c.skip(8); // cookieverf
        let mut out = Vec::new();
        while c.u32() == 1 {
            let fileid = c.u64();
            let name = String::from_utf8(c.opaque()).unwrap();
            let _cookie = c.u64();
            out.push((name, fileid));
        }
        assert_eq!(c.u32(), 1, "eof");
        Ok(Ok(out))
    }
}

/// An in-process server on its own runtime. `kill` drops the runtime: every
/// task and socket goes away with no shutdown code and no flush, which is what
/// SIGKILL does to this server's memory. The state directory is the only thing
/// that survives.
pub struct Server {
    rt: Option<tokio::runtime::Runtime>,
    pub port: u16,
    pub stats: std::sync::Arc<treepool_vfs_v1::Stats>,
    pub recovery: treepool_vfs_v1::identity::Recovery,
}

impl Server {
    pub fn start(views: Vec<ViewSpec>, state: &Path, port: u16) -> Result<Server, ExportError> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let fs = PassthroughFs::open(views, state)?;
        Self::serve(rt, fs, port)
    }

    pub fn serve(
        rt: tokio::runtime::Runtime,
        fs: PassthroughFs,
        port: u16,
    ) -> Result<Server, ExportError> {
        let stats = fs.stats.clone();
        let recovery = fs.recovery().clone();
        let mut l = rt
            .block_on(NFSTcpListener::bind(&format!("127.0.0.1:{port}"), fs))
            .map_err(ExportError::Io)?;
        l.with_export_name(EXPORT);
        let port = l.get_listen_port();
        rt.spawn(async move {
            let _ = l.handle_forever().await;
        });
        Ok(Server {
            rt: Some(rt),
            port,
            stats,
            recovery,
        })
    }

    /// Abrupt stop. Waits only until the runtime's threads have dropped their
    /// tasks (so file locks and sockets are closed), never for a graceful drain.
    pub fn kill(mut self) {
        self.rt
            .take()
            .unwrap()
            .shutdown_timeout(Duration::from_secs(10));
    }
}

pub struct Tmp(pub PathBuf);
impl Tmp {
    pub fn new(tag: &str) -> Tmp {
        let mut b = [0u8; 8];
        treepool_vfs_v1::random_bytes(&mut b);
        let p = std::env::temp_dir().join(format!("tpv2-{tag}-{:x}", u64::from_le_bytes(b)));
        std::fs::create_dir_all(&p).unwrap();
        Tmp(std::fs::canonicalize(p).unwrap())
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Everything about a tree that a write would change, except atime.
pub fn snapshot(root: &Path) -> Vec<String> {
    use std::os::unix::fs::MetadataExt;
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let e = e.unwrap();
            let md = std::fs::symlink_metadata(e.path()).unwrap();
            let content = if md.is_file() {
                std::fs::read(e.path()).unwrap().len()
            } else {
                0
            };
            out.push(format!(
                "{} ino={} size={} mode={:o} mtime={}.{} ctime={}.{} nlink={} len={}",
                e.path().strip_prefix(root).unwrap().display(),
                md.ino(),
                md.size(),
                md.mode(),
                md.mtime(),
                md.mtime_nsec(),
                md.ctime(),
                md.ctime_nsec(),
                md.nlink(),
                content
            ));
            if md.is_dir() {
                stack.push(e.path());
            }
        }
    }
    out.sort();
    out
}

/// Builds the fixture. Every file's bytes contain its own path, so a read that
/// returned another file's bytes cannot match.
pub fn make_src(src: &Path) {
    use std::os::unix::fs::symlink;
    for (rel, extra) in [
        ("a.txt", 0usize),
        ("b.txt", 0),
        ("c.txt", 0),
        ("e.txt", 0),
        ("sub/d.txt", 0),
        ("sub/big.bin", 300_000),
        ("deep/x/y/z.txt", 0),
    ] {
        let p = src.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let mut body = format!("content of {rel}\n").into_bytes();
        for i in 0..extra {
            body.push(b'a' + ((i * 7 + rel.len()) % 26) as u8);
        }
        std::fs::write(p, body).unwrap();
    }
    symlink("a.txt", src.join("link")).unwrap();
}

pub fn expected_bytes(src: &Path, rel: &str) -> Vec<u8> {
    std::fs::read(src.join(rel)).unwrap()
}
