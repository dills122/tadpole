# tadpole-git-shim

A binary named `git` (backlog item 1.6). Standard library only.

**Never install it on an owner `PATH`.** Nothing in this crate does. It is for
an opted-in launcher, or a test, to place first on `PATH` deliberately.

## What it does

1. Parses repeated `-C <dir>`, repeated `-c <name=value>`, and the global flags
   `--no-pager`, `-P`, `--no-optional-locks`, `--no-lazy-fetch`, `--no-advice`.
2. Recognizes exactly these `worktree add` forms (a missing commit is Git's
   implicit `HEAD`):
   - `worktree add --detach|-d <path> [<commit>]`
   - `worktree add -b <branch> <path> [<commit>]`
   - `worktree add <path>` (a new branch named after the path's last
     component; an existing branch, an invalid name or a remote-tracking branch
     of that name is Git's to handle)
3. Hands a supported form to an `AddHandler` (`dispatch.rs`). The default
   handler, `PassThrough`, declines. There is no clone path here; item 1.5 and
   the daemon supply a handler later.
4. Everything else, and anything uncertain, `exec`s the pinned real Git with the
   original arguments, working directory, stdio and environment (plus the
   marker below). Exit status and output are therefore Git's own.

Passes through, by design: any other global option (`--git-dir`, `--work-tree`,
`--bare`, `--namespace`, `--config-env`, unknown ones), other subcommands,
`--force`, `-B`, `--no-checkout` (the Codex restore path), `--no-track`, `-q`,
`--lock`, `--orphan`, abbreviated long options, `--`, empty or option-looking
values, and checkout of an existing branch (`add <path> <branch>`,
Orchestrator's second shape). Also any invocation
with a repository-redirecting variable set (`GIT_DIR`, `GIT_WORK_TREE`,
`GIT_COMMON_DIR`, `GIT_INDEX_FILE`, object-store variables, `GIT_NAMESPACE`,
`GIT_CONFIG_PARAMETERS`, `GIT_CONFIG`). Indexed config must pass the
[URL-scoped allowlist](../../docs/architecture/02-shim.md#indexed-settings-and-codex-desktop).
An enabled repository can record an early handoff reason in its spool.

A handler may also decline (`Dispatch::Passthrough`). It must do so before it
mutates anything.

## Configuration

`real_git = /absolute/path/to/git` in `git-shim.conf` next to the binary, or in
the file named by `TADPOLE_GIT_SHIM_CONFIG`.

The shim fails open. If the config is missing, unreadable or invalid, or the pin
is missing, not runnable, or the shim itself, it runs the next `git` on `PATH`
that is not the shim (an entry is skipped when its `git` has the shim's device and
inode, or when it is the shim's own directory), then `/usr/bin/git` if that is
not the shim, with argv, environment and stdio unchanged and nothing printed.
A candidate that exists but cannot start (for example a script whose interpreter is
gone) is skipped for the next one, as is a pin that already failed to start. Only
when no such Git exists or none can run does it print
`git: tadpole git shim is not configured ... and no other git was found on PATH`
(or `... could be run (<each failure>)`) and exit 127. The recursion guard
below handles copies of the shim with their own inodes.

## Recursion guard

The shim sets `TADPOLE_GIT_SHIM_ACTIVE=<depth>` for the Git it executes. A
shim that finds the marker (a hook or alias calling `git` through `PATH`) does
not parse or dispatch. It executes the pinned Git. A pin that resolves to the
shim itself counts as no pin (fail open, above).

From depth 16, the shim skips known shims, including byte copies, when trying
the pin, `PATH` and then `/usr/bin/git`. From depth 32, it tries only
`/usr/bin/git` so a wrapper cannot send it back around the same loop.
At either limit it exits 126 only if no eligible Git can start.

## Signals and child processes (E22)

A passthrough is an `exec`: the shim is gone and signals reach real Git as they
would without it. When a supported `worktree add` goes to a handler, the shim
installs SIGINT and SIGTERM handlers and hands the handler a cancel token
(`Context::cancel`, the clone backend's `CancelToken`). A signal sets the token.
The handler gives the same token to its Git runner (`Git::with_cancel` in
`tadpole-core`), which runs each Git child in its own process group and, on
cancel, sends the group SIGTERM, then SIGKILL after two seconds. The backend
keeps what exists, journaled, so a retry sees Pending and `PathExists`, never a
finished-looking path. When the handler returns, the shim dies by the same
signal (default disposition), so a harness sees an ordinary signal status. A
signal that arrives while a handler declines is honoured before the `exec`.

The creation path is not wired into the shipped binary yet; `tests/signals.rs`
drives `entry::run_args` with a handler that runs the clone backend.

## Tests

`cargo test -p tadpole-git-shim`. Unit tests cover parsing, dispatch, config
and guard. `tests/shim.rs` runs the built binary against real Git on twin
temporary repositories and compares exit status and output on every
passthrough, using the argument shapes in `docs/launcher-check.md`.
`tests/signals.rs` kills a shim running the clone backend at every Git call and at every journal step and checks for leftover children and a recoverable state. `tests/conformance.rs` drives scenarios S1 and S2 through the shim as the
runner's subject-arm Git.

## Explain and the spool

- `TADPOLE_GIT_SHIM_EXPLAIN=1` (exactly `1`) prints one `tadpole-shim: ...`
  line to stderr saying why the shim passed through or that it created the
  worktree. Off by default; the default output is plain Git's byte for byte.
- In an **enabled** repository the shim appends one JSON line per
  `worktree add` event to `<git common dir>/tadpole/spool/events.jsonl`, for
  the daemon to read. Best effort, never blocks or fails Git, size capped, no
  repository contents. Format and reading rules:
  [docs/gates/evidence/shim-spool.md](../../docs/gates/evidence/shim-spool.md).
  `TADPOLE_LAUNCHER=<name>` names the caller in those lines.
