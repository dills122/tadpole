//! Recursion guard.
//!
//! The shim sets [`MARKER_ENV`] in the environment of the Git it executes. A
//! shim that finds the marker is nested (a hook, an alias or a child process
//! of Git calling `git` through `PATH`): it parses nothing, dispatches nothing
//! and executes the pinned Git directly. The value is a depth counter so a
//! misconfigured chain of shims ends instead of looping: from [`MAX_DEPTH`] on
//! the shim runs only a Git that is not a shim (fail open, audit C F10), and at
//! [`HARD_LIMIT`] it tries only the fixed system Git.

use std::ffi::{OsStr, OsString};

/// Environment variable marking a process started by the shim.
pub const MARKER_ENV: &str = "TADPOLE_GIT_SHIM_ACTIVE";

/// The name the shim before the rename used. For one release the shim sets and honours both,
/// so an old shim and a new shim on the same `PATH` cannot recurse (R1, change request 1.6).
pub const LEGACY_MARKER_ENV: &str = "TREEPOOL_GIT_SHIM_ACTIVE"; // legacy-name: one-release guard compatibility

/// Nesting depth from which the shim no longer runs its pin as it is: it runs the
/// first Git that is not a shim, or refuses when there is none.
pub const MAX_DEPTH: u32 = 16;

/// Nesting depth at which even unrecognised wrappers on PATH or in the pin
/// are bypassed in favour of system Git.
pub const HARD_LIMIT: u32 = 2 * MAX_DEPTH;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Guard {
    depth: u32,
}

impl Guard {
    /// `marker` is the value of [`MARKER_ENV`], if set. Any value means
    /// nested; one that is not a number counts as depth 1.
    pub fn from_marker(marker: Option<&OsStr>) -> Guard {
        let depth = marker.map_or(0, |m| {
            m.to_str()
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(1)
                .max(1)
        });
        Guard { depth }
    }

    /// Both guard variables: the deeper of the two counts, so a chain through an old and a
    /// new shim is counted once and still ends at [`MAX_DEPTH`].
    pub fn from_markers(new: Option<&OsStr>, old: Option<&OsStr>) -> Guard {
        let (a, b) = (Guard::from_marker(new), Guard::from_marker(old));
        Guard {
            depth: a.depth.max(b.depth),
        }
    }

    pub fn depth(&self) -> u32 {
        self.depth
    }

    /// True when another shim started this process.
    pub fn nested(&self) -> bool {
        self.depth > 0
    }

    pub fn too_deep(&self) -> bool {
        self.depth >= MAX_DEPTH
    }

    /// True from [`HARD_LIMIT`] on, when only system Git is tried.
    pub fn at_hard_limit(&self) -> bool {
        self.depth >= HARD_LIMIT
    }

    /// Value to set for the Git this process executes.
    pub fn child_marker(&self) -> OsString {
        OsString::from(self.depth.saturating_add(1).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn no_marker_is_depth_zero_and_not_nested() {
        let g = Guard::from_marker(None);
        assert_eq!(g.depth(), 0);
        assert!(!g.nested());
    }

    #[test]
    fn a_marker_means_nested_and_counts_up() {
        let g = Guard::from_marker(Some(OsStr::new("1")));
        assert!(g.nested());
        assert_eq!(g.depth(), 1);
        assert_eq!(g.child_marker(), "2");
    }

    #[test]
    fn a_garbage_marker_still_means_nested() {
        let g = Guard::from_marker(Some(OsStr::new("yes please")));
        assert!(g.nested());
        assert_eq!(g.child_marker(), "2");
    }

    #[test]
    fn the_depth_limit_precedes_the_hard_limit() {
        let ok = Guard::from_marker(Some(OsStr::new("15")));
        assert!(!ok.too_deep());
        let deep = Guard::from_marker(Some(OsStr::new("16")));
        assert!(deep.too_deep());
        assert!(!deep.at_hard_limit());
    }

    #[test]
    fn the_hard_limit_is_twice_the_depth_limit() {
        assert!(!Guard::from_marker(Some(OsStr::new("31"))).at_hard_limit());
        assert!(Guard::from_marker(Some(OsStr::new("32"))).at_hard_limit());
        assert!(Guard::from_marker(Some(OsStr::new("4000000000"))).at_hard_limit());
    }
}
