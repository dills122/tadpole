//! Argument parser.
//!
//! Recognizes repeated `-C` and `-c`, a short list of harmless global flags,
//! and exactly these `worktree add` forms:
//!
//! - `worktree add --detach|-d <path> [<commit>]`
//! - `worktree add -b <branch> <path> [<commit>]`
//! - `worktree add -B <branch> <path> [<commit>]` (create the branch, or reset
//!   an existing one; the handler and backend leave a branch another worktree
//!   has checked out to Git, which refuses)
//! - `worktree add <path>` (a new branch named after the path's last
//!   component, started at `HEAD`; the handler checks the branch is new)
//!
//! plus, in any order, the flags `-q`/`--quiet`, `--lock [--reason <text>]`
//! (`--reason` only after `--lock`) and, with `-b` or `-B` only, one of
//! `--track` and `--no-track`; each at most once, exact tokens.
//!
//! A missing commit is Git's implicit `HEAD`: the parser keeps it as `None`
//! and the handler resolves `HEAD` like any other commit-ish.
//!
//! Anything else is [`Parsed::Passthrough`]: unknown or repository-changing
//! global options (`--git-dir`, `--work-tree`, `--bare`, ...), other
//! subcommands, `--force`, `-b` with `-B`, `--no-checkout` (the Codex restore
//! path), `--track` with `--no-track`, either of those without a new branch,
//! checkout of an existing branch (`add <path> <branch>`),
//! abbreviated long options, `--`, and empty or option-looking values. Git
//! permutes options and positionals, so options may follow the positionals.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// Global options the shim understood before the subcommand.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Globals {
    /// Every `-C <path>` value in the order given.
    pub dirs: Vec<OsString>,
    /// Every `-c <name=value>` value in the order given.
    pub config: Vec<OsString>,
}

impl Globals {
    /// Directory Git would work in: each `-C` applied in order from `cwd`
    /// (an absolute one replaces what came before it). Lexical; nothing is
    /// canonicalized or touched.
    pub fn base_dir(&self, cwd: &Path) -> PathBuf {
        let mut dir = cwd.to_path_buf();
        for d in &self.dirs {
            dir.push(d);
        }
        dir
    }
}

/// What a supported `worktree add` creates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddTarget {
    /// `--detach <path> [<commit>]`; `None` is Git's implicit `HEAD`.
    Detached { commit: Option<OsString> },
    /// `-b <name> <path> [<commit>]`; `None` is Git's implicit `HEAD`.
    NewBranch {
        name: OsString,
        commit: Option<OsString>,
    },
    /// `<path>` alone: Git names a new branch after the path's last component
    /// and starts it at `HEAD`, or checks the branch out if it exists (the
    /// handler passes that through).
    AutoBranch,
}

/// A supported `worktree add`. `path` and the commit are exactly as typed:
/// relative paths are relative to [`Globals::base_dir`], and the commit-ish is
/// not resolved here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeAdd {
    pub path: OsString,
    pub target: AddTarget,
    /// `-q` / `--quiet`: none of Git's progress lines.
    pub quiet: bool,
    /// `--lock [--reason <text>]`: `Some(reason)` when the worktree is created
    /// locked; the reason is `None` for Git's own default.
    pub lock: Option<Option<OsString>>,
    /// `--track` (only with `-b` or `-B`).
    pub track: bool,
    /// `--no-track` (only with `-b` or `-B`): Git sets up no upstream.
    pub no_track: bool,
    /// `-B` rather than `-b`: Git creates the branch, or resets an existing one
    /// that no worktree has checked out. Only with [`AddTarget::NewBranch`].
    pub reset_branch: bool,
}

/// Why an invocation is not ours. For diagnostics and tests only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// Another subcommand, or none.
    NotWorktreeAdd,
    /// A global option the shim does not model.
    UnknownGlobal,
    /// `-C` or `-c` without its value.
    MalformedGlobal,
    /// `worktree add` in a shape outside the two supported forms.
    UnsupportedAddForm,
    /// Repository-local variables in the environment may redirect Git.
    RedirectedEnvironment,
    InjectedConfigNotAllowed,
    MalformedInjectedConfig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parsed {
    WorktreeAdd { globals: Globals, add: WorktreeAdd },
    Passthrough(Reason),
}

/// Global flags that take no value and do not change which repository or
/// configuration Git uses.
const HARMLESS_FLAGS: &[&str] = &[
    "--no-pager",
    "-P",
    "--no-optional-locks",
    "--no-lazy-fetch",
    "--no-advice",
];

/// The global options before the subcommand: `Ok((globals, index of the
/// subcommand))`, or why they are not ours.
pub(crate) fn parse_globals(args: &[OsString]) -> Result<(Globals, usize), Reason> {
    let mut globals = Globals::default();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_os_str();
        if arg == "-C" || arg == "-c" {
            let Some(value) = args.get(i + 1) else {
                return Err(Reason::MalformedGlobal);
            };
            if arg == "-C" {
                globals.dirs.push(value.clone());
            } else {
                globals.config.push(value.clone());
            }
            i += 2;
        } else if HARMLESS_FLAGS.iter().any(|f| arg == *f) {
            i += 1;
        } else if arg.as_bytes().first() == Some(&b'-') {
            return Err(Reason::UnknownGlobal);
        } else {
            break;
        }
    }
    Ok((globals, i))
}

/// True when `args[i..]` start `worktree add`.
fn is_worktree_add(args: &[OsString], i: usize) -> bool {
    args.get(i).map(OsString::as_os_str) == Some(OsStr::new("worktree"))
        && args.get(i + 1).map(OsString::as_os_str) == Some(OsStr::new("add"))
}

/// Parses `args` (argv without the program name).
pub fn parse(args: &[OsString]) -> Parsed {
    let (globals, i) = match parse_globals(args) {
        Ok(found) => found,
        Err(reason) => return Parsed::Passthrough(reason),
    };
    if !is_worktree_add(args, i) {
        return Parsed::Passthrough(Reason::NotWorktreeAdd);
    }
    match parse_add(&args[i + 2..]) {
        Some(add) => Parsed::WorktreeAdd { globals, add },
        None => Parsed::Passthrough(Reason::UnsupportedAddForm),
    }
}

/// For a `worktree add` the parser leaves to Git: the wire name of the first
/// flag the clone backend cannot reproduce (`force_flag`, `reset_branch_flag`,
/// `orphan_flag`, `no_checkout_flag`) and the global options. `None` when the
/// invocation is not a `worktree add` with global options the shim understood,
/// or carries none of those flags. Exact tokens only; nothing after `--`.
pub fn unreproducible_flag(args: &[OsString]) -> Option<(Globals, &'static str)> {
    let (globals, i) = parse_globals(args).ok()?;
    if !is_worktree_add(args, i) {
        return None;
    }
    for arg in &args[i + 2..] {
        let name = match arg.to_str()? {
            "--" => return None,
            "--force" | "-f" => "force_flag",
            "-B" => "reset_branch_flag",
            "--orphan" => "orphan_flag",
            "--no-checkout" => "no_checkout_flag",
            _ => continue,
        };
        return Some((globals, name));
    }
    None
}

/// `None` unless the arguments after `worktree add` are exactly a supported form.
fn parse_add(args: &[OsString]) -> Option<WorktreeAdd> {
    let mut detach = false;
    let mut branch: Option<&OsString> = None;
    let mut reset_branch = false;
    let mut quiet = false;
    let mut lock = false;
    let mut reason: Option<&OsString> = None;
    let mut track = false;
    let mut no_track = false;
    let mut positionals: Vec<&OsString> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--detach" || arg == "-d" {
            if detach {
                return None;
            }
            detach = true;
            i += 1;
        } else if arg == "-b" || arg == "-B" {
            // One of them, once: Git refuses `-b` with `-B`.
            if branch.is_some() {
                return None;
            }
            branch = Some(args.get(i + 1)?);
            reset_branch = arg == "-B";
            i += 2;
        } else if arg == "-q" || arg == "--quiet" {
            if quiet {
                return None;
            }
            quiet = true;
            i += 1;
        } else if arg == "--lock" {
            if lock {
                return None;
            }
            lock = true;
            i += 1;
        } else if arg == "--reason" {
            let value = args.get(i + 1)?;
            if reason.is_some() || value.is_empty() || value.as_bytes().first() == Some(&b'-') {
                return None;
            }
            reason = Some(value);
            i += 2;
        } else if arg == "--track" {
            if track {
                return None;
            }
            track = true;
            i += 1;
        } else if arg == "--no-track" {
            if no_track {
                return None;
            }
            no_track = true;
            i += 1;
        } else if arg.as_bytes().first() == Some(&b'-') {
            return None;
        } else {
            positionals.push(arg);
            i += 1;
        }
    }
    let (path, commit) = match positionals[..] {
        [path] => (path, None),
        [path, commit] => (path, Some(commit)),
        _ => return None,
    };
    if path.is_empty() || commit.is_some_and(|c| c.is_empty()) {
        return None;
    }
    // `--reason` belongs to `--lock`; `--track` and `--no-track` to a new
    // branch, and together the last one wins in Git: not ours.
    if (reason.is_some() && !lock)
        || ((track || no_track) && branch.is_none())
        || (track && no_track)
    {
        return None;
    }
    let commit = commit.cloned();
    let target = match (detach, branch, &commit) {
        (true, None, _) => AddTarget::Detached { commit },
        (false, Some(name), _) => {
            if name.is_empty() || name.as_bytes().first() == Some(&b'-') {
                return None;
            }
            AddTarget::NewBranch {
                name: name.clone(),
                commit,
            }
        }
        // `add <path>`; with a commit it is a checkout of an existing branch
        // (or another form Git decides), which is not ours.
        (false, None, None) => AddTarget::AutoBranch,
        _ => return None,
    };
    Some(WorktreeAdd {
        path: path.clone(),
        target,
        quiet,
        lock: lock.then(|| reason.cloned()),
        track,
        no_track,
        reset_branch,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    fn argv(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    fn supported(args: &[&str]) -> Parsed {
        let parsed = parse(&argv(args));
        assert!(
            matches!(parsed, Parsed::WorktreeAdd { .. }),
            "expected a supported form for {args:?}, got {parsed:?}"
        );
        parsed
    }

    fn passes_through(args: &[&str]) -> Reason {
        match parse(&argv(args)) {
            Parsed::Passthrough(reason) => reason,
            other => panic!("expected passthrough for {args:?}, got {other:?}"),
        }
    }

    // --- shapes recorded in docs/launcher-check.md -------------------------

    #[test]
    fn orchestrator_new_branch_at_base_is_supported() {
        // `-C repo worktree add -b branch path base`
        let Parsed::WorktreeAdd { globals, add } = supported(&[
            "-C",
            "/repo",
            "worktree",
            "add",
            "-b",
            "feature",
            "/wt/feature",
            "abc123",
        ]) else {
            unreachable!()
        };
        assert_eq!(globals.dirs, argv(&["/repo"]));
        assert!(globals.config.is_empty());
        assert_eq!(
            add,
            WorktreeAdd {
                path: "/wt/feature".into(),
                target: AddTarget::NewBranch {
                    name: "feature".into(),
                    commit: Some("abc123".into())
                },
                quiet: false,
                lock: None,
                track: false,
                no_track: false,
                reset_branch: false,
            }
        );
    }

    #[test]
    fn orchestrator_existing_branch_checkout_passes_through() {
        // `-C repo worktree add path branch`: no -b, no --detach.
        assert_eq!(
            passes_through(&["-C", "/repo", "worktree", "add", "/wt/x", "main"]),
            Reason::UnsupportedAddForm
        );
    }

    #[test]
    fn orchestrator_force_passes_through() {
        assert_eq!(
            passes_through(&[
                "-C", "/repo", "worktree", "add", "--force", "-b", "b", "/wt/x", "abc"
            ]),
            Reason::UnsupportedAddForm
        );
    }

    #[test]
    fn codex_detach_at_revision_with_overrides_is_supported() {
        let Parsed::WorktreeAdd { globals, add } = supported(&[
            "-c",
            "safe.bareRepository=explicit",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "worktree",
            "add",
            "--detach",
            "/wt/codex",
            "abc123",
        ]) else {
            unreachable!()
        };
        assert_eq!(
            globals.config,
            argv(&[
                "safe.bareRepository=explicit",
                "core.hooksPath=/dev/null",
                "core.fsmonitor=false"
            ])
        );
        assert_eq!(
            add.target,
            AddTarget::Detached {
                commit: Some("abc123".into())
            }
        );
        assert_eq!(add.path, OsString::from("/wt/codex"));
    }

    #[test]
    fn codex_restore_form_passes_through() {
        // `-d --no-checkout`: the restore path must be untouched.
        assert_eq!(
            passes_through(&[
                "-c",
                "core.hooksPath=/dev/null",
                "worktree",
                "add",
                "-d",
                "--no-checkout",
                "/wt/r",
                "abc"
            ]),
            Reason::UnsupportedAddForm
        );
    }

    #[test]
    fn claude_reset_branch_form_is_supported() {
        // `-c ... -c checkout.workers=10 worktree add --no-track -B b path HEAD^{commit}`
        let Parsed::WorktreeAdd { globals, add } = supported(&[
            "-c",
            "core.fsmonitor=false",
            "-c",
            "checkout.workers=10",
            "worktree",
            "add",
            "--no-track",
            "-B",
            "worktree-probe",
            "/fx/.claude/worktrees/probe",
            "HEAD^{commit}",
        ]) else {
            unreachable!()
        };
        assert_eq!(
            globals.config,
            argv(&["core.fsmonitor=false", "checkout.workers=10"])
        );
        assert_eq!(
            add,
            WorktreeAdd {
                path: "/fx/.claude/worktrees/probe".into(),
                target: AddTarget::NewBranch {
                    name: "worktree-probe".into(),
                    commit: Some("HEAD^{commit}".into())
                },
                quiet: false,
                lock: None,
                track: false,
                no_track: true,
                reset_branch: true,
            }
        );
    }

    #[test]
    fn vscode_new_branch_without_tracking_is_supported() {
        // `worktree add -b <branch> --no-track <path> <ref>`
        let Parsed::WorktreeAdd { add, .. } = supported(&[
            "worktree",
            "add",
            "-b",
            "feature",
            "--no-track",
            "/wt/feature",
            "origin/main",
        ]) else {
            unreachable!()
        };
        assert_eq!(
            add.target,
            AddTarget::NewBranch {
                name: "feature".into(),
                commit: Some("origin/main".into())
            }
        );
        assert!(add.no_track && !add.track && !add.reset_branch);
        // `-B` alone, with no commit: Git's implicit `HEAD`.
        let Parsed::WorktreeAdd { add, .. } = supported(&["worktree", "add", "-B", "b", "/wt"])
        else {
            unreachable!()
        };
        assert_eq!(
            add.target,
            AddTarget::NewBranch {
                name: "b".into(),
                commit: None
            }
        );
        assert!(add.reset_branch && !add.no_track);
    }

    #[test]
    fn reset_and_tracking_combinations_git_decides_pass_through() {
        for args in [
            // `-b` with `-B`, either order, or `-B` twice: Git refuses.
            &["worktree", "add", "-b", "a", "-B", "b", "/wt", "HEAD"][..],
            &["worktree", "add", "-B", "a", "-b", "b", "/wt", "HEAD"],
            &["worktree", "add", "-B", "a", "-B", "b", "/wt", "HEAD"],
            // `-B` with `--detach`.
            &["worktree", "add", "-d", "-B", "b", "/wt", "HEAD"],
            // `--track` with `--no-track`: last one wins in Git.
            &[
                "worktree",
                "add",
                "--track",
                "--no-track",
                "-b",
                "b",
                "/wt",
                "HEAD",
            ],
            &[
                "worktree",
                "add",
                "--no-track",
                "--track",
                "-B",
                "b",
                "/wt",
                "HEAD",
            ],
            &[
                "worktree",
                "add",
                "--no-track",
                "--no-track",
                "-b",
                "b",
                "/wt",
            ],
            // `--no-track` without a new branch: Git's own error.
            &["worktree", "add", "--no-track", "-d", "/wt", "HEAD"],
            &["worktree", "add", "--no-track", "/wt"],
            // Option-looking or empty `-B` values, a missing one.
            &["worktree", "add", "-B", "-x", "/wt", "HEAD"],
            &["worktree", "add", "-B", "", "/wt", "HEAD"],
            &["worktree", "add", "/wt", "HEAD", "-B"],
            // Glued or abbreviated forms are not exact tokens.
            &["worktree", "add", "-Bb", "/wt", "HEAD"],
            &["worktree", "add", "--no-tr", "-b", "b", "/wt", "HEAD"],
            &[
                "worktree",
                "add",
                "--track=direct",
                "-b",
                "b",
                "/wt",
                "HEAD",
            ],
            &["worktree", "add", "--force", "-B", "b", "/wt", "HEAD"],
        ] {
            assert_eq!(passes_through(args), Reason::UnsupportedAddForm, "{args:?}");
        }
    }

    // --- global options ----------------------------------------------------

    #[test]
    fn bare_git_passes_through() {
        assert_eq!(passes_through(&[]), Reason::NotWorktreeAdd);
    }

    #[test]
    fn other_subcommands_pass_through() {
        assert_eq!(passes_through(&["status"]), Reason::NotWorktreeAdd);
        assert_eq!(
            passes_through(&["-C", "/r", "worktree", "list"]),
            Reason::NotWorktreeAdd
        );
        assert_eq!(passes_through(&["worktree"]), Reason::NotWorktreeAdd);
    }

    #[test]
    fn repeated_dash_c_keeps_order_and_each_value() {
        let Parsed::WorktreeAdd { globals, .. } = supported(&[
            "-C", "/a", "-C", "b", "-C", "../c", "worktree", "add", "-d", "/wt", "abc",
        ]) else {
            unreachable!()
        };
        assert_eq!(globals.dirs, argv(&["/a", "b", "../c"]));
    }

    #[test]
    fn a_missing_value_for_dash_c_or_dash_capital_c_passes_through() {
        assert_eq!(passes_through(&["-C"]), Reason::MalformedGlobal);
        assert_eq!(
            passes_through(&["-c", "k=v", "-C"]),
            Reason::MalformedGlobal
        );
        assert_eq!(passes_through(&["-c"]), Reason::MalformedGlobal);
    }

    #[test]
    fn harmless_global_flags_are_skipped() {
        supported(&[
            "--no-pager",
            "--no-optional-locks",
            "-P",
            "worktree",
            "add",
            "-d",
            "/wt",
            "abc",
        ]);
    }

    #[test]
    fn unknown_or_repo_changing_globals_pass_through() {
        for opt in [
            "--git-dir=/x/.git",
            "--work-tree=/x",
            "--bare",
            "--namespace=n",
            "--exec-path=/e",
            "--config-env=a.b=ENV",
            "--super-prefix=p",
            "--made-up-option",
            "-X",
            "--version",
            "-h",
        ] {
            assert_eq!(
                passes_through(&[opt, "worktree", "add", "-d", "/wt", "abc"]),
                Reason::UnknownGlobal,
                "{opt}"
            );
        }
        // A separated value form must not be mistaken for a subcommand.
        assert_eq!(
            passes_through(&["--git-dir", "/x", "worktree", "add", "-d", "/wt", "abc"]),
            Reason::UnknownGlobal
        );
    }

    // --- worktree add forms ------------------------------------------------

    #[test]
    fn long_and_short_detach_are_both_supported() {
        for flag in ["--detach", "-d"] {
            let Parsed::WorktreeAdd { add, .. } =
                supported(&["worktree", "add", flag, "/wt", "abc"])
            else {
                unreachable!()
            };
            assert_eq!(
                add.target,
                AddTarget::Detached {
                    commit: Some("abc".into())
                }
            );
        }
    }

    #[test]
    fn options_after_the_positionals_are_still_understood() {
        let Parsed::WorktreeAdd { add, .. } =
            supported(&["worktree", "add", "/wt", "abc", "--detach"])
        else {
            unreachable!()
        };
        assert_eq!(add.path, OsString::from("/wt"));
        assert_eq!(
            add.target,
            AddTarget::Detached {
                commit: Some("abc".into())
            }
        );
    }

    #[test]
    fn a_missing_commit_is_the_implicit_head_and_stays_none() {
        for (args, want) in [
            (
                &["worktree", "add", "--detach", "/wt"][..],
                AddTarget::Detached { commit: None },
            ),
            (
                &["worktree", "add", "-b", "b", "/wt"],
                AddTarget::NewBranch {
                    name: "b".into(),
                    commit: None,
                },
            ),
            (
                &["worktree", "add", "/wt", "-b", "b"],
                AddTarget::NewBranch {
                    name: "b".into(),
                    commit: None,
                },
            ),
            (&["worktree", "add", "../wt"], AddTarget::AutoBranch),
        ] {
            let Parsed::WorktreeAdd { add, .. } = supported(args) else {
                unreachable!()
            };
            assert_eq!(add.target, want, "{args:?}");
        }
    }

    #[test]
    fn auto_branch_is_only_the_bare_path() {
        // With a commit it is a checkout of an existing branch or another
        // Git decision; with anything else it is not this form.
        for args in [
            &["worktree", "add", "/wt", "main"][..],
            &["worktree", "add", "--force", "/wt"],
            &["worktree", "add", "--no-checkout", "/wt"],
            &["worktree", "add", "-d", "-b", "b", "/wt"],
            &["worktree", "add"],
            &["worktree", "add", ""],
        ] {
            assert_eq!(passes_through(args), Reason::UnsupportedAddForm, "{args:?}");
        }
    }

    #[test]
    fn no_checkout_orphan_misplaced_and_unknown_options_pass_through() {
        for extra in [
            &["--no-checkout"][..],
            &["--checkout"],
            &["--orphan"],
            &["--track"],       // only with -b
            &["--reason", "x"], // only with --lock
            &["--reason=x", "--lock"],
            &["--lock", "--reason", ""],
            &["--lock", "--lock"],
            &["-q", "--quiet"],
            &["-qq"],
            &["--no-track"],
            &["--guess-remote"],
            &["--force"],
            &["-f"],
            &["-B", "b2"],
            &["--relative-paths"],
            &["--made-up"],
            &["--det"], // abbreviation of --detach: uncertain, not ours
            &["-bfoo"],
        ] {
            let mut args = vec!["worktree", "add", "--detach"];
            args.extend_from_slice(extra);
            args.extend_from_slice(&["/wt", "abc"]);
            assert_eq!(
                passes_through(&args),
                Reason::UnsupportedAddForm,
                "{extra:?}"
            );
        }
    }

    #[test]
    fn quiet_lock_reason_and_track_are_supported_in_any_order() {
        let Parsed::WorktreeAdd { add, .. } = supported(&[
            "worktree",
            "add",
            "--lock",
            "--reason",
            "why",
            "-q",
            "--track",
            "-b",
            "b",
            "/wt",
            "origin/main",
        ]) else {
            unreachable!()
        };
        assert!(add.quiet && add.track);
        assert_eq!(add.lock, Some(Some("why".into())));
        let Parsed::WorktreeAdd { add, .. } = supported(&[
            "worktree", "add", "--quiet", "--lock", "--detach", "/wt", "abc",
        ]) else {
            unreachable!()
        };
        assert!(add.quiet && !add.track);
        assert_eq!(add.lock, Some(None));
        let Parsed::WorktreeAdd { add, .. } = supported(&["worktree", "add", "/wt"]) else {
            unreachable!()
        };
        assert!(!add.quiet && !add.track && add.lock.is_none());
    }

    #[test]
    fn detach_and_branch_together_or_repeated_pass_through() {
        assert_eq!(
            passes_through(&["worktree", "add", "-d", "-b", "b", "/wt", "abc"]),
            Reason::UnsupportedAddForm
        );
        assert_eq!(
            passes_through(&["worktree", "add", "-b", "a", "-b", "b", "/wt", "abc"]),
            Reason::UnsupportedAddForm
        );
    }

    #[test]
    fn extra_positionals_the_double_dash_and_empty_values_pass_through() {
        assert_eq!(
            passes_through(&["worktree", "add", "-d", "/wt", "abc", "extra"]),
            Reason::UnsupportedAddForm
        );
        assert_eq!(
            passes_through(&["worktree", "add", "-d", "--", "/wt", "abc"]),
            Reason::UnsupportedAddForm
        );
        assert_eq!(
            passes_through(&["worktree", "add", "-b", "", "/wt", "abc"]),
            Reason::UnsupportedAddForm
        );
        assert_eq!(
            passes_through(&["worktree", "add", "-d", "", "abc"]),
            Reason::UnsupportedAddForm
        );
        assert_eq!(
            passes_through(&["worktree", "add", "-d", "/wt", ""]),
            Reason::UnsupportedAddForm
        );
        // A branch name or a path that looks like an option is not ours.
        assert_eq!(
            passes_through(&["worktree", "add", "-b", "-x", "/wt", "abc"]),
            Reason::UnsupportedAddForm
        );
        // Missing -b value.
        assert_eq!(
            passes_through(&["worktree", "add", "/wt", "abc", "-b"]),
            Reason::UnsupportedAddForm
        );
    }

    #[test]
    fn non_utf8_arguments_are_kept_byte_exact() {
        use std::os::unix::ffi::OsStringExt;
        let path = OsString::from_vec(b"/wt/caf\xe9".to_vec());
        let args = vec![
            OsString::from("worktree"),
            OsString::from("add"),
            OsString::from("-d"),
            path.clone(),
            OsString::from("abc"),
        ];
        let Parsed::WorktreeAdd { add, .. } = parse(&args) else {
            panic!("non-UTF-8 path must still parse");
        };
        assert_eq!(add.path, path);
    }

    // --- path resolution for a handler -------------------------------------

    #[test]
    fn base_dir_applies_dash_capital_c_in_order() {
        let g = Globals {
            dirs: argv(&["/a", "b", "../c"]),
            config: vec![],
        };
        assert_eq!(
            g.base_dir(std::path::Path::new("/cwd")),
            std::path::PathBuf::from("/a/b/../c")
        );
        let g = Globals {
            dirs: argv(&["rel"]),
            config: vec![],
        };
        assert_eq!(
            g.base_dir(std::path::Path::new("/cwd")),
            std::path::PathBuf::from("/cwd/rel")
        );
        let g = Globals::default();
        assert_eq!(
            g.base_dir(std::path::Path::new("/cwd")),
            std::path::PathBuf::from("/cwd")
        );
    }
}
