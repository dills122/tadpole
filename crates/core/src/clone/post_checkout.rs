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
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use super::backend::{anchor_of, canon, git_dir_of};
use super::journal::{scan_op_records, OpRecord, RecordState};
use super::recovery::{owner_of, Owner};
use crate::git::{ConfigScope, EffectiveConfig, Git, Worktree};

/// What [`resolve`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookLookup {
    /// Plain Git runs no `post-checkout` here.
    Absent,
    /// The caller explicitly disabled file hooks. Keep them disabled during recovery too.
    Disabled {
        /// Git copies config.worktree from the checkout running registration.
        registration_root: Option<PathBuf>,
    },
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
/// directory or file that cannot be read or is not a regular file, or a hook
/// in the checkout registration runs in that the caller's Git would not run.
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
        // Registration can run from main and recovery can refresh another
        // worktree's index. Either can see configured hooks independent of
        // hooksPath that are invisible here, even when the caller is main.
        // An unconditional command include can also supply the override
        // itself without being a direct -c setting.
        let uncertain_hooks = config.entries.iter().any(|e| {
            e.key.starts_with("includeif.")
                || (e.scope == ConfigScope::Command && e.key == "include.path")
        });
        if setting.scope != ConfigScope::Command
            || uncertain_hooks
            || dir.as_os_str() != "/dev/null"
            || !fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_char_device())
        {
            return HookLookup::Unknown;
        }
        let registration_root = if config.get("extensions.worktreeConfig").is_some() {
            let Some(root) = checked_worktree_root(git, invoking_dir) else {
                return HookLookup::Unknown;
            };
            Some(root)
        } else {
            None
        };
        return HookLookup::Disabled { registration_root };
    }
    // Only now: this reads configuration through Git, which follows includes.
    // The `/dev/null` path above has its own bounded, no-follow checks.
    if check_registration_checkout(git, invoking_dir, &config, &dir).is_none() {
        return HookLookup::Unknown;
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

/// Hooks Git runs while the flow registers a worktree or settles an earlier
/// one. `post-checkout` is not among them: `--no-checkout` skips it.
const CHILD_HOOKS: [&str; 2] = ["reference-transaction", "post-index-change"];

/// Registration runs in the main checkout, not where the command was given.
/// `None` when a hook there is hidden from the caller, or that cannot be told.
fn check_registration_checkout(
    git: &Git,
    invoking_dir: &Path,
    caller: &EffectiveConfig,
    caller_hooks: &Path,
) -> Option<()> {
    let paths = git.repo_paths(invoking_dir).ok()?;
    let common = &paths.common_dir;
    // Called from the main checkout, registration runs right there.
    if paths.git_dir == *common {
        return Some(());
    }
    let (_, anchor) = anchor_of(git, common).ok()?;
    check_checkout(git, &anchor, caller, caller_hooks)
}

/// Whether settling earlier unfinished creations for a command given in
/// `invoking_dir` can run no hook plain Git would not run there (#905).
/// Settling runs Git in each one's worktree. When this cannot be shown the
/// caller leaves them for later and creates as usual: settling is best effort,
/// and one stuck record must not stop later adds from sharing.
///
/// `runner` is the Git that settles, exactly as it will be run, and `caller`
/// carries the command's `-c` overrides, which settling does not get.
/// Read-only.
pub(super) fn settling_is_safe(
    runner: &Git,
    caller: &Git,
    invoking_dir: &Path,
    common: &Path,
) -> bool {
    check_unfinished_checkouts(runner, caller, invoking_dir, common).is_some()
}

fn check_unfinished_checkouts(
    runner: &Git,
    caller_git: &Git,
    invoking_dir: &Path,
    common: &Path,
) -> Option<()> {
    // Recovery runs Git in a worktree only for a creation whose owner is dead.
    let records: Vec<_> = scan_op_records(common)
        .records
        .into_iter()
        .filter_map(|(op, record)| match record {
            RecordState::Known(r) if r.kind == "create" && owner_of(&op) == Owner::Dead => Some(r),
            _ => None,
        })
        .collect();
    if records.is_empty() {
        return Some(());
    }
    let caller = caller_git.effective_config(invoking_dir).ok()?;
    let caller_hooks = caller_git.git_path(invoking_dir, "hooks").ok()?;
    let (listed, _) = anchor_of(runner, common).ok()?;
    for record in records {
        if let Some(tree) = tree_to_probe(&record, &listed, common)? {
            check_settled_tree(runner, &tree, &caller, &caller_hooks)?;
        }
    }
    Some(())
}

/// The one worktree recovery would run Git in to settle `record`, chosen as its
/// `create_op` does; `Some(None)` when it would run none. Decided from paths and
/// the `.git` link alone, so nothing that is not ours is read. `None` when that
/// link leads elsewhere, or is not a file: leave the operation alone.
fn tree_to_probe(record: &OpRecord, listed: &[Worktree], common: &Path) -> Option<Option<PathBuf>> {
    let final_path = &record.worktree;
    let Some(name) = final_path.file_name() else {
        return Some(None);
    };
    let hidden = record.staging.join("tree").join(name);
    let registered = |p: &Path| listed.iter().any(|w| canon(&w.path) == canon(p));
    let present = |p: &Path| p.symlink_metadata().is_ok();
    // The second case covers a move cut short: Git still lists the hidden
    // path and the tree is at the final one, which recovery repairs.
    let tree = if registered(&hidden) && present(&hidden) {
        &hidden
    } else if present(final_path) && (registered(final_path) || registered(&hidden)) {
        final_path
    } else {
        return Some(None);
    };
    // A listed path may since hold a clone of its own. Recovery stops before
    // any Git unless `.git` is a file naming a Git directory.
    match fs::metadata(tree.join(".git")) {
        Ok(m) if m.is_file() => {}
        Ok(m) if m.is_dir() => return Some(None),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Some(None),
        _ => return None,
    }
    let Some(admin) = git_dir_of(tree) else {
        return Some(None);
    };
    let ours = canon(&tree.join(admin)).parent() == Some(&canon(&common.join("worktrees")));
    ours.then(|| Some(tree.clone()))
}

/// `None` when settling in `tree` could run a command the caller's Git would
/// not, or that cannot be told. The runner lacks the caller's `-c` options, so
/// only what it would run counts: an override that merely switches something
/// off which is not set there is no reason to wait.
fn check_settled_tree(
    runner: &Git,
    tree: &Path,
    caller: &EffectiveConfig,
    caller_hooks: &Path,
) -> Option<()> {
    let config = runner.effective_config(tree).ok()?;
    let same = |key| config.get(key).map(|e| &e.value) == caller.get(key).map(|e| &e.value);
    let fsmonitor = config.get("core.fsmonitor");
    if config.entries.iter().any(|e| e.key.starts_with("hook."))
        || (fsmonitor.is_some_and(|e| e.value.as_deref() != Some("false"))
            && !same("core.fsmonitor"))
    {
        return None;
    }
    let hooks = runner.git_path(tree, "hooks").ok()?;
    // Another directory's hook of the same name is the caller's own only when
    // both got there through the same setting (a relative `core.hooksPath`).
    if hooks != caller_hooks
        && CHILD_HOOKS.iter().any(|name| {
            runs(&hooks, name) && (!same("core.hooksPath") || !runs(caller_hooks, name))
        })
    {
        return None;
    }
    Some(())
}

/// True when Git would run `name` from the hooks directory `dir`.
fn runs(dir: &Path, name: &str) -> bool {
    fs::metadata(dir.join(name)).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// For registration, which runs with the caller's `-c` options: `None` when the
/// configuration or hooks directory of `checkout` differs in a way that could
/// run a command the caller's would not, or cannot be told. Stricter than
/// [`check_settled_tree`]: Git copies this checkout's `config.worktree` into
/// the new worktree.
fn check_checkout(
    git: &Git,
    checkout: &Path,
    caller: &EffectiveConfig,
    caller_hooks: &Path,
) -> Option<()> {
    let config = git.effective_config(checkout).ok()?;
    let differs = |key| config.get(key).map(|e| &e.value) != caller.get(key).map(|e| &e.value);
    if config.entries.iter().any(|e| e.key.starts_with("hook."))
        || differs("core.hooksPath")
        || differs("core.fsmonitor")
    {
        return None;
    }
    // The same relative `core.hooksPath` names another directory here.
    let hooks = git.git_path(checkout, "hooks").ok()?;
    if hooks != caller_hooks
        && CHILD_HOOKS
            .iter()
            .any(|name| runs(&hooks, name) && !runs(caller_hooks, name))
    {
        return None;
    }
    Some(())
}

/// A worktree list can omit incomplete registrations. Inspect the admin
/// directories themselves before recovery or registration (#904).
fn checked_worktree_root(git: &Git, cwd: &Path) -> Option<PathBuf> {
    let paths = git.repo_paths(cwd).ok()?;
    let common = &paths.common_dir;
    check_worktree_config(git, cwd, common)?;
    let mut found = paths.git_dir == *common;
    let linked = common.join("worktrees");
    match fs::symlink_metadata(&linked) {
        Ok(meta) if meta.is_dir() => {
            for entry in fs::read_dir(linked).ok()? {
                let entry = entry.ok()?;
                if !entry.file_type().ok()?.is_dir() {
                    return None;
                }
                let admin = entry.path();
                check_worktree_config(git, cwd, &admin)?;
                found |= paths.git_dir == admin;
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        _ => return None,
    }
    paths.toplevel.filter(|_| found)
}

fn check_worktree_config(git: &Git, cwd: &Path, admin: &Path) -> Option<()> {
    const LIMIT: u64 = 1 << 20;
    let path = admin.join("config.worktree");
    let meta = match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Some(()),
        result => result.ok()?,
    };
    if !meta.is_file() || meta.len() > LIMIT {
        return None;
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > LIMIT || bytes.contains(&0) {
        return None;
    }
    // Even a currently masked value can persist in the copy. Includes can
    // change meaning at the destination. Never chase them or report values.
    for key in git.config_names(cwd, &bytes).ok()? {
        if matches!(
            key.as_str(),
            "core.hookspath" | "core.fsmonitor" | "include.path"
        ) || key.starts_with("hook.")
            || key.starts_with("includeif.")
        {
            return None;
        }
    }
    Some(())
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
