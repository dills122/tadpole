use std::sync::mpsc::SyncSender;

use serde_json::{Map, Value};

use super::error::RpcError;

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// One client connection as the handlers see it.
#[derive(Clone)]
pub struct Conn {
    pub(super) id: u64,
    pub(super) tx: SyncSender<String>,
}

/// What a handler decided: a result, and optionally a subscription to activate once the
/// response has been queued.
pub(super) struct Reply {
    pub(super) result: Value,
    pub(super) activate: Option<String>,
}

impl Reply {
    pub(super) fn ok(result: Value) -> Self {
        Self {
            result,
            activate: None,
        }
    }
}

pub(super) struct Call<'a> {
    pub(super) conn: &'a Conn,
    pub(super) params: &'a Map<String, Value>,
}

// ---------------------------------------------------------------------------
// Validation helpers
// ---------------------------------------------------------------------------

pub(super) fn id_with_prefix(value: &str, prefix: &str) -> bool {
    value
        .strip_prefix(prefix)
        .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric()))
}

pub(super) fn unknown_keys(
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
