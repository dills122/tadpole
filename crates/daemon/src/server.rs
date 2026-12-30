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

use std::collections::BTreeSet;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use serde_json::{json, Map, Value};
use tadpole_core::git::Git;
use tadpole_core::types::RepoId;

use crate::enroll::Enroller;
use crate::registry::{Registry, RegistryError, RepoSettingsChange, SettingsChange};

#[cfg(test)]
mod attention_tests;
#[cfg(test)]
mod legacy_names_tests;
mod live;
mod look_pace;
pub use live::LiveConfig;
mod removal;
#[cfg(test)]
pub use removal::RemovalEnv;
#[cfg(test)]
mod removal_tests;
mod repos;
#[cfg(test)]
mod repos_tests;
#[cfg(test)]
mod testkit;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod waits;

/// Wire version string. Must equal `x-version` in `api/schema.json`.
pub const API_VERSION: &str = "tadpole/0";

/// Longest request line accepted, in bytes.
const MAX_LINE: u64 = 1024 * 1024;

/// Outbound messages queued per connection before events start being dropped.
const DEFAULT_QUEUE: usize = 256;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Error kinds of `tadpole/0`, with the JSON-RPC codes `api/schema.json` assigns.
/// A test compares this table with `x-errors` so the two cannot drift.
// Not every kind is produced yet; later handlers use the rest.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    ParseError,
    InvalidRequest,
    MethodNotFound,
    InvalidParams,
    InternalError,
    UnsupportedVersion,
    RegistryUnavailable,
    RepoNotFound,
    WorktreeNotFound,
    NotARepository,
    VolumeUnsupported,
    VolumeUnavailable,
    Busy,
    LowSpace,
    Protected,
    Changed,
    ConfirmationMismatch,
    NotImplemented,
}

impl ErrorKind {
    /// Every kind, for tests.
    #[cfg(test)]
    const ALL: [ErrorKind; 18] = [
        ErrorKind::ParseError,
        ErrorKind::InvalidRequest,
        ErrorKind::MethodNotFound,
        ErrorKind::InvalidParams,
        ErrorKind::InternalError,
        ErrorKind::UnsupportedVersion,
        ErrorKind::RegistryUnavailable,
        ErrorKind::RepoNotFound,
        ErrorKind::WorktreeNotFound,
        ErrorKind::NotARepository,
        ErrorKind::VolumeUnsupported,
        ErrorKind::VolumeUnavailable,
        ErrorKind::Busy,
        ErrorKind::LowSpace,
        ErrorKind::Protected,
        ErrorKind::Changed,
        ErrorKind::ConfirmationMismatch,
        ErrorKind::NotImplemented,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::ParseError => "parse_error",
            Self::InvalidRequest => "invalid_request",
            Self::MethodNotFound => "method_not_found",
            Self::InvalidParams => "invalid_params",
            Self::InternalError => "internal_error",
            Self::UnsupportedVersion => "unsupported_version",
            Self::RegistryUnavailable => "registry_unavailable",
            Self::RepoNotFound => "repo_not_found",
            Self::WorktreeNotFound => "worktree_not_found",
            Self::NotARepository => "not_a_repository",
            Self::VolumeUnsupported => "volume_unsupported",
            Self::VolumeUnavailable => "volume_unavailable",
            Self::Busy => "busy",
            Self::LowSpace => "low_space",
            Self::Protected => "protected",
            Self::Changed => "changed",
            Self::ConfirmationMismatch => "confirmation_mismatch",
            Self::NotImplemented => "not_implemented",
        }
    }

    pub fn code(self) -> i64 {
        match self {
            Self::ParseError => -32700,
            Self::InvalidRequest => -32600,
            Self::MethodNotFound => -32601,
            Self::InvalidParams => -32602,
            Self::InternalError => -32603,
            Self::UnsupportedVersion => -32001,
            Self::RegistryUnavailable => -32002,
            Self::RepoNotFound => -32003,
            Self::WorktreeNotFound => -32004,
            Self::NotARepository => -32005,
            Self::VolumeUnsupported => -32006,
            Self::VolumeUnavailable => -32007,
            Self::Busy => -32008,
            Self::LowSpace => -32009,
            Self::Protected => -32010,
            Self::Changed => -32011,
            Self::ConfirmationMismatch => -32012,
            Self::NotImplemented => -32013,
        }
    }
}

/// A typed error answer. `details` follows the `ErrorDetails` definition in the schema.
#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    pub kind: ErrorKind,
    pub message: String,
    pub details: Option<Value>,
}

impl RpcError {
    fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            details: None,
        }
    }

    fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }

    fn invalid_params(field: &str, message: impl Into<String>) -> Self {
        Self::new(ErrorKind::InvalidParams, message).with_details(json!({ "field": field }))
    }

    fn repo_not_found(repo_id: &str) -> Self {
        Self::new(ErrorKind::RepoNotFound, "The repository id is unknown.")
            .with_details(json!({ "repo_id": repo_id, "field": "repo_id" }))
    }

    /// The method is part of `tadpole/0` but has no real handler yet. A typed error,
    /// never a success, and not `method_not_found`, which would say the method does not
    /// exist.
    pub fn not_implemented(method: &str) -> Self {
        Self::new(
            ErrorKind::NotImplemented,
            format!("Method {method} is not implemented yet."),
        )
    }

    fn registry(e: RegistryError) -> Self {
        // The detail stays out of the reply: it can carry paths and SQL text.
        eprintln!("tadpoled: registry error: {e}");
        Self::new(
            ErrorKind::RegistryUnavailable,
            "The registry is unavailable.",
        )
    }

    fn to_response(&self, id: &Value) -> Value {
        let mut data = json!({ "kind": self.kind.name() });
        if let Some(d) = &self.details {
            data["details"] = d.clone();
        }
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": self.kind.code(), "message": self.message, "data": data },
        })
    }
}

impl From<RegistryError> for RpcError {
    fn from(e: RegistryError) -> Self {
        Self::registry(e)
    }
}

// ---------------------------------------------------------------------------
// Topics and the subscription hub
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Topic {
    Repos,
    Worktrees,
    Attention,
    Settings,
}

impl Topic {
    fn parse(s: &str) -> Option<Topic> {
        Some(match s {
            "repos" => Topic::Repos,
            "worktrees" => Topic::Worktrees,
            "attention" => Topic::Attention,
            "settings" => Topic::Settings,
            _ => return None,
        })
    }
}

struct Subscription {
    id: String,
    conn: u64,
    topics: BTreeSet<Topic>,
    tx: SyncSender<String>,
    /// Last `seq` used. Dropped events still consume one.
    seq: u64,
    /// Events fired before the subscribe response was queued, held back so the response
    /// always arrives first. `None` once active.
    held: Option<Vec<String>>,
    /// Events were dropped since the last resync.
    dropped: bool,
}

struct Hub {
    subs: Vec<Subscription>,
    next_sub: u64,
    queue: usize,
}

impl Hub {
    /// Whether an active subscription listens to `topic`.
    fn listens(&self, topic: Topic) -> bool {
        self.subs
            .iter()
            .any(|s| s.held.is_none() && s.topics.contains(&topic))
    }

    fn new(queue: usize) -> Self {
        Self {
            subs: Vec::new(),
            next_sub: 1,
            queue,
        }
    }

    fn notification(method: &str, sub: &str, seq: u64, fields: &Value) -> String {
        let mut params = json!({ "subscription_id": sub, "seq": seq });
        if let Some(extra) = fields.as_object() {
            for (k, v) in extra {
                params[k] = v.clone();
            }
        }
        json!({ "jsonrpc": "2.0", "method": method, "params": params }).to_string()
    }

    fn publish(&mut self, topic: Topic, method: &str, fields: &Value) {
        let queue = self.queue;
        self.subs.retain_mut(|sub| {
            if !sub.topics.contains(&topic) {
                return true;
            }
            if let Some(held) = &mut sub.held {
                sub.seq += 1;
                if held.len() < queue {
                    held.push(Self::notification(method, &sub.id, sub.seq, fields));
                } else {
                    sub.dropped = true;
                }
                return true;
            }
            // When events were lost, a resync goes first, then the current event. A resync
            // that cannot be queued yet does not use up a seq.
            if sub.dropped {
                let seq = sub.seq + 1;
                let resync = json!({
                    "jsonrpc": "2.0",
                    "method": "events.resync",
                    "params": { "subscription_id": sub.id, "seq": seq,
                                "reason": "events_dropped" },
                });
                match sub.tx.try_send(resync.to_string()) {
                    Ok(()) => {
                        sub.seq = seq;
                        sub.dropped = false;
                    }
                    Err(TrySendError::Full(_)) => {
                        sub.seq += 1; // this event is lost; its seq leaves a gap
                        return true;
                    }
                    Err(TrySendError::Disconnected(_)) => return false,
                }
            }
            sub.seq += 1;
            let msg = Self::notification(method, &sub.id, sub.seq, fields);
            match sub.tx.try_send(msg) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => sub.dropped = true,
                Err(TrySendError::Disconnected(_)) => return false,
            }
            true
        });
    }

    /// Flush what was held while the subscribe response was being queued.
    fn activate(&mut self, id: &str) {
        let Some(sub) = self.subs.iter_mut().find(|s| s.id == id) else {
            return;
        };
        for msg in sub.held.take().unwrap_or_default() {
            if let Err(TrySendError::Full(_)) = sub.tx.try_send(msg) {
                sub.dropped = true;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// One client connection as the handlers see it.
#[derive(Clone)]
pub struct Conn {
    id: u64,
    tx: SyncSender<String>,
}

/// What a handler decided: a result, and optionally a subscription to activate once the
/// response has been queued.
struct Reply {
    result: Value,
    activate: Option<String>,
}

impl Reply {
    fn ok(result: Value) -> Self {
        Self {
            result,
            activate: None,
        }
    }
}

struct Call<'a> {
    conn: &'a Conn,
    params: &'a Map<String, Value>,
}

type Handler = fn(&Server, &Call<'_>) -> Result<Reply, RpcError>;

/// All 15 `tadpole/0` methods. Replace `None` (typed not-implemented) with a real
/// handler one method at a time. A test pins this list to `x-methods` in the schema.
const HANDLERS: [(&str, Option<Handler>); 15] = [
    ("repos.list", Some(Server::repos_list)),
    ("repos.enroll", Some(Server::repos_enroll)),
    ("repos.pause", Some(Server::repos_pause)),
    ("repos.resume", Some(Server::repos_resume)),
    ("repos.remove", Some(Server::repos_remove)),
    ("worktrees.list", Some(Server::worktrees_list)),
    ("worktrees.inspect", Some(Server::worktrees_inspect)),
    ("worktrees.remove", Some(Server::worktrees_remove)),
    (
        "worktrees.forceRemove",
        Some(Server::worktrees_force_remove),
    ),
    ("cleanup.candidates", Some(Server::cleanup_candidates)),
    ("cleanup.remove", Some(Server::cleanup_remove)),
    ("settings.get", Some(Server::settings_get)),
    ("settings.set", Some(Server::settings_set)),
    ("diagnostics.status", Some(Server::diagnostics_status)),
    ("events.subscribe", Some(Server::events_subscribe)),
];

/// Methods that have a real handler.
#[cfg(test)]
fn implemented_methods() -> Vec<&'static str> {
    HANDLERS
        .iter()
        .filter(|(_, h)| h.is_some())
        .map(|(m, _)| *m)
        .collect()
}

// ---------------------------------------------------------------------------
// Validation helpers
// ---------------------------------------------------------------------------

fn id_with_prefix(value: &str, prefix: &str) -> bool {
    value
        .strip_prefix(prefix)
        .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric()))
}

fn unknown_keys(
    obj: &Map<String, Value>,
    allowed: &[&str],
    field_prefix: &str,
) -> Result<(), RpcError> {
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(RpcError::invalid_params(
                &format!("{field_prefix}{key}"),
                "Unknown parameter.",
            ));
        }
    }
    Ok(())
}

fn positive_int(v: &Value, field: &str, what: &str) -> Result<i64, RpcError> {
    match v.as_i64() {
        Some(n) if n >= 1 => Ok(n),
        Some(_) => Err(RpcError::invalid_params(
            field,
            format!("{what} must be at least 1."),
        )),
        None => Err(RpcError::invalid_params(
            field,
            format!("{what} must be an integer."),
        )),
    }
}

fn exact_bool_object(v: &Value, field: &str, keys: &[&str]) -> Result<(), RpcError> {
    let obj = v
        .as_object()
        .ok_or_else(|| RpcError::invalid_params(field, "Must be an object."))?;
    unknown_keys(obj, keys, &format!("{field}."))?;
    for key in keys {
        if !obj.get(*key).is_some_and(Value::is_boolean) {
            return Err(RpcError::invalid_params(
                &format!("{field}.{key}"),
                "Must be true or false.",
            ));
        }
    }
    Ok(())
}

fn validate_low_space(v: &Value) -> Result<(), RpcError> {
    let field = "app.low_space";
    let obj = v
        .as_object()
        .ok_or_else(|| RpcError::invalid_params(field, "Must be an object."))?;
    unknown_keys(obj, &["mode", "volume_minimums"], "app.low_space.")?;
    if !matches!(
        obj.get("mode").and_then(Value::as_str),
        Some("warn" | "decline")
    ) {
        return Err(RpcError::invalid_params(
            "app.low_space.mode",
            "Mode must be warn or decline.",
        ));
    }
    let mins = obj
        .get("volume_minimums")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            RpcError::invalid_params("app.low_space.volume_minimums", "Must be a list.")
        })?;
    for m in mins {
        let ok = m.as_object().is_some_and(|o| {
            o.len() == 2
                && o.get("volume_id")
                    .and_then(Value::as_str)
                    .is_some_and(|s| id_with_prefix(s, "vol_"))
                && o.get("minimum_free_bytes").is_some_and(Value::is_u64)
        });
        if !ok {
            return Err(RpcError::invalid_params(
                "app.low_space.volume_minimums",
                "Each entry needs a volume_id and a whole minimum_free_bytes.",
            ));
        }
    }
    Ok(())
}

/// Validate the `app` patch and return its present fields.
fn validate_app_patch(v: &Value) -> Result<Vec<(&'static str, Value)>, RpcError> {
    let obj = v
        .as_object()
        .ok_or_else(|| RpcError::invalid_params("app", "Must be an object."))?;
    unknown_keys(
        obj,
        &[
            "inactivity_days",
            "launch_at_login",
            "notifications",
            "low_space",
        ],
        "app.",
    )?;
    let mut out = Vec::new();
    if let Some(v) = obj.get("inactivity_days") {
        positive_int(v, "app.inactivity_days", "inactivity_days")?;
        out.push(("inactivity_days", v.clone()));
    }
    if let Some(v) = obj.get("launch_at_login") {
        if !v.is_boolean() {
            return Err(RpcError::invalid_params(
                "app.launch_at_login",
                "Must be true or false.",
            ));
        }
        out.push(("launch_at_login", v.clone()));
    }
    if let Some(v) = obj.get("notifications") {
        exact_bool_object(v, "app.notifications", &["attention", "cleanup"])?;
        out.push(("notifications", v.clone()));
    }
    if let Some(v) = obj.get("low_space") {
        validate_low_space(v)?;
        out.push(("low_space", v.clone()));
    }
    Ok(out)
}

/// A per-repository change: `Some(None)` clears the override, `Some(Some(v))` sets it.
struct RepoPatch {
    repo_id: String,
    inactivity_days: Option<Option<Value>>,
    merge_target: Option<Option<Value>>,
}

fn validate_repo_patch(v: &Value) -> Result<RepoPatch, RpcError> {
    let obj = v
        .as_object()
        .ok_or_else(|| RpcError::invalid_params("repo_override", "Must be an object."))?;
    unknown_keys(
        obj,
        &["repo_id", "inactivity_days", "merge_target"],
        "repo_override.",
    )?;
    let repo_id = obj
        .get("repo_id")
        .and_then(Value::as_str)
        .filter(|s| id_with_prefix(s, "repo_"))
        .ok_or_else(|| RpcError::invalid_params("repo_override.repo_id", "Needs a repo id."))?
        .to_owned();
    let inactivity_days = match obj.get("inactivity_days") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(v) => {
            positive_int(v, "repo_override.inactivity_days", "inactivity_days")?;
            Some(Some(v.clone()))
        }
    };
    let merge_target = match obj.get("merge_target") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(v) if v.as_str().is_some_and(|s| !s.is_empty()) => Some(Some(v.clone())),
        Some(_) => {
            return Err(RpcError::invalid_params(
                "repo_override.merge_target",
                "Must be a non-empty string or null.",
            ))
        }
    };
    Ok(RepoPatch {
        repo_id,
        inactivity_days,
        merge_target,
    })
}

// ---------------------------------------------------------------------------
// Settings defaults
// ---------------------------------------------------------------------------

/// App settings and their defaults. Inactivity 14 days (was 30 [S49]; owner decision 2026-12-08, #166) and low-space `warn` [S43]
/// are owner decisions. `launch_at_login` defaults to off so the daemon never creates a
/// login item on its own. Notification defaults follow the golden files.
fn app_defaults() -> [(&'static str, Value); 4] {
    [
        ("inactivity_days", json!(14)),
        ("launch_at_login", json!(false)),
        (
            "notifications",
            json!({"attention": true, "cleanup": false}),
        ),
        ("low_space", json!({"mode": "warn", "volume_minimums": []})),
    ]
}

fn app_settings_value(reg: &Registry) -> Result<Value, RpcError> {
    let mut app = Map::new();
    for (key, default) in app_defaults() {
        let value = reg.app_setting(key)?.unwrap_or(default);
        app.insert(key.to_owned(), value);
    }
    Ok(Value::Object(app))
}

fn repo_overrides_value(reg: &Registry) -> Result<Value, RpcError> {
    let mut out = Vec::new();
    for repo in reg.repos()? {
        let settings = reg.repo_settings(&repo.id)?;
        let inactivity = settings.get("inactivity_days");
        let merge = settings.get("merge_target");
        if inactivity.is_none() && merge.is_none() {
            continue;
        }
        out.push(json!({
            "repo_id": repo.id.as_str(),
            "inactivity_days": inactivity.cloned().unwrap_or(Value::Null),
            "merge_target": merge.cloned().unwrap_or(Value::Null),
        }));
    }
    Ok(Value::Array(out))
}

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

/// The lines to send for one request, in order, and a subscription to activate after.
pub struct Outcome {
    pub lines: Vec<String>,
    activate: Option<String>,
}

/// The calls that only read and never start a subscription. Their requests on one
/// connection run side by side (see `Server::start_concurrent_read`); every other method
/// is answered in the order it was asked.
const CONCURRENT_READS: [&str; 6] = [
    "repos.list",
    "worktrees.list",
    "worktrees.inspect",
    "cleanup.candidates",
    "settings.get",
    "diagnostics.status",
];

/// Most read-only requests of one connection answered at the same time.
const MAX_CONCURRENT_READS: usize = 8;

fn is_concurrent_read(line: &str) -> bool {
    serde_json::from_str::<Value>(line)
        .ok()
        .and_then(|v| {
            v.get("method")?
                .as_str()
                .map(|m| CONCURRENT_READS.contains(&m))
        })
        .unwrap_or(false)
}

/// Counts a running read-only request down when its thread ends, however it ends.
struct CountDown(Arc<AtomicUsize>);

impl Drop for CountDown {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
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

    /// Register a connection. Returns its handle and the receiving end of its outbound
    /// queue; the transport writes what comes out of it.
    pub fn connect(&self) -> (Conn, Receiver<String>) {
        let (tx, rx) = sync_channel(self.queue);
        let mut next = lock(&self.next_conn);
        let id = *next;
        *next += 1;
        (Conn { id, tx }, rx)
    }

    /// Forget a connection's subscriptions, and what it was shown.
    pub fn disconnect(&self, conn: &Conn) {
        lock(&self.hub).subs.retain(|s| s.conn != conn.id);
        self.forget_reviews(conn);
    }

    /// Handle one request line. A request without an `id` is a notification and gets no
    /// reply. Does no I/O; the transport sends `lines` and then calls [`Server::activate`].
    pub fn handle_line(&self, conn: &Conn, line: &str) -> Outcome {
        let none = |lines| Outcome {
            lines,
            activate: None,
        };
        let err = |e: RpcError, id: &Value| none(vec![e.to_response(id).to_string()]);

        let Ok(msg) = serde_json::from_str::<Value>(line) else {
            return err(
                RpcError::new(ErrorKind::ParseError, "Invalid JSON."),
                &Value::Null,
            );
        };
        let id = msg.get("id").cloned();
        let id_ok = match &id {
            None => true,
            Some(Value::String(s)) => !s.is_empty(),
            Some(Value::Number(n)) => n.is_i64() || n.is_u64(),
            Some(_) => false,
        };
        let method = msg.get("method").and_then(Value::as_str);
        let params = msg.get("params").and_then(Value::as_object);
        let (Some(method), Some(params), true, true) = (
            method,
            params,
            msg.get("jsonrpc") == Some(&json!("2.0")),
            id_ok,
        ) else {
            // An invalid request has no usable id to echo, except a valid one we can read.
            let echo = id.filter(|_| id_ok).unwrap_or(Value::Null);
            return err(
                RpcError::new(ErrorKind::InvalidRequest, "Not a JSON-RPC 2.0 request."),
                &echo,
            );
        };
        let Some(id) = id else {
            return none(Vec::new());
        };

        if msg.get("tadpole") != Some(&json!(API_VERSION)) {
            let requested = msg
                .get("tadpole")
                .filter(|v| v.is_string())
                .cloned()
                .unwrap_or(Value::Null);
            return err(
                RpcError::new(ErrorKind::UnsupportedVersion, "Unsupported API version.")
                    .with_details(json!({ "supported": [API_VERSION], "requested": requested })),
                &id,
            );
        }
        let Some((_, handler)) = HANDLERS.iter().find(|(m, _)| *m == method) else {
            return err(
                RpcError::new(ErrorKind::MethodNotFound, "Unknown method."),
                &id,
            );
        };
        let call = Call { conn, params };
        let result = match handler {
            Some(h) => h(self, &call),
            None => Err(RpcError::not_implemented(method)),
        };
        match result {
            Ok(reply) => Outcome {
                lines: vec![json!({"jsonrpc": "2.0", "id": id, "result": reply.result}).to_string()],
                activate: reply.activate,
            },
            Err(e) => err(e, &id),
        }
    }

    /// Start delivering events to a subscription whose response is now queued.
    pub fn activate(&self, outcome: &Outcome) {
        if let Some(id) = &outcome.activate {
            lock(&self.hub).activate(id);
        }
    }

    fn registry(&self) -> MutexGuard<'_, Registry> {
        #[cfg(test)]
        self.removal
            .holds
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        lock(&self.registry)
    }

    // ---- settings.get -------------------------------------------------------

    fn settings_get(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &["repo_id"], "")?;
        let repo_id = match call.params.get("repo_id") {
            None => None,
            Some(Value::String(s)) if id_with_prefix(s, "repo_") => Some(s.clone()),
            Some(_) => return Err(RpcError::invalid_params("repo_id", "Needs a repo id.")),
        };
        let reg = self.registry();
        let app = app_settings_value(&reg)?;
        let overrides = repo_overrides_value(&reg)?;
        let (days_override, merge_override) = match &repo_id {
            None => (Value::Null, Value::Null),
            Some(id) => {
                let id = RepoId::new(id.clone());
                if reg.repo(&id)?.is_none() {
                    return Err(RpcError::repo_not_found(id.as_str()));
                }
                let s = reg.repo_settings(&id)?;
                (
                    s.get("inactivity_days").cloned().unwrap_or(Value::Null),
                    s.get("merge_target").cloned().unwrap_or(Value::Null),
                )
            }
        };
        let app_days = app["inactivity_days"].clone();
        let effective_days = if days_override.is_null() {
            app_days.clone()
        } else {
            days_override.clone()
        };
        Ok(Reply::ok(json!({
            "app": app,
            "repo_overrides": overrides,
            "repo_id": repo_id,
            "resolved": {
                "inactivity_days": {
                    "effective": effective_days,
                    "app_default": app_days,
                    "repo_override": days_override,
                },
                // Only a repository override is reported here. When there is none, the
                // classifier (item 4.3) detects Git's own default per look; that
                // detected target is not part of this reply.
                "merge_target": {
                    "effective": merge_override,
                    "app_default": Value::Null,
                    "repo_override": merge_override,
                },
            },
        })))
    }

    // ---- settings.set -------------------------------------------------------

    fn settings_set(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &["app", "repo_override"], "")?;
        if call.params.is_empty() {
            return Err(RpcError::invalid_params(
                "params",
                "Give app, repo_override or both.",
            ));
        }
        // Validate everything before writing anything.
        let app_patch = call.params.get("app").map(validate_app_patch).transpose()?;
        let repo_patch = call
            .params
            .get("repo_override")
            .map(validate_repo_patch)
            .transpose()?;

        let app_fields = app_patch.unwrap_or_default();
        let repo_changes = repo_patch.as_ref().map(|p| {
            let mut changes = Vec::new();
            for (key, change) in [
                ("inactivity_days", &p.inactivity_days),
                ("merge_target", &p.merge_target),
            ] {
                if let Some(change) = change {
                    changes.push((key.to_owned(), change.clone()));
                }
            }
            RepoSettingsChange {
                repo: RepoId::new(p.repo_id.clone()),
                changes,
            }
        });

        let mut events = Vec::new();
        if !app_fields.is_empty() {
            events.push(json!({"scope": "app", "repo_id": Value::Null}));
        }
        if let Some(r) = repo_changes.as_ref().filter(|r| !r.changes.is_empty()) {
            events.push(json!({"scope": "repo", "repo_id": r.repo.as_str()}));
        }
        let change = SettingsChange {
            app: app_fields
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v))
                .collect(),
            repo: repo_changes,
        };

        // One transaction: the app and repository parts land together or not at all.
        let (result, judged_under) = {
            let mut reg = self.registry();
            let judged_under = Self::policies(&reg);
            match reg.apply_settings(&change) {
                Ok(()) => {}
                Err(RegistryError::NotFound(_)) => {
                    let id = change.repo.as_ref().map_or("", |r| r.repo.as_str());
                    return Err(RpcError::repo_not_found(id));
                }
                Err(e) => return Err(e.into()),
            }
            let result = json!({
                "app": app_settings_value(&reg)?,
                "repo_overrides": repo_overrides_value(&reg)?,
            });
            (result, judged_under)
        };
        // Publish after the registry lock is released.
        {
            let mut hub = lock(&self.hub);
            for fields in &events {
                hub.publish(Topic::Settings, "events.settingsChanged", fields);
            }
        }
        // Kept looks made under the old period or target no longer answer.
        self.announce_rejudged(&judged_under);
        // A new minimum can make a volume low (or not low) at once. Hub lock released.
        if change.app.iter().any(|(k, _)| k == "low_space") {
            self.refresh_attention();
        }
        Ok(Reply::ok(result))
    }

    // ---- events.subscribe ---------------------------------------------------

    fn events_subscribe(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &["topics"], "")?;
        let list = call
            .params
            .get("topics")
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty())
            .ok_or_else(|| RpcError::invalid_params("topics", "Give at least one topic."))?;
        let mut topics = BTreeSet::new();
        for t in list {
            let topic = t
                .as_str()
                .and_then(Topic::parse)
                .ok_or_else(|| RpcError::invalid_params("topics", "Unknown topic."))?;
            if !topics.insert(topic) {
                return Err(RpcError::invalid_params("topics", "Topics must be unique."));
            }
        }
        let mut hub = lock(&self.hub);
        let id = format!("sub_{:x}", hub.next_sub);
        hub.next_sub += 1;
        hub.subs.push(Subscription {
            id: id.clone(),
            conn: call.conn.id,
            topics,
            tx: call.conn.tx.clone(),
            seq: 0,
            held: Some(Vec::new()),
            dropped: false,
        });
        Ok(Reply {
            result: json!({ "subscription_id": id, "topics": list, "seq": 0 }),
            activate: Some(id),
        })
    }

    // ---- transport ------------------------------------------------------------

    fn serve_connection(self: &Arc<Self>, stream: UnixStream) {
        let Ok(write_half) = stream.try_clone() else {
            return;
        };
        let (conn, rx) = self.connect();
        let writer = std::thread::spawn(move || {
            let mut out = write_half;
            for line in rx {
                if writeln!(out, "{line}").is_err() {
                    break;
                }
            }
        });
        let mut reader = BufReader::new(stream);
        let in_flight = Arc::new(AtomicUsize::new(0));
        loop {
            // Read up to the limit plus the newline and one more byte, so a line of
            // exactly MAX_LINE bytes is accepted and a longer one is detected.
            let mut buf = Vec::new();
            let n = match reader
                .by_ref()
                .take(MAX_LINE + 2)
                .read_until(b'\n', &mut buf)
            {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            let complete = buf.ends_with(b"\n");
            if complete {
                buf.pop();
            }
            if buf.len() as u64 > MAX_LINE || (!complete && n as u64 == MAX_LINE + 2) {
                let e = RpcError::new(ErrorKind::InvalidRequest, "The request is too large.");
                let _ = conn.tx.send(e.to_response(&Value::Null).to_string());
                break;
            }
            let Ok(text) = String::from_utf8(buf) else {
                let e = RpcError::new(ErrorKind::ParseError, "Invalid JSON.");
                if conn
                    .tx
                    .send(e.to_response(&Value::Null).to_string())
                    .is_err()
                {
                    break;
                }
                continue;
            };
            let line = text.trim_end_matches('\r');
            if line.trim().is_empty() {
                continue;
            }
            if is_concurrent_read(line) && self.start_concurrent_read(&conn, line, &in_flight) {
                continue;
            }
            let outcome = self.handle_line(&conn, line);
            for out in &outcome.lines {
                if conn.tx.send(out.clone()).is_err() {
                    break;
                }
            }
            self.activate(&outcome);
        }
        self.disconnect(&conn);
        drop(conn);
        let _ = writer.join();
    }

    /// Answer a read-only request on its own thread, so a slow one (a list waiting for its
    /// first looks) does not hold up the calls queued behind it on the same connection.
    /// Replies carry the request's id and may come in any order. Returns false, and the
    /// caller answers in line, when this connection already has [`MAX_CONCURRENT_READS`]
    /// running or no thread could be started.
    fn start_concurrent_read(
        self: &Arc<Self>,
        conn: &Conn,
        line: &str,
        in_flight: &Arc<AtomicUsize>,
    ) -> bool {
        if in_flight.fetch_add(1, Ordering::SeqCst) >= MAX_CONCURRENT_READS {
            in_flight.fetch_sub(1, Ordering::SeqCst);
            return false;
        }
        let (server, conn, line, count) = (
            Arc::clone(self),
            conn.clone(),
            line.to_owned(),
            Arc::clone(in_flight),
        );
        let spawned = std::thread::Builder::new()
            .name("tadpole-read".into())
            .spawn(move || {
                let _done = CountDown(count);
                for out in server.handle_line(&conn, &line).lines {
                    if conn.tx.send(out).is_err() {
                        break;
                    }
                }
            });
        if spawned.is_err() {
            in_flight.fetch_sub(1, Ordering::SeqCst);
        }
        spawned.is_ok()
    }

    /// Accept connections until the listener fails. One thread per connection.
    pub fn serve(self: Arc<Self>, listener: UnixListener) {
        for stream in listener.incoming().flatten() {
            let server = Arc::clone(&self);
            std::thread::spawn(move || server.serve_connection(stream));
        }
    }
}

// ---------------------------------------------------------------------------
// Socket
// ---------------------------------------------------------------------------

fn geteuid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// Make sure `dir` exists and is private to this user.
///
/// Missing directories, including missing parents, are created with mode 0700. An
/// existing directory must be owned by the current user and not writable by group or
/// others, otherwise this fails with `PermissionDenied`. The daemon uses it for the
/// socket directory and the registry database directory, so neither is ever created with
/// the process umask.
pub fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    if !dir.exists() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let meta = std::fs::metadata(dir)?;
    if meta.uid() != geteuid() || meta.mode() & 0o022 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "directory must be owned by the user and not writable by others",
        ));
    }
    Ok(())
}

/// Create the listening socket at `socket`.
///
/// The parent directory is prepared with [`ensure_private_dir`]. A socket file that
/// refuses connections is stale and replaced; one something answers on fails with
/// `AddrInUse`; any other kind of file fails with `AlreadyExists` and is never touched.
/// Any other connect error (for example a busy daemon) is returned, not treated as stale.
/// The socket gets mode 0600.
pub fn bind(socket: &Path) -> io::Result<UnixListener> {
    let parent = socket
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "socket path has no directory")
        })?;
    ensure_private_dir(parent)?;
    match std::fs::symlink_metadata(socket) {
        Ok(m) if m.file_type().is_socket() => match UnixStream::connect(socket) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    "another daemon is already listening",
                ))
            }
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
                std::fs::remove_file(socket)?;
            }
            Err(e) => return Err(e),
        },
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "path exists and is not a socket",
            ))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let listener = UnixListener::bind(socket)?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}
