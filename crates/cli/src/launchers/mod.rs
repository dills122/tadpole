//! `tadpole launchers list | verify <name>`: which coding-agent programs are on this Mac, and
//! whether the `git` each one runs is the Tadpole shim. **Read only**: nothing in `list` or
//! `verify` writes a file, changes a setting, starts, quits or signals another program (slice 1
//! of `docs/design/launcher-setup.md`). `setup` and `undo` (slice 2) are in [`wire`]: the only
//! writes, and only the PATH line and the record in `~/.tadpole/install.json`.
//!
//! Three facts, strongest last (design section 5):
//!
//! 1. **Configuration**: the `PATH` the user's login shell builds reaches the shim before any
//!    other `git` (tier 1). Not "the shim folder is first": a user may keep another folder in
//!    front of it that has no `git`, so the test is *which folder's `git` wins*.
//! 2. **The running program**: the `PATH` of the process that runs `git` (tier 2).
//! 3. **Seen by Tadpole**: the daemon's own launcher book says `managed`. Only this says
//!    "Working"; configuration alone never does.
//!
//! The daemon's coverage reply says seen or not in the last 7 days and carries no time, so no
//! "last seen" time is shown, and nothing says "never": a service that is not running makes the
//! third fact *unknown*, not "no".

mod catalog;
mod host;
mod report;
pub(crate) mod shell_doctor;
#[cfg(test)]
mod tests;
mod wire;
#[cfg(test)]
mod wire_tests;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

pub use host::{Host, RealHost};
pub use wire::{display as display_name, is_app, setup, undo, Wire, WireOptions};

use catalog::{Entry, Inspect, Wiring, CATALOG};
use host::{PathRead, Proc};

use crate::client::Client;
use crate::commands::Output;
use crate::error::CliError;

/// How a launcher is present on this Mac.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Install {
    NotInstalled,
    /// Always there (the terminal).
    BuiltIn,
    /// An app bundle, and/or a command found on the PATH or in a usual folder.
    Found {
        app: Option<PathBuf>,
        command: Option<PathBuf>,
    },
    /// Only a copy inside another app, which is not on the user's PATH.
    InsideApp(PathBuf),
}

impl Install {
    pub fn installed(&self) -> bool {
        !matches!(self, Install::NotInstalled)
    }
}

/// What a PATH read means for Tadpole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    /// The first folder on that PATH with a `git` in it is the shim folder.
    Shim,
    /// Another folder's `git` comes first (or the shim folder is not on the PATH at all).
    Other {
        git_dir: Option<String>,
    },
    Unavailable(String),
}

/// One tier's verdict, in the three words the design uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Ok,
    Look,
    Unknown,
}

impl Verdict {
    pub fn word(self) -> &'static str {
        match self {
            Verdict::Ok => "ok",
            Verdict::Look => "look",
            Verdict::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tier {
    pub name: &'static str,
    pub verdict: Verdict,
    pub reason: String,
}

/// The state words of design 3.2, from facts only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    NotInstalled,
    UsedThroughApp,
    NotSetUp,
    RelaunchNeeded,
    WaitingForFirstWorktree,
    Working,
    Unknown,
}

impl State {
    pub fn wire(self) -> &'static str {
        match self {
            State::NotInstalled => "not_installed",
            State::UsedThroughApp => "used_through_app",
            State::NotSetUp => "not_set_up",
            State::RelaunchNeeded => "relaunch_needed",
            State::WaitingForFirstWorktree => "waiting_for_first_worktree",
            State::Working => "working",
            State::Unknown => "unknown",
        }
    }
}

/// Everything known about one launcher.
#[derive(Debug, Clone)]
pub struct Row {
    pub entry: &'static Entry,
    pub install: Install,
    /// Whether the program is running (any of its processes).
    pub running: bool,
    pub tiers: Vec<Tier>,
    pub state: State,
    /// The daemon's answer: seen in the last 7 days, or `None` when the service gave none.
    pub seen: Option<bool>,
}

impl Row {
    /// The words shown for the state. `used_through` names the app for a bundled program.
    pub fn state_text(&self) -> String {
        match self.state {
            State::NotInstalled => "Not installed".into(),
            State::UsedThroughApp => match &self.install {
                Install::InsideApp(app) => {
                    format!("Used through the {} app", app_name(app))
                }
                _ => "Used through an app".into(),
            },
            State::NotSetUp => "Installed, not set up".into(),
            State::RelaunchNeeded => "Set up. Relaunch needed".into(),
            State::WaitingForFirstWorktree => "Set up. Waiting for a first worktree".into(),
            State::Working => "Working".into(),
            State::Unknown => "Installed. Tadpole cannot tell yet".into(),
        }
    }

    /// The daemon's side, in words that never say "never".
    pub fn seen_text(&self) -> &'static str {
        match self.seen {
            Some(true) => "Seen in the last 7 days",
            Some(false) => "Not seen in 7 days",
            None => "Not known (service not running)",
        }
    }
}

fn app_name(app: &Path) -> String {
    app.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_owned()
}

/// What `list` and `verify` look at, read once.
pub struct Scan<'a> {
    host: &'a dyn Host,
    /// Each app folder and its bundle id, read the first time something needs it.
    apps: Vec<(PathBuf, std::cell::OnceCell<Option<String>>)>,
    procs: Option<Vec<Proc>>,
    shim_dir: PathBuf,
    login: PathRead,
    /// Read only when the login probe did not reach the shim, to explain why.
    interactive: Option<PathRead>,
    process_paths: HashMap<u32, PathRead>,
}

impl<'a> Scan<'a> {
    pub fn new(host: &'a dyn Host) -> Scan<'a> {
        let mut scan = Scan::installed_only(host);
        scan.login = host.login_shell_path(false);
        scan.procs = host.processes();
        scan
    }

    /// Only what "installed" needs: the app folders and the command folders. No shell is run
    /// and no process is read.
    fn installed_only(host: &'a dyn Host) -> Scan<'a> {
        let apps = host
            .app_bundles()
            .into_iter()
            .map(|p| (p, std::cell::OnceCell::new()))
            .collect();
        Scan {
            host,
            apps,
            procs: None,
            shim_dir: host.home().join(".tadpole/shimbin"),
            login: PathRead::Unavailable("not asked".into()),
            interactive: None,
            process_paths: HashMap::new(),
        }
    }

    /// The folder the shim lives in: where the install design puts it.
    pub fn shim_dir(&self) -> &Path {
        &self.shim_dir
    }

    fn reach(&self, read: &PathRead) -> Reach {
        match read {
            PathRead::Unavailable(why) => Reach::Unavailable(why.clone()),
            PathRead::Entries(entries) => {
                let git_dir = entries
                    .iter()
                    .find(|d| !d.is_empty() && self.host.is_file(&Path::new(d).join("git")))
                    .cloned();
                match git_dir {
                    Some(d) if self.same_dir(Path::new(&d), &self.shim_dir) => Reach::Shim,
                    other => Reach::Other { git_dir: other },
                }
            }
        }
    }

    fn same_dir(&self, a: &Path, b: &Path) -> bool {
        a == b
            || match (self.host.resolve(a), self.host.resolve(b)) {
                (Some(x), Some(y)) => x == y,
                _ => false,
            }
    }

    fn login_reach(&self) -> Reach {
        self.reach(&self.login)
    }

    /// The bundle id of an app, read once and only when asked.
    fn bundle_id<'s>(
        &'s self,
        path: &Path,
        slot: &'s std::cell::OnceCell<Option<String>>,
    ) -> Option<&'s str> {
        slot.get_or_init(|| self.host.bundle_id(path)).as_deref()
    }

    fn matching_apps<'s>(&'s self, entry: &Entry) -> impl Iterator<Item = &'s PathBuf> + 's {
        let entry = *entry;
        self.apps.iter().filter_map(move |(path, slot)| {
            let by_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| entry.app_names.contains(&n));
            // The name is free to check; the plist is read only when the name did not settle it.
            let by_id = !by_name
                && !entry.bundle_ids.is_empty()
                && self
                    .bundle_id(path, slot)
                    .is_some_and(|id| catalog::bundle_matches(&entry, id));
            (by_id || by_name).then_some(path)
        })
    }

    fn detect(&self, entry: &Entry) -> Install {
        if entry.always_installed {
            return Install::BuiltIn;
        }
        let app = self.matching_apps(entry).next().cloned();
        let command = entry.cli_names.iter().find_map(|name| {
            self.host
                .lookup_dirs()
                .into_iter()
                .map(|d| d.join(name))
                .find(|p| self.host.is_file(p))
                .map(|p| self.host.resolve(&p).unwrap_or(p))
        });
        if app.is_some() || command.is_some() {
            return Install::Found { app, command };
        }
        if let Some((bundle_id, inner)) = entry.bundled_cli {
            let inside = self.apps.iter().find_map(|(path, slot)| {
                (self.bundle_id(path, slot) == Some(bundle_id)
                    && self.host.is_file(&path.join(inner)))
                .then(|| path.clone())
            });
            if let Some(app) = inside {
                return Install::InsideApp(app);
            }
        }
        Install::NotInstalled
    }

    /// The running processes that run `git` for this launcher.
    fn inspected(&self, entry: &Entry, install: &Install) -> Vec<Proc> {
        let bundle = match install {
            Install::Found { app, .. } => app.as_deref(),
            _ => None,
        };
        self.procs
            .iter()
            .flatten()
            .filter(|p| process_matches(&entry.inspect, bundle, &p.exe))
            .cloned()
            .collect()
    }

    fn is_running(&self, entry: &Entry, install: &Install, inspected: &[Proc]) -> bool {
        if !inspected.is_empty() {
            return true;
        }
        let Install::Found { app: Some(app), .. } = install else {
            return false;
        };
        let _ = entry;
        let prefix = format!("{}/", app.display());
        self.procs
            .iter()
            .flatten()
            .any(|p| p.exe.starts_with(&prefix))
    }

    fn process_reach(&mut self, pid: u32) -> Reach {
        let read = self
            .process_paths
            .entry(pid)
            .or_insert_with(|| self.host.process_path(pid))
            .clone();
        self.reach(&read)
    }

    fn explain_login(&mut self) -> Option<Reach> {
        if self.interactive.is_none() {
            self.interactive = Some(self.host.login_shell_path(true));
        }
        self.interactive.as_ref().map(|r| self.reach(r))
    }

    /// Tiers 1 to 3 and the state for one launcher. `seen` is the daemon's answer.
    pub fn row(&mut self, entry: &'static Entry, seen: Option<bool>, explain: bool) -> Row {
        let install = self.detect(entry);
        if !install.installed() {
            return Row {
                entry,
                install,
                running: false,
                tiers: Vec::new(),
                state: State::NotInstalled,
                seen,
            };
        }
        let inspected = self.inspected(entry, &install);
        let running = self.is_running(entry, &install, &inspected);
        if matches!(install, Install::InsideApp(_)) {
            return Row {
                entry,
                install,
                running,
                tiers: Vec::new(),
                state: if seen == Some(true) {
                    State::Working
                } else {
                    State::UsedThroughApp
                },
                seen,
            };
        }

        let login = self.login_reach();
        let tier1 = self.tier_config(&login, explain);
        let (tier2, any_shim, readable) = self.tier_process(entry, running, &inspected);
        let tier3 = tier_seen(seen);

        let configured = matches!(login, Reach::Shim);
        let state = if seen == Some(true) {
            State::Working
        } else if matches!(login, Reach::Unavailable(_)) && !any_shim {
            State::Unknown
        } else if configured && readable > 0 && !any_shim {
            State::RelaunchNeeded
        } else if configured || any_shim {
            State::WaitingForFirstWorktree
        } else {
            State::NotSetUp
        };
        Row {
            entry,
            install,
            running,
            tiers: vec![tier1, tier2, tier3],
            state,
            seen,
        }
    }

    fn tier_config(&mut self, login: &Reach, explain: bool) -> Tier {
        let name = "Configuration";
        let shim = home_short(&self.shim_dir, &self.host.home());
        match login {
            Reach::Shim => Tier {
                name,
                verdict: Verdict::Ok,
                reason: format!("the login shell's PATH reaches {shim} before any other git"),
            },
            Reach::Other { git_dir } => {
                let mut reason = match git_dir {
                    Some(d) => format!(
                        "the login shell's PATH finds git in {} first, not in {shim}",
                        home_short(Path::new(d), &self.host.home())
                    ),
                    None => format!("the login shell's PATH has no git before {shim}"),
                };
                if explain {
                    if let Some(Reach::Shim) = self.explain_login() {
                        reason.push_str(
                            "; an interactive shell (-i) does reach it, so the line may be in a file only interactive shells read, such as ~/.zshrc",
                        );
                    }
                }
                Tier {
                    name,
                    verdict: Verdict::Look,
                    reason,
                }
            }
            Reach::Unavailable(why) => Tier {
                name,
                verdict: Verdict::Unknown,
                reason: format!("could not ask the login shell: {why}"),
            },
        }
    }

    /// Tier 2: the PATH of the processes that run git. Also the number of processes whose PATH
    /// reached the shim, and how many could be read.
    fn tier_process(
        &mut self,
        entry: &Entry,
        running: bool,
        inspected: &[Proc],
    ) -> (Tier, bool, usize) {
        let name = "Running program";
        let display = entry.display;
        if self.procs.is_none() {
            return (
                Tier {
                    name,
                    verdict: Verdict::Unknown,
                    reason: "the process list could not be read".into(),
                },
                false,
                0,
            );
        }
        if entry.always_installed {
            return (
                Tier {
                    name,
                    verdict: Verdict::Unknown,
                    reason: "each terminal window has its own environment; open a new one to test"
                        .into(),
                },
                false,
                0,
            );
        }
        if !running {
            return (
                Tier {
                    name,
                    verdict: Verdict::Unknown,
                    reason: format!("{display} is not running, so its PATH cannot be read"),
                },
                false,
                0,
            );
        }
        if inspected.is_empty() {
            return (
                Tier {
                    name,
                    verdict: Verdict::Unknown,
                    reason: format!(
                        "{display} is running, but none of the processes that run git was found"
                    ),
                },
                false,
                0,
            );
        }
        let (mut with_shim, mut readable) = (0, 0);
        for p in inspected {
            match self.process_reach(p.pid) {
                Reach::Shim => {
                    with_shim += 1;
                    readable += 1;
                }
                Reach::Other { .. } => readable += 1,
                Reach::Unavailable(_) => {}
            }
        }
        let total = inspected.len();
        let tier = if readable == 0 {
            Tier {
                name,
                verdict: Verdict::Unknown,
                reason: format!("none of {display}'s {total} processes could be read"),
            }
        } else if with_shim > 0 {
            Tier {
                name,
                verdict: Verdict::Ok,
                reason: format!(
                    "{with_shim} of {readable} readable processes reach the shim before any other git"
                ),
            }
        } else {
            Tier {
                name,
                verdict: Verdict::Look,
                reason: format!(
                    "none of {display}'s {readable} readable processes reaches the shim: it started before the change, or does not read the login shell's PATH ({})",
                    match entry.wiring {
                        Wiring::App => "quit it and open it again",
                        Wiring::Shell => "start it again from a new terminal",
                    }
                ),
            }
        };
        (tier, with_shim > 0, readable)
    }
}

fn tier_seen(seen: Option<bool>) -> Tier {
    let name = "Seen by Tadpole";
    match seen {
        Some(true) => Tier {
            name,
            verdict: Verdict::Ok,
            reason: "Tadpole saw it make a worktree in the last 7 days".into(),
        },
        Some(false) => Tier {
            name,
            verdict: Verdict::Unknown,
            reason: "not seen in 7 days".into(),
        },
        None => Tier {
            name,
            verdict: Verdict::Unknown,
            reason: "the Tadpole service is not running, so what it has seen is not known".into(),
        },
    }
}

/// Whether a process's executable path is one this entry inspects.
pub fn process_matches(rule: &Inspect, bundle: Option<&Path>, exe: &str) -> bool {
    let last = exe.rsplit('/').next().unwrap_or("");
    let by_name = !last.is_empty()
        && (rule.exe_names.contains(&last)
            || rule.exe_prefixes.iter().any(|p| last.starts_with(p)));
    let by_versions = rule.versions_dir.is_some_and(|dir| {
        let mut parts = exe.rsplit('/').skip(1);
        parts.next() == Some("versions") && parts.next() == Some(dir)
    });
    let by_bundle = rule.in_bundle
        && bundle.is_some_and(|b| {
            let b = b.display().to_string();
            exe.starts_with(&format!("{b}/")) && !exe.starts_with(&format!("{b}/Contents/MacOS/"))
        });
    (by_name || by_versions || by_bundle)
        && rule.path_contains.is_none_or(|c| exe.contains(c))
        && rule.path_excludes.is_none_or(|c| !exe.contains(c))
}

/// `path` with the home folder shown as `~`.
pub fn home_short(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if !home.as_os_str().is_empty() => {
            format!("~/{}", rest.display())
        }
        _ => path.display().to_string(),
    }
}

/// The daemon's launcher book: launcher name to "seen in the last 7 days". `None` when the
/// service did not answer.
fn seen_by_daemon(client: &Client) -> Option<HashSet<String>> {
    let status = client
        .call("diagnostics.status", serde_json::json!({}))
        .ok()?;
    seen_from_status(&status)
}

pub fn seen_from_status(status: &Value) -> Option<HashSet<String>> {
    let launchers = status.get("launchers")?.as_array()?;
    Some(
        launchers
            .iter()
            .filter(|l| l.pointer("/coverage/state").and_then(Value::as_str) == Some("managed"))
            .filter_map(|l| l.get("launcher").and_then(Value::as_str))
            .map(str::to_owned)
            .collect(),
    )
}

/// `diagnostics.status` with the launchers that are not installed here taken out, for the text
/// of `status` and `coverage` (owner answer L5, 2026-12-09). A launcher is kept when Tadpole has
/// seen it (`managed`), when it is installed, and when this catalog does not know it at all.
/// The service's own answer, and `--json`, are not changed.
pub fn hide_not_installed(status: &Value, host: &dyn Host) -> Value {
    let Some(launchers) = status.get("launchers").and_then(Value::as_array) else {
        return status.clone();
    };
    let scan = Scan::installed_only(host);
    let kept: Vec<Value> = launchers
        .iter()
        .filter(|l| {
            let managed = l.pointer("/coverage/state").and_then(Value::as_str) == Some("managed");
            let known = l
                .get("launcher")
                .and_then(Value::as_str)
                .and_then(catalog::find);
            managed || known.is_none_or(|e| scan.detect(e).installed())
        })
        .cloned()
        .collect();
    let mut out = status.clone();
    out["launchers"] = Value::Array(kept);
    out
}

/// What `launchers setup` recorded in `~/.tadpole/install.json`. A missing or unreadable
/// record is "nothing recorded" here: `list` and `verify` only read, and `setup`/`undo` refuse
/// an unreadable record themselves.
fn wired(host: &dyn Host) -> report::Wired {
    let home = host.home();
    if home.as_os_str().is_empty() {
        return report::Wired::new();
    }
    crate::setup::manifest::Manifest::load(&home.join(".tadpole/install.json"))
        .ok()
        .flatten()
        .map(|m| m.shell_records().launchers)
        .unwrap_or_default()
}

/// `tadpole launchers list [--all]`.
pub fn list(host: &dyn Host, client: &Client, all: bool) -> Result<Output, CliError> {
    list_with(host, seen_by_daemon(client), all)
}

pub fn list_with(
    host: &dyn Host,
    seen: Option<HashSet<String>>,
    all: bool,
) -> Result<Output, CliError> {
    let mut scan = Scan::new(host);
    let rows: Vec<Row> = CATALOG
        .iter()
        .map(|e| {
            let s = seen.as_ref().map(|set| set.contains(e.id));
            scan.row(e, s, false)
        })
        .collect();
    Ok(report::list(
        &rows,
        &scan,
        seen.is_some(),
        all,
        &wired(host),
    ))
}

/// `tadpole launchers verify <name|all>`.
pub fn verify(host: &dyn Host, client: &Client, name: &str) -> Result<Output, CliError> {
    verify_with(host, seen_by_daemon(client), name)
}

pub fn verify_with(
    host: &dyn Host,
    seen: Option<HashSet<String>>,
    name: &str,
) -> Result<Output, CliError> {
    let entries: Vec<&'static Entry> = if name == "all" {
        CATALOG.iter().collect()
    } else {
        match catalog::find(name) {
            Some(e) => vec![e],
            None => {
                let ids: Vec<&str> = CATALOG.iter().map(|e| e.id).collect();
                return Err(CliError::Usage(format!(
                    "`{name}` is not a launcher Tadpole knows. Use one of: {}, or `all`.",
                    ids.join(", ")
                )));
            }
        }
    };
    let mut scan = Scan::new(host);
    let rows: Vec<Row> = entries
        .into_iter()
        .map(|e| {
            let s = seen.as_ref().map(|set| set.contains(e.id));
            scan.row(e, s, true)
        })
        .filter(|r| name != "all" || r.install.installed())
        .collect();
    Ok(report::verify(&rows, &scan, seen.is_some(), &wired(host)))
}

pub(crate) fn shell_operation(
    host: &dyn Host,
    name: &str,
    undo: bool,
) -> Result<(crate::setup::shell_inventory::write::Operation, String), CliError> {
    use crate::setup::shell_inventory::write::Operation;
    if undo && name == "all" {
        return Ok((Operation::Undo(name.into()), String::new()));
    }
    let entry = catalog::find(name).ok_or_else(|| {
        CliError::Usage("Choose a supported launcher from tadpole launchers list.".into())
    })?;
    if undo {
        return Ok((Operation::Undo(entry.id.into()), String::new()));
    }
    let mut scan = Scan::installed_only(host);
    scan.procs = host.processes();
    let row = scan.row(entry, None, false);
    if !entry.supported || matches!(row.install, Install::NotInstalled | Install::InsideApp(_)) {
        return Err(CliError::Usage(
            "Choose a supported installed program outside other apps.".into(),
        ));
    }
    Ok((
        Operation::Launcher(entry.id.into(), row.running),
        wire::relaunch(entry, row.running),
    ))
}
