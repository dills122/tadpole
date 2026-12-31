//! Tests of `repo_checks`: what `doctor` says about creations and removals that stopped
//! half-way. The module keeps its name, because it is part of the names of the tests.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::repo_checks::{removals_check, unfinished_check};

fn repo(common: &Path) -> Value {
    json!({"availability": "available", "display_name": "demo", "common_dir": common})
}

#[test]
fn a_creation_a_dead_process_left_is_reported_with_its_cause_and_the_command() {
    let tmp = tempfile::tempdir().unwrap();
    let common = tmp.path();
    let state = common.join("tadpole");
    std::fs::create_dir_all(state.join("ops")).unwrap();
    std::fs::create_dir_all(state.join("failures")).unwrap();
    // The owner's process id does not exist.
    let op = "3fffffe-18ef60addf1c93f0-0";
    std::fs::write(
        state.join("ops").join(op),
        b"worktree\0/w/tadpole-159\0staging\0/w/.tadpole-stage-x\0kind\0create\0",
    )
    .unwrap();
    std::fs::write(
        state.join("failures").join(op),
        "git worktree exited 255: fatal: cannot lock ref",
    )
    .unwrap();
    let c = unfinished_check(&[repo(common)]);
    assert_eq!(c.status, "warn");
    assert!(
        c.detail
            .contains("demo: creating /w/tadpole-159 did not finish"),
        "{}",
        c.detail
    );
    assert!(c.detail.contains(op), "{}", c.detail);
    assert!(c.detail.contains("cannot lock ref"), "{}", c.detail);
    assert!(
        c.detail
            .contains("`tadpole service stop` and then `tadpole service start`"),
        "{}",
        c.detail
    );
}

#[test]
fn nothing_unfinished_passes() {
    let tmp = tempfile::tempdir().unwrap();
    let c = unfinished_check(&[repo(tmp.path())]);
    assert_eq!(c.status, "pass");
}

#[test]
fn a_creation_whose_process_is_alive_is_not_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let ops = tmp.path().join("tadpole/ops");
    std::fs::create_dir_all(&ops).unwrap();
    // A running process owns it (a start time in the far future cannot be
    // "recycled").
    let child =
        crate::test_child::TestChild::spawn(std::process::Command::new("/bin/sleep").arg("30"));
    let live = format!("{:x}-ffffffffffffffffffff-0", child.id());
    std::fs::write(
        ops.join(&live),
        b"worktree\0/w/x\0staging\0/w/.tadpole-stage-y\0kind\0create\0",
    )
    .unwrap();
    let c = unfinished_check(&[repo(tmp.path())]);
    drop(child);
    assert_eq!(c.status, "pass", "{}", c.detail);
}

#[test]
fn an_open_removal_is_reported_with_its_path_and_nothing_is_repaired() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("tadpole");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("removals.log"),
        "a\tremove\tintent\na\tremove\tdone\nb\tforce-remove\tintent\n",
    )
    .unwrap();
    std::fs::write(state.join("removals.paths"), "a\t/w/done\nb\t/w/stuck\n").unwrap();
    let before = std::fs::read(state.join("removals.log")).unwrap();
    let c = removals_check(&[repo(tmp.path())], &no_list);
    assert_eq!(c.name, "removals");
    assert_eq!(c.status, "warn");
    assert!(c.detail.contains("demo: removing /w/stuck"), "{}", c.detail);
    assert!(c.detail.contains("(operation b)"), "{}", c.detail);
    assert!(c.detail.contains("git worktree list"), "{}", c.detail);
    assert!(!c.detail.contains("/w/done"), "{}", c.detail);
    assert_eq!(std::fs::read(state.join("removals.log")).unwrap(), before);
}

#[test]
fn an_open_removal_from_an_older_log_is_reported_without_a_path() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("tadpole");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(state.join("removals.log"), "old-1\tremove\tintent\n").unwrap();
    let c = removals_check(&[repo(tmp.path())], &no_list);
    assert_eq!(c.status, "warn");
    assert!(c.detail.contains("demo: a removal"), "{}", c.detail);
    assert!(c.detail.contains("path was not recorded"), "{}", c.detail);
    assert!(c.detail.contains("old-1"), "{}", c.detail);
}

#[test]
fn closed_removals_and_no_journal_pass() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(removals_check(&[repo(tmp.path())], &no_list).status, "pass");
    let state = tmp.path().join("tadpole");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("removals.log"),
        "a\tremove\tintent\na\tremove\tundone\n",
    )
    .unwrap();
    assert_eq!(removals_check(&[repo(tmp.path())], &no_list).status, "pass");
}

#[test]
fn an_unreadable_journal_is_a_look_not_a_pass() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("tadpole/removals.log")).unwrap();
    let c = removals_check(&[repo(tmp.path())], &no_list);
    assert_eq!(c.status, "warn");
    assert!(c.detail.contains("could not be read"), "{}", c.detail);
}

/// Issue #531 F9: a journal line that cannot be read may have been an `intent`, so it
/// is a warning, never "no unfinished removal".
#[test]
fn a_damaged_journal_line_is_a_warning_not_a_pass() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("tadpole");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("removals.log"),
        b"a\tremove\tintent\na\tremove\tdone\n\xffb\tremove\tintent\n",
    )
    .unwrap();
    let before = std::fs::read(state.join("removals.log")).unwrap();
    let c = removals_check(&[repo(tmp.path())], &no_list);
    assert_eq!(c.status, "warn", "{}", c.detail);
    assert!(
        c.detail
            .contains("demo: 1 line(s) of the removal journal could not be read"),
        "{}",
        c.detail
    );
    assert!(
        c.detail.contains("Doctor did not change anything"),
        "{}",
        c.detail
    );
    assert_eq!(std::fs::read(state.join("removals.log")).unwrap(), before);
}

/// Git's listing could not be read: what an open removal looked like before #542.
fn no_list(_: &Path) -> Option<Vec<PathBuf>> {
    None
}

/// An open `remove` Intent for `wt` (operation `op`) in a repository at `tmp`.
fn open_intent(tmp: &Path, op: &str, wt: &Path) {
    let state = tmp.join("tadpole");
    std::fs::create_dir_all(&state).unwrap();
    let mut log = std::fs::read_to_string(state.join("removals.log")).unwrap_or_default();
    log.push_str(&format!("{op}\tremove\tintent\n"));
    std::fs::write(state.join("removals.log"), log).unwrap();
    let mut paths = std::fs::read_to_string(state.join("removals.paths")).unwrap_or_default();
    paths.push_str(&format!("{op}\t{}\n", wt.display()));
    std::fs::write(state.join("removals.paths"), paths).unwrap();
}

/// Issue #542 (KILL-3): the service was killed after Git removed the worktree and
/// before the closing line. Git no longer lists it and the folder is gone: finished.
#[test]
fn an_open_removal_git_finished_is_settled_as_finished_and_not_warned_about() {
    let tmp = tempfile::tempdir().unwrap();
    let gone = tmp.path().join("wts/k3");
    std::fs::create_dir_all(tmp.path().join("wts/k1")).unwrap(); // the disk is there
    open_intent(tmp.path(), "k3-op", &gone);
    let before = std::fs::read(tmp.path().join("tadpole/removals.log")).unwrap();
    let c = removals_check(&[repo(tmp.path())], &|_| Some(Vec::new()));
    assert_eq!(c.status, "pass", "{}", c.detail);
    assert!(c.detail.contains("1 removal"), "{}", c.detail);
    assert!(c.detail.contains("finished"), "{}", c.detail);
    // Read-only: doctor writes no closing line.
    assert_eq!(
        std::fs::read(tmp.path().join("tadpole/removals.log")).unwrap(),
        before
    );
}

/// Issue #542 (KILL-2): killed before Git acted, then removed by a later retry. The
/// first Intent stays open in the log, but Git and the disk say the worktree is gone.
#[test]
fn an_open_removal_a_later_retry_finished_is_not_warned_about() {
    let tmp = tempfile::tempdir().unwrap();
    let k2 = tmp.path().join("wts/k2");
    std::fs::create_dir_all(tmp.path().join("wts/k1")).unwrap(); // the disk is there
    open_intent(tmp.path(), "first", &k2);
    open_intent(tmp.path(), "retry", &k2);
    let log = tmp.path().join("tadpole/removals.log");
    let mut text = std::fs::read_to_string(&log).unwrap();
    text.push_str("retry\tremove\tdone\n");
    std::fs::write(&log, text).unwrap();
    let c = removals_check(&[repo(tmp.path())], &|_| Some(Vec::new()));
    assert_eq!(c.status, "pass", "{}", c.detail);
}

/// Issue #529: Git still lists the worktree. The line says the folder may be partly
/// deleted, and that it was doctor that changed nothing.
#[test]
fn an_open_removal_git_still_lists_says_the_folder_may_be_partly_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    let wt = tmp.path().join("wts/k2");
    std::fs::create_dir_all(&wt).unwrap();
    open_intent(tmp.path(), "k2-op", &wt);
    let listed = wt.clone();
    let c = removals_check(&[repo(tmp.path())], &move |_| Some(vec![listed.clone()]));
    assert_eq!(c.status, "warn");
    assert!(!c.detail.contains("Nothing was changed"), "{}", c.detail);
    assert!(c.detail.contains("may be partly deleted"), "{}", c.detail);
    assert!(c.detail.contains("Git still lists it"), "{}", c.detail);
    assert!(
        c.detail.contains("Doctor did not change anything"),
        "{}",
        c.detail
    );
    assert!(c.detail.contains("(operation k2-op)"), "{}", c.detail);
}

/// Issue #528: Git stopped part-way. It no longer lists the worktree but the folder is
/// still there, so the leftover files are named here and never dropped silently.
#[test]
fn a_folder_git_no_longer_lists_is_reported_as_partly_removed() {
    let tmp = tempfile::tempdir().unwrap();
    let wt = tmp.path().join("wts/ro");
    std::fs::create_dir_all(wt.join("cache")).unwrap();
    open_intent(tmp.path(), "ro-op", &wt);
    let c = removals_check(&[repo(tmp.path())], &|_| Some(Vec::new()));
    assert_eq!(c.status, "warn");
    assert!(c.detail.contains("stopped part-way"), "{}", c.detail);
    assert!(c.detail.contains("Git no longer lists it"), "{}", c.detail);
    assert!(
        c.detail.contains(&format!("still at {}", wt.display())),
        "{}",
        c.detail
    );
    assert!(!c.detail.contains("Nothing was changed"), "{}", c.detail);
}

#[test]
fn a_worktree_git_still_lists_whose_folder_is_gone_is_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let wt = tmp.path().join("wts/half");
    std::fs::create_dir_all(tmp.path().join("wts/other")).unwrap(); // the disk is there
    open_intent(tmp.path(), "half-op", &wt);
    let listed = wt.clone();
    let c = removals_check(&[repo(tmp.path())], &move |_| Some(vec![listed.clone()]));
    assert_eq!(c.status, "warn");
    assert!(c.detail.contains("folder is gone"), "{}", c.detail);
    assert!(c.detail.contains("Git still lists it"), "{}", c.detail);
}

/// Review of #542: a worktree on a disk that is not attached. Git no longer lists it
/// and nothing is at its path, but the parent is gone (or an empty mount-point folder),
/// so nothing vouches that the files are gone. It is reported, never settled.
#[test]
fn a_removal_whose_disk_may_not_be_attached_is_not_settled_as_finished() {
    let tmp = tempfile::tempdir().unwrap();
    for (op, wt) in [
        ("unplugged", tmp.path().join("Volumes/X/wt")),
        ("empty-mount", tmp.path().join("mnt/wt")),
    ] {
        open_intent(tmp.path(), op, &wt);
    }
    std::fs::create_dir_all(tmp.path().join("mnt")).unwrap();
    let c = removals_check(&[repo(tmp.path())], &|_| Some(Vec::new()));
    assert_eq!(c.status, "warn", "{}", c.detail);
    assert!(
        !c.detail.contains("finished (Git no longer"),
        "{}",
        c.detail
    );
    for op in ["unplugged", "empty-mount"] {
        assert!(
            c.detail.contains(&format!("(operation {op})")),
            "{}",
            c.detail
        );
    }
    assert!(
        c.detail
            .contains("cannot tell that the disk it was on is attached"),
        "{}",
        c.detail
    );
    assert!(c.detail.contains("Git no longer lists it"), "{}", c.detail);
    assert!(!c.detail.contains("Nothing was changed"), "{}", c.detail);
}

/// Git's list could not be read: the removal stays reported, worded honestly.
#[test]
fn an_open_removal_with_an_unreadable_listing_stays_reported_without_nothing_was_changed() {
    let tmp = tempfile::tempdir().unwrap();
    let gone = tmp.path().join("wts/k3");
    open_intent(tmp.path(), "k3-op", &gone);
    let c = removals_check(&[repo(tmp.path())], &no_list);
    assert_eq!(c.status, "warn");
    assert!(!c.detail.contains("Nothing was changed"), "{}", c.detail);
    assert!(c.detail.contains("may be partly deleted"), "{}", c.detail);
    assert!(
        c.detail.contains("Doctor did not change anything"),
        "{}",
        c.detail
    );
}

/// The unreadable-journal line keeps its wording (#529 acceptance).
#[test]
fn the_unreadable_journal_line_is_worded_as_before() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("tadpole/removals.log")).unwrap();
    let c = removals_check(&[repo(tmp.path())], &no_list);
    assert!(
        c.detail
            .starts_with("demo: the removal journal could not be read ("),
        "{}",
        c.detail
    );
    assert!(c.detail.ends_with("); nothing was changed"), "{}", c.detail);
}

#[test]
fn a_repository_that_is_not_available_is_not_read() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("tadpole");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(state.join("removals.log"), "a\tremove\tintent\n").unwrap();
    let r =
        json!({"availability": "volume_offline", "display_name": "demo", "common_dir": tmp.path()});
    assert_eq!(removals_check(&[r], &no_list).status, "pass");
}
