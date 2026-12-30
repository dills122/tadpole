//! The commands. Each one is a few RPC calls and a rendering; none touches a repository.

use serde_json::Value;

use crate::error::exit;

mod cleanup;
mod doctor;
mod find;
mod manage;
mod release;
mod remove;
mod repo_checks;
mod shim_decline;
mod show;
#[cfg(test)]
mod unfinished_tests;

pub use cleanup::cleanup;
pub use doctor::doctor;
pub(crate) use find::absolute;
pub use manage::{enroll, pause, resume, settings, settings_set};
pub use release::{purge_recorded, release};
pub use remove::remove;
pub use show::{coverage, inventory, space, status};

/// What a command produced: the document for `--json`, the text for people, the exit code.
#[derive(Debug)]
pub struct Output {
    pub json: Value,
    pub text: String,
    pub code: u8,
}

impl Output {
    pub(crate) fn ok(json: Value, text: String) -> Output {
        Output {
            json,
            text,
            code: exit::OK,
        }
    }
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn repos_of(result: &Value) -> Vec<Value> {
    result
        .get("repos")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// One line of the doctor report.
pub(crate) struct Check {
    pub name: &'static str,
    /// `pass`, `warn` or `fail`.
    pub status: &'static str,
    pub detail: String,
}

impl Check {
    pub fn pass(name: &'static str, detail: String) -> Check {
        Check {
            name,
            status: "pass",
            detail,
        }
    }
    pub fn warn(name: &'static str, detail: String) -> Check {
        Check {
            name,
            status: "warn",
            detail,
        }
    }
    pub fn fail(name: &'static str, detail: String) -> Check {
        Check {
            name,
            status: "fail",
            detail,
        }
    }
}
