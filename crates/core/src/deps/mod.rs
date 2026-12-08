//! Tier B, item T1a: the dependency key, package-manager detection and the read-only
//! adapters for npm and yarn classic ([design](../../../../docs/design/tier-b-dependency-sharing.md),
//! sections 3 to 8; corrected check rule in `docs/gates/gate-1c.md`, NC-1).
//!
//! This module only **reads**. It never runs an install, never opens a package manager's
//! cache or the user's configuration, and starts a process only through a [`pm::PmRunner`]:
//! `node --version`, `<pm> --version` and the one read-only check (`npm ls --all --offline`,
//! `yarn check --integrity`). Tests use [`pm::ScriptedRunner`], so no process starts.
//!
//! * [`pm`]: detection from the lockfile, the runner trait, the cleaned environment, tool
//!   versions, and the per-manager adapters ([`pm::npm`], [`pm::yarn_classic`]).
//! * [`workspace`]: the workspace shape (sorted `package.json` paths).
//! * [`scripts`]: the install-script policy, applied to a lockfile or an installed tree.
//! * [`key`]: [`key::DepsKey`], computed from the **new worktree's own files**.
//!
//! Every way to say "do nothing" is a [`Refusal`] with the design's section 4.6 code.

use std::fmt;

pub mod clone;
pub mod events;
pub mod hash;
pub mod key;
pub mod pm;
pub mod scripts;
pub mod seed;
pub mod stage;
pub mod status;
pub mod verify;
pub mod workspace;

#[cfg(test)]
mod tests {
    mod faults;
    mod key;
    mod seed;
    mod writer;
}

/// Why Tier B does nothing for a worktree. Each variant maps to one section 4.6 reason code
/// ([`Refusal::code`]); the text is for logs, never for Git's output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// No lockfile.
    NoPm,
    /// More than one lockfile (of any package manager).
    TwoLockfiles,
    /// pnpm, bun, yarn berry or an npm lockfile version we do not read. The text names which.
    PmUnsupported(&'static str),
    /// The package manager is not on `PATH`.
    PmMissingOnPath,
    /// The package manager's version is not readable or not the supported major.
    PmVersionUnknown,
    /// `node` is missing or its version is not readable.
    NodeUnknown,
    /// A workspace layout we cannot list safely (the text says why).
    WorkspaceUnmappable(String),
    /// The scripts policy refuses a package (the text names the count).
    ScriptsNeeded(String),
    /// A file we need could not be read, or is not a plain file.
    IoError(String),
}

impl Refusal {
    /// The stable reason code of design section 4.6.
    pub fn code(&self) -> &'static str {
        match self {
            Refusal::NoPm => "no_pm",
            Refusal::TwoLockfiles => "two_lockfiles",
            Refusal::PmUnsupported(_) => "pm_unsupported",
            Refusal::PmMissingOnPath => "pm_missing_on_path",
            Refusal::PmVersionUnknown => "pm_version_unknown",
            Refusal::NodeUnknown => "node_unknown",
            Refusal::WorkspaceUnmappable(_) => "workspace_unmappable",
            Refusal::ScriptsNeeded(_) => "scripts_needed",
            Refusal::IoError(_) => "io_error",
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::NoPm => write!(f, "no_pm: no lockfile"),
            Refusal::TwoLockfiles => write!(f, "two_lockfiles: more than one lockfile"),
            Refusal::PmUnsupported(what) => write!(f, "pm_unsupported: {what}"),
            Refusal::PmMissingOnPath => write!(f, "pm_missing_on_path: package manager not found"),
            Refusal::PmVersionUnknown => {
                write!(f, "pm_version_unknown: package manager version not usable")
            }
            Refusal::NodeUnknown => write!(f, "node_unknown: node missing or version unreadable"),
            Refusal::WorkspaceUnmappable(why) => write!(f, "workspace_unmappable: {why}"),
            Refusal::ScriptsNeeded(why) => write!(f, "scripts_needed: {why}"),
            Refusal::IoError(why) => write!(f, "io_error: {why}"),
        }
    }
}

impl std::error::Error for Refusal {}

/// Lowercase hex of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}
