//! Swarm scenarios S3, S4 and S5 on the clone arm at 10 worktrees (backlog v2
//! item 1.8r).
//!
//! Everything runs in disposable directories or on isolated `hdiutil` images.
//! The default tests are correctness runs. The measurement is the ignored
//! `record_1_8r`, which writes raw values for the evidence file:
//!
//! ```text
//! TREEPOOL_SWARM_OUT=docs/gates/data/1.8r \
//!   cargo test -p treepool-conformance --test swarm record_1_8r -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Timing runs have the observer off (`poll_interval_ms = 0`). Correctness
//! runs have it on. They are separate runs and are summarised separately.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Barrier};

use serde_json::json;
use treepool_conformance::fixtures::{Fixture, FixtureKind, FixtureOptions, Scale, ScratchDir};
use treepool_conformance::physical::{IsolatedVolume, REQUIRE_VOLUME_ENV};
use treepool_conformance::runner::{FixtureName, PlainGit, ScaleName};
use treepool_conformance::swarm::{
    clone_backend, run_s3, run_s3_paired, run_s4, run_s5, summarize, AgentSpec, Arm, ArmOrder,
    BurstSpec, HalfBuiltPolicy, ScenarioReport, Temperature, WritersSpec,
};
use treepool_core::backend::backend_contract::{self, ContractFixture, ContractOptions};
use treepool_core::backend::StorageBackend;
use treepool_core::clone::backend::{CloneBackend, PathRepoResolver};
use treepool_core::git::Git;
use treepool_core::types::{BackendError, CommitId, CreateOutcome, CreateRequest, RepoId, Target};

// ---------------------------------------------------------------------------
// backend_contract on the real backend
// ---------------------------------------------------------------------------

#[test]
fn clone_backend_passes_backend_contract_with_real_backend_options() {
    let scratch = ScratchDir::new("swarm-contract").expect("scratch");
    let root = scratch.path().canonicalize().expect("canonicalize");
    let fixture = Fixture::try_build(
        FixtureKind::SmallFiles,
        &root.join("fx"),
        FixtureOptions {
            scale: Scale::Tiny,
            ..FixtureOptions::default()
        },
    )
    .expect("fixture");
    let git = Git::new().scrubbed(root.join("fx/home"));
    let backend =
        CloneBackend::new(Arc::new(PathRepoResolver::with_git(git.clone()))).with_git(git);
    backend_contract::run_all(
        &backend,
        &ContractFixture {
            volume: root.clone(),
            repo: RepoId::new(fixture.root.to_string_lossy()),
            commit: CommitId::new(fixture.head.clone()),
            worktrees: root.join("wts"),
        },
        &ContractOptions::real_backend(),
    );
}

// ---------------------------------------------------------------------------
// Rival requests: one winner, a clear error for the rest (review focus 3)
// ---------------------------------------------------------------------------

struct Rivals {
    wins: Vec<usize>,
    errors: Vec<BackendError>,
}

/// Releases `requests` at one barrier against `backend` and splits the outcome
/// into the indexes that won and the errors of the rest.
fn race(backend: &dyn StorageBackend, requests: Vec<CreateRequest>) -> Rivals {
    let barrier = Barrier::new(requests.len());
    let results: Vec<_> = std::thread::scope(|s| {
        let hs: Vec<_> = requests
            .iter()
            .map(|req| {
                let barrier = &barrier;
                s.spawn(move || {
                    barrier.wait();
                    backend.create_view(req)
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let mut out = Rivals {
        wins: Vec::new(),
        errors: Vec::new(),
    };
    for (i, r) in results.into_iter().enumerate() {
        match r {
            Ok(CreateOutcome::Created(_)) => out.wins.push(i),
            Ok(CreateOutcome::Delegate(reason)) => panic!("request {i} delegated: {reason}"),
            Err(e) => out.errors.push(e),
        }
    }
    out
}

fn arm_for(dir: &Path, label: &str) -> Arm {
    Arm::build(dir, label, FixtureKind::SmallFiles, Scale::Tiny).expect("arm")
}

fn listed(arm: &Arm) -> usize {
    let out = arm
        .git()
        .run_with(&arm.root, 0, &["worktree", "list", "--porcelain"], false)
        .expect("worktree list");
    out.stdout
        .lines()
        .filter(|l| l.starts_with("worktree "))
        .count()
}

fn branches(arm: &Arm, pattern: &str) -> usize {
    let out = arm
        .git()
        .run_with(
            &arm.root,
            0,
            &["branch", "--list", pattern, "--format=%(refname)"],
            false,
        )
        .expect("branch list");
    out.stdout.lines().filter(|l| !l.is_empty()).count()
}

/// One round of both rival races on both arms. The record holds what each arm
/// did; `problems` lists every way the clone arm broke the rules (empty is a
/// pass). What plain Git did is recorded, not judged.
fn rivals_round(round: usize) -> serde_json::Value {
    let scratch = ScratchDir::new("swarm-rivals").expect("scratch");
    let dir = scratch.path().canonicalize().unwrap();
    let mut record = serde_json::Map::new();
    let mut problems: Vec<String> = Vec::new();
    for label in ["plain-git", "clone"] {
        let arm = arm_for(&dir, label);
        let repo = RepoId::new(arm.root.to_string_lossy());
        let at = CommitId::new(arm.fixture.head.clone());
        let backend: Box<dyn StorageBackend> = if label == "clone" {
            Box::new(clone_backend(&arm))
        } else {
            Box::new(PlainGit)
        };

        // Eight agents want the same branch name, each at its own path.
        let same_branch: Vec<CreateRequest> = (0..8)
            .map(|i| CreateRequest {
                repo: repo.clone(),
                worktree_path: arm.wts.join(format!("a{i}")),
                target: Target::NewBranch {
                    name: "rival/same-branch".into(),
                    at: at.clone(),
                },
            })
            .collect();
        let a = race(backend.as_ref(), same_branch.clone());

        // Six agents want the same path under different branch names.
        let same_path: Vec<CreateRequest> = (0..6)
            .map(|i| CreateRequest {
                repo: repo.clone(),
                worktree_path: arm.wts.join("shared"),
                target: Target::NewBranch {
                    name: format!("rival/path-{i}"),
                    at: at.clone(),
                },
            })
            .collect();
        let b = race(backend.as_ref(), same_path);
        // Error text names the scratch directory; keep the machine's temp path
        // out of the committed record.
        let scratch_text = dir.to_string_lossy().into_owned();
        let texts = |r: &Rivals| {
            r.errors
                .iter()
                .map(|e| e.to_string().replace(&scratch_text, "<scratch>"))
                .collect::<Vec<_>>()
        };
        record.insert(
            label.into(),
            json!({
                "same_branch": {"requests": 8, "wins": a.wins.len(), "errors": texts(&a)},
                "same_path": {"requests": 6, "wins": b.wins.len(), "errors": texts(&b)},
            }),
        );
        if label == "plain-git" {
            continue;
        }
        if a.wins.len() != 1 {
            problems.push(format!("same branch: {} winners", a.wins.len()));
        }
        if b.wins.len() != 1 {
            problems.push(format!("same path: {} winners", b.wins.len()));
        }
        for e in &a.errors {
            if !matches!(e, BackendError::BranchInUse { .. }) {
                problems.push(format!(
                    "a rival for a branch name got {e}, not BranchInUse"
                ));
            }
        }
        for e in &b.errors {
            if !matches!(e, BackendError::PathExists { .. } | BackendError::Busy) {
                problems.push(format!(
                    "a rival for a path got {e}, not PathExists or Busy"
                ));
            }
        }
        // Nothing left behind: one worktree per winner, one branch per
        // winner, no path of a loser, no staging directory.
        if listed(&arm) != 3 {
            problems.push(format!("Git lists {} worktrees, 3 expected", listed(&arm)));
        }
        if branches(&arm, "rival/same-branch") != 1 || branches(&arm, "rival/path-*") != 1 {
            problems.push("a losing request left a branch behind".into());
        }
        for (i, req) in same_branch.iter().enumerate() {
            if req.worktree_path.exists() != a.wins.contains(&i) {
                problems.push(format!("path {i} exists or is missing against its outcome"));
            }
        }
        let names: BTreeSet<String> = fs::read_dir(&arm.wts)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        if names.iter().any(|n| n.starts_with(".treepool")) {
            problems.push(format!("staging directories left behind: {names:?}"));
        }
    }
    record.insert("record".into(), json!("rivals"));
    record.insert("round".into(), json!(round));
    record.insert("clone_problems".into(), json!(problems));
    serde_json::Value::Object(record)
}

#[test]
fn rival_requests_give_one_winner_and_clear_errors_for_the_rest() {
    for round in 0..5 {
        let r = rivals_round(round);
        assert_eq!(
            r["clone_problems"].as_array().map(Vec::len),
            Some(0),
            "round {round}: {r}"
        );
        eprintln!("round {round}: {r}");
    }
}

// ---------------------------------------------------------------------------
// S3, S4, S5 (correctness runs)
// ---------------------------------------------------------------------------

#[test]
fn s3_burst_at_ten_worktrees_is_correct_and_reports_winners_and_rejected_apart() {
    let scratch = ScratchDir::new("swarm-s3").expect("scratch");
    let spec = BurstSpec::s03();
    assert_eq!(spec.half_built, HalfBuiltPolicy::PendingUntilComplete);
    let report = run_s3(&spec, scratch.path(), None).expect("run");
    eprintln!("{}", report.to_json());
    assert!(report.passed(), "{report}");
    assert!(report.observer_on, "this is a correctness run");
    assert_eq!(report.run_kind(), "correctness");
    let s = &report.subject;
    assert_eq!(
        (s.requests, s.wins, s.rejected, s.bypassed_total()),
        (14, 10, 4, 0)
    );
    assert_eq!(
        s.winner_ready_ms().len(),
        10,
        "every winner got a clean git status"
    );
    assert_eq!(s.rejected_call_ms().len(), 4);
    assert!(s.last_agent_ready_ms.is_some());
    // Plain Git ran as wide as the subject: the same 14 calls overlapped.
    assert!(
        report.oracle.max_in_flight >= 10,
        "plain Git must run at least 10 wide, saw {}",
        report.oracle.max_in_flight
    );
    assert!(s.max_in_flight >= 10, "subject width {}", s.max_in_flight);
    assert!(s.cpu.is_some_and(|c| c.user_ms + c.sys_ms > 0.0));
    // The JSON has winners and rejected requests apart and no pooled latency.
    let j = report.to_json();
    for arm in ["oracle", "subject"] {
        assert!(j[arm].get("latency_ms").is_none());
        assert!(j[arm]["winners"]["ready_ms"].is_array());
        assert!(j[arm]["rejected_requests"]["call_ms"].is_array());
    }
}

#[test]
fn s3_timing_run_has_the_observer_off() {
    let scratch = ScratchDir::new("swarm-s3-timing").expect("scratch");
    let mut spec = BurstSpec::s03();
    spec.poll_interval_ms = 0;
    let report = run_s3(&spec, scratch.path(), None).expect("run");
    assert!(report.passed(), "{report}");
    assert!(!report.observer_on);
    assert_eq!(report.run_kind(), "timing");
    assert_eq!(
        report.polls,
        (0, 0),
        "no observer poll may run in a timing run"
    );
    assert!(
        report.pending_until_complete.is_empty() && report.subject_half_built.is_empty(),
        "an observer-off run observes nothing"
    );
}

#[test]
fn s4_conflicting_edits_stay_private_and_commits_equal_plain_git() {
    let scratch = ScratchDir::new("swarm-s4").expect("scratch");
    let report = run_s4(&AgentSpec::s04(), scratch.path(), None).expect("run");
    assert!(report.passed(), "{report}");
    assert_eq!(report.subject.wins, 10);
}

#[test]
fn s5_parallel_writers_lose_no_write_and_leak_nothing() {
    let scratch = ScratchDir::new("swarm-s5").expect("scratch");
    let report = run_s5(&WritersSpec::s05(), scratch.path(), None).expect("run");
    eprintln!("{}", report.to_json());
    assert!(report.passed(), "{report}");
    assert_eq!(report.counters["torn_reads"], 0);
    assert_eq!(report.subject.wins, 10);
}

// ---------------------------------------------------------------------------
// The measurement (ignored: slow, needs hdiutil)
// ---------------------------------------------------------------------------

fn volume_required(test: &str) -> bool {
    match IsolatedVolume::create(64) {
        Ok(_) => true,
        Err(e) => {
            assert!(
                std::env::var(REQUIRE_VOLUME_ENV).as_deref() != Ok("1"),
                "{test}: isolated APFS image required: {e}"
            );
            eprintln!("SKIPPED {test}: cannot create an isolated APFS image ({e}).");
            false
        }
    }
}

fn tool(program: &str, args: &[&str]) -> String {
    Command::new(program)
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|e| format!("unavailable: {e}"))
}

/// Setup text for the evidence file. No user, host or path names.
fn host_record() -> serde_json::Value {
    json!({
        "record": "host",
        "macos": tool("sw_vers", &["-productVersion"]),
        "build": tool("sw_vers", &["-buildVersion"]),
        "cpu": tool("sysctl", &["-n", "machdep.cpu.brand_string"]),
        "ncpu": tool("sysctl", &["-n", "hw.ncpu"]),
        "memory_bytes": tool("sysctl", &["-n", "hw.memsize"]),
        "git": tool("git", &["--version"]),
        "rustc": tool("rustc", &["-V"]),
        "profile": if cfg!(debug_assertions) { "debug (cargo test)" } else { "release" },
    })
}

struct Setup {
    label: &'static str,
    spec: BurstSpec,
    volume_mib: u64,
}

/// `tiny`: the bundled S3 trace as written (tens of files). `files-2000`: the
/// small-files fixture at standard scale (about 2,000 tracked files), two
/// revisions, main moving; the size Gate 1 line 2 measures first.
fn setups() -> Vec<Setup> {
    let tiny = BurstSpec::s03();
    let mut big = BurstSpec::s03();
    big.fixture = FixtureName::SmallFiles;
    big.scale = ScaleName::Standard;
    big.revisions = vec!["main".into(), "main~1".into()];
    big.pre_advance = 1;
    vec![
        Setup {
            label: "tiny",
            spec: tiny,
            volume_mib: 256,
        },
        Setup {
            label: "files-2000",
            spec: big,
            volume_mib: 1024,
        },
    ]
}

fn record_line(
    out: &mut fs::File,
    setup: &str,
    pair: usize,
    report: &ScenarioReport,
) -> std::io::Result<()> {
    let mut j = report.to_json();
    let obj = j.as_object_mut().expect("report is an object");
    obj.insert("setup".into(), json!(setup));
    obj.insert("pair".into(), json!(pair));
    writeln!(out, "{j}")
}

/// Raw values for 1.8r. Fresh image per arm per run; the arm order alternates
/// by pair; each pair is run warm and remount-cold as timing runs (observer
/// off), plus one warm correctness run (observer on). Set
/// `TREEPOOL_SWARM_PAIRS` (default 5) and `TREEPOOL_SWARM_SETUPS`
/// (comma list of `tiny`, `files-2000`; default both).
#[test]
#[ignore = "records 1.8r numbers; slow, needs hdiutil"]
fn record_1_8r() {
    if !volume_required("record_1_8r") {
        return;
    }
    let pairs: usize = std::env::var("TREEPOOL_SWARM_PAIRS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    let wanted = std::env::var("TREEPOOL_SWARM_SETUPS").unwrap_or_default();
    let out_dir = PathBuf::from(
        std::env::var("TREEPOOL_SWARM_OUT").expect("set TREEPOOL_SWARM_OUT to the data directory"),
    );
    fs::create_dir_all(&out_dir).unwrap();
    fs::write(out_dir.join("host.json"), format!("{}\n", host_record())).unwrap();
    let mut s3 = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out_dir.join("s3.jsonl"))
        .unwrap();

    for setup in setups()
        .into_iter()
        .filter(|s| wanted.is_empty() || wanted.split(',').any(|w| w == s.label))
    {
        for pair in 0..pairs {
            let order = ArmOrder::for_pair(pair);
            for temperature in [Temperature::Warm, Temperature::Cold] {
                let mut spec = setup.spec.clone();
                spec.poll_interval_ms = 0; // timing run: no observer
                let report = run_s3_paired(&spec, order, temperature, setup.volume_mib)
                    .unwrap_or_else(|e| panic!("{} pair {pair}: {e}", setup.label));
                assert!(!report.observer_on);
                eprintln!(
                    "{} pair {pair} {} {}: {}",
                    setup.label,
                    order.label(),
                    temperature.label(),
                    if report.passed() { "ok" } else { "FAILED" }
                );
                record_line(&mut s3, setup.label, pair, &report).unwrap();
            }
            // Correctness run: observer on, warm only (visibility does not
            // depend on cache state). Its timings are never used.
            let mut spec = setup.spec.clone();
            spec.poll_interval_ms = 1;
            let report = run_s3_paired(&spec, order, Temperature::Warm, setup.volume_mib)
                .unwrap_or_else(|e| panic!("{} pair {pair} observed: {e}", setup.label));
            assert!(report.observer_on);
            eprintln!(
                "{} pair {pair} {} observed: {}",
                setup.label,
                order.label(),
                if report.passed() { "ok" } else { "FAILED" }
            );
            record_line(&mut s3, setup.label, pair, &report).unwrap();
        }
    }
    drop(s3);

    // Rival requests, 20 rounds on both arms.
    let mut rivals = fs::File::create(out_dir.join("rivals.jsonl")).unwrap();
    for round in 0..20 {
        let r = rivals_round(round);
        assert_eq!(r["clone_problems"].as_array().map(Vec::len), Some(0), "{r}");
        writeln!(rivals, "{r}").unwrap();
    }
    drop(rivals);

    // S4 and S5, one fresh image per run.
    let mut other = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out_dir.join("s4-s5.jsonl"))
        .unwrap();
    for pair in 0..pairs {
        let vol = IsolatedVolume::create(1024).expect("image");
        let r4 = run_s4(&AgentSpec::s04(), vol.mount_path(), Some(&vol)).unwrap();
        record_line(&mut other, "s4", pair, &r4).unwrap();
        drop(vol);
        let vol = IsolatedVolume::create(1024).expect("image");
        let r5 = run_s5(&WritersSpec::s05(), vol.mount_path(), Some(&vol)).unwrap();
        record_line(&mut other, "s5", pair, &r5).unwrap();
        eprintln!(
            "pair {pair}: S4 {} S5 {}",
            if r4.passed() { "ok" } else { "FAILED" },
            if r5.passed() { "ok" } else { "FAILED" }
        );
    }
    summarize_out(&out_dir);
}

fn read_records(path: &Path) -> Vec<serde_json::Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("a JSON line"))
        .collect()
}

fn summarize_out(dir: &Path) {
    let text = summarize(&read_records(&dir.join("s3.jsonl"))).expect("summary");
    fs::write(dir.join("s3-summary.md"), &text).unwrap();
    eprintln!("{text}");
}

/// Regenerates `s3-summary.md` from the committed raw values.
#[test]
#[ignore = "reads TREEPOOL_SWARM_OUT"]
fn summarize_1_8r() {
    let dir = PathBuf::from(std::env::var("TREEPOOL_SWARM_OUT").expect("set TREEPOOL_SWARM_OUT"));
    summarize_out(&dir);
}
