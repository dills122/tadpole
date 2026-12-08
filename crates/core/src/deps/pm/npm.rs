//! npm: lockfile reading, the one read-only check, and the lockfile-against-tree verifier.
//!
//! The corrected rule (gate-1c.md, NC-1): the product's npm check is `npm ls --all --offline`
//! plus [`verify_tree`]. `npm install --dry-run` is never run: on a clone it rewrote
//! `node_modules/.package-lock.json`.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use serde_json::Value;

use super::{CheckVerdict, PmOutput};

/// `npm ls --all --offline`: read-only, no network, no install.
pub fn check_args() -> Vec<String> {
    vec!["ls".into(), "--all".into(), "--offline".into()]
}

/// The `lockfileVersion` of lockfile text, or `None` if it is not a lockfile object.
pub fn lockfile_version(text: &str) -> Option<u64> {
    serde_json::from_str::<Value>(text).ok()?["lockfileVersion"].as_u64()
}

/// Lockfile versions 2 and 3 carry the flat `packages` map the key, the scripts policy and
/// the verifier read. Version 1 is refused.
pub fn lockfile_supported(text: &str) -> bool {
    matches!(lockfile_version(text), Some(2 | 3))
}

/// Reduces `npm ls --all --offline` to the exit status and the problem keywords
/// (`missing:`, `invalid:`, `extraneous`, `ELSPROBLEMS`; design 4.4).
pub fn parse_ls(out: &PmOutput) -> CheckVerdict {
    let text = format!("{}\n{}", out.stdout, out.stderr);
    let flags: BTreeSet<String> = ["missing:", "invalid:", "extraneous", "ELSPROBLEMS"]
        .into_iter()
        .filter(|k| text.contains(k))
        .map(str::to_string)
        .collect();
    CheckVerdict {
        exit: out.status,
        flags,
    }
}

/// Counts from [`verify_tree`]. `clean` means: nothing required is missing, every workspace
/// link is in place, no version differs and nothing is installed that the lockfile does not list. A missing **optional**
/// package is fine (npm skips an optional package that does not fit this platform).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TreeCheck {
    /// Lockfile entries that are real packages (not the root, not links).
    pub expected: u64,
    pub missing_required: u64,
    pub missing_optional: u64,
    pub version_differs: u64,
    /// Installed package folders the lockfile does not list.
    pub extra: u64,
    /// Workspace links (`"link": true`) that are absent, not a symlink, point anywhere but
    /// the lockfile's `resolved` member directory, or whose member has no `package.json`.
    pub bad_links: u64,
}

impl TreeCheck {
    pub fn clean(&self) -> bool {
        self.missing_required == 0
            && self.version_differs == 0
            && self.extra == 0
            && self.bad_links == 0
    }
}

/// Reads the lockfile text and the installed tree under `project` and compares them. Writes
/// nothing and runs no process. `None` if `lock_text` is not a version 2 or 3 lockfile.
///
/// Walks the root `node_modules` and the `node_modules` of every workspace member the
/// lockfile links (`"link": true`). Symlinks are never followed. A workspace link is checked by [`link_ok`]: it must exist, be a
/// symlink and point at the member the lockfile names; the member is not version-checked here.
pub fn verify_tree(project: &Path, lock_text: &str) -> Option<TreeCheck> {
    let lock: Value = serde_json::from_str(lock_text).ok()?;
    if !matches!(lock["lockfileVersion"].as_u64(), Some(2 | 3)) {
        return None;
    }
    let pk = lock["packages"].as_object()?;

    let mut out = TreeCheck::default();
    let mut listed: BTreeSet<&str> = BTreeSet::new();
    let mut members: BTreeSet<&str> = BTreeSet::new();
    for (key, v) in pk.iter().filter(|(k, _)| !k.is_empty()) {
        listed.insert(key);
        if v["link"].as_bool() == Some(true) {
            match v["resolved"]
                .as_str()
                .and_then(|r| Some((r, normalize(r)?)))
            {
                Some((r, want)) if link_ok(project, key, &want) => {
                    members.insert(r);
                }
                _ => out.bad_links += 1,
            }
            continue;
        }
        // A workspace member's own entry (`packages/m`) is not under node_modules.
        if !key.contains("node_modules/") {
            continue;
        }
        out.expected += 1;
        let manifest = project.join(key).join("package.json");
        let installed = fs::read_to_string(&manifest)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok());
        match installed {
            None => {
                if v["optional"].as_bool() == Some(true) {
                    out.missing_optional += 1;
                } else {
                    out.missing_required += 1;
                }
            }
            Some(j) => {
                if let Some(want) = v["version"].as_str() {
                    if j["version"].as_str() != Some(want) {
                        out.version_differs += 1;
                    }
                }
            }
        }
    }

    let mut roots: BTreeSet<String> = BTreeSet::new();
    roots.insert("node_modules".to_string());
    for m in members {
        roots.insert(format!("{m}/node_modules"));
    }
    for root in &roots {
        let mut found = BTreeSet::new();
        installed_keys(&project.join(root), root, &mut found);
        out.extra += found
            .iter()
            .filter(|k| !listed.contains(k.as_str()))
            .count() as u64;
    }
    Some(out)
}

/// A project-relative path as components, `.` and `..` resolved lexically. `None` if it is
/// absolute, empty or leaves the project.
fn normalize(path: &str) -> Option<Vec<String>> {
    if path.starts_with('/') {
        return None;
    }
    let mut out: Vec<String> = Vec::new();
    for c in path.split('/').filter(|c| !c.is_empty() && *c != ".") {
        if c == ".." {
            out.pop()?;
        } else {
            out.push(c.to_string());
        }
    }
    (!out.is_empty()).then_some(out)
}

/// A workspace link is in place when `project/key` is a symlink with a **canonically spelled
/// relative target** (only leading `..` components, then plain names: what npm writes) that
/// resolves, on disk, to exactly the member directory `want`, and the member has a
/// `package.json`. Resolution is the real one (`canonicalize`), so a spelling that only
/// collapses lexically (`../missing/../packages/m`, `/../packages/m`) is not accepted. Reads
/// only.
fn link_ok(project: &Path, key: &str, want: &[String]) -> bool {
    let link = project.join(key);
    if !fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink()) {
        return false;
    }
    let Ok(target) = fs::read_link(&link) else {
        return false;
    };
    let Some(target) = target.to_str() else {
        return false;
    };
    if !canonical_relative(target) {
        return false;
    }
    let (Ok(root), Ok(resolved)) = (fs::canonicalize(project), fs::canonicalize(&link)) else {
        return false;
    };
    let mut expected = root;
    expected.extend(want);
    if resolved != expected {
        return false;
    }
    fs::symlink_metadata(expected.join("package.json")).is_ok_and(|m| m.is_file())
}

/// `true` for `..`/`../..`/`../a/b`/`a/b`: relative, no `.` or empty components, and no `..`
/// after the first plain name.
fn canonical_relative(target: &str) -> bool {
    if target.is_empty() || target.starts_with('/') {
        return false;
    }
    let mut seen_name = false;
    for c in target.split('/') {
        match c {
            "" | "." => return false,
            ".." if seen_name => return false,
            ".." => {}
            _ => seen_name = true,
        }
    }
    true
}

/// Keys (`node_modules/a`, `node_modules/@s/b`, `node_modules/a/node_modules/c`) of every
/// package folder or symlink under `nm`. Dot entries are skipped; a scope folder is entered;
/// a real package folder is entered for its own `node_modules`.
fn installed_keys(nm: &Path, prefix: &str, out: &mut BTreeSet<String>) {
    let Ok(rd) = fs::read_dir(nm) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Ok(m) = fs::symlink_metadata(e.path()) else {
            continue;
        };
        if name.starts_with('@') && m.is_dir() {
            let Ok(inner) = fs::read_dir(e.path()) else {
                continue;
            };
            for i in inner.flatten() {
                let n = i.file_name().to_string_lossy().into_owned();
                package(&i.path(), &format!("{prefix}/{name}/{n}"), out);
            }
        } else {
            package(&e.path(), &format!("{prefix}/{name}"), out);
        }
    }
}

fn package(p: &Path, key: &str, out: &mut BTreeSet<String>) {
    let Ok(m) = fs::symlink_metadata(p) else {
        return;
    };
    out.insert(key.to_string());
    if m.is_dir() {
        installed_keys(&p.join("node_modules"), &format!("{key}/node_modules"), out);
    }
}
