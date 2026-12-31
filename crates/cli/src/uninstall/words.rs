//! What uninstall says: what it leaves, what relies on a line it removes, and what to reopen or
//! run afterwards. It may read a file to word this. It changes nothing.

use std::fs;
use std::path::Path;

use serde_json::{json, Value};

use super::{purge_dirs, tilde};
use crate::setup::manifest::Manifest;

/// Said when the line came out of a `~/.bash_profile` that is now empty while a `~/.profile` or
/// `~/.bash_login` is next to it (audit G9): bash reads only the first of those three, so the
/// empty file hides the others. Tadpole 0.1.0-alpha.1 always made that file (#516) and did not
/// record so, so it is kept, never guessed away, and the words say what it does.
pub(super) fn hiding_bash_profile(home: &Path, file: &Path) -> String {
    let is_bash_profile = file == home.join(".bash_profile");
    let empty = fs::read(file).is_ok_and(|b| b.iter().all(u8::is_ascii_whitespace));
    let hidden: Vec<&str> = [".bash_login", ".profile"]
        .into_iter()
        .filter(|n| home.join(n).exists())
        .collect();
    if !is_bash_profile || !empty || hidden.is_empty() {
        return String::new();
    }
    format!(
        ". ~/.bash_profile is empty now and was kept (Tadpole cannot tell whether it made it; version 0.1.0-alpha.1 always did). While it is there, bash login shells do not read ~/{}. If you do not use it, remove it: rm ~/.bash_profile",
        hidden.join(" or ~/")
    )
}

/// The programs `tadpole launchers setup` wired to the PATH line, named before the line goes
/// (`docs/design/launcher-setup.md` 4.1: uninstall lists every dependant first). An app among
/// them is not "fine until restarted" (#596): an open one may keep the path to the shim, which
/// this uninstall removes, so it is told to quit and reopen it.
pub(super) fn dependants(m: &Manifest) -> String {
    if m.launchers.is_empty() {
        return String::new();
    }
    let names: Vec<&str> = m
        .launchers
        .keys()
        .map(|id| crate::launchers::display_name(id))
        .collect();
    let mut text = format!(". These programs rely on it: {}.", names.join(", "));
    let apps = apps_wired(m);
    if !apps.is_empty() {
        let (verb, them) = if apps.len() == 1 {
            ("is", "it")
        } else {
            ("are", "them")
        };
        text.push_str(&format!(
            " If {} {verb} open, quit and reopen {them} after this: an open app may keep using the path to Tadpole's Git, which this removes, and Git in it then fails until it is reopened",
            and_list(&apps)
        ));
    }
    text
}

/// The recorded programs that are apps (they read the login shell's PATH when they open), by
/// name, in the record's order.
pub(super) fn apps_wired(m: &Manifest) -> Vec<String> {
    m.shell_records()
        .launchers
        .keys()
        .filter(|id| crate::launchers::is_app(id))
        .map(|id| crate::launchers::display_name(id).to_string())
        .collect()
}

/// `A`, `A and B`, `A, B and C`.
fn and_list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What uninstall never removes, so the text can say so.
pub(super) fn leaves(home: &Path, purge: bool) -> Vec<String> {
    let mut v = vec![
        "your repositories and every worktree (they are ordinary files)".to_string(),
        "the Tadpole app, wherever you put it".to_string(),
    ];
    v.push(format!(
        "the app's own settings (first-launch flag, sort order, the update-check switch) in `{}`, and, once you have checked for updates, the update client's cache under `{}` and `{}` for that name; `tadpole uninstall`, even with `--purge`, does not remove the app's own files; delete them with the app if you want them gone",
        tilde(
            home,
            &home.join("Library/Preferences/io.github.dills122.tadpole.plist")
        ),
        tilde(home, &home.join("Library/Caches")),
        tilde(home, &home.join("Library/HTTPStorages")),
    ));
    if purge {
        v.push(
            "the `.git/tadpole` folder of every repository enrolled with `tadpole enroll` (setup has no record of those; run `tadpole release --purge <repo>` in each first, while the service is up)"
                .into(),
        );
    } else {
        v.push(format!(
            "{}, {} (the registry and the log) and each enrolled repository's `.git/tadpole` marker; `tadpole uninstall --purge` removes the registry and the log, and the markers of the repositories setup enrolled (for one enrolled with `tadpole enroll`, run `tadpole release --purge <repo>`)",
            tilde(home, &purge_dirs(home)[0]),
            tilde(home, &purge_dirs(home)[1])
        ));
    }
    v
}

/// Said once the shim is gone (audit C F9 [measured]): bash remembers where it
/// found `git`, so in a bash terminal that was already open `git` fails with
/// "No such file or directory" (exit 127) until the shell forgets it.
pub(super) const SHIM_GONE_NOTE: &str = "Terminals that were already open may still remember the removed shim: in bash, `git` then fails with \"No such file or directory\" (exit 127). Run `hash -r` there, or open a new terminal.";

/// The note, when this run removed the shim's `git`.
pub(super) fn shim_gone_note(home: &Path, shim_step_ran: bool) -> Option<&'static str> {
    let gone = fs::symlink_metadata(home.join(".tadpole/shimbin/git")).is_err();
    (shim_step_ran && gone).then_some(SHIM_GONE_NOTE)
}

/// Said once the shim is gone and apps were wired through the line (#596). VS Code finds Git
/// once when it opens (`which git`) and runs that path from then on [measured: VS Code 1.150.0's
/// Git extension]; once the shim is deleted that path fails (ENOENT) [measured], while a new
/// PATH lookup falls through to the next Git. Other apps may do the same [inferred], so all are
/// named, with "may".
pub(super) fn add_reopen(json: &mut Value, text: &mut String, shim_gone: bool, apps: &[String]) {
    if !shim_gone || apps.is_empty() {
        return;
    }
    let they = if apps.len() == 1 { "it is" } else { "they are" };
    let note = format!(
        "Quit and reopen {} if {they} open: an app that was already open may still run Tadpole's Git from the path it found when it opened (VS Code does), and that Git is gone now, so Git in it fails until it is reopened.",
        and_list(apps)
    );
    json["reopen"] = json!(apps);
    json["reopen_note"] = json!(note);
    text.push('\n');
    text.push_str(&note);
}

pub(super) fn add_note(json: &mut Value, text: &mut String, note: Option<&str>) {
    if let Some(note) = note {
        json["note"] = json!(note);
        text.push('\n');
        text.push_str(note);
    }
}
