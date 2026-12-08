//! Which worktrees were created before Tadpole was installed, for the text only.
//!
//! The wire cannot say it: the frozen `Coverage` has no reason for `unmanaged`. The service
//! decides (`crates/daemon/src/install_epoch.rs`); this repeats the same two facts so the
//! words can be plain. If either fact is unknown the answer is "no", and the text stays the
//! plain `unmanaged`. Keep the rules in step with the daemon's: the install date is the
//! sidecar file `installed_at` next to the registry, and a worktree's creation time is the
//! birth of its admin directory (fallback: mtime of the `gitdir` file in it).

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

/// The words used wherever a legacy worktree is explained.
pub const LEGACY_TEXT: &str = "created before Tadpole was installed";

fn secs(t: SystemTime) -> Option<i64> {
    i64::try_from(t.duration_since(UNIX_EPOCH).ok()?.as_secs()).ok()
}

/// The install date in the service directory `dir`, if recorded.
pub fn installed_at(dir: &Path) -> Option<i64> {
    let text = fs::read_to_string(dir.join("installed_at")).ok()?;
    text.trim().parse::<i64>().ok().filter(|v| *v >= 0)
}

/// The admin directory of the linked worktree at `path`, from its `.git` file.
fn admin_dir(path: &Path) -> Option<std::path::PathBuf> {
    let text = fs::read_to_string(path.join(".git")).ok()?;
    let target = text.lines().next()?.strip_prefix("gitdir:")?.trim();
    Some(Path::new(target).to_path_buf())
}

/// Created strictly before `installed`. Unknown is `false`.
pub fn created_before(path: &Path, installed: i64) -> bool {
    let Some(admin) = admin_dir(path) else {
        return false;
    };
    let birth = fs::metadata(&admin)
        .ok()
        .and_then(|m| m.created().ok())
        .and_then(secs);
    let mtime = fs::metadata(admin.join("gitdir"))
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(secs);
    birth.or(mtime).is_some_and(|c| c < installed)
}

/// Ids of the `unmanaged` linked worktrees in `worktrees` that were created before the
/// install date recorded in the service directory `dir`.
pub fn legacy_ids(dir: &Path, worktrees: &[Value]) -> HashSet<String> {
    let Some(installed) = installed_at(dir) else {
        return HashSet::new();
    };
    worktrees
        .iter()
        .filter(|w| {
            w.pointer("/coverage/state").and_then(Value::as_str) == Some("unmanaged")
                && w.get("kind").and_then(Value::as_str) == Some("linked")
        })
        .filter_map(|w| {
            let id = w.get("id")?.as_str()?;
            let path = w.get("path")?.as_str()?;
            created_before(Path::new(path), installed).then(|| id.to_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn now() -> i64 {
        secs(SystemTime::now()).unwrap()
    }

    /// A fake linked worktree: `<root>/common/worktrees/wt1` and `<root>/wt/.git`.
    fn fake(root: &Path) -> std::path::PathBuf {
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
        json!({"id": "wt_1", "kind": "linked", "path": path, "coverage": {"state": state, "reason": null}})
    }

    #[test]
    fn a_worktree_older_than_the_install_date_is_legacy() {
        let d = tempfile::tempdir().unwrap();
        let wt = fake(d.path());
        fs::write(d.path().join("installed_at"), format!("{}\n", now() + 3600)).unwrap();
        let got = legacy_ids(d.path(), &[wt_value(&wt, "unmanaged")]);
        assert!(got.contains("wt_1"));
    }

    #[test]
    fn a_worktree_newer_than_the_install_date_is_not() {
        let d = tempfile::tempdir().unwrap();
        let wt = fake(d.path());
        fs::write(d.path().join("installed_at"), format!("{}\n", now() - 3600)).unwrap();
        assert!(legacy_ids(d.path(), &[wt_value(&wt, "unmanaged")]).is_empty());
    }

    #[test]
    fn only_unmanaged_rows_are_looked_at() {
        let d = tempfile::tempdir().unwrap();
        let wt = fake(d.path());
        fs::write(d.path().join("installed_at"), format!("{}\n", now() + 3600)).unwrap();
        for state in ["managed", "missed", "pending", "unknown"] {
            assert!(
                legacy_ids(d.path(), &[wt_value(&wt, state)]).is_empty(),
                "{state}"
            );
        }
    }

    #[test]
    fn no_install_date_or_an_unreadable_worktree_says_nothing() {
        let d = tempfile::tempdir().unwrap();
        let wt = fake(d.path());
        assert!(legacy_ids(d.path(), &[wt_value(&wt, "unmanaged")]).is_empty());
        fs::write(d.path().join("installed_at"), "junk\n").unwrap();
        assert!(legacy_ids(d.path(), &[wt_value(&wt, "unmanaged")]).is_empty());
        fs::write(d.path().join("installed_at"), format!("{}\n", now() + 3600)).unwrap();
        let gone = d.path().join("nowhere");
        assert!(legacy_ids(d.path(), &[wt_value(&gone, "unmanaged")]).is_empty());
    }
}
