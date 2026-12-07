//! V.2 prototype: cost of persistent identity. Not run by default:
//!
//!   TPV2_FILES=4324 cargo test --release --offline --test scale -- --ignored --nocapture
//!
//! Prints `RESULT` lines (see docs/gates/evidence/v2-prototype.md). All paths
//! are in a temp directory that is removed afterwards.

mod common;

use std::time::Instant;

use common::Tmp;
use nfsserve::vfs::NFSFileSystem;
use treepool_vfs_v1::identity::{Key, Stamp};
use treepool_vfs_v1::{PassthroughFs, ViewSpec, ROOT_ID};

fn tree(dir: &std::path::Path, n: usize) {
    for i in 0..n {
        let d = dir.join(format!("d{:03}", i / 100));
        if i % 100 == 0 {
            std::fs::create_dir_all(&d).unwrap();
        }
        std::fs::write(d.join(format!("f{i:05}.txt")), format!("file {i}\n")).unwrap();
    }
}

async fn walk(fs: &PassthroughFs) -> Vec<u64> {
    let v = fs.lookup(ROOT_ID, &b"v".to_vec().into()).await.unwrap();
    let mut ids = vec![v];
    let mut stack = vec![v];
    while let Some(d) = stack.pop() {
        let mut after = 0;
        loop {
            let r = fs.readdir(d, after, 1000).await.unwrap();
            for e in &r.entries {
                after = e.fileid;
                ids.push(e.fileid);
                if matches!(e.attr.ftype, nfsserve::nfs::ftype3::NF3DIR) {
                    stack.push(e.fileid);
                }
            }
            if r.end {
                break;
            }
        }
    }
    ids
}

#[tokio::test]
#[ignore]
async fn cost_of_persistent_identity() {
    let n: usize = std::env::var("TPV2_FILES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(4324);
    let t = Tmp::new("scale");
    let src = t.0.join("src");
    std::fs::create_dir_all(&src).unwrap();
    tree(&src, n);
    let view = || {
        vec![ViewSpec {
            name: "v".into(),
            src: src.clone(),
            git_dir: None,
        }]
    };

    // A: first walk, ids in memory only (V.1 behavior, plus the id table)
    let fs = PassthroughFs::new(view()).unwrap();
    let t0 = Instant::now();
    let ids_mem = walk(&fs).await;
    let walk_mem = t0.elapsed().as_secs_f64();
    drop(fs);

    // B: first walk with the journal (a write(2) per new id, before the reply)
    let state = t.0.join("state");
    let fs = PassthroughFs::open(view(), &state).unwrap();
    let t0 = Instant::now();
    let ids = walk(&fs).await;
    let walk_jrn = t0.elapsed().as_secs_f64();
    assert_eq!(ids.len(), ids_mem.len());
    let handles: Vec<_> = ids.iter().map(|i| fs.id_to_fh(*i)).collect();
    drop(fs);
    let jbytes = std::fs::metadata(state.join("journal")).unwrap().len();

    // C: reopen: replay the journal
    let t0 = Instant::now();
    let fs = PassthroughFs::open(view(), &state).unwrap();
    let open_s = t0.elapsed().as_secs_f64();
    let rec = fs.recovery().clone();

    // D: every old handle resolved cold (no warm node): one lstat each
    let t0 = Instant::now();
    for (h, id) in handles.iter().zip(&ids) {
        let got = fs.fh_to_id(h).unwrap();
        assert_eq!(got, *id);
        fs.getattr(got).await.unwrap();
    }
    let cold_s = t0.elapsed().as_secs_f64();
    assert_eq!(
        fs.stats
            .cold_resolves
            .load(std::sync::atomic::Ordering::Relaxed) as usize,
        ids.len()
    );
    // E: warm again: the same loop with every node warm
    let t0 = Instant::now();
    for (h, id) in handles.iter().zip(&ids) {
        assert_eq!(fs.fh_to_id(h).unwrap(), *id);
        fs.getattr(*id).await.unwrap();
    }
    let warm_s = t0.elapsed().as_secs_f64();

    // F: the HMAC alone
    let k = Key::from_bytes(&[3u8; 32]);
    let st = Stamp {
        ino: 5,
        size: 6,
        ..Stamp::default()
    };
    let reps = 1_000_000u32;
    let t0 = Instant::now();
    let mut ok = 0u32;
    for i in 0..reps {
        let h = k.issue(1, i as u64, &st);
        let (v, id, tag) = Key::parse(&h).unwrap();
        ok += k.verify(v, id, &st, tag) as u32;
    }
    let hmac_ns = t0.elapsed().as_secs_f64() / reps as f64 * 1e9;
    assert_eq!(ok, reps);

    println!(
        "RESULT {{\"test\":\"scale\",\"files_requested\":{n},\"ids\":{},\"first_walk_memory_s\":{walk_mem:.4},\"first_walk_journal_s\":{walk_jrn:.4},\"journal_bytes\":{jbytes},\"reopen_s\":{open_s:.4},\"journal_load_us\":{},\"recs_loaded\":{},\"cold_resolve_all_s\":{cold_s:.4},\"cold_per_handle_us\":{:.2},\"warm_all_s\":{warm_s:.4},\"warm_per_handle_us\":{:.2},\"hmac_issue_plus_verify_ns\":{hmac_ns:.0},\"label\":\"measured\"}}",
        ids.len(),
        rec.load_micros,
        rec.recs_loaded,
        cold_s / ids.len() as f64 * 1e6,
        warm_s / ids.len() as f64 * 1e6,
    );
}
