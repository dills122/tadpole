//! The `treepoold` background service.

#[allow(dead_code)] // Wired into the server by item 2.2.
mod registry;

/// Message printed by the scaffold binary until the real implementation lands.
fn banner() -> &'static str {
    "treepoold: not implemented"
}

fn main() -> std::process::ExitCode {
    eprintln!("{}", banner());
    std::process::ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banner_names_the_binary() {
        assert!(banner().starts_with("treepoold"));
    }
}
