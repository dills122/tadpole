//! The one previous version, in `~/.tadpole/previous/<version>/`, and when it must not be
//! replaced.
//!
//! It can be the only complete copy of the old programs. Before anything replaces it, ask in this
//! order:
//!
//! 1. [`several_kept`]: there is more than one. Setup does not guess; it refuses.
//! 2. [`interrupted_upgrade`]: an update stopped half way (#494). Leave the copy as it is and
//!    finish the update.
//! 3. [`kept_copy_at_risk`]: a rollback may have stopped half way (#514). Refuse. This does not
//!    guard a version that setup no longer goes back to, because setup would never put it back.
//!
//! 2 comes before 3, because the half-replaced programs that 2 is there to finish look like 3.
//!
//! A folder counts as a kept version only with a `before.json` that can be read. That record also
//! says how far things got:
//!
//! - `verified`: `false` until the update is checked, then `true`, or `"skipped"` for an update
//!   made without the service.
//! - `rolling_back`: a rollback began and is not done. `rolled_back`: it is done.
//!
//! [`state_files`] says which files of the service's data belong in the copy. Making the copy and
//! putting it back both use it.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::programs::{damaged_programs, is_upgrade, programs_mixed};
use super::version::early_alpha;
use crate::setup::{problem, Ctx, Problem};

pub(super) fn previous_dir(ctx: &Ctx<'_>) -> Option<PathBuf> {
    ctx.install_dir().map(|d| d.join("previous"))
}

pub(super) fn state_dir(ctx: &Ctx<'_>) -> Option<PathBuf> {
    ctx.home
        .as_ref()
        .map(|h| h.join("Library/Application Support/Tadpole"))
}

/// Beside `previous`: a copy that is being made. One that is left was never finished, and the next
/// update starts it again.
pub(crate) const UNFINISHED_COPY: &str = "previous.new";

/// Beside `previous`: the older copy, while the new one takes its place. One that is left could
/// not be deleted, or is the only copy when power was lost at that moment; the next update knows
/// which.
pub(crate) const REPLACED_COPY: &str = "previous.old";

/// The end of the temporary names the saved state is staged under, beside the live files.
pub(super) const RESTORING: &str = ".rollback-restore";

/// Nothing has this name, not even a link to nothing.
pub(super) fn missing(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// The files of a state folder that are copied: files only, never the socket or the pid of a
/// service, and never a temporary file of a copy or of a restore. All of them or an error: one
/// that cannot be looked at, or a link to nothing, is never left out without a word (#1084).
pub(super) fn state_files(dir: &Path) -> std::io::Result<Vec<(String, PathBuf)>> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        let temporary =
            name.starts_with('.') && (name.ends_with(RESTORING) || name.contains(".tmp-"));
        if name.ends_with(".sock") || name.ends_with(".pid") || temporary {
            continue;
        }
        match fs::metadata(e.path()) {
            Ok(m) if m.is_file() => out.push((name, e.path())),
            Ok(_) => {}
            // Gone since the folder was read.
            Err(_) if missing(&e.path()) => {}
            Err(why) => return Err(std::io::Error::new(why.kind(), format!("{name}: {why}"))),
        }
    }
    out.sort();
    Ok(out)
}

/// The programs setup keeps a copy of, by path relative to `~/.tadpole`.
pub(super) const KEPT: [&str; 4] = [
    "bin/tadpole",
    "bin/tadpoled",
    "shimbin/git",
    "shimbin/git-shim.conf",
];

/// The one previous version kept: its folder and the record taken before the upgrade.
pub(super) struct Previous {
    pub(super) dir: PathBuf,
    pub(super) version: String,
    pub(super) record: Value,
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
pub(super) fn find_previous(ctx: &Ctx<'_>) -> Option<Previous> {
    let mut all = kept_versions(ctx);
    (all.len() == 1).then(|| all.remove(0))
}

/// Why setup will not pick a kept version: there is more than one with a record.
pub(super) fn several_kept(ctx: &Ctx<'_>) -> Option<Problem> {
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

/// Write the record through a temporary name, flushed to the disk, and a rename, so a crash never
/// leaves a torn `before.json` (a torn one hides the kept version from `find_previous`, and from
/// `--rollback`), and the mark of a rollback under way (#514) survives a power loss.
pub(super) fn write_record(prev: &Previous, record: &Value) -> Result<(), Problem> {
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
///
/// A rollback to an early alpha that an older build began, and that stopped between two programs,
/// counts too: it cannot be finished any more, so the update is finished instead, over the mixed
/// programs and without keeping them. Until that is checked, what `install.json` says is installed
/// may be either version. A complete set of programs under a later version is not that: it is kept.
pub(super) fn interrupted_upgrade(ctx: &Ctx<'_>) -> Option<Previous> {
    let prev = find_previous(ctx)?;
    let record = &prev.record;
    let whole = ["bin/tadpole", "bin/tadpoled"]
        .iter()
        .all(|rel| prev.dir.join(rel).is_file());
    let rolling_back = record["rolling_back"] == json!(true);
    let unchecked = record["verified"] == json!(false) && record["rolled_back"] != json!(true);
    let same = prev.version == ctx.manifest.version;
    let unfinished = if early_alpha(&prev.version).is_some() {
        (unchecked && same) || ((unchecked || rolling_back) && !damaged_programs(ctx).is_empty())
    } else {
        unchecked && !rolling_back && same
    };
    (whole && record["from_version"] == json!(prev.version) && unfinished).then_some(prev)
}

/// #514: why the kept version must not be replaced, when it may be the only complete copy of
/// what the install was. Two signs: the record says a rollback is under way (`rolling_back`,
/// written before the rollback puts the first file back and cleared when it is done), or the
/// installed pair of programs is not the one `install.json` records (a rollback, from this build
/// or an older one, that stopped between two copies: `install.json` only moves at its end).
/// Copying the installed set over the kept one would then destroy the one complete old set and
/// keep a mixed one instead. `None` when there is no kept version with a record, or neither sign,
/// or when setup no longer goes back to the kept version: then nothing would ever use that copy.
/// An interrupted upgrade (#494) is handled before this, by `interrupted_upgrade`.
pub(super) fn kept_copy_at_risk(ctx: &Ctx<'_>) -> Option<Problem> {
    let prev = find_previous(ctx).filter(|p| early_alpha(&p.version).is_none())?;
    let under_way = prev.record["rolling_back"] == json!(true);
    if !under_way && !programs_mixed(ctx) {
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

/// Did an earlier call (`setup --only upgrade-prep`) already prepare this upgrade, and is it
/// still safe to replace the programs? Read-only. Yes when the old version is kept whole for
/// this very target version (the record `upgrade-prep` writes) and nothing answers on the
/// service socket: the preparation stops the service, so one that answers again (started by
/// launchd, a reboot or a person) has not been stopped for these files. `--only` uses this to
/// tell a prepared upgrade from one that still has to be prepared; the step itself is unchanged.
pub(in crate::setup) fn prep_done(ctx: &Ctx<'_>) -> bool {
    is_upgrade(ctx).is_some()
        && interrupted_upgrade(ctx).is_some_and(|p| p.record["to_version"] == json!(ctx.version))
        && !ctx.services.answers()
}

/// Was the kept copy made by an upgrade run without the service (`--no-service`) for this target
/// version, with the programs now replaced? Then no check ever ran or can run for it, and an
/// `--only upgrade-verify` call has to finish what the whole run does: record the version as
/// installed but not checked. An unverified record from a run with the service (a check that
/// failed, or never ran) is not that: only the service can settle it.
pub(super) fn prepared_without_service(ctx: &Ctx<'_>) -> bool {
    is_upgrade(ctx).is_none()
        && find_previous(ctx).is_some_and(|p| {
            p.record["verified"] == json!(false)
                && p.record["prepared_without_service"] == json!(true)
                && p.record["to_version"] == json!(ctx.version)
        })
}
