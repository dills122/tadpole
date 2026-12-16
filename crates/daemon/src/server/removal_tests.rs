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
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::time::Duration;
use tadpole_core::clone::idle::{Idle, IdlePolicy};
use tadpole_core::types::{Capability, Support, VolumeId};

use crate::enroll::Enroller;
use crate::registry::WorktreeId;
use crate::server::removal::IdleFn;

const DAY: i64 = 86_400;

struct Sandbox {
    root: PathBuf,
    _dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("home")).unwrap();
        std::fs::create_dir_all(root.join("db")).unwrap();
        Sandbox { root, _dir: dir }
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        crate::testsupport::git(self.home(), cwd, args)
    }

    fn repo(&self, rel: &str) -> PathBuf {
        let dir = self.root.join(rel);
        std::fs::create_dir_all(&dir).unwrap();
        self.git(&dir, &["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("README"), "hello\n").unwrap();
        self.git(&dir, &["add", "-A"]);
        self.git(&dir, &["commit", "-q", "-m", "first"]);
        dir
    }

    fn add_worktree(&self, repo: &Path, at: &Path, branch: &str) {
        self.git(
            repo,
            &["worktree", "add", "-q", "-b", branch, at.to_str().unwrap()],
        );
    }

    /// A linked worktree whose branch gained a commit and was merged into `main`: the one
    /// shape that can be ready to remove.
    fn merged(&self, repo: &Path, at: &Path, name: &str) {
        self.add_worktree(repo, at, name);
        std::fs::write(at.join(format!("{name}.txt")), "work\n").unwrap();
        self.git(at, &["add", "-A"]);
        self.git(at, &["commit", "-q", "-m", name]);
        self.git(repo, &["merge", "-q", "--no-ff", "-m", name, name]);
    }

    /// A linked worktree with a commit that is not in `main` and an untracked file.
    fn dirty(&self, repo: &Path, at: &Path, name: &str) {
        self.add_worktree(repo, at, name);
        std::fs::write(at.join(format!("{name}.txt")), "work\n").unwrap();
        self.git(at, &["add", "-A"]);
        self.git(at, &["commit", "-q", "-m", name]);
        std::fs::write(at.join("notes.txt"), "mine\n").unwrap();
    }

    fn server(&self) -> Server {
        self.server_with_idle(Arc::new(|_, _, _| Idle::Yes))
    }

    fn server_with_idle(&self, idle: IdleFn) -> Server {
        let enroller = Enroller::with_probe(
            tadpole_core::git::Git::new().scrubbed(self.home()),
            Box::new(|p| {
                Ok(Capability {
                    volume: VolumeId(std::fs::metadata(p).unwrap().dev()),
                    support: Support::Supported,
                })
            }),
        );
        Server::new(Registry::open(&self.root.join("db/registry.db")).unwrap())
            .with_enroller(enroller)
            .with_socket_path(self.root.join("run/t.sock"))
            .with_removal_env(RemovalEnv {
                git_home: Some(self.home()),
                idle: Some(idle),
            })
    }

    /// Every worktree path Git lists for `repo`, and the local branches.
    fn git_state(&self, repo: &Path) -> (Vec<String>, Vec<String>) {
        let listed = self
            .git(repo, &["worktree", "list", "--porcelain"])
            .lines()
            .filter_map(|l| l.strip_prefix("worktree "))
            .map(|p| p.replace(repo.to_str().unwrap(), "<repo>"))
            .collect();
        let branches = self
            .git(repo, &["branch", "--format=%(refname:short)"])
            .lines()
            .map(str::to_owned)
            .collect();
        (listed, branches)
    }
}

fn req(id: i64, method: &str, params: Value) -> String {
    json!({"jsonrpc": "2.0", "tadpole": API_VERSION, "id": id, "method": method, "params": params})
        .to_string()
}

fn schema() -> Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../api/schema.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

/// Send one request and check the reply against the schema.
fn rpc(server: &Server, method: &str, params: Value) -> Value {
    let (conn, _rx) = server.connect();
    let out = server.handle_line(&conn, &req(1, method, params));
    assert_eq!(out.lines.len(), 1);
    let reply: Value = serde_json::from_str(&out.lines[0]).unwrap();
    let s = schema();
    let composed = if reply.get("error").is_some() {
        json!({"$schema": "https://json-schema.org/draft/2020-12/schema",
               "$defs": s["$defs"], "allOf": [{"$ref": "#/$defs/ErrorResponse"}]})
    } else {
        json!({"$schema": "https://json-schema.org/draft/2020-12/schema",
               "$defs": s["$defs"], "allOf": [{"$ref": "#/$defs/Response",
               "properties": {"result": s["x-methods"][method]["result"]}}]})
    };
    let v = jsonschema::validator_for(&composed).unwrap();
    let bad: Vec<String> = v
        .iter_errors(&reply)
        .map(|e| format!("{e} at {}", e.instance_path()))
        .collect();
    assert!(bad.is_empty(), "{method}: {bad:?}\n{reply}");
    reply
}

fn ok(server: &Server, method: &str, params: Value) -> Value {
    let reply = rpc(server, method, params);
    assert!(reply.get("error").is_none(), "{method}: {reply}");
    reply["result"].clone()
}

fn err_kind(server: &Server, method: &str, params: Value) -> String {
    let reply = rpc(server, method, params);
    reply["error"]["data"]["kind"]
        .as_str()
        .unwrap_or_else(|| panic!("{method} should fail: {reply}"))
        .to_owned()
}

/// Enroll `main`, mark every linked worktree as quiet for 40 days, and return the
/// repository id and a path-to-id map of its worktrees.
fn enroll(server: &Server, main: &Path) -> (String, std::collections::BTreeMap<PathBuf, String>) {
    let r = ok(
        server,
        "repos.enroll",
        json!({"path": main.to_str().unwrap()}),
    );
    let repo = r["repo"]["id"].as_str().unwrap().to_owned();
    let list = ok(server, "worktrees.list", json!({"repo_id": repo}));
    let mut ids = std::collections::BTreeMap::new();
    for w in list["worktrees"].as_array().unwrap() {
        ids.insert(
            PathBuf::from(w["path"].as_str().unwrap()),
            w["id"].as_str().unwrap().to_owned(),
        );
    }
    let quiet = repos::now_secs() - 40 * DAY;
    let mut reg = server.registry();
    for id in ids.values() {
        reg.set_last_activity(&WorktreeId::new(id.clone()), Some(quiet))
            .unwrap();
    }
    drop(reg);
    (repo, ids)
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
    let done = sb.root.join("wts/done");
    sb.merged(&main, &done, "done");
    let server = sb.server();
    let (_, ids) = enroll(&server, &main);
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

#[test]
fn preview_then_remove_leaves_the_same_git_state_as_plain_git() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let done = sb.root.join("wts/done");
    sb.merged(&main, &done, "done");
    // The twin gets the same history and a plain `git worktree remove`.
    let twin = sb.repo("twin");
    let twin_done = sb.root.join("wts/twin-done");
    sb.merged(&twin, &twin_done, "done");

    let server = sb.server();
    let (repo, ids) = enroll(&server, &main);
    let id = &ids[&done];

    // Preview: nothing changes.
    let before = sb.git_state(&main);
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
    assert_eq!(sb.git_state(&main), before);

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
    let (listed, branches) = sb.git_state(&main);
    let (twin_listed, twin_branches) = sb.git_state(&twin);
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

#[test]
fn normal_removal_refuses_what_it_should_and_changes_nothing() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let dirty = sb.root.join("wts/dirty");
    sb.dirty(&main, &dirty, "dirty");
    let locked = sb.root.join("wts/held");
    sb.merged(&main, &locked, "held");
    sb.git(&main, &["worktree", "lock", locked.to_str().unwrap()]);

    let server = sb.server();
    let (_repo, ids) = enroll(&server, &main);
    // A known positive estimate for #573, independent of concurrent list scans.
    let (ctl, reporter) = crate::space_report::controlled::blocking(crate::space_report::CACHE_TTL);
    ctl.release();
    let server = server.with_space(Box::leak(Box::new(reporter)));
    let before = sb.git_state(&main);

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
    assert_eq!(sb.git_state(&main), before);
}

/// Audit E S02 (#573): a repository on an absent volume is never read or touched. Its
/// worktrees are answered `skipped`/`unavailable` from the registry alone, and the reply says
/// nothing was freed.
#[test]
fn a_repository_on_an_absent_volume_is_never_touched() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.root.join("wts/away");
    sb.merged(&main, &wt, "away");
    let server = sb.server();
    let (repo, ids) = enroll(&server, &main);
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
    let wt = sb.root.join("wts/cached");
    sb.add_worktree(&main, &wt, "cached");
    std::fs::write(wt.join(".gitignore"), "cache/\n").unwrap();
    std::fs::write(wt.join("cached.txt"), "work\n").unwrap();
    sb.git(&wt, &["add", "-A"]);
    sb.git(&wt, &["commit", "-q", "-m", "cached"]);
    sb.git(&main, &["merge", "-q", "--no-ff", "-m", "cached", "cached"]);
    let ro = wt.join("cache/ro");
    std::fs::create_dir_all(&ro).unwrap();
    std::fs::write(ro.join("f"), "x").unwrap();
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();

    let server = sb.server();
    let (_repo, ids) = enroll(&server, &main);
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
    let (listed, _) = sb.git_state(&main);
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
    let done = sb.root.join("wts/done");
    sb.merged(&main, &done, "done");
    let server = sb.server();
    let (repo, ids) = enroll(&server, &main);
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
    let dirty = sb.root.join("wts/dirty");
    sb.dirty(&main, &dirty, "dirty");
    let server = sb.server();
    let (_repo, ids) = enroll(&server, &main);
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
    let done = sb.root.join("wts/done");
    let late = sb.root.join("wts/late");
    let dirty = sb.root.join("wts/dirty");
    sb.merged(&main, &done, "done");
    sb.merged(&main, &late, "late");
    sb.dirty(&main, &dirty, "dirty");
    let server = sb.server();
    let (_repo, ids) = enroll(&server, &main);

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
    let forced = sb.root.join("wts/forced");
    let bulk = sb.root.join("wts/bulk");
    let swapped = sb.root.join("wts/swapped");
    sb.dirty(&main, &forced, "forced");
    sb.merged(&main, &bulk, "bulk");
    sb.merged(&main, &swapped, "swapped");
    let server = sb.server();
    let (_repo, ids) = enroll(&server, &main);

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
    let (listed, _) = sb.git_state(&main);
    assert_eq!(listed.len(), 4, "nothing was removed: {listed:?}");
}

/// Issue #531 F5: a kept `worktrees.remove` review is used up by a call that the fresh
/// check refused, not only by one it allowed. Without that, the later call removes on the
/// old review with no second preview.
#[test]
fn a_refused_apply_uses_up_the_kept_review() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.root.join("wts/feat");
    sb.merged(&main, &wt, "feat");
    let server = sb.server();
    let (_repo, ids) = enroll(&server, &main);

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
    let wt = sb.root.join("wts/feat");
    sb.merged(&main, &wt, "feat");
    let server = sb.server();
    let (_repo, ids) = enroll(&server, &main);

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
    let one = sb.root.join("wts/one");
    let bulk = sb.root.join("wts/bulk");
    let forced = sb.root.join("wts/forced");
    sb.merged(&main, &one, "one");
    sb.merged(&main, &bulk, "bulk");
    sb.dirty(&main, &forced, "forced");
    let server = sb.server();
    let (_repo, ids) = enroll(&server, &main);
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
    let (listed, _) = sb.git_state(&main);
    assert_eq!(listed.len(), 4, "nothing was removed: {listed:?}");
}

/// Issue #531 F7: `cleanup.remove` reports a removed worktree by the registry's path, as
/// it reports skipped and failed ones, not by Git's spelling of it. A worktree that was
/// removed is never missing from all three lists.
#[test]
fn cleanup_reports_a_removed_worktree_whose_path_git_spells_differently() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.root.join("wts/feat");
    sb.merged(&main, &wt, "feat");
    let server = sb.server();
    let (_repo, ids) = enroll(&server, &main);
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
    let dirty = sb.root.join("wts/dirty");
    sb.dirty(&main, &dirty, "dirty");
    let server = sb.server();
    let (_repo, ids) = enroll(&server, &main);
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
    let (listed, branches) = sb.git_state(&main);
    assert_eq!(listed, vec!["<repo>".to_owned()]);
    assert!(branches.contains(&"dirty".to_owned()), "branch kept");
}

/// Audit A F1: a repository inside an ignored directory is named in the preview (as an
/// absolute path, as the schema says), normal removal skips it, and force still works.
#[test]
fn a_repository_inside_an_ignored_directory_is_named_kept_by_remove_and_forceable() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.root.join("wts/held");
    sb.merged(&main, &wt, "held");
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
    let server = sb.server();
    let (_repo, ids) = enroll(&server, &main);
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
    let done = sb.root.join("wts/done");
    sb.merged(&main, &done, "done");
    let server = sb.server();
    let (_repo, ids) = enroll(&server, &main);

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
    let a = sb.root.join("wts/a");
    let b = sb.root.join("wts/b");
    let dirty = sb.root.join("wts/dirty");
    sb.merged(&main, &a, "a");
    sb.merged(&main, &b, "b");
    sb.dirty(&main, &dirty, "dirty");
    let server = sb.server();
    let (repo, ids) = enroll(&server, &main);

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
    let (listed, branches) = sb.git_state(&main);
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
    let fresh = sb.root.join("wts/fresh");
    sb.add_worktree(&main, &fresh, "fresh");
    let twin = sb.repo("twin");
    let twin_fresh = sb.root.join("wts/twin-fresh");
    sb.add_worktree(&twin, &twin_fresh, "fresh");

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
    let before = sb.git_state(&main);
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
    assert_eq!(sb.git_state(&main), before, "a preview changes nothing");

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
    assert_eq!(sb.git_state(&main), sb.git_state(&twin));
    assert!(
        sb.git_state(&main).1.contains(&"fresh".to_owned()),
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
    let fresh = sb.root.join("wts/fresh");
    sb.add_worktree(&main, &fresh, "fresh");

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
        sb.git_state(&main).1.contains(&"fresh".to_owned()),
        "branch kept"
    );
    assert_eq!(sb.git(&main, &["status", "--porcelain"]), "");
}

#[test]
fn the_clean_settled_path_needs_the_kept_review_and_rechecks() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let a = sb.root.join("wts/a");
    let b = sb.root.join("wts/b");
    sb.add_worktree(&main, &a, "a");
    sb.add_worktree(&main, &b, "b");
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
    let dirty = sb.root.join("wts/dirty");
    let detached = sb.root.join("wts/detached");
    sb.dirty(&main, &dirty, "dirty");
    sb.add_worktree(&main, &detached, "detached");
    sb.git(&detached, &["checkout", "-q", "--detach"]);
    let det = Detector::new();
    det.pass_the_settle();
    let server = sb.server_with_idle(det.idle_fn());
    let (_repo, ids) = enroll(&server, &main);
    active_just_now(&server, &ids);
    let before = sb.git_state(&main);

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
    assert_eq!(sb.git_state(&main), before);
}

/// Owner decision Q35 (2026-12-10, issue #540): force removal uses the relaxed idle policy,
/// so on a stock Mac (strict check unknown, relaxed check clear) it works after a dry run
/// and the exact typed path, and plain removal of the same worktree stays refused.
#[test]
fn force_works_on_a_stock_mac_and_plain_removal_of_the_same_worktree_stays_refused() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let dirty = sb.root.join("wts/dirty");
    sb.dirty(&main, &dirty, "dirty");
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
    let (_, branches) = sb.git_state(&main);
    assert!(branches.contains(&"dirty".to_owned()), "branch kept");
}

#[test]
fn a_process_that_can_be_described_still_blocks_force_on_a_stock_mac() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let dirty = sb.root.join("wts/dirty");
    sb.dirty(&main, &dirty, "dirty");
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
    let done = sb.root.join("wts/done");
    let dirty = sb.root.join("wts/dirty");
    sb.merged(&main, &done, "done");
    sb.dirty(&main, &dirty, "dirty");
    let server = sb.server();
    let (repo, _ids) = enroll(&server, &main);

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
    let done = sb.root.join("wts/done");
    sb.merged(&main, &done, "done");
    let server = sb.server();
    let (repo, _ids) = enroll(&server, &main);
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
    let done = sb.root.join("wts/done");
    sb.merged(&main, &done, "done");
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
    let done = sb.root.join("wts/done");
    sb.merged(&main, &done, "done");
    let server = sb.server();
    let (repo, ids) = enroll(&server, &main);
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
    let done = sb.root.join("wts/done");
    sb.merged(&main, &done, "done");
    let gone = sb.root.join("wts/gone");
    sb.merged(&main, &gone, "gone");
    let server = sb.server();
    let (repo, _ids) = enroll(&server, &main);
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
    let done = sb.root.join("wts/done");
    sb.merged(&main, &done, "done");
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
    // One look per worktree (the main checkout and `done`), each counted when it ends. The
    // wait is for the workers' own signal; no list call has been made.
    server.wait_for_looks_finished(2);
    assert_eq!(server.look_batches(), 1, "one startup batch for both rows");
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

    server.prewarm_looks();
    server.wait_for_looks_finished(4);
    assert_eq!(server.look_batches(), 2, "later work gets a new batch");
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

    let server = sb.server();
    let (repo, ids) = enroll(&server, &main);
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
    let done = sb.root.join("wts/done");
    sb.merged(&main, &done, "done");
    let server = sb.server();
    let (repo, ids) = enroll(&server, &main);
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
    let done = sb.root.join("wts/done");
    sb.merged(&main, &done, "done");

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
    let done = sb.root.join("wts/done");
    sb.merged(&main, &done, "done");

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
    let (wa, wb) = (sb.root.join("wts/a-done"), sb.root.join("wts/b-done"));
    sb.merged(&a, &wa, "adone");
    sb.merged(&b, &wb, "bdone");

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
    server.prewarm_looks();
    // One look of each repository is under way (one worker per repository).
    started_rx.recv().unwrap();
    started_rx.recv().unwrap();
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

    // Let both looks end, then wait until none of the service's looks is running.
    release_tx.send(()).unwrap();
    release_tx.send(()).unwrap();
    while server.own_looks_running() > 0 {
        std::thread::yield_now();
    }
    let r = ok(&server, "cleanup.remove", json!({"worktree_ids": ids}));
    assert_eq!(r["removed"].as_array().unwrap().len(), 2, "{r}");
    assert!(!wa.exists() && !wb.exists());
}
