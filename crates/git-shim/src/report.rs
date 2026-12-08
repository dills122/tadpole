//! What the shim did with one invocation, in one value.
//!
//! The handler (and `dispatch::decide` for forms it never hands over) records an
//! [`Outcome`] in a shared [`Report`]. Two consumers read it after the decision:
//!
//! - the opt-in explain line (`TREEPOOL_GIT_SHIM_EXPLAIN=1`), [`explain_line`];
//! - the spool (`crate::spool`), only for an enabled repository.
//!
//! Neither changes what the shim does or prints by default.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use treepool_core::types::DelegateReason;

/// Environment variable that turns the explain line on. Only the value `1`.
pub const EXPLAIN_ENV: &str = "TREEPOOL_GIT_SHIM_EXPLAIN";

/// How the request named its start point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// `... <path> <commit-ish>`.
    ExplicitCommit,
    /// `-b <name> <path>` or `--detach <path>`: Git's implicit `HEAD`.
    ImplicitHead,
    /// `<path>` alone: a branch named after the path.
    AutoBranch,
}

impl Form {
    pub fn wire_name(self) -> &'static str {
        match self {
            Form::ExplicitCommit => "explicit_commit",
            Form::ImplicitHead => "implicit_head",
            Form::AutoBranch => "auto_branch",
        }
    }
}

/// What happened. The `&'static str` codes are the spool's wire strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The clone backend created and finished the worktree.
    Created {
        path: PathBuf,
        branch: Option<String>,
        form: Form,
    },
    /// Plain Git ran because the backend delegated (typed reason) or because the
    /// request carried a flag it cannot reproduce.
    Delegated { reason: &'static str },
    /// Plain Git ran for a reason that is not a typed delegation.
    Declined { why: &'static str },
    /// Work began and did not finish; the shim exited with `fatal:`.
    Failed {
        path: PathBuf,
        op: Option<String>,
        no_space: bool,
        /// Why it stopped: the failed Git command, its exit status and the first
        /// lines it printed. One line. Absent when the backend recorded none.
        cause: Option<String>,
    },
}

/// A slot the handler writes once and the entry point reads once. Clones share it.
#[derive(Debug, Clone, Default)]
pub struct Report(Arc<Mutex<Option<Outcome>>>);

impl Report {
    /// Records `outcome`, replacing an earlier one.
    pub fn set(&self, outcome: Outcome) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = Some(outcome);
        }
    }

    pub fn get(&self) -> Option<Outcome> {
        self.0.lock().ok().and_then(|slot| slot.clone())
    }
}

/// The wire name of a typed delegation, exactly the strings of
/// `reason_wire_name` in `crates/daemon/src/coverage.rs` and the list in
/// `docs/gates/evidence/shim-spool.md`. Exhaustive: a new core variant does not
/// compile until it is named here.
pub fn delegate_wire_name(r: DelegateReason) -> &'static str {
    use DelegateReason as R;
    match r {
        R::ForceFlag => "force_flag",
        R::ResetBranchFlag => "reset_branch_flag",
        R::OrphanFlag => "orphan_flag",
        R::NoCheckoutFlag => "no_checkout_flag",
        R::SparseCheckout => "sparse_checkout",
        R::PartialClone => "partial_clone",
        R::Submodules => "submodules",
        R::TransformingAttributes => "transforming_attributes",
        R::TransformingConfig => "transforming_config",
        R::PostCheckoutHook => "post_checkout_hook",
        R::HooksUnresolved => "hooks_unresolved",
        R::StaleFacts => "stale_facts",
        R::FactsUnavailable => "facts_unavailable",
        R::StartPointMoved => "start_point_moved",
        R::NoSource => "no_source",
        R::VolumeUnsupported => "volume_unsupported",
        R::VolumeUnknown => "volume_unknown",
    }
}

/// Plain words for a `declined.why` code. Unknown codes are shown as they are.
fn why_text(why: &str) -> &str {
    match why {
        "not_enrolled" => "this repository is not enrolled",
        "paused" => "this repository is paused",
        "not_utf8" => "an argument is not UTF-8",
        "path_form" => "the path form is left to git",
        "repo_unreadable" => "the repository could not be read",
        "bare_repository" => "bare repository",
        "cancelled" => "cancelled by a signal",
        "not_resolvable" => "the start point names no commit",
        "tracking_possible" => "git may set up branch tracking for this start point",
        "tracking_unknown" => "could not tell whether git would set up tracking",
        "tracking_setting" => "branch.autoSetupMerge has a value the shim does not word",
        "tracking_rebase" => "branch.autoSetupRebase is set, git words the tracking line itself",
        "branch_config_present" => "tracking settings for this branch name already exist",
        "git_version_unverified" => "this git's tracking wording was not checked",
        "branch_exists" => "the branch exists, git checks it out",
        "branch_name_invalid" => "the branch name is not valid",
        "remote_branch_guess" => "a remote branch has this name, git may track it",
        "unsupported_form" => "unsupported worktree add form",
        "not_a_worktree_add" => "not a worktree add",
        "unsupported_global" => "unsupported global option",
        "redirected_environment" => "the environment redirects git",
        "nested" => "nested shim (recursion guard)",
        w if w.starts_with("refused_") => "the clone backend refused, git reports it itself",
        other => other,
    }
}

/// The one explain line, without a trailing newline. Starts with
/// `treepool-shim:` so it is easy to find and to filter out.
pub fn explain_line(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Created { form, .. } => format!(
            "treepool-shim: created through the clone backend ({})",
            form.wire_name()
        ),
        Outcome::Delegated { reason } => {
            format!("treepool-shim: passed through to git: the backend delegated ({reason})")
        }
        Outcome::Declined { why } => {
            format!(
                "treepool-shim: passed through to git ({why}): {}",
                why_text(why)
            )
        }
        Outcome::Failed {
            op,
            no_space,
            cause,
            ..
        } => format!(
            "treepool-shim: creation did not finish{}{}{}; the unfinished worktree was kept",
            op.as_deref()
                .map(|o| format!(" (operation {o})"))
                .unwrap_or_default(),
            if *no_space { ", no space" } else { "" },
            cause
                .as_deref()
                .map(|c| format!(": {c}"))
                .unwrap_or_default()
        ),
    }
}

/// True when the environment value turns explain on: exactly `1`.
pub fn explain_enabled(value: Option<&std::ffi::OsStr>) -> bool {
    value == Some(std::ffi::OsStr::new("1"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_delegate_reason_has_the_documented_wire_name() {
        let doc = include_str!("../../../docs/gates/evidence/shim-spool.md");
        for r in [
            DelegateReason::ForceFlag,
            DelegateReason::ResetBranchFlag,
            DelegateReason::OrphanFlag,
            DelegateReason::NoCheckoutFlag,
            DelegateReason::SparseCheckout,
            DelegateReason::PartialClone,
            DelegateReason::Submodules,
            DelegateReason::TransformingAttributes,
            DelegateReason::TransformingConfig,
            DelegateReason::PostCheckoutHook,
            DelegateReason::HooksUnresolved,
            DelegateReason::StaleFacts,
            DelegateReason::FactsUnavailable,
            DelegateReason::StartPointMoved,
            DelegateReason::NoSource,
            DelegateReason::VolumeUnsupported,
            DelegateReason::VolumeUnknown,
        ] {
            let name = delegate_wire_name(r);
            assert!(
                doc.contains(&format!("`{name}`")),
                "{name} is missing from docs/gates/evidence/shim-spool.md"
            );
        }
    }

    #[test]
    fn explain_is_on_only_for_exactly_one() {
        use std::ffi::OsStr;
        assert!(explain_enabled(Some(OsStr::new("1"))));
        for off in ["", "0", "true", "yes", "2", "1 ", " 1", "01"] {
            assert!(!explain_enabled(Some(OsStr::new(off))), "{off:?}");
        }
        assert!(!explain_enabled(None));
    }

    #[test]
    fn an_explain_line_is_one_line_that_starts_with_the_prefix() {
        for o in [
            Outcome::Created {
                path: "/x".into(),
                branch: None,
                form: Form::AutoBranch,
            },
            Outcome::Delegated {
                reason: "sparse_checkout",
            },
            Outcome::Declined {
                why: "refused_path_exists",
            },
            Outcome::Declined { why: "novel_code" },
            Outcome::Failed {
                path: "/x\ny".into(),
                op: Some("op-1".into()),
                no_space: true,
                cause: None,
            },
        ] {
            let line = explain_line(&o);
            assert!(line.starts_with("treepool-shim: "), "{line}");
            assert!(!line.contains('\n'), "{line:?}");
        }
    }
}
