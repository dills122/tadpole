//! Tadpole core: domain types and storage backends.

pub mod backend;
pub mod classify;
pub mod clone;
pub mod deps;
pub mod git;
pub mod space;
pub mod types;

/// Crate name, used by the scaffold smoke test until real types land (item 0.2).
pub const CRATE_NAME: &str = "tadpole-core";

#[cfg(test)]
#[path = "../../test_child.rs"]
mod test_child;
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panicking_fixture_reaps_its_child() {
        let child =
            test_child::TestChild::spawn(std::process::Command::new("/bin/sleep").arg("30"));
        let pid = child.id() as i32;
        let result = std::panic::catch_unwind(move || {
            let _child = child;
            panic!("fixture failed");
        });
        assert!(result.is_err());
        // SAFETY: signal zero checks existence without signalling the process.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
    }

    #[test]
    fn crate_name_is_stable() {
        assert_eq!(CRATE_NAME, "tadpole-core");
    }
}
