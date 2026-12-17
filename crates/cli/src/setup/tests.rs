//! Engine, preflight and manifest tests, on a fake machine and a scratch HOME.

use std::cell::{Cell, RefCell};
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, UNIX_EPOCH};

use super::enrol::{self, RepoFacts, SelfTestService};
use super::manifest::{rfc3339_utc, AgentEntry, FileEntry, Manifest, PathLine};
use super::upgrade::{self, Snapshot, Upgrader};
use super::*;

// ---- sha256: the FIPS 180-4 / NIST vectors ------------------------------------------------

#[test]
fn sha256_matches_the_published_vectors() {
    assert_eq!(
        sha256::hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256::hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256::hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    // Several blocks (one million 'a', FIPS 180-4 example).
    assert_eq!(
        sha256::hex(&vec![b'a'; 1_000_000]),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
}

// ---- the manifest -------------------------------------------------------------------------

fn full_manifest() -> Manifest {
    let mut m = Manifest::new("1.2.3", UNIX_EPOCH + Duration::from_secs(1_800_000_000));
    m.files.push(FileEntry {
        path: "/h/.tadpole/bin/tadpole".into(),
        sha256: "ab".repeat(32),
    });
    m.path_line = Some(PathLine {
        file: "/h/.zprofile".into(),
        line: "export PATH=\"$HOME/x:$PATH\" # added by Tadpole".into(),
        created: true,
        by_launchers: false,
        added_newline: None,
    });
    m.agents.push(AgentEntry {
        label: "io.github.dills122.tadpole.service".into(),
        plist: "/h/Library/LaunchAgents/a.plist".into(),
    });
    m.app_path = Some("/Applications/Tadpole.app".into());
    m
}

#[test]
fn the_manifest_round_trips_through_its_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sub/install.json");
    let m = full_manifest();
    m.save(&path).unwrap();
    assert_eq!(Manifest::load(&path).unwrap(), Some(m));
    // No temporary file is left next to it.
    let names: Vec<_> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["install.json"]);
}

#[test]
fn a_missing_manifest_is_none_and_a_bad_one_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("install.json");
    assert_eq!(Manifest::load(&path).unwrap(), None);
    for (text, needle) in [
        ("{ nope", "not valid JSON"),
        ("{}", "layout number"),
        ("{\"schema\": 99}", "newer Tadpole"),
        ("{\"schema\": 1}", "files"),
    ] {
        std::fs::write(&path, text).unwrap();
        let err = Manifest::load(&path).unwrap_err();
        assert!(err.contains(needle), "{text}: {err}");
    }
}

#[test]
fn a_failed_save_leaves_the_old_manifest_and_no_temporary_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("install.json");
    let old = full_manifest();
    old.save(&path).unwrap();
    // Make the folder read-only so the temporary file cannot be created.
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
    let mut newer = old.clone();
    newer.app_path = None;
    let result = newer.save(&path);
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    if result.is_ok() {
        return; // running as a user who ignores modes (root): nothing to prove
    }
    assert_eq!(Manifest::load(&path).unwrap(), Some(old));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn dates_are_written_in_utc() {
    assert_eq!(rfc3339_utc(UNIX_EPOCH), "1970-01-01T00:00:00Z");
    assert_eq!(
        rfc3339_utc(UNIX_EPOCH + Duration::from_secs(1_709_210_096)),
        "2024-02-29T12:34:56Z"
    );
}

// ---- a fake machine -----------------------------------------------------------------------

struct Fake {
    macos: bool,
    version: Option<&'static str>,
    arch: &'static str,
    uid: Option<u32>,
    apfs: Result<bool, String>,
    tools: bool,
    /// Programs the fake machine ran, so a test can prove the Apple stub was never run.
    ran: RefCell<Vec<String>>,
    // The service and launchd, as setup sees them (the `Services` side of this fake).
    answers: Cell<bool>,
    manual: Cell<bool>,
    shutdown_polls: Cell<usize>,
    stopping: Cell<bool>,
    agent: RefCell<Option<PathBuf>>,
    app_login: RefCell<Option<PathBuf>>,
    calls: RefCell<Vec<String>>,
    // The upgrade checks (the `Upgrader` side of this fake).
    freeze: RefCell<Vec<String>>,
    snapshot: RefCell<Option<Snapshot>>,
    /// What the service reports once it has been stopped and started again (the new version).
    snapshot_after_stop: RefCell<Option<Snapshot>>,
    doctor_failing: RefCell<Vec<String>>,
    /// Make the next `start_plain` fail, with `start_error` as the reason.
    fail_next_start: Cell<bool>,
    /// The real Git will not say its version.
    no_git_version: Cell<bool>,
    /// What a failed start says. By default what the real old service prints when the registry
    /// was migrated by a newer build (the daemon's `RegistryError::SchemaTooNew`).
    start_error: RefCell<String>,
    /// Make `stop_service` fail.
    stop_fails: Cell<bool>,
    /// The app answers the quit request with "no" (it is busy, or a downloaded update waits for an answer, #546).
    quit_refused: Cell<bool>,
    /// A file to read at the moment the service is stopped (proves what is still in place then).
    watch: RefCell<Option<PathBuf>>,
    seen_at_stop: RefCell<Option<Vec<u8>>>,
    // Repositories, as the enrol steps see them (the `Enroller` side of this fake).
    repos: RefCell<Vec<RepoFacts>>,
    enrolled: RefCell<Vec<PathBuf>>,
    service_up: Cell<bool>,
    selftest: RefCell<Result<String, String>>,
    doctor: RefCell<(String, u8)>,
    /// A folder made read-only when the upgrade check asks doctor (inside `upgrade-verify`).
    lock_at_doctor: RefCell<Option<PathBuf>>,
    /// A home whose `~/.tadpole` record lock is looked at each time the service or the app is
    /// changed (inside the apply phase).
    lock_probe: RefCell<Option<PathBuf>>,
    locked_at: RefCell<Vec<bool>>,
}

impl Fake {
    fn good() -> Fake {
        Fake {
            macos: true,
            version: Some("15.5"),
            arch: "aarch64",
            uid: Some(501),
            apfs: Ok(true),
            tools: true,
            ran: RefCell::new(Vec::new()),
            answers: Cell::new(false),
            manual: Cell::new(false),
            shutdown_polls: Cell::new(0),
            stopping: Cell::new(false),
            agent: RefCell::new(None),
            app_login: RefCell::new(None),
            calls: RefCell::new(Vec::new()),
            freeze: RefCell::new(Vec::new()),
            snapshot: RefCell::new(None),
            snapshot_after_stop: RefCell::new(None),
            doctor_failing: RefCell::new(Vec::new()),
            fail_next_start: Cell::new(false),
            no_git_version: Cell::new(false),
            start_error: RefCell::new(
                "The service exited right away (exit status: 1). The end of its log:\n  tadpoled: registry /x/registry.db: registry schema 3 is newer than this build supports (2)".into(),
            ),
            stop_fails: Cell::new(false),
            quit_refused: Cell::new(false),
            watch: RefCell::new(None),
            seen_at_stop: RefCell::new(None),
            repos: RefCell::new(Vec::new()),
            enrolled: RefCell::new(Vec::new()),
            service_up: Cell::new(true),
            selftest: RefCell::new(Ok("made a worktree by cloning".into())),
            doctor: RefCell::new(("  all checks pass".into(), 0)),
            lock_at_doctor: RefCell::new(None),
            lock_probe: RefCell::new(None),
            locked_at: RefCell::new(Vec::new()),
        }
    }

    fn probe(&self) {
        if let Some(home) = self.lock_probe.borrow().as_ref() {
            self.locked_at
                .borrow_mut()
                .push(super::manifest::is_locked(home));
        }
    }
}

impl SetupHost for Fake {
    fn is_macos(&self) -> bool {
        self.macos
    }
    fn macos_version(&self) -> Option<String> {
        self.version.map(str::to_string)
    }
    fn arch(&self) -> String {
        self.arch.to_string()
    }
    fn uid(&self) -> Option<u32> {
        self.uid
    }
    fn is_apfs(&self, _path: &Path) -> Result<bool, String> {
        self.apfs.clone()
    }
    fn command_line_tools(&self) -> bool {
        self.tools
    }
    fn git_version(&self, git: &Path) -> Option<String> {
        self.ran.borrow_mut().push(git.display().to_string());
        (!self.no_git_version.get()).then(|| "git version 2.50.1".into())
    }
}

impl Upgrader for Fake {
    fn freeze_problems(&self) -> Vec<String> {
        self.freeze.borrow().clone()
    }
    fn snapshot(&self) -> Option<Snapshot> {
        self.snapshot.borrow().clone()
    }
    fn doctor_failures(&self) -> Vec<String> {
        if let Some(dir) = self.lock_at_doctor.borrow().as_ref() {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        }
        self.doctor_failing.borrow().clone()
    }
}

impl Services for Fake {
    fn answers(&self) -> bool {
        if self.stopping.get() && self.shutdown_polls.get() > 0 {
            self.shutdown_polls.set(self.shutdown_polls.get() - 1);
            return true;
        }
        self.answers.get()
    }
    fn wait_stopped(&self) -> Result<(), String> {
        let elapsed = Cell::new(Duration::ZERO);
        super::stopped::wait(
            || {
                if self.answers() {
                    Err("process 4242 (fixture service) still holds the socket".into())
                } else {
                    Ok(())
                }
            },
            || elapsed.get(),
            |d| elapsed.set(elapsed.get() + d),
        )
    }
    fn manual_running(&self) -> bool {
        self.manual.get()
    }
    fn stop_manual(&self) -> Result<(), String> {
        self.calls.borrow_mut().push("stop_manual".into());
        self.manual.set(false);
        self.answers.set(false);
        Ok(())
    }
    fn agent_runs(&self, daemon: &Path) -> bool {
        self.agent.borrow().as_deref() == Some(daemon)
    }
    fn install_agent(&self, daemon: &Path) -> Result<(), String> {
        self.calls
            .borrow_mut()
            .push(format!("install_agent {}", daemon.display()));
        *self.agent.borrow_mut() = Some(daemon.to_path_buf());
        self.answers.set(true);
        Ok(())
    }
    fn start_plain(&self, daemon: &Path) -> Result<(), String> {
        assert_eq!(
            self.shutdown_polls.get(),
            0,
            "starting while the old service is still shutting down"
        );
        self.probe();
        self.calls
            .borrow_mut()
            .push(format!("start_plain {}", daemon.display()));
        if self.fail_next_start.replace(false) {
            return Err(self.start_error.borrow().clone());
        }
        self.answers.set(true);
        Ok(())
    }
    fn app_login_installed(&self, app: &Path) -> bool {
        self.app_login.borrow().as_deref() == Some(app)
    }
    fn install_app_login(&self, app: &Path) -> Result<(), String> {
        self.calls
            .borrow_mut()
            .push(format!("install_app_login {}", app.display()));
        *self.app_login.borrow_mut() = Some(app.to_path_buf());
        Ok(())
    }
    fn uninstall_agent(&self) -> Result<(), String> {
        self.calls.borrow_mut().push("uninstall_agent".into());
        *self.agent.borrow_mut() = None;
        Ok(())
    }
    fn stop_service(&self) -> Result<(), String> {
        self.probe();
        self.calls.borrow_mut().push("stop_service".into());
        if self.stop_fails.get() {
            return Err("launchctl could not stop it".into());
        }
        if let Some(p) = self.watch.borrow().as_ref() {
            *self.seen_at_stop.borrow_mut() = std::fs::read(p).ok();
        }
        if let Some(snap) = self.snapshot_after_stop.borrow_mut().take() {
            *self.snapshot.borrow_mut() = Some(snap);
        }
        self.answers.set(false);
        self.stopping.set(true);
        Ok(())
    }
    fn uninstall_app_login(&self) -> Result<(), String> {
        self.calls.borrow_mut().push("uninstall_app_login".into());
        *self.app_login.borrow_mut() = None;
        Ok(())
    }
    fn quit_app(&self, app: &Path) -> Result<(), String> {
        self.calls
            .borrow_mut()
            .push(format!("quit_app {}", app.display()));
        if self.quit_refused.get() {
            // What osascript prints when the app cancels the quit.
            return Err("execution error: Tadpole got an error: User canceled. (-128)".into());
        }
        Ok(())
    }
}

impl enrol::Enroller for Fake {
    fn inspect(&self, _git: &Path, path: &Path) -> Result<RepoFacts, String> {
        self.repos
            .borrow()
            .iter()
            .find(|r| path.starts_with(&r.root))
            .cloned()
            .ok_or_else(|| "not a Git repository".to_string())
    }
    fn is_enrolled(&self, common_dir: &Path) -> Option<bool> {
        self.service_up
            .get()
            .then(|| self.enrolled.borrow().iter().any(|c| c == common_dir))
    }
    fn enroll(&self, root: &Path) -> Result<(), String> {
        self.calls
            .borrow_mut()
            .push(format!("enroll {}", root.display()));
        if !self.service_up.get() {
            return Err("Tadpole is not running".into());
        }
        let common = self
            .repos
            .borrow()
            .iter()
            .find(|r| r.root == root)
            .unwrap()
            .common_dir
            .clone();
        self.enrolled.borrow_mut().push(common);
        Ok(())
    }
    fn release(&self, root: &Path, purge: bool) -> Result<(), String> {
        self.calls
            .borrow_mut()
            .push(format!("release {} purge={purge}", root.display()));
        let common = self
            .repos
            .borrow()
            .iter()
            .find(|r| r.root == root)
            .unwrap()
            .common_dir
            .clone();
        self.enrolled.borrow_mut().retain(|c| *c != common);
        Ok(())
    }
    fn selftest(&self, _git: &Path, _shim: &Path) -> Result<String, String> {
        self.calls.borrow_mut().push("selftest".into());
        self.selftest.borrow().clone()
    }
    fn doctor(&self) -> (String, u8) {
        self.doctor.borrow().clone()
    }
}

fn facts(root: &Path) -> RepoFacts {
    RepoFacts {
        root: root.to_path_buf(),
        common_dir: root.join(".git"),
        apfs: Ok(true),
        free_bytes: Some(120_000_000_000),
        worktrees: 3,
        submodules: false,
        filters: false,
        hooks: vec![],
    }
}

/// A scratch HOME, a folder holding an executable `git` to put on the fake PATH, and a folder
/// holding stand-ins for the programs setup copies (`tadpole`, `tadpoled`, `tadpole-git-shim`).
struct Scratch {
    home: tempfile::TempDir,
    bin: tempfile::TempDir,
    src: tempfile::TempDir,
}

fn ctx_tilde(s: &Scratch, path: &str) -> String {
    path.replacen(&s.home.path().display().to_string(), "~", 1)
}

fn executable(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn scratch() -> Scratch {
    let s = Scratch {
        home: tempfile::tempdir().unwrap(),
        bin: tempfile::tempdir().unwrap(),
        src: tempfile::tempdir().unwrap(),
    };
    executable(&s.bin.path().join("git"), "#!/bin/sh\n# the real git\n");
    for (name, body) in [
        ("tadpole", "#!/bin/sh\n# tadpole\n"),
        ("tadpoled", "#!/bin/sh\n# tadpoled\n"),
        ("tadpole-git-shim", "#!/bin/sh\n# the shim\n"),
    ] {
        executable(&s.src.path().join(name), body);
    }
    s
}

fn ctx<'a>(s: &Scratch, host: &'a Fake) -> Ctx<'a> {
    let now = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    Ctx {
        home: Some(s.home.path().to_path_buf()),
        path_env: Some(s.bin.path().as_os_str().to_os_string()),
        host,
        services: host,
        enroller: host,
        upgrader: host,
        flags: Flags::default(),
        cwd: None,
        exe_dir: Some(s.src.path().to_path_buf()),
        shell_env: None,
        version: "1.2.3",
        manifest: Manifest::new("1.2.3", now),
        manifest_on_disk: false,
        events: None,
        prep_failure: None,
    }
}

fn refusal(host: &Fake, s: &Scratch) -> Problem {
    match preflight::Preflight.check(&ctx(s, host)) {
        Check::Refuse(p) => p,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

// ---- preflight ----------------------------------------------------------------------------

#[test]
fn preflight_passes_on_a_good_mac_and_names_what_it_found() {
    let s = scratch();
    let host = Fake::good();
    let Check::Ok(summary) = preflight::Preflight.check(&ctx(&s, &host)) else {
        panic!("preflight refused a good Mac");
    };
    assert!(summary.contains("macOS 15.5"), "{summary}");
    assert!(summary.contains("Apple silicon"), "{summary}");
    assert!(summary.contains("APFS"), "{summary}");
    assert!(summary.contains("Git 2.50.1"), "{summary}");
    assert!(summary.contains(&s.bin.path().join("git").display().to_string()));
}

#[test]
fn preflight_refusals_say_what_is_wrong_and_how_to_fix_it() {
    let s = scratch();
    let cases: Vec<(Fake, &str)> = vec![
        (
            Fake {
                macos: false,
                ..Fake::good()
            },
            "only runs on macOS",
        ),
        (
            Fake {
                version: Some("13.6.1"),
                ..Fake::good()
            },
            "macOS 14 or later; this Mac has macOS 13.6.1",
        ),
        (
            Fake {
                version: None,
                ..Fake::good()
            },
            "Cannot tell which version",
        ),
        (
            Fake {
                arch: "x86_64",
                ..Fake::good()
            },
            "Apple silicon; this one reports x86_64",
        ),
        (
            Fake {
                uid: Some(0),
                ..Fake::good()
            },
            "root",
        ),
        (
            Fake {
                uid: None,
                ..Fake::good()
            },
            "Cannot tell which user",
        ),
        (
            Fake {
                apfs: Ok(false),
                ..Fake::good()
            },
            "not on an APFS disk",
        ),
        (
            Fake {
                apfs: Err("boom".into()),
                ..Fake::good()
            },
            "Cannot tell what kind of disk",
        ),
    ];
    for (host, needle) in cases {
        let p = refusal(&host, &s);
        assert!(p.what.contains(needle), "{needle}: {}", p.what);
        assert!(!p.fix.is_empty(), "{needle}: no fix");
    }
    // Root is told to run it again without sudo.
    let p = refusal(
        &Fake {
            uid: Some(0),
            ..Fake::good()
        },
        &s,
    );
    assert!(p.fix.contains("without sudo"), "{}", p.fix);
}

#[test]
fn preflight_refuses_when_there_is_no_home() {
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    c.home = None;
    assert!(matches!(preflight::Preflight.check(&c), Check::Refuse(p) if p.what.contains("HOME")));
}

#[test]
fn preflight_does_not_run_or_pick_the_apple_git_stub_without_command_line_tools() {
    // No other Git on PATH and no command line tools: it refuses, tells how to install Git, and
    // never runs a program (running /usr/bin/git would open Apple's installer dialog).
    let s = scratch();
    std::fs::remove_file(s.bin.path().join("git")).unwrap();
    let host = Fake {
        tools: false,
        ..Fake::good()
    };
    let mut c = ctx(&s, &host);
    c.path_env = Some("/usr/bin".into());
    let Check::Refuse(p) = preflight::Preflight.check(&c) else {
        panic!("expected a refusal");
    };
    assert!(p.what.contains("Git is not installed"), "{}", p.what);
    assert!(p.fix.contains("xcode-select --install"), "{}", p.fix);
    assert!(host.ran.borrow().is_empty(), "ran {:?}", host.ran.borrow());
}

#[test]
fn preflight_skips_a_folder_that_holds_a_tadpole_shim() {
    let s = scratch();
    // The only `git` on PATH is a shim (its folder has git-shim.conf): that is not real Git.
    std::fs::write(s.bin.path().join("git-shim.conf"), "real_git = /x\n").unwrap();
    let host = Fake::good();
    let p = refusal(&host, &s);
    assert!(p.what.contains("Git is not installed"), "{}", p.what);
    assert!(host.ran.borrow().is_empty());
}

// ---- the engine ---------------------------------------------------------------------------

fn no_questions() -> impl FnMut(&str) -> Result<bool, CliError> {
    |q| panic!("asked: {q}")
}

#[test]
fn a_refused_preflight_stops_before_any_write() {
    let s = scratch();
    let host = Fake {
        uid: Some(0),
        ..Fake::good()
    };
    let mut c = ctx(&s, &host);
    let out = run(
        &mut c,
        Options {
            dry_run: false,
            yes: true,
        },
        false,
        &mut no_questions(),
    )
    .unwrap();
    assert_eq!(out.code, exit::REFUSED);
    assert!(
        out.text.contains("REFUSED") && out.text.contains("How to fix"),
        "{}",
        out.text
    );
    assert!(out.text.contains("not checked"), "{}", out.text);
    assert!(!s.home.path().join(".tadpole").exists());
    assert_eq!(out.json["outcome"], "refused");
}

#[test]
fn consent_comes_from_yes_or_a_person_and_a_no_changes_nothing() {
    let s = scratch();
    let host = Fake::good();
    // A person says no.
    let mut c = ctx(&s, &host);
    let mut asked = Vec::new();
    let out = run(&mut c, Options::default(), true, &mut |q| {
        asked.push(q.to_string());
        Ok(false)
    })
    .unwrap();
    assert_eq!(out.code, exit::OK);
    assert_eq!(out.json["outcome"], "declined");
    assert_eq!(asked.len(), 1);
    assert!(!s.home.path().join(".tadpole").exists());
    // A person says yes.
    let mut c = ctx(&s, &host);
    let out = run(&mut c, Options::default(), true, &mut |_| Ok(true)).unwrap();
    assert_eq!(out.json["outcome"], "done");
    assert!(s.home.path().join(".tadpole/install.json").is_file());
}

#[test]
fn no_terminal_and_no_yes_is_a_usage_error_that_changes_nothing() {
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    let err = run(&mut c, Options::default(), false, &mut no_questions()).unwrap_err();
    assert!(
        matches!(&err, CliError::Usage(m) if m.contains("--yes") && m.contains("Nothing was changed"))
    );
    assert!(!s.home.path().join(".tadpole").exists());
}

#[test]
fn the_manifest_records_the_version_and_who_wrote_it() {
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    run(
        &mut c,
        Options {
            dry_run: false,
            yes: true,
        },
        false,
        &mut no_questions(),
    )
    .unwrap();
    let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    assert_eq!(m.version, "1.2.3");
    assert_eq!(m.created_by, "tadpole setup 1.2.3");
    assert_eq!(m.created_at, "2027-01-15T08:00:00Z");
    // Only what was done: the programs and the shim files. Nothing asked for, nothing recorded.
    let mut placed: Vec<_> = m.files.iter().map(|f| ctx_tilde(&s, &f.path)).collect();
    placed.sort();
    assert_eq!(
        placed,
        [
            "~/.tadpole/bin/tadpole",
            "~/.tadpole/bin/tadpoled",
            "~/.tadpole/shimbin/git",
            "~/.tadpole/shimbin/git-shim.conf"
        ]
    );
    assert!(m.agents.is_empty() && m.path_line.is_none() && m.app_path.is_none());
}

/// A step that places something (a file) and records it, or fails on purpose.
struct Place {
    id: &'static str,
    fail: bool,
}

impl Step for Place {
    fn id(&self) -> &'static str {
        self.id
    }
    fn check(&self, ctx: &Ctx<'_>) -> Check {
        if ctx.manifest.files.iter().any(|f| f.path == self.id) {
            Check::Done("already placed".into())
        } else {
            Check::Todo(format!("place {}", self.id))
        }
    }
    fn apply(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        ctx.manifest.files.push(FileEntry {
            path: self.id.into(),
            sha256: "00".repeat(32),
        });
        if self.fail {
            return Err(Problem {
                what: format!("{} went wrong", self.id),
                fix: "try again".into(),
            });
        }
        Ok(format!("placed {}", self.id))
    }
    fn verify(&self, _ctx: &Ctx<'_>) -> Result<(), Problem> {
        Ok(())
    }
    fn undo(&self, _ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        Ok("removed".into())
    }
}

fn with_places(fail_second: bool) -> Vec<Box<dyn Step>> {
    vec![
        Box::new(preflight::Preflight),
        Box::new(ManifestStep),
        Box::new(Place {
            id: "one",
            fail: false,
        }),
        Box::new(Place {
            id: "two",
            fail: fail_second,
        }),
        Box::new(Place {
            id: "three",
            fail: false,
        }),
    ]
}

#[test]
fn a_failed_step_in_only_mode_names_the_only_command_to_run_again_h8_h9() {
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    c.flags.only = only(&["two", "one", "manifest"]);
    let steps = with_places(true);
    let out = run_steps(&steps, &mut c, yes(), false, &mut no_questions()).unwrap();
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert!(
        out.text
            .contains("run `tadpole setup --only manifest --only one --only two` again"),
        "{}",
        out.text
    );
    assert!(!out.text.contains("`tadpole setup` again"), "{}", out.text);
    // The whole run still says the whole command.
    let host2 = Fake::good();
    let s2 = scratch();
    let mut c = ctx(&s2, &host2);
    let out = run_steps(
        &with_places(true),
        &mut c,
        yes(),
        false,
        &mut no_questions(),
    )
    .unwrap();
    assert!(out.text.contains("`tadpole setup` again"), "{}", out.text);
    assert!(!out.text.contains("--only"), "{}", out.text);
}

#[test]
fn a_failed_step_stops_the_run_and_is_not_in_the_manifest() {
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    let yes = Options {
        dry_run: false,
        yes: true,
    };
    let out = run_steps(&with_places(true), &mut c, yes, false, &mut no_questions()).unwrap();
    assert_eq!(out.code, exit::FAILURE);
    assert!(out.text.contains("STOPPED at step 4"), "{}", out.text);
    assert_eq!(out.json["outcome"], "stopped");
    let statuses: Vec<_> = out.json["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["status"].as_str().unwrap())
        .collect();
    assert_eq!(statuses, ["ok", "done", "done", "failed", "not_checked"]);
    // The manifest on disk lists the step that worked, and not the one that failed.
    let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    assert_eq!(
        m.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
        ["one"]
    );

    // The next run finishes the job: finished steps are skipped.
    let mut c = ctx(&s, &host);
    c.manifest = m;
    c.manifest_on_disk = true;
    let out = run_steps(&with_places(false), &mut c, yes, false, &mut no_questions()).unwrap();
    assert_eq!(out.code, exit::OK);
    let statuses: Vec<_> = out.json["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["status"].as_str().unwrap())
        .collect();
    assert_eq!(
        statuses,
        ["ok", "already_done", "already_done", "done", "done"]
    );
    let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    assert_eq!(m.files.len(), 3);
}

#[test]
fn a_dry_run_runs_no_apply_even_with_yes() {
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    let out = run_steps(
        &with_places(false),
        &mut c,
        Options {
            dry_run: true,
            yes: true,
        },
        false,
        &mut no_questions(),
    )
    .unwrap();
    assert_eq!(out.code, exit::OK);
    assert!(
        out.text.contains("dry run") && out.text.contains("would do"),
        "{}",
        out.text
    );
    assert!(out.text.contains("place three"), "{}", out.text);
    assert!(c.manifest.files.is_empty());
    assert!(!s.home.path().join(".tadpole").exists());
}

#[test]
fn undo_of_the_manifest_step_removes_the_file() {
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    run(
        &mut c,
        Options {
            dry_run: false,
            yes: true,
        },
        false,
        &mut no_questions(),
    )
    .unwrap();
    ManifestStep.undo(&mut c).unwrap();
    assert!(!s.home.path().join(".tadpole/install.json").exists());
}

#[test]
fn a_second_run_loads_the_manifest_so_later_steps_see_and_extend_it() {
    // Review of #385: a fresh context over an existing install.json, nothing set by hand.
    let s = scratch();
    let host = Fake::good();
    let yes = Options {
        dry_run: false,
        yes: true,
    };
    // First run stops at step 4, leaving "one" recorded.
    let mut c = ctx(&s, &host);
    run_steps(&with_places(true), &mut c, yes, false, &mut no_questions()).unwrap();
    // Second run: a brand-new context, as `Ctx::real` builds it.
    let mut c = ctx(&s, &host);
    let out = run_steps(&with_places(false), &mut c, yes, false, &mut no_questions()).unwrap();
    assert_eq!(out.code, exit::OK, "{}", out.text);
    let statuses: Vec<_> = out.json["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["status"].as_str().unwrap())
        .collect();
    assert_eq!(
        statuses,
        ["ok", "already_done", "already_done", "done", "done"]
    );
    let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    assert_eq!(
        m.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
        ["one", "two", "three"]
    );
}

// ---- steps 3 to 9 (#336, #337, #341) ----------------------------------------------------------

fn yes() -> Options {
    Options {
        dry_run: false,
        yes: true,
    }
}

fn status_of(out: &Output, id: &str) -> String {
    out.json["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == id)
        .unwrap_or_else(|| panic!("no step {id}"))["status"]
        .as_str()
        .unwrap()
        .to_string()
}

fn detail_of(out: &Output, id: &str) -> String {
    out.json["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == id)
        .unwrap()["detail"]
        .as_str()
        .unwrap()
        .to_string()
}

fn setup_run(c: &mut Ctx<'_>, opts: Options) -> Output {
    run(c, opts, false, &mut no_questions()).unwrap()
}

fn sha_file(p: &Path) -> String {
    sha256::hex(&std::fs::read(p).unwrap())
}

#[test]
fn binaries_are_copied_checked_recorded_and_skipped_when_already_there() {
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "binaries"), "done");
    let bin = s.home.path().join(".tadpole/bin");
    for name in ["tadpole", "tadpoled"] {
        let dst = bin.join(name);
        assert_eq!(sha_file(&dst), sha_file(&s.src.path().join(name)));
        assert_eq!(
            std::fs::metadata(&dst).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
    // Each file in the record carries the checksum it had when placed, and nothing is left over.
    let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    let rec = m
        .files
        .iter()
        .find(|f| f.path.ends_with("bin/tadpoled"))
        .unwrap();
    assert_eq!(rec.sha256, sha_file(&bin.join("tadpoled")));
    let names: Vec<_> = std::fs::read_dir(&bin)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    // A second run says so for every step that has nothing to do.
    let mut c = ctx(&s, &host);
    let again = setup_run(&mut c, yes());
    assert_eq!(status_of(&again, "binaries"), "already_done");
    assert_eq!(status_of(&again, "shim"), "already_done");
    assert!(again.text.contains("Nothing to do"), "{}", again.text);
    // A different build in the source folder is a change again.
    executable(
        &s.src.path().join("tadpoled"),
        "#!/bin/sh\n# a newer tadpoled\n",
    );
    let mut c = ctx(&s, &host);
    let dry = run(
        &mut c,
        Options {
            dry_run: true,
            yes: false,
        },
        false,
        &mut no_questions(),
    )
    .unwrap();
    assert_eq!(status_of(&dry, "binaries"), "would_do");
}

#[test]
fn binaries_refuse_a_missing_source_and_a_link_where_a_program_goes() {
    let s = scratch();
    let host = Fake::good();
    std::fs::remove_file(s.src.path().join("tadpoled")).unwrap();
    let mut c = ctx(&s, &host);
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::REFUSED);
    assert_eq!(status_of(&out, "binaries"), "refused");
    assert!(
        detail_of(&out, "binaries").contains("tadpoled"),
        "{}",
        out.text
    );
    assert!(out.text.contains("--from"), "{}", out.text);
    assert!(
        !s.home.path().join(".tadpole/bin").exists(),
        "refused before writing"
    );

    // A link where a program should go is refused before anything is written.
    let s = scratch();
    std::fs::create_dir_all(s.home.path().join(".tadpole/bin")).unwrap();
    std::os::unix::fs::symlink(
        s.bin.path().join("git"),
        s.home.path().join(".tadpole/bin/tadpole"),
    )
    .unwrap();
    let mut c = ctx(&s, &host);
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::REFUSED);
    assert!(detail_of(&out, "binaries").contains("link"), "{}", out.text);
    assert!(!s.home.path().join(".tadpole/install.json").exists());
}

#[test]
fn the_shim_pins_the_real_git_and_never_the_shim() {
    let s = scratch();
    let host = Fake::good();
    // A stale shim folder comes first on PATH: its `git` is a shim and must not be pinned.
    let stale = tempfile::tempdir().unwrap();
    executable(&stale.path().join("git"), "#!/bin/sh\n# an old shim\n");
    std::fs::write(stale.path().join("git-shim.conf"), "real_git = /nowhere\n").unwrap();
    let mut c = ctx(&s, &host);
    c.path_env = Some(std::env::join_paths([stale.path(), s.bin.path()]).unwrap());
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    let shimbin = s.home.path().join(".tadpole/shimbin");
    let conf = std::fs::read_to_string(shimbin.join("git-shim.conf")).unwrap();
    let want = s.bin.path().join("git");
    assert!(
        conf.contains(&format!("real_git = {}", want.display())),
        "{conf}"
    );
    assert_eq!(
        sha_file(&shimbin.join("git")),
        sha_file(&s.src.path().join("tadpole-git-shim"))
    );
    assert!(detail_of(&out, "shim").contains("pinning"), "{}", out.text);
    // Both files are in the record.
    let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    assert!(m.files.iter().any(|f| f.path.ends_with("shimbin/git")));
    assert!(m
        .files
        .iter()
        .any(|f| f.path.ends_with("shimbin/git-shim.conf")));
}

#[test]
fn the_pin_is_kept_on_a_later_run_and_changed_only_by_git() {
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    setup_run(&mut c, yes());
    // Another Git appears first on PATH: the existing pin stays.
    let other = tempfile::tempdir().unwrap();
    executable(&other.path().join("git"), "#!/bin/sh\n# another git\n");
    let mut c = ctx(&s, &host);
    c.path_env = Some(std::env::join_paths([other.path(), s.bin.path()]).unwrap());
    let again = setup_run(&mut c, yes());
    assert_eq!(status_of(&again, "shim"), "already_done", "{}", again.text);
    // `--git` is the way to choose another.
    let mut c = ctx(&s, &host);
    c.flags.git = Some(other.path().join("git").display().to_string());
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "shim"), "done", "{}", out.text);
    let conf =
        std::fs::read_to_string(s.home.path().join(".tadpole/shimbin/git-shim.conf")).unwrap();
    assert!(
        conf.contains(
            &other
                .path()
                .canonicalize()
                .unwrap()
                .join("git")
                .display()
                .to_string()
        ) || conf.contains(&other.path().join("git").display().to_string()),
        "{conf}"
    );
}

#[test]
fn a_git_that_is_a_shim_is_refused_and_a_foreign_file_in_the_shim_folder_is_left_alone() {
    let s = scratch();
    let host = Fake::good();
    let shim_dir = tempfile::tempdir().unwrap();
    executable(&shim_dir.path().join("git"), "#!/bin/sh\n");
    std::fs::write(shim_dir.path().join("git-shim.conf"), "real_git = /x\n").unwrap();
    let mut c = ctx(&s, &host);
    c.flags.git = Some(shim_dir.path().join("git").display().to_string());
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert!(
        out.text.contains("not a Git program setup can use") || out.text.contains("--git"),
        "{}",
        out.text
    );

    let s = scratch();
    std::fs::create_dir_all(s.home.path().join(".tadpole/shimbin")).unwrap();
    executable(
        &s.home.path().join(".tadpole/shimbin/git"),
        "#!/bin/sh\n# the user's own\n",
    );
    let mut c = ctx(&s, &host);
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert!(
        detail_of(&out, "shim").contains("not a Tadpole shim"),
        "{}",
        out.text
    );
    assert_eq!(
        std::fs::read_to_string(s.home.path().join(".tadpole/shimbin/git")).unwrap(),
        "#!/bin/sh\n# the user's own\n"
    );
}

// ---- the PATH line (#337) ----------------------------------------------------------------------

fn with_shell<'a>(s: &Scratch, host: &'a Fake, shell: &str) -> Ctx<'a> {
    let mut c = ctx(s, host);
    c.shell_env = Some(format!("/bin/{shell}"));
    c
}

#[test]
fn the_path_line_goes_to_the_right_file_for_each_shell() {
    for (shell, file, starts) in [
        (
            "zsh",
            ".zprofile",
            "export PATH=\"$HOME/.tadpole/shimbin:$HOME/.tadpole/bin:$PATH\"",
        ),
        (
            "bash",
            ".bash_profile",
            "export PATH=\"$HOME/.tadpole/shimbin:$HOME/.tadpole/bin:$PATH\"",
        ),
        (
            "fish",
            ".config/fish/config.fish",
            "fish_add_path --global --move --prepend",
        ),
    ] {
        let s = scratch();
        let host = Fake::good();
        let mut c = with_shell(&s, &host, shell);
        c.flags.add_path_line = true;
        let out = setup_run(&mut c, yes());
        assert_eq!(
            status_of(&out, "path-line"),
            "done",
            "{shell}: {}",
            out.text
        );
        let text = std::fs::read_to_string(s.home.path().join(file)).unwrap();
        assert_eq!(text.lines().count(), 1, "{shell}: {text}");
        assert!(
            text.starts_with(starts) && text.trim_end().ends_with("# added by Tadpole"),
            "{shell}: {text}"
        );
        let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
            .unwrap()
            .unwrap();
        let rec = m.path_line.unwrap();
        assert_eq!(rec.line, text.trim_end());
        assert!(rec.file.ends_with(file));
    }
}

#[test]
fn no_flag_no_terminal_or_a_dry_run_never_edits_a_file_and_prints_the_line() {
    let original = "export A=1\n";
    let check = |opts: Options, flag: bool| -> (Output, String) {
        let s = scratch();
        let host = Fake::good();
        std::fs::write(s.home.path().join(".zprofile"), original).unwrap();
        let mut c = with_shell(&s, &host, "zsh");
        c.flags.add_path_line = flag;
        let out = run(&mut c, opts, false, &mut no_questions()).unwrap();
        let after = std::fs::read_to_string(s.home.path().join(".zprofile")).unwrap();
        (out, after)
    };
    // `--yes` without the flag: the step is left out, and says which file and which line.
    let (out, after) = check(yes(), false);
    assert_eq!(after, original);
    assert_eq!(status_of(&out, "path-line"), "skipped");
    let note = detail_of(&out, "path-line");
    assert!(
        note.contains("~/.zprofile")
            && note.contains("export PATH=")
            && note.contains("--add-path-line"),
        "{note}"
    );
    // A dry run, even with the flag and `--yes`: nothing is written, the line is printed.
    for opts in [
        Options {
            dry_run: true,
            yes: false,
        },
        Options {
            dry_run: true,
            yes: true,
        },
    ] {
        let (out, after) = check(opts, true);
        assert_eq!(after, original);
        assert!(
            out.text.contains("~/.zprofile") && out.text.contains("# added by Tadpole"),
            "{}",
            out.text
        );
        assert_eq!(out.json["changed"], false);
    }
    // No terminal and no `--yes`: nothing runs at all.
    let s = scratch();
    let host = Fake::good();
    std::fs::write(s.home.path().join(".zprofile"), original).unwrap();
    let mut c = with_shell(&s, &host, "zsh");
    c.flags.add_path_line = true;
    assert!(matches!(
        run(&mut c, Options::default(), false, &mut no_questions()),
        Err(CliError::Usage(_))
    ));
    assert_eq!(
        std::fs::read_to_string(s.home.path().join(".zprofile")).unwrap(),
        original
    );
}

#[test]
fn the_path_line_is_added_once_and_a_missing_final_newline_is_handled() {
    let s = scratch();
    let host = Fake::good();
    std::fs::write(s.home.path().join(".zprofile"), "export A=1").unwrap(); // no final newline
    let mut c = with_shell(&s, &host, "zsh");
    c.flags.add_path_line = true;
    setup_run(&mut c, yes());
    let first = std::fs::read_to_string(s.home.path().join(".zprofile")).unwrap();
    assert!(first.starts_with("export A=1\nexport PATH="), "{first}");
    assert_eq!(first.matches("# added by Tadpole").count(), 1);
    // Twice: still one line, and the step says it is done.
    let mut c = with_shell(&s, &host, "zsh");
    c.flags.add_path_line = true;
    let again = setup_run(&mut c, yes());
    assert_eq!(status_of(&again, "path-line"), "already_done");
    assert_eq!(
        std::fs::read_to_string(s.home.path().join(".zprofile")).unwrap(),
        first
    );
    // Even with an empty record, a line already in the file is noted, not added again.
    std::fs::remove_file(s.home.path().join(".tadpole/install.json")).unwrap();
    let mut c = with_shell(&s, &host, "zsh");
    c.flags.add_path_line = true;
    setup_run(&mut c, yes());
    assert_eq!(
        std::fs::read_to_string(s.home.path().join(".zprofile"))
            .unwrap()
            .matches("# added by Tadpole")
            .count(),
        1
    );
}

#[test]
fn another_shell_gets_the_line_printed_and_no_file_edited() {
    let s = scratch();
    let host = Fake::good();
    let mut c = with_shell(&s, &host, "tcsh");
    c.flags.add_path_line = true;
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "path-line"), "skipped");
    assert!(
        detail_of(&out, "path-line").contains("tcsh")
            && detail_of(&out, "path-line").contains("export PATH=")
    );
    let leftovers: Vec<_> = std::fs::read_dir(s.home.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(leftovers, [".tadpole"], "no shell file was created");
}

#[test]
fn a_link_as_the_shell_file_is_edited_only_after_it_is_shown_and_confirmed() {
    let s = scratch();
    let host = Fake::good();
    let real = s.home.path().join("dotfiles/zprofile");
    std::fs::create_dir_all(real.parent().unwrap()).unwrap();
    std::fs::write(&real, "# mine\n").unwrap();
    std::os::unix::fs::symlink(&real, s.home.path().join(".zprofile")).unwrap();
    // The flag alone does not edit a link.
    let mut c = with_shell(&s, &host, "zsh");
    c.flags.add_path_line = true;
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "path-line"), "skipped", "{}", out.text);
    assert!(detail_of(&out, "path-line").contains("link"));
    assert_eq!(std::fs::read_to_string(&real).unwrap(), "# mine\n");
    // In a terminal it shows the target and asks; a no leaves it alone, a yes edits the target.
    let mut shown = String::new();
    let mut c = with_shell(&s, &host, "zsh");
    run(&mut c, Options::default(), true, &mut |q| {
        if q.contains(".zprofile") {
            shown = q.to_string();
            Ok(false)
        } else {
            Ok(true)
        }
    })
    .unwrap();
    assert!(
        shown.contains("is a link to") && shown.contains("dotfiles"),
        "{shown}"
    );
    assert_eq!(std::fs::read_to_string(&real).unwrap(), "# mine\n");
    let mut c = with_shell(&s, &host, "zsh");
    run(&mut c, Options::default(), true, &mut |_| Ok(true)).unwrap();
    assert!(std::fs::read_to_string(&real)
        .unwrap()
        .contains("# added by Tadpole"));
    assert!(
        std::fs::symlink_metadata(s.home.path().join(".zprofile"))
            .unwrap()
            .file_type()
            .is_symlink(),
        "still a link"
    );
}

#[test]
fn undo_removes_the_recorded_line_and_nothing_else_and_leaves_a_changed_file_alone() {
    let s = scratch();
    let host = Fake::good();
    std::fs::write(s.home.path().join(".zprofile"), "export A=1\n").unwrap();
    let mut c = with_shell(&s, &host, "zsh");
    c.flags.add_path_line = true;
    setup_run(&mut c, yes());
    // The user adds more below it.
    let file = s.home.path().join(".zprofile");
    let mut text = std::fs::read_to_string(&file).unwrap();
    text.push_str("alias g=git\n");
    std::fs::write(&file, &text).unwrap();
    let msg = path_line::PathLine.undo(&mut c).unwrap();
    assert!(msg.contains("removed"), "{msg}");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "export A=1\nalias g=git\n"
    );
    assert!(c.manifest.path_line.is_none());

    // The user edited the line: undo says so and leaves the file alone.
    let mut c = with_shell(&s, &host, "zsh");
    c.flags.add_path_line = true;
    setup_run(&mut c, yes());
    let edited = std::fs::read_to_string(&file)
        .unwrap()
        .replace("# added by Tadpole", "# mine now");
    std::fs::write(&file, &edited).unwrap();
    let msg = path_line::PathLine.undo(&mut c).unwrap();
    assert!(msg.contains("left") && msg.contains("alone"), "{msg}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);
    assert!(
        c.manifest.path_line.is_some(),
        "still recorded: nothing was removed"
    );
}

// ---- service and login agents (#336) -------------------------------------------------------------

#[test]
fn the_service_starts_now_by_default_from_the_installed_copy_and_no_agent_is_made_without_consent()
{
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    let out = setup_run(&mut c, yes());
    let daemon = s.home.path().join(".tadpole/bin/tadpoled");
    assert_eq!(status_of(&out, "service"), "done", "{}", out.text);
    assert_eq!(status_of(&out, "service-login"), "skipped");
    assert!(detail_of(&out, "service-login").contains("--login-service"));
    assert_eq!(
        *host.calls.borrow(),
        [format!("start_plain {}", daemon.display())]
    );
    // Already answering: nothing to do.
    let mut c = ctx(&s, &host);
    assert_eq!(
        status_of(&setup_run(&mut c, yes()), "service"),
        "already_done"
    );
}

#[test]
fn the_login_agent_runs_the_installed_copy_and_stops_a_manual_service_first() {
    let s = scratch();
    let host = Fake::good();
    host.manual.set(true);
    host.answers.set(true);
    let mut c = ctx(&s, &host);
    c.flags.login_service = true;
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    let daemon = s.home.path().join(".tadpole/bin/tadpoled");
    let calls = host.calls.borrow().clone();
    assert_eq!(
        calls,
        [
            "stop_manual".to_string(),
            format!("install_agent {}", daemon.display())
        ],
        "stopped first, then installed"
    );
    assert!(
        !calls
            .iter()
            .any(|c| c.contains(".app") || c.contains("target")),
        "never a bundle or target path"
    );
    let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    assert_eq!(
        m.agents
            .iter()
            .map(|a| a.label.as_str())
            .collect::<Vec<_>>(),
        ["io.github.dills122.tadpole.service"]
    );
    // Again: nothing to do.
    let mut c = ctx(&s, &host);
    c.flags.login_service = true;
    assert_eq!(
        status_of(&setup_run(&mut c, yes()), "service-login"),
        "already_done"
    );
}

#[test]
fn an_agent_that_runs_another_program_is_replaced_by_the_installed_copy() {
    let s = scratch();
    let host = Fake::good();
    *host.agent.borrow_mut() = Some(PathBuf::from(
        "/Applications/Tadpole.app/Contents/Helpers/tadpoled",
    ));
    let mut c = ctx(&s, &host);
    c.flags.login_service = true;
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "service-login"), "done", "{}", out.text);
    assert!(host.agent_runs(&s.home.path().join(".tadpole/bin/tadpoled")));
}

#[test]
fn no_service_leaves_both_service_steps_out_and_asking_in_a_terminal_can_say_no() {
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    c.flags.no_service = true;
    c.flags.login_service = true;
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "service"), "skipped");
    assert_eq!(status_of(&out, "service-login"), "skipped");
    assert!(host.calls.borrow().is_empty());

    // In a terminal each agent is asked about, with the file it would write; a no skips it.
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    let mut questions = Vec::new();
    let out = run(&mut c, Options::default(), true, &mut |q| {
        questions.push(q.to_string());
        Ok(q.starts_with("Make these"))
    })
    .unwrap();
    assert_eq!(status_of(&out, "service-login"), "skipped");
    assert!(
        questions
            .iter()
            .any(|q| q.contains("at every login") && q.contains("~/.tadpole/bin/tadpoled")),
        "{questions:?}"
    );
    assert!(!host.agent_runs(&s.home.path().join(".tadpole/bin/tadpoled")));
}

// ---- the app and its login agent (#341) -------------------------------------------------------

#[test]
fn the_app_path_comes_from_the_bundle_this_program_runs_in_and_is_recorded() {
    let s = scratch();
    let host = Fake::good();
    let app = s.home.path().join("Applications/Tadpole.app");
    let helpers = app.join("Contents/Helpers");
    std::fs::create_dir_all(&helpers).unwrap();
    for name in ["tadpole", "tadpoled", "tadpole-git-shim"] {
        executable(&helpers.join(name), "#!/bin/sh\n");
    }
    let mut c = ctx(&s, &host);
    c.exe_dir = Some(helpers);
    c.flags.login_app = true;
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "app"), "done", "{}", out.text);
    assert_eq!(status_of(&out, "app-login"), "done", "{}", out.text);
    assert!(host
        .calls
        .borrow()
        .contains(&format!("install_app_login {}", app.display())));
    let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    assert_eq!(m.app_path.as_deref(), Some(&*app.display().to_string()));
    assert!(m
        .agents
        .iter()
        .any(|a| a.label == "io.github.dills122.tadpole.app"));
}

#[test]
fn without_an_app_the_app_steps_are_skipped_and_a_wrong_app_flag_is_refused() {
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    c.flags.login_app = true;
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "app"), "skipped");
    assert_eq!(status_of(&out, "app-login"), "skipped");
    assert!(detail_of(&out, "app").contains("--app"));

    let mut c = ctx(&s, &host);
    c.flags.app = Some("/nowhere/Tadpole.app".into());
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert!(out.text.contains("/nowhere/Tadpole.app"), "{}", out.text);
}

#[test]
fn the_app_login_asks_before_it_runs_when_there_is_no_flag() {
    let s = scratch();
    let host = Fake::good();
    let app = s.home.path().join("Tadpole.app");
    std::fs::create_dir_all(&app).unwrap();
    let mut c = ctx(&s, &host);
    c.flags.app = Some(app.display().to_string());
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "app-login"), "skipped");
    assert!(detail_of(&out, "app-login").contains("--login-app"));
    assert!(host.app_login.borrow().is_none());
}

// ---- the real service wiring, on a fake launchctl ---------------------------------------------

#[test]
fn the_real_wiring_writes_an_agent_that_runs_the_installed_copy_not_the_bundle() {
    use crate::launchd::testing::{env_in, FakeHost};
    use crate::launchd::SERVICE_LABEL;
    // A short home: the service socket path has a length limit.
    let home = tempfile::Builder::new()
        .prefix("t")
        .tempdir_in("/tmp")
        .unwrap();
    let installed = home.path().join(".tadpole/bin/tadpoled");
    std::fs::create_dir_all(installed.parent().unwrap()).unwrap();
    executable(&installed, "#!/bin/sh\n");
    let bundle = home
        .path()
        .join("Applications/Tadpole.app/Contents/Helpers/tadpoled");
    std::fs::create_dir_all(bundle.parent().unwrap()).unwrap();
    executable(&bundle, "#!/bin/sh\n");

    let host = FakeHost::default();
    let env = env_in(home.path(), &host);
    let services = RealServices { env: &env };
    assert!(!services.agent_runs(&installed));
    services.install_agent(&installed).unwrap();
    let plist = std::fs::read_to_string(env.plist_path(SERVICE_LABEL).unwrap()).unwrap();
    assert!(plist.contains(&installed.display().to_string()), "{plist}");
    assert!(
        !plist.contains("Tadpole.app") && !plist.contains("/target/"),
        "{plist}"
    );
    assert!(
        services.agent_runs(&installed),
        "loaded and recording the installed copy"
    );
    assert!(
        !services.agent_runs(&bundle),
        "an agent for another program is not 'running'"
    );
    // The agent is loaded through launchd, in the user's own domain.
    assert!(
        host.calls()
            .iter()
            .any(|c| c.starts_with("bootstrap gui/501 ")),
        "{:?}",
        host.calls()
    );
    // Undo goes through the same command.
    services.uninstall_agent().unwrap();
    assert!(!services.agent_runs(&installed));
}

#[test]
fn a_repeat_run_from_the_installed_program_is_done_not_refused() {
    // Review of #408: after the first run, a plain `tadpole setup` runs from ~/.tadpole/bin,
    // which holds `tadpole` and `tadpoled` but no shim. The shim already installed is the source.
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    assert_eq!(setup_run(&mut c, yes()).code, exit::OK);
    let mut c = ctx(&s, &host);
    c.exe_dir = Some(s.home.path().join(".tadpole/bin"));
    let again = setup_run(&mut c, yes());
    assert_eq!(again.code, exit::OK, "{}", again.text);
    assert_eq!(status_of(&again, "binaries"), "already_done");
    assert_eq!(status_of(&again, "shim"), "already_done");
    assert!(again.text.contains("Nothing to do"), "{}", again.text);
    // Adding something later from the installed program works too.
    let mut c = ctx(&s, &host);
    c.exe_dir = Some(s.home.path().join(".tadpole/bin"));
    c.flags.login_service = true;
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(status_of(&out, "service-login"), "done");
    // A shim that setup did not place (no matching record) is never used as the source.
    std::fs::write(
        s.home.path().join(".tadpole/shimbin/git"),
        "#!/bin/sh\n# changed by hand\n",
    )
    .unwrap();
    let mut c = ctx(&s, &host);
    c.exe_dir = Some(s.home.path().join(".tadpole/bin"));
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
}

// ---- enrol, self-test, doctor and what-now (#338) ----------------------------------------------

fn repo_dir(s: &Scratch, name: &str) -> PathBuf {
    s.home.path().join(name)
}

#[test]
fn the_preview_is_read_only_works_with_the_service_down_and_says_what_it_found() {
    let s = scratch();
    let host = Fake::good();
    host.service_up.set(false);
    let root = repo_dir(&s, "acme");
    let mut f = facts(&root);
    f.submodules = true;
    f.filters = true;
    f.hooks = vec!["post-checkout".into()];
    host.repos.borrow_mut().push(f);
    let mut c = ctx(&s, &host);
    c.flags.repos = vec![root.display().to_string()];
    let out = run(
        &mut c,
        Options {
            dry_run: true,
            yes: false,
        },
        false,
        &mut no_questions(),
    )
    .unwrap();
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(status_of(&out, "enrol"), "would_do");
    let d = detail_of(&out, "enrol");
    for needle in [
        "APFS, 120 GB free",
        "3 already there",
        "not managed by Tadpole",
        "submodules:  yes",
        "plain Git",
        "post-checkout",
    ] {
        assert!(d.contains(needle), "{needle}: {d}");
    }
    assert!(
        host.calls.borrow().is_empty(),
        "a preview enrols nothing: {:?}",
        host.calls.borrow()
    );
    assert!(!s.home.path().join(".tadpole").exists());
}

#[test]
fn a_repository_on_a_disk_that_is_not_apfs_is_refused_before_anything_is_enrolled() {
    let s = scratch();
    let host = Fake::good();
    let root = repo_dir(&s, "acme");
    let mut f = facts(&root);
    f.apfs = Ok(false);
    host.repos.borrow_mut().push(f);
    let mut c = ctx(&s, &host);
    c.flags.repos = vec![root.display().to_string()];
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert!(
        detail_of(&out, "enrol").contains("not on an APFS disk"),
        "{}",
        out.text
    );
    assert!(host.calls.borrow().is_empty());
    assert!(
        !s.home.path().join(".tadpole").exists(),
        "refused before the first write"
    );
    // A folder that is not a repository at all is refused too, naming it.
    let mut c = ctx(&s, &host);
    c.flags.repos = vec!["/nowhere/at/all".into()];
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::REFUSED);
    assert!(
        detail_of(&out, "enrol").contains("/nowhere/at/all"),
        "{}",
        out.text
    );
}

#[test]
fn a_named_repository_is_enrolled_recorded_and_not_enrolled_twice() {
    let s = scratch();
    let host = Fake::good();
    let root = repo_dir(&s, "acme");
    host.repos.borrow_mut().push(facts(&root));
    let mut c = ctx(&s, &host);
    c.flags.repos = vec![root.display().to_string()];
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "enrol"), "done", "{}", out.text);
    assert_eq!(
        *host.calls.borrow().last().unwrap(),
        format!("enroll {}", root.display())
    );
    let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    assert_eq!(m.repos, [root.display().to_string()]);
    let before = host.calls.borrow().len();
    let mut c = ctx(&s, &host);
    c.flags.repos = vec![root.display().to_string()];
    let again = setup_run(&mut c, yes());
    assert_eq!(status_of(&again, "enrol"), "already_done");
    assert_eq!(host.calls.borrow().len(), before, "nothing enrolled again");
}

#[test]
fn a_repository_the_user_had_already_enrolled_is_not_claimed_by_setup() {
    let s = scratch();
    let host = Fake::good();
    let root = repo_dir(&s, "acme");
    host.repos.borrow_mut().push(facts(&root));
    host.enrolled.borrow_mut().push(root.join(".git"));
    let mut c = ctx(&s, &host);
    c.flags.repos = vec![root.display().to_string()];
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "enrol"), "already_done");
    let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    assert!(
        m.repos.is_empty(),
        "uninstall must never purge what setup did not enrol"
    );
}

#[test]
fn the_repository_you_stand_in_is_asked_about_never_assumed_and_never_searched_for() {
    let s = scratch();
    let host = Fake::good();
    let root = repo_dir(&s, "acme");
    host.repos.borrow_mut().push(facts(&root));
    // With `--yes` or no terminal: not enrolled, and the note says how.
    let mut c = ctx(&s, &host);
    c.cwd = Some(root.clone());
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "enrol"), "skipped");
    assert!(detail_of(&out, "enrol").contains("--repo"));
    assert!(host.calls.borrow().iter().all(|c| !c.starts_with("enroll")));
    // In a terminal it shows the preview and asks; a no leaves it alone, a yes enrols.
    let mut asked = String::new();
    let mut c = ctx(&s, &host);
    c.cwd = Some(root.clone());
    run(&mut c, Options::default(), true, &mut |q| {
        if q.contains("Put this repository under Tadpole") {
            asked = q.to_string();
            Ok(false)
        } else {
            Ok(true)
        }
    })
    .unwrap();
    assert!(
        asked.contains("3 already there") && asked.contains(&root.display().to_string()),
        "{asked}"
    );
    assert!(host.calls.borrow().iter().all(|c| !c.starts_with("enroll")));
    let mut c = ctx(&s, &host);
    c.cwd = Some(root.clone());
    run(&mut c, Options::default(), true, &mut |_| Ok(true)).unwrap();
    assert!(host.calls.borrow().iter().any(|c| c.starts_with("enroll")));
    // Standing in a folder that is not a repository is not an error: nothing chosen.
    let mut c = ctx(&s, &host);
    c.cwd = Some(s.bin.path().to_path_buf());
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "enrol"), "skipped");
    assert_eq!(out.code, exit::OK);
}

#[test]
fn enrolling_with_the_service_down_stops_with_how_to_start_it() {
    let s = scratch();
    let host = Fake::good();
    let root = repo_dir(&s, "acme");
    host.repos.borrow_mut().push(facts(&root));
    host.service_up.set(false);
    let mut c = ctx(&s, &host);
    c.flags.repos = vec![root.display().to_string()];
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert_eq!(status_of(&out, "enrol"), "failed");
    assert!(out.text.contains("tadpole service start"), "{}", out.text);
    let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    assert!(m.repos.is_empty(), "a failed step is not recorded");
}

#[test]
fn undoing_the_enrol_step_releases_only_what_setup_enrolled_and_deletes_nothing() {
    let s = scratch();
    let host = Fake::good();
    let root = repo_dir(&s, "acme");
    host.repos.borrow_mut().push(facts(&root));
    let mut c = ctx(&s, &host);
    c.flags.repos = vec![root.display().to_string()];
    setup_run(&mut c, yes());
    enrol::Enrol.undo(&mut c).unwrap();
    assert_eq!(
        *host.calls.borrow().last().unwrap(),
        format!("release {} purge=false", root.display())
    );
    assert!(host.enrolled.borrow().is_empty());
    assert!(c.manifest.repos.is_empty());
}

#[test]
fn the_self_test_runs_only_when_asked_for_and_a_failure_says_what_to_do() {
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "selftest"), "skipped");
    assert!(detail_of(&out, "selftest").contains("--self-test"));
    assert!(!host.calls.borrow().iter().any(|c| c == "selftest"));
    // Asked for: it runs.
    let mut c = ctx(&s, &host);
    c.flags.self_test = true;
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "selftest"), "done", "{}", out.text);
    assert!(host.calls.borrow().iter().any(|c| c == "selftest"));
    // A failing self-test stops the run and points at doctor.
    *host.selftest.borrow_mut() = Err("the shim said nothing".into());
    let mut c = ctx(&s, &host);
    c.flags.self_test = true;
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::FAILURE);
    assert!(
        out.text.contains("the shim said nothing") && out.text.contains("tadpole doctor"),
        "{}",
        out.text
    );
    // Without the service there is nothing to test.
    let mut c = ctx(&s, &host);
    c.flags.self_test = true;
    c.flags.no_service = true;
    assert_eq!(status_of(&setup_run(&mut c, yes()), "selftest"), "skipped");
}

#[test]
fn doctor_is_shown_whatever_it_says_and_what_now_fits_one_screen() {
    let s = scratch();
    let host = Fake::good();
    *host.doctor.borrow_mut() = ("  shim first on PATH: warn".into(), 5);
    let mut c = ctx(&s, &host);
    let out = setup_run(&mut c, yes());
    assert!(
        out.text.contains("Doctor:") && out.text.contains("shim first on PATH: warn"),
        "{}",
        out.text
    );
    assert!(
        out.text.contains("found something to look at"),
        "{}",
        out.text
    );
    assert_eq!(out.json["doctor"]["exit_code"], 5);
    assert_eq!(out.code, exit::OK, "setup's own steps went through");
    assert!(out.text.contains("What now:"));
    // A dry run runs no doctor.
    let mut c = ctx(&s, &host);
    let dry = run(
        &mut c,
        Options {
            dry_run: true,
            yes: false,
        },
        false,
        &mut no_questions(),
    )
    .unwrap();
    assert!(!dry.text.contains("Doctor:"));

    for added in [true, false] {
        let lines = enrol::what_now(added);
        assert!(lines.len() <= 8, "one screen: {}", lines.len());
        let all = lines.join("\n");
        for needle in [
            "tadpole inventory",
            "tadpole pause",
            "tadpole uninstall",
            "tadpole doctor",
        ] {
            assert!(all.contains(needle), "{needle}");
        }
        assert!(lines.iter().all(|l| l.len() < 130), "short lines");
    }
}

// ---- the throwaway run, with real Git and a fake service ---------------------------------------

#[derive(Default)]
struct FakeService {
    enrolled: RefCell<Vec<PathBuf>>,
    calls: RefCell<Vec<String>>,
    fail_enroll: Cell<bool>,
    fail_release: Cell<bool>,
}

impl SelfTestService for FakeService {
    fn enroll(&self, repo: &Path) -> Result<(), String> {
        self.calls.borrow_mut().push("enroll".into());
        if self.fail_enroll.get() {
            return Err("the service said no".into());
        }
        self.enrolled.borrow_mut().push(repo.to_path_buf());
        Ok(())
    }
    fn release_purge(&self, repo: &Path) -> Result<(), String> {
        self.calls.borrow_mut().push("release_purge".into());
        if self.fail_release.get() {
            return Err("busy".into());
        }
        self.enrolled.borrow_mut().retain(|r| r != repo);
        Ok(())
    }
    fn is_enrolled(&self, repo: &Path) -> Option<bool> {
        Some(self.enrolled.borrow().iter().any(|r| r == repo))
    }
}

fn real_git() -> PathBuf {
    [
        "/usr/bin/git",
        "/opt/homebrew/bin/git",
        "/usr/local/bin/git",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
    .expect("a real Git for the self-test")
}

/// A stand-in shim: makes the worktree folder and prints the explain line, or does not.
fn stub_shim(dir: &Path, explain: bool, succeed: bool) -> PathBuf {
    let shim = dir.join("shim");
    let line = if explain {
        "echo 'tadpole-shim: created through the clone backend (stub)' >&2\n"
    } else {
        ""
    };
    let code = if succeed {
        "exit 0"
    } else {
        "echo 'boom' >&2; exit 1"
    };
    executable(&shim, &format!("#!/bin/sh\nmkdir -p ../wt\n{line}{code}\n"));
    shim
}

fn only_entries(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn the_self_test_leaves_no_repository_worktree_or_registry_entry_behind() {
    let tmp = tempfile::tempdir().unwrap();
    let shim_dir = tempfile::tempdir().unwrap();
    // Passing run.
    let svc = FakeService::default();
    let shim = stub_shim(shim_dir.path(), true, true);
    let done = enrol::selftest_with(tmp.path(), &real_git(), &shim, &svc).unwrap();
    assert!(done.contains("by cloning"), "{done}");
    assert_eq!(*svc.calls.borrow(), ["enroll", "release_purge"]);
    assert!(svc.enrolled.borrow().is_empty(), "no registry entry left");
    assert!(
        only_entries(tmp.path()).is_empty(),
        "no repository or worktree left: {:?}",
        only_entries(tmp.path())
    );

    // The shim does not take the cloning path: a failure, and still nothing left.
    let svc = FakeService::default();
    let shim = stub_shim(shim_dir.path(), false, true);
    let err = enrol::selftest_with(tmp.path(), &real_git(), &shim, &svc).unwrap_err();
    assert!(err.contains("not made by cloning"), "{err}");
    assert_eq!(
        *svc.calls.borrow(),
        ["enroll", "release_purge"],
        "released even though it failed"
    );
    assert!(svc.enrolled.borrow().is_empty());
    assert!(only_entries(tmp.path()).is_empty());

    // The shim itself fails.
    let svc = FakeService::default();
    let shim = stub_shim(shim_dir.path(), true, false);
    let err = enrol::selftest_with(tmp.path(), &real_git(), &shim, &svc).unwrap_err();
    assert!(err.contains("boom"), "{err}");
    assert!(svc.enrolled.borrow().is_empty());
    assert!(only_entries(tmp.path()).is_empty());

    // Enrolling fails: nothing to release, nothing left.
    let svc = FakeService::default();
    svc.fail_enroll.set(true);
    let shim = stub_shim(shim_dir.path(), true, true);
    let err = enrol::selftest_with(tmp.path(), &real_git(), &shim, &svc).unwrap_err();
    assert!(err.contains("could not enrol"), "{err}");
    assert_eq!(*svc.calls.borrow(), ["enroll"]);
    assert!(only_entries(tmp.path()).is_empty());

    // Releasing fails: reported, the folder is still deleted.
    let svc = FakeService::default();
    svc.fail_release.set(true);
    let err = enrol::selftest_with(tmp.path(), &real_git(), &shim, &svc).unwrap_err();
    assert!(err.contains("could not be released"), "{err}");
    assert!(only_entries(tmp.path()).is_empty());
}

#[test]
fn standing_in_a_repository_on_another_kind_of_disk_does_not_block_the_install() {
    // Review of #421: the disk refusal is for a repository the user named, not for the folder
    // setup merely happened to be started in.
    let s = scratch();
    let host = Fake::good();
    let root = repo_dir(&s, "acme");
    let mut f = facts(&root);
    f.apfs = Ok(false);
    host.repos.borrow_mut().push(f);
    let mut c = ctx(&s, &host);
    c.cwd = Some(root.clone());
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(status_of(&out, "enrol"), "skipped");
    assert_eq!(
        status_of(&out, "binaries"),
        "done",
        "the rest of setup carried on"
    );
    // Same when the disk cannot be read.
    let host = Fake::good();
    let mut f = facts(&root);
    f.apfs = Err("no answer".into());
    host.repos.borrow_mut().push(f);
    let s = scratch();
    let mut c = ctx(&s, &host);
    c.cwd = Some(root.clone());
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(status_of(&out, "enrol"), "skipped");
    // Named with `--repo`, both are still refused before anything is enrolled.
    let mut c = ctx(&s, &host);
    c.flags.repos = vec![root.display().to_string()];
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
}

// ---- upgrade and rollback (#340) -------------------------------------------------------------------

/// Run setup as version `v`, with `src` as the folder the programs come from.
fn run_as(s: &Scratch, host: &Fake, v: &'static str, flags: Flags, opts: Options) -> Output {
    let mut c = ctx(s, host);
    c.version = v;
    c.flags = flags;
    setup_run(&mut c, opts)
}

/// A new build in the source folder: different bytes, same names.
fn new_build(s: &Scratch, tag: &str) {
    for name in ["tadpole", "tadpoled", "tadpole-git-shim"] {
        executable(
            &s.src.path().join(name),
            &format!("#!/bin/sh\n# {name} {tag}\n"),
        );
    }
}

fn state_dir_of(s: &Scratch) -> PathBuf {
    s.home.path().join("Library/Application Support/Tadpole")
}

fn put_state(s: &Scratch) {
    let dir = state_dir_of(s);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("registry.db"), "registry v1").unwrap();
    std::fs::write(dir.join("installed_at"), "2026-12-01T00:00:00Z").unwrap();
    std::fs::write(dir.join("tadpole.sock"), "").unwrap();
    std::fs::write(dir.join("tadpoled.pid"), "1234").unwrap();
}

fn snap(repos: u64, worktrees: u64) -> Snapshot {
    Snapshot {
        repos: Some(repos),
        worktrees: Some(worktrees),
        installed_at: Some("2026-12-01T00:00:00Z".into()),
        markers: [("/r/.git/tadpole/enabled".to_string(), "aa".to_string())].into(),
    }
}

fn names_in(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

fn bytes(p: &Path) -> Vec<u8> {
    std::fs::read(p).unwrap()
}

#[test]
fn an_upgrade_stops_the_service_keeps_one_previous_version_replaces_and_verifies() {
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    *host.snapshot.borrow_mut() = Some(snap(2, 7));
    assert_eq!(
        run_as(&s, &host, "1.2.3", Flags::default(), yes()).code,
        exit::OK
    );
    let tad = s.home.path().join(".tadpole");
    let old_tadpole = bytes(&tad.join("bin/tadpole"));
    let old_shim = bytes(&tad.join("shimbin/git"));
    let old_conf = bytes(&tad.join("shimbin/git-shim.conf"));
    assert!(host.answers.get(), "the first install started the service");
    host.calls.borrow_mut().clear();

    new_build(&s, "v2");
    *host.watch.borrow_mut() = Some(tad.join("bin/tadpole"));
    let out = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(
        host.seen_at_stop.borrow().as_deref(),
        Some(&old_tadpole[..]),
        "the service is stopped BEFORE the programs are replaced"
    );
    assert_eq!(status_of(&out, "upgrade-prep"), "done", "{}", out.text);
    assert_eq!(status_of(&out, "upgrade-verify"), "done", "{}", out.text);
    // Stopped BEFORE anything was replaced, started after.
    let calls = host.calls.borrow().clone();
    let stop = calls
        .iter()
        .position(|c| c == "stop_service")
        .expect("stopped");
    let start = calls
        .iter()
        .position(|c| c.starts_with("start_plain"))
        .expect("started");
    assert!(stop < start, "{calls:?}");
    // The old version is kept whole: programs, shim, config, and a copy of the state files.
    let prev = tad.join("previous/1.2.3");
    assert_eq!(bytes(&prev.join("bin/tadpole")), old_tadpole);
    assert_eq!(bytes(&prev.join("shimbin/git")), old_shim);
    assert_eq!(bytes(&prev.join("shimbin/git-shim.conf")), old_conf);
    assert_eq!(bytes(&prev.join("state/registry.db")), b"registry v1");
    assert!(!prev.join("state/tadpole.sock").exists() && !prev.join("state/tadpoled.pid").exists());
    // The new programs are in place, the pinned Git is the same, the state is untouched.
    assert_ne!(bytes(&tad.join("bin/tadpole")), old_tadpole);
    assert_eq!(
        bytes(&tad.join("shimbin/git-shim.conf")),
        old_conf,
        "the pin was kept"
    );
    assert_eq!(bytes(&state_dir_of(&s).join("registry.db")), b"registry v1");
    assert_eq!(
        bytes(&state_dir_of(&s).join("installed_at")),
        b"2026-12-01T00:00:00Z"
    );
    let m = Manifest::load(&tad.join("install.json")).unwrap().unwrap();
    assert_eq!(m.version, "1.3.0");
    // Everything that was recorded matches what is on disk.
    for f in &m.files {
        assert_eq!(sha_file(Path::new(&f.path)), f.sha256, "{}", f.path);
    }
}

#[test]
fn a_later_upgrade_keeps_only_one_previous_version() {
    let s = scratch();
    let host = Fake::good();
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    run_as(&s, &host, "1.3.0", Flags::default(), yes());
    new_build(&s, "v3");
    let out = run_as(&s, &host, "1.4.0", Flags::default(), yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    let kept = names_in(&s.home.path().join(".tadpole/previous"));
    assert_eq!(kept, ["1.3.0"], "only the version just replaced is kept");
}

fn before_record(s: &Scratch, version: &str) -> serde_json::Value {
    let text = std::fs::read_to_string(
        s.home
            .path()
            .join(".tadpole/previous")
            .join(version)
            .join("before.json"),
    )
    .unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn upgrades_without_the_service_keep_the_version_just_replaced() {
    // Audit C F8: an upgrade run with --no-service left the record unverified and
    // install.json at the old version, so the next upgrade kept the version before
    // that and `--rollback` went two versions back.
    let s = scratch();
    let host = Fake::good();
    let no_service = Flags {
        no_service: true,
        ..Flags::default()
    };
    let tad = s.home.path().join(".tadpole");
    run_as(&s, &host, "1.2.3", no_service.clone(), yes());
    new_build(&s, "v2");
    let out = run_as(&s, &host, "1.3.0", no_service.clone(), yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(status_of(&out, "upgrade-verify"), "done", "{}", out.text);
    assert!(
        detail_of(&out, "upgrade-verify").contains("not checked"),
        "{}",
        out.text
    );
    assert_eq!(before_record(&s, "1.2.3")["verified"], "skipped");
    let m = Manifest::load(&tad.join("install.json")).unwrap().unwrap();
    assert_eq!(m.version, "1.3.0");
    let v2 = bytes(&tad.join("bin/tadpole"));

    new_build(&s, "v3");
    let out = run_as(&s, &host, "1.4.0", no_service.clone(), yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert!(
        !detail_of(&out, "upgrade-prep").contains("interrupted"),
        "{}",
        out.text
    );
    assert_eq!(names_in(&tad.join("previous")), ["1.3.0"]);
    assert_eq!(bytes(&tad.join("previous/1.3.0/bin/tadpole")), v2);

    // A run that upgrades nothing leaves a skipped record as it is.
    let out = run_as(&s, &host, "1.4.0", no_service, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(before_record(&s, "1.3.0")["verified"], "skipped");
}

#[test]
fn no_service_never_turns_a_failed_check_into_a_skipped_one() {
    let s = scratch();
    let host = Fake::good();
    *host.snapshot.borrow_mut() = Some(snap(2, 7));
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    *host.snapshot_after_stop.borrow_mut() = Some(snap(2, 6));
    let out = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(status_of(&out, "upgrade-verify"), "failed", "{}", out.text);
    // The same build again, without the service: nothing to check, nothing recorded.
    let flags = Flags {
        no_service: true,
        ..Flags::default()
    };
    let out = run_as(&s, &host, "1.3.0", flags, yes());
    assert_eq!(status_of(&out, "upgrade-verify"), "skipped", "{}", out.text);
    assert_eq!(before_record(&s, "1.2.3")["verified"], false);
    let tad = s.home.path().join(".tadpole");
    let m = Manifest::load(&tad.join("install.json")).unwrap().unwrap();
    assert_eq!(m.version, "1.2.3");
}

#[test]
fn the_record_moves_forward_before_the_upgrade_is_marked_checked() {
    // Audit C F13: `verified=true` was written before install.json moved to the new
    // version; a stop between the two left the old version in install.json for good, and
    // the next upgrade kept the new programs under the old version's name.
    let s = scratch();
    let host = Fake::good();
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    let tad = s.home.path().join(".tadpole");
    new_build(&s, "v2");
    // install.json cannot be written once the check has started.
    *host.lock_at_doctor.borrow_mut() = Some(tad.clone());
    let out = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    std::fs::set_permissions(&tad, std::fs::Permissions::from_mode(0o755)).unwrap();
    *host.lock_at_doctor.borrow_mut() = None;
    if out.code == exit::OK {
        return; // running as a user who ignores modes (root): nothing to prove
    }
    assert_eq!(status_of(&out, "upgrade-verify"), "failed", "{}", out.text);
    assert_eq!(
        before_record(&s, "1.2.3")["verified"],
        false,
        "not marked checked while install.json still names 1.2.3"
    );
    let m = Manifest::load(&tad.join("install.json")).unwrap().unwrap();
    assert_eq!(m.version, "1.2.3");
    // The rerun finishes the check, and the next upgrade keeps 1.3.0 under its own name.
    let out = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(status_of(&out, "upgrade-verify"), "done", "{}", out.text);
    assert_eq!(before_record(&s, "1.2.3")["verified"], true);
    let v2 = bytes(&tad.join("bin/tadpole"));
    new_build(&s, "v3");
    let out = run_as(&s, &host, "1.4.0", Flags::default(), yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(names_in(&tad.join("previous")), ["1.3.0"]);
    assert_eq!(bytes(&tad.join("previous/1.3.0/bin/tadpole")), v2);
}

#[test]
fn two_kept_versions_make_rollback_and_the_next_upgrade_refuse_rather_than_guess() {
    // Audit C F13: `find_previous` took whichever folder `read_dir` gave first.
    let s = scratch();
    let host = Fake::good();
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    run_as(&s, &host, "1.3.0", Flags::default(), yes());
    let prev = s.home.path().join(".tadpole/previous");
    // A copy the person made by hand, record and all.
    let copy = prev.join("1.2.3 copy");
    std::fs::create_dir_all(copy.join("bin")).unwrap();
    std::fs::copy(prev.join("1.2.3/before.json"), copy.join("before.json")).unwrap();
    std::fs::copy(prev.join("1.2.3/bin/tadpole"), copy.join("bin/tadpole")).unwrap();

    let mut c = ctx(&s, &host);
    c.version = "1.3.0";
    c.flags.rollback = true;
    let back = setup_run(&mut c, yes());
    assert_eq!(back.code, exit::REFUSED, "{}", back.text);
    assert!(
        back.text.contains("1.2.3 copy") && back.text.contains("Nothing was changed"),
        "{}",
        back.text
    );

    new_build(&s, "v3");
    let out = run_as(&s, &host, "1.4.0", Flags::default(), yes());
    assert_eq!(status_of(&out, "upgrade-prep"), "refused", "{}", out.text);
    assert!(copy.join("before.json").exists() && prev.join("1.2.3/before.json").exists());
}

#[test]
fn programs_that_are_the_same_are_not_an_upgrade() {
    let s = scratch();
    let host = Fake::good();
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    let again = run_as(&s, &host, "1.2.3", Flags::default(), yes());
    assert_eq!(status_of(&again, "upgrade-prep"), "ok");
    assert_eq!(status_of(&again, "upgrade-verify"), "ok");
    assert!(!s.home.path().join(".tadpole/previous").exists());
    assert!(again.text.contains("Nothing to do"), "{}", again.text);
}

#[test]
fn an_upgrade_is_refused_before_anything_is_stopped_while_a_creation_is_unfinished() {
    let s = scratch();
    let host = Fake::good();
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    host.calls.borrow_mut().clear();
    new_build(&s, "v2");
    *host.freeze.borrow_mut() = vec!["a worktree creation in acme did not finish".into()];
    let before = bytes(&s.home.path().join(".tadpole/bin/tadpole"));
    let out = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert!(
        out.text.contains("did not finish") && out.text.contains("Nothing was changed"),
        "{}",
        out.text
    );
    assert!(
        host.calls.borrow().is_empty(),
        "nothing was stopped: {:?}",
        host.calls.borrow()
    );
    assert_eq!(bytes(&s.home.path().join(".tadpole/bin/tadpole")), before);
    assert!(!s.home.path().join(".tadpole/previous").exists());
}

#[test]
fn a_failed_check_stops_with_the_rollback_command_and_rollback_puts_the_old_version_back() {
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    *host.snapshot.borrow_mut() = Some(snap(2, 7));
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    let tad = s.home.path().join(".tadpole");
    let old_tadpole = bytes(&tad.join("bin/tadpole"));
    let old_shim = bytes(&tad.join("shimbin/git"));
    new_build(&s, "v2");
    // After the upgrade the new service sees one worktree fewer than before.
    *host.snapshot_after_stop.borrow_mut() = Some(snap(2, 6));
    let out = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert!(
        out.text.contains("tadpole setup --rollback"),
        "{}",
        out.text
    );
    assert!(
        out.text.contains("number of worktrees was 7 and is now 6"),
        "{}",
        out.text
    );
    assert_eq!(status_of(&out, "upgrade-verify"), "failed");
    let m = Manifest::load(&tad.join("install.json")).unwrap().unwrap();
    assert_eq!(
        m.version, "1.2.3",
        "an unverified upgrade is not recorded as done"
    );

    // The way back.
    host.calls.borrow_mut().clear();
    let mut c = ctx(&s, &host);
    c.version = "1.3.0";
    c.flags.rollback = true;
    let back = setup_run(&mut c, yes());
    assert_eq!(back.code, exit::OK, "{}", back.text);
    assert!(
        back.text.contains("Rolled back to version 1.2.3"),
        "{}",
        back.text
    );
    assert_eq!(bytes(&tad.join("bin/tadpole")), old_tadpole);
    assert_eq!(bytes(&tad.join("shimbin/git")), old_shim);
    let calls = host.calls.borrow().clone();
    assert!(
        calls.iter().any(|c| c == "stop_service")
            && calls.iter().any(|c| c.starts_with("start_plain")),
        "{calls:?}"
    );
    let m = Manifest::load(&tad.join("install.json")).unwrap().unwrap();
    assert_eq!(m.version, "1.2.3");
    for f in &m.files {
        assert_eq!(sha_file(Path::new(&f.path)), f.sha256, "{}", f.path);
    }
    assert!(host.answers.get());
}

#[test]
fn a_doctor_failure_after_the_upgrade_stops_it_too() {
    let s = scratch();
    let host = Fake::good();
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    *host.doctor_failing.borrow_mut() = vec!["registry: cannot be read".into()];
    let out = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(out.code, exit::FAILURE);
    assert!(
        out.text.contains("registry: cannot be read") && out.text.contains("--rollback"),
        "{}",
        out.text
    );
}

#[test]
fn rollback_puts_the_saved_state_back_only_when_the_old_version_cannot_start_without_it() {
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    run_as(&s, &host, "1.3.0", Flags::default(), yes());
    // The new service migrated the registry; the old programs refuse it.
    std::fs::write(
        state_dir_of(&s).join("registry.db"),
        "registry v2 (migrated)",
    )
    .unwrap();
    host.fail_next_start.set(true);
    let mut c = ctx(&s, &host);
    c.flags.rollback = true;
    let back = setup_run(&mut c, yes());
    assert_eq!(back.code, exit::OK, "{}", back.text);
    assert!(
        back.text.contains("saved state was put back"),
        "{}",
        back.text
    );
    assert_eq!(bytes(&state_dir_of(&s).join("registry.db")), b"registry v1");

    // When the old programs start fine, the state is left as it is.
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    run_as(&s, &host, "1.3.0", Flags::default(), yes());
    std::fs::write(
        state_dir_of(&s).join("registry.db"),
        "registry v2 (migrated)",
    )
    .unwrap();
    let mut c = ctx(&s, &host);
    c.flags.rollback = true;
    let back = setup_run(&mut c, yes());
    assert!(
        !back.text.contains("saved state was put back"),
        "{}",
        back.text
    );
    assert_eq!(
        bytes(&state_dir_of(&s).join("registry.db")),
        b"registry v2 (migrated)"
    );
}

#[test]
fn rollback_without_a_previous_version_or_without_consent_changes_nothing() {
    let s = scratch();
    let host = Fake::good();
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    let mut c = ctx(&s, &host);
    c.flags.rollback = true;
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert!(out.text.contains("no previous version"), "{}", out.text);

    new_build(&s, "v2");
    run_as(&s, &host, "1.3.0", Flags::default(), yes());
    let tad = s.home.path().join(".tadpole");
    let now = bytes(&tad.join("bin/tadpole"));
    host.calls.borrow_mut().clear();
    // A dry run, or no terminal and no --yes: nothing happens.
    let mut c = ctx(&s, &host);
    c.flags.rollback = true;
    let dry = run(
        &mut c,
        Options {
            dry_run: true,
            yes: false,
        },
        false,
        &mut no_questions(),
    )
    .unwrap();
    assert!(
        dry.text.contains("Roll back to version 1.2.3") && dry.text.contains("Nothing was changed"),
        "{}",
        dry.text
    );
    let err = run(&mut c, Options::default(), false, &mut no_questions()).unwrap_err();
    assert!(matches!(err, CliError::Usage(m) if m.contains("--yes")));
    assert_eq!(bytes(&tad.join("bin/tadpole")), now);
    assert!(host.calls.borrow().is_empty());
}

// ---- the saved state on rollback (#513) -------------------------------------------------------

/// Install 1.2.3 with state, upgrade to 1.3.0 (verified), and let the new service migrate the
/// registry.
fn upgraded_and_migrated(s: &Scratch, host: &Fake) {
    put_state(s);
    run_as(s, host, "1.2.3", Flags::default(), yes());
    new_build(s, "v2");
    let out = run_as(s, host, "1.3.0", Flags::default(), yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    std::fs::write(
        state_dir_of(s).join("registry.db"),
        "registry v2 (migrated)",
    )
    .unwrap();
}

fn roll_back(s: &Scratch, host: &Fake, restore_state: bool) -> Output {
    let mut c = ctx(s, host);
    c.version = "1.3.0";
    c.flags.rollback = true;
    c.flags.restore_state = restore_state;
    setup_run(&mut c, yes())
}

fn kept_at_rollback(s: &Scratch) -> PathBuf {
    s.home
        .path()
        .join(".tadpole/previous/1.2.3/state-at-rollback")
}

#[test]
fn rollback_keeps_a_copy_of_the_newer_state_before_it_puts_the_saved_one_back() {
    let s = scratch();
    let host = Fake::good();
    upgraded_and_migrated(&s, &host);
    host.fail_next_start.set(true);
    let back = roll_back(&s, &host, false);
    assert_eq!(back.code, exit::OK, "{}", back.text);
    assert!(
        back.text.contains("saved state was put back"),
        "{}",
        back.text
    );
    assert_eq!(back.json["state_restored"], json!(true));
    assert_eq!(bytes(&state_dir_of(&s).join("registry.db")), b"registry v1");
    let kept = kept_at_rollback(&s);
    assert_eq!(
        bytes(&kept.join("registry.db")),
        b"registry v2 (migrated)",
        "the newer registry is kept, not lost"
    );
    assert!(
        !kept.join("tadpole.sock").exists() && !kept.join("tadpoled.pid").exists(),
        "never the socket or the pid"
    );
    assert!(
        back.text.contains("state-at-rollback"),
        "the output says where the newer state is: {}",
        back.text
    );
}

#[test]
fn a_stale_wal_and_shm_are_not_left_beside_the_restored_registry() {
    let s = scratch();
    let host = Fake::good();
    upgraded_and_migrated(&s, &host);
    let state = state_dir_of(&s);
    std::fs::write(state.join("registry.db-wal"), "new wal frames").unwrap();
    std::fs::write(state.join("registry.db-shm"), "new shm").unwrap();
    host.fail_next_start.set(true);
    let back = roll_back(&s, &host, false);
    assert_eq!(back.code, exit::OK, "{}", back.text);
    assert_eq!(bytes(&state.join("registry.db")), b"registry v1");
    assert!(
        !state.join("registry.db-wal").exists() && !state.join("registry.db-shm").exists(),
        "the newer version's -wal/-shm must not sit beside the old registry: {:?}",
        names_in(&state)
    );
    let kept = kept_at_rollback(&s);
    assert_eq!(bytes(&kept.join("registry.db-wal")), b"new wal frames");
    assert_eq!(bytes(&kept.join("registry.db-shm")), b"new shm");
}

#[test]
fn rollback_leaves_the_state_alone_when_the_old_service_fails_for_another_reason() {
    // A slow start or any error that is not "the registry is newer" is doubt, not proof. A line
    // of the log left by an earlier start does not count either: only the last one does.
    let s = scratch();
    let host = Fake::good();
    upgraded_and_migrated(&s, &host);
    *host.start_error.borrow_mut() = "The service did not open /x/tadpole.sock within 10 seconds, so it was stopped. Its log:\n  tadpoled: registry /x/registry.db: registry schema 3 is newer than this build supports (2)\n  tadpoled: starting".into();
    host.fail_next_start.set(true);
    let back = roll_back(&s, &host, false);
    assert_eq!(back.code, exit::FAILURE, "{}", back.text);
    assert!(
        !back.text.contains("saved state was put back"),
        "{}",
        back.text
    );
    assert!(
        back.text.contains("left as it is") && back.text.contains("--restore-state"),
        "{}",
        back.text
    );
    assert_eq!(back.json["state_restored"], json!(false));
    assert_eq!(
        bytes(&state_dir_of(&s).join("registry.db")),
        b"registry v2 (migrated)"
    );
    assert!(!kept_at_rollback(&s).exists());

    // The person can then choose to put the saved state back; the newer one is kept first.
    let again = roll_back(&s, &host, true);
    assert_eq!(again.code, exit::OK, "{}", again.text);
    assert!(
        again.text.contains("saved state was put back"),
        "{}",
        again.text
    );
    assert_eq!(bytes(&state_dir_of(&s).join("registry.db")), b"registry v1");
    assert_eq!(
        bytes(&kept_at_rollback(&s).join("registry.db")),
        b"registry v2 (migrated)"
    );
    let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    assert_eq!(m.version, "1.2.3");
}

#[test]
fn a_restore_that_cannot_write_says_so_keeps_the_live_registry_and_stops() {
    let s = scratch();
    let host = Fake::good();
    upgraded_and_migrated(&s, &host);
    host.fail_next_start.set(true);
    let state = state_dir_of(&s);
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o500)).unwrap();
    let root = std::fs::write(state.join("probe"), "").is_ok();
    let back = roll_back(&s, &host, false);
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
    if root {
        return; // running as a user who ignores modes (root): nothing to prove
    }
    assert_eq!(back.code, exit::FAILURE, "{}", back.text);
    assert!(
        !back.text.contains("saved state was put back"),
        "{}",
        back.text
    );
    assert_eq!(back.json["state_restored"], json!(false));
    assert_eq!(bytes(&state.join("registry.db")), b"registry v2 (migrated)");
    assert!(
        names_in(&state).iter().all(|n| !n.starts_with('.')),
        "no temporary file is left: {:?}",
        names_in(&state)
    );
}

#[test]
fn a_copy_of_the_newer_state_that_fails_changes_nothing() {
    let s = scratch();
    let host = Fake::good();
    upgraded_and_migrated(&s, &host);
    host.fail_next_start.set(true);
    let unreadable = state_dir_of(&s).join("installed_at");
    std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o000)).unwrap();
    let root = std::fs::read(&unreadable).is_ok();
    let back = roll_back(&s, &host, false);
    std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o600)).unwrap();
    if root {
        return; // running as a user who ignores modes (root): nothing to prove
    }
    assert_eq!(back.code, exit::FAILURE, "{}", back.text);
    assert!(
        !back.text.contains("saved state was put back"),
        "{}",
        back.text
    );
    assert_eq!(back.json["state_restored"], json!(false));
    assert_eq!(
        bytes(&state_dir_of(&s).join("registry.db")),
        b"registry v2 (migrated)"
    );
}

#[test]
fn the_saved_state_is_not_put_back_while_the_service_cannot_be_stopped() {
    let s = scratch();
    let host = Fake::good();
    upgraded_and_migrated(&s, &host);
    host.answers.set(false);
    host.fail_next_start.set(true);
    host.stop_fails.set(true);
    let back = roll_back(&s, &host, false);
    assert_eq!(back.code, exit::FAILURE, "{}", back.text);
    assert!(
        back.text.contains("Could not stop the service"),
        "{}",
        back.text
    );
    assert_eq!(back.json["state_restored"], json!(false));
    assert_eq!(
        bytes(&state_dir_of(&s).join("registry.db")),
        b"registry v2 (migrated)"
    );
    assert!(!kept_at_rollback(&s).exists());
}

// ---- an upgrade interrupted between the two programs (#494) -----------------------------------

/// What a crash between the two replacements leaves behind: the first upgrade steps are done
/// (the previous version is kept), `bin/tadpole` is already the new program, and `bin/tadpoled`
/// is still the old one. The record on disk says nothing happened after `upgrade-prep`.
fn crash_between_the_two_programs(s: &Scratch, host: &Fake, v: &'static str) {
    let mut c = ctx(s, host);
    c.version = v;
    let prep: Vec<Box<dyn Step>> = vec![Box::new(upgrade::UpgradePrep)];
    let out = run_steps(&prep, &mut c, yes(), false, &mut no_questions()).unwrap();
    assert_eq!(status_of(&out, "upgrade-prep"), "done", "{}", out.text);
    let new_tadpole = s.src.path().join("tadpole");
    let installed = s.home.path().join(".tadpole/bin/tadpole");
    steps_files::copy_checked(&new_tadpole, &installed, 0o755).unwrap();
    // The crash: the service is down, bin/tadpoled was never replaced.
    host.answers.set(false);
}

struct OldInstall {
    tadpole: Vec<u8>,
    tadpoled: Vec<u8>,
    shim: Vec<u8>,
    conf: Vec<u8>,
}

fn old_install(s: &Scratch) -> OldInstall {
    let tad = s.home.path().join(".tadpole");
    OldInstall {
        tadpole: bytes(&tad.join("bin/tadpole")),
        tadpoled: bytes(&tad.join("bin/tadpoled")),
        shim: bytes(&tad.join("shimbin/git")),
        conf: bytes(&tad.join("shimbin/git-shim.conf")),
    }
}

fn assert_previous_holds(s: &Scratch, old: &OldInstall) {
    let prev = s.home.path().join(".tadpole/previous/1.2.3");
    assert_eq!(
        bytes(&prev.join("bin/tadpole")),
        old.tadpole,
        "previous/ lost the old tadpole"
    );
    assert_eq!(
        bytes(&prev.join("bin/tadpoled")),
        old.tadpoled,
        "previous/ lost the old tadpoled"
    );
    assert_eq!(bytes(&prev.join("shimbin/git")), old.shim);
    assert_eq!(bytes(&prev.join("shimbin/git-shim.conf")), old.conf);
}

#[test]
fn a_rerun_after_a_crash_between_the_two_programs_keeps_the_complete_old_pair_and_rollback_restores_it(
) {
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    let old = old_install(&s);
    new_build(&s, "v2");
    crash_between_the_two_programs(&s, &host, "1.3.0");
    let tad = s.home.path().join(".tadpole");
    assert_ne!(
        bytes(&tad.join("bin/tadpole")),
        old.tadpole,
        "tadpole is new"
    );
    assert_eq!(
        bytes(&tad.join("bin/tadpoled")),
        old.tadpoled,
        "tadpoled is old"
    );

    // Run setup again: it still counts as an upgrade, and must finish it.
    let out = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(status_of(&out, "upgrade-verify"), "done", "{}", out.text);
    assert_ne!(
        bytes(&tad.join("bin/tadpoled")),
        old.tadpoled,
        "the upgrade finished"
    );
    // previous/ still holds the complete OLD pair, not the mixed one found on the rerun.
    assert_previous_holds(&s, &old);
    assert_eq!(
        bytes(&tad.join("previous/1.2.3/state/registry.db")),
        b"registry v1"
    );
    assert_eq!(names_in(&tad.join("previous")), ["1.2.3"]);

    // And the way back works.
    let mut c = ctx(&s, &host);
    c.version = "1.3.0";
    c.flags.rollback = true;
    let back = setup_run(&mut c, yes());
    assert_eq!(back.code, exit::OK, "{}", back.text);
    assert_eq!(bytes(&tad.join("bin/tadpole")), old.tadpole);
    assert_eq!(bytes(&tad.join("bin/tadpoled")), old.tadpoled);
    assert_eq!(bytes(&tad.join("shimbin/git")), old.shim);
}

#[test]
fn rollback_after_a_crash_and_a_rerun_that_failed_its_check_restores_the_old_pair() {
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    *host.snapshot.borrow_mut() = Some(snap(2, 7));
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    let old = old_install(&s);
    new_build(&s, "v2");
    crash_between_the_two_programs(&s, &host, "1.3.0");
    // The rerun's own check fails (doctor), so the user is told to roll back.
    *host.doctor_failing.borrow_mut() = vec!["registry: cannot be read".into()];
    let out = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert!(
        out.text.contains("tadpole setup --rollback"),
        "{}",
        out.text
    );
    assert_previous_holds(&s, &old);

    // A second rerun does not lose it either (the check keeps failing).
    let again = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(again.code, exit::FAILURE, "{}", again.text);
    assert_previous_holds(&s, &old);

    let mut c = ctx(&s, &host);
    c.version = "1.3.0";
    c.flags.rollback = true;
    let back = setup_run(&mut c, yes());
    assert_eq!(back.code, exit::OK, "{}", back.text);
    let tad = s.home.path().join(".tadpole");
    assert_eq!(bytes(&tad.join("bin/tadpole")), old.tadpole);
    assert_eq!(bytes(&tad.join("bin/tadpoled")), old.tadpoled);
    let m = Manifest::load(&tad.join("install.json")).unwrap().unwrap();
    assert_eq!(m.version, "1.2.3");
}

#[test]
fn the_plan_for_a_rerun_after_a_crash_says_the_kept_copy_is_left_alone_and_changes_nothing() {
    let s = scratch();
    let host = Fake::good();
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    let old = old_install(&s);
    new_build(&s, "v2");
    crash_between_the_two_programs(&s, &host, "1.3.0");
    let dry = run_as(
        &s,
        &host,
        "1.3.0",
        Flags::default(),
        Options {
            dry_run: true,
            yes: false,
        },
    );
    assert_eq!(status_of(&dry, "upgrade-prep"), "would_do", "{}", dry.text);
    let plan = detail_of(&dry, "upgrade-prep");
    assert!(
        plan.starts_with("finish an interrupted upgrade from 1.2.3 to 1.3.0")
            && plan.contains("as it is"),
        "{plan}"
    );
    assert_previous_holds(&s, &old);
}

#[test]
fn work_done_between_the_crash_and_the_rerun_does_not_fail_the_rerun_check() {
    // After the crash the old service can run again and the user adds a worktree. The rerun
    // compares against what is there NOW, not against what was there at the first try.
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    *host.snapshot.borrow_mut() = Some(snap(2, 7));
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    let old = old_install(&s);
    new_build(&s, "v2");
    crash_between_the_two_programs(&s, &host, "1.3.0");
    *host.snapshot.borrow_mut() = Some(snap(2, 8));
    let out = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(status_of(&out, "upgrade-verify"), "done", "{}", out.text);
    assert_previous_holds(&s, &old);
}

#[test]
fn rollback_straight_after_the_crash_restores_the_old_pair() {
    let s = scratch();
    let host = Fake::good();
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    let old = old_install(&s);
    new_build(&s, "v2");
    crash_between_the_two_programs(&s, &host, "1.3.0");
    let mut c = ctx(&s, &host);
    c.version = "1.3.0";
    c.flags.rollback = true;
    let back = setup_run(&mut c, yes());
    assert_eq!(back.code, exit::OK, "{}", back.text);
    let tad = s.home.path().join(".tadpole");
    assert_eq!(bytes(&tad.join("bin/tadpole")), old.tadpole);
    assert_eq!(bytes(&tad.join("bin/tadpoled")), old.tadpoled);
}

#[test]
fn an_upgrade_after_a_rollback_takes_a_fresh_copy_of_the_state() {
    // The normal path, unchanged: a kept copy that was rolled back to is not "an interrupted
    // upgrade", so the next upgrade makes a new one (state included).
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    *host.snapshot.borrow_mut() = Some(snap(2, 7));
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    *host.snapshot_after_stop.borrow_mut() = Some(snap(2, 6));
    let failed = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(failed.code, exit::FAILURE, "{}", failed.text);
    let mut c = ctx(&s, &host);
    c.version = "1.3.0";
    c.flags.rollback = true;
    assert_eq!(setup_run(&mut c, yes()).code, exit::OK);
    // Work done on the old version after the rollback.
    std::fs::write(
        state_dir_of(&s).join("registry.db"),
        "registry v1 plus new work",
    )
    .unwrap();
    *host.snapshot.borrow_mut() = Some(snap(2, 7));
    let again = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(again.code, exit::OK, "{}", again.text);
    let kept = s
        .home
        .path()
        .join(".tadpole/previous/1.2.3/state/registry.db");
    assert_eq!(bytes(&kept), b"registry v1 plus new work");
}

#[test]
fn a_verified_upgrade_is_followed_by_a_normal_new_copy() {
    // The normal path, unchanged: after a verified upgrade the kept copy is replaced.
    let s = scratch();
    let host = Fake::good();
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    run_as(&s, &host, "1.3.0", Flags::default(), yes());
    let second_old = old_install(&s);
    new_build(&s, "v3");
    let out = run_as(&s, &host, "1.4.0", Flags::default(), yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    let prev = s.home.path().join(".tadpole/previous/1.3.0");
    assert_eq!(bytes(&prev.join("bin/tadpole")), second_old.tadpole);
    assert_eq!(bytes(&prev.join("bin/tadpoled")), second_old.tadpoled);
    assert_eq!(
        names_in(&s.home.path().join(".tadpole/previous")),
        ["1.3.0"]
    );
}

// ---- a rollback interrupted after a verified upgrade (#514) -----------------------------------

/// A verified upgrade from 1.2.3 to 1.3.0, with state. Returns the old set.
fn verified_upgrade(s: &Scratch, host: &Fake) -> OldInstall {
    put_state(s);
    run_as(s, host, "1.2.3", Flags::default(), yes());
    let old = old_install(s);
    new_build(s, "v2");
    let out = run_as(s, host, "1.3.0", Flags::default(), yes());
    assert_eq!(status_of(&out, "upgrade-verify"), "done", "{}", out.text);
    old
}

fn assert_rolled_back_to(s: &Scratch, old: &OldInstall) {
    let tad = s.home.path().join(".tadpole");
    assert_eq!(bytes(&tad.join("bin/tadpole")), old.tadpole);
    assert_eq!(bytes(&tad.join("bin/tadpoled")), old.tadpoled);
    assert_eq!(bytes(&tad.join("shimbin/git")), old.shim);
    let m = Manifest::load(&tad.join("install.json")).unwrap().unwrap();
    assert_eq!(m.version, "1.2.3");
    for f in &m.files {
        assert_eq!(sha_file(Path::new(&f.path)), f.sha256, "{}", f.path);
    }
}

#[test]
fn a_setup_rerun_after_a_crash_between_two_rollback_copies_keeps_the_complete_old_set() {
    let s = scratch();
    let host = Fake::good();
    let old = verified_upgrade(&s, &host);
    let tad = s.home.path().join(".tadpole");
    // The crash: the rollback put the old `tadpole` back and died before `tadpoled`.
    steps_files::copy_checked(
        &tad.join("previous/1.2.3/bin/tadpole"),
        &tad.join("bin/tadpole"),
        0o755,
    )
    .unwrap();
    host.answers.set(false);
    // What `tadpole doctor` tells the user to run: plain setup from the app (1.3.0).
    let out = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert!(
        out.text.contains("tadpole setup --rollback"),
        "{}",
        out.text
    );
    assert_previous_holds(&s, &old);
    assert_eq!(
        bytes(&tad.join("previous/1.2.3/state/registry.db")),
        b"registry v1"
    );
    assert_eq!(names_in(&tad.join("previous")), ["1.2.3"]);
    // Running the rollback again finishes it.
    let back = roll_back(&s, &host, false);
    assert_eq!(back.code, exit::OK, "{}", back.text);
    assert_rolled_back_to(&s, &old);
}

#[test]
fn a_rollback_stopped_between_two_copies_makes_setup_wait_and_running_it_again_finishes_it() {
    let s = scratch();
    let host = Fake::good();
    let old = verified_upgrade(&s, &host);
    let tad = s.home.path().join(".tadpole");
    // Make the copy of `tadpoled` fail: a folder where its temporary file goes.
    let blocker = tad.join(format!("bin/.tadpoled.tmp-{}", std::process::id()));
    std::fs::create_dir_all(blocker.join("x")).unwrap();
    let stopped = roll_back(&s, &host, false);
    assert_eq!(stopped.code, exit::FAILURE, "{}", stopped.text);
    assert_eq!(
        bytes(&tad.join("bin/tadpole")),
        old.tadpole,
        "the first copy was made"
    );
    assert_ne!(
        bytes(&tad.join("bin/tadpoled")),
        old.tadpoled,
        "the second was not"
    );
    std::fs::remove_dir_all(&blocker).unwrap();

    let dry = run_as(
        &s,
        &host,
        "1.3.0",
        Flags::default(),
        Options {
            dry_run: true,
            yes: false,
        },
    );
    assert_eq!(status_of(&dry, "upgrade-prep"), "refused", "{}", dry.text);
    let out = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert!(
        out.text.contains("did not finish") && out.text.contains("tadpole setup --rollback"),
        "{}",
        out.text
    );
    assert_previous_holds(&s, &old);
    assert_eq!(names_in(&tad.join("previous")), ["1.2.3"]);

    let back = roll_back(&s, &host, false);
    assert_eq!(back.code, exit::OK, "{}", back.text);
    assert_rolled_back_to(&s, &old);
    // And after the rollback, the next upgrade is a normal one again.
    let again = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(again.code, exit::OK, "{}", again.text);
    assert_eq!(
        status_of(&again, "upgrade-verify"),
        "done",
        "{}",
        again.text
    );
}

#[test]
fn the_login_agent_chosen_earlier_is_reloaded_after_an_upgrade_without_asking_again() {
    let s = scratch();
    let host = Fake::good();
    let flags = Flags {
        login_service: true,
        ..Flags::default()
    };
    run_as(&s, &host, "1.2.3", flags, yes());
    assert!(host.agent_runs(&s.home.path().join(".tadpole/bin/tadpoled")));
    // The upgrade's stop unloads the agent; the next run, without the flag, loads it again.
    *host.agent.borrow_mut() = None;
    new_build(&s, "v2");
    let out = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(status_of(&out, "service-login"), "done", "{}", out.text);
    assert!(host.agent_runs(&s.home.path().join(".tadpole/bin/tadpoled")));
}

#[test]
fn doctor_says_when_the_installed_programs_differ_from_the_ones_in_the_app() {
    let home = tempfile::tempdir().unwrap();
    let app = home.path().join("Applications/Tadpole.app");
    let helpers = app.join("Contents/Helpers");
    std::fs::create_dir_all(&helpers).unwrap();
    std::fs::create_dir_all(home.path().join(".tadpole/bin")).unwrap();
    for name in ["tadpole", "tadpoled"] {
        std::fs::write(helpers.join(name), "new").unwrap();
        std::fs::write(home.path().join(".tadpole/bin").join(name), "old").unwrap();
    }
    // No record: nothing to compare.
    assert_eq!(upgrade::programs_differ(home.path()), None);
    let mut m = Manifest::new("1.0.0", UNIX_EPOCH);
    m.app_path = Some(app.display().to_string());
    m.save(&home.path().join(".tadpole/install.json")).unwrap();
    let line = upgrade::programs_differ(home.path()).expect("they differ");
    assert!(
        line.contains("tadpole and tadpoled") && line.contains("Fix: run"),
        "{line}"
    );
    assert!(line.contains(&helpers.display().to_string()), "{line}");
    // Equal: no line.
    for name in ["tadpole", "tadpoled"] {
        std::fs::write(home.path().join(".tadpole/bin").join(name), "new").unwrap();
    }
    assert_eq!(upgrade::programs_differ(home.path()), None);
}

// ---- --keep-app (#435) ---------------------------------------------------------------------------

/// A scratch HOME with Tadpole installed and a recorded app, ready for an upgrade. The
/// flags it returns name that app, as the app does when it starts setup itself. What the
/// install itself did to the service is forgotten, so a test sees only the next run's calls.
fn installed_with_app(s: &Scratch, host: &Fake) -> Flags {
    let app = s.home.path().join("Applications/Tadpole.app");
    std::fs::create_dir_all(&app).unwrap();
    let flags = Flags {
        app: Some(app.display().to_string()),
        ..Flags::default()
    };
    assert_eq!(
        run_as(s, host, "1.2.3", flags.clone(), yes()).code,
        exit::OK
    );
    host.calls.borrow_mut().clear();
    flags
}

#[test]
fn an_upgrade_asks_the_recorded_app_to_quit_before_the_service_is_stopped() {
    let s = scratch();
    let host = Fake::good();
    let flags = installed_with_app(&s, &host);
    new_build(&s, "v2");
    // The plan says so, and a dry run does nothing.
    let dry = run_as(
        &s,
        &host,
        "1.3.0",
        flags.clone(),
        Options {
            dry_run: true,
            yes: false,
        },
    );
    assert_eq!(status_of(&dry, "upgrade-prep"), "would_do", "{}", dry.text);
    assert!(
        detail_of(&dry, "upgrade-prep")
            .starts_with("upgrade from 1.2.3 to 1.3.0: stop the app and the service"),
        "{}",
        dry.text
    );
    assert!(host.calls.borrow().is_empty(), "{:?}", host.calls.borrow());
    // The run itself: the app is asked to quit first, before the service is stopped.
    let out = run_as(&s, &host, "1.3.0", flags, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    let calls = host.calls.borrow().clone();
    let quit = calls
        .iter()
        .position(|c| c.starts_with("quit_app "))
        .expect("the app is asked to quit");
    let stop = calls
        .iter()
        .position(|c| c == "stop_service")
        .expect("the service is stopped");
    assert!(quit < stop, "{calls:?}");
    assert_eq!(status_of(&out, "upgrade-prep"), "done", "{}", out.text);
}

/// #546: the app refuses to quit while a setup or a removal runs in it, or while a downloaded update waits for an answer
/// (any quit would make Sparkle install it, replacing the bundle this setup copies its programs from). The upgrade then
/// stops before anything is stopped, kept or copied.
#[test]
fn an_app_that_refuses_to_quit_stops_an_upgrade_before_anything_changes() {
    let s = scratch();
    let host = Fake::good();
    let flags = installed_with_app(&s, &host);
    let tad = s.home.path().join(".tadpole");
    let before = bytes(&tad.join("bin/tadpole"));
    new_build(&s, "v2");
    host.quit_refused.set(true);
    let out = run_as(&s, &host, "1.3.0", flags, yes());
    assert_ne!(out.code, exit::OK, "{}", out.text);
    assert!(out.text.contains("Could not quit the app"), "{}", out.text);
    assert!(out.text.contains("Quit Tadpole yourself"), "{}", out.text);
    assert_eq!(
        bytes(&tad.join("bin/tadpole")),
        before,
        "nothing was copied"
    );
    assert!(!tad.join("previous").exists(), "nothing was kept");
    let calls = host.calls.borrow().clone();
    assert!(
        calls.iter().any(|c| c.starts_with("quit_app ")),
        "{calls:?}"
    );
    assert!(!calls.iter().any(|c| c == "stop_service"), "{calls:?}");
}

/// #546: `--rollback` asked the app to quit and went on whatever it answered. Now a refused quit stops it with nothing
/// changed: the service is not stopped, no program is put back and the kept record is not marked.
#[test]
fn an_app_that_refuses_to_quit_stops_a_rollback_before_anything_changes() {
    let s = scratch();
    let host = Fake::good();
    let flags = installed_with_app(&s, &host);
    new_build(&s, "v2");
    assert_eq!(run_as(&s, &host, "1.3.0", flags, yes()).code, exit::OK);
    let tad = s.home.path().join(".tadpole");
    let now = bytes(&tad.join("bin/tadpole"));
    let record = std::fs::read(tad.join("previous/1.2.3/before.json")).ok();
    assert!(record.is_some(), "the upgrade kept a record");
    host.calls.borrow_mut().clear();
    host.quit_refused.set(true);
    let out = roll_back(&s, &host, false);
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert!(out.text.contains("did not quit"), "{}", out.text);
    assert!(out.text.contains("Nothing was changed"), "{}", out.text);
    assert_eq!(
        bytes(&tad.join("bin/tadpole")),
        now,
        "no program was put back"
    );
    assert_eq!(
        std::fs::read(tad.join("previous/1.2.3/before.json")).ok(),
        record,
        "the kept record is untouched"
    );
    let calls = host.calls.borrow().clone();
    assert!(!calls.iter().any(|c| c == "stop_service"), "{calls:?}");
    // Once the app has quit (or is closed), the rollback runs as before.
    host.quit_refused.set(false);
    let out = roll_back(&s, &host, false);
    assert_eq!(out.code, exit::OK, "{}", out.text);
}

#[test]
fn keep_app_leaves_the_app_open_through_an_upgrade_and_changes_nothing_else() {
    let s = scratch();
    let host = Fake::good();
    let flags = installed_with_app(&s, &host);
    let tad = s.home.path().join(".tadpole");
    let old = bytes(&tad.join("bin/tadpole"));
    new_build(&s, "v2");
    let keep = Flags {
        keep_app: true,
        ..flags
    };
    // The plan says the app stays open.
    let dry = run_as(
        &s,
        &host,
        "1.3.0",
        keep.clone(),
        Options {
            dry_run: true,
            yes: false,
        },
    );
    assert_eq!(status_of(&dry, "upgrade-prep"), "would_do", "{}", dry.text);
    let plan = detail_of(&dry, "upgrade-prep");
    assert!(
        plan.contains("The app stays open (--keep-app); restart it when this is done"),
        "{plan}"
    );
    assert!(!plan.contains("stop the app"), "{plan}");

    let out = run_as(&s, &host, "1.3.0", keep, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    let calls = host.calls.borrow().clone();
    assert!(
        !calls.iter().any(|c| c.starts_with("quit_app")),
        "the app is not asked to quit: {calls:?}"
    );
    let stop = calls
        .iter()
        .position(|c| c == "stop_service")
        .expect("stopped");
    let start = calls
        .iter()
        .position(|c| c.starts_with("start_plain"))
        .expect("started");
    assert!(
        stop < start,
        "the service is still stopped first: {calls:?}"
    );
    assert_eq!(status_of(&out, "upgrade-prep"), "done", "{}", out.text);
    assert_eq!(status_of(&out, "upgrade-verify"), "done", "{}", out.text);
    assert!(
        detail_of(&out, "upgrade-prep").contains("The app stays open (--keep-app)"),
        "{}",
        out.text
    );
    assert_ne!(
        bytes(&tad.join("bin/tadpole")),
        old,
        "the programs are replaced"
    );
    assert_eq!(
        bytes(&tad.join("previous/1.2.3/bin/tadpole")),
        old,
        "the old version is kept"
    );
}

#[test]
fn keep_app_changes_nothing_when_there_is_no_upgrade() {
    let s = scratch();
    let host = Fake::good();
    let flags = installed_with_app(&s, &host);
    let keep = Flags {
        keep_app: true,
        ..flags
    };
    let out = run_as(&s, &host, "1.2.3", keep, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(status_of(&out, "upgrade-prep"), "ok", "{}", out.text);
    assert_eq!(
        detail_of(&out, "upgrade-prep"),
        "not an upgrade: nothing to keep"
    );
    assert!(out.text.contains("Nothing to do"), "{}", out.text);
    assert!(!s.home.path().join(".tadpole/previous").exists());
    assert!(host.calls.borrow().is_empty(), "{:?}", host.calls.borrow());
}

// ---- audit C, 2026-12-09: durable placement, the PATH line, a half-installed agent --------------

/// The rename onto a target ending in `suffix`, with the temporary name it came from.
fn rename_onto<'e>(events: &'e [String], suffix: &str) -> (usize, &'e str, &'e str) {
    events
        .iter()
        .enumerate()
        .find_map(|(i, e)| {
            let (tmp, target) = e.strip_prefix("rename ")?.split_once(" -> ")?;
            target.ends_with(suffix).then_some((i, tmp, target))
        })
        .unwrap_or_else(|| panic!("no rename onto {suffix}: {events:#?}"))
}

/// The temporary file was flushed just before the rename, and the folder just after it.
fn assert_placed_durably(events: &[String], suffix: &str) {
    let (i, tmp, target) = rename_onto(events, suffix);
    assert!(
        i > 0 && events[i - 1] == format!("sync {tmp}"),
        "{suffix}: the file is not flushed before the rename: {events:#?}"
    );
    let dir = Path::new(target).parent().unwrap().display().to_string();
    assert_eq!(
        events.get(i + 1).map(String::as_str),
        Some(format!("sync dir {dir}").as_str()),
        "{suffix}: the folder is not flushed after the rename: {events:#?}"
    );
}

#[test]
fn the_programs_the_shim_and_its_config_reach_the_disk_before_their_names_do() {
    // #515: a power loss must not leave an empty `git` (or program) under the real name.
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    crate::durable::take_events();
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    let events = crate::durable::take_events();
    for suffix in [
        "/.tadpole/bin/tadpole",
        "/.tadpole/bin/tadpoled",
        "/.tadpole/shimbin/git",
        "/.tadpole/shimbin/git-shim.conf",
    ] {
        assert_placed_durably(&events, suffix);
    }
}

#[test]
fn the_path_line_is_not_added_while_the_placed_shim_is_not_what_setup_recorded() {
    // #515: the line puts `~/.tadpole/shimbin` first on PATH, so it goes in only over a shim
    // that reads back as the one setup placed. An empty or missing `git` there would make every
    // `git` command a silent no-op (empty file) or "command not found".
    for damage in ["empty", "missing"] {
        let s = scratch();
        let host = Fake::good();
        std::fs::write(s.home.path().join(".zprofile"), "# mine\n").unwrap();
        let mut c = ctx(&s, &host);
        assert_eq!(setup_run(&mut c, yes()).code, exit::OK);
        let shim = s.home.path().join(".tadpole/shimbin/git");
        if damage == "empty" {
            std::fs::write(&shim, b"").unwrap();
        } else {
            std::fs::remove_file(&shim).unwrap();
        }
        let mut c = with_shell(&s, &host, "zsh");
        c.manifest = Manifest::load(&s.home.path().join(".tadpole/install.json"))
            .unwrap()
            .unwrap();
        c.flags.add_path_line = true;
        let p = path_line::PathLine
            .apply(&mut c)
            .expect_err("a broken shim must not be put on PATH");
        assert!(p.what.contains("shim"), "{damage}: {}", p.what);
        assert_eq!(
            std::fs::read_to_string(s.home.path().join(".zprofile")).unwrap(),
            "# mine\n",
            "{damage}: the shell file is untouched"
        );
        assert!(c.manifest.path_line.is_none(), "{damage}");
    }
}

#[test]
fn for_bash_the_line_goes_into_the_startup_file_bash_already_reads() {
    // #516: a bash login shell reads only the first of these that exists; creating
    // `.bash_profile` would hide the user's `.bash_login` or `.profile`.
    for (present, expected) in [
        (&[".profile"][..], ".profile"),
        (&[".bash_login"][..], ".bash_login"),
        (&[".bash_login", ".profile"][..], ".bash_login"),
        (&[".bash_profile", ".profile"][..], ".bash_profile"),
    ] {
        let s = scratch();
        let host = Fake::good();
        for name in present {
            std::fs::write(s.home.path().join(name), "export A=1\n").unwrap();
        }
        let mut c = with_shell(&s, &host, "bash");
        c.flags.add_path_line = true;
        let out = setup_run(&mut c, yes());
        assert_eq!(
            status_of(&out, "path-line"),
            "done",
            "{present:?}: {}",
            out.text
        );
        if !present.contains(&".bash_profile") {
            assert!(
                !s.home.path().join(".bash_profile").exists(),
                "{present:?}: .bash_profile must not be created"
            );
        }
        let text = std::fs::read_to_string(s.home.path().join(expected)).unwrap();
        assert!(
            text.starts_with("export A=1\n") && text.contains("# added by Tadpole"),
            "{present:?}: {text}"
        );
        let rec = Manifest::load(&s.home.path().join(".tadpole/install.json"))
            .unwrap()
            .unwrap()
            .path_line
            .unwrap();
        assert!(rec.file.ends_with(&format!("/{expected}")), "{}", rec.file);
    }
}

#[test]
fn a_shell_file_that_is_not_utf8_gets_the_line_once_recorded_and_removed_again() {
    // #517: one Latin-1 byte must not make the line invisible to setup and uninstall.
    let s = scratch();
    let host = Fake::good();
    let file = s.home.path().join(".zprofile");
    let original: &[u8] = b"# caf\xe9\nexport A=1\n";
    std::fs::write(&file, original).unwrap();
    for run_no in 1..=2 {
        let mut c = with_shell(&s, &host, "zsh");
        c.flags.add_path_line = true;
        let out = setup_run(&mut c, yes());
        assert_eq!(out.code, exit::OK, "run {run_no}: {}", out.text);
        let want = if run_no == 1 { "done" } else { "already_done" };
        assert_eq!(
            status_of(&out, "path-line"),
            want,
            "run {run_no}: {}",
            out.text
        );
        let bytes = std::fs::read(&file).unwrap();
        assert_eq!(
            bytes
                .windows(b"# added by Tadpole".len())
                .filter(|w| w == b"# added by Tadpole")
                .count(),
            1,
            "run {run_no}: the line is in the file once"
        );
        let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
            .unwrap()
            .unwrap();
        assert!(m.path_line.is_some(), "run {run_no}: the line is recorded");
    }
    let mut c = with_shell(&s, &host, "zsh");
    c.manifest = Manifest::load(&s.home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    let msg = path_line::PathLine.undo(&mut c).unwrap();
    assert!(msg.contains("removed"), "{msg}");
    assert_eq!(std::fs::read(&file).unwrap(), original);
}

#[test]
fn removing_the_line_reaches_the_disk_in_order_and_keeps_the_file_mode() {
    // #519: the user's own startup file is rewritten through a flushed temporary file and a
    // flushed folder, and keeps its permissions.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(".zprofile");
    let line = path_line::Shell::Zsh.line();
    std::fs::write(&file, format!("# mine\n{line}\nalias g=git\n")).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    crate::durable::take_events();
    assert_eq!(
        path_line::remove_line(&file, line, false, None).unwrap(),
        path_line::Removal::Removed
    );
    assert_placed_durably(&crate::durable::take_events(), "/.zprofile");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "# mine\nalias g=git\n"
    );
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o7777,
        0o600
    );
}

/// #573 PL1: only the exact line goes. A line that differs by whitespace is the user's, and
/// stays where it is.
#[test]
fn removing_the_line_removes_only_the_exact_line_not_a_whitespace_variant() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(".zprofile");
    let line = path_line::Shell::Zsh.line();
    let mine = format!(" {line}\n{line} \n\t{line}\n");
    std::fs::write(&file, format!("{mine}{line}\n")).unwrap();
    assert_eq!(
        path_line::remove_line(&file, line, false, None).unwrap(),
        path_line::Removal::Removed
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), mine);
}

/// #573 PL3: a startup file that is a symlink (a dotfiles repository, say) stays a symlink;
/// the file it points to is the one rewritten.
#[test]
fn removing_the_line_from_a_symlinked_startup_file_keeps_the_link() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("dotfiles-zprofile");
    let file = dir.path().join(".zprofile");
    let line = path_line::Shell::Zsh.line();
    std::fs::write(&real, format!("# mine\n{line}\n")).unwrap();
    std::os::unix::fs::symlink(&real, &file).unwrap();
    assert_eq!(
        path_line::remove_line(&file, line, false, None).unwrap(),
        path_line::Removal::Removed
    );
    assert!(std::fs::symlink_metadata(&file)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(std::fs::read_to_string(&real).unwrap(), "# mine\n");
}

/// A Purger for uninstall runs that enrol nothing.
struct NoPurge;

impl crate::uninstall::Purger for NoPurge {
    fn release_purge(&self, repo: &Path) -> Result<(), String> {
        panic!(
            "nothing was enrolled, yet asked to purge {}",
            repo.display()
        )
    }
}

#[test]
fn a_service_agent_whose_load_failed_is_still_removed_by_uninstall() {
    // #518: the agent file is written, then `launchctl bootstrap` fails; the step fails and is
    // not recorded. Uninstall must still remove the agent, because it deletes the program the
    // agent runs (launchd would otherwise try it at every login).
    use crate::launchd::testing::{env_in, FakeHost};
    use crate::launchd::SERVICE_LABEL;
    // A short home: the service socket path has a length limit.
    let home = tempfile::Builder::new()
        .prefix("t")
        .tempdir_in("/tmp")
        .unwrap();
    let s = Scratch {
        home,
        bin: tempfile::tempdir().unwrap(),
        src: tempfile::tempdir().unwrap(),
    };
    executable(&s.bin.path().join("git"), "#!/bin/sh\n# the real git\n");
    for (name, body) in [
        ("tadpole", "#!/bin/sh\n# tadpole\n"),
        ("tadpoled", "#!/bin/sh\n# tadpoled\n"),
        ("tadpole-git-shim", "#!/bin/sh\n# the shim\n"),
    ] {
        executable(&s.src.path().join(name), body);
    }
    let launchd = FakeHost::default();
    *launchd.fail_bootstrap.borrow_mut() = Some("Bootstrap failed: 5: Input/output error".into());
    let env = env_in(s.home.path(), &launchd);
    let services = RealServices { env: &env };
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    c.services = &services;
    c.flags.login_service = true;
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "service-login"), "failed", "{}", out.text);
    let plist = env.plist_path(SERVICE_LABEL).unwrap();
    assert!(
        plist.exists(),
        "the agent file was written before the load failed"
    );
    let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    assert!(m.agents.is_empty(), "the failed step is not recorded");

    let uenv = crate::uninstall::Env {
        home: s.home.path().to_path_buf(),
        services: &services,
        purger: &NoPurge,
    };
    let out = crate::uninstall::run(
        &uenv,
        crate::uninstall::Options {
            yes: true,
            ..Default::default()
        },
        false,
        &mut no_questions(),
    )
    .unwrap();
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert!(!plist.exists(), "the agent is gone: {}", out.text);
    assert!(!s.home.path().join(".tadpole").exists(), "{}", out.text);
}

#[test]
fn a_shell_file_setup_created_goes_with_the_line_only_while_nothing_else_is_in_it() {
    // #516: exact undo. A file setup created for the line is removed with it; a file the user
    // has since written to, or a file that was already there, is kept.
    for (before, user_adds, file_stays) in [
        (None, "", false),
        (None, "alias g=git\n", true),
        (Some(""), "", true),
    ] {
        let s = scratch();
        let host = Fake::good();
        let file = s.home.path().join(".bash_profile");
        if let Some(text) = before {
            std::fs::write(&file, text).unwrap();
        }
        let mut c = with_shell(&s, &host, "bash");
        c.flags.add_path_line = true;
        assert_eq!(status_of(&setup_run(&mut c, yes()), "path-line"), "done");
        let rec = c.manifest.path_line.clone().unwrap();
        assert_eq!(rec.created, before.is_none(), "{before:?}");
        let on_disk = Manifest::load(&s.home.path().join(".tadpole/install.json"))
            .unwrap()
            .unwrap();
        assert_eq!(on_disk.path_line, Some(rec), "the flag is in the record");
        if !user_adds.is_empty() {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&file)
                .unwrap();
            std::io::Write::write_all(&mut f, user_adds.as_bytes()).unwrap();
        }
        let msg = path_line::PathLine.undo(&mut c).unwrap();
        assert!(msg.contains("removed"), "{msg}");
        assert_eq!(file.exists(), file_stays, "{before:?} {user_adds:?}: {msg}");
        if file_stays {
            assert_eq!(std::fs::read_to_string(&file).unwrap(), user_adds);
        }
        assert!(c.manifest.path_line.is_none());
    }
}

#[test]
fn a_manifest_written_before_the_created_flag_reads_as_not_created() {
    // Older records have no `created`: never treat that as "setup made the file".
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("install.json");
    let mut doc = full_manifest().to_json();
    doc["path_line"].as_object_mut().unwrap().remove("created");
    std::fs::write(&path, doc.to_string()).unwrap();
    let m = Manifest::load(&path).unwrap().unwrap();
    assert!(!m.path_line.unwrap().created);
}

// ---- `--only <step>` and the structured `data` of a step (#430, #431) ---------------------

fn only(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

fn ids_of(out: &Output) -> Vec<String> {
    out.json["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["id"].as_str().unwrap().to_string())
        .collect()
}

fn data_of<'a>(out: &'a Output, id: &str) -> &'a Value {
    &out.json["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == id)
        .unwrap_or_else(|| panic!("no step {id}"))["data"]
}

#[test]
fn only_runs_and_reports_just_the_named_step_and_keeps_its_number() {
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    c.flags.only = only(&["manifest"]);
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(ids_of(&out), ["manifest"]);
    assert_eq!(out.json["steps"][0]["n"], 2, "the number is the step's own");
    assert_eq!(out.json["steps"][0]["status"], "done");
    assert_eq!(out.json["only"], json!(["manifest"]));
    assert_eq!(out.json["outcome"], "done");
    assert!(s.home.path().join(".tadpole/install.json").is_file());
    assert!(
        !s.home.path().join(".tadpole/bin").exists(),
        "no other step ran"
    );
    assert!(out.text.contains("manifest"), "{}", out.text);
    assert!(!out.text.contains("binaries"), "{}", out.text);
    // One step at a time reads like the whole run: the next call picks up from the record.
    for id in ["binaries", "shim"] {
        let mut c = ctx(&s, &host);
        c.flags.only = only(&[id]);
        let out = setup_run(&mut c, yes());
        assert_eq!(out.code, exit::OK, "{id}: {}", out.text);
        assert_eq!(ids_of(&out), [id]);
        assert_eq!(out.json["steps"][0]["status"], "done", "{id}");
    }
    assert!(s.home.path().join(".tadpole/bin/tadpoled").is_file());
    assert!(s.home.path().join(".tadpole/shimbin/git").is_file());
    // Asking again for a step that is done says so and changes nothing.
    let mut c = ctx(&s, &host);
    c.flags.only = only(&["shim"]);
    let again = setup_run(&mut c, yes());
    assert_eq!(again.json["outcome"], "nothing_to_do");
    assert_eq!(again.json["steps"][0]["status"], "already_done");
}

/// Installs the first steps for real on the fake machine, so only the PATH line is left.
fn installed_without_the_path_line(s: &Scratch, host: &Fake) {
    for id in ["manifest", "binaries", "shim"] {
        let mut c = with_shell(s, host, "zsh");
        c.flags.only = only(&[id]);
        let out = setup_run(&mut c, yes());
        assert_eq!(out.json["steps"][0]["status"], "done", "{id}: {}", out.text);
    }
}

#[test]
fn only_a_skipped_step_is_said_to_be_skipped_never_nothing_to_do_g609() {
    let s = scratch();
    let host = Fake::good();
    installed_without_the_path_line(&s, &host);
    for dry_run in [false, true] {
        let mut c = with_shell(&s, &host, "zsh");
        c.flags.only = only(&["path-line"]);
        let out = setup_run(&mut c, Options { dry_run, yes: true });
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert_eq!(status_of(&out, "path-line"), "skipped", "{}", out.text);
        assert_eq!(
            out.json["outcome"], "skipped",
            "dry_run={dry_run}: {}",
            out.text
        );
        assert_eq!(out.json["changed"], false);
        assert!(!out.text.contains("Nothing to do"), "{}", out.text);
        assert!(!out.text.contains("already set up"), "{}", out.text);
        assert!(out.text.contains("path-line"), "{}", out.text);
        assert!(out.text.contains("was skipped"), "{}", out.text);
        assert!(out.text.contains("--add-path-line"), "{}", out.text);
        assert_eq!(data_of(&out, "path-line")["present"], false);
    }
    assert!(
        !s.home.path().join(".zprofile").exists(),
        "nothing was written"
    );
    // Chosen together with a step that is done: still skipped, the done one is not the story.
    let mut c = with_shell(&s, &host, "zsh");
    c.flags.only = only(&["shim", "path-line"]);
    let out = setup_run(&mut c, yes());
    assert_eq!(out.json["outcome"], "skipped", "{}", out.text);
    assert!(!out.text.contains("Nothing to do"), "{}", out.text);
}

#[test]
fn only_a_step_that_is_done_is_still_nothing_to_do_and_a_skip_outside_the_choice_is_not_named_g609()
{
    let s = scratch();
    let host = Fake::good();
    installed_without_the_path_line(&s, &host);
    // `path-line` is skipped, but it was not chosen: the chosen step is done.
    let mut c = with_shell(&s, &host, "zsh");
    c.flags.only = only(&["shim"]);
    let out = setup_run(&mut c, yes());
    assert_eq!(out.json["outcome"], "nothing_to_do", "{}", out.text);
    assert!(out.text.contains("Nothing to do"), "{}", out.text);
    assert!(!out.text.contains("skipped"), "{}", out.text);
}

#[test]
fn only_a_skipped_step_with_work_to_do_beside_it_is_a_plan_not_a_skip_g609() {
    let s = scratch();
    let host = Fake::good();
    // Nothing installed: the steps before the PATH line are to do, `path-line` is skipped.
    let mut c = with_shell(&s, &host, "zsh");
    c.flags.only = only(&["manifest", "binaries", "shim", "path-line"]);
    let out = setup_run(&mut c, yes());
    assert_eq!(out.json["outcome"], "done", "{}", out.text);
    assert_eq!(status_of(&out, "manifest"), "done");
    assert_eq!(status_of(&out, "path-line"), "skipped");
}

#[test]
fn only_is_repeatable_and_applies_in_step_order_whatever_the_order_given() {
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    c.flags.only = only(&["shim", "binaries", "manifest"]);
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(ids_of(&out), ["manifest", "binaries", "shim"]);
    assert!(out.json["steps"]
        .as_array()
        .unwrap()
        .iter()
        .all(|v| v["status"] == "done"));
    // The record lists the programs, so the later steps found it on disk.
    let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    assert!(m.files.iter().any(|f| f.path.ends_with("bin/tadpoled")));
}

#[test]
fn only_says_plainly_which_earlier_step_it_needs_and_changes_nothing() {
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    c.flags.only = only(&["binaries"]);
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert_eq!(out.json["outcome"], "refused");
    assert_eq!(ids_of(&out), ["binaries"]);
    assert_eq!(out.json["steps"][0]["status"], "refused");
    let why = detail_of(&out, "binaries");
    assert!(why.contains("manifest"), "names the step it needs: {why}");
    let fix = out.json["steps"][0]["fix"].as_str().unwrap();
    assert!(fix.contains("--only manifest"), "{fix}");
    assert!(
        !s.home.path().join(".tadpole").exists(),
        "refused before the first write"
    );
    // The same later on: `path-line` needs the shim in place first.
    let mut c = ctx(&s, &host);
    c.flags.only = only(&["manifest", "binaries"]);
    setup_run(&mut c, yes());
    let mut c = with_shell(&s, &host, "zsh");
    c.flags.only = only(&["path-line"]);
    c.flags.add_path_line = true;
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert!(
        detail_of(&out, "path-line").contains("shim"),
        "{}",
        out.text
    );
    assert!(!s.home.path().join(".zprofile").exists());
}

#[test]
fn only_ignores_a_refusal_in_a_step_it_was_not_asked_for() {
    let s = scratch();
    let host = Fake::good();
    // The programs are not where setup looks, so `binaries` would refuse; `manifest` does not care.
    std::fs::remove_file(s.src.path().join("tadpoled")).unwrap();
    let mut c = ctx(&s, &host);
    c.flags.only = only(&["manifest"]);
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(ids_of(&out), ["manifest"]);
    // A refusal in the step that was asked for still refuses.
    let mut c = ctx(&s, &host);
    c.flags.only = only(&["binaries"]);
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
}

#[test]
fn a_refused_preflight_stops_an_only_run_too() {
    let s = scratch();
    let mut host = Fake::good();
    host.uid = Some(0);
    let mut c = ctx(&s, &host);
    c.flags.only = only(&["manifest"]);
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert!(!s.home.path().join(".tadpole").exists());
}

#[test]
fn only_with_a_dry_run_changes_nothing_and_an_unknown_step_is_a_usage_error() {
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    c.flags.only = only(&["manifest"]);
    let out = run(
        &mut c,
        Options {
            dry_run: true,
            yes: true,
        },
        false,
        &mut no_questions(),
    )
    .unwrap();
    assert_eq!(ids_of(&out), ["manifest"]);
    assert_eq!(out.json["steps"][0]["status"], "would_do");
    assert_eq!(out.json["outcome"], "would_change");
    assert!(!s.home.path().join(".tadpole").exists());

    let mut c = ctx(&s, &host);
    c.flags.only = only(&["manifest", "nonsense"]);
    let err = run(&mut c, yes(), false, &mut no_questions())
        .unwrap_err()
        .human();
    assert!(err.contains("`nonsense`"), "{err}");
    for id in ["preflight", "path-line", "enrol", "app-login"] {
        assert!(err.contains(id), "lists {id}: {err}");
    }
    assert!(!s.home.path().join(".tadpole").exists());
}

#[test]
fn an_only_run_skips_the_doctor_and_what_now_but_a_plain_run_keeps_them() {
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    let plain = setup_run(&mut c, yes());
    assert!(plain.json.get("doctor").is_some() && plain.json.get("what_now").is_some());
    assert!(
        plain.json.get("only").is_none(),
        "no new key without --only"
    );
    let mut c = ctx(&s, &host);
    c.flags.only = only(&["manifest"]);
    let out = setup_run(&mut c, yes());
    assert!(out.json.get("doctor").is_none() && out.json.get("what_now").is_none());
}

#[test]
fn the_path_line_step_reports_its_file_line_shell_and_link_as_data() {
    let s = scratch();
    let host = Fake::good();
    let mut c = with_shell(&s, &host, "zsh");
    let dry = Options {
        dry_run: true,
        yes: false,
    };
    let out = run(&mut c, dry, false, &mut no_questions()).unwrap();
    let d = data_of(&out, "path-line");
    assert_eq!(
        d["file"],
        s.home.path().join(".zprofile").display().to_string()
    );
    assert_eq!(d["line"], path_line::Shell::Zsh.line());
    assert_eq!(d["shell"], "zsh");
    assert_eq!(d["is_symlink"], false);
    assert_eq!(d["link_target"], Value::Null);
    assert_eq!(d["present"], false);
    // A step that has nothing structured to say has no `data` key.
    assert!(out.json["steps"][0].get("data").is_none());

    // The file is a link: the target is named, so the app can show it.
    let real = s.home.path().join("dotfiles/zprofile");
    std::fs::create_dir_all(real.parent().unwrap()).unwrap();
    std::fs::write(&real, "export A=1\n").unwrap();
    std::os::unix::fs::symlink(&real, s.home.path().join(".zprofile")).unwrap();
    let mut c = with_shell(&s, &host, "zsh");
    let out = run(&mut c, dry, false, &mut no_questions()).unwrap();
    let d = data_of(&out, "path-line");
    assert_eq!(d["is_symlink"], true);
    assert_eq!(
        d["link_target"],
        real.canonicalize().unwrap().display().to_string()
    );

    // Once the line is in the file it says so; the sentence in `detail` is unchanged.
    let s = scratch();
    let host = Fake::good();
    let mut c = with_shell(&s, &host, "bash");
    c.flags.add_path_line = true;
    setup_run(&mut c, yes());
    let mut c = with_shell(&s, &host, "bash");
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "path-line"), "already_done");
    assert!(detail_of(&out, "path-line").starts_with("the line is in "));
    let d = data_of(&out, "path-line");
    assert_eq!(d["present"], true);
    assert_eq!(d["shell"], "bash");
    assert!(d["file"].as_str().unwrap().ends_with(".bash_profile"));
}

#[test]
fn a_shell_setup_does_not_edit_has_no_path_line_data() {
    let s = scratch();
    let host = Fake::good();
    let mut c = with_shell(&s, &host, "tcsh");
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "path-line"), "skipped");
    assert!(out.json["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == "path-line")
        .unwrap()
        .get("data")
        .is_none());
}

#[test]
fn an_unreadable_git_version_is_null_in_the_shim_data_like_every_other_unknown_h10() {
    let s = scratch();
    let host = Fake::good();
    host.no_git_version.set(true);
    let mut c = ctx(&s, &host);
    let out = setup_run(&mut c, yes());
    let d = data_of(&out, "shim");
    assert_eq!(d["version"], Value::Null, "{d}");
    assert!(d["real_git"].is_string());
}

#[test]
fn the_shim_step_reports_the_real_git_and_its_version_as_data() {
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    let out = setup_run(&mut c, yes());
    let d = data_of(&out, "shim");
    assert_eq!(
        d["real_git"],
        s.bin.path().join("git").display().to_string()
    );
    assert_eq!(d["version"], "2.50.1");
    assert!(
        detail_of(&out, "shim").contains("install the Git shim")
            || status_of(&out, "shim") == "done"
    );
}

#[test]
fn the_enrol_step_reports_what_the_look_at_each_repository_found_as_data() {
    let s = scratch();
    let host = Fake::good();
    let root = repo_dir(&s, "acme");
    let mut f = facts(&root);
    f.submodules = true;
    f.hooks = vec!["post-checkout".into(), "pre-commit".into()];
    host.repos.borrow_mut().push(f);
    let mut c = ctx(&s, &host);
    c.flags.repos = vec![root.display().to_string()];
    let out = run(
        &mut c,
        Options {
            dry_run: true,
            yes: false,
        },
        false,
        &mut no_questions(),
    )
    .unwrap();
    let repos = data_of(&out, "enrol")["repos"].as_array().unwrap();
    assert_eq!(repos.len(), 1);
    assert_eq!(
        repos[0],
        json!({
            "root": root.display().to_string(),
            "apfs": true,
            "free_bytes": 120_000_000_000u64,
            "worktrees": 3,
            "submodules": true,
            "filters": false,
            "hooks": ["post-checkout", "pre-commit"],
            "enrolled": false,
        })
    );
    // The text block in `detail` is as it was.
    assert!(detail_of(&out, "enrol").contains("submodules:  yes"));
    // A disk that could not be read: `apfs` is null, never a guess.
    host.repos.borrow_mut()[0].apfs = Err("diskutil failed".into());
    host.repos.borrow_mut()[0].free_bytes = None;
    // (named repositories on such a disk are refused, so look at the facts directly)
    let v = enrol::facts_json(&host.repos.borrow()[0], None);
    assert_eq!(v["apfs"], Value::Null);
    assert_eq!(v["free_bytes"], Value::Null);
    assert_eq!(v["enrolled"], Value::Null);
}

#[test]
fn only_is_not_held_up_by_an_optional_step_that_asks_its_own_question() {
    let s = scratch();
    let host = Fake::good();
    let mut c = ctx(&s, &host);
    c.flags.only = only(&["manifest", "binaries", "shim"]);
    setup_run(&mut c, yes());
    // The PATH line is still to do (and wanted: its flag is given), but `service` does not need it.
    let mut c = with_shell(&s, &host, "zsh");
    c.flags.add_path_line = true;
    c.flags.only = only(&["service"]);
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(ids_of(&out), ["service"]);
    assert!(!s.home.path().join(".zprofile").exists());
}

#[test]
fn an_upgrade_can_be_run_one_step_at_a_time_with_only() {
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    assert_eq!(
        run_as(&s, &host, "1.2.3", Flags::default(), yes()).code,
        exit::OK
    );
    assert!(host.answers.get());
    new_build(&s, "v2");
    let tad = s.home.path().join(".tadpole");
    let old_tadpole = bytes(&tad.join("bin/tadpole"));
    let step = |ids: &[&str]| {
        let flags = Flags {
            only: only(ids),
            ..Flags::default()
        };
        run_as(&s, &host, "1.3.0", flags, yes())
    };
    // Without the preparation, the programs are not replaced, and the output says why.
    let out = step(&["binaries"]);
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert!(detail_of(&out, "binaries").contains("upgrade-prep"));
    assert_eq!(bytes(&tad.join("bin/tadpole")), old_tadpole);
    // The preparation stops the service; asking for the programs next goes through.
    let out = step(&["upgrade-prep"]);
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(status_of(&out, "upgrade-prep"), "done");
    assert!(!host.answers.get(), "the preparation stopped the service");
    let out = step(&["binaries"]);
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(status_of(&out, "binaries"), "done");
    assert_ne!(bytes(&tad.join("bin/tadpole")), old_tadpole);
    // The old version is still the one kept, from the preparation.
    assert_eq!(bytes(&tad.join("previous/1.2.3/bin/tadpole")), old_tadpole);
    let out = step(&["shim", "service", "upgrade-verify"]);
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(status_of(&out, "upgrade-verify"), "done", "{}", out.text);
    assert!(host.answers.get());
}

#[test]
fn a_preparation_is_not_taken_as_done_while_the_service_still_answers() {
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    let flags = |ids: &[&str]| Flags {
        only: only(ids),
        ..Flags::default()
    };
    run_as(&s, &host, "1.3.0", flags(&["upgrade-prep"]), yes());
    // Something started the old service again since: the programs must not be replaced under it.
    host.answers.set(true);
    let out = run_as(&s, &host, "1.3.0", flags(&["binaries"]), yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert!(detail_of(&out, "binaries").contains("upgrade-prep"));
}

#[test]
fn data_describes_the_state_after_a_step_was_applied_not_before() {
    let s = scratch();
    let host = Fake::good();
    let root = repo_dir(&s, "acme");
    host.repos.borrow_mut().push(facts(&root));
    let mut c = with_shell(&s, &host, "zsh");
    c.flags.add_path_line = true;
    c.flags.repos = vec![root.display().to_string()];
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "path-line"), "done", "{}", out.text);
    assert_eq!(status_of(&out, "enrol"), "done", "{}", out.text);
    assert_eq!(data_of(&out, "path-line")["present"], true);
    assert_eq!(data_of(&out, "enrol")["repos"][0]["enrolled"], true);
    // The same when one step is run on its own.
    let s = scratch();
    let host = Fake::good();
    let mut c = with_shell(&s, &host, "zsh");
    c.flags.add_path_line = true;
    c.flags.only = only(&["manifest", "binaries", "shim", "path-line"]);
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "path-line"), "done", "{}", out.text);
    assert_eq!(data_of(&out, "path-line")["present"], true);
}

#[test]
fn a_preparation_made_for_another_version_is_not_taken_as_done() {
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    let flags = |ids: &[&str]| Flags {
        only: only(ids),
        ..Flags::default()
    };
    run_as(&s, &host, "1.3.0", flags(&["upgrade-prep"]), yes());
    // A later build is in the source folder now: the kept copy was made for 1.3.0, not 1.4.0.
    let out = run_as(&s, &host, "1.4.0", flags(&["binaries"]), yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert!(detail_of(&out, "binaries").contains("upgrade-prep"));
}

#[test]
fn a_split_upgrade_without_the_service_still_records_the_new_version_as_installed() {
    // The same job as `upgrades_without_the_service_keep_the_version_just_replaced`, one step
    // per call: the programs are replaced before `upgrade-verify` is asked for.
    let s = scratch();
    let host = Fake::good();
    let tad = s.home.path().join(".tadpole");
    let no_service = Flags {
        no_service: true,
        ..Flags::default()
    };
    run_as(&s, &host, "1.2.3", no_service.clone(), yes());
    new_build(&s, "v2");
    for id in ["upgrade-prep", "binaries", "shim", "upgrade-verify"] {
        let flags = Flags {
            only: only(&[id]),
            ..no_service.clone()
        };
        let out = run_as(&s, &host, "1.3.0", flags, yes());
        assert_eq!(out.code, exit::OK, "{id}: {}", out.text);
        assert_eq!(status_of(&out, id), "done", "{id}: {}", out.text);
    }
    assert_eq!(before_record(&s, "1.2.3")["verified"], "skipped");
    let m = Manifest::load(&tad.join("install.json")).unwrap().unwrap();
    assert_eq!(m.version, "1.3.0");
    // So the next upgrade keeps 1.3.0, not the version before it.
    let v2 = bytes(&tad.join("bin/tadpole"));
    new_build(&s, "v3");
    let out = run_as(&s, &host, "1.4.0", no_service, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(names_in(&tad.join("previous")), ["1.3.0"]);
    assert_eq!(bytes(&tad.join("previous/1.3.0/bin/tadpole")), v2);
}

#[test]
fn an_upgrade_prepared_with_the_service_is_not_settled_by_a_no_service_verify() {
    // The preparation (and so any failed check) belongs to a run with the service: only the
    // service can settle it, as `no_service_never_turns_a_failed_check_into_a_skipped_one` holds.
    let s = scratch();
    let host = Fake::good();
    let tad = s.home.path().join(".tadpole");
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    for id in ["upgrade-prep", "binaries", "shim"] {
        let flags = Flags {
            only: only(&[id]),
            ..Flags::default()
        };
        let out = run_as(&s, &host, "1.3.0", flags, yes());
        assert_eq!(out.code, exit::OK, "{id}: {}", out.text);
    }
    let flags = Flags {
        only: only(&["upgrade-verify"]),
        no_service: true,
        ..Flags::default()
    };
    let out = run_as(&s, &host, "1.3.0", flags, yes());
    assert_eq!(status_of(&out, "upgrade-verify"), "skipped", "{}", out.text);
    assert_eq!(before_record(&s, "1.2.3")["verified"], false);
    let m = Manifest::load(&tad.join("install.json")).unwrap().unwrap();
    assert_ne!(m.version, "1.3.0", "the record did not move forward");
}

#[test]
fn a_freeze_after_the_preparation_still_stops_the_programs_being_replaced() {
    // A whole run refuses at `upgrade-prep` while something is unfinished; asking for the
    // programs alone must not get past that just because the preparation was done earlier.
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    let only_flags = |ids: &[&str]| Flags {
        only: only(ids),
        ..Flags::default()
    };
    let out = run_as(&s, &host, "1.3.0", only_flags(&["upgrade-prep"]), yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    host.freeze
        .borrow_mut()
        .push("a creation is unfinished".into());
    let tad = s.home.path().join(".tadpole");
    let before = bytes(&tad.join("bin/tadpole"));
    let out = run_as(&s, &host, "1.3.0", only_flags(&["binaries"]), yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert!(detail_of(&out, "binaries").contains("upgrade-prep"));
    // H9: one full stop at the end, not two (the refusal's own sentence ends in one).
    assert!(
        detail_of(&out, "binaries").ends_with('.') && !detail_of(&out, "binaries").contains(".."),
        "{}",
        detail_of(&out, "binaries")
    );
    assert_eq!(
        bytes(&tad.join("bin/tadpole")),
        before,
        "nothing was replaced"
    );
}

#[test]
fn a_failed_check_with_the_service_clears_the_mark_of_a_split_no_service_preparation() {
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    let tad = s.home.path().join(".tadpole");
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    // The preparation is made without the service; the rest is done with it.
    let prep = Flags {
        only: only(&["upgrade-prep"]),
        no_service: true,
        ..Flags::default()
    };
    assert_eq!(run_as(&s, &host, "1.3.0", prep, yes()).code, exit::OK);
    assert_eq!(before_record(&s, "1.2.3")["prepared_without_service"], true);
    for id in ["binaries", "shim", "service"] {
        let flags = Flags {
            only: only(&[id]),
            ..Flags::default()
        };
        let out = run_as(&s, &host, "1.3.0", flags, yes());
        assert_eq!(out.code, exit::OK, "{id}: {}", out.text);
    }
    // The real check runs and fails.
    host.doctor_failing
        .borrow_mut()
        .push("service: broken".into());
    let verify = Flags {
        only: only(&["upgrade-verify"]),
        ..Flags::default()
    };
    let out = run_as(&s, &host, "1.3.0", verify, yes());
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert_eq!(
        before_record(&s, "1.2.3")["prepared_without_service"],
        false
    );
    assert_eq!(before_record(&s, "1.2.3")["verified"], false);
    // A later run without the service must not turn that failure into "installed but not checked".
    let no_service = Flags {
        no_service: true,
        ..Flags::default()
    };
    let out = run_as(&s, &host, "1.3.0", no_service, yes());
    assert_eq!(status_of(&out, "upgrade-verify"), "skipped", "{}", out.text);
    assert_eq!(before_record(&s, "1.2.3")["verified"], false);
    let m = Manifest::load(&tad.join("install.json")).unwrap().unwrap();
    assert_eq!(m.version, "1.2.3", "install.json did not move forward");
}

#[test]
fn a_no_service_verify_for_another_version_does_not_settle_the_split_h11() {
    // The kept copy was prepared without the service for 1.3.0. A call for 1.4.0 is not that
    // upgrade: it must not record 1.4.0 as installed, nor settle the record of 1.3.0.
    let s = scratch();
    let host = Fake::good();
    let tad = s.home.path().join(".tadpole");
    let no_service = Flags {
        no_service: true,
        ..Flags::default()
    };
    run_as(&s, &host, "1.2.3", no_service.clone(), yes());
    new_build(&s, "v2");
    for id in ["upgrade-prep", "binaries", "shim"] {
        let flags = Flags {
            only: only(&[id]),
            ..no_service.clone()
        };
        let out = run_as(&s, &host, "1.3.0", flags, yes());
        assert_eq!(out.code, exit::OK, "{id}: {}", out.text);
    }
    assert_eq!(before_record(&s, "1.2.3")["prepared_without_service"], true);
    let flags = Flags {
        only: only(&["upgrade-verify"]),
        ..no_service
    };
    let out = run_as(&s, &host, "1.4.0", flags, yes());
    assert_eq!(status_of(&out, "upgrade-verify"), "skipped", "{}", out.text);
    assert_eq!(before_record(&s, "1.2.3")["verified"], false);
    let m = Manifest::load(&tad.join("install.json")).unwrap().unwrap();
    assert_ne!(
        m.version, "1.4.0",
        "the record did not move to a version nobody prepared"
    );
}

#[test]
fn a_second_try_without_the_service_after_a_first_with_it_is_still_a_split_no_service_upgrade_h11()
{
    // First try with the service: the preparation is made and the call stops there. The second
    // try runs without it and finds the kept copy of the interrupted upgrade: the record must
    // now say the split belongs to a run without the service, or the new version is never
    // recorded as installed.
    let s = scratch();
    let host = Fake::good();
    let tad = s.home.path().join(".tadpole");
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    let prep = |no_service: bool| Flags {
        only: only(&["upgrade-prep"]),
        no_service,
        ..Flags::default()
    };
    assert_eq!(
        run_as(&s, &host, "1.3.0", prep(false), yes()).code,
        exit::OK
    );
    assert_eq!(
        before_record(&s, "1.2.3")["prepared_without_service"],
        false
    );
    let out = run_as(&s, &host, "1.3.0", prep(true), yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert!(
        detail_of(&out, "upgrade-prep").contains("interrupted upgrade"),
        "{}",
        out.text
    );
    assert_eq!(before_record(&s, "1.2.3")["prepared_without_service"], true);
    for id in ["binaries", "shim", "upgrade-verify"] {
        let flags = Flags {
            only: only(&[id]),
            no_service: true,
            ..Flags::default()
        };
        let out = run_as(&s, &host, "1.3.0", flags, yes());
        assert_eq!(out.code, exit::OK, "{id}: {}", out.text);
        assert_eq!(status_of(&out, id), "done", "{id}: {}", out.text);
    }
    assert_eq!(before_record(&s, "1.2.3")["verified"], "skipped");
    let m = Manifest::load(&tad.join("install.json")).unwrap().unwrap();
    assert_eq!(m.version, "1.3.0");
}

// ---- the record lock (#581 item 1, #605, audit G2) ---------------------------------------------

const ZLINE: &str =
    "export PATH=\"$HOME/.tadpole/shimbin:$HOME/.tadpole/bin:$PATH\" # added by Tadpole";

/// What `tadpole launchers setup claude_desktop --add-path-line` writes, record first, then the
/// line (`launchers/wire.rs`), done by hand so the test controls the moment.
fn launchers_setup_by_hand(home: &Path) {
    let path = home.join(".tadpole/install.json");
    let rc = home.join(".zprofile");
    let mut m = Manifest::load(&path).unwrap().unwrap();
    m.path_line = Some(super::manifest::PathLine {
        file: rc.display().to_string(),
        line: ZLINE.into(),
        created: true,
        by_launchers: true,
        added_newline: None,
    });
    m.launchers.insert(
        "claude_desktop".into(),
        super::manifest::LauncherRecord {
            mechanism: "path_line".into(),
            file: rc.display().to_string(),
            line: ZLINE.into(),
            set_up_at: "2027-01-15T08:00:00Z".into(),
            relaunch_required: false,
        },
    );
    m.save(&path).unwrap();
    std::fs::write(&rc, format!("{ZLINE}\n")).unwrap();
}

fn launchers_record_kept(s: &Scratch) {
    let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    assert!(m.launchers.contains_key("claude_desktop"), "{m:?}");
    assert!(
        m.path_line.as_ref().is_some_and(|p| p.by_launchers),
        "{m:?}"
    );
}

/// A finished install with the PATH line left out and the service stopped since, so a second
/// run has the line (its own question) and the service start (a save after it) to do.
fn installed_without_the_line(s: &Scratch, host: &Fake) {
    let out = setup_run(&mut with_shell(s, host, "zsh"), yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(status_of(&out, "path-line"), "skipped");
    host.answers.set(false);
}

#[test]
fn a_launchers_setup_while_setup_asks_stops_setup_and_loses_no_record() {
    // Audit G2 (b): before the lock, the stale record setup read at step 0 was saved again
    // after a later step, without the launcher entry and without `path_line`.
    let s = scratch();
    let host = Fake::good();
    installed_without_the_line(&s, &host);
    let home = s.home.path().to_path_buf();
    let mut asked = Vec::new();
    let out = run(
        &mut with_shell(&s, &host, "zsh"),
        Options::default(),
        true,
        &mut |q| {
            asked.push(q.to_string());
            if q.starts_with("Make these changes?") {
                launchers_setup_by_hand(&home);
            }
            Ok(true)
        },
    )
    .unwrap();
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert_eq!(out.json["outcome"], "stopped", "{}", out.json);
    assert_eq!(out.json["changed"], false, "{}", out.json);
    assert!(out.text.contains("changed after"), "{}", out.text);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(!host.answers.get(), "the service was not started");
    launchers_record_kept(&s);
}

#[test]
fn a_launchers_setup_while_setup_asks_about_the_line_stops_setup_there() {
    // The step's own question is asked in the middle of the run: the lock is let go for it
    // (never held while a person thinks), then taken again and the record read again.
    let s = scratch();
    let host = Fake::good();
    installed_without_the_line(&s, &host);
    let home = s.home.path().to_path_buf();
    let out = run(
        &mut with_shell(&s, &host, "zsh"),
        Options::default(),
        true,
        &mut |q| {
            if q.starts_with("Add this one line") {
                assert!(
                    !super::manifest::is_locked(&home),
                    "the lock is not held while a person is asked"
                );
                launchers_setup_by_hand(&home);
                return Ok(false);
            }
            Ok(true)
        },
    )
    .unwrap();
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert_eq!(out.json["outcome"], "stopped", "{}", out.json);
    assert!(out.text.contains("changed after"), "{}", out.text);
    assert!(!host.answers.get(), "the service was not started");
    launchers_record_kept(&s);
}

#[test]
fn setup_holds_the_record_lock_while_it_applies_and_a_second_setup_waits_then_stops() {
    let s = scratch();
    let host = Fake::good();
    *host.lock_probe.borrow_mut() = Some(s.home.path().to_path_buf());
    let out = setup_run(&mut ctx(&s, &host), yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    let seen = host.locked_at.borrow().clone();
    assert!(!seen.is_empty() && seen.iter().all(|&l| l), "{seen:?}");
    assert!(
        !super::manifest::is_locked(s.home.path()),
        "released at the end"
    );

    // #605: a second setup (`--only` or not) while another holds the lock changes nothing.
    host.answers.set(false);
    let before = bytes(&s.home.path().join(".tadpole/install.json"));
    let held = super::manifest::lock(s.home.path()).unwrap();
    let out = setup_run(&mut ctx(&s, &host), yes());
    drop(held);
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert!(
        out.text.contains("another Tadpole change is running"),
        "{}",
        out.text
    );
    assert!(!host.answers.get(), "the service was not started");
    assert_eq!(bytes(&s.home.path().join(".tadpole/install.json")), before);
}

#[test]
fn a_launchers_setup_while_rollback_asks_stops_the_rollback_and_loses_no_record() {
    // Audit G2 (c).
    let s = scratch();
    let host = Fake::good();
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    run_as(&s, &host, "1.3.0", Flags::default(), yes());
    let tad = s.home.path().join(".tadpole");
    let now = bytes(&tad.join("bin/tadpole"));
    host.calls.borrow_mut().clear();
    let home = s.home.path().to_path_buf();
    let mut c = ctx(&s, &host);
    c.version = "1.3.0";
    c.flags.rollback = true;
    let out = run(&mut c, Options::default(), true, &mut |_| {
        launchers_setup_by_hand(&home);
        Ok(true)
    })
    .unwrap();
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert!(out.text.contains("changed after"), "{}", out.text);
    assert_eq!(bytes(&tad.join("bin/tadpole")), now);
    assert!(host.calls.borrow().is_empty(), "{:?}", host.calls.borrow());
    launchers_record_kept(&s);

    // Unchanged meanwhile: the rollback goes through, under the lock, and keeps the record.
    *host.lock_probe.borrow_mut() = Some(home.clone());
    let mut c = ctx(&s, &host);
    c.version = "1.3.0";
    c.flags.rollback = true;
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    let seen = host.locked_at.borrow().clone();
    assert!(!seen.is_empty() && seen.iter().all(|&l| l), "{seen:?}");
    launchers_record_kept(&s);
}

// ---- a record written by a newer build (#581 item 3, audit G2) ---------------------------------

/// A schema-1 record as a later build could write it: one launcher wired through the PATH line
/// (with a field this build does not know), one through a mechanism this build does not know.
fn record_from_a_newer_build() -> Value {
    let mut doc = full_manifest().to_json();
    doc["launchers"] = json!({
        "claude_desktop": {
            "mechanism": "path_line",
            "file": "/h/.zprofile",
            "line": "export PATH=\"$HOME/x:$PATH\" # added by Tadpole",
            "set_up_at": "2027-01-15T08:00:00Z",
            "relaunch_required": false,
            "added_newline": true
        },
        "vscode": {
            "mechanism": "launchctl_setenv",
            "variable": "PATH",
            "set_up_at": "2027-02-01T08:00:00Z"
        }
    });
    doc
}

#[test]
fn a_launcher_entry_of_an_unknown_mechanism_is_kept_as_it_was_not_refused() {
    let doc = record_from_a_newer_build();
    let m = Manifest::from_json(&doc.to_string()).expect("a newer launcher entry is tolerated");
    // The one this build knows is read; the field it does not know is ignored.
    assert_eq!(
        m.launchers.keys().collect::<Vec<_>>(),
        vec!["claude_desktop"]
    );
    // The one it does not know is kept, byte for byte, and written back as it was.
    assert_eq!(m.foreign_launchers().collect::<Vec<_>>(), vec!["vscode"]);
    let back = m.to_json();
    assert_eq!(back["launchers"]["vscode"], doc["launchers"]["vscode"]);
    assert_eq!(Manifest::from_json(&back.to_string()).unwrap(), m);

    // An entry of the known mechanism that misses what undo needs is still refused, and so is
    // one that does not say its mechanism: those are damage, not a newer layout.
    for broken in [
        json!({"mechanism": "path_line", "set_up_at": "x"}),
        json!({"file": "/h/.zprofile", "line": "l", "set_up_at": "x"}),
    ] {
        let mut doc = full_manifest().to_json();
        doc["launchers"] = json!({ "claude_desktop": broken });
        let why = Manifest::from_json(&doc.to_string()).unwrap_err();
        assert!(why.contains("`claude_desktop` is incomplete"), "{why}");
    }
}

#[test]
fn setup_add_path_line_takes_over_a_line_launchers_added_g8() {
    // Audit G8: without this, setup said "done" and the line stayed `by_launchers`, so a later
    // `tadpole launchers undo` removed a line the person had also asked `tadpole setup` for.
    let s = scratch();
    let host = Fake::good();
    installed_without_the_line(&s, &host);
    launchers_setup_by_hand(s.home.path());
    let rc = s.home.path().join(".zprofile");
    let before = bytes(&rc);
    let record = || {
        Manifest::load(&s.home.path().join(".tadpole/install.json"))
            .unwrap()
            .unwrap()
            .path_line
            .unwrap()
    };

    // Plain `tadpole setup`: the line is in place, and stays the launchers' line.
    let out = setup_run(&mut with_shell(&s, &host, "zsh"), yes());
    assert_eq!(status_of(&out, "path-line"), "already_done", "{}", out.text);
    assert!(record().by_launchers);

    // `--add-path-line`: setup takes the line as its own; nothing is written to the file, and
    // `created` (the launchers made the file for it) is kept, so uninstall still tidies it.
    let mut c = with_shell(&s, &host, "zsh");
    c.flags.add_path_line = true;
    let preview = run(
        &mut c,
        Options {
            dry_run: true,
            yes: false,
        },
        false,
        &mut no_questions(),
    )
    .unwrap();
    assert_eq!(
        status_of(&preview, "path-line"),
        "would_do",
        "{}",
        preview.text
    );
    assert!(
        detail_of(&preview, "path-line").contains("tadpole launchers setup"),
        "{}",
        preview.text
    );
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "path-line"), "done", "{}", out.text);
    let now = record();
    assert!(!now.by_launchers, "{now:?}");
    assert!(now.created, "{now:?}");
    assert_eq!(bytes(&rc), before);
    // And a third run has nothing left to do for it.
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "path-line"), "already_done", "{}", out.text);
}

#[test]
fn rollback_to_a_version_that_does_not_know_the_launcher_records_says_so_first_g10() {
    // Audit G10: alpha.1's setup rewrites install.json without `launchers`, `by_launchers` and
    // `created`. Whether the kept version knows them is read from its own `tadpole` program.
    let dry = Options {
        dry_run: true,
        yes: false,
    };
    let roll = |s: &Scratch, host: &Fake| {
        let mut c = ctx(s, host);
        c.version = "1.3.0";
        c.flags.rollback = true;
        run(&mut c, dry, false, &mut no_questions()).unwrap()
    };
    // The kept 1.2.3 is a program without the field names: the plan warns, before any question.
    let s = scratch();
    let host = Fake::good();
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2 knows by_launchers");
    run_as(&s, &host, "1.3.0", Flags::default(), yes());
    launchers_setup_by_hand(s.home.path());
    let out = roll(&s, &host);
    assert!(
        out.text.contains("Version 1.2.3 does not keep")
            && out.text.contains("Claude (desktop)")
            && out.text.contains("tadpole launchers undo all"),
        "{}",
        out.text
    );
    assert!(out.json["warning"].is_string(), "{}", out.json);
    // A `--yes` run never shows the plan: the result says it too.
    let mut c = ctx(&s, &host);
    c.version = "1.3.0";
    c.flags.rollback = true;
    let done = setup_run(&mut c, yes());
    assert_eq!(done.json["outcome"], "rolled_back", "{}", done.text);
    assert_eq!(done.json["warning"], out.json["warning"]);
    assert!(
        done.text.contains("Version 1.2.3 does not keep"),
        "{}",
        done.text
    );

    // No launcher record, nothing created: nothing to lose, no warning.
    let s = scratch();
    let host = Fake::good();
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    run_as(&s, &host, "1.3.0", Flags::default(), yes());
    let out = roll(&s, &host);
    assert!(!out.text.contains("does not keep"), "{}", out.text);
    assert!(out.json.get("warning").is_none(), "{}", out.json);

    // The kept version knows the fields: no warning either.
    let s = scratch();
    let host = Fake::good();
    new_build(&s, "v1 reads by_launchers");
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2 reads by_launchers");
    run_as(&s, &host, "1.3.0", Flags::default(), yes());
    launchers_setup_by_hand(s.home.path());
    let out = roll(&s, &host);
    assert!(!out.text.contains("does not keep"), "{}", out.text);
}

// #627: removing the post-stop wait must fail this upgrade before any copies.
#[test]
fn upgrade_waits_for_slow_shutdown_before_keeping_and_replacing_programs() {
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    assert_eq!(
        run_as(&s, &host, "1.2.3", Flags::default(), yes()).code,
        exit::OK
    );
    let installed = s.home.path().join(".tadpole/bin/tadpole");
    let old = bytes(&installed);
    new_build(&s, "v2");
    host.shutdown_polls.set(3);
    let out = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_ne!(bytes(&installed), old);
    assert_eq!(
        bytes(&s.home.path().join(".tadpole/previous/1.2.3/bin/tadpole")),
        old
    );
}

// #627: rollback must also wait before replacing any installed program.
#[test]
fn rollback_waits_for_slow_shutdown_before_restoring_programs() {
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    let installed = s.home.path().join(".tadpole/bin/tadpole");
    let old = bytes(&installed);
    new_build(&s, "v2");
    run_as(&s, &host, "1.3.0", Flags::default(), yes());
    host.shutdown_polls.set(3);
    let out = roll_back(&s, &host, false);
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(bytes(&installed), old);
}

#[test]
fn upgrade_timeout_keeps_programs_and_state_then_a_half_stopped_rerun_continues() {
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    let tad = s.home.path().join(".tadpole");
    let old = bytes(&tad.join("bin/tadpole"));
    let state = bytes(
        &s.home
            .path()
            .join("Library/Application Support/Tadpole/registry.db"),
    );
    new_build(&s, "v2");
    host.shutdown_polls.set(1_000);
    let out = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert!(out.text.contains("4242"), "{}", out.text);
    assert_eq!(bytes(&tad.join("bin/tadpole")), old);
    assert_eq!(
        bytes(
            &s.home
                .path()
                .join("Library/Application Support/Tadpole/registry.db")
        ),
        state
    );
    assert!(!tad.join("previous").exists());
    // The first run stopped the agent; shutdown has now finished. No second stop is needed.
    host.shutdown_polls.set(0);
    let out = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(bytes(&tad.join("previous/1.2.3/bin/tadpole")), old);
}

#[test]
fn rollback_timeout_keeps_the_new_programs_and_live_state() {
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    run_as(&s, &host, "1.3.0", Flags::default(), yes());
    let tad = s.home.path().join(".tadpole");
    let current = bytes(&tad.join("bin/tadpole"));
    host.shutdown_polls.set(1_000);
    let out = roll_back(&s, &host, true);
    assert_ne!(out.code, exit::OK, "{}", out.text);
    assert!(out.text.contains("4242"), "{}", out.text);
    assert_eq!(bytes(&tad.join("bin/tadpole")), current);
    assert!(!kept_at_rollback(&s).exists());
}

#[test]
fn rollback_stop_error_refuses_without_replacing_anything() {
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    run_as(&s, &host, "1.3.0", Flags::default(), yes());
    let installed = s.home.path().join(".tadpole/bin/tadpole");
    let current = bytes(&installed);
    let registry = state_dir_of(&s).join("registry.db");
    std::fs::write(&registry, b"newer live state").unwrap();
    // Both a bootout error and the real adapter's internal stop timeout return Err here.
    host.stop_fails.set(true);
    let out = roll_back(&s, &host, true);
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert_eq!(out.json["outcome"], "refused");
    assert!(
        out.text.contains("Nothing has been replaced"),
        "{}",
        out.text
    );
    assert_eq!(bytes(&installed), current);
    assert_eq!(bytes(&registry), b"newer live state");
    assert!(!kept_at_rollback(&s).exists());
}

#[test]
fn rollback_refuses_a_helper_that_cannot_preserve_shell_records_before_stopping() {
    let s = scratch();
    let host = Fake::good();
    verified_upgrade(&s, &host);
    host.calls.borrow_mut().clear();
    let dir = s.home.path().join(".tadpole");
    let path = dir.join("install.json");
    let mut m = Manifest::load(&path).unwrap().unwrap();
    m.records = Some(m.shell_records());
    m.save(&path).unwrap();
    let before = bytes(&path);
    let cli = bytes(&dir.join("bin/tadpole"));
    for dry_run in [true, false] {
        let mut c = ctx(&s, &host);
        c.flags.rollback = true;
        let out = setup_run(&mut c, Options { yes: true, dry_run });
        assert_eq!(out.code, exit::REFUSED, "{}", out.text);
        assert!(out.text.contains("PATH"));
        assert!(host.calls.borrow().is_empty());
        assert_eq!(bytes(&path), before);
        assert_eq!(bytes(&dir.join("bin/tadpole")), cli);
    }
}

#[test]
fn rollback_to_a_compatible_reader_preserves_shell_records() {
    let s = scratch();
    let host = Fake::good();
    new_build(&s, "Tadpole:install.json:shell-records:v2");
    let old = verified_upgrade(&s, &host);
    let path = s.home.path().join(".tadpole/install.json");
    launchers_setup_by_hand(s.home.path());
    let mut m = Manifest::load(&path).unwrap().unwrap();
    let records = m.shell_records();
    m.records = Some(records.clone());
    m.path_line = None;
    m.launchers.clear();
    m.save(&path).unwrap();
    let mut c = ctx(&s, &host);
    c.flags.rollback = true;
    c.version = "1.3.0";
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_rolled_back_to(&s, &old);
    assert_eq!(
        Manifest::load(&path).unwrap().unwrap().records,
        Some(records)
    );
}

#[test]
fn split_upgrade_rejects_a_stale_snapshot_after_the_service_runs_again() {
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    *host.snapshot.borrow_mut() = Some(snap(2, 7));
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    let step = |ids: &[&str]| {
        run_as(
            &s,
            &host,
            "1.3.0",
            Flags {
                only: only(ids),
                ..Flags::default()
            },
            yes(),
        )
    };
    let prep = step(&["upgrade-prep"]);
    assert_eq!(prep.code, exit::OK, "{}", prep.text);
    assert!(!host.answers.get());
    let installed = step(&["binaries", "shim", "service"]);
    assert_eq!(installed.code, exit::OK, "{}", installed.text);
    assert!(host.answers.get());
    // #605: a worktree appears while the service is up between --only calls.
    *host.snapshot.borrow_mut() = Some(snap(2, 8));
    let out = step(&["upgrade-verify"]);
    assert_eq!(status_of(&out, "upgrade-verify"), "failed", "{}", out.text);
    assert!(
        out.text.contains("worktrees was 7 and is now 8"),
        "{}",
        out.text
    );
    assert_ne!(out.code, exit::OK);
    let record = before_record(&s, "1.2.3");
    assert_eq!(record["verified"], false);
    assert_eq!(record["before"]["worktrees"], 7);
    assert_eq!(
        Manifest::load(&s.home.path().join(".tadpole/install.json"))
            .unwrap()
            .unwrap()
            .version,
        "1.2.3"
    );
}

#[test]
fn setup_uninstall_restores_only_an_unchanged_missing_newline() {
    for (prefix, after, want) in [
        ("# mine", "", "# mine"),
        ("# mine", "alias g=git\n", "# mine\nalias g=git\n"),
        ("# changed", "", "# changed\n"),
    ] {
        let s = scratch();
        let host = Fake::good();
        let file = s.home.path().join(".zprofile");
        std::fs::write(&file, "# mine").unwrap();
        let mut c = with_shell(&s, &host, "zsh");
        c.flags.add_path_line = true;
        let out = setup_run(&mut c, yes());
        assert_eq!(out.code, exit::OK, "{}", out.text);
        let body = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, body.replace("# mine", prefix) + after).unwrap();
        let out = crate::uninstall::run(
            &crate::uninstall::Env {
                home: s.home.path().to_owned(),
                services: &host,
                purger: &NoPurge,
            },
            crate::uninstall::Options {
                yes: true,
                ..Default::default()
            },
            false,
            &mut no_questions(),
        )
        .unwrap();
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert_eq!(bytes(&file), want.as_bytes());
    }
}

#[test]
fn setup_cannot_append_in_place_when_staging_fails() {
    let s = scratch();
    let host = Fake::good();
    let file = s.home.path().join(".zprofile");
    std::fs::write(&file, "# mine").unwrap();
    let occupied = s
        .home
        .path()
        .join(format!(".tadpole-shell-{}", std::process::id()));
    std::fs::write(&occupied, "keep").unwrap();
    let mut c = with_shell(&s, &host, "zsh");
    c.flags.add_path_line = true;
    let out = setup_run(&mut c, yes());
    assert_eq!(status_of(&out, "path-line"), "failed", "{}", out.text);
    assert_eq!(bytes(&file), b"# mine");
    assert_eq!(bytes(&occupied), b"keep");
}

#[test]
fn published_line_sync_failure_reports_change_in_only_mode() {
    let s = scratch();
    let host = Fake::good();
    installed_without_the_line(&s, &host);
    let mut c = with_shell(&s, &host, "zsh");
    c.flags.only = only(&["path-line"]);
    c.flags.add_path_line = true;
    shell_inventory::write::FAIL_DIR_SYNC.with(|fail| fail.set(true));
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert_eq!(status_of(&out, "path-line"), "failed");
    assert!(path_line::has_line(
        &s.home.path().join(".zprofile"),
        path_line::Shell::Zsh.line()
    ));
    assert!(
        Manifest::load(&s.home.path().join(".tadpole/install.json"))
            .unwrap()
            .unwrap()
            .appended
    );
    assert_eq!(out.json["changed"], true, "{}", out.text);
}

// ---- #871: rollback to a version-1 helper that keeps unknown entries (option B) -------------

const KEEPER: &str =
    "lists programs that a newer Tadpole set up in a way this version does not know";

/// Version 1.2.3 (kept) keeps unknown launcher entries; 1.3.0 recorded the zsh line from
/// 1.2.3 and a bash line it wrote itself, which Codex relies on together with the zsh line.
fn upgraded_with_a_newer_line(
    s: &Scratch,
    host: &Fake,
) -> (OldInstall, super::manifest::records::Records) {
    use super::manifest::records::{Dependency, Line, Origin, Placement};
    new_build(s, KEEPER);
    let old = verified_upgrade(s, host);
    launchers_setup_by_hand(s.home.path());
    let path = s.home.path().join(".tadpole/install.json");
    let mut m = Manifest::load(&path).unwrap().unwrap();
    let mut records = m.shell_records();
    let bash = s.home.path().join(".bash_profile").display().to_string();
    let zsh = s.home.path().join(".zprofile").display().to_string();
    records.lines.insert(
        bash.clone(),
        Line {
            shell: Some(path_line::Shell::Bash),
            line: path_line::Shell::Bash.line().into(),
            created: true,
            setup: false,
            origin: Origin::Tadpole,
            placement: Some(Placement {
                target: bash.clone(),
                device: 1,
                inode: 2,
                separator: false,
                before: "ab".repeat(32),
                after: "cd".repeat(32),
            }),
        },
    );
    records.launchers.insert(
        "codex_desktop".into(),
        Dependency {
            files: [bash.clone(), zsh].into(),
            unresolved: None,
            set_up_at: "2027-01-16T08:00:00Z".into(),
            relaunch_required: false,
        },
    );
    std::fs::write(&bash, format!("{}\n", path_line::Shell::Bash.line())).unwrap();
    m.records = Some(records.clone());
    m.path_line = None;
    m.launchers.clear();
    m.save(&path).unwrap();
    host.calls.borrow_mut().clear();
    (old, records)
}

#[test]
fn rollback_to_a_keeper_hands_it_the_older_layout_and_says_what_it_will_refuse() {
    let s = scratch();
    let host = Fake::good();
    let (old, records) = upgraded_with_a_newer_line(&s, &host);
    let path = s.home.path().join(".tadpole/install.json");
    let before = bytes(&path);
    let mut c = ctx(&s, &host);
    c.flags.rollback = true;
    c.version = "1.3.0";
    let dry = setup_run(
        &mut c,
        Options {
            yes: true,
            dry_run: true,
        },
    );
    assert_eq!(dry.code, exit::OK, "{}", dry.text);
    assert_eq!(bytes(&path), before);
    assert!(dry.text.contains("~/.bash_profile"), "{}", dry.text);
    assert!(dry.text.contains("refuse until you update"), "{}", dry.text);
    assert!(
        dry.text.contains("--remove-added-shell-lines"),
        "{}",
        dry.text
    );
    let bash = s.home.path().join(".bash_profile").display().to_string();
    assert_eq!(dry.json["shell_records"]["carried"], json!([bash]));

    let mut c = ctx(&s, &host);
    c.flags.rollback = true;
    c.version = "1.3.0";
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_rolled_back_to(&s, &old);
    assert!(out.text.contains("# added by Tadpole"), "{}", out.text);
    let text = std::fs::read_to_string(&path).unwrap();
    let doc: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(doc["schema"], 1);
    assert_eq!(doc["version"], "1.2.3");
    assert_eq!(doc["launchers"]["claude_desktop"]["mechanism"], "path_line");
    let old_reader = super::manifest::alpha3_codec::Manifest::from_json(&text).unwrap();
    assert_eq!(old_reader.to_json(), doc);
    assert_eq!(
        old_reader.foreign_launchers().collect::<Vec<_>>(),
        [super::manifest::CARRIER_ID]
    );
    // Forward again: everything is back, in this version's view.
    let forward = Manifest::load(&path).unwrap().unwrap();
    assert!(forward.carried());
    assert_eq!(forward.shell_records(), records);
}

#[test]
fn rollback_refuses_before_stopping_when_the_records_cannot_take_the_older_layout() {
    let s = scratch();
    let host = Fake::good();
    upgraded_with_a_newer_line(&s, &host);
    let path = s.home.path().join(".tadpole/install.json");
    let mut m = Manifest::load(&path).unwrap().unwrap();
    m.records.as_mut().unwrap().pending = Some(json!({"kind": "shell-delta-1"}));
    m.save(&path).unwrap();
    let before = bytes(&path);
    let cli = bytes(&s.home.path().join(".tadpole/bin/tadpole"));
    for dry_run in [true, false] {
        let mut c = ctx(&s, &host);
        c.flags.rollback = true;
        let out = setup_run(&mut c, Options { yes: true, dry_run });
        assert_eq!(out.code, exit::REFUSED, "{}", out.text);
        assert!(out.text.contains("interrupted PATH change"), "{}", out.text);
        assert!(host.calls.borrow().is_empty());
        assert_eq!(bytes(&path), before);
        assert_eq!(bytes(&s.home.path().join(".tadpole/bin/tadpole")), cli);
    }
}

#[test]
fn removing_the_added_lines_stops_before_any_program_returns_when_a_line_changed() {
    let s = scratch();
    let host = Fake::good();
    upgraded_with_a_newer_line(&s, &host);
    let tad = s.home.path().join(".tadpole");
    let cli = bytes(&tad.join("bin/tadpole"));
    let bash = s.home.path().join(".bash_profile");
    let line = bytes(&bash);
    // The recorded placement does not match this file, so the exact line is not provably ours.
    let mut c = ctx(&s, &host);
    c.flags.rollback = true;
    c.flags.remove_added_shell_lines = true;
    let out = setup_run(&mut c, yes());
    assert_ne!(out.code, exit::OK, "{}", out.text);
    assert_eq!(
        bytes(&tad.join("bin/tadpole")),
        cli,
        "no program was put back"
    );
    assert_eq!(bytes(&bash), line);
    assert!(Manifest::load(&tad.join("install.json"))
        .unwrap()
        .unwrap()
        .records
        .is_some());
}

#[test]
fn removing_added_lines_without_newer_lines_is_refused() {
    let s = scratch();
    let host = Fake::good();
    verified_upgrade(&s, &host);
    let path = s.home.path().join(".tadpole/install.json");
    let before = bytes(&path);
    let mut c = ctx(&s, &host);
    c.flags.rollback = true;
    c.flags.remove_added_shell_lines = true;
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert!(
        out.text.contains("leave out --remove-added-shell-lines"),
        "{}",
        out.text
    );
    assert_eq!(bytes(&path), before);
}

#[test]
fn retire_rollback_moves_the_kept_version_aside_only_when_asked() {
    let s = scratch();
    let host = Fake::good();
    verified_upgrade(&s, &host);
    let tad = s.home.path().join(".tadpole");
    let kept = tad.join("previous/1.2.3");
    let retire = |dry_run: bool| {
        let mut c = ctx(&s, &host);
        c.flags.retire_rollback = true;
        setup_run(&mut c, Options { yes: true, dry_run })
    };
    let dry = retire(true);
    assert_eq!(dry.code, exit::OK, "{}", dry.text);
    assert!(
        dry.text.contains("no longer roll back to 1.2.3"),
        "{}",
        dry.text
    );
    assert!(kept.join("before.json").is_file());
    let mut c = ctx(&s, &host);
    c.flags.retire_rollback = true;
    let ask = Options {
        yes: false,
        dry_run: false,
    };
    assert!(
        run(&mut c, ask, false, &mut no_questions()).is_err(),
        "no terminal and no --yes"
    );
    let mut c = ctx(&s, &host);
    c.flags.retire_rollback = true;
    let declined = run(&mut c, ask, true, &mut |_| Ok(false)).unwrap();
    assert_eq!(declined.json["outcome"], "declined");
    assert!(kept.join("before.json").is_file());
    let out = retire(false);
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert!(!kept.exists());
    let moved: Vec<_> = std::fs::read_dir(tad.join("retired"))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(moved.len(), 1);
    assert!(moved[0].file_name().to_string_lossy().starts_with("1.2.3-"));
    assert!(moved[0].path().join("bin/tadpole").is_file());
    let rollback = roll_back(&s, &host, false);
    assert_eq!(rollback.code, exit::REFUSED, "{}", rollback.text);
    assert_eq!(retire(false).code, exit::REFUSED);
}

#[test]
fn retire_rollback_waits_for_an_unfinished_rollback() {
    let s = scratch();
    let host = Fake::good();
    verified_upgrade(&s, &host);
    let record = s.home.path().join(".tadpole/previous/1.2.3/before.json");
    let mut doc: Value = serde_json::from_slice(&bytes(&record)).unwrap();
    doc["rolling_back"] = json!(true);
    std::fs::write(&record, doc.to_string()).unwrap();
    let mut c = ctx(&s, &host);
    c.flags.retire_rollback = true;
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert!(out.text.contains("has not finished"), "{}", out.text);
    assert!(record.is_file());
}

#[test]
fn retire_rollback_accepts_an_upgrade_settled_without_the_service_and_waits_for_an_unchecked_one() {
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    run_as(&s, &host, "1.2.3", Flags::default(), yes());
    new_build(&s, "v2");
    let quiet = Flags {
        no_service: true,
        ..Flags::default()
    };
    let out = run_as(&s, &host, "1.3.0", quiet, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    let tad = s.home.path().join(".tadpole");
    let record = tad.join("previous/1.2.3/before.json");
    let mut doc: Value = serde_json::from_slice(&bytes(&record)).unwrap();
    assert_eq!(doc["verified"], json!("skipped"));
    // Not checked yet: wait.
    let settled = doc.clone();
    doc["verified"] = json!(false);
    std::fs::write(&record, doc.to_string()).unwrap();
    let retire = || {
        let mut c = ctx(&s, &host);
        c.flags.retire_rollback = true;
        setup_run(&mut c, yes())
    };
    let out = retire();
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert!(record.is_file());
    // Settled without the service: done, so it can be retired.
    std::fs::write(&record, settled.to_string()).unwrap();
    let out = retire();
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert!(!tad.join("previous/1.2.3").exists());
}

// ---- the automatic update finish (#909): see tests/finish.rs ------------------------------------
mod finish;
