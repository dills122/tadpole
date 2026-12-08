//! The install-script policy (design 4.5, corrected by the owner on 2026-12-08).
//!
//! Any package that declares `install`, `preinstall` or `postinstall`, or ships a
//! `binding.gyp` (npm runs `node-gyp rebuild` for it), makes a tree **not seedable**, except
//! `fsevents` and `esbuild` under [`ScriptsPolicy::AllowFseventsEsbuild`]. Tadpole never runs
//! these scripts here; this module only reads.
//!
//! Two inputs, one policy:
//! * [`scan_installed`] walks an installed `node_modules`: **real package roots only**
//!   (a directory with a `package.json` directly under `node_modules`, `node_modules/@scope`
//!   or a package's own `node_modules`, at any depth). `package.json` files bundled inside a
//!   package (test fixtures, examples) are never package roots; counting them was the NB1
//!   review finding on PR #139. Symlinks and dot entries are skipped.
//! * [`scan_npm_lockfile`] reads `hasInstallScript` from an npm lockfile of version 2 or 3.
//!   yarn classic's lockfile does not record scripts, so its trees are scanned only.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use serde_json::Value;

/// The packages whose scripts the owner allows (O2, answered 2026-12-08).
pub const ALLOWED_PACKAGES: [&str; 2] = ["esbuild", "fsevents"];

/// Which packages with install scripts are tolerated. Part of the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum ScriptsPolicy {
    /// Any package with a script or `binding.gyp` refuses the tree.
    Strict,
    /// As `Strict`, except packages named exactly `fsevents` or `esbuild`.
    #[default]
    AllowFseventsEsbuild,
}

impl ScriptsPolicy {
    /// The text that goes into the key.
    pub fn key_str(self) -> &'static str {
        match self {
            ScriptsPolicy::Strict => "strict",
            ScriptsPolicy::AllowFseventsEsbuild => "allow:esbuild,fsevents",
        }
    }

    fn allows(self, name: Option<&str>) -> bool {
        match (self, name) {
            (ScriptsPolicy::AllowFseventsEsbuild, Some(n)) => ALLOWED_PACKAGES.contains(&n),
            _ => false,
        }
    }
}

/// A package that declares an install script or ships a `binding.gyp`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flagged {
    /// Where it is, as npm keys it: `node_modules/a/node_modules/b`.
    pub key: String,
    /// Its name if the directory name (with scope) and the manifest's `name` agree; `None`
    /// for a lookalike, an alias or a manifest without a name. Only a trusted name can be
    /// allow-listed.
    pub trusted_name: Option<String>,
    pub reasons: Vec<&'static str>,
}

/// What a scan found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptScan {
    /// Package roots looked at (lockfile entries other than the root, for a lockfile).
    pub packages: u64,
    pub flagged: Vec<Flagged>,
}

/// The policy's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptsVerdict {
    /// Allow-listed packages that do declare a script (seen, tolerated).
    pub allowed: BTreeSet<String>,
    /// Keys of the packages that make the tree unfit.
    pub refused: Vec<String>,
}

impl ScriptsVerdict {
    pub fn permitted(&self) -> bool {
        self.refused.is_empty()
    }
}

impl ScriptScan {
    pub fn verdict(&self, policy: ScriptsPolicy) -> ScriptsVerdict {
        let mut allowed = BTreeSet::new();
        let mut refused = Vec::new();
        for f in &self.flagged {
            if policy.allows(f.trusted_name.as_deref()) {
                allowed.insert(f.trusted_name.clone().unwrap_or_default());
            } else {
                refused.push(f.key.clone());
            }
        }
        ScriptsVerdict { allowed, refused }
    }
}

const SCRIPT_KEYS: [&str; 3] = ["install", "preinstall", "postinstall"];

/// Scans an installed `node_modules` directory. A missing directory is an empty scan.
pub fn scan_installed(node_modules: &Path) -> ScriptScan {
    let mut out = ScriptScan::default();
    modules(node_modules, "node_modules", &mut out);
    out
}

fn modules(nm: &Path, prefix: &str, out: &mut ScriptScan) {
    let Ok(rd) = fs::read_dir(nm) else { return };
    let mut names: Vec<String> = rd
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    names.sort();
    for name in names {
        let p = nm.join(&name);
        let Ok(m) = fs::symlink_metadata(&p) else {
            continue;
        };
        if !m.is_dir() {
            continue; // files and symlinks (workspace links, linked packages) are not roots
        }
        if name.starts_with('@') {
            let Ok(inner) = fs::read_dir(&p) else {
                continue;
            };
            let mut subs: Vec<String> = inner
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| !n.starts_with('.'))
                .collect();
            subs.sort();
            for s in subs {
                package(
                    &p.join(&s),
                    &format!("{prefix}/{name}/{s}"),
                    &format!("{name}/{s}"),
                    out,
                );
            }
        } else {
            package(&p, &format!("{prefix}/{name}"), &name, out);
        }
    }
}

fn package(p: &Path, key: &str, dir_name: &str, out: &mut ScriptScan) {
    let Ok(m) = fs::symlink_metadata(p) else {
        return;
    };
    if !m.is_dir() {
        return;
    }
    let manifest = p.join("package.json");
    if fs::symlink_metadata(&manifest).is_ok_and(|m| m.is_file()) {
        out.packages += 1;
        let json = fs::read_to_string(&manifest)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok());
        let mut reasons = Vec::new();
        if let Some(j) = &json {
            for k in SCRIPT_KEYS {
                if j["scripts"].get(k).is_some_and(Value::is_string) {
                    reasons.push(k);
                }
            }
        }
        if fs::symlink_metadata(p.join("binding.gyp")).is_ok_and(|m| m.is_file()) {
            reasons.push("binding.gyp");
        }
        if !reasons.is_empty() {
            let trusted = json
                .as_ref()
                .and_then(|j| j["name"].as_str())
                .filter(|n| *n == dir_name)
                .map(str::to_string);
            out.flagged.push(Flagged {
                key: key.to_string(),
                trusted_name: trusted,
                reasons,
            });
        }
    }
    modules(&p.join("node_modules"), &format!("{key}/node_modules"), out);
}

/// Applies the policy's input to an npm lockfile (version 2 or 3): every entry other than the
/// root with `hasInstallScript: true`. An entry's name is trusted when the last component of
/// its key and its `name` field, if it has one, agree. `None` for version 1 or text that is
/// not a lockfile.
pub fn scan_npm_lockfile(text: &str) -> Option<ScriptScan> {
    let j: Value = serde_json::from_str(text).ok()?;
    if !matches!(j["lockfileVersion"].as_u64(), Some(2 | 3)) {
        return None;
    }
    let pk = j.get("packages")?.as_object()?;
    let mut out = ScriptScan::default();
    for (key, v) in pk.iter().filter(|(k, _)| !k.is_empty()) {
        out.packages += 1;
        if v["hasInstallScript"].as_bool() != Some(true) {
            continue;
        }
        let by_key = key.rsplit("node_modules/").next().unwrap_or("");
        let trusted = (v["name"].as_str().is_none_or(|n| n == by_key)).then(|| by_key.to_string());
        out.flagged.push(Flagged {
            key: key.clone(),
            trusted_name: trusted,
            reasons: vec!["hasInstallScript"],
        });
    }
    Some(out)
}
