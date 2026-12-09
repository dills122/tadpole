//! Command-line parsing. No dependencies: the grammar is small and fixed.

use std::path::PathBuf;

use crate::error::CliError;

pub const USAGE: &str = "\
Tadpole command line (binary: tadpole)

usage: tadpole [--json] [--socket <path>] <command> [args]

commands:
  enroll [<path>]      Put the repository containing <path> (default: here) under Tadpole.
  pause [<repo>]       Stop Tadpole creating worktrees in that repository. Git is unchanged.
  resume [<repo>]      Start again after a pause.
  status               Show the service, volumes, coverage and anything needing attention.
  inventory [<repo>]   List repositories and their worktrees.
  settings [get [<repo>]]
                       Show the app settings, the per-repository overrides and, with <repo>, what
                       applies to it. Reads only.
  settings set inactivity_days <days|default> [--repo <repo>]
                       Change after how many days without activity a worktree counts as idle
                       (default: 14). With --repo it is that repository's own number; `default`
                       gives it the app default back. Changes nothing else.
  release [<repo>]     Take a repository out of Tadpole. Deletes nothing.
    --purge            Also remove the repository's `tadpole/` state directory
                       (journal, marker). Refuses while kept copies of files
                       (`conflicts/`, `swap/`) or unfinished operations are in it. Asks first; add --yes to skip the question.
                       Never deletes worktrees or the repository itself.
  coverage             Show which launchers and worktrees Tadpole saw, and what it handed to Git.
  deps status [<path>] Show Tadpole's dependency seeds for the repository containing <path>
                       (default: here): count, size, age, what was done or refused, and the
                       command that removes them. Reads only; works without the service.
  doctor               Check the shim, the service and the repository markers; say what to fix.
    --shim-dir <dir>   Also check the shim installed in <dir> (default: look along PATH).
  shim install --dir <dir>
                       Copy the Tadpole git shim into <dir> as `git`, pin the real Git, and
                       print the one `export PATH=...` line for this terminal. Never touches PATH.
    --shim <path>      The shim binary to copy (default: the `git` next to this program).
  service start        Start the Tadpole service (runs `tadpoled`): as a background child process,
                       or through its launchd agent once `service install` has been run.
  service stop         Stop it again. Never installs a login item or launchd job by itself.
  service status       Say whether the service is running, how (launchd agent or manual process)
                       and since when. Exit 3 when it is not running.
  service install      Opt in: make the service start by itself at login and after a restart, as a
                       launchd user agent (io.github.dills122.tadpole.service) in
                       ~/Library/LaunchAgents. Refuses as root and off macOS. Safe to repeat.
  service uninstall    Undo `service install`: unload the agent and delete the file it wrote.
                       Leaves the service's state, logs and the shim in place.
  app install-login    Opt in: open ~/.tadpole/Tadpole.app at every login (a launchd user agent,
                       io.github.dills122.tadpole.app). Needs the bundle: scripts/make-app-bundle.sh.
  app uninstall-login  Undo it. Does not quit the app or delete the bundle.
    --dir <dir>        Where the service keeps its socket, registry, log and pid file
                       (default: ~/Library/Application Support/Tadpole, where
                       `tadpole status` and the app look).
    --daemon <path>    The `tadpoled` to run (default: the one next to this program).

<repo> is a repository id, its name, or a path inside it (default: here).

options:
  --json               Print one JSON document instead of text. Errors too.
  --socket <path>      Service socket (default: $TADPOLE_SOCKET, else
                       ~/Library/Application Support/Tadpole/tadpole.sock).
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
    Enroll {
        path: Option<String>,
    },
    Pause {
        repo: Option<String>,
    },
    Resume {
        repo: Option<String>,
    },
    Release {
        repo: Option<String>,
        purge: bool,
        yes: bool,
    },
    Status,
    Inventory {
        repo: Option<String>,
    },
    /// `settings [get [<repo>]]`.
    Settings {
        repo: Option<String>,
    },
    /// `settings set <key> <value> [--repo <repo>]`.
    SettingsSet {
        key: String,
        value: String,
        repo: Option<String>,
    },
    Coverage,
    Doctor {
        shim_dir: Option<String>,
    },
    DepsStatus {
        path: Option<String>,
    },
    ShimInstall {
        dir: String,
        shim: Option<String>,
    },
    ServiceStart {
        dir: Option<String>,
        daemon: Option<String>,
    },
    ServiceStop {
        dir: Option<String>,
    },
    ServiceStatus {
        dir: Option<String>,
    },
    ServiceInstall {
        dir: Option<String>,
        daemon: Option<String>,
    },
    ServiceUninstall {
        dir: Option<String>,
    },
    AppInstallLogin,
    AppUninstallLogin,
    Help,
    Version,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Invocation {
    pub json: bool,
    pub socket: Option<PathBuf>,
    pub command: Command,
}

/// Check a `settings set` line before anything is sent. Only `inactivity_days` can be set
/// here: a whole number of days, at least 1; `default` clears a repository's own number.
fn settings_value(key: &str, value: &str, for_repo: bool) -> Result<(), CliError> {
    if key != "inactivity_days" {
        return Err(CliError::Usage(format!(
            "`{key}` cannot be set here. The setting you can change is `inactivity_days`."
        )));
    }
    if value == "default" {
        return if for_repo {
            Ok(())
        } else {
            Err(CliError::Usage(
                "`default` only applies with --repo <repo> (it gives the repository back the app default). Give a number of days.".into(),
            ))
        };
    }
    // The cleanup policy ignores anything above this (it falls back to its default), so a
    // larger number would be accepted, stored and then silently not used.
    const MAX_DAYS: u32 = tadpole_core::classify::activity::MAX_INACTIVITY_DAYS;
    match value.parse::<u32>() {
        Ok(n) if (1..=MAX_DAYS).contains(&n) => Ok(()),
        _ => Err(CliError::Usage(format!(
            "`inactivity_days` is a whole number of days from 1 to {MAX_DAYS} (or `default` with --repo). Got `{value}`."
        ))),
    }
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Invocation, CliError> {
    let mut json = false;
    let mut socket = None;
    let mut positional: Vec<String> = Vec::new();
    // Per-command options; each is checked against the command below.
    let mut dir = None;
    let mut shim = None;
    let mut daemon = None;
    let mut shim_dir = None;
    let mut repo_opt = None;
    let mut purge = false;
    let mut yes = false;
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
            "--purge" => purge = true,
            "--yes" | "-y" => yes = true,
            "--dir" | "--shim" | "--daemon" | "--shim-dir" | "--repo" => {
                let v = args
                    .next()
                    .ok_or_else(|| CliError::Usage(format!("{arg} needs a value.")))?;
                match arg.as_str() {
                    "--dir" => dir = Some(v),
                    "--shim" => shim = Some(v),
                    "--daemon" => daemon = Some(v),
                    "--repo" => repo_opt = Some(v),
                    _ => shim_dir = Some(v),
                }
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
    // An option given to a command that does not take it is a mistake, not a no-op.
    let only = |allowed: &[&str]| -> Result<(), CliError> {
        let given = [
            ("--dir", dir.is_some()),
            ("--shim", shim.is_some()),
            ("--daemon", daemon.is_some()),
            ("--shim-dir", shim_dir.is_some()),
            ("--repo", repo_opt.is_some()),
            ("--purge", purge),
            ("--yes", yes),
        ];
        match given
            .iter()
            .find(|(flag, set)| *set && !allowed.contains(flag))
        {
            Some((flag, _)) => Err(CliError::Usage(format!(
                "`{flag}` does not apply to `{name}`."
            ))),
            None => Ok(()),
        }
    };
    let no_args = |command: Command, rest: &[String]| {
        only(&[])?;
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
        "enroll" => {
            only(&[])?;
            Ok(make(Command::Enroll {
                path: one_optional(&rest)?,
            }))
        }
        "pause" => {
            only(&[])?;
            Ok(make(Command::Pause {
                repo: one_optional(&rest)?,
            }))
        }
        "resume" => {
            only(&[])?;
            Ok(make(Command::Resume {
                repo: one_optional(&rest)?,
            }))
        }
        "release" => {
            only(&["--purge", "--yes"])?;
            if yes && !purge {
                return Err(CliError::Usage(
                    "`--yes` only answers the question `--purge` asks.".into(),
                ));
            }
            Ok(make(Command::Release {
                repo: one_optional(&rest)?,
                purge,
                yes,
            }))
        }
        "inventory" => {
            only(&[])?;
            Ok(make(Command::Inventory {
                repo: one_optional(&rest)?,
            }))
        }
        "settings" => match rest.as_slice() {
            [] => {
                only(&[])?;
                Ok(make(Command::Settings { repo: None }))
            }
            [sub] if sub == "get" => {
                only(&[])?;
                Ok(make(Command::Settings { repo: None }))
            }
            [sub, repo] if sub == "get" => {
                only(&[])?;
                Ok(make(Command::Settings {
                    repo: Some(repo.clone()),
                }))
            }
            [sub, key, value] if sub == "set" => {
                only(&["--repo"])?;
                settings_value(key, value, repo_opt.is_some())?;
                Ok(make(Command::SettingsSet {
                    key: key.clone(),
                    value: value.clone(),
                    repo: repo_opt.clone(),
                }))
            }
            _ => Err(CliError::Usage(
                "Use `tadpole settings`, `tadpole settings get [<repo>]` or `tadpole settings set inactivity_days <days|default> [--repo <repo>]`."
                    .into(),
            )),
        },
        "status" => no_args(Command::Status, &rest),
        "coverage" => no_args(Command::Coverage, &rest),
        "doctor" => {
            only(&["--shim-dir"])?;
            if !rest.is_empty() {
                return Err(CliError::Usage("`doctor` takes no arguments.".into()));
            }
            Ok(make(Command::Doctor { shim_dir }))
        }
        "help" => no_args(Command::Help, &rest),
        "deps" => {
            only(&[])?;
            match rest.as_slice() {
                [sub] if sub == "status" => Ok(make(Command::DepsStatus { path: None })),
                [sub, path] if sub == "status" => Ok(make(Command::DepsStatus {
                    path: Some(path.clone()),
                })),
                _ => Err(CliError::Usage(
                    "Use `tadpole deps status [<path>]`.".into(),
                )),
            }
        }
        "shim" => {
            only(&["--dir", "--shim"])?;
            match rest.as_slice() {
                [sub] if sub == "install" => {
                    let dir = dir.clone().ok_or_else(|| {
                        CliError::Usage(
                            "`shim install` needs --dir <dir>: the directory to put the shim in. \
                             Tadpole never picks a directory on your PATH for you."
                                .into(),
                        )
                    })?;
                    Ok(make(Command::ShimInstall {
                        dir,
                        shim: shim.clone(),
                    }))
                }
                _ => Err(CliError::Usage(
                    "Use `tadpole shim install --dir <dir>`.".into(),
                )),
            }
        }
        "service" => {
            only(&["--dir", "--daemon"])?;
            let no_daemon = |sub: &str| {
                if daemon.is_some() {
                    Err(CliError::Usage(format!(
                        "`--daemon` does not apply to `service {sub}`."
                    )))
                } else {
                    Ok(())
                }
            };
            match rest.as_slice() {
                [sub] if sub == "start" => Ok(make(Command::ServiceStart {
                    dir: dir.clone(),
                    daemon: daemon.clone(),
                })),
                [sub] if sub == "install" => Ok(make(Command::ServiceInstall {
                    dir: dir.clone(),
                    daemon: daemon.clone(),
                })),
                [sub] if sub == "stop" => {
                    no_daemon("stop")?;
                    Ok(make(Command::ServiceStop { dir: dir.clone() }))
                }
                [sub] if sub == "status" => {
                    no_daemon("status")?;
                    Ok(make(Command::ServiceStatus { dir: dir.clone() }))
                }
                [sub] if sub == "uninstall" => {
                    no_daemon("uninstall")?;
                    Ok(make(Command::ServiceUninstall { dir: dir.clone() }))
                }
                _ => Err(CliError::Usage(
                    "Use `tadpole service start`, `stop`, `status`, `install` or `uninstall`."
                        .into(),
                )),
            }
        }
        "app" => {
            only(&[])?;
            match rest.as_slice() {
                [sub] if sub == "install-login" => Ok(make(Command::AppInstallLogin)),
                [sub] if sub == "uninstall-login" => Ok(make(Command::AppUninstallLogin)),
                _ => Err(CliError::Usage(
                    "Use `tadpole app install-login` or `tadpole app uninstall-login`.".into(),
                )),
            }
        }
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

    #[test]
    fn release_purge_and_yes() {
        assert_eq!(
            p(&["release", "--purge", "--yes", "acme"]).unwrap().command,
            Command::Release {
                repo: Some("acme".into()),
                purge: true,
                yes: true
            }
        );
        assert_eq!(
            p(&["release"]).unwrap().command,
            Command::Release {
                repo: None,
                purge: false,
                yes: false
            }
        );
        // --yes alone would be a silent no-op; refuse it.
        assert!(p(&["release", "--yes"]).is_err());
        assert!(p(&["pause", "--purge"]).is_err());
    }

    #[test]
    fn shim_install_needs_a_directory() {
        assert_eq!(
            p(&["shim", "install", "--dir", "/d"]).unwrap().command,
            Command::ShimInstall {
                dir: "/d".into(),
                shim: None
            }
        );
        let err = p(&["shim", "install"]).unwrap_err().human();
        assert!(err.contains("--dir"), "{err}");
        assert!(p(&["shim"]).is_err());
        assert!(p(&["shim", "uninstall", "--dir", "/d"]).is_err());
        assert!(p(&["shim", "install", "--dir"]).is_err());
    }

    #[test]
    fn service_subcommands() {
        assert_eq!(
            p(&["service", "start"]).unwrap().command,
            Command::ServiceStart {
                dir: None,
                daemon: None
            }
        );
        assert_eq!(
            p(&["service", "stop", "--dir", "/s"]).unwrap().command,
            Command::ServiceStop {
                dir: Some("/s".into())
            }
        );
        assert_eq!(
            p(&["service", "install", "--dir", "/s", "--daemon", "/d"])
                .unwrap()
                .command,
            Command::ServiceInstall {
                dir: Some("/s".into()),
                daemon: Some("/d".into())
            }
        );
        assert_eq!(
            p(&["service", "uninstall"]).unwrap().command,
            Command::ServiceUninstall { dir: None }
        );
        assert_eq!(
            p(&["service", "status", "--dir", "/s"]).unwrap().command,
            Command::ServiceStatus {
                dir: Some("/s".into())
            }
        );
        assert!(p(&["service", "uninstall", "--daemon", "/x"]).is_err());
        assert!(p(&["service", "status", "--daemon", "/x"]).is_err());
        assert!(p(&["service"]).is_err());
        assert!(p(&["service", "restart"]).is_err());
        assert!(p(&["service", "stop", "--daemon", "/x"]).is_err());
        assert!(p(&["status", "--dir", "/x"]).is_err());
    }

    #[test]
    fn app_login_subcommands() {
        assert_eq!(
            p(&["app", "install-login"]).unwrap().command,
            Command::AppInstallLogin
        );
        assert_eq!(
            p(&["app", "uninstall-login"]).unwrap().command,
            Command::AppUninstallLogin
        );
        assert!(p(&["app"]).is_err());
        assert!(p(&["app", "install"]).is_err());
        assert!(p(&["app", "install-login", "--dir", "/x"]).is_err());
    }

    #[test]
    fn doctor_and_coverage() {
        assert_eq!(
            p(&["doctor"]).unwrap().command,
            Command::Doctor { shim_dir: None }
        );
        assert_eq!(
            p(&["doctor", "--shim-dir", "/d"]).unwrap().command,
            Command::Doctor {
                shim_dir: Some("/d".into())
            }
        );
        assert_eq!(p(&["coverage"]).unwrap().command, Command::Coverage);
        assert!(p(&["coverage", "x"]).is_err());
    }

    #[test]
    fn deps_status() {
        assert_eq!(
            p(&["deps", "status"]).unwrap().command,
            Command::DepsStatus { path: None }
        );
        assert_eq!(
            p(&["deps", "status", "/r", "--json"]).unwrap().command,
            Command::DepsStatus {
                path: Some("/r".into())
            }
        );
        assert!(p(&["deps"]).is_err());
        assert!(p(&["deps", "remove"]).is_err());
        assert!(p(&["deps", "status", "a", "b"]).is_err());
        assert!(p(&["deps", "status", "--purge"]).is_err());
    }
}
