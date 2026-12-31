//! The `manifest` step: creates the install record, or tightens its permissions.
//!
//! A record that is there and cannot be used is refused, never overwritten.

use super::manifest::Manifest;
use super::step::{Check, Ctx, Problem, Step};

/// Step 2, `manifest`: create `~/.tadpole/install.json`, the record every later step adds to.
pub(super) struct ManifestStep;

impl ManifestStep {
    fn problem(&self, ctx: &Ctx<'_>, why: &str) -> Problem {
        let shown = ctx
            .manifest_path()
            .map(|p| ctx.tilde(&p))
            .unwrap_or_else(|| "~/.tadpole/install.json".into());
        Problem {
            what: format!("{shown} is there but Tadpole cannot use it: {why}."),
            fix: format!("Setup will not overwrite it. Move it aside (for example `mv {shown} {shown}.old`) and run `tadpole setup` again."),
        }
    }
}

impl Step for ManifestStep {
    fn id(&self) -> &'static str {
        "manifest"
    }
    fn check(&self, ctx: &Ctx<'_>) -> Check {
        let Some(path) = ctx.manifest_path() else {
            return Check::Refuse(Problem {
                what: "HOME is not set.".into(),
                fix: "Run setup from a normal terminal window.".into(),
            });
        };
        if let Some(home) = ctx.home.as_deref() {
            if let Err(why) = crate::install_permissions::validate(home, &path) {
                return Check::Refuse(self.problem(ctx, &why));
            }
        }
        if let Some(dir) = path.parent() {
            if let Ok(meta) = std::fs::symlink_metadata(dir) {
                if !meta.is_dir() && !meta.file_type().is_symlink() {
                    return Check::Refuse(Problem {
                        what: format!("{} exists but is not a folder.", ctx.tilde(dir)),
                        fix: "Move it aside, then run `tadpole setup` again.".into(),
                    });
                }
            }
        }
        match Manifest::load(&path) {
            Ok(Some(_))
                if ctx.home.as_deref().is_some_and(|home| {
                    crate::install_permissions::needs_tightening(home, &path)
                }) =>
            {
                Check::Todo(
                    "tighten group/other writable permissions on ~/.tadpole and its install record"
                        .into(),
                )
            }
            Ok(Some(m)) => Check::Done(format!(
                "{} (set up by Tadpole {})",
                ctx.tilde(&path),
                m.version
            )),
            Ok(None) => Check::Todo(format!(
                "write {}, the record of what setup does (so it can be undone)",
                ctx.tilde(&path)
            )),
            Err(why) => Check::Refuse(self.problem(ctx, &why)),
        }
    }
    fn apply(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        let path = ctx.manifest_path().expect("checked by `check`");
        let home = ctx.home.as_deref().expect("manifest check requires HOME");
        let mut changes = crate::install_permissions::directory(home, &home.join(".tadpole"))
            .map_err(|why| self.problem(ctx, &why))?;
        if path.exists() {
            changes.extend(
                crate::install_permissions::repair_file(home, &path, 0o644)
                    .map_err(|why| self.problem(ctx, &why))?,
            );
        }
        ctx.manifest.save(&path).map_err(|e| Problem {
            what: format!("Cannot write {}: {e}.", ctx.tilde(&path)),
            fix: "Check that your home folder has room and is writable, then run setup again."
                .into(),
        })?;
        ctx.manifest_on_disk = true;
        Ok(format!(
            "wrote {}{}",
            ctx.tilde(&path),
            if changes.is_empty() {
                String::new()
            } else {
                format!("; {}", changes.join("; "))
            }
        ))
    }
    fn verify(&self, ctx: &Ctx<'_>) -> Result<(), Problem> {
        let path = ctx.manifest_path().expect("checked by `check`");
        match Manifest::load(&path) {
            Ok(Some(m)) if m == ctx.manifest => Ok(()),
            Ok(_) => Err(Problem {
                what: format!("{} does not read back as written.", ctx.tilde(&path)),
                fix: "Run `tadpole setup` again.".into(),
            }),
            Err(why) => Err(self.problem(ctx, &why)),
        }
    }
}
