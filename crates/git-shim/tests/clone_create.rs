//! The shim creates worktrees through the clone backend (backlog item 1.6b).
//!
//! Every test runs the built `git` shim as a black box against twin
//! repositories: the same commits and ids, one side driven through the shim
//! with the enabled marker in place, the other by plain Git. A request the
//! shim takes over must leave the same worktree, the same refs, the same
//! stdout, stderr and exit status as plain Git (paths normalized, nothing
//! else), and the view must be `Managed`. A request it does not take over must
//! be plain Git's, byte for byte, and leave nothing of ours behind.
//!
//! Disposable directories, a scrubbed environment and a private `HOME` only.
#[path = "../../test_child.rs"]
mod test_child;

#[path = "clone_create/harness.rs"]
mod harness;

pub mod common;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use tadpole_conformance::runner::{run_trace_with, GitProgram, PlainGit, RunOptions, Trace};
use tadpole_core::backend::{backend_contract, JournalReader, StorageBackend};
use tadpole_core::clone::backend::{CloneBackend, PathRepoResolver};
use tadpole_core::git::Git;
use tadpole_core::types::{
    BackendError, Capability, CommitId, Coverage, CreateOutcome, CreateRequest, Expectation,
    JournalState, ReclaimEstimate, RecoveryReport, ReleaseReport, RepoId, ReshareOutcome, Target,
    ViewHandle, ViewReport,
};
use tempfile::TempDir;

use common::{alive, collect, direct_git, Out, REAL_GIT, SHIM};

// ---------------------------------------------------------------------------
// Running Git and the shim
// ---------------------------------------------------------------------------

fn base_command(program: &str, cwd: &Path, home: &Path) -> Command {
    let mut cmd = common::command(program, cwd, home, "/usr/bin:/bin");
    // A progress meter must not depend on machine load.
    cmd.env("GIT_PAGER", "cat")
        .env("GIT_PROGRESS_DELAY", "3600");
    cmd
}

/// One half of a twin: a root with `home/`, `repo/` and the shim's config.
struct Side {
    _tmp: TempDir,
    root: PathBuf,
    head: String,
}

impl Side {
    fn new(setup: &dyn Fn(&Side)) -> Side {
        Self::new_in(&std::env::temp_dir(), setup)
    }

    fn new_in(dir: &Path, setup: &dyn Fn(&Side)) -> Side {
        let tmp = tempfile::Builder::new()
            .prefix("shim-create")
            .tempdir_in(dir)
            .unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        fs::create_dir_all(root.join("home")).unwrap();
        fs::write(root.join("shim.conf"), format!("real_git = {REAL_GIT}\n")).unwrap();
        let mut side = Side {
            _tmp: tmp,
            root,
            head: String::new(),
        };
        let repo = side.repo();
        side.head = common::seed_repo(
            &repo,
            "first commit subject",
            |args| side.git(args),
            || {
                fs::write(repo.join("sub/big.bin"), vec![7u8; 300_000]).unwrap();
                fs::write(repo.join("run.sh"), "#!/bin/sh\necho hi\n").unwrap();
                fs::set_permissions(repo.join("run.sh"), fs::Permissions::from_mode(0o755))
                    .unwrap();
                symlink("a.txt", repo.join("link")).unwrap();
            },
        );
        setup(&side);
        side
    }

    fn repo(&self) -> PathBuf {
        self.root.join("repo")
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn common(&self) -> PathBuf {
        self.repo().join(".git")
    }

    fn git(&self, args: &[&str]) -> Out {
        self.git_in(&self.repo(), args)
    }

    fn git_in(&self, cwd: &Path, args: &[&str]) -> Out {
        let out = collect(
            base_command(direct_git(), cwd, &self.home())
                .args(args)
                .output()
                .unwrap(),
        );
        assert_eq!(out.code, Some(0), "git {args:?}: {}", out.stderr);
        out
    }

    /// Runs `program` (plain Git or the shim) with `args` in `cwd`.
    fn run(&self, program: &str, cwd: &Path, args: &[&str], env: &[(&str, &OsString)]) -> Out {
        let mut cmd = base_command(program, cwd, &self.home());
        cmd.args(args)
            .env("TADPOLE_GIT_SHIM_CONFIG", self.root.join("shim.conf"));
        for (k, v) in env {
            cmd.env(k, v);
        }
        collect(cmd.output().unwrap())
    }

    /// `branch.*` settings, empty when there are none (Git exits 1 then).
    fn branch_config(&self) -> String {
        collect(
            base_command(direct_git(), &self.repo(), &self.home())
                .args(["config", "--get-regexp", r"^branch\."])
                .output()
                .unwrap(),
        )
        .stdout
    }

    fn marker(&self) -> PathBuf {
        self.common().join("tadpole/enabled")
    }

    fn write_marker(&self, content: &[u8]) {
        fs::create_dir_all(self.common().join("tadpole")).unwrap();
        fs::write(self.marker(), content).unwrap();
    }

    /// What the clone backend says about the worktree at `path`.
    fn coverage(&self, path: &Path) -> Result<Coverage, BackendError> {
        let git = Git::new().scrubbed(self.home());
        let backend =
            CloneBackend::new(std::sync::Arc::new(PathRepoResolver::with_git(git.clone())))
                .with_git(git);
        backend
            .inspect(&ViewHandle {
                backend: backend.id(),
                repo: RepoId::new(self.repo().to_string_lossy()),
                path: path.to_path_buf(),
            })
            .map(|r| r.coverage)
    }

    fn journal_text(&self) -> String {
        fs::read_to_string(self.common().join("tadpole/journal.log")).unwrap_or_default()
    }

    fn op_records(&self) -> Vec<String> {
        fs::read_dir(self.common().join("tadpole/ops"))
            .map(|d| {
                d.filter_map(Result::ok)
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Replaces this side's root so two sides compare equal.
    fn norm(&self, text: &str) -> String {
        text.replace(self.root.to_str().unwrap(), "<ROOT>")
    }

    fn norm_out(&self, out: &Out) -> Out {
        Out {
            code: out.code,
            stdout: self.norm(&out.stdout),
            stderr: self.norm(&out.stderr),
        }
    }

    /// Everything observable about the repository and one worktree.
    fn snapshot(&self, wt: &Path) -> BTreeMap<String, String> {
        let mut m = BTreeMap::new();
        let mut put = |k: &str, v: String| {
            m.insert(k.to_string(), self.norm(&v));
        };
        put(
            "worktrees",
            self.git(&["worktree", "list", "--porcelain"]).stdout,
        );
        put(
            "refs",
            self.git(&["for-each-ref", "--format=%(refname) %(objectname)"])
                .stdout,
        );
        put("branch-config", self.branch_config());
        if wt.join(".git").exists() {
            put(
                "status",
                self.git_in(wt, &["status", "--porcelain=v2", "--branch"])
                    .stdout,
            );
            put("ls-files", self.git_in(wt, &["ls-files", "-s"]).stdout);
            put("head", self.git_in(wt, &["rev-parse", "HEAD"]).stdout);
            put("files", tree_listing(wt));
        } else if wt.exists() {
            put("files", tree_listing(wt));
        } else {
            put("missing", wt.display().to_string());
        }
        m
    }
}

/// Names, kinds, modes and bytes of every file outside `.git`.
fn tree_listing(root: &Path) -> String {
    if !root.is_dir() {
        return format!(
            "not a directory: {}",
            fs::symlink_metadata(root).unwrap().len()
        );
    }
    fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
        let mut entries: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap()).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            if e.file_name() == ".git" {
                continue;
            }
            let rel = p.strip_prefix(root).unwrap().display().to_string();
            let meta = fs::symlink_metadata(&p).unwrap();
            if meta.is_dir() {
                out.push(format!("d {rel}"));
                walk(&p, root, out);
            } else if meta.file_type().is_symlink() {
                out.push(format!(
                    "l {rel} -> {}",
                    fs::read_link(&p).unwrap().display()
                ));
            } else {
                let bytes = fs::read(&p).unwrap();
                let sum = bytes
                    .iter()
                    .fold(0u64, |a, b| a.wrapping_mul(131).wrapping_add(u64::from(*b)));
                out.push(format!(
                    "f {rel} mode={:o} len={} sum={sum}",
                    meta.permissions().mode() & 0o7777,
                    bytes.len()
                ));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.join("\n")
}

/// A pair of identical repositories: `shim` is driven through the shim, `plain`
/// by plain Git.
struct Twin {
    shim: Side,
    plain: Side,
}

impl Twin {
    fn new() -> Twin {
        Self::with(&|_| {})
    }

    fn with(setup: &dyn Fn(&Side)) -> Twin {
        let shim = Side::new(setup);
        let plain = Side::new(setup);
        assert_eq!(shim.head, plain.head, "twins must share commit ids");
        Twin { shim, plain }
    }

    fn enable(&self) {
        self.shim.write_marker(b"enabled\n");
    }

    /// Runs `args` on both sides. `{wt}` in any argument is replaced by the
    /// side's own `<root>/<name>` and `{head}` by the commit id; the same
    /// relative `cwd` is used. Returns the two normalized outputs.
    fn run_both(&self, cwd_rel: &str, args: &[&str], env: &[(&str, &OsString)]) -> (Out, Out) {
        let one = |side: &Side, program: &str| {
            let subst: Vec<String> = args
                .iter()
                .map(|a| {
                    a.replace("{root}", side.root.to_str().unwrap())
                        .replace("{head}", &side.head)
                })
                .collect();
            let refs: Vec<&str> = subst.iter().map(String::as_str).collect();
            side.norm_out(&side.run(program, &side.root.join(cwd_rel), &refs, env))
        };
        (one(&self.shim, SHIM), one(&self.plain, REAL_GIT))
    }

    #[track_caller]
    fn assert_success(&self, cwd: &str, args: &[&str], env: &[(&str, &OsString)], label: &str) {
        let (shim, plain) = self.run_both(cwd, args, env);
        assert_eq!(
            plain.code,
            Some(0),
            "{label}: plain Git must succeed: {plain:?}"
        );
        assert_eq!(
            shim, plain,
            "{label}: output and status must equal plain Git"
        );
    }

    #[track_caller]
    fn assert_parity(&self, cwd: &str, args: &[&str], env: &[(&str, &OsString)], label: &str) {
        self.assert_success(cwd, args, env, label);
        self.assert_same_state("wt", label);
    }

    #[track_caller]
    fn assert_refused(&self, args: &[&str], label: &str) {
        let (shim, plain) = self.run_both("repo", args, &[]);
        assert_ne!(
            plain.code,
            Some(0),
            "{label}: plain Git must refuse: {plain:?}"
        );
        assert_eq!(
            shim, plain,
            "{label}: message and status must equal plain Git"
        );
    }

    fn assert_same_state(&self, name: &str, label: &str) {
        let a = self.shim.snapshot(&self.shim.root.join(name));
        let b = self.plain.snapshot(&self.plain.root.join(name));
        assert_eq!(
            a, b,
            "{label}: repository or worktree state differs from plain Git"
        );
    }
}

const CODEX_ADD: &[&str] = &[
    "-c",
    "safe.bareRepository=explicit",
    "-c",
    "core.fsmonitor=false",
    "worktree",
    "add",
    "--detach",
    "../wt",
    "{head}",
];

fn parity(twin: &Twin, cwd: &str, args: &[&str], vars: &[(&str, &str)]) {
    let vars: Vec<_> = vars.iter().map(|(k, v)| (*k, OsString::from(v))).collect();
    let env: Vec<_> = vars.iter().map(|(k, v)| (*k, v)).collect();
    twin.assert_parity(cwd, args, &env, &args.join(" "));
}

fn replay(cwd: &str, args: &[&str], vars: &[(&str, &str)]) -> Twin {
    let twin = Twin::new();
    twin.enable();
    parity(&twin, cwd, args, vars);
    twin
}

fn assert_managed(side: &Side, name: &str, label: &str) {
    assert_eq!(
        side.coverage(&side.root.join(name))
            .unwrap_or_else(|e| panic!("{label}: {e:?}\n{}", side.journal_text())),
        Coverage::Managed,
        "{label}: the shim must have created this worktree with the clone backend\n{}",
        side.journal_text()
    );
    assert!(
        side.journal_text().contains("\tfinish\tdone"),
        "{label}: journal: {}",
        side.journal_text()
    );
}

fn assert_not_ours(side: &Side, name: &str, label: &str) {
    let wt = side.root.join(name);
    if wt.exists() {
        assert_ne!(
            side.coverage(&wt).ok(),
            Some(Coverage::Managed),
            "{label}: must not be managed"
        );
    }
    assert!(
        !side.journal_text().contains("\tregister\t"),
        "{label}: a passthrough must not journal: {}",
        side.journal_text()
    );
    assert!(side.op_records().is_empty(), "{label}: operation records");
}

// ---------------------------------------------------------------------------
// Supported forms in an enabled repository
// ---------------------------------------------------------------------------

#[test]
fn supported_forms_in_an_enabled_repository_are_created_by_clones_and_equal_plain_git() {
    // (label, cwd relative to the root, arguments)
    let cases: &[(&str, &str, &[&str])] = &[
        (
            "new branch at an id, absolute path",
            "repo",
            &["worktree", "add", "-b", "feat", "{root}/wt", "{head}"],
        ),
        (
            "detached at an id",
            "repo",
            &["worktree", "add", "--detach", "{root}/wt", "{head}"],
        ),
        (
            "detached, short flag, relative path",
            "repo",
            &["worktree", "add", "-d", "../wt", "{head}"],
        ),
        (
            "-C and a relative path",
            ".",
            &common::orchestrator_add("repo", "feat", "../wt", "{head}"),
        ),
        (
            "start point typed as HEAD",
            "repo",
            &["worktree", "add", "-b", "feat", "../wt", "HEAD"],
        ),
        (
            "start point typed as a local branch",
            "repo",
            &["worktree", "add", "-b", "feat", "../wt", "existing"],
        ),
        ("launcher -c overrides", "repo", CODEX_ADD),
        (
            "options after the positionals",
            "repo",
            &["worktree", "add", "../wt", "{head}", "-b", "feat"],
        ),
        (
            "from a subdirectory",
            "repo/sub",
            &["worktree", "add", "-b", "feat", "../../wt", "{head}"],
        ),
    ];
    for (label, cwd, args) in cases {
        let twin = replay(cwd, args, &[]);
        assert_managed(&twin.shim, "wt", label);
        assert_ne!(
            twin.plain.coverage(&twin.plain.root.join("wt")).ok(),
            Some(Coverage::Managed),
            "{label}: the plain side is never managed"
        );
    }
}

#[test]
fn a_creation_from_a_linked_worktree_uses_the_main_repositorys_marker() {
    let twin = Twin::new();
    twin.enable();
    for side in [&twin.shim, &twin.plain] {
        side.git(&["worktree", "add", "-q", "--detach", "../first", "HEAD"]);
    }
    let (shim, plain) = twin.run_both(
        "first",
        &["worktree", "add", "-b", "feat", "../second", "{head}"],
        &[],
    );
    assert_eq!(shim, plain);
    twin.assert_same_state("second", "from a linked worktree");
    assert_managed(&twin.shim, "second", "from a linked worktree");
}

#[test]
fn the_start_point_that_sets_up_tracking_equals_plain_git() {
    let setup = |s: &Side| {
        s.git(&["config", "remote.origin.url", "/nonexistent/remote.git"]);
        s.git(&[
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/remotes/origin/*",
        ]);
        s.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    };
    let twin = Twin::with(&setup);
    twin.enable();
    let (shim, plain) = twin.run_both(
        "repo",
        &["worktree", "add", "-b", "feat", "../wt", "origin/main"],
        &[],
    );
    assert_eq!(plain.code, Some(0), "{plain:?}");
    assert!(
        plain.stdout.contains("set up to track") || plain.stderr.contains("set up to track"),
        "fixture must exercise tracking: {plain:?}"
    );
    assert_eq!(
        shim, plain,
        "the tracking message and exit status must equal plain Git"
    );
    twin.assert_same_state("wt", "tracking start point");
}

// ---------------------------------------------------------------------------
// Refusals plain Git makes before it changes anything
// ---------------------------------------------------------------------------

#[test]
fn requests_plain_git_refuses_get_plain_gits_message_and_status_and_leave_nothing() {
    type Prep = &'static dyn Fn(&Side);
    let cases: &[(&str, Prep, &[&str])] = &[
        (
            "path exists",
            &|s| {
                fs::create_dir_all(s.root.join("wt")).unwrap();
                fs::write(s.root.join("wt/occupied"), "x").unwrap();
            },
            &["worktree", "add", "-b", "feat", "{root}/wt", "{head}"],
        ),
        (
            "branch exists",
            &|_| {},
            &["worktree", "add", "-b", "existing", "{root}/wt", "{head}"],
        ),
        (
            "unknown commit",
            &|_| {},
            &["worktree", "add", "-b", "feat", "{root}/wt", "no-such-rev"],
        ),
        (
            "bad branch name",
            &|_| {},
            &["worktree", "add", "-b", "bad..name", "{root}/wt", "{head}"],
        ),
        (
            "detached, path exists",
            &|s| fs::write(s.root.join("wt"), "x").unwrap(),
            &["worktree", "add", "--detach", "{root}/wt", "{head}"],
        ),
    ];
    for (label, prep, args) in cases {
        let twin = Twin::new();
        twin.enable();
        prep(&twin.shim);
        prep(&twin.plain);
        twin.assert_refused(args, label);
        twin.assert_same_state("wt", label);
        assert_not_ours(&twin.shim, "wt", label);
    }
}

// ---------------------------------------------------------------------------
// The marker
// ---------------------------------------------------------------------------

#[test]
fn only_the_enabled_marker_turns_the_clone_path_on() {
    let args = ["worktree", "add", "-b", "feat", "{root}/wt", "{head}"];
    // Content that means "on", with and without the line ending.
    for content in [&b"enabled"[..], b"enabled\n"] {
        let twin = Twin::new();
        twin.shim.write_marker(content);
        let (shim, plain) = twin.run_both("repo", &args, &[]);
        assert_eq!(shim, plain, "{content:?}");
        assert_managed(&twin.shim, "wt", &format!("{content:?}"));
    }
    // Everything else means "off": plain Git runs, nothing of ours is written.
    let off: &[(&str, Option<&[u8]>)] = &[
        ("missing", None),
        ("paused", Some(b"paused\n")),
        ("paused without newline", Some(b"paused")),
        ("empty", Some(b"")),
        ("wrong case", Some(b"ENABLED\n")),
        ("extra text", Some(b"enabled yes\n")),
        ("two lines", Some(b"enabled\nenabled\n")),
        ("leading space", Some(b" enabled\n")),
        ("garbage", Some(&[0xff, 0xfe, 0x00, 0x01])),
        ("large", Some(&[b'e'; 70_000])),
    ];
    for (label, content) in off {
        let twin = Twin::new();
        if let Some(c) = content {
            twin.shim.write_marker(c);
        }
        twin.assert_parity("repo", &args, &[], label);
        assert_not_ours(&twin.shim, "wt", label);
    }
}

#[test]
fn a_marker_that_is_not_a_plain_readable_file_means_off() {
    // A directory, a symlink to a file that says "enabled", and an unreadable file.
    let args = ["worktree", "add", "--detach", "{root}/wt", "{head}"];
    type Make = &'static dyn Fn(&Side);
    let cases: &[(&str, Make)] = &[
        ("directory", &|s| {
            fs::create_dir_all(s.marker()).unwrap();
        }),
        ("symlink", &|s| {
            // A one-byte relative target (#573 H02), so the link is turned away for being
            // a link, not for the length of a long target path.
            fs::create_dir_all(s.common().join("tadpole")).unwrap();
            fs::write(s.common().join("tadpole/e"), "enabled\n").unwrap();
            symlink("e", s.marker()).unwrap();
        }),
        ("unreadable", &|s| {
            s.write_marker(b"enabled\n");
            fs::set_permissions(s.marker(), fs::Permissions::from_mode(0o000)).unwrap();
        }),
    ];
    for (label, make) in cases {
        let twin = Twin::new();
        make(&twin.shim);
        twin.assert_success("repo", &args, &[], label);
        assert_not_ours(&twin.shim, "wt", label);
    }
}

#[test]
fn a_marker_in_another_repository_does_not_enable_this_one() {
    let twin = Twin::new();
    // The marker sits in the wrong place: the repository root, not the common dir.
    fs::create_dir_all(twin.shim.repo().join("tadpole")).unwrap();
    fs::write(twin.shim.repo().join("tadpole/enabled"), "enabled\n").unwrap();
    let (shim, plain) = twin.run_both(
        "repo",
        &["worktree", "add", "-b", "feat", "{root}/wt", "{head}"],
        &[],
    );
    assert_eq!(shim, plain);
    assert_not_ours(&twin.shim, "wt", "misplaced marker");
}

// ---------------------------------------------------------------------------
// Delegation and unsupported forms pass through untouched
// ---------------------------------------------------------------------------

#[test]
fn a_delegated_request_runs_plain_git_with_the_original_arguments() {
    type Setup = &'static dyn Fn(&Side);
    let cases: &[(&str, Setup)] = &[
        ("sparse checkout", &|s| {
            s.git(&["sparse-checkout", "init", "--cone"]);
            s.git(&["sparse-checkout", "set", "sub"]);
        }),
        ("transforming attributes", &|s| {
            fs::write(s.repo().join(".gitattributes"), "*.txt text eol=crlf\n").unwrap();
            s.git(&["add", ".gitattributes"]);
            s.git(&["commit", "-q", "-m", "attributes"]);
        }),
    ];
    for (label, setup) in cases {
        let twin = Twin::with(setup);
        twin.enable();
        let head = twin
            .shim
            .git(&["rev-parse", "HEAD"])
            .stdout
            .trim()
            .to_string();
        let args_owned = [
            "worktree".to_string(),
            "add".into(),
            "-b".into(),
            "feat".into(),
            "{root}/wt".into(),
            head,
        ];
        let args: Vec<&str> = args_owned.iter().map(String::as_str).collect();
        twin.assert_parity("repo", &args, &[], label);
        assert_not_ours(&twin.shim, "wt", label);
    }
}

#[test]
fn a_linked_add_preserves_the_callers_persistent_hooks_setting() {
    for prefix in [&[][..], &["-c", "core.hooksPath=/dev/null"][..]] {
        let twin = Twin::new();
        twin.enable();
        for side in [&twin.shim, &twin.plain] {
            side.git(&["worktree", "add", "-q", "--detach", "../first", "HEAD"]);
            side.git(&["config", "extensions.worktreeConfig", "true"]);
            side.git(&["config", "core.hooksPath", "/dev/null"]);
            let hooks = side.repo().join("main-hooks");
            side.git(&[
                "config",
                "--worktree",
                "core.hooksPath",
                hooks.to_str().unwrap(),
            ]);
            let script = format!("#!/bin/sh\necho ran >> '{}/ran'\n", side.root.display());
            for hook in ["reference-transaction", "post-index-change"] {
                put_hook(side, "main-hooks", hook, &script);
            }
        }
        // The invoking linked worktree sees /dev/null. Only Git can safely
        // choose the worktree config to copy after the command override expires.
        let mut args = prefix.to_vec();
        args.extend(["worktree", "add", "--detach", "../wt", "{head}"]);
        twin.assert_success("first", &args, &[], "linked worktree config");
        for side in [&twin.plain, &twin.shim] {
            assert!(!side.root.join("ran").exists(), "main worktree hook ran");
            let path = side.git_in(&side.root.join("wt"), &["config", "core.hooksPath"]);
            assert_eq!(path.stdout.trim(), "/dev/null");
        }
        twin.assert_same_state("wt", "linked worktree config");
        assert_not_ours(&twin.shim, "wt", "linked worktree config");
        assert_eq!(twin.shim.spool()[0]["reason"], "hooks_unresolved");
    }
}

#[test]
fn a_linked_add_delegates_when_only_main_sees_a_configured_hook() {
    let twin = Twin::new();
    twin.enable();
    for side in [&twin.shim, &twin.plain] {
        side.git(&["worktree", "add", "-q", "--detach", "../first", "HEAD"]);
        // Configured hooks can run independently of hooksPath on newer Git.
        let include = side.common().join("main.config");
        fs::write(
            &include,
            format!(
                "[hook \"marker\"]\n event = reference-transaction\n command = echo ran >> '{}'/ran\n",
                side.root.display()
            ),
        )
        .unwrap();
        side.git(&[
            "config",
            "includeIf.onbranch:main.path",
            include.to_str().unwrap(),
        ]);
        let query = ["config", "--get", "hook.marker.event"];
        assert_eq!(side.git(&query).stdout.trim(), "reference-transaction");
        let linked = side.run(direct_git(), &side.root.join("first"), &query, &[]);
        assert_eq!(linked.code, Some(1), "{linked:?}");
    }
    twin.assert_success(
        "first",
        &[
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "worktree",
            "add",
            "--detach",
            "../wt",
            "{head}",
        ],
        &[],
        "main-only configured hook",
    );
    for side in [&twin.plain, &twin.shim] {
        assert!(!side.root.join("ran").exists(), "main-only hook ran");
    }
    twin.assert_same_state("wt", "main-only configured hook");
    assert_not_ours(&twin.shim, "wt", "main-only configured hook");
    assert_eq!(twin.shim.spool()[0]["reason"], "hooks_unresolved");
}

#[test]
fn a_hooks_path_of_dev_null_disables_hooks_and_keeps_the_worktree_managed() {
    // Git disables file hooks for this exact override. A real executable in
    // the default directory must stay dormant throughout registration and checkout.
    for vars in [Vec::new(), codex_desktop_config()] {
        let twin = Twin::with(&|side| {
            let script = format!(
                "#!/bin/sh\necho ran >> '{}/ran'\nexit 9\n",
                side.root.display()
            );
            for hook in [
                "post-checkout",
                "reference-transaction",
                "post-index-change",
            ] {
                put_hook(side, ".git/hooks", hook, &script);
            }
        });
        twin.enable();
        let env: Vec<_> = vars.iter().map(|(k, v)| (k.as_str(), v)).collect();
        twin.assert_success(
            "repo",
            &common::codex_disabled_hooks("../wt"),
            &env,
            "hooksPath=/dev/null",
        );
        for side in [&twin.plain, &twin.shim] {
            assert!(!side.root.join("ran").exists(), "a disabled hook ran");
        }
        twin.assert_same_state("wt", "hooksPath=/dev/null");
        assert_managed(&twin.shim, "wt", "hooksPath=/dev/null");
    }
}

#[test]
fn unsupported_forms_pass_through_even_when_enabled() {
    let forms: &[&[&str]] = &[
        &[
            "worktree",
            "add",
            "--force",
            "-b",
            "feat",
            "{root}/wt",
            "{head}",
        ],
        &[
            "worktree",
            "add",
            "--track",
            "--no-track",
            "-B",
            "feat",
            "{root}/wt",
            "{head}",
        ],
        &["worktree", "add", "{root}/wt", "existing"],
        &[
            "worktree",
            "add",
            "-d",
            "--no-checkout",
            "{root}/wt",
            "{head}",
        ],
        &["worktree", "add", "--detach", "{root}/wt/", "{head}"],
        &["worktree", "list"],
        &["status", "--porcelain"],
    ];
    for args in forms {
        let twin = Twin::new();
        twin.enable();
        let (shim, plain) = twin.run_both("repo", args, &[]);
        assert_eq!(shim, plain, "{args:?}");
        assert_not_ours(&twin.shim, "wt", &format!("{args:?}"));
        if args.starts_with(&["worktree", "add"]) {
            assert_eq!(twin.shim.spool().len(), 1, "{args:?}");
        }
    }
}

#[test]
fn redirecting_environment_passes_through_even_when_enabled() {
    let twin = Twin::new();
    twin.enable();
    let env_val = OsString::from(twin.shim.common());
    let plain_env = OsString::from(twin.plain.common());
    let args = ["worktree", "add", "--detach", "{root}/wt", "{head}"];
    let one = |side: &Side, program: &str, val: &OsString| {
        let subst: Vec<String> = args
            .iter()
            .map(|a| {
                a.replace("{root}", side.root.to_str().unwrap())
                    .replace("{head}", &side.head)
            })
            .collect();
        let refs: Vec<&str> = subst.iter().map(String::as_str).collect();
        side.norm_out(&side.run(program, &side.root, &refs, &[("GIT_DIR", val)]))
    };
    let shim = one(&twin.shim, SHIM, &env_val);
    let plain = one(&twin.plain, REAL_GIT, &plain_env);
    assert_eq!(shim, plain);
    assert_not_ours(&twin.shim, "wt", "GIT_DIR set");
    let event = &twin.shim.spool()[0];
    assert_eq!(event["why"], "redirected_environment");
    assert!(!event.to_string().contains(twin.shim.root.to_str().unwrap()));
    assert!(!event
        .to_string()
        .contains(Path::new(SHIM).parent().unwrap().to_str().unwrap()));
}

#[test]
fn indexed_config_absent_or_zero_still_allows_cloning() {
    let zero = OsString::from("0");
    for env in [vec![], vec![("GIT_CONFIG_COUNT", &zero)]] {
        let twin = Twin::new();
        twin.enable();
        let (shim, plain) = twin.run_both("repo", &["worktree", "add", "-d", "../wt"], &env);
        assert_eq!(shim, plain);
        assert_managed(&twin.shim, "wt", "no settings");
    }
}

fn check_forwarded_config<'a>(
    side: &Side,
    vars: &'a [(String, OsString)],
) -> Vec<(&'a str, &'a OsString)> {
    let wrapper = wrapper_git(side, None, "");
    let mut script = String::from("#!/bin/sh\nset -u\n");
    for (name, value) in vars {
        script.push_str(&format!(
            "[ \"${name}\" = '{}' ] || exit 90\n",
            value.to_str().unwrap()
        ));
    }
    script.push_str(&format!("exec {} \"$@\"\n", common::sh_word(direct_git())));
    fs::write(wrapper, script).unwrap();
    vars.iter().map(|(k, v)| (k.as_str(), v)).collect()
}

#[test]
fn indexed_config_reaches_every_git_child_even_with_dash_c() {
    let twin = Twin::new();
    twin.enable();
    let mut vars = vec![("GIT_CONFIG_COUNT".to_string(), OsString::from("10"))];
    for i in 0..10 {
        let key = if i % 2 == 0 {
            format!("credential.https://site{i}.example.invalid.helper")
        } else {
            format!("http.https://site{i}.example.invalid/path/.extraHeader")
        };
        vars.push((format!("GIT_CONFIG_KEY_{i}"), key.into()));
        vars.push((
            format!("GIT_CONFIG_VALUE_{i}"),
            format!("opaque = {i}").into(),
        ));
    }
    let env = check_forwarded_config(&twin.shim, &vars);
    let (shim, plain) = twin.run_both(
        "repo",
        &["-c", "core.abbrev=10", "worktree", "add", "-d", "../wt"],
        &env,
    );
    assert_eq!(shim, plain);
    twin.assert_same_state("wt", "indexed config");
    assert_managed(&twin.shim, "wt", "indexed config");
    assert!(!format!("{:?}", twin.shim.spool()).contains("opaque"));
}

fn codex_desktop_config() -> Vec<(String, OsString)> {
    // Desktop appends two groups to the inherited count. All data here is synthetic.
    let mut pairs = Vec::new();
    for host in ["chatgpt.com", "chatgpt-staging.com"] {
        let scope = format!("https://{host}/backend-api/codex/sites/git/");
        pairs.extend([
            (format!("credential.{scope}.helper"), ""),
            (format!("credential.{scope}.helper"), "fake-sentinel"),
            (format!("credential.{scope}.useHttpPath"), "true"),
            (format!("http.{scope}.proactiveAuth"), "basic"),
            (format!("http.{scope}.followRedirects"), "false"),
        ]);
    }
    let mut vars = vec![("GIT_CONFIG_COUNT".to_string(), OsString::from("10"))];
    for (i, (name, value)) in pairs.into_iter().enumerate() {
        vars.push((format!("GIT_CONFIG_KEY_{i}"), name.into()));
        vars.push((format!("GIT_CONFIG_VALUE_{i}"), value.into()));
    }
    vars
}

#[test]
fn indexed_config_codex_desktop_replay() {
    let twin = Twin::new();
    twin.enable();
    let vars = codex_desktop_config();
    let env = check_forwarded_config(&twin.shim, &vars);
    let (shim, plain) = twin.run_both("repo", &["worktree", "add", "--detach", "../wt"], &env);
    assert_eq!(shim, plain);
    twin.assert_same_state("wt", "Codex Desktop");
    assert_managed(&twin.shim, "wt", "Codex Desktop");
    assert!(!format!("{:?}", twin.shim.spool()).contains("fake-sentinel"));
}

#[test]
fn indexed_config_declines_match_git_and_record_safe_details() {
    let malformed = "malformed_injected_config";
    let denied = "injected_config_not_allowed";
    let key = ("GIT_CONFIG_KEY_0", "credential.https://site.invalid.helper");
    let value = ("GIT_CONFIG_VALUE_0", "private-sentinel");
    let count = ("GIT_CONFIG_COUNT", "1");
    let mut cases = vec![
        (malformed, vec![("GIT_CONFIG_COUNT", "bad")]),
        (
            malformed,
            vec![("GIT_CONFIG_COUNT", "999999999999999999999")],
        ),
        (malformed, vec![count, key]),
        (malformed, vec![count, value]),
        (
            malformed,
            vec![
                count,
                ("GIT_CONFIG_KEY_1", key.1),
                ("GIT_CONFIG_VALUE_1", value.1),
            ],
        ),
        (
            denied,
            vec![
                ("GIT_CONFIG_COUNT", "2"),
                key,
                value,
                ("GIT_CONFIG_KEY_1", "core.hooksPath"),
                ("GIT_CONFIG_VALUE_1", value.1),
            ],
        ),
        (
            "redirected_environment",
            vec![("GIT_CONFIG_PARAMETERS", "'test.name'='private-sentinel'")],
        ),
        ("redirected_environment", vec![("GIT_CONFIG", "/dev/null")]),
    ];
    for name in [
        "test.unknown",
        "x.0",
        "credential.helper",
        "http.extraHeader",
        "include.path",
        "core.hooksPath",
        "http.https://site.invalid.hooksPath",
        "http.https://private-sentinel@site.invalid/path.hooksPath",
    ] {
        cases.push((denied, vec![count, ("GIT_CONFIG_KEY_0", name), value]));
    }
    for (why, mut vars) in cases {
        let twin = Twin::new();
        twin.enable();
        vars.push(("TADPOLE_GIT_SHIM_EXPLAIN", "1"));
        let vars: Vec<_> = vars
            .into_iter()
            .map(|(k, v)| (k, OsString::from(v)))
            .collect();
        let env: Vec<_> = vars.iter().map(|(k, v)| (*k, v)).collect();
        let (shim, plain) =
            twin.run_both("", &["-C", "repo", "worktree", "add", "-d", "../wt"], &env);
        let (rest, lines) = without_explain(&shim);
        assert_eq!(rest, plain);
        assert_not_ours(&twin.shim, "wt", why);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains(why), "{lines:?}");
        let events = twin.shim.spool();
        assert_eq!(events.len(), 1, "{why}");
        assert_eq!(events[0]["kind"], "declined");
        assert_eq!(events[0]["why"], why);
        if why == denied {
            assert_eq!(
                events[0]["path"],
                twin.shim.root.join("wt").to_str().unwrap()
            );
            let name = vars
                .iter()
                .rev()
                .find(|(k, _)| k.starts_with("GIT_CONFIG_KEY_"))
                .unwrap()
                .1
                .to_str()
                .unwrap();
            match name {
                "x.0" => assert!(events[0].get("key").is_none()),
                scoped if scoped.starts_with("http.https://") => {
                    assert_eq!(events[0]["key"], "http.<scope>.hooksPath");
                }
                _ => assert_eq!(events[0]["key"], name),
            }
        } else {
            assert!(events[0].get("path").is_none());
            assert!(events[0].get("key").is_none());
        }
        assert!(events[0].get("repo").is_none());
        assert!(events[0].get("launcher").is_none());
        for secret in ["private-sentinel", "site.invalid", "../wt"] {
            assert!(!events[0].to_string().contains(secret));
            assert!(!lines[0].contains(secret));
        }
    }
}

#[test]
fn a_message_locale_that_may_not_be_english_passes_through_even_when_enabled() {
    // The shim words Git's lines in English only; a translated Git words them
    // itself (audit C F12, tenet 1).
    for (var, value) in [
        ("LC_ALL", "de_DE.UTF-8"),
        ("LANG", "fr_FR.UTF-8"),
        ("LANGUAGE", "de"),
    ] {
        let twin = Twin::new();
        twin.enable();
        let v = OsString::from(value);
        let mut env = vec![(var, &v)];
        // LANG and LANGUAGE only count once the C locale the harness sets is gone.
        let empty = OsString::new();
        let en = OsString::from("en_US.UTF-8");
        if var != "LC_ALL" {
            env.push(("LC_ALL", &empty));
        }
        if var == "LANGUAGE" {
            env.push(("LANG", &en));
        }
        let explain = OsString::from("1");
        let args = ["worktree", "add", "--detach", "{root}/wt", "{head}"];
        let (shim, plain) = twin.run_both("repo", &args, &env);
        assert_eq!(shim, plain, "{var}={value}");
        assert_not_ours(&twin.shim, "wt", &format!("{var}={value}"));
        let mut with_explain = env.clone();
        with_explain.push(("TADPOLE_GIT_SHIM_EXPLAIN", &explain));
        let again = twin.shim.run(
            SHIM,
            &twin.shim.repo(),
            &[
                "worktree",
                "add",
                "--detach",
                twin.shim.root.join("wt2").to_str().unwrap(),
                &twin.shim.head,
            ],
            &with_explain,
        );
        assert!(
            again.stderr.contains("message locale"),
            "{var}={value}: {}",
            again.stderr
        );
        assert_not_ours(&twin.shim, "wt2", &format!("{var}={value}"));
    }
}

// ---------------------------------------------------------------------------
// Recursion guard
// ---------------------------------------------------------------------------

#[test]
fn git_children_of_the_in_process_creation_carry_the_recursion_marker() {
    // A hook that calls `git` through PATH, where the shim comes first, must
    // see the marker and reach real Git without creating anything itself.
    let twin = Twin::new();
    twin.enable();
    let bin = twin.shim.root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::copy(SHIM, bin.join("git")).unwrap();
    fs::copy(twin.shim.root.join("shim.conf"), bin.join("git-shim.conf")).unwrap();
    let hooks = twin.shim.common().join("hooks");
    fs::create_dir_all(&hooks).unwrap();
    let log = twin.shim.root.join("hook.log");
    let hook = hooks.join("reference-transaction");
    fs::write(
        &hook,
        format!(
            "#!/bin/sh\necho \"marker=${{TADPOLE_GIT_SHIM_ACTIVE:-unset}} $1\" >> '{}'\n\
             git worktree add --detach '{}/from-hook' HEAD >/dev/null 2>&1\nexit 0\n",
            log.display(),
            twin.shim.root.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let path = OsString::from(format!("{}:/usr/bin:/bin", bin.display()));
    let out = twin.shim.run(
        bin.join("git").to_str().unwrap(),
        &twin.shim.repo(),
        &[
            "worktree",
            "add",
            "-b",
            "feat",
            &format!("{}/wt", twin.shim.root.display()),
            &twin.shim.head,
        ],
        &[("PATH", &path)],
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    let seen = fs::read_to_string(&log).unwrap_or_default();
    assert!(!seen.is_empty(), "the hook must have run");
    assert!(
        !seen.contains("marker=unset"),
        "a Git child of the handler must carry the recursion marker:\n{seen}"
    );
    // Whatever the nested `git worktree add` did, it reached real Git and not
    // the clone path: the journal holds exactly one operation, ours.
    let ops: std::collections::BTreeSet<String> = twin
        .shim
        .journal_text()
        .lines()
        .filter_map(|l| l.split('\t').next().map(str::to_owned))
        .collect();
    assert_eq!(
        ops.len(),
        1,
        "a nested shim must not run the clone path: {ops:?}"
    );
}

// ---------------------------------------------------------------------------
// S1 and S2 through the shim with the clone path active
// ---------------------------------------------------------------------------

/// A runner backend whose `create_view` is the shim binary itself, with the
/// enabled marker written first. Every other call is plain Git's.
struct ShimCreates {
    home: TempDir,
}

impl ShimCreates {
    fn new() -> Self {
        let home = tempfile::Builder::new().prefix("shim-s").tempdir().unwrap();
        fs::write(
            home.path().join("shim.conf"),
            format!("real_git = {REAL_GIT}\n"),
        )
        .unwrap();
        Self { home }
    }

    fn config(&self) -> PathBuf {
        self.home.path().join("shim.conf")
    }
}

impl StorageBackend for ShimCreates {
    fn id(&self) -> tadpole_core::types::BackendId {
        tadpole_core::types::BackendId::new("shim-clone")
    }
    fn probe(&self, volume: &Path) -> Result<Capability, BackendError> {
        PlainGit.probe(volume)
    }
    fn create_view(&self, req: &CreateRequest) -> Result<CreateOutcome, BackendError> {
        let repo = Path::new(req.repo.as_str());
        let marker_dir = repo.join(".git/tadpole");
        fs::create_dir_all(&marker_dir).map_err(|e| BackendError::Internal(e.to_string()))?;
        fs::write(marker_dir.join("enabled"), "enabled\n")
            .map_err(|e| BackendError::Internal(e.to_string()))?;
        let mut args: Vec<String> = vec!["worktree".into(), "add".into()];
        match &req.target {
            Target::Detached(c) => {
                args.extend(["--detach".into(), req.worktree_path.display().to_string()]);
                args.push(c.to_string());
            }
            Target::NewBranch { name, at } => {
                args.extend([
                    "-b".into(),
                    name.clone(),
                    req.worktree_path.display().to_string(),
                ]);
                args.push(at.to_string());
            }
        }
        let out = base_command(SHIM, repo, self.home.path())
            .args(&args)
            .env("TADPOLE_GIT_SHIM_CONFIG", self.config())
            .output()
            .map_err(|e| BackendError::Internal(e.to_string()))?;
        match out.status.code() {
            Some(0) => Ok(CreateOutcome::Created(ViewHandle {
                backend: self.id(),
                repo: req.repo.clone(),
                path: req.worktree_path.clone(),
            })),
            _ => Err(BackendError::Internal(
                String::from_utf8_lossy(&out.stderr).into_owned(),
            )),
        }
    }
    fn inspect(&self, view: &ViewHandle) -> Result<ViewReport, BackendError> {
        PlainGit.inspect(view)
    }
    fn reshare_candidates(
        &self,
        view: &ViewHandle,
    ) -> Result<Vec<tadpole_core::types::Candidate>, BackendError> {
        PlainGit.reshare_candidates(view)
    }
    fn reshare(
        &self,
        c: &tadpole_core::types::Candidate,
        e: &Expectation,
    ) -> Result<ReshareOutcome, BackendError> {
        PlainGit.reshare(c, e)
    }
    fn estimate_reclaim(&self, view: &ViewHandle) -> Result<ReclaimEstimate, BackendError> {
        PlainGit.estimate_reclaim(view)
    }
    fn release(&self, view: &ViewHandle) -> Result<ReleaseReport, BackendError> {
        PlainGit.release(view)
    }
    fn recover(&self, journal: &dyn JournalReader) -> Result<RecoveryReport, BackendError> {
        PlainGit.recover(journal)
    }
}

fn through_the_shim(trace: &Trace) {
    let creator = ShimCreates::new();
    let options = RunOptions {
        subject_git: Some(
            GitProgram::new(SHIM).with_env("TADPOLE_GIT_SHIM_CONFIG", creator.config()),
        ),
    };
    let report = run_trace_with(&creator, trace, &options);
    assert!(report.passed(), "{report}");
    assert_eq!(report.steps.len(), report.total_steps);
}

#[test]
fn s1_through_the_shim_with_the_clone_path_active_equals_the_oracle() {
    through_the_shim(&Trace::s01());
}

#[test]
fn s2_through_the_shim_with_the_clone_path_active_equals_the_oracle() {
    through_the_shim(&Trace::s02());
}

#[test]
fn the_runner_s1_worktree_is_really_created_by_clones() {
    // Guard against a vacuous pass: with the marker on, the runner's creation
    // must go through the clone backend. Re-create the runner's call by hand.
    let creator = ShimCreates::new();
    let twin = Twin::new();
    let req = CreateRequest {
        repo: RepoId::new(twin.shim.repo().to_string_lossy()),
        worktree_path: twin.shim.root.join("wt"),
        target: Target::NewBranch {
            name: "feat".into(),
            at: CommitId::new(&twin.shim.head),
        },
    };
    backend_contract::expect_created(creator.create_view(&req).unwrap(), "runner creation");
    assert_managed(&twin.shim, "wt", "runner creation");
}

// ---------------------------------------------------------------------------
// Failure after the work began, and kills at every Git call
// ---------------------------------------------------------------------------

#[test]
fn a_git_path_with_a_space_or_quote_stays_one_shell_word() {
    let tmp = TempDir::new().unwrap();
    let git = tmp.path().join("Xcode Beta's.app/git");
    fs::create_dir_all(git.parent().unwrap()).unwrap();
    fs::write(&git, "#!/bin/sh\necho ran \"$@\"\n").unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    let script = format!("exec {} \"$@\"", common::sh_word(git.to_str().unwrap()));
    let out = Command::new("/bin/sh")
        .args(["-c", &script, "sh", "ok"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "ran ok\n");
}

/// A pinned Git that counts its calls and can stall or fail one of them.
fn wrapper_git(side: &Side, stall: Option<(u32, libc::c_int)>, fail_on: &str) -> PathBuf {
    let (stall_at, signal) = stall.unwrap_or_default();
    // A helper inherits the pipes and ignores TERM even when the leader exits.
    // Set its disposition before forking so the stall marker cannot race it.
    // SIGKILL of the shim is uncatchable, so keep that crash fixture child-only.
    let helper = if signal == libc::SIGTERM {
        r#"trap '' TERM
    /bin/sleep 300 &
    echo "$n $! helper" >> "$d/calls"
    trap - TERM"#
    } else {
        ""
    };
    let d = side.root.join("w");
    fs::create_dir_all(&d).unwrap();
    let script = format!(
        r#"#!/bin/sh
d='{d}'
n=$(( $(cat "$d/count" 2>/dev/null || echo 0) + 1 ))
echo $n > "$d/count"
echo "$n $$ $*" >> "$d/calls"
if [ "$n" = "{stall_at}" ]; then
    {helper}
    echo $$ > "$d/stalled.tmp" && mv "$d/stalled.tmp" "$d/stalled"
    exec /bin/sleep 300
fi
case "$*" in
  *"{fail_on}"*) [ -n "{fail_on}" ] && {{ echo "fatal: injected failure" >&2; exit 1; }} ;;
esac
exec {git} "$@"
"#,
        d = d.display(),
        git = common::sh_word(direct_git())
    );
    let path = d.join("git.sh");
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(
        side.root.join("shim.conf"),
        format!("real_git = {}\n", path.display()),
    )
    .unwrap();
    path
}

fn calls(side: &Side) -> Vec<(i32, String)> {
    fs::read_to_string(side.root.join("w/calls"))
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

fn wait_for(what: &str, limit: Duration, done: impl FnMut() -> bool) {
    common::wait_for(what, limit, Duration::from_millis(20), done);
}

fn wait_exit_within(child: &mut std::process::Child, limit: Duration) -> Option<ExitStatus> {
    let start = Instant::now();
    loop {
        if let Some(st) = child.try_wait().unwrap() {
            return Some(st);
        }
        if start.elapsed() >= limit {
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn wait_exit(child: &mut std::process::Child, limit: Duration, label: &str) -> ExitStatus {
    let start = Instant::now();
    loop {
        if let Some(st) = child.try_wait().unwrap() {
            return st;
        }
        assert!(start.elapsed() < limit, "{label}: shim did not exit");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn indexed_config_is_not_logged_when_listing_stale_registrations_fails() {
    let twin = Twin::new();
    twin.enable();
    // A stale registration is visible to the shim's separate leftovers check.
    twin.shim.git(&["worktree", "add", "-d", "../wt"]);
    fs::rename(twin.shim.root.join("wt"), twin.shim.root.join("moved")).unwrap();
    assert_private_failure(&twin, "worktree list --porcelain -z");
}

#[test]
fn indexed_config_is_not_logged_on_backend_failure() {
    let twin = Twin::new();
    twin.enable();
    let out = assert_private_failure(&twin, "checkout-index");
    assert!(out.stderr.contains("git checkout-index exited 1"));
}

fn assert_private_failure(twin: &Twin, fail_on: &str) -> Out {
    let wrapper = wrapper_git(&twin.shim, None, fail_on);
    let script = fs::read_to_string(&wrapper)
        .unwrap()
        .replace("injected failure", "$GIT_CONFIG_VALUE_0");
    fs::write(wrapper, script).unwrap();
    let out = twin.shim.run(
        SHIM,
        &twin.shim.repo(),
        &["worktree", "add", "-d", "../wt"],
        &[
            ("GIT_CONFIG_COUNT", &"1".into()),
            (
                "GIT_CONFIG_KEY_0",
                &"http.https://site.invalid.extraHeader".into(),
            ),
            ("GIT_CONFIG_VALUE_0", &"private-sentinel".into()),
            ("TADPOLE_GIT_SHIM_EXPLAIN", &"1".into()),
        ],
    );
    assert_eq!(out.code, Some(128));
    assert_eq!(twin.shim.spool()[0]["kind"], "failed");
    assert!(!out.stderr.contains("private-sentinel"));
    assert!(!format!("{:?}", twin.shim.spool()).contains("private-sentinel"));
    out
}

#[test]
fn a_failure_after_the_work_began_is_reported_and_never_rerun_by_plain_git() {
    let twin = Twin::new();
    twin.enable();
    wrapper_git(&twin.shim, None, "checkout-index");
    let wt = twin.shim.root.join("wt");
    let out = twin.shim.run(
        SHIM,
        &twin.shim.repo(),
        &[
            "worktree",
            "add",
            "-b",
            "feat",
            wt.to_str().unwrap(),
            &twin.shim.head,
        ],
        &[],
    );
    assert_eq!(out.code, Some(128), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(out.stderr.starts_with("fatal: "), "{out:?}");
    assert!(out.stderr.contains("Tadpole"), "{out:?}");
    // The message says what failed: the Git command, its status and its words.
    assert!(
        out.stderr
            .contains("git checkout-index exited 1: fatal: injected failure"),
        "the cause must be in the message: {out:?}"
    );
    assert!(out.stderr.contains("tadpole doctor"), "{out:?}");
    assert!(
        !out.stderr.contains("first commit subject") && !out.stderr.contains("a.txt"),
        "no file names or contents in the message: {out:?}"
    );
    // The spool's `failed` event carries the same cause.
    let failed: Vec<_> = twin
        .shim
        .spool()
        .into_iter()
        .filter(|e| e["kind"] == "failed")
        .collect();
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert!(
        str_of(&failed[0], "cause")
            .contains("git checkout-index exited 1: fatal: injected failure"),
        "{failed:?}"
    );
    // The unfinished worktree is kept, journaled and visibly pending; real Git
    // did not run a second time over it.
    assert!(wt.exists());
    assert_eq!(
        twin.shim.coverage(&wt).unwrap(),
        Coverage::Pending {
            reason: tadpole_core::types::PendingReason::OperationInProgress
        }
    );
    assert!(twin.shim.journal_text().contains("\tfill\tintent"));
    assert!(!twin.shim.journal_text().contains("\tfinish\tdone"));
    let adds = calls(&twin.shim)
        .iter()
        .filter(|(_, a)| a.contains("worktree add"))
        .count();
    assert_eq!(
        adds, 1,
        "plain `worktree add` must have run once, to register"
    );
}

/// Check the synthetic Desktop pair on each shim-spawned Git. Reads use
/// literal -c options and backend children use Git's command environment.
/// Never record the environment, arguments, or configuration values.
fn check_desktop_children(side: &Side) {
    let wrapper = side.root.join("check-git");
    fs::write(
        &wrapper,
        format!(
            r#"#!/bin/sh
check_flags() {{
    [ "$1" = --no-optional-locks ] && shift
    hooks=no
    monitor=no
    while [ "$1" = -c ]; do
        case "$2" in
            core.hooksPath=/dev/null) hooks=yes ;;
            core.fsmonitor=false) monitor=yes ;;
        esac
        shift 2
    done
    [ "$hooks" = yes ] || [ "$({git} config --get core.hooksPath)" = /dev/null ] || return 1
    [ "$monitor" = yes ] || [ "$({git} config --get core.fsmonitor)" = false ] || return 1
    echo "$1" >> '{root}/checked'
}}
check_flags "$@" || echo missed >> '{root}/missing-flags'
exec {git} "$@"
"#,
            root = side.root.display(),
            git = common::sh_word(direct_git())
        ),
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(
        side.root.join("shim.conf"),
        format!("real_git = {}\n", wrapper.display()),
    )
    .unwrap();
}

fn interrupt_before_index(side: &Side) {
    // The first operation registers its worktree but cannot build the index.
    side.git(&["config", "extensions.worktreeConfig", "true"]);
    wrapper_git(side, None, "read-tree");
    let first = side.run(
        SHIM,
        &side.repo(),
        &["worktree", "add", "-d", "../first", "HEAD"],
        &[],
    );
    assert_eq!(first.code, Some(128), "{first:?}");
    assert_eq!(side.op_records().len(), 1);

    check_desktop_children(side);
}

#[test]
fn disabled_hooks_stay_disabled_by_delegating_before_unsafe_recovery() {
    let twin = Twin::new();
    twin.enable();
    let side = &twin.shim;
    interrupt_before_index(side);
    let before = side.journal_text();
    let admin = fs::read_dir(side.common().join("worktrees"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::write(
        admin.join("config.worktree"),
        format!(
            "[hook \"marker\"]\n event = post-index-change\n command = echo ran >> '{}/ran'\n",
            side.root.display()
        ),
    )
    .unwrap();
    let out = side.run(
        SHIM,
        &side.repo(),
        &[
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "worktree",
            "add",
            "-d",
            "../second",
            "HEAD",
        ],
        &[],
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(side.spool().last().unwrap()["reason"], "hooks_unresolved");
    assert_eq!(side.op_records().len(), 1);
    assert!(!admin.join("index").exists());
    assert!(!side.root.join("ran").exists());
    assert_eq!(side.journal_text(), before);
    let second = side.root.join("second");
    assert!(second.join(".git").is_file());
    assert_ne!(side.coverage(&second).ok(), Some(Coverage::Managed));
}

#[test]
fn disabled_hooks_stay_disabled_when_recovery_builds_an_index() {
    let twin = Twin::new();
    twin.enable();
    let side = &twin.shim;
    interrupt_before_index(side);
    let marker = side.root.join("ran");
    put_hook(
        side,
        ".git/hooks",
        "post-index-change",
        &format!("#!/bin/sh\necho ran >> '{}'\n", marker.display()),
    );
    // Git invokes this executable directly, independently of core.hooksPath.
    let monitor = side.root.join("fsmonitor-ran");
    put_hook(
        side,
        ".git/hooks",
        "fsmonitor",
        &format!("#!/bin/sh\necho ran >> '{}'\n", monitor.display()),
    );
    side.git(&[
        "config",
        "core.fsmonitor",
        side.common().join("hooks/fsmonitor").to_str().unwrap(),
    ]);
    let second = side.run(
        SHIM,
        &side.repo(),
        &[
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "worktree",
            "add",
            "-d",
            "../second",
            "HEAD",
        ],
        &[],
    );
    assert_eq!(second.code, Some(0), "{second:?}");
    assert!(!marker.exists(), "recovery ran the disabled hook");
    assert!(!monitor.exists(), "recovery ran the disabled FSMonitor");
    assert!(!side.root.join("missing-flags").exists());
    let calls = fs::read_to_string(side.root.join("checked")).unwrap();
    assert!(calls.lines().filter(|cmd| *cmd == "read-tree").count() >= 2);
    assert!(side.op_records().is_empty());
    for name in ["first", "second"] {
        assert_eq!(
            side.coverage(&side.root.join(name)).unwrap(),
            Coverage::Managed
        );
    }
}

/// The next creation in the repository settles what the failed one left: the
/// unfinished worktree is completed (managed, clean), its record is gone and
/// the new creation proceeds. Nobody runs a command.
#[test]
fn the_next_creation_settles_an_unfinished_one_in_the_same_repository() {
    let twin = Twin::new();
    twin.enable();
    wrapper_git(&twin.shim, None, "checkout-index");
    let first = twin.shim.root.join("first");
    let out = twin.shim.run(
        SHIM,
        &twin.shim.repo(),
        &[
            "worktree",
            "add",
            "-b",
            "one",
            first.to_str().unwrap(),
            &twin.shim.head,
        ],
        &[],
    );
    assert_eq!(out.code, Some(128), "{out:?}");
    assert_eq!(twin.shim.op_records().len(), 1);
    // The cause is kept for `doctor`.
    let causes: Vec<_> = fs::read_dir(twin.shim.common().join("tadpole/failures"))
        .unwrap()
        .collect();
    assert_eq!(causes.len(), 1);

    // Git works again.
    fs::write(
        twin.shim.root.join("shim.conf"),
        format!("real_git = {REAL_GIT}\n"),
    )
    .unwrap();
    let second = twin.shim.root.join("second");
    let out = twin.shim.run(
        SHIM,
        &twin.shim.repo(),
        &[
            "worktree",
            "add",
            "-b",
            "two",
            second.to_str().unwrap(),
            &twin.shim.head,
        ],
        &[],
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(
        twin.shim.op_records().is_empty(),
        "nothing is left to settle"
    );
    assert!(
        !twin
            .shim
            .common()
            .join("tadpole/failures")
            .read_dir()
            .unwrap()
            .any(|_| true),
        "the cause went with the operation"
    );
    for wt in [&first, &second] {
        assert_eq!(
            twin.shim.coverage(wt).unwrap(),
            Coverage::Managed,
            "{}",
            wt.display()
        );
        assert_eq!(twin.shim.git_in(wt, &["status", "--porcelain"]).stdout, "");
    }
    let listed = twin
        .shim
        .git_in(&twin.shim.repo(), &["worktree", "list"])
        .stdout;
    assert_eq!(listed.lines().count(), 3, "{listed}");
}

fn run_killed_at(n: u32, signal: libc::c_int) {
    let twin = Twin::new();
    twin.enable();
    let side = &twin.shim;
    wrapper_git(side, Some((n, signal)), "");
    let wt = side.root.join("wt");
    let mut child = test_child::TestChild::spawn(
        Command::new(SHIM)
            .current_dir(side.repo())
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", side.home())
            .env("TADPOLE_GIT_SHIM_CONFIG", side.root.join("shim.conf"))
            .args(["worktree", "add", "-b", "feat"])
            .arg(&wt)
            .arg(&side.head)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );
    wait_for(
        &format!("git call {n} to stall"),
        Duration::from_secs(60),
        || side.root.join("w/stalled").exists(),
    );
    let stalled: i32 = fs::read_to_string(side.root.join("w/stalled"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let log = calls(side);
    if signal == libc::SIGTERM {
        assert!(
            log.iter()
                .any(|(pid, args)| args == "helper" && alive(*pid)),
            "call {n}: expected a live helper before cancellation"
        );
    }
    // SAFETY: signalling our own child.
    unsafe { libc::kill(i32::try_from(child.id()).unwrap(), signal) };
    let label = format!("call {n} signal {signal}");
    let st = wait_exit_within(&mut child, Duration::from_secs(4)).unwrap_or_else(|| {
        let survivors: Vec<_> = log
            .iter()
            .filter(|(pid, args)| (*pid == stalled || args == "helper") && alive(*pid))
            .collect();
        for (pid, _) in &survivors {
            // SAFETY: only the test's stalled stand-in and its helper.
            unsafe { libc::kill(*pid, libc::SIGKILL) };
        }
        panic!("{label}: shim did not exit, survivors: {survivors:?}");
    });
    assert_eq!(st.signal(), Some(signal), "{label}: {st:?}");
    if signal == libc::SIGKILL {
        // A SIGKILL cannot be handled: the stalled child is orphaned, so the
        // test ends it, as the operating system's crash would.
        // SAFETY: ending the test's own stalled stand-in.
        unsafe { libc::kill(stalled, libc::SIGKILL) };
    }
    for (pid, args) in calls(side) {
        wait_for(
            &format!("call {n}: git child {pid} ({args}) to be gone"),
            Duration::from_secs(10),
            || !alive(pid),
        );
    }
    // The unstalled Git settles it. Recovery twice: the second changes nothing.
    let git = Git::new().scrubbed(side.home());
    let backend = CloneBackend::new(std::sync::Arc::new(PathRepoResolver::with_git(git.clone())))
        .with_git(git.clone());
    let repo = RepoId::new(side.repo().to_string_lossy());
    let first = backend.recover_repo(&repo).unwrap();
    let second = backend.recover_repo(&repo).unwrap();
    let label = format!("call {n} signal {signal}");
    let registered = git
        .worktree_list(&side.repo())
        .unwrap()
        .iter()
        .any(|w| w.path == wt);
    let view = ViewHandle {
        backend: backend.id(),
        repo: repo.clone(),
        path: wt.clone(),
    };
    if registered {
        // Recovery either finished it (managed, complete) or left it visibly
        // pending with a record; it never looks finished while it is not.
        match backend.inspect(&view).unwrap().coverage {
            Coverage::Managed => {
                assert!(side.journal_text().contains("\tfinish\tdone"), "{label}");
                assert_eq!(
                    side.git_in(&wt, &["status", "--porcelain"]).stdout,
                    "",
                    "{label}: a finished worktree must be clean"
                );
            }
            Coverage::Pending { .. } => {
                assert!(
                    !side.op_records().is_empty(),
                    "{label}: pending needs its record"
                );
            }
            other => panic!("{label}: unexpected coverage {other:?}"),
        }
    } else {
        assert!(
            !wt.exists(),
            "{label}: an unregistered path must not remain"
        );
        assert!(
            side.op_records().is_empty(),
            "{label}: stale operation record"
        );
    }
    let _ = (&first, &second);
    // Whatever the state, a second recovery changed nothing observable.
    let after = side.snapshot(&wt);
    let _ = backend.recover_repo(&repo).unwrap();
    assert_eq!(
        after,
        side.snapshot(&wt),
        "{label}: recovery must be idempotent"
    );
    // Journal entries only name steps and ids.
    for e in JournalReader::entries(&backend.journal(&repo).unwrap()).unwrap() {
        assert!(matches!(
            e.state,
            JournalState::Intent | JournalState::Done | JournalState::Undone
        ));
    }
}

fn git_call_count() -> u32 {
    let twin = Twin::new();
    twin.enable();
    wrapper_git(&twin.shim, None, "");
    let wt = twin.shim.root.join("wt");
    let out = twin.shim.run(
        SHIM,
        &twin.shim.repo(),
        &[
            "worktree",
            "add",
            "-b",
            "feat",
            wt.to_str().unwrap(),
            &twin.shim.head,
        ],
        &[],
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    let n = calls(&twin.shim).len();
    assert!(
        n >= 10,
        "expected the create path to run several Git calls, saw {n}"
    );
    eprintln!("GIT_CALLS_PER_CREATION={n}");
    u32::try_from(n).unwrap()
}

#[test]
fn sigterm_at_every_git_call_leaves_recoverable_state() {
    for n in 1..=git_call_count() {
        run_killed_at(n, libc::SIGTERM);
    }
}

#[test]
fn sigkill_at_every_git_call_leaves_recoverable_state() {
    for n in 1..=git_call_count() {
        run_killed_at(n, libc::SIGKILL);
    }
}

// ---------------------------------------------------------------------------
// Forms without a commit-ish (implicit HEAD) and `add <path>` (SHIM-1)
// ---------------------------------------------------------------------------

#[test]
fn forms_without_a_commit_are_created_by_clones_and_equal_plain_git() {
    // (label, cwd relative to the root, arguments, expected branch name)
    let cases: &[(&str, &str, &[&str], Option<&str>)] = &[
        (
            "-b without a commit",
            "repo",
            &["worktree", "add", "-b", "feat", "../wt"],
            Some("feat"),
        ),
        (
            "--detach without a commit",
            "repo",
            &["worktree", "add", "--detach", "../wt"],
            None,
        ),
        (
            "-d without a commit, absolute path",
            "repo",
            &["worktree", "add", "-d", "{root}/wt"],
            None,
        ),
        (
            "add <path> alone names the branch after the path",
            "repo",
            &["worktree", "add", "../wt"],
            Some("wt"),
        ),
        (
            "add <path> alone, absolute path",
            "repo",
            &["worktree", "add", "{root}/wt"],
            Some("wt"),
        ),
        (
            "-C and no commit",
            ".",
            &["-C", "repo", "worktree", "add", "-b", "feat", "../wt"],
            Some("feat"),
        ),
        (
            "options after the path",
            "repo",
            &["worktree", "add", "../wt", "-b", "feat"],
            Some("feat"),
        ),
        (
            "launcher -c overrides and no commit",
            "repo",
            &[
                "-c",
                "core.fsmonitor=false",
                "worktree",
                "add",
                "--detach",
                "../wt",
            ],
            None,
        ),
        (
            "from a subdirectory",
            "repo/sub",
            &["worktree", "add", "-b", "feat", "../../wt"],
            Some("feat"),
        ),
    ];
    for (label, cwd, args, branch) in cases {
        let twin = replay(cwd, args, &[]);
        assert_managed(&twin.shim, "wt", label);
        if let Some(b) = branch {
            let head = twin
                .shim
                .git_in(&twin.shim.root.join("wt"), &["symbolic-ref", "HEAD"]);
            assert_eq!(head.stdout.trim(), format!("refs/heads/{b}"), "{label}");
        }
    }
}

#[test]
fn a_commit_less_form_on_a_detached_head_equals_plain_git() {
    for args in [
        &["worktree", "add", "-b", "feat", "{root}/wt"][..],
        &["worktree", "add", "{root}/wt"],
        &["worktree", "add", "--detach", "{root}/wt"],
    ] {
        let twin = Twin::with(&|s| {
            s.git(&["checkout", "-q", "--detach"]);
        });
        twin.enable();
        twin.assert_parity("repo", args, &[], &format!("{args:?}"));
        assert_managed(&twin.shim, "wt", &format!("{args:?}"));
    }
}

#[test]
fn commit_less_requests_plain_git_refuses_or_decides_itself_get_plain_gits_answer() {
    type Prep = &'static dyn Fn(&Side);
    // (label, prepare both sides, arguments, is the result still ours)
    let cases: &[(&str, Prep, &[&str])] = &[
        (
            "-b, path exists",
            &|s| {
                fs::create_dir_all(s.root.join("wt")).unwrap();
                fs::write(s.root.join("wt/occupied"), "x").unwrap();
            },
            &["worktree", "add", "-b", "feat", "{root}/wt"],
        ),
        (
            "--detach, path exists",
            &|s| fs::write(s.root.join("wt"), "x").unwrap(),
            &["worktree", "add", "--detach", "{root}/wt"],
        ),
        (
            "add <path>, path exists",
            &|s| fs::create_dir_all(s.root.join("wt")).unwrap(),
            &["worktree", "add", "{root}/wt"],
        ),
        (
            "-b, branch exists",
            &|_| {},
            &["worktree", "add", "-b", "existing", "{root}/wt"],
        ),
        (
            "add <path> with an existing branch of that name: Git checks it out",
            &|_| {},
            &["worktree", "add", "{root}/existing"],
        ),
        (
            "add <path> with an invalid branch name",
            &|_| {},
            &["worktree", "add", "{root}/bad..name"],
        ),
        (
            "add <path> with a branch name that starts with a dash",
            &|_| {},
            &["worktree", "add", "{root}/-dash"],
        ),
        (
            "add <path> named like a remote-tracking branch (guessRemote)",
            &|s| {
                s.git(&["update-ref", "refs/remotes/origin/wt", "HEAD"]);
                s.git(&["config", "worktree.guessRemote", "true"]);
            },
            &["worktree", "add", "{root}/wt"],
        ),
        (
            "-b with an invalid branch name",
            &|_| {},
            &["worktree", "add", "-b", "bad..name", "{root}/wt"],
        ),
        (
            "--force, no commit",
            &|_| {},
            &["worktree", "add", "--force", "-b", "feat", "{root}/wt"],
        ),
        (
            "-B, no commit, branch checked out in the main worktree",
            &|_| {},
            &["worktree", "add", "-B", "main", "{root}/wt"],
        ),
        (
            "--no-checkout, no commit",
            &|_| {},
            &["worktree", "add", "--detach", "--no-checkout", "{root}/wt"],
        ),
        (
            "-b and --detach together",
            &|_| {},
            &["worktree", "add", "-b", "feat", "--detach", "{root}/wt"],
        ),
    ];
    for (label, prep, args) in cases {
        let twin = Twin::new();
        twin.enable();
        prep(&twin.shim);
        prep(&twin.plain);
        let (shim, plain) = twin.run_both("repo", args, &[]);
        assert_eq!(
            shim, plain,
            "{label}: output and status must equal plain Git"
        );
        twin.assert_same_state("wt", label);
        twin.assert_same_state("existing", label);
        assert_not_ours(&twin.shim, "wt", label);
        assert_not_ours(&twin.shim, "existing", label);
        assert_not_ours(&twin.shim, "-dash", label);
    }
}

#[test]
fn an_unborn_head_with_no_commit_is_plain_git() {
    let twin = Twin::with(&|s| {
        s.git(&["checkout", "-q", "--orphan", "fresh"]);
        s.git(&["rm", "-rq", "--cached", "."]);
    });
    twin.enable();
    for args in [
        &["worktree", "add", "-b", "feat", "{root}/wt"][..],
        &["worktree", "add", "--detach", "{root}/wt"],
        &["worktree", "add", "{root}/wt"],
    ] {
        let (shim, plain) = twin.run_both("repo", args, &[]);
        assert_eq!(shim, plain, "{args:?}");
        assert_not_ours(&twin.shim, "wt", &format!("{args:?}"));
    }
}

// ---------------------------------------------------------------------------
// TADPOLE_GIT_SHIM_EXPLAIN: one stderr line on request, nothing by default
// ---------------------------------------------------------------------------

/// Drops the explain line (the one starting `tadpole-shim:`) from stderr.
fn without_explain(out: &Out) -> (Out, Vec<String>) {
    let (mine, rest): (Vec<&str>, Vec<&str>) = out
        .stderr
        .lines()
        .partition(|l| l.starts_with("tadpole-shim:"));
    let mut stderr = rest.join("\n");
    if out.stderr.ends_with('\n') && !stderr.is_empty() {
        stderr.push('\n');
    }
    (
        Out {
            code: out.code,
            stdout: out.stdout.clone(),
            stderr,
        },
        mine.into_iter().map(str::to_owned).collect(),
    )
}

#[test]
fn explain_prints_one_line_and_changes_nothing_else() {
    let explain = OsString::from("1");
    // (label, prepare, enable?, arguments, words the line must hold)
    type Prep = &'static dyn Fn(&Side);
    let cases: &[(&str, Prep, bool, &[&str], &str)] = &[
        (
            "created",
            &|_| {},
            true,
            &["worktree", "add", "-b", "feat", "{root}/wt"],
            "clone backend",
        ),
        (
            "created, auto branch",
            &|_| {},
            true,
            &["worktree", "add", "{root}/wt"],
            "auto_branch",
        ),
        (
            "not enrolled",
            &|_| {},
            false,
            &["worktree", "add", "--detach", "{root}/wt"],
            "not enrolled",
        ),
        (
            "paused",
            &|s| s.write_marker(b"paused\n"),
            false,
            &["worktree", "add", "--detach", "{root}/wt"],
            "paused",
        ),
        (
            "backend delegated",
            &|s| {
                s.git(&["sparse-checkout", "init", "--cone"]);
                s.git(&["sparse-checkout", "set", "sub"]);
            },
            true,
            &["worktree", "add", "--detach", "{root}/wt"],
            "sparse_checkout",
        ),
        (
            "unreproducible flag",
            &|_| {},
            true,
            &["worktree", "add", "--force", "-b", "feat", "{root}/wt"],
            "force_flag",
        ),
        (
            "unsupported form, repository not enrolled",
            &|_| {},
            false,
            &["worktree", "add", "{root}/wt", "existing"],
            "unsupported_form",
        ),
        (
            "another subcommand",
            &|_| {},
            true,
            &["status", "--porcelain"],
            "not a worktree add",
        ),
        (
            "refused by git",
            &|_| {},
            true,
            &["worktree", "add", "-b", "feat", "{root}/wt", "no-such-rev"],
            "start point names no commit",
        ),
    ];
    for (label, prep, enable, args, words) in cases {
        // Two identical pairs: one run with explain, one without.
        let (with_pair, without_pair) = (Twin::new(), Twin::new());
        for twin in [&with_pair, &without_pair] {
            if *enable {
                twin.enable();
            }
            prep(&twin.shim);
            // A paused marker belongs to the shim side only.
            if !matches!(*label, "paused") {
                prep(&twin.plain);
            }
        }
        let (without, plain) = without_pair.run_both("repo", args, &[]);
        assert_eq!(
            without, plain,
            "{label}: default output must equal plain Git"
        );
        assert!(!without.stderr.contains("tadpole-shim:"), "{label}");
        let (with, _) = with_pair.run_both("repo", args, &[("TADPOLE_GIT_SHIM_EXPLAIN", &explain)]);
        let (rest, lines) = without_explain(&with);
        assert_eq!(
            lines.len(),
            1,
            "{label}: exactly one explain line: {with:?}"
        );
        assert!(
            lines[0].contains(words),
            "{label}: line {:?} should mention {words:?}",
            lines[0]
        );
        assert_eq!(
            rest, plain,
            "{label}: apart from the line, plain Git's output"
        );
    }
}

#[test]
fn explain_is_off_unless_the_value_is_exactly_one() {
    for val in ["0", "", "true", "yes", "2", "1 "] {
        let twin = Twin::new();
        twin.enable();
        let v = OsString::from(val);
        let (shim, plain) = twin.run_both(
            "repo",
            &["worktree", "add", "--detach", "{root}/wt"],
            &[("TADPOLE_GIT_SHIM_EXPLAIN", &v)],
        );
        assert_eq!(shim, plain, "value {val:?} must not turn explain on");
    }
}

#[test]
fn explain_output_for_a_created_worktree_is_plain_gits_plus_one_line() {
    let twin = Twin::new();
    twin.enable();
    let one = OsString::from("1");
    let (shim, plain) = twin.run_both(
        "repo",
        &["worktree", "add", "-b", "feat", "{root}/wt"],
        &[("TADPOLE_GIT_SHIM_EXPLAIN", &one)],
    );
    let (rest, lines) = without_explain(&shim);
    assert_eq!(rest, plain);
    assert_eq!(lines.len(), 1);
}

// ---------------------------------------------------------------------------
// The spool (docs/gates/evidence/shim-spool.md)
// ---------------------------------------------------------------------------

impl Side {
    fn spool_dir(&self) -> PathBuf {
        self.common().join("tadpole/spool")
    }

    fn spool(&self) -> Vec<serde_json::Value> {
        let mut lines = Vec::new();
        for name in ["events.old.jsonl", "events.jsonl"] {
            if let Ok(text) = fs::read_to_string(self.spool_dir().join(name)) {
                for l in text.lines() {
                    lines.push(
                        serde_json::from_str(l)
                            .unwrap_or_else(|e| panic!("a spool line must be JSON: {e}: {l:?}")),
                    );
                }
            }
        }
        lines
    }
}

fn str_of<'a>(v: &'a serde_json::Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_else(|| panic!("{k} in {v}"))
}

#[test]
fn a_creation_appends_one_created_line_with_the_documented_fields() {
    let twin = Twin::new();
    twin.enable();
    let label = OsString::from("claude_cli");
    let (shim, plain) = twin.run_both(
        "repo",
        &["worktree", "add", "-b", "feat", "../wt"],
        &[("TADPOLE_LAUNCHER", &label)],
    );
    assert_eq!(shim, plain, "the spool must not change Git's output");
    let events = twin.shim.spool();
    assert_eq!(events.len(), 1, "{events:?}");
    let e = &events[0];
    assert_eq!(e["v"], 1);
    assert_eq!(str_of(e, "kind"), "created");
    assert_eq!(str_of(e, "repo"), twin.shim.common().to_str().unwrap());
    assert_eq!(
        str_of(e, "path"),
        twin.shim.root.join("wt").to_str().unwrap()
    );
    assert_eq!(str_of(e, "target"), "new_branch");
    assert_eq!(str_of(e, "branch"), "feat");
    assert_eq!(str_of(e, "form"), "implicit_head");
    assert!(e["at"].as_i64().unwrap() > 1_700_000_000);
    let id = str_of(e, "id");
    assert!(id.contains('-'), "{id}");
    let l = &e["launcher"];
    assert_eq!(l["label"], "claude_cli");
    assert!(l["shim_dir"].as_str().unwrap().ends_with("/debug") || l["shim_dir"].is_string());
    assert!(l["parent_pid"].as_u64().unwrap() > 0);
    // The parent is this test binary: a final component, never a path.
    let parent = l["parent_exe"].as_str().unwrap();
    assert!(!parent.contains('/') && !parent.is_empty(), "{parent}");
    // The line holds no repository contents.
    let raw = fs::read_to_string(twin.shim.spool_dir().join("events.jsonl")).unwrap();
    assert!(
        !raw.contains("first commit subject") && !raw.contains("a.txt"),
        "{raw}"
    );
    assert!(raw.ends_with('\n') && raw.matches('\n').count() == 1);
    assert!(raw.len() <= 2048);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(
            fs::metadata(twin.shim.spool_dir()).unwrap().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(twin.shim.spool_dir().join("events.jsonl"))
                .unwrap()
                .mode()
                & 0o777,
            0o600
        );
    }
}

#[test]
fn created_lines_name_the_form_and_the_target() {
    for (args, target, branch, form) in [
        (
            &["worktree", "add", "--detach", "{root}/wt", "{head}"][..],
            "detached",
            None,
            "explicit_commit",
        ),
        (
            &["worktree", "add", "--detach", "{root}/wt"],
            "detached",
            None,
            "implicit_head",
        ),
        (
            &["worktree", "add", "{root}/wt"],
            "new_branch",
            Some("wt"),
            "auto_branch",
        ),
        (
            &["worktree", "add", "-b", "b", "{root}/wt", "HEAD"],
            "new_branch",
            Some("b"),
            "explicit_commit",
        ),
    ] {
        let twin = Twin::new();
        twin.enable();
        let (shim, plain) = twin.run_both("repo", args, &[]);
        assert_eq!(shim, plain);
        let events = twin.shim.spool();
        assert_eq!(events.len(), 1, "{args:?}: {events:?}");
        assert_eq!(str_of(&events[0], "target"), target);
        assert_eq!(str_of(&events[0], "form"), form, "{args:?}");
        assert_eq!(events[0]["branch"].as_str(), branch);
    }
}

#[test]
fn a_backend_delegation_appends_a_delegated_line_with_the_typed_reason() {
    let twin = Twin::with(&|s| {
        s.git(&["sparse-checkout", "init", "--cone"]);
        s.git(&["sparse-checkout", "set", "sub"]);
    });
    twin.enable();
    let (shim, plain) = twin.run_both("repo", &["worktree", "add", "--detach", "{root}/wt"], &[]);
    assert_eq!(shim, plain);
    let events = twin.shim.spool();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(str_of(&events[0], "kind"), "delegated");
    assert_eq!(str_of(&events[0], "reason"), "sparse_checkout");
}

#[test]
fn flags_the_backend_cannot_reproduce_append_a_delegated_line() {
    for (args, reason) in [
        (
            &[
                "worktree",
                "add",
                "--force",
                "-b",
                "feat",
                "{root}/wt",
                "{head}",
            ][..],
            "force_flag",
        ),
        (
            &["worktree", "add", "-f", "--detach", "{root}/wt", "{head}"],
            "force_flag",
        ),
        (
            // `-B` the parser does not take (with `--track` and `--no-track`
            // together) is still named as the flag Git is left with.
            &[
                "worktree",
                "add",
                "--track",
                "--no-track",
                "-B",
                "feat",
                "{root}/wt",
                "HEAD",
            ],
            "reset_branch_flag",
        ),
        (
            &["worktree", "add", "--orphan", "-b", "feat", "{root}/wt"],
            "orphan_flag",
        ),
        (
            &[
                "worktree",
                "add",
                "-d",
                "--no-checkout",
                "{root}/wt",
                "{head}",
            ],
            "no_checkout_flag",
        ),
    ] {
        let twin = Twin::new();
        twin.enable();
        let (shim, plain) = twin.run_both("repo", args, &[]);
        assert_eq!(shim, plain, "{args:?}");
        let events = twin.shim.spool();
        assert_eq!(events.len(), 1, "{args:?}: {events:?}");
        assert_eq!(str_of(&events[0], "kind"), "delegated", "{args:?}");
        assert_eq!(str_of(&events[0], "reason"), reason, "{args:?}");
    }
}

#[test]
fn a_refusal_or_a_decline_is_a_declined_line_and_never_a_delegation() {
    let twin = Twin::new();
    twin.enable();
    let (shim, plain) = twin.run_both(
        "repo",
        &["worktree", "add", "-b", "existing", "{root}/wt", "{head}"],
        &[],
    );
    assert_eq!(shim, plain);
    let events = twin.shim.spool();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(str_of(&events[0], "kind"), "declined");
    assert_eq!(str_of(&events[0], "why"), "refused_branch_in_use");
}

/// #573 H03: an enabled marker in a bare repository is declined for being bare, and the
/// result equals plain Git.
#[test]
fn a_bare_repository_with_an_enabled_marker_is_declined_as_bare() {
    let twin = Twin::with(&|s| {
        s.git(&["config", "core.bare", "true"]);
    });
    twin.enable();
    twin.assert_parity(
        "repo",
        &["worktree", "add", "--detach", "{root}/wt", "{head}"],
        &[],
        "bare",
    );
    assert_not_ours(&twin.shim, "wt", "bare");
    let events = twin.shim.spool();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(str_of(&events[0], "kind"), "declined");
    assert_eq!(str_of(&events[0], "why"), "bare_repository");
}

#[test]
fn nothing_is_written_unless_the_repository_is_enabled() {
    // Not enrolled, paused, marker not exact, and other subcommands.
    for (label, setup) in [
        ("no marker", None),
        ("paused", Some(&b"paused\n"[..])),
        ("garbage", Some(&b"on\n"[..])),
    ] {
        let twin = Twin::new();
        if let Some(m) = setup {
            twin.shim.write_marker(m);
        }
        let (shim, plain) =
            twin.run_both("repo", &["worktree", "add", "--detach", "{root}/wt"], &[]);
        assert_eq!(shim, plain, "{label}");
        assert!(!twin.shim.spool_dir().exists(), "{label}: no spool");
        if setup.is_none() {
            assert!(
                !twin.shim.common().join("tadpole").exists(),
                "{label}: no tadpole dir"
            );
        }
    }
    let twin = Twin::new();
    twin.enable();
    let (shim, plain) = twin.run_both("repo", &["status", "--porcelain"], &[]);
    assert_eq!(shim, plain);
    assert!(
        twin.shim.spool().is_empty(),
        "a non-worktree command leaves no event"
    );
}

#[test]
fn an_unwritable_spool_never_changes_git_or_fails_it() {
    type Prep = &'static dyn Fn(&Side);
    let cases: &[(&str, Prep)] = &[
        ("spool is a file", &|s| {
            fs::write(s.spool_dir(), "x").unwrap();
        }),
        ("spool is a symlink", &|s| {
            let elsewhere = s.root.join("elsewhere");
            fs::create_dir_all(&elsewhere).unwrap();
            symlink(&elsewhere, s.spool_dir()).unwrap();
        }),
        ("events.jsonl is a directory", &|s| {
            fs::create_dir_all(s.spool_dir().join("events.jsonl")).unwrap();
        }),
        ("events.jsonl is a symlink", &|s| {
            fs::create_dir_all(s.spool_dir()).unwrap();
            fs::write(s.root.join("target"), "").unwrap();
            symlink(s.root.join("target"), s.spool_dir().join("events.jsonl")).unwrap();
        }),
        ("spool directory is read only", &|s| {
            fs::create_dir_all(s.spool_dir()).unwrap();
            fs::set_permissions(s.spool_dir(), fs::Permissions::from_mode(0o500)).unwrap();
        }),
    ];
    for (label, prep) in cases {
        let twin = Twin::new();
        twin.enable();
        prep(&twin.shim);
        twin.assert_parity(
            "repo",
            &["worktree", "add", "-b", "feat", "{root}/wt"],
            &[],
            label,
        );
        assert_managed(&twin.shim, "wt", label);
        if *label == "spool is a symlink" {
            assert!(
                fs::read_dir(twin.shim.root.join("elsewhere"))
                    .unwrap()
                    .next()
                    .is_none(),
                "a symlinked spool must not be followed"
            );
        }
        if *label == "events.jsonl is a symlink" {
            assert_eq!(
                fs::read_to_string(twin.shim.root.join("target")).unwrap(),
                ""
            );
        }
        let _ = fs::set_permissions(twin.shim.spool_dir(), fs::Permissions::from_mode(0o700));
    }
}

#[test]
fn a_fifo_in_place_of_the_spool_file_does_not_block_the_shim() {
    let twin = Twin::new();
    twin.enable();
    fs::create_dir_all(twin.shim.spool_dir()).unwrap();
    let fifo = twin.shim.spool_dir().join("events.jsonl");
    let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    // SAFETY: `c` is a valid NUL-terminated path for the call.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let started = Instant::now();
    let (shim, plain) = twin.run_both("repo", &["worktree", "add", "--detach", "{root}/wt"], &[]);
    assert_eq!(shim, plain);
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "the shim must not wait on a FIFO"
    );
}

#[test]
fn the_spool_rotates_at_the_size_cap_and_keeps_two_files() {
    let twin = Twin::new();
    twin.enable();
    fs::create_dir_all(twin.shim.spool_dir()).unwrap();
    // A full file made of valid lines.
    let line = "{\"v\":1,\"id\":\"1-1\",\"at\":1,\"kind\":\"declined\",\"repo\":\"/x\",\"launcher\":{\"label\":null,\"shim_dir\":null,\"parent_pid\":1,\"parent_exe\":null},\"why\":\"filler\"}\n";
    let cap = 256 * 1024;
    let mut body = String::new();
    while body.len() < cap {
        body.push_str(line);
    }
    fs::write(twin.shim.spool_dir().join("events.jsonl"), &body).unwrap();
    let (shim, plain) = twin.run_both("repo", &["worktree", "add", "--detach", "{root}/wt"], &[]);
    assert_eq!(shim, plain);
    let old = fs::read_to_string(twin.shim.spool_dir().join("events.old.jsonl")).unwrap();
    assert_eq!(
        old, body,
        "the full file becomes events.old.jsonl untouched"
    );
    let current = fs::read_to_string(twin.shim.spool_dir().join("events.jsonl")).unwrap();
    assert_eq!(current.matches('\n').count(), 1, "{current}");
    assert!(current.contains("\"kind\":\"created\""));
    // The new line's id is not the filler's, so a reader that dedupes on id
    // across the two files keeps it.
    assert!(!old.contains(&current.lines().next().unwrap()[..40]));
    // Never beyond the cap plus one line.
    assert!(
        fs::metadata(twin.shim.spool_dir().join("events.jsonl"))
            .unwrap()
            .len()
            < cap as u64
    );
}

#[test]
fn a_launcher_label_that_is_not_plain_is_not_recorded() {
    for (val, expect_null) in [
        ("orchestrator", false),
        ("a b", true),
        ("x/y", true),
        ("", true),
        (&"l".repeat(65)[..], true),
        ("ok.name-1_2", false),
    ] {
        let twin = Twin::new();
        twin.enable();
        let v = OsString::from(val);
        let (shim, plain) = twin.run_both(
            "repo",
            &["worktree", "add", "--detach", "{root}/wt"],
            &[("TADPOLE_LAUNCHER", &v)],
        );
        assert_eq!(shim, plain);
        let events = twin.shim.spool();
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0]["launcher"]["label"].is_null(),
            expect_null,
            "{val:?}"
        );
        if !expect_null {
            assert_eq!(events[0]["launcher"]["label"], val);
        }
    }
}

#[test]
fn two_shims_at_once_append_whole_lines() {
    let twin = Twin::new();
    twin.enable();
    let repo = twin.shim.repo();
    let home = twin.shim.home();
    let conf = twin.shim.root.join("shim.conf");
    let handles: Vec<_> = (0..6)
        .map(|i| {
            let repo = repo.clone();
            let home = home.clone();
            let conf = conf.clone();
            let wt = twin.shim.root.join(format!("wt{i}"));
            std::thread::spawn(move || {
                let out = base_command(SHIM, &repo, &home)
                    .args(["worktree", "add", "--detach"])
                    .arg(&wt)
                    .env("TADPOLE_GIT_SHIM_CONFIG", conf)
                    .output()
                    .unwrap();
                out.status.code()
            })
        })
        .collect();
    let codes: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let events = twin.shim.spool();
    // Whatever Git did with concurrent creations (it may refuse some), every
    // line in the spool is whole JSON and each success has a created line.
    let created = events.iter().filter(|e| e["kind"] == "created").count();
    let ok = codes.iter().filter(|c| **c == Some(0)).count();
    assert_eq!(
        created, ok,
        "every success has exactly one created line: {codes:?}"
    );
}

#[test]
fn an_implicit_head_that_sets_up_tracking_equals_plain_git() {
    // `branch.autoSetupMerge` makes Git track the branch HEAD names, also when
    // the start point is implicit: the shim must hand those to Git.
    for setting in ["always", "inherit", "true", "simple"] {
        let cfg = format!("branch.autoSetupMerge={setting}");
        for args in [
            vec![
                "-c",
                cfg.as_str(),
                "worktree",
                "add",
                "-b",
                "feat",
                "{root}/wt",
            ],
            vec!["-c", cfg.as_str(), "worktree", "add", "{root}/wt"],
        ] {
            let twin = Twin::new();
            twin.enable();
            twin.assert_parity("repo", &args, &[], &format!("{args:?}"));
            assert_eq!(
                twin.shim.branch_config(),
                twin.plain.branch_config(),
                "{args:?}: tracking configuration must equal plain Git"
            );
            // Whatever Git decided, the result is plain Git's: only an `always`
            // style setting shows tracking, and then the shim did not create it.
            if setting == "always" {
                assert!(
                    twin.shim.branch_config().contains("branch.feat.merge")
                        || twin.shim.branch_config().contains("branch.wt.merge")
                );
                assert_not_ours(&twin.shim, "wt", &format!("{args:?}"));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// SHIM-2: `add -b <new> <path> <remote-tracking ref>` and `add <path> <branch>`
//
// Twins with a real local remote (a bare clone fetched into `origin/*`). After
// each run the two sides are compared on far more than the other tests do:
// every local config entry, the worktree list, HEAD and its reflog, the new
// branch's reflog, the worktree's admin files, the index, `git status`, the
// hook side effects, and the output and exit status of the command itself.
// ---------------------------------------------------------------------------

/// A bare remote next to the repository, `origin` pointing at it, and the
/// fetched `origin/main`, `origin/other` and `origin/HEAD`.
fn with_remote(s: &Side) {
    let remote = s.root.join("remote.git");
    s.git_in(&s.root, &["clone", "-q", "--bare", "repo", "remote.git"]);
    s.git(&["remote", "add", "origin", remote.to_str().unwrap()]);
    s.git(&["push", "-q", "origin", "existing:refs/heads/other"]);
    s.git(&["fetch", "-q", "origin"]);
    s.git(&["remote", "set-head", "origin", "main"]);
}

/// Hooks that log their name, arguments and standard input into `hook.log`.
fn with_logging_hooks(s: &Side) {
    for name in ["reference-transaction", "post-checkout", "post-commit"] {
        let path = s.common().join("hooks").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            format!(
                "#!/bin/sh\n{{ echo \"{name} $*\"; cat; }} >> '{}'\n",
                s.root.join("hook.log").display()
            ),
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

impl Side {
    /// `snapshot` plus everything SHIM-2 compares: all local config, HEAD and
    /// its reflog, the branch's reflog, the admin files, the hook log.
    fn deep(&self, wt: &Path, branch: Option<&str>) -> BTreeMap<String, String> {
        let mut m = self.snapshot(wt);
        let mut put = |k: &str, v: String| {
            m.insert(k.to_string(), self.norm(&v));
        };
        put("config", self.git(&["config", "--local", "-l"]).stdout);
        if wt.join(".git").exists() {
            put(
                "head-ref",
                collect(
                    base_command(direct_git(), wt, &self.home())
                        .args(["symbolic-ref", "-q", "HEAD"])
                        .output()
                        .unwrap(),
                )
                .stdout,
            );
            put(
                "reflog-head",
                self.git_in(wt, &["reflog", "show", "--format=%H %gs", "HEAD"])
                    .stdout,
            );
            let name = wt.file_name().unwrap().to_string_lossy().into_owned();
            let admin = self.common().join("worktrees").join(&name);
            for f in ["HEAD", "commondir", "gitdir", "locked"] {
                put(
                    &format!("admin-{f}"),
                    fs::read_to_string(admin.join(f)).unwrap_or_else(|_| "<none>".into()),
                );
            }
            put(
                "dotgit",
                fs::read_to_string(wt.join(".git")).unwrap_or_default(),
            );
        }
        if let Some(b) = branch {
            put(
                "reflog-branch",
                collect(
                    base_command(direct_git(), &self.repo(), &self.home())
                        .args([
                            "reflog",
                            "show",
                            "--format=%H %gs",
                            &format!("refs/heads/{b}"),
                        ])
                        .output()
                        .unwrap(),
                )
                .stdout,
            );
        }
        put(
            "hook-log",
            fs::read_to_string(self.root.join("hook.log")).unwrap_or_default(),
        );
        m
    }
}

/// Runs `args` on a fresh twin with a remote, checks the two sides agree on
/// everything, and that the shim did (`ours`) or did not create the worktree.
fn remote_case(
    label: &str,
    cwd: &str,
    args: &[&str],
    branch: &str,
    ours: bool,
    setup: &dyn Fn(&Side),
) -> Twin {
    let twin = Twin::with(&|s| {
        with_remote(s);
        setup(s);
    });
    twin.enable();
    twin.assert_success(cwd, args, &[], label);
    let a = twin.shim.deep(&twin.shim.root.join("wt"), Some(branch));
    let b = twin.plain.deep(&twin.plain.root.join("wt"), Some(branch));
    // No exemption: the reflogs equal plain Git's too (issue #164).
    for (k, v) in &a {
        assert_eq!(Some(v), b.get(k), "{label}: `{k}` differs from plain Git");
    }
    assert_eq!(a.len(), b.len(), "{label}: observed keys differ");
    if ours {
        assert_managed(&twin.shim, "wt", label);
    } else {
        assert_not_ours(&twin.shim, "wt", label);
    }
    twin
}

#[test]
fn a_new_branch_at_a_remote_tracking_ref_is_created_by_clones_with_plain_gits_tracking() {
    let none: &dyn Fn(&Side) = &|_| {};
    let cases: &[(&str, &str, &[&str], &str)] = &[
        (
            "origin/main",
            "repo",
            &["worktree", "add", "-b", "feat", "{root}/wt", "origin/main"],
            "feat",
        ),
        (
            "full ref name",
            "repo",
            &[
                "worktree",
                "add",
                "-b",
                "feat",
                "{root}/wt",
                "refs/remotes/origin/main",
            ],
            "feat",
        ),
        (
            "remotes/ prefix",
            "repo",
            &[
                "worktree",
                "add",
                "-b",
                "feat",
                "{root}/wt",
                "remotes/origin/main",
            ],
            "feat",
        ),
        (
            "origin/HEAD, a symbolic ref: Git names what it points to",
            "repo",
            &["worktree", "add", "-b", "feat", "{root}/wt", "origin/HEAD"],
            "feat",
        ),
        (
            "a branch named like the remote branch",
            "repo",
            &[
                "worktree",
                "add",
                "-b",
                "other",
                "{root}/wt",
                "origin/other",
            ],
            "other",
        ),
        (
            "relative path from a subdirectory",
            "repo/sub",
            &["worktree", "add", "-b", "feat", "../../wt", "origin/main"],
            "feat",
        ),
        (
            "-C and options after the positionals",
            ".",
            &[
                "-C",
                "repo",
                "worktree",
                "add",
                "../wt",
                "origin/main",
                "-b",
                "feat",
            ],
            "feat",
        ),
    ];
    for (label, cwd, args, branch) in cases {
        let twin = remote_case(label, cwd, args, branch, true, none);
        let cfg = twin.shim.branch_config();
        assert!(
            cfg.contains(&format!("branch.{branch}.remote origin")),
            "{label}: tracking must be set up: {cfg}"
        );
    }
}

#[test]
fn branch_auto_setup_merge_settings_give_plain_gits_config_and_words() {
    // (setting, branch name, start point, tracking expected, ours)
    let cases: &[(&str, &str, &str, bool, bool)] = &[
        ("true", "feat", "origin/main", true, true),
        ("always", "feat", "origin/main", true, true),
        ("false", "feat", "origin/main", false, true),
        ("simple", "feat", "origin/main", false, true),
        ("simple", "other", "origin/other", true, true),
        // `inherit` warns on stderr: left to Git.
        ("inherit", "feat", "origin/main", false, false),
    ];
    for (i, (setting, branch, start, tracks, ours)) in cases.iter().enumerate() {
        // Alternate how the setting arrives: `-c` or the repository's config.
        {
            let via_dash_c = i % 2 == 0;
            let label = format!("autoSetupMerge={setting} -c={via_dash_c} {branch}@{start}");
            let value = format!("branch.autoSetupMerge={setting}");
            let mut args: Vec<&str> = Vec::new();
            if via_dash_c {
                args.extend(["-c", value.as_str()]);
            }
            args.extend(["worktree", "add", "-b", branch, "{root}/wt", start]);
            let setup = |s: &Side| {
                if !via_dash_c {
                    s.git(&["config", "branch.autoSetupMerge", setting]);
                }
            };
            let twin = remote_case(&label, "repo", &args, branch, *ours, &setup);
            let cfg = twin.shim.branch_config();
            assert_eq!(
                cfg.contains(&format!("branch.{branch}.merge")),
                *tracks,
                "{label}: {cfg}"
            );
        }
    }
}

#[test]
fn tracking_forms_the_shim_cannot_word_exactly_are_left_to_plain_git() {
    let none: &dyn Fn(&Side) = &|_| {};
    // autoSetupRebase adds "by rebasing" and a rebase setting.
    remote_case(
        "autoSetupRebase=always",
        "repo",
        &[
            "-c",
            "branch.autoSetupRebase=always",
            "worktree",
            "add",
            "-b",
            "feat",
            "{root}/wt",
            "origin/main",
        ],
        "feat",
        false,
        none,
    );
    // A value Git rejects: Git's refusal, byte for byte, and nothing created.
    let twin = Twin::with(&with_remote);
    twin.enable();
    let args = [
        "-c",
        "branch.autoSetupMerge=bogus",
        "worktree",
        "add",
        "-b",
        "feat",
        "{root}/wt",
        "origin/main",
    ];
    let (shim, plain) = twin.run_both("repo", &args, &[]);
    assert_eq!(plain.code, Some(128), "{plain:?}");
    assert_eq!(shim, plain);
    assert!(!twin.shim.root.join("wt").exists());
    assert_not_ours(&twin.shim, "wt", "bogus autoSetupMerge");
    // Explicit --no-track is taken over: Git, given it at registration, sets
    // up no upstream (`--track` where Git tracks anyway is taken over too,
    // issue #199; the other `--track` cases are tested below).
    remote_case(
        "--no-track",
        "repo",
        &[
            "worktree",
            "add",
            "--no-track",
            "-b",
            "feat",
            "{root}/wt",
            "origin/main",
        ],
        "feat",
        true,
        none,
    );
    // Leftover tracking config for the new name: Git overwrites or keeps it.
    remote_case(
        "stale branch.feat.merge",
        "repo",
        &["worktree", "add", "-b", "feat", "{root}/wt", "origin/main"],
        "feat",
        false,
        &|s: &Side| {
            s.git(&["config", "branch.feat.remote", "origin"]);
            s.git(&["config", "branch.feat.merge", "refs/heads/other"]);
        },
    );
}

#[test]
fn hooks_and_their_side_effects_are_plain_gits_for_the_tracking_form() {
    // A config-defined hook is a doubt (newer Git runs those too), so the clone
    // flow delegates; the hook log, the config and the reflogs must then be
    // exactly plain Git's.
    let twin = remote_case(
        "hooks",
        "repo",
        &["worktree", "add", "-b", "feat", "{root}/wt", "origin/main"],
        "feat",
        false,
        &|s| {
            with_logging_hooks(s);
            s.git(&["config", "hook.mine.event", "post-checkout"]);
        },
    );
    let log = fs::read_to_string(twin.shim.root.join("hook.log")).unwrap();
    assert!(log.contains("reference-transaction"), "hook ran: {log}");
}

#[test]
fn the_tracking_form_refusals_are_plain_gits() {
    // Plain Git refuses; the shim must hand over before changing anything and
    // print Git's words and status.
    type Prep = &'static dyn Fn(&Side);
    let cases: &[(&str, Prep, &[&str])] = &[
        (
            "path exists",
            &|s| {
                fs::create_dir_all(s.root.join("wt")).unwrap();
                fs::write(s.root.join("wt/keep"), "x").unwrap();
            },
            &["worktree", "add", "-b", "feat", "{root}/wt", "origin/main"],
        ),
        (
            "branch exists",
            &|_| {},
            &[
                "worktree",
                "add",
                "-b",
                "existing",
                "{root}/wt",
                "origin/main",
            ],
        ),
        (
            "no such remote-tracking ref",
            &|_| {},
            &["worktree", "add", "-b", "feat", "{root}/wt", "origin/nope"],
        ),
    ];
    for (label, prep, args) in cases {
        let twin = Twin::with(&|s| {
            with_remote(s);
            prep(s);
        });
        twin.enable();
        twin.assert_refused(args, label);
        assert_eq!(
            twin.shim
                .norm(&twin.shim.git(&["worktree", "list", "--porcelain"]).stdout),
            twin.plain
                .norm(&twin.plain.git(&["worktree", "list", "--porcelain"]).stdout),
            "{label}: worktree list"
        );
        assert_eq!(
            twin.shim.norm(&twin.shim.branch_config()),
            twin.plain.norm(&twin.plain.branch_config()),
            "{label}: config"
        );
        assert!(
            twin.shim.op_records().is_empty() && !twin.shim.journal_text().contains("\tregister\t"),
            "{label}: nothing journaled"
        );
    }
}

#[test]
fn an_existing_local_branch_checkout_is_plain_git_and_its_refusals_too() {
    // `add <path> <branch>` (no new branch). Handled by plain Git today: the
    // clone backend has no existing-branch target (see docs/alpha.md).
    let none: &dyn Fn(&Side) = &|_| {};
    remote_case(
        "existing branch",
        "repo",
        &["worktree", "add", "{root}/wt", "existing"],
        "existing",
        false,
        none,
    );
    // The branch is checked out elsewhere: Git's refusal, byte for byte.
    let twin = Twin::with(&with_remote);
    twin.enable();
    let (shim, plain) = twin.run_both("repo", &["worktree", "add", "{root}/wt", "main"], &[]);
    assert_eq!(plain.code, Some(128), "{plain:?}");
    assert_eq!(shim, plain);
    assert!(!twin.shim.root.join("wt").exists());
    assert!(twin.shim.op_records().is_empty());
}

// ---------------------------------------------------------------------------
// post-checkout (docs/design/git-hooks.md, D-H1 = yes)
//
// The shim resolves the hook with Git before creating anything, creates through
// the clone backend, then runs the hook itself in its own process. Plain Git is
// the oracle for the file, the arguments, the environment, the output streams
// and the exit status.
// ---------------------------------------------------------------------------

/// Installs `script` as an executable hook `name` in `dir` (relative to the
/// repository top, or absolute).
fn put_hook(s: &Side, dir: &str, name: &str, script: &str) {
    let d = s.repo().join(dir);
    fs::create_dir_all(&d).unwrap();
    let f = d.join(name);
    fs::write(&f, script).unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o755)).unwrap();
}

/// A hook that logs its working directory, arguments, standard input and
/// sorted environment, and writes to both output streams.
fn logging_post_checkout(s: &Side, exit: i32) -> String {
    format!(
        "#!/bin/sh\n\
         printf '%s|%s|%s|%s\\n' \"$PWD\" \"$1\" \"$2\" \"$3\" >> '{root}/hook.log'\n\
         cat >> '{root}/hook.stdin' < /dev/stdin\n\
         env | sort > '{root}/hook.env'\n\
         echo to-stdout\n\
         echo to-stderr >&2\n\
         exit {exit}\n",
        root = s.root.display()
    )
}

fn read(side: &Side, name: &str) -> String {
    side.norm(&fs::read_to_string(side.root.join(name)).unwrap_or_default())
}

/// The environment lines the two sides may differ in.
fn env_without_shim_vars(side: &Side) -> Vec<String> {
    read(side, "hook.env")
        .lines()
        .filter(|l| {
            !l.starts_with("TADPOLE_GIT_SHIM_") && !l.starts_with("TREEPOOL_GIT_SHIM_")
                && !l.starts_with("_=")
                // Added only on the plain-Git side, by Apple's `/usr/bin/git`
                // launcher (xcrun); the shim starts the hook without it.
                && !["CPATH=", "LIBRARY_PATH=", "MANPATH=", "SDKROOT=", "__CF_USER_TEXT_ENCODING="]
                    .iter()
                    .any(|p| l.starts_with(p))
        })
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_post_checkout_hook_is_run_by_the_shim_exactly_as_git_runs_it() {
    let twin = Twin::with(&|s| {
        let script = logging_post_checkout(s, 0);
        put_hook(s, ".git/hooks", "post-checkout", &script);
    });
    twin.enable();
    let args = ["worktree", "add", "-b", "feat", "{root}/wt", "{head}"];
    let (shim, plain) = twin.run_both("repo", &args, &[]);
    assert_eq!(plain.code, Some(0), "{plain:?}");
    // Same exit status, and the same bytes on both streams: the hook's stdout
    // is on stderr only, stdout is `HEAD is now at` only.
    assert_eq!(shim, plain);
    assert!(plain.stderr.contains("to-stdout\n"), "{plain:?}");
    assert!(!plain.stdout.contains("to-stdout"), "{plain:?}");
    // The shim created it with clones, not plain Git.
    assert_managed(&twin.shim, "wt", "post-checkout");
    twin.assert_same_state("wt", "post-checkout");
    // Same working directory, arguments, standard input and environment.
    let log = read(&twin.shim, "hook.log");
    assert_eq!(log, read(&twin.plain, "hook.log"));
    assert_eq!(
        log,
        format!("<ROOT>/wt|{}|{}|1\n", "0".repeat(40), twin.shim.head)
    );
    assert_eq!(
        read(&twin.shim, "hook.stdin"),
        read(&twin.plain, "hook.stdin")
    );
    let (a, b) = (
        env_without_shim_vars(&twin.shim),
        env_without_shim_vars(&twin.plain),
    );
    assert!(a.iter().any(|l| l.starts_with("GIT_EXEC_PATH=")), "{a:?}");
    assert_eq!(a, b, "the hook's environment differs from plain Git's");
}

/// Git gives the hook the invoking directory's prefix in `GIT_PREFIX`, from a
/// subdirectory and through `-C` alike (#630); the shim does the same.
#[test]
fn a_post_checkout_hook_run_from_a_subdirectory_gets_gits_prefix() {
    let twin = Twin::with(&|s| {
        let script = logging_post_checkout(s, 0);
        put_hook(s, ".git/hooks", "post-checkout", &script);
    });
    twin.enable();
    let cases: [(&str, &[&str]); 2] = [
        (
            "repo/sub",
            &["worktree", "add", "--detach", "{root}/wt1", "{head}"],
        ),
        (
            "repo",
            &[
                "-C",
                "sub",
                "worktree",
                "add",
                "--detach",
                "{root}/wt2",
                "{head}",
            ],
        ),
    ];
    for (i, (cwd, args)) in cases.iter().enumerate() {
        let name = format!("wt{}", i + 1);
        twin.assert_success(cwd, args, &[], &format!("{cwd} {args:?}"));
        assert_managed(&twin.shim, &name, "post-checkout from a subdirectory");
        let (a, b) = (
            env_without_shim_vars(&twin.shim),
            env_without_shim_vars(&twin.plain),
        );
        assert!(b.iter().any(|l| l == "GIT_PREFIX=sub/"), "{b:?}");
        assert_eq!(a, b, "the hook's environment differs from plain Git's");
    }
}

#[test]
fn a_failing_post_checkout_hook_keeps_the_worktree_and_gives_its_status() {
    let twin = Twin::with(&|s| {
        let script = logging_post_checkout(s, 9);
        put_hook(s, ".git/hooks", "post-checkout", &script);
    });
    twin.enable();
    let args = ["worktree", "add", "-b", "feat", "{root}/wt", "{head}"];
    let (shim, plain) = twin.run_both("repo", &args, &[]);
    assert_eq!(plain.code, Some(9), "{plain:?}");
    assert_eq!(shim, plain);
    twin.assert_same_state("wt", "failing hook");
    // Nothing rolled back: managed, finished, nothing left to recover.
    assert_managed(&twin.shim, "wt", "failing hook");
    assert!(twin.shim.op_records().is_empty());
    assert!(twin
        .shim
        .git(&["branch", "--list", "feat"])
        .stdout
        .contains("feat"));
    assert!(twin
        .shim
        .git_in(&twin.shim.root.join("wt"), &["status", "--porcelain"])
        .stdout
        .is_empty());
}

#[test]
fn a_hook_killed_by_a_signal_gives_gits_status() {
    let twin = Twin::with(&|s| {
        put_hook(
            s,
            ".git/hooks",
            "post-checkout",
            "#!/bin/sh\nkill -TERM $$\nsleep 5\n",
        );
    });
    twin.enable();
    let args = ["worktree", "add", "--detach", "{root}/wt", "{head}"];
    let (shim, plain) = twin.run_both("repo", &args, &[]);
    assert_eq!(plain.code, Some(143), "{plain:?}");
    assert_eq!(shim, plain);
    assert_managed(&twin.shim, "wt", "killed hook");
}

#[test]
fn the_worktree_is_complete_and_finished_when_the_hook_starts() {
    let twin = Twin::with(&|s| {
        let script = format!(
            "#!/bin/sh\n\
             git status --porcelain > '{r}/at-hook.status'\n\
             git ls-files | sort > '{r}/at-hook.files'\n\
             cat \"$(git rev-parse --git-common-dir)/tadpole/journal.log\" > '{r}/at-hook.journal' 2>/dev/null\n\
             ls \"$(git rev-parse --git-common-dir)/tadpole/ops\" > '{r}/at-hook.ops' 2>/dev/null\n\
             exit 0\n",
            r = s.root.display()
        );
        put_hook(s, ".git/hooks", "post-checkout", &script);
    });
    twin.enable();
    let args = ["worktree", "add", "--detach", "{root}/wt", "{head}"];
    let (shim, plain) = twin.run_both("repo", &args, &[]);
    assert_eq!(shim, plain);
    assert_managed(&twin.shim, "wt", "ordering");
    assert_eq!(read(&twin.shim, "at-hook.status"), "");
    assert_eq!(
        read(&twin.shim, "at-hook.files"),
        read(&twin.plain, "at-hook.files")
    );
    assert!(read(&twin.shim, "at-hook.journal").contains("\tfinish\tdone"));
    assert_eq!(read(&twin.shim, "at-hook.ops"), "");
}

#[test]
fn the_hook_is_resolved_like_git_from_the_invoking_directory() {
    // (label, setup, cwd, extra leading args, hook ran in plain Git?)
    type Setup = &'static dyn Fn(&Side);
    let marker = |s: &Side| format!("#!/bin/sh\necho ran >> '{}/ran'\n", s.root.display());
    let _ = marker;
    let cases: &[(&str, Setup, &str, &[&str])] = &[
        (
            "husky v9 stub with a user script",
            &|s| {
                // Ignored generated directory, as husky v9 writes it.
                fs::create_dir_all(s.repo().join(".husky/_")).unwrap();
                fs::write(s.repo().join(".gitignore"), ".husky/_\n").unwrap();
                s.git(&["add", ".gitignore"]);
                s.git(&["commit", "-q", "-m", "ignore"]);
                let script = format!("#!/bin/sh\necho ran >> '{}/ran'\n", s.root.display());
                put_hook(s, ".husky/_", "post-checkout", &script);
                s.git(&["config", "core.hooksPath", ".husky/_"]);
            },
            "repo",
            &[],
        ),
        (
            "husky v9 from a subdirectory",
            &|s| {
                fs::create_dir_all(s.repo().join(".husky/_")).unwrap();
                fs::write(s.repo().join(".gitignore"), ".husky/_\n").unwrap();
                s.git(&["add", ".gitignore"]);
                s.git(&["commit", "-q", "-m", "ignore"]);
                let script = format!("#!/bin/sh\necho ran >> '{}/ran'\n", s.root.display());
                put_hook(s, ".husky/_", "post-checkout", &script);
                s.git(&["config", "core.hooksPath", ".husky/_"]);
            },
            "repo/sub",
            &[],
        ),
        (
            "tracked relative hooks path",
            &|s| {
                // Tracked, so the bytes must be equal on both sides: the hook
                // runs in `<root>/wt`.
                put_hook(
                    s,
                    "githooks",
                    "post-checkout",
                    "#!/bin/sh\necho ran >> ../ran\n",
                );
                s.git(&["add", "githooks"]);
                s.git(&["commit", "-q", "-m", "hooks"]);
                s.git(&["config", "core.hooksPath", "githooks"]);
            },
            "repo",
            &[],
        ),
        (
            "hooks path given with -c",
            &|s| {
                let script = format!("#!/bin/sh\necho ran >> '{}/ran'\n", s.root.display());
                put_hook(s, "elsewhere", "post-checkout", &script);
            },
            "repo",
            &["-c", "core.hooksPath={root}/repo/elsewhere"],
        ),
        (
            "hooks directory without the hook",
            &|s| {
                fs::create_dir_all(s.repo().join("empty-hooks")).unwrap();
                s.git(&["config", "core.hooksPath", "empty-hooks"]);
            },
            "repo",
            &[],
        ),
    ];
    for (label, setup, cwd, lead) in cases {
        let twin = Twin::with(setup);
        twin.enable();
        let mut args: Vec<&str> = lead.to_vec();
        args.extend(["worktree", "add", "--detach", "{root}/wt", "{head}"]);
        twin.assert_success(cwd, &args, &[], label);
        assert_eq!(
            read(&twin.shim, "ran"),
            read(&twin.plain, "ran"),
            "{label}: hook runs"
        );
        twin.assert_same_state("wt", label);
        assert_managed(&twin.shim, "wt", label);
    }
}

#[test]
fn a_hook_found_only_in_another_worktree_does_not_stop_the_clone_path() {
    // The old scan read every registered worktree and delegated; Git reads the
    // invoking one only (issue #294).
    let twin = Twin::with(&|s| {
        s.git(&["config", "core.hooksPath", ".husky/_"]);
        s.git(&["worktree", "add", "-q", "--detach", "../other", "HEAD"]);
        let script = format!("#!/bin/sh\necho ran >> '{}/ran'\n", s.root.display());
        let d = s.root.join("other/.husky/_");
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("post-checkout"), script).unwrap();
        fs::set_permissions(d.join("post-checkout"), fs::Permissions::from_mode(0o755)).unwrap();
    });
    twin.enable();
    let args = ["worktree", "add", "--detach", "{root}/wt", "{head}"];
    let (shim, plain) = twin.run_both("repo", &args, &[]);
    assert_eq!(shim, plain);
    assert_eq!(read(&twin.shim, "ran"), "");
    assert_eq!(read(&twin.plain, "ran"), "");
    assert_managed(&twin.shim, "wt", "other worktree");
}

#[test]
fn any_doubt_about_the_hook_is_plain_git_before_anything_is_created() {
    type Setup = &'static dyn Fn(&Side);
    let cases: &[(&str, Setup, &[&str])] = &[
        (
            "empty core.hooksPath",
            &|s| {
                let script = format!("#!/bin/sh\necho ran >> '{}/ran'\n", s.root.display());
                put_hook(s, ".git/hooks", "post-checkout", &script);
                s.git(&["config", "core.hooksPath", ""]);
            },
            &[],
        ),
        (
            "a config-defined hook",
            &|s| {
                let script = format!("#!/bin/sh\necho ran >> '{}/ran'\n", s.root.display());
                put_hook(s, ".git/hooks", "post-checkout", &script);
                s.git(&["config", "hook.mine.event", "post-checkout"]);
            },
            &[],
        ),
        (
            "a hook that is not executable (Git prints a hint)",
            &|s| {
                put_hook(
                    s,
                    ".git/hooks",
                    "post-checkout",
                    "#!/bin/sh\necho ran >> ran\n",
                );
                fs::set_permissions(
                    s.common().join("hooks/post-checkout"),
                    fs::Permissions::from_mode(0o644),
                )
                .unwrap();
            },
            &[],
        ),
        (
            "a directory in place of the hook",
            &|s| {
                fs::create_dir_all(s.common().join("hooks/post-checkout")).unwrap();
            },
            &[],
        ),
        (
            "--no-checkout",
            &|s| {
                let script = format!("#!/bin/sh\necho ran >> '{}/ran'\n", s.root.display());
                put_hook(s, ".git/hooks", "post-checkout", &script);
            },
            &["--no-checkout"],
        ),
        (
            "--force",
            &|s| {
                let script = format!("#!/bin/sh\necho ran >> '{}/ran'\n", s.root.display());
                put_hook(s, ".git/hooks", "post-checkout", &script);
            },
            &["--force"],
        ),
    ];
    for (label, setup, flags) in cases {
        let twin = Twin::with(setup);
        twin.enable();
        let mut args: Vec<&str> = vec!["worktree", "add"];
        args.extend(flags.iter());
        args.extend(["--detach", "{root}/wt", "{head}"]);
        let (shim, plain) = twin.run_both("repo", &args, &[]);
        assert_eq!(shim, plain, "{label}");
        assert_eq!(read(&twin.shim, "ran"), read(&twin.plain, "ran"), "{label}");
        twin.assert_same_state("wt", label);
        assert_not_ours(&twin.shim, "wt", label);
    }
}

#[test]
fn a_hook_that_edits_a_tracked_file_leaves_the_source_checkout_untouched() {
    let twin = Twin::with(&|s| {
        put_hook(
            s,
            ".git/hooks",
            "post-checkout",
            "#!/bin/sh\nprintf 'edited\\n' > a.txt\nprintf 'more\\n' >> sub/b.txt\n",
        );
    });
    twin.enable();
    let args = ["worktree", "add", "--detach", "{root}/wt", "{head}"];
    let (shim, plain) = twin.run_both("repo", &args, &[]);
    assert_eq!(shim, plain);
    twin.assert_same_state("wt", "edit in place");
    assert_managed(&twin.shim, "wt", "edit in place");
    assert_eq!(
        fs::read_to_string(twin.shim.repo().join("a.txt")).unwrap(),
        "one\n"
    );
    assert_eq!(
        fs::read_to_string(twin.shim.repo().join("sub/b.txt")).unwrap(),
        "two\n"
    );
    assert_eq!(
        fs::read_to_string(twin.shim.root.join("wt/a.txt")).unwrap(),
        "edited\n"
    );
}

#[test]
fn dash_c_options_reach_the_hook_as_git_passes_them() {
    let twin = Twin::with(&|s| {
        let script = logging_post_checkout(s, 0);
        put_hook(s, ".git/hooks", "post-checkout", &script);
    });
    twin.enable();
    let args = [
        "-c",
        "core.abbrev=9",
        "-c",
        "user.name=it's me",
        "worktree",
        "add",
        "--detach",
        "{root}/wt",
        "{head}",
    ];
    let (shim, plain) = twin.run_both("repo", &args, &[]);
    assert_eq!(shim, plain);
    let (a, b) = (
        env_without_shim_vars(&twin.shim),
        env_without_shim_vars(&twin.plain),
    );
    assert!(
        a.iter().any(|l| l.starts_with("GIT_CONFIG_PARAMETERS=")),
        "{a:?}"
    );
    assert_eq!(a, b);
    assert_managed(&twin.shim, "wt", "-c options");
}

#[test]
fn a_sigterm_to_the_shim_during_the_hook_stops_the_hook_and_leaves_nothing_to_recover() {
    let twin = Twin::with(&|s| {
        let script = format!(
            "#!/bin/sh\necho $$ > '{r}/hook.pid.tmp' && mv '{r}/hook.pid.tmp' '{r}/hook.pid'\nexec /bin/sleep 300\n",
            r = s.root.display()
        );
        put_hook(s, ".git/hooks", "post-checkout", &script);
    });
    twin.enable();
    let side = &twin.shim;
    let wt = side.root.join("wt");
    let mut child = test_child::TestChild::spawn(
        base_command(SHIM, &side.repo(), &side.home())
            .args([
                "worktree",
                "add",
                "--detach",
                wt.to_str().unwrap(),
                &side.head,
            ])
            .env("TADPOLE_GIT_SHIM_CONFIG", side.root.join("shim.conf"))
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );
    wait_for("the hook to start", Duration::from_secs(60), || {
        side.root.join("hook.pid").exists()
    });
    let hook_pid: i32 = fs::read_to_string(side.root.join("hook.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // The worktree is already complete and finished while the hook sleeps.
    assert_managed(side, "wt", "hook running");
    // SAFETY: signalling our own child.
    unsafe { libc::kill(i32::try_from(child.id()).unwrap(), libc::SIGTERM) };
    let st = wait_exit(
        &mut child,
        Duration::from_secs(20),
        "sigterm during the hook",
    );
    assert!(st.code().is_some() || st.signal().is_some(), "{st:?}");
    wait_for("the hook to stop", Duration::from_secs(10), || {
        !alive(hook_pid)
    });
    assert!(side.op_records().is_empty());
    assert_managed(side, "wt", "after the signal");
}

// ---------------------------------------------------------------------------
// -q, --lock [--reason], --track (issue #199)
//
// Each runs on a twin with a remote and compares everything `remote_case`
// compares (config, reflogs, admin files including `locked`, output, status).
// ---------------------------------------------------------------------------

#[test]
fn quiet_lock_and_track_are_created_by_clones_and_equal_plain_git() {
    let none: &dyn Fn(&Side) = &|_| {};
    let cases: &[(&str, &[&str], &str)] = &[
        (
            "-q new branch",
            &["worktree", "add", "-q", "-b", "feat", "{root}/wt", "{head}"],
            "feat",
        ),
        (
            "--quiet detached",
            &[
                "worktree",
                "add",
                "--quiet",
                "--detach",
                "{root}/wt",
                "{head}",
            ],
            "",
        ),
        (
            "-q at a remote-tracking ref",
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "feat",
                "{root}/wt",
                "origin/main",
            ],
            "feat",
        ),
        (
            "--lock",
            &[
                "worktree",
                "add",
                "--lock",
                "--detach",
                "{root}/wt",
                "{head}",
            ],
            "",
        ),
        (
            "--lock --reason",
            &[
                "worktree",
                "add",
                "--lock",
                "--reason",
                "agent is working",
                "-b",
                "feat",
                "{root}/wt",
                "{head}",
            ],
            "feat",
        ),
        (
            "--reason before --lock, with -q",
            &[
                "worktree",
                "add",
                "--reason",
                "x y",
                "-q",
                "--lock",
                "-b",
                "feat",
                "{root}/wt",
                "origin/main",
            ],
            "feat",
        ),
        (
            "--track at a remote-tracking ref",
            &[
                "worktree",
                "add",
                "--track",
                "-b",
                "feat",
                "{root}/wt",
                "origin/main",
            ],
            "feat",
        ),
        (
            "--track -q --lock together",
            &[
                "worktree",
                "add",
                "--track",
                "-q",
                "--lock",
                "-b",
                "feat",
                "{root}/wt",
                "origin/main",
            ],
            "feat",
        ),
    ];
    for (label, args, branch) in cases {
        let twin = remote_case(label, "repo", args, branch, true, none);
        let wt = twin.shim.root.join("wt");
        let locked = args.contains(&"--lock");
        assert_eq!(
            twin.shim
                .git(&["worktree", "list", "--porcelain"])
                .stdout
                .contains("\nlocked"),
            locked,
            "{label}"
        );
        assert!(wt.exists(), "{label}");
    }
}

#[test]
fn a_quiet_add_prints_nothing_and_a_hook_still_runs() {
    let twin = Twin::with(&|s| {
        with_remote(s);
        let script = logging_post_checkout(s, 0);
        put_hook(s, ".git/hooks", "post-checkout", &script);
    });
    twin.enable();
    let args = ["worktree", "add", "-q", "--detach", "{root}/wt", "{head}"];
    let (shim, plain) = twin.run_both("repo", &args, &[]);
    assert_eq!(shim, plain);
    assert_eq!(shim.stdout, "");
    assert_eq!(shim.stderr, "to-stdout\nto-stderr\n");
    assert_managed(&twin.shim, "wt", "quiet with a hook");
}

#[test]
fn track_where_it_changes_what_git_does_is_plain_gits() {
    let none: &dyn Fn(&Side) = &|_| {};
    // A local branch, an object id, and the settings under which `--track`
    // differs from the default: all plain Git's, nothing of ours.
    remote_case(
        "--track at a local branch",
        "repo",
        &[
            "worktree",
            "add",
            "--track",
            "-b",
            "feat",
            "{root}/wt",
            "main",
        ],
        "feat",
        false,
        none,
    );
    let twin = Twin::with(&with_remote);
    twin.enable();
    let args = [
        "worktree",
        "add",
        "--track",
        "-b",
        "feat",
        "{root}/wt",
        "{head}",
    ];
    let (shim, plain) = twin.run_both("repo", &args, &[]);
    assert_eq!(plain.code, Some(255), "{plain:?}");
    assert_eq!(shim, plain, "--track at an object id: Git refuses");
    assert_not_ours(&twin.shim, "wt", "--track at an object id");
    // A remote-tracking ref no remote fetches into: Git refuses `--track`
    // ("starting point is not a branch"), the default only skips tracking.
    let twin = Twin::with(&|s| {
        with_remote(s);
        s.git(&["remote", "set-branches", "origin", "main"]);
    });
    twin.enable();
    let args = [
        "worktree",
        "add",
        "--track",
        "-b",
        "feat",
        "{root}/wt",
        "origin/other",
    ];
    let (shim, plain) = twin.run_both("repo", &args, &[]);
    assert_eq!(plain.code, Some(255), "{plain:?}");
    assert_eq!(shim, plain, "--track at a ref no remote fetches");
    assert_not_ours(&twin.shim, "wt", "--track at an unmapped ref");
    // A fetched ref that a negative refspec then excludes: Git refuses too.
    let twin = Twin::with(&|s| {
        with_remote(s);
        s.git(&[
            "config",
            "--add",
            "remote.origin.fetch",
            "^refs/heads/other",
        ]);
    });
    twin.enable();
    let args = [
        "worktree",
        "add",
        "--track",
        "-b",
        "feat",
        "{root}/wt",
        "origin/other",
    ];
    let (shim, plain) = twin.run_both("repo", &args, &[]);
    assert_eq!(plain.code, Some(255), "{plain:?}");
    assert_eq!(shim, plain, "--track at a ref a negative refspec excludes");
    assert_not_ours(&twin.shim, "wt", "--track at an excluded ref");
    // The mapped ref of the same repository is still ours.
    remote_case(
        "--track at a mapped ref after set-branches",
        "repo",
        &[
            "worktree",
            "add",
            "--track",
            "-b",
            "feat",
            "{root}/wt",
            "origin/main",
        ],
        "feat",
        true,
        &|s| {
            s.git(&["remote", "set-branches", "origin", "main"]);
        },
    );
    for value in ["simple", "false"] {
        remote_case(
            &format!("--track with autoSetupMerge={value}"),
            "repo",
            &[
                "worktree",
                "add",
                "--track",
                "-b",
                "feat",
                "{root}/wt",
                "origin/main",
            ],
            "feat",
            false,
            &|s| {
                s.git(&["config", "branch.autoSetupMerge", value]);
            },
        );
    }
}

// ---------------------------------------------------------------------------
// `-B` and `--no-track`: the Claude Code CLI and VS Code shapes
//
// Each case runs on twins with a remote, and compares with plain Git
// everything `deep` reads: the branch, its reflog and its `branch.*` settings
// (upstream or none), `HEAD` and its reflog, the worktree and the output.
// ---------------------------------------------------------------------------

/// (label, arguments, branch to compare, setup of both sides)
type RemoteCase<'a> = (&'a str, &'a [&'a str], &'a str, &'a dyn Fn(&Side));

/// A second commit on `main`, so a branch can be reset from somewhere else.
fn with_second_commit(s: &Side) {
    s.git(&[
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "second commit subject",
    ]);
}

#[test]
fn claude_code_and_vscode_shapes_are_created_by_clones_and_equal_plain_git() {
    let none: &dyn Fn(&Side) = &|_| {};
    let claude = common::claude_shape("worktree-probe", "{root}/wt");
    let cases: &[RemoteCase] = &[
        (
            "Claude Code CLI, new branch",
            &claude,
            "worktree-probe",
            none,
        ),
        (
            "Claude Code CLI, an existing branch no worktree has: reset",
            &claude,
            "worktree-probe",
            &|s: &Side| {
                s.git(&["branch", "worktree-probe"]);
                with_second_commit(s);
            },
        ),
        (
            "Claude Code CLI, reset keeps the branch's own upstream settings",
            &claude,
            "worktree-probe",
            &|s: &Side| {
                s.git(&["branch", "--track", "worktree-probe", "origin/main"]);
                with_second_commit(s);
            },
        ),
        (
            "Claude Code CLI, autoSetupMerge=always does not track",
            &claude,
            "worktree-probe",
            &|s: &Side| {
                s.git(&["config", "branch.autoSetupMerge", "always"]);
            },
        ),
        (
            "VS Code, new branch at a remote-tracking ref, no upstream",
            &[
                "worktree",
                "add",
                "-b",
                "feat",
                "--no-track",
                "{root}/wt",
                "origin/main",
            ],
            "feat",
            none,
        ),
        (
            "VS Code, issue #892's form: relative path, HEAD",
            &[
                "worktree",
                "add",
                "-b",
                "feature",
                "--no-track",
                "../wt",
                "HEAD",
            ],
            "feature",
            none,
        ),
        (
            "VS Code, remote-tracking ref while autoSetupMerge=always",
            &[
                "worktree",
                "add",
                "-b",
                "feat",
                "--no-track",
                "{root}/wt",
                "origin/main",
            ],
            "feat",
            &|s: &Side| {
                s.git(&["config", "branch.autoSetupMerge", "always"]);
            },
        ),
        (
            "VS Code, new branch at a local branch while autoSetupMerge is set",
            &[
                "worktree",
                "add",
                "-b",
                "feat",
                "--no-track",
                "{root}/wt",
                "existing",
            ],
            "feat",
            &|s: &Side| {
                s.git(&["config", "branch.autoSetupMerge", "always"]);
            },
        ),
        (
            "-B with no commit resets to the implicit HEAD",
            &[
                "worktree",
                "add",
                "--no-track",
                "-B",
                "existing",
                "{root}/wt",
            ],
            "existing",
            &with_second_commit,
        ),
        (
            "-B at a remote-tracking ref: Git's tracking line",
            &["worktree", "add", "-B", "feat", "{root}/wt", "origin/main"],
            "feat",
            none,
        ),
        (
            "-q -B resetting an existing branch",
            &[
                "worktree",
                "add",
                "-q",
                "-B",
                "existing",
                "{root}/wt",
                "HEAD",
            ],
            "existing",
            &with_second_commit,
        ),
    ];
    for (label, args, branch, setup) in cases {
        remote_case(label, "repo", args, branch, true, setup);
    }
}

#[test]
fn reset_and_no_track_cases_plain_git_words_differently_are_left_to_it() {
    let claude = common::claude_shape("dup", "{root}/wt");
    // Plain Git succeeds in every one; the shim must pass through.
    let cases: &[RemoteCase] = &[
        (
            "a tag of the same name at another commit: Git says 'was at' the tag",
            &claude,
            "dup",
            &|s: &Side| {
                s.git(&["branch", "dup"]);
                with_second_commit(s);
                s.git(&["tag", "dup", "HEAD"]);
            },
        ),
        (
            "a tag of the same name at the same commit: Git warns it is ambiguous",
            &claude,
            "dup",
            &|s: &Side| {
                with_second_commit(s);
                s.git(&["branch", "dup"]);
                s.git(&["tag", "dup"]);
            },
        ),
        (
            "no such branch, but a tag of that name: Git says 'resetting'",
            &claude,
            "dup",
            &|s: &Side| {
                s.git(&["tag", "dup"]);
            },
        ),
        (
            "no such branch, but a remote-tracking branch of that name",
            &[
                "worktree",
                "add",
                "--no-track",
                "-B",
                "origin/main",
                "{root}/wt",
                "HEAD",
            ],
            "origin/main",
            &|_: &Side| {},
        ),
    ];
    for (label, args, branch, setup) in cases {
        remote_case(label, "repo", args, branch, false, setup);
    }
}

#[test]
fn reset_and_no_track_requests_plain_git_refuses_get_its_answer_and_leave_nothing() {
    type Prep = &'static dyn Fn(&Side);
    let claude = common::claude_shape("taken", "{root}/wt");
    let main = common::claude_shape("main", "{root}/wt");
    let cases: Vec<(&str, Prep, Vec<&str>)> = vec![
        (
            "-B of the branch the main worktree has checked out",
            &|_| {},
            main.to_vec(),
        ),
        (
            "-B of a branch a linked worktree has checked out",
            &|s| {
                s.git(&["worktree", "add", "-q", "-b", "taken", "../other", "HEAD"]);
            },
            claude.to_vec(),
        ),
        (
            "-B at a tree, not a commit",
            &|_| {},
            vec![
                "worktree",
                "add",
                "--no-track",
                "-B",
                "t",
                "{root}/wt",
                "HEAD^{tree}",
            ],
        ),
        (
            "--no-track without a new branch",
            &|_| {},
            vec!["worktree", "add", "--no-track", "-d", "{root}/wt", "HEAD"],
        ),
        (
            "-b and -B together",
            &|_| {},
            vec!["worktree", "add", "-b", "x", "-B", "y", "{root}/wt", "HEAD"],
        ),
        (
            "-B with a bad branch name",
            &|_| {},
            vec![
                "worktree",
                "add",
                "--no-track",
                "-B",
                "bad..name",
                "{root}/wt",
                "HEAD",
            ],
        ),
    ];
    for (label, prep, args) in &cases {
        let twin = Twin::new();
        twin.enable();
        prep(&twin.shim);
        prep(&twin.plain);
        twin.assert_refused(args, label);
        twin.assert_same_state("wt", label);
        for b in ["main", "taken"] {
            assert_eq!(
                twin.shim.deep(&twin.shim.root.join("wt"), Some(b)),
                twin.plain.deep(&twin.plain.root.join("wt"), Some(b)),
                "{label}: branch {b}"
            );
        }
        assert_not_ours(&twin.shim, "wt", label);
    }
}

// ---------------------------------------------------------------------------
// A fill step that ends badly (#1012)
// ---------------------------------------------------------------------------

/// Points the shim at a Git that runs `on_fill` (shell, inside the new worktree) before
/// the fill step and is plain Git for everything else. `{git}` is the real Git and
/// `{dir}` a scratch directory. `calls` there records the fill and any forced rewrite.
fn fill_git(side: &Side, on_fill: &str) {
    let d = side.root.join("fill");
    fs::create_dir_all(&d).unwrap();
    let git = common::sh_word(direct_git());
    let on_fill = on_fill
        .replace("{git}", &git)
        .replace("{dir}", &d.display().to_string());
    let script = format!(
        "#!/bin/sh\nd='{d}'\ncase \"$*\" in\n*'checkout-index -z --stdin'*)\n  echo fill >> \"$d/calls\"\n  {on_fill}\n  ;;\n*'checkout-index -f -z --stdin'*) echo rewrite >> \"$d/calls\" ;;\nesac\nexec {git} \"$@\"\n",
        d = d.display(),
    );
    let path = d.join("git.sh");
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(
        side.root.join("shim.conf"),
        format!("real_git = {}\n", path.display()),
    )
    .unwrap();
}

fn fill_calls(side: &Side) -> Vec<String> {
    fs::read_to_string(side.root.join("fill/calls"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Uncommitted edits in the source checkout, so the fill step has tracked files to write
/// beside the fixture's symlink.
fn edit_the_source(side: &Side) {
    fs::write(side.repo().join("sub/big.bin"), vec![9u8; 300_000]).unwrap();
    fs::write(side.repo().join("run.sh"), "#!/bin/sh\necho changed\n").unwrap();
}

/// Whether the volume under `dir` folds letter case.
fn folds_case(dir: &Path) -> bool {
    let probe = tempfile::Builder::new()
        .prefix("CaSeProbe")
        .tempfile_in(dir)
        .unwrap();
    let name = probe.path().file_name().unwrap().to_str().unwrap();
    dir.join(name.to_lowercase()).exists()
}

/// Where a collision test runs: the temporary directory if it folds case, otherwise
/// `/tmp` if that one does (a `TMPDIR` set to a case-sensitive volume). With neither, the
/// temporary directory, where the two names are two files and the tests expect that.
/// Nothing is mounted: disk images belong to the `measure` tier.
fn collision_dir() -> PathBuf {
    let tmp = std::env::temp_dir();
    [tmp.clone(), PathBuf::from("/tmp")]
        .into_iter()
        .find(|dir| folds_case(dir))
        .unwrap_or(tmp)
}

/// Also tracks `Case.txt` and `case.txt`, one file on a volume that folds case.
fn track_a_case_pair(side: &Side) {
    for (name, text) in [("Case.txt", "upper\n"), ("case.txt", "lower\n")] {
        let blob_file = side.root.join("blob");
        fs::write(&blob_file, text).unwrap();
        let oid = side
            .git(&["hash-object", "-w", blob_file.to_str().unwrap()])
            .stdout
            .trim()
            .to_owned();
        let entry = format!("100644,{oid},{name}");
        side.git(&["update-index", "--add", "--cacheinfo", &entry]);
    }
    side.git(&["commit", "-q", "-m", "case pair"]);
    fs::write(side.repo().join("Case.txt"), "upper\n").unwrap();
    edit_the_source(side);
}

/// One creation through the shim in `side`, enabled, with `on_fill` in the fill step.
fn create_with_fill(side: Side, on_fill: &str) -> (Side, PathBuf, Out) {
    side.write_marker(b"enabled\n");
    fill_git(&side, on_fill);
    let wt = side.root.join("wt");
    let out = side.run(
        SHIM,
        &side.repo(),
        &["worktree", "add", "-d", wt.to_str().unwrap(), "HEAD"],
        &[],
    );
    (side, wt, out)
}

/// The creation failed and nothing claims the tree is finished: the operation is
/// pending, both locks stay, there is no marker, a commit is refused and no name was
/// rewritten by force.
fn assert_failed_closed(side: &Side, wt: &Path, out: &Out) {
    assert_eq!(out.code, Some(128), "{}", out.stderr);
    assert!(!side.journal_text().contains("\tfinish\tdone"));
    assert!(!side.op_records().is_empty(), "the operation stays pending");
    let coverage = side.coverage(wt);
    assert!(
        matches!(coverage, Ok(Coverage::Pending { .. })),
        "{coverage:?}"
    );
    let admin = side.common().join("worktrees/wt");
    assert!(admin.join("index.lock").exists(), "the index guard stays");
    assert!(admin.join("locked").exists(), "the worktree lock stays");
    assert!(!admin.join("tadpole-managed").exists());
    assert_eq!(fill_calls(side), ["fill"], "no forced rewrite");
    let commit = collect(
        base_command(direct_git(), wt, &side.home())
            .args(["commit", "-q", "--allow-empty", "-m", "x"])
            .output()
            .unwrap(),
    );
    assert_ne!(commit.code, Some(0), "a commit must be refused");
}

/// The next recovery pass, with a healthy Git.
fn settle(side: &Side) {
    let git = Git::new().scrubbed(side.home());
    CloneBackend::new(std::sync::Arc::new(PathRepoResolver::with_git(git.clone())))
        .with_git(git)
        .recover_repo(&RepoId::new(side.repo().to_string_lossy()))
        .unwrap();
}

fn assert_finished_clean(side: &Side, wt: &Path) {
    assert_eq!(side.coverage(wt).ok(), Some(Coverage::Managed));
    assert!(side.op_records().is_empty());
    assert_eq!(side.git_in(wt, &["status", "--porcelain"]).stdout, "");
}

/// A fill that left nothing torn: it fails, and recovery writes what is missing.
fn fails_then_settles(on_fill: &str) {
    let (side, wt, out) = create_with_fill(Side::new(&edit_the_source), on_fill);
    assert_failed_closed(&side, &wt, &out);
    settle(&side);
    assert_finished_clean(&side, &wt);
}

/// A fill that left `sub/big.bin` cut short: those bytes are kept, and the creation
/// finishes only after the file is removed.
fn fails_and_keeps_the_torn_file(on_fill: &str) {
    let (side, wt, out) = create_with_fill(Side::new(&edit_the_source), on_fill);
    assert_failed_closed(&side, &wt, &out);
    let torn = fs::read(wt.join("sub/big.bin")).unwrap();
    assert!(
        !torn.is_empty() && torn.len() < 300_000,
        "torn at {} bytes",
        torn.len()
    );
    settle(&side);
    assert_eq!(fs::read(wt.join("sub/big.bin")).unwrap(), torn);
    assert!(!side.journal_text().contains("\tfinish\tdone"));
    assert!(!side.op_records().is_empty());

    fs::remove_file(wt.join("sub/big.bin")).unwrap();
    settle(&side);
    assert_finished_clean(&side, &wt);
    assert_eq!(
        fs::read(wt.join("sub/big.bin")).unwrap(),
        vec![7u8; 300_000]
    );
}

#[test]
fn a_fill_step_that_exits_1_without_a_word_fails_the_creation() {
    fails_then_settles("exit 1");
}

#[test]
fn a_fill_step_that_exits_137_without_a_word_fails_the_creation() {
    fails_then_settles("exit 137");
}

#[test]
fn a_fill_step_killed_before_it_writes_fails_the_creation() {
    fails_then_settles("kill -KILL $$");
}

#[test]
fn a_fill_step_killed_after_one_path_fails_the_creation() {
    fails_then_settles(
        "tr '\\0' '\\n' > '{dir}/pending'\n  printf '%s\\0' \"$(head -n 1 '{dir}/pending')\" | {git} \"$@\"\n  kill -KILL $$",
    );
}

#[test]
fn a_fill_step_killed_inside_a_file_fails_the_creation_and_keeps_its_bytes() {
    fails_and_keeps_the_torn_file(
        "tr '\\0' '\\n' > '{dir}/pending'\n  grep -v '^sub/big.bin$' '{dir}/pending' | tr '\\n' '\\0' | {git} \"$@\"\n  {git} cat-file blob HEAD:sub/big.bin | head -c 1000 > sub/big.bin\n  kill -KILL $$",
    );
}

/// The real Git dies by a real signal (SIGXFSZ, from a file size limit) while writing:
/// no invented status or message.
#[test]
fn a_git_killed_by_a_signal_while_writing_fails_the_creation_and_keeps_its_bytes() {
    fails_and_keeps_the_torn_file("ulimit -f 100\n  exec {git} \"$@\"");
}

/// A real refusal of a colliding name says nothing about the paths Git never reached.
/// Where the volume does not fold case there is no refusal, only the death.
#[test]
fn a_fill_step_killed_after_a_case_collision_rewrites_nothing_and_fails() {
    let (side, wt, out) = create_with_fill(
        Side::new_in(&collision_dir(), &track_a_case_pair),
        "tr '\\0' '\\n' > '{dir}/pending'\n  grep -i '^case\\.txt$' '{dir}/pending' | tr '\\n' '\\0' | {git} \"$@\"\n  kill -KILL $$",
    );
    assert_failed_closed(&side, &wt, &out);
    settle(&side);
    if folds_case(&side.root) {
        // Recovery never decides between the two spellings: it stays pending.
        assert!(!side.journal_text().contains("\tfinish\tdone"));
        assert!(!side.op_records().is_empty());
    } else {
        assert_finished_clean(&side, &wt);
    }
}

#[test]
fn a_refusal_git_never_made_followed_by_death_fails_the_creation() {
    let (side, wt, out) = create_with_fill(
        Side::new(&edit_the_source),
        "echo 'run.sh.other already exists, no checkout' >&2\n  kill -KILL $$",
    );
    assert_failed_closed(&side, &wt, &out);
}

#[test]
fn a_fill_step_with_warnings_still_creates_the_worktree() {
    let (side, wt, out) =
        create_with_fill(Side::new(&edit_the_source), "echo 'warning: noise' >&2");
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    assert_finished_clean(&side, &wt);
    assert_eq!(fill_calls(&side), ["fill"]);
}

/// Where the two names are one file Git itself exits 1, and the colliding name is
/// rewritten as plain Git does. Where they are two, nothing is refused.
#[test]
fn a_fill_step_with_a_real_collision_still_creates_the_worktree() {
    let side = Side::new_in(&collision_dir(), &track_a_case_pair);
    let (side, wt, out) = create_with_fill(side, ":");
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    if folds_case(&side.root) {
        assert_eq!(side.coverage(&wt).ok(), Some(Coverage::Managed));
        assert_eq!(fill_calls(&side), ["fill", "rewrite"]);
    } else {
        assert_finished_clean(&side, &wt);
        assert_eq!(fill_calls(&side), ["fill"]);
    }
}
