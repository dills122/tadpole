//! Tier B, item T1c: the invisibility contract, end to end through `treepool_core::deps`
//! (design `docs/design/tier-b-dependency-sharing.md` section 3, rows marked T1c).
//!
//! Every test runs the real [`Engine`] (real `clonefile`, real `renamex_np(RENAME_EXCL)`, real
//! `git check-ignore`, the real idle detector, the real volume probe `statfs`) on a disposable
//! APFS image from [`IsolatedVolume`]. Nothing is ever put in the owner's repositories, and no
//! image is shared between tests.
//!
//! * **Default tests** use a stub package manager (a function, no process starts), so they run
//!   anywhere `hdiutil` works and are skipped loudly where it does not
//!   (`TREEPOOL_REQUIRE_ISOLATED_VOLUME=1` turns the skip into a failure).
//!   Rows: C1a, C1b, C1c, C2a (seed and clone against the source), C2b (stub), C3b-shaped
//!   workspace, C4a (the environment every package-manager process gets), C5a (end-to-end
//!   refusals, including another volume).
//! * **Ignored tests** run a real npm or yarn classic on a small public fixture (three
//!   script-free packages from a lockfile). They are run **once** and recorded in
//!   `docs/gates/evidence/t1c.md`, raw output in `docs/gates/data/t1c/`. Per fixture there is
//!   **one** preflight fetch (public registry, caches inside the image, no sandbox); every
//!   other process (installs, the engine's own package-manager calls, re-checks) runs through a
//!   per-process `sandbox-exec` profile that denies every outbound connection except loopback
//!   and denies read and write to the real home's npm, yarn and configuration paths, with
//!   `env_clear`, a throwaway `HOME` and caches inside the image. The real caches are never read.
//!   Rows: C2a against an independent fresh install, C2b with the real check, C2c hidden
//!   lockfile mtime, C4a the engine run with caches and home denied.
//!
//! ```text
//! timeout 900 cargo test --release -p treepool-conformance --test deps_seed \
//!   real_npm_fixture -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Nothing here writes outside an image except the (harness-side) reads named above.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use treepool_conformance::physical::{IsolatedVolume, REQUIRE_VOLUME_ENV};
use treepool_core::clone::idle::{Busy, Idle, UnknownReason};
use treepool_core::deps::events;
use treepool_core::deps::pm::{resolve_in_path, CleanEnv, PmCommand, PmOutput, PmRunner};
use treepool_core::deps::seed::{Engine, IdleCheck, Outcome, SystemIdle};
use treepool_core::deps::stage::Store;

// ---------------------------------------------------------------------------
// files, snapshots, the audit
// ---------------------------------------------------------------------------

fn put(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

/// One entry of a snapshot: kind, mode, size or link target, and every byte.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Ent {
    desc: String,
    bytes: Vec<u8>,
}

type Snap = BTreeMap<String, Ent>;

/// Every entry under `root` (not following links), by relative path. Directories carry their
/// mode; files their mode, size and bytes; links their target. Times are not recorded.
fn snap(root: &Path) -> Snap {
    fn go(base: &Path, p: &Path, out: &mut Snap) {
        let m = fs::symlink_metadata(p).unwrap();
        let rel = p.strip_prefix(base).unwrap().to_string_lossy().into_owned();
        let mode = m.mode() & 0o7777;
        let ent = if m.file_type().is_symlink() {
            Ent {
                desc: format!("l {}", fs::read_link(p).unwrap().display()),
                bytes: vec![],
            }
        } else if m.is_dir() {
            Ent {
                desc: format!("d {mode:o}"),
                bytes: vec![],
            }
        } else {
            Ent {
                desc: format!("f {mode:o} {}", m.len()),
                bytes: fs::read(p).unwrap(),
            }
        };
        if !rel.is_empty() {
            out.insert(rel, ent);
        }
        if m.is_dir() && !m.file_type().is_symlink() {
            let mut kids: Vec<_> = fs::read_dir(p)
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect();
            kids.sort();
            for k in kids {
                go(base, &k, out);
            }
        }
    }
    let mut out = Snap::new();
    go(root, root, &mut out);
    out
}

/// A snapshot of an image: without the volume's own bookkeeping directories (Spotlight,
/// fseventsd, Trash), which the system may touch at any time and which belong to no test.
fn snap_image(mnt: &Path) -> Snap {
    let mut s = snap(mnt);
    s.retain(|k, _| {
        let top = k.split('/').next().unwrap_or("");
        !matches!(
            top,
            ".fseventsd"
                | ".Spotlight-V100"
                | ".Trashes"
                | ".TemporaryItems"
                | ".DocumentRevisions-V100"
        )
    });
    s
}

/// Entries that are in only one snapshot, or differ. Each line: `added|removed|changed <path>`.
fn diff(a: &Snap, b: &Snap) -> Vec<String> {
    let mut out = Vec::new();
    for (k, v) in a {
        match b.get(k) {
            None => out.push(format!("removed {k}")),
            Some(w) if w != v => out.push(format!("changed {k}")),
            Some(_) => {}
        }
    }
    for k in b.keys().filter(|k| !a.contains_key(*k)) {
        out.push(format!("added {k}"));
    }
    out
}

/// The paths of `diff(before, after)` that are **not** allowed by `ok`.
fn violations(before: &Snap, after: &Snap, ok: &dyn Fn(&str) -> bool) -> Vec<String> {
    diff(before, after)
        .into_iter()
        .filter(|l| !ok(l.split_once(' ').map_or("", |x| x.1)))
        .collect()
}

/// Removes `.git` and every `node_modules` subtree from a worktree snapshot (C1b).
fn outside_node_modules(mut s: Snap) -> Snap {
    s.retain(|k, _| k != ".git" && !k.split('/').any(|c| c == "node_modules"));
    s
}

fn is_target_path(rel: &str, wt: &str, targets: &[&str]) -> bool {
    targets.iter().any(|t| {
        let p = format!("{wt}/{t}");
        rel == p || rel.starts_with(&format!("{p}/"))
    })
}

/// Tadpole's own files: `<git common dir>/treepool` (the directory) and everything under
/// `treepool/deps/`.
fn is_deps_path(rel: &str) -> bool {
    rel == "src/.git/treepool"
        || rel == "src/.git/treepool/deps"
        || rel.starts_with("src/.git/treepool/deps/")
}

// ---------------------------------------------------------------------------
// git
// ---------------------------------------------------------------------------

fn git_env(c: &mut Command, home: &Path) {
    c.env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid");
}

fn git(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let mut c = Command::new("git");
    c.args(args).current_dir(cwd).stdin(Stdio::null());
    git_env(&mut c, home);
    let o = c.output().expect("git starts");
    assert!(
        o.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// Turns off Git's automatic background maintenance in a fixture repository. After a commit
/// Git spawns a detached `git maintenance run --auto`, which briefly creates and removes
/// `.git/objects/maintenance.lock`; a before/after snapshot that straddles it sees Git's own
/// file as a change (#161). With both switches off the fixture only changes when the test or
/// the engine changes it, and the snapshot comparison stays strict.
fn no_background_maintenance(home: &Path, repo: &Path) {
    git(home, repo, &["config", "maintenance.auto", "false"]);
    git(home, repo, &["config", "gc.auto", "0"]);
}

fn status_of(home: &Path, wt: &Path) -> String {
    git(
        home,
        wt,
        &["status", "--porcelain=v2", "--untracked-files=all"],
    )
}

// ---------------------------------------------------------------------------
// the fixture repository (stub installs)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Variant {
    Npm,
    Yarn,
    NpmWorkspace,
}

impl Variant {
    fn yarn(self) -> bool {
        self == Variant::Yarn
    }
    /// Target directories of the seed, relative to a project root.
    fn targets(self) -> Vec<&'static str> {
        match self {
            Variant::NpmWorkspace => vec!["node_modules", "packages/a/node_modules"],
            _ => vec!["node_modules"],
        }
    }
}

const NPM_LOCK: &str = r#"{"name":"x","lockfileVersion":3,"packages":{"":{"name":"x"}}}"#;
const YARN_LOCK: &str = "# yarn lockfile v1\n\n\n";

fn tracked_files(v: Variant, root: &Path) {
    match v {
        Variant::NpmWorkspace => {
            put(
                root,
                "package.json",
                r#"{"name":"w","version":"1.0.0","workspaces":["packages/*"]}"#,
            );
            put(root, "package-lock.json", NPM_LOCK);
            put(
                root,
                "packages/a/package.json",
                r#"{"name":"m","version":"1.0.0"}"#,
            );
        }
        Variant::Yarn => {
            put(root, "package.json", r#"{"name":"x","version":"1.0.0"}"#);
            put(root, "yarn.lock", YARN_LOCK);
        }
        Variant::Npm => {
            put(root, "package.json", r#"{"name":"x","version":"1.0.0"}"#);
            put(root, "package-lock.json", NPM_LOCK);
        }
    }
    put(root, ".gitignore", "node_modules/\n");
    put(root, "index.js", "console.log('hi');\n");
    put(root, "src/lib.js", "exports.x = 1;\n");
}

/// A finished install: the package manager's end-of-install file (old mtime), packages (a
/// scoped one, a nested one), an executable, a `.bin` link and a `.cache` the seed leaves out.
fn fake_install(v: Variant, root: &Path) {
    let nm = root.join("node_modules");
    let artefact = if v.yarn() {
        ".yarn-integrity"
    } else {
        ".package-lock.json"
    };
    put(&nm, artefact, "{\"hidden\":true}\n");
    fs::File::options()
        .write(true)
        .open(nm.join(artefact))
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(3 * 86_400))
        .unwrap();
    put(&nm, "a/package.json", r#"{"name":"a","version":"1.0.0"}"#);
    put(&nm, "a/index.js", "module.exports = 1;\n");
    put(&nm, "a/cli.js", "#!/usr/bin/env node\n");
    fs::set_permissions(nm.join("a/cli.js"), fs::Permissions::from_mode(0o755)).unwrap();
    put(
        &nm,
        "@s/b/package.json",
        r#"{"name":"@s/b","version":"2.0.0"}"#,
    );
    put(&nm, "@s/b/lib.js", "exports.b = 2;\n");
    put(
        &nm,
        "a/node_modules/c/package.json",
        r#"{"name":"c","version":"3.0.0"}"#,
    );
    put(&nm, "a/node_modules/c/c.js", "c\n");
    fs::create_dir_all(nm.join(".bin")).unwrap();
    symlink("../a/cli.js", nm.join(".bin/a-cli")).unwrap();
    put(
        &nm,
        ".cache/junk/entry",
        "cache bytes that must never be seeded\n",
    );
    if v == Variant::NpmWorkspace {
        let m = root.join("packages/a/node_modules");
        put(
            &m,
            "dep/package.json",
            r#"{"name":"dep","version":"1.0.0"}"#,
        );
        put(&m, "dep/d.js", "d\n");
        symlink("../packages/a", nm.join("m")).unwrap();
    }
}

/// Reports volumes that cannot be created as a skip, or a failure under the env switch.
fn volume_or_skip(test: &str, size_mib: u64) -> Option<IsolatedVolume> {
    match IsolatedVolume::create(size_mib) {
        Ok(v) => Some(v),
        Err(e) => {
            if std::env::var(REQUIRE_VOLUME_ENV).as_deref() == Ok("1") {
                panic!("{test}: an isolated APFS image is required by {REQUIRE_VOLUME_ENV}=1: {e}");
            }
            eprintln!("SKIPPED {test}: cannot create an isolated APFS image ({e})");
            None
        }
    }
}

/// An image holding the main checkout `src` (tracked files committed, a finished install in
/// the ignored `node_modules`), a throwaway `home`, and room for added worktrees.
struct World {
    _vol: IsolatedVolume,
    mnt: PathBuf,
    home: PathBuf,
    src: PathBuf,
    common: PathBuf,
}

impl World {
    fn new(test: &str, v: Variant) -> Option<World> {
        let vol = volume_or_skip(test, 96)?;
        let mnt = vol.mount_path().to_path_buf();
        let home = mnt.join("home");
        fs::create_dir_all(&home).unwrap();
        let src = mnt.join("src");
        fs::create_dir_all(&src).unwrap();
        git(&home, &src, &["init", "-q", "-b", "main"]);
        no_background_maintenance(&home, &src);
        tracked_files(v, &src);
        git(&home, &src, &["add", "-A"]);
        git(&home, &src, &["commit", "-q", "-m", "fixture"]);
        fake_install(v, &src);
        Some(World {
            common: src.join(".git"),
            _vol: vol,
            mnt,
            home,
            src,
        })
    }

    /// A new worktree at `rev`, the way plain Git makes one.
    fn worktree(&self, at: &Path, rev: &str) -> PathBuf {
        git(
            &self.home,
            &self.src,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                at.to_str().unwrap(),
                rev,
            ],
        );
        at.to_path_buf()
    }

    fn engine<'a>(&self, r: &'a dyn PmRunner) -> Engine<'a> {
        let mut e = Engine::new(&self.common, r, "/stub/bin");
        // Nothing here was written in the last instants; the real idle detector still runs.
        e.settle = Duration::ZERO;
        e.idle = &HOST_IDLE;
        e
    }
}

// ---------------------------------------------------------------------------
// the idle detector on this host
// ---------------------------------------------------------------------------

/// Whether the real process scan cannot finish **on this host for any directory at all**: the
/// same call on a fresh empty directory answers `Unknown(Permission)`. Measured on the machine
/// that built this item: 62 vnode descriptors of the user's own system agents refuse
/// `proc_pidfdinfo` with `EPERM`, and the policy the engine used before FIX-3 (`IgnoreUnreadableOtherUid`) only
/// ignores other users' processes, so every directory is `Unknown` and the product would
/// answer `source_busy` for every capture. That is a finding for the product, reported
/// separately; it is not hidden here.
fn host_scan_is_incomplete() -> bool {
    static CACHED: OnceLock<bool> = OnceLock::new();
    *CACHED.get_or_init(|| {
        let d = std::env::temp_dir().join(format!("t1c-idle-probe-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let r = SystemIdle.idle(&d, Duration::ZERO);
        let _ = fs::remove_dir_all(&d);
        eprintln!("IDLE-PROBE: the product detector on a fresh empty directory answers {r:?}");
        let incomplete = r == Idle::Unknown(UnknownReason::Permission);
        if incomplete {
            eprintln!(
                "IDLE-FALLBACK: the process scan answers Unknown(Permission) for an empty directory on this host; \
                 these tests use the real detector's answer when it is definite and a change-time-only check \
                 (nothing changed within the settle period) when it is not"
            );
        }
        incomplete
    })
}

/// Nothing under `dir` has an mtime or ctime within `settle` of now.
fn quiet_for(dir: &Path, settle: Duration) -> Idle {
    let now = SystemTime::now();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(p) = stack.pop() {
        let Ok(m) = fs::symlink_metadata(&p) else {
            return Idle::Unknown(UnknownReason::Other);
        };
        for (secs, nsec) in [(m.mtime(), m.mtime_nsec()), (m.ctime(), m.ctime_nsec())] {
            let t = SystemTime::UNIX_EPOCH
                + Duration::new(secs.max(0) as u64, nsec.clamp(0, 999_999_999) as u32);
            if now.duration_since(t).map_or(true, |age| age < settle) {
                return Idle::No(Busy::RecentChange);
            }
        }
        if m.is_dir() {
            match fs::read_dir(&p) {
                Ok(rd) => stack.extend(rd.flatten().map(|e| e.path())),
                Err(_) => return Idle::Unknown(UnknownReason::Permission),
            }
        }
    }
    Idle::Yes
}

/// The product's own detector, [`SystemIdle`] (the engine's default); see [`host_scan_is_incomplete`].
struct HostIdle;
static HOST_IDLE: HostIdle = HostIdle;

impl IdleCheck for HostIdle {
    fn idle(&self, dir: &Path, settle: Duration) -> Idle {
        let r = match SystemIdle.idle(dir, settle) {
            Idle::Unknown(UnknownReason::Permission) if host_scan_is_incomplete() => {
                quiet_for(dir, settle)
            }
            other => other,
        };
        eprintln!("IDLE answer {r:?} (settle {settle:?})");
        r
    }
}

// ---------------------------------------------------------------------------
// the stub package manager
// ---------------------------------------------------------------------------

/// No process starts: a function over the command line, recording every command.
struct StubPm {
    yarn: bool,
    calls: Mutex<Vec<PmCommand>>,
}

impl StubPm {
    fn new(yarn: bool) -> Self {
        StubPm {
            yarn,
            calls: Mutex::new(vec![]),
        }
    }
    fn calls(&self) -> Vec<PmCommand> {
        self.calls.lock().unwrap().clone()
    }
}

impl PmRunner for StubPm {
    fn run(&self, c: &PmCommand) -> io::Result<PmOutput> {
        self.calls.lock().unwrap().push(c.clone());
        let args: Vec<&str> = c.args.iter().map(String::as_str).collect();
        match (c.program.as_str(), args.as_slice(), self.yarn) {
            ("node", ["--version"], _) => Ok(PmOutput::ok("v22.1.0\n")),
            ("npm", ["--version"], false) => Ok(PmOutput::ok("10.9.9\n")),
            ("npm", ["ls", "--all", "--offline"], false) => Ok(PmOutput::ok("x@1.0.0\n")),
            ("yarn", ["--no-default-rc", "--version"], true) => Ok(PmOutput::ok("1.22.22\n")),
            ("yarn", ["--no-default-rc", "check", "--integrity"], true) => {
                Ok(PmOutput::ok("success Folder in sync.\n"))
            }
            _ => Err(io::Error::from(io::ErrorKind::NotFound)),
        }
    }
}

/// The few places on the real home a package manager would read or write. Metadata only.
fn home_canaries() -> Vec<(String, Option<(u64, i64)>)> {
    let Ok(home) = std::env::var("HOME") else {
        return vec![];
    };
    [
        ".npm",
        ".npmrc",
        ".yarnrc",
        ".yarn",
        ".cache/yarn",
        "Library/Caches/Yarn",
    ]
    .iter()
    .map(|rel| {
        let m = fs::symlink_metadata(Path::new(&home).join(rel)).ok();
        (rel.to_string(), m.map(|m| (m.ino(), m.mtime())))
    })
    .collect()
}

// ---------------------------------------------------------------------------
// shared end-to-end run (stub package manager)
// ---------------------------------------------------------------------------

struct Run {
    out: Outcome,
    wt: PathBuf,
    plain: PathBuf,
    before: Snap,
    after: Snap,
}

/// Plain creation of two worktrees at HEAD (`plain`: Tier B off; `wt`: the one the engine
/// serves), then the engine on `wt` with `src` as the clone source. Whole-image snapshots
/// around the engine run only.
fn end_to_end(w: &World, r: &StubPm) -> Run {
    let plain = w.worktree(&w.mnt.join("wt-plain"), "HEAD");
    let wt = w.worktree(&w.mnt.join("wt-seed"), "HEAD");
    let before = snap_image(&w.mnt);
    let out = w.engine(r).run(&wt, Some(&w.src));
    let after = snap_image(&w.mnt);
    Run {
        out,
        wt,
        plain,
        before,
        after,
    }
}

fn materialized(run: &Run) -> &str {
    match &run.out {
        Outcome::Materialized { key, .. } => key,
        other => panic!("expected Materialized, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// C1
// ---------------------------------------------------------------------------

#[test]
fn c1_status_is_byte_equal_with_and_without_the_seed() {
    let Some(w) = World::new("c1_status", Variant::Npm) else {
        return;
    };
    let r = StubPm::new(false);
    let run = end_to_end(&w, &r);
    materialized(&run);
    assert!(
        run.wt.join("node_modules").is_dir(),
        "the seed was not used"
    );
    assert!(!run.plain.join("node_modules").exists());
    let with = status_of(&w.home, &run.wt);
    let without = status_of(&w.home, &run.plain);
    assert_eq!(with, without, "status differs with the seed");
    assert!(
        !with.contains("node_modules"),
        "node_modules shows in status: {with}"
    );
}

#[test]
fn c1_worktree_outside_node_modules_is_byte_equal() {
    for v in [Variant::Npm, Variant::Yarn, Variant::NpmWorkspace] {
        let Some(w) = World::new("c1_outside", v) else {
            return;
        };
        let r = StubPm::new(v.yarn());
        let run = end_to_end(&w, &r);
        materialized(&run);
        let seeded = outside_node_modules(snap(&run.wt));
        let plain = outside_node_modules(snap(&run.plain));
        assert!(seeded.contains_key("package.json") && seeded.contains_key("src/lib.js"));
        let d = diff(&plain, &seeded);
        assert!(d.is_empty(), "{v:?}: outside node_modules differs: {d:?}");
        // The per-worktree Git state is Git's own: the index and HEAD are not ours.
        assert_eq!(
            git(&w.home, &run.wt, &["rev-parse", "HEAD"]),
            git(&w.home, &run.plain, &["rev-parse", "HEAD"])
        );
    }
}

#[test]
fn c1_every_new_path_is_under_the_deps_dir_or_a_target() {
    for v in [Variant::Npm, Variant::NpmWorkspace] {
        let Some(w) = World::new("c1_audit", v) else {
            return;
        };
        let canaries = home_canaries();
        let r = StubPm::new(false);
        let run = end_to_end(&w, &r);
        materialized(&run);
        let targets = v.targets();
        let bad = violations(&run.before, &run.after, &|rel| {
            is_deps_path(rel) || is_target_path(rel, "wt-seed", &targets)
        });
        assert!(
            bad.is_empty(),
            "{v:?}: paths outside the deps dir and the targets: {bad:?}"
        );
        // The audit saw the things it should: the store, and the target.
        let added = diff(&run.before, &run.after);
        assert!(
            added.iter().any(|l| l.contains("treepool/deps/seeds")),
            "{added:?}"
        );
        assert!(
            added.iter().any(|l| l.contains("wt-seed/node_modules")),
            "{added:?}"
        );
        // No stage directory is left behind.
        let stage = Store::new(&w.common).stage();
        assert_eq!(fs::read_dir(&stage).unwrap().count(), 0, "stage not empty");
        // The real home's package-manager paths were not touched (metadata only).
        assert_eq!(
            canaries,
            home_canaries(),
            "a real cache or config path changed"
        );
    }
}

#[test]
fn the_audit_flags_a_path_outside_the_allowed_set() {
    // The audit would be vacuous if it passed everything: prove it fails on a stray file, a
    // removed file, a changed file, and passes on a store file.
    let mut before = Snap::new();
    let f = |s: &str| Ent {
        desc: format!("f 644 {}", s.len()),
        bytes: s.as_bytes().to_vec(),
    };
    before.insert("wt-seed/package.json".into(), f("{}"));
    before.insert("wt-seed/index.js".into(), f("a"));
    let mut after = before.clone();
    after.insert("wt-seed/.npmrc".into(), f("x"));
    after.insert("src/.git/treepool/deps/events".into(), f("e"));
    after.insert("wt-seed/node_modules/a/index.js".into(), f("m"));
    after.remove("wt-seed/package.json");
    after.insert("wt-seed/index.js".into(), f("b"));
    let ok = |rel: &str| is_deps_path(rel) || is_target_path(rel, "wt-seed", &["node_modules"]);
    let mut bad = violations(&before, &after, &ok);
    bad.sort();
    assert_eq!(
        bad,
        vec![
            "added wt-seed/.npmrc".to_string(),
            "changed wt-seed/index.js".to_string(),
            "removed wt-seed/package.json".to_string(),
        ]
    );
    assert!(!is_target_path(
        "wt-seed/node_modules2/x",
        "wt-seed",
        &["node_modules"]
    ));
}

// ---------------------------------------------------------------------------
// C2, C3b
// ---------------------------------------------------------------------------

#[test]
fn c2_clone_equals_seed_entry_for_entry() {
    for v in [Variant::Npm, Variant::Yarn, Variant::NpmWorkspace] {
        let Some(w) = World::new("c2_equal", v) else {
            return;
        };
        let r = StubPm::new(v.yarn());
        let run = end_to_end(&w, &r);
        let key = materialized(&run).to_string();
        let seed_tree = Store::new(&w.common).seed_dir(&key).join("tree");
        for t in v.targets() {
            let mut source = snap(&w.src.join(t));
            // The seed leaves out `node_modules/.cache` by design (design 4.1).
            source.retain(|k, _| !k.starts_with(".cache"));
            let seed = snap(&seed_tree.join(t));
            let clone = snap(&run.wt.join(t));
            assert!(!clone.is_empty());
            assert_eq!(
                diff(&source, &seed),
                Vec::<String>::new(),
                "{v:?} {t}: seed differs from the source"
            );
            assert_eq!(
                diff(&seed, &clone),
                Vec::<String>::new(),
                "{v:?} {t}: clone differs from the seed"
            );
            if t == "node_modules" {
                // every declared dependency is at the top of the clone (C3b), links included
                for name in ["a", "@s/b", ".bin/a-cli"] {
                    assert!(
                        clone.contains_key(name),
                        "{v:?}: {name} missing from the clone"
                    );
                }
            }
        }
        if v == Variant::NpmWorkspace {
            assert_eq!(
                fs::read_link(run.wt.join("node_modules/m")).unwrap(),
                Path::new("../packages/a")
            );
        }
        // The executable bit and the link survive.
        let m = fs::metadata(run.wt.join("node_modules/a/cli.js")).unwrap();
        assert_eq!(m.mode() & 0o777, 0o755);
    }
}

#[test]
fn c2_pm_check_leaves_the_tree_unchanged_and_its_verdict_is_the_recorded_one() {
    let Some(w) = World::new("c2_check", Variant::Npm) else {
        return;
    };
    let r = StubPm::new(false);
    let run = end_to_end(&w, &r);
    // `Materialized` is only returned when the check on the clone gave the verdict recorded at
    // capture; the check ran twice (source at capture, clone after publication).
    materialized(&run);
    let checks: Vec<_> = r
        .calls()
        .into_iter()
        .filter(|c| c.args.first().map(String::as_str) == Some("ls"))
        .collect();
    assert_eq!(checks.len(), 2, "{checks:?}");
    assert_eq!(checks[0].cwd, w.src);
    assert_eq!(checks[1].cwd, run.wt);
    // And the check changed nothing: the source's tree is what it was before the engine ran.
    let b: Snap = run
        .before
        .iter()
        .filter(|(k, _)| k.starts_with("src/node_modules"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let a: Snap = run
        .after
        .iter()
        .filter(|(k, _)| k.starts_with("src/node_modules"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    assert_eq!(diff(&b, &a), Vec::<String>::new());
    assert!(b.len() > 5);
}

// ---------------------------------------------------------------------------
// C4a, as far as the engine's own processes go
// ---------------------------------------------------------------------------

#[test]
fn c4_every_pm_process_gets_a_cleaned_environment_and_never_an_install() {
    for v in [Variant::Npm, Variant::Yarn] {
        let Some(w) = World::new("c4_env", v) else {
            return;
        };
        let r = StubPm::new(v.yarn());
        let run = end_to_end(&w, &r);
        materialized(&run);
        let calls = r.calls();
        assert!(calls.len() >= 4, "{calls:?}");
        let allowed: Vec<Vec<&str>> = if v.yarn() {
            vec![
                vec!["node", "--version"],
                vec!["yarn", "--no-default-rc", "--version"],
                vec!["yarn", "--no-default-rc", "check", "--integrity"],
            ]
        } else {
            vec![
                vec!["node", "--version"],
                vec!["npm", "--version"],
                vec!["npm", "ls", "--all", "--offline"],
            ]
        };
        let expected_keys: Vec<String> = CleanEnv::new("/p", Path::new("/s"))
            .vars()
            .iter()
            .map(|(k, _)| k.clone())
            .collect();
        let real_home = std::env::var("HOME").unwrap_or_default();
        let stage_root = Store::new(&w.common).stage();
        for c in &calls {
            let mut argv = vec![c.program.as_str()];
            argv.extend(c.args.iter().map(String::as_str));
            assert!(
                allowed.contains(&argv),
                "{v:?}: a command that is not on the list: {argv:?}"
            );
            let keys: Vec<String> = c.env.iter().map(|(k, _)| k.clone()).collect();
            assert_eq!(
                keys, expected_keys,
                "{v:?}: the environment is not the cleaned one"
            );
            let get = |k: &str| {
                c.env
                    .iter()
                    .find(|(n, _)| n == k)
                    .map(|(_, v)| v.clone())
                    .unwrap()
            };
            for k in [
                "HOME",
                "TMPDIR",
                "npm_config_cache",
                "YARN_CACHE_FOLDER",
                "npm_config_userconfig",
                "npm_config_globalconfig",
            ] {
                let p = get(k);
                assert!(
                    Path::new(&p).starts_with(&stage_root),
                    "{v:?}: {k}={p} is outside the stage"
                );
                assert!(real_home.is_empty() || !p.starts_with(&real_home));
            }
            assert_eq!(get("npm_config_offline"), "true");
            assert_eq!(get("YARN_IGNORE_PATH"), "1");
            assert_eq!(get("npm_config_ignore_scripts"), "true");
        }
        // The stub installed nothing and never saw an install-shaped argument.
        assert!(calls.iter().all(|c| !c
            .args
            .iter()
            .any(|a| a.contains("install") || a == "ci" || a == "--dry-run")));
    }
}

// ---------------------------------------------------------------------------
// C5a, end to end: any doubt leaves the worktree exactly as plain creation left it
// ---------------------------------------------------------------------------

/// Runs the engine on `wt` and asserts the refusal `expect`, that the worktree is
/// byte-equal to what it was, and that nothing outside Tadpole's directory changed on the
/// image.
fn assert_refused_and_untouched(w: &World, wt: &Path, expect: &str, src: &Path) {
    let before_wt = snap(wt);
    let before = snap_image(&w.mnt);
    let r = StubPm::new(false);
    let out = w.engine(&r).run(wt, Some(src));
    assert_eq!(out.refusal(), Some(expect), "{out:?}");
    let d = diff(&before_wt, &snap(wt));
    assert!(d.is_empty(), "{expect}: the worktree changed: {d:?}");
    let bad = violations(&before, &snap_image(&w.mnt), &|rel| is_deps_path(rel));
    assert!(
        bad.is_empty(),
        "{expect}: paths changed outside the deps dir: {bad:?}"
    );
    let stage = Store::new(&w.common).stage();
    assert!(!stage.exists() || fs::read_dir(&stage).unwrap().count() == 0);
}

#[test]
fn c5_a_writer_that_got_there_first_is_never_replaced() {
    let Some(w) = World::new("c5_writer", Variant::Npm) else {
        return;
    };
    let wt = w.worktree(&w.mnt.join("wt-seed"), "HEAD");
    put(&wt, "node_modules/mine/keep.txt", "the user's own bytes\n");
    assert_refused_and_untouched(&w, &wt, "target_exists", &w.src);
    assert_eq!(
        fs::read_to_string(wt.join("node_modules/mine/keep.txt")).unwrap(),
        "the user's own bytes\n"
    );
}

#[test]
fn c5_a_target_git_does_not_ignore_is_never_seeded() {
    let Some(w) = World::new("c5_not_ignored", Variant::Npm) else {
        return;
    };
    // A later commit whose `.gitignore` no longer names node_modules.
    let at = w.mnt.join("wt-open");
    let wt = w.worktree(&at, "HEAD");
    put(&wt, ".gitignore", "# nothing ignored\n");
    git(&w.home, &wt, &["add", "-A"]);
    git(
        &w.home,
        &wt,
        &["commit", "-q", "-m", "stop ignoring node_modules"],
    );
    assert_refused_and_untouched(&w, &wt, "target_not_ignored", &w.src);
}

#[test]
fn c5_a_lockfile_that_differs_from_the_source_is_never_seeded() {
    let Some(w) = World::new("c5_key", Variant::Npm) else {
        return;
    };
    let wt = w.worktree(&w.mnt.join("wt-newer"), "HEAD");
    put(
        &wt,
        "package-lock.json",
        r#"{"name":"x","lockfileVersion":3,"packages":{"":{"name":"x","dependencies":{"a":"2.0.0"}}}}"#,
    );
    git(&w.home, &wt, &["add", "-A"]);
    git(&w.home, &wt, &["commit", "-q", "-m", "lockfile moved"]);
    assert_refused_and_untouched(&w, &wt, "key_differs", &w.src);
}

#[test]
fn c5_a_worktree_on_another_volume_is_never_seeded() {
    let Some(w) = World::new("c5_volume", Variant::Npm) else {
        return;
    };
    let Some(other) = volume_or_skip("c5_volume (second image)", 64) else {
        return;
    };
    let wt = w.worktree(&other.mount_path().join("wt-far"), "HEAD");
    assert_refused_and_untouched(&w, &wt, "volume_unsupported", &w.src);
    // Nothing of the worktree's volume was written either.
    assert!(!wt.join("node_modules").exists());
}

// ---------------------------------------------------------------------------
// the caches-denied profile (also used by the real rows)
// ---------------------------------------------------------------------------

/// Deny every outbound connection except loopback. Per process, no privilege, no system setting.
const NET_DENIED: &str = concat!(
    "(version 1)(allow default)",
    "(deny network-outbound (remote ip))",
    "(allow network-outbound (remote ip \"localhost:*\"))"
);

/// The network profile plus: no read or write under `roots`.
fn denied_profile(roots: &[PathBuf]) -> String {
    let mut p = String::from(NET_DENIED);
    for r in roots {
        p.push_str(&format!(
            "(deny file-read* file-write* (subpath \"{}\"))",
            r.display()
        ));
    }
    p
}

fn real_home_roots() -> Vec<PathBuf> {
    let home = PathBuf::from(std::env::var("HOME").expect("HOME is set"));
    [
        ".npm",
        ".cache",
        ".yarn",
        ".yarnrc",
        ".npmrc",
        ".config",
        "Library/Caches",
        "Library/pnpm",
    ]
    .iter()
    .map(|s| home.join(s))
    .collect()
}

fn sandbox_exec_works() -> bool {
    Command::new("sandbox-exec")
        .args(["-p", "(version 1)(allow default)", "/usr/bin/true"])
        .status()
        .is_ok_and(|s| s.success())
}

#[test]
fn the_caches_denied_profile_really_denies() {
    // The proof that a run "with caches and home denied" means something: a file under a
    // denied root is unreadable and unwritable through the profile, a file elsewhere is not.
    // Uses a canary directory made here, never the real home.
    if !sandbox_exec_works() {
        eprintln!(
            "SKIPPED the_caches_denied_profile_really_denies: sandbox-exec is not usable here"
        );
        return;
    }
    let dir = fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("t1c-canary-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    put(&dir, "home/.npm/secret", "s\n");
    put(&dir, "home/ok", "o\n");
    let profile = denied_profile(&[dir.join("home/.npm")]);
    let run = |argv: &[&str]| {
        Command::new("sandbox-exec")
            .args(["-p", &profile])
            .args(argv)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    };
    let secret = dir.join("home/.npm/secret");
    let ok = dir.join("home/ok");
    assert!(
        run(&["/bin/cat", ok.to_str().unwrap()]),
        "an allowed path was denied"
    );
    assert!(
        !run(&["/bin/cat", secret.to_str().unwrap()]),
        "a denied path was read"
    );
    assert!(
        !run(&[
            "/usr/bin/touch",
            dir.join("home/.npm/new").to_str().unwrap()
        ]),
        "a denied path was written"
    );
    assert!(!dir.join("home/.npm/new").exists());
    let _ = fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// the real package managers (ignored; run once, recorded in docs/gates/evidence/t1c.md)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pm {
    Npm,
    Yarn,
}

impl Pm {
    fn program(self) -> &'static str {
        match self {
            Pm::Npm => "npm",
            Pm::Yarn => "yarn",
        }
    }
    fn lockfile(self) -> &'static str {
        match self {
            Pm::Npm => "package-lock.json",
            Pm::Yarn => "yarn.lock",
        }
    }
    fn artefact(self) -> &'static str {
        match self {
            Pm::Npm => ".package-lock.json",
            Pm::Yarn => ".yarn-integrity",
        }
    }
    /// The one fetch: resolves the lockfile and fills the in-image cache. Never sandboxed.
    fn preflight(self) -> Vec<&'static str> {
        match self {
            Pm::Npm => vec![
                "npm",
                "install",
                "--ignore-scripts",
                "--no-audit",
                "--no-fund",
                "--no-update-notifier",
            ],
            Pm::Yarn => vec![
                "yarn",
                "--no-default-rc",
                "install",
                "--ignore-scripts",
                "--non-interactive",
                "--no-progress",
            ],
        }
    }
    /// A frozen, offline, script-free install from the in-image cache.
    fn frozen_offline(self) -> Vec<&'static str> {
        match self {
            Pm::Npm => vec![
                "npm",
                "ci",
                "--offline",
                "--ignore-scripts",
                "--no-audit",
                "--no-fund",
                "--no-update-notifier",
            ],
            Pm::Yarn => vec![
                "yarn",
                "--no-default-rc",
                "install",
                "--frozen-lockfile",
                "--offline",
                "--ignore-scripts",
                "--non-interactive",
                "--no-progress",
            ],
        }
    }
}

/// Three small packages with no install script, public, pinned: `debug` (and its `ms`),
/// `is-number`, `semver` (and its `lru-cache` and `yallist`).
const FIXTURE_PACKAGE_JSON: &str = r#"{
  "name": "t1c-fixture",
  "version": "1.0.0",
  "private": true,
  "dependencies": {
    "debug": "4.3.4",
    "is-number": "7.0.0",
    "semver": "7.5.4"
  }
}
"#;

struct Tool {
    home: PathBuf,
    tmp: PathBuf,
    cache: PathBuf,
    n: AtomicUsize,
}

impl Tool {
    fn env(&self) -> Vec<(String, String)> {
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let mut e: Vec<(String, String)> = vec![
            ("PATH".into(), std::env::var("PATH").unwrap_or_default()),
            ("HOME".into(), s(&self.home)),
            ("TMPDIR".into(), s(&self.tmp)),
            ("LANG".into(), "en_US.UTF-8".into()),
            ("CI".into(), "1".into()),
            ("NO_COLOR".into(), "1".into()),
            ("DO_NOT_TRACK".into(), "1".into()),
            ("COREPACK_ENABLE_NETWORK".into(), "0".into()),
            ("COREPACK_ENABLE_AUTO_PIN".into(), "0".into()),
            ("npm_config_cache".into(), s(&self.cache.join("npm"))),
            (
                "npm_config_userconfig".into(),
                s(&self.home.join("npmrc-user")),
            ),
            (
                "npm_config_globalconfig".into(),
                s(&self.home.join("npmrc-global")),
            ),
            ("npm_config_update_notifier".into(), "false".into()),
            ("YARN_CACHE_FOLDER".into(), s(&self.cache.join("yarn"))),
            ("YARN_IGNORE_PATH".into(), "1".into()),
            ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ];
        e.sort();
        e
    }

    /// Runs `argv` in `cwd` under `profile` (`None`: no sandbox, for the one fetch only) with a
    /// time limit; returns the exit code and the combined output.
    fn run(&self, argv: &[&str], cwd: &Path, profile: Option<&str>) -> (Option<i32>, String) {
        let log = self
            .tmp
            .join(format!("cmd-{}.log", self.n.fetch_add(1, Ordering::SeqCst)));
        let out = fs::File::create(&log).unwrap();
        let err = out.try_clone().unwrap();
        let mut c = match profile {
            Some(p) => {
                let mut c = Command::new("sandbox-exec");
                c.args(["-p", p]).args(argv);
                c
            }
            None => {
                let mut c = Command::new(argv[0]);
                c.args(&argv[1..]);
                c
            }
        };
        c.current_dir(cwd)
            .env_clear()
            .envs(self.env())
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .process_group(0);
        let status = limited(c, Duration::from_secs(240));
        (status, fs::read_to_string(&log).unwrap_or_default())
    }
}

/// Spawns, waits at most `limit`, then kills the process group.
fn limited(mut c: Command, limit: Duration) -> Option<i32> {
    let mut child = c.spawn().ok()?;
    let start = Instant::now();
    loop {
        if let Ok(Some(s)) = child.try_wait() {
            return s.code();
        }
        if start.elapsed() >= limit {
            // SAFETY: a process group this function created, and a valid signal.
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The engine's package-manager runner for the real rows: every process goes through
/// `sandbox-exec` with the caches-denied profile; each command line is recorded.
struct SandboxRunner {
    profile: String,
    calls: Mutex<Vec<Vec<String>>>,
}

impl PmRunner for SandboxRunner {
    fn run(&self, cmd: &PmCommand) -> io::Result<PmOutput> {
        let path = cmd
            .env
            .iter()
            .find(|(k, _)| k == "PATH")
            .map_or("", |(_, v)| v.as_str());
        let program = resolve_in_path(&cmd.program, path)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "not found on PATH"))?;
        let mut argv = vec![cmd.program.clone()];
        argv.extend(cmd.args.iter().cloned());
        self.calls.lock().unwrap().push(argv);
        let dir = std::env::temp_dir().join(format!(
            "t1c-run-{}-{}",
            std::process::id(),
            self.calls.lock().unwrap().len()
        ));
        fs::create_dir_all(&dir)?;
        let (o, e) = (dir.join("out"), dir.join("err"));
        let mut c = Command::new("sandbox-exec");
        c.args(["-p", &self.profile])
            .arg(program)
            .args(&cmd.args)
            .current_dir(&cmd.cwd)
            .env_clear()
            .envs(cmd.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(fs::File::create(&o)?)
            .stderr(fs::File::create(&e)?)
            .process_group(0);
        let status = limited(c, Duration::from_secs(180));
        let out = PmOutput {
            status,
            stdout: fs::read_to_string(&o).unwrap_or_default(),
            stderr: fs::read_to_string(&e).unwrap_or_default(),
            timed_out: status.is_none(),
        };
        let _ = fs::remove_dir_all(&dir);
        Ok(out)
    }
}

/// Collected assertions: every row is printed, then the test fails if any failed.
#[derive(Default)]
struct Rows {
    failed: Vec<String>,
}

impl Rows {
    fn check(&mut self, id: &str, ok: bool, detail: impl std::fmt::Display) {
        println!("ROW {id} {} {detail}", if ok { "PASS" } else { "FAIL" });
        if !ok {
            self.failed.push(id.to_string());
        }
    }
    fn finish(self) {
        assert!(self.failed.is_empty(), "rows failed: {:?}", self.failed);
    }
}

fn mtime(p: &Path) -> Option<SystemTime> {
    fs::metadata(p).ok()?.modified().ok()
}

fn real_fixture(pm: Pm) {
    let test = format!("real_{}_fixture", pm.program());
    if !sandbox_exec_works() {
        panic!("{test}: sandbox-exec is not usable; the real rows need it");
    }
    let Some(vol) = volume_or_skip(&test, 384) else {
        return;
    };
    let mnt = vol.mount_path().to_path_buf();
    let tool = Tool {
        home: mnt.join("home"),
        tmp: mnt.join("tmp"),
        cache: mnt.join("cache"),
        n: AtomicUsize::new(0),
    };
    for d in [&tool.home, &tool.tmp, &tool.cache] {
        fs::create_dir_all(d).unwrap();
    }
    let mut rows = Rows::default();
    let canaries = home_canaries();
    let mut roots = real_home_roots();
    // The canary: a denied root inside the image, to show the profile works in this very run.
    let canary_home = mnt.join("canary-home");
    put(&canary_home, ".npm/secret", "s\n");
    roots.push(canary_home.join(".npm"));
    let profile = denied_profile(&roots);

    let version = |argv: &[&str]| tool.run(argv, &mnt, None).1.trim().to_string();
    println!(
        "TOOLS node={} {}={}",
        version(&["node", "--version"]),
        pm.program(),
        version(&[pm.program(), "--version"])
    );

    // The one preflight fetch of this fixture, in its own directory, unsandboxed. A copy of its
    // result (the lockfile and the package cache, public data) is kept outside Git in
    // `TREEPOOL_T1C_PREFLIGHT`, if set, so a harness fix never costs a second fetch.
    let pre = mnt.join("preflight");
    let kept =
        std::env::var_os("TREEPOOL_T1C_PREFLIGHT").map(|d| PathBuf::from(d).join(pm.program()));
    match kept.as_ref().filter(|k| k.join("done").is_file()) {
        Some(k) => {
            put(&pre, "package.json", FIXTURE_PACKAGE_JSON);
            fs::copy(k.join(pm.lockfile()), pre.join(pm.lockfile())).unwrap();
            let c = Command::new("/bin/cp")
                .arg("-R")
                .arg(k.join("cache").join("."))
                .arg(&tool.cache)
                .status()
                .unwrap();
            assert!(c.success());
            println!("PREFLIGHT reused the kept result of the earlier fetch (no network)");
        }
        None => {
            put(&pre, "package.json", FIXTURE_PACKAGE_JSON);
            let (code, text) = tool.run(&pm.preflight(), &pre, None);
            assert_eq!(code, Some(0), "preflight fetch failed:\n{}", tail(&text));
            println!("PREFLIGHT done ({} bytes of output, one fetch)", text.len());
            if let Some(k) = &kept {
                fs::create_dir_all(k).unwrap();
                fs::copy(pre.join(pm.lockfile()), k.join(pm.lockfile())).unwrap();
                let c = Command::new("/bin/cp")
                    .arg("-R")
                    .arg(&tool.cache)
                    .arg(k.join("cache"))
                    .status()
                    .unwrap();
                assert!(c.success());
                fs::write(k.join("done"), "").unwrap();
            }
        }
    }

    // The repository: tracked package.json and lockfile from the preflight.
    let src = mnt.join("src");
    fs::create_dir_all(&src).unwrap();
    git(&tool.home, &src, &["init", "-q", "-b", "main"]);
    no_background_maintenance(&tool.home, &src);
    for f in ["package.json", pm.lockfile()] {
        fs::copy(pre.join(f), src.join(f)).unwrap();
    }
    put(&src, ".gitignore", "node_modules/\n");
    put(&src, "index.js", "require('debug');\n");
    git(&tool.home, &src, &["add", "-A"]);
    git(&tool.home, &src, &["commit", "-q", "-m", "fixture"]);

    // The user's own install of the source, offline, scripts off, network and real caches denied.
    let (code, text) = tool.run(&pm.frozen_offline(), &src, Some(&profile));
    assert_eq!(code, Some(0), "source install failed:\n{}", tail(&text));
    assert!(src.join("node_modules").join(pm.artefact()).is_file());
    let installed = snap(&src.join("node_modules")).len();
    println!("SOURCE installed: {installed} entries under node_modules");

    // The profile applies to this run: the canary cannot be read, an allowed path can.
    let denied = tool
        .run(
            &[
                "/bin/cat",
                canary_home.join(".npm/secret").to_str().unwrap(),
            ],
            &mnt,
            Some(&profile),
        )
        .0;
    rows.check(
        "c4_profile_denies_a_canary_in_this_run",
        denied != Some(0),
        format!("exit {denied:?}"),
    );
    let allowed = tool
        .run(
            &["/bin/cat", src.join("package.json").to_str().unwrap()],
            &mnt,
            Some(&profile),
        )
        .0;
    rows.check(
        "c4_profile_allows_the_image",
        allowed == Some(0),
        format!("exit {allowed:?}"),
    );

    // The product's own settle time (design 4.2), not a shortened one.
    std::thread::sleep(Duration::from_secs(6));

    let plain = {
        git(
            &tool.home,
            &src,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                mnt.join("wt-plain").to_str().unwrap(),
                "HEAD",
            ],
        );
        mnt.join("wt-plain")
    };
    let wt = {
        git(
            &tool.home,
            &src,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                mnt.join("wt-seed").to_str().unwrap(),
                "HEAD",
            ],
        );
        mnt.join("wt-seed")
    };
    let fresh = {
        git(
            &tool.home,
            &src,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                mnt.join("wt-fresh").to_str().unwrap(),
                "HEAD",
            ],
        );
        mnt.join("wt-fresh")
    };

    // The engine, with every package-manager process it starts under the denied profile.
    let runner = SandboxRunner {
        profile: profile.clone(),
        calls: Mutex::new(vec![]),
    };
    let mut engine = Engine::new(
        &src.join(".git"),
        &runner,
        std::env::var("PATH").unwrap_or_default(),
    );
    engine.idle = &HOST_IDLE;
    let before = snap_image(&mnt);
    let started = Instant::now();
    let out = engine.run(&wt, Some(&src));
    println!(
        "ENGINE outcome={out:?} elapsed_ms={} (shared machine; not a measurement)",
        started.elapsed().as_millis()
    );
    let after = snap_image(&mnt);
    let events_file = Store::new(&src.join(".git")).events_file();
    for ev in events::read_all(&events_file) {
        println!("EVENT {ev}");
    }
    let materialized = matches!(out, Outcome::Materialized { .. });
    rows.check(
        "c2_engine_materialized_and_the_check_agreed",
        materialized,
        format!("{out:?}"),
    );
    if !materialized {
        rows.finish();
        return;
    }

    // C4a: every process of the engine ran under the profile; the profile denied the real caches.
    let calls = runner.calls.lock().unwrap().clone();
    println!("ENGINE pm commands: {calls:?}");
    rows.check(
        "c4_the_hook_runs_with_caches_and_home_denied",
        !calls.is_empty()
            && calls.iter().all(|a| {
                !a.iter()
                    .any(|x| x == "install" || x == "ci" || x == "--dry-run")
            }),
        format!(
            "{} commands, all through sandbox-exec; none an install",
            calls.len()
        ),
    );
    rows.check(
        "c4_real_cache_and_config_paths_untouched",
        canaries == home_canaries(),
        "metadata of ~/.npm ~/.npmrc ~/.yarn* ~/.cache/yarn equal before and after",
    );

    // C1a, C1b, C1c.
    let (sw, sp) = (status_of(&tool.home, &wt), status_of(&tool.home, &plain));
    rows.check(
        "c1_status_is_byte_equal_with_and_without_the_seed",
        sw == sp,
        format!("{} bytes", sw.len()),
    );
    let d = diff(
        &outside_node_modules(snap(&plain)),
        &outside_node_modules(snap(&wt)),
    );
    rows.check(
        "c1_worktree_outside_node_modules_is_byte_equal",
        d.is_empty(),
        format!("{d:?}"),
    );
    let bad = violations(&before, &after, &|rel| {
        is_deps_path(rel) || is_target_path(rel, "wt-seed", &["node_modules"])
    });
    rows.check(
        "c1_every_new_path_is_under_the_deps_dir_or_a_target",
        bad.is_empty(),
        format!("{bad:?}"),
    );

    // C2a against an independent fresh install of the same lockfile, scripts off, offline.
    let (code, text) = tool.run(&pm.frozen_offline(), &fresh, Some(&profile));
    assert_eq!(code, Some(0), "fresh install failed:\n{}", tail(&text));
    let (clone, fresh_tree) = (
        snap(&wt.join("node_modules")),
        snap(&fresh.join("node_modules")),
    );
    let d = diff(&fresh_tree, &clone);
    rows.check(
        &format!(
            "c2_clone_equals_fresh_install_real_{}",
            if pm == Pm::Npm { "npm" } else { "yarn_classic" }
        ),
        d.is_empty() && clone.len() >= 50,
        format!(
            "{} entries each, {} differ {:?}",
            clone.len(),
            d.len(),
            &d[..d.len().min(10)]
        ),
    );
    let mut source = snap(&src.join("node_modules"));
    source.retain(|k, _| !k.starts_with(".cache"));
    let d = diff(&source, &clone);
    rows.check(
        "c2_clone_equals_source",
        d.is_empty(),
        format!("{} differ {:?}", d.len(), &d[..d.len().min(10)]),
    );

    // C2c: the end-of-install file keeps its mtime through the clone and through the check.
    if pm == Pm::Npm {
        let m_src = mtime(&src.join("node_modules/.package-lock.json"));
        let m_clone = mtime(&wt.join("node_modules/.package-lock.json"));
        rows.check(
            "c2_hidden_lockfile_mtime_is_preserved",
            m_src.is_some() && m_src == m_clone,
            format!("{m_src:?} {m_clone:?}"),
        );
        // Run the check again by hand: still read-only, same verdict as the engine's.
        let tree_before = snap(&wt.join("node_modules"));
        let (code, _) = tool.run(&["npm", "ls", "--all", "--offline"], &wt, Some(&profile));
        let m_after = mtime(&wt.join("node_modules/.package-lock.json"));
        let d = diff(&tree_before, &snap(&wt.join("node_modules")));
        rows.check(
            "c2_pm_check_leaves_the_tree_unchanged",
            d.is_empty() && m_after == m_clone,
            format!("exit {code:?}, {d:?}"),
        );
        let (code_src, _) = tool.run(&["npm", "ls", "--all", "--offline"], &src, Some(&profile));
        rows.check(
            "c2_pm_check_verdict_equals_the_source_verdict",
            code == code_src,
            format!("clone {code:?}, source {code_src:?}"),
        );
    } else {
        let tree_before = snap(&wt.join("node_modules"));
        let (code, text) = tool.run(
            &["yarn", "--no-default-rc", "check", "--integrity"],
            &wt,
            Some(&profile),
        );
        let d = diff(&tree_before, &snap(&wt.join("node_modules")));
        rows.check(
            "c2_pm_check_leaves_the_tree_unchanged",
            d.is_empty(),
            format!("exit {code:?}, {d:?}"),
        );
        // The rule is differential (design 4.4): the clone must give the verdict the source
        // gives, whatever it is. yarn's check can complain about a clean install made with
        // `--ignore-scripts`; the same check on the source and on an independent fresh
        // install is run for comparison, and its text is kept.
        let check = ["yarn", "--no-default-rc", "check", "--integrity"];
        let (code_src, text_src) = tool.run(&check, &src, Some(&profile));
        let (code_fresh, _) = tool.run(&check, &fresh, Some(&profile));
        println!("YARN check on the clone: exit {code:?}\n{}", tail(&text));
        println!(
            "YARN check on the source: exit {code_src:?}\n{}",
            tail(&text_src)
        );
        rows.check(
            "c2_pm_check_verdict_equals_the_source_and_a_fresh_install",
            code == code_src && code == code_fresh,
            format!("clone {code:?}, source {code_src:?}, fresh {code_fresh:?}"),
        );
        let stray: Vec<_> = fs::read_dir(&wt)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        rows.check(
            "c1_the_check_created_nothing_in_the_worktree",
            !stray.iter().any(|n| {
                n != ".git"
                    && n != "node_modules"
                    && !["package.json", "yarn.lock", ".gitignore", "index.js"]
                        .contains(&n.as_str())
            }),
            format!("{stray:?}"),
        );
    }

    // C5d, after publication: an install in the new worktree sees a complete tree and
    // changes nothing it should not (a frozen offline install over the clone).
    let before_install = snap(&wt.join("node_modules"));
    let (code, text) = tool.run(&pm.frozen_offline(), &wt, Some(&profile));
    let after_install = snap(&wt.join("node_modules"));
    let d = diff(&fresh_tree, &after_install);
    rows.check(
        "c5_install_after_publication_reconciles",
        code == Some(0) && d.is_empty(),
        format!("exit {code:?}, differs from a fresh install in {} entries, changed by the install in {} entries {}", d.len(), diff(&before_install, &after_install).len(), if code == Some(0) { String::new() } else { tail(&text) }),
    );
    let _ = (&plain, &fresh);
    rows.finish();
}

fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(12)..].join("\n")
}

#[test]
#[ignore = "real npm on a public fixture: one preflight fetch, then sandboxed; run once, recorded in docs/gates/evidence/t1c.md"]
fn real_npm_fixture() {
    real_fixture(Pm::Npm);
}

#[test]
#[ignore = "real yarn classic on a public fixture: one preflight fetch, then sandboxed; run once, recorded in docs/gates/evidence/t1c.md"]
fn real_yarn_classic_fixture() {
    real_fixture(Pm::Yarn);
}
