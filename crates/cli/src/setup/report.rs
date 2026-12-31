//! What a run prints: one line per step, as text and as JSON.
//!
//! A step that was not chosen (`--only`, `--upgrade-only`) is left out of the report, and the
//! others keep their own numbers.

use serde_json::{json, Value};

use super::step::Options;
use crate::commands::Output;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Ok,
    AlreadyDone,
    WouldDo,
    Done,
    Refused,
    Failed,
    NotChecked,
    Skipped,
}

impl Status {
    fn labels(self) -> (&'static str, &'static str) {
        match self {
            Status::Ok => ("ok", "ok"),
            Status::AlreadyDone => ("already_done", "already done"),
            Status::WouldDo => ("would_do", "would do"),
            Status::Done => ("done", "done"),
            Status::Refused => ("refused", "REFUSED"),
            Status::Failed => ("failed", "FAILED"),
            Status::NotChecked => ("not_checked", "not checked"),
            Status::Skipped => ("skipped", "skipped"),
        }
    }
}

pub(super) struct Line {
    /// The step's own number (1-based), kept when `--only` leaves other steps out of the report.
    pub(super) n: usize,
    /// Whether the report shows it (all of them, except the steps `--only` left out).
    pub(super) shown: bool,
    pub(super) id: &'static str,
    pub(super) status: Status,
    pub(super) detail: String,
    pub(super) fix: Option<String>,
    pub(super) data: Option<Value>,
}

/// The closing line when every chosen step was left out and none has work to do.
pub(super) fn skipped_tail(ids: &[&str]) -> String {
    let named: Vec<String> = ids.iter().map(|id| format!("`{id}`")).collect();
    let (what, verb) = if ids.len() == 1 {
        ("Step", "was")
    } else {
        ("Steps", "were")
    };
    format!(
        "{what} {} {verb} skipped, so it is not done. The line above says what it needs.",
        named.join(", ")
    )
}

pub(super) fn report(
    heading: &str,
    lines: &[Line],
    outcome: &str,
    opts: Options,
    changed: bool,
    tail: &str,
    code: u8,
) -> Output {
    let mut text = String::new();
    text.push_str(heading);
    text.push('\n');
    for l in lines.iter().filter(|l| l.shown) {
        let (_, word) = l.status.labels();
        text.push_str(&format!(
            "  {} {:<13} {:<13} {}\n",
            l.n, l.id, word, l.detail
        ));
        if let Some(fix) = &l.fix {
            text.push_str(&format!("{:>35}How to fix: {fix}\n", ""));
        }
    }
    if !tail.is_empty() {
        text.push_str(tail);
    }
    let steps: Vec<Value> = lines
        .iter()
        .filter(|l| l.shown)
        .map(|l| {
            let (key, _) = l.status.labels();
            let mut v = json!({"n": l.n, "id": l.id, "status": key, "detail": l.detail});
            if let Some(fix) = &l.fix {
                v["fix"] = json!(fix);
            }
            if let Some(data) = &l.data {
                v["data"] = data.clone();
            }
            v
        })
        .collect();
    Output {
        json: json!({
            "dry_run": opts.dry_run,
            "outcome": outcome,
            "changed": changed,
            "steps": steps,
        }),
        text,
        code,
    }
}
