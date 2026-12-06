//! Process runner, environment policy and error type shared by every wrapper.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Git binary used unless [`Git::program`] says otherwise.
pub const DEFAULT_GIT_PROGRAM: &str = "/usr/bin/git";

/// Variables Git documents as repository-local (`git rev-parse --local-env-vars`,
/// Git 2.50). Dropped from the child environment unless
/// [`Git::honor_repo_env`] is set. A test compares this list with the pinned
/// Git so a new Git version cannot silently add one.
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
    /// Caller's environment minus repository-selecting variables.
    Inherit,
    /// Nothing from the caller. `home` replaces `HOME`.
    Scrubbed { home: PathBuf },
}

/// Handle on one pinned Git binary plus the environment policy for its children.
/// Cheap to clone. Holds no process state.
#[derive(Debug, Clone)]
pub struct Git {
    program: PathBuf,
    mode: EnvMode,
    honor_repo_env: bool,
    /// Environment treated as "the caller's". `None` means the real process
    /// environment, read when a command is built.
    base_env: Option<Vec<(OsString, OsString)>>,
    extra_env: Vec<(OsString, OsString)>,
}

impl Default for Git {
    fn default() -> Self {
        Self::new()
    }
}

impl Git {
    /// `/usr/bin/git`, caller's environment minus repository-selecting variables.
    pub fn new() -> Self {
        Self {
            program: PathBuf::from(DEFAULT_GIT_PROGRAM),
            mode: EnvMode::Inherit,
            honor_repo_env: false,
            base_env: None,
            extra_env: Vec::new(),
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

    /// Keep `GIT_DIR`, `GIT_WORK_TREE` and the rest of [`REPO_ENV_VARS`] from
    /// the caller's environment. Off by default: callers name the repository
    /// with the working directory argument.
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

    /// The pinned binary.
    pub fn program_path(&self) -> &Path {
        &self.program
    }

    /// The environment a child gets. Pure: used by `run` and by tests.
    pub(crate) fn child_env(&self) -> Vec<(OsString, OsString)> {
        let base: Vec<(OsString, OsString)> = match &self.base_env {
            Some(vars) => vars.clone(),
            None => std::env::vars_os().collect(),
        };
        let mut env: Vec<(OsString, OsString)> = match &self.mode {
            EnvMode::Inherit => base
                .into_iter()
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
                        base.into_iter()
                            .filter(|(k, _)| REPO_ENV_VARS.iter().any(|r| OsStr::new(r) == k)),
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
    pub(crate) fn run(
        &self,
        cwd: &Path,
        args: &[&OsStr],
        opts: RunOpts<'_>,
    ) -> Result<Output, GitError> {
        let mut cmd = Command::new(&self.program);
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
        // would otherwise deadlock on a full pipe in either direction.
        let (stdout, stderr, write_result) = std::thread::scope(|s| {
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
            let wrote = match (stdin_pipe.take(), opts.stdin) {
                (Some(mut pipe), Some(data)) => match pipe.write_all(data) {
                    // Git may exit before reading everything (it decided early).
                    Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
                    other => other,
                },
                _ => Ok(()),
            };
            // Pipe closes when `pipe` drops above.
            (
                out.join()
                    .unwrap_or_else(|_| Err(io::ErrorKind::Other.into())),
                err.join()
                    .unwrap_or_else(|_| Err(io::ErrorKind::Other.into())),
                wrote,
            )
        });
        let status = child.wait().map_err(io_err("wait for git"))?;
        write_result.map_err(io_err("write git stdin"))?;
        Ok(Output {
            code: status.code(),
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
        if out.code == Some(0) {
            Ok(out.stdout)
        } else {
            Err(out.failed())
        }
    }
}

/// Per-call options.
#[derive(Default)]
pub(crate) struct RunOpts<'a> {
    pub stdin: Option<&'a [u8]>,
    pub extra_env: &'a [(&'a str, &'a OsStr)],
}

/// Captured result of one Git run.
pub(crate) struct Output {
    pub code: Option<i32>,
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
}
