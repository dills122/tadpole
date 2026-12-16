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

/// What the service probe found: running, stopped, or accepting connections without answering.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum ServiceState {
    Running,
    /// Not running, or the socket cannot be used.
    Stopped,
    /// The socket accepts connections but sent no reply in time (#869 item 2).
    NotAnswering,
}

#[derive(Debug)]
pub struct Inputs {
    pub service: ServiceState,
    pub service_agent_installed: bool,
    pub shim: ShimRestart,
    pub app: App,
    pub app_login_installed: bool,
    pub unfinished: bool,
    pub bundle: PathBuf,
    /// The installed service agent points somewhere that is not the installed `tadpoled`
    /// (why, in a few words). `None`: no agent of ours, or it is right.
    pub service_agent_stale: Option<String>,
    /// The same for the login agent and the installed app bundle.
    pub app_agent_stale: Option<String>,
    /// The startup file `tadpole setup` would write for bash, as `~/name` (#610): the first of
    /// `.bash_profile`, `.bash_login` and `.profile` that exists, else `.bash_profile`.
    pub bash_file: String,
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
    if let Some(why) = &i.service_agent_stale {
        out.push(Step {
            id: "service_agent",
            say: format!("The launchd agent for the Tadpole service {why}, so it will not start the installed service at login."),
            command: "tadpole service install".into(),
            then: vec!["It rewrites the agent file and reloads it; nothing else changes (undo: `tadpole service uninstall`).".into()],
        });
    }
    if i.service != ServiceState::Running {
        let hung = i.service == ServiceState::NotAnswering;
        let mut then: Vec<String> = Vec::new();
        if hung {
            then.push("It may be busy with a large repository.".into());
        }
        if i.service_agent_installed {
            then.push("It goes through the launchd agent you installed.".into());
        } else {
            then.push("To make it start by itself after a restart: `tadpole service install` (undo: `tadpole service uninstall`).".into());
        }
        out.push(Step {
            id: "service",
            say: if hung {
                "The Tadpole service is not answering (no reply within 5 seconds), so coverage, inventory and the app are blind (plain Git and the shim keep working).".into()
            } else {
                "The Tadpole service is not running, so coverage, inventory and the app are blind (plain Git and the shim keep working).".into()
            },
            // A hung service must be stopped before it is started again, as the [FAIL] line says.
            command: if hung {
                "tadpole service stop && tadpole service start".into()
            } else {
                "tadpole service start".into()
            },
            then,
        });
    }
    if let ShimRestart::NotFirst { dir } = &i.shim {
        out.push(Step {
            id: "shim",
            say: "The shim is not first on this terminal's PATH, so `git worktree add` here runs plain Git and Tadpole sees nothing of it.".into(),
            command: format!("export PATH={}:\"$PATH\"", sh_quote(dir)),
            then: vec![
                format!(
                    "Put that line in ~/.zprofile (zsh) or {} (bash), the files `tadpole setup` uses, so every new terminal has it, then open a new terminal. Or let `tadpole setup --add-path-line` pick the file and add the line.",
                    i.bash_file
                ),
                format!(
                    "For fish, put this line in ~/.config/fish/config.fish instead: {}",
                    shim::fish_line(dir)
                ),
                "Doctor does not edit your shell files. A line you add by hand is yours: `tadpole uninstall` does not remove it.".into(),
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
                vec!["To open it at every login: `tadpole app install-login` (undo: `tadpole app uninstall-login`).".into()]
            },
        });
    }
    if let Some(why) = &i.app_agent_stale {
        out.push(Step {
            id: "app_agent",
            say: format!("The login item for the Tadpole app {why}, so the app will not open at login."),
            command: "tadpole app install-login".into(),
            then: vec!["It rewrites the login item; nothing else changes (undo: `tadpole app uninstall-login`).".into()],
        });
    }
    if i.unfinished {
        out.push(Step {
            id: "unfinished",
            say: "A worktree creation did not finish (details in the `unfinished` line above). Tadpole settles it by itself the next time the service starts.".into(),
            command: "tadpole service stop && tadpole service start".into(),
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
        "the service does not start by itself (`tadpole service install` would make it)"
    };
    let app = match (i.app, i.app_login_installed) {
        (App::NoBundle, _) => "there is no tray app bundle yet",
        (_, true) => "the tray app opens at login",
        (_, false) => "the tray app does not open by itself (`tadpole app install-login` would)",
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
        "({}/Contents/MacOS/|{}/)TadpoleMenuBar",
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
    service: ServiceState,
    unfinished: bool,
    path: Option<&OsStr>,
    shim_dir: Option<&str>,
) -> Inputs {
    let home = probe.home.clone().unwrap_or_default();
    let bundle = app_login::app_path(&home).0;
    let have_home = probe.home.is_some();
    let app = if !have_home || !bundle.is_dir() {
        App::NoBundle
    } else if (probe.app_running)(&home, &bundle) {
        App::Running
    } else {
        App::NotRunning
    };
    let agents = home.join("Library/LaunchAgents");
    let service_plist = launchd::read_ours(&agents.join(format!("{SERVICE_LABEL}.plist")));
    let service_agent_installed = have_home && matches!(service_plist, Ok(Some(_)));
    let service_agent_stale = match &service_plist {
        Ok(Some(text)) if have_home => {
            let installed = crate::service::installed_daemon(&home).ok();
            service_agent_problem(text, installed.as_deref())
        }
        _ => None,
    };
    let app_plist = launchd::read_ours(&agents.join(format!("{}.plist", launchd::APP_LABEL)));
    let app_agent_stale = match &app_plist {
        Ok(Some(text)) if have_home => app_agent_problem(text, &bundle),
        _ => None,
    };
    Inputs {
        service,
        service_agent_installed,
        shim: shim::restart_state(path, shim_dir, probe.home.as_deref()),
        app,
        app_login_installed: have_home && app_login::login_installed(&home),
        unfinished,
        bundle,
        service_agent_stale,
        app_agent_stale,
        bash_file: bash_file_name(probe.home.as_deref()),
    }
}

/// The bash startup file `tadpole setup` would write, as `~/name`. Reuses setup's own choice, so
/// advice cannot send someone to create a `~/.bash_profile` that hides their `~/.profile` (#516).
fn bash_file_name(home: Option<&Path>) -> String {
    let Some(home) = home else {
        return "~/.bash_profile".into();
    };
    let file = crate::setup::path_line::Shell::Bash.file(home);
    match file.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => "~/.bash_profile".into(),
    }
}

/// What is wrong with our service agent file, or `None`. It must name an existing program,
/// the installed `tadpoled` when one is known, and carry the current name.
fn service_agent_problem(plist: &str, installed: Option<&Path>) -> Option<String> {
    if launchd::is_legacy(plist) {
        return Some("was written under the old name".into());
    }
    let args = launchd::program_arguments(plist);
    let Some(program) = args.first().map(PathBuf::from) else {
        return Some("names no program".into());
    };
    if !program.is_file() {
        return Some(format!(
            "points at {}, which is not there",
            program.display()
        ));
    }
    if let Some(want) = installed {
        if !same_file(&program, want) {
            return Some(format!(
                "points at {}, but the installed service program is {}",
                program.display(),
                want.display()
            ));
        }
    }
    None
}

/// What is wrong with our login agent file, or `None`: it must open the installed bundle.
fn app_agent_problem(plist: &str, bundle: &Path) -> Option<String> {
    if launchd::is_legacy(plist) {
        return Some("was written under the old name".into());
    }
    let args = launchd::program_arguments(plist);
    let Some(opens) = args.get(2).map(PathBuf::from) else {
        return Some("names no app".into());
    };
    if opens != bundle {
        return Some(format!(
            "opens {}, but the installed app is {}",
            opens.display(),
            bundle.display()
        ));
    }
    None
}

fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fine() -> Inputs {
        Inputs {
            service: ServiceState::Running,
            service_agent_installed: false,
            shim: ShimRestart::FirstOnPath,
            app: App::Running,
            app_login_installed: false,
            unfinished: false,
            bundle: PathBuf::from("/Users/a/.tadpole/Tadpole.app"),
            service_agent_stale: None,
            app_agent_stale: None,
            bash_file: "~/.bash_profile".into(),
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
        i.service = ServiceState::Stopped;
        i.shim = ShimRestart::NotFirst {
            dir: PathBuf::from("/Users/a/.tadpole/shimbin"),
        };
        i.app = App::NotRunning;
        i.unfinished = true;
        assert_eq!(ids(&i), ["service", "shim", "app", "unfinished"]);
        let s = steps(&i);
        assert_eq!(s[0].command, "tadpole service start");
        assert!(s[0].then[0].contains("tadpole service install"));
        assert_eq!(
            s[1].command,
            "export PATH='/Users/a/.tadpole/shimbin':\"$PATH\""
        );
        assert!(s[1].then.iter().any(|t| t.contains("~/.zprofile")));
        assert!(s[1].then.iter().any(|t| t.contains(
            "~/.config/fish/config.fish instead: fish_add_path --global --move --prepend '/Users/a/.tadpole/shimbin'"
        )));
        assert_eq!(s[2].command, "open '/Users/a/.tadpole/Tadpole.app'");
        assert!(s[2].then[0].contains("tadpole app install-login"));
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
        i.service = ServiceState::Stopped;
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
    fn a_hung_service_step_says_not_answering_and_gives_the_fail_lines_stop_and_start() {
        let mut i = fine();
        i.service = ServiceState::NotAnswering;
        let s = steps(&i);
        assert_eq!(ids(&i), ["service"]);
        assert!(s[0].say.contains("not answering"), "{}", s[0].say);
        assert_eq!(
            s[0].command,
            "tadpole service stop && tadpole service start"
        );
        let text = render(&i, &s);
        assert!(
            text.contains("Run: tadpole service stop && tadpole service start"),
            "{text}"
        );
        assert!(!text.contains("Run: tadpole service start"), "{text}");
    }

    #[test]
    fn a_stopped_service_step_keeps_the_start_only_advice() {
        let mut i = fine();
        i.service = ServiceState::Stopped;
        let s = steps(&i);
        assert!(s[0].say.contains("not running"), "{}", s[0].say);
        assert_eq!(s[0].command, "tadpole service start");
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
        let i = gather(&probe, ServiceState::Running, false, None, None);
        assert_eq!(i.app, App::NoBundle);
        assert_eq!(asked.get(), 0);
        std::fs::create_dir_all(app_login::bundle_path(home.path())).unwrap();
        let i = gather(&probe, ServiceState::Running, false, None, None);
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
            ServiceState::Running,
            false,
            Some(std::ffi::OsStr::new("/usr/bin")),
            None,
        );
        assert_eq!(i.shim, ShimRestart::NotFirst { dir: shimbin });
    }

    /// The shim advice as one string, for a home and a bash startup file layout.
    fn shim_advice_for(home: &Path) -> String {
        let running = |_: &Path, _: &Path| true;
        let probe = Probe {
            home: Some(home.to_path_buf()),
            app_running: &running,
        };
        let mut i = gather(&probe, ServiceState::Running, false, None, None);
        i.shim = ShimRestart::NotFirst {
            dir: home.join(".tadpole/shimbin"),
        };
        let all: Vec<String> = steps(&i)
            .into_iter()
            .filter(|s| s.id == "shim")
            .flat_map(|s| s.then)
            .collect();
        all.join("\n")
    }

    #[test]
    fn bash_advice_names_the_file_setup_would_pick_and_never_hides_another_g610() {
        // (files already there, the file bash advice must name, files it must not name)
        let cases: [(&[&str], &str, &[&str]); 5] = [
            (&[], "~/.bash_profile", &[".bash_login", "~/.profile"]),
            (
                &[".profile"],
                "~/.profile",
                &["~/.bash_profile", ".bash_login"],
            ),
            (
                &[".bash_login"],
                "~/.bash_login",
                &["~/.bash_profile", "~/.profile"],
            ),
            (
                &[".bash_profile", ".profile"],
                "~/.bash_profile",
                &[".bash_login", "~/.profile"],
            ),
            (
                &[".bash_login", ".profile"],
                "~/.bash_login",
                &["~/.bash_profile", "~/.profile"],
            ),
        ];
        for (present, named, not_named) in cases {
            let home = tempfile::tempdir().unwrap();
            for f in present {
                touch(&home.path().join(f));
            }
            let advice = shim_advice_for(home.path());
            assert!(
                advice.contains(&format!("or {named} (bash)")),
                "{present:?}: {advice}"
            );
            for other in not_named {
                assert!(
                    !advice.contains(other),
                    "{present:?} names {other}: {advice}"
                );
            }
            // The file named is the file setup writes.
            let file = crate::setup::path_line::Shell::Bash.file(home.path());
            assert_eq!(
                file,
                home.path().join(named.trim_start_matches("~/")),
                "{present:?}"
            );
        }
    }

    // ---- #288: the installed launchd agents must point at what is installed ----------

    fn agent_home() -> (tempfile::TempDir, PathBuf) {
        let home = tempfile::tempdir().unwrap();
        let agents = home.path().join("Library/LaunchAgents");
        std::fs::create_dir_all(&agents).unwrap();
        (home, agents)
    }

    fn write_service_agent(agents: &Path, daemon: &Path) -> PathBuf {
        let plist = agents.join(format!("{SERVICE_LABEL}.plist"));
        let text = launchd::service_plist(
            daemon,
            Path::new("/tmp/x.sock"),
            Path::new("/tmp/x.db"),
            Path::new("/tmp/x.log"),
        );
        std::fs::write(&plist, text).unwrap();
        plist
    }

    fn gather_with(home: &Path, installed: Option<&Path>) -> Inputs {
        let running = |_: &Path, _: &Path| true;
        if let Some(installed) = installed {
            use crate::setup::manifest::{FileEntry, Manifest};
            let mut record = Manifest::new("test", std::time::SystemTime::UNIX_EPOCH);
            record.files.push(FileEntry {
                path: installed.display().to_string(),
                sha256: "fake".into(),
            });
            record.save(&home.join(".tadpole/install.json")).unwrap();
        }
        let probe = Probe {
            home: Some(home.to_path_buf()),
            app_running: &running,
        };
        gather(&probe, ServiceState::Running, false, None, None)
    }

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "x").unwrap();
    }

    #[test]
    fn doctor_compares_the_agent_with_the_install_record() {
        use crate::setup::manifest::{FileEntry, Manifest};
        let (home, agents) = agent_home();
        let pinned = home.path().join(".tadpole/bin/tadpoled");
        let helpers = home
            .path()
            .join("Applications/Tadpole.app/Contents/Helpers/tadpoled");
        touch(&pinned);
        touch(&helpers);
        let mut record = Manifest::new("test", std::time::SystemTime::UNIX_EPOCH);
        record.files.push(FileEntry {
            path: pinned.display().to_string(),
            sha256: "fake".into(),
        });
        record
            .save(&home.path().join(".tadpole/install.json"))
            .unwrap();
        write_service_agent(&agents, &pinned);
        let i = gather_with(home.path(), None);
        assert_eq!(i.service_agent_stale, None);
        assert!(!steps(&i).iter().any(|s| s.id == "service_agent"));
        write_service_agent(&agents, &helpers);
        let i = gather_with(home.path(), None);
        let why = i
            .service_agent_stale
            .as_ref()
            .expect("bundle agent must be repaired");
        assert!(why.contains(&pinned.display().to_string()), "{why}");
        assert_eq!(steps(&i)[0].command, "tadpole service install");
    }

    #[test]
    fn a_service_agent_that_points_at_the_installed_binary_is_fine() {
        let (home, agents) = agent_home();
        let bin = home.path().join(".tadpole/bin/tadpoled");
        touch(&bin);
        write_service_agent(&agents, &bin);
        let i = gather_with(home.path(), Some(&bin));
        assert_eq!(i.service_agent_stale, None);
        assert!(steps(&i).is_empty(), "{:?}", steps(&i));
    }

    #[test]
    fn a_service_agent_whose_binary_is_gone_says_so_and_how_to_fix_it() {
        let (home, agents) = agent_home();
        let old = home.path().join("old/tadpoled");
        write_service_agent(&agents, &old); // never created
        let bin = home.path().join(".tadpole/bin/tadpoled");
        touch(&bin);
        let i = gather_with(home.path(), Some(&bin));
        let why = i.service_agent_stale.clone().expect("stale");
        assert!(why.contains(&old.display().to_string()), "{why}");
        assert!(why.contains("is not there"), "{why}");
        let s = steps(&i);
        assert_eq!(s[0].id, "service_agent");
        assert_eq!(s[0].command, "tadpole service install");
        assert!(s[0].say.contains("will not start"), "{}", s[0].say);
    }

    #[test]
    fn a_service_agent_pointing_at_another_copy_is_stale() {
        let (home, agents) = agent_home();
        let other = home.path().join("other/tadpoled");
        touch(&other);
        write_service_agent(&agents, &other);
        let bin = home.path().join(".tadpole/bin/tadpoled");
        touch(&bin);
        let i = gather_with(home.path(), Some(&bin));
        let why = i.service_agent_stale.expect("stale");
        assert!(why.contains(&other.display().to_string()), "{why}");
        assert!(why.contains(&bin.display().to_string()), "{why}");
    }

    #[test]
    fn a_service_agent_under_the_old_name_is_stale_even_if_the_file_exists() {
        let (home, agents) = agent_home();
        let bin = home.path().join(".tadpole/bin/tadpoled");
        touch(&bin);
        let plist = write_service_agent(&agents, &bin);
        let old_name = "treepool"; // legacy-name: a plist written before the rename
        let text = std::fs::read_to_string(&plist).unwrap().replace(
            "`tadpole` (Tadpole). Remove with `tadpole",
            &format!("`{old_name}` (Tadpole). Remove with `{old_name}"),
        );
        std::fs::write(&plist, text).unwrap();
        let i = gather_with(home.path(), None);
        let why = i.service_agent_stale.expect("stale");
        assert!(why.contains("old name"), "{why}");
    }

    #[test]
    fn no_agent_installed_means_nothing_to_check() {
        let (home, _agents) = agent_home();
        let i = gather_with(home.path(), None);
        assert_eq!((i.service_agent_stale, i.app_agent_stale), (None, None));
    }

    #[test]
    fn a_plist_someone_else_wrote_is_not_ours_to_judge() {
        let (home, agents) = agent_home();
        std::fs::write(
            agents.join(format!("{SERVICE_LABEL}.plist")),
            "<plist><dict><key>ProgramArguments</key><array><string>/nope</string></array></dict></plist>",
        )
        .unwrap();
        let i = gather_with(home.path(), None);
        assert_eq!(i.service_agent_stale, None);
    }

    #[test]
    fn a_login_agent_for_a_bundle_that_moved_is_stale() {
        let (home, agents) = agent_home();
        let bundle = app_login::bundle_path(home.path());
        std::fs::create_dir_all(&bundle).unwrap();
        let elsewhere = home.path().join("Apps/Tadpole.app");
        std::fs::write(
            agents.join(format!("{}.plist", launchd::APP_LABEL)),
            launchd::app_plist(&elsewhere),
        )
        .unwrap();
        let i = gather_with(home.path(), None);
        let why = i.app_agent_stale.clone().expect("stale");
        assert!(why.contains(&elsewhere.display().to_string()), "{why}");
        assert!(steps(&i)
            .iter()
            .any(|s| s.id == "app_agent" && s.command == "tadpole app install-login"));
        // Pointing at the installed bundle is fine.
        std::fs::write(
            agents.join(format!("{}.plist", launchd::APP_LABEL)),
            launchd::app_plist(&bundle),
        )
        .unwrap();
        assert_eq!(gather_with(home.path(), None).app_agent_stale, None);
    }

    #[test]
    fn a_stale_service_agent_comes_before_the_start_step() {
        let mut i = fine();
        i.service = ServiceState::Stopped;
        i.service_agent_installed = true;
        i.service_agent_stale = Some("points at /x, which is not there".into());
        assert_eq!(ids(&i), ["service_agent", "service"]);
        let text = render(&i, &steps(&i));
        assert!(text.contains("tadpole service install"), "{text}");
    }

    #[test]
    fn doctor_checks_the_login_agent_against_the_recorded_app() {
        // #341: the agent must open the app setup recorded, not ~/.tadpole/Tadpole.app.
        let (home, agents) = agent_home();
        let app = home.path().join("Applications/Tadpole.app");
        std::fs::create_dir_all(&app).unwrap();
        let mut m =
            crate::setup::manifest::Manifest::new("1.0.0", std::time::SystemTime::UNIX_EPOCH);
        m.app_path = Some(app.display().to_string());
        m.save(&home.path().join(".tadpole/install.json")).unwrap();
        std::fs::write(
            agents.join(format!("{}.plist", launchd::APP_LABEL)),
            launchd::app_plist(&app),
        )
        .unwrap();
        let i = gather_with(home.path(), None);
        assert_eq!(i.bundle, app, "doctor shows the recorded path");
        assert_eq!(i.app_agent_stale, None);
        assert_ne!(i.app, App::NoBundle);
        // An agent for the old place is now the stale one.
        std::fs::write(
            agents.join(format!("{}.plist", launchd::APP_LABEL)),
            launchd::app_plist(&app_login::bundle_path(home.path())),
        )
        .unwrap();
        assert!(gather_with(home.path(), None).app_agent_stale.is_some());
    }
}
