//! Adoption-report tests (item 2.7r, scenario S9 reduced). Repositories, worktrees and
//! databases live in temp directories; Git runs with an empty HOME and no global or
//! system config. Nothing here may change a worktree, so the central check is a
//! byte-level snapshot of the worktrees and the Git directory before and after.

use super::*;

use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use tadpole_core::git::Git;
use tadpole_core::types::{Capability, Support, VolumeId};

use crate::enroll::{EnrollOutcome, Enroller};
use crate::reconcile::Reconciler;
use crate::registry::{Management, RepoRecord};

// ---- helpers --------------------------------------------------------------

struct Sandbox {
    root: PathBuf,
    _dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("home")).unwrap();
        fs::create_dir_all(root.join("db")).unwrap();
        Sandbox { root, _dir: dir }
    }

    fn git(&self) -> Git {
        Git::new().scrubbed(self.root.join("home"))
    }

    fn registry(&self) -> Registry {
        Registry::open(&self.root.join("db/registry.db")).unwrap()
    }

    fn run(&self, cwd: &Path, args: &[&str]) -> String {
        crate::testsupport::git(self.root.join("home"), cwd, args)
    }

    fn repo(&self, rel: &str) -> PathBuf {
        let dir = self.root.join(rel);
        fs::create_dir_all(&dir).unwrap();
        self.run(&dir, &["init", "-q", "-b", "main"]);
        fs::write(dir.join(".gitignore"), "ignored/\n").unwrap();
        fs::write(dir.join("README"), "hello\n").unwrap();
        fs::write(dir.join("tracked.txt"), "one\n").unwrap();
        self.run(&dir, &["add", "-A"]);
        self.run(&dir, &["commit", "-q", "-m", "first"]);
        dir
    }

    /// A linked worktree made by plain Git, so it predates (or bypasses) the service.
    fn existing(&self, repo: &Path, rel: &str, branch: &str) -> PathBuf {
        let at = self.root.join(rel);
        self.run(
            repo,
            &["worktree", "add", "-q", "-b", branch, at.to_str().unwrap()],
        );
        at
    }

    fn enroller(&self) -> Enroller {
        Enroller::with_probe(
            self.git(),
            Box::new(|p| {
                Ok(Capability {
                    volume: VolumeId(fs::metadata(p).unwrap().dev()),
                    support: Support::Supported,
                })
            }),
        )
    }

    fn enroll(&self, reg: &mut Registry, path: &Path) -> RepoRecord {
        let repo = match self.enroller().enroll(reg, path).expect("enroll") {
            EnrollOutcome::Enrolled { repo, .. } | EnrollOutcome::AlreadyEnrolled { repo, .. } => {
                repo
            }
            other => panic!("unexpected {other:?}"),
        };
        // The server's enroll handler writes this marker; the shim reads it.
        crate::marker::write(&repo.common_dir, crate::marker::Marker::Enabled).unwrap();
        repo
    }

    /// Reconcile, then record coverage from what the pass saw: the daemon's own order.
    fn pass(&self, reg: &mut Registry) {
        let report = Reconciler::new(self.git()).reconcile_all(reg).unwrap();
        crate::coverage::apply_pass(reg, &report).unwrap();
    }
}

fn finding_at<'a>(all: &'a [Finding], path: &Path) -> &'a Finding {
    all.iter()
        .find(|f| f.path == path)
        .unwrap_or_else(|| panic!("no finding for {path:?} in {all:?}"))
}

/// Every file, directory and symlink under `root`: relative path, kind, mode, size,
/// modification time (ns), and content for files. A change to any of these differs.
fn snapshot(root: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        let mut entries: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap()).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            let md = fs::symlink_metadata(&p).unwrap();
            let rel = p.strip_prefix(base).unwrap().display().to_string();
            let kind = if md.file_type().is_symlink() {
                format!("link->{:?}", fs::read_link(&p).unwrap())
            } else if md.is_dir() {
                "dir".to_owned()
            } else {
                format!("file:{:?}", fs::read(&p).unwrap())
            };
            out.push(format!(
                "{rel} {kind} mode={:o} size={} mtime={}.{} ino={}",
                md.mode(),
                md.len(),
                md.mtime(),
                md.mtime_nsec(),
                md.ino()
            ));
            if md.is_dir() {
                walk(base, &p, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out
}

/// A worktree with every kind of content S9 names: staged, unstaged, ignored, untracked.
fn make_dirty(sb: &Sandbox, wt: &Path) {
    fs::write(wt.join("staged.txt"), "staged\n").unwrap();
    sb.run(wt, &["add", "staged.txt"]);
    fs::write(wt.join("tracked.txt"), "one\nunstaged edit\n").unwrap();
    fs::create_dir_all(wt.join("ignored")).unwrap();
    fs::write(wt.join("ignored/build.o"), "ignored bytes\n").unwrap();
    fs::write(wt.join("untracked.txt"), "untracked\n").unwrap();
}

// ---- tests ----------------------------------------------------------------

#[test]
fn an_existing_worktree_is_reported_missed_and_blocked_by_reshare_off() {
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    let wt = sb.existing(&repo, "wt-existing", "feature");
    let mut reg = sb.registry();
    sb.enroll(&mut reg, &repo);
    sb.pass(&mut reg);

    let all = detect(&reg).unwrap();
    // Only the linked worktree; the main checkout is never an adoption candidate.
    assert_eq!(all.len(), 1, "{all:?}");
    let f = finding_at(&all, &wt);
    assert_eq!(f.coverage, Coverage::Missed);
    assert_eq!(f.reasons.first(), Some(&Reason::ReshareOff));
    // Nothing else stands in the way, so it is a candidate for when re-share is on.
    assert_eq!(f.reasons, vec![Reason::ReshareOff]);
    assert!(f.candidate);
}

#[test]
fn a_worktree_that_cannot_be_shared_says_why() {
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    let locked = sb.existing(&repo, "wt-locked", "locked");
    let missing = sb.existing(&repo, "wt-missing", "missing");
    sb.run(&repo, &["worktree", "lock", locked.to_str().unwrap()]);
    let mut reg = sb.registry();
    sb.enroll(&mut reg, &repo);
    sb.pass(&mut reg);
    fs::remove_dir_all(&missing).unwrap();
    sb.pass(&mut reg);

    let all = detect(&reg).unwrap();
    let l = finding_at(&all, &locked);
    assert!(!l.candidate);
    assert_eq!(l.reasons, vec![Reason::ReshareOff, Reason::Locked]);
    let m = finding_at(&all, &missing);
    assert!(!m.candidate);
    assert_eq!(m.reasons, vec![Reason::ReshareOff, Reason::NotPresent]);
    // The directory is still gone and the lock is still there: nothing was repaired.
    assert!(!missing.exists());
    assert!(sb
        .run(&repo, &["worktree", "list", "--porcelain"])
        .contains("locked"));
}

#[test]
fn a_worktree_on_another_volume_is_not_a_candidate() {
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    let wt = sb.existing(&repo, "wt", "feature");
    let mut reg = sb.registry();
    let rec = sb.enroll(&mut reg, &repo);
    sb.pass(&mut reg);
    // Pretend the repository lives on a different device than the worktree.
    let mut moved = rec.clone();
    moved.volume = VolumeId(rec.volume.0 + 1);
    reg.upsert_repo(&moved).unwrap();

    let all = detect(&reg).unwrap();
    let f = finding_at(&all, &wt);
    assert!(!f.candidate);
    assert_eq!(f.reasons, vec![Reason::ReshareOff, Reason::OtherVolume]);
}

#[test]
fn a_paused_repository_is_reported_and_not_a_candidate() {
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    let wt = sb.existing(&repo, "wt", "feature");
    let mut reg = sb.registry();
    let rec = sb.enroll(&mut reg, &repo);
    sb.pass(&mut reg);
    sb.enroller().pause(&mut reg, &rec.id).unwrap();
    assert_eq!(
        reg.repo(&rec.id).unwrap().unwrap().management,
        Management::Paused
    );

    let all = detect(&reg).unwrap();
    let f = finding_at(&all, &wt);
    assert!(!f.candidate);
    assert_eq!(f.reasons, vec![Reason::ReshareOff, Reason::RepoPaused]);
}

#[test]
fn an_unmanaged_worktree_in_an_enabled_repository_is_not_a_candidate() {
    // Made while the repository was paused, then the repository resumed: coverage is
    // Unmanaged (sticky). The service was not meant to manage it, so nothing is claimed.
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    let mut reg = sb.registry();
    let rec = sb.enroll(&mut reg, &repo);
    sb.enroller().pause(&mut reg, &rec.id).unwrap();
    crate::marker::write(&rec.common_dir, crate::marker::Marker::Paused).unwrap();
    let wt = sb.existing(&repo, "wt", "feature");
    sb.pass(&mut reg);
    sb.enroller().resume(&mut reg, &rec.id).unwrap();
    crate::marker::write(&rec.common_dir, crate::marker::Marker::Enabled).unwrap();
    sb.pass(&mut reg);

    let all = detect(&reg).unwrap();
    let f = finding_at(&all, &wt);
    assert_eq!(f.coverage, Coverage::Unmanaged);
    assert!(!f.candidate);
    assert_eq!(f.reasons, vec![Reason::ReshareOff, Reason::Unmanaged]);
}

#[test]
fn a_worktree_path_that_is_a_symlink_or_not_a_directory_is_not_a_candidate() {
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    let linked = sb.existing(&repo, "wt-link", "one");
    let file = sb.existing(&repo, "wt-file", "two");
    let mut reg = sb.registry();
    sb.enroll(&mut reg, &repo);
    sb.pass(&mut reg);
    // Swap the directories behind the registry's back; no reconcile runs after this.
    let elsewhere = sb.root.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::remove_dir_all(&linked).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &linked).unwrap();
    fs::remove_dir_all(&file).unwrap();
    fs::write(&file, "not a directory").unwrap();

    let all = detect(&reg).unwrap();
    for p in [&linked, &file] {
        let f = finding_at(&all, p);
        assert!(!f.candidate, "{f:?}");
        assert!(f.reasons.contains(&Reason::StateUnreadable), "{f:?}");
    }
}

#[test]
fn a_worktree_not_yet_classified_says_so_and_is_not_a_candidate() {
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    let wt = sb.existing(&repo, "wt", "feature");
    let mut reg = sb.registry();
    sb.enroll(&mut reg, &repo);
    // Reconcile without applying coverage: the row exists, coverage is not decided.
    Reconciler::new(sb.git()).reconcile_all(&mut reg).unwrap();

    let all = detect(&reg).unwrap();
    let f = finding_at(&all, &wt);
    assert_eq!(f.coverage, Coverage::Unknown);
    assert!(!f.candidate);
    assert_eq!(f.reasons, vec![Reason::ReshareOff, Reason::NotClassified]);
}

#[test]
fn a_worktree_made_through_the_service_is_not_listed() {
    // A Managed row is not an "existing worktree to adopt"; only found-later ones are.
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    let mut reg = sb.registry();
    sb.enroll(&mut reg, &repo);
    sb.pass(&mut reg);
    assert!(detect(&reg).unwrap().is_empty());
}

#[test]
fn detecting_changes_nothing_on_disk_with_a_writer_holding_a_file_open() {
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    let wt = sb.existing(&repo, "wt", "feature");
    make_dirty(&sb, &wt);
    let mut reg = sb.registry();
    sb.enroll(&mut reg, &repo);
    sb.pass(&mut reg);

    // A writer holds a tracked file open and has unflushed-looking activity.
    let mut writer = File::options()
        .append(true)
        .open(wt.join("tracked.txt"))
        .unwrap();
    writer.write_all(b"held writer line\n").unwrap();

    // Git may refresh the index when it reads status, so read it before the snapshot and
    // after the comparison, never in between.
    let before_status = sb.run(&wt, &["status", "--porcelain=v2", "--ignored"]);
    let before_wt = snapshot(&wt);
    let before_repo = snapshot(&repo);

    let mut adopter = Adopter::new();
    adopter.refresh(&reg).unwrap();
    adopter.refresh(&reg).unwrap();
    let _ = adopter.to_value();

    assert_eq!(snapshot(&wt), before_wt, "worktree changed");
    assert_eq!(snapshot(&repo), before_repo, "repository changed");
    assert_eq!(
        sb.run(&wt, &["status", "--porcelain=v2", "--ignored"]),
        before_status
    );
    // The held writer is not an input to the report and not an obstacle to it.
    let f = finding_at(&adopter.findings(), &wt).clone();
    assert_eq!(f.coverage, Coverage::Missed);
    assert!(f.candidate);
    drop(writer);
}

#[test]
fn staged_unstaged_ignored_and_untracked_content_is_identical_after_detecting() {
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    let wt = sb.existing(&repo, "wt", "feature");
    make_dirty(&sb, &wt);
    let mut reg = sb.registry();
    sb.enroll(&mut reg, &repo);
    sb.pass(&mut reg);

    let read = |p: &str| fs::read(wt.join(p)).unwrap();
    let observe = || {
        (
            read("staged.txt"),
            read("tracked.txt"),
            read("ignored/build.o"),
            read("untracked.txt"),
            sb.run(&wt, &["diff", "--cached", "--stat"]),
            sb.run(&wt, &["diff", "--stat"]),
            sb.run(&wt, &["ls-files", "--others", "--exclude-standard"]),
            sb.run(
                &wt,
                &["ls-files", "--others", "--ignored", "--exclude-standard"],
            ),
        )
    };
    // Git commands can refresh the index, so observe first, snapshot second.
    let before = observe();
    let snap = snapshot(&wt);

    Adopter::new().refresh(&reg).unwrap();

    assert_eq!(snapshot(&wt), snap);
    let after = observe();
    assert_eq!(after, before);
}

#[test]
fn the_registry_is_not_written_by_detecting() {
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    sb.existing(&repo, "wt", "feature");
    let mut reg = sb.registry();
    let rec = sb.enroll(&mut reg, &repo);
    sb.pass(&mut reg);
    let before = reg.snapshot().unwrap();
    let pending = reg.pending_adoptions(&rec.id).unwrap();

    let mut adopter = Adopter::new();
    adopter.refresh(&reg).unwrap();

    assert_eq!(reg.snapshot().unwrap(), before);
    assert_eq!(reg.pending_adoptions(&rec.id).unwrap(), pending);
}

#[test]
fn refresh_is_quiet_when_nothing_changed_and_reports_what_changed() {
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    let first = sb.existing(&repo, "wt1", "one");
    let mut reg = sb.registry();
    sb.enroll(&mut reg, &repo);
    sb.pass(&mut reg);

    let mut adopter = Adopter::new();
    let d = adopter.refresh(&reg).unwrap();
    assert_eq!(d.added.len(), 1);
    assert!(d.changed.is_empty() && d.gone.is_empty());
    // Same state: a retry says nothing.
    assert_eq!(adopter.refresh(&reg).unwrap(), Delta::default());

    // A state change (the worktree is locked) is picked up on the next refresh.
    sb.run(&repo, &["worktree", "lock", first.to_str().unwrap()]);
    let d = adopter.refresh(&reg).unwrap();
    assert_eq!(d.changed.len(), 1, "{d:?}");
    assert_eq!(
        finding_at(&adopter.findings(), &first).reasons,
        vec![Reason::ReshareOff, Reason::Locked]
    );

    // A new existing worktree appears after a reconcile pass.
    let second = sb.existing(&repo, "wt2", "two");
    sb.pass(&mut reg);
    let d = adopter.refresh(&reg).unwrap();
    assert_eq!(d.added.len(), 1, "{d:?}");
    assert!(finding_at(&adopter.findings(), &second).candidate);

    // One goes away from Git's list and the registry: reported as gone.
    sb.run(&repo, &["worktree", "unlock", first.to_str().unwrap()]);
    sb.run(&repo, &["worktree", "remove", first.to_str().unwrap()]);
    sb.pass(&mut reg);
    let d = adopter.refresh(&reg).unwrap();
    assert_eq!(d.gone.len(), 1, "{d:?}");
}

#[test]
fn a_restart_repeats_the_same_answer() {
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    sb.existing(&repo, "wt1", "one");
    let locked = sb.existing(&repo, "wt2", "two");
    sb.run(&repo, &["worktree", "lock", locked.to_str().unwrap()]);
    let mut reg = sb.registry();
    sb.enroll(&mut reg, &repo);
    sb.pass(&mut reg);

    let mut a = Adopter::new();
    a.refresh(&reg).unwrap();
    let first = a.findings();
    let first_json = a.to_value();
    drop(a);
    drop(reg);

    // New process: reopen the database, start with no memory.
    let reg = sb.registry();
    let mut b = Adopter::new();
    b.refresh(&reg).unwrap();
    assert_eq!(b.findings(), first);
    assert_eq!(b.to_value(), first_json);
}

#[test]
fn the_value_names_each_reason_in_words() {
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    let wt = sb.existing(&repo, "wt", "feature");
    let mut reg = sb.registry();
    sb.enroll(&mut reg, &repo);
    sb.pass(&mut reg);
    let mut a = Adopter::new();
    a.refresh(&reg).unwrap();

    let v = a.to_value();
    assert_eq!(v["reshare"], "off");
    assert_eq!(v["worktrees"].as_array().unwrap().len(), 1);
    let w = &v["worktrees"][0];
    assert_eq!(w["path"], wt.to_string_lossy().as_ref());
    assert_eq!(w["coverage"], "missed");
    assert_eq!(w["candidate"], true);
    assert_eq!(w["reasons"], serde_json::json!(["ReshareOff"]));
    assert_eq!(v["summary"]["existing"], 1);
    assert_eq!(v["summary"]["candidates"], 1);
}

// ---- mutation-audit gaps (issue #854, A01-A07) ----------------------------

#[test]
fn a_worktree_of_an_unavailable_repository_is_not_a_candidate() {
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    let wt = sb.existing(&repo, "wt", "feature");
    let mut reg = sb.registry();
    let rec = sb.enroll(&mut reg, &repo);
    sb.pass(&mut reg);

    for availability in [Availability::Moved, Availability::VolumeOffline] {
        let mut changed = rec.clone();
        changed.availability = availability;
        reg.upsert_repo(&changed).unwrap();

        let all = detect(&reg).unwrap();
        let f = finding_at(&all, &wt);
        assert!(!f.candidate, "{availability:?}: {f:?}");
        assert_eq!(
            f.reasons,
            vec![Reason::ReshareOff, Reason::RepoUnavailable],
            "{availability:?}: {f:?}"
        );
    }
}

#[test]
fn a_pending_worktree_is_not_listed_as_existing_to_adopt() {
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    let wt = sb.existing(&repo, "wt", "feature");
    let mut reg = sb.registry();
    let rec = sb.enroll(&mut reg, &repo);
    sb.pass(&mut reg);
    let row = reg
        .worktrees(&rec.id)
        .unwrap()
        .into_iter()
        .find(|r| r.path == wt)
        .unwrap();
    assert_eq!(row.path, wt);
    // Pending means already being made through the service, so it is not an existing
    // worktree to adopt.
    reg.set_coverage(
        &row.id,
        Coverage::Pending {
            reason: PendingReason::Settling,
        },
    )
    .unwrap();

    let all = detect(&reg).unwrap();
    assert!(
        all.iter().all(|f| f.worktree != row.id),
        "pending row listed: {all:?}"
    );
}

#[test]
fn an_offline_or_unknown_presence_is_unreadable_not_missing() {
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    let wt = sb.existing(&repo, "wt", "feature");
    let mut reg = sb.registry();
    let rec = sb.enroll(&mut reg, &repo);
    sb.pass(&mut reg);
    let mut row = reg
        .worktrees(&rec.id)
        .unwrap()
        .into_iter()
        .find(|r| r.path == wt)
        .unwrap();
    assert_eq!(row.presence, Presence::Present);

    // The directory still exists, but Git last said the volume was offline or unknown.
    for presence in [Presence::VolumeOffline, Presence::Unknown] {
        row.presence = presence;
        reg.upsert_worktree(&row).unwrap();

        let all = detect(&reg).unwrap();
        let f = finding_at(&all, &wt);
        assert!(!f.candidate, "{presence:?}: {f:?}");
        assert_eq!(
            f.reasons,
            vec![Reason::ReshareOff, Reason::StateUnreadable],
            "{presence:?}: {f:?}"
        );
        assert!(
            !f.reasons.contains(&Reason::NotPresent),
            "{presence:?}: {f:?}"
        );
    }
}

#[test]
fn a_present_row_whose_directory_vanished_is_not_present() {
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    let wt = sb.existing(&repo, "wt", "feature");
    let mut reg = sb.registry();
    sb.enroll(&mut reg, &repo);
    sb.pass(&mut reg);
    // Delete the directory behind the registry's back; no reconcile runs after this, so
    // the row still says Present and only detect's stat can see it is gone.
    fs::remove_dir_all(&wt).unwrap();

    let all = detect(&reg).unwrap();
    let f = finding_at(&all, &wt);
    assert!(!f.candidate, "{f:?}");
    assert_eq!(f.reasons, vec![Reason::ReshareOff, Reason::NotPresent]);
}

#[test]
fn an_admin_id_that_is_not_a_single_component_is_unreadable() {
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    let wt = sb.existing(&repo, "wt", "feature");
    let mut reg = sb.registry();
    let rec = sb.enroll(&mut reg, &repo);
    sb.pass(&mut reg);
    let row = reg
        .worktrees(&rec.id)
        .unwrap()
        .into_iter()
        .find(|r| r.path == wt)
        .unwrap();

    // Lock files that a `locked()` accepting any admin id would find by walking out of
    // `worktrees/` (`../escape`) or down a nested path (`a/b`).
    fs::create_dir_all(rec.common_dir.join("escape")).unwrap();
    fs::write(rec.common_dir.join("escape/locked"), "").unwrap();
    fs::create_dir_all(rec.common_dir.join("worktrees/a/b")).unwrap();
    fs::write(rec.common_dir.join("worktrees/a/b/locked"), "").unwrap();

    for admin_id in ["../escape", "a/b"] {
        let mut forged = row.clone();
        forged.admin_id = admin_id.to_owned();
        reg.upsert_worktree(&forged).unwrap();

        let all = detect(&reg).unwrap();
        let f = finding_at(&all, &wt);
        assert!(!f.candidate, "{admin_id}: {f:?}");
        assert!(
            f.reasons.contains(&Reason::StateUnreadable),
            "{admin_id}: {f:?}"
        );
        assert!(!f.reasons.contains(&Reason::Locked), "{admin_id}: {f:?}");
    }
}

#[test]
fn the_summary_counts_only_candidates() {
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    let plain = sb.existing(&repo, "wt-plain", "plain");
    let locked = sb.existing(&repo, "wt-locked", "locked");
    sb.run(&repo, &["worktree", "lock", locked.to_str().unwrap()]);
    let mut reg = sb.registry();
    sb.enroll(&mut reg, &repo);
    sb.pass(&mut reg);

    let mut a = Adopter::new();
    a.refresh(&reg).unwrap();
    let all = a.findings();
    assert!(finding_at(&all, &plain).candidate);
    assert!(!finding_at(&all, &locked).candidate);
    let v = a.to_value();
    assert_eq!(v["summary"]["existing"], 2);
    assert_eq!(v["summary"]["candidates"], 1);
}

#[test]
fn an_admin_directory_that_cannot_be_stat_ed_is_unreadable() {
    let sb = Sandbox::new();
    let repo = sb.repo("repo");
    let wt = sb.existing(&repo, "wt", "feature");
    let mut reg = sb.registry();
    let rec = sb.enroll(&mut reg, &repo);
    sb.pass(&mut reg);
    let row = reg
        .worktrees(&rec.id)
        .unwrap()
        .into_iter()
        .find(|r| r.path == wt)
        .unwrap();
    // Replace the admin directory with a regular file: stat(<admin>/locked) fails with
    // ENOTDIR rather than NotFound, so the lock state is unknown, never "unlocked".
    let admin = rec.common_dir.join("worktrees").join(&row.admin_id);
    assert!(admin.is_dir());
    fs::remove_dir_all(&admin).unwrap();
    fs::write(&admin, "not a directory").unwrap();

    let all = detect(&reg).unwrap();
    let f = finding_at(&all, &wt);
    assert!(!f.candidate, "{f:?}");
    assert_eq!(f.reasons, vec![Reason::ReshareOff, Reason::StateUnreadable]);
}

#[test]
fn the_module_never_calls_reshare_or_writes_files() {
    // A guard on the source: the report module may not reach for the re-share engine or
    // for a write primitive. Cheap, and it fails loudly if someone adds one.
    let src = include_str!("../adopt.rs");
    let code: String = src
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let code = code.split("#[cfg(test)]").next().unwrap();
    for banned in [
        "reshare::",
        "tadpole_core::clone",
        "fs::write",
        "fs::remove",
        "fs::rename",
        "fs::create",
        "fs::copy",
        "File::create",
        "OpenOptions",
        "set_coverage",
        "set_permissions",
        "hard_link",
        "symlink(",
        "truncate",
        "marker::write",
        "journal",
        "write(",
        "write_all",
        "add_pending_adoption",
        "upsert",
        "Command::new",
    ] {
        assert!(!code.contains(banned), "adopt.rs must not use {banned}");
    }
}
