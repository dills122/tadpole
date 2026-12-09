//! Engine, preflight and manifest tests, on a fake machine and a scratch HOME.

use std::cell::{Cell, RefCell};
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, UNIX_EPOCH};

use super::manifest::{rfc3339_utc, AgentEntry, FileEntry, Manifest, PathLine};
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
    agent: RefCell<Option<PathBuf>>,
    app_login: RefCell<Option<PathBuf>>,
    calls: RefCell<Vec<String>>,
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
            agent: RefCell::new(None),
            app_login: RefCell::new(None),
            calls: RefCell::new(Vec::new()),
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
        Some("git version 2.50.1".into())
    }
}

impl Services for Fake {
    fn answers(&self) -> bool {
        self.answers.get()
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
        self.calls
            .borrow_mut()
            .push(format!("start_plain {}", daemon.display()));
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
        self.calls.borrow_mut().push("stop_service".into());
        self.answers.set(false);
        Ok(())
    }
    fn uninstall_app_login(&self) -> Result<(), String> {
        self.calls.borrow_mut().push("uninstall_app_login".into());
        *self.app_login.borrow_mut() = None;
        Ok(())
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
        flags: Flags::default(),
        exe_dir: Some(s.src.path().to_path_buf()),
        shell_env: None,
        version: "1.2.3",
        manifest: Manifest::new("1.2.3", now),
        manifest_on_disk: false,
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
