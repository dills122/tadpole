//! The shim's opt-in exception to the core Git runner's default config scrub.
//! Values are opaque, including empty and non-UTF-8 values. Never format them.

use std::ffi::OsString;

use tadpole_core::git::{Git, REPO_ENV_VARS};

use crate::parse::Reason;

const COUNT: &str = "GIT_CONFIG_COUNT";
// Bound lookups independently of the caller's count. Codex supplied ten pairs.
const MAX_PAIRS: usize = 64;

#[derive(Clone, Default)]
pub(crate) struct IndexedConfig(Vec<(String, OsString)>);

impl std::fmt::Debug for IndexedConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("IndexedConfig(..)")
    }
}

impl IndexedConfig {
    pub(crate) fn read(get: &dyn Fn(&str) -> Option<OsString>) -> Result<Self, Reason> {
        if get("GIT_NAMESPACE").is_some()
            || REPO_ENV_VARS
                .iter()
                .any(|&k| k != COUNT && get(k).is_some())
        {
            return Err(Reason::RedirectedEnvironment);
        }
        let Some(raw) = get(COUNT) else {
            return Ok(Self::default());
        };
        let malformed = Reason::MalformedInjectedConfig;
        let count = raw
            .to_str()
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|&n| n <= MAX_PAIRS && raw == n.to_string().as_str())
            .ok_or(malformed)?;
        let mut vars = vec![(COUNT.to_owned(), raw)];
        let mut allowed = true;
        for i in 0..count {
            let k = format!("GIT_CONFIG_KEY_{i}");
            let v = format!("GIT_CONFIG_VALUE_{i}");
            let key = get(&k).ok_or(malformed)?;
            let value = get(&v).ok_or(malformed)?;
            allowed &= key.to_str().is_some_and(allowed_key);
            vars.push((k, key));
            vars.push((v, value));
        }
        if !allowed {
            return Err(Reason::InjectedConfigNotAllowed);
        }
        Ok(Self(vars))
    }

    pub(crate) fn present(&self) -> bool {
        !self.0.is_empty()
    }

    /// Restore only the validated entries, after core filters the caller's environment.
    pub(crate) fn apply(&self, mut git: Git) -> Git {
        for (name, value) in &self.0 {
            git = git.env(name, value);
        }
        git
    }
}

fn allowed_key(key: &str) -> bool {
    let Some((section, rest)) = key.split_once('.') else {
        return false;
    };
    let Some((url, name)) = rest.rsplit_once('.') else {
        return false;
    };
    let names: &[&str] = if section.eq_ignore_ascii_case("credential") {
        &["helper", "username", "useHttpPath"]
    } else if section.eq_ignore_ascii_case("http") {
        &["extraHeader"]
    } else {
        return false;
    };
    names.iter().any(|n| name.eq_ignore_ascii_case(n)) && http_url(url)
}

// A conservative subset of HTTP(S) URLs: DNS host, optional port and simple
// path. No user information, wildcards, escapes, queries or fragments.
fn http_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return false;
    }
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = match authority.split_once(':') {
        None => authority,
        Some((host, port))
            if port.bytes().all(|b| b.is_ascii_digit())
                && port.parse::<u16>().is_ok_and(|n| n != 0) =>
        {
            host
        }
        _ => return false,
    };
    host.len() <= 253
        && host.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/-._~".contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_names_under_web_urls() {
        for key in [
            "credential.https://host.example:443/project.helper",
            "Credential.http://host.USERNAME",
            "credential.https://example.invalid/.useHttpPath",
            "http.https://example.invalid.extraHeader",
        ] {
            assert!(allowed_key(key), "{key}");
        }
        for key in [
            "credential.helper",
            "http.extraHeader",
            "credential..helper",
            "credential.host.helper",
            "credential.https://.helper",
            "http.https:///path.extraHeader",
            "http.https://a..b.extraHeader",
            "http.https://user@host.extraHeader",
            "http.https://host:65536.extraHeader",
            "http.https://host\n.extraHeader",
            "http.https://host.unknown",
            "http.https://host.hooksPath",
            "credential.file:///tmp.helper",
            "alias.https://host.helper",
            "filter.https://host.helper",
            "include.path",
            "core.hooksPath",
            "credential.https://host.",
        ] {
            assert!(!allowed_key(key), "{key}");
        }
    }

    #[test]
    fn counts_are_canonical_and_bounded() {
        for count in ["", "01", " 1", "-1", "+1", "65", "1x"] {
            let result = IndexedConfig::read(&|k| match k {
                COUNT => Some(count.into()),
                _ if k.starts_with("GIT_CONFIG_KEY_") => {
                    Some("credential.https://host.helper".into())
                }
                _ if k.starts_with("GIT_CONFIG_VALUE_") => Some("".into()),
                _ => None,
            });
            assert_eq!(result.unwrap_err(), Reason::MalformedInjectedConfig);
        }
    }
}
