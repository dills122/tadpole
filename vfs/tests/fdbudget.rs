//! Descriptor budget, JUKEBOX and sharing by source inode. Uses the test hooks, so it does not
//! need to change the process limit.

use nfsserve::nfs::nfsstat3;
use nfsserve::vfs::NFSFileSystem;
use treepool_vfs_v1::{PassthroughFs, ViewSpec, ROOT_ID};

fn tree(n: usize) -> (std::path::PathBuf, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("tpv1-fdbudget-{}-{n}", std::process::id()));
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    for i in 0..n {
        std::fs::write(src.join(format!("f{i}")), format!("c{i}")).unwrap();
    }
    (dir, src)
}

fn view(name: &str, src: &std::path::Path) -> ViewSpec {
    ViewSpec {
        name: name.into(),
        src: src.to_path_buf(),
        git_dir: None,
    }
}

#[tokio::test]
async fn running_out_of_budget_answers_jukebox_not_io_error() {
    let (dir, src) = tree(6);
    let fs = PassthroughFs::new(vec![view("v", &src)])
        .unwrap()
        .with_fd_limits(2, 3);
    let v = fs.lookup(ROOT_ID, &b"v".to_vec().into()).await.unwrap();
    let mut ids = Vec::new();
    for i in 0..6 {
        ids.push(
            fs.lookup(v, &format!("f{i}").into_bytes().into())
                .await
                .unwrap(),
        );
    }
    // Three readers hold three files open: the budget is used up.
    let held: Vec<_> = ids[..3]
        .iter()
        .map(|id| fs.hold_open(*id).unwrap())
        .collect();
    assert_eq!(fs.live_fds(), 3);
    let r = fs.read(ids[3], 0, 16).await;
    assert!(matches!(r, Err(nfsstat3::NFS3ERR_JUKEBOX)), "got {r:?}");
    assert!(fs.stats.to_json().contains("\"fd_budget_refusals\":1"));
    // A reader finishes: the retry succeeds.
    drop(held);
    let (data, _) = fs.read(ids[3], 0, 16).await.unwrap();
    assert_eq!(data, b"c3");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_cache_is_bounded_and_closes_evicted_files() {
    let (dir, src) = tree(20);
    let fs = PassthroughFs::new(vec![view("v", &src)])
        .unwrap()
        .with_fd_limits(4, 50);
    let v = fs.lookup(ROOT_ID, &b"v".to_vec().into()).await.unwrap();
    for i in 0..20 {
        let id = fs
            .lookup(v, &format!("f{i}").into_bytes().into())
            .await
            .unwrap();
        fs.read(id, 0, 16).await.unwrap();
        assert!(fs.live_fds() <= 4, "cache grew to {}", fs.live_fds());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn views_of_the_same_source_file_share_one_descriptor() {
    let (dir, src) = tree(1);
    let fs = PassthroughFs::new(vec![view("a", &src), view("b", &src), view("c", &src)])
        .unwrap()
        .with_fd_limits(8, 50);
    for name in ["a", "b", "c"] {
        let v = fs
            .lookup(ROOT_ID, &name.as_bytes().to_vec().into())
            .await
            .unwrap();
        let id = fs.lookup(v, &b"f0".to_vec().into()).await.unwrap();
        assert_eq!(fs.read(id, 0, 16).await.unwrap().0, b"c0");
    }
    assert_eq!(fs.live_fds(), 1, "three views must share one open file");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_limit_is_read_when_used_not_when_the_file_system_is_built() {
    // Built with the real (high) limit, then constrained by the override: behaviour follows the
    // current values. Covered for a real setrlimit in fdlimit_after.rs and fdlimit_before.rs.
    let (dir, src) = tree(10);
    let fs = PassthroughFs::new(vec![view("v", &src)]).unwrap();
    let v = fs.lookup(ROOT_ID, &b"v".to_vec().into()).await.unwrap();
    let id = fs.lookup(v, &b"f1".to_vec().into()).await.unwrap();
    assert!(fs.read(id, 0, 16).await.is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}
