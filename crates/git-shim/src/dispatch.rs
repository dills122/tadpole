//! Dispatch seam between the parser and whatever creates worktrees.
//!
//! The handler that creates worktrees is `crate::handler::CloneHandler`;
//! [`PassThrough`] declines every form and is the default for tests. A handler
//! may decline (`Dispatch::Passthrough`) at any point before it mutates
//! anything; the shim then runs real Git with the original arguments.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::injected::{IndexedConfig, Rejection};
use crate::parse::{
    parse, parse_globals, unreproducible_flag, Globals, Parsed, Reason, WorktreeAdd,
};
use crate::report::{Outcome, Report};
use crate::signals::CancelToken;

/// What a handler is told about the invocation besides the form itself.
#[derive(Debug, Clone)]
pub struct Context {
    /// Working directory the shim was started in.
    pub cwd: PathBuf,
    pub(crate) indexed: IndexedConfig,
    /// The `-C` and `-c` options in order. Pass `-c` values on to any Git a
    /// handler runs: launchers use them for security overrides.
    pub globals: Globals,
    /// Set when the shim receives SIGINT or SIGTERM. Give it to the backend
    /// (`CreateOptions::cancel`): it stops running Git children, keeps what
    /// exists, journaled, and returns for recovery.
    pub cancel: CancelToken,
    /// The Git a handler runs for every Git call it makes, never `git` from
    /// `PATH`, where it would find the shim: the pin, or the real Git behind
    /// Apple's `/usr/bin/git` launcher ([`Pinned::spawn_git`]). Only Tadpole's
    /// own Git calls skip the launcher; a pass-through runs the pin as
    /// configured (#630).
    pub real_git: PathBuf,
    /// Value of the recursion marker (`guard::MARKER_ENV`) for every process a
    /// handler starts: a hook or alias of that Git that calls `git` through
    /// `PATH` reaches a nested shim, which passes straight through.
    pub child_marker: OsString,
    /// Where the handler records what it did (for the explain line and the
    /// spool). Every clone shares one slot.
    pub report: Report,
}

/// What `decide` needs besides the arguments: where Git is and which recursion
/// marker children get. The entry point fills it from its configuration and guard.
#[derive(Debug, Clone)]
pub struct Pinned {
    /// The pin as configured. A pass-through runs exactly this program, so
    /// everything Git starts sees the environment plain Git gives it (Apple's
    /// launcher adds `SDKROOT`, `CPATH`, `LIBRARY_PATH` and `MANPATH`, #630).
    pub real_git: PathBuf,
    /// Maps the pin to the Git a handler spawns ([`Context::real_git`]).
    /// Called only when a handler is asked, so a pass-through never pays for
    /// it. The entry point uses `tadpole_core::git::launcher::resolve_unverified`.
    pub spawn_git: fn(&Path) -> PathBuf,
    pub child_marker: OsString,
    /// Filled by `decide` and the handler; the entry point reads it afterwards.
    pub report: Report,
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

    /// Best-effort bookkeeping only, before handing an add to plain Git.
    fn early_decline(
        &self,
        _ctx: &Context,
        _why: &'static str,
        _key: Option<&str>,
        _add: Option<&WorktreeAdd>,
    ) {
    }

    /// A `worktree add` the parser leaves to Git carried a flag the clone backend
    /// cannot reproduce (`reason` is its delegation name, for example
    /// `reset_branch_flag`). Called before the pass-through, for bookkeeping
    /// only: the answer is always plain Git. The default does nothing.
    fn unreproducible_flag(&self, _ctx: &Context, _reason: &'static str) {}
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

/// Why `args` pass through, or `None` for a supported form.
pub fn explain(args: &[OsString], get_env: &dyn Fn(&str) -> Option<OsString>) -> Option<Reason> {
    match parse(args) {
        Parsed::Passthrough(reason) => Some(reason),
        Parsed::WorktreeAdd { .. } => IndexedConfig::read(get_env).err().map(|r| r.reason),
    }
}

/// The spool/explain code for a form the parser or the environment declines.
fn parse_decline(reason: Reason) -> &'static str {
    match reason {
        Reason::NotWorktreeAdd => "not_a_worktree_add",
        Reason::UnknownGlobal | Reason::MalformedGlobal => "unsupported_global",
        Reason::UnsupportedAddForm => "unsupported_form",
        Reason::InjectedConfigNotAllowed => "injected_config_not_allowed",
        Reason::MalformedInjectedConfig => "malformed_injected_config",
        Reason::RedirectedEnvironment => "redirected_environment",
    }
}

/// Decides one invocation. `get_env` reads the caller’s environment.
/// `cancel` is handed to the handler through its [`Context`].
pub fn decide(
    args: &[std::ffi::OsString],
    cwd: &Path,
    get_env: &dyn Fn(&str) -> Option<OsString>,
    handler: &dyn AddHandler,
    cancel: &CancelToken,
    pinned: &Pinned,
) -> Decision {
    let context = |globals: Globals, indexed| Context {
        indexed,
        cwd: cwd.to_path_buf(),
        globals,
        cancel: cancel.clone(),
        real_git: (pinned.spawn_git)(&pinned.real_git),
        child_marker: pinned.child_marker.clone(),
        report: pinned.report.clone(),
    };
    let decline = |rejection: Rejection, globals: Option<Globals>, add: Option<&WorktreeAdd>| {
        let why = parse_decline(rejection.reason);
        pinned.report.set(Outcome::Declined { why });
        if let Some(globals) = globals {
            handler.early_decline(
                &context(globals, IndexedConfig::default()),
                why,
                rejection.key.as_deref(),
                add,
            );
        }
        Decision::Passthrough
    };
    let (globals, add) = match parse(args) {
        Parsed::WorktreeAdd { globals, add } => (globals, add),
        Parsed::Passthrough(Reason::UnsupportedAddForm) => {
            let globals = || parse_globals(args).ok().map(|(g, _)| g);
            let indexed = match IndexedConfig::read(get_env) {
                Ok(indexed) => indexed,
                Err(rejection) => return decline(rejection, globals(), None),
            };
            if let Some((globals, flag)) = unreproducible_flag(args) {
                pinned.report.set(Outcome::Declined {
                    why: "unsupported_form",
                });
                handler.unreproducible_flag(&context(globals, indexed), flag);
                return Decision::Passthrough;
            }
            return decline(Reason::UnsupportedAddForm.into(), globals(), None);
        }
        Parsed::Passthrough(reason) => return decline(reason.into(), None, None),
    };
    let indexed = match IndexedConfig::read(get_env) {
        Ok(indexed) => indexed,
        Err(rejection) => return decline(rejection, Some(globals), Some(&add)),
    };
    let ctx = context(globals, indexed);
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

    fn no_env(_: &str) -> Option<OsString> {
        None
    }

    fn token() -> CancelToken {
        CancelToken::default()
    }

    fn pinned() -> Pinned {
        Pinned {
            real_git: PathBuf::from("/usr/bin/git"),
            spawn_git: |p| p.to_path_buf(),
            child_marker: OsString::from("1"),
            report: Report::default(),
        }
    }

    type Seen = (PathBuf, Vec<OsString>, Vec<OsString>, WorktreeAdd, PathBuf);

    /// Records what it was asked to do and answers with `answer`.
    struct Recorder {
        answer: Dispatch,
        seen: RefCell<Vec<Seen>>,
        /// `Context::real_git` of each `unreproducible_flag` call.
        flagged: RefCell<Vec<PathBuf>>,
    }

    impl Recorder {
        fn new(answer: Dispatch) -> Self {
            Recorder {
                answer,
                seen: RefCell::new(Vec::new()),
                flagged: RefCell::new(Vec::new()),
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
                ctx.real_git.clone(),
            ));
            self.answer
        }

        fn unreproducible_flag(&self, ctx: &Context, _reason: &'static str) {
            self.flagged.borrow_mut().push(ctx.real_git.clone());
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
                commit: Some("abc123".into())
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
            "GIT_CONFIG",
            "GIT_CONFIG_PARAMETERS",
            "GIT_CONFIG_COUNT",
        ] {
            let has = |name: &str| (name == var).then(OsString::new);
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
            explain(&argv(SUPPORTED), &|n: &str| (n == "GIT_DIR")
                .then(OsString::new)),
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

    /// The pin is resolved for a handler only (#630): the handler's own Git
    /// calls may skip Apple's launcher, a pass-through never does, and the
    /// resolver does not run for a call no handler sees.
    #[test]
    fn only_a_handler_gets_the_resolved_git_and_only_when_asked() {
        fn resolved(_: &Path) -> PathBuf {
            PathBuf::from("/Xcode.app/Contents/Developer/usr/bin/git")
        }
        thread_local!(static CALLS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });
        fn counting(p: &Path) -> PathBuf {
            CALLS.with(|c| c.set(c.get() + 1));
            resolved(p)
        }
        let pin = Pinned {
            spawn_git: counting,
            ..pinned()
        };
        let h = Recorder::new(Dispatch::Passthrough);
        let run =
            |args: &[&str]| decide(&argv(args), Path::new("/cwd"), &no_env, &h, &token(), &pin);
        assert_eq!(run(&["status"]), Decision::Passthrough);
        assert_eq!(
            CALLS.with(|c| c.get()),
            0,
            "a plain pass-through resolved the pin"
        );
        assert_eq!(run(SUPPORTED), Decision::Passthrough);
        assert_eq!(h.seen.borrow()[0].4, resolved(Path::new("")));
        assert_eq!(
            run(&["worktree", "add", "--force", "/wt", "main"]),
            Decision::Passthrough
        );
        assert_eq!(*h.flagged.borrow(), [resolved(Path::new(""))]);
        assert_eq!(CALLS.with(|c| c.get()), 2);
        // The pin itself, what the entry point execs, is left as configured.
        assert_eq!(pin.real_git, PathBuf::from("/usr/bin/git"));
    }
}
