//! R1 (rename to Tadpole): the daemon's move of old-name state, change request
//! `docs/change-requests/r1-rename-to-tadpole.md` section 3 and 7.4 to 7.6, tests 1, 2, 7, 8,
//! 9, 11 and 12 of section 3a. Disposable directories only; `$HOME` is never read or written.
//!
//! Old-format fixtures are written here with the old names on purpose: the file name
//! `legacy_names*` is on the allow-list of the grep test.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};

use serde_json::json;
use tadpole_core::types::{
    BackendId, CommitId, Coverage, JournalEntry, JournalState, OpId, PendingReason, VolumeId,
};

use crate::migrate::{self, RepoMove, UserDirMove};
use crate::registry::{
    derive_repo_id, derive_worktree_id, Availability, Head, Management, Presence, Registry,
    RepoRecord, WorktreeRecord,
};
use crate::{start, Config};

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
// The per-user directory (CR 3 rule 6; 7.5, 7.6; tests 7, 8, 9, 11, 12)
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

const INSTALLED: i64 = 1_700_000_000;

/// A registry at `LATEST` holding every kind of row the old build wrote, and the sidecar.
fn populate_old_registry(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    let mut reg = Registry::open(&dir.join("registry.db")).unwrap();
    let common = dir.join("fixture-repo/.git");
    let repo = repo_record(&common);
    reg.upsert_repo(&repo).unwrap();
    for (i, coverage) in [
        Coverage::Managed,
        Coverage::Missed,
        Coverage::Unmanaged,
        Coverage::Unknown,
        Coverage::Pending {
            reason: PendingReason::Settling,
        },
    ]
    .into_iter()
    .enumerate()
    {
        let admin = format!("wt{i}");
        reg.upsert_worktree(&WorktreeRecord {
            id: derive_worktree_id(&repo.id, &admin),
            repo: repo.id.clone(),
            path: dir.join(format!("w{i}")),
            admin_id: admin,
            head: Head::Detached(CommitId::new(format!("{i:040x}"))),
            backend: BackendId::new("clone"),
            coverage,
            presence: Presence::Present,
            last_activity: Some(1_700_000_000 + i as i64),
        })
        .unwrap();
    }
    reg.set_app_setting("low_space", &json!({"mode": "warn"}))
        .unwrap();
    reg.set_repo_setting(&repo.id, "merge_target", &json!("main"))
        .unwrap();
    reg.append_journal(&JournalEntry {
        op_id: OpId::new("op-1"),
        step: "register".into(),
        state: JournalState::Intent,
    })
    .unwrap();
    reg.add_counter("c", 3).unwrap();
    reg.set_installed_at_once(INSTALLED).unwrap();
    drop(reg);
    fs::write(dir.join("installed_at"), format!("{INSTALLED}\n")).unwrap();
}

/// A logical dump of every table and `user_version`, hashed.
fn registry_dump(db: &Path) -> String {
    let conn =
        rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    let mut tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    tables.sort();
    let mut text = format!("user_version={version}\n");
    for t in tables {
        let mut stmt = conn
            .prepare(&format!("SELECT * FROM \"{t}\" ORDER BY 1, 2"))
            .unwrap();
        let cols = stmt.column_count();
        let rows = stmt
            .query_map([], |r| {
                (0..cols)
                    .map(|i| {
                        r.get::<_, rusqlite::types::Value>(i)
                            .map(|v| format!("{v:?}"))
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap();
        for row in rows {
            text.push_str(&format!("{t}: {:?}\n", row.unwrap()));
        }
    }
    sha(text.as_bytes())
}

#[test]
fn the_default_directory_moves_with_the_registry_intact_and_the_install_date_kept() {
    let h = Home::new();
    populate_old_registry(&h.old());
    let before = registry_dump(&h.old().join("registry.db"));
    let version_before = Registry::open(&h.old().join("registry.db"))
        .unwrap()
        .schema_version()
        .unwrap();
    fs::write(h.old().join("treepool.sock"), "stale").unwrap(); // legacy-name: a stale socket file

    let (listener, mut reg) = start(&h.config(), Some(&h.home)).expect("start after the move");
    drop(listener);

    assert!(!h.old().exists(), "the old directory is gone");
    assert!(
        !h.new_dir().join("treepool.sock").exists(),
        "the stale old socket file is deleted"
    ); // legacy-name
    assert_eq!(
        registry_dump(&h.new_dir().join("registry.db")),
        before,
        "full dump equal"
    );
    assert_eq!(
        reg.schema_version().unwrap(),
        version_before,
        "no migration ran"
    );
    assert_eq!(
        reg.installed_at().unwrap(),
        Some(INSTALLED),
        "registry date kept"
    );
    assert_eq!(
        fs::read_to_string(h.new_dir().join("installed_at"))
            .unwrap()
            .trim(),
        INSTALLED.to_string(),
        "sidecar date kept"
    );
    assert_eq!(reg.repos().unwrap().len(), 1);
    let _ = &mut reg;
}

#[test]
fn a_live_old_daemon_means_refuse_and_change_nothing() {
    let h = Home::new();
    populate_old_registry(&h.old());
    let _alive = UnixListener::bind(h.old().join("treepool.sock")).unwrap(); // legacy-name: the old daemon's socket
    let before = tree(&h.old());

    let r = migrate::migrate_if_default(&h.home, &h.config().socket, &h.config().database);

    assert!(matches!(r, Ok(UserDirMove::Refused(_))), "{r:?}");
    assert!(!h.new_dir().exists(), "no new directory");
    assert_eq!(tree(&h.old()).len(), before.len());
}

#[test]
fn an_empty_new_directory_is_still_a_migration_and_the_pre_created_files_follow() {
    // What `tadpole service start` and the tray create first (CR 7.5).
    let h = Home::new();
    populate_old_registry(&h.old());
    fs::create_dir_all(h.new_dir()).unwrap();
    for f in ["tadpoled.log", "tadpoled.pid", "tray.lock"] {
        fs::write(h.new_dir().join(f), f).unwrap();
    }
    let log_inode = fs::metadata(h.new_dir().join("tadpoled.log"))
        .unwrap()
        .ino();
    let before = registry_dump(&h.old().join("registry.db"));

    let r = migrate::migrate_if_default(&h.home, &h.config().socket, &h.config().database);

    assert_eq!(r, Ok(UserDirMove::Moved));
    assert!(!h.old().exists());
    assert!(
        !h.app().join("Tadpole.pre-migrate").exists(),
        "the aside directory is removed"
    );
    for f in ["tadpoled.log", "tadpoled.pid", "tray.lock"] {
        assert_eq!(fs::read_to_string(h.new_dir().join(f)).unwrap(), f, "{f}");
    }
    assert_eq!(
        fs::metadata(h.new_dir().join("tadpoled.log"))
            .unwrap()
            .ino(),
        log_inode,
        "same inode: the descriptor the CLI handed the daemon stays valid"
    );
    assert_eq!(
        registry_dump(&h.new_dir().join("registry.db")),
        before,
        "no state lost"
    );
}

#[test]
fn a_new_directory_that_already_holds_a_registry_is_never_merged_and_the_daemon_will_not_start() {
    let h = Home::new();
    populate_old_registry(&h.old());
    fs::create_dir_all(h.new_dir()).unwrap();
    fs::write(h.new_dir().join("registry.db"), "somebody's registry").unwrap();
    let (old_before, new_before) = (tree(&h.old()), tree(&h.new_dir()));

    let r = migrate::migrate_if_default(&h.home, &h.config().socket, &h.config().database);
    assert!(matches!(r, Ok(UserDirMove::NeedsAttention(_))), "{r:?}");
    assert_eq!(
        (tree(&h.old()), tree(&h.new_dir())),
        (old_before.clone(), new_before.clone())
    );

    // The negative of test 9: it must not open a fresh empty registry (that would record a
    // new install date and turn every existing worktree legacy). It stops with one line.
    let err = match start(&h.config(), Some(&h.home)) {
        Ok(_) => panic!("must refuse to start"),
        Err(e) => e,
    };
    assert!(!err.contains('\n'), "one line: {err}");
    assert!(
        err.contains("not starting"),
        "the line the daemon logs: {err}"
    );
    assert_eq!(
        (tree(&h.old()), tree(&h.new_dir())),
        (old_before, new_before)
    );
}

#[test]
fn every_file_that_counts_as_state_in_the_new_directory_blocks_the_migration() {
    for file in ["registry.db", "installed_at", "epochs.json", "tadpole.sock"] {
        let h = Home::new();
        populate_old_registry(&h.old());
        fs::create_dir_all(h.new_dir()).unwrap();
        fs::write(h.new_dir().join(file), "existing state").unwrap();
        let before = (tree(&h.old()), tree(&h.new_dir()));

        let r = migrate::migrate_if_default(&h.home, &h.config().socket, &h.config().database);

        assert!(
            matches!(r, Ok(UserDirMove::NeedsAttention(_))),
            "{file}: {r:?}"
        );
        assert_eq!(
            (tree(&h.old()), tree(&h.new_dir())),
            before,
            "{file}: nothing moved or set aside"
        );
        assert!(!h.app().join("Tadpole.pre-migrate").exists(), "{file}");
    }
}

#[test]
fn an_old_per_user_entry_that_is_a_file_or_symlink_is_never_moved() {
    for (i, make) in [
        (|p: &Path| std::os::unix::fs::symlink("/nonexistent", p).unwrap()) as fn(&Path),
        |p: &Path| fs::write(p, "x").unwrap(),
    ]
    .into_iter()
    .enumerate()
    {
        let h = Home::new();
        make(&h.old());
        let before = tree(&h.app());

        let r = migrate::migrate_if_default(&h.home, &h.config().socket, &h.config().database);

        assert!(
            matches!(r, Ok(UserDirMove::NeedsAttention(_))),
            "{i}: {r:?}"
        );
        assert_eq!(tree(&h.app()), before, "{i}: untouched");
        assert!(
            fs::symlink_metadata(h.old()).is_ok(),
            "{i}: Treepool still present"
        );
        assert!(
            fs::symlink_metadata(h.new_dir()).is_err(),
            "{i}: no Tadpole created"
        );
        assert!(
            !h.app().join("Tadpole.pre-migrate").exists(),
            "{i}: no aside directory"
        );
    }
}

#[test]
fn explicit_paths_outside_the_default_directory_never_migrate_anything() {
    let h = Home::new();
    populate_old_registry(&h.old());
    let elsewhere = h.home.join("svc");
    let before = tree(&h.old());

    for (socket, db) in [
        (elsewhere.join("s.sock"), elsewhere.join("r.db")),
        // Only one of the two in the default directory is not "both".
        (h.new_dir().join("tadpole.sock"), elsewhere.join("r.db")),
        (elsewhere.join("s.sock"), h.new_dir().join("registry.db")),
    ] {
        let r = migrate::migrate_if_default(&h.home, &socket, &db);
        assert_eq!(r, Ok(UserDirMove::NothingToDo), "{socket:?} {db:?}");
        assert_eq!(tree(&h.old()), before);
        assert!(!h.new_dir().exists());
    }

    // The default directory's exact paths do migrate.
    let r = migrate::migrate_if_default(&h.home, &h.config().socket, &h.config().database);
    assert_eq!(r, Ok(UserDirMove::Moved));
    assert!(!h.old().exists());
}

#[test]
fn a_crash_between_the_two_renames_is_repeated_from_the_start() {
    // CR 7.5: after step (a) the aside directory exists, `Tadpole/` does not and `Treepool/`
    // is intact. The next start finishes the job.
    let h = Home::new();
    populate_old_registry(&h.old());
    let aside = h.app().join("Tadpole.pre-migrate");
    fs::create_dir_all(&aside).unwrap();
    fs::write(aside.join("tadpoled.log"), "log").unwrap();
    let before = registry_dump(&h.old().join("registry.db"));

    let r = migrate::migrate_if_default(&h.home, &h.config().socket, &h.config().database);

    assert_eq!(r, Ok(UserDirMove::Moved));
    assert!(!aside.exists() && !h.old().exists());
    assert_eq!(
        fs::read_to_string(h.new_dir().join("tadpoled.log")).unwrap(),
        "log"
    );
    assert_eq!(registry_dump(&h.new_dir().join("registry.db")), before);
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

#[test]
fn a_crash_between_the_renames_followed_by_the_clis_new_files_still_finishes_and_loses_nothing() {
    // The real startup path after an interrupted move: the aside directory holds what the
    // first attempt set aside (plus earlier `.previous` files), `Treepool/` is intact, and
    // `tadpole service start` has made `Tadpole/` again with a new log, pid file and lock
    // (CR 7.5).
    let h = Home::new();
    populate_old_registry(&h.old());
    let aside = h.app().join("Tadpole.pre-migrate");
    fs::create_dir_all(&aside).unwrap();
    fs::write(aside.join("tadpoled.log"), "first attempt").unwrap();
    fs::write(aside.join("tadpoled.log.previous"), "older attempt").unwrap();
    fs::write(aside.join("tadpoled.log.previous.1"), "oldest attempt").unwrap();
    fs::write(aside.join("tray.lock"), "").unwrap();
    fs::create_dir_all(h.new_dir()).unwrap();
    fs::write(h.new_dir().join("tadpoled.log"), "second attempt").unwrap();
    fs::write(h.new_dir().join("tadpoled.pid"), "123").unwrap();
    let live_log = fs::metadata(h.new_dir().join("tadpoled.log"))
        .unwrap()
        .ino();
    let before = registry_dump(&h.old().join("registry.db"));

    // Through the daemon's own start, as `main` runs it.
    let (listener, _reg) = start(&h.config(), Some(&h.home)).expect("the retry must start");
    drop(listener);

    assert!(!h.old().exists() && !aside.exists());
    let log = h.new_dir().join("tadpoled.log");
    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        "second attempt",
        "the live file keeps its name"
    );
    assert_eq!(
        fs::metadata(&log).unwrap().ino(),
        live_log,
        "same inode: the open descriptor stays valid"
    );
    assert_eq!(
        fs::read_to_string(h.new_dir().join("tadpoled.log.previous")).unwrap(),
        "older attempt",
        "a file already at .previous is kept"
    );
    assert_eq!(
        fs::read_to_string(h.new_dir().join("tadpoled.log.previous.1")).unwrap(),
        "oldest attempt",
        "a file already at .previous.1 is kept"
    );
    assert_eq!(
        fs::read_to_string(h.new_dir().join("tadpoled.log.previous.2")).unwrap(),
        "first attempt",
        "the displaced log takes the next free name"
    );
    assert_eq!(
        fs::read_to_string(h.new_dir().join("tadpoled.pid")).unwrap(),
        "123"
    );
    assert!(h.new_dir().join("tray.lock").exists());
    assert_eq!(
        registry_dump(&h.new_dir().join("registry.db")),
        before,
        "no state lost"
    );
}

#[test]
fn a_live_new_tray_lock_keeps_the_canonical_name_when_the_old_directory_has_a_stale_one() {
    use std::os::fd::AsRawFd;
    // The old app left `tray.lock` behind (its descriptor closes on quit). A new tray opened
    // before the first new service start holds a lock on `Tadpole/tray.lock`.
    let h = Home::new();
    populate_old_registry(&h.old());
    fs::write(h.old().join("tray.lock"), "").unwrap();
    fs::create_dir_all(h.new_dir()).unwrap();
    let live = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(h.new_dir().join("tray.lock"))
        .unwrap();
    // SAFETY: a valid descriptor owned by `live`.
    assert_eq!(
        unsafe { libc::flock(live.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    let live_inode = live.metadata().unwrap().ino();

    let r = migrate::migrate_if_default(&h.home, &h.config().socket, &h.config().database);
    assert_eq!(r, Ok(UserDirMove::Moved));

    let canonical = h.new_dir().join("tray.lock");
    assert_eq!(
        fs::metadata(&canonical).unwrap().ino(),
        live_inode,
        "the live lock is canonical"
    );
    // A second new tray cannot take it.
    let second = fs::OpenOptions::new().write(true).open(&canonical).unwrap();
    // SAFETY: a valid descriptor owned by `second`.
    let got = unsafe { libc::flock(second.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    assert_eq!(got, -1, "the canonical lock is still held");
    assert!(
        h.new_dir().join("tray.lock.previous").exists(),
        "the stale old file is kept"
    );
    assert!(!h.old().exists() && !h.app().join("Tadpole.pre-migrate").exists());
    drop(live);
}
