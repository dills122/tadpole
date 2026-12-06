//! E0 census tooling (backlog v2, item E0).
//!
//! Aggregates only. Nothing here prints a path, a file name or file contents:
//! reports carry counts, byte totals, class labels and repo numbers (R1, R2, ...).
//! The mapping from repo numbers to repositories lives outside Git.
//!
//! - [`repo`]: tracked and ignored bytes, worktree count and the eligibility
//!   engine's decision (the real `gather_facts` and `decide` from `treepool-core`)
//!   sampled across history.
//! - [`dup`]: read-only measure of byte-identical duplication across the existing
//!   worktrees of one repository.
//! - [`claims`]: synthetic fixtures for the Git LFS and husky claims.
//! - [`fixtures`]: disposable repositories (Git global and system config off).

pub mod claims;
pub mod dup;
pub mod fixtures;
pub mod gitcmd;
pub mod repo;
