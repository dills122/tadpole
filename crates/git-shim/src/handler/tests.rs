//! Unit tests of the handler and its parts. Their names, `handler::tests::…`, are
//! what `scripts/ci-tiers.txt` would list, so they stay in this one module.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use super::attempt::{absolute_path, BEFORE_CANCEL};
use super::git_calls::repo_facts;
use super::marker::{parse_marker, read_marker, Marker, MARKER_MAX_LEN};
use super::tracking::{git_version, MIN_TRACKING_WORDING_GIT};
use super::words::messages_in_english;
use super::CloneHandler;
use crate::dispatch::{AddHandler, Context, Dispatch};
use crate::parse::{AddTarget, WorktreeAdd};
use crate::report::Outcome;

fn locale(pairs: &[(&str, &str)]) -> bool {
    let pairs: Vec<(String, OsString)> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), OsString::from(v)))
        .collect();
    messages_in_english(&|name| {
        pairs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    })
}

#[test]
fn english_and_c_locales_are_english() {
    assert!(locale(&[]));
    for value in [
        "C",
        "POSIX",
        "C.UTF-8",
        "en",
        "en_US.UTF-8",
        "en_GB",
        "en.UTF-8",
    ] {
        assert!(locale(&[("LANG", value)]), "{value}");
        assert!(locale(&[("LC_ALL", value)]), "{value}");
    }
    assert!(locale(&[("LANG", "en_US.UTF-8"), ("LANGUAGE", "en_GB:en")]));
    assert!(locale(&[("LANG", ""), ("LC_ALL", "")]));
}

#[test]
fn any_other_message_locale_declines() {
    for value in ["de_DE.UTF-8", "fr", "pt_BR", "eng", "c", "english"] {
        assert!(!locale(&[("LANG", value)]), "{value}");
    }
    // LC_ALL wins over LC_MESSAGES, which wins over LANG.
    assert!(!locale(&[
        ("LC_ALL", "de_DE.UTF-8"),
        ("LANG", "en_US.UTF-8")
    ]));
    assert!(!locale(&[("LC_MESSAGES", "de_DE"), ("LANG", "C")]));
    assert!(locale(&[("LC_ALL", "C"), ("LC_MESSAGES", "de_DE")]));
    // LANGUAGE can translate an English locale; any non-English entry declines.
    assert!(!locale(&[("LANG", "en_US.UTF-8"), ("LANGUAGE", "de")]));
    assert!(!locale(&[("LANG", "en_US.UTF-8"), ("LANGUAGE", "en:de")]));
    assert!(!locale(&[("LANGUAGE", "fr")]));
}

#[test]
fn a_locale_that_is_not_utf8_declines() {
    use std::os::unix::ffi::OsStringExt;
    let bad = OsString::from_vec(vec![b'e', b'n', 0xff]);
    assert!(!messages_in_english(
        &|name| (name == "LANG").then(|| bad.clone())
    ));
}

#[test]
fn the_marker_format_is_exact() {
    for (bytes, want) in [
        (&b"enabled"[..], Marker::Enabled),
        (b"enabled\n", Marker::Enabled),
        (b"paused", Marker::Paused),
        (b"paused\n", Marker::Paused),
        (b"", Marker::Off),
        (b"\n", Marker::Off),
        (b"Enabled\n", Marker::Off),
        (b"enabled\r\n", Marker::Off),
        (b"enabled\n\n", Marker::Off),
        (b" enabled", Marker::Off),
        (b"enabled ", Marker::Off),
        (b"enabled\0", Marker::Off),
        (b"enabledpaused", Marker::Off),
        (b"on", Marker::Off),
    ] {
        assert_eq!(parse_marker(bytes), want, "{bytes:?}");
    }
}

#[test]
fn the_git_version_is_read_from_its_banner() {
    for (text, want) in [
        ("git version 2.50.1 (Apple Git-155)\n", Some((2, 50))),
        ("git version 2.54.0\n", Some((2, 54))),
        ("git version 2.39.5.windows.1", Some((2, 39))),
        ("git version 2.51.0-rc1", Some((2, 51))),
        ("git version 10.3", Some((10, 3))),
        ("git version", None),
        ("hg version 2.50", None),
        ("", None),
    ] {
        assert_eq!(git_version(text), want, "{text:?}");
    }
    assert!((2, 49) < MIN_TRACKING_WORDING_GIT && (2, 50) >= MIN_TRACKING_WORDING_GIT);
}

#[test]
fn paths_resolve_like_git_or_pass_through() {
    let base = std::fs::canonicalize(std::env::temp_dir()).unwrap();
    let root = base.join(format!("tp-path-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("a/b")).unwrap();
    let dir = root.join("a/b");
    assert_eq!(
        absolute_path(&dir, OsStr::new("wt/x")),
        Some(dir.join("wt/x"))
    );
    assert_eq!(
        absolute_path(&dir, OsStr::new("/abs/wt")),
        Some(PathBuf::from("/abs/wt"))
    );
    assert_eq!(
        absolute_path(&dir, OsStr::new("../wt")),
        Some(root.join("a/wt"))
    );
    assert_eq!(
        absolute_path(&dir, OsStr::new("../../wt")),
        Some(root.join("wt"))
    );
    // A symlink is followed before its `..`, as Git does.
    std::os::unix::fs::symlink(root.join("a/b"), root.join("link")).unwrap();
    assert_eq!(
        absolute_path(&root.join("link"), OsStr::new("../wt")),
        Some(root.join("a/wt"))
    );
    for bad in ["", "wt/", "/abs//wt", "wt//x", "nonexistent/../wt"] {
        assert_eq!(absolute_path(&dir, OsStr::new(bad)), None, "{bad:?}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_marker_is_read_only_from_a_plain_file() {
    use std::os::unix::fs::symlink;
    let tmp = std::env::temp_dir().join(format!("tp-marker-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("tadpole")).unwrap();
    assert_eq!(read_marker(&tmp), Marker::Off, "missing file");
    std::fs::write(tmp.join("tadpole/enabled"), "enabled\n").unwrap();
    assert_eq!(read_marker(&tmp), Marker::Enabled);
    std::fs::write(tmp.join("tadpole/enabled"), "paused\n").unwrap();
    assert_eq!(read_marker(&tmp), Marker::Paused);
    std::fs::write(tmp.join("tadpole/enabled"), vec![b'e'; 40]).unwrap();
    assert_eq!(read_marker(&tmp), Marker::Off, "oversized");
    std::fs::remove_file(tmp.join("tadpole/enabled")).unwrap();
    // A one-byte relative target (#573 H02): the link's own length is under
    // `MARKER_MAX_LEN`, so only the file-type check can turn it away.
    std::fs::write(tmp.join("tadpole/e"), "enabled\n").unwrap();
    symlink("e", tmp.join("tadpole/enabled")).unwrap();
    assert!(
        std::fs::symlink_metadata(tmp.join("tadpole/enabled"))
            .unwrap()
            .len()
            <= MARKER_MAX_LEN
    );
    assert_eq!(read_marker(&tmp), Marker::Off, "symlinked file");
    let _ = std::fs::remove_dir_all(&tmp);
    // A symlinked state directory is not followed either.
    let tmp = std::env::temp_dir().join(format!("tp-marker-d-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("real")).unwrap();
    std::fs::write(tmp.join("real/enabled"), "enabled\n").unwrap();
    symlink(tmp.join("real"), tmp.join("tadpole")).unwrap();
    assert_eq!(read_marker(&tmp), Marker::Off, "symlinked directory");
    let _ = std::fs::remove_dir_all(&tmp);
}

// ---- declines the clone path must keep (#573 H09, H11) ---------------------

fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("/usr/bin/git")
        .args(args)
        .current_dir(dir)
        .env_clear()
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("HOME", dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A script named `git` in `dir`, given the whole body after its `#!/bin/sh` line.
fn fake_git(dir: &Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("git");
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn handler_context(cwd: &Path, real_git: &Path) -> Context {
    Context {
        cwd: cwd.to_path_buf(),
        indexed: Default::default(),
        globals: crate::parse::Globals::default(),
        cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        real_git: real_git.to_path_buf(),
        child_marker: OsString::from("1"),
        report: crate::report::Report::default(),
    }
}

/// An enabled repository with one commit on `main`.
fn enabled_repository(dir: &Path) -> PathBuf {
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    run_git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("README"), "hello\n").unwrap();
    run_git(&repo, &["add", "-A"]);
    run_git(
        &repo,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-q",
            "-m",
            "first",
        ],
    );
    std::fs::create_dir_all(repo.join(".git/tadpole")).unwrap();
    std::fs::write(repo.join(".git/tadpole/enabled"), "enabled\n").unwrap();
    repo
}

/// #573 H09: when Git will not say whether it would set up tracking, the shim declines
/// rather than guessing "off" and creating something plain Git would word differently.
#[test]
fn an_unknown_tracking_answer_declines_rather_than_guessing() {
    let dir = tempfile::tempdir().unwrap();
    let repo = enabled_repository(dir.path());
    // Every Git call is real, except the one tracking answer this test needs to fail.
    let fake = fake_git(
        dir.path(),
        "case \" $* \" in\n*\" config --get branch.autoSetupMerge \"*) exit 2;;\nesac\nexec /usr/bin/git \"$@\"",
    );
    let ctx = handler_context(&repo, &fake);
    let add = WorktreeAdd {
        path: OsString::from("wt"),
        target: AddTarget::NewBranch {
            name: OsString::from("feature"),
            commit: Some(OsString::from("main")),
        },
        quiet: true,
        lock: None,
        track: false,
        no_track: false,
        reset_branch: false,
    };
    assert_eq!(CloneHandler.worktree_add(&ctx, &add), Dispatch::Passthrough);
    assert_eq!(
        ctx.report.get(),
        Some(Outcome::Declined {
            why: "tracking_unknown"
        })
    );
    assert!(!repo.join("wt").exists());
}

/// #573 H11: Git's common directory must be absolute. A relative one is not a directory
/// the shim can key a marker or worktree path off, so it is left to plain Git.
#[test]
fn a_relative_git_common_directory_is_not_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_git(dir.path(), "echo relative/path\necho false");
    let ctx = handler_context(dir.path(), &fake);
    assert!(repo_facts(&ctx, dir.path()).is_none());
    // Control: the same shape with an absolute common directory parses.
    let fake = fake_git(dir.path(), "echo /abs/common\necho false");
    let ctx = handler_context(dir.path(), &fake);
    assert_eq!(
        repo_facts(&ctx, dir.path()),
        Some((PathBuf::from("/abs/common"), false))
    );
}

/// #573 H05: a cancellation delivered after the repository was read but before the
/// handler starts work declines as `cancelled`. `BEFORE_CANCEL` is this crate's
/// test-only seam; a real signal cannot be timed into this window.
#[test]
fn a_cancel_between_the_repository_read_and_the_check_declines() {
    use std::sync::atomic::Ordering;

    /// Clears the seam even if an assertion below panics.
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            BEFORE_CANCEL.with(|hook| *hook.borrow_mut() = None);
        }
    }
    let _reset = Reset;

    let dir = tempfile::tempdir().unwrap();
    let repo = enabled_repository(dir.path());
    BEFORE_CANCEL.with(|hook| {
        *hook.borrow_mut() = Some(|ctx: &Context| ctx.cancel.store(true, Ordering::SeqCst));
    });
    let ctx = handler_context(&repo, Path::new("/usr/bin/git"));
    let add = WorktreeAdd {
        path: OsString::from("wt"),
        target: AddTarget::Detached {
            commit: Some(OsString::from("HEAD")),
        },
        quiet: true,
        lock: None,
        track: false,
        no_track: false,
        reset_branch: false,
    };
    assert_eq!(CloneHandler.worktree_add(&ctx, &add), Dispatch::Passthrough);
    assert_eq!(
        ctx.report.get(),
        Some(Outcome::Declined { why: "cancelled" })
    );
    assert!(!repo.join("wt").exists());
}
