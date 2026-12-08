//! BO-7 line G-1 (build-output advice for Go), owner-approved 2026-12-08.
//!
//! A copy of [`g1d_space.rs`] (which is unchanged): the same fresh `hdiutil`
//! APFS images, sandbox, free-space method and workload. What changes: the two
//! arms are **`go build` without and with `-trimpath`**, not plain Git against
//! the clone arm. Both arms create their worktrees with plain Git; both use
//! one shared, initially empty `GOCACHE` in the image. The line (fixed in
//! `docs/gates/gate-1e.md` section 0 before any run): `GOCACHE` growth with
//! `-trimpath` at most 50% of the growth without it, otherwise no Go advice.
//!
//! The build runs one worktree at a time (width 1) so that a cache hit across
//! worktrees never depends on which builds overlap. The other languages of
//! the copy are left in place and unused. This file measures and never
//! decides.
//!
//! ```text
//! TREEPOOL_G1E_REPOS=/outside/git/map.tsv TREEPOOL_G1E_PRIVATE=/outside/git/private \
//!   cargo test --release -p treepool-conformance --test g1e_go record_g1e_fetch -- --ignored --nocapture --test-threads=1
//! ... record_g1e_preflight ...
//! TREEPOOL_G1E_OUT=$PWD/docs/gates/data/g1e TREEPOOL_G1E_PAIRS=3 TREEPOOL_G1E_WIDTH=1 ... record_g1e ...
//! ```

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

/// The languages this harness knows how to restore and build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lang {
    Rust,
    Dotnet,
    Python,
    Go,
    Cpp,
}

impl Lang {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "rust" => Some(Self::Rust),
            "dotnet" => Some(Self::Dotnet),
            "python" => Some(Self::Python),
            "go" => Some(Self::Go),
            "cpp" => Some(Self::Cpp),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Dotnet => "dotnet",
            Self::Python => "python",
            Self::Go => "go",
            Self::Cpp => "cpp",
        }
    }

    /// Source-file extensions the edit may touch (a build input).
    fn source_exts(self) -> &'static [&'static str] {
        match self {
            Self::Rust => &["rs"],
            Self::Dotnet => &["cs"],
            Self::Python => &["py"],
            Self::Go => &["go"],
            Self::Cpp => &["cpp", "cc", "cxx"],
        }
    }

    /// Top-level directory names (anywhere in the path) whose bytes count as
    /// per-worktree dependencies. Cargo, NuGet, Go and the pip wheelhouse keep
    /// their packages in the shared cache inside the image, not in the
    /// worktree, so only a virtual environment qualifies.
    fn dep_dirs(self) -> &'static [&'static str] {
        match self {
            Self::Python => &[".venv"],
            _ => &[],
        }
    }
}

/// The programs a map entry may run. Anything else (a shell, a downloader, a
/// package manager of another language, `sudo`) is refused before it starts.
fn allowed_program(argv0: &str) -> bool {
    let base = Path::new(argv0)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    matches!(
        base,
        "cargo" | "dotnet" | "go" | "cmake" | "python" | "python3.12" | "uv"
    )
}

/// `a b ;; c d` into `[[a, b], [c, d]]`.
fn split_commands(s: &str) -> Vec<Vec<String>> {
    s.split(";;")
        .map(|c| c.split_whitespace().map(str::to_string).collect::<Vec<_>>())
        .filter(|c| !c.is_empty())
        .collect()
}

/// `{cache}` and `{seed}` placeholders of a command, resolved.
fn resolve(argv: &[String], cache: &Path) -> Vec<String> {
    argv.iter()
        .map(|a| a.replace("{cache}", &cache.to_string_lossy()))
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

/// The per-process sandbox profile. Every command of a measured run uses it:
///
/// * no outbound network except loopback (`allow_network` false);
/// * no file write anywhere except under `write_root` (the image, or for the
///   fetch the seed directory), `/dev` and the per-user temporary folders that
///   Apple's tools use regardless of `TMPDIR`.
///
/// No privilege and no system setting are involved.
///
/// `.NET` and MSBuild create a named-mutex directory (`/tmp/.dotnet`), pipe
/// files (`/tmp/CoreFxPipe_*`) and a work directory (`/tmp/MSBuild<pid>`) that
/// ignore `TMPDIR`; for C# only, writes to those three names are allowed too.
/// (Without them a multi-project restore hangs: found with the sandbox log.)
fn sandbox_profile(write_root: &Path, allow_network: bool, lang: Lang) -> String {
    let mut p = String::from("(version 1)(allow default)");
    if !allow_network {
        p.push_str("(deny network-outbound (remote ip))");
        p.push_str("(allow network-outbound (remote ip \"localhost:*\"))");
    }
    p.push_str("(deny file-write*)");
    p.push_str(&format!(
        "(allow file-write* (subpath \"{}\") (subpath \"/dev\") (subpath \"/private/var/folders\"))",
        write_root.display()
    ));
    if lang == Lang::Dotnet {
        p.push_str(
            "(allow file-write* (regex #\"^/private/tmp/(\\.dotnet|CoreFxPipe_|MSBuild)\"))",
        );
    }
    p
}

/// Added for BO-7: file **reads** of the user's real tool caches are denied as
/// well as unused (the environment already points every cache into the image).
/// `home` is the host user's home directory.
fn read_deny_rules(home: &Path) -> String {
    let mut p = String::new();
    for sub in [
        ".cache",
        "Library/Caches",
        "go",
        ".ccache",
        ".cargo",
        ".npm",
    ] {
        p.push_str(&format!(
            "(deny file-read* (subpath \"{}\"))",
            home.join(sub).display()
        ));
    }
    p
}

// ---------------------------------------------------------------------------
// Default tests of the pure helpers

// ---------------------------------------------------------------------------

#[test]
fn reduction_is_one_minus_the_ratio_and_needs_something_to_divide() {
    assert_eq!(reduction(200, 50), Some(0.75));
    assert_eq!(reduction(0, 0), None);
    assert_eq!(reduction(-5, 3), None);
}

#[test]
fn the_gap_between_arms_needs_the_noise_floor_to_be_quoted() {
    assert!(gap_above_floor(200 * MIB as i64, 100 * MIB as i64));
    assert!(!gap_above_floor(200 * MIB as i64, 160 * MIB as i64));
    assert!(gap_above_floor(100 * MIB as i64, 200 * MIB as i64));
}

#[test]
fn a_reason_is_stored_as_its_variant_name_only() {
    #[derive(Debug)]
    #[allow(dead_code)]
    enum R {
        HooksPath { path: String },
    }
    let k = reason_key(R::HooksPath {
        path: "/private/x".into(),
    });
    assert_eq!(k, "HooksPath");
}

#[test]
fn scrub_removes_the_original_path_and_name_and_caps_the_length() {
    let secrets = vec![
        "/outside/private-repo".to_string(),
        "private-repo".to_string(),
    ];
    let s = scrub("error in /outside/private-repo/src: private-repo", &secrets);
    assert!(!s.contains("private-repo"), "{s}");
    assert!(s.contains("<repo>"));
    assert!(scrub(&"a".repeat(1000), &secrets).len() <= 300);
}

#[test]
fn only_the_listed_programs_may_run() {
    for ok in [
        "cargo",
        "dotnet",
        "go",
        "cmake",
        "uv",
        "python3.12",
        "/opt/homebrew/opt/python@3.12/bin/python3.12",
        ".venv/bin/python",
    ] {
        assert!(allowed_program(ok), "{ok}");
    }
    for bad in [
        "sh", "bash", "zsh", "curl", "wget", "sudo", "npm", "pnpm", "git", "rm", "ssh", "env",
        "make", "",
    ] {
        assert!(!allowed_program(bad), "{bad}");
    }
}

#[test]
fn commands_split_on_double_semicolons_and_placeholders_resolve() {
    let cmds = split_commands("cargo fetch --locked ;; cargo build -p x ;;  ;; ");
    assert_eq!(cmds.len(), 2);
    assert_eq!(cmds[1], vec!["cargo", "build", "-p", "x"]);
    let r = resolve(
        &["--find-links".into(), "{cache}/wheels".into()],
        Path::new("/mnt/cache"),
    );
    assert_eq!(r, vec!["--find-links", "/mnt/cache/wheels"]);
}

#[test]
fn only_the_trim_arm_adds_trimpath_and_both_share_one_cache_in_the_image() {
    let mnt = Path::new("/Volumes/img");
    let mk = |trimpath: bool| Ctx {
        lang: Lang::Go,
        home: mnt.join("home"),
        tmp: mnt.join("tmp"),
        cache: mnt.join("cache"),
        mount: mnt.to_path_buf(),
        toolchain_bin: None,
        private: PathBuf::from("/p"),
        fetching: false,
        trimpath,
    };
    let env = |c: &Ctx| -> HashMap<String, String> { tool_env(c).into_iter().collect() };
    let (without, with) = (env(&mk(false)), env(&mk(true)));
    assert_eq!(without["GOFLAGS"], "-mod=readonly");
    assert_eq!(with["GOFLAGS"], "-mod=readonly -trimpath");
    assert_eq!(without["GOCACHE"], with["GOCACHE"]);
    assert!(with["GOCACHE"].starts_with("/Volumes/img/"));
}

#[test]
fn the_real_tool_caches_of_the_user_are_not_readable() {
    let r = read_deny_rules(Path::new("/Users/someone"));
    for c in ["/.cache", "/Library/Caches", "/go", "/.ccache"] {
        assert!(r.contains(&format!(
            "(deny file-read* (subpath \"/Users/someone{c}\"))"
        )));
    }
    assert!(!r.contains("allow"));
}

#[test]
fn the_sandbox_denies_the_network_and_every_write_outside_the_image() {
    let p = sandbox_profile(Path::new("/Volumes/img"), false, Lang::Rust);
    assert!(p.contains("(deny network-outbound (remote ip))"));
    assert!(p.contains("(allow network-outbound (remote ip \"localhost:*\"))"));
    assert!(p.contains("(deny file-write*)"));
    // The one place writes are allowed again is the image, /dev and the
    // per-user temporary folders: no home directory, no repository.
    assert!(p.contains("(subpath \"/Volumes/img\")"));
    assert!(!p.contains("/Users"));
    // The deny comes before the allow: the last matching rule wins.
    assert!(p.find("(deny file-write*)") < p.find("(allow file-write*"));
    // The fetch may use the network, and still not write outside its directory.
    assert!(
        !p.contains(".dotnet"),
        "only C# gets the one extra directory"
    );
    let d = sandbox_profile(Path::new("/Volumes/img"), false, Lang::Dotnet);
    assert!(d.contains("/private/tmp/(\\.dotnet|CoreFxPipe_|MSBuild)"));
    let f = sandbox_profile(Path::new("/seed"), true, Lang::Go);
    assert!(!f.contains("deny network-outbound"));
    assert!(f.contains("(deny file-write*)"));
}

#[test]
fn the_edit_file_is_the_first_build_input_under_the_prefix() {
    let files = vec![
        ("zeta/a.rs".to_string(), 5000),
        ("src/a_test.rs".to_string(), 5000),
        ("src/tiny.rs".to_string(), 10),
        ("src/readme.md".to_string(), 5000),
        ("src/__mocks__/m.rs".to_string(), 5000),
        ("src/huge.rs".to_string(), 5 * MIB),
        ("src/zz.rs".to_string(), 5000),
        ("src/main.rs".to_string(), 5000),
        ("src/other.go".to_string(), 5000),
    ];
    assert_eq!(
        pick_build_input(&files, "src/", &["rs"]).as_deref(),
        Some("src/main.rs")
    );
    assert_eq!(
        pick_build_input(&files, "", &["go"]).as_deref(),
        Some("src/other.go")
    );
    assert_eq!(pick_build_input(&files, "nowhere/", &["rs"]), None);
    assert_eq!(pick_build_input(&[], "", &["rs"]), None);
}

#[test]
fn bytes_are_split_into_tracked_dependencies_and_output() {
    let tracked: HashSet<String> = ["a/src/x.py", "pyproject.toml"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let deps = Lang::Python.dep_dirs();
    assert_eq!(
        categorize("pyproject.toml", &tracked, deps),
        Category::Tracked
    );
    assert_eq!(categorize(".venv/lib/x.py", &tracked, deps), Category::Deps);
    assert_eq!(categorize("a/src/x.py", &tracked, deps), Category::Tracked);
    assert_eq!(
        categorize("a/__pycache__/x.pyc", &tracked, deps),
        Category::Output
    );
    // Languages that keep packages in the shared cache have no dependency
    // directory in a worktree: everything untracked is build output.
    assert_eq!(
        categorize("target/debug/x", &tracked, Lang::Rust.dep_dirs()),
        Category::Output
    );
}

#[test]
fn the_volume_is_large_enough_for_the_copy_every_worktree_and_the_seed() {
    let mib = volume_mib_for(50 * MIB, 20 * MIB, 1500, 5, 300, 400);
    assert!(mib >= 2048 + 150 + 8 * 13 + 6 * 600 + 3 * 400, "{mib}");
}

#[test]
fn the_map_file_is_read_as_ten_columns() {
    let dir = std::env::temp_dir().join(format!("g1e-map-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let f = dir.join("m.tsv");
    fs::write(
        &f,
        "# note\nR8\trust, big\trust\t/x/y\t5\tcargo fetch --locked --offline\tcargo build --locked --offline -p p\tsrc/p/\t800\tcargo fetch --locked\nR9\tbad\tcobol\t/z\t3\tx\tx\t-\t0\t-\nR10\tshort\n\nR11\tshell\trust\t/z\t3\tsh -c boom\tcargo build\t-\t0\t-\nR12\tnodeps\tcpp\t/q\t2\t-\tcmake --build b\t-\t10\t-\n",
    )
    .unwrap();
    let specs = read_map(&f);
    fs::remove_dir_all(&dir).ok();
    assert_eq!(
        specs.len(),
        2,
        "an unknown language, a short line and a program outside the list are dropped"
    );
    assert_eq!(specs[1].label, "R12");
    assert!(specs[1].deps.is_empty() && specs[1].fetch.is_empty());
    assert_eq!(specs[0].label, "R8");
    assert_eq!(specs[0].lang, Lang::Rust);
    assert_eq!(specs[0].n, 5);
    assert_eq!(specs[0].deps.len(), 1);
    assert_eq!(
        specs[0].build[0],
        vec!["cargo", "build", "--locked", "--offline", "-p", "p"]
    );
    assert_eq!(specs[0].edit_prefix, "src/p/");
    assert_eq!(specs[0].proj_mib, 800);
    assert_eq!(specs[0].fetch.len(), 1);
}

#[test]
fn every_command_is_offline_and_every_cache_lives_in_the_image() {
    let mnt = Path::new("/Volumes/img");
    let ctx = Ctx {
        lang: Lang::Rust,
        home: mnt.join("home"),
        tmp: mnt.join("tmp"),
        cache: mnt.join("cache"),
        mount: mnt.to_path_buf(),
        toolchain_bin: None,
        private: PathBuf::from("/p"),
        fetching: false,
        trimpath: false,
    };
    let env_of = |lang: Lang| -> HashMap<String, String> {
        let c = Ctx {
            lang,
            ..ctx.clone_shape()
        };
        tool_env(&c).into_iter().collect()
    };
    let rust = env_of(Lang::Rust);
    assert_eq!(rust["CARGO_NET_OFFLINE"], "true");
    assert!(rust["CARGO_HOME"].starts_with("/Volumes/img/"));
    let dn = env_of(Lang::Dotnet);
    assert!(dn["NUGET_PACKAGES"].starts_with("/Volumes/img/"));
    assert_eq!(dn["MSBUILDDISABLENODEREUSE"], "1");
    assert_eq!(dn["DOTNET_CLI_USE_MSBUILD_SERVER"], "0");
    assert_eq!(dn["DOTNET_CLI_TELEMETRY_OPTOUT"], "1");
    let go = env_of(Lang::Go);
    assert_eq!(go["GOPROXY"], "off");
    assert_eq!(go["GOTOOLCHAIN"], "local");
    assert!(go["GOMODCACHE"].starts_with("/Volumes/img/"));
    assert!(go["GOCACHE"].starts_with("/Volumes/img/"));
    let py = env_of(Lang::Python);
    assert_eq!(py["PIP_CONFIG_FILE"], "/dev/null");
    assert_eq!(py["PIP_NO_INDEX"], "1");
    for e in [&rust, &dn, &go, &py] {
        assert!(e["HOME"].starts_with("/Volumes/img/"));
        assert!(e["TMPDIR"].starts_with("/Volumes/img/"));
        assert!(!e.contains_key("GITHUB_TOKEN"));
    }
    // The fetch is the only place the pip index and the Go proxy may be used.
    let fetch = Ctx {
        fetching: true,
        lang: Lang::Go,
        ..ctx.clone_shape()
    };
    let fe: HashMap<String, String> = tool_env(&fetch).into_iter().collect();
    assert_eq!(fe["GOPROXY"], "https://proxy.golang.org");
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
        "cargo": tool("cargo", &["--version"]),
        "dotnet": tool("dotnet", &["--version"]),
        "go": tool("go", &["version"]),
        "python": tool("/opt/homebrew/opt/python@3.12/bin/python3.12", &["--version"]),
        "uv": tool("uv", &["--version"]),
        "cmake": tool("cmake", &["--version"]).lines().next().unwrap_or("").to_string(),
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
        .env("GIT_AUTHOR_NAME", "Treepool G1e")
        .env("GIT_AUTHOR_EMAIL", "g1e@example.invalid")
        .env("GIT_COMMITTER_NAME", "Treepool G1e")
        .env("GIT_COMMITTER_EMAIL", "g1e@example.invalid")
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
    lang: Lang,
    path: PathBuf,
    n: usize,
    /// Per-worktree dependency restore (offline), as argv lists.
    deps: Vec<Vec<String>>,
    /// The repository's own declared build, as argv lists.
    build: Vec<Vec<String>>,
    /// Prefix of the tracked path to pick the edited build input from.
    edit_prefix: String,
    /// Projected MiB per worktree for dependencies and build, for sizing.
    proj_mib: u64,
    /// The one networked fetch of lockfile-pinned packages (or empty).
    fetch: Vec<Vec<String>>,
}

/// Columns, tab separated: label, class, language, path, worktrees, deps
/// commands or `-`, build commands, edit-path prefix or `-`, projected MiB per
/// worktree, fetch commands or `-`. Commands are `;;` separated argv lists and
/// may use `{cache}`. A line with an unknown language, a missing column or a
/// program outside [`allowed_program`] is dropped.
fn read_map(path: &Path) -> Vec<RepoSpec> {
    let text = fs::read_to_string(path).expect("repository map file");
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let mut p = l.split('\t');
            let label = p.next()?.trim().to_string();
            let class = p.next()?.trim().to_string();
            let lang = Lang::parse(p.next()?.trim())?;
            let path = PathBuf::from(p.next()?.trim());
            let n = p.next()?.trim().parse().ok()?;
            let deps_col = p.next()?.trim();
            let deps = if deps_col == "-" {
                Vec::new()
            } else {
                split_commands(deps_col)
            };
            let build = split_commands(p.next()?);
            let prefix = p.next()?.trim();
            let proj_mib = p.next()?.trim().parse().ok()?;
            let fetch_col = p.next()?.trim();
            let fetch = if fetch_col == "-" {
                Vec::new()
            } else {
                split_commands(fetch_col)
            };
            let all = deps.iter().chain(build.iter()).chain(fetch.iter());
            if build.is_empty() || !all.clone().all(|c| allowed_program(&c[0])) {
                return None;
            }
            Some(RepoSpec {
                label,
                class,
                lang,
                path,
                n,
                deps,
                build,
                edit_prefix: if prefix == "-" {
                    String::new()
                } else {
                    prefix.to_string()
                },
                proj_mib,
                fetch,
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
// Running restores and builds
// ---------------------------------------------------------------------------

/// What a command may see: a throwaway `HOME` and `TMPDIR` inside the image,
/// the package caches by explicit variable (all inside the image, or the seed
/// directory for the fetch), no token and nothing else from the user's
/// environment.
struct Ctx {
    lang: Lang,
    home: PathBuf,
    tmp: PathBuf,
    /// The package caches: `<image>/cache`, or the seed directory in the fetch.
    cache: PathBuf,
    /// The only place writes are allowed: the image, or the seed directory.
    mount: PathBuf,
    /// Directory of the Rust toolchain's `cargo` and `rustc`, put first on `PATH`.
    toolchain_bin: Option<PathBuf>,
    /// Command output goes here (outside Git, deleted by the operator).
    private: PathBuf,
    /// The one networked step. Never true in a measured run.
    fetching: bool,
    /// BO-7 G-1: whether the Go build adds `-trimpath`.
    trimpath: bool,
}

impl Ctx {
    #[cfg(test)]
    fn clone_shape(&self) -> Ctx {
        Ctx {
            lang: self.lang,
            home: self.home.clone(),
            tmp: self.tmp.clone(),
            cache: self.cache.clone(),
            mount: self.mount.clone(),
            toolchain_bin: self.toolchain_bin.clone(),
            private: self.private.clone(),
            fetching: self.fetching,
            trimpath: self.trimpath,
        }
    }
}

fn path_for(ctx: &Ctx) -> String {
    let base = std::env::var("PATH").unwrap_or_default();
    match &ctx.toolchain_bin {
        Some(b) => format!("{}:{base}", b.display()),
        None => base,
    }
}

fn tool_env(ctx: &Ctx) -> Vec<(String, String)> {
    let cache = |sub: &str| ctx.cache.join(sub).to_string_lossy().into_owned();
    let mut env: Vec<(String, String)> = vec![
        ("PATH".into(), path_for(ctx)),
        ("HOME".into(), ctx.home.to_string_lossy().into_owned()),
        ("TMPDIR".into(), ctx.tmp.to_string_lossy().into_owned()),
        ("LANG".into(), "en_US.UTF-8".into()),
        ("CI".into(), "1".into()),
        ("NO_COLOR".into(), "1".into()),
        ("DO_NOT_TRACK".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
    ];
    let mut add = |k: &str, v: String| env.push((k.to_string(), v));
    match ctx.lang {
        Lang::Rust => {
            add("CARGO_HOME", cache("cargo"));
            add("CARGO_TERM_COLOR", "never".into());
            add("CARGO_INCREMENTAL", "1".into());
            if !ctx.fetching {
                add("CARGO_NET_OFFLINE", "true".into());
            }
        }
        Lang::Dotnet => {
            add("DOTNET_CLI_HOME", ctx.home.to_string_lossy().into_owned());
            add("NUGET_PACKAGES", cache("nuget"));
            add("DOTNET_NOLOGO", "1".into());
            add("DOTNET_CLI_TELEMETRY_OPTOUT", "1".into());
            add("DOTNET_SKIP_FIRST_TIME_EXPERIENCE", "1".into());
            add("DOTNET_ADD_GLOBAL_TOOLS_TO_PATH", "0".into());
            add("DOTNET_MULTILEVEL_LOOKUP", "0".into());
            // No detached build servers: they would hold the image open.
            add("MSBUILDDISABLENODEREUSE", "1".into());
            add("DOTNET_CLI_USE_MSBUILD_SERVER", "0".into());
            add("UseSharedCompilation", "false".into());
        }
        Lang::Python => {
            add("PIP_CONFIG_FILE", "/dev/null".into());
            add("PIP_DISABLE_PIP_VERSION_CHECK", "1".into());
            add("PIP_NO_INPUT", "1".into());
            add("UV_NO_CONFIG", "1".into());
            add("UV_CACHE_DIR", cache("uv"));
            if !ctx.fetching {
                add("PIP_NO_INDEX", "1".into());
            }
        }
        Lang::Go => {
            add("GOMODCACHE", cache("gomod"));
            add("GOCACHE", cache("gocache"));
            add("GOPATH", cache("gopath"));
            add(
                "GOFLAGS",
                if ctx.trimpath {
                    "-mod=readonly -trimpath".into()
                } else {
                    "-mod=readonly".into()
                },
            );
            add("GOTOOLCHAIN", "local".into());
            add("GOTELEMETRY", "off".into());
            add("GOSUMDB", "off".into());
            add(
                "GOPROXY",
                if ctx.fetching {
                    "https://proxy.golang.org".into()
                } else {
                    "off".into()
                },
            );
        }
        Lang::Cpp => {}
    }
    env
}

/// One command; its exit code (`-1` if it could not start). Output is written
/// to a private file, never printed or stored in a record.
fn run_cmd(ctx: &Ctx, argv: &[String], cwd: &Path, log: &str) -> i32 {
    if argv.is_empty() || !allowed_program(&argv[0]) {
        return -1;
    }
    let Ok(out) = fs::File::create(ctx.private.join(log)) else {
        return -1;
    };
    let Ok(err) = out.try_clone() else {
        return -1;
    };
    let mut profile = sandbox_profile(&ctx.mount, ctx.fetching, ctx.lang);
    if let Some(h) = std::env::var_os("HOME") {
        profile.push_str(&read_deny_rules(Path::new(&h)));
    }
    let mut cmd = Command::new("sandbox-exec");
    cmd.args(["-p", &profile]).args(argv);
    cmd.current_dir(cwd)
        .env_clear()
        .envs(tool_env(ctx))
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    cmd.status().ok().and_then(|s| s.code()).unwrap_or(-1)
}

/// A list of commands in one directory, stopping at the first failure; the
/// exit code of the first failing one, or 0.
fn run_seq(ctx: &Ctx, cmds: &[Vec<String>], cwd: &Path, tag: &str) -> i32 {
    for (i, c) in cmds.iter().enumerate() {
        let code = run_cmd(ctx, &resolve(c, &ctx.cache), cwd, &format!("{tag}-{i}.log"));
        if code != 0 {
            return code;
        }
    }
    0
}

/// Runs the command list once per worktree, `width` at a time; exit codes in
/// order.
fn run_all(
    ctx: &Ctx,
    cmds: &[Vec<String>],
    trees: &[PathBuf],
    width: usize,
    tag: &str,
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
                let code = run_seq(ctx, cmds, &trees[i], &format!("{tag}-{i}"));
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
            let tmp = file.with_extension("g1esave");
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
    seed: &'a Path,
    toolchain_bin: Option<&'a Path>,
    /// Override of the worktree count (the preflight uses 2).
    n: usize,
    preflight: bool,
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
        "line": "1e",
        "label": spec.label,
        "class": spec.class,
        "lang": spec.lang.label(),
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
    let seed_bytes = alloc_of(r.seed, false).0;
    let vol_mib = volume_mib_for(
        git_bytes,
        tracked_bytes,
        files,
        n,
        spec.proj_mib,
        seed_bytes.div_ceil(MIB),
    );
    if let Some(free) = host_free(&std::env::temp_dir()) {
        // The image's backing file can grow to about the plain arm's total.
        let projected =
            (tracked_bytes + spec.proj_mib * MIB) * (n as u64 + 1) + 3 * git_bytes + 2 * seed_bytes;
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
        lang: spec.lang,
        home: mnt.join("home"),
        tmp: mnt.join("tmp"),
        cache: mnt.join("cache"),
        mount: mnt.clone(),
        toolchain_bin: r.toolchain_bin.map(Path::to_path_buf),
        private: r.private.to_path_buf(),
        fetching: false,
        trimpath: r.arm == "trim",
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
    let edit = pick_build_input(&tracked, &spec.edit_prefix, spec.lang.source_exts());
    let src_tracked: Vec<PathBuf> = tracked.iter().map(|(p, _)| src.join(p)).collect();
    let dep_dirs = spec.lang.dep_dirs();

    let arm = CloneArm::new();
    let load_before = load1();
    let baseline = settled_free(&vol);
    let git_at_baseline = alloc_of(&src.join(".git"), false).0;
    let scratch_at_baseline = alloc_of(&ctx.home, false).0 + alloc_of(&ctx.tmp, false).0;
    let cache_at_baseline = alloc_of(&ctx.cache, false).0;
    let gocache = ctx.cache.join("gocache");
    let gocache_at_baseline = alloc_of(&gocache, false).0;
    let t_all = Instant::now();
    let scratch = [ctx.home.as_path(), ctx.tmp.as_path()];
    let detail = |wts: &[PathBuf], ext: bool| {
        breakdown(
            &src,
            &src_tracked,
            wts,
            &tracked_rel,
            dep_dirs,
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
        let (d, exists) = create_on("plain", &arm, &req);
        decisions.push(d);
        if exists {
            made.push(to);
        }
    }
    let created = free_reading(&vol, baseline);
    let created_detail = detail(&made, true);

    // 2. Dependencies in every worktree: lockfile only, offline, from the
    //    cache inside the image.
    let deps_codes = run_all(&ctx, &spec.deps, &made, r.width, "deps");
    let deps_failed = deps_codes.iter().filter(|c| **c != 0).count();
    let deps = free_reading(&vol, baseline);
    let deps_detail = detail(&made, false);

    // 3. Build in every worktree (the repository's own declared build).
    let build_codes = if deps_failed == 0 {
        run_all(&ctx, &spec.build, &made, r.width, "build")
    } else {
        vec![-2; made.len()]
    };
    let build_failed = build_codes.iter().filter(|c| **c != 0).count();
    let built = free_reading(&vol, baseline);
    let gocache_built = alloc_of(&gocache, false).0;
    let built_detail = detail(&made, false);

    // 4. Edit one build input in every worktree and rebuild.
    let mut edit_errors = 0usize;
    let mut rebuild_codes = vec![];
    let mut revert_codes = vec![];
    let (edited, reverted, reverted_detail);
    let mut diff_clean_after_revert = 0usize;
    if let (Some(rel), 0, 0) = (&edit, deps_failed, build_failed) {
        for (i, w) in made.iter().enumerate() {
            if !edit_file(&w.join(rel), i % 2 == 1) {
                edit_errors += 1;
            }
        }
        rebuild_codes = run_all(&ctx, &spec.build, &made, r.width, "rebuild");
        edited = free_reading(&vol, baseline);
        // 5. Revert every edit with Git and rebuild.
        for w in &made {
            if git_run(r.scratch_home, w, &["checkout", "--", rel]).is_err() {
                edit_errors += 1;
            }
        }
        revert_codes = run_all(&ctx, &spec.build, &made, r.width, "revert");
        reverted = free_reading(&vol, baseline);
        diff_clean_after_revert = made
            .iter()
            .filter(|w| tracked_unchanged(r.scratch_home, w))
            .count();
        reverted_detail = detail(&made, true);
    } else {
        edited = Value::Null;
        reverted = Value::Null;
        reverted_detail = Value::Null;
    }
    if spec.lang == Lang::Dotnet {
        // Nothing may outlive the image: stop any build server of this run.
        let stop: Vec<String> = ["dotnet", "build-server", "shutdown"]
            .map(String::from)
            .to_vec();
        run_cmd(&ctx, &stop, &mnt, "shutdown.log");
    }
    let rebuild_failed = rebuild_codes.iter().filter(|c| **c != 0).count();
    let revert_failed = revert_codes.iter().filter(|c| **c != 0).count();
    let wall_s = t_all.elapsed().as_secs_f64();
    let git_end = alloc_of(&src.join(".git"), false).0;
    let cache_end = alloc_of(&ctx.cache, false).0;
    let gocache_end = alloc_of(&gocache, false).0;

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
        && deps_failed == 0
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
        "seed_bytes": seed_bytes,
        "decisions": counts,
        "created_worktrees": made.len(),
        "network_used": false,
        "failed": {"deps": deps_failed, "build": build_failed,
                   "rebuild": rebuild_failed, "revert": revert_failed,
                   "edit": edit_errors},
        "edit_file_chosen": edit.is_some(),
        "diff_clean_after_revert": diff_clean_after_revert,
        "free_baseline": baseline,
        "git_dir_alloc_at_baseline": git_at_baseline,
        "git_dir_alloc_at_end": git_end,
        "scratch_alloc_at_baseline": scratch_at_baseline,
        "shared_cache_alloc_at_baseline": cache_at_baseline,
        "shared_cache_alloc_at_end": cache_end,
        "trimpath": r.arm == "trim",
        "gocache_alloc_at_baseline": gocache_at_baseline,
        "gocache_alloc_after_build": gocache_built,
        "gocache_alloc_at_end": gocache_end,
        "stages": {
            "created": created,
            "deps": deps,
            "built": built,
            "edited": edited,
            "reverted": reverted,
        },
        "detail": {
            "created": created_detail,
            "deps": deps_detail,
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
// Setup, fetch, preflight, measurement
// ---------------------------------------------------------------------------

/// The directory of the Rust toolchain's `cargo` and `rustc`, resolved
/// read-only from a neutral directory so no repository's toolchain file
/// applies and no component is installed.
fn rust_toolchain_bin(neutral: &Path) -> Option<PathBuf> {
    let out = Command::new("rustup")
        .args(["which", "cargo"])
        .current_dir(neutral)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then(|| {
        PathBuf::from(String::from_utf8_lossy(&out.stdout).trim())
            .parent()
            .map(Path::to_path_buf)
    })?
}

struct Setup {
    specs: Vec<RepoSpec>,
    private: PathBuf,
    home: PathBuf,
    toolchain: Option<PathBuf>,
}

fn setup() -> Setup {
    let map = std::env::var_os("TREEPOOL_G1E_REPOS").expect("TREEPOOL_G1E_REPOS");
    let private =
        PathBuf::from(std::env::var_os("TREEPOOL_G1E_PRIVATE").expect("TREEPOOL_G1E_PRIVATE"));
    fs::create_dir_all(&private).expect("private dir");
    let home = std::env::temp_dir().join(format!("g1e-home-{}", std::process::id()));
    fs::create_dir_all(&home).expect("scratch HOME");
    let toolchain = rust_toolchain_bin(&home);
    Setup {
        specs: read_map(Path::new(&map)),
        private,
        home,
        toolchain,
    }
}

fn seed_dir(private: &Path, spec: &RepoSpec) -> PathBuf {
    private.join(format!("seed-{}", spec.label))
}

fn only(label: &str) -> bool {
    std::env::var("TREEPOOL_G1E_ONLY")
        .ok()
        .is_none_or(|o| o.split(',').any(|x| x == label))
}

/// The one networked step per repository: fill the seed directory with the
/// lockfile-pinned packages. It runs in a disposable clone, with the network
/// but with no file write outside the seed directory and the clone, with a
/// throwaway `HOME` and the scrubbed environment. It reads lockfiles and
/// fetches pinned packages; it never builds and runs no project script.
#[test]
#[ignore = "measurement: reads the owner's repository map (outside Git); see the module comment"]
fn record_g1e_fetch() {
    let s = setup();
    for spec in &s.specs {
        if !only(&spec.label) {
            continue;
        }
        let seed = seed_dir(&s.private, spec);
        fs::create_dir_all(&seed).expect("seed dir");
        let mut codes: Vec<i32> = Vec::new();
        if !spec.fetch.is_empty() {
            let work = s.private.join(format!("fetch-work-{}", spec.label));
            fs::remove_dir_all(&work).ok();
            fs::create_dir_all(work.join("home")).ok();
            fs::create_dir_all(work.join("tmp")).ok();
            let src = work.join("src");
            let cloned = git_run(
                &s.home,
                &work,
                &[
                    "clone",
                    "--local",
                    "--no-hardlinks",
                    "--quiet",
                    &spec.path.to_string_lossy(),
                    &src.to_string_lossy(),
                ],
            )
            .is_ok();
            if cloned {
                let ctx = Ctx {
                    lang: spec.lang,
                    home: work.join("home"),
                    tmp: work.join("tmp"),
                    cache: seed.clone(),
                    // The seed directory and the clone are both under `private`.
                    mount: s.private.clone(),
                    toolchain_bin: s.toolchain.clone(),
                    private: s.private.clone(),
                    fetching: true,
                    trimpath: false,
                };
                for (i, c) in spec.fetch.iter().enumerate() {
                    let code = run_cmd(
                        &ctx,
                        &resolve(c, &seed),
                        &src,
                        &format!("fetch-{}-{i}.log", spec.label),
                    );
                    codes.push(code);
                    if code != 0 {
                        break;
                    }
                }
            } else {
                codes.push(-1);
            }
            fs::remove_dir_all(&work).ok();
        }
        let (bytes, _logical, nfiles) = alloc_of(&seed, false);
        let rec = json!({"kind": "fetch", "label": spec.label, "class": spec.class,
                         "lang": spec.lang.label(), "exit_codes": codes,
                         "ok": codes.iter().all(|c| *c == 0),
                         "seed_alloc_bytes": bytes, "seed_files": nfiles});
        eprintln!(
            "fetch {} lang={} ok={} seed_mib={:.1} files={}",
            spec.label,
            spec.lang.label(),
            rec["ok"],
            bytes as f64 / MIB as f64,
            nfiles
        );
        if let Some(out) = out_dir() {
            append_jsonl(&out, "fetch.jsonl", &rec);
        }
    }
    fs::remove_dir_all(&s.home).ok();
}

/// Preflight: the plain arm, two worktrees, per repository; checks that the
/// workload runs at all in the sandbox. Writes a record only if
/// `TREEPOOL_G1E_OUT` is set.
#[test]
#[ignore = "measurement: reads the owner's repository map (outside Git); see the module comment"]
fn record_g1e_preflight() {
    let s = setup();
    for spec in &s.specs {
        if !only(&spec.label) {
            continue;
        }
        let Ok(sizes) = original_sizes(&s.home, &spec.path) else {
            eprintln!("preflight {} skipped at sizes", spec.label);
            continue;
        };
        let seed = seed_dir(&s.private, spec);
        let rec = repo_arm(&Run {
            spec,
            pair: 0,
            position: 0,
            arm: "notrim",
            sizes,
            scratch_home: &s.home,
            private: &s.private,
            seed: &seed,
            toolchain_bin: s.toolchain.as_deref(),
            n: env_usize("TREEPOOL_G1E_PREFLIGHT_N", 2),
            preflight: true,
            width: 1,
        });
        let mib = |v: &Value| v.as_f64().map(|b| (b / MIB as f64 * 10.0).round() / 10.0);
        let st = &rec["stages"];
        eprintln!(
            "preflight {} valid={} skipped={} failed={} created_mib={:?} deps_mib={:?} built_mib={:?} reverted_mib={:?} tracked_files={} tracked_mib={:?}",
            spec.label,
            rec["valid"],
            rec["skipped"],
            rec["failed"],
            mib(&st["created"]["cost_bytes"]),
            mib(&st["deps"]["cost_bytes"]),
            mib(&st["built"]["cost_bytes"]),
            mib(&st["reverted"]["cost_bytes"]),
            rec["tracked_files"],
            mib(&rec["tracked_bytes"]),
        );
        if let Some(out) = out_dir() {
            append_jsonl(&out, "preflight.jsonl", &rec);
        }
    }
    fs::remove_dir_all(&s.home).ok();
}

#[test]
#[ignore = "measurement: reads the owner's repository map (outside Git); see the module comment"]
fn record_g1e() {
    let Some(dir) = out_dir() else {
        eprintln!("TREEPOOL_G1E_OUT is not set: nothing to write");
        return;
    };
    let s = setup();
    let pairs = env_usize("TREEPOOL_G1E_PAIRS", 3);
    let width = env_usize("TREEPOOL_G1E_WIDTH", 1);
    append_jsonl(
        &dir,
        "host.jsonl",
        &json!({"kind": "line1e", "repos": s.specs.len(), "pairs": pairs, "width": width,
                "host": host_record()}),
    );
    for spec in &s.specs {
        if !only(&spec.label) {
            continue;
        }
        let Ok(sizes) = original_sizes(&s.home, &spec.path) else {
            let rec = json!({"line": "1e", "label": spec.label, "class": spec.class,
                             "skipped": true, "stage": "sizes"});
            append_jsonl(&dir, "line1e.jsonl", &rec);
            continue;
        };
        let seed = seed_dir(&s.private, spec);
        for pair in 0..pairs {
            let arms = match ArmOrder::for_pair(pair) {
                ArmOrder::OracleFirst => ["notrim", "trim"],
                ArmOrder::SubjectFirst => ["trim", "notrim"],
            };
            for (position, arm) in arms.iter().enumerate() {
                let rec = repo_arm(&Run {
                    spec,
                    pair,
                    position,
                    arm,
                    sizes,
                    scratch_home: &s.home,
                    private: &s.private,
                    seed: &seed,
                    toolchain_bin: s.toolchain.as_deref(),
                    n: spec.n,
                    preflight: false,
                    width,
                });
                eprintln!(
                    "line1e {} pair={pair} arm={arm} skipped={} valid={} failed={} created={:?} reverted={:?} load1={:?}",
                    spec.label,
                    rec["skipped"],
                    rec["valid"],
                    rec["failed"],
                    rec["stages"]["created"]["cost_bytes"],
                    rec["stages"]["reverted"]["cost_bytes"],
                    rec["load1_before"]
                );
                append_jsonl(&dir, "line1e.jsonl", &rec);
            }
        }
    }
    fs::remove_dir_all(&s.home).ok();
}
