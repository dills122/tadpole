//! Fixtures shared by the server's test modules: the request line, the schema-checked call
//! and its two outcomes, the real `Server` on the shared sandbox with a fixed idle answer,
//! and enrollment. Test code only (`#[cfg(test)]` at the `mod` line).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::mpsc::{sync_channel, Receiver};

use serde_json::{json, Value};
use tadpole_core::clone::idle::Idle;

use super::*;
use crate::registry::WorktreeId;
use crate::server::removal::IdleFn;
use crate::testsupport::Sandbox;

pub const DAY: i64 = 86_400;

pub fn req(id: i64, method: &str, params: Value) -> String {
    json!({"jsonrpc": "2.0", "tadpole": API_VERSION, "id": id, "method": method, "params": params})
        .to_string()
}

pub fn schema() -> Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../api/schema.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

/// Send one request and check the reply against the schema: a result must match the
/// method's `result`, an error must be an `ErrorResponse` of a declared kind.
pub fn rpc(server: &Server, method: &str, params: Value) -> Value {
    // One client for the whole test: a force removal needs the connection of its review.
    let (tx, _rx) = sync_channel(1);
    let conn = Conn { id: 0, tx };
    let out = server.handle_line(&conn, &req(1, method, params));
    server.activate(&out);
    assert_eq!(out.lines.len(), 1);
    let reply: Value = serde_json::from_str(&out.lines[0]).unwrap();
    let s = schema();
    let composed = if reply.get("error").is_some() {
        json!({"$schema": "https://json-schema.org/draft/2020-12/schema",
               "$defs": s["$defs"], "allOf": [{"$ref": "#/$defs/ErrorResponse"}]})
    } else {
        json!({"$schema": "https://json-schema.org/draft/2020-12/schema",
               "$defs": s["$defs"], "allOf": [{"$ref": "#/$defs/Response",
               "properties": {"result": s["x-methods"][method]["result"]}}]})
    };
    let v = jsonschema::validator_for(&composed).unwrap();
    let bad: Vec<String> = v
        .iter_errors(&reply)
        .map(|e| format!("{e} at {}", e.instance_path()))
        .collect();
    assert!(bad.is_empty(), "{method}: {bad:?}\n{reply}");
    reply
}

/// The schema-checked result of a call that must succeed.
pub fn ok(server: &Server, method: &str, params: Value) -> Value {
    let reply = rpc(server, method, params);
    assert!(reply.get("error").is_none(), "{method}: {reply}");
    reply["result"].clone()
}

/// The error kind of a call that must fail.
pub fn err_kind(server: &Server, method: &str, params: Value) -> String {
    let reply = rpc(server, method, params);
    reply["error"]["data"]["kind"]
        .as_str()
        .unwrap_or_else(|| panic!("{method} should fail: {reply}"))
        .to_owned()
}

/// A live subscriber to `topics`. Keep the `Conn` alive while the events are expected.
pub fn subscribe(server: &Server, topics: Value) -> (Conn, Receiver<String>) {
    let (conn, rx) = server.connect();
    let out = server.handle_line(
        &conn,
        &req(1, "events.subscribe", json!({"topics": topics})),
    );
    server.activate(&out);
    (conn, rx)
}

pub fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

impl Sandbox {
    /// The real server over the sandbox's registry, with every path supported and an idle
    /// detector that always answers idle. The real one sees the files a test just wrote as
    /// in use, and answers unknown for processes a normal account cannot see.
    pub fn server(&self) -> Server {
        self.server_with_idle(Arc::new(|_, _, _| Idle::Yes))
    }

    /// [`Sandbox::server`] with `main` enrolled by [`enroll`]: the server, the repository id
    /// and its worktree ids by path.
    pub fn enrolled_server(&self, main: &Path) -> (Server, String, BTreeMap<PathBuf, String>) {
        let server = self.server();
        let (repo, ids) = enroll(&server, main);
        (server, repo, ids)
    }

    pub fn server_with_idle(&self, idle: IdleFn) -> Server {
        Server::new(self.registry())
            .with_enroller(self.enroller())
            .with_socket_path(self.root.join("run/t.sock"))
            .with_removal_env(RemovalEnv {
                git_home: Some(self.home()),
                idle: Some(idle),
            })
    }
}

/// Enroll `main`, mark every worktree as quiet for 40 days, and return the repository id
/// and a path-to-id map of its worktrees.
pub fn enroll(server: &Server, main: &Path) -> (String, BTreeMap<PathBuf, String>) {
    let r = ok(server, "repos.enroll", json!({"path": s(main)}));
    let repo = r["repo"]["id"].as_str().unwrap().to_owned();
    let list = ok(server, "worktrees.list", json!({"repo_id": repo}));
    let mut ids = BTreeMap::new();
    for w in list["worktrees"].as_array().unwrap() {
        ids.insert(
            PathBuf::from(w["path"].as_str().unwrap()),
            w["id"].as_str().unwrap().to_owned(),
        );
    }
    let quiet = repos::now_secs() - 40 * DAY;
    let mut reg = server.registry();
    for id in ids.values() {
        reg.set_last_activity(&WorktreeId::new(id.clone()), Some(quiet))
            .unwrap();
    }
    drop(reg);
    (repo, ids)
}
