//! The text and `--json` forms of `launchers list` and `launchers verify`.
//!
//! `--json` (layout number 1; keys are only ever added):
//!
//! ```text
//! list:   { "schema": 1, "service_running": bool, "shim_dir": str,
//!           "launchers": [ Launcher ],          // supported programs; not-installed ones only with --all
//!           "found_not_supported": [ Launcher ], // installed, not offered yet (owner answer L8)
//!           "not_installed": [ id ] }
//! verify: { "schema": 1, "service_running": bool, "shim_dir": str, "launchers": [ Launcher with "tiers" ] }
//! Launcher: { "id", "name", "supported": bool, "installed": bool, "installed_as": "app"|"command"|"app_and_command"|"inside_app"|"built_in"|null,
//!             "running": bool, "state": str, "state_text": str, "relaunch_required": bool,
//!             "wired": null | { "mechanism": "path_line", "file": str, "files": [str], "unresolved": str|null, "set_up_at": str, "relaunch_required": bool },
//!                                               // what `launchers setup` recorded; null when it set nothing up
//!             "seen_within_7_days": bool|null,  // null = the service did not answer
//!             "tiers": [ { "tier": 1|2|3, "name": str, "result": "ok"|"look"|"unknown", "reason": str } ] }
//! ```
//!
//! `tiers` is on `verify` only. Nothing from a process or shell environment is in the output
//! except the folder names of the PATH entries named in a reason.

use serde_json::{json, Value};

use std::collections::BTreeMap;
use std::path::Path;

use super::{home_short, Install, Row, Scan, State, Verdict};
use crate::commands::Output;
use crate::error::exit;
use crate::setup::manifest::{records::Dependency, PATH_LINE_MECHANISM};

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

fn launcher_json(r: &Row, with_tiers: bool, wired: &Wired, home: &Path) -> Value {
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

fn header(scan: &Scan<'_>, service_running: bool) -> Value {
    json!({
        "schema": 1,
        "service_running": service_running,
        "shim_dir": scan.shim_dir().display().to_string(),
    })
}

pub fn list(
    rows: &[Row],
    scan: &Scan<'_>,
    service_running: bool,
    all: bool,
    wired: &Wired,
) -> Output {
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

    let mut doc = header(scan, service_running);
    doc["launchers"] = Value::Array(
        shown
            .iter()
            .map(|r| launcher_json(r, false, wired, &home))
            .collect(),
    );
    doc["found_not_supported"] = Value::Array(
        unsupported
            .iter()
            .map(|r| launcher_json(r, false, wired, &home))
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
    if !service_running {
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

pub fn verify(rows: &[Row], scan: &Scan<'_>, service_running: bool, wired: &Wired) -> Output {
    let home = scan.host.home();
    let mut doc = header(scan, service_running);
    doc["launchers"] = Value::Array(
        rows.iter()
            .map(|r| launcher_json(r, true, wired, &home))
            .collect(),
    );

    let mut lines = Vec::new();
    let mut look = false;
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
        lines.push(format!("  State: {}.", r.state_text()));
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
