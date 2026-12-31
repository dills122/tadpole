//! Compares the installed programs with the ones setup would place, with the ones it recorded, and
//! with the ones in the app. Reads only.
//!
//! `is_upgrade` says "no" when a program is missing, cannot run or was not placed by setup. For a
//! recorded program, `damaged_programs` is what tells that apart from "nothing to do".

use std::path::{Path, PathBuf};

use super::version::early_alpha;
use crate::setup::steps_files::{is_executable_file, recorded_sha, sha_of, source_dir};
use crate::setup::Ctx;

/// Is the installed pair of programs not the one `install.json` records?
pub(super) fn programs_mixed(ctx: &Ctx<'_>) -> bool {
    ctx.install_dir().is_some_and(|home| {
        ["bin/tadpole", "bin/tadpoled"].iter().any(|rel| {
            let path = home.join(rel);
            sha_of(&path).as_deref() != recorded_sha(ctx, &path)
        })
    })
}

/// Is an upgrade about to happen in this run? The service steps need to know: the upgrade stops
/// the service, so a service that answers now is not one that will answer afterwards.
pub(in crate::setup) fn upgrade_pending(ctx: &Ctx<'_>) -> bool {
    is_upgrade(ctx).is_some()
}

/// The installed programs setup recorded that are no longer the files it placed: missing, not
/// an executable file, or with other bytes. Each with what is wrong, as `~/...` text. A program
/// `install.json` does not list is not looked at (not placed by setup). Read-only.
pub(super) fn damaged_programs(ctx: &Ctx<'_>) -> Vec<String> {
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

/// Is the installed pair of programs different from the ones setup would place? Only an
/// install setup itself made (recorded) counts as one to upgrade.
pub(super) fn is_upgrade(ctx: &Ctx<'_>) -> Option<PathBuf> {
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
        "{} in ~/.tadpole/bin {} not the same as {} in {}, so you are running an older or newer version than the app holds. Fix: run `{}/tadpole setup` ({}).",
        differing.join(" and "),
        if differing.len() == 1 { "is" } else { "are" },
        if differing.len() == 1 { "the one" } else { "the ones" },
        app.display(),
        helpers.display(),
        match early_alpha(&manifest.version) {
            Some(release) => format!("setup does not go back to version {release} afterwards"),
            None => "it keeps one previous version, and `tadpole setup --rollback` goes back".into(),
        }
    ))
}
