//! Permissions on programs placed first on PATH. Setup only tightens inside ~/.tadpole;
//! diagnostics include HOME but never change it. Links below HOME are refused conservatively:
//! setup must not chmod or write a destination outside its own install, even via an old link.

use std::fs;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::commands::Check;

fn uid() -> u32 {
    // SAFETY: geteuid has no arguments or memory requirements.
    unsafe { libc::geteuid() }
}

fn shown(home: &Path, path: &Path) -> String {
    if path == home {
        "your home folder".into()
    } else if let Ok(p) = path.strip_prefix(home) {
        format!("~/{}", p.display())
    } else {
        path.display().to_string()
    }
}

fn quoted(home: &Path, path: &Path) -> String {
    if path == home {
        "\"$HOME\"".into()
    } else if let Ok(p) = path.strip_prefix(home) {
        format!("\"$HOME\"/{}", crate::shim::sh_quote(&p.to_string_lossy()))
    } else {
        crate::shim::sh_quote(&path.to_string_lossy())
    }
}

/// Ordered parents from HOME to the target. Ancestors above HOME belong to the OS and are
/// deliberately outside this check (e.g. /var -> /private/var on macOS).
fn chain(home: &Path, target: &Path) -> Result<Vec<PathBuf>, String> {
    let rel = target.strip_prefix(home).map_err(|_| {
        format!("{} is outside your home folder. Fix: move this install under \"$HOME/.tadpole\" and run `tadpole setup`.", target.display())
    })?;
    let mut paths = vec![home.to_path_buf()];
    let mut p = home.to_path_buf();
    for component in rel.components() {
        if !matches!(component, std::path::Component::Normal(_)) {
            return Err("The install path contains a parent shortcut. Fix: run `tadpole setup` using an absolute HOME without `..`.".into());
        }
        p.push(component);
        paths.push(p.clone());
    }
    Ok(paths)
}

fn inspect(home: &Path, path: &Path) -> Result<Option<fs::Metadata>, String> {
    // HOME itself may use the OS's spelling of a path (e.g. /var). Do not follow any link
    // below it: even an internal link can conceal a writable replacement parent.
    let meta = if path == home {
        fs::metadata(path)
    } else {
        fs::symlink_metadata(path)
    };
    let m = match meta {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => {
            return Err(format!(
                "Cannot check {}. Fix: ls -ld {}",
                shown(home, path),
                quoted(home, path)
            ))
        }
    };
    if m.file_type().is_symlink() {
        return Err(format!(
            "{} is a link; its destination is not trusted. Fix: mv -i {} {} && tadpole setup",
            shown(home, path),
            quoted(home, path),
            quoted(home, &path.with_extension("link-backup"))
        ));
    }
    check_owner(home, path, m.uid())?;
    Ok(Some(m))
}

fn check_owner(home: &Path, path: &Path, owner: u32) -> Result<(), String> {
    if owner == uid() {
        return Ok(());
    }
    Err(format!("{} is not owned by your account (owner {}, current user {}). Fix: `chown {} {}` (ask the folder's owner to run it if needed)", shown(home, path), owner, uid(), uid(), quoted(home, path)))
}

/// Read-only refusal checks for setup, allowing writable modes that it can tighten itself.
/// Every existing ancestor is checked, even when setup --only selects a later step.
pub(crate) fn validate(home: &Path, target: &Path) -> Result<(), String> {
    if !target.starts_with(home) {
        return Err("Setup only changes files under ~/.tadpole. Fix: run `tadpole setup` with an absolute HOME.".into());
    }
    let paths = chain(home, target)?;
    for path in &paths {
        if let Some(m) = inspect(home, path)? {
            if path == home && m.mode() & 0o022 != 0 {
                return Err(format!("Your home folder is writable by other accounts; setup cannot safely write inside it. Fix: chmod go-w {} (home permissions are your choice; Tadpole will not change them)", quoted(home, path)));
            }
            if path != target && !m.is_dir() {
                return Err(format!(
                    "{} is not a folder. Fix: mv -i {} {}",
                    shown(home, path),
                    quoted(home, path),
                    quoted(home, &path.with_extension("backup"))
                ));
            }
        }
    }
    Ok(())
}

pub(crate) fn needs_tightening(home: &Path, target: &Path) -> bool {
    chain(home, target).is_ok_and(|paths| {
        paths
            .iter()
            .filter(|p| *p != home)
            .any(|p| fs::symlink_metadata(p).is_ok_and(|m| m.mode() & 0o022 != 0))
    })
}

/// Create with a safe initial mode, then explicitly set 0755 regardless of umask. Existing
/// directories only lose group/other write. Open without following links and chmod the open
/// handle, so a replacement link cannot redirect the permission change.
pub(crate) fn directory(home: &Path, path: &Path) -> Result<Vec<String>, String> {
    validate(home, path)?;
    let mut changes = Vec::new();
    for dir in chain(home, path)?.into_iter().skip(1) {
        let created = match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
            Err(_) => {
                return Err(format!(
                    "Cannot create {}. Fix: ls -ld {}",
                    shown(home, &dir),
                    quoted(home, &dir)
                ))
            }
        };
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
            .open(&dir)
            .map_err(|_| {
                format!(
                    "Cannot open {} as a folder without following links. Fix: ls -ld {}",
                    shown(home, &dir),
                    quoted(home, &dir)
                )
            })?;
        let meta = file
            .metadata()
            .map_err(|_| "Cannot check the install folder.".to_string())?;
        if meta.uid() != uid() {
            return Err(format!(
                "{} changed owner; setup stopped.",
                shown(home, &dir)
            ));
        }
        let old = meta.mode() & 0o7777;
        let mode = if created { 0o755 } else { old & !0o022 };
        if old != mode {
            file.set_permissions(fs::Permissions::from_mode(mode))
                .map_err(|_| {
                    format!(
                        "Cannot tighten {}. Fix: chmod go-w {}",
                        shown(home, &dir),
                        quoted(home, &dir)
                    )
                })?;
            if !created {
                changes.push(format!(
                    "tightened {} from {old:04o} to {mode:04o}",
                    shown(home, &dir)
                ));
            }
        }
    }
    Ok(changes)
}

/// A replacement must never add access bits the person removed from an existing file.
pub(crate) fn replacement_mode(path: &Path, default: u32) -> u32 {
    fs::symlink_metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .map_or(default, |m| m.mode() & default)
}

pub(crate) fn repair_file(home: &Path, path: &Path, allowed: u32) -> Result<Vec<String>, String> {
    validate(home, path)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| {
            format!(
                "Cannot check {}. Fix: ls -l {}",
                shown(home, path),
                quoted(home, path)
            )
        })?;
    let m = file
        .metadata()
        .map_err(|_| "Cannot check the installed file.".to_string())?;
    if !m.is_file() || m.nlink() != 1 || m.uid() != uid() {
        return Err(format!("{} is not a single file owned by you; setup will not change it. Fix: mv -i {} {} && tadpole setup", shown(home, path), quoted(home, path), quoted(home, &path.with_extension("backup"))));
    }
    let old = m.mode() & 0o7777;
    let mode = old & allowed;
    if old != mode {
        file.set_permissions(fs::Permissions::from_mode(mode))
            .map_err(|_| {
                format!(
                    "Cannot tighten {}. Fix: chmod go-w {}",
                    shown(home, path),
                    quoted(home, path)
                )
            })?;
        Ok(vec![format!(
            "tightened {} from {old:04o} to {mode:04o}",
            shown(home, path)
        )])
    } else {
        Ok(Vec::new())
    }
}

/// Check the standard install and, if different, the shim path found in PATH/the manifest.
/// Missing optional components are covered by the existing installed/program checks.
pub(crate) fn checks(home: &Path, shim: Option<&Path>) -> Vec<Check> {
    let mut targets = vec![
        home.join(".tadpole/bin/tadpole"),
        home.join(".tadpole/bin/tadpoled"),
        home.join(".tadpole/shimbin/git"),
        home.join(".tadpole/shimbin/git-shim.conf"),
    ];
    if let Some(shim) = shim {
        targets.push(shim.to_path_buf());
        targets.push(shim.with_file_name("git-shim.conf"));
    }
    let mut visited = std::collections::BTreeSet::new();
    let mut checks = Vec::new();
    for target in targets {
        let paths = if target.starts_with(home) {
            match chain(home, &target) {
                Ok(p) => p,
                Err(detail) => {
                    checks.push(Check::warn("install permissions", detail));
                    continue;
                }
            }
        } else {
            // `shim install --dir` also supports a directory outside HOME. Check the shim,
            // its folder and user-owned ancestors, stopping at the system's boundary.
            // Setup still refuses to change these paths.
            let mut paths = vec![target.clone()];
            if let Some(parent) = target.parent() {
                paths.push(parent.to_path_buf());
                paths.extend(
                    parent
                        .ancestors()
                        .skip(1)
                        .take_while(|p| fs::symlink_metadata(p).is_ok_and(|m| m.uid() == uid()))
                        .map(Path::to_path_buf),
                );
            }
            paths.reverse();
            paths
        };
        for path in paths {
            // Stop at an unsafe link/owner without reading any further through it.
            let result = inspect(home, &path);
            let stop = result.is_err();
            if visited.insert(path.clone()) {
                let detail = match result {
                    Err(e) => Some(e),
                    Ok(Some(m)) if m.mode() & 0o022 != 0 => Some(format!(
                        "{} is writable by other accounts (mode {:04o}). Fix: `chmod go-w {}`{}",
                        shown(home, &path),
                        m.mode() & 0o7777,
                        quoted(home, &path),
                        if path == home {
                            " (home permissions are your choice; Tadpole will not change them)"
                        } else {
                            ""
                        }
                    )),
                    _ => None,
                };
                if let Some(detail) = detail {
                    checks.push(Check::warn("install permissions", detail));
                }
            }
            if stop {
                break;
            }
        }
    }
    checks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_owner_is_never_trusted_and_the_fix_names_the_current_user() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join(".tadpole/shimbin/git");
        assert!(check_owner(home.path(), &path, uid()).is_ok());
        let why = check_owner(home.path(), &path, uid() + 1).unwrap_err();
        assert!(why.contains("not owned by your account"));
        assert!(why.contains(&format!("chown {}", uid())));
        assert!(why.contains("\"$HOME\"/'.tadpole/shimbin/git'"));
    }
}
