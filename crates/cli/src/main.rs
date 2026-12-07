//! The `treepool` command line interface (Tadpole).
//!
//! Every command is a client of the daemon's `treepool/0` JSON-RPC API over the Unix
//! socket. The binary decides nothing about repositories itself.

mod args;
mod client;
mod commands;
mod error;
mod render;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use args::{Command, Invocation};
use client::Client;
use commands::Output;
use error::CliError;

/// `$TREEPOOL_SOCKET`, else the per-user location the daemon uses by default.
fn default_socket(env: Option<OsString>, home: Option<PathBuf>) -> Result<PathBuf, CliError> {
    if let Some(s) = env.filter(|s| !s.is_empty()) {
        return Ok(PathBuf::from(s));
    }
    let home = home.ok_or_else(|| {
        CliError::Usage("HOME is not set. Pass --socket <path> or set TREEPOOL_SOCKET.".into())
    })?;
    Ok(home.join("Library/Application Support/Treepool/treepool.sock"))
}

fn run(invocation: &Invocation) -> Result<Output, CliError> {
    let socket = match &invocation.socket {
        Some(s) => s.clone(),
        None => default_socket(
            std::env::var_os("TREEPOOL_SOCKET"),
            std::env::var_os("HOME").map(PathBuf::from),
        )?,
    };
    let client = Client::new(socket);
    match &invocation.command {
        Command::Enroll { path } => commands::enroll(&client, path.as_deref()),
        Command::Pause { repo } => commands::pause(&client, repo.as_deref()),
        Command::Resume { repo } => commands::resume(&client, repo.as_deref()),
        Command::Release { repo } => commands::release(&client, repo.as_deref()),
        Command::Status => commands::status(&client),
        Command::Inventory { repo } => commands::inventory(&client, repo.as_deref()),
        Command::Doctor => commands::doctor(&client),
        Command::Help | Command::Version => unreachable!("handled before run"),
    }
}

fn main() -> ExitCode {
    let invocation = match args::parse(std::env::args().skip(1)) {
        Ok(i) => i,
        Err(e) => {
            // Usage errors are text even when --json was given: the line never parsed.
            eprintln!("{}", e.human());
            return ExitCode::from(e.exit_code());
        }
    };
    match invocation.command {
        Command::Help => {
            println!("{}", args::USAGE);
            return ExitCode::SUCCESS;
        }
        Command::Version => {
            println!("treepool {} (Tadpole)", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    match run(&invocation) {
        Ok(out) => {
            if invocation.json {
                println!("{}", pretty(&out.json));
            } else {
                println!("{}", out.text);
            }
            ExitCode::from(out.code)
        }
        Err(e) => {
            if invocation.json {
                println!("{}", pretty(&e.json()));
            } else {
                eprintln!("{}", e.human());
            }
            ExitCode::from(e.exit_code())
        }
    }
}

fn pretty(v: &serde_json::Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_env_beats_home_default() {
        let got = default_socket(Some("/tmp/x.sock".into()), Some("/Users/a".into())).unwrap();
        assert_eq!(got, PathBuf::from("/tmp/x.sock"));
    }

    #[test]
    fn socket_default_matches_the_daemon() {
        let got = default_socket(None, Some("/Users/a".into())).unwrap();
        assert_eq!(
            got,
            PathBuf::from("/Users/a/Library/Application Support/Treepool/treepool.sock")
        );
    }

    #[test]
    fn no_home_and_no_env_is_a_usage_error() {
        assert!(matches!(
            default_socket(None, None),
            Err(CliError::Usage(_))
        ));
    }
}
