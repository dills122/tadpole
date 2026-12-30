//! Prints Git's own lines after a creation, in Git's words.
//!
//! On standard error `Preparing worktree (new branch '<name>')`,
//! `Preparing worktree (resetting branch '<name>'; was at <abbrev>)` or
//! `Preparing worktree (detached HEAD <abbrev>)`. On standard output
//! `branch '<new>' set up to track '<origin/main>'.` when Git set that up, then
//! `HEAD is now at <abbrev> <subject>`. The abbreviation and subject are asked of
//! the pinned Git, so `core.abbrev` and the like hold.
//!
//! # Order
//!
//! - [`messages_in_english`] is asked before anything is created. The lines exist
//!   in English only, and once the worktree is there plain Git can no longer be
//!   asked to word them.
//! - [`announce`] asks Git for the abbreviations and the subject first, then
//!   writes the lines in the order above. An error in writing is ignored: the
//!   worktree exists either way. When Git cannot give the abbreviation, the full
//!   id stands in on standard error and the `HEAD is now at` line is left out.

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;

use tadpole_core::types::CommitId;

use super::git_calls::{git_read, stdout_of};
use crate::dispatch::Context;

/// Whether Git's messages are surely English here, so the lines [`announce`]
/// prints equal Git's own. `var` reads one environment variable.
///
/// gettext takes the message locale from the first non-empty of `LC_ALL`,
/// `LC_MESSAGES` and `LANG` (none means the C locale), and a non-C locale lets
/// `LANGUAGE` name a list of languages to try first. English means: that locale
/// is `C`, `C.<codeset>`, `POSIX` or `en*`, and every `LANGUAGE` entry is too.
/// Anything else, or a value that is not UTF-8, is "maybe translated": the
/// shim then passes through even where Git is built without translations,
/// because it cannot tell cheaply which Git it has.
pub(super) fn messages_in_english(var: &dyn Fn(&str) -> Option<OsString>) -> bool {
    fn english_or_c(tag: &str) -> bool {
        tag == "C"
            || tag == "POSIX"
            || tag.starts_with("C.")
            || tag == "en"
            || ["en_", "en.", "en@"].iter().any(|p| tag.starts_with(p))
    }
    let set = |name: &str| var(name).filter(|v| !v.is_empty());
    let locale = set("LC_ALL")
        .or_else(|| set("LC_MESSAGES"))
        .or_else(|| set("LANG"));
    let locale_ok = locale.is_none_or(|l| l.to_str().is_some_and(english_or_c));
    let language_ok = set("LANGUAGE").is_none_or(|l| {
        l.to_str()
            .is_some_and(|l| l.split(':').filter(|t| !t.is_empty()).all(english_or_c))
    });
    locale_ok && language_ok
}

/// Prints what Git prints after creating a worktree, in Git's words.
///
/// `reset_from` is where an existing branch was before `-B` reset it.
/// `tracked` is `(new branch, tracking branch)` when Git set up tracking: its
/// line goes to standard output before "HEAD is now at", as Git's does.
pub(super) fn announce(
    ctx: &Context,
    dir: &Path,
    commit: &CommitId,
    branch: Option<&str>,
    reset_from: Option<&CommitId>,
    tracked: Option<(&str, &str)>,
) {
    let (abbrev, subject) = abbrev_and_subject(ctx, dir, commit);
    let was_at = reset_from.map(|from| {
        abbrev_and_subject(ctx, dir, from)
            .0
            .unwrap_or_else(|| from.as_str().to_owned())
    });
    let mut err = std::io::stderr().lock();
    let _ = match (branch, was_at) {
        (Some(name), Some(was)) => writeln!(
            err,
            "Preparing worktree (resetting branch '{name}'; was at {was})"
        ),
        (Some(name), None) => writeln!(err, "Preparing worktree (new branch '{name}')"),
        (None, _) => writeln!(
            err,
            "Preparing worktree (detached HEAD {})",
            abbrev.as_deref().unwrap_or(commit.as_str())
        ),
    };
    let _ = err.flush();
    drop(err);
    if let Some((name, upstream)) = tracked {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "branch '{name}' set up to track '{upstream}'.");
        let _ = out.flush();
    }
    if let Some(abbrev) = abbrev {
        let mut out = std::io::stdout().lock();
        let _ = match subject {
            Some(s) => writeln!(out, "HEAD is now at {abbrev} {s}"),
            None => writeln!(out, "HEAD is now at {abbrev}"),
        };
        let _ = out.flush();
    }
}

/// The abbreviated id and one-line subject Git shows for `commit`.
fn abbrev_and_subject(
    ctx: &Context,
    dir: &Path,
    commit: &CommitId,
) -> (Option<String>, Option<String>) {
    let mut cmd = git_read(ctx, dir);
    cmd.args(["log", "-1", "--no-show-signature", "--format=%h%x00%s"])
        .arg(commit.as_str())
        .arg("--");
    let Some(out) = stdout_of(ctx, cmd) else {
        return (None, None);
    };
    let text = String::from_utf8_lossy(&out);
    let text = text.strip_suffix('\n').unwrap_or(&text);
    match text.split_once('\0') {
        Some((h, s)) if !h.is_empty() => (Some(h.to_owned()), Some(s.to_owned())),
        _ => (None, None),
    }
}
