//! What the server keeps between calls about removals and looks.
//!
//! # Lock order
//!
//! Take these in this order, and never go back:
//!
//! 1. the registry (`Server::registry`);
//! 2. `served`;
//! 3. `glances`;
//! 4. `failed`;
//! 5. `looks`, the innermost.
//!
//! - A removal's hold on `own` ([`OwnHold`](super::own_looks::OwnHold)) comes before all of
//!   these. The removal takes `kept`, and in `cleanup.remove` the registry, while it has the hold,
//!   and [`OwnLooks::look`] waits for the hold to end with no time limit. So never call `look`
//!   with the registry or any lock named here held: the look would wait for the removal, and the
//!   removal for the lock, for ever.
//! - `settled` comes after the registry and before `looks`: a waiter holds it while it asks the
//!   queue, so it is never taken with `looks` held.
//! - The hub is taken with none of these held: an event goes out after they are released.
//! - `served` is held across the compare and the store that go together, so a look that ends
//!   just as a call gives up waiting is either seen by that call or announced to it.
//! - A batch is stamped ([`read_order`](crate::space_report::read_order)) in the registry hold
//!   that read it. The stamp, not the lock, orders batches (#969, #998).
//! - `kept` is taken with none of the other locks held. Two dry runs keep it while they work:
//!   `worktrees.remove` while force's review runs Git, and `cleanup.remove` while it asks for
//!   space estimates. Any other call that needs `kept`, and a connection that closes, waits.
//!
//! Nothing in this folder runs Git with the registry held. Three functions here do ask whether a
//! repository's volume is there, which reads the disk, while they hold it:
//! `Looker::refresh_shown`, `Server::policies` and `Server::prewarm_looks`. This says nothing about
//! the rest of the server, where other code reads the disk with the registry held.

use std::collections::HashMap;
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;
#[cfg(test)]
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::engines::RemovalEnv;
use super::look::Glance;
use super::look_queue::{Looks, SCAN_WAIT_LIMIT};
use super::own_looks::{OwnLooks, OWN_LOOK_WAIT};
use crate::cleanup::Offered;
use crate::force::ForceReview;
use crate::remove::Confirmation;
use crate::server::look_pace::Lane;

/// What the removal handlers keep between calls.
pub(in crate::server) struct RemovalState {
    pub(super) env: RemovalEnv,
    /// What each dry run showed, by worktree id. A destructive call is made only against
    /// an entry kept here; see the module docs of [`removal`](super).
    pub(super) kept: Mutex<Kept>,
    /// The classifications `worktrees.list` showed lately, by worktree path. See
    /// [`Server::classify_into`](crate::server::Server::classify_into).
    pub(super) glances: Arc<Mutex<HashMap<PathBuf, Glance>>>,
    /// When a look at a worktree last failed (Git did not list it, say), by path. Kept as
    /// long as a good look is, so a worktree nobody can look at is not queued and waited
    /// for again on every call.
    pub(super) failed: Arc<Mutex<HashMap<PathBuf, Instant>>>,
    /// What a list last showed for each worktree, so the worker announces a look only when
    /// it changes what somebody was shown.
    pub(super) served: Arc<Mutex<HashMap<PathBuf, Value>>>,
    /// Looks waiting for, or being made by, the background workers.
    pub(super) looks: Arc<Mutex<Looks>>,
    /// The looks running inside each worktree now, and the removals holding them off.
    pub(super) own: Arc<OwnLooks>,
    /// Where the refreshes of shown looks take turns ([`crate::server::look_pace`]).
    pub(super) lane: Arc<Lane>,
    /// How long a removal waits for them ([`OWN_LOOK_WAIT`]; tests change it).
    pub(super) own_wait: Duration,
    /// How long looks may hold back a space scan ([`SCAN_WAIT_LIMIT`]; tests change it).
    pub(super) scan_limit: Duration,
    /// Times a waiting scan found looks in its way (tests).
    #[cfg(test)]
    pub(super) scan_held: Arc<AtomicUsize>,
    /// Counts finished background looks; waiters sleep on it.
    pub(super) settled: Arc<(Mutex<u64>, Condvar)>,
    /// How long one `worktrees.list` or `repos.list` call waits, in all, for looks that
    /// have never been made. Longer than that, the rows show "not looked at yet" and the
    /// worker's `events.worktreeChanged` fills them in.
    pub(super) wait: Duration,
    /// How long after a failed look the next one is not started (see `failed`).
    pub(super) retry_failed: Duration,
    /// Rows a request has waited for although it had an older look to show (tests).
    #[cfg(test)]
    pub(super) stale_waits: AtomicUsize,
    /// Requests that reached the wait for a look (tests).
    #[cfg(test)]
    pub(super) waits_begun: AtomicUsize,
    /// Worktree rows read from the registry to queue looks (tests).
    #[cfg(test)]
    pub(super) rows_read: AtomicUsize,
    /// Times a caller has locked the registry (tests).
    #[cfg(test)]
    pub(in crate::server) holds: AtomicUsize,
    /// Most rows judged in one registry hold ([`ROWS_PER_HOLD`]; tests change it).
    pub(super) rows_per_hold: usize,
    /// How long a shown look is served without asking for a new one ([`GLANCE_TTL`]).
    pub(super) ttl: Duration,
    /// How old a shown look may be before a request waits for a new one ([`STALE_LOOK`];
    /// tests change both).
    pub(super) stale_after: Duration,
}

impl Default for RemovalState {
    fn default() -> Self {
        Self {
            env: RemovalEnv::default(),
            kept: Mutex::default(),
            glances: Arc::default(),
            failed: Arc::default(),
            served: Arc::default(),
            looks: Arc::default(),
            own: Arc::default(),
            lane: Arc::default(),
            own_wait: OWN_LOOK_WAIT,
            scan_limit: SCAN_WAIT_LIMIT,
            #[cfg(test)]
            scan_held: Arc::default(),
            settled: Arc::default(),
            retry_failed: FAILED_LOOK_RETRY,
            #[cfg(test)]
            stale_waits: AtomicUsize::new(0),
            #[cfg(test)]
            waits_begun: AtomicUsize::new(0),
            #[cfg(test)]
            rows_read: AtomicUsize::new(0),
            #[cfg(test)]
            holds: AtomicUsize::new(0),
            rows_per_hold: ROWS_PER_HOLD,
            ttl: GLANCE_TTL,
            stale_after: STALE_LOOK,
            // Tests drive small repositories and want each first call to be complete, so
            // they wait long; the daemon waits a second (owner bug report 2026-12-08).
            wait: if cfg!(test) {
                Duration::from_secs(30)
            } else {
                FIRST_LOOK_WAIT
            },
        }
    }
}

/// Rows of one repository judged in one registry hold. A list of thousands is read in
/// several short holds, so another call gets the registry in between (#998).
const ROWS_PER_HOLD: usize = 256;

/// How long a call with nothing looked at yet waits for the first looks, in all.
const FIRST_LOOK_WAIT: Duration = Duration::from_secs(1);

/// How long `worktrees.list` reuses a classification. The look reads Git and walks the
/// whole worktree for the idle check, which is far too slow to repeat on every refresh of
/// a screen. Short, so a label is never old news; removal and cleanup never use it.
const GLANCE_TTL: Duration = Duration::from_secs(30);

/// How old a shown look may be before a list call waits, within its one budget, for a new
/// one [design choice, not measured]. Nothing looks again on a timer: a quiet worktree is
/// walked only when somebody asks, so the first answer after a long quiet spell would
/// otherwise be hours old, and a command-line call gets no second one.
const STALE_LOOK: Duration = Duration::from_secs(5 * 60);

/// How long after a look failed the next one is left alone. A failure (Git does not list the
/// path, as for a volume that is not mounted) is kept for this long, so a screen that
/// refreshes at every event does not start a failing Git call each time, and no call
/// waits for one. Short, so a worktree that comes back is looked at soon.
const FAILED_LOOK_RETRY: Duration = Duration::from_secs(10);

/// The reviews a dry run keeps. One entry per worktree and kind (and connection, for force); a
/// new dry run of a worktree replaces its entries, and an entry is used up by the call that
/// uses it.
#[derive(Default)]
pub(super) struct Kept {
    /// `worktrees.remove`: the confirmation of a preview that was removable.
    pub(super) normal: HashMap<String, Confirmation>,
    /// `worktrees.forceRemove`: the review of a preview normal removal would refuse, by the
    /// connection it was shown on.
    pub(super) force: HashMap<(u64, String), ForceReview>,
    /// `cleanup.remove`: the offered entries of a preview that were ready.
    pub(super) offered: HashMap<String, Offered>,
}

impl Kept {
    pub(super) fn forget(&mut self, conn: u64, id: &str) {
        self.normal.remove(id);
        self.force.remove(&(conn, id.to_owned()));
        self.offered.remove(id);
    }
}

impl RemovalState {
    #[cfg(test)]
    pub(in crate::server) fn with_env(env: RemovalEnv) -> Self {
        Self {
            env,
            ..Self::default()
        }
    }

    /// How long a failed look is left alone before the next one (tests).
    #[cfg(test)]
    pub(in crate::server) fn with_failed_retry(mut self, after: Duration) -> Self {
        self.retry_failed = after;
        self
    }

    /// How long a removal waits for the service's own looks to end (tests).
    #[cfg(test)]
    pub(in crate::server) fn with_own_look_wait(mut self, wait: Duration) -> Self {
        self.own_wait = wait;
        self
    }

    /// How long a call waits for looks never made before (tests).
    #[cfg(test)]
    pub(in crate::server) fn with_look_wait(mut self, wait: Duration) -> Self {
        self.wait = wait;
        self
    }

    /// How long looks may hold back a space scan (tests).
    #[cfg(test)]
    pub(in crate::server) fn with_scan_limit(mut self, limit: Duration) -> Self {
        self.scan_limit = limit;
        self
    }

    /// How long a shown look is served, and how old it may be before a request waits for
    /// a new one (tests).
    #[cfg(test)]
    pub(in crate::server) fn with_look_age(mut self, ttl: Duration, stale_after: Duration) -> Self {
        self.ttl = ttl;
        self.stale_after = stale_after;
        self
    }

    /// How many rows one registry hold judges (tests).
    #[cfg(test)]
    pub(in crate::server) fn with_rows_per_hold(mut self, rows: usize) -> Self {
        self.rows_per_hold = rows;
        self
    }
}

#[cfg(test)]
mod own_look_tests {
    use super::*;

    #[test]
    fn a_request_waits_one_second_and_the_ages_are_thirty_seconds_and_five_minutes() {
        assert_eq!(FIRST_LOOK_WAIT, Duration::from_secs(1));
        assert_eq!(GLANCE_TTL, Duration::from_secs(30));
        assert_eq!(STALE_LOOK, Duration::from_secs(5 * 60));
    }

    #[test]
    fn a_removal_or_a_preview_hurries_a_look() {
        let own = Arc::new(OwnLooks::default());
        let (a, b) = (Path::new("/a"), Path::new("/b"));
        assert!(!own.wanted(a));
        let hold = own.hold(&[a.to_path_buf()], Duration::ZERO);
        assert!(own.wanted(a) && !own.wanted(b));
        drop(hold);
        let preview = own.preview();
        assert!(own.wanted(a) && own.wanted(b));
        drop(preview);
        assert!(!own.wanted(a));
    }
}
