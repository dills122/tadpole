//! The server writes a sequenced snapshot synchronously on SIGUSR1, with dispatch-level RPC
//! counts that include what was just sent. Runs the real `tpvfs` binary; no mount.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use treepool_vfs_v1::rpcclient::Rpc;

fn wait_for(path: &std::path::Path) -> String {
    let t = Instant::now();
    loop {
        if let Ok(s) = std::fs::read_to_string(path) {
            if !s.is_empty() {
                return s;
            }
        }
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "timed out waiting for {path:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn field(json: &str, key: &str) -> u64 {
    let k = format!("\"{key}\":");
    let at = json
        .find(&k)
        .unwrap_or_else(|| panic!("no {key} in {json}"))
        + k.len();
    json[at..]
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
fn sigusr1_writes_a_fresh_sequenced_snapshot_with_rpc_counts() {
    let dir = std::env::temp_dir().join(format!("tpv1-sig-{}", std::process::id()));
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("a"), "x").unwrap();
    let ready = dir.join("ready");
    let stats = dir.join("stats.json");
    let mut child = Command::new(env!("CARGO_BIN_EXE_tpvfs"))
        .args([
            "--ready-file",
            ready.to_str().unwrap(),
            "--stats-file",
            stats.to_str().unwrap(),
        ])
        .args(["--view", &format!("v={}", src.display())])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let kv = wait_for(&ready);
    let port: u16 = kv
        .lines()
        .find_map(|l| l.strip_prefix("port="))
        .unwrap()
        .parse()
        .unwrap();
    let pid = child.id() as i32;

    let mut rpc = Rpc::connect(port);
    rpc.set_timeout(Duration::from_secs(3));
    for xid in 1..=5 {
        rpc.call_with_xid(xid, 0, &[]).expect("NULL reply"); // procedure 0, no arguments
    }
    let before = std::fs::read_to_string(&stats)
        .map(|s| field(&s, "seq"))
        .unwrap_or(0);
    // SAFETY: signalling a child we started.
    unsafe { libc::kill(pid, libc::SIGUSR1) };
    let t = Instant::now();
    let snap = loop {
        let s = wait_for(&stats);
        if field(&s, "seq") > before && s.contains("\"cause\":\"signal\"") {
            break s;
        }
        assert!(
            t.elapsed() < Duration::from_secs(5),
            "no snapshot after SIGUSR1: {s}"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(
        snap.contains("\"dispatch\":{\"null\":{\"count\":5"),
        "dispatch counts missing: {snap}"
    );
    assert!(snap.contains("\"handler\":{\"ops\""), "{snap}");
    assert!(snap.contains("\"maxrss_bytes\""), "{snap}");

    // a second signal gives a newer sequence number
    let seq1 = field(&snap, "seq");
    unsafe { libc::kill(pid, libc::SIGUSR1) };
    let t = Instant::now();
    loop {
        let s = wait_for(&stats);
        if field(&s, "seq") > seq1 {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(5), "no second snapshot");
        std::thread::sleep(Duration::from_millis(10));
    }
    child.kill().unwrap();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}
