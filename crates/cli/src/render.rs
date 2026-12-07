//! Plain-text output for people. Every function takes the daemon's JSON and returns text.
//!
//! Missing or null fields print as `unknown`, never as zero: an unmeasured number must
//! not look like a measured one.

use serde_json::Value;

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
    if let Some(volumes) = r.get("volumes").and_then(Value::as_array) {
        out.push("Volumes:".into());
        out.extend(volumes.iter().map(|v| format!("  {}", volume_line(v))));
    }
    if let Some(launchers) = r.get("launchers").and_then(Value::as_array) {
        out.push("Launchers:".into());
        out.extend(launchers.iter().map(|l| {
            format!(
                "  {}  {}",
                s(l, "launcher"),
                coverage(l.get("coverage").unwrap_or(&Value::Null))
            )
        }));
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

fn worktree_row(w: &Value) -> Vec<String> {
    let branch = match w.get("branch").and_then(Value::as_str) {
        Some(b) => b.to_string(),
        None => "(detached)".to_string(),
    };
    let space = w.get("space").cloned().unwrap_or(Value::Null);
    vec![
        branch,
        s(w, "id").to_string(),
        coverage(w.get("coverage").unwrap_or(&Value::Null)),
        s(w.get("local_changes").unwrap_or(&Value::Null), "state").to_string(),
        words(s(w.get("cleanup").unwrap_or(&Value::Null), "group")),
        bytes_field(space.get("private_bytes")),
        s(w, "path").to_string(),
    ]
}

/// Repositories, each with its worktrees. `worktrees` is every worktree of the answer.
pub fn inventory(repos: &[Value], worktrees: &[Value]) -> String {
    if repos.is_empty() {
        return "No repositories are enrolled yet. Run `treepool enroll` inside one.".into();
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
                "branch", "id", "coverage", "changes", "cleanup", "private", "path",
            ]
            .map(String::from)
            .to_vec()];
            rows.extend(mine.iter().map(|w| worktree_row(w)));
            block.extend(table(&rows).lines().map(|l| format!("  {l}")));
        }
        blocks.push(block.join("\n"));
    }
    blocks.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
}
