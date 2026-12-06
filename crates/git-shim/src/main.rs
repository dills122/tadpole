//! The scoped `git` shim. Exits non-zero until implemented (item 1.6) so a stray copy on PATH can never pass for real git.

/// Message printed by the scaffold binary until the real implementation lands.
fn banner() -> &'static str {
    "git: not implemented"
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
        assert!(banner().starts_with("git"));
    }
}
