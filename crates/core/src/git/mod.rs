//! Git inspector: typed wrappers over Git subprocesses (backlog item 1.3).
//!
//! Every wrapper runs the pinned Git binary ([`Git::program`]) with `-z`
//! output where Git offers it, so paths with spaces, newlines or non-UTF-8
//! bytes survive intact. Wrappers only read repository state, with two
//! deliberate exceptions that are both Git commands writing private data:
//! [`Git::read_tree_into`] writes a caller-chosen *temporary* index file and
//! refuses to write the repository's own index.
//!
//! # Environment
//!
//! A child never inherits the caller's environment blindly:
//!
//! - Both modes drop the caller's `GIT_CONFIG`, `GIT_CONFIG_PARAMETERS`,
//!   `GIT_CONFIG_COUNT` and every `GIT_CONFIG_KEY_*` and `GIT_CONFIG_VALUE_*`.
//! - The working directory selects the repository by default.
//!   [`Git::honor_repo_env`] restores only the repository selectors from
//!   [`REPO_ENV_VARS`] (such as `GIT_DIR`, `GIT_WORK_TREE` and `GIT_INDEX_FILE`).
//! - [`Git::scrubbed`] additionally clears everything else: no caller `PATH`,
//!   no global or system config, a caller-chosen `HOME`.
//! - `GIT_TERMINAL_PROMPT=0` and `LC_ALL=C` are always set, and every command
//!   runs with `--no-optional-locks`, so inspection never waits for a prompt,
//!   never depends on locale and never writes opportunistically.
//! - Explicit [`Git::env`] overrides apply last, including the clone engine's
//!   settings for command-line `-c` options.
//!
//! Errors carry the Git subcommand, the exit code and a truncated stderr.
//! Never file contents.

mod attr;
mod command;
mod config;
pub mod launcher;
mod rev;
mod status;
#[cfg(test)]
pub(crate) mod testutil;
mod tree;
mod worktree;

pub use attr::{Attr, AttrEntry, AttrSource};
pub(crate) use command::{wait_or_cancel_polling, Waited};
pub use command::{Git, GitError, DEFAULT_GIT_PROGRAM, REPO_ENV_VARS};
pub use config::{diagnostic_key_name, ConfigEntry, ConfigScope, EffectiveConfig};
pub use rev::RepoPaths;
pub use status::{
    BranchInfo, Status, StatusCode, StatusEntry, StatusOptions, SubmoduleState, UntrackedMode,
};
pub use tree::{ObjectKind, TreeEntry};
pub use worktree::{Marker, Worktree, WorktreeHead};
