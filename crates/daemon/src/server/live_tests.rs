//! Tests for the live daemon (item DAEMON-1): the reconcile loop, the spool watcher and
//! the classifier calls. Every repository, spool and database is in a temp directory and
//! the loops are stopped when the server drops. No socket, no PATH or Git config change.

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use serde_json::{json, Value};
use tadpole_core::types::RepoId;

use super::*;
use crate::reconcile::Reconciler;

/// No timer ever fires: both intervals are an hour away, and a test makes each one elapse
/// itself with `Server::reconcile_now` (the periodic pass) and `Server::spool_poll_now`
/// (the spool poll). Nothing here waits on a clock, so a slow machine cannot change what a
/// test sees: each call returns once the pass or poll, and the events it sent, are done.
fn manual() -> live::LiveConfig {
    live::LiveConfig {
        reconcile_every: Duration::from_secs(3600),
        spool_every: Duration::from_secs(3600),
    }
}

fn row_for(server: &Server, repo: &str, path: &Path) -> Option<Value> {
    ok(server, "worktrees.list", json!({"repo_id": repo}))["worktrees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| Path::new(w["path"].as_str().unwrap()) == path)
        .cloned()
}

fn enroll(server: &Server, main: &Path) -> String {
    ok(server, "repos.enroll", json!({"path": s(main)}))["repo"]["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn append_spool(common: &Path, line: &str) {
    let dir = common.join("tadpole/spool");
    std::fs::create_dir_all(&dir).unwrap();
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("events.jsonl"))
        .unwrap();
    writeln!(f, "{line}").unwrap();
}

/// One spool line in the shim's v1 format (docs/gates/evidence/shim-spool.md).
fn spool_line(id: &str, kind: &str, at: i64, label: Option<&str>, extra: &str) -> String {
    let label = label.map_or("null".to_owned(), |l| format!("\"{l}\""));
    format!(
        r#"{{"v":1,"id":"{id}","at":{at},"kind":"{kind}","repo":"/r/.git","launcher":{{"label":{label},"shim_dir":null,"parent_pid":1,"parent_exe":null}}{extra}}}"#
    )
}

fn live_server(sb: &Sandbox, config: live::LiveConfig) -> Server {
    let server = sb.server();
    server.start_live(config, sb.scrubbed_git());
    server
}

#[test]
fn a_worktree_made_after_enroll_is_listed_without_pause_and_resume() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = live_server(&sb, manual());
    let id = enroll(&server, &main);

    // The pass enrolling asked for is over, so only the periodic one can find what comes next.
    server.reconcile_now();
    let wt = sb.linked(&main, "wts/later", "later");
    assert!(
        row_for(&server, &id, &wt).is_none(),
        "not known before a pass"
    );
    server.reconcile_now();
    let row = row_for(&server, &id, &wt).expect("the periodic pass lists the new worktree");
    assert_eq!(row["branch"], "later");
    // Plain Git made it, in an enabled repository: a miss, never claimed as managed.
    assert_eq!(row["coverage"]["state"], "missed", "{row}");
    let main_row = row_for(&server, &id, &main).unwrap();
    assert_eq!(main_row["coverage"]["state"], "unmanaged");

    let status = ok(&server, "diagnostics.status", json!({}));
    assert_eq!(status["counts"]["worktrees"], 2);
    assert_eq!(status["counts"]["missed"], 1);
}

#[test]
fn a_worktree_with_the_creation_marker_reports_managed() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/made", "made");
    let server = live_server(&sb, manual());
    let id = enroll(&server, &main);
    // Settle the first pass, which records the startup snapshot without announcements.
    server.reconcile_now();
    let wid = row_for(&server, &id, &wt).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (_conn, rx) = subscribe(&server, json!(["worktrees"]));

    // What the clone backend leaves when a creation finishes (reconcile.rs MANAGED_MARKER).
    let admin = main.join(".git/worktrees/made");
    std::fs::write(admin.join("tadpole-managed"), "backend=clone\nop=op_test\n").unwrap();
    server.reconcile_now();
    let row = row_for(&server, &id, &wt).unwrap();
    assert_eq!(row["coverage"]["state"], "managed", "{row}");
    assert_eq!(row["coverage"]["reason"], Value::Null);
    let ev = find_event(
        &sent_so_far(&rx),
        "an update naming coverage for the newly managed worktree",
        |n| {
            from_the_pass(n)
                && n["params"]["worktree_id"] == wid
                && n["params"]["change"] == "updated"
                && n["params"]["fields"]
                    .as_array()
                    .is_some_and(|f| f.iter().any(|x| x == "coverage"))
        },
    );
    assert_eq!(ev["params"]["repo_id"], id);

    // An unchanged pass says nothing about coverage.
    server.reconcile_now();
    let unchanged = sent_so_far(&rx);
    assert!(
        unchanged.iter().all(|n| !(from_the_pass(n)
            && n["params"]["fields"]
                .as_array()
                .is_some_and(|f| f.iter().any(|x| x == "coverage")))),
        "an unchanged pass announced coverage: {unchanged:?}"
    );
}

#[test]
fn a_spool_event_hints_a_pass_long_before_the_periodic_one() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = live_server(&sb, manual());
    let id = enroll(&server, &main);
    // The pass enrolling asked for is over, and the periodic one never runs in this test: only
    // the spool event can make the daemon look at the repository again.
    server.reconcile_now();
    let wt = sb.linked(&main, "wts/spooled", "spooled");
    let now = repos::now_secs();
    append_spool(
        &main.join(".git"),
        &spool_line("1-1", "delegated", now, None, r#","reason":"force_flag""#),
    );
    assert!(
        row_for(&server, &id, &wt).is_none(),
        "not known before a pass"
    );
    server.spool_poll_now();
    assert!(
        row_for(&server, &id, &wt).is_some(),
        "the spool event triggers a pass"
    );
}

#[test]
fn the_spool_feeds_delegations_and_launchers_in_diagnostics_status() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = live_server(&sb, manual());
    let id = enroll(&server, &main);
    let common = main.join(".git");
    let now = repos::now_secs();
    append_spool(
        &common,
        &spool_line("2-1", "created", now, Some("claude_cli"), r#","path":"/w""#),
    );
    for n in 0..2 {
        append_spool(
            &common,
            &spool_line(
                &format!("2-d{n}"),
                "delegated",
                now,
                None,
                r#","reason":"force_flag""#,
            ),
        );
    }
    // Neither of these is a creation or a typed delegation: they count nowhere.
    append_spool(
        &common,
        &spool_line(
            "2-x",
            "declined",
            now,
            None,
            r#","why":"refused_path_exists""#,
        ),
    );
    append_spool(&common, "this line is junk");
    // One poll reads what the spool holds now: both typed delegations counted and the
    // launcher seen. The assertions below stay exact.
    server.spool_poll_now();
    let status = ok(&server, "diagnostics.status", json!({}));
    assert_eq!(
        status["delegations"],
        json!([{"repo_id": id, "reason": "force_flag", "count": 2}])
    );
    let launchers = status["launchers"].as_array().unwrap();
    assert_eq!(launchers.len(), crate::coverage::Launcher::ALL.len());
    let state = |name: &str| {
        launchers.iter().find(|l| l["launcher"] == name).unwrap()["coverage"]["state"].clone()
    };
    assert_eq!(state("claude_cli"), "managed");
    assert_eq!(state("codex_desktop"), "missed");
}

#[test]
fn without_the_live_loops_launchers_and_delegations_are_empty() {
    let sb = Sandbox::new();
    let server = sb.server();
    let status = ok(&server, "diagnostics.status", json!({}));
    assert_eq!(status["launchers"], json!([]));
    assert_eq!(status["delegations"], json!([]));
}

#[test]
fn a_vanished_worktree_directory_is_never_pruned_by_the_live_pass() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/gone", "gone");
    let server = live_server(&sb, manual());
    let id = enroll(&server, &main);
    assert!(row_for(&server, &id, &wt).is_some(), "listed");
    // The directory is gone before the pass starts (the delete is finished), so the pass
    // sees it whole: `missing`, not the `unknown` a half-deleted one would give.
    std::fs::remove_dir_all(&wt).unwrap();
    server.reconcile_now();
    let row = row_for(&server, &id, &wt).expect("still registered");
    assert_eq!(row["presence"], "missing", "{row}");
    // Still registered after more passes.
    for _ in 0..3 {
        server.reconcile_now();
    }
    assert!(row_for(&server, &id, &wt).is_some());
}

#[test]
fn inspect_and_the_list_both_ask_git_for_the_merge_status() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let same = sb.linked(&main, "wts/same", "same");
    let ahead = sb.linked(&main, "wts/ahead", "ahead");
    std::fs::write(ahead.join("new.txt"), "work\n").unwrap();
    sb.git(&ahead, &["add", "-A"]);
    sb.git(&ahead, &["commit", "-q", "-m", "work"]);
    let server = sb.server();
    let id = enroll(&server, &main);

    let inspect = |p: &Path| {
        let w = row_for(&server, &id, p).unwrap();
        ok(
            &server,
            "worktrees.inspect",
            json!({"worktree_id": w["id"]}),
        )["worktree"]
            .clone()
    };
    let same_row = inspect(&same);
    assert_eq!(same_row["merge"]["state"], "included");
    assert_eq!(same_row["merge"]["target"], "refs/heads/main");
    assert_eq!(same_row["merge"]["stale"], false);
    assert_eq!(inspect(&ahead)["merge"]["state"], "not_confirmed");
    // The list asks the same engine, so the two screens agree (usability pass 1, M4).
    assert_eq!(
        row_for(&server, &id, &same).unwrap()["merge"]["state"],
        "included"
    );
    assert_eq!(
        row_for(&server, &id, &ahead).unwrap()["merge"]["state"],
        "not_confirmed"
    );
}

#[test]
fn a_configured_merge_target_is_used_and_a_missing_one_is_unknown() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/x", "x");
    let server = sb.server();
    let id = enroll(&server, &main);
    ok(
        &server,
        "settings.set",
        json!({"repo_override": {"repo_id": id, "merge_target": "refs/heads/nonexistent"}}),
    );
    let w = row_for(&server, &id, &wt).unwrap();
    let r = ok(
        &server,
        "worktrees.inspect",
        json!({"worktree_id": w["id"]}),
    );
    assert_eq!(r["worktree"]["merge"]["state"], "unknown");
    assert_eq!(r["worktree"]["merge"]["target"], "refs/heads/nonexistent");
}

/// The daemon's `managed` is the clone backend's own answer: a worktree made by the real
/// `CloneBackend` is `managed` in the registry exactly when `CloneBackend::inspect` says
/// so, and a plain-Git one is `ViewNotFound` for the backend and `missed` for the daemon.
#[test]
fn the_daemons_managed_agrees_with_the_clone_backends_inspect() {
    use std::sync::Arc;
    use tadpole_core::backend::StorageBackend;
    use tadpole_core::clone::backend::{CloneBackend, CreateOptions, PathRepoResolver};
    use tadpole_core::types::{
        BackendError, CommitId, Coverage, CreateOutcome, CreateRequest, Target,
    };

    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let plain = sb.linked(&main, "wts/plain", "plain");
    let server = live_server(&sb, manual());
    let id = enroll(&server, &main);

    let backend = CloneBackend::new(Arc::new(PathRepoResolver::with_git(sb.scrubbed_git())))
        .with_git(sb.scrubbed_git());
    let head = sb.git(&main, &["rev-parse", "HEAD"]);
    let made = sb.root.join("wts/cloned");
    let outcome = backend
        .create(
            &CreateRequest {
                repo: RepoId::new(s(&main)),
                worktree_path: made.clone(),
                target: Target::NewBranch {
                    name: "cloned".into(),
                    at: CommitId::new(head),
                },
            },
            &CreateOptions::default(),
        )
        .expect("create");
    let CreateOutcome::Created(view) = outcome else {
        // A volume without clones hands the request to Git: nothing to compare here.
        eprintln!("skipped: the temp volume does not support clones: {outcome:?}");
        return;
    };
    assert_eq!(backend.inspect(&view).unwrap().coverage, Coverage::Managed);
    assert!(matches!(
        backend.inspect(&tadpole_core::types::ViewHandle {
            path: plain.clone(),
            ..view.clone()
        }),
        Err(BackendError::ViewNotFound { .. })
    ));

    server.reconcile_now();
    let row = row_for(&server, &id, &made).unwrap();
    assert_eq!(row["coverage"]["state"], "managed", "{row}");
    assert_eq!(row["branch"], "cloned");
    let plain_row = row_for(&server, &id, &plain).unwrap();
    assert_eq!(plain_row["coverage"]["state"], "missed", "{plain_row}");
}

#[test]
fn inspect_does_not_present_a_stale_commits_merge_status_as_current() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/moving", "moving");
    let server = sb.server();
    let id = enroll(&server, &main);
    let wid = row_for(&server, &id, &wt).unwrap()["id"].clone();
    let merge_of = || {
        ok(&server, "worktrees.inspect", json!({"worktree_id": wid}))["worktree"]["merge"].clone()
    };
    assert_eq!(merge_of()["state"], "included");

    // A commit lands after the last pass; no hint is raised for commits.
    std::fs::write(wt.join("new.txt"), "work\n").unwrap();
    sb.git(&wt, &["add", "-A"]);
    sb.git(&wt, &["commit", "-q", "-m", "work"]);
    let after = merge_of();
    assert_eq!(after["state"], "unknown", "{after}");
    assert_eq!(after["checked_at"], Value::Null);
    assert_eq!(after["stale"], true);

    // Once the registry has caught up, the real answer is given.
    {
        let rec = Reconciler::new(sb.scrubbed_git());
        let hint = [crate::reconcile::Hint::Repo(RepoId::new(id.clone()))];
        rec.pass(&server.registry, Some(&hint)).unwrap();
    }
    assert_eq!(merge_of()["state"], "not_confirmed");

    // A vanished worktree directory is unknown too.
    std::fs::remove_dir_all(&wt).unwrap();
    assert_eq!(merge_of()["state"], "unknown");
}

/// A `worktreeChanged` the reconcile pass sent. The background space scan sends its own
/// (`fields` is only `["space"]`, its numbers landing at a time these tests do not control),
/// and these tests are about what Git and the pass change.
fn from_the_pass(n: &Value) -> bool {
    n["method"] == "events.worktreeChanged" && n["params"]["fields"] != json!(["space"])
}

/// Every notification already on `rx`, parsed. A pass sends its events before
/// `Server::reconcile_now` returns, so after that call this is everything the pass said; it
/// never waits.
fn sent_so_far(rx: &std::sync::mpsc::Receiver<String>) -> Vec<Value> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .map(|line| serde_json::from_str(&line).unwrap())
        .collect()
}

/// The first of `events` matching `want`, or a failure that shows everything that was sent.
fn find_event(events: &[Value], what: &str, want: impl Fn(&Value) -> bool) -> Value {
    events
        .iter()
        .find(|n| want(n))
        .unwrap_or_else(|| panic!("no event for: {what}; sent: {events:?}"))
        .clone()
}

#[test]
fn a_worktrees_subscriber_sees_git_derived_updates_and_removals() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/watched", "watched");
    let server = live_server(&sb, manual());
    let id = enroll(&server, &main);
    // The first pass over a repository only records what is there.
    server.reconcile_now();
    let wid = row_for(&server, &id, &wt).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let (conn, rx) = server.connect();
    let out = server.handle_line(
        &conn,
        &req(1, "events.subscribe", json!({"topics": ["worktrees"]})),
    );
    server.activate(&out);

    // A commit moves the worktree's HEAD: no spool event, no coverage change.
    std::fs::write(wt.join("n.txt"), "x\n").unwrap();
    sb.git(&wt, &["add", "-A"]);
    sb.git(&wt, &["commit", "-q", "-m", "n"]);
    server.reconcile_now();
    let ev = find_event(&sent_so_far(&rx), "an update for the moved HEAD", |n| {
        from_the_pass(n) && n["params"]["worktree_id"] == wid
    });
    assert_eq!(ev["params"]["change"], "updated");
    assert_eq!(ev["params"]["repo_id"], id);
    let fields = ev["params"]["fields"].as_array().unwrap();
    for field in ["local_changes", "merge", "cleanup"] {
        assert!(fields.contains(&json!(field)), "missing {field}: {ev}");
    }

    // A new worktree is announced as added.
    let other = sb.linked(&main, "wts/other", "other");
    server.reconcile_now();
    let added = find_event(&sent_so_far(&rx), "an add", |n| {
        n["method"] == "events.worktreeChanged" && n["params"]["change"] == "added"
    });
    let other_id = row_for(&server, &id, &other).unwrap()["id"].clone();
    assert_eq!(added["params"]["worktree_id"], other_id);
    assert_eq!(
        added["params"]["fields"],
        json!([
            "presence",
            "coverage",
            "local_changes",
            "merge",
            "activity",
            "cleanup",
            "space"
        ])
    );

    // `git worktree remove` takes the row away: a removal names the worktree.
    sb.git(&main, &["worktree", "remove", "--force", s(&wt)]);
    server.reconcile_now();
    let removed = find_event(&sent_so_far(&rx), "a removal", |n| {
        n["method"] == "events.worktreeChanged" && n["params"]["change"] == "removed"
    });
    assert_eq!(removed["params"]["worktree_id"], wid);
    assert_eq!(removed["params"]["repo_id"], id);
}

#[test]
fn a_moved_worktree_is_announced_so_a_worktrees_subscriber_refetches_its_path() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/before", "mover");
    let server = live_server(&sb, manual());
    let id = enroll(&server, &main);
    server.reconcile_now();
    let wid = row_for(&server, &id, &wt).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (conn, rx) = server.connect();
    let out = server.handle_line(
        &conn,
        &req(1, "events.subscribe", json!({"topics": ["worktrees"]})),
    );
    server.activate(&out);

    // Same admin directory, so the same id; only the path differs. HEAD, presence and
    // coverage stay as they were.
    let after = sb.root.join("wts/after");
    sb.git(&main, &["worktree", "move", s(&wt), s(&after)]);
    // A move is announced as `presence` (see `changed_fields`), and the row is committed to
    // the registry before the event goes out. The pass has ended when `reconcile_now`
    // returns, so its events are all there; the space scan's own (`["space"]`) are not the
    // pass's and `from_the_pass` skips them.
    server.reconcile_now();
    assert!(
        row_for(&server, &id, &after).is_some(),
        "the row is at the new path"
    );
    let ev = find_event(
        &sent_so_far(&rx),
        "a presence update for the moved path",
        |n| {
            from_the_pass(n)
                && n["params"]["worktree_id"] == wid
                && n["params"]["change"] == "updated"
                && n["params"]["fields"]
                    .as_array()
                    .is_some_and(|f| f.iter().any(|x| x == "presence"))
        },
    );
    assert_eq!(ev["params"]["change"], "updated");
    assert!(
        !ev["params"]["fields"].as_array().unwrap().is_empty(),
        "{ev}"
    );
    assert_eq!(row_for(&server, &id, &after).unwrap()["id"], wid);
}

// ---- live event diffing and spool polling ------------------------------------

#[test]
fn an_unchanged_pass_announces_no_worktree_change() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let _wt = sb.linked(&main, "wts/quiet", "quiet");
    let server = live_server(&sb, manual());
    let _id = enroll(&server, &main);
    // Settle the first pass over the enrolled repository so its snapshot exists.
    server.reconcile_now();
    let (_conn, rx) = subscribe(&server, json!(["worktrees"]));

    // Two passes with nothing changed between them: the second announces nothing.
    server.reconcile_now();
    let _ = sent_so_far(&rx);
    server.reconcile_now();
    let pass_events: Vec<Value> = sent_so_far(&rx).into_iter().filter(from_the_pass).collect();
    assert!(
        pass_events.is_empty(),
        "an unchanged pass announced worktree changes: {pass_events:?}"
    );
}

#[test]
fn the_first_pass_after_restart_announces_a_removal_made_before_it() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/restart", "restart");
    // A sibling keeps the parent directory populated, so dropping the missing row is
    // vouched for on the first pass (reconcile.rs vouches_for_missing).
    let _keep = sb.linked(&main, "wts/keep", "keep");
    let server = live_server(&sb, manual());
    let id = enroll(&server, &main);
    server.reconcile_now();
    let wid = row_for(&server, &id, &wt).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    drop(server);

    // While no daemon runs, the worktree leaves Git; the registry still holds its row.
    sb.git(&main, &["worktree", "remove", "--force", s(&wt)]);
    {
        let reg = sb.registry();
        assert!(
            reg.worktrees(&RepoId::new(id.clone()))
                .unwrap()
                .iter()
                .any(|w| w.id.as_str() == wid),
            "the startup registry still has the removed worktree's row"
        );
    }

    // Subscribe before the live loops start, so the first pass's event is heard.
    let server = sb.server();
    let (_conn, rx) = subscribe(&server, json!(["worktrees"]));
    server.start_live(manual(), sb.scrubbed_git());
    server.reconcile_now();
    let removed = find_event(
        &sent_so_far(&rx),
        "a removal from the first pass after restart",
        |n| {
            n["method"] == "events.worktreeChanged"
                && n["params"]["change"] == "removed"
                && n["params"]["worktree_id"] == wid
        },
    );
    assert_eq!(removed["params"]["repo_id"], id);
}

#[test]
fn added_events_are_sent_in_ascending_worktree_id_order() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = live_server(&sb, manual());
    let _id = enroll(&server, &main);
    server.reconcile_now();
    let (_conn, rx) = subscribe(&server, json!(["worktrees"]));

    // Eight rows make an accidental ascending HashMap iteration order negligible
    // (1/8!): removing `added.sort()` fails the order check almost surely.
    for i in 0..8 {
        let name = format!("added-{i}");
        let _ = sb.linked(&main, &format!("wts/{name}"), &name);
    }
    server.reconcile_now();
    let added: Vec<String> = sent_so_far(&rx)
        .into_iter()
        .filter(|n| n["method"] == "events.worktreeChanged" && n["params"]["change"] == "added")
        .map(|n| n["params"]["worktree_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(added.len(), 8, "all new worktrees were added: {added:?}");
    let mut sorted = added.clone();
    sorted.sort();
    assert_eq!(
        added, sorted,
        "added events must be sent in ascending worktree id order"
    );
}

#[test]
fn removing_a_worktree_publishes_repo_changed() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/leaving", "leaving");
    let server = live_server(&sb, manual());
    let id = enroll(&server, &main);
    server.reconcile_now();
    let (_conn, rx) = subscribe(&server, json!(["repos"]));

    sb.git(&main, &["worktree", "remove", "--force", s(&wt)]);
    server.reconcile_now();
    let changed = find_event(&sent_so_far(&rx), "events.repoChanged for the repo", |n| {
        n["method"] == "events.repoChanged" && n["params"]["repo_id"] == id
    });
    assert_eq!(changed["params"]["change"], "updated");
}

/// Issue #929: every pass used to count every row as updated, so every repository was
/// announced as changed every 30 s, and the app re-listed and re-checked every worktree.
#[test]
fn two_identical_reconcile_passes_publish_no_repo_changed() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/quiet", "quiet");
    let server = live_server(&sb, manual());
    let id = enroll(&server, &main);
    server.reconcile_now();
    let (_conn, rx) = subscribe(&server, json!(["repos"]));

    server.reconcile_now();
    server.reconcile_now();
    let repo_events: Vec<Value> = sent_so_far(&rx)
        .into_iter()
        .filter(|n| n["method"] == "events.repoChanged")
        .collect();
    assert!(
        repo_events.is_empty(),
        "unchanged passes announced repository changes: {repo_events:?}"
    );

    // A real change still does: a commit moves the worktree's HEAD.
    std::fs::write(wt.join("n.txt"), "x\n").unwrap();
    sb.git(&wt, &["add", "-A"]);
    sb.git(&wt, &["commit", "-q", "-m", "n"]);
    server.reconcile_now();
    find_event(
        &sent_so_far(&rx),
        "events.repoChanged after a commit",
        |n| n["method"] == "events.repoChanged" && n["params"]["repo_id"] == id,
    );
}

// ---- what is looked at again, and when (issue #929) ---------------------------------

/// A live server whose looks are never young enough to serve without asking for a new one,
/// and never so old that a request waits for it: every list queues background looks.
fn background_server(sb: &Sandbox) -> Server {
    let server = sb
        .server()
        .with_look_age(Duration::ZERO, Duration::from_secs(3600));
    server.start_live(manual(), sb.scrubbed_git());
    server
}

/// Blocks until every look queued so far has finished.
fn looks_quiet(server: &Server) {
    server.wait_for_looks_finished(server.looks_queued() as u64);
}

/// The first `events.worktreeChanged` from a look of `wid` that names `field`, waiting on
/// the channel (the worker publishes after it counts the look finished).
fn next_look_change(rx: &std::sync::mpsc::Receiver<String>, wid: &str, field: &str) -> Value {
    loop {
        let line = rx
            .recv_timeout(super::waits::HANG_GUARD)
            .unwrap_or_else(|e| panic!("no look change of {wid} naming {field}: {e}"));
        let n: Value = serde_json::from_str(&line).unwrap();
        if n["method"] == "events.worktreeChanged"
            && n["params"]["worktree_id"] == wid
            && n["params"]["fields"]
                .as_array()
                .is_some_and(|f| f.iter().any(|x| x == field))
        {
            return n;
        }
    }
}

/// Background refreshes of two repositories walk one worktree at a time: two walks at once
/// are twice the burst.
#[test]
fn background_refreshes_of_two_repositories_do_not_run_together() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;
    use tadpole_core::clone::idle::Idle;
    let sb = Sandbox::new();
    let (one, two) = (sb.repo("one"), sb.repo("two"));
    let held = Arc::new(AtomicBool::new(false));
    let inside = Arc::new(AtomicUsize::new(0));
    let (gate, count) = (held.clone(), inside.clone());
    let server = sb
        .server_with_idle(Arc::new(move |_, _, _| {
            count.fetch_add(1, Ordering::SeqCst);
            while gate.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            count.fetch_sub(1, Ordering::SeqCst);
            Idle::Yes
        }))
        .with_look_age(Duration::ZERO, Duration::from_secs(3600));
    let ids = [enroll(&server, &one), enroll(&server, &two)];
    for id in &ids {
        ok(&server, "worktrees.list", json!({"repo_id": id}));
    }
    looks_quiet(&server);

    held.store(true, Ordering::SeqCst);
    ok(&server, "worktrees.list", json!({}));
    let lane = server.look_lane();
    super::waits::until("one refresh looking and the other waiting its turn", || {
        inside.load(Ordering::SeqCst) == 1 && lane.waiting() == 1
    });
    held.store(false, Ordering::SeqCst);
    looks_quiet(&server);
}

/// A refresh waiting for its turn lets a look somebody waits for go first, without a turn.
#[test]
fn a_first_look_does_not_wait_behind_a_refresh_waiting_its_turn() {
    use super::look_pace::Entry;
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = background_server(&sb);
    let id = enroll(&server, &main);
    server.reconcile_now();
    ok(&server, "worktrees.list", json!({"repo_id": id}));
    looks_quiet(&server);
    let lane = server.look_lane();
    let Entry::Turn(turn) = lane.enter(|| false, Duration::ZERO) else {
        panic!("the lane was not free");
    };

    let new = sb.linked(&main, "wts/new", "new");
    server.reconcile_now();
    let done = server.looks_finished();
    let row = row_for(&server, &id, &new).unwrap();
    assert_eq!(row["local_changes"]["state"], "clean", "{row}");
    server.wait_for_looks_finished(done + 1);
    assert_eq!(
        server.looks_finished(),
        done + 1,
        "the refresh did not wait for its turn"
    );
    drop(turn);
    server.wait_for_looks_finished(done + 2);
}

/// A row whose recorded activity moves while its refresh waits for a turn is waited for
/// from then on: nothing on screen fits it any more.
#[test]
fn a_refresh_that_becomes_waited_for_stops_waiting_for_its_turn() {
    use super::look_pace::Entry;
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = background_server(&sb);
    let id = enroll(&server, &main);
    server.reconcile_now();
    let row = row_for(&server, &id, &main).unwrap();
    let wid = crate::registry::WorktreeId::new(row["id"].as_str().unwrap());
    looks_quiet(&server);
    let lane = server.look_lane();
    let Entry::Turn(_turn) = lane.enter(|| false, Duration::ZERO) else {
        panic!("the lane was not free");
    };
    let done = server.looks_finished();
    row_for(&server, &id, &main).unwrap(); // queues a refresh, which waits
    super::waits::until("the refresh was taken", || server.looks_pending() == 0);

    server
        .registry()
        .set_last_activity(&wid, Some(123))
        .unwrap();
    row_for(&server, &id, &main).unwrap();
    // The lane stays taken: a refresh still waiting for it would never finish.
    server.wait_for_looks_finished(done + 1);
}

/// A menu bar app subscribes and is then hidden: it asks for nothing. However old the looks
/// and the space numbers are, no pass walks or scans anything, and nothing is announced.
/// The next list looks again and waits for what it finds.
#[test]
fn passes_for_a_subscriber_that_asks_nothing_walk_and_scan_nothing() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tadpole_core::clone::idle::Idle;
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/still", "still");
    // Numbers and looks are old at once.
    let space: &'static crate::space_report::SpaceReporter = Box::leak(Box::new(
        crate::space_report::SpaceReporter::new(Duration::ZERO, Default::default()),
    ));
    let probes = Arc::new(AtomicUsize::new(0));
    let counter = probes.clone();
    let server = sb
        .server_with_idle(Arc::new(move |_, _, _| {
            counter.fetch_add(1, Ordering::SeqCst);
            Idle::Yes
        }))
        .with_space(space)
        .with_look_age(Duration::ZERO, Duration::ZERO);
    server.start_live(manual(), sb.scrubbed_git());
    let id = enroll(&server, &main);
    server.reconcile_now();
    let (_conn, rx) = subscribe(&server, json!(["repos", "worktrees"]));
    let wid = row_for(&server, &id, &wt).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    next_look_change(&rx, &wid, "space"); // the list's scan is over
    looks_quiet(&server);
    let before = (
        server.looks_queued(),
        probes.load(Ordering::SeqCst),
        space.scans(),
    );

    std::fs::write(wt.join("notes.txt"), "edited, not committed\n").unwrap();
    for _ in 0..5 {
        server.reconcile_now();
    }
    assert_eq!(
        (
            server.looks_queued(),
            probes.load(Ordering::SeqCst),
            space.scans()
        ),
        before,
        "a pass looked or scanned for a client that asked nothing"
    );

    let row = row_for(&server, &id, &wt).unwrap();
    assert_eq!(row["local_changes"]["state"], "changes", "{row}");
}

/// The shim's spool moves a worktree's recorded activity, which no pass announces. The
/// next pass looks at it again, however young its look.
#[test]
fn a_shown_worktree_whose_activity_moved_is_looked_at_on_the_next_pass() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/busy", "busy");
    let server = live_server(&sb, manual());
    let id = enroll(&server, &main);
    server.reconcile_now();
    let wid = row_for(&server, &id, &wt).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (_conn, _rx) = subscribe(&server, json!(["worktrees"]));
    server.reconcile_now();
    let queued = server.looks_queued();
    server
        .registry()
        .set_last_activity(&crate::registry::WorktreeId::new(wid), Some(1_700_000_000))
        .unwrap();
    server.reconcile_now();
    assert_eq!(server.looks_queued(), queued + 1);
}

/// A failed look drops the shown look, so only the refresh tries again: once the failed-look
/// retry time has passed, the next pass looks again and the open screen hears of it,
/// without any client request in between.
#[test]
fn a_shown_worktree_whose_look_failed_is_looked_at_again_by_the_next_pass() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/flaky", "flaky");
    let server = sb.server().with_failed_look_retry(Duration::ZERO);
    server.start_live(manual(), sb.scrubbed_git());
    let id = enroll(&server, &main);
    server.reconcile_now();
    let row = row_for(&server, &id, &wt).unwrap();
    assert_eq!(row["local_changes"]["state"], "clean", "{row}");
    let wid = row["id"].as_str().unwrap().to_owned();
    let (_conn, rx) = subscribe(&server, json!(["worktrees"]));

    // The worker's look fails once (what it gets when Git cannot answer).
    let job = {
        let reg = server.registry();
        let w = reg
            .worktrees(&tadpole_core::types::RepoId::new(id.clone()))
            .unwrap()
            .into_iter()
            .find(|w| w.path == wt)
            .unwrap();
        let repo = reg.repo(&w.repo).unwrap().unwrap();
        let settings = Server::removal_settings(&reg, &repo).unwrap();
        super::removal::LookJob {
            repo,
            w,
            settings,
            order: crate::space_report::read_order(),
        }
    };
    server.look_worker(&job.repo.id).finish(&job, None);
    next_look_change(&rx, &wid, "local_changes"); // the failure itself

    let queued = server.looks_queued();
    server.reconcile_now();
    assert_eq!(
        server.looks_queued(),
        queued + 1,
        "the failed path was not retried"
    );
    next_look_change(&rx, &wid, "local_changes"); // the recovery
}

/// A server whose looks stay inside the idle check while `held` is set, and whose space
/// scans block until the test releases them; and one repository with a linked worktree,
/// listed once, with its first scan done. Returns the repository and worktree ids.
fn listed_and_measured(
    sb: &Sandbox,
    held: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    scan_limit: Option<Duration>,
) -> (
    Server,
    std::sync::Arc<crate::space_report::controlled::Control>,
    &'static crate::space_report::SpaceReporter,
    String,
    PathBuf,
) {
    use crate::space_report::{controlled::blocking, CACHE_TTL};
    use std::sync::atomic::Ordering;
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/feature", "feature");
    let (ctl, reporter) = blocking(CACHE_TTL);
    let reporter: &'static _ = Box::leak(Box::new(reporter));
    let gate = std::sync::Arc::clone(held);
    let mut server = sb
        .server_with_idle(std::sync::Arc::new(move |_, _, _| {
            while gate.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
            tadpole_core::clone::idle::Idle::Yes
        }))
        .with_space(reporter);
    if let Some(limit) = scan_limit {
        server = server.with_scan_limit(limit);
    }
    let (_conn, rx) = subscribe(&server, json!(["worktrees"]));
    let id = enroll(&server, &main);
    let wid = row_for(&server, &id, &wt).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    ctl.wait_started();
    ctl.release();
    next_look_change(&rx, &wid, "space");
    looks_quiet(&server);
    (server, ctl, reporter, id, wt)
}

/// S140: the activity checks of a read go first and its space scan after them, so the two
/// do not load the machine together and the scan's open directories do not make a worktree
/// look in use. The expired looks here are queued by the same list that wants the scan.
#[test]
fn a_space_scan_starts_after_the_looks_the_same_list_queued() {
    use crate::space_report::CACHE_TTL;
    use std::sync::atomic::Ordering;
    let sb = Sandbox::new();
    let held = std::sync::Arc::default();
    let (server, ctl, reporter, id, wt) = listed_and_measured(&sb, &held, None);
    let (scans, waited) = (reporter.scans(), server.scan_held());

    held.store(true, Ordering::SeqCst);
    // Older than the thirty seconds a look is served quietly, younger than five minutes.
    server.age_looks(Duration::from_secs(60));
    ctl.advance(CACHE_TTL);
    row_for(&server, &id, &wt).unwrap();
    super::waits::until("the scan found the looks in its way", || {
        server.scan_held() > waited
    });
    assert_eq!(
        ctl.running.load(Ordering::SeqCst),
        0,
        "a scan ran beside the looks"
    );
    assert_eq!(reporter.scans(), scans);

    held.store(false, Ordering::SeqCst);
    ctl.wait_started();
    ctl.release();
    looks_quiet(&server);
}

/// Looks that never end do not starve the space numbers: past the limit the scan runs
/// beside them.
#[test]
fn looks_that_do_not_end_delay_a_space_scan_only_so_long() {
    use crate::space_report::CACHE_TTL;
    use std::sync::atomic::Ordering;
    let sb = Sandbox::new();
    let held = std::sync::Arc::default();
    let limit = Some(Duration::from_millis(20));
    let (server, ctl, _, id, wt) = listed_and_measured(&sb, &held, limit);

    held.store(true, Ordering::SeqCst);
    server.age_looks(Duration::from_secs(60));
    ctl.advance(CACHE_TTL);
    row_for(&server, &id, &wt).unwrap();
    // The look is still held: only the limit can let this scan in.
    ctl.wait_started();
    ctl.release();
    held.store(false, Ordering::SeqCst);
    looks_quiet(&server);
}

/// A scan behind another at the one-scan gate takes its turn late. Its wait for the looks
/// ends 30 seconds (here 20 ms) after it was queued, not after it got the gate.
#[test]
fn a_space_scans_wait_for_looks_runs_from_when_it_was_queued() {
    use std::sync::atomic::Ordering;
    let sb = Sandbox::new();
    let held = std::sync::Arc::default();
    let limit = Duration::from_millis(20);
    let (server, _ctl, _, id, wt) = listed_and_measured(&sb, &held, Some(limit));

    held.store(true, Ordering::SeqCst);
    server.age_looks(Duration::from_secs(60));
    // The numbers are fresh, so this list queues looks and no scan.
    row_for(&server, &id, &wt).unwrap();
    let turn = server.scan_turn();
    let queued = std::time::Instant::now();
    super::waits::until("the scan's time is up", || queued.elapsed() > limit);
    let waited = server.scan_held();
    turn(&|| false);
    assert_eq!(server.scan_held(), waited, "the turn started a new wait");

    held.store(false, Ordering::SeqCst);
    looks_quiet(&server);
}

/// Build output grows: nothing announces it and no pass scans for it. The next list starts
/// the expired space scan, and the screen hears of the new numbers.
#[test]
fn shown_space_numbers_are_measured_again_when_they_are_asked_for() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/build", "build");
    std::fs::write(wt.join("out.bin"), vec![1u8; 4096]).unwrap();
    // Numbers expire at once, so every ask may rescan.
    let space: &'static crate::space_report::SpaceReporter = Box::leak(Box::new(
        crate::space_report::SpaceReporter::new(Duration::ZERO, Default::default()),
    ));
    let server = sb.server().with_space(space);
    server.start_live(manual(), sb.scrubbed_git());
    let id = enroll(&server, &main);
    server.reconcile_now();
    let (_conn, rx) = subscribe(&server, json!(["worktrees"]));
    let wid = row_for(&server, &id, &wt).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // The list's own scan reports its first numbers; only then is no scan running.
    next_look_change(&rx, &wid, "space");

    std::fs::write(wt.join("out.bin"), vec![1u8; 1 << 20]).unwrap();
    server.reconcile_now();
    row_for(&server, &id, &wt).unwrap();
    next_look_change(&rx, &wid, "space");
}

#[test]
fn with_nobody_listening_a_moved_activity_is_not_looked_at() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/alone", "alone");
    let server = live_server(&sb, manual());
    let id = enroll(&server, &main);
    server.reconcile_now();
    let wid = row_for(&server, &id, &wt).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let queued = server.looks_queued();
    server
        .registry()
        .set_last_activity(&crate::registry::WorktreeId::new(wid), Some(1_700_000_000))
        .unwrap();
    server.reconcile_now();
    assert_eq!(
        server.looks_queued(),
        queued,
        "no subscriber, yet looks were queued"
    );
}

#[test]
fn a_paused_repository_spool_is_not_read() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = live_server(&sb, manual());
    let id = enroll(&server, &main);
    ok(&server, "repos.pause", json!({"repo_id": id}));
    let common = main.join(".git");
    let now = repos::now_secs();
    append_spool(
        &common,
        &spool_line("8-d", "delegated", now, None, r#","reason":"force_flag""#),
    );
    append_spool(
        &common,
        &spool_line("8-c", "created", now, Some("claude_cli"), r#","path":"/w""#),
    );
    server.spool_poll_now();

    let status = ok(&server, "diagnostics.status", json!({}));
    assert_eq!(status["delegations"], json!([]));
    let launchers = status["launchers"].as_array().unwrap();
    let claude = launchers
        .iter()
        .find(|l| l["launcher"] == "claude_cli")
        .unwrap();
    assert_eq!(claude["coverage"]["state"], "missed");
}

#[test]
fn a_created_spool_event_reaches_the_ledger() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = live_server(&sb, manual());
    let id = enroll(&server, &main);
    let now = repos::now_secs();
    append_spool(
        &main.join(".git"),
        &spool_line("9-c", "created", now, None, r#","path":"/w""#),
    );
    server.spool_poll_now();

    let rate = lock(&server.observed)
        .ledger
        .rate(&RepoId::new(id), repos::now_secs());
    assert_eq!(rate.created, 1);
    assert_eq!(rate.delegated, 0);
}

#[test]
fn failed_and_declined_spool_events_do_not_count() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = live_server(&sb, manual());
    let id = enroll(&server, &main);
    let common = main.join(".git");
    let now = repos::now_secs();
    append_spool(&common, &spool_line("11-f", "failed", now, None, ""));
    append_spool(
        &common,
        &spool_line(
            "11-d",
            "declined",
            now,
            None,
            r#","why":"refused_path_exists""#,
        ),
    );
    server.spool_poll_now();

    let rate = lock(&server.observed)
        .ledger
        .rate(&RepoId::new(id), repos::now_secs());
    assert_eq!(rate.created, 0);
    assert_eq!(rate.delegated, 0);
}
