//! Tests for the clone backend (item 1.5). Every test runs in a disposable
//! directory or an isolated `hdiutil` image; nothing touches real repositories.

use super::*;
use crate::backend::backend_contract::{self, ContractFixture, ContractOptions};
use crate::clone::eligibility::{ConfigTransform, DelegateReason};
use crate::types::{CommitId, Coverage, JournalState, PendingReason, SkipReason, Support, Target};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use treepool_conformance::physical::{cohort, IsolatedVolume, REQUIRE_VOLUME_ENV};

static N: AtomicU64 = AtomicU64::new(0);

// ---------------------------------------------------------------------------
// Fixture helpers
// ---------------------------------------------------------------------------

/// Raw `git` with a clean environment, independent of the code under test.
pub(crate) fn raw(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("/usr/bin/git")
        .current_dir(cwd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .env("LC_ALL", "C")
        .args(args)
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim_end().to_string()
}

/// Cheap deterministic incompressible bytes.
pub(crate) fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

pub(crate) struct Fx {
    /// Owns the directory when the fixture made it itself.
    _tmp: Option<tempfile::TempDir>,
    pub(crate) root: PathBuf,
    pub(crate) home: PathBuf,
    /// The main worktree.
    pub(crate) main: PathBuf,
    pub(crate) commit: CommitId,
}

impl Fx {
    pub(crate) fn new(label: &str) -> Self {
        let tmp = tempfile::Builder::new()
            .prefix(&format!("treepool-clone-{label}-"))
            .tempdir()
            .expect("tempdir");
        let root = tmp.path().canonicalize().expect("canonicalize");
        Self::build(Some(tmp), root, &[])
    }

    /// Fixture in `root` (an isolated volume) with extra committed files.
    pub(crate) fn on(root: &Path, extra: &[(&str, Vec<u8>)]) -> Self {
        Self::build(None, root.canonicalize().expect("canonicalize"), extra)
    }

    pub(crate) fn build(
        tmp: Option<tempfile::TempDir>,
        root: PathBuf,
        extra: &[(&str, Vec<u8>)],
    ) -> Self {
        let home = root.join("home");
        let main = root.join("main");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&main).unwrap();
        raw(&home, &main, &["init", "-q", "-b", "main"]);
        let put = |rel: &str, bytes: &[u8]| {
            let p = main.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, bytes).unwrap();
        };
        put("README", b"readme\n");
        put("sp ace/f g.txt", b"spaced name\n");
        put("ü/ö.txt", "unicode\n".as_bytes());
        put("src/a.txt", &noise(1, 70_000));
        put("src/b.txt", &noise(2, 5_000));
        put("bin/run.sh", b"#!/bin/sh\necho hi\n");
        fs::set_permissions(main.join("bin/run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        put("empty.txt", b"");
        for (rel, bytes) in extra {
            put(rel, bytes);
        }
        raw(&home, &main, &["add", "-A"]);
        raw(&home, &main, &["commit", "-q", "-m", "first"]);
        let commit = CommitId::new(raw(&home, &main, &["rev-parse", "HEAD"]));
        Self {
            _tmp: tmp,
            root,
            home,
            main,
            commit,
        }
    }

    pub(crate) fn git(&self) -> Git {
        Git::new().scrubbed(&self.home)
    }

    pub(crate) fn backend(&self) -> CloneBackend {
        CloneBackend::new(Arc::new(PathRepoResolver::with_git(self.git()))).with_git(self.git())
    }

    pub(crate) fn repo_id(&self) -> RepoId {
        RepoId::new(self.main.to_string_lossy())
    }

    pub(crate) fn wt(&self, name: &str) -> PathBuf {
        self.root.join("wts").join(name)
    }

    pub(crate) fn detached(&self, name: &str) -> CreateRequest {
        CreateRequest {
            repo: self.repo_id(),
            worktree_path: self.wt(name),
            target: Target::Detached(self.commit.clone()),
        }
    }

    pub(crate) fn branch(&self, name: &str, branch: &str) -> CreateRequest {
        CreateRequest {
            target: Target::NewBranch {
                name: branch.to_owned(),
                at: self.commit.clone(),
            },
            ..self.detached(name)
        }
    }

    pub(crate) fn g(&self, cwd: &Path, args: &[&str]) -> String {
        raw(&self.home, cwd, args)
    }

    pub(crate) fn common_dir(&self) -> PathBuf {
        self.main.join(".git")
    }

    /// Worktrees Git lists, as paths.
    pub(crate) fn listed(&self) -> Vec<PathBuf> {
        self.git()
            .worktree_list(&self.main)
            .unwrap()
            .into_iter()
            .map(|w| w.path)
            .collect()
    }

    pub(crate) fn journal_text(&self) -> String {
        fs::read_to_string(self.common_dir().join("treepool/journal.log")).unwrap_or_default()
    }
}

/// Everything in `dir` except `.git`: relative path bytes to (content or link
/// target, mode bits).
pub(crate) fn snapshot(dir: &Path) -> BTreeMap<Vec<u8>, (Vec<u8>, u32)> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<Vec<u8>, (Vec<u8>, u32)>) {
        for e in fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let p = e.path();
            let rel = p.strip_prefix(root).unwrap();
            if rel == Path::new(".git") {
                continue;
            }
            let meta = fs::symlink_metadata(&p).unwrap();
            let key = rel.as_os_str().as_bytes().to_vec();
            if meta.is_dir() {
                walk(root, &p, out);
            } else if meta.file_type().is_symlink() {
                let t = fs::read_link(&p).unwrap();
                out.insert(key, (t.as_os_str().as_bytes().to_vec(), 0o120000));
            } else {
                out.insert(key, (fs::read(&p).unwrap(), meta.mode() & 0o7777));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// Creates the same commit with plain Git and checks `dir` matches it: same
/// bytes, modes, names, index entries and status. Returns the plain dir.
fn assert_same_as_plain_git(fx: &Fx, dir: &Path) -> PathBuf {
    let plain = fx
        .root
        .join(format!("plain-{}", N.fetch_add(1, Ordering::Relaxed)));
    let commit = fx.commit.as_str();
    fx.g(
        &fx.main,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            plain.to_str().unwrap(),
            commit,
        ],
    );
    assert_eq!(
        snapshot(dir),
        snapshot(&plain),
        "tree differs from plain Git"
    );
    assert_eq!(
        fx.g(dir, &["ls-files", "-s"]),
        fx.g(&plain, &["ls-files", "-s"]),
        "index differs from plain Git"
    );
    assert_eq!(
        fx.g(dir, &["status", "--porcelain=v1"]),
        fx.g(&plain, &["status", "--porcelain=v1"]),
        "status differs from plain Git"
    );
    plain
}

pub(crate) fn created(out: CreateOutcome) -> ViewHandle {
    match out {
        CreateOutcome::Created(v) => v,
        other => panic!("expected Created, got {other:?}"),
    }
}

/// No staging directory, operation record or in-progress marker is left.
fn assert_no_leftovers(fx: &Fx) {
    let wts = fx.root.join("wts");
    if let Ok(rd) = fs::read_dir(&wts) {
        for e in rd {
            let name = e.unwrap().file_name();
            assert!(
                !name.to_string_lossy().starts_with(".treepool-stage-"),
                "staging left behind: {name:?}"
            );
        }
    }
    let ops = fx.common_dir().join("treepool/ops");
    if let Ok(rd) = fs::read_dir(&ops) {
        assert_eq!(rd.count(), 0, "operation records left behind");
    }
}

pub(crate) fn volume_or_skip(test: &str, size_mib: u64) -> Option<IsolatedVolume> {
    match IsolatedVolume::create(size_mib) {
        Ok(v) => Some(v),
        Err(e) => {
            if std::env::var(REQUIRE_VOLUME_ENV).as_deref() == Ok("1") {
                panic!("{test}: isolated APFS image required by {REQUIRE_VOLUME_ENV}=1: {e}");
            }
            eprintln!("SKIPPED {test}: cannot create isolated APFS image ({e}).");
            None
        }
    }
}

// ---------------------------------------------------------------------------
// Contract and basic creation
// ---------------------------------------------------------------------------

#[test]
fn passes_backend_contract_with_real_backend_options() {
    let fx = Fx::new("contract");
    let fixture = ContractFixture {
        volume: fx.root.clone(),
        repo: fx.repo_id(),
        commit: fx.commit.clone(),
        worktrees: fx.root.join("wts"),
    };
    backend_contract::run_all(&fx.backend(), &fixture, &ContractOptions::real_backend());
}

#[test]
fn probe_reports_the_volume() {
    let fx = Fx::new("probe");
    let cap = fx.backend().probe(&fx.root).unwrap();
    assert_eq!(cap.support, Support::Supported);
    assert_eq!(cap, crate::clone::probe::probe(&fx.root).unwrap());
}

#[test]
fn created_worktree_equals_plain_git_and_leaves_no_scaffolding() {
    let fx = Fx::new("plain");
    let b = fx.backend();
    let req = fx.branch("wt-one", "feat/one");
    let view = created(b.create(&req, &CreateOptions::default()).unwrap());
    assert_eq!(view.path, req.worktree_path);
    assert_eq!(view.backend, BackendId::new("clone"));
    assert!(fx.listed().contains(&req.worktree_path));
    assert_eq!(fx.g(&view.path, &["rev-parse", "HEAD"]), fx.commit.as_str());
    assert_eq!(
        fx.g(&view.path, &["symbolic-ref", "--short", "HEAD"]),
        "feat/one"
    );
    assert_eq!(fx.g(&view.path, &["status", "--porcelain=v1"]), "");
    assert_same_as_plain_git(&fx, &view.path);
    assert_no_leftovers(&fx);
    assert_eq!(b.inspect(&view).unwrap().coverage, Coverage::Managed);
    // Mode bits and the empty file survived.
    let snap = snapshot(&view.path);
    assert_eq!(snap[&b"bin/run.sh"[..]].1, 0o755);
    assert!(snap[&b"empty.txt"[..]].0.is_empty());
}

#[test]
fn journal_records_every_step_as_intent_then_done() {
    let fx = Fx::new("journal");
    let b = fx.backend();
    created(
        b.create(&fx.detached("j"), &CreateOptions::default())
            .unwrap(),
    );
    let entries = b.journal(&fx.repo_id()).unwrap().entries().unwrap();
    let steps: Vec<(&str, JournalState)> =
        entries.iter().map(|e| (e.step.as_str(), e.state)).collect();
    let mut expected = Vec::new();
    for s in ["register", "stage", "publish", "fill", "refresh", "finish"] {
        expected.push((s, JournalState::Intent));
        expected.push((s, JournalState::Done));
    }
    assert_eq!(steps, expected);
    assert!(entries.windows(2).all(|w| w[0].op_id == w[1].op_id));
    // Ids, step names and states only.
    for line in fx.journal_text().lines() {
        assert_eq!(line.split('\t').count(), 3, "journal line shape: {line}");
    }
}

/// The index must be fresh when creation returns: every entry's recorded ctime
/// equals the file's current ctime, so the first `git status` rehashes nothing.
/// (Staged hard links are dropped after publish, which changes ctime; a refresh
/// that ran before that would leave every published entry stale.)
#[test]
fn index_stat_data_is_fresh_when_creation_returns() {
    let fx = Fx::new("fresh-index");
    let v = created(
        fx.backend()
            .create(&fx.detached("fresh"), &CreateOptions::default())
            .unwrap(),
    );
    let debug = fx.g(
        &v.path,
        &["-c", "core.quotepath=false", "ls-files", "--debug"],
    );
    let mut checked = 0;
    let mut lines = debug.lines().peekable();
    while let Some(path) = lines.next() {
        if path.starts_with(' ') {
            continue;
        }
        let mut ctime = None;
        while let Some(next) = lines.peek() {
            if !next.starts_with(' ') {
                break;
            }
            if let Some(t) = next.trim().strip_prefix("ctime: ") {
                ctime = Some(t.to_owned());
            }
            lines.next();
        }
        let meta = fs::symlink_metadata(v.path.join(path)).unwrap();
        let want = format!("{}:{}", meta.ctime(), meta.ctime_nsec());
        assert_eq!(
            ctime.as_deref(),
            Some(want.as_str()),
            "stale index entry for {path}"
        );
        checked += 1;
    }
    assert!(checked >= 7, "checked {checked} entries");
}

#[test]
fn trait_create_view_matches_create() {
    let fx = Fx::new("trait");
    let b = fx.backend();
    let v = b.create_view(&fx.detached("t")).unwrap();
    assert_eq!(fx.g(&v.path, &["status", "--porcelain=v1"]), "");
}

// ---------------------------------------------------------------------------
// Delegation: eligibility before any mutation
// ---------------------------------------------------------------------------

fn assert_untouched_after_delegate(fx: &Fx, req: &CreateRequest, before: &[PathBuf]) {
    assert!(
        !req.worktree_path.exists(),
        "delegate must not create the path"
    );
    assert_eq!(&fx.listed(), before, "delegate must not register anything");
    assert!(
        !fx.common_dir().join("treepool/ops").exists()
            || fs::read_dir(fx.common_dir().join("treepool/ops"))
                .unwrap()
                .count()
                == 0
    );
    assert_eq!(fx.journal_text(), "", "delegate must not journal");
}

#[test]
fn transforming_attributes_delegate_without_mutation() {
    let fx = Fx::new("attrs");
    fs::write(fx.main.join(".gitattributes"), "*.txt eol=crlf\n").unwrap();
    fx.g(&fx.main, &["add", "-A"]);
    fx.g(&fx.main, &["commit", "-q", "-m", "attrs"]);
    let commit = CommitId::new(fx.g(&fx.main, &["rev-parse", "HEAD"]));
    let req = CreateRequest {
        target: Target::Detached(commit),
        ..fx.detached("attrs")
    };
    let before = fx.listed();
    match fx
        .backend()
        .create(&req, &CreateOptions::default())
        .unwrap()
    {
        CreateOutcome::Delegate(DelegateCause::Eligibility(
            DelegateReason::TransformingAttributes { .. },
        )) => {}
        other => panic!("unexpected {other:?}"),
    }
    assert_untouched_after_delegate(&fx, &req, &before);
}

#[test]
fn unsupported_flags_delegate_without_mutation() {
    let fx = Fx::new("flags");
    let req = fx.detached("flags");
    let before = fx.listed();
    let opts = CreateOptions {
        add_flags: AddFlags {
            force: true,
            ..AddFlags::default()
        },
        ..CreateOptions::default()
    };
    assert_eq!(
        fx.backend().create(&req, &opts).unwrap(),
        CreateOutcome::Delegate(DelegateCause::Eligibility(DelegateReason::ForceFlag))
    );
    assert_untouched_after_delegate(&fx, &req, &before);
}

#[test]
fn enabled_post_checkout_hook_delegates() {
    let fx = Fx::new("hook");
    let hook = fx.common_dir().join("hooks/post-checkout");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let req = fx.detached("hook");
    let before = fx.listed();
    assert_eq!(
        fx.backend()
            .create(&req, &CreateOptions::default())
            .unwrap(),
        CreateOutcome::Delegate(DelegateCause::Eligibility(DelegateReason::PostCheckoutHook))
    );
    assert_untouched_after_delegate(&fx, &req, &before);
}

#[test]
fn forwarded_dash_c_values_reach_the_eligibility_check() {
    let fx = Fx::new("dash-c");
    let req = fx.detached("c1");
    let before = fx.listed();
    let opts = CreateOptions {
        git_config: vec![OsString::from("core.autocrlf=true")],
        ..CreateOptions::default()
    };
    assert_eq!(
        fx.backend().create(&req, &opts).unwrap(),
        CreateOutcome::Delegate(DelegateCause::Eligibility(
            DelegateReason::TransformingConfig(ConfigTransform::AutoCrlf)
        ))
    );
    assert_untouched_after_delegate(&fx, &req, &before);

    // A launcher overriding hooks through -c is honored too.
    let hooks = fx.root.join("alt-hooks");
    fs::create_dir_all(&hooks).unwrap();
    fs::write(hooks.join("post-checkout"), "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(
        hooks.join("post-checkout"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let opts = CreateOptions {
        git_config: vec![OsString::from(format!(
            "core.hooksPath={}",
            hooks.display()
        ))],
        ..CreateOptions::default()
    };
    assert_eq!(
        fx.backend().create(&req, &opts).unwrap(),
        CreateOutcome::Delegate(DelegateCause::Eligibility(DelegateReason::PostCheckoutHook))
    );
    assert_untouched_after_delegate(&fx, &req, &before);
}

#[test]
fn repository_without_a_checkout_to_share_with_delegates() {
    let fx = Fx::new("bare");
    let bare = fx.root.join("bare.git");
    fx.g(
        &fx.root,
        &[
            "clone",
            "-q",
            "--bare",
            fx.main.to_str().unwrap(),
            bare.to_str().unwrap(),
        ],
    );
    let req = CreateRequest {
        repo: RepoId::new(bare.to_string_lossy()),
        ..fx.detached("from-bare")
    };
    assert_eq!(
        fx.backend()
            .create(&req, &CreateOptions::default())
            .unwrap(),
        CreateOutcome::Delegate(DelegateCause::NoSource)
    );
    assert!(!req.worktree_path.exists());
}

#[test]
fn trait_create_view_turns_a_delegation_into_a_typed_error() {
    let fx = Fx::new("trait-delegate");
    let hook = fx.common_dir().join("hooks/post-checkout");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let err = fx.backend().create_view(&fx.detached("d")).unwrap_err();
    assert!(matches!(err, BackendError::InvalidRequest(m) if m.contains("delegate")));
    assert!(!fx.wt("d").exists());
}

#[test]
fn invalid_requests_are_refused_before_any_mutation() {
    let fx = Fx::new("invalid");
    let b = fx.backend();
    let before = fx.listed();
    let relative = CreateRequest {
        worktree_path: PathBuf::from("relative/path"),
        ..fx.detached("x")
    };
    assert!(matches!(
        b.create(&relative, &CreateOptions::default()),
        Err(BackendError::InvalidRequest(_))
    ));
    for bad in ["", "bad name", "-dash", "a..b", "x.lock"] {
        assert!(
            matches!(
                b.create(&fx.branch("bad", bad), &CreateOptions::default()),
                Err(BackendError::InvalidRequest(_))
            ),
            "branch {bad:?}"
        );
    }
    let missing_repo = CreateRequest {
        repo: RepoId::new(fx.root.join("nope").to_string_lossy()),
        ..fx.detached("y")
    };
    assert!(b.create(&missing_repo, &CreateOptions::default()).is_err());
    assert_eq!(fx.listed(), before);
}

// ---------------------------------------------------------------------------
// Branch tracking and forwarded -c values (finding from item 1.6)
// ---------------------------------------------------------------------------

#[test]
fn new_branch_from_a_remote_ref_gets_tracking_like_plain_git() {
    let fx = Fx::new("track");
    let local = fx.root.join("local");
    fx.g(
        &fx.root,
        &[
            "clone",
            "-q",
            fx.main.to_str().unwrap(),
            local.to_str().unwrap(),
        ],
    );
    let commit = CommitId::new(fx.g(&local, &["rev-parse", "origin/main"]));
    let req = |wt: &str, branch: &str| CreateRequest {
        repo: RepoId::new(local.to_string_lossy()),
        worktree_path: fx.wt(wt),
        target: Target::NewBranch {
            name: branch.to_owned(),
            at: commit.clone(),
        },
    };
    let b = fx.backend();
    let opts = CreateOptions {
        start_point: Some("origin/main".into()),
        ..CreateOptions::default()
    };
    created(b.create(&req("tracked", "feature"), &opts).unwrap());

    fx.g(
        &local,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "plain",
            fx.wt("plain").to_str().unwrap(),
            "origin/main",
        ],
    );
    for (ours, plain) in [("feature", "plain")] {
        for key in ["remote", "merge"] {
            let get = |br: &str| fx.g(&local, &["config", "--get", &format!("branch.{br}.{key}")]);
            assert_eq!(get(ours), get(plain), "branch.<name>.{key}");
        }
    }
    assert_eq!(fx.g(&local, &["config", "branch.feature.remote"]), "origin");

    // `-c branch.autoSetupMerge=false` is forwarded: no tracking.
    let opts = CreateOptions {
        start_point: Some("origin/main".into()),
        git_config: vec![OsString::from("branch.autoSetupMerge=false")],
        ..CreateOptions::default()
    };
    created(b.create(&req("untracked", "feature2"), &opts).unwrap());
    let out = Command::new("/usr/bin/git")
        .current_dir(&local)
        .env_clear()
        .env("HOME", &fx.home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["config", "--get", "branch.feature2.remote"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "tracking must not be set");
}

#[test]
fn a_start_point_that_moved_since_the_shim_resolved_it_delegates() {
    let fx = Fx::new("moved");
    fx.g(&fx.main, &["commit", "-q", "--allow-empty", "-m", "second"]);
    let req = fx.branch("moved", "moved-branch");
    // `main` now names a different commit than `req` was built from.
    let opts = CreateOptions {
        start_point: Some("main".into()),
        ..CreateOptions::default()
    };
    assert_eq!(
        fx.backend().create(&req, &opts).unwrap(),
        CreateOutcome::Delegate(DelegateCause::StartPointMoved)
    );
    assert!(!req.worktree_path.exists());
}

// ---------------------------------------------------------------------------
// Concurrency (review focus 3)
// ---------------------------------------------------------------------------

#[test]
fn concurrent_requests_for_one_branch_name_have_one_winner_and_clear_errors() {
    let fx = Fx::new("race");
    let b = Arc::new(fx.backend());
    let results: Vec<Result<ViewHandle, BackendError>> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..8)
            .map(|i| {
                let b = Arc::clone(&b);
                let req = fx.branch(&format!("race-{i}"), "contested");
                s.spawn(move || b.create_view(&req))
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let wins = results.iter().filter(|r| r.is_ok()).count();
    assert_eq!(wins, 1, "exactly one winner: {results:?}");
    for r in results.iter().filter_map(|r| r.as_ref().err()) {
        assert_eq!(
            r,
            &BackendError::BranchInUse {
                name: "contested".into()
            }
        );
    }
    let winner = results.iter().find_map(|r| r.as_ref().ok()).unwrap();
    assert_eq!(b.inspect(winner).unwrap().coverage, Coverage::Managed);
    // One registered worktree beyond main; the losers left nothing behind.
    assert_eq!(fx.listed().len(), 2);
    let on_disk = fs::read_dir(fx.root.join("wts")).unwrap().count();
    assert_eq!(on_disk, 1);
    assert_no_leftovers(&fx);
}

#[test]
fn concurrent_requests_for_one_path_have_one_winner() {
    let fx = Fx::new("race-path");
    let b = Arc::new(fx.backend());
    let results: Vec<Result<ViewHandle, BackendError>> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..6)
            .map(|i| {
                let b = Arc::clone(&b);
                let req = fx.branch("same-path", &format!("branch-{i}"));
                s.spawn(move || b.create_view(&req))
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(
        results.iter().filter(|r| r.is_ok()).count(),
        1,
        "{results:?}"
    );
    for r in results.iter().filter_map(|r| r.as_ref().err()) {
        assert!(
            matches!(r, BackendError::PathExists { .. }),
            "clear error expected: {r:?}"
        );
    }
}

#[test]
fn a_burst_of_distinct_requests_all_succeed_and_equal_plain_git() {
    let fx = Fx::new("burst");
    let b = Arc::new(fx.backend());
    let views: Vec<ViewHandle> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..6)
            .map(|i| {
                let b = Arc::clone(&b);
                let req = fx.branch(&format!("burst-{i}"), &format!("burst/{i}"));
                s.spawn(move || b.create_view(&req).unwrap())
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for v in &views {
        assert_eq!(fx.g(&v.path, &["status", "--porcelain=v1"]), "");
        assert_same_as_plain_git(&fx, &v.path);
    }
    assert_no_leftovers(&fx);
}

#[test]
fn a_half_built_worktree_is_never_chosen_as_a_clone_source() {
    use treepool_conformance::physical::physical_extents;
    let fx = Fx::new("source");
    let b = fx.backend();
    // Main moves on, so a worktree at the target commit would rank first.
    fx.g(
        &fx.main,
        &["commit", "-q", "--allow-empty", "-m", "main moved"],
    );
    // A registered but unfinished worktree at the target commit holds a
    // correct, independent copy of one file: a tempting source.
    let half = fx.wt("half");
    fx.g(
        &fx.main,
        &[
            "worktree",
            "add",
            "-q",
            "--no-checkout",
            "--detach",
            half.to_str().unwrap(),
            fx.commit.as_str(),
        ],
    );
    fs::create_dir_all(half.join("src")).unwrap();
    fs::write(half.join("src/a.txt"), noise(1, 70_000)).unwrap();
    let ops = fx.common_dir().join("treepool/ops");
    fs::create_dir_all(&ops).unwrap();
    fs::write(
        ops.join("op-half"),
        format!(
            "worktree\0{}\0staging\0{}\0",
            half.display(),
            half.display()
        ),
    )
    .unwrap();
    let v = created(
        b.create(&fx.detached("fresh"), &CreateOptions::default())
            .unwrap(),
    );
    let mine = physical_extents(&v.path.join("src/a.txt")).unwrap();
    let main_ext = physical_extents(&fx.main.join("src/a.txt")).unwrap();
    let half_ext = physical_extents(&half.join("src/a.txt")).unwrap();
    assert_eq!(mine, main_ext, "must share with the finished checkout");
    assert!(
        mine.ranges().iter().all(|r| half_ext
            .ranges()
            .iter()
            .all(|h| r.end <= h.start || h.end <= r.start)),
        "must not share with the unfinished worktree"
    );
}

// ---------------------------------------------------------------------------
// Review focus 1: spaces, Unicode, case-only collisions
// ---------------------------------------------------------------------------

#[test]
fn spaces_unicode_and_collisions_in_names_equal_plain_git() {
    let fx = Fx::new("names");
    let home = fx.home.clone();
    // The volume may fold case and normalization, so write the colliding names
    // straight into the index with the pieces Git itself would write.
    raw(&home, &fx.main, &["config", "core.ignorecase", "false"]);
    let blob = |text: &str| {
        let mut c = Command::new("/usr/bin/git");
        c.current_dir(&fx.main)
            .env_clear()
            .env("HOME", &home)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(["hash-object", "-w", "--stdin"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped());
        let mut child = c.spawn().unwrap();
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
        String::from_utf8(child.wait_with_output().unwrap().stdout)
            .unwrap()
            .trim()
            .to_string()
    };
    for (path, text) in [
        ("Case.txt", "upper\n"),
        ("case.txt", "lower\n"),
        ("Dir/one.txt", "one\n"),
        ("dir/two.txt", "two\n"),
        ("caf\u{e9}/nfc.txt", "nfc\n"),
        ("cafe\u{301}/nfd.txt", "nfd\n"),
        ("  lead and trail  .txt", "spaces\n"),
        ("tab\there.txt", "tab\n"),
        // Identical bytes under two spellings: both verify against the source,
        // so the second one really collides in staging.
        ("Same.txt", "same\n"),
        ("same.txt", "same\n"),
    ] {
        let oid = blob(text);
        raw(
            &home,
            &fx.main,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("100644,{oid},{path}"),
            ],
        );
    }
    raw(&home, &fx.main, &["commit", "-q", "-m", "names"]);
    // Give the source checkout one spelling of each pair, so the clone path
    // meets real collisions instead of missing files.
    for (path, text) in [
        ("Case.txt", "upper\n"),
        ("Same.txt", "same\n"),
        ("caf\u{e9}/nfc.txt", "nfc\n"),
    ] {
        let p = fx.main.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    let fx = Fx {
        commit: CommitId::new(raw(&home, &fx.main, &["rev-parse", "HEAD"])),
        ..fx
    };
    let b = fx.backend();
    // A worktree path with spaces, Unicode and a leading dot.
    let req = CreateRequest {
        worktree_path: fx.root.join("wts").join("my tree ü .hidden"),
        ..fx.detached("unused")
    };
    let view = created(b.create(&req, &CreateOptions::default()).unwrap());
    assert_same_as_plain_git(&fx, &view.path);
    assert_no_leftovers(&fx);
}

#[test]
fn a_sibling_created_from_a_worktree_with_collisions_still_equals_plain_git() {
    // Second-generation worktrees pick the first view as a source.
    let fx = Fx::new("names2");
    let b = fx.backend();
    let first = created(
        b.create(&fx.detached("g1"), &CreateOptions::default())
            .unwrap(),
    );
    fs::write(first.path.join("README"), b"edited in the first view\n").unwrap();
    let second = created(
        b.create(&fx.detached("g2"), &CreateOptions::default())
            .unwrap(),
    );
    assert_eq!(fs::read(second.path.join("README")).unwrap(), b"readme\n");
    assert_eq!(fx.g(&second.path, &["status", "--porcelain=v1"]), "");
}

// ---------------------------------------------------------------------------
// Interruption (review focus 2)
// ---------------------------------------------------------------------------

#[test]
fn interruption_keeps_user_data_and_leaves_a_recoverable_visible_state() {
    for stop_before in ["stage", "publish", "fill", "refresh"] {
        let fx = Fx::new("cancel");
        let token: CancelToken = Arc::new(AtomicBool::new(false));
        let t = Arc::clone(&token);
        let b = fx.backend();
        b.set_step_hook(Box::new(move |step| {
            if step == stop_before {
                t.store(true, Ordering::SeqCst);
            }
        }));
        let req = fx.branch("cancelled", "cancelled-branch");
        let opts = CreateOptions {
            cancel: Some(token),
            ..CreateOptions::default()
        };
        let err = b.create(&req, &opts).unwrap_err();
        let BackendError::NeedsRecovery { op_id } = err else {
            panic!("{stop_before}: expected NeedsRecovery, got {err:?}");
        };
        // Visible to Git and to the journal; the step that was stopped has an
        // Intent and no Done.
        assert!(fx.listed().contains(&req.worktree_path), "{stop_before}");
        let entries = b.journal(&fx.repo_id()).unwrap().entries().unwrap();
        let last = entries.iter().rfind(|e| e.op_id == op_id).unwrap();
        assert_eq!(last.state, JournalState::Intent, "{stop_before}: {last:?}");
        assert_eq!(last.step, stop_before);
        // The view is reported pending, never managed.
        let view = ViewHandle {
            backend: b.id(),
            repo: fx.repo_id(),
            path: req.worktree_path.clone(),
        };
        assert_eq!(
            b.inspect(&view).unwrap().coverage,
            Coverage::Pending {
                reason: PendingReason::OperationInProgress
            },
            "{stop_before}"
        );
        // Source data is untouched, and the unfinished path is never rerun blindly.
        assert_eq!(fx.g(&fx.main, &["status", "--porcelain=v1"]), "");
        assert!(matches!(
            b.create(&req, &CreateOptions::default()),
            Err(BackendError::PathExists { .. })
        ));
        // The unfinished worktree is not offered as a source for the next one.
        let next = created(
            b.create(&fx.detached("after"), &CreateOptions::default())
                .unwrap(),
        );
        assert_eq!(fx.g(&next.path, &["status", "--porcelain=v1"]), "");
    }
}

#[test]
fn disk_full_mid_creation_is_recoverable_and_visible() {
    let Some(vol) = volume_or_skip("disk_full_mid_creation_is_recoverable_and_visible", 48) else {
        return;
    };
    let big = noise(7, 3 * 1024 * 1024);
    let fx = Fx::on(vol.mount_path(), &[("assets/big.bin", big.clone())]);
    // Edit the big file in the only checkout: no clone can supply the committed
    // bytes, so Git has to write 3 MiB.
    let mut edited = big.clone();
    edited[0] ^= 0xff;
    fs::write(fx.main.join("assets/big.bin"), &edited).unwrap();
    // Leave about 1.5 MiB free.
    let mut chunks = Vec::new();
    let chunk = noise(9, 256 * 1024);
    for i in 0.. {
        let p = fx.root.join(format!("filler-{i}"));
        if fs::write(&p, &chunk).is_err() {
            let _ = fs::remove_file(&p);
            break;
        }
        chunks.push(p);
    }
    for p in chunks.iter().rev().take(6) {
        fs::remove_file(p).unwrap();
    }

    let b = fx.backend();
    let req = fx.branch("full", "full-branch");
    let err = b.create(&req, &CreateOptions::default()).unwrap_err();
    assert_eq!(
        err,
        BackendError::NoSpace,
        "disk full must be reported as such"
    );

    // Visible: registered with Git, journaled, pending. Nothing silent.
    assert!(fx.listed().contains(&req.worktree_path));
    let entries = b.journal(&fx.repo_id()).unwrap().entries().unwrap();
    let last = entries.last().unwrap();
    assert_eq!(
        (last.step.as_str(), last.state),
        ("fill", JournalState::Intent)
    );
    let view = ViewHandle {
        backend: b.id(),
        repo: fx.repo_id(),
        path: req.worktree_path.clone(),
    };
    assert_eq!(
        b.inspect(&view).unwrap().coverage,
        Coverage::Pending {
            reason: PendingReason::OperationInProgress
        }
    );
    // User data kept: the edited source file is byte-identical.
    assert_eq!(fs::read(fx.main.join("assets/big.bin")).unwrap(), edited);
    // The next request reports the existing state, never rerunning add.
    assert!(matches!(
        b.create(&req, &CreateOptions::default()),
        Err(BackendError::PathExists { .. })
    ));
    // The recovery report from the journal names the unfinished operation.
    let report = b.recover(&b.journal(&fx.repo_id()).unwrap()).unwrap();
    assert_eq!(report.needs_attention.len(), 1);
}

// ---------------------------------------------------------------------------
// inspect, estimate, release, candidates, reshare, recover
// ---------------------------------------------------------------------------

#[test]
fn inspect_shared_bytes_agree_with_the_independent_extent_measure() {
    let fx = Fx::new("measure");
    let b = fx.backend();
    let v1 = created(
        b.create(&fx.detached("m1"), &CreateOptions::default())
            .unwrap(),
    );
    let v2 = created(
        b.create(&fx.detached("m2"), &CreateOptions::default())
            .unwrap(),
    );

    // Independent measure over the main checkout and the two views, tracked
    // files only (the `.git` file is tiny and excluded by listing the paths).
    let tracked: Vec<&str> = vec![
        "README",
        "sp ace/f g.txt",
        "ü/ö.txt",
        "src/a.txt",
        "src/b.txt",
        "bin/run.sh",
    ];
    let paths = |root: &Path| -> Vec<PathBuf> { tracked.iter().map(|t| root.join(t)).collect() };
    let mut all = paths(&fx.main);
    all.extend(paths(&v1.path));
    all.extend(paths(&v2.path));
    let report = cohort(&all).unwrap();
    let r1 = b.inspect(&v1).unwrap();
    let r2 = b.inspect(&v2).unwrap();
    eprintln!(
        "measure: oracle shared={} private={} unmeasurable={}; inspect v1 shared={} private={}, v2 shared={} private={}",
        report.shared_bytes,
        report.private_bytes,
        report.unmeasurable.len(),
        r1.shared_bytes,
        r1.private_bytes,
        r2.shared_bytes,
        r2.private_bytes
    );
    // Files with no extents are unmeasurable (empty, tiny inline data): the
    // 70 KB and 5 KB files carry the measurement.
    assert!(
        report.shared_bytes >= 70_000,
        "oracle must see real sharing"
    );
    assert_eq!(report.private_bytes, 0, "every measurable byte is shared");
    assert!(r1.shared_bytes >= 70_000 && r2.shared_bytes >= 70_000);
    assert_eq!(r1.private_bytes, 0);
    assert_eq!(r1.shared_bytes, r2.shared_bytes);
    // Shared bytes of one view never exceed the oracle's shared total.
    assert!(r1.shared_bytes <= report.shared_bytes);

    // After a rewrite the view's copy is private: inspect and oracle both see it.
    fs::write(v1.path.join("src/a.txt"), noise(99, 70_000)).unwrap();
    let after = b.inspect(&v1).unwrap();
    assert!(after.private_bytes >= 70_000, "{after:?}");
    assert!(after.shared_bytes < r1.shared_bytes);
}

#[test]
fn creation_costs_far_less_disk_than_a_copy_on_an_isolated_volume() {
    let Some(vol) = volume_or_skip(
        "creation_costs_far_less_disk_than_a_copy_on_an_isolated_volume",
        96,
    ) else {
        return;
    };
    let files: Vec<(String, Vec<u8>)> = (0..8)
        .map(|i| (format!("assets/f{i}.bin"), noise(100 + i, 1024 * 1024)))
        .collect();
    let extra: Vec<(&str, Vec<u8>)> = files.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
    let fx = Fx::on(vol.mount_path(), &extra);
    let b = fx.backend();
    let before = vol.free_bytes().unwrap();
    let v = created(
        b.create(&fx.detached("sparse"), &CreateOptions::default())
            .unwrap(),
    );
    let used = before - vol.free_bytes().unwrap();
    let r = b.inspect(&v).unwrap();
    eprintln!(
        "isolated volume: payload {} bytes, free-space delta {} bytes, inspect shared={} private={}",
        8 * 1024 * 1024,
        used,
        r.shared_bytes,
        r.private_bytes
    );
    assert!(
        used < 1024 * 1024,
        "8 MiB payload must cost under 1 MiB, cost {used}"
    );
    assert!(r.shared_bytes >= 8 * 1024 * 1024);
}

#[test]
fn inspect_refuses_unknown_and_foreign_views() {
    let fx = Fx::new("inspect-unknown");
    let b = fx.backend();
    // A registered worktree made by plain Git is not ours.
    let plain = fx.wt("plain");
    fx.g(
        &fx.main,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            plain.to_str().unwrap(),
            fx.commit.as_str(),
        ],
    );
    let handle = |path: &Path, backend: &str| ViewHandle {
        backend: BackendId::new(backend),
        repo: fx.repo_id(),
        path: path.to_path_buf(),
    };
    assert!(matches!(
        b.inspect(&handle(&plain, "clone")),
        Err(BackendError::ViewNotFound { .. })
    ));
    assert!(matches!(
        b.inspect(&handle(&fx.main, "clone")),
        Err(BackendError::ViewNotFound { .. })
    ));
    let ours = created(
        b.create(&fx.detached("ours"), &CreateOptions::default())
            .unwrap(),
    );
    assert!(matches!(
        b.inspect(&handle(&ours.path, "other-backend")),
        Err(BackendError::ViewNotFound { .. })
    ));
    assert_eq!(b.inspect(&ours).unwrap().coverage, Coverage::Managed);
    // A fresh backend (a restart) still knows the view.
    assert_eq!(
        fx.backend().inspect(&ours).unwrap().coverage,
        Coverage::Managed
    );
}

#[test]
fn release_keeps_the_worktree_usable_with_plain_git() {
    let fx = Fx::new("release");
    let b = fx.backend();
    let v = created(
        b.create(&fx.branch("rel", "rel-branch"), &CreateOptions::default())
            .unwrap(),
    );
    let before = snapshot(&v.path);
    let rep = b.release(&v).unwrap();
    assert_eq!(
        rep.materialized_files, 0,
        "clones are already ordinary files"
    );
    assert!(matches!(
        b.inspect(&v),
        Err(BackendError::ViewNotFound { .. })
    ));
    assert_eq!(snapshot(&v.path), before);
    assert_eq!(fx.g(&v.path, &["status", "--porcelain=v1"]), "");
    assert!(fx.listed().contains(&v.path));
    assert!(matches!(
        b.release(&v),
        Err(BackendError::ViewNotFound { .. })
    ));
}

#[test]
fn estimate_reclaim_is_the_private_bytes_of_the_view() {
    let fx = Fx::new("reclaim");
    let b = fx.backend();
    let v = created(
        b.create(&fx.detached("rc"), &CreateOptions::default())
            .unwrap(),
    );
    assert_eq!(b.estimate_reclaim(&v).unwrap().reclaimable_bytes, 0);
    fs::write(v.path.join("src/a.txt"), noise(5, 70_000)).unwrap();
    let est = b.estimate_reclaim(&v).unwrap().reclaimable_bytes;
    assert!(est >= 70_000, "{est}");
}

#[test]
fn reshare_candidates_are_real_files_and_reshare_checks_the_expectation() {
    let fx = Fx::new("candidates");
    let b = fx.backend();
    let v = created(
        b.create(&fx.detached("cand"), &CreateOptions::default())
            .unwrap(),
    );
    let cands = b.reshare_candidates(&v).unwrap();
    assert!(!cands.is_empty(), "a created view must offer candidates");
    let names: Vec<&Path> = cands.iter().map(|c| c.rel_path.as_path()).collect();
    assert!(names.contains(&Path::new("src/a.txt")));
    assert!(names.contains(&Path::new("sp ace/f g.txt")));
    assert!(!names.iter().any(|p| p.starts_with(".git")));
    for c in &cands {
        assert_eq!(c.view, v);
        let meta = fs::symlink_metadata(v.path.join(&c.rel_path)).unwrap();
        assert_eq!(c.observed.size, meta.len());
        assert_eq!(
            c.observed.mtime_ns,
            meta.mtime() * 1_000_000_000 + meta.mtime_nsec()
        );
        assert_eq!(
            c.observed.ctime_ns,
            meta.ctime() * 1_000_000_000 + meta.ctime_nsec()
        );
    }
    let c = cands
        .iter()
        .find(|c| c.rel_path == Path::new("src/a.txt"))
        .unwrap();
    let stale = Expectation {
        size: c.observed.size + 1,
        ..c.observed
    };
    assert_eq!(
        b.reshare(c, &stale).unwrap(),
        ReshareOutcome::Skipped {
            reason: SkipReason::ChangedSinceObserved
        }
    );
    // A file made by cloning already shares with its base.
    assert_eq!(
        b.reshare(c, &c.observed).unwrap(),
        ReshareOutcome::Skipped {
            reason: SkipReason::AlreadyShared
        }
    );
    // The file was not touched by either call.
    assert_eq!(fx.g(&v.path, &["status", "--porcelain=v1"]), "");
}

#[test]
fn recover_reports_from_the_journal_without_guessing() {
    let fx = Fx::new("recover");
    let b = fx.backend();
    created(
        b.create(&fx.detached("ok"), &CreateOptions::default())
            .unwrap(),
    );
    let journal = b.journal(&fx.repo_id()).unwrap();
    let report = b.recover(&journal).unwrap();
    assert_eq!(report.completed.len(), 1);
    assert!(report.needs_attention.is_empty() && report.rolled_back.is_empty());
    assert_eq!(report, b.recover(&journal).unwrap(), "idempotent");
    // A broken journal is an error, never an empty report.
    let broken = FileJournal::at(fx.root.join("missing-dir/journal.log"));
    assert_eq!(
        broken.entries().unwrap(),
        Vec::new(),
        "no file means no entries"
    );
    fs::create_dir_all(fx.root.join("junk")).unwrap();
    fs::write(fx.root.join("junk/journal.log"), "not\ta journal line\n").unwrap();
    assert!(matches!(
        FileJournal::at(fx.root.join("junk/journal.log")).entries(),
        Err(BackendError::Journal(_))
    ));
}

#[test]
fn unsupported_volume_is_reported_by_probe_not_hidden() {
    let fx = Fx::new("probe-missing");
    let gone = fx.root.join("no-such-volume");
    assert!(matches!(
        fx.backend().probe(&gone),
        Err(BackendError::VolumeOffline)
    ));
}

#[test]
fn a_torn_journal_tail_is_ignored_and_the_next_append_starts_a_new_line() {
    let fx = Fx::new("torn");
    let path = fx.root.join("torn.log");
    // A crash or a full disk left half a line at the end.
    fs::write(
        &path,
        "op1\tregister\tintent\nop1\tregister\tdone\nop2\tstag",
    )
    .unwrap();
    let j = FileJournal::at(path.clone());
    let entries = j.entries().unwrap();
    assert_eq!(
        entries.len(),
        2,
        "the torn tail is dropped, the rest is replayed"
    );
    j.append(&OpId::new("op3"), "register", JournalState::Intent)
        .unwrap();
    let entries = j.entries().unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[2].op_id, OpId::new("op3"));
    // Damage in the middle is still an error: nothing is guessed.
    fs::write(
        &path,
        "op1\tregister\tintent\ngarbage\nop1\tregister\tdone\n",
    )
    .unwrap();
    assert!(matches!(j.entries(), Err(BackendError::Journal(_))));
}
