//! Upgrade and rollback. When `tadpole setup` finds that the programs it would place differ from
//! the installed ones, it follows the order of the cut-over that was measured on 2026-12-08:
//! freeze checks, record BEFORE, stop the app (unless `--keep-app`) and the service (BEFORE
//! anything is replaced), keep one previous version and a copy of the service's state in
//! `~/.tadpole/previous/`, replace the programs (the `binaries` and `shim` steps, which keep the
//! pinned Git), start the service (the daemon alone migrates its state), then verify against
//! BEFORE. A failed check stops with the way back: `tadpole setup --rollback`, or, for a version
//! that setup no longer puts back ([`early_alpha`]), how to install it again.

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
