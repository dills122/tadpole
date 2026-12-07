//! Dispatch seam between the parser and whatever creates worktrees.
//!
//! The handler that creates worktrees is `crate::handler::CloneHandler`;
//! [`PassThrough`] declines every form and is the default for tests. A handler
//! may decline (`Dispatch::Passthrough`) at any point before it mutates
//! anything; the shim then runs real Git with the original arguments.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::parse::{parse, Globals, Parsed, Reason, WorktreeAdd};
use crate::signals::CancelToken;

/// What a handler is told about the invocation besides the form itself.
#[derive(Debug, Clone)]
pub struct Context {
    /// Working directory the shim was started in.
    pub cwd: PathBuf,
    /// The `-C` and `-c` options in order. Pass `-c` values on to any Git a
    /// handler runs: launchers use them for security overrides.
    pub globals: Globals,
    /// Set when the shim receives SIGINT or SIGTERM. Give it to the backend
    /// (`CreateOptions::cancel`): it stops running Git children, keeps what
    /// exists, journaled, and returns for recovery.
    pub cancel: CancelToken,
    /// The pinned real Git (absolute). A handler runs this program for every
    /// Git it needs, never `git` from `PATH`, where it would find the shim.
    pub real_git: PathBuf,
    /// Value of the recursion marker (`guard::MARKER_ENV`) for every process a
    /// handler starts: a hook or alias of that Git that calls `git` through
    /// `PATH` reaches a nested shim, which passes straight through.
    pub child_marker: OsString,
}

/// What `decide` needs besides the arguments: where Git is and which recursion
/// marker children get. The entry point fills it from its configuration and guard.
#[derive(Debug, Clone)]
pub struct Pinned {
    pub real_git: PathBuf,
    pub child_marker: OsString,
}

/// A handler's answer for a supported form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dispatch {
    /// Not handled. Nothing was changed. Run real Git.
    Passthrough,
    /// Handled. Exit with this status and run nothing else.
    Handled(u8),
}

/// Takes over supported `worktree add` forms.
pub trait AddHandler {
    fn worktree_add(&self, ctx: &Context, add: &WorktreeAdd) -> Dispatch;
}

/// The default handler: declines everything, so real Git does the work.
#[derive(Debug, Clone, Copy, Default)]
pub struct PassThrough;

impl AddHandler for PassThrough {
    fn worktree_add(&self, _ctx: &Context, _add: &WorktreeAdd) -> Dispatch {
        Dispatch::Passthrough
    }
}

/// What the shim does with one invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Passthrough,
    Handled(u8),
}

/// Variables that can point Git at another repository, index, object store or
/// configuration than the arguments and working directory suggest. If any is
/// set the invocation is uncertain and passes through.
pub const REDIRECTING_ENV: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
];

/// Why `args` pass through, or `None` for a supported form.
pub fn explain(args: &[std::ffi::OsString], has_env: &dyn Fn(&str) -> bool) -> Option<Reason> {
    match parse(args) {
        Parsed::Passthrough(reason) => Some(reason),
        Parsed::WorktreeAdd { .. } if REDIRECTING_ENV.iter().any(|v| has_env(v)) => {
            Some(Reason::RedirectedEnvironment)
        }
        Parsed::WorktreeAdd { .. } => None,
    }
}

/// Decides one invocation. `has_env` answers whether a variable is set.
/// `cancel` is handed to the handler through its [`Context`].
pub fn decide(
    args: &[std::ffi::OsString],
    cwd: &Path,
    has_env: &dyn Fn(&str) -> bool,
    handler: &dyn AddHandler,
    cancel: &CancelToken,
    pinned: &Pinned,
) -> Decision {
    if explain(args, has_env).is_some() {
        return Decision::Passthrough;
    }
    let Parsed::WorktreeAdd { globals, add } = parse(args) else {
        return Decision::Passthrough;
    };
    let ctx = Context {
        cwd: cwd.to_path_buf(),
        globals,
        cancel: cancel.clone(),
        real_git: pinned.real_git.clone(),
        child_marker: pinned.child_marker.clone(),
    };
    match handler.worktree_add(&ctx, &add) {
        Dispatch::Passthrough => Decision::Passthrough,
        Dispatch::Handled(code) => Decision::Handled(code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::{AddTarget, Reason};
    use std::cell::RefCell;
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};

    fn argv(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    fn no_env(_: &str) -> bool {
        false
    }

    fn token() -> CancelToken {
        CancelToken::default()
    }

    fn pinned() -> Pinned {
        Pinned {
            real_git: PathBuf::from("/usr/bin/git"),
            child_marker: OsString::from("1"),
        }
    }

    type Seen = (PathBuf, Vec<OsString>, Vec<OsString>, WorktreeAdd);

    /// Records what it was asked to do and answers with `answer`.
    struct Recorder {
        answer: Dispatch,
        seen: RefCell<Vec<Seen>>,
    }

    impl Recorder {
        fn new(answer: Dispatch) -> Self {
            Recorder {
                answer,
                seen: RefCell::new(Vec::new()),
            }
        }
    }

    impl AddHandler for Recorder {
        fn worktree_add(&self, ctx: &Context, add: &WorktreeAdd) -> Dispatch {
            self.seen.borrow_mut().push((
                ctx.cwd.clone(),
                ctx.globals.dirs.clone(),
                ctx.globals.config.clone(),
                add.clone(),
            ));
            self.answer
        }
    }

    const SUPPORTED: &[&str] = &[
        "-C", "/repo", "-c", "a.b=c", "worktree", "add", "-b", "feat", "wt/x", "abc123",
    ];

    #[test]
    fn a_supported_form_reaches_the_handler_with_context() {
        let h = Recorder::new(Dispatch::Passthrough);
        let d = decide(
            &argv(SUPPORTED),
            Path::new("/cwd"),
            &no_env,
            &h,
            &token(),
            &pinned(),
        );
        assert_eq!(d, Decision::Passthrough);
        let seen = h.seen.borrow();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, PathBuf::from("/cwd"));
        assert_eq!(seen[0].1, argv(&["/repo"]));
        assert_eq!(seen[0].2, argv(&["a.b=c"]));
        assert_eq!(seen[0].3.path, OsString::from("wt/x"));
        assert_eq!(
            seen[0].3.target,
            AddTarget::NewBranch {
                name: "feat".into(),
                commit: "abc123".into()
            }
        );
    }

    #[test]
    fn a_handled_answer_is_returned_with_its_exit_code() {
        let h = Recorder::new(Dispatch::Handled(3));
        assert_eq!(
            decide(
                &argv(SUPPORTED),
                Path::new("/cwd"),
                &no_env,
                &h,
                &token(),
                &pinned()
            ),
            Decision::Handled(3)
        );
    }

    #[test]
    fn the_handler_is_never_asked_about_unsupported_forms() {
        let h = Recorder::new(Dispatch::Handled(0));
        for args in [
            &[][..],
            &["status"],
            &["worktree", "add", "/wt", "main"],
            &["worktree", "add", "--no-checkout", "-d", "/wt", "abc"],
            &["--git-dir=/x", "worktree", "add", "-d", "/wt", "abc"],
        ] {
            assert_eq!(
                decide(
                    &argv(args),
                    Path::new("/cwd"),
                    &no_env,
                    &h,
                    &token(),
                    &pinned()
                ),
                Decision::Passthrough,
                "{args:?}"
            );
        }
        assert!(h.seen.borrow().is_empty());
    }

    #[test]
    fn repository_redirecting_environment_passes_through_before_the_handler() {
        let h = Recorder::new(Dispatch::Handled(0));
        for var in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_COMMON_DIR",
            "GIT_INDEX_FILE",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "GIT_NAMESPACE",
            "GIT_CONFIG_PARAMETERS",
            "GIT_CONFIG_COUNT",
        ] {
            let has = |name: &str| name == var;
            assert_eq!(
                decide(
                    &argv(SUPPORTED),
                    Path::new("/cwd"),
                    &has,
                    &h,
                    &token(),
                    &pinned()
                ),
                Decision::Passthrough,
                "{var}"
            );
        }
        assert!(h.seen.borrow().is_empty());
        assert_eq!(
            explain(&argv(SUPPORTED), &|n: &str| n == "GIT_DIR"),
            Some(Reason::RedirectedEnvironment)
        );
    }

    #[test]
    fn the_default_handler_always_passes_through() {
        assert_eq!(
            decide(
                &argv(SUPPORTED),
                Path::new("/cwd"),
                &no_env,
                &PassThrough,
                &token(),
                &pinned()
            ),
            Decision::Passthrough
        );
    }
}
