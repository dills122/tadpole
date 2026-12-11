//! FIX-632: only disposable homes, fake programs and sockets. Never launch a service.
mod support;

use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;
use std::process::Command;

fn mode(path: &Path) -> u32 {
    path.metadata().unwrap().permissions().mode() & 0o7777
}
fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}
fn setup(home: &Path, from: &Path, mask: &str, dry: bool) -> std::process::Output {
    // Change umask in the child shell only: Rust tests run concurrently.
    let mut c = Command::new("/bin/sh");
    c.args(["-c", "umask \"$1\"; shift; exec \"$@\"", "setup", mask])
        .arg(env!("CARGO_BIN_EXE_tadpole"))
        .arg("--socket")
        .arg(home.join("none.sock"))
        .args([
            "setup",
            "--yes",
            "--no-service",
            "--only",
            "manifest",
            "--only",
            "upgrade-prep",
            "--only",
            "upgrade-verify",
            "--only",
            "binaries",
            "--only",
            "shim",
            "--from",
        ])
        .arg(from)
        .env("HOME", home)
        .env_remove("TADPOLE_SOCKET")
        .env("TADPOLE_SYSTEM_APPS_DIR", home.join("no-apps"));
    if dry {
        c.arg("--dry-run");
    }
    c.output().unwrap()
}
fn good(out: &std::process::Output) {
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
fn fixture() -> (tempfile::TempDir, tempfile::TempDir) {
    let home = tempfile::tempdir().unwrap();
    let from = tempfile::tempdir().unwrap();
    support::stand_in_programs(from.path());
    (home, from)
}

#[test]
fn setup_modes_do_not_depend_on_umask() {
    for mask in ["002", "000"] {
        let (home, from) = fixture();
        good(&setup(home.path(), from.path(), mask, false));
        for dir in [".tadpole", ".tadpole/bin", ".tadpole/shimbin"] {
            assert_eq!(mode(&home.path().join(dir)), 0o755, "{mask}: {dir}");
        }
        for file in [
            "bin/tadpole",
            "bin/tadpoled",
            "shimbin/git",
            "shimbin/git-shim.conf",
            "install.json",
        ] {
            let want = if file.ends_with("conf") || file.ends_with("json") {
                0o644
            } else {
                0o755
            };
            assert_eq!(
                mode(&home.path().join(".tadpole").join(file)),
                want,
                "{mask}: {file}"
            );
        }
    }
}

#[test]
fn rerun_repairs_only_open_modes_and_says_exactly_what_changed() {
    let (home, from) = fixture();
    good(&setup(home.path(), from.path(), "022", false));
    for p in [
        ".tadpole",
        ".tadpole/bin",
        ".tadpole/shimbin",
        ".tadpole/shimbin/git",
        ".tadpole/bin/tadpole",
    ] {
        chmod(&home.path().join(p), 0o777);
    }
    chmod(&home.path().join(".tadpole/shimbin/git-shim.conf"), 0o666);
    let preview = setup(home.path(), from.path(), "000", true);
    good(&preview);
    assert_eq!(mode(&home.path().join(".tadpole/shimbin")), 0o777);
    let out = setup(home.path(), from.path(), "000", false);
    good(&out);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("tightened") && text.contains("shimbin") && text.contains("0755"),
        "{text}"
    );
    for p in [
        ".tadpole",
        ".tadpole/bin",
        ".tadpole/shimbin",
        ".tadpole/shimbin/git",
        ".tadpole/bin/tadpole",
    ] {
        assert_eq!(mode(&home.path().join(p)), 0o755, "{p}");
    }
    assert_eq!(
        mode(&home.path().join(".tadpole/shimbin/git-shim.conf")),
        0o644
    );
    // A byte-changing upgrade must also preserve modes the person made stricter.
    for p in [
        ".tadpole",
        ".tadpole/bin",
        ".tadpole/shimbin",
        ".tadpole/shimbin/git",
        ".tadpole/bin/tadpole",
    ] {
        chmod(&home.path().join(p), 0o700);
    }
    chmod(&home.path().join(".tadpole/shimbin/git-shim.conf"), 0o600);
    fs::write(from.path().join("tadpole"), "#!/bin/sh\n# newer\nexit 0\n").unwrap();
    good(&setup(home.path(), from.path(), "000", false));
    for p in [
        ".tadpole",
        ".tadpole/bin",
        ".tadpole/shimbin",
        ".tadpole/shimbin/git",
        ".tadpole/bin/tadpole",
    ] {
        assert_eq!(mode(&home.path().join(p)), 0o700, "{p}");
    }
    assert_eq!(
        mode(&home.path().join(".tadpole/shimbin/git-shim.conf")),
        0o600
    );
}

#[test]
fn setup_refuses_linked_install_folders_without_touching_the_target() {
    for rel in [
        ".tadpole",
        ".tadpole/bin",
        ".tadpole/shimbin",
        ".tadpole/bin/tadpole",
        ".tadpole/shimbin/git",
        ".tadpole/shimbin/git-shim.conf",
    ] {
        let (home, from) = fixture();
        let outside = tempfile::tempdir().unwrap();
        let link = home.path().join(rel);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(outside.path(), &link).unwrap();
        chmod(outside.path(), 0o777);
        let out = setup(home.path(), from.path(), "000", false);
        assert!(
            !out.status.success(),
            "{rel}: {}",
            String::from_utf8_lossy(&out.stdout)
        );
        assert_eq!(mode(outside.path()), 0o777);
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    }
}

#[test]
fn doctor_and_trust_report_every_writable_link_in_the_install_chain() {
    for unsafe_mode in [0o775, 0o757] {
        for rel in [
            "",
            ".tadpole",
            ".tadpole/bin",
            ".tadpole/shimbin",
            ".tadpole/shimbin/git",
            ".tadpole/shimbin/git-shim.conf",
        ] {
            let (home, from) = fixture();
            good(&setup(home.path(), from.path(), "022", false));
            let target = home.path().join(rel);
            chmod(&target, unsafe_mode);
            let path = format!(
                "{}:/usr/bin:/bin",
                home.path().join(".tadpole/shimbin").display()
            );
            let d = support::Daemon::start();
            for command in ["doctor", "trust"] {
                let run = support::tadpole_with(
                    &d.socket,
                    &[command],
                    Some(home.path()),
                    &[
                        ("HOME", home.path().as_os_str()),
                        ("PATH", std::ffi::OsStr::new(&path)),
                    ],
                    None,
                );
                assert_eq!(
                    run.code, 5,
                    "{command}, {rel}: {}{}",
                    run.stdout, run.stderr
                );
                assert!(
                    run.stdout.contains("[look]")
                        && run.stdout.contains("chmod go-w")
                        && run
                            .stdout
                            .contains(if rel.is_empty() { "home" } else { rel }),
                    "{command}, {rel}: {}",
                    run.stdout
                );
                if command == "trust" {
                    let shim_line = run
                        .stdout
                        .lines()
                        .find(|l| l.trim_start().starts_with("git shim "))
                        .unwrap();
                    assert!(
                        !shim_line.contains("matches the install record: yes"),
                        "{shim_line}"
                    );
                    let json = support::tadpole_with(
                        &d.socket,
                        &["trust", "--json"],
                        Some(home.path()),
                        &[("HOME", home.path().as_os_str())],
                        None,
                    )
                    .json();
                    assert!(json["programs"][2]["matches_install_record"].is_null());
                }
            }
            assert_eq!(mode(&target), unsafe_mode, "diagnostics must be read-only");
        }
    }
}

#[test]
fn diagnostics_do_not_trust_a_shimbin_link_outside_the_install() {
    let (home, from) = fixture();
    good(&setup(home.path(), from.path(), "022", false));
    let outside = tempfile::tempdir().unwrap();
    let shimbin = home.path().join(".tadpole/shimbin");
    fs::rename(&shimbin, outside.path().join("shimbin")).unwrap();
    symlink(outside.path().join("shimbin"), &shimbin).unwrap();
    let d = support::Daemon::start();
    let path = format!("{}:/usr/bin:/bin", shimbin.display());
    for command in ["doctor", "trust"] {
        let run = support::tadpole_with(
            &d.socket,
            &[command],
            Some(home.path()),
            &[
                ("HOME", home.path().as_os_str()),
                ("PATH", std::ffi::OsStr::new(&path)),
            ],
            None,
        );
        assert_eq!(run.code, 5, "{}{}", run.stdout, run.stderr);
        assert!(
            run.stdout.contains("[look]")
                && run.stdout.contains("link")
                && run.stdout.contains("mv "),
            "{}",
            run.stdout
        );
    }
}

#[test]
fn setup_leaves_an_open_home_and_a_hardlinked_program_unchanged() {
    let (home, from) = fixture();
    chmod(home.path(), 0o777);
    let out = setup(home.path(), from.path(), "000", false);
    assert!(!out.status.success());
    assert_eq!(mode(home.path()), 0o777);
    assert!(!home.path().join(".tadpole").exists());
    chmod(home.path(), 0o700);
    good(&setup(home.path(), from.path(), "022", false));
    let outside = tempfile::tempdir().unwrap();
    let other = outside.path().join("program");
    fs::hard_link(home.path().join(".tadpole/bin/tadpole"), &other).unwrap();
    chmod(&other, 0o777);
    let out = setup(home.path(), from.path(), "000", false);
    assert!(!out.status.success());
    assert_eq!(mode(&other), 0o777);
    assert_eq!(
        fs::read(&other).unwrap(),
        fs::read(from.path().join("tadpole")).unwrap()
    );
}

#[test]
fn an_open_but_invalid_install_record_is_never_overwritten() {
    let (home, from) = fixture();
    fs::create_dir(home.path().join(".tadpole")).unwrap();
    let record = home.path().join(".tadpole/install.json");
    fs::write(&record, "not an install record").unwrap();
    chmod(&record, 0o666);
    let out = setup(home.path(), from.path(), "000", false);
    assert!(!out.status.success());
    assert_eq!(
        fs::read_to_string(&record).unwrap(),
        "not an install record"
    );
    assert_eq!(mode(&record), 0o666);
}
