//! The typed errors of the API: their kinds, their codes and the answers built from them.
//!
//! The text of a registry, Git or file error never goes into a reply: it can carry paths and
//! SQL. [`RpcError::registry`] and `repos/membership.rs` write it to the log; the removal
//! methods drop what Git said.

use serde_json::{json, Value};

use crate::registry::RegistryError;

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
    pub(super) const ALL: [ErrorKind; 18] = [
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
    pub(super) fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            details: None,
        }
    }

    pub(super) fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }

    pub(super) fn invalid_params(field: &str, message: impl Into<String>) -> Self {
        Self::new(ErrorKind::InvalidParams, message).with_details(json!({ "field": field }))
    }

    pub(super) fn repo_not_found(repo_id: &str) -> Self {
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

    pub(super) fn registry(e: RegistryError) -> Self {
        // The detail stays out of the reply: it can carry paths and SQL text.
        eprintln!("tadpoled: registry error: {e}");
        Self::new(
            ErrorKind::RegistryUnavailable,
            "The registry is unavailable.",
        )
    }

    pub(super) fn to_response(&self, id: &Value) -> Value {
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
