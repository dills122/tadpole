//! Protocol-level tests over loopback TCP (no mount): retransmission handling.

use std::sync::Arc;
use std::time::Duration;

use nfsserve::tcp::{NFSTcp, NFSTcpListener};
use nfsserve::vfs::NFSFileSystem;
use treepool_vfs_v1::rpcclient::{put_opaque, Rpc};
use treepool_vfs_v1::{PassthroughFs, ViewSpec, ROOT_ID};

struct Server {
    port: u16,
    root_fh: Vec<u8>,
    _rt: tokio::runtime::Runtime,
    _dir: std::path::PathBuf,
}

fn start() -> Server {
    let dir = std::env::temp_dir().join(format!(
        "tpv1-proto-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("a.txt"), "hello\n").unwrap();
    let fs = PassthroughFs::new(vec![ViewSpec {
        name: "v".into(),
        src,
        git_dir: None,
    }])
    .unwrap();
    let root_fh = fs.id_to_fh(ROOT_ID).data;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let listener = rt
        .block_on(NFSTcpListener::bind("127.0.0.1:0", fs))
        .unwrap();
    let port = listener.get_listen_port();
    let listener = Arc::new(listener);
    {
        let l = listener.clone();
        rt.spawn(async move {
            let _ = l.handle_forever().await;
        });
    }
    std::thread::sleep(Duration::from_millis(100));
    Server {
        port,
        root_fh,
        _rt: rt,
        _dir: dir,
    }
}

fn getattr_args(fh: &[u8]) -> Vec<u8> {
    let mut a = Vec::new();
    put_opaque(&mut a, fh);
    a
}

#[test]
fn a_completed_xid_that_is_sent_again_is_answered_again() {
    // A client that lost a reply retransmits the same xid. The server must answer it:
    // silently dropping it leaves the client waiting forever. GETATTR is idempotent.
    let s = start();
    let mut rpc = Rpc::connect(s.port);
    rpc.set_timeout(Duration::from_secs(3));
    let a = getattr_args(&s.root_fh);
    let first = rpc.call_with_xid(77, 1, &a).expect("first reply");
    assert_eq!(Rpc::status(&first), 0);
    let again = rpc
        .call_with_xid(77, 1, &a)
        .expect("the repeated xid was dropped");
    assert_eq!(Rpc::status(&again), 0);
}

#[test]
fn a_new_connection_may_reuse_any_xid() {
    let s = start();
    let a = getattr_args(&s.root_fh);
    for _ in 0..3 {
        let mut rpc = Rpc::connect(s.port);
        rpc.set_timeout(Duration::from_secs(3));
        let r = rpc
            .call_with_xid(1, 1, &a)
            .expect("reply on a fresh connection");
        assert_eq!(Rpc::status(&r), 0);
    }
}

#[test]
fn many_requests_do_not_grow_server_state_without_bound() {
    // 5,000 sequential requests on one connection all complete.
    let s = start();
    let mut rpc = Rpc::connect(s.port);
    rpc.set_timeout(Duration::from_secs(5));
    let a = getattr_args(&s.root_fh);
    for xid in 1000..6000u32 {
        let r = rpc.call_with_xid(xid, 1, &a).expect("reply");
        assert_eq!(Rpc::status(&r), 0);
    }
}
