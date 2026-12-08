//! The Tadpole git shim, seen from the command line: `shim install` and the doctor's shim
//! checks. Nothing here runs the shim or Git, and nothing changes the user's PATH, profile or
//! Git configuration: the shim is copied into a directory the user names, and the one line
//! that puts it first on PATH is printed for the user to run in their own terminal.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::commands::{Check, Output};
use crate::error::CliError;

/// The shim's file name in its directory. It has to be `git` to be found as Git.
const SHIM_NAME: &str = "git";
/// The shim's configuration file name, next to it. Same name as `crates/git-shim`.
const CONF_NAME: &str = "git-shim.conf";

/// The directories of a PATH value that can hold a program: absolute ones only. An empty or
/// relative entry means "the current directory" to a shell, which is never where the shim is.
pub fn path_dirs(path: Option<&OsStr>) -> Vec<PathBuf> {
    path.map(|p| {
        std::env::split_paths(p)
            .filter(|d| d.is_absolute())
            .collect()
    })
    .unwrap_or_default()
}

fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// The same file on disk (after symlinks), by device and inode.
fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}

/// True when `a` and `b` hold the same bytes (a copy of the shim is the shim).
fn same_bytes(a: &Path, b: &Path) -> bool {
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(x), Ok(y)) if x.len() == y.len() => {
            matches!((fs::read(a), fs::read(b)), (Ok(p), Ok(q)) if p == q)
        }
        _ => false,
    }
}

/// Does `dir` look like a directory Tadpole installed a shim into?
fn has_shim_conf(dir: &Path) -> bool {
    dir.join(CONF_NAME).is_file() && dir.join(SHIM_NAME).exists()
}

/// Make `path` absolute against the working directory without requiring it to exist.
fn absolute(path: &str) -> Result<PathBuf, CliError> {
    let p = Path::new(path);
    if p.is_absolute() {
        return Ok(p.to_path_buf());
    }
    let cwd = std::env::current_dir()
        .map_err(|e| CliError::Local(format!("cannot read the current directory: {e}")))?;
    Ok(cwd.join(p))
}

/// Same directory by identity when both exist, else by spelling.
fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// `'...'` with embedded quotes escaped, safe to paste into sh, bash and zsh.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The one line that puts `dir` first on PATH for the terminal it is pasted in.
pub fn export_line(dir: &Path) -> String {
    format!(
        "export PATH={}:\"$PATH\"",
        sh_quote(&dir.display().to_string())
    )
}

/// `real_git` from a `git-shim.conf` text, as the shim reads it (`key = value`, `#` comments).
fn conf_real_git(text: &str) -> Option<String> {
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

fn refuse(message: String) -> CliError {
    CliError::Local(message)
}

/// Why `candidate` cannot be the real Git: it is the shim, a copy of it, or another shim.
fn shim_likeness(candidate: &Path, shim_src: &Path, installed: Option<&Path>) -> Option<String> {
    if same_file(candidate, shim_src) || installed.is_some_and(|i| same_file(candidate, i)) {
        return Some("it is the Tadpole shim itself".into());
    }
    if same_bytes(candidate, shim_src) {
        return Some("it is a copy of the Tadpole shim".into());
    }
    if candidate.parent().is_some_and(has_shim_conf) {
        return Some("it sits next to a `git-shim.conf`, so it is another Tadpole shim".into());
    }
    None
}

/// The first executable `git` on `dirs` outside `skip`.
fn find_git(dirs: &[PathBuf], skip: &Path) -> Option<PathBuf> {
    dirs.iter()
        .filter(|d| !same_dir(d, skip))
        .map(|d| d.join(SHIM_NAME))
        .find(|c| is_executable_file(c))
}

/// Where to find the shim binary to copy: the one named, else the `git` next to this program.
fn shim_source(given: Option<&str>) -> Result<PathBuf, CliError> {
    let path = match given {
        Some(p) => absolute(p)?,
        None => std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|d| d.join(SHIM_NAME)))
            .ok_or_else(|| {
                refuse("Cannot tell where this program lives; pass --shim <path>.".into())
            })?,
    };
    if !is_executable_file(&path) {
        return Err(refuse(format!(
            "There is no shim program at {}.\n\
             Build it with `cargo build --release -p treepool-git-shim` (it is built under the name `git`)\n\
             or pass --shim <path> to a built one.",
            path.display()
        )));
    }
    Ok(path)
}

/// Write `bytes` to `target` through a temporary file in the same directory.
fn write_atomic(target: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    let tmp = target.with_extension(format!("tmp-{}", std::process::id()));
    let result = fs::write(&tmp, bytes)
        .and_then(|()| fs::set_permissions(&tmp, fs::Permissions::from_mode(mode)))
        .and_then(|()| fs::rename(&tmp, target));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// `treepool shim install --dir <dir> [--shim <path>]`. `path` is the PATH to look for the
/// real Git in (the process's own, passed in so tests can control it).
pub fn install(dir: &str, shim: Option<&str>, path: Option<&OsStr>) -> Result<Output, CliError> {
    let dir = absolute(dir)?;
    let source = shim_source(shim)?;
    let dirs = path_dirs(path);

    // Everything that can refuse happens before anything is written.
    let installed = dir.join(SHIM_NAME);
    match fs::symlink_metadata(&installed) {
        Ok(m) if m.file_type().is_symlink() => {
            return Err(refuse(format!(
                "{} is a symbolic link. Tadpole will not write through it; pick another directory or remove it.",
                installed.display()
            )))
        }
        Ok(_) if !(has_shim_conf(&dir) || same_bytes(&installed, &source)) => {
            return Err(refuse(format!(
                "{} already exists and is not a Tadpole shim. Tadpole will not overwrite it;\n\
                 pick another directory (an empty one is best) or remove that file yourself.",
                installed.display()
            )))
        }
        _ => {}
    }
    let Some(real_git) = find_git(&dirs, &dir) else {
        return Err(refuse(
            "Cannot find a real `git` on your PATH (leaving out the directory you chose).\n\
             Install Git (for example the Xcode command line tools), or fix PATH in this terminal, then try again."
                .into(),
        ));
    };
    if let Some(why) = shim_likeness(&real_git, &source, Some(&installed)) {
        return Err(refuse(format!(
            "The `git` that would be used as the real Git is {}, but {why}.\n\
             That would make the shim run itself. Take the directory holding it off PATH in this\n\
             terminal (or open a clean terminal), then run this again.",
            real_git.display()
        )));
    }

    fs::create_dir_all(&dir)
        .map_err(|e| refuse(format!("Cannot create {}: {e}.", dir.display())))?;
    let dir = dir.canonicalize().unwrap_or(dir);
    let installed = dir.join(SHIM_NAME);
    let conf = dir.join(CONF_NAME);
    let bytes = fs::read(&source).map_err(|e| {
        refuse(format!(
            "Cannot read the shim at {}: {e}.",
            source.display()
        ))
    })?;
    write_atomic(&installed, &bytes, 0o755)
        .map_err(|e| refuse(format!("Cannot write {}: {e}.", installed.display())))?;
    let conf_text = format!(
        "# Written by `treepool shim install`. The real Git the Tadpole shim hands requests to.\n\
         real_git = {}\n",
        real_git.display()
    );
    write_atomic(&conf, conf_text.as_bytes(), 0o644)
        .map_err(|e| refuse(format!("Cannot write {}: {e}.", conf.display())))?;

    let export = export_line(&dir);
    let position = dirs.iter().position(|d| same_dir(d, &dir));
    let on_path = match position {
        Some(0) => "This directory is already first on this terminal's PATH.".to_string(),
        Some(n) => format!(
            "This directory is already on PATH but at position {}, behind other directories that may hold a `git`; run the export line to put it first.",
            n + 1
        ),
        None => "This directory is not on PATH yet.".to_string(),
    };
    let text = format!(
        "Installed the Tadpole git shim in {dir}.\n\
         \x20 shim:      {shim}\n\
         \x20 config:    {conf}  (real_git = {real})\n\
         {on_path}\n\
         \n\
         To use it in THIS terminal only, run:\n\
         \x20 {export}\n\
         \n\
         Tadpole changed nothing else: not your PATH, your shell profile or your Git configuration.\n\
         A new terminal has no shim. To remove it: rm -r {quoted}\n\
         Check the setup any time with `treepool doctor`.",
        dir = dir.display(),
        shim = installed.display(),
        conf = conf.display(),
        real = real_git.display(),
        quoted = sh_quote(&dir.display().to_string()),
    );
    Ok(Output::ok(
        json!({
            "installed": true,
            "dir": dir,
            "shim": installed,
            "config": conf,
            "real_git": real_git,
            "export": export,
            "path_changed": false,
        }),
        text,
    ))
}

/// Where the shim stands for the doctor's "After a restart" list.
#[derive(Debug, PartialEq, Eq)]
pub enum ShimRestart {
    /// No Tadpole shim anywhere doctor looks: not a restart problem, `shim installed` says so.
    NotInstalled,
    /// This terminal's `git` is the shim.
    FirstOnPath,
    /// A shim exists in `dir`, but this terminal would not run it for `git`.
    NotFirst { dir: PathBuf },
}

/// Is the installed shim the `git` this terminal runs? Looks in `shim_dir`, else the first PATH
/// directory holding a shim, else `~/.tadpole/shimbin` (where a new terminal after a restart
/// has no PATH entry to find it by). Reads only.
pub fn restart_state(
    path: Option<&OsStr>,
    shim_dir: Option<&str>,
    home: Option<&Path>,
) -> ShimRestart {
    let dirs = path_dirs(path);
    let given = shim_dir.and_then(|d| absolute(d).ok());
    let on_path = dirs.iter().find(|d| has_shim_conf(d)).cloned();
    let usual = home.map(|h| h.join(".tadpole/shimbin"));
    let Some(dir) = given
        .into_iter()
        .chain(on_path)
        .chain(usual)
        .find(|d| has_shim_conf(d))
    else {
        return ShimRestart::NotInstalled;
    };
    let shim = dir.join(SHIM_NAME);
    let first = dirs
        .iter()
        .map(|d| d.join(SHIM_NAME))
        .find(|c| is_executable_file(c));
    match first {
        Some(first) if dirs.iter().any(|d| same_dir(d, &dir)) && same_file(&first, &shim) => {
            ShimRestart::FirstOnPath
        }
        _ => ShimRestart::NotFirst { dir },
    }
}

/// `'...'` for fish: inside single quotes only `\` and `\'` are special.
pub fn fish_quote(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// The fish line that puts `dir` first on PATH, for `~/.config/fish/config.fish`.
pub fn fish_line(dir: &Path) -> String {
    format!(
        "fish_add_path --global --move --prepend {}",
        fish_quote(&dir.display().to_string())
    )
}

/// The doctor's shim checks. `shim_dir` names a directory to check; without it, the first
/// directory on `path` holding a shim.
pub fn doctor_checks(path: Option<&OsStr>, shim_dir: Option<&str>) -> Vec<Check> {
    let dirs = path_dirs(path);
    let located = match shim_dir {
        Some(d) => absolute(d).ok().map(|d| (d, true)),
        None => dirs
            .iter()
            .find(|d| has_shim_conf(d))
            .map(|d| (d.clone(), false)),
    };
    let Some((dir, named)) = located.filter(|(d, _)| has_shim_conf(d)) else {
        let detail = match shim_dir {
            Some(d) => format!(
                "no Tadpole shim in {d} (it needs both `git` and `git-shim.conf`). Fix: run `treepool shim install --dir {d}`."
            ),
            None => "no Tadpole shim is on this terminal's PATH, so `git worktree add` runs plain Git. Fix: run `treepool shim install --dir <a directory you choose>`, then the export line it prints.".to_string(),
        };
        return vec![Check::warn("shim installed", detail)];
    };
    let shim = dir.join(SHIM_NAME);
    let mut checks = vec![Check::pass(
        "shim installed",
        format!(
            "{}{}",
            shim.display(),
            if named { "" } else { " (found on PATH)" }
        ),
    )];

    // First on PATH: the first `git` this terminal would run must be the shim.
    // A shell skips a `git` that is not executable, so this does too.
    let first = dirs
        .iter()
        .map(|d| d.join(SHIM_NAME))
        .find(|c| is_executable_file(c));
    let on_path = dirs.iter().any(|d| same_dir(d, &dir));
    checks.push(match first {
        Some(first) if on_path && same_file(&first, &shim) => Check::pass(
            "shim first on PATH",
            "this terminal runs the shim for `git`".into(),
        ),
        _ if !on_path => Check::warn(
            "shim first on PATH",
            format!(
                "{} is not on this terminal's PATH, so `git` here is plain Git. Fix: {}",
                dir.display(),
                export_line(&dir)
            ),
        ),
        Some(first) => Check::warn(
            "shim first on PATH",
            format!(
                "this terminal runs {} before the shim. Fix: {}",
                first.display(),
                export_line(&dir)
            ),
        ),
        None => Check::warn(
            "shim first on PATH",
            format!("no `git` found on PATH. Fix: {}", export_line(&dir)),
        ),
    });

    // The real Git the shim is pinned to: present, absolute, executable, not the shim.
    let conf = dir.join(CONF_NAME);
    let real = fs::read_to_string(&conf)
        .ok()
        .and_then(|t| conf_real_git(&t));
    let reinstall = format!(
        "Fix: run `treepool shim install --dir {}` again.",
        dir.display()
    );
    checks.push(match real {
        None => Check::fail(
            "real git",
            format!("{} has no usable `real_git = <path>` line. {reinstall}", conf.display()),
        ),
        Some(real) if !Path::new(&real).is_absolute() => Check::fail(
            "real git",
            format!("`real_git = {real}` is not an absolute path. {reinstall}"),
        ),
        Some(real) if !is_executable_file(Path::new(&real)) => Check::fail(
            "real git",
            format!("`real_git = {real}` is not an executable file. {reinstall}"),
        ),
        Some(real) => match shim_likeness(Path::new(&real), &shim, None) {
            Some(why) => Check::fail(
                "real git",
                format!("`real_git = {real}` cannot be used: {why}. Every `git` would loop. {reinstall}"),
            ),
            None => Check::pass("real git", format!("{real}, not the shim")),
        },
    });
    checks
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    fn os(s: &str) -> OsString {
        OsString::from(s)
    }

    #[test]
    fn quoting_survives_spaces_and_quotes() {
        assert_eq!(sh_quote("/a b/c"), "'/a b/c'");
        assert_eq!(sh_quote("/it's"), "'/it'\\''s'");
        assert_eq!(
            export_line(Path::new("/tmp/x y")),
            "export PATH='/tmp/x y':\"$PATH\""
        );
    }

    #[test]
    fn relative_and_empty_path_entries_are_ignored() {
        let dirs = path_dirs(Some(&os("/a::rel:/b")));
        assert_eq!(dirs, vec![PathBuf::from("/a"), PathBuf::from("/b")]);
        assert!(path_dirs(None).is_empty());
    }

    #[test]
    fn conf_is_read_like_the_shim_reads_it() {
        assert_eq!(
            conf_real_git("# c\nreal_git = /usr/bin/git\nother = 1\n"),
            Some("/usr/bin/git".into())
        );
        assert_eq!(conf_real_git("real_git =\n"), None);
        assert_eq!(conf_real_git(""), None);
    }
}
