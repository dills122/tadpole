//! R1 (rename to Tadpole): the daemon's move of old-name state, change request
//! `docs/change-requests/r1-rename-to-tadpole.md` section 3 and 7.4, tests 1 and 2 of section
//! 3a. Disposable directories only; `$HOME` is never read or written.
//!
//! Old-format fixtures are written here with the old names on purpose: the file name
//! `legacy_names*` is on the allow-list of the grep test.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use tadpole_core::types::{BackendId, VolumeId};

use crate::migrate::{self, RepoMove};
use crate::registry::{derive_repo_id, Availability, Management, Registry, RepoRecord};
use crate::{prepare, Config};

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// A scratch root with a short path: Unix socket paths are limited to 104 bytes.
fn scratch() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("t")
        .tempdir_in("/tmp")
        .unwrap()
}

/// A content fingerprint for before/after comparisons (equality only, not a security hash).
fn sha(bytes: &[u8]) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    format!("{:016x}-{}", h.finish(), bytes.len())
}

/// Every entry below `dir`: relative path to a content hash (files), "dir" or "link".
fn tree(dir: &Path) -> BTreeMap<String, String> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        for e in fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            let rel = p.strip_prefix(base).unwrap().display().to_string();
            let m = fs::symlink_metadata(&p).unwrap();
            if m.file_type().is_symlink() {
                out.insert(rel, "link".into());
            } else if m.is_dir() {
                out.insert(rel, "dir".into());
                walk(base, &p, out);
            } else if !m.is_file() {
                out.insert(rel, "special".into());
            } else {
                out.insert(rel, sha(&fs::read(&p).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// An old-format `<common>/treepool` with every kind of content the old build wrote: a
/// marker, a journal with one unfinished creation, its operation record, the spool, a swap
/// directory and the dependency directory.
fn old_state(common: &Path, marker: &str) -> PathBuf {
    let dir = common.join("treepool"); // legacy-name: an old-layout fixture
    for sub in ["ops", "swap/op-1", "spool", "deps/seeds", "deps/stage"] {
        fs::create_dir_all(dir.join(sub)).unwrap();
    }
    fs::write(dir.join("enabled"), marker).unwrap();
    fs::write(dir.join("journal.log"), "op-1\tregister\tintent\n").unwrap();
    fs::write(
        dir.join("ops/op-1"),
        "worktree\t/w/x\nstaging\t/w/.treepool-stage-op-1\nkind\tcreate\n", // legacy-name: old op record
    )
    .unwrap();
    fs::write(dir.join("deps/seeds/a"), "seed").unwrap();
    fs::write(dir.join("spool/1"), "x").unwrap();
    dir
}

fn git_common(root: &Path, name: &str) -> PathBuf {
    let common = root.join(name).join(".git");
    fs::create_dir_all(&common).unwrap();
    common
}

// ---------------------------------------------------------------------------
// Per repository (CR 3 rules 1 and 2; test 1 and 2)
// ---------------------------------------------------------------------------

#[test]
fn an_old_layout_state_directory_moves_whole_with_every_byte_and_both_markers() {
    let root = scratch();
    for (name, marker) in [("enabled-repo", "enabled"), ("paused-repo", "paused\n")] {
        let common = git_common(root.path(), name);
        let old = old_state(&common, marker);
        let before = tree(&old);
        let marker_hash = sha(&fs::read(old.join("enabled")).unwrap());

        assert_eq!(migrate::migrate_repo(&common), RepoMove::Moved);

        assert!(!old.exists(), "the old directory is gone");
        let new = common.join("tadpole");
        assert_eq!(tree(&new), before, "nothing lost, nothing rewritten");
        assert_eq!(sha(&fs::read(new.join("enabled")).unwrap()), marker_hash);
        // Idempotent: a second start has nothing to do.
        assert_eq!(migrate::migrate_repo(&common), RepoMove::NothingToDo);
        assert!(!migrate::legacy_state_present(&common));
    }
}

#[test]
fn when_both_directories_exist_nothing_is_touched_and_the_repository_is_reported() {
    let root = scratch();
    let common = git_common(root.path(), "both");
    let old = old_state(&common, "enabled");
    let new = common.join("tadpole");
    fs::create_dir_all(&new).unwrap();
    fs::write(new.join("enabled"), "enabled").unwrap();
    let (old_before, new_before) = (tree(&old), tree(&new));

    assert!(matches!(
        migrate::migrate_repo(&common),
        RepoMove::NeedsAttention(_)
    ));

    assert_eq!((tree(&old), tree(&new)), (old_before, new_before));
    assert!(
        migrate::legacy_state_present(&common),
        "still reported while the old one exists"
    );
}

#[test]
fn an_old_entry_that_is_a_symlink_or_a_file_is_never_moved() {
    let root = scratch();
    for (i, make) in [
        (|p: &Path| std::os::unix::fs::symlink("/nonexistent", p).unwrap()) as fn(&Path),
        |p: &Path| fs::write(p, "x").unwrap(),
    ]
    .into_iter()
    .enumerate()
    {
        let common = git_common(root.path(), &format!("odd{i}"));
        make(&common.join("treepool")); // legacy-name: an odd old entry
        assert!(
            matches!(migrate::migrate_repo(&common), RepoMove::NeedsAttention(_)),
            "{i}"
        );
        assert!(!common.join("tadpole").exists(), "{i}");
        assert!(migrate::legacy_state_present(&common), "{i}");
    }
}

#[test]
fn a_repository_with_no_state_at_all_is_left_alone() {
    let root = scratch();
    let common = git_common(root.path(), "plain");
    assert_eq!(migrate::migrate_repo(&common), RepoMove::NothingToDo);
    assert!(
        !common.join("tadpole").exists(),
        "migration never creates state"
    );
}

// ---------------------------------------------------------------------------
// The registered repositories (CR 3 rule 1; 7.4)
// ---------------------------------------------------------------------------

fn repo_record(common: &Path) -> RepoRecord {
    RepoRecord {
        id: derive_repo_id(common),
        display_name: "r".into(),
        common_dir: common.to_path_buf(),
        primary_path: common.parent().unwrap().to_path_buf(),
        volume: VolumeId(7),
        volume_uuid: None,
        backend: BackendId::new("clone"),
        management: Management::Enabled,
        availability: Availability::Available,
    }
}

#[test]
fn every_registered_repository_is_moved_and_one_that_cannot_be_is_returned_by_id() {
    let root = scratch();
    let good = git_common(root.path(), "good");
    let paused = git_common(root.path(), "paused");
    let stuck = git_common(root.path(), "stuck");
    old_state(&good, "enabled");
    old_state(&paused, "paused");
    old_state(&stuck, "enabled");
    fs::create_dir_all(stuck.join("tadpole")).unwrap();
    let missing = root.path().join("gone/.git");

    let mut reg = Registry::open(&root.path().join("registry.db")).unwrap();
    for c in [&good, &paused, &stuck, &missing] {
        reg.upsert_repo(&repo_record(c)).unwrap();
    }

    let blocked = migrate::migrate_registered(&reg);

    assert!(good.join("tadpole/enabled").is_file() && !good.join("treepool").exists());
    assert!(paused.join("tadpole/enabled").is_file() && !paused.join("treepool").exists());
    assert_eq!(blocked.len(), 1, "{blocked:?}");
    assert_eq!(blocked[0].0, derive_repo_id(&stuck).as_str());
    assert!(stuck.join("treepool").is_dir(), "untouched");
}

#[test]
fn a_registered_repository_whose_common_dir_is_a_file_is_skipped() {
    let root = scratch();
    let good = git_common(root.path(), "good");
    old_state(&good, "enabled");
    let not_a_dir = root.path().join("not-a-directory");
    fs::write(&not_a_dir, "keep").unwrap();
    let mut reg = Registry::open(&root.path().join("registry.db")).unwrap();
    for c in [&good, &not_a_dir] {
        reg.upsert_repo(&repo_record(c)).unwrap();
    }

    let blocked = migrate::migrate_registered(&reg);

    assert!(blocked.is_empty(), "{blocked:?}");
    assert!(good.join("tadpole/enabled").is_file() && !good.join("treepool").exists());
    assert!(fs::symlink_metadata(&not_a_dir).unwrap().is_file());
    assert_eq!(fs::read_to_string(&not_a_dir).unwrap(), "keep");
    assert!(!not_a_dir.join("tadpole").exists());
}

// ---------------------------------------------------------------------------
// The per-user directory
// ---------------------------------------------------------------------------

struct Home {
    _tmp: tempfile::TempDir,
    home: PathBuf,
}

impl Home {
    fn new() -> Home {
        let tmp = scratch();
        let home = tmp.path().to_path_buf();
        fs::create_dir_all(home.join("Library/Application Support")).unwrap();
        Home { _tmp: tmp, home }
    }
    fn app(&self) -> PathBuf {
        self.home.join("Library/Application Support")
    }
    fn old(&self) -> PathBuf {
        self.app().join("Treepool") // legacy-name: the old per-user directory
    }
    fn new_dir(&self) -> PathBuf {
        self.app().join("Tadpole")
    }
    fn config(&self) -> Config {
        Config {
            socket: self.new_dir().join("tadpole.sock"),
            database: self.new_dir().join("registry.db"),
            live: crate::server::LiveConfig::default(),
        }
    }
}

/// Nothing moves or reads the old per-user directory any more (S147): no release ever wrote it.
#[test]
fn an_old_per_user_directory_is_left_alone_and_the_service_starts_without_it() {
    let h = Home::new();
    fs::create_dir_all(h.old()).unwrap();
    drop(Registry::open(&h.old().join("registry.db")).unwrap());
    fs::write(h.old().join("installed_at"), "1700000000\n").unwrap();
    let before = tree(&h.old());
    let (listener, reg) = prepare(&h.config()).expect("it starts");
    drop(listener);
    assert!(reg.repos().unwrap().is_empty());
    assert_eq!(tree(&h.old()), before);
}

// ---------------------------------------------------------------------------
// Names stored in places an old build already wrote (CR 1.7, test 13)
// ---------------------------------------------------------------------------

#[test]
fn an_old_lock_reason_is_still_recognised_as_ours_and_a_strangers_is_not() {
    use crate::collect::{is_own_lock_reason, LOCK_REASON};
    assert!(is_own_lock_reason(LOCK_REASON));
    assert!(is_own_lock_reason("treepool: removable volume")); // legacy-name: a lock an old build took
    assert!(is_own_lock_reason("treepool: removable volume (extra)")); // legacy-name
    assert!(!is_own_lock_reason("mine"));
    assert!(!is_own_lock_reason(""));
}

// ---- the marker writer next to old state (CR 3 rules 1 to 3) ---------------------------

#[test]
fn a_marker_is_never_written_when_old_and_new_state_both_exist() {
    // R1, CR 3 rule 2: ambiguous state is left alone and nothing is written.
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("treepool")).unwrap(); // legacy-name: unmoved old state
    fs::create_dir(dir.path().join("tadpole")).unwrap();
    assert!(crate::marker::write(dir.path(), crate::marker::Marker::Enabled).is_err());
    assert!(!dir.path().join("tadpole/enabled").exists());
    assert!(dir.path().join("treepool").is_dir()); // legacy-name
}

#[test]
fn old_state_next_to_no_new_state_is_moved_and_the_marker_written() {
    // A released repository keeps its old-name directory; enrolling it again must work.
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("treepool")).unwrap(); // legacy-name: state kept by `release`
    fs::write(dir.path().join("treepool/journal.log"), "kept").unwrap(); // legacy-name
    crate::marker::write(dir.path(), crate::marker::Marker::Enabled).unwrap();
    assert!(!dir.path().join("treepool").exists()); // legacy-name
    assert_eq!(
        crate::marker::read(dir.path()),
        Some(crate::marker::Marker::Enabled)
    );
    assert_eq!(
        fs::read(dir.path().join("tadpole/journal.log")).unwrap(),
        b"kept"
    );
}
