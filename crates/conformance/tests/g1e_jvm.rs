//! Measurement J-1 of the build-output design note
//! (`docs/design/build-output-adapters.md`, sections 4.6 and 6.2), owner-approved
//! 2026-12-08: does Gradle's local build cache, switched on, cut disk or time
//! across five worktrees of one project?
//!
//! The project is one small public Gradle build whose script was read in full
//! before anything ran (`junit-jupiter-starter-gradle` of a public JUnit
//! samples repository, pinned to one commit; its `build.gradle` blob is pinned
//! too, so a changed script refuses to run). The wrapper it tracks is never
//! run: the build uses the Gradle installed on this machine. Two arms, both on
//! plain Git worktrees (the design note's mechanism needs no clone): cache off
//! (`--no-build-cache`) and cache on (`--build-cache`, the local cache inside
//! the image's `GRADLE_USER_HOME`).
//!
//! The method and most helpers are [`g1d_space.rs`]'s, copied and not edited in
//! place. What differs:
//!
//! * **One network fetch**, as in G1d: [`record_g1e_jvm_fetch`] clones the
//!   public repository once and runs `gradle build` once in a disposable clone
//!   with a throwaway `GRADLE_USER_HOME` (the seed), under the sandbox with the
//!   network allowed and writes allowed only to the private directory. Every
//!   measured command is **offline** and starts from a copy of that seed
//!   inside the image.
//! * The sandbox also **denies reading** the owner's real caches (`~/.gradle`,
//!   `~/.m2`, `~/Library/Developer`, `~/.cache`, `~/.swiftpm`), and the JVM is
//!   given `-Duser.home` inside the image (it would otherwise take the real
//!   home from the user database).
//! * **Network in a measured run is blocked by `--offline` and by a sandbox deny
//!   of the ports a build could use (not by a loopback-only rule):** Gradle's
//!   single-use daemon is reached over loopback and every stricter rule tried
//!   made it unreachable. This is weaker than G1d's rule and is recorded as such.
//! * Every command has a hard timeout and its process group is killed at the
//!   limit; no Gradle daemon is left (`--no-daemon`).
//! * Builds run **one worktree at a time, in order**, so a later worktree can
//!   find an earlier one's outputs in the cache, and each invocation's
//!   wall-clock seconds are recorded (time is noisy on a shared machine and is
//!   judged by the pre-registered line anyway).
//!
//! The pre-registered line (`docs/gates/gate-1e-swift-jvm.md`, committed before
//! any run): advice only if disk or time falls by at least 30% with the cache
//! on, in the median of the pairs and in at least 2 of 3 pairs.
//!
//! ```text
//! TREEPOOL_G1E_PRIVATE=/outside/git/private/jvm \
//!   cargo test --release -p treepool-conformance --test g1e_jvm record_g1e_jvm_fetch -- --ignored --nocapture --test-threads=1
//! ... record_g1e_jvm_preflight (plain arm, 2 worktrees), then record_g1e_jvm (3 pairs, one run)
//! ```

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use treepool_conformance::physical::{cohort, IsolatedVolume};
use treepool_conformance::runner::PlainGit;
use treepool_conformance::swarm::ArmOrder;
use treepool_core::backend::StorageBackend;
use treepool_core::types::{CommitId, CreateOutcome, CreateRequest, RepoId, Target};

const MIB: u64 = 1024 * 1024;
/// The pre-registered J-1 line: a fall of at least 30% in disk or time.
const LINE_FALL: f64 = 0.30;
/// The public repository, the commit and the project directory (pinned).
const ORIGIN_URL: &str = "https://github.com/junit-team/junit5-samples.git";
const PINNED_COMMIT: &str = "e60bff5a8da2ef56e670c7b1717e287c992265ef";
const PROJECT_DIR: &str = "junit-jupiter-starter-gradle";
/// The build script that was read in full and judged safe, by Git blob id. A
/// different blob refuses to run.
const BUILD_GRADLE_BLOB: &str = "41fdc055c7efcc9151c4722ab550093f619e30fc";
/// The (empty) settings script, by Git blob id.
const SETTINGS_GRADLE_BLOB: &str = "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391";
/// The Gradle and the JDK already installed on this machine, by absolute path.
const GRADLE: &str = "/opt/homebrew/bin/gradle";
const JAVA_HOME: &str = "/Library/Java/JavaVirtualMachines/jdk-21.jdk/Contents/Home";
/// Remote ports denied in a measured run (DNS, HTTP, HTTPS, SSH, the common
/// proxy and alternative web ports, the Git protocol).
const DENIED_PORTS: [u16; 8] = [22, 53, 80, 443, 3128, 8080, 8443, 9418];
/// Hard limit for one Gradle invocation.
const BUILD_TIMEOUT: Duration = Duration::from_secs(900);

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

/// `1 - on / off`: the fall with the cache on, or `None` when the cache-off arm
/// has nothing to divide by.
fn fall(off: f64, on: f64) -> Option<f64> {
    (off > 0.0).then(|| 1.0 - on / off)
}

/// The fixed J-1 line for one metric: the median of the pair falls is at least
/// 30% **and** at least 2 of the 3 pairs individually reach 30%.
fn metric_passes(falls: &[f64]) -> bool {
    let reach = falls.iter().filter(|f| **f >= LINE_FALL).count();
    median(falls).is_some_and(|m| m >= LINE_FALL) && reach >= 2
}

/// The programs a command may run: the installed Gradle, nothing else.
fn allowed_program(argv0: &str) -> bool {
    argv0 == GRADLE
}

/// The per-process sandbox profile. Every command of a measured run uses it:
///
/// * no outbound traffic to the ports in [`DENIED_PORTS`] (the one fetch has the network);
/// * no file write anywhere except under `write_root` (the image, or for the
///   fetch the private directory), `/dev` and the per-user temporary folders;
/// * **no file read** of the owner's real package and toolchain caches.
fn sandbox_profile(write_root: &Path, allow_network: bool, owner_home: &Path) -> String {
    let mut p = String::from("(version 1)(allow default)");
    if !allow_network {
        // Gradle's single-use daemon is reached over loopback, and every stricter
        // rule tried (allow only `localhost:*`, TCP only, Bazel style) made the
        // client fail with "Could not connect to the Gradle daemon". So the
        // measured runs deny outbound traffic to the ports a build could use to
        // reach a remote service, and rely on `--offline` for the rest.
        p.push_str(&format!(
            "(deny network-outbound {})",
            DENIED_PORTS
                .iter()
                .map(|port| format!("(remote ip \"*:{port}\")"))
                .collect::<Vec<_>>()
                .join(" ")
        ));
    }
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
    /// `<image>/cache`; the Gradle user home is `<cache>/gradle`.
    cache: PathBuf,
    /// The only place writes are allowed: the image, or the private directory
    /// in the fetch.
    mount: PathBuf,
    /// The owner's real home (read-denied to every command).
    owner_home: PathBuf,
    /// Command output goes here (outside Git, deleted by the operator).
    private: PathBuf,
    /// The one networked step. Never true in a measured run.
    fetching: bool,
}

fn gradle_user_home(cache: &Path) -> PathBuf {
    cache.join("gradle")
}

fn tool_env(ctx: &Ctx) -> Vec<(String, String)> {
    let home = ctx.home.to_string_lossy().into_owned();
    vec![
        (
            "PATH".into(),
            format!("{JAVA_HOME}/bin:/usr/bin:/bin:/usr/sbin:/sbin"),
        ),
        ("JAVA_HOME".into(), JAVA_HOME.into()),
        ("HOME".into(), home.clone()),
        ("TMPDIR".into(), ctx.tmp.to_string_lossy().into_owned()),
        (
            "GRADLE_USER_HOME".into(),
            gradle_user_home(&ctx.cache).to_string_lossy().into_owned(),
        ),
        // The JVM takes `user.home` from the user database, not from `HOME`.
        ("JAVA_TOOL_OPTIONS".into(), format!("-Duser.home={home}")),
        ("LANG".into(), "en_US.UTF-8".into()),
        ("CI".into(), "1".into()),
        ("NO_COLOR".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
    ]
}

/// The one build command. Offline in a measured run (the dependencies are in
/// the image's seed copy); the cache flag is the arm.
fn build_command(cache_on: bool, offline: bool) -> Vec<String> {
    let mut c: Vec<String> = [
        GRADLE,
        "build",
        "--no-daemon",
        "--no-watch-fs",
        "--console=plain",
    ]
    .map(String::from)
    .to_vec();
    if offline {
        c.push("--offline".into());
    }
    c.push(
        if cache_on {
            "--build-cache"
        } else {
            "--no-build-cache"
        }
        .into(),
    );
    c
}

/// Task lines of a Gradle log that were loaded from the build cache.
fn from_cache_lines(log: &str) -> usize {
    log.lines().filter(|l| l.contains("FROM-CACHE")).count()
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
fn the_fall_is_one_minus_on_over_off_and_needs_something_to_divide() {
    assert_eq!(fall(200.0, 100.0), Some(0.5));
    assert!(
        fall(100.0, 130.0).is_some_and(|f| f < 0.0),
        "a rise is negative"
    );
    assert_eq!(fall(0.0, 5.0), None);
}

#[test]
fn the_line_needs_the_median_and_two_of_three_pairs_at_30_percent() {
    assert!(metric_passes(&[0.30, 0.31, 0.5]));
    assert!(
        metric_passes(&[0.29, 0.30, 0.31]),
        "median 0.30 and two pairs reach it"
    );
    assert!(!metric_passes(&[0.29, 0.29, 0.31]), "median 0.29 misses");
    assert!(!metric_passes(&[0.9, 0.1, 0.1]), "one pair is not enough");
    assert!(!metric_passes(&[-0.2, -0.1, 0.05]), "a rise never passes");
    assert!(!metric_passes(&[]));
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
fn only_the_installed_gradle_may_run() {
    assert!(allowed_program(GRADLE));
    for bad in [
        "gradle",
        "./gradlew",
        "/proj/gradlew",
        "sh",
        "bash",
        "curl",
        "sudo",
        "java",
        "mvn",
        "git",
        "",
    ] {
        assert!(!allowed_program(bad), "{bad}");
    }
}

#[test]
fn the_sandbox_denies_writes_outside_the_image_and_reads_of_the_owners_caches() {
    let p = sandbox_profile(
        Path::new("/Volumes/img"),
        false,
        Path::new("/Users/someone"),
    );
    for port in DENIED_PORTS {
        assert!(p.contains(&format!("(remote ip \"*:{port}\")")), "{port}");
    }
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
    assert!(!p.contains("allow file-write* (subpath \"/Users"));
    // Only the fetch may use the network, and it still reads nothing of the owner's.
    let f = sandbox_profile(Path::new("/private"), true, Path::new("/Users/someone"));
    assert!(!f.contains("deny network-outbound"));
    assert!(f.contains("(deny file-read* (subpath \"/Users/someone/.gradle\"))"));
}

#[test]
fn every_path_a_command_may_use_is_inside_the_image_and_the_build_is_offline() {
    let mnt = Path::new("/Volumes/img");
    let ctx = Ctx {
        home: mnt.join("home"),
        tmp: mnt.join("tmp"),
        cache: mnt.join("cache"),
        mount: mnt.to_path_buf(),
        owner_home: PathBuf::from("/Users/someone"),
        private: PathBuf::from("/p"),
        fetching: false,
    };
    let env: HashMap<String, String> = tool_env(&ctx).into_iter().collect();
    for k in ["HOME", "TMPDIR", "GRADLE_USER_HOME"] {
        assert!(env[k].starts_with("/Volumes/img/"), "{k}");
    }
    assert_eq!(env["JAVA_TOOL_OPTIONS"], "-Duser.home=/Volumes/img/home");
    assert!(env["JAVA_HOME"].starts_with("/Library/Java/JavaVirtualMachines/"));
    assert!(!env.contains_key("GITHUB_TOKEN"));
    let off = build_command(false, true);
    let on = build_command(true, true);
    assert!(allowed_program(&off[0]));
    for c in [&off, &on] {
        assert!(c.contains(&"--offline".to_string()));
        assert!(c.contains(&"--no-daemon".to_string()));
    }
    assert!(off.contains(&"--no-build-cache".to_string()));
    assert!(on.contains(&"--build-cache".to_string()));
    assert!(!build_command(true, false).contains(&"--offline".to_string()));
}

#[test]
fn the_edit_file_is_the_first_java_build_input_under_the_prefix() {
    let files = vec![
        ("p/src/test/java/a/CalcTests.java".to_string(), 5000),
        ("p/src/main/java/a/Zed.java".to_string(), 5000),
        ("p/src/main/java/a/Tiny.java".to_string(), 10),
        ("p/src/main/java/a/Calculator.java".to_string(), 5000),
        ("p/README.md".to_string(), 5000),
    ];
    assert_eq!(
        pick_build_input(&files, "p/src/main/", &["java"]).as_deref(),
        Some("p/src/main/java/a/Calculator.java")
    );
    assert_eq!(pick_build_input(&files, "q/", &["java"]), None);
}

#[test]
fn cache_hits_are_counted_from_task_lines() {
    let log =
        "> Task :compileJava FROM-CACHE\n> Task :test FROM-CACHE\n> Task :jar\nBUILD SUCCESSFUL";
    assert_eq!(from_cache_lines(log), 2);
    assert_eq!(from_cache_lines("> Task :jar\n"), 0);
}

#[test]
fn the_volume_is_large_enough_for_the_copy_and_every_worktree() {
    let mib = volume_mib_for(50 * MIB, 20 * MIB, 1500, 5, 60, 200);
    assert!(mib >= 2048 + 150 + 8 * 13 + 6 * 120 + 3 * 200, "{mib}");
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
            .map(|o| {
                let mut t = String::from_utf8_lossy(&o.stdout).trim().to_string();
                t.push_str(String::from_utf8_lossy(&o.stderr).trim());
                t
            })
            .unwrap_or_default()
    };
    json!({
        "cpu": tool("/usr/sbin/sysctl", &["-n", "machdep.cpu.brand_string"]),
        "macos": tool("/usr/bin/sw_vers", &["-productVersion"]),
        "git": tool("/usr/bin/git", &["--version"]),
        "java": tool(&format!("{JAVA_HOME}/bin/java"), &["-version"]).lines().next().unwrap_or("").to_string(),
        "gradle_installed": Path::new(GRADLE).exists(),
        "gradle_version_file": fs::read_link(GRADLE).ok().map(|p| p.to_string_lossy().into_owned()),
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

/// One plain-Git creation; whether a worktree exists afterwards.
fn create_plain(req: &CreateRequest) -> (Value, bool) {
    match PlainGit.create_view(req) {
        Ok(CreateOutcome::Created(_)) => (json!({"decided": "created"}), true),
        Ok(CreateOutcome::Delegate(r)) => (
            json!({"decided": "plain-delegated", "reason": reason_key(r)}),
            false,
        ),
        Err(_) => (json!({"decided": "failed"}), false),
    }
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
    let profile = sandbox_profile(&ctx.mount, ctx.fetching, &ctx.owner_home);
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

/// One invocation's result: exit code, wall seconds, task lines from the cache.
struct Invocation {
    code: i32,
    secs: f64,
    from_cache: usize,
}

/// Runs the build once per project directory, **one at a time in order**.
fn run_in_order(ctx: &Ctx, cache_on: bool, projects: &[PathBuf], tag: &str) -> Vec<Invocation> {
    let cmd = build_command(cache_on, true);
    projects
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let log = format!("{tag}-{i}.log");
            let (code, secs) = run_cmd(ctx, &cmd, p, &log, BUILD_TIMEOUT);
            let from_cache = fs::read_to_string(ctx.private.join(&log))
                .map(|t| from_cache_lines(&t))
                .unwrap_or(0);
            Invocation {
                code,
                secs,
                from_cache,
            }
        })
        .collect()
}

fn invocations_json(v: &[Invocation]) -> Value {
    json!({
        "exit_codes": v.iter().map(|i| i.code).collect::<Vec<_>>(),
        "secs": v.iter().map(|i| (i.secs * 100.0).round() / 100.0).collect::<Vec<_>>(),
        "total_secs": (v.iter().map(|i| i.secs).sum::<f64>() * 100.0).round() / 100.0,
        "from_cache_task_lines": v.iter().map(|i| i.from_cache).collect::<Vec<_>>(),
    })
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

/// `cp -R <from>/. <to>/`: a real copy across volumes (never a clone), so the
/// package caches cost the image what they would cost a user.
fn copy_dir(from: &Path, to: &Path) -> bool {
    fs::create_dir_all(to).is_ok()
        && Command::new("cp")
            .arg("-R")
            .arg(from.join("."))
            .arg(to)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
}

/// The Gradle-specific bytes at one moment: each project's `build/` and
/// `.gradle/` directories, the Gradle user home, and the local build cache.
fn gradle_bytes(projects: &[PathBuf], cache: &Path) -> Value {
    let dir = |p: &Path, sub: &str| alloc_of(&p.join(sub), false).0;
    let guh = gradle_user_home(cache);
    json!({
        "build_dirs_alloc_bytes": projects.iter().map(|p| dir(p, "build")).sum::<u64>(),
        "project_dot_gradle_alloc_bytes": projects.iter().map(|p| dir(p, ".gradle")).sum::<u64>(),
        "gradle_user_home_alloc_bytes": alloc_of(&guh, false).0,
        "build_cache_alloc_bytes": alloc_of(&guh.join("caches/build-cache-1"), false).0,
        "build_cache_exists": guh.join("caches/build-cache-1").exists(),
    })
}

// ---------------------------------------------------------------------------
// One arm run
// ---------------------------------------------------------------------------

struct Run<'a> {
    origin: &'a Path,
    pair: usize,
    position: usize,
    /// `off` (cache off) or `on` (cache on).
    arm: &'a str,
    sizes: (u64, u64, u64),
    scratch_home: &'a Path,
    private: &'a Path,
    owner_home: &'a Path,
    seed: &'a Path,
    n: usize,
    preflight: bool,
}

fn repo_arm(r: &Run) -> Value {
    let n = r.n;
    let cache_on = r.arm == "on";
    let base = json!({
        "measurement": "J-1",
        "label": "junit-jupiter-starter-gradle",
        "class": "Gradle (Groovy script, core plugins), JDK 21, offline",
        "commit": PINNED_COMMIT,
        "pair": r.pair,
        "position_in_pair": r.position,
        "order": ArmOrder::for_pair(r.pair).label(),
        "arm": r.arm,
        "build_cache": cache_on,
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
    let seed_bytes = alloc_of(r.seed, false).0;
    let proj_mib = 60u64;
    let vol_mib = volume_mib_for(
        git_bytes,
        tracked_bytes,
        files,
        n,
        proj_mib,
        seed_bytes.div_ceil(MIB),
    );
    if let Some(free) = host_free(&std::env::temp_dir()) {
        let projected =
            (tracked_bytes + proj_mib * MIB) * (n as u64 + 1) + 3 * git_bytes + 2 * seed_bytes;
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
        private: r.private.to_path_buf(),
        fetching: false,
    };
    fs::create_dir_all(&ctx.home).ok();
    fs::create_dir_all(&ctx.tmp).ok();
    if !copy_dir(r.seed, &ctx.cache) {
        return with(json!({"skipped": true, "stage": "seed-copy"}));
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
            &r.origin.to_string_lossy(),
            &src.to_string_lossy(),
        ],
    )
    .is_err()
        || git_run(
            r.scratch_home,
            &src,
            &["checkout", "--quiet", "--detach", PINNED_COMMIT],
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
    let edit = pick_build_input(&tracked, &format!("{PROJECT_DIR}/src/main/"), &["java"]);
    let src_tracked: Vec<PathBuf> = tracked.iter().map(|(p, _)| src.join(p)).collect();

    let load_before = load1();
    let baseline = settled_free(&vol);
    let seed_in_image = alloc_of(&ctx.cache, false).0;
    let scratch_at_baseline = alloc_of(&ctx.home, false).0 + alloc_of(&ctx.tmp, false).0;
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

    // 1. Creation: n plain Git worktrees, one request each.
    let mut decisions: Vec<Value> = Vec::new();
    let mut made: Vec<PathBuf> = Vec::new();
    for i in 0..n {
        let to = mnt.join("wt").join(format!("w{i}"));
        fs::create_dir_all(to.parent().expect("parent")).ok();
        let req = new_branch(&src, &head, to.clone(), &format!("g1e-{}-{i}", r.arm));
        let (d, exists) = create_plain(&req);
        decisions.push(d);
        if exists {
            made.push(to);
        }
    }
    let created = free_reading(&vol, baseline);
    let projects: Vec<PathBuf> = made.iter().map(|w| w.join(PROJECT_DIR)).collect();

    // 2. `gradle build`, offline, one worktree at a time in order.
    let builds = run_in_order(&ctx, cache_on, &projects, "build");
    let build_failed = builds.iter().filter(|i| i.code != 0).count();
    let built = free_reading(&vol, baseline);
    let built_detail = detail(&made, false);
    let built_gradle = gradle_bytes(&projects, &ctx.cache);

    // 3. Edit the one main source file in every worktree and build again;
    //    then revert with Git (no rebuild) and check the tracked diff.
    let mut edit_errors = 0usize;
    let mut rebuilds: Vec<Invocation> = vec![];
    let (edited, edited_detail, edited_gradle);
    let mut diff_clean_after_revert = 0usize;
    if let (Some(rel), 0) = (&edit, build_failed) {
        for (i, w) in made.iter().enumerate() {
            if !edit_file(&w.join(rel), i % 2 == 1) {
                edit_errors += 1;
            }
        }
        rebuilds = run_in_order(&ctx, cache_on, &projects, "rebuild");
        edited = free_reading(&vol, baseline);
        edited_detail = detail(&made, true);
        edited_gradle = gradle_bytes(&projects, &ctx.cache);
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
        edited_gradle = Value::Null;
    }
    let rebuild_failed = rebuilds.iter().filter(|i| i.code != 0).count();
    let wall_s = t_all.elapsed().as_secs_f64();
    let all_secs: f64 = builds.iter().chain(rebuilds.iter()).map(|i| i.secs).sum();

    let mut counts = serde_json::Map::new();
    for d in &decisions {
        let key = d["decided"].as_str().unwrap_or("?").to_string();
        let c = counts.get(&key).and_then(Value::as_u64).unwrap_or(0) + 1;
        counts.insert(key, json!(c));
    }
    let valid = made.len() == n
        && build_failed == 0
        && rebuild_failed == 0
        && edit_errors == 0
        && edit.is_some()
        && diff_clean_after_revert == n;
    let disk_bytes = edited["cost_bytes"].as_i64();

    with(json!({
        "skipped": false,
        "valid": valid,
        "tracked_files": files,
        "tracked_bytes": tracked_bytes,
        "git_store_bytes": git_bytes,
        "image_mib": vol_mib,
        "decisions": counts,
        "created_worktrees": made.len(),
        "network_used": false,
        "failed": {"build": build_failed, "rebuild": rebuild_failed, "edit": edit_errors},
        "edit_file_chosen": edit.is_some(),
        "diff_clean_after_revert": diff_clean_after_revert,
        "free_baseline": baseline,
        "disk_metric_bytes": disk_bytes,
        "time_metric_secs": (all_secs * 100.0).round() / 100.0,
        "seed_bytes_in_image": seed_in_image,
        "scratch_alloc_at_baseline": scratch_at_baseline,
        "builds": invocations_json(&builds),
        "rebuilds": invocations_json(&rebuilds),
        "stages": {"created": created, "built": built, "edited": edited},
        "detail": {"built": built_detail, "edited": edited_detail},
        "gradle": {"built": built_gradle, "edited": edited_gradle},
        "clone_of_original_ms": clone_ms,
        "wall_s_noisy_unclaimed": (wall_s * 10.0).round() / 10.0,
        "load1_before": load_before,
        "load1_after": load1(),
    }))
}

// ---------------------------------------------------------------------------
// Setup, fetch, preflight, measurement
// ---------------------------------------------------------------------------

struct Setup {
    private: PathBuf,
    home: PathBuf,
    owner_home: PathBuf,
    origin: PathBuf,
    seed: PathBuf,
}

fn setup() -> Setup {
    let private =
        PathBuf::from(std::env::var_os("TREEPOOL_G1E_PRIVATE").expect("TREEPOOL_G1E_PRIVATE"));
    fs::create_dir_all(&private).expect("private dir");
    // The sandbox matches real paths: `/tmp` is a symlink to `/private/tmp`, and a
    // write root spelled through the symlink would deny every write (found in the
    // first fetch attempt, which failed before any dependency download).
    let private = private.canonicalize().expect("canonical private dir");
    let home = std::env::temp_dir().join(format!("g1e-home-{}", std::process::id()));
    fs::create_dir_all(&home).expect("scratch HOME");
    Setup {
        origin: private.join("j1-origin"),
        seed: private.join("seed-j1"),
        private,
        home,
        owner_home: PathBuf::from(std::env::var_os("HOME").expect("HOME")),
    }
}

/// Whether the toolchain this measurement needs is installed at its absolute
/// path. Nothing is installed to make it so.
fn toolchain_present() -> bool {
    Path::new(GRADLE).exists() && Path::new(JAVA_HOME).join("bin/java").exists()
}

/// Refuses a checkout whose build or settings script is not the one that was
/// read: the blob ids are compared, not trusted.
fn scripts_are_the_ones_read(home: &Path, tree: &Path) -> bool {
    let blob = |rel: &str| {
        git_run(
            home,
            tree,
            &["rev-parse", &format!("HEAD:{PROJECT_DIR}/{rel}")],
        )
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
    };
    git_run(home, tree, &["rev-parse", "HEAD"]).is_ok_and(|h| h.trim() == PINNED_COMMIT)
        && blob("build.gradle") == BUILD_GRADLE_BLOB
        && blob("settings.gradle") == SETTINGS_GRADLE_BLOB
}

/// The one networked step: clone the public repository once, then run
/// `gradle build` once in a disposable local clone of it with the seed as
/// `GRADLE_USER_HOME`, under the sandbox with the network allowed and writes
/// allowed only inside the private directory. A seed that already exists is
/// refused (one fetch, no retry).
#[test]
#[ignore = "measurement: one network fetch of a public repository and its dependencies; see the module comment"]
fn record_g1e_jvm_fetch() {
    let s = setup();
    let out = out_dir();
    let record = |rec: Value| {
        eprintln!("fetch {rec}");
        if let Some(o) = &out {
            append_jsonl(o, "fetch.jsonl", &rec);
        }
    };
    if !toolchain_present() {
        record(json!({"kind": "fetch", "ok": false, "stage": "toolchain-missing"}));
        return;
    }
    if alloc_of(&s.seed, false).2 > 0 {
        record(json!({"kind": "fetch", "ok": false, "stage": "already-fetched-once"}));
        return;
    }
    let t = Instant::now();
    // The public repository is cloned once (network); an existing clone is reused,
    // and only the pinned commit is used either way.
    let cloned = s.origin.exists()
        || git_run(
            &s.home,
            &s.private,
            &["clone", "--quiet", ORIGIN_URL, &s.origin.to_string_lossy()],
        )
        .is_ok();
    let cloned = cloned
        && git_run(
            &s.home,
            &s.origin,
            &["checkout", "--quiet", "--detach", PINNED_COMMIT],
        )
        .is_ok();
    if !cloned || !scripts_are_the_ones_read(&s.home, &s.origin) {
        record(json!({"kind": "fetch", "ok": false, "stage": "clone-or-scripts-differ"}));
        return;
    }
    let work = s.private.join("fetch-work");
    fs::create_dir_all(work.join("home")).ok();
    fs::create_dir_all(work.join("tmp")).ok();
    fs::create_dir_all(&s.seed).ok();
    let src = work.join("src");
    let local = git_run(
        &s.home,
        &work,
        &[
            "clone",
            "--local",
            "--no-hardlinks",
            "--quiet",
            &s.origin.to_string_lossy(),
            &src.to_string_lossy(),
        ],
    )
    .is_ok();
    let mut code = -1;
    let mut secs = 0.0;
    if local {
        // The seed directory is the `cache` directory of the fetch: its `gradle`
        // folder is the Gradle user home, exactly as `<image>/cache/gradle` is later.
        let ctx = Ctx {
            home: work.join("home"),
            tmp: work.join("tmp"),
            cache: s.seed.clone(),
            mount: s.private.clone(),
            owner_home: s.owner_home.clone(),
            private: s.private.clone(),
            fetching: true,
        };
        (code, secs) = run_cmd(
            &ctx,
            &build_command(false, false),
            &src.join(PROJECT_DIR),
            "fetch-0.log",
            BUILD_TIMEOUT,
        );
    }
    fs::remove_dir_all(&work).ok();
    let (bytes, _logical, nfiles) = alloc_of(&s.seed, false);
    record(json!({"kind": "fetch", "ok": code == 0, "exit_code": code,
                  "secs": (secs * 10.0).round() / 10.0,
                  "wall_s": (t.elapsed().as_secs_f64() * 10.0).round() / 10.0,
                  "seed_alloc_bytes": bytes, "seed_files": nfiles,
                  "seed_has_build_cache": s.seed.join("gradle/caches/build-cache-1").exists(),
                  "commit": PINNED_COMMIT,
                  "build_gradle_blob": BUILD_GRADLE_BLOB,
                  "settings_gradle_blob": SETTINGS_GRADLE_BLOB}));
    fs::remove_dir_all(&s.home).ok();
}

fn ready(s: &Setup) -> bool {
    toolchain_present() && s.seed.exists() && scripts_are_the_ones_read(&s.home, &s.origin)
}

/// Preflight: the cache-off arm, two worktrees; checks that the offline
/// workload runs at all in the sandbox.
#[test]
#[ignore = "measurement: builds in disposable images under a sandbox; see the module comment"]
fn record_g1e_jvm_preflight() {
    let s = setup();
    assert!(ready(&s), "run record_g1e_jvm_fetch first");
    let sizes = original_sizes(&s.home, &s.origin).expect("sizes");
    let rec = repo_arm(&Run {
        origin: &s.origin,
        pair: 0,
        position: 0,
        arm: "off",
        sizes,
        scratch_home: &s.home,
        private: &s.private,
        owner_home: &s.owner_home,
        seed: &s.seed,
        n: env_usize("TREEPOOL_G1E_PREFLIGHT_N", 2),
        preflight: true,
    });
    eprintln!(
        "preflight skipped={} valid={} failed={} time={} disk={}",
        rec["skipped"],
        rec["valid"],
        rec["failed"],
        rec["time_metric_secs"],
        rec["disk_metric_bytes"]
    );
    if let Some(out) = out_dir() {
        append_jsonl(&out, "preflight.jsonl", &rec);
    }
    fs::remove_dir_all(&s.home).ok();
}

#[test]
#[ignore = "measurement: builds in disposable images under a sandbox; see the module comment"]
fn record_g1e_jvm() {
    let Some(dir) = out_dir() else {
        eprintln!("TREEPOOL_G1E_OUT is not set: nothing to write");
        return;
    };
    let s = setup();
    assert!(ready(&s), "run record_g1e_jvm_fetch first");
    let pairs = env_usize("TREEPOOL_G1E_PAIRS", 3);
    let n = env_usize("TREEPOOL_G1E_N", 5);
    append_jsonl(
        &dir,
        "host.jsonl",
        &json!({"kind": "J-1", "pairs": pairs, "worktrees": n,
                "commit": PINNED_COMMIT, "host": host_record()}),
    );
    let sizes = original_sizes(&s.home, &s.origin).expect("sizes");
    for pair in 0..pairs {
        let arms = match ArmOrder::for_pair(pair) {
            ArmOrder::OracleFirst => ["off", "on"],
            ArmOrder::SubjectFirst => ["on", "off"],
        };
        for (position, arm) in arms.iter().enumerate() {
            if !arm_wanted(pair, arm) {
                continue;
            }
            let rec = repo_arm(&Run {
                origin: &s.origin,
                pair,
                position,
                arm,
                sizes,
                scratch_home: &s.home,
                private: &s.private,
                owner_home: &s.owner_home,
                seed: &s.seed,
                n,
                preflight: false,
            });
            eprintln!(
                "J-1 pair={pair} arm={arm} skipped={} valid={} failed={} time={} disk={} load1={:?}",
                rec["skipped"],
                rec["valid"],
                rec["failed"],
                rec["time_metric_secs"],
                rec["disk_metric_bytes"],
                rec["load1_before"]
            );
            append_jsonl(&dir, "j1.jsonl", &rec);
        }
    }
    fs::remove_dir_all(&s.home).ok();
}
