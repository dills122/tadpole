//! V.2 prototype: kill and restart tests. No mount, no sudo. The server runs
//! in this process on its own runtime and is killed by dropping the runtime
//! (no shutdown code runs); the client is a minimal NFSv3 + MOUNT client over
//! 127.0.0.1 TCP. See docs/gates/evidence/v2-prototype.md.
//!
//! Lines starting `RESULT ` are measurements for the evidence file.

mod common;

use std::collections::BTreeMap;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use common::*;
use treepool_vfs_v1::identity::ExportError;
use treepool_vfs_v1::ViewSpec;

const DIR: u32 = 2;
const REG: u32 = 1;
const LNK: u32 = 5;

#[derive(Clone, Debug)]
struct Item {
    rel: String,
    fh: Vec<u8>,
    attr: Attr,
}

fn views(t: &Path, src: &Path) -> Vec<ViewSpec> {
    vec![
        ViewSpec {
            name: "v0".into(),
            src: src.to_path_buf(),
            git_dir: Some(t.join("git")),
        },
        ViewSpec {
            name: "v1".into(),
            src: src.to_path_buf(),
            git_dir: None,
        },
    ]
}

/// Walks a view with LOOKUP, GETATTR and READDIR over the wire.
fn walk(c: &mut Rpc, root: &[u8]) -> Vec<Item> {
    let mut out = Vec::new();
    let mut stack = vec![(String::new(), root.to_vec())];
    while let Some((rel, dfh)) = stack.pop() {
        let ents = c.readdir(&dfh).unwrap().unwrap();
        for (name, id) in ents {
            let (fh, fileid) = c.lookup(&dfh, &name).unwrap().unwrap();
            assert_eq!(fileid, id, "readdir and lookup agree on {name}");
            let attr = c.getattr(&fh).unwrap().unwrap();
            assert_eq!(attr.fileid, fileid);
            let r = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            if attr.ftype == DIR {
                stack.push((r.clone(), fh.clone()));
            }
            out.push(Item { rel: r, fh, attr });
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    out
}

fn oracle(t: &Path, src: &Path, rel: &str) -> Vec<u8> {
    if rel == ".git" {
        format!("gitdir: {}\n", t.join("git").display()).into_bytes()
    } else {
        expected_bytes(src, rel)
    }
}

/// Starts a server on `port`, retrying only while the port is still in
/// TIME_WAIT. Returns the server and the retries used.
fn restart(views: &dyn Fn() -> Vec<ViewSpec>, state: &Path, port: u16) -> (Server, u32) {
    let mut tries = 0;
    loop {
        match Server::start(views(), state, port) {
            Ok(s) => return (s, tries),
            Err(ExportError::Io(e)) if e.kind() == std::io::ErrorKind::AddrInUse && tries < 50 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => panic!("restart failed: {e}"),
        }
    }
}

#[test]
fn kill_and_restart_keeps_handles_ids_and_bytes() {
    let t = Tmp::new("restart");
    let src = t.0.join("src");
    make_src(&src);
    let state = t.0.join("state");
    let tree_before = snapshot(&src);
    let v = || views(&t.0, &src);

    let srv = Server::start(v(), &state, 0).unwrap();
    let port = srv.port;
    let mut c = Rpc::connect(port).unwrap();
    let root0 = c.mnt(EXPORT, "v0").unwrap().unwrap();
    let root1 = c.mnt(EXPORT, "v1").unwrap().unwrap();
    assert_ne!(root0, root1);
    let issued0 = walk(&mut c, &root0);
    let issued1 = walk(&mut c, &root1);
    // 7 files + link + 4 dirs (sub, deep, x, y) + .git in v0
    assert_eq!(issued0.len(), 7 + 1 + 4 + 1);
    assert_eq!(issued1.len(), 7 + 1 + 4);
    for it in issued0
        .iter()
        .chain(&issued1)
        .filter(|i| i.attr.ftype == REG)
    {
        let got = c.read_all(&it.fh).unwrap().unwrap();
        assert_eq!(
            got,
            oracle(&t.0, &src, &it.rel),
            "{} before the kill",
            it.rel
        );
    }
    // ids are unique per view even though both views share one source
    for a in &issued0 {
        for b in &issued1 {
            assert_ne!(a.attr.fileid, b.attr.fileid, "{} vs {}", a.rel, b.rel);
        }
    }
    let n_handles = issued0.len() + issued1.len();

    // Kill. The old connection dies with the server.
    srv.kill();
    assert!(
        c.getattr(&root0).is_err(),
        "connection must be dead after the kill"
    );

    // Restart on the same export, same state, same port. Time from here to the
    // first successful read with an OLD handle on a NEW connection.
    let t0 = Instant::now();
    let (srv2, bind_retries) = restart(&v, &state, port);
    let open_ms = t0.elapsed().as_secs_f64() * 1e3;
    let mut c2 = Rpc::connect(port).unwrap();
    let probe = issued0.iter().find(|i| i.rel == "sub/d.txt").unwrap();
    let got = c2.read_all(&probe.fh).unwrap().unwrap();
    let recovery_ms = t0.elapsed().as_secs_f64() * 1e3;
    assert_eq!(got, oracle(&t.0, &src, &probe.rel));
    assert!(
        recovery_ms < 5000.0,
        "recovery bound: {recovery_ms:.0} ms (bound 5000 ms)"
    );
    assert!(srv2.stats.cold_resolves.load(Ordering::Relaxed) > 0);
    println!(
        "RESULT {{\"test\":\"kill_restart\",\"handles\":{n_handles},\"recovery_ms\":{recovery_ms:.1},\"open_state_and_bind_ms\":{open_ms:.1},\"bind_retries\":{bind_retries},\"journal_recs_loaded\":{},\"journal_load_us\":{},\"label\":\"measured\"}}",
        srv2.recovery.recs_loaded, srv2.recovery.load_micros
    );

    // The mount protocol returns the same root handles.
    assert_eq!(c2.mnt(EXPORT, "v0").unwrap().unwrap(), root0);
    assert_eq!(c2.mnt(EXPORT, "v1").unwrap().unwrap(), root1);

    // Every old handle, used cold (before any LOOKUP or READDIR on this server
    // run): same attributes and ids, and reads return this file's bytes.
    for (issued, label) in [(&issued0, "v0"), (&issued1, "v1")] {
        for it in issued.iter() {
            let a = c2.getattr(&it.fh).unwrap().unwrap_or_else(|e| {
                panic!(
                    "{label}/{} did not resolve after restart: status {e}",
                    it.rel
                )
            });
            assert_eq!(
                a.fileid, it.attr.fileid,
                "{label}/{} file id changed",
                it.rel
            );
            assert_eq!(
                (a.ftype, a.size, a.mtime, a.mode),
                (it.attr.ftype, it.attr.size, it.attr.mtime, it.attr.mode),
                "{label}/{} attributes changed",
                it.rel
            );
            if it.attr.ftype == REG {
                let got = c2.read_all(&it.fh).unwrap().unwrap();
                assert_eq!(got, oracle(&t.0, &src, &it.rel), "{label}/{} bytes", it.rel);
            }
        }
    }
    // Directory views are not empty and list the same names with the same ids.
    for (root, issued) in [(&root0, &issued0), (&root1, &issued1)] {
        let top = c2.readdir(root).unwrap().unwrap();
        assert!(!top.is_empty(), "empty-directory view after restart");
        for (name, id) in &top {
            let it = issued.iter().find(|i| &i.rel == name).unwrap();
            assert_eq!(it.attr.fileid, *id);
        }
        for d in issued.iter().filter(|i| i.attr.ftype == DIR) {
            let l = c2.readdir(&d.fh).unwrap().unwrap();
            assert!(!l.is_empty(), "{} lists empty after restart", d.rel);
        }
    }
    // A fresh walk reproduces the same handles and ids (handles are
    // deterministic, not per-run).
    let again0 = walk(&mut c2, &root0);
    assert_eq!(again0.len(), issued0.len());
    for (a, b) in again0.iter().zip(&issued0) {
        assert_eq!(
            (&a.rel, &a.fh, a.attr.fileid),
            (&b.rel, &b.fh, b.attr.fileid)
        );
    }
    assert_eq!(srv2.stats.stale_returns.load(Ordering::Relaxed), 0);
    assert_eq!(srv2.stats.pinned_violations.load(Ordering::Relaxed), 0);
    drop(c2);
    srv2.kill();

    // The server never wrote to the pinned source.
    assert_eq!(snapshot(&src), tree_before, "pinned source was modified");
}

fn set_mtime(p: &Path, sec: i64, nsec: i64) {
    let c = std::ffi::CString::new(p.to_str().unwrap()).unwrap();
    let ts = [
        libc::timespec {
            tv_sec: sec,
            tv_nsec: nsec,
        },
        libc::timespec {
            tv_sec: sec,
            tv_nsec: nsec,
        },
    ];
    // SAFETY: valid NUL-terminated path and a two-element timespec array.
    assert_eq!(
        unsafe { libc::utimensat(libc::AT_FDCWD, c.as_ptr(), ts.as_ptr(), 0) },
        0
    );
}

#[test]
fn deleted_and_replaced_sources_fail_stale_never_with_other_bytes() {
    let t = Tmp::new("changed");
    let src = t.0.join("src");
    make_src(&src);
    let state = t.0.join("state");
    let v = || views(&t.0, &src);

    let srv = Server::start(v(), &state, 0).unwrap();
    let port = srv.port;
    let mut c = Rpc::connect(port).unwrap();
    let root0 = c.mnt(EXPORT, "v0").unwrap().unwrap();
    let issued: BTreeMap<String, Item> = walk(&mut c, &root0)
        .into_iter()
        .map(|i| (i.rel.clone(), i))
        .collect();
    srv.kill();

    // Mutate the source while the server is down. This breaks the pinned-source
    // contract on purpose: the point is what the server does about it.
    let old_c_mtime = std::fs::metadata(src.join("c.txt")).unwrap();
    std::fs::remove_file(src.join("a.txt")).unwrap(); // deleted
    std::fs::write(src.join("b.new"), b"REPLACED b.txt (different bytes)\n").unwrap();
    std::fs::rename(src.join("b.new"), src.join("b.txt")).unwrap(); // replaced: new inode
    let mut cbytes = std::fs::read(src.join("c.txt")).unwrap();
    cbytes[0] ^= 1; // same size, same inode
    std::fs::write(src.join("c.txt"), &cbytes).unwrap();
    set_mtime(
        &src.join("c.txt"),
        old_c_mtime.mtime(),
        old_c_mtime.mtime_nsec(),
    );
    assert_eq!(
        std::fs::metadata(src.join("c.txt")).unwrap().mtime_nsec(),
        old_c_mtime.mtime_nsec(),
        "mtime restored; only ctime betrays the edit"
    );
    std::fs::remove_dir_all(src.join("deep")).unwrap(); // deleted tree
    std::fs::write(src.join("n.txt"), b"new file\n").unwrap();

    let (srv2, _) = restart(&v, &state, port);
    let mut c2 = Rpc::connect(port).unwrap();
    // The view root is a directory whose entries changed: still resolves.
    assert_eq!(c2.mnt(EXPORT, "v0").unwrap().unwrap(), root0);
    assert!(c2.getattr(&root0).unwrap().is_ok());

    let stale = |c: &mut Rpc, it: &Item| {
        assert_eq!(
            c.getattr(&it.fh).unwrap().unwrap_err(),
            NFS3ERR_STALE,
            "getattr {}",
            it.rel
        );
        if it.attr.ftype == REG {
            assert_eq!(
                c.read(&it.fh, 0, 4096).unwrap().unwrap_err(),
                NFS3ERR_STALE,
                "read {}",
                it.rel
            );
        }
    };
    // deleted file, deleted tree
    for rel in ["a.txt", "deep", "deep/x", "deep/x/y", "deep/x/y/z.txt"] {
        stale(&mut c2, &issued[rel]);
    }
    // replaced by rename: the old handle must not read the new file
    stale(&mut c2, &issued["b.txt"]);
    // edited in place with mtime restored: ctime catches it
    stale(&mut c2, &issued["c.txt"]);
    // everything else still resolves, with its own bytes
    for rel in ["e.txt", "sub", "sub/d.txt", "sub/big.bin", "link"] {
        let it = &issued[rel];
        let a = c2.getattr(&it.fh).unwrap().unwrap();
        assert_eq!(a.fileid, it.attr.fileid, "{rel}");
        if it.attr.ftype == REG {
            assert_eq!(
                c2.read_all(&it.fh).unwrap().unwrap(),
                oracle(&t.0, &src, rel),
                "{rel}"
            );
        }
    }
    assert_eq!(issued["link"].attr.ftype, LNK);
    // New lookups see the current source.
    let (b_fh, b_id) = c2.lookup(&root0, "b.txt").unwrap().unwrap();
    assert_ne!(
        b_id, issued["b.txt"].attr.fileid,
        "new inode, new logical id"
    );
    assert_ne!(b_fh, issued["b.txt"].fh);
    assert_eq!(
        c2.read_all(&b_fh).unwrap().unwrap(),
        b"REPLACED b.txt (different bytes)\n"
    );
    let (c_fh, c_id) = c2.lookup(&root0, "c.txt").unwrap().unwrap();
    assert_eq!(
        c_id, issued["c.txt"].attr.fileid,
        "same inode keeps its logical id"
    );
    assert_ne!(
        c_fh, issued["c.txt"].fh,
        "but the handle for the old content is retired"
    );
    assert_eq!(c2.read_all(&c_fh).unwrap().unwrap(), cbytes);
    assert_eq!(
        c2.lookup(&root0, "a.txt").unwrap().unwrap_err(),
        2, /* NOENT */
    );
    let top: Vec<String> = c2
        .readdir(&root0)
        .unwrap()
        .unwrap()
        .into_iter()
        .map(|e| e.0)
        .collect();
    assert!(top.contains(&"n.txt".to_string()) && !top.contains(&"a.txt".to_string()));
    assert!(!top.contains(&"deep".to_string()));
    assert!(!top.is_empty());
    assert!(srv2.stats.stale_returns.load(Ordering::Relaxed) >= 11);
    println!(
        "RESULT {{\"test\":\"deleted_replaced\",\"stale_returns\":{},\"pinned_violations\":{},\"label\":\"measured\"}}",
        srv2.stats.stale_returns.load(Ordering::Relaxed),
        srv2.stats.pinned_violations.load(Ordering::Relaxed)
    );
    drop(c2);
    srv2.kill();
}

#[test]
fn source_changed_under_a_running_server_is_stale_not_new_bytes() {
    let t = Tmp::new("running");
    let src = t.0.join("src");
    make_src(&src);
    let state = t.0.join("state");
    let srv = Server::start(views(&t.0, &src), &state, 0).unwrap();
    let mut c = Rpc::connect(srv.port).unwrap();
    let root = c.mnt(EXPORT, "v1").unwrap().unwrap();
    let items: BTreeMap<String, Item> = walk(&mut c, &root)
        .into_iter()
        .map(|i| (i.rel.clone(), i))
        .collect();
    let (a, b, e) = (&items["a.txt"], &items["b.txt"], &items["e.txt"]);
    // Warm the descriptor cache for all three.
    for it in [a, b, e] {
        c.read_all(&it.fh).unwrap().unwrap();
    }
    // replace b by rename, modify e in place, delete a, with the server up
    std::fs::write(src.join("b.new"), b"changed under a running server\n").unwrap();
    std::fs::rename(src.join("b.new"), src.join("b.txt")).unwrap();
    std::fs::write(src.join("e.txt"), b"in place edit\n").unwrap();
    std::fs::remove_file(src.join("a.txt")).unwrap();
    // Deleting or replacing a file unlinks the old inode, which changes its
    // ctime, so even a cached descriptor fails the per-read stamp check. An
    // in-place edit fails it too. All three are STALE, none returns other bytes.
    for (it, what) in [(a, "deleted"), (b, "replaced"), (e, "edited in place")] {
        assert_eq!(
            c.read(&it.fh, 0, 4096).unwrap().unwrap_err(),
            NFS3ERR_STALE,
            "{what}: {}",
            it.rel
        );
    }
    assert_eq!(srv.stats.pinned_violations.load(Ordering::Relaxed), 3);
    // Unchanged files keep reading.
    let d = &items["sub/d.txt"];
    assert_eq!(
        c.read_all(&d.fh).unwrap().unwrap(),
        b"content of sub/d.txt\n"
    );
    drop(c);
    srv.kill();
}

#[test]
fn unsupported_roots_and_unsafe_state_locations_are_rejected() {
    let t = Tmp::new("reject");
    let src = t.0.join("src");
    make_src(&src);
    let one = |name: &str, p: &Path| ViewSpec {
        name: name.into(),
        src: p.to_path_buf(),
        git_dir: None,
    };
    let err = |r: Result<treepool_vfs_v1::PassthroughFs, ExportError>| match r {
        Ok(_) => panic!("expected a rejection"),
        Err(e) => e.to_string(),
    };
    let st = t.0.join("state");

    // symlink root
    let link = t.0.join("rootlink");
    std::os::unix::fs::symlink(&src, &link).unwrap();
    let m = err(treepool_vfs_v1::PassthroughFs::open(
        vec![one("v", &link)],
        &st,
    ));
    assert!(m.contains("symlink"), "{m}");
    // a file, a missing path
    let m = err(treepool_vfs_v1::PassthroughFs::open(
        vec![one("v", &src.join("a.txt"))],
        &st,
    ));
    assert!(m.contains("not a directory"), "{m}");
    let m = err(treepool_vfs_v1::PassthroughFs::open(
        vec![one("v", &t.0.join("nope"))],
        &st,
    ));
    assert!(m.contains("cannot stat"), "{m}");
    // a device file system (devfs): not a pinned source
    let m = err(treepool_vfs_v1::PassthroughFs::open(
        vec![one("v", Path::new("/dev"))],
        &st,
    ));
    assert!(m.contains("filesystem type"), "{m}");
    // none of the above created the state directory
    assert!(!st.exists(), "a rejected root must not leave state behind");

    // state directory inside the pinned source: refused BEFORE it is created
    let inside = src.join(".tpstate");
    let before = snapshot(&src);
    let r = treepool_vfs_v1::PassthroughFs::open(vec![one("v", &src)], &inside);
    assert!(matches!(r, Err(ExportError::InsideSource { .. })));
    assert!(!inside.exists());
    // git dir inside the pinned source
    let mut v = one("v", &src);
    v.git_dir = Some(src.join("sub/gitdir"));
    let r = treepool_vfs_v1::PassthroughFs::open(vec![v], &st);
    assert!(matches!(r, Err(ExportError::InsideSource { .. })));
    // duplicate view names
    let r = treepool_vfs_v1::PassthroughFs::new(vec![one("v", &src), one("v", &src)]);
    assert!(r.is_err());
    assert_eq!(snapshot(&src), before);

    // good case, and the permissions of what it creates
    let fs = treepool_vfs_v1::PassthroughFs::open(vec![one("v", &src)], &st).unwrap();
    assert_eq!(
        std::fs::metadata(&st).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        std::fs::metadata(st.join("key"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(st.join("journal"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    // a second server on the same state is refused while the first lives
    let r = treepool_vfs_v1::PassthroughFs::open(vec![one("v", &src)], &st);
    assert!(matches!(r, Err(ExportError::StateInUse(_))));
    drop(fs);
    // a state directory others can read is refused
    std::fs::set_permissions(&st, std::fs::Permissions::from_mode(0o755)).unwrap();
    let r = treepool_vfs_v1::PassthroughFs::open(vec![one("v", &src)], &st);
    assert!(matches!(r, Err(ExportError::StateInvalid(_))));
}

#[tokio::test]
async fn forged_swapped_and_foreign_handles_are_refused() {
    use nfsserve::nfs::nfs_fh3;
    use nfsserve::vfs::NFSFileSystem;
    let t = Tmp::new("forge");
    let src = t.0.join("src");
    make_src(&src);
    let mk = |state: &str| {
        treepool_vfs_v1::PassthroughFs::open(
            vec![ViewSpec {
                name: "v".into(),
                src: src.clone(),
                git_dir: None,
            }],
            &t.0.join(state),
        )
        .unwrap()
    };
    let fs = mk("s1");
    let v = fs
        .lookup(treepool_vfs_v1::ROOT_ID, &b"v".to_vec().into())
        .await
        .unwrap();
    let a = fs.lookup(v, &b"a.txt".to_vec().into()).await.unwrap();
    let b = fs.lookup(v, &b"b.txt".to_vec().into()).await.unwrap();
    let (fa, fb) = (fs.id_to_fh(a), fs.id_to_fh(b));
    assert_eq!(fs.fh_to_id(&fa).unwrap(), a);
    assert_eq!(fa.data.len(), 27);
    // one flipped bit in any byte
    for i in 0..fa.data.len() {
        let mut f = fa.clone();
        f.data[i] ^= 0x01;
        assert!(fs.fh_to_id(&f).is_err(), "bit flip in byte {i} accepted");
    }
    // b's id under a's tag, and a's id under b's tag
    let mut swap = fa.clone();
    swap.data[3..11].copy_from_slice(&fb.data[3..11]);
    assert!(fs.fh_to_id(&swap).is_err());
    // wrong lengths
    for n in [0usize, 8, 24, 26, 28, 64] {
        assert!(fs.fh_to_id(&nfs_fh3 { data: vec![1; n] }).is_err());
    }
    // a handle from another export (another key) over the same source
    let other = mk("s2");
    let v2 = other
        .lookup(treepool_vfs_v1::ROOT_ID, &b"v".to_vec().into())
        .await
        .unwrap();
    let a2 = other.lookup(v2, &b"a.txt".to_vec().into()).await.unwrap();
    assert_eq!(a2, a, "same inode, same first logical id in a fresh state");
    assert!(
        fs.fh_to_id(&other.id_to_fh(a2)).is_err(),
        "foreign key must not verify"
    );
    // a handle for an id that was never issued
    assert!(fs
        .fh_to_id(&nfs_fh3 {
            data: fs.id_to_fh(0xdead_beef).data
        })
        .is_err());
}

#[test]
fn damaged_state_fails_closed() {
    let t = Tmp::new("damage");
    let src = t.0.join("src");
    make_src(&src);
    let state = t.0.join("state");
    let v = || views(&t.0, &src);

    let srv = Server::start(v(), &state, 0).unwrap();
    let port = srv.port;
    let mut c = Rpc::connect(port).unwrap();
    let root = c.mnt(EXPORT, "v1").unwrap().unwrap();
    let issued = walk(&mut c, &root);
    srv.kill();

    // 1. A torn final journal record (power loss in the middle of an append).
    let jp = state.join("journal");
    let len = std::fs::metadata(&jp).unwrap().len();
    let f = std::fs::OpenOptions::new().write(true).open(&jp).unwrap();
    f.set_len(len - 5).unwrap();
    drop(f);
    let (srv2, _) = restart(&v, &state, port);
    assert!(srv2.recovery.torn_tail_bytes > 0, "{:?}", srv2.recovery);
    let mut c2 = Rpc::connect(port).unwrap();
    let mut lost = 0;
    for it in &issued {
        match c2.getattr(&it.fh).unwrap() {
            Ok(a) => {
                assert_eq!(a.fileid, it.attr.fileid);
                if it.attr.ftype == REG {
                    assert_eq!(
                        c2.read_all(&it.fh).unwrap().unwrap(),
                        expected_bytes(&src, &it.rel)
                    );
                }
            }
            Err(e) => {
                assert_eq!(e, NFS3ERR_STALE);
                lost += 1;
            }
        }
    }
    assert!(
        lost <= 1,
        "at most the torn record's handle is lost, lost {lost}"
    );
    // the file whose row was lost is simply looked up again and works
    for it in &issued {
        let (name, dir) = match it.rel.rsplit_once('/') {
            Some((d, n)) => (n, &issued.iter().find(|i| i.rel == d).unwrap().fh),
            None => (it.rel.as_str(), &root),
        };
        let (fh, _) = c2.lookup(dir, name).unwrap().unwrap();
        if it.attr.ftype == REG {
            assert_eq!(
                c2.read_all(&fh).unwrap().unwrap(),
                expected_bytes(&src, &it.rel)
            );
        }
    }
    drop(c2);
    srv2.kill();

    // 2. The journal is gone but the key is not: the key is replaced, so every
    // old handle is dead and nothing can alias a re-used id.
    std::fs::remove_file(&jp).unwrap();
    let (srv3, _) = restart(&v, &state, port);
    assert!(
        srv3.recovery.fresh && srv3.recovery.key_rotated,
        "{:?}",
        srv3.recovery
    );
    let mut c3 = Rpc::connect(port).unwrap();
    for it in &issued {
        assert_eq!(
            c3.getattr(&it.fh).unwrap().unwrap_err(),
            NFS3ERR_STALE,
            "{}",
            it.rel
        );
    }
    let root3 = c3.mnt(EXPORT, "v1").unwrap().unwrap();
    assert_ne!(root3, root, "new key, new root handle");
    let again = walk(&mut c3, &root3);
    assert_eq!(again.len(), issued.len());
    drop(c3);
    srv3.kill();
}
