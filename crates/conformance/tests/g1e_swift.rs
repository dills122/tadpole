//! Measurement S-1 of the build-output design note
//! (`docs/design/build-output-adapters.md`, sections 4.7 and 6.2), owner-approved
//! 2026-12-08: what does a Swift package's build output cost per worktree?
//!
//! The package is this repository's own `app/` (no external dependency). Five
//! worktrees are made on each arm (plain Git, Tadpole clone arm), `swift build`
//! (debug) is run in each, one source file is edited and the build run again.
//! Space is the free-space delta of a fresh isolated `hdiutil` APFS image per
//! arm per pair, read until two readings agree, with the extent accounting of
//! items 0.8 and E24. **No timing is claimed.**
//!
//! The method and most of the helpers are [`g1d_space.rs`]'s, copied and not
//! edited in place (blocks marked "verbatim" below are character-for-character
//! copies). What differs:
//!
//! * One fixed repository (this one, a pinned commit) instead of a private map.
//! * The sandbox also **denies reading** the owner's real caches
//!   (`~/.gradle`, `~/.m2`, `~/Library/Developer`, `~/.cache`, `~/.swiftpm`).
//! * Every command has a hard timeout and its process group is killed at the
//!   limit.
//! * SwiftPM runs with `--disable-sandbox` (it would otherwise start its own
//!   `sandbox-exec`, which cannot nest) and with its cache, configuration and
//!   security directories inside the image.
//! * Nothing is fetched: the package has no dependency, so no network is used
//!   at all and the sandbox denies it.
//!
//! The pre-registered line (`docs/gates/gate-1e-swift-jvm.md`, committed before
//! any run): advice is worth showing if private bytes per worktree exceed
//! 100 MiB; the headline is the clone arm's free-space delta from creation to
//! the end of edit and rebuild, divided by the worktree count, median of the
//! pairs.
//!
//! ```text
//! TREEPOOL_G1E_OUT=$PWD/docs/gates/data/g1e-swift-jvm/swift \
//! TREEPOOL_G1E_PRIVATE=/outside/git/private \
//!   cargo test --release -p treepool-conformance --test g1e_swift record_g1e_swift_preflight -- --ignored --nocapture --test-threads=1
//! ... record_g1e_swift   (3 pairs, one run)
//! ```

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use treepool_conformance::clone_arm::{AddResult, CloneArm};
use treepool_conformance::physical::{cohort, IsolatedVolume};
use treepool_conformance::runner::PlainGit;
use treepool_conformance::swarm::ArmOrder;
use treepool_core::backend::StorageBackend;
use treepool_core::clone::backend::CreateOptions;
use treepool_core::types::{CommitId, CreateOutcome, CreateRequest, RepoId, Target};

const MIB: u64 = 1024 * 1024;
/// The pre-registered S-1 line: advice is worth showing above this many bytes
/// of private build output per worktree.
const LINE_BYTES: u64 = 100 * MIB;
/// The commit the measurement is pinned to (origin/main when the line was
/// registered).
const PINNED_COMMIT: &str = "dd14ce1cb07be74910a14d09755853269ac7970e";
/// The directory of the Swift package inside the repository.
const PACKAGE_DIR: &str = "app";
/// Hard limit for one `swift build`.
const BUILD_TIMEOUT: Duration = Duration::from_secs(1500);

// ---------------------------------------------------------------------------
// Pure helpers (default tests)
// ---------------------------------------------------------------------------

/// The variant name of a payload-free reason, never a message.
fn reason_key(reason: impl std::fmt::Debug) -> String {
    format!("{reason:?}")
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect()
}

/// Which tracked file to edit in every worktree: the first by path with the
/// given prefix among build-input files (not a test, a mock, a type
/// declaration or a config), 200 B to 1 MiB. Deterministic, so both arms touch
/// the same file.
fn pick_build_input(files: &[(String, u64)], prefix: &str, exts: &[&str]) -> Option<String> {
    const SKIP: [&str; 7] = ["test", "spec", "mock", "fixture", "__", ".d.ts", ".config."];
    let mut best: Option<&String> = None;
    for (path, size) in files {
        let lower = path.to_ascii_lowercase();
        let ext = Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");
        let name = Path::new(path)
            .file_name()
            .and_then(|e| e.to_str())
            .unwrap_or("");
        if path.starts_with(prefix)
            && (200..=MIB).contains(size)
            && exts.contains(&ext)
            && !name.starts_with('.')
            && !SKIP.iter().any(|s| lower.contains(s))
            && best.is_none_or(|b| path < b)
        {
            best = Some(path);
        }
    }
    best.cloned()
}

/// Where a file counts in the breakdown of the bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Category {
    /// Tracked by Git (the same bytes on both arms, shared by clones).
    Tracked,
    /// Anything under a per-worktree dependency directory (untracked).
    Deps,
    /// Every other untracked file: build output, caches, generated files.
    Output,
}

impl Category {
    fn label(self) -> &'static str {
        match self {
            Self::Tracked => "tracked",
            Self::Deps => "deps",
            Self::Output => "output",
        }
    }
}

fn categorize(rel: &str, tracked: &HashSet<String>, dep_dirs: &[&str]) -> Category {
    if rel.split('/').any(|c| dep_dirs.contains(&c)) {
        Category::Deps
    } else if tracked.contains(rel) {
        Category::Tracked
    } else {
        Category::Output
    }
}

/// Image capacity (MiB): the copy, the source checkout, `n` worktrees with
/// their projected dependencies and build, the seed cache, `HOME`/`TMPDIR` and
/// headroom. The backing file is sparse, so over-sizing costs nothing until it
/// is written.
fn volume_mib_for(
    git_bytes: u64,
    tracked_bytes: u64,
    files: u64,
    n: usize,
    proj_mib: u64,
    seed_mib: u64,
) -> u64 {
    let tree = tracked_bytes + files * 4096;
    let tree_mib = tree.div_ceil(MIB);
    let git_mib = git_bytes.div_ceil(MIB);
    2048 + 3 * git_mib
        + tree_mib * (n as u64 + 3) * 2
        + (n as u64 + 1) * proj_mib * 2
        + 3 * seed_mib
}

/// Median of a non-empty list (mean of the middle two for an even count).
fn median(v: &[f64]) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    let m = s.len() / 2;
    Some(if s.len() % 2 == 1 {
        s[m]
    } else {
        (s[m - 1] + s[m]) / 2.0
    })
}

/// Private bytes per worktree: the free-space delta from just after creation
/// to the end of the workload, divided by the worktree count. Signed, because
/// a free-space reading can rise.
fn private_per_worktree(created_cost: i64, finished_cost: i64, n: usize) -> Option<i64> {
    (n > 0).then(|| (finished_cost - created_cost) / n as i64)
}

/// The fixed S-1 line: strictly more than 100 MiB per worktree.
fn advice_worth_showing(bytes_per_worktree: f64) -> bool {
    bytes_per_worktree > LINE_BYTES as f64
}

/// Allocated bytes and count of every directory named `DerivedData` under
/// `root` (a `.git` directory is not entered).
fn derived_data_under(root: &Path) -> (u64, usize) {
    let (mut bytes, mut dirs) = (0u64, 0usize);
    let mut stack = vec![root.to_path_buf()];
    while let Some(p) = stack.pop() {
        let Ok(rd) = fs::read_dir(&p) else { continue };
        for e in rd.flatten() {
            let Ok(t) = e.file_type() else { continue };
            if !t.is_dir() {
                continue;
            }
            let name = e.file_name();
            if name == ".git" {
                continue;
            }
            if name == "DerivedData" {
                bytes += alloc_of(&e.path(), false).0;
                dirs += 1;
            } else {
                stack.push(e.path());
            }
        }
    }
    (bytes, dirs)
}

/// The programs a command may run: the Swift driver, nothing else.
fn allowed_program(argv0: &str) -> bool {
    Path::new(argv0).file_name().and_then(|n| n.to_str()) == Some("swift")
}

/// The per-process sandbox profile. Every command of a measured run uses it:
///
/// * no outbound network except loopback (the package has no dependency, so no
///   command needs the network);
/// * no file write anywhere except under `write_root` (the image), `/dev` and
///   the per-user temporary folders that Apple's tools use regardless of
///   `TMPDIR`;
/// * **no file read** of the owner's real package and toolchain caches.
///
/// No privilege and no system setting are involved.
fn sandbox_profile(write_root: &Path, owner_home: &Path) -> String {
    let mut p = String::from("(version 1)(allow default)");
    p.push_str("(deny network-outbound (remote ip))");
    p.push_str("(allow network-outbound (remote ip \"localhost:*\"))");
    p.push_str("(deny file-write*)");
    p.push_str(&format!(
        "(allow file-write* (subpath \"{}\") (subpath \"/dev\") (subpath \"/private/var/folders\"))",
        write_root.display()
    ));
    for d in [".gradle", ".m2", "Library/Developer", ".cache", ".swiftpm"] {
        p.push_str(&format!(
            "(deny file-read* (subpath \"{}\"))",
            owner_home.join(d).display()
        ));
    }
    p
}

/// What a command may see.
#[derive(Clone)]
struct Ctx {
    home: PathBuf,
    tmp: PathBuf,
    /// Package, configuration, security and module caches: `<image>/cache`.
    cache: PathBuf,
    /// The only place writes are allowed: the image.
    mount: PathBuf,
    /// The owner's real home (read-denied to every command).
    owner_home: PathBuf,
    /// `xcode-select -p`, set explicitly so the driver needs no lookup.
    developer_dir: String,
    /// Command output goes here (outside Git, deleted by the operator).
    private: PathBuf,
}

fn tool_env(ctx: &Ctx) -> Vec<(String, String)> {
    let cache = |sub: &str| ctx.cache.join(sub).to_string_lossy().into_owned();
    vec![
        ("PATH".into(), "/usr/bin:/bin:/usr/sbin:/sbin".into()),
        ("HOME".into(), ctx.home.to_string_lossy().into_owned()),
        ("TMPDIR".into(), ctx.tmp.to_string_lossy().into_owned()),
        ("LANG".into(), "en_US.UTF-8".into()),
        ("CI".into(), "1".into()),
        ("NO_COLOR".into(), "1".into()),
        ("DEVELOPER_DIR".into(), ctx.developer_dir.clone()),
        ("CLANG_MODULE_CACHE_PATH".into(), cache("clang-modules")),
        ("XDG_CACHE_HOME".into(), cache("xdg")),
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
    ]
}

/// The one build command: debug is SwiftPM's default configuration.
fn build_command(cache: &Path) -> Vec<String> {
    let c = |sub: &str| cache.join(sub).to_string_lossy().into_owned();
    vec![
        "/usr/bin/swift".into(),
        "build".into(),
        "--configuration".into(),
        "debug".into(),
        "--disable-sandbox".into(),
        "--cache-path".into(),
        c("swiftpm-cache"),
        "--config-path".into(),
        c("swiftpm-config"),
        "--security-path".into(),
        c("swiftpm-security"),
    ]
}

// ---------------------------------------------------------------------------
// Default tests of the pure helpers
// ---------------------------------------------------------------------------

#[test]
fn the_median_of_one_two_and_three_values() {
    assert_eq!(median(&[]), None);
    assert_eq!(median(&[5.0]), Some(5.0));
    assert_eq!(median(&[1.0, 3.0]), Some(2.0));
    assert_eq!(median(&[9.0, 1.0, 4.0]), Some(4.0));
}

#[test]
fn private_bytes_are_the_growth_after_creation_per_worktree() {
    assert_eq!(
        private_per_worktree(10 * MIB as i64, 510 * MIB as i64, 5),
        Some(100 * MIB as i64)
    );
    assert_eq!(private_per_worktree(10, 10, 0), None);
    assert_eq!(private_per_worktree(100, 40, 2), Some(-30));
}

#[test]
fn the_line_is_strictly_more_than_100_mib_per_worktree() {
    assert!(!advice_worth_showing(100.0 * MIB as f64));
    assert!(advice_worth_showing(100.0 * MIB as f64 + 1.0));
    assert!(!advice_worth_showing(-5.0));
}

#[test]
fn a_reason_is_stored_as_its_variant_name_only() {
    #[derive(Debug)]
    #[allow(dead_code)]
    enum R {
        HooksPath { path: String },
    }
    assert_eq!(
        reason_key(R::HooksPath {
            path: "/private/x".into()
        }),
        "HooksPath"
    );
}

#[test]
fn only_the_swift_driver_may_run() {
    assert!(allowed_program("swift"));
    assert!(allowed_program("/usr/bin/swift"));
    for bad in [
        "sh",
        "bash",
        "curl",
        "sudo",
        "xcodebuild",
        "git",
        "rm",
        "swift-build",
        "",
    ] {
        assert!(!allowed_program(bad), "{bad}");
    }
}

#[test]
fn the_sandbox_denies_writes_outside_the_image_and_reads_of_the_owners_caches() {
    let p = sandbox_profile(Path::new("/Volumes/img"), Path::new("/Users/someone"));
    assert!(p.contains("(deny network-outbound (remote ip))"));
    assert!(p.contains("(deny file-write*)"));
    assert!(p.contains("(subpath \"/Volumes/img\")"));
    assert!(p.find("(deny file-write*)") < p.find("(allow file-write*"));
    for d in [
        "/Users/someone/.gradle",
        "/Users/someone/.m2",
        "/Users/someone/Library/Developer",
        "/Users/someone/.cache",
        "/Users/someone/.swiftpm",
    ] {
        assert!(
            p.contains(&format!("(deny file-read* (subpath \"{d}\"))")),
            "{d}"
        );
    }
    // No write is allowed anywhere under the home directory.
    assert!(!p.contains("allow file-write* (subpath \"/Users"));
}

#[test]
fn every_path_a_command_may_use_is_inside_the_image() {
    let mnt = Path::new("/Volumes/img");
    let ctx = Ctx {
        home: mnt.join("home"),
        tmp: mnt.join("tmp"),
        cache: mnt.join("cache"),
        mount: mnt.to_path_buf(),
        owner_home: PathBuf::from("/Users/someone"),
        developer_dir: "/Applications/Xcode.app/Contents/Developer".into(),
        private: PathBuf::from("/p"),
    };
    let env: HashMap<String, String> = tool_env(&ctx).into_iter().collect();
    for k in [
        "HOME",
        "TMPDIR",
        "CLANG_MODULE_CACHE_PATH",
        "XDG_CACHE_HOME",
    ] {
        assert!(env[k].starts_with("/Volumes/img/"), "{k}");
    }
    assert!(!env.contains_key("GITHUB_TOKEN"));
    let cmd = build_command(&ctx.cache);
    assert!(allowed_program(&cmd[0]));
    assert!(cmd.contains(&"--disable-sandbox".to_string()));
    for flag in ["--cache-path", "--config-path", "--security-path"] {
        let i = cmd.iter().position(|a| a == flag).expect(flag);
        assert!(cmd[i + 1].starts_with("/Volumes/img/cache/"), "{flag}");
    }
    assert!(cmd.contains(&"debug".to_string()));
}

#[test]
fn the_edit_file_is_the_first_swift_build_input_under_the_prefix() {
    let files = vec![
        ("app/Sources/Z/a.swift".to_string(), 5000),
        ("app/Tests/AppTests/a_test.swift".to_string(), 5000),
        ("app/Sources/Client/Tiny.swift".to_string(), 10),
        ("app/Sources/Client/notes.md".to_string(), 5000),
        ("app/Sources/Client/Models.swift".to_string(), 5000),
        ("app/Sources/Client/Api.swift".to_string(), 5000),
    ];
    assert_eq!(
        pick_build_input(&files, "app/Sources/", &["swift"]).as_deref(),
        Some("app/Sources/Client/Api.swift")
    );
    assert_eq!(pick_build_input(&files, "nowhere/", &["swift"]), None);
}

#[test]
fn bytes_are_split_into_tracked_and_untracked_output() {
    let tracked: HashSet<String> = ["app/Package.swift"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(
        categorize("app/Package.swift", &tracked, &[]),
        Category::Tracked
    );
    assert_eq!(
        categorize("app/.build/debug/x.o", &tracked, &[]),
        Category::Output
    );
}

#[test]
fn derived_data_folders_are_found_wherever_they_are() {
    let dir = std::env::temp_dir().join(format!("g1e-dd-{}", std::process::id()));
    let dd = dir.join("home/Library/Developer/Xcode/DerivedData/App-abc");
    fs::create_dir_all(&dd).unwrap();
    fs::write(dd.join("f"), vec![7u8; 8192]).unwrap();
    fs::create_dir_all(dir.join("wt/app/.build")).unwrap();
    fs::write(dir.join("wt/app/.build/x"), vec![1u8; 100_000]).unwrap();
    let (bytes, dirs) = derived_data_under(&dir);
    let none = derived_data_under(&dir.join("wt"));
    fs::remove_dir_all(&dir).ok();
    assert_eq!(dirs, 1);
    assert!(bytes >= 8192);
    assert_eq!(none, (0, 0), "a `.build` directory is not DerivedData");
}

#[test]
fn the_volume_is_large_enough_for_the_copy_and_every_worktree() {
    let mib = volume_mib_for(50 * MIB, 20 * MIB, 1500, 5, 600, 0);
    assert!(mib >= 2048 + 150 + 8 * 13 + 6 * 1200, "{mib}");
}

// ---------------------------------------------------------------------------
// Environment
// ---------------------------------------------------------------------------

fn out_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("TREEPOOL_G1E_OUT")?);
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

/// `TREEPOOL_G1E_ARMS=pair:arm,pair:arm` limits a run to those arm runs (used
/// only to complete arm runs that could not start; unset runs every arm).
fn arm_wanted(pair: usize, arm: &str) -> bool {
    std::env::var("TREEPOOL_G1E_ARMS")
        .ok()
        .is_none_or(|o| o.split(',').any(|x| x == format!("{pair}:{arm}")))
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

/// Free bytes of the volume that holds `path` (the host's temp volume, for the
/// "3x the projected plain total" check before an image is made).
fn host_free(path: &Path) -> Option<u64> {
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
    Some(u64::from(s.f_bavail) * s.f_frsize)
}

fn host_record() -> Value {
    let tool = |program: &str, args: &[&str]| {
        Command::new(program)
            .args(args)
            .env_clear()
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    };
    json!({
        "cpu": tool("/usr/sbin/sysctl", &["-n", "machdep.cpu.brand_string"]),
        "macos": tool("/usr/bin/sw_vers", &["-productVersion"]),
        "git": tool("/usr/bin/git", &["--version"]),
        "swift": tool("/usr/bin/swift", &["--version"]).lines().next().unwrap_or("").to_string(),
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
        .env("GIT_AUTHOR_NAME", "Treepool G1d")
        .env("GIT_AUTHOR_EMAIL", "g1d@example.invalid")
        .env("GIT_COMMITTER_NAME", "Treepool G1d")
        .env("GIT_COMMITTER_EMAIL", "g1d@example.invalid")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        // Only the subcommand and the status: stderr may carry a path.
        Err(format!(
            "git {} failed ({})",
            args.first().copied().unwrap_or(""),
            out.status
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

/// One creation on an arm; whether a worktree exists afterwards. The clone arm
/// falls back to plain Git on a delegation, as a launcher would.
fn create_on(arm_name: &str, clone: &CloneArm, req: &CreateRequest) -> (Value, bool) {
    if arm_name == "plain" {
        return match PlainGit.create_view(req) {
            Ok(CreateOutcome::Created(_)) => (json!({"decided": "created"}), true),
            Ok(CreateOutcome::Delegate(r)) => (
                json!({"decided": "plain-delegated", "reason": reason_key(r)}),
                false,
            ),
            Err(_) => (json!({"decided": "failed"}), false),
        };
    }
    match clone.add(req, &CreateOptions::default()) {
        AddResult::Created(_) => (json!({"decided": "created"}), true),
        AddResult::Delegated(reason) => match PlainGit.create_view(req) {
            Ok(CreateOutcome::Created(_)) => (
                json!({"decided": "delegated", "reason": reason_key(reason)}),
                true,
            ),
            _ => (
                json!({"decided": "delegated-then-failed", "reason": reason_key(reason)}),
                false,
            ),
        },
        AddResult::Refused(_) => (json!({"decided": "refused"}), false),
    }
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

/// Whether the tracked files of a worktree equal the commit (the build left no
/// tracked file changed, apart from the edit while it is applied).
fn tracked_unchanged(home: &Path, tree: &Path) -> bool {
    git_run(home, tree, &["diff", "--quiet"]).is_ok()
}

// ---------------------------------------------------------------------------
// Running builds
// ---------------------------------------------------------------------------

/// One command under the sandbox with a hard timeout. The exit code (`-1` if
/// it could not start, `-3` if the limit was reached and its process group was
/// killed) and the wall-clock seconds. Output goes to a private file.
fn run_cmd(ctx: &Ctx, argv: &[String], cwd: &Path, log: &str, limit: Duration) -> (i32, f64) {
    if argv.is_empty() || !allowed_program(&argv[0]) {
        return (-1, 0.0);
    }
    let Ok(out) = fs::File::create(ctx.private.join(log)) else {
        return (-1, 0.0);
    };
    let Ok(err) = out.try_clone() else {
        return (-1, 0.0);
    };
    let profile = sandbox_profile(&ctx.mount, &ctx.owner_home);
    let mut cmd = Command::new("/usr/bin/sandbox-exec");
    cmd.args(["-p", &profile]).args(argv);
    cmd.current_dir(cwd)
        .env_clear()
        .envs(tool_env(ctx))
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .process_group(0);
    let t = Instant::now();
    let Ok(mut child) = cmd.spawn() else {
        return (-1, 0.0);
    };
    let pgid = child.id() as i32;
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return (s.code().unwrap_or(-1), t.elapsed().as_secs_f64()),
            Ok(None) if t.elapsed() >= limit => {
                // SAFETY: a plain kill(2) of the child's own process group.
                unsafe { libc::kill(-pgid, libc::SIGKILL) };
                child.wait().ok();
                return (-3, t.elapsed().as_secs_f64());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(250)),
            Err(_) => return (-1, t.elapsed().as_secs_f64()),
        }
    }
}

/// Runs the build once per package directory, `width` at a time; the exit
/// codes in order.
fn run_all(ctx: &Ctx, pkgs: &[PathBuf], width: usize, tag: &str) -> Vec<i32> {
    let next = AtomicUsize::new(0);
    let codes: Mutex<Vec<i32>> = Mutex::new(vec![-2; pkgs.len()]);
    let cmd = build_command(&ctx.cache);
    std::thread::scope(|s| {
        for _ in 0..width.max(1) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= pkgs.len() {
                    break;
                }
                let (code, _) = run_cmd(
                    ctx,
                    &cmd,
                    &pkgs[i],
                    &format!("{tag}-{i}.log"),
                    BUILD_TIMEOUT,
                );
                codes.lock().expect("codes")[i] = code;
            });
        }
    });
    codes.into_inner().expect("codes")
}

// ---------------------------------------------------------------------------
// Measuring bytes
// ---------------------------------------------------------------------------

/// Allocated bytes (`st_blocks * 512`), logical bytes and file count of
/// everything under `root` (hard links once, symlinks not followed). `skip_git`
/// leaves out a top-level `.git`.
fn alloc_of(root: &Path, skip_git: bool) -> (u64, u64, u64) {
    let (mut alloc, mut logical, mut files) = (0u64, 0u64, 0u64);
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(p) = stack.pop() {
        let Ok(m) = fs::symlink_metadata(&p) else {
            continue;
        };
        if m.is_dir() {
            if let Ok(rd) = fs::read_dir(&p) {
                for e in rd.flatten() {
                    if skip_git && p == root && e.file_name() == ".git" {
                        continue;
                    }
                    stack.push(e.path());
                }
            }
        } else if m.is_file() && seen.insert((m.dev(), m.ino())) {
            alloc += m.blocks() * 512;
            logical += m.len();
            files += 1;
        }
    }
    (alloc, logical, files)
}

/// Every regular file of a worktree by category (the `.git` entry is left out).
fn walk_categories(
    wt: &Path,
    tracked: &HashSet<String>,
    dep_dirs: &[&str],
) -> HashMap<&'static str, Vec<PathBuf>> {
    let mut by: HashMap<&'static str, Vec<PathBuf>> = HashMap::new();
    let mut stack = vec![wt.to_path_buf()];
    while let Some(p) = stack.pop() {
        let Ok(m) = fs::symlink_metadata(&p) else {
            continue;
        };
        if m.is_dir() {
            if let Ok(rd) = fs::read_dir(&p) {
                for e in rd.flatten() {
                    if p == wt && e.file_name() == ".git" {
                        continue;
                    }
                    stack.push(e.path());
                }
            }
        } else if m.is_file() {
            let rel = p
                .strip_prefix(wt)
                .map(|r| r.to_string_lossy().into_owned())
                .unwrap_or_default();
            by.entry(categorize(&rel, tracked, dep_dirs).label())
                .or_default()
                .push(p);
        }
    }
    by
}

fn extent_json(files: &[PathBuf]) -> Value {
    match cohort(files) {
        Ok(c) => json!({
            "distinct_bytes": c.distinct_bytes,
            "shared_bytes": c.shared_bytes,
            "private_bytes": c.private_bytes,
            "measured_files": c.measured_files,
            "unmeasurable_files": c.unmeasurable.len(),
        }),
        Err(_) => Value::Null,
    }
}

/// The breakdown at one moment: allocated bytes per category summed over the
/// worktrees, the main repository's `.git`, the shared package caches and the
/// image-resident scratch (`HOME`, `TMPDIR`). With `with_extents`, also the
/// physical extent accounting per category over the source checkout and all
/// worktrees.
#[allow(clippy::too_many_arguments)]
fn breakdown(
    src: &Path,
    src_tracked: &[PathBuf],
    wts: &[PathBuf],
    tracked_rel: &HashSet<String>,
    dep_dirs: &[&str],
    cache: &Path,
    scratch: &[&Path],
    with_extents: bool,
) -> Value {
    let mut per_cat: HashMap<&'static str, (u64, u64, u64)> = HashMap::new();
    let mut lists: HashMap<&'static str, Vec<PathBuf>> = HashMap::new();
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    for wt in wts {
        let by = walk_categories(wt, tracked_rel, dep_dirs);
        for (cat, files) in by {
            let e = per_cat.entry(cat).or_default();
            for f in &files {
                if let Ok(m) = fs::symlink_metadata(f) {
                    if seen.insert((m.dev(), m.ino())) {
                        e.0 += m.blocks() * 512;
                        e.1 += m.len();
                        e.2 += 1;
                    }
                }
            }
            if with_extents {
                lists.entry(cat).or_default().extend(files);
            }
        }
    }
    let cat_json = |cat: &str| {
        let (a, l, f) = per_cat.get(cat).copied().unwrap_or_default();
        json!({"alloc_bytes": a, "logical_bytes": l, "files": f})
    };
    let git_alloc = alloc_of(&src.join(".git"), false).0;
    let wt_git_files: u64 = wts
        .iter()
        .map(|w| fs::symlink_metadata(w.join(".git")).map_or(0, |m| m.blocks() * 512))
        .sum();
    let scratch_alloc: u64 = scratch.iter().map(|p| alloc_of(p, false).0).sum();
    let mut out = json!({
        "tracked": cat_json("tracked"),
        "deps": cat_json("deps"),
        "output": cat_json("output"),
        "git_dir_alloc_bytes": git_alloc + wt_git_files,
        "scratch_alloc_bytes": scratch_alloc,
        "shared_cache_alloc_bytes": alloc_of(cache, false).0,
    });
    if with_extents {
        let mut tr = src_tracked.to_vec();
        tr.extend(lists.get("tracked").cloned().unwrap_or_default());
        out["extents"] = json!({
            "tracked": extent_json(&tr),
            "deps": extent_json(lists.get("deps").map_or(&[][..], Vec::as_slice)),
            "output": extent_json(lists.get("output").map_or(&[][..], Vec::as_slice)),
        });
    }
    out
}

/// One cost reading: the signed free-space delta from the baseline.
fn free_reading(vol: &IsolatedVolume, baseline: u64) -> Value {
    let free = settled_free(vol);
    json!({"free": free, "cost_bytes": baseline as i64 - free as i64})
}

/// Appends one newline to `file`: even worktrees in place, odd ones by atomic
/// rename, as an editor saves.
fn edit_file(file: &Path, odd: bool) -> bool {
    let go = || -> Option<()> {
        if odd {
            let mut bytes = fs::read(file).ok()?;
            bytes.push(b'\n');
            let tmp = file.with_extension("g1dsave");
            fs::write(&tmp, &bytes).ok()?;
            fs::rename(&tmp, file).ok()?;
        } else {
            let mut f = fs::OpenOptions::new().append(true).open(file).ok()?;
            f.write_all(b"\n").ok()?;
            f.sync_all().ok()?;
        }
        Some(())
    };
    go().is_some()
}

/// The Swift-specific bytes at one moment: the `.build` directory of every
/// worktree (allocated and logical bytes, files, the largest one), any
/// `DerivedData` folder in the image, and whether `swift build` created the
/// throwaway home's Xcode DerivedData folder.
fn swift_bytes(wts: &[PathBuf], mount: &Path, home: &Path) -> Value {
    let per: Vec<(u64, u64, u64)> = wts
        .iter()
        .map(|w| alloc_of(&w.join(PACKAGE_DIR).join(".build"), false))
        .collect();
    let (dd_bytes, dd_dirs) = derived_data_under(mount);
    json!({
        "build_dir_alloc_bytes": per.iter().map(|p| p.0).sum::<u64>(),
        "build_dir_logical_bytes": per.iter().map(|p| p.1).sum::<u64>(),
        "build_dir_files": per.iter().map(|p| p.2).sum::<u64>(),
        "build_dir_alloc_each": per.iter().map(|p| p.0).collect::<Vec<_>>(),
        "derived_data_bytes": dd_bytes,
        "derived_data_dirs": dd_dirs,
        "home_xcode_derived_data_exists":
            home.join("Library/Developer/Xcode/DerivedData").exists(),
    })
}

// ---------------------------------------------------------------------------
// One arm run
// ---------------------------------------------------------------------------

struct Run<'a> {
    repo: &'a Path,
    commit: &'a str,
    pair: usize,
    position: usize,
    arm: &'a str,
    sizes: (u64, u64, u64),
    scratch_home: &'a Path,
    private: &'a Path,
    owner_home: &'a Path,
    developer_dir: &'a str,
    n: usize,
    preflight: bool,
    width: usize,
}

fn repo_arm(r: &Run) -> Value {
    let n = r.n;
    let base = json!({
        "measurement": "S-1",
        "label": "this-repo/app",
        "class": "Swift package, no external dependency, debug build",
        "commit": r.commit,
        "pair": r.pair,
        "position_in_pair": r.position,
        "order": ArmOrder::for_pair(r.pair).label(),
        "arm": r.arm,
        "worktrees": n,
        "preflight": r.preflight,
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
    let (files, tracked_bytes, git_bytes) = r.sizes;
    // Debug build output of this package is projected at 600 MiB per worktree
    // for sizing only (the backing file is sparse).
    let proj_mib = 600u64;
    let vol_mib = volume_mib_for(git_bytes, tracked_bytes, files, n, proj_mib, 0);
    if let Some(free) = host_free(&std::env::temp_dir()) {
        let projected = (tracked_bytes + proj_mib * MIB) * (n as u64 + 1) + 3 * git_bytes;
        if free < 3 * projected {
            return with(json!({"skipped": true, "stage": "host-free-space",
                               "host_free": free, "projected_plain": projected}));
        }
    }
    let vol = match IsolatedVolume::create(vol_mib) {
        Ok(v) => v,
        Err(_) => return with(json!({"skipped": true, "stage": "image"})),
    };
    let mnt = vol.mount_path().to_path_buf();
    let ctx = Ctx {
        home: mnt.join("home"),
        tmp: mnt.join("tmp"),
        cache: mnt.join("cache"),
        mount: mnt.clone(),
        owner_home: r.owner_home.to_path_buf(),
        developer_dir: r.developer_dir.to_string(),
        private: r.private.to_path_buf(),
    };
    for d in [&ctx.home, &ctx.tmp, &ctx.cache] {
        fs::create_dir_all(d).ok();
    }
    let src = mnt.join("src");
    let t_clone = Instant::now();
    if git_run(
        r.scratch_home,
        &mnt,
        &[
            "clone",
            "--local",
            "--no-hardlinks",
            "--quiet",
            &r.repo.to_string_lossy(),
            &src.to_string_lossy(),
        ],
    )
    .is_err()
        || git_run(
            r.scratch_home,
            &src,
            &["checkout", "--quiet", "--detach", r.commit],
        )
        .is_err()
    {
        return with(json!({"skipped": true, "stage": "clone"}));
    }
    let clone_ms = ms(t_clone.elapsed());
    let Ok(head) =
        git_run(r.scratch_home, &src, &["rev-parse", "HEAD"]).map(|h| h.trim().to_string())
    else {
        return with(json!({"skipped": true, "stage": "head"}));
    };
    let tracked = tracked_files(r.scratch_home, &src).unwrap_or_default();
    let tracked_rel: HashSet<String> = tracked.iter().map(|(p, _)| p.clone()).collect();
    let edit = pick_build_input(&tracked, "app/Sources/", &["swift"]);
    let src_tracked: Vec<PathBuf> = tracked.iter().map(|(p, _)| src.join(p)).collect();
    let tracked_now_bytes: u64 = tracked.iter().map(|(_, s)| *s).sum();

    let arm = CloneArm::new();
    let load_before = load1();
    let baseline = settled_free(&vol);
    let git_at_baseline = alloc_of(&src.join(".git"), false).0;
    let scratch_at_baseline = alloc_of(&ctx.home, false).0 + alloc_of(&ctx.tmp, false).0;
    let cache_at_baseline = alloc_of(&ctx.cache, false).0;
    let t_all = Instant::now();
    let scratch = [ctx.home.as_path(), ctx.tmp.as_path()];
    let detail = |wts: &[PathBuf], ext: bool| {
        breakdown(
            &src,
            &src_tracked,
            wts,
            &tracked_rel,
            &[],
            &ctx.cache,
            &scratch,
            ext,
        )
    };

    // 1. Creation: n worktrees, one request each.
    let mut decisions: Vec<Value> = Vec::new();
    let mut made: Vec<PathBuf> = Vec::new();
    for i in 0..n {
        let to = mnt.join("wt").join(format!("w{i}"));
        fs::create_dir_all(to.parent().expect("parent")).ok();
        let req = new_branch(&src, &head, to.clone(), &format!("g1e-{}-{i}", r.arm));
        let (d, exists) = create_on(r.arm, &arm, &req);
        decisions.push(d);
        if exists {
            made.push(to);
        }
    }
    let created = free_reading(&vol, baseline);
    let created_detail = detail(&made, true);
    let pkgs: Vec<PathBuf> = made.iter().map(|w| w.join(PACKAGE_DIR)).collect();

    // 2. `swift build` (debug) in every worktree.
    let build_codes = run_all(&ctx, &pkgs, r.width, "build");
    let build_failed = build_codes.iter().filter(|c| **c != 0).count();
    let built = free_reading(&vol, baseline);
    let built_detail = detail(&made, false);
    let built_swift = swift_bytes(&made, &mnt, &ctx.home);

    // 3. Edit one build input in every worktree and build again; then revert
    //    the edit with Git (no rebuild) and check the tracked diff is empty.
    let mut edit_errors = 0usize;
    let mut rebuild_codes = vec![];
    let (edited, edited_detail, edited_swift);
    let mut diff_clean_after_revert = 0usize;
    if let (Some(rel), 0) = (&edit, build_failed) {
        for (i, w) in made.iter().enumerate() {
            if !edit_file(&w.join(rel), i % 2 == 1) {
                edit_errors += 1;
            }
        }
        rebuild_codes = run_all(&ctx, &pkgs, r.width, "rebuild");
        edited = free_reading(&vol, baseline);
        edited_detail = detail(&made, true);
        edited_swift = swift_bytes(&made, &mnt, &ctx.home);
        for w in &made {
            if git_run(r.scratch_home, w, &["checkout", "--", rel]).is_err() {
                edit_errors += 1;
            }
        }
        diff_clean_after_revert = made
            .iter()
            .filter(|w| tracked_unchanged(r.scratch_home, w))
            .count();
    } else {
        edited = Value::Null;
        edited_detail = Value::Null;
        edited_swift = Value::Null;
    }
    let rebuild_failed = rebuild_codes.iter().filter(|c| **c != 0).count();
    let wall_s = t_all.elapsed().as_secs_f64();
    let git_end = alloc_of(&src.join(".git"), false).0;
    let cache_end = alloc_of(&ctx.cache, false).0;

    let mut counts = serde_json::Map::new();
    for d in &decisions {
        let key = match d["reason"].as_str() {
            Some(rs) => format!("{}:{rs}", d["decided"].as_str().unwrap_or("?")),
            None => d["decided"].as_str().unwrap_or("?").to_string(),
        };
        let c = counts.get(&key).and_then(Value::as_u64).unwrap_or(0) + 1;
        counts.insert(key, json!(c));
    }
    let valid = made.len() == n
        && build_failed == 0
        && rebuild_failed == 0
        && edit_errors == 0
        && edit.is_some()
        && diff_clean_after_revert == n;
    let private_each = match (
        created["cost_bytes"].as_i64(),
        edited["cost_bytes"].as_i64(),
    ) {
        (Some(c), Some(e)) => private_per_worktree(c, e, made.len()),
        _ => None,
    };

    with(json!({
        "skipped": false,
        "valid": valid,
        "tracked_files": files,
        "tracked_bytes_at_commit": tracked_now_bytes,
        "git_store_bytes": git_bytes,
        "image_mib": vol_mib,
        "decisions": counts,
        "created_worktrees": made.len(),
        "network_used": false,
        "failed": {"build": build_failed, "rebuild": rebuild_failed, "edit": edit_errors},
        "exit_codes": {"build": build_codes, "rebuild": rebuild_codes},
        "edit_file_chosen": edit.is_some(),
        "diff_clean_after_revert": diff_clean_after_revert,
        "free_baseline": baseline,
        "private_bytes_per_worktree": private_each,
        "git_dir_alloc_at_baseline": git_at_baseline,
        "git_dir_alloc_at_end": git_end,
        "scratch_alloc_at_baseline": scratch_at_baseline,
        "shared_cache_alloc_at_baseline": cache_at_baseline,
        "shared_cache_alloc_at_end": cache_end,
        "stages": {"created": created, "built": built, "edited": edited},
        "detail": {"created": created_detail, "built": built_detail, "edited": edited_detail},
        "swift": {"built": built_swift, "edited": edited_swift},
        "clone_of_original_ms": clone_ms,
        "wall_s_noisy_unclaimed": (wall_s * 10.0).round() / 10.0,
        "load1_before": load_before,
        "load1_after": load1(),
        "width": r.width,
    }))
}

// ---------------------------------------------------------------------------
// Setup, preflight, measurement
// ---------------------------------------------------------------------------

struct Setup {
    repo: PathBuf,
    commit: String,
    private: PathBuf,
    home: PathBuf,
    owner_home: PathBuf,
    developer_dir: String,
}

fn setup() -> Setup {
    let private =
        PathBuf::from(std::env::var_os("TREEPOOL_G1E_PRIVATE").expect("TREEPOOL_G1E_PRIVATE"));
    fs::create_dir_all(&private).expect("private dir");
    let home = std::env::temp_dir().join(format!("g1e-home-{}", std::process::id()));
    fs::create_dir_all(&home).expect("scratch HOME");
    let repo = std::env::var_os("TREEPOOL_G1E_REPO")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."));
    let developer_dir = Command::new("/usr/bin/xcode-select")
        .arg("-p")
        .env_clear()
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .expect("xcode-select -p");
    Setup {
        repo,
        commit: std::env::var("TREEPOOL_G1E_COMMIT").unwrap_or_else(|_| PINNED_COMMIT.to_string()),
        private,
        home,
        owner_home: PathBuf::from(std::env::var_os("HOME").expect("HOME")),
        developer_dir,
    }
}

/// Preflight: the plain arm, two worktrees; checks that the workload runs at
/// all in the sandbox. Writes a record only if `TREEPOOL_G1E_OUT` is set.
#[test]
#[ignore = "measurement: builds in disposable images under a sandbox; see the module comment"]
fn record_g1e_swift_preflight() {
    let s = setup();
    let sizes = original_sizes(&s.home, &s.repo).expect("sizes");
    let rec = repo_arm(&Run {
        repo: &s.repo,
        commit: &s.commit,
        pair: 0,
        position: 0,
        arm: "plain",
        sizes,
        scratch_home: &s.home,
        private: &s.private,
        owner_home: &s.owner_home,
        developer_dir: &s.developer_dir,
        n: env_usize("TREEPOOL_G1E_PREFLIGHT_N", 2),
        preflight: true,
        width: 1,
    });
    eprintln!(
        "preflight skipped={} valid={} failed={} private_per_wt={}",
        rec["skipped"], rec["valid"], rec["failed"], rec["private_bytes_per_worktree"]
    );
    if let Some(out) = out_dir() {
        append_jsonl(&out, "preflight.jsonl", &rec);
    }
    fs::remove_dir_all(&s.home).ok();
}

#[test]
#[ignore = "measurement: builds in disposable images under a sandbox; see the module comment"]
fn record_g1e_swift() {
    let Some(dir) = out_dir() else {
        eprintln!("TREEPOOL_G1E_OUT is not set: nothing to write");
        return;
    };
    let s = setup();
    let pairs = env_usize("TREEPOOL_G1E_PAIRS", 3);
    let width = env_usize("TREEPOOL_G1E_WIDTH", 3);
    let n = env_usize("TREEPOOL_G1E_N", 5);
    append_jsonl(
        &dir,
        "host.jsonl",
        &json!({"kind": "S-1", "pairs": pairs, "width": width, "worktrees": n,
                "commit": s.commit, "host": host_record()}),
    );
    let sizes = original_sizes(&s.home, &s.repo).expect("sizes");
    for pair in 0..pairs {
        let arms = match ArmOrder::for_pair(pair) {
            ArmOrder::OracleFirst => ["plain", "clone"],
            ArmOrder::SubjectFirst => ["clone", "plain"],
        };
        for (position, arm) in arms.iter().enumerate() {
            if !arm_wanted(pair, arm) {
                continue;
            }
            let rec = repo_arm(&Run {
                repo: &s.repo,
                commit: &s.commit,
                pair,
                position,
                arm,
                sizes,
                scratch_home: &s.home,
                private: &s.private,
                owner_home: &s.owner_home,
                developer_dir: &s.developer_dir,
                n,
                preflight: false,
                width,
            });
            eprintln!(
                "S-1 pair={pair} arm={arm} skipped={} valid={} failed={} private_per_wt={} load1={:?}",
                rec["skipped"],
                rec["valid"],
                rec["failed"],
                rec["private_bytes_per_worktree"],
                rec["load1_before"]
            );
            append_jsonl(&dir, "s1.jsonl", &rec);
        }
    }
    fs::remove_dir_all(&s.home).ok();
}
