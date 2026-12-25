//! The look queue's own rules, with the time passed in: nothing here sleeps, and no worker
//! runs.

use std::time::{Duration, Instant};

use super::*;
use crate::server::testkit::*;
use crate::testsupport::Sandbox;

/// How long a first look somebody asked for goes ahead of the others.
const THIRTY: Duration = Duration::from_secs(30);

/// The queue of a repository with two linked worktrees never looked at, marked as served so
/// that no worker starts: the test takes the jobs itself.
struct Held {
    looker: Looker,
    repo: RepoRecord,
    rows: Vec<WorktreeRecord>,
    settings: Settings,
    _sandbox: Sandbox,
}

impl Held {
    fn new() -> Self {
        let sb = Sandbox::new();
        let main = sb.repo("proj");
        sb.merged(&main, "wts/one", "one");
        sb.merged(&main, "wts/two", "two");
        {
            let first = sb.server();
            enroll(&first, &main);
        }
        let server = sb.server();
        let (repo, rows, settings) = {
            let reg = server.registry();
            let repo = reg.repos().unwrap().remove(0);
            let settings = Server::removal_settings(&reg, &repo).unwrap();
            let mut rows = reg.worktrees(&repo.id).unwrap();
            rows.retain(|w| !w.admin_id.is_empty());
            (repo, rows, settings)
        };
        let looker = server.looker();
        lock(&looker.looks)
            .repos
            .entry(repo.id.as_str().to_owned())
            .or_default()
            .running = true;
        Self {
            looker,
            repo,
            rows,
            settings,
            _sandbox: sb,
        }
    }

    fn with<T>(&self, f: impl FnOnce(&mut LookQueue) -> T) -> T {
        f(lock(&self.looker.looks)
            .repos
            .get_mut(self.repo.id.as_str())
            .unwrap())
    }

    /// Queues `rows`: for a client call with its one-second wait, or for nobody (as a
    /// reconcile pass does).
    fn queue(&self, rows: &[WorktreeRecord], by_a_client: bool) {
        let request = by_a_client.then(|| Instant::now() + Duration::from_secs(1));
        self.looker.queue(
            &self.repo,
            rows,
            &self.settings,
            crate::space_report::read_order(),
            request,
        );
    }

    /// Takes the next job as the worker would at `now`: its path, and whether it is a
    /// background one.
    fn next(&self, now: Instant) -> (PathBuf, bool) {
        let (job, background) = self.with(|q| q.next(now)).expect("a job");
        (job.w.path, background)
    }
}

/// A first look somebody asked for goes ahead for thirty seconds. After that it is a
/// background look, which takes its turn and rests as it goes.
#[test]
fn a_first_look_goes_ahead_for_thirty_seconds_after_it_is_asked_for() {
    let held = Held::new();
    let before = Instant::now();
    held.queue(&held.rows, true);
    let after = Instant::now();

    let (_, background) = held.next(before + THIRTY - Duration::from_millis(1));
    assert!(!background, "asked for less than thirty seconds ago");
    let (_, background) = held.next(after + THIRTY);
    assert!(background, "nobody has asked for thirty seconds");
}

/// Only a client asking again makes a lapsed first look go ahead again. A reconcile pass
/// queues for nobody.
#[test]
fn a_new_request_renews_a_first_look_and_a_reconcile_pass_does_not() {
    let held = Held::new();
    held.queue(&held.rows, true);
    held.with(|q| q.wanted.clear()); // as after thirty quiet seconds

    held.queue(&held.rows, false);
    let (taken, background) = held.next(Instant::now());
    assert!(background, "a reconcile pass renewed {taken:?}");

    held.queue(&held.rows, true);
    let (taken, background) = held.next(Instant::now());
    assert!(!background, "a new request did not renew {taken:?}");
}
