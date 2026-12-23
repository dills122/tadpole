use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use super::FixtureError;

/// 2026-01-01T00:00:00Z. Commit `n` is dated `BASE_EPOCH + 60 n`.
const BASE_EPOCH: u64 = 1_767_225_600;
pub(crate) const IDENTITY_NAME: &str = "Tadpole Fixture";
pub(crate) const IDENTITY_EMAIL: &str = "fixture@example.invalid";

/// Start a fixture command with no inherited environment or user Git config.
/// Some probes deliberately use Git's own clock and locale. Use [`dated_git`]
/// when the two sides need identical commits.
pub fn pinned_git(
    program: impl AsRef<OsStr>,
    cwd: &Path,
    home: &Path,
    path: impl AsRef<OsStr>,
    (name, email): (&str, &str),
) -> Command {
    let mut cmd = Command::new(program);
    cmd.current_dir(cwd)
        .env_clear()
        .env("PATH", path)
        .env("HOME", home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", name)
        .env("GIT_AUTHOR_EMAIL", email)
        .env("GIT_COMMITTER_NAME", name)
        .env("GIT_COMMITTER_EMAIL", email);
    cmd
}

/// A noninteractive [`pinned_git`] command in the C locale, with author and
/// committer dates set to `tick` minutes after 2026-01-01T00:00:00Z.
pub fn dated_git(
    program: impl AsRef<OsStr>,
    cwd: &Path,
    home: &Path,
    path: impl AsRef<OsStr>,
    identity: (&str, &str),
    tick: u64,
) -> Command {
    let stamp = format!("{} +0000", BASE_EPOCH + 60 * tick);
    let mut cmd = pinned_git(program, cwd, home, path, identity);
    cmd.env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_DATE", &stamp)
        .env("GIT_COMMITTER_DATE", &stamp)
        .env("LC_ALL", "C")
        .env("TZ", "UTC");
    cmd
}

/// The `git` fixtures run: the first one on `path` that is not an installed
/// Tadpole shim. Apple's launcher is replaced by the Git behind it, as core
/// does for its own calls, so each fixture command does not also pay for an
/// `xcodebuild` check. A user-chosen Git and `DEVELOPER_DIR` are honoured.
fn plain_git_on(path: &OsStr) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute() && !dir.join("git-shim.conf").exists())
        .map(|dir| dir.join("git"))
        .find(|git| {
            std::fs::metadata(git).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
        .map_or_else(
            || PathBuf::from("git"),
            |git| tadpole_core::git::launcher::spawn_path(&git).to_path_buf(),
        )
}

/// [`plain_git_on`] the process `PATH`, resolved once per process.
fn plain_git() -> &'static Path {
    static GIT: OnceLock<PathBuf> = OnceLock::new();
    GIT.get_or_init(|| plain_git_on(&std::env::var_os("PATH").unwrap_or_default()))
}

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
        let mut c = dated_git(
            plain_git(),
            cwd,
            &self.home,
            &self.path,
            (IDENTITY_NAME, IDENTITY_EMAIL),
            self.tick(),
        );
        c.env("XDG_CONFIG_HOME", self.home.join(".config"));
        c
    }

    /// Runs `git <args>` in `cwd`; returns trimmed stdout.
    pub fn run(&self, cwd: &Path, args: &[&str]) -> Result<String, FixtureError> {
        let out = self.command(cwd).args(args).output().map_err(|e| {
            FixtureError::Io(format!("spawn git {}", args.first().unwrap_or(&"")), e)
        })?;
        if !out.status.success() {
            let mut stderr = String::from_utf8_lossy(&out.stderr).into_owned();
            truncate_on_char_boundary(&mut stderr, 400);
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

/// Cuts `s` to at most `max` bytes without splitting a multibyte character.
fn truncate_on_char_boundary(s: &mut String, max: usize) {
    if s.len() <= max {
        return;
    }
    let cut = (0..=max)
        .rev()
        .find(|&i| s.is_char_boundary(i))
        .unwrap_or(0);
    s.truncate(cut);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_git(dir: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir).unwrap();
        let git = dir.join("git");
        std::fs::write(&git, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
        git
    }

    fn path_of(dirs: &[&Path]) -> OsString {
        std::env::join_paths(dirs).unwrap()
    }

    #[test]
    fn fixtures_skip_an_installed_tadpole_shim_and_keep_a_chosen_git() {
        let dir = crate::fixtures::ScratchDir::new("plain-git").unwrap();
        let shim = dir.path().join("shimbin");
        fake_git(&shim);
        std::fs::write(shim.join("git-shim.conf"), "real_git = /usr/bin/git\n").unwrap();
        let chosen = fake_git(&dir.path().join("homebrew"));
        let path = path_of(&[&shim, chosen.parent().unwrap(), Path::new("/usr/bin")]);
        assert_eq!(plain_git_on(&path), chosen);
    }

    #[test]
    fn fixtures_skip_apples_launcher_as_the_core_resolver_does() {
        let resolved = tadpole_core::git::launcher::default_git();
        assert_eq!(plain_git_on(OsStr::new("/usr/bin:/bin")), resolved);
    }

    #[test]
    fn fixtures_fall_back_to_the_bare_name_without_a_usable_git() {
        let dir = crate::fixtures::ScratchDir::new("plain-git-none").unwrap();
        std::fs::write(dir.path().join("git"), "not executable").unwrap();
        let path = path_of(&[Path::new("relative"), dir.path()]);
        assert_eq!(plain_git_on(&path), PathBuf::from("git"));
    }

    #[test]
    fn truncation_never_splits_a_multibyte_char() {
        // 399 ASCII bytes then a 3-byte char straddling byte 400.
        let mut s = "a".repeat(399) + "\u{fffd}tail";
        truncate_on_char_boundary(&mut s, 400);
        assert_eq!(s.len(), 399);
        let mut short = String::from("ok");
        truncate_on_char_boundary(&mut short, 400);
        assert_eq!(short, "ok");
        let mut exact = "é".repeat(200);
        truncate_on_char_boundary(&mut exact, 400);
        assert_eq!(exact.len(), 400);
    }

    #[test]
    fn long_non_ascii_git_stderr_returns_an_error_not_a_panic() {
        let dir = crate::fixtures::ScratchDir::new("git-stderr").unwrap();
        let git = Git::new(dir.path(), 0);
        let repo = dir.path().join("repo");
        git.init(&repo).unwrap();
        // The error echoes the pathspec: 17 bytes of prefix plus 2-byte chars
        // puts byte 400 in the middle of a character.
        let bad = "é".repeat(300);
        match git.run(&repo, &["checkout", "-q", "--", &bad]) {
            Err(FixtureError::Git { stderr, .. }) => assert!(stderr.len() <= 400),
            other => panic!("expected a Git error, got {other:?}"),
        }
    }
}
