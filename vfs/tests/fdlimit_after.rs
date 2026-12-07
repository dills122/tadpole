//! (limit lowered AFTER the file system exists) Hypothesis 2 of the V.1 diagnosis: the server caches open files, and with the
//! macOS default per-process limit of 256 descriptors it runs out (EMFILE) after
//! about 236 distinct files, turning reads into NFS I/O errors.
//!
//! This test lives in its own file so lowering RLIMIT_NOFILE affects only this
//! process. It reads many more files than the limit allows.

use treepool_vfs_v1::{PassthroughFs, ViewSpec, ROOT_ID};

use nfsserve::vfs::NFSFileSystem;

fn open_fds() -> usize {
    std::fs::read_dir("/dev/fd").map(|d| d.count()).unwrap_or(0)
}

#[tokio::test]
async fn many_distinct_files_can_be_read_under_a_low_descriptor_limit() {
    let dir = std::env::temp_dir().join(format!("tpv1-fdlimit-{}", std::process::id()));
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    let n = 400;
    for i in 0..n {
        std::fs::write(src.join(format!("f{i:04}")), format!("content {i}")).unwrap();
    }
    let fs = PassthroughFs::new(vec![ViewSpec {
        name: "v".into(),
        src,
        git_dir: None,
    }])
    .unwrap();
    let v = fs.lookup(ROOT_ID, &b"v".to_vec().into()).await.unwrap();

    // Leave room for 64 descriptors on top of what is open now.
    let limit = (open_fds() + 64) as libc::rlim_t;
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

    let mut failed = Vec::new();
    for i in 0..n {
        let id = fs
            .lookup(v, &format!("f{i:04}").into_bytes().into())
            .await
            .unwrap();
        match fs.read(id, 0, 4096).await {
            Ok((data, eof)) => {
                assert_eq!(data, format!("content {i}").into_bytes());
                assert!(eof);
            }
            Err(e) => failed.push((i, format!("{e:?}"))),
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        failed.is_empty(),
        "{} of {n} reads failed (first: {:?})",
        failed.len(),
        failed.first()
    );
}
