//! Low-space setting (backlog item 4.2; owner decision [S43], scenario S11).
//!
//! **Warn by default. An optional minimum free-space setting per volume.** This module
//! parses the stored `app.low_space` setting (`{"mode", "volume_minimums"}`) into a
//! [`Policy`]. `repos.list` uses it to mark a volume as low on space.
//!
//! The admission engine that answered allow, warn or decline for one new request was
//! never called. The owner decided on 2026-12-14 (brief item 13) to archive it by tag and
//! delete it; it was removed on 2026-12-17 (tag `archive/low-space-admission-2026-12-17`).
//! The frozen schema setting and the `low_space` error kind stay.

use std::collections::BTreeMap;

use serde_json::Value;
use tadpole_core::types::VolumeId;

/// How the stored setting reacts below a minimum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Warn,
    Decline,
}

/// The stored `app.low_space` setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    #[allow(dead_code)] // Parsed and checked; only tests read it now the admission engine is gone.
    mode: Mode,
    /// Wire volume id (`vol_<hex>`) to minimum free bytes.
    minimums: BTreeMap<String, u64>,
}

impl Default for Policy {
    /// Warn, no minimums: the owner's default [S43].
    fn default() -> Self {
        Self {
            mode: Mode::Warn,
            minimums: BTreeMap::new(),
        }
    }
}

/// The stored setting is not the shape the schema allows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadSetting(pub String);

impl Policy {
    /// Read the setting the registry stores (`{"mode", "volume_minimums"}`). A missing
    /// value is the default; a malformed one is an error, never a silent default that
    /// would turn a configured decline into a warn.
    pub fn from_setting(v: Option<&Value>) -> Result<Self, BadSetting> {
        let Some(v) = v else {
            return Ok(Self::default());
        };
        let bad = |why: &str| BadSetting(format!("app.low_space: {why}"));
        let obj = v.as_object().ok_or_else(|| bad("not an object"))?;
        let mode = match obj.get("mode").and_then(Value::as_str) {
            Some("warn") => Mode::Warn,
            Some("decline") => Mode::Decline,
            _ => return Err(bad("mode must be warn or decline")),
        };
        let mut minimums = BTreeMap::new();
        for e in obj
            .get("volume_minimums")
            .and_then(Value::as_array)
            .ok_or_else(|| bad("volume_minimums must be a list"))?
        {
            let id = e.get("volume_id").and_then(Value::as_str);
            let min = e.get("minimum_free_bytes").and_then(Value::as_u64);
            let (Some(id), Some(min)) = (id, min) else {
                return Err(bad("each minimum needs a volume_id and whole bytes"));
            };
            // A later entry for the same volume replaces an earlier one.
            minimums.insert(id.to_owned(), min);
        }
        Ok(Self { mode, minimums })
    }

    #[cfg(test)]
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Whether any volume has a minimum. Without one, nothing is ever "low" and nothing
    /// needs asking about free space.
    pub fn has_minimums(&self) -> bool {
        !self.minimums.is_empty()
    }

    pub fn minimum_for(&self, volume: VolumeId) -> Option<u64> {
        self.minimums.get(&wire_id(volume)).copied()
    }
}

/// Same text the daemon puts on the wire (`vol_<hex>`); `repos.rs` keeps the original.
fn wire_id(v: VolumeId) -> String {
    format!("vol_{:x}", v.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MIB: u64 = 1024 * 1024;
    const VOL: VolumeId = VolumeId(0x2a);
    const OTHER: VolumeId = VolumeId(7);

    fn setting(mode: &str, mins: &[(&str, u64)]) -> Value {
        json!({
            "mode": mode,
            "volume_minimums": mins
                .iter()
                .map(|(v, b)| json!({"volume_id": v, "minimum_free_bytes": b}))
                .collect::<Vec<_>>(),
        })
    }

    fn policy(mode: &str, mins: &[(&str, u64)]) -> Policy {
        Policy::from_setting(Some(&setting(mode, mins))).unwrap()
    }

    // --- defaults and parsing -------------------------------------------------------

    #[test]
    fn the_default_is_warn_with_no_minimum() {
        let p = Policy::default();
        assert_eq!(p.mode(), Mode::Warn);
        assert_eq!(p.minimum_for(VOL), None);
        assert_eq!(Policy::from_setting(None).unwrap(), p);
        // The value the daemon seeds for an unset setting parses to the default.
        let seeded = json!({"mode": "warn", "volume_minimums": []});
        assert_eq!(Policy::from_setting(Some(&seeded)).unwrap(), p);
    }

    #[test]
    fn a_malformed_setting_is_an_error_not_a_default() {
        for bad in [
            json!("warn"),
            json!({"mode": "panic", "volume_minimums": []}),
            json!({"volume_minimums": []}),
            json!({"mode": "decline"}),
            json!({"mode": "decline", "volume_minimums": [{"volume_id": "vol_1"}]}),
            json!({"mode": "decline", "volume_minimums": [{"volume_id": "vol_1", "minimum_free_bytes": -1}]}),
            json!({"mode": "decline", "volume_minimums": [{"minimum_free_bytes": 1}]}),
            json!({"mode": "decline", "volume_minimums": [{"volume_id": 1, "minimum_free_bytes": 1}]}),
        ] {
            assert!(Policy::from_setting(Some(&bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn minimums_are_per_volume() {
        let p = policy("decline", &[("vol_2a", 10 * MIB)]);
        assert_eq!(p.minimum_for(VOL), Some(10 * MIB));
        assert_eq!(p.minimum_for(OTHER), None);
    }

    #[test]
    fn a_later_minimum_for_the_same_volume_replaces_an_earlier_one() {
        let dup = json!({
            "mode": "decline",
            "volume_minimums": [
                {"volume_id": "vol_2a", "minimum_free_bytes": 1},
                {"volume_id": "vol_2a", "minimum_free_bytes": 2},
            ],
        });
        let p = Policy::from_setting(Some(&dup)).unwrap();
        assert_eq!(
            p.minimum_for(VOL),
            Some(2),
            "a later entry for the same volume replaces an earlier one"
        );
    }
}
