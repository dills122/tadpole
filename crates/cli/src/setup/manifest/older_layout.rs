//! TEST FIXTURE: the writer of the older install record layout, as 0.1.0-alpha.4 and later had it until S147
//! for a rollback to alpha.2 or alpha.3 (#871). Setup no longer writes that layout (S147), but it
//! still reads it, because a Mac that went back once may have it. The tests of the reader make
//! their records with this code, moved here unchanged.

use std::collections::BTreeMap;

use serde_json::Value;

use super::records::{read_carried, v1_view, Origin, Records};
use super::{Carried, LauncherRecord, Manifest, PathLine, CARRIER_ID, PATH_LINE_MECHANISM};

/// Shell records in the version-1 layout (#871): what stays in `path_line` and `launchers`,
/// and the carrier entry for everything else (`None` when nothing needs it).
pub(crate) struct Split {
    pub path_line: Option<PathLine>,
    pub launchers: BTreeMap<String, LauncherRecord>,
    pub carrier: Option<Value>,
}

impl Records {
    /// The version-1 layout of these records, or why it would lose something. The one `legacy`
    /// line goes back into `path_line`, with the launchers that rely on it alone. Every other
    /// line and launcher goes into the carrier, unchanged, together with a copy of that single
    /// line: a version-1 `setup` may later replace `path_line`, and the copy keeps its record.
    /// Reading the result back gives the same records.
    pub(crate) fn split(&self) -> Result<Split, String> {
        if self.pending.is_some() {
            return Err("An interrupted PATH change needs review first. Preview the shell plan to resolve it.".into());
        }
        let legacy: Vec<_> = self
            .lines
            .iter()
            .filter(|(_, l)| l.origin == Origin::Legacy)
            .collect();
        if legacy.len() > 1 {
            return Err("More than one earlier PATH line needs review first.".into());
        }
        let legacy = legacy.first().copied();
        let path_line = legacy.map(|(file, l)| PathLine {
            file: file.clone(),
            line: l.line.clone(),
            created: l.created,
            by_launchers: !l.setup,
            added_newline: None,
        });
        let mut launchers = BTreeMap::new();
        let mut carried = Records::default();
        for (id, d) in &self.launchers {
            let only_legacy = legacy.filter(|(file, _)| {
                d.unresolved.is_none() && d.files.len() == 1 && d.files.contains(*file)
            });
            let single = match (&d.unresolved, only_legacy) {
                (Some((file, line)), _) => Some((file.clone(), line.clone())),
                (None, Some((file, l))) => Some((file.clone(), l.line.clone())),
                _ => None,
            };
            match single {
                Some((file, line)) => {
                    launchers.insert(
                        id.clone(),
                        LauncherRecord {
                            mechanism: PATH_LINE_MECHANISM.into(),
                            file,
                            line,
                            set_up_at: d.set_up_at.clone(),
                            relaunch_required: d.relaunch_required,
                        },
                    );
                }
                None => {
                    carried.launchers.insert(id.clone(), d.clone());
                }
            }
        }
        for (file, l) in &self.lines {
            if l.origin != Origin::Legacy {
                carried.lines.insert(file.clone(), l.clone());
            }
        }
        let carrier = (!carried.lines.is_empty() || !carried.launchers.is_empty()).then(|| {
            let mut single = Records::default();
            if let Some((file, l)) = legacy {
                single.lines.insert(file.clone(), l.clone());
            }
            serde_json::json!({
                "mechanism": super::CARRIER_MECHANISM,
                "records": carried.json(),
                "single": single.json()["lines"],
            })
        });
        let back = match &carrier {
            Some(entry) => read_carried(path_line.as_ref(), &launchers, entry),
            None => Some(v1_view(path_line.as_ref(), &launchers)),
        };
        if back.as_ref() != Some(self) {
            return Err(
                "These PATH records cannot be kept in the older layout. Stay on this version."
                    .into(),
            );
        }
        Ok(Split {
            path_line,
            launchers,
            carrier,
        })
    }
}

impl Manifest {
    /// Hand the shell records back in the version-1 layout, for a rollback to a helper that
    /// keeps unknown launcher entries (#871). Refuses, changing nothing, when the records cannot
    /// be expressed that way without losing something. When nothing needs the carrier, the
    /// record becomes a plain version-1 record.
    pub fn project_v1(&mut self) -> Result<(), String> {
        let Some(records) = &self.records else {
            return Ok(());
        };
        let split = records.split()?;
        let mut plain = self.clone();
        plain.records = None;
        plain.carried = None;
        plain.appended = false;
        plain.path_line = split.path_line;
        plain.launchers = split.launchers;
        if split.carrier.is_none() {
            *self = plain;
            return Ok(());
        }
        let doc = plain.to_json();
        let mut launchers = doc["launchers"].as_object().cloned().unwrap_or_default();
        for id in self.foreign.keys() {
            launchers.remove(id);
        }
        launchers.insert(CARRIER_ID.into(), split.carrier.unwrap_or_default());
        self.carried = Some(Carried {
            path_line: doc["path_line"].clone(),
            launchers,
        });
        self.path_line = None;
        self.appended = false;
        self.launchers.clear();
        Ok(())
    }
}
