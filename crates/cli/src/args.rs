//! Command-line parsing. No dependencies: the grammar is small and fixed.
//!
//! [`Command`], [`Invocation`] and [`parse`] are here together, because a new command changes
//! them together. It also needs its line in `usage`, its own help text there or in `help`, and its
//! name in `suggest`, which has the "did you mean" hint. If it takes something away, its name goes
//! into `DESTRUCTIVE_COMMANDS` there too; no test notices when that is forgotten.

use std::path::PathBuf;

use crate::error::CliError;
use crate::setup::{path_line::Shell, shell_inventory::Selection};

mod suggest;
#[cfg(test)]
mod tests;
mod usage;

use suggest::did_you_mean;
use usage::topic_help;
pub use usage::USAGE;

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
    /// `launchers list [--all]`: read only.
    LaunchersList {
        all: bool,
    },
    /// `launchers verify <name|all>`: read only.
    LaunchersProbe {
        name: String,
    },
    LaunchersVerify {
        name: String,
    },
    /// `launchers setup <name> [--dry-run] [--yes] [--add-path-line] [--shell <zsh|bash|fish>]`.
    LaunchersSetup {
        name: String,
        dry_run: bool,
        yes: bool,
        add_path_line: bool,
        shell: Option<String>,
    },
    /// `launchers undo <name|all> [--dry-run] [--yes] [--expect-line keep|remove]`.
    LaunchersUndo {
        name: String,
        dry_run: bool,
        yes: bool,
        /// What the preview the person confirmed said about the PATH line: `Some(true)` remove,
        /// `Some(false)` keep. The run stops when its own plan disagrees.
        expect_remove_line: Option<bool>,
    },
    Inventory {
        repo: Option<String>,
    },
    /// `cleanup [<repo>] [--dry-run | --apply [--yes]]`.
    Cleanup {
        repo: Option<String>,
        apply: bool,
        yes: bool,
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
    Space {
        repo: Option<String>,
    },
    /// `remove <path-or-worktree-id> [--yes]`: one worktree, never forced.
    Remove {
        target: String,
        yes: bool,
    },
    Coverage,
    /// `trust [--paths]`: read-only facts report.
    Trust {
        paths: bool,
    },
    ShellDoctor {
        probe: Option<Shell>,
    },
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
    Uninstall {
        dry_run: bool,
        yes: bool,
        purge: bool,
    },
    ShellPlan(crate::setup::shell_inventory::write::Request),
    Setup {
        dry_run: bool,
        yes: bool,
        flags: crate::setup::Flags,
    },
    Help,
    /// `--help` after one of the commands that has its own text (see [`topic_help`]).
    HelpTopic(&'static str),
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
    let mut expect_line: Option<String> = None;
    let mut repo_opt = None;
    let mut repos_all: Vec<String> = Vec::new();
    let mut purge = false;
    let mut apply = false;
    let mut dry_run = false;
    let mut yes = false;
    let mut paths = false;
    let mut all = false;
    let mut setup = crate::setup::Flags::default();
    let mut named = Vec::new();
    let mut probe_login = false;
    let mut repeated = false;
    let mut bulk = None;
    let mut fingerprint = None;
    let mut shell_plan = false;
    let mut doctor_shells = false;
    let mut probe_shell = None;
    // The first setup-only option given, to refuse it on any other command.
    let mut setup_given: Option<&'static str> = None;
    let mut help = false;
    let mut version = false;
    let mut args = args.into_iter().peekable();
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
            "--apply" => apply = true,
            "--dry-run" => dry_run = true,
            "--yes" | "-y" => yes = true,
            "--paths" => paths = true,
            "--all" => all = true,
            "--add-path-line" | "--login-service" | "--login-app" | "--no-service"
            | "--self-test" | "--rollback" | "--restore-state" | "--keep-app"
            | "--retire-rollback" | "--upgrade-only" | "--events" | "--release-hold" => {
                let (name, slot): (&'static str, &mut bool) = match arg.as_str() {
                    "--add-path-line" => ("--add-path-line", &mut setup.add_path_line),
                    "--login-service" => ("--login-service", &mut setup.login_service),
                    "--login-app" => ("--login-app", &mut setup.login_app),
                    "--self-test" => ("--self-test", &mut setup.self_test),
                    "--rollback" => ("--rollback", &mut setup.rollback),
                    "--restore-state" => ("--restore-state", &mut setup.restore_state),
                    "--keep-app" => ("--keep-app", &mut setup.keep_app),
                    "--retire-rollback" => ("--retire-rollback", &mut setup.retire_rollback),
                    "--upgrade-only" => ("--upgrade-only", &mut setup.upgrade_only),
                    "--events" => ("--events", &mut setup.events),
                    "--release-hold" => ("--release-hold", &mut setup.release_hold),
                    _ => ("--no-service", &mut setup.no_service),
                };
                *slot = true;
                setup_given.get_or_insert(name);
            }
            "--only" => {
                let v = args
                    .next()
                    .ok_or_else(|| CliError::Usage("--only needs a step name.".into()))?;
                setup.only.push(v);
                setup_given.get_or_insert("--only");
            }
            "--probe-login-shell" => probe_login = true,
            "--shell-plan" => shell_plan = true,
            "--apply-shell-plan" => {
                let fp = args
                    .next()
                    .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                    .ok_or_else(|| {
                        CliError::Usage("Give the fingerprint from the shell preview.".into())
                    })?;
                if fingerprint.replace(fp).is_some() {
                    return Err(CliError::Usage(
                        "Give only one shell plan fingerprint.".into(),
                    ));
                }
            }
            "--shells" => {
                if bulk.is_some() || doctor_shells {
                    return Err(CliError::Usage("Give --shells only once.".into()));
                }
                if !matches!(args.peek().map(String::as_str), Some("detected" | "all")) {
                    doctor_shells = true;
                    continue;
                }
                bulk = Some(match args.next().as_deref() {
                    Some("detected") => Selection::Detected,
                    Some("all") => Selection::All,
                    _ => return Err(CliError::Usage("--shells needs detected or all.".into())),
                });
            }
            "--probe-shell" => {
                if probe_shell.is_some() {
                    return Err(CliError::Usage("Probe one shell at a time.".into()));
                }
                probe_shell = Some(
                    args.next()
                        .as_deref()
                        .and_then(Shell::from_name)
                        .ok_or_else(|| {
                            CliError::Usage("--probe-shell needs zsh, bash or fish.".into())
                        })?,
                );
            }
            "--shell" => {
                let name = args
                    .next()
                    .ok_or_else(|| CliError::Usage("--shell needs a name.".into()))?;
                let shell = Shell::from_name(&name).ok_or_else(|| {
                    CliError::Usage(format!("Unknown shell {name}. Use zsh, bash or fish."))
                })?;
                if !named.contains(&shell) {
                    named.push(shell);
                }
                if setup.shell.is_some() {
                    // Even a repeated identical name must never enter the single-file writer.
                    repeated = true;
                }
                setup.shell = Some(name);
                setup_given.get_or_insert("--shell");
            }
            "--from" | "--app" | "--git" => {
                let v = args
                    .next()
                    .ok_or_else(|| CliError::Usage(format!("{arg} needs a value.")))?;
                let (name, slot): (&'static str, &mut Option<String>) = match arg.as_str() {
                    "--from" => ("--from", &mut setup.from),
                    "--app" => ("--app", &mut setup.app),
                    _ => ("--git", &mut setup.git),
                };
                *slot = Some(v);
                setup_given.get_or_insert(name);
            }
            "--expect-line" => {
                let v = args
                    .next()
                    .ok_or_else(|| CliError::Usage("--expect-line needs keep or remove.".into()))?;
                expect_line = Some(v);
            }
            "--dir" | "--shim" | "--daemon" | "--shim-dir" | "--repo" => {
                let v = args
                    .next()
                    .ok_or_else(|| CliError::Usage(format!("{arg} needs a value.")))?;
                match arg.as_str() {
                    "--dir" => dir = Some(v),
                    "--shim" => shim = Some(v),
                    "--daemon" => daemon = Some(v),
                    "--repo" => {
                        repos_all.push(v.clone());
                        repo_opt = Some(v);
                    }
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
        return Ok(make(
            topic_help(&positional).map_or(Command::Help, Command::HelpTopic),
        ));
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
            ("--probe-login-shell", probe_login),
            ("--expect-line", expect_line.is_some()),
            ("--repo", repo_opt.is_some()),
            ("--purge", purge),
            ("--apply", apply),
            ("--dry-run", dry_run),
            ("--yes", yes),
            ("--paths", paths),
            ("--all", all),
        ];
        // `launchers setup` takes the two setup options that choose and allow the PATH line.
        let launchers_setup = name == "launchers"
            && rest
                .first()
                .is_some_and(|s| s == "setup" || (s == "undo" && !named.is_empty()))
            && setup_given.is_some_and(|f| f == "--add-path-line" || f == "--shell")
            && !(!setup.only.is_empty()
                || setup.login_service
                || setup.login_app
                || setup.no_service
                || setup.self_test
                || setup.rollback
                || setup.restore_state
                || setup.keep_app
                || setup.retire_rollback
                || setup.upgrade_only
                || setup.events
                || setup.release_hold
                || setup.from.is_some()
                || setup.app.is_some()
                || setup.git.is_some());
        if name != "setup" && !launchers_setup {
            if let Some(flag) = setup_given {
                return Err(CliError::Usage(format!(
                    "`{flag}` does not apply to `{name}`."
                )));
            }
        }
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
    if doctor_shells || probe_shell.is_some() {
        if name != "doctor"
            || !doctor_shells
            || !rest.is_empty()
            || shell_plan
            || fingerprint.is_some()
        {
            return Err(CliError::Usage(
                "Use doctor --shells [--probe-shell zsh|bash|fish] or setup --shells detected|all."
                    .into(),
            ));
        }
        only(&[])?;
        return Ok(make(Command::ShellDoctor { probe: probe_shell }));
    }
    if repeated
        || bulk.is_some()
        || fingerprint.is_some()
        || shell_plan
        || (name == "launchers" && rest.first().is_some_and(|s| s == "undo") && !named.is_empty())
    {
        let (launcher, undo) = match (name.as_str(), rest.as_slice()) {
            ("setup", []) => (None, false),
            ("launchers", [sub, id]) if sub == "setup" || sub == "undo" => {
                (Some(id.clone()), sub == "undo")
            }
            _ => {
                return Err(CliError::Usage(
                    "Shell plans require setup, launchers setup or launchers undo.".into(),
                ))
            }
        };
        only(&["--dry-run", "--yes"])?;
        if bulk.is_some() && !named.is_empty() {
            return Err(CliError::Usage(
                "Choose --shell or --shells, not both.".into(),
            ));
        }
        if dry_run && fingerprint.is_some() {
            return Err(CliError::Usage(
                "Preview and apply the shell plan separately.".into(),
            ));
        }
        if named.is_empty() && bulk.is_none() && !undo {
            return Err(CliError::Usage("Choose the shells to review.".into()));
        }
        setup.shell = None;
        if setup != crate::setup::Flags::default() {
            return Err(CliError::Usage(
                "Use shell plans separately from other setup flags.".into(),
            ));
        }
        let prompt = bulk.is_none() && !shell_plan && !yes && !dry_run;
        let grant_single = undo
            && yes
            && !dry_run
            && !shell_plan
            && !repeated
            && bulk.is_none()
            && named.len() == 1
            && fingerprint.is_none();
        let selection = bulk.unwrap_or({
            if named.is_empty() {
                Selection::All
            } else {
                Selection::Named(named)
            }
        });
        return Ok(make(Command::ShellPlan(
            crate::setup::shell_inventory::write::Request {
                selection,
                launcher,
                undo,
                fingerprint,
                prompt,
                grant_single,
            },
        )));
    }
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
        "cleanup" => {
            only(&["--apply", "--dry-run", "--yes"])?;
            if apply && dry_run {
                return Err(CliError::Usage(
                    "Use either --dry-run (the default: show what would be removed) or --apply, not both.".into(),
                ));
            }
            if yes && !apply {
                return Err(CliError::Usage(
                    "`--yes` only answers the question `--apply` asks.".into(),
                ));
            }
            Ok(make(Command::Cleanup {
                repo: one_optional(&rest)?,
                apply,
                yes,
            }))
        }
        "remove" => {
            only(&["--yes"])?;
            let Some(target) = one_optional(&rest)? else {
                return Err(CliError::Usage(
                    "`remove` needs the worktree's folder (or its id): `tadpole remove <path>`."
                        .into(),
                ));
            };
            Ok(make(Command::Remove { target, yes }))
        }
        "uninstall" => {
            only(&["--yes", "--dry-run", "--purge"])?;
            if !rest.is_empty() {
                return Err(CliError::Usage("`uninstall` takes no arguments.".into()));
            }
            Ok(make(Command::Uninstall {
                dry_run,
                yes,
                purge,
            }))
        }
        "setup" => {
            only(&["--yes", "--dry-run", "--repo"])?;
            if !rest.is_empty() {
                return Err(CliError::Usage("`setup` takes no arguments.".into()));
            }
            if !setup.only.is_empty() && setup.rollback {
                return Err(CliError::Usage(
                    "`--only` chooses steps of a setup run; it does not go with `--rollback`."
                        .into(),
                ));
            }
            if setup.restore_state && !setup.rollback {
                return Err(CliError::Usage(
                    "`--restore-state` goes only with `--rollback`.".into(),
                ));
            }
            if setup.release_hold && !setup.upgrade_only {
                return Err(CliError::Usage(
                    "`--release-hold` goes only with `--upgrade-only`.".into(),
                ));
            }
            if setup.upgrade_only {
                // #909: finishing an update changes nothing else, so nothing else is accepted.
                let other = [
                    ("--dry-run", dry_run),
                    ("--rollback", setup.rollback),
                    ("--restore-state", setup.restore_state),
                    ("--retire-rollback", setup.retire_rollback),
                    ("--add-path-line", setup.add_path_line),
                    ("--shell", setup.shell.is_some()),
                    ("--login-service", setup.login_service),
                    ("--login-app", setup.login_app),
                    ("--no-service", setup.no_service),
                    ("--repo", !repos_all.is_empty()),
                    ("--self-test", setup.self_test),
                    ("--only", !setup.only.is_empty()),
                    ("--from", setup.from.is_some()),
                ];
                if let Some((flag, _)) = other.iter().find(|(_, set)| *set) {
                    return Err(CliError::Usage(format!(
                        "`{flag}` does not go with `--upgrade-only`: finishing an update changes only Tadpole's programs in ~/.tadpole."
                    )));
                }
            }
            if setup.events && (dry_run || setup.rollback || setup.retire_rollback) {
                return Err(CliError::Usage(
                    "`--events` reports the steps of a setup run that changes something; it does not go with `--dry-run`, `--rollback` or `--retire-rollback`.".into(),
                ));
            }
            if setup.retire_rollback {
                let lone = crate::setup::Flags {
                    retire_rollback: true,
                    ..crate::setup::Flags::default()
                };
                if setup != lone || !repos_all.is_empty() {
                    return Err(CliError::Usage(
                        "`--retire-rollback` goes only with `--yes` or `--dry-run`.".into(),
                    ));
                }
            }
            setup.repos = repos_all.clone();
            Ok(make(Command::Setup {
                dry_run,
                yes,
                flags: setup,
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
        "space" => {
            only(&[])?;
            Ok(make(Command::Space {
                repo: one_optional(&rest)?,
            }))
        }
        "status" => no_args(Command::Status, &rest),
        "launchers" => match rest.as_slice() {
            [sub] if sub == "list" => {
                only(&["--all"])?;
                Ok(make(Command::LaunchersList { all }))
            }
            [sub, which] if sub == "verify" => {
                only(&["--probe-login-shell"])?;
                if probe_login{return Ok(make(Command::LaunchersProbe{name:which.clone()}));}
                Ok(make(Command::LaunchersVerify {
                    name: which.clone(),
                }))
            }
            [sub, which] if sub == "setup" => {
                only(&["--dry-run", "--yes"])?;
                Ok(make(Command::LaunchersSetup {
                    name: which.clone(),
                    dry_run,
                    yes,
                    add_path_line: setup.add_path_line,
                    shell: setup.shell.clone(),
                }))
            }
            [sub, which] if sub == "undo" => {
                only(&["--dry-run", "--yes", "--expect-line"])?;
                let expect_remove_line = match expect_line.as_deref() {
                    None => None,
                    Some("remove") => Some(true),
                    Some("keep") => Some(false),
                    Some(other) => {
                        return Err(CliError::Usage(format!(
                            "`--expect-line {other}`: use keep or remove."
                        )))
                    }
                };
                Ok(make(Command::LaunchersUndo {
                    name: which.clone(),
                    dry_run,
                    yes,
                    expect_remove_line,
                }))
            }
            _ => Err(CliError::Usage(
                "Use `tadpole launchers list [--all]`, `verify <name|all>`, `setup <name>` or `undo <name|all>`."
                    .into(),
            )),
        },
        "coverage" => no_args(Command::Coverage, &rest),
        "trust" => {
            only(&["--paths"])?;
            if !rest.is_empty() {
                return Err(CliError::Usage("`trust` takes no arguments.".into()));
            }
            Ok(make(Command::Trust { paths }))
        }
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
        other => Err(CliError::Usage(format!(
            "Unknown command `{other}`.{}",
            did_you_mean(other)
        ))),
    }
}
