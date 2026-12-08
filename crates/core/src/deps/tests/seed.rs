//! T1b tests: the seed store's normal paths, C2 and C3, the refusal table (C5a), eviction
//! and the event log. Shared fixtures live here (`pub(super)`) for `faults.rs` and
//! `writer.rs`. No npm, yarn or node process ever starts: every package manager is
//! `TRunner`, a stub. Filesystem work is real: `clonefile`, `RENAME_EXCL`, `statfs` run on the
//! system temp directory, which is APFS on a Mac (the product is macOS only).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use sha2::{Digest, Sha256};
use tempfile::TempDir;

use crate::clone::idle::{Busy, Idle};
use crate::deps::clone::{FsOps, SysOps, VolumeInfo};
use crate::deps::events;
use crate::deps::hash;
use crate::deps::hex;
use crate::deps::pm::{PmCommand, PmOutput, PmRunner};
use crate::deps::seed::{Engine, EvictPolicy, GitIgnore, IdleCheck, IgnoreCheck, Outcome, Points};
use crate::deps::stage::Store;
use crate::deps::verify::{read_marker, ContentMode};

// ---------------------------------------------------------------------------
// fixtures
// ---------------------------------------------------------------------------

pub(super) const NPM_LOCK: &str =
    r#"{"name":"x","lockfileVersion":3,"packages":{"":{"name":"x"}}}"#;
pub(super) const YARN_LOCK: &str = "# yarn lockfile v1\n\n\n";

pub(super) fn put(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

/// A project directory: manifest, lockfile, `.gitignore`.
pub(super) fn project(dir: &Path, yarn: bool) {
    fs::create_dir_all(dir).unwrap();
    put(dir, "package.json", r#"{"name":"x","version":"1.0.0"}"#);
    if yarn {
        put(dir, "yarn.lock", YARN_LOCK);
    } else {
        put(dir, "package-lock.json", NPM_LOCK);
    }
    put(dir, ".gitignore", "node_modules/\n");
}

/// A finished install under `dir/node_modules`: hidden lockfile (or yarn's integrity file),
/// packages, a scoped one, a nested one, a `.bin` link, an executable, and a `.cache`.
pub(super) fn install(dir: &Path, yarn: bool) {
    let nm = dir.join("node_modules");
    let artefact = if yarn {
        ".yarn-integrity"
    } else {
        ".package-lock.json"
    };
    put(&nm, artefact, "{\"hidden\":true}\n");
    let when = SystemTime::now() - Duration::from_secs(86_400 * 3);
    fs::File::options()
        .write(true)
        .open(nm.join(artefact))
        .unwrap()
        .set_modified(when)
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
}

/// An npm workspace: root plus `packages/a`, each with a `node_modules`, and a link from the
/// root's `node_modules` to the member (relative, inside the project).
pub(super) fn workspace_project(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    put(
        dir,
        "package.json",
        r#"{"name":"w","version":"1.0.0","workspaces":["packages/*"]}"#,
    );
    put(dir, "package-lock.json", NPM_LOCK);
    put(dir, ".gitignore", "node_modules/\n");
    put(
        dir,
        "packages/a/package.json",
        r#"{"name":"m","version":"1.0.0"}"#,
    );
}

pub(super) fn workspace_install(dir: &Path) {
    install(dir, false);
    let m = dir.join("packages/a/node_modules");
    put(
        &m,
        "dep/package.json",
        r#"{"name":"dep","version":"1.0.0"}"#,
    );
    put(&m, "dep/d.js", "d\n");
    symlink("../packages/a", dir.join("node_modules/m")).unwrap();
}

/// A map of every entry under `dir`: kind, mode, size or link target, and a content hash.
pub(super) fn snap(dir: &Path) -> BTreeMap<String, String> {
    fn go(base: &Path, p: &Path, out: &mut BTreeMap<String, String>) {
        let m = fs::symlink_metadata(p).unwrap();
        let rel = p.strip_prefix(base).unwrap().to_string_lossy().into_owned();
        let d = if m.file_type().is_symlink() {
            format!("l {}", fs::read_link(p).unwrap().display())
        } else if m.is_dir() {
            format!("d {:o}", m.mode() & 0o7777)
        } else {
            format!(
                "f {:o} {} {}",
                m.mode() & 0o7777,
                m.len(),
                hex(&Sha256::digest(fs::read(p).unwrap()))
            )
        };
        out.insert(rel, d);
        if m.is_dir() {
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
    let mut out = BTreeMap::new();
    go(dir, dir, &mut out);
    out
}

// ---------------------------------------------------------------------------
// stubs
// ---------------------------------------------------------------------------

type CheckFn = Box<dyn Fn(&Path) -> PmOutput>;
type VolumeFn = Box<dyn Fn(&Path) -> VolumeInfo>;
type Tune = Box<dyn Fn(&mut Engine<'_>)>;

/// A package manager that is a function: no process starts.
pub(super) struct TRunner {
    pub yarn: bool,
    pub node: String,
    pub pm_version: String,
    /// Programs that are "not on PATH".
    pub missing: Vec<&'static str>,
    /// The reply of the read-only check, given the directory it ran in.
    pub check: CheckFn,
    pub calls: Mutex<Vec<PmCommand>>,
}

impl TRunner {
    pub fn npm() -> Self {
        TRunner {
            yarn: false,
            node: "v22.1.0\n".into(),
            pm_version: "10.9.9\n".into(),
            missing: vec![],
            check: Box::new(|_| PmOutput::ok("x@1.0.0\n")),
            calls: Mutex::new(vec![]),
        }
    }
    pub fn yarn() -> Self {
        TRunner {
            yarn: true,
            pm_version: "1.22.22\n".into(),
            ..TRunner::npm()
        }
    }
    pub fn calls(&self) -> Vec<PmCommand> {
        self.calls.lock().unwrap().clone()
    }
}

impl PmRunner for TRunner {
    fn run(&self, c: &PmCommand) -> io::Result<PmOutput> {
        self.calls.lock().unwrap().push(c.clone());
        if self.missing.contains(&c.program.as_str()) {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        let args: Vec<&str> = c.args.iter().map(String::as_str).collect();
        match (c.program.as_str(), args.as_slice(), self.yarn) {
            ("node", ["--version"], _) => Ok(PmOutput::ok(&self.node)),
            ("npm", ["--version"], false) => Ok(PmOutput::ok(&self.pm_version)),
            ("npm", ["ls", "--all", "--offline"], false) => Ok((self.check)(&c.cwd)),
            ("yarn", ["--no-default-rc", "--version"], true) => Ok(PmOutput::ok(&self.pm_version)),
            ("yarn", ["--no-default-rc", "check", "--integrity"], true) => Ok((self.check)(&c.cwd)),
            _ => Err(io::Error::from(io::ErrorKind::NotFound)),
        }
    }
}

pub(super) struct StubIdle(pub Idle);
impl IdleCheck for StubIdle {
    fn idle(&self, _: &Path, _: Duration) -> Idle {
        self.0
    }
}

pub(super) struct StubIgnore(pub bool);
impl IgnoreCheck for StubIgnore {
    fn is_ignored(&self, _: &Path, _: &str) -> io::Result<bool> {
        Ok(self.0)
    }
}

/// Kills the run at the `n`th step boundary (counting from 0) and records every name seen.
pub(super) struct KillAt {
    pub n: usize,
    pub seen: Cell<usize>,
    pub names: RefCell<Vec<&'static str>>,
}
impl KillAt {
    pub fn new(n: usize) -> Self {
        KillAt {
            n,
            seen: Cell::new(0),
            names: RefCell::new(vec![]),
        }
    }
}
impl Points for KillAt {
    fn at(&self, name: &'static str) -> bool {
        let i = self.seen.get();
        self.seen.set(i + 1);
        self.names.borrow_mut().push(name);
        i == self.n
    }
}

/// The real filesystem with faults: a failing `clone_dir`, hooks before a clone or a rename,
/// and a pretend volume.
#[derive(Default)]
pub(super) struct Hooked {
    /// Fail the `n`th (0-based) `clone_dir` with this errno.
    pub clone_fail: Option<(usize, i32)>,
    /// Runs once, before the first `clone_dir`.
    pub before_first_clone: Option<Box<dyn Fn()>>,
    /// Runs before the `n`th (0-based) `rename_excl` whose destination is not under `stage/`.
    pub before_publish: Option<(usize, Box<dyn Fn()>)>,
    /// Overrides the answer of `volume` for a path.
    pub volume: Option<VolumeFn>,
    pub clones: Cell<usize>,
    pub publishes: Cell<usize>,
}

impl FsOps for Hooked {
    fn volume(&self, p: &Path) -> io::Result<VolumeInfo> {
        match &self.volume {
            Some(f) => Ok(f(p)),
            None => SysOps.volume(p),
        }
    }
    fn clone_dir(&self, src: &Path, dst: &Path) -> io::Result<()> {
        let n = self.clones.get();
        self.clones.set(n + 1);
        if n == 0 {
            if let Some(f) = &self.before_first_clone {
                f();
            }
        }
        if let Some((at, errno)) = self.clone_fail {
            if at == n {
                return Err(io::Error::from_raw_os_error(errno));
            }
        }
        SysOps.clone_dir(src, dst)
    }
    fn rename_excl(&self, from: &Path, to: &Path) -> io::Result<()> {
        let published = !to.components().any(|c| c.as_os_str() == "stage");
        if published && from.components().any(|c| c.as_os_str() == "stage") {
            let n = self.publishes.get();
            self.publishes.set(n + 1);
            if let Some((at, f)) = &self.before_publish {
                if *at == n {
                    f();
                }
            }
        }
        SysOps.rename_excl(from, to)
    }
}

/// A repository's worth of directories: a source project, new worktrees and the Git dir.
pub(super) struct Fx {
    pub dir: TempDir,
    pub common: PathBuf,
    pub source: PathBuf,
}

impl Fx {
    /// `yarn` picks the package manager; the source has a finished install.
    pub fn new(yarn: bool) -> Self {
        let dir = TempDir::new().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let fx = Fx {
            common: root.join("git"),
            source: root.join("src"),
            dir,
        };
        fs::create_dir_all(&fx.common).unwrap();
        project(&fx.source, yarn);
        install(&fx.source, yarn);
        fx
    }

    /// A new worktree directory with the same manifest and lockfile, no `node_modules`.
    pub fn wt(&self, name: &str) -> PathBuf {
        let p = self.dir.path().canonicalize().unwrap().join(name);
        let yarn = self.source.join("yarn.lock").exists();
        project(&p, yarn);
        p
    }

    pub fn store(&self) -> Store {
        Store::new(&self.common)
    }

    /// The seed directories (keys) that exist, valid or not.
    pub fn seed_dirs(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(self.store().seeds())
            .map(|r| {
                r.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| !n.ends_with(".used"))
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }

    pub fn stage_entries(&self) -> Vec<String> {
        fs::read_dir(self.store().stage())
            .map(|r| {
                r.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    }
}

pub(super) static YES: StubIdle = StubIdle(Idle::Yes);
pub(super) static IGNORED: StubIgnore = StubIgnore(true);

/// An engine over the real filesystem with the stubs that make a test deterministic: idle,
/// ignored, no settle period.
pub(super) fn engine<'a>(fx: &Fx, runner: &'a dyn PmRunner) -> Engine<'a> {
    let mut e = Engine::new(&fx.common, runner, "/usr/bin:/bin");
    e.idle = &YES;
    e.ignore = &IGNORED;
    e.settle = Duration::ZERO;
    e
}

pub(super) fn is_materialized(o: &Outcome) -> bool {
    matches!(o, Outcome::Materialized { .. })
}

/// The refusal or rollback code of an outcome that did nothing.
pub(super) fn code_of(o: &Outcome) -> String {
    match o {
        Outcome::Refused(r) => r.code().to_string(),
        Outcome::RolledBack { reason, .. } => reason.code().to_string(),
        other => format!("not a refusal: {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// normal paths: C2a, C2b, C2c, C3b, the marker, the log
// ---------------------------------------------------------------------------

#[test]
fn capture_then_materialize_publishes_an_equal_tree() {
    // C2a: every entry equals the source's (the `.cache` aside), and the hidden lockfile
    // keeps its mtime (C2c).
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    let new = fx.wt("wt1");
    let before_source = snap(&fx.source);
    let o = engine(&fx, &runner).run(&new, Some(&fx.source));
    assert!(is_materialized(&o), "{o:?}");

    let mut want = snap(&fx.source.join("node_modules"));
    want.retain(|k, _| k != ".cache" && !k.starts_with(".cache/"));
    assert_eq!(snap(&new.join("node_modules")), want);
    assert!(!new.join("node_modules/.cache").exists());
    let m = |p: &Path| {
        fs::metadata(p.join("node_modules/.package-lock.json"))
            .unwrap()
            .modified()
            .unwrap()
    };
    assert_eq!(m(&new), m(&fx.source), "clonefile keeps mtimes (C2c)");
    assert_eq!(snap(&fx.source), before_source, "the source is untouched");
    assert_eq!(fx.seed_dirs().len(), 1);
}

#[test]
fn a_second_worktree_uses_the_seed_without_a_source() {
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    let e = engine(&fx, &runner);
    assert!(is_materialized(&e.run(&fx.wt("wt1"), Some(&fx.source))));
    fs::remove_dir_all(&fx.source).unwrap(); // the source is gone: the seed is the holder
    let wt2 = fx.wt("wt2");
    let o = e.run(&wt2, None);
    assert!(is_materialized(&o), "{o:?}");
    assert_eq!(
        snap(&wt2.join("node_modules")),
        snap(
            &fx.dir
                .path()
                .canonicalize()
                .unwrap()
                .join("wt1/node_modules")
        )
    );
}

#[test]
fn the_seed_has_a_marker_written_last_and_read_only_top_directories() {
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    engine(&fx, &runner).run(&fx.wt("wt1"), Some(&fx.source));
    let key = &fx.seed_dirs()[0];
    let seed = fx.store().seed_dir(key);
    let marker = read_marker(&seed).unwrap().expect("a marker");
    assert_eq!(&marker.key_hash, key);
    assert_eq!(marker.targets, vec!["node_modules".to_string()]);
    assert_eq!(marker.end_artefact, ".package-lock.json");
    assert_eq!(marker.check_exit, Some(0));
    assert!(marker.entries > 10 && marker.bytes > 0);
    assert_eq!(marker.source_id.len(), 16);
    assert!(!marker.source_id.contains('/'), "a hash, not the path");
    let mode = |p: &Path| fs::metadata(p).unwrap().mode() & 0o777;
    assert_eq!(mode(&seed), 0o500);
    assert_eq!(mode(&seed.join("tree")), 0o500);
    assert!(!seed.join("marker.json.tmp").exists());
    assert!(
        !seed.join("tree/node_modules/.cache").exists(),
        "`.cache` is excluded"
    );
}

#[test]
fn no_process_but_the_three_allowed_ones_ever_runs_and_none_is_an_install() {
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    engine(&fx, &runner).run(&fx.wt("wt1"), Some(&fx.source));
    let calls = runner.calls();
    assert!(!calls.is_empty());
    let stage = fx.store().stage();
    for c in &calls {
        let line = format!("{} {}", c.program, c.args.join(" "));
        assert!(
            ["node --version", "npm --version", "npm ls --all --offline"].contains(&line.as_str()),
            "unexpected command: {line}"
        );
        // The cleaned environment: scratch directories under the store's stage, offline,
        // scripts off, no inherited variable.
        let env: BTreeMap<_, _> = c.env.iter().cloned().collect();
        assert!(env["HOME"].starts_with(stage.to_str().unwrap()), "{line}");
        assert_eq!(env["npm_config_offline"], "true");
        assert_eq!(env["npm_config_ignore_scripts"], "true");
        assert_eq!(env["YARN_IGNORE_PATH"], "1");
        assert!(!env.contains_key("NPM_TOKEN") && !env.contains_key("SSH_AUTH_SOCK"));
    }
    // The check ran twice: once in the source (capture) and once in the new worktree.
    let checks: Vec<_> = calls
        .iter()
        .filter(|c| c.args.first().is_some_and(|a| a == "ls"))
        .collect();
    assert_eq!(checks.len(), 2);
    assert_eq!(checks[0].cwd, fx.source);
    assert!(checks[1].cwd.ends_with("wt1"));
}

#[test]
fn the_pm_check_is_differential_not_required_to_be_clean() {
    // The spike found that a clean fresh install can itself complain. A seed whose source
    // check "fails" the same way is fine: the clone must give the same verdict.
    let fx = Fx::new(false);
    let mut runner = TRunner::npm();
    runner.check = Box::new(|_| PmOutput {
        status: Some(1),
        stdout: "npm error code ELSPROBLEMS\nnpm error invalid: y@1\n".into(),
        stderr: String::new(),
        timed_out: false,
    });
    let o = engine(&fx, &runner).run(&fx.wt("wt1"), Some(&fx.source));
    assert!(is_materialized(&o), "{o:?}");
    let marker = read_marker(&fx.store().seed_dir(&fx.seed_dirs()[0]))
        .unwrap()
        .unwrap();
    assert_eq!(marker.check_exit, Some(1));
    assert!(marker.check_flags.contains("ELSPROBLEMS") && marker.check_flags.contains("invalid:"));
}

#[test]
fn a_clone_equals_the_declared_dependencies_of_the_seed() {
    // C3b: every package directory present in the source's top level is present in the clone.
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    let new = fx.wt("wt1");
    assert!(is_materialized(
        &engine(&fx, &runner).run(&new, Some(&fx.source))
    ));
    for p in [
        "a/package.json",
        "@s/b/package.json",
        "a/node_modules/c/package.json",
    ] {
        assert!(new.join("node_modules").join(p).is_file(), "{p}");
    }
}

#[test]
fn yarn_classic_roundtrip_uses_its_own_end_artefact_and_check() {
    let fx = Fx::new(true);
    let runner = TRunner::yarn();
    let new = fx.wt("wt1");
    let o = engine(&fx, &runner).run(&new, Some(&fx.source));
    assert!(is_materialized(&o), "{o:?}");
    assert!(new.join("node_modules/.yarn-integrity").is_file());
    let calls: Vec<String> = runner
        .calls()
        .iter()
        .map(|c| format!("{} {}", c.program, c.args.join(" ")))
        .collect();
    assert!(calls.contains(&"yarn --no-default-rc check --integrity".to_string()));
    assert!(calls.iter().all(|c| !c.contains("install")), "{calls:?}");
}

#[test]
fn workspace_members_are_seeded_and_published_together() {
    let fx = Fx::new(false);
    fs::remove_dir_all(&fx.source).unwrap();
    workspace_project(&fx.source);
    workspace_install(&fx.source);
    let new = fx.dir.path().canonicalize().unwrap().join("wt1");
    workspace_project(&new);
    let runner = TRunner::npm();
    let o = engine(&fx, &runner).run(&new, Some(&fx.source));
    assert!(matches!(o, Outcome::Materialized { dirs: 2, .. }), "{o:?}");
    assert!(new.join("packages/a/node_modules/dep/d.js").is_file());
    // The link to the member stays relative and resolves inside the new worktree.
    let link = new.join("node_modules/m");
    assert_eq!(
        fs::read_link(&link).unwrap(),
        PathBuf::from("../packages/a")
    );
    assert_eq!(fs::canonicalize(&link).unwrap(), new.join("packages/a"));
}

#[test]
fn esbuild_and_fsevents_scripts_are_allowed_and_any_other_is_refused() {
    // The T1a policy decision, applied at capture on the installed tree.
    for (name, expect_seeded) in [("esbuild", true), ("fsevents", true), ("sharp", false)] {
        let fx = Fx::new(false);
        put(
            &fx.source.join("node_modules"),
            &format!("{name}/package.json"),
            &format!(
                r#"{{"name":"{name}","version":"1.0.0","scripts":{{"postinstall":"node x.js"}}}}"#
            ),
        );
        let runner = TRunner::npm();
        let o = engine(&fx, &runner).run(&fx.wt("wt1"), Some(&fx.source));
        if expect_seeded {
            assert!(is_materialized(&o), "{name}: {o:?}");
        } else {
            assert_eq!(code_of(&o), "scripts_needed", "{name}");
        }
    }
}

#[test]
fn the_real_git_ignore_check_answers_for_a_directory_that_does_not_exist_yet() {
    let d = TempDir::new().unwrap();
    let p = d.path().canonicalize().unwrap();
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .args(args)
            .current_dir(&p)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    put(&p, ".gitignore", "node_modules/\n");
    assert!(GitIgnore.is_ignored(&p, "node_modules").unwrap());
    assert!(GitIgnore.is_ignored(&p, "packages/a/node_modules").unwrap());
    put(&p, ".gitignore", "other/\n");
    assert!(!GitIgnore.is_ignored(&p, "node_modules").unwrap());
}

#[test]
fn events_are_one_line_per_attempt_and_never_hold_a_path() {
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    let e = engine(&fx, &runner);
    e.run(&fx.wt("wt1"), Some(&fx.source));
    e.run(&fx.wt("wt2"), None);
    let lines = events::read_all(&fx.store().events_file());
    let outcomes: Vec<_> = lines
        .iter()
        .map(|l| {
            format!(
                "{}:{}",
                l["kind"].as_str().unwrap(),
                l["outcome"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(
        outcomes,
        [
            "capture:seeded",
            "materialize:materialized",
            "materialize:materialized"
        ]
    );
    let text = fs::read_to_string(fx.store().events_file()).unwrap();
    assert!(
        !text.contains(fx.dir.path().file_name().unwrap().to_str().unwrap()),
        "no path: {text}"
    );
    assert!(
        !text.contains("/private") && !text.contains("/var/"),
        "{text}"
    );
    assert!(lines[0]["entries"].as_u64().unwrap() > 10 && lines[0]["bytes"].as_u64().unwrap() > 0);
    assert_eq!(lines[0]["key"].as_str().unwrap().len(), 12);
}

// ---------------------------------------------------------------------------
// C5a: every refusal reason leaves the worktree untouched
// ---------------------------------------------------------------------------

/// One row: how to arrange the world and the engine, and the code the run must end with.
struct Row {
    name: &'static str,
    code: &'static str,
    /// Arranges the fixture (`new` is the new worktree) before the run.
    arrange: fn(&Fx, &Path),
    /// Adjusts the runner and the engine.
    tune: fn(&mut TRunner),
    /// Whether the new worktree is given a source to capture from.
    with_source: bool,
}

fn nothing(_: &Fx, _: &Path) {}
fn keep(_: &mut TRunner) {}

fn rows() -> Vec<Row> {
    vec![
        Row {
            name: "no lockfile",
            code: "no_pm",
            arrange: |_, n| fs::remove_file(n.join("package-lock.json")).unwrap(),
            tune: keep,
            with_source: true,
        },
        Row {
            name: "two lockfiles",
            code: "two_lockfiles",
            arrange: |_, n| put(n, "yarn.lock", YARN_LOCK),
            tune: keep,
            with_source: true,
        },
        Row {
            name: "pnpm",
            code: "pm_unsupported",
            arrange: |_, n| {
                fs::remove_file(n.join("package-lock.json")).unwrap();
                put(n, "pnpm-lock.yaml", "lockfileVersion: 9\n")
            },
            tune: keep,
            with_source: true,
        },
        Row {
            name: "npm not on PATH",
            code: "pm_missing_on_path",
            arrange: nothing,
            tune: |r| r.missing = vec!["npm"],
            with_source: true,
        },
        Row {
            name: "npm version unreadable",
            code: "pm_version_unknown",
            arrange: nothing,
            tune: |r| r.pm_version = "banana\n".into(),
            with_source: true,
        },
        Row {
            name: "node missing",
            code: "node_unknown",
            arrange: nothing,
            tune: |r| r.missing = vec!["node"],
            with_source: true,
        },
        Row {
            name: "unmappable workspace",
            code: "workspace_unmappable",
            arrange: |_, n| {
                put(
                    n,
                    "package.json",
                    r#"{"name":"x","workspaces":["nothing/*"]}"#,
                )
            },
            tune: keep,
            with_source: true,
        },
        Row {
            name: "no seed yet and no source",
            code: "no_seed",
            arrange: nothing,
            tune: keep,
            with_source: false,
        },
        Row {
            name: "source lockfile differs",
            code: "key_differs",
            arrange: |fx, _| {
                put(
                    &fx.source,
                    "package-lock.json",
                    r#"{"name":"x","lockfileVersion":3,"packages":{"":{"name":"y"}}}"#,
                )
            },
            tune: keep,
            with_source: true,
        },
        Row {
            name: "source has no node_modules",
            code: "no_node_modules",
            arrange: |fx, _| fs::remove_dir_all(fx.source.join("node_modules")).unwrap(),
            tune: keep,
            with_source: true,
        },
        Row {
            name: "source node_modules is a symlink",
            code: "unsafe_symlink",
            arrange: |fx, _| {
                fs::remove_dir_all(fx.source.join("node_modules")).unwrap();
                symlink("/tmp", fx.source.join("node_modules")).unwrap()
            },
            tune: keep,
            with_source: true,
        },
        Row {
            name: "end-of-install file missing (half-installed)",
            code: "end_artefact_missing",
            arrange: |fx, _| {
                fs::remove_file(fx.source.join("node_modules/.package-lock.json")).unwrap()
            },
            tune: keep,
            with_source: true,
        },
        Row {
            name: "npm's retired-package folder (install running)",
            code: "unknown_dot_entry",
            arrange: |fx, _| {
                put(
                    &fx.source.join("node_modules"),
                    ".a-x1y2z3/package.json",
                    "{}",
                )
            },
            tune: keep,
            with_source: true,
        },
        Row {
            name: "absolute symlink",
            code: "unsafe_symlink",
            arrange: |fx, _| {
                symlink("/etc/hosts", fx.source.join("node_modules/.bin/abs")).unwrap()
            },
            tune: keep,
            with_source: true,
        },
        Row {
            name: "symlink that leaves the project",
            code: "unsafe_symlink",
            arrange: |fx, _| {
                symlink("../../../outside", fx.source.join("node_modules/.bin/esc")).unwrap()
            },
            tune: keep,
            with_source: true,
        },
        Row {
            name: "symlink with a collapsing spelling",
            code: "unsafe_symlink",
            arrange: |fx, _| {
                symlink("../a/../a/cli.js", fx.source.join("node_modules/.bin/sp")).unwrap()
            },
            tune: keep,
            with_source: true,
        },
        Row {
            name: "hard link",
            code: "unsafe_entry",
            arrange: |fx, _| {
                fs::hard_link(
                    fx.source.join("node_modules/a/index.js"),
                    fx.source.join("node_modules/a/linked.js"),
                )
                .unwrap()
            },
            tune: keep,
            with_source: true,
        },
        Row {
            name: "install script",
            code: "scripts_needed",
            arrange: |fx, _| {
                put(
                    &fx.source.join("node_modules"),
                    "bad/package.json",
                    r#"{"name":"bad","scripts":{"install":"x"}}"#,
                )
            },
            tune: keep,
            with_source: true,
        },
        Row {
            name: "binding.gyp",
            code: "scripts_needed",
            arrange: |fx, _| {
                put(
                    &fx.source.join("node_modules"),
                    "nat/package.json",
                    r#"{"name":"nat"}"#,
                );
                put(&fx.source.join("node_modules"), "nat/binding.gyp", "{}")
            },
            tune: keep,
            with_source: true,
        },
        Row {
            name: "the user got there first",
            code: "target_exists",
            arrange: |_, n| put(n, "node_modules/mine.txt", "mine\n"),
            tune: keep,
            with_source: true,
        },
        Row {
            name: "the check on the clone disagrees",
            code: "pm_check_failed",
            arrange: nothing,
            tune: |r| {
                r.check = Box::new(|cwd| {
                    if cwd.ends_with("src") {
                        PmOutput::ok("x@1\n")
                    } else {
                        PmOutput {
                            status: Some(1),
                            stdout: "invalid: x\n".into(),
                            stderr: String::new(),
                            timed_out: false,
                        }
                    }
                })
            },
            with_source: true,
        },
    ]
}

#[test]
fn c5a_every_refusal_reason_leaves_the_worktree_untouched() {
    for row in rows() {
        let fx = Fx::new(false);
        let new = fx.wt("wt1");
        (row.arrange)(&fx, &new);
        let mut runner = TRunner::npm();
        (row.tune)(&mut runner);
        let (src_before, new_before) = (snap(&fx.source), snap(&new));
        let source = row.with_source.then_some(fx.source.as_path());
        let o = engine(&fx, &runner).run(&new, source);
        assert_eq!(code_of(&o), row.code, "row {:?}: {o:?}", row.name);
        assert_eq!(
            snap(&new),
            new_before,
            "row {:?}: the worktree changed",
            row.name
        );
        assert_eq!(
            snap(&fx.source),
            src_before,
            "row {:?}: the source changed",
            row.name
        );
        // A capture that succeeded and a materialize that then refused or rolled back leave a
        // good seed; every refusal of the capture itself leaves none.
        if !["target_exists", "pm_check_failed"].contains(&row.code) {
            assert!(
                !fx.seed_dirs()
                    .iter()
                    .any(|d| fx.store().seed_dir(d).join("marker.json").exists()),
                "row {:?}: a refusal left a seed behind",
                row.name
            );
        }
        assert!(
            fx.stage_entries().is_empty(),
            "row {:?}: a stage directory was left",
            row.name
        );
    }
}

/// Rows that need a hook on the engine rather than on the files.
#[test]
fn c5a_refusals_that_come_from_the_engine_inputs() {
    let table: Vec<(&str, &str, Tune)> = vec![
        ("busy source", "source_busy", Box::new(|e| e.idle = &BUSY)),
        (
            "unknown idle",
            "source_busy",
            Box::new(|e| e.idle = &UNKNOWN),
        ),
        (
            "not ignored",
            "target_not_ignored",
            Box::new(|e| e.ignore = &NOT_IGNORED),
        ),
        (
            "cancelled",
            "cancelled",
            Box::new(|e| e.cancel = Some(&CANCELLED)),
        ),
        (
            "budget",
            "budget_exceeded",
            Box::new(|e| e.deadline = Some(Instant::now() - Duration::from_secs(1))),
        ),
    ];
    for (name, code, tune) in table {
        let fx = Fx::new(false);
        let new = fx.wt("wt1");
        let runner = TRunner::npm();
        let mut e = engine(&fx, &runner);
        tune(&mut e);
        let (src_before, new_before) = (snap(&fx.source), snap(&new));
        let o = e.run(&new, Some(&fx.source));
        assert_eq!(code_of(&o), code, "{name}: {o:?}");
        assert_eq!(snap(&new), new_before, "{name}");
        assert_eq!(snap(&fx.source), src_before, "{name}");
        assert!(fx.stage_entries().is_empty(), "{name}: stage left");
    }
}

static BUSY: StubIdle = StubIdle(Idle::No(Busy::Cwd { pid: 1 }));
static UNKNOWN: StubIdle = StubIdle(Idle::Unknown(crate::clone::idle::UnknownReason::Permission));
static NOT_IGNORED: StubIgnore = StubIgnore(false);
static CANCELLED: AtomicBool = AtomicBool::new(true);

#[test]
fn another_volume_and_a_non_apfs_volume_are_refused_before_anything_is_written() {
    for (name, vol) in [
        (
            "other volume",
            VolumeInfo {
                dev: u64::MAX,
                apfs: true,
            },
        ),
        (
            "not apfs",
            VolumeInfo {
                dev: 0,
                apfs: false,
            },
        ),
    ] {
        let fx = Fx::new(false);
        let new = fx.wt("wt1");
        let runner = TRunner::npm();
        let store_root = fx.store().root().to_path_buf();
        let hooked = Hooked {
            // The store lives on a pretend other volume; everything else is the real one.
            volume: Some(Box::new(move |p| {
                if p.starts_with(&store_root) {
                    vol
                } else {
                    SysOps.volume(p).unwrap()
                }
            })),
            ..Hooked::default()
        };
        let mut e = engine(&fx, &runner);
        e.ops = &hooked;
        let (src_before, new_before) = (snap(&fx.source), snap(&new));
        let o = e.run(&new, Some(&fx.source));
        assert_eq!(code_of(&o), "volume_unsupported", "{name}: {o:?}");
        assert_eq!(snap(&new), new_before);
        assert_eq!(snap(&fx.source), src_before);
        assert_eq!(hooked.clones.get(), 0, "{name}: nothing was cloned");
    }
}

// ---------------------------------------------------------------------------
// the seed store on its own: marker, shape and content checks, eviction
// ---------------------------------------------------------------------------

#[test]
fn seed_checks_name_what_is_wrong() {
    // seed_incomplete, seed_shape_differs, seed_content_differs: each with no source to
    // replace the seed from, so the refusal is what the caller sees.
    type Damage = fn(&Path);
    let cases: [(&str, &str, Damage); 5] = [
        ("marker removed", "seed_incomplete", |s| {
            fs::remove_file(s.join("marker.json")).unwrap()
        }),
        ("marker is not JSON", "seed_incomplete", |s| {
            fs::write(s.join("marker.json"), "{nope").unwrap()
        }),
        ("marker is a directory", "seed_incomplete", |s| {
            fs::remove_file(s.join("marker.json")).unwrap();
            fs::create_dir(s.join("marker.json")).unwrap()
        }),
        ("a package removed", "seed_shape_differs", |s| {
            fs::remove_dir_all(s.join("tree/node_modules/a/node_modules")).unwrap()
        }),
        ("a file's size changed", "seed_shape_differs", |s| {
            fs::write(
                s.join("tree/node_modules/a/index.js"),
                "longer than it was\n",
            )
            .unwrap()
        }),
    ];
    for (name, code, damage) in cases {
        let fx = Fx::new(false);
        let runner = TRunner::npm();
        let e = engine(&fx, &runner);
        assert!(is_materialized(&e.run(&fx.wt("wt1"), Some(&fx.source))));
        let seed = fx.store().seed_dir(&fx.seed_dirs()[0]);
        unprotect(&seed);
        damage(&seed);
        let wt2 = fx.wt("wt2");
        let before = snap(&wt2);
        let o = e.run(&wt2, None);
        assert_eq!(code_of(&o), code, "{name}: {o:?}");
        assert_eq!(snap(&wt2), before, "{name}");
    }
}

/// Makes a seed's directories writable so a test can damage it (as a user `rm` could).
pub(super) fn unprotect(seed: &Path) {
    for d in [seed.to_path_buf(), seed.join("tree")] {
        fs::set_permissions(&d, fs::Permissions::from_mode(0o700)).unwrap();
    }
}

#[test]
fn an_invalid_seed_is_replaced_from_the_source_never_repaired() {
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    let e = engine(&fx, &runner);
    assert!(is_materialized(&e.run(&fx.wt("wt1"), Some(&fx.source))));
    let key = fx.seed_dirs()[0].clone();
    let seed = fx.store().seed_dir(&key);
    unprotect(&seed);
    fs::remove_file(seed.join("tree/node_modules/a/index.js")).unwrap();
    let wt2 = fx.wt("wt2");
    let o = e.run(&wt2, Some(&fx.source));
    assert!(is_materialized(&o), "{o:?}");
    assert_eq!(fx.seed_dirs(), vec![key], "one seed, the new one");
    assert!(wt2.join("node_modules/a/index.js").is_file());
}

fn put_seeds(fx: &Fx, n: usize) -> Vec<String> {
    // n distinct seeds by distinct lockfile contents; each captured from its own source.
    let runner = TRunner::npm();
    for i in 0..n {
        let src = fx.dir.path().canonicalize().unwrap().join(format!("s{i}"));
        project(&src, false);
        put(
            &src,
            "package-lock.json",
            &format!(
                r#"{{"name":"x{i}","lockfileVersion":3,"packages":{{"":{{"name":"x{i}"}}}}}}"#
            ),
        );
        install(&src, false);
        let new = fx.wt(&format!("n{i}"));
        put(
            &new,
            "package-lock.json",
            &fs::read_to_string(src.join("package-lock.json")).unwrap(),
        );
        assert!(is_materialized(&engine(fx, &runner).run(&new, Some(&src))));
    }
    fx.seed_dirs()
}

fn set_used(fx: &Fx, key: &str, when: SystemTime) {
    let f = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(fx.store().used_file(key))
        .unwrap();
    f.set_modified(when).unwrap();
}

#[test]
fn eviction_keeps_the_newest_two_and_removes_unused_and_read_only_seeds() {
    let fx = Fx::new(false);
    let keys = put_seeds(&fx, 3);
    assert_eq!(keys.len(), 3);
    let now = SystemTime::now();
    for (i, k) in keys.iter().enumerate() {
        set_used(&fx, k, now - Duration::from_secs(60 * (i as u64 + 1)));
    }
    let runner = TRunner::npm();
    let e = engine(&fx, &runner);
    let removed = e.evict(&EvictPolicy::default(), now).unwrap();
    assert_eq!(removed, vec![keys[2].clone()], "the third newest goes");
    assert_eq!(fx.seed_dirs().len(), 2);

    // Unused for 15 days: removed even within the keep count.
    set_used(&fx, &keys[1], now - Duration::from_secs(15 * 86_400));
    let removed = e.evict(&EvictPolicy::default(), now).unwrap();
    assert_eq!(removed, vec![keys[1].clone()]);

    // `all`: the removal command and the low-space floor.
    let removed = e
        .evict(
            &EvictPolicy {
                all: true,
                ..EvictPolicy::default()
            },
            now,
        )
        .unwrap();
    assert_eq!(removed, vec![keys[0].clone()]);
    assert!(fx.seed_dirs().is_empty());
    assert!(
        fx.stage_entries().is_empty(),
        "a read-only seed is fully deleted"
    );
}

#[test]
fn using_a_seed_marks_it_used_for_eviction() {
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    let e = engine(&fx, &runner);
    e.run(&fx.wt("wt1"), Some(&fx.source));
    let key = fx.seed_dirs()[0].clone();
    set_used(
        &fx,
        &key,
        SystemTime::now() - Duration::from_secs(20 * 86_400),
    );
    e.run(&fx.wt("wt2"), None);
    let used = fs::metadata(fx.store().used_file(&key))
        .unwrap()
        .modified()
        .unwrap();
    assert!(used > SystemTime::now() - Duration::from_secs(60));
}

#[test]
fn the_content_hash_and_the_shape_hash_see_different_things() {
    // Spike: one flipped bit of the same size is accepted by every shallow check.
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    let mut e = engine(&fx, &runner);
    assert!(is_materialized(&e.run(&fx.wt("wt1"), Some(&fx.source))));
    let seed = fx.store().seed_dir(&fx.seed_dirs()[0]);
    let file = seed.join("tree/node_modules/a/index.js");
    let mut bytes = fs::read(&file).unwrap();
    bytes[3] ^= 0x01;
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(&file, bytes).unwrap();

    e.content = ContentMode::ShapeOnly;
    let wt2 = fx.wt("wt2");
    let o = e.run(&wt2, None);
    assert!(
        is_materialized(&o),
        "the shallow path accepts a flipped bit: {o:?}"
    );
    assert_eq!(
        fs::read(wt2.join("node_modules/a/index.js")).unwrap()[3],
        b'u' ^ 0x01
    );

    e.content = ContentMode::Always;
    let wt3 = fx.wt("wt3");
    let before = snap(&wt3);
    let o = e.run(&wt3, None);
    assert_eq!(code_of(&o), "seed_content_differs", "{o:?}");
    assert_eq!(snap(&wt3), before);
}

#[test]
fn the_shape_and_content_hashes_are_stable_and_exclude_only_the_cache() {
    let fx = Fx::new(false);
    let t = vec!["node_modules".to_string()];
    let a = hash::shapes(&fx.source, &t, true).unwrap();
    assert_eq!(a, hash::shapes(&fx.source, &t, true).unwrap());
    let with_cache = hash::shapes(&fx.source, &t, false).unwrap();
    assert_ne!(a.combined, with_cache.combined);
    assert!(with_cache.entries > a.entries);
    let c = hash::content(&fx.source, &t, true).unwrap();
    put(
        &fx.source.join("node_modules"),
        ".cache/junk/entry",
        "changed\n",
    );
    assert_eq!(
        hash::content(&fx.source, &t, true).unwrap(),
        c,
        "`.cache` is not hashed"
    );
    put(
        &fx.source.join("node_modules"),
        "a/index.js",
        "module.exports = 2;\n",
    );
    assert_ne!(hash::content(&fx.source, &t, true).unwrap(), c);
    assert_eq!(
        hash::shapes(&fx.source, &t, true).unwrap().combined,
        a.combined,
        "same size, same shape: only the content hash can tell"
    );
}

#[test]
fn a_refusal_before_the_capture_is_logged_with_its_code() {
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    let e = engine(&fx, &runner);
    let new = fx.wt("wt1");
    fs::remove_file(new.join("package-lock.json")).unwrap();
    assert_eq!(code_of(&e.run(&new, Some(&fx.source))), "no_pm");
    let lines = events::read_all(&fx.store().events_file());
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0]["outcome"], "refused");
    assert_eq!(lines[0]["reason"], "no_pm");
}
