//! BO-7 line C-1 (build-output advice for C and C++), owner-approved 2026-12-08.
//!
//! C-1 asks: with ccache's file-clone option on a same-volume cache, are the
//! build-directory private bytes of an R13-like build at most 50% of the plain
//! build's (5 worktrees, 3 pairs, Gate 1d's method)? The line is fixed in
//! `docs/gates/gate-1e.md` section 0 before any run.
//!
//! **This file is the prerequisite check and its record, not the measurement.**
//! The rule of the task is that nothing is installed. `ccache` was not
//! installed on the measuring machine (nor `sccache`), so C-1 was **skipped**
//! and no verdict is given. A measurement harness for a tool that cannot run
//! here would be untested code, so none was written; if `ccache` is later
//! installed by its owner, the workload is `g1d_space.rs`'s CMake and Ninja
//! workload with the compiler launcher and `CCACHE_DIR` inside the image, and
//! this prerequisite check is the first thing to run.
//!
//! ```text
//! TREEPOOL_G1E_OUT=$PWD/docs/gates/data/g1e \
//!   cargo test --release -p treepool-conformance --test g1e_cpp record_g1e_cpp_prerequisite -- --ignored --nocapture
//! ```

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// The places an already installed compiler cache is looked for, absolute
/// paths only. Nothing is searched through `PATH` and nothing is installed.
const CANDIDATE_DIRS: [&str; 5] = [
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/opt/local/bin",
    "~/.local/bin",
    "/usr/bin",
];
const TOOLS: [&str; 2] = ["ccache", "sccache"];

fn expand(dir: &str, home: Option<&Path>) -> Option<PathBuf> {
    match dir.strip_prefix("~/") {
        Some(rest) => home.map(|h| h.join(rest)),
        None => Some(PathBuf::from(dir)),
    }
}

/// Every installed copy of `tool` among the candidate directories.
fn installed(tool: &str, home: Option<&Path>, dirs: &[&str]) -> Vec<PathBuf> {
    dirs.iter()
        .filter_map(|d| expand(d, home))
        .map(|d| d.join(tool))
        .filter(|p| p.is_file())
        .collect()
}

/// The record: which tools were looked for, where, and what was found. Paths
/// of found tools are the tool's own, never an owner repository.
fn prerequisite_record(home: Option<&Path>, dirs: &[&str]) -> Value {
    let found: Vec<Value> = TOOLS
        .iter()
        .map(|t| {
            let at = installed(t, home, dirs);
            json!({"tool": t, "installed_at": at.iter().map(|p| p.display().to_string()).collect::<Vec<_>>()})
        })
        .collect();
    let ccache_present = !installed("ccache", home, dirs).is_empty();
    json!({
        "line": "C-1",
        "kind": "prerequisite",
        "searched": dirs,
        "tools": found,
        "ccache_installed": ccache_present,
        "decision": if ccache_present { "prerequisite-met" } else { "SKIPPED: ccache is not installed; nothing was installed, nothing was run" },
        "verdict": Value::Null,
    })
}

#[test]
fn a_missing_tool_is_found_nowhere_and_the_decision_is_a_skip() {
    let dir = std::env::temp_dir().join(format!("g1e-cpp-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let rec = prerequisite_record(None, &[dir.to_str().unwrap()]);
    assert_eq!(rec["ccache_installed"], false);
    assert!(rec["decision"].as_str().unwrap().starts_with("SKIPPED"));
    assert!(rec["verdict"].is_null());
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_present_tool_is_found_by_absolute_path_only() {
    let dir = std::env::temp_dir().join(format!("g1e-cpp-yes-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("ccache"), b"x").unwrap();
    let rec = prerequisite_record(None, &[dir.to_str().unwrap()]);
    assert_eq!(rec["ccache_installed"], true);
    assert_eq!(rec["decision"], "prerequisite-met");
    // A `~/` candidate without a home directory is not searched.
    assert!(installed("ccache", None, &["~/.local/bin"]).is_empty());
    fs::remove_dir_all(&dir).ok();
}

#[test]
#[ignore = "measurement: looks for installed tools on this machine; writes a record if TREEPOOL_G1E_OUT is set"]
fn record_g1e_cpp_prerequisite() {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let rec = prerequisite_record(home.as_deref(), &CANDIDATE_DIRS);
    eprintln!("{rec}");
    if let Some(dir) = std::env::var_os("TREEPOOL_G1E_OUT").map(PathBuf::from) {
        fs::create_dir_all(&dir).expect("out dir");
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("c1.jsonl"))
            .expect("raw data file");
        writeln!(f, "{rec}").expect("write raw data");
    }
}
