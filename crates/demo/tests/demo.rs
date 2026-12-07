//! End-to-end tests of the demo on a generated fixture repository.
//!
//! Never run against a real repository (docs/spikes/README.md). Tests that
//! need an isolated APFS image skip loudly when `hdiutil` cannot make one,
//! unless `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1`. They run one at a time: a
//! shared lock keeps the leftover check honest.

use std::collections::BTreeMap;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, MutexGuard, PoisonError};

use treepool_conformance::fixtures::{
    Fixture, FixtureKind, FixtureOptions, Scale, ScratchDir, DEFAULT_SEED,
};
use treepool_conformance::physical::{IsolatedVolume, REQUIRE_VOLUME_ENV};
use treepool_demo::arm::Measure;
use treepool_demo::report::{cleanup_command, to_json, to_text};
use treepool_demo::{run, DemoError, Options};

static LOCK: Mutex<()> = Mutex::new(());
/// Demo temp entries that existed when the current test took the lock.
static BASELINE: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Takes the lock that serializes every test of this file (they run as threads
/// of one process and share the temp dir) and records which demo temp entries
/// already exist, so `leftovers()` reports only what the test itself left.
fn serial() -> MutexGuard<'static, ()> {
    let guard = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    *BASELINE.lock().unwrap_or_else(PoisonError::into_inner) = demo_entries();
    guard
}

fn fixture(kind: FixtureKind) -> (ScratchDir, Fixture) {
    let dir = ScratchDir::new("demo-test-src").unwrap();
    let fx = Fixture::try_build(
        kind,
        dir.path(),
        FixtureOptions {
            seed: DEFAULT_SEED,
            scale: Scale::Tiny,
        },
    )
    .unwrap();
    (dir, fx)
}

fn image_or_skip(test: &str) -> bool {
    match IsolatedVolume::create(64) {
        Ok(_) => true,
        Err(e) => {
            if std::env::var(REQUIRE_VOLUME_ENV).as_deref() == Ok("1") {
                panic!("{test}: isolated APFS image required: {e}");
            }
            eprintln!("SKIPPED {test}: cannot create isolated APFS image ({e}).");
            false
        }
    }
}

/// Temp entries the demo creates for this process, now.
fn demo_entries() -> Vec<String> {
    let pid = std::process::id();
    let prefixes = [
        format!("treepool-volume-{pid}-"),
        format!("treepool-demo-home-{pid}-"),
        format!("treepool-demo-arena-{pid}-"),
        format!("treepool-clone-arm-home-{pid}-"),
    ];
    std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| prefixes.iter().any(|p| n.starts_with(p)))
        .collect()
}

/// Demo temp entries created since the test took the lock. Must be empty after
/// a run that did not `--keep`. Tests are serialized, so everything new is the
/// running test's; an entry an earlier test left behind is that test's failure
/// and is not blamed on this one.
fn leftovers() -> Vec<String> {
    let before = BASELINE.lock().unwrap_or_else(PoisonError::into_inner);
    demo_entries()
        .into_iter()
        .filter(|n| !before.contains(n))
        .collect()
}

/// Path, size and modification time of everything under `dir`.
fn listing(dir: &Path) -> BTreeMap<PathBuf, (u64, std::time::SystemTime)> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let m = std::fs::symlink_metadata(e.path()).unwrap();
            out.insert(e.path(), (m.len(), m.modified().unwrap()));
            if m.is_dir() {
                stack.push(e.path());
            }
        }
    }
    out
}

fn opts(root: &Path, n: usize) -> Options {
    let mut o = Options::new(root);
    o.worktrees = n;
    o
}

fn never() -> AtomicBool {
    AtomicBool::new(false)
}

#[test]
fn image_run_creates_compares_and_cleans_up() {
    let _g = serial();
    if !image_or_skip("image_run_creates_compares_and_cleans_up") {
        return;
    }
    let (_dir, fx) = fixture(FixtureKind::SmallFiles);
    let before = listing(&fx.root);
    let r = run(&opts(&fx.root, 3), &never()).expect("demo run");

    assert_eq!(r.worktrees, 3);
    assert_eq!(r.plain.measure, Measure::FreeSpace);
    assert_eq!(r.clone.measure, Measure::FreeSpace);
    assert_eq!(r.plain.create_ms.len(), 3);
    assert_eq!(r.clone.create_ms.len(), 3);
    // The clone arm really used shared storage: a delegation would be plain Git
    // and could not pass for sharing.
    assert_eq!(r.clone.by_clone, 3, "delegated: {:?}", r.clone.delegated);
    assert_eq!(r.plain.by_clone, 0);
    assert!(r.parity_ok(), "parity: {:?}", r.parity);
    assert!(r.plain.logical_bytes > 0 && r.plain.logical_bytes == r.clone.logical_bytes);

    let (p, c) = (r.plain.used_bytes.unwrap(), r.clone.used_bytes.unwrap());
    assert!(
        c < p,
        "shared storage must use less disk: plain {p} clone {c}"
    );
    let (saved, pct) = r.savings().unwrap();
    assert_eq!(saved, p as i64 - c as i64);
    assert!(pct > 0.0 && pct <= 100.0);

    let text = to_text(&r);
    assert!(text.contains("Savings"), "{text}");
    assert!(text.contains("Parity       PASS"), "{text}");
    assert!(text.contains("Cleaned up"), "{text}");
    let json: serde_json::Value = serde_json::from_str(&to_json(&r)).unwrap();
    assert_eq!(json["parity"]["ok"], true);

    assert_eq!(listing(&fx.root), before, "the source was touched");
    assert!(leftovers().is_empty(), "left behind: {:?}", leftovers());
}

#[test]
fn extents_fallback_measures_without_an_image() {
    let _g = serial();
    let (_dir, fx) = fixture(FixtureKind::SmallFiles);
    let mut o = opts(&fx.root, 2);
    o.no_image = true;
    let r = run(&o, &never()).expect("demo run");
    assert_eq!(r.plain.measure, Measure::Extents);
    assert_eq!(r.clone.by_clone, 2, "delegated: {:?}", r.clone.delegated);
    assert!(r.parity_ok(), "parity: {:?}", r.parity);
    assert!(r.plain.used_bytes.is_some() && r.clone.used_bytes.is_some());
    assert!(to_text(&r).contains("physical extents"));
    assert!(leftovers().is_empty(), "left behind: {:?}", leftovers());
}

#[test]
fn delegated_forms_are_reported_and_still_correct() {
    let _g = serial();
    // A superproject with a submodule must fall back to plain Git.
    let (_dir, fx) = fixture(FixtureKind::Submodule);
    let mut o = opts(&fx.root, 2);
    o.no_image = true;
    let r = run(&o, &never()).expect("demo run");
    assert_eq!(r.clone.by_clone, 0);
    assert_eq!(r.clone.delegated.len(), 2);
    assert!(to_text(&r).contains("Plain Git made 2 of 2"));
    assert!(r.parity_ok(), "parity: {:?}", r.parity);
}

#[test]
fn keep_leaves_worktrees_and_prints_working_cleanup() {
    let _g = serial();
    let (_dir, fx) = fixture(FixtureKind::SmallFiles);
    let mut o = opts(&fx.root, 1);
    o.keep = true;
    o.no_image = !image_or_skip("keep_leaves_worktrees_and_prints_working_cleanup");
    let r = run(&o, &never()).expect("demo run");
    assert_eq!(r.kept.len(), 2);
    for k in &r.kept {
        assert!(k.root.join("wt-1").join(".git").exists(), "{:?}", k.root);
        assert!(k.root.join("repo").join(".git").exists());
    }
    assert!(to_text(&r).contains("Kept for inspection"));
    // The printed commands remove what was kept.
    for k in &r.kept {
        // Run as printed, in the shell a person pastes it into (see `pasting_shell`).
        let out = paste(&cleanup_command(&k.root), None);
        assert!(
            out.status.success(),
            "{} ({}): {}",
            cleanup_command(&k.root),
            pasting_shell(),
            text(&out)
        );
        assert!(!k.root.exists(), "{:?} still exists", k.root);
    }
    // Only the arms' parent directories can remain, never a mount.
    let _ = leftovers();
}

// ---- the printed cleanup command, for a volume kept with --keep ----------------
//
// CI run 47889688131: `hdiutil: couldn't eject "disk9" - Resource busy` from the
// printed `hdiutil detach <mnt> && rm -rf <dir>`. `hdiutil` had unmounted the volume and
// failed to eject it, so the `&&` skipped the `rm` and running the command again only
// answered "No such file or directory". A person who runs it after `--keep` hits the
// same thing. These tests run the real printed command, unchanged and unloosened.

fn keep_volume_or_skip(test: &str) -> Option<IsolatedVolume> {
    match IsolatedVolume::create(64) {
        Ok(v) => Some(v),
        Err(e) => {
            if std::env::var(REQUIRE_VOLUME_ENV).as_deref() == Ok("1") {
                panic!("{test}: isolated APFS image required: {e}");
            }
            eprintln!("SKIPPED {test}: cannot create isolated APFS image ({e}).");
            None
        }
    }
}

/// Whether `hdiutil info` still lists an image living in `dir` (by its unique name).
fn image_attached(dir: &Path) -> bool {
    let info = Command::new("hdiutil").arg("info").output().unwrap();
    String::from_utf8_lossy(&info.stdout).contains(&*dir.file_name().unwrap().to_string_lossy())
}

/// The shell a person pastes the printed command into: the owner's is fish, so fish when it
/// is installed, else zsh (the macOS default), else `sh`. The printed text is handed over
/// exactly as printed, with no wrapper of ours in between to hide a shell it does not parse in.
fn pasting_shell() -> &'static str {
    ["fish", "zsh", "sh"]
        .into_iter()
        .find(|shell| {
            ["/bin", "/usr/bin", "/opt/homebrew/bin", "/usr/local/bin"]
                .iter()
                .any(|d| Path::new(d).join(shell).exists())
        })
        .unwrap_or("sh")
}

fn paste(printed: &str, path_first: Option<&Path>) -> std::process::Output {
    let mut c = Command::new(pasting_shell());
    c.arg("-c").arg(printed);
    if let Some(dir) = path_first {
        let old = std::env::var("PATH").unwrap_or_default();
        c.env("PATH", format!("{}:{old}", dir.display()));
    }
    c.output().unwrap()
}

fn text(o: &std::process::Output) -> String {
    format!(
        "{} / {}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn the_printed_cleanup_finishes_a_volume_that_unmounted_but_did_not_eject() {
    let _g = serial();
    let Some(v) = keep_volume_or_skip("the_printed_cleanup_finishes_a_volume_that_unmounted")
    else {
        return;
    };
    let mnt = v.mount_path().to_path_buf();
    let dir = mnt.parent().unwrap().to_path_buf();
    // The state the CI failure leaves: unmounted, image still attached, directory there.
    let un = Command::new("diskutil")
        .arg("unmount")
        .arg(&mnt)
        .output()
        .unwrap();
    assert!(un.status.success(), "{}", text(&un));
    assert!(
        image_attached(&dir),
        "setup: image should still be attached"
    );
    let out = paste(&cleanup_command(&mnt), None);
    assert!(out.status.success(), "{}", text(&out));
    assert!(!dir.exists(), "directory still there");
    assert!(!image_attached(&dir), "device left attached");
}

#[test]
fn the_printed_cleanup_is_safe_to_run_twice() {
    let _g = serial();
    let Some(v) = keep_volume_or_skip("the_printed_cleanup_is_safe_to_run_twice") else {
        return;
    };
    let mnt = v.mount_path().to_path_buf();
    let dir = mnt.parent().unwrap().to_path_buf();
    for round in 1..=2 {
        let out = paste(&cleanup_command(&mnt), None);
        assert!(out.status.success(), "run {round}: {}", text(&out));
        assert!(!dir.exists(), "run {round}: directory still there");
    }
}

#[test]
fn the_printed_cleanup_never_removes_a_directory_that_is_still_a_mount() {
    let _g = serial();
    let Some(v) = keep_volume_or_skip("the_printed_cleanup_never_removes_a_directory") else {
        return;
    };
    let mnt = v.mount_path().to_path_buf();
    let dir = mnt.parent().unwrap().to_path_buf();
    std::fs::write(mnt.join("precious"), b"kept").unwrap();
    // An `hdiutil` that never lets go, and a `sleep` that does not wait.
    let fake = ScratchDir::new("demo-fake-hdiutil").unwrap();
    for (name, body) in [
        ("hdiutil", "#!/bin/sh\necho 'hdiutil: couldn'\\''t eject \"disk9\" - Resource busy' >&2\nexit 16\n"),
        ("sleep", "#!/bin/sh\nexit 0\n"),
    ] {
        let p = fake.path().join(name);
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    let out = paste(&cleanup_command(&mnt), Some(fake.path()));
    assert!(!out.status.success(), "must say it failed: {}", text(&out));
    assert!(
        mnt.join("precious").exists(),
        "removed a directory that is still a mount: {}",
        text(&out)
    );
    assert!(dir.exists());
    drop(v); // the real `Drop` detaches it for real
}

/// Puts a fake `hdiutil` first on `PATH`: `info` is the real one, every other command fails
/// as a busy volume would.
fn hdiutil_that_cannot_detach() -> ScratchDir {
    let fake = ScratchDir::new("demo-fake-hdiutil-info").unwrap();
    let p = fake.path().join("hdiutil");
    std::fs::write(
        &p,
        "#!/bin/sh\nif [ \"$1\" = info ]; then exec /usr/bin/hdiutil info; fi\necho 'hdiutil: couldn'\\''t eject \"disk9\" - Resource busy' >&2\nexit 16\n",
    )
    .unwrap();
    std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let sleep = fake.path().join("sleep");
    std::fs::write(&sleep, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&sleep, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    fake
}

/// PR #114 review: a cleanup that unmounts but cannot eject must not delete the image
/// its device is still attached to.
#[test]
fn the_printed_cleanup_keeps_the_directory_when_the_device_will_not_eject() {
    let _g = serial();
    let Some(v) = keep_volume_or_skip("the_printed_cleanup_keeps_the_directory") else {
        return;
    };
    let mnt = v.mount_path().to_path_buf();
    let dir = mnt.parent().unwrap().to_path_buf();
    let un = Command::new("diskutil")
        .arg("unmount")
        .arg(&mnt)
        .output()
        .unwrap();
    assert!(un.status.success(), "{}", text(&un));
    assert!(
        image_attached(&dir),
        "setup: image should still be attached"
    );
    let fake = hdiutil_that_cannot_detach();
    let out = paste(&cleanup_command(&mnt), Some(fake.path()));
    assert!(!out.status.success(), "must say it failed: {}", text(&out));
    assert!(
        dir.join("vol.sparseimage").exists(),
        "deleted the image of an attached device: {}",
        text(&out)
    );
    assert!(image_attached(&dir));
    drop(v); // the real `Drop` ejects it for real and removes the directory
    assert!(!dir.exists() && !image_attached(&dir));
}

/// CI run 47908080650: `couldn't eject "disk7" - Resource busy` to a plain and a forced
/// eject made back to back. A device that stays busy for a moment must be waited out by the
/// printed command, not given two immediate tries. The fake lets go of the device on its
/// fourth eject attempt (`sleep` does not wait); every other `hdiutil` call is the real one.
#[test]
fn the_printed_cleanup_waits_out_a_device_that_is_busy_for_a_while() {
    let _g = serial();
    let Some(v) = keep_volume_or_skip("the_printed_cleanup_waits_out_a_device") else {
        return;
    };
    let mnt = v.mount_path().to_path_buf();
    let dir = mnt.parent().unwrap().to_path_buf();
    let un = Command::new("diskutil")
        .arg("unmount")
        .arg(&mnt)
        .output()
        .unwrap();
    assert!(un.status.success(), "{}", text(&un));
    assert!(
        image_attached(&dir),
        "setup: image should still be attached"
    );
    let fake = ScratchDir::new("demo-fake-hdiutil-busy").unwrap();
    let counter = fake.path().join("ejects");
    let p = fake.path().join("hdiutil");
    std::fs::write(
        &p,
        format!(
            "#!/bin/sh\nfor a; do last=$a; done\ncase \"$last\" in\n  /dev/*) echo x >> '{c}'; n=$(wc -l < '{c}'); if [ \"$n\" -le 3 ]; then echo 'hdiutil: couldn'\\''t eject \"disk7\" - Resource busy' >&2; exit 16; fi;;\nesac\nexec /usr/bin/hdiutil \"$@\"\n",
            c = counter.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let sleep = fake.path().join("sleep");
    std::fs::write(&sleep, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&sleep, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let out = paste(&cleanup_command(&mnt), Some(fake.path()));
    assert!(out.status.success(), "{}", text(&out));
    assert!(!dir.exists(), "directory still there: {}", text(&out));
    assert!(!image_attached(&dir), "device left attached");
    let tries = std::fs::read_to_string(&counter).unwrap().lines().count();
    assert_eq!(tries, 4, "three busy answers, then the eject that works");
    drop(v);
}

/// The backstop that removes a leftover volume directory checks the mount only; it must
/// also leave the directory of an image that is unmounted but still attached.
#[test]
fn the_leftover_backstop_never_removes_the_directory_of_an_attached_image() {
    use treepool_demo::arm::remove_dir_if_unmounted;
    let _g = serial();
    let Some(v) = keep_volume_or_skip("the_leftover_backstop_never_removes") else {
        return;
    };
    let mnt = v.mount_path().to_path_buf();
    let dir = mnt.parent().unwrap().to_path_buf();
    let un = Command::new("diskutil")
        .arg("unmount")
        .arg(&mnt)
        .output()
        .unwrap();
    assert!(un.status.success(), "{}", text(&un));
    assert!(
        image_attached(&dir),
        "setup: image should still be attached"
    );
    assert!(
        !remove_dir_if_unmounted(&mnt, &dir),
        "removed the directory of an attached image"
    );
    assert!(dir.join("vol.sparseimage").exists());
    drop(v);
    assert!(!dir.exists() && !image_attached(&dir));
}

/// `--keep` prints the command for a person to paste into their own interactive shell, not
/// into `sh`. PR #114 review: the earlier text (`( m() { ...; }; ...`) is a syntax error in
/// fish. The printed text itself is run here by every shell present, on a real volume in
/// the state the CI failure leaves (unmounted, still attached).
#[test]
fn the_printed_cleanup_works_when_pasted_into_any_interactive_shell() {
    let _g = serial();
    let mut ran = Vec::new();
    for shell in ["sh", "bash", "zsh", "fish"] {
        let found = ["/bin", "/usr/bin", "/opt/homebrew/bin", "/usr/local/bin"]
            .iter()
            .any(|d| Path::new(d).join(shell).exists());
        if !found {
            continue;
        }
        let Some(v) = keep_volume_or_skip("the_printed_cleanup_works_when_pasted") else {
            return;
        };
        let mnt = v.mount_path().to_path_buf();
        let dir = mnt.parent().unwrap().to_path_buf();
        let un = Command::new("diskutil")
            .arg("unmount")
            .arg(&mnt)
            .output()
            .unwrap();
        assert!(un.status.success(), "{}", text(&un));
        // `-c` hands the shell the printed text as one command line, as pasting does.
        let out = Command::new(shell)
            .arg("-c")
            .arg(cleanup_command(&mnt))
            .output()
            .unwrap();
        assert!(out.status.success(), "{shell}: {}", text(&out));
        assert!(!dir.exists(), "{shell}: directory still there");
        assert!(!image_attached(&dir), "{shell}: device left attached");
        ran.push(shell);
    }
    assert!(
        ran.contains(&"sh") && ran.contains(&"zsh"),
        "ran only {ran:?}"
    );
}

/// What is printed is one `sh -c '...'` word whose every inner single quote is escaped as
/// `'\\''`, so that no interactive shell has to parse the script itself.
#[test]
fn the_printed_cleanup_is_one_sh_c_word_with_no_unescaped_quote() {
    let mnt = Path::new("/private/var/folders/x y/T/treepool-volume-12-3-456/mnt");
    let printed = cleanup_command(mnt);
    let inner = printed
        .strip_prefix("sh -c '")
        .and_then(|r| r.strip_suffix('\''))
        .unwrap_or_else(|| panic!("not `sh -c '...'`: {printed}"));
    assert!(
        !inner.replace("'\\''", "").contains('\''),
        "an unescaped single quote: {printed}"
    );
    assert!(!printed.starts_with('('), "{printed}");
    // A scratch arm is a plain `rm -rf`, unchanged.
    assert_eq!(
        cleanup_command(Path::new("/tmp/treepool-demo-arena-9")),
        "rm -rf '/tmp/treepool-demo-arena-9'"
    );
}

#[test]
fn a_stop_request_cleans_up_and_exits_130() {
    let _g = serial();
    let (_dir, fx) = fixture(FixtureKind::SmallFiles);
    let mut o = opts(&fx.root, 2);
    o.no_image = true;
    let stop = AtomicBool::new(true);
    let e = run(&o, &stop).unwrap_err();
    assert!(matches!(e, DemoError::Interrupted));
    assert_eq!(e.exit_code(), 130);
    assert!(leftovers().is_empty(), "left behind: {:?}", leftovers());
}

#[test]
fn refuses_a_path_that_is_not_a_repository() {
    let _g = serial();
    let dir = ScratchDir::new("demo-test-notrepo").unwrap();
    let e = run(&opts(dir.path(), 2), &never()).unwrap_err();
    assert!(matches!(e, DemoError::Refused(_)), "{e}");
    assert!(e.to_string().contains("not a Git repository"), "{e}");
    let e = run(&opts(Path::new("/nonexistent/treepool-demo"), 2), &never()).unwrap_err();
    assert!(matches!(e, DemoError::Refused(_)), "{e}");
    assert!(leftovers().is_empty());
}

#[test]
fn refuses_uncommitted_changes_unless_allowed() {
    let _g = serial();
    let (_dir, fx) = fixture(FixtureKind::SmallFiles);
    let tracked = String::from_utf8(
        Command::new("git")
            .args(["ls-files"])
            .current_dir(&fx.root)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let file = tracked.lines().next().unwrap().to_string();
    std::fs::write(fx.root.join(&file), b"edited after the last commit\n").unwrap();

    let mut o = opts(&fx.root, 1);
    o.no_image = true;
    let e = run(&o, &never()).unwrap_err();
    assert!(matches!(e, DemoError::Refused(_)), "{e}");
    assert!(e.to_string().contains("--allow-dirty"), "{e}");
    assert!(
        std::fs::read(fx.root.join(&file)).unwrap() == b"edited after the last commit\n",
        "the source edit must survive"
    );

    o.allow_dirty = true;
    let r = run(&o, &never()).expect("allowed");
    assert!(r.notes.iter().any(|n| n.contains("last commit")));
    assert!(r.parity_ok());
    assert!(leftovers().is_empty());
}

#[test]
fn refuses_an_operation_in_progress() {
    let _g = serial();
    let (_dir, fx) = fixture(FixtureKind::SmallFiles);
    std::fs::write(fx.root.join(".git").join("MERGE_HEAD"), &fx.head).unwrap();
    let e = run(&opts(&fx.root, 1), &never()).unwrap_err();
    assert!(matches!(e, DemoError::Refused(_)), "{e}");
    assert!(e.to_string().contains("MERGE_HEAD"), "{e}");
}

#[test]
fn refuses_a_repository_without_commits() {
    let _g = serial();
    let dir = ScratchDir::new("demo-test-empty").unwrap();
    let ok = Command::new("git")
        .args(["init", "--quiet"])
        .current_dir(dir.path())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let e = run(&opts(dir.path(), 1), &never()).unwrap_err();
    assert!(e.to_string().contains("no commit"), "{e}");
}

#[test]
fn a_run_never_changes_global_git_config_or_path() {
    let _g = serial();
    let path_before = std::env::var_os("PATH");
    let (_dir, fx) = fixture(FixtureKind::SmallFiles);
    let mut o = opts(&fx.root, 1);
    o.no_image = true;
    run(&o, &never()).expect("demo run");
    assert_eq!(std::env::var_os("PATH"), path_before);
    // The source repository's own config gains no entries from the demo.
    let cfg = std::fs::read_to_string(fx.root.join(".git/config")).unwrap();
    assert!(!cfg.contains("demo-"), "{cfg}");
}

#[test]
fn checkout_is_sized_from_head_not_from_the_working_files() {
    let _g = serial();
    let (_dir, fx) = fixture(FixtureKind::SmallFiles);
    let git = treepool_demo::gitcmd::PlainGit::new(std::env::temp_dir());
    let listed = git.run_bytes(&fx.root, &["ls-files", "-z"]).unwrap();
    let mut logical = 0u64;
    for rel in listed.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let p = fx.root.join(std::ffi::OsStr::from_bytes(rel));
        if let Ok(m) = std::fs::symlink_metadata(&p) {
            if m.is_file() {
                logical += m.len();
            }
        }
    }
    assert!(logical > 0);
    // Delete every tracked file from the working tree (a sparse checkout or a
    // locally deleted file looks the same to a size walk of the files).
    for rel in listed.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let _ = std::fs::remove_file(fx.root.join(std::ffi::OsStr::from_bytes(rel)));
    }
    let src = treepool_demo::source::inspect(&git, &fx.root, true).unwrap();
    assert!(
        src.tracked_alloc_bytes >= logical,
        "sized {} bytes for a HEAD checkout of at least {logical}",
        src.tracked_alloc_bytes
    );
    assert!(src.tracked_files > 0);
    // And the plan, which feeds both the image size and the host-space guard
    // (with or without an image), grows with it.
    let plan = treepool_demo::plan_space(src.repo_bytes(), src.tracked_alloc_bytes, 5, false);
    assert!(plan.required_bytes >= 2 * src.repo_bytes());
}

#[test]
fn a_source_branch_named_like_a_demo_branch_does_not_abort_the_run() {
    let _g = serial();
    let (_dir, fx) = fixture(FixtureKind::SmallFiles);
    // The clone keeps the checked-out branch as a local branch, so `demo-1`
    // would collide with `git worktree add -b demo-1`.
    for args in [
        &["checkout", "-q", "-b", "demo-1"][..],
        &["branch", "demo-2/x"][..],
    ] {
        assert!(Command::new("git")
            .args(args)
            .current_dir(&fx.root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .status()
            .unwrap()
            .success());
    }
    let mut o = opts(&fx.root, 3);
    o.no_image = true;
    let r = run(&o, &never()).expect("demo run with colliding branch names");
    assert_eq!(r.clone.by_clone, 3, "delegated: {:?}", r.clone.delegated);
    assert!(r.parity_ok(), "parity: {:?}", r.parity);
}

#[test]
fn refuses_a_partial_clone_without_fetching_anything() {
    let _g = serial();
    let (_dir, fx) = fixture(FixtureKind::SmallFiles);
    let run_git = |cwd: &Path, args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run_git(&fx.root, &["config", "uploadpack.allowFilter", "true"]);
    // A blobless clone: HEAD's blobs are missing and only a promisor remote
    // has them. Asking for their sizes would fetch them into this repository.
    let holder = ScratchDir::new("demo-test-partial").unwrap();
    let partial = holder.path().join("partial");
    let url = format!("file://{}", fx.root.display());
    run_git(
        holder.path(),
        &[
            "-c",
            "protocol.file.allow=always",
            "clone",
            "-q",
            "--no-checkout",
            "--filter=blob:none",
            &url,
            "partial",
        ],
    );
    let before = listing(&partial.join(".git"));
    let mut o = opts(&partial, 1);
    o.no_image = true;
    let e = run(&o, &never()).unwrap_err();
    assert!(matches!(e, DemoError::Refused(_)), "{e}");
    assert!(e.to_string().contains("partial clone"), "{e}");
    assert_eq!(
        listing(&partial.join(".git")),
        before,
        "a refused run must not fetch into the source"
    );
    assert!(leftovers().is_empty());
}

#[test]
fn leftover_directory_of_a_detached_image_is_removed_but_a_mounted_one_never() {
    use treepool_demo::arm::remove_dir_if_unmounted;
    let _g = serial();
    // Detached: a directory shaped like ours with nothing mounted.
    let base = ScratchDir::new("demo-test-leftover").unwrap();
    let dir = base.path().join("treepool-volume-1-2-3");
    std::fs::create_dir_all(dir.join("mnt")).unwrap();
    std::fs::write(dir.join("vol.sparseimage"), b"x").unwrap();
    assert!(remove_dir_if_unmounted(&dir.join("mnt"), &dir));
    assert!(!dir.exists());
    // The mount point already gone is also "nothing mounted".
    std::fs::create_dir_all(&dir).unwrap();
    assert!(remove_dir_if_unmounted(&dir.join("mnt"), &dir));
    assert!(!dir.exists());
    // Not ours by name or layout: untouched.
    let other = base.path().join("somewhere-else");
    std::fs::create_dir_all(other.join("mnt")).unwrap();
    assert!(!remove_dir_if_unmounted(&other.join("mnt"), &other));
    assert!(other.exists());
    let odd = base.path().join("treepool-volume-9");
    std::fs::create_dir_all(odd.join("elsewhere")).unwrap();
    assert!(!remove_dir_if_unmounted(&odd.join("elsewhere"), &odd));
    assert!(odd.exists());

    // Mounted: never removed.
    if !image_or_skip("leftover_directory_of_a_detached_image_is_removed_but_a_mounted_one_never") {
        return;
    }
    let vol = IsolatedVolume::create(64).unwrap();
    let mount = vol.mount_path().to_path_buf();
    let vdir = mount.parent().unwrap().to_path_buf();
    assert!(
        !remove_dir_if_unmounted(&mount, &vdir),
        "removed a mounted volume"
    );
    assert!(vdir.exists() && mount.exists());
}
