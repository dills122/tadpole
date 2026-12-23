//! Process runner, environment policy and error type shared by every wrapper.
//!
//! Both modes strip caller-supplied config injection before considering
//! repository selection. Explicit [`Git::env`] overrides still apply last.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Git binary used unless [`Git::program`] says otherwise.
pub const DEFAULT_GIT_PROGRAM: &str = "/usr/bin/git";

/// Variables Git documents as repository-local (`git rev-parse --local-env-vars`,
/// Git 2.50). Includes both repository selectors and config variables.
/// A test compares this list with the pinned Git so a new Git version
/// cannot silently add one.
pub const REPO_ENV_VARS: &[&str] = &[
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_CONFIG",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_PARAMETERS",
    "GIT_DIR",
    "GIT_GRAFT_FILE",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_NO_REPLACE_OBJECTS",
    "GIT_OBJECT_DIRECTORY",
    "GIT_PREFIX",
    "GIT_REPLACE_REF_BASE",
    "GIT_SHALLOW_FILE",
    "GIT_WORK_TREE",
];

/// Git lists the count but not the individual entries. Strip every index
/// without trusting the caller's count or assuming UTF-8 names.
fn is_config_injection(key: &OsStr) -> bool {
    let name = key.as_bytes();
    matches!(
        name,
        b"GIT_CONFIG" | b"GIT_CONFIG_COUNT" | b"GIT_CONFIG_PARAMETERS"
    ) || name.starts_with(b"GIT_CONFIG_KEY_")
        || name.starts_with(b"GIT_CONFIG_VALUE_")
}

/// `PATH` for scrubbed commands: system tools only.
const SCRUBBED_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

/// Longest stderr kept in an error.
const STDERR_LIMIT: usize = 512;

/// Error from a Git wrapper. Holds the subcommand, exit code and a truncated
/// stderr, never file contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitError {
    /// The Git binary could not be started.
    Spawn {
        program: PathBuf,
        kind: io::ErrorKind,
    },
    /// Talking to the child failed (pipes).
    Io {
        context: &'static str,
        kind: io::ErrorKind,
    },
    /// Git ran and exited with a status the wrapper does not accept.
    Failed {
        command: String,
        code: Option<i32>,
        stderr: String,
    },
    /// Git's output did not have the documented shape.
    Parse {
        command: &'static str,
        detail: String,
    },
    /// The wrapper refused the arguments before running anything.
    Refused(&'static str),
}

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Spawn { program, kind } => {
                write!(f, "cannot start {} ({kind})", program.display())
            }
            Self::Io { context, kind } => write!(f, "io error ({kind}) during {context}"),
            Self::Failed {
                command,
                code,
                stderr,
            } => {
                write!(f, "git {command} failed")?;
                if let Some(code) = code {
                    write!(f, " with exit code {code}")?;
                }
                if !stderr.is_empty() {
                    write!(f, ": {stderr}")?;
                }
                Ok(())
            }
            Self::Parse { command, detail } => {
                write!(f, "unexpected output from git {command}: {detail}")
            }
            Self::Refused(why) => write!(f, "refused: {why}"),
        }
    }
}

impl std::error::Error for GitError {}

#[derive(Debug, Clone, PartialEq, Eq)]
enum EnvMode {
    /// Filter the caller's environment.
    Inherit,
    /// Nothing from the caller. `home` replaces `HOME`.
    Scrubbed { home: PathBuf },
}

/// Handle on one pinned Git binary plus the environment policy for its children.
/// Cheap to clone. Holds no process state.
#[derive(Clone)]
pub struct Git {
    program: PathBuf,
    mode: EnvMode,
    honor_repo_env: bool,
    /// Environment treated as "the caller's". `None` means the real process
    /// environment, read when a command is built.
    base_env: Option<Vec<(OsString, OsString)>>,
    extra_env: Vec<(OsString, OsString)>,
    /// Stops every run of this handle. See [`Git::with_cancel`].
    cancel: Option<Arc<AtomicBool>>,
}

// Both environment lists can contain credentials.
impl fmt::Debug for Git {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Git")
            .field("program", &self.program)
            .finish_non_exhaustive()
    }
}

impl Default for Git {
    fn default() -> Self {
        Self::new()
    }
}

impl Git {
    /// `/usr/bin/git`, caller's environment minus repository selection and config injection.
    pub fn new() -> Self {
        Self {
            program: PathBuf::from(DEFAULT_GIT_PROGRAM),
            mode: EnvMode::Inherit,
            honor_repo_env: false,
            base_env: None,
            extra_env: Vec::new(),
            cancel: None,
        }
    }

    /// Pins another Git binary. Use an absolute path.
    #[must_use]
    pub fn program(mut self, program: impl Into<PathBuf>) -> Self {
        self.program = program.into();
        self
    }

    /// Clears the whole caller environment. Children see a fixed `PATH`,
    /// `HOME=home`, no global or system Git config and no system attributes
    /// file. Effective config is then only the repository's own.
    #[must_use]
    pub fn scrubbed(mut self, home: impl Into<PathBuf>) -> Self {
        self.mode = EnvMode::Scrubbed { home: home.into() };
        self
    }

    /// Keep repository selectors such as `GIT_DIR` and `GIT_WORK_TREE` in
    /// either mode. This never restores caller config injection. By default
    /// the working directory selects the repository.
    #[must_use]
    pub fn honor_repo_env(mut self, honor: bool) -> Self {
        self.honor_repo_env = honor;
        self
    }

    /// Sets one variable on every child, after all filtering. Meant for tests
    /// and for callers that must pass an explicit `HOME`.
    #[must_use]
    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.extra_env.push((key.into(), value.into()));
        self
    }

    /// Only explicit overrides survive the caller config scrub. The clone
    /// backend must not overwrite a shim-validated block when forwarding -c.
    pub(crate) fn has_explicit_config_count(&self) -> bool {
        self.extra_env
            .iter()
            .any(|(name, _)| name == "GIT_CONFIG_COUNT")
    }

    /// Replaces the environment treated as the caller's, instead of reading
    /// the process environment. Lets tests prove that caller variables are
    /// ignored without mutating the test process.
    #[must_use]
    pub fn caller_env(
        mut self,
        vars: impl IntoIterator<Item = (impl Into<OsString>, impl Into<OsString>)>,
    ) -> Self {
        self.base_env = Some(
            vars.into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        );
        self
    }

    /// Makes every Git run of this handle (and its clones) stoppable: each
    /// child leads its own process group and the whole group is terminated once
    /// `token` is set, so nothing a cancelled call started outlives it. A call
    /// made after the token is set starts nothing and fails with
    /// `GitError::Io` of kind `Interrupted`. The shim gives its signal token
    /// here, so a SIGTERM stops even the short facts-gathering calls.
    #[must_use]
    pub fn with_cancel(mut self, token: Arc<AtomicBool>) -> Self {
        self.cancel = Some(token);
        self
    }

    /// This handle without its cancel token, for a short read-only look made
    /// while cleaning up after a cancel (a cancelled handle starts nothing).
    /// Everything else (binary, environment) is unchanged.
    #[must_use]
    pub fn without_cancel(&self) -> Self {
        Self {
            cancel: None,
            ..self.clone()
        }
    }

    /// The pinned binary.
    pub fn program_path(&self) -> &Path {
        &self.program
    }

    /// The binary to spawn for this handle: [`Git::program_path`], except that
    /// Apple's `/usr/bin/git` launcher is replaced by the real Git behind it
    /// when that is provably the same Git (see [`super::launcher`]).
    pub fn spawn_path(&self) -> &Path {
        super::launcher::spawn_path(&self.program)
    }

    /// The environment a child gets. Pure: used by `run` and by tests.
    pub(crate) fn child_env(&self) -> Vec<(OsString, OsString)> {
        let base: Vec<(OsString, OsString)> = match &self.base_env {
            Some(vars) => vars.clone(),
            None => std::env::vars_os().collect(),
        };
        let base = base.into_iter().filter(|(k, _)| !is_config_injection(k));
        let mut env: Vec<(OsString, OsString)> = match &self.mode {
            EnvMode::Inherit => base
                .filter(|(k, _)| {
                    self.honor_repo_env || !REPO_ENV_VARS.iter().any(|v| OsStr::new(v) == k)
                })
                .collect(),
            EnvMode::Scrubbed { home } => {
                let mut v: Vec<(OsString, OsString)> = vec![
                    ("PATH".into(), SCRUBBED_PATH.into()),
                    ("HOME".into(), home.clone().into_os_string()),
                    (
                        "XDG_CONFIG_HOME".into(),
                        home.join(".config").into_os_string(),
                    ),
                    ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
                    ("GIT_CONFIG_SYSTEM".into(), "/dev/null".into()),
                    ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
                    ("GIT_ATTR_NOSYSTEM".into(), "1".into()),
                ];
                if self.honor_repo_env {
                    v.extend(
                        base.filter(|(k, _)| REPO_ENV_VARS.iter().any(|r| OsStr::new(r) == k)),
                    );
                }
                v
            }
        };
        env.retain(|(k, _)| k != "GIT_TERMINAL_PROMPT" && k != "LC_ALL");
        env.push(("GIT_TERMINAL_PROMPT".into(), "0".into()));
        env.push(("LC_ALL".into(), "C".into()));
        for (k, v) in &self.extra_env {
            env.retain(|(ek, _)| ek != k);
            env.push((k.clone(), v.clone()));
        }
        env
    }

    /// Runs `git --no-optional-locks <args>` in `cwd`.
    ///
    /// With [`RunOpts::cancel`] or [`Git::with_cancel`] the child leads its own process group. Once the
    /// token is set the whole group gets `SIGTERM` (Git removes its lock files
    /// on it), and after [`CANCEL_GRACE`] anything left gets `SIGKILL`. The
    /// group is signalled even when the child itself exits, so a helper it
    /// started (a filter, a hook) cannot outlive the cancel. A token that is
    /// already set starts nothing. The result then has `cancelled` set.
    /// Without a token (the per-call one wins over the handle's) the child stays in the caller's group and runs to the end.
    pub(crate) fn run(
        &self,
        cwd: &Path,
        args: &[&OsStr],
        opts: RunOpts<'_>,
    ) -> Result<Output, GitError> {
        let cancel = opts.cancel.or(self.cancel.as_deref());
        let cancelled_before_start = || Output {
            code: None,
            cancelled: true,
            stdout: Vec::new(),
            stderr: Vec::new(),
            command: subcommand(args),
        };
        if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
            return Ok(cancelled_before_start());
        }
        let program = if opts.pinned {
            self.program_path()
        } else {
            self.spawn_path()
        };
        let mut cmd = Command::new(program);
        cmd.current_dir(cwd)
            .env_clear()
            .envs(self.child_env())
            .arg("--no-optional-locks")
            .args(args)
            .stdin(if opts.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if cancel.is_some() {
            cmd.process_group(0);
        }
        for (k, v) in opts.extra_env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().map_err(|e| GitError::Spawn {
            program: self.program.clone(),
            kind: e.kind(),
        })?;
        let io_err = |context| {
            move |e: io::Error| GitError::Io {
                context,
                kind: e.kind(),
            }
        };
        let mut stdout_pipe = child.stdout.take();
        let mut stderr_pipe = child.stderr.take();
        let mut stdin_pipe = child.stdin.take();
        // Feed stdin and drain both outputs concurrently: a large path list
        // would otherwise deadlock on a full pipe in either direction. The
        // writer is its own thread so a cancel never waits on a full pipe.
        let (stdout, stderr, write_result, waited) = std::thread::scope(|s| {
            let out = s.spawn(move || {
                let mut buf = Vec::new();
                if let Some(p) = stdout_pipe.as_mut() {
                    p.read_to_end(&mut buf)?;
                }
                io::Result::Ok(buf)
            });
            let err = s.spawn(move || {
                let mut buf = Vec::new();
                if let Some(p) = stderr_pipe.as_mut() {
                    p.read_to_end(&mut buf)?;
                }
                io::Result::Ok(buf)
            });
            let wrote = s.spawn(move || match (stdin_pipe.take(), opts.stdin) {
                (Some(mut pipe), Some(data)) => match pipe.write_all(data) {
                    // Git may exit before reading everything (it decided early).
                    Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
                    other => other,
                },
                _ => Ok(()),
                // Pipe closes when `pipe` drops above.
            });
            let waited = match cancel {
                Some(cancel) => wait_or_cancel(&mut child, cancel),
                None => child.wait().map(Waited::Exited),
            };
            (
                out.join()
                    .unwrap_or_else(|_| Err(io::ErrorKind::Other.into())),
                err.join()
                    .unwrap_or_else(|_| Err(io::ErrorKind::Other.into())),
                wrote
                    .join()
                    .unwrap_or_else(|_| Err(io::ErrorKind::Other.into())),
                waited,
            )
        });
        let status = match waited.map_err(io_err("wait for git"))? {
            Waited::Cancelled => return Ok(cancelled_before_start()),
            Waited::Exited(status) => status,
        };
        write_result.map_err(io_err("write git stdin"))?;
        Ok(Output {
            code: status.code(),
            cancelled: false,
            stdout: stdout.map_err(io_err("read git stdout"))?,
            stderr: stderr.map_err(io_err("read git stderr"))?,
            command: subcommand(args),
        })
    }

    /// Like [`run`](Self::run) but any exit status other than 0 is an error.
    pub(crate) fn run_ok(
        &self,
        cwd: &Path,
        args: &[&OsStr],
        opts: RunOpts<'_>,
    ) -> Result<Vec<u8>, GitError> {
        let out = self.run(cwd, args, opts)?;
        if out.cancelled {
            return Err(GitError::Io {
                context: "git run cancelled",
                kind: io::ErrorKind::Interrupted,
            });
        }
        if out.code == Some(0) {
            Ok(out.stdout)
        } else {
            Err(out.failed())
        }
    }
}

/// How long a cancelled Git group gets to react to `SIGTERM` before `SIGKILL`.
pub(crate) const CANCEL_GRACE: Duration = Duration::from_secs(2);

/// How often a cancellable run looks at its token and its child.
const CANCEL_POLL: Duration = Duration::from_millis(5);

pub(crate) enum Waited {
    Exited(std::process::ExitStatus),
    Cancelled,
}

/// Signals the process group `pgid`. A group that is already gone is fine.
fn signal_group(pgid: u32, signal: libc::c_int) {
    if let Ok(pgid) = libc::pid_t::try_from(pgid) {
        // SAFETY: `killpg` takes plain integers and has no memory effects. The
        // group id is a child this function spawned and has not yet reaped, or
        // one whose members may still be alive, so it cannot name an unrelated
        // group that reused the number.
        unsafe {
            libc::killpg(pgid, signal);
        }
    }
}

/// Waits for `child` (the leader of its own process group) or for `cancel`.
/// On a cancel the whole group is terminated and the child is reaped.
fn wait_or_cancel(child: &mut std::process::Child, cancel: &AtomicBool) -> io::Result<Waited> {
    wait_or_cancel_polling(child, cancel, CANCEL_POLL)
}

/// [`wait_or_cancel`], looking at the child and the token every `poll`.
pub(crate) fn wait_or_cancel_polling(
    child: &mut std::process::Child,
    cancel: &AtomicBool,
    poll: Duration,
) -> io::Result<Waited> {
    let pgid = child.id();
    loop {
        if cancel.load(Ordering::SeqCst) {
            signal_group(pgid, libc::SIGTERM);
            let deadline = Instant::now() + CANCEL_GRACE;
            while child.try_wait()?.is_none() && Instant::now() < deadline {
                std::thread::sleep(CANCEL_POLL);
            }
            // The leader may be gone while a helper it started is not.
            signal_group(pgid, libc::SIGKILL);
            child.wait()?;
            return Ok(Waited::Cancelled);
        }
        if let Some(status) = child.try_wait()? {
            return Ok(Waited::Exited(status));
        }
        std::thread::sleep(poll);
    }
}

/// Per-call options.
#[derive(Default)]
pub(crate) struct RunOpts<'a> {
    pub stdin: Option<&'a [u8]>,
    pub extra_env: &'a [(&'a str, &'a OsStr)],
    /// Set to `true` to stop the run. When present the child runs in its own
    /// process group and a cancel kills the whole group. See [`Git::run`].
    pub cancel: Option<&'a AtomicBool>,
    /// Run [`Git::program_path`] itself, not [`Git::spawn_path`]. For calls that read
    /// worktree content: clean filters see variables that only Apple's launcher sets
    /// (#630), so skipping it can turn an edit into "clean" (#949).
    pub pinned: bool,
}

/// Captured result of one Git run.
pub(crate) struct Output {
    pub code: Option<i32>,
    /// The run was stopped through [`RunOpts::cancel`]; `code` is `None`.
    pub cancelled: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    command: String,
}

impl Output {
    pub fn failed(&self) -> GitError {
        let mut stderr = String::from_utf8_lossy(&self.stderr).trim().to_string();
        if stderr.len() > STDERR_LIMIT {
            let mut cut = STDERR_LIMIT;
            while !stderr.is_char_boundary(cut) {
                cut -= 1;
            }
            stderr.truncate(cut);
            stderr.push_str("...");
        }
        GitError::Failed {
            command: self.command.clone(),
            code: self.code,
            stderr,
        }
    }
}

/// First argument that is not a `-c key=value` pair or an option: the subcommand.
fn subcommand(args: &[&OsStr]) -> String {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if *a == OsStr::new("-c") {
            it.next();
        } else if !a.as_bytes().starts_with(b"-") {
            return a.to_string_lossy().into_owned();
        }
    }
    String::new()
}

/// Rejects revision-like arguments Git would parse as options.
pub(crate) fn check_rev(rev: &str) -> Result<(), GitError> {
    if rev.is_empty() {
        return Err(GitError::Refused("empty revision"));
    }
    if rev.starts_with('-') {
        return Err(GitError::Refused("revision starts with '-'"));
    }
    if rev.contains('\0') {
        return Err(GitError::Refused("revision contains NUL"));
    }
    Ok(())
}

/// Splits NUL-terminated output into fields. A missing final terminator is tolerated.
pub(crate) fn split_nul(bytes: &[u8]) -> Vec<&[u8]> {
    let mut fields: Vec<&[u8]> = bytes.split(|b| *b == 0).collect();
    if fields.last().is_some_and(|f| f.is_empty()) {
        fields.pop();
    }
    fields
}

pub(crate) fn os(bytes: &[u8]) -> &OsStr {
    OsStr::from_bytes(bytes)
}

pub(crate) fn path(bytes: &[u8]) -> PathBuf {
    PathBuf::from(os(bytes))
}

pub(crate) fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub(crate) fn parse_err(command: &'static str, detail: impl Into<String>) -> GitError {
    GitError::Parse {
        command,
        detail: detail.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::testutil::{git_raw, Scratch, TestRepo};
    use super::*;
    use std::fs;

    fn get<'a>(env: &'a [(OsString, OsString)], k: &str) -> Option<&'a OsString> {
        env.iter().find(|(ek, _)| ek == k).map(|(_, v)| v)
    }

    #[test]
    fn default_program_is_the_pinned_system_git() {
        assert_eq!(Git::new().program_path(), Path::new("/usr/bin/git"));
        assert_eq!(DEFAULT_GIT_PROGRAM, "/usr/bin/git");
        assert_eq!(
            Git::new().program("/opt/git/bin/git").program_path(),
            Path::new("/opt/git/bin/git")
        );
    }

    #[test]
    fn repo_env_list_covers_everything_the_pinned_git_reports() {
        let s = Scratch::new("env-list");
        let out = git_raw(&s.home(), s.path(), &["rev-parse", "--local-env-vars"]);
        let missing: Vec<&str> = out.lines().filter(|v| !REPO_ENV_VARS.contains(v)).collect();
        assert!(missing.is_empty(), "REPO_ENV_VARS lacks {missing:?}");
    }

    #[test]
    fn inherit_drops_repo_vars_and_keeps_the_rest() {
        let env = Git::new()
            .caller_env([
                ("GIT_DIR", "/x"),
                ("GIT_WORK_TREE", "/y"),
                ("GIT_INDEX_FILE", "/z"),
                ("GIT_AUTHOR_NAME", "someone"),
                ("PATH", "/custom"),
            ])
            .child_env();
        for v in REPO_ENV_VARS {
            assert!(get(&env, v).is_none(), "{v} leaked");
        }
        assert_eq!(get(&env, "GIT_AUTHOR_NAME"), Some(&"someone".into()));
        assert_eq!(get(&env, "PATH"), Some(&"/custom".into()));
        assert_eq!(get(&env, "GIT_TERMINAL_PROMPT"), Some(&"0".into()));
        assert_eq!(get(&env, "LC_ALL"), Some(&"C".into()));
    }

    #[test]
    fn honor_repo_env_keeps_them_when_asked() {
        let env = Git::new()
            .honor_repo_env(true)
            .caller_env([("GIT_DIR", "/x"), ("GIT_WORK_TREE", "/y")])
            .child_env();
        assert_eq!(get(&env, "GIT_DIR"), Some(&"/x".into()));
        assert_eq!(get(&env, "GIT_WORK_TREE"), Some(&"/y".into()));
    }

    #[test]
    fn scrubbed_clears_the_caller_and_pins_config_sources() {
        let env = Git::new()
            .scrubbed("/tmp/h")
            .caller_env([
                ("GIT_DIR", "/x"),
                ("GIT_AUTHOR_NAME", "someone"),
                ("PATH", "/custom"),
                ("HOME", "/real/home"),
                ("LC_ALL", "de_DE"),
            ])
            .child_env();
        assert_eq!(get(&env, "GIT_DIR"), None);
        assert_eq!(get(&env, "GIT_AUTHOR_NAME"), None);
        assert_eq!(get(&env, "PATH"), Some(&SCRUBBED_PATH.into()));
        assert_eq!(get(&env, "HOME"), Some(&"/tmp/h".into()));
        assert_eq!(get(&env, "GIT_CONFIG_GLOBAL"), Some(&"/dev/null".into()));
        assert_eq!(get(&env, "GIT_CONFIG_NOSYSTEM"), Some(&"1".into()));
        assert_eq!(get(&env, "LC_ALL"), Some(&"C".into()));
        // Honoring repo vars still never lets the rest of the caller through.
        let env = Git::new()
            .scrubbed("/tmp/h")
            .honor_repo_env(true)
            .caller_env([("GIT_DIR", "/x"), ("GIT_AUTHOR_NAME", "someone")])
            .child_env();
        assert_eq!(get(&env, "GIT_DIR"), Some(&"/x".into()));
        assert_eq!(get(&env, "GIT_AUTHOR_NAME"), None);
    }

    #[test]
    fn explicit_env_wins_over_everything() {
        let env = Git::new()
            .caller_env([("HOME", "/caller")])
            .env("HOME", "/explicit")
            .child_env();
        assert_eq!(get(&env, "HOME"), Some(&"/explicit".into()));
        assert_eq!(env.iter().filter(|(k, _)| k == "HOME").count(), 1);
    }

    #[test]
    fn caller_git_dir_and_work_tree_are_ignored_end_to_end() {
        let target = TestRepo::with_commit("env-target");
        let decoy = TestRepo::unborn("env-decoy");
        let hostile = [
            ("GIT_DIR", decoy.dir.join(".git").into_os_string()),
            ("GIT_WORK_TREE", decoy.dir.clone().into_os_string()),
            ("PATH", "/usr/bin:/bin".into()),
        ];
        let g = target.git().caller_env(hostile.clone());
        // The decoy has no commits: following GIT_DIR would find none.
        let head = g.rev_parse(&target.dir, "HEAD").unwrap();
        assert_eq!(head.map(|h| h.as_str().to_string()), Some(target.head()));
        assert_eq!(g.worktree_list(&target.dir).unwrap()[0].path, target.dir);
        assert_eq!(
            g.repo_paths(&target.dir).unwrap().git_dir,
            target.dir.join(".git")
        );
        // When asked, the caller's variables do steer Git.
        let steered = Git::new()
            .scrubbed(target.home())
            .honor_repo_env(true)
            .caller_env(hostile);
        assert_eq!(steered.rev_parse(&target.dir, "HEAD").unwrap(), None);
    }

    #[test]
    fn missing_binary_is_a_spawn_error() {
        let s = Scratch::new("env-nobin");
        let err = Git::new()
            .program("/nonexistent/git")
            .worktree_list(s.path())
            .unwrap_err();
        assert_eq!(
            err,
            GitError::Spawn {
                program: "/nonexistent/git".into(),
                kind: io::ErrorKind::NotFound
            }
        );
    }

    #[test]
    fn failure_errors_name_the_subcommand_and_truncate_stderr() {
        let s = Scratch::new("env-fail");
        let err = s.git().worktree_list(s.path()).unwrap_err();
        let GitError::Failed {
            command,
            code,
            stderr,
        } = &err
        else {
            panic!("expected Failed, got {err:?}");
        };
        assert_eq!(command, "worktree");
        assert_eq!(*code, Some(128));
        assert!(!stderr.is_empty() && stderr.len() <= STDERR_LIMIT + 3);
        assert!(err.to_string().contains("git worktree failed"));

        let long = Output {
            code: Some(1),
            cancelled: false,
            stdout: vec![],
            stderr: "é".repeat(2000).into_bytes(),
            command: "x".into(),
        };
        let GitError::Failed { stderr, .. } = long.failed() else {
            panic!()
        };
        assert!(stderr.len() <= STDERR_LIMIT + 3 && stderr.ends_with("..."));
    }

    #[test]
    fn subcommand_skips_dash_c_pairs() {
        let a = [
            OsStr::new("-c"),
            OsStr::new("a=b"),
            OsStr::new("status"),
            OsStr::new("-z"),
        ];
        assert_eq!(subcommand(&a), "status");
    }

    #[test]
    fn nul_splitting_and_rev_checks() {
        assert_eq!(split_nul(b"a\0b\0"), vec![b"a".as_slice(), b"b"]);
        assert_eq!(split_nul(b"a\0\0"), vec![b"a".as_slice(), b""]);
        assert!(split_nul(b"").is_empty());
        assert!(check_rev("main").is_ok());
        assert!(check_rev("-x").is_err() && check_rev("").is_err());
    }

    // -- cancellation and process groups (item E22) -------------------------

    use std::os::unix::fs::PermissionsExt;
    /// A fake Git: `body` is a shell script; it gets `--no-optional-locks` and
    /// the real arguments, like the real one.
    fn fake_git(dir: &Path, body: &str) -> Git {
        let program = dir.join("fake-git");
        fs::write(&program, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        Git::new().program(program)
    }

    fn alive(pid: i32) -> bool {
        // Signal 0 only checks existence. A zombie still counts as alive, which
        // is what we want: nothing may be left behind.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    fn wait_for_file(path: &Path) -> String {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(t) = fs::read_to_string(path) {
                if t.ends_with('\n') {
                    return t;
                }
            }
            assert!(Instant::now() < end, "{} never appeared", path.display());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Cancels `token` once `pidfile` exists, runs the fake Git and returns the
    /// pids it wrote (child, grandchild).
    fn cancel_run(body: &str, label: &str) -> (Output, Vec<i32>, Duration) {
        let s = Scratch::new(label);
        let git = fake_git(s.path(), body);
        let token = AtomicBool::new(false);
        let pidfile = s.path().join("pids");
        let started = Instant::now();
        let out = std::thread::scope(|sc| {
            sc.spawn(|| {
                wait_for_file(&pidfile);
                token.store(true, Ordering::SeqCst);
            });
            git.run(
                s.path(),
                &[OsStr::new("status")],
                RunOpts {
                    cancel: Some(&token),
                    ..RunOpts::default()
                },
            )
            .unwrap()
        });
        let took = started.elapsed();
        let pids = fs::read_to_string(&pidfile)
            .unwrap()
            .split_whitespace()
            .map(|p| p.parse().unwrap())
            .collect();
        (out, pids, took)
    }

    fn assert_all_gone(pids: &[i32]) {
        let end = Instant::now() + Duration::from_secs(5);
        while pids.iter().any(|p| alive(*p)) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        for p in pids {
            assert!(!alive(*p), "process {p} survived the cancel");
        }
    }

    #[test]
    fn a_cancel_kills_the_child_and_everything_it_started() {
        // The shell is the child; the background sleep is its child. Killing
        // only the direct child would leave the sleep running.
        let (out, pids, _) = cancel_run(
            "sleep 30 &\necho \"$$ $!\" > pids.tmp && mv pids.tmp pids\nwait",
            "cancel-group",
        );
        assert!(out.cancelled && out.code.is_none());
        assert_eq!(pids.len(), 2);
        assert_all_gone(&pids);
    }

    #[test]
    fn a_child_that_ignores_sigterm_is_killed_after_the_grace_period() {
        let (out, pids, took) = cancel_run(
            "trap '' TERM\n(trap '' TERM; exec sleep 30) &\necho \"$$ $!\" > pids.tmp && mv pids.tmp pids\nwait",
            "cancel-stubborn",
        );
        assert!(out.cancelled);
        assert_all_gone(&pids);
        assert!(took < Duration::from_secs(10), "took {took:?}");
    }

    #[test]
    fn a_run_with_a_cancel_token_that_is_never_set_behaves_as_before() {
        let s = Scratch::new("cancel-idle");
        let token = AtomicBool::new(false);
        let out = fake_git(s.path(), "echo out; echo err >&2; exit 3")
            .run(
                s.path(),
                &[OsStr::new("status")],
                RunOpts {
                    cancel: Some(&token),
                    ..RunOpts::default()
                },
            )
            .unwrap();
        assert!(!out.cancelled);
        assert_eq!(out.code, Some(3));
        assert_eq!(out.stdout, b"out\n");
        assert_eq!(out.stderr, b"err\n");
    }

    #[test]
    fn a_cancelled_run_ok_is_an_interrupted_io_error() {
        let s = Scratch::new("cancel-ok");
        let token = AtomicBool::new(true);
        let err = fake_git(s.path(), "sleep 5")
            .run_ok(
                s.path(),
                &[OsStr::new("status")],
                RunOpts {
                    cancel: Some(&token),
                    ..RunOpts::default()
                },
            )
            .unwrap_err();
        assert_eq!(
            err,
            GitError::Io {
                context: "git run cancelled",
                kind: io::ErrorKind::Interrupted
            }
        );
    }

    #[test]
    fn a_run_without_a_token_stays_in_the_callers_process_group() {
        let s = Scratch::new("group-default");
        let out = fake_git(s.path(), "ps -o pgid= -p $$")
            .run(s.path(), &[OsStr::new("status")], RunOpts::default())
            .unwrap();
        let theirs: i32 = text(&out.stdout).trim().parse().unwrap();
        assert_eq!(theirs, unsafe { libc::getpgrp() });
    }

    #[test]
    fn a_run_with_a_token_leads_its_own_process_group() {
        let s = Scratch::new("group-own");
        let token = AtomicBool::new(false);
        let out = fake_git(s.path(), "ps -o pgid= -p $$; echo $$")
            .run(
                s.path(),
                &[OsStr::new("status")],
                RunOpts {
                    cancel: Some(&token),
                    ..RunOpts::default()
                },
            )
            .unwrap();
        let t = text(&out.stdout);
        let mut it = t.split_whitespace().map(|v| v.parse::<i32>().unwrap());
        let (pgid, pid) = (it.next().unwrap(), it.next().unwrap());
        assert_eq!(pgid, pid, "the child must lead its own group");
        assert_ne!(pgid, unsafe { libc::getpgrp() });
    }

    #[test]
    fn a_cancel_on_the_handle_stops_every_run_and_runs_in_a_group() {
        let s = Scratch::new("cancel-handle");
        let token = Arc::new(AtomicBool::new(false));
        let git = fake_git(s.path(), "ps -o pgid= -p $$; echo $$").with_cancel(token.clone());
        let out = git
            .run(s.path(), &[OsStr::new("status")], RunOpts::default())
            .unwrap();
        let t = text(&out.stdout);
        let mut it = t.split_whitespace().map(|v| v.parse::<i32>().unwrap());
        assert_eq!(it.next(), it.next(), "the child must lead its own group");
        token.store(true, Ordering::SeqCst);
        let err = git
            .run_ok(s.path(), &[OsStr::new("status")], RunOpts::default())
            .unwrap_err();
        assert_eq!(
            err,
            GitError::Io {
                context: "git run cancelled",
                kind: io::ErrorKind::Interrupted
            }
        );
    }

    #[test]
    fn a_cancel_on_the_handle_kills_a_running_child_group() {
        let s = Scratch::new("cancel-handle-run");
        let token = Arc::new(AtomicBool::new(false));
        let git = fake_git(
            s.path(),
            "sleep 30 &\necho \"$$ $!\" > pids.tmp && mv pids.tmp pids\nwait",
        )
        .with_cancel(token.clone());
        let pidfile = s.path().join("pids");
        let out = std::thread::scope(|sc| {
            sc.spawn(|| {
                wait_for_file(&pidfile);
                token.store(true, Ordering::SeqCst);
            });
            git.run(s.path(), &[OsStr::new("status")], RunOpts::default())
                .unwrap()
        });
        assert!(out.cancelled);
        let pids: Vec<i32> = fs::read_to_string(&pidfile)
            .unwrap()
            .split_whitespace()
            .map(|p| p.parse().unwrap())
            .collect();
        assert_all_gone(&pids);
    }

    // -- pinned arguments, stdin and cancellation (#848 C1-C8, OC-69) --------

    #[test]
    fn every_call_passes_no_optional_locks_before_caller_arguments() {
        let s = Scratch::new("args-no-locks");
        let out = fake_git(s.path(), r#"for a in "$@"; do echo "$a"; done"#)
            .run(
                s.path(),
                &[OsStr::new("status"), OsStr::new("--short")],
                RunOpts::default(),
            )
            .unwrap();
        assert_eq!(out.code, Some(0));
        assert_eq!(out.stdout, b"--no-optional-locks\nstatus\n--short\n");
    }

    #[test]
    fn run_opts_stdin_reaches_the_child_and_absent_stdin_is_eof() {
        let s = Scratch::new("stdin-data");
        let data = b"hello\n";
        let out = fake_git(s.path(), "cat")
            .run(
                s.path(),
                &[OsStr::new("status")],
                RunOpts {
                    stdin: Some(data),
                    ..RunOpts::default()
                },
            )
            .unwrap();
        assert_eq!(out.code, Some(0));
        assert_eq!(out.stdout, data);

        let out = fake_git(s.path(), "cat; echo eof")
            .run(s.path(), &[OsStr::new("status")], RunOpts::default())
            .unwrap();
        assert_eq!(out.code, Some(0));
        assert_eq!(out.stdout, b"eof\n");
    }

    #[test]
    fn a_child_exiting_before_reading_stdin_is_not_an_error() {
        let s = Scratch::new("stdin-broken-pipe");
        let data = vec![b'x'; 1 << 20];
        let out = fake_git(s.path(), "exit 0")
            .run(
                s.path(),
                &[OsStr::new("status")],
                RunOpts {
                    stdin: Some(&data),
                    ..RunOpts::default()
                },
            )
            .unwrap();
        assert!(!out.cancelled);
        assert_eq!(out.code, Some(0));
        assert!(out.stdout.is_empty());
    }

    #[test]
    fn a_per_call_cancel_token_wins_over_the_handle_token() {
        let s = Scratch::new("cancel-precedence");
        // The per-call token is set: the run starts nothing even though the
        // handle's token is clear.
        let git = fake_git(s.path(), "touch started").with_cancel(Arc::new(AtomicBool::new(false)));
        let call = AtomicBool::new(true);
        let out = git
            .run(
                s.path(),
                &[OsStr::new("status")],
                RunOpts {
                    cancel: Some(&call),
                    ..RunOpts::default()
                },
            )
            .unwrap();
        assert!(out.cancelled && out.code.is_none());
        assert!(!s.path().join("started").exists());
        // The per-call token is clear: the run goes ahead even though the
        // handle's token is set.
        let git =
            fake_git(s.path(), "touch started-two").with_cancel(Arc::new(AtomicBool::new(true)));
        let call = AtomicBool::new(false);
        let out = git
            .run(
                s.path(),
                &[OsStr::new("status")],
                RunOpts {
                    cancel: Some(&call),
                    ..RunOpts::default()
                },
            )
            .unwrap();
        assert!(!out.cancelled);
        assert_eq!(out.code, Some(0));
        assert!(s.path().join("started-two").exists());
    }

    /// Cancels a fake Git once its pid file exists, keeping the scratch dir
    /// for marker files and bounding the wait for the pid file to three
    /// seconds. On timeout the token is still set so the run returns.
    fn cancel_run_bounded(body: &str, label: &str) -> (Scratch, Output, Vec<i32>, Duration) {
        let s = Scratch::new(label);
        let git = fake_git(s.path(), body);
        let token = AtomicBool::new(false);
        let pidfile = s.path().join("pids");
        let started = Instant::now();
        let out = std::thread::scope(|sc| {
            let waiter = sc.spawn(|| {
                let end = Instant::now() + Duration::from_secs(3);
                loop {
                    if let Ok(t) = fs::read_to_string(&pidfile) {
                        if t.ends_with('\n') {
                            token.store(true, Ordering::SeqCst);
                            return true;
                        }
                    }
                    if Instant::now() >= end {
                        token.store(true, Ordering::SeqCst);
                        return false;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
            let out = git
                .run(
                    s.path(),
                    &[OsStr::new("status")],
                    RunOpts {
                        cancel: Some(&token),
                        ..RunOpts::default()
                    },
                )
                .unwrap();
            let appeared = waiter.join().unwrap();
            assert!(appeared, "{} never appeared", pidfile.display());
            out
        });
        let took = started.elapsed();
        let pids = fs::read_to_string(&pidfile)
            .unwrap()
            .split_whitespace()
            .map(|p| p.parse().unwrap())
            .collect();
        (s, out, pids, took)
    }

    #[test]
    fn cancel_sends_sigterm_first_to_the_process_group() {
        let (s, out, pids, took) = cancel_run_bounded(
            "trap 'echo got-term > term; exit 0' TERM\necho \"$$\" > pids.tmp && mv pids.tmp pids\nsleep 30 & wait",
            "cancel-sigterm-first",
        );
        assert!(out.cancelled && out.code.is_none());
        assert_all_gone(&pids);
        assert!(took < Duration::from_secs(3), "took {took:?}");
        assert_eq!(
            fs::read_to_string(s.path().join("term")).unwrap_or_default(),
            "got-term\n",
            "the child's TERM trap did not run before cancellation returned"
        );
    }

    #[test]
    fn cancel_grace_lets_a_term_handler_finish_cleanup() {
        let (s, out, pids, took) = cancel_run_bounded(
            "trap 'sleep 0.5; echo cleaned > cleanup; exit 0' TERM\necho \"$$\" > pids.tmp && mv pids.tmp pids\nsleep 30 & wait",
            "cancel-grace-cleanup",
        );
        assert!(out.cancelled && out.code.is_none());
        assert_all_gone(&pids);
        assert!(took >= Duration::from_millis(400), "took {took:?}");
        assert!(took < Duration::from_secs(3), "took {took:?}");
        assert_eq!(
            fs::read_to_string(s.path().join("cleanup")).unwrap_or_default(),
            "cleaned\n",
            "SIGKILL cut short the child's TERM cleanup"
        );
    }

    #[test]
    fn check_rev_refuses_revisions_containing_nul() {
        assert_eq!(
            check_rev("main\0x"),
            Err(GitError::Refused("revision contains NUL"))
        );
        assert_eq!(
            check_rev("main\0"),
            Err(GitError::Refused("revision contains NUL"))
        );
    }

    #[test]
    fn split_nul_keeps_a_final_field_without_a_trailing_nul() {
        assert_eq!(split_nul(b"a\0b"), vec![b"a".as_slice(), b"b".as_slice()]);
    }

    // -- child environment pins (#848 C9, OC-67) -----------------------------

    /// File the fake Git writes its child environment to.
    const CHILD_ENV_FILE: &str = "child-env.txt";

    /// Pinned name/value pairs a `Scrubbed` child must see.
    fn scrubbed_pins(home: &Path) -> Vec<(String, String)> {
        vec![
            ("PATH".to_string(), SCRUBBED_PATH.to_string()),
            ("HOME".to_string(), home.to_string_lossy().into_owned()),
            (
                "XDG_CONFIG_HOME".to_string(),
                home.join(".config").to_string_lossy().into_owned(),
            ),
            ("GIT_CONFIG_GLOBAL".to_string(), "/dev/null".to_string()),
            ("GIT_CONFIG_SYSTEM".to_string(), "/dev/null".to_string()),
            ("GIT_CONFIG_NOSYSTEM".to_string(), "1".to_string()),
            ("GIT_ATTR_NOSYSTEM".to_string(), "1".to_string()),
            ("GIT_TERMINAL_PROMPT".to_string(), "0".to_string()),
            ("LC_ALL".to_string(), "C".to_string()),
        ]
    }

    /// Runs a fake Git that writes `env` to [`CHILD_ENV_FILE`] and parses the
    /// key/value pairs the real child saw.
    fn captured_child_env(s: &Scratch, git: &Git, label: &str) -> Vec<(String, String)> {
        let out = git
            .run(s.path(), &[OsStr::new("status")], RunOpts::default())
            .unwrap_or_else(|e| panic!("{label}: fake git failed: {e}"));
        assert!(!out.cancelled, "{label}: run was cancelled");
        assert_eq!(
            out.code,
            Some(0),
            "{label}: fake git exited {:?}: {}",
            out.code,
            text(&out.stderr)
        );
        let raw = fs::read_to_string(s.path().join(CHILD_ENV_FILE))
            .unwrap_or_else(|e| panic!("{label}: read child env: {e}"));
        raw.lines()
            .filter_map(|line| line.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// The child saw `key` exactly once and with value `want`.
    fn assert_pinned(env: &[(String, String)], key: &str, want: &str) {
        let seen: Vec<&str> = env
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .collect();
        assert_eq!(
            seen,
            vec![want],
            "{key} must appear exactly once with its pinned value"
        );
    }

    fn assert_all_scrubbed_pins(env: &[(String, String)], home: &Path) {
        for (key, value) in scrubbed_pins(home) {
            assert_pinned(env, &key, &value);
        }
    }

    fn assert_absent(env: &[(String, String)], key: &str) {
        let seen: Vec<&(String, String)> = env.iter().filter(|(k, _)| k == key).collect();
        assert!(seen.is_empty(), "{key} reached the child: {seen:?}");
    }

    #[test]
    fn scrubbed_child_sees_every_pinned_variable_exactly_once() {
        // Includes #848 C9: the real child must see GIT_ATTR_NOSYSTEM=1.
        let s = Scratch::new("env-pins");
        let git = fake_git(s.path(), "/usr/bin/env > child-env.txt").scrubbed(s.home());
        let child = captured_child_env(&s, &git, "scrubbed-pins");
        assert_all_scrubbed_pins(&child, &s.home());
    }

    #[test]
    fn scrubbed_pins_beat_hostile_caller_values() {
        let s = Scratch::new("env-hostile");
        let hostile = [
            ("PATH", "/evil"),
            ("HOME", "/evil"),
            ("XDG_CONFIG_HOME", "/evil"),
            ("GIT_CONFIG_GLOBAL", "/evil"),
            ("GIT_CONFIG_SYSTEM", "/evil"),
            ("GIT_CONFIG_NOSYSTEM", "0"),
            ("GIT_ATTR_NOSYSTEM", "0"),
            ("GIT_TERMINAL_PROMPT", "1"),
            ("LC_ALL", "de_DE"),
        ];
        let git = fake_git(s.path(), "/usr/bin/env > child-env.txt")
            .scrubbed(s.home())
            .caller_env(hostile);
        let child = captured_child_env(&s, &git, "scrubbed-hostile");
        assert_all_scrubbed_pins(&child, &s.home());
    }

    #[test]
    fn scrubbed_child_gets_no_non_pin_caller_variables() {
        let s = Scratch::new("env-no-leak");
        let caller = [
            ("GIT_AUTHOR_NAME", "someone"),
            ("SSH_AUTH_SOCK", "/tmp/agent.sock"),
            ("GIT_SSH_COMMAND", "ssh -o ProxyCommand=evil"),
            ("GIT_EXEC_PATH", "/evil/git-core"),
        ];
        let git = fake_git(s.path(), "/usr/bin/env > child-env.txt")
            .scrubbed(s.home())
            .caller_env(caller);
        let child = captured_child_env(&s, &git, "scrubbed-no-leak");
        for (name, _) in caller {
            assert_absent(&child, name);
        }
        assert_pinned(&child, "PATH", SCRUBBED_PATH);
    }

    fn repo_env_caller_value(var: &str) -> String {
        if var == "GIT_CONFIG_COUNT" {
            "1".to_string()
        } else {
            format!("/caller/{var}")
        }
    }

    fn git_with_repo_env(s: &Scratch) -> Git {
        let mut caller: Vec<(String, String)> = vec![
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("GIT_AUTHOR_NAME".into(), "someone".into()),
            ("GIT_CONFIG_KEY_0".into(), "tadpole.injected".into()),
            ("GIT_CONFIG_VALUE_0".into(), "yes".into()),
            // Even entries beyond GIT_CONFIG_COUNT must be removed.
            ("GIT_CONFIG_KEY_73".into(), "tadpole.extra".into()),
            ("GIT_CONFIG_VALUE_73".into(), "extra".into()),
        ];
        for var in REPO_ENV_VARS {
            caller.push(((*var).into(), repo_env_caller_value(var)));
        }

        fake_git(s.path(), "/usr/bin/env > child-env.txt").caller_env(caller)
    }

    fn assert_repo_env(child: &[(String, String)], honor: bool) {
        for var in REPO_ENV_VARS {
            if honor && !var.starts_with("GIT_CONFIG") {
                assert_pinned(child, var, &repo_env_caller_value(var));
            } else {
                assert_absent(child, var);
            }
        }
        for index in [0, 73] {
            assert_absent(child, &format!("GIT_CONFIG_KEY_{index}"));
            assert_absent(child, &format!("GIT_CONFIG_VALUE_{index}"));
        }
    }

    #[test]
    fn inherit_child_drops_repo_env_and_indexed_config() {
        let s = Scratch::new("env-inherit");
        let child = captured_child_env(&s, &git_with_repo_env(&s), "inherit-dropped");
        assert_repo_env(&child, false);
        assert_pinned(&child, "PATH", "/usr/bin:/bin");
        assert_pinned(&child, "GIT_AUTHOR_NAME", "someone");
    }

    #[test]
    fn inherit_child_honors_repo_selection_without_config() {
        let s = Scratch::new("env-inherit-honor");
        let honored = git_with_repo_env(&s).honor_repo_env(true);
        let child = captured_child_env(&s, &honored, "inherit-honored");
        assert_repo_env(&child, true);
        assert_pinned(&child, "GIT_AUTHOR_NAME", "someone");
    }

    #[test]
    fn scrubbed_child_honors_repo_selection_without_config() {
        let s = Scratch::new("env-scrubbed-honor");
        let git = git_with_repo_env(&s).scrubbed(s.home());
        for honor in [false, true] {
            let git = git.clone().honor_repo_env(honor);
            let child = captured_child_env(&s, &git, "scrubbed-repo");
            assert_repo_env(&child, honor);
            assert_absent(&child, "GIT_AUTHOR_NAME");
            assert_all_scrubbed_pins(&child, &s.home());
        }
    }
}
