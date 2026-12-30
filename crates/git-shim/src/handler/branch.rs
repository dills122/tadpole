//! Whether the branch of an `add <path>` or a `-B` is one whose lines the shim can
//! word: a new one, or for `-B` one existing branch that nothing else shares its
//! name with. Everything here only reads, before the creation. A `-b` name is not
//! checked here; the backend refuses one that exists.
//!
//! # Order
//!
//! - [`auto_branch_is_new`] turns away names Git would read as something else
//!   (`-x`, `@{-1}`), then asks Git whether the name is valid, and only then puts
//!   it into a ref pattern: a valid name has no glob characters. An existing
//!   local branch is the answer before a remote-tracking one is looked for.
//! - [`reset_plan`] asks what `refs/heads/<name>` and the bare `<name>` resolve
//!   to. A new branch is taken only when neither resolves. An existing one is
//!   taken only when both are the same id, Git warns of nothing while reading the
//!   name, and the id is a commit. Any difference is plain Git's to word.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use tadpole_core::types::CommitId;

use super::git_calls::{git_read, run_read, run_read_stderr, stdout_of};
use crate::dispatch::Context;

/// What `add <path>` would do about the branch it names after the path.
pub(super) enum AutoBranch {
    /// A valid name, no such branch, no remote-tracking branch of that name.
    New,
    Invalid,
    /// Git checks the existing branch out.
    Exists,
    /// With `worktree.guessRemote` Git would track a remote branch.
    RemoteHasIt,
}

/// The branch name `add <path>` derives: the last component of the path as
/// typed, trailing slashes ignored (the handler already declined those).
pub(super) fn auto_branch_name(path: &OsStr) -> Option<String> {
    let bytes = path.as_bytes();
    let last = bytes.rsplit(|b| *b == b'/').next()?;
    std::str::from_utf8(last).ok().map(str::to_owned)
}

pub(super) fn auto_branch_is_new(ctx: &Context, dir: &Path, name: &str) -> Option<AutoBranch> {
    // Names Git's branch rules reject, and names that would be read as
    // something else (`-x`, `@{-1}`, `@`), are Git's to refuse in its words.
    if name.is_empty() || name.starts_with('-') || name.starts_with('@') {
        return Some(AutoBranch::Invalid);
    }
    let mut cmd = git_read(ctx, dir);
    cmd.args(["check-ref-format", "--branch"]).arg(name);
    match run_read(ctx, cmd)? {
        (Some(0), out) if out.strip_suffix(b"\n") == Some(name.as_bytes()) => {}
        (Some(1 | 128), _) | (Some(0), _) => return Some(AutoBranch::Invalid),
        _ => return None,
    }
    let mut cmd = git_read(ctx, dir);
    cmd.args(["rev-parse", "--verify", "--quiet"])
        .arg(format!("refs/heads/{name}"));
    match run_read(ctx, cmd)?.0 {
        Some(0) => return Some(AutoBranch::Exists),
        Some(1) => {}
        _ => return None,
    }
    // `name` has no glob characters (it passed the branch-name rules).
    let mut cmd = git_read(ctx, dir);
    cmd.args(["for-each-ref", "--count=1", "--format=%(refname)"])
        .arg(format!("refs/remotes/*/{name}"));
    let out = stdout_of(ctx, cmd)?;
    Some(if out.is_empty() {
        AutoBranch::New
    } else {
        AutoBranch::RemoteHasIt
    })
}

/// For `-B <name>`: `Ok(None)` when Git will create a new branch, `Ok(Some(old))`
/// when it will reset the existing branch from `old`, `Err(why)` for plain Git,
/// `None` when it could not be read.
///
/// Git words its first line by reading `<name>` as a revision, not as
/// `refs/heads/<name>` ("resetting branch 'x'; was at <abbrev>" whenever the
/// name resolves, a tag or a remote-tracking branch included), and warns on
/// stderr when the name is ambiguous. The shim words only the plain cases: no
/// such branch and the name resolves to nothing, or the branch exists and the
/// name resolves to it alone, with no warning.
pub(super) fn reset_plan(
    ctx: &Context,
    dir: &Path,
    name: &str,
) -> Option<Result<Option<CommitId>, &'static str>> {
    let verify = |spec: &str| -> Option<Option<CommitId>> {
        let mut cmd = git_read(ctx, dir);
        cmd.args(["rev-parse", "--verify", "--quiet", "--end-of-options"])
            .arg(spec);
        match run_read(ctx, cmd)? {
            (Some(0), out) => {
                let id = std::str::from_utf8(&out).ok()?.trim_end_matches('\n');
                let valid =
                    matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit());
                valid.then(|| Some(CommitId::new(id)))
            }
            (Some(1), _) => Some(None),
            _ => None,
        }
    };
    let branch = verify(&format!("refs/heads/{name}"))?;
    let as_revision = verify(name)?;
    let Some(old) = branch else {
        // No such branch: a name that still resolves (a tag, a remote-tracking
        // branch, an object id) makes Git say "resetting".
        return Some(match as_revision {
            None => Ok(None),
            Some(_) => Err("branch_name_ambiguous"),
        });
    };
    if as_revision.as_ref() != Some(&old) {
        return Some(Err("branch_name_ambiguous"));
    }
    // Same commit, but Git may still warn (`refname 'x' is ambiguous`): any
    // stderr at all from the read Git makes is plain Git's to print.
    let mut cmd = git_read(ctx, dir);
    cmd.args(["rev-parse", "--verify", "--end-of-options"])
        .arg(name);
    match run_read_stderr(ctx, cmd)? {
        (Some(0), err) if err.is_empty() => {}
        (Some(0), _) => return Some(Err("branch_name_ambiguous")),
        _ => return None,
    }
    // The branch must name a commit for Git to word its line this way.
    let peeled = verify(&format!("refs/heads/{name}^{{commit}}"))?;
    if peeled.as_ref() != Some(&old) {
        return Some(Err("branch_name_ambiguous"));
    }
    Some(Ok(Some(old)))
}
