//! Tests for the repository, worktree and diagnostics handlers (item 2.2b). Every
//! repository, worktree, marker and database lives in a temp directory; Git runs with an
//! empty HOME and no global or system config. No daemon, socket outside a temp dir, or
//! background process is started.

use super::waits::{self, HANG_GUARD};
use super::*;
use serde_json::{json, Value};
use std::path::Path;
use tadpole_core::types::{BackendId, RepoId, Support, VolumeId};

use crate::marker;
use crate::registry::{Availability, Management, RepoRecord};
use crate::testsupport::Sandbox;

use super::testkit::*;

// ---- helpers --------------------------------------------------------------

/// Worktree rows with `merge.checked_at` (the time of the check) blanked, so two calls a
/// second apart compare equal.
fn without_check_time(mut rows: Value) -> Value {
    let list = match rows.get_mut("worktrees") {
        Some(inner) => inner,
        None => &mut rows,
    };
    for row in list.as_array_mut().unwrap() {
        row["merge"]["checked_at"] = Value::Null;
    }
    rows
}

fn marker_text(common_dir: &Path) -> Option<&'static str> {
    marker::read(common_dir).map(marker::Marker::as_text)
}

// ---- time ------------------------------------------------------------------

#[test]
fn timestamps_are_rfc3339_utc() {
    assert_eq!(repos::rfc3339(0), "1970-01-01T00:00:00Z");
    assert_eq!(repos::rfc3339(1_700_000_000), "2023-11-14T22:13:20Z");
    assert_eq!(repos::rfc3339(951_782_400), "2000-02-29T00:00:00Z");
    assert_eq!(repos::rfc3339(1_796_515_200), "2026-12-06T00:00:00Z");
    assert_eq!(repos::rfc3339(-1), "1969-12-31T23:59:59Z");
}

// ---- enroll, list, pause, resume, remove -----------------------------------

#[test]
fn enroll_list_pause_resume_remove_round_trip_with_the_marker() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/feature", "feature");
    let common = main.join(".git");
    let server = sb.server();

    // Enrolling from the linked checkout resolves to the repository.
    let r = ok(&server, "repos.enroll", json!({"path": s(&wt)}));
    assert_eq!(r["already_enrolled"], false);
    assert_eq!(r["resolved_from"], s(&wt));
    assert_eq!(r["repo"]["management"], "enabled");
    assert_eq!(r["repo"]["availability"], "available");
    assert_eq!(r["repo"]["backend"], "clone");
    assert_eq!(r["repo"]["counts"]["worktrees"], 2);
    let id = r["repo"]["id"].as_str().unwrap().to_owned();
    assert_eq!(marker_text(&common), Some("enabled"));
    assert_eq!(
        std::fs::read(marker::path(&common)).unwrap(),
        b"enabled",
        "exact bytes the shim reads"
    );

    // A second enrollment, from the primary path, changes nothing.
    let again = ok(&server, "repos.enroll", json!({"path": s(&main)}));
    assert_eq!(again["already_enrolled"], true);
    assert_eq!(again["resolved_from"], Value::Null);
    assert_eq!(again["repo"]["id"], id);

    let list = ok(&server, "repos.list", json!({}));
    assert_eq!(list["repos"].as_array().unwrap().len(), 1);
    assert_eq!(list["repos"][0]["id"], id);
    let vols = list["volumes"].as_array().unwrap();
    assert_eq!(vols.len(), 1);
    assert_eq!(vols[0]["online"], true);
    assert_eq!(vols[0]["id"], list["repos"][0]["volume_id"]);
    assert!(vols[0]["free_bytes"].as_u64().unwrap() > 0);

    // Filtering by a volume nothing is on gives nothing.
    let none = ok(&server, "repos.list", json!({"volume_id": "vol_ffffffff"}));
    assert_eq!(none["repos"], json!([]));
    assert_eq!(none["volumes"], json!([]));

    let p = ok(&server, "repos.pause", json!({"repo_id": id}));
    assert_eq!(p["repo"]["management"], "paused");
    assert_eq!(marker_text(&common), Some("paused"));
    let p2 = ok(&server, "repos.pause", json!({"repo_id": id}));
    assert_eq!(p2["repo"]["management"], "paused", "idempotent");
    let list = ok(&server, "repos.list", json!({}));
    assert_eq!(list["repos"][0]["management"], "paused");

    let r = ok(&server, "repos.resume", json!({"repo_id": id}));
    assert_eq!(r["repo"]["management"], "enabled");
    assert_eq!(r["reconcile_started"], true);
    assert_eq!(marker_text(&common), Some("enabled"));

    // Remove deregisters. Nothing on disk is deleted; the marker is left on `paused`.
    let rm = ok(&server, "repos.remove", json!({"repo_id": id}));
    assert_eq!(rm["repo_id"], id);
    assert_eq!(
        rm["released_worktrees"], 1,
        "one linked worktree, not the main one"
    );
    assert_eq!(ok(&server, "repos.list", json!({}))["repos"], json!([]));
    assert!(main.join("README").is_file());
    assert!(wt.join("README").is_file());
    assert!(common.is_dir());
    assert_eq!(marker_text(&common), Some("paused"));
    assert_eq!(
        err_kind(&server, "repos.remove", json!({"repo_id": id})),
        "repo_not_found"
    );

    // Enrolling again brings it back under the same id.
    let back = ok(&server, "repos.enroll", json!({"path": s(&main)}));
    assert_eq!(back["already_enrolled"], false);
    assert_eq!(back["repo"]["id"], id);
    assert_eq!(marker_text(&common), Some("enabled"));
}

#[test]
fn repo_changes_are_published_to_subscribers() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = sb.server();
    let (conn, rx) = server.connect();
    let sub = server.handle_line(
        &conn,
        &req(1, "events.subscribe", json!({"topics": ["repos"]})),
    );
    server.activate(&sub);
    let call = |id: i64, m: &str, p: Value| {
        let out = server.handle_line(&conn, &req(id, m, p));
        serde_json::from_str::<Value>(&out.lines[0]).unwrap()
    };
    let r = call(2, "repos.enroll", json!({"path": s(&main)}));
    let id = r["result"]["repo"]["id"].as_str().unwrap().to_owned();
    call(3, "repos.pause", json!({"repo_id": id}));
    call(4, "repos.resume", json!({"repo_id": id}));
    call(5, "repos.remove", json!({"repo_id": id}));
    let events: Vec<Value> = std::iter::from_fn(|| rx.try_recv().ok())
        .map(|l| serde_json::from_str::<Value>(&l).unwrap())
        .filter(|v| v["method"] == "events.repoChanged")
        .collect();
    let changes: Vec<&str> = events
        .iter()
        .map(|e| e["params"]["change"].as_str().unwrap())
        .collect();
    assert_eq!(changes, ["added", "updated", "updated", "removed"]);
    assert!(events.iter().all(|e| e["params"]["repo_id"] == id));
}

#[test]
fn a_failed_marker_write_still_publishes_the_change() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    // A plain file where the marker directory belongs: the marker cannot be written.
    std::fs::write(main.join(".git").join(marker::DIR), "in the way").unwrap();
    let server = sb.server();
    let (conn, rx) = server.connect();
    let sub = server.handle_line(
        &conn,
        &req(1, "events.subscribe", json!({"topics": ["repos"]})),
    );
    server.activate(&sub);
    let reply = |id: i64, m: &str, p: Value| {
        let out = server.handle_line(&conn, &req(id, m, p));
        serde_json::from_str::<Value>(&out.lines[0]).unwrap()
    };
    let r = reply(2, "repos.enroll", json!({"path": s(&main)}));
    assert_eq!(r["error"]["data"]["kind"], "internal_error");
    // The repository is registered, and a subscriber was told so.
    let list = reply(3, "repos.list", json!({}));
    let id = list["result"]["repos"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let changes: Vec<Value> = std::iter::from_fn(|| rx.try_recv().ok())
        .map(|l| serde_json::from_str::<Value>(&l).unwrap())
        .filter(|v| v["method"] == "events.repoChanged")
        .collect();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0]["params"]["change"], "added");
    assert_eq!(changes[0]["params"]["repo_id"], id);

    // Resume has the same shape: marker fails, registry changed, event published.
    reply(4, "repos.pause", json!({"repo_id": id}));
    let _ = std::iter::from_fn(|| rx.try_recv().ok()).count();
    let r = reply(5, "repos.resume", json!({"repo_id": id}));
    assert_eq!(r["error"]["data"]["kind"], "internal_error");
    let changes: Vec<Value> = std::iter::from_fn(|| rx.try_recv().ok())
        .map(|l| serde_json::from_str::<Value>(&l).unwrap())
        .filter(|v| v["method"] == "events.repoChanged")
        .collect();
    assert_eq!(changes.len(), 1, "{changes:?}");
}

#[test]
fn enroll_errors_are_typed_and_change_nothing() {
    let sb = Sandbox::new();
    let server = sb.server();
    let plain = sb.root.join("not-a-repo");
    std::fs::create_dir_all(&plain).unwrap();

    assert_eq!(
        err_kind(&server, "repos.enroll", json!({"path": s(&plain)})),
        "not_a_repository"
    );
    assert_eq!(
        err_kind(&server, "repos.enroll", json!({"path": "relative/path"})),
        "invalid_params"
    );
    assert_eq!(
        err_kind(&server, "repos.enroll", json!({})),
        "invalid_params"
    );
    assert_eq!(
        err_kind(&server, "repos.enroll", json!({"path": "/x", "extra": 1})),
        "invalid_params"
    );
    assert_eq!(ok(&server, "repos.list", json!({}))["repos"], json!([]));

    // A volume that cannot host clones: refused, nothing written into the repository.
    let main = sb.repo("proj");
    let unsupported =
        Server::new(sb.registry()).with_enroller(sb.enroller_with(|_| {
            Support::Unsupported(tadpole_core::types::UnsupportedReason::NotApfs)
        }));
    assert_eq!(
        err_kind(&unsupported, "repos.enroll", json!({"path": s(&main)})),
        "volume_unsupported"
    );
    assert!(!main.join(".git").join(marker::DIR).exists());
    assert_eq!(
        ok(&unsupported, "repos.list", json!({}))["repos"],
        json!([])
    );
}

#[test]
fn unknown_repositories_and_bad_ids_are_refused() {
    let sb = Sandbox::new();
    let server = sb.server();
    for m in ["repos.pause", "repos.resume", "repos.remove"] {
        assert_eq!(
            err_kind(&server, m, json!({"repo_id": "repo_abc"})),
            "repo_not_found",
            "{m}"
        );
        assert_eq!(
            err_kind(&server, m, json!({"repo_id": "nope"})),
            "invalid_params",
            "{m}"
        );
        assert_eq!(err_kind(&server, m, json!({})), "invalid_params", "{m}");
    }
    assert_eq!(
        err_kind(&server, "worktrees.list", json!({"repo_id": "repo_abc"})),
        "repo_not_found"
    );
    assert_eq!(
        err_kind(
            &server,
            "worktrees.inspect",
            json!({"worktree_id": "wt_abc"})
        ),
        "worktree_not_found"
    );
    assert_eq!(
        err_kind(&server, "worktrees.inspect", json!({"worktree_id": "x"})),
        "invalid_params"
    );
}

#[test]
fn resume_on_an_offline_volume_changes_nothing_and_writes_no_marker() {
    let sb = Sandbox::new();
    let common = sb.root.join("gone/.git");
    let mut reg = sb.registry();
    reg.upsert_repo(&RepoRecord {
        id: RepoId::new("repo_off"),
        display_name: "off".into(),
        common_dir: common.clone(),
        primary_path: common.parent().unwrap().to_path_buf(),
        // A device number no directory here has: its volume is not mounted.
        volume: VolumeId(u64::MAX),
        volume_uuid: None,
        backend: BackendId::new("clone"),
        management: Management::Paused,
        availability: Availability::Available,
    })
    .unwrap();
    let server = Server::new(reg).with_enroller(sb.enroller_with(|_| Support::Supported));
    assert_eq!(
        err_kind(&server, "repos.resume", json!({"repo_id": "repo_off"})),
        "volume_unavailable"
    );
    let list = ok(&server, "repos.list", json!({}));
    assert_eq!(list["repos"][0]["management"], "paused");
    assert_eq!(list["volumes"][0]["online"], false);
    assert_eq!(list["volumes"][0]["apfs"], Value::Null);
    assert_eq!(list["volumes"][0]["free_bytes"], Value::Null);
    assert!(!sb.root.join("gone").exists(), "no directory was created");

    // Pause and remove of a repository whose Git directory is gone work and create nothing.
    ok(&server, "repos.pause", json!({"repo_id": "repo_off"}));
    ok(&server, "repos.remove", json!({"repo_id": "repo_off"}));
    assert!(!sb.root.join("gone").exists());
}

// ---- failure ordering --------------------------------------------------------

#[test]
fn a_marker_that_cannot_be_written_leaves_pause_and_remove_unchanged() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let common = main.join(".git");
    let server = sb.server();
    let id = ok(&server, "repos.enroll", json!({"path": s(&main)}))["repo"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // Replace the marker directory with a plain file: nothing can be written under it.
    std::fs::remove_dir_all(common.join(marker::DIR)).unwrap();
    std::fs::write(common.join(marker::DIR), "in the way").unwrap();

    assert_eq!(
        err_kind(&server, "repos.pause", json!({"repo_id": id})),
        "internal_error"
    );
    // `repos.remove` goes through `leave::leave` (item 2.9), which cannot read the
    // operation journal under the blocked marker directory and refuses as busy: it fails
    // closed and changes nothing, which is what this test pins.
    assert_eq!(
        err_kind(&server, "repos.remove", json!({"repo_id": id})),
        "busy"
    );
    let list = ok(&server, "repos.list", json!({}));
    assert_eq!(
        list["repos"][0]["management"], "enabled",
        "registry untouched"
    );
    assert_eq!(
        std::fs::read(common.join(marker::DIR)).unwrap(),
        b"in the way"
    );

    // Enrolling again reports the failure too (the entry exists; the marker is missing,
    // which the shim reads as "not enabled").
    assert_eq!(
        err_kind(&server, "repos.enroll", json!({"path": s(&main)})),
        "internal_error"
    );
    // Clear the obstruction: the same call repairs the marker.
    std::fs::remove_file(common.join(marker::DIR)).unwrap();
    ok(&server, "repos.enroll", json!({"path": s(&main)}));
    assert_eq!(marker_text(&common), Some("enabled"));
}

#[test]
fn sync_markers_makes_the_disk_agree_with_the_registry() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let common = main.join(".git");
    let server = sb.server();
    let id = ok(&server, "repos.enroll", json!({"path": s(&main)}))["repo"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(server.sync_markers(), 0);
    assert_eq!(marker_text(&common), Some("enabled"));

    // A lost marker comes back.
    std::fs::remove_file(marker::path(&common)).unwrap();
    server.sync_markers();
    assert_eq!(marker_text(&common), Some("enabled"));

    // A registry that says paused wins over a stale `enabled` marker.
    drop(server);
    let mut reg = sb.registry();
    reg.set_management(&RepoId::new(id), Management::Paused)
        .unwrap();
    let server = Server::new(reg);
    server.sync_markers();
    assert_eq!(marker_text(&common), Some("paused"));
}

// ---- worktrees ---------------------------------------------------------------

/// Block until the next `events.worktreeChanged` of any kind arrives, and return it.
fn next_worktree_changed(rx: &std::sync::mpsc::Receiver<String>) -> Value {
    loop {
        let line = rx
            .recv_timeout(HANG_GUARD)
            .expect("an events.worktreeChanged should arrive");
        let event: Value = serde_json::from_str(&line).unwrap();
        if event["method"] == "events.worktreeChanged" {
            return event;
        }
    }
}

/// Block until the next `events.worktreeChanged` that reports new space numbers. The scan
/// publishes it when it is done, so this waits on the scan itself.
fn next_space_event(rx: &std::sync::mpsc::Receiver<String>) -> Value {
    loop {
        let event = next_worktree_changed(rx);
        if event["params"]["fields"] == json!(["space"]) {
            return event;
        }
    }
}

/// Call `worktrees.list` until every row of the repository has space numbers. Each time a
/// row is still unmeasured it waits for the scan's own announcement (see
/// [`next_space_event`]); it never polls a clock. Subscribe with [`subscribe`] to `worktrees`
/// before the first list, which is what starts the scan.
fn wait_for_space(server: &Server, repo_id: &str, rx: &std::sync::mpsc::Receiver<String>) -> Value {
    loop {
        let list = ok(server, "worktrees.list", json!({"repo_id": repo_id}));
        let measured = list["worktrees"].as_array().unwrap().iter().all(|w| {
            w["space"]["private_bytes"].as_u64().unwrap() > 0
                || w["space"]["shared_bytes"].as_u64().unwrap() > 0
        });
        if measured {
            return list;
        }
        next_space_event(rx);
    }
}

/// A space reporter of its own with the daemon's real scanner. The tests of one process
/// otherwise share one reporter, which runs one scan at a time for all of them, so under a
/// parallel run a test's scan queues behind every other test's (#557).
fn private_space_reporter() -> &'static crate::space_report::SpaceReporter {
    use tadpole_core::space::measure::MeasureOptions;
    Box::leak(Box::new(crate::space_report::SpaceReporter::new(
        crate::space_report::CACHE_TTL,
        MeasureOptions {
            max_files: crate::space_report::MAX_FILES,
            background_io: false,
        },
    )))
}

#[test]
fn candidates_and_list_plan_and_probe_seeds_once_per_repository_per_call() {
    use crate::space_report::{controlled::blocking, CACHE_TTL};
    let sb = Sandbox::new();
    let (ctl, reporter) = blocking(CACHE_TTL);
    let reporter: &'static _ = Box::leak(Box::new(reporter));
    let server = sb.server().with_space(reporter);
    for name in ["first", "second"] {
        let main = sb.repo(name);
        for branch in ["left", "right"] {
            sb.linked(&main, &format!("wts/{name}-{branch}"), branch);
        }
        ok(&server, "repos.enroll", json!({"path": s(&main)}));
    }
    let (_conn, rx) = subscribe(&server, json!(["worktrees"]));
    let groups = json!({"groups": ["current", "needs_review", "ready_to_remove"]});
    let cold = ok(&server, "cleanup.candidates", groups.clone());
    let rows = cold["candidates"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    assert!(rows
        .iter()
        .all(|v| v["worktree"]["space"]["private_bytes"] == 0));
    for _ in 0..2 {
        ctl.wait_started();
        ctl.release();
    }
    // Each scan includes the main checkout, even though it cannot be a candidate.
    let events: Vec<_> = (0..6).map(|_| next_space_event(&rx)).collect();
    assert_eq!(reporter.planning_counts(), (2, 2));
    let list = ok(&server, "worktrees.list", json!({}));
    let all = list["worktrees"].as_array().unwrap();
    assert_eq!(all.len(), 6);
    for w in all {
        assert_eq!(w["space"]["private_bytes"], 1);
        assert!(events.iter().any(|e| e["params"]["worktree_id"] == w["id"]));
    }
    assert_eq!(reporter.planning_counts(), (4, 4));
    let warm = ok(&server, "cleanup.candidates", groups);
    let candidates = warm["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), rows.len());
    for (before, after) in rows.iter().zip(candidates) {
        assert_eq!(before["worktree"]["id"], after["worktree"]["id"]);
        assert_eq!(after["worktree"]["space"]["private_bytes"], 1);
    }
    assert_eq!(reporter.planning_counts(), (6, 6));
    let inspected = ok(
        &server,
        "worktrees.inspect",
        json!({"worktree_id": all[0]["id"]}),
    );
    assert_eq!(inspected["worktree"]["space"], all[0]["space"]);
    assert_eq!(reporter.planning_counts(), (7, 7));
    let filtered = ok(
        &server,
        "cleanup.candidates",
        json!({"groups": ["needs_review"]}),
    );
    for row in filtered["candidates"].as_array().unwrap() {
        assert_eq!(row["worktree"]["cleanup"]["group"], "needs_review");
    }
    assert_eq!(reporter.planning_counts(), (9, 9));
    assert_eq!(reporter.scans(), 2);
}

#[test]
fn worktrees_list_never_waits_for_a_space_scan() {
    use crate::space_report::controlled::blocking;
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    sb.linked(&main, "wts/feature", "feature");
    // A scan that blocks until the test lets it go, and says 42 when it does.
    let (ctl, reporter) = blocking(crate::space_report::CACHE_TTL);
    ctl.answer.store(42, std::sync::atomic::Ordering::SeqCst);
    let reporter: &'static _ = Box::leak(Box::new(reporter));
    let server = sb.server().with_space(reporter);
    let id = ok(&server, "repos.enroll", json!({"path": s(&main)}))["repo"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (conn, rx) = server.connect();
    let sub = server.handle_line(
        &conn,
        &req(1, "events.subscribe", json!({"topics": ["worktrees"]})),
    );
    server.activate(&sub);

    // (2) First call, scan blocked: answers anyway, with the cheap fields and "not measured".
    let first = ok(&server, "worktrees.list", json!({"repo_id": id}));
    let rows = first["worktrees"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for w in rows {
        assert_eq!(w["space"]["private_bytes"], 0);
        assert_eq!(w["space"]["shared_bytes"], 0);
        assert_eq!(w["space"]["unmeasurable"]["files"], 0);
        assert!(w["branch"].is_string());
        assert_eq!(w["local_changes"]["state"], "clean");
    }
    ctl.wait_started();

    // (5) The scan is running and holds nothing the server needs: every other method, and
    // the list again, answer at once. A scan under the registry lock would hang these.
    let (tx, answered) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            ok(&server, "repos.list", json!({}));
            ok(&server, "diagnostics.status", json!({}));
            ok(&server, "settings.get", json!({}));
            // (3) A call while the scan runs gets the stale (still unmeasured) answer.
            let again = ok(&server, "worktrees.list", json!({"repo_id": id}));
            let wt = again["worktrees"][0]["id"].as_str().unwrap().to_owned();
            let one = ok(&server, "worktrees.inspect", json!({"worktree_id": wt}));
            assert_eq!(one["worktree"]["space"]["private_bytes"], 0);
            tx.send(()).unwrap();
        });
        answered
            .recv_timeout(HANG_GUARD)
            .expect("other calls must not wait for the space scan");
    });
    // (4) Those calls did not start a second scan.
    assert_eq!(reporter.scans(), 1);

    // (1) The scan finishes: the next call has numbers, and subscribers were told.
    ctl.release();
    // The scan announces each worktree it changed once its numbers are in the cache, so
    // wait for those announcements (one per worktree), then read the list.
    let mut events = vec![next_worktree_changed(&rx), next_worktree_changed(&rx)];
    let list = wait_for_space(&server, &id, &rx);
    for w in list["worktrees"].as_array().unwrap() {
        assert_eq!(w["space"]["private_bytes"], 42);
    }
    events.extend(
        std::iter::from_fn(|| rx.try_recv().ok())
            .map(|l| serde_json::from_str::<Value>(&l).unwrap())
            .filter(|v| v["method"] == "events.worktreeChanged"),
    );
    assert_eq!(events.len(), 2, "one per worktree: {events:?}");
    for e in &events {
        assert_eq!(e["params"]["change"], "updated");
        assert_eq!(e["params"]["fields"], json!(["space"]));
        assert_eq!(e["params"]["repo_id"], id);
    }
    assert_eq!(reporter.scans(), 1, "numbers are fresh: no new scan");
}

/// #203, what a person sees above the file cap: the scan says "too large" for every
/// worktree of the repository, and the list and inspect show the one documented "not
/// measured" value (all zero, see `space_report.rs`), never a partial or invented number.
/// The answer is kept for the cache time, so a screen that refreshes does not start a scan
/// each time. The scan is a stand-in that refuses as the real one does past `MAX_FILES`.
#[test]
fn above_the_file_cap_every_worktree_shows_not_measured_and_is_not_rescanned() {
    use crate::space_report::{SpaceReporter, CACHE_TTL};
    use tadpole_core::space::measure::{MeasureOptions, NotMeasured, SpaceState};
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    sb.linked(&main, "wts/feature", "feature");
    let reporter = SpaceReporter::with_hooks(
        CACHE_TTL,
        MeasureOptions::default(),
        Box::new(std::time::Instant::now),
        Box::new(|trees, opts| {
            trees
                .iter()
                .map(|t| {
                    let why = NotMeasured::TooLarge {
                        limit: opts.max_files,
                    };
                    (t.id.clone(), SpaceState::NotMeasured(why))
                })
                .collect()
        }),
    );
    let reporter: &'static _ = Box::leak(Box::new(reporter));
    let server = sb.server().with_space(reporter);
    let id = ok(&server, "repos.enroll", json!({"path": s(&main)}))["repo"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (conn, rx) = server.connect();
    let sub = server.handle_line(
        &conn,
        &req(1, "events.subscribe", json!({"topics": ["worktrees"]})),
    );
    server.activate(&sub);

    let not_measured = json!({
        "shared_bytes": 0, "private_bytes": 0, "estimated_reclaimable_bytes": 0,
        "unmeasurable": {"files": 0, "allocated_upper_bound_bytes": 0},
    });
    ok(&server, "worktrees.list", json!({"repo_id": id}));
    // The scan has finished when it has announced its (first) result.
    rx.recv_timeout(HANG_GUARD)
        .expect("the scan announces its result");
    for _ in 0..3 {
        let list = ok(&server, "worktrees.list", json!({"repo_id": id}));
        let rows = list["worktrees"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        for w in rows {
            assert_eq!(w["space"], not_measured, "{w}");
            let one = ok(
                &server,
                "worktrees.inspect",
                json!({"worktree_id": w["id"]}),
            );
            assert_eq!(one["worktree"]["space"], not_measured);
        }
    }
    assert_eq!(reporter.scans(), 1, "kept for the cache time: no rescan");
}

/// An idle probe that blocks until the test lets one call through, and counts and
/// overlaps what it saw.
struct SlowIdle {
    entered: std::sync::mpsc::Receiver<()>,
    release: std::sync::mpsc::Sender<()>,
    calls: Arc<std::sync::atomic::AtomicU64>,
    peak: Arc<std::sync::atomic::AtomicU64>,
}

fn slow_idle() -> (SlowIdle, RemovalEnv) {
    use std::sync::atomic::{AtomicU64, Ordering};
    let (entered_tx, entered) = std::sync::mpsc::channel();
    let (release, release_rx) = std::sync::mpsc::channel::<()>();
    let (entered_tx, release_rx) = (Mutex::new(entered_tx), Mutex::new(release_rx));
    let (calls, running, peak) = (
        Arc::new(AtomicU64::new(0)),
        Arc::new(AtomicU64::new(0)),
        Arc::new(AtomicU64::new(0)),
    );
    let (c, r, p) = (calls.clone(), running.clone(), peak.clone());
    let idle = move |_: &Path, _: std::time::Duration, _: tadpole_core::clone::idle::IdlePolicy| {
        c.fetch_add(1, Ordering::SeqCst);
        let now = r.fetch_add(1, Ordering::SeqCst) + 1;
        p.fetch_max(now, Ordering::SeqCst);
        entered_tx.lock().unwrap().send(()).unwrap();
        release_rx
            .lock()
            .unwrap()
            .recv_timeout(HANG_GUARD)
            .expect("the test should release the look");
        r.fetch_sub(1, Ordering::SeqCst);
        tadpole_core::clone::idle::Idle::Yes
    };
    let slow = SlowIdle {
        entered,
        release,
        calls,
        peak,
    };
    (
        slow,
        RemovalEnv {
            git_home: None,
            idle: Some(Arc::new(idle)),
        },
    )
}

#[test]
fn worktrees_list_and_repos_list_never_wait_for_a_slow_look() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/feature", "feature");
    let (slow, mut env) = slow_idle();
    env.git_home = Some(sb.root.join("home"));
    let server = sb
        .server()
        .with_removal_env(env)
        .with_look_wait(std::time::Duration::ZERO);
    // Enrolling asks for the repository's counts, which start the first looks.
    let id = ok(&server, "repos.enroll", json!({"path": s(&main)}))["repo"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (conn, rx) = server.connect();
    let sub = server.handle_line(
        &conn,
        &req(
            1,
            "events.subscribe",
            json!({"topics": ["worktrees", "repos"]}),
        ),
    );
    server.activate(&sub);
    slow.entered
        .recv_timeout(HANG_GUARD)
        .expect("a look should have started");

    // The look is blocked. Every call answers anyway, from what is known: the cheap fields
    // and "not looked at yet" for the state the look decides.
    let (tx, answered) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for _ in 0..3 {
                let list = ok(&server, "worktrees.list", json!({"repo_id": id}));
                let rows = list["worktrees"].as_array().unwrap();
                assert_eq!(rows.len(), 2);
                let linked = rows.iter().find(|w| w["path"] == s(&wt)).unwrap();
                assert_eq!(linked["branch"], "feature");
                assert_eq!(linked["cleanup"]["group"], "needs_review");
                assert_eq!(linked["cleanup"]["reasons"], json!(["unavailable"]));
                assert_eq!(linked["local_changes"]["state"], "unknown");
                ok(&server, "repos.list", json!({}));
            }
            tx.send(()).unwrap();
        });
        answered
            .recv_timeout(HANG_GUARD)
            .expect("calls must not wait for a look");
    });
    // One look at a time, and none started twice by the repeated calls.
    assert_eq!(slow.peak.load(std::sync::atomic::Ordering::SeqCst), 1);

    // Let the looks through (one per worktree that needs the probe); the rows fill in. Each
    // round lets one look end and waits for the worker to say it did, not for a clock.
    let linked = loop {
        // The count is read before the list, so a look that ends while the list is read still
        // counts as the one waited for (it cannot be missed and waited for forever).
        let finished = server.looks_finished();
        let list = ok(&server, "worktrees.list", json!({"repo_id": id}));
        let rows = list["worktrees"].as_array().unwrap();
        let linked = rows.iter().find(|w| w["path"] == s(&wt)).unwrap().clone();
        // Every worktree looked at, so no look is still to come.
        if rows.iter().all(|w| w["local_changes"]["state"] == "clean") {
            break linked;
        }
        let _ = slow.release.send(());
        server.wait_for_looks_finished(finished + 1);
    };
    assert_eq!(linked["merge"]["state"], "included");
    assert_eq!(slow.peak.load(std::sync::atomic::Ordering::SeqCst), 1);
    // Subscribers were told: a worktree event for the fields the look decides, and the
    // repository row (whose counts come from the same looks).
    // A look is counted finished just before it announces its change, so wait for the
    // announcements themselves rather than read what has arrived so far.
    let is_wt_event = |e: &Value| {
        e["method"] == "events.worktreeChanged"
            && e["params"]["worktree_id"] == linked["id"]
            && e["params"]["fields"]
                .as_array()
                .unwrap()
                .contains(&json!("cleanup"))
    };
    let events = waits::collect_until(&rx, "the look's announcements", |seen| {
        seen.iter().any(is_wt_event) && seen.iter().any(|e| e["method"] == "events.repoChanged")
    });
    let wt_event = events
        .iter()
        .find(|e| is_wt_event(e))
        .unwrap_or_else(|| panic!("no worktreeChanged: {events:?}"));
    assert_eq!(wt_event["params"]["change"], "updated");
    assert_eq!(
        wt_event["params"]["fields"],
        json!(["local_changes", "merge", "cleanup"])
    );
    assert!(events.iter().any(|e| e["method"] == "events.repoChanged"));
    // A look made lately is shown again: no new look for the next call.
    let calls = slow.calls.load(std::sync::atomic::Ordering::SeqCst);
    ok(&server, "worktrees.list", json!({"repo_id": id}));
    assert_eq!(slow.calls.load(std::sync::atomic::Ordering::SeqCst), calls);
}

/// Issue #940: an old recorded time is history, not an idle check. While the first look is
/// blocked (no idle probe has answered), the row shows `unknown` with the day count kept as
/// "last used N days ago", and no idle wording or cleanup reason.
#[test]
fn an_old_record_with_a_blocked_first_probe_is_unknown_not_idle() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/feature", "feature");
    let (slow, mut env) = slow_idle();
    env.git_home = Some(sb.root.join("home"));
    let server = sb
        .server()
        .with_removal_env(env)
        .with_look_wait(std::time::Duration::ZERO);
    let id = ok(&server, "repos.enroll", json!({"path": s(&main)}))["repo"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    slow.entered
        .recv_timeout(HANG_GUARD)
        .expect("a look should have started");
    let linked_id = {
        let list = ok(&server, "worktrees.list", json!({"repo_id": id}));
        list["worktrees"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["path"] == s(&wt))
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let now = repos::now_secs();
    server
        .registry()
        .set_last_activity(
            &crate::registry::WorktreeId::new(&linked_id),
            Some(now - 46 * 86_400),
        )
        .unwrap();

    for method in ["worktrees.list", "cleanup.candidates"] {
        let reply = ok(&server, method, json!({"repo_id": id}));
        let rows = reply
            .get("worktrees")
            .or_else(|| reply.get("candidates"))
            .unwrap_or_else(|| panic!("{method}: {reply}"));
        let row = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r.get("worktree").unwrap_or(r))
            .find(|w| w["path"] == s(&wt))
            .unwrap();
        assert_eq!(row["activity"]["state"], "unknown", "{method}: {row}");
        // The time stays as history, never as an idle claim.
        assert_eq!(row["activity"]["inactive_days"], 46, "{method}");
        assert_eq!(
            row["activity"]["last_observed"],
            repos::rfc3339(now - 46 * 86_400)
        );
        assert_eq!(row["cleanup"]["group"], "needs_review", "{method}");
        let reasons = row["cleanup"]["reasons"].as_array().unwrap();
        assert!(
            !reasons.contains(&json!("idle_beyond_threshold")),
            "{method}: {reasons:?}"
        );
    }
    // Let the blocked look through so the worker ends cleanly.
    let _ = slow.release.send(());
}

/// Issue #940: a look whose idle probe could not answer is no evidence either. The old record
/// gives `unknown` with no idle cleanup reason, on the list, on inspect and on the cleanup list.
#[test]
fn an_old_record_with_an_unanswered_idle_check_is_unknown_not_idle() {
    use tadpole_core::clone::idle::{Idle, UnknownReason};
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/feature", "feature");
    let server = sb.server_with_idle(Arc::new(|_, _, _| Idle::Unknown(UnknownReason::Permission)));
    let (repo, ids) = enroll(&server, &main);
    let linked_id = ids[&wt].clone();
    server
        .registry()
        .set_last_activity(
            &crate::registry::WorktreeId::new(&linked_id),
            Some(repos::now_secs() - 46 * 86_400),
        )
        .unwrap();

    let inspected = ok(
        &server,
        "worktrees.inspect",
        json!({"worktree_id": linked_id}),
    )["worktree"]
        .clone();
    let listed = ok(&server, "worktrees.list", json!({"repo_id": repo}))["worktrees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == linked_id.as_str())
        .unwrap()
        .clone();
    let candidate =
        ok(&server, "cleanup.candidates", json!({"repo_id": repo}))["candidates"][0].clone();
    assert_eq!(candidate["selectable"], false);
    for row in [&inspected, &listed, &candidate["worktree"]] {
        assert_eq!(row["activity"]["state"], "unknown", "{row}");
        assert_eq!(row["cleanup"]["group"], "needs_review", "{row}");
        let reasons = row["cleanup"]["reasons"].as_array().unwrap();
        assert!(reasons.contains(&json!("activity_unknown")), "{reasons:?}");
        assert!(
            !reasons.contains(&json!("idle_beyond_threshold")),
            "{reasons:?}"
        );
    }
}

/// Issue #940: with a real idle answer behind it, the same old record is `idle`.
#[test]
fn an_old_record_with_an_idle_answer_is_idle() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/feature", "feature");
    let (server, _repo, ids) = sb.enrolled_server(&main);
    let now = repos::now_secs();
    let linked_id = ids[&wt].clone();
    server
        .registry()
        .set_last_activity(
            &crate::registry::WorktreeId::new(&linked_id),
            Some(now - 46 * 86_400),
        )
        .unwrap();
    let list = ok(&server, "worktrees.list", json!({}));
    let row = list["worktrees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == linked_id.as_str())
        .unwrap();
    assert_eq!(row["activity"]["state"], "idle", "{row}");
    assert_eq!(row["activity"]["inactive_days"], 46);
    assert!(row["cleanup"]["reasons"]
        .as_array()
        .unwrap()
        .contains(&json!("idle_beyond_threshold")));
}

#[test]
fn cleanup_candidates_never_waits_for_a_slow_look() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/feature", "feature");
    let (slow, mut env) = slow_idle();
    env.git_home = Some(sb.root.join("home"));
    let server = sb
        .server()
        .with_removal_env(env)
        .with_look_wait(std::time::Duration::ZERO);
    let id = ok(&server, "repos.enroll", json!({"path": s(&main)}))["repo"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    slow.entered
        .recv_timeout(HANG_GUARD)
        .expect("a look should have started");

    // The look is blocked; the cleanup list still answers at once, with the row shown as
    // not looked at (needs review, not selectable), as `worktrees.list` shows it.
    // Asked on its own thread and given a ceiling, not a stopwatch: a call that waited for the
    // blocked look would not return before the ceiling (the look gives up after 10 s).
    let (tx, answered) = std::sync::mpsc::channel();
    let c = std::thread::scope(|scope| {
        scope.spawn(|| {
            tx.send(ok(&server, "cleanup.candidates", json!({"repo_id": id})))
                .unwrap();
        });
        answered
            .recv_timeout(HANG_GUARD)
            .expect("cleanup.candidates must not wait for a look")
    });
    let rows = c["candidates"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{c}");
    assert_eq!(rows[0]["worktree"]["path"], s(&wt));
    assert_eq!(rows[0]["selectable"], false);
    assert_eq!(rows[0]["worktree"]["cleanup"]["group"], "needs_review");
    assert_eq!(
        rows[0]["worktree"]["cleanup"]["reasons"],
        json!(["unavailable"])
    );

    // Let the look through: the same call then shows what it found.
    loop {
        let finished = server.looks_finished(); // before the call: see the first test
        let c = ok(&server, "cleanup.candidates", json!({"repo_id": id}));
        if c["candidates"][0]["worktree"]["cleanup"]["reasons"] != json!(["unavailable"]) {
            break;
        }
        let _ = slow.release.send(());
        server.wait_for_looks_finished(finished + 1);
    }
}

#[test]
fn a_look_that_fails_drops_the_old_look_and_says_so() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/feature", "feature");
    // A blocking idle probe, so the look that follows the failure stays pending and the
    // list has to say what it knows.
    let (slow, mut env) = slow_idle();
    env.git_home = Some(sb.root.join("home"));
    let server = sb
        .server()
        .with_removal_env(env)
        .with_look_wait(std::time::Duration::ZERO)
        // This test is about the retry itself, so it asks for one at once.
        .with_failed_look_retry(std::time::Duration::ZERO);
    let id = ok(&server, "repos.enroll", json!({"path": s(&main)}))["repo"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let row = |server: &Server| {
        ok(server, "worktrees.list", json!({"repo_id": id}))["worktrees"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["path"] == s(&wt))
            .unwrap()
            .clone()
    };
    // Let the first looks through, and settle: every worktree looked at means no worker look
    // is still to come, so the next one is the failure's.
    let before = loop {
        let finished = server.looks_finished(); // before the calls: see the first test
        let r = row(&server);
        let all = ok(&server, "worktrees.list", json!({"repo_id": id}));
        if all["worktrees"]
            .as_array()
            .unwrap()
            .iter()
            .all(|w| w["local_changes"]["state"] == "clean")
        {
            break r;
        }
        let _ = slow.release.send(());
        server.wait_for_looks_finished(finished + 1);
    };
    let (conn, rx) = server.connect();
    let sub = server.handle_line(
        &conn,
        &req(
            1,
            "events.subscribe",
            json!({"topics": ["worktrees", "repos"]}),
        ),
    );
    server.activate(&sub);

    // The refresh of this worktree's look fails (what the worker gets when Git cannot
    // answer). The old "clean" look must not stay on show.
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
        removal::LookJob {
            repo,
            w,
            settings,
            order: crate::space_report::read_order(),
        }
    };
    server.look_worker(&job.repo.id).finish(&job, None);
    let after = row(&server);
    assert_eq!(after["local_changes"]["state"], "unknown", "{after}");
    assert_eq!(after["cleanup"]["group"], "needs_review");
    assert_eq!(after["cleanup"]["reasons"], json!(["unavailable"]));
    // The change was announced (worktree row and the repository's counts).
    let events: Vec<Value> = std::iter::from_fn(|| rx.try_recv().ok())
        .map(|l| serde_json::from_str::<Value>(&l).unwrap())
        .collect();
    assert!(
        events
            .iter()
            .any(|e| e["method"] == "events.worktreeChanged"
                && e["params"]["worktree_id"] == before["id"]
                && e["params"]["fields"] == json!(["local_changes", "merge", "cleanup"])),
        "{events:?}"
    );
    assert!(events.iter().any(|e| e["method"] == "events.repoChanged"));
    // Recovery: the look queued by that list now succeeds, and the row is back.
    loop {
        let finished = server.looks_finished(); // before the call: see the first test
        let r = row(&server);
        if r["local_changes"]["state"] == "clean" {
            break;
        }
        let _ = slow.release.send(());
        server.wait_for_looks_finished(finished + 1);
    }
}

/// What a test holds of [`idle_blocking_only_for_slow`].
struct SlowRepo {
    /// Let one blocked probe through.
    release: std::sync::mpsc::Sender<()>,
    /// A probe has blocked (one message per blocked probe).
    entered: std::sync::mpsc::Receiver<()>,
    /// The probe blocks only while this is set, so a test can enroll before it blocks.
    armed: Arc<std::sync::atomic::AtomicBool>,
}

/// An idle probe that, once `armed`, blocks (until released) for worktrees whose path has a
/// component starting with `slow`, and answers at once for all others.
fn idle_blocking_only_for_slow() -> (SlowRepo, RemovalEnv) {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (release, release_rx) = std::sync::mpsc::channel::<()>();
    let (entered_tx, entered) = std::sync::mpsc::channel::<()>();
    let (release_rx, entered_tx) = (Mutex::new(release_rx), Mutex::new(entered_tx));
    let armed = Arc::new(AtomicBool::new(false));
    let on = armed.clone();
    let idle = move |p: &Path, _: std::time::Duration, _: tadpole_core::clone::idle::IdlePolicy| {
        let slow = p.components().any(|c| {
            c.as_os_str()
                .to_str()
                .is_some_and(|c| c.starts_with("slow"))
        });
        if slow && on.load(Ordering::SeqCst) {
            let _ = entered_tx.lock().unwrap().send(());
            let _ = release_rx.lock().unwrap().recv_timeout(HANG_GUARD);
        }
        tadpole_core::clone::idle::Idle::Yes
    };
    (
        SlowRepo {
            release,
            entered,
            armed,
        },
        RemovalEnv {
            git_home: None,
            idle: Some(Arc::new(idle)),
        },
    )
}

/// One connection, like the app's: a slow list is asked first, a cheap call second. The
/// cheap one is answered while the slow one is still running (its reply carries its id).
#[test]
fn a_slow_list_does_not_hold_up_a_cheap_call_on_the_same_connection() {
    use std::io::{BufRead, BufReader, Write};
    use std::sync::atomic::Ordering;
    let sb = Sandbox::new();
    let (slow_repo, mut env) = idle_blocking_only_for_slow();
    env.git_home = Some(sb.root.join("home"));
    // A call that waits for a look waits until it ends, however long that takes: the wait is
    // a hang guard here, so a slow machine cannot make the list give up early.
    let server = Arc::new(sb.server().with_removal_env(env).with_look_wait(HANG_GUARD));
    let slow = sb.repo("slow");
    let id = ok(&server, "repos.enroll", json!({"path": s(&slow)}))["repo"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // A worktree the daemon has not looked at yet, and a probe that now blocks on it: the
    // list has to wait for that look, and the look waits for this test.
    sb.linked(&slow, "wts/slow-x", "sx");
    let hint = [crate::reconcile::Hint::Repo(RepoId::new(id))];
    crate::reconcile::Reconciler::new(sb.scrubbed_git())
        .pass(&server.registry, Some(&hint))
        .unwrap();
    slow_repo.armed.store(true, Ordering::SeqCst);

    let socket = sb.root.join("run/c.sock");
    let listener = bind(&socket).unwrap();
    let serving = Arc::clone(&server);
    std::thread::spawn(move || serving.serve(listener));
    let mut stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
    stream.set_read_timeout(Some(HANG_GUARD)).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());

    for (id, method) in [
        (1, "worktrees.list"),
        (2, "settings.get"),
        (3, "diagnostics.status"),
    ] {
        writeln!(stream, "{}", req(id, method, json!({}))).unwrap();
    }
    // The list is stuck in a look that only this test can end, so the two replies that
    // follow are answered while it is (nothing else could end the wait).
    slow_repo
        .entered
        .recv_timeout(HANG_GUARD)
        .expect("the list should reach a blocked look");
    let mut order = Vec::new();
    let mut line = String::new();
    for _ in 0..2 {
        line.clear();
        reader
            .read_line(&mut line)
            .expect("a reply while the list is blocked");
        let v: Value = serde_json::from_str(&line).unwrap();
        order.push(v["id"].as_i64().unwrap());
    }
    order.sort_unstable();
    assert_eq!(
        order,
        vec![2, 3],
        "settings.get and diagnostics.status came first"
    );
    for _ in 0..40 {
        let _ = slow_repo.release.send(());
    }
    line.clear();
    reader.read_line(&mut line).expect("the list reply");
    let v: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["id"], 1);
}

#[test]
fn a_blocked_look_in_one_repository_does_not_hold_up_another() {
    use std::sync::atomic::Ordering;
    let sb = Sandbox::new();
    let (slow_repo, mut env) = idle_blocking_only_for_slow();
    env.git_home = Some(sb.root.join("home"));
    // No call waits for a look here: the question is whether the quick repository's looks
    // get made while the slow one's is blocked, and the test waits for them by signal.
    let server = sb
        .server()
        .with_removal_env(env)
        .with_look_wait(std::time::Duration::ZERO);
    slow_repo.armed.store(true, Ordering::SeqCst);
    let slow = sb.repo("slow");
    sb.linked(&slow, "wts/slow-x", "sx");
    let quick = sb.repo("quick");
    let quick_wt = sb.linked(&quick, "wts/quick-x", "qx");
    // The slow repository's looks start first and block.
    ok(&server, "repos.enroll", json!({"path": s(&slow)}));
    slow_repo
        .entered
        .recv_timeout(HANG_GUARD)
        .expect("the slow repository's look should block");
    let quick_id = ok(&server, "repos.enroll", json!({"path": s(&quick)}))["repo"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // The other repository's rows are complete although the slow one's look is still
    // blocked: no queueing behind an unrelated job. Each round waits for one more look to
    // finish; the blocked one cannot, so the ones that do are the quick repository's.
    let row = loop {
        // Read before the list: the quick repository's last look can end while the list is
        // read, and then no look is left to end (the blocked one never does).
        let finished = server.looks_finished();
        let list = ok(&server, "worktrees.list", json!({"repo_id": quick_id}));
        let row = list["worktrees"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["path"] == s(&quick_wt))
            .unwrap()
            .clone();
        if row["local_changes"]["state"] == "clean" {
            break row;
        }
        server.wait_for_looks_finished(finished + 1);
    };
    assert_eq!(row["local_changes"]["state"], "clean", "{row}");
    for _ in 0..10 {
        let _ = slow_repo.release.send(());
    }
}

#[test]
fn an_old_look_is_shown_while_a_new_one_is_made() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/feature", "feature");
    // First with the fixed probe: the first list is complete (the tests' long first wait).
    let server = sb.server();
    ok(&server, "repos.enroll", json!({"path": s(&main)}));
    let list = ok(&server, "worktrees.list", json!({}));
    let linked = list["worktrees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["path"] == s(&wt))
        .unwrap()
        .clone();
    assert_eq!(linked["local_changes"]["state"], "clean");
    // The worktree's recorded activity changes, so the look no longer counts as current.
    // The list shows the old look at once and refreshes it behind the scenes; the real
    // probe is not blocked here, so only "answers with the old look" is asserted.
    let id = linked["id"].as_str().unwrap().to_owned();
    server
        .registry()
        .set_last_activity(
            &crate::registry::WorktreeId::new(&id),
            Some(repos::now_secs()),
        )
        .unwrap();
    let again = ok(&server, "worktrees.list", json!({}));
    let row = again["worktrees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == id.as_str())
        .unwrap()
        .clone();
    assert_eq!(row["local_changes"]["state"], "clean");
    assert_eq!(row["merge"]["state"], "included");
}

#[test]
fn worktrees_list_and_inspect_show_git_facts_and_never_prune_a_missing_path() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/feature", "feature");
    sb.git(
        &main,
        &["worktree", "lock", "--reason", "on a usb stick", s(&wt)],
    );
    let server = sb.server().with_space(private_space_reporter());
    let id = ok(&server, "repos.enroll", json!({"path": s(&main)}))["repo"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // The first list never waits for the space scan: it answers "not measured yet" and the
    // numbers arrive from the background scan. The wait is for the scan's own
    // announcement, not a clock (#557).
    let (_conn, rx) = subscribe(&server, json!(["worktrees"]));
    wait_for_space(&server, &id, &rx);
    let all = ok(&server, "worktrees.list", json!({}));
    let one = ok(&server, "worktrees.list", json!({"repo_id": id}));
    assert_eq!(without_check_time(all), without_check_time(one.clone()));
    let rows = one["worktrees"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let main_row = rows.iter().find(|w| w["kind"] == "main").unwrap();
    let linked = rows.iter().find(|w| w["kind"] == "linked").unwrap();
    assert_eq!(main_row["path"], s(&main));
    assert_eq!(main_row["branch"], "main");
    assert_eq!(main_row["protections"], json!(["main"]));
    assert_eq!(linked["path"], s(&wt));
    assert_eq!(linked["branch"], "feature");
    assert_eq!(linked["detached"], false);
    assert_eq!(linked["presence"], "present");
    assert_eq!(linked["protections"], json!(["locked"]));
    assert_eq!(linked["head"], main_row["head"]);
    assert_eq!(linked["repo_id"], id);
    // The state fields come from the classification engines (usability pass 1, M4): a
    // clean checkout at main's commit is clean and included; nobody has observed activity,
    // so that stays unknown; a locked worktree is protected, hence current.
    assert_eq!(linked["local_changes"]["state"], "clean");
    assert_eq!(linked["merge"]["state"], "included");
    assert_eq!(linked["activity"]["state"], "unknown");
    assert_eq!(linked["cleanup"]["group"], "current");
    assert!(linked["cleanup"]["reasons"]
        .as_array()
        .unwrap()
        .contains(&json!("protected")));
    // Space is measured from the volume (item 4.1): the linked worktree is a plain
    // checkout, so its files are its own bytes. Never the old "0 means not measured".
    assert!(linked["space"]["private_bytes"].as_u64().unwrap() > 0);
    assert_eq!(linked["space"]["unmeasurable"]["files"], 0);

    let detail = ok(
        &server,
        "worktrees.inspect",
        json!({"worktree_id": linked["id"]}),
    );
    // Inspect is the list row plus the merge answer, which asks Git (item 4.3).
    let mut inspected = detail["worktree"].clone();
    assert_eq!(inspected["merge"]["state"], "included");
    inspected["merge"] = linked["merge"].clone();
    assert_eq!(inspected, *linked);
    assert_eq!(detail["details"]["admin_id"], "feature");
    assert_eq!(detail["details"]["locked"], true);
    assert_eq!(detail["details"]["lock_reason"], "on a usb stick");
    assert_eq!(detail["details"]["commits_at_risk"], Value::Null);
    let main_detail = ok(
        &server,
        "worktrees.inspect",
        json!({"worktree_id": main_row["id"]}),
    );
    assert_eq!(main_detail["details"]["locked"], false);
    assert_eq!(main_detail["details"]["lock_reason"], Value::Null);

    // The linked checkout's directory disappears (a cleanup tool, an unmounted stick).
    // Resume reconciles: the row stays and is flagged missing. Nothing is pruned.
    std::fs::remove_dir_all(&wt).unwrap();
    ok(&server, "repos.resume", json!({"repo_id": id}));
    let rows = ok(&server, "worktrees.list", json!({}))["worktrees"].clone();
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 2, "never pruned because a path is missing");
    let linked = rows.iter().find(|w| w["kind"] == "linked").unwrap();
    assert_eq!(linked["presence"], "missing");
    assert!(
        common_dir_has_admin(&main, "feature"),
        "Git's record is untouched"
    );
}

fn common_dir_has_admin(main: &Path, admin: &str) -> bool {
    main.join(".git/worktrees").join(admin).is_dir()
}

#[test]
fn recorded_activity_becomes_idle_after_the_threshold() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/feature", "feature");
    let server = sb.server();
    let id = ok(&server, "repos.enroll", json!({"path": s(&main)}))["repo"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let rows = ok(&server, "worktrees.list", json!({}))["worktrees"].clone();
    let linked_id = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["path"] == s(&wt))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let now = repos::now_secs();
    server
        .registry()
        .set_last_activity(
            &crate::registry::WorktreeId::new(&linked_id),
            Some(now - 46 * 86_400),
        )
        .unwrap();
    let w = ok(
        &server,
        "worktrees.inspect",
        json!({"worktree_id": linked_id}),
    )["worktree"]
        .clone();
    assert_eq!(
        w["activity"]["state"], "idle",
        "46 days is past the 14 day default"
    );
    assert_eq!(w["activity"]["inactive_days"], 46);
    assert_eq!(
        w["activity"]["last_observed"],
        repos::rfc3339(now - 46 * 86_400)
    );

    // A per-repository override of 60 days makes the same activity current.
    server
        .registry()
        .set_repo_setting(&RepoId::new(id), "inactivity_days", &json!(60))
        .unwrap();
    let w = ok(
        &server,
        "worktrees.inspect",
        json!({"worktree_id": linked_id}),
    )["worktree"]
        .clone();
    assert_eq!(w["activity"]["state"], "active");
}

// ---- moved repository and registry rebuild -----------------------------------

#[test]
fn a_moved_repository_is_flagged_not_duplicated_over_rpc() {
    let sb = Sandbox::new();
    let main = sb.repo("old place/proj");
    sb.linked(&main, "wts/feature", "feature");
    let server = sb.server();
    let id = ok(&server, "repos.enroll", json!({"path": s(&main)}))["repo"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let new_main = sb.root.join("new place/proj");
    std::fs::create_dir_all(new_main.parent().unwrap()).unwrap();
    std::fs::rename(&main, &new_main).unwrap();

    let r = ok(&server, "repos.enroll", json!({"path": s(&new_main)}));
    assert_eq!(r["already_enrolled"], true);
    assert_eq!(r["repo"]["id"], id);
    assert_eq!(r["repo"]["availability"], "moved");
    let list = ok(&server, "repos.list", json!({}));
    assert_eq!(
        list["repos"].as_array().unwrap().len(),
        1,
        "never a second enrollment"
    );
    assert_eq!(list["repos"][0]["availability"], "moved");

    // Resume of a moved repository is not an error; nothing is reconciled or changed.
    let r = ok(&server, "repos.resume", json!({"repo_id": id}));
    assert_eq!(r["reconcile_started"], false);
    assert_eq!(r["repo"]["management"], "enabled");
    let status = ok(&server, "diagnostics.status", json!({}));
    let kinds: Vec<&str> = status["attention"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"repo_moved"), "{kinds:?}");
    // Nothing was written at the vanished location.
    assert!(!main.exists());
}

#[test]
fn a_rebuilt_registry_gets_the_same_ids_back() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/feature", "feature");
    let server = sb.server();
    let before_repo = ok(&server, "repos.enroll", json!({"path": s(&main)}))["repo"].clone();
    let before_wts = ok(&server, "worktrees.list", json!({}))["worktrees"].clone();
    drop(server);

    // The registry file is lost. Ids derive from Git's own paths, so enrolling again
    // rebuilds the same entries without any stored state.
    std::fs::remove_file(sb.root.join("db/registry.db")).unwrap();
    for ext in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(sb.root.join(format!("db/registry.db{ext}")));
    }
    let server = sb.server();
    assert_eq!(ok(&server, "repos.list", json!({}))["repos"], json!([]));
    let r = ok(&server, "repos.enroll", json!({"path": s(&wt)}));
    assert_eq!(r["repo"]["id"], before_repo["id"]);
    assert_eq!(r["already_enrolled"], false);
    // Space numbers arrive from a background scan, so they are not part of "the same
    // ids": blank them on both sides.
    let without_space = |mut rows: Value| {
        for row in rows.as_array_mut().unwrap() {
            row["space"] = Value::Null;
        }
        without_check_time(rows)
    };
    assert_eq!(
        without_space(ok(&server, "worktrees.list", json!({}))["worktrees"].clone()),
        without_space(before_wts)
    );
}

// ---- diagnostics ------------------------------------------------------------

#[test]
fn diagnostics_status_reports_counts_registry_and_socket() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    sb.linked(&main, "wts/feature", "feature");
    // Enroll reads the worktrees at once. A real enrollment is dated now, after the
    // worktree was made, so it is not a miss; the unit-test clock says day zero, so date
    // this one far ahead to be the same.
    let server = sb.server().with_enroller(
        sb.enroller_with(|_| Support::Supported)
            .with_clock(Box::new(|| 4_000_000_000)),
    );
    let empty = ok(&server, "diagnostics.status", json!({}));
    assert_eq!(empty["counts"]["repos"], 0);
    assert_eq!(empty["volumes"], json!([]));

    ok(&server, "repos.enroll", json!({"path": s(&main)}));
    let st = ok(&server, "diagnostics.status", json!({}));
    assert_eq!(st["api_version"], API_VERSION);
    assert_eq!(st["socket_path"], s(&sb.root.join("run/t.sock")));
    assert_eq!(st["registry"]["state"], "ok");
    // The registry schema is at v2 (per-repository enrollment date); the wire only says integer.
    assert_eq!(st["registry"]["schema_version"], 2);
    assert_eq!(st["daemon"]["pid"], std::process::id());
    assert_eq!(st["daemon"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(st["counts"]["repos"], 1);
    assert_eq!(st["counts"]["worktrees"], 2);
    let sum: u64 = ["managed", "pending", "missed", "unmanaged", "unknown"]
        .iter()
        .map(|k| st["counts"][k].as_u64().unwrap())
        .sum();
    assert_eq!(sum, 2, "every worktree has exactly one coverage state");
    assert_eq!(st["attention"], json!([]));
    assert_eq!(st["launchers"], json!([]));
    assert_eq!(st["delegations"], json!([]));
    assert_eq!(st["volumes"].as_array().unwrap().len(), 1);
    assert_eq!(
        err_kind(&server, "diagnostics.status", json!({"x": 1})),
        "invalid_params"
    );
}

#[test]
fn a_missed_worktree_and_an_offline_volume_raise_attention_items() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/feature", "feature");
    let server = sb.server();
    ok(&server, "repos.enroll", json!({"path": s(&main)}));
    let rows = ok(&server, "worktrees.list", json!({}))["worktrees"].clone();
    let wid = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["path"] == s(&wt))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    server
        .registry()
        .set_coverage(
            &crate::registry::WorktreeId::new(&wid),
            tadpole_core::types::Coverage::Missed,
        )
        .unwrap();
    let st = ok(&server, "diagnostics.status", json!({}));
    assert_eq!(st["counts"]["missed"], 1);
    assert_eq!(st["attention"][0]["kind"], "missed_coverage");
    assert_eq!(st["attention"][0]["worktree_id"], wid);
    let w = ok(&server, "worktrees.inspect", json!({"worktree_id": wid}))["worktree"].clone();
    assert_eq!(w["coverage"], json!({"state": "missed", "reason": null}));
}

#[path = "live_tests.rs"]
mod live_tests;

#[cfg(target_os = "macos")]
#[test]
fn historical_devices_on_one_volume_collapse_before_the_first_rpc() {
    use std::os::unix::fs::MetadataExt;
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    for (name, dev) in [("first", 0x100000d), ("second", 0x1000010)] {
        let mut repo = sb.enroll(&mut reg, &sb.repo(name));
        repo.volume = VolumeId(dev);
        repo.volume_uuid = None;
        reg.upsert_repo(&repo).unwrap();
    }
    reg.set_app_setting(
        "low_space",
        &json!({"mode":"warn", "volume_minimums":[
            {"volume_id":"vol_100000d","minimum_free_bytes":100},
            {"volume_id":"vol_1000010","minimum_free_bytes":100}
        ]}),
    )
    .unwrap();
    drop(reg);
    let config = crate::Config {
        socket: sb.root.join("run/t.sock"),
        database: sb.root.join("db/registry.db"),
        live: LiveConfig::default(),
    };
    let (_listener, reg) = crate::prepare(&config).unwrap();
    let server = Server::new(reg).with_free_space(Arc::new(|_| Some(50)));
    let list = ok(&server, "repos.list", json!({}));
    assert_eq!(list["volumes"].as_array().unwrap().len(), 1);
    let id = list["volumes"][0]["id"].as_str().unwrap();
    assert_eq!(id.len(), 36);
    assert!(id[4..].chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(list["repos"].as_array().unwrap().len(), 2);
    assert!(list["repos"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["volume_id"] == id));
    let filtered = ok(&server, "repos.list", json!({"volume_id": id}));
    assert_eq!(filtered["repos"].as_array().unwrap().len(), 2);
    let status = ok(&server, "diagnostics.status", json!({}));
    assert_eq!(status["volumes"].as_array().unwrap().len(), 1);
    assert_eq!(status["volumes"][0]["id"], id);
    assert_eq!(status["registry"]["schema_version"], 2);
    assert!(status["attention"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["kind"] == "low_space" && a["volume_id"] == id));
    let mut reopened = sb.registry();
    reopened.refresh_volumes(crate::volume::probe).unwrap();
    assert_eq!(
        reopened.app_setting("low_space").unwrap().unwrap()["volume_minimums"],
        json!([{"volume_id":id,"minimum_free_bytes":100}])
    );
    for repo in reopened.repos().unwrap() {
        assert_eq!(repo.volume_key(), id);
        assert_eq!(
            repo.volume.0,
            std::fs::metadata(repo.common_dir).unwrap().dev()
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn different_volumes_stay_separate_and_reused_device_cannot_lend_free_bytes() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let mut first = sb.enroll(&mut reg, &sb.repo("one"));
    let mut second = sb.enroll(&mut reg, &sb.repo("two"));
    let (dev, uuid) = crate::volume::probe(&first.common_dir).unwrap();
    assert_eq!(
        first.volume_uuid,
        Some(uuid),
        "already stable at enrollment"
    );
    for repo in [&mut first, &mut second] {
        repo.volume_uuid = None;
        repo.volume = VolumeId(42);
        reg.upsert_repo(repo).unwrap();
    }
    let setting = json!({"mode":"warn","volume_minimums":[
        {"volume_id":"vol_2a","minimum_free_bytes":100}
    ]});
    reg.set_app_setting("low_space", &setting).unwrap();
    // At migration the paths belong to distinct volumes with the same
    // historical device number. Then the second mount is replaced by the first.
    reg.refresh_volumes(|path| {
        Some(if path == first.common_dir {
            (dev, uuid)
        } else {
            (VolumeId(7), uuid ^ 1)
        })
    })
    .unwrap();
    reg.refresh_volumes(crate::volume::probe).unwrap();
    assert_eq!(reg.app_setting("low_space").unwrap(), Some(setting));
    let server = Server::new(reg).with_free_space(Arc::new(move |path| {
        assert_eq!(path, first.common_dir, "never sample a replacement disk");
        Some(25)
    }));
    let list = ok(&server, "repos.list", json!({}));
    assert_eq!(list["volumes"].as_array().unwrap().len(), 2);
    for (expected, online) in [(uuid, true), (uuid ^ 1, false)] {
        let id = format!("vol_{expected:032x}");
        let filtered = ok(&server, "repos.list", json!({"volume_id":id}));
        assert_eq!(filtered["repos"].as_array().unwrap().len(), 1);
        let v = &filtered["volumes"][0];
        assert_eq!(v["id"], id);
        assert_eq!(v["online"], online);
        assert_eq!(
            v["free_bytes"],
            if online { json!(25) } else { Value::Null }
        );
    }
}

#[test]
fn unresolved_volumes_retain_their_last_identity_and_minimum() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let mut repo = sb.enroll(&mut reg, &sb.repo("unknown"));
    let mut legacy = sb.enroll(&mut reg, &sb.repo("offline"));
    legacy.volume_uuid = None;
    legacy.volume = VolumeId(42);
    reg.upsert_repo(&legacy).unwrap();
    let setting = json!({"mode":"warn","volume_minimums":[
        {"volume_id":"vol_2a","minimum_free_bytes":100}
    ]});
    reg.set_app_setting("low_space", &setting).unwrap();
    reg.refresh_volumes(|_| None).unwrap();
    assert_eq!(reg.repo(&legacy.id).unwrap().unwrap(), legacy);
    assert_eq!(reg.repo(&repo.id).unwrap().unwrap(), repo);
    assert_eq!(reg.app_setting("low_space").unwrap(), Some(setting));
    // A remount updates the live device without changing the stored UUID.
    repo.volume_uuid = Some(10);
    reg.upsert_repo(&repo).unwrap();
    reg.refresh_volumes(|p| (p == repo.common_dir).then_some((VolumeId(9), 10)))
        .unwrap();
    repo.volume = VolumeId(9);
    assert_eq!(reg.repo(&repo.id).unwrap().unwrap(), repo);
    assert_eq!(reg.repo(&legacy.id).unwrap().unwrap(), legacy);
    reg.remove_repo(&repo.id).unwrap();
    assert!(reg
        .app_setting(&format!("volume_uuid:{}", repo.id.as_str()))
        .unwrap()
        .is_none());
}
