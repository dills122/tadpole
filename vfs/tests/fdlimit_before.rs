//! The descriptor limit is lowered BEFORE the file system is built, then many readers run
//! concurrently. Every read must either succeed or ask the client to retry (JUKEBOX); never an
//! I/O error. Retrying like a client must always end in success. Own process: it lowers
//! RLIMIT_NOFILE.

use std::sync::Arc;

use nfsserve::nfs::nfsstat3;
use nfsserve::vfs::NFSFileSystem;
use treepool_vfs_v1::{PassthroughFs, ViewSpec, ROOT_ID};

fn open_fds() -> usize {
    std::fs::read_dir("/dev/fd").map(|d| d.count()).unwrap_or(0)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn concurrent_readers_under_a_low_limit_get_data_or_a_retry_never_io_error() {
    let dir = std::env::temp_dir().join(format!("tpv1-fdbefore-{}", std::process::id()));
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    let n = 300;
    for i in 0..n {
        std::fs::write(src.join(format!("f{i:04}")), format!("content {i}")).unwrap();
    }
    // Lower the limit first: room for 80 descriptors beyond what is open now.
    let limit = (open_fds() + 80) as libc::rlim_t;
    let mut rl = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: plain libc calls with valid pointers.
    unsafe {
        assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, &mut rl), 0);
        rl.rlim_cur = limit.min(rl.rlim_max);
        assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &rl), 0);
    }
    let fs = Arc::new(
        PassthroughFs::new(vec![
            ViewSpec {
                name: "a".into(),
                src: src.clone(),
                git_dir: None,
            },
            ViewSpec {
                name: "b".into(),
                src,
                git_dir: None,
            },
        ])
        .unwrap(),
    );
    let mut ids = Vec::new();
    for view in ["a", "b"] {
        let v = fs
            .lookup(ROOT_ID, &view.as_bytes().to_vec().into())
            .await
            .unwrap();
        for i in 0..n {
            ids.push((
                i,
                fs.lookup(v, &format!("f{i:04}").into_bytes().into())
                    .await
                    .unwrap(),
            ));
        }
    }
    let ids = Arc::new(ids);
    let mut tasks = Vec::new();
    for t in 0..16 {
        let (fs, ids) = (fs.clone(), ids.clone());
        tasks.push(tokio::spawn(async move {
            let mut io_errors = 0;
            let mut retries = 0;
            for k in 0..ids.len() {
                let (i, id) = ids[(k * 7 + t * 13) % ids.len()];
                loop {
                    match fs.read(id, 0, 4096).await {
                        Ok((data, _)) => {
                            assert_eq!(data, format!("content {i}").into_bytes());
                            break;
                        }
                        Err(nfsstat3::NFS3ERR_JUKEBOX) => {
                            retries += 1;
                            tokio::task::yield_now().await;
                        }
                        Err(_) => {
                            io_errors += 1;
                            break;
                        }
                    }
                }
            }
            (io_errors, retries)
        }));
    }
    let mut io = 0;
    for t in tasks {
        io += t.await.unwrap().0;
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        io, 0,
        "reads failed with an I/O error under a low descriptor limit"
    );
    assert!(
        fs.live_fds() <= 80,
        "open files exceeded the budget: {}",
        fs.live_fds()
    );
}
