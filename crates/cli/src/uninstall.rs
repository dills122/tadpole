//! `tadpole uninstall [--dry-run] [--yes] [--purge]`: undo what `tadpole setup` did, as recorded
//! in `~/.tadpole/install.json`, and nothing else. A file setup placed is removed only while it
//! is still byte for byte what setup recorded; anything else is left, and said. It is safe to
//! stop half way and to run again: each step records its progress in the manifest, and the
//! manifest itself goes last. It never deletes a repository or a worktree.
//!
//! # Where things are
//!
//! A module may use the ones before it in this list, never one after it. All of them use the types
//! and small helpers of this file.
//!
//! - `repos`: which repositories `--purge` releases, and which it only names.
//! - `words`: what uninstall says.
//! - `placed`: removes a file only while it is the one setup placed.
//! - `plan`: the steps, **their order**, and how each is done.
//! - `run`: refuses, shows the plan, asks, takes the lock and carries the plan out.

use std::fs;
use std::path::{Path, PathBuf};

use crate::setup::Services;

mod placed;
mod plan;
mod repos;
mod run;
#[cfg(test)]
mod tests;
mod words;

pub use repos::{Purger, RealPurger};
pub use run::run;

/// What the user asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    pub dry_run: bool,
    pub yes: bool,
    pub purge: bool,
}

/// This account and this machine.
pub struct Env<'a> {
    pub home: PathBuf,
    pub services: &'a dyn Services,
    pub purger: &'a dyn Purger,
}

/// What one step of uninstall did.
enum Done {
    Removed(String),
    /// Left in place on purpose (it changed, or was never ours), and why.
    Left(String),
}

fn tilde(home: &Path, path: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// The same file on disk (a path through `/tmp` and one through `/private/tmp`, say).
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}

fn purge_dirs(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join("Library/Application Support/Tadpole"),
        home.join("Library/Logs/Tadpole"),
    ]
}
