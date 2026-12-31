//! Server tests. Sockets and databases live in temp directories only.

use super::*;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::Duration;
use tadpole_core::types::{BackendId, RepoId, VolumeId};

use crate::registry::{Availability, Management, RepoRecord};

use super::connection::MAX_LINE;
use super::dispatch::{implemented_methods, Outcome, HANDLERS};
use super::testkit::{req, schema};

// ---- helpers --------------------------------------------------------------

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../api/golden")
}

fn validator(root: &Value, sub: Value) -> jsonschema::Validator {
    let composed = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$defs": root["$defs"],
        "allOf": [sub],
    });
    jsonschema::validator_for(&composed).expect("schema compiles")
}

fn problems(root: &Value, sub: Value, msg: &Value) -> Vec<String> {
    validator(root, sub)
        .iter_errors(msg)
        .map(|e| format!("{e} at {}", e.instance_path()))
        .collect()
}

fn repo(id: &str, common: &str) -> RepoRecord {
    RepoRecord {
        id: RepoId::new(id),
        display_name: "r".into(),
        common_dir: PathBuf::from(common),
        primary_path: PathBuf::from(common).parent().unwrap().to_path_buf(),
        volume: VolumeId(1),
        volume_uuid: None,
        backend: BackendId::new("clone"),
        management: Management::Enabled,
        availability: Availability::Available,
    }
}

/// A server over a fresh registry holding the repositories the goldens name.
fn seeded(dir: &Path, queue: usize) -> Server {
    let mut reg = Registry::open(&dir.join("registry.db")).unwrap();
    reg.upsert_repo(&repo("repo_a1b2c3", "/seed/a/.git"))
        .unwrap();
    reg.upsert_repo(&repo("repo_d4e5f6", "/seed/d/.git"))
        .unwrap();
    reg.set_repo_setting(&RepoId::new("repo_d4e5f6"), "inactivity_days", &json!(14))
        .unwrap();
    Server::with_queue(reg, queue)
}

fn call(server: &Server, conn: &Conn, line: &str) -> Value {
    let out = server.handle_line(conn, line);
    server.activate(&out);
    assert_eq!(out.lines.len(), 1, "one reply line for {line}");
    serde_json::from_str(&out.lines[0]).unwrap()
}

fn drain(rx: &Receiver<String>) -> Vec<Value> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .map(|l| serde_json::from_str(&l).unwrap())
        .collect()
}

/// Type skeleton of a value. `null` matches anything because the schema allows null in
/// many optional places; empty arrays match any array.
fn same_shape(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, _) | (_, Value::Null) => true,
        (Value::Bool(_), Value::Bool(_))
        | (Value::Number(_), Value::Number(_))
        | (Value::String(_), Value::String(_)) => true,
        (Value::Array(x), Value::Array(y)) => match (x.first(), y.first()) {
            (Some(p), Some(q)) => same_shape(p, q),
            _ => true,
        },
        (Value::Object(x), Value::Object(y)) => {
            x.keys().collect::<BTreeSet<_>>() == y.keys().collect::<BTreeSet<_>>()
                && x.iter().all(|(k, v)| same_shape(v, &y[k]))
        }
        _ => false,
    }
}

/// Every `<method>.request[.<variant>].json` golden.
fn golden_requests() -> Vec<(String, String, Value)> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(golden_dir()).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        let stem = name.strip_suffix(".json").unwrap();
        let split = stem
            .strip_suffix(".request")
            .map(|m| (m.to_owned(), String::new()))
            .or_else(|| {
                stem.rfind(".request.")
                    .map(|at| (stem[..at].to_owned(), stem[at + 9..].to_owned()))
            });
        if let Some((method, variant)) = split {
            let doc = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            out.push((method, variant, doc));
        }
    }
    out.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    out
}

fn golden(name: &str) -> Value {
    let p = golden_dir().join(name);
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn wired_names() -> Vec<&'static str> {
    HANDLERS.iter().map(|(m, _)| *m).collect()
}

// ---- contract tables ------------------------------------------------------

#[test]
fn error_table_matches_the_schema() {
    let s = schema();
    let declared = s["x-errors"].as_object().unwrap();
    let ours: BTreeSet<&str> = ErrorKind::ALL.iter().map(|k| k.name()).collect();
    let theirs: BTreeSet<&str> = declared.keys().map(String::as_str).collect();
    assert_eq!(ours, theirs);
    for kind in ErrorKind::ALL {
        assert_eq!(
            declared[kind.name()]["code"].as_i64(),
            Some(kind.code()),
            "{}",
            kind.name()
        );
    }
}

#[test]
fn all_fifteen_methods_are_wired_and_match_the_schema() {
    let s = schema();
    let declared: BTreeSet<&str> = s["x-methods"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(declared, wired_names().into_iter().collect());
    assert_eq!(wired_names().len(), 15, "no method listed twice");
    assert_eq!(
        implemented_methods(),
        [
            "repos.list",
            "repos.enroll",
            "repos.pause",
            "repos.resume",
            "repos.remove",
            "worktrees.list",
            "worktrees.inspect",
            "worktrees.remove",
            "worktrees.forceRemove",
            "cleanup.candidates",
            "cleanup.remove",
            "settings.get",
            "settings.set",
            "diagnostics.status",
            "events.subscribe",
        ]
    );
    assert_eq!(s["x-version"], API_VERSION);
}

// ---- golden requests ------------------------------------------------------

#[test]
fn every_golden_request_gets_a_schema_valid_reply_of_the_golden_shape() {
    let s = schema();
    let implemented = implemented_methods();
    let requests = golden_requests();
    for m in wired_names() {
        assert!(
            requests.iter().any(|r| r.0 == m),
            "no golden request for {m}"
        );
    }
    for (method, variant, doc) in requests {
        let dir = tempfile::tempdir().unwrap();
        let server = seeded(dir.path(), 16);
        let (conn, _rx) = server.connect();
        let reply = call(&server, &conn, &doc.to_string());
        let what = format!("{method} [{variant}]");
        assert_eq!(reply["id"], doc["id"], "{what}");

        if let Some(error) = reply.get("error") {
            let kind = error["data"]["kind"].as_str().unwrap();
            let bad = problems(&s, json!({"$ref": "#/$defs/ErrorResponse"}), &reply);
            assert!(bad.is_empty(), "{what}: {bad:?}");
            assert_eq!(error["code"], s["x-errors"][kind]["code"], "{what}");
            let declared = s["x-methods"][&method]["errors"]
                .as_array()
                .unwrap()
                .iter()
                .any(|k| k == kind)
                || s["x-transport-errors"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|k| k == kind);
            assert!(declared, "{what}: {kind} not declared");
            if !implemented.contains(&method.as_str()) {
                assert_eq!(kind, "not_implemented", "{what}");
                assert!(
                    error["message"]
                        .as_str()
                        .unwrap()
                        .contains("not implemented"),
                    "{what}"
                );
            } else if repos::WIRED_2_2B.contains(&method.as_str())
                || removal::WIRED_WIRE1.contains(&method.as_str())
            {
                // Seeded repositories sit at made-up paths, so enrollment, resume and
                // removal fail in a declared way; the real round trips are in repos_tests
                // and removal_tests.
                assert!(
                    [
                        "not_a_repository",
                        "volume_unavailable",
                        "worktree_not_found",
                        "protected",
                        "changed",
                        "confirmation_mismatch",
                        "invalid_params"
                    ]
                    .contains(&kind),
                    "{what}: unexpected error {error}"
                );
            } else {
                // The golden error for this variant, when there is one.
                assert_eq!(
                    variant, "repo_not_found",
                    "{what}: unexpected error {error}"
                );
                assert_eq!(kind, "repo_not_found");
            }
        } else {
            assert!(
                implemented.contains(&method.as_str()),
                "{what}: unimplemented method returned a result"
            );
            let bad = problems(
                &s,
                json!({"$ref": "#/$defs/Response",
                       "properties": {"result": s["x-methods"][&method]["result"]}}),
                &reply,
            );
            assert!(bad.is_empty(), "{what}: {bad:?}");
            let name = if variant.is_empty() {
                format!("{method}.response.json")
            } else {
                format!("{method}.response.{variant}.json")
            };
            let want = golden(&name);
            // The removal methods' goldens describe real worktrees; the seeded fixtures
            // have none. Their reply is checked against the schema above and their
            // round trips are in removal_tests.
            assert!(
                removal::WIRED_WIRE1.contains(&method.as_str())
                    || same_shape(&want["result"], &reply["result"]),
                "{what}: shape differs\n got {}\nwant {}",
                reply["result"],
                want["result"]
            );
        }
    }
}

#[test]
fn not_implemented_matches_its_golden_and_is_a_declared_transport_error() {
    let s = schema();
    assert!(s["x-transport-errors"]
        .as_array()
        .unwrap()
        .iter()
        .any(|k| k == "not_implemented"));
    let dir = tempfile::tempdir().unwrap();
    let server = seeded(dir.path(), 16);
    let (conn, _rx) = server.connect();
    let mut want = golden("rpc.error.not_implemented.json");
    want["id"] = json!(19);
    // Every method has a handler now, so no request reaches the typed not-implemented
    // answer. Check the answer itself against the golden, with the method it names.
    want["error"]["message"] = json!("Method cleanup.candidates is not implemented yet.");
    let got = RpcError::not_implemented("cleanup.candidates").to_response(&json!(19));
    assert_eq!(got, want, "the typed answer equals the golden");
    assert_eq!(
        implemented_methods().len(),
        15,
        "if a method loses its handler, the dispatcher answers with this error"
    );
    let _ = (&server, &conn);
    assert!(problems(&s, json!({"$ref": "#/$defs/ErrorResponse"}), &got).is_empty());
}

#[test]
fn unimplemented_methods_never_return_a_result() {
    let dir = tempfile::tempdir().unwrap();
    let server = seeded(dir.path(), 16);
    let (conn, _rx) = server.connect();
    let implemented = implemented_methods();
    for method in wired_names()
        .into_iter()
        .filter(|m| !implemented.contains(m))
    {
        let reply = call(&server, &conn, &req(1, method, json!({})));
        assert!(reply.get("result").is_none(), "{method}");
        assert_eq!(
            reply["error"]["data"]["kind"], "not_implemented",
            "{method}"
        );
        assert_eq!(reply["error"]["code"], -32013, "{method}");
        assert!(reply["error"]["message"].as_str().unwrap().contains(method));
    }
}

// ---- version and envelope -------------------------------------------------

#[test]
fn wrong_version_is_refused_with_the_typed_error() {
    let s = schema();
    let dir = tempfile::tempdir().unwrap();
    let server = seeded(dir.path(), 16);
    let (conn, _rx) = server.connect();
    let want = golden("rpc.error.unsupported_version.json");

    let line = json!({"jsonrpc": "2.0", "tadpole": "tadpole/9", "id": 17,
                      "method": "repos.list", "params": {}})
    .to_string();
    let reply = call(&server, &conn, &line);
    assert_eq!(reply, want);
    assert!(problems(&s, json!({"$ref": "#/$defs/ErrorResponse"}), &reply).is_empty());

    // Missing member: refused too, requested is null.
    let line =
        json!({"jsonrpc": "2.0", "id": 18, "method": "repos.list", "params": {}}).to_string();
    let reply = call(&server, &conn, &line);
    assert_eq!(reply["error"]["data"]["kind"], "unsupported_version");
    assert_eq!(reply["error"]["data"]["details"]["requested"], Value::Null);
    assert_eq!(
        reply["error"]["data"]["details"]["supported"],
        json!([API_VERSION])
    );

    // The version is checked before the method, so a client learns it first.
    let line = json!({"jsonrpc": "2.0", "tadpole": 9, "id": 19,
                      "method": "no.such", "params": {}})
    .to_string();
    let reply = call(&server, &conn, &line);
    assert_eq!(reply["error"]["data"]["kind"], "unsupported_version");

    // A wrong version never reaches a handler: nothing was subscribed or written.
    let line = json!({"jsonrpc": "2.0", "tadpole": "tadpole/9", "id": 20,
                      "method": "events.subscribe", "params": {"topics": ["settings"]}})
    .to_string();
    call(&server, &conn, &line);
    assert!(lock(&server.hub).subs.is_empty());
}

#[test]
fn envelope_errors_match_the_goldens() {
    let dir = tempfile::tempdir().unwrap();
    let server = seeded(dir.path(), 16);
    let (conn, _rx) = server.connect();

    assert_eq!(
        call(&server, &conn, "{not json"),
        golden("rpc.error.parse_error.json")
    );
    let want = golden("rpc.error.invalid_request.json");
    for bad in [
        json!({"tadpole": API_VERSION, "id": 1, "method": "repos.list", "params": {}}),
        json!({"jsonrpc": "2.0", "tadpole": API_VERSION, "id": 1, "params": {}}),
        json!({"jsonrpc": "2.0", "tadpole": API_VERSION, "id": 1, "method": "repos.list"}),
        json!({"jsonrpc": "2.0", "tadpole": API_VERSION, "id": null,
               "method": "repos.list", "params": {}}),
        json!({"jsonrpc": "2.0", "tadpole": API_VERSION, "id": 1.5,
               "method": "repos.list", "params": {}}),
        json!([1, 2]),
    ] {
        let reply = call(&server, &conn, &bad.to_string());
        assert_eq!(reply["error"]["data"]["kind"], "invalid_request", "{bad}");
        // A readable id is echoed; an unreadable one is null.
        let readable = bad.get("id").is_some_and(|i| i.is_i64());
        let expect = if readable {
            json!(1)
        } else {
            want["id"].clone()
        };
        assert_eq!(reply["id"], expect, "{bad}");
    }
    let reply = call(&server, &conn, &req(5, "no.such", json!({})));
    assert_eq!(reply["error"]["data"]["kind"], "method_not_found");
    assert_eq!(reply["id"], 5);
}

#[test]
fn a_request_without_id_is_a_notification_and_gets_no_reply() {
    let dir = tempfile::tempdir().unwrap();
    let server = seeded(dir.path(), 16);
    let (conn, _rx) = server.connect();
    for line in [
        json!({"jsonrpc": "2.0", "tadpole": API_VERSION, "method": "settings.get", "params": {}}),
        json!({"jsonrpc": "2.0", "tadpole": "tadpole/9", "method": "settings.get", "params": {}}),
    ] {
        assert!(server
            .handle_line(&conn, &line.to_string())
            .lines
            .is_empty());
    }
}

// ---- settings -------------------------------------------------------------

#[test]
fn settings_get_defaults_then_set_and_get_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let server = seeded(dir.path(), 16);
    let (conn, _rx) = server.connect();

    let r = call(&server, &conn, &req(1, "settings.get", json!({})));
    let app = &r["result"]["app"];
    assert_eq!(app["inactivity_days"], 14);
    assert_eq!(
        app["low_space"],
        json!({"mode": "warn", "volume_minimums": []})
    );
    assert_eq!(
        app["launch_at_login"], false,
        "never a login item by default"
    );
    assert_eq!(r["result"]["repo_id"], Value::Null);

    let set = req(
        2,
        "settings.set",
        json!({"app": {"inactivity_days": 45, "notifications": {"attention": false, "cleanup": true}},
               "repo_override": {"repo_id": "repo_a1b2c3", "merge_target": "origin/develop"}}),
    );
    let r = call(&server, &conn, &set);
    assert_eq!(r["result"]["app"]["inactivity_days"], 45);
    assert_eq!(
        r["result"]["app"]["launch_at_login"], false,
        "absent fields unchanged"
    );
    assert_eq!(r["result"]["repo_overrides"].as_array().unwrap().len(), 2);

    let r = call(
        &server,
        &conn,
        &req(3, "settings.get", json!({"repo_id": "repo_a1b2c3"})),
    );
    let res = &r["result"]["resolved"];
    assert_eq!(res["inactivity_days"]["effective"], 45);
    assert_eq!(res["inactivity_days"]["repo_override"], Value::Null);
    assert_eq!(res["merge_target"]["effective"], "origin/develop");
    assert_eq!(res["merge_target"]["repo_override"], "origin/develop");
    assert_eq!(res["merge_target"]["app_default"], Value::Null);

    let r = call(
        &server,
        &conn,
        &req(4, "settings.get", json!({"repo_id": "repo_d4e5f6"})),
    );
    assert_eq!(r["result"]["resolved"]["inactivity_days"]["effective"], 14);
    assert_eq!(
        r["result"]["resolved"]["inactivity_days"]["app_default"],
        45
    );

    // null clears an override.
    let clear = req(
        5,
        "settings.set",
        json!({"repo_override": {"repo_id": "repo_d4e5f6", "inactivity_days": null}}),
    );
    call(&server, &conn, &clear);
    let r = call(
        &server,
        &conn,
        &req(6, "settings.get", json!({"repo_id": "repo_d4e5f6"})),
    );
    assert_eq!(r["result"]["resolved"]["inactivity_days"]["effective"], 45);
}

#[test]
fn settings_errors_are_typed_and_nothing_is_half_applied() {
    let dir = tempfile::tempdir().unwrap();
    let server = seeded(dir.path(), 16);
    let (conn, _rx) = server.connect();

    let r = call(
        &server,
        &conn,
        &req(1, "settings.set", json!({"app": {"inactivity_days": 0}})),
    );
    assert_eq!(r, {
        let mut g = golden("settings.set.error.invalid_params.json");
        g["id"] = json!(1);
        g
    });

    for (params, field) in [
        (json!({}), "params"),
        (json!({"app": {"nope": 1}}), "app.nope"),
        (
            json!({"app": {"inactivity_days": "30"}}),
            "app.inactivity_days",
        ),
        (
            json!({"app": {"inactivity_days": 1.5}}),
            "app.inactivity_days",
        ),
        (
            json!({"app": {"launch_at_login": 1}}),
            "app.launch_at_login",
        ),
        (
            json!({"app": {"notifications": {"attention": true}}}),
            "app.notifications.cleanup",
        ),
        (
            json!({"app": {"low_space": {"mode": "panic", "volume_minimums": []}}}),
            "app.low_space.mode",
        ),
        (
            json!({"app": {"low_space": {"mode": "warn", "volume_minimums": [{"volume_id": "x", "minimum_free_bytes": 1}]}}}),
            "app.low_space.volume_minimums",
        ),
        (
            json!({"repo_override": {"merge_target": "x"}}),
            "repo_override.repo_id",
        ),
        (
            json!({"repo_override": {"repo_id": "repo_a1b2c3", "merge_target": ""}}),
            "repo_override.merge_target",
        ),
        (json!({"bogus": 1}), "bogus"),
    ] {
        let r = call(&server, &conn, &req(2, "settings.set", params.clone()));
        assert_eq!(r["error"]["data"]["kind"], "invalid_params", "{params}");
        assert_eq!(r["error"]["data"]["details"]["field"], field, "{params}");
    }

    // Unknown repository: typed error, and the valid app half is NOT applied.
    let r = call(
        &server,
        &conn,
        &req(
            3,
            "settings.set",
            json!({"app": {"inactivity_days": 99},
                   "repo_override": {"repo_id": "repo_zzzzzz", "inactivity_days": 3}}),
        ),
    );
    assert_eq!(r["error"]["data"]["kind"], "repo_not_found");
    assert_eq!(r["error"]["data"]["details"]["repo_id"], "repo_zzzzzz");
    let r = call(&server, &conn, &req(4, "settings.get", json!({})));
    assert_eq!(r["result"]["app"]["inactivity_days"], 14);

    let r = call(
        &server,
        &conn,
        &req(5, "settings.get", json!({"repo_id": "repo_zzzzzz"})),
    );
    let mut want = golden("settings.get.error.repo_not_found.json");
    want["id"] = json!(5);
    assert_eq!(r, want);
    let r = call(
        &server,
        &conn,
        &req(6, "settings.get", json!({"repo_id": "nope"})),
    );
    assert_eq!(r["error"]["data"]["kind"], "invalid_params");
    let r = call(&server, &conn, &req(7, "settings.get", json!({"extra": 1})));
    assert_eq!(r["error"]["data"]["kind"], "invalid_params");
}

#[test]
fn a_broken_registry_is_registry_unavailable_without_internals() {
    let dir = tempfile::tempdir().unwrap();
    let server = seeded(dir.path(), 16);
    lock(&server.registry).migrate_down(0).unwrap();
    let (conn, _rx) = server.connect();
    let r = call(&server, &conn, &req(1, "settings.get", json!({})));
    assert_eq!(r["error"]["data"]["kind"], "registry_unavailable");
    let text = r["error"]["message"].as_str().unwrap();
    assert!(
        !text.contains("no such table"),
        "no SQL text on the wire: {text}"
    );
    let g = golden("settings.get.error.registry_unavailable.json");
    assert_eq!(r["error"]["code"], g["error"]["code"]);
}

// ---- events ---------------------------------------------------------------

fn subscribe(server: &Server, conn: &Conn, topics: Value) -> (Value, Outcome) {
    let out = server.handle_line(
        conn,
        &req(1, "events.subscribe", json!({ "topics": topics })),
    );
    (serde_json::from_str(&out.lines[0]).unwrap(), out)
}

#[test]
fn subscribe_validates_topics() {
    let dir = tempfile::tempdir().unwrap();
    let server = seeded(dir.path(), 16);
    let (conn, _rx) = server.connect();
    for topics in [
        json!([]),
        json!(["nope"]),
        json!(["repos", "repos"]),
        json!("repos"),
        json!([1]),
    ] {
        let (r, _) = subscribe(&server, &conn, topics.clone());
        assert_eq!(r["error"]["data"]["kind"], "invalid_params", "{topics}");
        assert_eq!(r["error"]["data"]["details"]["field"], "topics");
    }
    assert!(lock(&server.hub).subs.is_empty());
    let (r, _) = subscribe(&server, &conn, json!(["repos", "settings"]));
    assert_eq!(r["result"]["topics"], json!(["repos", "settings"]));
    assert_eq!(r["result"]["seq"], 0);
    assert!(id_with_prefix(
        r["result"]["subscription_id"].as_str().unwrap(),
        "sub_"
    ));
}

#[test]
fn events_follow_the_response_in_order_with_increasing_seq() {
    let s = schema();
    let dir = tempfile::tempdir().unwrap();
    let server = seeded(dir.path(), 16);
    let (sub_conn, rx) = server.connect();
    let (other, _orx) = server.connect();

    let (response, outcome) = subscribe(&server, &sub_conn, json!(["settings"]));
    let sub_id = response["result"]["subscription_id"]
        .as_str()
        .unwrap()
        .to_owned();

    // A change that lands before the response is queued is held, not delivered ahead of it.
    call(
        &server,
        &other,
        &req(2, "settings.set", json!({"app": {"inactivity_days": 40}})),
    );
    assert!(drain(&rx).is_empty(), "nothing before the response");
    server.activate(&outcome);

    call(
        &server,
        &other,
        &req(
            3,
            "settings.set",
            json!({"repo_override": {"repo_id": "repo_a1b2c3", "inactivity_days": 7}}),
        ),
    );
    let events = drain(&rx);
    assert_eq!(events.len(), 2);
    for (i, ev) in events.iter().enumerate() {
        assert_eq!(ev["method"], "events.settingsChanged");
        assert_eq!(ev["params"]["subscription_id"], sub_id.as_str());
        assert_eq!(ev["params"]["seq"], (i + 1) as u64);
        let bad = problems(
            &s,
            json!({"$ref": "#/$defs/Notification",
                   "properties": {"method": {"const": "events.settingsChanged"},
                                  "params": s["x-notifications"]["events.settingsChanged"]["params"]}}),
            ev,
        );
        assert!(bad.is_empty(), "{bad:?}");
    }
    assert_eq!(events[0]["params"]["scope"], "app");
    assert_eq!(events[0]["params"]["repo_id"], Value::Null);
    assert_eq!(events[1]["params"]["scope"], "repo");
    assert_eq!(events[1]["params"]["repo_id"], "repo_a1b2c3");
}

#[test]
fn only_subscribed_topics_and_changes_that_happened_are_delivered() {
    let dir = tempfile::tempdir().unwrap();
    let server = seeded(dir.path(), 16);
    let (c1, rx1) = server.connect();
    let (c2, rx2) = server.connect();
    let (_, o1) = subscribe(&server, &c1, json!(["repos", "attention"]));
    server.activate(&o1);
    let (_, o2) = subscribe(&server, &c2, json!(["settings"]));
    server.activate(&o2);

    call(
        &server,
        &c1,
        &req(2, "settings.set", json!({"app": {"inactivity_days": 12}})),
    );
    assert!(drain(&rx1).is_empty(), "wrong topic");
    assert_eq!(drain(&rx2).len(), 1);

    // A failed or no-op set emits nothing.
    call(
        &server,
        &c1,
        &req(3, "settings.set", json!({"app": {"inactivity_days": 0}})),
    );
    call(&server, &c1, &req(4, "settings.set", json!({"app": {}})));
    assert!(drain(&rx2).is_empty());
}

#[test]
fn a_slow_subscriber_drops_events_then_gets_a_resync() {
    let s = schema();
    let dir = tempfile::tempdir().unwrap();
    let server = seeded(dir.path(), 2);
    let (sub_conn, rx) = server.connect();
    let (other, _orx) = server.connect();
    let (response, outcome) = subscribe(&server, &sub_conn, json!(["settings"]));
    server.activate(&outcome);
    let sub_id = response["result"]["subscription_id"]
        .as_str()
        .unwrap()
        .to_owned();

    // The client reads nothing while five changes happen. Queue length is 2.
    for n in 1..=5 {
        call(
            &server,
            &other,
            &req(
                n,
                "settings.set",
                json!({"app": {"inactivity_days": 20 + n}}),
            ),
        );
    }
    let first = drain(&rx);
    let seqs: Vec<u64> = first
        .iter()
        .map(|e| e["params"]["seq"].as_u64().unwrap())
        .collect();
    assert_eq!(seqs, [1, 2], "two fit, three were dropped");

    // Next change: resync first, then the event. The gap in seq (3..5 lost) is visible.
    call(
        &server,
        &other,
        &req(6, "settings.set", json!({"app": {"inactivity_days": 99}})),
    );
    let next = drain(&rx);
    assert_eq!(next.len(), 2);
    assert_eq!(next[0]["method"], "events.resync");
    assert_eq!(next[0]["params"]["reason"], "events_dropped");
    assert_eq!(next[0]["params"]["subscription_id"], sub_id.as_str());
    assert_eq!(next[0]["params"]["seq"], 6);
    assert_eq!(next[1]["method"], "events.settingsChanged");
    assert_eq!(next[1]["params"]["seq"], 7);
    let bad = problems(
        &s,
        json!({"$ref": "#/$defs/Notification",
               "properties": {"method": {"const": "events.resync"},
                              "params": s["x-notifications"]["events.resync"]["params"]}}),
        &next[0],
    );
    assert!(bad.is_empty(), "{bad:?}");

    // Resync is sent once, not on every later event.
    call(
        &server,
        &other,
        &req(7, "settings.set", json!({"app": {"inactivity_days": 98}})),
    );
    let after = drain(&rx);
    assert_eq!(after.len(), 1);
    assert_eq!(after[0]["params"]["seq"], 8);
}

#[test]
fn disconnect_removes_subscriptions_and_a_closed_queue_is_pruned() {
    let dir = tempfile::tempdir().unwrap();
    let server = seeded(dir.path(), 4);
    let (c1, _rx1) = server.connect();
    let (c2, rx2) = server.connect();
    let (_, o1) = subscribe(&server, &c1, json!(["settings"]));
    server.activate(&o1);
    let (_, o2) = subscribe(&server, &c2, json!(["settings"]));
    server.activate(&o2);
    assert_eq!(lock(&server.hub).subs.len(), 2);

    server.disconnect(&c1);
    assert_eq!(lock(&server.hub).subs.len(), 1);

    drop(rx2); // the writer is gone without a clean disconnect
    call(
        &server,
        &c1,
        &req(2, "settings.set", json!({"app": {"inactivity_days": 12}})),
    );
    assert!(lock(&server.hub).subs.is_empty());
}

// ---- real socket ----------------------------------------------------------

struct Client {
    stream: UnixStream,
    reader: BufReader<UnixStream>,
}

impl Client {
    fn connect(path: &Path) -> Client {
        let stream = UnixStream::connect(path).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let reader = BufReader::new(stream.try_clone().unwrap());
        Client { stream, reader }
    }

    fn send(&mut self, line: &str) {
        writeln!(self.stream, "{line}").unwrap();
    }

    fn read(&mut self) -> Value {
        let mut line = String::new();
        self.reader
            .read_line(&mut line)
            .expect("a line before the timeout");
        serde_json::from_str(&line).unwrap()
    }
}

fn start(dir: &Path) -> PathBuf {
    let server = Arc::new(seeded(dir, DEFAULT_QUEUE));
    let socket = dir.join("run").join("t.sock");
    let listener = bind(&socket).unwrap();
    std::thread::spawn(move || server.serve(listener));
    socket
}

#[test]
fn end_to_end_over_a_unix_socket() {
    let dir = tempfile::tempdir().unwrap();
    let socket = start(dir.path());
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&socket), 0o600);
    assert_eq!(mode(socket.parent().unwrap()), 0o700, "created private");

    let mut a = Client::connect(&socket);
    let mut b = Client::connect(&socket);

    a.send(&req(1, "events.subscribe", json!({"topics": ["settings"]})));
    let r = a.read();
    assert_eq!(r["result"]["seq"], 0);

    // Wrong version over the wire.
    b.send(
        &json!({"jsonrpc": "2.0", "tadpole": "tadpole/9", "id": 2,
                   "method": "repos.list", "params": {}})
        .to_string(),
    );
    assert_eq!(b.read()["error"]["data"]["kind"], "unsupported_version");

    // A bad request over the wire: typed error, connection stays usable.
    b.send(&req(3, "worktrees.remove", json!({})));
    assert_eq!(b.read()["error"]["data"]["kind"], "invalid_params");

    // A change on b reaches a's subscription after b's own response.
    b.send(&req(
        4,
        "settings.set",
        json!({"app": {"inactivity_days": 21}}),
    ));
    assert_eq!(b.read()["result"]["app"]["inactivity_days"], 21);
    let ev = a.read();
    assert_eq!(ev["method"], "events.settingsChanged");
    assert_eq!(ev["params"]["seq"], 1);

    // A garbage line does not kill the connection.
    b.send("}{");
    assert_eq!(b.read()["error"]["data"]["kind"], "parse_error");
    b.send(&req(5, "settings.get", json!({})));
    assert_eq!(b.read()["result"]["app"]["inactivity_days"], 21);
}

#[test]
fn an_oversized_request_is_refused_and_the_connection_closed() {
    let dir = tempfile::tempdir().unwrap();
    let socket = start(dir.path());
    let mut c = Client::connect(&socket);
    let big = format!("{{\"pad\":\"{}\"}}", "x".repeat(MAX_LINE as usize + 10));
    c.send(&big);
    assert_eq!(c.read()["error"]["data"]["kind"], "invalid_request");
    let mut rest = String::new();
    assert_eq!(
        c.reader.read_line(&mut rest).unwrap(),
        0,
        "closed after the refusal"
    );
}

// ---- bind -----------------------------------------------------------------

/// Make sure the socket file at `path`, which a listener was just dropped from, is stale:
/// nobody answers on it, as after a daemon that died.
///
/// Dropping a listener does not always close it. macOS has no atomic close-on-exec for
/// sockets, so a process another test thread forks between the listener's `socket()` and
/// its close-on-exec flag inherits the descriptor and keeps the socket answering until that
/// process exits. A connection right after the drop then succeeds and `bind` rightly says
/// `AddrInUse` (#533; measured 47 of 3000 drops with four threads spawning processes).
/// So a socket is only called stale once a connection to it is refused. A leaked copy
/// belongs to that one socket, so if one is found a fresh socket takes its place. Nothing
/// waits, and what the test asserts about `bind` is unchanged.
fn settle_stale_socket(path: &Path) {
    const ATTEMPTS: usize = 100;
    for _ in 0..ATTEMPTS {
        match UnixStream::connect(path) {
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => return,
            _ => {}
        }
        std::fs::remove_file(path).unwrap();
        drop(UnixListener::bind(path).unwrap());
    }
    panic!("no stale socket after {ATTEMPTS} tries: every listener was still held open");
}

#[test]
fn bind_replaces_a_stale_socket_but_not_a_live_one_or_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("d.sock");

    let first = bind(&path).unwrap();
    assert_eq!(bind(&path).unwrap_err().kind(), io::ErrorKind::AddrInUse);
    drop(first);
    // The file stays behind and nobody answers (see `settle_stale_socket`).
    settle_stale_socket(&path);
    assert!(path.exists());
    drop(bind(&path).expect("stale socket replaced"));

    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, "keep me").unwrap();
    assert_eq!(
        bind(&path).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "keep me",
        "never deleted"
    );
}

#[test]
fn bind_refuses_a_directory_others_can_write() {
    let dir = tempfile::tempdir().unwrap();
    let open = dir.path().join("open");
    std::fs::create_dir(&open).unwrap();
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
    let err = bind(&open.join("x.sock")).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    assert!(!open.join("x.sock").exists());
}

// ---- review follow-ups ----------------------------------------------------

#[test]
fn private_dir_creates_every_new_component_0700_and_checks_an_existing_one() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("a").join("b").join("c");
    ensure_private_dir(&nested).unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    for p in [dir.path().join("a"), dir.path().join("a/b"), nested.clone()] {
        assert_eq!(mode(&p), 0o700, "{}", p.display());
    }
    // Calling again on an existing private directory is fine.
    ensure_private_dir(&nested).unwrap();
    // An existing directory others can write is refused.
    let open = dir.path().join("open");
    std::fs::create_dir(&open).unwrap();
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert_eq!(
        ensure_private_dir(&open).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
}

#[test]
fn a_line_that_is_not_utf8_gets_a_parse_error_and_the_connection_lives() {
    let dir = tempfile::tempdir().unwrap();
    let socket = start(dir.path());
    let mut c = Client::connect(&socket);
    c.stream.write_all(b"{\"a\":\"\xff\xfe\"}\n").unwrap();
    assert_eq!(c.read()["error"]["data"]["kind"], "parse_error");
    c.send(&req(1, "settings.get", json!({})));
    assert_eq!(c.read()["result"]["app"]["inactivity_days"], 14);
}

#[test]
fn a_line_of_exactly_the_limit_is_accepted_and_one_more_byte_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let socket = start(dir.path());
    let pad = |total: usize| {
        let base = r#"{"jsonrpc":"2.0","tadpole":"tadpole/0","id":1,"method":"settings.get","params":{},"pad":""}"#;
        let fill = total - base.len();
        base.replace(r#""pad":"""#, &format!(r#""pad":"{}""#, "x".repeat(fill)))
    };
    let mut c = Client::connect(&socket);
    let exact = pad(MAX_LINE as usize);
    assert_eq!(exact.len() as u64, MAX_LINE);
    c.send(&exact);
    // The method itself is valid; the extra member is ignored, so this is a real answer.
    assert!(
        c.read().get("result").is_some(),
        "limit-sized line is served"
    );
    c.send(&pad(MAX_LINE as usize + 1));
    let r = c.read();
    assert_eq!(r["error"]["data"]["kind"], "invalid_request");
    assert!(r["error"]["message"]
        .as_str()
        .unwrap()
        .contains("too large"));
}
