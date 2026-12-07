//! V.2 prototype: the same restart check against the real `tpvfs` binary, killed
//! with SIGKILL (nothing in the process gets to run) and started again on the
//! same state directory, port and export name. No mount, no sudo.
//!
//! The in-process test in `restart.rs` is the main one; this one shows the
//! result does not depend on how the in-process "kill" is done.

mod common;

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use common::*;

struct Guard(Option<Child>);
impl Guard {
    fn kill9(&mut self) {
        if let Some(mut c) = self.0.take() {
            c.kill().unwrap(); // SIGKILL
            c.wait().unwrap();
        }
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        self.kill9();
    }
}

fn spawn(ready: &Path, state: &Path, port: u16, views: &[String]) -> Guard {
    let _ = std::fs::remove_file(ready);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_tpvfs"));
    cmd.arg("--ready-file")
        .arg(ready)
        .arg("--state-dir")
        .arg(state)
        .arg("--port")
        .arg(port.to_string());
    for v in views {
        cmd.arg("--view").arg(v);
    }
    cmd.stdout(Stdio::null()).stderr(Stdio::inherit());
    Guard(Some(cmd.spawn().unwrap()))
}

fn wait_ready(ready: &Path) -> (u16, String) {
    let t0 = Instant::now();
    loop {
        if let Ok(s) = std::fs::read_to_string(ready) {
            let get = |k: &str| {
                s.lines()
                    .find_map(|l| l.strip_prefix(&format!("{k}=")))
                    .unwrap()
                    .to_string()
            };
            return (get("port").parse().unwrap(), get("token"));
        }
        assert!(
            t0.elapsed() < Duration::from_secs(20),
            "tpvfs did not become ready"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn sigkill_of_the_real_server_and_restart_keeps_handles() {
    let t = Tmp::new("sigkill");
    let src = t.0.join("src");
    make_src(&src);
    let state = t.0.join("state");
    let ready = t.0.join("ready");
    let views = vec![
        format!("v0={}|{}", src.display(), t.0.join("git").display()),
        format!("v1={}", src.display()),
    ];
    let before = snapshot(&src);

    let mut s1 = spawn(&ready, &state, 0, &views);
    let (port, token) = wait_ready(&ready);
    let mut c = Rpc::connect(port).unwrap();
    let root = c.mnt(&token, "v0").unwrap().unwrap();
    // Collect (rel, handle, id) for every file in the first two levels.
    let mut known = Vec::new();
    for (name, _) in c.readdir(&root).unwrap().unwrap() {
        let (fh, id) = c.lookup(&root, &name).unwrap().unwrap();
        known.push((name, fh, id));
    }
    assert!(known.len() >= 7);
    for (name, fh, _) in &known {
        if let Ok(a) = c.getattr(fh).unwrap() {
            if a.ftype == 1 && name != ".git" {
                assert_eq!(c.read_all(fh).unwrap().unwrap(), expected_bytes(&src, name));
            }
        }
    }

    s1.kill9();
    assert!(c.getattr(&root).is_err());

    let t0 = Instant::now();
    let mut s2 = spawn(&ready, &state, port, &views);
    let (port2, token2) = wait_ready(&ready);
    assert_eq!(
        (port2, &token2),
        (port, &token),
        "same endpoint and export name"
    );
    let mut c2 = Rpc::connect(port).unwrap();
    let first = known.iter().find(|k| k.0 == "e.txt").unwrap();
    let got = c2.read_all(&first.1).unwrap().unwrap();
    let recovery_ms = t0.elapsed().as_secs_f64() * 1e3;
    assert_eq!(got, expected_bytes(&src, "e.txt"));
    assert_eq!(c2.mnt(&token, "v0").unwrap().unwrap(), root);
    for (name, fh, id) in &known {
        let a = c2
            .getattr(fh)
            .unwrap()
            .unwrap_or_else(|e| panic!("{name}: status {e}"));
        assert_eq!(a.fileid, *id, "{name}");
        if a.ftype == 1 && name != ".git" {
            assert_eq!(
                c2.read_all(fh).unwrap().unwrap(),
                expected_bytes(&src, name),
                "{name}"
            );
        }
    }
    assert!(!c2.readdir(&root).unwrap().unwrap().is_empty());
    println!(
        "RESULT {{\"test\":\"sigkill_tpvfs\",\"handles\":{},\"recovery_ms_spawn_to_first_read\":{recovery_ms:.1},\"label\":\"measured\"}}",
        known.len()
    );
    s2.kill9();
    assert_eq!(snapshot(&src), before, "pinned source was modified");
}
