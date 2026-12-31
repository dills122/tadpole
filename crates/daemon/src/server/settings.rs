//! Answers `settings.get` and `settings.set`: the defaults, the checks and the write.
//!
//! A write reads the policies it replaces in the same registry hold, so that
//! `announce_rejudged` can tell which repositories are judged differently now. Everything that
//! is announced goes out after that hold.

use serde_json::{json, Map, Value};
use tadpole_core::types::RepoId;

use super::call::{id_with_prefix, unknown_keys, Call, Reply};
use super::error::RpcError;
use super::events::Topic;
use super::{lock, Server};
use crate::registry::{Registry, RegistryError, RepoSettingsChange, SettingsChange};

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

impl Server {
    // ---- settings.get -------------------------------------------------------

    pub(super) fn settings_get(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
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

    pub(super) fn settings_set(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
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
}
