//! Tier B, item T2a: the shim's dependency-sharing hook (`deps_hook`).
//!
//! The shim binary runs as a black box against twin repositories with the same commits: one
//! side has the `deps-share` marker (`auto`), the other does not. The package manager is a
//! stub (shell scripts first on `PATH`; nothing from npm or node itself runs), which logs
//! every call. The claim under test is the design's C5c: **stdout, stderr and exit status of
//! `git worktree add` are byte-equal with the hook on and off** over every refusal and every
//! fault, plus: the hook only runs after a successful clone-backend creation, the marker is
//! read exactly as the table says, and nothing from the repository is executed.
//!
//! Faults that a plain run cannot reach (a panic, a spent budget) use the test binary as the
//! shim (`child_probe`, selected by an environment variable, as `signals.rs` does) with
//! `deps_hook::set_test_options`. Everything is in disposable directories with a scrubbed
//! environment and a private `HOME`; no package manager is installed or run.

#[path = "../../test_child.rs"]
mod test_child;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tadpole_core::clone::idle::{Busy, Idle};
use tadpole_git_shim::deps_hook::{
    parse_deps_share, read_deps_share, safe_path, set_test_options, DepsShare, Options,
    MARKER_FILE, MARKER_MAX_LEN,
};
use tadpole_git_shim::handler::CloneHandler;
use tempfile::TempDir;

const REAL_GIT: &str = "/usr/bin/git";
const SHIM: &str = env!("CARGO_BIN_EXE_git");
const CHILD_ENV: &str = "TREEPOOL_T2A_CHILD";

// ---------------------------------------------------------------------------
// the marker table (design 6.2)
// ---------------------------------------------------------------------------

#[test]
fn the_marker_format_is_exact() {
    assert_eq!(MARKER_MAX_LEN, 16);
    let cases: &[(&[u8], DepsShare)] = &[
        (b"auto", DepsShare::Auto),
        (b"auto\n", DepsShare::Auto),
        (b"Auto", DepsShare::Off),
        (b"AUTO\n", DepsShare::Off),
        (b"auto\n\n", DepsShare::Off),
        (b"auto \n", DepsShare::Off),
        (b" auto", DepsShare::Off),
        (b"auto\r\n", DepsShare::Off),
        (b"auto\nauto\n", DepsShare::Off),
        (b"enabled\n", DepsShare::Off),
        (b"on", DepsShare::Off),
        (b"", DepsShare::Off),
        (b"\n", DepsShare::Off),
    ];
    for (bytes, want) in cases {
        assert_eq!(parse_deps_share(bytes), *want, "{bytes:?}");
    }
}

fn common_with(file: impl FnOnce(&Path)) -> TempDir {
    let tmp = TempDir::new().unwrap();
    fs::create_dir_all(tmp.path().join("tadpole")).unwrap();
    file(&tmp.path().join("tadpole").join(MARKER_FILE));
    tmp
}

#[test]
fn the_marker_is_read_only_from_a_plain_file_of_at_most_16_bytes() {
    // missing
    let missing = common_with(|_| {});
    assert_eq!(read_deps_share(missing.path()), DepsShare::Off);
    // no tadpole directory at all
    let bare = TempDir::new().unwrap();
    assert_eq!(read_deps_share(bare.path()), DepsShare::Off);
    // `auto`, `auto\n`
    for (bytes, want) in [
        (&b"auto"[..], DepsShare::Auto),
        (&b"auto\n"[..], DepsShare::Auto),
        (&b"Auto"[..], DepsShare::Off),
    ] {
        let c = common_with(|p| fs::write(p, bytes).unwrap());
        assert_eq!(read_deps_share(c.path()), want, "{bytes:?}");
    }
    // 16 bytes that are not `auto`, and 17 bytes that start with it
    let c = common_with(|p| fs::write(p, [b'a'; 16]).unwrap());
    assert_eq!(read_deps_share(c.path()), DepsShare::Off);
    let mut long = b"auto\n".to_vec();
    long.resize(17, b' ');
    assert_eq!(long.len(), 17);
    let c = common_with(|p| fs::write(p, &long).unwrap());
    assert_eq!(read_deps_share(c.path()), DepsShare::Off, "17 bytes");
    // a symlink to a file that says `auto`
    let c = common_with(|p| {
        let real = p.with_file_name("real");
        fs::write(&real, "auto\n").unwrap();
        symlink(&real, p).unwrap();
    });
    assert_eq!(read_deps_share(c.path()), DepsShare::Off, "symlink");
    // a directory
    let c = common_with(|p| fs::create_dir(p).unwrap());
    assert_eq!(read_deps_share(c.path()), DepsShare::Off, "directory");
    // an unreadable file
    let c = common_with(|p| {
        fs::write(p, "auto\n").unwrap();
        fs::set_permissions(p, fs::Permissions::from_mode(0o000)).unwrap();
    });
    if fs::File::open(c.path().join("tadpole").join(MARKER_FILE)).is_err() {
        assert_eq!(read_deps_share(c.path()), DepsShare::Off, "unreadable");
    }
    // the `tadpole` directory is a symlink
    let tmp = TempDir::new().unwrap();
    let real = tmp.path().join("elsewhere");
    fs::create_dir_all(&real).unwrap();
    fs::write(real.join(MARKER_FILE), "auto\n").unwrap();
    symlink(&real, tmp.path().join("tadpole")).unwrap();
    assert_eq!(read_deps_share(tmp.path()), DepsShare::Off, "dir symlink");
}

#[test]
fn the_hook_has_no_way_to_print_or_exit() {
    // C5c by construction: the module that runs after Git's own lines has no output macro and
    // no `exit` call outside its comments. (The behavioural tests below prove the bytes.)
    let src = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/deps_hook.rs")).unwrap();
    for (n, line) in src.lines().enumerate() {
        let code = line.split("//").next().unwrap();
        for banned in [
            "println!",
            "print!",
            "eprintln!",
            "eprint!",
            "dbg!",
            "process::exit",
            "std::io::stdout",
            "std::io::stderr",
            "io::stdout",
            "io::stderr",
            "abort(",
        ] {
            assert!(
                !code.contains(banned),
                "src/deps_hook.rs:{} uses {banned}",
                n + 1
            );
        }
    }
}

#[test]
fn a_path_entry_inside_the_repository_or_not_absolute_is_dropped() {
    let tmp = TempDir::new().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap();
    let repo = root.join("repo");
    let outside = root.join("outside");
    fs::create_dir_all(repo.join("node_modules/.bin")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    symlink(repo.join("node_modules/.bin"), root.join("sneaky")).unwrap();
    let joined = std::env::join_paths([
        repo.join("node_modules/.bin"),
        PathBuf::from("node_modules/.bin"),
        PathBuf::from("."),
        PathBuf::new(),
        root.join("sneaky"),
        root.join("missing"),
        outside.clone(),
        outside.clone(),
    ])
    .unwrap();
    let got = safe_path(Some(joined), std::slice::from_ref(&repo)).unwrap();
    assert_eq!(got, outside.to_str().unwrap());
    let only_bad = std::env::join_paths([repo.join("node_modules/.bin")]).unwrap();
    assert_eq!(safe_path(Some(only_bad), &[repo]), None);
    assert_eq!(safe_path(None, &[]), None);
}

// ---------------------------------------------------------------------------
// fixtures
// ---------------------------------------------------------------------------

const NPM_LOCK: &str = r#"{"name":"x","lockfileVersion":3,"packages":{"":{"name":"x"}}}"#;
const YARN_BERRY: &str = "__metadata:\n  version: 6\n";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lock {
    Npm,
    None,
    Two,
    Pnpm,
    Berry,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Install {
    Done,
    Missing,
    NoArtefact,
    DotEntry,
    AbsoluteLink,
    /// An installed package declares a `postinstall` script.
    Postinstall,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Npm {
    Normal,
    NotInstalled,
    BadVersion,
    /// `npm ls` fails inside a `wts/` directory (the clone), not in the source.
    CloneCheckFails,
}

#[derive(Clone, Copy)]
struct Spec {
    lock: Lock,
    gitignore: bool,
    install: Install,
    npm: Npm,
    node: bool,
    /// The main checkout's lockfile differs from the committed one.
    drift: bool,
}

const OK: Spec = Spec {
    lock: Lock::Npm,
    gitignore: true,
    install: Install::Done,
    npm: Npm::Normal,
    node: true,
    drift: false,
};

#[derive(Debug, PartialEq, Eq)]
struct Out {
    code: Option<i32>,
    signal: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn collect(out: std::process::Output) -> Out {
    Out {
        code: out.status.code(),
        signal: out.status.signal(),
        stdout: out.stdout,
        stderr: out.stderr,
    }
}

fn put(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

fn script(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\n{body}")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn base(program: &str, cwd: &Path, home: &Path, path: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.current_dir(cwd)
        .env_clear()
        .env("PATH", path)
        .env("HOME", home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        .env("GIT_AUTHOR_NAME", "Shim Test")
        .env("GIT_AUTHOR_EMAIL", "shim@example.invalid")
        .env("GIT_COMMITTER_NAME", "Shim Test")
        .env("GIT_COMMITTER_EMAIL", "shim@example.invalid")
        .env("GIT_AUTHOR_DATE", "1767225600 +0000")
        .env("GIT_COMMITTER_DATE", "1767225600 +0000")
        .env("LC_ALL", "C")
        .env("TZ", "UTC")
        .env("GIT_PROGRESS_DELAY", "3600")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

/// One repository with a finished install, a stub node and npm, and the shim's config.
struct Side {
    _tmp: TempDir,
    root: PathBuf,
    head: String,
}

impl Side {
    fn new(spec: Spec) -> Side {
        let tmp = tempfile::Builder::new().prefix("t2a-").tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let mut side = Side {
            _tmp: tmp,
            root,
            head: String::new(),
        };
        fs::create_dir_all(side.root.join("home")).unwrap();
        fs::create_dir_all(side.root.join("wts")).unwrap();
        fs::write(
            side.root.join("shim.conf"),
            format!("real_git = {REAL_GIT}\n"),
        )
        .unwrap();
        side.stubs(spec);
        side.repository(spec);
        side
    }

    fn repo(&self) -> PathBuf {
        self.root.join("repo")
    }
    fn common(&self) -> PathBuf {
        self.repo().join(".git")
    }
    fn stubs_dir(&self) -> PathBuf {
        self.root.join("stubs")
    }
    fn calls(&self) -> Option<String> {
        fs::read_to_string(self.stubs_dir().join("calls")).ok()
    }
    fn path_env(&self) -> String {
        format!("{}:/usr/bin:/bin", self.stubs_dir().display())
    }

    fn stubs(&self, spec: Spec) {
        let d = self.stubs_dir();
        fs::create_dir_all(&d).unwrap();
        let log = d.join("calls");
        if spec.node {
            script(
                &d.join("node"),
                &format!(
                    "echo \"node $* [$PWD]\" >> '{log}'\n\
                     if [ -f '{hang}' ]; then echo $$ > '{pid}'; exec /bin/sleep 300; fi\n\
                     echo v22.1.0\n",
                    log = log.display(),
                    hang = d.join("hang-node").display(),
                    pid = d.join("hang.pid").display(),
                ),
            );
        }
        let version = match spec.npm {
            Npm::BadVersion => "not a version",
            _ => "10.9.9",
        };
        let fails = if spec.npm == Npm::CloneCheckFails {
            "case \"$PWD\" in */wts/*) echo 'npm error missing: a@1.0.0' >&2; exit 1;; esac\n"
        } else {
            ""
        };
        if spec.npm != Npm::NotInstalled {
            script(
                &d.join("npm"),
                &format!(
                    "echo \"npm $* [$PWD]\" >> '{log}'\n\
                     case \"$1\" in\n\
                     --version) echo {version};;\n\
                     ls)\n\
                     if [ -f '{hang}' ]; then echo $$ > '{pid}'; exec /bin/sleep 300; fi\n\
                     {fails}echo 'x@1.0.0';;\n\
                     *) echo \"unexpected npm $*\" >&2; exit 9;;\n\
                     esac\n",
                    log = log.display(),
                    hang = d.join("hang").display(),
                    pid = d.join("hang.pid").display(),
                ),
            );
        }
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> Out {
        let out = base(REAL_GIT, cwd, &self.root.join("home"), "/usr/bin:/bin")
            .args(args)
            .output()
            .unwrap();
        collect(out)
    }

    fn repository(&mut self, spec: Spec) {
        let repo = self.repo();
        fs::create_dir_all(&repo).unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "commit.gpgsign", "false"],
            &["remote", "add", "origin", "/nonexistent/origin.git"],
        ] {
            assert_eq!(self.git(&repo, args).code, Some(0), "{args:?}");
        }
        put(&repo, "package.json", r#"{"name":"x","version":"1.0.0"}"#);
        put(&repo, "index.js", "module.exports = 1;\n");
        // Git writes a symlink itself: the clone backend's fill step must run `checkout-index`.
        symlink("index.js", repo.join("link")).unwrap();
        if spec.gitignore {
            put(&repo, ".gitignore", "node_modules/\n");
        }
        let lock = |name: &str, body: &str| put(&repo, name, body);
        match spec.lock {
            Lock::Npm => lock("package-lock.json", NPM_LOCK),
            Lock::None => {}
            Lock::Two => {
                lock("package-lock.json", NPM_LOCK);
                lock("yarn.lock", "# yarn lockfile v1\n\n\n");
            }
            Lock::Pnpm => lock("pnpm-lock.yaml", "lockfileVersion: '9.0'\n"),
            Lock::Berry => lock("yarn.lock", YARN_BERRY),
        }
        assert_eq!(self.git(&repo, &["add", "-A"]).code, Some(0));
        assert_eq!(
            self.git(&repo, &["commit", "-q", "-m", "first commit subject"])
                .code,
            Some(0)
        );
        let head = self.git(&repo, &["rev-parse", "HEAD"]);
        self.head = String::from_utf8(head.stdout).unwrap().trim().to_string();
        // A remote-tracking branch, so `-b <new> <path> origin/main` is a real form.
        let head = self.head.clone();
        assert_eq!(
            self.git(&repo, &["update-ref", "refs/remotes/origin/main", &head])
                .code,
            Some(0)
        );
        if spec.drift {
            put(&repo, "package-lock.json", &format!("{NPM_LOCK}\n"));
        }
        if spec.install != Install::Missing {
            self.install(spec);
        }
    }

    fn install(&self, spec: Spec) {
        let nm = self.repo().join("node_modules");
        if spec.install != Install::NoArtefact {
            put(&nm, ".package-lock.json", "{\"hidden\":true}\n");
        }
        put(&nm, "a/package.json", r#"{"name":"a","version":"1.0.0"}"#);
        put(&nm, "a/index.js", "module.exports = 1;\n");
        put(
            &nm,
            "@s/b/package.json",
            r#"{"name":"@s/b","version":"2.0.0"}"#,
        );
        fs::create_dir_all(nm.join(".bin")).unwrap();
        symlink("../a/index.js", nm.join(".bin/a")).unwrap();
        match spec.install {
            Install::DotEntry => put(&nm, ".a-X1y2Z3", "retired\n"),
            Install::AbsoluteLink => symlink("/usr/bin/env", nm.join("abs")).unwrap(),
            Install::Postinstall => put(
                &nm,
                "a/package.json",
                r#"{"name":"a","version":"1.0.0","scripts":{"postinstall":"echo hi"}}"#,
            ),
            _ => {}
        }
    }

    fn enable(&self) {
        let dir = self.common().join("tadpole");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("enabled"), "enabled\n").unwrap();
    }

    fn deps_share(&self, content: &str) {
        let dir = self.common().join("tadpole");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(MARKER_FILE), content).unwrap();
    }

    fn events(&self) -> Vec<serde_json::Value> {
        fs::read_to_string(self.common().join("tadpole/deps/events"))
            .map(|t| {
                t.lines()
                    .filter_map(|l| serde_json::from_str(l).ok())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn add_args(&self, form: Form, name: &str) -> Vec<String> {
        let wt = self.wt(name).to_str().unwrap().to_string();
        let n = name.to_string();
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mut args = v(&["worktree", "add"]);
        match form {
            Form::Origin => args.extend(v(&["-b", &n, &wt, "origin/main"])),
            Form::Detached => args.extend(v(&["--detach", &wt, "HEAD"])),
            Form::Auto => args.push(wt),
            Form::Unsupported => args.extend(v(&["--guess-remote", "--detach", &wt, "HEAD"])),
        }
        args
    }

    /// `git worktree add` through the shim binary, in the main checkout.
    fn add(&self, form: Form, name: &str) -> Out {
        let out = base(
            SHIM,
            &self.repo(),
            &self.root.join("home"),
            &self.path_env(),
        )
        .env("TADPOLE_GIT_SHIM_CONFIG", self.root.join("shim.conf"))
        .args(self.add_args(form, name))
        .output()
        .unwrap();
        self.norm(collect(out))
    }

    /// The creation as run by the test binary acting as the shim (`child_probe`), with the
    /// hook's test options named by `mode`: comma-separated `idle`, `busy`, `panic`, `budget`.
    fn child(&self, mode: &str, form: Form, name: &str) -> Command {
        let exe = std::env::current_exe().unwrap();
        let mut cmd = base(
            exe.to_str().unwrap(),
            &self.repo(),
            &self.root.join("home"),
            &self.path_env(),
        );
        cmd.args(["child_probe", "--exact", "--nocapture", "--test-threads=1"])
            .env(CHILD_ENV, mode)
            .env(
                "TREEPOOL_T2A_ARGS",
                self.add_args(form, name).join("\u{1f}"),
            )
            .env("TADPOLE_GIT_SHIM_CONFIG", self.root.join("shim.conf"));
        cmd
    }

    fn add_via(&self, mode: &str, form: Form, name: &str) -> Out {
        let out = self.child(mode, form, name).output().unwrap();
        self.norm(collect(out))
    }

    fn wt(&self, name: &str) -> PathBuf {
        self.root.join("wts").join(name)
    }

    /// `out` with this side's temporary root replaced, so twins' messages compare equal.
    fn norm(&self, mut out: Out) -> Out {
        let root = self.root.to_str().unwrap().as_bytes();
        let fix = |bytes: Vec<u8>| -> Vec<u8> {
            let mut r = Vec::with_capacity(bytes.len());
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i..].starts_with(root) {
                    r.extend_from_slice(b"<ROOT>");
                    i += root.len();
                } else {
                    r.push(bytes[i]);
                    i += 1;
                }
            }
            r
        };
        out.stdout = fix(out.stdout);
        out.stderr = fix(out.stderr);
        // A failure message names the operation id, which differs between runs.
        let text = String::from_utf8_lossy(&out.stderr).into_owned();
        if let Some(i) = text.find("(operation ") {
            if let Some(j) = text[i..].find(')') {
                out.stderr =
                    format!("{}(operation <ID>{}", &text[..i], &text[i + j..]).into_bytes();
            }
        }
        out
    }

    fn status(&self, name: &str) -> Out {
        self.git(
            &self.wt(name),
            &["status", "--porcelain=v2", "--untracked-files=all"],
        )
    }

    /// Every path under `dir` (files, directories, links) except under a `node_modules`.
    fn listing(&self, dir: &Path) -> BTreeMap<String, String> {
        fn walk(base: &Path, p: &Path, out: &mut BTreeMap<String, String>) {
            for e in fs::read_dir(p).unwrap().flatten() {
                let path = e.path();
                let rel = path
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                if rel.ends_with("node_modules") || rel.contains(".git/") || rel == ".git" {
                    continue;
                }
                let m = fs::symlink_metadata(&path).unwrap();
                let what = if m.file_type().is_symlink() {
                    format!("l {}", fs::read_link(&path).unwrap().display())
                } else if m.is_dir() {
                    "d".to_string()
                } else {
                    format!("f {} {:o}", m.len(), m.permissions().mode() & 0o7777)
                };
                out.insert(rel, what);
                if m.is_dir() {
                    walk(base, &path, out);
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(dir, dir, &mut out);
        out
    }

    fn home_listing(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(self.root.join("home"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    fn stage_is_clean(&self) {
        let stage = self.common().join("tadpole/deps/stage");
        let left: Vec<_> = fs::read_dir(&stage)
            .map(|r| r.flatten().map(|e| e.file_name()).collect())
            .unwrap_or_default();
        assert!(left.is_empty(), "stage directories left behind: {left:?}");
        let seeds = self.common().join("tadpole/deps/seeds");
        if let Ok(r) = fs::read_dir(&seeds) {
            for e in r.flatten() {
                assert!(
                    !e.file_name().to_string_lossy().ends_with(".partial"),
                    "a partial seed was left behind"
                );
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Form {
    /// `-b <new> <path> origin/main`: the form Orchestrator uses (SHIM-2).
    Origin,
    Detached,
    Auto,
    /// `--guess-remote`: a flag the shim leaves to plain Git.
    Unsupported,
}

/// The twin: `on` has the `deps-share` marker, `off` does not. Both are enabled.
struct Twin {
    on: Side,
    off: Side,
}

impl Twin {
    fn new(spec: Spec) -> Twin {
        let (on, off) = (Side::new(spec), Side::new(spec));
        assert_eq!(
            on.head, off.head,
            "twin repositories must have equal commits"
        );
        on.enable();
        off.enable();
        on.deps_share("auto\n");
        Twin { on, off }
    }

    /// Runs the same creation on both sides, in the child harness with `mode` (see
    /// `child_probe`), and asserts every byte Git shows is equal.
    fn add_equal_as(&self, mode: &str, form: Form, name: &str) -> Out {
        let off = self.off.add_via(mode, form, name);
        let on = self.on.add_via(mode, form, name);
        assert_eq!(on, off, "the hook changed what Git showed ({name})");
        assert_eq!(self.on.home_listing(), self.off.home_listing());
        on
    }

    /// [`Twin::add_equal_as`] with the idle answer fixed to "quiet": the host's process table
    /// is not something a test can control (on a machine where libproc refuses a process of
    /// the caller's own uid the real detector answers `Unknown`, which Tier B treats as busy).
    fn add_equal(&self, form: Form, name: &str) -> Out {
        self.add_equal_as("idle", form, name)
    }

    /// The real shim binary on both sides.
    fn add_equal_real(&self, form: Form, name: &str) -> Out {
        let off = self.off.add(form, name);
        let on = self.on.add(form, name);
        assert_eq!(on, off, "the hook changed what Git showed ({name})");
        assert_eq!(self.on.home_listing(), self.off.home_listing());
        on
    }
}

fn reasons(side: &Side) -> Vec<String> {
    side.events()
        .iter()
        .filter_map(|e| e["reason"].as_str().map(str::to_string))
        .collect()
}

// ---------------------------------------------------------------------------
// the success path and C1
// ---------------------------------------------------------------------------

#[test]
fn a_seed_is_cloned_into_the_new_worktree_and_git_shows_the_same_bytes() {
    for (form, name) in [
        (Form::Origin, "o"),
        (Form::Detached, "d"),
        (Form::Auto, "auto-branch"),
    ] {
        let twin = Twin::new(OK);
        let out = twin.add_equal(form, name);
        assert_eq!(
            out.code,
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        // The hook ran for the `on` side only, and did its job.
        let nm = twin.on.wt(name).join("node_modules");
        assert!(
            nm.join(".package-lock.json").is_file(),
            "{name}: no seed clone"
        );
        assert!(nm.join("a/index.js").is_file());
        assert!(!twin.off.wt(name).join("node_modules").exists());
        let last = twin.on.events().into_iter().last().expect("an event");
        assert_eq!(last["outcome"], "materialized", "{last}");
        assert_eq!(twin.on.calls().map(|c| c.contains("npm ls")), Some(true));
        assert!(
            twin.off.calls().is_none(),
            "the off side must never run a PM"
        );
        // C1a and C1b: `git status` and everything outside `node_modules` are equal.
        assert_eq!(twin.on.status(name), twin.off.status(name), "C1a");
        assert_eq!(
            twin.on.listing(&twin.on.wt(name)),
            twin.off.listing(&twin.off.wt(name)),
            "C1b"
        );
        twin.on.stage_is_clean();
    }
}

#[test]
fn a_second_worktree_uses_the_existing_seed_even_if_the_source_is_busy() {
    let twin = Twin::new(OK);
    twin.add_equal(Form::Detached, "one");
    // Make the source look busy now: a seed exists, so no source is needed.
    fs::write(twin.on.repo().join("node_modules/a/touched.js"), "x\n").unwrap();
    twin.add_equal(Form::Origin, "two");
    assert!(twin.on.wt("two").join("node_modules/a/index.js").is_file());
    assert!(!twin.on.wt("two").join("node_modules/a/touched.js").exists());
}

// ---------------------------------------------------------------------------
// every refusal: the worktree is plain creation's, Git's bytes are equal (C5a, C5c)
// ---------------------------------------------------------------------------

#[test]
fn every_refusal_leaves_plain_creation_and_changes_nothing_git_shows() {
    // (name, spec, the reason the event log must carry; None = no log at all)
    let rows: Vec<(&str, Spec, Option<&str>)> = vec![
        ("source busy", OK, Some("source_busy")),
        (
            "no lockfile",
            Spec {
                lock: Lock::None,
                ..OK
            },
            Some("no_pm"),
        ),
        (
            "two lockfiles",
            Spec {
                lock: Lock::Two,
                ..OK
            },
            Some("two_lockfiles"),
        ),
        (
            "pnpm",
            Spec {
                lock: Lock::Pnpm,
                ..OK
            },
            Some("pm_unsupported"),
        ),
        (
            "yarn berry",
            Spec {
                lock: Lock::Berry,
                ..OK
            },
            Some("pm_unsupported"),
        ),
        (
            "npm missing",
            Spec {
                npm: Npm::NotInstalled,
                ..OK
            },
            Some("pm_missing_on_path"),
        ),
        (
            "node missing",
            Spec { node: false, ..OK },
            Some("node_unknown"),
        ),
        (
            "npm version garbled",
            Spec {
                npm: Npm::BadVersion,
                ..OK
            },
            Some("pm_version_unknown"),
        ),
        (
            "install scripts",
            Spec {
                install: Install::Postinstall,
                ..OK
            },
            Some("scripts_needed"),
        ),
        (
            "target not ignored",
            Spec {
                gitignore: false,
                ..OK
            },
            Some("target_not_ignored"),
        ),
        (
            "no install",
            Spec {
                install: Install::Missing,
                ..OK
            },
            None,
        ),
        (
            "end artefact missing",
            Spec {
                install: Install::NoArtefact,
                ..OK
            },
            Some("end_artefact_missing"),
        ),
        (
            "unknown dot entry",
            Spec {
                install: Install::DotEntry,
                ..OK
            },
            Some("unknown_dot_entry"),
        ),
        (
            "absolute symlink",
            Spec {
                install: Install::AbsoluteLink,
                ..OK
            },
            Some("unsafe_symlink"),
        ),
        (
            "lockfile drift",
            Spec { drift: true, ..OK },
            Some("key_differs"),
        ),
        (
            "clone check differs",
            Spec {
                npm: Npm::CloneCheckFails,
                ..OK
            },
            Some("pm_check_failed"),
        ),
    ];
    for (label, spec, reason) in rows {
        let twin = Twin::new(spec);
        let mode = if label == "source busy" {
            "busy"
        } else {
            "idle"
        };
        let out = twin.add_equal_as(mode, Form::Origin, "n");
        assert_eq!(
            out.code,
            Some(0),
            "{label}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            !twin.on.wt("n").join("node_modules").exists(),
            "{label}: a refusal must leave no node_modules"
        );
        match reason {
            Some(r) => assert!(
                reasons(&twin.on).iter().any(|x| x == r),
                "{label}: wanted {r} in {:?}",
                twin.on.events()
            ),
            None => assert!(
                !twin.on.common().join("tadpole/deps").exists(),
                "{label}: nothing should be created without an install"
            ),
        }
        assert_eq!(twin.on.status("n"), twin.off.status("n"), "{label}: C1a");
        assert_eq!(
            twin.on.listing(&twin.on.wt("n")),
            twin.off.listing(&twin.off.wt("n")),
            "{label}: C1b"
        );
        // The source is untouched too.
        assert_eq!(
            twin.on.listing(&twin.on.repo()),
            twin.off.listing(&twin.off.repo()),
            "{label}: the main checkout"
        );
        twin.on.stage_is_clean();
    }
}

// ---------------------------------------------------------------------------
// the hook never runs unless the clone backend created the worktree
// ---------------------------------------------------------------------------

/// The `on` side must have run no package manager and created nothing of the store.
fn never_ran(side: &Side, label: &str) {
    assert!(
        side.calls().is_none(),
        "{label}: a package manager was started"
    );
    assert!(
        !side.common().join("tadpole/deps").exists(),
        "{label}: the deps directory was created"
    );
}

#[test]
fn the_hook_never_runs_for_passthrough_delegate_declined_or_failed() {
    // Passthrough: not enrolled (no `enabled` marker), and paused.
    for (label, enabled) in [("not enrolled", None), ("paused", Some("paused\n"))] {
        let (on, off) = (Side::new(OK), Side::new(OK));
        on.deps_share("auto\n");
        if let Some(text) = enabled {
            for s in [&on, &off] {
                let dir = s.common().join("tadpole");
                fs::create_dir_all(&dir).unwrap();
                fs::write(dir.join("enabled"), text).unwrap();
            }
            on.deps_share("auto\n");
        }
        let (a, b) = (off.add(Form::Origin, "n"), on.add(Form::Origin, "n"));
        assert_eq!(a, b, "{label}");
        assert_eq!(b.code, Some(0), "{label}");
        never_ran(&on, label);
        assert!(!on.wt("n").join("node_modules").exists(), "{label}");
    }

    // Passthrough: a form the parser leaves to Git.
    let twin = Twin::new(OK);
    let out = twin.add_equal_real(Form::Unsupported, "locked");
    assert_eq!(out.code, Some(0));
    never_ran(&twin.on, "unsupported form");

    // Delegate: a config-defined hook, which the shim cannot tell from Git's
    // own and so leaves to Git.
    let twin = Twin::new(OK);
    for s in [&twin.on, &twin.off] {
        let repo = s.repo();
        assert_eq!(
            s.git(&repo, &["config", "hook.mine.event", "post-checkout"])
                .code,
            Some(0)
        );
    }
    let out = twin.add_equal_real(Form::Origin, "n");
    assert_eq!(out.code, Some(0));
    never_ran(&twin.on, "delegate");

    // Declined after the shim looked: the path already exists, Git says so.
    let twin = Twin::new(OK);
    for s in [&twin.on, &twin.off] {
        put(&s.wt("taken"), "file.txt", "in the way\n");
    }
    let out = twin.add_equal_real(Form::Origin, "taken");
    assert_eq!(
        out.code,
        Some(128),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    never_ran(&twin.on, "declined");

    // Failed: Git fails after the work began; the shim reports it and exits 128.
    let twin = Twin::new(OK);
    for s in [&twin.on, &twin.off] {
        let w = s.root.join("w");
        fs::create_dir_all(&w).unwrap();
        let path = w.join("git.sh");
        script(
            &path,
            &format!(
                "case \"$*\" in *checkout-index*) echo 'fatal: injected failure' >&2; exit 1;; esac\nexec {REAL_GIT} \"$@\"\n"
            ),
        );
        fs::write(
            s.root.join("shim.conf"),
            format!("real_git = {}\n", path.display()),
        )
        .unwrap();
    }
    let out = twin.add_equal_real(Form::Origin, "n");
    assert_eq!(
        out.code,
        Some(128),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    never_ran(&twin.on, "failed");
}

#[test]
fn without_the_marker_or_with_a_wrong_one_nothing_runs() {
    for (label, content) in [
        ("missing", None),
        ("Auto", Some("Auto\n")),
        ("two newlines", Some("auto\n\n")),
        ("on", Some("on\n")),
    ] {
        let (a, b) = (Side::new(OK), Side::new(OK));
        a.enable();
        b.enable();
        if let Some(c) = content {
            b.deps_share(c);
        }
        let (x, y) = (a.add(Form::Origin, "n"), b.add(Form::Origin, "n"));
        assert_eq!(x, y, "{label}");
        never_ran(&b, label);
        assert!(!b.wt("n").join("node_modules").exists(), "{label}");
    }
}

// ---------------------------------------------------------------------------
// SIGINT during the hook, a panic, a spent budget
// ---------------------------------------------------------------------------

fn pid_alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

fn wait_for(what: &str, limit: Duration, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting for {what}");
}

#[test]
fn sigint_during_the_hook_stops_the_package_manager_and_changes_nothing_git_shows() {
    let twin = Twin::new(OK);
    // `npm ls` in the source hangs, which is inside the hook, after Git's lines are printed.
    fs::write(twin.on.stubs_dir().join("hang"), "").unwrap();
    let off = twin.off.add_via("idle", Form::Origin, "n");

    let wt = twin.on.wt("n");
    let mut child = test_child::TestChild::spawn(&mut twin.on.child("idle", Form::Origin, "n"));
    let pid_file = twin.on.stubs_dir().join("hang.pid");
    wait_for("the stub npm to hang", Duration::from_secs(60), || {
        fs::read_to_string(&pid_file).is_ok_and(|t| !t.trim().is_empty())
    });
    let npm_pid: i32 = fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(pid_alive(npm_pid));
    // SAFETY: a signal to the child this test started.
    unsafe { libc::kill(child.id() as i32, libc::SIGINT) };
    let started = Instant::now();
    // Transfer ownership only when wait_with_output takes over reaping.
    let child = child.0.take().unwrap();
    let on = twin.on.norm(collect(child.wait_with_output().unwrap()));
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "the shim did not stop"
    );

    assert_eq!(
        on.signal,
        Some(libc::SIGINT),
        "the shim ends by the signal: {on:?}"
    );
    assert_eq!(on.stdout, off.stdout, "stdout");
    assert_eq!(on.stderr, off.stderr, "stderr");
    wait_for("the package manager to die", Duration::from_secs(5), || {
        !pid_alive(npm_pid)
    });
    // The worktree is the finished one plain creation makes; no tree was published.
    assert!(wt.join("index.js").is_file());
    assert!(!wt.join("node_modules").exists());
    assert_eq!(twin.on.status("n"), twin.off.status("n"));
    twin.on.stage_is_clean();
}

/// Not a test unless the parent sets `CHILD_ENV`: then it is the shim process, with the hook's
/// test options named by the variable (comma-separated `idle`, `busy`, `panic`, `budget`).
#[test]
fn child_probe() {
    let Some(mode) = std::env::var_os(CHILD_ENV) else {
        return;
    };
    let mut opts = Options::default();
    for token in mode.to_string_lossy().split(',') {
        match token {
            "idle" => opts.idle = Some(Idle::Yes),
            "busy" => opts.idle = Some(Idle::No(Busy::RecentChange)),
            "panic" => opts.panic_at = Some("run:key"),
            // Long enough that the stub `node` is already running when it is spent, short enough
            // to keep the test quick.
            "budget" => opts.budget = Duration::from_millis(2000),
            other => panic!("unknown mode {other}"),
        }
    }
    set_test_options(Some(opts));
    let args: Vec<std::ffi::OsString> = std::env::var("TREEPOOL_T2A_ARGS")
        .unwrap()
        .split('\u{1f}')
        .map(Into::into)
        .collect();
    let code = tadpole_git_shim::entry::run_args(args, &CloneHandler);
    std::process::exit(if code == std::process::ExitCode::SUCCESS {
        0
    } else {
        1
    });
}

#[test]
fn a_panic_in_the_hook_is_caught_silently() {
    let twin = Twin::new(OK);
    let off = twin.off.add_via("idle", Form::Origin, "n");
    let on = twin.on.add_via("idle,panic", Form::Origin, "n");
    assert_eq!(
        off.code,
        Some(0),
        "{}",
        String::from_utf8_lossy(&off.stderr)
    );
    assert_eq!(on, off, "a panic changed Git's bytes or status");
    assert!(
        !String::from_utf8_lossy(&on.stderr).contains("panicked"),
        "the panic message must not reach stderr"
    );
    assert!(twin.on.wt("n").join("index.js").is_file());
    assert!(!twin.on.wt("n").join("node_modules").exists());
    assert!(
        twin.on
            .events()
            .iter()
            .any(|e| e["note"] == "hook panicked"),
        "{:?}",
        twin.on.events()
    );
}

#[test]
fn a_spent_budget_stops_the_hook_and_changes_nothing_git_shows() {
    let twin = Twin::new(OK);
    fs::write(twin.on.stubs_dir().join("hang-node"), "").unwrap();
    let off = twin.off.add_via("idle", Form::Origin, "n");
    let started = Instant::now();
    let on = twin.on.add_via("idle,budget", Form::Origin, "n");
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "the budget did not stop the run"
    );
    assert_eq!(on, off, "a spent budget changed Git's bytes or status");
    // The stub node did start (so the budget, not a refusal, stopped it) and is gone.
    let pid: i32 = fs::read_to_string(twin.on.stubs_dir().join("hang.pid"))
        .expect("the stub node must have started")
        .trim()
        .parse()
        .unwrap();
    wait_for("the package manager to die", Duration::from_secs(5), || {
        !pid_alive(pid)
    });
    assert!(!twin.on.wt("n").join("node_modules").exists());
    twin.on.stage_is_clean();
}

#[test]
fn the_child_harness_without_the_marker_is_the_plain_shim() {
    // The comparison baseline of the tests above is itself plain: no marker, no PM call.
    let side = Side::new(OK);
    side.enable();
    let out = side.add_via("idle", Form::Origin, "n");
    assert_eq!(
        out.code,
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    never_ran(&side, "baseline");
}
