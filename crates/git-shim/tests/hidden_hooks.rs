//! Hooks that only another checkout can see (#905).
//!
//! The clone flow runs Git in places the command was not typed: registration
//! runs in the main checkout, and settling an unfinished creation runs in its
//! worktree. A hook named only there must not run, so the shim hands such an
//! add to plain Git before it settles or creates anything.
//!
//! Black box, twin repositories, disposable directories, private `HOME`.
//! Configuration-defined hooks (`hook.*`) run from Git 2.54 on. The default is
//! `/usr/bin/git`; set `TADPOLE_TEST_HOOK_GIT` to another Git to see their
//! markers too. Delegation is asserted on every version.
pub mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use common::{collect, Out, REAL_GIT, SHIM};

fn real_git() -> String {
    std::env::var("TADPOLE_TEST_HOOK_GIT").unwrap_or_else(|_| REAL_GIT.to_owned())
}

struct Side {
    _tmp: TempDir,
    root: PathBuf,
}

impl Side {
    fn new() -> Side {
        let tmp = tempfile::Builder::new()
            .prefix("shim-hidden-hooks")
            .tempdir()
            .unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        fs::create_dir_all(root.join("home")).unwrap();
        fs::write(
            root.join("shim.conf"),
            format!("real_git = {}\n", real_git()),
        )
        .unwrap();
        let side = Side { _tmp: tmp, root };
        common::seed_repo(&side.repo(), "hidden hooks", |args| side.git(args), || {});
        // The caller of every case: a detached linked worktree.
        side.git(&["worktree", "add", "-q", "--detach", "../first", "HEAD"]);
        side
    }

    fn repo(&self) -> PathBuf {
        self.root.join("repo")
    }

    fn common(&self) -> PathBuf {
        self.repo().join(".git")
    }

    fn run(&self, program: &str, cwd: &Path, args: &[&str]) -> Out {
        let mut cmd = common::command(program, cwd, &self.root.join("home"), "/usr/bin:/bin");
        cmd.args(args)
            .env("TADPOLE_GIT_SHIM_CONFIG", self.root.join("shim.conf"));
        collect(cmd.output().unwrap())
    }

    fn git(&self, args: &[&str]) -> Out {
        let out = self.run(&real_git(), &self.repo(), args);
        assert_eq!(out.code, Some(0), "git {args:?}: {}", out.stderr);
        out
    }

    fn script(&self, path: &Path, body: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A hook body that leaves a harmless marker and exits `code`.
    fn marker(&self, code: i32) -> String {
        format!("echo ran >> '{}/ran'\nexit {code}", self.root.display())
    }

    /// A `[hook "marker"]` section for `event`.
    fn configured_hook(&self, event: &str, code: i32) -> String {
        let command = self.root.join("marker.sh");
        self.script(&command, &self.marker(code));
        format!(
            "[hook \"marker\"]\n\tevent = {event}\n\tcommand = {}\n",
            command.display()
        )
    }

    /// Configuration that exists only while `main` is checked out.
    fn main_only(&self, text: &str) {
        let include = self.common().join("main.config");
        fs::write(&include, text).unwrap();
        self.git(&[
            "config",
            "includeIf.onbranch:main.path",
            include.to_str().unwrap(),
        ]);
    }

    fn enable(&self) {
        fs::create_dir_all(self.common().join("tadpole")).unwrap();
        fs::write(self.common().join("tadpole/enabled"), "enabled\n").unwrap();
    }

    fn op_records(&self) -> usize {
        fs::read_dir(self.common().join("tadpole/ops")).map_or(0, Iterator::count)
    }

    fn journal(&self) -> String {
        fs::read_to_string(self.common().join("tadpole/journal.log")).unwrap_or_default()
    }

    fn last_spool(&self) -> serde_json::Value {
        let text = fs::read_to_string(self.common().join("tadpole/spool/events.jsonl")).unwrap();
        serde_json::from_str(text.lines().last().unwrap()).unwrap()
    }

    fn norm(&self, text: &str) -> String {
        text.replace(self.root.to_str().unwrap(), "<ROOT>")
    }

    /// What plain Git and the shim must agree on after the add.
    fn state(&self) -> Vec<String> {
        let admin = self.common().join("worktrees/wt");
        vec![
            self.norm(&self.git(&["worktree", "list", "--porcelain"]).stdout),
            self.git(&["for-each-ref"]).stdout,
            self.norm(&fs::read_to_string(self.common().join("config")).unwrap()),
            self.norm(&fs::read_to_string(admin.join("config.worktree")).unwrap_or_default()),
            self.run(
                &real_git(),
                &self.root.join("wt"),
                &["status", "--porcelain=v2"],
            )
            .stdout,
            fs::read_to_string(self.root.join("ran")).unwrap_or_default(),
        ]
    }
}

struct Twin {
    shim: Side,
    plain: Side,
}

impl Twin {
    fn new(setup: impl Fn(&Side)) -> Twin {
        let twin = Twin {
            shim: Side::new(),
            plain: Side::new(),
        };
        twin.shim.enable();
        setup(&twin.shim);
        setup(&twin.plain);
        twin
    }

    /// `worktree add` from the detached caller, on both sides. Markers left by
    /// the setup are dropped first.
    #[track_caller]
    fn add(&self) -> Out {
        let run = |side: &Side, program: &str| {
            let _ = fs::remove_file(side.root.join("ran"));
            let out = side.run(
                program,
                &side.root.join("first"),
                &["worktree", "add", "--detach", "../wt", "HEAD"],
            );
            Out {
                code: out.code,
                stdout: side.norm(&out.stdout),
                stderr: side.norm(&out.stderr),
            }
        };
        let shim = run(&self.shim, SHIM);
        let plain = run(&self.plain, &real_git());
        assert_eq!(shim, plain, "output and status must equal plain Git");
        assert_eq!(self.shim.state(), self.plain.state());
        shim
    }

    /// The add went to plain Git with nothing of ours done first.
    #[track_caller]
    fn assert_delegated(&self) {
        assert_eq!(self.add().code, Some(0));
        assert!(!self.shim.root.join("ran").exists(), "a hidden hook ran");
        assert_eq!(self.shim.last_spool()["reason"], "hooks_unresolved");
    }

    #[track_caller]
    fn assert_managed(&self) {
        assert_eq!(self.add().code, Some(0));
        assert_eq!(self.shim.last_spool()["kind"], "created");
    }
}

#[test]
fn a_configured_hook_only_main_sees_does_not_run() {
    // A marker alone, and one that would reject the ref update.
    for code in [0, 1] {
        for post_checkout in [false, true] {
            let twin = Twin::new(|s| {
                s.main_only(&s.configured_hook("reference-transaction", code));
                if post_checkout {
                    s.script(&s.common().join("hooks/post-checkout"), ":");
                }
            });
            twin.assert_delegated();
            assert!(!twin.shim.journal().contains("\tregister\t"));
            assert_eq!(twin.shim.op_records(), 0);
        }
    }
}

#[test]
fn a_hooks_path_only_main_sees_does_not_run_its_hooks() {
    let twin = Twin::new(|s| {
        let dir = s.common().join("main-hooks");
        s.script(&dir.join("reference-transaction"), &s.marker(0));
        s.main_only(&format!("[core]\n\thooksPath = {}\n", dir.display()));
    });
    twin.assert_delegated();
    assert!(!twin.shim.journal().contains("\tregister\t"));
}

#[test]
fn a_relative_hooks_path_with_a_hook_only_in_main_does_not_run_it() {
    let twin = Twin::new(|s| {
        s.script(
            &s.repo().join("ignored-hooks/reference-transaction"),
            &s.marker(0),
        );
        s.git(&["config", "core.hooksPath", "ignored-hooks"]);
    });
    twin.assert_delegated();
    assert!(!twin.shim.journal().contains("\tregister\t"));
}

/// A shim creation killed at its index refresh leaves an unfinished record.
fn leave_unfinished(s: &Side) {
    leave_unfinished_at(s, "update-index");
}

/// The same, killed at the shim's first Git call with `call` in it.
fn leave_unfinished_at(s: &Side, call: &str) {
    leave_unfinished_with(s, call, &["--detach"]);
}

fn leave_unfinished_with(s: &Side, call: &str, form: &[&str]) {
    let conf = s.root.join("shim.conf");
    let killer = s.root.join("killing-git");
    s.script(
        &killer,
        &format!(
            "case \" $* \" in *\" {call} \"*) kill -9 $PPID; exit 1;; esac\nexec '{}' \"$@\"",
            real_git()
        ),
    );
    fs::write(&conf, format!("real_git = {}\n", killer.display())).unwrap();
    let mut args = vec!["worktree", "add"];
    args.extend(form);
    args.extend(["../stuck", "HEAD"]);
    let out = s.run(SHIM, &s.repo(), &args);
    assert_eq!(out.code, None, "the shim must have been killed: {out:?}");
    assert_eq!(s.op_records(), 1);
    fs::write(&conf, format!("real_git = {}\n", real_git())).unwrap();
}

/// Makes the shim's Git record the directory and arguments of every call.
fn log_git_calls(s: &Side) -> PathBuf {
    let log = s.root.join("calls");
    let logger = s.root.join("logging-git");
    s.script(
        &logger,
        &format!(
            "echo \"$(pwd -P) $*\" >> '{}'\nexec '{}' \"$@\"",
            log.display(),
            real_git()
        ),
    );
    fs::write(
        s.root.join("shim.conf"),
        format!("real_git = {}\n", logger.display()),
    )
    .unwrap();
    log
}

/// The admin directory of the worktree [`leave_unfinished`] registered.
fn stuck_admin(side: &Side) -> PathBuf {
    fs::read_dir(side.common().join("worktrees"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("stuck"))
        })
        .unwrap()
}

#[test]
fn a_hook_only_an_unfinished_worktree_sees_leaves_it_unsettled_and_still_shares() {
    let twin = Twin::new(|_| {});
    let s = &twin.shim;
    leave_unfinished(s);
    twin.plain
        .git(&["worktree", "add", "-q", "--detach", "../stuck", "HEAD"]);
    for side in [&twin.shim, &twin.plain] {
        side.git(&["config", "extensions.worktreeConfig", "true"]);
        let admin = stuck_admin(side);
        fs::write(
            admin.join("config.worktree"),
            side.configured_hook("post-index-change", 0),
        )
        .unwrap();
    }
    // The unfinished side has its own layout; compare only the new add.
    let _ = fs::remove_file(s.root.join("ran"));
    let out = s.run(
        SHIM,
        &s.root.join("first"),
        &["worktree", "add", "--detach", "../wt", "HEAD"],
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(!s.root.join("ran").exists(), "a hidden hook ran");
    assert_eq!(s.last_spool()["kind"], "created");
    assert_eq!(s.op_records(), 1, "left for a later settle");
}

#[test]
fn settings_every_checkout_shares_keep_the_worktree_managed() {
    // A conditional include that names no command, and a relative hooks path
    // whose hooks every checkout has.
    let twin = Twin::new(|s| {
        s.main_only("[user]\n\tname = Main Only\n");
    });
    twin.assert_managed();
    let twin = Twin::new(|s| {
        for checkout in [s.repo(), s.root.join("first")] {
            s.script(
                &checkout.join("ignored-hooks/reference-transaction"),
                "exit 0",
            );
        }
        s.git(&["config", "core.hooksPath", "ignored-hooks"]);
    });
    twin.assert_managed();
}

/// An include there could name a FIFO, which would block Git for ever. The
/// Desktop override is refused without Git ever running in that worktree.
#[test]
fn the_desktop_override_never_reads_an_unfinished_worktrees_includes() {
    let s = Side::new();
    s.enable();
    leave_unfinished(&s);
    s.git(&["config", "extensions.worktreeConfig", "true"]);
    fs::write(
        stuck_admin(&s).join("config.worktree"),
        format!("[include]\n\tpath = {}/included\n", s.root.display()),
    )
    .unwrap();
    let log = log_git_calls(&s);
    let out = s.run(
        SHIM,
        &s.repo(),
        &[
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "worktree",
            "add",
            "--detach",
            "../wt",
            "HEAD",
        ],
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(s.last_spool()["reason"], "hooks_unresolved");
    let calls = fs::read_to_string(&log).unwrap();
    assert!(
        !calls.lines().any(|l| l.contains("stuck")),
        "Git ran in the unfinished worktree:\n{calls}"
    );
}

#[test]
fn an_unfinished_record_without_a_git_directory_keeps_later_adds_managed() {
    let s = Side::new();
    s.enable();
    leave_unfinished(&s);
    fs::remove_dir_all(stuck_admin(&s)).unwrap();
    let out = s.run(
        SHIM,
        &s.root.join("first"),
        &["worktree", "add", "--detach", "../wt", "HEAD"],
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(s.last_spool()["kind"], "created");
    assert_eq!(s.op_records(), 1, "still reported by recovery");
}

/// A creation that died before registering left nothing at its path. Another
/// repository put there later is not probed, whatever its settings.
#[test]
fn an_unrelated_repository_at_a_dead_records_path_is_not_read() {
    let s = Side::new();
    s.enable();
    leave_unfinished_at(&s, "worktree add");
    let other = s.root.join("stuck");
    fs::create_dir_all(&other).unwrap();
    for args in [
        &["init", "-q"][..],
        &["config", "core.hooksPath", "their-hooks"],
    ] {
        let out = s.run(&real_git(), &other, args);
        assert_eq!(out.code, Some(0), "{out:?}");
    }
    let log = log_git_calls(&s);
    let out = s.run(
        SHIM,
        &s.root.join("first"),
        &["worktree", "add", "--detach", "../wt", "HEAD"],
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(s.last_spool()["kind"], "created");
    let calls = fs::read_to_string(&log).unwrap();
    let inside = format!("{} ", other.display());
    assert!(
        !calls.lines().any(|l| l.starts_with(&inside)),
        "Git ran in the unrelated repository:\n{calls}"
    );
}

/// A shared add from the main checkout with the caller's `-c` options.
fn add_with(s: &Side, options: &[&str]) {
    let mut args = Vec::new();
    for option in options {
        args.extend(["-c", option]);
    }
    args.extend(["worktree", "add", "--detach", "../wt", "HEAD"]);
    let _ = fs::remove_file(s.root.join("ran"));
    let out = s.run(SHIM, &s.repo(), &args);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(s.last_spool()["kind"], "created");
    assert!(!s.root.join("ran").exists(), "a hidden hook ran");
}

/// Settling never gets the command's `-c` options, so a hook one of them
/// switches off for this command would still run there.
#[test]
fn an_override_does_not_hide_an_unfinished_worktrees_own_hook() {
    let s = Side::new();
    s.enable();
    s.script(&s.common().join("hooks/post-index-change"), &s.marker(0));
    leave_unfinished(&s);
    let empty = s.root.join("no-hooks");
    fs::create_dir_all(&empty).unwrap();
    add_with(&s, &[&format!("core.hooksPath={}", empty.display())]);
    assert_eq!(s.op_records(), 1, "left for a later settle");
}

/// Nor does a hook that only such an option defines stop settling.
#[test]
fn an_override_that_adds_a_hook_does_not_stop_settling() {
    let s = Side::new();
    s.enable();
    leave_unfinished_with(&s, "update-index", &["-b", "topic"]);
    let include = s.root.join("topic.config");
    fs::write(&include, s.configured_hook("post-index-change", 0)).unwrap();
    add_with(
        &s,
        &[&format!(
            "includeIf.onbranch:topic.path={}",
            include.display()
        )],
    );
    assert_eq!(s.op_records(), 0, "settled");
}

/// Switching off what is not set there is no reason to wait.
#[test]
fn turning_the_monitor_off_still_settles() {
    let s = Side::new();
    s.enable();
    leave_unfinished(&s);
    add_with(&s, &["core.fsmonitor=false"]);
    assert_eq!(s.op_records(), 0, "settled");
}

/// A shared add from the detached caller that records every Git call, and runs
/// none of them in `not_ours`.
fn add_without_running_git_in(s: &Side, not_ours: &Path) {
    let log = log_git_calls(s);
    let out = s.run(
        SHIM,
        &s.root.join("first"),
        &["worktree", "add", "--detach", "../wt", "HEAD"],
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(s.last_spool()["kind"], "created");
    let calls = fs::read_to_string(&log).unwrap();
    let inside = format!("{} ", not_ours.display());
    assert!(
        !calls.lines().any(|l| l.starts_with(&inside)),
        "Git ran in {}:\n{calls}",
        not_ours.display()
    );
}

/// The unfinished creation registered and locked its path, which stays listed
/// after the directory is replaced by a clone of its own.
#[test]
fn a_clone_put_at_a_still_listed_path_is_not_read() {
    let s = Side::new();
    s.enable();
    leave_unfinished(&s);
    let stuck = s.root.join("stuck");
    fs::remove_dir_all(&stuck).unwrap();
    fs::create_dir_all(&stuck).unwrap();
    for args in [
        &["init", "-q"][..],
        &["config", "core.hooksPath", "their-hooks"],
    ] {
        let out = s.run(&real_git(), &stuck, args);
        assert_eq!(out.code, Some(0), "{out:?}");
    }
    let listed = s.git(&["worktree", "list", "--porcelain"]).stdout;
    assert!(listed.contains(stuck.to_str().unwrap()), "{listed}");
    add_without_running_git_in(&s, &stuck);
}

#[test]
fn another_repositorys_worktree_at_a_listed_path_is_not_read_or_settled() {
    let s = Side::new();
    s.enable();
    leave_unfinished(&s);
    let stuck = s.root.join("stuck");
    fs::remove_dir_all(&stuck).unwrap();
    let other = s.root.join("other");
    common::seed_repo(
        &other,
        "another repository",
        |args| {
            fs::create_dir_all(&other).unwrap();
            s.run(&real_git(), &other, args)
        },
        || {},
    );
    let out = s.run(
        &real_git(),
        &other,
        &["worktree", "add", "-q", "--detach", "../stuck", "HEAD"],
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    add_without_running_git_in(&s, &stuck);
    assert_eq!(s.op_records(), 1, "left for a later settle");
}

/// A creation killed between the rename into place and Git's links: Git lists
/// the hidden path, and recovery enters the final one.
#[test]
fn a_move_cut_short_is_probed_where_the_tree_is() {
    let s = Side::new();
    s.enable();
    leave_unfinished(&s);
    let op = fs::read_dir(s.common().join("tadpole/ops"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name();
    let hidden = s
        .root
        .join(format!(".tadpole-stage-{}", op.to_str().unwrap()))
        .join("tree/stuck");
    let admin = stuck_admin(&s);
    fs::write(
        admin.join("gitdir"),
        format!("{}\n", hidden.join(".git").display()),
    )
    .unwrap();
    s.git(&["config", "extensions.worktreeConfig", "true"]);
    let settings = admin.join("config.worktree");
    fs::write(&settings, s.configured_hook("post-index-change", 0)).unwrap();
    add_with(&s, &[]);
    assert_eq!(s.op_records(), 1, "left for a later settle");

    fs::remove_file(&settings).unwrap();
    s.git(&["worktree", "remove", "--force", "../wt"]);
    add_with(&s, &[]);
    assert_eq!(s.op_records(), 0, "repaired and settled");
}
