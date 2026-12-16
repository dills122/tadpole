//! `launchers setup` and `launchers undo` against a fake Mac and a **temporary home folder**:
//! every shell file and record written here is under a `tempfile` folder (tenet 15). Plain
//! files are the reference: the shell file after an undo is compared byte for byte with the
//! file before the setup.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use serde_json::Value;

use super::host::PathRead;
use super::tests::Fake;
use super::wire::{self, Wire, WireOptions};
use crate::commands::Output;
use crate::error::{exit, CliError};
use crate::setup::manifest::{FileEntry, Manifest, PathLine};
use crate::setup::path_line::Shell;

const ZSH_LINE: &str =
    "export PATH=\"$HOME/.tadpole/shimbin:$HOME/.tadpole/bin:$PATH\" # added by Tadpole";

/// A home where `tadpole setup` ran: the shim placed and recorded, no PATH line.
fn set_up_home() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let shim = home.path().join(".tadpole/shimbin/git");
    fs::create_dir_all(shim.parent().unwrap()).unwrap();
    fs::write(&shim, b"#!/bin/sh\nexec /usr/bin/git \"$@\"\n").unwrap();
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
    let mut m = Manifest::new(
        "0.0.0-test",
        UNIX_EPOCH + Duration::from_secs(1_800_000_000),
    );
    m.files.push(FileEntry {
        path: shim.display().to_string(),
        sha256: crate::setup::sha256::hex(&fs::read(&shim).unwrap()),
    });
    m.save(&home.path().join(".tadpole/install.json")).unwrap();
    home
}

fn record(home: &Path) -> Manifest {
    Manifest::load(&home.join(".tadpole/install.json"))
        .unwrap()
        .unwrap()
}

fn install_bytes(home: &Path) -> Vec<u8> {
    fs::read(home.join(".tadpole/install.json")).unwrap()
}

fn claude_desktop(home: &Path) -> Fake {
    Fake::new().at_home(home).app(
        "/Applications/Claude.app",
        Some("com.anthropic.claudefordesktop"),
    )
}

fn orchestrator(fake: Fake) -> Fake {
    fake.app(
        "/Applications/Agent Orchestrator.app",
        Some("dev.agent-orchestrator.desktop"),
    )
}

fn wire(fake: &Fake) -> Wire<'_> {
    Wire {
        host: fake,
        shell: Some("zsh".into()),
        now: UNIX_EPOCH + Duration::from_secs(1_800_000_000),
        seen: None,
    }
}

fn app_yes() -> WireOptions {
    WireOptions {
        yes: true,
        add_path_line: true,
        ..WireOptions::default()
    }
}

fn dry() -> WireOptions {
    WireOptions {
        dry_run: true,
        ..WireOptions::default()
    }
}

fn no_question(q: &str) -> Result<bool, CliError> {
    panic!("asked: {q}")
}

fn setup(fake: &Fake, name: &str, opts: WireOptions) -> Output {
    wire::setup(&wire(fake), name, opts, false, &mut no_question).unwrap()
}

fn undo(fake: &Fake, name: &str, opts: WireOptions) -> Output {
    wire::undo(&wire(fake), name, opts, false, &mut no_question).unwrap()
}

fn statuses(out: &Output) -> Vec<(String, String)> {
    out.json["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["id"].as_str().unwrap().to_owned(),
                s["status"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect()
}

// ---- setup ---------------------------------------------------------------------------------

#[test]
fn the_dry_run_names_the_file_and_the_exact_line_and_changes_nothing() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let before = install_bytes(home.path());
    let out = setup(&fake, "claude_desktop", dry());
    assert_eq!(out.code, exit::OK);
    assert_eq!(out.json["outcome"], "would_change");
    assert_eq!(out.json["changed"], false);
    assert_eq!(
        statuses(&out),
        pairs(&[("path-line", "would_do"), ("record", "would_do")])
    );
    assert_eq!(out.json["line"]["file"], "~/.zprofile");
    assert_eq!(out.json["line"]["text"], ZSH_LINE);
    assert!(out.text.contains(ZSH_LINE), "{}", out.text);
    assert!(out.text.contains("What does not change: Claude (desktop)"));
    assert!(out.text.ends_with("Nothing was changed."), "{}", out.text);
    assert!(!home.path().join(".zprofile").exists());
    assert_eq!(install_bytes(home.path()), before);
}

#[test]
fn set_up_from_the_app_adds_the_line_and_records_who_relies_on_it() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let out = setup(&fake, "claude_desktop", app_yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(out.json["outcome"], "done");
    assert_eq!(
        statuses(&out),
        pairs(&[("path-line", "done"), ("record", "done")])
    );
    let zprofile = home.path().join(".zprofile");
    assert_eq!(
        fs::read_to_string(&zprofile).unwrap(),
        format!("{ZSH_LINE}\n")
    );
    let m = record(home.path());
    let pl = m.path_line.unwrap();
    assert_eq!(pl.line, ZSH_LINE);
    assert!(pl.created, "the file was made for the line");
    assert!(pl.by_launchers);
    let rec = &m.launchers["claude_desktop"];
    assert_eq!(rec.mechanism, "path_line");
    assert_eq!(Path::new(&rec.file), zprofile);
    assert_eq!(rec.line, ZSH_LINE);
    assert_eq!(rec.set_up_at, "2027-01-15T08:00:00Z");
    assert!(!rec.relaunch_required, "Claude was not running");
}

#[test]
fn the_record_is_written_durably_and_keeps_its_mode() {
    let home = set_up_home();
    let path = home.path().join(".tadpole/install.json");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let fake = claude_desktop(home.path());
    crate::durable::take_events();
    setup(&fake, "claude_desktop", app_yes());
    let events = crate::durable::take_events();
    let rename = events
        .iter()
        .position(|e| e.starts_with("rename ") && e.ends_with("install.json"))
        .expect("the record is renamed into place");
    assert!(events[rename - 1].starts_with("sync "), "{events:?}");
    assert!(events[rename + 1].starts_with("sync dir "), "{events:?}");
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o7777,
        0o600
    );
}

#[test]
fn yes_alone_never_adds_the_line() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let before = install_bytes(home.path());
    let out = setup(
        &fake,
        "claude_desktop",
        WireOptions {
            yes: true,
            ..WireOptions::default()
        },
    );
    assert_eq!(out.code, exit::OK);
    assert_eq!(out.json["outcome"], "skipped");
    assert_eq!(
        statuses(&out),
        pairs(&[("path-line", "skipped"), ("record", "skipped")])
    );
    assert!(out.text.contains("--add-path-line"), "{}", out.text);
    assert!(!home.path().join(".zprofile").exists());
    assert_eq!(install_bytes(home.path()), before);
}

#[test]
fn a_shell_file_that_is_a_link_is_not_edited_without_a_terminal() {
    let home = set_up_home();
    let real = home.path().join("dotfiles/zprofile");
    fs::create_dir_all(real.parent().unwrap()).unwrap();
    fs::write(&real, "# mine\n").unwrap();
    std::os::unix::fs::symlink(&real, home.path().join(".zprofile")).unwrap();
    let fake = claude_desktop(home.path());
    let out = setup(&fake, "claude_desktop", app_yes());
    assert_eq!(out.json["outcome"], "skipped");
    assert!(out.text.contains("is a link"), "{}", out.text);
    assert_eq!(fs::read_to_string(&real).unwrap(), "# mine\n");
}

#[test]
fn a_line_already_there_is_only_recorded_and_the_file_is_not_touched() {
    let home = set_up_home();
    let zprofile = home.path().join(".zprofile");
    let body = format!("# mine\n{ZSH_LINE}\nalias g=git\n");
    fs::write(&zprofile, &body).unwrap();
    let fake = claude_desktop(home.path());
    // S128: accepting defaults alone cannot add a launcher dependency.
    let before = install_bytes(home.path());
    let out = setup(
        &fake,
        "claude_desktop",
        WireOptions {
            yes: true,
            ..WireOptions::default()
        },
    );
    assert_eq!(out.json["outcome"], "skipped");
    assert_eq!(install_bytes(home.path()), before);
    assert_eq!(fs::read_to_string(&zprofile).unwrap(), body);
    let out = setup(&fake, "claude_desktop", app_yes());
    assert_eq!(out.json["outcome"], "done", "{}", out.text);
    assert_eq!(
        statuses(&out),
        pairs(&[("path-line", "already_done"), ("record", "done")])
    );
    assert_eq!(fs::read_to_string(&zprofile).unwrap(), body);
    let m = record(home.path());
    assert!(
        m.path_line.is_none(),
        "a line Tadpole did not add is not claimed"
    );
    assert!(m.launchers.contains_key("claude_desktop"));
}

#[test]
fn a_second_setup_is_nothing_to_do() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    setup(&fake, "claude_desktop", app_yes());
    let before = install_bytes(home.path());
    let out = setup(&fake, "claude_desktop", app_yes());
    assert_eq!(out.json["outcome"], "nothing_to_do");
    assert_eq!(out.json["changed"], false);
    assert_eq!(install_bytes(home.path()), before);
}

#[test]
fn a_fish_user_gets_the_fish_line_in_the_fish_file() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let mut w = wire(&fake);
    w.shell = Some("fish".into());
    let out = wire::setup(&w, "claude_desktop", app_yes(), false, &mut no_question).unwrap();
    assert_eq!(out.json["outcome"], "done");
    let file = home.path().join(".config/fish/config.fish");
    assert_eq!(
        fs::read_to_string(file).unwrap(),
        format!("{}\n", Shell::Fish.line())
    );
}

#[test]
fn a_running_app_is_told_to_relaunch_and_never_quit() {
    let home = set_up_home();
    let fake = claude_desktop(home.path()).proc(
        40,
        "/Applications/Claude.app/Contents/MacOS/Claude",
        PathRead::Entries(vec!["/usr/bin".into()]),
    );
    let out = setup(&fake, "claude_desktop", app_yes());
    assert!(
        out.text
            .contains("Claude (desktop) is running. Quit it and open it again"),
        "{}",
        out.text
    );
    assert!(out.text.contains("Tadpole will not quit it for you"));
    assert!(record(home.path()).launchers["claude_desktop"].relaunch_required);
}

#[test]
fn the_orchestrator_relaunch_carries_the_warning_l6() {
    let home = set_up_home();
    let fake = orchestrator(Fake::new().at_home(home.path()));
    let out = setup(&fake, "orchestrator", dry());
    assert!(
        out.text
            .contains("Warning: quitting Orchestrator may interrupt the agents it is running"),
        "{}",
        out.text
    );
}

#[test]
fn a_terminal_program_is_told_to_open_a_new_window() {
    let home = set_up_home();
    let fake = Fake::new()
        .at_home(home.path())
        .file("/Users/t/.local/bin/claude");
    let out = setup(&fake, "claude_cli", dry());
    assert!(
        out.text.contains("open a new terminal window"),
        "{}",
        out.text
    );
}

#[test]
fn after_setup_the_state_is_read_back_like_verify() {
    let home = set_up_home();
    let fake = claude_desktop(home.path()).login_reaches_shim();
    // The login PATH already reaches the shim (the fake does not run a shell), so the state
    // read back is the one verify would give.
    fs::write(home.path().join(".zprofile"), format!("{ZSH_LINE}\n")).unwrap();
    let out = setup(&fake, "claude_desktop", app_yes());
    assert_eq!(out.json["state_after"], "waiting_for_first_worktree");
    assert!(
        out.text
            .contains("Now: Set up. Waiting for a first worktree."),
        "{}",
        out.text
    );
}

#[test]
fn in_a_terminal_one_question_is_asked_and_no_changes_nothing() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let before = install_bytes(home.path());
    let mut asked = Vec::new();
    let out = wire::setup(
        &wire(&fake),
        "claude_desktop",
        WireOptions::default(),
        true,
        &mut |q| {
            asked.push(q.to_owned());
            Ok(false)
        },
    )
    .unwrap();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].contains(ZSH_LINE), "{}", asked[0]);
    assert!(asked[0].ends_with("[y/N] "));
    assert_eq!(out.json["outcome"], "declined");
    assert!(!home.path().join(".zprofile").exists());
    assert_eq!(install_bytes(home.path()), before);
}

#[test]
fn a_yes_in_the_terminal_adds_the_line() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let out = wire::setup(
        &wire(&fake),
        "claude_desktop",
        WireOptions::default(),
        true,
        &mut |_| Ok(true),
    )
    .unwrap();
    assert_eq!(out.json["outcome"], "done");
    assert!(home.path().join(".zprofile").exists());
}

#[test]
fn without_a_terminal_and_without_yes_nothing_runs() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let before = install_bytes(home.path());
    let got = wire::setup(
        &wire(&fake),
        "claude_desktop",
        WireOptions {
            add_path_line: true,
            ..WireOptions::default()
        },
        false,
        &mut no_question,
    );
    assert!(matches!(got, Err(CliError::Usage(ref m)) if m.contains("Nothing was changed")));
    assert!(!home.path().join(".zprofile").exists());
    assert_eq!(install_bytes(home.path()), before);
}

// ---- setup refusals ------------------------------------------------------------------------

fn assert_refused(out: &Output, home: &Path, words: &str) {
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert_eq!(out.json["outcome"], "refused");
    assert!(
        out.json["reason"].as_str().unwrap().contains(words),
        "{}",
        out.json["reason"]
    );
    assert!(out.text.ends_with("Nothing was changed."));
    assert!(!home.join(".zprofile").exists());
}

#[test]
fn an_unknown_name_is_a_usage_error() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let got = wire::setup(&wire(&fake), "nope", app_yes(), false, &mut no_question);
    assert!(matches!(got, Err(CliError::Usage(_))));
    let got = wire::setup(&wire(&fake), "all", app_yes(), false, &mut no_question);
    assert!(
        matches!(got, Err(CliError::Usage(_))),
        "setup is one program at a time"
    );
}

#[test]
fn a_program_that_is_not_supported_yet_is_refused() {
    let home = set_up_home();
    let fake = Fake::new()
        .at_home(home.path())
        .app("/Applications/WebStorm.app", Some("com.jetbrains.WebStorm"));
    let out = setup(&fake, "jetbrains", app_yes());
    assert_refused(&out, home.path(), "does not support it yet");
    // Not installed comes first: it is never called "found".
    let fake = Fake::new().at_home(home.path());
    let out = setup(&fake, "jetbrains", app_yes());
    assert_refused(&out, home.path(), "was not found on this Mac");
}

#[test]
fn a_program_that_is_not_installed_is_refused() {
    let home = set_up_home();
    let fake = Fake::new().at_home(home.path());
    let out = setup(&fake, "claude_desktop", app_yes());
    assert_refused(&out, home.path(), "was not found on this Mac");
}

#[test]
fn codex_inside_the_chatgpt_app_cannot_be_reached_by_a_path_line() {
    let home = set_up_home();
    let fake = Fake::new()
        .at_home(home.path())
        .app("/Applications/ChatGPT.app", Some("com.openai.codex"))
        .file("/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex");
    let out = setup(&fake, "codex_cli", app_yes());
    assert_refused(&out, home.path(), "a PATH line cannot reach it");
    assert!(out.json["fix"].as_str().unwrap().contains("codex_desktop"));
}

#[test]
fn without_tadpole_setup_there_is_nothing_to_point_the_line_at() {
    let home = tempfile::tempdir().unwrap();
    let fake = claude_desktop(home.path());
    let out = setup(&fake, "claude_desktop", app_yes());
    assert_refused(&out, home.path(), "not set up on this account yet");
    assert!(!home.path().join(".tadpole").exists());
}

#[test]
fn an_unreadable_record_is_refused_not_overwritten() {
    let home = set_up_home();
    let path = home.path().join(".tadpole/install.json");
    fs::write(&path, "{not json").unwrap();
    let fake = claude_desktop(home.path());
    let out = setup(&fake, "claude_desktop", app_yes());
    assert_refused(&out, home.path(), "cannot be used");
    assert_eq!(fs::read_to_string(&path).unwrap(), "{not json");
}

#[test]
fn a_shim_that_is_not_the_one_setup_placed_blocks_the_line_515() {
    let home = set_up_home();
    fs::write(home.path().join(".tadpole/shimbin/git"), b"").unwrap();
    let before = install_bytes(home.path());
    let fake = claude_desktop(home.path());
    let out = setup(&fake, "claude_desktop", app_yes());
    assert_refused(
        &out,
        home.path(),
        "missing, empty or not the one setup placed",
    );
    assert_eq!(install_bytes(home.path()), before);
}

#[test]
fn an_unknown_shell_is_refused_with_the_flag_to_use() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let mut w = wire(&fake);
    w.shell = Some("tcsh".into());
    let out = wire::setup(&w, "claude_desktop", app_yes(), false, &mut no_question).unwrap();
    assert_refused(&out, home.path(), "tcsh");
    assert!(out.json["fix"].as_str().unwrap().contains("--shell"));
}

// ---- undo ----------------------------------------------------------------------------------

#[test]
fn undo_removes_exactly_what_setup_added_and_the_file_it_made() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let before = record(home.path());
    setup(&fake, "claude_desktop", app_yes());
    let out = undo(&fake, "claude_desktop", app_yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(out.json["outcome"], "done");
    assert_eq!(
        statuses(&out),
        pairs(&[("record", "done"), ("path-line", "done")])
    );
    assert!(
        !home.path().join(".zprofile").exists(),
        "setup made it for the line"
    );
    assert_eq!(record(home.path()), before);
}

#[test]
fn published_line_sync_failure_keeps_the_launcher_record_and_reports_change() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    crate::setup::shell_inventory::write::FAIL_DIR_SYNC.with(|fail| fail.set(true));
    let out = setup(&fake, "claude_desktop", app_yes());
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert!(record(home.path()).launchers.contains_key("claude_desktop"));
    assert!(fs::read_to_string(home.path().join(".zprofile"))
        .unwrap()
        .contains(ZSH_LINE));
    assert_eq!(out.json["changed"], true, "{}", out.text);
    assert!(!out.text.contains("could not be put back"));
    let undo = undo(&fake, "claude_desktop", app_yes());
    assert_eq!(undo.code, exit::OK, "{}", undo.text);
    assert!(!home.path().join(".zprofile").exists());
}

#[test]
fn undo_puts_a_users_file_back_byte_for_byte_and_keeps_its_mode() {
    let home = set_up_home();
    let zprofile = home.path().join(".zprofile");
    let body = b"# mine\nexport A=1"; // no final newline: setup adds one before its line
    fs::write(&zprofile, body).unwrap();
    fs::set_permissions(&zprofile, fs::Permissions::from_mode(0o600)).unwrap();
    let fake = claude_desktop(home.path());
    setup(&fake, "claude_desktop", app_yes());
    assert_eq!(
        fs::read_to_string(&zprofile).unwrap(),
        format!("# mine\nexport A=1\n{ZSH_LINE}\n")
    );
    undo(&fake, "claude_desktop", app_yes());
    assert_eq!(fs::read(&zprofile).unwrap(), body);
    assert_eq!(
        fs::metadata(&zprofile).unwrap().permissions().mode() & 0o7777,
        0o600
    );
}

#[test]
fn the_line_stays_while_another_program_relies_on_it() {
    let home = set_up_home();
    let fake = orchestrator(claude_desktop(home.path()));
    setup(&fake, "claude_desktop", app_yes());
    setup(&fake, "orchestrator", app_yes());
    let out = undo(&fake, "claude_desktop", app_yes());
    assert_eq!(
        statuses(&out),
        pairs(&[("record", "done"), ("path-line", "stays")])
    );
    assert!(
        out.text
            .contains("it stays because 1 other program still uses it: Orchestrator"),
        "{}",
        out.text
    );
    assert!(home.path().join(".zprofile").exists());
    let m = record(home.path());
    assert!(!m.launchers.contains_key("claude_desktop"));
    assert!(m.launchers.contains_key("orchestrator"));
    // The last one out takes the line with it.
    let out = undo(&fake, "orchestrator", app_yes());
    assert_eq!(
        statuses(&out),
        pairs(&[("record", "done"), ("path-line", "done")])
    );
    assert!(!home.path().join(".zprofile").exists());
    assert!(record(home.path()).path_line.is_none());
}

#[test]
fn undo_all_takes_every_record_and_the_line() {
    let home = set_up_home();
    let fake = orchestrator(claude_desktop(home.path()));
    setup(&fake, "claude_desktop", app_yes());
    setup(&fake, "orchestrator", app_yes());
    let out = undo(&fake, "all", app_yes());
    assert_eq!(out.json["launchers"].as_array().unwrap().len(), 2);
    let m = record(home.path());
    assert!(m.launchers.is_empty());
    assert!(m.path_line.is_none());
    assert!(!home.path().join(".zprofile").exists());
}

#[test]
fn a_line_tadpole_setup_added_is_left_for_uninstall() {
    let home = set_up_home();
    let zprofile = home.path().join(".zprofile");
    fs::write(&zprofile, format!("{ZSH_LINE}\n")).unwrap();
    let mut m = record(home.path());
    m.path_line = Some(PathLine {
        file: zprofile.display().to_string(),
        line: ZSH_LINE.into(),
        created: true,
        by_launchers: false,
        added_newline: None,
    });
    m.save(&home.path().join(".tadpole/install.json")).unwrap();
    let fake = claude_desktop(home.path());
    setup(&fake, "claude_desktop", app_yes());
    let out = undo(&fake, "claude_desktop", app_yes());
    assert!(
        out.text.contains("Tadpole's own setup added it"),
        "{}",
        out.text
    );
    assert_eq!(
        fs::read_to_string(&zprofile).unwrap(),
        format!("{ZSH_LINE}\n")
    );
    let after = record(home.path());
    assert!(after.launchers.is_empty());
    assert_eq!(
        after.path_line, m.path_line,
        "uninstall still knows the line"
    );
}

#[test]
fn a_line_the_user_changed_is_left_alone() {
    let home = set_up_home();
    let zprofile = home.path().join(".zprofile");
    let fake = claude_desktop(home.path());
    setup(&fake, "claude_desktop", app_yes());
    let edited = "export PATH=\"$HOME/.tadpole/shimbin:$PATH\" # added by Tadpole, edited\n";
    fs::write(&zprofile, edited).unwrap();
    let out = undo(&fake, "claude_desktop", app_yes());
    assert_eq!(out.json["outcome"], "done", "{}", out.text);
    // Said as what is really there (final review F3): the recorded line is not in the file.
    assert!(
        out.text
            .contains("was not in ~/.zprofile exactly as added: nothing there was changed"),
        "{}",
        out.text
    );
    assert_eq!(fs::read_to_string(&zprofile).unwrap(), edited);
    assert!(record(home.path()).launchers.is_empty());
}

#[test]
fn undo_dry_run_changes_nothing() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    setup(&fake, "claude_desktop", app_yes());
    let before = install_bytes(home.path());
    let out = undo(&fake, "claude_desktop", dry());
    assert_eq!(out.json["outcome"], "would_change");
    assert_eq!(
        statuses(&out),
        pairs(&[("record", "would_do"), ("path-line", "would_do")])
    );
    assert!(out.text.ends_with("Nothing was changed."));
    assert_eq!(install_bytes(home.path()), before);
    assert!(home.path().join(".zprofile").exists());
}

#[test]
fn undo_of_a_program_that_was_not_set_up_is_nothing_to_do() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let before = install_bytes(home.path());
    let out = undo(&fake, "claude_desktop", app_yes());
    assert_eq!(out.code, exit::OK);
    assert_eq!(out.json["outcome"], "nothing_to_do");
    assert_eq!(install_bytes(home.path()), before);
    let none = tempfile::tempdir().unwrap();
    let fake = claude_desktop(none.path());
    assert_eq!(
        undo(&fake, "all", app_yes()).json["outcome"],
        "nothing_to_do"
    );
}

#[test]
fn undo_asks_in_a_terminal_and_no_keeps_everything() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    setup(&fake, "claude_desktop", app_yes());
    let before = install_bytes(home.path());
    let mut asked = 0;
    let out = wire::undo(
        &wire(&fake),
        "claude_desktop",
        WireOptions::default(),
        true,
        &mut |_| {
            asked += 1;
            Ok(false)
        },
    )
    .unwrap();
    assert_eq!(asked, 1);
    assert_eq!(out.json["outcome"], "declined");
    assert_eq!(install_bytes(home.path()), before);
    let got = wire::undo(
        &wire(&fake),
        "claude_desktop",
        WireOptions::default(),
        false,
        &mut no_question,
    );
    assert!(matches!(got, Err(CliError::Usage(_))));
}

#[test]
fn the_json_carries_the_plain_words_the_app_shows() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let out = setup(&fake, "claude_desktop", dry());
    for key in [
        "schema",
        "action",
        "launchers",
        "dry_run",
        "outcome",
        "changed",
        "steps",
        "notes",
        "line",
        "tail",
    ] {
        assert!(out.json.get(key).is_some(), "{key}");
    }
    assert_eq!(out.json["action"], "setup");
    let notes: Vec<&str> = out.json["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(notes.iter().any(|n| n.starts_with("What it needs:")));
    assert!(notes.iter().any(|n| n.starts_with("Relaunch:")));
    assert!(notes.iter().any(|n| n.starts_with("Undo any time:")));
}

#[test]
fn nothing_outside_the_temporary_home_is_named() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let out = setup(&fake, "claude_desktop", app_yes());
    let text = out.json.to_string();
    // Paths are shown under `~`.
    assert!(!text.contains(&home.path().display().to_string()), "{text}");
}

#[test]
fn list_and_verify_show_what_setup_recorded_and_lose_it_after_undo() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let row = |out: &Output| {
        out.json["launchers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["id"] == "claude_desktop")
            .cloned()
            .unwrap()
    };
    let out = super::list_with(&fake, None, false).unwrap();
    assert!(row(&out)["wired"].is_null());
    setup(&fake, "claude_desktop", app_yes());
    let out = super::list_with(&fake, None, false).unwrap();
    let wired = &row(&out)["wired"];
    assert_eq!(wired["mechanism"], "path_line");
    assert_eq!(wired["file"], "~/.zprofile");
    assert!(out
        .text
        .contains("Set up with `tadpole launchers setup`: Claude (desktop)"));
    let out = super::verify_with(&fake, None, "claude_desktop").unwrap();
    assert_eq!(row(&out)["wired"]["mechanism"], "path_line");
    undo(&fake, "claude_desktop", app_yes());
    let out = super::list_with(&fake, None, false).unwrap();
    assert!(row(&out)["wired"].is_null());
}

// ---- review findings (PR #577): shell choice, interrupted setup, concurrent change ----------

#[test]
fn a_line_recorded_for_another_shell_is_refused_not_silently_reused() {
    let home = set_up_home();
    let fake = orchestrator(claude_desktop(home.path()));
    setup(&fake, "orchestrator", app_yes()); // zsh: ~/.zprofile
    let before = install_bytes(home.path());
    let mut w = wire(&fake);
    w.shell = Some("fish".into());
    let out = wire::setup(&w, "claude_desktop", app_yes(), false, &mut no_question).unwrap();
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert!(
        out.json["reason"].as_str().unwrap().contains("~/.zprofile"),
        "{}",
        out.json["reason"]
    );
    let fix = out.json["fix"].as_str().unwrap();
    assert!(
        fix.contains("tadpole setup --shell-plan --shell fish"),
        "{fix}"
    );
    assert!(
        !fix.contains("undo all") && !fix.contains("uninstall"),
        "{fix}"
    );
    assert!(!home.path().join(".config/fish/config.fish").exists());
    assert_eq!(install_bytes(home.path()), before);
}

#[test]
fn a_fish_recorded_line_asked_for_zsh_advises_the_shell_plan_not_undo_or_uninstall() {
    let home = set_up_home();
    let fake = orchestrator(claude_desktop(home.path()));
    let mut fish = wire(&fake);
    fish.shell = Some("fish".into());
    let placed = wire::setup(&fish, "orchestrator", app_yes(), false, &mut no_question).unwrap();
    assert_eq!(placed.json["outcome"], "done", "{}", placed.text);
    let before = install_bytes(home.path());
    let out = setup(&fake, "claude_desktop", app_yes());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    let fix = out.json["fix"].as_str().unwrap();
    assert!(
        fix.contains("tadpole setup --shell-plan --shell zsh"),
        "{fix}"
    );
    assert!(!fix.contains("undo all"), "{fix}");
    assert!(!fix.contains("uninstall"), "{fix}");
    assert!(!home.path().join(".zprofile").exists());
    assert_eq!(install_bytes(home.path()), before);
}

#[test]
fn without_a_known_shell_the_recorded_line_is_reused() {
    let home = set_up_home();
    let fake = orchestrator(claude_desktop(home.path()));
    setup(&fake, "orchestrator", app_yes());
    let mut w = wire(&fake);
    w.shell = None;
    let out = wire::setup(&w, "claude_desktop", app_yes(), false, &mut no_question).unwrap();
    assert_eq!(out.json["outcome"], "done", "{}", out.text);
    assert_eq!(
        statuses(&out),
        pairs(&[("path-line", "already_done"), ("record", "done")])
    );
}

#[test]
fn a_directory_in_place_of_the_profile_stops_before_recording() {
    let home = set_up_home();
    // A folder where the shell file should be must fail during preflight.
    fs::create_dir(home.path().join(".zprofile")).unwrap();
    let fake = claude_desktop(home.path());
    let before = install_bytes(home.path());
    crate::durable::take_events();
    let out = setup(&fake, "claude_desktop", app_yes());
    let renames: Vec<String> = crate::durable::take_events()
        .into_iter()
        .filter(|e| e.starts_with("rename ") && e.ends_with("install.json"))
        .collect();
    assert_eq!(out.json["outcome"], "stopped", "{}", out.text);
    assert_eq!(out.code, exit::FAILURE);
    assert!(
        renames.is_empty(),
        "preflight changed the record: {renames:?}"
    );
    assert_eq!(install_bytes(home.path()), before);
}

#[test]
fn a_setup_cut_off_after_its_record_is_settled_by_undo_or_finished_by_a_retry() {
    // What an interruption between the record and the line leaves behind.
    let interrupted = || {
        let home = set_up_home();
        let zprofile = home.path().join(".zprofile");
        let mut m = record(home.path());
        m.path_line = Some(PathLine {
            file: zprofile.display().to_string(),
            line: ZSH_LINE.into(),
            created: true,
            by_launchers: true,
            added_newline: None,
        });
        m.launchers.insert(
            "claude_desktop".into(),
            crate::setup::manifest::LauncherRecord {
                mechanism: "path_line".into(),
                file: zprofile.display().to_string(),
                line: ZSH_LINE.into(),
                set_up_at: "2027-01-15T08:00:00Z".into(),
                relaunch_required: false,
            },
        );
        m.save(&home.path().join(".tadpole/install.json")).unwrap();
        home
    };
    let home = interrupted();
    let fake = claude_desktop(home.path());
    let out = undo(&fake, "claude_desktop", app_yes());
    assert_eq!(out.json["outcome"], "done", "{}", out.text);
    let m = record(home.path());
    assert!(m.launchers.is_empty() && m.path_line.is_none());
    assert!(!home.path().join(".zprofile").exists());

    let home = interrupted();
    let fake = claude_desktop(home.path());
    let out = setup(&fake, "claude_desktop", app_yes());
    assert_eq!(out.json["outcome"], "done", "{}", out.text);
    assert_eq!(
        fs::read_to_string(home.path().join(".zprofile")).unwrap(),
        format!("{ZSH_LINE}\n")
    );
    assert!(record(home.path()).path_line.unwrap().by_launchers);
}

#[test]
fn an_undo_confirmed_after_another_program_was_set_up_stops_and_keeps_the_line_and_its_record() {
    let home = set_up_home();
    let fake = orchestrator(claude_desktop(home.path()));
    setup(&fake, "claude_desktop", app_yes());
    // The terminal shows "the line goes" and asks; meanwhile Orchestrator is set up elsewhere.
    let out = wire::undo(
        &wire(&fake),
        "claude_desktop",
        WireOptions::default(),
        true,
        &mut |_| {
            let other = setup(&fake, "orchestrator", app_yes());
            assert_eq!(other.json["outcome"], "done");
            Ok(true)
        },
    )
    .unwrap();
    // The preview said the line goes; the plan changed while asking, so nothing is done
    // (independent review F3: the real run does what was shown, or nothing).
    assert_eq!(out.json["outcome"], "stopped", "{}", out.text);
    assert!(record(home.path()).launchers.contains_key("claude_desktop"));
    assert_eq!(
        fs::read_to_string(home.path().join(".zprofile")).unwrap(),
        format!("{ZSH_LINE}\n")
    );
    let m = record(home.path());
    assert!(m.launchers.contains_key("orchestrator"), "not written over");
    assert!(m.path_line.is_some());
}

#[test]
fn a_setup_confirmed_after_another_added_the_line_stops_without_a_second_line() {
    let home = set_up_home();
    let fake = orchestrator(claude_desktop(home.path()));
    let out = wire::setup(
        &wire(&fake),
        "claude_desktop",
        WireOptions::default(),
        true,
        &mut |_| {
            assert_eq!(
                setup(&fake, "orchestrator", app_yes()).json["outcome"],
                "done"
            );
            Ok(true)
        },
    )
    .unwrap();
    // The preview added the line; another program added it meanwhile: stop, nothing changed.
    assert_eq!(out.json["outcome"], "stopped", "{}", out.text);
    assert_eq!(
        fs::read_to_string(home.path().join(".zprofile")).unwrap(),
        format!("{ZSH_LINE}\n"),
        "one line"
    );
    let m = record(home.path());
    assert!(
        m.launchers.contains_key("orchestrator") && !m.launchers.contains_key("claude_desktop")
    );
}

#[test]
fn a_setup_whose_existing_line_vanished_while_asking_adds_nothing() {
    let home = set_up_home();
    let zprofile = home.path().join(".zprofile");
    fs::write(&zprofile, format!("{ZSH_LINE}\n")).unwrap();
    let fake = claude_desktop(home.path());
    let out = wire::setup(
        &wire(&fake),
        "claude_desktop",
        WireOptions::default(),
        true,
        &mut |_| {
            fs::write(&zprofile, "# mine\n").unwrap();
            Ok(true)
        },
    )
    .unwrap();
    assert_eq!(out.json["outcome"], "stopped", "{}", out.text);
    // #581 item 9: the skipped step says the plan changed, not that it was never confirmed.
    let line = out.json["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "path-line")
        .unwrap()
        .clone();
    assert_eq!(line["status"], "skipped");
    assert!(
        line["detail"]
            .as_str()
            .unwrap()
            .contains("changed while you were asked"),
        "{line}"
    );
    assert_eq!(fs::read_to_string(&zprofile).unwrap(), "# mine\n");
    assert!(record(home.path()).launchers.is_empty());
}

// ---- independent review of #577 (F1-F3, P3) ------------------------------------------------

#[test]
fn remove_line_takes_the_line_out_of_crlf_unterminated_and_mixed_files_582() {
    use crate::setup::path_line::{remove_line, Removal};
    let dir = tempfile::tempdir().unwrap();
    let cases: [(&[u8], &[u8]); 5] = [
        (b"a\r\nLINE\r\nb\r\n", b"a\r\nb\r\n"),
        (b"a\nLINE", b"a\n"),
        (b"a\r\nLINE\nb\r\n", b"a\r\nb\r\n"),
        (b"a\nLINE\r", b"a\n"),
        (b"LINE\r\n", b""),
    ];
    for (n, (before, after)) in cases.iter().enumerate() {
        let f = dir.path().join(format!("rc{n}"));
        fs::write(&f, before).unwrap();
        assert_eq!(
            remove_line(&f, "LINE", false, None),
            Ok(Removal::Removed),
            "case {n}"
        );
        assert_eq!(fs::read(&f).unwrap(), *after, "case {n}");
    }
}

#[test]
fn undo_on_a_crlf_shell_file_really_removes_the_line_before_dropping_the_record() {
    let home = set_up_home();
    let zprofile = home.path().join(".zprofile");
    fs::write(&zprofile, b"# mine\r\n").unwrap();
    let fake = claude_desktop(home.path());
    setup(&fake, "claude_desktop", app_yes());
    // An editor turns the file into CRLF afterwards.
    let crlf = fs::read_to_string(&zprofile)
        .unwrap()
        .replace("\r\n", "\n")
        .replace('\n', "\r\n");
    fs::write(&zprofile, &crlf).unwrap();
    let out = undo(&fake, "claude_desktop", app_yes());
    assert_eq!(out.json["outcome"], "done", "{}", out.text);
    assert_eq!(fs::read(&zprofile).unwrap(), b"# mine\r\n");
    let m = record(home.path());
    assert!(m.launchers.is_empty() && m.path_line.is_none());
}

/// A program set up on a line Tadpole did not add (here a fish line that was already there),
/// next to the zsh line `launchers setup` added for another program.
fn two_lines(home: &Path) {
    let fish = home.join(".config/fish/config.fish");
    fs::create_dir_all(fish.parent().unwrap()).unwrap();
    fs::write(&fish, format!("{}\n", Shell::Fish.line())).unwrap();
    let mut m = record(home);
    m.launchers.insert(
        "orchestrator".into(),
        crate::setup::manifest::LauncherRecord {
            mechanism: "path_line".into(),
            file: fish.display().to_string(),
            line: Shell::Fish.line().into(),
            set_up_at: "2027-01-15T08:00:00Z".into(),
            relaunch_required: false,
        },
    );
    m.save(&home.join(".tadpole/install.json")).unwrap();
}

#[test]
fn the_undo_preview_counts_only_programs_on_the_same_line() {
    let home = set_up_home();
    let fake = orchestrator(claude_desktop(home.path()));
    setup(&fake, "claude_desktop", app_yes()); // the zsh line, added by launchers setup
    two_lines(home.path());
    let out = undo(&fake, "orchestrator", dry());
    assert_eq!(out.json["line"]["file"], "~/.config/fish/config.fish");
    assert!(
        out.text.contains("it stays because it was there before"),
        "Claude relies on another line, not this one: {}",
        out.text
    );
}

#[test]
fn undo_all_names_the_line_it_removes() {
    let home = set_up_home();
    let fake = orchestrator(claude_desktop(home.path()));
    setup(&fake, "claude_desktop", app_yes());
    two_lines(home.path());
    let out = undo(&fake, "all", dry());
    assert_eq!(out.json["line"]["file"], "~/.zprofile", "{}", out.text);
    assert_eq!(out.json["line"]["text"], ZSH_LINE);
}

#[test]
fn an_undo_whose_plan_changed_while_asking_stops_and_changes_nothing() {
    let home = set_up_home();
    let fake = orchestrator(claude_desktop(home.path()));
    setup(&fake, "claude_desktop", app_yes());
    setup(&fake, "orchestrator", app_yes());
    // The preview says the line stays (Orchestrator uses it); meanwhile Orchestrator is undone.
    let out = wire::undo(
        &wire(&fake),
        "claude_desktop",
        WireOptions::default(),
        true,
        &mut |_| {
            assert_eq!(
                undo(&fake, "orchestrator", app_yes()).json["outcome"],
                "done"
            );
            Ok(true)
        },
    )
    .unwrap();
    assert_eq!(out.json["outcome"], "stopped", "{}", out.text);
    assert!(
        out.text.contains("changed while you were asked"),
        "{}",
        out.text
    );
    assert!(
        home.path().join(".zprofile").exists(),
        "the line the preview said stays, stays"
    );
    assert!(record(home.path()).launchers.contains_key("claude_desktop"));
}

#[test]
fn a_change_held_by_another_tadpole_command_waits_then_stops_without_writing() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let held = fs::File::open(home.path().join(".tadpole")).unwrap();
    held.lock().unwrap();
    let before = install_bytes(home.path());
    let out = setup(&fake, "claude_desktop", app_yes());
    assert_eq!(out.json["outcome"], "stopped", "{}", out.text);
    assert!(out.text.contains("another Tadpole change"), "{}", out.text);
    assert!(!home.path().join(".zprofile").exists());
    assert_eq!(install_bytes(home.path()), before);
    // Undo waits for it too: set up with the lock free, then hold it again.
    drop(held);
    assert_eq!(
        setup(&fake, "claude_desktop", app_yes()).json["outcome"],
        "done"
    );
    let before = install_bytes(home.path());
    let held = fs::File::open(home.path().join(".tadpole")).unwrap();
    held.lock().unwrap();
    let out = undo(&fake, "claude_desktop", app_yes());
    assert_eq!(out.json["outcome"], "stopped", "{}", out.text);
    assert!(home.path().join(".zprofile").exists());
    assert_eq!(install_bytes(home.path()), before);
    drop(held);
}

#[test]
fn a_shell_file_behind_a_link_is_marked_as_needing_a_terminal() {
    let home = set_up_home();
    let real = home.path().join("dotfiles/zprofile");
    fs::create_dir_all(real.parent().unwrap()).unwrap();
    fs::write(&real, "# mine\n").unwrap();
    std::os::unix::fs::symlink(&real, home.path().join(".zprofile")).unwrap();
    let fake = claude_desktop(home.path());
    assert_eq!(
        setup(&fake, "claude_desktop", dry()).json["needs_terminal"],
        true
    );
    let plain = set_up_home();
    let fake = claude_desktop(plain.path());
    assert_eq!(
        setup(&fake, "claude_desktop", dry()).json["needs_terminal"],
        false
    );
}

#[test]
fn a_failed_write_is_told_in_plain_words_not_os_error_text() {
    let home = set_up_home();
    fs::create_dir(home.path().join(".zprofile")).unwrap();
    let fake = claude_desktop(home.path());
    let out = setup(&fake, "claude_desktop", app_yes());
    assert_eq!(out.json["outcome"], "stopped");
    assert!(!out.json.to_string().contains("os error"), "{}", out.json);
}

/// #581: the skipped path-line step names why, so the app can tell the person the real reason.
#[test]
fn a_record_that_cannot_be_saved_says_so_in_the_skipped_line_step() {
    let home = set_up_home();
    let tadpole = home.path().join(".tadpole");
    // A folder the record cannot be written into: the save fails before the line is added.
    fs::set_permissions(&tadpole, fs::Permissions::from_mode(0o500)).unwrap();
    let fake = claude_desktop(home.path());
    let out = setup(&fake, "claude_desktop", app_yes());
    fs::set_permissions(&tadpole, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(out.json["outcome"], "stopped", "{}", out.text);
    let steps = out.json["steps"].as_array().unwrap();
    let line = steps.iter().find(|s| s["id"] == "path-line").unwrap();
    assert_eq!(line["status"], "skipped", "{}", out.text);
    let detail = line["detail"].as_str().unwrap();
    assert!(
        detail.contains("could not be saved"),
        "the reason is the save, not the plan: {detail}"
    );
    assert!(!home.path().join(".zprofile").exists(), "nothing was added");
}

/// #581 item 10: a shared line that is no longer in its file is not said to "stay" in the file.
#[test]
fn a_shared_line_that_is_gone_from_its_file_is_not_said_to_stay() {
    let home = set_up_home();
    let fake = orchestrator(claude_desktop(home.path()));
    setup(&fake, "claude_desktop", app_yes());
    setup(&fake, "orchestrator", app_yes());
    fs::remove_file(home.path().join(".zprofile")).unwrap();
    let out = undo(&fake, "claude_desktop", dry());
    let line = out.json["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "path-line")
        .unwrap()
        .clone();
    let detail = line["detail"].as_str().unwrap();
    assert!(
        detail.contains("not in") && detail.contains("Orchestrator"),
        "{detail}"
    );
    assert!(
        !detail.contains("it stays because"),
        "the file no longer has it: {detail}"
    );
}

// ---- final independent review of #577 (F1-F3) ----------------------------------------------

fn undo_expecting(fake: &Fake, name: &str, remove: bool) -> Output {
    let opts = WireOptions {
        yes: true,
        expect_remove_line: Some(remove),
        ..WireOptions::default()
    };
    wire::undo(&wire(fake), name, opts, false, &mut no_question).unwrap()
}

#[test]
fn an_undo_whose_line_plan_is_not_the_confirmed_preview_stops_and_changes_nothing() {
    let home = set_up_home();
    let fake = orchestrator(claude_desktop(home.path()));
    setup(&fake, "claude_desktop", app_yes());
    setup(&fake, "orchestrator", app_yes());
    // The app's preview (another process) says the line stays: Orchestrator uses it.
    let preview = undo(&fake, "claude_desktop", dry());
    assert!(statuses(&preview).contains(&("path-line".into(), "stays".into())));
    // Meanwhile Orchestrator is undone in a terminal; the line stays for Claude.
    assert_eq!(
        undo(&fake, "orchestrator", app_yes()).json["outcome"],
        "done"
    );
    let before = install_bytes(home.path());
    // The app confirms what it showed: keep the line. This run would remove it, so it stops.
    let out = undo_expecting(&fake, "claude_desktop", false);
    assert_eq!(out.json["outcome"], "stopped", "{}", out.text);
    assert!(
        out.text
            .contains("no longer what the preview you confirmed showed"),
        "{}",
        out.text
    );
    assert!(home.path().join(".zprofile").exists());
    assert_eq!(install_bytes(home.path()), before);
    // A confirmed preview that matches goes ahead.
    let out = undo_expecting(&fake, "claude_desktop", true);
    assert_eq!(out.json["outcome"], "done", "{}", out.text);
    assert!(!home.path().join(".zprofile").exists());
}

#[test]
fn the_lock_is_held_when_setup_and_undo_write() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let held = || super::wire::LOCK_HELD_AT_WRITE.with(|c| c.take());
    held();
    assert_eq!(
        setup(&fake, "claude_desktop", app_yes()).json["outcome"],
        "done"
    );
    assert_eq!(held(), Some(true), "setup writes under the lock");
    assert_eq!(
        undo(&fake, "claude_desktop", app_yes()).json["outcome"],
        "done"
    );
    assert_eq!(held(), Some(true), "undo writes under the lock");
}

#[test]
fn a_record_whose_line_never_reached_the_file_previews_as_record_only() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    setup(&fake, "claude_desktop", app_yes());
    // As an interrupted setup leaves it: the record, no line.
    fs::remove_file(home.path().join(".zprofile")).unwrap();
    let preview = undo(&fake, "claude_desktop", dry());
    assert_eq!(
        statuses(&preview),
        pairs(&[("record", "would_do"), ("path-line", "already_done")])
    );
    assert!(
        preview
            .text
            .contains("is not in it exactly as added: nothing there to remove"),
        "{}",
        preview.text
    );
    assert!(
        !preview.text.contains("After this:"),
        "no relaunch note when no file changes"
    );
    // The app's confirm for that preview is "keep the line", and it goes through.
    let out = undo_expecting(&fake, "claude_desktop", false);
    assert_eq!(out.json["outcome"], "done", "{}", out.text);
    assert!(
        out.text.contains("nothing there was changed"),
        "{}",
        out.text
    );
    let m = record(home.path());
    assert!(m.launchers.is_empty() && m.path_line.is_none());
    assert!(!home.path().join(".zprofile").exists());
}

// ---- the other writers of the record (#581 item 1, audit G2) -------------------------------

/// The machine as `tadpole uninstall` sees it: nothing running, nothing to stop.
struct QuietMachine;

impl crate::setup::Services for QuietMachine {
    fn answers(&self) -> bool {
        false
    }
    fn manual_running(&self) -> bool {
        false
    }
    fn stop_manual(&self) -> Result<(), String> {
        Ok(())
    }
    fn agent_runs(&self, _: &Path) -> bool {
        false
    }
    fn install_agent(&self, _: &Path) -> Result<(), String> {
        Ok(())
    }
    fn start_plain(&self, _: &Path) -> Result<(), String> {
        Ok(())
    }
    fn app_login_installed(&self, _: &Path) -> bool {
        false
    }
    fn install_app_login(&self, _: &Path) -> Result<(), String> {
        Ok(())
    }
    fn uninstall_agent(&self) -> Result<(), String> {
        Ok(())
    }
    fn stop_service(&self) -> Result<(), String> {
        Ok(())
    }
    fn uninstall_app_login(&self) -> Result<(), String> {
        Ok(())
    }
    fn quit_app(&self, _: &Path) -> Result<(), String> {
        Ok(())
    }
}

impl crate::uninstall::Purger for QuietMachine {
    fn release_purge(&self, _: &Path) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn a_real_launchers_setup_while_uninstall_asks_is_never_left_as_a_line_no_record_owns() {
    // Audit G2 (a): uninstall waits at "Remove these?" while the app's Set Up adds the line.
    // Before the lock, uninstall went on from its old plan (no path-line step), removed
    // install.json, and left the launchers line in ~/.zprofile with nothing recording it.
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let env = crate::uninstall::Env {
        home: home.path().to_path_buf(),
        services: &QuietMachine,
        purger: &QuietMachine,
    };
    let mut asked = Vec::new();
    let out = crate::uninstall::run(&env, crate::uninstall::Options::default(), true, &mut |q| {
        asked.push(q.to_string());
        let done = setup(&fake, "claude_desktop", app_yes());
        assert_eq!(done.json["outcome"], "done", "{}", done.text);
        Ok(true)
    })
    .unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!(out.json["outcome"], "stopped", "{}", out.text);
    assert_eq!(out.json["changed"], false);
    // The line and the record that owns it are both still there, and so is the shim.
    let m = record(home.path());
    assert!(m.launchers.contains_key("claude_desktop"), "{m:?}");
    assert!(m.path_line.as_ref().is_some_and(|p| p.by_launchers));
    assert!(fs::read_to_string(home.path().join(".zprofile"))
        .unwrap()
        .contains(ZSH_LINE));
    assert!(home.path().join(".tadpole/shimbin/git").exists());

    // Run again: the new plan names the line and the program, and takes both away together.
    let preview = crate::uninstall::run(
        &env,
        crate::uninstall::Options {
            dry_run: true,
            ..Default::default()
        },
        false,
        &mut |q| panic!("asked: {q}"),
    )
    .unwrap();
    assert!(
        preview.text.contains("path-line") && preview.text.contains("Claude (desktop)"),
        "{}",
        preview.text
    );
    let out = crate::uninstall::run(
        &env,
        crate::uninstall::Options {
            yes: true,
            ..Default::default()
        },
        false,
        &mut |q| panic!("asked: {q}"),
    )
    .unwrap();
    assert_eq!(out.json["outcome"], "done", "{}", out.text);
    assert!(!home.path().join(".tadpole/install.json").exists());
    assert!(
        !home.path().join(".zprofile").exists(),
        "setup created it for the line"
    );
}

#[test]
fn a_launchers_setup_while_uninstall_holds_the_lock_waits_and_writes_nothing() {
    // The other order: uninstall is applying (it holds the lock) when Set Up runs. Set Up
    // waits its bounded time, then stops without a record or a line.
    let home = set_up_home();
    let held = crate::setup::manifest::lock(home.path()).unwrap();
    let fake = claude_desktop(home.path());
    let before = install_bytes(home.path());
    let out = setup(&fake, "claude_desktop", app_yes());
    drop(held);
    assert_eq!(out.json["outcome"], "stopped", "{}", out.text);
    assert!(
        out.text.contains("another Tadpole change is running"),
        "{}",
        out.text
    );
    assert_eq!(install_bytes(home.path()), before);
    assert!(!home.path().join(".zprofile").exists());
}

#[test]
fn a_launcher_entry_from_a_newer_mechanism_stops_setup_and_undo_in_plain_words() {
    // #581 item 3: kept as it is, and never written over or guessed at by this build.
    let home = set_up_home();
    let path = home.path().join(".tadpole/install.json");
    let mut doc: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    doc["launchers"] =
        serde_json::json!({"vscode": {"mechanism": "launchctl_setenv", "set_up_at": "x"}});
    fs::write(&path, doc.to_string()).unwrap();
    let before = install_bytes(home.path());
    let fake = claude_desktop(home.path());
    for out in [
        setup(&fake, "claude_desktop", app_yes()),
        undo(&fake, "all", app_yes()),
        undo(&fake, "claude_desktop", app_yes()),
    ] {
        assert_eq!(out.json["outcome"], "refused", "{}", out.text);
        assert!(out.text.contains("newer Tadpole"), "{}", out.text);
        assert!(out.text.contains("VS Code"), "{}", out.text);
    }
    assert_eq!(install_bytes(home.path()), before);
    assert!(!home.path().join(".zprofile").exists());
}

#[test]
fn a_shim_changed_while_setup_asks_stops_it_with_nothing_written_g4() {
    // Audit G4: the shim is checked again under the lock, after the question, before the
    // record and the line are written (#515).
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let before = install_bytes(home.path());
    let shim = home.path().join(".tadpole/shimbin/git");
    let opts = WireOptions {
        add_path_line: true,
        ..WireOptions::default()
    };
    let out = wire::setup(&wire(&fake), "claude_desktop", opts, true, &mut |_| {
        fs::write(&shim, b"").unwrap();
        Ok(true)
    })
    .unwrap();
    assert_eq!(out.json["outcome"], "stopped", "{}", out.text);
    assert!(
        out.text.contains("no longer the one setup placed"),
        "{}",
        out.text
    );
    assert_eq!(install_bytes(home.path()), before);
    assert!(!home.path().join(".zprofile").exists());
}

#[test]
fn singleton_launcher_commands_cannot_overwrite_pending_shell_records() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let mut m = record(home.path());
    let mut records = m.shell_records();
    records.pending = Some(serde_json::json!({"unknown": "future operation"}));
    m.records = Some(records);
    m.save(&home.path().join(".tadpole/install.json")).unwrap();
    let before = install_bytes(home.path());
    for out in [
        setup(&fake, "claude_desktop", app_yes()),
        undo(&fake, "all", app_yes()),
    ] {
        assert_eq!(out.code, exit::REFUSED, "{}", out.text);
        assert_eq!(install_bytes(home.path()), before);
        assert!(!home.path().join(".zprofile").exists());
    }
}

#[test]
fn list_and_verify_keep_all_versioned_dependencies() {
    let home = set_up_home();
    let fake = claude_desktop(home.path());
    let mut m = record(home.path());
    let mut records = m.shell_records();
    let mut files = std::collections::BTreeSet::new();
    for shell in [Shell::Zsh, Shell::Fish] {
        let file = shell.file(home.path()).display().to_string();
        files.insert(file.clone());
        records.lines.insert(
            file,
            crate::setup::manifest::records::Line {
                shell: Some(shell),
                line: shell.line().into(),
                created: false,
                setup: false,
                origin: crate::setup::manifest::records::Origin::External,
                placement: None,
            },
        );
    }
    records.launchers.insert(
        "claude_desktop".into(),
        crate::setup::manifest::records::Dependency {
            files,
            unresolved: None,
            set_up_at: "then".into(),
            relaunch_required: true,
        },
    );
    m.records = Some(records);
    m.save(&home.path().join(".tadpole/install.json")).unwrap();
    let before = install_bytes(home.path());
    for out in [
        super::list_with(&fake, None, false).unwrap(),
        super::verify_with(&fake, None, "claude_desktop").unwrap(),
    ] {
        let row = out.json["launchers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == "claude_desktop")
            .unwrap();
        let wired = &row["wired"];
        assert_eq!(
            wired["files"],
            serde_json::json!(["~/.config/fish/config.fish", "~/.zprofile"])
        );
        assert_eq!(wired["set_up_at"], "then");
        assert_eq!(wired["relaunch_required"], true);
        assert_eq!(wired["mechanism"], "path_line");
        assert_eq!(install_bytes(home.path()), before);
    }
}

#[test]
fn sharing_a_link_does_not_block_a_record_only_undo() {
    let home = set_up_home();
    let h = home.path();
    let fake = claude_desktop(h);
    setup(&fake, "claude_desktop", app_yes());
    let rc = h.join(".zprofile");
    let actual = h.join("real");
    fs::rename(&rc, &actual).unwrap();
    std::os::unix::fs::symlink(&actual, &rc).unwrap();
    let mut m = record(h);
    m.path_line.as_mut().unwrap().by_launchers = false;
    m.save(&h.join(".tadpole/install.json")).unwrap();
    let out = undo(&fake, "claude_desktop", app_yes());
    assert_eq!(out.json["outcome"], "done", "{}", out.text);
    assert!(record(h).launchers.is_empty());
    assert!(rc.is_symlink());
    assert_eq!(fs::read_to_string(actual).unwrap(), format!("{ZSH_LINE}\n"));
}
