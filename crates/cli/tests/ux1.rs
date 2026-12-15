//! Alpha round 2, item UX-1: unmeasured space, `shim install`, the doctor's shim and marker
//! checks, `service start|stop`, `release --purge` and `coverage`.
//!
//! Everything runs in temp directories against the golden-replay daemon or a fake `tadpoled`
//! script. Nothing is installed, no PATH or Git config is touched outside the child process
//! under test, and every service started is stopped (also when a test fails).
#[path = "../../test_child.rs"]
mod test_child;

mod support;

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use support::{executable, golden, tadpole, tadpole_with, Daemon, Run};

/// A throwaway world: a fake real Git, a fake shim binary, an empty home.
struct World {
    t: tempfile::TempDir,
    real_dir: PathBuf,
    shim_src: PathBuf,
}

impl World {
    fn new() -> World {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        let real_dir = root.join("realbin");
        executable(&real_dir.join("git"), "#!/bin/sh\necho real git\n");
        let shim_src = root.join("build/git");
        executable(&shim_src, "#!/bin/sh\necho tadpole shim\n");
        fs::create_dir_all(root.join("home")).unwrap();
        World {
            t,
            real_dir,
            shim_src,
        }
    }
    fn root(&self) -> PathBuf {
        self.t.path().canonicalize().unwrap()
    }
    fn shim_dir(&self) -> PathBuf {
        self.root().join("shimbin")
    }
    fn home(&self) -> PathBuf {
        self.root().join("home")
    }
    fn path(&self, dirs: &[&Path]) -> OsString {
        std::env::join_paths(dirs).unwrap()
    }
    /// Run `tadpole` with this world's PATH and home and no daemon.
    fn run(&self, path: &OsString, args: &[&str]) -> Run {
        let none = self.root().join("none.sock");
        tadpole_with(
            &none,
            args,
            None,
            &[("PATH", path), ("HOME", self.home().as_os_str())],
            None,
        )
    }
    fn install(&self, path: &OsString) -> Run {
        let dir = self.shim_dir();
        self.run(
            path,
            &[
                "shim",
                "install",
                "--dir",
                dir.to_str().unwrap(),
                "--shim",
                self.shim_src.to_str().unwrap(),
            ],
        )
    }
}

// ---- unmeasured space ------------------------------------------------------------------

fn worktree_line(run: &Run, id: &str) -> String {
    run.stdout
        .lines()
        .find(|l| l.contains(id))
        .unwrap_or_else(|| panic!("no {id} in:\n{}", run.stdout))
        .to_string()
}

fn with_space(d: &Daemon, index: usize, space: Value) {
    let mut list = golden("worktrees.list.response")["result"].clone();
    list["worktrees"][index]["space"] = space;
    d.override_result("worktrees.list", list);
}

#[test]
fn all_zero_space_is_not_measured_not_zero_bytes() {
    let d = Daemon::start();
    // The service's encoding of "not measured" (docs/gates/evidence/2.2b.md section 3).
    with_space(
        &d,
        1,
        json!({"shared_bytes": 0, "private_bytes": 0, "estimated_reclaimable_bytes": 0,
               "unmeasurable": {"files": 0, "allocated_upper_bound_bytes": 0}}),
    );
    let run = tadpole(&d.socket, &["inventory", "acme-web"], None);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let line = worktree_line(&run, "wt_feat01");
    assert!(line.contains("not measured"), "{line}");
    assert!(!line.contains(" 0 B"), "{line}");
    assert!(
        run.stdout.contains("It is not 0 bytes"),
        "the table explains the words:\n{}",
        run.stdout
    );
    // The documents for programs are untouched.
    let json = tadpole(&d.socket, &["--json", "inventory", "acme-web"], None).json();
    assert_eq!(json["worktrees"][1]["space"]["private_bytes"], 0);
}

#[test]
fn measured_space_shows_shared_private_and_the_unmeasurable_column() {
    let d = Daemon::start();
    with_space(
        &d,
        1,
        json!({"shared_bytes": 2_100_000_000u64, "private_bytes": 48_000_000,
               "estimated_reclaimable_bytes": 48_000_000,
               "unmeasurable": {"files": 3, "allocated_upper_bound_bytes": 12_000}}),
    );
    let run = tadpole(&d.socket, &["inventory", "acme-web"], None);
    let header = run
        .stdout
        .lines()
        .find(|l| l.trim_start().starts_with("branch"))
        .unwrap();
    for col in ["shared", "private", "unmeasurable"] {
        assert!(header.contains(col), "{header}");
    }
    let line = worktree_line(&run, "wt_feat01");
    for want in [
        "2.1 GB",
        "48.0 MB",
        "3 files could not be measured (up to 12.0 KB)",
    ] {
        assert!(line.contains(want), "missing {want:?} in {line}");
    }
    assert!(!line.contains("not measured"), "{line}");
}

#[test]
fn a_measured_row_with_nothing_unmeasurable_says_none() {
    let d = Daemon::start();
    let run = tadpole(&d.socket, &["inventory", "acme-web"], None);
    // wt_feat01 in the golden answer is measured: 2.1 GB shared, 48 MB private.
    let line = worktree_line(&run, "wt_feat01");
    assert!(line.contains("none"), "{line}");
    assert!(!line.contains("not measured"), "{line}");
}

// ---- shim install -----------------------------------------------------------------------

#[test]
fn shim_install_copies_pins_and_prints_the_export_line() {
    let w = World::new();
    let path = w.path(&[&w.real_dir]);
    let run = w.install(&path);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);

    let shim = w.shim_dir().join("git");
    assert_eq!(fs::read(&shim).unwrap(), fs::read(&w.shim_src).unwrap());
    assert_eq!(
        fs::metadata(&shim).unwrap().permissions().mode() & 0o777,
        0o755
    );
    let conf = fs::read_to_string(w.shim_dir().join("git-shim.conf")).unwrap();
    assert!(
        conf.contains(&format!("real_git = {}", w.real_dir.join("git").display())),
        "{conf}"
    );
    let export = format!("export PATH='{}':\"$PATH\"", w.shim_dir().display());
    assert!(run.stdout.contains(&export), "{}", run.stdout);
    assert!(run.stdout.contains("THIS terminal only"), "{}", run.stdout);
    assert!(run.stdout.contains("not your PATH"), "{}", run.stdout);
    // Nothing else was written: home is still empty, only the two files are in the directory.
    assert_eq!(fs::read_dir(w.home()).unwrap().count(), 0);
    assert_eq!(fs::read_dir(w.shim_dir()).unwrap().count(), 2);
}

#[test]
fn shim_install_json_names_what_it_did() {
    let w = World::new();
    let path = w.path(&[&w.real_dir]);
    let dir = w.shim_dir();
    let run = w.run(
        &path,
        &[
            "--json",
            "shim",
            "install",
            "--dir",
            dir.to_str().unwrap(),
            "--shim",
            w.shim_src.to_str().unwrap(),
        ],
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    let doc = run.json();
    assert_eq!(doc["installed"], true);
    assert_eq!(doc["path_changed"], false);
    assert_eq!(doc["real_git"], w.real_dir.join("git").to_str().unwrap());
    assert!(doc["export"].as_str().unwrap().starts_with("export PATH="));
}

#[test]
fn real_git_is_resolved_from_path_without_the_chosen_directory() {
    let w = World::new();
    // First install, then a second one while the shim directory is FIRST on PATH: the new
    // pin must still be the real Git, never the shim that is first.
    assert_eq!(w.install(&w.path(&[&w.real_dir])).code, 0);
    let path = w.path(&[&w.shim_dir(), &w.real_dir]);
    let again = w.install(&path);
    assert_eq!(again.code, 0, "{}{}", again.stdout, again.stderr);
    let conf = fs::read_to_string(w.shim_dir().join("git-shim.conf")).unwrap();
    assert!(
        conf.contains(&format!("real_git = {}", w.real_dir.join("git").display())),
        "{conf}"
    );
    assert!(again.stdout.contains("already first"), "{}", again.stdout);
}

#[test]
fn shim_install_refuses_when_real_git_would_be_the_shim() {
    let w = World::new();
    // The only other `git` on PATH is a copy of the shim, and, separately, a symlink to it.
    for make in [
        |from: &Path, to: &Path| {
            fs::copy(from, to).unwrap();
        },
        |from: &Path, to: &Path| std::os::unix::fs::symlink(from, to).unwrap(),
    ] {
        let other = w.root().join(format!("other{}", rand_suffix()));
        fs::create_dir_all(&other).unwrap();
        make(&w.shim_src, &other.join("git"));
        let run = w.install(&w.path(&[&other]));
        assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
        assert!(run.stderr.contains("shim"), "{}", run.stderr);
        assert!(
            run.stderr.contains("run itself"),
            "says why: {}",
            run.stderr
        );
        assert!(!w.shim_dir().exists(), "nothing is created on a refusal");
    }
}

fn rand_suffix() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

#[test]
fn shim_install_refuses_when_the_real_git_sits_beside_another_shim() {
    let w = World::new();
    let other = w.root().join("oldshim");
    executable(&other.join("git"), "#!/bin/sh\necho an older build\n");
    fs::write(other.join("git-shim.conf"), "real_git = /usr/bin/git\n").unwrap();
    let run = w.install(&w.path(&[&other]));
    assert_eq!(run.code, 1);
    assert!(
        run.stderr.contains("another Tadpole shim"),
        "{}",
        run.stderr
    );
    assert!(!w.shim_dir().exists());
}

#[test]
fn shim_install_without_any_git_says_so_and_writes_nothing() {
    let w = World::new();
    let empty = w.root().join("empty");
    fs::create_dir_all(&empty).unwrap();
    let run = w.install(&w.path(&[&empty]));
    assert_eq!(run.code, 1);
    assert!(
        run.stderr.contains("Cannot find a real `git`"),
        "{}",
        run.stderr
    );
    assert!(!w.shim_dir().exists());
}

#[test]
fn shim_install_never_overwrites_a_foreign_git() {
    let w = World::new();
    executable(&w.shim_dir().join("git"), "#!/bin/sh\necho mine\n");
    let run = w.install(&w.path(&[&w.real_dir]));
    assert_eq!(run.code, 1, "{}", run.stdout);
    assert!(run.stderr.contains("will not overwrite"), "{}", run.stderr);
    assert_eq!(
        fs::read_to_string(w.shim_dir().join("git")).unwrap(),
        "#!/bin/sh\necho mine\n"
    );
    assert!(!w.shim_dir().join("git-shim.conf").exists());
}

#[test]
fn shim_install_needs_a_directory_and_a_shim() {
    let w = World::new();
    let path = w.path(&[&w.real_dir]);
    let run = w.run(&path, &["shim", "install"]);
    assert_eq!(run.code, 2);
    assert!(run.stderr.contains("--dir"), "{}", run.stderr);
    let dir = w.shim_dir();
    let run = w.run(
        &path,
        &[
            "shim",
            "install",
            "--dir",
            dir.to_str().unwrap(),
            "--shim",
            "/nonexistent/git",
        ],
    );
    assert_eq!(run.code, 1);
    assert!(run.stderr.contains("no shim program"), "{}", run.stderr);
}

// ---- doctor: shim and markers ------------------------------------------------------------

fn doctor(w: &World, path: &OsString, extra: &[&str]) -> Run {
    let mut args = vec!["doctor"];
    args.extend(extra);
    w.run(path, &args)
}

#[test]
fn doctor_without_a_service_still_checks_the_shim() {
    let w = World::new();
    assert_eq!(w.install(&w.path(&[&w.real_dir])).code, 0);
    let path = w.path(&[&w.shim_dir(), &w.real_dir]);
    let run = doctor(&w, &path, &[]);
    assert_eq!(run.code, 3, "{}", run.stdout);
    for want in [
        "[FAIL] service",
        "[ok  ] shim installed",
        "[ok  ] shim first on PATH",
        "[ok  ] real git",
    ] {
        assert!(
            run.stdout.contains(want),
            "missing {want:?}:\n{}",
            run.stdout
        );
    }
}

#[test]
fn doctor_says_when_no_shim_is_installed_and_how_to_fix_it() {
    let w = World::new();
    let run = doctor(&w, &w.path(&[&w.real_dir]), &[]);
    let line = run
        .stdout
        .lines()
        .find(|l| l.contains("shim installed"))
        .unwrap();
    assert!(line.starts_with("[look]"), "{line}");
    assert!(line.contains("tadpole shim install --dir"), "{line}");
}

#[test]
fn doctor_flags_a_shim_that_is_not_first_on_path() {
    let w = World::new();
    assert_eq!(w.install(&w.path(&[&w.real_dir])).code, 0);
    // Real Git first, shim second.
    let path = w.path(&[&w.real_dir, &w.shim_dir()]);
    let run = doctor(&w, &path, &[]);
    let line = run
        .stdout
        .lines()
        .find(|l| l.contains("shim first on PATH"))
        .unwrap();
    assert!(line.starts_with("[look]"), "{line}");
    assert!(
        line.contains(&w.real_dir.join("git").display().to_string()),
        "names what runs first: {line}"
    );
    assert!(line.contains("export PATH="), "{line}");
    // Shim not on PATH at all, checked by --shim-dir.
    let path = w.path(&[&w.real_dir]);
    let dir = w.shim_dir();
    let run = doctor(&w, &path, &["--shim-dir", dir.to_str().unwrap()]);
    let line = run
        .stdout
        .lines()
        .find(|l| l.contains("shim first on PATH"))
        .unwrap();
    assert!(line.contains("is not on this terminal's PATH"), "{line}");
    assert!(
        run.stdout.contains("[ok  ] shim installed"),
        "{}",
        run.stdout
    );
}

#[test]
fn doctor_fails_a_real_git_that_is_the_shim_or_missing() {
    let w = World::new();
    assert_eq!(w.install(&w.path(&[&w.real_dir])).code, 0);
    let conf = w.shim_dir().join("git-shim.conf");
    let path = w.path(&[&w.shim_dir(), &w.real_dir]);

    fs::write(
        &conf,
        format!("real_git = {}\n", w.shim_dir().join("git").display()),
    )
    .unwrap();
    let run = doctor(&w, &path, &[]);
    let line = run.stdout.lines().find(|l| l.contains("real git")).unwrap();
    assert!(line.starts_with("[FAIL]"), "{line}");
    assert!(line.contains("the Tadpole shim itself"), "{line}");

    fs::write(&conf, "real_git = /nonexistent/git\n").unwrap();
    let run = doctor(&w, &path, &[]);
    let line = run.stdout.lines().find(|l| l.contains("real git")).unwrap();
    assert!(line.contains("not an executable file"), "{line}");

    fs::write(&conf, "# nothing\n").unwrap();
    let run = doctor(&w, &path, &[]);
    let line = run.stdout.lines().find(|l| l.contains("real git")).unwrap();
    assert!(line.contains("no usable `real_git"), "{line}");
    assert!(line.contains("tadpole shim install"), "{line}");
}

/// A repository record from the golden list, pointing its Git directory at `common`.
fn with_repo_at(d: &Daemon, common: &Path, management: &str) {
    let mut list = golden("repos.list.response")["result"].clone();
    list["repos"] = json!([list["repos"][0].clone()]);
    list["repos"][0]["common_dir"] = json!(common);
    list["repos"][0]["management"] = json!(management);
    d.override_result("repos.list", list);
}

fn healthy_status(d: &Daemon) {
    let mut status = golden("diagnostics.status.response")["result"].clone();
    status["attention"] = json!([]);
    status["volumes"] = json!([status["volumes"][0].clone()]);
    d.override_result("diagnostics.status", status);
}

#[test]
fn doctor_checks_that_each_marker_matches_the_registry() {
    let w = World::new();
    assert_eq!(w.install(&w.path(&[&w.real_dir])).code, 0);
    let path = w.path(&[&w.shim_dir(), &w.real_dir]);
    let d = Daemon::start();
    healthy_status(&d);
    let common = w.root().join("repo/.git");
    fs::create_dir_all(common.join("tadpole")).unwrap();
    let run_doctor = |d: &Daemon| {
        tadpole_with(
            &d.socket,
            &["doctor"],
            None,
            &[("PATH", &path), ("HOME", w.home().as_os_str())],
            None,
        )
    };

    // Matching marker: everything passes, exit 0.
    fs::write(common.join("tadpole/enabled"), "enabled\n").unwrap();
    with_repo_at(&d, &common, "enabled");
    let run = run_doctor(&d);
    assert_eq!(run.code, 0, "{}", run.stdout);
    assert!(run.stdout.contains("[ok  ] markers: 1"), "{}", run.stdout);
    assert!(run.stdout.contains("Everything checks out."));

    // The marker says paused while the service says enabled.
    fs::write(common.join("tadpole/enabled"), "paused\n").unwrap();
    let run = run_doctor(&d);
    assert_eq!(run.code, 5, "{}", run.stdout);
    let line = run.stdout.lines().find(|l| l.contains("markers")).unwrap();
    assert!(line.starts_with("[look]"), "{line}");
    assert!(
        line.contains("service says enabled but the marker says `paused`"),
        "{line}"
    );
    assert!(line.contains("tadpole resume acme-web"), "{line}");

    // No marker at all.
    fs::remove_file(common.join("tadpole/enabled")).unwrap();
    let run = run_doctor(&d);
    let line = run.stdout.lines().find(|l| l.contains("markers")).unwrap();
    assert!(line.contains("no marker"), "{line}");
    assert!(line.contains("plain Git"), "{line}");
}

// ---- release --purge --------------------------------------------------------------------

/// A fake repository: a Git directory with HEAD and objects, Tadpole's state directory and a
/// sibling file standing for a worktree.
fn fake_repo(w: &World) -> PathBuf {
    let common = w.root().join("repo/.git");
    fs::create_dir_all(common.join("objects")).unwrap();
    fs::write(common.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::create_dir_all(common.join("tadpole")).unwrap();
    fs::write(common.join("tadpole/enabled"), "enabled\n").unwrap();
    fs::write(common.join("tadpole/journal.log"), "x\n").unwrap();
    fs::write(w.root().join("repo/worktree-file.txt"), "keep me\n").unwrap();
    common
}

fn purge(d: &Daemon, args: &[&str], stdin: Option<&str>) -> Run {
    let mut a = vec!["release", "acme-web"];
    a.extend(args);
    tadpole_with(&d.socket, &a, None, &[], stdin)
}

#[test]
fn plain_release_keeps_the_state_directory() {
    let w = World::new();
    let common = fake_repo(&w);
    let d = Daemon::start();
    with_repo_at(&d, &common, "enabled");
    let run = purge(&d, &[], None);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(common.join("tadpole/journal.log").exists());
    assert!(!run.stdout.contains("Removed"));
}

#[test]
fn purge_with_yes_removes_only_the_state_directory() {
    let w = World::new();
    let common = fake_repo(&w);
    let d = Daemon::start();
    with_repo_at(&d, &common, "enabled");
    let run = purge(&d, &["--purge", "--yes"], None);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("Removed"), "{}", run.stdout);
    assert!(!common.join("tadpole").exists());
    // The repository and the worktree are untouched.
    assert!(common.join("HEAD").is_file() && common.join("objects").is_dir());
    assert!(w.root().join("repo/worktree-file.txt").is_file());
    assert!(d.seen_methods().contains(&"repos.remove".to_string()));
}

#[test]
fn purge_asks_first_and_a_no_changes_nothing() {
    let w = World::new();
    let common = fake_repo(&w);
    let d = Daemon::start();
    with_repo_at(&d, &common, "enabled");
    for answer in [Some("n\n"), Some("\n"), None] {
        let run = purge(&d, &["--purge"], answer);
        assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
        assert!(run.stderr.contains("Remove it? [y/N]"), "{}", run.stderr);
        assert!(run.stdout.contains("Nothing was changed"), "{}", run.stdout);
        assert!(common.join("tadpole/journal.log").exists());
    }
    assert!(
        !d.seen_methods().contains(&"repos.remove".to_string()),
        "the repository was not released either"
    );
    // A yes goes ahead.
    let run = purge(&d, &["--purge"], Some("yes\n"));
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!common.join("tadpole").exists());
}

#[test]
fn purge_does_nothing_when_the_service_refuses_the_release() {
    let w = World::new();
    let common = fake_repo(&w);
    let d = Daemon::start();
    with_repo_at(&d, &common, "enabled");
    d.force_error("repos.remove", "repos.remove.error.busy");
    let run = purge(&d, &["--purge", "--yes"], None);
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
    assert!(common.join("tadpole/journal.log").exists());
}

#[test]
fn purge_refuses_a_directory_that_is_not_a_git_directory() {
    let w = World::new();
    let not_git = w.root().join("precious");
    fs::create_dir_all(not_git.join("tadpole")).unwrap();
    fs::write(not_git.join("tadpole/data"), "x").unwrap();
    let d = Daemon::start();
    with_repo_at(&d, &not_git, "enabled");
    let run = purge(&d, &["--purge", "--yes"], None);
    assert_eq!(run.code, 1, "{}", run.stdout);
    assert!(
        run.stderr.contains("does not look like a Git directory"),
        "{}",
        run.stderr
    );
    assert!(not_git.join("tadpole/data").exists());
    assert!(!d.seen_methods().contains(&"repos.remove".to_string()));
}

#[test]
fn purge_keeps_unfinished_operation_records() {
    let w = World::new();
    let common = fake_repo(&w);
    fs::create_dir_all(common.join("tadpole/ops")).unwrap();
    fs::write(common.join("tadpole/ops/op1"), "unfinished").unwrap();
    let d = Daemon::start();
    with_repo_at(&d, &common, "enabled");
    let run = purge(&d, &["--purge", "--yes"], None);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("unfinished"), "{}", run.stderr);
    assert!(run.stderr.contains("Nothing was changed"), "{}", run.stderr);
    assert!(common.join("tadpole/ops/op1").exists());
    assert!(
        !d.seen_methods().contains(&"repos.remove".to_string()),
        "refused before releasing"
    );
}

#[test]
fn purge_keeps_the_only_copy_of_a_conflicted_file() {
    // `conflicts/<op>/<idx>-<name>` and `swap/<op>/` can hold the other version of a file.
    for sub in ["conflicts/op1/0-notes.txt", "swap/op2/0-data.bin"] {
        let w = World::new();
        let common = fake_repo(&w);
        let kept = common.join("tadpole").join(sub);
        fs::create_dir_all(kept.parent().unwrap()).unwrap();
        fs::write(&kept, "the only copy").unwrap();
        let d = Daemon::start();
        with_repo_at(&d, &common, "enabled");
        let run = purge(&d, &["--purge", "--yes"], None);
        assert_eq!(run.code, 1, "{sub}: {}{}", run.stdout, run.stderr);
        assert!(
            run.stderr.contains("kept copies of your files"),
            "{}",
            run.stderr
        );
        assert!(run.stderr.contains("Nothing was changed"), "{}", run.stderr);
        assert_eq!(fs::read_to_string(&kept).unwrap(), "the only copy");
        assert!(
            !d.seen_methods().contains(&"repos.remove".to_string()),
            "the repository was not released either"
        );
    }
}

/// Issue #531 F10: the removal journal is the only record that a removal stopped part-way.
#[test]
fn purge_keeps_the_record_of_an_unfinished_removal() {
    let w = World::new();
    let common = fake_repo(&w);
    let log = common.join("tadpole/removals.log");
    fs::write(&log, "op1\tremove\tintent\n").unwrap();
    fs::write(common.join("tadpole/removals.paths"), "op1\t/w/half-gone\n").unwrap();
    let d = Daemon::start();
    with_repo_at(&d, &common, "enabled");
    let run = purge(&d, &["--purge", "--yes"], None);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("/w/half-gone"), "{}", run.stderr);
    assert!(run.stderr.contains("Nothing was changed"), "{}", run.stderr);
    assert_eq!(fs::read_to_string(&log).unwrap(), "op1\tremove\tintent\n");
    assert!(
        !d.seen_methods().contains(&"repos.remove".to_string()),
        "refused before releasing"
    );
}

#[test]
fn purge_ignores_empty_conflict_and_swap_directories() {
    let w = World::new();
    let common = fake_repo(&w);
    fs::create_dir_all(common.join("tadpole/conflicts/op1")).unwrap();
    fs::create_dir_all(common.join("tadpole/swap")).unwrap();
    let d = Daemon::start();
    with_repo_at(&d, &common, "enabled");
    let run = purge(&d, &["--purge", "--yes"], None);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!common.join("tadpole").exists());
}

#[test]
fn purge_will_not_follow_a_symlinked_state_directory() {
    let w = World::new();
    let common = fake_repo(&w);
    let elsewhere = w.root().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("keep"), "x").unwrap();
    fs::remove_dir_all(common.join("tadpole")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, common.join("tadpole")).unwrap();
    let d = Daemon::start();
    with_repo_at(&d, &common, "enabled");
    let run = purge(&d, &["--purge", "--yes"], None);
    assert_eq!(run.code, 1, "{}", run.stdout);
    assert!(elsewhere.join("keep").exists());
}

// ---- coverage ----------------------------------------------------------------------------

#[test]
fn coverage_reports_counts_launchers_and_delegations() {
    let d = Daemon::start();
    let run = tadpole(&d.socket, &["coverage"], None);
    assert_eq!(run.code, 0, "{}", run.stderr);
    for want in [
        "managed 2   pending 1   missed 1   unmanaged 1   unknown 0",
        "orchestrator  managed",
        "codex-desktop  not seen in 7 days",
        "post checkout hook",
        "repository repo_a1b2c3",
        "no source",
        "missed coverage, repository repo_a1b2c3, worktree wt_feat04",
        "tadpole doctor",
        "-q or --lock",
        "TADPOLE_GIT_SHIM_EXPLAIN=1",
    ] {
        assert!(
            run.stdout.contains(want),
            "missing {want:?}:\n{}",
            run.stdout
        );
    }
    assert_eq!(d.seen_methods(), vec!["diagnostics.status"]);
    let json = tadpole(&d.socket, &["--json", "coverage"], None).json();
    assert_eq!(json, golden("diagnostics.status.response")["result"]);
}

#[test]
fn coverage_is_honest_when_nothing_was_observed() {
    let d = Daemon::start();
    let mut status = golden("diagnostics.status.response")["result"].clone();
    status["launchers"] = json!([]);
    status["delegations"] = json!([]);
    status["attention"] = json!([]);
    d.override_result("diagnostics.status", status);
    let run = tadpole(&d.socket, &["coverage"], None);
    assert!(
        run.stdout.contains("Launchers: none reported"),
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains("nothing recorded"), "{}", run.stdout);
    assert!(
        run.stdout.contains("No missed worktree needs attention."),
        "{}",
        run.stdout
    );
}

// ---- service start|stop ------------------------------------------------------------------

/// A fake `tadpoled`: records its arguments, then waits to be told to stop.
const FAKE_DAEMON: &str = "#!/bin/sh\n\
    echo \"$@\" > \"$(dirname \"$0\")/args\"\n\
    sleep 60 &\n\
    pid=$!\n\
    trap 'kill $pid 2>/dev/null; wait $pid 2>/dev/null; exit 0' TERM\n\
    wait\n";

/// Stops whatever service lives in `dir` when dropped, so a failed assertion leaks nothing.
struct StopOnDrop(PathBuf);
impl Drop for StopOnDrop {
    fn drop(&mut self) {
        let none = self.0.join("none.sock");
        let _ = tadpole(
            &none,
            &["service", "stop", "--dir", self.0.to_str().unwrap()],
            None,
        );
    }
}

/// Bind the socket the fake daemon would, once it has started (it writes `args` first).
fn pretend_to_listen(bin_dir: &Path, socket: PathBuf) {
    let args = bin_dir.join("args");
    std::thread::spawn(move || {
        for _ in 0..400 {
            if args.exists() {
                // Bind after the CLI removed any stale file.
                std::thread::sleep(std::time::Duration::from_millis(100));
                if let Ok(listener) = std::os::unix::net::UnixListener::bind(&socket) {
                    for _stream in listener.incoming() {}
                }
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    });
}

fn pid_alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

#[test]
fn service_start_runs_the_daemon_as_a_child_with_explained_paths_and_stop_ends_it() {
    let w = World::new();
    let bin = w.root().join("bin");
    executable(&bin.join("tadpoled"), FAKE_DAEMON);
    let dir = w.root().join("svc");
    let _guard = StopOnDrop(dir.clone());
    pretend_to_listen(&bin, dir.join("tadpole.sock"));
    let none = w.root().join("none.sock");
    let (dir_s, daemon_s) = (dir.to_str().unwrap(), bin.join("tadpoled"));

    let run = tadpole(
        &none,
        &[
            "service",
            "start",
            "--dir",
            dir_s,
            "--daemon",
            daemon_s.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    for want in [
        "Started the Tadpole service",
        &format!("directory: {dir_s}"),
        &format!("socket:    {dir_s}/tadpole.sock"),
        &format!("registry:  {dir_s}/registry.db"),
        &format!("log:       {dir_s}/tadpoled.log"),
        "not a login item and not a launchd job",
        &format!("export TADPOLE_SOCKET='{dir_s}/tadpole.sock'"),
    ] {
        assert!(
            run.stdout.contains(want),
            "missing {want:?}:\n{}",
            run.stdout
        );
    }
    // The daemon got exactly the socket and registry in that directory.
    assert_eq!(
        fs::read_to_string(bin.join("args")).unwrap().trim(),
        format!("--socket {dir_s}/tadpole.sock --db {dir_s}/registry.db")
    );
    let pid: u32 = fs::read_to_string(dir.join("tadpoled.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(pid_alive(pid), "the daemon outlives the command");
    assert_eq!(
        fs::metadata(dir.join("tadpoled.log"))
            .unwrap()
            .permissions()
            .mode()
            & 0o077,
        0
    );

    // Starting again changes nothing.
    let again = tadpole(
        &none,
        &[
            "service",
            "start",
            "--dir",
            dir_s,
            "--daemon",
            daemon_s.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(again.code, 0, "{}{}", again.stdout, again.stderr);
    assert!(
        again
            .stdout
            .contains(&format!("already running (process {pid})")),
        "{}",
        again.stdout
    );

    let stop = tadpole(&none, &["service", "stop", "--dir", dir_s], None);
    assert_eq!(stop.code, 0, "{}{}", stop.stdout, stop.stderr);
    assert!(stop
        .stdout
        .contains(&format!("Stopped the Tadpole service (process {pid})")));
    assert!(stop.stdout.contains("plain Git keeps working"));
    assert!(!pid_alive(pid));
    assert!(!dir.join("tadpoled.pid").exists());

    let again = tadpole(&none, &["--json", "service", "stop", "--dir", dir_s], None);
    assert_eq!(again.code, 0);
    assert_eq!(again.json()["state"], "not_running");
}

#[test]
fn service_start_reports_a_daemon_that_exits_at_once() {
    let w = World::new();
    let bin = w.root().join("bin");
    executable(
        &bin.join("tadpoled"),
        "#!/bin/sh\necho 'boom: cannot open registry' >&2\nexit 3\n",
    );
    let dir = w.root().join("svc");
    let none = w.root().join("none.sock");
    let run = tadpole(
        &none,
        &[
            "service",
            "start",
            "--dir",
            dir.to_str().unwrap(),
            "--daemon",
            bin.join("tadpoled").to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("exited right away"), "{}", run.stderr);
    assert!(
        run.stderr.contains("boom: cannot open registry"),
        "{}",
        run.stderr
    );
    assert!(!dir.join("tadpoled.pid").exists());
}

#[test]
fn service_start_explains_a_missing_daemon_and_a_too_long_directory() {
    let w = World::new();
    let none = w.root().join("none.sock");
    let dir = w.root().join("svc");
    let run = tadpole(
        &none,
        &[
            "service",
            "start",
            "--dir",
            dir.to_str().unwrap(),
            "--daemon",
            "/nonexistent/tadpoled",
        ],
        None,
    );
    assert_eq!(run.code, 1);
    assert!(
        run.stderr.contains("There is no `tadpoled`"),
        "{}",
        run.stderr
    );
    assert!(
        !dir.exists(),
        "nothing is created before the daemon is found"
    );

    let long = w.root().join("x".repeat(120));
    let run = tadpole(
        &none,
        &["service", "start", "--dir", long.to_str().unwrap()],
        None,
    );
    assert_eq!(run.code, 1);
    assert!(
        run.stderr.contains("too long for a Unix socket"),
        "{}",
        run.stderr
    );
}

#[test]
fn service_stop_leaves_a_stranger_alone() {
    // A pid file naming a live process that is not a tadpoled must never be signalled.
    let w = World::new();
    let dir = w.root().join("svc");
    fs::create_dir_all(&dir).unwrap();
    let mut sleeper =
        crate::test_child::TestChild::spawn(std::process::Command::new("sleep").arg("30"));
    fs::write(dir.join("tadpoled.pid"), format!("{}\n", sleeper.id())).unwrap();
    let none = w.root().join("none.sock");
    let run = tadpole(
        &none,
        &["service", "stop", "--dir", dir.to_str().unwrap()],
        None,
    );
    let alive = sleeper.try_wait().unwrap().is_none();
    drop(sleeper);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(alive, "the unrelated process was not signalled");
    assert!(run.stdout.contains("not running"), "{}", run.stdout);
}

// ---- release, then release --purge (usability pass 1, m1) --------------------------------

/// A real Git repository with a state directory Tadpole left behind, and a service that no
/// longer knows any repository (the state after a plain `release`).
fn released_repo(w: &World, d: &Daemon) -> PathBuf {
    let repo = w.root().join("released");
    fs::create_dir_all(&repo).unwrap();
    let init = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(init.status.success());
    fs::create_dir_all(repo.join(".git/tadpole")).unwrap();
    fs::write(repo.join(".git/tadpole/journal.log"), "x\n").unwrap();
    fs::write(repo.join("worktree-file.txt"), "keep me\n").unwrap();
    let mut list = golden("repos.list.response")["result"].clone();
    list["repos"] = json!([]);
    d.override_result("repos.list", list);
    d.override_result("worktrees.list", json!({ "worktrees": [] }));
    repo
}

#[test]
fn purge_after_a_plain_release_removes_the_leftover_state_directory() {
    let w = World::new();
    let d = Daemon::start();
    let repo = released_repo(&w, &d);
    let path = repo.to_str().unwrap();
    let run = tadpole_with(
        &d.socket,
        &["release", "--purge", "--yes", path],
        None,
        &[],
        None,
    );
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("Removed"), "{}", run.stdout);
    assert!(!repo.join(".git/tadpole").exists());
    // The repository and its files are untouched, and nothing was released again.
    assert!(repo.join(".git/HEAD").is_file() && repo.join("worktree-file.txt").is_file());
    assert!(!d.seen_methods().contains(&"repos.remove".to_string()));
}

#[test]
fn purge_after_a_release_asks_first_and_a_no_changes_nothing() {
    let w = World::new();
    let d = Daemon::start();
    let repo = released_repo(&w, &d);
    let path = repo.to_str().unwrap();
    let run = tadpole_with(
        &d.socket,
        &["release", "--purge", path],
        None,
        &[],
        Some("n\n"),
    );
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("Remove it? [y/N]"), "{}", run.stderr);
    assert!(repo.join(".git/tadpole/journal.log").exists());
}

#[test]
fn purge_of_an_unknown_path_with_nothing_to_remove_says_so() {
    let w = World::new();
    let d = Daemon::start();
    let repo = released_repo(&w, &d);
    fs::remove_dir_all(repo.join(".git/tadpole")).unwrap();
    let path = repo.to_str().unwrap();
    let run = tadpole_with(
        &d.socket,
        &["release", "--purge", "--yes", path],
        None,
        &[],
        None,
    );
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("does not know"), "{}", run.stderr);
}

#[test]
fn purge_after_a_release_still_keeps_unfinished_records() {
    let w = World::new();
    let d = Daemon::start();
    let repo = released_repo(&w, &d);
    fs::create_dir_all(repo.join(".git/tadpole/ops")).unwrap();
    fs::write(repo.join(".git/tadpole/ops/op1"), "unfinished").unwrap();
    let path = repo.to_str().unwrap();
    let run = tadpole_with(
        &d.socket,
        &["release", "--purge", "--yes", path],
        None,
        &[],
        None,
    );
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(repo.join(".git/tadpole/ops/op1").exists());
}

#[test]
fn a_path_inside_a_linked_worktree_is_resolved_by_git_without_listing_worktrees() {
    // `worktrees.list` classifies every worktree and is slow on a big repository; a path
    // command must not pay for that when Git can name the repository.
    let w = World::new();
    let d = Daemon::start();
    let repo = w.root().join("proj");
    fs::create_dir_all(&repo).unwrap();
    let git = |dir: &Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
    let linked = w.root().join("linked");
    git(
        &repo,
        &["worktree", "add", "-q", "-b", "x", linked.to_str().unwrap()],
    );
    let common = repo.join(".git").canonicalize().unwrap();
    with_repo_at(&d, &common, "enabled");

    let run = tadpole_with(
        &d.socket,
        &["pause", linked.to_str().unwrap()],
        None,
        &[],
        None,
    );
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let seen = d.seen_methods();
    assert!(seen.contains(&"repos.pause".to_string()), "{seen:?}");
    assert!(!seen.contains(&"worktrees.list".to_string()), "{seen:?}");
}

// ---- the two dates (install date, "managed since"), text only ------------------------

fn write_epochs(d: &Daemon, text: &str) {
    fs::write(d.socket.parent().unwrap().join("epochs.json"), text).unwrap();
}

const EPOCHS: &str = r#"{"installed_at": 1796736120, "repos": [
    {"id": "repo_a", "name": "acme-web", "enrolled_at": 1796740000},
    {"id": "repo_b", "name": "other", "enrolled_at": null}]}"#;

#[test]
fn status_shows_the_install_date_once_and_managed_since_per_repository() {
    let d = Daemon::start();
    write_epochs(&d, EPOCHS);
    let run = tadpole(&d.socket, &["status"], None);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stdout
            .contains("Tadpole installed: 2026-12-08 13:22 UTC"),
        "{}",
        run.stdout
    );
    assert_eq!(run.stdout.matches("Tadpole installed").count(), 1);
    assert!(
        run.stdout
            .contains("acme-web managed since 2026-12-08 14:26 UTC"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains("other managed since: not recorded"),
        "{}",
        run.stdout
    );
    // The documents for programs are untouched.
    let json = tadpole(&d.socket, &["--json", "status"], None).json();
    assert!(json.get("installed_at").is_none());
}

#[test]
fn status_without_the_dates_file_says_nothing_extra() {
    let d = Daemon::start();
    let run = tadpole(&d.socket, &["status"], None);
    assert!(!run.stdout.contains("Tadpole installed"), "{}", run.stdout);
}

#[test]
fn doctor_shows_the_dates_as_information_not_a_warning() {
    let w = World::new();
    assert_eq!(w.install(&w.path(&[&w.real_dir])).code, 0);
    let path = w.path(&[&w.shim_dir(), &w.real_dir]);
    let d = Daemon::start();
    healthy_status(&d);
    write_epochs(&d, EPOCHS);
    let common = w.root().join("repo/.git");
    fs::create_dir_all(common.join("tadpole")).unwrap();
    fs::write(common.join("tadpole/enabled"), "enabled\n").unwrap();
    with_repo_at(&d, &common, "enabled");
    let run = tadpole_with(
        &d.socket,
        &["doctor"],
        None,
        &[("PATH", &path), ("HOME", w.home().as_os_str())],
        None,
    );
    assert_eq!(run.code, 0, "{}", run.stdout);
    let line = run
        .stdout
        .lines()
        .find(|l| l.contains("dates"))
        .expect("a dates line");
    assert!(line.starts_with("[ok  ]"), "{line}");
    assert!(
        run.stdout.contains("acme-web managed since"),
        "{}",
        run.stdout
    );
}

/// A linked worktree whose `.git` file points at its admin directory with a RELATIVE path,
/// the way `git worktree add --relative-paths` writes it.
fn relative_worktree(root: &Path) -> PathBuf {
    let admin = root.join("main/.git/worktrees/wt1");
    fs::create_dir_all(&admin).unwrap();
    fs::write(admin.join("gitdir"), "../../../../wt/.git\n").unwrap();
    let wt = root.join("wt");
    fs::create_dir_all(&wt).unwrap();
    fs::write(wt.join(".git"), "gitdir: ../main/.git/worktrees/wt1\n").unwrap();
    wt
}

fn inventory_with_unmanaged_worktree(d: &Daemon, path: &Path) {
    let mut list = golden("worktrees.list.response")["result"].clone();
    list["worktrees"][4]["path"] = json!(path);
    list["worktrees"][4]["coverage"] = json!({"state": "unmanaged", "reason": null});
    d.override_result("worktrees.list", list);
}

#[test]
fn inventory_explains_a_legacy_worktree_with_a_relative_gitdir_from_any_working_directory() {
    let w = World::new();
    let d = Daemon::start();
    let wt = relative_worktree(w.root().as_path());
    inventory_with_unmanaged_worktree(&d, &wt);
    // Installed an hour from now: the worktree (made just now) predates it.
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3600;
    write_epochs(
        &d,
        &format!(
            r#"{{"installed_at": {at}, "repos": [{{"id": "repo_a1b2c3", "name": "acme-web", "enrolled_at": null}}]}}"#
        ),
    );
    // The test binary runs in the CLI crate directory, unrelated to the worktree: a
    // pointer resolved against it would find nothing and the explanation would be missing.
    let run = tadpole(&d.socket, &["inventory", "acme-web"], None);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let line = worktree_line(&run, "wt_feat04");
    assert!(
        line.contains("unmanaged (created before Tadpole was installed)"),
        "{line}"
    );
}

#[test]
fn a_stale_dates_file_is_not_mistaken_for_the_services() {
    // The CLI reads beside the socket only. A file elsewhere (where a registry might be)
    // is never read, so it cannot supply dates.
    let w = World::new();
    let d = Daemon::start();
    let wt = relative_worktree(w.root().as_path());
    inventory_with_unmanaged_worktree(&d, &wt);
    let elsewhere = w.root().join("db");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(
        elsewhere.join("epochs.json"),
        r#"{"installed_at": 4102444800, "repos": []}"#,
    )
    .unwrap();
    let run = tadpole(&d.socket, &["inventory", "acme-web"], None);
    assert!(
        !worktree_line(&run, "wt_feat04").contains("created before"),
        "{}",
        run.stdout
    );
}
