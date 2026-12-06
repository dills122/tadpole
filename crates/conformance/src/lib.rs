//! Treepool conformance: fixtures, oracle and scenario runner.

pub mod clone_arm;
pub mod fixtures;
pub mod oracle;
pub mod parity;
pub mod physical;
pub mod runner;
pub mod swarm;

/// Crate name, used by the scaffold smoke test until real harness code lands.
pub const CRATE_NAME: &str = "treepool-conformance";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_stable() {
        assert_eq!(CRATE_NAME, "treepool-conformance");
    }
}
