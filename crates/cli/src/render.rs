//! Plain-text output for people. Every function takes the daemon's JSON and returns text.
//!
//! Missing or null fields print as `unknown`, never as zero: an unmeasured number must
//! not look like a measured one.

use std::collections::HashMap;

use serde_json::Value;

use crate::install_epoch::{LEGACY_REPO_TEXT, LEGACY_TEXT};

/// Decimal units, as Finder shows them.
pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = n as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{n} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// What the CLI knows about one worktree's disk use.
#[derive(Debug, PartialEq, Eq)]
pub enum SpaceView {
    /// The service sent no usable numbers (missing or null): unknown.
    Unknown,
    /// The service has not measured this worktree. It is not "0 bytes".
    NotMeasured,
    Measured {
        shared: Option<u64>,
        private: Option<u64>,
        unmeasurable_files: u64,
        unmeasurable_bound: Option<u64>,
    },
}

/// Read a worktree's `space` object. The one place the wire convention for space is decided
/// (owner decision, D3c approval item 5; no schema change):
///
/// - no object, or no shared and no private number: `Unknown`;
/// - shared, private and reclaimable all 0 AND `unmeasurable.files` 0: `NotMeasured`;
/// - anything else is measured. With `unmeasurable.files >= 1` it is only PARTLY measured:
///   the numbers are shown plus "N files could not be measured".
pub fn space_view(space: Option<&Value>) -> SpaceView {
    let Some(space) = space.filter(|v| v.is_object()) else {
        return SpaceView::Unknown;
    };
    let get = |k: &str| space.get(k).and_then(Value::as_u64);
    let (shared, private) = (get("shared_bytes"), get("private_bytes"));
    if shared.is_none() && private.is_none() {
        return SpaceView::Unknown;
    }
    let slot = space.get("unmeasurable");
    let files = slot
        .and_then(|u| u.get("files"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let bound = slot
        .and_then(|u| u.get("allocated_upper_bound_bytes"))
        .and_then(Value::as_u64);
    let all_zero = shared.unwrap_or(0) == 0
        && private.unwrap_or(0) == 0
        && get("estimated_reclaimable_bytes").unwrap_or(0) == 0;
    if all_zero && files == 0 {
        return SpaceView::NotMeasured;
    }
    SpaceView::Measured {
        shared,
        private,
        unmeasurable_files: files,
        unmeasurable_bound: bound,
    }
}

/// The shared, private and unmeasurable cells of one worktree row.
pub fn space_cells(space: Option<&Value>) -> [String; 3] {
    match space_view(space) {
        SpaceView::Unknown => ["unknown".into(), "unknown".into(), "unknown".into()],
        SpaceView::NotMeasured => [
            "not measured".into(),
            "not measured".into(),
            "not measured".into(),
        ],
        SpaceView::Measured {
            shared,
            private,
            unmeasurable_files,
            unmeasurable_bound,
        } => {
            let field = |v: Option<u64>| v.map(bytes).unwrap_or_else(|| "unknown".into());
            let unmeasurable = match (unmeasurable_files, unmeasurable_bound) {
                (0, _) => "none".to_string(),
                // A bound of 0 B beside files that could not be measured contradicts itself:
                // it only means the service has no figure, so no figure is shown.
                (n, Some(b)) if b > 0 => format!(
                    "{n} file{} could not be measured (up to {})",
                    plural(n),
                    bytes(b)
                ),
                (n, _) => format!("{n} file{} could not be measured", plural(n)),
            };
            [field(shared), field(private), unmeasurable]
        }
    }
}

fn plural(n: u64) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

pub fn bytes_field(v: Option<&Value>) -> String {
    v.and_then(Value::as_u64)
        .map(bytes)
        .unwrap_or_else(|| "unknown".into())
}

pub fn duration(seconds: u64) -> String {
    let (d, h, m) = (seconds / 86400, seconds % 86400 / 3600, seconds % 3600 / 60);
    match (d, h, m) {
        (0, 0, 0) => format!("{seconds}s"),
        (0, 0, m) => format!("{m}m"),
        (0, h, m) => format!("{h}h {m}m"),
        (d, h, _) => format!("{d}d {h}h"),
    }
}

fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("unknown")
}

fn n(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_u64)
        .map(|x| x.to_string())
        .unwrap_or_else(|| "unknown".into())
}

/// `repo_moved` becomes "repo moved".
fn words(raw: &str) -> String {
    raw.replace('_', " ")
}

/// Left-align `rows` in columns separated by two spaces.
pub fn table(rows: &[Vec<String>]) -> String {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..cols)
        .map(|c| {
            rows.iter()
                .filter_map(|r| r.get(c))
                .map(|x| x.chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    rows.iter()
        .map(|row| {
            let cells: Vec<String> = row
                .iter()
                .enumerate()
                .map(|(i, cell)| {
                    if i + 1 == row.len() {
                        cell.clone()
                    } else {
                        format!("{cell:<w$}", w = widths[i])
                    }
                })
                .collect();
            cells.join("  ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn coverage(c: &Value) -> String {
    match c.get("reason").and_then(Value::as_str) {
        Some(reason) => format!("{} ({})", s(c, "state"), words(reason)),
        None => s(c, "state").to_string(),
    }
}

/// One launcher row. The wire says `missed`; the person is told what that means: Tadpole has
/// not seen this program make a worktree through the shim in the last 7 days (owner answer
/// L5, 2026-12-09). It does not say the program bypasses Tadpole.
fn launcher_line(l: &Value) -> String {
    let c = l.get("coverage").unwrap_or(&Value::Null);
    let state = if s(c, "state") == "missed" {
        "not seen in 7 days".to_string()
    } else {
        coverage(c)
    };
    format!("  {}  {state}", s(l, "launcher"))
}

pub fn volume_line(v: &Value) -> String {
    let apfs = match v.get("apfs").and_then(Value::as_bool) {
        Some(true) => "APFS",
        Some(false) => "not APFS",
        None => "format unknown",
    };
    if v.get("online").and_then(Value::as_bool) == Some(true) {
        format!(
            "{}  online, {apfs}, {} free",
            s(v, "mount_path"),
            bytes_field(v.get("free_bytes"))
        )
    } else {
        format!("{}  offline", s(v, "mount_path"))
    }
}

pub fn attention_line(a: &Value) -> String {
    let mut parts = vec![words(s(a, "kind"))];
    for (key, label) in [
        ("repo_id", "repository"),
        ("worktree_id", "worktree"),
        ("volume_id", "volume"),
    ] {
        if let Some(id) = a.get(key).and_then(Value::as_str) {
            parts.push(format!("{label} {id}"));
        }
    }
    parts.join(", ")
}

/// One line per attention item for people: the worktree as its branch (or "detached HEAD") and
/// path, the repository by name, so the reader can tell which. An id the lists do not hold is
/// shown as the id.
pub fn attention_lines(items: &[Value], repos: &[Value], worktrees: &[Value]) -> Vec<String> {
    let find = |list: &[Value], id: &str| list.iter().find(|x| s(x, "id") == id).cloned();
    items
        .iter()
        .map(|a| {
            let mut line = words(s(a, "kind"));
            if let Some(id) = a.get("worktree_id").and_then(Value::as_str) {
                match find(worktrees, id) {
                    Some(w) => {
                        let what = match w.get("branch").and_then(Value::as_str) {
                            Some(b) => format!("branch {b}"),
                            None => "detached HEAD".into(),
                        };
                        line.push_str(&format!(": {what} at {}", s(&w, "path")));
                    }
                    None => line.push_str(&format!(": worktree {id}")),
                }
            }
            if let Some(id) = a.get("repo_id").and_then(Value::as_str) {
                match find(repos, id) {
                    Some(r) => line.push_str(&format!(" (repository {})", s(&r, "display_name"))),
                    None => line.push_str(&format!(" (repository {id})")),
                }
            }
            if let Some(id) = a.get("volume_id").and_then(Value::as_str) {
                line.push_str(&format!(" (volume {id})"));
            }
            line
        })
        .collect()
}

pub fn status(r: &Value) -> String {
    let daemon = r.get("daemon").cloned().unwrap_or(Value::Null);
    let uptime = daemon
        .get("uptime_seconds")
        .and_then(Value::as_u64)
        .map(duration)
        .unwrap_or_else(|| "unknown".into());
    let registry = r.get("registry").cloned().unwrap_or(Value::Null);
    let counts = r.get("counts").cloned().unwrap_or(Value::Null);
    let mut out = vec![
        format!(
            "Tadpole service {} (process {}), running for {uptime}",
            s(&daemon, "version"),
            n(&daemon, "pid")
        ),
        format!("Socket: {}", s(r, "socket_path")),
        format!(
            "Registry: {} (schema {})",
            s(&registry, "state"),
            n(&registry, "schema_version")
        ),
        format!(
            "Repositories: {}. Worktrees: {} (managed {}, pending {}, missed {}, unmanaged {}, unknown {})",
            n(&counts, "repos"),
            n(&counts, "worktrees"),
            n(&counts, "managed"),
            n(&counts, "pending"),
            n(&counts, "missed"),
            n(&counts, "unmanaged"),
            n(&counts, "unknown"),
        ),
    ];
    if counts.get("unmanaged").and_then(Value::as_u64).unwrap_or(0) > 0 {
        out.push(
            "  unmanaged = not Tadpole's to manage: a main checkout, a paused repository, or a worktree made before Tadpole was installed or before its repository was added. `tadpole inventory` says which."
            .into(),
        );
    }
    if let Some(volumes) = r.get("volumes").and_then(Value::as_array) {
        out.push("Volumes:".into());
        out.extend(volumes.iter().map(|v| format!("  {}", volume_line(v))));
    }
    if let Some(launchers) = r.get("launchers").and_then(Value::as_array) {
        out.push("Launchers:".into());
        out.extend(launchers.iter().map(launcher_line));
    }
    match r.get("attention").and_then(Value::as_array) {
        Some(items) if !items.is_empty() => {
            out.push("Needs attention:".into());
            out.extend(items.iter().map(|a| format!("  - {}", attention_line(a))));
        }
        _ => out.push("Nothing needs attention.".into()),
    }
    out.join("\n")
}

/// The `tadpole coverage` report: which launchers Tadpole saw, how worktrees are covered,
/// and what it handed to plain Git and why.
pub fn coverage_report(r: &Value) -> String {
    let counts = r.get("counts").cloned().unwrap_or(Value::Null);
    let mut out = vec![
        "Worktrees by coverage:".to_string(),
        format!(
            "  managed {}   pending {}   missed {}   unmanaged {}   unknown {}",
            n(&counts, "managed"),
            n(&counts, "pending"),
            n(&counts, "missed"),
            n(&counts, "unmanaged"),
            n(&counts, "unknown"),
        ),
        "  managed: Tadpole made it. missed: made by plain Git in an enrolled repository (the shim was not in the way).".to_string(),
        "  unmanaged: not Tadpole's to manage (the main checkout, a paused repository, a worktree created before Tadpole was installed or before its repository was added). unknown: not checked yet.".to_string(),
        String::new(),
    ];
    match r.get("launchers").and_then(Value::as_array) {
        Some(l) if !l.is_empty() => {
            out.push("Launchers (who ran `git worktree add`):".into());
            out.extend(l.iter().map(launcher_line));
            out.push(
                "  A launcher reads `not seen in 7 days` until Tadpole sees it use the shim. `tadpole launchers list` says which programs are installed."
                    .into(),
            );
        }
        _ => out.push(
            "Launchers: none reported. This service has not seen which program ran a create yet."
                .into(),
        ),
    }
    out.push(String::new());
    match r.get("delegations").and_then(Value::as_array) {
        Some(d) if !d.is_empty() => {
            out.push("Handed to plain Git, by reason (recent window):".into());
            let mut rows = Vec::new();
            for x in d {
                rows.push(vec![
                    n(x, "count"),
                    words(s(x, "reason")),
                    format!("repository {}", s(x, "repo_id")),
                ]);
            }
            out.extend(table(&rows).lines().map(|l| format!("  {l}")));
        }
        _ => out.push("Handed to plain Git: nothing recorded.".into()),
    }
    let missed: Vec<String> = r
        .get("attention")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|x| s(x, "kind") == "missed_coverage")
                .map(attention_line)
                .collect()
        })
        .unwrap_or_default();
    out.push(String::new());
    if missed.is_empty() {
        out.push("No missed worktree needs attention.".into());
    } else {
        out.push("Missed worktrees:".into());
        out.extend(missed.iter().map(|m| format!("  - {m}")));
        out.push(
            "  Missed means plain Git made it. Either the shim directory was not first on PATH (`tadpole doctor` checks),\n  or the request used a form Tadpole leaves to Git, for example -q or --lock. Run the command with\n  TADPOLE_GIT_SHIM_EXPLAIN=1 and the shim prints which.".into(),
        );
    }
    out.join("\n")
}

pub fn repo_line(r: &Value) -> String {
    let counts = r.get("counts").cloned().unwrap_or(Value::Null);
    format!(
        "{} ({}): {}, {}, {} worktrees ({} managed, {} pending, {} missed, {} unmanaged, {} unknown)",
        s(r, "display_name"),
        s(r, "id"),
        s(r, "management"),
        words(s(r, "availability")),
        n(&counts, "worktrees"),
        n(&counts, "managed"),
        n(&counts, "pending"),
        n(&counts, "missed"),
        n(&counts, "unmanaged"),
        n(&counts, "unknown"),
    )
}

/// What a worktree row says when its directory is gone.
const GONE_TEXT: &str = "no longer on disk";

fn worktree_row(w: &Value, legacy: &HashMap<String, &'static str>) -> Vec<String> {
    let branch = match w.get("branch").and_then(Value::as_str) {
        Some(b) => b.to_string(),
        None => "(detached)".to_string(),
    };
    let [shared, private, unmeasurable] = space_cells(w.get("space"));
    vec![
        branch,
        s(w, "id").to_string(),
        {
            let c = coverage(w.get("coverage").unwrap_or(&Value::Null));
            match legacy.get(s(w, "id")) {
                Some(why) => format!("{c} ({why})"),
                // The service reports a deleted directory as not missed; say why.
                None if s(w, "presence") == "missing" => format!("{c} ({GONE_TEXT})"),
                None => c,
            }
        },
        s(w.get("local_changes").unwrap_or(&Value::Null), "state").to_string(),
        words(s(w.get("cleanup").unwrap_or(&Value::Null), "group")),
        shared,
        private,
        unmeasurable,
        s(w, "path").to_string(),
    ]
}

/// Repositories, each with its worktrees. `worktrees` is every worktree of the answer.
/// `legacy` maps the id of each unmanaged worktree created before its repository's cutoff
/// (the install, or the day the repository was added) to the words that say which.
pub fn inventory(
    repos: &[Value],
    worktrees: &[Value],
    legacy: &HashMap<String, &'static str>,
) -> String {
    if repos.is_empty() {
        return "No repositories are enrolled yet. Run `tadpole enroll` inside one.".into();
    }
    let mut blocks = Vec::new();
    for repo in repos {
        let id = s(repo, "id");
        let mut block = vec![repo_line(repo), format!("  {}", s(repo, "primary_path"))];
        let mine: Vec<&Value> = worktrees.iter().filter(|w| s(w, "repo_id") == id).collect();
        if mine.is_empty() {
            block.push("  (no worktrees listed)".into());
        } else {
            let mut rows = vec![[
                "branch",
                "id",
                "coverage",
                "changes",
                "cleanup",
                "shared",
                "private",
                "unmeasurable",
                "path",
            ]
            .map(String::from)
            .to_vec()];
            rows.extend(mine.iter().map(|w| worktree_row(w, legacy)));
            block.extend(table(&rows).lines().map(|l| format!("  {l}")));
            let has = |why: &str| mine.iter().any(|w| legacy.get(s(w, "id")) == Some(&why));
            if has(LEGACY_TEXT) {
                block.push(format!(
                    "  \"{LEGACY_TEXT}\": plain Git made it before this Mac had Tadpole. Tadpole does not manage it, does not\n  count it as missed or as needing attention, and still lists it. Removing it follows the usual checks."
                ));
            }
            if has(LEGACY_REPO_TEXT) {
                block.push(format!(
                    "  \"{LEGACY_REPO_TEXT}\": it was there before Tadpole began managing this repository. Tadpole does not\n  manage it, does not count it as missed or as needing attention, and still lists it. Removing it follows the usual checks."
                ));
            }
            if mine.iter().any(|w| s(w, "presence") == "missing") {
                block.push(format!(
                    "  \"{GONE_TEXT}\": the directory was deleted outside Git. Tadpole does not count it as missed or as needing\n  attention. `git worktree prune` clears Git's record of it."
                ));
            }
            if mine
                .iter()
                .any(|w| space_view(w.get("space")) == SpaceView::NotMeasured)
            {
                block.push(
                    "  \"not measured\" means Tadpole has not measured that worktree's disk use. It is not 0 bytes.\n  `tadpole-demo` measures the savings on a disposable copy."
                        .into(),
                );
            }
        }
        blocks.push(block.join("\n"));
    }
    blocks.join("\n\n")
}

/// `tadpole settings`: the app settings, every repository's own override and, for one
/// repository, what applies to it and why.
pub fn settings(result: &Value, repo: Option<&Value>) -> String {
    let app = result.get("app").cloned().unwrap_or(Value::Null);
    let yes_no = |v: Option<bool>| match v {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    };
    let days = |v: Option<&Value>| {
        v.and_then(Value::as_u64)
            .map_or("unknown".to_string(), |d| format!("{d} day{}", plural(d)))
    };
    let notes = app.get("notifications").cloned().unwrap_or(Value::Null);
    let mut lines = vec![
        "App settings".to_string(),
        format!("  inactivity: {}", days(app.get("inactivity_days"))),
        format!(
            "  launch at login: {}",
            yes_no(app.get("launch_at_login").and_then(Value::as_bool))
        ),
        format!(
            "  notifications: attention {}, cleanup {}",
            yes_no(notes.get("attention").and_then(Value::as_bool)),
            yes_no(notes.get("cleanup").and_then(Value::as_bool))
        ),
        format!(
            "  low space: {}",
            words(s(app.get("low_space").unwrap_or(&Value::Null), "mode"))
        ),
    ];
    let overrides = result
        .get("repo_overrides")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !overrides.is_empty() {
        lines.push("Repository overrides".into());
        for o in &overrides {
            let mut parts = Vec::new();
            if let Some(d) = o.get("inactivity_days").filter(|v| !v.is_null()) {
                parts.push(days(Some(d)));
            }
            if let Some(m) = o.get("merge_target").and_then(Value::as_str) {
                parts.push(format!("merge target {m}"));
            }
            lines.push(format!("  {}: {}", s(o, "repo_id"), parts.join(", ")));
        }
    }
    if let Some(repo) = repo {
        let resolved = result.get("resolved").cloned().unwrap_or(Value::Null);
        let inact = resolved
            .get("inactivity_days")
            .cloned()
            .unwrap_or(Value::Null);
        lines.push(format!(
            "Settings for {} ({})",
            s(repo, "display_name"),
            s(repo, "id")
        ));
        let own = inact.get("repo_override").filter(|v| !v.is_null());
        lines.push(format!(
            "  inactivity applies: {} ({})",
            days(inact.get("effective")),
            if own.is_some() {
                format!(
                    "this repository's own setting; the app default is {}",
                    days(inact.get("app_default"))
                )
            } else {
                "the app default".to_string()
            }
        ));
        if let Some(m) = resolved
            .get("merge_target")
            .and_then(|m| m.get("effective"))
            .and_then(Value::as_str)
        {
            lines.push(format!("  merge target applies: {m}"));
        }
    }
    lines.join("\n")
}

/// What removing a worktree could free, from its `space` object, or why that is not known.
fn could_free_cell(w: &Value) -> String {
    match space_view(w.get("space")) {
        SpaceView::Unknown => "unknown".into(),
        SpaceView::NotMeasured => "not measured".into(),
        SpaceView::Measured { .. } => bytes_field(
            w.get("space")
                .and_then(|v| v.get("estimated_reclaimable_bytes")),
        ),
    }
}

/// The candidates `cleanup.candidates` offered, one row each.
pub fn cleanup_list(candidates: &[Value]) -> String {
    if candidates.is_empty() {
        return "No worktrees are candidates for cleanup.".into();
    }
    let mut rows = vec![["id", "branch", "group", "why", "could free", "path"]
        .map(String::from)
        .to_vec()];
    for c in candidates {
        let w = c.get("worktree").unwrap_or(&Value::Null);
        let cleanup = w.get("cleanup").unwrap_or(&Value::Null);
        let why = cleanup
            .get("reasons")
            .and_then(Value::as_array)
            .map(|r| {
                r.iter()
                    .filter_map(Value::as_str)
                    .map(words)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let group = words(s(cleanup, "group"));
        rows.push(vec![
            s(w, "id").to_string(),
            w.get("branch")
                .and_then(Value::as_str)
                .unwrap_or("(detached)")
                .to_string(),
            if c.get("selectable").and_then(Value::as_bool) == Some(true) {
                group
            } else {
                format!("{group} (not selectable)")
            },
            why,
            could_free_cell(w),
            s(w, "path").to_string(),
        ]);
    }
    table(&rows)
}

fn removal_lines(list: Option<&Value>, mark: &str) -> Vec<String> {
    list.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|r| {
                    let reason = r
                        .get("reason")
                        .and_then(Value::as_str)
                        .map(|x| format!(" ({})", words(x)))
                        .unwrap_or_default();
                    format!("  {mark} {}  {}{reason}", s(r, "worktree_id"), s(r, "path"))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// What a dry run `cleanup.remove` says it would do.
pub fn cleanup_preview(answer: &Value) -> String {
    let removed = answer
        .get("removed")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let mut lines = vec![format!(
        "A dry run would remove {removed} worktree{}, freeing about {} (an estimate):",
        if removed == 1 { "" } else { "s" },
        bytes_field(answer.get("combined_estimate_bytes"))
    )];
    lines.extend(removal_lines(answer.get("removed"), "remove"));
    let skipped = removal_lines(answer.get("skipped"), "skip  ");
    if !skipped.is_empty() {
        lines.push("It would skip, and leave alone:".into());
        lines.extend(skipped);
    }
    let failed = removal_lines(answer.get("failed"), "fail  ");
    if !failed.is_empty() {
        lines.push("It could not check:".into());
        lines.extend(failed);
    }
    lines.join("\n")
}

/// What the real `cleanup.remove` did.
pub fn cleanup_result(answer: &Value) -> String {
    let count = |k: &str| answer.get(k).and_then(Value::as_array).map_or(0, Vec::len);
    let removed = count("removed");
    let mut lines = vec![format!(
        "Removed {removed} worktree{}; branches were left in place. Measured freed: {} (the estimate was {}).",
        if removed == 1 { "" } else { "s" },
        bytes_field(answer.get("measured_reclaimed_bytes")),
        bytes_field(answer.get("combined_estimate_bytes"))
    )];
    lines.extend(removal_lines(answer.get("removed"), "removed"));
    let skipped = removal_lines(answer.get("skipped"), "skipped");
    if !skipped.is_empty() {
        lines.push("Left alone (nothing was deleted for these):".into());
        lines.extend(skipped);
    }
    let failed = removal_lines(answer.get("failed"), "failed ");
    if !failed.is_empty() {
        lines.push("Failed:".into());
        lines.extend(failed);
    }
    lines.join("\n")
}

/// The estimate of what removing every linked worktree of `repo_id` could free: the sum over
/// the ones that were measured, and how many could not be counted. The main checkout is
/// never part of it.
pub fn could_free(worktrees: &[Value], repo_id: &str) -> (u64, usize) {
    let mut total = 0u64;
    let mut uncounted = 0usize;
    for w in worktrees
        .iter()
        .filter(|w| s(w, "repo_id") == repo_id && s(w, "kind") != "main")
    {
        match space_view(w.get("space")) {
            SpaceView::Measured { .. } => {
                total = total.saturating_add(
                    w.get("space")
                        .and_then(|v| v.get("estimated_reclaimable_bytes"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                );
            }
            _ => uncounted += 1,
        }
    }
    (total, uncounted)
}

/// `tadpole space`: per repository, each worktree's private and shared bytes and what
/// removing it could free, plus the estimate for all of its linked worktrees together.
pub fn space_report(repos: &[Value], worktrees: &[Value]) -> String {
    if repos.is_empty() {
        return "No repositories are enrolled yet. Run `tadpole enroll` inside one.".into();
    }
    let mut blocks = Vec::new();
    for repo in repos {
        let id = s(repo, "id");
        let mut block = vec![repo_line(repo)];
        let mine: Vec<&Value> = worktrees.iter().filter(|w| s(w, "repo_id") == id).collect();
        if mine.is_empty() {
            block.push("  (no worktrees listed)".into());
        } else {
            let mut rows = vec![[
                "branch",
                "id",
                "private",
                "shared",
                "could free",
                "unmeasurable",
            ]
            .map(String::from)
            .to_vec()];
            for w in &mine {
                let [shared, private, unmeasurable] = space_cells(w.get("space"));
                rows.push(vec![
                    w.get("branch")
                        .and_then(Value::as_str)
                        .unwrap_or("(detached)")
                        .to_string(),
                    s(w, "id").to_string(),
                    private,
                    shared,
                    could_free_cell(w),
                    unmeasurable,
                ]);
            }
            block.extend(table(&rows).lines().map(|l| format!("  {l}")));
            let (total, uncounted) = could_free(worktrees, id);
            block.push(format!(
                "  Removing every linked worktree listed here could free about {} (an estimate; the main checkout is not counted).",
                bytes(total)
            ));
            if uncounted > 0 {
                block.push(format!(
                    "  {uncounted} worktree{} could not be counted (not measured yet or unknown); the estimate leaves {} out. Run this again in a moment.",
                    plural(uncounted as u64),
                    if uncounted == 1 { "it" } else { "them" }
                ));
            }
        }
        blocks.push(block.join("\n"));
    }
    blocks.join("\n\n")
}

/// What a dry run of `worktrees.remove` shows about one worktree.
pub fn remove_preview(path: &str, preview: &Value) -> String {
    let local = preview.get("local_data").cloned().unwrap_or(Value::Null);
    let count = |k: &str| {
        local
            .get(k)
            .and_then(Value::as_u64)
            .map_or("unknown".to_string(), |n| n.to_string())
    };
    format!(
        "Removing {path}\n  staged files: {}, unstaged: {}, untracked: {}, ignored: {}\n  commits at risk: {}\n  could free about {} (an estimate)",
        count("staged_files"),
        count("unstaged_files"),
        count("untracked_files"),
        count("ignored_files"),
        preview
            .get("commits_at_risk")
            .and_then(Value::as_u64)
            .map_or("unknown".to_string(), |n| n.to_string()),
        bytes_field(preview.get("estimated_reclaimable_bytes")),
    )
}

/// What the real `worktrees.remove` did.
pub fn remove_result(path: &str, result: &Value) -> String {
    match s(result, "status") {
        "removed" => format!(
            "Removed {path}. The branch was left in place. Measured freed: {}.",
            bytes_field(result.get("measured_reclaimed_bytes"))
        ),
        "" => "The service did not say what happened. Nothing was removed as far as this command knows; check `tadpole inventory`.".to_string(),
        // Git did not plainly refuse: it may have stopped part-way (issue #528), so this
        // never says "Nothing was removed".
        "failed" if s(result, "reason") != "git_refused" => format!(
            "The removal did not finish ({}). Git may have deleted part of it. Look in {path} \
             and run `git worktree list` in the repository before you try again.",
            words(match s(result, "reason") {
                "" => "failed",
                r => r,
            })
        ),
        status => format!(
            "Nothing was removed ({status}{}).",
            result
                .get("reason")
                .and_then(Value::as_str)
                .map(|r| format!(": {}", words(r)))
                .unwrap_or_default()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn inventory_says_plainly_which_unmanaged_worktrees_predate_the_install() {
        let repos = [
            json!({"id": "repo_1", "display_name": "acme", "management": "enabled",
            "availability": "available", "primary_path": "/r", "counts": {}}),
        ];
        let wt = |id: &str, state: &str| {
            json!({"id": id, "repo_id": "repo_1", "branch": id, "path": format!("/w/{id}"),
                "coverage": {"state": state, "reason": null}})
        };
        let worktrees = [
            wt("old", "unmanaged"),
            wt("main", "unmanaged"),
            wt("new", "missed"),
        ];
        let legacy: HashMap<String, &'static str> = [("old".to_string(), LEGACY_TEXT)].into();
        let text = inventory(&repos, &worktrees, &legacy);
        let line = |id: &str| {
            text.lines()
                .find(|l| l.contains(&format!("/w/{id}")))
                .unwrap()
                .to_owned()
        };
        assert!(
            line("old").contains("unmanaged (created before Tadpole was installed)"),
            "{text}"
        );
        assert!(!line("main").contains("created before"), "{text}");
        assert!(!line("new").contains("created before"), "{text}");
        // Nothing legacy: no explanation block, and the plain word stays.
        let plain = inventory(&repos, &worktrees, &HashMap::new());
        assert!(!plain.contains("created before"), "{plain}");
    }

    #[test]
    fn inventory_tells_a_repository_cutoff_from_an_install_cutoff() {
        let repos = [
            json!({"id": "repo_1", "display_name": "acme", "management": "enabled",
            "availability": "available", "primary_path": "/r", "counts": {}}),
        ];
        let wt = |id: &str| {
            json!({"id": id, "repo_id": "repo_1", "branch": id, "path": format!("/w/{id}"),
                "coverage": {"state": "unmanaged", "reason": null}})
        };
        let legacy: HashMap<String, &'static str> = [
            ("a".to_string(), LEGACY_TEXT),
            ("b".to_string(), LEGACY_REPO_TEXT),
        ]
        .into();
        let text = inventory(&repos, &[wt("a"), wt("b")], &legacy);
        let line = |id: &str| {
            text.lines()
                .find(|l| l.contains(&format!("/w/{id}")))
                .unwrap()
                .to_owned()
        };
        assert!(
            line("a").contains("unmanaged (created before Tadpole was installed)"),
            "{text}"
        );
        assert!(
            line("b").contains("unmanaged (created before this repository was added to Tadpole)"),
            "{text}"
        );
    }

    #[test]
    fn status_and_coverage_explain_unmanaged_in_words() {
        let r = json!({"daemon": {"version": "0", "pid": 1}, "uptime_seconds": 5,
            "counts": {"repos": 1, "worktrees": 3, "unmanaged": 2}});
        assert!(status(&r).contains("made before Tadpole was installed"));
        let none = json!({"daemon": {"version": "0", "pid": 1}, "uptime_seconds": 5,
            "counts": {"repos": 1, "worktrees": 3, "unmanaged": 0}});
        assert!(!status(&none).contains("created before"));
        assert!(coverage_report(&r).contains("created before Tadpole was installed"));
    }

    #[test]
    fn bytes_use_decimal_units() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(999), "999 B");
        assert_eq!(bytes(48_000_000), "48.0 MB");
        assert_eq!(bytes(182_400_000_000), "182.4 GB");
    }

    #[test]
    fn missing_bytes_are_unknown_not_zero() {
        assert_eq!(bytes_field(None), "unknown");
        assert_eq!(bytes_field(Some(&Value::Null)), "unknown");
        assert_eq!(bytes_field(Some(&json!(0))), "0 B");
    }

    #[test]
    fn durations_are_short() {
        assert_eq!(duration(5), "5s");
        assert_eq!(duration(23400), "6h 30m");
        assert_eq!(duration(200_000), "2d 7h");
    }

    #[test]
    fn table_aligns_all_but_last_column() {
        let t = table(&[
            vec!["a".into(), "long".into(), "x".into()],
            vec!["bbb".into(), "c".into(), "y".into()],
        ]);
        assert_eq!(t, "a    long  x\nbbb  c     y");
    }

    #[test]
    fn coverage_shows_the_pending_reason() {
        assert_eq!(
            coverage(&json!({"state": "pending", "reason": "busy_process"})),
            "pending (busy process)"
        );
        assert_eq!(
            coverage(&json!({"state": "managed", "reason": null})),
            "managed"
        );
    }

    #[test]
    fn unmeasured_space_is_never_zero_bytes() {
        let zero = json!({"shared_bytes": 0, "private_bytes": 0, "estimated_reclaimable_bytes": 0,
            "unmeasurable": {"files": 0, "allocated_upper_bound_bytes": 0}});
        assert_eq!(
            space_cells(Some(&zero)),
            ["not measured"; 3].map(String::from)
        );
        assert_eq!(space_cells(None), ["unknown"; 3].map(String::from));
        assert_eq!(
            space_cells(Some(&json!({"shared_bytes": null, "private_bytes": null}))),
            ["unknown"; 3].map(String::from)
        );
    }

    #[test]
    fn measured_space_shows_the_unmeasurable_slot() {
        let some = json!({"shared_bytes": 2_100_000_000u64, "private_bytes": 48_000_000,
            "estimated_reclaimable_bytes": 48_000_000,
            "unmeasurable": {"files": 3, "allocated_upper_bound_bytes": 12_000}});
        assert_eq!(
            space_cells(Some(&some)),
            [
                "2.1 GB",
                "48.0 MB",
                "3 files could not be measured (up to 12.0 KB)"
            ]
            .map(String::from)
        );
        let none = json!({"shared_bytes": 0, "private_bytes": 2_400_000_000u64,
            "estimated_reclaimable_bytes": 0,
            "unmeasurable": {"files": 0, "allocated_upper_bound_bytes": 0}});
        // A measured zero (nothing shared) is a real zero when something else was measured.
        assert_eq!(
            space_cells(Some(&none)),
            ["0 B", "2.4 GB", "none"].map(String::from)
        );
    }

    #[test]
    fn attention_names_the_worktree_by_branch_and_path() {
        let repos = [json!({"id": "repo_1", "display_name": "acme"})];
        let worktrees = [
            json!({"id": "wt_1", "branch": "feature", "path": "/w/feature"}),
            json!({"id": "wt_2", "branch": null, "path": "/w/detached"}),
        ];
        let items = [
            json!({"kind": "missed_coverage", "repo_id": "repo_1", "worktree_id": "wt_1", "volume_id": null}),
            json!({"kind": "missed_coverage", "repo_id": "repo_1", "worktree_id": "wt_2", "volume_id": null}),
            json!({"kind": "missed_coverage", "repo_id": "repo_9", "worktree_id": "wt_9", "volume_id": null}),
            json!({"kind": "repo_moved", "repo_id": "repo_1", "worktree_id": null, "volume_id": null}),
        ];
        assert_eq!(
            attention_lines(&items, &repos, &worktrees),
            [
                "missed coverage: branch feature at /w/feature (repository acme)",
                "missed coverage: detached HEAD at /w/detached (repository acme)",
                "missed coverage: worktree wt_9 (repository repo_9)",
                "repo moved (repository acme)",
            ]
            .map(String::from)
        );
    }

    #[test]
    fn the_wire_convention_for_space() {
        let space = |shared: u64, private: u64, reclaim: u64, files: u64| {
            json!({"shared_bytes": shared, "private_bytes": private,
                   "estimated_reclaimable_bytes": reclaim,
                   "unmeasurable": {"files": files, "allocated_upper_bound_bytes": 0}})
        };
        // All three zero and no unmeasurable files: not measured.
        assert_eq!(space_view(Some(&space(0, 0, 0, 0))), SpaceView::NotMeasured);
        // Any real number makes it measured, even when the others are zero.
        for s in [space(1, 0, 0, 0), space(0, 1, 0, 0), space(0, 0, 1, 0)] {
            assert!(
                matches!(space_view(Some(&s)), SpaceView::Measured { .. }),
                "{s}"
            );
        }
        // Unmeasurable files make it partly measured, even with all-zero numbers.
        let partly = space_view(Some(&space(0, 0, 0, 2)));
        assert!(
            matches!(
                partly,
                SpaceView::Measured {
                    unmeasurable_files: 2,
                    ..
                }
            ),
            "{partly:?}"
        );
        let cells = space_cells(Some(&space(5_000, 0, 0, 1)));
        // A zero upper bound is no figure: never "could not be measured (up to 0 B)".
        assert_eq!(cells[2], "1 file could not be measured");
        // Missing or null: unknown.
        assert_eq!(space_view(None), SpaceView::Unknown);
        assert_eq!(
            space_view(Some(&json!({"shared_bytes": null, "private_bytes": null}))),
            SpaceView::Unknown
        );
    }

    /// Issue #528: a `failed` removal that Git did not plainly refuse may have deleted part
    /// of the worktree. The line must not say "Nothing was removed".
    #[test]
    fn a_failed_removal_that_git_did_not_refuse_never_says_nothing_was_removed() {
        let r = remove_result("/w/x", &json!({"status": "failed", "reason": "error"}));
        assert!(!r.contains("Nothing was removed"), "{r}");
        assert!(r.contains("may have deleted part of it"), "{r}");
        assert!(r.contains("/w/x") && r.contains("git worktree list"), "{r}");
        // Git refusing (it still lists the worktree, and did not start deleting) and a
        // skip keep their wording.
        let refused = remove_result(
            "/w/x",
            &json!({"status": "failed", "reason": "git_refused"}),
        );
        assert_eq!(refused, "Nothing was removed (failed: git refused).");
        let skipped = remove_result("/w/x", &json!({"status": "skipped", "reason": "busy"}));
        assert_eq!(skipped, "Nothing was removed (skipped: busy).");
    }
}
