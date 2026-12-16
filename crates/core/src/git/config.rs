//! `git config --list`.

use std::ffi::OsStr;
use std::path::Path;

use super::command::{parse_err, split_nul, text, RunOpts};
use super::{Git, GitError};

/// A bounded display name for an untrusted Git key. A subsection can be
/// arbitrary data (including a URL with credentials), so never copy it.
/// Shared by the spool writer and reader, which must distrust the file.
pub fn diagnostic_key_name(key: &str) -> Option<String> {
    let (section, rest) = key.split_once('.')?;
    let (separator, name) = match rest.rsplit_once('.') {
        Some((_, name)) => (".<scope>.", name),
        None => (".", rest),
    };
    let valid = |part: &str| {
        (1..=64).contains(&part.len())
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    if !valid(section) || !valid(name) || !name.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    Some(format!("{section}{separator}{name}"))
}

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
    /// Parse a single file with Git's quoting, case and continuation rules.
    /// The caller inspects include directives before trusting any other file.
    pub(crate) fn config_names(&self, cwd: &Path, bytes: &[u8]) -> Result<Vec<String>, GitError> {
        let out = self.run_ok(
            cwd,
            &[
                "config",
                "--file",
                "-",
                "--no-includes",
                "--list",
                "--name-only",
                "-z",
            ]
            .map(OsStr::new),
            RunOpts {
                stdin: Some(bytes),
                ..RunOpts::default()
            },
        )?;
        Ok(split_nul(&out).into_iter().map(text).collect())
    }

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
    use super::super::testutil::{Scratch, TestRepo};
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn diagnostic_key_names_never_include_subsections_or_assignments() {
        for key in ["core.hooksPath", "http.<scope>.followRedirects"] {
            assert_eq!(diagnostic_key_name(key).as_deref(), Some(key));
        }
        assert_eq!(
            diagnostic_key_name("http.https://user@host.invalid/private.extraHeader").as_deref(),
            Some("http.<scope>.extraHeader")
        );
        for key in [
            "key",
            "core.",
            ".key",
            "x.y=z",
            "foo.\nbar",
            "x.\x1b[1m",
            "x.0",
        ] {
            assert!(diagnostic_key_name(key).is_none());
        }
        assert!(diagnostic_key_name(&format!("core.{}", "a".repeat(65))).is_none());
    }

    #[test]
    fn last_entry_wins_for_a_repeated_key() {
        let r = TestRepo::with_commit("cfg-last");
        r.g(&["config", "--add", "tadpole.one", "first"]);
        r.g(&["config", "--add", "tadpole.one", "second"]);
        let c = r.git().effective_config(&r.dir).unwrap();
        assert_eq!(
            c.get("tadpole.one").unwrap().value.as_deref(),
            Some("second")
        );
        assert_eq!(c.get_str("tadpole.one"), Some("second"));
        assert_eq!(c.get_all("tadpole.one"), vec!["first", "second"]);
    }

    #[test]
    fn reads_local_values_last_wins_and_multi_values() {
        let r = TestRepo::with_commit("cfg");
        r.g(&["config", "tadpole.one", "a"]);
        r.g(&["config", "--add", "tadpole.multi", "x"]);
        r.g(&["config", "--add", "tadpole.multi", "y z"]);
        r.g(&["config", "Tadpole.Sub Section.Mixed", "v"]);
        r.g(&["config", "core.hooksPath", "/some/where"]);
        let c = r.git().effective_config(&r.dir).unwrap();
        assert_eq!(c.get_str("tadpole.one"), Some("a"));
        assert_eq!(c.get_all("tadpole.multi"), vec!["x", "y z"]);
        assert_eq!(c.get_str("TADPOLE.Sub Section.MIXED"), Some("v"));
        assert_eq!(c.get_str("core.hookspath"), Some("/some/where"));
        assert_eq!(c.get("tadpole.one").unwrap().scope, ConfigScope::Local);
        assert_eq!(c.get_str("tadpole.absent"), None);
    }

    #[test]
    fn booleans_and_bare_keys() {
        let r = TestRepo::with_commit("cfg-bool");
        r.g(&["config", "tadpole.t", "yes"]);
        r.g(&["config", "tadpole.f", "off"]);
        r.g(&["config", "tadpole.junk", "maybe"]);
        let mut cfg = std::fs::read_to_string(r.dir.join(".git/config")).unwrap();
        cfg.push_str("[tadpole]\n\tbare\n");
        std::fs::write(r.dir.join(".git/config"), cfg).unwrap();
        let c = r.git().effective_config(&r.dir).unwrap();
        assert_eq!(c.get_bool("tadpole.t"), Some(true));
        assert_eq!(c.get_bool("tadpole.f"), Some(false));
        assert_eq!(c.get_bool("tadpole.junk"), None);
        assert_eq!(c.get_bool("tadpole.bare"), Some(true));
        assert_eq!(c.get("tadpole.bare").unwrap().value, None);
        assert_eq!(c.get_str("tadpole.bare"), Some(""));
        assert_eq!(c.get_bool("tadpole.nothing"), None);
        assert_eq!(c.get_str("tadpole.absent"), None);
    }

    #[test]
    fn get_bool_accepts_git_boolean_spellings_and_rejects_non_booleans() {
        let r = TestRepo::with_commit("cfg-bool-table");
        let cases = [
            ("true", Some(true)),
            ("TRUE", Some(true)),
            ("yes", Some(true)),
            ("YES", Some(true)),
            ("on", Some(true)),
            ("On", Some(true)),
            ("1", Some(true)),
            ("false", Some(false)),
            ("FALSE", Some(false)),
            ("no", Some(false)),
            ("NO", Some(false)),
            ("off", Some(false)),
            ("OFF", Some(false)),
            ("0", Some(false)),
            ("", Some(false)),
            ("maybe", None),
        ];
        let keys: Vec<String> = (0..cases.len())
            .map(|i| format!("tadpole.case{i}"))
            .collect();
        for (key, (value, _)) in keys.iter().zip(cases) {
            r.g(&["config", key.as_str(), value]);
        }
        let c = r.git().effective_config(&r.dir).unwrap();
        for (i, (key, (value, expected))) in keys.iter().zip(cases).enumerate() {
            assert_eq!(
                c.get_bool(key),
                expected,
                "case {i}: tadpole.case{i} = {value:?}"
            );
            if i == 14 {
                assert_eq!(c.get(key).unwrap().value, Some(String::new()));
            }
        }
    }

    #[test]
    fn command_config_override_beats_repository_config() {
        let r = TestRepo::with_commit("cfg-command");
        r.g(&["config", "tadpole.x", "repo"]);
        let handle = r
            .git()
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "tadpole.x")
            .env("GIT_CONFIG_VALUE_0", "cmd");
        let c = handle.effective_config(&r.dir).unwrap();
        let entry = c.get("tadpole.x").unwrap();
        assert_eq!(entry.value.as_deref(), Some("cmd"));
        assert_eq!(entry.scope, ConfigScope::Command);
        assert_eq!(c.get_str("tadpole.x"), Some("cmd"));
        assert_eq!(c.get_all("tadpole.x"), vec!["repo", "cmd"]);
    }

    #[test]
    fn odd_config_output_is_a_parse_error() {
        let s = Scratch::new("cfg-odd");
        let program = s.path().join("fake-git");
        std::fs::write(&program, "#!/bin/sh\nprintf 'only\\0'\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let err = Git::new()
            .program(program)
            .effective_config(s.path())
            .unwrap_err();
        assert_eq!(
            err,
            GitError::Parse {
                command: "config",
                detail: "output is not scope/entry pairs".into(),
            }
        );
    }

    #[test]
    fn scrubbed_ignores_global_and_system_config_from_caller_env() {
        let r = TestRepo::with_commit("cfg-scrub-system");
        let global = r.home().join(".gitconfig");
        let system = r.scratch.path().join("system.gitconfig");
        std::fs::write(&global, "[tadpole]\n\ty = global\n").unwrap();
        std::fs::write(&system, "[tadpole]\n\tz = system\n").unwrap();
        let caller_env: [(std::ffi::OsString, std::ffi::OsString); 3] = [
            ("HOME".into(), r.home().into_os_string()),
            ("GIT_CONFIG_GLOBAL".into(), global.into_os_string()),
            ("GIT_CONFIG_SYSTEM".into(), system.into_os_string()),
        ];
        let control = Git::new().caller_env(caller_env.clone());
        let seen = control.effective_config(&r.dir).unwrap();
        assert_eq!(seen.get("tadpole.y").unwrap().scope, ConfigScope::Global);
        assert_eq!(seen.get("tadpole.z").unwrap().scope, ConfigScope::System);
        let scrubbed = Git::new().scrubbed(r.home()).caller_env(caller_env);
        let c = scrubbed.effective_config(&r.dir).unwrap();
        assert_eq!(c.get("tadpole.y"), None);
        assert_eq!(c.get("tadpole.z"), None);
        assert!(
            c.entries
                .iter()
                .all(|e| !matches!(e.scope, ConfigScope::Global | ConfigScope::System)),
            "unexpected global or system entries: {:?}",
            c.entries
        );
    }

    #[test]
    fn includes_are_resolved() {
        let r = TestRepo::with_commit("cfg-inc");
        std::fs::write(
            r.dir.join(".git/extra.cfg"),
            "[tadpole]\n\tincluded = yes\n",
        )
        .unwrap();
        r.g(&["config", "include.path", "extra.cfg"]);
        let c = r.git().effective_config(&r.dir).unwrap();
        assert_eq!(c.get_str("tadpole.included"), Some("yes"));
    }

    #[test]
    fn global_config_is_seen_by_default_handle_but_not_by_scrubbed_one() {
        let r = TestRepo::with_commit("cfg-global");
        std::fs::write(r.home().join(".gitconfig"), "[tadpole]\n\tfromglobal = 1\n").unwrap();
        let global_seen = super::super::Git::new()
            .env("HOME", r.home())
            .env("GIT_CONFIG_NOSYSTEM", "1");
        let c = global_seen.effective_config(&r.dir).unwrap();
        assert_eq!(
            c.get("tadpole.fromglobal").unwrap().scope,
            ConfigScope::Global
        );
        let scrubbed = r.git().effective_config(&r.dir).unwrap();
        assert_eq!(scrubbed.get("tadpole.fromglobal"), None);
    }

    #[test]
    fn worktree_scope_is_reported_for_linked_worktrees() {
        let r = TestRepo::with_commit("cfg-wt");
        r.g(&["config", "extensions.worktreeConfig", "true"]);
        let w = r.scratch.path().join("linked");
        r.g(&["worktree", "add", "-q", "--detach", w.to_str().unwrap()]);
        r.g_in(&w, &["config", "--worktree", "tadpole.only", "here"]);
        let c = r.git().effective_config(&w).unwrap();
        assert_eq!(c.get("tadpole.only").unwrap().scope, ConfigScope::Worktree);
        assert_eq!(
            r.git()
                .effective_config(&r.dir)
                .unwrap()
                .get("tadpole.only"),
            None
        );
    }
}
