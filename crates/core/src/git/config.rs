//! `git config --list`.

use std::ffi::OsStr;
use std::path::Path;

use super::command::{parse_err, split_nul, text, RunOpts};
use super::{Git, GitError};

/// Which config file an entry came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigScope {
    System,
    Global,
    Local,
    Worktree,
    /// `-c`, `GIT_CONFIG_PARAMETERS` or `GIT_CONFIG_COUNT`.
    Command,
    Unknown,
}

/// One config line. `value` is `None` for a bare key (`[core] bare`), which Git
/// treats as true.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigEntry {
    pub scope: ConfigScope,
    /// Canonical key: lowercase section and variable, subsection as written.
    pub key: String,
    pub value: Option<String>,
}

/// Every effective config entry for a repository, in Git's evaluation order, so
/// the last entry for a key wins.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EffectiveConfig {
    pub entries: Vec<ConfigEntry>,
}

impl EffectiveConfig {
    /// Last entry for `key`. Section and variable names match case-insensitively.
    pub fn get(&self, key: &str) -> Option<&ConfigEntry> {
        let key = normalize_key(key);
        self.entries.iter().rev().find(|e| e.key == key)
    }

    /// Last value for `key`. A bare key reads as an empty string.
    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.get(key).map(|e| e.value.as_deref().unwrap_or(""))
    }

    /// Every value for `key`, in order. A bare key reads as an empty string.
    pub fn get_all(&self, key: &str) -> Vec<&str> {
        let key = normalize_key(key);
        self.entries
            .iter()
            .filter(|e| e.key == key)
            .map(|e| e.value.as_deref().unwrap_or(""))
            .collect()
    }

    /// Last value parsed as a Git boolean. `None` when unset or not a boolean.
    pub fn get_bool(&self, key: &str) -> Option<bool> {
        let e = self.get(key)?;
        match e.value.as_deref() {
            None => Some(true),
            Some(v) => match v.to_ascii_lowercase().as_str() {
                "true" | "yes" | "on" | "1" => Some(true),
                "false" | "no" | "off" | "0" | "" => Some(false),
                _ => None,
            },
        }
    }
}

/// Lowercases the section and the variable name, keeping the subsection.
fn normalize_key(key: &str) -> String {
    match (key.find('.'), key.rfind('.')) {
        (Some(first), Some(last)) if first != last => format!(
            "{}{}{}",
            key[..first].to_ascii_lowercase(),
            &key[first..=last],
            key[last + 1..].to_ascii_lowercase()
        ),
        _ => key.to_ascii_lowercase(),
    }
}

impl Git {
    /// Effective configuration seen from `cwd`: system, global, local and
    /// worktree files, includes resolved. With [`Git::scrubbed`] only the
    /// repository's own files contribute.
    pub fn effective_config(&self, cwd: &Path) -> Result<EffectiveConfig, GitError> {
        let out = self.run_ok(
            cwd,
            &[
                OsStr::new("config"),
                OsStr::new("--list"),
                OsStr::new("-z"),
                OsStr::new("--show-scope"),
            ],
            RunOpts::default(),
        )?;
        let fields = split_nul(&out);
        if !fields.len().is_multiple_of(2) {
            return Err(parse_err("config", "output is not scope/entry pairs"));
        }
        let entries = fields
            .chunks(2)
            .map(|pair| {
                let scope = match pair[0] {
                    b"system" => ConfigScope::System,
                    b"global" => ConfigScope::Global,
                    b"local" => ConfigScope::Local,
                    b"worktree" => ConfigScope::Worktree,
                    b"command" => ConfigScope::Command,
                    _ => ConfigScope::Unknown,
                };
                // `key\nvalue`; a bare key has no newline.
                let (key, value) = match pair[1].iter().position(|b| *b == b'\n') {
                    Some(i) => (&pair[1][..i], Some(text(&pair[1][i + 1..]))),
                    None => (pair[1], None),
                };
                ConfigEntry {
                    scope,
                    key: text(key),
                    value,
                }
            })
            .collect();
        Ok(EffectiveConfig { entries })
    }
}

#[cfg(test)]
mod tests {
    use super::super::testutil::TestRepo;
    use super::*;

    #[test]
    fn reads_local_values_last_wins_and_multi_values() {
        let r = TestRepo::with_commit("cfg");
        r.g(&["config", "treepool.one", "a"]);
        r.g(&["config", "--add", "treepool.multi", "x"]);
        r.g(&["config", "--add", "treepool.multi", "y z"]);
        r.g(&["config", "Treepool.Sub Section.Mixed", "v"]);
        r.g(&["config", "core.hooksPath", "/some/where"]);
        let c = r.git().effective_config(&r.dir).unwrap();
        assert_eq!(c.get_str("treepool.one"), Some("a"));
        assert_eq!(c.get_all("treepool.multi"), vec!["x", "y z"]);
        assert_eq!(c.get_str("TREEPOOL.Sub Section.MIXED"), Some("v"));
        assert_eq!(c.get_str("core.hookspath"), Some("/some/where"));
        assert_eq!(c.get("treepool.one").unwrap().scope, ConfigScope::Local);
        assert_eq!(c.get_str("treepool.absent"), None);
    }

    #[test]
    fn booleans_and_bare_keys() {
        let r = TestRepo::with_commit("cfg-bool");
        r.g(&["config", "treepool.t", "yes"]);
        r.g(&["config", "treepool.f", "off"]);
        r.g(&["config", "treepool.junk", "maybe"]);
        let mut cfg = std::fs::read_to_string(r.dir.join(".git/config")).unwrap();
        cfg.push_str("[treepool]\n\tbare\n");
        std::fs::write(r.dir.join(".git/config"), cfg).unwrap();
        let c = r.git().effective_config(&r.dir).unwrap();
        assert_eq!(c.get_bool("treepool.t"), Some(true));
        assert_eq!(c.get_bool("treepool.f"), Some(false));
        assert_eq!(c.get_bool("treepool.junk"), None);
        assert_eq!(c.get_bool("treepool.bare"), Some(true));
        assert_eq!(c.get("treepool.bare").unwrap().value, None);
        assert_eq!(c.get_bool("treepool.nothing"), None);
    }

    #[test]
    fn includes_are_resolved() {
        let r = TestRepo::with_commit("cfg-inc");
        std::fs::write(
            r.dir.join(".git/extra.cfg"),
            "[treepool]\n\tincluded = yes\n",
        )
        .unwrap();
        r.g(&["config", "include.path", "extra.cfg"]);
        let c = r.git().effective_config(&r.dir).unwrap();
        assert_eq!(c.get_str("treepool.included"), Some("yes"));
    }

    #[test]
    fn global_config_is_seen_by_default_handle_but_not_by_scrubbed_one() {
        let r = TestRepo::with_commit("cfg-global");
        std::fs::write(
            r.home().join(".gitconfig"),
            "[treepool]\n\tfromglobal = 1\n",
        )
        .unwrap();
        let global_seen = super::super::Git::new()
            .env("HOME", r.home())
            .env("GIT_CONFIG_NOSYSTEM", "1");
        let c = global_seen.effective_config(&r.dir).unwrap();
        assert_eq!(
            c.get("treepool.fromglobal").unwrap().scope,
            ConfigScope::Global
        );
        let scrubbed = r.git().effective_config(&r.dir).unwrap();
        assert_eq!(scrubbed.get("treepool.fromglobal"), None);
    }

    #[test]
    fn worktree_scope_is_reported_for_linked_worktrees() {
        let r = TestRepo::with_commit("cfg-wt");
        r.g(&["config", "extensions.worktreeConfig", "true"]);
        let w = r.scratch.path().join("linked");
        r.g(&["worktree", "add", "-q", "--detach", w.to_str().unwrap()]);
        r.g_in(&w, &["config", "--worktree", "treepool.only", "here"]);
        let c = r.git().effective_config(&w).unwrap();
        assert_eq!(c.get("treepool.only").unwrap().scope, ConfigScope::Worktree);
        assert_eq!(
            r.git()
                .effective_config(&r.dir)
                .unwrap()
                .get("treepool.only"),
            None
        );
    }
}
