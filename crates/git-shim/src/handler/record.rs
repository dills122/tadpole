//! Where this invocation's outcome goes: always the report, and the spool as
//! well when the repository is enabled.
//!
//! [`Rec::enable_if_marked`] comes before any [`Rec::note`] that should reach the
//! spool. Until it has seen an `enabled` marker there is no spool to write to,
//! and `note` sets the report only. Spooling is best effort: `note` returns
//! nothing, so a line that could not be written changes no answer.

use std::path::{Path, PathBuf};

use super::marker::{read_marker, Marker};
use crate::dispatch::Context;
use crate::report::Outcome;
use crate::spool;

/// Where this invocation's outcome goes: always the report (the explain line),
/// and the spool as well once the repository is known to be enabled.
pub(super) struct Rec<'a> {
    ctx: &'a Context,
    /// The git common directory, once known to be enabled.
    spool_to: Option<PathBuf>,
}

impl<'a> Rec<'a> {
    pub(super) fn new(ctx: &'a Context) -> Self {
        Rec {
            ctx,
            spool_to: None,
        }
    }

    /// Reads the marker of `common` and remembers `common` as the spool's home
    /// when it says `enabled`.
    pub(super) fn enable_if_marked(&mut self, common: &Path) -> Marker {
        let marker = read_marker(common);
        self.spool_to = (marker == Marker::Enabled).then(|| common.to_path_buf());
        marker
    }

    pub(super) fn note(&self, outcome: Outcome) {
        if let Some(common) = &self.spool_to {
            spool::record(common, &outcome, &spool::Launcher::current());
        }
        self.ctx.report.set(outcome);
    }

    /// Records a decline and answers `None` (pass through).
    pub(super) fn decline<T>(&self, why: &'static str) -> Option<T> {
        self.note(Outcome::Declined { why });
        None
    }
}
