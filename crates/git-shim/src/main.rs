//! The scoped `git` shim binary. See the library docs.

fn main() -> std::process::ExitCode {
    tadpole_git_shim::entry::run(&tadpole_git_shim::handler::CloneHandler)
}
