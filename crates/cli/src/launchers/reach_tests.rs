//! #766: a program can run some processes that find the shim's `git` and others that find
//! another one. Fixtures for each process set (all, mixed, none, unreadable, unseen), and for
//! "set up" next to misses Tadpole never saw a launcher make. A fake Mac only (tenet 15).

use serde_json::{json, Value};

use super::host::PathRead;
use super::tests::{entries, Fake, SHIM};
use super::*;
use crate::error::exit;

const APP: &str = "/Applications/ChatGPT.app";
const HELPER: &str =
    "/Applications/ChatGPT.app/Contents/Frameworks/ChatGPT Helper.app/Contents/MacOS/ChatGPT Helper";
const BUNDLED_CODEX: &str = "/Applications/ChatGPT.app/Contents/Resources/codex";

fn chatgpt() -> Fake {
    Fake::new().app(APP, Some("com.openai.codex"))
}

fn shim_first() -> PathRead {
    entries(&[SHIM, "/usr/bin", "/bin"])
}

fn system_first() -> PathRead {
    entries(&["/usr/bin", "/bin", SHIM])
}

fn unreadable() -> PathRead {
    PathRead::Unavailable("blocked".into())
}

/// Two processes that find the shim, one that finds `/usr/bin/git`, one that cannot be read.
fn mixed() -> Fake {
    chatgpt()
        .proc(20, BUNDLED_CODEX, shim_first())
        .proc(21, HELPER, shim_first())
        .proc(22, HELPER, system_first())
        .proc(23, HELPER, unreadable())
}

fn verify(fake: &Fake, status: Option<&Value>) -> Output {
    verify_status(fake, status, "codex_desktop").unwrap()
}

fn status(missed: u64, managed: &[&str]) -> Value {
    json!({
        "counts": {"repos": 1, "worktrees": 8, "managed": 0, "pending": 0, "missed": missed, "unmanaged": 3, "unknown": 0},
        "launchers": managed
            .iter()
            .map(|id| json!({"launcher": id, "coverage": {"state": "managed", "reason": null}}))
            .collect::<Vec<_>>(),
    })
}

fn reach_of(out: &Output) -> Value {
    out.json["launchers"][0]["process_reach"].clone()
}

// --- the five process sets --------------------------------------------------------------------

#[test]
fn mixed_reach_is_a_look_with_counts_not_a_pass() {
    let out = verify(&mixed(), Some(&status(0, &[])));
    let l = &out.json["launchers"][0];
    assert_eq!(
        reach_of(&out),
        json!({"reach": "mixed", "inspected": 4, "readable": 3, "shim_first": 2, "unreadable": 1})
    );
    assert_eq!(l["tiers"][1]["result"], "look", "{}", out.text);
    let reason = l["tiers"][1]["reason"].as_str().unwrap();
    assert!(
        reason.contains("2 of 3") && reason.contains("1 finds another git first"),
        "{reason}"
    );
    // The state word and its text stay what the app already shows; the reach is beside them.
    assert_eq!(l["state"], "waiting_for_first_worktree");
    assert_eq!(l["state_text"], "Set up. Waiting for a first worktree");
    assert_eq!(out.code, exit::ATTENTION);
    assert!(
        out.text.contains("  Process reach: mixed. 2 of 3 readable processes find the shim's git first, 1 finds another git first, 1 could not be read."),
        "{}",
        out.text
    );
}

#[test]
fn all_processes_reaching_the_shim_is_ok() {
    let f = chatgpt()
        .login_with_shim()
        .proc(20, BUNDLED_CODEX, shim_first())
        .proc(21, HELPER, shim_first());
    let out = verify(&f, Some(&status(0, &[])));
    assert_eq!(
        reach_of(&out),
        json!({"reach": "all", "inspected": 2, "readable": 2, "shim_first": 2, "unreadable": 0})
    );
    assert_eq!(out.json["launchers"][0]["tiers"][1]["result"], "ok");
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert!(
        out.text
            .contains("  Process reach: all. 2 of 2 readable processes find the shim's git first."),
        "{}",
        out.text
    );
}

#[test]
fn no_process_reaching_the_shim_is_none_and_still_a_relaunch() {
    let f = chatgpt()
        .login_with_shim()
        .proc(21, HELPER, system_first())
        .proc(22, HELPER, system_first());
    let out = verify(&f, Some(&status(0, &[])));
    assert_eq!(
        reach_of(&out),
        json!({"reach": "none", "inspected": 2, "readable": 2, "shim_first": 0, "unreadable": 0})
    );
    assert_eq!(out.json["launchers"][0]["state"], "relaunch_needed");
    assert!(out.text.contains("  Process reach: none. 0 of 2 readable processes find the shim's git first, 2 find another git first."), "{}", out.text);
}

#[test]
fn processes_that_cannot_be_read_are_unreadable_not_a_pass() {
    let f = chatgpt()
        .proc(21, HELPER, unreadable())
        .proc(22, HELPER, unreadable());
    let out = verify(&f, Some(&status(0, &[])));
    assert_eq!(
        reach_of(&out),
        json!({"reach": "unreadable", "inspected": 2, "readable": 0, "shim_first": 0, "unreadable": 2})
    );
    assert_eq!(out.json["launchers"][0]["tiers"][1]["result"], "unknown");
    assert!(
        out.text
            .contains("  Process reach: unreadable. None of 2 processes could be read."),
        "{}",
        out.text
    );
}

#[test]
fn a_program_with_no_git_process_running_is_unseen() {
    // Not running at all.
    let out = verify(&chatgpt(), Some(&status(0, &[])));
    assert_eq!(
        reach_of(&out),
        json!({"reach": "unseen", "inspected": 0, "readable": 0, "shim_first": 0, "unreadable": 0})
    );
    assert!(
        out.text.contains(
            "  Process reach: unseen. None of its processes that run git is running now."
        ),
        "{}",
        out.text
    );
    // Running, but only its main executable, which does not run git.
    let f = chatgpt().proc(
        10,
        "/Applications/ChatGPT.app/Contents/MacOS/ChatGPT",
        system_first(),
    );
    assert_eq!(reach_of(&verify(&f, None))["reach"], "unseen");
}

#[test]
fn reach_is_null_where_no_process_set_applies() {
    // The process list could not be read: nothing is claimed.
    let out = verify(&mixed().no_process_list(), None);
    assert_eq!(reach_of(&out), Value::Null);
    // Not installed, the built-in terminal, a copy inside an app.
    for id in ["cursor", "plain_terminal"] {
        let out = verify_status(&chatgpt(), None, id).unwrap();
        assert_eq!(
            out.json["launchers"][0]["process_reach"],
            Value::Null,
            "{id}"
        );
    }
    let out = verify_status(
        &chatgpt().file("/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex"),
        None,
        "codex_cli",
    )
    .unwrap();
    assert_eq!(out.json["launchers"][0]["state"], "used_through_app");
    assert_eq!(out.json["launchers"][0]["process_reach"], Value::Null);
}

#[test]
fn list_json_carries_the_reach_and_its_text_names_mixed_programs() {
    let out = list_status(&mixed(), Some(&status(0, &[])), false).unwrap();
    let codex = out.json["launchers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["id"] == "codex_desktop")
        .unwrap()
        .clone();
    assert_eq!(codex["process_reach"]["reach"], "mixed");
    assert_eq!(codex["state_text"], "Set up. Waiting for a first worktree");
    assert!(
        out.text.contains("Some processes find another git first: Codex (ChatGPT app) (2 of 3 readable). Check one with tadpole launchers verify <name>."),
        "{}",
        out.text
    );
}

// --- configured versus observed ---------------------------------------------------------------

#[test]
fn configured_is_the_login_shell_answer_and_null_when_not_asked() {
    let configured = |f: &Fake| verify(f, None).json["launchers"][0]["configured"].clone();
    assert_eq!(configured(&chatgpt().login_with_shim()), json!(true));
    assert_eq!(configured(&chatgpt()), json!(false));
    assert_eq!(
        configured(&chatgpt().login(PathRead::Unavailable("not probed".into()))),
        Value::Null
    );
}

#[test]
fn misses_with_no_observed_creation_are_said_and_point_to_the_shell_checks() {
    let out = verify(&mixed(), Some(&status(5, &[])));
    assert_eq!(out.json["missed_worktrees"], 5);
    let l = &out.json["launchers"][0];
    assert_eq!(l["misses_without_observed_creation"], true);
    assert_eq!(l["seen_within_7_days"], false);
    for want in [
        "  Set up is not the same as seen: Tadpole has not seen Codex (ChatGPT app) make a worktree in 7 days, and 5 worktrees in enrolled repositories were made by plain Git. Tadpole cannot tell which program made them.",
        "  Check which git each shell finds: tadpole doctor --shells. In the shell that makes worktrees, `command -v git` should print ~/.tadpole/shimbin/git.",
        "  A login zsh puts /usr/bin first unless the PATH line is in ~/.zprofile. Preview it: tadpole launchers setup codex_desktop --shell zsh --dry-run",
        "  For the next add, put TADPOLE_GIT_SHIM_EXPLAIN=1 in front of the git command: the shim says what it decided.",
    ] {
        assert!(out.text.contains(want), "missing {want:?} in\n{}", out.text);
    }
    // All processes reaching the shim is configuration too, not observation.
    let all = chatgpt().proc(21, HELPER, shim_first());
    let out = verify(&all, Some(&status(1, &[])));
    assert_eq!(
        out.json["launchers"][0]["misses_without_observed_creation"],
        true
    );
    assert!(
        out.text
            .contains("1 worktree in enrolled repositories was made by plain Git"),
        "{}",
        out.text
    );
}

/// A temporary home with a setup-recorded PATH line in `shell`'s startup file.
fn home_with_recorded_line(shell: crate::setup::path_line::Shell) -> tempfile::TempDir {
    use crate::setup::manifest::{Manifest, PathLine};
    use std::time::{Duration, UNIX_EPOCH};
    let home = tempfile::tempdir().unwrap();
    let file = shell.file(home.path());
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, format!("{}\n", shell.line())).unwrap();
    let mut m = Manifest::new(
        "0.0.0-test",
        UNIX_EPOCH + Duration::from_secs(1_800_000_000),
    );
    m.path_line = Some(PathLine {
        file: file.display().to_string(),
        line: shell.line().into(),
        created: true,
        by_launchers: false,
        added_newline: None,
    });
    m.save(&home.path().join(".tadpole/install.json")).unwrap();
    home
}

#[test]
fn the_preview_hint_uses_the_shell_plan_when_the_line_was_recorded_in_another_shell() {
    let home = home_with_recorded_line(crate::setup::path_line::Shell::Fish);
    let shim = home.path().join(".tadpole/shimbin");
    let shim = shim.to_str().unwrap();
    let f = chatgpt()
        .at_home(home.path())
        .proc(20, BUNDLED_CODEX, entries(&[shim, "/usr/bin", "/bin"]))
        .proc(21, HELPER, entries(&[shim, "/usr/bin", "/bin"]))
        .proc(22, HELPER, system_first())
        .proc(23, HELPER, unreadable());
    let out = verify(&f, Some(&status(5, &[])));
    assert!(
        out.text.contains("tadpole setup --shell-plan --shell zsh"),
        "{}",
        out.text
    );
    assert!(
        !out.text
            .contains("tadpole launchers setup codex_desktop --shell zsh --dry-run"),
        "{}",
        out.text
    );
}

#[test]
fn the_preview_hint_stays_launchers_setup_when_no_line_is_recorded_elsewhere() {
    let home = home_with_recorded_line(crate::setup::path_line::Shell::Zsh);
    let shim = home.path().join(".tadpole/shimbin");
    let shim = shim.to_str().unwrap();
    let f = chatgpt()
        .at_home(home.path())
        .proc(20, BUNDLED_CODEX, entries(&[shim, "/usr/bin", "/bin"]))
        .proc(21, HELPER, entries(&[shim, "/usr/bin", "/bin"]))
        .proc(22, HELPER, system_first())
        .proc(23, HELPER, unreadable());
    let out = verify(&f, Some(&status(5, &[])));
    assert!(
        out.text
            .contains("tadpole launchers setup codex_desktop --shell zsh --dry-run"),
        "{}",
        out.text
    );
    assert!(
        !out.text.contains("tadpole setup --shell-plan"),
        "{}",
        out.text
    );
}

#[test]
fn no_misses_note_when_seen_without_misses_or_without_the_service() {
    let note = "Set up is not the same as seen";
    // Seen: Working, and the misses are not this program's to explain.
    let out = verify(&mixed(), Some(&status(5, &["codex_desktop"])));
    assert_eq!(
        out.json["launchers"][0]["misses_without_observed_creation"],
        false
    );
    assert!(!out.text.contains(note), "{}", out.text);
    // No misses.
    let out = verify(&mixed(), Some(&status(0, &[])));
    assert_eq!(out.json["missed_worktrees"], 0);
    assert_eq!(
        out.json["launchers"][0]["misses_without_observed_creation"],
        false
    );
    assert!(!out.text.contains(note));
    // The service did not answer: misses are not known, so nothing is claimed.
    let out = verify(&mixed(), None);
    assert_eq!(out.json["missed_worktrees"], Value::Null);
    assert_eq!(
        out.json["launchers"][0]["misses_without_observed_creation"],
        false
    );
    assert!(!out.text.contains(note));
    // Not set up: the usual guidance, not this note.
    let out = verify(
        &chatgpt().proc(21, HELPER, system_first()),
        Some(&status(5, &[])),
    );
    assert_eq!(out.json["launchers"][0]["state"], "not_set_up");
    assert!(!out.text.contains(note), "{}", out.text);
}

#[test]
fn list_says_once_which_set_up_programs_were_never_seen_while_misses_exist() {
    let out = list_status(&mixed(), Some(&status(5, &[])), false).unwrap();
    assert_eq!(out.json["missed_worktrees"], 5);
    assert!(
        out.text.contains("5 worktrees in enrolled repositories were made by plain Git, and Tadpole has not seen these set-up programs make one: Codex (ChatGPT app). Check: tadpole doctor --shells"),
        "{}",
        out.text
    );
}

#[test]
fn the_old_entry_points_still_answer_without_misses() {
    let out = verify_with(&mixed(), Some(Default::default()), "codex_desktop").unwrap();
    assert_eq!(out.json["missed_worktrees"], Value::Null);
    assert_eq!(out.json["launchers"][0]["process_reach"]["reach"], "mixed");
    let out = list_with(&mixed(), None, false).unwrap();
    assert_eq!(out.json["missed_worktrees"], Value::Null);
}

#[test]
fn missed_count_is_read_from_the_status_counts() {
    assert_eq!(missed_from_status(&status(5, &[])), Some(5));
    assert_eq!(missed_from_status(&json!({"counts": {}})), None);
    assert_eq!(missed_from_status(&Value::Null), None);
}

#[test]
fn the_commands_the_note_names_are_ones_the_cli_takes() {
    for cmd in [
        "doctor --shells",
        "launchers setup codex_desktop --shell zsh --dry-run",
        "setup --shell-plan --shell zsh",
        "launchers verify codex_desktop",
    ] {
        let args = cmd.split(' ').map(str::to_owned);
        assert!(crate::args::parse(args).is_ok(), "{cmd}");
    }
}
