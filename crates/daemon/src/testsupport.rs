//! Test fixtures shared by the daemon's test modules: one scrubbed plain-Git runner, one
//! disposable sandbox with a registry, the worktree shapes the tests build, and one
//! enroller. Test code only (`#[cfg(test)]` at the `mod` line).
//!
//! Plain Git is the oracle, so every call runs `/usr/bin/git` with a cleared environment, a
//! private `HOME`, no global or system config, no prompts and a fixed author.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use tadpole_core::types::{Capability, Support, VolumeId};

use crate::enroll::{EnrollOutcome, Enroller};
use crate::registry::{Registry, RepoRecord};
use crate::test_child::TestChild;

/// Run plain Git in `cwd` with the scrubbed environment and return what it printed.
pub fn try_git(home: impl AsRef<Path>, cwd: &Path, args: &[&str]) -> Output {
    Command::new("/usr/bin/git")
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home.as_ref())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .env("LC_ALL", "C")
        .output()
        .expect("run git")
}

/// Like [`try_git`], but the call must succeed. Returns stdout without the trailing newline.
pub fn git(home: impl AsRef<Path>, cwd: &Path, args: &[&str]) -> String {
    let out = try_git(home, cwd, args);
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim_end().to_owned()
}

/// A disposable directory with an empty `home` and `db` inside it. `root` is the real path
/// (`/var` is a link to `/private/var` on macOS, and Git prints real paths).
pub struct Sandbox {
    pub root: PathBuf,
    _dir: Option<tempfile::TempDir>,
}

impl Sandbox {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("home")).unwrap();
        fs::create_dir_all(root.join("db")).unwrap();
        Sandbox {
            root,
            _dir: Some(dir),
        }
    }

    /// The sandbox at `root` that another process made (a test's child process). Dropping
    /// this one deletes nothing: the process that made it owns it.
    pub fn reopen(root: PathBuf) -> Self {
        Sandbox { root, _dir: None }
    }

    pub fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    pub fn git(&self, cwd: &Path, args: &[&str]) -> String {
        git(self.home(), cwd, args)
    }

    /// The daemon's own Git runner, scrubbed to this sandbox's `home`.
    pub fn scrubbed_git(&self) -> tadpole_core::git::Git {
        tadpole_core::git::Git::new().scrubbed(self.home())
    }

    /// The registry at `<root>/db/registry.db`, opened again on every call.
    pub fn registry(&self) -> Registry {
        Registry::open(&self.root.join("db/registry.db")).unwrap()
    }

    /// A repository `<root>/<name>` with one commit on `main`.
    pub fn repo(&self, name: &str) -> PathBuf {
        self.repo_at(&self.root.join(name))
    }

    /// A repository at `dir` (anywhere, such as on a disk image) with one commit on `main`.
    pub fn repo_at(&self, dir: &Path) -> PathBuf {
        let dir = dir.to_path_buf();
        fs::create_dir_all(&dir).unwrap();
        self.git(&dir, &["init", "-q", "-b", "main"]);
        fs::write(dir.join("README"), "hello\n").unwrap();
        self.git(&dir, &["add", "-A"]);
        self.git(&dir, &["commit", "-q", "-m", "first"]);
        dir
    }

    /// A linked worktree `<root>/<name>` on a new branch, created by plain Git.
    pub fn linked(&self, repo: &Path, name: &str, branch: &str) -> PathBuf {
        self.linked_at(repo, &self.root.join(name), branch)
    }

    /// A linked worktree at `at` on a new branch, created by plain Git.
    pub fn linked_at(&self, repo: &Path, at: &Path, branch: &str) -> PathBuf {
        self.git(
            repo,
            &["worktree", "add", "-q", "-b", branch, at.to_str().unwrap()],
        );
        at.to_path_buf()
    }

    /// A linked worktree `<root>/<rel>` on branch `name` with one commit (`<name>.txt`) that
    /// is not in `main`.
    pub fn unmerged(&self, repo: &Path, rel: &str, name: &str) -> PathBuf {
        let at = self.linked(repo, rel, name);
        fs::write(at.join(format!("{name}.txt")), "work\n").unwrap();
        self.git(&at, &["add", "-A"]);
        self.git(&at, &["commit", "-q", "-m", name]);
        at
    }

    /// A linked worktree `<root>/<rel>` whose branch `name` gained a commit and was merged
    /// into `main`: the one shape that can be ready to remove.
    pub fn merged(&self, repo: &Path, rel: &str, name: &str) -> PathBuf {
        let at = self.unmerged(repo, rel, name);
        self.git(repo, &["merge", "-q", "--no-ff", "-m", name, name]);
        at
    }

    /// A linked worktree `<root>/<rel>` with a commit that is not in `main` and an untracked
    /// file.
    pub fn dirty(&self, repo: &Path, rel: &str, name: &str) -> PathBuf {
        let at = self.unmerged(repo, rel, name);
        fs::write(at.join("notes.txt"), "mine\n").unwrap();
        at
    }

    /// Whether Git itself still lists `wt` as a worktree of `repo`: proves nothing was
    /// removed or pruned behind its back.
    pub fn registered(&self, repo: &Path, wt: &Path) -> bool {
        self.git(repo, &["worktree", "list", "--porcelain"])
            .lines()
            .any(|l| l.strip_prefix("worktree ").map(Path::new) == Some(wt))
    }

    /// A Git that runs `/usr/bin/git`, except for the `sh` `case` `arms` matched against
    /// ` <args> ` first.
    pub fn git_wrapper(&self, arms: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = self.root.join("git-wrapper");
        fs::write(
            &p,
            format!("#!/bin/sh\ncase \" $* \" in\n{arms}\nesac\nexec /usr/bin/git \"$@\"\n"),
        )
        .unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    pub fn commit_file(&self, wt: &Path, file: &str, text: &str) {
        fs::write(wt.join(file), text).unwrap();
        self.git(wt, &["add", "-A"]);
        self.git(wt, &["commit", "-q", "-m", file]);
    }

    /// An enroller with the scrubbed Git runner and a probe like the real one: it reports the
    /// device the path is on, and answers `support` for it.
    pub fn enroller_with(&self, support: fn(&Path) -> Support) -> Enroller {
        Enroller::with_probe(
            self.scrubbed_git(),
            Box::new(move |p| {
                Ok(Capability {
                    volume: VolumeId(fs::metadata(p).unwrap().dev()),
                    support: support(p),
                })
            }),
        )
    }

    /// An enroller that finds every path supported.
    pub fn enroller(&self) -> Enroller {
        self.enroller_with(|_| Support::Supported)
    }

    /// Enroll `path` (or find it already enrolled) and return the repository row.
    pub fn enroll(&self, reg: &mut Registry, path: &Path) -> RepoRecord {
        match self.enroller().enroll(reg, path).expect("enroll") {
            EnrollOutcome::Enrolled { repo, .. } | EnrollOutcome::AlreadyEnrolled { repo, .. } => {
                repo
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    /// Enroll the way the server's handler does: registry, then the `enabled` marker.
    pub fn enroll_enabled(&self, reg: &mut Registry, path: &Path) -> RepoRecord {
        let repo = self.enroll(reg, path);
        crate::marker::write(&repo.common_dir, crate::marker::Marker::Enabled).unwrap();
        repo
    }
}

/// What the shim leaves while it creates `wt` and has not finished: the operation record
/// `<common_dir>/tadpole/ops/<op>` (NUL-separated keys and values), and no marker.
pub fn unfinished_creation(common_dir: &Path, op: &str, wt: &Path) {
    let ops = common_dir.join("tadpole/ops");
    fs::create_dir_all(&ops).unwrap();
    let mut rec = Vec::new();
    for (k, v) in [
        ("worktree", wt.to_str().unwrap()),
        ("staging", "/nonexistent-staging"),
        ("kind", "create"),
    ] {
        rec.extend_from_slice(k.as_bytes());
        rec.push(0);
        rec.extend_from_slice(v.as_bytes());
        rec.push(0);
    }
    fs::write(ops.join(op), rec).unwrap();
}

// ---- a removal caught in the middle (#1014) ---------------------------------------------

/// Set for a test's child process to the sandbox root it works in.
const HELD_REMOVAL_ENV: &str = "TADPOLE_HELD_REMOVAL_ROOT";

/// A deadlock guard only: every wait here is answered by a file or a process ending.
const HELD_LIMIT: Duration = Duration::from_secs(30);

/// In the child started by [`stop_group_during_removal`]: its sandbox and the Git that holds
/// `worktree remove`. `None` in an ordinary run of the child test, which then does nothing.
pub fn held_removal_child() -> Option<(Sandbox, PathBuf)> {
    let root = PathBuf::from(std::env::var_os(HELD_REMOVAL_ENV)?);
    let git = root.join("git-wrapper");
    Some((Sandbox::reopen(root), git))
}

/// Runs `child_test` (which removes through [`held_removal_child`]'s Git) in its own process
/// group, as launchd runs the service; waits until Git is inside `worktree remove`; sends
/// that group `SIGTERM`, which is what launchd does when the job dies; then lets Git go on.
/// Returns once Git has finished. Fails if the signal cut Git off.
pub fn stop_group_during_removal(sb: &Sandbox, child_test: &str) {
    let at = |name: &str| sb.root.join(name);
    let root = sb.root.display();
    sb.git_wrapper(&format!(
        r#"" worktree remove "*)
    echo "$*" >>'{root}/removals-run'
    echo $$ >'{root}/blocked.tmp' && mv '{root}/blocked.tmp' '{root}/blocked'
    n=0
    while [ ! -e '{root}/go' ]; do
        n=$((n + 1))
        if [ "$n" -gt 600 ] || [ -e '{root}/abort' ] || [ ! -d '{root}' ]; then exit 1; fi
        sleep 0.05
    done
    # Git keeps the pipes of the stopped parent, as it would with the real service.
    /usr/bin/git "$@"
    status=$?
    echo $status >'{root}/done.tmp' && mv '{root}/done.tmp' '{root}/done'
    exit $status
    ;;"#
    ));
    // Declared first, so it runs last: nothing is left waiting when an assertion fails.
    let _release = AbortHeldGit(sb.root.clone());
    let mut child = TestChild::spawn(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", child_test, "--test-threads=1", "--nocapture"])
            .env(HELD_REMOVAL_ENV, &sb.root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );
    wait_until("the removal to reach Git", || {
        let ended = child.try_wait().unwrap();
        assert!(
            ended.is_none(),
            "the child ended before `worktree remove`: {ended:?}"
        );
        at("blocked").exists()
    });
    let held = held_pid(&sb.root).expect("the wrapper wrote its pid");

    let group = i32::try_from(child.id()).unwrap();
    // SAFETY: `TestChild` made the still-unreaped child the leader of this group.
    assert_eq!(unsafe { libc::killpg(group, libc::SIGTERM) }, 0);
    let mut stopped = None;
    wait_until("the service stand-in to stop", || {
        stopped = child.try_wait().unwrap();
        stopped.is_some()
    });
    assert_eq!(stopped.unwrap().signal(), Some(libc::SIGTERM));

    fs::write(at("go"), "").unwrap();
    wait_until("Git to finish", || {
        // Read `done` again after the pid check: Git may end between the two.
        let gone = !running(held);
        let done = at("done").exists();
        assert!(
            done || !gone,
            "the removal was cut off: Git died with the stopped process group"
        );
        done
    });
    assert_eq!(fs::read_to_string(at("done")).unwrap().trim(), "0");
}

/// How many times Git was asked to remove a worktree under [`stop_group_during_removal`].
pub fn removals_run(sb: &Sandbox) -> usize {
    fs::read_to_string(sb.root.join("removals-run")).map_or(0, |text| text.lines().count())
}

fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + HELD_LIMIT;
    while !ready() {
        assert!(Instant::now() < deadline, "gave up waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn held_pid(root: &Path) -> Option<i32> {
    fs::read_to_string(root.join("blocked"))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn running(pid: i32) -> bool {
    // SAFETY: signal zero checks that a process exists and sends nothing.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// Tells a still-held Git to give up, and waits for it to be gone.
struct AbortHeldGit(PathBuf);

impl Drop for AbortHeldGit {
    fn drop(&mut self) {
        let _ = fs::write(self.0.join("abort"), "");
        let Some(pid) = held_pid(&self.0) else { return };
        let deadline = Instant::now() + HELD_LIMIT;
        while running(pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
