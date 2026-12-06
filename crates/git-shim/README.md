# treepool-git-shim

A binary named `git` (backlog item 1.6). Standard library only.

**Never install it on an owner `PATH`.** Nothing in this crate does. It is for
an opted-in launcher, or a test, to place first on `PATH` deliberately.

## What it does

1. Parses repeated `-C <dir>`, repeated `-c <name=value>`, and the global flags
   `--no-pager`, `-P`, `--no-optional-locks`, `--no-lazy-fetch`, `--no-advice`.
2. Recognizes exactly two `worktree add` forms:
   - `worktree add --detach|-d <path> <commit>`
   - `worktree add -b <branch> <path> <commit>`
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
values, checkout of an existing branch (`add <path> <branch>`, Orchestrator's
second shape), and an implicit `HEAD` (no commit given). Also any invocation
with a repository-redirecting variable set (`GIT_DIR`, `GIT_WORK_TREE`,
`GIT_COMMON_DIR`, `GIT_INDEX_FILE`, object-store variables, `GIT_NAMESPACE`,
`GIT_CONFIG_PARAMETERS`, `GIT_CONFIG_COUNT`).

A handler may also decline (`Dispatch::Passthrough`). It must do so before it
mutates anything.

## Configuration

`real_git = /absolute/path/to/git` in `git-shim.conf` next to the binary, or in
the file named by `TREEPOOL_GIT_SHIM_CONFIG`. There is no fallback to `PATH`
(where the shim would find itself): with no valid pin it prints
`git: treepool git shim is not configured ...` and exits 127.

## Recursion guard

The shim sets `TREEPOOL_GIT_SHIM_ACTIVE=<depth>` for the Git it executes. A
shim that finds the marker (a hook or alias calling `git` through `PATH`) does
not parse or dispatch; it executes the pinned Git. A pin that resolves to the
shim itself is refused (exit 127), and a chain deeper than 16 stops with exit
126.

## Signals and child processes (E22)

A passthrough is an `exec`: the shim is gone and signals reach real Git as they
would without it. When a supported `worktree add` goes to a handler, the shim
installs SIGINT and SIGTERM handlers and hands the handler a cancel token
(`Context::cancel`, the clone backend's `CancelToken`). A signal sets the token.
The handler gives the same token to its Git runner (`Git::with_cancel` in
`treepool-core`), which runs each Git child in its own process group and, on
cancel, sends the group SIGTERM, then SIGKILL after two seconds. The backend
keeps what exists, journaled, so a retry sees Pending and `PathExists`, never a
finished-looking path. When the handler returns, the shim dies by the same
signal (default disposition), so a harness sees an ordinary signal status. A
signal that arrives while a handler declines is honoured before the `exec`.

The creation path is not wired into the shipped binary yet; `tests/signals.rs`
drives `entry::run_args` with a handler that runs the clone backend.

## Tests

`cargo test -p treepool-git-shim`. Unit tests cover parsing, dispatch, config
and guard. `tests/shim.rs` runs the built binary against real Git on twin
temporary repositories and compares exit status and output on every
passthrough, using the argument shapes in `docs/launcher-check.md`.
`tests/signals.rs` kills a shim running the clone backend at every Git call and at every journal step and checks for leftover children and a recoverable state. `tests/conformance.rs` drives scenarios S1 and S2 through the shim as the
runner's subject-arm Git.
