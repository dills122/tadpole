//! Tests for `events.attentionChanged` (issue #201) and the cleanup counts of
//! `repos.list` (issue #202). The real `Server` with the real handlers, real Git, and
//! disposable repositories in a temp directory. Git runs with an empty HOME and no global
//! or system config. The idle detector is a fixed answer, as in `removal_tests`.

use super::*;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};
use treepool_core::clone::idle::{Idle, IdlePolicy};
use treepool_core::types::{Capability, Coverage, Support, VolumeId};

use crate::enroll::Enroller;
use crate::registry::{Availability, WorktreeId};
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

    fn git(&self, cwd: &Path, args: &[&str]) {
        let out = Command::new("/usr/bin/git")
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.home())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .env("LC_ALL", "C")
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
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

    fn server_with_idle(&self, idle: IdleFn) -> Server {
        let enroller = Enroller::with_probe(
            treepool_core::git::Git::new().scrubbed(self.home()),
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

    fn server(&self) -> Server {
        self.server_with_idle(Arc::new(|_, _, _| Idle::Yes))
    }
}

fn req(id: i64, method: &str, params: Value) -> String {
    json!({"jsonrpc": "2.0", "treepool": API_VERSION, "id": id, "method": method, "params": params})
        .to_string()
}

fn ok(server: &Server, method: &str, params: Value) -> Value {
    let (conn, _rx) = server.connect();
    let out = server.handle_line(&conn, &req(1, method, params));
    let reply: Value = serde_json::from_str(&out.lines[0]).unwrap();
    assert!(reply.get("error").is_none(), "{method}: {reply}");
    reply["result"].clone()
}

/// Enroll `main`, mark every worktree as quiet for 40 days, return the repository id.
fn enroll(server: &Server, main: &Path) -> String {
    let r = ok(
        server,
        "repos.enroll",
        json!({"path": main.to_str().unwrap()}),
    );
    let repo = r["repo"]["id"].as_str().unwrap().to_owned();
    let list = ok(server, "worktrees.list", json!({"repo_id": repo}));
    let quiet = repos::now_secs() - 40 * DAY;
    let mut reg = server.registry();
    for w in list["worktrees"].as_array().unwrap() {
        reg.set_last_activity(&WorktreeId::new(w["id"].as_str().unwrap()), Some(quiet))
            .unwrap();
    }
    repo
}

// ---- #202: repos.list counts ------------------------------------------------

fn repo_counts(server: &Server, repo: &str) -> (u64, u64) {
    let list = ok(server, "repos.list", json!({}));
    let row = list["repos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == repo)
        .unwrap()
        .clone();
    (
        row["counts"]["needs_review"].as_u64().unwrap(),
        row["counts"]["ready_to_remove"].as_u64().unwrap(),
    )
}

/// What `worktrees.list` says about the repository, as counts of its groups.
fn list_counts(server: &Server, repo: &str) -> (u64, u64) {
    let list = ok(server, "worktrees.list", json!({"repo_id": repo}));
    let n = |group: &str| {
        list["worktrees"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| w["cleanup"]["group"] == group)
            .count() as u64
    };
    (n("needs_review"), n("ready_to_remove"))
}

#[test]
fn repo_counts_equal_what_worktrees_list_and_cleanup_candidates_say() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    sb.merged(&main, &sb.root.join("wts/done"), "done");
    sb.dirty(&main, &sb.root.join("wts/dirty"), "dirty");
    let server = sb.server();
    let repo = enroll(&server, &main);

    // One dirty and one clean old worktree: neither count is the old constant 0.
    assert_eq!(repo_counts(&server, &repo), (1, 1));
    assert_eq!(repo_counts(&server, &repo), list_counts(&server, &repo));

    let c = ok(&server, "cleanup.candidates", json!({"repo_id": repo}));
    let in_group = |g: &str| {
        c["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["worktree"]["cleanup"]["group"] == g)
            .count() as u64
    };
    assert_eq!(
        repo_counts(&server, &repo),
        (in_group("needs_review"), in_group("ready_to_remove"))
    );
}

#[test]
fn repo_counts_follow_a_change_in_the_worktrees() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    sb.merged(&main, &sb.root.join("wts/done"), "done");
    let server = sb.server();
    let repo = enroll(&server, &main);
    assert_eq!(repo_counts(&server, &repo), (0, 1));

    // Activity moved: it is current now, so it is in neither group.
    let list = ok(&server, "worktrees.list", json!({"repo_id": repo}));
    let done = list["worktrees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["kind"] == "linked")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    server
        .registry()
        .set_last_activity(&WorktreeId::new(done), Some(repos::now_secs() - 60))
        .unwrap();
    assert_eq!(repo_counts(&server, &repo), (0, 0));
    assert_eq!(repo_counts(&server, &repo), list_counts(&server, &repo));
}

// ---- install date: worktrees made before Tadpole was installed ------------------

#[test]
fn worktrees_made_before_the_install_date_are_not_counted_but_stay_listed() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    sb.merged(&main, &sb.root.join("wts/done"), "done");
    sb.dirty(&main, &sb.root.join("wts/dirty"), "dirty");
    let server = sb.server();
    let repo = enroll(&server, &main);
    assert_eq!(repo_counts(&server, &repo), (1, 1));

    // Tadpole was installed after both worktrees were made: the dirty one no longer counts
    // as needing review (the clean merged one is still offered as ready) ...
    server
        .registry()
        .set_installed_at_once(repos::now_secs() + 3600)
        .unwrap();
    assert_eq!(repo_counts(&server, &repo), (0, 1));
    // ... but both are still listed, with their cleanup group, removable by the same rules.
    assert_eq!(list_counts(&server, &repo), (1, 1));
    let c = ok(&server, "cleanup.candidates", json!({"repo_id": repo}));
    assert_eq!(c["candidates"].as_array().unwrap().len(), 2);
}

#[test]
fn worktrees_made_after_the_install_date_are_counted_as_before() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    sb.merged(&main, &sb.root.join("wts/done"), "done");
    sb.dirty(&main, &sb.root.join("wts/dirty"), "dirty");
    let server = sb.server();
    let repo = enroll(&server, &main);
    server
        .registry()
        .set_installed_at_once(repos::now_secs() - 3600)
        .unwrap();
    assert_eq!(repo_counts(&server, &repo), (1, 1));
}

#[test]
fn a_worktree_made_before_its_repository_was_added_is_not_counted_either() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    sb.dirty(&main, &sb.root.join("wts/dirty"), "dirty");
    let server = sb.server();
    let repo = enroll(&server, &main);
    // Installed long ago, but this repository was added an hour from now: its worktree
    // (made now) predates that.
    {
        let mut reg = server.registry();
        reg.set_installed_at_once(repos::now_secs() - 86_400)
            .unwrap();
        let id = RepoId::new(repo.clone());
        reg.clear_enrolled_at_for_test(&id);
        reg.set_enrolled_at_once(&id, repos::now_secs() + 3600)
            .unwrap();
    }
    assert_eq!(repo_counts(&server, &repo), (0, 0));
    assert_eq!(list_counts(&server, &repo), (1, 0), "still listed");
}

#[test]
fn a_legacy_worktree_is_not_an_attention_item_even_before_a_pass_clears_its_miss() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    sb.add_worktree(&main, &sb.root.join("wts/old"), "old");
    let server = sb.server();
    let repo = enroll(&server, &main);
    let id = {
        let list = ok(&server, "worktrees.list", json!({"repo_id": repo}));
        let row = list["worktrees"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["kind"] == "linked")
            .unwrap()
            .clone();
        WorktreeId::new(row["id"].as_str().unwrap())
    };
    // Enroll reads the worktrees at once, so the row is already a miss; start from not
    // yet looked at, as before.
    server
        .registry()
        .set_coverage(&id, Coverage::Unknown)
        .unwrap();
    server.refresh_attention();
    let (_conn, rx) = subscribe_attention(&server);
    // An old row still says `missed` (recorded by an earlier build).
    server
        .registry()
        .set_coverage(&id, Coverage::Missed)
        .unwrap();
    server
        .registry()
        .set_installed_at_once(repos::now_secs() + 3600)
        .unwrap();
    server.refresh_attention();
    assert!(attention_events(&rx).is_empty());
    assert_eq!(status_attention(&server), json!([]));
}

#[test]
fn a_paused_repository_counts_what_the_list_says_not_a_measured_zero() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    sb.merged(&main, &sb.root.join("wts/done"), "done");
    sb.dirty(&main, &sb.root.join("wts/dirty"), "dirty");
    let server = sb.server();
    let repo = enroll(&server, &main);

    // Not looked at: both linked worktrees are listed `needs_review` (unavailable), and
    // the repository row says the same. Nothing is offered as ready.
    let paused = ok(&server, "repos.pause", json!({"repo_id": repo}));
    assert_eq!(paused["repo"]["counts"]["needs_review"], 2);
    assert_eq!(paused["repo"]["counts"]["ready_to_remove"], 0);
    assert_eq!(repo_counts(&server, &repo), (2, 0));
    assert_eq!(repo_counts(&server, &repo), list_counts(&server, &repo));
}

#[test]
fn a_slow_look_does_not_hold_the_registry_lock() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    sb.merged(&main, &sb.root.join("wts/done"), "done");
    let armed = Arc::new(AtomicBool::new(false));
    let entered = Arc::new(AtomicBool::new(false));
    let release = Arc::new(AtomicBool::new(false));
    let idle: IdleFn = {
        let (armed, entered, release) = (armed.clone(), entered.clone(), release.clone());
        Arc::new(move |_: &Path, _: Duration, _: IdlePolicy| {
            if armed.load(SeqCst) {
                entered.store(true, SeqCst);
                let until = Instant::now() + Duration::from_secs(10);
                while !release.load(SeqCst) && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            Idle::Yes
        })
    };
    let server = sb.server_with_idle(idle);
    let repo = enroll(&server, &main);
    armed.store(true, SeqCst);

    std::thread::scope(|scope| {
        let slow = scope.spawn(|| repo_counts(&server, &repo));
        let until = Instant::now() + Duration::from_secs(10);
        while !entered.load(SeqCst) {
            assert!(Instant::now() < until, "the look never started");
            std::thread::sleep(Duration::from_millis(5));
        }
        // The look is running. Another method must answer now, not after it.
        let t = Instant::now();
        ok(&server, "diagnostics.status", json!({}));
        ok(&server, "repos.pause", json!({"repo_id": repo}));
        let waited = t.elapsed();
        release.store(true, SeqCst);
        slow.join().unwrap();
        assert!(
            waited < Duration::from_secs(5),
            "other methods waited {waited:?} behind a slow look"
        );
    });
}

// ---- #201: events.attentionChanged ------------------------------------------

fn subscribe_attention(server: &Server) -> (Conn, Receiver<String>) {
    let (conn, rx) = server.connect();
    let out = server.handle_line(
        &conn,
        &req(1, "events.subscribe", json!({"topics": ["attention"]})),
    );
    server.activate(&out);
    (conn, rx)
}

fn attention_events(rx: &Receiver<String>) -> Vec<Value> {
    let mut out = Vec::new();
    while let Ok(line) = rx.try_recv() {
        let v: Value = serde_json::from_str(&line).unwrap();
        if v["method"] == "events.attentionChanged" {
            out.push(v);
        }
    }
    out
}

fn status_attention(server: &Server) -> Value {
    ok(server, "diagnostics.status", json!({}))["attention"].clone()
}

#[test]
fn attention_changed_is_sent_once_per_change_with_the_current_items() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.root.join("wts/plain");
    sb.add_worktree(&main, &wt, "plain");
    let server = sb.server();
    let repo = enroll(&server, &main);
    let id = {
        let list = ok(&server, "worktrees.list", json!({"repo_id": repo}));
        let row = list["worktrees"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["kind"] == "linked")
            .unwrap()
            .clone();
        WorktreeId::new(row["id"].as_str().unwrap())
    };
    // Enroll now reads the worktrees at once, so this one is already a miss. Start from
    // the state this test is about: not yet looked at.
    server
        .registry()
        .set_coverage(&id, Coverage::Unknown)
        .unwrap();
    server.refresh_attention();
    let (_conn, rx) = subscribe_attention(&server);
    assert!(attention_events(&rx).is_empty());

    // A worktree the shim missed: coverage `missed` is an attention item.
    server
        .registry()
        .set_coverage(&id, Coverage::Missed)
        .unwrap();
    server.refresh_attention();
    let events = attention_events(&rx);
    assert_eq!(events.len(), 1, "{events:?}");
    let items = &events[0]["params"]["attention"];
    assert_eq!(items.as_array().unwrap().len(), 1);
    assert_eq!(items[0]["kind"], "missed_coverage");
    assert_eq!(items[0]["repo_id"], repo.as_str());
    assert_eq!(items[0]["worktree_id"], id.as_str());
    // The event carries what `diagnostics.status` says at that moment.
    assert_eq!(*items, status_attention(&server));
    assert_eq!(events[0]["params"]["seq"], 1);

    // Nothing changed: polling, listing and refreshing again send nothing.
    for _ in 0..3 {
        server.refresh_attention();
        ok(&server, "diagnostics.status", json!({}));
        ok(&server, "repos.list", json!({}));
    }
    assert!(attention_events(&rx).is_empty());

    // A change that does not touch the attention list is not an attention event.
    ok(&server, "repos.pause", json!({"repo_id": repo}));
    ok(&server, "repos.resume", json!({"repo_id": repo}));
    assert!(attention_events(&rx).is_empty());

    // The item goes away: one more event, with the list now empty.
    server
        .registry()
        .set_coverage(&id, Coverage::Managed)
        .unwrap();
    server.refresh_attention();
    let events = attention_events(&rx);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["params"]["attention"], json!([]));
    assert_eq!(events[0]["params"]["seq"], 2);
}

#[test]
fn a_repository_that_moves_is_an_attention_change_made_by_a_repos_call() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = sb.server();
    let repo = enroll(&server, &main);
    let (_conn, rx) = subscribe_attention(&server);

    // The registry now says the repository moved (what a reconcile pass records). The next
    // repos.* change publishes the attention change without a pass.
    {
        let mut reg = server.registry();
        let mut r = reg.repo(&RepoId::new(repo.clone())).unwrap().unwrap();
        r.availability = Availability::Moved;
        reg.upsert_repo(&r).unwrap();
    }
    ok(&server, "repos.pause", json!({"repo_id": repo}));
    let events = attention_events(&rx);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["params"]["attention"][0]["kind"], "repo_moved");
    assert_eq!(events[0]["params"]["attention"], status_attention(&server));
}

#[test]
fn a_subscriber_to_other_topics_gets_no_attention_event() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.root.join("wts/plain");
    sb.add_worktree(&main, &wt, "plain");
    let server = sb.server();
    let repo = enroll(&server, &main);
    let (conn, rx) = server.connect();
    let out = server.handle_line(
        &conn,
        &req(
            1,
            "events.subscribe",
            json!({"topics": ["repos", "worktrees"]}),
        ),
    );
    server.activate(&out);
    let list = ok(&server, "worktrees.list", json!({"repo_id": repo}));
    let id = list["worktrees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["kind"] == "linked")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    server
        .registry()
        .set_coverage(&WorktreeId::new(id), Coverage::Missed)
        .unwrap();
    server.refresh_attention();
    assert!(attention_events(&rx).is_empty());
}

/// The real daemon: the reconcile loop runs a pass, sees a worktree made with plain Git,
/// and subscribers hear about it, once, and again when it is gone.
#[test]
fn the_live_daemon_publishes_attention_after_a_pass_and_not_on_every_pass() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = sb.server();
    server.start_live(
        live::LiveConfig {
            reconcile_every: Duration::from_millis(100),
            spool_every: Duration::from_millis(50),
        },
        treepool_core::git::Git::new().scrubbed(sb.home()),
    );
    let repo = enroll(&server, &main);
    let (_conn, rx) = subscribe_attention(&server);

    let wait_for_event = |what: &str| -> Value {
        let until = Instant::now() + Duration::from_secs(20);
        while Instant::now() < until {
            if let Some(e) = attention_events(&rx).into_iter().next() {
                return e;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("timed out waiting for: {what}");
    };

    let wt = sb.root.join("wts/plain");
    sb.add_worktree(&main, &wt, "plain");
    let e = wait_for_event("a missed worktree is an attention item");
    let items = e["params"]["attention"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{e}");
    assert_eq!(items[0]["kind"], "missed_coverage");
    assert_eq!(items[0]["repo_id"], repo.as_str());

    // Many more passes, nothing changed: no second event.
    std::thread::sleep(Duration::from_millis(800));
    assert!(attention_events(&rx).is_empty());

    sb.git(
        &main,
        &["worktree", "remove", "--force", wt.to_str().unwrap()],
    );
    let e = wait_for_event("the item clears when the worktree is gone");
    assert_eq!(e["params"]["attention"], json!([]));
}

// ---- the dates file the CLI reads ---------------------------------------------------

#[test]
fn enrolling_and_releasing_keep_the_dates_file_current() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let file = sb.root.join("db/epochs.json");
    let server = sb.server().with_epochs_file(file.clone());
    {
        let mut reg = server.registry();
        reg.set_installed_at_once(1_000).unwrap();
    }
    let repo = enroll(&server, &main);
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(v["installed_at"], 1_000);
    let row = &v["repos"].as_array().unwrap()[0];
    assert_eq!(row["id"], repo.as_str());
    assert_eq!(row["name"], "proj");
    // The unit-test clock dates every enrollment 0; production uses the real clock.
    assert_eq!(row["enrolled_at"], 0);

    ok(&server, "repos.remove", json!({"repo_id": repo}));
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert!(v["repos"].as_array().unwrap().is_empty());
}

// ---- #257: a worktree whose directory is gone is never "missed" -------------------

fn rows_of(server: &Server, repo: &str) -> Vec<Value> {
    ok(server, "worktrees.list", json!({"repo_id": repo}))["worktrees"]
        .as_array()
        .unwrap()
        .clone()
}

fn linked_id(server: &Server, repo: &str) -> WorktreeId {
    let rows = rows_of(server, repo);
    let row = rows.iter().find(|w| w["kind"] == "linked").unwrap();
    WorktreeId::new(row["id"].as_str().unwrap())
}

fn missed_counts(server: &Server, repo: &str) -> (u64, u64) {
    let list = ok(server, "repos.list", json!({}));
    let row = list["repos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == repo)
        .unwrap()
        .clone();
    let status = ok(server, "diagnostics.status", json!({}));
    (
        row["counts"]["missed"].as_u64().unwrap(),
        status["counts"]["missed"].as_u64().unwrap(),
    )
}

#[test]
fn a_worktree_whose_directory_is_gone_is_never_missed_or_an_attention_item() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.root.join("wts/plain");
    sb.add_worktree(&main, &wt, "plain");
    let server = sb.server();
    let repo = enroll(&server, &main);
    let id = linked_id(&server, &repo);
    server
        .registry()
        .set_coverage(&id, Coverage::Missed)
        .unwrap();
    server.refresh_attention();
    assert_eq!(
        missed_counts(&server, &repo),
        (1, 1),
        "a present miss counts"
    );
    assert_eq!(status_attention(&server).as_array().unwrap().len(), 1);
    let (_conn, rx) = subscribe_attention(&server);

    // Deleted by hand; the reconcile pass notices the directory is gone.
    std::fs::remove_dir_all(&wt).unwrap();
    {
        let git = treepool_core::git::Git::new().scrubbed(sb.home());
        let mut reg = server.registry();
        crate::reconcile::Reconciler::new(git)
            .reconcile_all(&mut reg)
            .unwrap();
    }
    server.refresh_attention();

    let events = attention_events(&rx);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["params"]["attention"], json!([]));
    assert_eq!(status_attention(&server), json!([]));
    assert_eq!(missed_counts(&server, &repo), (0, 0));
    let row = rows_of(&server, &repo)
        .into_iter()
        .find(|w| w["id"] == id.as_str())
        .unwrap();
    assert_eq!(row["presence"], "missing", "still listed, plainly gone");
    assert_ne!(row["coverage"]["state"], "missed");
}

#[test]
fn a_miss_on_an_offline_volume_is_kept_as_it_is() {
    // An offline volume is not "gone": the row keeps its miss until the volume is back.
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let wt = sb.root.join("wts/plain");
    sb.add_worktree(&main, &wt, "plain");
    let server = sb.server();
    let repo = enroll(&server, &main);
    let id = linked_id(&server, &repo);
    server
        .registry()
        .set_coverage(&id, Coverage::Missed)
        .unwrap();
    let db = sb.root.join("db/registry.db");
    rusqlite::Connection::open(db)
        .unwrap()
        .execute("UPDATE worktree SET presence = 'volume_offline'", [])
        .unwrap();
    server.refresh_attention();
    assert_eq!(missed_counts(&server, &repo), (1, 1));
    let items = status_attention(&server);
    assert_eq!(items[0]["kind"], "missed_coverage");
}

// ---- #208 m2, m6: a new or returning repository is read at once --------------------

fn coverage_of(server: &Server, repo: &str, kind: &str) -> Vec<String> {
    rows_of(server, repo)
        .iter()
        .filter(|w| w["kind"] == kind)
        .map(|w| w["coverage"]["state"].as_str().unwrap().to_owned())
        .collect()
}

/// What the clone backend leaves in a worktree's Git admin directory when it finishes.
fn mark_as_made_by_tadpole(main: &Path, name: &str) {
    std::fs::write(
        main.join(".git/worktrees")
            .join(name)
            .join("treepool-managed"),
        "backend=clone\nop=op1\n",
    )
    .unwrap();
}

#[test]
fn the_main_checkout_is_unmanaged_the_moment_enroll_returns() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = sb.server();
    let repo = enroll(&server, &main);
    assert_eq!(coverage_of(&server, &repo, "main"), ["unmanaged"]);
}

#[test]
fn enrolling_again_after_a_release_shows_managed_worktrees_as_managed_at_once() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    sb.add_worktree(&main, &sb.root.join("wts/mine"), "mine");
    mark_as_made_by_tadpole(&main, "mine");
    let server = sb.server();

    let repo = enroll(&server, &main);
    assert_eq!(coverage_of(&server, &repo, "linked"), ["managed"]);

    ok(&server, "repos.remove", json!({"repo_id": repo}));
    let repo = enroll(&server, &main);
    assert_eq!(
        coverage_of(&server, &repo, "linked"),
        ["managed"],
        "not unknown until something re-reads it"
    );
    assert_eq!(coverage_of(&server, &repo, "main"), ["unmanaged"]);
}

// ---- #219: low_space and daemon_trouble -------------------------------------------

use std::sync::atomic::AtomicU64;

fn server_with_free(sb: &Sandbox, free: &Arc<AtomicU64>) -> Server {
    let free = Arc::clone(free);
    sb.server()
        .with_free_space(Arc::new(move |_| Some(free.load(SeqCst))))
}

fn volume_of(server: &Server, repo: &str) -> String {
    let list = ok(server, "repos.list", json!({}));
    list["repos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == repo)
        .unwrap()["volume_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn set_minimum(server: &Server, mode: &str, volume: &str, minimum: u64) {
    ok(
        server,
        "settings.set",
        json!({"app": {"low_space": {
            "mode": mode,
            "volume_minimums": [{"volume_id": volume, "minimum_free_bytes": minimum}],
        }}}),
    );
}

#[test]
fn a_volume_under_its_minimum_is_one_attention_change_and_clears_when_space_returns() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let free = Arc::new(AtomicU64::new(5_000));
    let server = server_with_free(&sb, &free);
    let repo = enroll(&server, &main);
    let volume = volume_of(&server, &repo);
    let (_conn, rx) = subscribe_attention(&server);

    // No minimum chosen: nothing is low, however little is free.
    free.store(1, SeqCst);
    server.refresh_attention();
    assert!(attention_events(&rx).is_empty());

    set_minimum(&server, "warn", &volume, 1_000);
    // Saving the setting re-evaluates at once: 1 byte free is under 1,000.
    let events = attention_events(&rx);
    assert_eq!(events.len(), 1, "{events:?}");
    let items = &events[0]["params"]["attention"];
    assert_eq!(
        *items,
        json!([{"kind": "low_space", "repo_id": null, "worktree_id": null, "volume_id": volume}])
    );
    assert_eq!(*items, status_attention(&server));

    // Nothing changed: no second event.
    for _ in 0..3 {
        server.refresh_attention();
        ok(&server, "diagnostics.status", json!({}));
    }
    assert!(attention_events(&rx).is_empty());

    // Exactly at the minimum is allowed (the floor is inclusive); that clears it.
    free.store(1_000, SeqCst);
    server.refresh_attention();
    let events = attention_events(&rx);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["params"]["attention"], json!([]));
    assert_eq!(status_attention(&server), json!([]));
}

#[test]
fn a_decline_mode_minimum_is_low_space_too() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let free = Arc::new(AtomicU64::new(10));
    let server = server_with_free(&sb, &free);
    let repo = enroll(&server, &main);
    let volume = volume_of(&server, &repo);
    set_minimum(&server, "decline", &volume, 11);
    assert_eq!(status_attention(&server)[0]["kind"], "low_space");
}

#[test]
fn a_volume_whose_free_space_is_unknown_is_not_reported_low() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = sb
        .server()
        .with_free_space(Arc::new(|_: &Path| None::<u64>));
    let repo = enroll(&server, &main);
    let volume = volume_of(&server, &repo);
    set_minimum(&server, "warn", &volume, u64::MAX);
    assert_eq!(status_attention(&server), json!([]));
}

#[test]
fn repeated_failed_passes_are_daemon_trouble_and_one_good_pass_clears_it() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = sb.server();
    enroll(&server, &main);
    let (_conn, rx) = subscribe_attention(&server);

    // One or two bad passes in a row can be a passing hiccup.
    server.attention.pass_failed();
    server.attention.pass_failed();
    server.refresh_attention();
    assert!(attention_events(&rx).is_empty());

    server.attention.pass_failed();
    server.refresh_attention();
    let events = attention_events(&rx);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(
        events[0]["params"]["attention"],
        json!([{"kind": "daemon_trouble", "repo_id": null, "worktree_id": null, "volume_id": null}])
    );
    assert_eq!(events[0]["params"]["attention"], status_attention(&server));

    // Still failing: the list did not change, so nothing is sent.
    server.attention.pass_failed();
    server.refresh_attention();
    assert!(attention_events(&rx).is_empty());

    server.attention.pass_succeeded();
    server.refresh_attention();
    let events = attention_events(&rx);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["params"]["attention"], json!([]));
}

/// The real loop, with a registry that cannot be read: the passes fail, the daemon says
/// so, and says so once. Repairing the registry clears it.
#[test]
fn the_live_loop_reports_daemon_trouble_when_passes_keep_failing() {
    let sb = Sandbox::new();
    let main = sb.repo("proj");
    let server = sb.server();
    let _repo = enroll(&server, &main);
    let db = sb.root.join("db/registry.db");
    let sql = rusqlite::Connection::open(&db).unwrap();
    sql.execute_batch("ALTER TABLE worktree RENAME TO worktree_hidden")
        .unwrap();
    server.start_live(
        live::LiveConfig {
            reconcile_every: Duration::from_millis(50),
            spool_every: Duration::from_millis(50),
        },
        treepool_core::git::Git::new().scrubbed(sb.home()),
    );
    let (_conn, rx) = subscribe_attention(&server);
    let wait = |what: &str| -> Value {
        let until = Instant::now() + Duration::from_secs(20);
        while Instant::now() < until {
            if let Some(e) = attention_events(&rx).into_iter().next() {
                return e;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("timed out waiting for: {what}");
    };
    let e = wait("daemon trouble");
    assert_eq!(e["params"]["attention"][0]["kind"], "daemon_trouble");
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        attention_events(&rx).is_empty(),
        "reported once, not every pass"
    );

    sql.execute_batch("ALTER TABLE worktree_hidden RENAME TO worktree")
        .unwrap();
    let e = wait("trouble clears");
    assert_eq!(e["params"]["attention"], json!([]));
}
