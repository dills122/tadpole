//! ALPHA-E2E: the whole alpha flow with the REAL built binaries.
//!
//! `treepoold` (daemon), `treepool` (CLI) and the `git` shim are started as child
//! processes in a disposable directory with a private HOME and a private socket. The shim
//! reaches `PATH` only inside the child processes of this test. Nothing is installed,
//! registered, or written outside the temp directory; the daemon is killed on every exit
//! path (a drop guard), including a failed assertion.
//!
//! Flow, as an alpha tester would do it (see docs/alpha.md and scripts/alpha-smoke.sh):
//! enroll through the CLI, `git worktree add` through the shim (the clone path, proven by
//! the journal), compare with plain Git on an identical twin (the oracle), `status` and
//! `inventory`, pause (next create is plain Git), resume (clone path again), release
//! (deregister only; nothing deleted).
//!
//! Known gaps are asserted as they are today and named in the assertion message, so a fix
//! shows up as a failing test that says which line of docs/alpha.md to update.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde_json::Value;
use treepool_conformance::oracle::snapshot;

const REAL_GIT: &str = "/usr/bin/git";

// ---------------------------------------------------------------------------
// Binaries
// ---------------------------------------------------------------------------

/// Directory holding `treepool`, `treepoold` and `git` (the shim), built once.
///
/// `TREEPOOL_E2E_BIN_DIR` names a prebuilt directory. Otherwise the three packages are
/// built with the same profile as this test, into the same target directory, so a plain
/// `cargo test --workspace` needs no extra step. (The daemon has no integration tests of
/// its own, so cargo does not build its binary for them.)
fn bin_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        if let Some(dir) = std::env::var_os("TREEPOOL_E2E_BIN_DIR") {
            return PathBuf::from(dir);
        }
        // <target>/<profile>/deps/alpha_e2e-<hash>
        let exe = std::env::current_exe().expect("test exe path");
        let profile_dir = exe
            .parent()
            .and_then(Path::parent)
            .expect("profile directory")
            .to_path_buf();
        let release = profile_dir.file_name() == Some(OsStr::new("release"));
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let mut cmd = Command::new(cargo);
        cmd.current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["build", "--quiet"])
            .args([
                "-p",
                "treepool-cli",
                "-p",
                "treepool-daemon",
                "-p",
                "treepool-git-shim",
            ]);
        if release {
            cmd.arg("--release");
        }
        if let Some(target) = profile_dir.parent() {
            cmd.env("CARGO_TARGET_DIR", target);
        }
        let status = cmd.status().expect("run cargo build");
        assert!(status.success(), "cargo build of the three binaries failed");
        profile_dir
    })
}

fn binary(name: &str) -> PathBuf {
    let path = bin_dir().join(name);
    assert!(path.is_file(), "missing binary {}", path.display());
    path
}

// ---------------------------------------------------------------------------
// The disposable world
// ---------------------------------------------------------------------------

/// A short, canonical temp root (Unix socket paths are limited to about 104 bytes, and
/// `/var/folders/...` is too long), removed on drop.
struct Root {
    path: PathBuf,
}

impl Root {
    fn new(label: &str) -> Root {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let path = PathBuf::from(format!("/tmp/tpa-{label}-{}-{n}", std::process::id()));
        fs::create_dir(&path).expect("create temp root");
        let path = fs::canonicalize(&path).expect("canonical temp root");
        for d in ["home", "run", "shimbin"] {
            fs::create_dir(path.join(d)).unwrap();
        }
        Root { path }
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.path.join(rel)
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// The daemon child: killed and reaped on drop, whatever happened.
struct Daemon {
    child: Child,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct World {
    root: Root,
    repo: PathBuf,
    twin: PathBuf,
}

impl World {
    fn socket(&self) -> PathBuf {
        self.root.p("run/t.sock")
    }

    /// A command with a scrubbed environment, a private HOME and no global Git config.
    fn cmd(&self, program: impl AsRef<OsStr>, cwd: &Path) -> Command {
        let mut c = Command::new(program);
        c.current_dir(cwd)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.root.p("home"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_AUTHOR_NAME", "Alpha")
            .env("GIT_AUTHOR_EMAIL", "alpha@example.invalid")
            .env("GIT_COMMITTER_NAME", "Alpha")
            .env("GIT_COMMITTER_EMAIL", "alpha@example.invalid")
            .env("GIT_AUTHOR_DATE", "1767225600 +0000")
            .env("GIT_COMMITTER_DATE", "1767225600 +0000")
            .env("LC_ALL", "C")
            .env("TZ", "UTC")
            .env("TREEPOOL_SOCKET", self.socket())
            .stdin(Stdio::null());
        c
    }

    fn real_git(&self, cwd: &Path, args: &[&str]) -> Output {
        self.cmd(REAL_GIT, cwd).args(args).output().unwrap()
    }

    fn real_git_ok(&self, cwd: &Path, args: &[&str]) -> String {
        let out = self.real_git(cwd, args);
        assert!(out.status.success(), "git {args:?}: {}", text(&out.stderr));
        text(&out.stdout)
    }

    /// `git ...` as a shell would run it with the shim first on PATH. The PATH exists only
    /// in this child process.
    fn shim_git(&self, cwd: &Path, args: &[&str]) -> Output {
        let path = format!("{}:/usr/bin:/bin", self.root.p("shimbin").display());
        self.cmd("git", cwd)
            .env("PATH", path)
            .args(args)
            .output()
            .expect("run git through the shim")
    }

    /// The `treepool` CLI. Returns (exit code, stdout, stderr).
    fn tp(&self, args: &[&str]) -> (i32, String, String) {
        let out = self
            .cmd(binary("treepool"), &self.repo)
            .args(args)
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            text(&out.stdout),
            text(&out.stderr),
        )
    }

    fn tp_ok(&self, args: &[&str]) -> String {
        let (code, out, err) = self.tp(args);
        assert_eq!(
            code, 0,
            "treepool {args:?} failed\nstdout: {out}\nstderr: {err}"
        );
        out
    }

    fn start_daemon(&self) -> Daemon {
        let child = self
            .cmd(binary("treepoold"), &self.root.path)
            .arg("--socket")
            .arg(self.socket())
            .arg("--db")
            .arg(self.root.p("run/registry.db"))
            // The service re-checks every repository once a second here, so the test does
            // not wait for the 30 s default. Without the shim's spool this timer is what
            // finds a new worktree.
            .args(["--reconcile-secs", "1"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start treepoold");
        let daemon = Daemon { child };
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if self.tp(&["status"]).0 == 0 {
                return daemon;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("the service did not answer within 20 s");
    }

    fn journal(&self) -> String {
        fs::read_to_string(self.repo.join(".git/treepool/journal.log")).unwrap_or_default()
    }

    /// How many creations the clone backend finished in this repository.
    fn finished(&self) -> usize {
        self.journal().matches("\tfinish\tdone").count()
    }

    fn marker(&self) -> String {
        fs::read_to_string(self.repo.join(".git/treepool/enabled")).unwrap_or_default()
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Waits for `check` to hold, up to 10 s (the re-check after resume runs in the service).
fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if check() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("timed out waiting for: {what}");
}

/// A repository with a small tree and one large file, and an untouched plain-Git twin
/// with the same commits (a copy, so every object id is identical).
fn world(label: &str) -> World {
    let root = Root::new(label);
    let repo = root.p("repo");
    let twin = root.p("twin");
    let w = World {
        root,
        repo: repo.clone(),
        twin: twin.clone(),
    };
    fs::create_dir(&repo).unwrap();
    w.real_git_ok(&repo, &["init", "-q", "-b", "main"]);
    fs::write(repo.join("a.txt"), "alpha one\n").unwrap();
    fs::create_dir(repo.join("sub")).unwrap();
    fs::write(repo.join("sub/b.txt"), "alpha two\n").unwrap();
    fs::write(repo.join("sub/big.bin"), vec![b'x'; 400_000]).unwrap();
    fs::write(repo.join("run.sh"), "#!/bin/sh\necho hi\n").unwrap();
    fs::set_permissions(repo.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("a.txt", repo.join("link")).unwrap();
    w.real_git_ok(&repo, &["add", "."]);
    w.real_git_ok(&repo, &["commit", "-q", "-m", "alpha fixture"]);
    let cp = Command::new("cp")
        .arg("-R")
        .arg(&repo)
        .arg(&twin)
        .status()
        .unwrap();
    assert!(cp.success(), "copy the twin");

    // The shim, installed the way docs/alpha.md says: a copy named `git` next to a config
    // that pins the real Git. Only this test's child processes ever see it on PATH.
    fs::copy(binary("git"), w.root.p("shimbin/git")).unwrap();
    fs::write(
        w.root.p("shimbin/git-shim.conf"),
        format!("real_git = {REAL_GIT}\n"),
    )
    .unwrap();
    w
}

/// The oracle comparison: every field of the snapshot except physical allocation (which is
/// the thing Tadpole is meant to change) must be identical.
fn assert_same_as_plain_git(shim_made: &Path, plain_made: &Path, label: &str) {
    let a = snapshot(shim_made).expect("snapshot of the shim-made worktree");
    let b = snapshot(plain_made).expect("snapshot of the plain-Git worktree");
    let differing: Vec<_> = a
        .changed_fields(&b)
        .into_iter()
        .filter(|f| *f != "allocation")
        .collect();
    assert!(
        differing.is_empty(),
        "{label}: fields differ from plain Git: {differing:?}"
    );
    assert!(
        !a.bytes.is_empty() && a.status.is_empty(),
        "{label}: worktree should be non-empty and clean"
    );
}

fn inventory_paths(w: &World) -> Vec<String> {
    let json: Value = serde_json::from_str(&w.tp_ok(&["--json", "inventory"])).expect("json");
    json["worktrees"]
        .as_array()
        .expect("worktrees array")
        .iter()
        .map(|v| v["path"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The coverage state `inventory` shows for the worktree at `<root>/<dir>`, if listed.
fn inventory_coverage(w: &World, dir: &str) -> Option<String> {
    let json: Value = serde_json::from_str(&w.tp_ok(&["--json", "inventory"])).expect("json");
    let want = w.root.p(dir);
    json["worktrees"]
        .as_array()?
        .iter()
        .find(|v| v["path"].as_str().is_some_and(|p| Path::new(p) == want))
        .and_then(|v| v["coverage"]["state"].as_str().map(str::to_owned))
}

fn inventory_lists(w: &World, dir: &str) -> bool {
    let want = w.root.p(dir);
    inventory_paths(w).iter().any(|p| Path::new(p) == want)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn the_alpha_flow_works_with_the_real_binaries() {
    let w = world("flow");
    let _daemon = w.start_daemon();

    // Enroll: the repository is registered and the shim marker says enabled.
    let out = w.tp_ok(&["enroll", w.repo.to_str().unwrap()]);
    assert!(out.contains("Enrolled"), "{out}");
    assert_eq!(w.marker().trim_end(), "enabled");
    assert_eq!(w.finished(), 0);

    // S1/S2-style request through the shim: new branch from an explicit commit.
    let wt1 = w.root.p("wt1");
    let shim = w.shim_git(
        &w.repo,
        &["worktree", "add", "-b", "alpha-1", "../wt1", "HEAD"],
    );
    assert!(shim.status.success(), "{}", text(&shim.stderr));
    assert_eq!(
        w.finished(),
        1,
        "journal must show one finished clone creation:\n{}",
        w.journal()
    );

    // The same request through plain Git on the twin: same words, same exit status.
    let plain = w.real_git(
        &w.twin,
        &["worktree", "add", "-b", "alpha-1", "../twin-wt1", "HEAD"],
    );
    assert_eq!(shim.status.code(), plain.status.code());
    assert_eq!(text(&shim.stdout), text(&plain.stdout));
    assert_eq!(text(&shim.stderr), text(&plain.stderr));
    assert_same_as_plain_git(&wt1, &w.root.p("twin-wt1"), "wt1");
    // Detached, the other supported form, also at the oracle.
    let shim_d = w.shim_git(&w.repo, &["worktree", "add", "--detach", "../wt-d", "HEAD"]);
    assert!(shim_d.status.success(), "{}", text(&shim_d.stderr));
    assert_eq!(w.finished(), 2);
    let plain_d = w.real_git(
        &w.twin,
        &["worktree", "add", "--detach", "../twin-wt-d", "HEAD"],
    );
    assert_eq!(text(&shim_d.stderr), text(&plain_d.stderr));
    assert_same_as_plain_git(&w.root.p("wt-d"), &w.root.p("twin-wt-d"), "wt-d");

    // status and inventory answer, and show the repository.
    let status = w.tp_ok(&["status"]);
    assert!(status.contains("Repositories: 1"), "{status}");
    let inv = w.tp_ok(&["inventory"]);
    assert!(inv.contains("repo"), "{inv}");
    let (doctor_code, doctor_out, _) = w.tp(&["doctor"]);
    assert!(
        doctor_code == 0 || doctor_code == 5,
        "doctor must answer (0 or 5), got {doctor_code}: {doctor_out}"
    );
    assert!(inventory_lists(&w, "repo"), "the main checkout is listed");

    // The service finds worktrees the shim made after enrolling on its own (no pause and
    // resume), and reports the ones the clone backend made as managed.
    eventually("inventory lists the shim-made worktrees as managed", || {
        ["wt1", "wt-d"]
            .iter()
            .all(|d| inventory_coverage(&w, d).as_deref() == Some("managed"))
    });

    // Pause: the next create passes through to plain Git (no journal entry), and says so.
    let out = w.tp_ok(&["pause", w.repo.to_str().unwrap()]);
    assert!(out.contains("plain Git"), "{out}");
    assert_eq!(w.marker().trim_end(), "paused");
    let paused = w.shim_git(
        &w.repo,
        &["worktree", "add", "-b", "alpha-2", "../wt2", "HEAD"],
    );
    assert!(paused.status.success(), "{}", text(&paused.stderr));
    assert!(w.root.p("wt2").is_dir());
    assert_eq!(
        w.finished(),
        2,
        "a paused repository must not create through clones"
    );
    let plain2 = w.real_git(
        &w.twin,
        &["worktree", "add", "-b", "alpha-2", "../twin-wt2", "HEAD"],
    );
    assert_eq!(text(&paused.stderr), text(&plain2.stderr));
    assert_same_as_plain_git(&w.root.p("wt2"), &w.root.p("twin-wt2"), "wt2 (paused)");

    // Resume: the clone path is back, and the re-check lists what was created meanwhile.
    let out = w.tp_ok(&["resume", w.repo.to_str().unwrap()]);
    assert!(out.contains("Tadpole"), "{out}");
    assert_eq!(w.marker().trim_end(), "enabled");
    let resumed = w.shim_git(
        &w.repo,
        &["worktree", "add", "-b", "alpha-3", "../wt3", "HEAD"],
    );
    assert!(resumed.status.success(), "{}", text(&resumed.stderr));
    assert_eq!(w.finished(), 3, "resume must turn the clone path back on");
    eventually("inventory lists wt1 and wt2 after the re-check", || {
        inventory_lists(&w, "wt1") && inventory_lists(&w, "wt2")
    });
    // wt2 was made by plain Git while the repository was paused. Whether it reads
    // `unmanaged` (a pass saw it while paused) or `missed` (the first pass was after the
    // resume) depends on timing; what must hold is that it is never claimed as managed.
    eventually("wt2 has a settled coverage that is not managed", || {
        matches!(
            inventory_coverage(&w, "wt2").as_deref(),
            Some("unmanaged" | "missed")
        )
    });

    // Release: deregister only. Nothing is deleted; the shim is off again.
    let before = w.real_git_ok(&w.repo, &["worktree", "list", "--porcelain"]);
    let out = w.tp_ok(&["release", w.repo.to_str().unwrap()]);
    assert!(out.contains("Nothing was deleted"), "{out}");
    for d in ["wt1", "wt-d", "wt2", "wt3"] {
        assert!(w.root.p(d).is_dir(), "{d} must survive release");
    }
    assert_eq!(
        before,
        w.real_git_ok(&w.repo, &["worktree", "list", "--porcelain"]),
        "release must not change Git's view"
    );
    assert!(w.repo.join(".git/treepool/journal.log").is_file());
    assert_ne!(
        w.marker().trim_end(),
        "enabled",
        "release turns the clone path off"
    );
    let after = w.shim_git(&w.repo, &["worktree", "add", "--detach", "../wt4", "HEAD"]);
    assert!(after.status.success(), "{}", text(&after.stderr));
    assert_eq!(w.finished(), 3, "after release creation is plain Git");
    let (code, _, _) = w.tp(&["inventory"]);
    assert_eq!(code, 0, "inventory still works with no repositories");
    assert!(
        !inventory_lists(&w, "wt1"),
        "released repository is no longer listed"
    );
}

/// The shim is daemon-optional: with no service running, plain Git keeps working through
/// the shim, nothing is created through clones, and the CLI explains instead of failing.
#[test]
fn without_a_running_service_git_works_and_the_cli_explains() {
    let w = world("nodaemon");
    let (code, out, err) = w.tp(&["status"]);
    assert_eq!(code, 3, "stdout: {out} stderr: {err}");
    assert!(
        format!("{out}{err}").contains("plain Git"),
        "the message should say plain Git keeps working: {out}{err}"
    );
    let made = w.shim_git(&w.repo, &["worktree", "add", "-b", "x", "../wx", "HEAD"]);
    assert!(made.status.success(), "{}", text(&made.stderr));
    assert!(w.root.p("wx").is_dir());
    assert_eq!(w.finished(), 0);
    assert!(
        !w.repo.join(".git/treepool").exists(),
        "nothing of ours is written"
    );
}

/// The most common human forms have no commit-ish (`-b <name> <path>`, `--detach <path>`)
/// or no flag at all (`<path>`, a branch named after the path). Each is taken over by the
/// shim (a finished journal entry) and equals plain Git on the twin: words, exit status
/// and the worktree itself.
#[test]
fn the_forms_without_a_commit_are_created_by_clones_and_equal_plain_git() {
    let w = world("nocommit");
    let _daemon = w.start_daemon();
    w.tp_ok(&["enroll", w.repo.to_str().unwrap()]);
    let forms: [(&str, &[&str]); 3] = [
        ("wf-b", &["-b", "feat"]),
        ("wf-d", &["--detach"]),
        ("wf-auto", &[]),
    ];
    for (i, (name, flags)) in forms.iter().enumerate() {
        let shim_path = format!("../{name}");
        // Same last component, so an auto branch gets the same name on both sides.
        let twin_path = format!("../twin-wts/{name}");
        let mut shim_args = vec!["worktree", "add"];
        shim_args.extend_from_slice(flags);
        shim_args.push(&shim_path);
        let mut twin_args = vec!["worktree", "add"];
        twin_args.extend_from_slice(flags);
        twin_args.push(&twin_path);
        let shim = w.shim_git(&w.repo, &shim_args);
        let plain = w.real_git(&w.twin, &twin_args);
        assert_eq!(shim.status.code(), plain.status.code(), "{shim_args:?}");
        assert!(shim.status.success(), "{}", text(&shim.stderr));
        // Same words, apart from the branch names an auto branch takes from the path.
        let norm = |t: String| t.replace("twin-", "");
        assert_eq!(
            text(&shim.stdout),
            norm(text(&plain.stdout)),
            "{shim_args:?}"
        );
        assert_eq!(
            text(&shim.stderr),
            norm(text(&plain.stderr)),
            "{shim_args:?}"
        );
        assert_eq!(
            w.finished(),
            i + 1,
            "the clone path must have run for {shim_args:?}:\n{}",
            w.journal()
        );
        assert_same_as_plain_git(
            &w.root.p(name),
            &w.root.p(&format!("twin-wts/{name}")),
            name,
        );
    }
}

/// Daemon-optional (decision D2): once a repository is enrolled the marker says `enabled`,
/// and the shim keeps creating through clones with the service stopped. docs/alpha.md says
/// so; this pins it.
#[test]
fn the_shim_keeps_creating_through_clones_with_the_service_stopped() {
    let w = world("stopped");
    let daemon = w.start_daemon();
    w.tp_ok(&["enroll", w.repo.to_str().unwrap()]);
    drop(daemon); // kills and reaps the service
    assert_eq!(w.tp(&["status"]).0, 3, "the service is stopped");
    let made = w.shim_git(&w.repo, &["worktree", "add", "-b", "s", "../ws", "HEAD"]);
    assert!(made.status.success(), "{}", text(&made.stderr));
    assert_eq!(w.finished(), 1, "journal:\n{}", w.journal());
}
