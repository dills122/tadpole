//! Gate 1 space lines (backlog v2 item G1): line 3 (one added worktree on the
//! tracked-only 160 MiB fixture) and the tracked-file part of line 4 (real
//! repositories, incremental physical space against plain Git after creation,
//! a one-byte edit and a restore). **That is not the fixed line 4**, which is
//! "after the S6 workload" and includes builds; no build is run here, so this
//! runner gives partial evidence only (docs/gates/gate-1.md).
//!
//! Both are paired measurements on fresh isolated `hdiutil` APFS images: one
//! image per arm per pair, the arm order alternating with the pair index. The
//! plain-Git arm is `git worktree add` ([`PlainGit`]); the clone arm is
//! [`CloneArm`], which is `CloneBackend` with plain Git as the fallback when it
//! delegates, the way a launcher would run it. No observer runs in either arm.
//!
//! Space is the free-space delta of the image (the ground truth, `statvfs`
//! after `sync`, read until two readings agree) and, for the tracked files, the
//! extent accounting of item 0.8 ([`cohort`]). A delta is claimed only above
//! the 64 MiB noise floor (decided 2026-12-06 [S88]); below it the record
//! says so.
//!
//! # Line 3
//!
//! `LargeAssets`, standard scale: 20 files of 8 MiB, tracked, no other data.
//! One worktree is added per arm. Raw data: `line3.jsonl`.
//!
//! # Line 4 and the data rules
//!
//! The repositories come from a map file kept **outside Git**
//! (`TREEPOOL_G1_REPOS`: one line per repository, tab separated: label, class,
//! path; blank lines and `#` lines are skipped). Originals are only read:
//! `git ls-tree` and `git count-objects` for sizes, and `git clone --local
//! --no-hardlinks` into a fresh image. Worktrees, edits and everything else
//! happen in the disposable copy, which is deleted with its image. **No name,
//! path or file content is ever written to the raw data or printed**: records
//! carry the label, the class and aggregates (counts, bytes, milliseconds). An
//! error text is scrubbed of the original path before it is stored.
//!
//! The workload after creation is S6 *without a build* (no install or build
//! script may run in a copy of a private repository): ten worktrees are made,
//! then one tracked text file of 1 KiB to 1 MiB is changed by one byte in every
//! worktree (even worktrees in place, odd ones by atomic rename, as in
//! `traces/build/s06.toml`) and then restored with `git checkout`. Build output
//! is therefore **not** in these numbers; it is the same bytes on both arms and
//! is handled as arithmetic in the record.
//!
//! ```text
//! TREEPOOL_G1_OUT=$PWD/docs/gates/data/g1/space \
//!   cargo test --release -p treepool-conformance --test g1_space record_g1_line3 -- --ignored --nocapture --test-threads=1
//! TREEPOOL_G1_OUT=$PWD/docs/gates/data/g1/space TREEPOOL_G1_REPOS=/path/outside/git/repos.tsv \
//!   cargo test --release -p treepool-conformance --test g1_space record_g1_line4 -- --ignored --nocapture --test-threads=1
//! ```

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use treepool_conformance::clone_arm::{AddResult, CloneArm};
use treepool_conformance::fixtures::{Fixture, FixtureKind, FixtureOptions, Scale};
use treepool_conformance::physical::{cohort, IsolatedVolume};
use treepool_conformance::runner::PlainGit;
use treepool_conformance::swarm::ArmOrder;
use treepool_core::backend::StorageBackend;
use treepool_core::clone::backend::CreateOptions;
use treepool_core::types::{CommitId, CreateOutcome, CreateRequest, RepoId, Target};

const MIB: u64 = 1024 * 1024;
/// 64 MiB, decided 2026-12-06 [S88].
const NOISE_FLOOR_BYTES: u64 = 64 * MIB;

// ---------------------------------------------------------------------------
// Pure helpers (default tests)
// ---------------------------------------------------------------------------

/// `1 - clone / plain`, or `None` when plain Git added nothing to divide by.
fn reduction(plain: i64, clone: i64) -> Option<f64> {
    (plain > 0).then(|| 1.0 - clone as f64 / plain as f64)
}

/// Whether the gap between the arms is large enough to be quoted at all: the
/// difference of the two deltas is the quantity measured, and it must reach the
/// noise floor.
fn gap_above_floor(plain: i64, clone: i64) -> bool {
    (plain - clone).unsigned_abs() >= NOISE_FLOOR_BYTES
}

/// The variant name of a payload-free reason, never a message.
fn reason_key(reason: impl std::fmt::Debug) -> String {
    format!("{reason:?}")
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect()
}

/// Removes every secret (a path, a name) from text before it is stored.
fn scrub(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_string();
    for s in secrets {
        if s.len() >= 3 {
            out = out.replace(s.as_str(), "<repo>");
        }
    }
    out.chars().take(300).collect()
}

/// Which tracked file to change in every worktree: the first by path among
/// plain text files of 1 KiB to 1 MiB. Deterministic, so both arms touch the
/// same file.
fn pick_edit_file(files: &[(String, u64)]) -> Option<String> {
    const TEXT: [&str; 12] = [
        "rs", "ts", "tsx", "js", "jsx", "json", "md", "txt", "toml", "go", "py", "css",
    ];
    let mut best: Option<&String> = None;
    for (path, size) in files {
        let ext = Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");
        let name = Path::new(path)
            .file_name()
            .and_then(|e| e.to_str())
            .unwrap_or("");
        if (1024..=MIB).contains(size)
            && TEXT.contains(&ext)
            && !name.starts_with('.')
            && best.is_none_or(|b| path < b)
        {
            best = Some(path);
        }
    }
    best.cloned()
}

/// Offset of the first ASCII letter or digit, where a one-byte change keeps the
/// file the same size and still text.
fn edit_offset(bytes: &[u8]) -> Option<usize> {
    bytes.iter().position(|b| b.is_ascii_alphanumeric())
}

/// The changed byte: a letter swaps case, a digit moves to the next digit.
fn edit_byte(b: u8) -> u8 {
    if b.is_ascii_digit() {
        b'0' + (b - b'0' + 1) % 10
    } else {
        b ^ 0x20
    }
}

/// Image capacity: the copy of the repository, the source checkout, `n`
/// worktrees and headroom. The backing file is sparse, so over-sizing costs
/// nothing.
fn volume_mib_for(git_bytes: u64, tracked_bytes: u64, files: u64, n: usize) -> u64 {
    let tree = tracked_bytes + files * 4096;
    let tree_mib = tree.div_ceil(MIB);
    let git_mib = git_bytes.div_ceil(MIB);
    1024 + 3 * git_mib + tree_mib * (n as u64 + 3) * 2
}

/// Free-space trapezoid integral of cost over time, in byte-hours, from
/// `(seconds, free_bytes)` samples and the baseline free bytes.
fn byte_hours(samples: &[(f64, u64)], baseline: u64) -> f64 {
    let mut sum = 0.0;
    for w in samples.windows(2) {
        let (t0, f0) = w[0];
        let (t1, f1) = w[1];
        let c0 = baseline as f64 - f0 as f64;
        let c1 = baseline as f64 - f1 as f64;
        sum += (c0 + c1) / 2.0 * (t1 - t0);
    }
    sum / 3600.0
}

#[test]
fn reduction_is_one_minus_the_ratio_and_needs_something_to_divide() {
    assert_eq!(reduction(100, 0), Some(1.0));
    assert_eq!(reduction(100, 50), Some(0.5));
    assert_eq!(reduction(100, 150), Some(-0.5));
    assert_eq!(reduction(0, 10), None);
    assert_eq!(reduction(-5, 10), None);
}

#[test]
fn the_gap_between_arms_needs_the_noise_floor_to_be_quoted() {
    let m = MIB as i64;
    assert!(!gap_above_floor(12 * m, 0));
    assert!(!gap_above_floor(64 * m - 1, 0));
    assert!(gap_above_floor(64 * m, 0));
    assert!(gap_above_floor(200 * m, 3 * m));
}

#[test]
fn a_reason_is_stored_as_its_variant_name_only() {
    #[derive(Debug)]
    enum R {
        Plain,
        #[allow(dead_code)]
        Payload(&'static str),
    }
    assert_eq!(reason_key(R::Plain), "Plain");
    assert_eq!(reason_key(R::Payload("secret/path")), "Payload");
    assert_eq!(
        reason_key(treepool_core::types::DelegateReason::Submodules),
        "Submodules"
    );
}

#[test]
fn scrub_removes_the_original_path_and_name_and_caps_the_length() {
    let secrets = vec![
        "/home/x/private-repo".to_string(),
        "private-repo".to_string(),
    ];
    let s = scrub(
        "fatal: '/home/x/private-repo' is not a repo; private-repo",
        &secrets,
    );
    assert!(!s.contains("private-repo"), "{s}");
    assert!(s.contains("<repo>"));
    assert!(scrub(&"a".repeat(1000), &secrets).len() <= 300);
}

#[test]
fn the_edit_file_is_the_first_small_plain_text_file_by_path() {
    let files = vec![
        ("zeta.md".to_string(), 5000),
        ("a/tiny.md".to_string(), 10),
        ("a/huge.json".to_string(), 5 * MIB),
        ("a/.hidden.md".to_string(), 5000),
        ("a/image.png".to_string(), 5000),
        ("b/mid.ts".to_string(), 5000),
    ];
    assert_eq!(pick_edit_file(&files).as_deref(), Some("b/mid.ts"));
    assert_eq!(pick_edit_file(&files[..5]), Some("zeta.md".to_string()));
    assert_eq!(pick_edit_file(&[]), None);
}

#[test]
fn a_one_byte_edit_keeps_the_size_and_the_text() {
    let mut b = b"\n\n  ab c".to_vec();
    let at = edit_offset(&b).expect("a letter");
    assert_eq!(at, 4);
    let before = b.len();
    b[at] = edit_byte(b[at]);
    assert_eq!(b.len(), before);
    assert_eq!(&b, b"\n\n  Ab c");
    assert_eq!(edit_byte(b'9'), b'0');
    assert_eq!(edit_byte(b'4'), b'5');
    assert_eq!(edit_offset(b"\n\t \x00\xff"), None);
}

#[test]
fn byte_hours_integrates_the_cost_over_time() {
    // Two samples one hour apart: cost 0 B, then 3,600 B. The trapezoid between
    // them is the mean cost (1,800 B) over one hour, 1,800 byte-hours.
    let s = [(0.0, 1_000_000u64), (3600.0, 1_000_000 - 3600)];
    assert!((byte_hours(&s, 1_000_000) - 1800.0).abs() < 1e-6);
    assert_eq!(byte_hours(&s[..1], 1_000_000), 0.0);
}

#[test]
fn the_volume_is_large_enough_for_the_copy_and_every_worktree() {
    let mib = volume_mib_for(50 * MIB, 20 * MIB, 1500, 10);
    // 3 x 50 + (20 + 1500*4096/MiB ~6) x 13 x 2, plus 1024.
    assert!(mib >= 1024 + 150 + 26 * 13, "{mib}");
}

// ---------------------------------------------------------------------------
// Environment
// ---------------------------------------------------------------------------

fn out_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("TREEPOOL_G1_OUT")?);
    fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn append_jsonl(dir: &Path, name: &str, value: &Value) {
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(name))
        .expect("raw data file");
    writeln!(f, "{value}").expect("write raw data");
}

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn load1() -> Option<f64> {
    let mut a = [0f64; 3];
    // SAFETY: `a` has room for the three samples asked for.
    let n = unsafe { libc::getloadavg(a.as_mut_ptr(), 3) };
    (n >= 1).then_some(a[0])
}

fn ms(d: Duration) -> f64 {
    (d.as_secs_f64() * 10_000.0).round() / 10.0
}

/// Raw free bytes of the volume holding `path`: no sync, cheap enough to
/// sample.
fn statvfs_free(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut s = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: `c` is a valid C string and `s` is a valid out-pointer.
    let rc = unsafe { libc::statvfs(c.as_ptr(), s.as_mut_ptr()) };
    if rc != 0 {
        return None;
    }
    // SAFETY: statvfs succeeded, so the struct is initialised.
    let s = unsafe { s.assume_init() };
    Some(s.f_bavail as u64 * s.f_frsize)
}

/// Free bytes once two readings in a row agree (at most 20 reads, 100 ms
/// apart). The caller subtracts signed, so a rise is a negative cost.
fn settled_free(vol: &IsolatedVolume) -> u64 {
    let mut last = vol.free_bytes().expect("free bytes");
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(100));
        let now = vol.free_bytes().expect("free bytes");
        if now == last {
            break;
        }
        last = now;
    }
    last
}

/// Samples the volume's free bytes every 250 ms until stopped.
struct Sampler {
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<Vec<(f64, u64)>>>,
}

impl Sampler {
    fn start(mount: PathBuf) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            let t0 = Instant::now();
            let mut out = Vec::new();
            loop {
                if let Some(f) = statvfs_free(&mount) {
                    out.push((t0.elapsed().as_secs_f64(), f));
                }
                if flag.load(Ordering::Relaxed) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            out
        });
        Self {
            stop,
            handle: Some(handle),
        }
    }

    fn finish(mut self) -> Vec<(f64, u64)> {
        self.stop.store(true, Ordering::Relaxed);
        self.handle
            .take()
            .map(|h| h.join().unwrap_or_default())
            .unwrap_or_default()
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn host_record() -> Value {
    let tool = |program: &str, args: &[&str]| {
        Command::new(program)
            .args(args)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    };
    json!({
        "cpu": tool("sysctl", &["-n", "machdep.cpu.brand_string"]),
        "macos": tool("sw_vers", &["-productVersion"]),
        "git": tool("git", &["--version"]),
        "load1": load1(),
    })
}

/// A scrubbed Git run: no user or system configuration, a scratch `HOME`.
fn git_run(home: &Path, cwd: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .current_dir(cwd)
        .args(args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        .env("GIT_PAGER", "cat")
        .env("GIT_AUTHOR_NAME", "Treepool G1")
        .env("GIT_AUTHOR_EMAIL", "g1@example.invalid")
        .env("GIT_COMMITTER_NAME", "Treepool G1")
        .env("GIT_COMMITTER_EMAIL", "g1@example.invalid")
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!(
            "git {} failed ({}): {}",
            args.first().copied().unwrap_or(""),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

fn new_branch(repo: &Path, head: &str, to: PathBuf, branch: &str) -> CreateRequest {
    CreateRequest {
        repo: RepoId::new(repo.to_string_lossy()),
        worktree_path: to,
        target: Target::NewBranch {
            name: branch.into(),
            at: CommitId::new(head.to_string()),
        },
    }
}

/// One creation on an arm. Returns what was decided and whether a worktree
/// exists afterwards. The clone arm falls back to plain Git on a delegation, as
/// a launcher would.
fn create_on(arm_name: &str, clone: &CloneArm, req: &CreateRequest) -> (Value, bool) {
    if arm_name == "plain" {
        return match PlainGit.create_view(req) {
            Ok(CreateOutcome::Created(_)) => (json!({"decided": "created"}), true),
            Ok(CreateOutcome::Delegate(r)) => (
                json!({"decided": "plain-delegated", "reason": reason_key(r)}),
                false,
            ),
            Err(e) => (
                json!({"decided": "failed", "error": scrub(&e.to_string(), &[])}),
                false,
            ),
        };
    }
    match clone.add(req, &CreateOptions::default()) {
        AddResult::Created(_) => (json!({"decided": "created"}), true),
        AddResult::Delegated(reason) => {
            // Plain Git runs the original request.
            match PlainGit.create_view(req) {
                Ok(CreateOutcome::Created(_)) => (
                    json!({"decided": "delegated", "reason": reason_key(reason)}),
                    true,
                ),
                other => (
                    json!({"decided": "delegated-then-failed", "reason": reason_key(reason),
                           "error": scrub(&format!("{other:?}"), &[])}),
                    false,
                ),
            }
        }
        AddResult::Refused(e) => (
            json!({"decided": "refused", "error": scrub(&e.to_string(), &[])}),
            false,
        ),
    }
}

// ---------------------------------------------------------------------------
// Line 3
// ---------------------------------------------------------------------------

fn line3_arm(pair: usize, position: usize, arm_name: &str) -> Value {
    let vol = IsolatedVolume::create(1024).expect("isolated volume");
    let fx = Fixture::try_build(
        FixtureKind::LargeAssets,
        &vol.mount_path().join("fx"),
        FixtureOptions {
            scale: Scale::Standard,
            ..FixtureOptions::default()
        },
    )
    .expect("fixture on the isolated volume");
    let home = fx.root.parent().expect("fixture dir").join("home");
    fs::create_dir_all(&home).ok();
    let payload = 20 * 8 * MIB;
    let to = vol.mount_path().join("wt");
    let req = new_branch(&fx.root, &fx.head, to.clone(), arm_name);
    let clone = CloneArm::new();

    let load_before = load1();
    let baseline = settled_free(&vol);
    let t = Instant::now();
    let (decided, exists) = create_on(arm_name, &clone, &req);
    let create_ms = ms(t.elapsed());
    let after = settled_free(&vol);
    let cost = baseline as i64 - after as i64;

    let assets = |root: &Path| root.join("assets");
    let (added, shared, unmeasurable) = if exists {
        let pair_c = cohort(&[assets(&fx.root), assets(&to)]);
        let main_c = cohort(&[assets(&fx.root)]);
        match (pair_c, main_c) {
            (Ok(p), Ok(m)) => (
                Some(p.distinct_bytes as i64 - m.distinct_bytes as i64),
                Some(p.shared_bytes),
                p.unmeasurable.len(),
            ),
            _ => (None, None, 0),
        }
    } else {
        (None, None, 0)
    };
    let clean = exists
        && git_run(&home, &to, &["status", "--porcelain"])
            .map(|s| s.trim().is_empty())
            .unwrap_or(false);

    json!({
        "line": 3,
        "pair": pair,
        "position_in_pair": position,
        "order": ArmOrder::for_pair(pair).label(),
        "arm": arm_name,
        "payload_bytes": payload,
        "decision": decided,
        "worktree_exists": exists,
        "status_clean": clean,
        "free_before": baseline,
        "free_after": after,
        "cost_bytes": cost,
        "cost_pct_of_payload": (cost as f64 / payload as f64 * 10_000.0).round() / 100.0,
        "extent_added_bytes": added,
        "extent_shared_bytes": shared,
        "extent_unmeasurable_files": unmeasurable,
        "create_ms": create_ms,
        "load1_before": load_before,
        "load1_after": load1(),
        "image_mib": 1024,
        "observer": "none",
    })
}

#[test]
#[ignore = "measurement: writes raw values; see the module comment"]
fn record_g1_line3() {
    let Some(dir) = out_dir() else {
        eprintln!("TREEPOOL_G1_OUT is not set: nothing to write");
        return;
    };
    let pairs = env_usize("TREEPOOL_G1_PAIRS", 5);
    append_jsonl(
        &dir,
        "host.jsonl",
        &json!({"kind": "line3", "host": host_record()}),
    );
    for pair in 0..pairs {
        let arms = match ArmOrder::for_pair(pair) {
            ArmOrder::OracleFirst => ["plain", "clone"],
            ArmOrder::SubjectFirst => ["clone", "plain"],
        };
        for (position, arm) in arms.iter().enumerate() {
            let rec = line3_arm(pair, position, arm);
            eprintln!(
                "line3 pair={pair} arm={arm} cost_bytes={} added={:?} clean={} load1={:?}",
                rec["cost_bytes"],
                rec["extent_added_bytes"],
                rec["status_clean"],
                rec["load1_before"]
            );
            append_jsonl(&dir, "line3.jsonl", &rec);
        }
    }
}

// ---------------------------------------------------------------------------
// Line 4
// ---------------------------------------------------------------------------

struct RepoSpec {
    label: String,
    class: String,
    path: PathBuf,
}

fn read_map(path: &Path) -> Vec<RepoSpec> {
    let text = fs::read_to_string(path).expect("repository map file");
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let mut p = l.split('\t');
            Some(RepoSpec {
                label: p.next()?.trim().to_string(),
                class: p.next()?.trim().to_string(),
                path: PathBuf::from(p.next()?.trim()),
            })
        })
        .collect()
}

#[test]
fn the_map_file_is_read_as_label_class_path() {
    let dir = std::env::temp_dir().join(format!("g1-map-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let f = dir.join("m.tsv");
    fs::write(&f, "# note\nR1\tnpm, small\t/x/y\n\nR2\tRust\t/z\n").unwrap();
    let specs = read_map(&f);
    fs::remove_dir_all(&dir).ok();
    assert_eq!(specs.len(), 2);
    assert_eq!(specs[0].label, "R1");
    assert_eq!(specs[0].class, "npm, small");
    assert_eq!(specs[1].path, PathBuf::from("/z"));
}

/// Read-only facts about an original: tracked file count and bytes at HEAD and
/// the size of its object store. Git runs with `GIT_OPTIONAL_LOCKS=0`.
fn original_sizes(home: &Path, orig: &Path) -> Result<(u64, u64, u64), String> {
    let run = |args: &[&str]| -> Result<String, String> {
        let out = Command::new("git")
            .current_dir(orig)
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", home)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(format!(
                "git {} failed",
                args.first().copied().unwrap_or("")
            ))
        }
    };
    let tree = run(&["ls-tree", "-r", "-l", "HEAD"])?;
    let (mut files, mut bytes) = (0u64, 0u64);
    for line in tree.lines() {
        // "<mode> <type> <sha> <size>\t<path>"; only the meta part is read.
        let meta = line.split('\t').next().unwrap_or("");
        let mut f = meta.split_whitespace();
        let (_mode, kind, _sha, size) = (f.next(), f.next(), f.next(), f.next());
        if kind == Some("blob") {
            files += 1;
            bytes += size.and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        }
    }
    let count = run(&["count-objects", "-v"])?;
    let mut kib = 0u64;
    for line in count.lines() {
        if let Some((k, v)) = line.split_once(':') {
            if k == "size" || k == "size-pack" {
                kib += v.trim().parse::<u64>().unwrap_or(0);
            }
        }
    }
    Ok((files, bytes, kib * 1024))
}

/// Tracked files (path, size) of a checkout, from its own index.
fn tracked_files(home: &Path, tree: &Path) -> Result<Vec<(String, u64)>, String> {
    let list = git_run(home, tree, &["ls-files", "-z"])?;
    let mut out = Vec::new();
    for rel in list.split('\0').filter(|p| !p.is_empty()) {
        if let Ok(m) = fs::symlink_metadata(tree.join(rel)) {
            if m.is_file() {
                out.push((rel.to_string(), m.len()));
            }
        }
    }
    Ok(out)
}

fn status_clean(home: &Path, tree: &Path) -> bool {
    git_run(home, tree, &["status", "--porcelain"])
        .map(|s| s.trim().is_empty())
        .unwrap_or(false)
}

/// One cost reading: the signed free-space delta, and the extent accounting of
/// the tracked files of the source and every worktree that exists.
fn reading(vol: &IsolatedVolume, baseline: u64, tracked: &[PathBuf]) -> Value {
    let free = settled_free(vol);
    let cost = baseline as i64 - free as i64;
    let extents = cohort(tracked).map_or(Value::Null, |c| {
        json!({
            "distinct_bytes": c.distinct_bytes,
            "shared_bytes": c.shared_bytes,
            "private_bytes": c.private_bytes,
            "measured_files": c.measured_files,
            "unmeasurable_files": c.unmeasurable.len(),
        })
    });
    json!({"free": free, "cost_bytes": cost, "extents": extents})
}

fn repo_arm(
    spec: &RepoSpec,
    pair: usize,
    position: usize,
    arm_name: &str,
    n: usize,
    sizes: (u64, u64, u64),
    scratch_home: &Path,
) -> Value {
    let secrets: Vec<String> = [
        spec.path.to_string_lossy().into_owned(),
        spec.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    ]
    .to_vec();
    let base = json!({
        "line": 4,
        "label": spec.label,
        "class": spec.class,
        "pair": pair,
        "position_in_pair": position,
        "order": ArmOrder::for_pair(pair).label(),
        "arm": arm_name,
        "worktrees": n,
        "observer": "none",
    });
    let with = |extra: Value| -> Value {
        let mut v = base.clone();
        if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
            for (k, val) in e {
                o.insert(k.clone(), val.clone());
            }
        }
        v
    };
    let (files, tracked_bytes, git_bytes) = sizes;
    let vol_mib = volume_mib_for(git_bytes, tracked_bytes, files, n);
    let vol = match IsolatedVolume::create(vol_mib) {
        Ok(v) => v,
        Err(e) => return with(json!({"skipped": true, "error": scrub(&e.to_string(), &secrets)})),
    };
    let src = vol.mount_path().join("src");
    let t_clone = Instant::now();
    if let Err(e) = git_run(
        scratch_home,
        vol.mount_path(),
        &[
            "clone",
            "--local",
            "--no-hardlinks",
            "--quiet",
            &spec.path.to_string_lossy(),
            &src.to_string_lossy(),
        ],
    ) {
        return with(json!({"skipped": true, "stage": "clone",
                           "error": scrub(&e, &secrets)}));
    }
    let clone_ms = ms(t_clone.elapsed());
    let head = match git_run(scratch_home, &src, &["rev-parse", "HEAD"]) {
        Ok(h) => h.trim().to_string(),
        Err(e) => {
            return with(json!({"skipped": true, "stage": "head", "error": scrub(&e, &secrets)}))
        }
    };
    let tracked = tracked_files(scratch_home, &src).unwrap_or_default();
    let edit = pick_edit_file(&tracked);
    let src_tracked: Vec<PathBuf> = tracked.iter().map(|(p, _)| src.join(p)).collect();

    let arm = CloneArm::new();
    let load_before = load1();
    let baseline = settled_free(&vol);
    let sampler = Sampler::start(vol.mount_path().to_path_buf());
    let t_all = Instant::now();

    // Creation: n worktrees, one request each.
    let mut decisions: Vec<Value> = Vec::new();
    let mut made: Vec<PathBuf> = Vec::new();
    let t_create = Instant::now();
    for i in 0..n {
        let to = vol.mount_path().join("wt").join(format!("w{i}"));
        fs::create_dir_all(to.parent().expect("parent")).ok();
        let req = new_branch(&src, &head, to.clone(), &format!("g1-{arm_name}-{i}"));
        let (d, exists) = create_on(arm_name, &arm, &req);
        decisions.push(d);
        if exists {
            made.push(to);
        }
    }
    let create_ms = ms(t_create.elapsed());
    let mut all_tracked = src_tracked.clone();
    for w in &made {
        all_tracked.extend(tracked.iter().map(|(p, _)| w.join(p)));
    }
    let after_create = reading(&vol, baseline, &all_tracked);
    let clean_after_create = made
        .iter()
        .filter(|w| status_clean(scratch_home, w))
        .count();

    // S6-shaped workload without a build: one-byte edit, then restore.
    let mut edit_note = json!({"file_chosen": edit.is_some()});
    let (after_edit, after_revert, clean_after_revert);
    if let Some(rel) = &edit {
        let mut edit_errors = 0usize;
        for (i, w) in made.iter().enumerate() {
            let file = w.join(rel);
            let r = fs::read(&file).ok().and_then(|mut bytes| {
                let at = edit_offset(&bytes)?;
                bytes[at] = edit_byte(bytes[at]);
                if i % 2 == 0 {
                    // In place.
                    let f = fs::OpenOptions::new().write(true).open(&file).ok()?;
                    std::os::unix::fs::FileExt::write_at(&f, &bytes[at..=at], at as u64).ok()?;
                    f.sync_all().ok()?;
                } else {
                    // Atomic rename, as an editor saves.
                    let tmp = file.with_extension("g1save");
                    fs::write(&tmp, &bytes).ok()?;
                    fs::rename(&tmp, &file).ok()?;
                }
                Some(())
            });
            if r.is_none() {
                edit_errors += 1;
            }
        }
        edit_note["edit_errors"] = json!(edit_errors);
        after_edit = reading(&vol, baseline, &all_tracked);
        let mut revert_errors = 0usize;
        for w in &made {
            if git_run(scratch_home, w, &["checkout", "--", rel]).is_err() {
                revert_errors += 1;
            }
        }
        edit_note["revert_errors"] = json!(revert_errors);
        after_revert = reading(&vol, baseline, &all_tracked);
        clean_after_revert = made
            .iter()
            .filter(|w| status_clean(scratch_home, w))
            .count();
    } else {
        after_edit = Value::Null;
        after_revert = after_create.clone();
        clean_after_revert = clean_after_create;
    }
    let wall_s = t_all.elapsed().as_secs_f64();
    let samples = sampler.finish();
    let min_free = samples.iter().map(|s| s.1).min().unwrap_or(baseline);
    let peak = baseline as i64 - min_free as i64;
    let bh = byte_hours(&samples, baseline);

    let mut counts = serde_json::Map::new();
    for d in &decisions {
        let key = match d["reason"].as_str() {
            Some(r) => format!("{}:{r}", d["decided"].as_str().unwrap_or("?")),
            None => d["decided"].as_str().unwrap_or("?").to_string(),
        };
        let c = counts.get(&key).and_then(Value::as_u64).unwrap_or(0) + 1;
        counts.insert(key, json!(c));
    }
    let errors: Vec<Value> = decisions
        .iter()
        .filter_map(|d| d.get("error").cloned())
        .take(3)
        .collect();

    with(json!({
        "skipped": false,
        "tracked_files": files,
        "tracked_bytes": tracked_bytes,
        "git_store_bytes": git_bytes,
        "image_mib": vol_mib,
        "decisions": counts,
        "first_errors": errors,
        "created": made.len(),
        "status_clean_after_create": clean_after_create,
        "status_clean_after_revert": clean_after_revert,
        "after_create": after_create,
        "after_edit": after_edit,
        "after_revert": after_revert,
        "workload": edit_note,
        "peak_cost_bytes": peak,
        "byte_hours": (bh * 1000.0).round() / 1000.0,
        "samples": samples.len(),
        "wall_s": (wall_s * 10.0).round() / 10.0,
        "clone_of_original_ms": clone_ms,
        "create_total_ms": create_ms,
        "load1_before": load_before,
        "load1_after": load1(),
        "free_baseline": baseline,
    }))
}

#[test]
#[ignore = "measurement: reads the owner's repository map (outside Git); see the module comment"]
fn record_g1_line4() {
    let Some(dir) = out_dir() else {
        eprintln!("TREEPOOL_G1_OUT is not set: nothing to write");
        return;
    };
    let Some(map) = std::env::var_os("TREEPOOL_G1_REPOS") else {
        eprintln!("TREEPOOL_G1_REPOS is not set: nothing to measure");
        return;
    };
    let specs = read_map(Path::new(&map));
    let pairs = env_usize("TREEPOOL_G1_PAIRS", 5);
    let n = env_usize("TREEPOOL_G1_WORKTREES", 10);
    let only = std::env::var("TREEPOOL_G1_ONLY").ok();
    let home = std::env::temp_dir().join(format!("g1-home-{}", std::process::id()));
    fs::create_dir_all(&home).expect("scratch HOME");
    append_jsonl(
        &dir,
        "host.jsonl",
        &json!({"kind": "line4", "repos": specs.len(), "pairs": pairs, "worktrees": n,
                "host": host_record()}),
    );
    for spec in &specs {
        if only.as_deref().is_some_and(|o| o != spec.label) {
            continue;
        }
        let secrets = vec![
            spec.path.to_string_lossy().into_owned(),
            spec.path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        ];
        let sizes = match original_sizes(&home, &spec.path) {
            Ok(s) => s,
            Err(e) => {
                let rec = json!({"line": 4, "label": spec.label, "class": spec.class,
                                 "skipped": true, "stage": "sizes", "error": scrub(&e, &secrets)});
                eprintln!("line4 {} skipped at sizes", spec.label);
                append_jsonl(&dir, "line4.jsonl", &rec);
                continue;
            }
        };
        for pair in 0..pairs {
            let arms = match ArmOrder::for_pair(pair) {
                ArmOrder::OracleFirst => ["plain", "clone"],
                ArmOrder::SubjectFirst => ["clone", "plain"],
            };
            for (position, arm) in arms.iter().enumerate() {
                let rec = repo_arm(spec, pair, position, arm, n, sizes, &home);
                eprintln!(
                    "line4 {} pair={pair} arm={arm} skipped={} created={} create_cost={} revert_cost={} load1={:?}",
                    spec.label,
                    rec["skipped"],
                    rec["created"],
                    rec["after_create"]["cost_bytes"],
                    rec["after_revert"]["cost_bytes"],
                    rec["load1_before"]
                );
                append_jsonl(&dir, "line4.jsonl", &rec);
            }
        }
    }
    fs::remove_dir_all(&home).ok();
}
