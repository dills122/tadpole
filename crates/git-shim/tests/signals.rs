//! Signals and process cleanup in the shim (backlog item E22).
//!
//! The create path is not wired into the shipped shim, so these tests drive the
//! shim's own entry point with a handler that runs the clone backend, exactly
//! as the wired shim will: the shim installs its signal handlers, hands the
//! handler a cancel token, and the backend stops its Git children when the
//! token is set.
//!
//! The test binary runs itself as the "shim" (`child_probe`, selected by an
//! environment variable) so a real process can be signalled. Git is a wrapper
//! script that records every call and can stall one call forever, so a signal
//! can be sent while any chosen Git child is running. Everything happens in
//! disposable temp directories with a scrubbed environment.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tadpole_core::backend::{JournalReader, StorageBackend};
use tadpole_core::clone::backend::{
    CloneBackend, CreateOptions, CreateOutcome, FileJournal, PathRepoResolver,
};
use tadpole_core::clone::recovery::{unfinished_creations, Action, Reason};
use tadpole_core::git::Git;
use tadpole_core::types::{
    BackendError, CommitId, Coverage, CreateRequest, JournalState, PendingReason, RepoId, Target,
    ViewHandle,
};
use tadpole_git_shim::dispatch::{AddHandler, Context, Dispatch};
use tadpole_git_shim::parse::{AddTarget, WorktreeAdd};
use tadpole_git_shim::signals::CancelToken;
use tempfile::TempDir;

const REAL_GIT: &str = "/usr/bin/git";
const SHIM: &str = env!("CARGO_BIN_EXE_git");
const CHILD_ENV: &str = "TREEPOOL_E22_CHILD";

// ---------------------------------------------------------------------------
// The child: a process that behaves like the wired shim
// ---------------------------------------------------------------------------

fn env_path(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("{name} not set")))
}

/// Builds the backend the shim would build: pinned Git is the wrapper script,
/// and every Git it runs stops when `cancel` is set.
fn backend_for(home: &Path, wrapper: &Path, cancel: Option<CancelToken>) -> CloneBackend {
    let mut git = Git::new().scrubbed(home).program(wrapper);
    if let Some(token) = cancel {
        git = git.with_cancel(token);
    }
    CloneBackend::new(Arc::new(PathRepoResolver::with_git(git.clone()))).with_git(git)
}

struct ProbeHandler {
    home: PathBuf,
    wrapper: PathBuf,
    repo: RepoId,
    outcome: PathBuf,
}

impl AddHandler for ProbeHandler {
    fn worktree_add(&self, ctx: &Context, add: &WorktreeAdd) -> Dispatch {
        let target = match &add.target {
            AddTarget::Detached {
                commit: Some(commit),
            } => Target::Detached(CommitId::new(commit.to_string_lossy())),
            AddTarget::NewBranch {
                name,
                commit: Some(commit),
            } => Target::NewBranch {
                name: name.to_string_lossy().into_owned(),
                at: CommitId::new(commit.to_string_lossy()),
            },
            _ => return Dispatch::Passthrough,
        };
        let req = CreateRequest {
            repo: self.repo.clone(),
            worktree_path: ctx.globals.base_dir(&ctx.cwd).join(&add.path),
            target,
        };
        let opts = CreateOptions {
            cancel: Some(ctx.cancel.clone()),
            ..CreateOptions::default()
        };
        let backend = backend_for(&self.home, &self.wrapper, Some(ctx.cancel.clone()));
        let (text, code) = match backend.create(&req, &opts) {
            Ok(CreateOutcome::Created(_)) => ("created", 0),
            Ok(CreateOutcome::Delegate(_)) => ("delegated", 1),
            Err(BackendError::NeedsRecovery { .. }) => ("needs-recovery", 75),
            Err(_) => ("error", 1),
        };
        fs::write(&self.outcome, text).unwrap();
        Dispatch::Handled(code)
    }
}

/// Not a test unless the parent sets `CHILD_ENV`: then it is the shim process.
#[test]
fn child_probe() {
    if std::env::var_os(CHILD_ENV).is_none() {
        return;
    }
    let work = env_path("TREEPOOL_E22_WORK");
    let repo = env_path("TREEPOOL_E22_REPO");
    let handler = ProbeHandler {
        home: work.join("home"),
        wrapper: work.join("wrapper.sh"),
        repo: RepoId::new(repo.to_string_lossy()),
        outcome: work.join("outcome"),
    };
    // `-b <branch>` when the parent names one (#629), `--detach` otherwise.
    let target: Vec<OsString> = match std::env::var_os("TREEPOOL_E22_BRANCH") {
        Some(b) => vec![OsString::from("-b"), b],
        None => vec![OsString::from("--detach")],
    };
    let args: Vec<OsString> = ["worktree", "add"]
        .into_iter()
        .map(OsString::from)
        .chain(target)
        .chain([
            std::env::var_os("TREEPOOL_E22_PATH").unwrap(),
            std::env::var_os("TREEPOOL_E22_COMMIT").unwrap(),
        ])
        .collect();
    let code = tadpole_git_shim::entry::run_args(args, &handler);
    // Only reached when no signal arrived: a signalled shim dies by the signal.
    std::process::exit(if code == std::process::ExitCode::SUCCESS {
        0
    } else {
        1
    });
}

// ---------------------------------------------------------------------------
// The parent: fixture, wrapper Git, kill and inspect
// ---------------------------------------------------------------------------

fn raw(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let out = Command::new(REAL_GIT)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .env("LC_ALL", "C")
        .args(args)
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim_end().to_string()
}

fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

/// One repository plus the scripts and records of one run.
struct Fx {
    _tmp: TempDir,
    work: PathBuf,
    home: PathBuf,
    main: PathBuf,
    wt: PathBuf,
    commit: String,
}

impl Fx {
    fn new(stall_at: Option<u32>) -> Self {
        Self::stalling(stall_at, "")
    }

    /// As [`Fx::new`], and the stalled call first runs `before` (shell, with
    /// `$d` the work directory): the state a Git that is still running has
    /// left so far.
    fn stalling(stall_at: Option<u32>, before: &str) -> Self {
        Self::build(stall_at, before, 0)
    }

    /// As [`Fx::new`] with `extra` more small committed files, so a creation
    /// takes long enough to be interrupted part way (#629).
    fn sized(extra: usize) -> Self {
        Self::build(None, "", extra)
    }

    fn build(stall_at: Option<u32>, before: &str, extra: usize) -> Self {
        let tmp = tempfile::Builder::new()
            .prefix("tadpole-e22-")
            .tempdir()
            .unwrap();
        let work = tmp.path().canonicalize().unwrap();
        let home = work.join("home");
        let main = work.join("main");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&main).unwrap();
        raw(&home, &main, &["init", "-q", "-b", "main"]);
        for (rel, bytes) in [
            ("README", b"readme\n".to_vec()),
            ("sp ace/f g.txt", b"spaced\n".to_vec()),
            ("src/a.txt", noise(1, 70_000)),
            ("src/b.txt", noise(2, 5_000)),
            ("bin/run.sh", b"#!/bin/sh\necho hi\n".to_vec()),
        ] {
            let p = main.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, bytes).unwrap();
        }
        // A symlink is never cloned: Git writes it, so the fill step must run
        // `checkout-index`.
        std::os::unix::fs::symlink("README", main.join("link")).unwrap();
        for i in 0..extra {
            let p = main.join(format!("many/d{:02}/f{i}.txt", i % 64));
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, format!("file {i}\n")).unwrap();
        }
        raw(&home, &main, &["add", "-A"]);
        raw(&home, &main, &["commit", "-q", "-m", "first"]);
        let commit = raw(&home, &main, &["rev-parse", "HEAD"]);
        fs::write(work.join("shim.conf"), format!("real_git = {REAL_GIT}\n")).unwrap();
        let stall = stall_at.map_or_else(|| "0".to_string(), |n| n.to_string());
        let script = format!(
            r#"#!/bin/sh
d='{work}'
n=$(( $(cat "$d/count" 2>/dev/null || echo 0) + 1 ))
echo $n > "$d/count"
echo "$n $$ $*" >> "$d/calls"
if [ "$n" = "{stall}" ]; then
    {before}
    echo $$ > "$d/stalled.tmp" && mv "$d/stalled.tmp" "$d/stalled"
    exec /bin/sleep 300
fi
exec {REAL_GIT} "$@"
"#,
            work = work.display()
        );
        let wrapper = work.join("wrapper.sh");
        fs::write(&wrapper, script).unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
        let wt = work.join("wts").join("new");
        fs::create_dir_all(wt.parent().unwrap()).unwrap();
        Self {
            _tmp: tmp,
            work,
            home,
            main,
            wt,
            commit,
        }
    }

    fn backend(&self) -> CloneBackend {
        // Inspection and retries use plain Git, not the stalling wrapper.
        backend_for(&self.home, Path::new(REAL_GIT), None)
    }

    fn repo_id(&self) -> RepoId {
        RepoId::new(self.main.to_string_lossy())
    }

    fn request(&self) -> CreateRequest {
        CreateRequest {
            repo: self.repo_id(),
            worktree_path: self.wt.clone(),
            target: Target::Detached(CommitId::new(&self.commit)),
        }
    }

    fn journal(&self) -> FileJournal {
        FileJournal::at(self.main.join(".git/tadpole/journal.log"))
    }

    fn spawn_shim(&self) -> Probe {
        self.spawn_shim_at(&self.wt, None, false)
    }

    /// The shim creating `wt` (on a new `branch` when given). `own_group`
    /// starts it as the leader of its own process group, as a shell starts a
    /// foreground job, so a test can signal the group as a terminal's Ctrl-C does.
    fn spawn_shim_at(&self, wt: &Path, branch: Option<&str>, own_group: bool) -> Probe {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "child_probe", "--nocapture", "--test-threads=1"])
            .current_dir(&self.main)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.home)
            .env(CHILD_ENV, "1")
            .env("TREEPOOL_E22_WORK", &self.work)
            .env("TREEPOOL_E22_REPO", &self.main)
            .env("TREEPOOL_E22_PATH", wt)
            .env("TREEPOOL_E22_COMMIT", &self.commit)
            .env(
                tadpole_git_shim::config::CONFIG_ENV,
                self.work.join("shim.conf"),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(b) = branch {
            cmd.env("TREEPOOL_E22_BRANCH", b);
        }
        if own_group {
            std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        }
        Probe(cmd.spawn().unwrap())
    }

    /// Every pid the wrapper recorded, in call order, with its arguments.
    fn calls(&self) -> Vec<(i32, String)> {
        fs::read_to_string(self.work.join("calls"))
            .unwrap_or_default()
            .lines()
            .map(|l| {
                let mut p = l.splitn(3, ' ');
                p.next();
                let pid = p.next().unwrap().parse().unwrap();
                (pid, p.next().unwrap_or("").to_string())
            })
            .collect()
    }

    fn outcome(&self) -> Option<String> {
        fs::read_to_string(self.work.join("outcome")).ok()
    }

    /// The last journaled state of `step` for the one operation, if any.
    fn finished(&self) -> bool {
        self.journal()
            .entries()
            .unwrap_or_default()
            .iter()
            .any(|e| e.step == "finish" && e.state == JournalState::Done)
    }
}

/// The shim process. Killed on drop so a failed assertion leaves nothing behind.
struct Probe(Child);

impl std::ops::Deref for Probe {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.0
    }
}

impl std::ops::DerefMut for Probe {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        // Only matters after a failure: a stalled stand-in must not outlive it.
        for (pid, _) in self.calls() {
            if alive(pid) {
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
        }
    }
}

fn alive(pid: i32) -> bool {
    // Signal 0 only checks existence; a zombie counts as alive.
    unsafe { libc::kill(pid, 0) == 0 }
}

fn wait_until(what: &str, limit: Duration, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + limit;
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_exit(child: &mut Child, limit: Duration) -> ExitStatus {
    let end = Instant::now() + limit;
    loop {
        if let Some(st) = child.try_wait().unwrap() {
            return st;
        }
        assert!(
            Instant::now() < end,
            "the shim did not exit within {limit:?} of the signal"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// What a killed shim left behind, as [`assert_recoverable`] found it.
#[derive(Debug, PartialEq, Eq)]
enum Left {
    /// The creation completed before the signal landed.
    Finished,
    /// Nothing at the path and nothing registered.
    Nothing,
    /// Plain Git's own leftover: an empty directory Git does not list.
    EmptyUnregistered,
    /// Registered and unfinished.
    Pending,
}

/// What must hold after a shim was killed, whatever step it was in.
fn assert_recoverable(fx: &Fx, label: &str) -> Left {
    // No Git child of the dead shim is left running.
    for (pid, args) in fx.calls() {
        wait_until(
            &format!("{label}: git child {pid} ({args}) to be gone"),
            Duration::from_secs(5),
            || !alive(pid),
        );
    }
    let b = fx.backend();
    let registered = Git::new()
        .scrubbed(&fx.home)
        .worktree_list(&fx.main)
        .unwrap()
        .iter()
        .any(|w| w.path == fx.wt);
    let view = ViewHandle {
        backend: b.id(),
        repo: fx.repo_id(),
        path: fx.wt.clone(),
    };
    if fx.finished() {
        // The creation completed before the signal landed.
        assert!(registered, "{label}");
        assert_eq!(
            b.inspect(&view).unwrap().coverage,
            Coverage::Managed,
            "{label}"
        );
        return Left::Finished;
    }
    if !registered {
        if fx.wt.exists() {
            assert_unregistered_leftover(fx, &b, label);
            return Left::EmptyUnregistered;
        }
        // Nothing was created yet: the retry is a clean first attempt.
        let again = b.create(&fx.request(), &CreateOptions::default()).unwrap();
        assert!(matches!(again, CreateOutcome::Created(_)), "{label}");
        return Left::Nothing;
    }
    // Registered and unfinished: visible as Pending, never as finished, and a
    // retry never re-runs `add` over it.
    assert_eq!(
        b.inspect(&view).unwrap().coverage,
        Coverage::Pending {
            reason: PendingReason::OperationInProgress
        },
        "{label}: an unfinished creation must report Pending"
    );
    assert!(
        matches!(
            b.create(&fx.request(), &CreateOptions::default()),
            Err(BackendError::PathExists { .. })
        ),
        "{label}: a retry must see PathExists"
    );
    Left::Pending
}

/// A directory at the path that Git does not list, after a kill in `register`.
///
/// Plain Git leaves this itself: `git worktree add` creates the new directory
/// before it records it for its signal cleanup (Git 2.50.1,
/// `builtin/worktree.c` lines 500 to 504), so a SIGTERM in between removes at
/// most Git's admin directory and leaves the new one, empty. It must never pass
/// for "nothing was created": only an empty directory is Git's; it stays an
/// unfinished creation; nothing is built over it; recovery reports it and
/// touches nothing. Once a person removes it, recovery rolls the creation back
/// and the retry is a clean first attempt.
fn assert_unregistered_leftover(fx: &Fx, b: &CloneBackend, label: &str) {
    let inside: Vec<_> = fs::read_dir(&fx.wt)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(
        inside.is_empty(),
        "{label}: an unregistered path holds {inside:?}"
    );
    let common = fx.main.join(".git");
    let open = unfinished_creations(&common);
    assert!(
        open.iter().any(|u| u.worktree == fx.wt),
        "{label}: the leftover must stay an unfinished creation: {open:?}"
    );
    assert!(
        matches!(
            b.create(&fx.request(), &CreateOptions::default()),
            Err(BackendError::PathExists { .. })
        ),
        "{label}: a retry must not build over the leftover"
    );
    let first = b.recover_repo(&fx.repo_id()).unwrap();
    assert!(
        first
            .handled
            .iter()
            .any(|h| h.action == Action::Reported(Reason::Unregistered)),
        "{label}: recovery must report the leftover: {first:?}"
    );
    assert!(
        fx.wt.is_dir(),
        "{label}: recovery removed a directory Git does not list"
    );
    // A person removes it: now nothing is there, and the creation rolls back.
    fs::remove_dir(&fx.wt).unwrap();
    let second = b.recover_repo(&fx.repo_id()).unwrap();
    assert!(
        second
            .handled
            .iter()
            .any(|h| h.action == Action::RolledBack),
        "{label}: {second:?}"
    );
    assert!(unfinished_creations(&common).is_empty(), "{label}");
    let again = b.create(&fx.request(), &CreateOptions::default()).unwrap();
    assert!(matches!(again, CreateOutcome::Created(_)), "{label}");
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// Runs the unstalled create once to learn how many Git children it starts.
fn baseline_calls() -> Vec<String> {
    let fx = Fx::new(None);
    let mut child = fx.spawn_shim();
    let st = wait_exit(&mut child, Duration::from_secs(60));
    assert_eq!(st.code(), Some(0), "baseline create failed: {st:?}");
    assert_eq!(fx.outcome().as_deref(), Some("created"));
    let calls = fx.calls().into_iter().map(|(_, a)| a).collect::<Vec<_>>();
    assert!(
        calls.iter().any(|a| a.contains("checkout-index")),
        "the fill step must run checkout-index: {calls:?}"
    );
    calls
}

fn kill_at_call(n: u32, signal: libc::c_int) {
    kill_stalled(&Fx::new(Some(n)), n, signal);
}

/// Signals the shim while Git call `n` of `fx` is stalled, then checks the
/// state it left.
fn kill_stalled(fx: &Fx, n: u32, signal: libc::c_int) -> Left {
    let mut child = fx.spawn_shim();
    wait_until(
        &format!("git call {n} to stall"),
        Duration::from_secs(60),
        || fx.work.join("stalled").exists(),
    );
    let stalled: i32 = fs::read_to_string(fx.work.join("stalled"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(alive(stalled), "stalled child must be running");
    let pid = i32::try_from(child.id()).unwrap();
    unsafe { libc::kill(pid, signal) };
    let st = wait_exit(&mut child, Duration::from_secs(15));
    assert_eq!(
        st.signal(),
        Some(signal),
        "call {n}: a signalled shim dies by that signal, got {st:?}"
    );
    assert!(
        !alive(stalled),
        "call {n}: the stalled git child outlived the shim"
    );
    assert_recoverable(fx, &format!("call {n} signal {signal}"))
}

#[test]
fn sigterm_at_every_git_call_leaves_no_child_and_a_recoverable_state() {
    let calls = baseline_calls();
    for n in 1..=u32::try_from(calls.len()).unwrap() {
        kill_at_call(n, libc::SIGTERM);
    }
}

#[test]
fn sigint_stops_the_fill_and_leaves_no_checkout_index_behind() {
    let calls = baseline_calls();
    let n = calls
        .iter()
        .position(|a| a.contains("checkout-index"))
        .unwrap();
    kill_at_call(u32::try_from(n + 1).unwrap(), libc::SIGINT);
}

#[test]
fn a_signal_at_every_journal_step_leaves_a_recoverable_state() {
    // Steps that run no Git (stage, publish, finish) cannot be held by the
    // wrapper, so the signal goes in as soon as the step's Intent is journaled.
    // It lands inside the step or just after it; either way the invariants hold.
    for step in ["register", "stage", "publish", "fill", "refresh", "finish"] {
        let fx = Fx::new(None);
        let mut child = fx.spawn_shim();
        let needle = format!("\t{step}\tintent");
        wait_until(&format!("{step} Intent"), Duration::from_secs(60), || {
            fs::read_to_string(fx.main.join(".git/tadpole/journal.log"))
                .is_ok_and(|t| t.contains(&needle))
        });
        let pid = i32::try_from(child.id()).unwrap();
        unsafe { libc::kill(pid, libc::SIGTERM) };
        let st = wait_exit(&mut child, Duration::from_secs(15));
        // Either the signal won, or the creation finished first.
        match st.signal() {
            Some(sig) => assert_eq!(sig, libc::SIGTERM, "{step}: {st:?}"),
            None => assert_eq!(st.code(), Some(0), "{step}: {st:?}"),
        }
        assert_recoverable(&fx, step);
    }
}

/// Wrapper lines for a stalled `worktree add` that stands in for a real Git
/// part-way through it: it has made its admin directory (only the `locked`
/// file in it) and the new directory, then waits. On SIGTERM it runs
/// `on_term`, as Git's own signal handler (`remove_junk`) would, then exits by
/// the signal's status. On SIGKILL nothing runs, as for a real Git.
fn held_worktree_add(on_term: &str) -> String {
    format!(
        r#"mkdir -p "$d/main/.git/worktrees/new" &&
    echo initializing > "$d/main/.git/worktrees/new/locked" &&
    mkdir "$d/wts/new" || exit 99
    trap '{on_term}; exit 143' TERM
    echo $$ > "$d/stalled.tmp" && mv "$d/stalled.tmp" "$d/stalled"
    /bin/sleep 300 & wait $!
    exit 1"#
    )
}

/// Runs the create with Git's `worktree add` held as [`held_worktree_add`]
/// describes, SIGTERMs the shim there and returns what it left.
fn kill_in_held_worktree_add(on_term: &str) -> (Fx, Left) {
    let calls = baseline_calls();
    let n = calls
        .iter()
        .position(|a| a.starts_with("worktree add"))
        .unwrap();
    let n = u32::try_from(n + 1).unwrap();
    let fx = Fx::stalling(Some(n), &held_worktree_add(on_term));
    let left = kill_stalled(&fx, n, libc::SIGTERM);
    (fx, left)
}

#[test]
fn a_cancelled_git_gets_sigterm_and_time_to_clean_up_after_itself() {
    // A shim stopped by a signal stops its Git children the way a user's
    // Ctrl-C stops plain Git: SIGTERM first, so `git worktree add` removes its
    // half-made worktree and admin directory itself. A SIGKILL here left both
    // behind, and an admin directory with `gitdir` but no `commondir` makes
    // plain `git worktree list` fail (CI run 48467250407, issue #561).
    let (fx, left) =
        kill_in_held_worktree_add(r#"rm -rf "$d/main/.git/worktrees/new" "$d/wts/new""#);
    assert_eq!(left, Left::Nothing, "Git was not given its cleanup");
    // The retry registered `new` again: no leftover took the name.
    let admin: Vec<_> = fs::read_dir(fx.main.join(".git/worktrees"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(admin, ["new"]);
}

#[test]
fn a_signal_after_git_made_the_directory_but_before_it_listed_it_stays_visible() {
    // Git's own window (see `assert_unregistered_leftover`): its handler knows
    // only the admin directory yet, so it removes that and leaves the new
    // directory, empty. Held open here, so every run leaves what a real Git
    // leaves there.
    let (_fx, left) = kill_in_held_worktree_add(r#"rm -rf "$d/main/.git/worktrees/new""#);
    assert_eq!(left, Left::EmptyUnregistered);
}

#[test]
fn passthrough_signal_status_and_output_equal_real_git() {
    // A passthrough is an exec: the shim is gone, so a signal ends real Git the
    // same way it ends Git run directly.
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let repo = dir.path().join("repo");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&repo).unwrap();
    raw(&home, &repo, &["init", "-q", "-b", "main"]);
    let conf = dir.path().join("shim.conf");
    fs::write(&conf, format!("real_git = {REAL_GIT}\n")).unwrap();

    let slow = |program: &str| {
        Command::new(program)
            .current_dir(&repo)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &home)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env(tadpole_git_shim::config::CONFIG_ENV, &conf)
            .args(["-c", "alias.slow=!exec sleep 30", "slow"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let mut results = Vec::new();
    for program in [REAL_GIT, SHIM] {
        let child = slow(program);
        std::thread::sleep(Duration::from_millis(400));
        unsafe { libc::kill(i32::try_from(child.id()).unwrap(), libc::SIGTERM) };
        let out = child.wait_with_output().unwrap();
        results.push((
            out.status.signal(),
            out.status.code(),
            out.stdout,
            out.stderr,
        ));
    }
    assert_eq!(results[0], results[1]);
    assert_eq!(results[1].0, Some(libc::SIGTERM));
}

/// Runs the shipped shim on a supported `worktree add` form (it declines and
/// passes through) with `ignore` signals set to ignored in the parent. The
/// pinned "Git" is a script that sends itself SIGINT and SIGTERM, then reports
/// whether it survived: it does exactly when the shim kept the ignore.
fn survivors(ignore: &[libc::c_int]) -> (Option<i32>, String) {
    use std::os::unix::process::CommandExt;
    let dir = tempfile::tempdir().unwrap();
    let fake = dir.path().join("fake-git");
    fs::write(
        &fake,
        "#!/bin/sh\nkill -INT $$\nkill -TERM $$\necho survived\n",
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let conf = dir.path().join("shim.conf");
    fs::write(&conf, format!("real_git = {}\n", fake.display())).unwrap();
    let mut cmd = Command::new(SHIM);
    cmd.current_dir(dir.path())
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env(tadpole_git_shim::config::CONFIG_ENV, &conf)
        .args(["worktree", "add", "--detach", "wt", "abc123"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let ignore = ignore.to_vec();
    // SAFETY: only async-signal-safe `signal` calls between fork and exec.
    unsafe {
        cmd.pre_exec(move || {
            for sig in &ignore {
                libc::signal(*sig, libc::SIG_IGN);
            }
            Ok(())
        });
    }
    let out = cmd.output().unwrap();
    (
        out.status.signal(),
        String::from_utf8_lossy(&out.stdout).trim().to_string(),
    )
}

#[test]
fn an_inherited_ignore_of_sigint_and_sigterm_survives_the_passthrough_exec() {
    // Control: nothing ignored, so the pinned Git dies of the signal.
    assert_eq!(survivors(&[]), (Some(libc::SIGINT), String::new()));
    // A parent that ignores them (a background job, a launcher) keeps that.
    assert_eq!(
        survivors(&[libc::SIGINT, libc::SIGTERM]),
        (None, "survived".to_string())
    );
    // Each signal is handled on its own.
    assert_eq!(
        survivors(&[libc::SIGINT]),
        (Some(libc::SIGTERM), String::new())
    );
}

// ---------------------------------------------------------------------------
// #629: an interrupted add never leaves a worktree a commit can empty
// ---------------------------------------------------------------------------

/// How one stress run interrupts the shim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hit {
    /// Ctrl-C: SIGINT to the shim's process group.
    Int,
    /// A supervisor stopping the job: SIGTERM to the group.
    Term,
    /// SIGKILL of the shim: nothing of its own runs. A Git child it started is
    /// in its own process group and runs on to its end.
    Kill,
}

/// `git` in `cwd`: whether it exited 0, and its stdout. Never asserts.
fn git_in(fx: &Fx, cwd: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(REAL_GIT)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &fx.home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Agent")
        .env("GIT_AUTHOR_EMAIL", "agent@example.invalid")
        .env("GIT_COMMITTER_NAME", "Agent")
        .env("GIT_COMMITTER_EMAIL", "agent@example.invalid")
        .env("LC_ALL", "C")
        .args(args)
        .output()
        .expect("spawn git");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

/// The admin directory a worktree's `.git` file points at.
fn admin_of(wt: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(wt.join(".git")).ok()?;
    Some(PathBuf::from(text.trim_end().strip_prefix("gitdir: ")?))
}

/// What one interrupted run left at `wt`, after the invariants of #629 held.
#[derive(Debug, PartialEq, Eq)]
enum Found {
    Nothing,
    /// A record, and nothing built: settle rolls it back.
    RecordOnly,
    Finished,
    /// Registered and unfinished, its index locked by Tadpole.
    Guarded,
    /// Registered and unfinished with Git's `locked` but no index lock: a Git
    /// child that outlived a SIGKILLed shim finished registering it.
    LockedOnly,
    /// Plain Git's own leftover, an empty directory it does not list.
    EmptyUnregistered,
}

/// The invariants of #629 for the worktree at `wt`, right after the shim
/// that made it was interrupted, before anything settled it.
fn assert_no_commit_trap(fx: &Fx, wt: &Path, files: usize, label: &str) -> Found {
    let common = fx.main.join(".git");
    let open = unfinished_creations(&common);
    let listed_by_doctor = open.iter().any(|u| u.worktree == wt);
    let registered = Git::new()
        .scrubbed(&fx.home)
        .worktree_list(&fx.main)
        .unwrap()
        .iter()
        .any(|w| w.path == wt);
    if !registered {
        if !wt.exists() {
            if listed_by_doctor {
                // Only a shim killed between writing its record and Git's
                // registration leaves a record with nothing built.
                assert!(label.contains("Kill"), "{label}: a record for nothing");
                return Found::RecordOnly;
            }
            return Found::Nothing;
        }
        let inside: Vec<_> = fs::read_dir(wt).unwrap().flatten().collect();
        assert!(inside.is_empty(), "{label}: unlisted directory holds files");
        assert!(listed_by_doctor, "{label}: doctor must list the leftover");
        return Found::EmptyUnregistered;
    }
    let admin = admin_of(wt).unwrap_or_else(|| panic!("{label}: no .git file"));
    // Plain `git status` works in whatever was left.
    let (ok, status) = git_in(fx, wt, &["status", "--porcelain"]);
    assert!(ok, "{label}: git status failed in the leftover");
    let finished = admin.join("tadpole-managed").is_file() && !listed_by_doctor;
    if finished {
        assert_eq!(status, "", "{label}: a finished worktree is complete");
        assert!(
            !admin.join("locked").exists(),
            "{label}: finished but locked"
        );
        assert!(!admin.join("index.lock").exists(), "{label}");
        return Found::Finished;
    }
    assert!(listed_by_doctor, "{label}: doctor must list it: {open:?}");
    // Never an unlocked half-made worktree: Git's own guard is always there.
    assert_eq!(
        fs::read_to_string(admin.join("locked")).ok().as_deref(),
        Some("initializing\n"),
        "{label}: an unfinished worktree must be locked `initializing`"
    );
    if !admin.join("index.lock").exists() {
        // Only a Git child that outlived a SIGKILLed shim can register a
        // worktree after the shim is gone; its index is not written yet.
        assert!(
            label.contains("Kill"),
            "{label}: a signal the shim saw must leave the index locked or nothing"
        );
        return Found::LockedOnly;
    }
    let staged_deletions = status.lines().filter(|l| l.starts_with("D ")).count();
    assert!(
        staged_deletions == 0 || staged_deletions == files,
        "{label}: {staged_deletions} of {files} staged deletions"
    );
    let (committed, _) = git_in(fx, wt, &["commit", "-q", "--allow-empty", "-m", "agent"]);
    assert!(
        !committed,
        "{label}: a commit in a half-made worktree succeeded"
    );
    let (added, _) = git_in(fx, wt, &["add", "-A"]);
    assert!(
        !added,
        "{label}: `git add` in a half-made worktree succeeded"
    );
    Found::Guarded
}

/// After the leftover was checked: what an agent does next (`git add -A` and
/// `git commit` in its worktree), then the next shim's settle. The branch never
/// ends up at a commit that deletes files, unless the commit was made in a
/// worktree recovery then refuses to finish and keeps listing.
fn settle_after(fx: &Fx, wt: &Path, branch: &str, found: &Found, files: usize, label: &str) {
    let common = fx.main.join(".git");
    let mut agent_committed = false;
    if *found == Found::LockedOnly {
        let _ = git_in(fx, wt, &["add", "-A"]);
        agent_committed = git_in(fx, wt, &["commit", "-q", "-m", "agent"]).0;
    }
    let r = fx.backend().settle_unfinished(&fx.repo_id()).unwrap();
    let still_open = unfinished_creations(&common)
        .iter()
        .any(|u| u.worktree == wt);
    let tracked = |rev: &str| {
        git_in(fx, &fx.main, &["ls-tree", "-r", "--name-only", rev])
            .1
            .lines()
            .count()
    };
    let (branch_exists, _) = git_in(fx, &fx.main, &["rev-parse", "--verify", "-q", branch]);
    if agent_committed {
        // Recovery saw the branch move since registration: reported, never
        // finished over, still listed for `doctor`.
        let r = r.expect("a leftover to settle");
        assert!(
            r.handled
                .iter()
                .any(|h| h.action == Action::Reported(Reason::HeadMoved)),
            "{label}: {r:?}"
        );
        assert!(still_open, "{label}: doctor must keep listing it");
        let admin = admin_of(wt).unwrap();
        assert!(!admin.join("tadpole-managed").exists(), "{label}");
        return;
    }
    if branch_exists {
        assert_eq!(
            tracked(branch),
            files,
            "{label}: the branch points at a commit missing files"
        );
    }
    match found {
        Found::Guarded | Found::LockedOnly => {
            assert!(!still_open, "{label}: settle left it: {r:?}");
            let admin = admin_of(wt).unwrap();
            assert!(!admin.join("locked").exists(), "{label}");
            assert!(!admin.join("index.lock").exists(), "{label}");
            assert_eq!(git_in(fx, wt, &["status", "--porcelain"]).1, "", "{label}");
        }
        Found::EmptyUnregistered => {
            assert!(still_open, "{label}: an unlisted leftover stays reported");
            // A person removes it; the next settle rolls the creation back.
            fs::remove_dir(wt).unwrap();
            let _ = fx.backend().settle_unfinished(&fx.repo_id()).unwrap();
            assert!(
                !unfinished_creations(&common)
                    .iter()
                    .any(|u| u.worktree == wt),
                "{label}"
            );
        }
        Found::RecordOnly => assert!(!still_open, "{label}: settle left it: {r:?}"),
        Found::Nothing | Found::Finished => {}
    }
}

/// Interrupts a branch-creating clone-path add at `points` times spread over
/// an uninterrupted run, once per [`Hit`], and checks each leftover.
fn interrupt_stress(files: usize, points: u32) {
    let fx = Fx::sized(files);
    // Every tracked file: the fixture's own plus the extra ones.
    let total = git_in(&fx, &fx.main, &["ls-files"]).1.lines().count();
    let base = fx.work.join("wts").join("base");
    let started = Instant::now();
    let mut child = fx.spawn_shim_at(&base, Some("base"), true);
    let st = wait_exit(&mut child, Duration::from_secs(120));
    let span = started.elapsed();
    assert_eq!(st.code(), Some(0), "uninterrupted create failed: {st:?}");
    assert_eq!(fx.outcome().as_deref(), Some("created"));
    let mut seen: Vec<(Hit, Found)> = Vec::new();
    for hit in [Hit::Int, Hit::Term, Hit::Kill] {
        for k in 0..points {
            let name = format!("{hit:?}-{k}").to_lowercase();
            let label = format!("{hit:?} at {k}/{points} of {span:?}");
            let wt = fx.work.join("wts").join(&name);
            let mut child = fx.spawn_shim_at(&wt, Some(&name), true);
            std::thread::sleep(span * k / points);
            let pid = i32::try_from(child.id()).unwrap();
            unsafe {
                match hit {
                    Hit::Int => libc::kill(-pid, libc::SIGINT),
                    Hit::Term => libc::kill(-pid, libc::SIGTERM),
                    Hit::Kill => libc::kill(pid, libc::SIGKILL),
                };
            }
            let _ = wait_exit(&mut child, Duration::from_secs(30));
            // Whatever the shim started has run to its end.
            for (pid, args) in fx.calls() {
                wait_until(
                    &format!("{label}: git child {pid} ({args})"),
                    Duration::from_secs(30),
                    || !alive(pid),
                );
            }
            let found = assert_no_commit_trap(&fx, &wt, total, &label);
            settle_after(&fx, &wt, &name, &found, total, &label);
            seen.push((hit, found));
        }
    }
    // The spread must have landed inside the creation, not only around it.
    assert!(
        seen.iter()
            .any(|(_, f)| matches!(f, Found::Guarded | Found::Nothing)),
        "no run was interrupted part way: {seen:?}"
    );
    eprintln!("#629 stress, {files} files, span {span:?}: {seen:?}");
}

#[test]
fn an_interrupted_add_never_leaves_a_worktree_that_takes_a_commit() {
    // Scaled down: enough files that the creation takes a few hundred
    // milliseconds, so the spread lands in every step.
    interrupt_stress(1_500, 6);
}

#[test]
#[ignore = "slow (#629, the issue's 20,000-file repository); run by hand or nightly"]
fn an_interrupted_add_of_a_large_repository_never_leaves_a_worktree_that_takes_a_commit() {
    interrupt_stress(20_000, 16);
}
