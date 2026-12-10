//! npm: lockfile reading and the one read-only check.
//!
//! The product's npm check is `npm ls --all --offline` alone. `npm install --dry-run` is
//! never run: on a clone it rewrote `node_modules/.package-lock.json`. The lockfile-against-tree
//! verifier of the gate-1c corrected rule (NC-1) had no product caller and was archived on
//! 2026-12-09 (tag `archive/npm-verify-tree-2026-12-09`).

use std::collections::BTreeSet;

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

/// Lockfile versions 2 and 3 carry the flat `packages` map the key and the scripts policy
/// read. Version 1 is refused.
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
