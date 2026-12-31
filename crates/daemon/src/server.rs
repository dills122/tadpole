//! JSON-RPC 2.0 server over a Unix socket (backlog item 2.2).
//!
//! Speaks `tadpole/0` as pinned by `api/schema.json` and `api/golden/`. Newline-delimited
//! JSON, one message per line. Every request carries a `tadpole` member; any other value
//! is refused with a typed `unsupported_version` error.
//!
//! **Handlers are wired one at a time.** [`HANDLERS`] lists all 15 methods. A method with
//! no real handler yet answers with a typed not-implemented error ([`RpcError::not_implemented`]),
//! never a made-up success. Real handlers: `settings.get`, `settings.set`, `events.subscribe`,
//! and (item 2.2b, in `repos.rs`) `repos.list`, `repos.enroll`, `repos.pause`, `repos.resume`,
//! `repos.remove`, `worktrees.list`, `worktrees.inspect` and `diagnostics.status`, and
//! (item WIRE-1, in `removal.rs`) `worktrees.remove`, `worktrees.forceRemove`,
//! `cleanup.candidates` and `cleanup.remove`. All 15 methods now have a handler.
//!
//! **Events.** `events.subscribe` registers a subscription on the connection. Each
//! notification carries the subscription id and a strictly increasing `seq`. Every
//! connection has a bounded outbound queue: when a slow client lets it fill, events are
//! dropped (their `seq` is consumed, so the client sees a gap) and the next delivery is
//! preceded by `events.resync`, which tells the client to refetch everything.
//!
//! **Socket.** [`bind`] creates the socket in a directory the user owns that is not
//! writable by anyone else, replaces a stale socket but never another kind of file or a
//! live daemon's socket, and sets mode 0600. The caller chooses the path; tests use
//! temporary directories only.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use tadpole_core::git::Git;

use crate::enroll::Enroller;
use crate::registry::Registry;

#[cfg(test)]
mod attention_tests;
mod call;
mod clock;
mod connection;
mod dispatch;
mod error;
mod events;
#[cfg(test)]
mod legacy_names_tests;
mod live;
mod look_pace;
mod removal;
#[cfg(test)]
mod removal_tests;
mod repos;
#[cfg(test)]
mod repos_tests;
mod settings;
mod socket;
#[cfg(test)]
mod testkit;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod waits;

pub use live::LiveConfig;
#[cfg(test)]
pub use removal::RemovalEnv;
pub use socket::{bind, ensure_private_dir};

use call::{id_with_prefix, unknown_keys, Call, Conn, Reply};
use error::{ErrorKind, RpcError};
use events::{Hub, Topic};

/// Wire version string. Must equal `x-version` in `api/schema.json`.
pub const API_VERSION: &str = "tadpole/0";

/// Outbound messages queued per connection before events start being dropped.
const DEFAULT_QUEUE: usize = 256;

// ---------------------------------------------------------------------------
// Server
// ---------------------------------------------------------------------------

/// The daemon's RPC endpoint. Cheap to share: wrap in an `Arc`.
pub struct Server {
    registry: Arc<Mutex<Registry>>,
    enroller: Enroller,
    socket_path: PathBuf,
    started: SystemTime,
    hub: Arc<Mutex<Hub>>,
    /// What the shim spool and the reconcile loop have shown (live.rs).
    observed: Arc<Mutex<live::Observed>>,
    /// The running reconcile loop and spool watcher, once `start_live` has run.
    live: std::sync::OnceLock<live::Live>,
    /// The attention list last published, to tell a change from no change, and the two
    /// facts it needs besides the registry: how the reconcile loop is doing and how much
    /// space is free (repos.rs).
    attention: Arc<repos::Attention>,
    /// Where the read-only dates file for the CLI goes, if anywhere (install_epoch.rs).
    epochs_file: Option<PathBuf>,
    /// How removal and cleanup run, and the reviews they keep (removal/state.rs).
    removal: removal::RemovalState,
    /// Where the space numbers of `worktrees.list` and `worktrees.inspect` come from: the
    /// last known scan, refreshed in the background, never waited for (space_report.rs).
    space: &'static crate::space_report::SpaceReporter,
    next_conn: Mutex<u64>,
    queue: usize,
}

/// Lock, ignoring poison: the data is still the last good state.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Server {
    pub fn new(registry: Registry) -> Self {
        Self::with_queue(registry, DEFAULT_QUEUE)
    }

    /// Like [`Server::new`] with a chosen per-connection queue length, for tests.
    pub fn with_queue(registry: Registry, queue: usize) -> Self {
        Self {
            registry: Arc::new(Mutex::new(registry)),
            enroller: Enroller::new(Git::new()),
            socket_path: PathBuf::from("/"),
            started: SystemTime::now(),
            hub: Arc::new(Mutex::new(Hub::new(queue))),
            observed: Arc::default(),
            live: std::sync::OnceLock::new(),
            attention: Arc::default(),
            epochs_file: None,
            removal: removal::RemovalState::default(),
            space: crate::space_report::shared(),
            next_conn: Mutex::new(1),
            queue,
        }
    }

    /// Read each volume's free bytes from `free` (given the repository's Git directory)
    /// instead of asking the kernel. Tests pass a fake so a volume can be made low.
    #[must_use]
    #[cfg(test)] // Used by tests; the daemon binary asks the kernel.
    pub fn with_free_space(mut self, free: repos::FreeFn) -> Self {
        self.attention = Arc::new(repos::Attention::with_free(free));
        self
    }

    /// Take space numbers from `space` instead of the daemon's shared reporter. Tests pass
    /// one with a fake scanner (leaked, so it is `'static`).
    #[must_use]
    #[cfg(test)] // Used by tests; the daemon binary takes the default.
    pub fn with_space(mut self, space: &'static crate::space_report::SpaceReporter) -> Self {
        self.space = space;
        self
    }

    /// Use `enroller` for enrollment, pause and resume instead of the default (real Git,
    /// real volume probe). Tests pass a scrubbed Git and a fake probe.
    #[must_use]
    #[cfg(test)] // Used by tests; the daemon binary takes the default.
    pub fn with_enroller(mut self, enroller: Enroller) -> Self {
        self.enroller = enroller;
        self
    }

    /// Run the removal engines with `env` instead of the daemon's own (the caller's Git
    /// environment and the real idle detector). Tests pass a scrubbed Git and a fixed
    /// idle answer.
    #[must_use]
    #[cfg(test)] // Used by tests; the daemon binary takes the default.
    pub fn with_removal_env(mut self, env: RemovalEnv) -> Self {
        self.removal = removal::RemovalState::with_env(env);
        self
    }

    /// How long one list call waits for looks never made before (default one second; the
    /// tests' default is long, so small repositories answer completely on the first call).
    #[must_use]
    #[cfg(test)]
    pub fn with_look_wait(mut self, wait: std::time::Duration) -> Self {
        self.removal = std::mem::take(&mut self.removal).with_look_wait(wait);
        self
    }

    /// How long a removal waits for the service's own looks of its worktrees to end
    /// (default three seconds, issue #541).
    #[must_use]
    #[cfg(test)]
    pub fn with_own_look_wait(mut self, wait: std::time::Duration) -> Self {
        self.removal = std::mem::take(&mut self.removal).with_own_look_wait(wait);
        self
    }

    /// How long looks may hold back a space scan (default thirty seconds).
    #[must_use]
    #[cfg(test)]
    pub fn with_scan_limit(mut self, limit: std::time::Duration) -> Self {
        self.removal = std::mem::take(&mut self.removal).with_scan_limit(limit);
        self
    }

    /// How long a shown look is served (default thirty seconds) and how old it may be
    /// before a request waits for a new one (default five minutes).
    #[must_use]
    #[cfg(test)]
    pub fn with_look_age(
        mut self,
        ttl: std::time::Duration,
        stale_after: std::time::Duration,
    ) -> Self {
        self.removal = std::mem::take(&mut self.removal).with_look_age(ttl, stale_after);
        self
    }

    /// How many rows one registry hold judges.
    #[must_use]
    #[cfg(test)]
    pub fn with_rows_per_hold(mut self, rows: usize) -> Self {
        self.removal = std::mem::take(&mut self.removal).with_rows_per_hold(rows);
        self
    }

    /// How long a failed look is left alone before the next one starts (default ten
    /// seconds). Tests that model a failure followed by a retry ask for none.
    #[must_use]
    #[cfg(test)]
    pub fn with_failed_look_retry(mut self, after: std::time::Duration) -> Self {
        self.removal = std::mem::take(&mut self.removal).with_failed_retry(after);
        self
    }

    /// Keep the read-only dates file at `path` up to date (see `install_epoch::export`).
    #[must_use]
    pub fn with_epochs_file(mut self, path: PathBuf) -> Self {
        self.epochs_file = Some(path);
        self
    }

    /// The socket path `diagnostics.status` reports. Must be absolute.
    #[must_use]
    pub fn with_socket_path(mut self, path: PathBuf) -> Self {
        self.socket_path = path;
        self
    }

    fn registry(&self) -> MutexGuard<'_, Registry> {
        #[cfg(test)]
        self.removal
            .holds
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        lock(&self.registry)
    }
}
