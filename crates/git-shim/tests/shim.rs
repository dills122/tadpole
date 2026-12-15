//! Black-box tests: the built `git` shim against the real Git it pins.
//!
//! Every run happens in a temporary directory with a scrubbed environment and
//! its own HOME. Mutating commands run on twin repositories (same commits,
//! same ids) so the shim's result can be compared with plain Git's, field by
//! field, without touching anything outside the temp directory.

use std::ffi::OsString;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use tempfile::TempDir;

const REAL_GIT: &str = "/usr/bin/git";
const SHIM: &str = env!("CARGO_BIN_EXE_git");

#[derive(Debug, PartialEq, Eq)]
struct Out {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// Runs `program` in `cwd` with a clean, deterministic environment plus
/// `extra`. `path` is the PATH given to the process.
fn run_with(
    program: &str,
    cwd: &Path,
    args: &[&str],
    path: &str,
    extra: &[(&str, &OsString)],
    stdin: Option<&[u8]>,
) -> Out {
    let home = cwd
        .ancestors()
        .find(|p| p.join("home").is_dir())
        .map_or_else(|| cwd.to_path_buf(), |p| p.join("home"));
    let mut cmd = Command::new(program);
    cmd.current_dir(cwd)
        .args(args)
        .env_clear()
        .env("PATH", path)
        .env("HOME", home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        .env("GIT_PAGER", "cat")
        .env("GIT_AUTHOR_NAME", "Shim Test")
        .env("GIT_AUTHOR_EMAIL", "shim@example.invalid")
        .env("GIT_COMMITTER_NAME", "Shim Test")
        .env("GIT_COMMITTER_EMAIL", "shim@example.invalid")
        .env("GIT_AUTHOR_DATE", "1767225600 +0000")
        .env("GIT_COMMITTER_DATE", "1767225600 +0000")
        .env("LC_ALL", "C")
        .env("TZ", "UTC")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    for (k, v) in extra {
        cmd.env(k, v);
    }
    // Git shows a progress meter on a non-terminal stderr once a checkout
    // outlasts this many seconds (2 by default); whether it does depends on
    // machine load. Pinned last so a slow run cannot change what is compared.
    cmd.env("GIT_PROGRESS_DELAY", "3600");
    let mut child = cmd
        .spawn()
        .unwrap_or_else(|e| panic!("spawn {program}: {e}"));
    if let Some(bytes) = stdin {
        child.stdin.take().unwrap().write_all(bytes).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    Out {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

/// One half of a twin: a root directory with `home/` and `repo/`.
struct Side {
    _tmp: TempDir,
    root: PathBuf,
    config: PathBuf,
    head: String,
}

impl Side {
    fn new() -> Side {
        let tmp = tempfile::Builder::new()
            .prefix("shim-test")
            .tempdir()
            .unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        fs::create_dir_all(root.join("home")).unwrap();
        let config = root.join("shim.conf");
        fs::write(&config, format!("real_git = {REAL_GIT}\n")).unwrap();
        let mut side = Side {
            _tmp: tmp,
            root,
            config,
            head: String::new(),
        };
        let repo = side.repo();
        fs::create_dir_all(&repo).unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "commit.gpgsign", "false"],
        ] {
            side.git(&repo, args);
        }
        fs::write(repo.join("a.txt"), "one\n").unwrap();
        fs::create_dir_all(repo.join("sub")).unwrap();
        fs::write(repo.join("sub/b.txt"), "two\n").unwrap();
        side.git(&repo, &["add", "."]);
        side.git(&repo, &["commit", "-q", "-m", "first"]);
        side.git(&repo, &["branch", "existing"]);
        side.head = side
            .git(&repo, &["rev-parse", "HEAD"])
            .stdout
            .trim()
            .to_string();
        side
    }

    fn repo(&self) -> PathBuf {
        self.root.join("repo")
    }

    /// Plain Git, for setup and for the reference side.
    fn git(&self, cwd: &Path, args: &[&str]) -> Out {
        let out = run_with(REAL_GIT, cwd, args, "/usr/bin:/bin", &[], None);
        assert_eq!(out.code, Some(0), "setup {args:?}: {}", out.stderr);
        out
    }

    fn real(&self, cwd: &Path, args: &[&str]) -> Out {
        self.normalize(run_with(REAL_GIT, cwd, args, "/usr/bin:/bin", &[], None))
    }

    fn shim(&self, cwd: &Path, args: &[&str]) -> Out {
        let cfg = self.config.clone().into_os_string();
        self.normalize(run_with(
            SHIM,
            cwd,
            args,
            "/usr/bin:/bin",
            &[("TADPOLE_GIT_SHIM_CONFIG", &cfg)],
            None,
        ))
    }

    fn normalize(&self, out: Out) -> Out {
        let root = self.root.to_string_lossy();
        let fix = |s: String| s.replace(&*root, "<root>");
        Out {
            code: out.code,
            stdout: fix(out.stdout),
            stderr: fix(out.stderr),
        }
    }
}

/// Substitutes `{root}` and `{head}` in an argument template.
fn fill(side: &Side, template: &[&str]) -> Vec<String> {
    template
        .iter()
        .map(|a| {
            a.replace("{root}", &side.root.to_string_lossy())
                .replace("{head}", &side.head)
        })
        .collect()
}

/// Runs `template` through plain Git on one twin and through the shim on the
/// other, both from `cwd_rel` under their repo, and asserts equal exit status,
/// stdout and stderr. Returns the pair for follow-up checks.
fn assert_same(template: &[&str], cwd_rel: &str) -> (Side, Side, Out) {
    let real = Side::new();
    let shim = Side::new();
    assert_eq!(real.head, shim.head, "twin fixtures must have equal ids");
    let a = fill(&real, template);
    let b = fill(&shim, template);
    let a: Vec<&str> = a.iter().map(String::as_str).collect();
    let b: Vec<&str> = b.iter().map(String::as_str).collect();
    let expected = real.real(&real.repo().join(cwd_rel), &a);
    let got = shim.shim(&shim.repo().join(cwd_rel), &b);
    assert_eq!(got, expected, "shim differs from real git for {template:?}");
    (real, shim, expected)
}

/// After a worktree add, both twins must agree on registration and checkout.
fn assert_same_state(real: &Side, shim: &Side, wt: &str) {
    for args in [
        &["worktree", "list", "--porcelain"][..],
        &["branch", "--list"],
        &["status", "--porcelain=v2", "--branch"],
        &["rev-parse", "HEAD"],
        &["ls-files", "-s"],
    ] {
        let a = real.real(&real.root.join(wt), args);
        let b = shim.real(&shim.root.join(wt), args);
        assert_eq!(a, b, "state differs after worktree add: {args:?}");
    }
    let mut a: Vec<String> = fs::read_dir(real.root.join(wt))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    let mut b: Vec<String> = fs::read_dir(shim.root.join(wt))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    a.sort();
    b.sort();
    assert_eq!(a, b, "worktree contents differ");
}

// ---------------------------------------------------------------------------
// Passthrough: output and exit status match real Git
// ---------------------------------------------------------------------------

#[test]
fn bare_git_prints_real_usage_and_status() {
    let (_, _, out) = assert_same(&[], "");
    assert_eq!(out.code, Some(1));
    assert!(out.stdout.contains("usage: git"), "{out:?}");
}

#[test]
fn version_and_help_match() {
    assert_same(&["--version"], "");
    assert_same(&["version"], "");
    assert_same(&["help", "-a"], "");
}

#[test]
fn dash_capital_c_matches_including_repeats_and_relative_paths() {
    assert_same(&["-C", "{root}/repo", "rev-parse", "--show-toplevel"], "");
    assert_same(
        &[
            "-C",
            "{root}",
            "-C",
            "repo",
            "-C",
            "sub",
            "rev-parse",
            "--show-prefix",
        ],
        "",
    );
    // Missing directory: the same error and status.
    let (_, _, out) = assert_same(&["-C", "{root}/nope", "status"], "");
    assert_eq!(out.code, Some(128));
}

#[test]
fn dash_lowercase_c_matches_and_is_repeatable() {
    let (_, _, out) = assert_same(
        &[
            "-c",
            "user.name=Zed",
            "-c",
            "user.name=Yan",
            "config",
            "user.name",
        ],
        "",
    );
    assert_eq!(out.stdout.trim(), "Yan");
    assert_same(&["-c", "core.bogus", "config", "--list"], "");
}

#[test]
fn unknown_global_option_and_unknown_command_match() {
    let (_, _, out) = assert_same(&["--made-up-global", "status"], "");
    assert_eq!(out.code, Some(129));
    let (_, _, out) = assert_same(&["made-up-command"], "");
    assert_eq!(out.code, Some(1));
    assert_same(
        &["--git-dir={root}/repo/.git", "rev-parse", "--git-dir"],
        "",
    );
    assert_same(&["--bare", "status"], "");
}

#[test]
fn failing_commands_keep_their_exit_status() {
    let (_, _, out) = assert_same(&["rev-parse", "--verify", "no-such-ref"], "");
    assert_ne!(out.code, Some(0));
    assert_same(&["checkout", "no-such-branch"], "");
}

/// A pass-through runs the pin as configured, Apple's `/usr/bin/git` launcher
/// included (#630; PERF-1 skips the launcher only for the clone path's own Git
/// calls). Every pass-through below matches plain `/usr/bin/git` byte for byte:
/// stdout, stderr and exit status.
#[test]
fn pass_through_with_the_pin_matches_the_launcher_over_a_command_set() {
    let real = Side::new();
    let shim = Side::new();
    let commands: &[&[&str]] = &[
        &["--version"],
        &["--exec-path"],
        &["status", "--porcelain=v2", "--branch"],
        &["log", "--format=%H %an %s"],
        &["cat-file", "-p", "HEAD"],
        &["rev-parse", "--git-dir", "--show-toplevel"],
        &["config", "--get", "no.such.key"],
        &["rev-parse", "--verify", "no-such-ref"],
        &["diff", "--exit-code", "HEAD~9"],
        &["not-a-git-command"],
    ];
    for args in commands {
        let expected = real.real(&real.repo(), args);
        let got = shim.shim(&shim.repo(), args);
        assert_eq!(got, expected, "shim differs from /usr/bin/git for {args:?}");
    }
}

#[test]
fn working_directory_is_preserved() {
    let (_, _, out) = assert_same(&["rev-parse", "--show-prefix"], "sub");
    assert_eq!(out.stdout.trim(), "sub/");
}

#[test]
fn environment_is_preserved() {
    // Identity comes only from the environment the shim was started with.
    let (_, _, out) = assert_same(&["var", "GIT_AUTHOR_IDENT"], "");
    assert!(out.stdout.starts_with("Shim Test <shim@example.invalid>"));
}

#[test]
fn stdin_is_passed_through() {
    let side = Side::new();
    let cfg = side.config.clone().into_os_string();
    let input = b"piped through\n";
    let real = run_with(
        REAL_GIT,
        &side.repo(),
        &["hash-object", "--stdin"],
        "/usr/bin",
        &[],
        Some(input),
    );
    let got = run_with(
        SHIM,
        &side.repo(),
        &["hash-object", "--stdin"],
        "/usr/bin",
        &[("TADPOLE_GIT_SHIM_CONFIG", &cfg)],
        Some(input),
    );
    assert_eq!(got, real);
    assert_eq!(got.code, Some(0));
}

// ---------------------------------------------------------------------------
// worktree add: with the default seam every form reaches real Git
// ---------------------------------------------------------------------------

#[test]
fn detached_at_an_explicit_commit_matches() {
    let (real, shim, out) = assert_same(
        &[
            "-C",
            "{root}/repo",
            "worktree",
            "add",
            "--detach",
            "{root}/wt",
            "{head}",
        ],
        "",
    );
    assert_eq!(out.code, Some(0));
    assert_same_state(&real, &shim, "wt");
}

#[test]
fn new_branch_at_an_explicit_commit_matches() {
    let (real, shim, out) = assert_same(
        &[
            "-C",
            "{root}/repo",
            "worktree",
            "add",
            "-b",
            "feat",
            "{root}/wt",
            "{head}",
        ],
        "",
    );
    assert_eq!(out.code, Some(0));
    assert_same_state(&real, &shim, "wt");
}

#[test]
fn a_branch_that_exists_fails_exactly_like_real_git() {
    let (real, _, out) = assert_same(
        &[
            "-C",
            "{root}/repo",
            "worktree",
            "add",
            "-b",
            "existing",
            "{root}/wt",
            "{head}",
        ],
        "",
    );
    assert_ne!(out.code, Some(0));
    assert!(!real.root.join("wt").exists());
}

#[test]
fn no_checkout_matches() {
    let (real, shim, out) = assert_same(
        &[
            "-C",
            "{root}/repo",
            "worktree",
            "add",
            "--no-checkout",
            "--detach",
            "{root}/wt",
            "{head}",
        ],
        "",
    );
    assert_eq!(out.code, Some(0));
    assert_same_state(&real, &shim, "wt");
}

#[test]
fn an_unknown_worktree_add_option_matches() {
    let (_, _, out) = assert_same(&["worktree", "add", "--made-up", "{root}/wt", "{head}"], "");
    assert_ne!(out.code, Some(0));
}

#[test]
fn git_progress_meter_timing_cannot_make_a_comparison_differ() {
    // Git prints "Updating files: N%" to a non-terminal stderr once a checkout
    // outlasts GIT_PROGRESS_DELAY (2 s by default), so a slow machine can add
    // stderr to one side only. A delay of 0 forces it on the shim side; the
    // helper must pin the delay so the comparison is load-independent.
    let real = Side::new();
    let shim = Side::new();
    let wt = |s: &Side| s.root.join("wt").to_string_lossy().into_owned();
    let (a, b) = (wt(&real), wt(&shim));
    let expected = real.real(
        &real.repo(),
        &["worktree", "add", "--detach", &a, &real.head],
    );
    let zero = OsString::from("0");
    let cfg = shim.config.clone().into_os_string();
    let got = shim.normalize(run_with(
        SHIM,
        &shim.repo(),
        &["worktree", "add", "--detach", &b, &shim.head],
        "/usr/bin:/bin",
        &[
            ("TADPOLE_GIT_SHIM_CONFIG", &cfg),
            ("GIT_PROGRESS_DELAY", &zero),
        ],
        None,
    ));
    assert_eq!(got, expected);
}

// --- the argument shapes recorded in docs/launcher-check.md ----------------

#[test]
fn orchestrator_shape_matches() {
    let (real, shim, out) = assert_same(
        &[
            "-C",
            "{root}/repo",
            "worktree",
            "add",
            "-b",
            "ao/session-1",
            "{root}/wt",
            "{head}",
        ],
        "",
    );
    assert_eq!(out.code, Some(0));
    assert_same_state(&real, &shim, "wt");
    // Its other shape, checkout of an existing branch.
    let (real, shim, out) = assert_same(
        &[
            "-C",
            "{root}/repo",
            "worktree",
            "add",
            "{root}/wt",
            "existing",
        ],
        "",
    );
    assert_eq!(out.code, Some(0));
    assert_same_state(&real, &shim, "wt");
}

#[test]
fn codex_creation_shape_with_overrides_matches() {
    let (real, shim, out) = assert_same(
        &[
            "-c",
            "safe.bareRepository=explicit",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "worktree",
            "add",
            "--detach",
            "{root}/wt",
            "{head}",
        ],
        "",
    );
    assert_eq!(out.code, Some(0));
    assert_same_state(&real, &shim, "wt");
}

#[test]
fn codex_restore_shape_matches() {
    let (real, shim, out) = assert_same(
        &[
            "-c",
            "core.hooksPath=/dev/null",
            "worktree",
            "add",
            "-d",
            "--no-checkout",
            "{root}/wt",
            "{head}",
        ],
        "",
    );
    assert_eq!(out.code, Some(0));
    assert_same_state(&real, &shim, "wt");
}

#[test]
fn claude_shape_matches() {
    let (real, shim, out) = assert_same(
        &[
            "-c",
            "core.fsmonitor=false",
            "-c",
            "checkout.workers=10",
            "worktree",
            "add",
            "--no-track",
            "-B",
            "worktree-probe",
            "{root}/wt",
            "HEAD^{commit}",
        ],
        "",
    );
    assert_eq!(out.code, Some(0));
    assert_same_state(&real, &shim, "wt");
}

// ---------------------------------------------------------------------------
// Absolute-path bypass, configuration, recursion
// ---------------------------------------------------------------------------

/// A directory holding a copy of the shim named `git`, for use on `PATH`.
fn shim_dir(side: &Side, with_config: bool) -> PathBuf {
    let dir = side.root.join("shimbin");
    fs::create_dir_all(&dir).unwrap();
    let target = dir.join("git");
    fs::copy(SHIM, &target).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
    if with_config {
        fs::write(
            dir.join("git-shim.conf"),
            format!("real_git = {REAL_GIT}\n"),
        )
        .unwrap();
    }
    dir
}

/// A pin target that is not Git: prints a fixed line, so a run that went
/// through the pin (not a fallback to the next `git`) is observable.
fn stub_pin(side: &Side) -> PathBuf {
    let stub = side.root.join("stub-git");
    fs::write(&stub, "#!/bin/sh\necho pinned-stub\n").unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
    stub
}

#[test]
fn an_absolute_path_to_real_git_bypasses_the_shim() {
    let side = Side::new();
    let dir = shim_dir(&side, false);
    fs::write(
        dir.join("git-shim.conf"),
        format!("real_git = {}\n", stub_pin(&side).display()),
    )
    .unwrap();
    let path = format!("{}:/usr/bin:/bin", dir.display());

    let via_path = run_with("git", &side.repo(), &["--version"], &path, &[], None);
    assert_eq!(via_path.code, Some(0), "{via_path:?}");
    assert_eq!(via_path.stdout, "pinned-stub\n", "{via_path:?}");

    let absolute = run_with(REAL_GIT, &side.repo(), &["--version"], &path, &[], None);
    assert_eq!(absolute.code, Some(0), "{absolute:?}");
    assert!(absolute.stdout.starts_with("git version"));
}

/// How the config next to the shim is broken, for the fail-open table.
enum Conf {
    Missing,
    Unreadable,
    Text(&'static str),
    PointsAtMissingFile,
    PointsAtShim,
    PointsAtSymlinkToShim,
    PointsAtDirectory,
}

fn break_config(side: &Side, dir: &Path, how: &Conf) {
    let conf = dir.join("git-shim.conf");
    let shim = dir.join("git");
    match how {
        Conf::Missing => {}
        Conf::Unreadable => {
            fs::write(&conf, format!("real_git = {REAL_GIT}\n")).unwrap();
            fs::set_permissions(&conf, fs::Permissions::from_mode(0o000)).unwrap();
        }
        Conf::Text(text) => fs::write(&conf, text).unwrap(),
        Conf::PointsAtMissingFile => fs::write(&conf, "real_git = /nonexistent/git\n").unwrap(),
        Conf::PointsAtShim => fs::write(&conf, format!("real_git = {}\n", shim.display())).unwrap(),
        Conf::PointsAtSymlinkToShim => {
            let link = side.root.join("link-to-shim");
            std::os::unix::fs::symlink(&shim, &link).unwrap();
            fs::write(&conf, format!("real_git = {}\n", link.display())).unwrap();
        }
        Conf::PointsAtDirectory => fs::write(&conf, "real_git = /usr/bin\n").unwrap(),
    }
}

fn is_root() -> bool {
    unsafe { libc::geteuid() == 0 }
}

#[test]
fn a_lost_or_bad_configuration_fails_open_to_the_next_git_unchanged() {
    let cases: [(&str, Conf); 9] = [
        ("missing", Conf::Missing),
        ("unreadable", Conf::Unreadable),
        ("empty", Conf::Text("")),
        ("no real_git key", Conf::Text("other = 1\n")),
        ("relative pin", Conf::Text("real_git = git\n")),
        ("garbage", Conf::Text("nonsense\n")),
        ("pin missing file", Conf::PointsAtMissingFile),
        ("pin is the shim", Conf::PointsAtShim),
        ("pin is a symlink to the shim", Conf::PointsAtSymlinkToShim),
    ];
    let cases = cases
        .into_iter()
        .chain([("pin is a directory", Conf::PointsAtDirectory)]);
    for (name, how) in cases {
        if matches!(how, Conf::Unreadable) && is_root() {
            continue; // root reads mode 000 files
        }
        let side = Side::new();
        let dir = shim_dir(&side, false);
        break_config(&side, &dir, &how);
        let path = format!("{}:/usr/bin:/bin", dir.display());
        let shim = dir.join("git");
        let shim = shim.to_str().unwrap();

        for args in [
            &["--version"][..],
            &["status", "--porcelain"],
            &["rev-parse", "HEAD"],
            &["log", "-1", "--format=%s"],
            &["not-a-command"],
            &["rev-parse", "--verify", "nope"],
        ] {
            let plain = run_with(REAL_GIT, &side.repo(), args, &path, &[], None);
            let open = run_with(shim, &side.repo(), args, &path, &[], None);
            assert_eq!(open, plain, "{name}: git {args:?}");
        }
        // A failing command keeps its status, and nothing extra is printed.
        let bad = run_with(shim, &side.repo(), &["not-a-command"], &path, &[], None);
        assert_eq!(bad.code, Some(1), "{name}: {bad:?}");
        assert!(!bad.stderr.contains("tadpole"), "{name}: {bad:?}");
    }
}

#[test]
fn fail_open_skips_the_shims_own_directory_and_other_shims_with_the_same_inode() {
    let side = Side::new();
    let dir = shim_dir(&side, false);
    // A second PATH entry that holds a hard link to the same shim, then real git.
    let other = side.root.join("shimbin-link");
    fs::create_dir_all(&other).unwrap();
    fs::hard_link(dir.join("git"), other.join("git")).unwrap();
    // The shim's own directory twice, once spelled through a symlink.
    let alias = side.root.join("shimbin-alias");
    std::os::unix::fs::symlink(&dir, &alias).unwrap();
    let path = format!(
        "{}:{}:{}:/usr/bin:/bin",
        alias.display(),
        other.display(),
        dir.display()
    );
    let out = run_with(
        dir.join("git").to_str().unwrap(),
        &side.repo(),
        &["--version"],
        &path,
        &[],
        None,
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.starts_with("git version"), "{out:?}");
}

#[test]
fn fail_open_with_a_copy_of_the_shim_ahead_of_real_git_still_terminates() {
    // A copy has its own inode, so the fail-open search does not skip it: the
    // two copies run each other until the recursion guard's depth limit. There
    // the copy is recognised by its bytes and the fixed fallback, real Git, runs
    // (audit C F10): the chain ends in Git, not in a refusal.
    let side = Side::new();
    let a = shim_dir(&side, false);
    let b = side.root.join("shimbin-copy");
    fs::create_dir_all(&b).unwrap();
    fs::copy(SHIM, b.join("git")).unwrap();
    fs::set_permissions(b.join("git"), fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", a.display(), b.display());
    let out = run_with(
        a.join("git").to_str().unwrap(),
        &side.repo(),
        &["--version"],
        &path,
        &[],
        None,
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.starts_with("git version"), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
}

/// A `git` that exists and is executable but cannot start: its interpreter is gone.
fn broken_git_dir(side: &Side) -> PathBuf {
    let dir = side.root.join("broken-bin");
    fs::create_dir_all(&dir).unwrap();
    let git = dir.join("git");
    fs::write(&git, "#!/nonexistent/tadpole-interpreter\n").unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

#[test]
fn fail_open_skips_a_candidate_that_cannot_exec_and_runs_the_next_git() {
    let side = Side::new();
    let dir = shim_dir(&side, false);
    let broken = broken_git_dir(&side);
    let path = format!("{}:{}:/usr/bin:/bin", dir.display(), broken.display());
    let shim = dir.join("git");
    let shim = shim.to_str().unwrap();
    for args in [
        &["--version"][..],
        &["rev-parse", "HEAD"],
        &["not-a-command"],
    ] {
        let plain = run_with(REAL_GIT, &side.repo(), args, &path, &[], None);
        let open = run_with(shim, &side.repo(), args, &path, &[], None);
        assert_eq!(open, plain, "git {args:?}");
    }
}

#[test]
fn a_pin_that_cannot_exec_is_skipped_even_when_it_is_also_first_on_path() {
    let side = Side::new();
    let dir = shim_dir(&side, false);
    let broken = broken_git_dir(&side);
    fs::write(
        dir.join("git-shim.conf"),
        format!("real_git = {}\n", broken.join("git").display()),
    )
    .unwrap();
    // The failed pin is the first non-shim git on PATH.
    let path = format!("{}:{}:/usr/bin:/bin", dir.display(), broken.display());
    let shim = dir.join("git");
    let shim = shim.to_str().unwrap();
    let plain = run_with(
        REAL_GIT,
        &side.repo(),
        &["rev-parse", "HEAD"],
        &path,
        &[],
        None,
    );
    let open = run_with(shim, &side.repo(), &["rev-parse", "HEAD"], &path, &[], None);
    assert_eq!(open, plain);
    assert_eq!(open.code, Some(0), "{open:?}");
}

#[test]
fn fail_open_exports_the_recursion_marker_to_the_git_it_runs() {
    let side = Side::new();
    let dir = shim_dir(&side, false);
    let path = format!("{}:/usr/bin:/bin", dir.display());
    let out = run_with(
        dir.join("git").to_str().unwrap(),
        &side.repo(),
        &["-c", "alias.m=!echo marker=$TADPOLE_GIT_SHIM_ACTIVE", "m"],
        &path,
        &[],
        None,
    );
    assert_eq!(out.stdout, "marker=1\n", "{out:?}");
}

#[test]
fn fail_open_with_only_the_shim_on_path_finds_the_fixed_fallback() {
    let side = Side::new();
    let dir = shim_dir(&side, false);
    let path = dir.display().to_string();
    let out = run_with(
        dir.join("git").to_str().unwrap(),
        &side.repo(),
        &["--version"],
        &path,
        &[],
        None,
    );
    // /usr/bin/git is the fixed fallback and is not the shim.
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.starts_with("git version"), "{out:?}");
}

#[test]
fn fail_open_passes_stdin_and_exit_codes_and_dies_by_sigint_like_git() {
    let side = Side::new();
    let dir = shim_dir(&side, false);
    let path = format!("{}:/usr/bin:/bin", dir.display());
    let shim = dir.join("git");
    let shim = shim.to_str().unwrap();
    let input = b"hello from stdin\n";
    let plain = run_with(
        REAL_GIT,
        &side.repo(),
        &["hash-object", "--stdin"],
        &path,
        &[],
        Some(input),
    );
    let open = run_with(
        shim,
        &side.repo(),
        &["hash-object", "--stdin"],
        &path,
        &[],
        Some(input),
    );
    assert_eq!(open, plain);
    assert_eq!(open.code, Some(0));

    // A signal ends the process by that signal, as it does for plain Git:
    // the shim has exec'd away, so nothing of it is left to swallow it.
    // `cat-file --batch` waits on stdin until it is signalled.
    let mut child = Command::new(shim)
        .current_dir(side.repo())
        .args(["cat-file", "--batch"])
        .env_clear()
        .env("PATH", &path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    unsafe { libc::kill(child.id() as i32, libc::SIGINT) };
    // Bounded wait: a runner that starts tests with SIGINT ignored must fail
    // this test, not hang it.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("git did not end on SIGINT within 20s");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    use std::os::unix::process::ExitStatusExt as _;
    assert_eq!(status.signal(), Some(libc::SIGINT), "{status:?}");
}

#[test]
fn the_config_next_to_the_binary_is_used() {
    let side = Side::new();
    let dir = shim_dir(&side, true);
    let path = format!("{}:/usr/bin:/bin", dir.display());
    let out = run_with("git", &side.repo(), &["--version"], &path, &[], None);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.starts_with("git version"));
}

#[test]
fn a_nested_git_call_through_path_does_not_recurse() {
    let side = Side::new();
    let dir = shim_dir(&side, true);
    let path = format!("{}:/usr/bin:/bin", dir.display());
    // The alias runs `git` through PATH, which finds the shim again.
    let out = run_with(
        "git",
        &side.repo(),
        &[
            "-c",
            "alias.again=!git --version && echo marker=$TADPOLE_GIT_SHIM_ACTIVE",
            "again",
        ],
        &path,
        &[],
        None,
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.contains("git version"), "{out:?}");
    // The outer shim marked the git it ran as depth 1.
    assert!(out.stdout.contains("marker=1"), "{out:?}");
}

#[test]
fn a_shim_pinned_to_itself_does_not_loop_and_fails_open() {
    let side = Side::new();
    let dir = shim_dir(&side, false);
    let shim = dir.join("git");
    fs::write(
        dir.join("git-shim.conf"),
        format!("real_git = {}\n", shim.display()),
    )
    .unwrap();
    // Only the shim is on PATH: the fixed fallback is the next Git.
    let out = run_with(
        shim.to_str().unwrap(),
        &side.repo(),
        &["--version"],
        &dir.display().to_string(),
        &[],
        None,
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.starts_with("git version"), "{out:?}");
}

#[test]
fn a_chain_of_distinct_shims_ends_in_real_git_at_the_depth_limit() {
    let side = Side::new();
    let a = shim_dir(&side, false);
    let b = side.root.join("shimbin2");
    fs::create_dir_all(&b).unwrap();
    fs::copy(SHIM, b.join("git")).unwrap();
    fs::set_permissions(b.join("git"), fs::Permissions::from_mode(0o755)).unwrap();
    // a pins b and b pins a, through one shared config path override.
    fs::write(
        a.join("git-shim.conf"),
        format!("real_git = {}\n", b.join("git").display()),
    )
    .unwrap();
    fs::write(
        b.join("git-shim.conf"),
        format!("real_git = {}\n", a.join("git").display()),
    )
    .unwrap();
    // At the depth limit the pin (the other shim) is skipped and the next Git
    // on PATH that is not a shim runs (audit C F10, tenet 2).
    let args = ["rev-parse", "--is-inside-work-tree"];
    let plain = run_with(REAL_GIT, &side.repo(), &args, "/usr/bin", &[], None);
    let out = run_with(
        a.join("git").to_str().unwrap(),
        &side.repo(),
        &args,
        "/usr/bin",
        &[],
        None,
    );
    assert_eq!(out, plain);
}

#[test]
fn a_too_deep_marker_runs_the_pinned_real_git_with_the_next_marker() {
    let side = Side::new();
    let dir = shim_dir(&side, true);
    let path = format!("{}:/usr/bin:/bin", dir.display());
    let deep = OsString::from("16");
    let out = run_with(
        dir.join("git").to_str().unwrap(),
        &side.repo(),
        &["-c", "alias.m=!echo marker=$TADPOLE_GIT_SHIM_ACTIVE", "m"],
        &path,
        &[("TADPOLE_GIT_SHIM_ACTIVE", &deep)],
        None,
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout, "marker=17\n", "{out:?}");
}

#[test]
fn the_hard_depth_limit_escapes_a_recursive_git_wrapper() {
    let side = Side::new();
    let dir = shim_dir(&side, false);
    // A wrapper looks unlike the shim but sends us straight back to it.
    // Fail on a second visit so a regression cannot loop forever.
    let bin = side.root.join("bin");
    fs::create_dir(&bin).unwrap();
    let wrapper = bin.join("git");
    fs::write(
        &wrapper,
        "#!/bin/sh\n[ ! -e visited ] || exit 99\necho \"$TADPOLE_GIT_SHIM_ACTIVE\" > visited\nexec git \"$@\"\n",
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(
        dir.join("git-shim.conf"),
        format!("real_git = {}\n", wrapper.display()),
    )
    .unwrap();
    let path = format!("{}:{}", dir.display(), bin.display());
    let args = ["rev-parse", "HEAD"];
    let out = run_with(
        dir.join("git").to_str().unwrap(),
        &side.repo(),
        &args,
        &path,
        &[("TADPOLE_GIT_SHIM_ACTIVE", &OsString::from("31"))],
        None,
    );
    assert_eq!(
        fs::read_to_string(side.repo().join("visited")).unwrap(),
        "32\n"
    );
    assert_eq!(out, side.real(&side.repo(), &args));
}

// ---------------------------------------------------------------------------
// The environment of everything Git starts (#630)
//
// Plain Git is the oracle: a `!` alias and a hook run through the shim see the
// caller's environment exactly as they do under plain `/usr/bin/git`, plus the
// recursion guard and nothing else. On a Mac with an Xcode.app selected,
// Apple's `/usr/bin/git` launcher adds `SDKROOT`, `CPATH`, `LIBRARY_PATH` and
// `MANPATH`; a shim that skipped the launcher dropped them (#630).
// ---------------------------------------------------------------------------

/// The recursion guard: the one variable the shim adds, under its current name
/// and its pre-rename name (set together for one release, R1).
const GUARD_VARS: [&str; 2] = ["TADPOLE_GIT_SHIM_ACTIVE", "TREEPOOL_GIT_SHIM_ACTIVE"];

/// An alias that prints its whole environment, sorted.
const ENV_ALIAS: [&str; 3] = ["-c", "alias.env-dump=!env | sort", "env-dump"];

/// `text` as sorted `NAME=value` lines without the guard, plus the guard lines.
fn split_guard(text: &str) -> (Vec<String>, Vec<String>) {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    lines.sort();
    lines
        .into_iter()
        .partition(|l| !GUARD_VARS.iter().any(|g| l.starts_with(&format!("{g}="))))
}

/// True on a host where the shim could swap `/usr/bin/git` for the Git behind
/// Apple's launcher (an Xcode.app is selected). Only there can the launcher's
/// variables be lost, so only there must plain Git show them.
fn launcher_is_skippable() -> bool {
    let launcher = Path::new(REAL_GIT);
    tadpole_core::git::launcher::resolve_unverified(launcher) != launcher
}

/// The launcher's variables are in plain Git's environment on a host where
/// they could be lost: proves a comparison below can see the loss at all.
fn assert_sensitive(plain: &[String]) {
    if launcher_is_skippable() {
        assert!(
            plain.iter().any(|l| l.starts_with("SDKROOT=")),
            "plain /usr/bin/git should add SDKROOT here: {plain:?}"
        );
    }
}

/// Runs `program` in `side`'s repository with the same caller environment for
/// plain Git and the shim (the shim's config variable included on both sides,
/// plain Git ignores it), plus `extra`.
fn same_caller(side: &Side, program: &str, args: &[&str], extra: &[(&str, &OsString)]) -> Out {
    let cfg = side.config.clone().into_os_string();
    let mut env = vec![("TADPOLE_GIT_SHIM_CONFIG", &cfg)];
    env.extend_from_slice(extra);
    side.normalize(run_with(
        program,
        &side.repo(),
        args,
        "/usr/bin:/bin",
        &env,
        None,
    ))
}

#[test]
fn an_alias_sees_plain_gits_environment_plus_only_the_guard() {
    let side = Side::new();
    let plain = same_caller(&side, REAL_GIT, &ENV_ALIAS, &[]);
    let shim = same_caller(&side, SHIM, &ENV_ALIAS, &[]);
    assert_eq!(plain.code, Some(0), "{plain:?}");
    assert_eq!((shim.code, &shim.stderr), (plain.code, &plain.stderr));
    let (p, p_guard) = split_guard(&plain.stdout);
    let (s, s_guard) = split_guard(&shim.stdout);
    assert_sensitive(&p);
    assert!(p_guard.is_empty(), "{p_guard:?}");
    assert_eq!(s, p, "the alias environment differs from plain Git's");
    assert_eq!(
        s_guard,
        ["TADPOLE_GIT_SHIM_ACTIVE=1", "TREEPOOL_GIT_SHIM_ACTIVE=1"]
    );
}

#[test]
fn a_hook_sees_plain_gits_environment_plus_only_the_guard() {
    let real = Side::new();
    let shim = Side::new();
    for side in [&real, &shim] {
        let hooks = side.repo().join(".git/hooks");
        fs::create_dir_all(&hooks).unwrap();
        let hook = hooks.join("post-commit");
        fs::write(
            &hook,
            format!(
                "#!/bin/sh\nenv | sort > '{}/hook.env'\n",
                side.root.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let args = ["commit", "-q", "--allow-empty", "-m", "second"];
    let a = same_caller(&real, REAL_GIT, &args, &[]);
    let b = same_caller(&shim, SHIM, &args, &[]);
    assert_eq!(a.code, Some(0), "{a:?}");
    assert_eq!(b, a);
    let read = |side: &Side| {
        let text = fs::read_to_string(side.root.join("hook.env")).unwrap();
        text.replace(&*side.root.to_string_lossy(), "<root>")
    };
    let (p, p_guard) = split_guard(&read(&real));
    let (s, s_guard) = split_guard(&read(&shim));
    assert_sensitive(&p);
    assert!(p_guard.is_empty(), "{p_guard:?}");
    assert_eq!(s, p, "the hook environment differs from plain Git's");
    assert_eq!(
        s_guard,
        ["TADPOLE_GIT_SHIM_ACTIVE=1", "TREEPOOL_GIT_SHIM_ACTIVE=1"]
    );
}

/// A nested shim (a hook or alias calling `git` through `PATH`) passes the
/// environment through the same way, with the guard counted up.
#[test]
fn a_nested_pass_through_keeps_the_environment_and_counts_the_guard() {
    let side = Side::new();
    let one = OsString::from("1");
    let marker = [
        ("TADPOLE_GIT_SHIM_ACTIVE", &one),
        ("TREEPOOL_GIT_SHIM_ACTIVE", &one),
    ];
    let plain = same_caller(&side, REAL_GIT, &ENV_ALIAS, &marker);
    let shim = same_caller(&side, SHIM, &ENV_ALIAS, &marker);
    assert_eq!(plain.code, Some(0), "{plain:?}");
    assert_eq!((shim.code, &shim.stderr), (plain.code, &plain.stderr));
    let (p, p_guard) = split_guard(&plain.stdout);
    let (s, s_guard) = split_guard(&shim.stdout);
    assert_sensitive(&p);
    assert_eq!(s, p, "the nested environment differs from plain Git's");
    assert_eq!(
        p_guard,
        ["TADPOLE_GIT_SHIM_ACTIVE=1", "TREEPOOL_GIT_SHIM_ACTIVE=1"]
    );
    assert_eq!(
        s_guard,
        ["TADPOLE_GIT_SHIM_ACTIVE=2", "TREEPOOL_GIT_SHIM_ACTIVE=2"]
    );
}

/// Fail open (tenet 2): with the configuration lost the shim runs the next Git
/// on `PATH`, and what that Git starts still sees plain Git's environment.
#[test]
fn a_failed_open_shim_still_gives_plain_gits_environment() {
    let side = Side::new();
    let dir = shim_dir(&side, false);
    let path = format!("{}:/usr/bin:/bin", dir.display());
    let plain = run_with(REAL_GIT, &side.repo(), &ENV_ALIAS, &path, &[], None);
    let shim = dir.join("git");
    let open = run_with(
        shim.to_str().unwrap(),
        &side.repo(),
        &ENV_ALIAS,
        &path,
        &[],
        None,
    );
    assert_eq!(plain.code, Some(0), "{plain:?}");
    assert_eq!((open.code, &open.stderr), (plain.code, &plain.stderr));
    let (p, _) = split_guard(&plain.stdout);
    let (s, s_guard) = split_guard(&open.stdout);
    assert_sensitive(&p);
    assert_eq!(s, p, "the fail-open environment differs from plain Git's");
    assert_eq!(
        s_guard,
        ["TADPOLE_GIT_SHIM_ACTIVE=1", "TREEPOOL_GIT_SHIM_ACTIVE=1"]
    );
}
