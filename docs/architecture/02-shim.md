# 02 · The `git` shim

**In plain words.** The shim is a tiny program named `git` that sits in front of the real Git on the `PATH` of a terminal or an agent launcher. Almost everything you type goes straight through to the real Git without Tadpole noticing. Only the plain forms of `git worktree add`, in a repository you enrolled, are taken over and built from file clones. If the shim is unsure about anything, or its own settings are lost, it runs real Git exactly as if it were not there.

## Purpose

Intercept `git worktree add` at the one place every tool shares (the `git` executable on `PATH`), create the worktree through the clone engine in-process when that is safe, and otherwise `exec` the pinned real Git before anything has been changed. It is a **scoped** shim: it recognizes a short list of argument forms and nothing else, so it can never change what other Git commands do.

## Where the code lives

All in `crates/git-shim/src/` (package `tadpole-git-shim`, binary `git`, `src/main.rs` calls `entry::run(&handler::CloneHandler)`):

| File | Role |
|---|---|
| `entry.rs` | `run`, `run_args`: guard, pinned Git, signals, decision, `exec`, fail-open |
| `guard.rs` | recursion guard: env `TADPOLE_GIT_SHIM_ACTIVE` as a depth counter, `MAX_DEPTH = 16` (from there only a Git that is not a shim runs), `HARD_LIMIT = 32` (try only `/usr/bin/git` to break wrapper loops); also honours the pre-rename variable (`LEGACY_MARKER_ENV`) for one release |
| `config.rs` | `git-shim.conf` beside the binary (or `TADPOLE_GIT_SHIM_CONFIG`): `real_git = <absolute path>` |
| `fallback.rs` | fail-open search for "the next `git`" when there is no usable pin |
| `parse.rs` | argument parser: `Parsed::{WorktreeAdd, Passthrough(Reason)}` |
| `dispatch.rs` | `decide`, trait `AddHandler`, `Context`, `Pinned` |
| `injected.rs` | Validate indexed settings and pass approved pairs to core |
| `handler.rs` | `CloneHandler`: the entry to the modules under `handler/`, with a map of them in its documentation |
| `handler/attempt.rs` | one request from the first gate to the exit status: the gates, settling, the creation, what follows it |
| `handler/marker.rs` | read the enabled marker |
| `handler/record.rs` | the outcome, to the report and the spool |
| `handler/branch.rs`, `handler/tracking.rs` | whether the shim can word what Git will say about the branch name and its upstream |
| `handler/words.rs` | Git's own lines, and whether Git would print them in English |
| `handler/engine.rs` | `create`: the answer of `CloneBackend` in the shim's terms |
| `handler/post_checkout.rs` | run the `post-checkout` hook |
| `handler/git_calls.rs` | the handler's calls to the pinned Git |
| `signals.rs` | SIGINT and SIGTERM to a cancel flag, only when a handler may run |
| `report.rs` | `Outcome`, `Report`: one value saying what happened; feeds the explain line and the spool |
| `spool.rs` | append one JSON line per event for the daemon |
| `deps_hook.rs` | Tier B hook, runs after a successful creation, opt-in ([piece 11](11-dependency-sharing.md)) |

Tests: `crates/git-shim/tests/` (`shim.rs`, `clone_create.rs`, `signals.rs`, `deps_hook.rs`, `conformance.rs`, `legacy_names.rs`).

## Technology and patterns

- **`exec`, not spawn, for pass-through.** `std::os::unix::process::CommandExt::exec` replaces the shim process with the pin as configured: same argv, cwd, stdio and environment, so output, exit status and signals are Git's own. The only addition is the guard variables (`MARKER_ENV` and its one-release pre-rename `LEGACY_MARKER_ENV`).
- **Fail open.** `entry::pinned_git` requires a readable config, an absolute `real_git`, that it is runnable and that it is not the shim itself (`fallback::is_same_file`, device and inode). If any check fails, `fail_open` runs the next `git` on `PATH` that is not the shim (skipping the shim's own directory) and then `/usr/bin/git`. Only if none can start does it print a refusal and exit 127.
- **Decide before mutating.** A handler may return `Dispatch::Passthrough` at any point before it changes anything; the same arguments then go to real Git.
- **Trait seam.** `AddHandler` lets the real handler be swapped without touching the parser.
- **Lazy cost.** The shim runs on every `git` call of a launcher, so before deciding it only checks the guard, reads the config and parses arguments. Signal handlers are installed only when the form is supported (`entry.rs`). An identifiable `worktree add` can also require one read-only repository lookup to record a handoff. Apple's `/usr/bin/git` launcher (xcode-select) costs an extra process per call, so `tadpole_core::git::launcher::resolve_unverified` runs the real Git behind it when every check passes (`crates/core/src/git/launcher.rs`). That skip is used only for the Git calls a handler makes; a pass-through runs the selected Git directly, so the launcher's environment (`SDKROOT`, `CPATH`, `LIBRARY_PATH`, `MANPATH`) reaches everything Git starts, as under plain Git (#630; `entry.rs`, `dispatch.rs::Pinned::spawn_git`).
- **Cooperative cancel.** `signals::install` returns an `Arc<AtomicBool>`, the same type as the clone engine's `CancelToken`. The handler only stores to atomics. After the handler returns, `die_if_signalled` re-raises the signal with the default action so the caller sees a signal exit.

### Environment for internal Git commands

The handler's [core Git runner](../../crates/core/src/git/command.rs) selects the repository by working directory. In both inherited and scrubbed environments it drops the caller's `GIT_CONFIG`, `GIT_CONFIG_PARAMETERS`, `GIT_CONFIG_COUNT` and all `GIT_CONFIG_KEY_*` and `GIT_CONFIG_VALUE_*` entries, regardless of the count. Even with `honor_repo_env(true)`, only repository selectors such as `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE` and the object directories are restored from Git's repository-local list.

Scrubbed commands also use a fixed search path, a supplied home directory and no global or system Git config. Explicit `Git::env` settings apply after filtering, so the [clone engine](../../crates/core/src/clone/backend.rs) can forward parsed `-c` options. The shim's direct pass-through to real Git bypasses this runner.

### Indexed settings and Codex Desktop

[Reported in #874](https://github.com/dills122/tadpole/issues/874), a Codex Desktop shell snapshot resolved the shim first and carried ten indexed Git settings. The old shim handed every add with a count to Git, even a count of zero, before it knew where to record the decision. This could explain three missed worktrees. The original commands and their exact environments are unknown.

The [shim policy](../../crates/git-shim/src/injected.rs) accepts an absent count or a canonical decimal `GIT_CONFIG_COUNT` from 0 through 64. Every index from zero up to the count must have both a key and a value. Git ignores indices outside that range. The only accepted keys, ignoring ASCII case in the section and setting name, are:

- `credential.<url>.helper`, `credential.<url>.username` and `credential.<url>.useHttpPath`
- `http.<url>.extraHeader`
- `http.<url>.proactiveAuth` and `http.<url>.followRedirects` only for the two exact HTTPS scopes in the [Codex Desktop replay](../../crates/git-shim/tests/clone_create.rs) ([#890](https://github.com/dills122/tadpole/issues/890)). Both include the fixed path and trailing slash. These options affect when Git authenticates and whether it follows redirects. The shim preserves the caller's policy without enabling either setting itself. A different host, port or path gets no exception.

The URL must have an HTTP or HTTPS scheme, an ASCII DNS-style host, optionally a port from 1 through 65535, and optionally a path using ASCII letters, digits or `/-._~`. User information, wildcards, escapes, queries and fragments fall outside this subset. The shim treats values as opaque bytes, including empty values. It restores the approved pairs explicitly on the core Git handle after filtering. With a count present, the backend passes any command-line `-c` overrides separately in Git's quoted `GIT_CONFIG_PARAMETERS` form so they still take precedence. A failed creation omits child error text that could reveal those settings.

One other key sends the whole add to plain Git (`injected_config_not_allowed`). Bad counts and missing pairs give `malformed_injected_config`. Other [repository-local variables](../../crates/core/src/git/command.rs), including `GIT_CONFIG` and `GIT_CONFIG_PARAMETERS`, and `GIT_NAMESPACE` give `redirected_environment`. A read-only lookup for these declines ignores the rejected config so even a bad count can leave a record. The final Git process gets the original environment plus the normal recursion guard.

For a recognized add in an enabled repository, the shim appends a best-effort `declined` event with a fixed `why` code. Early declines omit launcher details, repository overrides and config values. For a rejected indexed key the shim can also record the first rejected name with any subsection replaced by `<scope>`, and the requested absolute worktree path when the parser knows it. Other early declines remain reason-only. Unsupported add forms get `unsupported_form` unless a specific delegation applies. Unrecognized globals, nested calls, unrelated commands and failures to locate an enabled repository leave no such record. For missed coverage, `tadpole doctor` shows the last matching hint from that repository's spool. A path identifies the requested destination. The handoff precedes Git and cannot prove that the add succeeded.

To confirm a handoff, run `command -v git` in the creating shell and prefix **one intended add** with `TADPOLE_GIT_SHIM_EXPLAIN=1`. Look for the `tadpole-shim:` line on stderr. Avoid dumping the environment. If the launcher still supplies unsupported settings, create the next worktree in a terminal that already finds the shim first and naturally lacks those overrides, check `tadpole inventory`, then attach it in Codex. Keep credential settings intact.

## What is taken over, what passes through

`parse.rs` admits exactly:

- `git [-C dir] [-c k=v] worktree add --detach|-d <path> [<commit>]`
- `git ... worktree add -b <branch> <path> [<commit>]`
- `git ... worktree add -B <branch> <path> [<commit>]` (added 2026-12-16 for the Claude Code CLI's `--no-track -B <branch> <path> HEAD^{commit}`: Git creates the branch or resets an existing one. Registration runs `git worktree add -B`, so Git itself writes the branch and its reflog line. The backend refuses, before anything changes, an existing branch a worktree has checked out, and plain Git then says so. The handler passes through (`branch_name_ambiguous`) when Git would read the name as anything but that one branch: a tag or remote-tracking ref of that name, or an ambiguity warning. A take-back after a lost start-point race never deletes a branch that existed before.)
- `git ... worktree add <path>` (Git would name a new branch after the last path component; the handler passes through if that branch exists, is invalid, or a remote branch of that name exists)

In any order, each at most once and as exact tokens, these flags are also accepted: `-q`/`--quiet` (none of Git's progress lines), `--lock` with an optional `--reason <text>` (`--reason` only after `--lock`; the worktree is created locked, with Git's default reason when none is given), `--no-track` (only with `-b` or `-B`; Git is given it at registration and sets up no upstream; added 2026-12-16 for VS Code's `-b <branch> --no-track <path> <ref>`), and `--track` (only with `-b` or `-B`, never with `--no-track`, and taken over only where Git already tracks by default or the remote's fetch refspec maps the start point; otherwise plain Git decides). These were added after this piece's first draft (the parser changes on `main`, `parse.rs` and `handler/attempt.rs`).

Global flags allowed before the subcommand: repeated `-C` and `-c`, `--no-pager`, `-P`, `--no-optional-locks`, `--no-lazy-fetch`, `--no-advice`. Any other leading option (`--git-dir`, `--work-tree`, `--bare`, ...) is `UnknownGlobal` and passes through.

Plain Git handles these cases: other subcommands; `--force`/`-f`, `-b` with `-B`, `--orphan`, `--no-checkout`, `--track` with `--no-track`, either of those without `-b` or `-B`, a `--reason` without `--lock`; `add <path> <existing-branch>`; abbreviated long options; `--`; empty or option-looking values; the environment declines above; a nested call (guard depth above zero). A non-UTF-8 start point, branch name or automatic branch name also passes through in the handler (`not_utf8`); a non-UTF-8 path still parses (`parse.rs` test `non_utf8_arguments_are_kept_byte_exact`).

Inside the handler (`attempt` in `handler/attempt.rs`) the next gates are, in order: repository readable (`repo_unreadable`; one Git call, `repo_facts`); the enabled marker read and a bare repository refused (`bare_repository`); marker `enabled`, else `paused` or `not_enrolled`; UTF-8 start point and branch name (`not_utf8`); a path Git can take (`path_form`: absolute, no trailing or doubled slash, no `.` component, a `..` resolved physically against what exists); Git's messages surely English (`message_locale`, #587); the cancel flag not already set (`cancelled`); for `add <path>` only, the automatic branch name is new (`branch_name_invalid`, `branch_exists`, `remote_branch_guess`); commit-ish resolves (`not_resolvable`); for `-B` only, Git reads the name as that one branch (`branch_name_ambiguous`); tracking setup is one the shim can word exactly like Git (`tracking_unknown` or a `tracking_possible`/`tracking_setting`/`tracking_rebase`/`branch_config_present`/`git_version_unverified` decline); `--track` only where Git already tracks; the repository's `post-checkout` hook and `GIT_PREFIX` can be located (else delegated `hooks_unresolved`); then `settle_unfinished` and the clone engine's own eligibility and volume checks (piece 03). Each decline or delegation has a short code (`not_enrolled`, `paused`, `message_locale`, `bare_repository`, `not_resolvable`, `tracking_unknown`, `hooks_unresolved`, ...) recorded in the report.

### Explicitly disabled file hooks

Codex Desktop disables Git file hooks on normal macOS adds ([#891](https://github.com/dills122/tadpole/issues/891)). The [resolver](../../crates/core/src/clone/post_checkout.rs) requires both the effective `core.hooksPath` and Git's resolved hooks directory to be exactly `/dev/null`. The setting must be a direct command override, with no command-level includes. Other settings can differ between the invoking and backend worktrees. The resolver checks that the path is a character device without following a symlink. No file hook can live beneath that device. The shim retains the override for Git children, including recovery of an unfinished add, and skips its own post-checkout invocation. During that repair the shim also sets `core.fsmonitor=false` because Git can run an FSMonitor script independently of the hooks directory. The new add keeps the caller's options.

With `extensions.worktreeConfig` ([#904](https://github.com/dills122/tadpole/issues/904)), the shim checks the main `config.worktree` and every `worktrees/*/config.worktree` under the common Git directory before recovery. This includes incomplete registrations. Git parses the names from each regular file without following includes. A worktree-specific hook, `core.hooksPath`, `core.fsmonitor` or include delegates the add to plain Git. So do conditional includes at any scope, unreadable or malformed files, symlinks and files over 1 MiB. Missing files are fine. The backend checks eligibility and registers from the caller's listed checkout so Git copies the correct persistent settings. The optional dependency step lists worktrees with the same opt-outs as recovery.

### The enabled marker

`<common>/tadpole/enabled` must be a regular file (not a symlink, in a real directory) of at most 16 bytes whose content, after dropping one trailing newline, is exactly `enabled` (create through the engine) or `paused` (plain Git). Anything else is `Off` (plain Git). The daemon writes it when a repository is enrolled, paused or resumed; the shim only reads it (`read_marker` in `handler/marker.rs`). If an entry with the pre-rename state directory name (`LEGACY_STATE_DIR`) exists in `<common>`, the repository is treated as not migrated and gets plain Git (`LEGACY_STATE_DIR`; R1 rule: the shim never creates against half-moved state and never migrates).

## Inputs, outputs and neighbours

| Direction | What | With whom |
|---|---|---|
| In | argv, cwd, environment | the caller (agent, terminal, tool) |
| In | `git-shim.conf` | written by `tadpole shim install` ([piece 09](09-cli-and-service.md)) |
| In | `<common>/tadpole/enabled` | written by the daemon |
| Calls | `tadpole_core::clone::backend::CloneBackend::create` and `settle_unfinished` | piece 04 |
| Calls | `tadpole_core::clone::post_checkout::{resolve, run}` | piece 04 |
| Calls | real Git (pinned absolute path) | exec or subprocess |
| Out | Git-worded lines on stderr and stdout, and Git's exit status | the caller |
| Out | one JSON line per event in `<common>/tadpole/spool/events.jsonl` | the daemon reads it ([piece 07](07-reconcile-coverage-and-looks.md)) |
| Out | optional `tadpole-shim:` line on stderr when `TADPOLE_GIT_SHIM_EXPLAIN=1` (exactly `1`) | humans debugging |

## Key types

`Config`, `ConfigError`, `Guard`, `Parsed`, `Reason`, `Globals`, `WorktreeAdd`, `AddTarget::{Detached, NewBranch, AutoBranch}`, `Decision`, `Dispatch`, `Context`, `Pinned`, `Marker::{Enabled, Paused, Off}`, `Created::{Yes, Delegate, NothingChanged, Failed, Unknown}` (private adapter in `handler/engine.rs`), `Outcome::{Created, Delegated, Declined, Failed}`, `Form`, `Report`, `Launcher`.

## Main flow

```mermaid
flowchart TD
  start(["git called"]) --> guard{"Guard depth<br/>over 15?"}
  guard -- "yes" --> deep["skip known shims and try the pin, PATH, then /usr/bin/git<br/>at depth 32 or higher try only /usr/bin/git<br/>exit 126 if no candidate runs"]
  guard -- "no" --> pin{"Valid pin in<br/>git-shim.conf?"}
  pin -- "no" --> open["fail open:<br/>exec next git on PATH<br/>then /usr/bin/git"]
  pin -- "yes" --> nested{"Nested call?<br/>marker set"}
  nested -- "yes" --> pass
  nested -- "no" --> form{"Supported<br/>worktree add form,<br/>no redirecting env?"}
  form -- "no" --> pass["exec pinned real git<br/>with marker, unchanged args"]
  form -- "yes" --> marker{"enabled marker<br/>and not bare?"}
  marker -- "no or paused" --> pass
  marker -- "yes" --> engine{"Clone engine:<br/>eligible and volume ok?"}
  engine -- "Delegate or refused<br/>before registering" --> pass
  engine -- "yes" --> make["create worktree<br/>piece 04"]
  make -- "done" --> out["print Git's lines,<br/>run post-checkout,<br/>exit with its status"]
  make -- "failed after work began" --> fatal["fatal line, exit 128,<br/>worktree kept and journaled"]
```

The same flow in time, including the real-Git subprocesses the engine runs and the `post-checkout` hook, is the sequence diagram in [piece 04](04-clone-engine-and-journal.md#creating-a-worktree-through-the-shim).

## Failure and recovery behaviour

| Situation | What happens |
|---|---|
| Config missing, bad or pointing at the shim | fail open to the next real `git`; no Tadpole behaviour at all |
| Pin cannot be started (removed since) | candidate is skipped and the next is tried; exit 127 with a clear message only if none can run |
| Marker missing, odd, oversized, a symlink, or `paused` | plain Git (`not_enrolled` or `paused`) |
| Engine says `Delegate(reason)` or refuses before registering (`PathExists`, `BranchInUse`, `InvalidRequest`, `VolumeOffline`, `Busy`, or another error with nothing left on disk) | plain Git runs with the original arguments and reports the condition itself |
| Failure after the engine registered something | no plain Git is run over it. The shim prints `fatal: Tadpole started creating the worktree ... the unfinished worktree was kept and recorded ...`, exits **128**, and leaves the journal for recovery. The next creation through the shim runs `settle_unfinished` before it starts (after its read-only gates), and the daemon runs recovery at start (`crates/daemon/src/recovery.rs`, `at_startup`) |
| `ENOSPC` | same as above, wording "no space left on the device" |
| SIGINT or SIGTERM during creation | the cancel flag stops the engine's Git children (SIGTERM, then SIGKILL after a grace), and the process then ends by that signal. If the new worktree still holds only Git's `.git` file it is taken back as plain Git does on Ctrl-C (directory, registration, scaffolding and record go; the branch stays, #629); otherwise what exists stays journaled |
| `post-checkout` hook fails | the worktree is kept (as plain Git does); the add exits with the hook's status. A hook that cannot be started is Git's `error:` and 255 |
| Spool write fails | silent; `spool::record` never errors, never waits (cap 256 KiB per file, 2048 bytes per line, rotates to `events.old.jsonl`) |
| Deps hook (opt-in) panics or fails | caught and silenced; it prints nothing and cannot change Git's output |

## Not built yet

- `--force`, `--orphan` and `--no-checkout` forms, and `-B` in a shape the parser does not take, are not reproduced; they pass through and the shim records a `delegated` line with the flag's wire name (`force_flag`, `reset_branch_flag`, `orphan_flag`, `no_checkout_flag`; costs one `git rev-parse`). `--track` outside the cases above also passes through.
- Shell aliases, GUI Git clients and tools that call `git` by absolute path (`/usr/bin/git`) never reach the shim; the daemon later classifies such worktrees as `Missed` ([piece 07](07-reconcile-coverage-and-looks.md)).
- The shim does not consult the daemon for free-space admission (see the note in [01](01-system-overview.md#what-is-not-built-yet)).
- No Windows or Linux build.

## Evidence

[Spool format contract](../gates/evidence/shim-spool.md) (it still shows the pre-rename state directory name; the code writes `<common>/tadpole/spool/`), [1.6b](../gates/evidence/1.6b.md), [E20](../gates/evidence/e20.md), [E26](../gates/evidence/e26.md). [git-hooks design](../design/git-hooks.md) for why `post-checkout` is run by the shim.
