use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use super::FixtureError;

/// 2026-01-01T00:00:00Z. Commit `n` is dated `BASE_EPOCH + 60 n`.
const BASE_EPOCH: u64 = 1_767_225_600;
pub(crate) const IDENTITY_NAME: &str = "Treepool Fixture";
pub(crate) const IDENTITY_EMAIL: &str = "fixture@example.invalid";

/// Runs the Git CLI with a clean environment: temporary HOME inside the
/// fixture directory, global and system config disabled, fixed identity and a
/// fixed clock. Cheap to clone; clones share the clock.
#[derive(Clone)]
pub(crate) struct Git {
    home: PathBuf,
    path: OsString,
    tick: Arc<AtomicU64>,
}

impl Git {
    pub fn new(home: &Path, start_tick: u64) -> Self {
        Self {
            home: home.to_path_buf(),
            path: std::env::var_os("PATH").unwrap_or_default(),
            tick: Arc::new(AtomicU64::new(start_tick)),
        }
    }

    pub fn tick(&self) -> u64 {
        self.tick.load(Ordering::SeqCst)
    }

    fn command(&self, cwd: &Path) -> Command {
        let stamp = format!("{} +0000", BASE_EPOCH + 60 * self.tick());
        let mut c = Command::new("git");
        c.current_dir(cwd)
            .env_clear()
            .env("PATH", &self.path)
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_AUTHOR_NAME", IDENTITY_NAME)
            .env("GIT_AUTHOR_EMAIL", IDENTITY_EMAIL)
            .env("GIT_COMMITTER_NAME", IDENTITY_NAME)
            .env("GIT_COMMITTER_EMAIL", IDENTITY_EMAIL)
            .env("GIT_AUTHOR_DATE", &stamp)
            .env("GIT_COMMITTER_DATE", &stamp)
            .env("LC_ALL", "C")
            .env("TZ", "UTC");
        c
    }

    /// Runs `git <args>` in `cwd`; returns trimmed stdout.
    pub fn run(&self, cwd: &Path, args: &[&str]) -> Result<String, FixtureError> {
        let out = self.command(cwd).args(args).output().map_err(|e| {
            FixtureError::Io(format!("spawn git {}", args.first().unwrap_or(&"")), e)
        })?;
        if !out.status.success() {
            let mut stderr = String::from_utf8_lossy(&out.stderr).into_owned();
            stderr.truncate(400);
            return Err(FixtureError::Git {
                args: args.join(" "),
                status: out.status.to_string(),
                stderr,
            });
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// `git add -A` then one commit at the current tick, then advance the clock.
    pub fn commit_all(&self, cwd: &Path, message: &str) -> Result<String, FixtureError> {
        self.run(cwd, &["add", "-A"])?;
        self.run(cwd, &["commit", "-q", "--no-gpg-sign", "-m", message])?;
        self.bump();
        self.run(cwd, &["rev-parse", "HEAD"])
    }

    pub fn bump(&self) {
        self.tick.fetch_add(1, Ordering::SeqCst);
    }

    pub fn init(&self, repo: &Path) -> Result<(), FixtureError> {
        let template = self.home.join("empty-template");
        std::fs::create_dir_all(&template)
            .map_err(|e| FixtureError::Io("create template dir".into(), e))?;
        std::fs::create_dir_all(repo).map_err(|e| FixtureError::Io("create repo dir".into(), e))?;
        let template_arg = format!("--template={}", template.display());
        self.run(repo, &["init", "-q", "-b", "main", &template_arg])?;
        Ok(())
    }
}
