//! Launcher detection with a fake Mac: a made-up home folder, app list, process table and
//! shell. Nothing real is read (tenet 15).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::catalog::{self, CATALOG};
use super::host::{parse_ps_list, path_from_marked, path_from_ps_env, Host, PathRead, Proc};
use super::*;
use crate::error::exit;

const HOME: &str = "/Users/t";
pub(super) const SHIM: &str = "/Users/t/.tadpole/shimbin";

pub(super) struct Fake {
    home: PathBuf,
    apps: Vec<(PathBuf, Option<String>)>,
    files: HashSet<PathBuf>,
    links: HashMap<PathBuf, PathBuf>,
    procs: Option<Vec<Proc>>,
    proc_paths: HashMap<u32, PathRead>,
    login: PathRead,
    interactive: PathRead,
    /// How many times a bundle id was asked for.
    plist_reads: std::cell::Cell<usize>,
}

pub(super) fn entries(list: &[&str]) -> PathRead {
    PathRead::Entries(list.iter().map(|s| (*s).to_owned()).collect())
}

impl Fake {
    /// A Mac with plain system Git and a login PATH that does not reach the shim.
    pub(super) fn new() -> Fake {
        let mut f = Fake {
            home: HOME.into(),
            apps: Vec::new(),
            files: HashSet::new(),
            links: HashMap::new(),
            procs: Some(Vec::new()),
            proc_paths: HashMap::new(),
            login: entries(&["/usr/bin", "/bin"]),
            interactive: entries(&["/usr/bin", "/bin"]),
            plist_reads: std::cell::Cell::new(0),
        };
        f.files.insert("/usr/bin/git".into());
        f.files.insert(format!("{SHIM}/git").into());
        f
    }

    pub(super) fn app(mut self, path: &str, id: Option<&str>) -> Fake {
        self.apps.push((path.into(), id.map(str::to_owned)));
        self
    }

    pub(super) fn file(mut self, path: &str) -> Fake {
        self.files.insert(path.into());
        self
    }

    pub(super) fn link(mut self, from: &str, to: &str) -> Fake {
        self.files.insert(from.into());
        self.links.insert(from.into(), to.into());
        self
    }

    pub(super) fn proc(mut self, pid: u32, exe: &str, path: PathRead) -> Fake {
        self.procs.get_or_insert_with(Vec::new).push(Proc {
            pid,
            exe: exe.into(),
        });
        self.proc_paths.insert(pid, path);
        self
    }

    /// The same fake Mac with its home folder at `home` (a temporary folder), so a test of
    /// `setup` and `undo` writes only there. The login PATH is the system one.
    pub(super) fn at_home(mut self, home: &Path) -> Fake {
        self.home = home.to_path_buf();
        self.files.insert(home.join(".tadpole/shimbin/git"));
        self
    }

    /// The login shell's PATH from now on: the shim folder under this fake's home first.
    pub(super) fn login_reaches_shim(mut self) -> Fake {
        let shim = self.home.join(".tadpole/shimbin").display().to_string();
        self.login = entries(&[&shim, "/usr/bin", "/bin"]);
        self
    }

    pub(super) fn login_with_shim(mut self) -> Fake {
        self.login = entries(&[SHIM, "/usr/bin", "/bin"]);
        self
    }

    /// The login shell's answer from now on, whatever it is.
    pub(super) fn login(mut self, read: PathRead) -> Fake {
        self.login = read;
        self
    }

    /// A Mac whose process list cannot be read.
    pub(super) fn no_process_list(mut self) -> Fake {
        self.procs = None;
        self
    }
}

impl Host for Fake {
    fn home(&self) -> PathBuf {
        self.home.clone()
    }
    fn app_bundles(&self) -> Vec<PathBuf> {
        self.apps.iter().map(|(p, _)| p.clone()).collect()
    }
    fn bundle_id(&self, app: &Path) -> Option<String> {
        self.plist_reads.set(self.plist_reads.get() + 1);
        self.apps.iter().find(|(p, _)| p == app)?.1.clone()
    }
    fn lookup_dirs(&self) -> Vec<PathBuf> {
        vec![
            "/Users/t/.local/bin".into(),
            "/opt/homebrew/bin".into(),
            "/usr/local/bin".into(),
        ]
    }
    fn is_file(&self, path: &Path) -> bool {
        self.files.contains(path)
    }
    fn resolve(&self, path: &Path) -> Option<PathBuf> {
        Some(self.links.get(path).cloned().unwrap_or_else(|| path.into()))
    }
    fn processes(&self) -> Option<Vec<Proc>> {
        self.procs.clone()
    }
    fn process_path(&self, pid: u32) -> PathRead {
        self.proc_paths
            .get(&pid)
            .cloned()
            .unwrap_or(PathRead::Unavailable("gone".into()))
    }
    fn login_shell_path(&self, interactive: bool) -> PathRead {
        if interactive {
            self.interactive.clone()
        } else {
            self.login.clone()
        }
    }
}

fn row(fake: &Fake, id: &str, seen: Option<bool>) -> Row {
    let mut scan = Scan::new(fake);
    scan.row(catalog::find(id).unwrap(), seen, true)
}

fn seen(ids: &[&str]) -> Option<HashSet<String>> {
    Some(ids.iter().map(|s| (*s).to_owned()).collect())
}

fn claude_desktop() -> Fake {
    Fake::new().app(
        "/Applications/Claude.app",
        Some("com.anthropic.claudefordesktop"),
    )
}

// --- the catalog ------------------------------------------------------------------------------

#[test]
fn catalog_ids_are_unique_and_the_supported_set_is_the_owners_l8_answer() {
    let ids: HashSet<_> = CATALOG.iter().map(|e| e.id).collect();
    assert_eq!(ids.len(), CATALOG.len());
    let supported: HashSet<_> = CATALOG
        .iter()
        .filter(|e| e.supported)
        .map(|e| e.id)
        .collect();
    let want: HashSet<_> = [
        "orchestrator",
        "claude_cli",
        "claude_desktop",
        "codex_cli",
        "codex_desktop",
        "opencode",
        "cursor",
        "vscode",
        "plain_terminal",
    ]
    .into_iter()
    .collect();
    assert_eq!(supported, want);
    for id in ["jetbrains", "zed", "windsurf", "gemini"] {
        assert!(!catalog::find(id).unwrap().supported, "{id}");
    }
}

#[test]
fn the_wire_names_the_daemon_already_uses_are_in_the_catalog() {
    for id in [
        "orchestrator",
        "claude_cli",
        "codex_desktop",
        "plain_terminal",
    ] {
        assert!(catalog::find(id).is_some(), "{id}");
    }
}

// --- detection --------------------------------------------------------------------------------

#[test]
fn an_app_is_found_by_its_bundle_id_not_its_name() {
    let f = Fake::new().app("/Applications/Renamed.app", Some("com.microsoft.VSCode"));
    assert!(row(&f, "vscode", None).install.installed());
    assert!(!row(&f, "cursor", None).install.installed());
}

#[test]
fn an_unverified_bundle_id_falls_back_to_the_app_name() {
    let f = Fake::new().app("/Applications/Cursor.app", Some("not.the.id.we.guessed"));
    assert!(row(&f, "cursor", None).install.installed());
}

#[test]
fn a_prefix_row_finds_any_jetbrains_ide() {
    let f = Fake::new().app("/Applications/WebStorm.app", Some("com.jetbrains.WebStorm"));
    let r = row(&f, "jetbrains", None);
    assert!(r.install.installed());
    assert!(!r.entry.supported);
}

#[test]
fn a_command_is_found_in_a_usual_folder_and_its_symlink_is_resolved() {
    let f = Fake::new().link(
        "/Users/t/.local/bin/claude",
        "/Users/t/.local/share/claude/versions/2.1.341",
    );
    let r = row(&f, "claude_cli", None);
    assert_eq!(
        r.install,
        Install::Found {
            app: None,
            command: Some("/Users/t/.local/share/claude/versions/2.1.341".into())
        }
    );
}

#[test]
fn a_codex_copy_inside_the_chatgpt_app_is_used_through_the_app_not_set_up() {
    let f = Fake::new()
        .app("/Applications/ChatGPT.app", Some("com.openai.codex"))
        .file("/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex");
    let cli = row(&f, "codex_cli", None);
    assert!(matches!(cli.install, Install::InsideApp(_)));
    assert_eq!(cli.state, State::UsedThroughApp);
    assert_eq!(cli.state_text(), "Used through the ChatGPT app");
    assert!(cli.tiers.is_empty());
    assert!(row(&f, "codex_desktop", None).install.installed());
}

#[test]
fn a_codex_command_on_the_path_wins_over_the_bundled_copy() {
    let f = Fake::new()
        .app("/Applications/ChatGPT.app", Some("com.openai.codex"))
        .file("/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex")
        .file("/opt/homebrew/bin/codex");
    assert!(matches!(
        row(&f, "codex_cli", None).install,
        Install::Found {
            command: Some(_),
            ..
        }
    ));
}

#[test]
fn the_terminal_is_always_there() {
    assert_eq!(
        row(&Fake::new(), "plain_terminal", None).install,
        Install::BuiltIn
    );
}

// --- state: from facts only -------------------------------------------------------------------

#[test]
fn not_installed_is_its_own_state() {
    let r = row(&Fake::new(), "cursor", None);
    assert_eq!(r.state, State::NotInstalled);
    assert!(r.tiers.is_empty());
}

#[test]
fn installed_with_a_login_path_that_misses_the_shim_is_not_set_up() {
    let r = row(&claude_desktop(), "claude_desktop", Some(false));
    assert_eq!(r.state, State::NotSetUp);
    assert_eq!(r.tiers[0].verdict, Verdict::Look);
    assert!(
        r.tiers[0].reason.contains("/usr/bin"),
        "{}",
        r.tiers[0].reason
    );
}

#[test]
fn the_shim_wins_when_another_folder_in_front_has_no_git() {
    // The owner's real login PATH has another tool's folder in front of the shim folder.
    let mut f = claude_desktop();
    f.login = entries(&["/Users/t/.opencode/bin", SHIM, "/usr/bin"]);
    let r = row(&f, "claude_desktop", Some(false));
    assert_eq!(r.tiers[0].verdict, Verdict::Ok, "{}", r.tiers[0].reason);
    assert_eq!(r.state, State::WaitingForFirstWorktree);
}

#[test]
fn a_git_in_front_of_the_shim_means_not_set_up() {
    let mut f = claude_desktop().file("/opt/homebrew/bin/git");
    f.login = entries(&["/opt/homebrew/bin", SHIM, "/usr/bin"]);
    let r = row(&f, "claude_desktop", Some(false));
    assert_eq!(r.state, State::NotSetUp);
    assert!(r.tiers[0].reason.contains("/opt/homebrew/bin"));
}

#[test]
fn set_up_and_not_running_waits_for_a_first_worktree() {
    let r = row(
        &claude_desktop().login_with_shim(),
        "claude_desktop",
        Some(false),
    );
    assert_eq!(r.state, State::WaitingForFirstWorktree);
    assert_eq!(r.tiers[1].verdict, Verdict::Unknown);
    assert!(r.tiers[1].reason.contains("not running"));
}

#[test]
fn a_running_program_with_an_old_path_needs_a_relaunch() {
    let f = claude_desktop()
        .login_with_shim()
        .proc(
            10,
            "/Applications/Claude.app/Contents/MacOS/Claude",
            entries(&["/usr/bin"]),
        )
        .proc(
            11,
            "/Users/t/Library/Application Support/Claude/claude-code/2.1.0/claude",
            entries(&["/usr/bin", "/bin"]),
        );
    let r = row(&f, "claude_desktop", Some(false));
    assert!(r.running);
    assert_eq!(r.state, State::RelaunchNeeded);
    assert_eq!(r.tiers[1].verdict, Verdict::Look);
    assert!(r.tiers[1].reason.contains("quit it and open it again"));
}

#[test]
fn a_running_program_that_reaches_the_shim_waits_for_a_first_worktree() {
    let f = claude_desktop().login_with_shim().proc(
        11,
        "/Users/t/Library/Application Support/Claude/claude-code/2.1.0/claude",
        entries(&[SHIM, "/usr/bin"]),
    );
    let r = row(&f, "claude_desktop", Some(false));
    assert_eq!(r.tiers[1].verdict, Verdict::Ok);
    assert_eq!(r.state, State::WaitingForFirstWorktree);
}

#[test]
fn working_is_only_ever_the_daemons_word() {
    // Not set up by every other fact, yet the daemon saw it: Working.
    let r = row(&claude_desktop(), "claude_desktop", Some(true));
    assert_eq!(r.state, State::Working);
    // Fully configured and running right, but the daemon did not see it: not Working.
    let f = claude_desktop().login_with_shim().proc(
        11,
        "/Users/t/Library/Application Support/Claude/claude-code/2.1.0/claude",
        entries(&[SHIM]),
    );
    assert_ne!(row(&f, "claude_desktop", Some(false)).state, State::Working);
    // And when the service did not answer, nothing is Working.
    assert_ne!(row(&f, "claude_desktop", None).state, State::Working);
}

#[test]
fn a_login_shell_that_cannot_be_asked_is_unknown_not_ok() {
    let mut f = claude_desktop();
    f.login = PathRead::Unavailable("the login shell did not answer".into());
    let r = row(&f, "claude_desktop", Some(false));
    assert_eq!(r.state, State::Unknown);
    assert_eq!(r.tiers[0].verdict, Verdict::Unknown);
}

#[test]
fn a_partly_new_program_is_not_called_a_relaunch() {
    // One process has the shim, one is older: not "relaunch needed", but not a pass either
    // (#766): the older one can still make a worktree Tadpole does not see.
    let f = Fake::new()
        .link(
            "/Users/t/.local/bin/claude",
            "/Users/t/.local/share/claude/versions/2.1.341",
        )
        .proc(
            5,
            "/Users/t/.local/share/claude/versions/2.1.341",
            entries(&[SHIM]),
        )
        .proc(
            6,
            "/Users/t/.local/share/claude/versions/2.1.340",
            entries(&["/usr/bin"]),
        );
    let r = row(&f.login_with_shim(), "claude_cli", Some(false));
    assert_eq!(r.tiers[1].verdict, Verdict::Look, "{}", r.tiers[1].reason);
    assert_eq!(r.state, State::WaitingForFirstWorktree);
}

#[test]
fn the_unreadable_process_is_unknown() {
    let f = claude_desktop().login_with_shim().proc(
        11,
        "/Users/t/Library/Application Support/Claude/claude-code/2.1.0/claude",
        PathRead::Unavailable("blocked".into()),
    );
    let r = row(&f, "claude_desktop", Some(false));
    assert_eq!(r.tiers[1].verdict, Verdict::Unknown);
    assert_eq!(r.state, State::WaitingForFirstWorktree);
}

#[test]
fn an_unreadable_process_list_is_unknown() {
    let mut f = claude_desktop().login_with_shim();
    f.procs = None;
    let r = row(&f, "claude_desktop", Some(false));
    assert_eq!(r.tiers[1].verdict, Verdict::Unknown);
}

#[test]
fn an_interactive_only_path_line_is_explained() {
    let mut f = claude_desktop();
    f.interactive = entries(&[SHIM, "/usr/bin"]);
    let r = row(&f, "claude_desktop", Some(false));
    assert_eq!(r.state, State::NotSetUp);
    assert!(
        r.tiers[0].reason.contains("interactive"),
        "{}",
        r.tiers[0].reason
    );
}

// --- which process is inspected ---------------------------------------------------------------

#[test]
fn orchestrators_daemon_is_inspected_not_the_app() {
    let f = Fake::new()
        .app(
            "/Applications/Agent Orchestrator.app",
            Some("dev.agent-orchestrator.desktop"),
        )
        .login_with_shim()
        .proc(
            1,
            "/Applications/Agent Orchestrator.app/Contents/MacOS/Agent Orchestrator",
            entries(&["/usr/bin"]),
        )
        .proc(2, "/Users/t/.ao/runtime/ao", entries(&[SHIM, "/usr/bin"]));
    let r = row(&f, "orchestrator", Some(false));
    assert!(r.running);
    assert_eq!(r.tiers[1].verdict, Verdict::Ok, "{}", r.tiers[1].reason);
    assert_eq!(r.state, State::WaitingForFirstWorktree);
}

#[test]
fn a_running_app_with_no_helper_process_says_so() {
    let f = claude_desktop().login_with_shim().proc(
        10,
        "/Applications/Claude.app/Contents/MacOS/Claude",
        entries(&["/usr/bin"]),
    );
    let r = row(&f, "claude_desktop", Some(false));
    assert!(r.running);
    assert_eq!(r.tiers[1].verdict, Verdict::Unknown);
    assert!(r.tiers[1]
        .reason
        .contains("none of the processes that run git"));
}

#[test]
fn the_desktop_and_terminal_claude_processes_are_told_apart() {
    let claude = &catalog::find("claude_cli").unwrap().inspect;
    let desktop = &catalog::find("claude_desktop").unwrap().inspect;
    let cli_exe = "/Users/t/.local/share/claude/versions/2.1.341";
    let desktop_exe = "/Users/t/Library/Application Support/Claude/claude-code/2.1.0/claude";
    assert!(process_matches(claude, None, cli_exe));
    assert!(!process_matches(claude, None, desktop_exe));
    assert!(process_matches(desktop, None, desktop_exe));
    assert!(!process_matches(desktop, None, cli_exe));
}

#[test]
fn a_bundle_rule_skips_the_main_executable_and_other_apps() {
    let rule = &catalog::find("codex_desktop").unwrap().inspect;
    let app = Path::new("/Applications/ChatGPT.app");
    assert!(!process_matches(
        rule,
        Some(app),
        "/Applications/ChatGPT.app/Contents/MacOS/ChatGPT"
    ));
    assert!(process_matches(
        rule,
        Some(app),
        "/Applications/ChatGPT.app/Contents/Frameworks/Helper.app/Contents/MacOS/Helper"
    ));
    assert!(!process_matches(
        rule,
        Some(app),
        "/Applications/Other.app/Contents/Frameworks/H"
    ));
    assert!(!process_matches(
        rule,
        None,
        "/Applications/ChatGPT.app/Contents/Frameworks/H"
    ));
}

// --- list -------------------------------------------------------------------------------------

fn mac() -> Fake {
    Fake::new()
        .app(
            "/Applications/Agent Orchestrator.app",
            Some("dev.agent-orchestrator.desktop"),
        )
        .app(
            "/Applications/Claude.app",
            Some("com.anthropic.claudefordesktop"),
        )
        .app("/Applications/ChatGPT.app", Some("com.openai.codex"))
        .app("/Applications/WebStorm.app", Some("com.jetbrains.WebStorm"))
        .file("/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex")
        .link(
            "/Users/t/.local/bin/claude",
            "/Users/t/.local/share/claude/versions/2.1.341",
        )
        .file("/Users/t/.local/bin/aider")
}

#[test]
fn list_hides_programs_that_are_not_installed_and_says_so() {
    let out = list_with(&mac(), seen(&["orchestrator"]), false).unwrap();
    assert_eq!(out.code, exit::OK);
    assert!(out.text.contains("Claude (desktop)"), "{}", out.text);
    assert!(!out.text.contains("Cursor  "), "{}", out.text);
    assert!(
        out.text.contains("Not installed here, so not listed: "),
        "{}",
        out.text
    );
    assert!(out.text.contains("(use --all to list them)"));
    let ids: Vec<&str> = out.json["launchers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["id"].as_str().unwrap())
        .collect();
    assert!(!ids.contains(&"cursor"));
    assert!(ids.contains(&"claude_desktop") && ids.contains(&"orchestrator"));
    assert!(out.json["not_installed"]
        .as_array()
        .unwrap()
        .contains(&json!("cursor")));
}

#[test]
fn list_all_includes_the_programs_that_are_not_installed() {
    let out = list_with(&mac(), seen(&[]), true).unwrap();
    let cursor = out.json["launchers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["id"] == "cursor")
        .unwrap();
    assert_eq!(cursor["state"], "not_installed");
    assert_eq!(cursor["installed"], false);
}

/// The app offers its shell review (Review shells…, #807) only when the list says which shell plan it speaks (#868):
/// both the default list and `--all` carry it.
#[test]
fn list_json_carries_the_shell_plan_version_the_app_reads() {
    for all in [false, true] {
        let out = list_with(&mac(), seen(&[]), all).unwrap();
        assert_eq!(out.json["shell_plan_version"], json!(1), "all: {all}");
    }
}

#[test]
fn list_puts_unsupported_programs_under_found_not_supported_yet() {
    let out = list_with(&mac(), seen(&[]), false).unwrap();
    assert!(
        out.text
            .contains("Found, not supported yet: JetBrains IDEs, aider"),
        "{}",
        out.text
    );
    let ids: Vec<&str> = out.json["found_not_supported"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["jetbrains", "aider"]);
    assert!(!out.json["launchers"]
        .as_array()
        .unwrap()
        .iter()
        .any(|l| l["id"] == "jetbrains"));
}

#[test]
fn list_words_an_unseen_program_as_not_seen_in_7_days_never_missed() {
    let out = list_with(&mac(), seen(&["orchestrator"]), false).unwrap();
    assert!(out.text.contains("Not seen in 7 days"), "{}", out.text);
    assert!(out.text.contains("Seen in the last 7 days"));
    assert!(!out.text.to_lowercase().contains("missed"));
    assert!(!out.text.to_lowercase().contains("never"));
}

#[test]
fn list_without_the_service_shows_nothing_as_working_and_does_not_say_never() {
    let out = list_with(&mac(), None, false).unwrap();
    assert_eq!(out.code, exit::OK);
    assert_eq!(out.json["service_running"], false);
    assert!(out.text.contains("service is not running"), "{}", out.text);
    assert!(
        !out.text.lines().any(|l| l.contains("  Working  ")),
        "{}",
        out.text
    );
    assert!(!out.text.to_lowercase().contains("never"));
    for l in out.json["launchers"].as_array().unwrap() {
        assert!(l["seen_within_7_days"].is_null(), "{l}");
        assert_ne!(l["state"], "working");
    }
}

#[test]
fn list_json_has_the_documented_keys_and_no_environment() {
    let out = list_with(&mac(), seen(&["claude_cli"]), false).unwrap();
    assert_eq!(out.json["schema"], 1);
    assert_eq!(out.json["shim_dir"], SHIM);
    let l = &out.json["launchers"][0];
    for key in [
        "id",
        "name",
        "supported",
        "installed",
        "installed_as",
        "running",
        "state",
        "state_text",
        "relaunch_required",
        "wired",
        "seen_within_7_days",
    ] {
        assert!(l.get(key).is_some(), "missing {key}");
    }
    assert!(l["wired"].is_null());
    assert!(l.get("tiers").is_none(), "list carries no tiers");
}

#[test]
fn a_bundled_codex_copy_is_listed_as_used_through_the_app() {
    let out = list_with(&mac(), seen(&[]), false).unwrap();
    assert!(
        out.text.contains("Used through the ChatGPT app"),
        "{}",
        out.text
    );
}

// --- verify -----------------------------------------------------------------------------------

#[test]
fn verify_prints_the_three_tiers_and_the_state() {
    let f = claude_desktop().login_with_shim().proc(
        11,
        "/Users/t/Library/Application Support/Claude/claude-code/2.1.0/claude",
        entries(&["/usr/bin"]),
    );
    let out = verify_with(&f, seen(&[]), "claude_desktop").unwrap();
    assert_eq!(out.code, exit::ATTENTION, "a tier says look");
    assert!(out.text.contains("1 Configuration"), "{}", out.text);
    assert!(out.text.contains("2 Running program"));
    assert!(out.text.contains("3 Seen by Tadpole"));
    assert!(out.text.contains("State: Set up. Relaunch needed."));
    assert!(out.text.contains("Nothing was changed."));
    let l = &out.json["launchers"][0];
    assert_eq!(l["state"], "relaunch_needed");
    assert_eq!(l["relaunch_required"], true);
    let tiers = l["tiers"].as_array().unwrap();
    assert_eq!(tiers.len(), 3);
    assert_eq!(tiers[0]["result"], "ok");
    assert_eq!(tiers[1]["result"], "look");
    assert_eq!(tiers[2]["result"], "unknown");
    assert_eq!(tiers[1]["tier"], 2);
}

#[test]
fn verify_exits_clean_when_nothing_needs_a_look() {
    let f = claude_desktop().login_with_shim();
    let out = verify_with(&f, seen(&[]), "claude_desktop").unwrap();
    assert_eq!(out.code, exit::OK);
}

#[test]
fn verify_of_an_unknown_name_is_a_usage_error_naming_the_choices() {
    let err = verify_with(&Fake::new(), None, "nope").unwrap_err();
    let CliError::Usage(m) = err else {
        panic!("expected usage")
    };
    assert!(m.contains("claude_desktop") && m.contains("all"), "{m}");
}

#[test]
fn verify_all_lists_only_installed_programs() {
    let out = verify_with(&mac(), seen(&[]), "all").unwrap();
    let ids: Vec<&str> = out.json["launchers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&"claude_desktop") && !ids.contains(&"cursor"));
}

#[test]
fn verify_of_a_program_that_is_not_installed_says_so_and_looks_at_nothing() {
    let out = verify_with(&Fake::new(), seen(&[]), "cursor").unwrap();
    assert!(out.text.contains("State: Not installed."), "{}", out.text);
    assert_eq!(out.code, exit::OK);
}

// --- the host's parsers -----------------------------------------------------------------------

#[test]
fn the_process_list_keeps_a_path_with_spaces_whole() {
    let got = parse_ps_list(
        "    1 /sbin/launchd\n  644 /Applications/Agent Orchestrator.app/Contents/MacOS/Agent Orchestrator\nbad line\n",
    );
    assert_eq!(got.len(), 2);
    assert_eq!(got[1].pid, 644);
    assert_eq!(
        got[1].exe,
        "/Applications/Agent Orchestrator.app/Contents/MacOS/Agent Orchestrator"
    );
}

#[test]
fn a_process_path_ends_at_the_next_variable_and_keeps_spaces_in_an_entry() {
    let text = "PID TTY TIME COMMAND\n10 ?? 0:01 /bin/x -a FOO=1 HOME=/Users/t PATH=/Users/t/.tadpole/shimbin:/Applications/Visual Studio Code.app/Contents/bin:/usr/bin SECRET_TOKEN=abc LANG=C";
    let got = path_from_ps_env(text).unwrap();
    assert_eq!(
        got,
        [
            "/Users/t/.tadpole/shimbin",
            "/Applications/Visual Studio Code.app/Contents/bin",
            "/usr/bin"
        ]
    );
    assert!(path_from_ps_env("10 ?? 0:01 /bin/x HOME=/Users/t").is_none());
}

#[test]
fn a_shell_answer_is_read_between_marks_whatever_else_it_printed() {
    let got =
        path_from_marked("Last login: x\nwelcome!\nTADPOLEPATH</a/b:/c d:/e>\nbye\n").unwrap();
    assert_eq!(got, ["/a/b", "/c d", "/e"]);
    assert!(path_from_marked("no marks").is_none());
}

#[test]
fn only_the_first_matching_status_launchers_count_as_seen() {
    let status = json!({"launchers": [
        {"launcher": "orchestrator", "coverage": {"state": "managed", "reason": null}},
        {"launcher": "claude_cli", "coverage": {"state": "missed", "reason": null}},
    ]});
    let set = seen_from_status(&status).unwrap();
    assert!(set.contains("orchestrator") && !set.contains("claude_cli"));
    assert!(seen_from_status(&Value::Null).is_none());
}

#[test]
fn home_short_shows_the_home_folder_as_a_tilde() {
    assert_eq!(
        home_short(Path::new(SHIM), Path::new(HOME)),
        "~/.tadpole/shimbin"
    );
    assert_eq!(
        home_short(Path::new("/usr/bin"), Path::new(HOME)),
        "/usr/bin"
    );
}

// --- hiding programs that are not installed (owner answer L5) ---------------------------------

fn status_with(launchers: Value) -> Value {
    json!({"counts": {}, "launchers": launchers})
}

fn l(name: &str, state: &str) -> Value {
    json!({"launcher": name, "coverage": {"state": state, "reason": null}})
}

#[test]
fn status_text_hides_a_catalog_program_that_is_not_installed_and_not_seen() {
    let status = status_with(json!([
        l("orchestrator", "managed"),
        l("claude_cli", "missed"),
        l("codex_desktop", "missed"),
        l("plain_terminal", "missed"),
    ]));
    // Only the Claude command exists on this fake Mac.
    let f = Fake::new().file("/Users/t/.local/bin/claude");
    let got = hide_not_installed(&status, &f);
    let names: Vec<&str> = got["launchers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["launcher"].as_str().unwrap())
        .collect();
    // `orchestrator` is not installed but Tadpole saw it, so it stays; `codex_desktop` goes.
    assert_eq!(names, ["orchestrator", "claude_cli", "plain_terminal"]);
}

#[test]
fn status_text_keeps_a_launcher_the_catalog_does_not_know() {
    let status = status_with(json!([l("some-new-one", "missed")]));
    let got = hide_not_installed(&status, &Fake::new());
    assert_eq!(got["launchers"].as_array().unwrap().len(), 1);
}

#[test]
fn hiding_changes_only_the_launchers_and_a_status_without_them_is_unchanged() {
    let status = json!({"counts": {"worktrees": 3}, "launchers": [l("cursor", "missed")]});
    let got = hide_not_installed(&status, &Fake::new());
    assert_eq!(got["counts"], status["counts"]);
    assert!(got["launchers"].as_array().unwrap().is_empty());
    let none = json!({"counts": {}});
    assert_eq!(hide_not_installed(&none, &Fake::new()), none);
}

// --- plists are read lazily and once -----------------------------------------------------------

#[test]
fn no_plist_is_read_until_something_needs_one_and_none_twice() {
    let f = mac();
    let apps = f.apps.len();
    let mut scan = Scan::installed_only(&f);
    assert_eq!(f.plist_reads.get(), 0, "building the scan reads no plist");
    for e in CATALOG {
        scan.row(e, None, false);
    }
    assert!(
        f.plist_reads.get() <= apps,
        "{} reads for {apps} apps",
        f.plist_reads.get()
    );
}

#[test]
fn an_app_found_by_its_folder_name_needs_no_plist() {
    let f = Fake::new().app(
        "/Applications/Cursor.app",
        Some("com.todesktop.230313mzl4w4u92"),
    );
    let scan = Scan::installed_only(&f);
    assert!(scan.detect(catalog::find("cursor").unwrap()).installed());
    assert_eq!(f.plist_reads.get(), 0);
}

#[test]
fn a_catalog_row_with_no_bundle_id_reads_no_plist() {
    let f = mac();
    let scan = Scan::installed_only(&f);
    scan.detect(catalog::find("claude_cli").unwrap());
    scan.detect(catalog::find("plain_terminal").unwrap());
    assert_eq!(f.plist_reads.get(), 0);
}
