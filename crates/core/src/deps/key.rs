//! [`DepsKey`]: everything that decides whether a seed may be used for a worktree
//! (design section 4.1, C3a). Computed from the **new worktree's own files**, never from the
//! seed's source: a seed is used only if the two keys are equal.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::Path;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::pm::{detect, npm, resolve_versions, CleanEnv, PmKind, PmRunner};
use super::scripts::ScriptsPolicy;
use super::{hex, workspace, Refusal};

/// The configuration files whose content is part of the key (design 4.1). A file that is
/// absent is absent from the key; an empty file is not the same as none.
pub const CONFIG_FILES: [&str; 4] = [".npmrc", ".yarnrc", ".nvmrc", ".node-version"];

/// Hex characters of each configuration file's SHA-256 kept in the key.
const CONFIG_HASH_CHARS: usize = 16;

/// A lockfile larger than this is refused rather than read into memory.
const MAX_LOCKFILE_BYTES: u64 = 256 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepsKey {
    /// The lockfile's file name.
    pub lockfile: String,
    /// SHA-256 of the lockfile, lowercase hex.
    pub lockfile_sha256: String,
    pub pm: PmKind,
    /// The package manager's exact version, for example `10.9.9`.
    pub pm_version: String,
    /// node's exact version without the leading `v`.
    pub node_version: String,
    /// `std::env::consts::OS`, for example `macos`.
    pub platform: String,
    /// `std::env::consts::ARCH`, for example `aarch64`.
    pub arch: String,
    pub scripts_policy: ScriptsPolicy,
    /// The sorted `package.json` paths of the project and its workspace members.
    pub workspace: Vec<String>,
    /// File name to the first 16 hex characters of its SHA-256.
    pub config: BTreeMap<String, String>,
}

impl DepsKey {
    /// The exact text the key's hash is taken over: one `name=value` line per component, in a
    /// fixed order, every value JSON-escaped. Changing any component changes this text.
    pub fn canonical(&self) -> String {
        let s = |v: &str| serde_json::to_string(v).expect("a string always serializes");
        let mut out = String::from("treepool-deps-key/1\n"); // legacy-name: hash domain, changing it invalidates every seed on disk
        let mut line = |k: &str, v: String| {
            out.push_str(k);
            out.push('=');
            out.push_str(&v);
            out.push('\n');
        };
        line("lockfile", s(&self.lockfile));
        line("lockfile_sha256", s(&self.lockfile_sha256));
        line("pm", s(self.pm.name()));
        line("pm_version", s(&self.pm_version));
        line("node_version", s(&self.node_version));
        line("platform", s(&self.platform));
        line("arch", s(&self.arch));
        line("scripts_policy", s(self.scripts_policy.key_str()));
        line(
            "workspace",
            serde_json::to_string(&self.workspace).expect("strings serialize"),
        );
        line(
            "config",
            serde_json::to_string(&self.config).expect("strings serialize"),
        );
        out
    }

    /// SHA-256 of [`DepsKey::canonical`], lowercase hex: the seed's directory name.
    pub fn hex(&self) -> String {
        hex(&Sha256::digest(self.canonical().as_bytes()))
    }

    /// The key as a JSON object for the seed's marker, with its own hash under `"hash"`.
    pub fn to_json(&self) -> Value {
        json!({
            "lockfile": self.lockfile,
            "lockfile_sha256": self.lockfile_sha256,
            "pm": self.pm.name(),
            "pm_version": self.pm_version,
            "node_version": self.node_version,
            "platform": self.platform,
            "arch": self.arch,
            "scripts_policy": self.scripts_policy.key_str(),
            "workspace": self.workspace,
            "config": self.config,
            "hash": self.hex(),
        })
    }
}

/// Computes the key for the project in `project` (the directory with `package.json` and the
/// lockfile, normally the new worktree's root).
///
/// Order matters for safety: everything that can refuse **without a process** (detection, the
/// lockfile version, the workspace shape, the configuration files) runs first, so an
/// unsupported repository starts nothing. Then exactly two processes, `node --version` and
/// `<pm> --version`, through `runner` with the cleaned `env`.
///
/// The install-script policy is part of the key but is not applied here: the lockfile and the
/// installed tree are checked against it by [`super::scripts`] at capture.
pub fn compute_key(
    project: &Path,
    runner: &dyn PmRunner,
    env: &CleanEnv,
    policy: ScriptsPolicy,
) -> Result<DepsKey, Refusal> {
    let det = detect(project)?;
    let lock = read_regular(&project.join(det.lockfile), MAX_LOCKFILE_BYTES)?;
    if det.kind == PmKind::Npm {
        let text = String::from_utf8_lossy(&lock);
        if !npm::lockfile_supported(&text) {
            return Err(Refusal::PmUnsupported("npm-lockfile-version"));
        }
    }
    let workspace = workspace::shape(project)?;
    let mut config = BTreeMap::new();
    for name in CONFIG_FILES {
        let p = project.join(name);
        match fs::symlink_metadata(&p) {
            Ok(_) => {
                let bytes = read_regular(&p, 16 << 20)?;
                let h = hex(&Sha256::digest(&bytes));
                config.insert(name.to_string(), h[..CONFIG_HASH_CHARS].to_string());
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Refusal::IoError(format!("{name}: {e}"))),
        }
    }
    let versions = resolve_versions(runner, env, project, det.kind)?;
    Ok(DepsKey {
        lockfile: det.lockfile.to_string(),
        lockfile_sha256: hex(&Sha256::digest(&lock)),
        pm: det.kind,
        pm_version: versions.pm,
        node_version: versions.node,
        platform: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        scripts_policy: policy,
        workspace,
        config,
    })
}

/// Reads a regular file (not a symlink) of at most `max` bytes.
fn read_regular(p: &Path, max: u64) -> Result<Vec<u8>, Refusal> {
    let name = p
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let io = |e: std::io::Error| Refusal::IoError(format!("{name}: {e}"));
    let m = fs::symlink_metadata(p).map_err(io)?;
    if !m.file_type().is_file() {
        return Err(Refusal::IoError(format!("{name} is not a regular file")));
    }
    if m.len() > max {
        return Err(Refusal::IoError(format!(
            "{name} is larger than {max} bytes"
        )));
    }
    let mut buf = Vec::with_capacity(m.len() as usize);
    fs::File::open(p)
        .and_then(|f| f.take(max).read_to_end(&mut buf))
        .map_err(io)?;
    Ok(buf)
}
