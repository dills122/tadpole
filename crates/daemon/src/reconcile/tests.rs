//! Reconcile tests (scenario S10, review focus 4 and 5). Every repository, worktree and
//! database lives in a temp directory; Git runs with an empty HOME and no global or
//! system config. Volume tests use an isolated `hdiutil` APFS image and are skipped
//! (loudly) when one cannot be made, unless `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1`.

use super::*;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

use tadpole_core::backend::StorageBackend;
use tadpole_core::clone::backend::{CloneBackend, PathRepoResolver};
use tadpole_core::git::Git;
use tadpole_core::types::{
    Capability, CommitId, Coverage, CreateOutcome, CreateRequest, RepoId, Support, Target, VolumeId,
};

use crate::enroll::{EnrollOutcome, Enroller};
use crate::registry::{Availability, Head, Presence, RepoRecord};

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

    fn run_in(&self, home: &Path, cwd: &Path, args: &[&str]) -> String {
        crate::testsupport::git(home, cwd, args)
    }

    fn run(&self, cwd: &Path, args: &[&str]) -> String {
        self.run_in(&self.home(), cwd, args)
    }

    /// A repository with one commit at `<root>/<rel>`.
    fn repo_in(&self, base: &Path, rel: &str) -> PathBuf {
        let dir = base.join(rel);
        std::fs::create_dir_all(&dir).unwrap();
        self.run(&dir, &["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("README"), "hello\n").unwrap();
        self.run(&dir, &["add", "-A"]);
        self.run(&dir, &["commit", "-q", "-m", "first"]);
        dir
    }

    fn repo(&self, rel: &str) -> PathBuf {
        self.repo_in(&self.root, rel)
    }

    /// A linked worktree of `repo` at `at`, on a new branch `branch`, made by plain Git.
    fn linked_at(&self, repo: &Path, at: &Path, branch: &str) -> PathBuf {
        self.run(
            repo,
            &["worktree", "add", "-q", "-b", branch, at.to_str().unwrap()],
        );
        at.to_path_buf()
    }

    fn linked(&self, repo: &Path, rel: &str, branch: &str) -> PathBuf {
        self.linked_at(repo, &self.root.join(rel), branch)
    }

    fn enroll(&self, reg: &mut Registry, path: &Path) -> RepoRecord {
        let enroller = Enroller::with_probe(self.git(), Box::new(|p| Ok(supported_at(p))));
        match enroller.enroll(reg, path).expect("enroll") {
            EnrollOutcome::Enrolled { repo, .. } | EnrollOutcome::AlreadyEnrolled { repo, .. } => {
                repo
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    fn reconciler(&self) -> Reconciler {
        Reconciler::new(self.git())
    }
}

fn supported_at(path: &Path) -> Capability {
    use std::os::unix::fs::MetadataExt;
    Capability {
        volume: VolumeId(std::fs::metadata(path).unwrap().dev()),
        support: Support::Supported,
    }
}

fn rows(reg: &Registry, repo: &RepoRecord) -> Vec<WorktreeRecord> {
    let mut v = reg.worktrees(&repo.id).unwrap();
    v.sort_by(|a, b| a.path.cmp(&b.path));
    v
}

fn row_at(reg: &Registry, repo: &RepoRecord, path: &Path) -> Option<WorktreeRecord> {
    rows(reg, repo).into_iter().find(|w| w.path == path)
}

fn listed(sb: &Sandbox, repo: &Path) -> Vec<PathBuf> {
    sb.git()
        .worktree_list(repo)
        .unwrap()
        .into_iter()
        .map(|w| w.path)
        .collect()
}

fn branch_exists(sb: &Sandbox, repo: &Path, name: &str) -> bool {
    !sb.run(repo, &["branch", "--list", name]).is_empty()
}

fn reconcile(sb: &Sandbox, reg: &mut Registry) -> PassReport {
    sb.reconciler().reconcile_all(reg).expect("reconcile")
}

fn outcome<'a>(report: &'a PassReport, repo: &RepoRecord) -> &'a RepoOutcome {
    report
        .repos
        .iter()
        .find(|r| r.repo == repo.id)
        .expect("repository in report")
}

/// Everything a failing offline-volume test needs to say why (#256: the failure on main left no
/// log). The registry rows, the device of the repository, of the mount point and of its parent,
/// the entries left in the mount point, what Git lists, and which of the sandbox's mounts the
/// system still has. Built only for a failure message, so a passing run pays nothing for it.
fn volume_state(
    sb: &Sandbox,
    reg: &Registry,
    repo: &RepoRecord,
    main: &Path,
    mount: &Path,
) -> String {
    use std::os::unix::fs::MetadataExt;
    let dev = |p: &Path| match std::fs::metadata(p) {
        Ok(m) => m.dev().to_string(),
        Err(e) => format!("({e})"),
    };
    let entries = |p: &Path| match std::fs::read_dir(p) {
        Ok(d) => d
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>(),
        Err(e) => vec![format!("({e})")],
    };
    let mounts = Command::new("mount")
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| l.contains(sb.root.to_str().unwrap_or("?")))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    format!(
        "registry rows: {:?}\nrepo volume {:?}; dev(repo)={} dev(mount)={} dev(mount parent)={}\n\
         entries in the mount point: {:?}\ngit lists: {:?}\nsystem mounts under the sandbox: {:?}",
        rows(reg, repo),
        repo.volume,
        dev(main),
        dev(mount),
        dev(mount.parent().unwrap_or(mount)),
        entries(mount),
        listed(sb, main),
        mounts
    )
}

fn obs<'a>(o: &'a RepoOutcome, path: &Path) -> &'a WorktreeObs {
    o.worktrees
        .iter()
        .find(|w| w.path == path)
        .unwrap_or_else(|| panic!("no observation for {}", path.display()))
}

// ---- created and removed via Git ------------------------------------------------

#[test]
fn a_worktree_added_and_removed_through_git_follows_git() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let repo = sb.enroll(&mut reg, &main);
    assert_eq!(rows(&reg, &repo).len(), 1);
    let rc = sb.reconciler(); // one running daemon: it remembers where it saw things

    let wt = sb.linked(&main, "wts/feat", "feat");
    let report = rc.reconcile_all(&mut reg).unwrap();
    let row = row_at(&reg, &repo, &wt).expect("new worktree appears");
    assert_eq!(row.presence, Presence::Present);
    assert_eq!(row.admin_id, "feat");
    assert!(matches!(&row.head, Head::Branch { name, .. } if name == "feat"));
    assert_eq!(
        row.coverage,
        Coverage::Unknown,
        "reconcile never claims Managed"
    );
    assert_eq!(
        outcome(&report, &repo).availability,
        Availability::Available
    );
    assert_eq!(obs(outcome(&report, &repo), &wt).origin, Origin::FoundLater);
    assert_eq!(obs(outcome(&report, &repo), &main).origin, Origin::Primary);

    // Removed through Git: directory and registration both go, the row follows.
    sb.run(&main, &["worktree", "remove", wt.to_str().unwrap()]);
    let report = rc.reconcile_all(&mut reg).unwrap();
    assert!(row_at(&reg, &repo, &wt).is_none(), "Git removed it");
    assert_eq!(outcome(&report, &repo).removed.len(), 1);
    assert_eq!(outcome(&report, &repo).removed[0].path, wt);
    assert!(branch_exists(&sb, &main, "feat"), "the branch is untouched");
    assert_eq!(rows(&reg, &repo).len(), 1);
}

#[test]
fn a_second_pass_changes_nothing() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    sb.linked(&main, "wts/a", "a");
    sb.enroll(&mut reg, &main);
    reconcile(&sb, &mut reg);
    let before = reg.snapshot().unwrap();
    reconcile(&sb, &mut reg);
    assert_eq!(reg.snapshot().unwrap(), before);
}

// ---- created through the service (the shim's backend) ------------------------------

#[test]
fn a_worktree_created_through_the_backend_is_recorded_as_shim_created() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let repo = sb.enroll(&mut reg, &main);
    let plain = sb.linked(&main, "wts/plain", "plain");

    // The shim calls `create_view` on the clone backend (create dispatch in the shim
    // binary is not wired yet, item 1.6 notes), so this is the same code path.
    let backend =
        CloneBackend::new(Arc::new(PathRepoResolver::with_git(sb.git()))).with_git(sb.git());
    let head = CommitId::new(sb.run(&main, &["rev-parse", "HEAD"]));
    let made = backend
        .create_view(&CreateRequest {
            repo: RepoId::new(main.to_string_lossy()),
            worktree_path: sb.root.join("wts/shimmed"),
            target: Target::NewBranch {
                name: "shimmed".into(),
                at: head,
            },
        })
        .expect("create through the backend");
    let CreateOutcome::Created(made) = made else {
        panic!("the backend delegated: {made:?}");
    };

    let report = reconcile(&sb, &mut reg);
    let o = outcome(&report, &repo);
    match &obs(o, &made.path).origin {
        Origin::Shim { op } => assert!(!op.is_empty()),
        other => panic!("expected Shim, got {other:?}"),
    }
    assert_eq!(obs(o, &plain).origin, Origin::FoundLater);
    assert_eq!(
        reg.worktrees(&repo.id).unwrap().len(),
        3,
        "both are registered rows"
    );
}

#[test]
fn an_unfinished_shim_creation_is_reported_as_creating_not_found_later() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let repo = sb.enroll(&mut reg, &main);
    // A registered worktree whose operation record is still on disk and has no marker:
    // the shim registered it and has not finished.
    let wt = sb.linked(&main, "wts/half", "half");
    let ops = main.join(".git/tadpole/ops");
    std::fs::create_dir_all(&ops).unwrap();
    let mut rec = Vec::new();
    for (k, v) in [
        ("worktree", wt.to_str().unwrap()),
        ("staging", "/nonexistent-staging"),
        ("kind", "create"),
    ] {
        rec.extend_from_slice(k.as_bytes());
        rec.push(0);
        rec.extend_from_slice(v.as_bytes());
        rec.push(0);
    }
    std::fs::write(ops.join("op-123"), rec).unwrap();

    let report = reconcile(&sb, &mut reg);
    assert_eq!(
        obs(outcome(&report, &repo), &wt).origin,
        Origin::Creating {
            op: "op-123".into()
        }
    );
}

// ---- by hand ----------------------------------------------------------------

#[test]
fn rm_rf_of_a_worktree_outside_git_is_missing_and_never_pruned() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/gone", "gone");
    let keep = sb.linked(&main, "wts/keep", "keep");
    let repo = sb.enroll(&mut reg, &main);
    let id = row_at(&reg, &repo, &wt).unwrap().id;
    reg.set_coverage(&id, Coverage::Managed).unwrap();
    reg.set_last_activity(&id, Some(1234)).unwrap();

    std::fs::remove_dir_all(&wt).unwrap(); // by hand, Git is not told

    for _ in 0..2 {
        let report = reconcile(&sb, &mut reg);
        let o = outcome(&report, &repo);
        let w = obs(o, &wt);
        assert_eq!(w.presence, Presence::Missing);
        assert!(w.listed_by_git, "Git still lists it");
        assert!(
            w.prunable.is_some(),
            "Git calls it prunable; we only report"
        );
        assert!(o.removed.is_empty());
        assert_eq!(obs(o, &keep).presence, Presence::Present);
    }

    let row = row_at(&reg, &repo, &wt).expect("the row stays");
    assert_eq!(row.presence, Presence::Missing);
    assert_eq!(row.coverage, Coverage::Managed, "owner state kept");
    assert_eq!(row.last_activity, Some(1234));
    // Nothing was pruned: Git still has the registration and the branch.
    assert!(listed(&sb, &main).contains(&wt));
    assert!(main.join(".git/worktrees/gone").is_dir());
    assert!(branch_exists(&sb, &main, "gone"));
    assert!(!wt.exists(), "and nothing was recreated");
}

#[test]
fn a_directory_that_comes_back_is_present_again() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/back", "back");
    let repo = sb.enroll(&mut reg, &main);
    let away = sb.root.join("away");
    std::fs::rename(&wt, &away).unwrap();
    reconcile(&sb, &mut reg);
    assert_eq!(
        row_at(&reg, &repo, &wt).unwrap().presence,
        Presence::Missing
    );
    std::fs::rename(&away, &wt).unwrap();
    reconcile(&sb, &mut reg);
    assert_eq!(
        row_at(&reg, &repo, &wt).unwrap().presence,
        Presence::Present
    );
}

#[test]
fn a_directory_moved_by_hand_and_repaired_keeps_its_row() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/old", "mv");
    let repo = sb.enroll(&mut reg, &main);
    let id = row_at(&reg, &repo, &wt).unwrap().id;

    let new = sb.root.join("wts/new");
    std::fs::rename(&wt, &new).unwrap();
    reconcile(&sb, &mut reg);
    assert_eq!(
        reg.worktree(&id).unwrap().unwrap().presence,
        Presence::Missing
    );

    sb.run(&main, &["worktree", "repair", new.to_str().unwrap()]);
    reconcile(&sb, &mut reg);
    let row = reg.worktree(&id).unwrap().expect("same row, same id");
    assert_eq!(row.path, new);
    assert_eq!(row.presence, Presence::Present);
    assert_eq!(rows(&reg, &repo).len(), 2);
}

#[test]
fn a_registration_removed_by_hand_drops_the_row_and_touches_no_files() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/orphan", "orphan");
    let repo = sb.enroll(&mut reg, &main);
    std::fs::write(wt.join("scratch.txt"), "mine").unwrap();

    std::fs::remove_dir_all(main.join(".git/worktrees/orphan")).unwrap();
    let report = reconcile(&sb, &mut reg);
    assert!(row_at(&reg, &repo, &wt).is_none(), "Git no longer lists it");
    assert_eq!(outcome(&report, &repo).removed.len(), 1);
    assert_eq!(
        std::fs::read_to_string(wt.join("scratch.txt")).unwrap(),
        "mine",
        "the directory is never touched"
    );
}

#[test]
fn locked_and_prunable_are_recorded_and_locks_are_never_changed() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let user = sb.linked(&main, "wts/user", "user");
    let ours = sb.linked(&main, "wts/ours", "ours");
    let unlocked = sb.linked(&main, "wts/open", "open");
    sb.run(
        &main,
        &[
            "worktree",
            "lock",
            "--reason",
            "user's reason",
            user.to_str().unwrap(),
        ],
    );
    sb.run(&main, &["worktree", "lock", ours.to_str().unwrap()]);
    let repo = sb.enroll(&mut reg, &main);
    std::fs::remove_dir_all(&user).unwrap();
    std::fs::remove_dir_all(&unlocked).unwrap();
    let lock_file = |n: &str| std::fs::read(main.join(format!(".git/worktrees/{n}/locked"))).ok();
    let before = (lock_file("user"), lock_file("ours"), lock_file("open"));

    let report = reconcile(&sb, &mut reg);
    let o = outcome(&report, &repo);
    assert_eq!(
        obs(o, &user)
            .locked
            .as_ref()
            .and_then(|m| m.reason.as_deref()),
        Some("user's reason")
    );
    assert!(
        obs(o, &user).prunable.is_none(),
        "a locked entry is not prunable"
    );
    assert!(obs(o, &ours).locked.is_some());
    assert!(obs(o, &unlocked).locked.is_none());
    assert!(obs(o, &unlocked).prunable.is_some());
    assert_eq!(obs(o, &user).presence, Presence::Missing);

    let after = (lock_file("user"), lock_file("ours"), lock_file("open"));
    assert_eq!(before, after, "no lock was added, removed or rewritten");
    assert!(main.join(".git/worktrees/open").is_dir(), "no prune either");
}

// ---- moved and unreadable repositories -------------------------------------------------

#[test]
fn a_moved_repository_is_flagged_not_duplicated() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/feat", "feat");
    let repo = sb.enroll(&mut reg, &main);

    let moved = sb.root.join("elsewhere/proj");
    std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
    std::fs::rename(&main, &moved).unwrap();
    let report = reconcile(&sb, &mut reg);

    assert_eq!(outcome(&report, &repo).availability, Availability::Moved);
    let repos = reg.repos().unwrap();
    assert_eq!(repos.len(), 1, "no second enrollment appears");
    assert_eq!(repos[0].availability, Availability::Moved);
    assert_eq!(repos[0].common_dir, main.join(".git"), "path not rewritten");
    let all = rows(&reg, &repo);
    assert_eq!(all.len(), 2, "no row is removed");
    assert!(
        all.iter().all(|w| w.presence == Presence::Unknown),
        "{all:?}"
    );
    assert!(row_at(&reg, &repo, &wt).is_some());

    // The Enroller still sees a candidate, not a new repository, at the new place.
    let enroller = Enroller::with_probe(sb.git(), Box::new(|p| Ok(supported_at(p))));
    let out = enroller.enroll(&mut reg, &moved).unwrap();
    assert!(
        matches!(out, EnrollOutcome::MovedCandidate { .. }),
        "{out:?}"
    );
    assert_eq!(reg.repos().unwrap().len(), 1);

    // Moving it back heals the flag on the next pass.
    std::fs::rename(&moved, &main).unwrap();
    reconcile(&sb, &mut reg);
    assert_eq!(
        reg.repos().unwrap()[0].availability,
        Availability::Available
    );
    assert_eq!(
        row_at(&reg, &repo, &wt).unwrap().presence,
        Presence::Present
    );
}

#[test]
fn a_repository_on_an_unreachable_volume_is_unknown_and_nothing_is_removed() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/feat", "feat");
    let repo = sb.enroll(&mut reg, &main);
    // The recorded volume is not the one the path resolves to now: an unmounted volume.
    let mut ghost = reg.repo(&repo.id).unwrap().unwrap();
    ghost.volume = VolumeId(ghost.volume.0 + 1);
    reg.upsert_repo(&ghost).unwrap();
    std::fs::rename(&main, sb.root.join("hidden")).unwrap();

    let report = reconcile(&sb, &mut reg);
    assert_eq!(
        outcome(&report, &repo).availability,
        Availability::VolumeOffline
    );
    let all = rows(&reg, &repo);
    assert_eq!(all.len(), 2, "nothing removed");
    assert!(row_at(&reg, &repo, &wt).is_some());
    assert!(all.iter().all(|w| w.presence != Presence::Present));
}

#[test]
fn a_repository_git_cannot_read_is_unknown_and_nothing_is_removed() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/feat", "feat");
    let repo = sb.enroll(&mut reg, &main);
    std::fs::write(main.join(".git/HEAD"), "garbage\n").unwrap();

    let report = reconcile(&sb, &mut reg);
    let o = outcome(&report, &repo);
    assert_eq!(o.availability, Availability::Unknown, "{o:?}");
    assert!(o.reason.is_some());
    assert!(row_at(&reg, &repo, &wt).is_some());
    assert_eq!(rows(&reg, &repo).len(), 2);
    // The failure is not sticky.
    std::fs::write(main.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    reconcile(&sb, &mut reg);
    assert_eq!(
        reg.repos().unwrap()[0].availability,
        Availability::Available
    );
}

#[test]
fn an_unreadable_path_is_unknown_not_missing() {
    use std::os::unix::fs::PermissionsExt;
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/feat", "feat");
    let repo = sb.enroll(&mut reg, &main);
    let dir = wt.parent().unwrap().to_path_buf();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    let report = sb.reconciler().reconcile_all(&mut reg);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let report = report.unwrap();
    assert_eq!(
        obs(outcome(&report, &repo), &wt).presence,
        Presence::Unknown
    );
    assert_eq!(
        row_at(&reg, &repo, &wt).unwrap().presence,
        Presence::Unknown
    );
}

#[test]
fn a_directory_without_a_git_file_at_the_path_is_unknown() {
    // The mount point an unmount leaves behind, or another volume mounted there.
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/feat", "feat");
    let repo = sb.enroll(&mut reg, &main);
    std::fs::remove_dir_all(&wt).unwrap();
    std::fs::create_dir(&wt).unwrap();
    std::fs::write(wt.join("other.txt"), "x").unwrap();
    reconcile(&sb, &mut reg);
    assert_eq!(
        row_at(&reg, &repo, &wt).unwrap().presence,
        Presence::Unknown
    );
    assert!(wt.join("other.txt").exists());
}

// ---- real volumes ---------------------------------------------------------------

struct Image {
    /// Taken (and kept on disk) when the image cannot be confirmed detached: deleting
    /// the directory of an image that is still a device strands the device.
    _dir: Option<tempfile::TempDir>,
    image: PathBuf,
    mount: PathBuf,
    attached: bool,
}

impl Image {
    fn create(mount: &Path) -> Result<Image, String> {
        // Named for this process, so a run that dies with the image attached is swept by
        // the next one (see `physical::sweep_orphaned_volumes`).
        tadpole_conformance::physical::sweep_orphaned_volumes();
        let dir = tempfile::Builder::new()
            .prefix(&tadpole_conformance::physical::volume_dir_prefix(
                std::process::id(),
            ))
            .tempdir()
            .map_err(|e| e.to_string())?;
        let image = dir.path().join("vol.sparseimage");
        std::fs::create_dir_all(mount).map_err(|e| e.to_string())?;
        // Through the shared helper: one create at a time, and a busy answer is waited out
        // (#457: a raw `hdiutil create` here failed at the first "Resource busy").
        tadpole_conformance::physical::create_and_attach_image(&image, mount, 32, "tp-reconcile")
            .map_err(|e| e.to_string())?;
        Ok(Image {
            _dir: Some(dir),
            image,
            mount: mount.to_path_buf(),
            attached: true,
        })
    }

    fn attach(&mut self) -> Result<(), String> {
        tadpole_conformance::physical::attach_image(&self.image, &self.mount)
            .map_err(|e| e.to_string())?;
        self.attached = true;
        Ok(())
    }

    /// Detached through the shared helper: the mount is gone (a mount point that is no
    /// longer a mount is done, CI run 47873334162) and `hdiutil info` no longer lists the
    /// image (a detach that unmounts and fails to eject leaves a device behind).
    fn detach(&mut self) -> Result<(), String> {
        tadpole_conformance::physical::detach_and_confirm(&self.mount, &self.image)?;
        self.attached = false;
        Ok(())
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        if self.attached {
            if let Err(e) = self.detach() {
                // Never delete the image of a volume that may still be mounted or attached.
                if let Some(dir) = self._dir.take() {
                    eprintln!(
                        "could not detach {} ({e}); leaving {}",
                        self.mount.display(),
                        dir.path().display()
                    );
                    let _ = dir.keep();
                }
            }
        }
    }
}

fn image_or_skip(sb: &Sandbox, name: &str) -> Option<Image> {
    match Image::create(&sb.root.join(name)) {
        Ok(i) => Some(i),
        Err(e) => {
            assert!(
                std::env::var("TREEPOOL_REQUIRE_ISOLATED_VOLUME").as_deref() != Ok("1"),
                "isolated APFS image required: {e}"
            );
            eprintln!("SKIPPED {name}: cannot create an isolated image ({e}).");
            None
        }
    }
}

/// CI (PR #110, run 47873334162): `detach: "hdiutil: detach failed - No such file
/// or directory"`. `hdiutil detach <path>` answers that for a path that is no
/// longer a mounted volume, however often it is asked, so a detach that finds the
/// volume already gone (an earlier attempt unmounted it, or someone else did) is
/// done, not failed. Red when `detach` returns the error of a detach that can never succeed.
#[test]
fn detaching_a_volume_that_is_already_gone_is_done_not_an_error() {
    let sb = Sandbox::new();
    let Some(mut img) = image_or_skip(&sb, "mnt-gone") else {
        return;
    };
    // Gone behind its back, as the earlier attempt or another process would.
    tadpole_conformance::physical::detach_mount(&img.mount).expect("detach behind its back");
    // The result is the behaviour: the old loop retried a detach that can never succeed
    // and returned the last error. That it makes no retry at all is proved without a
    // wall clock, on a virtual one, in conformance's `physical` tests.
    img.detach()
        .expect("an already detached volume is detached");
    assert!(!img.attached);
    // Attaching again still works: nothing was left half done.
    img.attach().expect("attach");
}

#[test]
fn a_worktree_on_an_unmounted_volume_is_unknown_and_nothing_is_pruned_or_dropped() {
    let sb = Sandbox::new();
    let Some(mut img) = image_or_skip(&sb, "mnt") else {
        return;
    };
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let wt = sb.linked_at(&main, &img.mount.join("wt"), "usb");
    std::fs::write(wt.join("staged.txt"), "staged only").unwrap();
    sb.run(&wt, &["add", "staged.txt"]);
    let repo = sb.enroll(&mut reg, &main);
    let rc = sb.reconciler();
    rc.reconcile_all(&mut reg).unwrap();
    assert_eq!(
        row_at(&reg, &repo, &wt).unwrap().presence,
        Presence::Present
    );

    img.detach().expect("detach");
    for _ in 0..2 {
        let report = rc.reconcile_all(&mut reg).unwrap();
        let w = obs(outcome(&report, &repo), &wt);
        assert!(
            matches!(w.presence, Presence::VolumeOffline | Presence::Unknown),
            "{:?}",
            w.presence
        );
        assert_ne!(w.presence, Presence::Missing);
        assert!(w.listed_by_git);
    }
    let row = row_at(&reg, &repo, &wt).expect("the row stays");
    assert_ne!(row.presence, Presence::Present);
    assert_eq!(rows(&reg, &repo).len(), 2);
    assert!(main.join(".git/worktrees/wt").is_dir(), "registration kept");

    img.attach().expect("attach");
    rc.reconcile_all(&mut reg).unwrap();
    assert_eq!(
        row_at(&reg, &repo, &wt).unwrap().presence,
        Presence::Present
    );
    assert_eq!(
        sb.run(&wt, &["status", "--porcelain"]),
        "A  staged.txt",
        "the worktree came back intact"
    );
}

#[test]
fn a_registration_git_pruned_while_the_volume_was_away_keeps_its_record() {
    // E13: Git prunes a missing worktree at once. That is not a deletion by anyone we
    // know of, so the registry keeps the record, reports it, and drops it only once the
    // volume is back and Git still does not list the directory.
    let sb = Sandbox::new();
    let Some(mut img) = image_or_skip(&sb, "mnt3") else {
        return;
    };
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let wt = sb.linked_at(&main, &img.mount.join("wt"), "usb");
    let repo = sb.enroll(&mut reg, &main);
    let rc = sb.reconciler();
    rc.reconcile_all(&mut reg).unwrap();

    img.detach().expect("detach");
    sb.run(&main, &["worktree", "prune"]); // what `git gc` or the user may do
    assert!(!listed(&sb, &main).contains(&wt), "Git forgot it");
    let report = rc.reconcile_all(&mut reg).unwrap();
    let o = outcome(&report, &repo);
    assert!(o.removed.is_empty(), "{o:?}");
    let w = obs(o, &wt);
    assert!(!w.listed_by_git);
    assert_eq!(w.presence, Presence::VolumeOffline);
    assert!(row_at(&reg, &repo, &wt).is_some(), "the record is kept");
    assert!(branch_exists(&sb, &main, "usb"));

    img.attach().expect("attach");
    let report = rc.reconcile_all(&mut reg).unwrap();
    assert_eq!(
        outcome(&report, &repo).removed.len(),
        1,
        "now it is certain"
    );
    assert!(row_at(&reg, &repo, &wt).is_none());
    assert!(wt.join("README").exists(), "the directory is never touched");
}

#[test]
fn after_a_restart_an_unlisted_row_on_an_offline_volume_is_kept() {
    // Review finding on PR 56: the device memory is gone after a restart, so a leftover
    // mount point (an empty directory on the repository's own device) looks like a
    // deleted directory. A row Git no longer lists must not be dropped on that evidence.
    let sb = Sandbox::new();
    let Some(mut img) = image_or_skip(&sb, "mnt4") else {
        return;
    };
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let wt = sb.linked_at(&main, &img.mount.join("wt"), "usb");
    let repo = sb.enroll(&mut reg, &main);
    let id = row_at(&reg, &repo, &wt).unwrap().id;
    reg.set_coverage(&id, Coverage::Managed).unwrap();
    reg.set_last_activity(&id, Some(77)).unwrap();

    img.detach().expect("detach");
    sb.run(&main, &["worktree", "prune"]);
    let restarted = sb.reconciler(); // no device memory
    for pass in 0..2 {
        let report = restarted.reconcile_all(&mut reg).unwrap();
        let o = outcome(&report, &repo);
        let state = || volume_state(&sb, &reg, &repo, &main, &img.mount);
        assert!(o.removed.is_empty(), "pass {pass}: {o:?}\n{}", state());
        assert_ne!(
            obs(o, &wt).presence,
            Presence::Present,
            "pass {pass}: {o:?}\n{}",
            state()
        );
        assert_ne!(
            obs(o, &wt).presence,
            Presence::Missing,
            "pass {pass}: {o:?}\n{}",
            state()
        );
    }
    let row = reg.worktree(&id).unwrap().unwrap_or_else(|| {
        panic!(
            "the record was dropped\n{}",
            volume_state(&sb, &reg, &repo, &main, &img.mount)
        )
    });
    assert_eq!(row.coverage, Coverage::Managed);
    assert_eq!(row.last_activity, Some(77));
}

#[test]
fn after_a_restart_a_worktree_git_removed_from_a_populated_directory_is_dropped() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/gone", "gone");
    sb.linked(&main, "wts/stay", "stay");
    let repo = sb.enroll(&mut reg, &main);
    sb.run(&main, &["worktree", "remove", wt.to_str().unwrap()]);
    let restarted = sb.reconciler();
    let report = restarted.reconcile_all(&mut reg).unwrap();
    assert_eq!(outcome(&report, &repo).removed.len(), 1);
    assert!(row_at(&reg, &repo, &wt).is_none());
}

#[test]
fn after_a_restart_a_sole_child_git_removed_lingers_as_unknown_by_design() {
    // The price of the rule above: an empty parent directory cannot be told from the
    // mount point an unmounted volume leaves behind, and nothing persists the device
    // (open question in the PR). The row is kept, never dropped on that evidence.
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let wt = sb.linked(&main, "wts/only", "only");
    let repo = sb.enroll(&mut reg, &main);
    sb.run(&main, &["worktree", "remove", wt.to_str().unwrap()]);
    let restarted = sb.reconciler();
    let report = restarted.reconcile_all(&mut reg).unwrap();
    assert!(outcome(&report, &repo).removed.is_empty());
    assert_eq!(
        row_at(&reg, &repo, &wt).unwrap().presence,
        Presence::Unknown
    );
    // The same running daemon that saw it present does drop it.
    let wt2 = sb.linked(&main, "wts2/only", "only2");
    let running = sb.reconciler();
    running.reconcile_all(&mut reg).unwrap();
    sb.run(&main, &["worktree", "remove", wt2.to_str().unwrap()]);
    let report = running.reconcile_all(&mut reg).unwrap();
    assert_eq!(outcome(&report, &repo).removed.len(), 1);
    assert!(row_at(&reg, &repo, &wt2).is_none());
}

#[test]
fn after_a_restart_a_checkout_deleted_on_an_online_other_volume_is_dropped_not_offline() {
    // #289: the checkout lives on a mounted volume that is not the repository's own
    // (think the system temp directory next to a repository elsewhere). After a restart
    // nothing remembers its device, so the old rule read "other device" as "offline".
    // The mounted volume is online, so a deleted checkout there is gone.
    for sole_child in [false, true] {
        let sb = Sandbox::new();
        let Some(img) = image_or_skip(&sb, "mnt5") else {
            return;
        };
        let mut reg = sb.registry();
        let main = sb.repo("proj");
        let wt = sb.linked_at(&main, &img.mount.join("wt"), "tmpco");
        if !sole_child {
            std::fs::write(img.mount.join("other.txt"), "x").unwrap();
        }
        let repo = sb.enroll(&mut reg, &main);
        sb.run(&main, &["worktree", "remove", wt.to_str().unwrap()]);
        let restarted = sb.reconciler(); // no device memory
        let report = restarted.reconcile_all(&mut reg).unwrap();
        let o = outcome(&report, &repo);
        assert_eq!(
            o.removed.len(),
            1,
            "sole_child={sole_child}: the volume is online, the row is gone: {o:?}"
        );
        assert!(
            row_at(&reg, &repo, &wt).is_none(),
            "sole_child={sole_child}"
        );
    }
}

#[test]
fn a_remembered_device_that_no_longer_matches_stays_offline_even_if_the_mount_point_has_entries() {
    // Review of #289: with the device remembered, a populated directory on another
    // device (here the leftover mount point, now holding a file) must not read as the
    // volume being online; something else may be mounted there.
    let sb = Sandbox::new();
    let Some(mut img) = image_or_skip(&sb, "mnt6") else {
        return;
    };
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let wt = sb.linked_at(&main, &img.mount.join("wt"), "usb");
    let repo = sb.enroll(&mut reg, &main);
    let rc = sb.reconciler();
    rc.reconcile_all(&mut reg).unwrap(); // remembers the image's device for `wt`
    img.detach().expect("detach");
    std::fs::write(img.mount.join("other.txt"), "x").unwrap();
    sb.run(&main, &["worktree", "prune"]);
    let report = rc.reconcile_all(&mut reg).unwrap();
    let o = outcome(&report, &repo);
    assert!(o.removed.is_empty(), "{o:?}");
    assert_eq!(obs(o, &wt).presence, Presence::VolumeOffline);
    assert!(row_at(&reg, &repo, &wt).is_some(), "the record is kept");
    img.attach().ok();
}

#[test]
fn a_repository_on_an_unmounted_volume_is_volume_offline_and_comes_back() {
    let sb = Sandbox::new();
    let Some(mut img) = image_or_skip(&sb, "mnt2") else {
        return;
    };
    let mut reg = sb.registry();
    let main = sb.repo_in(&img.mount, "proj");
    let wt = sb.linked_at(&main, &img.mount.join("wt"), "feat");
    let repo = sb.enroll(&mut reg, &main);
    let rc = sb.reconciler();
    rc.reconcile_all(&mut reg).unwrap();

    img.detach().expect("detach");
    let report = rc.reconcile_all(&mut reg).unwrap();
    assert_eq!(
        outcome(&report, &repo).availability,
        Availability::VolumeOffline,
        "an unmounted volume is not a move"
    );
    assert_eq!(rows(&reg, &repo).len(), 2);
    assert!(rows(&reg, &repo)
        .iter()
        .all(|w| w.presence != Presence::Present));

    img.attach().expect("attach");
    rc.reconcile_all(&mut reg).unwrap();
    assert_eq!(
        reg.repos().unwrap()[0].availability,
        Availability::Available
    );
    assert_eq!(
        row_at(&reg, &repo, &wt).unwrap().presence,
        Presence::Present
    );
}

// ---- events are hints ---------------------------------------------------------------

#[test]
fn a_hint_picks_what_to_look_at_and_is_never_taken_as_fact() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let a = sb.repo("a");
    let b = sb.repo("b");
    let repo_a = sb.enroll(&mut reg, &a);
    let repo_b = sb.enroll(&mut reg, &b);
    let wa = sb.linked(&a, "wts/wa", "wa");
    let wb = sb.linked(&b, "wts/wb", "wb");
    let rc = sb.reconciler();

    // A hint about `a` looks at `a` only: `b`'s change waits for the periodic pass.
    let report = rc
        .reconcile_hinted(&mut reg, &[Hint::Path(wa.clone())])
        .unwrap();
    assert_eq!(report.repos.len(), 1);
    assert!(row_at(&reg, &repo_a, &wa).is_some());
    assert!(row_at(&reg, &repo_b, &wb).is_none());

    // A false hint ("it was deleted") changes nothing: the disk and Git are re-read.
    let before = reg.snapshot().unwrap();
    rc.reconcile_hinted(
        &mut reg,
        &[Hint::Path(wa.clone()), Hint::Repo(repo_a.id.clone())],
    )
    .unwrap();
    assert_eq!(reg.snapshot().unwrap(), before);

    // A hint for something unknown enrolls nothing and reconciles nothing.
    let stray = sb.repo("stray");
    let report = rc
        .reconcile_hinted(
            &mut reg,
            &[Hint::Path(stray), Hint::Repo(RepoId::new("repo_nope"))],
        )
        .unwrap();
    assert!(report.repos.is_empty());
    assert_eq!(reg.repos().unwrap().len(), 2);

    // The periodic pass catches what no event announced.
    reconcile(&sb, &mut reg);
    assert!(row_at(&reg, &repo_b, &wb).is_some());
}

#[test]
fn the_loop_catches_a_change_with_no_hint_and_acts_on_a_hint_early() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let repo = sb.enroll(&mut reg, &main);
    let reg = Arc::new(Mutex::new(reg));
    let (tx, rx) = mpsc::channel();
    let handle = Arc::new(sb.reconciler()).spawn(
        Arc::clone(&reg),
        Duration::from_millis(100),
        move |r: &PassReport| {
            let _ = tx.send(r.repos.len());
        },
    );

    let wt = sb.linked(&main, "wts/late", "late");
    let seen = |reg: &Arc<Mutex<Registry>>, wt: &Path| {
        let r = reg.lock().unwrap();
        row_at(&r, &repo, wt).is_some()
    };
    // Rendezvous on the loop's own reports, not on a timer. Every pass ends with its
    // report, so a pass that commits the row between this check and the wait still wakes
    // the wait; nothing here depends on how long a pass takes. The timeout only turns a
    // loop that never runs a periodic pass into a failure instead of a hang.
    while !seen(&reg, &wt) {
        rx.recv_timeout(Duration::from_secs(10))
            .expect("periodic pass never saw the worktree");
    }
    // The row is committed before the report goes out, so the callback for the pass that
    // wrote it may not have run yet: wait for it. (`try_recv` here was the race.)
    if rx.try_recv().is_err() {
        rx.recv_timeout(Duration::from_secs(10))
            .expect("the report callback ran");
    }

    // A hint is serviced without waiting for the interval: use a long-interval loop.
    handle.stop();
    let (tx2, rx2) = mpsc::channel();
    let slow = Arc::new(sb.reconciler()).spawn(
        Arc::clone(&reg),
        Duration::from_secs(3600),
        move |r: &PassReport| {
            let _ = tx2.send(r.repos.len());
        },
    );
    let wt2 = sb.linked(&main, "wts/hinted", "hinted");
    slow.hint(Hint::Path(wt2.clone()));
    let n = rx2
        .recv_timeout(Duration::from_secs(10))
        .expect("a hinted pass ran");
    assert_eq!(n, 1);
    assert!(seen(&reg, &wt2));
    slow.stop();
}

// ---- race with a concurrent registry writer -----------------------------------------------

#[test]
fn a_row_added_while_git_was_being_read_is_not_dropped() {
    let sb = Sandbox::new();
    let mut reg = sb.registry();
    let main = sb.repo("proj");
    let repo = sb.enroll(&mut reg, &main);
    let rc = sb.reconciler();

    let plan = rc.plan_repo(&reg, &repo.id).unwrap().expect("plan");
    // Another component adds a worktree (and its coverage) after the plan was made.
    let late = sb.linked(&main, "wts/late", "late");
    let found = rc.reconcile_repo(&mut reg, &repo.id).unwrap();
    assert!(found.is_some());
    let late_row = row_at(&reg, &repo, &late).unwrap();
    reg.set_coverage(&late_row.id, Coverage::Managed).unwrap();

    // Committing the stale plan must not delete the newer row.
    let out = rc.commit(&mut reg, plan).unwrap();
    assert!(out.raced, "stale plan is skipped");
    let kept = reg.worktree(&late_row.id).unwrap().expect("row kept");
    assert_eq!(kept.coverage, Coverage::Managed);
}

/// #573 RC02, RC03: the device rules of `presence` and `vouches_for_missing` that keep a
/// worktree on an unmounted volume from being dropped (invariant 7), pinned in the fast tier
/// with made-up device numbers. The real-volume tests above cover the same rules but run
/// only in the nightly `measure` tier.
#[test]
fn the_device_rules_for_a_missing_worktree_hold_with_injected_device_numbers() {
    let sb = Sandbox::new();
    let here = std::fs::metadata(&sb.root).unwrap().dev();
    let (ours, elsewhere) = (VolumeId(here), VolumeId(here.wrapping_add(1)));
    let rc = sb.reconciler();

    // An empty parent on another device than the repository's, nothing remembered: it may be
    // the mount point an unmounted volume left. Not Missing, and nothing vouches (RC02).
    let empty = sb.root.join("mount-point");
    std::fs::create_dir(&empty).unwrap();
    let gone = empty.join("wt");
    assert_eq!(rc.presence(&gone, elsewhere), Presence::VolumeOffline);
    assert!(!rc.vouches_for_missing(&gone, elsewhere));
    // The same folder on the repository's own device: the worktree was deleted.
    assert_eq!(rc.presence(&gone, ours), Presence::Missing);

    // A live parent (it holds entries) on another device, nothing remembered: an online
    // volume that is not the repository's own (#289), so Missing.
    let live = sb.root.join("live");
    std::fs::create_dir(&live).unwrap();
    std::fs::write(live.join("other.txt"), "x").unwrap();
    let gone_live = live.join("wt");
    assert_eq!(rc.presence(&gone_live, elsewhere), Presence::Missing);
    assert!(rc.vouches_for_missing(&gone_live, elsewhere));

    // RC03: a remembered device that no longer matches stays offline, live parent or not:
    // something else may be mounted there now.
    rc.seen_devices
        .lock()
        .unwrap()
        .insert(gone_live.clone(), here.wrapping_add(2));
    assert_eq!(rc.presence(&gone_live, elsewhere), Presence::VolumeOffline);
    // Remembered and still the device the path resolves to: deleted.
    rc.seen_devices
        .lock()
        .unwrap()
        .insert(gone_live.clone(), here);
    assert_eq!(rc.presence(&gone_live, elsewhere), Presence::Missing);

    // RC10: no ancestor to read at all says nothing about the worktree, so it is not
    // Missing (only a vouched-for path may be). A lone relative name has no readable
    // ancestor (`metadata("")` is ENOENT), so the device is unknown, not the repository's.
    assert_eq!(
        rc.presence(Path::new("no-such-worktree-573"), ours),
        Presence::Unknown
    );
    assert!(!rc.vouches_for_missing(Path::new("no-such-worktree-573"), ours));
}
