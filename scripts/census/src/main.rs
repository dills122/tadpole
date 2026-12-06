//! `census` command line. Output is one JSON object per line, aggregates only.
//!
//! ```text
//! census repo   --id R1 --class "npm, mid-size" [--samples N] <repo-dir>
//! census dup    --id R1 --class "npm, mid-size" <repo-dir>
//! census claims                      # synthetic LFS and husky claims
//! ```
//!
//! Paths are inputs only and are never printed.

use std::path::PathBuf;
use std::process::ExitCode;

use treepool_census::claims;
use treepool_census::dup;
use treepool_census::repo::{self, Options, RepoInput};

fn usage() -> ExitCode {
    eprintln!("usage: census repo|dup --id R<n> --class <label> [--samples N] <repo-dir>\n       census claims");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(cmd) = args.next() else {
        return usage();
    };
    if cmd == "claims" {
        let tmp = match tempfile::tempdir() {
            Ok(t) => t,
            Err(_) => return ExitCode::FAILURE,
        };
        for c in claims::run_all(tmp.path()) {
            println!("{c}");
        }
        return ExitCode::SUCCESS;
    }
    if cmd != "repo" && cmd != "dup" {
        return usage();
    }
    let (mut id, mut class, mut samples, mut path) = (None, None, 10usize, None);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--id" => id = args.next(),
            "--class" => class = args.next(),
            "--samples" => samples = args.next().and_then(|s| s.parse().ok()).unwrap_or(10),
            _ => path = Some(PathBuf::from(a)),
        }
    }
    let (Some(id), Some(class), Some(path)) = (id, class, path) else {
        return usage();
    };
    // Fixtures set GIT_CONFIG_GLOBAL=/dev/null to isolate; real runs keep the
    // caller's config on purpose, so the answer is what the user's Git would do.
    let opts = Options {
        samples,
        scrub_home: None,
    };
    let input = RepoInput {
        id: &id,
        class: &class,
        path: &path,
    };
    let result = if cmd == "repo" {
        repo::census(&input, &opts)
    } else {
        dup::measure(&input, &opts)
    };
    match result {
        Ok(v) => {
            println!("{v}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            // The error text is built from subcommand names and exit codes only.
            eprintln!("{id}: {e}");
            ExitCode::FAILURE
        }
    }
}
