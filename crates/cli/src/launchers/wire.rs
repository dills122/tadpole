//! `tadpole launchers setup <name>` and `tadpole launchers undo <name|all>`: wire one program to
//! the shim, and take that back (slice 2 of `docs/design/launcher-setup.md`).
//!
//! The only mechanism is the owner's L1 (2026-12-09): **the PATH line plus a relaunch**. Setup
//! makes sure the one PATH line of `tadpole setup` is in the login shell's startup file and
//! records, in `~/.tadpole/install.json`, that this program relies on it. Nothing else is
//! written: no `launchctl setenv`, no login item, nothing inside another app's bundle, no vendor
//! settings file (L2), and Tadpole never quits, starts or signals the program; it says what to do.
//!
//! The discipline is `tadpole setup`'s and `tadpole uninstall`'s, through their own helpers:
//!
//! - **Preview first.** `--dry-run` shows every change in plain words and ends "Nothing was
//!   changed". Without `--yes` a terminal is asked one question (default No); with no terminal
//!   and no `--yes`, nothing runs.
//! - **The line is never added by `--yes` alone.** It needs `--add-path-line` (the app passes it
//!   after the person's yes in its sheet), and a shell file that is a link needs a terminal.
//! - **Only what is recorded is undone.** The line goes only when `tadpole launchers setup` added
//!   it and no other set-up program still relies on it, and only if it is still exactly that
//!   line (`path_line::remove_line`). A line `tadpole setup` added stays for `tadpole uninstall`.
//! - **Durable writes.** Stage a flushed sibling, save the record, then publish the line.
//!   Undo removes the line before dropping its record.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::{json, Value};

use super::catalog::{self, Entry, Wiring, CATALOG};
use super::{home_short, Host, Install, Scan};
use crate::commands::Output;
use crate::error::{exit, CliError};
use crate::setup::manifest::{plain, rfc3339_utc, LauncherRecord, Manifest, PathLine};
use crate::setup::path_line::{self, Removal, Shell};
use crate::setup::shell_inventory::write::{legacy_removal, single};

/// What `setup` and `undo` look at. The writes go to the files under `host.home()`.
pub struct Wire<'a> {
    pub host: &'a dyn Host,
    /// `--shell`, else the last part of `$SHELL`.
    pub shell: Option<String>,
    pub now: SystemTime,
    /// The daemon's launcher book (`None`: the service did not answer).
    pub seen: Option<HashSet<String>>,
}

impl<'a> Wire<'a> {
    /// This account: `--shell` or the name in `$SHELL`, the clock, and the daemon's answer.
    pub fn real(
        host: &'a dyn Host,
        client: &crate::client::Client,
        shell: Option<String>,
    ) -> Wire<'a> {
        let shell = shell.or_else(|| {
            std::env::var("SHELL").ok().and_then(|s| {
                Path::new(&s)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
            })
        });
        Wire {
            host,
            shell,
            now: SystemTime::now(),
            seen: super::seen_by_daemon(client),
        }
    }
}

/// What the person asked for on the command line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WireOptions {
    pub dry_run: bool,
    pub yes: bool,
    /// The person agreed to the PATH line (`--add-path-line`). `--yes` alone never adds it.
    pub add_path_line: bool,
    /// `undo --expect-line`: what the preview the person confirmed (in another process, the
    /// app's) said about the line. `Some(true)` remove, `Some(false)` keep; a plan that disagrees
    /// stops with nothing changed.
    pub expect_remove_line: Option<bool>,
}

pub type Ask<'a> = &'a mut dyn FnMut(&str) -> Result<bool, CliError>;

/// The mechanism recorded for every program wired here (L1).
const MECHANISM: &str = crate::setup::manifest::PATH_LINE_MECHANISM;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    WouldDo,
    AlreadyDone,
    Done,
    Skipped,
    Failed,
    Stays,
}

impl Status {
    fn key(self) -> &'static str {
        match self {
            Status::WouldDo => "would_do",
            Status::AlreadyDone => "already_done",
            Status::Done => "done",
            Status::Skipped => "skipped",
            Status::Failed => "failed",
            Status::Stays => "stays",
        }
    }
    fn word(self) -> &'static str {
        match self {
            Status::WouldDo => "would do",
            Status::AlreadyDone => "already done",
            Status::Done => "done",
            Status::Skipped => "skipped",
            Status::Failed => "FAILED",
            Status::Stays => "stays",
        }
    }
}

struct StepLine {
    id: &'static str,
    status: Status,
    detail: String,
}

/// The plan and the outcome, in the same words for the terminal and for `--json`.
struct Report {
    action: &'static str,
    ids: Vec<String>,
    heading: String,
    dry_run: bool,
    steps: Vec<StepLine>,
    notes: Vec<String>,
    /// The shell file (as shown) and the exact line.
    line: Option<(String, String)>,
    /// The line would be added through a link: only a terminal question may allow that, so the
    /// app does not offer a confirm that cannot work.
    needs_terminal: bool,
}

impl Report {
    fn new(action: &'static str, ids: Vec<String>, title: String, dry_run: bool) -> Report {
        let heading = if dry_run {
            format!("{title} (dry run: nothing will be changed)")
        } else {
            title
        };
        Report {
            action,
            ids,
            heading,
            dry_run,
            steps: Vec::new(),
            notes: Vec::new(),
            line: None,
            needs_terminal: false,
        }
    }

    fn step(&mut self, id: &'static str, status: Status, detail: String) {
        self.steps.push(StepLine { id, status, detail });
    }

    fn set(&mut self, id: &'static str, status: Status, detail: Option<String>) {
        if let Some(s) = self.steps.iter_mut().find(|s| s.id == id) {
            s.status = status;
            if let Some(d) = detail {
                s.detail = d;
            }
        }
    }

    fn text(&self, tail: &str) -> String {
        let mut t = format!("{}\n", self.heading);
        for (n, s) in self.steps.iter().enumerate() {
            t.push_str(&format!(
                "  {} {:<12} {}\n",
                n + 1,
                s.status.word(),
                s.detail
            ));
        }
        for note in &self.notes {
            t.push_str(&format!("  {note}\n"));
        }
        t.push_str(tail);
        t
    }

    fn finish(self, outcome: &str, changed: bool, tail: &str, code: u8) -> Output {
        let text = self.text(tail);
        let json = json!({
            "schema": 1,
            "action": self.action,
            "launchers": self.ids,
            "names": self.ids.iter().map(|id| display(id)).collect::<Vec<_>>(),
            "dry_run": self.dry_run,
            "outcome": outcome,
            "changed": changed,
            "steps": self.steps.iter().enumerate().map(|(n, s)| json!({
                "n": n + 1, "id": s.id, "status": s.status.key(), "detail": s.detail,
            })).collect::<Vec<Value>>(),
            "notes": self.notes,
            "line": self.line.as_ref().map(|(file, line)| json!({"file": file, "text": line})),
            "tail": tail,
            "needs_terminal": self.needs_terminal,
        });
        Output { json, text, code }
    }

    /// Nothing was written, and why, with what to do.
    fn refuse(mut self, what: &str, fix: &str) -> Output {
        self.notes.push(format!("Cannot go ahead: {what}"));
        self.notes.push(format!("How to fix: {fix}"));
        let mut out = self.finish("refused", false, "Nothing was changed.", exit::REFUSED);
        out.json["reason"] = json!(what);
        out.json["fix"] = json!(fix);
        out
    }
}

fn manifest_path(home: &Path) -> PathBuf {
    home.join(".tadpole/install.json")
}

/// The record, or the plain-words reason it cannot be used.
fn load(home: &Path) -> Result<Option<Manifest>, String> {
    Manifest::load(&manifest_path(home))
}

/// Launcher entries a newer Tadpole wrote with a mechanism this build does not know (#581 item
/// 3): the refusal and its fix, in plain words. This build never writes over or undoes them.
fn newer_entries(m: &Manifest) -> Option<(String, String)> {
    if m.records.is_some() {
        return Some((
            crate::setup::manifest::NEEDS_WRITER.into(),
            "Run this command with a newer Tadpole.".into(),
        ));
    }
    let ids: Vec<&str> = m.foreign_launchers().map(display).collect();
    (!ids.is_empty()).then(|| {
        (
            format!(
                "~/.tadpole/install.json lists programs that a newer Tadpole set up in a way this version does not know: {}.",
                ids.join(", ")
            ),
            "Use that newer Tadpole for `tadpole launchers` (it is the one that can undo them). Nothing is guessed.".to_string(),
        )
    })
}

/// Which file and which line this program would rely on, and whether the line is there.
struct Target {
    choice: crate::setup::shell_inventory::write::Choice,
    review: Value,
    file: PathBuf,
    line: String,
    present: bool,
}

/// Why no target could be chosen.
enum NoTarget {
    Unsafe(String),
    /// The shell is not one Tadpole edits (its name, maybe empty), and no recorded line is there.
    UnknownShell(String),
    /// The recorded line is in another shell's file. Tadpole keeps one PATH line, and `--shell`
    /// (or `$SHELL`) is never silently ignored.
    Conflict {
        recorded: PathBuf,
    },
}

/// The shell decides the file and the line. A line already recorded is reused only when it is in
/// that same file; one recorded in another file is a refusal. Only when the shell cannot be told
/// is a recorded line that is still in its file reused.
fn target(w: &Wire<'_>, home: &Path, m: &Manifest) -> Result<Target, NoTarget> {
    let name = w.shell.clone().unwrap_or_default();
    let recorded = m.path_line.as_ref();
    let shell = Shell::from_name(&name)
        .or_else(|| recorded.and_then(|p| Shell::from_name(shell_of(Path::new(&p.file)))))
        .ok_or(NoTarget::UnknownShell(name.clone()))?;
    let file = shell.file(home);
    if let Some(pl) = recorded {
        if Path::new(&pl.file) != file {
            return Err(NoTarget::Conflict {
                recorded: pl.file.clone().into(),
            });
        }
    }
    let choice = single(home, m, shell).map_err(NoTarget::Unsafe)?;
    let review = choice.review();
    let present = review["present"] == true;
    if Shell::from_name(&name).is_none() && !present {
        return Err(NoTarget::UnknownShell(name));
    }
    Ok(Target {
        choice,
        file,
        line: shell.line().to_owned(),
        present,
        review,
    })
}

/// The shell whose startup file this is, for a "use `--shell …`" hint.
fn shell_of(file: &Path) -> &'static str {
    match file.file_name().and_then(|n| n.to_str()) {
        Some(".zprofile") => "zsh",
        Some("config.fish") => "fish",
        _ => "bash",
    }
}

/// Only one Tadpole command changes the record at a time: the shared `~/.tadpole` lock, taken
/// once the record is read again after the question and held until the last write.
fn lock(home: &Path) -> Result<std::fs::File, String> {
    crate::setup::manifest::lock(home)
}

#[cfg(test)]
thread_local! {
    /// Test builds only: whether the lock was held when the first write was about to happen.
    pub(super) static LOCK_HELD_AT_WRITE: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
}

/// Test builds only: note whether `~/.tadpole` is locked right before the writes, by trying it
/// from a second handle (an exclusive `flock` held by this run makes that try fail). A run that
/// dropped its lock too early is caught by a test. Does nothing in a real build.
fn probe_lock(_home: &Path) {
    #[cfg(test)]
    {
        let held = crate::setup::manifest::is_locked(_home);
        LOCK_HELD_AT_WRITE.with(|c| c.set(Some(held)));
    }
}

/// Save the record and read it back; `Err` when either fails.
fn save_checked(home: &Path, m: &Manifest) -> std::io::Result<()> {
    m.save(&manifest_path(home))?;
    match load(home) {
        Ok(Some(back)) if &back == m => Ok(()),
        _ => Err(std::io::Error::other("it does not read back as written")),
    }
}

/// What the program needs, in one sentence.
fn needs(entry: &Entry) -> String {
    match entry.wiring {
        Wiring::App => format!(
            "What it needs: {} reads your login shell's PATH when it starts.",
            entry.display
        ),
        Wiring::Shell => format!(
            "What it needs: {} uses the PATH of the terminal window it starts in.",
            entry.display
        ),
    }
}

/// What to do after Set up, in plain words. Tadpole never quits or restarts the program.
pub(super) fn relaunch(entry: &Entry, running: bool) -> String {
    let d = entry.display;
    match entry.wiring {
        Wiring::Shell if entry.always_installed => {
            "Relaunch: open a new terminal window. Windows already open keep their old PATH.".into()
        }
        Wiring::Shell => format!(
            "Relaunch: open a new terminal window and start {d} from it. Windows already open keep their old PATH."
        ),
        // Owner answer L6: the Orchestrator wording carries a warning.
        Wiring::App if entry.id == "orchestrator" => format!(
            "Relaunch: close and reopen {d} when no agent is in the middle of a task. Warning: quitting {d} may interrupt the agents it is running. Tadpole will not quit it for you."
        ),
        Wiring::App if running => format!(
            "Relaunch: {d} is running. Quit it and open it again to pick this up. Tadpole will not quit it for you."
        ),
        Wiring::App => format!("Relaunch: none needed now. {d} picks this up the next time it opens."),
    }
}

/// `tadpole launchers setup <name>`.
pub fn setup(
    w: &Wire<'_>,
    name: &str,
    opts: WireOptions,
    interactive: bool,
    ask: Ask<'_>,
) -> Result<Output, CliError> {
    let entry = find(name, false)?;
    let home = w.host.home();
    let id = entry.id.to_string();
    let mut r = Report::new(
        "setup",
        vec![id.clone()],
        format!("Set up {}", entry.display),
        opts.dry_run,
    );
    if home.as_os_str().is_empty() {
        return Ok(r.refuse(
            "HOME is not set.",
            "Run this from a normal terminal window.",
        ));
    }
    let mut scan = Scan::new(w.host);
    let seen = w.seen.as_ref().map(|s| s.contains(entry.id));
    let before = scan.row(entry, seen, false);
    match &before.install {
        Install::NotInstalled => {
            return Ok(r.refuse(
                &format!("{} was not found on this Mac.", entry.display),
                "Install it first, or pick another program from `tadpole launchers list`.",
            ))
        }
        Install::InsideApp(app) => {
            return Ok(r.refuse(
                &format!(
                    "{} here is a copy inside the {} app, not on your PATH, so a PATH line cannot reach it.",
                    entry.display,
                    app.file_stem().and_then(|s| s.to_str()).unwrap_or("other")
                ),
                "Set up the app instead (for the ChatGPT app: `tadpole launchers setup codex_desktop`).",
            ))
        }
        _ => {}
    }
    if !entry.supported {
        return Ok(r.refuse(
            &format!("{} was found, but Tadpole does not support it yet.", entry.display),
            "Nothing to do for now. `tadpole launchers list` shows the programs that can be set up.",
        ));
    }

    let m =
        match load(&home) {
            Ok(Some(m)) => m,
            Ok(None) => return Ok(r.refuse(
                "Tadpole is not set up on this account yet (~/.tadpole/install.json is not there).",
                "Run `tadpole setup` first: it places the Git shim this line points at.",
            )),
            Err(why) => {
                return Ok(r.refuse(
                    &format!("~/.tadpole/install.json is there but cannot be used: {why}."),
                    "Run `tadpole setup` to see what is wrong with it. Nothing is guessed.",
                ))
            }
        };
    if let Some((what, fix)) = newer_entries(&m) {
        return Ok(r.refuse(&what, &fix));
    }
    let t = match target(w, &home, &m) {
        Ok(t) => t,
        Err(NoTarget::Unsafe(why)) => return Ok(r.finish("stopped", false, &why, exit::FAILURE)),
        Err(NoTarget::UnknownShell(seen_name)) => {
            let seen_text = if seen_name.is_empty() {
                "Tadpole cannot tell which shell you use".to_string()
            } else {
                format!("your shell ({seen_name}) is not one Tadpole edits")
            };
            return Ok(r.refuse(
                &format!("{seen_text}, so it does not know which startup file to change."),
                "Pass `--shell zsh`, `--shell bash` or `--shell fish`.",
            ));
        }
        Err(NoTarget::Conflict { recorded }) => {
            let shown = home_short(&recorded, &home);
            return Ok(r.refuse(
                &format!(
                    "the PATH line Tadpole recorded is in {shown}, which is not the startup file of the shell asked for ({}). Tadpole keeps one PATH line.",
                    w.shell.as_deref().unwrap_or("unknown")
                ),
                &format!(
                    "Run it with `--shell {}` to rely on the line in {shown}, or take that line out first (`tadpole launchers undo all`, or `tadpole uninstall` if Tadpole's own setup added it) and set up again.",
                    shell_of(&recorded)
                ),
            ));
        }
    };
    let shown = home_short(&t.file, &home);
    let link = t.review["link_target"].as_str().map(PathBuf::from);
    r.line = Some((shown.clone(), t.line.clone()));
    r.needs_terminal = !t.present && link.is_some();

    let recorded = m
        .launchers
        .get(&id)
        .is_some_and(|rec| Path::new(&rec.file) == t.file && rec.line == t.line);

    // 1. The line.
    if t.present {
        r.step(
            "path-line",
            Status::AlreadyDone,
            format!("the PATH line is already in {shown}: no change to it"),
        );
    } else {
        let via = link
            .as_ref()
            .map(|l| {
                format!(
                    " ({shown} is a link to {}; the line would be added there)",
                    l.display()
                )
            })
            .unwrap_or_default();
        r.step(
            "path-line",
            Status::WouldDo,
            format!("add one line to {shown}: {}{via}", t.line),
        );
    }
    // 2. The record.
    if recorded {
        r.step(
            "record",
            Status::AlreadyDone,
            format!("{} is recorded as relying on that line", entry.display),
        );
    } else {
        r.step(
            "record",
            Status::WouldDo,
            format!(
                "record in ~/.tadpole/install.json that {} relies on that line",
                entry.display
            ),
        );
    }
    r.notes.push(needs(entry));
    r.notes.push(format!(
        "What does not change: {}, its settings, your repositories and your other apps.",
        entry.display
    ));
    r.notes.push(relaunch(entry, before.running));
    r.notes
        .push(format!("Undo any time: tadpole launchers undo {id}."));

    if t.present && recorded {
        return Ok(r.finish(
            "nothing_to_do",
            false,
            &format!("{} is already set up. Nothing was changed.", entry.display),
            exit::OK,
        ));
    }
    if !t.present && !path_line::shim_placed(&home.join(".tadpole"), &m) {
        return Ok(r.refuse(
            &format!(
                "the Git shim at {} is missing, empty or not the one setup placed, so the line that would put it first on PATH is not added (#515).",
                home_short(&home.join(".tadpole/shimbin/git"), &home)
            ),
            "Run `tadpole setup` again: it puts the shim back. Then set this program up again.",
        ));
    }
    if opts.dry_run {
        return Ok(r.finish("would_change", false, "Nothing was changed.", exit::OK));
    }

    // Consent: one question, default No. The line needs its own yes: `--add-path-line`, or the
    // answer in a terminal; a link is edited only after the terminal question.
    let line_granted = opts.add_path_line && link.is_none();
    if t.present && opts.yes && !line_granted {
        r.set(
            "record",
            Status::Skipped,
            Some(
                "To use this line for the program, confirm in a terminal or pass --add-path-line."
                    .into(),
            ),
        );
        return Ok(r.finish(
            "skipped",
            false,
            "No dependency recorded. Nothing was changed.",
            exit::OK,
        ));
    }
    if !line_granted && !t.present && (opts.yes || !interactive) {
        let how = if link.is_some() {
            format!("run `tadpole launchers setup {id}` in a terminal: {shown} is a link, so it asks first")
        } else {
            format!("run `tadpole launchers setup {id} --add-path-line`, or run it in a terminal and answer yes")
        };
        r.set(
            "path-line",
            Status::Skipped,
            Some(format!("not added. To add it, {how}.")),
        );
        r.set(
            "record",
            Status::Skipped,
            Some(format!("not recorded: {} needs the line", entry.display)),
        );
        return Ok(r.finish(
            "skipped",
            false,
            &format!("{} is not set up. Nothing was changed.", entry.display),
            exit::OK,
        ));
    }
    if !opts.yes {
        if !interactive {
            return Err(CliError::Usage(format!(
                "{}\nNothing was changed: there is no terminal to ask you, and `--yes` was not given.",
                r.text("").trim_end()
            )));
        }
        eprintln!("{}", r.text("").trim_end());
        let question = if t.present {
            format!("Set up {}? [y/N] ", entry.display)
        } else {
            format!(
                "Add this one line to {shown} and set up {}?\n  {}\n`tadpole launchers undo {id}` takes it back. [y/N] ",
                entry.display, t.line
            )
        };
        if !ask(&question)? {
            return Ok(r.finish("declined", false, "Nothing was changed.", exit::OK));
        }
    }

    // Apply, under the lock, from the record as it is now: another `launchers setup` or `undo`
    // may have run while the question was open.
    let changed_meanwhile = |mut r: Report, what: &str| {
        r.set(
            "path-line",
            Status::Skipped,
            Some("not changed: the plan changed while you were asked".into()),
        );
        r.set("record", Status::Skipped, Some("not recorded".into()));
        r.finish(
            "stopped",
            false,
            &format!("Stopped: {what} Nothing was changed. Run it again to see the new plan."),
            exit::FAILURE,
        )
    };
    let _held = match lock(&home) {
        Ok(h) => h,
        Err(why) => return Ok(changed_meanwhile(r, &why)),
    };
    let mut m = match load(&home) {
        Ok(Some(m)) => m,
        _ => {
            return Ok(changed_meanwhile(
                r,
                "~/.tadpole/install.json changed while you were asked.",
            ))
        }
    };
    if newer_entries(&m).is_some() {
        return Ok(changed_meanwhile(
            r,
            "~/.tadpole/install.json changed while you were asked.",
        ));
    }
    let now = match target(w, &home, &m) {
        Ok(now) if now.file == t.file && now.line == t.line => now,
        _ => {
            return Ok(changed_meanwhile(
                r,
                "the PATH line Tadpole would use changed while you were asked.",
            ))
        }
    };
    // The real run does what was shown, or nothing: the line is added only when the plan the
    // person agreed to added it, and a line that appeared or went away meanwhile stops the run.
    if now.review != t.review {
        return Ok(changed_meanwhile(
            r,
            &format!("the PATH line in {shown} changed while you were asked."),
        ));
    }
    probe_lock(&home);
    let before_apply = m.clone();
    let record = LauncherRecord {
        mechanism: MECHANISM.into(),
        file: t.file.display().to_string(),
        line: t.line.clone(),
        set_up_at: rfc3339_utc(w.now),
        relaunch_required: before.running && entry.wiring == Wiring::App,
    };
    if now.present {
        m.launchers.insert(id.clone(), record);
        if let Err(e) = save_checked(&home, &m) {
            let _ = before_apply.save(&manifest_path(&home));
            r.set(
                "record",
                Status::Failed,
                Some(format!(
                    "cannot write ~/.tadpole/install.json: {}",
                    plain(&e)
                )),
            );
            return Ok(r.finish(
                "stopped",
                false,
                "Stopped. Check that your home folder has room, then try again.",
                exit::FAILURE,
            ));
        }
    } else {
        if !path_line::shim_placed(&home.join(".tadpole"), &m) {
            return Ok(changed_meanwhile(
                r,
                "the Git shim is no longer the one setup placed.",
            ));
        }
        // The record first: that the line is Tadpole's and that this program relies on it, then
        // the line. An interruption between the two leaves a record without its line, which a
        // retry completes and an undo settles (the line is then simply not found); never a line
        // that no record owns.
        let staged = match now.choice.stage_line(&home, true) {
            Ok(stage) => stage,
            Err(why) => {
                r.set(
                    "path-line",
                    Status::Failed,
                    Some(format!("cannot write {shown}: {why}")),
                );
                r.set("record", Status::Skipped, Some("not recorded".into()));
                return Ok(r.finish(
                    "stopped",
                    false,
                    "Stopped. Check the file's permissions and try again.",
                    exit::FAILURE,
                ));
            }
        };
        m.path_line = Some(staged.record.clone());
        m.launchers.insert(id.clone(), record);
        if let Err(e) = save_checked(&home, &m) {
            let _ = before_apply.save(&manifest_path(&home));
            r.set(
                "path-line",
                Status::Skipped,
                Some("not added: the record of it could not be saved first".into()),
            );
            r.set(
                "record",
                Status::Failed,
                Some(format!(
                    "cannot write ~/.tadpole/install.json: {}",
                    plain(&e)
                )),
            );
            return Ok(r.finish(
                "stopped",
                false,
                "Stopped. Check that your home folder has room, then try again. Nothing was changed.",
                exit::FAILURE,
            ));
        }
        if let Err((why, published)) = staged.publish(&home) {
            // Keep the record if the rename succeeded but a later check failed.
            r.set("path-line", Status::Failed, Some(why));
            if published {
                r.set("record", Status::Done, Some("kept the undo record".into()));
                return Ok(r.finish(
                    "stopped",
                    true,
                    &format!("The startup file changed. Check it before retrying. To undo the change, run `tadpole launchers undo {id}`."),
                    exit::FAILURE,
                ));
            }
            let restored = before_apply.save(&manifest_path(&home)).is_ok();
            r.set(
                "record",
                if restored {
                    Status::Skipped
                } else {
                    Status::Failed
                },
                Some(if restored {
                    "not recorded".into()
                } else {
                    "the record could not be put back; `tadpole launchers undo` settles it".into()
                }),
            );
            return Ok(r.finish(
                "stopped",
                false,
                "Stopped. Check the file's permissions and try again.",
                exit::FAILURE,
            ));
        }
        r.set(
            "path-line",
            Status::Done,
            Some(format!("added the line to {shown}")),
        );
    }
    r.set(
        "record",
        Status::Done,
        Some(format!(
            "recorded that {} relies on the line",
            entry.display
        )),
    );

    // Read it back the way `verify` does: a fresh look at the login shell and the program.
    let mut after_scan = Scan::new(w.host);
    let after = after_scan.row(entry, seen, false);
    r.notes.push(format!(
        "Now: {}. Check again any time: tadpole launchers verify {id}.",
        after.state_text()
    ));
    let mut out = r.finish(
        "done",
        true,
        &format!("{} is set up.", entry.display),
        exit::OK,
    );
    out.json["state_after"] = json!(after.state.wire());
    Ok(out)
}

/// What an undo would do, worked out from one reading of the record. The preview and the real
/// run both come from this; the real run refuses when its plan is not the one shown.
#[derive(Debug, Clone, PartialEq, Eq)]
struct UndoPlan {
    review: Result<Option<String>, String>,
    ids: Vec<String>,
    /// The other recorded programs that rely on this same line (same file, same text).
    remaining: Vec<String>,
    /// The recorded line, when `launchers setup` added it and it is the line in question.
    ours: Option<PathLine>,
    remove_line: bool,
    /// The line in question: the recorded `path_line` when an undone program relies on it,
    /// else the line the first undone program relied on.
    file: PathBuf,
    line: String,
    /// `tadpole setup` recorded this very line (it stays for `tadpole uninstall`).
    setup_owns: bool,
    /// The line is in its file now. A record left by an interrupted setup may name a line that
    /// was never written: then only the record goes, and the words say so.
    present: bool,
}

impl UndoPlan {
    /// Whether this undo changes the shell file (the thing `--expect-line` speaks for).
    fn removes_from_file(&self) -> bool {
        self.remove_line && self.present
    }
}

fn undo_plan(home: &Path, m: &Manifest, entry: Option<&Entry>) -> Option<UndoPlan> {
    let ids: Vec<String> = match entry {
        Some(e) => m
            .launchers
            .contains_key(e.id)
            .then(|| e.id.to_string())
            .into_iter()
            .collect(),
        None => m.launchers.keys().cloned().collect(),
    };
    let first = m.launchers.get(ids.first()?)?;
    let on = |rec: &LauncherRecord, file: &str, line: &str| rec.file == file && rec.line == line;
    let recorded = m.path_line.as_ref().filter(|pl| {
        ids.iter()
            .any(|id| on(&m.launchers[id], &pl.file, &pl.line))
    });
    let (file, line) = match recorded {
        Some(pl) => (pl.file.clone(), pl.line.clone()),
        None => (first.file.clone(), first.line.clone()),
    };
    let remaining: Vec<String> = m
        .launchers
        .iter()
        .filter(|(id, rec)| !ids.contains(id) && on(rec, &file, &line))
        .map(|(id, _)| display(id).to_string())
        .collect();
    let ours = recorded.filter(|pl| pl.by_launchers).cloned();
    let review = legacy_removal(home, Path::new(&file), &line);
    let present = matches!(review, Ok(Some(_)));
    Some(UndoPlan {
        review,
        present,
        remove_line: ours.is_some() && remaining.is_empty(),
        setup_owns: recorded.is_some_and(|pl| !pl.by_launchers),
        ids,
        remaining,
        ours,
        file: PathBuf::from(file),
        line,
    })
}

/// The path-line step of a plan, in words.
fn undo_line_step(plan: &UndoPlan, line_shown: &str) -> (Status, String) {
    if !plan.remove_line && plan.review.is_err() {
        return (Status::Stays,format!("leave {line_shown} alone. Review the file manually. Only the program record changes."));
    }
    if plan.remove_line && !plan.present {
        return (
            Status::AlreadyDone,
            format!("the line Tadpole recorded for {line_shown} is not in it exactly as added: nothing there to remove, only the record goes"),
        );
    }
    if let (true, Some(pl)) = (plan.remove_line, &plan.ours) {
        return (
            Status::WouldDo,
            format!(
                "remove the one line Tadpole added to {line_shown} when it set up a program (only if it is still exactly that line){}",
                if pl.created { ", and the file itself if it was created for the line and holds nothing else" } else { "" }
            ),
        );
    }
    let n = plan.remaining.len();
    let why = if n > 0 && !plan.present {
        // The record is shared, but the file no longer has the line: "stays" would be about the
        // record only (#581).
        format!(
            "it is not in that file exactly as added now; {n} other program{} still {} it recorded: {}",
            if n == 1 { "" } else { "s" },
            if n == 1 { "has" } else { "have" },
            plan.remaining.join(", ")
        )
    } else if n > 0 {
        format!(
            "it stays because {n} other program{} still use{} it: {}",
            if n == 1 { "" } else { "s" },
            if n == 1 { "s" } else { "" },
            plan.remaining.join(", ")
        )
    } else if plan.setup_owns {
        "it stays because Tadpole's own setup added it; uninstalling Tadpole removes it".into()
    } else {
        "it stays because it was there before Tadpole set this program up".into()
    };
    (
        Status::Stays,
        format!("the PATH line in {line_shown}: {why}"),
    )
}

/// `tadpole launchers undo <name|all>`.
pub fn undo(
    w: &Wire<'_>,
    name: &str,
    opts: WireOptions,
    interactive: bool,
    ask: Ask<'_>,
) -> Result<Output, CliError> {
    let all = name == "all";
    let entry = if all { None } else { Some(find(name, true)?) };
    let title = match entry {
        Some(e) => format!("Undo the set up of {}", e.display),
        None => "Undo the set up of every program".to_string(),
    };
    let home = w.host.home();
    let mut r = Report::new("undo", Vec::new(), title, opts.dry_run);
    if home.as_os_str().is_empty() {
        return Ok(r.refuse(
            "HOME is not set.",
            "Run this from a normal terminal window.",
        ));
    }
    let nothing = |r: Report, now: &str| {
        let tail = match entry {
            Some(e) => format!(
                "{} was not set up with `tadpole launchers setup`{now}, so there is nothing to undo. Nothing was changed.",
                e.display
            ),
            None => format!("No program was set up with `tadpole launchers setup`{now}, so there is nothing to undo. Nothing was changed."),
        };
        r.finish("nothing_to_do", false, &tail, exit::OK)
    };
    let m = match load(&home) {
        Ok(Some(m)) => m,
        Ok(None) => {
            return Ok(r.finish(
                "nothing_to_do",
                false,
                "Nothing to undo: Tadpole is not set up on this account. Nothing was changed.",
                exit::OK,
            ))
        }
        Err(why) => {
            return Ok(r.refuse(
                &format!("~/.tadpole/install.json is there but cannot be used: {why}."),
                "Undo removes only what that record lists, so it will not guess. Run `tadpole setup` to see what is wrong with it.",
            ))
        }
    };
    if let Some((what, fix)) = newer_entries(&m) {
        return Ok(r.refuse(&what, &fix));
    }
    let Some(plan) = undo_plan(&home, &m, entry) else {
        return Ok(nothing(r, ""));
    };
    if plan.remove_line {
        if let Err(why) = &plan.review {
            return Ok(r.finish("stopped", false, why, exit::FAILURE));
        }
    }
    r.ids = plan.ids.clone();
    let names = |ids: &[String]| {
        ids.iter()
            .map(|id| display(id))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let line_shown = home_short(&plan.file, &home);
    r.line = Some((line_shown.clone(), plan.line.clone()));
    r.step(
        "record",
        Status::WouldDo,
        format!(
            "remove from ~/.tadpole/install.json the record that {} relies on the PATH line",
            names(&plan.ids)
        ),
    );
    let (status, detail) = undo_line_step(&plan, &line_shown);
    r.step("path-line", status, detail);
    r.notes.push(
        "What does not change: the programs themselves, their settings, your repositories and your other apps.".into(),
    );
    if plan.removes_from_file() {
        r.notes.push(
            "After this: a program that is already running keeps the shim on its PATH until it is quit and opened again. That is harmless: Git still works. Set it up again any time with `tadpole launchers setup <name>`."
                .to_string(),
        );
    }
    if opts.dry_run {
        return Ok(r.finish("would_change", false, "Nothing was changed.", exit::OK));
    }
    if !opts.yes {
        if !interactive {
            return Err(CliError::Usage(format!(
                "{}\nNothing was changed: there is no terminal to ask you, and `--yes` was not given.",
                r.text("").trim_end()
            )));
        }
        eprintln!("{}", r.text("").trim_end());
        if !ask(&format!("Undo the set up of {}? [y/N] ", names(&plan.ids)))? {
            return Ok(r.finish("declined", false, "Nothing was changed.", exit::OK));
        }
    }

    // Apply, under the lock, from the record as it is now: a `launchers setup` that ran while the
    // question was open may rely on the line, and its record must not be written over.
    let shown_plan = plan;
    let stop = |r: Report, what: &str| {
        r.finish(
            "stopped",
            false,
            &format!("Stopped: {what} Nothing was changed. Run it again to see the new plan."),
            exit::FAILURE,
        )
    };
    // `--expect-line`: the preview the person confirmed ran in another process (the app's), so
    // this run's own plan must say the same about the line, or nothing is done.
    if opts
        .expect_remove_line
        .is_some_and(|remove| remove != shown_plan.removes_from_file())
    {
        return Ok(stop(
            r,
            "what happens to the PATH line is no longer what the preview you confirmed showed.",
        ));
    }
    let _held = match lock(&home) {
        Ok(h) => h,
        Err(why) => return Ok(stop(r, &why)),
    };
    let mut m = match load(&home) {
        Ok(Some(m)) => m,
        _ => {
            return Ok(r.finish(
                "stopped",
                false,
                "Stopped: ~/.tadpole/install.json changed while you were asked. Nothing was changed. Run it again to see the new plan.",
                exit::FAILURE,
            ))
        }
    };
    // The real run does what was shown, or nothing.
    let plan = match undo_plan(&home, &m, entry) {
        Some(_) if newer_entries(&m).is_some() => {
            return Ok(stop(r, "the record changed while you were asked."))
        }
        Some(now) if now == shown_plan => now,
        _ => return Ok(stop(r, "the record changed while you were asked.")),
    };
    probe_lock(&home);

    if plan.remove_line && !plan.present {
        // A record without its line (an interrupted setup): only the record goes.
        m.path_line = None;
        m.appended = false;
        r.set(
            "path-line",
            Status::AlreadyDone,
            Some(format!(
                "the line was not in {line_shown} exactly as added: nothing there was changed. If you edited it, look for `# added by Tadpole` there"
            )),
        );
    }

    // The line first: if it cannot be taken out, the record still lists it, so a retry (or
    // `tadpole uninstall`) can.
    if let (true, Some(pl)) = (plan.removes_from_file(), plan.ours.clone()) {
        match path_line::remove_line(
            Path::new(&pl.file),
            &pl.line,
            pl.created,
            pl.added_newline.as_deref(),
        ) {
            Ok(Removal::Removed) => {
                r.set(
                    "path-line",
                    Status::Done,
                    Some(format!("removed the line from {line_shown}")),
                );
            }
            Ok(Removal::RemovedFile) => {
                r.set(
                    "path-line",
                    Status::Done,
                    Some(format!(
                        "removed the line and {line_shown}, which was created for it and held nothing else"
                    )),
                );
            }
            Ok(Removal::NotFound) => {
                r.set(
                    "path-line",
                    Status::Stays,
                    Some(format!(
                        "left {line_shown} alone: the line is no longer in it exactly as it was added. If you want it gone, look for `# added by Tadpole` there"
                    )),
                );
            }
            Err(_) => {
                r.set(
                    "path-line",
                    Status::Failed,
                    Some(format!(
                        "Tadpole could not take the line out of {line_shown}, or it is still there after trying"
                    )),
                );
                r.set(
                    "record",
                    Status::Skipped,
                    Some("kept, so a retry can finish".into()),
                );
                return Ok(r.finish(
                    "stopped",
                    false,
                    "Stopped. Nothing else was changed. Remove the line ending `# added by Tadpole` yourself, or try again.",
                    exit::FAILURE,
                ));
            }
        }
        m.path_line = None;
        m.appended = false;
    }
    for id in &plan.ids {
        m.launchers.remove(id);
    }
    if let Err(e) = m.save(&manifest_path(&home)) {
        // The record on disk is still the one before, so the same undo run again finishes.
        r.set(
            "record",
            Status::Failed,
            Some(format!(
                "cannot write ~/.tadpole/install.json: {}",
                plain(&e)
            )),
        );
        return Ok(r.finish(
            "stopped",
            plan.remove_line,
            "Stopped. Run the same undo again to finish.",
            exit::FAILURE,
        ));
    }
    r.set(
        "record",
        Status::Done,
        Some(format!("removed the record for {}", names(&plan.ids))),
    );
    Ok(r.finish("done", true, "Undone.", exit::OK))
}

/// The display name of a launcher id, or the id itself for one this build does not know.
pub fn display(id: &str) -> &str {
    catalog::find(id).map(|e| e.display).unwrap_or(id)
}

/// Whether the program is an app that reads the login shell's PATH when it opens (not a program
/// started from a terminal window). Such an app may keep the path to Git it found then (VS Code
/// does: `which git` once, then that path, #596).
pub fn is_app(id: &str) -> bool {
    catalog::find(id).is_some_and(|e| e.wiring == Wiring::App)
}

/// The catalog row for `name`. `all` is not a program here.
fn find(name: &str, allow_all_hint: bool) -> Result<&'static Entry, CliError> {
    catalog::find(name).ok_or_else(|| {
        let ids: Vec<&str> = CATALOG
            .iter()
            .filter(|e| e.supported)
            .map(|e| e.id)
            .collect();
        CliError::Usage(format!(
            "`{name}` is not a launcher Tadpole can set up. Use one of: {}{}.",
            ids.join(", "),
            if allow_all_hint { ", or `all`" } else { "" }
        ))
    })
}
