//! The `treepool` command line interface.

/// Message printed by the scaffold binary until the real implementation lands.
fn banner() -> &'static str {
    "treepool: not implemented"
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
        assert!(banner().starts_with("treepool"));
    }
}
