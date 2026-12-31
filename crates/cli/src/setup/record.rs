use super::manifest::{self, Manifest};
use super::step::Ctx;

/// Start from the record already on disk, so later steps see what earlier runs did and add to
/// it. A missing or unreadable file is left to the `manifest` step, which reports it.
pub(super) fn load_record(ctx: &mut Ctx<'_>) {
    if let Some(path) = ctx.manifest_path() {
        if let Ok(Some(existing)) = Manifest::load(&path) {
            ctx.manifest = existing;
            ctx.manifest_on_disk = true;
        }
    }
}

/// Take the shared record lock (`manifest::lock`, the one `tadpole launchers` and `tadpole
/// uninstall` take) and check that `install.json` is still the record this run is working from:
/// the same record when it was on disk, still absent when it was not. `Err` is the reason in
/// plain words; nothing was written. Creates `~/.tadpole` first (setup would anyway), since the
/// lock is taken on that folder.
pub(super) fn lock_and_recheck(ctx: &Ctx<'_>) -> Result<std::fs::File, String> {
    let (Some(home), Some(path)) = (ctx.home.as_deref(), ctx.manifest_path()) else {
        return Err("HOME is not set.".into());
    };
    crate::install_permissions::validate(home, &path)?;
    let dir = home.join(".tadpole");
    if !dir.exists() {
        crate::install_permissions::directory(home, &dir)?;
    }
    let held = manifest::lock(home)?;
    let same = match Manifest::load(&path) {
        Ok(Some(now)) => ctx.manifest_on_disk && now == ctx.manifest,
        Ok(None) => !ctx.manifest_on_disk,
        Err(_) => false,
    };
    if same {
        Ok(held)
    } else {
        Err("~/.tadpole/install.json changed after this plan was made (another Tadpole command, such as `tadpole launchers setup`, wrote it).".into())
    }
}
