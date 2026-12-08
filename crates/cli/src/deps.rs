//! `treepool deps status`: what Tier B (dependency seeds for npm and yarn classic) has done in
//! one repository, read from the repository's own files (design 6.3, item T2b).
//!
//! Local and read-only, like `shim install`'s checks: it does not need the service, starts no
//! process (it never runs Git, npm or yarn) and writes nothing. The repository is found by
//! reading `.git` (a directory, or a file pointing at the Git directory, as linked worktrees
//! have) and the `commondir` file, never by asking Git: Git would read the repository's
//! configuration, and nothing from the user's repository is executed here.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::json;
use treepool_core::deps::status::{self, Status, StoreState};

use crate::commands::Output;
use crate::error::CliError;
use crate::render;

/// A `.git` file or `commondir` file is never larger than this when read.
const MAX_POINTER_BYTES: u64 = 4096;

/// `treepool deps status [<path>]`.
pub fn status(path: Option<&str>, now: SystemTime) -> Result<Output, CliError> {
    let start = match path {
        Some(p) => PathBuf::from(p),
        None => std::env::current_dir()
            .map_err(|e| CliError::Local(format!("cannot read the working directory: {e}")))?,
    };
    let common = common_git_dir(&start)?;
    let st = status::status(&common, now);
    let mut doc = st.to_json();
    doc["git_common_dir"] = json!(common.to_string_lossy());
    doc["removal_command"] = json!(removal_command(&common, &st));
    Ok(Output::ok(doc, render(&common, &st)))
}

/// The Git common directory of the repository containing `start`, found by reading files.
pub fn common_git_dir(start: &Path) -> Result<PathBuf, CliError> {
    let not_repo = || {
        CliError::Local(format!(
            "{} is not inside a Git repository (no .git found).",
            start.display()
        ))
    };
    let start = fs::canonicalize(start).map_err(|_| not_repo())?;
    let mut dir: &Path = &start;
    loop {
        let dot_git = dir.join(".git");
        match fs::symlink_metadata(&dot_git) {
            Ok(m) if m.is_dir() => return Ok(dot_git),
            Ok(m) if m.is_file() => return from_git_file(dir, &dot_git),
            _ => {}
        }
        dir = dir.parent().ok_or_else(not_repo)?;
    }
}

/// `.git` as a file: `gitdir: <path>`; that directory's `commondir` file, if any, names the
/// common directory relative to it.
fn from_git_file(dir: &Path, dot_git: &Path) -> Result<PathBuf, CliError> {
    let bad = |why: &str| CliError::Local(format!("{}: {why}", dot_git.display()));
    let text = read_small(dot_git).ok_or_else(|| bad("cannot read this .git file"))?;
    let target = text
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("gitdir:"))
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| bad("not a `gitdir:` pointer"))?;
    let admin = absolute(dir, target);
    let admin = fs::canonicalize(&admin).map_err(|_| bad("the Git directory is missing"))?;
    let common = match read_small(&admin.join("commondir")) {
        Some(c) if !c.trim().is_empty() => absolute(&admin, c.trim()),
        _ => admin,
    };
    let common =
        fs::canonicalize(&common).map_err(|_| bad("the common Git directory is missing"))?;
    if !common.join("HEAD").is_file() {
        return Err(bad("the Git directory has no HEAD"));
    }
    Ok(common)
}

fn absolute(base: &Path, p: &str) -> PathBuf {
    let p = Path::new(p);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    }
}

/// A small regular file's text; `None` for a symlink, a large file, anything unreadable.
fn read_small(p: &Path) -> Option<String> {
    let m = fs::symlink_metadata(p).ok()?;
    if !m.is_file() || m.len() > MAX_POINTER_BYTES {
        return None;
    }
    let mut s = String::new();
    fs::File::open(p)
        .ok()?
        .take(MAX_POINTER_BYTES)
        .read_to_string(&mut s)
        .ok()?;
    Some(s)
}

/// `'text'` for a POSIX shell, whatever the text holds.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The plain-shell way to remove every seed, when there is anything to remove. Worktrees
/// keep their own copies (a seed is only a clone source), so this frees disk only once the
/// worktrees that were cloned from it are gone too.
fn removal_command(common: &Path, st: &Status) -> Option<String> {
    if st.store != StoreState::Present || (st.seeds.is_empty() && st.incomplete_seeds == 0) {
        return None;
    }
    let seeds = common.join("treepool").join("deps").join("seeds");
    Some(format!("rm -rf -- {}", sh_quote(&seeds.to_string_lossy())))
}

fn render(common: &Path, st: &Status) -> String {
    let mut out = vec![
        "Tadpole dependency seeds (npm and yarn classic)".to_owned(),
        format!("repository: {}", common.display()),
    ];
    match st.store {
        StoreState::Absent => {
            out.push(
                "No seed store here: dependency sharing has not run for this repository.".into(),
            );
            return out.join("\n");
        }
        StoreState::Unsafe => {
            out.push(
                "The seed store path is a symlink or not a directory. Nothing was read from it."
                    .into(),
            );
            return out.join("\n");
        }
        StoreState::Present => {}
    }
    let incomplete = match st.incomplete_seeds {
        0 => String::new(),
        n => format!(", {n} incomplete"),
    };
    out.push(format!("seeds: {} complete{incomplete}", st.seeds.len()));
    if !st.seeds.is_empty() {
        out.push(format!(
            "seed size: {} in {} entries (logical size from the seeds' markers; what deleting \
             them would free depends on which worktrees still share the bytes)",
            render::bytes(st.seed_bytes()),
            st.seed_entries()
        ));
        let age = |s: Option<u64>| s.map_or("unknown".to_owned(), render::duration);
        out.push(format!(
            "seed age: newest {}, oldest {}",
            age(st.newest_seed_age_secs()),
            age(st.oldest_seed_age_secs())
        ));
        let last_use = st.seeds.iter().filter_map(|s| s.last_used_unix).max();
        out.push(format!(
            "last used: {}",
            last_use.map_or("never".to_owned(), |t| format!(
                "{} ago",
                render::duration(st.now_unix.saturating_sub(t))
            ))
        ));
    }
    let ev = &st.events;
    if ev.lines == 0 {
        out.push("attempts: none recorded".into());
    } else {
        let list = |m: &std::collections::BTreeMap<String, u64>| {
            m.iter()
                .map(|(k, v)| format!("{} {v}", k.replace('_', " ")))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let tail = if ev.truncated {
            " (the end of a long log only)"
        } else {
            ""
        };
        out.push(format!("attempts{tail}: {}", list(&ev.outcomes)));
        if !ev.refusals.is_empty() {
            out.push(format!("refused because: {}", list(&ev.refusals)));
        }
        if let Some(t) = ev.last_unix {
            out.push(format!(
                "last attempt: {} ago",
                render::duration(st.now_unix.saturating_sub(t))
            ));
        }
    }
    if ev.unreadable_lines > 0 {
        out.push(format!("log lines not understood: {}", ev.unreadable_lines));
    }
    if st.stage_dirs > 0 {
        out.push(format!(
            "staging folders: {} (an operation in progress, or one that was interrupted)",
            st.stage_dirs
        ));
    }
    match removal_command(common, st) {
        Some(cmd) => {
            out.push("To remove every seed (nothing in your worktrees is touched):".into());
            out.push(format!("  {cmd}"));
        }
        None => out.push("Nothing to remove.".into()),
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};
    use treepool_core::deps::events::{self, Event, Kind};

    fn at(unix: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(unix)
    }

    /// A repository skeleton: `<root>/.git/HEAD`.
    fn repo(root: &Path) -> PathBuf {
        let git = root.join(".git");
        fs::create_dir_all(&git).unwrap();
        fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::canonicalize(git).unwrap()
    }

    fn seed(common: &Path, key: &str, created: u64, entries: u64, bytes: u64) {
        let dir = common.join("treepool/deps/seeds").join(key);
        fs::create_dir_all(dir.join("tree")).unwrap();
        fs::create_dir_all(common.join("treepool/deps/stage")).unwrap();
        let marker = json!({
            "version": 1, "key": {}, "key_hash": key, "targets": ["node_modules"],
            "shape_hash": "s", "target_shapes": {"node_modules": "s"}, "content_hash": "c",
            "entries": entries, "bytes": bytes, "end_artefact": "e",
            "check": {"exit": 0, "flags": []}, "source_id": "x", "created_unix": created,
            "node_version": "v20", "pm_version": "10", "tool": "t",
        });
        fs::write(dir.join("marker.json"), marker.to_string()).unwrap();
    }

    fn event(common: &Path, outcome: &'static str, reason: Option<&str>, ts: u64) {
        let mut e = Event::new(Kind::Materialize, outcome);
        e.reason = reason.map(str::to_owned);
        events::append(&common.join("treepool/deps/events"), &e, ts).unwrap();
    }

    #[test]
    fn finds_the_git_directory_from_a_subdirectory() {
        let d = tempfile::tempdir().unwrap();
        let git = repo(d.path());
        let sub = d.path().join("a/b");
        fs::create_dir_all(&sub).unwrap();
        assert_eq!(common_git_dir(&sub).unwrap(), git);
    }

    #[test]
    fn a_linked_worktree_resolves_to_the_common_directory_by_reading_files() {
        let d = tempfile::tempdir().unwrap();
        let git = repo(&d.path().join("main"));
        let admin = git.join("worktrees/wt1");
        fs::create_dir_all(&admin).unwrap();
        fs::write(admin.join("commondir"), "../..\n").unwrap();
        let wt = d.path().join("wt1");
        fs::create_dir_all(&wt).unwrap();
        fs::write(wt.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
        assert_eq!(common_git_dir(&wt).unwrap(), git);
        // The same with a relative pointer.
        fs::write(wt.join(".git"), "gitdir: ../main/.git/worktrees/wt1\n").unwrap();
        assert_eq!(common_git_dir(&wt).unwrap(), git);
    }

    #[test]
    fn not_a_repository_and_bad_pointers_are_local_errors_and_nothing_runs() {
        let d = tempfile::tempdir().unwrap();
        let e = common_git_dir(d.path()).unwrap_err();
        assert!(matches!(e, CliError::Local(_)), "{e:?}");
        for bad in ["nonsense\n", "gitdir:\n", "gitdir: /nonexistent/zzz\n"] {
            fs::write(d.path().join(".git"), bad).unwrap();
            assert!(common_git_dir(d.path()).is_err(), "{bad}");
        }
        // A pointer file that is a symlink is not read.
        fs::remove_file(d.path().join(".git")).unwrap();
        let real = d.path().join("real");
        fs::write(&real, "gitdir: .\n").unwrap();
        std::os::unix::fs::symlink(&real, d.path().join(".git")).unwrap();
        assert!(common_git_dir(d.path()).is_err());
    }

    #[test]
    fn no_store_says_so_and_status_writes_nothing() {
        let d = tempfile::tempdir().unwrap();
        let git = repo(d.path());
        let before: Vec<_> = fs::read_dir(&git)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        let out = status(Some(d.path().to_str().unwrap()), at(1000)).unwrap();
        assert!(out.text.contains("No seed store here"), "{}", out.text);
        assert_eq!(out.json["store"], "absent");
        assert!(out.json["removal_command"].is_null());
        assert_eq!(out.code, 0);
        let after: Vec<_> = fs::read_dir(&git)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(
            before.len(),
            after.len(),
            "nothing created in the Git directory"
        );
    }

    /// The snapshot the item asks for: counts, seed bytes, seed age and the removal command.
    #[test]
    fn the_status_text_snapshot() {
        let d = tempfile::tempdir().unwrap();
        let git = repo(d.path());
        let now = 2_000_000;
        seed(
            &git,
            &"a".repeat(64),
            now - 2 * 86_400 - 3600,
            5_000,
            600_000_000,
        );
        seed(&git, &"b".repeat(64), now - 600, 7_000, 12_000_000);
        for (o, r) in [
            ("seeded", None),
            ("materialized", None),
            ("materialized", None),
            ("refused", Some("scripts_needed")),
            ("refused", Some("scripts_needed")),
            ("refused", Some("key_differs")),
        ] {
            event(&git, o, r, now - 300);
        }
        let out = status(Some(d.path().to_str().unwrap()), at(now)).unwrap();
        let want = format!(
            "Tadpole dependency seeds (npm and yarn classic)\n\
             repository: {g}\n\
             seeds: 2 complete\n\
             seed size: 612.0 MB in 12000 entries (logical size from the seeds' markers; what deleting them would free depends on which worktrees still share the bytes)\n\
             seed age: newest 10m, oldest 2d 1h\n\
             last used: never\n\
             attempts: materialized 2, refused 3, seeded 1\n\
             refused because: key differs 1, scripts needed 2\n\
             last attempt: 5m ago\n\
             To remove every seed (nothing in your worktrees is touched):\n  \
             rm -rf -- '{g}/treepool/deps/seeds'",
            g = git.display()
        );
        assert_eq!(out.text, want);
        assert_eq!(out.json["seed_bytes"], 612_000_000u64);
        assert_eq!(
            out.json["removal_command"],
            format!("rm -rf -- '{}/treepool/deps/seeds'", git.display())
        );
        assert_eq!(out.json["git_common_dir"], git.to_string_lossy().as_ref());
    }

    #[test]
    fn status_never_touches_a_seed() {
        let d = tempfile::tempdir().unwrap();
        let git = repo(d.path());
        seed(&git, &"a".repeat(64), 10, 1, 1);
        event(&git, "seeded", None, 11);
        fn snap(p: &Path, out: &mut Vec<(PathBuf, u64, SystemTime)>) {
            for e in fs::read_dir(p).unwrap().flatten() {
                let m = fs::symlink_metadata(e.path()).unwrap();
                out.push((e.path(), m.len(), m.modified().unwrap()));
                if m.is_dir() {
                    snap(&e.path(), out);
                }
            }
        }
        let (mut a, mut b) = (Vec::new(), Vec::new());
        snap(&git, &mut a);
        let _ = status(Some(d.path().to_str().unwrap()), at(1000)).unwrap();
        snap(&git, &mut b);
        a.sort();
        b.sort();
        assert_eq!(a, b, "no file created, written or touched");
    }

    #[test]
    fn a_symlinked_store_is_reported_not_read() {
        let d = tempfile::tempdir().unwrap();
        let git = repo(d.path());
        let elsewhere = tempfile::tempdir().unwrap();
        seed(
            &fs::canonicalize(elsewhere.path()).unwrap(),
            &"a".repeat(64),
            1,
            1,
            1,
        );
        std::os::unix::fs::symlink(elsewhere.path().join("treepool"), git.join("treepool"))
            .unwrap();
        let out = status(Some(d.path().to_str().unwrap()), at(1000)).unwrap();
        assert!(
            out.text.contains("Nothing was read from it"),
            "{}",
            out.text
        );
        assert_eq!(out.json["store"], "unsafe");
        assert!(
            out.json["removal_command"].is_null(),
            "no command into a symlink"
        );
    }

    #[test]
    fn the_removal_command_quotes_odd_paths() {
        assert_eq!(sh_quote("a b"), "'a b'");
        assert_eq!(sh_quote("it's"), "'it'\\''s'");
        assert_eq!(sh_quote("$(x) `y`"), "'$(x) `y`'");
    }
}
