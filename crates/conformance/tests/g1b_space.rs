//! Gate 1, line 4, with the S6 build workload (backlog v2 item G1b).
//!
//! Owner decision of 2026-12-07 (Gate 1 decision 5, option a): the S6 build
//! workload may run on **disposable copies** of census repositories, with
//! install scripts off and each lockfile checked first. The pass line is the
//! one fixed before the run: at least 50% less incremental physical space than
//! plain Git on each of at least 3 real repositories, after the S6 workload
//! (builds and rebuilds in every worktree), with the 64 MiB noise floor. This
//! file measures it; a miss is a result.
//!
//! The method is [`g1_space.rs`]'s (copied, not edited): fresh paired
//! `hdiutil` APFS images, one image per arm per pair, the arm order alternating
//! with the pair index, plain Git (`git worktree add`) against the clone arm
//! ([`CloneArm`], `CloneBackend::create`, plain Git as the fallback), space as
//! the free-space delta of the image read until two readings agree, and the
//! extent accounting of item 0.8 / E24 ([`cohort`]). The image holds, besides
//! the copy of the repository, a throwaway `HOME` and `TMPDIR`; every command
//! runs with a scrubbed environment (no tokens, no user configuration).
//!
//! # What runs, per arm, per pair
//!
//! 1. a fresh image; `git clone --local --no-hardlinks` of the original into
//!    `src` (the main checkout; it is never installed or built);
//! 2. baseline free space; `n` worktrees created, one request each (`created`);
//! 3. in every worktree, a dependency install **from the lockfile, frozen,
//!    with lifecycle scripts off** (`installed`);
//! 4. in every worktree, the repository's own declared build (`built`);
//! 5. in every worktree, a one-file edit (a build input, one appended
//!    newline, even worktrees in place, odd ones by atomic rename, as
//!    `traces/build/s06.toml`) and a rebuild (`edited`);
//! 6. in every worktree, the edit reverted with `git checkout` and a rebuild
//!    (`reverted`). **This last reading is the pass line's "after the S6
//!    workload".**
//!
//! Installs and builds run `width` at a time, each under a `sandbox-exec`
//! profile that denies every network connection except to loopback, so nothing
//! can reach outside the copy over the network. Package-manager caches are the
//! existing local ones (read through per-process environment variables, never
//! through a global config change). The one place the network is allowed is
//! the **preflight** ([`record_g1b_preflight`]): if a lockfile-pinned package
//! is not in the local cache, the single install in the preflight copy may
//! fetch it, and the record says that it did. A measured run never has that
//! permission; if it needs the network it fails and is recorded as failed.
//!
//! # Data rules
//!
//! The repositories come from a map file kept **outside Git**
//! (`TREEPOOL_G1B_REPOS`, tab separated: label, class, path, package manager,
//! worktrees, build command, edit-path prefix or `-`, projected MiB per
//! worktree, and optionally the bin directory of an already installed
//! package-manager version to put first on `PATH`). Command output goes to a private directory outside Git
//! (`TREEPOOL_G1B_PRIVATE`) that the operator deletes; **raw records carry only
//! the label, the class and aggregates (counts, bytes, exit codes)**. No name,
//! path, package name or file content is ever written to a record or printed.
//!
//! ```text
//! TREEPOOL_G1B_REPOS=/outside/git/map.tsv TREEPOOL_G1B_PRIVATE=/outside/git/private \
//!   TREEPOOL_G1B_ONLY=R3 \
//!   cargo test --release -p treepool-conformance --test g1b_space record_g1b_preflight -- --ignored --nocapture --test-threads=1
//! TREEPOOL_G1B_OUT=$PWD/docs/gates/data/g1b TREEPOOL_G1B_PAIRS=5 ... record_g1b -- --ignored ...
//! ```
//!
//! No timing is claimed from this file. Wall seconds are stored as noisy and
//! unclaimed.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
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
/// 64 MiB, decided 2026-12-06 [S88].
const NOISE_FLOOR_BYTES: u64 = 64 * MIB;

// ---------------------------------------------------------------------------
// Pure helpers (default tests)
// ---------------------------------------------------------------------------

/// `1 - clone / plain`, or `None` when plain Git added nothing to divide by.
fn reduction(plain: i64, clone: i64) -> Option<f64> {
    (plain > 0).then(|| 1.0 - clone as f64 / plain as f64)
}

/// Whether the gap between the arms is large enough to be quoted at all.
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

/// The package managers this harness knows how to install with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pm {
    Npm,
    Pnpm,
    Yarn,
    Bun,
}

impl Pm {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "npm" => Some(Self::Npm),
            "pnpm" => Some(Self::Pnpm),
            "yarn" => Some(Self::Yarn),
            "bun" => Some(Self::Bun),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Npm => "npm",
            Self::Pnpm => "pnpm",
            Self::Yarn => "yarn",
            Self::Bun => "bun",
        }
    }

    /// The frozen, script-free install of the approval. `offline` forbids the
    /// registry; otherwise the local cache is preferred. Bun has no offline
    /// flag: the sandbox is what keeps it off the network.
    fn install_argv(self, offline: bool) -> Vec<&'static str> {
        let net = if offline {
            "--offline"
        } else {
            "--prefer-offline"
        };
        match self {
            Self::Npm => vec![
                "npm",
                "ci",
                "--ignore-scripts",
                "--no-audit",
                "--no-fund",
                net,
            ],
            Self::Pnpm => vec![
                "pnpm",
                "install",
                "--frozen-lockfile",
                "--ignore-scripts",
                net,
            ],
            Self::Yarn => vec![
                "yarn",
                "install",
                "--frozen-lockfile",
                "--ignore-scripts",
                "--non-interactive",
                net,
            ],
            Self::Bun => vec!["bun", "install", "--frozen-lockfile", "--ignore-scripts"],
        }
    }
}

/// Which tracked file to edit in every worktree: the first by path with the
/// given prefix among build-input files (not a test, a mock, a type
/// declaration or a config), 200 B to 1 MiB. Deterministic, so both arms touch
/// the same file.
fn pick_build_input(files: &[(String, u64)], prefix: &str) -> Option<String> {
    const SRC: [&str; 11] = [
        "ts", "tsx", "js", "jsx", "mjs", "cjs", "css", "astro", "vue", "svelte", "rs",
    ];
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
            && SRC.contains(&ext)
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
    /// Anything under a `node_modules` directory (untracked, installed).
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

fn categorize(rel: &str, tracked: &HashSet<String>) -> Category {
    if rel.split('/').any(|c| c == "node_modules") {
        Category::Deps
    } else if tracked.contains(rel) {
        Category::Tracked
    } else {
        Category::Output
    }
}

/// Image capacity (MiB): the copy, the source checkout, `n` worktrees with
/// their projected install and build, `HOME`/`TMPDIR` and headroom. The backing
/// file is sparse, so over-sizing costs nothing until it is written.
fn volume_mib_for(git_bytes: u64, tracked_bytes: u64, files: u64, n: usize, proj_mib: u64) -> u64 {
    let tree = tracked_bytes + files * 4096;
    let tree_mib = tree.div_ceil(MIB);
    let git_mib = git_bytes.div_ceil(MIB);
    2048 + 3 * git_mib + tree_mib * (n as u64 + 3) * 2 + (n as u64 + 1) * proj_mib * 2
}

#[test]
fn reduction_is_one_minus_the_ratio_and_needs_something_to_divide() {
    assert_eq!(reduction(100, 0), Some(1.0));
    assert_eq!(reduction(100, 50), Some(0.5));
    assert_eq!(reduction(100, 150), Some(-0.5));
    assert_eq!(reduction(0, 10), None);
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
}

#[test]
fn scrub_removes_the_original_path_and_name_and_caps_the_length() {
    let secrets = vec![
        "/home/x/private-repo".to_string(),
        "private-repo".to_string(),
    ];
    let s = scrub(
        "fatal: '/home/x/private-repo' is no repo; private-repo",
        &secrets,
    );
    assert!(!s.contains("private-repo"), "{s}");
    assert!(s.contains("<repo>"));
    assert!(scrub(&"a".repeat(1000), &secrets).len() <= 300);
}

#[test]
fn every_install_is_frozen_and_script_free() {
    for pm in [Pm::Npm, Pm::Pnpm, Pm::Yarn, Pm::Bun] {
        for offline in [true, false] {
            let argv = pm.install_argv(offline);
            assert!(
                argv.contains(&"--ignore-scripts"),
                "{pm:?} must not run lifecycle scripts: {argv:?}"
            );
            assert!(
                argv.contains(&"--frozen-lockfile") || argv.contains(&"ci"),
                "{pm:?} must install from the lockfile only: {argv:?}"
            );
            if pm != Pm::Bun {
                assert!(
                    argv.contains(&if offline {
                        "--offline"
                    } else {
                        "--prefer-offline"
                    }),
                    "{argv:?}"
                );
            }
        }
    }
    assert_eq!(Pm::parse("pnpm"), Some(Pm::Pnpm));
    assert_eq!(Pm::parse("cargo"), None);
}

#[test]
fn the_edit_file_is_the_first_build_input_under_the_prefix() {
    let files = vec![
        ("zeta/a.ts".to_string(), 5000),
        ("src/a.test.ts".to_string(), 5000),
        ("src/types.d.ts".to_string(), 5000),
        ("src/tiny.ts".to_string(), 10),
        ("src/vite.config.ts".to_string(), 5000),
        ("src/readme.md".to_string(), 5000),
        ("src/__mocks__/m.ts".to_string(), 5000),
        ("src/huge.ts".to_string(), 5 * MIB),
        ("src/zz.js".to_string(), 5000),
        ("src/main.ts".to_string(), 5000),
    ];
    assert_eq!(
        pick_build_input(&files, "src/").as_deref(),
        Some("src/main.ts")
    );
    assert_eq!(pick_build_input(&files, "").as_deref(), Some("src/main.ts"));
    assert_eq!(pick_build_input(&files, "nowhere/"), None);
    assert_eq!(pick_build_input(&[], ""), None);
}

#[test]
fn bytes_are_split_into_tracked_dependencies_and_output() {
    let tracked: HashSet<String> = ["a/src/x.ts", "package.json"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(categorize("package.json", &tracked), Category::Tracked);
    assert_eq!(categorize("a/src/x.ts", &tracked), Category::Tracked);
    assert_eq!(categorize("node_modules/p/i.js", &tracked), Category::Deps);
    assert_eq!(
        categorize("a/node_modules/.bin/x", &tracked),
        Category::Deps
    );
    assert_eq!(categorize("dist/main.js", &tracked), Category::Output);
    // A tracked file under node_modules would still be dependencies' bytes by
    // location; none is expected, and the rule is the location.
    assert_eq!(
        categorize("node_modules/t", &["node_modules/t".to_string()].into()),
        Category::Deps
    );
}

#[test]
fn the_volume_is_large_enough_for_the_copy_every_worktree_and_their_installs() {
    let mib = volume_mib_for(50 * MIB, 20 * MIB, 1500, 10, 300);
    assert!(mib >= 2048 + 150 + 26 * 13 + 11 * 600, "{mib}");
}

#[test]
fn the_map_file_is_read_as_eight_columns() {
    let dir = std::env::temp_dir().join(format!("g1b-map-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let f = dir.join("m.tsv");
    fs::write(
        &f,
        "# note\nR1\tnpm, small\t/x/y\tnpm\t10\tnpm run build\tsrc/\t50\t/opt/pm/bin\n\nR2\tbad\t/z\tcargo\t3\tx\t-\t0\nR3\tshort\n",
    )
    .unwrap();
    let specs = read_map(&f);
    fs::remove_dir_all(&dir).ok();
    assert_eq!(
        specs.len(),
        1,
        "unknown package managers and short lines are dropped"
    );
    assert_eq!(specs[0].label, "R1");
    assert_eq!(specs[0].pm, Pm::Npm);
    assert_eq!(specs[0].n, 10);
    assert_eq!(specs[0].build, vec!["npm", "run", "build"]);
    assert_eq!(specs[0].edit_prefix, "src/");
    assert_eq!(specs[0].proj_mib, 50);
    assert_eq!(specs[0].pm_bin, Some(PathBuf::from("/opt/pm/bin")));
}

// ---------------------------------------------------------------------------
// Environment
// ---------------------------------------------------------------------------

fn out_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("TREEPOOL_G1B_OUT")?);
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
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    };
    json!({
        "cpu": tool("sysctl", &["-n", "machdep.cpu.brand_string"]),
        "macos": tool("sw_vers", &["-productVersion"]),
        "git": tool("git", &["--version"]),
        "node": tool("node", &["--version"]),
        "npm": tool("npm", &["--version"]),
        "pnpm": tool("pnpm", &["--version"]),
        "yarn": tool("yarn", &["--version"]),
        "bun": tool("bun", &["--version"]),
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
        .env("GIT_AUTHOR_NAME", "Treepool G1b")
        .env("GIT_AUTHOR_EMAIL", "g1b@example.invalid")
        .env("GIT_COMMITTER_NAME", "Treepool G1b")
        .env("GIT_COMMITTER_EMAIL", "g1b@example.invalid")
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

// ---------------------------------------------------------------------------
// The private map
// ---------------------------------------------------------------------------

struct RepoSpec {
    label: String,
    class: String,
    path: PathBuf,
    pm: Pm,
    n: usize,
    /// The repository's own declared build, as argv (kept in the private map).
    build: Vec<String>,
    /// Prefix of the tracked path to pick the edited build input from.
    edit_prefix: String,
    /// Projected MiB per worktree for install and build, for image sizing.
    proj_mib: u64,
    /// A directory of an already installed package-manager version to put first
    /// on `PATH` (for a repository that names an older one), or none.
    pm_bin: Option<PathBuf>,
}

fn read_map(path: &Path) -> Vec<RepoSpec> {
    let text = fs::read_to_string(path).expect("repository map file");
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let mut p = l.split('\t');
            let label = p.next()?.trim().to_string();
            let class = p.next()?.trim().to_string();
            let path = PathBuf::from(p.next()?.trim());
            let pm = Pm::parse(p.next()?.trim())?;
            let n = p.next()?.trim().parse().ok()?;
            let build = p
                .next()?
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>();
            let prefix = p.next()?.trim();
            let proj_mib = p.next()?.trim().parse().ok()?;
            let pm_bin = p
                .next()
                .map(str::trim)
                .filter(|b| !b.is_empty() && *b != "-")
                .map(PathBuf::from);
            Some(RepoSpec {
                label,
                class,
                path,
                pm,
                n,
                build,
                edit_prefix: if prefix == "-" {
                    String::new()
                } else {
                    prefix.to_string()
                },
                proj_mib,
                pm_bin,
            })
        })
        .collect()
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
// Running installs and builds
// ---------------------------------------------------------------------------

/// What a command may see: a throwaway `HOME` and `TMPDIR` inside the image,
/// the existing local package-manager caches by explicit variable, no token and
/// nothing else from the user's environment.
struct Ctx {
    home: PathBuf,
    tmp: PathBuf,
    caches: Vec<(String, String)>,
    /// Directory put first on `PATH`, if the repository names another version
    /// of its package manager that is already installed here.
    pm_bin: Option<PathBuf>,
    /// Command output goes here (outside Git, deleted by the operator).
    private: PathBuf,
}

/// Deny every outbound connection except to loopback. Per process, no
/// privilege, no system setting.
const SANDBOX_PROFILE: &str = concat!(
    "(version 1)(allow default)",
    "(deny network-outbound (remote ip))",
    "(allow network-outbound (remote ip \"localhost:*\"))"
);

fn path_for(ctx: &Ctx) -> String {
    let base = std::env::var("PATH").unwrap_or_default();
    match &ctx.pm_bin {
        Some(b) => format!("{}:{base}", b.display()),
        None => base,
    }
}

fn tool_env(ctx: &Ctx) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = vec![
        ("PATH".into(), path_for(ctx)),
        ("HOME".into(), ctx.home.to_string_lossy().into_owned()),
        ("TMPDIR".into(), ctx.tmp.to_string_lossy().into_owned()),
        ("LANG".into(), "en_US.UTF-8".into()),
        ("CI".into(), "1".into()),
        ("NO_COLOR".into(), "1".into()),
        ("DO_NOT_TRACK".into(), "1".into()),
        ("npm_config_update_notifier".into(), "false".into()),
        ("npm_config_fund".into(), "false".into()),
        ("npm_config_audit".into(), "false".into()),
        // pnpm must not try to fetch the version a package.json names.
        (
            "npm_config_manage_package_manager_versions".into(),
            "false".into(),
        ),
        ("COREPACK_ENABLE_NETWORK".into(), "0".into()),
        ("COREPACK_ENABLE_AUTO_PIN".into(), "0".into()),
        ("NG_CLI_ANALYTICS".into(), "false".into()),
        ("ASTRO_TELEMETRY_DISABLED".into(), "1".into()),
        ("NEXT_TELEMETRY_DISABLED".into(), "1".into()),
        ("WRANGLER_SEND_METRICS".into(), "false".into()),
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
    ];
    env.extend(ctx.caches.iter().cloned());
    env
}

/// One command; its exit code (`-1` if it could not start). Output is written
/// to a private file, never printed or stored in a record.
fn run_cmd(ctx: &Ctx, argv: &[String], cwd: &Path, log: &str, network: bool) -> i32 {
    let Ok(out) = fs::File::create(ctx.private.join(log)) else {
        return -1;
    };
    let Ok(err) = out.try_clone() else {
        return -1;
    };
    let mut cmd = if network {
        let mut c = Command::new(&argv[0]);
        c.args(&argv[1..]);
        c
    } else {
        let mut c = Command::new("sandbox-exec");
        c.args(["-p", SANDBOX_PROFILE]).args(argv);
        c
    };
    cmd.current_dir(cwd)
        .env_clear()
        .envs(tool_env(ctx))
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    cmd.status().ok().and_then(|s| s.code()).unwrap_or(-1)
}

/// Runs one command per worktree, `width` at a time; exit codes in order.
fn run_all(
    ctx: &Ctx,
    argv: &[String],
    trees: &[PathBuf],
    width: usize,
    tag: &str,
    network: bool,
) -> Vec<i32> {
    let next = AtomicUsize::new(0);
    let codes: Vec<AtomicI32> = trees.iter().map(|_| AtomicI32::new(-2)).collect();
    std::thread::scope(|s| {
        for _ in 0..width.max(1) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= trees.len() {
                    break;
                }
                let code = run_cmd(ctx, argv, &trees[i], &format!("{tag}-{i}.log"), network);
                codes[i].store(code, Ordering::SeqCst);
            });
        }
    });
    codes.iter().map(|c| c.load(Ordering::SeqCst)).collect()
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
fn walk_categories(wt: &Path, tracked: &HashSet<String>) -> HashMap<&'static str, Vec<PathBuf>> {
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
            by.entry(categorize(&rel, tracked).label())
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
/// worktrees, the same per worktree, the main repository's `.git` and the image
/// resident scratch (`HOME`, `TMPDIR`). With `with_extents`, also the physical
/// extent accounting per category over the source checkout and all worktrees.
fn breakdown(
    src: &Path,
    src_tracked: &[PathBuf],
    wts: &[PathBuf],
    tracked_rel: &HashSet<String>,
    scratch: &[&Path],
    with_extents: bool,
) -> Value {
    let mut per_cat: HashMap<&'static str, (u64, u64, u64)> = HashMap::new();
    let mut lists: HashMap<&'static str, Vec<PathBuf>> = HashMap::new();
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    for wt in wts {
        let by = walk_categories(wt, tracked_rel);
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
            let tmp = file.with_extension("g1bsave");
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

// ---------------------------------------------------------------------------
// One arm run
// ---------------------------------------------------------------------------

struct Run<'a> {
    spec: &'a RepoSpec,
    pair: usize,
    position: usize,
    arm: &'a str,
    sizes: (u64, u64, u64),
    scratch_home: &'a Path,
    private: &'a Path,
    caches: &'a [(String, String)],
    /// The preflight is the one run that may use the network (once, only if a
    /// pinned package is missing from the local cache).
    preflight: bool,
    /// Override of the worktree count (the preflight uses 2).
    n: usize,
    width: usize,
}

fn repo_arm(r: &Run) -> Value {
    let spec = r.spec;
    let n = r.n;
    let secrets: Vec<String> = [
        spec.path.to_string_lossy().into_owned(),
        spec.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    ]
    .to_vec();
    let base = json!({
        "line": "4b",
        "label": spec.label,
        "class": spec.class,
        "pair": r.pair,
        "position_in_pair": r.position,
        "order": ArmOrder::for_pair(r.pair).label(),
        "arm": r.arm,
        "worktrees": n,
        "pm": spec.pm.label(),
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
    let vol_mib = volume_mib_for(git_bytes, tracked_bytes, files, n, spec.proj_mib);
    if let Some(free) = host_free(&std::env::temp_dir()) {
        // The image's backing file can grow to about the plain arm's total.
        let projected = (tracked_bytes + spec.proj_mib * MIB) * (n as u64 + 1) + 3 * git_bytes;
        if free < 3 * projected {
            return with(json!({"skipped": true, "stage": "host-free-space",
                               "host_free": free, "projected_plain": projected}));
        }
    }
    let vol = match IsolatedVolume::create(vol_mib) {
        Ok(v) => v,
        Err(e) => {
            return with(json!({"skipped": true, "stage": "image",
                               "error": scrub(&e.to_string(), &secrets)}))
        }
    };
    let mnt = vol.mount_path().to_path_buf();
    let ctx = Ctx {
        home: mnt.join("home"),
        tmp: mnt.join("tmp"),
        caches: r.caches.to_vec(),
        pm_bin: spec.pm_bin.clone(),
        private: r.private.to_path_buf(),
    };
    fs::create_dir_all(&ctx.home).ok();
    fs::create_dir_all(&ctx.tmp).ok();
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
            &spec.path.to_string_lossy(),
            &src.to_string_lossy(),
        ],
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
    let edit = pick_build_input(&tracked, &spec.edit_prefix);
    let src_tracked: Vec<PathBuf> = tracked.iter().map(|(p, _)| src.join(p)).collect();

    let arm = CloneArm::new();
    let load_before = load1();
    let baseline = settled_free(&vol);
    let git_at_baseline = alloc_of(&src.join(".git"), false).0;
    let scratch_at_baseline = alloc_of(&ctx.home, false).0 + alloc_of(&ctx.tmp, false).0;
    let t_all = Instant::now();

    // 1. Creation: n worktrees, one request each.
    let mut decisions: Vec<Value> = Vec::new();
    let mut made: Vec<PathBuf> = Vec::new();
    for i in 0..n {
        let to = mnt.join("wt").join(format!("w{i}"));
        fs::create_dir_all(to.parent().expect("parent")).ok();
        let req = new_branch(&src, &head, to.clone(), &format!("g1b-{}-{i}", r.arm));
        let (d, exists) = create_on(r.arm, &arm, &req);
        decisions.push(d);
        if exists {
            made.push(to);
        }
    }
    let scratch = [ctx.home.as_path(), ctx.tmp.as_path()];
    let created = free_reading(&vol, baseline);
    let created_detail = breakdown(&src, &src_tracked, &made, &tracked_rel, &scratch, true);

    // 2. Install in every worktree: frozen, lockfile only, scripts off.
    let mut network_used = false;
    let mut install_argv: Vec<String> = spec
        .pm
        .install_argv(true)
        .into_iter()
        .map(String::from)
        .collect();
    let mut install_codes = run_all(&ctx, &install_argv, &made, r.width, "install", false);
    if r.preflight && install_codes.iter().any(|c| *c != 0) {
        // The one permitted network use: a pinned package missing from the
        // local cache. Recorded; never allowed in a measured run.
        network_used = true;
        install_argv = spec
            .pm
            .install_argv(false)
            .into_iter()
            .map(String::from)
            .collect();
        install_codes = run_all(&ctx, &install_argv, &made, 1, "install-net", true);
    }
    let install_failed = install_codes.iter().filter(|c| **c != 0).count();
    let installed = free_reading(&vol, baseline);
    let installed_detail = breakdown(&src, &src_tracked, &made, &tracked_rel, &scratch, false);

    // 3. Build in every worktree (the repository's own declared build).
    let build_codes = if install_failed == 0 {
        run_all(&ctx, &spec.build, &made, r.width, "build", false)
    } else {
        vec![-2; made.len()]
    };
    let build_failed = build_codes.iter().filter(|c| **c != 0).count();
    let built = free_reading(&vol, baseline);
    let built_detail = breakdown(&src, &src_tracked, &made, &tracked_rel, &scratch, false);

    // 4. Edit one build input in every worktree and rebuild.
    let mut edit_errors = 0usize;
    let mut rebuild_codes = vec![];
    let mut revert_codes = vec![];
    let (edited, reverted, reverted_detail);
    let mut diff_clean_after_revert = 0usize;
    if let (Some(rel), 0, 0) = (&edit, install_failed, build_failed) {
        for (i, w) in made.iter().enumerate() {
            if !edit_file(&w.join(rel), i % 2 == 1) {
                edit_errors += 1;
            }
        }
        rebuild_codes = run_all(&ctx, &spec.build, &made, r.width, "rebuild", false);
        edited = free_reading(&vol, baseline);
        // 5. Revert every edit with Git and rebuild.
        for w in &made {
            if git_run(r.scratch_home, w, &["checkout", "--", rel]).is_err() {
                edit_errors += 1;
            }
        }
        revert_codes = run_all(&ctx, &spec.build, &made, r.width, "revert", false);
        reverted = free_reading(&vol, baseline);
        diff_clean_after_revert = made
            .iter()
            .filter(|w| tracked_unchanged(r.scratch_home, w))
            .count();
        reverted_detail = breakdown(&src, &src_tracked, &made, &tracked_rel, &scratch, true);
    } else {
        edited = Value::Null;
        reverted = Value::Null;
        reverted_detail = Value::Null;
    }
    let rebuild_failed = rebuild_codes.iter().filter(|c| **c != 0).count();
    let revert_failed = revert_codes.iter().filter(|c| **c != 0).count();
    let wall_s = t_all.elapsed().as_secs_f64();
    let git_end = alloc_of(&src.join(".git"), false).0;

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
        && install_failed == 0
        && build_failed == 0
        && rebuild_failed == 0
        && revert_failed == 0
        && edit_errors == 0
        && edit.is_some();

    with(json!({
        "skipped": false,
        "valid": valid,
        "tracked_files": files,
        "tracked_bytes": tracked_bytes,
        "git_store_bytes": git_bytes,
        "image_mib": vol_mib,
        "decisions": counts,
        "created_worktrees": made.len(),
        "network_used": network_used,
        "failed": {"install": install_failed, "build": build_failed,
                   "rebuild": rebuild_failed, "revert": revert_failed,
                   "edit": edit_errors},
        "edit_file_chosen": edit.is_some(),
        "diff_clean_after_revert": diff_clean_after_revert,
        "free_baseline": baseline,
        "git_dir_alloc_at_baseline": git_at_baseline,
        "git_dir_alloc_at_end": git_end,
        "scratch_alloc_at_baseline": scratch_at_baseline,
        "stages": {
            "created": created,
            "installed": installed,
            "built": built,
            "edited": edited,
            "reverted": reverted,
        },
        "detail": {
            "created": created_detail,
            "installed": installed_detail,
            "built": built_detail,
            "reverted": reverted_detail,
        },
        "clone_of_original_ms": clone_ms,
        "wall_s_noisy_unclaimed": (wall_s * 10.0).round() / 10.0,
        "load1_before": load_before,
        "load1_after": load1(),
        "width": r.width,
    }))
}

/// The existing local package-manager caches, found by asking each tool (read
/// only) and handed to the child processes by explicit variable.
fn existing_caches() -> Vec<(String, String)> {
    let ask = |program: &str, args: &[&str]| -> Option<String> {
        let o = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .ok()?;
        o.status
            .success()
            .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let mut v = Vec::new();
    if let Some(p) = ask("npm", &["config", "get", "cache"]) {
        v.push(("npm_config_cache".to_string(), p));
    }
    if let Some(p) = ask("pnpm", &["store", "path"]) {
        // `store path` ends in the store version directory; the setting is its
        // parent. pnpm 12 reads `pnpm_config_*`.
        let base = Path::new(&p)
            .parent()
            .map_or(p.clone(), |b| b.to_string_lossy().into_owned());
        v.push(("pnpm_config_store_dir".to_string(), base.clone()));
        v.push(("npm_config_store_dir".to_string(), base));
    }
    if let Some(home) = std::env::var_os("HOME") {
        let pnpm_home = Path::new(&home).join("Library/pnpm");
        if pnpm_home.is_dir() {
            v.push((
                "PNPM_HOME".to_string(),
                pnpm_home.to_string_lossy().into_owned(),
            ));
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        // pnpm's registry-metadata cache: its supply-chain check needs it
        // offline.
        let c = Path::new(&home).join("Library/Caches/pnpm");
        if c.is_dir() {
            v.push((
                "pnpm_config_cache_dir".to_string(),
                c.to_string_lossy().into_owned(),
            ));
        }
    }
    if let Some(p) = ask("yarn", &["cache", "dir"]) {
        v.push(("YARN_CACHE_FOLDER".to_string(), p));
    }
    if let Some(home) = std::env::var_os("HOME") {
        let bun = Path::new(&home).join(".bun/install/cache");
        if bun.is_dir() {
            v.push((
                "BUN_INSTALL_CACHE_DIR".to_string(),
                bun.to_string_lossy().into_owned(),
            ));
        }
    }
    v
}

fn setup() -> (Vec<RepoSpec>, PathBuf, PathBuf, Vec<(String, String)>) {
    let map = std::env::var_os("TREEPOOL_G1B_REPOS").expect("TREEPOOL_G1B_REPOS");
    let private =
        PathBuf::from(std::env::var_os("TREEPOOL_G1B_PRIVATE").expect("TREEPOOL_G1B_PRIVATE"));
    fs::create_dir_all(&private).expect("private dir");
    let home = std::env::temp_dir().join(format!("g1b-home-{}", std::process::id()));
    fs::create_dir_all(&home).expect("scratch HOME");
    (read_map(Path::new(&map)), private, home, existing_caches())
}

/// Preflight: one arm (plain), two worktrees, the network allowed once if the
/// local cache lacks a pinned package. Prints aggregates; writes a record only
/// if `TREEPOOL_G1B_OUT` is set (it is not, for a preflight).
#[test]
#[ignore = "measurement: reads the owner's repository map (outside Git); see the module comment"]
fn record_g1b_preflight() {
    let (specs, private, home, caches) = setup();
    let only = std::env::var("TREEPOOL_G1B_ONLY").ok();
    for spec in &specs {
        if only.as_deref().is_some_and(|o| o != spec.label) {
            continue;
        }
        let Ok(sizes) = original_sizes(&home, &spec.path) else {
            eprintln!("preflight {} skipped at sizes", spec.label);
            continue;
        };
        let rec = repo_arm(&Run {
            spec,
            pair: 0,
            position: 0,
            arm: "plain",
            sizes,
            scratch_home: &home,
            private: &private,
            caches: &caches,
            preflight: true,
            n: env_usize("TREEPOOL_G1B_PREFLIGHT_N", 2),
            width: 1,
        });
        let mib = |v: &Value| v.as_f64().map(|b| (b / MIB as f64 * 10.0).round() / 10.0);
        let st = &rec["stages"];
        eprintln!(
            "preflight {} valid={} skipped={} failed={} network={} created_mib={:?} installed_mib={:?} built_mib={:?} reverted_mib={:?} tracked_files={} tracked_mib={:?}",
            spec.label,
            rec["valid"],
            rec["skipped"],
            rec["failed"],
            rec["network_used"],
            mib(&st["created"]["cost_bytes"]),
            mib(&st["installed"]["cost_bytes"]),
            mib(&st["built"]["cost_bytes"]),
            mib(&st["reverted"]["cost_bytes"]),
            rec["tracked_files"],
            mib(&rec["tracked_bytes"]),
        );
        if let Some(out) = out_dir() {
            append_jsonl(&out, "preflight.jsonl", &rec);
        }
    }
    fs::remove_dir_all(&home).ok();
}

#[test]
#[ignore = "measurement: reads the owner's repository map (outside Git); see the module comment"]
fn record_g1b() {
    let Some(dir) = out_dir() else {
        eprintln!("TREEPOOL_G1B_OUT is not set: nothing to write");
        return;
    };
    let (specs, private, home, caches) = setup();
    let pairs = env_usize("TREEPOOL_G1B_PAIRS", 3);
    let width = env_usize("TREEPOOL_G1B_WIDTH", 3);
    let only = std::env::var("TREEPOOL_G1B_ONLY").ok();
    append_jsonl(
        &dir,
        "host.jsonl",
        &json!({"kind": "line4b", "repos": specs.len(), "pairs": pairs, "host": host_record(),
                "cache_variables": caches.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>()}),
    );
    for spec in &specs {
        if only.as_deref().is_some_and(|o| o != spec.label) {
            continue;
        }
        let Ok(sizes) = original_sizes(&home, &spec.path) else {
            let rec = json!({"line": "4b", "label": spec.label, "class": spec.class,
                             "skipped": true, "stage": "sizes"});
            append_jsonl(&dir, "line4b.jsonl", &rec);
            continue;
        };
        let start = env_usize("TREEPOOL_G1B_FIRST_PAIR", 0);
        for pair in start..start + pairs {
            let arms = match ArmOrder::for_pair(pair) {
                ArmOrder::OracleFirst => ["plain", "clone"],
                ArmOrder::SubjectFirst => ["clone", "plain"],
            };
            for (position, arm) in arms.iter().enumerate() {
                let rec = repo_arm(&Run {
                    spec,
                    pair,
                    position,
                    arm,
                    sizes,
                    scratch_home: &home,
                    private: &private,
                    caches: &caches,
                    preflight: false,
                    n: spec.n,
                    width,
                });
                eprintln!(
                    "line4b {} pair={pair} arm={arm} skipped={} valid={} failed={} created={:?} reverted={:?} load1={:?}",
                    spec.label,
                    rec["skipped"],
                    rec["valid"],
                    rec["failed"],
                    rec["stages"]["created"]["cost_bytes"],
                    rec["stages"]["reverted"]["cost_bytes"],
                    rec["load1_before"]
                );
                append_jsonl(&dir, "line4b.jsonl", &rec);
            }
        }
    }
    fs::remove_dir_all(&home).ok();
}
