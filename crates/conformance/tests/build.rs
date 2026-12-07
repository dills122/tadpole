//! S6 build-heavy scenario on the clone arm at 10 worktrees (backlog v2 item
//! 1.12).
//!
//! A real `cargo build` runs in the source worktree and in every one of 10
//! worktrees, on a dependency-free Rust crate (fixture `BuildHeavy`), through a
//! shared compiler cache (`traces/build/rustc-cache.sh`). The scenario is in
//! `traces/build/s06.toml`. Everything runs in disposable directories or on
//! isolated `hdiutil` images.
//!
//! What must hold, on both arms (plain Git is the oracle):
//!
//! - **correct output**: the built program prints the fixture's checksum in
//!   every worktree, and the same value an independent model of the fixture
//!   computes from the sources;
//! - **no stale artifact**: after a one-digit, same-size edit and a rebuild the
//!   output equals the model of the edited sources and differs from the old
//!   output; after the edit is reverted with Git and rebuilt, the original
//!   output is back;
//! - **generated files stay private**: a new worktree has no `target/` from the
//!   source, no file is shared by inode with another tree or the cache, the
//!   source and the siblings do not change when one worktree is edited and
//!   rebuilt;
//! - **physical disk** is recorded (free-space delta on an isolated image, and
//!   extent accounting) with the setup, as a range over runs and cache modes.
//!
//! The fixture has no external dependencies: it says nothing about npm
//! economics.
//!
//! The measurement is the ignored `record_1_12`:
//!
//! ```text
//! TREEPOOL_BUILD_OUT=$PWD/docs/gates/data/1.12 \
//!   cargo test --release -p treepool-conformance --test build record_1_12 -- --ignored --nocapture --test-threads=1
//! ```

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{json, Value};
use treepool_conformance::fixtures::{Fixture, FixtureKind, FixtureOptions, Scale, ScratchDir};
use treepool_conformance::physical::{cohort, CohortReport, IsolatedVolume, REQUIRE_VOLUME_ENV};
use treepool_conformance::runner::PlainGit;
use treepool_conformance::swarm::{clone_backend, Arm};
use treepool_core::backend::StorageBackend;
use treepool_core::clone::backend::{CreateOptions, CreateOutcome};
use treepool_core::types::{CommitId, CreateRequest, RepoId, Target};

const WRAPPER: &str = include_str!("../traces/build/rustc-cache.sh");
const BINARY: &str = "target/release/fixture-build";

// ---------------------------------------------------------------------------
// The scenario file
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
struct Spec {
    name: String,
    scenario: String,
    fixture: String,
    scale: String,
    worktrees: usize,
    build_width: usize,
    build_jobs: usize,
    volume_mib: u64,
    cache_modes: Vec<String>,
    pairs: usize,
}

fn spec() -> Spec {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("traces/build/s06.toml");
    let text = fs::read_to_string(&path).expect("read traces/build/s06.toml");
    toml::from_str(&text).expect("parse traces/build/s06.toml")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cache {
    Off,
    Copy,
    Clonefile,
}

impl Cache {
    fn parse(s: &str) -> Cache {
        match s {
            "off" => Cache::Off,
            "copy" => Cache::Copy,
            "clone" => Cache::Clonefile,
            other => panic!("unknown cache mode {other}"),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Cache::Off => "off",
            Cache::Copy => "copy",
            Cache::Clonefile => "clone",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Plain `git worktree add`: the oracle.
    Oracle,
    /// The clone backend.
    Subject,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Oracle => "plain-git",
            Kind::Subject => "clone",
        }
    }
}

// ---------------------------------------------------------------------------
// Building: cargo in a scrubbed environment, the cache, a model of the answer
// ---------------------------------------------------------------------------

/// How cargo is run for one arm. The environment is cleared; nothing from the
/// user's own Cargo configuration is read.
struct Env {
    home: PathBuf,
    cargo_home: PathBuf,
    wrapper: Option<PathBuf>,
    cache_dir: PathBuf,
    cache: Cache,
    jobs: usize,
}

impl Env {
    fn new(
        dir: &Path,
        home: &Path,
        cache: Cache,
        jobs: usize,
        wrapper_text: &str,
    ) -> Result<Env, String> {
        let cargo_home = dir.join("cargo-home");
        let cache_dir = dir.join("ccache");
        fs::create_dir_all(&cargo_home).map_err(|e| format!("cargo home: {e}"))?;
        let wrapper = if cache == Cache::Off {
            None
        } else {
            fs::create_dir_all(&cache_dir).map_err(|e| format!("cache dir: {e}"))?;
            let path = dir.join("rustc-cache.sh");
            fs::write(&path, wrapper_text).map_err(|e| format!("write wrapper: {e}"))?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
                .map_err(|e| format!("chmod wrapper: {e}"))?;
            Some(path)
        };
        Ok(Env {
            home: home.to_path_buf(),
            cargo_home,
            wrapper,
            cache_dir,
            cache,
            jobs,
        })
    }

    fn command(&self, program: impl AsRef<std::ffi::OsStr>, cwd: &Path) -> Command {
        let real_home = std::env::var_os("HOME").map(PathBuf::from);
        let rustup_home = std::env::var_os("RUSTUP_HOME")
            .map(PathBuf::from)
            .or_else(|| real_home.map(|h| h.join(".rustup")));
        let mut c = Command::new(program);
        c.current_dir(cwd)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.home)
            .env("CARGO_HOME", &self.cargo_home)
            .env("CARGO_TERM_COLOR", "never")
            .env("CARGO_INCREMENTAL", "0")
            .env("CARGO_BUILD_JOBS", self.jobs.to_string())
            .env("LC_ALL", "C");
        if let Some(r) = rustup_home {
            c.env("RUSTUP_HOME", r);
        }
        if let Some(t) = std::env::var_os("RUSTUP_TOOLCHAIN") {
            c.env("RUSTUP_TOOLCHAIN", t);
        }
        if let Some(w) = &self.wrapper {
            c.env("RUSTC_WRAPPER", w)
                .env("TREEPOOL_S6_CACHE", &self.cache_dir)
                .env(
                    "TREEPOOL_S6_RESTORE",
                    if self.cache == Cache::Clonefile {
                        "clone"
                    } else {
                        "copy"
                    },
                );
        }
        c
    }

    /// `cargo build --release` in `wt`, then run the program. Returns its
    /// output and the build's wall time.
    fn build_and_run(&self, wt: &Path) -> Result<(String, Duration), String> {
        let started = Instant::now();
        let out = self
            .command("cargo", wt)
            .args(["build", "--release", "--locked", "--offline", "--quiet"])
            .output()
            .map_err(|e| format!("spawn cargo: {e}"))?;
        let took = started.elapsed();
        if !out.status.success() {
            return Err(format!(
                "cargo build failed ({}): {}",
                out.status,
                String::from_utf8_lossy(&out.stderr)
                    .lines()
                    .take(6)
                    .collect::<Vec<_>>()
                    .join(" | ")
            ));
        }
        Ok((run_binary(wt)?, took))
    }

    fn tool_version(&self, program: &str, args: &[&str], cwd: &Path) -> String {
        self.command(program, cwd)
            .args(args)
            .output()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .trim()
                    .replace('\n', "; ")
            })
            .unwrap_or_else(|e| format!("unavailable: {e}"))
    }
}

fn run_binary(wt: &Path) -> Result<String, String> {
    let out = Command::new(wt.join(BINARY))
        .env_clear()
        .output()
        .map_err(|e| format!("run built program: {e}"))?;
    if !out.status.success() {
        return Err(format!("built program exited with {}", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// What the fixture's program prints, computed from the sources in `root`
/// without compiling them: the start value in `src/main.rs`, then every module's
/// step table in the order `main` calls them. Independent of the compiler and of
/// the fixture generator's own `expected_output`.
fn model_checksum(root: &Path) -> Result<String, String> {
    let main = fs::read_to_string(root.join("src/main.rs")).map_err(|e| format!("main.rs: {e}"))?;
    let start = main
        .lines()
        .find_map(|l| {
            l.trim()
                .strip_prefix("let mut acc: u64 = ")?
                .strip_suffix(';')?
                .parse::<u64>()
                .ok()
        })
        .ok_or("no start value in main.rs")?;
    let mut acc = start;
    for line in main.lines() {
        let Some(module) = line
            .trim()
            .strip_prefix("acc = ")
            .and_then(|r| r.strip_suffix("::apply(acc);"))
        else {
            continue;
        };
        let src = fs::read_to_string(root.join("src").join(format!("{module}.rs")))
            .map_err(|e| format!("{module}.rs: {e}"))?;
        for l in src.lines() {
            let l = l.trim();
            let Some(body) = l.strip_prefix('(').and_then(|r| r.strip_suffix("),")) else {
                continue;
            };
            let parts: Vec<&str> = body.split(", ").collect();
            if parts.len() != 3 {
                return Err(format!("{module}: bad step line"));
            }
            let a: u64 = parts[0].parse().map_err(|_| "bad a")?;
            let b: u64 = parts[1].parse().map_err(|_| "bad b")?;
            let r: u32 = parts[2].parse().map_err(|_| "bad r")?;
            acc = acc.wrapping_mul(a).wrapping_add(b).rotate_left(r);
        }
    }
    Ok(format!("checksum={acc:016x}"))
}

fn module_count(root: &Path) -> usize {
    fs::read_dir(root.join("src"))
        .map(|d| {
            d.filter_map(Result::ok)
                .filter(|e| {
                    let n = e.file_name();
                    let n = n.to_string_lossy();
                    n.starts_with('m') && n.ends_with(".rs")
                })
                .count()
        })
        .unwrap_or(0)
}

/// Changes one digit of one number in worktree `i`'s sources, keeping the file
/// size. Even `i` edits the start value in `main.rs` and saves in place; odd `i`
/// edits a step constant of module `i % modules` and saves by atomic rename. The
/// digit shift differs per `i / 2`, so no two worktrees get the same edit.
fn apply_edit(wt: &Path, i: usize) -> Result<(), String> {
    let shift = 1 + (i / 2) as u32;
    let bump = |n: &str| -> String {
        let mut s = n.to_string();
        let last = s.pop().and_then(|c| c.to_digit(10)).unwrap_or(0);
        s.push(char::from_digit((last + shift) % 10, 10).unwrap_or('0'));
        s
    };
    let (rel, text) = if i.is_multiple_of(2) {
        let rel = PathBuf::from("src/main.rs");
        let text = fs::read_to_string(wt.join(&rel)).map_err(|e| format!("read main.rs: {e}"))?;
        let mut done = false;
        let new: Vec<String> = text
            .lines()
            .map(|l| {
                if !done {
                    if let Some(n) = l
                        .trim()
                        .strip_prefix("let mut acc: u64 = ")
                        .and_then(|r| r.strip_suffix(';'))
                    {
                        done = true;
                        return l.replace(n, &bump(n));
                    }
                }
                l.to_string()
            })
            .collect();
        if !done {
            return Err("no start value to edit".into());
        }
        (rel, new.join("\n") + "\n")
    } else {
        let modules = module_count(wt).max(1);
        let rel = PathBuf::from(format!("src/m{:04}.rs", i % modules));
        let text = fs::read_to_string(wt.join(&rel)).map_err(|e| format!("read module: {e}"))?;
        let mut done = false;
        let new: Vec<String> = text
            .lines()
            .map(|l| {
                let t = l.trim();
                if !done && t.starts_with('(') && t.ends_with("),") {
                    let parts: Vec<&str> = t[1..t.len() - 2].split(", ").collect();
                    if parts.len() == 3 {
                        done = true;
                        let line = format!("({}, {}, {}),", parts[0], bump(parts[1]), parts[2]);
                        return format!("    {line}");
                    }
                }
                l.to_string()
            })
            .collect();
        if !done {
            return Err("no step line to edit".into());
        }
        (rel, new.join("\n") + "\n")
    };
    let path = wt.join(&rel);
    let before = fs::metadata(&path).map_err(|e| format!("stat: {e}"))?;
    if i.is_multiple_of(2) {
        fs::write(&path, &text).map_err(|e| format!("write: {e}"))?;
    } else {
        let tmp = path.with_extension("rs.tmp");
        fs::write(&tmp, &text).map_err(|e| format!("write tmp: {e}"))?;
        fs::set_permissions(&tmp, before.permissions()).map_err(|e| format!("chmod: {e}"))?;
        fs::rename(&tmp, &path).map_err(|e| format!("rename: {e}"))?;
    }
    let after = fs::metadata(&path).map_err(|e| format!("stat: {e}"))?;
    if after.len() != before.len() {
        return Err(format!(
            "edit changed the file size ({} to {})",
            before.len(),
            after.len()
        ));
    }
    Ok(())
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct CacheCount {
    hit: usize,
    miss: usize,
    reject: usize,
    skip: usize,
}

fn cache_count(cache_dir: &Path) -> CacheCount {
    let mut c = CacheCount::default();
    for line in fs::read_to_string(cache_dir.join("stats.log"))
        .unwrap_or_default()
        .lines()
    {
        match line.split(' ').next() {
            Some("hit") => c.hit += 1,
            Some("miss") => c.miss += 1,
            Some("reject") => c.reject += 1,
            Some("skip") => c.skip += 1,
            _ => {}
        }
    }
    c
}

fn count_since(now: CacheCount, before: CacheCount) -> CacheCount {
    CacheCount {
        hit: now.hit - before.hit,
        miss: now.miss - before.miss,
        reject: now.reject - before.reject,
        skip: now.skip - before.skip,
    }
}

fn count_json(c: CacheCount) -> Value {
    json!({"hit": c.hit, "miss": c.miss, "reject": c.reject, "skip": c.skip})
}

// ---------------------------------------------------------------------------
// Checks that can fail
// ---------------------------------------------------------------------------

fn fnv(h: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *h ^= u64::from(*b);
        *h = h.wrapping_mul(0x0100_0000_01b3);
    }
}

/// A hash of every path, mode and byte under `dir`, outside `.git`. Two equal
/// hashes mean the tree did not change.
fn tree_hash(dir: &Path) -> Result<u64, String> {
    fn walk(dir: &Path, rel: &Path, h: &mut u64) -> Result<(), String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .filter_map(Result::ok)
            .map(|e| e.file_name())
            .collect();
        names.sort();
        for name in names {
            if name == ".git" {
                continue;
            }
            let path = dir.join(&name);
            let rel = rel.join(&name);
            let meta = fs::symlink_metadata(&path).map_err(|e| format!("stat: {e}"))?;
            fnv(h, rel.to_string_lossy().as_bytes());
            fnv(h, &meta.mode().to_le_bytes());
            if meta.is_dir() {
                walk(&path, &rel, h)?;
            } else if meta.file_type().is_symlink() {
                let t = fs::read_link(&path).map_err(|e| format!("readlink: {e}"))?;
                fnv(h, t.to_string_lossy().as_bytes());
            } else {
                fnv(h, &fs::read(&path).map_err(|e| format!("read: {e}"))?);
            }
        }
        Ok(())
    }
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    walk(dir, Path::new(""), &mut h)?;
    Ok(h)
}

/// Files whose inode appears in two different trees. Within one tree a hard
/// link is fine (Cargo links its output inside `target/`); across trees it is a
/// leak: a write through one name changes the other.
fn inode_overlaps(trees: &[(String, PathBuf)]) -> Vec<String> {
    fn walk(dir: &Path, f: &mut dyn FnMut(&fs::Metadata)) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.filter_map(Result::ok) {
            if e.file_name() == ".git" {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(e.path()) else {
                continue;
            };
            if meta.is_dir() {
                walk(&e.path(), f);
            } else if meta.is_file() {
                f(&meta);
            }
        }
    }
    let mut seen: HashMap<(u64, u64), usize> = HashMap::new();
    let mut found: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for (ti, (_, dir)) in trees.iter().enumerate() {
        walk(dir, &mut |meta| {
            match seen.entry((meta.dev(), meta.ino())) {
                std::collections::hash_map::Entry::Vacant(v) => {
                    v.insert(ti);
                }
                std::collections::hash_map::Entry::Occupied(o) if *o.get() != ti => {
                    *found.entry((*o.get(), ti)).or_default() += 1;
                }
                std::collections::hash_map::Entry::Occupied(_) => {}
            };
        });
    }
    found
        .into_iter()
        .map(|((a, b), n)| {
            format!(
                "{n} file(s) shared by inode between {} and {}",
                trees[a].0, trees[b].0
            )
        })
        .collect()
}

/// Output of one build against the model and the previous output.
fn judge_output(what: &str, got: &str, want: &str, must_differ_from: Option<&str>) -> Vec<String> {
    let mut fail = Vec::new();
    if got != want {
        fail.push(format!("{what}: printed {got:?}, expected {want:?}"));
    }
    if let Some(old) = must_differ_from {
        if got == old {
            fail.push(format!("{what}: the old output came back (stale artifact)"));
        }
    }
    fail
}

// ---------------------------------------------------------------------------
// Parallel helper, volume helper
// ---------------------------------------------------------------------------

fn par<T: Send>(n: usize, width: usize, f: &(dyn Fn(usize) -> T + Sync)) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let out: Mutex<Vec<(usize, T)>> = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..width.clamp(1, n.max(1)) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= n {
                    break;
                }
                let v = f(i);
                out.lock().expect("results").push((i, v));
            });
        }
    });
    let mut v = out.into_inner().expect("results");
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

// ---------------------------------------------------------------------------
// One arm of one run
// ---------------------------------------------------------------------------

/// The result of one arm: a JSON record for the raw data, the failures, and the
/// outputs per phase so the two arms can be compared.
struct ArmRun {
    record: Value,
    failures: Vec<String>,
    /// Program output per worktree: phase A, phase B (edited), phase C (reverted).
    a: Vec<String>,
    b: Vec<String>,
    c: Vec<String>,
}

fn coh_json(r: &CohortReport) -> Value {
    json!({
        "distinct_bytes": r.distinct_bytes,
        "shared_bytes": r.shared_bytes,
        "private_bytes": r.private_bytes,
        "measured_files": r.measured_files,
        "unmeasurable": r.unmeasurable.len(),
    })
}

fn signed(a: Option<u64>, b: Option<u64>) -> Value {
    match (a, b) {
        (Some(a), Some(b)) => json!(a as i64 - b as i64),
        _ => Value::Null,
    }
}

struct RunCfg<'a> {
    spec: &'a Spec,
    scale: Scale,
    cache: Cache,
    kind: Kind,
    /// Where this arm lives: an isolated image's mount, or a scratch directory.
    parent: &'a Path,
    volume: Option<&'a IsolatedVolume>,
    /// The text of the cache wrapper (the real one, except in a fault test).
    wrapper: &'a str,
}

fn run_arm(cfg: &RunCfg<'_>) -> Result<ArmRun, String> {
    let spec = cfg.spec;
    let n = spec.worktrees;
    let mut fail: Vec<String> = Vec::new();
    let arm = Arm::build(
        cfg.parent,
        cfg.kind.label(),
        FixtureKind::BuildHeavy,
        cfg.scale,
    )?;
    let git = arm.git();
    let env = Env::new(&arm.dir, &arm.home, cfg.cache, spec.build_jobs, cfg.wrapper)?;
    let expected = arm
        .fixture
        .expected_output
        .clone()
        .ok_or("fixture has no expected output")?;
    let free = || cfg.volume.and_then(|v| v.free_bytes().ok());

    // The source worktree is built first, like a user's main checkout.
    let mut cc = cache_count(&env.cache_dir);
    let (src_out, src_ms) = match env.build_and_run(&arm.root) {
        Ok((o, d)) => (o, ms(d)),
        Err(e) => return Err(format!("source build: {e}")),
    };
    fail.extend(judge_output("source build", &src_out, &expected, None));
    let model0 = model_checksum(&arm.root)?;
    fail.extend(judge_output(
        "model of the source",
        &model0,
        &expected,
        None,
    ));
    let src_cache = count_since(cache_count(&env.cache_dir), cc);
    cc = cache_count(&env.cache_dir);
    let source_before = tree_hash(&arm.root)?;
    let f0 = free();

    // Create the worktrees, one request each.
    let backend_clone = clone_backend(&arm);
    let mut create_ms = Vec::new();
    let mut delegated = 0usize;
    let mut wts: Vec<PathBuf> = Vec::new();
    for i in 0..n {
        let req = CreateRequest {
            repo: RepoId::new(arm.root.to_string_lossy()),
            worktree_path: arm.wts.join(format!("w{i}")),
            target: Target::NewBranch {
                name: format!("s6/{i}"),
                at: CommitId::new(arm.fixture.head.clone()),
            },
        };
        let started = Instant::now();
        let created = match cfg.kind {
            Kind::Oracle => PlainGit.create_view(&req).map(|_| ()),
            Kind::Subject => match backend_clone.create(&req, &CreateOptions::default()) {
                Ok(CreateOutcome::Created(_)) => Ok(()),
                Ok(CreateOutcome::Delegate(cause)) => {
                    delegated += 1;
                    fail.push(format!("create {i}: delegated to plain Git ({cause})"));
                    PlainGit.create_view(&req).map(|_| ())
                }
                Err(e) => Err(e),
            },
        };
        create_ms.push(ms(started.elapsed()));
        created.map_err(|e| format!("create worktree {i}: {e}"))?;
        wts.push(req.worktree_path);
    }
    let f1 = free();
    let mut roots: Vec<&Path> = vec![&arm.root];
    roots.extend(wts.iter().map(PathBuf::as_path));
    let after_create = cohort(&roots).map_err(|e| format!("cohort after create: {e}"))?;
    if cfg.kind == Kind::Subject && after_create.shared_bytes == 0 {
        fail.push("clone arm shares no extent with the source: nothing was cloned".into());
    }
    for (i, wt) in wts.iter().enumerate() {
        if wt.join("target").exists() {
            fail.push(format!(
                "worktree {i}: the source's target/ is present at creation"
            ));
        }
        match git.run(wt, 0, &["status", "--porcelain"]) {
            Ok(o) if o.stdout.is_empty() => {}
            Ok(o) => fail.push(format!(
                "worktree {i}: not clean at creation: {:?}",
                o.stdout
            )),
            Err(e) => fail.push(format!("worktree {i}: git status: {e}")),
        }
    }

    // Phase A: a real build in every worktree.
    let all: Vec<usize> = (0..n).collect();
    let build_set = |idx: &[usize], phase: &str, fail: &mut Vec<String>| -> Vec<(String, f64)> {
        let results = par(idx.len(), spec.build_width, &|k| {
            env.build_and_run(&wts[idx[k]])
        });
        results
            .into_iter()
            .zip(idx)
            .map(|(r, i)| match r {
                Ok((o, d)) => (o, ms(d)),
                Err(e) => {
                    fail.push(format!("{phase}: worktree {i}: {e}"));
                    (String::new(), 0.0)
                }
            })
            .collect()
    };
    let built_a = build_set(&all, "build A", &mut fail);
    let a: Vec<String> = built_a.iter().map(|x| x.0.clone()).collect();
    for (i, o) in a.iter().enumerate() {
        fail.extend(judge_output(
            &format!("build A, worktree {i}"),
            o,
            &expected,
            None,
        ));
    }
    let count_a = count_since(cache_count(&env.cache_dir), cc);
    cc = cache_count(&env.cache_dir);
    for (i, wt) in wts.iter().enumerate() {
        match git.run(wt, 0, &["status", "--porcelain", "--ignored"]) {
            Ok(o) if o.stdout.trim() == "!! target/" => {}
            Ok(o) => fail.push(format!(
                "worktree {i}: after the build Git reports {:?}, expected only the ignored target/",
                o.stdout
            )),
            Err(e) => fail.push(format!("worktree {i}: git status: {e}")),
        }
    }
    let f2 = free();

    // Isolation: edit and rebuild worktree 0 alone.
    let mut siblings_before = Vec::new();
    for wt in &wts {
        siblings_before.push(tree_hash(wt)?);
    }
    let model_edit = |wt: &Path| model_checksum(wt);
    apply_edit(&wts[0], 0)?;
    let edited0 = build_set(&[0], "isolation edit", &mut fail);
    let want0 = model_edit(&wts[0])?;
    fail.extend(judge_output(
        "isolation edit, worktree 0",
        &edited0[0].0,
        &want0,
        Some(a[0].as_str()),
    ));
    if tree_hash(&wts[0])? == siblings_before[0] {
        fail.push("isolation: editing worktree 0 changed nothing in worktree 0".into());
    }
    for (i, wt) in wts.iter().enumerate().skip(1) {
        if tree_hash(wt)? != siblings_before[i] {
            fail.push(format!(
                "isolation: worktree {i} changed when worktree 0 was edited and rebuilt"
            ));
        }
    }
    if tree_hash(&arm.root)? != source_before {
        fail.push(
            "isolation: the source worktree changed when worktree 0 was edited and rebuilt".into(),
        );
    }

    // Phase B: edit the rest, rebuild, compare with the model of the edit.
    let rest: Vec<usize> = (1..n).collect();
    for &i in &rest {
        apply_edit(&wts[i], i)?;
    }
    let built_b_rest = build_set(&rest, "build B", &mut fail);
    let mut b = vec![edited0[0].0.clone()];
    b.extend(built_b_rest.iter().map(|x| x.0.clone()));
    for (i, o) in b.iter().enumerate().skip(1) {
        let want = model_edit(&wts[i])?;
        fail.extend(judge_output(
            &format!("build B, worktree {i}"),
            o,
            &want,
            Some(a[i].as_str()),
        ));
    }
    let mut distinct: Vec<&String> = b.iter().collect();
    distinct.sort();
    distinct.dedup();
    if distinct.len() != n {
        fail.push(format!(
            "{} distinct outputs after {n} distinct edits",
            distinct.len()
        ));
    }
    let count_b = count_since(cache_count(&env.cache_dir), cc);
    cc = cache_count(&env.cache_dir);
    let f_b = free();

    // Phase C: revert every edit with Git and rebuild.
    for (i, wt) in wts.iter().enumerate() {
        match git.run(wt, 0, &["checkout", "--", "."]) {
            Ok(o) if o.code == Some(0) => {}
            Ok(o) => fail.push(format!("revert {i}: git exited with {:?}", o.code)),
            Err(e) => fail.push(format!("revert {i}: {e}")),
        }
    }
    let built_c = build_set(&all, "build C", &mut fail);
    let c: Vec<String> = built_c.iter().map(|x| x.0.clone()).collect();
    for (i, o) in c.iter().enumerate() {
        fail.extend(judge_output(
            &format!("build C (reverted), worktree {i}"),
            o,
            &expected,
            Some(b[i].as_str()),
        ));
    }
    let count_c = count_since(cache_count(&env.cache_dir), cc);
    for (i, wt) in wts.iter().enumerate() {
        match git.run(wt, 0, &["status", "--porcelain"]) {
            Ok(o) if o.stdout.is_empty() => {}
            Ok(o) => fail.push(format!(
                "worktree {i}: not clean after the revert: {:?}",
                o.stdout
            )),
            Err(e) => fail.push(format!("worktree {i}: git status: {e}")),
        }
    }
    let f3 = free();

    // Privacy: the source is as it was, and no inode is shared across trees.
    if tree_hash(&arm.root)? != source_before {
        fail.push("the source worktree changed during the scenario".into());
    }
    let mut trees: Vec<(String, PathBuf)> = vec![("source".into(), arm.root.clone())];
    for (i, wt) in wts.iter().enumerate() {
        trees.push((format!("worktree {i}"), wt.clone()));
    }
    if env.cache != Cache::Off {
        trees.push(("cache".into(), env.cache_dir.clone()));
    }
    let overlaps = inode_overlaps(&trees);
    fail.extend(
        overlaps
            .iter()
            .map(|o| format!("generated or tracked files leak: {o}")),
    );

    // Physical numbers.
    let mut roots: Vec<&Path> = vec![&arm.root];
    roots.extend(wts.iter().map(PathBuf::as_path));
    let end_all = cohort(&roots).map_err(|e| format!("cohort at the end: {e}"))?;
    let targets: Vec<PathBuf> = wts.iter().map(|w| w.join("target")).collect();
    let end_targets = cohort(&targets).map_err(|e| format!("cohort of target dirs: {e}"))?;
    let end_cache = if env.cache == Cache::Off {
        None
    } else {
        Some(cohort(&[&env.cache_dir]).map_err(|e| format!("cohort of the cache: {e}"))?)
    };
    let mut with_cache: Vec<&Path> = wts.iter().map(PathBuf::as_path).collect();
    if env.cache != Cache::Off {
        with_cache.push(&env.cache_dir);
    }
    let end_wts_cache =
        cohort(&with_cache).map_err(|e| format!("cohort of worktrees and cache: {e}"))?;
    let tracked_files = git
        .run(&arm.root, 0, &["ls-files"])
        .map(|o| o.stdout.lines().count())
        .unwrap_or(0);

    let record = json!({
        "record": "s6-arm",
        "arm": cfg.kind.label(),
        "cache": cfg.cache.label(),
        "worktrees": n,
        "tracked_files": tracked_files,
        "build_width": spec.build_width,
        "build_jobs": spec.build_jobs,
        "passed": fail.is_empty(),
        "failures": fail,
        "delegated_creates": delegated,
        "create_ms": create_ms,
        "source_build_ms": src_ms,
        "build_ms": {
            "a": built_a.iter().map(|x| x.1).collect::<Vec<_>>(),
            "b": built_b_rest.iter().map(|x| x.1).collect::<Vec<_>>(),
            "c": built_c.iter().map(|x| x.1).collect::<Vec<_>>(),
        },
        "outputs": {"source": src_out, "a": a, "b": b, "c": c},
        "cache_counts": {
            "source": count_json(src_cache),
            "a": count_json(count_a),
            "b": count_json(count_b),
            "c": count_json(count_c),
        },
        "free_bytes": {"f0_after_source_build": f0, "f1_after_create": f1, "f2_after_build_a": f2, "f_b_after_build_b": f_b, "f3_end": f3},
        "free_delta_bytes": {
            "create": signed(f0, f1),
            "build_a": signed(f1, f2),
            "build_b": signed(f2, f_b),
            "revert_and_build_c": signed(f_b, f3),
            "total": signed(f0, f3),
        },
        "cohort": {
            "after_create_source_and_worktrees": coh_json(&after_create),
            "end_source_and_worktrees": coh_json(&end_all),
            "end_target_dirs_of_worktrees": coh_json(&end_targets),
            "end_cache": end_cache.as_ref().map(coh_json),
            "end_worktrees_and_cache": coh_json(&end_wts_cache),
        },
        "inode_overlaps": overlaps,
    });
    let failures = record["failures"]
        .as_array()
        .map(|v| {
            v.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    Ok(ArmRun {
        record,
        failures,
        a,
        b,
        c,
    })
}

/// Both arms must have produced the same bytes of output in every worktree.
fn compare_arms(oracle: &ArmRun, subject: &ArmRun) -> Vec<String> {
    let mut fail = Vec::new();
    for (phase, o, s) in [
        ("A", &oracle.a, &subject.a),
        ("B", &oracle.b, &subject.b),
        ("C", &oracle.c, &subject.c),
    ] {
        if o != s {
            fail.push(format!(
                "phase {phase}: the clone arm's outputs differ from plain Git's"
            ));
        }
    }
    fail
}

fn scale_of(spec: &Spec) -> Scale {
    assert_eq!(spec.fixture, "build_heavy");
    match spec.scale.as_str() {
        "standard" => Scale::Standard,
        "tiny" => Scale::Tiny,
        other => panic!("unknown scale {other}"),
    }
}

// ---------------------------------------------------------------------------
// Tests that run everywhere (disposable directories, no image needed)
// ---------------------------------------------------------------------------

#[test]
fn scenario_file_is_s6_at_ten_worktrees() {
    let s = spec();
    assert_eq!(s.scenario, "S6");
    assert_eq!(s.name, "s06-build-heavy");
    assert_eq!(s.worktrees, 10);
    assert!(s.pairs >= 5);
    assert!(s.volume_mib >= 64);
    assert!(s.cache_modes.iter().any(|m| m == "off"));
    for m in &s.cache_modes {
        Cache::parse(m);
    }
}

#[test]
fn the_model_reproduces_the_fixtures_answer_and_notices_an_edit() {
    for scale in [Scale::Tiny, Scale::Standard] {
        let d = ScratchDir::new("s6-model").expect("scratch");
        let f = Fixture::try_build(
            FixtureKind::BuildHeavy,
            &d.path().join("fx"),
            FixtureOptions {
                scale,
                ..FixtureOptions::default()
            },
        )
        .expect("fixture");
        let want = f.expected_output.clone().expect("expected output");
        assert_eq!(model_checksum(&f.root).expect("model"), want);
        for i in 0..4 {
            apply_edit(&f.root, i).expect("edit");
            assert_ne!(model_checksum(&f.root).expect("model"), want, "edit {i}");
            f.git(&["checkout", "--", "."]).expect("revert");
            assert_eq!(model_checksum(&f.root).expect("model"), want);
        }
    }
}

/// Copies the tracked sources of a fixture to `to` (no Git needed to build).
fn copy_sources(from: &Path, to: &Path) {
    let status = Command::new("cp")
        .args(["-R"])
        .arg(from)
        .arg(to)
        .status()
        .expect("cp");
    assert!(status.success());
    let _ = fs::remove_dir_all(to.join(".git"));
}

#[test]
fn cache_is_shared_between_directories_never_stale_and_rejects_tampering() {
    let d = ScratchDir::new("s6-cache").expect("scratch");
    let root = d.path().canonicalize().expect("canonicalize");
    let f = Fixture::try_build(
        FixtureKind::BuildHeavy,
        &root.join("fx"),
        FixtureOptions {
            scale: Scale::Tiny,
            ..FixtureOptions::default()
        },
    )
    .expect("fixture");
    let want = f.expected_output.clone().expect("expected output");
    let env = Env::new(&root, &root.join("fx/home"), Cache::Copy, 2, WRAPPER).expect("env");
    let dirs: Vec<PathBuf> = (0..4).map(|i| root.join(format!("d{i}"))).collect();
    for dir in &dirs {
        copy_sources(&f.root, dir);
    }

    // First directory misses, second (another path, same content) hits.
    assert_eq!(env.build_and_run(&dirs[0]).expect("build 0").0, want);
    assert_eq!(cache_count(&env.cache_dir).miss, 1);
    assert_eq!(env.build_and_run(&dirs[1]).expect("build 1").0, want);
    assert_eq!(
        cache_count(&env.cache_dir).hit,
        1,
        "no hit across directories"
    );

    // An edit is a miss with a different answer, and a rebuild in place after
    // the edit is never the old artifact.
    let before = cache_count(&env.cache_dir);
    apply_edit(&dirs[1], 0).expect("edit");
    let edited = env.build_and_run(&dirs[1]).expect("rebuild").0;
    assert_ne!(edited, want, "stale artifact after an edit");
    assert_eq!(edited, model_checksum(&dirs[1]).expect("model"));
    assert_eq!(count_since(cache_count(&env.cache_dir), before).miss, 1);

    // Reverting hits the first entry again and restores the first answer.
    let before = cache_count(&env.cache_dir);
    // A new write, like `git checkout`: `fs::copy` would keep the old mtime and
    // Cargo would then call the edited build fresh (its rule is mtime, not bytes).
    let original = fs::read(f.root.join("src/main.rs")).expect("read original main.rs");
    fs::write(dirs[1].join("src/main.rs"), original).expect("revert main");
    let reverted = env.build_and_run(&dirs[1]).expect("rebuild").0;
    assert_eq!(reverted, want);
    assert_eq!(count_since(cache_count(&env.cache_dir), before).hit, 1);

    // A damaged entry is rejected and rebuilt, and the result is still right.
    // Every entry is damaged, so the one the next build asks for is among them.
    for entry in fs::read_dir(&env.cache_dir)
        .expect("cache dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.join("SUMS").exists())
    {
        let victim = fs::read_dir(entry.join("files"))
            .expect("files")
            .filter_map(Result::ok)
            .find(|e| !e.file_name().to_string_lossy().ends_with(".d"))
            .expect("an artifact")
            .path();
        let mut bytes = fs::read(&victim).expect("read artifact");
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        fs::write(&victim, bytes).expect("tamper");
    }
    let before = cache_count(&env.cache_dir);
    let out = env.build_and_run(&dirs[2]).expect("build 2").0;
    assert_eq!(out, want, "a damaged cache entry changed the output");
    assert_eq!(count_since(cache_count(&env.cache_dir), before).reject, 1);
}

#[test]
fn a_stale_output_and_a_shared_inode_are_noticed() {
    // Output checks.
    assert!(judge_output("x", "checksum=1", "checksum=1", Some("checksum=2")).is_empty());
    assert_eq!(judge_output("x", "checksum=2", "checksum=1", None).len(), 1);
    let stale = judge_output("x", "checksum=1", "checksum=1", Some("checksum=1"));
    assert_eq!(stale.len(), 1);
    assert!(stale[0].contains("stale"), "{stale:?}");

    // Tree hash and inode overlap.
    let d = ScratchDir::new("s6-leak").expect("scratch");
    let (a, b) = (d.path().join("a"), d.path().join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    fs::write(a.join("f"), b"one").unwrap();
    fs::write(b.join("g"), b"two").unwrap();
    let trees = vec![("a".to_string(), a.clone()), ("b".to_string(), b.clone())];
    assert!(inode_overlaps(&trees).is_empty());
    let before = tree_hash(&a).unwrap();
    fs::hard_link(a.join("f"), b.join("link")).unwrap();
    let leaks = inode_overlaps(&trees);
    assert_eq!(leaks.len(), 1, "{leaks:?}");
    // A write through one name is visible through the other; the hash sees it.
    fs::write(b.join("link"), b"changed").unwrap();
    assert_ne!(tree_hash(&a).unwrap(), before);
}

fn arm_pair(cache: Cache, parent_o: &Path, parent_s: &Path, vol: [Option<&IsolatedVolume>; 2]) {
    let mut s = spec();
    s.scale = "tiny".into();
    s.worktrees = 10;
    let oracle = run_arm(&RunCfg {
        spec: &s,
        scale: scale_of(&s),
        cache,
        kind: Kind::Oracle,
        parent: parent_o,
        volume: vol[0],
        wrapper: WRAPPER,
    })
    .expect("plain Git arm");
    let subject = run_arm(&RunCfg {
        spec: &s,
        scale: scale_of(&s),
        cache,
        kind: Kind::Subject,
        parent: parent_s,
        volume: vol[1],
        wrapper: WRAPPER,
    })
    .expect("clone arm");
    eprintln!("{}\n{}", oracle.record, subject.record);
    assert!(
        oracle.failures.is_empty(),
        "plain Git arm failed: {:#?}",
        oracle.failures
    );
    assert!(
        subject.failures.is_empty(),
        "clone arm failed: {:#?}",
        subject.failures
    );
    assert_eq!(compare_arms(&oracle, &subject), Vec::<String>::new());
    // The cache did its job where there is one: every worktree of phase A and
    // of the revert hit the entry the source build stored; every distinct edit
    // missed.
    if cache != Cache::Off {
        for run in [&oracle, &subject] {
            let counts = &run.record["cache_counts"];
            assert_eq!(counts["source"]["miss"], 1, "{counts}");
            assert_eq!(counts["a"]["hit"], 10, "{counts}");
            assert_eq!(counts["a"]["miss"], 0, "{counts}");
            assert_eq!(counts["b"]["miss"], 10, "{counts}");
            assert_eq!(counts["b"]["hit"], 0, "{counts}");
            assert_eq!(counts["c"]["hit"], 10, "{counts}");
        }
    }
}

#[test]
fn s6_ten_worktrees_without_a_cache() {
    let d = ScratchDir::new("s6-off").expect("scratch");
    let root = d.path().canonicalize().expect("canonicalize");
    let (o, s) = (root.join("o"), root.join("s"));
    fs::create_dir_all(&o).unwrap();
    fs::create_dir_all(&s).unwrap();
    arm_pair(Cache::Off, &o, &s, [None, None]);
}

#[test]
fn s6_ten_worktrees_with_a_shared_cache_that_copies() {
    let d = ScratchDir::new("s6-copy").expect("scratch");
    let root = d.path().canonicalize().expect("canonicalize");
    let (o, s) = (root.join("o"), root.join("s"));
    fs::create_dir_all(&o).unwrap();
    fs::create_dir_all(&s).unwrap();
    arm_pair(Cache::Copy, &o, &s, [None, None]);
}

#[test]
fn s6_ten_worktrees_with_a_shared_cache_that_clones() {
    let d = ScratchDir::new("s6-clonefile").expect("scratch");
    let root = d.path().canonicalize().expect("canonicalize");
    let (o, s) = (root.join("o"), root.join("s"));
    fs::create_dir_all(&o).unwrap();
    fs::create_dir_all(&s).unwrap();
    arm_pair(Cache::Clonefile, &o, &s, [None, None]);
}

/// The checks can fail: a cache whose key ignores the contents of the sources
/// serves the old binary after an edit, and S6 must say so.
#[test]
fn a_cache_that_ignores_the_sources_is_caught_as_a_stale_artifact() {
    let broken = WRAPPER.replace("        cat \"$f\"\n", "        :\n");
    assert_ne!(broken, WRAPPER, "the fault was not injected");
    let d = ScratchDir::new("s6-stale").expect("scratch");
    let root = d.path().canonicalize().expect("canonicalize");
    let mut s = spec();
    s.scale = "tiny".into();
    s.worktrees = 4;
    let run = run_arm(&RunCfg {
        spec: &s,
        scale: Scale::Tiny,
        cache: Cache::Copy,
        kind: Kind::Oracle,
        parent: &root,
        volume: None,
        wrapper: &broken,
    })
    .expect("run");
    assert!(
        run.failures.iter().any(|f| f.contains("stale artifact")),
        "a stale cache went unnoticed: {:#?}",
        run.failures
    );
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

fn load_1m() -> Option<f64> {
    let mut l = [0f64; 1];
    // SAFETY: `l` has room for one sample, which is what is asked for.
    let n = unsafe { libc::getloadavg(l.as_mut_ptr(), 1) };
    (n >= 1).then_some(l[0])
}

/// Waits up to 5 minutes for the 1-minute load average to fall below 4
/// (another measurement may be running on this host) and says what it saw.
fn wait_for_quiet_host() -> Value {
    let first = load_1m();
    let started = Instant::now();
    let mut now = first;
    while now.is_some_and(|l| l >= 4.0) && started.elapsed() < Duration::from_secs(300) {
        std::thread::sleep(Duration::from_secs(10));
        now = load_1m();
    }
    json!({
        "load_1m_first": first,
        "load_1m_at_start": now,
        "waited_s": started.elapsed().as_secs(),
        "below_4": now.is_some_and(|l| l < 4.0),
    })
}

fn host_record(env: &Env, probe_dir: &Path) -> Value {
    json!({
        "record": "host",
        "macos": tool("sw_vers", &["-productVersion"]),
        "build": tool("sw_vers", &["-buildVersion"]),
        "cpu": tool("sysctl", &["-n", "machdep.cpu.brand_string"]),
        "ncpu": tool("sysctl", &["-n", "hw.ncpu"]),
        "memory_bytes": tool("sysctl", &["-n", "hw.memsize"]),
        "git": tool("git", &["--version"]),
        "cargo": env.tool_version("cargo", &["--version"], probe_dir),
        "rustc": env.tool_version("rustc", &["-vV"], probe_dir),
        "profile": if cfg!(debug_assertions) { "debug (cargo test)" } else { "release" },
    })
}

#[test]
#[ignore = "slow measurement: needs hdiutil, writes raw data (see the module docs)"]
fn record_1_12() {
    if !volume_required("record_1_12") {
        return;
    }
    let spec = spec();
    let pairs: usize = std::env::var("TREEPOOL_BUILD_PAIRS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(spec.pairs);
    let out_dir = PathBuf::from(
        std::env::var("TREEPOOL_BUILD_OUT").expect("set TREEPOOL_BUILD_OUT to the data directory"),
    );
    fs::create_dir_all(&out_dir).unwrap();
    {
        let probe = ScratchDir::new("s6-host").expect("scratch");
        let env = Env::new(probe.path(), probe.path(), Cache::Off, 1, WRAPPER).expect("env");
        fs::write(
            out_dir.join("host.json"),
            format!("{}\n", host_record(&env, probe.path())),
        )
        .unwrap();
    }
    let mut out = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out_dir.join("s6.jsonl"))
        .unwrap();

    let mut bad = Vec::new();
    for pair in 0..pairs {
        for mode in &spec.cache_modes {
            let cache = Cache::parse(mode);
            let host = wait_for_quiet_host();
            // Arm order alternates: the oracle goes first in even pairs.
            let order = if pair % 2 == 0 {
                [Kind::Oracle, Kind::Subject]
            } else {
                [Kind::Subject, Kind::Oracle]
            };
            let mut runs: BTreeMap<&str, ArmRun> = BTreeMap::new();
            for (position, kind) in order.into_iter().enumerate() {
                let vol = IsolatedVolume::create(spec.volume_mib).expect("fresh image");
                let run = run_arm(&RunCfg {
                    spec: &spec,
                    scale: scale_of(&spec),
                    cache,
                    kind,
                    parent: vol.mount_path(),
                    volume: Some(&vol),
                    wrapper: WRAPPER,
                })
                .unwrap_or_else(|e| panic!("pair {pair} {mode} {}: {e}", kind.label()));
                let mut rec = run.record.clone();
                let obj = rec.as_object_mut().expect("record is an object");
                obj.insert("pair".into(), json!(pair));
                obj.insert("order_position".into(), json!(position));
                obj.insert("volume_mib".into(), json!(spec.volume_mib));
                obj.insert("host_load".into(), host.clone());
                writeln!(out, "{rec}").unwrap();
                out.flush().unwrap();
                for f in &run.failures {
                    bad.push(format!("pair {pair} {mode} {}: {f}", kind.label()));
                }
                runs.insert(kind.label(), run);
            }
            if let (Some(o), Some(s)) = (runs.get("plain-git"), runs.get("clone")) {
                for f in compare_arms(o, s) {
                    bad.push(format!("pair {pair} {mode}: {f}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "S6 failures: {bad:#?}");
}

// ---------------------------------------------------------------------------
// Summary of the raw data
// ---------------------------------------------------------------------------

fn at<'a>(v: &'a Value, path: &[&str]) -> &'a Value {
    path.iter().fold(v, |v, k| &v[*k])
}

fn series(rs: &[&Value], path: &[&str]) -> Vec<f64> {
    rs.iter().filter_map(|r| at(r, path).as_f64()).collect()
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    v.sort_by(|a, b| a.total_cmp(b));
    match v.len() {
        0 => None,
        n if n % 2 == 1 => Some(v[n / 2]),
        n => Some((v[n / 2 - 1] + v[n / 2]) / 2.0),
    }
}

fn mib(bytes: f64) -> String {
    format!("{:.2}", bytes / 1_048_576.0)
}

/// `median [min to max]` in MiB.
fn mib_range(v: Vec<f64>) -> String {
    match (
        median(v.clone()),
        v.iter().copied().reduce(f64::min),
        v.iter().copied().reduce(f64::max),
    ) {
        (Some(m), Some(lo), Some(hi)) => format!("{} [{} to {}]", mib(m), mib(lo), mib(hi)),
        _ => "missing".into(),
    }
}

fn num_range(v: Vec<f64>, digits: usize) -> String {
    match (
        median(v.clone()),
        v.iter().copied().reduce(f64::min),
        v.iter().copied().reduce(f64::max),
    ) {
        (Some(m), Some(lo), Some(hi)) => {
            format!("{m:.digits$} [{lo:.digits$} to {hi:.digits$}]")
        }
        _ => "missing".into(),
    }
}

/// Markdown tables for the evidence file, rebuilt from the raw records only.
fn summarize(records: &[Value]) -> String {
    let arms: Vec<&Value> = records.iter().filter(|r| r["record"] == "s6-arm").collect();
    let mut out = String::new();
    let modes = ["off", "copy", "clone"];
    let kinds = ["plain-git", "clone"];
    let pick = |mode: &str, kind: &str| -> Vec<&Value> {
        arms.iter()
            .copied()
            .filter(|r| r["cache"] == mode && r["arm"] == kind)
            .collect()
    };

    out.push_str("### Correctness\n\n| Cache | Arm | Runs | Passed | Cache hits A / misses B / hits C (every run) |\n|---|---|---|---|---|\n");
    for m in modes {
        for k in kinds {
            let rs = pick(m, k);
            if rs.is_empty() {
                continue;
            }
            let passed = rs.iter().filter(|r| r["passed"] == true).count();
            let counts = if m == "off" {
                "no cache".to_string()
            } else {
                let mut seen: Vec<String> = rs
                    .iter()
                    .map(|r| {
                        let c = &r["cache_counts"];
                        format!("{} / {} / {}", c["a"]["hit"], c["b"]["miss"], c["c"]["hit"])
                    })
                    .collect();
                seen.sort();
                seen.dedup();
                seen.join("; ")
            };
            out.push_str(&format!(
                "| {m} | {k} | {} | {passed} | {counts} |\n",
                rs.len()
            ));
        }
    }

    out.push_str(
        "\n### Physical disk after the S6 workload, MiB, median [min to max] over runs\n\n",
    );
    out.push_str("Free-space delta on the arm's own image from just after the source build (before the 10 worktrees exist) to the end. `create` is the worktrees alone; `build A` is the 10 builds; `B+C` is the edits, the reverts and the rebuilds. With a cache the cache lives on the same image, so its growth is in `total`.\n\n");
    out.push_str("| Cache | Arm | create | build A | B + C | total | tracked + target, all trees (distinct) | target dirs of the 10 worktrees (distinct) | cache (distinct) |\n|---|---|---|---|---|---|---|---|---|\n");
    for m in modes {
        for k in kinds {
            let rs = pick(m, k);
            if rs.is_empty() {
                continue;
            }
            let bc: Vec<f64> = rs
                .iter()
                .filter_map(|r| {
                    let d = &r["free_delta_bytes"];
                    Some(d["build_b"].as_f64()? + d["revert_and_build_c"].as_f64()?)
                })
                .collect();
            let cache_distinct = if m == "off" {
                "none".to_string()
            } else {
                mib_range(series(&rs, &["cohort", "end_cache", "distinct_bytes"]))
            };
            out.push_str(&format!(
                "| {m} | {k} | {} | {} | {} | {} | {} | {} | {cache_distinct} |\n",
                mib_range(series(&rs, &["free_delta_bytes", "create"])),
                mib_range(series(&rs, &["free_delta_bytes", "build_a"])),
                mib_range(bc),
                mib_range(series(&rs, &["free_delta_bytes", "total"])),
                mib_range(series(
                    &rs,
                    &["cohort", "end_source_and_worktrees", "distinct_bytes"]
                )),
                mib_range(series(
                    &rs,
                    &["cohort", "end_target_dirs_of_worktrees", "distinct_bytes"]
                )),
            ));
        }
    }

    out.push_str("\n### Clone arm against plain Git, per pair [modeled]\n\nTotal free-space delta of the clone arm over plain Git's in the same pair and cache mode (below 1 means the clone arm used less). Range over pairs.\n\n| Cache | clone / plain Git, total | clone minus plain Git, total (MiB) | clone / plain Git, create only |\n|---|---|---|---|\n");
    for m in modes {
        let plain = pick(m, "plain-git");
        let clone = pick(m, "clone");
        let mut tot = Vec::new();
        let mut diff = Vec::new();
        let mut cr = Vec::new();
        for p in &plain {
            let Some(c) = clone.iter().find(|c| c["pair"] == p["pair"]) else {
                continue;
            };
            let (pt, ct) = (
                at(p, &["free_delta_bytes", "total"]).as_f64(),
                at(c, &["free_delta_bytes", "total"]).as_f64(),
            );
            if let (Some(pt), Some(ct)) = (pt, ct) {
                if pt > 0.0 {
                    tot.push(ct / pt);
                }
                diff.push(ct - pt);
            }
            if let (Some(pc), Some(cc)) = (
                at(p, &["free_delta_bytes", "create"]).as_f64(),
                at(c, &["free_delta_bytes", "create"]).as_f64(),
            ) {
                if pc > 0.0 {
                    cr.push(cc / pc);
                }
            }
        }
        if tot.is_empty() {
            continue;
        }
        out.push_str(&format!(
            "| {m} | {} | {} | {} |\n",
            num_range(tot, 2),
            mib_range(diff),
            num_range(cr, 2)
        ));
    }

    out.push_str("\n### Build wall time, ms, median of run medians [min to max] (secondary; host load recorded per run)\n\n| Cache | Arm | create (per worktree) | source build | build A (per worktree) | build C (per worktree) | host load at start |\n|---|---|---|---|---|---|---|\n");
    for m in modes {
        for k in kinds {
            let rs = pick(m, k);
            if rs.is_empty() {
                continue;
            }
            let per_run = |path: &[&str]| -> Vec<f64> {
                rs.iter()
                    .filter_map(|r| {
                        median(
                            at(r, path)
                                .as_array()?
                                .iter()
                                .filter_map(Value::as_f64)
                                .collect(),
                        )
                    })
                    .collect()
            };
            out.push_str(&format!(
                "| {m} | {k} | {} | {} | {} | {} | {} |\n",
                num_range(per_run(&["create_ms"]), 0),
                num_range(series(&rs, &["source_build_ms"]), 0),
                num_range(per_run(&["build_ms", "a"]), 0),
                num_range(per_run(&["build_ms", "c"]), 0),
                num_range(series(&rs, &["host_load", "load_1m_at_start"]), 1),
            ));
        }
    }
    out
}

#[test]
fn the_summary_reads_a_record() {
    let rec = json!({
        "record": "s6-arm", "arm": "clone", "cache": "copy", "pair": 0, "passed": true,
        "cache_counts": {"a": {"hit": 10}, "b": {"miss": 10}, "c": {"hit": 10}},
        "free_delta_bytes": {"create": 1048576, "build_a": 2097152, "build_b": 1048576, "revert_and_build_c": 1048576, "total": 5242880},
        "cohort": {"end_cache": {"distinct_bytes": 1048576}, "end_source_and_worktrees": {"distinct_bytes": 2097152}, "end_target_dirs_of_worktrees": {"distinct_bytes": 4194304}},
        "create_ms": [10.0, 20.0], "source_build_ms": 100.0, "build_ms": {"a": [1.0], "b": [1.0], "c": [1.0]},
        "host_load": {"load_1m_at_start": 1.5},
    });
    let text = summarize(&[rec]);
    assert!(
        text.contains("| copy | clone | 1 | 1 | 10 / 10 / 10 |"),
        "{text}"
    );
    assert!(text.contains("5.00 [5.00 to 5.00]"), "{text}");
}

#[test]
#[ignore = "rebuilds the summary from the raw data in TREEPOOL_BUILD_OUT"]
fn summarize_1_12() {
    let dir = PathBuf::from(
        std::env::var("TREEPOOL_BUILD_OUT").expect("set TREEPOOL_BUILD_OUT to the data directory"),
    );
    let records: Vec<Value> = fs::read_to_string(dir.join("s6.jsonl"))
        .expect("read s6.jsonl")
        .lines()
        .map(|l| serde_json::from_str(l).expect("a JSON line"))
        .collect();
    fs::write(dir.join("s6-summary.md"), summarize(&records)).expect("write summary");
}
