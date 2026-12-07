//! Command-line parsing. No dependencies: the grammar is small and fixed.

use std::path::PathBuf;

use crate::error::CliError;

pub const USAGE: &str = "\
Tadpole command line (binary: treepool)

usage: treepool [--json] [--socket <path>] <command> [args]

commands:
  enroll [<path>]      Put the repository containing <path> (default: here) under Tadpole.
  pause [<repo>]       Stop Tadpole creating worktrees in that repository. Git is unchanged.
  resume [<repo>]      Start again after a pause.
  status               Show the service, volumes, coverage and anything needing attention.
  inventory [<repo>]   List repositories and their worktrees.
  release [<repo>]     Take a repository out of Tadpole. Deletes nothing.
  doctor               Check the service and say what to fix.

<repo> is a repository id, its name, or a path inside it (default: here).

options:
  --json               Print one JSON document instead of text. Errors too.
  --socket <path>      Service socket (default: $TREEPOOL_SOCKET, else
                       ~/Library/Application Support/Treepool/treepool.sock).
  -h, --help           Show this text.
  -V, --version        Show the version.

exit codes:
  0  done
  1  unexpected failure (timeout, unreadable reply, local error)
  2  wrong command line
  3  the Tadpole service is not running (a normal state)
  4  the service refused the request and said why
  5  doctor found something that needs a look";

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Enroll { path: Option<String> },
    Pause { repo: Option<String> },
    Resume { repo: Option<String> },
    Release { repo: Option<String> },
    Status,
    Inventory { repo: Option<String> },
    Doctor,
    Help,
    Version,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Invocation {
    pub json: bool,
    pub socket: Option<PathBuf>,
    pub command: Command,
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Invocation, CliError> {
    let mut json = false;
    let mut socket = None;
    let mut positional: Vec<String> = Vec::new();
    let mut help = false;
    let mut version = false;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => json = true,
            "-h" | "--help" => help = true,
            "-V" | "--version" => version = true,
            "--socket" => {
                let v = args
                    .next()
                    .ok_or_else(|| CliError::Usage("--socket needs a path.".into()))?;
                socket = Some(PathBuf::from(v));
            }
            other if other.starts_with("--socket=") => {
                socket = Some(PathBuf::from(&other["--socket=".len()..]));
            }
            other if other.starts_with('-') && other != "-" => {
                return Err(CliError::Usage(format!("Unknown option {other}.")));
            }
            _ => positional.push(arg),
        }
    }
    let make = |command| Invocation {
        json,
        socket: socket.clone(),
        command,
    };
    if help {
        return Ok(make(Command::Help));
    }
    if version {
        return Ok(make(Command::Version));
    }
    let mut positional = positional.into_iter();
    let Some(name) = positional.next() else {
        return Err(CliError::Usage("No command given.".into()));
    };
    let rest: Vec<String> = positional.collect();
    let no_args = |command: Command, rest: &[String]| {
        if rest.is_empty() {
            Ok(make(command))
        } else {
            Err(CliError::Usage(format!("`{name}` takes no arguments.")))
        }
    };
    let one_optional = |rest: &[String]| match rest {
        [] => Ok(None),
        [one] => Ok(Some(one.clone())),
        _ => Err(CliError::Usage(format!(
            "`{name}` takes at most one argument."
        ))),
    };
    match name.as_str() {
        "enroll" => Ok(make(Command::Enroll {
            path: one_optional(&rest)?,
        })),
        "pause" => Ok(make(Command::Pause {
            repo: one_optional(&rest)?,
        })),
        "resume" => Ok(make(Command::Resume {
            repo: one_optional(&rest)?,
        })),
        "release" => Ok(make(Command::Release {
            repo: one_optional(&rest)?,
        })),
        "inventory" => Ok(make(Command::Inventory {
            repo: one_optional(&rest)?,
        })),
        "status" => no_args(Command::Status, &rest),
        "doctor" => no_args(Command::Doctor, &rest),
        "help" => no_args(Command::Help, &rest),
        other => Err(CliError::Usage(format!("Unknown command `{other}`."))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Invocation, CliError> {
        parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn global_flags_may_come_anywhere() {
        let a = p(&["--json", "status"]).unwrap();
        let b = p(&["status", "--json"]).unwrap();
        assert_eq!(a, b);
        assert!(a.json);
    }

    #[test]
    fn socket_forms() {
        assert_eq!(
            p(&["--socket", "/s", "status"]).unwrap().socket,
            Some("/s".into())
        );
        assert_eq!(
            p(&["--socket=/t", "status"]).unwrap().socket,
            Some("/t".into())
        );
        assert!(p(&["status", "--socket"]).is_err());
    }

    #[test]
    fn repo_argument_is_optional() {
        assert_eq!(
            p(&["pause"]).unwrap().command,
            Command::Pause { repo: None }
        );
        assert_eq!(
            p(&["pause", "acme"]).unwrap().command,
            Command::Pause {
                repo: Some("acme".into())
            }
        );
        assert!(p(&["pause", "a", "b"]).is_err());
    }

    #[test]
    fn bad_lines_are_usage_errors() {
        for bad in [&[][..], &["nope"], &["status", "x"], &["--wat", "status"]] {
            assert!(matches!(p(bad), Err(CliError::Usage(_))), "{bad:?}");
        }
    }

    #[test]
    fn help_and_version_win() {
        assert_eq!(p(&["--help"]).unwrap().command, Command::Help);
        assert_eq!(p(&["status", "-V"]).unwrap().command, Command::Version);
    }
}
