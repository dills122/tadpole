//! Stub daemon (backlog item 0.3).
//!
//! Answers every `treepool/0` JSON-RPC method from the golden files in
//! `api/golden/`, so the app and CLI can be built before the real daemon exists.
//! It also hosts the schema-validation test that pins `api/schema.json` and the
//! golden files together. The Swift test in `app/Tests` decodes the same files.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Value};

/// Wire version string. Must equal `x-version` in `api/schema.json`.
pub const API_VERSION: &str = "treepool/0";

/// Directory holding the golden files, relative to the repository checkout.
pub fn default_golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../api/golden")
}

/// Golden file kinds, from the file name `<method>.<kind>.json`. A method may also
/// carry named request and response variants, `<method>.request.<variant>.json` and
/// `<method>.response.<variant>.json`. The stub answers a variant request with the
/// matching variant response, or with the method error whose kind equals the variant.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone, Hash)]
pub enum Kind {
    Request,
    Response,
    RequestVariant(String),
    ResponseVariant(String),
    Error(String),
    Notification,
}

/// Split `repos.list.request.json` into `("repos.list", Request)`. Error files are
/// `<method>.error.<kind>.json`, and `rpc` stands for transport-level errors. Variant
/// files are `<method>.request.<variant>.json` and `<method>.response.<variant>.json`.
pub fn parse_name(file: &str) -> Option<(String, Kind)> {
    let stem = file.strip_suffix(".json")?;
    for (suffix, kind) in [
        (".request", Kind::Request),
        (".response", Kind::Response),
        (".notification", Kind::Notification),
    ] {
        if let Some(method) = stem.strip_suffix(suffix) {
            return Some((method.to_string(), kind));
        }
    }
    if let Some(at) = stem.rfind(".error.") {
        return Some((
            stem[..at].to_string(),
            Kind::Error(stem[at + 7..].to_string()),
        ));
    }
    for (marker, request) in [(".request.", true), (".response.", false)] {
        if let Some(at) = stem.rfind(marker) {
            let method = stem[..at].to_string();
            let variant = stem[at + marker.len()..].to_string();
            if method.is_empty() || variant.is_empty() {
                return None;
            }
            return Some((
                method,
                if request {
                    Kind::RequestVariant(variant)
                } else {
                    Kind::ResponseVariant(variant)
                },
            ));
        }
    }
    None
}

/// Answers `treepool/0` requests from golden files. It checks the envelope and the
/// version, then returns the golden for the method. It does not interpret params,
/// except that params equal to a variant request golden select that variant's reply.
pub struct Stub {
    responses: HashMap<String, Value>,
    errors: HashMap<(String, String), Value>,
    notifications: Vec<(String, Value)>,
    /// `(method, request params, reply)` from the variant goldens.
    variants: Vec<(String, Value, Value)>,
}

impl Stub {
    /// Load every golden file in `dir`. Unknown file names are an error so drift is loud.
    pub fn load(dir: &Path) -> Result<Stub, String> {
        let mut stub = Stub {
            responses: HashMap::new(),
            errors: HashMap::new(),
            notifications: Vec::new(),
            variants: Vec::new(),
        };
        let mut variant_requests: Vec<(String, String, Value)> = Vec::new();
        let mut variant_responses: HashMap<(String, String), Value> = HashMap::new();
        let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for entry in entries {
            let path = entry.map_err(|e| e.to_string())?.path();
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_string();
            let (method, kind) =
                parse_name(&name).ok_or_else(|| format!("unexpected golden file {name}"))?;
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{name}: {e}"))?;
            let doc: Value = serde_json::from_str(&text).map_err(|e| format!("{name}: {e}"))?;
            match kind {
                Kind::Request => {}
                Kind::RequestVariant(v) => variant_requests.push((method, v, doc)),
                Kind::ResponseVariant(v) => {
                    variant_responses.insert((method, v), doc);
                }
                Kind::Response => {
                    stub.responses.insert(method, doc);
                }
                Kind::Error(k) => {
                    stub.errors.insert((method, k), doc);
                }
                Kind::Notification => stub.notifications.push((method, doc)),
            }
        }
        stub.notifications.sort_by(|a, b| a.0.cmp(&b.0));
        for (method, variant, request) in variant_requests {
            let key = (method.clone(), variant.clone());
            let reply = variant_responses
                .remove(&key)
                .or_else(|| stub.errors.get(&key).cloned())
                .ok_or_else(|| format!("{method}.request.{variant} has no reply golden"))?;
            let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
            stub.variants.push((method, params, reply));
        }
        if let Some(((method, variant), _)) = variant_responses.into_iter().next() {
            return Err(format!("{method}.response.{variant} has no request golden"));
        }
        for needed in [
            "parse_error",
            "invalid_request",
            "method_not_found",
            "unsupported_version",
        ] {
            if !stub
                .errors
                .contains_key(&("rpc".to_string(), needed.to_string()))
            {
                return Err(format!("missing rpc.error.{needed} golden"));
            }
        }
        Ok(stub)
    }

    fn error_reply(&self, method: &str, kind: &str, id: &Value) -> Value {
        let mut doc = self
            .errors
            .get(&(method.to_string(), kind.to_string()))
            .cloned()
            .unwrap_or_else(|| json!({"jsonrpc": "2.0", "error": {"code": -32603, "message": "stub has no such golden", "data": {"kind": "internal_error"}}}));
        doc["id"] = id.clone();
        doc
    }

    /// Handle one request line. Returns the lines to send back, in order. A notification
    /// (a request without `id`) gets none. A subscribe response is followed by one
    /// golden notification per kind so clients can exercise their event handling.
    pub fn handle(&self, line: &str) -> Vec<String> {
        let reply = |v: Value| vec![v.to_string()];
        let Ok(msg) = serde_json::from_str::<Value>(line) else {
            return reply(self.error_reply("rpc", "parse_error", &Value::Null));
        };
        let id = msg.get("id").cloned();
        let valid_id = matches!(id, None | Some(Value::Number(_)) | Some(Value::String(_)));
        let (Some(method), true, true) = (
            msg.get("method").and_then(Value::as_str),
            msg.get("jsonrpc") == Some(&json!("2.0")) && msg.is_object(),
            valid_id,
        ) else {
            return reply(self.error_reply("rpc", "invalid_request", &Value::Null));
        };
        let Some(id) = id else { return Vec::new() };
        if msg.get("treepool") != Some(&json!(API_VERSION)) {
            let mut doc = self.error_reply("rpc", "unsupported_version", &id);
            if let Some(v) = msg.get("treepool").filter(|v| v.is_string()) {
                doc["error"]["data"]["details"]["requested"] = v.clone();
            }
            return reply(doc);
        }
        if let Some(kind) = msg.get("stub_error").and_then(Value::as_str) {
            let known = self
                .errors
                .contains_key(&(method.to_string(), kind.to_string()));
            return reply(if known {
                self.error_reply(method, kind, &id)
            } else {
                self.error_reply("rpc", "invalid_request", &id)
            });
        }
        let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
        let variant = self
            .variants
            .iter()
            .find(|(m, p, _)| m == method && *p == params);
        let Some(golden) = variant
            .map(|(_, _, reply)| reply)
            .or_else(|| self.responses.get(method))
        else {
            return reply(self.error_reply("rpc", "method_not_found", &id));
        };
        let mut doc = golden.clone();
        doc["id"] = id;
        let mut out = vec![doc.to_string()];
        if method == "events.subscribe" {
            out.extend(self.notifications.iter().map(|(_, n)| n.to_string()));
        }
        out
    }

    fn serve_connection(&self, stream: UnixStream) {
        let Ok(read_half) = stream.try_clone() else {
            return;
        };
        let mut write_half = stream;
        for line in BufReader::new(read_half).lines() {
            let Ok(line) = line else { return };
            if line.trim().is_empty() {
                continue;
            }
            for out in self.handle(&line) {
                if writeln!(write_half, "{out}").is_err() {
                    return;
                }
            }
        }
    }

    /// Accept connections until the listener fails. One thread per connection.
    pub fn serve(self: Arc<Self>, listener: UnixListener) {
        for stream in listener.incoming().flatten() {
            let stub = Arc::clone(&self);
            std::thread::spawn(move || stub.serve_connection(stream));
        }
    }
}

fn usage() -> std::process::ExitCode {
    eprintln!("usage: treepool-stub --socket <path> [--golden <dir>]");
    std::process::ExitCode::from(2)
}

fn main() -> std::process::ExitCode {
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    let mut socket: Option<PathBuf> = None;
    let mut golden = default_golden_dir();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match (a.as_str(), args.next()) {
            ("--socket", Some(v)) => socket = Some(PathBuf::from(v)),
            ("--golden", Some(v)) => golden = PathBuf::from(v),
            _ => return usage(),
        }
    }
    let Some(socket) = socket else { return usage() };
    let stub = match Stub::load(&golden) {
        Ok(s) => Arc::new(s),
        Err(e) => {
            eprintln!("treepool-stub: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    // Replace a stale socket, but never any other kind of file.
    if let Ok(meta) = std::fs::symlink_metadata(&socket) {
        if meta.file_type().is_socket() {
            let _ = std::fs::remove_file(&socket);
        }
    }
    let listener = match UnixListener::bind(&socket) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("treepool-stub: cannot bind {}: {e}", socket.display());
            return std::process::ExitCode::FAILURE;
        }
    };
    let _ = std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600));
    eprintln!(
        "treepool-stub: serving {API_VERSION} on {}",
        socket.display()
    );
    stub.serve(listener);
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;

    /// The methods frozen at Gate 0. Adding or removing one is a schema change request.
    const METHODS: [&str; 15] = [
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
    ];

    /// Named `settings.get` variants: no repo_id is the base golden pair.
    const SETTINGS_GET_VARIANTS: [(&str, &str); 3] = [
        ("settings.get", "repo_override"),
        ("settings.get", "repo_inherits"),
        ("settings.get", "repo_not_found"),
    ];

    fn schema_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../api/schema.json")
    }

    fn load(path: &Path) -> Value {
        let text = fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    fn schema() -> Value {
        load(&schema_path())
    }

    /// Build a validator for `sub`, which may `$ref` into the root `$defs`.
    fn validator(root: &Value, sub: Value) -> jsonschema::Validator {
        let composed = json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "$defs": root["$defs"],
            "allOf": [sub],
        });
        jsonschema::validator_for(&composed).expect("schema compiles")
    }

    fn goldens() -> BTreeMap<(String, Kind), Value> {
        let mut out = BTreeMap::new();
        for entry in fs::read_dir(default_golden_dir()).expect("api/golden exists") {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_string();
            if !name.ends_with(".json") {
                panic!("unexpected file in api/golden: {name}");
            }
            let key = parse_name(&name).unwrap_or_else(|| panic!("odd golden name {name}"));
            out.insert(key, load(&path));
        }
        out
    }

    #[test]
    fn schema_declares_version_and_exactly_the_frozen_methods() {
        let s = schema();
        assert_eq!(s["x-version"], API_VERSION);
        let declared: BTreeSet<&str> = s["x-methods"]
            .as_object()
            .expect("x-methods object")
            .keys()
            .map(String::as_str)
            .collect();
        let expected: BTreeSet<&str> = METHODS.into_iter().collect();
        assert_eq!(declared, expected);
        // The schema itself compiles under draft 2020-12.
        jsonschema::validator_for(&s).expect("schema.json is a valid JSON Schema");
    }

    /// All problems found validating one golden message. Empty means valid.
    fn problems(s: &Value, method: &str, kind: &Kind, msg: &Value) -> Vec<String> {
        let transport: BTreeSet<&str> = s["x-transport-errors"]
            .as_array()
            .expect("x-transport-errors")
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        let mut out = Vec::new();
        let mut check = |sub: Value| {
            let v = validator(s, sub);
            out.extend(
                v.iter_errors(msg)
                    .map(|e| format!("{e} at {}", e.instance_path())),
            );
        };
        match kind {
            Kind::Request | Kind::RequestVariant(_) => {
                let m = &s["x-methods"][method];
                check(json!({"$ref": "#/$defs/Request",
                             "properties": {"method": {"const": method}, "params": m["params"]}}));
            }
            Kind::Response | Kind::ResponseVariant(_) => {
                let m = &s["x-methods"][method];
                check(json!({"$ref": "#/$defs/Response", "properties": {"result": m["result"]}}));
            }
            Kind::Error(err_kind) => {
                check(json!({"$ref": "#/$defs/ErrorResponse"}));
                if msg["error"]["data"]["kind"] != *err_kind {
                    out.push(format!("data.kind is not {err_kind}"));
                }
                if msg["error"]["code"] != s["x-errors"][err_kind]["code"] {
                    out.push(format!("code does not match x-errors for {err_kind}"));
                }
                let listed = if method == "rpc" {
                    transport.contains(err_kind.as_str())
                } else {
                    s["x-methods"][method]["errors"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|k| k == err_kind))
                };
                if !listed {
                    out.push(format!("{err_kind} is not a declared error for {method}"));
                }
            }
            Kind::Notification => {
                let n = &s["x-notifications"][method];
                check(json!({"$ref": "#/$defs/Notification",
                             "properties": {"method": {"const": method}, "params": n["params"]}}));
            }
        }
        out
    }

    #[test]
    fn every_golden_file_validates_against_the_schema() {
        let s = schema();
        for ((method, kind), msg) in goldens() {
            let errs = problems(&s, &method, &kind, &msg);
            assert!(
                errs.is_empty(),
                "{method} {kind:?} is invalid:\n{}",
                errs.join("\n")
            );
        }
    }

    #[test]
    fn validation_rejects_malformed_messages() {
        let s = schema();
        let g = goldens();
        let get = |m: &str, k: Kind| g[&(m.to_string(), k)].clone();
        let bad = |method: &str, kind: Kind, msg: Value, why: &str| {
            assert!(
                !problems(&s, method, &kind, &msg).is_empty(),
                "accepted: {why}"
            );
        };

        let mut m = get("repos.list", Kind::Request);
        m["treepool"] = json!("treepool/1");
        bad("repos.list", Kind::Request, m, "wrong version");

        let mut m = get("repos.list", Kind::Request);
        m.as_object_mut().unwrap().remove("treepool");
        bad("repos.list", Kind::Request, m, "missing version");

        let mut m = get("repos.list", Kind::Request);
        m["jsonrpc"] = json!("1.0");
        bad("repos.list", Kind::Request, m, "wrong jsonrpc");

        let mut m = get("repos.pause", Kind::Request);
        m["params"]["extra"] = json!(1);
        bad("repos.pause", Kind::Request, m, "unknown param");

        let mut m = get("repos.list", Kind::Response);
        m["result"]["repos"][0]["management"] = json!("sleeping");
        bad("repos.list", Kind::Response, m, "bad enum");

        let mut m = get("worktrees.list", Kind::Response);
        m["result"]["worktrees"][2]["coverage"]["reason"] = Value::Null;
        bad(
            "worktrees.list",
            Kind::Response,
            m,
            "pending coverage without a reason",
        );

        let mut m = get("worktrees.list", Kind::Response);
        m["result"]["worktrees"][0]["coverage"]["reason"] = json!("busy_process");
        bad(
            "worktrees.list",
            Kind::Response,
            m,
            "reason on non-pending coverage",
        );

        let mut m = get("worktrees.list", Kind::Response);
        m["result"]["worktrees"][0]["path"] = json!("relative/path");
        bad("worktrees.list", Kind::Response, m, "relative path");

        let mut m = get("repos.list", Kind::Response);
        m["result"]["volumes"][0]["free_bytes"] = json!(-1);
        bad("repos.list", Kind::Response, m, "negative bytes");

        let mut m = get("repos.pause", Kind::Error("repo_not_found".into()));
        m["error"]["code"] = json!(-32000);
        bad(
            "repos.pause",
            Kind::Error("repo_not_found".into()),
            m,
            "wrong code for kind",
        );

        bad(
            "repos.list",
            Kind::Error("repo_not_found".into()),
            get("repos.pause", Kind::Error("repo_not_found".into())),
            "error kind not declared for method",
        );

        let mut m = get("events.repoChanged", Kind::Notification);
        m["id"] = json!(1);
        bad(
            "events.repoChanged",
            Kind::Notification,
            m,
            "notification with id",
        );

        let mut m = get("cleanup.remove", Kind::Request);
        m["params"]["worktree_ids"] = json!([]);
        bad("cleanup.remove", Kind::Request, m, "empty worktree_ids");

        let mut m = get("settings.get", Kind::Response);
        m["result"]["resolved"]["inactivity_days"]
            .as_object_mut()
            .unwrap()
            .remove("repo_override");
        bad(
            "settings.get",
            Kind::Response,
            m,
            "resolved setting without an explicit repo_override",
        );

        let mut m = get("settings.get", Kind::Response);
        m["result"].as_object_mut().unwrap().remove("resolved");
        bad("settings.get", Kind::Response, m, "result without resolved");

        let mut m = get("settings.set", Kind::Request);
        m["params"] = json!({});
        bad("settings.set", Kind::Request, m, "empty settings patch");
    }

    #[test]
    fn golden_set_is_complete_and_has_nothing_extra() {
        let s = schema();
        let have: BTreeSet<(String, Kind)> = goldens().into_keys().collect();
        let mut want: BTreeSet<(String, Kind)> = BTreeSet::new();
        for (method, variant) in SETTINGS_GET_VARIANTS {
            let m = method.to_string();
            want.insert((m.clone(), Kind::RequestVariant(variant.to_string())));
            if variant == "repo_not_found" {
                continue; // answered by settings.get.error.repo_not_found
            }
            want.insert((m, Kind::ResponseVariant(variant.to_string())));
        }
        for (method, def) in s["x-methods"].as_object().unwrap() {
            want.insert((method.clone(), Kind::Request));
            want.insert((method.clone(), Kind::Response));
            let errors = def["errors"].as_array().unwrap();
            assert!(!errors.is_empty(), "{method} declares no error shape");
            for e in errors {
                want.insert((method.clone(), Kind::Error(e.as_str().unwrap().to_string())));
            }
        }
        for name in s["x-notifications"].as_object().unwrap().keys() {
            want.insert((name.clone(), Kind::Notification));
        }
        for e in s["x-transport-errors"].as_array().unwrap() {
            want.insert((
                "rpc".to_string(),
                Kind::Error(e.as_str().unwrap().to_string()),
            ));
        }
        assert_eq!(have, want);
    }

    #[test]
    fn every_response_echoes_its_request_id() {
        let g = goldens();
        for method in METHODS {
            let req = &g[&(method.to_string(), Kind::Request)];
            let resp = &g[&(method.to_string(), Kind::Response)];
            assert_eq!(req["id"], resp["id"], "{method}: id mismatch");
            assert_eq!(req["treepool"], API_VERSION, "{method}: request version");
        }
    }

    #[test]
    fn goldens_carry_no_file_contents_or_home_paths() {
        // Logs and journals never hold file contents; goldens model that and use neutral paths.
        for ((method, kind), msg) in goldens() {
            let text = msg.to_string();
            assert!(
                !text.contains("/Users/dsteele") && !text.to_lowercase().contains("secret"),
                "{method} {kind:?} leaks a private path or secret-looking text"
            );
        }
    }

    /// The wire name of each `DelegateReason`. The `match` has no wildcard, so a
    /// new core variant fails compilation here until it is given a wire name
    /// (and then the schema enum test below fails until the schema has it).
    fn wire_name(r: treepool_core::types::DelegateReason) -> &'static str {
        use treepool_core::types::DelegateReason as R;
        match r {
            R::ForceFlag => "force_flag",
            R::ResetBranchFlag => "reset_branch_flag",
            R::OrphanFlag => "orphan_flag",
            R::NoCheckoutFlag => "no_checkout_flag",
            R::SparseCheckout => "sparse_checkout",
            R::PartialClone => "partial_clone",
            R::Submodules => "submodules",
            R::TransformingAttributes => "transforming_attributes",
            R::TransformingConfig => "transforming_config",
            R::PostCheckoutHook => "post_checkout_hook",
            R::HooksUnresolved => "hooks_unresolved",
            R::StaleFacts => "stale_facts",
            R::FactsUnavailable => "facts_unavailable",
            R::StartPointMoved => "start_point_moved",
            R::NoSource => "no_source",
            R::VolumeUnsupported => "volume_unsupported",
            R::VolumeUnknown => "volume_unknown",
        }
    }

    #[test]
    fn delegate_reason_wire_names_equal_the_schema_enum() {
        use treepool_core::types::DelegateReason as R;
        let all = [
            R::ForceFlag,
            R::ResetBranchFlag,
            R::OrphanFlag,
            R::NoCheckoutFlag,
            R::SparseCheckout,
            R::PartialClone,
            R::Submodules,
            R::TransformingAttributes,
            R::TransformingConfig,
            R::PostCheckoutHook,
            R::HooksUnresolved,
            R::StaleFacts,
            R::FactsUnavailable,
            R::StartPointMoved,
            R::NoSource,
            R::VolumeUnsupported,
            R::VolumeUnknown,
        ];
        let have: BTreeSet<&str> = all.into_iter().map(wire_name).collect();
        assert_eq!(have.len(), all.len(), "two reasons share a wire name");
        let s = schema();
        let want: BTreeSet<&str> = s["$defs"]["DelegateReason"]["enum"]
            .as_array()
            .expect("DelegateReason is a string enum")
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(have, want);
    }

    #[test]
    fn unmeasurable_is_required_in_every_space_object_and_delegations_in_status() {
        let s = schema();
        let space_required: Vec<&str> = s["$defs"]["WorktreeSpace"]["required"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert!(space_required.contains(&"unmeasurable"));
        let status_required = s["x-methods"]["diagnostics.status"]["result"]["required"]
            .as_array()
            .unwrap();
        assert!(status_required.iter().any(|v| v == "delegations"));
    }

    // ---- the stub itself ----

    fn stub() -> Stub {
        Stub::load(&default_golden_dir()).expect("stub loads goldens")
    }

    fn one(lines: Vec<String>) -> Value {
        assert_eq!(lines.len(), 1, "expected one reply, got {lines:?}");
        serde_json::from_str(&lines[0]).unwrap()
    }

    #[test]
    fn stub_answers_every_method_with_its_golden_and_the_request_id() {
        let stub = stub();
        let g = goldens();
        for method in METHODS {
            let mut req = g[&(method.to_string(), Kind::Request)].clone();
            req["id"] = json!(9000);
            let lines = stub.handle(&req.to_string());
            let first: Value = serde_json::from_str(&lines[0]).unwrap();
            let mut want = g[&(method.to_string(), Kind::Response)].clone();
            want["id"] = json!(9000);
            assert_eq!(first, want, "{method}");
        }
    }

    #[test]
    fn stub_follows_a_subscribe_response_with_every_notification() {
        let stub = stub();
        let g = goldens();
        let req = g[&("events.subscribe".to_string(), Kind::Request)].clone();
        let lines = stub.handle(&req.to_string());
        let notes: Vec<Value> = lines[1..]
            .iter()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let names: BTreeSet<&str> = notes
            .iter()
            .map(|n| n["method"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            BTreeSet::from([
                "events.attentionChanged",
                "events.repoChanged",
                "events.resync",
                "events.settingsChanged",
                "events.worktreeChanged"
            ])
        );
        assert!(notes.iter().all(|n| n.get("id").is_none()));
    }

    #[test]
    fn stub_refuses_a_wrong_or_missing_version_with_a_typed_error() {
        let stub = stub();
        let reply = one(stub.handle(
            r#"{"jsonrpc":"2.0","treepool":"treepool/9","id":7,"method":"repos.list","params":{}}"#,
        ));
        assert_eq!(reply["id"], 7);
        assert_eq!(reply["error"]["data"]["kind"], "unsupported_version");
        let reply =
            one(stub.handle(r#"{"jsonrpc":"2.0","id":8,"method":"repos.list","params":{}}"#));
        assert_eq!(reply["error"]["data"]["kind"], "unsupported_version");
    }

    #[test]
    fn stub_reports_transport_errors() {
        let stub = stub();
        assert_eq!(
            one(stub.handle("{not json"))["error"]["data"]["kind"],
            "parse_error"
        );
        assert_eq!(
            one(stub.handle("[1,2]"))["error"]["data"]["kind"],
            "invalid_request"
        );
        let unknown = r#"{"jsonrpc":"2.0","treepool":"treepool/0","id":3,"method":"nope.nothing","params":{}}"#;
        let reply = one(stub.handle(unknown));
        assert_eq!(reply["error"]["data"]["kind"], "method_not_found");
        assert_eq!(reply["id"], 3);
    }

    #[test]
    fn stub_never_answers_a_notification() {
        let stub = stub();
        let line = r#"{"jsonrpc":"2.0","treepool":"treepool/0","method":"repos.list","params":{}}"#;
        assert!(stub.handle(line).is_empty());
    }

    #[test]
    fn stub_error_member_selects_a_method_error_golden() {
        let stub = stub();
        let line = r#"{"jsonrpc":"2.0","treepool":"treepool/0","id":5,"method":"repos.remove","params":{"repo_id":"repo_a1b2c3"},"stub_error":"busy"}"#;
        let reply = one(stub.handle(line));
        assert_eq!(reply["id"], 5);
        assert_eq!(reply["error"]["data"]["kind"], "busy");
        let bad = line.replace("\"busy\"", "\"repo_not_found\"");
        assert_eq!(
            one(stub.handle(&bad))["error"]["data"]["kind"],
            "invalid_request"
        );
    }

    #[test]
    fn unknown_repo_id_is_a_typed_repo_not_found_error_for_get_and_set() {
        let s = schema();
        let errors = |m: &str| s["x-methods"][m]["errors"].clone();
        for method in ["settings.get", "settings.set"] {
            assert!(
                errors(method)
                    .as_array()
                    .unwrap()
                    .contains(&json!("repo_not_found")),
                "{method}"
            );
        }
        let line = r#"{"jsonrpc":"2.0","treepool":"treepool/0","id":6,"method":"settings.set","params":{"repo_override":{"repo_id":"repo_zzzzzz"}},"stub_error":"repo_not_found"}"#;
        let reply = one(stub().handle(line));
        assert_eq!(reply["id"], 6);
        assert_eq!(reply["error"]["data"]["kind"], "repo_not_found");
    }

    #[test]
    fn settings_get_accepts_an_optional_repo_id_and_nothing_else() {
        let s = schema();
        let g = goldens();
        let req = |kind: Kind| g[&("settings.get".to_string(), kind)].clone();
        assert_eq!(req(Kind::Request)["params"], json!({}));
        let with_id = req(Kind::RequestVariant("repo_override".into()));
        assert!(with_id["params"]["repo_id"].is_string());

        let mut m = with_id.clone();
        m["params"]["repo_id"] = json!("not-a-repo-id");
        let k = Kind::RequestVariant("repo_override".into());
        assert!(
            !problems(&s, "settings.get", &k, &m).is_empty(),
            "accepted a malformed repo_id"
        );
        let mut m = with_id;
        m["params"]["extra"] = json!(1);
        assert!(
            !problems(&s, "settings.get", &k, &m).is_empty(),
            "accepted an unknown param"
        );
    }

    #[test]
    fn settings_get_result_layers_default_and_override_for_every_overridable_setting() {
        let g = goldens();
        let pairs = [
            (Kind::Request, Kind::Response, None),
            (
                Kind::RequestVariant("repo_override".into()),
                Kind::ResponseVariant("repo_override".into()),
                Some(true),
            ),
            (
                Kind::RequestVariant("repo_inherits".into()),
                Kind::ResponseVariant("repo_inherits".into()),
                Some(false),
            ),
        ];
        for (rk, sk, overridden) in pairs {
            let req = &g[&("settings.get".to_string(), rk)];
            let res = &g[&("settings.get".to_string(), sk)]["result"];
            // repo_id echoes the request, and is null when none was given.
            assert_eq!(
                res["repo_id"],
                req["params"].get("repo_id").cloned().unwrap_or(Value::Null)
            );
            // Every setting that supports a per-repo override is layered.
            let layered = res["resolved"].as_object().unwrap();
            let names: BTreeSet<&str> = layered.keys().map(String::as_str).collect();
            assert_eq!(names, BTreeSet::from(["inactivity_days", "merge_target"]));
            for (name, v) in layered {
                let over = &v["repo_override"];
                if overridden != Some(true) {
                    assert!(over.is_null(), "{name}: override must be null");
                } else {
                    assert!(!over.is_null(), "{name}: golden should show an override");
                }
                // effective is the override when present, else the app default.
                if !over.is_null() {
                    assert_eq!(&v["effective"], over, "{name}");
                } else if name == "inactivity_days" {
                    assert_eq!(v["effective"], v["app_default"], "{name}");
                }
            }
            // The app default equals the app settings the same result carries.
            assert_eq!(
                layered["inactivity_days"]["app_default"],
                res["app"]["inactivity_days"]
            );
        }
    }

    #[test]
    fn stub_selects_the_settings_get_variant_by_params() {
        let stub = stub();
        let g = goldens();
        for (method, variant) in SETTINGS_GET_VARIANTS {
            let mut req = g[&(
                method.to_string(),
                Kind::RequestVariant(variant.to_string()),
            )]
                .clone();
            req["id"] = json!(77);
            let mut want = g
                .get(&(
                    method.to_string(),
                    Kind::ResponseVariant(variant.to_string()),
                ))
                .or_else(|| g.get(&(method.to_string(), Kind::Error(variant.to_string()))))
                .unwrap_or_else(|| panic!("no reply golden for {variant}"))
                .clone();
            want["id"] = json!(77);
            assert_eq!(one(stub.handle(&req.to_string())), want, "{variant}");
        }
        assert_eq!(
            one(stub.handle(
                &json!({"jsonrpc":"2.0","treepool":"treepool/0","id":78,
                        "method":"settings.get","params":{"repo_id":"repo_zzzzzz"}})
                .to_string()
            ))["error"]["data"]["kind"],
            "repo_not_found"
        );
    }

    #[test]
    fn stub_serves_goldens_over_a_unix_socket() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("t.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let stub = Arc::new(stub());
        std::thread::spawn(move || stub.serve(listener));

        let g = goldens();
        let mut conn = UnixStream::connect(&sock).unwrap();
        let mut reader = BufReader::new(conn.try_clone().unwrap());
        for method in ["repos.list", "worktrees.list"] {
            let req = &g[&(method.to_string(), Kind::Request)];
            writeln!(conn, "{req}").unwrap();
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let got: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(got, g[&(method.to_string(), Kind::Response)], "{method}");
        }
    }
}
