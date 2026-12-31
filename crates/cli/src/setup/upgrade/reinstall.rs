//! How to use an early version again, in words. Setup does not go back to those, so this is said
//! where `tadpole setup --rollback` would be named for a later one. Reads only.

use std::path::Path;

use serde_json::json;

use super::kept::{find_previous, Previous};
use super::programs::damaged_programs;
use super::version::early_alpha;
use crate::setup::steps_files::source_dir;
use crate::setup::Ctx;

/// How to use an early alpha again, now that `--rollback` does not put it back (docs/install.md,
/// section 8). Uninstall takes the install record with it, so the old setup starts clean, and
/// leaves the list of repositories, which every release reads. It also deletes the kept copy of
/// the service's data, and leaves every program that is not the recorded one: so the copy comes
/// first, and before that this version's own `setup` when the programs were only partly replaced.
pub(super) fn reinstall(ctx: &Ctx<'_>, prev: &Previous, release: &str) -> String {
    let (first, after) = if damaged_programs(ctx).is_empty() {
        (String::new(), "")
    } else {
        (
            format!(
                " First run `{} setup`: the programs in ~/.tadpole are only partly replaced.",
                own_program(ctx)
            ),
            " after that",
        )
    };
    format!(
        "Setup does not go back to version {release}.{first} To use it again{after}, copy {}/state somewhere else if you may need the service's data from before the update (uninstall deletes it). Then run `~/.tadpole/bin/tadpole uninstall`, download Tadpole-{release}.dmg from https://github.com/dills122/tadpole/releases/tag/v{release}, drag Tadpole to Applications, open it and set it up.",
        ctx.tilde(&prev.dir)
    )
}

/// This version's own `tadpole`, to name in a command. Never the installed one: that may still
/// be, or be again, the old version's.
fn own_program(ctx: &Ctx<'_>) -> String {
    let bin = ctx.install_dir().map(|d| d.join("bin"));
    let helpers = |app: &str| Path::new(app).join("Contents/Helpers");
    let dir = source_dir(ctx)
        .ok()
        .filter(|d| Some(d) != bin.as_ref())
        .or_else(|| ctx.manifest.app_path.as_deref().map(helpers))
        .unwrap_or_else(|| helpers("/Applications/Tadpole.app"));
    ctx.tilde(&dir.join("tadpole"))
}

/// What a failed step adds while an update from an early alpha has not passed its check: the app
/// offers no way back to those versions, so every failure has to say how to install one again. Not
/// when an older build already went back to it (`rolled_back`): then that version is installed.
pub(in crate::setup) fn way_back_after_failure(ctx: &Ctx<'_>) -> Option<String> {
    let prev = find_previous(ctx)?;
    let release = early_alpha(&prev.version)?;
    let unchecked =
        prev.record["verified"] == json!(false) && prev.record["rolled_back"] != json!(true);
    unchecked.then(|| reinstall(ctx, &prev, release))
}
