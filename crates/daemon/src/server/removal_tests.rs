//! End-to-end wiring tests for the removal and cleanup methods (item WIRE-1).
//!
//! The real `Server` with the real engines and real Git, on disposable repositories in a
//! temp directory. Git runs with an empty HOME and no global or system config. Replies are
//! checked against `api/schema.json`. Plain Git is the oracle: a twin repository gets the
//! same history and the same removal done by plain `git worktree remove`, and the Git state
//! must match. The idle detector is replaced with a fixed answer (the real one is strict
//! and answers unknown for processes a normal account cannot see); everything else is the
//! daemon's own.

use super::*;
use serde_json::{json, Value};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tadpole_core::clone::idle::{Idle, IdlePolicy};
use tadpole_core::types::VolumeId;

use crate::registry::WorktreeId;
use crate::server::removal::IdleFn;
use crate::testsupport::Sandbox;

use super::dispatch::HANDLERS;
use super::testkit::*;

/// Every worktree path Git lists for `repo`, and the local branches.
fn git_state(sb: &Sandbox, repo: &Path) -> (Vec<String>, Vec<String>) {
    let listed = sb
        .git(repo, &["worktree", "list", "--porcelain"])
        .lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .map(|p| p.replace(repo.to_str().unwrap(), "<repo>"))
        .collect();
    let branches = sb
        .git(repo, &["branch", "--format=%(refname:short)"])
        .lines()
        .map(str::to_owned)
        .collect();
    (listed, branches)
}

// ---- the wiring -------------------------------------------------------------

#[test]
fn every_method_has_a_handler() {
    assert!(
        HANDLERS.iter().all(|(_, h)| h.is_some()),
        "a method answers not_implemented"
    );
}

// ---- normal removal, end to end ---------------------------------------------

#[test]
fn preview_and_remove_finish_while_another_repository_holds_the_space_gate() {
    use crate::space_report::{controlled::blocking, CACHE_TTL};
    use std::sync::atomic::Ordering;

    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let done = sb.merged(&main, "wts/done", "done");
    let (server, _, ids) = sb.enrolled_server(&main);
    let id = &ids[&done];

    // Switch reporters after enrollment so the target has no cached measurement.
    // Listing the other repository starts a scan that holds the gate until release.
    let (ctl, reporter) = blocking(CACHE_TTL);
    let server = server.with_space(Box::leak(Box::new(reporter)));
    enroll(&server, &sb.repo("other"));
    ctl.wait_started();

    let p = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": id, "dry_run": true}),
    );
    assert_eq!(server.space.scans(), 1, "preview must not wait for a scan");
    assert_eq!(p["preview"]["estimated_reclaimable_bytes"], 0, "{p}");
    assert!(done.exists());
    let r = ok(&server, "worktrees.remove", json!({"worktree_id": id}));
    assert_eq!(r["result"]["status"], "removed", "{r}");
    assert_eq!(r["result"]["estimated_bytes"], 0, "{r}");
    assert_eq!(r["preview"]["estimated_reclaimable_bytes"], 0, "{r}");
    assert!(!done.exists());
    assert_eq!(server.space.scans(), 1, "remove must not wait for a scan");
    assert_eq!(ctl.running.load(Ordering::SeqCst), 1);
    ctl.release();
}

/// Issue #638: the repository's own scan never ends (as one over the file budget took 40 s
/// and more). The estimate is unknown, and what decides a removal does not change.
#[test]
fn an_unfinished_space_scan_delays_no_removal_and_relaxes_no_protection() {
    use crate::space_report::{controlled::blocking, CACHE_TTL};
    use tadpole_core::clone::idle::Busy;

    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let done = sb.merged(&main, "wts/done", "done");
    let dirty = sb.dirty(&main, "wts/dirty", "dirty");
    let used = sb.merged(&main, "wts/used", "used");
    let (_, _, ids) = sb.enrolled_server(&main);
    let inside = used.clone();
    let idle: IdleFn = Arc::new(move |wt, _, _| {
        if wt == inside {
            Idle::No(Busy::Cwd { pid: 42 })
        } else {
            Idle::Yes
        }
    });
    let (ctl, reporter) = blocking(CACHE_TTL);
    let reporter = reporter.with_estimate_wait(Duration::from_millis(20));
    let server = sb
        .server_with_idle(idle)
        .with_space(Box::leak(Box::new(reporter)));

    // The list starts the repository's scan, which is never released until the end.
    ok(&server, "worktrees.list", json!({}));
    ctl.wait_started();
    for (path, status, reason) in [
        (&dirty, "skipped", json!("protected")),
        (&used, "skipped", json!("busy")),
        (&done, "removed", Value::Null),
    ] {
        let id = &ids[path];
        let p = ok(
            &server,
            "worktrees.remove",
            json!({"worktree_id": id, "dry_run": true}),
        );
        assert_eq!(p["preview"]["estimated_reclaimable_bytes"], 0, "{p}");
        let r = ok(&server, "worktrees.remove", json!({"worktree_id": id}));
        assert_eq!(r["result"]["status"], status, "{r}");
        assert_eq!(r["result"]["reason"], reason, "{r}");
        assert_eq!(path.exists(), status == "skipped", "{r}");
    }
    assert!(dirty.join("notes.txt").is_file());
    ctl.release();
}

/// Issue #638: a scan holds files open in the worktrees, which the idle check can read as
/// in use, and it takes as long as the repository is big. A removal starts none.
#[test]
fn a_removal_and_its_preview_start_no_space_scan() {
    use crate::space_report::{controlled::blocking, CACHE_TTL};

    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let done = sb.merged(&main, "wts/done", "done");
    let (server, _, ids) = sb.enrolled_server(&main);
    let id = &ids[&done];
    let (_ctl, reporter) = blocking(CACHE_TTL);
    let server = server.with_space(Box::leak(Box::new(reporter)));

    let p = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": id, "dry_run": true}),
    );
    assert_eq!(p["preview"]["estimated_reclaimable_bytes"], 0, "{p}");
    let r = ok(&server, "worktrees.remove", json!({"worktree_id": id}));
    assert_eq!(r["result"]["status"], "removed", "{r}");
    let repo = server.registry().repos().unwrap().remove(0);
    assert!(
        !server.space.was_measured(&repo.common_dir),
        "no scan was queued or run"
    );
}

#[test]
fn preview_then_remove_leaves_the_same_git_state_as_plain_git() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let done = sb.merged(&main, "wts/done", "done");
    // The twin gets the same history and a plain `git worktree remove`.
    let twin = sb.repo("twin");
    let twin_done = sb.merged(&twin, "wts/twin-done", "done");

    let (server, repo, ids) = sb.enrolled_server(&main);
    let id = &ids[&done];

    // Preview: nothing changes.
    let before = git_state(&sb, &main);
    let p = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": id, "dry_run": true}),
    );
    assert_eq!(p["dry_run"], true);
    assert_eq!(p["result"], Value::Null);
    assert_eq!(p["preview"]["worktree_id"], *id);
    assert_eq!(p["preview"]["path"], done.to_str().unwrap());
    assert_eq!(p["preview"]["blockers"], json!([]));
    assert_eq!(
        p["preview"]["local_data"],
        json!({"staged_files": 0, "unstaged_files": 0, "untracked_files": 0, "ignored_files": 0})
    );
    assert!(done.join("done.txt").is_file());
    assert_eq!(git_state(&sb, &main), before);

    // The cleanup list offers it as ready and selectable.
    let c = ok(&server, "cleanup.candidates", json!({"repo_id": repo}));
    let rows = c["candidates"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{c}");
    assert_eq!(rows[0]["worktree"]["id"], *id);
    assert_eq!(rows[0]["worktree"]["cleanup"]["group"], "ready_to_remove");
    assert_eq!(rows[0]["selectable"], true);

    // Remove.
    let r = ok(&server, "worktrees.remove", json!({"worktree_id": id}));
    assert_eq!(r["dry_run"], false);
    assert_eq!(r["result"]["status"], "removed", "{r}");
    assert_eq!(r["result"]["reason"], Value::Null);
    assert!(
        r["result"]["measured_reclaimed_bytes"].is_u64() || cfg!(not(target_os = "macos")),
        "a single removal reports a free-space reading: {r}"
    );
    assert!(!done.exists(), "directory gone");

    // Plain Git does the same on the twin; the Git state matches.
    sb.git(&twin, &["worktree", "remove", twin_done.to_str().unwrap()]);
    let (listed, branches) = git_state(&sb, &main);
    let (twin_listed, twin_branches) = git_state(&sb, &twin);
    assert_eq!(listed, vec!["<repo>".to_owned()]);
    assert_eq!(twin_listed, vec!["<repo>".to_owned()]);
    assert_eq!(
        branches, twin_branches,
        "the branch is kept, as plain Git keeps it"
    );
    assert!(branches.contains(&"done".to_owned()));
    assert_eq!(sb.git(&main, &["status", "--porcelain"]), "");

    // The registry is not written by the handler; the next pass observes the removal.
    assert!(server
        .registry()
        .worktree(&WorktreeId::new(id.clone()))
        .unwrap()
        .is_some());
}

/// #949: the list, the cleanup candidates and the dry run all see an edit that only plain
/// Git's filter run keeps (Apple's launcher sets `SDKROOT` for filters), and a clean
/// control stays ready.
#[test]
#[cfg(target_os = "macos")]
fn an_edit_only_plain_git_sees_through_a_filter_is_not_offered_as_ready() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    sb.git(
        &main,
        &[
            "config",
            "filter.sdk.clean",
            "grep -vF \"SDKROOT=$SDKROOT\"",
        ],
    );
    std::fs::write(main.join(".gitattributes"), "config filter=sdk\n").unwrap();
    sb.commit_file(&main, "config", "name=demo\n");
    let wt = sb.merged(&main, "wts/done", "done");
    let sdk = sb.git(&wt, &["-c", "alias.e=!printf %s \"$SDKROOT\"", "e"]);
    assert!(!sdk.is_empty(), "plain Git sets SDKROOT on this host");
    // Each write gets its own old mtime. That alone makes Git run the filter again: the size
    // stays the same, and Git compares the change time in whole seconds, so it takes a write in
    // the same second for no change.
    let mtime = std::cell::Cell::new(1_000_000);
    let write = |value: &str| {
        mtime.set(mtime.get() + 1);
        let path = wt.join("config");
        std::fs::write(&path, format!("name=demo\nSDKROOT={value}\n")).unwrap();
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(mtime.get()))
            .unwrap();
    };
    write(&sdk);
    sb.git(&wt, &["add", "config"]);

    let (server, repo, ids) = sb.enrolled_server(&main);
    let id = &ids[&wt];
    for (value, unstaged, ready) in [(sdk.clone(), 0, true), ("x".repeat(sdk.len()), 1, false)] {
        write(&value);
        let p = ok(
            &server,
            "worktrees.remove",
            json!({"worktree_id": id, "dry_run": true}),
        );
        assert_eq!(
            p["preview"]["local_data"]["unstaged_files"], unstaged,
            "{p}"
        );
        let seen = ok(&server, "worktrees.inspect", json!({"worktree_id": id}));
        assert_eq!(
            seen["worktree"]["cleanup"]["group"] == "ready_to_remove",
            ready,
            "{seen}"
        );
        // The list and candidates show the last look: the one `inspect` just made.
        let c = ok(&server, "cleanup.candidates", json!({"repo_id": repo}));
        assert_eq!(c["candidates"][0]["selectable"], ready, "{c}");
        let list = ok(&server, "worktrees.list", json!({"repo_id": repo}));
        let row = list["worktrees"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["id"] == id.as_str())
            .unwrap();
        assert_eq!(
            row["cleanup"]["group"] == "ready_to_remove",
            ready,
            "{list}"
        );
    }
    assert!(wt.join("config").is_file());
}

#[test]
fn normal_removal_refuses_what_it_should_and_changes_nothing() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let dirty = sb.dirty(&main, "wts/dirty", "dirty");
    let locked = sb.merged(&main, "wts/held", "held");
    sb.git(&main, &["worktree", "lock", locked.to_str().unwrap()]);

    let (server, _repo, ids) = sb.enrolled_server(&main);
    // A known positive estimate for #573, independent of concurrent list scans.
    let (ctl, reporter) = crate::space_report::controlled::blocking(crate::space_report::CACHE_TTL);
    let reporter = reporter.with_estimate_wait(Duration::from_secs(10));
    ctl.release();
    let server = server.with_space(Box::leak(Box::new(reporter)));
    ok(&server, "worktrees.list", json!({}));
    let before = git_state(&sb, &main);

    // Local files and unmerged work: skipped, kept for review. The preview names the data.
    let p = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&dirty], "dry_run": true}),
    );
    assert_eq!(p["preview"]["local_data"]["untracked_files"], 1);
    assert_eq!(p["preview"]["blockers"], json!([]));
    let r = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&dirty]}),
    );
    assert_eq!(r["result"]["status"], "skipped");
    assert_eq!(r["result"]["reason"], "protected");
    assert!(dirty.join("notes.txt").is_file());
    // #573 S10: nothing was removed, so nothing was freed: the estimate is not reported
    // as freed bytes (tenet 7). The estimate itself is known and shown for the review.
    assert!(
        p["preview"]["estimated_reclaimable_bytes"]
            .as_u64()
            .unwrap()
            > 0,
        "{p}"
    );
    assert_eq!(r["result"]["estimated_bytes"], 0, "{r}");

    // Main checkout and locked worktrees: the protected error, in a dry run's blockers too.
    assert_eq!(
        err_kind(
            &server,
            "worktrees.remove",
            json!({"worktree_id": ids[&main]})
        ),
        "protected"
    );
    let m = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&main], "dry_run": true}),
    );
    assert_eq!(m["preview"]["blockers"], json!(["main"]));
    assert_eq!(
        err_kind(
            &server,
            "worktrees.remove",
            json!({"worktree_id": ids[&locked]})
        ),
        "protected"
    );
    assert!(locked.is_dir() && main.join("README").is_file());

    // Unknown id and a bad request.
    assert_eq!(
        err_kind(
            &server,
            "worktrees.remove",
            json!({"worktree_id": "wt_nope"})
        ),
        "changed"
    );
    assert_eq!(
        err_kind(
            &server,
            "worktrees.remove",
            json!({"worktree_id": ids[&dirty], "dry_run": "yes"})
        ),
        "invalid_params"
    );
    assert_eq!(git_state(&sb, &main), before);
}

/// Audit E S02 (#573): a repository on an absent volume is never read or touched. Its
/// worktrees are answered `skipped`/`unavailable` from the registry alone, and the reply says
/// nothing was freed.
#[test]
fn a_repository_on_an_absent_volume_is_never_touched() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.merged(&main, "wts/away", "away");
    let (server, repo, ids) = sb.enrolled_server(&main);
    let id = &ids[&wt];

    // The volume the repository was on is gone: what the path resolves to now is on another
    // device than the one recorded, and the repository folder is no longer there.
    let elsewhere = sb.root.join("unmounted");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::rename(&main, elsewhere.join("proj")).unwrap();
    {
        let mut reg = server.registry();
        let rid = tadpole_core::types::RepoId::new(repo.clone());
        let mut record = reg.repo(&rid).unwrap().expect("the repository");
        record.volume = VolumeId(std::fs::metadata(&sb.root).unwrap().dev().wrapping_add(1));
        // A device change alone now describes a remount of the same disk.
        record.volume_uuid = record.volume_uuid.map(|id| id ^ 1);
        reg.upsert_repo(&record).unwrap();
    }

    // No look, no Git, no look at the disk: the answer comes from the absent volume alone.
    let r = ok(
        &server,
        "worktrees.forceRemove",
        json!({"worktree_id": id, "confirm_path": wt.to_str().unwrap()}),
    );
    assert_eq!(r["result"]["status"], "skipped", "{r}");
    assert_eq!(r["result"]["reason"], "unavailable", "{r}");
    assert_eq!(r["result"]["estimated_bytes"], 0, "{r}");
    assert!(wt.join("away.txt").is_file(), "nothing was touched");
}

/// Issue #528 on the wire. Git stops part-way (a read-only folder inside an ignored one):
/// the worktree is unregistered and its folder stays. The reply must not say Git refused,
/// and the journal keeps the removal open so `tadpole doctor` keeps showing the folder.
#[test]
fn a_removal_git_stops_part_way_is_not_answered_as_git_refused() {
    use std::os::unix::fs::PermissionsExt;
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/cached", "cached");
    std::fs::write(wt.join(".gitignore"), "cache/\n").unwrap();
    std::fs::write(wt.join("cached.txt"), "work\n").unwrap();
    sb.git(&wt, &["add", "-A"]);
    sb.git(&wt, &["commit", "-q", "-m", "cached"]);
    sb.git(&main, &["merge", "-q", "--no-ff", "-m", "cached", "cached"]);
    let ro = wt.join("cache/ro");
    std::fs::create_dir_all(&ro).unwrap();
    std::fs::write(ro.join("f"), "x").unwrap();
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();

    let (server, _repo, ids) = sb.enrolled_server(&main);
    let p = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&wt], "dry_run": true}),
    );
    assert_eq!(p["preview"]["blockers"], json!([]), "{p}");
    let r = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&wt]}),
    );
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755)).unwrap();

    // Plain Git: no longer listed; the folder is still there.
    let (listed, _) = git_state(&sb, &main);
    assert!(!listed.iter().any(|p| p.ends_with("cached")), "{listed:?}");
    assert!(ro.join("f").exists());
    assert_eq!(r["result"]["status"], "failed", "{r}");
    assert_ne!(r["result"]["reason"], "git_refused", "{r}");
    assert_eq!(r["result"]["reason"], "error", "{r}");
    let open = tadpole_core::clone::removals::open_removals(&main.join(".git")).open;
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(open[0].path.as_deref(), Some(wt.as_path()));
}

#[test]
fn a_paused_repository_is_not_touched() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let done = sb.merged(&main, "wts/done", "done");
    let (server, repo, ids) = sb.enrolled_server(&main);
    ok(&server, "repos.pause", json!({"repo_id": repo}));

    assert_eq!(
        err_kind(
            &server,
            "worktrees.remove",
            json!({"worktree_id": ids[&done]})
        ),
        "protected"
    );
    let r = ok(
        &server,
        "cleanup.remove",
        json!({"worktree_ids": [ids[&done]]}),
    );
    assert_eq!(r["removed"], json!([]));
    assert_eq!(r["skipped"][0]["reason"], "protected");
    let f = ok(
        &server,
        "worktrees.forceRemove",
        json!({"worktree_id": ids[&done], "confirm_path": done.to_str().unwrap()}),
    );
    assert_eq!(f["result"]["status"], "skipped");
    assert_eq!(f["result"]["reason"], "protected");
    assert!(done.join("done.txt").is_file());
    // Paused repositories are not offered for cleanup.
    let c = ok(&server, "cleanup.candidates", json!({}));
    assert_eq!(c["candidates"], json!([]));
}

/// Every error a handler answers is one the schema declares for that method (or a
/// transport error), so a client written from the schema can handle it.
#[test]
fn errors_are_the_kinds_the_schema_declares() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let dirty = sb.dirty(&main, "wts/dirty", "dirty");
    let (server, _repo, ids) = sb.enrolled_server(&main);
    let s = schema();
    let declared = |method: &str, kind: &str| {
        s["x-methods"][method]["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k == kind)
            || s["x-transport-errors"].as_array().unwrap().iter().any(|k| k == kind)
            // Malformed params are `invalid_params` for every method.
            || kind == "invalid_params"
    };
    for (method, params) in [
        ("worktrees.remove", json!({"worktree_id": "wt_nope"})),
        ("worktrees.remove", json!({"worktree_id": ids[&main]})),
        (
            "worktrees.forceRemove",
            json!({"worktree_id": "wt_nope", "confirm_path": "/x"}),
        ),
        (
            "worktrees.forceRemove",
            json!({"worktree_id": ids[&dirty], "confirm_path": "/x"}),
        ),
        (
            "worktrees.forceRemove",
            json!({"worktree_id": ids[&main], "confirm_path": "/x"}),
        ),
        ("cleanup.candidates", json!({"repo_id": "repo_nope"})),
        ("cleanup.remove", json!({"worktree_ids": ["wt_nope"]})),
    ] {
        let reply = rpc(&server, method, params.clone());
        if let Some(kind) = reply["error"]["data"]["kind"].as_str() {
            assert!(
                declared(method, kind),
                "{method} {params}: undeclared {kind}"
            );
        }
    }
}

// ---- bound to what was shown ----------------------------------------------

/// A destructive call acts only on a review a dry run kept, and the engine rechecks the
/// worktree against it. Without one, or after a change, nothing is deleted.
#[test]
fn destructive_calls_need_the_review_the_user_was_shown() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    // `*.log` is ignored but is not something the secrets check holds back.
    std::fs::write(main.join(".git/info/exclude"), "*.log\n").unwrap();
    let done = sb.merged(&main, "wts/done", "done");
    let late = sb.merged(&main, "wts/late", "late");
    let dirty = sb.dirty(&main, "wts/dirty", "dirty");
    let (server, _repo, ids) = sb.enrolled_server(&main);

    // Never previewed: normal, bulk and force all delete nothing.
    assert_eq!(
        err_kind(
            &server,
            "worktrees.remove",
            json!({"worktree_id": ids[&done]})
        ),
        "changed"
    );
    let b = ok(
        &server,
        "cleanup.remove",
        json!({"worktree_ids": [ids[&done], ids[&dirty]]}),
    );
    assert_eq!(b["removed"], json!([]));
    assert_eq!(b["skipped"].as_array().unwrap().len(), 2);
    assert!(b["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["worktree_id"] == ids[&done] && r["reason"] == "changed"));
    let f = ok(
        &server,
        "worktrees.forceRemove",
        json!({"worktree_id": ids[&dirty], "confirm_path": dirty.to_str().unwrap()}),
    );
    assert_eq!(
        (
            f["result"]["status"].as_str(),
            f["result"]["reason"].as_str()
        ),
        (Some("skipped"), Some("changed"))
    );
    assert!(done.is_dir() && dirty.join("notes.txt").is_file());

    // Previewed, then a file the preview did not show appears: withdrawn, nothing deleted,
    // and the used-up review cannot be retried.
    ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&late], "dry_run": true}),
    );
    std::fs::write(late.join("build.log"), "new\n").unwrap();
    assert_eq!(
        err_kind(
            &server,
            "worktrees.remove",
            json!({"worktree_id": ids[&late]})
        ),
        "changed"
    );
    assert!(late.join("build.log").is_file());
    assert_eq!(
        err_kind(
            &server,
            "worktrees.remove",
            json!({"worktree_id": ids[&late]})
        ),
        "changed",
        "a withdrawn review is gone; preview again"
    );
    // The same for a cleanup selection.
    ok(
        &server,
        "cleanup.remove",
        json!({"worktree_ids": [ids[&done]], "dry_run": true}),
    );
    let _ = std::fs::write(done.join("later.log"), "new\n");
    let r = ok(
        &server,
        "cleanup.remove",
        json!({"worktree_ids": [ids[&done]]}),
    );
    assert_eq!(r["removed"], json!([]), "{r}");
    assert_eq!(r["skipped"][0]["reason"], "changed");
    assert!(done.join("later.log").is_file());

    // A fresh preview of what is there now is what gets removed.
    ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&late], "dry_run": true}),
    );
    let r = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&late]}),
    );
    assert_eq!(r["result"]["status"], "removed", "{r}");
    assert!(!late.exists());

    // Force: the review is used up by the attempt, so a withdrawn request cannot be
    // retried without a new preview.
    ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&dirty], "dry_run": true}),
    );
    std::fs::write(dirty.join("notes.txt"), "edited\n").unwrap();
    let w = ok(
        &server,
        "worktrees.forceRemove",
        json!({"worktree_id": ids[&dirty], "confirm_path": dirty.to_str().unwrap()}),
    );
    assert_eq!(w["result"]["reason"], "changed");
    let again = ok(
        &server,
        "worktrees.forceRemove",
        json!({"worktree_id": ids[&dirty], "confirm_path": dirty.to_str().unwrap()}),
    );
    assert_eq!(again["result"]["status"], "skipped");
    assert!(dirty.join("notes.txt").is_file());
}

/// Invariant 10 (#570): a kept review is used up by the call that goes ahead with it, and a
/// new dry run replaces the old one. Each case changes the worktree so the first call does
/// not delete, then puts it back exactly as reviewed: only the use-up rule stops a second
/// call from deleting on the old review.
#[test]
fn a_kept_review_authorises_one_call_only() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    std::fs::write(main.join(".git/info/exclude"), "*.log\n").unwrap();
    let forced = sb.dirty(&main, "wts/forced", "forced");
    let bulk = sb.merged(&main, "wts/bulk", "bulk");
    let swapped = sb.merged(&main, "wts/swapped", "swapped");
    let (server, _repo, ids) = sb.enrolled_server(&main);

    // Force: the review is used up by a call that was withdrawn.
    ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&forced], "dry_run": true}),
    );
    std::fs::write(forced.join("more.txt"), "new\n").unwrap();
    let w = ok(
        &server,
        "worktrees.forceRemove",
        json!({"worktree_id": ids[&forced], "confirm_path": forced.to_str().unwrap()}),
    );
    assert_eq!(w["result"]["reason"], "changed", "{w}");
    std::fs::remove_file(forced.join("more.txt")).unwrap();
    let again = ok(
        &server,
        "worktrees.forceRemove",
        json!({"worktree_id": ids[&forced], "confirm_path": forced.to_str().unwrap()}),
    );
    assert_eq!(
        (
            again["result"]["status"].as_str(),
            again["result"]["reason"].as_str()
        ),
        (Some("skipped"), Some("changed")),
        "{again}"
    );
    assert!(forced.join("notes.txt").is_file());

    // Cleanup: the offer is used up by a call that was withdrawn.
    ok(
        &server,
        "cleanup.remove",
        json!({"worktree_ids": [ids[&bulk]], "dry_run": true}),
    );
    std::fs::write(bulk.join("later.log"), "new\n").unwrap();
    let r = ok(
        &server,
        "cleanup.remove",
        json!({"worktree_ids": [ids[&bulk]]}),
    );
    assert_eq!(r["skipped"][0]["reason"], "changed", "{r}");
    std::fs::remove_file(bulk.join("later.log")).unwrap();
    let r = ok(
        &server,
        "cleanup.remove",
        json!({"worktree_ids": [ids[&bulk]]}),
    );
    assert_eq!(r["removed"], json!([]), "{r}");
    assert_eq!(r["skipped"][0]["reason"], "changed", "{r}");
    assert!(bulk.is_dir());

    // A dry run replaces the older review: one that found the worktree removable, then one
    // that found only force would do. The first confirmation is gone.
    ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&swapped], "dry_run": true}),
    );
    std::fs::write(swapped.join("scratch.txt"), "mine\n").unwrap();
    let p = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&swapped], "dry_run": true}),
    );
    assert_eq!(p["preview"]["local_data"]["untracked_files"], 1, "{p}");
    std::fs::remove_file(swapped.join("scratch.txt")).unwrap();
    assert_eq!(
        err_kind(
            &server,
            "worktrees.remove",
            json!({"worktree_id": ids[&swapped]})
        ),
        "changed"
    );
    assert!(swapped.join("swapped.txt").is_file());
    let (listed, _) = git_state(&sb, &main);
    assert_eq!(listed.len(), 4, "nothing was removed: {listed:?}");
}

/// Issue #531 F5: a kept `worktrees.remove` review is used up by a call that the fresh
/// check refused, not only by one it allowed. Without that, the later call removes on the
/// old review with no second preview.
#[test]
fn a_refused_apply_uses_up_the_kept_review() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.merged(&main, "wts/feat", "feat");
    let (server, _repo, ids) = sb.enrolled_server(&main);

    let p = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&wt], "dry_run": true}),
    );
    assert_eq!(p["preview"]["blockers"], json!([]), "{p}");
    // A file appears: the apply is refused, nothing is removed.
    std::fs::write(wt.join("notes.txt"), "mine\n").unwrap();
    let r = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&wt]}),
    );
    assert_eq!(
        (
            r["result"]["status"].as_str(),
            r["result"]["reason"].as_str()
        ),
        (Some("skipped"), Some("protected")),
        "{r}"
    );
    assert!(wt.join("notes.txt").is_file());
    // It goes away again: the old review is spent, so nothing is removed without a
    // second preview.
    std::fs::remove_file(wt.join("notes.txt")).unwrap();
    assert_eq!(
        err_kind(
            &server,
            "worktrees.remove",
            json!({"worktree_id": ids[&wt]})
        ),
        "changed"
    );
    assert!(wt.join("feat.txt").is_file(), "nothing was removed");
    // A fresh preview still works.
    ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&wt], "dry_run": true}),
    );
    let r = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&wt]}),
    );
    assert_eq!(r["result"]["status"], "removed", "{r}");
}

/// Issue #531 F5, the preview-error path: an apply whose fresh look fails (the worktree is
/// no longer registered) uses up the kept review too. Git may later register the same
/// path again under the same admin name (and so the same id); that is not what was shown.
#[test]
fn an_apply_whose_look_fails_uses_up_the_kept_review() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.merged(&main, "wts/feat", "feat");
    let (server, _repo, ids) = sb.enrolled_server(&main);

    ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&wt], "dry_run": true}),
    );
    sb.git(&main, &["worktree", "remove", wt.to_str().unwrap()]);
    assert_eq!(
        err_kind(
            &server,
            "worktrees.remove",
            json!({"worktree_id": ids[&wt]})
        ),
        "changed"
    );
    // The same path and branch come back under the same admin name.
    sb.git(
        &main,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "feat"],
    );
    assert_eq!(
        err_kind(
            &server,
            "worktrees.remove",
            json!({"worktree_id": ids[&wt]})
        ),
        "changed"
    );
    assert!(wt.join("feat.txt").is_file(), "nothing was removed");
}

/// Issue #531 F8: a removal that could not be journaled first never ran Git, so it is
/// not `git_refused` and not a `failed` "Git may have deleted part of it": it is skipped
/// with `error`, and nothing is touched. For all three destructive calls.
#[test]
fn a_removal_that_cannot_be_journaled_is_skipped_not_git_refused() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let one = sb.merged(&main, "wts/one", "one");
    let bulk = sb.merged(&main, "wts/bulk", "bulk");
    let forced = sb.dirty(&main, "wts/forced", "forced");
    let (server, _repo, ids) = sb.enrolled_server(&main);
    for wt in [&one, &forced] {
        ok(
            &server,
            "worktrees.remove",
            json!({"worktree_id": ids[wt], "dry_run": true}),
        );
    }
    ok(
        &server,
        "cleanup.remove",
        json!({"worktree_ids": [ids[&bulk]], "dry_run": true}),
    );
    // The journal cannot be written: its file is a directory.
    std::fs::create_dir_all(main.join(".git/tadpole/removals.log")).unwrap();

    let r = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&one]}),
    );
    let f = ok(
        &server,
        "worktrees.forceRemove",
        json!({"worktree_id": ids[&forced], "confirm_path": forced.to_str().unwrap()}),
    );
    let c = ok(
        &server,
        "cleanup.remove",
        json!({"worktree_ids": [ids[&bulk]]}),
    );
    for (what, result) in [("remove", &r["result"]), ("force", &f["result"])] {
        assert_eq!(
            (result["status"].as_str(), result["reason"].as_str()),
            (Some("skipped"), Some("error")),
            "{what}: {result}"
        );
    }
    assert_eq!(c["removed"], json!([]), "{c}");
    assert_eq!(c["failed"], json!([]), "{c}");
    assert_eq!(c["skipped"][0]["reason"], "error", "{c}");
    assert!(one.join("one.txt").is_file() && bulk.join("bulk.txt").is_file());
    assert!(forced.join("notes.txt").is_file());
    let (listed, _) = git_state(&sb, &main);
    assert_eq!(listed.len(), 4, "nothing was removed: {listed:?}");
}

/// Issue #531 F7: `cleanup.remove` reports a removed worktree by the registry's path, as
/// it reports skipped and failed ones, not by Git's spelling of it. A worktree that was
/// removed is never missing from all three lists.
#[test]
fn cleanup_reports_a_removed_worktree_whose_path_git_spells_differently() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.merged(&main, "wts/feat", "feat");
    let (server, _repo, ids) = sb.enrolled_server(&main);
    // The registry holds the same place, spelled another way.
    let id = WorktreeId::new(ids[&wt].clone());
    let mut reg = server.registry();
    let mut row = reg.worktree(&id).unwrap().unwrap();
    row.path = wt.join("..").join("feat");
    reg.upsert_worktree(&row).unwrap();
    drop(reg);

    let p = ok(
        &server,
        "cleanup.remove",
        json!({"worktree_ids": [ids[&wt]], "dry_run": true}),
    );
    assert_eq!(p["removed"].as_array().unwrap().len(), 1, "{p}");
    let r = ok(
        &server,
        "cleanup.remove",
        json!({"worktree_ids": [ids[&wt]]}),
    );
    assert!(!wt.exists(), "{r}");
    assert_eq!(r["removed"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(r["removed"][0]["worktree_id"], ids[&wt], "{r}");
    assert_eq!(r["skipped"], json!([]), "{r}");
    assert_eq!(r["failed"], json!([]), "{r}");
}

// ---- force removal ----------------------------------------------------------

#[test]
fn force_on_a_dirty_worktree_needs_the_exact_path() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let dirty = sb.dirty(&main, "wts/dirty", "dirty");
    let (server, _repo, ids) = sb.enrolled_server(&main);
    let id = &ids[&dirty];

    // Without a confirmation, or with the wrong one, nothing is deleted.
    for typed in [
        "/not/the/path",
        &format!("{}/", dirty.to_str().unwrap()),
        "/",
    ] {
        assert_eq!(
            err_kind(
                &server,
                "worktrees.forceRemove",
                json!({"worktree_id": id, "confirm_path": typed})
            ),
            "confirmation_mismatch",
            "{typed}"
        );
    }
    assert_eq!(
        err_kind(&server, "worktrees.forceRemove", json!({"worktree_id": id})),
        "invalid_params"
    );
    assert_eq!(
        err_kind(
            &server,
            "worktrees.forceRemove",
            json!({"worktree_id": id, "confirm_path": "relative"})
        ),
        "invalid_params"
    );
    assert!(dirty.join("notes.txt").is_file(), "still there");
    assert!(sb.git(&main, &["worktree", "list"]).contains("dirty"));

    // The review the user was shown binds the confirmation: an edit after the preview
    // withdraws the removal.
    let p = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": id, "dry_run": true}),
    );
    assert_eq!(p["preview"]["local_data"]["untracked_files"], 1);
    std::fs::write(dirty.join("notes.txt"), "edited after the preview\n").unwrap();
    let w = ok(
        &server,
        "worktrees.forceRemove",
        json!({"worktree_id": id, "confirm_path": dirty.to_str().unwrap()}),
    );
    assert_eq!(w["result"]["status"], "skipped");
    assert_eq!(w["result"]["reason"], "changed");
    assert!(
        dirty.join("notes.txt").is_file(),
        "withdrawn, nothing deleted"
    );

    // Reviewed again and typed exactly: removed, and the branch stays.
    ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": id, "dry_run": true}),
    );
    let r = ok(
        &server,
        "worktrees.forceRemove",
        json!({"worktree_id": id, "confirm_path": dirty.to_str().unwrap()}),
    );
    assert_eq!(r["result"]["status"], "removed", "{r}");
    assert!(!dirty.exists());
    let (listed, branches) = git_state(&sb, &main);
    assert_eq!(listed, vec!["<repo>".to_owned()]);
    assert!(branches.contains(&"dirty".to_owned()), "branch kept");
}

/// #1057: a submodule's repository goes with the worktree, and with it any commit made there.
/// The worktree is clean and on a branch, so without this the preview said nothing is at risk.
#[test]
fn a_submodule_is_named_in_the_preview_that_force_removal_is_confirmed_on() {
    let sb = Sandbox::new();
    let lib = sb.repo("lib");
    let main = sb.repo("proj");
    let wt = sb.merged(&main, "wts/sub", "sub");
    let dep = wt.join("dep");
    sb.git(
        &wt,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            lib.to_str().unwrap(),
            "dep",
        ],
    );
    sb.commit_file(&dep, "only-here.txt", "unpushed\n");
    sb.git(&wt, &["add", "-A"]);
    sb.git(&wt, &["commit", "-q", "-m", "use the submodule"]);
    let (server, _repo, ids) = sb.enrolled_server(&main);
    let id = &ids[&wt];

    let p = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": id, "dry_run": true}),
    );
    let preview = &p["preview"];
    assert_eq!(preview["blockers"], json!([]), "force is offered: {p}");
    assert_eq!(
        preview["nested_repositories"],
        json!([dep.to_str().unwrap()]),
        "{p}"
    );
    assert_eq!(
        preview["commits_at_risk"],
        Value::Null,
        "the submodule's commits are not counted, so the number is not 0: {p}"
    );
    let r = ok(&server, "worktrees.remove", json!({"worktree_id": id}));
    assert_eq!(r["result"]["status"], "skipped", "{r}");
    assert!(dep.join("only-here.txt").is_file());

    // Git is told not to show changes in it. They are deleted all the same.
    let hide = ["config", "-f", ".gitmodules", "submodule.dep.ignore", "all"];
    sb.git(&wt, &hide);
    sb.git(&wt, &["commit", "-qam", "hide changes"]);
    std::fs::write(dep.join("only-here.txt"), "not committed\n").unwrap();
    let p = server_preview(&server, id);
    assert_eq!(p["local_data"]["unstaged_files"], 1, "{p}");
}

/// #1057: when the worktree cannot be read well enough to say what force would delete, force
/// refuses. The preview must say so too, not show that nothing is at risk.
#[test]
fn a_worktree_force_cannot_read_is_not_shown_as_holding_nothing() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/sub", "sub");
    fs::write(wt.join("work.txt"), "not committed\n").unwrap();
    let admin = sb.git(&wt, &["rev-parse", "--absolute-git-dir"]);
    let modules = Path::new(&admin).join("modules");
    fs::create_dir(&modules).unwrap();
    let mode = |m| fs::set_permissions(&modules, fs::Permissions::from_mode(m)).unwrap();
    let (server, _repo, ids) = sb.enrolled_server(&main);

    mode(0o000);
    let p = server_preview(&server, &ids[&wt]);
    mode(0o700);
    assert_eq!(p["blockers"], json!(["unavailable"]), "{p}");
    assert_eq!(p["commits_at_risk"], Value::Null, "{p}");
}

/// Something else blocks force, so nothing looked for repositories past where the normal
/// check stops. That is not "none".
#[test]
fn commits_are_not_counted_as_none_when_an_ignored_folder_was_not_searched() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/deep", "deep");
    sb.commit_file(&wt, ".gitignore", "deep/\n");
    let bottom = wt.join("deep/".repeat(40));
    std::fs::create_dir_all(&bottom).unwrap();
    std::fs::write(bottom.join("f"), "x").unwrap();
    sb.git(&main, &["worktree", "lock", wt.to_str().unwrap()]);
    let (server, _repo, ids) = sb.enrolled_server(&main);
    let p = server_preview(&server, &ids[&wt]);
    assert_ne!(p["blockers"], json!([]), "{p}");
    assert_eq!(p["commits_at_risk"], Value::Null, "{p}");
}

/// Files in the folder of a submodule that is not checked out are in no Git listing at all.
#[test]
fn files_in_the_folder_of_an_absent_submodule_are_counted() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/sub", "sub");
    let head = sb.git(&wt, &["rev-parse", "HEAD"]);
    let link = format!("160000,{head},dep");
    sb.git(&wt, &["update-index", "--add", "--cacheinfo", &link]);
    std::fs::create_dir(wt.join("dep")).unwrap();
    sb.git(&wt, &["commit", "-q", "-m", "a submodule"]);
    std::fs::write(wt.join("work.txt"), "not committed\n").unwrap();
    let (server, _repo, ids) = sb.enrolled_server(&main);
    let preview = || server_preview(&server, &ids[&wt]);
    let p = preview();
    assert_eq!(p["local_data"]["untracked_files"], 1, "{p}");
    std::fs::write(wt.join("dep/notes"), "not committed\n").unwrap();
    let p = preview();
    assert_eq!(p["local_data"]["untracked_files"], 2, "{p}");
}

/// Two clients can look at one worktree. What the second was shown says nothing about what
/// the first one agreed to.
#[test]
fn a_force_removal_is_confirmed_on_what_that_client_was_shown() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/two", "two");
    std::fs::write(wt.join("work.txt"), "first\n").unwrap();
    let (server, _repo, ids) = sb.enrolled_server(&main);
    let id = &ids[&wt];
    let (a, _a) = server.connect();
    let (b, _b) = server.connect();
    let ask = |conn: &Conn, method: &str, params: Value| -> Value {
        let out = server.handle_line(conn, &req(1, method, params));
        serde_json::from_str::<Value>(&out.lines[0]).unwrap()["result"].clone()
    };
    let look = json!({"worktree_id": id, "dry_run": true});
    let force = json!({"worktree_id": id, "confirm_path": wt.to_str().unwrap()});

    ask(&a, "worktrees.remove", look.clone());
    std::fs::write(wt.join("work.txt"), "second\n").unwrap();
    ask(&b, "worktrees.remove", look.clone());
    let r = ask(&a, "worktrees.forceRemove", force.clone());
    assert_eq!(r["result"]["reason"], "changed", "{r}");
    assert!(wt.join("work.txt").exists());

    // A client that went away agreed to nothing any more.
    ask(&a, "worktrees.remove", look);
    server.disconnect(&a);
    let r = ask(&a, "worktrees.forceRemove", force.clone());
    assert_eq!(r["result"]["reason"], "changed", "{r}");
    // The second client was shown what is there now.
    let r = ask(&b, "worktrees.forceRemove", force);
    assert_eq!(r["result"]["status"], "removed", "{r}");
}

fn server_preview(server: &Server, id: &str) -> Value {
    let params = json!({"worktree_id": id, "dry_run": true});
    ok(server, "worktrees.remove", params)["preview"].clone()
}

/// Audit A F1: a repository inside an ignored directory is named in the preview (as an
/// absolute path, as the schema says), normal removal skips it, and force still works.
#[test]
fn a_repository_inside_an_ignored_directory_is_named_kept_by_remove_and_forceable() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.merged(&main, "wts/held", "held");
    std::fs::write(wt.join(".gitignore"), "vendor/\n").unwrap();
    sb.git(&wt, &["add", "-A"]);
    sb.git(&wt, &["commit", "-q", "-m", "ignore"]);
    sb.git(&main, &["merge", "-q", "--no-ff", "-m", "ignore", "held"]);
    let dep = wt.join("vendor/dep");
    std::fs::create_dir_all(&dep).unwrap();
    sb.git(&dep, &["init", "-q", "-b", "main"]);
    std::fs::write(dep.join("only-here.txt"), "unpushed\n").unwrap();
    sb.git(&dep, &["add", "-A"]);
    sb.git(&dep, &["commit", "-q", "-m", "unpushed"]);
    let (server, _repo, ids) = sb.enrolled_server(&main);
    let id = &ids[&wt];

    let p = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": id, "dry_run": true}),
    );
    assert_eq!(
        p["preview"]["nested_repositories"],
        json!([dep.to_str().unwrap()]),
        "{p}"
    );
    let r = ok(&server, "worktrees.remove", json!({"worktree_id": id}));
    assert_eq!(r["result"]["status"], "skipped", "{r}");
    assert_eq!(r["result"]["reason"], "protected");
    // No force review rides on this reply: the name comes from the normal preview alone.
    assert_eq!(
        r["preview"]["nested_repositories"],
        json!([dep.to_str().unwrap()])
    );
    assert!(dep.join("only-here.txt").is_file());

    ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": id, "dry_run": true}),
    );
    let f = ok(
        &server,
        "worktrees.forceRemove",
        json!({"worktree_id": id, "confirm_path": wt.to_str().unwrap()}),
    );
    assert_eq!(f["result"]["status"], "removed", "{f}");
    assert!(!wt.exists());
}

#[test]
fn force_is_refused_for_main_and_for_a_worktree_normal_removal_can_take() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let done = sb.merged(&main, "wts/done", "done");
    let (server, _repo, ids) = sb.enrolled_server(&main);

    let m = ok(
        &server,
        "worktrees.forceRemove",
        json!({"worktree_id": ids[&main], "confirm_path": main.to_str().unwrap()}),
    );
    assert_eq!(m["result"]["status"], "skipped");
    assert_eq!(m["result"]["reason"], "protected");
    assert!(main.join("README").is_file());
    // Nothing to force: normal removal works, so force does not run.
    let r = ok(
        &server,
        "worktrees.forceRemove",
        json!({"worktree_id": ids[&done], "confirm_path": done.to_str().unwrap()}),
    );
    assert_eq!(r["result"]["status"], "skipped");
    assert!(done.join("done.txt").is_file());
}

// ---- cleanup ----------------------------------------------------------------

#[test]
fn cleanup_offers_and_removes_only_what_is_ready() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let a = sb.merged(&main, "wts/a", "a");
    let b = sb.merged(&main, "wts/b", "b");
    let dirty = sb.dirty(&main, "wts/dirty", "dirty");
    let (server, repo, ids) = sb.enrolled_server(&main);

    let c = ok(&server, "cleanup.candidates", json!({"repo_id": repo}));
    let by_path = |path: &Path| -> Value {
        c["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["worktree"]["path"] == path.to_str().unwrap())
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert_eq!(
        by_path(&a)["worktree"]["cleanup"]["group"],
        "ready_to_remove"
    );
    assert_eq!(by_path(&a)["selectable"], true);
    assert_eq!(
        by_path(&dirty)["worktree"]["cleanup"]["group"],
        "needs_review"
    );
    assert_eq!(by_path(&dirty)["selectable"], false);
    assert_eq!(
        by_path(&main),
        Value::Null,
        "the main checkout is not a candidate"
    );
    // The group filter, and a bad one.
    let ready = ok(
        &server,
        "cleanup.candidates",
        json!({"groups": ["ready_to_remove"]}),
    );
    assert_eq!(ready["candidates"].as_array().unwrap().len(), 2);
    for bad in [
        json!([]),
        json!(["ready_to_remove", "ready_to_remove"]),
        json!(["nope"]),
    ] {
        assert_eq!(
            err_kind(&server, "cleanup.candidates", json!({"groups": bad})),
            "invalid_params"
        );
    }

    // Preview of a selection that includes the dirty one: nothing is removed.
    let all = json!([ids[&a], ids[&b], ids[&dirty]]);
    let p = ok(
        &server,
        "cleanup.remove",
        json!({"worktree_ids": all, "dry_run": true}),
    );
    assert_eq!(p["dry_run"], true);
    assert_eq!(p["removed"].as_array().unwrap().len(), 2);
    assert_eq!(p["skipped"].as_array().unwrap().len(), 1);
    assert_eq!(p["skipped"][0]["worktree_id"], ids[&dirty]);
    assert!(a.is_dir() && b.is_dir() && dirty.is_dir());

    // The real run removes the two and leaves the dirty one.
    assert_eq!(
        p["measured_reclaimed_bytes"], 0,
        "a dry run measures nothing"
    );
    let r = ok(&server, "cleanup.remove", json!({"worktree_ids": all}));
    assert_eq!(r["dry_run"], false);
    // The total is a free-space reading, not a literal; items are not attributed.
    assert!(r["measured_reclaimed_bytes"].is_u64(), "{r}");
    for item in r["removed"].as_array().unwrap() {
        assert_eq!(item["measured_reclaimed_bytes"], Value::Null);
    }
    assert_eq!(r["removed"].as_array().unwrap().len(), 2, "{r}");
    assert_eq!(r["skipped"][0]["worktree_id"], ids[&dirty]);
    assert_eq!(r["skipped"][0]["reason"], "protected");
    assert_eq!(r["failed"], json!([]));
    assert!(!a.exists() && !b.exists());
    assert!(dirty.join("notes.txt").is_file());
    let (listed, branches) = git_state(&sb, &main);
    assert_eq!(listed.len(), 2, "main and the dirty worktree: {listed:?}");
    assert!(branches.contains(&"a".to_owned()) && branches.contains(&"b".to_owned()));

    // Bad requests.
    assert_eq!(
        err_kind(&server, "cleanup.remove", json!({"worktree_ids": []})),
        "invalid_params"
    );
    assert_eq!(
        err_kind(
            &server,
            "cleanup.remove",
            json!({"worktree_ids": ["wt_nope"]})
        ),
        "invalid_params"
    );
}

// ---- clean, settled worktrees on a stock Mac (usability blocker B1) -----------

/// The idle detector as a stock Mac gives it, with the settle clock injected: for the
/// first `settle` seconds something changed in the worktree; after that the strict policy
/// cannot describe some root-owned processes (unknown) and the lenient one finds nothing,
/// unless a describable process holds the worktree.
struct Detector {
    elapsed: Arc<std::sync::atomic::AtomicU64>,
    holder: Arc<std::sync::atomic::AtomicBool>,
}

impl Detector {
    fn new() -> Self {
        Self {
            elapsed: Arc::default(),
            holder: Arc::default(),
        }
    }

    fn pass_the_settle(&self) {
        self.elapsed.store(
            tadpole_core::classify::activity::DEFAULT_SETTLE.as_secs() + 1,
            std::sync::atomic::Ordering::SeqCst,
        );
    }

    fn idle_fn(&self) -> IdleFn {
        use std::sync::atomic::Ordering::SeqCst;
        let (elapsed, holder) = (self.elapsed.clone(), self.holder.clone());
        Arc::new(move |_, settle, policy| {
            assert_eq!(
                settle,
                tadpole_core::classify::activity::DEFAULT_SETTLE,
                "the five-minute settle is kept"
            );
            if elapsed.load(SeqCst) < settle.as_secs() {
                return Idle::No(tadpole_core::clone::idle::Busy::RecentChange);
            }
            match policy {
                IdlePolicy::Strict => {
                    Idle::Unknown(tadpole_core::clone::idle::UnknownReason::Permission)
                }
                IdlePolicy::IgnoreUnreadableOtherUid
                | IdlePolicy::IgnoreUnreadableOtherUidOrSystem
                    if holder.load(SeqCst) =>
                {
                    Idle::No(tadpole_core::clone::idle::Busy::Cwd { pid: 42 })
                }
                IdlePolicy::IgnoreUnreadableOtherUid
                | IdlePolicy::IgnoreUnreadableOtherUidOrSystem => Idle::Yes,
            }
        })
    }
}

/// Enrolled worktrees were quiet for 40 days; these were active a minute ago, so no
/// cleanup rule offers them.
fn active_just_now(server: &Server, ids: &std::collections::BTreeMap<PathBuf, String>) {
    let mut reg = server.registry();
    for id in ids.values() {
        reg.set_last_activity(&WorktreeId::new(id.clone()), Some(repos::now_secs() - 60))
            .unwrap();
    }
}

#[test]
fn a_clean_settled_worktree_is_removed_after_preview_and_confirmation_like_plain_git() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let fresh = sb.linked(&main, "wts/fresh", "fresh");
    let twin = sb.repo("twin");
    let twin_fresh = sb.linked(&twin, "wts/twin-fresh", "fresh");

    let det = Detector::new();
    let server = sb.server_with_idle(det.idle_fn());
    let (repo, ids) = enroll(&server, &main);
    active_just_now(&server, &ids);
    let id = &ids[&fresh];

    // Inside the settle period: refused, and the preview says it is changing.
    let p = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": id, "dry_run": true}),
    );
    assert_eq!(p["preview"]["blockers"], json!(["changing"]));
    let r = ok(&server, "worktrees.remove", json!({"worktree_id": id}));
    assert_eq!(r["result"]["status"], "skipped");
    assert!(fresh.is_dir());

    // Past it: nothing blocks, the preview shows a clean worktree with nothing at risk.
    det.pass_the_settle();
    let before = git_state(&sb, &main);
    let p = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": id, "dry_run": true}),
    );
    assert_eq!(p["preview"]["blockers"], json!([]), "{p}");
    assert_eq!(
        p["preview"]["local_data"],
        json!({"staged_files": 0, "unstaged_files": 0, "untracked_files": 0, "ignored_files": 0})
    );
    assert_eq!(p["preview"]["commits_at_risk"], 0);
    assert!(fresh.is_dir());
    assert_eq!(git_state(&sb, &main), before, "a preview changes nothing");

    // Bulk cleanup keeps its rules: this worktree is not offered there.
    let c = ok(&server, "cleanup.candidates", json!({"repo_id": repo}));
    let row = c["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["worktree"]["id"] == *id)
        .unwrap();
    assert_eq!(row["selectable"], false, "{c}");

    // Confirm: removed, and Git agrees with plain Git on the twin.
    let r = ok(&server, "worktrees.remove", json!({"worktree_id": id}));
    assert_eq!(r["result"]["status"], "removed", "{r}");
    assert_eq!(r["result"]["reason"], Value::Null);
    assert!(!fresh.exists(), "directory gone");
    sb.git(&twin, &["worktree", "remove", twin_fresh.to_str().unwrap()]);
    assert_eq!(git_state(&sb, &main), git_state(&sb, &twin));
    assert!(
        git_state(&sb, &main).1.contains(&"fresh".to_owned()),
        "the branch is kept"
    );
    assert_eq!(sb.git(&main, &["status", "--porcelain"]), "");
}

/// FIX-3, end to end on this host: the REAL idle scan answers (no injected result). Only the
/// settle clock is injected: before "the settle passes" the real scan runs with the asked
/// five minutes (the worktree was just created, so it is changing); afterwards it runs with a
/// zero settle, standing in for five minutes having gone by.
#[test]
fn a_clean_settled_worktree_is_removed_with_the_real_idle_scan() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let fresh = sb.linked(&main, "wts/fresh", "fresh");

    let passed = Arc::new(AtomicBool::new(false));
    let clock = passed.clone();
    let real: IdleFn = Arc::new(move |wt, settle, policy| {
        let settle = if clock.load(SeqCst) {
            Duration::ZERO
        } else {
            settle
        };
        tadpole_core::clone::idle::is_idle_with_policy(wt, settle, policy)
    });
    let server = sb.server_with_idle(real);
    let (_repo, ids) = enroll(&server, &main);
    active_just_now(&server, &ids);
    let id = &ids[&fresh];

    let p = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": id, "dry_run": true}),
    );
    assert_eq!(p["preview"]["blockers"], json!(["changing"]), "{p}");
    assert_eq!(
        ok(&server, "worktrees.remove", json!({"worktree_id": id}))["result"]["status"],
        "skipped"
    );
    assert!(fresh.is_dir());

    passed.store(true, SeqCst);
    let mut preview = Value::Null;
    for _ in 0..200 {
        // A child another test forked can briefly hold a descriptor; poll like the detector tests.
        preview = ok(
            &server,
            "worktrees.remove",
            json!({"worktree_id": id, "dry_run": true}),
        );
        if preview["preview"]["blockers"] == json!([]) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(preview["preview"]["blockers"], json!([]), "{preview}");
    assert!(fresh.is_dir(), "a preview removes nothing");

    let r = ok(&server, "worktrees.remove", json!({"worktree_id": id}));
    assert_eq!(r["result"]["status"], "removed", "{r}");
    assert!(!fresh.exists(), "directory gone");
    assert!(
        git_state(&sb, &main).1.contains(&"fresh".to_owned()),
        "branch kept"
    );
    assert_eq!(sb.git(&main, &["status", "--porcelain"]), "");
}

#[test]
fn the_clean_settled_path_needs_the_kept_review_and_rechecks() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let a = sb.linked(&main, "wts/a", "a");
    let b = sb.linked(&main, "wts/b", "b");
    let det = Detector::new();
    det.pass_the_settle();
    let server = sb.server_with_idle(det.idle_fn());
    let (_repo, ids) = enroll(&server, &main);
    active_just_now(&server, &ids);

    // Never previewed: nothing is deleted, the user previews again.
    assert_eq!(
        err_kind(&server, "worktrees.remove", json!({"worktree_id": ids[&a]})),
        "changed"
    );
    assert!(a.is_dir());

    // Previewed, then a file appears: refused, nothing deleted.
    ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&a], "dry_run": true}),
    );
    std::fs::write(a.join("late.txt"), "new\n").unwrap();
    let r = ok(&server, "worktrees.remove", json!({"worktree_id": ids[&a]}));
    assert_eq!(r["result"]["status"], "skipped", "{r}");
    assert!(a.join("late.txt").is_file());
    std::fs::remove_file(a.join("late.txt")).unwrap();

    // Previewed, then the branch moves: withdrawn, nothing deleted, no retry on that review.
    ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&a], "dry_run": true}),
    );
    std::fs::write(a.join("more.txt"), "more\n").unwrap();
    sb.git(&a, &["add", "-A"]);
    sb.git(&a, &["commit", "-q", "-m", "more"]);
    for _ in 0..2 {
        assert_eq!(
            err_kind(&server, "worktrees.remove", json!({"worktree_id": ids[&a]})),
            "changed"
        );
    }
    assert!(a.join("more.txt").is_file());

    // Previewed, then a process that can be described starts using it: refused.
    ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&b], "dry_run": true}),
    );
    det.holder.store(true, std::sync::atomic::Ordering::SeqCst);
    let r = ok(&server, "worktrees.remove", json!({"worktree_id": ids[&b]}));
    assert_eq!(r["result"]["status"], "skipped");
    assert_eq!(r["result"]["reason"], "unavailable");
    assert!(b.is_dir());

    // And the preview offers nothing: the strict check cannot say, so it is a blocker.
    let p = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&b], "dry_run": true}),
    );
    assert_eq!(p["preview"]["blockers"], json!(["unavailable"]));
}

#[test]
fn dirty_or_at_risk_worktrees_with_unreadable_processes_are_still_refused() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let dirty = sb.dirty(&main, "wts/dirty", "dirty");
    let detached = sb.linked(&main, "wts/detached", "detached");
    sb.git(&detached, &["checkout", "-q", "--detach"]);
    let det = Detector::new();
    det.pass_the_settle();
    let server = sb.server_with_idle(det.idle_fn());
    let (_repo, ids) = enroll(&server, &main);
    active_just_now(&server, &ids);
    let before = git_state(&sb, &main);

    for path in [&dirty, &detached] {
        let id = &ids[path];
        let p = ok(
            &server,
            "worktrees.remove",
            json!({"worktree_id": id, "dry_run": true}),
        );
        // Since 2026-12-10 (Q35, #540) the dry run offers force's review for these, so
        // nothing blocks that force could not override: the risks are shown instead. The
        // plain removal below is refused all the same.
        assert_eq!(p["preview"]["blockers"], json!([]), "{p}");
        let r = ok(&server, "worktrees.remove", json!({"worktree_id": id}));
        assert_eq!(r["result"]["status"], "skipped", "{r}");
    }
    assert!(dirty.join("notes.txt").is_file() && detached.is_dir());
    assert_eq!(git_state(&sb, &main), before);
}

/// Owner decision Q35 (2026-12-10, issue #540): force removal uses the relaxed idle policy,
/// so on a stock Mac (strict check unknown, relaxed check clear) it works after a dry run
/// and the exact typed path, and plain removal of the same worktree stays refused.
#[test]
fn force_works_on_a_stock_mac_and_plain_removal_of_the_same_worktree_stays_refused() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let dirty = sb.dirty(&main, "wts/dirty", "dirty");
    let det = Detector::new();
    det.pass_the_settle();
    let server = sb.server_with_idle(det.idle_fn());
    let (_repo, ids) = enroll(&server, &main);
    active_just_now(&server, &ids);
    let id = &ids[&dirty];
    let typed = dirty.to_str().unwrap();

    let p = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": id, "dry_run": true}),
    );
    assert_eq!(p["preview"]["blockers"], json!([]), "{p}");
    assert_eq!(p["preview"]["local_data"]["untracked_files"], 1, "{p}");
    // The plain call uses the plain engine: nothing is removed.
    let plain = ok(&server, "worktrees.remove", json!({"worktree_id": id}));
    assert_eq!(plain["result"]["status"], "skipped", "{plain}");
    assert_eq!(plain["result"]["reason"], "unavailable", "{plain}");
    assert!(dirty.join("notes.txt").is_file(), "plain removal refused");

    // Review again (the plain call used the kept one up), then force with the exact path.
    ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": id, "dry_run": true}),
    );
    let r = ok(
        &server,
        "worktrees.forceRemove",
        json!({"worktree_id": id, "confirm_path": typed}),
    );
    assert_eq!(r["result"]["status"], "removed", "{r}");
    assert!(!dirty.exists());
    let (_, branches) = git_state(&sb, &main);
    assert!(branches.contains(&"dirty".to_owned()), "branch kept");
}

#[test]
fn a_process_that_can_be_described_still_blocks_force_on_a_stock_mac() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let dirty = sb.dirty(&main, "wts/dirty", "dirty");
    let det = Detector::new();
    det.pass_the_settle();
    let server = sb.server_with_idle(det.idle_fn());
    let (_repo, ids) = enroll(&server, &main);
    active_just_now(&server, &ids);
    let id = &ids[&dirty];
    let typed = dirty.to_str().unwrap();

    // Reviewed while nothing uses it; a program then starts using it: nothing is deleted.
    ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": id, "dry_run": true}),
    );
    det.holder.store(true, std::sync::atomic::Ordering::SeqCst);
    let r = ok(
        &server,
        "worktrees.forceRemove",
        json!({"worktree_id": id, "confirm_path": typed}),
    );
    assert_eq!(r["result"]["status"], "skipped", "{r}");
    assert_eq!(r["result"]["reason"], "busy", "{r}");
    assert!(dirty.join("notes.txt").is_file());

    // With the holder there from the start, the dry run offers nothing to confirm.
    let p = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": id, "dry_run": true}),
    );
    assert_ne!(p["preview"]["blockers"], json!([]), "{p}");
    let r = ok(
        &server,
        "worktrees.forceRemove",
        json!({"worktree_id": id, "confirm_path": typed}),
    );
    assert_eq!(r["result"]["status"], "skipped", "{r}");
    assert!(
        dirty.join("notes.txt").is_file() && sb.git(&main, &["worktree", "list"]).contains("dirty")
    );
}

// ---- the list agrees with cleanup (usability pass 1, M4) ----------------------

#[test]
fn the_list_fills_the_state_fields_and_agrees_with_cleanup_candidates() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let done = sb.merged(&main, "wts/done", "done");
    let dirty = sb.dirty(&main, "wts/dirty", "dirty");
    let (server, repo, _ids) = sb.enrolled_server(&main);

    let list = ok(&server, "worktrees.list", json!({"repo_id": repo}));
    let row = |path: &Path| -> Value {
        list["worktrees"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["path"] == path.to_str().unwrap())
            .cloned()
            .unwrap_or_else(|| panic!("no row for {path:?}"))
    };

    // Merged and quiet: clean, included, idle, ready.
    let d = row(&done);
    assert_eq!(d["local_changes"]["state"], "clean", "{d}");
    assert_eq!(d["merge"]["state"], "included", "{d}");
    assert_eq!(d["activity"]["state"], "idle", "{d}");
    assert_eq!(d["activity"]["inactive_days"], 40, "{d}");
    assert_eq!(d["cleanup"]["group"], "ready_to_remove", "{d}");

    // A commit not in main and an untracked file: never `current`, never `clean`.
    let x = row(&dirty);
    assert_eq!(x["local_changes"]["state"], "changes", "{x}");
    assert_eq!(x["local_changes"]["untracked"], true, "{x}");
    assert_eq!(x["merge"]["state"], "not_confirmed", "{x}");
    assert_eq!(x["cleanup"]["group"], "needs_review", "{x}");

    // The main checkout is protected, so it is `current`, with the reason.
    let m = row(&main);
    assert_eq!(m["cleanup"]["group"], "current", "{m}");
    assert!(m["cleanup"]["reasons"]
        .as_array()
        .unwrap()
        .contains(&json!("protected")));

    // The two screens must not disagree: every candidate row equals the list row on the
    // four fields.
    let c = ok(&server, "cleanup.candidates", json!({"repo_id": repo}));
    let candidates = c["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 2);
    for cand in candidates {
        let w = &cand["worktree"];
        let l = row(Path::new(w["path"].as_str().unwrap()));
        for field in ["local_changes", "activity", "cleanup"] {
            assert_eq!(w[field], l[field], "{field} differs: {w} vs {l}");
        }
        assert_eq!(w["merge"]["state"], l["merge"]["state"]);
    }

    // `worktrees.inspect` shows the same cleanup answer as the list.
    let id = d["id"].as_str().unwrap();
    let i = ok(&server, "worktrees.inspect", json!({"worktree_id": id}));
    assert_eq!(i["worktree"]["cleanup"], d["cleanup"]);
    assert_eq!(i["worktree"]["local_changes"], d["local_changes"]);
    assert_eq!(i["worktree"]["merge"]["state"], "included");
}

#[test]
fn a_paused_repository_is_never_listed_as_current() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    sb.merged(&main, "wts/done", "done");
    let (server, repo, _ids) = sb.enrolled_server(&main);
    ok(&server, "repos.pause", json!({"repo_id": repo}));

    let list = ok(&server, "worktrees.list", json!({"repo_id": repo}));
    for w in list["worktrees"].as_array().unwrap() {
        if w["kind"] == "main" {
            // Known without asking Git: the main checkout is protected.
            assert_eq!(w["cleanup"]["group"], "current", "{w}");
            continue;
        }
        // Not looked at, so nothing is claimed: unknown fields and a group that says so.
        assert_eq!(w["local_changes"]["state"], "unknown", "{w}");
        assert_eq!(w["merge"]["state"], "unknown", "{w}");
        assert_eq!(w["cleanup"]["group"], "needs_review", "{w}");
        assert_eq!(w["cleanup"]["reasons"], json!(["unavailable"]), "{w}");
    }
}

#[test]
fn the_list_and_cleanup_reuse_a_recent_look_but_inspect_looks_again() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let done = sb.merged(&main, "wts/done", "done");
    let looks = Arc::new(AtomicUsize::new(0));
    let counter = looks.clone();
    let server = sb.server_with_idle(Arc::new(move |_, _, _| {
        counter.fetch_add(1, Ordering::SeqCst);
        Idle::Yes
    }));
    let (repo, ids) = enroll(&server, &main);

    // The first list walks each worktree (the recorded activity changed since enroll);
    // shown again within the window it walks nothing.
    let first = ok(&server, "worktrees.list", json!({"repo_id": repo}));
    let after_enroll = looks.load(Ordering::SeqCst);
    let again = ok(&server, "worktrees.list", json!({"repo_id": repo}));
    assert_eq!(looks.load(Ordering::SeqCst), after_enroll, "no new walk");
    // Space numbers come from their own background scan and may land between the two
    // calls; this test is about looks.
    let no_space = |mut v: Value| {
        for row in v["worktrees"].as_array_mut().unwrap() {
            row["space"] = Value::Null;
        }
        v
    };
    assert_eq!(no_space(first.clone()), no_space(again));

    // The cleanup screen shows the same recent look (it never waits on a scan; removal
    // re-reads everything), and says the same as the list.
    let cleanup = ok(&server, "cleanup.candidates", json!({"repo_id": repo}));
    assert_eq!(looks.load(Ordering::SeqCst), after_enroll, "no new walk");
    assert_eq!(
        cleanup["candidates"][0]["worktree"]["cleanup"],
        first["worktrees"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["path"] == done.to_str().unwrap())
            .unwrap()["cleanup"]
    );

    // Inspect always looks fresh.
    ok(
        &server,
        "worktrees.inspect",
        json!({"worktree_id": ids[&done]}),
    );
    let after_inspect = looks.load(Ordering::SeqCst);
    assert!(after_inspect > after_enroll, "inspect looks again");

    // A change in the recorded activity makes the kept look stale.
    let before = looks.load(Ordering::SeqCst);
    server
        .registry()
        .set_last_activity(
            &WorktreeId::new(ids[&done].clone()),
            Some(repos::now_secs()),
        )
        .unwrap();
    let recent = ok(&server, "worktrees.list", json!({"repo_id": repo}));
    assert!(looks.load(Ordering::SeqCst) > before, "looked again");
    let row = recent["worktrees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["path"] == done.to_str().unwrap())
        .unwrap();
    assert_eq!(row["activity"]["state"], "active");
}

/// #326 was reverted (inspect always looks fresh); this keeps the guarantee that mattered:
/// a stored look (the list and the cleanup screen show one for up to its cache time, however
/// the disk has changed) is display only. Every removal call reads Git and the disk itself.
/// A removal that skips its own fresh read would delete here, so this test must fail then.
#[test]
fn a_stale_stored_look_never_feeds_a_removal_decision() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let done = sb.merged(&main, "wts/done", "done");
    let (server, repo, ids) = sb.enrolled_server(&main);
    let group_of = |v: &Value| v["worktree"]["cleanup"]["group"].clone();
    let inspect = || {
        ok(
            &server,
            "worktrees.inspect",
            json!({"worktree_id": ids[&done]}),
        )
    };
    let removed = |v: &Value| v["removed"].as_array().unwrap().len();
    let precious = done.join("precious.txt");

    // The stored look says "ready to remove" (the cleanup screen's view).
    let c = ok(&server, "cleanup.candidates", json!({"repo_id": repo}));
    assert_eq!(c["candidates"][0]["selectable"], true);

    // The worktree gains work the stored look knows nothing about.
    std::fs::write(&precious, "not saved anywhere else\n").unwrap();
    let c = ok(&server, "cleanup.candidates", json!({"repo_id": repo}));
    assert_eq!(
        c["candidates"][0]["selectable"], true,
        "the screen still shows the stored look (display only)"
    );
    // Inspect does not: it looks again, at once.
    assert_ne!(group_of(&inspect()), "ready_to_remove");

    // Cleanup decides from its own read: skipped in a dry run and for real.
    let p = ok(
        &server,
        "cleanup.remove",
        json!({"worktree_ids": [ids[&done]], "dry_run": true}),
    );
    assert_eq!(
        (removed(&p), p["skipped"].as_array().unwrap().len()),
        (0, 1),
        "{p}"
    );
    let r = ok(
        &server,
        "cleanup.remove",
        json!({"worktree_ids": [ids[&done]]}),
    );
    assert_eq!(removed(&r), 0, "{r}");
    assert!(precious.is_file());

    // So does single removal: the preview names the file, and the real call refuses.
    let p = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&done], "dry_run": true}),
    );
    assert_eq!(p["preview"]["local_data"]["untracked_files"], 1, "{p}");
    let r = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&done]}),
    );
    assert_eq!(r["result"]["status"], "skipped", "{r}");
    assert!(precious.is_file());

    // A review taken while the worktree was clean is not a licence either: the file appears
    // after the dry run (and after the stored look), and the real calls still read the disk.
    std::fs::remove_file(&precious).unwrap();
    let p = ok(
        &server,
        "cleanup.remove",
        json!({"worktree_ids": [ids[&done]], "dry_run": true}),
    );
    assert_eq!(removed(&p), 1, "clean again: offered: {p}");
    std::fs::write(&precious, "late\n").unwrap();
    let r = ok(
        &server,
        "cleanup.remove",
        json!({"worktree_ids": [ids[&done]]}),
    );
    assert_eq!(removed(&r), 0, "{r}");
    assert!(precious.is_file() && done.is_dir());
}

/// A worktree nobody can look at (Git does not list it, as for a path on an offline volume)
/// must not make every list call wait for a new failing look: the failure is remembered as
/// long as a good look is, and the row is shown as not looked at, at once.
#[test]
fn a_look_that_failed_is_remembered_and_not_retried_or_waited_for_inside_the_window() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let done = sb.merged(&main, "wts/done", "done");
    let gone = sb.merged(&main, "wts/gone", "gone");
    let (server, repo, _ids) = sb.enrolled_server(&main);
    // Git no longer lists it, so no look can be taken (the registry has not noticed yet).
    sb.git(
        &main,
        &["worktree", "remove", "--force", gone.to_str().unwrap()],
    );

    let first = ok(&server, "worktrees.list", json!({"repo_id": repo}));
    let row = |v: &Value, p: &Path| {
        v["worktrees"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["path"] == p.to_str().unwrap())
            .unwrap()
            .clone()
    };
    let unavailable = |v: &Value| {
        row(v, &gone)["cleanup"]["reasons"]
            .as_array()
            .unwrap()
            .contains(&json!("unavailable"))
    };
    assert!(unavailable(&first), "{first}");
    assert_eq!(row(&first, &done)["cleanup"]["group"], "ready_to_remove");

    // Everything tried has settled; further calls inside the window start no look at all.
    let settled = server.looks_finished();
    for _ in 0..3 {
        let again = ok(&server, "worktrees.list", json!({"repo_id": repo}));
        assert!(unavailable(&again), "{again}");
        ok(&server, "cleanup.candidates", json!({"repo_id": repo}));
        ok(&server, "repos.list", json!({}));
    }
    assert_eq!(
        server.looks_finished(),
        settled,
        "no new look for a failed worktree"
    );
}

/// A daemon that has just started has looked at nothing. `prewarm_looks` makes the first
/// looks in the background, before any screen asks, so the first list is already answered
/// from them without waiting.
#[test]
fn prewarming_makes_the_first_looks_before_anyone_asks() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let done = sb.merged(&main, "wts/done", "done");
    {
        // An earlier run of the daemon enrolled it.
        let first = sb.server();
        enroll(&first, &main);
    }
    let looks = Arc::new(AtomicUsize::new(0));
    let counter = looks.clone();
    let server = sb
        .server_with_idle(Arc::new(move |_, _, _| {
            counter.fetch_add(1, Ordering::SeqCst);
            Idle::Yes
        }))
        .with_look_wait(Duration::ZERO);
    assert_eq!(looks.load(Ordering::SeqCst), 0, "nothing looked at yet");

    server.prewarm_looks();
    // One look per linked worktree (`done`), counted when it ends; the main checkout is
    // left to the first list that asks for it. The wait is for the workers' own signal.
    server.wait_for_looks_finished(1);
    assert!(looks.load(Ordering::SeqCst) >= 1, "no look was made");
    // Looks were made with no list call at all; a list now shows them.
    let list = ok(&server, "worktrees.list", json!({}));
    let list = list["worktrees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["path"] == done.to_str().unwrap())
        .unwrap()
        .clone();
    assert_eq!(list["cleanup"]["group"], "ready_to_remove", "{list}");
    assert_eq!(list["local_changes"]["state"], "clean");
}

/// A squash merge on the remote: main gains one commit and the branch is deleted there.
/// The repository's own `main` never moves.
#[test]
fn a_squash_merged_branch_with_its_upstream_deleted_is_ready_and_a_branch_with_unpushed_work_is_not(
) {
    let sb = Sandbox::new();
    let origin = sb.root.join("origin.git");
    std::fs::create_dir_all(&origin).unwrap();
    sb.git(&origin, &["init", "-q", "--bare", "-b", "main"]);
    let main = sb.repo("proj");
    sb.git(
        &main,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    sb.git(&main, &["push", "-q", "-u", "origin", "main"]);
    sb.git(&main, &["remote", "set-head", "origin", "main"]);

    let pushed = |name: &str| {
        let at = sb.root.join("wts").join(name);
        sb.git(
            &main,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                name,
                at.to_str().unwrap(),
                "origin/main",
            ],
        );
        std::fs::write(at.join(format!("{name}.txt")), "work\n").unwrap();
        sb.git(&at, &["add", "-A"]);
        sb.git(&at, &["commit", "-q", "-m", name]);
        sb.git(&at, &["push", "-q", "-u", "origin", name]);
        at
    };
    let done = pushed("done");
    let late = pushed("late");
    // The hosted squash merge of both, then the deleted branches, then a prune fetch.
    sb.git(
        &sb.root,
        &["clone", "-q", origin.to_str().unwrap(), "other"],
    );
    let other = sb.root.join("other");
    for name in ["done", "late"] {
        sb.git(&other, &["fetch", "-q", "origin"]);
        sb.git(
            &other,
            &["merge", "-q", "--squash", &format!("origin/{name}")],
        );
        sb.git(&other, &["commit", "-q", "-m", &format!("squash {name}")]);
        sb.git(&other, &["push", "-q", "origin", "main"]);
        sb.git(&other, &["push", "-q", "origin", "--delete", name]);
    }
    sb.git(&main, &["fetch", "-q", "--prune", "origin"]);
    // Work that was never pushed.
    std::fs::write(late.join("extra.txt"), "never pushed\n").unwrap();
    sb.git(&late, &["add", "-A"]);
    sb.git(&late, &["commit", "-q", "-m", "extra"]);

    let (server, repo, ids) = sb.enrolled_server(&main);
    // Both were quiet for 40 days, as far as the registry knows.
    for w in [&done, &late] {
        server
            .registry()
            .set_last_activity(
                &WorktreeId::new(ids[w].clone()),
                Some(repos::now_secs() - 40 * DAY),
            )
            .unwrap();
    }
    let c = ok(&server, "cleanup.candidates", json!({"repo_id": repo}));
    let row = |p: &Path| {
        c["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["worktree"]["path"] == p.to_str().unwrap())
            .unwrap_or_else(|| panic!("{p:?} missing: {c}"))
            .clone()
    };
    let d = row(&done);
    assert_eq!(d["worktree"]["cleanup"]["group"], "ready_to_remove", "{d}");
    assert_eq!(d["selectable"], true);
    assert_eq!(d["worktree"]["merge"]["state"], "included");
    assert_eq!(d["worktree"]["merge"]["target"], "refs/remotes/origin/main");
    let l = row(&late);
    assert_eq!(l["worktree"]["cleanup"]["group"], "needs_review", "{l}");
    assert_eq!(l["selectable"], false);
    assert_eq!(l["worktree"]["merge"]["state"], "not_confirmed");
    assert_eq!(l["worktree"]["merge"]["target"], "refs/remotes/origin/main");
}

#[test]
fn a_worktree_with_no_recorded_activity_shows_what_its_own_history_says_but_is_never_active() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let done = sb.merged(&main, "wts/done", "done");
    let (server, repo, ids) = sb.enrolled_server(&main);
    server
        .registry()
        .set_last_activity(&WorktreeId::new(ids[&done].clone()), None)
        .unwrap();

    for method in ["cleanup.candidates", "worktrees.list"] {
        let reply = ok(&server, method, json!({"repo_id": repo}));
        let rows = reply
            .get("candidates")
            .map(|c| {
                c.as_array()
                    .unwrap()
                    .iter()
                    .map(|r| r["worktree"].clone())
                    .collect()
            })
            .unwrap_or_else(|| reply["worktrees"].as_array().unwrap().clone());
        let w: &Value = rows
            .iter()
            .find(|w| w["path"] == done.to_str().unwrap())
            .unwrap();
        // The fixture was just made, so the observation is recent: not ready, and not
        // claimed as active either.
        assert_eq!(w["activity"]["state"], "unknown", "{method}: {w}");
        assert_eq!(w["activity"]["inactive_days"], 0, "{method}: {w}");
        assert!(w["activity"]["last_observed"].is_string(), "{method}: {w}");
        assert_eq!(w["cleanup"]["group"], "needs_review", "{method}: {w}");
        assert!(w["cleanup"]["reasons"]
            .as_array()
            .unwrap()
            .contains(&json!("activity_unknown")));
    }
}

/// Issue #541: the service's own background look runs `git status` inside the worktree. A
/// removal that ran its idle check while that look was under way saw the look's own Git
/// and answered `busy`. The removal now waits for the service's looks of that worktree to
/// end (and starts no new one) before it checks; the idle check itself is unchanged.
#[test]
fn a_removal_waits_for_the_services_own_look_of_that_worktree() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::sync::mpsc;
    use tadpole_core::clone::idle::Busy;
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let done = sb.merged(&main, "wts/done", "done");

    // The probe stands in for the real scan: while the look of `done` is "inside" (its Git
    // is running there), any other check of `done` sees a process in it.
    let armed = Arc::new(AtomicBool::new(false));
    let inside = Arc::new(AtomicBool::new(false));
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let idle: IdleFn = {
        let (armed, inside, target) = (Arc::clone(&armed), Arc::clone(&inside), done.clone());
        let started_tx = Mutex::new(started_tx);
        let release_rx = Mutex::new(release_rx);
        Arc::new(move |p: &Path, _, _| {
            if p != target {
                return Idle::Yes;
            }
            let look = std::thread::current().name() == Some("tadpole-look");
            if look && armed.swap(false, SeqCst) {
                inside.store(true, SeqCst);
                started_tx.lock().unwrap().send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
                inside.store(false, SeqCst);
                return Idle::Yes;
            }
            if inside.load(SeqCst) {
                Idle::No(Busy::Cwd { pid: 4242 })
            } else {
                Idle::Yes
            }
        })
    };
    let server = Arc::new(sb.server_with_idle(idle));
    let (_repo, ids) = enroll(&server, &main);

    armed.store(true, SeqCst);
    server.prewarm_looks();
    started_rx.recv().unwrap(); // the look of `done` is under way
    let id = ids[&done].clone();
    let removal = {
        let server = Arc::clone(&server);
        std::thread::spawn(move || {
            ok(
                &server,
                "worktrees.remove",
                json!({"worktree_id": id, "dry_run": true}),
            )
        })
    };
    // Either the removal answered at once (it did not wait), or it is waiting for the look.
    while !removal.is_finished() && server.removals_waiting() == 0 {
        std::thread::yield_now();
    }
    release_tx.send(()).unwrap();
    let p = removal.join().unwrap();
    assert_eq!(p["preview"]["blockers"], json!([]), "{p}");

    let r = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": ids[&done]}),
    );
    assert_eq!(r["result"]["status"], "removed", "{r}");
    assert!(!done.exists());
}

/// Review of #541: the wait for the service's own looks must stay inside the callers' request
/// budget (the app gives up after 10 s). When a look does not end in time, the removal deletes
/// nothing, answers `busy`, and keeps the review, so the person can simply try again.
#[test]
fn a_removal_whose_own_look_does_not_end_in_time_deletes_nothing_and_keeps_the_review() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::sync::mpsc;
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let done = sb.merged(&main, "wts/done", "done");

    // A look of `done` that holds until the test lets it end.
    let armed = Arc::new(AtomicBool::new(false));
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let idle: IdleFn = {
        let (armed, target) = (Arc::clone(&armed), done.clone());
        let started_tx = Mutex::new(started_tx);
        let release_rx = Mutex::new(release_rx);
        Arc::new(move |p: &Path, _, _| {
            let look = std::thread::current().name() == Some("tadpole-look");
            if p == target && look && armed.swap(false, SeqCst) {
                started_tx.lock().unwrap().send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Idle::Yes
        })
    };
    // No time at all for the look to end: the budget is already spent.
    let server = sb.server_with_idle(idle).with_own_look_wait(Duration::ZERO);
    let (_repo, ids) = enroll(&server, &main);
    let id = ids[&done].clone();
    let p = ok(
        &server,
        "worktrees.remove",
        json!({"worktree_id": id, "dry_run": true}),
    );
    assert_eq!(p["preview"]["blockers"], json!([]), "{p}");

    armed.store(true, SeqCst);
    server.prewarm_looks();
    started_rx.recv().unwrap(); // the look of `done` is under way
    let r = ok(&server, "worktrees.remove", json!({"worktree_id": id}));
    assert_eq!(r["result"]["status"], "skipped", "{r}");
    assert_eq!(r["result"]["reason"], "busy", "{r}");
    assert!(done.join("done.txt").is_file(), "nothing was deleted");
    let finished = server.looks_finished();
    release_tx.send(()).unwrap();
    while server.looks_finished() == finished {
        std::thread::yield_now();
    }

    // Once the look has ended the same review still removes it.
    let r = ok(&server, "worktrees.remove", json!({"worktree_id": id}));
    assert_eq!(r["result"]["status"], "removed", "{r}");
    assert!(!done.exists());
}

/// Review of #541, cleanup over several repositories: every repository's hold shares one
/// budget for the call. With the budget spent and a look still running in each repository,
/// `cleanup.remove` deletes nothing, answers `busy` for each, and keeps what the dry run
/// offered, so trying again removes them. (That the budget is shared, not restarted per
/// repository, is read from the code: a test cannot show it without timing the call.)
#[test]
fn cleanup_over_several_repositories_deletes_nothing_while_its_own_looks_run_and_keeps_the_offer() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::sync::mpsc;
    let sb = Sandbox::new();
    let (a, b) = (sb.repo("proj-a"), sb.repo("proj-b"));
    let wa = sb.merged(&a, "wts/a-done", "adone");
    let wb = sb.merged(&b, "wts/b-done", "bdone");

    let armed = Arc::new(AtomicBool::new(false));
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let idle: IdleFn = {
        let (armed, targets) = (Arc::clone(&armed), [wa.clone(), wb.clone()]);
        let started_tx = Mutex::new(started_tx);
        let release_rx = Mutex::new(release_rx);
        Arc::new(move |p: &Path, _, _| {
            let look = std::thread::current().name() == Some("tadpole-look");
            if look && armed.load(SeqCst) && targets.iter().any(|t| t == p) {
                started_tx.lock().unwrap().send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Idle::Yes
        })
    };
    let server = sb.server_with_idle(idle).with_own_look_wait(Duration::ZERO);
    let (_ra, ia) = enroll(&server, &a);
    let (_rb, ib) = enroll(&server, &b);
    let ids = json!([ia[&wa], ib[&wb]]);
    let dry = ok(
        &server,
        "cleanup.remove",
        json!({"worktree_ids": ids, "dry_run": true}),
    );
    assert_eq!(dry["removed"].as_array().unwrap().len(), 2, "{dry}");

    armed.store(true, SeqCst);
    // Looks this old make a list wait, and a waited-for look takes no background turn, so
    // one look of each repository can be under way at once. Background refreshes cannot:
    // they run one at a time across repositories.
    server.age_looks(Duration::from_secs(6 * 60));
    std::thread::scope(|scope| {
        let list = scope.spawn(|| ok(&server, "worktrees.list", json!({})));
        for _ in 0..2 {
            started_rx
                .recv_timeout(super::waits::HANG_GUARD)
                .expect("a look of each repository is under way");
        }
        armed.store(false, SeqCst);
        let r = ok(&server, "cleanup.remove", json!({"worktree_ids": ids}));
        assert_eq!(r["removed"], json!([]), "{r}");
        let reasons: Vec<&Value> = r["skipped"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| &v["reason"])
            .collect();
        assert_eq!(reasons, [&json!("busy"), &json!("busy")], "{r}");
        assert!(wa.join("adone.txt").is_file() && wb.join("bdone.txt").is_file());

        // Let both looks end; the list then returns.
        release_tx.send(()).unwrap();
        release_tx.send(()).unwrap();
        list.join().unwrap();
    });
    // Wait until none of the service's looks is running.
    super::waits::until("the service's looks to end", || {
        server.own_looks_running() == 0
    });
    let r = ok(&server, "cleanup.remove", json!({"worktree_ids": ids}));
    assert_eq!(r["removed"].as_array().unwrap().len(), 2, "{r}");
    assert!(!wa.exists() && !wb.exists());
}

/// The idle answer a test can change while the daemon runs, for one worktree.
fn switchable_idle(
    of: &Path,
    answer: &Arc<std::sync::Mutex<tadpole_core::clone::idle::Idle>>,
) -> IdleFn {
    let (of, answer) = (of.to_path_buf(), answer.clone());
    Arc::new(move |path, _, _| {
        if path == of {
            *answer.lock().unwrap()
        } else {
            tadpole_core::clone::idle::Idle::Yes
        }
    })
}

fn listed(server: &Server, path: &Path) -> Value {
    ok(server, "worktrees.list", json!({}))["worktrees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["path"] == path.to_str().unwrap())
        .unwrap()
        .clone()
}

/// Nothing refreshes on a timer, so a list may say "ready to remove" about a worktree that
/// has changed since. No removal reads that: a new edit, a process inside or an idle check
/// with no answer each stop one confirmed from an earlier preview.
#[test]
fn a_cached_ready_answer_never_lets_a_removal_through() {
    use tadpole_core::clone::idle::{Busy, Idle, UnknownReason};
    for change in ["edit", "process", "unknown"] {
        let sb = Sandbox::new();
        let main = sb.repo("proj");
        let one = sb.merged(&main, "wts/one", "one");
        let answer = Arc::new(std::sync::Mutex::new(Idle::Yes));
        {
            let first = sb.server();
            enroll(&first, &main);
        }
        let server = sb.server_with_idle(switchable_idle(&one, &answer));
        let row = listed(&server, &one);
        assert_eq!(
            row["cleanup"]["group"], "ready_to_remove",
            "{change}: {row}"
        );
        let id = row["id"].as_str().unwrap().to_owned();
        ok(
            &server,
            "worktrees.remove",
            json!({"worktree_id": id, "dry_run": true}),
        );
        ok(
            &server,
            "cleanup.remove",
            json!({"worktree_ids": [id], "dry_run": true}),
        );

        match change {
            "edit" => std::fs::write(one.join("new.txt"), "work\n").unwrap(),
            "process" => *answer.lock().unwrap() = Idle::No(Busy::Cwd { pid: 42 }),
            _ => *answer.lock().unwrap() = Idle::Unknown(UnknownReason::Other),
        }
        // The list still shows its cached answer.
        assert_eq!(listed(&server, &one)["cleanup"]["group"], "ready_to_remove");

        let bulk = ok(&server, "cleanup.remove", json!({"worktree_ids": [id]}));
        assert_eq!(bulk["removed"], json!([]), "{change}: {bulk}");
        let single = ok(&server, "worktrees.remove", json!({"worktree_id": id}));
        assert_eq!(single["result"]["status"], "skipped", "{change}: {single}");
        let forced = ok(
            &server,
            "worktrees.forceRemove",
            json!({"worktree_id": id, "confirm_path": one.to_str().unwrap()}),
        );
        assert_eq!(forced["result"]["status"], "skipped", "{change}: {forced}");
        assert!(one.join("one.txt").is_file(), "{change}");
    }
}

/// Every stale row of a request is queued before the request waits for any of them, so its
/// one budget is waited once, and the reply carries what was found in time.
#[test]
fn a_request_queues_every_stale_row_before_it_waits() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let one = sb.merged(&main, "wts/one", "one");
    sb.merged(&main, "wts/two", "two");
    {
        let first = sb.server();
        enroll(&first, &main);
    }
    let block = Arc::new(AtomicBool::new(false));
    let gate = block.clone();
    let server = sb
        .server_with_idle(Arc::new(move |_, _, _| {
            while gate.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            tadpole_core::clone::idle::Idle::Yes
        }))
        .with_look_age(Duration::ZERO, Duration::ZERO);
    listed(&server, &one);
    server.wait_for_looks_finished(server.looks_queued() as u64);

    block.store(true, Ordering::SeqCst);
    let queued = server.looks_queued();
    let row = std::thread::scope(|scope| {
        let list = scope.spawn(|| listed(&server, &one));
        super::waits::until("all three rows queued", || {
            server.looks_queued() == queued + 3
        });
        // The walk is held, so Git has not read the worktree yet.
        std::fs::write(one.join("new.txt"), "work\n").unwrap();
        block.store(false, Ordering::SeqCst);
        list.join().unwrap()
    });
    assert_eq!(row["local_changes"]["state"], "changes", "{row}");
}

/// `repos.list` never counts a main checkout, so it does not walk one (it is often the
/// largest tree). A worktree list, which shows its activity, does.
#[test]
fn counting_does_not_walk_the_main_checkout() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    sb.merged(&main, "wts/done", "done");
    {
        let first = sb.server();
        enroll(&first, &main);
    }
    let walked = Arc::new(std::sync::Mutex::new(Vec::<std::path::PathBuf>::new()));
    let seen = walked.clone();
    let server = sb.server_with_idle(Arc::new(move |path, _, _| {
        seen.lock().unwrap().push(path.to_path_buf());
        tadpole_core::clone::idle::Idle::Yes
    }));
    let repos = ok(&server, "repos.list", json!({}));
    assert_eq!(repos["repos"][0]["counts"]["ready_to_remove"], 1, "{repos}");
    assert!(!walked.lock().unwrap().contains(&main), "{walked:?}");
    listed(&server, &main);
    assert!(walked.lock().unwrap().contains(&main), "{walked:?}");
}

/// Both ages, at the daemon's own values: a look under 30 s old is served as it is; up to
/// 5 min old it is served at once while a new one is made; older, the request waits for
/// the new one and shows the old one if that is not done in time. The budget is none here,
/// so what tells the cases apart is what is queued and what would be waited for.
#[test]
fn a_list_looks_again_after_thirty_seconds_and_waits_only_after_five_minutes() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let one = sb.merged(&main, "wts/one", "one");
    {
        let first = sb.server();
        enroll(&first, &main);
    }
    let block = Arc::new(AtomicBool::new(false));
    let gate = block.clone();
    let server = sb.server_with_idle(Arc::new(move |_, _, _| {
        while gate.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        tadpole_core::clone::idle::Idle::Yes
    }));
    listed(&server, &one);
    let server = server.with_look_wait(Duration::ZERO);
    let quiet = || server.wait_for_looks_finished(server.looks_queued() as u64);

    for (age, looks_again, waits) in [
        (25, false, false),
        (35, true, false),
        (4 * 60 + 50, true, false),
        (5 * 60 + 10, true, true),
    ] {
        // Every look is new again, then `age` seconds old, and no new one can finish.
        quiet();
        server.age_looks(Duration::from_secs(10 * 60));
        listed(&server, &one);
        quiet();
        server.age_looks(Duration::from_secs(age));
        block.store(true, Ordering::SeqCst);
        let (queued, waited) = (server.looks_queued(), server.stale_waits());
        let row = listed(&server, &one);
        block.store(false, Ordering::SeqCst);

        assert_eq!(server.looks_queued() > queued, looks_again, "{age} s");
        assert_eq!(server.stale_waits() > waited, waits, "{age} s");
        assert_eq!(row["cleanup"]["group"], "ready_to_remove", "{age} s: {row}");
    }
}

// ---- a changed idle period or merge target (issue #969) -------------------------

fn set_days(server: &Server, days: u32) {
    ok(
        server,
        "settings.set",
        json!({"app": {"inactivity_days": days}}),
    );
}

fn set_override(server: &Server, repo: &str, key: &str, value: Value) {
    let mut change = json!({ "repo_id": repo });
    change[key] = value;
    ok(server, "settings.set", json!({ "repo_override": change }));
}

/// Whether every screen says `path` is ready: the cleanup row and its checkbox, the
/// worktree list and the repository count. They must agree.
fn assert_ready(server: &Server, path: &Path, want: bool, when: &str) {
    let c = ok(
        server,
        "cleanup.candidates",
        json!({"groups": ["current", "needs_review", "ready_to_remove"]}),
    );
    let row = c["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["worktree"]["path"] == path.to_str().unwrap())
        .unwrap();
    assert_eq!(
        row["worktree"]["cleanup"]["group"] == "ready_to_remove",
        want,
        "{when}: {row}"
    );
    assert_eq!(row["selectable"], want, "{when}: {row}");
    let listed = listed(server, path);
    assert_eq!(
        listed["cleanup"]["group"] == "ready_to_remove",
        want,
        "{when}: {listed}"
    );
    let repos = ok(server, "repos.list", json!({}));
    assert_eq!(
        repos["repos"][0]["counts"]["ready_to_remove"],
        u64::from(want),
        "{when}: {repos}"
    );
}

/// A look is kept for a while, but it answers only the question it was made for.
#[test]
fn a_changed_idle_period_rejudges_kept_looks_in_both_directions() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let one = sb.merged(&main, "wts/one", "one");
    // Quiet for 40 days.
    let (server, repo, _ids) = sb.enrolled_server(&main);

    assert_ready(&server, &one, true, "14 days");
    set_days(&server, 60);
    assert_ready(&server, &one, false, "raised to 60");
    set_days(&server, 14);
    assert_ready(&server, &one, true, "lowered to 14");
    set_override(&server, &repo, "inactivity_days", json!(60));
    assert_ready(&server, &one, false, "override 60");
    set_override(&server, &repo, "inactivity_days", Value::Null);
    assert_ready(&server, &one, true, "override cleared");
}

#[test]
fn a_changed_merge_target_rejudges_kept_looks() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    // Stays at the first commit, so it never holds the worktree's work.
    sb.git(&main, &["branch", "behind"]);
    let one = sb.merged(&main, "wts/one", "one");
    let (server, repo, _ids) = sb.enrolled_server(&main);

    assert_ready(&server, &one, true, "default target");
    set_override(&server, &repo, "merge_target", json!("behind"));
    assert_ready(&server, &one, false, "target without the work");
    set_override(&server, &repo, "merge_target", Value::Null);
    assert_ready(&server, &one, true, "default target again");
}

/// Git's lock file of a linked worktree made into a named pipe, so reading it is a real
/// filesystem probe that lasts until the test lets go.
struct LockFilePipe(PathBuf);

impl LockFilePipe {
    fn new(main: &Path, admin: &str) -> Self {
        use std::os::unix::ffi::OsStrExt;
        let path = main.join(".git/worktrees").join(admin).join("locked");
        let c = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: `c` is a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        Self(path)
    }

    /// Blocks until something is inside its read of the file, and returns the end that
    /// keeps it there; dropping it ends the read. The name is removed at once, so only
    /// that one read is held and Git sees no lock afterwards.
    fn wait_for_reader(self) -> std::fs::File {
        use std::os::unix::fs::OpenOptionsExt;
        let held = std::cell::OnceCell::new();
        super::waits::until("a read of the lock file", || {
            // Without a reader this fails at once (ENXIO) instead of blocking.
            let writer = std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&self.0);
            if let Ok(f) = writer {
                let _ = held.set(f);
            }
            held.get().is_some()
        });
        std::fs::remove_file(&self.0).unwrap();
        held.into_inner().unwrap()
    }
}

/// Lock files are read with the registry free (#998): a settings write, a settings read
/// and a status call finish while a list is stuck in that read. The stuck call then
/// answers under the period now in force, not the one it began under (#969).
#[test]
fn a_list_stuck_reading_a_lock_file_holds_up_no_other_call() {
    use std::sync::mpsc;
    for method in ["worktrees.list", "cleanup.candidates"] {
        for (before, during, ready_after) in [(14, 60, false), (60, 14, true)] {
            let sb = Sandbox::new();
            let main = sb.repo("proj");
            let one = sb.merged(&main, "wts/one", "one");
            let (server, _repo, _ids) = sb.enrolled_server(&main);
            set_days(&server, before);
            assert_ready(&server, &one, !ready_after, "before");

            let pipe = LockFilePipe::new(&main, "one");
            let server = &server;
            let params = match method {
                "worktrees.list" => json!({}),
                _ => json!({"groups": ["current", "needs_review", "ready_to_remove"]}),
            };
            std::thread::scope(|scope| {
                let call = scope.spawn(|| ok(server, method, params));
                let stuck = pipe.wait_for_reader();
                let (done, others) = mpsc::channel();
                scope.spawn(move || {
                    set_days(server, during);
                    ok(server, "settings.get", json!({}));
                    ok(server, "diagnostics.status", json!({}));
                    done.send(()).unwrap();
                });
                let finished = others.recv_timeout(super::waits::HANG_GUARD);
                drop(stuck);
                let reply = call.join().unwrap();
                assert!(
                    finished.is_ok(),
                    "{method}: other calls waited for the lock file read"
                );
                let row = match method {
                    "worktrees.list" => reply["worktrees"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|w| w["path"] == one.to_str().unwrap()),
                    _ => reply["candidates"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|c| &c["worktree"])
                        .find(|w| w["path"] == one.to_str().unwrap()),
                }
                .unwrap_or_else(|| panic!("{method}: no row in {reply}"));
                assert_eq!(
                    row["cleanup"]["group"] == "ready_to_remove",
                    ready_after,
                    "{method} {before} to {during}: {row}"
                );
                assert_eq!(row["protections"], json!(["locked"]), "{row}");
            });
        }
    }
}

/// `worktrees.inspect` makes a new look once it has read the lock file. A newer idle
/// period, merge target or activity saved while that read was stuck applies to its answer
/// (#998).
#[test]
fn an_inspect_stuck_reading_a_lock_file_answers_with_what_applies_once_it_returns() {
    use std::sync::mpsc;
    for (changed, before, ready_after) in [
        ("a longer idle period", 14, false),
        ("a shorter idle period", 60, true),
        ("the merge target", 14, false),
        ("new activity", 14, false),
    ] {
        let sb = Sandbox::new();
        let main = sb.repo("proj");
        // Stays at the first commit, so it never holds the worktree's work.
        sb.git(&main, &["branch", "behind"]);
        let one = sb.merged(&main, "wts/one", "one");
        let (server, repo, ids) = sb.enrolled_server(&main);
        set_days(&server, before);
        assert_ready(&server, &one, before == 14, "before");

        let pipe = LockFilePipe::new(&main, "one");
        let (server, repo, id) = (&server, &repo, ids[&one].clone());
        std::thread::scope(|scope| {
            let params = json!({ "worktree_id": id });
            let call = scope.spawn(move || ok(server, "worktrees.inspect", params));
            let stuck = pipe.wait_for_reader();
            let (done, saved) = mpsc::channel();
            let id = id.clone();
            scope.spawn(move || {
                match changed {
                    "a longer idle period" => set_days(server, 60),
                    "a shorter idle period" => set_days(server, 14),
                    "the merge target" => {
                        set_override(server, repo, "merge_target", json!("behind"))
                    }
                    _ => server
                        .registry()
                        .set_last_activity(&WorktreeId::new(id), Some(repos::now_secs()))
                        .unwrap(),
                }
                done.send(()).unwrap();
            });
            let finished = saved.recv_timeout(super::waits::HANG_GUARD);
            drop(stuck);
            let reply = call.join().unwrap();
            assert!(
                finished.is_ok(),
                "{changed}: the change waited for the lock file read"
            );
            let row = &reply["worktree"];
            assert_eq!(
                row["cleanup"]["group"] == "ready_to_remove",
                ready_after,
                "{changed}: {row}"
            );
            if changed == "the merge target" {
                let target = row["merge"]["target"].as_str().unwrap_or_default();
                assert!(target.ends_with("behind"), "{changed}: {row}");
            }
        });
    }
}

/// A call reads its rows and queues their looks a repository at a time, not a row at a
/// time, so how often it takes the registry does not grow with the rows (#998).
#[test]
fn a_call_takes_the_registry_no_more_often_for_more_rows() {
    let holds = |rows: usize, looked: bool, method: &str| {
        let sb = Sandbox::new();
        let main = sb.repo("proj");
        for i in 0..rows {
            sb.merged(&main, &format!("wts/w{i}"), &format!("w{i}"));
        }
        let (server, _repo, _ids) = sb.enrolled_server(&main);
        // Looked: every row has a fresh look to show. Not looked: none has one, and the
        // call does not wait for it.
        let server = if looked {
            ok(&server, "worktrees.list", json!({}));
            server.wait_for_looks_finished(server.looks_queued() as u64);
            server
        } else {
            server.with_look_wait(Duration::ZERO)
        };
        let before = server.registry_holds();
        ok(&server, method, json!({}));
        let taken = server.registry_holds() - before;
        server.wait_for_looks_finished(server.looks_queued() as u64);
        taken
    };
    for method in ["worktrees.list", "cleanup.candidates", "repos.list"] {
        for looked in [true, false] {
            assert_eq!(
                holds(3, looked, method),
                holds(12, looked, method),
                "{method}, looked: {looked}"
            );
        }
    }
}

/// A long repository is judged a few rows at a time, so another call can take the registry
/// in between, and reads the same.
#[test]
fn a_long_repository_is_judged_in_several_short_holds() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    for i in 0..12 {
        sb.merged(&main, &format!("wts/w{i}"), &format!("w{i}"));
    }
    let (server, _repo, _ids) = sb.enrolled_server(&main);
    let list = |server: &Server| {
        let before = server.registry_holds();
        let reply = ok(server, "worktrees.list", json!({}));
        let groups: Vec<Value> = reply["worktrees"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w["cleanup"].clone())
            .collect();
        (server.registry_holds() - before, groups)
    };
    list(&server);
    server.wait_for_looks_finished(server.looks_queued() as u64);
    let (whole, groups) = list(&server);
    let server = server.with_rows_per_hold(4);
    let (short, same) = list(&server);
    assert!(short > whole, "{short} holds, {whole} for the rows at once");
    assert_eq!(same, groups);
}

/// What a batch read from the registry holds, and when it was read.
fn read_batch(
    server: &Server,
) -> (
    crate::registry::RepoRecord,
    Vec<crate::registry::WorktreeRecord>,
    crate::remove::Settings,
    u64,
) {
    let reg = server.registry();
    let repo = reg.repos().unwrap().remove(0);
    let settings = Server::removal_settings(&reg, &repo).unwrap();
    let mut rows = reg.worktrees(&repo.id).unwrap();
    rows.retain(|w| !w.admin_id.is_empty());
    (repo, rows, settings, crate::space_report::read_order())
}

/// A batch read before a change can reach the queue after one read later. The late one is
/// not looked at, and what the newer one decided stands (#998).
#[test]
fn a_batch_delivered_late_does_not_replace_a_newer_decision() {
    for (before, after, ready) in [(14, 60, false), (60, 14, true)] {
        for newer in ["a list", "an inspect"] {
            let sb = Sandbox::new();
            let main = sb.repo("proj");
            let one = sb.merged(&main, "wts/one", "one");
            let (server, _repo, ids) = sb.enrolled_server(&main);
            set_days(&server, before);
            let (record, rows, settings, order) = read_batch(&server);
            set_days(&server, after);
            if newer == "a list" {
                listed(&server, &one);
                server.wait_for_looks_finished(server.looks_queued() as u64);
            } else {
                ok(
                    &server,
                    "worktrees.inspect",
                    json!({"worktree_id": ids[&one]}),
                );
            }
            let queued = server.looks_queued();
            server
                .looker()
                .queue(&record, &rows, &settings, order, None);
            assert_eq!(
                server.looks_queued(),
                queued,
                "{newer}, {before} to {after} days: the late batch was queued"
            );
            assert_ready(&server, &one, ready, newer);
        }
    }
}

/// The same while the newer looks are still under way or waiting their turn: a late batch
/// neither follows the one nor takes the other's place.
#[test]
fn a_late_batch_changes_no_look_under_way_or_waiting() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::sync::mpsc;
    for (before, after, ready) in [(14, 60, false), (60, 14, true)] {
        let sb = Sandbox::new();
        let main = sb.repo("proj");
        let one = sb.merged(&main, "wts/one", "one");
        let two = sb.merged(&main, "wts/two", "two");
        {
            let first = sb.server();
            enroll(&first, &main);
        }
        let armed = Arc::new(AtomicBool::new(true));
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let started_tx = Mutex::new(started_tx);
        let release_rx = Mutex::new(release_rx);
        let server = sb.server_with_idle(Arc::new(move |_, _, _| {
            let look = std::thread::current().name() == Some("tadpole-look");
            if look && armed.swap(false, SeqCst) {
                started_tx.lock().unwrap().send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Idle::Yes
        }));
        set_days(&server, before);
        let (record, rows, settings, order) = read_batch(&server);
        set_days(&server, after);

        server.prewarm_looks();
        started_rx.recv().unwrap(); // one is under way, the other waits
        let queued = server.looks_queued();
        server
            .looker()
            .queue(&record, &rows, &settings, order, None);
        assert_eq!(server.looks_queued(), queued, "{after} days: queued over");
        release_tx.send(()).unwrap();
        server.wait_for_looks_finished(queued as u64);

        for path in [&one, &two] {
            let row = listed(&server, path);
            assert_eq!(
                row["cleanup"]["group"] == "ready_to_remove",
                ready,
                "{after} days: {row}"
            );
        }
        // Only the main checkout was still to be looked at.
        assert_eq!(
            server.looks_queued(),
            queued + 1,
            "{after} days: walked again"
        );
    }
}

/// Cleanup offers only repositories the service may touch; the list still shows the paused
/// one and the one on an absent volume, as not looked at. Whether the volume is there is
/// asked outside the registry lock (#998).
#[test]
fn candidates_leave_out_paused_and_absent_repositories_that_the_list_still_shows() {
    let sb = Sandbox::new();
    let (kept, paused, away) = (sb.repo("kept"), sb.repo("paused"), sb.repo("away"));
    let here = sb.merged(&kept, "wts/here", "here");
    let held = sb.merged(&paused, "wts/held", "held");
    let gone = sb.merged(&away, "wts/gone", "gone");
    let (server, _, _) = sb.enrolled_server(&kept);
    let (paused_id, _) = enroll(&server, &paused);
    let (away_id, _) = enroll(&server, &away);
    ok(&server, "repos.pause", json!({"repo_id": paused_id}));
    std::fs::create_dir(sb.root.join("unmounted")).unwrap();
    std::fs::rename(&away, sb.root.join("unmounted/away")).unwrap();
    {
        let mut reg = server.registry();
        let rid = tadpole_core::types::RepoId::new(away_id);
        let mut record = reg.repo(&rid).unwrap().expect("the repository");
        record.volume = VolumeId(std::fs::metadata(&sb.root).unwrap().dev().wrapping_add(1));
        record.volume_uuid = record.volume_uuid.map(|id| id ^ 1);
        reg.upsert_repo(&record).unwrap();
    }

    let offered = ok(
        &server,
        "cleanup.candidates",
        json!({"groups": ["current", "needs_review", "ready_to_remove"]}),
    );
    let paths: Vec<&str> = offered["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["worktree"]["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, [here.to_str().unwrap()]);
    for path in [&held, &gone] {
        let row = listed(&server, path);
        assert_eq!(row["cleanup"]["group"], "needs_review", "{row}");
        assert_eq!(row["cleanup"]["reasons"], json!(["unavailable"]), "{row}");
    }
    assert_eq!(
        listed(&server, &here)["cleanup"]["group"],
        "ready_to_remove"
    );
}

/// Kept looks are dropped only where the answer could differ: nothing is walked again for
/// a setting that does not decide eligibility, or an app default a repository overrides.
#[test]
fn a_setting_that_changes_no_judgement_walks_nothing_again() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let one = sb.merged(&main, "wts/one", "one");
    let (server, repo, _ids) = sb.enrolled_server(&main);
    set_override(&server, &repo, "inactivity_days", json!(30));
    listed(&server, &one);
    let queued = server.looks_queued();

    set_days(&server, 60);
    listed(&server, &one);
    ok(
        &server,
        "settings.set",
        json!({"app": {"launch_at_login": true}}),
    );
    listed(&server, &one);
    assert_eq!(server.looks_queued(), queued);
}

/// Looks already queued or running were asked under the old period. Whether or not
/// somebody asks again before they end, their answers are never shown as current.
#[test]
fn a_look_queued_or_under_way_across_a_change_is_never_shown_as_ready() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::sync::mpsc;
    for asked_while_held in [true, false] {
        let sb = Sandbox::new();
        let main = sb.repo("proj");
        let one = sb.merged(&main, "wts/one", "one");
        let two = sb.merged(&main, "wts/two", "two");
        {
            let first = sb.server();
            enroll(&first, &main);
        }
        // Holds the first background look: the other linked worktree stays queued.
        let armed = Arc::new(AtomicBool::new(true));
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let started_tx = Mutex::new(started_tx);
        let release_rx = Mutex::new(release_rx);
        let server = sb.server_with_idle(Arc::new(move |_, _, _| {
            let look = std::thread::current().name() == Some("tadpole-look");
            if look && armed.swap(false, SeqCst) {
                started_tx.lock().unwrap().send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Idle::Yes
        }));
        server.prewarm_looks();
        started_rx.recv().unwrap();
        set_days(&server, 60);

        let list = if asked_while_held {
            std::thread::scope(|scope| {
                let list = scope.spawn(|| ok(&server, "worktrees.list", json!({})));
                super::waits::until("the list to wait for its looks", || {
                    server.looks_awaited() > 0
                });
                release_tx.send(()).unwrap();
                list.join().unwrap()
            })
        } else {
            release_tx.send(()).unwrap();
            server.wait_for_looks_finished(2);
            ok(&server, "worktrees.list", json!({}))
        };
        for path in [&one, &two] {
            let row = list["worktrees"]
                .as_array()
                .unwrap()
                .iter()
                .find(|w| w["path"] == path.to_str().unwrap())
                .unwrap();
            assert!(
                row["cleanup"]["reasons"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("recently_active")),
                "asked while held {asked_while_held}: {row}"
            );
            assert_ne!(row["cleanup"]["group"], "ready_to_remove", "{row}");
        }
    }
}

/// A selection reviewed under the old period is judged again when it is applied.
#[test]
fn a_selection_reviewed_before_a_longer_idle_period_is_not_removed() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let one = sb.merged(&main, "wts/one", "one");
    let (server, _repo, ids) = sb.enrolled_server(&main);
    let id = &ids[&one];
    let dry = ok(
        &server,
        "cleanup.remove",
        json!({"worktree_ids": [id], "dry_run": true}),
    );
    assert_eq!(dry["removed"].as_array().unwrap().len(), 1, "{dry}");

    set_days(&server, 60);
    let r = ok(&server, "cleanup.remove", json!({"worktree_ids": [id]}));
    assert_eq!(r["removed"], json!([]), "{r}");
    assert_eq!(r["skipped"].as_array().unwrap().len(), 1, "{r}");
    assert!(one.join("one.txt").is_file());
}

/// The Cleanup screen reads again only when told a worktree changed. A change of policy
/// tells it, once, for the rows it was shown, and nothing is looked at until asked.
#[test]
fn a_changed_policy_announces_the_rows_it_affects_and_walks_nothing() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    sb.git(&main, &["branch", "behind"]);
    let one = sb.merged(&main, "wts/one", "one");
    let (server, repo, ids) = sb.enrolled_server(&main);
    listed(&server, &one);
    // The list stops waiting for a slow look, which then announces its own result.
    super::waits::until("no look is running", || server.look_workers_running() == 0);
    let (_conn, rx) = subscribe(&server, json!(["worktrees"]));
    let id = &ids[&one];
    let announced = || {
        std::iter::from_fn(|| rx.try_recv().ok())
            .map(|l| serde_json::from_str::<Value>(&l).unwrap())
            .filter(|e| {
                e["method"] == "events.worktreeChanged" && e["params"]["worktree_id"] == id.as_str()
            })
            .count()
    };
    let queued = server.looks_queued();

    set_days(&server, 60);
    assert_eq!(announced(), 1);
    set_days(&server, 60);
    assert_eq!(announced(), 0, "the same value again");
    assert_eq!(
        err_kind(
            &server,
            "settings.set",
            json!({"app": {"inactivity_days": 0}})
        ),
        "invalid_params"
    );
    assert_eq!(
        err_kind(
            &server,
            "settings.set",
            json!({"app": {"inactivity_days": 30},
                   "repo_override": {"repo_id": "repo_zzzzzz", "inactivity_days": 30}}),
        ),
        "repo_not_found"
    );
    assert_eq!(announced(), 0, "a write that failed");
    ok(
        &server,
        "settings.set",
        json!({"app": {"launch_at_login": true}}),
    );
    assert_eq!(announced(), 0, "a setting that decides nothing");

    // A repository's own period hides the app default.
    set_override(&server, &repo, "inactivity_days", json!(60));
    set_days(&server, 90);
    assert_eq!(announced(), 0, "the period that applies did not move");
    set_override(&server, &repo, "inactivity_days", json!(30));
    assert_eq!(announced(), 1);
    set_override(&server, &repo, "merge_target", json!("behind"));
    assert_eq!(announced(), 1);

    // Nothing is walked unasked, also not after a later reconcile pass.
    server.looker().refresh_shown(&server.registry);
    assert_eq!(server.looks_queued(), queued);
}

/// A call that read the settings or the rows before a change can reach a row after a newer
/// call has queued it. It must not replace or discard that newer check, nor be told "ready"
/// by what no longer applies (review of #987).
#[test]
fn an_older_call_resuming_never_replaces_a_newer_check() {
    use crate::server::removal::Look;
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::sync::mpsc;
    use std::time::Instant;
    for change in ["period", "activity"] {
        let sb = Sandbox::new();
        let main = sb.repo("proj");
        let one = sb.merged(&main, "wts/one", "one");
        let two = sb.merged(&main, "wts/two", "two");
        {
            let first = sb.server();
            enroll(&first, &main);
        }
        // Holds the first background look: the other linked worktree stays queued.
        let armed = Arc::new(AtomicBool::new(true));
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let started_tx = Mutex::new(started_tx);
        let release_rx = Mutex::new(release_rx);
        let server = sb.server_with_idle(Arc::new(move |_, _, _| {
            let look = std::thread::current().name() == Some("tadpole-look");
            if look && armed.swap(false, SeqCst) {
                started_tx.lock().unwrap().send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Idle::Yes
        }));
        // What the older call read before the change.
        let (repo, settings, rows) = {
            let reg = server.registry();
            let repo = reg.repos().unwrap().remove(0);
            let settings = Server::removal_settings(&reg, &repo).unwrap();
            let mut rows = reg.worktrees(&repo.id).unwrap();
            rows.retain(|w| !w.admin_id.is_empty());
            (repo, settings, rows)
        };
        let older = |how: Look| {
            for w in &rows {
                let mut value = json!({"kind": "linked", "merge": {"target": null}});
                server.classify_into(&repo, w, &settings, &mut value, repos::now_secs(), how);
                if matches!(how, Look::Cached { .. }) {
                    assert_ne!(
                        value["cleanup"]["group"], "ready_to_remove",
                        "{change}: {value}"
                    );
                }
            }
        };
        if change == "period" {
            set_days(&server, 60);
        } else {
            let mut reg = server.registry();
            for w in &rows {
                reg.set_last_activity(&w.id, Some(repos::now_secs() - DAY))
                    .unwrap();
            }
        }

        // A newer call: one row's check is under way, the other's is queued.
        server.prewarm_looks();
        started_rx.recv().unwrap();
        let queued = server.looks_queued();
        older(Look::Cached {
            wait_until: Instant::now(),
        });
        assert_eq!(server.looks_queued(), queued, "{change}: queued over");
        release_tx.send(()).unwrap();
        server.wait_for_looks_finished(queued as u64);

        // The newer checks were kept: only the main checkout is still to be looked at.
        let newer_stands = || {
            for path in [&one, &two] {
                let row = listed(&server, path);
                assert!(
                    row["cleanup"]["reasons"]
                        .as_array()
                        .unwrap()
                        .contains(&json!("recently_active")),
                    "{change}: {row}"
                );
            }
            assert_eq!(server.looks_queued(), queued + 1, "{change}: walked again");
        };
        newer_stands();
        // An older preview of the period that ends now is not kept over them either.
        if change == "period" {
            older(Look::Fresh);
            newer_stands();
        }
    }
}

/// The first check of a row is under way when the period changes. Nothing was shown yet, so
/// nothing announces it: the request that waits must ask again (review of #987).
#[test]
fn a_first_check_overtaken_by_a_change_is_asked_again_for_the_waiting_request() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::sync::mpsc;
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    sb.merged(&main, "wts/one", "one");
    {
        let first = sb.server();
        enroll(&first, &main);
    }
    let armed = Arc::new(AtomicBool::new(true));
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let started_tx = Mutex::new(started_tx);
    let release_rx = Mutex::new(release_rx);
    let server = sb.server_with_idle(Arc::new(move |_, _, _| {
        let look = std::thread::current().name() == Some("tadpole-look");
        if look && armed.swap(false, SeqCst) {
            started_tx.lock().unwrap().send(()).unwrap();
            release_rx.lock().unwrap().recv().unwrap();
        }
        Idle::Yes
    }));

    let reply = std::thread::scope(|scope| {
        let list = scope.spawn(|| ok(&server, "cleanup.candidates", json!({})));
        started_rx.recv().unwrap(); // the check under 14 days is under way
        super::waits::until("the request to wait", || server.waits_begun() > 0);
        assert_eq!(server.looks_queued(), 1);
        // Still quiet long enough: the row qualifies under the new period too.
        set_days(&server, 30);
        release_tx.send(()).unwrap();
        list.join().unwrap()
    });
    assert_eq!(server.looks_queued(), 2, "asked once more");
    let row = &reply["candidates"][0];
    assert_eq!(
        row["worktree"]["cleanup"]["group"], "ready_to_remove",
        "{reply}"
    );
    assert_eq!(row["selectable"], true, "{reply}");
}

/// An inspect that answers under a new period replaces the look under way, so the worker
/// throws that one away without a word: the inspect announces the row itself (review of
/// #1022).
#[test]
fn an_inspect_that_replaces_a_look_announces_the_row_it_changes() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::sync::mpsc;
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let one = sb.merged(&main, "wts/one", "one");
    let id = {
        let (_first, _repo, ids) = sb.enrolled_server(&main);
        ids[&one].clone()
    };
    let armed = Arc::new(AtomicBool::new(true));
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let started_tx = Mutex::new(started_tx);
    let release_rx = Mutex::new(release_rx);
    let server = sb
        .server_with_idle(Arc::new(move |_, _, _| {
            let look = std::thread::current().name() == Some("tadpole-look");
            if look && armed.swap(false, SeqCst) {
                started_tx.lock().unwrap().send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Idle::Yes
        }))
        .with_look_wait(Duration::from_millis(20));

    // The call gives up while the check is held, and shows the row as not looked at.
    let reply = ok(&server, "cleanup.candidates", json!({}));
    started_rx.recv().unwrap();
    let row = &reply["candidates"][0]["worktree"]["cleanup"];
    assert_eq!(row["reasons"], json!(["unavailable"]), "{reply}");
    set_days(&server, 30);
    let (_conn, rx) = subscribe(&server, json!(["worktrees"]));
    let announced = || {
        std::iter::from_fn(|| rx.try_recv().ok())
            .map(|l| serde_json::from_str::<Value>(&l).unwrap())
            .filter(|e| {
                e["method"] == "events.worktreeChanged" && e["params"]["worktree_id"] == id.as_str()
            })
            .count()
    };

    ok(
        &server,
        "worktrees.inspect",
        json!({"worktree_id": id.as_str()}),
    );
    assert_eq!(announced(), 1, "the row is shown differently now");
    release_tx.send(()).unwrap();
    server.wait_for_looks_finished(server.looks_queued() as u64);
    assert_eq!(announced(), 0, "the replaced look adds nothing");
    let reply = ok(&server, "cleanup.candidates", json!({}));
    assert_eq!(
        reply["candidates"][0]["worktree"]["cleanup"]["group"], "ready_to_remove",
        "{reply}"
    );
}

/// Queuing a repository's looks reads the repository once: a refresh of N rows reads its
/// N+1 records, not N squared (review of #987; one batch since #998).
#[test]
fn refreshing_a_list_reads_the_repository_once_to_queue_its_looks() {
    for n in [2_usize, 6] {
        let sb = Sandbox::new();
        let main = sb.repo("proj");
        for i in 0..n {
            sb.merged(&main, &format!("wts/w{i}"), &format!("w{i}"));
        }
        let (server, _repo, _ids) = sb.enrolled_server(&main);
        ok(&server, "cleanup.candidates", json!({}));
        server.wait_for_looks_finished(server.looks_queued() as u64);
        // Old enough to be refreshed, young enough to be shown at once.
        server.age_looks(Duration::from_secs(60));
        let before = server.rows_read_to_queue();
        ok(&server, "cleanup.candidates", json!({}));
        assert_eq!(server.rows_read_to_queue() - before, n + 1, "{n} rows");
        server.wait_for_looks_finished(server.looks_queued() as u64);
    }
}

/// A server whose first background look stops inside the idle check until told to go on,
/// with the count of background looks that reached it.
struct HeldLook {
    server: Server,
    started: std::sync::mpsc::Receiver<()>,
    release: std::sync::mpsc::Sender<()>,
    walked: Arc<std::sync::atomic::AtomicUsize>,
}

fn held_look(sb: &Sandbox) -> HeldLook {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    let (started_tx, started) = std::sync::mpsc::channel::<()>();
    let (release, release_rx) = std::sync::mpsc::channel::<()>();
    let started_tx = Mutex::new(started_tx);
    let release_rx = Mutex::new(release_rx);
    let walked = Arc::new(AtomicUsize::new(0));
    let count = walked.clone();
    let server = sb.server_with_idle(Arc::new(move |_, _, _| {
        if std::thread::current().name() == Some("tadpole-look") && count.fetch_add(1, SeqCst) == 0
        {
            started_tx.lock().unwrap().send(()).unwrap();
            release_rx.lock().unwrap().recv().unwrap();
        }
        Idle::Yes
    }));
    HeldLook {
        server,
        started,
        release,
        walked,
    }
}

/// Waits for the signal that a held check has started. A test that can never get it fails
/// here instead of hanging.
fn wait_for_start(started: &std::sync::mpsc::Receiver<()>) {
    started
        .recv_timeout(super::waits::HANG_GUARD)
        .expect("the held check never started");
}

/// Two merged worktrees in a repository an earlier run of the daemon enrolled, so nothing
/// has been looked at. Returns its id and the worktree paths.
fn two_unlooked(sb: &Sandbox) -> (String, [PathBuf; 2]) {
    let main = sb.repo("proj");
    let one = sb.merged(&main, "wts/one", "one");
    let two = sb.merged(&main, "wts/two", "two");
    let first = sb.server();
    let (repo, _ids) = enroll(&first, &main);
    (repo, [one, two])
}

/// Once a repository is paused or removed, no queued look of it starts (#1017).
#[test]
fn pausing_or_removing_a_repository_starts_no_queued_look() {
    use std::sync::atomic::Ordering::SeqCst;
    for method in ["repos.pause", "repos.remove"] {
        let sb = Sandbox::new();
        let (repo, _paths) = two_unlooked(&sb);
        let held = held_look(&sb);
        held.server.prewarm_looks();
        wait_for_start(&held.started); // one is under way, the other waits
        ok(&held.server, method, json!({"repo_id": repo}));
        assert_eq!(held.server.looks_pending(), 0, "{method}: still queued");
        held.release.send(()).unwrap();
        held.server.wait_for_looks_finished(1);
        assert_eq!(
            held.walked.load(SeqCst),
            1,
            "{method}: another look started"
        );
    }
}

/// A look that already waits for its turn has not started: a pause stops it too.
#[test]
fn a_look_waiting_its_turn_when_its_repository_is_paused_never_starts() {
    use super::look_pace::Entry;
    use std::sync::atomic::Ordering::SeqCst;
    let sb = Sandbox::new();
    let (repo, _paths) = two_unlooked(&sb);
    let held = held_look(&sb);
    let lane = held.server.look_lane();
    let Entry::Turn(turn) = lane.enter(|| false, Duration::ZERO) else {
        panic!("the lane was not free");
    };
    held.server.prewarm_looks();
    super::waits::until("the look waits for its turn", || lane.waiting() > 0);
    ok(&held.server, "repos.pause", json!({"repo_id": repo}));
    // So that a walk that should not start ends, and is counted.
    held.release.send(()).unwrap();
    drop(turn);
    held.server.wait_for_looks_finished(1);
    assert_eq!(
        held.walked.load(SeqCst),
        0,
        "a paused repository was walked"
    );
}

/// A batch read before a pause can reach the queue after it, and a list that read the
/// repository before the pause can ask after it. Neither queues anything (#1017).
#[test]
fn work_read_before_a_pause_is_not_queued_after_it() {
    let sb = Sandbox::new();
    let (repo, _paths) = two_unlooked(&sb);
    let server = sb.server();
    let (record, rows, settings, order) = read_batch(&server);
    ok(&server, "repos.pause", json!({"repo_id": repo}));

    server
        .looker()
        .queue(&record, &rows, &settings, order, None);
    assert_eq!(server.looks_queued(), 0, "the late batch was queued");

    let _asked = server.ask(&record, rows.iter().collect(), server.first_look_deadline());
    assert_eq!(server.looks_queued(), 0, "the stale caller queued looks");
}

/// Dropping queued work does not stop the repository from being looked at again.
#[test]
fn a_resumed_repository_is_looked_at_again() {
    let sb = Sandbox::new();
    let (repo, [one, _two]) = two_unlooked(&sb);
    let held = held_look(&sb);
    held.server.prewarm_looks();
    wait_for_start(&held.started);
    ok(&held.server, "repos.pause", json!({"repo_id": repo}));
    ok(&held.server, "repos.resume", json!({"repo_id": repo}));
    held.release.send(()).unwrap();
    let row = listed(&held.server, &one);
    assert_eq!(row["cleanup"]["group"], "ready_to_remove", "{row}");
}

/// A caller waiting for a first look is not left waiting for work that was dropped.
#[test]
fn a_pause_releases_a_caller_waiting_for_a_first_look() {
    let sb = Sandbox::new();
    let (repo, _paths) = two_unlooked(&sb);
    let HeldLook {
        server,
        started,
        release,
        walked: _,
    } = held_look(&sb);
    // Longer than the hang guard: only the pause can release the list in time.
    let server = server.with_look_wait(super::waits::HANG_GUARD * 2);
    let (answered_tx, answered) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        // Owned here, so that a failure below disconnects it before the scope joins.
        let release = release;
        scope.spawn(|| {
            answered_tx
                .send(ok(&server, "worktrees.list", json!({"repo_id": repo})))
                .unwrap();
        });
        wait_for_start(&started);
        ok(&server, "repos.pause", json!({"repo_id": repo}));
        let list = answered.recv_timeout(super::waits::HANG_GUARD);
        // Let the running look end whatever happened, so a failure does not hang.
        release.send(()).unwrap();
        list.expect("the list still waits");
    });
}

/// A look that waits for a dry run to let go of its worktree has not started either: a pause
/// or removal during that wait stops it (review of #1026).
#[test]
fn a_look_held_off_by_a_dry_run_never_starts_after_a_pause_or_removal() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
    use std::sync::mpsc;
    for method in ["repos.pause", "repos.remove"] {
        let sb = Sandbox::new();
        let main = sb.repo("proj");
        let one = sb.merged(&main, "wts/one", "one");
        let (repo, ids) = {
            let first = sb.server();
            enroll(&first, &main)
        };
        let armed = Arc::new(AtomicBool::new(true));
        let walked = Arc::new(AtomicUsize::new(0));
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let started_tx = Mutex::new(started_tx);
        let release_rx = Mutex::new(release_rx);
        let count = walked.clone();
        let server = sb.server_with_idle(Arc::new(move |_, _, _| {
            if std::thread::current().name() == Some("tadpole-look") {
                count.fetch_add(1, SeqCst);
            } else if armed.swap(false, SeqCst) {
                started_tx.lock().unwrap().send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Idle::Yes
        }));
        std::thread::scope(|scope| {
            // Owned here, so that a failure below disconnects it before the scope joins
            // the dry run's thread, which waits for it.
            let release_tx = release_tx;
            scope.spawn(|| {
                let dry_run = json!({"worktree_id": ids[&one], "dry_run": true});
                rpc(&server, "worktrees.remove", dry_run)
            });
            wait_for_start(&started_rx); // the dry run holds the worktree
            server.prewarm_looks();
            super::waits::until("the look is held off", || server.looks_held_off() == 1);
            ok(&server, method, json!({"repo_id": repo}));
            release_tx.send(()).unwrap();
        });
        server.wait_for_looks_finished(1);
        assert_eq!(walked.load(SeqCst), 0, "{method}: the repository was read");
    }
}
