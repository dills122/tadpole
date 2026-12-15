//! Restart recovery (backlog item 2.8, scenario S8).
//!
//! When `tadpoled` starts it must find nothing half-done from the last run. The shim
//! creates worktrees through the clone backend, and a kill (crash, `SIGKILL`, a reboot) can
//! land at any step. The backend already knows how to settle one repository's interrupted
//! creations from its file journal and the disk
//! ([`CloneBackend::recover_repo`], item 1.11). This module is the daemon's half: it
//! decides **which repositories** to settle, calls the backend for each, and says what
//! happened. It never decides what is safe to delete: that rule belongs to the backend
//! (nothing is removed without proof; an edit, a staged change or an unknown record is
//! kept and reported).
//!
//! # What it does
//!
//! - [`Recovery::run`] visits every repository in the registry, in id order, and returns a
//!   [`Summary`]. One repository failing (a damaged journal, Git not answering) is recorded
//!   as [`Outcome::Failed`] and never stops the others.
//! - A **paused** repository is skipped ([`Skipped::Paused`]): pause means the service does
//!   not touch its worktrees. [`Recovery::run_repo`] settles one repository, for the
//!   caller that resumes it.
//! - A repository on another backend is skipped ([`Skipped::OtherBackend`]).
//! - The registry is only read. Recovery changes the disk (through the backend); the
//!   reconcile pass that follows turns the new disk state into rows, keyed by the admin
//!   id, so a worktree recovery finished is one row, never two, and one it rolled back
//!   never gets a row.
//!
//! # Why a restart can repeat it
//!
//! Each call is idempotent because the backend acts from the disk and the journal, not from
//! memory: a second run on a settled repository handles nothing and returns the same
//! report. A process killed *during* recovery leaves the repository in some intermediate
//! state the next recovery reads the same way. The tests kill creation at every Git call and
//! restart twice.
//!
//! # Not covered here
//!
//! - Calling it at startup is one line in `main.rs` (before the live loops start):
//!   [`at_startup`]. `main.rs` makes that call, so the daemon settles unfinished
//!   operations before it serves.
//! - Mirroring operation ids into the registry journal (`Registry::append_journal`) is not
//!   done: the file journal stays the authority for shim operations.
//! - Adoption has nothing to replay: while re-share is off it only reports (item 2.7r).
//! - The re-share lane is retired (archive tag `archive/reshare-lane-2026-12-09`). Nothing here
//!   is told about re-share records; the backend only reports an old one it finds, and never
//!   deletes the kept copy.

// Only `at_startup` is called from `main.rs`; the rest is for tests.
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::Arc;

use tadpole_core::clone::backend::{CloneBackend, RepoResolver};
use tadpole_core::clone::recovery::{Action, Recovered};
use tadpole_core::git::Git;
use tadpole_core::types::{BackendError, OpId, RepoId};

use crate::registry::{Management, Registry, RegistryError, RepoRecord};

/// Why a repository was not visited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skipped {
    /// The repository is paused: the service does not touch its worktrees.
    Paused,
    /// Not a clone-backend repository.
    OtherBackend,
}

/// What happened to one repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The backend looked at it. `handled` of the result is what this run did.
    Settled(Recovered),
    Skipped(Skipped),
    /// The backend could not settle the repository (for example a damaged journal).
    /// Nothing was guessed; the next run tries again. The text names no file contents.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoReport {
    pub repo: RepoId,
    pub outcome: Outcome,
}

/// Every repository's report from one run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub repos: Vec<RepoReport>,
}

impl Summary {
    /// Operations this run acted on (finished, rolled back, left pending or reported).
    pub fn acted(&self) -> usize {
        self.repos
            .iter()
            .map(|r| match &r.outcome {
                Outcome::Settled(s) => s.handled.len(),
                _ => 0,
            })
            .sum()
    }

    /// Operations of this run that completed or were rolled back.
    pub fn settled(&self) -> usize {
        self.repos
            .iter()
            .map(|r| match &r.outcome {
                Outcome::Settled(s) => s
                    .handled
                    .iter()
                    .filter(|h| matches!(h.action, Action::Finished | Action::RolledBack))
                    .count(),
                _ => 0,
            })
            .sum()
    }

    /// Operations a person has to look at, as the journal now stands.
    pub fn needs_attention(&self) -> Vec<(RepoId, OpId)> {
        let mut v = Vec::new();
        for r in &self.repos {
            if let Outcome::Settled(s) = &r.outcome {
                for op in &s.report.needs_attention {
                    v.push((r.repo.clone(), op.clone()));
                }
            }
        }
        v
    }

    /// Repositories the backend could not settle.
    pub fn failed(&self) -> usize {
        self.repos
            .iter()
            .filter(|r| matches!(r.outcome, Outcome::Failed(_)))
            .count()
    }

    /// Nothing was done, nothing waits for a person and nothing failed.
    pub fn is_quiet(&self) -> bool {
        self.acted() == 0 && self.needs_attention().is_empty() && self.failed() == 0
    }

    /// One line of counts for the daemon's log, or `None` when quiet. No paths, no names:
    /// ids and counts only.
    pub fn log_line(&self) -> Option<String> {
        if self.is_quiet() {
            return None;
        }
        Some(format!(
            "tadpoled: restart recovery: {} operation(s) settled, {} need attention, {} \
repositor{} could not be checked",
            self.settled(),
            self.needs_attention().len(),
            self.failed(),
            if self.failed() == 1 { "y" } else { "ies" },
        ))
    }
}

/// Answers for one repository: the registry already knows where its Git directory is.
struct OneRepo {
    id: RepoId,
    common_dir: PathBuf,
}

impl RepoResolver for OneRepo {
    fn common_dir(&self, repo: &RepoId) -> Result<PathBuf, BackendError> {
        if *repo == self.id {
            Ok(self.common_dir.clone())
        } else {
            Err(BackendError::InvalidRequest(
                "repository not registered".into(),
            ))
        }
    }
}

/// Settles interrupted operations of the registered repositories.
#[derive(Debug, Clone)]
pub struct Recovery {
    git: Git,
}

impl Recovery {
    pub fn new(git: Git) -> Self {
        Self { git }
    }

    /// Visits every registered repository. Only a registry failure is an `Err`.
    pub fn run(&self, reg: &Registry) -> Result<Summary, RegistryError> {
        let repos = reg.repos()?.iter().map(|r| self.one(r)).collect::<Vec<_>>();
        Ok(Summary { repos })
    }

    /// Settles one repository, for the caller that resumes it. `None` when the registry
    /// does not know it.
    pub fn run_repo(
        &self,
        reg: &Registry,
        id: &RepoId,
    ) -> Result<Option<RepoReport>, RegistryError> {
        Ok(reg.repo(id)?.map(|r| self.one(&r)))
    }

    fn one(&self, repo: &RepoRecord) -> RepoReport {
        let outcome = if repo.management == Management::Paused {
            Outcome::Skipped(Skipped::Paused)
        } else if repo.backend.as_str() != "clone" {
            Outcome::Skipped(Skipped::OtherBackend)
        } else {
            let backend = CloneBackend::new(Arc::new(OneRepo {
                id: repo.id.clone(),
                common_dir: repo.common_dir.clone(),
            }))
            .with_git(self.git.clone());
            match backend.recover_repo(&repo.id) {
                Ok(done) => Outcome::Settled(done),
                Err(e) => Outcome::Failed(e.to_string()),
            }
        };
        RepoReport {
            repo: repo.id.clone(),
            outcome,
        }
    }
}

/// The startup call: settle every repository, log one line of counts if anything happened,
/// and return the summary. A registry that cannot be read is logged and treated as nothing
/// to recover: the daemon must still start.
pub fn at_startup(reg: &Registry, git: &Git) -> Summary {
    match Recovery::new(git.clone()).run(reg) {
        Ok(summary) => {
            if let Some(line) = summary.log_line() {
                eprintln!("{line}");
            }
            summary
        }
        Err(e) => {
            eprintln!("tadpoled: restart recovery: {e}");
            Summary::default()
        }
    }
}

// ---------------------------------------------------------------------------
// Tests (S8, service failure): written before the implementation was trusted
// ---------------------------------------------------------------------------
//
// How a kill is made: the creating process (or the recovering one) is given a Git "program"
// that is a tiny shell script. It counts its own calls in a file and, on call number N,
// sends SIGKILL to its parent and never runs Git. So the process dies at a Git-call
// boundary of the operation, for every N from 1 until the operation completes without
// being killed. Temp directories only; Git runs with an empty HOME and no global config.

#[cfg(test)]
mod tests {
    use super::*;

    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::os::unix::process::ExitStatusExt;
    use std::path::Path;
    use std::process::{Command, Stdio};

    use tadpole_core::clone::backend::{CreateOptions, PathRepoResolver};
    use tadpole_core::clone::publish::Publication;
    use tadpole_core::types::{
        BackendId, Capability, CommitId, CreateRequest, RecoveryReport, Support, Target, VolumeId,
    };

    use crate::enroll::{EnrollOutcome, Enroller};

    const CHILD_ENV: &str = "TREEPOOL_2_8_CHILD";
    /// Hard cap on kill points tried per operation (creation makes fewer Git calls).
    const MAX_POINTS: u32 = 80;

    struct Sandbox {
        root: PathBuf,
        _dir: tempfile::TempDir,
    }

    impl Sandbox {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            for d in ["home", "db", "bin", "wts"] {
                fs::create_dir_all(root.join(d)).unwrap();
            }
            Sandbox { root, _dir: dir }
        }

        fn home(&self) -> PathBuf {
            self.root.join("home")
        }

        fn git(&self) -> Git {
            Git::new().scrubbed(self.home())
        }

        fn db(&self) -> PathBuf {
            self.root.join("db/registry.db")
        }

        fn registry(&self) -> Registry {
            Registry::open(&self.db()).unwrap()
        }

        fn run(&self, cwd: &Path, args: &[&str]) -> String {
            crate::testsupport::git(self.home(), cwd, args)
        }

        /// A repository with a few tracked files, one of them executable, in a directory.
        fn repo(&self, rel: &str) -> PathBuf {
            let dir = self.root.join(rel);
            fs::create_dir_all(dir.join("src")).unwrap();
            self.run(&dir, &["init", "-q", "-b", "main"]);
            fs::write(dir.join(".gitignore"), "ignored/\n").unwrap();
            fs::write(dir.join("README"), "hello\n").unwrap();
            for i in 0..6 {
                fs::write(dir.join(format!("src/f{i}.txt")), format!("file {i}\n")).unwrap();
            }
            fs::write(dir.join("run.sh"), "#!/bin/sh\n").unwrap();
            fs::set_permissions(dir.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
            self.run(&dir, &["add", "-A"]);
            self.run(&dir, &["commit", "-q", "-m", "first"]);
            dir
        }

        fn head(&self, repo: &Path) -> String {
            self.run(repo, &["rev-parse", "HEAD"])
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
            match self.enroller().enroll(reg, path).expect("enroll") {
                EnrollOutcome::Enrolled { repo, .. }
                | EnrollOutcome::AlreadyEnrolled { repo, .. } => repo,
                other => panic!("unexpected {other:?}"),
            }
        }

        /// The Git a killable process uses: a script that dies with its parent on call `at`.
        fn killer_git(&self, tag: &str, at: u32) -> Git {
            let script = self.root.join("bin/git-killer");
            if !script.exists() {
                fs::write(
                    &script,
                    "#!/bin/sh\n\
                     n=$(( $(cat \"$TP_COUNT\" 2>/dev/null || echo 0) + 1 ))\n\
                     echo $n > \"$TP_COUNT\"\n\
                     if [ \"$n\" = \"$TP_KILL_AT\" ]; then kill -9 $PPID; i=0; \
                     while kill -0 $PPID 2>/dev/null && [ $i -lt 20000 ]; do i=$((i+1)); done; \
                     exit 137; fi\n\
                     exec /usr/bin/git \"$@\"\n",
                )
                .unwrap();
                fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            }
            let count = self.root.join(format!("count-{tag}"));
            let _ = fs::remove_file(&count);
            self.git()
                .program(script)
                .env("TP_COUNT", count)
                .env("TP_KILL_AT", at.to_string())
        }

        fn wt(&self, name: &str) -> PathBuf {
            self.root.join("wts").join(name)
        }
    }

    fn mode_word(m: Publication) -> &'static str {
        match m {
            Publication::InPlace => "in-place",
            Publication::Hidden => "hidden",
        }
    }

    /// Runs inside a child process and dies by SIGKILL at the Git call the parent names.
    /// Does nothing unless the parent sets `CHILD_ENV`.
    #[test]
    fn s8_child() {
        let Ok(spec) = std::env::var(CHILD_ENV) else {
            return;
        };
        let p: Vec<&str> = spec.split(';').collect();
        let sb = Sandbox {
            root: PathBuf::from(p[1]),
            _dir: tempfile::tempdir().unwrap(),
        };
        let at: u32 = p[2].parse().unwrap();
        match p[0] {
            "create" => {
                let git = sb.killer_git("create", at);
                let main = sb.root.join(p[4]);
                let mode = if p[3] == "hidden" {
                    Publication::Hidden
                } else {
                    Publication::InPlace
                };
                let backend = CloneBackend::new(Arc::new(PathRepoResolver::with_git(git.clone())))
                    .with_git(git)
                    .with_publication(mode);
                let req = CreateRequest {
                    repo: RepoId::new(main.to_string_lossy()),
                    worktree_path: sb.wt(p[5]),
                    target: Target::Detached(CommitId::new(sb.head(&main))),
                };
                let _ = backend.create(&req, &CreateOptions::default());
            }
            other => panic!("unknown child {other}"),
        }
    }

    /// Starts the child; `true` when it was killed, `false` when it ran to the end.
    fn child(kind: &str, sb: &Sandbox, at: u32, mode: Publication, repo: &str, wt: &str) -> bool {
        let st = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "recovery::tests::s8_child",
                "--test-threads=1",
                "--nocapture",
            ])
            .env(
                CHILD_ENV,
                format!(
                    "{kind};{};{at};{};{repo};{wt}",
                    sb.root.display(),
                    mode_word(mode)
                ),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("spawn child");
        match st.signal() {
            Some(libc::SIGKILL) => true,
            None if st.success() => false,
            _ => panic!("{kind} child at call {at}: unexpected exit {st:?}"),
        }
    }

    /// Tree, modes and contents of a worktree, without `.git`.
    fn snapshot(root: &Path) -> Vec<String> {
        fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
            let mut es: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap()).collect();
            es.sort_by_key(|e| e.file_name());
            for e in es {
                let p = e.path();
                let rel = p.strip_prefix(base).unwrap().display().to_string();
                if rel == ".git" {
                    continue;
                }
                let m = fs::symlink_metadata(&p).unwrap();
                if m.is_dir() {
                    out.push(format!("d {rel} {:o}", m.mode() & 0o7777));
                    walk(base, &p, out);
                } else {
                    out.push(format!(
                        "f {rel} {:o} {:?}",
                        m.mode() & 0o7777,
                        fs::read(&p).unwrap()
                    ));
                }
            }
        }
        let mut v = Vec::new();
        walk(root, root, &mut v);
        v
    }

    fn listed(sb: &Sandbox, main: &Path) -> Vec<PathBuf> {
        sb.git()
            .worktree_list(main)
            .unwrap()
            .into_iter()
            .map(|w| w.path.canonicalize().unwrap_or(w.path))
            .collect()
    }

    fn leftovers(sb: &Sandbox, main: &Path) -> Vec<String> {
        let mut v = Vec::new();
        for e in fs::read_dir(sb.root.join("wts")).unwrap().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with(".tadpole-") {
                v.push(format!("wts/{n}"));
            }
        }
        let ops = main.join(".git/tadpole/ops");
        for e in fs::read_dir(ops).into_iter().flatten().flatten() {
            v.push(format!("ops/{}", e.file_name().to_string_lossy()));
        }
        v
    }

    /// The whole of S8's "no half state": either the worktree is exactly what plain Git
    /// would have made and is registered once, or nothing of it is left at all.
    fn assert_whole_or_gone(sb: &Sandbox, main: &Path, name: &str, what: &str) {
        whole_or_gone(sb, main, name, what, true);
    }

    /// `deep` also compares the tree, index and status with a plain-Git worktree.
    fn whole_or_gone(sb: &Sandbox, main: &Path, name: &str, what: &str, deep: bool) {
        let wt = sb.wt(name);
        let found = listed(sb, main);
        let registered = found.iter().filter(|p| **p == wt).count();
        assert!(registered <= 1, "{what}: registered {registered} times");
        assert_eq!(
            leftovers(sb, main),
            Vec::<String>::new(),
            "{what}: scaffolding or record left behind"
        );
        if registered == 1 {
            assert!(wt.is_dir(), "{what}: registered but missing on disk");
            assert!(
                fs::read_dir(main.join(".git/worktrees"))
                    .unwrap()
                    .flatten()
                    .any(|e| e.path().join("tadpole-managed").exists()),
                "{what}: finished worktree has no managed marker"
            );
            if !deep {
                return;
            }
            let plain = sb.root.join(format!("plain-{name}"));
            sb.run(
                main,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "--detach",
                    plain.to_str().unwrap(),
                    &sb.head(main),
                ],
            );
            assert_eq!(
                snapshot(&wt),
                snapshot(&plain),
                "{what}: tree differs from plain Git"
            );
            assert_eq!(
                sb.run(&wt, &["ls-files", "-s"]),
                sb.run(&plain, &["ls-files", "-s"]),
                "{what}: index differs from plain Git"
            );
            assert_eq!(
                sb.run(&wt, &["status", "--porcelain=v1"]),
                "",
                "{what}: status is not clean"
            );
            sb.run(
                main,
                &["worktree", "remove", "--force", plain.to_str().unwrap()],
            );
        } else {
            assert!(
                !wt.exists(),
                "{what}: unregistered directory left at the path"
            );
            assert!(
                found.iter().all(|p| *p != wt),
                "{what}: a registration is left: {found:?}"
            );
        }
    }

    /// A repository, enrolled, with one creation killed at Git call `at`. Returns `None` if
    /// creation finished before that call.
    fn killed_creation(at: u32, mode: Publication) -> Option<(Sandbox, PathBuf)> {
        let sb = Sandbox::new();
        let main = sb.repo("main");
        let mut reg = sb.registry();
        sb.enroll(&mut reg, &main);
        drop(reg);
        child("create", &sb, at, mode, "main", "a").then_some((sb, main))
    }

    /// Recovery, then twice more: the second and third runs must do nothing and report
    /// exactly what the first did, and the result must be whole or gone each time.
    fn recover_and_restart_twice(sb: &Sandbox, main: &Path, what: &str) {
        let reg = sb.registry();
        let recovery = Recovery::new(sb.git());
        let first = recovery.run(&reg).unwrap();
        assert_eq!(first.failed(), 0, "{what}: {first:?}");
        assert!(first.needs_attention().is_empty(), "{what}: {first:?}");
        assert_whole_or_gone(sb, main, "a", what);
        // The same reports with nothing handled.
        let mut quiet = first.clone();
        for r in &mut quiet.repos {
            if let Outcome::Settled(x) = &mut r.outcome {
                x.handled.clear();
            }
        }
        for n in [2, 3] {
            let again = recovery.run(&reg).unwrap();
            assert_eq!(again.acted(), 0, "{what}: run {n} still acted: {again:?}");
            assert_eq!(again, quiet, "{what}: run {n} differs from the first");
            whole_or_gone(sb, main, "a", what, false);
        }
    }

    // ---- S8: the creation, killed at every Git call -----------------------------------

    fn creation_killed_everywhere(mode: Publication) {
        let (mut killed, mut acted) = (0, 0);
        for at in 1..=MAX_POINTS {
            let Some((sb, main)) = killed_creation(at, mode) else {
                break;
            };
            killed += 1;
            let what = format!("{} creation killed at git call {at}", mode_word(mode));
            let before = Recovery::new(sb.git()).run(&sb.registry()).unwrap();
            acted += before.acted();
            // `recover_and_restart_twice` starts from the settled state: run 1 above did
            // the work, so its first run here is already a repeat and must do nothing.
            let reg = sb.registry();
            let again = Recovery::new(sb.git()).run(&reg).unwrap();
            assert_eq!(again.acted(), 0, "{what}: a settled repository acted again");
            assert!(before.needs_attention().is_empty(), "{what}: {before:?}");
            assert_eq!(before.failed(), 0, "{what}: {before:?}");
            assert_whole_or_gone(&sb, &main, "a", &what);
            let third = Recovery::new(sb.git()).run(&reg).unwrap();
            assert_eq!(
                third, again,
                "{what}: the third run differs from the second"
            );
        }
        assert!(
            killed >= 8,
            "only {killed} kill points: creation made too few Git calls to cover the steps"
        );
        assert!(acted > 0, "no kill left anything for recovery to settle");
    }

    #[test]
    fn s8_a_creation_killed_at_every_git_call_in_place_is_settled() {
        creation_killed_everywhere(Publication::InPlace);
    }

    #[test]
    fn s8_a_creation_killed_at_every_git_call_hidden_is_settled() {
        creation_killed_everywhere(Publication::Hidden);
    }

    // ---- which repositories are visited ------------------------------------------------

    #[test]
    fn a_paused_repository_is_left_untouched_until_it_is_resumed() {
        let (sb, main) = killed_creation(9, Publication::InPlace).expect("kill point 9");
        let mut reg = sb.registry();
        let repo = sb.enroll(&mut reg, &main);
        reg.set_management(&repo.id, Management::Paused).unwrap();
        let state = |sb: &Sandbox| {
            let mut v = snapshot(&sb.root.join("wts"));
            v.extend(snapshot(&main.join(".git/tadpole")));
            v
        };
        let before = state(&sb);
        assert!(
            !before.is_empty() && !leftovers(&sb, &main).is_empty(),
            "the kill left nothing to protect"
        );
        let recovery = Recovery::new(sb.git());
        let summary = recovery.run(&reg).unwrap();
        assert_eq!(summary.repos.len(), 1);
        assert_eq!(summary.repos[0].outcome, Outcome::Skipped(Skipped::Paused));
        assert_eq!(summary.acted(), 0, "{summary:?}");
        assert!(summary.is_quiet(), "{summary:?}");
        assert_eq!(summary.log_line(), None);
        assert_eq!(state(&sb), before, "a paused repository was touched");

        reg.set_management(&repo.id, Management::Enabled).unwrap();
        let report = recovery.run_repo(&reg, &repo.id).unwrap().expect("known");
        assert!(matches!(report.outcome, Outcome::Settled(_)), "{report:?}");
        assert_whole_or_gone(&sb, &main, "a", "after resume");
    }

    #[test]
    fn a_repository_on_another_backend_is_skipped() {
        let (sb, main) = killed_creation(9, Publication::InPlace).expect("kill point 9");
        let mut reg = sb.registry();
        let mut repo = sb.enroll(&mut reg, &main);
        repo.backend = BackendId::new("git");
        reg.upsert_repo(&repo).unwrap();
        let state = |sb: &Sandbox| {
            let mut v = snapshot(&sb.root.join("wts"));
            v.extend(snapshot(&main.join(".git/tadpole")));
            v
        };
        let before = state(&sb);
        assert!(
            !before.is_empty() && !leftovers(&sb, &main).is_empty(),
            "the kill left nothing to protect"
        );
        let summary = Recovery::new(sb.git()).run(&reg).unwrap();
        assert_eq!(summary.repos.len(), 1);
        assert_eq!(
            summary.repos[0].outcome,
            Outcome::Skipped(Skipped::OtherBackend)
        );
        assert_eq!(state(&sb), before, "a non-clone repository was touched");
    }

    #[test]
    fn a_failed_repository_is_not_quiet_and_is_logged() {
        let sb = Sandbox::new();
        let a = sb.repo("a");
        let mut reg = sb.registry();
        sb.enroll(&mut reg, &a);
        drop(reg);
        assert!(child("create", &sb, 9, Publication::InPlace, "a", "wa"));
        // Damage the middle of the only repository's journal: the backend refuses to guess.
        let journal = a.join(".git/tadpole/journal.log");
        let text = fs::read_to_string(&journal).unwrap();
        let mut lines: Vec<&str> = text.lines().collect();
        lines.insert(0, "this line is not a journal entry");
        fs::write(&journal, lines.join("\n") + "\n").unwrap();

        let summary = Recovery::new(sb.git()).run(&sb.registry()).unwrap();
        assert_eq!(summary.failed(), 1, "{summary:?}");
        assert_eq!(summary.acted(), 0, "{summary:?}");
        assert!(summary.needs_attention().is_empty(), "{summary:?}");
        assert!(!summary.is_quiet(), "{summary:?}");
        let line = summary
            .log_line()
            .expect("a failed recovery must be logged");
        assert!(line.contains("1 repository could not be checked"), "{line}");
    }

    #[test]
    fn needs_attention_lists_operations_that_need_a_person() {
        let repo = RepoId::new("repo_attention");
        let op = OpId::new("op_attention");
        let summary = Summary {
            repos: vec![RepoReport {
                repo: repo.clone(),
                outcome: Outcome::Settled(Recovered {
                    report: RecoveryReport {
                        needs_attention: vec![op.clone()],
                        ..Default::default()
                    },
                    handled: Vec::new(),
                }),
            }],
        };
        assert_eq!(summary.needs_attention(), vec![(repo, op)]);
        assert_eq!(summary.acted(), 0, "{summary:?}");
        assert!(!summary.is_quiet(), "{summary:?}");
        let line = summary
            .log_line()
            .expect("an operation needing attention must be logged");
        assert!(line.contains("1 need attention"), "{line}");
    }

    #[test]
    fn run_repo_on_an_unknown_id_is_none() {
        let sb = Sandbox::new();
        let reg = sb.registry();
        let got = Recovery::new(sb.git())
            .run_repo(&reg, &RepoId::new("repo_missing"))
            .unwrap();
        assert!(got.is_none());
    }

    #[test]
    fn a_repository_that_cannot_be_checked_does_not_stop_the_others() {
        let sb = Sandbox::new();
        let (a, b) = (sb.repo("a"), sb.repo("b"));
        let mut reg = sb.registry();
        let (ra, rb) = (sb.enroll(&mut reg, &a), sb.enroll(&mut reg, &b));
        drop(reg);
        assert!(child("create", &sb, 9, Publication::InPlace, "a", "wa"));
        assert!(child("create", &sb, 9, Publication::InPlace, "b", "wb"));
        // Damage the middle of repository a's journal: the backend refuses to guess.
        let journal = a.join(".git/tadpole/journal.log");
        let text = fs::read_to_string(&journal).unwrap();
        let mut lines: Vec<&str> = text.lines().collect();
        assert!(!lines.is_empty(), "{lines:?}");
        // A bad line followed by a good one is damage in the middle, not a torn tail.
        lines.insert(0, "this line is not a journal entry");
        let damaged = lines.join("\n") + "\n";
        fs::write(&journal, &damaged).unwrap();

        let reg = sb.registry();
        let summary = Recovery::new(sb.git()).run(&reg).unwrap();
        let outcome = |id: &RepoId| {
            &summary
                .repos
                .iter()
                .find(|r| r.repo == *id)
                .expect("reported")
                .outcome
        };
        assert!(matches!(outcome(&ra.id), Outcome::Failed(_)), "{summary:?}");
        assert!(
            matches!(outcome(&rb.id), Outcome::Settled(_)),
            "{summary:?}"
        );
        assert_eq!(summary.failed(), 1);
        assert_eq!(
            fs::read_to_string(&journal).unwrap(),
            damaged,
            "a damaged journal was rewritten"
        );
        assert_whole_or_gone(&sb, &b, "wb", "the healthy repository");
    }

    #[test]
    fn the_log_line_has_counts_only_and_is_absent_when_quiet() {
        let sb = Sandbox::new();
        let main = sb.repo("main");
        let mut reg = sb.registry();
        sb.enroll(&mut reg, &main);
        let quiet = Recovery::new(sb.git()).run(&reg).unwrap();
        assert!(quiet.is_quiet());
        assert_eq!(quiet.log_line(), None);
        drop(reg);

        let (sb, main) = killed_creation(9, Publication::InPlace).expect("kill point 9");
        let summary = Recovery::new(sb.git()).run(&sb.registry()).unwrap();
        let line = summary.log_line().expect("something was settled");
        assert!(line.contains("restart recovery"), "{line}");
        let root = sb.root.to_string_lossy().into_owned();
        assert!(!line.contains(&root), "a path in the log line: {line}");
        assert!(!line.contains(main.to_str().unwrap()), "{line}");
    }

    #[test]
    fn at_startup_survives_a_registry_with_nothing_in_it() {
        let sb = Sandbox::new();
        let reg = sb.registry();
        let summary = at_startup(&reg, &sb.git());
        assert!(summary.repos.is_empty() && summary.is_quiet());
    }

    #[test]
    fn at_startup_survives_a_registry_that_cannot_be_read() {
        let sb = Sandbox::new();
        let mut reg = sb.registry();
        // Drop every table: `repos()` now fails, while the daemon must still start.
        reg.migrate_down(0).unwrap();
        assert!(reg.repos().is_err(), "the registry is still readable");
        let summary = at_startup(&reg, &sb.git());
        assert!(summary.repos.is_empty() && summary.is_quiet());
    }
}
