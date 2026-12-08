//! The doctor's "After a restart" section: what a restart leaves undone, in the order to fix it,
//! each as one plain sentence plus the exact command. Reads only. It never edits shell config,
//! never starts anything and never calls `launchctl`: the launchd agents are found by their files.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

use crate::app_login;
use crate::launchd::{self, SERVICE_LABEL};
use crate::shim::{self, ShimRestart};

/// The tray app, as far as a restart is concerned.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum App {
    /// `~/.tadpole/Tadpole.app` has not been built: optional, not a restart problem.
    NoBundle,
    Running,
    NotRunning,
}

#[derive(Debug)]
pub struct Inputs {
    pub service_running: bool,
    pub service_agent_installed: bool,
    pub shim: ShimRestart,
    pub app: App,
    pub app_login_installed: bool,
    pub unfinished: bool,
    pub bundle: PathBuf,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Step {
    pub id: &'static str,
    /// One plain sentence: what is missing and what stops working meanwhile.
    pub say: String,
    /// The exact thing to run or paste.
    pub command: String,
    /// What to say after the command (an alternative, or where it goes).
    pub then: Vec<String>,
}

/// What is missing, in the order to fix it: service, shim, tray app, unfinished creations.
pub fn steps(i: &Inputs) -> Vec<Step> {
    let mut out = Vec::new();
    if !i.service_running {
        out.push(Step {
            id: "service",
            say: "The Tadpole service is not running, so coverage, inventory and the app are blind (plain Git and the shim keep working).".into(),
            command: "treepool service start".into(),
            then: if i.service_agent_installed {
                vec!["It goes through the launchd agent you installed.".into()]
            } else {
                vec!["To make it start by itself after a restart: `treepool service install` (undo: `treepool service uninstall`).".into()]
            },
        });
    }
    if let ShimRestart::NotFirst { dir } = &i.shim {
        out.push(Step {
            id: "shim",
            say: "The shim is not first on this terminal's PATH, so `git worktree add` here runs plain Git and Tadpole sees nothing of it.".into(),
            command: format!("export PATH={}:\"$PATH\"", sh_quote(dir)),
            then: vec![
                "Put that line in ~/.zshrc (zsh) or ~/.bashrc (bash) so every new terminal has it, then open a new terminal.".into(),
                format!(
                    "For fish, put this line in ~/.config/fish/config.fish instead: {}",
                    shim::fish_line(dir)
                ),
                "Tadpole does not edit your shell files.".into(),
            ],
        });
    }
    if i.app == App::NotRunning {
        out.push(Step {
            id: "app",
            say: "The Tadpole tray app is not running, so there is no menu bar icon and no window.".into(),
            command: format!("open {}", sh_quote(&i.bundle)),
            then: if i.app_login_installed {
                vec!["It is set to open at login, so this only happens when it was quit or the login has not happened yet.".into()]
            } else {
                vec!["To open it at every login: `treepool app install-login` (undo: `treepool app uninstall-login`).".into()]
            },
        });
    }
    if i.unfinished {
        out.push(Step {
            id: "unfinished",
            say: "A worktree creation did not finish (details in the `unfinished` line above). Tadpole settles it by itself the next time the service starts.".into(),
            command: "treepool service stop && treepool service start".into(),
            then: vec![],
        });
    }
    out
}

fn sh_quote(p: &Path) -> String {
    format!("'{}'", p.display().to_string().replace('\'', "'\\''"))
}

/// One line: what already needs no action after a restart.
pub fn automatic_line(i: &Inputs) -> String {
    let service = if i.service_agent_installed {
        "the service starts at login (launchd agent installed)"
    } else {
        "the service does not start by itself (`treepool service install` would make it)"
    };
    let app = match (i.app, i.app_login_installed) {
        (App::NoBundle, _) => "there is no tray app bundle yet",
        (_, true) => "the tray app opens at login",
        (_, false) => "the tray app does not open by itself (`treepool app install-login` would)",
    };
    format!(
        "Already automatic after a restart: plain Git and the shim keep working with or without the service (they fail open); {service}; {app}."
    )
}

/// The text block for doctor.
pub fn render(i: &Inputs, steps: &[Step]) -> String {
    let mut lines = Vec::new();
    if steps.is_empty() {
        lines.push("After a restart: nothing is missing.".to_string());
    } else {
        lines.push("After a restart, in this order:".to_string());
        for (n, s) in steps.iter().enumerate() {
            lines.push(format!("  {}. {}", n + 1, s.say));
            lines.push(format!("     Run: {}", s.command));
            for t in &s.then {
                lines.push(format!("     {t}"));
            }
        }
    }
    lines.push(automatic_line(i));
    lines.join("\n")
}

pub fn to_json(i: &Inputs, steps: &[Step]) -> Value {
    json!({
        "steps": steps.iter().enumerate().map(|(n, s)| json!({
            "order": n + 1, "id": s.id, "say": s.say, "command": s.command, "then": s.then,
        })).collect::<Vec<_>>(),
        "automatic": automatic_line(i),
    })
}

/// The machine, for doctor. Tests give it a fake home and a fake "is the app running".
pub struct Probe<'a> {
    pub home: Option<PathBuf>,
    pub app_running: &'a dyn Fn(&Path, &Path) -> bool,
}

/// Is the tray running? A process whose command line names the bundle's executable or the bare
/// tray pinned in `~/.tadpole/bin`, both under this home (so another account's, or another
/// folder's, tray never counts).
pub fn app_running(home: &Path, bundle: &Path) -> bool {
    let pattern = format!(
        "({}/Contents/MacOS/|{}/)TreepoolMenuBar",
        regex_escape(&bundle.display().to_string()),
        regex_escape(&home.join(".tadpole/bin").display().to_string()),
    );
    Command::new("pgrep")
        .args(["-f", &pattern])
        .output()
        .map(|o| o.status.success() && !o.stdout.is_empty())
        .unwrap_or(false)
}

fn regex_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if "\\.^$|?*+()[]{}".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

pub fn gather(
    probe: &Probe,
    service_running: bool,
    unfinished: bool,
    path: Option<&OsStr>,
    shim_dir: Option<&str>,
) -> Inputs {
    let home = probe.home.clone().unwrap_or_default();
    let bundle = app_login::bundle_path(&home);
    let have_home = probe.home.is_some();
    let app = if !have_home || !bundle.is_dir() {
        App::NoBundle
    } else if (probe.app_running)(&home, &bundle) {
        App::Running
    } else {
        App::NotRunning
    };
    let service_agent_installed = have_home
        && matches!(
            launchd::read_ours(
                &home
                    .join("Library/LaunchAgents")
                    .join(format!("{SERVICE_LABEL}.plist"))
            ),
            Ok(Some(_))
        );
    Inputs {
        service_running,
        service_agent_installed,
        shim: shim::restart_state(path, shim_dir, probe.home.as_deref()),
        app,
        app_login_installed: have_home && app_login::login_installed(&home),
        unfinished,
        bundle,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fine() -> Inputs {
        Inputs {
            service_running: true,
            service_agent_installed: false,
            shim: ShimRestart::FirstOnPath,
            app: App::Running,
            app_login_installed: false,
            unfinished: false,
            bundle: PathBuf::from("/Users/a/.tadpole/Tadpole.app"),
        }
    }

    fn ids(i: &Inputs) -> Vec<&'static str> {
        steps(i).iter().map(|s| s.id).collect()
    }

    #[test]
    fn nothing_missing_says_so_and_still_names_what_is_automatic() {
        let i = fine();
        assert!(steps(&i).is_empty());
        let text = render(&i, &steps(&i));
        assert!(
            text.starts_with("After a restart: nothing is missing."),
            "{text}"
        );
        assert!(text.contains("Already automatic"), "{text}");
        assert!(text.contains("fail open"), "{text}");
    }

    #[test]
    fn everything_missing_is_listed_in_order_with_exact_commands() {
        let mut i = fine();
        i.service_running = false;
        i.shim = ShimRestart::NotFirst {
            dir: PathBuf::from("/Users/a/.tadpole/shimbin"),
        };
        i.app = App::NotRunning;
        i.unfinished = true;
        assert_eq!(ids(&i), ["service", "shim", "app", "unfinished"]);
        let s = steps(&i);
        assert_eq!(s[0].command, "treepool service start");
        assert!(s[0].then[0].contains("treepool service install"));
        assert_eq!(
            s[1].command,
            "export PATH='/Users/a/.tadpole/shimbin':\"$PATH\""
        );
        assert!(s[1].then.iter().any(|t| t.contains("~/.zshrc")));
        assert!(s[1].then.iter().any(|t| t.contains(
            "~/.config/fish/config.fish instead: fish_add_path --global --move --prepend '/Users/a/.tadpole/shimbin'"
        )));
        assert_eq!(s[2].command, "open '/Users/a/.tadpole/Tadpole.app'");
        assert!(s[2].then[0].contains("treepool app install-login"));
        let text = render(&i, &s);
        let at = |needle: &str| {
            text.find(needle)
                .unwrap_or_else(|| panic!("{needle}\n{text}"))
        };
        assert!(at("1. The Tadpole service") < at("2. The shim"));
        assert!(at("2. The shim") < at("3. The Tadpole tray app"));
        assert!(at("3. The Tadpole tray app") < at("4. A worktree creation"));
    }

    #[test]
    fn each_state_alone() {
        let mut i = fine();
        i.service_running = false;
        assert_eq!(ids(&i), ["service"]);
        let mut i = fine();
        i.app = App::NotRunning;
        assert_eq!(ids(&i), ["app"]);
        let mut i = fine();
        i.shim = ShimRestart::NotFirst { dir: "/s".into() };
        assert_eq!(ids(&i), ["shim"]);
        let mut i = fine();
        i.unfinished = true;
        assert_eq!(ids(&i), ["unfinished"]);
    }

    #[test]
    fn no_shim_and_no_app_bundle_are_not_restart_problems() {
        let mut i = fine();
        i.shim = ShimRestart::NotInstalled;
        i.app = App::NoBundle;
        assert!(steps(&i).is_empty());
        assert!(automatic_line(&i).contains("no tray app bundle"));
    }

    #[test]
    fn installed_agents_change_the_wording_not_the_steps() {
        let mut i = fine();
        i.service_running = false;
        i.service_agent_installed = true;
        i.app = App::NotRunning;
        i.app_login_installed = true;
        let s = steps(&i);
        assert!(s[0].then[0].contains("launchd agent you installed"));
        assert!(s[1].then[0].contains("open at login"));
        let a = automatic_line(&i);
        assert!(a.contains("service starts at login"), "{a}");
        assert!(a.contains("tray app opens at login"), "{a}");
    }

    #[test]
    fn gather_reads_the_home_it_is_given_and_asks_about_the_app_only_with_a_bundle() {
        let home = tempfile::tempdir().unwrap();
        let asked = std::cell::Cell::new(0);
        let running = |_: &Path, _: &Path| {
            asked.set(asked.get() + 1);
            false
        };
        let probe = Probe {
            home: Some(home.path().to_path_buf()),
            app_running: &running,
        };
        let i = gather(&probe, true, false, None, None);
        assert_eq!(i.app, App::NoBundle);
        assert_eq!(asked.get(), 0);
        std::fs::create_dir_all(app_login::bundle_path(home.path())).unwrap();
        let i = gather(&probe, true, false, None, None);
        assert_eq!(i.app, App::NotRunning);
        assert_eq!(asked.get(), 1);
        assert!(!i.app_login_installed && !i.service_agent_installed);
        // The usual shim folder is found with an empty PATH (a new terminal after a restart).
        let shimbin = home.path().join(".tadpole/shimbin");
        std::fs::create_dir_all(&shimbin).unwrap();
        std::fs::write(shimbin.join("git"), "x").unwrap();
        std::fs::write(shimbin.join("git-shim.conf"), "real_git = /usr/bin/git\n").unwrap();
        let i = gather(
            &probe,
            true,
            false,
            Some(std::ffi::OsStr::new("/usr/bin")),
            None,
        );
        assert_eq!(i.shim, ShimRestart::NotFirst { dir: shimbin });
    }
}
