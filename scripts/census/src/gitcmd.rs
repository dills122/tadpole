//! Minimal read-only Git runner for the census. Errors never carry stderr or
//! paths: only the subcommand and the exit code, so nothing private can leak
//! into a log.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const GIT: &str = "/usr/bin/git";

/// Environment policy of every child.
#[derive(Debug, Clone, Default)]
pub struct Env {
    /// `Some(home)`: no global or system config, `HOME=home` (fixtures).
    /// `None`: the caller's own config, as the real tool would see it.
    pub scrub_home: Option<PathBuf>,
}

/// Failure of one Git invocation. Display shows the subcommand and exit code only.
#[derive(Debug)]
pub struct GitFailure {
    pub sub: String,
    pub code: Option<i32>,
}

impl std::fmt::Display for GitFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "git {} failed (exit {:?})", self.sub, self.code)
    }
}

impl std::error::Error for GitFailure {}

impl Env {
    pub fn command(&self, cwd: &Path) -> Command {
        let mut c = Command::new(GIT);
        c.current_dir(cwd)
            // Read-only: never take optional locks (no opportunistic index refresh).
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C")
            .stdin(Stdio::null());
        for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            c.env_remove(v);
        }
        if let Some(home) = &self.scrub_home {
            c.env("HOME", home)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_SYSTEM", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "T")
                .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
                .env("GIT_COMMITTER_NAME", "T")
                .env("GIT_COMMITTER_EMAIL", "t@example.invalid");
        }
        c
    }

    /// Runs `git <args>` in `cwd` and returns stdout.
    pub fn out(&self, cwd: &Path, args: &[&str]) -> Result<Vec<u8>, GitFailure> {
        let out = self
            .command(cwd)
            .args(args)
            .stderr(Stdio::null())
            .output()
            .map_err(|_| GitFailure {
                sub: args.first().copied().unwrap_or("").to_string(),
                code: None,
            })?;
        if out.status.success() {
            Ok(out.stdout)
        } else {
            Err(GitFailure {
                sub: args.first().copied().unwrap_or("").to_string(),
                code: out.status.code(),
            })
        }
    }
}

/// Splits NUL-terminated records, dropping the empty tail.
pub fn split_nul(buf: &[u8]) -> Vec<&[u8]> {
    buf.split(|b| *b == 0).filter(|r| !r.is_empty()).collect()
}
