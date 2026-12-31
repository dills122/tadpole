//! The table of methods, and the answer to one request line.
//!
//! A line is checked in this order: JSON, a valid request, a notification (which gets no answer
//! and runs nothing), the API version, the method. A method with no handler in the table answers
//! with [`RpcError::not_implemented`], never a made-up success. All 15 have one today.

use serde_json::{json, Value};

use super::call::{Call, Conn, Reply};
use super::error::{ErrorKind, RpcError};
use super::{lock, Server, API_VERSION};

type Handler = fn(&Server, &Call<'_>) -> Result<Reply, RpcError>;

/// All 15 `tadpole/0` methods. Replace `None` (typed not-implemented) with a real
/// handler one method at a time. A test pins this list to `x-methods` in the schema.
pub(super) const HANDLERS: [(&str, Option<Handler>); 15] = [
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
pub(super) fn implemented_methods() -> Vec<&'static str> {
    HANDLERS
        .iter()
        .filter(|(_, h)| h.is_some())
        .map(|(m, _)| *m)
        .collect()
}

/// The lines to send for one request, in order, and a subscription to activate after.
pub struct Outcome {
    pub lines: Vec<String>,
    activate: Option<String>,
}

impl Server {
    /// Handle one request line. A request without an `id` is a notification and gets no
    /// reply. The handler runs in here: it may run Git, change the registry or remove a
    /// worktree. The reply is not sent from here; the transport sends `lines` and then calls
    /// [`Server::activate`].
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
}
