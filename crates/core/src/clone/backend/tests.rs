//! Tests for the clone backend (item 1.5). Every test runs in a disposable
//! directory or an isolated `hdiutil` image; nothing touches real repositories.

use super::admin::LEGACY_MARKER;
use super::git_calls::{is_transient_git_lock, stderr_summary};
use super::sources::rank_sources;
use super::{
    admin_dir, canon, exists, git_dir_of, CancelToken, CloneBackend, CreateOptions, CreateOutcome,
    FileJournal, PathRepoResolver, Publication,
};
use crate::backend::backend_contract::{self, ContractFixture, ContractOptions};
use crate::backend::{JournalReader, StorageBackend};
use crate::clone::eligibility::AddFlags;
use crate::clone::recovery;
use crate::git::Git;
use crate::types::{
    BackendError, BackendId, Candidate, CommitId, Coverage, CreateRequest, DelegateReason,
    Expectation, JournalState, OpId, PendingReason, RecoveryReport, RepoId, ReshareOutcome,
    SkipReason, Support, Target, ViewHandle,
};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tadpole_conformance::physical::{cohort, IsolatedVolume, REQUIRE_VOLUME_ENV};

static N: AtomicU64 = AtomicU64::new(0);

// ---------------------------------------------------------------------------
// Fixture helpers
// ---------------------------------------------------------------------------

/// Raw `git` with a clean environment, independent of the code under test.
pub(crate) fn raw(home: &Path, cwd: &Path, args: &[&str]) -> String {
    crate::git::testutil::git_raw_undated(home, cwd, args)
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
            .prefix(&format!("tadpole-clone-{label}-"))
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
        fs::read_to_string(self.common_dir().join("tadpole/journal.log")).unwrap_or_default()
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
    compare_plain_git(fx, dir, &plain);
    plain
}

/// Each suite chooses the comparison path and how long to keep it registered.
pub(crate) fn compare_plain_git(fx: &Fx, dir: &Path, plain: &Path) {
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
        snapshot(plain),
        "tree differs from plain Git"
    );
    assert_eq!(
        fx.g(dir, &["ls-files", "-s"]),
        fx.g(plain, &["ls-files", "-s"]),
        "index differs from plain Git"
    );
    assert_eq!(
        fx.g(dir, &["status", "--porcelain=v1"]),
        fx.g(plain, &["status", "--porcelain=v1"]),
        "status differs from plain Git"
    );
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
                !name.to_string_lossy().starts_with(".tadpole-stage-"),
                "staging left behind: {name:?}"
            );
        }
    }
    let ops = fx.common_dir().join("tadpole/ops");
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
    for mode in MODES {
        let fx = Fx::new("contract");
        let fixture = ContractFixture {
            volume: fx.root.clone(),
            repo: fx.repo_id(),
            commit: fx.commit.clone(),
            worktrees: fx.root.join("wts"),
        };
        backend_contract::run_all(
            &fx.backend_with(mode),
            &fixture,
            &ContractOptions::real_backend(),
        );
    }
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
    for mode in MODES {
        let fx = Fx::new("plain");
        let b = fx.backend_with(mode);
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
    let v = created(b.create_view(&fx.detached("t")).unwrap());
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
        !fx.common_dir().join("tadpole/ops").exists()
            || fs::read_dir(fx.common_dir().join("tadpole/ops"))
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
        CreateOutcome::Delegate(DelegateReason::TransformingAttributes) => {}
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
        CreateOutcome::Delegate(DelegateReason::ForceFlag)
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
        CreateOutcome::Delegate(DelegateReason::PostCheckoutHook)
    );
    assert_untouched_after_delegate(&fx, &req, &before);
}

#[test]
fn a_caller_that_runs_post_checkout_gets_the_clone_path_and_the_backend_never_runs_it() {
    let fx = Fx::new("hook-by-caller");
    let hook = fx.common_dir().join("hooks/post-checkout");
    let mark = fx.root.join("hook-ran");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(
        &hook,
        format!("#!/bin/sh\necho ran > '{}'\n", mark.display()),
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let b = fx.backend();
    // The caller's own lookup finds the file Git would run.
    assert_eq!(
        b.resolve_post_checkout(&fx.main, &[]),
        crate::clone::post_checkout::HookLookup::Found(hook.clone())
    );
    let opts = CreateOptions {
        caller_runs_post_checkout: true,
        ..CreateOptions::default()
    };
    created(b.create(&fx.detached("by-caller"), &opts).unwrap());
    assert!(!mark.exists(), "the backend must never start a hook");
    // Without the opt-in the same repository still delegates.
    assert_eq!(
        b.create(&fx.detached("default"), &CreateOptions::default())
            .unwrap(),
        CreateOutcome::Delegate(DelegateReason::PostCheckoutHook)
    );
}

#[test]
fn indexed_config_does_not_displace_dash_c_at_eligibility() {
    let fx = Fx::new("indexed");
    let git = fx
        .git()
        .env("GIT_CONFIG_COUNT", "1")
        .env(
            "GIT_CONFIG_KEY_0",
            "http.https://example.invalid.extraHeader",
        )
        .env("GIT_CONFIG_VALUE_0", "private-sentinel");
    assert!(!format!("{git:?}").contains("private-sentinel"));
    let req = fx.detached("with-config");
    let opts = CreateOptions {
        git_config: vec!["core.autocrlf=true".into()],
        ..CreateOptions::default()
    };
    assert_eq!(
        fx.backend().with_git(git).create(&req, &opts).unwrap(),
        CreateOutcome::Delegate(DelegateReason::TransformingConfig)
    );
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
        CreateOutcome::Delegate(DelegateReason::TransformingConfig)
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
        CreateOutcome::Delegate(DelegateReason::PostCheckoutHook)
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
        CreateOutcome::Delegate(DelegateReason::NoSource)
    );
    assert!(!req.worktree_path.exists());
}

#[test]
fn trait_create_view_returns_a_typed_delegation() {
    let fx = Fx::new("trait-delegate");
    let hook = fx.common_dir().join("hooks/post-checkout");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        fx.backend().create_view(&fx.detached("d")).unwrap(),
        CreateOutcome::Delegate(DelegateReason::PostCheckoutHook)
    );
    assert!(!fx.wt("d").exists());
    backend_contract::delegation_leaves_nothing_behind(
        &fx.backend(),
        &fx.detached("d"),
        DelegateReason::PostCheckoutHook,
    );
    assert_no_leftovers(&fx);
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

/// `<message>` of the first line of a reflog file under the repository.
fn reflog_messages(fx: &Fx, rel: &str) -> Vec<String> {
    fs::read_to_string(fx.common_dir().join(rel))
        .unwrap()
        .lines()
        .map(|l| l.split_once('\t').map_or("", |(_, m)| m).to_owned())
        .collect()
}

#[test]
fn registration_leaves_what_plain_git_leaves_in_its_admin_files() {
    let fx = Fx::new("bookkeeping");
    let b = fx.backend();
    let opts = CreateOptions::default();
    // No start point typed: the branch is "Created from HEAD".
    created(b.create(&fx.branch("implicit", "implicit"), &opts).unwrap());
    assert_eq!(
        reflog_messages(&fx, "logs/refs/heads/implicit"),
        ["branch: Created from HEAD"]
    );
    let admin = fx.common_dir().join("worktrees/implicit");
    assert_eq!(
        fs::read_to_string(admin.join("ORIG_HEAD")).unwrap().trim(),
        fx.commit.as_str()
    );
    assert_eq!(
        reflog_messages(&fx, "worktrees/implicit/logs/HEAD"),
        ["", "reset: moving to HEAD"]
    );

    // A typed start point is kept as typed.
    let typed = CreateOptions {
        start_point: Some(fx.commit.as_str().to_owned()),
        ..CreateOptions::default()
    };
    created(b.create(&fx.branch("typed", "typed"), &typed).unwrap());
    assert_eq!(
        reflog_messages(&fx, "logs/refs/heads/typed"),
        [format!("branch: Created from {}", fx.commit.as_str())]
    );

    // The checkout Git runs in is not at the requested commit: the commit id
    // is the start, never that checkout's `HEAD`.
    fx.g(&fx.main, &["commit", "-q", "--allow-empty", "-m", "second"]);
    created(b.create(&fx.branch("moved", "moved"), &opts).unwrap());
    assert_eq!(
        reflog_messages(&fx, "logs/refs/heads/moved"),
        [format!("branch: Created from {}", fx.commit.as_str())]
    );
    assert_eq!(
        fx.g(&fx.wt("moved"), &["rev-parse", "HEAD"]),
        fx.commit.as_str()
    );

    // Detached: `ORIG_HEAD` only, as Git leaves it.
    created(b.create(&fx.detached("det"), &opts).unwrap());
    assert!(fx.common_dir().join("worktrees/det/ORIG_HEAD").is_file());
    assert_eq!(reflog_messages(&fx, "worktrees/det/logs/HEAD"), [""]);
}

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
        CreateOutcome::Delegate(DelegateReason::StartPointMoved)
    );
    assert!(!req.worktree_path.exists());
}

/// A request with no typed start point, made while `HEAD` was the requested
/// commit, whose `HEAD` moves before `git worktree add` resolves it (an agent
/// commits on `main` during a burst). The request names a commit id, so it is
/// created at that commit, as it is when `HEAD` had already moved at the check
/// above. It is not handed to plain Git, which would drop a request the backend
/// can finish. Nothing is left from the first attempt.
#[test]
fn a_head_that_moves_during_registration_does_not_lose_a_request_that_named_a_commit() {
    for mode in MODES {
        let fx = Fx::new("head-moved-late");
        let req = fx.branch("late", "late-branch");
        let b = fx.backend_with(mode);
        let (main, home) = (fx.main.clone(), fx.home.clone());
        let moved = std::sync::atomic::AtomicBool::new(false);
        b.set_point_hook(Box::new(move |step| {
            if step == "before-add" && !moved.swap(true, std::sync::atomic::Ordering::SeqCst) {
                raw(
                    &home,
                    &main,
                    &["commit", "-q", "--allow-empty", "-m", "moved"],
                );
            }
        }));
        // No typed start point: the request names `fx.commit`, which is `HEAD`
        // when it is read and not when Git resolves it.
        created(b.create(&req, &CreateOptions::default()).unwrap());
        assert_eq!(
            fx.g(&req.worktree_path, &["rev-parse", "HEAD"]),
            fx.commit.as_str(),
            "{mode:?}"
        );
        assert_eq!(
            fx.g(&fx.main, &["rev-parse", "late-branch"]),
            fx.commit.as_str(),
            "{mode:?}"
        );
        assert_eq!(fx.listed().len(), 2, "{mode:?}");
        assert!(
            fx.g(&req.worktree_path, &["status", "--porcelain"])
                .is_empty(),
            "{mode:?}"
        );
        let ops = fx.common_dir().join("tadpole/ops");
        assert!(
            fs::read_dir(&ops)
                .map(|mut d| d.next().is_none())
                .unwrap_or(true),
            "no operation record is left ({mode:?})"
        );
    }
}

/// The P0 found in real use (2026-12-08): a `git fetch` moved the start point
/// after eligibility read it and before `git worktree add` resolved it. Git
/// then registered the worktree at the newer commit, the HEAD check failed and
/// the creation was left unfinished. Now the creation takes back exactly what
/// it registered and hands the request to plain Git.
#[test]
fn a_start_point_that_moves_during_registration_is_taken_back_and_delegated() {
    for mode in MODES {
        let fx = Fx::new("moved-late");
        let req = fx.branch("late", "late-branch");
        let b = fx.backend_with(mode);
        let opts = moving_start_point(&fx, &b);
        assert_eq!(
            b.create(&req, &opts).unwrap(),
            CreateOutcome::Delegate(DelegateReason::StartPointMoved),
            "{mode:?}"
        );
        assert!(!req.worktree_path.exists(), "{mode:?}");
        assert_eq!(fx.listed(), vec![fx.main.clone()], "{mode:?}");
        let branches = fx.g(&fx.main, &["branch", "--list", "late-branch"]);
        assert_eq!(branches, "", "the branch Tadpole made is gone ({mode:?})");
        assert!(
            fx.g(&fx.main, &["worktree", "list", "--porcelain"])
                .lines()
                .filter(|l| l.starts_with("worktree "))
                .count()
                == 1,
            "{mode:?}"
        );
        let ops = fx.common_dir().join("tadpole/ops");
        assert!(
            fs::read_dir(&ops)
                .map(|mut d| d.next().is_none())
                .unwrap_or(true),
            "no operation record is left ({mode:?})"
        );
        assert!(
            fx.journal_text().contains("register\tundone"),
            "journal says the registration was undone: {}",
            fx.journal_text()
        );
        // Plain Git can now do what was asked, and it sees the moved commit.
        fx.g(
            &fx.main,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "late-branch",
                req.worktree_path.to_str().unwrap(),
                "main",
            ],
        );
    }
}

/// `-B` (`force_branch`) of an existing branch no worktree has checked out: Git
/// resets it at registration, with its own reflog line, and `--no-track` keeps
/// the branch's settings as Git does.
#[test]
fn force_branch_resets_an_existing_branch_that_is_not_checked_out() {
    for mode in [Publication::InPlace, Publication::Hidden] {
        let fx = Fx::new("reset-existing");
        fx.g(
            &fx.main,
            &["commit", "-q", "--allow-empty", "-m", "ahead of the branch"],
        );
        let head = fx.g(&fx.main, &["rev-parse", "HEAD"]).trim().to_owned();
        fx.g(&fx.main, &["branch", "old", "HEAD~1"]);
        fx.g(&fx.main, &["config", "branch.old.remote", "origin"]);
        let req = CreateRequest {
            target: Target::NewBranch {
                name: "old".into(),
                at: CommitId::new(&head),
            },
            ..fx.detached("reset")
        };
        let b = fx.backend_with(mode);
        let opts = CreateOptions {
            start_point: Some("HEAD^{commit}".into()),
            force_branch: true,
            no_track: true,
            ..CreateOptions::default()
        };
        assert!(
            matches!(b.create(&req, &opts), Ok(CreateOutcome::Created(_))),
            "{mode:?}"
        );
        assert_eq!(
            fx.g(&fx.main, &["rev-parse", "refs/heads/old"]).trim(),
            head,
            "{mode:?}"
        );
        let reflog = fx.g(
            &fx.main,
            &["reflog", "show", "--format=%gs", "refs/heads/old"],
        );
        assert!(
            reflog.starts_with("branch: Reset to HEAD^{commit}\n"),
            "{mode:?}: {reflog}"
        );
        assert_eq!(
            fx.g(&fx.main, &["config", "branch.old.remote"]).trim(),
            "origin",
            "{mode:?}"
        );
    }
}

/// Without `force_branch` an existing branch is `BranchInUse`; with it, a branch
/// a worktree has checked out is `BranchInUse` too (Git refuses it), before
/// anything is journaled.
#[test]
fn force_branch_never_takes_a_branch_a_worktree_has_checked_out() {
    let fx = Fx::new("reset-checked-out");
    let b = fx.backend_with(Publication::InPlace);
    let main_branch = fx
        .g(&fx.main, &["symbolic-ref", "--short", "HEAD"])
        .trim()
        .to_owned();
    fx.g(&fx.main, &["branch", "spare"]);
    for (name, force) in [(main_branch.as_str(), true), ("spare", false)] {
        let req = fx.branch("taken", name);
        let opts = CreateOptions {
            force_branch: force,
            ..CreateOptions::default()
        };
        assert!(
            matches!(b.create(&req, &opts), Err(BackendError::BranchInUse { .. })),
            "{name}"
        );
        assert!(!req.worktree_path.exists(), "{name}");
    }
    assert!(
        !fx.journal_text().contains("register"),
        "{}",
        fx.journal_text()
    );
}

/// `-B` of an existing branch whose start point moves during registration: the
/// registration is taken back as for `-b`, but the branch, which existed before,
/// is never deleted. Plain Git, run next, resets it itself.
#[test]
fn a_reset_branch_taken_back_after_a_lost_race_is_kept() {
    let fx = Fx::new("reset-moved");
    fx.g(&fx.main, &["branch", "kept"]);
    let req = fx.branch("late", "kept");
    let b = fx.backend_with(Publication::InPlace);
    let mut opts = moving_start_point(&fx, &b);
    opts.force_branch = true;
    assert_eq!(
        b.create(&req, &opts).unwrap(),
        CreateOutcome::Delegate(DelegateReason::StartPointMoved)
    );
    assert!(!req.worktree_path.exists());
    assert_eq!(fx.listed(), vec![fx.main.clone()]);
    let moved = fx.g(&fx.main, &["rev-parse", "HEAD"]);
    assert_eq!(
        fx.g(&fx.main, &["rev-parse", "refs/heads/kept"]),
        moved,
        "the branch stays where Git reset it"
    );
}

/// The start point moves while `register` runs (the setup of the test above), with
/// `start_point` given by name so the registration is taken back.
fn moving_start_point(fx: &Fx, b: &CloneBackend) -> CreateOptions {
    let (main, home) = (fx.main.clone(), fx.home.clone());
    b.set_step_hook(Box::new(move |step| {
        if step == "register" {
            raw(
                &home,
                &main,
                &["commit", "-q", "--allow-empty", "-m", "moved"],
            );
        }
    }));
    CreateOptions {
        start_point: Some("main".into()),
        ..CreateOptions::default()
    }
}

/// #512 F9: taking a registration back never deletes a file that lands in the new folder
/// after the "only Git's own file" check (an editor watching the parent folder, say). The
/// registration stays, visible, and the file is kept.
#[test]
fn a_file_written_into_a_registration_being_taken_back_is_kept() {
    let fx = Fx::new("moved-late-file");
    let req = fx.branch("late", "late-branch");
    let b = fx.backend_with(Publication::InPlace);
    let opts = moving_start_point(&fx, &b);
    let wt = req.worktree_path.clone();
    b.set_point_hook(Box::new(move |point| {
        if point == "undo-checked" {
            fs::write(wt.join("unsaved.txt"), "the user's words").unwrap();
        }
    }));
    let out = b.create(&req, &opts);
    assert!(
        matches!(out, Err(BackendError::NeedsRecovery { .. })),
        "{out:?}"
    );
    assert_eq!(
        fs::read_to_string(req.worktree_path.join("unsaved.txt")).unwrap(),
        "the user's words"
    );
    assert!(
        req.worktree_path.join(".git").is_file(),
        "the registration is put back, so the folder stays a worktree Git knows"
    );
    assert!(fx
        .listed()
        .iter()
        .any(|p| canon(p) == canon(&req.worktree_path)));
}

/// #512 F7: a registration taken back whose closing `register Undone` could not be written
/// (the volume filled up) leaves a lone `register` `Intent` and no record. Recovery closes it
/// once as rolled back instead of reporting it as needing attention forever.
#[test]
fn a_taken_back_registration_whose_undone_line_failed_is_closed_once_by_recovery() {
    let fx = Fx::new("moved-lone-intent");
    let req = fx.branch("late", "late-branch");
    let b = fx.backend_with(Publication::InPlace);
    let opts = moving_start_point(&fx, &b);
    // Append 1 is the `register` Intent; append 2, abandon's `register Undone`, finds the
    // volume full.
    journal::seam::fail_append(1, 0);
    assert_eq!(
        b.create(&req, &opts).unwrap(),
        CreateOutcome::Delegate(DelegateReason::StartPointMoved)
    );
    let text = fx.journal_text();
    let last = text.lines().last().unwrap().to_owned();
    assert!(last.ends_with("\tregister\tintent"), "{text}");
    let op = OpId::new(last.split('\t').next().unwrap());
    assert!(!req.worktree_path.exists());

    let r = b.recover_repo(&req.repo).unwrap();
    assert!(r.report.needs_attention.is_empty(), "{r:?}");
    assert_eq!(r.report.rolled_back, vec![op.clone()], "{r:?}");
    assert!(
        fx.journal_text()
            .ends_with(&format!("{op}\tregister\tundone\n")),
        "{}",
        fx.journal_text()
    );
    let again = b.recover_repo(&req.repo).unwrap();
    assert!(again.handled.is_empty(), "{again:?}");
    assert!(again.report.needs_attention.is_empty(), "{again:?}");
}

/// Audit G5: the lone `register` `Intent` is closed as rolled back only while no worktree
/// carries this operation's marker. One that does was registered and marked, so it is not
/// closed as "nothing built"; the journal is left as it is.
#[test]
fn a_lone_register_intent_whose_marker_is_on_a_worktree_is_not_closed_as_rolled_back() {
    let fx = Fx::new("moved-lone-intent-marked");
    let req = fx.branch("late", "late-branch");
    let b = fx.backend_with(Publication::InPlace);
    let opts = moving_start_point(&fx, &b);
    journal::seam::fail_append(1, 0);
    assert_eq!(
        b.create(&req, &opts).unwrap(),
        CreateOutcome::Delegate(DelegateReason::StartPointMoved)
    );
    let text = fx.journal_text();
    let last = text.lines().last().unwrap().to_owned();
    assert!(last.ends_with("\tregister\tintent"), "{text}");
    let op = OpId::new(last.split('\t').next().unwrap());
    // A worktree admin directory that carries the marker this operation writes.
    let admin = fx.common_dir().join("worktrees/late");
    fs::create_dir_all(&admin).unwrap();
    fs::write(admin.join(super::MARKER), format!("op={op}\n")).unwrap();

    let r = b.recover_repo(&req.repo).unwrap();
    assert!(r.report.rolled_back.is_empty(), "{r:?}");
    assert_eq!(fx.journal_text(), text, "the journal is left as it is");
}

/// #512 F8: when a sibling's copy cannot be mapped (here: unreadable), the kernel's
/// clone signal still proves the view's blocks are held elsewhere. They are shared,
/// not private, and not reclaimable. (The old per-path measure made the view's file
/// unmeasurable; the E24 inventory reads the clone attributes instead.)
#[test]
fn a_file_whose_sibling_copies_cannot_be_mapped_is_shared_not_private() {
    let fx = Fx::new("measure-unmappable");
    let b = fx.backend();
    let v1 = created(
        b.create(&fx.detached("m1"), &CreateOptions::default())
            .unwrap(),
    );
    let v2 = created(
        b.create(&fx.detached("m2"), &CreateOptions::default())
            .unwrap(),
    );
    let before = b.inspect(&v1).unwrap();
    assert_eq!(before.private_bytes, 0, "{before:?}");
    let siblings = [fx.main.join("src/a.txt"), v2.path.join("src/a.txt")];
    for s in &siblings {
        fs::set_permissions(s, fs::Permissions::from_mode(0o000)).unwrap();
    }
    let after = b.inspect(&v1);
    let reclaim = b.estimate_reclaim(&v1);
    for s in &siblings {
        fs::set_permissions(s, fs::Permissions::from_mode(0o644)).unwrap();
    }
    let (after, reclaim) = (after.unwrap(), reclaim.unwrap());
    assert_eq!(after.private_bytes, 0, "{after:?}");
    assert_eq!(reclaim.reclaimable_bytes, 0, "{reclaim:?}");
    assert_eq!(
        after.shared_bytes, before.shared_bytes,
        "the same bytes stay shared, now held by copies that cannot be mapped: {before:?} -> {after:?}"
    );
    assert_eq!(
        after.unmeasurable.files, before.unmeasurable.files,
        "the view's own files stay measurable: {after:?}"
    );
}

/// `clonefile(2)`: `dst` shares `src`'s blocks, creating `dst`'s parent. APFS only.
fn clone_to(src: &Path, dst: &Path) {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let s = std::ffi::CString::new(src.as_os_str().as_bytes()).unwrap();
    let d = std::ffi::CString::new(dst.as_os_str().as_bytes()).unwrap();
    // SAFETY: both are valid NUL-terminated paths.
    let rc = unsafe { libc::clonefile(s.as_ptr(), d.as_ptr(), 0) };
    assert_eq!(rc, 0, "clonefile: {}", std::io::Error::last_os_error());
}

/// #512 F8: blocks a sibling's copy at a *different* repository path shares are
/// shared, not private, even when that copy cannot be mapped. The old measure
/// compared only the same relative path in each sibling, so this copy was
/// invisible and the view's blocks were charged as private (and reclaimable).
#[test]
fn blocks_shared_with_an_unmappable_sibling_at_another_path_are_not_private() {
    let fx = Fx::new("measure-other-path");
    let b = fx.backend();
    let v1 = created(
        b.create(&fx.detached("m1"), &CreateOptions::default())
            .unwrap(),
    );
    let v2 = created(
        b.create(&fx.detached("m2"), &CreateOptions::default())
            .unwrap(),
    );
    // A new stream in v1, then a clone of it in v2 under another name: the only
    // holder of these blocks in a sibling, and a different relative path.
    let mine = v1.path.join("src/a.txt");
    fs::write(&mine, noise(9, 70_000)).unwrap();
    let before = b.inspect(&v1).unwrap();
    assert!(before.private_bytes >= 70_000, "{before:?}");
    let other = v2.path.join("src/b.txt");
    fs::remove_file(&other).unwrap();
    clone_to(&mine, &other);
    fs::set_permissions(&other, fs::Permissions::from_mode(0o000)).unwrap();
    let after = b.inspect(&v1);
    let reclaim = b.estimate_reclaim(&v1);
    fs::set_permissions(&other, fs::Permissions::from_mode(0o644)).unwrap();
    let (after, reclaim) = (after.unwrap(), reclaim.unwrap());
    assert!(
        after.private_bytes + 65_000 <= before.private_bytes,
        "{before:?} -> {after:?}"
    );
    assert!(
        after.shared_bytes >= before.shared_bytes + 65_000,
        "{before:?} -> {after:?}"
    );
    assert_eq!(
        reclaim.reclaimable_bytes, after.private_bytes,
        "{reclaim:?}"
    );
}

/// #512 F8 review: an incomplete scan (here: an unreadable directory in a
/// sibling) is an error, not a zero report. Zero bytes would claim nothing is
/// private or reclaimable, which is not known.
#[test]
fn an_incomplete_space_scan_is_an_error_not_a_zero_report() {
    let fx = Fx::new("measure-aborted");
    let b = fx.backend();
    let v1 = created(
        b.create(&fx.detached("m1"), &CreateOptions::default())
            .unwrap(),
    );
    let v2 = created(
        b.create(&fx.detached("m2"), &CreateOptions::default())
            .unwrap(),
    );
    let closed = v2.path.join("closed");
    fs::create_dir(&closed).unwrap();
    fs::write(closed.join("x.txt"), b"x").unwrap();
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    let inspect = b.inspect(&v1);
    let estimate = b.estimate_reclaim(&v1);
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        inspect.is_err(),
        "inspect must not report a zero scan: {inspect:?}"
    );
    assert!(
        estimate.is_err(),
        "estimate_reclaim must not report a zero scan: {estimate:?}"
    );
}

#[test]
fn git_stderr_is_summarised_on_one_bounded_line() {
    assert_eq!(stderr_summary(""), "Git printed nothing");
    assert_eq!(
        stderr_summary("fatal: first\n\n  second line \nthird\nfourth\nfifth\n"),
        "fatal: first | second line | third | fourth"
    );
    assert!(stderr_summary(&"x".repeat(5000)).len() <= 500);
    assert!(is_transient_git_lock(
        "fatal: Unable to create '/r/.git/packed-refs.lock': File exists."
    ));
    assert!(is_transient_git_lock(
        "error: cannot lock ref 'refs/heads/a'"
    ));
    assert!(!is_transient_git_lock(
        "fatal: a branch named 'a' already exists"
    ));
}

/// The caller is told why a creation stopped: the failed Git command, its exit
/// status and the first lines of what it printed, kept next to the journal.
#[test]
fn a_creation_that_stops_after_registration_records_why() {
    let fx = Fx::new("cause");
    let b = fx.backend();
    let admin = fx.common_dir().join("worktrees/cause");
    b.set_step_hook(Box::new(move |step| {
        if step == "refresh" {
            // `index.lock` is Tadpole's own guard until the worktree is finished
            // (#629), and the refresh works on the operation's private index:
            // another process holding that one's lock is what stops it here.
            let guard = fs::read_to_string(admin.join("index.lock")).unwrap();
            let op = guard.trim_end().strip_prefix("tadpole-op=").unwrap();
            fs::create_dir(admin.join(format!("index.tadpole-{op}.lock"))).unwrap();
        }
    }));
    let req = fx.branch("cause", "cause-branch");
    let err = b.create(&req, &CreateOptions::default()).unwrap_err();
    let BackendError::NeedsRecovery { op_id } = err else {
        panic!("expected NeedsRecovery, got {err:?}");
    };
    let cause = b.failure_cause(&fx.repo_id(), &op_id).expect("a cause");
    // `update-index -q` exits 128 and says nothing when the index is locked.
    assert!(cause.contains("git update-index exited 128"), "{cause}");
    assert!(!cause.contains('\n'), "one line: {cause}");
    // Unknown operations have no cause.
    assert_eq!(b.failure_cause(&fx.repo_id(), &OpId::new("none-0-0")), None);
}

/// Git refuses a branch whose ref is locked by another process. That is
/// transient: registration waits a moment and tries again, and nothing is left
/// behind by the refused attempt.
#[test]
fn registration_retries_a_ref_lock_that_clears() {
    for mode in MODES {
        let fx = Fx::new("lock-clears");
        let b = fx.backend_with(mode);
        let lock = fx.common_dir().join("refs/heads/locked-branch.lock");
        b.set_step_hook(Box::new(move |step| {
            if step == "register" {
                fs::write(&lock, b"").unwrap();
                let lock = lock.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(100));
                    let _ = fs::remove_file(lock);
                });
            }
        }));
        let req = fx.branch("locked", "locked-branch");
        created(b.create(&req, &CreateOptions::default()).unwrap());
        assert_eq!(
            fx.g(&fx.main, &["rev-parse", "locked-branch"]),
            fx.commit.as_str(),
            "{mode:?}"
        );
        assert_eq!(fx.g(&req.worktree_path, &["status", "--porcelain=v1"]), "");
    }
}

#[test]
fn registration_gives_up_on_a_ref_lock_that_stays_and_leaves_nothing_behind() {
    for mode in MODES {
        let fx = Fx::new("lock-stays");
        let b = fx.backend_with(mode);
        let lock = fx.common_dir().join("refs/heads/stuck-branch.lock");
        b.set_step_hook(Box::new(move |step| {
            if step == "register" {
                fs::write(&lock, b"").unwrap();
            }
        }));
        let req = fx.branch("stuck", "stuck-branch");
        let err = b.create(&req, &CreateOptions::default()).unwrap_err();
        let text = err.to_string();
        assert!(text.contains("cannot lock ref"), "{mode:?}: {text}");
        assert!(!req.worktree_path.exists(), "{mode:?}");
        assert_eq!(fx.listed(), vec![fx.main.clone()], "{mode:?}");
        let ops = fx.common_dir().join("tadpole/ops");
        assert!(
            fs::read_dir(&ops)
                .map(|mut d| d.next().is_none())
                .unwrap_or(true),
            "{mode:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// Concurrency (review focus 3)
// ---------------------------------------------------------------------------

#[test]
fn concurrent_requests_for_one_branch_name_have_one_winner_and_clear_errors() {
    for mode in MODES {
        let fx = Fx::new("race");
        let b = Arc::new(fx.backend_with(mode));
        let results: Vec<Result<CreateOutcome, BackendError>> = std::thread::scope(|s| {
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
        let winner = match results.iter().find_map(|r| r.as_ref().ok()).unwrap() {
            CreateOutcome::Created(v) => v,
            other => panic!("the winner must be Created: {other:?}"),
        };
        assert_eq!(b.inspect(winner).unwrap().coverage, Coverage::Managed);
        // One registered worktree beyond main; the losers left nothing behind.
        assert_eq!(fx.listed().len(), 2);
        let on_disk = fs::read_dir(fx.root.join("wts")).unwrap().count();
        assert_eq!(on_disk, 1);
        assert_no_leftovers(&fx);
    }
}

#[test]
fn concurrent_requests_for_one_path_have_one_winner() {
    for mode in MODES {
        let fx = Fx::new("race-path");
        let b = Arc::new(fx.backend_with(mode));
        let results: Vec<Result<CreateOutcome, BackendError>> = std::thread::scope(|s| {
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
}

#[test]
fn a_burst_of_distinct_requests_all_succeed_and_equal_plain_git() {
    for mode in MODES {
        let fx = Fx::new("burst");
        let b = Arc::new(fx.backend_with(mode));
        let views: Vec<ViewHandle> = std::thread::scope(|s| {
            let hs: Vec<_> = (0..6)
                .map(|i| {
                    let b = Arc::clone(&b);
                    let req = fx.branch(&format!("burst-{i}"), &format!("burst/{i}"));
                    s.spawn(move || created(b.create_view(&req).unwrap()))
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
}

#[test]
fn a_half_built_worktree_is_never_chosen_as_a_clone_source() {
    use tadpole_conformance::physical::physical_extents;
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
    let ops = fx.common_dir().join("tadpole/ops");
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
    for mode in MODES {
        spaces_unicode_and_collisions_in_names_equal_plain_git_in(mode);
    }
}

fn spaces_unicode_and_collisions_in_names_equal_plain_git_in(mode: Publication) {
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
    let b = fx.backend_with(mode);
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
    for mode in MODES {
        // Second-generation worktrees pick the first view as a source.
        let fx = Fx::new("names2");
        let b = fx.backend_with(mode);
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
}

// ---------------------------------------------------------------------------
// Interruption (review focus 2)
// ---------------------------------------------------------------------------

/// Runs `git` in `cwd` and returns whether it exited 0. For commands a test
/// expects Git itself to refuse.
fn git_ok(fx: &Fx, cwd: &Path, args: &[&str]) -> bool {
    Command::new("/usr/bin/git")
        .current_dir(cwd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &fx.home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .args(args)
        .output()
        .expect("spawn git")
        .status
        .success()
}

/// What plain Git guarantees for a worktree whose creation stopped half way
/// (#629): Git's `locked` file says `initializing`, the index is locked, so
/// neither `git add` nor `git commit` can record anything, `git status` still
/// works, and `git worktree prune` keeps the registration.
pub(crate) fn assert_guarded(fx: &Fx, wt: &Path, label: &str) {
    let admin = git_dir_of(wt).unwrap_or_else(|| panic!("{label}: no .git in {wt:?}"));
    assert_eq!(
        fs::read_to_string(admin.join("locked")).ok().as_deref(),
        Some("initializing\n"),
        "{label}: Git's own `initializing` lock"
    );
    assert!(
        admin.join("index.lock").is_file(),
        "{label}: the index stays locked"
    );
    assert!(
        git_ok(fx, wt, &["status", "--porcelain"]),
        "{label}: plain git status still works"
    );
    assert!(
        !git_ok(fx, wt, &["commit", "-q", "--allow-empty", "-m", "oops"]),
        "{label}: a commit in the half-made worktree must fail"
    );
    assert!(
        !git_ok(fx, wt, &["add", "-A"]),
        "{label}: staging in the half-made worktree must fail"
    );
    fx.g(&fx.main, &["worktree", "prune"]);
    assert!(
        fx.listed().iter().any(|p| canon(p) == canon(wt)),
        "{label}: prune must keep a worktree that is being made"
    );
}

/// #629: a cancel (the shim's SIGINT or SIGTERM) while the new directory still
/// holds only Git's `.git` file takes the worktree back, as plain Git does on
/// Ctrl-C: not registered, directory gone, no record, the branch kept.
#[test]
fn a_cancel_before_any_file_was_published_takes_the_worktree_back_like_plain_git() {
    for mode in MODES {
        for stop_before in ["stage", "publish"] {
            let tag = format!("{mode:?} {stop_before}");
            let fx = Fx::new("cancel-back");
            let token: CancelToken = Arc::new(AtomicBool::new(false));
            let b = backend_cancelled_by(&fx, &token).with_publication(mode);
            let opts = cancel_at(&b, token, stop_before);
            let req = fx.branch("back", "back-branch");
            let err = b.create(&req, &opts).unwrap_err();
            assert!(matches!(err, BackendError::Busy), "{tag}: {err:?}");
            assert!(!fx.listed().contains(&req.worktree_path), "{tag}");
            assert!(!req.worktree_path.exists(), "{tag}");
            assert!(
                !fx.common_dir().join("worktrees/back").exists(),
                "{tag}: Git's admin directory is gone"
            );
            assert_eq!(
                fs::read_dir(fx.ops_dir()).map_or(0, Iterator::count),
                0,
                "{tag}: no record"
            );
            let left: Vec<_> = fs::read_dir(fx.root.join("wts"))
                .unwrap()
                .flatten()
                .map(|e| e.file_name())
                .collect();
            assert!(left.is_empty(), "{tag}: scaffolding left: {left:?}");
            // Plain Git keeps the branch it made on Ctrl-C.
            assert_eq!(
                fx.g(&fx.main, &["rev-parse", "back-branch"]),
                fx.commit.as_str(),
                "{tag}"
            );
            // The journal says it was taken back; recovery has nothing to do.
            let entries = fx
                .backend()
                .journal(&fx.repo_id())
                .unwrap()
                .entries()
                .unwrap();
            let last = entries.last().unwrap();
            assert_eq!(last.state, JournalState::Undone, "{tag}: {last:?}");
            let settled = fx.backend().recover_repo(&fx.repo_id()).unwrap();
            assert!(settled.handled.is_empty(), "{tag}: {settled:?}");
            assert!(settled.report.needs_attention.is_empty(), "{tag}");
            // The same name works again at once (the branch exists, as with Git).
            let again = created(
                fx.backend_with(mode)
                    .create(&fx.detached("back"), &CreateOptions::default())
                    .unwrap(),
            );
            assert_same_as_plain_git(&fx, &again.path);
        }
    }
}

// ---- #1056: `worktree.useRelativePaths` (Git 2.48 and later) --------------------------------

impl Fx {
    /// From here on Git writes relative paths in both of a worktree's pointer files.
    pub(crate) fn use_relative_paths(&self) {
        self.g(&self.main, &["config", "worktree.useRelativePaths", "true"]);
    }
}

/// The worktree's `.git` file as text, checked to hold a relative path: a Git that does
/// not know the setting would make these tests prove nothing.
#[track_caller]
fn assert_relative_pointer(wt: &Path) {
    let text = fs::read_to_string(wt.join(".git")).unwrap();
    let to = text.trim_end().strip_prefix("gitdir: ").unwrap();
    assert!(Path::new(to).is_relative(), "not a relative pointer: {to}");
}

#[test]
fn a_repository_with_relative_worktree_paths_gets_the_same_worktree_as_plain_git() {
    for mode in MODES {
        // Outside the repository, and inside it (where agents put theirs).
        for inside in [false, true] {
            let tag = format!("{mode:?} inside={inside}");
            let fx = Fx::new("relative");
            fx.use_relative_paths();
            let mut req = fx.branch("rel", "rel-branch");
            if inside {
                fs::write(fx.common_dir().join("info/exclude"), ".agents/\n").unwrap();
                req.worktree_path = fx.main.join(".agents/worktrees/rel");
            }
            let b = fx.backend_with(mode);
            let view = created(
                b.create(&req, &CreateOptions::default())
                    .unwrap_or_else(|e| panic!("{tag}: {e:?}")),
            );
            assert_relative_pointer(&view.path);
            assert_eq!(
                b.inspect(&view).unwrap().coverage,
                Coverage::Managed,
                "{tag}"
            );
            assert_same_as_plain_git(&fx, &view.path);
            assert_no_leftovers(&fx);
        }
    }
}

/// The folder a relative pointer starts from is gone by the time its lock is released.
#[test]
fn a_cancelled_creation_with_relative_paths_is_taken_back_like_plain_git() {
    let fx = Fx::new("relative-cancel");
    fx.use_relative_paths();
    let token: CancelToken = Arc::new(AtomicBool::new(false));
    let b = backend_cancelled_by(&fx, &token);
    let opts = cancel_at(&b, token, "publish");
    let req = fx.branch("back", "back-branch");
    let err = b.create(&req, &opts).unwrap_err();
    assert!(matches!(err, BackendError::Busy), "{err:?}");
    assert!(!fx.listed().contains(&req.worktree_path));
    assert!(!req.worktree_path.exists());
    assert!(!fx.common_dir().join("worktrees/back").exists());
}

/// With the folder gone, only Git's own `worktrees/<id>/gitdir` ties the path to its id.
#[test]
fn the_admin_directory_of_a_missing_worktree_is_found_through_a_relative_pointer() {
    let fx = Fx::new("relative-missing");
    fx.use_relative_paths();
    let wt = fx.wt("gone");
    fx.g(
        &fx.main,
        &["worktree", "add", "-q", "--detach", wt.to_str().unwrap()],
    );
    assert_relative_pointer(&wt);
    let want = canon(&fx.common_dir().join("worktrees/gone"));
    assert_eq!(
        admin_dir(&wt, &fx.common_dir()).map(|p| canon(&p)),
        Some(want.clone())
    );
    fs::remove_dir_all(&wt).unwrap();
    assert_eq!(
        admin_dir(&wt, &fx.common_dir()).map(|p| canon(&p)),
        Some(want)
    );
}

/// #629: a cancel once files are in the new directory cannot prove the
/// directory holds only what Tadpole made, so the worktree is kept, recorded
/// and guarded like plain Git's own half-made worktree: no commit can record
/// a tree with every file deleted.
#[test]
fn interruption_keeps_user_data_and_leaves_a_recoverable_visible_state() {
    for mode in MODES {
        for stop_before in ["fill", "refresh"] {
            let tag = format!("{mode:?} {stop_before}");
            let fx = Fx::new("cancel");
            let token: CancelToken = Arc::new(AtomicBool::new(false));
            let b = fx.backend_with(mode);
            let opts = cancel_at(&b, token, stop_before);
            let req = fx.branch("cancelled", "cancelled-branch");
            let err = b.create(&req, &opts).unwrap_err();
            let BackendError::NeedsRecovery { op_id } = err else {
                panic!("{tag}: expected NeedsRecovery, got {err:?}");
            };
            // Visible to Git and to the journal; the step that was stopped has an
            // Intent and no Done.
            let wt = fx.building();
            let entries = b.journal(&fx.repo_id()).unwrap().entries().unwrap();
            let last = entries.iter().rfind(|e| e.op_id == op_id).unwrap();
            assert_eq!(last.state, JournalState::Intent, "{tag}: {last:?}");
            assert_eq!(last.step, stop_before);
            assert_guarded(&fx, &wt, &tag);
            // The branch never moved.
            assert_eq!(
                fx.g(&fx.main, &["rev-parse", "cancelled-branch"]),
                fx.commit.as_str(),
                "{tag}"
            );
            // The view is reported pending, never managed.
            assert_eq!(
                b.inspect(&fx.view_at(&wt)).unwrap().coverage,
                Coverage::Pending {
                    reason: PendingReason::OperationInProgress
                },
                "{tag}"
            );
            // Source data is untouched, and the unfinished path is never rerun blindly.
            assert_eq!(fx.g(&fx.main, &["status", "--porcelain=v1"]), "");
            let retry = b.create(&req, &CreateOptions::default());
            assert!(
                match mode {
                    Publication::InPlace => matches!(retry, Err(BackendError::PathExists { .. })),
                    // The final name is still free; the branch is taken.
                    Publication::Hidden => matches!(
                        retry,
                        Err(BackendError::PathExists { .. } | BackendError::BranchInUse { .. })
                    ),
                },
                "{tag}: {retry:?}"
            );
            // The unfinished worktree is not offered as a source for the next one.
            let next = created(
                b.create(&fx.detached("after"), &CreateOptions::default())
                    .unwrap(),
            );
            assert_eq!(fx.g(&next.path, &["status", "--porcelain=v1"]), "");
        }
    }
}

/// #629: a finished worktree carries no trace of the guard: no `locked`, no
/// `index.lock`, and a commit works as in plain Git's.
#[test]
fn a_finished_worktree_is_unlocked_and_takes_commits() {
    for mode in MODES {
        let fx = Fx::new("unlocked");
        let v = created(
            fx.backend_with(mode)
                .create(&fx.branch("done", "done-branch"), &CreateOptions::default())
                .unwrap(),
        );
        let admin = git_dir_of(&v.path).unwrap();
        assert!(!admin.join("locked").exists(), "{mode:?}");
        assert!(!admin.join("index.lock").exists(), "{mode:?}");
        assert!(
            fx.listed().contains(&v.path),
            "{mode:?}: registered at the final name"
        );
        let out = fx.g(&fx.main, &["worktree", "list", "--porcelain"]);
        assert!(
            !out.lines().any(|l| l.starts_with("locked")),
            "{mode:?}: {out}"
        );
        assert!(git_ok(
            &fx,
            &v.path,
            &["commit", "-q", "--allow-empty", "-m", "works"]
        ));
    }
}

/// A backend whose Git handle carries the cancel token, as the shim's does, so
/// a cancel stops every Git call of the creation (#565).
fn backend_cancelled_by(fx: &Fx, token: &CancelToken) -> CloneBackend {
    let git = fx.git().with_cancel(Arc::clone(token));
    CloneBackend::new(Arc::new(PathRepoResolver::with_git(fx.git()))).with_git(git)
}

fn cancel_at(b: &CloneBackend, token: CancelToken, stop_before: &'static str) -> CreateOptions {
    let t = Arc::clone(&token);
    b.set_step_hook(Box::new(move |step| {
        if step == stop_before {
            t.store(true, Ordering::SeqCst);
        }
    }));
    CreateOptions {
        cancel: Some(token),
        ..CreateOptions::default()
    }
}

#[test]
fn a_cancel_in_register_that_left_nothing_is_abandoned_at_once() {
    // #565, stress-style: every cancel lands in `register` before Git is asked to
    // add anything. The creation's own Git handle is cancelled by then, so the
    // check for what Git left must be made with one that is not.
    let fx = Fx::new("cancel-register-nothing");
    for i in 0..5 {
        let token: CancelToken = Arc::new(AtomicBool::new(false));
        let b = backend_cancelled_by(&fx, &token);
        let opts = cancel_at(&b, token, "register");
        let req = fx.branch(&format!("c{i}"), &format!("cancelled-{i}"));
        let err = b.create(&req, &opts).unwrap_err();
        assert!(matches!(err, BackendError::Busy), "run {i}: {err:?}");
        // Undone on the spot: nothing listed, nothing on disk, no record, and the
        // journal says the registration was taken back.
        assert!(!fx.listed().contains(&req.worktree_path), "run {i}");
        assert!(!req.worktree_path.exists(), "run {i}");
        assert_eq!(fs::read_dir(fx.ops_dir()).map_or(0, Iterator::count), 0);
        let entries = fx
            .backend()
            .journal(&fx.repo_id())
            .unwrap()
            .entries()
            .unwrap();
        let last = entries.last().unwrap();
        assert_eq!(
            (last.step.as_str(), last.state),
            ("register", JournalState::Undone),
            "run {i}"
        );
        let settled = fx.backend().recover_repo(&fx.repo_id()).unwrap();
        assert!(settled.handled.is_empty(), "run {i}: {settled:?}");
        // The same name and branch work again with no recovery pass.
        let again = created(
            fx.backend()
                .create(&req, &CreateOptions::default())
                .unwrap(),
        );
        assert_same_as_plain_git(&fx, &again.path);
    }
}

#[test]
fn a_cancel_after_git_registered_the_worktree_takes_it_back() {
    // #565 and #629: Git did register the worktree, and its directory holds
    // only Git's `.git` file, so the cancel takes the registration back as plain
    // Git does on Ctrl-C (the branch stays).
    let fx = Fx::new("cancel-register-left");
    let token: CancelToken = Arc::new(AtomicBool::new(false));
    let b = backend_cancelled_by(&fx, &token);
    let opts = cancel_at(&b, token, "registered");
    let req = fx.branch("left", "left-branch");
    let err = b.create(&req, &opts).unwrap_err();
    assert!(matches!(err, BackendError::Busy), "{err:?}");
    assert!(!fx.listed().contains(&req.worktree_path));
    assert!(!req.worktree_path.exists());
    assert_eq!(fs::read_dir(fx.ops_dir()).map_or(0, Iterator::count), 0);
    assert_eq!(
        fx.g(&fx.main, &["rev-parse", "left-branch"]),
        fx.commit.as_str()
    );
}

#[test]
fn a_cancel_after_git_registered_a_worktree_someone_wrote_into_still_needs_recovery() {
    // The other direction: something that is not Tadpole's is in the new
    // directory, so nothing proves it may go. The attempt stays visible with
    // its record, guarded. A fix that always took the worktree back would
    // delete it; one that always abandoned would lose a registered worktree's
    // record.
    let fx = Fx::new("cancel-register-kept");
    let token: CancelToken = Arc::new(AtomicBool::new(false));
    let b = backend_cancelled_by(&fx, &token);
    let t = Arc::clone(&token);
    let theirs = fx.wt("left").join("theirs.txt");
    let t_file = theirs.clone();
    b.set_step_hook(Box::new(move |step| {
        if step == "registered" {
            fs::write(&t_file, b"not Tadpole's\n").unwrap();
            t.store(true, Ordering::SeqCst);
        }
    }));
    let req = fx.branch("left", "left-branch");
    let opts = CreateOptions {
        cancel: Some(token),
        ..CreateOptions::default()
    };
    let err = b.create(&req, &opts).unwrap_err();
    let BackendError::NeedsRecovery { op_id } = err else {
        panic!("expected NeedsRecovery, got {err:?}");
    };
    assert!(fx.listed().contains(&req.worktree_path));
    assert_eq!(fs::read(&theirs).unwrap(), b"not Tadpole's\n");
    assert_eq!(fs::read_dir(fx.ops_dir()).map_or(0, Iterator::count), 1);
    let entries = b.journal(&fx.repo_id()).unwrap().entries().unwrap();
    let last = entries.iter().rfind(|e| e.op_id == op_id).unwrap();
    assert_eq!(
        (last.step.as_str(), last.state),
        ("register", JournalState::Intent)
    );
    assert_guarded(&fx, &req.worktree_path, "kept");
}

#[test]
fn a_refresh_never_replaces_an_index_whose_lock_someone_else_took() {
    // #629: the refresh replaces the index only while the lock is still the
    // operation's. Someone removed it and another Git holds it now: that Git
    // may be writing the index, so it is left alone and the creation stops.
    let fx = Fx::new("lock-taken");
    let b = fx.backend();
    let admin = fx.common_dir().join("worktrees/taken");
    let a = admin.clone();
    b.set_step_hook(Box::new(move |step| {
        if step == "refresh" {
            fs::write(a.join("index.lock"), b"another git").unwrap();
        }
    }));
    let req = fx.detached("taken");
    let err = b.create(&req, &CreateOptions::default()).unwrap_err();
    let BackendError::NeedsRecovery { op_id } = err else {
        panic!("expected NeedsRecovery, got {err:?}");
    };
    let cause = b.failure_cause(&fx.repo_id(), &op_id).unwrap();
    assert!(cause.contains("no longer Tadpole's"), "{cause}");
    assert_eq!(fs::read(admin.join("index.lock")).unwrap(), b"another git");
    let private: Vec<_> = fs::read_dir(&admin)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("index.tadpole-"))
        .collect();
    assert!(private.is_empty(), "{private:?}");
}

#[test]
fn a_registration_git_reports_as_failed_is_kept_guarded() {
    // #629: Git registered the worktree, then reported a failure (here a
    // stand-in that runs the real `worktree add` and exits 1), so the index lock
    // was never taken in `register`. The worktree is kept for recovery, and
    // guarded like any other half-made one.
    let fx = Fx::new("register-failed");
    let wrapper = fx.root.join("git-wrapper.sh");
    fs::write(
        &wrapper,
        "#!/bin/sh\nif [ \"$1\" = worktree ] && [ \"$2\" = add ]; then\n\
         /usr/bin/git \"$@\" || exit $?\n  exit 1\nfi\nexec /usr/bin/git \"$@\"\n",
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    let git = fx.git().program(&wrapper);
    let b = CloneBackend::new(Arc::new(PathRepoResolver::with_git(fx.git()))).with_git(git);
    let req = fx.branch("failed", "failed-branch");
    let err = b.create(&req, &CreateOptions::default()).unwrap_err();
    assert!(matches!(err, BackendError::NeedsRecovery { .. }), "{err:?}");
    assert_eq!(fs::read_dir(fx.ops_dir()).map_or(0, Iterator::count), 1);
    assert_guarded(&fx, &req.worktree_path, "failed");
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

/// Rewrites `path` as a sparse file: a hole, then data in the middle.
fn make_sparse(path: &Path) {
    use std::io::{Seek, SeekFrom, Write};
    // A fresh inode (the view's file is a clone), and a size big enough that
    // the volume keeps a real hole, as in the E24 inventory test.
    let size = 256 * 1024 * 1024;
    let _ = fs::remove_file(path);
    let f = fs::File::create(path).unwrap();
    f.set_len(size).unwrap();
    let mut f = fs::OpenOptions::new().write(true).open(path).unwrap();
    f.seek(SeekFrom::Start(size / 2)).unwrap();
    f.write_all(&noise(7, 4096)).unwrap();
    f.sync_all().unwrap();
}

#[test]
fn a_sparse_tracked_file_is_unmeasurable_and_in_no_other_number() {
    let fx = Fx::new("unmeasurable");
    let b = fx.backend();
    let v = created(
        b.create(&fx.detached("u"), &CreateOptions::default())
            .unwrap(),
    );
    let before = b.inspect(&v).unwrap();
    let a_txt = v.path.join("src/a.txt");
    assert!(
        crate::clone::backend::extents(&a_txt).is_some(),
        "the fixture file starts out measurable"
    );
    make_sparse(&a_txt);
    assert!(
        crate::clone::backend::extents(&a_txt).is_none(),
        "a sparse file has no trustworthy extents"
    );

    let after = b.inspect(&v).unwrap();
    assert_eq!(after.coverage, Coverage::Managed);
    assert_eq!(
        after.unmeasurable.files,
        before.unmeasurable.files + 1,
        "{before:?} -> {after:?}"
    );
    assert!(
        after.unmeasurable.allocated_upper_bound_bytes
            >= before.unmeasurable.allocated_upper_bound_bytes + 4096,
        "the upper bound counts the allocated blocks: {after:?}"
    );
    // The sparse file's bytes are in no other number. It was fully shared
    // before, so shared drops by its old size and private does not move.
    assert_eq!(after.private_bytes, before.private_bytes, "{after:?}");
    assert!(
        after.shared_bytes + 70_000 <= before.shared_bytes + 4096,
        "{before:?} -> {after:?}"
    );
    // Reclaim never counts it either.
    let est = b.estimate_reclaim(&v).unwrap();
    assert_eq!(est.reclaimable_bytes, after.private_bytes);
    assert_eq!(est.unmeasurable, after.unmeasurable);
}

#[test]
fn a_hard_linked_unmeasurable_file_counts_once() {
    let fx = Fx::new("unmeasurable-links");
    let b = fx.backend();
    let v = created(
        b.create(&fx.detached("h"), &CreateOptions::default())
            .unwrap(),
    );
    let before = b.inspect(&v).unwrap();
    let (a_txt, b_txt) = (v.path.join("src/a.txt"), v.path.join("src/b.txt"));
    let was_unmeasurable = |p: &Path| u64::from(crate::clone::backend::extents(p).is_none());
    let replaced = was_unmeasurable(&a_txt) + was_unmeasurable(&b_txt);
    make_sparse(&a_txt);
    fs::remove_file(&b_txt).unwrap();
    fs::hard_link(&a_txt, &b_txt).unwrap();
    let after = b.inspect(&v).unwrap();
    assert_eq!(
        after.unmeasurable.files,
        before.unmeasurable.files - replaced + 1,
        "two names of one inode are one file: {before:?} -> {after:?}"
    );
}

#[test]
fn zero_length_files_are_not_in_the_unmeasurable_slot() {
    let fx = Fx::new("unmeasurable-empty");
    let b = fx.backend();
    let v = created(
        b.create(&fx.detached("z"), &CreateOptions::default())
            .unwrap(),
    );
    let before = b.inspect(&v).unwrap();
    // `empty.txt` is tracked and zero-length. Emptying a second file moves it
    // out of every number, and out of the slot too.
    assert_eq!(fs::metadata(v.path.join("empty.txt")).unwrap().len(), 0);
    fs::write(v.path.join("src/b.txt"), b"").unwrap();
    let after = b.inspect(&v).unwrap();
    assert!(
        after.unmeasurable.files <= before.unmeasurable.files,
        "{before:?} -> {after:?}"
    );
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

/// #512 F7: `release` journals an `Intent` and then removes the managed marker. When
/// the HEAD check failed after that, the marker was gone and the Intent was never
/// closed, so `recover` reported the operation as needing attention forever. HEAD is
/// checked first now: on doubt the worktree stays managed and the Intent is closed.
#[test]
fn a_release_whose_head_is_unreadable_stays_managed_and_closes_its_intent() {
    let fx = Fx::new("release-head");
    let b = fx.backend();
    let v = created(
        b.create(&fx.branch("rel", "rel-branch"), &CreateOptions::default())
            .unwrap(),
    );
    // Leave HEAD naming a missing branch. Git refuses `branch -D` for a branch a
    // worktree has checked out, so delete the ref underneath it.
    fx.g(&fx.main, &["update-ref", "-d", "refs/heads/rel-branch"]);
    assert_eq!(fx.git().rev_parse(&v.path, "HEAD").unwrap(), None);

    assert!(matches!(b.release(&v), Err(BackendError::Internal(_))));
    // Fail closed: the release did not happen, so the worktree is still managed.
    assert_eq!(b.inspect(&v).unwrap().coverage, Coverage::Managed);
    let text = fx.journal_text();
    assert!(
        text.lines().last().unwrap().ends_with("\trelease\tundone"),
        "{text}"
    );
    let report = b.recover(&b.journal(&fx.repo_id()).unwrap()).unwrap();
    assert!(report.needs_attention.is_empty(), "{report:?}");
    assert_eq!(report.rolled_back.len(), 1, "{report:?}");
    let settled = b.recover_repo(&fx.repo_id()).unwrap();
    assert!(settled.handled.is_empty(), "{settled:?}");

    // Once HEAD can be read again, the same release completes.
    fx.g(
        &fx.main,
        &["update-ref", "refs/heads/rel-branch", fx.commit.as_str()],
    );
    assert!(b.release(&v).is_ok());
}

/// #512 F7 review: `remove_marker` is not atomic. When it takes the current marker away
/// and then fails on the legacy one, management is gone or unknown, so the operation must
/// keep needing attention instead of being closed as undone.
#[test]
fn a_release_that_partly_removed_the_markers_keeps_needing_attention() {
    let fx = Fx::new("release-partial-marker");
    let b = fx.backend();
    let v = created(
        b.create(&fx.branch("rel", "rel-branch"), &CreateOptions::default())
            .unwrap(),
    );
    let admin = admin_dir(&v.path, &fx.common_dir()).unwrap();
    // A directory at the legacy marker path makes the second unlink fail after the
    // current marker is already gone.
    fs::create_dir_all(admin.join(LEGACY_MARKER)).unwrap();

    assert!(matches!(b.release(&v), Err(BackendError::Io { .. })));
    // No managed marker remains, so the view is no longer ours and release cannot be
    // retried. Only the open Intent keeps the partial release visible.
    assert!(matches!(
        b.inspect(&v),
        Err(BackendError::ViewNotFound { .. })
    ));
    let text = fx.journal_text();
    assert!(!text.contains("\trelease\tundone"), "{text}");
    let report = b.recover(&b.journal(&fx.repo_id()).unwrap()).unwrap();
    assert_eq!(report.needs_attention.len(), 1, "{report:?}");
    assert!(report.rolled_back.is_empty(), "{report:?}");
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
fn reshare_candidates_are_real_files_and_reshare_is_retired() {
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
    // Re-share is retired (archive/reshare-lane-2026-12-09): a stale or a fresh
    // expectation both get the same answer, and neither is ever `Shared`.
    let declined = ReshareOutcome::Skipped {
        reason: SkipReason::Unsupported,
    };
    assert_eq!(b.reshare(c, &stale).unwrap(), declined);
    assert_eq!(b.reshare(c, &c.observed).unwrap(), declined);
    // A view this backend never created is still refused by name.
    let ghost = Candidate {
        view: fx.view("never-created"),
        ..c.clone()
    };
    assert!(matches!(
        b.reshare(&ghost, &c.observed),
        Err(BackendError::ViewNotFound { .. })
    ));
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

// ---------------------------------------------------------------------------
// E21: journal durability, torn tails, kills and restarts
// ---------------------------------------------------------------------------

use crate::clone::journal::{self, read_op_record, scan_op_records, RecordState};
use std::os::unix::process::ExitStatusExt;

const CHILD_ENV: &str = "TREEPOOL_E21_CHILD";
const STEPS: [&str; 6] = ["register", "stage", "publish", "fill", "refresh", "finish"];

impl Fx {
    /// The fixture `Fx::new` built, seen from another process.
    pub(crate) fn reopen(root: &Path) -> Fx {
        let root = root.canonicalize().unwrap();
        let (home, main) = (root.join("home"), root.join("main"));
        let commit = CommitId::new(raw(&home, &main, &["rev-parse", "HEAD"]));
        Fx {
            _tmp: None,
            root,
            home,
            main,
            commit,
        }
    }

    pub(crate) fn view(&self, name: &str) -> ViewHandle {
        ViewHandle {
            backend: self.backend().id(),
            repo: self.repo_id(),
            path: self.wt(name),
        }
    }

    fn ops_dir(&self) -> PathBuf {
        self.common_dir().join("tadpole/ops")
    }

    fn journal_path(&self) -> PathBuf {
        self.common_dir().join("tadpole/journal.log")
    }
}

/// Runs in a child process: creates a worktree and kills itself with SIGKILL
/// right after the named step's `Intent` (`inside`) or `Done` (`between`).
/// Does nothing unless the parent test asks for it through `CHILD_ENV`.
#[test]
fn e21_child_create() {
    let Ok(spec) = std::env::var(CHILD_ENV) else {
        return;
    };
    let parts: Vec<&str> = spec.split(';').collect();
    let fx = Fx::reopen(Path::new(parts[0]));
    let (name, step, when) = (parts[1], parts[2].to_owned(), parts[3]);
    let mode = match parts.get(4) {
        Some(&"hidden") => Publication::Hidden,
        _ => Publication::InPlace,
    };
    let b = fx.backend().with_publication(mode);
    let die = move |s: &str| {
        if s == step {
            // SAFETY: killing our own process.
            unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
            // The signal may be delivered to another thread: do not run on.
            loop {
                std::thread::park();
            }
        }
    };
    match when {
        "inside" => b.set_step_hook(Box::new(move |s| die(s))),
        "between" => b.set_done_hook(Box::new(move |s| die(s))),
        _ => {}
    }
    let out = b.create(&fx.detached(name), &CreateOptions::default());
    std::process::exit(
        if when == "none" && matches!(out, Ok(CreateOutcome::Created(_))) {
            0
        } else {
            3
        },
    );
}

/// Runs the child and returns how it ended.
fn run_child_in(
    fx: &Fx,
    name: &str,
    step: &str,
    when: &str,
    mode: Publication,
) -> std::process::ExitStatus {
    let mode = match mode {
        Publication::InPlace => "in-place",
        Publication::Hidden => "hidden",
    };
    Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "clone::backend::tests::e21_child_create",
            "--test-threads=1",
            "--nocapture",
        ])
        .env(
            CHILD_ENV,
            format!("{};{name};{step};{when};{mode}", fx.root.display()),
        )
        .output()
        .expect("spawn child")
        .status
}

fn killed(fx: &Fx, name: &str, step: &str, when: &str) {
    killed_in(fx, name, step, when, Publication::InPlace);
}

fn killed_in(fx: &Fx, name: &str, step: &str, when: &str, mode: Publication) {
    let st = run_child_in(fx, name, step, when, mode);
    assert_eq!(
        st.signal(),
        Some(libc::SIGKILL),
        "{step}/{when}: child must die by SIGKILL, got {st:?}"
    );
}

fn check_interrupted_creation(
    b: &CloneBackend,
    j: &FileJournal,
    step: &str,
    when: &str,
    tag: &str,
) -> (OpId, bool, RecoveryReport) {
    let entries = j.entries().unwrap();
    let last = entries.last().unwrap();
    assert_eq!(last.step, step, "{tag}");
    let want = if when == "inside" {
        JournalState::Intent
    } else {
        JournalState::Done
    };
    assert_eq!(last.state, want, "{tag}");
    let op = last.op_id.clone();

    let finished = step == "finish" && when == "between";
    let report = b.recover(j).unwrap();
    if finished {
        assert_eq!(report.completed, vec![op.clone()], "{tag}");
    } else {
        assert_eq!(
            report.needs_attention,
            vec![op.clone()],
            "{tag}: {report:?}"
        );
        assert!(report.completed.is_empty(), "{tag}: {report:?}");
    }
    (op, finished, report)
}

// A retry never re-runs add. Only a creation that never registered may proceed.
fn check_retry(fx: &Fx, b: &CloneBackend, step: &str, when: &str, tag: &str) {
    let retry = b.create(&fx.detached("killed"), &CreateOptions::default());
    if (step, when) == ("register", "inside") {
        created(retry.unwrap());
    } else {
        assert!(
            matches!(retry, Err(BackendError::PathExists { .. })),
            "{tag}: {retry:?}"
        );
    }
}

#[test]
fn a_process_killed_between_or_inside_any_step_is_never_reported_complete() {
    for step in STEPS {
        for when in ["inside", "between"] {
            let tag = format!("{step}/{when}");
            let fx = Fx::new("kill");
            killed(&fx, "killed", step, when);

            // A restarted process reads what the dead one left.
            let b = fx.backend();
            let j = b.journal(&fx.repo_id()).unwrap();
            let (op, finished, report) = check_interrupted_creation(&b, &j, step, when, &tag);
            if finished {
                assert!(report.needs_attention.is_empty(), "{tag}");
            }
            assert_eq!(report, b.recover(&j).unwrap(), "{tag}: idempotent");

            // What the view says.
            let path = fx.wt("killed");
            let view = fx.view("killed");
            if (step, when) == ("register", "inside") {
                assert!(
                    !fx.listed().contains(&path),
                    "{tag}: nothing registered yet"
                );
            } else if finished {
                assert_eq!(
                    b.inspect(&view).unwrap().coverage,
                    Coverage::Managed,
                    "{tag}"
                );
            } else {
                assert_eq!(
                    b.inspect(&view).unwrap().coverage,
                    Coverage::Pending {
                        reason: PendingReason::OperationInProgress
                    },
                    "{tag}"
                );
            }
            if (step, when) == ("register", "between") {
                // Registered and empty: `register Done`, no `stage Intent`.
                let names: Vec<_> = fs::read_dir(&path)
                    .unwrap()
                    .map(|e| e.unwrap().file_name())
                    .collect();
                assert_eq!(names, vec![std::ffi::OsString::from(".git")], "{tag}");
            }

            // The op record is named by the journal's op id and lists the files.
            let record = fx.ops_dir().join(op.as_str());
            if finished {
                assert!(!record.exists(), "{tag}");
            } else {
                let RecordState::Known(r) = read_op_record(&record) else {
                    panic!("{tag}: op record unreadable");
                };
                assert_eq!(r.kind, "create", "{tag}");
                assert_eq!(canon(&r.worktree), canon(&path), "{tag}");
                for f in ["README", "src/a.txt", "sp ace/f g.txt"] {
                    assert!(r.files.contains(&PathBuf::from(f)), "{tag}: {f} not listed");
                }
            }

            check_retry(&fx, &b, step, when, &tag);
        }
    }
}

#[test]
fn two_restarts_leave_every_unfinished_creation_visible_and_replayable() {
    let fx = Fx::new("restarts");
    // Process 1 dies inside `publish`.
    killed(&fx, "one", "publish", "inside");
    // The crash also cut the last journal line.
    let mut text = fs::read(fx.journal_path()).unwrap();
    text.extend_from_slice(b"torn-op\tsta");
    fs::write(fx.journal_path(), &text).unwrap();

    // Restart 1: the creation is visible, a retry is refused, a second process
    // starts another creation and dies between steps.
    let b1 = fx.backend();
    let j1 = b1.journal(&fx.repo_id()).unwrap();
    assert_eq!(b1.recover(&j1).unwrap().needs_attention.len(), 1);
    assert!(matches!(
        b1.create(&fx.detached("one"), &CreateOptions::default()),
        Err(BackendError::PathExists { .. })
    ));
    killed(&fx, "two", "stage", "between");

    // Restart 2: a third creation completes in this process.
    let b2 = fx.backend();
    let three = created(
        b2.create(&fx.detached("three"), &CreateOptions::default())
            .unwrap(),
    );
    let j2 = b2.journal(&fx.repo_id()).unwrap();
    let report = b2.recover(&j2).unwrap();
    assert_eq!(report.completed.len(), 1, "{report:?}");
    assert_eq!(report.needs_attention.len(), 2, "{report:?}");
    assert!(report.rolled_back.is_empty(), "{report:?}");
    assert_eq!(report, b2.recover(&j2).unwrap());
    assert_eq!(fx.g(&three.path, &["status", "--porcelain=v1"]), "");
    // The torn bytes did not survive the next append.
    let text = fs::read_to_string(fx.journal_path()).unwrap();
    assert!(!text.contains("torn-op"), "{text}");
    assert!(text.ends_with('\n'));
    for v in ["one", "two"] {
        assert_eq!(
            b2.inspect(&fx.view(v)).unwrap().coverage,
            Coverage::Pending {
                reason: PendingReason::OperationInProgress
            },
            "{v}"
        );
    }
}

#[test]
fn an_unparsable_operation_record_is_surfaced_as_unknown_never_dropped() {
    let fx = Fx::new("badrecord");
    let b = fx.backend();
    let ok = created(
        b.create(&fx.detached("ok"), &CreateOptions::default())
            .unwrap(),
    );
    killed(&fx, "half", "stage", "inside");
    let half_op = {
        let entries = b.journal(&fx.repo_id()).unwrap().entries().unwrap();
        entries.last().unwrap().op_id.clone()
    };
    // The half-built worktree's record is destroyed, and a second record has no
    // journal entries at all.
    fs::write(fx.ops_dir().join(half_op.as_str()), b"\xff\xfegarbage").unwrap();
    fs::write(fx.ops_dir().join("ghost-op"), b"").unwrap();

    let scan = scan_op_records(&fx.common_dir());
    for id in [half_op.as_str(), "ghost-op"] {
        let found = scan.records.iter().find(|(o, _)| o.as_str() == id);
        assert!(
            matches!(found, Some((_, RecordState::Unknown))),
            "{id}: {found:?}"
        );
    }
    assert!(scan.has_unknown());

    // Recovery names both and does not call either complete.
    let j = b.journal(&fx.repo_id()).unwrap();
    let report = b.recover(&j).unwrap();
    let ghost = OpId::new("ghost-op");
    assert!(report.needs_attention.contains(&half_op), "{report:?}");
    assert!(report.needs_attention.contains(&ghost), "{report:?}");
    assert_eq!(report.completed.len(), 1, "{report:?}");

    // The half-built worktree still reads as pending, not as unknown to us.
    assert_eq!(
        b.inspect(&fx.view("half")).unwrap().coverage,
        Coverage::Pending {
            reason: PendingReason::OperationInProgress
        }
    );
    // And it is not chosen as a clone source; the main checkout and the finished
    // view still are.
    let listed = fx.git().worktree_list(&fx.main).unwrap();
    let dev = fs::metadata(&fx.main).unwrap().dev();
    let ranked = rank_sources(&listed, &fx.commit, &scan, &fx.common_dir(), dev);
    assert!(!ranked.contains(&fx.wt("half")), "{ranked:?}");
    assert!(ranked.contains(&fx.main), "{ranked:?}");
    assert!(ranked.contains(&ok.path), "{ranked:?}");
}

#[test]
fn recover_never_calls_a_step_done_without_a_next_intent_complete() {
    let fx = Fx::new("classify");
    let b = fx.backend();
    let path = fx.root.join("c.log");
    let j = FileJournal::at(path.clone());
    let put = |op: &str, step: &str, state| j.append(&OpId::new(op), step, state).unwrap();
    use JournalState::{Done, Intent, Undone};
    // Creation: registered, nothing else.
    put("reg-only", "register", Intent);
    put("reg-only", "register", Done);
    // Creation: every step but the last announced.
    for s in ["register", "stage", "publish", "fill", "refresh"] {
        put("no-finish", s, Intent);
        put("no-finish", s, Done);
    }
    // Creation: whole.
    for s in STEPS {
        put("whole", s, Intent);
        put("whole", s, Done);
    }
    // Rolled back.
    put("undone", "register", Intent);
    put("undone", "register", Undone);
    // Re-share: swapped, never verified; and verified.
    put("swapped", "swap", Intent);
    put("swapped", "swap", Done);
    for s in ["swap", "verify"] {
        put("verified", s, Intent);
        put("verified", s, Done);
    }
    // Release.
    put("rel", "release", Intent);
    put("rel", "release", Done);
    let r = b.recover(&j).unwrap();
    let ids = |v: &Vec<OpId>| v.iter().map(|o| o.as_str().to_owned()).collect::<Vec<_>>();
    assert_eq!(ids(&r.completed), ["whole", "verified", "rel"]);
    assert_eq!(ids(&r.rolled_back), ["undone"]);
    assert_eq!(
        ids(&r.needs_attention),
        ["reg-only", "no-finish", "swapped"]
    );
}

#[test]
fn a_torn_tail_is_ignored_even_if_it_parses_and_never_hides_earlier_entries() {
    let fx = Fx::new("torn2");
    let path = fx.root.join("t.log");
    // The newline never reached the disk: the entry was never acknowledged.
    fs::write(&path, "op1\tregister\tintent\nop1\tregister\tdone").unwrap();
    let j = FileJournal::at(path.clone());
    assert_eq!(j.entries().unwrap().len(), 1);
    j.append(&OpId::new("op2"), "register", JournalState::Intent)
        .unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "op1\tregister\tintent\nop2\tregister\tintent\n"
    );
    // A torn tail of arbitrary bytes is ignored too.
    let mut text = fs::read(&path).unwrap();
    text.extend_from_slice(b"op3\t\xff\xfe");
    fs::write(&path, text).unwrap();
    assert_eq!(j.entries().unwrap().len(), 2);
    j.append(&OpId::new("op3"), "register", JournalState::Intent)
        .unwrap();
    assert_eq!(j.entries().unwrap().len(), 3);
}

#[test]
fn damage_in_the_middle_is_rejected_including_bytes_that_are_not_utf8() {
    let fx = Fx::new("damage");
    let path = fx.root.join("d.log");
    let j = FileJournal::at(path.clone());
    // A line whose id has a stray byte must not be read as a different id.
    fs::write(&path, b"op\xff1\tregister\tintent\nop2\tregister\tintent\n").unwrap();
    assert!(matches!(j.entries(), Err(BackendError::Journal(_))));
    // Appending does not paper over it.
    j.append(&OpId::new("op3"), "register", JournalState::Intent)
        .unwrap();
    assert!(matches!(j.entries(), Err(BackendError::Journal(_))));
}

#[test]
fn a_full_volume_on_append_is_reported_and_leaves_the_journal_whole() {
    let fx = Fx::new("enospc");
    let path = fx.root.join("f.log");
    let j = FileJournal::at(path.clone());
    let op = OpId::new("op1");
    j.append(&op, "register", JournalState::Intent).unwrap();
    // The volume takes 7 bytes of the next entry and then fills up.
    journal::seam::fail_append(0, 7);
    let err = j.append(&op, "register", JournalState::Done).unwrap_err();
    assert_eq!(err, BackendError::NoSpace);
    assert_eq!(j.entries().unwrap().len(), 1, "the failed entry is absent");
    assert!(
        fs::read(&path).unwrap().ends_with(b"\n"),
        "the failed append removes its own partial line"
    );
    // Space returns: the journal continues, one whole line per entry.
    j.append(&op, "register", JournalState::Done).unwrap();
    assert_eq!(j.entries().unwrap().len(), 2);
    assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 2);
}

#[test]
fn a_really_full_volume_fails_the_append_cleanly() {
    let Some(vol) = volume_or_skip("a_really_full_volume_fails_the_append_cleanly", 8) else {
        return;
    };
    let path = vol.mount_path().join("journal.log");
    let j = FileJournal::at(path.clone());
    let op = OpId::new("op-full");
    j.append(&op, "register", JournalState::Intent).unwrap();
    // Fill the volume down to the last byte: large chunks first, then small.
    let mut filler = Vec::new();
    for (size, tag) in [(64 * 1024, "a"), (4096, "b"), (512, "c"), (1, "d")] {
        let chunk = noise(3, size);
        for i in 0..100_000 {
            let p = vol.mount_path().join(format!("filler-{tag}-{i}"));
            if fs::write(&p, &chunk).is_err() {
                let _ = fs::remove_file(&p);
                break;
            }
            filler.push(p);
        }
    }
    let mut failed = None;
    for i in 0..4000 {
        match j.append(&op, &format!("s{i}"), JournalState::Intent) {
            Ok(()) => {}
            Err(e) => {
                failed = Some((i, e));
                break;
            }
        }
    }
    let (n, err) = failed.expect("a full volume must fail an append");
    assert_eq!(err, BackendError::NoSpace, "after {n} appends");
    assert_eq!(j.entries().unwrap().len(), n + 1);
    assert!(fs::read(&path).unwrap().ends_with(b"\n"));
    for p in filler {
        fs::remove_file(p).unwrap();
    }
    j.append(&op, "after", JournalState::Done).unwrap();
    assert_eq!(j.entries().unwrap().len(), n + 2);
}

#[test]
fn every_creation_entry_record_and_marker_is_synced() {
    let fx = Fx::new("sync");
    let b = fx.backend();
    journal::seam::take_syncs();
    created(
        b.create(&fx.detached("a"), &CreateOptions::default())
            .unwrap(),
    );
    let syncs = journal::seam::take_syncs();
    let count = |k: &str| syncs.iter().filter(|s| **s == k).count();
    let lines = fx.journal_text().lines().count();
    assert_eq!(lines, 12);
    assert_eq!(
        count("journal"),
        lines,
        "one sync per journal entry: {syncs:?}"
    );
    assert_eq!(
        count("journal-dir"),
        1,
        "the new journal file's name: {syncs:?}"
    );
    assert_eq!(count("op-record"), 1, "{syncs:?}");
    assert!(
        count("ops-dir") >= 2,
        "record created and removed: {syncs:?}"
    );
    assert_eq!(count("marker"), 1, "{syncs:?}");
    // A second creation appends to the existing file.
    created(
        b.create(&fx.detached("b"), &CreateOptions::default())
            .unwrap(),
    );
    let syncs = journal::seam::take_syncs();
    assert_eq!(syncs.iter().filter(|s| **s == "journal-dir").count(), 0);
    assert_eq!(syncs.iter().filter(|s| **s == "journal").count(), 12);
}

#[test]
fn a_journal_failure_before_registration_leaves_nothing_behind() {
    let fx = Fx::new("jfail0");
    let b = fx.backend();
    let req = fx.detached("x");
    journal::seam::fail_append(0, 0);
    assert_eq!(
        b.create(&req, &CreateOptions::default()).unwrap_err(),
        BackendError::NoSpace
    );
    assert!(!fx.listed().contains(&req.worktree_path));
    let records: Vec<_> = fs::read_dir(fx.ops_dir())
        .map(|rd| rd.map(|e| e.unwrap().file_name()).collect())
        .unwrap_or_default();
    assert!(records.is_empty(), "op record leaked: {records:?}");
    // The retry works.
    created(b.create(&req, &CreateOptions::default()).unwrap());
}

#[test]
fn a_journal_failure_after_registration_keeps_a_pending_worktree_that_recover_flags() {
    let fx = Fx::new("jfail2");
    let b = fx.backend();
    let req = fx.detached("y");
    // Appends: register Intent, register Done, then `stage Intent` fails.
    journal::seam::fail_append(2, 5);
    assert_eq!(
        b.create(&req, &CreateOptions::default()).unwrap_err(),
        BackendError::NoSpace
    );
    assert!(fx.listed().contains(&req.worktree_path));
    let j = b.journal(&fx.repo_id()).unwrap();
    let entries = j.entries().unwrap();
    assert_eq!(entries.last().unwrap().step, "register");
    assert_eq!(entries.last().unwrap().state, JournalState::Done);
    let report = b.recover(&j).unwrap();
    assert_eq!(report.needs_attention.len(), 1, "{report:?}");
    assert!(report.completed.is_empty(), "{report:?}");
    assert_eq!(
        b.inspect(&fx.view("y")).unwrap().coverage,
        Coverage::Pending {
            reason: PendingReason::OperationInProgress
        }
    );
}

#[test]
fn a_full_volume_on_the_last_journal_append_still_reports_the_complete_worktree() {
    // #509: the tree is complete and marked managed before `finish` is journaled
    // `Done`. A full volume on that last append must not turn it into a failure
    // that calls the tree "unfinished".
    let fx = Fx::new("jfail-finish");
    let b = fx.backend();
    let req = fx.detached("z");
    b.set_step_hook(Box::new(|s| {
        if s == "finish" {
            // The next append is `finish Done`: a few bytes, then ENOSPC.
            journal::seam::fail_append(0, 3);
        }
    }));
    let v = created(b.create(&req, &CreateOptions::default()).unwrap());
    assert_eq!(b.inspect(&v).unwrap().coverage, Coverage::Managed);
    assert_same_as_plain_git(&fx, &v.path);
    assert_eq!(
        fs::read_dir(fx.ops_dir()).map_or(0, Iterator::count),
        0,
        "the record goes with the marker in place"
    );
    // The journal line stays open until recovery closes it from the marker.
    let j = b.journal(&fx.repo_id()).unwrap();
    let op = j.entries().unwrap().last().unwrap().op_id.clone();
    assert_eq!(b.recover(&j).unwrap().needs_attention, vec![op.clone()]);
    let r = b.recover_repo(&fx.repo_id()).unwrap();
    assert_eq!(
        r.handled,
        vec![recovery::Handled {
            op_id: op.clone(),
            action: recovery::Action::Finished
        }]
    );
    assert_eq!(r.report.completed, vec![op]);
    assert!(b.recover_repo(&fx.repo_id()).unwrap().handled.is_empty());
    assert_eq!(b.inspect(&v).unwrap().coverage, Coverage::Managed);
}

#[test]
fn finish_writes_the_marker_then_closes_the_journal_then_removes_the_record() {
    // #511: recovery closes a creation whose record is gone only when the marker
    // proves it. That holds only if `finish` never removes the record before the
    // marker is durable and the journal says `Done`.
    let fx = Fx::new("finish-order");
    let b = fx.backend();
    journal::seam::take_syncs();
    created(
        b.create(&fx.detached("a"), &CreateOptions::default())
            .unwrap(),
    );
    let syncs = journal::seam::take_syncs();
    let marker = syncs.iter().position(|s| *s == "marker").unwrap();
    assert_eq!(
        syncs[marker..],
        ["marker", "marker-dir", "journal", "ops-dir"],
        "{syncs:?}"
    );
}

#[test]
fn a_full_volume_on_the_creation_record_creates_nothing() {
    let fx = Fx::new("create-record-enospc");
    let b = fx.backend();
    let req = fx.detached("v");
    // The creation's own record is the first op-record write.
    journal::seam::fail_record_write(0);
    let err = b.create(&req, &CreateOptions::default()).unwrap_err();
    assert_eq!(err, BackendError::NoSpace);
    assert!(
        !req.worktree_path.exists(),
        "nothing was created at the path"
    );
    assert_eq!(fx.listed().len(), 1, "Git lists only the main worktree");
    assert_eq!(
        fs::read_dir(fx.ops_dir()).map_or(0, Iterator::count),
        0,
        "no record left behind"
    );
}

#[test]
fn the_journal_name_is_flushed_even_if_the_first_append_failed() {
    let fx = Fx::new("first-append");
    let path = fx.root.join("first.log");
    let j = FileJournal::at(path.clone());
    let op = OpId::new("op1");
    // The first-ever append creates the file, then the volume fills up.
    journal::seam::fail_append(0, 4);
    assert_eq!(
        j.append(&op, "register", JournalState::Intent).unwrap_err(),
        BackendError::NoSpace
    );
    assert!(path.exists(), "the failed append left the file behind");
    journal::seam::take_syncs();
    // The next append succeeds: it must flush the directory entry, because the
    // file was empty on entry, whoever created it.
    j.append(&op, "register", JournalState::Intent).unwrap();
    let syncs = journal::seam::take_syncs();
    assert!(syncs.contains(&"journal-dir"), "{syncs:?}");
    // Once the journal has content, appends no longer flush the directory.
    j.append(&op, "register", JournalState::Done).unwrap();
    assert!(!journal::seam::take_syncs().contains(&"journal-dir"));
}

// ---------------------------------------------------------------------------
// E20: an early writer is never overwritten; hidden creation (review focus 6)
// ---------------------------------------------------------------------------

const MODES: [Publication; 2] = [Publication::InPlace, Publication::Hidden];
const EARLY: &str = "EARLY WRITER\n";

impl Fx {
    pub(crate) fn backend_with(&self, mode: Publication) -> CloneBackend {
        self.backend().with_publication(mode)
    }

    /// The worktree under construction: the one Git lists besides the main one.
    fn building(&self) -> PathBuf {
        let all = self.listed();
        assert_eq!(all.len(), 2, "one worktree under construction: {all:?}");
        all.into_iter()
            .find(|p| canon(p) != canon(&self.main))
            .unwrap()
    }

    fn view_at(&self, path: &Path) -> ViewHandle {
        ViewHandle {
            backend: self.backend().id(),
            repo: self.repo_id(),
            path: path.to_path_buf(),
        }
    }
}

/// An editor's atomic save: a temporary sibling, then a rename over the name.
fn save_atomically(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let tmp = path.with_extension("editor-tmp");
    fs::write(&tmp, text).unwrap();
    fs::rename(&tmp, path).unwrap();
}

/// Runs `act` once, right after `step`'s `Intent`.
fn at_step(b: &CloneBackend, step: &'static str, act: impl Fn() + Send + Sync + 'static) {
    let fired = AtomicBool::new(false);
    b.set_step_hook(Box::new(move |s| {
        if s == step && !fired.swap(true, Ordering::SeqCst) {
            act();
        }
    }));
}

fn last_entry(b: &CloneBackend, fx: &Fx) -> (String, JournalState) {
    let e = b.journal(&fx.repo_id()).unwrap().entries().unwrap();
    let l = e.last().unwrap();
    (l.step.clone(), l.state)
}

#[test]
fn an_early_editor_save_is_never_overwritten() {
    // (step the writer acts after, file it saves, whether the source is edited
    // so that Git, not a clone, must write that file)
    let cases = [
        ("stage", "src/a.txt", false),
        ("publish", "src/a.txt", false),
        ("fill", "src/b.txt", true),
        ("stage", "README", false),
    ];
    for mode in MODES {
        for (step, file, edit_source) in cases {
            let tag = format!("{mode:?}/{step}/{file}");
            let fx = Fx::new("early-editor");
            if edit_source {
                fs::write(fx.main.join(file), b"locally edited, uncommitted\n").unwrap();
            }
            let b = fx.backend_with(mode);
            let (root, home, main) = (fx.root.clone(), fx.home.clone(), fx.main.clone());
            at_step(&b, step, move || {
                let building = Fx::reopen(&root).building();
                let _ = (&home, &main);
                save_atomically(&building.join(file), EARLY);
            });
            let req = fx.detached("early");
            let err = b.create(&req, &CreateOptions::default()).unwrap_err();
            assert!(
                matches!(err, BackendError::NeedsRecovery { .. }),
                "{tag}: {err:?}"
            );
            let building = fx.building();
            assert_eq!(
                fs::read_to_string(building.join(file)).unwrap(),
                EARLY,
                "{tag}: the early save must survive"
            );
            // Visible and recoverable, never finished.
            assert_eq!(
                last_entry(&b, &fx),
                ("fill".into(), JournalState::Intent),
                "{tag}"
            );
            assert_eq!(
                b.inspect(&fx.view_at(&building)).unwrap().coverage,
                Coverage::Pending {
                    reason: PendingReason::OperationInProgress
                },
                "{tag}"
            );
            // Everything else Git was to write is there; the source is untouched.
            assert_eq!(
                fs::read(building.join("sp ace/f g.txt")).unwrap(),
                b"spaced name\n",
                "{tag}"
            );
            if !edit_source {
                assert_eq!(fx.g(&fx.main, &["status", "--porcelain=v1"]), "", "{tag}");
            }
            match mode {
                Publication::InPlace => assert_eq!(building, req.worktree_path, "{tag}"),
                Publication::Hidden => assert!(!exists(&req.worktree_path), "{tag}: final name"),
            }
        }
    }
}

#[test]
fn an_early_editor_save_over_a_published_file_is_kept_as_an_edit() {
    // After publish the file is ours to hand over: a save then looks like any
    // edit of a new worktree. It must survive, and status must show it.
    for mode in MODES {
        let fx = Fx::new("early-edit-published");
        let b = fx.backend_with(mode);
        let root = fx.root.clone();
        at_step(&b, "fill", move || {
            save_atomically(&Fx::reopen(&root).building().join("src/a.txt"), EARLY);
        });
        let v = created(
            b.create(&fx.detached("edited"), &CreateOptions::default())
                .unwrap(),
        );
        assert_eq!(
            fs::read_to_string(v.path.join("src/a.txt")).unwrap(),
            EARLY,
            "{mode:?}"
        );
        assert_eq!(
            fx.g(&v.path, &["status", "--porcelain=v1"]),
            " M src/a.txt",
            "{mode:?}"
        );
    }
}

#[test]
fn an_early_staged_change_is_never_reset() {
    for mode in MODES {
        for step in ["stage", "publish", "fill"] {
            let tag = format!("{mode:?}/{step}");
            let fx = Fx::new("early-staged");
            let b = fx.backend_with(mode);
            let root = fx.root.clone();
            at_step(&b, step, move || {
                let f = Fx::reopen(&root);
                let building = f.building();
                fs::write(building.join("early.txt"), EARLY).unwrap();
                // Git refuses while the creation holds the index lock (#629);
                // a writer that removes it, as Git's message says, stages anyway.
                assert!(!git_ok(&f, &building, &["add", "early.txt"]));
                let admin = git_dir_of(&building).unwrap();
                fs::remove_file(admin.join("index.lock")).unwrap();
                f.g(&building, &["add", "early.txt"]);
            });
            let err = b
                .create(&fx.detached("staged"), &CreateOptions::default())
                .unwrap_err();
            assert!(
                matches!(err, BackendError::NeedsRecovery { .. }),
                "{tag}: {err:?}"
            );
            let building = fx.building();
            // The writer's index is still the writer's index.
            let staged = fx.g(&building, &["ls-files", "-s"]);
            assert_eq!(staged.lines().count(), 1, "{tag}: {staged}");
            assert!(staged.ends_with("early.txt"), "{tag}: {staged}");
            assert_eq!(
                fs::read_to_string(building.join("early.txt")).unwrap(),
                EARLY,
                "{tag}"
            );
            assert_eq!(
                last_entry(&b, &fx),
                ("fill".into(), JournalState::Intent),
                "{tag}"
            );
            // No private index left lying around.
            let admin = git_dir_of(&building).unwrap();
            let strays: Vec<_> = fs::read_dir(&admin)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with("index."))
                .collect();
            assert!(strays.is_empty(), "{tag}: {strays:?}");
        }
    }
}

#[test]
fn a_file_saved_where_a_directory_is_needed_is_preserved() {
    for mode in MODES {
        let fx = Fx::new("early-dirfile");
        let b = fx.backend_with(mode);
        let root = fx.root.clone();
        at_step(&b, "stage", move || {
            fs::write(Fx::reopen(&root).building().join("src"), EARLY).unwrap();
        });
        let err = b
            .create(&fx.detached("dirfile"), &CreateOptions::default())
            .unwrap_err();
        assert!(
            matches!(err, BackendError::NeedsRecovery { .. }),
            "{mode:?}: {err:?}"
        );
        assert_eq!(
            fs::read_to_string(fx.building().join("src")).unwrap(),
            EARLY,
            "{mode:?}"
        );
    }
}

#[test]
fn an_occupied_destination_fails_visibly_and_keeps_what_is_there() {
    for mode in MODES {
        let fx = Fx::new("occupied");
        let b = fx.backend_with(mode);
        let req = fx.detached("taken");
        fs::create_dir_all(&req.worktree_path).unwrap();
        fs::write(req.worktree_path.join("keep"), b"keep").unwrap();
        let err = b.create(&req, &CreateOptions::default()).unwrap_err();
        assert!(
            matches!(err, BackendError::PathExists { .. }),
            "{mode:?}: {err:?}"
        );
        assert_eq!(fs::read(req.worktree_path.join("keep")).unwrap(), b"keep");
        assert_eq!(fx.listed().len(), 1, "{mode:?}: nothing registered");
        assert_no_leftovers(&fx);
    }
}

#[test]
fn a_name_taken_during_a_hidden_build_is_never_replaced() {
    let fx = Fx::new("taken-late");
    let b = fx.backend_with(Publication::Hidden);
    let req = fx.detached("late");
    let wt = req.worktree_path.clone();
    at_step(&b, "stage", move || {
        fs::create_dir_all(&wt).unwrap();
        fs::write(wt.join("keep"), b"keep").unwrap();
    });
    let err = b.create(&req, &CreateOptions::default()).unwrap_err();
    assert!(matches!(err, BackendError::NeedsRecovery { .. }), "{err:?}");
    // The occupant is untouched and nothing was merged into it.
    assert_eq!(fs::read(req.worktree_path.join("keep")).unwrap(), b"keep");
    assert_eq!(fs::read_dir(&req.worktree_path).unwrap().count(), 1);
    // The finished build waits, complete and registered, under the operation's
    // name; the journal says the move was not done.
    let building = fx.building();
    assert!(building.starts_with(fx.root.join("wts")));
    assert_ne!(building, req.worktree_path);
    assert_eq!(fx.g(&building, &["status", "--porcelain=v1"]), "");
    assert_eq!(last_entry(&b, &fx), ("move".into(), JournalState::Intent));
}

#[test]
fn hidden_creation_keeps_the_final_name_unused_until_the_worktree_is_complete() {
    let fx = Fx::new("hidden-visible");
    let b = fx.backend_with(Publication::Hidden);
    let seen: Arc<std::sync::Mutex<Vec<(String, bool, bool)>>> = Arc::default();
    let req = fx.branch("visible", "vis-branch");
    let (wt, root) = (req.worktree_path.clone(), fx.root.clone());
    let record = {
        let seen = Arc::clone(&seen);
        move |tag: &str| {
            let listed = Fx::reopen(&root).listed();
            seen.lock()
                .unwrap()
                .push((tag.to_owned(), exists(&wt), listed.contains(&wt)));
        }
    };
    let rec2 = record.clone();
    b.set_step_hook(Box::new(move |s| record(&format!("{s}:intent"))));
    b.set_done_hook(Box::new(move |s| rec2(&format!("{s}:done"))));
    let v = created(b.create(&req, &CreateOptions::default()).unwrap());
    for (tag, on_disk, registered) in seen.lock().unwrap().iter() {
        let after_move = matches!(tag.as_str(), "move:done" | "finish:intent" | "finish:done");
        assert_eq!(*on_disk, after_move, "{tag}: final name on disk");
        assert_eq!(*registered, after_move, "{tag}: final name registered");
    }
    let steps: Vec<_> = fx.journal_text().lines().map(|l| l.to_owned()).collect();
    let pos = |needle: &str| steps.iter().position(|l| l.contains(needle)).unwrap();
    assert!(
        pos("refresh") < pos("move") && pos("move") < pos("finish"),
        "{steps:?}"
    );
    assert_eq!(fx.listed().len(), 2);
    assert_eq!(
        fx.g(&v.path, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "vis-branch"
    );
    assert_eq!(b.inspect(&v).unwrap().coverage, Coverage::Managed);
    assert_no_leftovers(&fx);
    // Git's admin directory carries the final name, not the operation's.
    let admin = git_dir_of(&v.path).unwrap();
    assert_eq!(admin.file_name().unwrap(), "visible");
    assert_same_as_plain_git(&fx, &v.path);
}

#[test]
fn a_process_killed_at_any_step_of_a_hidden_creation_leaves_a_recoverable_state() {
    let steps = [
        "register", "stage", "publish", "fill", "refresh", "move", "finish",
    ];
    for step in steps {
        for when in ["inside", "between"] {
            let tag = format!("hidden {step}/{when}");
            let fx = Fx::new("kill-hidden");
            killed_in(&fx, "killed", step, when, Publication::Hidden);
            let b = fx.backend_with(Publication::Hidden);
            let j = b.journal(&fx.repo_id()).unwrap();
            let (op, finished, _) = check_interrupted_creation(&b, &j, step, when, &tag);

            // Where the caller's name stands. It is taken only by a worktree that
            // is complete and registered under that very name.
            let final_path = fx.wt("killed");
            let moved = matches!((step, when), ("move", "between") | ("finish", _));
            assert_eq!(exists(&final_path), moved, "{tag}: final name");
            let listed = fx.listed();
            let registered_here = listed.contains(&final_path);
            assert_eq!(
                registered_here, moved,
                "{tag}: registration at the final name"
            );
            if (step, when) == ("register", "inside") {
                assert_eq!(listed.len(), 1, "{tag}: nothing registered yet");
            } else if !moved {
                // Registered under the operation's own directory, never half way.
                assert_eq!(listed.len(), 2, "{tag}");
                let hidden = fx.building();
                assert!(
                    hidden
                        .parent()
                        .and_then(Path::parent)
                        .and_then(|d| d.file_name())
                        .is_some_and(|n| n.to_string_lossy().starts_with(".tadpole-stage-")),
                    "{tag}: {hidden:?}"
                );
                assert_eq!(
                    b.inspect(&fx.view_at(&hidden)).unwrap().coverage,
                    Coverage::Pending {
                        reason: PendingReason::OperationInProgress
                    },
                    "{tag}"
                );
            }
            if moved {
                let cov = b.inspect(&fx.view_at(&final_path)).unwrap().coverage;
                if finished {
                    assert_eq!(cov, Coverage::Managed, "{tag}");
                } else {
                    assert_eq!(
                        cov,
                        Coverage::Pending {
                            reason: PendingReason::OperationInProgress
                        },
                        "{tag}"
                    );
                }
                assert_eq!(
                    fx.g(&final_path, &["status", "--porcelain=v1"]),
                    "",
                    "{tag}"
                );
            }

            // The record names the final path, the retry never re-runs add, and
            // the half-built tree is never a source for the next worktree.
            let record = fx.ops_dir().join(op.as_str());
            if finished {
                assert!(!record.exists(), "{tag}");
            } else {
                let RecordState::Known(r) = read_op_record(&record) else {
                    panic!("{tag}: op record unreadable");
                };
                assert_eq!(canon(&r.worktree), canon(&final_path), "{tag}");
                assert!(r.files.contains(&PathBuf::from("README")), "{tag}");
            }
            check_retry(&fx, &b, step, when, &tag);
            let next = created(
                b.create(&fx.detached("after"), &CreateOptions::default())
                    .unwrap(),
            );
            assert_eq!(fx.g(&next.path, &["status", "--porcelain=v1"]), "", "{tag}");
            assert_eq!(fx.g(&fx.main, &["status", "--porcelain=v1"]), "", "{tag}");
        }
    }
}

#[test]
fn the_early_writer_trace_parses_and_both_modes_equal_plain_git_after_the_edits() {
    use tadpole_conformance::clone_arm::CloneArm;
    use tadpole_conformance::parity::{run_parity, ParityCase};
    let case = ParityCase::from_toml_str(include_str!(
        "../../../../conformance/traces/parity/early-writer.toml"
    ))
    .expect("trace parses");
    let report = run_parity(&CloneArm::new(), &case);
    assert!(report.passed(), "{report}");
}

#[test]
fn colliding_names_of_different_sizes_or_kinds_equal_plain_git() {
    // Review of PR 54: a name that is only another spelling of a file this run
    // already published is not an early writer's. The pair below never reaches
    // the staging collision check (the sizes differ, and a symlink is never in
    // the clone set), so the second spelling is left to Git while the first is
    // already in the worktree.
    for mode in MODES {
        let fx = Fx::new("collide-sizes");
        let home = fx.home.clone();
        raw(&home, &fx.main, &["config", "core.ignorecase", "false"]);
        let blob = |text: &str| {
            let tmp = fx.root.join("blob.tmp");
            fs::write(&tmp, text).unwrap();
            raw(
                &home,
                &fx.main,
                &["hash-object", "-w", tmp.to_str().unwrap()],
            )
        };
        for (path, text, kind) in [
            ("Size.txt", "short\n", "100644"),
            (
                "size.txt",
                "a rather longer text than the first\n",
                "100644",
            ),
            ("Kind.txt", "kind file\n", "100644"),
            ("kind.txt", "Size.txt", "120000"),
        ] {
            let oid = blob(text);
            raw(
                &home,
                &fx.main,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    &format!("{kind},{oid},{path}"),
                ],
            );
        }
        raw(&home, &fx.main, &["commit", "-q", "-m", "collide"]);
        // The source checkout holds one spelling of each pair.
        fs::write(fx.main.join("Size.txt"), "short\n").unwrap();
        fs::write(fx.main.join("Kind.txt"), "kind file\n").unwrap();
        let fx = Fx {
            commit: CommitId::new(raw(&home, &fx.main, &["rev-parse", "HEAD"])),
            ..fx
        };
        let b = fx.backend_with(mode);
        let view = created(
            b.create(&fx.detached("sizes"), &CreateOptions::default())
                .unwrap(),
        );
        assert_same_as_plain_git(&fx, &view.path);
        assert_no_leftovers(&fx);
    }
}

// ---------------------------------------------------------------------------
// E1b: sources whose index is clean and old (the case a stat-trust shortcut
// would have taken). Bytes are still verified, so none of these may differ.
// ---------------------------------------------------------------------------

/// A fixture with `n` extra small files in a few directories, committed.
fn fx_many(label: &str, n: usize) -> Fx {
    let tmp = tempfile::Builder::new()
        .prefix(&format!("tadpole-clone-{label}-"))
        .tempdir()
        .expect("tempdir");
    let root = tmp.path().canonicalize().expect("canonicalize");
    let extra: Vec<(String, Vec<u8>)> = (0..n)
        .map(|i| {
            (
                format!("data/d{:02}/f{i:05}.txt", i % 7),
                noise(100 + i as u64, 600 + (i % 5) * 100),
            )
        })
        .collect();
    let extra: Vec<(&str, Vec<u8>)> = extra.iter().map(|(p, b)| (p.as_str(), b.clone())).collect();
    Fx::build(Some(tmp), root, &extra)
}

/// Makes every entry of the source's index older than the index file itself,
/// as it is once Git has refreshed a checkout that has sat for a while.
fn age_the_source_index(fx: &Fx) {
    std::thread::sleep(Duration::from_millis(1100));
    fx.g(&fx.main, &["update-index", "-q", "--really-refresh"]);
    // Rewrite the index now, after every entry's mtime.
    fx.g(&fx.main, &["update-index", "--chmod=-x", "bin/run.sh"]);
    fx.g(&fx.main, &["update-index", "--chmod=+x", "bin/run.sh"]);
}

fn create_in(b: &CloneBackend, fx: &Fx, name: &str) -> PathBuf {
    created(
        b.create(&fx.detached(name), &CreateOptions::default())
            .unwrap(),
    )
    .path
}

#[test]
fn a_clean_aged_source_of_many_files_equals_plain_git() {
    for mode in MODES {
        let fx = fx_many("aged-clean", 200);
        age_the_source_index(&fx);
        let b = fx.backend_with(mode);
        let path = create_in(&b, &fx, "t");
        assert_same_as_plain_git(&fx, &path);
        assert_no_leftovers(&fx);
    }
}

#[test]
fn a_dirty_aged_source_never_leaks_its_bytes_into_the_new_worktree() {
    for mode in MODES {
        let fx = fx_many("trust-dirty", 200);
        age_the_source_index(&fx);
        let dirty = |rel: &str| fx.main.join(rel);
        // 1. New content, new size.
        fs::write(
            dirty("data/d01/f00001.txt"),
            b"edited and longer than before\n",
        )
        .unwrap();
        // 2. Same size, same mtime restored: the ctime still moves.
        let same = dirty("data/d02/f00002.txt");
        let before = fs::metadata(&same).unwrap();
        let mut bytes = fs::read(&same).unwrap();
        bytes[0] ^= 0xFF;
        fs::write(&same, &bytes).unwrap();
        fs::File::options()
            .write(true)
            .open(&same)
            .unwrap()
            .set_modified(before.modified().unwrap())
            .unwrap();
        // 3. Deleted, 4. mode changed.
        fs::remove_file(dirty("data/d03/f00003.txt")).unwrap();
        fs::set_permissions(
            dirty("data/d04/f00004.txt"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        let b = fx.backend_with(mode);
        let path = create_in(&b, &fx, "t");
        // The new worktree holds the committed bytes everywhere.
        assert_same_as_plain_git(&fx, &path);
        for rel in [
            "data/d01/f00001.txt",
            "data/d02/f00002.txt",
            "data/d03/f00003.txt",
            "data/d04/f00004.txt",
        ] {
            assert_eq!(
                fs::read(path.join(rel)).unwrap(),
                committed(&fx, rel),
                "{mode:?}: {rel} is not the committed content"
            );
        }
    }
}

/// #639: verification runs beside the cloning. Source files that fail it, mixed
/// among many that pass, still come from Git.
#[test]
fn source_files_that_fail_staged_verification_are_written_by_git() {
    for mode in MODES {
        let fx = fx_many("staged-verify", 200);
        let (dirty, linked, tagged) = (
            "data/d01/f00001.txt",
            "data/d02/f00002.txt",
            "data/d03/f00003.txt",
        );
        // Same size, other bytes: only reading the clone can tell.
        let mut bytes = fs::read(fx.main.join(dirty)).unwrap();
        bytes[0] ^= 0xFF;
        fs::write(fx.main.join(dirty), &bytes).unwrap();
        // A symlink to the right bytes.
        let outside = fx.root.join("outside");
        fs::rename(fx.main.join(linked), &outside).unwrap();
        std::os::unix::fs::symlink(&outside, fx.main.join(linked)).unwrap();
        // The right bytes with an extended attribute the clone would carry.
        let set = Command::new("/usr/bin/xattr")
            .args(["-w", "com.example.probe", "synthetic"])
            .arg(fx.main.join(tagged))
            .status()
            .unwrap();
        assert!(set.success());

        let b = fx.backend_with(mode);
        let path = create_in(&b, &fx, "t");
        assert_same_as_plain_git(&fx, &path);
        for rel in [dirty, linked, tagged] {
            assert!(
                fs::symlink_metadata(path.join(rel)).unwrap().is_file(),
                "{mode:?}: {rel}"
            );
            assert_eq!(
                fs::read(path.join(rel)).unwrap(),
                committed(&fx, rel),
                "{mode:?}: {rel} is not the committed content"
            );
        }
        let names = Command::new("/usr/bin/xattr")
            .arg(path.join(tagged))
            .output()
            .unwrap();
        assert!(names.status.success());
        assert!(
            !String::from_utf8_lossy(&names.stdout).contains("com.example.probe"),
            "{mode:?}: the source's extended attribute was published"
        );
        assert_no_leftovers(&fx);
    }
}

/// The committed bytes of `rel`, read with Git, not from any worktree.
fn committed(fx: &Fx, rel: &str) -> Vec<u8> {
    let out = Command::new("/usr/bin/git")
        .current_dir(&fx.main)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &fx.home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .args(["cat-file", "blob", &format!("HEAD:{rel}")])
        .output()
        .unwrap();
    assert!(out.status.success());
    out.stdout
}

#[test]
fn a_clean_aged_source_with_a_normalized_file_still_gets_the_committed_bytes() {
    // Review of PR 88: `text eol=lf` is an eligible attribute. A CRLF file added
    // under it is stored as LF; the source keeps its CRLF bytes, and Git's index
    // stat for it is the CRLF file's stat. A stat match does not make the raw
    // source the blob, so the new worktree must still get the LF bytes.
    for mode in MODES {
        let fx = fx_many("trust-normalized", 200);
        fs::create_dir_all(fx.main.join("crlf")).unwrap();
        fs::write(fx.main.join(".gitattributes"), "crlf/* text eol=lf\n").unwrap();
        fs::write(fx.main.join("crlf/a.txt"), b"one\r\ntwo\r\n").unwrap();
        fx.g(&fx.main, &["add", "-A"]);
        fx.g(&fx.main, &["commit", "-q", "-m", "normalized"]);
        let head = CommitId::new(fx.g(&fx.main, &["rev-parse", "HEAD"]));
        let fx = Fx { commit: head, ..fx };
        assert_eq!(committed(&fx, "crlf/a.txt"), b"one\ntwo\n");
        assert_eq!(
            fs::read(fx.main.join("crlf/a.txt")).unwrap(),
            b"one\r\ntwo\r\n"
        );
        age_the_source_index(&fx);
        let b = fx.backend_with(mode);
        let path = create_in(&b, &fx, "t");
        assert_eq!(
            fs::read(path.join("crlf/a.txt")).unwrap(),
            b"one\ntwo\n",
            "{mode:?}: the source's CRLF bytes were passed off as the committed blob"
        );
        assert_same_as_plain_git(&fx, &path);
    }
}

#[test]
fn a_source_side_clean_filter_is_seen_by_eligibility_and_delegated() {
    // The source's own attributes (`.git/info/attributes`) and config can run a
    // clean filter on `git add` that the commit's tree knows nothing about. The
    // blob is the filter's output and the source file keeps the raw bytes (the
    // filter below keeps the size equal, so a stat would match). Git's attribute
    // lookup sees `info/attributes`, so the request is delegated to plain Git
    // and never reaches the clone path, whatever the source's stat says.
    for mode in MODES {
        let fx = fx_many("filter-source", 200);
        let home = fx.home.clone();
        fs::write(fx.main.join(".git/info/attributes"), "up/* filter=up\n").unwrap();
        raw(
            &home,
            &fx.main,
            &["config", "filter.up.clean", "tr a-z A-Z"],
        );
        fs::create_dir_all(fx.main.join("up")).unwrap();
        fs::write(fx.main.join("up/a.txt"), b"hello world\n").unwrap();
        fx.g(&fx.main, &["add", "-A"]);
        fx.g(&fx.main, &["commit", "-q", "-m", "filtered"]);
        let head = CommitId::new(fx.g(&fx.main, &["rev-parse", "HEAD"]));
        let fx = Fx { commit: head, ..fx };
        assert_eq!(committed(&fx, "up/a.txt"), b"HELLO WORLD\n");
        age_the_source_index(&fx);
        let b = fx.backend_with(mode);
        let out = b
            .create(&fx.detached("t"), &CreateOptions::default())
            .unwrap();
        assert!(
            matches!(out, CreateOutcome::Delegate(_)),
            "{mode:?}: expected a delegation, got {out:?}"
        );
        assert!(
            !fx.wt("t").exists(),
            "{mode:?}: a delegation mutates nothing"
        );
    }
}

/// Clears the immutable flag everywhere under `root` so the tempdir can go.
fn clear_immutable(root: &Path) {
    let _ = Command::new("/usr/bin/chflags")
        .args(["-R", "-h", "nouchg"])
        .arg(root)
        .status();
}

#[test]
fn a_rejected_clone_that_cannot_be_removed_never_travels_with_its_directory() {
    // Review of PR 88: a same-size dirty source file marked `uchg` is cloned
    // with its flag, the metadata check rejects it, and its removal fails. It
    // is still in staging, in a directory that also holds a good file. Moving
    // that directory whole would publish bytes nobody verified.
    for mode in MODES {
        let fx = Fx::build(
            None,
            {
                let tmp = tempfile::Builder::new()
                    .prefix("tadpole-clone-uchg-")
                    .tempdir()
                    .unwrap();
                let root = tmp.path().canonicalize().unwrap();
                std::mem::forget(tmp);
                root
            },
            &[
                ("d/good", b"good\n".to_vec()),
                ("d/bad", b"bad1\n".to_vec()),
            ],
        );
        let root = fx.root.clone();
        fs::write(fx.main.join("d/bad"), b"bad2\n").unwrap();
        let st = Command::new("/usr/bin/chflags")
            .arg("uchg")
            .arg(fx.main.join("d/bad"))
            .status()
            .unwrap();
        assert!(st.success());
        let b = fx.backend_with(mode);
        let _ = b.create(&fx.detached("t"), &CreateOptions::default());
        let leaked = fs::read(fx.wt("t").join("d/bad"))
            .ok()
            .filter(|bytes| bytes.as_slice() == b"bad2\n");
        clear_immutable(&root);
        let all = snapshot(&fx.root);
        let any_copy = all.iter().any(|(k, (bytes, _))| {
            k.starts_with(b"wts/")
                && bytes.as_slice() == b"bad2\n"
                && !String::from_utf8_lossy(k).contains(".tadpole-stage-")
        });
        let _ = fs::remove_dir_all(&root);
        assert!(leaked.is_none(), "{mode:?}: dirty bytes were published");
        assert!(!any_copy, "{mode:?}: dirty bytes are in the worktree tree");
    }
}
