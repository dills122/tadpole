//! Package-manager layer: detection from the lockfile, the process runner trait, the cleaned
//! environment, node and package-manager versions, and the read-only check.

use std::collections::BTreeSet;
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::Refusal;

pub mod npm;
pub mod yarn_classic;

/// The two package managers Tier B supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PmKind {
    Npm,
    YarnClassic,
}

impl PmKind {
    /// The name used in the key and in the marker.
    pub fn name(self) -> &'static str {
        match self {
            PmKind::Npm => "npm",
            PmKind::YarnClassic => "yarn-classic",
        }
    }

    /// The executable looked up on `PATH`.
    pub fn program(self) -> &'static str {
        match self {
            PmKind::Npm => "npm",
            PmKind::YarnClassic => "yarn",
        }
    }

    /// The file the package manager writes at the **end** of an install (design 4.2, check 2).
    pub fn end_artefact(self) -> &'static str {
        match self {
            PmKind::Npm => ".package-lock.json",
            PmKind::YarnClassic => ".yarn-integrity",
        }
    }

    /// The arguments of the version probe.
    pub fn version_args(self) -> Vec<String> {
        match self {
            PmKind::Npm => vec!["--version".into()],
            PmKind::YarnClassic => yarn_classic::version_args(),
        }
    }

    /// The arguments of the one read-only check command.
    pub fn check_args(self) -> Vec<String> {
        match self {
            PmKind::Npm => npm::check_args(),
            PmKind::YarnClassic => yarn_classic::check_args(),
        }
    }
}

// ---------------------------------------------------------------------------
// detection
// ---------------------------------------------------------------------------

/// What [`detect`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Detection {
    pub kind: PmKind,
    /// The lockfile's file name, for example `package-lock.json`.
    pub lockfile: &'static str,
}

/// Every lockfile name we look for, with what it means. A directory holding more than one of
/// these (of any manager, or `package-lock.json` beside `npm-shrinkwrap.json`) is refused.
const LOCKFILES: [(&str, Lock); 6] = [
    ("package-lock.json", Lock::Npm),
    ("npm-shrinkwrap.json", Lock::Npm),
    ("yarn.lock", Lock::Yarn),
    ("pnpm-lock.yaml", Lock::Other("pnpm")),
    ("bun.lock", Lock::Other("bun")),
    ("bun.lockb", Lock::Other("bun")),
];

#[derive(Clone, Copy)]
enum Lock {
    Npm,
    Yarn,
    Other(&'static str),
}

/// Detects the package manager from the lockfile in `project` (the directory that holds
/// `package.json`). Reads at most the head of `yarn.lock`; runs no process.
///
/// * `package-lock.json` or `npm-shrinkwrap.json` alone: npm.
/// * `yarn.lock` without the berry `__metadata:` header alone: yarn classic.
/// * anything else (none, two or more, berry, pnpm, bun): a [`Refusal`].
pub fn detect(project: &Path) -> Result<Detection, Refusal> {
    let mut found = Vec::new();
    for (name, lock) in LOCKFILES {
        match std::fs::symlink_metadata(project.join(name)) {
            Ok(m) if m.file_type().is_file() => found.push((name, lock)),
            Ok(_) => {
                return Err(Refusal::IoError(format!("{name} is not a regular file")));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(Refusal::IoError(format!("{name}: {e}"))),
        }
    }
    match found.as_slice() {
        [] => Err(Refusal::NoPm),
        [(name, Lock::Npm)] => Ok(Detection {
            kind: PmKind::Npm,
            lockfile: name,
        }),
        [(name, Lock::Yarn)] => {
            let mut head = Vec::new();
            std::fs::File::open(project.join(name))
                .and_then(|f| {
                    f.take(yarn_classic::HEADER_BYTES as u64)
                        .read_to_end(&mut head)
                })
                .map_err(|e| Refusal::IoError(format!("{name}: {e}")))?;
            if yarn_classic::is_berry(&head) {
                Err(Refusal::PmUnsupported("yarn-berry"))
            } else {
                Ok(Detection {
                    kind: PmKind::YarnClassic,
                    lockfile: name,
                })
            }
        }
        [(_, Lock::Other(what))] => Err(Refusal::PmUnsupported(what)),
        _ => Err(Refusal::TwoLockfiles),
    }
}

// ---------------------------------------------------------------------------
// the runner
// ---------------------------------------------------------------------------

/// One process to run. `program` is a bare name; the runner finds it on the command's own
/// `PATH`. `env` is the **entire** environment of the child.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PmCommand {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
}

/// What a finished process left behind. Output is lossy UTF-8 and capped by the runner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PmOutput {
    /// Exit status; `None` when a signal ended it or it was killed at the timeout.
    pub status: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

impl PmOutput {
    /// A success with the given stdout (for stubs).
    pub fn ok(stdout: &str) -> Self {
        PmOutput {
            status: Some(0),
            stdout: stdout.to_string(),
            stderr: String::new(),
            timed_out: false,
        }
    }

    fn succeeded(&self) -> bool {
        self.status == Some(0) && !self.timed_out
    }
}

/// Starts a process. Tests implement it ([`ScriptedRunner`]); the product uses [`SystemRunner`].
/// `Err` of kind `NotFound` means the program is not on the command's `PATH`.
pub trait PmRunner {
    fn run(&self, cmd: &PmCommand) -> io::Result<PmOutput>;
}

/// Replies by exact command line (program and arguments); an unknown command line is
/// `NotFound`. Records every call. Starts no process.
#[derive(Default)]
pub struct ScriptedRunner {
    replies: Mutex<Vec<(Vec<String>, PmOutput)>>,
    calls: Mutex<Vec<PmCommand>>,
}

impl ScriptedRunner {
    pub fn new() -> Self {
        Self::default()
    }

    /// Answers `argv` (program first) with `out`.
    #[must_use]
    pub fn reply(self, argv: &[&str], out: PmOutput) -> Self {
        self.replies
            .lock()
            .unwrap()
            .push((argv.iter().map(|s| s.to_string()).collect(), out));
        self
    }

    /// Every command run so far, in order.
    pub fn calls(&self) -> Vec<PmCommand> {
        self.calls.lock().unwrap().clone()
    }
}

impl PmRunner for ScriptedRunner {
    fn run(&self, cmd: &PmCommand) -> io::Result<PmOutput> {
        self.calls.lock().unwrap().push(cmd.clone());
        let argv: Vec<&str> = std::iter::once(cmd.program.as_str())
            .chain(cmd.args.iter().map(String::as_str))
            .collect();
        let replies = self.replies.lock().unwrap();
        replies
            .iter()
            .find(|(a, _)| a.iter().map(String::as_str).eq(argv.iter().copied()))
            .map(|(_, o)| o.clone())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such program"))
    }
}

/// The finished path of `name` on `path` (a `PATH` string): the first regular file with an
/// execute bit. `name` must be a bare file name.
pub fn resolve_in_path(name: &str, path: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains('/') {
        return None;
    }
    for dir in path.split(':').filter(|d| !d.is_empty()) {
        let candidate = Path::new(dir).join(name);
        if let Ok(m) = std::fs::metadata(&candidate) {
            if m.is_file() && m.permissions().mode() & 0o111 != 0 {
                return Some(candidate);
            }
        }
    }
    None
}

/// Runs a process for real: `env_clear`, only the command's own environment, its own process
/// group, a timeout, capped output.
pub struct SystemRunner {
    pub timeout: Duration,
    /// Bytes kept of each of stdout and stderr; the rest is read and dropped.
    pub max_output: usize,
}

impl Default for SystemRunner {
    fn default() -> Self {
        SystemRunner {
            timeout: Duration::from_secs(120),
            max_output: 8 << 20,
        }
    }
}

impl SystemRunner {
    /// The `Command` this runner would start, without starting it.
    pub fn build_command(&self, cmd: &PmCommand) -> io::Result<Command> {
        let path = cmd
            .env
            .iter()
            .find(|(k, _)| k == "PATH")
            .map_or("", |(_, v)| v.as_str());
        let program = resolve_in_path(&cmd.program, path)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "not found on PATH"))?;
        let mut c = Command::new(program);
        c.args(&cmd.args)
            .current_dir(&cmd.cwd)
            .env_clear()
            .envs(cmd.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        Ok(c)
    }
}

fn drain(mut r: impl Read + Send + 'static, cap: usize) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut buf = [0u8; 16 << 10];
        while let Ok(n) = r.read(&mut buf) {
            if n == 0 {
                break;
            }
            let room = cap.saturating_sub(kept.len());
            kept.extend_from_slice(&buf[..n.min(room)]);
        }
        kept
    })
}

impl PmRunner for SystemRunner {
    fn run(&self, cmd: &PmCommand) -> io::Result<PmOutput> {
        let mut child = self.build_command(cmd)?.spawn()?;
        let out = drain(child.stdout.take().expect("piped"), self.max_output);
        let err = drain(child.stderr.take().expect("piped"), self.max_output);
        let start = Instant::now();
        let (status, timed_out) = loop {
            if let Some(s) = child.try_wait()? {
                break (s.code(), false);
            }
            if start.elapsed() >= self.timeout {
                // Own process group: kill the whole group so no grandchild survives.
                // SAFETY: `kill` with a pgid we created and a valid signal number.
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
                let _ = child.kill();
                let _ = child.wait();
                break (None, true);
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let text = |h: std::thread::JoinHandle<Vec<u8>>| {
            String::from_utf8_lossy(&h.join().unwrap_or_default()).into_owned()
        };
        Ok(PmOutput {
            status,
            stdout: text(out),
            stderr: text(err),
            timed_out,
        })
    }
}

// ---------------------------------------------------------------------------
// the cleaned environment
// ---------------------------------------------------------------------------

/// The whole environment of every package-manager process (design 4.4): `PATH` as given, then
/// a throwaway home, temp, cache and configuration under `scratch` so that no user cache or
/// `.npmrc` is ever opened (C4a), offline, no telemetry, no token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanEnv {
    vars: Vec<(String, String)>,
}

impl CleanEnv {
    /// `path` is the `PATH` the package manager and node are resolved from; `scratch` is a
    /// directory the caller owns (for example under `stage/<op>/`). Nothing is created here.
    pub fn new(path: &str, scratch: &Path) -> Self {
        let s = |rel: &str| scratch.join(rel).to_string_lossy().into_owned();
        let v = |k: &str, val: String| (k.to_string(), val);
        CleanEnv {
            vars: vec![
                v("PATH", path.to_string()),
                v("HOME", s("home")),
                v("TMPDIR", s("tmp")),
                v("XDG_CONFIG_HOME", s("home/.config")),
                v("XDG_CACHE_HOME", s("home/.cache")),
                v("XDG_DATA_HOME", s("home/.local/share")),
                v("XDG_STATE_HOME", s("home/.local/state")),
                v("npm_config_cache", s("cache/npm")),
                v("npm_config_userconfig", s("home/npmrc-user")),
                v("npm_config_globalconfig", s("home/npmrc-global")),
                v("npm_config_offline", "true".into()),
                v("npm_config_update_notifier", "false".into()),
                v("npm_config_audit", "false".into()),
                v("npm_config_fund", "false".into()),
                v("npm_config_ignore_scripts", "true".into()),
                v("YARN_CACHE_FOLDER", s("cache/yarn")),
                v("YARN_IGNORE_SCRIPTS", "true".into()),
                // A committed `.yarnrc` can say `yarn-path "<file>"`; without this yarn hands off to
                // that repo-supplied JS file, even for `yarn --version`. Nothing from the repo may run.
                v("YARN_IGNORE_PATH", "1".into()),
                v("COREPACK_HOME", s("home/corepack")),
                v("COREPACK_ENABLE_NETWORK", "0".into()),
                v("COREPACK_ENABLE_AUTO_PIN", "0".into()),
                v("CI", "1".into()),
                v("NO_COLOR", "1".into()),
                v("DO_NOT_TRACK", "1".into()),
                v("LANG", "en_US.UTF-8".into()),
            ],
        }
    }

    pub fn vars(&self) -> &[(String, String)] {
        &self.vars
    }

    fn command(&self, program: &str, args: Vec<String>, cwd: &Path) -> PmCommand {
        PmCommand {
            program: program.to_string(),
            args,
            cwd: cwd.to_path_buf(),
            env: self.vars.clone(),
        }
    }
}

// ---------------------------------------------------------------------------
// versions and the check
// ---------------------------------------------------------------------------

/// The node and package-manager versions found on `PATH`, as bare `X.Y.Z` strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolVersions {
    pub node: String,
    pub pm: String,
}

/// `X.Y.Z` (and anything after a `-` or `+`, kept) with an optional leading `v`; `None` if the
/// text is not a version. Returns the version without the `v`.
fn parse_version(text: &str) -> Option<String> {
    let t = text.trim();
    let t = t.strip_prefix('v').unwrap_or(t);
    let core = t.split(['-', '+']).next()?;
    let parts: Vec<&str> = core.split('.').collect();
    let ok = parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    ok.then(|| t.to_string())
}

/// Resolves `node` and the package manager from `env`'s `PATH`, in the cleaned environment.
/// Runs two processes: `node --version` and `<pm> --version`, in `cwd`.
pub fn resolve_versions(
    runner: &dyn PmRunner,
    env: &CleanEnv,
    cwd: &Path,
    kind: PmKind,
) -> Result<ToolVersions, Refusal> {
    let version = |program: &str, args: Vec<String>, missing: Refusal, unknown: Refusal| {
        let cmd = env.command(program, args, cwd);
        match runner.run(&cmd) {
            Ok(o) if o.succeeded() => parse_version(&o.stdout).ok_or(unknown),
            Ok(_) => Err(unknown),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Err(missing),
            Err(_) => Err(unknown),
        }
    };
    let node = version(
        "node",
        vec!["--version".into()],
        Refusal::NodeUnknown,
        Refusal::NodeUnknown,
    )?;
    let pm = version(
        kind.program(),
        kind.version_args(),
        Refusal::PmMissingOnPath,
        Refusal::PmVersionUnknown,
    )?;
    if kind == PmKind::YarnClassic && !pm.starts_with("1.") {
        // A lockfile in the classic format with a newer yarn binary: the check command and
        // the tree layout may differ. Never guess.
        return Err(Refusal::PmVersionUnknown);
    }
    Ok(ToolVersions { node, pm })
}

/// The outcome of the read-only check command, reduced to what must be equal between the
/// source at capture and the clone (design 4.4): the exit status and a set of keywords.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckVerdict {
    pub exit: Option<i32>,
    pub flags: BTreeSet<String>,
}

/// Runs the one read-only check command for `kind` in `project`: `npm ls --all --offline` or
/// `yarn check --integrity`. Never an install, never `--dry-run`.
pub fn run_check(
    runner: &dyn PmRunner,
    env: &CleanEnv,
    project: &Path,
    kind: PmKind,
) -> Result<CheckVerdict, Refusal> {
    let cmd = env.command(kind.program(), kind.check_args(), project);
    let out = runner.run(&cmd).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => Refusal::PmMissingOnPath,
        _ => Refusal::IoError(format!("{}: {e}", kind.program())),
    })?;
    Ok(match kind {
        PmKind::Npm => npm::parse_ls(&out),
        PmKind::YarnClassic => yarn_classic::parse_check(&out),
    })
}
