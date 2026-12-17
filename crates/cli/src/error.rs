//! One error type for the whole command line, with its exit code and plain-language text.

use serde_json::{json, Value};

/// Process exit codes. Documented in `docs/gates/evidence/2.5.md` and `tadpole --help`.
pub mod exit {
    /// The command did what was asked.
    pub const OK: u8 = 0;
    /// Something unexpected: a protocol failure, a timeout, a local I/O error.
    pub const FAILURE: u8 = 1;
    /// Wrong command line.
    pub const USAGE: u8 = 2;
    /// No daemon is listening. A normal, explained state.
    pub const NOT_RUNNING: u8 = 3;
    /// The daemon understood the request and refused it, for a reason it names.
    pub const REFUSED: u8 = 4;
    /// `doctor` found something that needs a look.
    pub const ATTENTION: u8 = 5;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    /// The command line is wrong.
    Usage(String),
    /// No daemon at the socket. `detail` is the reason, for example "no socket file".
    NotRunning { socket: String, detail: String },
    /// No daemon at the socket, from `pause`: the shim stays active in enrolled repositories.
    NotRunningPause { socket: String, detail: String },
    /// The socket exists but this user may not use it.
    SocketDenied { socket: String },
    /// The daemon answered with a typed error.
    Refused {
        kind: String,
        message: String,
        details: Value,
    },
    /// The daemon accepted the connection but did not reply within the timeout.
    NotAnswering { seconds: u64 },
    /// The daemon answered something unreadable, or closed the connection early.
    Protocol(String),
    /// A local failure, for example the working directory is gone.
    Local(String),
}

impl CliError {
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Usage(_) => exit::USAGE,
            Self::NotRunning { .. } | Self::NotRunningPause { .. } | Self::SocketDenied { .. } => {
                exit::NOT_RUNNING
            }
            Self::Refused { .. } => exit::REFUSED,
            Self::Protocol(_) | Self::NotAnswering { .. } | Self::Local(_) => exit::FAILURE,
        }
    }

    /// Stable machine-readable name, used in `--json` output.
    pub fn kind(&self) -> String {
        match self {
            Self::Usage(_) => "usage".into(),
            Self::NotRunning { .. } => "daemon_not_running".into(),
            Self::NotRunningPause { .. } => "daemon_not_running_pause".into(),
            Self::SocketDenied { .. } => "socket_denied".into(),
            Self::Refused { kind, .. } => kind.clone(),
            // A timeout was a `protocol` error before the dedicated variant; keep the name.
            Self::NotAnswering { .. } | Self::Protocol(_) => "protocol".into(),
            Self::Local(_) => "local".into(),
        }
    }

    /// Plain-language text for people.
    pub fn human(&self) -> String {
        match self {
            Self::Usage(m) => format!("{m}\nRun `tadpole --help` for the commands."),
            Self::NotRunning { socket, detail } => format!(
                "Tadpole is not running ({detail}).\n\
                 Nothing is wrong with your repositories: plain Git keeps working.\n\
                 Start the Tadpole background service with `tadpole service start`, then run this again.\n\
                 Looked for the service at {socket}."
            ),
            Self::NotRunningPause { socket, detail } => format!(
                "Tadpole is not running ({detail}).\n\
                 The shim is still active in enrolled repositories, so `git worktree add` there \
                 still goes through Tadpole.\n\
                 To use plain Git now, run the real Git by its absolute path (the `real git` line \
                 of `tadpole doctor` names it, for example `/usr/bin/git`); `command git` does not \
                 bypass the shim.\n\
                 Start the Tadpole background service with `tadpole service start`, then run this again.\n\
                 Looked for the service at {socket}."
            ),
            Self::SocketDenied { socket } => format!(
                "This account may not use the Tadpole service socket at {socket}.\n\
                 The service belongs to the user who started it; run the command as that user."
            ),
            Self::Refused {
                kind,
                message,
                details,
            } => {
                let mut out = message.clone();
                if let Some(hint) = hint(kind) {
                    out.push('\n');
                    out.push_str(hint);
                }
                if let Some(ids) = details.get("worktree_ids").and_then(Value::as_array) {
                    let ids: Vec<&str> = ids.iter().filter_map(Value::as_str).collect();
                    if !ids.is_empty() {
                        out.push_str(&format!("\nWorktrees involved: {}", ids.join(", ")));
                    }
                }
                out
            }
            Self::NotAnswering { seconds } => format!(
                "The Tadpole service is not answering (no reply within {seconds} seconds).\n\
                 It may be busy with a large repository.\n\
                 Run `tadpole doctor` to check it. If this keeps happening, restart the service with \
                 `tadpole service stop && tadpole service start`."
            ),
            Self::Protocol(m) => format!(
                "The Tadpole service did not answer as expected: {m}.\n\
                 Run `tadpole doctor` to check it."
            ),
            Self::Local(m) => m.clone(),
        }
    }

    /// The `--json` form: one object on standard output, same exit code.
    pub fn json(&self) -> Value {
        let mut error = json!({
            "kind": self.kind(),
            "message": self.human(),
            "exit_code": self.exit_code(),
        });
        if let Self::Refused { details, .. } = self {
            error["details"] = details.clone();
        }
        json!({ "error": error })
    }
}

/// What a person can do about a daemon error kind.
fn hint(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "busy" => "Something is still using a worktree. Close it, then try again.",
        "low_space" => "Free some disk space, then try again.",
        "volume_unavailable" => "Reconnect the volume the repository lives on, then try again.",
        "volume_unsupported" => "Tadpole needs the repository on an APFS volume.",
        "not_a_repository" => "Give a path inside a Git repository.",
        "repo_not_found" => "Run `tadpole inventory` to see the repositories Tadpole knows.",
        "registry_unavailable" => "The service cannot read its registry. Run `tadpole doctor`.",
        "not_implemented" => "This version of the Tadpole service does not support that yet.",
        "unsupported_version" => "The command line and the service speak different protocol versions. Update the older one.",
        "internal_error" => "The service hit an internal error. Run `tadpole doctor`.",
        _ => return None,
    })
}

#[cfg(test)]
pub(crate) fn assert_timeout_message(human: &str) {
    assert!(
        human.contains("The Tadpole service is not answering (no reply within 5 seconds)."),
        "{human}"
    );
    assert!(
        human.contains("It may be busy with a large repository."),
        "{human}"
    );
    assert!(human.contains("`tadpole doctor`"), "{human}");
    assert!(
            human.contains(
                "If this keeps happening, restart the service with `tadpole service stop && tadpole service start`."
            ),
            "{human}"
        );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_are_distinct_per_class() {
        let not_running = CliError::NotRunning {
            socket: "/s".into(),
            detail: "no socket file".into(),
        };
        let refused = CliError::Refused {
            kind: "busy".into(),
            message: "m".into(),
            details: Value::Null,
        };
        assert_eq!(not_running.exit_code(), exit::NOT_RUNNING);
        let pause_not_running = CliError::NotRunningPause {
            socket: "/s".into(),
            detail: "no socket file".into(),
        };
        assert_eq!(pause_not_running.exit_code(), exit::NOT_RUNNING);
        let socket_denied = CliError::SocketDenied {
            socket: "/s".into(),
        };
        assert_eq!(socket_denied.exit_code(), exit::NOT_RUNNING);
        assert_eq!(socket_denied.kind(), "socket_denied");
        let doc = socket_denied.json();
        assert_eq!(doc["error"]["kind"], "socket_denied");
        assert_eq!(doc["error"]["exit_code"], exit::NOT_RUNNING);
        assert_eq!(refused.exit_code(), exit::REFUSED);
        assert_eq!(CliError::Usage("x".into()).exit_code(), exit::USAGE);
        assert_eq!(CliError::Protocol("x".into()).exit_code(), exit::FAILURE);
    }

    #[test]
    fn a_reply_timeout_says_the_service_is_not_answering_and_what_to_do() {
        let e = CliError::NotAnswering { seconds: 5 };
        assert_eq!(e.exit_code(), exit::FAILURE);
        assert_eq!(e.kind(), "protocol");
        let human = e.human();
        assert_timeout_message(&human);
        let doc = e.json();
        assert_eq!(doc["error"]["kind"], "protocol");
        assert_eq!(doc["error"]["exit_code"], exit::FAILURE);
        assert_eq!(doc["error"]["message"], human);
    }
}
