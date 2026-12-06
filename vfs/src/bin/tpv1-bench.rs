//! `tpv1-bench`: in-process microbenchmark of the passthrough server. No mount.
//!
//! tpv1-bench [--src DIR] [--files N]
//!
//! Layer 1 calls `PassthroughFs` directly (our code only). Layer 2 serves the
//! same filesystem on 127.0.0.1 and talks NFSv3 to it over TCP with a minimal
//! hand-written RPC client (our code plus nfsserve's protocol layer, without the
//! macOS client or kernel). Workloads mimic what `git status` does per tracked
//! file: LOOKUP + GETATTR, and, for a dirty file, a READ.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use nfsserve::nfs::{fileid3, nfs_fh3};
use nfsserve::tcp::{NFSTcp, NFSTcpListener};
use nfsserve::vfs::NFSFileSystem;
use treepool_vfs_v1::{PassthroughFs, ViewSpec, ROOT_ID};

struct Entry {
    dir: fileid3,
    name: Vec<u8>,
    id: fileid3,
}

fn make_tree(dir: &std::path::Path, files: usize) {
    std::fs::create_dir_all(dir).unwrap();
    let per = 100;
    for i in 0..files {
        let d = dir.join(format!("d{:02}", i / per));
        std::fs::create_dir_all(&d).unwrap();
        let size = 1024 + (i * 7919) % (15 * 1024);
        std::fs::write(
            d.join(format!("f{i:04}.txt")),
            vec![b'a' + (i % 26) as u8; size],
        )
        .unwrap();
    }
}

fn cpu_s() -> f64 {
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: valid pointer.
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    let tv = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    tv(ru.ru_utime) + tv(ru.ru_stime)
}

// ---- minimal ONC RPC / NFSv3 client ------------------------------------------
struct Rpc {
    s: TcpStream,
    xid: u32,
}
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
impl Rpc {
    fn connect(port: u16) -> Rpc {
        let s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_nodelay(true).unwrap();
        Rpc { s, xid: 1 }
    }
    /// Sends one NFS v3 call (program 100003) and returns the result bytes after the
    /// accepted-reply header. Panics if the call was not accepted.
    fn call(&mut self, procn: u32, args: &[u8]) -> Vec<u8> {
        self.xid += 1;
        let mut m = Vec::with_capacity(64 + args.len());
        for v in [self.xid, 0, 2, 100003, 3, procn, 0, 0, 0, 0] {
            put_u32(&mut m, v);
        }
        m.extend_from_slice(args);
        let hdr = (m.len() as u32) | 0x8000_0000;
        let mut out = hdr.to_be_bytes().to_vec();
        out.extend_from_slice(&m);
        self.s.write_all(&out).unwrap();
        let mut reply = Vec::new();
        loop {
            let mut h = [0u8; 4];
            self.s.read_exact(&mut h).unwrap();
            let h = u32::from_be_bytes(h);
            let n = (h & 0x7fff_ffff) as usize;
            let at = reply.len();
            reply.resize(at + n, 0);
            self.s.read_exact(&mut reply[at..]).unwrap();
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
        reply.split_off(acc + 4)
    }
    fn status(res: &[u8]) -> u32 {
        u32::from_be_bytes(res[0..4].try_into().unwrap())
    }
}

fn fh_args(fh: &nfs_fh3) -> Vec<u8> {
    let mut a = Vec::new();
    put_opaque(&mut a, &fh.data);
    a
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() as f64 - 1.0) * p) as usize]
}

fn main() {
    let mut files = 4300usize;
    let mut src: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--files" => files = args.next().unwrap().parse().unwrap(),
            "--src" => src = Some(args.next().unwrap().into()),
            _ => panic!("usage: tpv1-bench [--src DIR] [--files N]"),
        }
    }
    let tmp = std::env::temp_dir().join(format!("tpv1-bench-{}", std::process::id()));
    let src = src.unwrap_or_else(|| {
        make_tree(&tmp.join("src"), files);
        tmp.join("src")
    });
    let (soft, soft_after, hard) = treepool_vfs_v1::raise_nofile_limit();
    println!("RLIMIT_NOFILE soft {soft} -> {soft_after}, hard {hard}");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    println!("tokio worker threads (default runtime): {threads}");

    let fs = PassthroughFs::new(vec![ViewSpec {
        name: "v".into(),
        src,
        git_dir: None,
    }])
    .unwrap();
    // Discover every file with the fs API.
    let mut entries: Vec<Entry> = Vec::new();
    let mut dirs: Vec<(fileid3, usize)> = Vec::new();
    rt.block_on(async {
        let v = fs.lookup(ROOT_ID, &b"v".to_vec().into()).await.unwrap();
        let mut stack = vec![v];
        while let Some(d) = stack.pop() {
            let mut after = 0;
            let mut n = 0;
            loop {
                let r = fs.readdir(d, after, 1000).await.unwrap();
                for e in &r.entries {
                    after = e.fileid;
                    n += 1;
                    if matches!(e.attr.ftype, nfsserve::nfs::ftype3::NF3DIR) {
                        stack.push(e.fileid);
                    } else {
                        entries.push(Entry {
                            dir: d,
                            name: e.name.0.clone(),
                            id: e.fileid,
                        });
                    }
                }
                if r.end {
                    break;
                }
            }
            dirs.push((d, n));
        }
    });
    let nfiles = entries.len();
    println!("files {nfiles}, dirs {}", dirs.len());
    let fhs: Vec<(nfs_fh3, nfs_fh3, Vec<u8>)> = entries
        .iter()
        .map(|e| (fs.id_to_fh(e.dir), fs.id_to_fh(e.id), e.name.clone()))
        .collect();
    let dir_fhs: Vec<nfs_fh3> = dirs.iter().map(|d| fs.id_to_fh(d.0)).collect();
    let fs = Arc::new(fs);

    // ---------------- layer 1: PassthroughFs called directly ----------------
    println!("\n== layer 1: PassthroughFs in-process (our code only) ==");
    for (label, conc) in [("1 task", 1usize), ("10 tasks", 10)] {
        for (wl, read) in [
            ("stat-walk (lookup+getattr)", false),
            ("full read (lookup+getattr+read)", true),
        ] {
            let mut best = f64::MAX;
            let mut ops = 0u64;
            for _ in 0..3 {
                let t0 = Instant::now();
                ops = rt.block_on(async {
                    let mut hs = Vec::new();
                    for _ in 0..conc {
                        let fs = fs.clone();
                        let es: Vec<(fileid3, Vec<u8>, fileid3)> = entries
                            .iter()
                            .map(|e| (e.dir, e.name.clone(), e.id))
                            .collect();
                        hs.push(tokio::spawn(async move {
                            let mut n = 0u64;
                            for (d, name, id) in es {
                                let l = fs.lookup(d, &name.into()).await.unwrap();
                                assert_eq!(l, id);
                                fs.getattr(id).await.unwrap();
                                n += 2;
                                if read {
                                    fs.read(id, 0, 32768).await.unwrap();
                                    n += 1;
                                }
                            }
                            n
                        }));
                    }
                    let mut tot = 0;
                    for h in hs {
                        tot += h.await.unwrap();
                    }
                    tot
                });
                best = best.min(t0.elapsed().as_secs_f64());
            }
            println!(
                "{label:9} {wl:34} ops {ops:7}  wall {best:7.3}s  {:6.2} us/op  {:9.0} ops/s",
                best / ops as f64 * 1e6,
                ops as f64 / best
            );
        }
    }

    // ---------------- layer 2: NFS over loopback TCP ---------------------------
    println!("\n== layer 2: NFSv3 over 127.0.0.1 TCP to nfsserve + PassthroughFs (no mount, no macOS client) ==");
    let fs2 = Arc::try_unwrap(fs).ok().expect("single owner");
    let mut listener = rt
        .block_on(NFSTcpListener::bind("127.0.0.1:0", fs2))
        .unwrap();
    listener.with_export_name("bench");
    let port = listener.get_listen_port();
    let listener = Arc::new(listener);
    {
        let l = listener.clone();
        rt.spawn(async move {
            let _ = l.handle_forever().await;
        });
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    let fhs = Arc::new(fhs);
    let dir_fhs = Arc::new(dir_fhs);
    for conns in [1usize, 10] {
        for (wl, read) in [
            ("stat-walk (LOOKUP+GETATTR)", false),
            ("full read (LOOKUP+GETATTR+READ)", true),
        ] {
            let mut lat: Vec<f64> = Vec::new();
            let t0 = Instant::now();
            let c0 = cpu_s();
            let handles: Vec<_> = (0..conns)
                .map(|_| {
                    let fhs = fhs.clone();
                    std::thread::spawn(move || {
                        let mut rpc = Rpc::connect(port);
                        let mut lat = Vec::with_capacity(fhs.len() * 3);
                        for (dfh, ffh, name) in fhs.iter() {
                            let mut a = fh_args(dfh);
                            put_opaque(&mut a, name);
                            let t = Instant::now();
                            let r = rpc.call(3, &a);
                            lat.push(t.elapsed().as_secs_f64());
                            assert_eq!(Rpc::status(&r), 0, "lookup");
                            let t = Instant::now();
                            let r = rpc.call(1, &fh_args(ffh));
                            lat.push(t.elapsed().as_secs_f64());
                            assert_eq!(Rpc::status(&r), 0, "getattr");
                            if read {
                                let mut a = fh_args(ffh);
                                put_u64(&mut a, 0);
                                put_u32(&mut a, 32768);
                                let t = Instant::now();
                                let r = rpc.call(6, &a);
                                lat.push(t.elapsed().as_secs_f64());
                                assert_eq!(Rpc::status(&r), 0, "read");
                            }
                        }
                        lat
                    })
                })
                .collect();
            for h in handles {
                lat.extend(h.join().unwrap());
            }
            let wall = t0.elapsed().as_secs_f64();
            let cpu = cpu_s() - c0;
            let ops = lat.len() as f64;
            println!(
                "{conns:2} conn  {wl:34} ops {:7}  wall {wall:7.3}s  {:6.1} us/op wall  {:6.1} us/op process CPU (client+server)  p50 {:.0}us p99 {:.0}us max {:.0}us",
                lat.len(),
                wall / ops * 1e6 * conns as f64,
                cpu / ops * 1e6,
                pct(&mut lat.clone(), 0.5) * 1e6,
                pct(&mut lat.clone(), 0.99) * 1e6,
                lat.iter().cloned().fold(0.0, f64::max) * 1e6
            );
        }
    }
    // READDIRPLUS of each directory in one reply
    let mut rpc = Rpc::connect(port);
    let t0 = Instant::now();
    let mut bytes = 0;
    for fh in dir_fhs.iter() {
        let mut a = fh_args(fh);
        put_u64(&mut a, 0);
        a.extend_from_slice(&[0u8; 8]);
        put_u32(&mut a, 1 << 20);
        put_u32(&mut a, 1 << 20);
        let r = rpc.call(17, &a);
        assert_eq!(Rpc::status(&r), 0, "readdirplus");
        bytes += r.len();
    }
    println!(
        "READDIRPLUS {} dirs, one reply each: {:.3}s total, {:.0} us/dir, {} reply bytes",
        dir_fhs.len(),
        t0.elapsed().as_secs_f64(),
        t0.elapsed().as_secs_f64() / dir_fhs.len() as f64 * 1e6,
        bytes
    );
    let _ = std::fs::remove_dir_all(&tmp);
}
