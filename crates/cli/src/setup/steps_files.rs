//! Steps 3 and 4: `binaries` (the `tadpole` and `tadpoled` programs in `~/.tadpole/bin`) and
//! `shim` (the Git shim in `~/.tadpole/shimbin`, with the real Git pinned). Both copy a file
//! through a temporary name, compare checksums and rename, so a running Git or service never
//! sees half a file.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::manifest::FileEntry;
use super::preflight::find_real_git;
use super::sha256;
use super::{Check, Ctx, Problem, Step};

fn problem(what: impl Into<String>, fix: impl Into<String>) -> Problem {
    Problem {
        what: what.into(),
        fix: fix.into(),
    }
}

pub(super) fn sha_of(path: &Path) -> Option<String> {
    fs::read(path).ok().map(|b| sha256::hex(&b))
}

pub(super) fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// The folder the programs are copied from: `--from`, else the folder this program runs from.
pub(super) fn source_dir(ctx: &Ctx<'_>) -> Result<PathBuf, Problem> {
    match (&ctx.flags.from, &ctx.exe_dir) {
        (Some(d), _) => {
            let p = PathBuf::from(d);
            if p.is_absolute() {
                Ok(p)
            } else {
                std::env::current_dir().map(|c| c.join(p)).map_err(|e| {
                    problem(
                        format!("Cannot read the current directory: {e}."),
                        "Give `--from` as a full path.",
                    )
                })
            }
        }
        (None, Some(d)) => Ok(d.clone()),
        (None, None) => Err(problem(
            "Cannot tell where this program lives, so there is nowhere to copy the Tadpole programs from.",
            "Pass `--from <folder>` (the folder holding `tadpole` and `tadpoled`).",
        )),
    }
}

fn missing_source(dir: &Path, what: &str) -> Problem {
    problem(
        format!("There is no {what} in {}.", dir.display()),
        "Run setup from inside Tadpole.app (Contents/Helpers) or from a release build (`cargo build --release -p tadpole-cli -p tadpole-daemon -p tadpole-git-shim`), or pass `--from <folder>`.",
    )
}

/// Refuse a link or a folder where a file of ours should go.
fn check_target(ctx: &Ctx<'_>, path: &Path) -> Result<(), Problem> {
    if let Some(home) = ctx.home.as_deref() {
        crate::install_permissions::validate(home, path)
            .map_err(|e| problem(e, "Fix the path above, then run setup again."))?;
    }
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => Err(problem(
            format!(
                "{} is a link. Setup will not write through it.",
                ctx.tilde(path)
            ),
            format!("Move {} aside, then run setup again.", ctx.tilde(path)),
        )),
        Ok(m) if m.is_dir() => Err(problem(
            format!(
                "{} is a folder, where a program should go.",
                ctx.tilde(path)
            ),
            format!("Move {} aside, then run setup again.", ctx.tilde(path)),
        )),
        _ => Ok(()),
    }
}

/// Record `path` with its checksum, replacing an older entry for the same path.
pub(super) fn record(ctx: &mut Ctx<'_>, path: &Path) -> Result<(), Problem> {
    let sha = sha_of(path).ok_or_else(|| {
        problem(
            format!("Cannot read {} back.", ctx.tilde(path)),
            "Run setup again.",
        )
    })?;
    let key = path.display().to_string();
    ctx.manifest.files.retain(|f| f.path != key);
    ctx.manifest.files.push(FileEntry {
        path: key,
        sha256: sha,
    });
    Ok(())
}

pub(super) fn recorded_sha<'a>(ctx: &'a Ctx<'_>, path: &Path) -> Option<&'a str> {
    let key = path.display().to_string();
    ctx.manifest
        .files
        .iter()
        .find(|f| f.path == key)
        .map(|f| f.sha256.as_str())
}

/// Copy `src` to `dst` through a temporary name next to it: write and flush to disk, read back,
/// compare, rename, flush the folder (#515: a power loss never leaves an empty file under `dst`).
pub(super) fn copy_checked(src: &Path, dst: &Path, mode: u32) -> Result<(), String> {
    copy_program(src, dst, mode, false)
}

/// Check the exact bytes being placed, even when the source changed after preview.
pub(super) fn copy_program(
    src: &Path,
    dst: &Path,
    mode: u32,
    require_reader: bool,
) -> Result<(), String> {
    let bytes = fs::read(src).map_err(|e| format!("Cannot read {}: {e}.", src.display()))?;
    if require_reader && !super::manifest::has_reader_marker(&bytes) {
        return Err(
            "This command cannot keep the recorded PATH lines. Choose a newer Tadpole build."
                .into(),
        );
    }
    let want = sha256::hex(&bytes);
    let dir = dst.parent().ok_or("no folder to copy into")?;
    fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}.", dir.display()))?;
    let name = dst.file_name().unwrap_or_default().to_string_lossy();
    let tmp = dir.join(format!(".{name}.tmp-{}", std::process::id()));
    let result = (|| -> Result<(), String> {
        let mode = crate::install_permissions::replacement_mode(dst, mode);
        crate::durable::write_synced(&tmp, &bytes, mode)
            .map_err(|e| format!("Cannot write {}: {e}.", tmp.display()))?;
        if sha_of(&tmp).as_deref() != Some(want.as_str()) {
            return Err(format!(
                "The copy of {} did not match the original (checksum differs).",
                src.display()
            ));
        }
        crate::durable::rename_synced(&tmp, dst)
            .map_err(|e| format!("Cannot place {}: {e}.", dst.display()))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

// ---- binaries -------------------------------------------------------------------------------

const PROGRAMS: [&str; 2] = ["tadpole", "tadpoled"];

pub struct Binaries;

impl Binaries {
    fn pairs(ctx: &Ctx<'_>) -> Result<Vec<(PathBuf, PathBuf)>, Problem> {
        let from = source_dir(ctx)?;
        let bin = ctx
            .install_dir()
            .ok_or_else(|| {
                problem(
                    "HOME is not set.",
                    "Run setup from a normal terminal window.",
                )
            })?
            .join("bin");
        let mut pairs = Vec::new();
        for name in PROGRAMS {
            let src = from.join(name);
            if !is_executable_file(&src) {
                return Err(missing_source(&from, &format!("`{name}` program")));
            }
            if name == "tadpole"
                && ctx.manifest.records.is_some()
                && !super::manifest::reads_shell_records(&src)
            {
                return Err(problem(
                    "This command cannot keep the recorded PATH lines.",
                    "Choose a newer Tadpole build.",
                ));
            }
            pairs.push((src, bin.join(name)));
        }
        Ok(pairs)
    }
}

impl Step for Binaries {
    fn id(&self) -> &'static str {
        "binaries"
    }
    fn check(&self, ctx: &Ctx<'_>) -> Check {
        let pairs = match Binaries::pairs(ctx) {
            Ok(p) => p,
            Err(p) => return Check::Refuse(p),
        };
        for (_, dst) in &pairs {
            if let Err(p) = check_target(ctx, dst) {
                return Check::Refuse(p);
            }
        }
        let done = pairs.iter().all(|(src, dst)| {
            let want = sha_of(src);
            want.is_some()
                && sha_of(dst) == want
                && recorded_sha(ctx, dst) == want.as_deref()
                && !ctx
                    .home
                    .as_deref()
                    .is_some_and(|h| crate::install_permissions::needs_tightening(h, dst))
        });
        let bin = pairs[0]
            .1
            .parent()
            .map(|d| ctx.tilde(d))
            .unwrap_or_default();
        if done {
            Check::Done(format!("tadpole and tadpoled are in {bin}"))
        } else {
            Check::Todo(format!(
                "copy tadpole and tadpoled to {bin} and tighten any group/other writable install permissions (checked by checksum before they replace anything)"
            ))
        }
    }
    fn apply(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        let pairs = Binaries::pairs(ctx)?;
        let home = ctx
            .home
            .clone()
            .ok_or_else(|| problem("HOME is not set.", "Run setup from a normal terminal."))?;
        let mut changes = crate::install_permissions::directory(&home, &home.join(".tadpole/bin"))
            .map_err(|e| problem(e, "Fix the path above, then run setup again."))?;
        for (src, dst) in &pairs {
            check_target(ctx, dst)?;
            if dst.exists() {
                changes.extend(
                    crate::install_permissions::repair_file(&home, dst, 0o755)
                        .map_err(|e| problem(e, "Fix the path above, then run setup again."))?,
                );
            }
            let require_reader = ctx.manifest.records.is_some() && dst.ends_with("bin/tadpole");
            copy_program(src, dst, 0o755, require_reader).map_err(|e| {
                problem(
                    e,
                    "Check that your home folder has room and is writable, then run setup again.",
                )
            })?;
            record(ctx, dst)?;
        }
        let bin = pairs[0]
            .1
            .parent()
            .map(|d| ctx.tilde(d))
            .unwrap_or_default();
        Ok(format!(
            "copied tadpole and tadpoled to {bin}{}",
            changes_suffix(&changes)
        ))
    }
    fn verify(&self, ctx: &Ctx<'_>) -> Result<(), Problem> {
        for (src, dst) in Binaries::pairs(ctx)? {
            if sha_of(&dst).is_none() || sha_of(&dst) != sha_of(&src) || !is_executable_file(&dst) {
                return Err(problem(
                    format!(
                        "{} does not match the original after copying.",
                        ctx.tilde(&dst)
                    ),
                    "Run setup again.",
                ));
            }
        }
        Ok(())
    }
    fn undo(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        let bin = ctx
            .install_dir()
            .map(|d| d.join("bin"))
            .ok_or_else(|| problem("HOME is not set.", "Run it from a normal terminal."))?;
        for name in PROGRAMS {
            let path = bin.join(name);
            let key = path.display().to_string();
            ctx.manifest.files.retain(|f| f.path != key);
            if path.exists() {
                fs::remove_file(&path).map_err(|e| {
                    problem(
                        format!("Cannot remove {}: {e}.", ctx.tilde(&path)),
                        "Remove it by hand.",
                    )
                })?;
            }
        }
        Ok("removed tadpole and tadpoled".into())
    }
}

// ---- shim -----------------------------------------------------------------------------------

const SHIM_SOURCES: [&str; 2] = ["tadpole-git-shim", "git"];

pub struct Shim;

struct ShimPlan {
    source: PathBuf,
    dir: PathBuf,
    pin: PathBuf,
}

/// `real_git` from a `git-shim.conf` text, as the shim reads it.
pub(super) fn conf_pin(text: &str) -> Option<String> {
    let mut found = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == "real_git" {
                found = Some(v.trim().to_string());
            }
        }
    }
    found.filter(|v| !v.is_empty())
}

impl Shim {
    fn plan(ctx: &Ctx<'_>) -> Result<ShimPlan, Problem> {
        let from = source_dir(ctx)?;
        let dir = ctx
            .install_dir()
            .ok_or_else(|| {
                problem(
                    "HOME is not set.",
                    "Run setup from a normal terminal window.",
                )
            })?
            .join("shimbin");
        check_target(ctx, &dir.join("git"))?;
        check_target(ctx, &dir.join("git-shim.conf"))?;
        // The shim next to the programs, else (a repeat run from `~/.tadpole/bin`, which holds
        // no shim) the one setup itself placed: recorded, and still byte for byte as recorded.
        let installed = dir.join("git");
        let placed_by_setup = is_executable_file(&installed)
            && sha_of(&installed).is_some()
            && recorded_sha(ctx, &installed) == sha_of(&installed).as_deref();
        let source = SHIM_SOURCES
            .iter()
            .map(|n| from.join(n))
            .find(|p| is_executable_file(p))
            .or_else(|| placed_by_setup.then(|| installed.clone()))
            .ok_or_else(|| missing_source(&from, "Git shim (`tadpole-git-shim`)"))?;
        let shim = dir.join("git");
        check_target(ctx, &shim)?;
        let conf = dir.join("git-shim.conf");
        if shim.exists() && !conf.is_file() && sha_of(&shim) != sha_of(&source) {
            return Err(problem(
                format!(
                    "{} is there but is not a Tadpole shim. Setup will not overwrite it.",
                    ctx.tilde(&shim)
                ),
                format!("Move {} aside, then run setup again.", ctx.tilde(&shim)),
            ));
        }
        // The pin is decided once and kept: `--git`, else the Git a finished install already
        // names (when it still works), else the first real Git on PATH.
        let kept = fs::read_to_string(&conf)
            .ok()
            .and_then(|t| conf_pin(&t))
            .map(PathBuf::from)
            .filter(|g| {
                g.is_absolute()
                    && is_executable_file(g)
                    && sha_of(g) != sha_of(&source)
                    && !g
                        .parent()
                        .is_some_and(|d| d.join("git-shim.conf").is_file())
            });
        let pin = if ctx.flags.git.is_some() {
            find_real_git(ctx)?
        } else {
            match kept {
                Some(k) => k,
                None => find_real_git(ctx)?,
            }
        };
        Ok(ShimPlan { source, dir, pin })
    }
}

impl Step for Shim {
    fn id(&self) -> &'static str {
        "shim"
    }
    fn check(&self, ctx: &Ctx<'_>) -> Check {
        let plan = match Shim::plan(ctx) {
            Ok(p) => p,
            Err(p) => return Check::Refuse(p),
        };
        let shim = plan.dir.join("git");
        let conf = plan.dir.join("git-shim.conf");
        let pinned_now = fs::read_to_string(&conf).ok().and_then(|t| conf_pin(&t));
        let done = sha_of(&shim).is_some()
            && sha_of(&shim) == sha_of(&plan.source)
            && recorded_sha(ctx, &shim) == sha_of(&shim).as_deref()
            && recorded_sha(ctx, &conf) == sha_of(&conf).as_deref()
            && !ctx.home.as_deref().is_some_and(|h| {
                crate::install_permissions::needs_tightening(h, &shim)
                    || crate::install_permissions::needs_tightening(h, &conf)
            })
            && pinned_now.as_deref() == Some(plan.pin.display().to_string().as_str());
        let version = ctx.host.git_version(&plan.pin).unwrap_or_default();
        let pin = format!(
            "{} ({})",
            plan.pin.display(),
            version.trim_start_matches("git version ")
        );
        if done {
            Check::Done(format!(
                "the shim is in {}, pinning {pin}",
                ctx.tilde(&plan.dir)
            ))
        } else {
            Check::Todo(format!(
                "install the Git shim in {} and tighten any group/other writable install permissions, pinning the real Git {pin} (use `--git <path>` for another)",
                ctx.tilde(&plan.dir)
            ))
        }
    }
    fn data(&self, ctx: &Ctx<'_>) -> Option<serde_json::Value> {
        let plan = Shim::plan(ctx).ok()?;
        // `null` when Git will not say, as every other unknown in `data` is (H10).
        let version = ctx
            .host
            .git_version(&plan.pin)
            .map(|v| v.trim().trim_start_matches("git version ").to_string())
            .filter(|v| !v.is_empty());
        Some(serde_json::json!({
            "real_git": plan.pin.display().to_string(),
            "version": version,
        }))
    }
    fn apply(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        let plan = Shim::plan(ctx)?;
        let home = ctx
            .home
            .as_deref()
            .ok_or_else(|| problem("HOME is not set.", "Run setup from a normal terminal."))?;
        let mut changes = crate::install_permissions::directory(home, &plan.dir)
            .map_err(|e| problem(e, "Fix the path above, then run setup again."))?;
        for name in ["git", "git-shim.conf"] {
            let file = plan.dir.join(name);
            if file.exists() {
                changes.extend(
                    crate::install_permissions::repair_file(
                        home,
                        &file,
                        if name == "git" { 0o755 } else { 0o644 },
                    )
                    .map_err(|e| problem(e, "Fix the path above, then run setup again."))?,
                );
            }
        }
        // Look for the real Git where the pin is, and nowhere that holds a shim.
        let own = ctx.install_dir().map(|d| d.join("shimbin"));
        let mut dirs: Vec<PathBuf> = plan
            .pin
            .parent()
            .map(Path::to_path_buf)
            .into_iter()
            .collect();
        dirs.extend(
            ctx.path_env
                .as_deref()
                .map(std::env::split_paths)
                .into_iter()
                .flatten()
                .filter(|d| d.is_absolute())
                .filter(|d| Some(d) != own.as_ref() && !d.join("git-shim.conf").is_file()),
        );
        let path = std::env::join_paths(dirs).map_err(|e| {
            problem(
                format!("Cannot build the search path: {e}."),
                "Fix PATH, then run setup again.",
            )
        })?;
        crate::shim::install(
            &plan.dir.display().to_string(),
            Some(&plan.source.display().to_string()),
            Some(path.as_os_str()),
        )
        .map_err(|e| problem(e.human(), "Fix what it says, then run setup again."))?;
        record(ctx, &plan.dir.join("git"))?;
        record(ctx, &plan.dir.join("git-shim.conf"))?;
        Ok(format!(
            "installed the shim in {}, pinning {}{}",
            ctx.tilde(&plan.dir),
            plan.pin.display(),
            changes_suffix(&changes)
        ))
    }
    fn verify(&self, ctx: &Ctx<'_>) -> Result<(), Problem> {
        let plan = Shim::plan(ctx)?;
        let conf = fs::read_to_string(plan.dir.join("git-shim.conf"))
            .ok()
            .and_then(|t| conf_pin(&t));
        let ok = conf.as_deref() == Some(plan.pin.display().to_string().as_str())
            && sha_of(&plan.dir.join("git")) == sha_of(&plan.source)
            && is_executable_file(&plan.dir.join("git"));
        if ok {
            Ok(())
        } else {
            Err(problem(
                "The shim folder does not read back as written.",
                "Run setup again.",
            ))
        }
    }
    fn undo(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        let dir = ctx
            .install_dir()
            .map(|d| d.join("shimbin"))
            .ok_or_else(|| problem("HOME is not set.", "Run it from a normal terminal."))?;
        // Only when the config is ours: setup recorded it.
        let conf = dir.join("git-shim.conf");
        if recorded_sha(ctx, &conf).is_none() {
            return Ok("left the shim folder alone: setup did not place it".into());
        }
        for name in ["git", "git-shim.conf"] {
            let path = dir.join(name);
            let key = path.display().to_string();
            ctx.manifest.files.retain(|f| f.path != key);
            if path.exists() {
                fs::remove_file(&path).map_err(|e| {
                    problem(
                        format!("Cannot remove {}: {e}.", ctx.tilde(&path)),
                        "Remove it by hand.",
                    )
                })?;
            }
        }
        Ok("removed the shim".into())
    }
}

fn changes_suffix(changes: &[String]) -> String {
    if changes.is_empty() {
        String::new()
    } else {
        format!("; {}", changes.join("; "))
    }
}
