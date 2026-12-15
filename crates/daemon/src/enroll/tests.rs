//! Enrollment tests. Every repository, worktree and database lives in a temp directory;
//! Git runs with an empty HOME and no global or system config.

use super::*;
use std::path::{Path, PathBuf};
use std::process::Command;
use tadpole_core::git::Git;
use tadpole_core::types::{
    BackendError, Capability, Coverage, Support, UnsupportedReason, VolumeId,
};

use crate::registry::{Availability, Management, Presence, RepoRecord, Snapshot};

// ---- helpers --------------------------------------------------------------

struct Sandbox {
    root: PathBuf,
    _dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        // Git prints real paths; /var is a symlink to /private/var on macOS.
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("home")).unwrap();
        std::fs::create_dir_all(root.join("db")).unwrap();
        Sandbox { root, _dir: dir }
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn git(&self) -> Git {
        Git::new().scrubbed(self.home())
    }

    fn registry(&self) -> Registry {
        Registry::open(&self.root.join("db/registry.db")).unwrap()
    }

    fn run(&self, cwd: &Path, args: &[&str]) -> String {
        crate::testsupport::git(self.home(), cwd, args)
    }

    /// A repository with one commit at `<root>/<rel>`.
    fn repo(&self, rel: &str) -> PathBuf {
        let dir = self.root.join(rel);
        std::fs::create_dir_all(&dir).unwrap();
        self.run(&dir, &["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("README"), "hello\n").unwrap();
        self.run(&dir, &["add", "-A"]);
        self.run(&dir, &["commit", "-q", "-m", "first"]);
        dir
    }

    /// A linked worktree of `repo` at `<root>/<rel>`, on a new branch `branch`.
    fn linked(&self, repo: &Path, rel: &str, branch: &str) -> PathBuf {
        let dir = self.root.join(rel);
        self.run(
            repo,
            &["worktree", "add", "-q", "-b", branch, dir.to_str().unwrap()],
        );
        dir
    }

    fn enroller(&self) -> Enroller {
        Enroller::with_probe(self.git(), Box::new(|p| Ok(supported_at(p))))
    }
}

/// Like the real probe: reports the device the path is on.
fn supported_at(path: &Path) -> Capability {
    use std::os::unix::fs::MetadataExt;
    Capability {
        volume: VolumeId(std::fs::metadata(path).unwrap().dev()),
        support: Support::Supported,
    }
}

fn enroll(sb: &Sandbox, reg: &mut Registry, path: &Path) -> EnrollOutcome {
    sb.enroller()
        .enroll(reg, path)
        .unwrap_or_else(|e| panic!("enroll {}: {e}", path.display()))
}

fn repo_of(outcome: &EnrollOutcome) -> &RepoRecord {
    match outcome {
        EnrollOutcome::Enrolled { repo, .. } | EnrollOutcome::AlreadyEnrolled { repo, .. } => repo,
        EnrollOutcome::MovedCandidate { existing, .. } => existing,
    }
}

fn resolved_of(outcome: &EnrollOutcome) -> Option<&Path> {
    match outcome {
        EnrollOutcome::Enrolled { resolved_from, .. }
        | EnrollOutcome::AlreadyEnrolled { resolved_from, .. } => resolved_from.as_deref(),
        EnrollOutcome::MovedCandidate { .. } => None,
    }
}

fn admin_ids(reg: &Registry, repo: &RepoRecord) -> Vec<String> {
    let mut ids: Vec<String> = reg
        .worktrees(&repo.id)
        .unwrap()
        .into_iter()
        .map(|w| w.admin_id)
        .collect();
    ids.sort();
    ids
}

// ---- one enrollment per repository ---------------------------------------

#[test]
fn a_folder_then_its_linked_checkout_is_one_enrollment() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("my repo \u{fc}");
    let fix = sb.linked(&main, "wts/fix login", "fix-login");
    let feat = sb.linked(&main, "wts/feat", "feat");

    let first = enroll(&sb, &mut reg, &main);
    let EnrollOutcome::Enrolled {
        repo,
        resolved_from,
    } = &first
    else {
        panic!("expected Enrolled, got {first:?}");
    };
    assert_eq!(
        *resolved_from, None,
        "the primary checkout resolves to itself"
    );
    assert_eq!(repo.management, Management::Enabled);
    assert_eq!(repo.availability, Availability::Available);
    assert_eq!(repo.primary_path, main);
    assert_eq!(repo.common_dir, main.join(".git"));
    assert_eq!(repo.backend.as_str(), "clone");
    assert_eq!(admin_ids(&reg, repo), ["", "feat", "fix-login"]);

    // Linked checkouts and subdirectories resolve to the same repository.
    let again = enroll(&sb, &mut reg, &fix);
    assert!(matches!(again, EnrollOutcome::AlreadyEnrolled { .. }));
    assert_eq!(repo_of(&again).id, repo.id);
    assert_eq!(resolved_of(&again), Some(fix.as_path()));
    let sub = main.join("sub dir");
    std::fs::create_dir_all(&sub).unwrap();
    let again = enroll(&sb, &mut reg, &sub);
    assert!(matches!(again, EnrollOutcome::AlreadyEnrolled { .. }));
    assert_eq!(resolved_of(&again), Some(sub.as_path()));
    let again = enroll(&sb, &mut reg, &feat);
    assert_eq!(repo_of(&again).id, repo.id);
    let again = enroll(&sb, &mut reg, &main);
    assert_eq!(resolved_of(&again), None);

    assert_eq!(reg.repos().unwrap().len(), 1, "exactly one enrollment");
    assert_eq!(reg.worktrees(&repo.id).unwrap().len(), 3);
}

#[test]
fn a_linked_checkout_first_enrolls_the_repository_it_belongs_to() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let linked = sb.linked(&main, "elsewhere/wt", "topic");

    let first = enroll(&sb, &mut reg, &linked);
    let EnrollOutcome::Enrolled {
        repo,
        resolved_from,
    } = &first
    else {
        panic!("expected Enrolled, got {first:?}");
    };
    assert_eq!(
        repo.primary_path, main,
        "the repository, not the linked path"
    );
    assert_eq!(repo.display_name, "proj");
    assert_eq!(resolved_from.as_deref(), Some(linked.as_path()));

    let again = enroll(&sb, &mut reg, &main);
    assert!(matches!(again, EnrollOutcome::AlreadyEnrolled { .. }));
    assert_eq!(reg.repos().unwrap().len(), 1);
}

#[test]
fn enrollment_records_heads_and_marks_coverage_unknown() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    sb.linked(&main, "wt-a", "a");
    sb.run(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            sb.root.join("wt-d").to_str().unwrap(),
        ],
    );
    let out = enroll(&sb, &mut reg, &main);
    let wts = reg.worktrees(&repo_of(&out).id).unwrap();
    assert_eq!(wts.len(), 3);
    for w in &wts {
        assert_eq!(
            w.coverage,
            Coverage::Unknown,
            "never Managed without an observation"
        );
        assert_eq!(w.presence, Presence::Present);
        assert_eq!(w.last_activity, None);
    }
    let by = |admin: &str| wts.iter().find(|w| w.admin_id == admin).unwrap();
    assert!(matches!(&by("").head, Head::Branch { name, commit: Some(_) } if name == "main"));
    assert!(matches!(&by("wt-a").head, Head::Branch { name, .. } if name == "a"));
    assert!(matches!(&by("wt-d").head, Head::Detached(_)));
}

// ---- refusals -------------------------------------------------------------

#[test]
fn a_path_that_is_not_a_repository_is_refused_and_nothing_is_written() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let plain = sb.root.join("Documents");
    std::fs::create_dir_all(&plain).unwrap();
    let bare = sb.root.join("bare.git");
    sb.run(&sb.root, &["init", "-q", "--bare", bare.to_str().unwrap()]);
    let main = sb.repo("proj");
    let inside_git = main.join(".git");

    for p in [plain.clone(), sb.root.join("missing"), bare, inside_git] {
        match sb.enroller().enroll(&mut reg, &p) {
            Err(EnrollError::NotARepository { path }) => assert_eq!(path, p),
            other => panic!("{}: expected NotARepository, got {other:?}", p.display()),
        }
    }
    assert!(reg.repos().unwrap().is_empty());
}

#[test]
fn an_unsupported_or_unreadable_volume_is_refused_and_nothing_is_written() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let enroller = |f: fn() -> Result<Capability, BackendError>| {
        Enroller::with_probe(sb.git(), Box::new(move |_| f()))
    };

    let e = enroller(|| {
        Ok(Capability {
            volume: VolumeId(77),
            support: Support::Unsupported(UnsupportedReason::NotApfs),
        })
    })
    .enroll(&mut reg, &main);
    assert!(
        matches!(
            e,
            Err(EnrollError::VolumeUnsupported {
                volume: VolumeId(77),
                reason: UnsupportedReason::NotApfs
            })
        ),
        "{e:?}"
    );
    let e = enroller(|| {
        Ok(Capability {
            volume: VolumeId(77),
            support: Support::Unknown,
        })
    })
    .enroll(&mut reg, &main);
    assert!(
        matches!(
            e,
            Err(EnrollError::VolumeUnknown {
                volume: VolumeId(77)
            })
        ),
        "{e:?}"
    );
    let e = enroller(|| Err(BackendError::VolumeOffline)).enroll(&mut reg, &main);
    assert!(matches!(e, Err(EnrollError::VolumeOffline)), "{e:?}");
    assert!(reg.repos().unwrap().is_empty());
}

#[test]
fn the_real_volume_probe_accepts_a_repository_on_this_volume() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let out = Enroller::new(sb.git()).enroll(&mut reg, &main);
    match out {
        Ok(EnrollOutcome::Enrolled { repo, .. }) => assert_ne!(repo.volume, VolumeId(0)),
        // A CI volume that is not APFS is a typed refusal, never a panic.
        Err(EnrollError::VolumeUnsupported { .. }) => {}
        other => panic!("unexpected {other:?}"),
    }
    // Probing leaves nothing behind in the repository's Git directory.
    let leftovers: Vec<_> = std::fs::read_dir(main.join(".git"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("probe") || n.contains("tadpole"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

// ---- moved repositories (review focus 5) ----------------------------------

#[test]
fn a_moved_repository_is_flagged_not_duplicated() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("old place/proj");
    let wt = sb.linked(&main, "wts/feature", "feature");
    let first = enroll(&sb, &mut reg, &main);
    let id = repo_of(&first).id.clone();
    let before = reg.snapshot().unwrap();

    // The owner moves the repository directory. The linked checkout stays where it is.
    let new_main = sb.root.join("new place/proj");
    std::fs::create_dir_all(new_main.parent().unwrap()).unwrap();
    std::fs::rename(&main, &new_main).unwrap();

    let out = enroll(&sb, &mut reg, &new_main);
    let EnrollOutcome::MovedCandidate {
        existing,
        new_common_dir,
        new_primary_path,
        evidence,
    } = out
    else {
        panic!("expected MovedCandidate, got {out:?}");
    };
    assert_eq!(existing.id, id);
    assert_eq!(existing.availability, Availability::Moved);
    assert_eq!(new_common_dir, new_main.join(".git"));
    assert_eq!(new_primary_path, new_main);
    assert_eq!(evidence, MoveEvidence::SharedWorktree(wt.clone()));

    // Flagged: one repository, availability Moved, everything else untouched.
    let after = reg.snapshot().unwrap();
    assert_eq!(after.repos.len(), 1, "never a second enrollment");
    assert_eq!(after.repos[0].availability, Availability::Moved);
    assert_eq!(
        after.repos[0].common_dir,
        main.join(".git"),
        "old location kept for the owner"
    );
    assert_eq!(after.worktrees, before.worktrees);
    let mut expect = before.repos[0].clone();
    expect.availability = Availability::Moved;
    assert_eq!(after.repos[0], expect);

    // Asking again changes nothing.
    enroll(&sb, &mut reg, &new_main);
    assert_eq!(reg.snapshot().unwrap(), after);
}

#[test]
fn confirming_a_move_keeps_identity_settings_and_coverage() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("a/proj");
    sb.linked(&main, "wts/feature", "feature");
    let first = enroll(&sb, &mut reg, &main);
    let id = repo_of(&first).id.clone();
    reg.set_repo_setting(&id, "inactivity_days", &serde_json::json!(14))
        .unwrap();
    let feature = reg
        .worktrees(&id)
        .unwrap()
        .into_iter()
        .find(|w| w.admin_id == "feature")
        .unwrap();
    reg.set_coverage(&feature.id, Coverage::Managed).unwrap();

    let new_main = sb.root.join("b/proj");
    std::fs::create_dir_all(new_main.parent().unwrap()).unwrap();
    std::fs::rename(&main, &new_main).unwrap();
    enroll(&sb, &mut reg, &new_main);

    let e = sb.enroller();
    let repo = e.confirm_move(&mut reg, &id, &new_main).unwrap();
    assert_eq!(repo.id, id);
    assert_eq!(repo.common_dir, new_main.join(".git"));
    assert_eq!(repo.primary_path, new_main);
    assert_eq!(repo.availability, Availability::Available);
    assert_eq!(reg.repos().unwrap().len(), 1);
    assert_eq!(reg.repo_settings(&id).unwrap().len(), 1, "settings survive");
    let feature = reg.worktree(&feature.id).unwrap().unwrap();
    assert_eq!(feature.coverage, Coverage::Managed, "coverage survives");
    assert_eq!(feature.presence, Presence::Present);

    // A path that is not the flagged repository, or a repository not flagged, is refused.
    let other = sb.repo("other");
    assert!(matches!(
        e.confirm_move(&mut reg, &id, &other),
        Err(EnrollError::NotMoved { .. })
    ));
}

#[test]
fn a_moved_repository_without_linked_worktrees_is_recognised_by_commit_and_name() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("one/proj");
    let first = enroll(&sb, &mut reg, &main);
    let new_main = sb.root.join("two/proj");
    std::fs::create_dir_all(new_main.parent().unwrap()).unwrap();
    std::fs::rename(&main, &new_main).unwrap();

    let out = enroll(&sb, &mut reg, &new_main);
    assert!(
        matches!(
            out,
            EnrollOutcome::MovedCandidate {
                evidence: MoveEvidence::SameCommitAndName,
                ..
            }
        ),
        "{out:?}"
    );
    assert_eq!(reg.repos().unwrap().len(), 1);
    assert_eq!(reg.repos().unwrap()[0].id, repo_of(&first).id);
}

/// #814 item 1: `confirm_move` refuses a repository never flagged `Moved`, even when
/// its old path is gone and the new path looks like the same repository.
#[test]
fn confirm_move_refuses_a_repository_never_flagged_moved() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("a/proj");
    let id = repo_of(&enroll(&sb, &mut reg, &main)).id.clone();
    let new_main = sb.root.join("b/proj");
    std::fs::create_dir_all(new_main.parent().unwrap()).unwrap();
    std::fs::rename(&main, &new_main).unwrap();
    let before = reg.snapshot().unwrap();

    let err = sb
        .enroller()
        .confirm_move(&mut reg, &id, &new_main)
        .expect_err("must be flagged Moved first");

    assert!(matches!(err, EnrollError::NotMoved { .. }), "{err:?}");
    let rec = reg.repo(&id).unwrap().unwrap();
    assert_eq!(rec.availability, Availability::Available);
    assert_eq!(rec.primary_path, main, "old location kept");
    assert_eq!(reg.snapshot().unwrap(), before, "nothing was changed");
}

/// #814 item 2: a gone repository's HEAD commit in a differently named repository is
/// not a move; a move also requires the same directory name.
#[test]
fn a_gone_repositorys_commit_in_a_differently_named_repository_is_not_a_move() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("one/proj");
    enroll(&sb, &mut reg, &main);
    let other = sb.root.join("one/other");
    let st = Command::new("/bin/cp")
        .arg("-R")
        .arg(&main)
        .arg(&other)
        .status()
        .unwrap();
    assert!(st.success());
    std::fs::rename(&main, sb.root.join("one/gone")).unwrap();

    let out = enroll(&sb, &mut reg, &other);

    assert!(matches!(out, EnrollOutcome::Enrolled { .. }), "{out:?}");
    assert_eq!(reg.repos().unwrap().len(), 2);
}

#[test]
fn a_copy_while_the_original_exists_is_a_separate_enrollment() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    enroll(&sb, &mut reg, &main);
    let copy = sb.root.join("proj-copy");
    let st = Command::new("/bin/cp")
        .arg("-R")
        .arg(&main)
        .arg(&copy)
        .status()
        .unwrap();
    assert!(st.success());
    let out = enroll(&sb, &mut reg, &copy);
    assert!(matches!(out, EnrollOutcome::Enrolled { .. }), "{out:?}");
    assert_eq!(reg.repos().unwrap().len(), 2);
}

#[test]
fn a_repository_on_an_offline_volume_is_never_called_moved() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    // A registered repository whose path is gone and whose recorded volume is not
    // the one that path now resolves to: an unmounted volume, not a move.
    let gone = RepoRecord {
        id: derive_repo_id(Path::new("/Volumes/Work/lib/.git")),
        display_name: "lib".into(),
        common_dir: sb.root.join("Work/lib/.git"),
        primary_path: sb.root.join("Work/lib"),
        volume: VolumeId(4_242_424),
        backend: tadpole_core::types::BackendId::new("clone"),
        management: Management::Enabled,
        availability: Availability::Available,
    };
    reg.upsert_repo(&gone).unwrap();
    let main = sb.repo("proj");
    let out = enroll(&sb, &mut reg, &main);
    assert!(matches!(out, EnrollOutcome::Enrolled { .. }), "{out:?}");
    assert_eq!(reg.repo(&gone.id).unwrap().unwrap(), gone, "untouched");
}

// ---- pause ------------------------------------------------------------------

#[test]
fn pause_stops_new_enrollment_and_adoption_and_nothing_else() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    sb.linked(&main, "wt-a", "a");
    let out = enroll(&sb, &mut reg, &main);
    let id = repo_of(&out).id.clone();
    let a = reg
        .worktrees(&id)
        .unwrap()
        .into_iter()
        .find(|w| w.admin_id == "wt-a")
        .unwrap();
    reg.set_coverage(&a.id, Coverage::Managed).unwrap();
    reg.set_last_activity(&a.id, Some(5)).unwrap();
    reg.set_repo_setting(&id, "merge_target", &serde_json::json!("origin/main"))
        .unwrap();
    reg.add_pending_adoption(
        &id,
        Path::new("/x/y"),
        tadpole_core::types::PendingReason::Settling,
        None,
    )
    .unwrap();
    reg.add_counter("creates", 3).unwrap();
    let before: Snapshot = reg.snapshot().unwrap();

    let e = sb.enroller();
    assert!(allows_new_work(repo_of(&out)));
    let paused = e.pause(&mut reg, &id).unwrap();
    assert_eq!(paused.management, Management::Paused);
    assert!(!allows_new_work(&paused));

    // Only the management flag changed.
    let after = reg.snapshot().unwrap();
    assert_eq!(
        after.worktrees, before.worktrees,
        "worktrees, coverage and activity untouched"
    );
    let mut want = before.repos.clone();
    want[0].management = Management::Paused;
    assert_eq!(after.repos, want);
    assert_eq!(reg.repo_settings(&id).unwrap().len(), 1);
    assert_eq!(reg.pending_adoptions(&id).unwrap().len(), 1);
    assert_eq!(reg.counter("creates").unwrap(), 3);

    // Pausing twice is fine.
    e.pause(&mut reg, &id).unwrap();
    assert_eq!(reg.snapshot().unwrap(), after);

    // A new linked checkout appears. Enrolling its path finds the repository but adds nothing.
    let fresh = sb.linked(&main, "wt-new", "new");
    let out = enroll(&sb, &mut reg, &fresh);
    assert!(matches!(out, EnrollOutcome::AlreadyEnrolled { .. }));
    assert_eq!(
        repo_of(&out).management,
        Management::Paused,
        "enrolling does not resume"
    );
    assert_eq!(
        reg.snapshot().unwrap(),
        after,
        "no new worktree row while paused"
    );

    assert!(matches!(
        e.pause(&mut reg, &derive_repo_id(Path::new("/ghost/.git"))),
        Err(EnrollError::RepoNotFound { .. })
    ));
}

#[test]
fn allows_new_work_needs_enabled_and_available() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let out = enroll(&sb, &mut reg, &sb.repo("proj"));
    let mut r = repo_of(&out).clone();
    assert!(allows_new_work(&r));
    r.availability = Availability::Moved;
    assert!(!allows_new_work(&r));
    r.availability = Availability::VolumeOffline;
    assert!(!allows_new_work(&r));
    r.availability = Availability::Available;
    r.management = Management::Paused;
    assert!(!allows_new_work(&r));
}

// ---- resume -----------------------------------------------------------------

#[test]
fn resume_reconciles_against_git_and_keeps_owner_state() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let keep = sb.linked(&main, "wt-keep", "keep");
    let drop_it = sb.linked(&main, "wt-drop", "drop");
    let hand = sb.linked(&main, "wt-hand", "hand");
    let out = enroll(&sb, &mut reg, &main);
    let id = repo_of(&out).id.clone();
    let keep_row = reg
        .worktrees(&id)
        .unwrap()
        .into_iter()
        .find(|w| w.admin_id == "wt-keep")
        .unwrap();
    reg.set_coverage(&keep_row.id, Coverage::Managed).unwrap();
    let e = sb.enroller();
    e.pause(&mut reg, &id).unwrap();

    // While paused: Git adds one worktree, Git removes one, the owner deletes one by hand.
    let added = sb.linked(&main, "wt-added", "added");
    sb.run(
        &main,
        &["worktree", "remove", "--force", drop_it.to_str().unwrap()],
    );
    std::fs::remove_dir_all(&hand).unwrap();
    sb.run(&keep, &["commit", "-q", "--allow-empty", "-m", "more"]);
    assert_eq!(
        admin_ids(&reg, repo_of(&out)).len(),
        4,
        "paused registry is still stale"
    );

    let resumed = e.resume(&mut reg, &id).unwrap();
    assert_eq!(resumed.repo.management, Management::Enabled);
    assert_eq!(resumed.report.worktrees_added, 1);
    assert_eq!(resumed.report.worktrees_removed, 1);

    let wts = reg.worktrees(&id).unwrap();
    let by = |a: &str| wts.iter().find(|w| w.admin_id == a);
    assert!(by("wt-added").is_some());
    assert!(by("wt-drop").is_none(), "Git deregistered it");
    let hand_row = by("wt-hand").expect("a hand-deleted checkout is flagged, never pruned");
    assert_eq!(hand_row.presence, Presence::Missing);
    let keep_row = by("wt-keep").unwrap();
    assert_eq!(keep_row.coverage, Coverage::Managed, "owner state kept");
    assert!(matches!(&keep_row.head, Head::Branch { name, .. } if name == "keep"));
    assert_eq!(by("wt-added").unwrap().coverage, Coverage::Unknown);
    let _ = added;
}

#[test]
fn resume_of_an_offline_volume_changes_nothing() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let gone = RepoRecord {
        id: derive_repo_id(Path::new("/ext/lib/.git")),
        display_name: "lib".into(),
        common_dir: sb.root.join("ext/lib/.git"),
        primary_path: sb.root.join("ext/lib"),
        volume: VolumeId(4_242_424),
        backend: tadpole_core::types::BackendId::new("clone"),
        management: Management::Paused,
        availability: Availability::VolumeOffline,
    };
    reg.upsert_repo(&gone).unwrap();
    let before = reg.snapshot().unwrap();
    match sb.enroller().resume(&mut reg, &gone.id) {
        Err(EnrollError::VolumeUnavailable { repo, volume }) => {
            assert_eq!(repo, gone.id);
            assert_eq!(volume, VolumeId(4_242_424));
        }
        other => panic!("expected VolumeUnavailable, got {other:?}"),
    }
    assert_eq!(reg.snapshot().unwrap(), before, "nothing was changed");
}

#[test]
fn resume_of_a_repository_whose_path_is_gone_flags_it_moved_and_stays_paused() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let id = repo_of(&enroll(&sb, &mut reg, &main)).id.clone();
    let e = sb.enroller();
    e.pause(&mut reg, &id).unwrap();
    std::fs::rename(&main, sb.root.join("renamed")).unwrap();

    assert!(matches!(
        e.resume(&mut reg, &id),
        Err(EnrollError::Moved { .. })
    ));
    let rec = reg.repo(&id).unwrap().unwrap();
    assert_eq!(rec.management, Management::Paused);
    assert_eq!(rec.availability, Availability::Moved);
    assert_eq!(reg.worktrees(&id).unwrap().len(), 1, "nothing pruned");

    assert!(matches!(
        e.resume(&mut reg, &derive_repo_id(Path::new("/ghost/.git"))),
        Err(EnrollError::RepoNotFound { .. })
    ));
}

#[test]
fn resume_after_a_confirmed_move_works() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let id = repo_of(&enroll(&sb, &mut reg, &main)).id.clone();
    let e = sb.enroller();
    e.pause(&mut reg, &id).unwrap();
    let new_main = sb.root.join("elsewhere/proj");
    std::fs::create_dir_all(new_main.parent().unwrap()).unwrap();
    std::fs::rename(&main, &new_main).unwrap();
    enroll(&sb, &mut reg, &new_main);
    e.confirm_move(&mut reg, &id, &new_main).unwrap();
    let resumed = e.resume(&mut reg, &id).unwrap();
    assert_eq!(resumed.repo.management, Management::Enabled);
    assert_eq!(resumed.repo.availability, Availability::Available);
    assert_eq!(reg.repos().unwrap().len(), 1);
}

#[test]
fn a_new_repository_at_the_old_path_of_a_moved_one_gets_its_own_id() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("a/proj");
    let old = repo_of(&enroll(&sb, &mut reg, &main)).clone();
    let new_main = sb.root.join("b/proj");
    std::fs::create_dir_all(new_main.parent().unwrap()).unwrap();
    std::fs::rename(&main, &new_main).unwrap();
    enroll(&sb, &mut reg, &new_main);
    sb.enroller()
        .confirm_move(&mut reg, &old.id, &new_main)
        .unwrap();
    let moved = reg.repo(&old.id).unwrap().unwrap();

    // A different repository is cloned into the first one's old location.
    let fresh = sb.repo("a/proj");
    let out = enroll(&sb, &mut reg, &fresh);
    let EnrollOutcome::Enrolled { repo, .. } = out else {
        panic!("expected Enrolled, got {out:?}");
    };
    assert_ne!(repo.id, old.id, "the moved repository's id is not reused");
    assert_eq!(repo.common_dir, fresh.join(".git"));
    assert_eq!(
        reg.repo(&old.id).unwrap().unwrap(),
        moved,
        "moved record untouched"
    );
    assert_eq!(reg.repos().unwrap().len(), 2);
    assert_eq!(reg.worktrees(&repo.id).unwrap().len(), 1);
    assert_eq!(reg.worktrees(&old.id).unwrap().len(), 1);
}

/// A moved repository with a flagged record, ready for `confirm_move`.
fn flagged_move(sb: &Sandbox, reg: &mut Registry) -> (RepoRecord, PathBuf) {
    let main = sb.repo("a/proj");
    let old = repo_of(&enroll(sb, reg, &main)).clone();
    let new_main = sb.root.join("b/proj");
    std::fs::create_dir_all(new_main.parent().unwrap()).unwrap();
    std::fs::rename(&main, &new_main).unwrap();
    enroll(sb, reg, &new_main);
    (old, new_main)
}

#[test]
fn confirm_move_records_the_volume_the_repository_now_lives_on() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let (old, new_main) = flagged_move(&sb, &mut reg);
    // The new location reports another volume, as after a move to an external drive.
    let elsewhere = Enroller::with_probe(
        sb.git(),
        Box::new(|_| {
            Ok(Capability {
                volume: VolumeId(31_337),
                support: Support::Supported,
            })
        }),
    );
    let repo = elsewhere
        .confirm_move(&mut reg, &old.id, &new_main)
        .unwrap();
    assert_eq!(repo.volume, VolumeId(31_337), "not the old volume id");
    assert_eq!(reg.repo(&old.id).unwrap().unwrap().volume, VolumeId(31_337));
    assert_eq!(repo.availability, Availability::Available);
}

#[test]
fn confirm_move_refuses_a_volume_that_cannot_host_clones_and_changes_nothing() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let (old, new_main) = flagged_move(&sb, &mut reg);
    let before = reg.snapshot().unwrap();
    let with = |f: fn() -> Result<Capability, BackendError>| {
        Enroller::with_probe(sb.git(), Box::new(move |_| f()))
    };

    let e = with(|| {
        Ok(Capability {
            volume: VolumeId(77),
            support: Support::Unsupported(UnsupportedReason::NotApfs),
        })
    })
    .confirm_move(&mut reg, &old.id, &new_main);
    assert!(
        matches!(
            e,
            Err(EnrollError::VolumeUnsupported {
                volume: VolumeId(77),
                reason: UnsupportedReason::NotApfs
            })
        ),
        "{e:?}"
    );
    let e = with(|| {
        Ok(Capability {
            volume: VolumeId(77),
            support: Support::Unknown,
        })
    })
    .confirm_move(&mut reg, &old.id, &new_main);
    assert!(
        matches!(
            e,
            Err(EnrollError::VolumeUnknown {
                volume: VolumeId(77)
            })
        ),
        "{e:?}"
    );
    let e = with(|| Err(BackendError::VolumeOffline)).confirm_move(&mut reg, &old.id, &new_main);
    assert!(matches!(e, Err(EnrollError::VolumeOffline)), "{e:?}");

    assert_eq!(
        reg.snapshot().unwrap(),
        before,
        "still flagged Moved at the old location"
    );
    assert_eq!(
        reg.repo(&old.id).unwrap().unwrap().availability,
        Availability::Moved
    );
}

// ---- per-repository enrollment date (owner refinement 2026-12-08) -----------------

fn enroller_at(sb: &Sandbox, at: i64) -> Enroller {
    sb.enroller().with_clock(Box::new(move || at))
}

#[test]
fn two_repositories_enrolled_at_different_times_keep_their_own_dates() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let (a, b) = (sb.repo("a"), sb.repo("b"));
    let ra = repo_of(&enroller_at(&sb, 1_000).enroll(&mut reg, &a).unwrap()).clone();
    let rb = repo_of(&enroller_at(&sb, 2_000).enroll(&mut reg, &b).unwrap()).clone();
    assert_eq!(reg.repo_enrolled_at(&ra.id).unwrap(), Some(1_000));
    assert_eq!(reg.repo_enrolled_at(&rb.id).unwrap(), Some(2_000));
}

#[test]
fn enrolling_again_pause_and_resume_keep_the_date() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let a = sb.repo("a");
    let repo = repo_of(&enroller_at(&sb, 1_000).enroll(&mut reg, &a).unwrap()).clone();
    // The same repository again, much later: already enrolled, same date.
    let again = enroller_at(&sb, 9_000).enroll(&mut reg, &a).unwrap();
    assert!(matches!(again, EnrollOutcome::AlreadyEnrolled { .. }));
    let later = enroller_at(&sb, 9_500);
    later.pause(&mut reg, &repo.id).unwrap();
    later.resume(&mut reg, &repo.id).unwrap();
    assert_eq!(reg.repo_enrolled_at(&repo.id).unwrap(), Some(1_000));
}

#[test]
fn release_then_enroll_the_same_repository_starts_a_new_date() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let a = sb.repo("a");
    let repo = repo_of(&enroller_at(&sb, 1_000).enroll(&mut reg, &a).unwrap()).clone();
    crate::leave::leave(&mut reg, &repo.id, false).unwrap();
    let again = repo_of(&enroller_at(&sb, 5_000).enroll(&mut reg, &a).unwrap()).clone();
    assert_eq!(reg.repo_enrolled_at(&again.id).unwrap(), Some(5_000));
}
