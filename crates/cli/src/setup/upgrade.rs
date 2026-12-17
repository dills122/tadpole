//! Upgrade and rollback. When `tadpole setup` finds that the programs it would place differ from
//! the installed ones, it follows the order of the cut-over that was measured on 2026-12-08:
//! freeze checks, record BEFORE, stop the app (unless `--keep-app`) and the service (BEFORE
//! anything is replaced), keep one previous version and a copy of the service's state in
//! `~/.tadpole/previous/`, replace the programs (the `binaries` and `shim` steps, which keep the
//! pinned Git), start the service (the daemon alone migrates its state), then verify against
//! BEFORE. A failed check stops with the command that goes back: `tadpole setup --rollback`.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::steps_files::{
    copy_checked, is_executable_file, record, recorded_sha, sha_of, source_dir,
};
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

/// Every kept version with a readable record, by folder name (sorted, so the answer does not
/// depend on the order `read_dir` happens to give).
fn kept_versions(ctx: &Ctx<'_>) -> Vec<Previous> {
    let Some(Ok(rd)) = previous_dir(ctx).map(fs::read_dir) else {
        return Vec::new();
    };
    let mut out: Vec<Previous> = rd
        .flatten()
        .filter_map(|entry| {
            let dir = entry.path();
            let text = fs::read_to_string(dir.join("before.json")).ok()?;
            let record = serde_json::from_str::<Value>(&text).ok()?;
            Some(Previous {
                dir,
                version: entry.file_name().to_string_lossy().into_owned(),
                record,
            })
        })
        .collect();
    out.sort_by(|a, b| a.version.cmp(&b.version));
    out
}

/// The one kept version. `None` when there is none, and when there are several: setup keeps
/// only one, so a second (a copy made by hand, say) makes the choice a guess (audit C F13);
/// [`several_kept`] says so where it matters.
fn find_previous(ctx: &Ctx<'_>) -> Option<Previous> {
    let mut all = kept_versions(ctx);
    (all.len() == 1).then(|| all.remove(0))
}

/// Why setup will not pick a kept version: there is more than one with a record.
fn several_kept(ctx: &Ctx<'_>) -> Option<Problem> {
    let all = kept_versions(ctx);
    (all.len() > 1).then(|| {
        let names: Vec<String> = all.iter().map(|p| format!("`{}`", p.version)).collect();
        problem(
            format!(
                "~/.tadpole/previous holds more than one kept version ({}); setup keeps only one, and will not guess which is the right one.",
                names.join(", ")
            ),
            "Move the folders you made yourself out of ~/.tadpole/previous, then run the command again. Nothing was changed.",
        )
    })
}

/// Moves `install.json` to the version being installed, flushed to the disk, BEFORE the record
/// says the upgrade is done (audit C F13). A stop in between then leaves an upgrade that is not
/// marked done, which the next run checks again; the other order left the old version in
/// `install.json` for good, and the next upgrade kept the new programs under the old name. On
/// an error the engine puts the record in memory, and on disk, back as it was.
fn move_version_forward(ctx: &mut Ctx<'_>) -> Result<(), Problem> {
    ctx.manifest.version = ctx.version.to_string();
    if !ctx.manifest_on_disk {
        return Ok(());
    }
    let Some(path) = ctx.manifest_path() else {
        return Ok(());
    };
    ctx.manifest.save(&path).map_err(|e| {
        problem(
            format!("Cannot update {}: {e}.", ctx.tilde(&path)),
            "Check that your home folder has room, then run setup again.",
        )
    })
}

/// Write the record through a temporary name, flushed to the disk, and a rename, so a crash never
/// leaves a torn `before.json` (a torn one hides the kept version from `find_previous`, and from
/// `--rollback`), and the mark of a rollback under way (#514) survives a power loss.
fn write_record(prev: &Previous, record: &Value) -> Result<(), Problem> {
    let text = serde_json::to_string_pretty(record).unwrap_or_default();
    let tmp = prev.dir.join(".before.json.tmp");
    let written = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all((text + "\n").as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, prev.dir.join("before.json"))
    })();
    written.map_err(|e| {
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
        && record["rolling_back"] != json!(true)
        && record["from_version"] == json!(prev.version)
        && prev.version == ctx.manifest.version
        && whole)
        .then_some(prev)
}

/// #514: why the kept version must not be replaced, when it may be the only complete copy of
/// what the install was. Two signs: the record says a rollback is under way (`rolling_back`,
/// written before the rollback puts the first file back and cleared when it is done), or the
/// installed pair of programs is not the one `install.json` records (a rollback, from this build
/// or an older one, that stopped between two copies: `install.json` only moves at its end).
/// Copying the installed set over the kept one would then destroy the one complete old set and
/// keep a mixed one instead. `None` when there is no kept version with a record, or neither sign.
/// An interrupted upgrade (#494) is handled before this, by `interrupted_upgrade`.
fn kept_copy_at_risk(ctx: &Ctx<'_>) -> Option<Problem> {
    let prev = find_previous(ctx)?;
    let home = ctx.install_dir()?;
    let under_way = prev.record["rolling_back"] == json!(true);
    let mixed = ["bin/tadpole", "bin/tadpoled"].iter().any(|rel| {
        let path = home.join(rel);
        sha_of(&path).as_deref() != recorded_sha(ctx, &path)
    });
    if !under_way && !mixed {
        return None;
    }
    let what = if under_way {
        format!("A rollback to version {} did not finish.", prev.version)
    } else {
        "The programs in ~/.tadpole/bin are not the ones ~/.tadpole/install.json records: a rollback may have stopped half way.".to_string()
    };
    Some(problem(
        format!(
            "{what} ~/.tadpole/previous/{} holds the only complete copy of version {}, so setup leaves it alone.",
            prev.version, prev.version
        ),
        format!(
            "Run `tadpole setup --rollback` to finish putting version {} back, then run setup again to upgrade. Nothing was changed.",
            prev.version
        ),
    ))
}

/// Is an upgrade about to happen in this run? The service steps need to know: the upgrade stops
/// the service, so a service that answers now is not one that will answer afterwards.
pub(super) fn upgrade_pending(ctx: &Ctx<'_>) -> bool {
    is_upgrade(ctx).is_some()
}

// ---- the automatic finish: version order, the `update` object, the hold, the gates (#909) -----

/// Version order, as the app's `SetupNeed.swift` has it since #875: the numbers, then the
/// pre-release by SemVer (a version with one sorts before the same numbers without), then a
/// trailing `-rc<N>` rehearsal sorts before the same version without it, rc numbers numeric.
/// Build metadata (`+...`) is ignored.
pub(crate) fn version_order(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    fn split(v: &str) -> (Vec<&str>, Option<Vec<&str>>, Option<u64>) {
        let mut text = v.split('+').next().unwrap_or(v);
        let mut rc = None;
        if let Some(dash) = text.rfind('-').filter(|&d| d > 0) {
            let tail = &text[dash + 1..];
            if let Some(digits) = tail.strip_prefix("rc") {
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                    if let Ok(n) = digits.parse::<u64>() {
                        rc = Some(n);
                        text = &text[..dash];
                    }
                }
            }
        }
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) => (core, Some(pre.split('.').collect())),
            None => (text, None),
        };
        (core.split('.').collect(), pre, rc)
    }
    fn ident(x: &str, y: &str) -> Ordering {
        match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(m), Ok(n)) => m.cmp(&n),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => x.cmp(y),
        }
    }
    fn list(a: &[&str], b: &[&str]) -> Ordering {
        for (x, y) in a.iter().zip(b) {
            let o = ident(x, y);
            if o != Ordering::Equal {
                return o;
            }
        }
        a.len().cmp(&b.len())
    }
    let (ac, ap, ar) = split(a);
    let (bc, bp, br) = split(b);
    let core = list(&ac, &bc);
    if core != Ordering::Equal {
        return core;
    }
    let pre = match (&ap, &bp) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(p), Some(q)) => list(p, q),
    };
    if pre != Ordering::Equal {
        return pre;
    }
    match (ar, br) {
        (Some(m), Some(n)) => m.cmp(&n),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// The file a rollback writes so that the next automatic finish does not undo it (#909).
pub(crate) const HOLD_FILE: &str = "update-hold.json";

fn hold_path(ctx: &Ctx<'_>) -> Option<PathBuf> {
    ctx.install_dir().map(|d| d.join(HOLD_FILE))
}

/// Is the update to this helper's version held, because the person went back from it?
/// A newer helper is not held: installing another update is a new choice.
pub(super) fn held(ctx: &Ctx<'_>) -> bool {
    hold_path(ctx)
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .is_some_and(|h| h["rolled_back_from"] == json!(ctx.version))
}

/// Write the hold after a finished rollback from `from` to `to`, through a temporary file and a
/// rename, so a crash never leaves half a file.
fn write_hold(ctx: &Ctx<'_>, from: &str, to: &str) -> Result<(), String> {
    let path = hold_path(ctx).ok_or("HOME is not set")?;
    let text = serde_json::to_string_pretty(&json!({
        "schema": 1,
        "rolled_back_from": from,
        "rolled_back_to": to,
        "at": super::manifest::rfc3339_utc(std::time::SystemTime::now()),
    }))
    .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{HOLD_FILE}.tmp-{}", std::process::id()));
    let _ = fs::remove_file(&tmp);
    crate::durable::write_synced(&tmp, format!("{text}\n").as_bytes(), 0o644)
        .and_then(|()| crate::durable::rename_synced(&tmp, &path))
        .map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("cannot write {}: {e}", ctx.tilde(&path))
        })
}

/// Take the hold away: the person chose to update again, or an upgrade finished.
pub(super) fn clear_hold(ctx: &Ctx<'_>) -> Result<(), Problem> {
    let Some(path) = hold_path(ctx) else {
        return Ok(());
    };
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(problem(
            format!("Cannot remove {}: {e}.", ctx.tilde(&path)),
            "Check that your home folder is writable, then run setup again.",
        )),
    }
}

/// The installed programs setup recorded that are no longer the files it placed: missing, not
/// an executable file, or with other bytes. Each with what is wrong, as `~/...` text. A program
/// `install.json` does not list is not looked at (not placed by setup). Read-only.
fn damaged_programs(ctx: &Ctx<'_>) -> Vec<String> {
    let Some(home) = ctx.install_dir() else {
        return Vec::new();
    };
    ["bin/tadpole", "bin/tadpoled", "shimbin/git"]
        .iter()
        .map(|rel| home.join(rel))
        .filter_map(|p| {
            let want = recorded_sha(ctx, &p)?;
            let what = if !p.exists() {
                "is missing"
            } else if !is_executable_file(&p) {
                "is not an executable file"
            } else if sha_of(&p).as_deref() != Some(want) {
                "is not the file Tadpole installed"
            } else {
                return None;
            };
            Some(format!("{} {what}", ctx.tilde(&p)))
        })
        .collect()
}

/// The `update` object of `tadpole --json setup` (finish-updating.md section 13.1). Read-only;
/// `ctx.manifest` must already be the record on disk.
pub(super) fn update_object(ctx: &Ctx<'_>) -> Value {
    let recorded = ctx.manifest_on_disk;
    let interrupted = recorded && interrupted_upgrade(ctx).is_some();
    // A recorded program that is missing or changed is not "nothing to do" either (review of #910):
    // `is_upgrade` cannot compare a file that is not there.
    let pending =
        recorded && (is_upgrade(ctx).is_some() || interrupted || !damaged_programs(ctx).is_empty());
    let direction = pending.then(|| match version_order(&ctx.manifest.version, ctx.version) {
        std::cmp::Ordering::Less => "upgrade",
        std::cmp::Ordering::Greater => "downgrade",
        std::cmp::Ordering::Equal => "same_version",
    });
    json!({
        "pending": pending,
        "from": recorded.then(|| ctx.manifest.version.clone()),
        "to": ctx.version,
        "direction": direction,
        "interrupted": interrupted,
        "held": held(ctx),
    })
}

/// Why `setup --upgrade-only` stops before it changes anything (section 13.2).
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Gate {
    /// Nothing is pending: another run finished it.
    UpToDate,
    /// A person has to decide: the `needs_attention_kind`, and what to tell them.
    Needs(&'static str, Problem),
}

/// The gates of `setup --upgrade-only`, in the order of section 13.2. Read-only; `ctx.manifest`
/// must already be the record on disk. `None`: go ahead.
pub(super) fn upgrade_only_gate(ctx: &Ctx<'_>) -> Option<Gate> {
    if !ctx.manifest_on_disk {
        return Some(Gate::Needs(
            "not_set_up",
            problem(
                "Tadpole is not set up on this Mac, so there is nothing to update.",
                "Run `tadpole setup` (or open the app) to set it up. Nothing was changed.",
            ),
        ));
    }
    let interrupted = interrupted_upgrade(ctx).is_some();
    if let Some(p) = several_kept(ctx) {
        return Some(Gate::Needs("kept_version_blocks", p));
    }
    if !interrupted {
        if let Some(p) = kept_copy_at_risk(ctx) {
            return Some(Gate::Needs("kept_version_blocks", p));
        }
    }
    // Before "up to date": `is_upgrade` cannot compare a recorded program that is missing or
    // not executable, and says "no upgrade" for it (review of #910).
    if !interrupted {
        let damaged = damaged_programs(ctx);
        if !damaged.is_empty() {
            return Some(Gate::Needs(
                "changed_outside_tadpole",
                problem(
                    format!(
                        "{}: something other than Tadpole changed {}.",
                        damaged.join("; "),
                        if damaged.len() == 1 { "it" } else { "them" },
                    ),
                    "Decide whether to put this version's programs in place (run `tadpole setup` in Terminal: it shows every step first), or find out what changed them. Nothing was changed.",
                ),
            ));
        }
    }
    if !interrupted && is_upgrade(ctx).is_none() {
        return Some(Gate::UpToDate);
    }
    if held(ctx) && !ctx.flags.release_hold {
        return Some(Gate::Needs(
            "held_after_rollback",
            problem(
                format!(
                    "You went back from version {} with `tadpole setup --rollback`, so Tadpole does not update its programs to it again by itself.",
                    ctx.version
                ),
                "Choose Update now in the app (or run `tadpole setup --upgrade-only --release-hold`) when you want this version again. Nothing was changed.",
            ),
        ));
    }
    if !interrupted
        && version_order(&ctx.manifest.version, ctx.version) == std::cmp::Ordering::Greater
    {
        return Some(Gate::Needs(
            "downgrade",
            problem(
                format!(
                    "The installed programs are version {}, newer than this one ({}). Finishing would go backwards.",
                    ctx.manifest.version, ctx.version
                ),
                "To go back a version on purpose, use `tadpole setup --rollback`. Or install the newer app again. Nothing was changed.",
            ),
        ));
    }
    if ctx.flags.git.is_none() {
        let conf = ctx.install_dir().map(|d| d.join("shimbin/git-shim.conf"));
        let pin = conf
            .and_then(|c| fs::read_to_string(c).ok())
            .and_then(|t| super::steps_files::conf_pin(&t));
        if let Some(pin) = pin {
            if !is_executable_file(Path::new(&pin)) {
                return Some(Gate::Needs(
                    "pinned_git_missing",
                    problem(
                        format!("The Git that Tadpole's Git helper uses ({pin}) is no longer there."),
                        "Choose which Git to use (in the app, or run `tadpole setup --upgrade-only --git <path>`). Nothing was changed.",
                    ),
                ));
            }
        }
    }
    None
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

/// Did an earlier call (`setup --only upgrade-prep`) already prepare this upgrade, and is it
/// still safe to replace the programs? Read-only. Yes when the old version is kept whole for
/// this very target version (the record `upgrade-prep` writes) and nothing answers on the
/// service socket: the preparation stops the service, so one that answers again (started by
/// launchd, a reboot or a person) has not been stopped for these files. `--only` uses this to
/// tell a prepared upgrade from one that still has to be prepared; the step itself is unchanged.
pub(super) fn prep_done(ctx: &Ctx<'_>) -> bool {
    is_upgrade(ctx).is_some()
        && interrupted_upgrade(ctx).is_some_and(|p| p.record["to_version"] == json!(ctx.version))
        && !ctx.services.answers()
}

/// Was the kept copy made by an upgrade run without the service (`--no-service`) for this target
/// version, with the programs now replaced? Then no check ever ran or can run for it, and an
/// `--only upgrade-verify` call has to finish what the whole run does: record the version as
/// installed but not checked. An unverified record from a run with the service (a check that
/// failed, or never ran) is not that: only the service can settle it.
fn prepared_without_service(ctx: &Ctx<'_>) -> bool {
    is_upgrade(ctx).is_none()
        && find_previous(ctx).is_some_and(|p| {
            p.record["verified"] == json!(false)
                && p.record["prepared_without_service"] == json!(true)
                && p.record["to_version"] == json!(ctx.version)
        })
}

/// Added to the plan and the result of `upgrade-prep` when `--keep-app` leaves the app open.
const APP_STAYS_OPEN: &str = ". The app stays open (--keep-app); restart it when this is done";

// ---- step: upgrade-prep -----------------------------------------------------------------------

/// Keep the one previous version in `root`: the old programs, the shim and its config, and a
/// copy of the service's state, then the record. The service is already stopped.
fn keep_previous(ctx: &Ctx<'_>, root: &Path, before: Option<&Snapshot>) -> Result<String, Problem> {
    // One previous version: the older copy goes first.
    let home = ctx.install_dir().expect("checked");
    let version = ctx.manifest.version.clone();
    let _ = fs::remove_dir_all(root);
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
            "prepared_without_service": ctx.flags.no_service,
            "before": before.map(Snapshot::to_json),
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

/// After `upgrade-prep` stopped the service and failed before any program was replaced: start
/// the old service again from the untouched programs, and say so in `p`. `true` when it answers.
fn restart_old(ctx: &Ctx<'_>, p: &mut Problem) -> bool {
    let Some(daemon) = ctx.install_dir().map(|d| d.join("bin/tadpoled")) else {
        return false;
    };
    let what = p.what.trim_end().trim_end_matches('.').to_string();
    match ctx.services.start_plain(&daemon) {
        Ok(()) if ctx.services.answers() => {
            p.what = format!("{what}. Nothing was replaced; the old service was started again.");
            true
        }
        Ok(()) => {
            p.what = format!("{what}. Nothing was replaced; the old service was started again but does not answer.");
            false
        }
        Err(e) => {
            p.what = format!(
                "{what}. Nothing was replaced; the old service could not be started again: {e}"
            );
            false
        }
    }
}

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
        if let Some(p) = several_kept(ctx) {
            return Check::Refuse(p);
        }
        if let Some(prev) = interrupted_upgrade(ctx) {
            return Check::Todo(format!(
                "finish an interrupted upgrade from {} to {}: {stop}, leave the copy of version {} that the first try kept in ~/.tadpole/previous as it is, then replace the programs{app}",
                ctx.manifest.version, ctx.version, prev.version
            ));
        }
        if let Some(p) = kept_copy_at_risk(ctx) {
            return Check::Refuse(p);
        }
        Check::Todo(format!(
            "upgrade from {} to {}: {stop}, keep the old programs and a copy of the service's state in ~/.tadpole/previous (one version only), then replace the programs{app}",
            ctx.manifest.version, ctx.version
        ))
    }
    fn apply(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        let root = previous_dir(ctx)
            .ok_or_else(|| problem("HOME is not set.", "Run setup from a normal terminal."))?;
        if let Some(p) = several_kept(ctx) {
            return Err(p);
        }
        // #514: never replace a kept copy that may be the only complete one (the check refused
        // already; this holds even if the step is run without it).
        if interrupted_upgrade(ctx).is_none() {
            if let Some(p) = kept_copy_at_risk(ctx) {
                return Err(p);
            }
        }
        let before = ctx.upgrader.snapshot();
        // Stop first: the files are replaced and the agent reloaded only with the old service gone.
        // With --keep-app the app is left running (#435): setup may have been started from it.
        let app_to_quit = ctx
            .manifest
            .app_path
            .clone()
            .filter(|_| !ctx.flags.keep_app);
        if let Some(app) = app_to_quit {
            if let Err(e) = ctx.services.quit_app(Path::new(&app)) {
                ctx.prep_failure = Some(super::PrepFailure::AppDidNotQuit);
                return Err(problem(
                    format!("Could not quit the app: {e}"),
                    "Quit Tadpole yourself, then run setup again.",
                ));
            }
        }
        let was_running = ctx.services.answers();
        if was_running {
            if let Err(e) = ctx.services.stop_service() {
                ctx.prep_failure = Some(super::PrepFailure::NotStopped);
                return Err(problem(
                    format!("Could not stop the service: {e}"),
                    "Run `tadpole service stop`, then setup again.",
                ));
            }
        }
        ctx.emit(json!({"event": "waiting", "id": "upgrade-prep", "for": "service_stop"}));
        if let Err(why) = ctx.services.wait_stopped() {
            ctx.prep_failure = Some(super::PrepFailure::NotStopped);
            return Err(problem(
                why,
                "Run `tadpole service status`, stop the reported process, then run setup again. Nothing has been replaced.",
            ));
        }
        // #494: an upgrade that was interrupted already kept the complete old set. The installed
        // programs may be a mix of old and new now, so they are NOT copied over it: it stays,
        // and `--rollback` still goes back to it. Its programs may be mixed, so a failure here
        // does not start them again.
        if let Some(prev) = interrupted_upgrade(ctx) {
            let mut record = prev.record.clone();
            record["to_version"] = json!(ctx.version);
            record["prepared_without_service"] = json!(ctx.flags.no_service);
            // What is there NOW is what the check compares with: the old service may have run
            // again since the first try (a reboot, launchd), and work done in that time is not
            // a difference. A missing snapshot makes the check skip the comparison, as before.
            record["before"] = before
                .as_ref()
                .map(Snapshot::to_json)
                .unwrap_or(Value::Null);
            if let Err(p) = write_record(&prev, &record) {
                ctx.prep_failure = Some(super::PrepFailure::AfterStop { restarted: false });
                return Err(p);
            }
            return Ok(format!(
                "stopped the service and kept the copy of version {} that the interrupted upgrade made in {}, as it was{}",
                prev.version,
                ctx.tilde(&prev.dir),
                if ctx.flags.keep_app { APP_STAYS_OPEN } else { "" }
            ));
        }
        match keep_previous(ctx, &root, before.as_ref()) {
            Ok(done) => Ok(done),
            Err(mut p) => {
                // #909: nothing was replaced yet, so the old programs are whole. Start the old
                // service again rather than leave Git without it until the next run.
                let restarted = was_running && !ctx.flags.no_service && restart_old(ctx, &mut p);
                ctx.prep_failure = Some(super::PrepFailure::AfterStop { restarted });
                Err(p)
            }
        }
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
        // Audit C F8: an upgrade made in this run without the service is recorded as installed
        // but not checked (`verified: "skipped"`), so the next upgrade keeps this version, not the
        // one before it. An unverified record from an earlier run (a check that failed, or never
        // ran) is left as it is: only the service can settle it.
        if ctx.flags.no_service && upgrade_pending(ctx) {
            return Check::Todo(format!(
                "not checked: it needs the service (--no-service). Record version {} as installed but not checked",
                ctx.version
            ));
        }
        if ctx.flags.no_service && unverified {
            // The programs were replaced by an earlier call of a run without the service, which
            // is how `--only` splits an upgrade: this call settles that run, as a whole run would.
            if prepared_without_service(ctx) {
                return Check::Todo(format!(
                    "not checked: it needs the service (--no-service). Record version {} as installed but not checked",
                    ctx.version
                ));
            }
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
        if ctx.flags.no_service {
            // Only reached when this run made the upgrade, or an earlier call of a run without
            // the service prepared it (see `check`).
            let mut record = prev.record.clone();
            record["verified"] = json!("skipped");
            // #909: the hold goes first; a failure to remove it leaves nothing half recorded.
            clear_hold(ctx)?;
            move_version_forward(ctx)?;
            write_record(&prev, &record)?;
            return Ok(format!(
                "version {} is installed but not checked: that needs the service (--no-service). `tadpole setup --rollback` puts version {} back",
                ctx.version, prev.version
            ));
        }
        // A check with the service is being tried: whatever comes of it, the record no longer
        // belongs to a run without the service, so a later `--no-service` run cannot settle it.
        let mut prev = prev;
        if prev.record["prepared_without_service"] == json!(true) {
            prev.record["prepared_without_service"] = json!(false);
            write_record(&prev, &prev.record)?;
        }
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
        // #909: an upgrade that went through is the person's choice of this version again. The
        // hold goes BEFORE the version moves forward and the kept record says "verified": a
        // failure to remove it then leaves an unverified upgrade that the next run finishes.
        clear_hold(ctx)?;
        move_version_forward(ctx)?;
        let mut record = prev.record.clone();
        record["verified"] = json!(true);
        write_record(&prev, &record)?;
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

/// What the old service prints when the registry was migrated by a newer build (the daemon's
/// `RegistryError::SchemaTooNew`, the last line of the start error). The one sign, short of the
/// person asking with `--restore-state`, that the old version needs the saved state (#513). A
/// slow start or any other error is doubt, not proof, and leaves the state as it is.
const SCHEMA_TOO_NEW: &str = "is newer than this build supports";

/// The end of the temporary names the saved state is staged under, beside the live files.
const RESTORING: &str = ".rollback-restore";

/// The files of a state folder that are copied: files only, never the socket or the pid of a
/// service, and never a temporary file of a copy or of a restore.
fn state_files(dir: &Path) -> std::io::Result<Vec<(String, PathBuf)>> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        let temporary =
            name.starts_with('.') && (name.ends_with(RESTORING) || name.contains(".tmp-"));
        if e.path().is_file() && !name.ends_with(".sock") && !name.ends_with(".pid") && !temporary {
            out.push((name, e.path()));
        }
    }
    out.sort();
    Ok(out)
}

/// `copy_checked`, then the copy is flushed to the disk: a state copy is what a person goes back
/// to, so it must survive a power loss.
fn copy_synced(src: &Path, dst: &Path) -> Result<(), String> {
    copy_checked(src, dst, 0o600)?;
    fs::File::open(dst)
        .and_then(|f| f.sync_all())
        .map_err(|e| format!("Cannot flush {} to the disk: {e}.", dst.display()))
}

/// Flush a folder's names (the files just made or renamed in it). Best effort: not every file
/// system can flush a folder, and the files themselves are flushed already.
fn sync_dir(dir: &Path) {
    if let Ok(f) = fs::File::open(dir) {
        let _ = f.sync_all();
    }
}

/// `dir/base`, or `dir/base-2`, `-3` and so on: the first name not taken. A copy kept by an
/// earlier rollback is never overwritten.
fn free_name(dir: &Path, base: &str) -> PathBuf {
    let mut n = 1;
    loop {
        let path = if n == 1 {
            dir.join(base)
        } else {
            dir.join(format!("{base}-{n}"))
        };
        if fs::symlink_metadata(&path).is_err() {
            return path;
        }
        n += 1;
    }
}

/// #513: put the service's state saved before the upgrade back, and return where the state as it
/// was is kept. In order: stop the service and make sure nothing answers; copy every file of the
/// current state, checked and flushed, to a new folder in the kept version
/// (`state-at-rollback`); copy the saved files beside the live ones under temporary names,
/// checked and flushed; and only then change the live state: remove the database's `-wal`,
/// `-shm` and `-journal` files that the saved set does not have (beside the old registry, SQLite
/// would apply the newer version's changes to it), and rename each saved file into place. Any
/// error before that last part leaves the live state as it was; every error says what happened.
fn restore_state(ctx: &Ctx<'_>, prev: &Previous) -> Result<PathBuf, String> {
    const UNCHANGED: &str = "The service's state was not changed.";
    let state = state_dir(ctx).ok_or_else(|| format!("HOME is not set. {UNCHANGED}"))?;
    let saved_dir = prev.dir.join("state");
    let saved = state_files(&saved_dir).map_err(|e| {
        format!(
            "Cannot read the saved state in {}: {e}. {UNCHANGED}",
            ctx.tilde(&saved_dir)
        )
    })?;
    if saved.is_empty() {
        return Err(format!(
            "There is no saved state in {}. {UNCHANGED}",
            ctx.tilde(&saved_dir)
        ));
    }
    // 1. Nothing may have the state open.
    ctx.services
        .stop_service()
        .map_err(|e| format!("Could not stop the service: {e}. {UNCHANGED}"))?;
    ctx.services
        .wait_stopped()
        .map_err(|why| format!("{why} {UNCHANGED}"))?;
    // 2. Keep the state as it is now.
    let live = state_files(&state)
        .map_err(|e| format!("Cannot read {}: {e}. {UNCHANGED}", ctx.tilde(&state)))?;
    let keep = free_name(&prev.dir, "state-at-rollback");
    for (name, path) in &live {
        copy_synced(path, &keep.join(name)).map_err(|e| {
            format!(
                "Cannot keep a copy of the current state: {e} {UNCHANGED} The part copied so far is in {}.",
                ctx.tilde(&keep)
            )
        })?;
    }
    sync_dir(&keep);
    sync_dir(&prev.dir);
    // 3. Stage the saved files beside the live ones.
    let mut staged: Vec<(&str, PathBuf)> = Vec::new();
    let unstage = |staged: &[(&str, PathBuf)]| {
        for (_, tmp) in staged {
            let _ = fs::remove_file(tmp);
        }
    };
    for (name, path) in &saved {
        let tmp = state.join(format!(".{name}{RESTORING}"));
        staged.push((name, tmp.clone()));
        if let Err(e) = copy_synced(path, &tmp) {
            unstage(&staged);
            return Err(format!(
                "Cannot put the saved state back: {e} {UNCHANGED} A copy of it is also in {}.",
                ctx.tilde(&keep)
            ));
        }
    }
    // 4. Only now does the live state change.
    let partly = |what: String| {
        unstage(&staged);
        format!(
            "{what} The saved state was not fully put back. The state as it was is kept in {}.",
            ctx.tilde(&keep)
        )
    };
    for (name, path) in &live {
        let sidecar = ["-wal", "-shm", "-journal"]
            .iter()
            .any(|end| name.ends_with(end));
        if sidecar && !saved.iter().any(|(n, _)| n == name) {
            fs::remove_file(path)
                .map_err(|e| partly(format!("Cannot remove {}: {e}.", ctx.tilde(path))))?;
        }
    }
    for (name, tmp) in &staged {
        fs::rename(tmp, state.join(name))
            .map_err(|e| partly(format!("Cannot put {name} back: {e}.")))?;
    }
    sync_dir(&state);
    Ok(keep)
}

/// What the record holds that the kept version does not know, said before the question (audit
/// G10): an older `tadpole setup` (0.1.0-alpha.1) rewrites `install.json` without the launcher
/// records, `by_launchers` and `created`. Whether it knows them is read from the kept `tadpole`
/// program itself: a build that reads them carries the field name `by_launchers`. `None` when
/// nothing would be lost, or the kept program cannot be read.
fn forgets_records(ctx: &Ctx<'_>, prev: &Previous) -> Option<String> {
    let m = &ctx.manifest;
    let by_launchers = m.path_line.as_ref().is_some_and(|p| p.by_launchers);
    let created = m.path_line.as_ref().filter(|p| p.created);
    if m.launchers.is_empty() && !by_launchers && created.is_none() {
        return None;
    }
    let program = fs::read(prev.dir.join("bin/tadpole")).ok()?;
    if program.windows(12).any(|w| w == b"by_launchers") {
        return None;
    }
    let mut lost = Vec::new();
    if !m.launchers.is_empty() || by_launchers {
        let names: Vec<&str> = m
            .launchers
            .keys()
            .map(|id| crate::launchers::display_name(id))
            .collect();
        lost.push(if names.is_empty() {
            "that `tadpole launchers setup` added the PATH line".to_string()
        } else {
            format!(
                "the programs `tadpole launchers setup` wired ({})",
                names.join(", ")
            )
        });
    }
    if let Some(p) = created {
        lost.push(format!(
            "that Tadpole created {} for the PATH line",
            ctx.tilde(Path::new(&p.file))
        ));
    }
    Some(format!(
        "Version {} does not keep {} in ~/.tadpole/install.json: once its `tadpole setup` saves that file again, the record no longer says so (the PATH line itself stays, as setup's). To keep it recorded, stay on this version, or run `tadpole launchers undo all` first.",
        prev.version,
        lost.join(", or ")
    ))
}

/// `tadpole setup --retire-rollback` (#871, option C): stop keeping the previous version for
/// `--rollback`, by moving its folder to `~/.tadpole/retired/`, never deleting it. Needed
/// before a shell-record write when the kept helper would lose the record (0.1.0-alpha.1).
/// Moving the folder back restores the rollback.
pub fn retire(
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
    if let Some(path) = ctx.manifest_path() {
        match super::manifest::Manifest::load(&path) {
            Ok(Some(existing)) => {
                ctx.manifest = existing;
                ctx.manifest_on_disk = true;
            }
            Ok(None) => {}
            Err(why) => {
                return Ok(refused(format!(
                    "Cannot read the install record: {why}. Check ~/.tadpole/install.json with the version that wrote it. Nothing was changed."
                )))
            }
        }
    }
    if let Some(p) = several_kept(ctx) {
        return Ok(refused(format!("{} {}", p.what, p.fix)));
    }
    let Some(prev) = find_previous(ctx) else {
        return Ok(refused(
            "No previous version is kept for rollback (~/.tadpole/previous is empty). Nothing was changed.".into(),
        ));
    };
    // Unfinished means what `interrupted_upgrade` and the verify step mean: an upgrade not
    // checked yet (`verified: false`) or a rollback under way. An upgrade made without the
    // service is settled as `verified: "skipped"` and nothing will revisit it, so it counts as
    // done (#871 review).
    let unfinished = |p: &Previous| {
        p.record["verified"] == json!(false) || p.record["rolling_back"] == json!(true)
    };
    let finish = "The last upgrade or rollback has not finished. Run `tadpole setup` (or `tadpole setup --rollback` again) to finish it first. Nothing was changed.";
    if unfinished(&prev) {
        return Ok(refused(finish.into()));
    }
    let Some(home) = ctx.install_dir() else {
        return Err(CliError::Usage("HOME is not set.".into()));
    };
    let stamp = super::manifest::rfc3339_utc(std::time::SystemTime::now()).replace([':', '-'], "");
    let dest = home
        .join("retired")
        .join(format!("{}-{stamp}", prev.version));
    let plan = format!(
        "Stop keeping version {v} for `tadpole setup --rollback`: move {} to {}. You can no longer roll back to {v} with setup; moving the folder back restores that. Nothing else changes.",
        ctx.tilde(&prev.dir),
        ctx.tilde(&dest),
        v = prev.version
    );
    let doc = |outcome: &str| json!({"outcome": outcome, "dry_run": dry_run, "version": prev.version, "retired_to": dest.display().to_string()});
    if dry_run {
        return Ok(Output::ok(
            doc("would_change"),
            format!("{plan}\nNothing was changed."),
        ));
    }
    if !yes {
        if !interactive {
            return Err(CliError::Usage(format!("{plan}\nNothing was changed: there is no terminal to ask you, and `--yes` was not given.\nRun it in a terminal, or add `--yes`.")));
        }
        eprintln!("{plan}");
        if !ask("Stop keeping it? [y/N] ")? {
            return Ok(Output::ok(
                json!({"outcome": "declined"}),
                "Nothing was changed.".into(),
            ));
        }
    }
    let _held = match super::lock_and_recheck(ctx) {
        Ok(held) => held,
        Err(why) => {
            return Ok(Output {
                json: json!({"outcome": "stopped", "reason": why}),
                text: format!("Stopped: {why} Nothing was changed. Run `tadpole setup --retire-rollback` again to see the new plan."),
                code: exit::FAILURE,
            })
        }
    };
    match find_previous(ctx) {
        Some(now) if now.dir == prev.dir && now.record == prev.record && !unfinished(&now) => {}
        _ => {
            return Ok(Output {
                json: json!({"outcome": "stopped", "reason": "the kept version changed"}),
                text: "Stopped: ~/.tadpole/previous changed after this plan was made. Nothing was changed. Run `tadpole setup --retire-rollback` again to see the new plan.".into(),
                code: exit::FAILURE,
            })
        }
    }
    let moved = (|| {
        let retired = home.join("retired");
        fs::create_dir_all(&retired)?;
        fs::rename(&prev.dir, &dest)?;
        fs::File::open(&retired)?.sync_all()?;
        fs::File::open(prev.dir.parent().unwrap_or(&home))?.sync_all()
    })();
    if let Err(e) = moved {
        return Ok(Output {
            json: json!({"outcome": "failed", "reason": e.to_string()}),
            text: format!(
                "Could not move {}: {}. Check ~/.tadpole/previous and ~/.tadpole/retired.",
                ctx.tilde(&prev.dir),
                super::manifest::plain(&e)
            ),
            code: exit::FAILURE,
        });
    }
    Ok(Output::ok(
        doc("retired"),
        format!(
            "Version {} is no longer kept for rollback. Its copy is in {}.",
            prev.version,
            ctx.tilde(&dest)
        ),
    ))
}

/// What a rollback does with the shell records when the kept helper cannot read version 2
/// but keeps launcher entries it does not know (#871, owner decision 2026-12-15, option B).
struct Handover {
    /// Files whose PATH line stays in place, recorded in the carrier entry.
    carried: Vec<String>,
    /// Files whose Tadpole-written line is removed first (`--remove-added-shell-lines`).
    removed: Vec<String>,
    /// The single line that goes back into `path_line`, if any.
    single: Option<String>,
}

/// `None` when the record needs no conversion for the kept helper. `Err` (plain words) when
/// the kept helper would lose part of the record, or the records cannot be converted.
fn handover(
    m: &super::manifest::Manifest,
    kept_cli: &Path,
    remove_added: bool,
) -> Result<Option<Handover>, String> {
    use super::manifest::{self, records::Origin, Need};
    let reads = manifest::reads_shell_records(kept_cli);
    let keeps = manifest::keeps_newer_entries(kept_cli);
    let keep = "the previous version cannot keep the recorded PATH lines. Stay on this version.";
    let needed = match m.need() {
        Need::Nothing => false,
        Need::Keeper if reads || keeps => false,
        Need::Reader if reads => false,
        Need::Reader if keeps => true,
        _ => return Err(keep.into()),
    };
    if !needed {
        if remove_added {
            return Err("there are no newer PATH lines for this rollback to remove; leave out --remove-added-shell-lines.".into());
        }
        return Ok(None);
    }
    let mut records = m.shell_records();
    let split = records.split()?;
    let removed: Vec<String> = if remove_added {
        records
            .lines
            .iter()
            .filter(|(_, l)| l.origin == Origin::Tadpole)
            .map(|(f, _)| f.clone())
            .collect()
    } else {
        Vec::new()
    };
    for file in &removed {
        records.lines.remove(file);
        records.launchers.retain(|_, d| {
            d.files.remove(file);
            !d.files.is_empty() || d.unresolved.is_some()
        });
    }
    let mut after = m.clone();
    after.records = Some(records);
    after.project_v1()?;
    let carried = if after.carried() {
        after
            .shell_records()
            .lines
            .into_iter()
            .filter(|(_, l)| l.origin != Origin::Legacy)
            .map(|(f, _)| f)
            .collect()
    } else {
        Vec::new()
    };
    Ok(Some(Handover {
        carried,
        removed,
        single: split.path_line.map(|p| p.file),
    }))
}

impl Handover {
    fn files(ctx: &Ctx<'_>, files: &[String]) -> String {
        files
            .iter()
            .map(|f| ctx.tilde(Path::new(f)))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn describe(&self, ctx: &Ctx<'_>, version: &str) -> String {
        let mut text = String::new();
        if !self.removed.is_empty() {
            text.push_str(&format!(
                "Before that, remove exactly the PATH line Tadpole added to {} (--remove-added-shell-lines), and only if it is still exactly that line. ",
                Self::files(ctx, &self.removed)
            ));
        }
        if let Some(single) = &self.single {
            text.push_str(&format!(
                "Version {version} keeps recording the PATH line in {}. ",
                ctx.tilde(Path::new(single))
            ));
        }
        if self.carried.is_empty() {
            text.push_str(&format!(
                "The install record is written in the layout version {version} reads, before any program is put back."
            ));
        } else {
            text.push_str(&format!(
                "The PATH lines in {} stay in place and stay recorded, in the layout version {version} reads, written before any program is put back. Version {version} keeps that record but cannot change it: its `tadpole uninstall` and `tadpole launchers` refuse until you update to this version again. To take {} out as part of the rollback instead, add --remove-added-shell-lines (a line Tadpole did not write stays).",
                Self::files(ctx, &self.carried),
                if self.carried.len() == 1 { "that line" } else { "those lines" }
            ));
        }
        text
    }

    /// The manual way out, printed once the older version is back.
    fn afterwards(&self, ctx: &Ctx<'_>, version: &str) -> String {
        format!(
            "Version {version} cannot change the PATH records for {}. To change or remove them, or to uninstall, update to the newer Tadpole again (open its app, or run its `tadpole setup`) and use its `tadpole uninstall` or `tadpole launchers undo`. To remove Tadpole by hand instead: delete the lines ending in `# added by Tadpole` from {}{}, quit Tadpole, then remove ~/.tadpole.",
            Self::files(ctx, &self.carried),
            Self::files(ctx, &self.carried),
            self.single
                .as_ref()
                .map(|s| format!(" and {}", ctx.tilde(Path::new(s))))
                .unwrap_or_default()
        )
    }

    fn json(&self) -> Value {
        json!({"layout": 1, "carried": self.carried, "removed": self.removed, "single": self.single})
    }

    /// Under the record lock: remove what was chosen, then write the version-1 record.
    fn apply(
        &self,
        home: &Path,
        path: &Path,
        m: &mut super::manifest::Manifest,
    ) -> Result<(), String> {
        if !self.removed.is_empty() {
            let removals =
                crate::setup::shell_inventory::write::retractions(home, m, &self.removed)?;
            for r in removals {
                r.run(home, m)?;
            }
        }
        m.project_v1()?;
        if self.carried.is_empty() == m.carried() {
            return Err("The PATH records changed while the rollback ran.".into());
        }
        m.save(path).map_err(|e| {
            format!(
                "Cannot write ~/.tadpole/install.json for the older version: {}.",
                super::manifest::plain(&e)
            )
        })
    }
}

/// `tadpole setup --rollback`: put the kept version back and start it. The service's state copy
/// is put back only when the old service says the state is too new for it, or when the person
/// asks (`--restore-state`), and always after keeping a copy of the state as it is (#513).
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
        match super::manifest::Manifest::load(&path) {
            Ok(Some(existing)) => {
                ctx.manifest = existing;
                ctx.manifest_on_disk = true;
            }
            Ok(None) => {}
            Err(why) => {
                return Ok(refused(format!(
                    "Cannot read the install record: {why}. Check ~/.tadpole/install.json with the version that wrote it. Nothing was changed."
                )))
            }
        }
    }
    if let Some(p) = several_kept(ctx) {
        return Ok(refused(format!("{} {}", p.what, p.fix)));
    }
    let Some(prev) = find_previous(ctx) else {
        return Ok(refused(
            "There is no previous version to go back to (~/.tadpole/previous is empty). Nothing was changed.".into(),
        ));
    };
    let home = ctx
        .install_dir()
        .ok_or_else(|| CliError::Usage("HOME is not set.".into()))?;
    let kept_cli = prev.dir.join("bin/tadpole");
    let remove_added = ctx.flags.remove_added_shell_lines;
    let handing = match handover(&ctx.manifest, &kept_cli, remove_added) {
        Ok(h) => h,
        Err(why) => {
            return Ok(refused(format!(
                "Cannot roll back: {why} Nothing was changed."
            )))
        }
    };
    let plan = format!(
        "Roll back to version {}: stop the service, put its programs and shim back from ~/.tadpole/previous/{}, and start it. The service's state is left as it is, unless {}; then a copy of it is kept in ~/.tadpole/previous/{}/ first, and the state saved before the upgrade is put back.",
        prev.version,
        prev.version,
        if ctx.flags.restore_state {
            "you asked for the saved state (--restore-state)"
        } else {
            "the old version says it is too new for it"
        },
        prev.version
    );
    let warning = forgets_records(ctx, &prev);
    let plan = match &warning {
        Some(w) => format!("{plan}\n{w}"),
        None => plan,
    };
    let plan = match &handing {
        Some(h) => format!("{plan}\n{}", h.describe(ctx, &prev.version)),
        None => plan,
    };
    if dry_run {
        let mut json = json!({"outcome": "would_change", "dry_run": true, "version": prev.version});
        if let Some(w) = &warning {
            json["warning"] = json!(w);
        }
        if let Some(h) = &handing {
            json["shell_records"] = h.json();
        }
        return Ok(Output::ok(json, format!("{plan}\nNothing was changed.")));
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
    // Under the record lock from here to the record's last write, and only from the record the
    // plan was made from (#581 item 1, audit G2 (c)): a `tadpole launchers setup` that ran while
    // the question was open would otherwise lose its entry to the save at the end.
    let _held = match super::lock_and_recheck(ctx) {
        Ok(held) => held,
        Err(why) => {
            return Ok(Output {
                json: json!({"outcome": "stopped", "reason": why}),
                text: format!("Stopped: {why} Nothing was changed. Run `tadpole setup --rollback` again to see the new plan."),
                code: exit::FAILURE,
            })
        }
    };
    // The plan was made from the record still on disk (the lock above checked it): the same
    // answer again, or stop.
    let handing = match handover(&ctx.manifest, &kept_cli, remove_added) {
        Ok(h) => h,
        Err(why) => {
            return Ok(refused(format!(
                "Cannot roll back: {why} Nothing was changed."
            )))
        }
    };
    let fail = |what: String, state_restored: bool| {
        Output {
        json: json!({"outcome": "failed", "reason": what, "state_restored": state_restored}),
        text: format!("{what}\nThe old programs are put back as far as it got. Run `tadpole doctor` to see what is left."),
        code: exit::FAILURE,
    }
    };
    // #546: the app says no while a setup or a removal runs in it, or while a downloaded update waits for an answer (a
    // quit then would install it). Going on anyway would stop the service under that work, so stop here, unchanged.
    // #909: with --keep-app the app ran this itself ("Go back") and guards its own work.
    if let Some(app) = ctx
        .manifest
        .app_path
        .clone()
        .filter(|_| !ctx.flags.keep_app)
    {
        if let Err(e) = ctx.services.quit_app(Path::new(&app)) {
            return Ok(refused(format!(
                "The app did not quit ({e}). It may be setting up or removing something, or it may have just cancelled a downloaded update so that quitting would not install it. Nothing was changed.\nLet that finish, quit Tadpole, then run `tadpole setup --rollback` again."
            )));
        }
    }
    if ctx.services.answers() {
        if let Err(e) = ctx.services.stop_service() {
            return Ok(refused(format!("Could not stop the service: {e}\nNothing has been replaced. Run `tadpole service status`, then try rollback again.")));
        }
    }
    if let Err(why) = ctx.services.wait_stopped() {
        return Ok(refused(format!("{why} Nothing has been replaced. Run `tadpole service status`, stop the reported process, then try rollback again.")));
    }
    // #871: hand the kept version a record it keeps, before any program is put back. An
    // interrupted rollback then leaves a record that both versions read.
    if let Some(h) = &handing {
        let (Some(user_home), Some(path)) = (ctx.home.clone(), ctx.manifest_path()) else {
            return Ok(refused("HOME is not set. Nothing was changed.".into()));
        };
        if let Err(what) = h.apply(&user_home, &path, &mut ctx.manifest) {
            return Ok(Output {
                json: json!({"outcome": "failed", "reason": what, "state_restored": false, "programs_restored": false}),
                text: format!("{what}\nNo program was put back, and this version is still installed. The service was stopped: start it with `tadpole service start`, or run `tadpole setup --rollback` again to see the new plan."),
                code: exit::FAILURE,
            });
        }
    }
    // #514: say on disk, before the first file is put back, that a rollback is under way. Until
    // it is done, `tadpole setup` leaves ~/.tadpole/previous alone and says to finish it.
    let mut under_way = prev.record.clone();
    under_way["rolling_back"] = json!(true);
    if let Err(p) = write_record(&prev, &under_way) {
        return Ok(fail(p.what, false));
    }
    for rel in KEPT {
        let kept = prev.dir.join(rel);
        if kept.is_file() {
            let mode = if rel.ends_with(".conf") { 0o644 } else { 0o755 };
            let need = if rel == "bin/tadpole" {
                ctx.manifest.need()
            } else {
                super::manifest::Need::Nothing
            };
            if let Err(e) = super::steps_files::copy_program(&kept, &home.join(rel), mode, need) {
                return Ok(fail(e, false));
            }
            if let Err(p) = record(ctx, &home.join(rel)) {
                return Ok(fail(p.what, false));
            }
        }
    }
    let daemon = home.join("bin/tadpoled");
    // Where the state as it was is kept, once the saved state is back.
    let mut kept_state: Option<PathBuf> = None;
    if ctx.flags.restore_state {
        // The person chose the saved state: it goes back before the old service starts on it.
        match restore_state(ctx, &prev) {
            Ok(keep) => kept_state = Some(keep),
            Err(why) => return Ok(fail(why, false)),
        }
    }
    if !ctx.flags.no_service {
        let started = ctx.services.start_plain(&daemon);
        if started.is_err() || !ctx.services.answers() {
            let head = match &started {
                Err(e) => format!("The old programs are back but the service did not start: {e}"),
                Ok(()) => "The old programs are back but the service does not answer.".into(),
            };
            // The daemon prints its error as the last line of its log, and the start error ends
            // with the log's tail; an older line may be from an earlier start, so only the last
            // one counts.
            let too_new = matches!(&started, Err(e) if e.lines().last().is_some_and(|l| l.contains(SCHEMA_TOO_NEW)));
            if let Some(keep) = &kept_state {
                return Ok(fail(
                    format!(
                        "{head}\nThe saved state was put back; the state as it was is kept in {}.",
                        ctx.tilde(keep)
                    ),
                    true,
                ));
            }
            if !too_new {
                return Ok(fail(
                    format!(
                        "{head}\nThe service's state was left as it is: nothing says the old version cannot read it. If it cannot, run `tadpole setup --rollback --restore-state --yes`: it keeps a copy of the current state in ~/.tadpole/previous/{}/ first, then puts back the state saved before the upgrade.",
                        prev.version
                    ),
                    false,
                ));
            }
            // The old service says the state is too new for it: put back the copy taken before.
            match restore_state(ctx, &prev) {
                Ok(keep) => kept_state = Some(keep),
                Err(why) => {
                    return Ok(fail(
                        format!("The old version cannot read the newer state, and the saved state was not put back: {why}"),
                        false,
                    ))
                }
            }
            let kept = kept_state
                .as_deref()
                .map(|k| ctx.tilde(k))
                .unwrap_or_default();
            if let Err(e) = ctx.services.start_plain(&daemon) {
                return Ok(fail(
                    format!("The old programs and the saved state are back (the state as it was is kept in {kept}) but the service did not start: {e}"),
                    true,
                ));
            }
            if !ctx.services.answers() {
                return Ok(fail(
                    format!("The old programs and the saved state are back (the state as it was is kept in {kept}) but the service does not answer."),
                    true,
                ));
            }
        }
    }
    let restored_state = kept_state.is_some();
    // The version being left is the one the upgrade went to: `install.json` names it only after a
    // finished upgrade (it moves forward in upgrade-verify), so after an interrupted one or a
    // failed check it still names the old version. The kept record says where it was going.
    let rolled_back_from = prev.record["to_version"]
        .as_str()
        .map(String::from)
        .unwrap_or_else(|| ctx.manifest.version.clone());
    ctx.manifest.version = prev.version.clone();
    if let Some(path) = ctx.manifest_path() {
        if let Err(e) = ctx.manifest.save(&path) {
            return Ok(fail(
                format!("Cannot update ~/.tadpole/install.json: {e}"),
                restored_state,
            ));
        }
    }
    let mut record = prev.record.clone();
    record["rolled_back"] = json!(true);
    if let Some(fields) = record.as_object_mut() {
        fields.remove("rolling_back");
    }
    if let Err(p) = write_record(&prev, &record) {
        return Ok(fail(
            format!(
                "Version {} is back, but the rollback could not be marked as done: {} Run `tadpole setup --rollback` again.",
                prev.version, p.what
            ),
            restored_state,
        ));
    }
    // #909: hold the update to the version just left, so the app's automatic finish does not
    // undo this choice at its next launch. A failure to write it does not undo the rollback.
    let hold = write_hold(ctx, &rolled_back_from, &prev.version);
    let failing = ctx.upgrader.doctor_failures();
    let state_line = match &kept_state {
        Some(keep) => format!(
            " {} The state as it was is kept in {}.",
            if ctx.flags.restore_state {
                "The saved state was put back, as you asked (--restore-state)."
            } else {
                "The old programs would not start on the newer state, so the saved state was put back."
            },
            ctx.tilde(keep)
        ),
        None => String::new(),
    };
    let mut text = format!(
        "Rolled back to version {}.{state_line}\n{}",
        prev.version,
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
    match &hold {
        Ok(()) => text.push_str(&format!(
            "\nTadpole will not update its programs to version {rolled_back_from} again by itself: choose Update now in the app, or run `tadpole setup`, when you want it."
        )),
        Err(why) => text.push_str(&format!(
            "\nNote: the app may update to version {rolled_back_from} again at its next launch ({why})."
        )),
    }
    let mut json = json!({"outcome": "rolled_back", "version": prev.version, "state_restored": restored_state,
               "state_kept": kept_state.map(|k| k.display().to_string()), "doctor_failures": failing,
               "held": hold.is_ok()});
    if let Some(h) = &handing {
        json["shell_records"] = h.json();
        if !h.carried.is_empty() {
            text.push('\n');
            text.push_str(&h.afterwards(ctx, &prev.version));
        }
    }
    if let Some(w) = warning {
        text.push('\n');
        text.push_str(&w);
        json["warning"] = json!(w);
    }
    Ok(Output::ok(json, text))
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
