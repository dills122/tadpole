//! Is an update pending, is it held after a rollback, and may it finish by itself?
//!
//! The gates only read, and their order is the one in `docs/design/finish-updating.md`, section
//! 13.2. The hold is a small file that a finished rollback writes. It stops only
//! `--upgrade-only`, which the app runs by itself, and only the update to the version that was
//! left: a newer one is a new choice.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::kept::{find_previous, interrupted_upgrade, kept_copy_at_risk, several_kept};
use super::programs::{damaged_programs, is_upgrade};
use super::reinstall::reinstall;
use super::version::{early_alpha, version_order};
use crate::setup::steps_files::is_executable_file;
use crate::setup::{problem, Ctx, Problem};

/// The file a rollback writes so that the next automatic finish does not undo it (#909).
pub(crate) const HOLD_FILE: &str = "update-hold.json";

fn hold_path(ctx: &Ctx<'_>) -> Option<PathBuf> {
    ctx.install_dir().map(|d| d.join(HOLD_FILE))
}

/// Is the update to this helper's version held, because the person went back from it?
/// A newer helper is not held: installing another update is a new choice.
fn held(ctx: &Ctx<'_>) -> bool {
    hold_path(ctx)
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .is_some_and(|h| h["rolled_back_from"] == json!(ctx.version))
}

/// Write the hold after a finished rollback from `from` to `to`, through a temporary file and a
/// rename, so a crash never leaves half a file.
pub(super) fn write_hold(ctx: &Ctx<'_>, from: &str, to: &str) -> Result<(), String> {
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
pub(in crate::setup) fn clear_hold(ctx: &Ctx<'_>) -> Result<(), Problem> {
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

/// The `update` object of `tadpole --json setup` (finish-updating.md section 13.1). Read-only;
/// `ctx.manifest` must already be the record on disk.
pub(in crate::setup) fn update_object(ctx: &Ctx<'_>) -> Value {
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
pub(in crate::setup) enum Gate {
    /// Nothing is pending: another run finished it.
    UpToDate,
    /// A person has to decide: the `needs_attention_kind`, and what to tell them.
    Needs(&'static str, Problem),
}

/// The gates of `setup --upgrade-only`, in the order of section 13.2. Read-only; `ctx.manifest`
/// must already be the record on disk. `None`: go ahead.
pub(in crate::setup) fn upgrade_only_gate(ctx: &Ctx<'_>) -> Option<Gate> {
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
        let kept = find_previous(ctx);
        let back = match kept
            .as_ref()
            .and_then(|p| Some((p, early_alpha(&p.version)?)))
        {
            Some((prev, release)) => reinstall(ctx, prev, release),
            None => "To go back a version on purpose, use `tadpole setup --rollback`.".into(),
        };
        return Some(Gate::Needs(
            "downgrade",
            problem(
                format!(
                    "The installed programs are version {}, newer than this one ({}). Finishing would go backwards.",
                    ctx.manifest.version, ctx.version
                ),
                format!("{back} Or install the newer app again. Nothing was changed."),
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
