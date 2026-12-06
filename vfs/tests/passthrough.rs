//! Exercises the NFSFileSystem implementation directly: no mount, no network.

use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::PathBuf;

use nfsserve::nfs::{ftype3, nfsstat3};
use nfsserve::vfs::NFSFileSystem;
use treepool_vfs_v1::{PassthroughFs, ViewSpec, ROOT_ID};

fn fixture() -> (tempdir::Dir, PassthroughFs) {
    let d = tempdir::Dir::new();
    let src = d.path().join("src");
    std::fs::create_dir_all(src.join("sub")).unwrap();
    std::fs::write(src.join("a.txt"), "hello\n").unwrap();
    std::fs::write(src.join("sub/b.sh"), "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(src.join("sub/b.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    symlink("a.txt", src.join("link")).unwrap();
    for i in 0..50 {
        std::fs::write(src.join(format!("f{i:03}")), vec![b'x'; i * 10]).unwrap();
    }
    let fs = PassthroughFs::new(vec![
        ViewSpec {
            name: "v0".into(),
            src: src.clone(),
            git_dir: Some(PathBuf::from("/x/gitdir")),
        },
        ViewSpec {
            name: "v1".into(),
            src,
            git_dir: None,
        },
    ])
    .unwrap();
    (d, fs)
}

mod tempdir {
    use std::path::{Path, PathBuf};
    pub struct Dir(PathBuf);
    impl Dir {
        pub fn new() -> Self {
            let mut b = [0u8; 8];
            treepool_vfs_v1::random_bytes(&mut b);
            let p = std::env::temp_dir().join(format!("tpv1-unit-{:x}", u64::from_le_bytes(b)));
            std::fs::create_dir_all(&p).unwrap();
            Dir(p)
        }
        pub fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[tokio::test]
async fn root_lists_views_and_walks_into_one() {
    let (_d, fs) = fixture();
    let r = fs.readdir(ROOT_ID, 0, 100).await.unwrap();
    let names: Vec<_> = r
        .entries
        .iter()
        .map(|e| String::from_utf8(e.name.0.clone()).unwrap())
        .collect();
    assert_eq!(names, ["v0", "v1"]);
    assert!(r.end);
    let v0 = fs.lookup(ROOT_ID, &b"v0".to_vec().into()).await.unwrap();
    let a = fs.lookup(v0, &b"a.txt".to_vec().into()).await.unwrap();
    let attr = fs.getattr(a).await.unwrap();
    assert!(matches!(attr.ftype, ftype3::NF3REG));
    assert_eq!(attr.size, 6);
    assert_eq!(attr.fileid, a);
    // ids are unique per view even though both views share one source
    let v1 = fs.lookup(ROOT_ID, &b"v1".to_vec().into()).await.unwrap();
    let a1 = fs.lookup(v1, &b"a.txt".to_vec().into()).await.unwrap();
    assert_ne!(a, a1);
}

#[tokio::test]
async fn read_offsets_eof_and_symlink_and_modes() {
    let (_d, fs) = fixture();
    let v0 = fs.lookup(ROOT_ID, &b"v0".to_vec().into()).await.unwrap();
    let a = fs.lookup(v0, &b"a.txt".to_vec().into()).await.unwrap();
    assert_eq!(
        fs.read(a, 0, 100).await.unwrap(),
        (b"hello\n".to_vec(), true)
    );
    assert_eq!(fs.read(a, 2, 2).await.unwrap(), (b"ll".to_vec(), false));
    assert_eq!(fs.read(a, 6, 10).await.unwrap(), (Vec::new(), true));
    assert_eq!(fs.read(a, 100, 10).await.unwrap(), (Vec::new(), true));
    let l = fs.lookup(v0, &b"link".to_vec().into()).await.unwrap();
    assert!(matches!(fs.getattr(l).await.unwrap().ftype, ftype3::NF3LNK));
    assert_eq!(fs.readlink(l).await.unwrap().0, b"a.txt");
    let sub = fs.lookup(v0, &b"sub".to_vec().into()).await.unwrap();
    let sh = fs.lookup(sub, &b"b.sh".to_vec().into()).await.unwrap();
    assert_eq!(fs.getattr(sh).await.unwrap().mode, 0o755);
    assert!(matches!(
        fs.read(sub, 0, 1).await,
        Err(nfsstat3::NFS3ERR_ISDIR)
    ));
}

#[tokio::test]
async fn git_file_is_synthetic_and_only_in_views_that_have_one() {
    let (_d, fs) = fixture();
    let v0 = fs.lookup(ROOT_ID, &b"v0".to_vec().into()).await.unwrap();
    let g = fs.lookup(v0, &b".git".to_vec().into()).await.unwrap();
    let (data, eof) = fs.read(g, 0, 4096).await.unwrap();
    assert_eq!(data, b"gitdir: /x/gitdir\n");
    assert!(eof);
    assert_eq!(fs.getattr(g).await.unwrap().size, data.len() as u64);
    let listed = fs.readdir(v0, 0, 1000).await.unwrap();
    assert!(listed.entries.iter().any(|e| e.name.0 == b".git"));
    let v1 = fs.lookup(ROOT_ID, &b"v1".to_vec().into()).await.unwrap();
    assert!(matches!(
        fs.lookup(v1, &b".git".to_vec().into()).await,
        Err(nfsstat3::NFS3ERR_NOENT)
    ));
    // still findable by exact name after the directory listing is cached
    assert_eq!(fs.lookup(v0, &b".git".to_vec().into()).await.unwrap(), g);
}

#[tokio::test]
async fn readdir_paginates_without_loss_or_repeat() {
    let (_d, fs) = fixture();
    let v0 = fs.lookup(ROOT_ID, &b"v0".to_vec().into()).await.unwrap();
    let mut seen = Vec::new();
    let mut after = 0;
    loop {
        let r = fs.readdir(v0, after, 7).await.unwrap();
        for e in &r.entries {
            seen.push(e.name.0.clone());
            after = e.fileid;
        }
        if r.end {
            break;
        }
        assert!(!r.entries.is_empty());
    }
    let mut sorted = seen.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), seen.len(), "no repeats");
    assert_eq!(seen.len(), 50 + 4); // 50 files, a.txt, link, sub, .git
}

#[tokio::test]
async fn lookup_falls_through_to_the_volume_after_a_listing_is_cached() {
    let (_d, fs) = fixture();
    let v1 = fs.lookup(ROOT_ID, &b"v1".to_vec().into()).await.unwrap();
    fs.readdir(v1, 0, 1000).await.unwrap(); // caches the listing
    let exact = fs.lookup(v1, &b"a.txt".to_vec().into()).await.unwrap();
    assert!(matches!(
        fs.lookup(v1, &b"missing".to_vec().into()).await,
        Err(nfsstat3::NFS3ERR_NOENT)
    ));
    // Case-insensitive volumes (default APFS) resolve the variant to the same file.
    // On a case-sensitive volume this is NOENT. Either is the volume's decision.
    match fs.lookup(v1, &b"A.TXT".to_vec().into()).await {
        Ok(id) => assert_eq!(id, exact),
        Err(e) => assert!(matches!(e, nfsstat3::NFS3ERR_NOENT)),
    }
}

#[tokio::test]
async fn every_write_is_read_only_and_handles_need_the_secret() {
    let (_d, fs) = fixture();
    let v0 = fs.lookup(ROOT_ID, &b"v0".to_vec().into()).await.unwrap();
    let a = fs.lookup(v0, &b"a.txt".to_vec().into()).await.unwrap();
    let n: nfsserve::nfs::filename3 = b"new".to_vec().into();
    assert!(matches!(
        fs.write(a, 0, b"x").await,
        Err(nfsstat3::NFS3ERR_ROFS)
    ));
    assert!(matches!(
        fs.create_exclusive(v0, &n).await,
        Err(nfsstat3::NFS3ERR_ROFS)
    ));
    assert!(matches!(
        fs.mkdir(v0, &n).await,
        Err(nfsstat3::NFS3ERR_ROFS)
    ));
    assert!(matches!(
        fs.remove(v0, &n).await,
        Err(nfsstat3::NFS3ERR_ROFS)
    ));
    assert!(matches!(
        fs.rename(v0, &n, v0, &n).await,
        Err(nfsstat3::NFS3ERR_ROFS)
    ));
    assert!(matches!(
        fs.setattr(a, Default::default()).await,
        Err(nfsstat3::NFS3ERR_ROFS)
    ));
    let fh = fs.id_to_fh(a);
    assert_eq!(fs.fh_to_id(&fh).unwrap(), a);
    let mut forged = fh.clone();
    forged.data[0] ^= 0xff;
    assert!(fs.fh_to_id(&forged).is_err());
    assert!(fs
        .fh_to_id(&nfsserve::nfs::nfs_fh3 { data: vec![0; 16] })
        .is_err());
}
