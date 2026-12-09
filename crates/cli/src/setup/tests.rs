//! Engine, preflight and manifest tests, on a fake machine and a scratch HOME.

use std::cell::RefCell;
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

/// A scratch HOME and a folder holding an executable `git` to put on the fake PATH.
struct Scratch {
    home: tempfile::TempDir,
    bin: tempfile::TempDir,
}

fn scratch() -> Scratch {
    let s = Scratch {
        home: tempfile::tempdir().unwrap(),
        bin: tempfile::tempdir().unwrap(),
    };
    let git = s.bin.path().join("git");
    std::fs::write(&git, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
    s
}

fn ctx<'a>(s: &Scratch, host: &'a Fake) -> Ctx<'a> {
    let now = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    Ctx {
        home: Some(s.home.path().to_path_buf()),
        path_env: Some(s.bin.path().as_os_str().to_os_string()),
        host,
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
    assert!(m.files.is_empty() && m.agents.is_empty() && m.path_line.is_none());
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
