//! The `tadpole` command line interface (Tadpole).
//!
//! Every command is a client of the daemon's `tadpole/0` JSON-RPC API over the Unix
//! socket. The binary decides nothing about repositories itself.

mod app_login;
mod args;
mod banner;
mod client;
mod commands;
mod deps;
mod durable;
mod error;
mod help;
mod install_epoch;
mod install_permissions;
mod launchd;
mod launchers;
#[cfg(test)]
mod legacy_names_tests;
mod render;
mod restart;
mod service;
mod setup;
mod shim;
#[cfg(test)]
#[path = "../../test_child.rs"]
mod test_child;
mod trust;
mod uninstall;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use args::{Command, Invocation};
use client::Client;
use commands::Output;
use error::CliError;

/// `$TADPOLE_SOCKET`, else the per-user location the daemon uses by default.
fn default_socket(env: Option<OsString>, home: Option<PathBuf>) -> Result<PathBuf, CliError> {
    if let Some(s) = env.filter(|s| !s.is_empty()) {
        return Ok(PathBuf::from(s));
    }
    let home = home.ok_or_else(|| {
        CliError::Usage("HOME is not set. Pass --socket <path> or set TADPOLE_SOCKET.".into())
    })?;
    Ok(home.join("Library/Application Support/Tadpole/tadpole.sock"))
}

/// Ask a yes/no question on standard error and read the answer from standard input. Anything
/// but `y` or `yes` (including no input at all, as in a script) is "no": nothing is changed.
fn ask(question: &str) -> Result<bool, CliError> {
    use std::io::{BufRead, IsTerminal, Write};
    eprint!("{question}");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|e| CliError::Local(format!("cannot read the answer: {e}")))?;
    let yes = matches!(line.trim().to_lowercase().as_str(), "y" | "yes");
    if !yes && !std::io::stdin().is_terminal() {
        eprintln!("(No answer from a terminal. In a script, add --yes to confirm.)");
    }
    Ok(yes)
}

/// Ask for a typed phrase on standard error and read the answer from standard input. Only the
/// exact phrase counts; anything else (including no input at all) is "no".
fn ask_typed(question: &str, phrase: &str) -> Result<bool, CliError> {
    use std::io::{BufRead, IsTerminal, Write};
    eprint!("{question}");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|e| CliError::Local(format!("cannot read the answer: {e}")))?;
    let ok = line.trim() == phrase;
    if !ok && !std::io::stdin().is_terminal() {
        eprintln!("(No matching answer from a terminal. In a script, add --yes to confirm.)");
    }
    Ok(ok)
}

/// The real account and the real launchd. The only place they are built; tests never get here.
fn agent_env() -> launchd::AgentEnv<'static> {
    static HOST: launchd::RealHost = launchd::RealHost;
    launchd::AgentEnv::real(&HOST)
}

fn run(invocation: &Invocation) -> Result<Output, CliError> {
    let socket = match &invocation.socket {
        Some(s) => s.clone(),
        None => default_socket(
            std::env::var_os("TADPOLE_SOCKET"),
            std::env::var_os("HOME").map(PathBuf::from),
        )?,
    };
    let client = Client::new(socket);
    match &invocation.command {
        Command::ShimInstall { dir, shim } => {
            let path = std::env::var_os("PATH");
            shim::install(dir, shim.as_deref(), path.as_deref())
        }
        Command::ShellPlan(request) => {
            use std::io::IsTerminal;
            request.run(std::io::stdin().is_terminal(), &mut ask)
        }
        Command::Setup {
            dry_run,
            yes,
            flags,
        } => {
            use std::io::IsTerminal;
            let host = setup::RealHost;
            let agents = agent_env();
            let services = setup::RealServices { env: &agents };
            let enroller = setup::RealEnroller { client: &client };
            let upgrader = setup::RealUpgrader {
                client: &client,
                home: std::env::var_os("HOME")
                    .filter(|h| !h.is_empty())
                    .map(PathBuf::from),
            };
            // `--events` (#909): one JSON object per line on stderr, flushed as it happens.
            let sink = |event: &serde_json::Value| {
                use std::io::Write;
                let mut err = std::io::stderr().lock();
                let _ = writeln!(err, "{event}");
                let _ = err.flush();
            };
            let mut ctx = setup::Ctx::real(&host, &services, &enroller, &upgrader, flags.clone());
            if flags.events {
                ctx.events = Some(&sink);
            }
            let opts = setup::Options {
                dry_run: *dry_run,
                yes: *yes,
            };
            let mut out = setup::run(&mut ctx, opts, std::io::stdin().is_terminal(), &mut ask)?;
            if *dry_run && !flags.rollback && !flags.retire_rollback && flags.only.is_empty() {
                if let Some(home) = ctx.home.as_deref().filter(|p| p.is_absolute()) {
                    setup::shell_inventory::append(&mut out, home, flags.shell.as_deref());
                }
            }
            Ok(out)
        }
        Command::Uninstall {
            dry_run,
            yes,
            purge,
        } => {
            use std::io::IsTerminal;
            let agents = agent_env();
            let services = setup::RealServices { env: &agents };
            let purger = uninstall::RealPurger { client: &client };
            let home = std::env::var_os("HOME")
                .filter(|h| !h.is_empty())
                .map(PathBuf::from)
                .ok_or_else(|| {
                    CliError::Usage(
                        "HOME is not set, so there is no ~/.tadpole to uninstall.".into(),
                    )
                })?;
            let env = uninstall::Env {
                home,
                services: &services,
                purger: &purger,
            };
            let opts = uninstall::Options {
                dry_run: *dry_run,
                yes: *yes,
                purge: *purge,
            };
            uninstall::run(&env, opts, std::io::stdin().is_terminal(), &mut ask)
        }
        Command::ServiceStart { dir, daemon } => {
            service::start(&agent_env(), dir.as_deref(), daemon.as_deref())
        }
        Command::ServiceStop { dir } => service::stop(&agent_env(), dir.as_deref()),
        Command::ServiceStatus { dir } => service::status(&agent_env(), dir.as_deref()),
        Command::ServiceInstall { dir, daemon } => {
            service::install(&agent_env(), dir.as_deref(), daemon.as_deref())
        }
        Command::ServiceUninstall { dir } => service::uninstall(&agent_env(), dir.as_deref()),
        Command::AppInstallLogin => app_login::install_login(&agent_env(), None),
        Command::AppUninstallLogin => app_login::uninstall_login(&agent_env()),
        Command::Enroll { path } => commands::enroll(&client, path.as_deref()),
        Command::Pause { repo } => commands::pause(&client, repo.as_deref()),
        Command::Resume { repo } => commands::resume(&client, repo.as_deref()),
        Command::Release { repo, purge, yes } => {
            commands::release(&client, repo.as_deref(), *purge, *yes, ask)
        }
        Command::DepsStatus { path } => deps::status(path.as_deref(), std::time::SystemTime::now()),
        Command::Status => commands::status(&client),
        Command::Inventory { repo } => commands::inventory(&client, repo.as_deref()),
        Command::Cleanup { repo, apply, yes } => {
            commands::cleanup(&client, repo.as_deref(), *apply, *yes, ask_typed)
        }
        Command::Settings { repo } => commands::settings(&client, repo.as_deref()),
        Command::SettingsSet { key, value, repo } => {
            commands::settings_set(&client, key, value, repo.as_deref())
        }
        Command::Space { repo } => commands::space(&client, repo.as_deref()),
        Command::Remove { target, yes } => commands::remove(&client, target, *yes, ask_typed),
        Command::Coverage => commands::coverage(&client),
        Command::LaunchersList { all } => {
            launchers::list(&launchers::RealHost::PASSIVE, &client, *all)
        }
        Command::LaunchersProbe { name } => {
            launchers::verify(&launchers::RealHost { probe_login: true }, &client, name)
        }
        Command::LaunchersVerify { name } => {
            launchers::verify(&launchers::RealHost::PASSIVE, &client, name)
        }
        Command::LaunchersSetup {
            name,
            dry_run,
            yes,
            add_path_line,
            shell,
        } => {
            use std::io::IsTerminal;
            let w = launchers::Wire::real(&launchers::RealHost::PASSIVE, &client, shell.clone());
            if versioned_shells() {
                let selected = w
                    .shell
                    .as_deref()
                    .and_then(setup::path_line::Shell::from_name)
                    .ok_or_else(|| CliError::Usage("Choose --shell zsh, bash or fish.".into()))?;
                let request = setup::shell_inventory::write::Request {
                    selection: setup::shell_inventory::Selection::Named(vec![selected]),
                    launcher: Some(name.clone()),
                    undo: false,
                    fingerprint: None,
                    prompt: !*dry_run && !*yes,
                    grant_single: !*dry_run && *yes && *add_path_line,
                };
                return request.run(std::io::stdin().is_terminal(), &mut ask);
            }
            let opts = launchers::WireOptions {
                dry_run: *dry_run,
                yes: *yes,
                add_path_line: *add_path_line,
                expect_remove_line: None,
            };
            launchers::setup(&w, name, opts, std::io::stdin().is_terminal(), &mut ask)
        }
        Command::LaunchersUndo {
            name,
            dry_run,
            yes,
            expect_remove_line,
        } => {
            use std::io::IsTerminal;
            if expect_remove_line.is_none() && versioned_shells() {
                let request = setup::shell_inventory::write::Request {
                    selection: setup::shell_inventory::Selection::All,
                    launcher: Some(name.clone()),
                    undo: true,
                    fingerprint: None,
                    prompt: !*dry_run && !*yes,
                    grant_single: !*dry_run && *yes,
                };
                return request.run(std::io::stdin().is_terminal(), &mut ask);
            }
            let w = launchers::Wire::real(&launchers::RealHost::PASSIVE, &client, None);
            let opts = launchers::WireOptions {
                dry_run: *dry_run,
                yes: *yes,
                add_path_line: false,
                expect_remove_line: *expect_remove_line,
            };
            launchers::undo(&w, name, opts, std::io::stdin().is_terminal(), &mut ask)
        }
        Command::Trust { paths } => {
            let env = trust::Env::real(*paths)?;
            trust::run(&client, &env, &trust::RealTools)
        }
        Command::ShellDoctor { probe } => launchers::shell_doctor::run(*probe),
        Command::Doctor { shim_dir } => {
            let path = std::env::var_os("PATH");
            let probe = restart::Probe {
                home: std::env::var_os("HOME")
                    .filter(|h| !h.is_empty())
                    .map(PathBuf::from),
                app_running: &restart::app_running,
            };
            commands::doctor(&client, path.as_deref(), shim_dir.as_deref(), &probe)
        }
        Command::Help | Command::HelpTopic(_) | Command::Version => {
            unreachable!("handled before run")
        }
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
            let term = std::env::var("TERM").ok();
            let env = banner::Env::real(term.as_deref());
            println!(
                "{}",
                banner::help_screen(&env, invocation.json, args::USAGE)
            );
            return ExitCode::SUCCESS;
        }
        Command::HelpTopic(text) => {
            println!("{text}");
            return ExitCode::SUCCESS;
        }
        Command::Version => {
            println!("tadpole {} (Tadpole)", env!("CARGO_PKG_VERSION"));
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

fn versioned_shells() -> bool {
    std::env::var_os("HOME").is_some_and(|home| {
        setup::manifest::Manifest::load(&PathBuf::from(home).join(".tadpole/install.json"))
            .ok()
            .flatten()
            .is_some_and(|m| m.records.is_some())
    })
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
            PathBuf::from("/Users/a/Library/Application Support/Tadpole/tadpole.sock")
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
