//! A read-only view of one repository's seed store (Tier B item T2b, design sections 4.1, 6.3).
//!
//! [`status`] answers: how many seeds, how big, how old, and what the attempts in the `events`
//! log came to. It is what `treepool deps status` prints and what the daemon's coverage-style
//! count is built from.
//!
//! **Strictly read-only.** It does not take the store lock (opening the lock file would create
//! it), does not touch a `<key>.used` file, never creates a directory, never starts a process
//! and never follows a symlink: a `treepool`, `deps`, `seeds` or `events` path that is a symlink
//! makes the store [`StoreState::Unsafe`] and nothing under it is read. A seed counts only if
//! its marker reads and parses (`verify::read_marker`); anything else is "incomplete". The log
//! is read from its tail only ([`EVENTS_TAIL_BYTES`]) so a huge log costs bounded work.
//!
//! The byte figures are the **logical** sizes recorded in each marker. Physical sharing (what
//! deleting a seed would free) comes from the daemon's extent measurement, not from here.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use super::stage::Store;
use super::verify::read_marker;

/// How much of the end of the `events` log is read.
pub const EVENTS_TAIL_BYTES: u64 = 4 << 20;
/// Seed directories looked at (a store keeps a handful; this only bounds a damaged one).
const MAX_SEED_DIRS: usize = 1000;

/// What was found at `<git common dir>/treepool/deps`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreState {
    /// No store: Tier B has never written here.
    Absent,
    /// A real directory.
    Present,
    /// A path on the way is a symlink or not a directory. Nothing was read.
    Unsafe,
}

impl StoreState {
    pub fn as_str(self) -> &'static str {
        match self {
            StoreState::Absent => "absent",
            StoreState::Present => "present",
            StoreState::Unsafe => "unsafe",
        }
    }
}

/// One complete seed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedInfo {
    /// First 12 hex characters of the key hash (the directory name).
    pub key: String,
    pub entries: u64,
    /// Logical bytes recorded in the marker.
    pub bytes: u64,
    /// Number of `node_modules` directories in the seed.
    pub targets: u64,
    pub created_unix: u64,
    /// Time of the last use, from the `<key>.used` file; `None` if never used.
    pub last_used_unix: Option<u64>,
    pub node_version: String,
    pub pm_version: String,
}

/// What the `events` log says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EventCounts {
    /// Lines that parsed.
    pub lines: u64,
    /// Lines that did not parse (including a first line cut by the tail limit).
    pub unreadable_lines: u64,
    /// The log is longer than the tail that was read; counts cover the end of it only.
    pub truncated: bool,
    /// By outcome: `seeded`, `materialized`, `published_partial`, `rolled_back`, `refused`, ...
    pub outcomes: BTreeMap<String, u64>,
    /// Refused attempts by reason code (design 4.6).
    pub refusals: BTreeMap<String, u64>,
    pub last_unix: Option<u64>,
}

impl EventCounts {
    /// Count of one outcome, `0` if none.
    pub fn outcome(&self, name: &str) -> u64 {
        self.outcomes.get(name).copied().unwrap_or(0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub store: StoreState,
    /// Complete seeds, newest first.
    pub seeds: Vec<SeedInfo>,
    /// Seed directories without a readable marker, and `.partial` ones.
    pub incomplete_seeds: u64,
    /// Directories in `stage/` (an operation in progress or left behind).
    pub stage_dirs: u64,
    pub events: EventCounts,
    pub now_unix: u64,
}

impl Status {
    pub fn seed_bytes(&self) -> u64 {
        self.seeds.iter().map(|s| s.bytes).sum()
    }
    pub fn seed_entries(&self) -> u64 {
        self.seeds.iter().map(|s| s.entries).sum()
    }
    /// Age in seconds of the oldest and newest complete seed.
    pub fn oldest_seed_age_secs(&self) -> Option<u64> {
        self.seeds
            .iter()
            .map(|s| self.now_unix.saturating_sub(s.created_unix))
            .max()
    }
    pub fn newest_seed_age_secs(&self) -> Option<u64> {
        self.seeds
            .iter()
            .map(|s| self.now_unix.saturating_sub(s.created_unix))
            .min()
    }

    /// The document `treepool deps status --json` prints.
    pub fn to_json(&self) -> Value {
        json!({
            "store": self.store.as_str(),
            "seeds": self.seeds.iter().map(|s| json!({
                "key": s.key,
                "entries": s.entries,
                "bytes": s.bytes,
                "targets": s.targets,
                "created_unix": s.created_unix,
                "age_secs": self.now_unix.saturating_sub(s.created_unix),
                "last_used_unix": s.last_used_unix,
                "node_version": s.node_version,
                "pm_version": s.pm_version,
            })).collect::<Vec<_>>(),
            "seed_bytes": self.seed_bytes(),
            "seed_entries": self.seed_entries(),
            "incomplete_seeds": self.incomplete_seeds,
            "stage_dirs": self.stage_dirs,
            "events": {
                "lines": self.events.lines,
                "unreadable_lines": self.events.unreadable_lines,
                "truncated": self.events.truncated,
                "outcomes": self.events.outcomes,
                "refusals": self.events.refusals,
                "last_unix": self.events.last_unix,
            },
            "now_unix": self.now_unix,
        })
    }
}

/// The seed store of the repository whose Git common directory is `common_git_dir`.
pub fn status(common_git_dir: &Path, now: SystemTime) -> Status {
    status_with(common_git_dir, now, EVENTS_TAIL_BYTES)
}

/// Complete seeds and the count of incomplete ones, without reading the log. Cheap enough for
/// the daemon to call before every space scan.
pub fn seeds(common_git_dir: &Path) -> (StoreState, Vec<SeedInfo>, u64) {
    let store = Store::new(common_git_dir);
    let state = store_state(common_git_dir, &store);
    if state != StoreState::Present {
        return (state, Vec::new(), 0);
    }
    let (seeds, incomplete) = read_seeds(&store);
    (state, seeds, incomplete)
}

fn status_with(common_git_dir: &Path, now: SystemTime, tail_bytes: u64) -> Status {
    let store = Store::new(common_git_dir);
    let state = store_state(common_git_dir, &store);
    let now_unix = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut out = Status {
        store: state,
        seeds: Vec::new(),
        incomplete_seeds: 0,
        stage_dirs: 0,
        events: EventCounts::default(),
        now_unix,
    };
    if state != StoreState::Present {
        return out;
    }
    let (seeds, incomplete) = read_seeds(&store);
    out.seeds = seeds;
    out.incomplete_seeds = incomplete;
    out.stage_dirs = count_dirs(&store.stage());
    out.events = read_events(&store.events_file(), tail_bytes);
    out
}

/// `Present` only if `treepool` and `deps` are both real directories (not symlinks).
fn store_state(common_git_dir: &Path, store: &Store) -> StoreState {
    let mut state = StoreState::Absent;
    for p in [common_git_dir.join("treepool"), store.root().to_path_buf()] {
        match fs::symlink_metadata(&p) {
            Ok(m) if m.is_dir() => state = StoreState::Present,
            Ok(_) => return StoreState::Unsafe,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return StoreState::Absent,
            Err(_) => return StoreState::Unsafe,
        }
    }
    state
}

fn read_seeds(store: &Store) -> (Vec<SeedInfo>, u64) {
    let mut seeds = Vec::new();
    let mut incomplete = 0;
    // A symlinked `seeds` is not entered.
    if !fs::symlink_metadata(store.seeds()).is_ok_and(|m| m.is_dir()) {
        return (seeds, incomplete);
    }
    let Ok(rd) = fs::read_dir(store.seeds()) else {
        return (seeds, incomplete);
    };
    for e in rd.flatten().take(MAX_SEED_DIRS) {
        let name = e.file_name().to_string_lossy().into_owned();
        // `<key>.used` files carry the last-use time; only real directories are seeds.
        if !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        if name.ends_with(".partial") {
            incomplete += 1;
            continue;
        }
        match read_marker(&e.path()) {
            Ok(Some(m)) => {
                let last_used_unix = fs::metadata(store.used_file(&name))
                    .and_then(|md| md.modified())
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs());
                seeds.push(SeedInfo {
                    key: name.chars().take(12).collect(),
                    entries: m.entries,
                    bytes: m.bytes,
                    targets: m.targets.len() as u64,
                    created_unix: m.created_unix,
                    last_used_unix,
                    node_version: m.node_version,
                    pm_version: m.pm_version,
                });
            }
            Ok(None) | Err(_) => incomplete += 1,
        }
    }
    seeds.sort_by(|a, b| {
        b.created_unix
            .cmp(&a.created_unix)
            .then_with(|| a.key.cmp(&b.key))
    });
    (seeds, incomplete)
}

fn count_dirs(dir: &Path) -> u64 {
    if !fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
        return 0;
    }
    fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .count() as u64
        })
        .unwrap_or(0)
}

fn read_events(file: &Path, tail_bytes: u64) -> EventCounts {
    let mut out = EventCounts::default();
    // Not through a symlink, and only a regular file.
    let Ok(mut f) = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(file)
    else {
        return out;
    };
    let Ok(meta) = f.metadata() else { return out };
    if !meta.is_file() {
        return out;
    }
    let len = meta.len();
    let cut = len > tail_bytes;
    if cut {
        out.truncated = true;
        if f.seek(SeekFrom::Start(len - tail_bytes)).is_err() {
            return out;
        }
    }
    let mut buf = Vec::new();
    if f.take(tail_bytes).read_to_end(&mut buf).is_err() {
        return out;
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines = text.lines();
    if cut {
        // The first line of a tail is most likely a fragment: drop it, do not count it.
        lines.next();
    }
    for line in lines.filter(|l| !l.trim().is_empty()) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            out.unreadable_lines += 1;
            continue;
        };
        let Some(outcome) = v["outcome"].as_str() else {
            out.unreadable_lines += 1;
            continue;
        };
        out.lines += 1;
        *out.outcomes.entry(outcome.to_owned()).or_default() += 1;
        if outcome == "refused" {
            let reason = v["reason"].as_str().unwrap_or("unknown");
            *out.refusals.entry(reason.to_owned()).or_default() += 1;
        }
        if let Some(ts) = v["ts"].as_u64() {
            out.last_unix = Some(out.last_unix.map_or(ts, |t| t.max(ts)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deps::events::{self, Event, Kind};
    use crate::deps::verify::Marker;
    use std::collections::BTreeSet;
    use std::time::Duration;

    const NOW: u64 = 2_000_000;

    fn at(unix: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(unix)
    }

    fn marker(created: u64, entries: u64, bytes: u64) -> Marker {
        Marker {
            key: json!({}),
            key_hash: "k".into(),
            targets: vec!["node_modules".into(), "packages/a/node_modules".into()],
            shape_hash: "s".into(),
            target_shapes: [
                ("node_modules".to_owned(), "a".to_owned()),
                ("packages/a/node_modules".to_owned(), "b".to_owned()),
            ]
            .into(),
            content_hash: "c".into(),
            entries,
            bytes,
            end_artefact: "e".into(),
            check_exit: Some(0),
            check_flags: BTreeSet::new(),
            source_id: "src".into(),
            created_unix: created,
            node_version: "v20.1.0".into(),
            pm_version: "10.2.0".into(),
            tool: "t".into(),
        }
    }

    /// A complete seed directory (marker only; the tree is not needed to read status).
    fn seed(common: &Path, key: &str, m: &Marker) {
        let dir = Store::new(common).seed_dir(key);
        fs::create_dir_all(dir.join("tree")).unwrap();
        fs::write(dir.join("marker.json"), m.to_json().to_string()).unwrap();
    }

    fn store(common: &Path) -> Store {
        let s = Store::new(common);
        s.ensure().unwrap();
        s
    }

    fn event(outcome: &'static str, reason: Option<&str>) -> Event {
        let mut e = Event::new(Kind::Materialize, outcome);
        e.reason = reason.map(str::to_owned);
        e
    }

    /// Every path under `root` with its kind, size and mtime: what "read-only" must keep equal.
    fn snapshot(root: &Path) -> Vec<(String, bool, u64, SystemTime)> {
        fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, bool, u64, SystemTime)>) {
            let Ok(rd) = fs::read_dir(dir) else { return };
            for e in rd.flatten() {
                let m = fs::symlink_metadata(e.path()).unwrap();
                let rel = e
                    .path()
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                out.push((rel, m.is_dir(), m.len(), m.modified().unwrap()));
                if m.is_dir() {
                    walk(&e.path(), root, out);
                }
            }
        }
        let mut v = Vec::new();
        walk(root, root, &mut v);
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    #[test]
    fn no_store_is_absent_and_status_creates_nothing() {
        let d = tempfile::tempdir().unwrap();
        let st = status(d.path(), at(NOW));
        assert_eq!(st.store, StoreState::Absent);
        assert!(st.seeds.is_empty());
        assert_eq!(st.events, EventCounts::default());
        assert_eq!(
            fs::read_dir(d.path()).unwrap().count(),
            0,
            "nothing created"
        );
        // A `treepool` directory without `deps` is absent too, and stays as it is.
        fs::create_dir(d.path().join("treepool")).unwrap();
        assert_eq!(status(d.path(), at(NOW)).store, StoreState::Absent);
        assert_eq!(fs::read_dir(d.path().join("treepool")).unwrap().count(), 0);
    }

    #[test]
    fn seeds_are_counted_from_their_markers_newest_first() {
        let d = tempfile::tempdir().unwrap();
        store(d.path());
        seed(
            d.path(),
            &"a".repeat(64),
            &marker(NOW - 3 * 86_400, 1000, 5_000),
        );
        seed(d.path(), &"b".repeat(64), &marker(NOW - 60, 2000, 7_000));
        let st = status(d.path(), at(NOW));
        assert_eq!(st.store, StoreState::Present);
        assert_eq!(st.seeds.len(), 2);
        assert_eq!(st.seeds[0].key, "b".repeat(12));
        assert_eq!(st.seeds[0].targets, 2);
        assert_eq!(st.seed_bytes(), 12_000);
        assert_eq!(st.seed_entries(), 3000);
        assert_eq!(st.newest_seed_age_secs(), Some(60));
        assert_eq!(st.oldest_seed_age_secs(), Some(3 * 86_400));
        assert_eq!(st.seeds[1].pm_version, "10.2.0");
        assert_eq!(st.incomplete_seeds, 0);
    }

    #[test]
    fn a_seed_without_a_readable_marker_is_incomplete_never_counted() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path());
        seed(d.path(), &"a".repeat(64), &marker(NOW, 1, 1));
        // Partial, markerless, and corrupt marker.
        fs::create_dir_all(s.partial_dir(&"b".repeat(64)).join("tree")).unwrap();
        fs::create_dir_all(s.seed_dir(&"c".repeat(64))).unwrap();
        let bad = s.seed_dir(&"d".repeat(64));
        fs::create_dir_all(&bad).unwrap();
        fs::write(bad.join("marker.json"), b"{not json").unwrap();
        // A marker that is a symlink to a valid one is not followed.
        let target = s.seed_dir(&"a".repeat(64)).join("marker.json");
        let linked = s.seed_dir(&"e".repeat(64));
        fs::create_dir_all(&linked).unwrap();
        std::os::unix::fs::symlink(&target, linked.join("marker.json")).unwrap();
        let st = status(d.path(), at(NOW));
        assert_eq!(st.seeds.len(), 1);
        assert_eq!(st.incomplete_seeds, 4);
        assert_eq!(st.seed_bytes(), 1);
    }

    #[test]
    fn last_use_comes_from_the_used_file_and_is_not_created() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path());
        let key = "a".repeat(64);
        seed(d.path(), &key, &marker(NOW - 100, 1, 1));
        assert_eq!(status(d.path(), at(NOW)).seeds[0].last_used_unix, None);
        assert!(!s.used_file(&key).exists(), "status never marks a use");
        s.touch_used(&key);
        let used = status(d.path(), at(NOW)).seeds[0].last_used_unix;
        assert!(used.is_some_and(|t| t > 1_000_000_000), "{used:?}");
    }

    #[test]
    fn the_log_gives_outcome_and_refusal_counts() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path());
        let f = s.events_file();
        for (ts, ev) in [
            (10, event("seeded", None)),
            (11, event("materialized", None)),
            (12, event("materialized", None)),
            (13, event("refused", Some("scripts_needed"))),
            (14, event("refused", Some("scripts_needed"))),
            (15, event("refused", Some("key_differs"))),
            (16, event("rolled_back", Some("pm_check_failed"))),
        ] {
            events::append(&f, &ev, ts).unwrap();
        }
        // A line that is not JSON, and one that is JSON but not an event.
        let mut text = fs::read_to_string(&f).unwrap();
        text.push_str("garbage\n{\"x\":1}\n");
        fs::write(&f, text).unwrap();
        let ev = status(d.path(), at(NOW)).events;
        assert_eq!(ev.lines, 7);
        assert_eq!(ev.unreadable_lines, 2);
        assert_eq!(ev.outcome("seeded"), 1);
        assert_eq!(ev.outcome("materialized"), 2);
        assert_eq!(ev.outcome("refused"), 3);
        assert_eq!(ev.outcome("rolled_back"), 1);
        assert_eq!(ev.outcome("evicted"), 0);
        assert_eq!(ev.refusals.get("scripts_needed"), Some(&2));
        assert_eq!(ev.refusals.get("key_differs"), Some(&1));
        assert_eq!(ev.refusals.len(), 2, "only refused lines name a refusal");
        assert_eq!(ev.last_unix, Some(16));
        assert!(!ev.truncated);
    }

    #[test]
    fn a_long_log_is_read_from_its_tail_and_says_so() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path());
        let f = s.events_file();
        for i in 0..200u64 {
            events::append(&f, &event("materialized", None), i).unwrap();
        }
        let one_line = fs::metadata(&f).unwrap().len() / 200;
        let st = status_with(d.path(), at(NOW), one_line * 10 + one_line / 2);
        assert!(st.events.truncated);
        // The cut first line is dropped; the whole lines after it are counted.
        assert_eq!(st.events.lines, 10);
        assert_eq!(st.events.unreadable_lines, 0);
        assert_eq!(st.events.last_unix, Some(199));
    }

    #[test]
    fn a_symlinked_store_or_log_is_never_followed() {
        let d = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        // Elsewhere holds a real-looking store.
        let real = elsewhere.path().join("real");
        fs::create_dir_all(&real).unwrap();
        store(&real);
        seed(&real, &"a".repeat(64), &marker(NOW, 1, 1));
        events::append(&Store::new(&real).events_file(), &event("seeded", None), 1).unwrap();
        // 1. `treepool/deps` is a symlink to it.
        fs::create_dir(d.path().join("treepool")).unwrap();
        std::os::unix::fs::symlink(real.join("treepool/deps"), d.path().join("treepool/deps"))
            .unwrap();
        let st = status(d.path(), at(NOW));
        assert_eq!(st.store, StoreState::Unsafe);
        assert!(st.seeds.is_empty());
        assert_eq!(st.events.lines, 0);
        // 2. `treepool` itself is a symlink.
        let d2 = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(real.join("treepool"), d2.path().join("treepool")).unwrap();
        assert_eq!(status(d2.path(), at(NOW)).store, StoreState::Unsafe);
        // 3. A real store whose `events` and `seeds` are symlinks.
        let d3 = tempfile::tempdir().unwrap();
        let s3 = store(d3.path());
        std::os::unix::fs::symlink(Store::new(&real).events_file(), s3.events_file()).unwrap();
        fs::remove_dir(s3.seeds()).unwrap();
        std::os::unix::fs::symlink(Store::new(&real).seeds(), s3.seeds()).unwrap();
        let st3 = status(d3.path(), at(NOW));
        assert_eq!(st3.store, StoreState::Present);
        assert!(
            st3.seeds.is_empty(),
            "a symlinked seeds directory is not entered"
        );
        assert_eq!(st3.events.lines, 0, "a symlinked log is not read");
    }

    #[test]
    fn status_changes_nothing_in_the_store() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path());
        seed(d.path(), &"a".repeat(64), &marker(NOW, 5, 5));
        s.touch_used(&"a".repeat(64));
        fs::create_dir_all(s.partial_dir(&"b".repeat(64))).unwrap();
        fs::create_dir(s.stage().join("op-1")).unwrap();
        events::append(&s.events_file(), &event("seeded", None), 1).unwrap();
        let before = snapshot(d.path());
        assert!(before.iter().all(|e| e.0 != "treepool/deps/lock"));
        let st = status(d.path(), at(NOW));
        assert_eq!(st.stage_dirs, 1);
        assert_eq!(st.incomplete_seeds, 1);
        assert_eq!(
            snapshot(d.path()),
            before,
            "no file created, changed or touched"
        );
    }

    #[test]
    fn the_json_document_carries_the_counts() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path());
        seed(d.path(), &"a".repeat(64), &marker(NOW - 10, 5, 99));
        events::append(&s.events_file(), &event("refused", Some("no_pm")), NOW).unwrap();
        let v = status(d.path(), at(NOW)).to_json();
        assert_eq!(v["store"], "present");
        assert_eq!(v["seed_bytes"], 99);
        assert_eq!(v["seeds"][0]["age_secs"], 10);
        assert_eq!(v["events"]["outcomes"]["refused"], 1);
        assert_eq!(v["events"]["refusals"]["no_pm"], 1);
    }

    #[test]
    fn seeds_alone_skips_the_log() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path());
        seed(d.path(), &"a".repeat(64), &marker(NOW, 7, 9));
        events::append(&s.events_file(), &event("seeded", None), 1).unwrap();
        let (state, seeds, incomplete) = super::seeds(d.path());
        assert_eq!(
            (state, seeds.len(), incomplete),
            (StoreState::Present, 1, 0)
        );
        assert_eq!(seeds[0].entries, 7);
    }
}
