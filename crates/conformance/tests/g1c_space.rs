//! Gate 1c, T0: same-volume store and seed-clone measurement (Tier B plan,
//! `docs/design/tier-b-dependency-sharing.md` section 7, item T0).
//!
//! Copied from [`g1b_space.rs`] (never edited in place), which was copied from
//! [`g1_space.rs`]. Measurement only: no production code, no frozen file.
//!
//! # What this file measures
//!
//! * **(a) pnpm, store on the same volume.** The G1b pnpm repositories again,
//!   both arms (plain Git and the clone arm), the S6 workload of G1b, but the
//!   package-manager **store and caches live inside the disposable image**,
//!   filled by **one** network fetch of lockfile-pinned packages per repository
//!   per image (owner approval O5 option (i), 2026-12-07, extending the G1b /
//!   S93 allowance). Nothing else uses the network: installs and builds run
//!   frozen, lifecycle scripts off, under a per-process `sandbox-exec` profile
//!   that denies every outbound connection except to loopback, with a throwaway
//!   `HOME`, no sudo, no global configuration or cache change.
//! * **(b) npm and yarn classic, seed-clone arm.** A source checkout is
//!   installed once (the one fetch, caches in the image). Plain arm: every
//!   added worktree installs from the lockfile. Seed arm: the installed
//!   `node_modules` is captured with libc `clonefile` into
//!   `<git common dir>/treepool/deps/seeds/<key>/` and cloned into each added
//!   worktree through a staging directory and an exclusive rename; the package
//!   manager's own offline check runs on every clone. Bytes (free-space delta of
//!   the image) **and** time of capture and clone are recorded with the load
//!   average of every phase. Every check of design section 3 that a seed clone
//!   can be tested for without production code is evaluated here (C1a, C1b,
//!   C1c, C2a, C2b, C2c, C3b, C4a); the rest belong to later items.
//! * **(c) the scripts rule** (design section 4.5): a tree is refused if any
//!   installed package declares `install`, `preinstall` or `postinstall`, or
//!   ships a `binding.gyp` (which npm treats as an implicit install script).
//!   [`scan_scripts`] applies it to an installed tree; [`lockfile_install_scripts`]
//!   to an npm lockfile (`hasInstallScript`).
//!
//! # Data rules
//!
//! Repositories come from a map file kept **outside Git**
//! (`TREEPOOL_G1C_REPOS`, tab separated: label, class, path, package manager,
//! worktrees, build command, edit-path prefix or `-`, projected MiB per
//! worktree, bin directories to put first on `PATH` or `-`, kind, subdirectory
//! or `-`). Census repositories are R-labelled; command output goes to a private
//! directory outside Git (`TREEPOOL_G1C_PRIVATE`) that the operator deletes. Raw
//! records carry labels, classes and aggregates only. Public repositories may be
//! named by the operator in the documentation, never by this harness.
//!
//! ```text
//! TREEPOOL_G1C_REPOS=/outside/git/map.tsv TREEPOOL_G1C_PRIVATE=/outside/git/private \
//!   TREEPOOL_G1C_OUT=$PWD/docs/gates/data/g1c/t0 TREEPOOL_G1C_ONLY=P1 \
//!   nice -n 10 cargo test --release -p treepool-conformance --test g1c_space \
//!   record_g1c_seed -- --ignored --nocapture --test-threads=1
//! ```
//!
//! **Timing.** The machine is shared. Every phase records the one-minute load
//! average before and after; a time is `claimable` only when both were below 4,
//! otherwise it is `noisy`. Space numbers are free-space deltas and do not
//! depend on load.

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

// ---------------------------------------------------------------------------
// Environment
// ---------------------------------------------------------------------------

fn out_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("TREEPOOL_G1C_OUT")?);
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
        .env("GIT_AUTHOR_NAME", "Treepool G1c")
        .env("GIT_AUTHOR_EMAIL", "g1c@example.invalid")
        .env("GIT_COMMITTER_NAME", "Treepool G1c")
        .env("GIT_COMMITTER_EMAIL", "g1c@example.invalid")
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
            let tmp = file.with_extension("g1csave");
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
// SHA-256 (harness-local; the conformance crate has no hashing dependency)
// ---------------------------------------------------------------------------

const K256: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

struct Sha256 {
    h: [u32; 8],
    buf: Vec<u8>,
    len: u64,
}

impl Sha256 {
    fn new() -> Self {
        Self {
            h: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buf: Vec::with_capacity(64),
            len: 0,
        }
    }

    fn block(&mut self, b: &[u8]) {
        let mut w = [0u32; 64];
        for (i, c) in b.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([c[0], c[1], c[2], c[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut v = self.h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K256[i])
                .wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v[7] = v[6];
            v[6] = v[5];
            v[5] = v[4];
            v[4] = v[3].wrapping_add(t1);
            v[3] = v[2];
            v[2] = v[1];
            v[1] = v[0];
            v[0] = t1.wrapping_add(t2);
        }
        for (h, x) in self.h.iter_mut().zip(v) {
            *h = h.wrapping_add(x);
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.len += data.len() as u64;
        if !self.buf.is_empty() {
            let need = 64 - self.buf.len();
            let take = need.min(data.len());
            self.buf.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.buf.len() == 64 {
                let b = std::mem::take(&mut self.buf);
                self.block(&b);
            }
        }
        while data.len() >= 64 {
            self.block(&data[..64]);
            data = &data[64..];
        }
        self.buf.extend_from_slice(data);
    }

    fn finish_hex(mut self) -> String {
        let bits = self.len * 8;
        let mut pad = vec![0x80u8];
        while (self.buf.len() + pad.len()) % 64 != 56 {
            pad.push(0);
        }
        pad.extend_from_slice(&bits.to_be_bytes());
        let total = self.len;
        self.update(&pad);
        self.len = total;
        self.h.iter().map(|x| format!("{x:08x}")).collect()
    }
}

fn sha256_hex(data: &[u8]) -> String {
    let mut s = Sha256::new();
    s.update(data);
    s.finish_hex()
}

fn sha256_file(path: &Path) -> Option<String> {
    use std::io::Read as _;
    let mut f = fs::File::open(path).ok()?;
    let mut s = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        s.update(&buf[..n]);
    }
    Some(s.finish_hex())
}

// ---------------------------------------------------------------------------
// Tree identity: shape (path, kind, mode, size, link target) and content
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    rel: String,
    kind: char,
    mode: u32,
    size: u64,
    link: String,
    hash: String,
}

/// Every entry under `root` (not `root` itself), sorted by relative path;
/// symlinks are never followed. With `content`, regular files carry a SHA-256.
fn walk_tree(root: &Path, content: bool) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(m) = fs::symlink_metadata(&p) else {
                continue;
            };
            let rel = p
                .strip_prefix(root)
                .map(|r| r.to_string_lossy().into_owned())
                .unwrap_or_default();
            let ft = m.file_type();
            if ft.is_dir() {
                out.push(Entry {
                    rel,
                    kind: 'd',
                    mode: m.mode() & 0o7777,
                    size: 0,
                    link: String::new(),
                    hash: String::new(),
                });
                stack.push(p);
            } else if ft.is_symlink() {
                out.push(Entry {
                    rel,
                    kind: 'l',
                    mode: 0,
                    size: m.len(),
                    link: fs::read_link(&p)
                        .map(|t| t.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    hash: String::new(),
                });
            } else if ft.is_file() {
                let hash = if content {
                    sha256_file(&p).unwrap_or_else(|| "unreadable".into())
                } else {
                    String::new()
                };
                out.push(Entry {
                    rel,
                    kind: 'f',
                    mode: m.mode() & 0o7777,
                    size: m.len(),
                    link: String::new(),
                    hash,
                });
            } else {
                out.push(Entry {
                    rel,
                    kind: 'o',
                    mode: 0,
                    size: 0,
                    link: String::new(),
                    hash: String::new(),
                });
            }
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    out
}

/// One digest over the entries. `content` adds the file hashes.
fn tree_digest(entries: &[Entry], content: bool) -> String {
    let mut s = Sha256::new();
    for e in entries {
        let line = if content {
            format!(
                "{}\0{}\0{}\0{}\0{}\0{}\n",
                e.rel, e.kind, e.mode, e.size, e.link, e.hash
            )
        } else {
            format!(
                "{}\0{}\0{}\0{}\0{}\n",
                e.rel, e.kind, e.mode, e.size, e.link
            )
        };
        s.update(line.as_bytes());
    }
    s.finish_hex()
}

/// Number of paths that are in only one tree or differ. With `content`, a
/// differing file hash counts.
fn count_diff(a: &[Entry], b: &[Entry], content: bool) -> usize {
    let (mut i, mut j, mut diff) = (0, 0, 0);
    while i < a.len() || j < b.len() {
        match (a.get(i), b.get(j)) {
            (Some(x), Some(y)) if x.rel == y.rel => {
                let same = x.kind == y.kind
                    && x.mode == y.mode
                    && x.size == y.size
                    && x.link == y.link
                    && (!content || x.hash == y.hash);
                if !same {
                    diff += 1;
                }
                i += 1;
                j += 1;
            }
            (Some(x), Some(y)) if x.rel < y.rel => {
                diff += 1;
                i += 1;
                let _ = y;
            }
            (Some(_), None) => {
                diff += 1;
                i += 1;
            }
            _ => {
                diff += 1;
                j += 1;
            }
        }
    }
    diff
}

fn dir_shape(path: &Path) -> String {
    tree_digest(&walk_tree(path, false), false)
}

// ---------------------------------------------------------------------------
// The seed key (the spike's key, as a harness-local function)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
struct KeyInputs {
    lock_sha256: String,
    pm: String,
    pm_version: String,
    node_version: String,
    platform: String,
    arch: String,
    scripts_policy: String,
    workspace: Vec<String>,
    configs: Vec<(String, String)>,
}

impl KeyInputs {
    fn hex(&self) -> String {
        let mut s = String::new();
        s.push_str(&format!(
            "lock={}\npm={}\npmv={}\nnode={}\nplat={}\narch={}\nscripts={}\n",
            self.lock_sha256,
            self.pm,
            self.pm_version,
            self.node_version,
            self.platform,
            self.arch,
            self.scripts_policy
        ));
        let mut w = self.workspace.clone();
        w.sort();
        for p in w {
            s.push_str(&format!("ws={p}\n"));
        }
        for (k, v) in &self.configs {
            s.push_str(&format!("cfg:{k}={v}\n"));
        }
        sha256_hex(s.as_bytes())
    }
}

/// The key of a worktree, from the **worktree's own** files and the tools on
/// the cleaned `PATH`. `None` when there is no single lockfile of the manager.
fn key_of(ctx: &Ctx, pm: Pm, wt: &Path, subdir: &str, home: &Path) -> Option<KeyInputs> {
    let base = if subdir.is_empty() {
        wt.to_path_buf()
    } else {
        wt.join(subdir)
    };
    let lock_names: &[&str] = match pm {
        Pm::Npm => &["package-lock.json", "npm-shrinkwrap.json"],
        Pm::Yarn => &["yarn.lock"],
        _ => return None,
    };
    let found: Vec<PathBuf> = lock_names
        .iter()
        .map(|n| base.join(n))
        .filter(|p| p.is_file())
        .collect();
    if found.len() != 1 {
        return None;
    }
    let lock_sha256 = sha256_file(&found[0])?;
    // The probes run with their own throwaway HOME and TMPDIR: even
    // `yarn --version` writes a compile cache into TMPDIR.
    let probe = std::env::temp_dir().join(format!(
        "g1c-probe-{}-{}",
        std::process::id(),
        sha256_hex(wt.to_string_lossy().as_bytes())
    ));
    fs::create_dir_all(&probe).ok();
    let version = |argv: &[&str]| -> Option<String> {
        let o = Command::new(argv[0])
            .args(&argv[1..])
            .current_dir(wt)
            .env_clear()
            .envs(tool_env(ctx))
            .env("HOME", &probe)
            .env("TMPDIR", &probe)
            .stdin(Stdio::null())
            .output()
            .ok()?;
        o.status
            .success()
            .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let pm_version = version(&[pm.label(), "--version"]);
    let node_version = version(&["node", "--version"]);
    fs::remove_dir_all(&probe).ok();
    let (pm_version, node_version) = (pm_version?, node_version?);
    let listed = git_run(home, wt, &["ls-files", "-z"]).ok()?;
    let mut workspace: Vec<String> = listed
        .split('\0')
        .filter(|p| {
            p.rsplit('/').next() == Some("package.json")
                && !p.split('/').any(|c| c == "node_modules")
        })
        .map(str::to_string)
        .collect();
    workspace.sort();
    let configs = [".npmrc", ".yarnrc", ".nvmrc", ".node-version"]
        .iter()
        .map(|n| {
            let h = sha256_file(&wt.join(n))
                .map(|h| h[..16].to_string())
                .unwrap_or_else(|| "-".into());
            ((*n).to_string(), h)
        })
        .collect();
    Some(KeyInputs {
        lock_sha256,
        pm: pm.label().into(),
        pm_version,
        node_version,
        platform: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        scripts_policy: "off".into(),
        workspace,
        configs,
    })
}

// ---------------------------------------------------------------------------
// The scripts rule (design 4.5)
// ---------------------------------------------------------------------------

/// The two packages whose install scripts the owner allows (O2, answered
/// 2026-12-08: "allow fsevents and esbuild scripts for the seed-clone re-run").
/// Every other package that declares an install script is still refused.
const ALLOWED_SCRIPT_PACKAGES: [&str; 2] = ["esbuild", "fsevents"];

fn is_allowed_script_package(name: &str) -> bool {
    ALLOWED_SCRIPT_PACKAGES.contains(&name)
}

#[derive(Default, Debug, PartialEq, Eq)]
struct ScriptScan {
    packages: u64,
    /// Packages that declare `install`, `preinstall` or `postinstall`.
    with_install_script: u64,
    /// Packages that ship a `binding.gyp` (npm runs `node-gyp rebuild`).
    with_gyp: u64,
    /// Packages refused by either (the T0 rule).
    refused: u64,
    /// Of those, the packages that are not on the allow-list (the NC-G2
    /// policy refuses a tree when this is above zero).
    refused_other: u64,
    /// The allow-listed packages found with a script or a `binding.gyp`.
    allowed: std::collections::BTreeSet<String>,
}

impl ScriptScan {
    /// The T0 rule: the tree is refused if any package is.
    fn refuses(&self) -> bool {
        self.refused > 0
    }

    /// The NC-G2 policy: refused if any package outside the allow-list is.
    fn policy_refuses(&self) -> bool {
        self.refused_other > 0
    }
}

/// The package name of an installed directory: its directory name, with the
/// scope when the parent is `@scope`. Equal to the `name` field or it is not
/// trusted (an alias or a lookalike never reaches the allow-list).
fn installed_name(p: &Path, json: Option<&Value>) -> Option<String> {
    let dir = p.file_name()?.to_string_lossy().into_owned();
    let parent = p.parent()?.file_name()?.to_string_lossy().into_owned();
    let by_dir = if parent.starts_with('@') {
        format!("{parent}/{dir}")
    } else {
        dir
    };
    (json?["name"].as_str() == Some(by_dir.as_str())).then_some(by_dir)
}

fn scan_package(p: &Path, out: &mut ScriptScan) {
    let Ok(m) = fs::symlink_metadata(p) else {
        return;
    };
    if !m.is_dir() {
        return;
    }
    out.packages += 1;
    let json = fs::read_to_string(p.join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let script = json.as_ref().is_some_and(|j| {
        ["install", "preinstall", "postinstall"]
            .iter()
            .any(|k| j["scripts"].get(*k).is_some_and(|v| v.is_string()))
    });
    let gyp = p.join("binding.gyp").is_file();
    out.with_install_script += u64::from(script);
    out.with_gyp += u64::from(gyp);
    if script || gyp {
        out.refused += 1;
        match installed_name(p, json.as_ref()).filter(|n| is_allowed_script_package(n)) {
            Some(n) => {
                out.allowed.insert(n);
            }
            None => out.refused_other += 1,
        }
    }
    scan_modules(&p.join("node_modules"), out);
}

fn scan_modules(nm: &Path, out: &mut ScriptScan) {
    let Ok(rd) = fs::read_dir(nm) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        if name.starts_with('@') {
            if let Ok(inner) = fs::read_dir(e.path()) {
                for i in inner.flatten() {
                    scan_package(&i.path(), out);
                }
            }
        } else {
            scan_package(&e.path(), out);
        }
    }
}

/// Applies the scripts rule to an installed `node_modules` directory.
fn scan_scripts(nm: &Path) -> ScriptScan {
    let mut out = ScriptScan::default();
    scan_modules(nm, &mut out);
    out
}

/// `(packages, packages marked hasInstallScript)` of an npm lockfile of
/// version 2 or 3; `None` for version 1 or text that is not a lockfile.
fn lockfile_install_scripts(text: &str) -> Option<(u64, u64)> {
    let j: Value = serde_json::from_str(text).ok()?;
    let pk = j.get("packages")?.as_object()?;
    let total = pk.keys().filter(|k| !k.is_empty()).count() as u64;
    let with = pk
        .iter()
        .filter(|(k, v)| !k.is_empty() && v["hasInstallScript"].as_bool() == Some(true))
        .count() as u64;
    Some((total, with))
}

/// The NC-G2 policy applied to an npm lockfile of version 2 or 3.
#[derive(Default, Debug, PartialEq, Eq)]
struct LockScan {
    total: u64,
    /// Packages marked `hasInstallScript`.
    with_script: u64,
    /// Of those, the ones that are not on the allow-list.
    other: u64,
    allowed: std::collections::BTreeSet<String>,
}

/// `None` for version 1 or text that is not a lockfile. An entry is
/// allow-listed only if the last path component of its key is on the list and
/// its `name` field, when there is one, says the same.
fn lockfile_script_policy(text: &str) -> Option<LockScan> {
    let j: Value = serde_json::from_str(text).ok()?;
    let pk = j.get("packages")?.as_object()?;
    let mut out = LockScan::default();
    for (k, v) in pk.iter().filter(|(k, _)| !k.is_empty()) {
        out.total += 1;
        if v["hasInstallScript"].as_bool() != Some(true) {
            continue;
        }
        out.with_script += 1;
        let by_key = k.rsplit("node_modules/").next().unwrap_or("");
        let named = v["name"].as_str().is_none_or(|n| n == by_key);
        if named && is_allowed_script_package(by_key) {
            out.allowed.insert(by_key.to_string());
        } else {
            out.other += 1;
        }
    }
    Some(out)
}

/// Keys of every package directory (or link) under a `node_modules`, written
/// as an npm lockfile writes them: `node_modules/a`, `node_modules/@s/b`,
/// `node_modules/a/node_modules/c`.
fn installed_package_keys(nm: &Path, prefix: &str, out: &mut std::collections::BTreeSet<String>) {
    let Ok(rd) = fs::read_dir(nm) else { return };
    let mut one = |dir_name: &str, p: &Path| {
        let key = format!("{prefix}{dir_name}");
        out.insert(key.clone());
        if fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()) {
            installed_package_keys(
                &p.join("node_modules"),
                &format!("{key}/node_modules/"),
                out,
            );
        }
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        if name.starts_with('@') {
            if let Ok(inner) = fs::read_dir(e.path()) {
                for i in inner.flatten() {
                    let n = format!("{name}/{}", i.file_name().to_string_lossy());
                    one(&n, &i.path());
                }
            }
        } else {
            one(&name, &e.path());
        }
    }
}

/// Tadpole's lockfile-against-tree verifier (NC-G1): reads the lockfile text
/// and the `node_modules` of `dir` and counts, never names: lockfile entries
/// whose directory is missing (`missing`, or `missing_optional` for optional
/// ones that this platform skips), installed versions that differ from the
/// lockfile's, and installed packages the lockfile does not list. Read only.
/// `None` when there is no version 2 or 3 lockfile to compare with.
fn verify_lockfile_against_tree(lock_text: &str, dir: &Path) -> Option<Value> {
    let j: Value = serde_json::from_str(lock_text).ok()?;
    let pk = j.get("packages")?.as_object()?;
    let (mut checked, mut missing, mut missing_optional, mut mismatch) = (0u64, 0u64, 0u64, 0u64);
    let mut listed: std::collections::BTreeSet<String> = Default::default();
    for (k, v) in pk {
        // Keys of installed packages carry a `node_modules/` component;
        // workspace sources and the root do not.
        if !(k.starts_with("node_modules/") || k.contains("/node_modules/")) {
            continue;
        }
        if k.starts_with("node_modules/") {
            listed.insert(k.clone());
        }
        checked += 1;
        let at = dir.join(k);
        if fs::symlink_metadata(&at).is_err() {
            if v["optional"].as_bool() == Some(true) {
                missing_optional += 1;
            } else {
                missing += 1;
            }
            continue;
        }
        if v["link"].as_bool() == Some(true) {
            continue;
        }
        if let Some(want) = v["version"].as_str() {
            let have = fs::read_to_string(at.join("package.json"))
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .and_then(|p| p["version"].as_str().map(str::to_string));
            if have.as_deref() != Some(want) {
                mismatch += 1;
            }
        }
    }
    let mut installed = Default::default();
    installed_package_keys(&dir.join("node_modules"), "node_modules/", &mut installed);
    let extraneous = installed.difference(&listed).count() as u64;
    Some(json!({
        "packages_in_lockfile": pk.len().saturating_sub(1),
        "checked": checked,
        "missing": missing,
        "missing_optional": missing_optional,
        "version_mismatch": mismatch,
        "extraneous": extraneous,
        "clean": missing == 0 && mismatch == 0 && extraneous == 0,
    }))
}

/// The one command that runs the allow-listed install scripts: `npm rebuild`
/// of exactly the named packages, offline. A name outside the allow-list is
/// dropped before it reaches a command line.
fn allowed_rebuild_argv(names: &[String]) -> Vec<String> {
    let mut v = svec(&["npm", "rebuild", "--offline", "--no-audit", "--no-fund"]);
    v.extend(
        names
            .iter()
            .filter(|n| is_allowed_script_package(n))
            .cloned(),
    );
    v
}

// ---------------------------------------------------------------------------
// The package manager's own offline check, and its verdict
// ---------------------------------------------------------------------------

/// A verdict as aggregate counts: exit status and the fixed keywords of the
/// design (section 4.4). No line of output is kept.
fn parse_verdict(exit: i32, text: &str) -> Value {
    let count = |needle: &str| text.matches(needle).count();
    let lines = |prefix: &str| {
        text.lines()
            .filter(|l| l.trim_start().starts_with(prefix))
            .count()
    };
    json!({
        "exit": exit,
        "missing": count("missing:"),
        "invalid": count("invalid:"),
        "extraneous": count("extraneous"),
        "elsproblems": count("ELSPROBLEMS"),
        "up_to_date": text.contains("up to date"),
        "add": lines("add "),
        "remove": lines("remove "),
        "change": lines("change "),
        "yarn_error_lines": lines("error "),
        "yarn_success": text.contains("success"),
    })
}

/// Host-home paths whose read or write the package-manager check must not
/// need (design C4a). Built from the real `HOME`, used only as a runtime
/// sandbox profile, never stored.
fn denied_profile(real_home: &Path) -> String {
    let mut p = String::from(SANDBOX_PROFILE);
    for sub in [
        ".npm",
        ".cache",
        ".yarn",
        ".yarnrc",
        ".npmrc",
        ".config",
        "Library/Caches",
        "Library/pnpm",
    ] {
        p.push_str(&format!(
            "(deny file-read* file-write* (subpath \"{}\"))",
            real_home.join(sub).display()
        ));
    }
    p
}

/// One command under an explicit sandbox profile (`None`: no sandbox).
fn run_profiled(ctx: &Ctx, argv: &[String], cwd: &Path, log: &str, profile: Option<&str>) -> i32 {
    let Ok(out) = fs::File::create(ctx.private.join(log)) else {
        return -1;
    };
    let Ok(err) = out.try_clone() else {
        return -1;
    };
    let mut cmd = match profile {
        Some(p) => {
            let mut c = Command::new("sandbox-exec");
            c.args(["-p", p]).args(argv);
            c
        }
        None => {
            let mut c = Command::new(&argv[0]);
            c.args(&argv[1..]);
            c
        }
    };
    cmd.current_dir(cwd)
        .env_clear()
        .envs(tool_env(ctx))
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    cmd.status().ok().and_then(|s| s.code()).unwrap_or(-1)
}

fn svec(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| (*s).to_string()).collect()
}

/// The check commands of design 4.4 for a package manager.
fn check_commands(pm: Pm) -> Vec<Vec<String>> {
    match pm {
        // NC-G1: `npm ls` alone. `npm install --dry-run` is not read-only
        // (it rewrote `.package-lock.json` on P4) and is not run.
        Pm::Npm => vec![svec(&["npm", "ls", "--all", "--offline"])],
        Pm::Yarn => vec![svec(&["yarn", "check", "--integrity"])],
        _ => vec![],
    }
}

/// Runs the checks in `dir` with a cleaned environment, a throwaway `HOME`
/// and cache, offline, under the profile that denies the real caches. The
/// verdict is the list of per-command verdicts.
/// The verdicts, and per command whether the command changed the tree (shape
/// or the hidden lockfile's mtime): the design requires the check to be read
/// only (C2b), which is a claim to test, not to assume.
fn pm_check(ctx: &Ctx, pm: Pm, dir: &Path, tag: &str, profile: &str) -> (Value, Value) {
    let scratch = ctx.tmp.join(format!("chk-{tag}"));
    fs::create_dir_all(scratch.join("home")).ok();
    fs::create_dir_all(scratch.join("tmp")).ok();
    let cache = scratch.join("cache");
    fs::create_dir_all(&cache).ok();
    let chk = Ctx {
        home: scratch.join("home"),
        tmp: scratch.join("tmp"),
        caches: vec![
            (
                "npm_config_cache".into(),
                cache.to_string_lossy().into_owned(),
            ),
            (
                "YARN_CACHE_FOLDER".into(),
                cache.to_string_lossy().into_owned(),
            ),
            ("npm_config_offline".into(), "true".into()),
        ],
        pm_bin: ctx.pm_bin.clone(),
        private: ctx.private.clone(),
    };
    let mut verdicts = Vec::new();
    let mut changes = Vec::new();
    let nm = dir.join("node_modules");
    let commands: Vec<Vec<String>> = check_commands(pm);
    for (i, argv) in commands.iter().enumerate() {
        let log = format!("check-{tag}-{i}.log");
        let shape_before = dir_shape(&nm);
        let lock_before = mtime_nsec(&nm.join(".package-lock.json"));
        let lock_size_before = fs::metadata(nm.join(".package-lock.json"))
            .map(|m| m.len())
            .ok();
        let (code, t_cmd) = timed(|| run_profiled(&chk, argv, dir, &log, Some(profile)));
        let text = fs::read_to_string(ctx.private.join(&log)).unwrap_or_default();
        verdicts.push(parse_verdict(code, &text));
        changes.push(json!({
            "command": i,
            "time_command_only": t_cmd,
            "shape_changed": dir_shape(&nm) != shape_before,
            "hidden_lockfile_mtime_changed": mtime_nsec(&nm.join(".package-lock.json")) != lock_before,
            "hidden_lockfile_size_before": lock_size_before,
            "hidden_lockfile_size_after": fs::metadata(nm.join(".package-lock.json")).map(|m| m.len()).ok(),
        }));
    }
    // NC-G1: Tadpole's own lockfile-against-tree verifier (npm). It reads the
    // lockfile and the tree and writes nothing; its counts are part of the
    // verdict, so a clone must give the same counts as the source.
    if pm == Pm::Npm {
        let shape_before = dir_shape(&nm);
        let lock_before = mtime_nsec(&nm.join(".package-lock.json"));
        let (v, t_cmd) = timed(|| {
            fs::read_to_string(dir.join("package-lock.json"))
                .ok()
                .and_then(|t| verify_lockfile_against_tree(&t, dir))
        });
        verdicts.push(json!({"lockfile_verifier": v}));
        changes.push(json!({
            "command": "lockfile_verifier",
            "time_command_only": t_cmd,
            "shape_changed": dir_shape(&nm) != shape_before,
            "hidden_lockfile_mtime_changed": mtime_nsec(&nm.join(".package-lock.json")) != lock_before,
        }));
    }
    fs::remove_dir_all(&scratch).ok();
    (Value::Array(verdicts), Value::Array(changes))
}

/// NC-G2: run the install scripts of the allow-listed packages that the tree
/// has, and nothing else, by `npm rebuild` of those names, offline, inside the
/// per-process sandbox profile (no network) with the real caches denied.
/// Records what they produced: the exit status, the entries that changed
/// anywhere in the tree and, for the allow-listed packages themselves, the
/// files added or changed with their sizes. No script text, no census name.
fn allowed_scripts_step(ctx: &Ctx, dir: &Path, tag: &str, profile: &str) -> Value {
    let nm = dir.join("node_modules");
    let scan = scan_scripts(&nm);
    let names: Vec<String> = scan.allowed.iter().cloned().collect();
    if names.is_empty() {
        return json!({"ran": false, "packages": []});
    }
    let before = walk_tree(&nm, true);
    let argv = allowed_rebuild_argv(&names);
    let (code, t) = timed(|| {
        run_profiled(
            ctx,
            &argv,
            dir,
            &format!("allowed-scripts-{tag}.log"),
            Some(profile),
        )
    });
    let after = walk_tree(&nm, true);
    let in_allowed = |rel: &str| rel.split('/').any(is_allowed_script_package);
    let old: HashMap<&str, &Entry> = before.iter().map(|e| (e.rel.as_str(), e)).collect();
    let mut produced: Vec<Value> = Vec::new();
    for e in &after {
        let same = old.get(e.rel.as_str()).is_some_and(|o| {
            o.kind == e.kind && o.size == e.size && o.hash == e.hash && o.link == e.link
        });
        if !same && e.kind != 'd' && in_allowed(&e.rel) {
            let cut: Vec<&str> = e.rel.rsplit('/').take(2).collect();
            produced.push(json!({
                "what": if old.contains_key(e.rel.as_str()) { "changed" } else { "added" },
                "file": cut.into_iter().rev().collect::<Vec<_>>().join("/"),
                "kind": e.kind.to_string(), "size": e.size, "mode": e.mode,
            }));
        }
    }
    let kept: HashSet<&str> = after.iter().map(|e| e.rel.as_str()).collect();
    let removed = before
        .iter()
        .filter(|e| !kept.contains(e.rel.as_str()))
        .count();
    produced.truncate(24);
    json!({
        "ran": true, "packages": names, "command": argv[1..].join(" "),
        "network": "denied by the sandbox profile", "exit": code, "time": t,
        "entries_before": before.len(), "entries_after": after.len(),
        "entries_differing_anywhere_in_the_tree": count_diff(&before, &after, true),
        "entries_removed": removed,
        "produced_in_allowed_packages_first_24": produced,
    })
}

// ---------------------------------------------------------------------------
// libc clonefile and exclusive rename
// ---------------------------------------------------------------------------

fn cpath(p: &Path) -> std::io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(p.as_os_str().as_bytes())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))
}

/// `clonefile(2)` of a directory (recursive, copy-on-write, on one volume).
fn clone_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    let (s, d) = (cpath(src)?, cpath(dst)?);
    // SAFETY: both are valid NUL-terminated C strings for the call.
    let rc = unsafe { libc::clonefile(s.as_ptr(), d.as_ptr(), 0) };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// `renamex_np(from, to, RENAME_EXCL)`: atomic, fails if `to` exists.
fn rename_excl(from: &Path, to: &Path) -> std::io::Result<()> {
    let (f, t) = (cpath(from)?, cpath(to)?);
    // SAFETY: both are valid NUL-terminated C strings for the call.
    let rc = unsafe { libc::renamex_np(f.as_ptr(), t.as_ptr(), libc::RENAME_EXCL) };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

// ---------------------------------------------------------------------------
// Rules of the plan, as functions
// ---------------------------------------------------------------------------

/// Saving of the seed arm against the plain arm, in the dependency bytes that
/// the added worktrees cost (free-space deltas). `None` if plain cost nothing.
fn saving(plain_cost: i64, seed_cost: i64) -> Option<f64> {
    reduction(plain_cost, seed_cost)
}

/// A time is quotable only if the load average was below 4 at both ends.
fn claimable(before: Option<f64>, after: Option<f64>) -> bool {
    matches!((before, after), (Some(a), Some(b)) if a < 4.0 && b < 4.0)
}

/// One repository that passed the scripts rule and was run through the seed
/// arm.
struct Qualifying {
    saving: f64,
    invisible: bool,
}

/// The pre-registered go rule of design section 7, item T0, read literally:
/// **go** if at least 2 qualifying repositories save at least 50% of their
/// dependency bytes and no qualifying repository fails an invisibility check.
fn go_rule(runs: &[Qualifying]) -> bool {
    let saving_enough = runs.iter().filter(|r| r.saving >= 0.5).count();
    saving_enough >= 2 && runs.iter().all(|r| r.invisible)
}

/// For npm: the lockfile verifier's `clean` flag in a verdict (every other
/// package manager has no such verifier and is clean by definition).
fn verifier_is_clean(pm: Pm, verdict: &Value) -> bool {
    pm != Pm::Npm
        || verdict.as_array().is_some_and(|a| {
            a.iter()
                .any(|v| v["lockfile_verifier"]["clean"].as_bool() == Some(true))
        })
}

/// C2b, per command: no check command (the package manager's or the
/// verifier) changed the tree's shape or the hidden lockfile's mtime, on the
/// source or on any clone.
fn no_check_changed_anything(source: &Value, clones: &[Value]) -> bool {
    let clean = |changes: &Value| {
        changes.as_array().is_some_and(|a| {
            a.iter().all(|c| {
                c["shape_changed"].as_bool() == Some(false)
                    && c["hidden_lockfile_mtime_changed"].as_bool() == Some(false)
            })
        })
    };
    clean(source) && clones.iter().all(|c| clean(&c["check_changes"]))
}

fn timed<T>(f: impl FnOnce() -> T) -> (T, Value) {
    let before = load1();
    let t = Instant::now();
    let v = f();
    let ms_taken = ms(t.elapsed());
    let after = load1();
    (
        v,
        json!({"ms": ms_taken, "load1_before": before, "load1_after": after,
               "claimable": claimable(before, after)}),
    )
}

// ---------------------------------------------------------------------------
// The private map
// ---------------------------------------------------------------------------

/// What a map row is run as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// (a) pnpm, S6 workload, store and caches inside the image.
    PnpmStore,
    /// (b) npm or yarn classic, plain arm against seed-clone arm.
    Seed,
    /// (c) install once, apply the scripts rule to the installed tree.
    Scan,
}

impl Kind {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "pnpm-store" => Some(Self::PnpmStore),
            "seed" => Some(Self::Seed),
            "scan" => Some(Self::Scan),
            _ => None,
        }
    }
}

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
    /// Directories (colon separated) put first on `PATH`, or none.
    pm_bin: Option<PathBuf>,
    kind: Kind,
    /// The directory of the lockfile inside a worktree (empty: the root).
    subdir: String,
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
                .filter(|w| *w != "-")
                .map(str::to_string)
                .collect::<Vec<_>>();
            let prefix = p.next()?.trim();
            let proj_mib = p.next()?.trim().parse().ok()?;
            let dash = |s: Option<&str>| {
                s.map(str::trim)
                    .filter(|b| !b.is_empty() && *b != "-")
                    .map(str::to_string)
            };
            let pm_bin = dash(p.next()).map(PathBuf::from);
            let kind = Kind::parse(p.next()?.trim())?;
            let subdir = dash(p.next()).unwrap_or_default();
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
                kind,
                subdir,
            })
        })
        .collect()
}

/// Caches and stores **inside the image** (owner approval O5 option (i)).
fn image_caches(mnt: &Path, pm: Pm) -> Vec<(String, String)> {
    let c = mnt.join("cache");
    let s = |p: &Path| p.to_string_lossy().into_owned();
    let mut v = vec![("npm_config_cache".to_string(), s(&c.join("npm")))];
    match pm {
        Pm::Pnpm => {
            let store = s(&mnt.join("store"));
            v.push(("pnpm_config_store_dir".into(), store.clone()));
            v.push(("npm_config_store_dir".into(), store));
            v.push(("pnpm_config_cache_dir".into(), s(&c.join("pnpm"))));
            v.push(("PNPM_HOME".into(), s(&mnt.join("pnpmhome"))));
        }
        Pm::Yarn => v.push(("YARN_CACHE_FOLDER".into(), s(&c.join("yarn")))),
        _ => {}
    }
    v
}

fn dir_of(wt: &Path, subdir: &str) -> PathBuf {
    if subdir.is_empty() {
        wt.to_path_buf()
    } else {
        wt.join(subdir)
    }
}

/// The one network step per repository per image: pnpm fetches the
/// lockfile-pinned packages into the in-image store; npm and yarn install the
/// source checkout (frozen, scripts off) filling the in-image cache.
fn fetch_argv(pm: Pm) -> Vec<String> {
    match pm {
        Pm::Pnpm => svec(&["pnpm", "fetch"]),
        other => other
            .install_argv(false)
            .into_iter()
            .map(String::from)
            .collect(),
    }
}

struct Img {
    /// Held so the image stays attached for the whole run.
    vol: IsolatedVolume,
    mnt: PathBuf,
    ctx: Ctx,
    src: PathBuf,
    head: String,
    vol_mib: u64,
}

/// A fresh image, the throwaway `HOME` and `TMPDIR`, the in-image caches and a
/// `git clone --local --no-hardlinks` of the original as `src`. `Err` is a
/// finished "skipped" record body.
fn make_image(
    spec: &RepoSpec,
    sizes: (u64, u64, u64),
    slots: usize,
    scratch_home: &Path,
    private: &Path,
) -> Result<Img, Value> {
    let (files, tracked_bytes, git_bytes) = sizes;
    let vol_mib = volume_mib_for(git_bytes, tracked_bytes, files, slots, spec.proj_mib);
    if let Some(free) = host_free(&std::env::temp_dir()) {
        let projected = (tracked_bytes + spec.proj_mib * MIB) * (slots as u64 + 1) + 3 * git_bytes;
        if free < 3 * projected {
            return Err(json!({"skipped": true, "stage": "host-free-space",
                              "host_free": free, "projected_plain": projected}));
        }
    }
    let secrets = [spec.path.to_string_lossy().into_owned()];
    let vol = IsolatedVolume::create(vol_mib).map_err(
        |e| json!({"skipped": true, "stage": "image", "error": scrub(&e.to_string(), &secrets)}),
    )?;
    let mnt = vol.mount_path().to_path_buf();
    let ctx = Ctx {
        home: mnt.join("home"),
        tmp: mnt.join("tmp"),
        caches: image_caches(&mnt, spec.pm),
        pm_bin: spec.pm_bin.clone(),
        private: private.to_path_buf(),
    };
    fs::create_dir_all(&ctx.home).ok();
    fs::create_dir_all(&ctx.tmp).ok();
    for (_, v) in ctx.caches.iter().filter(|(k, _)| !k.starts_with("PNPM")) {
        fs::create_dir_all(v).ok();
    }
    let src = mnt.join("src");
    git_run(
        scratch_home,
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
    .map_err(|_| json!({"skipped": true, "stage": "clone"}))?;
    let head = git_run(scratch_home, &src, &["rev-parse", "HEAD"])
        .map(|h| h.trim().to_string())
        .map_err(|_| json!({"skipped": true, "stage": "head"}))?;
    Ok(Img {
        vol,
        mnt,
        ctx,
        src,
        head,
        vol_mib,
    })
}

/// Whether a path of the image is one the seed clone is allowed to change (the
/// audit of C1c): Tadpole's own directory, Git's bookkeeping for worktrees and
/// the `node_modules` of an added worktree.
fn audit_excluded(rel: &str) -> bool {
    rel.starts_with("src/.git/treepool")
        || rel.starts_with("src/.git/worktrees")
        || rel == "src/.git/index"
        || rel.ends_with(".lock")
        || (rel.starts_with("wt/") && rel.split('/').any(|c| c == "node_modules"))
}

fn audit_entries(mnt: &Path) -> Vec<Entry> {
    walk_tree(mnt, false)
        .into_iter()
        .filter(|e| !audit_excluded(&e.rel))
        .collect()
}

/// Relative paths (cut to three components) of the first entries that are in
/// only one list or differ, at most `limit`.
fn diff_paths(a: &[Entry], b: &[Entry], limit: usize) -> Vec<String> {
    let cut = |r: &str| r.split('/').take(3).collect::<Vec<_>>().join("/");
    let mut out: Vec<String> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while (i < a.len() || j < b.len()) && out.len() < limit {
        match (a.get(i), b.get(j)) {
            (Some(x), Some(y)) if x.rel == y.rel => {
                if x.kind != y.kind || x.mode != y.mode || x.size != y.size || x.link != y.link {
                    out.push(format!("changed {}", cut(&x.rel)));
                }
                i += 1;
                j += 1;
            }
            (Some(x), Some(y)) if x.rel < y.rel => {
                out.push(format!("removed {}", cut(&x.rel)));
                i += 1;
            }
            (Some(x), None) => {
                out.push(format!("removed {}", cut(&x.rel)));
                i += 1;
            }
            (_, Some(y)) => {
                out.push(format!("added {}", cut(&y.rel)));
                j += 1;
            }
            (None, None) => break,
        }
    }
    out.dedup();
    out
}

/// A worktree outside its `node_modules` and `.git`, by content (C1b).
fn outside_digest(wt: &Path) -> String {
    let all: Vec<Entry> = walk_tree(wt, true)
        .into_iter()
        .filter(|e| {
            !e.rel.split('/').any(|c| c == "node_modules")
                && e.rel != ".git"
                && !e.rel.starts_with(".git/")
        })
        .collect();
    tree_digest(&all, true)
}

fn status_of(home: &Path, wt: &Path) -> String {
    git_run(
        home,
        wt,
        &["status", "--porcelain=v2", "--untracked-files=all"],
    )
    .unwrap_or_else(|e| format!("status failed: {e}"))
}

/// The newest modification time under `root`, as seconds ago.
fn newest_age_s(root: &Path) -> Option<f64> {
    let now = std::time::SystemTime::now();
    let mut newest: Option<std::time::SystemTime> = None;
    let mut stack = vec![root.to_path_buf()];
    while let Some(p) = stack.pop() {
        let Ok(m) = fs::symlink_metadata(&p) else {
            continue;
        };
        if let Ok(t) = m.modified() {
            if newest.is_none_or(|n| t > n) {
                newest = Some(t);
            }
        }
        if m.is_dir() {
            if let Ok(rd) = fs::read_dir(&p) {
                stack.extend(rd.flatten().map(|e| e.path()));
            }
        }
    }
    newest
        .and_then(|n| now.duration_since(n).ok())
        .map(|d| d.as_secs_f64())
}

/// Top-level declared dependencies of a package that have no entry in
/// `node_modules`.
fn missing_declared(pkg_dir: &Path) -> Vec<String> {
    let Some(j) = fs::read_to_string(pkg_dir.join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    else {
        return vec!["package.json unreadable".into()];
    };
    let mut miss = Vec::new();
    for sect in ["dependencies", "devDependencies", "optionalDependencies"] {
        if let Some(o) = j[sect].as_object() {
            for name in o.keys() {
                if fs::symlink_metadata(pkg_dir.join("node_modules").join(name)).is_err() {
                    miss.push(name.clone());
                }
            }
        }
    }
    miss.sort();
    miss.dedup();
    miss
}

fn mtime_nsec(p: &Path) -> Option<(i64, i64)> {
    fs::symlink_metadata(p)
        .ok()
        .map(|m| (m.mtime(), m.mtime_nsec()))
}

/// Files (not directories) under a tree, for the extent accounting.
fn files_under(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(p) = stack.pop() {
        let Ok(m) = fs::symlink_metadata(&p) else {
            continue;
        };
        if m.is_dir() {
            if let Ok(rd) = fs::read_dir(&p) {
                stack.extend(rd.flatten().map(|e| e.path()));
            }
        } else if m.is_file() {
            out.push(p);
        }
    }
    out
}

struct SeedRun<'a> {
    spec: &'a RepoSpec,
    pair: usize,
    position: usize,
    arm: &'a str,
    sizes: (u64, u64, u64),
    scratch_home: &'a Path,
    private: &'a Path,
    real_home: &'a Path,
    n: usize,
    /// Run the declared build on a clone and on a fresh install and compare.
    build: bool,
}

/// The files of `wt` that Git does not track and that are not under
/// `node_modules`: build output, by relative path and content.
fn output_files(wt: &Path, tracked: &HashSet<String>) -> Vec<Entry> {
    walk_tree(wt, true)
        .into_iter()
        .filter(|e| {
            e.kind == 'f'
                && !e.rel.split('/').any(|c| c == "node_modules")
                && e.rel != ".git"
                && !e.rel.starts_with(".git/")
                && !tracked.contains(&e.rel)
        })
        .collect()
}

fn seed_arm(r: &SeedRun) -> Value {
    let spec = r.spec;
    let n = r.n;
    let base = json!({
        "line": "1c-t0-b",
        "label": spec.label,
        "class": spec.class,
        "pair": r.pair,
        "position_in_pair": r.position,
        "order": ArmOrder::for_pair(r.pair).label(),
        "arm": r.arm,
        "worktrees": n,
        "pm": spec.pm.label(),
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
    let img = match make_image(spec, r.sizes, n + 3, r.scratch_home, r.private) {
        Ok(i) => i,
        Err(v) => return with(v),
    };
    let (vol, mnt, ctx, src) = (&img.vol, &img.mnt, &img.ctx, &img.src);
    let sub = spec.subdir.as_str();
    let src_dir = dir_of(src, sub);
    let src_nm = src_dir.join("node_modules");
    let profile = denied_profile(r.real_home);

    // The one network step: install the source checkout, frozen, scripts off.
    let (fetch_code, fetch_time) =
        timed(|| run_profiled(ctx, &fetch_argv(spec.pm), &src_dir, "fetch.log", None));
    if fetch_code != 0 {
        return with(
            json!({"skipped": true, "stage": "fetch", "exit": fetch_code,
                           "network_used": true}),
        );
    }
    // NC-G2: the scripts of the allow-listed packages run once on the source
    // install (sandboxed, no network); every other install below does the
    // same, so both arms pay for them alike.
    let scan = scan_scripts(&src_nm);
    let allowed_src = allowed_scripts_step(ctx, &src_dir, "src", &profile);
    let src_entries = walk_tree(&src_nm, true);
    let entry_count = src_entries.len();
    let (src_alloc, src_logical, src_files) = alloc_of(&src_nm, false);
    let tracked = tracked_files(r.scratch_home, src).unwrap_or_default();
    let tracked_rel: HashSet<String> = tracked.iter().map(|(p, _)| p.clone()).collect();
    let ignored = git_run(
        r.scratch_home,
        src,
        &[
            "check-ignore",
            "-q",
            &format!(
                "{}{}node_modules",
                sub,
                if sub.is_empty() { "" } else { "/" }
            ),
        ],
    )
    .is_ok();

    let baseline = settled_free(vol);
    // Created: plain Git worktrees on both arms (this item is about the
    // dependency bytes, not the tracked files).
    let mut made: Vec<PathBuf> = Vec::new();
    for i in 0..n {
        let to = mnt.join("wt").join(format!("w{i}"));
        fs::create_dir_all(to.parent().expect("parent")).ok();
        let req = new_branch(src, &img.head, to.clone(), &format!("g1c-{}-{i}", r.arm));
        if matches!(PlainGit.create_view(&req), Ok(CreateOutcome::Created(_))) {
            made.push(to);
        }
    }
    let created_free = settled_free(vol);
    let dirs: Vec<PathBuf> = made.iter().map(|w| dir_of(w, sub)).collect();
    let load_start = load1();
    let mut rec = json!({
        "skipped": false,
        "entries": entry_count,
        "node_modules_files": src_files,
        "node_modules_logical_bytes": src_logical,
        "node_modules_alloc_bytes": src_alloc,
        "scripts_scan": {"packages": scan.packages, "install_script": scan.with_install_script,
                         "binding_gyp": scan.with_gyp, "refused": scan.refused,
                         "refused_by_rule": scan.refuses(),
                         "refused_other_than_allowed": scan.refused_other,
                         "allowed_packages_with_scripts": scan.allowed,
                         "refused_by_policy": scan.policy_refuses()},
        "allowed_scripts_source": allowed_src,
        "target_ignored_by_git": ignored,
        "created_worktrees": made.len(),
        "network_used": true,
        "network_steps": 1,
        "fetch": fetch_time,
        "image_mib": img.vol_mib,
        "free_baseline": baseline,
        "free_after_create": created_free,
        "load1_start": load_start,
    });

    if r.arm == "plain" {
        let mut installs = Vec::new();
        let mut allowed_runs: Vec<Value> = Vec::new();
        let mut failed = 0;
        for (i, d) in dirs.iter().enumerate() {
            let argv: Vec<String> = spec
                .pm
                .install_argv(true)
                .into_iter()
                .map(String::from)
                .collect();
            let (code, t) = timed(|| {
                run_profiled(
                    ctx,
                    &argv,
                    d,
                    &format!("install-{i}.log"),
                    Some(SANDBOX_PROFILE),
                )
            });
            failed += usize::from(code != 0);
            installs.push(t);
            let step = allowed_scripts_step(ctx, d, &format!("plain{i}"), &profile);
            allowed_runs.push(json!({"ran": step["ran"], "exit": step["exit"],
                "entries_differing": step["entries_differing_anywhere_in_the_tree"]}));
        }
        let installed_free = settled_free(vol);
        let w0_nm = dirs[0].join("node_modules");
        let fresh_vs_src = count_diff(&src_entries, &walk_tree(&w0_nm, true), true);
        rec["install"] = json!({
            "failed": failed,
            "per_worktree": installs,
            "free_after": installed_free,
            "dependency_cost_bytes": created_free as i64 - installed_free as i64,
            "fresh_install_vs_source_differing_entries": fresh_vs_src,
            "allowed_scripts_steps_of_the_added_worktrees": allowed_runs,
        });
        rec["valid"] = json!(failed == 0 && made.len() == n);
        rec["load1_end"] = json!(load1());
        return with(rec);
    }

    // ----- seed arm -----
    let home = r.scratch_home;
    let audit_before = audit_entries(mnt);
    let cache_before = dir_shape(&mnt.join("cache"));
    let status_before: Vec<String> = made.iter().map(|w| status_of(home, w)).collect();
    let outside_before: Vec<String> = made.iter().map(|w| outside_digest(w)).collect();
    let Some(key_src) = key_of(ctx, spec.pm, src, sub, home) else {
        rec["refused"] = json!("no_key");
        rec["valid"] = json!(false);
        return with(rec);
    };
    let key = key_src.hex();
    let deps_dir = src.join(".git/treepool/deps");
    let partial = deps_dir.join("seeds").join(format!("{key}.partial"));
    let seed_final = deps_dir.join("seeds").join(&key);
    let seed_nm_rel = if sub.is_empty() {
        PathBuf::from("node_modules")
    } else {
        Path::new(sub).join("node_modules")
    };
    fs::create_dir_all(partial.join("tree").join(sub)).ok();
    let seed_partial_nm = partial.join("tree").join(&seed_nm_rel);
    let seed_nm = seed_final.join("tree").join(&seed_nm_rel);

    // Capture (design 4.2): the source must have been quiet for 5 s (the
    // spike's setting). The install ended moments ago, so wait it out.
    std::thread::sleep(Duration::from_millis(5500));
    let mt_src = mtime_nsec(&src_nm.join(".package-lock.json"));
    let age = newest_age_s(&src_nm);
    let quiet = age.is_some_and(|a| a >= 5.0);
    let (shape_src_before, t_shape1) = timed(|| dir_shape(&src_nm));
    let (clone_res, t_capture_clone) = timed(|| clone_dir(&src_nm, &seed_partial_nm));
    let (shape_src_after, t_shape2) = timed(|| dir_shape(&src_nm));
    let source_unchanged = shape_src_before == shape_src_after;
    let (seed_entries, t_seed_hash) = timed(|| walk_tree(&seed_partial_nm, true));
    let seed_shape = tree_digest(&seed_entries, false);
    let seed_content = tree_digest(&seed_entries, true);
    let ((verdict_src, changes_src), t_verdict_src) =
        timed(|| pm_check(ctx, spec.pm, &src_dir, "src", &profile));
    let src_unchanged_by_check = dir_shape(&src_nm) == shape_src_after;
    let marker = json!({"key": key, "entries": entry_count, "shape": seed_shape,
                        "content": seed_content, "verdict": verdict_src});
    let published_ok = clone_res.is_ok()
        && fs::rename(&partial, &seed_final).is_ok()
        && fs::write(seed_final.join("marker.json"), marker.to_string()).is_ok();
    let captured_free = settled_free(vol);
    rec["capture"] = json!({
        "ok": published_ok, "quiet_for_5s": quiet, "source_unchanged_by_capture": source_unchanged,
        "source_unchanged_by_its_check": src_unchanged_by_check,
        "source_check_changes": changes_src,
        "entries": seed_entries.len(),
        "idle_age_s": age,
        "time_shape_source_before": t_shape1,
        "time_clone": t_capture_clone,
        "time_shape_source_after": t_shape2,
        "time_hash_seed_shape_and_content": t_seed_hash,
        "time_pm_check_source": t_verdict_src,
        "free_after": captured_free,
        "cost_bytes": created_free as i64 - captured_free as i64,
    });
    if !published_ok {
        rec["valid"] = json!(false);
        return with(rec);
    }

    // Materialize into every added worktree (design 4.3).
    let mut per = Vec::new();
    let mut lock_mtimes = Value::Null;
    let mut check_ok = true;
    let mut shape_unchanged_by_check = true;
    let mut status_equal = true;
    let mut outside_equal = true;
    let mut key_equal = true;
    let mut verdict_equal = true;
    let mut verifier_clean = verifier_is_clean(spec.pm, &verdict_src);
    let mut identical_to_seed = true;
    let mut target_free = true;
    for (i, w) in made.iter().enumerate() {
        let key_i = key_of(ctx, spec.pm, w, sub, home);
        let same_key = key_i.as_ref().map(KeyInputs::hex).as_deref() == Some(key.as_str());
        key_equal &= same_key;
        let target = dir_of(w, sub).join("node_modules");
        let absent = fs::symlink_metadata(&target).is_err();
        target_free &= absent;
        if !(same_key && absent && ignored) {
            check_ok = false;
            per.push(json!({"refused": true, "same_key": same_key, "target_absent": absent}));
            continue;
        }
        let stage_nm = deps_dir
            .join("stage")
            .join(format!("w{i}"))
            .join("node_modules");
        fs::create_dir_all(stage_nm.parent().expect("stage parent")).ok();
        let (c_res, t_clone) = timed(|| clone_dir(&seed_nm, &stage_nm));
        let (p_res, t_pub) = timed(|| rename_excl(&stage_nm, &target));
        if c_res.is_err() || p_res.is_err() {
            check_ok = false;
            per.push(
                json!({"clone_ok": c_res.is_ok(), "publish_ok": p_res.is_ok(),
                            "time_clone": t_clone, "time_publish": t_pub}),
            );
            continue;
        }
        fs::remove_dir_all(stage_nm.parent().expect("stage parent")).ok();
        let lock_mtime_before_check = mtime_nsec(&target.join(".package-lock.json"));
        let shape_before_check = dir_shape(&target);
        let ((verdict, changes_i), t_check) =
            timed(|| pm_check(ctx, spec.pm, &dir_of(w, sub), &format!("w{i}"), &profile));
        let shape_after_check = dir_shape(&target);
        shape_unchanged_by_check &= shape_before_check == shape_after_check;
        let lock_mtime_after_check = mtime_nsec(&target.join(".package-lock.json"));
        if i == 0 {
            lock_mtimes = json!({
                "source_before_capture": mt_src,
                "seed": mtime_nsec(&seed_nm.join(".package-lock.json")),
                "clone_before_check": lock_mtime_before_check,
                "clone_after_check": lock_mtime_after_check,
            });
        }
        verdict_equal &= verdict == verdict_src;
        verifier_clean &= verifier_is_clean(spec.pm, &verdict);
        status_equal &= status_of(home, w) == status_before[i];
        outside_equal &= outside_digest(w) == outside_before[i];
        let clone_entries = walk_tree(&target, true);
        let diff_seed = count_diff(&seed_entries, &clone_entries, true);
        identical_to_seed &= diff_seed == 0;
        per.push(json!({
            "time_clone": t_clone, "time_publish": t_pub, "time_pm_check": t_check,
            "differing_entries_vs_seed": diff_seed,
            "verdict_equals_capture_verdict": verdict == verdict_src,
            "check_changes": changes_i,
        }));
    }
    let cloned_free = settled_free(vol);
    let audit_after = audit_entries(mnt);
    let audit_differences = count_diff(&audit_before, &audit_after, false);
    let audit_paths = if spec.label.starts_with('P') {
        diff_paths(&audit_before, &audit_after, 8)
    } else {
        Vec::new()
    };
    let cache_after = dir_shape(&mnt.join("cache"));
    rec["clones"] = json!({
        "per_worktree": per,
        "free_after": cloned_free,
        "cost_bytes_all_including_capture": created_free as i64 - cloned_free as i64,
        "cost_bytes_clones_only": captured_free as i64 - cloned_free as i64,
        "dependency_cost_bytes": created_free as i64 - cloned_free as i64,
    });

    // Independent fresh install, for C2a and the build comparison.
    let fresh = mnt.join("wt").join("wf");
    let req = new_branch(
        src,
        &img.head,
        fresh.clone(),
        &format!("g1c-{}-fresh", r.arm),
    );
    let fresh_made = matches!(PlainGit.create_view(&req), Ok(CreateOutcome::Created(_)));
    let fresh_dir = dir_of(&fresh, sub);
    let fresh_install_argv: Vec<String> = spec
        .pm
        .install_argv(true)
        .into_iter()
        .map(String::from)
        .collect();
    let fresh_code = if fresh_made {
        run_profiled(
            ctx,
            &fresh_install_argv,
            &fresh_dir,
            "install-fresh.log",
            Some(SANDBOX_PROFILE),
        )
    } else {
        -1
    };
    let allowed_fresh = if fresh_code == 0 {
        allowed_scripts_step(ctx, &fresh_dir, "fresh", &profile)
    } else {
        Value::Null
    };
    let fresh_entries = walk_tree(&fresh_dir.join("node_modules"), true);
    let w0_nm = dirs[0].join("node_modules");
    let w0_entries = walk_tree(&w0_nm, true);
    let clone_vs_fresh = count_diff(&w0_entries, &fresh_entries, true);
    let src_vs_seed = count_diff(&src_entries, &seed_entries, true);
    let miss_clone = missing_declared(&dirs[0]);
    let miss_fresh = missing_declared(&fresh_dir);
    let extents = {
        let mut f = files_under(&src_nm);
        f.extend(files_under(&w0_nm));
        extent_json(&f)
    };

    let checks = json!({
        "c1a_status_byte_equal_before_and_after": status_equal,
        "c1b_worktree_outside_node_modules_byte_equal": outside_equal,
        "c1c_nothing_new_outside_deps_dir_and_targets": audit_differences == 0,
        "c1c_audit_differences": audit_differences,
        "c1c_audit_difference_paths_public_repos_only": audit_paths,
        "c1c_in_image_cache_untouched": cache_before == cache_after,
        "c2a_seed_equals_source": src_vs_seed == 0,
        "c2a_every_clone_equals_seed": identical_to_seed,
        "c2a_clone_equals_fresh_install_diff_entries": clone_vs_fresh,
        "c2a_clone_equals_fresh_install": clone_vs_fresh == 0 && fresh_code == 0,
        "c2b_verdict_equals_capture_verdict": verdict_equal,
        "c2b_check_leaves_tree_unchanged": shape_unchanged_by_check,
        "c2b_lockfile_verifier_clean_on_source_and_every_clone": verifier_clean,
        "c2b_no_check_command_changed_the_tree_or_the_hidden_lockfile_mtime": no_check_changed_anything(&changes_src, &per),
        "c2c_hidden_lockfile_mtime_kept": spec.pm != Pm::Npm || (mt_src.is_some() && mt_src == lock_mtimes["clone_before_check"].as_array().map(|a| (a[0].as_i64().unwrap_or(-1), a[1].as_i64().unwrap_or(-1)))),
        "c2c_mtime_also_kept_through_the_check": spec.pm != Pm::Npm || lock_mtimes["clone_before_check"] == lock_mtimes["clone_after_check"],
        "c3a_key_equal_for_every_worktree": key_equal,
        "c3b_missing_declared_clone": miss_clone.len(),
        "c3b_missing_declared_fresh": miss_fresh.len(),
        "c3b_declared_dependencies_present_as_fresh": miss_clone == miss_fresh,
        "c4a_checks_ran_with_real_caches_denied": check_ok && verdict_equal,
        "target_absent_before_publication": target_free,
        "target_ignored_by_git": ignored,
        "refused_by_scripts_rule": scan.refuses(),
    });
    let all_ok = checks["c1a_status_byte_equal_before_and_after"] == true
        && checks["c1b_worktree_outside_node_modules_byte_equal"] == true
        && checks["c1c_nothing_new_outside_deps_dir_and_targets"] == true
        && checks["c1c_in_image_cache_untouched"] == true
        && checks["c2a_seed_equals_source"] == true
        && checks["c2a_every_clone_equals_seed"] == true
        && checks["c2a_clone_equals_fresh_install"] == true
        && checks["c2b_verdict_equals_capture_verdict"] == true
        && checks["c2b_check_leaves_tree_unchanged"] == true
        && checks["c2b_lockfile_verifier_clean_on_source_and_every_clone"] == true
        && checks["c2b_no_check_command_changed_the_tree_or_the_hidden_lockfile_mtime"] == true
        && checks["c2c_hidden_lockfile_mtime_kept"] == true
        && checks["c3a_key_equal_for_every_worktree"] == true
        && checks["c3b_declared_dependencies_present_as_fresh"] == true
        && checks["c4a_checks_ran_with_real_caches_denied"] == true
        && ignored
        && source_unchanged
        && quiet;
    rec["checks"] = checks;
    rec["all_invisibility_checks_ok"] = json!(all_ok);
    rec["extents_source_and_first_clone"] = extents;
    rec["hidden_lockfile_mtimes_ns"] = lock_mtimes;

    // The repository's own declared build on a seed-cloned worktree and on the
    // fresh install (design risk 3).
    if r.build && !spec.build.is_empty() && fresh_made {
        let (code_clone, t_b1) = timed(|| {
            run_profiled(
                ctx,
                &spec.build,
                &dirs[0],
                "build-clone.log",
                Some(SANDBOX_PROFILE),
            )
        });
        let (code_fresh, t_b2) = timed(|| {
            run_profiled(
                ctx,
                &spec.build,
                &fresh_dir,
                "build-fresh.log",
                Some(SANDBOX_PROFILE),
            )
        });
        let out_clone = output_files(&made[0], &tracked_rel);
        let out_fresh = output_files(&fresh, &tracked_rel);
        let out_diff = count_diff(&out_clone, &out_fresh, true);
        // Baseline: a second independent fresh install, built the same way.
        // If two fresh installs already differ, the build is not
        // deterministic and a clone cannot be blamed for the difference.
        let fresh2 = mnt.join("wt").join("wf2");
        let req2 = new_branch(
            src,
            &img.head,
            fresh2.clone(),
            &format!("g1c-{}-fresh2", r.arm),
        );
        let fresh2_dir = dir_of(&fresh2, sub);
        let fresh2_ok = matches!(PlainGit.create_view(&req2), Ok(CreateOutcome::Created(_)))
            && run_profiled(
                ctx,
                &fresh_install_argv,
                &fresh2_dir,
                "install-fresh2.log",
                Some(SANDBOX_PROFILE),
            ) == 0
            && {
                allowed_scripts_step(ctx, &fresh2_dir, "fresh2", &profile);
                true
            }
            && run_profiled(
                ctx,
                &spec.build,
                &fresh2_dir,
                "build-fresh2.log",
                Some(SANDBOX_PROFILE),
            ) == 0;
        let fresh_vs_fresh = if fresh2_ok {
            Some(count_diff(
                &out_fresh,
                &output_files(&fresh2, &tracked_rel),
                true,
            ))
        } else {
            None
        };
        let tracked_clean = tracked_unchanged(r.scratch_home, &made[0])
            && tracked_unchanged(r.scratch_home, &fresh);
        rec["build_on_clone"] = json!({
            "exit_clone": code_clone, "exit_fresh": code_fresh,
            "output_files_clone": out_clone.len(), "output_files_fresh": out_fresh.len(),
            "differing_output_files": out_diff,
            "differing_output_files_two_fresh_installs": fresh_vs_fresh,
            "tracked_files_unchanged_by_build": tracked_clean,
            "time_clone_build": t_b1, "time_fresh_build": t_b2,
            "same_as_fresh": code_clone == code_fresh && out_diff == 0 && tracked_clean,
            "as_deterministic_as_two_fresh_installs": code_clone == code_fresh && tracked_clean && fresh_vs_fresh.is_some_and(|f| out_diff <= f),
        });
    }
    rec["fresh_install_exit"] = json!(fresh_code);
    rec["allowed_scripts_fresh_install"] = allowed_fresh;
    rec["dependency_cost_bytes"] = json!(created_free as i64 - cloned_free as i64);
    rec["valid"] = json!(made.len() == n && fresh_code == 0 && check_ok);
    rec["load1_end"] = json!(load1());
    with(rec)
}

/// (c): install the source checkout once (the one fetch) and apply the scripts
/// rule to the installed tree. Aggregates only.
fn scan_arm(spec: &RepoSpec, sizes: (u64, u64, u64), scratch_home: &Path, private: &Path) -> Value {
    let base = json!({"line": "1c-t0-c", "label": spec.label, "class": spec.class,
                      "pm": spec.pm.label()});
    let with = |extra: Value| -> Value {
        let mut v = base.clone();
        if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
            for (k, val) in e {
                o.insert(k.clone(), val.clone());
            }
        }
        v
    };
    let img = match make_image(spec, sizes, 1, scratch_home, private) {
        Ok(i) => i,
        Err(v) => return with(v),
    };
    let dir = dir_of(&img.src, &spec.subdir);
    let code = run_profiled(
        &img.ctx,
        &fetch_argv(spec.pm),
        &dir,
        "scan-install.log",
        None,
    );
    if code != 0 {
        return with(json!({"skipped": true, "stage": "install", "exit": code,
                           "network_used": true}));
    }
    let nm = dir.join("node_modules");
    let scan = scan_scripts(&nm);
    let entries = walk_tree(&nm, false).len();
    with(json!({
        "skipped": false, "network_used": true, "network_steps": 1,
        "entries": entries,
        "packages": scan.packages, "install_script": scan.with_install_script,
        "binding_gyp": scan.with_gyp, "refused_packages": scan.refused,
        "refused_by_rule": scan.refuses(),
        "refused_other_than_allowed": scan.refused_other,
        "allowed_packages_with_scripts": scan.allowed,
        "refused_by_policy": scan.policy_refuses(),
    }))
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
    /// Override of the worktree count.
    n: usize,
    width: usize,
}

fn pnpm_arm(r: &Run) -> Value {
    let spec = r.spec;
    let n = r.n;
    let base = json!({
        "line": "1c-t0-a",
        "label": spec.label,
        "class": spec.class,
        "pair": r.pair,
        "position_in_pair": r.position,
        "order": ArmOrder::for_pair(r.pair).label(),
        "arm": r.arm,
        "worktrees": n,
        "pm": spec.pm.label(),
        "store_in_image": true,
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
    let img = match make_image(spec, r.sizes, n, r.scratch_home, r.private) {
        Ok(i) => i,
        Err(v) => return with(v),
    };
    let (vol, mnt, ctx, src) = (&img.vol, &img.mnt, &img.ctx, &img.src);
    let head = img.head.clone();
    let clone_ms = 0.0;
    let tracked = tracked_files(r.scratch_home, src).unwrap_or_default();
    let tracked_rel: HashSet<String> = tracked.iter().map(|(p, _)| p.clone()).collect();
    let edit = pick_build_input(&tracked, &spec.edit_prefix);
    let src_tracked: Vec<PathBuf> = tracked.iter().map(|(p, _)| src.join(p)).collect();

    // The one network step of this image: fetch the lockfile-pinned packages
    // into the in-image store (owner approval O5 option (i)).
    let pre_fetch_free = settled_free(vol);
    let (fetch_code, fetch_time) =
        timed(|| run_profiled(ctx, &fetch_argv(Pm::Pnpm), src, "fetch.log", None));
    if fetch_code != 0 {
        return with(
            json!({"skipped": true, "stage": "fetch", "exit": fetch_code,
                           "network_used": true}),
        );
    }
    let store_bytes = pre_fetch_free as i64 - settled_free(vol) as i64;
    let store_alloc = alloc_of(&mnt.join("store"), false);
    let cache_alloc = alloc_of(&mnt.join("cache"), false);

    let arm = CloneArm::new();
    let load_before = load1();
    let baseline = settled_free(vol);
    let git_at_baseline = alloc_of(&src.join(".git"), false).0;
    let scratch_at_baseline = alloc_of(&ctx.home, false).0 + alloc_of(&ctx.tmp, false).0;
    let t_all = Instant::now();

    // 1. Creation: n worktrees, one request each.
    let mut decisions: Vec<Value> = Vec::new();
    let mut made: Vec<PathBuf> = Vec::new();
    for i in 0..n {
        let to = mnt.join("wt").join(format!("w{i}"));
        fs::create_dir_all(to.parent().expect("parent")).ok();
        let req = new_branch(src, &head, to.clone(), &format!("g1c-{}-{i}", r.arm));
        let (d, exists) = create_on(r.arm, &arm, &req);
        decisions.push(d);
        if exists {
            made.push(to);
        }
    }
    let scratch = [ctx.home.as_path(), ctx.tmp.as_path()];
    let created = free_reading(vol, baseline);
    let created_detail = breakdown(src, &src_tracked, &made, &tracked_rel, &scratch, true);

    // 2. Install in every worktree: frozen, lockfile only, scripts off.
    let install_argv: Vec<String> = spec
        .pm
        .install_argv(true)
        .into_iter()
        .map(String::from)
        .collect();
    let install_codes = run_all(ctx, &install_argv, &made, r.width, "install", false);
    let install_failed = install_codes.iter().filter(|c| **c != 0).count();
    let installed = free_reading(vol, baseline);
    let installed_detail = breakdown(src, &src_tracked, &made, &tracked_rel, &scratch, false);

    // 3. Build in every worktree (the repository's own declared build).
    let build_codes = if install_failed == 0 {
        run_all(ctx, &spec.build, &made, r.width, "build", false)
    } else {
        vec![-2; made.len()]
    };
    let build_failed = build_codes.iter().filter(|c| **c != 0).count();
    let built = free_reading(vol, baseline);
    let built_detail = breakdown(src, &src_tracked, &made, &tracked_rel, &scratch, false);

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
        rebuild_codes = run_all(ctx, &spec.build, &made, r.width, "rebuild", false);
        edited = free_reading(vol, baseline);
        // 5. Revert every edit with Git and rebuild.
        for w in &made {
            if git_run(r.scratch_home, w, &["checkout", "--", rel]).is_err() {
                edit_errors += 1;
            }
        }
        revert_codes = run_all(ctx, &spec.build, &made, r.width, "revert", false);
        reverted = free_reading(vol, baseline);
        diff_clean_after_revert = made
            .iter()
            .filter(|w| tracked_unchanged(r.scratch_home, w))
            .count();
        reverted_detail = breakdown(src, &src_tracked, &made, &tracked_rel, &scratch, true);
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
        "image_mib": img.vol_mib,
        "decisions": counts,
        "created_worktrees": made.len(),
        "network_used": true,
        "network_steps": 1,
        "fetch": fetch_time,
        "store_bytes_free_space_delta": store_bytes,
        "store_alloc_bytes": store_alloc.0,
        "store_files": store_alloc.2,
        "cache_alloc_bytes": cache_alloc.0,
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

// ---------------------------------------------------------------------------
// Recording (ignored by default: reads the private map, uses the network once
// per repository per image)
// ---------------------------------------------------------------------------

fn setup(kind: Kind) -> (Vec<RepoSpec>, PathBuf, PathBuf) {
    let map = std::env::var_os("TREEPOOL_G1C_REPOS").expect("TREEPOOL_G1C_REPOS");
    let private =
        PathBuf::from(std::env::var_os("TREEPOOL_G1C_PRIVATE").expect("TREEPOOL_G1C_PRIVATE"));
    fs::create_dir_all(&private).expect("private dir");
    let home = std::env::temp_dir().join(format!("g1c-home-{}", std::process::id()));
    fs::create_dir_all(&home).expect("scratch HOME");
    let only = std::env::var("TREEPOOL_G1C_ONLY").ok();
    let specs = read_map(Path::new(&map))
        .into_iter()
        .filter(|s| s.kind == kind)
        .filter(|s| only.as_deref().is_none_or(|o| o == s.label))
        .collect();
    (specs, private, home)
}

fn host_line(dir: &Path, what: &str, specs: usize, pairs: usize) {
    append_jsonl(
        dir,
        "host.jsonl",
        &json!({"kind": what, "repos": specs, "pairs": pairs, "host": host_record(),
                "nice": "10 (operator)", "df_guard": "3x projected"}),
    );
}

/// (a) The G1b pnpm repositories, S6 workload, store and caches inside the
/// image, both arms.
#[test]
#[ignore = "measurement: reads the repository map (outside Git); one network fetch per image"]
fn record_g1c_pnpm() {
    let Some(dir) = out_dir() else {
        eprintln!("TREEPOOL_G1C_OUT is not set: nothing to write");
        return;
    };
    let (specs, private, home) = setup(Kind::PnpmStore);
    let pairs = env_usize("TREEPOOL_G1C_PAIRS", 1);
    let width = env_usize("TREEPOOL_G1C_WIDTH", 2);
    host_line(&dir, "pnpm-store", specs.len(), pairs);
    for spec in &specs {
        let Ok(sizes) = original_sizes(&home, &spec.path) else {
            append_jsonl(
                &dir,
                "pnpm.jsonl",
                &json!({"line": "1c-t0-a", "label": spec.label, "skipped": true, "stage": "sizes"}),
            );
            continue;
        };
        let start = env_usize("TREEPOOL_G1C_FIRST_PAIR", 0);
        for pair in start..start + pairs {
            let arms = match ArmOrder::for_pair(pair) {
                ArmOrder::OracleFirst => ["plain", "clone"],
                ArmOrder::SubjectFirst => ["clone", "plain"],
            };
            for (position, arm) in arms.iter().enumerate() {
                let rec = pnpm_arm(&Run {
                    spec,
                    pair,
                    position,
                    arm,
                    sizes,
                    scratch_home: &home,
                    private: &private,
                    n: spec.n,
                    width,
                });
                eprintln!(
                    "1c-a {} pair={pair} arm={arm} skipped={} valid={} failed={} store_mib={:?} created={:?} reverted={:?} load1={:?}",
                    spec.label,
                    rec["skipped"],
                    rec["valid"],
                    rec["failed"],
                    rec["store_bytes_free_space_delta"].as_i64().map(|b| b / MIB as i64),
                    rec["stages"]["created"]["cost_bytes"],
                    rec["stages"]["reverted"]["cost_bytes"],
                    rec["load1_before"]
                );
                append_jsonl(&dir, "pnpm.jsonl", &rec);
            }
        }
    }
    fs::remove_dir_all(&home).ok();
}

/// (b) npm and yarn classic: plain arm against the seed-clone arm.
#[test]
#[ignore = "measurement: reads the repository map (outside Git); one network fetch per image"]
fn record_g1c_seed() {
    let Some(dir) = out_dir() else {
        eprintln!("TREEPOOL_G1C_OUT is not set: nothing to write");
        return;
    };
    let (specs, private, home) = setup(Kind::Seed);
    let pairs = env_usize("TREEPOOL_G1C_PAIRS", 2);
    let build = env_usize("TREEPOOL_G1C_BUILD", 1) == 1;
    let real_home = PathBuf::from(std::env::var_os("HOME").expect("HOME"));
    host_line(&dir, "seed", specs.len(), pairs);
    for spec in &specs {
        let Ok(sizes) = original_sizes(&home, &spec.path) else {
            append_jsonl(
                &dir,
                "seed.jsonl",
                &json!({"line": "1c-t0-b", "label": spec.label, "skipped": true, "stage": "sizes"}),
            );
            continue;
        };
        let start = env_usize("TREEPOOL_G1C_FIRST_PAIR", 0);
        for pair in start..start + pairs {
            let arms = match ArmOrder::for_pair(pair) {
                ArmOrder::OracleFirst => ["plain", "seed"],
                ArmOrder::SubjectFirst => ["seed", "plain"],
            };
            for (position, arm) in arms.iter().enumerate() {
                let rec = seed_arm(&SeedRun {
                    spec,
                    pair,
                    position,
                    arm,
                    sizes,
                    scratch_home: &home,
                    private: &private,
                    real_home: &real_home,
                    n: spec.n,
                    build: build && *arm == "seed",
                });
                eprintln!(
                    "1c-b {} pair={pair} arm={arm} skipped={} valid={} entries={} dep_cost_mib={:?} all_ok={} load1={:?}",
                    spec.label,
                    rec["skipped"],
                    rec["valid"],
                    rec["entries"],
                    rec["dependency_cost_bytes"]
                        .as_i64()
                        .or_else(|| rec["install"]["dependency_cost_bytes"].as_i64())
                        .map(|b| b / MIB as i64),
                    rec["all_invisibility_checks_ok"],
                    rec["load1_start"]
                );
                append_jsonl(&dir, "seed.jsonl", &rec);
            }
        }
    }
    fs::remove_dir_all(&home).ok();
}

/// (c) The scripts rule on an installed tree of each `scan` row.
#[test]
#[ignore = "measurement: reads the repository map (outside Git); one network fetch per image"]
fn record_g1c_scan() {
    let Some(dir) = out_dir() else {
        eprintln!("TREEPOOL_G1C_OUT is not set: nothing to write");
        return;
    };
    let (specs, private, home) = setup(Kind::Scan);
    host_line(&dir, "scan", specs.len(), 1);
    for spec in &specs {
        let Ok(sizes) = original_sizes(&home, &spec.path) else {
            continue;
        };
        let rec = scan_arm(spec, sizes, &home, &private);
        eprintln!(
            "1c-c {} skipped={} refused_by_rule={} packages={} refused_packages={}",
            spec.label,
            rec["skipped"],
            rec["refused_by_rule"],
            rec["packages"],
            rec["refused_packages"]
        );
        append_jsonl(&dir, "scan.jsonl", &rec);
    }
    fs::remove_dir_all(&home).ok();
}

/// (c, lockfile level) The NC-G2 policy on a directory of npm lockfiles
/// (`TREEPOOL_G1C_LOCKS`, one `<label>.json` each, kept outside Git). Reads
/// text only, runs nothing, uses no network. A record carries the label and
/// counts; the allow-listed names are public (`esbuild`, `fsevents`).
#[test]
#[ignore = "measurement: reads a directory of lockfiles (outside Git)"]
fn record_g1c_lockfile_policy() {
    let Some(dir) = out_dir() else {
        eprintln!("TREEPOOL_G1C_OUT is not set: nothing to write");
        return;
    };
    let locks = PathBuf::from(std::env::var_os("TREEPOOL_G1C_LOCKS").expect("TREEPOOL_G1C_LOCKS"));
    let mut files: Vec<PathBuf> = fs::read_dir(&locks)
        .expect("lockfile directory")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    for f in files {
        let label = f.file_stem().map(|s| s.to_string_lossy().into_owned());
        let text = fs::read_to_string(&f).unwrap_or_default();
        let rec = match lockfile_script_policy(&text) {
            Some(l) => json!({
                "line": "1c-nc-g2-lockfile", "label": label, "evaluable": true,
                "packages": l.total, "marked_has_install_script": l.with_script,
                "marked_other_than_allowed": l.other, "allowed_marked": l.allowed,
                "refused_by_t0_rule": l.with_script > 0,
                "refused_by_policy": l.other > 0,
            }),
            None => json!({"line": "1c-nc-g2-lockfile", "label": label, "evaluable": false}),
        };
        eprintln!("1c-nc-g2 {rec}");
        append_jsonl(&dir, "lockfiles.jsonl", &rec);
    }
}

// ---------------------------------------------------------------------------
// Unit tests of the pure helpers
// ---------------------------------------------------------------------------

#[test]
fn sha256_matches_the_published_vectors() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    // Two blocks (the 448-bit message of the standard).
    assert_eq!(
        sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    // Streaming equals one shot across an awkward split.
    let data: Vec<u8> = (0..1000u32).map(|i| (i % 251) as u8).collect();
    let mut s = Sha256::new();
    s.update(&data[..7]);
    s.update(&data[7..300]);
    s.update(&data[300..]);
    assert_eq!(s.finish_hex(), sha256_hex(&data));
}

fn scratch_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("g1c-{tag}-{}", std::process::id()));
    fs::remove_dir_all(&d).ok();
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn a_flipped_bit_of_the_same_size_changes_the_content_digest_not_the_shape() {
    let d = scratch_dir("flip");
    fs::create_dir_all(d.join("p")).unwrap();
    fs::write(d.join("p/a.js"), b"hello world").unwrap();
    std::os::unix::fs::symlink("a.js", d.join("p/link")).unwrap();
    let before = walk_tree(&d, true);
    assert_eq!(before.iter().filter(|e| e.kind == 'l').count(), 1);
    fs::write(d.join("p/a.js"), b"hello worle").unwrap();
    let after = walk_tree(&d, true);
    assert_eq!(tree_digest(&before, false), tree_digest(&after, false));
    assert_ne!(tree_digest(&before, true), tree_digest(&after, true));
    assert_eq!(count_diff(&before, &after, false), 0);
    assert_eq!(count_diff(&before, &after, true), 1);
    fs::remove_dir_all(&d).ok();
}

#[test]
fn the_audit_names_the_first_differences_cut_to_three_components() {
    let e = |rel: &str, size: u64| Entry {
        rel: rel.into(),
        kind: 'f',
        mode: 0o644,
        size,
        link: String::new(),
        hash: String::new(),
    };
    let a = vec![e("a/b/c/d", 1), e("m", 1), e("z", 1)];
    let b = vec![e("a/b/c/d", 2), e("n/x/y/z", 1), e("z", 1)];
    assert_eq!(
        diff_paths(&a, &b, 8),
        vec!["changed a/b/c", "removed m", "added n/x/y"]
    );
    assert_eq!(diff_paths(&a, &b, 1).len(), 1);
    assert!(diff_paths(&a, &a, 8).is_empty());
}

#[test]
fn a_missing_or_extra_entry_is_counted_once_each() {
    let e = |rel: &str| Entry {
        rel: rel.into(),
        kind: 'f',
        mode: 0o644,
        size: 1,
        link: String::new(),
        hash: String::new(),
    };
    let a = vec![e("a"), e("b"), e("d")];
    let b = vec![e("a"), e("c"), e("d"), e("e")];
    // b only in a, c only in b, e only in b.
    assert_eq!(count_diff(&a, &b, true), 3);
    assert_eq!(count_diff(&a, &a, true), 0);
    assert_eq!(count_diff(&[], &b, true), 4);
}

fn key_inputs() -> KeyInputs {
    KeyInputs {
        lock_sha256: "l".into(),
        pm: "npm".into(),
        pm_version: "10.9.9".into(),
        node_version: "v22.23.3".into(),
        platform: "macos".into(),
        arch: "aarch64".into(),
        scripts_policy: "off".into(),
        workspace: vec!["package.json".into(), "packages/a/package.json".into()],
        configs: vec![
            (".npmrc".into(), "-".into()),
            (".nvmrc".into(), "abcd".into()),
        ],
    }
}

#[test]
fn the_key_changes_when_any_component_changes() {
    let k = key_inputs();
    let base = k.hex();
    assert_eq!(base, key_inputs().hex());
    let mut v: Vec<(&str, KeyInputs)> = Vec::new();
    let mut m = k.clone();
    m.lock_sha256 = "x".into();
    v.push(("lockfile", m));
    let mut m = k.clone();
    m.pm = "yarn".into();
    v.push(("pm", m));
    let mut m = k.clone();
    m.pm_version = "10.9.8".into();
    v.push(("pm version", m));
    let mut m = k.clone();
    m.node_version = "v24.0.0".into();
    v.push(("node", m));
    let mut m = k.clone();
    m.platform = "linux".into();
    v.push(("platform", m));
    let mut m = k.clone();
    m.arch = "x86_64".into();
    v.push(("arch", m));
    let mut m = k.clone();
    m.scripts_policy = "on".into();
    v.push(("scripts policy", m));
    let mut m = k.clone();
    m.workspace.push("packages/b/package.json".into());
    v.push(("workspace shape", m));
    for i in 0..k.configs.len() {
        let mut m = k.clone();
        m.configs[i].1 = "changed".into();
        v.push(("a config hash", m));
    }
    for (what, m) in v {
        assert_ne!(m.hex(), base, "{what} must change the key");
    }
    // The workspace list is a set: order does not matter.
    let mut m = k.clone();
    m.workspace.reverse();
    assert_eq!(m.hex(), base);
}

#[test]
fn the_scripts_rule_refuses_install_scripts_and_binding_gyp() {
    let d = scratch_dir("scripts");
    let nm = d.join("node_modules");
    let pkg = |rel: &str, json: &str, gyp: bool| {
        let p = nm.join(rel);
        fs::create_dir_all(&p).unwrap();
        fs::write(p.join("package.json"), json).unwrap();
        if gyp {
            fs::write(p.join("binding.gyp"), "{}").unwrap();
        }
    };
    pkg(
        "plain",
        r#"{"name":"plain","scripts":{"test":"x","build":"y"}}"#,
        false,
    );
    pkg("@s/ok", r#"{"name":"ok"}"#, false);
    pkg(
        "hook",
        r#"{"name":"hook","scripts":{"postinstall":"node x"}}"#,
        false,
    );
    pkg(
        "pre",
        r#"{"name":"pre","scripts":{"preinstall":"node x"}}"#,
        false,
    );
    pkg("gyp", r#"{"name":"gyp"}"#, true);
    pkg("both", r#"{"name":"both","scripts":{"install":"x"}}"#, true);
    pkg(
        "plain/node_modules/nested",
        r#"{"name":"nested","scripts":{"install":"x"}}"#,
        false,
    );
    fs::create_dir_all(nm.join(".bin")).unwrap();
    fs::write(nm.join(".package-lock.json"), "{}").unwrap();
    let s = scan_scripts(&nm);
    assert_eq!(s.packages, 7, "{s:?}");
    assert_eq!(s.with_install_script, 4, "{s:?}");
    assert_eq!(s.with_gyp, 2, "{s:?}");
    assert_eq!(s.refused, 5, "a package with both counts once: {s:?}");
    assert!(s.refuses());
    let clean = d.join("clean");
    fs::create_dir_all(clean.join("a")).unwrap();
    fs::write(clean.join("a/package.json"), r#"{"scripts":{"test":"x"}}"#).unwrap();
    assert!(!scan_scripts(&clean).refuses());
    assert_eq!(scan_scripts(&d.join("none")), ScriptScan::default());
    fs::remove_dir_all(&d).ok();
}

#[test]
fn an_npm_lockfile_counts_the_packages_that_declare_install_scripts() {
    let lock = r#"{"lockfileVersion":3,"packages":{
        "":{"name":"root"},
        "node_modules/a":{"version":"1"},
        "node_modules/b":{"version":"1","hasInstallScript":true},
        "node_modules/c":{"version":"1","hasInstallScript":false,"optional":true}}}"#;
    assert_eq!(lockfile_install_scripts(lock), Some((3, 1)));
    assert_eq!(
        lockfile_install_scripts(r#"{"lockfileVersion":1,"dependencies":{}}"#),
        None
    );
    assert_eq!(lockfile_install_scripts("not json"), None);
}

#[test]
fn a_verdict_is_counts_and_exit_status_never_text() {
    let ls =
        "root@1\n├── missing: a@1\n├── invalid: b@2\n└── extraneous\nnpm error code ELSPROBLEMS\n";
    let v = parse_verdict(1, ls);
    assert_eq!(v["exit"], 1);
    assert_eq!(v["missing"], 1);
    assert_eq!(v["invalid"], 1);
    assert_eq!(v["extraneous"], 1);
    assert_eq!(v["elsproblems"], 1);
    let dry = "add a 1.0.0\n  add b 2.0.0\nremove c 3.0.0\nchange d 1 => 2\nup to date in 1s\n";
    let v = parse_verdict(0, dry);
    assert_eq!(
        (
            v["add"].as_u64(),
            v["remove"].as_u64(),
            v["change"].as_u64()
        ),
        (Some(2), Some(1), Some(1))
    );
    assert_eq!(v["up_to_date"], true);
    assert!(
        !v.to_string().contains("1.0.0"),
        "no package text is stored"
    );
    assert_eq!(parse_verdict(0, dry), parse_verdict(0, dry));
    assert_ne!(parse_verdict(0, dry), parse_verdict(1, dry));
}

#[test]
fn the_check_runs_with_the_real_caches_denied() {
    let p = denied_profile(Path::new("/Users/someone"));
    assert!(p.starts_with(SANDBOX_PROFILE));
    for sub in [".npm", ".cache", ".yarn", ".npmrc", "Library/Caches"] {
        assert!(
            p.contains(&format!(
                "(deny file-read* file-write* (subpath \"/Users/someone/{sub}\"))"
            )),
            "{sub}"
        );
    }
}

#[test]
fn every_check_command_is_offline_and_script_free() {
    for argv in check_commands(Pm::Npm) {
        assert!(argv.contains(&"--offline".to_string()), "{argv:?}");
    }
    // T0's second command (`npm install --dry-run`) is gone (NC-G1): it is not
    // read-only. See `the_npm_check_is_read_only_ls_alone_and_never_an_install`.
    assert_eq!(check_commands(Pm::Npm).len(), 1);
    // The design forbids the yarn install command as a check: it can write.
    assert_eq!(
        check_commands(Pm::Yarn),
        vec![svec(&["yarn", "check", "--integrity"])]
    );
    assert!(check_commands(Pm::Pnpm).is_empty());
}

#[test]
fn the_fetch_is_the_only_network_step_and_stays_frozen_and_script_free() {
    assert_eq!(fetch_argv(Pm::Pnpm), svec(&["pnpm", "fetch"]));
    for pm in [Pm::Npm, Pm::Yarn] {
        let a = fetch_argv(pm);
        assert!(a.contains(&"--ignore-scripts".to_string()), "{a:?}");
        assert!(!a.contains(&"--offline".to_string()), "{a:?}");
    }
}

#[test]
fn caches_and_the_store_live_inside_the_image() {
    let mnt = Path::new("/Volumes/img");
    for pm in [Pm::Npm, Pm::Pnpm, Pm::Yarn] {
        for (k, v) in image_caches(mnt, pm) {
            assert!(v.starts_with("/Volumes/img/"), "{k}={v}");
        }
    }
    let p = image_caches(mnt, Pm::Pnpm);
    assert!(p
        .iter()
        .any(|(k, v)| k == "pnpm_config_store_dir" && v == "/Volumes/img/store"));
}

#[test]
fn saving_is_one_minus_the_ratio_of_the_dependency_costs() {
    assert_eq!(saving(1000, 30), Some(0.97));
    assert_eq!(saving(0, 30), None);
    assert!(saving(100, 150).unwrap() < 0.0);
}

#[test]
fn a_time_is_claimable_only_when_the_load_was_below_four_at_both_ends() {
    assert!(claimable(Some(3.9), Some(0.5)));
    assert!(!claimable(Some(4.0), Some(1.0)));
    assert!(!claimable(Some(1.0), Some(12.0)));
    assert!(!claimable(None, Some(1.0)));
}

#[test]
fn the_go_rule_needs_two_savers_and_no_invisibility_failure() {
    let q = |saving: f64, invisible: bool| Qualifying { saving, invisible };
    assert!(go_rule(&[q(0.96, true), q(0.5, true)]));
    assert!(go_rule(&[q(0.96, true), q(0.97, true), q(0.2, true)]));
    assert!(!go_rule(&[q(0.96, true)]), "fewer than 2 qualify");
    assert!(!go_rule(&[]));
    assert!(
        !go_rule(&[q(0.96, true), q(0.499, true)]),
        "one saves under 50%"
    );
    assert!(
        !go_rule(&[q(0.96, true), q(0.97, false)]),
        "an invisibility check failed"
    );
}

#[test]
fn the_audit_ignores_only_deps_dir_git_bookkeeping_and_added_targets() {
    assert!(audit_excluded("src/.git/treepool/deps/seeds/k/marker.json"));
    assert!(audit_excluded("src/.git/worktrees/w0/HEAD"));
    assert!(audit_excluded("wt/w0/node_modules/a/index.js"));
    assert!(audit_excluded("wt/w0/packages/x/node_modules"));
    assert!(!audit_excluded("src/node_modules/a/index.js"));
    assert!(!audit_excluded("wt/w0/package.json"));
    assert!(!audit_excluded("home/.npmrc"));
    assert!(!audit_excluded("cache/npm/_cacache/index"));
}

#[test]
fn clonefile_shares_extents_and_exclusive_rename_refuses_an_existing_name() {
    let d = scratch_dir("clone");
    fs::create_dir_all(d.join("a/sub")).unwrap();
    fs::write(d.join("a/sub/f"), vec![7u8; 100_000]).unwrap();
    std::os::unix::fs::symlink("sub/f", d.join("a/l")).unwrap();
    clone_dir(&d.join("a"), &d.join("b")).unwrap();
    assert!(
        clone_dir(&d.join("a"), &d.join("b")).is_err(),
        "clonefile never replaces"
    );
    let (a, b) = (walk_tree(&d.join("a"), true), walk_tree(&d.join("b"), true));
    assert_eq!(count_diff(&a, &b, true), 0);
    fs::create_dir_all(d.join("stage")).unwrap();
    clone_dir(&d.join("a"), &d.join("stage/a")).unwrap();
    fs::create_dir_all(d.join("target")).unwrap();
    assert!(rename_excl(&d.join("stage/a"), &d.join("target")).is_err());
    assert!(rename_excl(&d.join("stage/a"), &d.join("fresh")).is_ok());
    assert!(!d.join("stage/a").exists() && d.join("fresh/sub/f").exists());
    fs::remove_dir_all(&d).ok();
}

#[test]
fn declared_dependencies_are_looked_up_at_the_top_of_node_modules() {
    let d = scratch_dir("declared");
    fs::write(
        d.join("package.json"),
        r#"{"dependencies":{"a":"1","@s/b":"1"},"devDependencies":{"c":"1"},"optionalDependencies":{"d":"1"}}"#,
    )
    .unwrap();
    fs::create_dir_all(d.join("node_modules/a")).unwrap();
    fs::create_dir_all(d.join("node_modules/@s/b")).unwrap();
    assert_eq!(missing_declared(&d), vec!["c".to_string(), "d".to_string()]);
    fs::remove_dir_all(&d).ok();
}

#[test]
fn the_map_file_is_read_with_kind_and_subdirectory() {
    let dir = scratch_dir("map");
    let f = dir.join("m.tsv");
    fs::write(
        &f,
        "# note\nR1\tpnpm, small\t/x/y\tpnpm\t10\tpnpm run build\tsrc/\t50\t/opt/a:/opt/b\tpnpm-store\t-\n\
         P1\tnpm lib\t/p\tnpm\t3\t-\t-\t60\t-\tseed\tsite\n\
         C1\tscan\t/c\tyarn\t1\t-\t-\t10\t-\tscan\n\
         X\tbad kind\t/z\tnpm\t3\t-\t-\t0\t-\tnope\n\
         R3\tshort\n",
    )
    .unwrap();
    let specs = read_map(&f);
    assert_eq!(specs.len(), 3, "unknown kinds and short lines are dropped");
    assert_eq!(specs[0].kind, Kind::PnpmStore);
    assert_eq!(specs[0].pm_bin, Some(PathBuf::from("/opt/a:/opt/b")));
    assert_eq!(specs[0].build, vec!["pnpm", "run", "build"]);
    assert_eq!(specs[0].subdir, "");
    assert_eq!(specs[1].kind, Kind::Seed);
    assert_eq!(specs[1].subdir, "site");
    assert!(specs[1].build.is_empty());
    assert_eq!(specs[1].edit_prefix, "");
    assert_eq!(specs[2].kind, Kind::Scan);
    fs::remove_dir_all(&dir).ok();
}

// ---- tests copied from g1b_space.rs ----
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

// ---------------------------------------------------------------------------
// NC-G1 and NC-G2 (Gate 1c re-run, owner-authorized 2026-12-08)
// ---------------------------------------------------------------------------

fn write_pkg(nm: &Path, rel: &str, json: &str, gyp: bool) {
    let p = nm.join(rel);
    fs::create_dir_all(&p).unwrap();
    fs::write(p.join("package.json"), json).unwrap();
    if gyp {
        fs::write(p.join("binding.gyp"), "{}").unwrap();
    }
}

#[test]
fn the_npm_check_is_read_only_ls_alone_and_never_an_install() {
    // NC-G1: `npm install --dry-run` rewrote `.package-lock.json` on P4.
    let cmds = check_commands(Pm::Npm);
    assert_eq!(cmds, vec![svec(&["npm", "ls", "--all", "--offline"])]);
    for argv in &cmds {
        for banned in ["install", "ci", "i", "--dry-run", "rebuild", "update"] {
            assert!(!argv.contains(&banned.to_string()), "{argv:?} has {banned}");
        }
    }
}

#[test]
fn the_scripts_policy_allows_only_fsevents_and_esbuild() {
    let d = scratch_dir("policy");
    let nm = d.join("node_modules");
    write_pkg(
        &nm,
        "fsevents",
        r#"{"name":"fsevents","scripts":{"install":"node-gyp rebuild"}}"#,
        true,
    );
    write_pkg(
        &nm,
        "esbuild",
        r#"{"name":"esbuild","scripts":{"postinstall":"node install.js"}}"#,
        false,
    );
    let s = scan_scripts(&nm);
    assert_eq!(s.refused, 2, "the T0 rule still sees both: {s:?}");
    assert!(s.refuses(), "the T0 rule is unchanged");
    assert_eq!(s.refused_other, 0, "{s:?}");
    assert!(!s.policy_refuses());
    assert_eq!(
        s.allowed.iter().cloned().collect::<Vec<_>>(),
        ["esbuild", "fsevents"]
    );
    // Any other package that declares a script keeps the repository refused.
    write_pkg(
        &nm,
        "core-js",
        r#"{"name":"core-js","scripts":{"postinstall":"node x"}}"#,
        false,
    );
    let s = scan_scripts(&nm);
    assert_eq!((s.refused, s.refused_other), (3, 1), "{s:?}");
    assert!(s.policy_refuses());
    fs::remove_dir_all(&d).ok();
}

#[test]
fn the_allow_list_cannot_be_reached_by_a_lookalike_or_an_alias() {
    let d = scratch_dir("lookalike");
    let nm = d.join("node_modules");
    // A package that merely contains the name, a scope, and a directory that
    // is named fsevents but is another package.
    write_pkg(
        &nm,
        "fsevents-extra",
        r#"{"name":"fsevents-extra","scripts":{"install":"x"}}"#,
        false,
    );
    write_pkg(
        &nm,
        "@evil/esbuild",
        r#"{"name":"@evil/esbuild","scripts":{"install":"x"}}"#,
        false,
    );
    write_pkg(
        &nm,
        "fsevents",
        r#"{"name":"not-fsevents","scripts":{"install":"x"}}"#,
        false,
    );
    let s = scan_scripts(&nm);
    assert_eq!((s.refused, s.refused_other), (3, 3), "{s:?}");
    assert!(s.allowed.is_empty());
    assert!(s.policy_refuses());
    fs::remove_dir_all(&d).ok();
}

#[test]
fn the_lockfile_policy_counts_the_packages_other_than_the_allowed_two() {
    let only_allowed = r#"{"lockfileVersion":3,"packages":{
        "":{"name":"root"},
        "node_modules/a":{"version":"1"},
        "node_modules/fsevents":{"version":"2","hasInstallScript":true,"optional":true},
        "node_modules/vite/node_modules/esbuild":{"version":"0.2","hasInstallScript":true}}}"#;
    let l = lockfile_script_policy(only_allowed).unwrap();
    assert_eq!((l.total, l.with_script, l.other), (3, 2, 0), "{l:?}");
    assert_eq!(
        l.allowed.iter().cloned().collect::<Vec<_>>(),
        ["esbuild", "fsevents"]
    );
    let mixed = r#"{"lockfileVersion":3,"packages":{
        "node_modules/fsevents":{"hasInstallScript":true},
        "node_modules/core-js":{"hasInstallScript":true},
        "node_modules/@scope/esbuild":{"hasInstallScript":true},
        "node_modules/x":{"name":"fsevents","hasInstallScript":true}}}"#;
    let l = lockfile_script_policy(mixed).unwrap();
    assert_eq!((l.with_script, l.other), (4, 3), "{l:?}");
    assert!(lockfile_script_policy(r#"{"lockfileVersion":1,"dependencies":{}}"#).is_none());
    assert!(lockfile_script_policy("not json").is_none());
}

#[test]
fn the_lockfile_verifier_reads_the_tree_and_changes_nothing() {
    let d = scratch_dir("verifier");
    let nm = d.join("node_modules");
    let lock = r#"{"lockfileVersion":3,"packages":{
        "":{"name":"root"},
        "node_modules/a":{"version":"1.0.0"},
        "node_modules/@s/b":{"version":"2.0.0"},
        "node_modules/a/node_modules/c":{"version":"3.0.0"},
        "node_modules/opt":{"version":"1.0.0","optional":true},
        "packages/w":{"name":"w","version":"1.0.0"},
        "node_modules/w":{"resolved":"packages/w","link":true}}}"#;
    write_pkg(&nm, "a", r#"{"name":"a","version":"1.0.0"}"#, false);
    write_pkg(&nm, "@s/b", r#"{"name":"b","version":"2.0.0"}"#, false);
    write_pkg(
        &nm,
        "a/node_modules/c",
        r#"{"name":"c","version":"3.0.0"}"#,
        false,
    );
    std::os::unix::fs::symlink("../packages/w", nm.join("w")).unwrap();
    fs::create_dir_all(nm.join(".bin")).unwrap();
    fs::write(nm.join(".package-lock.json"), "{}").unwrap();
    let before = dir_shape(&nm);
    let v = verify_lockfile_against_tree(lock, &d).unwrap();
    assert_eq!(dir_shape(&nm), before, "the verifier reads only");
    assert_eq!(v["missing"], 0, "{v}");
    assert_eq!(v["missing_optional"], 1, "{v}");
    assert_eq!(v["version_mismatch"], 0, "{v}");
    assert_eq!(v["extraneous"], 0, "{v}");
    assert_eq!(v["clean"], true);
    assert_eq!(v["checked"], 5);

    // A required package gone, one at another version, one the lockfile does
    // not know.
    fs::remove_dir_all(nm.join("@s")).unwrap();
    write_pkg(&nm, "a", r#"{"name":"a","version":"1.0.1"}"#, false);
    write_pkg(&nm, "stray", r#"{"name":"stray","version":"1.0.0"}"#, false);
    let v = verify_lockfile_against_tree(lock, &d).unwrap();
    assert_eq!(
        (
            v["missing"].as_u64(),
            v["version_mismatch"].as_u64(),
            v["extraneous"].as_u64()
        ),
        (Some(1), Some(1), Some(1)),
        "{v}"
    );
    assert_eq!(v["clean"], false);
    assert!(verify_lockfile_against_tree("{}", &d).is_none());
    assert!(verify_lockfile_against_tree(r#"{"lockfileVersion":1}"#, &d).is_none());
    assert!(!v.to_string().contains("stray"), "counts only, no names");
    fs::remove_dir_all(&d).ok();
}

#[test]
fn only_fsevents_and_esbuild_scripts_run_and_only_by_name() {
    assert_eq!(
        allowed_rebuild_argv(&["esbuild".into(), "fsevents".into()]),
        svec(&[
            "npm",
            "rebuild",
            "--offline",
            "--no-audit",
            "--no-fund",
            "esbuild",
            "fsevents"
        ])
    );
    // A name outside the allow-list never reaches the command.
    assert_eq!(
        allowed_rebuild_argv(&["esbuild".into(), "core-js".into()]),
        svec(&[
            "npm",
            "rebuild",
            "--offline",
            "--no-audit",
            "--no-fund",
            "esbuild"
        ])
    );
}

#[test]
fn a_check_that_changed_the_tree_or_the_hidden_lockfile_mtime_fails_c2b() {
    let ok = json!([{"shape_changed": false, "hidden_lockfile_mtime_changed": false},
                    {"command": "lockfile_verifier", "shape_changed": false,
                     "hidden_lockfile_mtime_changed": false}]);
    let touched = json!([{"shape_changed": false, "hidden_lockfile_mtime_changed": true}]);
    let clone = |c: &Value| json!({"check_changes": c});
    assert!(no_check_changed_anything(&ok, &[clone(&ok)]));
    assert!(!no_check_changed_anything(&touched, &[clone(&ok)]));
    assert!(!no_check_changed_anything(
        &ok,
        &[clone(&ok), clone(&touched)]
    ));
    assert!(!no_check_changed_anything(&json!(null), &[]));
}

#[test]
fn the_verifier_must_report_clean_for_npm_and_is_not_asked_of_yarn() {
    let clean = json!([{"exit": 0}, {"lockfile_verifier": {"clean": true}}]);
    let dirty = json!([{"exit": 0}, {"lockfile_verifier": {"clean": false}}]);
    let none = json!([{"exit": 0}, {"lockfile_verifier": null}]);
    assert!(verifier_is_clean(Pm::Npm, &clean));
    assert!(!verifier_is_clean(Pm::Npm, &dirty));
    assert!(
        !verifier_is_clean(Pm::Npm, &none),
        "no lockfile to verify with"
    );
    assert!(verifier_is_clean(Pm::Yarn, &json!([{"exit": 0}])));
}
