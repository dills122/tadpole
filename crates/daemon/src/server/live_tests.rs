//! Tests for the live daemon (item DAEMON-1): the reconcile loop, the spool watcher and
//! the classifier calls. Every repository, spool and database is in a temp directory and
//! the loops are stopped when the server drops. No socket, no PATH or Git config change.

use std::io::Write;
use std::time::{Duration, Instant};

use super::*;
use crate::reconcile::Reconciler;

fn fast() -> live::LiveConfig {
    live::LiveConfig {
        reconcile_every: Duration::from_millis(100),
        spool_every: Duration::from_millis(20),
    }
}

/// Only the spool can make this daemon look: the periodic pass is an hour away.
fn spool_only() -> live::LiveConfig {
    live::LiveConfig {
        reconcile_every: Duration::from_secs(3600),
        spool_every: Duration::from_millis(20),
    }
}

fn eventually<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Some(v) = check() {
            return v;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("timed out waiting for: {what}");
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
    let dir = common.join("treepool/spool");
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
    server.start_live(config, sb.git());
    server
}

#[test]
fn a_worktree_made_after_enroll_is_listed_without_pause_and_resume() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = live_server(&sb, fast());
    let id = enroll(&server, &main);

    let wt = sb.linked(&main, "wts/later", "later");
    let row = eventually("the new worktree is listed", || row_for(&server, &id, &wt));
    assert_eq!(row["branch"], "later");
    // Plain Git made it, in an enabled repository: a miss, never claimed as managed.
    let row = eventually("its coverage is settled", || {
        row_for(&server, &id, &wt).filter(|r| r["coverage"]["state"] != "unknown")
    });
    assert_eq!(row["coverage"]["state"], "missed");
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
    let server = live_server(&sb, fast());
    let id = enroll(&server, &main);

    // What the clone backend leaves when a creation finishes (reconcile.rs MANAGED_MARKER).
    let admin = main.join(".git/worktrees/made");
    std::fs::write(
        admin.join("treepool-managed"),
        "backend=clone\nop=op_test\n",
    )
    .unwrap();
    let row = eventually("the marker makes it managed", || {
        row_for(&server, &id, &wt).filter(|r| r["coverage"]["state"] == "managed")
    });
    assert_eq!(row["coverage"]["reason"], Value::Null);
}

#[test]
fn a_spool_event_hints_a_pass_long_before_the_periodic_one() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = live_server(&sb, spool_only());
    let id = enroll(&server, &main);
    // Let the startup pass and the enroll hint settle, so what follows is the spool's doing.
    let wt = sb.linked(&main, "wts/spooled", "spooled");
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        row_for(&server, &id, &wt).is_none(),
        "no event yet, and the periodic pass is an hour away"
    );
    let now = repos::now_secs();
    append_spool(
        &main.join(".git"),
        &spool_line("1-1", "delegated", now, None, r#","reason":"force_flag""#),
    );
    eventually("the spool event triggers a pass", || {
        row_for(&server, &id, &wt)
    });
}

#[test]
fn the_spool_feeds_delegations_and_launchers_in_diagnostics_status() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = live_server(&sb, spool_only());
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
    // The spool is read as it grows, so a status taken after the first `delegated` line
    // can honestly say 1. Wait for the observable that ends the spool: both typed
    // delegations counted and the launcher seen. The assertions below stay exact.
    let status = eventually(
        "both delegations are counted and the launcher is seen",
        || {
            let st = ok(&server, "diagnostics.status", json!({}));
            let counted: u64 = st["delegations"]
                .as_array()
                .unwrap()
                .iter()
                .map(|d| d["count"].as_u64().unwrap_or(0))
                .sum();
            let seen = st["launchers"]
                .as_array()
                .unwrap()
                .iter()
                .any(|l| l["launcher"] == "claude_cli" && l["coverage"]["state"] == "managed");
            (counted >= 2 && seen).then_some(st)
        },
    );
    assert_eq!(
        status["delegations"],
        json!([{"repo_id": id, "reason": "force_flag", "count": 2}])
    );
    let launchers = status["launchers"].as_array().unwrap();
    assert_eq!(launchers.len(), 4);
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
    let server = live_server(&sb, fast());
    let id = enroll(&server, &main);
    eventually("listed", || row_for(&server, &id, &wt));
    std::fs::remove_dir_all(&wt).unwrap();
    let row = eventually("reported missing", || {
        row_for(&server, &id, &wt).filter(|r| r["presence"] != "present")
    });
    assert_eq!(row["presence"], "missing");
    // Still registered after more passes.
    std::thread::sleep(Duration::from_millis(400));
    assert!(row_for(&server, &id, &wt).is_some());
}

#[test]
fn inspect_and_the_list_both_ask_git_for_the_merge_status() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let same = sb.linked(&main, "wts/same", "same");
    let ahead = sb.linked(&main, "wts/ahead", "ahead");
    std::fs::write(ahead.join("new.txt"), "work\n").unwrap();
    sb.run(&ahead, &["add", "-A"]);
    sb.run(&ahead, &["commit", "-q", "-m", "work"]);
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
    use treepool_core::backend::StorageBackend;
    use treepool_core::clone::backend::{CloneBackend, CreateOptions, PathRepoResolver};
    use treepool_core::types::{
        BackendError, CommitId, Coverage, CreateOutcome, CreateRequest, Target,
    };

    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let plain = sb.linked(&main, "wts/plain", "plain");
    let server = live_server(&sb, fast());
    let id = enroll(&server, &main);

    let backend =
        CloneBackend::new(Arc::new(PathRepoResolver::with_git(sb.git()))).with_git(sb.git());
    let head = {
        let out = Command::new("/usr/bin/git")
            .args(["-C", s(&main), "rev-parse", "HEAD"])
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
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
        backend.inspect(&treepool_core::types::ViewHandle {
            path: plain.clone(),
            ..view.clone()
        }),
        Err(BackendError::ViewNotFound { .. })
    ));

    let row = eventually("the backend-made worktree is managed", || {
        row_for(&server, &id, &made).filter(|r| r["coverage"]["state"] == "managed")
    });
    assert_eq!(row["branch"], "cloned");
    let plain_row = eventually("the plain one is settled", || {
        row_for(&server, &id, &plain).filter(|r| r["coverage"]["state"] != "unknown")
    });
    assert_eq!(plain_row["coverage"]["state"], "missed");
}

#[test]
fn a_paused_repositorys_spool_is_not_read_until_it_is_resumed() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = live_server(&sb, spool_only());
    let id = enroll(&server, &main);
    ok(&server, "repos.pause", json!({"repo_id": id}));
    let now = repos::now_secs();
    append_spool(
        &main.join(".git"),
        &spool_line("3-1", "delegated", now, None, r#","reason":"force_flag""#),
    );
    std::thread::sleep(Duration::from_millis(500));
    let status = ok(&server, "diagnostics.status", json!({}));
    assert_eq!(status["delegations"], json!([]), "paused: nothing is read");

    ok(&server, "repos.resume", json!({"repo_id": id}));
    eventually("after resume the spool is read", || {
        let st = ok(&server, "diagnostics.status", json!({}));
        (st["delegations"].as_array().unwrap().len() == 1).then_some(())
    });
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
    sb.run(&wt, &["add", "-A"]);
    sb.run(&wt, &["commit", "-q", "-m", "work"]);
    let after = merge_of();
    assert_eq!(after["state"], "unknown", "{after}");
    assert_eq!(after["checked_at"], Value::Null);
    assert_eq!(after["stale"], true);

    // Once the registry has caught up, the real answer is given.
    {
        let rec = Reconciler::new(sb.git());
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

/// Notifications that arrive on `rx` within `wait`, parsed.
fn drain(rx: &std::sync::mpsc::Receiver<String>, wait: Duration) -> Vec<Value> {
    let mut out = Vec::new();
    let deadline = Instant::now() + wait;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(line) => out.push(serde_json::from_str(&line).unwrap()),
            Err(_) => break,
        }
    }
    out
}

/// Wait until a notification matching `want` arrives, collecting everything seen.
fn await_event(
    rx: &std::sync::mpsc::Receiver<String>,
    what: &str,
    want: impl Fn(&Value) -> bool,
) -> Value {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        for n in drain(rx, Duration::from_millis(100)) {
            if want(&n) {
                return n;
            }
        }
    }
    panic!("timed out waiting for: {what}");
}

#[test]
fn a_worktrees_subscriber_sees_git_derived_updates_and_removals() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/watched", "watched");
    let server = live_server(&sb, fast());
    let id = enroll(&server, &main);
    // The first pass over a repository only records what is there.
    let wid = eventually("listed and settled", || {
        row_for(&server, &id, &wt)
            .filter(|r| r["coverage"]["state"] != "unknown")
            .map(|r| r["id"].as_str().unwrap().to_owned())
    });

    let (conn, rx) = server.connect();
    let out = server.handle_line(
        &conn,
        &req(1, "events.subscribe", json!({"topics": ["worktrees"]})),
    );
    server.activate(&out);

    // A commit moves the worktree's HEAD: no spool event, no coverage change.
    std::fs::write(wt.join("n.txt"), "x\n").unwrap();
    sb.run(&wt, &["add", "-A"]);
    sb.run(&wt, &["commit", "-q", "-m", "n"]);
    let ev = await_event(&rx, "an update for the moved HEAD", |n| {
        from_the_pass(n) && n["params"]["worktree_id"] == wid
    });
    assert_eq!(ev["params"]["change"], "updated");
    assert_eq!(ev["params"]["repo_id"], id);
    let fields = ev["params"]["fields"].as_array().unwrap();
    assert!(fields.contains(&json!("merge")), "{ev}");

    // A new worktree is announced as added.
    let other = sb.linked(&main, "wts/other", "other");
    let added = await_event(&rx, "an add", |n| {
        n["method"] == "events.worktreeChanged" && n["params"]["change"] == "added"
    });
    let other_id = row_for(&server, &id, &other).unwrap()["id"].clone();
    assert_eq!(added["params"]["worktree_id"], other_id);

    // `git worktree remove` takes the row away: a removal names the worktree.
    sb.run(&main, &["worktree", "remove", "--force", s(&wt)]);
    let removed = await_event(&rx, "a removal", |n| {
        n["method"] == "events.worktreeChanged" && n["params"]["change"] == "removed"
    });
    assert_eq!(removed["params"]["worktree_id"], wid);
    assert_eq!(removed["params"]["repo_id"], id);
}

#[test]
fn an_unchanged_repository_publishes_no_worktree_events() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/quiet", "quiet");
    let server = live_server(&sb, fast());
    let id = enroll(&server, &main);
    eventually("settled", || {
        row_for(&server, &id, &wt).filter(|r| r["coverage"]["state"] != "unknown")
    });
    std::thread::sleep(Duration::from_millis(300));
    let (conn, rx) = server.connect();
    let out = server.handle_line(
        &conn,
        &req(1, "events.subscribe", json!({"topics": ["worktrees"]})),
    );
    server.activate(&out);
    let seen = drain(&rx, Duration::from_millis(700));
    assert!(
        seen.iter().all(|n| !from_the_pass(n)),
        "several passes over an unchanged repository say nothing: {seen:?}"
    );
}

#[test]
fn a_moved_worktree_is_announced_so_a_worktrees_subscriber_refetches_its_path() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/before", "mover");
    let server = live_server(&sb, fast());
    let id = enroll(&server, &main);
    let wid = eventually("listed and settled", || {
        row_for(&server, &id, &wt)
            .filter(|r| r["coverage"]["state"] != "unknown")
            .map(|r| r["id"].as_str().unwrap().to_owned())
    });
    let (conn, rx) = server.connect();
    let out = server.handle_line(
        &conn,
        &req(1, "events.subscribe", json!({"topics": ["worktrees"]})),
    );
    server.activate(&out);

    // Same admin directory, so the same id; only the path differs. HEAD, presence and
    // coverage stay as they were.
    let after = sb.root.join("wts/after");
    sb.run(&main, &["worktree", "move", s(&wt), s(&after)]);
    // A pass that finished before the subscription (the one that settled the row's
    // coverage) can still be announced after it, as an `updated` that has nothing to do
    // with the move, and the background space scan sends its own events. A move is
    // announced as `presence` (see `changed_fields`), and the row is committed to the
    // registry before the event goes out, so wait for exactly that: a `presence` update
    // from the pass for this id once the row is at the new path.
    let ev = await_event(&rx, "a presence update for the moved path", |n| {
        from_the_pass(n)
            && n["params"]["worktree_id"] == wid
            && n["params"]["change"] == "updated"
            && n["params"]["fields"]
                .as_array()
                .is_some_and(|f| f.iter().any(|x| x == "presence"))
            && row_for(&server, &id, &after).is_some()
    });
    assert_eq!(ev["params"]["change"], "updated");
    assert!(
        !ev["params"]["fields"].as_array().unwrap().is_empty(),
        "{ev}"
    );
    assert_eq!(row_for(&server, &id, &after).unwrap()["id"], wid);
}

// ---- adoption report (item 2.7r) ---------------------------------------------

/// The report's entry for `path`, if the daemon has produced one yet.
fn adoption_entry(server: &Server, path: &Path) -> Option<Value> {
    server.adoption_report()["worktrees"]
        .as_array()?
        .iter()
        .find(|w| Path::new(w["path"].as_str().unwrap()) == path)
        .cloned()
}

#[test]
fn the_running_daemon_reports_existing_worktrees_and_keeps_the_report_current() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/existing", "existing");
    let server = live_server(&sb, fast());
    // Before anything is enrolled the report exists and is empty; re-share is off.
    let empty = server.adoption_report();
    assert_eq!(empty["reshare"], "off");
    assert_eq!(empty["summary"]["existing"], 0);

    let id = enroll(&server, &main);
    let entry = eventually("the existing worktree is in the report", || {
        adoption_entry(&server, &wt).filter(|e| e["coverage"] == "missed")
    });
    assert_eq!(entry["reasons"], json!(["ReshareOff"]));
    assert_eq!(entry["candidate"], true);

    // A state change (Git locks it) is picked up by the next pass, with no hint from us
    // beyond the periodic pass.
    sb.run(&main, &["worktree", "lock", wt.to_str().unwrap()]);
    let entry = eventually("the lock shows up", || {
        adoption_entry(&server, &wt).filter(|e| e["reasons"].as_array().unwrap().len() == 2)
    });
    assert_eq!(entry["reasons"], json!(["ReshareOff", "Locked"]));
    assert_eq!(entry["candidate"], false);
    sb.run(&main, &["worktree", "unlock", wt.to_str().unwrap()]);

    // Pause, then resume.
    ok(&server, "repos.pause", json!({"repo_id": id}));
    let entry = eventually("pause shows up", || {
        adoption_entry(&server, &wt).filter(|e| e["reasons"].to_string().contains("RepoPaused"))
    });
    assert_eq!(entry["candidate"], false);
    ok(&server, "repos.resume", json!({"repo_id": id}));
    let entry = eventually("resume clears the pause reason", || {
        adoption_entry(&server, &wt).filter(|e| e["reasons"] == json!(["ReshareOff"]))
    });
    assert_eq!(entry["coverage"], "missed");

    // The daemon only reported: the worktree is still registered with Git and unlocked.
    assert!(wt.join(".git").is_file());
    assert!(main.join(".git/worktrees/existing").is_dir());
    assert!(!main.join(".git/worktrees/existing/locked").exists());
    let before = server.adoption_report();
    drop(server);

    // A restart reaches the same answer from the registry and the disk.
    let server = live_server(&sb, fast());
    let again = eventually("the restarted daemon reports it", || {
        let r = server.adoption_report();
        (r["summary"]["existing"] == 1).then_some(r)
    });
    assert_eq!(again, before);
}
