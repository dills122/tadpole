//! `post-checkout` for the clone path (`docs/design/git-hooks.md`, section 5).
//!
//! Plain `git worktree add` runs the repository's `post-checkout` hook once the
//! worktree is filled. The clone flow registers with `--no-checkout`, which
//! skips it, so by default a repository with such a hook is handed to plain Git
//! ([`crate::clone::eligibility`]). A caller that can run a hook in its own
//! process (the shim) may take the hook over:
//!
//! 1. before anything is created, [`resolve`] asks Git which file it would run,
//!    from the directory the command was given in: [`HookLookup::Absent`], [`HookLookup::Disabled`],
//!    [`HookLookup::Found`], or [`HookLookup::Unknown`] (any doubt: the caller
//!    must hand the request to plain Git, nothing has been created);
//! 2. it sets [`CreateOptions::caller_runs_post_checkout`] so the engine no
//!    longer delegates on the hook;
//! 3. once the backend reports `Created`, it calls [`run`], which starts the
//!    file the way Git does and returns the status Git would exit with.
//!
//! A failed hook rolls nothing back; that is plain Git's behaviour too.
//!
//! [`CreateOptions::caller_runs_post_checkout`]: crate::clone::backend::CreateOptions::caller_runs_post_checkout

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::fd::AsFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::git::{ConfigScope, Git};

/// What [`resolve`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookLookup {
    /// Plain Git runs no `post-checkout` here.
    Absent,
    /// The caller explicitly disabled file hooks. Keep them disabled during recovery too.
    Disabled,
    /// Plain Git runs this file.
    Found(PathBuf),
    /// Which file Git would run cannot be told. Hand the request to plain Git.
    Unknown,
}

/// The `post-checkout` file `git worktree add` would run when invoked in
/// `invoking_dir`. `git` must carry the caller's `-c` overrides.
///
/// The hooks directory is what `git rev-parse --git-path hooks` prints there
/// [measured to equal `worktree add`, design section 3]: the shared `hooks`
/// directory, an absolute or `~/` `core.hooksPath`, or a relative one resolved
/// from the top of the invoking worktree. The file counts when it is an
/// executable regular file after symlinks; a file that is not executable is
/// skipped by Git with a hint on standard error.
///
/// [`HookLookup::Unknown`]: a file that is not executable (the hint), an empty `core.hooksPath`, any `hook.*` setting
/// (config-defined hooks run in newer Git too), a Git call that fails, or a
/// directory or file that cannot be read or is not a regular file.
pub fn resolve(git: &Git, invoking_dir: &Path) -> HookLookup {
    let Ok(config) = git.effective_config(invoking_dir) else {
        return HookLookup::Unknown;
    };
    if config.get_str("core.hooksPath") == Some("")
        || config.entries.iter().any(|e| e.key.starts_with("hook."))
    {
        return HookLookup::Unknown;
    }
    let dir = match git.git_path(invoking_dir, "hooks") {
        Ok(d) if d.is_absolute() => d,
        _ => return HookLookup::Unknown,
    };
    // Git's explicit file-hook opt-out (#891). Probing a child of the null
    // device gives ENOTDIR, which remains ambiguous for every other path.
    // Check the literal setting too: Git may normalize a different spelling.
    if let Some(setting) = config
        .get("core.hooksPath")
        .filter(|e| e.value.as_deref() == Some("/dev/null"))
    {
        // The backend runs Git from other worktrees too. Only a direct
        // command override follows it everywhere. Included settings inherit
        // command scope and can change with the worktree or branch.
        let command_include = config.entries.iter().any(|e| {
            e.scope == ConfigScope::Command
                && (e.key == "include.path" || e.key.starts_with("includeif."))
        });
        // Registration runs from the main checkout. Git copies its invoking
        // worktree's config.worktree into the new checkout. An override only
        // lasts for the command, so it cannot fix a different persistent copy.
        if config.get("extensions.worktreeConfig").is_some()
            && !git
                .repo_paths(invoking_dir)
                .is_ok_and(|p| p.git_dir == p.common_dir)
        {
            return HookLookup::Unknown;
        }
        return if setting.scope == ConfigScope::Command
            && !command_include
            && dir.as_os_str() == "/dev/null"
            && fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_char_device())
        {
            HookLookup::Disabled
        } else {
            HookLookup::Unknown
        };
    }
    let file = dir.join("post-checkout");
    match fs::metadata(&file) {
        Ok(m) if m.is_file() && m.permissions().mode() & 0o111 != 0 => HookLookup::Found(file),
        // Not executable: Git skips it but prints a hint, which the clone path
        // would not. A directory or device in the way is odd too.
        Ok(_) => HookLookup::Unknown,
        // A missing file (or a dangling link) is no hook, unless the directory
        // itself cannot be listed.
        Err(e) if e.kind() == io::ErrorKind::NotFound && !dir_unreadable(&dir) => {
            HookLookup::Absent
        }
        Err(_) => HookLookup::Unknown,
    }
}

/// True when `dir` exists but cannot be listed. A missing directory is fine.
fn dir_unreadable(dir: &Path) -> bool {
    match fs::read_dir(dir) {
        Ok(_) => false,
        Err(e) => e.kind() != io::ErrorKind::NotFound,
    }
}

/// Everything [`run`] needs besides the hook itself.
pub struct HookRun<'a> {
    /// The file [`resolve`] found.
    pub hook: &'a Path,
    /// The new worktree: the hook's working directory.
    pub worktree: &'a Path,
    /// The new `HEAD` commit, as Git prints it. Its length picks the null id.
    pub commit: &'a str,
    /// The pinned Git, asked for its exec directory.
    pub git_program: &'a Path,
    /// The caller's `-c name=value` options, passed on as Git does.
    pub git_config: &'a [OsString],
    /// `GIT_PREFIX`: the directory the command was given in, below the top of
    /// its worktree, with a trailing slash, as `git rev-parse --show-prefix`
    /// prints it there; empty at the top [measured, #630].
    pub prefix: &'a OsStr,
    /// Variables set for the hook on top of the caller's environment (the
    /// recursion marker).
    pub extra_env: &'a [(OsString, OsString)],
    /// Set by SIGINT or SIGTERM: the hook is sent SIGTERM and awaited.
    pub cancel: Option<&'a AtomicBool>,
}

/// How a hook ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookStatus {
    Exited(i32),
    /// Killed by this signal.
    Signaled(i32),
}

impl HookStatus {
    /// The status `git worktree add` ends with: the hook's own code, or 128
    /// plus the signal that killed it.
    pub fn exit_code(self) -> i32 {
        match self {
            Self::Exited(c) => c,
            Self::Signaled(s) => 128 + s,
        }
    }
}

/// Runs the hook as `git worktree add` does and says how it ended.
///
/// Working directory the worktree; arguments `<null id> <commit> 1`; standard
/// input closed; standard output sent to standard error, standard error
/// inherited; the caller's environment without `GIT_DIR`, `GIT_WORK_TREE` and
/// `GIT_INDEX_FILE`, plus `GIT_EXEC_PATH`, `GIT_PREFIX` ([`HookRun::prefix`]),
/// Git's exec directory first on `PATH`, and the `-c` options as
/// `GIT_CONFIG_PARAMETERS` [measured, design section 3; `GIT_PREFIX` from a
/// subdirectory, #630].
pub fn run(r: &HookRun<'_>) -> io::Result<HookStatus> {
    let exec_path = exec_path(r.git_program)?;
    let mut cmd = Command::new(r.hook);
    cmd.current_dir(r.worktree)
        .args([&"0".repeat(r.commit.len()), r.commit, "1"])
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_EXEC_PATH", &exec_path)
        .env("GIT_PREFIX", r.prefix)
        .stdin(Stdio::null())
        .stdout(Stdio::from(io::stderr().as_fd().try_clone_to_owned()?));
    let mut path = exec_path.into_vec();
    if let Some(old) = std::env::var_os("PATH") {
        path.push(b':');
        path.extend(old.into_vec());
    }
    cmd.env("PATH", OsString::from_vec(path));
    if !r.git_config.is_empty() {
        let mut params = std::env::var_os("GIT_CONFIG_PARAMETERS")
            .map(OsString::into_vec)
            .unwrap_or_default();
        for c in r.git_config {
            if !params.is_empty() {
                params.push(b' ');
            }
            params.extend(quote_config(c.as_bytes()));
        }
        cmd.env("GIT_CONFIG_PARAMETERS", OsString::from_vec(params));
    }
    for (k, v) in r.extra_env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn()?;
    let pid = i32::try_from(child.id()).map_err(|_| io::Error::other("pid out of range"))?;
    let mut sent = false;
    loop {
        let mut status: libc::c_int = 0;
        // SAFETY: waits for the child this function started; `status` is a
        // valid out-pointer.
        let got = unsafe { libc::waitpid(pid, &mut status, 0) };
        if got == pid {
            // The child is reaped: `Child` must not wait for it again.
            std::mem::forget(child);
            return Ok(if libc::WIFEXITED(status) {
                HookStatus::Exited(libc::WEXITSTATUS(status))
            } else {
                HookStatus::Signaled(libc::WTERMSIG(status))
            });
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            let _ = child.kill();
            return Err(err);
        }
        if !sent && r.cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
            // SAFETY: signals the child this function started.
            unsafe { libc::kill(pid, libc::SIGTERM) };
            sent = true;
        }
    }
}

/// `git --exec-path`, without a trailing newline.
fn exec_path(git_program: &Path) -> io::Result<OsString> {
    let out = Command::new(git_program)
        .env_remove("GIT_EXEC_PATH")
        .arg("--exec-path")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()?;
    let text = out.stdout.strip_suffix(b"\n").unwrap_or(&out.stdout);
    if !out.status.success() || text.is_empty() {
        return Err(io::Error::other("git --exec-path failed"));
    }
    Ok(OsStr::from_bytes(text).to_os_string())
}

/// One `-c` option in the form Git puts in `GIT_CONFIG_PARAMETERS`:
/// `'name'='value'`, or `'name'` for a bare name; single quotes are escaped as
/// `'\''`.
pub(super) fn quote_config(arg: &[u8]) -> Vec<u8> {
    fn quoted(bytes: &[u8]) -> Vec<u8> {
        let mut out = vec![b'\''];
        for &b in bytes {
            if b == b'\'' {
                out.extend_from_slice(b"'\\''");
            } else {
                out.push(b);
            }
        }
        out.push(b'\'');
        out
    }
    match arg.iter().position(|b| *b == b'=') {
        Some(p) => {
            let mut out = quoted(&arg[..p]);
            out.push(b'=');
            out.extend(quoted(&arg[p + 1..]));
            out
        }
        None => quoted(arg),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_options_are_quoted_the_way_git_exports_them() {
        assert_eq!(
            quote_config(b"core.hooksPath=/a b"),
            b"'core.hooksPath'='/a b'"
        );
        assert_eq!(quote_config(b"core.bare"), b"'core.bare'");
        assert_eq!(quote_config(b"a.b=it's"), b"'a.b'='it'\\''s'");
        assert_eq!(quote_config(b"a.b="), b"'a.b'=''");
    }
}
