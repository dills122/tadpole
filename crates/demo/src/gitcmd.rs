//! Plain Git subprocesses for the demo, with a scrubbed environment.
//!
//! The demo never reads or writes the owner's Git configuration: every child
//! gets an empty environment, a scratch `HOME`, no system or global config,
//! and `core.fsmonitor=false` so no file-system monitor daemon is started.
//! Reads of the source repository also set `GIT_OPTIONAL_LOCKS=0`, so they
//! never write its index. `GIT_NO_LAZY_FETCH=1` stops Git from fetching missing
//! objects from a promisor remote into it (the source is also refused up front
//! when it is a partial clone, see `source::inspect`).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::DemoError;

/// A Git runner. Cheap to clone; holds no process state.
#[derive(Debug, Clone)]
pub struct PlainGit {
    home: PathBuf,
}

impl PlainGit {
    /// `home` is a scratch directory that stands in for `HOME`.
    pub fn new(home: impl Into<PathBuf>) -> Self {
        Self { home: home.into() }
    }

    fn command(&self, cwd: &Path, args: &[&str]) -> Command {
        let mut cmd = Command::new("/usr/bin/git");
        cmd.env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("HOME", &self.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            // Never download missing objects into a repository we only read.
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("LC_ALL", "C")
            .current_dir(cwd)
            .arg("-c")
            .arg("core.fsmonitor=false")
            .args(args)
            .stdin(Stdio::null());
        cmd
    }

    /// Runs `git <args>` in `cwd` and returns stdout. A failure carries the
    /// subcommand and Git's trimmed stderr, never file contents.
    pub fn run(&self, cwd: &Path, args: &[&str]) -> Result<String, DemoError> {
        let out = self
            .command(cwd, args)
            .output()
            .map_err(|e| DemoError::Git(format!("cannot run git: {e}")))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let first = stderr.trim().lines().next().unwrap_or("").trim();
            Err(DemoError::Git(format!(
                "git {} failed ({}): {first}",
                args.first().copied().unwrap_or(""),
                out.status
            )))
        }
    }

    /// Like [`PlainGit::run`] but returns raw stdout bytes (for `-z` output).
    pub fn run_bytes(&self, cwd: &Path, args: &[&str]) -> Result<Vec<u8>, DemoError> {
        let out = self
            .command(cwd, args)
            .output()
            .map_err(|e| DemoError::Git(format!("cannot run git: {e}")))?;
        if out.status.success() {
            Ok(out.stdout)
        } else {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let first = stderr.trim().lines().next().unwrap_or("").trim();
            Err(DemoError::Git(format!(
                "git {} failed ({}): {first}",
                args.first().copied().unwrap_or(""),
                out.status
            )))
        }
    }

    /// The exit status only: `true` when Git exits 0.
    pub fn succeeds(&self, cwd: &Path, args: &[&str]) -> bool {
        self.command(cwd, args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
}
