//! The checks `doctor` makes in each repository: the marker the shim reads, creations that
//! stopped half-way, and removals that were begun and never closed.
//!
//! They only read. Nothing is repaired, closed or deleted, and a repository that is not
//! available is skipped.
//!
//! A removal counts as finished only when Git no longer lists the worktree, its folder is gone
//! and there is a sign that its disk is attached. Everything else is reported.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{str_of, Check};

/// Does each available repository's marker file say what the registry says? The shim reads
/// only the marker, so a mismatch means the shim does not do what `tadpole status` shows.
pub(super) fn marker_check(repos: &[Value]) -> Check {
    let mut checked = 0;
    let mut problems = Vec::new();
    for repo in repos {
        if str_of(repo, "availability") != "available" {
            continue;
        }
        let name = str_of(repo, "display_name");
        let want = str_of(repo, "management");
        let marker = Path::new(str_of(repo, "common_dir"))
            .join("tadpole")
            .join("enabled");
        checked += 1;
        match std::fs::read_to_string(&marker) {
            Ok(text) if text.trim() == want => {}
            Ok(text) => problems.push(format!(
                "{name}: the service says {want} but the marker says `{}`. Fix: `tadpole {} {name}` rewrites it",
                text.trim(),
                if want == "paused" { "pause" } else { "resume" }
            )),
            Err(_) => problems.push(format!(
                "{name}: the service says {want} but there is no marker, so the shim passes every create to plain Git. Fix: `tadpole resume {name}` writes it"
            )),
        }
    }
    if problems.is_empty() {
        Check::pass(
            "markers",
            format!("{checked} repository marker(s) match the service"),
        )
    } else {
        Check::warn("markers", problems.join("; "))
    }
}

/// Is a worktree creation stopped half-way in any available repository? Read from
/// the repository's own records, so it works with the service in any state. Tadpole
/// settles such a creation by itself; this says so, says what stopped it and says
/// how to have it done now.
pub(super) fn unfinished_check(repos: &[Value]) -> Check {
    let mut lines = Vec::new();
    let mut checked = 0;
    for repo in repos {
        if str_of(repo, "availability") != "available" {
            continue;
        }
        checked += 1;
        let name = str_of(repo, "display_name");
        for u in tadpole_core::clone::recovery::unfinished_creations(Path::new(str_of(
            repo,
            "common_dir",
        ))) {
            lines.push(format!(
                "{name}: creating {} did not finish (operation {}{}). Tadpole finishes it, \
                 or takes it back without touching anything of yours, the next time a worktree \
                 is created in this repository or the service starts. If it holds files Tadpole \
                 did not write, it stays reported: remove them or restore them to what Git \
                 committed, and the next creation or service restart finishes it. To have it \
                 done now run `tadpole service stop` and then `tadpole service start`",
                u.worktree.display(),
                u.op_id,
                u.cause
                    .map(|c| format!("; it stopped because: {c}"))
                    .unwrap_or_default()
            ));
        }
    }
    if lines.is_empty() {
        Check::pass(
            "unfinished",
            format!("no half-made worktree in {checked} repository(ies)"),
        )
    } else {
        Check::warn("unfinished", lines.join("\n        "))
    }
}

/// Is a removal begun and never closed in any available repository? Read from the
/// repository's removal journal, then settled from the real state, read-only (issues #529
/// and #542): for each open `Intent` with a recorded path, Git's own list (`git worktree
/// list`, run here) and the disk say what the removal left. Nothing is closed, repaired or
/// deleted. A removal Git finished (not listed, folder gone) is counted, not warned about;
/// every other one is reported with what is known, and "unknown" is never "finished".
pub(super) fn removals_check(
    repos: &[Value],
    list: &dyn Fn(&Path) -> Option<Vec<PathBuf>>,
) -> Check {
    use tadpole_core::clone::removals::{
        absent_is_vouched, folder_present, observe, open_removals, Observed,
    };
    let mut lines = Vec::new();
    let mut checked = 0;
    let mut finished = 0;
    for repo in repos {
        if str_of(repo, "availability") != "available" {
            continue;
        }
        checked += 1;
        let name = str_of(repo, "display_name");
        let common = Path::new(str_of(repo, "common_dir"));
        let found = open_removals(common);
        if let Some(why) = found.unreadable {
            lines.push(format!(
                "{name}: the removal journal could not be read ({why}); nothing was changed"
            ));
        }
        if found.damaged_lines > 0 {
            lines.push(format!(
                "{name}: {} line(s) of the removal journal could not be read, so an unfinished \
                 removal may not be listed here. Doctor did not change anything. Run `git \
                 worktree list` in the repository; if a worktree you removed is still listed, \
                 or its folder is still there, check its files before removing it again",
                found.damaged_lines
            ));
        }
        // Git's list, read once per repository and only when something is open.
        let mut listed: Option<Option<Vec<PathBuf>>> = None;
        for r in found.open {
            let id = &r.op_id;
            let Some(path) = &r.path else {
                lines.push(format!(
                    "{name}: a removal (the path was not recorded) was begun and never recorded \
                     as finished (operation {id}). It may be running now, or it stopped \
                     part-way, so a folder may be partly deleted. Doctor did not change \
                     anything. Run `git worktree list` in the repository; if a worktree you \
                     removed is still listed, check its files before removing it again"
                ));
                continue;
            };
            let paths = listed.get_or_insert_with(|| {
                let primary = Path::new(str_of(repo, "primary_path"));
                list(if primary.is_dir() { primary } else { common })
            });
            let still_listed = paths
                .as_ref()
                .map(|ps| ps.iter().any(|p| same_place(p, path)));
            let shown = path.display();
            let folder = folder_present(path);
            // Nothing at the path is only "gone" when the disk it was on is known to be
            // attached (the same evidence reconcile asks); otherwise its files may still be
            // on a disk that is not connected, and that is never "finished".
            if let (Some(false), Some(listed)) = (folder, still_listed) {
                if !absent_is_vouched(path) {
                    let git = if listed {
                        "Git still lists it"
                    } else {
                        "Git no longer lists it"
                    };
                    lines.push(format!(
                        "{name}: removing {shown} was begun and never recorded as finished \
                         (operation {id}). Nothing is at that path now and {git}, but doctor \
                         cannot tell that the disk it was on is attached, so its files may \
                         still be on a disk that is not connected. Doctor did not change \
                         anything. Attach that disk and run `tadpole doctor` again, or check \
                         with `git worktree list` in the repository"
                    ));
                    continue;
                }
            }
            let line = match observe(still_listed, folder) {
                Observed::Gone => {
                    finished += 1;
                    continue;
                }
                Observed::Listed => format!(
                    "{name}: removing {shown} was begun and never recorded as finished \
                     (operation {id}). Git still lists it and its folder is there. The removal \
                     may be running now, or it stopped part-way, so the folder may be partly \
                     deleted. Doctor did not change anything. Check its files before removing \
                     it again, and run `git worktree list` in the repository to see it"
                ),
                Observed::Partly {
                    still_listed: false,
                } => format!(
                    "{name}: removing {shown} stopped part-way (operation {id}). Git no longer \
                     lists it, but its folder is still at {shown} and may hold some of its \
                     files. Doctor did not change anything. Look in the folder and keep what \
                     you need before you delete it yourself; `git worktree list` in the \
                     repository no longer shows it"
                ),
                Observed::Partly { still_listed: true } => format!(
                    "{name}: removing {shown} stopped part-way, or is still running \
                     (operation {id}). Its folder is gone but Git still lists it. Doctor did not \
                     change anything. Run `git worktree list` in the repository to see the entry"
                ),
                Observed::Unknown => format!(
                    "{name}: removing {shown} was begun and never recorded as finished \
                     (operation {id}). Git's list or the folder could not be read, so it may be \
                     running now, or it stopped part-way and the folder may be partly deleted. \
                     Doctor did not change anything. Run `git worktree list` in the repository; \
                     if the worktree is still listed, check its files before removing it again"
                ),
            };
            lines.push(line);
        }
    }
    let settled = match finished {
        0 => String::new(),
        n => format!(
            "; {n} removal(s) the journal left open are finished (Git no longer lists them and \
             their folders are gone)"
        ),
    };
    if lines.is_empty() {
        Check::pass(
            "removals",
            format!("no unfinished removal in {checked} repository(ies){settled}"),
        )
    } else {
        Check::warn("removals", lines.join("\n        "))
    }
}

/// The worktree paths Git lists for the repository at `cwd`, or `None` when Git cannot say.
/// Plain `/usr/bin/git`, as the service runs it; read-only.
pub(super) fn git_worktree_paths(cwd: &Path) -> Option<Vec<PathBuf>> {
    tadpole_core::git::Git::new()
        .worktree_list(cwd)
        .ok()
        .map(|ws| ws.into_iter().map(|w| w.path).collect())
}

/// The same path, spelled the same or resolving to the same place.
fn same_place(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (std::fs::canonicalize(a), std::fs::canonicalize(b)),
            (Ok(x), Ok(y)) if x == y
        )
}
