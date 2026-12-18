# 01 · System overview

**In plain words.** Tadpole is four programs and one library that share a few folders on disk. The `git` shim intercepts `git worktree add`; the daemon `tadpoled` keeps the bookkeeping; the `tadpole` command line and the menu-bar app are two front ends for the daemon. All the real logic that touches Git and the filesystem lives in one Rust library, `tadpole-core`, which the shim and the daemon both link. Nothing here replaces Git, and the shim works with no daemon running.

## Purpose

Make additional Git worktrees of one repository cost about only what differs, by building each new worktree from APFS clones (copy-on-write copies made by `clonefile`) of files already checked out in a sibling worktree, then give people a way to see, clean up and safely remove worktrees. Two sentences of contract: **Git stays the source of truth** (branches, index, commits, which worktrees exist), and **plain Git is the test oracle** (every behaviour is compared with what Git alone would do; any doubt hands the whole job to plain Git).

## Where the code lives

| Piece | Path | Package and binary |
|---|---|---|
| Shared library: types, clone engine, Git wrappers, space, classify, deps | `crates/core/` | `tadpole-core` (library) |
| `git` shim | `crates/git-shim/` | `tadpole-git-shim`, binary `git` (`src/main.rs` is five lines: `entry::run(&CloneHandler)`) |
| Daemon | `crates/daemon/` | `tadpole-daemon`, binaries `tadpoled` and `tadpole-stub` (`src/stub.rs`, answers from golden files) |
| Command line | `crates/cli/` | `tadpole-cli`, binary `tadpole` |
| Test harness, oracle, fixtures, benchmarks | `crates/conformance/` | `tadpole-conformance` (library plus integration tests) |
| Savings demo | `crates/demo/` | `tadpole-demo` (library and binary) |
| Menu-bar app | `app/` (SwiftPM package `Tadpole`) | executable `TadpoleMenuBar`; library targets `TadpoleClient`, `TadpoleCore`, `TadpoleUI`, `TadpoleApp` and one per feature screen (`TadpoleRepos`, `TadpoleWorktrees`, `TadpoleEnroll`, `TadpoleSpace`, `TadpoleCleanup`, `TadpoleRemove`, `TadpoleSettings`, `TadpoleSetup`); target table in [piece 10](10-app.md) |
| Wire contract | `api/schema.json`, `api/golden/*.json` | frozen, see [piece 06](06-api-protocol.md) |
| Scripts | `scripts/` (`check.sh`, `heavy.sh`, app bundle and release, census, CI helpers) | shell |
| Parked VFS prototype | `vfs/` | not part of the product path |

The workspace is declared in `Cargo.toml` (six members, `rust-version = 1.97`, toolchain pinned to 1.97.1 in `rust-toolchain.toml`).

## Technology and why

- **Rust, no async runtime.** The product crates (core, git-shim, daemon, cli) depend only on `libc`, `serde_json`, `sha1`/`sha2`, and (daemon only) `rusqlite` with the `bundled` feature. The test harness `tadpole-conformance` also uses `serde` (with `derive`) and `toml` for its trace files, and `tadpole-demo` links the harness. There is no `tokio` anywhere in the workspace. The daemon uses plain threads and blocking Unix sockets. [inferred from `Cargo.toml` files; reason: a small, auditable, dependency-light binary for something that sits in front of every `git` call.]
- **Direct macOS system calls through `libc`**: `clonefile`/`fclonefileat` (APFS clone), `renameatx_np` with `RENAME_EXCL` and `RENAME_SWAP`, `flock`, `F_FULLFSYNC`, libproc (`proc_listpids`, `proc_pidinfo`, `proc_pidfdinfo`) for "is anything using this folder". macOS and APFS only for sharing; on anything else the engine delegates to plain Git.
- **Real Git as a subprocess, never reimplemented.** Every Git operation is the pinned Git binary, started through the typed wrappers in `crates/core/src/git/`. Tadpole never writes the Git index itself.
- **SQLite for the registry only**, and only in the daemon (`crates/daemon/src/registry/`). The crash-safety journal is a plain file, deliberately not SQLite (piece 04).
- **JSON-RPC 2.0 over a Unix socket**, newline-delimited, versioned `tadpole/0`, with a JSON Schema and golden files that both the Rust daemon tests and the Swift app tests decode (piece 06).
- **SwiftUI app** with a plain Swift client for the socket (`app/Sources/Client/`), SwiftPM only (no Xcode project), macOS 14 or later (`app/Package.swift`). Targets are layered `TadpoleClient` → `TadpoleCore` → `TadpoleUI` and the feature screens → `TadpoleApp` → executable `TadpoleMenuBar` ([piece 10](10-app.md)). Its one third-party package is Sparkle 2.10.1, linked only by `TadpoleApp`, which updates `Tadpole.app` when the person opts in ([updates design](../design/updates.md)).
- **launchd user agents** keep the daemon and the app running (labels `io.github.dills122.tadpole.service` and `io.github.dills122.tadpole.app`, `crates/cli/src/launchd.rs`). Both login agents are opt-in: `tadpole setup` or `tadpole service install` / `tadpole app install-login` write them.

## System context

```mermaid
flowchart TB
  dev["Developer or coding agent"]
  op["Owner of the Mac"]
  subgraph tadpole["Tadpole"]
    shim["git shim"]
    daemon["tadpoled"]
    cli["tadpole CLI"]
    app["Menu-bar app"]
  end
  git["Real Git<br/>pinned by git-shim.conf"]
  apfs[("APFS volume<br/>clonefile")]
  launchd["launchd<br/>user agents"]
  dev -- "git worktree add" --> shim
  shim -- "everything else" --> git
  shim -- "clones files" --> apfs
  op --> app
  op --> cli
  app --> daemon
  cli --> daemon
  daemon -- "inspects, removes, recovers" --> git
  daemon --> apfs
  launchd -- "starts and keeps alive" --> daemon
  launchd -- "starts at login" --> app
```

## Components and deployment

```mermaid
flowchart LR
  subgraph user["Per-user processes"]
    shim["git (shim)<br/>short-lived, one per git call"]
    daemon["tadpoled<br/>long-lived, launchd agent"]
    cli["tadpole<br/>short-lived"]
    app["TadpoleMenuBar<br/>long-lived, launchd agent"]
  end
  subgraph appsup["~/Library/Application Support/Tadpole"]
    sock["tadpole.sock<br/>mode 0600"]
    db[("registry.db<br/>SQLite")]
  end
  subgraph repo["Each enrolled repository: common-dir/tadpole/"]
    marker["enabled"]
    journal["journal.log, ops/"]
    spool["spool/events.jsonl"]
    lock["lock"]
  end
  subgraph shimdir["Shim directory, first on PATH"]
    shimbin["git"]
    conf["git-shim.conf<br/>real_git = ..."]
  end
  cli -- "JSON-RPC" --> sock
  app -- "JSON-RPC" --> sock
  sock --- daemon
  daemon --> db
  daemon -- "writes marker" --> marker
  daemon -- "reads and mirrors" --> journal
  daemon -- "reads" --> spool
  shimbin -. "is" .-> shim
  conf -. "read by" .-> shim
  shim -- "reads" --> marker
  shim -- "appends" --> journal
  shim -- "appends" --> spool
  shim -- "flock" --> lock
```

Reading the picture: the **repository folder** is the meeting point of the shim and the daemon. The shim leaves notes there (journal, spool); the daemon leaves the permission slip there (the `enabled` marker). They never talk directly. The **socket** is the meeting point of the daemon and its two front ends. Full on-disk layout, with the old names and the migration, is in [piece 12](12-install-migration-and-state-layout.md).

**Installed layout.** `tadpole setup` copies the three Rust programs into `~/.tadpole/bin` and the shim into `~/.tadpole/shimbin`, writes `~/.tadpole/install.json`, and can add one PATH line and the two login agents; `tadpole uninstall` undoes exactly what that record lists. A release is a signed, notarized `Tadpole.app` (helpers in `Contents/Helpers`) in a DMG on GitHub Releases ([install and setup](../design/install-and-setup.md), [release guide](../release.md)).

## How the pieces connect: who calls what

| Caller | Calls | By | Notes |
|---|---|---|---|
| Agent or person | shim | `PATH` lookup of `git` | The shim is only ahead of real Git in terminals or launchers whose `PATH` has the shim directory first. Coverage of other launchers is "Missed" ([piece 07](07-reconcile-coverage-and-looks.md)). `tadpole launchers list`, `verify`, `setup` and `undo` detect the known launchers and wire one to the shim; shell startup-file handling is still being extended for several shells ([launcher setup](../design/launcher-setup.md), [multi-shell setup](../design/multi-shell-setup.md)). |
| shim | `tadpole-core` clone engine | in-process function calls | `CloneBackend::create`; no daemon involved (decision D2: in-process, daemon-optional). |
| shim | real Git | `exec` (pass-through) or subprocess (inside the engine) | pinned absolute path from `git-shim.conf`; fail-open to the next `git` if the pin is lost. Pass-through replaces the shim process with Git and keeps the caller's environment (including Apple launcher variables); a `post-checkout` the shim runs itself gets Git's `GIT_PREFIX`. |
| daemon | `tadpole-core` | in-process | reconcile, coverage, space, cleanup, removal, recovery all call core. |
| daemon | repository folder | file reads and writes | writes `enabled` or `paused`; reads `spool/`, `journal.log`, `ops/`. |
| CLI and app | daemon | JSON-RPC over `tadpole.sock` | CLI decides nothing about repositories (its own module doc says so, `crates/cli/src/main.rs`); `tadpole remove <path-or-worktree-id>` removes one worktree through the daemon and is never forced ([piece 08](08-space-cleanup-removal.md)). |
| CLI | launchd, local files | `launchctl` (through a seam, `launchd.rs`) and direct writes | `service start`, `stop`, `status`, `install` and `uninstall`, and `app install-login` / `uninstall-login`, manage the login agents; `setup` installs programs, shim, PATH line and optional agents, and `uninstall` reverses its install record; `trust` is a read-only facts report. Command table in [piece 09](09-cli-and-service.md); design: [install and setup](../design/install-and-setup.md), [multi-shell setup](../design/multi-shell-setup.md). |
| launchd | daemon, app | agents | plist files in `~/Library/LaunchAgents/`. |

## Key ideas that shape everything

1. **Fail open.** If the shim has no valid pin, the repository is not enrolled, the form is unusual or anything is uncertain, real Git does the job unchanged (piece 02).
2. **Eligibility before mutation.** Whether a repository can be built from clones is decided before anything is created. A "no" is a typed reason and costs nothing (piece 03).
3. **Journal before act, rename for atomicity, never overwrite.** Every creation step is journaled before it runs; files reach the worktree by exclusive rename; an occupied name is a visible failure, not an overwrite (piece 04).
4. **Single writer for the registry.** Only the daemon writes `registry.db`; the CLI and app are clients.
5. **Frozen contracts.** `api/schema.json`, the golden files, `crates/core/src/types.rs` and `crates/core/src/backend.rs` change only through an owner-approved change request ([charter](../swarm-charter.md) section 4).

([Piece 14](14-safety-invariants-and-failure-modes.md) collects the safety invariants and [piece 15](15-decisions-and-patterns.md) the patterns with their reasons.)

## What is NOT built yet

- **Shared storage beyond clones.** The virtual filesystem route is parked (`vfs/`, [brief](../brief.md)); no mount exists in the product.
- **Dependency sharing (Tier B)** exists behind an opt-in marker and is off by default ([piece 11](11-dependency-sharing.md)).
- **In-app update slice 2.** Sparkle 2 updates `Tadpole.app` only; the helpers still update through `tadpole setup`, which `Finish Updating…` shows as a Terminal step. Having the app run that step itself is designed, not built ([finish updating](../design/finish-updating.md)).
- **Creation-time admission by free space.** The uncalled admission engine (`Policy::admit`: allow, warn or decline) was archived by tag (`archive/low-space-admission-2026-12-17`) and deleted on the owner's 2026-12-14 decision (brief item 13). `crates/daemon/src/space_policy.rs` now only parses the `app.low_space` setting; the daemon reads it to raise the `low_space` attention item (`server/repos.rs`, `attention_inputs`). Creation by the shim never asks the daemon, so a configured "decline" mode does not stop a creation.
