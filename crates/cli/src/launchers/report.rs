//! The text and `--json` forms of `launchers list` and `launchers verify`.
//!
//! `--json` (layout number 1; keys are only ever added):
//!
//! ```text
//! list:   { "schema": 1, "service_running": bool, "shim_dir": str,
//!           "missed_worktrees": int|null,       // service's missed count in enrolled repositories; null = not known
//!           "launchers": [ Launcher ],          // supported programs; not-installed ones only with --all
//!           "found_not_supported": [ Launcher ], // installed, not offered yet (owner answer L8)
//!           "not_installed": [ id ],
//!           "shell_plan_version": 1 }            // the shell plan the app reviews with (#807, #868)
//! verify: { "schema": 1, "service_running": bool, "shim_dir": str, "missed_worktrees": int|null,
//!           "launchers": [ Launcher with "tiers" ] }
//! Launcher: { "id", "name", "supported": bool, "installed": bool, "installed_as": "app"|"command"|"app_and_command"|"inside_app"|"built_in"|null,
//!             "running": bool, "state": str, "state_text": str, "relaunch_required": bool,
//!             "wired": null | { "mechanism": "path_line", "file": str, "files": [str], "unresolved": str|null, "set_up_at": str, "relaunch_required": bool },
//!                                               // what `launchers setup` recorded; null when it set nothing up
//!             "seen_within_7_days": bool|null,  // null = the service did not answer. Observed creation.
//!             "configured": bool|null,          // tier 1: the login shell's PATH reaches the shim; null = not asked
//!             "process_reach": null | { "reach": "all"|"mixed"|"none"|"unreadable"|"unseen",
//!                 "inspected": int, "readable": int, "shim_first": int, "unreadable": int },
//!                                               // tier 2's counts (#766); null where no process set applies
//!             "misses_without_observed_creation": bool, // reads as set up, not seen, and missed worktrees exist
//!             "tiers": [ { "tier": 1|2|3, "name": str, "result": "ok"|"look"|"unknown", "reason": str } ] }
//! ```
//!
//! `tiers` is on `verify` only. Nothing from a process or shell environment is in the output
//! except the folder names of the PATH entries named in a reason.

use serde_json::{json, Value};

use std::collections::BTreeMap;
use std::path::Path;

use super::{home_short, Install, ProcessReach, ReachKind, Row, Scan, State, Verdict};
use crate::commands::Output;
use crate::error::exit;
use crate::setup::manifest::{records::Dependency, PATH_LINE_MECHANISM};
use crate::setup::path_line::Shell;

fn installed_as(install: &Install) -> Value {
    match install {
        Install::NotInstalled => Value::Null,
        Install::BuiltIn => json!("built_in"),
        Install::InsideApp(_) => json!("inside_app"),
        Install::Found {
            app: Some(_),
            command: Some(_),
        } => json!("app_and_command"),
        Install::Found { app: Some(_), .. } => json!("app"),
        Install::Found { .. } => json!("command"),
    }
}

/// What `launchers setup` recorded for each program, by id (empty when nothing was).
pub type Wired = BTreeMap<String, Dependency>;

/// What the service said: whether it answered, and its missed-worktree count.
#[derive(Debug, Clone, Copy)]
pub struct Service {
    pub running: bool,
    pub missed: Option<u64>,
}

fn reach_json(reach: Option<ProcessReach>) -> Value {
    match reach {
        None => Value::Null,
        Some(r) => json!({
            "reach": r.kind().word(),
            "inspected": r.inspected,
            "readable": r.readable,
            "shim_first": r.shim_first,
            "unreadable": r.unreadable(),
        }),
    }
}

/// The counts in words, for `verify`.
fn reach_text(r: &ProcessReach) -> String {
    let kind = r.kind();
    let rest = match kind {
        ReachKind::Unseen => "None of its processes that run git is running now.".to_string(),
        ReachKind::Unreadable => format!("None of {} processes could be read.", r.inspected),
        _ => {
            let mut t = format!(
                "{} of {} readable processes find the shim's git first",
                r.shim_first, r.readable
            );
            if r.other() > 0 {
                t.push_str(&format!(
                    ", {} {} another git first",
                    r.other(),
                    if r.other() == 1 { "finds" } else { "find" }
                ));
            }
            if r.unreadable() > 0 {
                t.push_str(&format!(", {} could not be read", r.unreadable()));
            }
            t.push('.');
            t
        }
    };
    format!("Process reach: {}. {rest}", kind.word())
}

/// "5 worktrees ... were" / "1 worktree ... was".
fn missed_phrase(n: u64) -> String {
    if n == 1 {
        "1 worktree in enrolled repositories was made by plain Git".to_string()
    } else {
        format!("{n} worktrees in enrolled repositories were made by plain Git")
    }
}

/// Whether a recorded PATH line exists in a shell file other than zsh's, where `launchers setup
/// --shell zsh` refuses and the shell plan is the route that works.
fn recorded_in_other_shell(scan: &Scan<'_>) -> bool {
    let home = scan.host.home();
    if home.as_os_str().is_empty() {
        return false;
    }
    let Ok(Some(m)) = crate::setup::manifest::Manifest::load(&home.join(".tadpole/install.json"))
    else {
        return false;
    };
    let zsh = Shell::Zsh.file(&home).to_string_lossy().into_owned();
    let lines = m.shell_records().lines;
    !lines.is_empty() && !lines.contains_key(&zsh)
}

/// `verify`'s lines for a program that reads as set up while misses exist that Tadpole never
/// saw it make. Names no worktree and assigns none to this program.
fn misses_note(r: &Row, missed: u64, shim: &str, shell_plan: bool) -> Vec<String> {
    let preview = if shell_plan {
        "Preview the shell plan: tadpole setup --shell-plan --shell zsh".to_string()
    } else {
        format!(
            "Preview it: tadpole launchers setup {} --shell zsh --dry-run",
            r.entry.id
        )
    };
    vec![
        format!(
            "  Set up is not the same as seen: Tadpole has not seen {} make a worktree in 7 days, and {}. Tadpole cannot tell which program made {}.",
            r.entry.display,
            missed_phrase(missed),
            if missed == 1 { "it" } else { "them" },
        ),
        format!(
            "  Check which git each shell finds: tadpole doctor --shells. In the shell that makes worktrees, `command -v git` should print {shim}/git."
        ),
        format!("  A login zsh puts /usr/bin first unless the PATH line is in ~/.zprofile. {preview}"),
        "  For the next add, put TADPOLE_GIT_SHIM_EXPLAIN=1 in front of the git command: the shim says what it decided."
            .to_string(),
    ]
}

fn wired_json(r: &Row, wired: &Wired, home: &Path) -> Value {
    match wired.get(r.entry.id) {
        None => Value::Null,
        Some(rec) => {
            let files: Vec<_> = rec
                .files
                .iter()
                .map(|f| home_short(Path::new(f), home))
                .collect();
            let unresolved = rec
                .unresolved
                .as_ref()
                .map(|(f, _)| home_short(Path::new(f), home));
            // Earlier app builds require the string field even for a set of files.
            json!({
                "mechanism": PATH_LINE_MECHANISM,
                "file": unresolved.clone().unwrap_or_else(||files.join(", ")),
                "files": files,
                "unresolved": unresolved,
                "set_up_at": rec.set_up_at,
                "relaunch_required": rec.relaunch_required,
            })
        }
    }
}

fn launcher_json(
    r: &Row,
    with_tiers: bool,
    wired: &Wired,
    home: &Path,
    missed: Option<u64>,
) -> Value {
    let mut v = json!({
        "id": r.entry.id,
        "name": r.entry.display,
        "supported": r.entry.supported,
        "installed": r.install.installed(),
        "installed_as": installed_as(&r.install),
        "running": r.running,
        "state": r.state.wire(),
        "state_text": r.state_text(),
        "relaunch_required": r.state == State::RelaunchNeeded,
        "wired": wired_json(r, wired, home),
        "seen_within_7_days": r.seen,
        "configured": r.configured,
        "process_reach": reach_json(r.reach),
        "misses_without_observed_creation": r.misses_without_observed_creation(missed),
    });
    if with_tiers {
        v["tiers"] = Value::Array(
            r.tiers
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    json!({
                        "tier": i + 1,
                        "name": t.name,
                        "result": t.verdict.word(),
                        "reason": t.reason,
                    })
                })
                .collect(),
        );
    }
    v
}

fn header(scan: &Scan<'_>, service: Service) -> Value {
    json!({
        "schema": 1,
        "service_running": service.running,
        "shim_dir": scan.shim_dir().display().to_string(),
        "missed_worktrees": service.missed,
    })
}

pub fn list(rows: &[Row], scan: &Scan<'_>, service: Service, all: bool, wired: &Wired) -> Output {
    let home = scan.host.home();
    let shown: Vec<&Row> = rows
        .iter()
        .filter(|r| r.entry.supported && (all || r.install.installed()))
        .collect();
    let unsupported: Vec<&Row> = rows
        .iter()
        .filter(|r| !r.entry.supported && r.install.installed())
        .collect();
    let absent: Vec<&Row> = rows
        .iter()
        .filter(|r| r.entry.supported && !r.install.installed())
        .collect();

    let mut doc = header(scan, service);
    doc["launchers"] = Value::Array(
        shown
            .iter()
            .map(|r| launcher_json(r, false, wired, &home, service.missed))
            .collect(),
    );
    doc["found_not_supported"] = Value::Array(
        unsupported
            .iter()
            .map(|r| launcher_json(r, false, wired, &home, service.missed))
            .collect(),
    );
    doc["shell_plan_version"] = json!(1);
    doc["not_installed"] = Value::Array(absent.iter().map(|r| json!(r.entry.id)).collect());

    let mut lines = Vec::new();
    if shown.is_empty() {
        lines.push("No supported program was found on this Mac.".to_string());
    } else {
        let name_w = shown
            .iter()
            .map(|r| r.entry.display.len())
            .max()
            .unwrap_or(0);
        let state_w = shown
            .iter()
            .map(|r| r.state_text().len())
            .max()
            .unwrap_or(0);
        lines.push(format!(
            "{:<name_w$}  {:<state_w$}  Seen by Tadpole",
            "Program", "State"
        ));
        for r in &shown {
            let seen = if r.state == State::NotInstalled {
                "-"
            } else {
                r.seen_text()
            };
            lines.push(format!(
                "{:<name_w$}  {:<state_w$}  {}",
                r.entry.display,
                r.state_text(),
                seen
            ));
        }
    }
    if !all && !absent.is_empty() {
        lines.push(format!(
            "Not installed here, so not listed: {} (use --all to list them)",
            names(&absent)
        ));
    }
    if !unsupported.is_empty() {
        lines.push(format!("Found, not supported yet: {}", names(&unsupported)));
    }
    if !service.running {
        lines.push(
            "The Tadpole service is not running, so what it has seen is not known. Nothing is shown as Working."
                .to_string(),
        );
    }
    let set_up: Vec<&str> = shown
        .iter()
        .filter(|r| wired.contains_key(r.entry.id))
        .map(|r| r.entry.display)
        .collect();
    if !set_up.is_empty() {
        lines.push(format!(
            "Set up with `tadpole launchers setup`: {}",
            set_up.join(", ")
        ));
    }
    let mixed: Vec<String> = shown
        .iter()
        .filter_map(|r| {
            let reach = r.reach.filter(|x| x.kind() == ReachKind::Mixed)?;
            Some(format!(
                "{} ({} of {} readable)",
                r.entry.display, reach.shim_first, reach.readable
            ))
        })
        .collect();
    if !mixed.is_empty() {
        lines.push(format!(
            "Some processes find another git first: {}. Check one with tadpole launchers verify <name>.",
            mixed.join(", ")
        ));
    }
    let unobserved: Vec<&str> = shown
        .iter()
        .filter(|r| r.misses_without_observed_creation(service.missed))
        .map(|r| r.entry.display)
        .collect();
    if let (false, Some(missed)) = (unobserved.is_empty(), service.missed) {
        lines.push(format!(
            "{}, and Tadpole has not seen these set-up programs make one: {}. Check: tadpole doctor --shells",
            missed_phrase(missed),
            unobserved.join(", ")
        ));
    }
    lines.push("Check one: tadpole launchers verify <name>   (names: claude_cli, claude_desktop, codex_cli, codex_desktop, ...)".to_string());
    lines.push(
        "Set one up: tadpole launchers setup <name> --dry-run   (shows what would change)"
            .to_string(),
    );
    Output::ok(doc, lines.join("\n"))
}

fn names(rows: &[&Row]) -> String {
    rows.iter()
        .map(|r| r.entry.display)
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn verify(rows: &[Row], scan: &Scan<'_>, service: Service, wired: &Wired) -> Output {
    let home = scan.host.home();
    let shim = home_short(scan.shim_dir(), &home);
    let mut doc = header(scan, service);
    doc["launchers"] = Value::Array(
        rows.iter()
            .map(|r| launcher_json(r, true, wired, &home, service.missed))
            .collect(),
    );

    let mut lines = Vec::new();
    let mut look = false;
    let shell_plan_hint = recorded_in_other_shell(scan);
    for r in rows {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(format!("{} ({})", r.entry.display, r.entry.id));
        if r.tiers.is_empty() {
            lines.push(format!("  State: {}.", r.state_text()));
            if r.state == State::UsedThroughApp {
                lines.push(
                    "  This program is a copy inside an app and is not on your PATH, so a PATH line cannot reach it. It makes worktrees through the app."
                        .to_string(),
                );
            }
            continue;
        }
        for (i, t) in r.tiers.iter().enumerate() {
            lines.push(format!(
                "  {} {:<16}  {:<7}  {}",
                i + 1,
                t.name,
                t.verdict.word(),
                t.reason
            ));
            look |= t.verdict == Verdict::Look;
        }
        if let Some(reach) = &r.reach {
            lines.push(format!("  {}", reach_text(reach)));
        }
        lines.push(format!("  State: {}.", r.state_text()));
        if let (true, Some(missed)) = (
            r.misses_without_observed_creation(service.missed),
            service.missed,
        ) {
            lines.extend(misses_note(r, missed, &shim, shell_plan_hint));
        }
    }
    lines.push(String::new());
    lines.push(format!(
        "The shim folder checked is {}. Nothing was changed.",
        home_short(scan.shim_dir(), &scan.host.home())
    ));
    let mut out = Output::ok(doc, lines.join("\n"));
    if look {
        out.code = exit::ATTENTION;
    }
    out
}
