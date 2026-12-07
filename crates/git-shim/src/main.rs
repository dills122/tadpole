//! The scoped `git` shim binary. See the library docs.

fn main() -> std::process::ExitCode {
    treepool_git_shim::entry::run(&treepool_git_shim::handler::CloneHandler)
}
