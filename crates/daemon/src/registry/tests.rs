//! Registry tests. Every database lives in a temp directory.

use super::*;
use serde_json::json;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use tadpole_core::backend::JournalReader;
use tadpole_core::types::{
    BackendId, CommitId, Coverage, JournalEntry, JournalState, OpId, PendingReason, RepoId,
    VolumeId,
};

fn commit(n: u8) -> CommitId {
    CommitId::new(format!("{n:040x}"))
}

fn open(dir: &Path) -> Registry {
    Registry::open(&dir.join("registry.db")).expect("open registry")
}

fn defaults() -> RebuildDefaults {
    RebuildDefaults {
        backend: BackendId::new("clone"),
    }
}

fn wt(path: &str, admin: Option<&str>, head: Head, presence: Presence) -> WorktreeFacts {
    WorktreeFacts {
        path: PathBuf::from(path),
        admin_id: admin.map(str::to_owned),
        head,
        presence,
    }
}

/// Hand-built facts: one repo with a main checkout and three linked worktrees (branch,
/// detached, unborn), awkward paths, a missing checkout; one repo on an offline volume.
fn hand_built_facts() -> GitFacts {
    GitFacts {
        repos: vec![
            RepoFacts {
                common_dir: PathBuf::from("/work/acme web/.git"),
                primary_path: PathBuf::from("/work/acme web"),
                volume: VolumeId(16777230),
                volume_uuid: None,
                availability: Availability::Available,
                worktrees: vec![
                    wt(
                        "/work/acme web",
                        None,
                        Head::Branch {
                            name: "main".into(),
                            commit: Some(commit(1)),
                        },
                        Presence::Present,
                    ),
                    wt(
                        "/work/acme web-wt/fix login",
                        Some("fix-login"),
                        Head::Branch {
                            name: "fix-login".into(),
                            commit: Some(commit(2)),
                        },
                        Presence::Present,
                    ),
                    wt(
                        "/work/acme web-wt/caf\u{e9}",
                        Some("cafe"),
                        Head::Detached(commit(3)),
                        Presence::Present,
                    ),
                    wt(
                        "/work/acme web-wt/gone",
                        Some("gone"),
                        Head::Branch {
                            name: "topic".into(),
                            commit: None,
                        },
                        Presence::Missing,
                    ),
                ],
            },
            RepoFacts {
                common_dir: PathBuf::from("/Volumes/Work/lib/.git"),
                primary_path: PathBuf::from("/Volumes/Work/lib"),
                volume: VolumeId(42),
                volume_uuid: None,
                availability: Availability::VolumeOffline,
                worktrees: vec![wt(
                    "/Volumes/Work/lib",
                    None,
                    Head::Branch {
                        name: "main".into(),
                        commit: Some(commit(9)),
                    },
                    Presence::VolumeOffline,
                )],
            },
        ],
    }
}

fn acme_id() -> RepoId {
    derive_repo_id(Path::new("/work/acme web/.git"))
}

fn lib_id() -> RepoId {
    derive_repo_id(Path::new("/Volumes/Work/lib/.git"))
}

fn delete_database(dir: &Path) {
    for name in ["registry.db", "registry.db-wal", "registry.db-shm"] {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

// ---- migrations -----------------------------------------------------------

#[test]
fn open_creates_latest_schema_in_wal_mode() {
    let dir = tempfile::tempdir().unwrap();
    let reg = open(dir.path());
    assert_eq!(reg.schema_version().unwrap(), schema::LATEST);
    assert_eq!(reg.journal_mode().unwrap().to_lowercase(), "wal");
    for table in [
        "repository",
        "worktree",
        "pending_adoption",
        "journal",
        "app_setting",
        "repo_setting",
        "counter",
    ] {
        assert!(reg.table_exists(table).unwrap(), "missing table {table}");
    }
}

#[test]
fn journal_commits_are_fully_synced() {
    // The journal is a write-ahead intent log: a committed Intent must survive power loss.
    let dir = tempfile::tempdir().unwrap();
    let reg = open(dir.path());
    assert_eq!(reg.pragma_int("synchronous").unwrap(), 2, "FULL");
    assert_eq!(reg.pragma_int("fullfsync").unwrap(), 1);
    assert_eq!(reg.pragma_int("checkpoint_fullfsync").unwrap(), 1);
}

#[test]
fn migrate_up_is_a_no_op_when_another_connection_already_migrated() {
    // Two opens race: the second must not fail on CREATE TABLE.
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("registry.db");
    let a = rusqlite::Connection::open(&db).unwrap();
    let b = rusqlite::Connection::open(&db).unwrap();
    schema::migrate_up(&a, &schema::MIGRATIONS, schema::LATEST).unwrap();
    // `b` has not read the version yet; it must see the finished schema.
    schema::migrate_up(&b, &schema::MIGRATIONS, schema::LATEST).unwrap();
    assert_eq!(schema::user_version(&b).unwrap(), schema::LATEST);
}

#[test]
fn migrate_down_removes_everything_and_up_again_works() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    reg.migrate_down(0).unwrap();
    assert_eq!(reg.schema_version().unwrap(), 0);
    assert!(!reg.table_exists("repository").unwrap());
    assert!(!reg.table_exists("journal").unwrap());
    reg.migrate_up().unwrap();
    assert_eq!(reg.schema_version().unwrap(), schema::LATEST);
    assert!(reg.table_exists("journal").unwrap());
}

#[test]
fn stepwise_migrations_keep_data_in_untouched_tables() {
    use rusqlite::Connection;
    let migrations = [
        schema::Migration {
            up: "CREATE TABLE a (x INTEGER NOT NULL);",
            down: "DROP TABLE a;",
        },
        schema::Migration {
            up: "ALTER TABLE a ADD COLUMN y INTEGER NOT NULL DEFAULT 7;",
            down: "ALTER TABLE a DROP COLUMN y;",
        },
    ];
    let dir = tempfile::tempdir().unwrap();
    let conn = Connection::open(dir.path().join("m.db")).unwrap();
    schema::migrate_up(&conn, &migrations, 1).unwrap();
    conn.execute("INSERT INTO a (x) VALUES (1)", []).unwrap();
    schema::migrate_up(&conn, &migrations, 2).unwrap();
    let y: i64 = conn.query_row("SELECT y FROM a", [], |r| r.get(0)).unwrap();
    assert_eq!(y, 7);
    schema::migrate_down(&conn, &migrations, 1).unwrap();
    assert_eq!(schema::user_version(&conn).unwrap(), 1);
    let x: i64 = conn.query_row("SELECT x FROM a", [], |r| r.get(0)).unwrap();
    assert_eq!(x, 1);
    schema::migrate_down(&conn, &migrations, 0).unwrap();
    assert_eq!(schema::user_version(&conn).unwrap(), 0);
}

#[test]
fn failed_migration_rolls_back_and_keeps_version() {
    use rusqlite::Connection;
    let migrations = [
        schema::Migration {
            up: "CREATE TABLE a (x INTEGER);",
            down: "DROP TABLE a;",
        },
        schema::Migration {
            up: "CREATE TABLE b (x INTEGER); CREATE TABLE a (x INTEGER);",
            down: "DROP TABLE b;",
        },
    ];
    let dir = tempfile::tempdir().unwrap();
    let conn = Connection::open(dir.path().join("m.db")).unwrap();
    assert!(schema::migrate_up(&conn, &migrations, 2).is_err());
    assert_eq!(schema::user_version(&conn).unwrap(), 1);
    let b: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name = 'b'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(b, 0, "half-applied step must roll back");
}

#[test]
fn refuses_database_from_a_newer_schema() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("registry.db");
    drop(Registry::open(&db).unwrap());
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(&format!("PRAGMA user_version = {}", schema::LATEST + 1))
        .unwrap();
    drop(conn);
    match Registry::open(&db) {
        Err(RegistryError::SchemaTooNew { found, supported }) => {
            assert_eq!(found, schema::LATEST + 1);
            assert_eq!(supported, schema::LATEST);
        }
        other => panic!("expected SchemaTooNew, got {:?}", other.map(|_| ())),
    }
}

// ---- repositories and worktrees -------------------------------------------

fn repo_record(common: &str) -> RepoRecord {
    let common_dir = PathBuf::from(common);
    RepoRecord {
        id: derive_repo_id(&common_dir),
        display_name: "acme".into(),
        primary_path: common_dir.parent().unwrap().to_path_buf(),
        common_dir,
        volume: VolumeId(u64::MAX - 3),
        volume_uuid: None,
        backend: BackendId::new("clone"),
        management: Management::Enabled,
        availability: Availability::Available,
    }
}

fn worktree_record(repo: &RepoRecord, admin: &str, path: &Path) -> WorktreeRecord {
    WorktreeRecord {
        id: derive_worktree_id(&repo.id, admin),
        repo: repo.id.clone(),
        path: path.to_path_buf(),
        admin_id: admin.to_owned(),
        head: Head::Detached(commit(5)),
        backend: BackendId::new("clone"),
        coverage: Coverage::Pending {
            reason: PendingReason::Settling,
        },
        presence: Presence::Present,
        last_activity: Some(1_700_000_000),
    }
}

#[test]
fn ids_are_stable_and_match_the_schema_pattern() {
    let a = derive_repo_id(Path::new("/a/.git"));
    assert_eq!(a, derive_repo_id(Path::new("/a/.git")));
    assert_ne!(a, derive_repo_id(Path::new("/b/.git")));
    assert!(a.as_str().starts_with("repo_"));
    assert!(a.as_str()[5..].chars().all(|c| c.is_ascii_alphanumeric()));
    let w = derive_worktree_id(&a, "fix");
    assert!(w.as_str().starts_with("wt_"));
    assert_ne!(w, derive_worktree_id(&a, "main"));
    assert_ne!(
        w,
        derive_worktree_id(&derive_repo_id(Path::new("/b/.git")), "fix")
    );
}

#[test]
fn repo_and_worktree_round_trip_exactly() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let repo = repo_record("/work/acme web/.git");
    reg.upsert_repo(&repo).unwrap();
    assert_eq!(reg.repo(&repo.id).unwrap(), Some(repo.clone()));

    let nfc = worktree_record(&repo, "nfc", Path::new("/w/caf\u{e9}"));
    let nfd = worktree_record(&repo, "nfd", Path::new("/w/cafe\u{301}"));
    let odd = worktree_record(
        &repo,
        "odd",
        &PathBuf::from(OsString::from_vec(b"/w/bad\xff name".to_vec())),
    );
    for w in [&nfc, &nfd, &odd] {
        reg.upsert_worktree(w).unwrap();
    }
    let all = reg.worktrees(&repo.id).unwrap();
    assert_eq!(all.len(), 3);
    for w in [&nfc, &nfd, &odd] {
        assert_eq!(reg.worktree(&w.id).unwrap().as_ref(), Some(w));
    }
    // Normalization forms stay distinct: the registry keeps the exact bytes Git shows.
    assert_ne!(nfc.path, nfd.path);
}

#[test]
fn upsert_existing_repo_refreshes_path_and_availability() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let repo = repo_record("/work/acme web/.git");
    reg.upsert_repo(&repo).unwrap();

    let replacement = RepoRecord {
        primary_path: PathBuf::from("/Volumes/Work/acme web"),
        display_name: "acme (offline)".into(),
        availability: Availability::VolumeOffline,
        ..repo.clone()
    };
    assert_ne!(replacement, repo);
    reg.upsert_repo(&replacement).unwrap();
    assert_eq!(reg.repo(&repo.id).unwrap(), Some(replacement));
}

#[test]
fn upsert_existing_worktree_replaces_mutable_fields() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let repo = repo_record("/r/.git");
    reg.upsert_repo(&repo).unwrap();
    let w = worktree_record(&repo, "a", Path::new("/r/a"));
    reg.upsert_worktree(&w).unwrap();

    let replacement = WorktreeRecord {
        coverage: Coverage::Managed,
        last_activity: Some(1_800_000_000),
        ..w.clone()
    };
    assert_ne!(replacement, w);
    reg.upsert_worktree(&replacement).unwrap();
    assert_eq!(reg.worktree(&w.id).unwrap(), Some(replacement));
}

#[test]
fn coverage_and_activity_updates_persist() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let repo = repo_record("/r/.git");
    reg.upsert_repo(&repo).unwrap();
    let w = worktree_record(&repo, "a", Path::new("/r/a"));
    reg.upsert_worktree(&w).unwrap();
    for cov in [
        Coverage::Managed,
        Coverage::Missed,
        Coverage::Unmanaged,
        Coverage::Unknown,
        Coverage::Pending {
            reason: PendingReason::WriterActive,
        },
    ] {
        reg.set_coverage(&w.id, cov).unwrap();
        assert_eq!(reg.worktree(&w.id).unwrap().unwrap().coverage, cov);
    }
    reg.set_last_activity(&w.id, None).unwrap();
    assert_eq!(reg.worktree(&w.id).unwrap().unwrap().last_activity, None);
    reg.set_management(&repo.id, Management::Paused).unwrap();
    assert_eq!(
        reg.repo(&repo.id).unwrap().unwrap().management,
        Management::Paused
    );
}

#[test]
fn unknown_worktree_or_repo_is_not_found_not_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let ghost = derive_repo_id(Path::new("/ghost/.git"));
    assert!(matches!(
        reg.set_management(&ghost, Management::Paused),
        Err(RegistryError::NotFound(_))
    ));
    assert!(matches!(
        reg.set_coverage(&derive_worktree_id(&ghost, "x"), Coverage::Managed),
        Err(RegistryError::NotFound(_))
    ));
    assert!(matches!(
        reg.set_last_activity(&derive_worktree_id(&ghost, "x"), Some(1)),
        Err(RegistryError::NotFound(_))
    ));
    assert!(matches!(
        reg.move_repo(&ghost, Path::new("/ghost2/.git"), Path::new("/ghost2")),
        Err(RegistryError::NotFound(_))
    ));
    assert!(matches!(
        reg.remove_repo(&ghost),
        Err(RegistryError::NotFound(_))
    ));
    let orphan = WorktreeRecord {
        repo: ghost.clone(),
        ..worktree_record(&repo_record("/ghost/.git"), "x", Path::new("/ghost/x"))
    };
    assert!(matches!(
        reg.upsert_worktree(&orphan),
        Err(RegistryError::NotFound(_))
    ));
}

#[test]
fn two_repos_cannot_claim_one_common_dir() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let a = repo_record("/r/.git");
    reg.upsert_repo(&a).unwrap();
    let dup = RepoRecord {
        id: RepoId::new("repo_other"),
        ..a.clone()
    };
    assert!(matches!(
        reg.upsert_repo(&dup),
        Err(RegistryError::Conflict(_))
    ));
}

#[test]
fn moving_a_repo_keeps_its_id_and_rows() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let repo = repo_record("/old/.git");
    reg.upsert_repo(&repo).unwrap();
    reg.upsert_worktree(&worktree_record(&repo, "a", Path::new("/old-wt/a")))
        .unwrap();
    reg.move_repo(&repo.id, Path::new("/new/.git"), Path::new("/new"))
        .unwrap();
    let moved = reg.repo(&repo.id).unwrap().unwrap();
    assert_eq!(moved.common_dir, PathBuf::from("/new/.git"));
    assert_eq!(moved.primary_path, PathBuf::from("/new"));
    assert_eq!(reg.repos().unwrap().len(), 1);
    assert_eq!(reg.worktrees(&repo.id).unwrap().len(), 1);
}

#[test]
fn removing_a_repo_removes_its_dependents_only() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let a = repo_record("/a/.git");
    let b = repo_record("/b/.git");
    for r in [&a, &b] {
        reg.upsert_repo(r).unwrap();
        reg.upsert_worktree(&worktree_record(r, "w", Path::new("/x")))
            .unwrap();
        reg.set_repo_setting(&r.id, "inactivity_days", &json!(14))
            .unwrap();
        reg.add_pending_adoption(&r.id, Path::new("/p"), PendingReason::Settling, None)
            .unwrap();
    }
    reg.append_journal(&JournalEntry {
        op_id: OpId::new("op1"),
        step: "register".into(),
        state: JournalState::Intent,
    })
    .unwrap();
    reg.remove_repo(&a.id).unwrap();
    assert_eq!(reg.repos().unwrap(), vec![b.clone()]);
    assert!(reg.worktrees(&a.id).unwrap().is_empty());
    assert!(reg.repo_settings(&a.id).unwrap().is_empty());
    assert!(reg.pending_adoptions(&a.id).unwrap().is_empty());
    assert_eq!(reg.worktrees(&b.id).unwrap().len(), 1);
    assert_eq!(reg.pending_adoptions(&b.id).unwrap().len(), 1);
    assert_eq!(
        reg.entries().unwrap().len(),
        1,
        "journal survives repo removal"
    );
}

// ---- journal --------------------------------------------------------------

fn entry(op: &str, step: &str, state: JournalState) -> JournalEntry {
    JournalEntry {
        op_id: OpId::new(op),
        step: step.into(),
        state,
    }
}

#[test]
fn journal_is_append_only_ordered_and_durable_across_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let written = vec![
        entry("op1", "register", JournalState::Intent),
        entry("op2", "publish", JournalState::Intent),
        entry("op1", "register", JournalState::Done),
        entry("op2", "publish", JournalState::Undone),
    ];
    {
        let reg = open(dir.path());
        for e in &written {
            reg.append_journal(e).unwrap();
        }
    }
    let reg = open(dir.path());
    assert_eq!(reg.entries().unwrap(), written);
    let reader: &dyn JournalReader = &reg;
    assert_eq!(reader.entries().unwrap().len(), 4);
}

#[test]
fn journal_rejects_oversized_names_that_could_carry_content() {
    let dir = tempfile::tempdir().unwrap();
    let reg = open(dir.path());
    let long = "x".repeat(300);
    assert!(reg
        .append_journal(&entry("op", &long, JournalState::Intent))
        .is_err());
    assert!(reg
        .append_journal(&entry(&long, "step", JournalState::Intent))
        .is_err());
    assert!(reg
        .append_journal(&entry("", "step", JournalState::Intent))
        .is_err());
    assert!(reg.entries().unwrap().is_empty());
}

#[test]
fn journal_read_failure_is_an_error_not_an_empty_list() {
    let dir = tempfile::tempdir().unwrap();
    let reg = open(dir.path());
    reg.append_journal(&entry("op", "s", JournalState::Intent))
        .unwrap();
    reg.break_journal_for_test();
    assert!(matches!(
        JournalReader::entries(&reg),
        Err(tadpole_core::types::BackendError::Journal(_))
    ));
}

// ---- settings, counters, pending adoption ---------------------------------

#[test]
fn settings_inherit_override_and_clear() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let a = repo_record("/a/.git");
    let b = repo_record("/b/.git");
    reg.upsert_repo(&a).unwrap();
    reg.upsert_repo(&b).unwrap();

    let none = reg.resolve_setting(None, "inactivity_days").unwrap();
    assert_eq!(none.effective, None);

    reg.set_app_setting("inactivity_days", &json!(30)).unwrap();
    reg.set_repo_setting(&a.id, "inactivity_days", &json!(14))
        .unwrap();
    // Setting the same override again replaces the stored value.
    reg.set_repo_setting(&a.id, "inactivity_days", &json!(21))
        .unwrap();

    let ra = reg.resolve_setting(Some(&a.id), "inactivity_days").unwrap();
    assert_eq!(ra.effective, Some(json!(21)));
    assert_eq!(ra.app_default, Some(json!(30)));
    assert_eq!(ra.repo_override, Some(json!(21)));
    assert_eq!(
        reg.repo_settings(&a.id).unwrap().get("inactivity_days"),
        Some(&json!(21))
    );

    let rb = reg.resolve_setting(Some(&b.id), "inactivity_days").unwrap();
    assert_eq!(rb.effective, Some(json!(30)));
    assert_eq!(rb.repo_override, None);

    reg.apply_settings(&change(
        vec![],
        Some((&a.id, vec![("inactivity_days", None)])),
    ))
    .unwrap();
    let ra = reg.resolve_setting(Some(&a.id), "inactivity_days").unwrap();
    assert_eq!(ra.effective, Some(json!(30)));

    reg.set_app_setting("inactivity_days", &json!(45)).unwrap();
    assert_eq!(reg.app_setting("inactivity_days").unwrap(), Some(json!(45)));
    assert!(matches!(
        reg.set_repo_setting(&derive_repo_id(Path::new("/ghost/.git")), "k", &json!(1)),
        Err(RegistryError::NotFound(_))
    ));
}

type RepoChanges<'a> = (&'a RepoId, Vec<(&'a str, Option<serde_json::Value>)>);

fn change(app: Vec<(&str, serde_json::Value)>, repo: Option<RepoChanges<'_>>) -> SettingsChange {
    SettingsChange {
        app: app.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
        repo: repo.map(|(id, changes)| RepoSettingsChange {
            repo: id.clone(),
            changes: changes
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v))
                .collect(),
        }),
    }
}

#[test]
fn apply_settings_writes_app_and_repo_changes_together() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let repo = repo_record("/a/.git");
    reg.upsert_repo(&repo).unwrap();
    reg.set_repo_setting(&repo.id, "inactivity_days", &json!(14))
        .unwrap();
    reg.set_repo_setting(&repo.id, "merge_target", &json!("origin/main"))
        .unwrap();

    let c = change(
        vec![
            ("inactivity_days", json!(45)),
            ("launch_at_login", json!(true)),
        ],
        Some((
            &repo.id,
            vec![
                ("inactivity_days", Some(json!(21))),
                ("merge_target", None),
                ("launch_target", Some(json!("origin/develop"))),
            ],
        )),
    );
    reg.apply_settings(&c).unwrap();

    assert_eq!(reg.app_setting("inactivity_days").unwrap(), Some(json!(45)));
    assert_eq!(
        reg.app_setting("launch_at_login").unwrap(),
        Some(json!(true))
    );
    let overrides = reg.repo_settings(&repo.id).unwrap();
    assert_eq!(
        overrides.get("inactivity_days"),
        Some(&json!(21)),
        "existing override replaced"
    );
    assert_eq!(overrides.get("merge_target"), None, "cleared key deleted");
    assert_eq!(
        overrides.get("launch_target"),
        Some(&json!("origin/develop")),
        "new override inserted"
    );
    assert_eq!(overrides.len(), 2, "clearing one key keeps the other");
}

#[test]
fn apply_settings_for_an_unknown_repo_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let ghost = derive_repo_id(Path::new("/ghost/.git"));
    let c = change(
        vec![("inactivity_days", json!(99))],
        Some((&ghost, vec![("merge_target", Some(json!("x")))])),
    );
    assert!(matches!(
        reg.apply_settings(&c),
        Err(RegistryError::NotFound(_))
    ));
    assert_eq!(reg.app_setting("inactivity_days").unwrap(), None);
}

#[test]
fn apply_settings_rolls_back_every_write_when_one_fails_midway() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let repo = repo_record("/a/.git");
    reg.upsert_repo(&repo).unwrap();
    reg.set_app_setting("inactivity_days", &json!(30)).unwrap();
    // The app writes succeed, then the repository write hits a missing table.
    reg.conn.execute_batch("DROP TABLE repo_setting").unwrap();

    let c = change(
        vec![
            ("inactivity_days", json!(99)),
            ("launch_at_login", json!(true)),
        ],
        Some((&repo.id, vec![("merge_target", Some(json!("x")))])),
    );
    assert!(reg.apply_settings(&c).is_err());
    assert_eq!(
        reg.app_setting("inactivity_days").unwrap(),
        Some(json!(30)),
        "earlier writes are rolled back"
    );
    assert_eq!(reg.app_setting("launch_at_login").unwrap(), None);
}

#[test]
fn counters_add_and_persist() {
    let dir = tempfile::tempdir().unwrap();
    {
        let reg = open(dir.path());
        assert_eq!(reg.counter("creates").unwrap(), 0);
        assert_eq!(reg.add_counter("creates", 2).unwrap(), 2);
        assert_eq!(reg.add_counter("creates", 3).unwrap(), 5);
        reg.add_counter("skips", 1).unwrap();
    }
    let reg = open(dir.path());
    assert_eq!(reg.counter("creates").unwrap(), 5);
    assert_eq!(reg.counter("skips").unwrap(), 1);
}

#[test]
fn pending_adoption_add_list_resolve() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let repo = repo_record("/r/.git");
    reg.upsert_repo(&repo).unwrap();
    reg.add_pending_adoption(
        &repo.id,
        Path::new("/r wt/a"),
        PendingReason::WriterActive,
        Some(&OpId::new("op9")),
    )
    .unwrap();
    // Same path again updates the reason, never duplicates.
    reg.add_pending_adoption(
        &repo.id,
        Path::new("/r wt/a"),
        PendingReason::Settling,
        None,
    )
    .unwrap();
    let list = reg.pending_adoptions(&repo.id).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].reason, PendingReason::Settling);
    assert_eq!(list[0].op_id, None);
    assert!(reg
        .resolve_pending_adoption(&repo.id, Path::new("/r wt/a"))
        .unwrap());
    assert!(!reg
        .resolve_pending_adoption(&repo.id, Path::new("/r wt/a"))
        .unwrap());
}

// ---- rebuild from facts ---------------------------------------------------

/// Only the columns [`GitFacts`] can supply. Two registries with equal `GitView`s agree
/// on everything Git and the disk can tell; the rest is owner state.
#[derive(Debug, Clone, PartialEq, Eq)]
struct GitView {
    repos: Vec<GitRepoView>,
    worktrees: Vec<GitWorktreeView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GitRepoView {
    id: RepoId,
    common_dir: PathBuf,
    primary_path: PathBuf,
    volume: VolumeId,
    availability: Availability,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GitWorktreeView {
    id: WorktreeId,
    repo: RepoId,
    path: PathBuf,
    admin_id: String,
    head: Head,
    presence: Presence,
}

/// The Git-derivable part of [`Registry::snapshot`], for comparing a rebuilt registry
/// with the original.
fn git_view(reg: &Registry) -> GitView {
    let snap = reg.snapshot().unwrap();
    GitView {
        repos: snap
            .repos
            .into_iter()
            .map(|r| GitRepoView {
                id: r.id,
                common_dir: r.common_dir,
                primary_path: r.primary_path,
                volume: r.volume,
                availability: r.availability,
            })
            .collect(),
        worktrees: snap
            .worktrees
            .into_iter()
            .map(|w| GitWorktreeView {
                id: w.id,
                repo: w.repo,
                path: w.path,
                admin_id: w.admin_id,
                head: w.head,
                presence: w.presence,
            })
            .collect(),
    }
}

#[test]
fn delete_database_and_rebuild_an_equal_registry() {
    let dir = tempfile::tempdir().unwrap();
    let facts = hand_built_facts();
    let before = {
        let mut reg = open(dir.path());
        reg.apply_facts(&facts, &defaults()).unwrap();
        // Owner-chosen state that Git cannot supply.
        reg.set_management(&acme_id(), Management::Enabled).unwrap();
        reg.add_counter("creates", 4).unwrap();
        git_view(&reg)
    };
    delete_database(dir.path());

    let mut reg = open(dir.path());
    assert!(reg.repos().unwrap().is_empty());
    let report = reg.apply_facts(&facts, &defaults()).unwrap();
    assert_eq!(report.repos_added, 2);
    assert_eq!(report.worktrees_added, 5);
    assert_eq!(git_view(&reg), before);

    // What Git cannot tell us comes back conservative, never optimistic.
    for repo in reg.repos().unwrap() {
        assert_eq!(repo.management, Management::Paused);
        assert_eq!(repo.backend, BackendId::new("clone"));
        for w in reg.worktrees(&repo.id).unwrap() {
            assert_eq!(w.coverage, Coverage::Unknown);
            assert_eq!(w.last_activity, None);
        }
    }
    assert_eq!(reg.counter("creates").unwrap(), 0);
    assert!(reg.entries().unwrap().is_empty());
}

#[test]
fn applying_the_same_facts_twice_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let facts = hand_built_facts();
    reg.apply_facts(&facts, &defaults()).unwrap();
    let first = reg.snapshot().unwrap();
    let report = reg.apply_facts(&facts, &defaults()).unwrap();
    assert_eq!(
        (
            report.repos_added,
            report.worktrees_added,
            report.worktrees_removed
        ),
        (0, 0, 0)
    );
    // Nothing differs, so nothing counts as updated (issue #929: counting every row made
    // every 30 s pass announce every repository as changed).
    assert_eq!((report.repos_updated, report.worktrees_updated), (0, 0));
    assert_eq!(reg.snapshot().unwrap(), first);
}

#[test]
fn apply_facts_counts_only_the_rows_that_changed() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let mut facts = hand_built_facts();
    reg.apply_facts(&facts, &defaults()).unwrap();

    // One worktree's HEAD moves: that worktree, and no repository, is updated.
    let head = &mut facts.repos[0].worktrees[0].head;
    *head = match head.clone() {
        Head::Branch { name, .. } => Head::Branch {
            name,
            commit: Some(commit(99)),
        },
        _ => Head::Detached(commit(99)),
    };
    let report = reg.apply_facts(&facts, &defaults()).unwrap();
    assert_eq!((report.repos_updated, report.worktrees_updated), (0, 1));

    // The offline repository's volume comes back: that repository is updated, and its
    // worktree only when its own presence changes (it does not here).
    facts.repos[1].availability = Availability::Available;
    let report = reg.apply_facts(&facts, &defaults()).unwrap();
    assert_eq!((report.repos_updated, report.worktrees_updated), (1, 0));

    // A worktree's presence and path change: counted once.
    facts.repos[0].worktrees[1].presence = Presence::Missing;
    facts.repos[0].worktrees[1].path = PathBuf::from("/moved");
    let report = reg.apply_facts(&facts, &defaults()).unwrap();
    assert_eq!((report.repos_updated, report.worktrees_updated), (0, 1));

    // And the same facts again: nothing.
    let report = reg.apply_facts(&facts, &defaults()).unwrap();
    assert_eq!((report.repos_updated, report.worktrees_updated), (0, 0));
}

#[test]
fn apply_facts_updates_existing_worktree_path_and_presence() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let mut facts = GitFacts {
        repos: vec![RepoFacts {
            common_dir: PathBuf::from("/r/.git"),
            primary_path: PathBuf::from("/r"),
            volume: VolumeId(1),
            volume_uuid: None,
            availability: Availability::Available,
            worktrees: vec![wt(
                "/r",
                None,
                Head::Branch {
                    name: "main".into(),
                    commit: Some(commit(1)),
                },
                Presence::Present,
            )],
        }],
    };
    reg.apply_facts(&facts, &defaults()).unwrap();
    let repo = derive_repo_id(Path::new("/r/.git"));
    let id = derive_worktree_id(&repo, "");
    let stored = reg.worktree(&id).unwrap().unwrap();
    assert_eq!(stored.path, PathBuf::from("/r"));
    assert_eq!(stored.presence, Presence::Present);

    facts.repos[0].worktrees[0].path = PathBuf::from("/r-moved");
    facts.repos[0].worktrees[0].presence = Presence::Missing;
    reg.apply_facts(&facts, &defaults()).unwrap();
    let stored = reg.worktree(&id).unwrap().unwrap();
    assert_eq!(stored.path, PathBuf::from("/r-moved"));
    assert_eq!(stored.presence, Presence::Missing);

    facts.repos[0].worktrees[0].presence = Presence::Present;
    reg.apply_facts(&facts, &defaults()).unwrap();
    assert_eq!(
        reg.worktree(&id).unwrap().unwrap().presence,
        Presence::Present
    );
}

#[test]
fn apply_keeps_owner_state_and_drops_worktrees_git_no_longer_lists() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let mut facts = hand_built_facts();
    reg.apply_facts(&facts, &defaults()).unwrap();
    let repo = reg.repo(&acme_id()).unwrap().unwrap();
    reg.set_management(&repo.id, Management::Enabled).unwrap();
    let kept = derive_worktree_id(&repo.id, "fix-login");
    reg.set_coverage(&kept, Coverage::Managed).unwrap();
    reg.set_last_activity(&kept, Some(123)).unwrap();

    // Git deregisters "cafe" and moves HEAD of "fix-login".
    let r = &mut facts.repos[0];
    r.worktrees
        .retain(|w| w.admin_id.as_deref() != Some("cafe"));
    r.worktrees[1].head = Head::Branch {
        name: "fix-login".into(),
        commit: Some(commit(7)),
    };
    let report = reg.apply_facts(&facts, &defaults()).unwrap();
    assert_eq!(report.worktrees_removed, 1);

    let rec = reg.repo(&repo.id).unwrap().unwrap();
    assert_eq!(rec.management, Management::Enabled);
    let w = reg.worktree(&kept).unwrap().unwrap();
    assert_eq!(w.coverage, Coverage::Managed);
    assert_eq!(w.last_activity, Some(123));
    assert_eq!(
        w.head,
        Head::Branch {
            name: "fix-login".into(),
            commit: Some(commit(7))
        }
    );
    assert!(reg
        .worktree(&derive_worktree_id(&repo.id, "cafe"))
        .unwrap()
        .is_none());
}

#[test]
fn offline_or_moved_repo_never_loses_rows_and_missing_is_not_removed() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let mut facts = hand_built_facts();
    reg.apply_facts(&facts, &defaults()).unwrap();
    let offline = reg.repo(&lib_id()).unwrap().unwrap();
    assert_eq!(reg.worktrees(&offline.id).unwrap().len(), 1);

    // The offline volume reports nothing this time. Rows stay.
    facts.repos[1].worktrees.clear();
    reg.apply_facts(&facts, &defaults()).unwrap();
    assert_eq!(reg.worktrees(&offline.id).unwrap().len(), 1);

    // A worktree directory deleted outside Git is still listed by Git: flagged, kept.
    let gone = derive_worktree_id(&acme_id(), "gone");
    assert_eq!(
        reg.worktree(&gone).unwrap().unwrap().presence,
        Presence::Missing
    );
}

// ---- fixture: a real Git repository in a disposable directory -------------

fn git(dir: &Path, home: &Path, args: &[&str]) -> String {
    crate::testsupport::git(home, dir, args)
}

/// Test-only reader of `git worktree list --porcelain`. Item 2.4 owns the real one.
fn facts_from_git(repo: &Path, home: &Path) -> GitFacts {
    let common = PathBuf::from(
        git(
            repo,
            home,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .trim_end(),
    );
    let listing = git(repo, home, &["worktree", "list", "--porcelain"]);
    let mut worktrees = Vec::new();
    for block in listing.split("\n\n").filter(|b| !b.trim().is_empty()) {
        let (mut path, mut head, mut branch) = (None, None, None);
        for line in block.lines() {
            if let Some(v) = line.strip_prefix("worktree ") {
                path = Some(PathBuf::from(v));
            } else if let Some(v) = line.strip_prefix("HEAD ") {
                head = Some(CommitId::new(v));
            } else if let Some(v) = line.strip_prefix("branch refs/heads/") {
                branch = Some(v.to_owned());
            }
        }
        let path = path.unwrap();
        let admin_id = if path == repo {
            None
        } else {
            Some(path.file_name().unwrap().to_string_lossy().into_owned())
        };
        let head = match (branch, head) {
            (Some(name), commit) => Head::Branch { name, commit },
            (None, Some(c)) => Head::Detached(c),
            _ => panic!("unparseable worktree block"),
        };
        let presence = if path.exists() {
            Presence::Present
        } else {
            Presence::Missing
        };
        worktrees.push(WorktreeFacts {
            path,
            admin_id,
            head,
            presence,
        });
    }
    GitFacts {
        repos: vec![RepoFacts {
            common_dir: common,
            primary_path: repo.to_path_buf(),
            volume: VolumeId(1),
            volume_uuid: None,
            availability: Availability::Available,
            worktrees,
        }],
    }
}

#[test]
fn rebuild_from_a_real_git_fixture_matches_after_database_deletion() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let repo = root.path().canonicalize().unwrap().join("my repo");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &home, &["init", "-q", "-b", "main"]);
    git(
        &repo,
        &home,
        &["commit", "-q", "--allow-empty", "-m", "one"],
    );
    let wt_dir = repo.parent().unwrap().join("wts");
    std::fs::create_dir_all(&wt_dir).unwrap();
    let a = wt_dir.join("feature a");
    let b = wt_dir.join("detached");
    git(
        &repo,
        &home,
        &["worktree", "add", "-q", "-b", "feat-a", a.to_str().unwrap()],
    );
    git(
        &repo,
        &home,
        &["worktree", "add", "-q", "--detach", b.to_str().unwrap()],
    );
    // Outside Git: delete one checkout by hand. Git still lists it.
    std::fs::remove_dir_all(&b).unwrap();

    let facts = facts_from_git(&repo, &home);
    assert_eq!(facts.repos[0].worktrees.len(), 3);

    let db = root.path().join("db");
    std::fs::create_dir_all(&db).unwrap();
    let before = {
        let mut reg = open(&db);
        reg.apply_facts(&facts, &defaults()).unwrap();
        git_view(&reg)
    };
    delete_database(&db);
    let mut reg = open(&db);
    reg.apply_facts(&facts_from_git(&repo, &home), &defaults())
        .unwrap();
    assert_eq!(git_view(&reg), before);
    let missing = git_view(&reg)
        .worktrees
        .into_iter()
        .filter(|w| w.presence == Presence::Missing)
        .count();
    assert_eq!(missing, 1, "hand-deleted checkout is flagged, not dropped");
}

// ---- per-repository enrollment date (schema v2) ------------------------------------

#[test]
fn v2_adds_enrolled_at_and_keeps_every_v1_row() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("registry.db");
    // A registry written by a v1 build.
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        schema::configure(&conn).unwrap();
        schema::migrate_up(&conn, &schema::MIGRATIONS, 1).unwrap();
        assert_eq!(schema::user_version(&conn).unwrap(), 1);
        conn.execute(
            "INSERT INTO repository (repo_id, common_dir, primary_path, display_name,
                volume_id, backend, management, availability)
             VALUES ('repo_old', x'2f612f2e676974', x'2f61', 'a', 7, 'clone', 'enabled', 'available')",
            [],
        )
        .unwrap();
    }
    // The new build opens it: migrated, the row is intact, its date is unknown (NULL).
    let mut reg = Registry::open(&db).unwrap();
    assert_eq!(reg.schema_version().unwrap(), schema::LATEST);
    let repos = reg.repos().unwrap();
    assert_eq!(repos.len(), 1);
    assert_eq!(repos[0].display_name, "a");
    assert_eq!(reg.repo_enrolled_at(&repos[0].id).unwrap(), None);
    // It can be recorded once, and not again.
    assert!(reg.set_enrolled_at_once(&repos[0].id, 100).unwrap());
    assert!(!reg.set_enrolled_at_once(&repos[0].id, 200).unwrap());
    assert_eq!(reg.repo_enrolled_at(&repos[0].id).unwrap(), Some(100));
}

#[test]
fn v2_migrates_down_to_v1_and_up_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let repo = repo_record("/work/a/.git");
    reg.upsert_repo(&repo).unwrap();
    reg.set_enrolled_at_once(&repo.id, 5).unwrap();
    reg.migrate_down(1).unwrap();
    assert_eq!(reg.schema_version().unwrap(), 1);
    assert_eq!(reg.repos().unwrap().len(), 1, "the repository row survives");
    reg.migrate_up().unwrap();
    assert_eq!(reg.schema_version().unwrap(), schema::LATEST);
    assert_eq!(
        reg.repo_enrolled_at(&repo.id).unwrap(),
        None,
        "the date was dropped"
    );
}

#[test]
fn enrolled_at_survives_upsert_pause_resume_and_move() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let mut repo = repo_record("/work/a/.git");
    reg.upsert_repo(&repo).unwrap();
    assert_eq!(reg.repo_enrolled_at(&repo.id).unwrap(), None);
    reg.set_enrolled_at_once(&repo.id, 1_000).unwrap();
    repo.display_name = "renamed".into();
    reg.upsert_repo(&repo).unwrap();
    reg.set_management(&repo.id, Management::Paused).unwrap();
    reg.set_management(&repo.id, Management::Enabled).unwrap();
    reg.move_repo(&repo.id, Path::new("/moved/.git"), Path::new("/moved"))
        .unwrap();
    assert_eq!(reg.repo_enrolled_at(&repo.id).unwrap(), Some(1_000));
}

#[test]
fn removing_a_repository_forgets_its_date_so_a_re_enrollment_starts_a_new_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let repo = repo_record("/work/a/.git");
    reg.upsert_repo(&repo).unwrap();
    reg.set_enrolled_at_once(&repo.id, 1_000).unwrap();
    reg.remove_repo(&repo.id).unwrap();
    reg.upsert_repo(&repo).unwrap();
    assert_eq!(reg.repo_enrolled_at(&repo.id).unwrap(), None);
    assert!(reg.set_enrolled_at_once(&repo.id, 2_000).unwrap());
    assert_eq!(reg.repo_enrolled_at(&repo.id).unwrap(), Some(2_000));
}

#[test]
fn an_unknown_repository_has_no_date_and_cannot_get_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let ghost = RepoId::new("repo_ghost");
    assert_eq!(reg.repo_enrolled_at(&ghost).unwrap(), None);
    assert!(!reg.set_enrolled_at_once(&ghost, 1).unwrap());
}

#[test]
fn volume_upgrade_rolls_back_device_uuid_and_minimum_together() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    let mut repo = repo_record("/work/first/.git");
    repo.volume = VolumeId(7);
    reg.upsert_repo(&repo).unwrap();
    let setting =
        json!({"mode":"warn","volume_minimums":[{"volume_id":"vol_7","minimum_free_bytes":10}]});
    reg.set_app_setting("low_space", &setting).unwrap();
    reg.conn
        .execute_batch(
            "CREATE TRIGGER reject_change BEFORE UPDATE ON app_setting
        WHEN NEW.key = 'low_space' BEGIN SELECT RAISE(ABORT, 'test'); END;",
        )
        .unwrap();
    assert!(reg.refresh_volumes(|_| Some((VolumeId(8), 1))).is_err());
    assert_eq!(reg.repo(&repo.id).unwrap().unwrap(), repo);
    assert_eq!(reg.app_setting("low_space").unwrap().unwrap(), setting);
}

#[test]
fn volume_upgrade_does_not_choose_between_conflicting_minimums() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = open(dir.path());
    for (name, dev) in [("one", 1), ("two", 2)] {
        let mut repo = repo_record(&format!("/work/{name}/.git"));
        repo.volume = VolumeId(dev);
        reg.upsert_repo(&repo).unwrap();
    }
    let setting = json!({"mode":"decline","volume_minimums":[
        {"volume_id":"vol_1","minimum_free_bytes":10},
        {"volume_id":"vol_2","minimum_free_bytes":20}
    ]});
    reg.set_app_setting("low_space", &setting).unwrap();
    reg.refresh_volumes(|_| Some((VolumeId(3), 123))).unwrap();
    assert_eq!(reg.app_setting("low_space").unwrap().unwrap(), setting);
    assert!(reg
        .repos()
        .unwrap()
        .iter()
        .all(|r| r.volume_uuid == Some(123)));
}

#[test]
fn volume_minimum_waits_for_every_repository_with_that_historical_device() {
    for (second, expected) in [(11, "vol_0000000000000000000000000000000b"), (12, "vol_7")] {
        let dir = tempfile::tempdir().unwrap();
        let mut reg = open(dir.path());
        for name in ["one", "two"] {
            let mut repo = repo_record(&format!("/work/{name}/.git"));
            repo.volume = VolumeId(7);
            reg.upsert_repo(&repo).unwrap();
        }
        let setting = json!({"mode":"warn","volume_minimums":[
            {"volume_id":"vol_7","minimum_free_bytes":10}
        ]});
        reg.set_app_setting("low_space", &setting).unwrap();
        reg.refresh_volumes(|p| p.starts_with("/work/one").then_some((VolumeId(8), 11)))
            .unwrap();
        assert_eq!(reg.app_setting("low_space").unwrap().unwrap(), setting);
        drop(reg);
        let mut reg = open(dir.path());
        reg.refresh_volumes(|p| p.starts_with("/work/two").then_some((VolumeId(9), second)))
            .unwrap();
        assert_eq!(
            reg.app_setting("low_space").unwrap().unwrap()["volume_minimums"][0]["volume_id"],
            expected
        );
    }
}
