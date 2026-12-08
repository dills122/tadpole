//! The install date and each repository's "managed since", for the text only.
//!
//! The wire cannot carry them (`Repo` and `diagnostics.status` are closed objects) and the
//! CLI does not open the registry, so the service writes a read-only copy, `epochs.json`,
//! beside the socket (`crates/daemon/src/install_epoch.rs`). The service decides what is
//! unmanaged; this repeats one rule so the words can say why: a worktree is legacy when its
//! admin directory (`gitdir` file mtime as fallback) is older than the install date, or
//! than the repository's own date. If anything is unknown the text stays the plain
//! `unmanaged`.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

/// The words used wherever a legacy worktree is explained.
pub const LEGACY_TEXT: &str = "created before Tadpole was installed";
pub const LEGACY_REPO_TEXT: &str = "created before this repository was added to Tadpole";

/// The two dates, as the service last wrote them to `epochs.json` beside its socket.
/// Read-only: the registry is the truth. `None` fields are unknown, never guessed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Epochs {
    pub installed: Option<i64>,
    pub repos: Vec<RepoEpoch>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RepoEpoch {
    pub id: String,
    pub name: String,
    pub enrolled: Option<i64>,
}

fn secs(t: SystemTime) -> Option<i64> {
    i64::try_from(t.duration_since(UNIX_EPOCH).ok()?.as_secs()).ok()
}

/// Read `epochs.json` in the service directory `dir`. A missing or unreadable file (an
/// older service) is `None`.
pub fn read(dir: &Path) -> Option<Epochs> {
    let v: Value = serde_json::from_str(&fs::read_to_string(dir.join("epochs.json")).ok()?).ok()?;
    let repos = v
        .get("repos")?
        .as_array()?
        .iter()
        .filter_map(|r| {
            Some(RepoEpoch {
                id: r.get("id")?.as_str()?.to_owned(),
                name: r.get("name")?.as_str()?.to_owned(),
                enrolled: r.get("enrolled_at").and_then(Value::as_i64),
            })
        })
        .collect();
    Some(Epochs {
        installed: v.get("installed_at").and_then(Value::as_i64),
        repos,
    })
}

/// The admin directory of the linked worktree at `path`, from its `.git` file.
fn admin_dir(path: &Path) -> Option<std::path::PathBuf> {
    let text = fs::read_to_string(path.join(".git")).ok()?;
    let target = text.lines().next()?.strip_prefix("gitdir:")?.trim();
    // A relative pointer is relative to the worktree, not to where the CLI runs; an
    // absolute one replaces the base.
    Some(path.join(target))
}

/// When the worktree at `path` was created (birth of its admin directory, else the mtime
/// of its `gitdir` file). Unknown is `None`.
fn created(path: &Path) -> Option<i64> {
    let admin = admin_dir(path)?;
    let birth = fs::metadata(&admin)
        .ok()
        .and_then(|m| m.created().ok())
        .and_then(secs);
    let mtime = fs::metadata(admin.join("gitdir"))
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(secs);
    birth.or(mtime)
}

/// For each `unmanaged` linked worktree in `worktrees` created before its repository's
/// cutoff (the later of the install date and the date the repository was added), the words
/// that say why. Anything unknown is left out, so the text stays the plain `unmanaged`.
pub fn legacy_reasons(epochs: &Epochs, worktrees: &[Value]) -> HashMap<String, &'static str> {
    let mut out = HashMap::new();
    for w in worktrees {
        let unmanaged = w.pointer("/coverage/state").and_then(Value::as_str) == Some("unmanaged");
        let linked = w.get("kind").and_then(Value::as_str) == Some("linked");
        let (Some(id), Some(path), Some(repo)) = (
            w.get("id").and_then(Value::as_str),
            w.get("path").and_then(Value::as_str),
            w.get("repo_id").and_then(Value::as_str),
        ) else {
            continue;
        };
        if !(unmanaged && linked) {
            continue;
        }
        let enrolled = epochs
            .repos
            .iter()
            .find(|r| r.id == repo)
            .and_then(|r| r.enrolled);
        let Some(created) = created(Path::new(path)) else {
            continue;
        };
        if epochs.installed.is_some_and(|i| created < i) {
            out.insert(id.to_owned(), LEGACY_TEXT);
        } else if enrolled.is_some_and(|e| created < e) {
            out.insert(id.to_owned(), LEGACY_REPO_TEXT);
        }
    }
    out
}

/// `2026-12-08 13:22 UTC` for an epoch second.
pub fn date(at: i64) -> String {
    let days = at.div_euclid(86_400);
    let rem = at.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02} UTC",
        rem / 3_600,
        rem % 3_600 / 60
    )
}

/// The two dates in words, for `status` and `doctor`: the install once, then one entry per
/// repository. Worktrees made before these are not Tadpole's to manage.
pub fn summary(epochs: &Epochs) -> Vec<String> {
    let mut out = Vec::new();
    match epochs.installed {
        Some(i) => out.push(format!(
            "Tadpole installed: {}. Worktrees made before this are not Tadpole's to manage.",
            date(i)
        )),
        None => out.push("Tadpole installed: date not recorded.".into()),
    }
    for r in &epochs.repos {
        out.push(match r.enrolled {
            Some(e) => format!(
                "  {} managed since {} (worktrees made before then are not counted)",
                r.name,
                date(e)
            ),
            None => format!(
                "  {} managed since: not recorded (the install date applies)",
                r.name
            ),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    fn now() -> i64 {
        secs(SystemTime::now()).unwrap()
    }

    /// A fake linked worktree: `<root>/common/worktrees/wt1` and `<root>/wt/.git`.
    fn fake(root: &Path) -> PathBuf {
        let admin = root.join("common/worktrees/wt1");
        fs::create_dir_all(&admin).unwrap();
        fs::write(
            admin.join("gitdir"),
            format!("{}/wt/.git\n", root.display()),
        )
        .unwrap();
        let wt = root.join("wt");
        fs::create_dir_all(&wt).unwrap();
        fs::write(wt.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
        wt
    }

    fn wt_value(path: &Path, state: &str) -> Value {
        json!({"id": "wt_1", "repo_id": "repo_1", "kind": "linked", "path": path,
            "coverage": {"state": state, "reason": null}})
    }

    fn epochs(installed: Option<i64>, enrolled: Option<i64>) -> Epochs {
        Epochs {
            installed,
            repos: vec![RepoEpoch {
                id: "repo_1".into(),
                name: "acme".into(),
                enrolled,
            }],
        }
    }

    #[test]
    fn older_than_the_install_says_before_install() {
        let d = tempfile::tempdir().unwrap();
        let wt = fake(d.path());
        let got = legacy_reasons(
            &epochs(Some(now() + 3600), Some(now() + 7200)),
            &[wt_value(&wt, "unmanaged")],
        );
        assert_eq!(got["wt_1"], LEGACY_TEXT);
    }

    #[test]
    fn a_relative_gitdir_pointer_is_read_from_the_worktree_not_the_working_directory() {
        let d = tempfile::tempdir().unwrap();
        let wt = fake(d.path());
        // Rewrite the pointer relative to the worktree: `<root>/wt/.git` -> `../common/...`.
        fs::write(wt.join(".git"), "gitdir: ../common/worktrees/wt1\n").unwrap();
        // The test process's working directory is unrelated to the worktree; the answer
        // must not depend on it (this reads no `../common` from there).
        assert_ne!(std::env::current_dir().unwrap(), d.path());
        let got = legacy_reasons(
            &epochs(Some(now() + 3600), None),
            &[wt_value(&wt, "unmanaged")],
        );
        assert_eq!(got["wt_1"], LEGACY_TEXT);
        // A relative pointer that leads nowhere says nothing rather than reading another path.
        fs::write(wt.join(".git"), "gitdir: ../nowhere\n").unwrap();
        assert!(legacy_reasons(
            &epochs(Some(now() + 3600), None),
            &[wt_value(&wt, "unmanaged")]
        )
        .is_empty());
    }

    #[test]
    fn newer_than_the_install_but_older_than_the_repository_says_so() {
        let d = tempfile::tempdir().unwrap();
        let wt = fake(d.path());
        let got = legacy_reasons(
            &epochs(Some(now() - 3600), Some(now() + 3600)),
            &[wt_value(&wt, "unmanaged")],
        );
        assert_eq!(got["wt_1"], LEGACY_REPO_TEXT);
    }

    #[test]
    fn newer_than_both_or_unknown_says_nothing() {
        let d = tempfile::tempdir().unwrap();
        let wt = fake(d.path());
        let w = [wt_value(&wt, "unmanaged")];
        assert!(legacy_reasons(&epochs(Some(now() - 3600), Some(now() - 60)), &w).is_empty());
        assert!(legacy_reasons(&epochs(None, None), &w).is_empty());
        assert!(legacy_reasons(&epochs(Some(now() - 3600), None), &w).is_empty());
        let gone = d.path().join("nowhere");
        assert!(legacy_reasons(
            &epochs(Some(now() + 3600), None),
            &[wt_value(&gone, "unmanaged")]
        )
        .is_empty());
    }

    #[test]
    fn only_unmanaged_rows_are_looked_at() {
        let d = tempfile::tempdir().unwrap();
        let wt = fake(d.path());
        for state in ["managed", "missed", "pending", "unknown"] {
            let got = legacy_reasons(&epochs(Some(now() + 3600), None), &[wt_value(&wt, state)]);
            assert!(got.is_empty(), "{state}");
        }
    }

    #[test]
    fn the_dates_file_is_read_and_a_missing_one_is_none() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(read(d.path()), None);
        fs::write(
            d.path().join("epochs.json"),
            r#"{"installed_at": 100, "repos": [{"id":"repo_1","name":"acme","enrolled_at":200},{"id":"repo_2","name":"b","enrolled_at":null}]}"#,
        )
        .unwrap();
        let e = read(d.path()).unwrap();
        assert_eq!(e.installed, Some(100));
        assert_eq!(e.repos[0].enrolled, Some(200));
        assert_eq!(e.repos[1].enrolled, None);
    }

    #[test]
    fn dates_read_as_utc() {
        assert_eq!(date(0), "1970-01-01 00:00 UTC");
        assert_eq!(date(1_796_736_120), "2026-12-08 13:22 UTC");
        assert_eq!(date(951_782_400), "2000-02-29 00:00 UTC");
    }

    #[test]
    fn the_summary_names_the_install_and_each_repository() {
        let e = epochs(Some(1_796_736_120), Some(1_796_740_000));
        let lines = summary(&e);
        assert!(
            lines[0].starts_with("Tadpole installed: 2026-12-08 13:22 UTC"),
            "{lines:?}"
        );
        assert!(
            lines[1].contains("acme managed since 2026-12-08"),
            "{lines:?}"
        );
        let unknown = summary(&epochs(None, None));
        assert!(unknown[0].contains("not recorded") && unknown[1].contains("not recorded"));
    }
}
