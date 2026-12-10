//! Upgrade and rollback. When `tadpole setup` finds that the programs it would place differ from
//! the installed ones, it follows the order of the cut-over that was measured on 2026-12-08:
//! freeze checks, record BEFORE, stop the app (unless `--keep-app`) and the service (BEFORE
//! anything is replaced), keep one previous version and a copy of the service's state in
//! `~/.tadpole/previous/`, replace the programs (the `binaries` and `shim` steps, which keep the
//! pinned Git), start the service (the daemon alone migrates its state), then verify against
//! BEFORE. A failed check stops with the command that goes back: `tadpole setup --rollback`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::steps_files::{copy_checked, is_executable_file, record, sha_of, source_dir};
use super::{Check, Ctx, Problem, Step};
use crate::commands::Output;
use crate::error::{exit, CliError};

/// What was true of the installation before the upgrade, to compare with afterwards.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub repos: Option<u64>,
    pub worktrees: Option<u64>,
    /// The bytes of the service's `installed_at` file.
    pub installed_at: Option<String>,
    /// Each enrolled repository's `tadpole/` marker files, by path, with their sha256.
    pub markers: BTreeMap<String, String>,
}

impl Snapshot {
    fn to_json(&self) -> Value {
        json!({"repos": self.repos, "worktrees": self.worktrees,
               "installed_at": self.installed_at, "markers": self.markers})
    }
    fn from_json(v: &Value) -> Snapshot {
        Snapshot {
            repos: v.get("repos").and_then(Value::as_u64),
            worktrees: v.get("worktrees").and_then(Value::as_u64),
            installed_at: v
                .get("installed_at")
                .and_then(Value::as_str)
                .map(str::to_string),
            markers: v
                .get("markers")
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    /// What differs between this (before) and `after`, in plain words. Counts are compared only
    /// when both sides have them.
    fn differences(&self, after: &Snapshot) -> Vec<String> {
        let mut out = Vec::new();
        for (what, a, b) in [
            ("repositories", self.repos, after.repos),
            ("worktrees", self.worktrees, after.worktrees),
        ] {
            if let (Some(a), Some(b)) = (a, b) {
                if a != b {
                    out.push(format!("the number of {what} was {a} and is now {b}"));
                }
            }
        }
        if self.installed_at.is_some() && self.installed_at != after.installed_at {
            out.push("the service's `installed_at` record changed".into());
        }
        for (path, sha) in &self.markers {
            if after.markers.get(path) != Some(sha) {
                out.push(format!("the repository marker {path} changed"));
            }
        }
        out
    }
}

/// What the service and the repositories say. The real one asks the running service; tests
/// use a fake.
pub trait Upgrader {
    /// Reasons not to start now: a creation that did not finish (a `git worktree add` still
    /// running leaves exactly that record until it is done).
    fn freeze_problems(&self) -> Vec<String>;
    /// The numbers and records to compare. `None` when the service cannot be asked.
    fn snapshot(&self) -> Option<Snapshot>;
    /// `tadpole doctor` lines that are failing (not the ones that only ask for a look).
    fn doctor_failures(&self) -> Vec<String>;
}

fn problem(what: impl Into<String>, fix: impl Into<String>) -> Problem {
    Problem {
        what: what.into(),
        fix: fix.into(),
    }
}

fn previous_dir(ctx: &Ctx<'_>) -> Option<PathBuf> {
    ctx.install_dir().map(|d| d.join("previous"))
}

fn state_dir(ctx: &Ctx<'_>) -> Option<PathBuf> {
    ctx.home
        .as_ref()
        .map(|h| h.join("Library/Application Support/Tadpole"))
}

/// The programs setup keeps a copy of, by path relative to `~/.tadpole`.
const KEPT: [&str; 4] = [
    "bin/tadpole",
    "bin/tadpoled",
    "shimbin/git",
    "shimbin/git-shim.conf",
];

/// The one previous version kept: its folder and the record taken before the upgrade.
struct Previous {
    dir: PathBuf,
    version: String,
    record: Value,
}

fn find_previous(ctx: &Ctx<'_>) -> Option<Previous> {
    let root = previous_dir(ctx)?;
    for entry in fs::read_dir(root).ok()?.flatten() {
        let dir = entry.path();
        let Ok(text) = fs::read_to_string(dir.join("before.json")) else {
            continue;
        };
        let Ok(record) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let version = entry.file_name().to_string_lossy().into_owned();
        return Some(Previous {
            dir,
            version,
            record,
        });
    }
    None
}

/// Write the record through a temporary name and a rename, so a crash never leaves a torn
/// `before.json` (a torn one hides the kept version from `find_previous`, and from `--rollback`).
fn write_record(prev: &Previous, record: &Value) -> Result<(), Problem> {
    let text = serde_json::to_string_pretty(record).unwrap_or_default();
    let tmp = prev.dir.join(".before.json.tmp");
    fs::write(&tmp, text + "\n")
        .and_then(|()| fs::rename(&tmp, prev.dir.join("before.json")))
        .map_err(|e| {
            let _ = fs::remove_file(&tmp);
            problem(
                format!("Cannot write {}: {e}.", prev.dir.display()),
                "Check that your home folder has room.",
            )
        })
}

/// #494: the kept version of an upgrade that was interrupted, when it is still the only complete
/// copy of what the install was. A crash between replacing `bin/tadpole` and `bin/tadpoled`
/// leaves a mixed pair installed; a rerun still counts as an upgrade, and copying the installed
/// programs then would destroy the one complete old set. So the copy is kept, as it is, when ALL
/// of these hold: the record was written (it is written after every file was copied), the
/// upgrade never reached its check (`verified` is false), the kept version is the one
/// `install.json` still says is installed (that file only moves forward after the check), it was
/// not already rolled back to (then the installed programs are the old ones again and the next
/// upgrade should take a fresh copy, state included), and the old pair of programs is there.
/// Anything else (an older build's folder, a damaged one) is not "known complete": the normal
/// path replaces it, as before.
fn interrupted_upgrade(ctx: &Ctx<'_>) -> Option<Previous> {
    let prev = find_previous(ctx)?;
    let record = &prev.record;
    let whole = ["bin/tadpole", "bin/tadpoled"]
        .iter()
        .all(|rel| prev.dir.join(rel).is_file());
    (record["verified"] == json!(false)
        && record["rolled_back"] != json!(true)
        && record["from_version"] == json!(prev.version)
        && prev.version == ctx.manifest.version
        && whole)
        .then_some(prev)
}

/// Is an upgrade about to happen in this run? The service steps need to know: the upgrade stops
/// the service, so a service that answers now is not one that will answer afterwards.
pub(super) fn upgrade_pending(ctx: &Ctx<'_>) -> bool {
    is_upgrade(ctx).is_some()
}

/// Is the installed pair of programs different from the ones setup would place? Only an
/// install setup itself made (recorded) counts as one to upgrade.
fn is_upgrade(ctx: &Ctx<'_>) -> Option<PathBuf> {
    let from = source_dir(ctx).ok()?;
    let bin = ctx.install_dir()?.join("bin");
    let mut differs = false;
    for name in ["tadpole", "tadpoled"] {
        let installed = bin.join(name);
        let source = from.join(name);
        if !is_executable_file(&installed) || !is_executable_file(&source) {
            return None;
        }
        let key = installed.display().to_string();
        if !ctx.manifest.files.iter().any(|f| f.path == key) {
            return None; // not placed by setup: a fresh install over someone's files
        }
        differs |= sha_of(&installed) != sha_of(&source);
    }
    differs.then_some(from)
}

/// Added to the plan and the result of `upgrade-prep` when `--keep-app` leaves the app open.
const APP_STAYS_OPEN: &str = ". The app stays open (--keep-app); restart it when this is done";

// ---- step: upgrade-prep -----------------------------------------------------------------------

pub struct UpgradePrep;

impl Step for UpgradePrep {
    fn id(&self) -> &'static str {
        "upgrade-prep"
    }
    fn check(&self, ctx: &Ctx<'_>) -> Check {
        if is_upgrade(ctx).is_none() {
            return Check::Ok("not an upgrade: nothing to keep".into());
        }
        let freeze = ctx.upgrader.freeze_problems();
        if !freeze.is_empty() {
            return Check::Refuse(problem(
                format!("Not a good moment to upgrade: {}", freeze.join("; ")),
                "Let it finish (or settle it with the version that is installed now), then run `tadpole setup` again. Nothing was changed.",
            ));
        }
        // #435: with --keep-app nothing asks the app to quit, so the plan says so instead.
        let (stop, app) = if ctx.flags.keep_app {
            ("stop the service", APP_STAYS_OPEN)
        } else {
            ("stop the app and the service", "")
        };
        if let Some(prev) = interrupted_upgrade(ctx) {
            return Check::Todo(format!(
                "finish an interrupted upgrade from {} to {}: {stop}, leave the copy of version {} that the first try kept in ~/.tadpole/previous as it is, then replace the programs{app}",
                ctx.manifest.version, ctx.version, prev.version
            ));
        }
        Check::Todo(format!(
            "upgrade from {} to {}: {stop}, keep the old programs and a copy of the service's state in ~/.tadpole/previous (one version only), then replace the programs{app}",
            ctx.manifest.version, ctx.version
        ))
    }
    fn apply(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        let root = previous_dir(ctx)
            .ok_or_else(|| problem("HOME is not set.", "Run setup from a normal terminal."))?;
        let before = ctx.upgrader.snapshot();
        // Stop first: the files are replaced and the agent reloaded only with the old service gone.
        // With --keep-app the app is left running (#435): setup may have been started from it.
        let app_to_quit = ctx
            .manifest
            .app_path
            .clone()
            .filter(|_| !ctx.flags.keep_app);
        if let Some(app) = app_to_quit {
            ctx.services.quit_app(Path::new(&app)).map_err(|e| {
                problem(
                    format!("Could not quit the app: {e}"),
                    "Quit Tadpole yourself, then run setup again.",
                )
            })?;
        }
        if ctx.services.answers() {
            ctx.services.stop_service().map_err(|e| {
                problem(
                    format!("Could not stop the service: {e}"),
                    "Run `tadpole service stop`, then setup again.",
                )
            })?;
        }
        if ctx.services.answers() {
            return Err(problem(
                "Something still answers on the service's socket after stopping it.",
                "Run `tadpole service status`, stop it, then run setup again. Nothing has been replaced.",
            ));
        }
        // #494: an upgrade that was interrupted already kept the complete old set. The installed
        // programs may be a mix of old and new now, so they are NOT copied over it: it stays,
        // and `--rollback` still goes back to it.
        if let Some(prev) = interrupted_upgrade(ctx) {
            let mut record = prev.record.clone();
            record["to_version"] = json!(ctx.version);
            // What is there NOW is what the check compares with: the old service may have run
            // again since the first try (a reboot, launchd), and work done in that time is not
            // a difference. A missing snapshot makes the check skip the comparison, as before.
            record["before"] = before
                .as_ref()
                .map(Snapshot::to_json)
                .unwrap_or(Value::Null);
            write_record(&prev, &record)?;
            return Ok(format!(
                "stopped the service and kept the copy of version {} that the interrupted upgrade made in {}, as it was{}",
                prev.version,
                ctx.tilde(&prev.dir),
                if ctx.flags.keep_app { APP_STAYS_OPEN } else { "" }
            ));
        }
        // One previous version: the older copy goes first.
        let home = ctx.install_dir().expect("checked");
        let version = ctx.manifest.version.clone();
        let _ = fs::remove_dir_all(&root);
        let dir = root.join(&version);
        fs::create_dir_all(dir.join("state")).map_err(|e| {
            problem(
                format!("Cannot create {}: {e}.", dir.display()),
                "Check that your home folder has room.",
            )
        })?;
        for rel in KEPT {
            let src = home.join(rel);
            if src.is_file() {
                copy_checked(&src, &dir.join(rel), 0o755).map_err(|e| {
                    problem(
                        e,
                        "Check that your home folder has room, then run setup again.",
                    )
                })?;
            }
        }
        if let Some(state) = state_dir(ctx) {
            if let Ok(rd) = fs::read_dir(&state) {
                for e in rd.flatten() {
                    let name = e.file_name().to_string_lossy().into_owned();
                    // Files only, and never the socket or the pid of the service just stopped.
                    if e.path().is_file() && !name.ends_with(".sock") && !name.ends_with(".pid") {
                        copy_checked(&e.path(), &dir.join("state").join(&name), 0o600)
                            .map_err(|e| problem(e, "Check that your home folder has room."))?;
                    }
                }
            }
        }
        let prev = Previous {
            dir: dir.clone(),
            version: version.clone(),
            record: Value::Null,
        };
        write_record(
            &prev,
            &json!({
                "from_version": version,
                "to_version": ctx.version,
                "verified": false,
                "before": before.as_ref().map(Snapshot::to_json),
            }),
        )?;
        Ok(format!(
            "stopped the service and kept version {version} in {}{}",
            ctx.tilde(&dir),
            if ctx.flags.keep_app {
                APP_STAYS_OPEN
            } else {
                ""
            }
        ))
    }
    fn verify(&self, ctx: &Ctx<'_>) -> Result<(), Problem> {
        match find_previous(ctx) {
            Some(p) if p.dir.join("bin").is_dir() || p.dir.join("shimbin").is_dir() => Ok(()),
            _ => Err(problem(
                "The copy of the old version is not in ~/.tadpole/previous.",
                "Run setup again.",
            )),
        }
    }
    fn undo(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        if let Some(root) = previous_dir(ctx) {
            let _ = fs::remove_dir_all(root);
        }
        Ok("removed ~/.tadpole/previous".into())
    }
}

// ---- step: upgrade-verify ---------------------------------------------------------------------

pub struct UpgradeVerify;

impl Step for UpgradeVerify {
    fn id(&self) -> &'static str {
        "upgrade-verify"
    }
    fn check(&self, ctx: &Ctx<'_>) -> Check {
        let unverified = find_previous(ctx).is_some_and(|p| p.record["verified"] == json!(false));
        if ctx.flags.no_service && (unverified || upgrade_pending(ctx)) {
            return Check::Skip("not checked: it needs the service (--no-service)".into());
        }
        match find_previous(ctx) {
            Some(p) if p.record["verified"] == json!(false) => Check::Todo(format!(
                "check the new version against version {}: the service answers, doctor has no failing line, the counts and records are as before",
                p.version
            )),
            Some(_) | None if is_upgrade(ctx).is_some() => Check::Todo("check the new version after the upgrade".into()),
            _ => Check::Ok("no upgrade to check".into()),
        }
    }
    fn apply(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        let prev = find_previous(ctx).ok_or_else(|| {
            problem(
                "There is no record of the version before the upgrade.",
                "Run `tadpole doctor`.",
            )
        })?;
        let back = format!(
            "Run `tadpole setup --rollback` to put version {} back.",
            prev.version
        );
        if !ctx.services.answers() {
            return Err(problem("The new service does not answer.", back));
        }
        let failing = ctx.upgrader.doctor_failures();
        if !failing.is_empty() {
            return Err(problem(
                format!("`tadpole doctor` has failing lines: {}", failing.join("; ")),
                back,
            ));
        }
        let before = prev
            .record
            .get("before")
            .filter(|v| !v.is_null())
            .map(Snapshot::from_json);
        if let (Some(before), Some(after)) = (before, ctx.upgrader.snapshot()) {
            let diff = before.differences(&after);
            if !diff.is_empty() {
                return Err(problem(
                    format!(
                        "The new version does not match what was there before: {}",
                        diff.join("; ")
                    ),
                    back,
                ));
            }
        }
        let mut record = prev.record.clone();
        record["verified"] = json!(true);
        write_record(&prev, &record)?;
        ctx.manifest.version = ctx.version.to_string();
        Ok(format!(
            "version {} runs, and what was there before is still there",
            ctx.version
        ))
    }
    fn verify(&self, _ctx: &Ctx<'_>) -> Result<(), Problem> {
        Ok(())
    }
    fn undo(&self, _ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        Ok("nothing to undo".into())
    }
}

// ---- rollback ---------------------------------------------------------------------------------

/// `tadpole setup --rollback`: put the kept version back and start it. The service's state copy
/// is restored only when the old programs cannot run on the state the new service migrated.
pub fn rollback(
    ctx: &mut Ctx<'_>,
    yes: bool,
    dry_run: bool,
    interactive: bool,
    ask: &mut dyn FnMut(&str) -> Result<bool, CliError>,
) -> Result<Output, CliError> {
    let refused = |text: String| Output {
        json: json!({"outcome": "refused", "reason": text}),
        text,
        code: exit::REFUSED,
    };
    // Start from the record on disk: it holds the app path and the files placed.
    if let Some(path) = ctx.manifest_path() {
        if let Ok(Some(existing)) = super::manifest::Manifest::load(&path) {
            ctx.manifest = existing;
            ctx.manifest_on_disk = true;
        }
    }
    let Some(prev) = find_previous(ctx) else {
        return Ok(refused(
            "There is no previous version to go back to (~/.tadpole/previous is empty). Nothing was changed.".into(),
        ));
    };
    let home = ctx
        .install_dir()
        .ok_or_else(|| CliError::Usage("HOME is not set.".into()))?;
    let plan = format!(
        "Roll back to version {}: stop the service, put its programs and shim back from ~/.tadpole/previous/{}, start it, and restore the service's saved state only if the old version cannot start without it.",
        prev.version, prev.version
    );
    if dry_run {
        return Ok(Output::ok(
            json!({"outcome": "would_change", "dry_run": true, "version": prev.version}),
            format!("{plan}\nNothing was changed."),
        ));
    }
    if !yes {
        if !interactive {
            return Err(CliError::Usage(format!("{plan}\nNothing was changed: there is no terminal to ask you, and `--yes` was not given.\nRun it in a terminal, or add `--yes`.")));
        }
        eprintln!("{plan}");
        if !ask("Roll back? [y/N] ")? {
            return Ok(Output::ok(
                json!({"outcome": "declined"}),
                "Nothing was changed.".into(),
            ));
        }
    }
    let fail = |what: String| {
        Output {
        json: json!({"outcome": "failed", "reason": what}),
        text: format!("{what}\nThe old programs are put back as far as it got. Run `tadpole doctor` to see what is left."),
        code: exit::FAILURE,
    }
    };
    if let Some(app) = ctx.manifest.app_path.clone() {
        let _ = ctx.services.quit_app(Path::new(&app));
    }
    if ctx.services.answers() {
        if let Err(e) = ctx.services.stop_service() {
            return Ok(fail(format!("Could not stop the service: {e}")));
        }
    }
    for rel in KEPT {
        let kept = prev.dir.join(rel);
        if kept.is_file() {
            let mode = if rel.ends_with(".conf") { 0o644 } else { 0o755 };
            if let Err(e) = copy_checked(&kept, &home.join(rel), mode) {
                return Ok(fail(e));
            }
            if let Err(p) = record(ctx, &home.join(rel)) {
                return Ok(fail(p.what));
            }
        }
    }
    let daemon = home.join("bin/tadpoled");
    let mut restored_state = false;
    let started = if ctx.flags.no_service {
        Ok(())
    } else {
        ctx.services.start_plain(&daemon)
    };
    if !ctx.flags.no_service && (started.is_err() || !ctx.services.answers()) {
        // The old programs may refuse the newer state: put back the copy taken before.
        if let Some(state) = state_dir(ctx) {
            let _ = ctx.services.stop_service();
            if let Ok(rd) = fs::read_dir(prev.dir.join("state")) {
                for e in rd.flatten() {
                    let _ = fs::copy(e.path(), state.join(e.file_name()));
                    restored_state = true;
                }
            }
        }
        if let Err(e) = ctx.services.start_plain(&daemon) {
            return Ok(fail(format!(
                "The old programs are back but the service did not start: {e}"
            )));
        }
        if !ctx.services.answers() {
            return Ok(fail(
                "The old programs are back but the service does not answer.".into(),
            ));
        }
    }
    ctx.manifest.version = prev.version.clone();
    if let Some(path) = ctx.manifest_path() {
        if let Err(e) = ctx.manifest.save(&path) {
            return Ok(fail(format!("Cannot update ~/.tadpole/install.json: {e}")));
        }
    }
    let mut record = prev.record.clone();
    record["rolled_back"] = json!(true);
    let _ = write_record(&prev, &record);
    let failing = ctx.upgrader.doctor_failures();
    let mut text = format!(
        "Rolled back to version {}.{}\n{}",
        prev.version,
        if restored_state {
            " The old programs would not start on the newer state, so the saved state was put back."
        } else {
            ""
        },
        if ctx.flags.no_service {
            "The service was not started (--no-service)."
        } else {
            "The service is running again."
        }
    );
    if !failing.is_empty() {
        text.push_str(&format!(
            "\n`tadpole doctor` still has failing lines: {}",
            failing.join("; ")
        ));
    }
    Ok(Output::ok(
        json!({"outcome": "rolled_back", "version": prev.version, "state_restored": restored_state, "doctor_failures": failing}),
        text,
    ))
}

// ---- doctor: the installed programs against the ones in the app -------------------------------

/// A doctor line when the programs in `~/.tadpole/bin` are not the ones in the recorded
/// `Tadpole.app` (#259), in plain words with the fix. `None` when they match, or when there is
/// no record, no app or nothing installed to compare. Reads only.
pub fn programs_differ(home: &Path) -> Option<String> {
    let manifest = super::manifest::Manifest::load(&home.join(".tadpole/install.json")).ok()??;
    let app = PathBuf::from(manifest.app_path?);
    let helpers = app.join("Contents/Helpers");
    let mut differing = Vec::new();
    for name in ["tadpole", "tadpoled"] {
        let installed = home.join(".tadpole/bin").join(name);
        let bundled = helpers.join(name);
        if installed.is_file() && bundled.is_file() && sha_of(&installed) != sha_of(&bundled) {
            differing.push(name);
        }
    }
    if differing.is_empty() {
        return None;
    }
    Some(format!(
        "{} in ~/.tadpole/bin {} not the same as {} in {}, so you are running an older or newer version than the app holds. Fix: run `{}/tadpole setup` (it keeps one previous version, and `tadpole setup --rollback` goes back).",
        differing.join(" and "),
        if differing.len() == 1 { "is" } else { "are" },
        if differing.len() == 1 { "the one" } else { "the ones" },
        app.display(),
        helpers.display()
    ))
}

// ---- the real thing ---------------------------------------------------------------------------

/// The real service and repositories. Only `main.rs` builds it; tests never do.
pub struct RealUpgrader<'a> {
    pub client: &'a crate::client::Client,
    pub home: Option<PathBuf>,
}

impl RealUpgrader<'_> {
    fn repos(&self) -> Option<Vec<Value>> {
        let result = self.client.call("repos.list", json!({})).ok()?;
        result.get("repos")?.as_array().cloned()
    }
}

impl Upgrader for RealUpgrader<'_> {
    fn freeze_problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        for repo in self.repos().unwrap_or_default() {
            let name = repo
                .get("display_name")
                .and_then(Value::as_str)
                .unwrap_or("a repository");
            let common = repo.get("common_dir").and_then(Value::as_str).unwrap_or("");
            if repo.get("availability").and_then(Value::as_str) != Some("available") {
                continue;
            }
            if !tadpole_core::clone::recovery::unfinished_creations(Path::new(common)).is_empty() {
                out.push(format!("a worktree creation in {name} did not finish (settle it with the version that is installed now: `tadpole doctor` says how)"));
            }
        }
        out
    }
    fn snapshot(&self) -> Option<Snapshot> {
        let repos = self.repos()?;
        let worktrees = repos
            .iter()
            .filter_map(|r| r.pointer("/counts/worktrees").and_then(Value::as_u64))
            .sum();
        let mut markers = BTreeMap::new();
        for r in &repos {
            if let Some(common) = r.get("common_dir").and_then(Value::as_str) {
                let marker = Path::new(common).join("tadpole/enabled");
                if let Some(sha) = sha_of(&marker) {
                    markers.insert(marker.display().to_string(), sha);
                }
            }
        }
        let installed_at = self.home.as_ref().and_then(|h| {
            fs::read_to_string(h.join("Library/Application Support/Tadpole/installed_at")).ok()
        });
        Some(Snapshot {
            repos: Some(repos.len() as u64),
            worktrees: Some(worktrees),
            installed_at,
            markers,
        })
    }
    fn doctor_failures(&self) -> Vec<String> {
        let probe = crate::restart::Probe {
            home: self.home.clone(),
            app_running: &crate::restart::app_running,
            installed_daemon: self
                .home
                .as_ref()
                .map(|h| h.join(".tadpole/bin/tadpoled"))
                .filter(|p| p.is_file()),
        };
        let path = std::env::var_os("PATH");
        let json = match crate::commands::doctor(self.client, path.as_deref(), None, &probe) {
            Ok(out) => out.json,
            Err(e) => return vec![e.human().replace('\n', " ")],
        };
        json.get("checks")
            .and_then(Value::as_array)
            .map(|checks| {
                checks
                    .iter()
                    .filter(|c| c.get("status").and_then(Value::as_str) == Some("fail"))
                    .map(|c| {
                        format!(
                            "{}: {}",
                            c.get("name").and_then(Value::as_str).unwrap_or(""),
                            c.get("detail")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .replace('\n', " ")
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}
