//! Treepool core: domain types and storage backends.

pub mod backend;
pub mod classify;
pub mod clone;
pub mod deps;
pub mod git;
pub mod space;
pub mod types;

/// Crate name, used by the scaffold smoke test until real types land (item 0.2).
pub const CRATE_NAME: &str = "treepool-core";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_stable() {
        assert_eq!(CRATE_NAME, "treepool-core");
    }
}
