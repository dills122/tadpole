//! The seed store's engine: capture a seed from the source worktree's installed
//! `node_modules`, materialize it into a new worktree, evict, sweep (design section 4).
//!
//! **Nothing here runs an install or an npm or yarn script.** The only processes are the ones
//! T1a already allows: `node --version`, `<pm> --version` and the one read-only check, each
//! through the [`PmRunner`] with the cleaned environment, `YARN_IGNORE_PATH=1` and
//! `--no-default-rc` included. Nothing is written outside `<git common dir>/treepool/deps/`
//! except the published `node_modules` directories themselves.
//!
//! **Any doubt does nothing.** Every refusal is an [`Outcome::Refused`] with a [`Reason`]; the
//! worktree is then exactly what plain creation left (the tests compare a snapshot).
//!
//! Test hooks: [`FsOps`] (full disk, a writer that wins a race, another volume), [`IdleCheck`],
//! [`IgnoreCheck`] and [`Points`] (an in-process "kill" at every step, as E21's harness does).
//! A killed run returns [`Outcome::Killed`] and **does not clean up**, as a dead process
//! would not; a later [`Engine::sweep`] does.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use sha2::{Digest, Sha256};

use super::clone::{FsOps, SysOps};
use super::events::{self, Event, Kind, Reason};
use super::hash;
use super::key::{compute_key, DepsKey};
use super::pm::{run_check, CleanEnv, PmKind, PmRunner};
use super::scripts::{scan_installed, ScriptScan, ScriptsPolicy};
use super::stage::{self, identity, Op, Store, SweepReport};
use super::verify::{
    self, read_marker, valid_target, verify_seed, ContentMode, Marker, Published, RollbackReport,
};
use super::{hex, Refusal};
use crate::clone::idle::{is_idle_with_policy, Idle, IdlePolicy};
use crate::git::Git;

/// How long the source must have been quiet (design 4.2 step 3; the spike's one setting).
pub const SETTLE: Duration = Duration::from_secs(5);

/// Top-level dot entries a finished install leaves. Anything else (npm's retired-package
/// folders `.name-RANDOM`, a tool's cache) means an install is or was in progress.
pub const KNOWN_DOT_ENTRIES: [&str; 4] =
    [".bin", ".cache", ".package-lock.json", ".yarn-integrity"];

const PROBE_NAME: &str = ".tadpole-ignore-probe";

// ---------------------------------------------------------------------------
// test hooks
// ---------------------------------------------------------------------------

/// The idle detector, behind a trait so a test can say "busy" without a process.
pub trait IdleCheck {
    fn idle(&self, dir: &Path, settle: Duration) -> Idle;
}

/// The real detector with the policy design 4.2 names, `IgnoreUnreadableOtherUid`, widened by
/// FIX-3 to also ignore refused system agents (`IgnoreUnreadableOtherUidOrSystem`): on a real
/// Mac own-uid system agents refuse the query, so the narrower policy never answers Yes.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemIdle;

impl IdleCheck for SystemIdle {
    fn idle(&self, dir: &Path, settle: Duration) -> Idle {
        is_idle_with_policy(dir, settle, IdlePolicy::IgnoreUnreadableOtherUidOrSystem)
    }
}

/// Whether Git ignores a target directory of a project.
pub trait IgnoreCheck {
    fn is_ignored(&self, project: &Path, rel: &str) -> io::Result<bool>;
}

/// `git check-ignore -q -- <rel>/<probe>` in `project`. A child path is asked about, so the
/// answer is the same whether or not the directory exists yet (a pattern `node_modules/`
/// only matches an existing directory). Exit 0 ignored, 1 not ignored, anything else an error.
#[derive(Debug, Default, Clone, Copy)]
pub struct GitIgnore;

impl IgnoreCheck for GitIgnore {
    fn is_ignored(&self, project: &Path, rel: &str) -> io::Result<bool> {
        let probe = format!("{rel}/{PROBE_NAME}");
        let git = Git::new();
        let status = std::process::Command::new(git.spawn_path())
            .current_dir(project)
            .env_clear()
            .envs(git.child_env())
            .args(["--no-optional-locks", "check-ignore", "-q", "--"])
            .arg(&probe)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()?;
        match status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(io::Error::other("git check-ignore failed")),
        }
    }
}

/// Named points where a run may be "killed" (and where cancel and the budget are checked).
/// `at` returns `true` to kill the run here.
pub trait Points {
    fn at(&self, name: &'static str) -> bool;
}

/// Never kills.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoKill;

impl Points for NoKill {
    fn at(&self, _: &'static str) -> bool {
        false
    }
}

// ---------------------------------------------------------------------------
// outcome
// ---------------------------------------------------------------------------

/// What one call did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// A seed was captured.
    Seeded {
        key: String,
        dirs: u64,
        entries: u64,
        bytes: u64,
    },
    /// A valid seed for this key already existed.
    AlreadySeeded { key: String },
    /// Every target was published into the worktree and the read-only check agreed.
    Materialized {
        key: String,
        dirs: u64,
        entries: u64,
        bytes: u64,
    },
    /// Some targets were published; a writer won the race for the rest. What is there is
    /// complete and valid.
    PublishedPartial {
        key: String,
        published: u64,
        of: u64,
    },
    /// The check disagreed: the unmodified published directories were removed.
    RolledBack {
        reason: Reason,
        report: RollbackReport,
    },
    /// Nothing happened, for this reason.
    Refused(Reason),
    /// The in-process kill harness stopped the run here (no cleanup was done).
    Killed,
}

impl Outcome {
    /// The refusal code, if the outcome is a refusal.
    pub fn refusal(&self) -> Option<&'static str> {
        match self {
            Outcome::Refused(r) => Some(r.code()),
            _ => None,
        }
    }
}

enum Stop {
    Refuse(Reason),
    Killed,
}

impl<T: Into<Reason>> From<T> for Stop {
    fn from(r: T) -> Self {
        Stop::Refuse(r.into())
    }
}

type Flow<T> = Result<T, Stop>;

// ---------------------------------------------------------------------------
// the engine
// ---------------------------------------------------------------------------

/// One repository's seed store plus everything a run needs. Fields are public so tests (and
/// the shim, for its budget and cancel flag) can replace them.
pub struct Engine<'a> {
    pub store: Store,
    pub runner: &'a dyn PmRunner,
    pub ops: &'a dyn FsOps,
    pub idle: &'a dyn IdleCheck,
    pub ignore: &'a dyn IgnoreCheck,
    pub points: &'a dyn Points,
    /// Set by the caller's signal handler; checked at every step.
    pub cancel: Option<&'a AtomicBool>,
    /// The time budget: past it the run stops with `budget_exceeded`.
    pub deadline: Option<Instant>,
    pub settle: Duration,
    pub policy: ScriptsPolicy,
    pub content: ContentMode,
    /// The `PATH` node and the package manager are looked up on (never the caller's own).
    pub path: String,
}

impl<'a> Engine<'a> {
    /// The product configuration: real filesystem, real idle detector, real `git check-ignore`,
    /// the content hash on every reuse.
    pub fn new(common_git_dir: &Path, runner: &'a dyn PmRunner, path: impl Into<String>) -> Self {
        Engine {
            store: Store::new(common_git_dir),
            runner,
            ops: &SysOps,
            idle: &SystemIdle,
            ignore: &GitIgnore,
            points: &NoKill,
            cancel: None,
            deadline: None,
            settle: SETTLE,
            policy: ScriptsPolicy::default(),
            content: ContentMode::Always,
            path: path.into(),
        }
    }

    /// A step boundary: the kill harness, the cancel flag and the budget.
    fn step(&self, name: &'static str) -> Flow<()> {
        if self.points.at(name) {
            return Err(Stop::Killed);
        }
        if self.cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
            return Err(Reason::Cancelled.into());
        }
        if self.deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(Reason::BudgetExceeded.into());
        }
        Ok(())
    }

    /// Only the kill harness. Used once something is published: from then on a cancel or an
    /// expired budget must lead to a rollback decision, never to an abort that leaves
    /// directories behind under a "refused" outcome.
    fn kill(&self, name: &'static str) -> Flow<()> {
        if self.points.at(name) {
            return Err(Stop::Killed);
        }
        Ok(())
    }

    /// Why the run should stop now, if it should (cancel flag, then budget).
    fn stop_reason(&self) -> Option<Reason> {
        if self.cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
            Some(Reason::Cancelled)
        } else if self.deadline.is_some_and(|d| Instant::now() >= d) {
            Some(Reason::BudgetExceeded)
        } else {
            None
        }
    }

    fn log(&self, mut ev: Event, started: Instant) {
        ev.ms = started.elapsed().as_millis() as u64;
        let _ = events::append(
            &self.store.events_file(),
            &ev,
            stage::unix(SystemTime::now()),
        );
    }

    /// The whole hook for one new worktree (design 4.3): compute the key from the new
    /// worktree's own files; use the seed if there is a valid one; otherwise, if `source` is
    /// given, capture one from it and then use it. Never panics, never runs an install.
    ///
    /// `new_project` and `source` are project directories (the ones holding `package.json`
    /// and the lockfile): the worktree root, or the same sub-directory of each.
    pub fn run(&self, new_project: &Path, source: Option<&Path>) -> Outcome {
        let started = Instant::now();
        match self.run_inner(new_project, source) {
            Ok(o) => o,
            Err(Stop::Killed) => Outcome::Killed,
            Err(Stop::Refuse(r)) => {
                // Refusals of the capture and the materialize are logged where they happen;
                // these are the ones before either (detection, versions, key, the store).
                if r != Reason::NoSeed && !self.store.root().as_os_str().is_empty() {
                    let mut ev = Event::new(Kind::Materialize, "refused");
                    ev.reason = Some(r.code().to_string());
                    if self.store.root().is_dir() {
                        self.log(ev, started);
                    }
                }
                Outcome::Refused(r)
            }
        }
    }

    fn run_inner(&self, new_project: &Path, source: Option<&Path>) -> Flow<Outcome> {
        self.step("run:start")?;
        // Cheap and process-free: no `node_modules` anywhere to use means nothing to do, and
        // nothing is created in the store.
        if !self.store.root().is_dir() {
            match source {
                None => return Ok(Outcome::Refused(Reason::NoSeed)),
                Some(s) if !s.join("node_modules").is_dir() => {
                    return Ok(Outcome::Refused(Reason::NoNodeModules));
                }
                Some(_) => {}
            }
        }
        self.store.ensure()?;
        let op = self.store.new_op()?;
        let result = (|| {
            let scratch = op.scratch()?;
            let env = CleanEnv::new(&self.path, &scratch);
            let key = compute_key(new_project, self.runner, &env, self.policy)?;
            self.step("run:key")?;
            match self.materialize(&op, &env, &key, new_project)? {
                Outcome::Refused(
                    Reason::NoSeed
                    | Reason::SeedIncomplete
                    | Reason::SeedShapeDiffers
                    | Reason::SeedContentDiffers
                    | Reason::KeyDiffers,
                ) if source.is_some() => {}
                other => return Ok(other),
            }
            let source = source.expect("checked above");
            match self.capture(&env, &key, source)? {
                Outcome::Seeded { .. } | Outcome::AlreadySeeded { .. } => {}
                other => return Ok(other),
            }
            self.materialize(&op, &env, &key, new_project)
        })();
        match result {
            Err(Stop::Killed) => Err(Stop::Killed), // a dead process cleans nothing
            other => {
                op.remove();
                other
            }
        }
    }

    // -----------------------------------------------------------------------
    // targets and the checks both directions share
    // -----------------------------------------------------------------------

    /// The target directories that exist under `project` for `key`'s workspace: the root
    /// `node_modules` (required) and each member's, if present. A `node_modules` that is a
    /// symlink or a file is refused.
    fn targets_of(&self, key: &DepsKey, project: &Path) -> Flow<Vec<String>> {
        let mut out = Vec::new();
        let mut dirs: Vec<String> = vec![String::new()];
        for m in key.workspace.iter().skip(1) {
            let d = m.strip_suffix("/package.json").unwrap_or(m);
            dirs.push(d.to_string());
        }
        for d in dirs {
            let rel = if d.is_empty() {
                "node_modules".to_string()
            } else {
                format!("{d}/node_modules")
            };
            if !valid_target(&rel) {
                return Err(
                    Refusal::WorkspaceUnmappable("a member path is not plain".into()).into(),
                );
            }
            match fs::symlink_metadata(project.join(&rel)) {
                Ok(m) if m.is_dir() => out.push(rel),
                Ok(m) if m.file_type().is_symlink() => return Err(Reason::UnsafeSymlink.into()),
                Ok(_) => return Err(Reason::UnsafeEntry.into()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    if d.is_empty() {
                        return Err(Reason::NoNodeModules.into());
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
        out.sort();
        Ok(out)
    }

    fn same_volume(&self, a: &Path, b: &Path) -> Flow<()> {
        let (va, vb) = (self.ops.volume(a)?, self.ops.volume(b)?);
        if !va.apfs || !vb.apfs {
            return Err(Reason::VolumeUnsupported("not APFS").into());
        }
        if va.dev != vb.dev {
            return Err(Reason::VolumeUnsupported("another volume").into());
        }
        Ok(())
    }

    fn all_ignored(&self, project: &Path, targets: &[String]) -> Flow<()> {
        for t in targets {
            match self.ignore.is_ignored(project, t) {
                Ok(true) => {}
                Ok(false) => return Err(Reason::TargetNotIgnored.into()),
                Err(e) => return Err(Reason::IoError(e.to_string()).into()),
            }
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // capture
    // -----------------------------------------------------------------------

    /// Makes the seed for `key` from the installed trees in `source`, if every refusal of
    /// design 4.2 passes. `key` is the **new worktree's**; the source's own key must equal it.
    fn capture(&self, env: &CleanEnv, key: &DepsKey, source: &Path) -> Flow<Outcome> {
        let started = Instant::now();
        let r = self.capture_inner(env, key, source);
        match &r {
            Ok(Outcome::Seeded {
                dirs,
                entries,
                bytes,
                ..
            }) => {
                let mut ev = Event::new(Kind::Capture, "seeded");
                (ev.dirs, ev.entries, ev.bytes) = (*dirs, *entries, *bytes);
                ev.key = Some(key.hex()[..12].to_string());
                self.log(ev, started);
            }
            Ok(Outcome::AlreadySeeded { .. }) => {}
            Ok(_) => {}
            Err(Stop::Refuse(reason)) => {
                let mut ev = Event::new(Kind::Capture, "refused");
                ev.reason = Some(reason.code().to_string());
                ev.key = Some(key.hex()[..12].to_string());
                self.log(ev, started);
            }
            Err(Stop::Killed) => {}
        }
        match r {
            Err(Stop::Refuse(reason)) => Ok(Outcome::Refused(reason)),
            other => other,
        }
    }

    fn capture_inner(&self, env: &CleanEnv, key: &DepsKey, source: &Path) -> Flow<Outcome> {
        self.step("capture:start")?;
        let key_hex = key.hex();
        // The source's own key must equal the new worktree's (never the source's alone).
        let source_key = compute_key(source, self.runner, env, self.policy)?;
        if source_key != *key {
            return Err(Reason::KeyDiffers.into());
        }
        let targets = self.targets_of(key, source)?;
        self.same_volume(source, self.store.root())?;
        self.all_ignored(source, &targets)?;
        let _lock = self.store.lock(false)?;
        match verify_seed(&self.store, key, self.content) {
            Ok(_) => return Ok(Outcome::AlreadySeeded { key: key_hex }),
            Err(Reason::NoSeed) => {}
            // An invalid seed is never repaired: replaced.
            Err(_) => stage::remove_seed_dir(&self.store, &key_hex)?,
        }
        stage::remove_seed_dir(&self.store, &format!("{key_hex}.partial"))?;
        self.step("capture:idle")?;

        for t in &targets {
            match self.idle.idle(&source.join(t), self.settle) {
                Idle::Yes => {}
                _ => return Err(Reason::SourceBusy.into()),
            }
        }
        // The source's end-of-install state, before anything is cloned.
        let artefact = source.join("node_modules").join(key.pm.end_artefact());
        let artefact_before = fs::symlink_metadata(&artefact)
            .ok()
            .filter(|m| m.is_file())
            .ok_or(Reason::EndArtefactMissing)?;
        for t in &targets {
            for d in hash::dot_entries(&source.join(t))? {
                if !KNOWN_DOT_ENTRIES.contains(&d.as_str()) {
                    return Err(Reason::UnknownDotEntry.into());
                }
            }
        }
        self.step("capture:shape-before")?;
        let before = hash::shapes(source, &targets, true)?;
        refuse_findings(&before.findings)?;

        let partial = self.store.partial_dir(&key_hex);
        let tree = partial.join("tree");
        fs::DirBuilder::new().mode(0o700).create(&partial)?;
        fs::DirBuilder::new().mode(0o700).create(&tree)?;
        let built =
            self.build_partial(key, source, &targets, &before, &tree, env, &artefact_before);
        let (shapes, content, verdict) = match built {
            Ok(v) => v,
            Err(Stop::Killed) => return Err(Stop::Killed),
            Err(e) => {
                let _ = stage::remove_seed_dir(&self.store, &format!("{key_hex}.partial"));
                return Err(e);
            }
        };

        // The marker, written last, by rename.
        let marker = Marker {
            key: key.to_json(),
            key_hash: key_hex.clone(),
            targets: targets.clone(),
            shape_hash: shapes.combined.clone(),
            target_shapes: shapes.per_target.clone(),
            content_hash: content,
            entries: shapes.entries,
            bytes: shapes.bytes,
            end_artefact: key.pm.end_artefact().to_string(),
            check_exit: verdict.exit,
            check_flags: verdict.flags,
            source_id: hex(&Sha256::digest(source.as_os_str().as_bytes()))[..16].to_string(),
            created_unix: stage::unix(SystemTime::now()),
            node_version: key.node_version.clone(),
            pm_version: key.pm_version.clone(),
            tool: format!("treepool-core {}", env!("CARGO_PKG_VERSION")),
        };
        let seed = self.store.seed_dir(&key_hex);
        let finish = (|| -> Flow<()> {
            self.step("capture:rename-partial")?;
            self.ops.rename_excl(&partial, &seed)?;
            self.step("capture:marker")?;
            let tmp = seed.join("marker.json.tmp");
            fs::write(
                &tmp,
                serde_json::to_vec_pretty(&marker.to_json()).expect("json serializes"),
            )?;
            self.step("capture:marker-rename")?;
            fs::rename(&tmp, seed.join("marker.json"))?;
            self.step("capture:protect")?;
            // A guard against our own code and accidents, not against the user (design 5).
            fs::set_permissions(seed.join("tree"), fs::Permissions::from_mode(0o500))?;
            fs::set_permissions(&seed, fs::Permissions::from_mode(0o500))?;
            Ok(())
        })();
        match finish {
            Ok(()) => {}
            Err(Stop::Killed) => return Err(Stop::Killed),
            Err(e) => {
                let _ = stage::remove_seed_dir(&self.store, &key_hex);
                let _ = stage::remove_seed_dir(&self.store, &format!("{key_hex}.partial"));
                return Err(e);
            }
        }
        Ok(Outcome::Seeded {
            key: key_hex,
            dirs: targets.len() as u64,
            entries: marker.entries,
            bytes: marker.bytes,
        })
    }

    /// Clones every target into `tree`, removes `.cache`, runs every content check on our own
    /// copy, runs the read-only check on the source and compares the source before and after.
    #[allow(clippy::too_many_arguments)]
    fn build_partial(
        &self,
        key: &DepsKey,
        source: &Path,
        targets: &[String],
        before: &hash::Shapes,
        tree: &Path,
        env: &CleanEnv,
        artefact_before: &fs::Metadata,
    ) -> Flow<(hash::Shapes, String, super::pm::CheckVerdict)> {
        for t in targets {
            self.step("capture:clone")?;
            let dst = tree.join(t);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            self.ops.clone_dir(&source.join(t), &dst)?;
        }
        self.step("capture:exclude-cache")?;
        for t in targets {
            let cache = tree.join(t).join(hash::CACHE_DIR);
            stage::force_remove(&cache)?;
        }

        // Everything below reads our own copy, which nothing else writes.
        self.step("capture:shape-seed")?;
        let seed_shape = hash::shapes(tree, targets, false)?;
        refuse_findings(&seed_shape.findings)?;
        if seed_shape.combined != before.combined {
            return Err(Reason::SourceChangedDuringCapture.into());
        }
        self.step("capture:scripts")?;
        let mut scan = ScriptScan::default();
        for t in targets {
            let s = scan_installed(&tree.join(t));
            scan.packages += s.packages;
            scan.flagged.extend(s.flagged);
        }
        let verdict = scan.verdict(self.policy);
        if !verdict.permitted() {
            return Err(Refusal::ScriptsNeeded(format!(
                "{} packages declare install scripts",
                verdict.refused.len()
            ))
            .into());
        }

        self.step("capture:check")?;
        let pm_verdict = run_check(self.runner, env, source, key.pm)?;
        self.step("capture:shape-after")?;
        let after = hash::shapes(source, targets, true)?;
        let artefact_after =
            fs::symlink_metadata(source.join("node_modules").join(key.pm.end_artefact()))
                .map_err(|_| Reason::SourceChangedDuringCapture)?;
        if after.combined != before.combined
            || artefact_after.modified().ok() != artefact_before.modified().ok()
        {
            return Err(Reason::PmCheckModifiedTree.into());
        }
        for t in targets {
            if !matches!(self.idle.idle(&source.join(t), Duration::ZERO), Idle::Yes) {
                return Err(Reason::SourceBusy.into());
            }
        }

        self.step("capture:content")?;
        let content = hash::content(tree, targets, false)?;
        Ok((seed_shape, content, pm_verdict))
    }

    // -----------------------------------------------------------------------
    // materialize
    // -----------------------------------------------------------------------

    /// Uses the seed for `key` in `project` (design 4.3). `Refused(NoSeed)` is the ordinary
    /// "no seed yet" and is not logged.
    fn materialize(&self, op: &Op, env: &CleanEnv, key: &DepsKey, project: &Path) -> Flow<Outcome> {
        let started = Instant::now();
        let r = self.materialize_inner(op, env, key, project);
        let mut ev = match &r {
            Ok(Outcome::Materialized {
                dirs,
                entries,
                bytes,
                ..
            }) => {
                let mut e = Event::new(Kind::Materialize, "materialized");
                (e.dirs, e.entries, e.bytes) = (*dirs, *entries, *bytes);
                e
            }
            Ok(Outcome::PublishedPartial { published, .. }) => {
                let mut e = Event::new(Kind::Materialize, "published_partial");
                e.dirs = *published;
                e
            }
            Ok(Outcome::RolledBack { reason, report }) => {
                let mut e = Event::new(Kind::Materialize, "rolled_back");
                e.reason = Some(reason.code().to_string());
                e.dirs = report.removed;
                e.note = Some(format!("left_in_place={}", report.left_in_place));
                e
            }
            Ok(Outcome::Refused(Reason::NoSeed)) | Err(Stop::Refuse(Reason::NoSeed)) => {
                return into_outcome(r);
            }
            Ok(Outcome::Refused(reason)) | Err(Stop::Refuse(reason)) => {
                let mut e = Event::new(Kind::Materialize, "refused");
                e.reason = Some(reason.code().to_string());
                e
            }
            _ => return into_outcome(r),
        };
        ev.key = Some(key.hex()[..12].to_string());
        self.log(ev, started);
        into_outcome(r)
    }

    fn materialize_inner(
        &self,
        op: &Op,
        env: &CleanEnv,
        key: &DepsKey,
        project: &Path,
    ) -> Flow<Outcome> {
        self.step("materialize:start")?;
        let key_hex = key.hex();
        if !self.store.seed_dir(&key_hex).is_dir() {
            return Err(Reason::NoSeed.into());
        }
        // Held while the seed is read and cloned; released before publication. A capture or an
        // eviction (exclusive) cannot remove it under a clone.
        let lock = self.store.lock(true)?;
        self.same_volume(project, self.store.root())?;
        let marker = verify_seed(&self.store, key, self.content)?;
        self.step("materialize:verified")?;
        self.check_targets_free(project, &marker.targets)?;
        self.all_ignored(project, &marker.targets)?;

        let seed_tree = self.store.seed_dir(&key_hex).join("tree");
        let mut staged: Vec<(String, PathBuf)> = Vec::new();
        for (i, t) in marker.targets.iter().enumerate() {
            self.step("materialize:clone")?;
            let base = op.dir.join(format!("t{i}"));
            let dst = base.join(t);
            fs::create_dir_all(dst.parent().expect("a target has a parent"))?;
            self.ops.clone_dir(&seed_tree.join(t), &dst)?;
            staged.push((t.clone(), dst));
        }
        drop(lock);
        self.store.touch_used(&key_hex);

        // The staged copies must equal the seed, entry for entry (C2a), before any is published.
        self.step("materialize:verify-stage")?;
        for (i, (t, _)) in staged.iter().enumerate() {
            let base = op.dir.join(format!("t{i}"));
            let s = hash::shape(&base, std::slice::from_ref(t), false)?;
            if marker.target_shapes.get(t) != Some(&s.hash) {
                return Err(Reason::SeedShapeDiffers.into());
            }
        }

        // Publication: every target absent, immediately before the first rename.
        self.step("materialize:publish-check")?;
        self.check_targets_free(project, &marker.targets)?;
        let mut published: Vec<Published> = Vec::new();
        for (t, from) in &staged {
            if published.is_empty() {
                self.step("materialize:publish")?;
            } else {
                self.kill("materialize:publish")?;
                if self.stop_reason().is_some() {
                    // What is published is complete and valid; the rest is discarded.
                    return Ok(Outcome::PublishedPartial {
                        key: key_hex,
                        published: published.len() as u64,
                        of: marker.targets.len() as u64,
                    });
                }
            }
            let to = project.join(t);
            match self.ops.rename_excl(from, &to) {
                Ok(()) => {
                    let id = identity(&to)?;
                    published.push(Published {
                        base: project.to_path_buf(),
                        rel: t.clone(),
                        id,
                        fingerprint: hash::fingerprint(project, t)?,
                    });
                }
                Err(e) if published.is_empty() => {
                    return Err(if e.kind() == io::ErrorKind::AlreadyExists {
                        Reason::TargetExists
                    } else {
                        Reason::from_io(&e)
                    }
                    .into());
                }
                Err(_) => {
                    // The directories already published are complete and valid; the rest are
                    // discarded with the stage directory.
                    return Ok(Outcome::PublishedPartial {
                        key: key_hex,
                        published: published.len() as u64,
                        of: marker.targets.len() as u64,
                    });
                }
            }
        }

        // The read-only check: same verdict as on the source, and it changed nothing.
        self.kill("materialize:check")?;
        if let Some(reason) = self.stop_reason() {
            // Unchecked directories are not left behind: roll back what nothing touched.
            return self.rolled_back(op, &published, reason);
        }
        let verdict = match run_check(self.runner, env, project, key.pm) {
            Ok(v) => v,
            Err(r) => return self.rolled_back(op, &published, Reason::Pm(r)),
        };
        for p in &published {
            if hash::fingerprint(&p.base, &p.rel).map_or(true, |f| f != p.fingerprint) {
                // Modified by the check: left in place, never deleted.
                return Ok(Outcome::RolledBack {
                    reason: Reason::PmCheckModifiedTree,
                    report: RollbackReport {
                        removed: 0,
                        left_in_place: published.len() as u64,
                    },
                });
            }
        }
        if verdict != marker.verdict() {
            return self.rolled_back(op, &published, Reason::PmCheckFailed);
        }
        Ok(Outcome::Materialized {
            key: key_hex,
            dirs: published.len() as u64,
            entries: marker.entries,
            bytes: marker.bytes,
        })
    }

    fn rolled_back(&self, op: &Op, published: &[Published], reason: Reason) -> Flow<Outcome> {
        self.kill("materialize:rollback")?;
        let report = verify::rollback(op, published);
        Ok(Outcome::RolledBack { reason, report })
    }

    /// Every target is absent from `project`, and every directory above it is a real
    /// directory (never a symlink: a rename through one would land outside the worktree).
    fn check_targets_free(&self, project: &Path, targets: &[String]) -> Flow<()> {
        for t in targets {
            let mut dir = project.to_path_buf();
            let comps: Vec<_> = Path::new(t).components().collect();
            for (i, c) in comps.iter().enumerate() {
                dir.push(c);
                let last = i + 1 == comps.len();
                match fs::symlink_metadata(&dir) {
                    Ok(_) if last => return Err(Reason::TargetExists.into()),
                    Ok(m) if m.is_dir() && !m.file_type().is_symlink() => {}
                    Ok(_) => return Err(Reason::TargetExists.into()),
                    Err(e) if e.kind() == io::ErrorKind::NotFound && last => {}
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        return Err(Refusal::WorkspaceUnmappable(
                            "a member directory is missing".into(),
                        )
                        .into())
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // sweep and eviction
    // -----------------------------------------------------------------------

    /// Removes stale stage directories (owner gone, older than an hour), partial seeds and
    /// seeds without a readable marker.
    pub fn sweep(&self) -> Result<SweepReport, Reason> {
        self.sweep_with(stage::STALE_STAGE_AGE, &stage::pid_alive, SystemTime::now())
    }

    /// [`Engine::sweep`] with the age, the liveness test and the clock given.
    pub fn sweep_with(
        &self,
        min_age: Duration,
        is_alive: &dyn Fn(u32) -> bool,
        now: SystemTime,
    ) -> Result<SweepReport, Reason> {
        let started = Instant::now();
        let r = stage::sweep(&self.store, min_age, is_alive, now)?;
        if r != SweepReport::default() {
            let mut ev = Event::new(Kind::Sweep, "swept");
            ev.dirs = r.stages + r.partials + r.unmarked;
            ev.note = Some(format!(
                "stages={} partials={} unmarked={}",
                r.stages, r.partials, r.unmarked
            ));
            self.log(ev, started);
        }
        Ok(r)
    }

    /// Removes seeds by `policy` (design 4.1): beyond the newest `keep_newest`, unused for
    /// `max_idle`, or all of them. Returns the keys removed. Never touches a seed a
    /// materialize is cloning from (it holds the shared lock; this returns `LockBusy`).
    pub fn evict(&self, policy: &EvictPolicy, now: SystemTime) -> Result<Vec<String>, Reason> {
        let started = Instant::now();
        self.store.ensure()?;
        let _lock = self.store.lock(false)?;
        let mut seeds: Vec<(String, SystemTime)> = Vec::new();
        for e in fs::read_dir(self.store.seeds())?.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".used") || name.ends_with(".partial") {
                continue;
            }
            let Ok(Some(marker)) = read_marker(&e.path()) else {
                continue; // sweep's business
            };
            let created = SystemTime::UNIX_EPOCH + Duration::from_secs(marker.created_unix);
            // Last use: the `.used` file's mtime (set at every use); the creation if never used.
            let used = fs::metadata(self.store.used_file(&name))
                .and_then(|m| m.modified())
                .unwrap_or(created);
            seeds.push((name, used));
        }
        seeds.sort_by_key(|s| std::cmp::Reverse(s.1));
        let mut removed = Vec::new();
        for (i, (name, last)) in seeds.iter().enumerate() {
            let idle = now.duration_since(*last).unwrap_or(Duration::ZERO);
            if policy.all || i >= policy.keep_newest || idle > policy.max_idle {
                stage::remove_seed_dir(&self.store, name)?;
                removed.push(name.clone());
            }
        }
        if !removed.is_empty() {
            let mut ev = Event::new(Kind::Evict, "evicted");
            ev.dirs = removed.len() as u64;
            self.log(ev, started);
        }
        Ok(removed)
    }
}

/// Which seeds [`Engine::evict`] removes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EvictPolicy {
    /// Seeds kept, newest first [PROPOSED 2].
    pub keep_newest: usize,
    /// A seed unused for longer than this goes [PROPOSED 14 days].
    pub max_idle: Duration,
    /// Remove every seed (unenrolled, the removal command, low free space).
    pub all: bool,
}

impl Default for EvictPolicy {
    fn default() -> Self {
        EvictPolicy {
            keep_newest: 2,
            max_idle: Duration::from_secs(14 * 24 * 3600),
            all: false,
        }
    }
}

fn into_outcome(r: Flow<Outcome>) -> Flow<Outcome> {
    match r {
        Err(Stop::Refuse(reason)) => Ok(Outcome::Refused(reason)),
        other => other,
    }
}

fn refuse_findings(f: &hash::Findings) -> Flow<()> {
    if f.unsafe_symlinks > 0 {
        return Err(Reason::UnsafeSymlink.into());
    }
    if f.hard_links > 0 || f.special > 0 {
        return Err(Reason::UnsafeEntry.into());
    }
    Ok(())
}

/// The package managers a seed can be for (kept here so tests can iterate them).
pub const SUPPORTED: [PmKind; 2] = [PmKind::Npm, PmKind::YarnClassic];

/// The set of dot-entry names this engine knows, for tests.
pub fn known_dot_entries() -> BTreeSet<&'static str> {
    KNOWN_DOT_ENTRIES.into_iter().collect()
}

#[cfg(test)]
mod system_idle_tests {
    use super::*;

    /// FIX-3: the real scan, no injected answer. On a Mac whose own-uid system agents refuse
    /// the descriptor query, the narrower policy answered Unknown for every directory and no
    /// seed was ever captured.
    #[test]
    fn system_idle_judges_a_quiet_directory_idle_on_this_host() {
        let tmp = tempfile::tempdir().unwrap();
        let mut last = SystemIdle.idle(tmp.path(), Duration::ZERO);
        // Another test's forked child can briefly hold a descriptor; poll like the idle tests.
        for _ in 0..200 {
            if last == Idle::Yes {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
            last = SystemIdle.idle(tmp.path(), Duration::ZERO);
        }
        assert_eq!(last, Idle::Yes);
    }
}
