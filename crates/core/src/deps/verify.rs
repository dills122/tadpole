//! The seed marker, checking a seed before reuse, and rolling back what a run published
//! (design 4.1 marker, 4.3 steps 2 and 6, 5 "A writer touches the seed").

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Value};

use super::events::Reason;
use super::hash;
use super::key::DepsKey;
use super::pm::CheckVerdict;
use super::stage::{identity, Op, Store};

/// `marker.json` is never larger than this when read.
const MAX_MARKER_BYTES: u64 = 1 << 20;

/// What a seed's directory holds besides its `tree/`: written last, by rename; its presence
/// means the seed is complete.
#[derive(Debug, Clone, PartialEq)]
pub struct Marker {
    pub key: Value,
    pub key_hash: String,
    /// Project-relative target directories, sorted: `node_modules`, `packages/a/node_modules`.
    pub targets: Vec<String>,
    pub shape_hash: String,
    /// The shape hash of each target on its own (path relative to the project), so a single
    /// published directory can be compared with its seed.
    pub target_shapes: BTreeMap<String, String>,
    pub content_hash: String,
    pub entries: u64,
    pub bytes: u64,
    /// The package manager's end-of-install file seen at capture.
    pub end_artefact: String,
    /// The read-only check's verdict on the source at capture (design 4.4, differential).
    pub check_exit: Option<i32>,
    pub check_flags: BTreeSet<String>,
    /// Hash of the source's path, not the path.
    pub source_id: String,
    pub created_unix: u64,
    pub node_version: String,
    pub pm_version: String,
    pub tool: String,
}

impl Marker {
    pub fn to_json(&self) -> Value {
        json!({
            "version": 1,
            "key": self.key,
            "key_hash": self.key_hash,
            "targets": self.targets,
            "shape_hash": self.shape_hash,
            "target_shapes": self.target_shapes,
            "content_hash": self.content_hash,
            "entries": self.entries,
            "bytes": self.bytes,
            "end_artefact": self.end_artefact,
            "check": { "exit": self.check_exit, "flags": self.check_flags },
            "source_id": self.source_id,
            "created_unix": self.created_unix,
            "node_version": self.node_version,
            "pm_version": self.pm_version,
            "tool": self.tool,
        })
    }

    /// `None` for anything that is not a version 1 marker with every field of the right type.
    pub fn from_json(v: &Value) -> Option<Marker> {
        if v["version"].as_u64() != Some(1) {
            return None;
        }
        let s = |k: &str| v[k].as_str().map(str::to_string);
        let targets: Vec<String> = v["targets"]
            .as_array()?
            .iter()
            .map(|t| t.as_str().map(str::to_string))
            .collect::<Option<_>>()?;
        let target_shapes: BTreeMap<String, String> = v["target_shapes"]
            .as_object()?
            .iter()
            .map(|(k, h)| h.as_str().map(|h| (k.clone(), h.to_string())))
            .collect::<Option<_>>()?;
        let flags: BTreeSet<String> = v["check"]["flags"]
            .as_array()?
            .iter()
            .map(|t| t.as_str().map(str::to_string))
            .collect::<Option<_>>()?;
        Some(Marker {
            key: v["key"].clone(),
            key_hash: s("key_hash")?,
            targets,
            shape_hash: s("shape_hash")?,
            target_shapes,
            content_hash: s("content_hash")?,
            entries: v["entries"].as_u64()?,
            bytes: v["bytes"].as_u64()?,
            end_artefact: s("end_artefact")?,
            check_exit: v["check"]["exit"].as_i64().map(|n| n as i32),
            check_flags: flags,
            source_id: s("source_id")?,
            created_unix: v["created_unix"].as_u64()?,
            node_version: s("node_version")?,
            pm_version: s("pm_version")?,
            tool: s("tool")?,
        })
    }

    pub fn verdict(&self) -> CheckVerdict {
        CheckVerdict {
            exit: self.check_exit,
            flags: self.check_flags.clone(),
        }
    }
}

/// A target directory spelled the only way we accept: relative, plain components, ending in
/// `node_modules`.
pub fn valid_target(rel: &str) -> bool {
    let p = Path::new(rel);
    !rel.is_empty()
        && p.components().all(|c| matches!(c, Component::Normal(_)))
        && p.file_name().is_some_and(|n| n == "node_modules")
}

/// Reads and parses a seed's marker. `Ok(None)`: no marker file. A marker that is not a
/// regular file, is too large or does not parse is [`Reason::SeedIncomplete`].
pub fn read_marker(seed_dir: &Path) -> Result<Option<Marker>, Reason> {
    let p = seed_dir.join("marker.json");
    match fs::symlink_metadata(&p) {
        Ok(m) if m.is_file() && m.len() <= MAX_MARKER_BYTES => {}
        Ok(_) => return Err(Reason::SeedIncomplete),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let mut text = String::new();
    fs::File::open(&p)?
        .take(MAX_MARKER_BYTES)
        .read_to_string(&mut text)
        .map_err(|_| Reason::SeedIncomplete)?;
    let v: Value = serde_json::from_str(&text).map_err(|_| Reason::SeedIncomplete)?;
    let m = Marker::from_json(&v).ok_or(Reason::SeedIncomplete)?;
    let same_targets = m.target_shapes.keys().eq(m.targets.iter());
    if m.targets.is_empty() || !same_targets || !m.targets.iter().all(|t| valid_target(t)) {
        return Err(Reason::SeedIncomplete);
    }
    Ok(Some(m))
}

/// How much of a seed is read before it is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentMode {
    /// The content hash on every use (owner decision O4, safe default): a full read of the seed.
    Always,
    /// The shape hash only. **Accepts a same-size flipped bit** (spike, measured); for
    /// callers that verify content elsewhere, and for the test that shows exactly that.
    ShapeOnly,
}

/// Checks the seed for `key` and returns its marker: the directory exists, its marker parses
/// and names this exact key, the shape of `tree/` equals the marker's, and (per `mode`) the
/// content hash equals the marker's.
///
/// Reads only. Nothing is repaired: an invalid seed stays as it is until a sweep or eviction
/// removes it.
pub fn verify_seed(store: &Store, key: &DepsKey, mode: ContentMode) -> Result<Marker, Reason> {
    let dir = store.seed_dir(&key.hex());
    match fs::symlink_metadata(&dir) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Err(Reason::SeedIncomplete),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Reason::NoSeed),
        Err(e) => return Err(e.into()),
    }
    let marker = read_marker(&dir)?.ok_or(Reason::SeedIncomplete)?;
    if marker.key_hash != key.hex() || marker.key != key.to_json() {
        return Err(Reason::KeyDiffers);
    }
    let tree = dir.join("tree");
    let shape =
        hash::shapes(&tree, &marker.targets, false).map_err(|_| Reason::SeedShapeDiffers)?;
    if shape.combined != marker.shape_hash
        || shape.per_target != marker.target_shapes
        || shape.entries != marker.entries
        || shape.bytes != marker.bytes
    {
        return Err(Reason::SeedShapeDiffers);
    }
    if mode == ContentMode::Always {
        let c =
            hash::content(&tree, &marker.targets, false).map_err(|_| Reason::SeedContentDiffers)?;
        if c != marker.content_hash {
            return Err(Reason::SeedContentDiffers);
        }
    }
    Ok(marker)
}

/// A directory this run published into a worktree, as it was right after the rename.
#[derive(Debug, Clone)]
pub struct Published {
    /// The project directory the target lives under.
    pub base: PathBuf,
    /// The target relative to `base`, for example `packages/a/node_modules`.
    pub rel: String,
    /// `(device, inode, ctime seconds, ctime nanoseconds)` right after publication.
    pub id: (u64, u64, i64, i64),
    /// [`hash::fingerprint`] of the published directory right after the rename.
    pub fingerprint: String,
}

impl Published {
    pub fn path(&self) -> PathBuf {
        self.base.join(&self.rel)
    }
}

/// What a rollback did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RollbackReport {
    pub removed: u64,
    pub left_in_place: u64,
}

fn fingerprint_of(base: &Path, rel: &str) -> Option<String> {
    hash::fingerprint(base, rel).ok()
}

/// Removes the directories this run published **only if nothing touched them**: the device,
/// inode and change time still equal what was recorded, and the fingerprint (every entry's
/// size, inode and mtime) still equals the one taken at publication. Removal is a rename into the operation's stage directory (keeping the relative
/// path, so the fingerprint is comparable), a second fingerprint check on the moved directory, then
/// a delete there. A directory that fails any check stays where it is (and a moved one is
/// moved back without replacing anything): **never delete what a writer touched**. A writer
/// that starts in the window between the last check and the rename is not detectable here;
/// the window is two metadata walks wide.
pub fn rollback(op: &Op, published: &[Published]) -> RollbackReport {
    use super::clone::{FsOps, SysOps};
    let mut report = RollbackReport::default();
    for (i, p) in published.iter().enumerate() {
        let path = p.path();
        let untouched = identity(&path).is_ok_and(|id| id == p.id)
            && fingerprint_of(&p.base, &p.rel).is_some_and(|h| h == p.fingerprint);
        if !untouched {
            report.left_in_place += 1;
            continue;
        }
        let moved_base = op.dir.join(format!("rb{i}"));
        let moved = moved_base.join(&p.rel);
        let moved_ok = moved
            .parent()
            .is_some_and(|d| fs::create_dir_all(d).is_ok())
            && fs::rename(&path, &moved).is_ok();
        if !moved_ok {
            report.left_in_place += 1;
            continue;
        }
        let still = fs::symlink_metadata(&moved)
            .is_ok_and(|m| m.is_dir() && (m.dev(), m.ino()) == (p.id.0, p.id.1))
            && fingerprint_of(&moved_base, &p.rel).is_some_and(|h| h == p.fingerprint);
        if still {
            let _ = super::stage::force_remove(&moved_base);
            report.removed += 1;
        } else {
            // A writer got in: put it back, never over anything.
            let _ = SysOps.rename_excl(&moved, &path);
            report.left_in_place += 1;
        }
    }
    report
}
