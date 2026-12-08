//! The workspace shape: the sorted list of `package.json` paths of the project and its
//! workspace members (design 4.5). Part of the key, so a member added or removed is a
//! different key.
//!
//! Supported: the `workspaces` array or `{ "packages": [...] }` of npm and yarn classic, with
//! `*` inside a path segment, a `**` segment, and `!` negation. Anything we cannot list
//! safely is a refusal: a pattern that matches nothing, a path outside the project, a member
//! that is itself a workspace root, a manifest that does not parse. Symlinked directories are
//! never followed, and `node_modules` and `.git` are never entered.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use serde_json::Value;

use super::Refusal;

fn unmappable(why: impl Into<String>) -> Refusal {
    Refusal::WorkspaceUnmappable(why.into())
}

fn read_manifest(p: &Path, what: &str) -> Result<Value, Refusal> {
    let text = fs::read_to_string(p).map_err(|e| unmappable(format!("{what}: {e}")))?;
    serde_json::from_str(&text).map_err(|_| unmappable(format!("{what} is not JSON")))
}

/// The shape for the project in `project`: `["package.json", "<member>/package.json", ...]`,
/// the members sorted. A project without `workspaces` is just `["package.json"]`.
pub fn shape(project: &Path) -> Result<Vec<String>, Refusal> {
    let root = read_manifest(&project.join("package.json"), "package.json")?;
    let mut out = vec!["package.json".to_string()];
    let patterns: Vec<String> = match &root["workspaces"] {
        Value::Null => return Ok(out),
        Value::Array(a) => strings(a)?,
        Value::Object(o) => match o.get("packages") {
            Some(Value::Array(a)) => strings(a)?,
            _ => return Err(unmappable("workspaces object has no packages array")),
        },
        _ => return Err(unmappable("workspaces is not an array")),
    };

    let mut members: BTreeSet<String> = BTreeSet::new();
    let mut negated: BTreeSet<String> = BTreeSet::new();
    for pat in &patterns {
        let (neg, body) = match pat.strip_prefix('!') {
            Some(b) => (true, b),
            None => (false, pat.as_str()),
        };
        let segs = segments(body)?;
        let mut found = BTreeSet::new();
        expand(project, "", &segs, &mut found);
        if neg {
            negated.extend(found);
        } else if found.is_empty() {
            return Err(unmappable(format!("pattern {pat:?} matches no workspace")));
        } else {
            members.extend(found);
        }
    }
    for m in &members {
        if negated.contains(m) {
            continue;
        }
        let manifest = read_manifest(&project.join(m).join("package.json"), "member manifest")?;
        if !manifest["workspaces"].is_null() {
            return Err(unmappable("a workspace member is itself a workspace root"));
        }
        out.push(format!("{m}/package.json"));
    }
    out[1..].sort();
    Ok(out)
}

fn strings(a: &[Value]) -> Result<Vec<String>, Refusal> {
    a.iter()
        .map(|v| {
            v.as_str()
                .map(str::to_string)
                .ok_or_else(|| unmappable("a workspace pattern is not a string"))
        })
        .collect()
}

fn segments(pattern: &str) -> Result<Vec<String>, Refusal> {
    if pattern.starts_with('/') {
        return Err(unmappable("an absolute workspace path"));
    }
    let segs: Vec<String> = pattern
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .map(str::to_string)
        .collect();
    if segs.is_empty() {
        return Err(unmappable("an empty workspace pattern"));
    }
    if segs.iter().any(|s| s == "..") {
        return Err(unmappable("a workspace path leaves the project"));
    }
    Ok(segs)
}

/// Collects the members `rel` (a project-relative directory) matches against `segs`.
fn expand(project: &Path, rel: &str, segs: &[String], out: &mut BTreeSet<String>) {
    let Some((seg, rest)) = segs.split_first() else {
        if !rel.is_empty()
            && fs::symlink_metadata(project.join(rel).join("package.json"))
                .is_ok_and(|m| m.is_file())
        {
            out.insert(rel.to_string());
        }
        return;
    };
    let join = |name: &str| {
        if rel.is_empty() {
            name.to_string()
        } else {
            format!("{rel}/{name}")
        }
    };
    if seg == "**" {
        expand(project, rel, rest, out);
        for name in subdirs(&project.join(rel)) {
            if !name.starts_with('.') {
                expand(project, &join(&name), segs, out);
            }
        }
    } else if seg.contains('*') {
        for name in subdirs(&project.join(rel)) {
            if !name.starts_with('.') && wildcard(seg, &name) {
                expand(project, &join(&name), rest, out);
            }
        }
    } else if is_real_dir(&project.join(rel).join(seg)) && seg != "node_modules" && seg != ".git" {
        expand(project, &join(seg), rest, out);
    }
}

fn is_real_dir(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

/// Names of the real (not symlinked) subdirectories, `node_modules` and `.git` excluded.
fn subdirs(dir: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<String> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n != "node_modules" && n != ".git")
        .collect();
    v.sort();
    v
}

/// `*` matches any run of characters (within one path segment); everything else is literal.
fn wildcard(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let (mut pi, mut ni) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ni < n.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if pi < p.len() && p[pi] == n[ni] {
            pi += 1;
            ni += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::wildcard;

    #[test]
    fn wildcard_matches_within_a_segment() {
        assert!(wildcard("*", "anything"));
        assert!(wildcard("pkg-*", "pkg-a"));
        assert!(wildcard("*-core", "x-core"));
        assert!(wildcard("a*c", "abbbc"));
        assert!(!wildcard("pkg-*", "other"));
        assert!(!wildcard("a*c", "abd"));
        assert!(wildcard("*", ""));
    }
}
