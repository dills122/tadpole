//! Shim configuration: the path of the pinned real Git.
//!
//! One `key = value` per line, `#` comments, unknown keys ignored. The file is
//! `git-shim.conf` next to the shim binary, or the file named by
//! [`CONFIG_ENV`]. There is no fallback: with no valid pin the shim fails
//! closed rather than search `PATH`, where it would find itself.

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

/// Names a config file to use instead of the one next to the binary.
pub const CONFIG_ENV: &str = "TREEPOOL_GIT_SHIM_CONFIG";

/// File name looked up next to the shim binary.
pub const CONFIG_FILE: &str = "git-shim.conf";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Absolute path of the real Git every passthrough executes.
    pub real_git: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    /// No `real_git` key, or an empty value.
    MissingRealGit,
    /// `real_git` is not an absolute path.
    RelativeRealGit,
    /// A line that is neither blank, a comment nor `key = value` (1-based).
    BadLine(usize),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingRealGit => write!(f, "no real_git configured"),
            Self::RelativeRealGit => write!(f, "real_git must be an absolute path"),
            Self::BadLine(n) => write!(f, "cannot read config line {n}"),
        }
    }
}

impl Config {
    pub fn parse(text: &str) -> Result<Config, ConfigError> {
        let mut real_git: Option<&str> = None;
        for (index, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                return Err(ConfigError::BadLine(index + 1));
            };
            if key.trim() == "real_git" {
                real_git = Some(value.trim());
            }
        }
        let value = real_git.filter(|v| !v.is_empty());
        let path = Path::new(value.ok_or(ConfigError::MissingRealGit)?);
        if !path.is_absolute() {
            return Err(ConfigError::RelativeRealGit);
        }
        Ok(Config {
            real_git: path.to_path_buf(),
        })
    }
}

/// Where the config lives: the override if set and non-empty, otherwise next
/// to `exe`.
pub fn config_path(override_path: Option<OsString>, exe: &Path) -> PathBuf {
    match override_path {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => exe.with_file_name(CONFIG_FILE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};

    #[test]
    fn reads_the_pinned_git_path() {
        let c = Config::parse("real_git = /usr/bin/git\n").unwrap();
        assert_eq!(c.real_git, PathBuf::from("/usr/bin/git"));
    }

    #[test]
    fn ignores_comments_blank_lines_whitespace_and_unknown_keys() {
        let text = "# pinned\n\n   real_git=/opt/git/bin/git  \nfuture_key = 1\n";
        assert_eq!(
            Config::parse(text).unwrap().real_git,
            PathBuf::from("/opt/git/bin/git")
        );
    }

    #[test]
    fn a_path_with_spaces_and_equals_is_kept_whole() {
        let c = Config::parse("real_git = /Applications/My Git/bin/git=x\n").unwrap();
        assert_eq!(c.real_git, PathBuf::from("/Applications/My Git/bin/git=x"));
    }

    #[test]
    fn rejects_a_missing_empty_or_relative_pin() {
        assert_eq!(Config::parse(""), Err(ConfigError::MissingRealGit));
        assert_eq!(
            Config::parse("real_git =\n"),
            Err(ConfigError::MissingRealGit)
        );
        assert_eq!(
            Config::parse("real_git = git\n"),
            Err(ConfigError::RelativeRealGit)
        );
        assert_eq!(
            Config::parse("real_git = ./git\n"),
            Err(ConfigError::RelativeRealGit)
        );
        assert_eq!(
            Config::parse("garbage line\n"),
            Err(ConfigError::BadLine(1))
        );
    }

    #[test]
    fn the_env_override_wins_over_the_file_next_to_the_binary() {
        let exe = Path::new("/opt/shim/bin/git");
        assert_eq!(
            config_path(None, exe),
            PathBuf::from("/opt/shim/bin/git-shim.conf")
        );
        assert_eq!(
            config_path(Some(OsString::from("/etc/x.conf")), exe),
            PathBuf::from("/etc/x.conf")
        );
        // An empty override is not a path.
        assert_eq!(
            config_path(Some(OsString::new()), exe),
            PathBuf::from("/opt/shim/bin/git-shim.conf")
        );
    }
}
