//! Upgrade and rollback. When `tadpole setup` finds that the programs it would place differ from
//! the installed ones, it follows the order of the cut-over that was measured on 2026-12-08:
//! freeze checks, record BEFORE, stop the app (unless `--keep-app`) and the service (BEFORE
//! anything is replaced), keep one previous version and a copy of the service's state in
//! `~/.tadpole/previous/`, replace the programs (the `binaries` and `shim` steps, which keep the
//! pinned Git), start the service (the daemon alone migrates its state), then verify against
//! BEFORE. A failed check stops with the way back: `tadpole setup --rollback`, or, for a version
//! that setup no longer puts back ([`early_alpha`]), how to install it again.
//!
//! # Where things are
//!
//! A module may use the ones before it in this list, never one after it. (`snapshot` runs `tadpole
//! doctor`, and that one uses `programs`.)
//!
//! - `version`: which of two versions is newer, and which ones setup does not go back to.
//! - `snapshot`: what is true of the installation, to compare before and after.
//! - `programs`: the installed programs against the new ones, the recorded ones and the app's.
//! - `kept`: the one previous version, and **when it must not be replaced**.
//! - `reinstall`: how to use an early version again, in words.
//! - `gate`: is an update pending, is it held, may it finish by itself?
//! - `prep` and `verify`: the first and the last step of an upgrade. The steps that replace the
//!   programs and start the service run between them (`setup::steps`).
//! - `restore_state`: puts the saved state of the service back.
//! - `retire` and `rollback`: `--retire-rollback` and `--rollback`.

// The modules below name these through `super`, as they did when they were this file.
use super::record::lock_and_recheck;
use super::{manifest, steps_files, PrepFailure};

mod gate;
mod kept;
mod prep;
mod programs;
mod reinstall;
mod restore_state;
mod retire;
mod rollback;
mod snapshot;
mod verify;
mod version;

pub(crate) use gate::HOLD_FILE;
pub(super) use gate::{clear_hold, update_object, upgrade_only_gate, Gate};
pub(super) use kept::prep_done;
pub(crate) use kept::{REPLACED_COPY, UNFINISHED_COPY};
pub use prep::UpgradePrep;
pub use programs::programs_differ;
pub(super) use programs::upgrade_pending;
pub(super) use reinstall::way_back_after_failure;
pub use retire::retire;
pub use rollback::rollback;
#[cfg(test)]
pub use snapshot::Snapshot;
pub use snapshot::{RealUpgrader, Upgrader};
pub use verify::UpgradeVerify;
pub(crate) use version::early_alpha;
#[cfg(test)]
pub(crate) use version::version_order;
