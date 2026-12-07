# ALPHA-E2E: the alpha flow with the real binaries

2026-12-06 · worker for item ALPHA-E2E of the alpha lane ([backlog v2](../../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md)) · code: `crates/conformance/tests/alpha_e2e.rs`, `scripts/alpha-smoke.sh` · guide for the owner: [alpha.md](../../alpha.md)

Labels follow the [charter](../../swarm-charter.md) section 7. **No timing or disk figure is claimed here.** The host was at load 10 to 25 while this ran and the item is a correctness item. Results are [measured] on this host (macOS, Apple Git 2.50.1, debug build) unless marked otherwise; CI repeats the test.

## Result

With the real `treepoold`, `treepool` and `git` shim built from `main` at `b31d39c`, the flow works from enroll to release, with three gaps in section "Gaps" that a person will hit.

| Test (`cargo test -p treepool-conformance --test alpha_e2e`) | What it pins |
|---|---|
| `the_alpha_flow_works_with_the_real_binaries` | Daemon as a child process on a temp socket and database. `treepool enroll` writes the `enabled` marker. `git worktree add -b … HEAD` and `--detach … HEAD` through the shim: the journal gains one `finish done` per creation (the clone path ran), stdout, stderr and exit status equal plain Git's on an identical twin, and the oracle snapshot of the worktree equals the twin's worktree in every field except physical allocation. `status`, `doctor`, `inventory` answer. Pause: marker `paused`, the next create is plain Git (no journal entry, still equal to plain Git). Resume: marker `enabled`, clone path again, and the re-check lists the worktrees made meanwhile. Release: nothing deleted (all worktrees on disk, Git's `worktree list --porcelain` identical before and after, journal kept), clone path off, the next create is plain Git. |
| `without_a_running_service_git_works_and_the_cli_explains` | No service: `treepool status` exits 3 with the plain-Git message; the shim passes through; nothing of ours is written. |
| `the_shim_keeps_creating_through_clones_with_the_service_stopped` | Decision D2 (daemon-optional): after enroll, with the service killed, the shim still creates through clones. |
| `known_gap_the_form_without_a_commit_is_plain_git` | Gap 1, asserted as it is today. |

[measured] 4 passed, `--test-threads=2`, about 5 s.

**Isolation.** Every child runs with `env_clear`, a private `HOME`, `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`. The shim directory is on `PATH` only in the environment of the child that runs `git`; the test process's own `PATH` is never changed. The temp root is `/tmp/tpa-<label>-<pid>-<n>` (short, because Unix socket paths are limited to about 104 bytes) and is removed on drop. The daemon is a `Drop` guard that kills and reaps the child, so a failed assertion cannot leave it running (checked: no `treepoold` left after the runs). Nothing is installed or registered, no launchd, no global Git config.

**Binaries.** `cargo test --workspace` does not build the daemon binary for this test (the daemon crate has no integration tests), so the test runs `cargo build -p treepool-cli -p treepool-daemon -p treepool-git-shim` once, into the same target directory and profile as itself (a no-op when they are built). `TREEPOOL_E2E_BIN_DIR` names a prebuilt directory instead.

**The script.** `scripts/alpha-smoke.sh [--bin-dir DIR] [--keep]` is the same flow for a human, in a `mktemp` directory, printing PASS, FAIL or GAP per step. Without `--bin-dir` it says so and runs `cargo build --release` first. [measured] one run against debug binaries: 30 passed, 0 failed, 2 known gaps. It stops the service and removes its directory on every exit path (EXIT trap; INT and TERM exit through it).

## Gaps

Every place the pieces exist but a person cannot yet use them, with the file to look at. I changed none of these (other owners' code).

1. **The shim takes over only `-b <name> <path> <commit>` and `--detach <path> <commit>`.** The form people type, `git worktree add -b feat ../wt` (and `git worktree add ../wt`, `--detach ../wt`), has no commit-ish, so it is `Reason::UnsupportedAddForm` and goes to real Git with no clone and no message. First found by running the obvious command: it silently did nothing. Docs say to type `HEAD`. Pointers: `crates/git-shim/src/parse.rs:1-16` (the doc comment states "a missing commit (implicit `HEAD`)" passes through) and `:123`, `:242`, `:252`. Fix belongs to the shim owner: treat a missing commit as `HEAD`, resolved by `handler::resolve_commit`; `start_point` stays `None` for that case. Pinned by `known_gap_the_form_without_a_commit_is_plain_git`.
2. **No way to see why the shim passed through.** `dispatch::explain` (`crates/git-shim/src/dispatch.rs:90`) already knows the reason, and the handler knows when the backend delegated (`DelegateCause`, `crates/core/src/clone/backend.rs:191`), but nothing is printed or logged, and `treepool doctor` does not look at the shim. A tester can only count journal lines. Wanted: an opt-in `TREEPOOL_GIT_SHIM_EXPLAIN=1` that prints one line to stderr (not on by default: output must equal plain Git's), or a log line under `.git/treepool/`.
3. **The service does not learn about worktrees the shim creates after enroll.** Enroll reconciles once (`crates/daemon/src/enroll.rs:418`), resume reconciles again (`crates/daemon/src/server/repos.rs`, `repos_resume`), and nothing else does: `mod reconcile` is still `#[allow(dead_code)]` "wired … once the service owns a shared registry" (`crates/daemon/src/main.rs:6-8`), there is no periodic or hinted pass in the running daemon, and the shim does not notify it. So `treepool inventory` and `status` show only the main checkout until `treepool pause` then `treepool resume` (asserted in the test and shown as a GAP line in the script).
4. **Coverage is never `managed`.** Even a worktree the clone backend made and journaled shows `coverage unknown` in `inventory` and counts as `unknown` in `status`. The reconcile pass does not ask the backend (`CloneBackend::inspect`) and the daemon does not read the journal. Pointer: `crates/daemon/src/server/repos.rs:376` (`coverage_value`) and `crates/daemon/src/reconcile.rs`.
5. **Savings are invisible outside the demo.** `inventory` prints `private 0 B` for every worktree because the daemon returns `0` for unmeasured space (`crates/daemon/src/server/repos.rs:389-390`, documented in [2.2b](2.2b.md) section 3), and the CLI cannot tell `0` from "not measured" (`crates/cli/src/render.rs:24`, `:210` prints it as `0 B`, although the module comment at `:3` says unmeasured values print `unknown`). A tester can read "0 B" as "no space used". Waits for D3c's Unmeasurable slot and item 4.1; until then `alpha.md` says `0 B` means not measured and sends the owner to `treepool-demo`.
6. **Shim installation is manual and unchecked.** There is no command that copies the shim, writes `git-shim.conf` (`real_git = <absolute path>`; the shim refuses to run without it, `crates/git-shim/src/config.rs`) or verifies PATH order, and `treepool doctor` (`crates/cli/src/commands.rs:273`) does not report whether a shim is installed, first on PATH, pointing at a real Git that is not itself, or whether the repository's marker matches the registry. Step 1 of `alpha.md` is the manual procedure. The `real_git` value has to be taken from `command -v git` before the shim is on PATH; on macOS that is `/usr/bin/git`, which is Apple's own launcher and works [measured: it is what every shim test uses].
7. **The service has to be started by hand, and its default state directory is in the owner's home.** `treepoold` has no `start`/`stop` and no launchd job (by design for the alpha). Without `--socket` and `--db` it writes under `~/Library/Application Support/Treepool/`. The CLI says "Start the Tadpole background service (`treepoold`)" without saying how or with which flags. The `alpha.md` first try uses temp paths for both. Pointer: `crates/daemon/src/main.rs:20-45`, `crates/cli/src/error.rs` (not-running text).
8. **`treepool release` leaves `.git/treepool/` behind** (marker set to `paused`, journal, lock and `ops/`). By design (2.2b: the daemon never deletes the marker), but there is no `treepool` command to remove it, and a re-enrolled repository picks the journal up again. `alpha.md` says to delete the directory by hand if wanted. Not a bug; listed because "turn it off" reads as "undo everything".
9. **Tests need the daemon binary but nothing builds it** under `cargo test --workspace` (daemon has no integration tests). `alpha_e2e.rs` works around it with a nested `cargo build`; the clean fix is a `[[test]]`-owning crate or an `escargot`-style helper in the conformance crate. Low urgency; CI runs it green if the nested build works there (see PR).
10. **The 2.5 evidence still lists "real-daemon tests are not written" as open** ([2.5](2.5.md) Open 1). This test is that item; the line there is stale and I did not edit another owner's file.
11. **The menu-bar app is not in this flow.** `app/` builds and tests with `swift build` and `swift test` (check.sh) but nothing here runs it against the real service [unverified].

Not a gap: the shim, the CLI and the service all agree on the marker format (`enabled` / `paused`, one trailing newline accepted) — the test reads the marker the daemon wrote and the shim acts on it.

## What I chose not to do

- Fix any of the gaps. They are in files other workers own (`crates/git-shim`, `crates/daemon`, `crates/cli`); each needs its own failing test and review.
- Measure anything. The host was not quiet and the item is not a timing item. The slowdown statement in `alpha.md` repeats existing labelled numbers and links their sources.
- Put the shim on any PATH outside a child process, or add a `treepool install-shim` command (that would be a new, unreviewed installer; gap 6).

## Open questions for the owner

1. Is gap 1 (implicit `HEAD`) to be fixed before the owner tries the alpha? It decides whether anything works the first time a human types the usual command.
2. Should the alpha ship `treepool-demo` as its savings view until 4.1, or fold it into the CLI? (Same question as in [demo](../../demo.md).)
