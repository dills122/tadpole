//! Install-date tests. Everything lives in a temp directory.

use super::*;

use std::fs;

struct Dirs {
    dir: tempfile::TempDir,
}

impl Dirs {
    fn new() -> Self {
        Dirs {
            dir: tempfile::tempdir().unwrap(),
        }
    }
    fn db(&self) -> PathBuf {
        self.dir.path().join("registry.db")
    }
    fn open(&self) -> Registry {
        Registry::open(&self.db()).unwrap()
    }
}

#[test]
fn first_start_records_now_in_registry_and_sidecar() {
    let d = Dirs::new();
    let mut reg = d.open();
    assert_eq!(reg.installed_at().unwrap(), None);
    assert_eq!(ensure(&d.db(), &mut reg, 1_000, None).unwrap(), 1_000);
    assert_eq!(reg.installed_at().unwrap(), Some(1_000));
    let text = fs::read_to_string(sidecar_path(&d.db())).unwrap();
    assert_eq!(text.trim(), "1000");
}

#[test]
fn sidecar_sits_next_to_the_registry_and_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let d = Dirs::new();
    let mut reg = d.open();
    ensure(&d.db(), &mut reg, 5, None).unwrap();
    let side = sidecar_path(&d.db());
    assert_eq!(side.parent(), d.db().parent());
    assert_eq!(
        fs::metadata(side).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn a_later_start_or_an_update_keeps_the_date() {
    let d = Dirs::new();
    {
        let mut reg = d.open();
        ensure(&d.db(), &mut reg, 1_000, None).unwrap();
    }
    // A new build opens the same registry later (a version bump): same date.
    let mut reg = d.open();
    assert_eq!(ensure(&d.db(), &mut reg, 9_999, Some(500)).unwrap(), 1_000);
    assert_eq!(reg.installed_at().unwrap(), Some(1_000));
    assert_eq!(
        fs::read_to_string(sidecar_path(&d.db())).unwrap().trim(),
        "1000"
    );
}

#[test]
fn the_registry_never_overwrites_a_recorded_date() {
    let d = Dirs::new();
    let mut reg = d.open();
    assert!(reg.set_installed_at_once(10).unwrap());
    assert!(!reg.set_installed_at_once(20).unwrap());
    assert_eq!(reg.installed_at().unwrap(), Some(10));
}

#[test]
fn a_rebuilt_registry_takes_the_date_from_the_sidecar() {
    let d = Dirs::new();
    {
        let mut reg = d.open();
        ensure(&d.db(), &mut reg, 1_000, None).unwrap();
    }
    // The registry is lost and rebuilt empty; the sidecar stays.
    for f in ["registry.db", "registry.db-wal", "registry.db-shm"] {
        let _ = fs::remove_file(d.dir.path().join(f));
    }
    let mut reg = d.open();
    assert_eq!(reg.installed_at().unwrap(), None);
    assert_eq!(ensure(&d.db(), &mut reg, 7_000, None).unwrap(), 1_000);
    assert_eq!(reg.installed_at().unwrap(), Some(1_000));
}

#[test]
fn a_lost_sidecar_is_rewritten_from_the_registry() {
    let d = Dirs::new();
    let mut reg = d.open();
    ensure(&d.db(), &mut reg, 1_000, None).unwrap();
    fs::remove_file(sidecar_path(&d.db())).unwrap();
    assert_eq!(ensure(&d.db(), &mut reg, 8_000, None).unwrap(), 1_000);
    assert_eq!(
        fs::read_to_string(sidecar_path(&d.db())).unwrap().trim(),
        "1000"
    );
}

#[test]
fn an_unreadable_sidecar_is_ignored_not_trusted() {
    let d = Dirs::new();
    let mut reg = d.open();
    fs::write(sidecar_path(&d.db()), "not a number\n").unwrap();
    assert_eq!(ensure(&d.db(), &mut reg, 2_000, None).unwrap(), 2_000);
    assert_eq!(
        fs::read_to_string(sidecar_path(&d.db())).unwrap().trim(),
        "2000"
    );
}

#[test]
fn a_negative_sidecar_value_is_ignored_not_trusted() {
    let d = Dirs::new();
    let mut reg = d.open();
    fs::write(sidecar_path(&d.db()), "-5\n").unwrap();
    assert_eq!(ensure(&d.db(), &mut reg, 2_000, None).unwrap(), 2_000);
    assert_eq!(reg.installed_at().unwrap(), Some(2_000));
    assert_eq!(
        fs::read_to_string(sidecar_path(&d.db())).unwrap().trim(),
        "2000"
    );
}

#[test]
fn a_recorded_registry_date_wins_over_a_disagreeing_sidecar() {
    let d = Dirs::new();
    let mut reg = d.open();
    ensure(&d.db(), &mut reg, 1_000, None).unwrap();
    fs::write(sidecar_path(&d.db()), "500\n").unwrap();
    assert_eq!(ensure(&d.db(), &mut reg, 9_000, None).unwrap(), 1_000);
    assert_eq!(reg.installed_at().unwrap(), Some(1_000));
}

#[test]
fn a_sidecar_that_cannot_be_written_is_logged_not_fatal() {
    let d = Dirs::new();
    let mut reg = d.open();
    let side = sidecar_path(&d.db());
    fs::create_dir(&side).unwrap();
    assert_eq!(ensure(&d.db(), &mut reg, 2_000, None).unwrap(), 2_000);
    assert_eq!(reg.installed_at().unwrap(), Some(2_000));
    fs::remove_dir(&side).unwrap();
    assert_eq!(ensure(&d.db(), &mut reg, 9_000, None).unwrap(), 2_000);
    assert_eq!(fs::read_to_string(&side).unwrap().trim(), "2000");
}

#[test]
fn an_existing_registry_from_before_this_build_gives_its_own_age() {
    // An upgrade: the registry file is older than this build, and no date was recorded.
    // The date is the registry's birth, not the moment of the upgrade.
    let d = Dirs::new();
    let mut reg = d.open();
    assert_eq!(
        ensure(&d.db(), &mut reg, 9_000, Some(3_000)).unwrap(),
        3_000
    );
}

#[test]
fn a_birth_time_in_the_future_is_not_trusted() {
    let d = Dirs::new();
    let mut reg = d.open();
    assert_eq!(ensure(&d.db(), &mut reg, 100, Some(5_000)).unwrap(), 100);
}

#[test]
fn a_clock_set_back_later_does_not_move_the_date() {
    let d = Dirs::new();
    let mut reg = d.open();
    ensure(&d.db(), &mut reg, 1_000_000, None).unwrap();
    // Clock now reads earlier than the recorded date.
    assert_eq!(ensure(&d.db(), &mut reg, 10, None).unwrap(), 1_000_000);
    assert_eq!(reg.installed_at().unwrap(), Some(1_000_000));
}

#[test]
fn db_birth_is_none_for_a_missing_file() {
    let d = Dirs::new();
    assert_eq!(db_birth(&d.db()), None);
    drop(d.open());
    assert!(db_birth(&d.db()).is_some());
}

#[test]
fn db_birth_reads_the_birth_time_not_the_modified_time() {
    use std::time::{Duration, UNIX_EPOCH};
    let d = Dirs::new();
    drop(d.open());
    let birth = db_birth(&d.db()).expect("birth time");
    let moved = UNIX_EPOCH + Duration::from_secs(u64::try_from(birth + 3_600).unwrap());
    fs::OpenOptions::new()
        .write(true)
        .open(d.db())
        .unwrap()
        .set_modified(moved)
        .unwrap();
    assert_eq!(db_birth(&d.db()), Some(birth));
    assert_ne!(db_birth(&d.db()), Some(birth + 3_600));
}

// ---- creation time of a worktree -------------------------------------------------

fn admin(common: &Path, name: &str) -> PathBuf {
    let a = common.join("worktrees").join(name);
    fs::create_dir_all(&a).unwrap();
    a
}

#[test]
fn creation_time_is_the_birth_of_the_admin_dir() {
    let d = tempfile::tempdir().unwrap();
    let before = now();
    admin(d.path(), "wt1");
    let after = now();
    let got = created_at(d.path(), "wt1").expect("known");
    assert!(
        (before - 2..=after + 2).contains(&got),
        "{before} <= {got} <= {after}"
    );
}

#[test]
fn creation_time_falls_back_to_the_gitdir_file_mtime() {
    assert_eq!(pick_created(Some(10), Some(99)), Some(10));
    assert_eq!(pick_created(None, Some(99)), Some(99));
    assert_eq!(pick_created(None, None), None);
}

#[test]
fn unknown_birth_time_means_unknown_creation() {
    let d = tempfile::tempdir().unwrap();
    // No admin dir at all (a prunable or odd entry).
    assert_eq!(created_at(d.path(), "ghost"), None);
    assert_eq!(created_at(d.path(), ""), None);
}

fn row(admin_id: &str, coverage: Coverage) -> WorktreeRecord {
    use crate::registry::{Head, Presence, WorktreeId};
    use tadpole_core::types::{BackendId, CommitId, RepoId};
    WorktreeRecord {
        id: WorktreeId::new("wt_test"),
        repo: RepoId::new("repo_test".to_owned()),
        path: PathBuf::from("/w/test"),
        admin_id: admin_id.to_owned(),
        head: Head::Detached(CommitId::new("0".repeat(40))),
        backend: BackendId::new("clone"),
        coverage,
        presence: Presence::Present,
        last_activity: None,
    }
}

#[test]
fn an_empty_admin_id_is_never_dated_even_when_worktrees_exists() {
    let d = tempfile::tempdir().unwrap();
    admin(d.path(), "wt1");
    assert!(d.path().join("worktrees").is_dir());
    assert_eq!(created_at(d.path(), ""), None);
    let cutoff = Some(now() + 3_600);
    assert!(!is_legacy_row(d.path(), &row("", Coverage::Missed), cutoff));
}

#[test]
fn managed_and_pending_rows_are_not_legacy_even_when_older_than_the_cutoff() {
    use tadpole_core::types::PendingReason;
    let d = tempfile::tempdir().unwrap();
    admin(d.path(), "old");
    let cutoff = Some(now() + 3_600);
    assert!(!is_legacy_row(
        d.path(),
        &row("old", Coverage::Managed),
        cutoff
    ));
    assert!(!is_legacy_row(
        d.path(),
        &row(
            "old",
            Coverage::Pending {
                reason: PendingReason::Settling,
            }
        ),
        cutoff
    ));
    assert!(is_legacy_row(
        d.path(),
        &row("old", Coverage::Missed),
        cutoff
    ));
    assert!(is_legacy_row(
        d.path(),
        &row("old", Coverage::Unmanaged),
        cutoff
    ));
}

#[test]
fn only_a_worktree_created_before_the_date_is_legacy() {
    assert!(is_legacy(Some(99), Some(100)));
    assert!(!is_legacy(Some(100), Some(100)));
    assert!(!is_legacy(Some(101), Some(100)));
}

#[test]
fn unknown_creation_or_unknown_date_is_never_legacy() {
    assert!(!is_legacy(None, Some(100)));
    assert!(!is_legacy(Some(1), None));
    assert!(!is_legacy(None, None));
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

// ---- the per-repository cutoff ---------------------------------------------------

#[test]
fn the_cutoff_is_the_later_of_the_install_and_the_enrollment() {
    assert_eq!(cutoff(Some(100), Some(300)), Some(300));
    assert_eq!(
        cutoff(Some(300), Some(100)),
        Some(300),
        "never earlier than the install"
    );
    assert_eq!(cutoff(Some(100), None), Some(100), "enrollment unknown");
    assert_eq!(cutoff(None, Some(100)), Some(100));
    assert_eq!(cutoff(None, None), None);
}

#[test]
fn a_worktree_between_the_two_dates_is_legacy_for_the_repository_only() {
    // installed 100; repo A enrolled 150; repo B enrolled 400. A worktree made at 300.
    let (installed, a, b) = (Some(100), Some(150), Some(400));
    assert_eq!(
        legacy_kind(Some(300), installed, a),
        None,
        "after A's cutoff"
    );
    assert_eq!(
        legacy_kind(Some(300), installed, b),
        Some(Legacy::BeforeRepository),
        "after the install but before B was added"
    );
    assert_eq!(
        legacy_kind(Some(50), installed, a),
        Some(Legacy::BeforeInstall),
        "older than the install itself"
    );
    assert_eq!(
        legacy_kind(Some(50), installed, b),
        Some(Legacy::BeforeInstall),
        "both apply: the install is the stronger statement"
    );
    assert_eq!(legacy_kind(None, installed, b), None, "unknown creation");
    assert_eq!(legacy_kind(Some(1), None, None), None, "no dates at all");
}

// ---- the read-only export the CLI reads ------------------------------------------

#[test]
fn the_export_lists_the_install_date_and_each_repository() {
    use tadpole_core::types::{BackendId, VolumeId};
    let d = Dirs::new();
    let mut reg = d.open();
    ensure(&d.db(), &mut reg, 1_000, None).unwrap();
    let mk = |n: &str| crate::registry::RepoRecord {
        id: derive(n),
        display_name: n.into(),
        common_dir: PathBuf::from(format!("/w/{n}/.git")),
        primary_path: PathBuf::from(format!("/w/{n}")),
        volume: VolumeId(1),
        volume_uuid: None,
        backend: BackendId::new("clone"),
        management: crate::registry::Management::Enabled,
        availability: crate::registry::Availability::Available,
    };
    let (a, b) = (mk("a"), mk("b"));
    reg.upsert_repo(&a).unwrap();
    reg.upsert_repo(&b).unwrap();
    reg.set_enrolled_at_once(&a.id, 1_500).unwrap();

    // `--socket` and `--db` are independent: the export goes beside the socket, which is
    // where the CLI looks, and never beside the registry unless they share a directory.
    let other = tempfile::tempdir().unwrap();
    let socket = other.path().join("tadpole.sock");
    let path = export_path(&socket);
    assert_eq!(path.parent(), Some(other.path()));
    assert_ne!(path.parent(), d.db().parent());
    assert_eq!(
        sidecar_path(&d.db()).parent(),
        d.db().parent(),
        "installed_at stays beside the registry"
    );
    export(&reg, &path).unwrap();
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(v["installed_at"], 1_000);
    let repos = v["repos"].as_array().unwrap();
    assert_eq!(repos.len(), 2);
    let ra = repos.iter().find(|r| r["id"] == a.id.as_str()).unwrap();
    assert_eq!(ra["name"], "a");
    assert_eq!(ra["enrolled_at"], 1_500);
    let rb = repos.iter().find(|r| r["id"] == b.id.as_str()).unwrap();
    assert!(
        rb["enrolled_at"].is_null(),
        "unknown stays null, never invented"
    );

    // Release: the repository leaves the file.
    reg.remove_repo(&a.id).unwrap();
    export(&reg, &path).unwrap();
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(v["repos"].as_array().unwrap().len(), 1);
}

fn derive(n: &str) -> tadpole_core::types::RepoId {
    crate::registry::derive_repo_id(Path::new(&format!("/w/{n}/.git")))
}

#[test]
fn an_unchanged_export_leaves_the_file_untouched() {
    use std::os::unix::fs::MetadataExt;
    let d = Dirs::new();
    let other = tempfile::tempdir().unwrap();
    let mut reg = d.open();
    ensure(&d.db(), &mut reg, 1_000, None).unwrap();
    let path = export_path(&other.path().join("tadpole.sock"));
    export(&reg, &path).unwrap();
    let ino = fs::metadata(&path).unwrap().ino();
    export(&reg, &path).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().ino(),
        ino,
        "an unchanged export must not replace the file"
    );

    let repo = crate::registry::RepoRecord {
        id: derive("a"),
        display_name: "a".into(),
        common_dir: PathBuf::from("/w/a/.git"),
        primary_path: PathBuf::from("/w/a"),
        volume: tadpole_core::types::VolumeId(1),
        volume_uuid: None,
        backend: tadpole_core::types::BackendId::new("clone"),
        management: crate::registry::Management::Enabled,
        availability: crate::registry::Availability::Available,
    };
    reg.upsert_repo(&repo).unwrap();
    export(&reg, &path).unwrap();
    assert_ne!(
        fs::metadata(&path).unwrap().ino(),
        ino,
        "a changed export replaces the file"
    );
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(v["repos"].as_array().unwrap().len(), 1);
}

#[test]
fn the_export_file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let d = Dirs::new();
    let other = tempfile::tempdir().unwrap();
    let mut reg = d.open();
    ensure(&d.db(), &mut reg, 1_000, None).unwrap();
    let path = export_path(&other.path().join("tadpole.sock"));
    export(&reg, &path).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn the_export_beside_the_socket_replaces_a_stale_one_and_nothing_lands_beside_the_registry() {
    let d = Dirs::new();
    let other = tempfile::tempdir().unwrap();
    let mut reg = d.open();
    ensure(&d.db(), &mut reg, 1_000, None).unwrap();
    let path = export_path(&other.path().join("tadpole.sock"));
    fs::write(&path, r#"{"installed_at": 1, "repos": []}"#).unwrap();
    export(&reg, &path).unwrap();
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(v["installed_at"], 1_000, "the stale file is replaced");
    assert!(
        !d.dir.path().join(EXPORT_FILE).exists(),
        "nothing beside the registry"
    );
    assert!(
        sidecar_path(&d.db()).exists(),
        "the durable date stays beside the registry"
    );
}
