//! Schema 2 has no volume table. A private app_setting per repository keeps
//! the full UUID across restarts without changing the integer device cache.
//! Like installed_at, these keys are never listed by the settings RPC.
use super::{
    parse_value, volume_from_sql, volume_to_sql, Registry, RegistryError, RepoRecord, Result,
};
use crate::volume::wire_id;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tadpole_core::types::{RepoId, VolumeId};

impl Registry {
    /// Run before the first client or reconcile pass. Probe outside SQLite,
    /// then publish the new keys, devices and minimums in one transaction.
    pub(crate) fn refresh_volumes(
        &mut self,
        probe: impl Fn(&Path) -> Option<(VolumeId, u128)>,
    ) -> Result<()> {
        let mut changes = Vec::new();
        for mut repo in self.repos()? {
            let Some((dev, uuid)) = probe(&repo.common_dir) else {
                continue;
            };
            // Another disk at a known path is not evidence of a move.
            if repo.volume_uuid.is_some_and(|known| known != uuid)
                || (repo.volume_uuid == Some(uuid) && repo.volume == dev)
            {
                continue;
            }
            let legacy = repo.volume_uuid.is_none().then_some(repo.volume);
            repo.volume = dev;
            repo.volume_uuid = Some(uuid);
            changes.push((repo, legacy));
        }
        if changes.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        for (repo, legacy) in changes {
            tx.execute(
                "UPDATE repository SET volume_id = ?2 WHERE repo_id = ?1",
                params![repo.id.as_str(), volume_to_sql(repo.volume)],
            )?;
            if legacy.is_some() {
                store(&tx, &repo, legacy)?;
            }
        }
        migrate_minimums(&tx)?;
        tx.commit()?;
        Ok(())
    }
}

pub(super) fn decode(text: &str) -> Result<u128> {
    parse_value(text)?["uuid"]
        .as_str()
        .filter(|s| s.len() == 32)
        .and_then(|s| u128::from_str_radix(s, 16).ok())
        .filter(|&id| id != 0)
        .ok_or_else(|| RegistryError::Corrupt("invalid volume UUID".into()))
}

pub(super) fn forget(conn: &Connection, id: &RepoId) -> Result<()> {
    conn.execute(
        "DELETE FROM app_setting WHERE key = 'volume_uuid:' || ?1",
        [id.as_str()],
    )?;
    Ok(())
}

pub(super) fn store(conn: &Connection, repo: &RepoRecord, legacy: Option<VolumeId>) -> Result<()> {
    let Some(uuid) = repo.volume_uuid else {
        return forget(conn, &repo.id);
    };
    // Keep the original association when only the live device changes. A
    // second repository with this old ID may still be offline at upgrade.
    let value = json!({"uuid": format!("{uuid:032x}"), "legacy": legacy.map(|v| wire_id(v, None))});
    conn.execute(
        "INSERT INTO app_setting (key,value) VALUES ('volume_uuid:' || ?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value
         WHERE json_extract(value, '$.uuid') != json_extract(excluded.value, '$.uuid')",
        params![repo.id.as_str(), value.to_string()],
    )?;
    Ok(())
}

/// Only rewrite an old key when every repository bearing it resolved to
/// one UUID. Two minimums that disagree must never silently replace each other.
pub(super) fn migrate_minimums(conn: &Connection) -> Result<()> {
    let Some(text) = conn
        .query_row(
            "SELECT value FROM app_setting WHERE key = 'low_space'",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    else {
        return Ok(());
    };
    let Ok(mut setting) = serde_json::from_str::<Value>(&text) else {
        return Ok(());
    };
    let Some(entries) = setting["volume_minimums"].as_array_mut() else {
        return Ok(());
    };
    if entries.is_empty() {
        return Ok(());
    }
    let mut aliases = BTreeMap::new();
    let mut query = conn.prepare(
        "SELECT r.volume_id, a.value FROM repository r LEFT JOIN app_setting a
         ON a.key = 'volume_uuid:' || r.repo_id",
    )?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let dev = volume_from_sql(row.get(0)?);
        let (old, new) = match row.get::<_, Option<String>>(1)? {
            None => (wire_id(dev, None), None),
            Some(text) => {
                let value = parse_value(&text)?;
                let Some(old) = value["legacy"].as_str() else {
                    continue;
                };
                (old.to_owned(), Some(wire_id(dev, Some(decode(&text)?))))
            }
        };
        let target = aliases.entry(old).or_insert_with(|| new.clone());
        if *target != new {
            *target = None;
        }
    }
    // Detect conflicting old keys (including an already saved UUID minimum)
    // before changing any entry. Preserve unrelated values and ordering.
    let mapped: BTreeSet<_> = aliases.values().flatten().map(String::as_str).collect();
    let mut minimums = BTreeMap::new();
    let mut conflicts = BTreeSet::new();
    for entry in entries.iter() {
        let (Some(key), Some(bytes)) = (
            entry["volume_id"].as_str(),
            entry["minimum_free_bytes"].as_u64(),
        ) else {
            return Ok(());
        };
        let target = aliases.get(key).and_then(Option::as_deref).unwrap_or(key);
        if minimums
            .insert(target.to_owned(), bytes)
            .is_some_and(|prev| prev != bytes)
        {
            conflicts.insert(target.to_owned());
        }
    }
    let mut changed = false;
    let mut seen = BTreeSet::new();
    entries.retain_mut(|entry| {
        let Some(key) = entry["volume_id"].as_str() else {
            return true;
        };
        let target = aliases.get(key).and_then(Option::as_deref).unwrap_or(key);
        if !mapped.contains(target) || conflicts.contains(target) {
            return true;
        }
        let first = seen.insert(target.to_owned());
        if target != key {
            changed = true;
            entry["volume_id"] = json!(target);
        }
        first
    });
    if changed {
        conn.execute(
            "UPDATE app_setting SET value = ?1 WHERE key = 'low_space'",
            [setting.to_string()],
        )?;
    }
    Ok(())
}
