# ALPHA-E2E: the alpha flow with the real binaries

2026-12-06 · worker for item ALPHA-E2E of the alpha lane ([backlog v2](../../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md)) · code: `crates/conformance/tests/alpha_e2e.rs`, `scripts/alpha-smoke.sh` · guide for the owner: [alpha.md](../../alpha.md)

Labels follow the [charter](../../swarm-charter.md) section 7. **No timing or disk figure is claimed here.** The host was at load 10 to 25 while this ran and the item is a correctness item. Results are [measured] on this host (macOS, Apple Git 2.50.1, debug build) unless marked otherwise; CI repeats the test.

> **Status note (2026-12-07):** the gap list in this file is the 2026-12-06 record and is kept as written. What each gap became, what is still open and a real run of every command in the owner's try-it block are in [Status after the alpha round 2 PRs](#status-after-the-alpha-round-2-prs) at the end of this file.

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

## Status after the alpha round 2 PRs

2026-12-07 · item UX-2 (owner request: flip the known gaps to passing, give the owner an exact try-it block). Code and docs: `scripts/alpha-smoke.sh`, `docs/alpha.md`; one text fix in `crates/cli/src/render.rs` (the `treepool coverage` hint for `missed`). The sections above are the 2026-12-06 record and are kept unchanged; this section says what each gap became.

Binaries and tree for the numbers below: `origin/main` at `8813a32` (includes #99, #101, #97, #100 and #98), release build, macOS 26.6.2, Apple Git 2.50.1.

### Gap status

| # | Gap (as found 2026-12-06) | Now | Fixed by | Shown by |
|---|---|---|---|---|
| 1 | commit-less `git worktree add` passes through silently | **Fixed** for `-b <name> <path>`, `--detach <path>` and `<path>`; other flag forms still pass through, see "Open" | SHIM-1 [#100](https://github.com/dills122/treepool/pull/100) | smoke step 6b: three forms, journal entry, output, tree, HEAD and index equal plain Git's [measured] |
| 2 | no way to see why the shim passed through | **Fixed**: `TREEPOOL_GIT_SHIM_EXPLAIN=1` prints one stderr line, off by default | #100 | smoke step 7, transcript below (`created through the clone backend (implicit_head)`, `passed through to git (paused)`) [measured] |
| 3 | inventory and status do not learn of shim-made worktrees | **Fixed**: they appear about a second after the create | DAEMON-1 [#101](https://github.com/dills122/treepool/pull/101) and #100 (spool) | smoke step 7 (no pause and resume); one latency probe, run on the build before #98 (`main` at `5d18147`): not listed on an immediate look, listed at the next look about 1 s later (loaded host, one run) [measured] |
| 4 | coverage never `managed` | **Fixed**: shim-made worktrees are `managed`, the main checkout `unmanaged`; the launcher that ran the shim is `managed` | #101 | smoke step 7, transcript [measured] |
| 5 | space shown as `0 B` | **Fixed**: the CLI never prints an unmeasured size as `0 B` and has an unmeasurable column ([#99](https://github.com/dills122/treepool/pull/99)); the service measures ([#98](https://github.com/dills122/treepool/pull/98)): a clone worktree shows `shared 4.3 MB`, `private 0 B`, `unmeasurable none` | #99 (CLI), #98 (service) | transcript below, smoke step 7 (now a hard check: a real measured size), `crates/cli/tests/ux1.rs` [measured] |
| 6 | shim installation manual and unchecked | **Fixed**: `treepool shim install --dir`, doctor checks | #99 | smoke steps 2 and 7, transcript [measured] |
| 7 | service started by hand, state in the owner's home | **Fixed**: `treepool service start|stop --dir`, default under the temp directory; running `treepoold` with no arguments still uses `~/Library/Application Support/Treepool/` | #99 | smoke steps 3 and 12, transcript [measured] |
| 8 | `release` leaves `.git/treepool/` | **Fixed** as an option: `treepool release --purge` (refuses while kept copies or unfinished operations are in it) | #99 | smoke step 11, `ux1.rs` [measured] |
| 9 | tests need the daemon binary, nothing builds it | unchanged | | |
| 10 | 2.5 evidence line stale | unchanged | | |
| 11 | menu-bar app not in the flow | **Partly**: APP-2 ([#97](https://github.com/dills122/treepool/pull/97)) added a harness that runs the app's client against the real daemon; the app is still not part of the try-it flow and nothing starts it | #97 | [alpha-app2](alpha-app2.md) |

### Open (new or still open on 2026-12-07)

1. **Flag forms still go to plain Git.** `-q`, `--lock`, `--track`, `--no-track`, `--guess-remote`, `--checkout`, `--relative-paths`, `-f`/`--force`, `-B`, `--orphan`, `--no-checkout` (the shim's own parse test lists them). Probe on `main` at `5d18147`, explain on [measured]: `git worktree add -q -b q1 ../q1` and `--lock` print `treepool-shim: passed through to git (unsupported_form)`; `-f` prints `passed through to git: the backend delegated (force_flag)` and `treepool coverage` then counts `1  force flag`. Worktrees made by passing through show as `missed` in coverage and `status`; before this item the hint under "Missed worktrees" blamed only PATH, now it names both causes. `scripts/alpha-smoke.sh` keeps this as its one `GAP` line.
2. **`changes` is `unknown`** in `inventory` for every worktree (the service does not compute local changes yet) [measured].
3. **The menu-bar app's "service not running" text** still says to run `treepoold`, not `treepool service start` ([alpha-app2](alpha-app2.md)); not changed here (not this item's files).
4. **Not instant.** A worktree made a moment ago may be missing from the first `inventory` call; it is there within about a second [measured once].

> **Status 2026-12-08 (docs triage, [#186](https://github.com/dills122/tadpole/issues/186); the list above is kept as written 2026-12-07).** Item 1 is still true: the flag forms still go to plain Git ([#199](https://github.com/dills122/tadpole/issues/199)). Item 2 is **closed**: `changes` is computed (`clean`, `changes` or `unknown`) since DAEMON-1 ([#101](https://github.com/dills122/tadpole/pull/101)), as [alpha.md](../../alpha.md) gap 2 says. Item 3 is **closed**: the string `treepoold` is gone from `app/Sources` and the banner says `treepool service start` (FIX-1, [#142](https://github.com/dills122/tadpole/pull/142), UX-1 [#99](https://github.com/dills122/tadpole/pull/99)) [measured: grep of `app/Sources` at `607f9db`]. Item 4 (not instant, about a second) is unchanged and not re-measured.

### Smoke script result

`scripts/alpha-smoke.sh --bin-dir <release dir>` against the binaries above [measured]: step headings, the GAP and FAIL lines and the result:

```
--- 1. Throwaway repository and an identical plain-Git twin
--- 2. Install the Tadpole git shim with 'treepool shim install' (PATH is not changed)
--- 3. Start the Tadpole service with 'treepool service start' (a child process, not launchd)
--- 4. Enroll the repository
--- 5. Create a worktree through the shim (explicit commit)
--- 6. Same request through plain Git on the twin, then compare
--- 6b. The forms people type: no commit given (Git's implicit HEAD), same checks
--- 7. treepool status and inventory
GAP   git worktree add -q (and --lock, --track) is created through Tadpole (today it goes to plain Git, and the worktree shows as 'missed') (known gap)
--- 8. Pause: the next create must pass through to plain Git
--- 9. Resume: the clone path is back
--- 10. Release: Tadpole lets go, nothing is deleted
--- 11. Release with --purge: the state directory goes, nothing else
--- 12. Stop the service with 'treepool service stop'
--- Result
73 passed, 0 failed, 1 known gaps (see docs/alpha.md)
```

### A real run of the try-it block

The block in [alpha.md](../../alpha.md#try-it-in-10-minutes), run line by line in one bash shell (`eval`), each command echoed with `$ ` before its output. Only the two placeholders were substituted (`/path/to/treepool`, `/path/to/a/repo`); the transcript shows them as written. The "repository" is a generated fixture (163 tracked files, 8.4 MB, one commit) standing in for a repo of yours; nothing from the owner's machine is in it. All 31 commands exited 0 [measured]; afterwards no `treepoold` process and no `/tmp/tadpole-try` remained. `cargo build` printed a short `Finished` line because the same command had just built the binaries (a `--release` build of those four packages from a cold release cache took 1 m 00 s with `CARGO_BUILD_JOBS=2` on this host, once, on the earlier build [measured]). Host load was high during the demo and the demo says so; the timing rows in it are not claims.

```
# 1. Build once, from the root of the treepool repository (about a minute).
$ cd /path/to/treepool
$ cargo build --release -p treepool-cli -p treepool-daemon -p treepool-git-shim -p treepool-demo
    Finished `release` profile [optimized] target(s) in 0.04s
$ export TP="$PWD/target/release"
$ treepool() { "$TP/treepool" "$@"; }

# 2. A throwaway COPY of a repository (never the original). Dropping `origin` means nothing can be pushed to the original from the copy.
$ export TRY=/tmp/tadpole-try
$ git clone --local /path/to/a/repo "$TRY/repo"
Cloning into '/tmp/tadpole-try/repo'...
done.
$ git -C "$TRY/repo" remote remove origin

# 3. Start the service (a plain background process; its files live in $TRY/svc) and install the shim in $TRY/shimbin.
$ treepool service start --dir "$TRY/svc"
Started the Tadpole service (process 94521) as a background process.
  directory: /tmp/tadpole-try/svc
  socket:    /tmp/tadpole-try/svc/treepool.sock
  registry:  /tmp/tadpole-try/svc/registry.db
  log:       /tmp/tadpole-try/svc/treepoold.log
  pid file:  /tmp/tadpole-try/svc/treepoold.pid
It is not a login item and not a launchd job: it ends when you stop it or restart the Mac.
In a terminal where you want to use it, run:
  export TREEPOOL_SOCKET='/tmp/tadpole-try/svc/treepool.sock'
(or pass --socket to each command). Stop it with `treepool service stop --dir '/tmp/tadpole-try/svc'`.
$ export TREEPOOL_SOCKET="$TRY/svc/treepool.sock"
$ treepool shim install --dir "$TRY/shimbin"
Installed the Tadpole git shim in /private/tmp/tadpole-try/shimbin.
  shim:      /private/tmp/tadpole-try/shimbin/git
  config:    /private/tmp/tadpole-try/shimbin/git-shim.conf  (real_git = /usr/bin/git)
This directory is not on PATH yet.

To use it in THIS terminal only, run:
  export PATH='/private/tmp/tadpole-try/shimbin':"$PATH"

Tadpole changed nothing else: not your PATH, your shell profile or your Git configuration.
A new terminal has no shim. To remove it: rm -r '/private/tmp/tadpole-try/shimbin'
Check the setup any time with `treepool doctor`.
$ export PATH="$TRY/shimbin:$PATH"
$ type git
git is /tmp/tadpole-try/shimbin/git

# 4. Enroll the copy, then create worktrees the way you normally type it (no commit given).
$ treepool enroll "$TRY/repo"
Enrolled repo. Worktrees created from now on use Tadpole.
repo (repo_cc3c797ce40f16117e8e51322d6680f5): enabled, available, 1 worktrees (0 managed, 0 pending, 0 missed, 0 unmanaged, 1 unknown)
$ cd "$TRY/repo"
$ TREEPOOL_GIT_SHIM_EXPLAIN=1 git worktree add -b feat ../wt
Preparing worktree (new branch 'feat')
HEAD is now at 437cf65 fixture
treepool-shim: created through the clone backend (implicit_head)
$ git worktree add ../wt2
Preparing worktree (new branch 'wt2')
HEAD is now at 437cf65 fixture
$ sleep 2

# 5. Look at the result.
$ treepool inventory
repo (repo_cc3c797ce40f16117e8e51322d6680f5): enabled, available, 3 worktrees (2 managed, 0 pending, 0 missed, 1 unmanaged, 0 unknown)
  /private/tmp/tadpole-try/repo
  branch  id                                   coverage   changes  cleanup  shared  private  unmeasurable  path
  wt2     wt_c124307848c95a8d0ee94e24dd198c9e  managed    unknown  current  4.3 MB  0 B      none          /private/tmp/tadpole-try/wt2
  main    wt_cb9adfd417335817044c2083b418aaad  unmanaged  unknown  current  4.3 MB  0 B      none          /private/tmp/tadpole-try/repo
  feat    wt_ed22419dd4da7140a6a687f7fd73b494  managed    unknown  current  4.3 MB  0 B      none          /private/tmp/tadpole-try/wt
$ treepool status
Tadpole service 0.0.0 (process 94521), running for 3s
Socket: /tmp/tadpole-try/svc/treepool.sock
Registry: ok (schema 1)
Repositories: 1. Worktrees: 3 (managed 2, pending 0, missed 0, unmanaged 1, unknown 0)
Volumes:
  /System/Volumes/Data  online, APFS, 266.0 GB free
Launchers:
  orchestrator  missed
  claude_cli  missed
  codex_desktop  missed
  plain_terminal  managed
Nothing needs attention.
$ treepool coverage
Worktrees by coverage:
  managed 2   pending 0   missed 0   unmanaged 1   unknown 0
  managed: Tadpole made it. missed: made by plain Git in an enrolled repository (the shim was not in the way).
  unmanaged: not Tadpole's to manage (the main checkout, a paused repository). unknown: not checked yet.

Launchers (who ran `git worktree add`):
  orchestrator  missed
  claude_cli  missed
  codex_desktop  missed
  plain_terminal  managed
  A launcher stays `missed` until Tadpole sees it use the shim.

Handed to plain Git: nothing recorded.

No missed worktree needs attention.
$ treepool doctor
[ok  ] service: running, version 0.0.0, process 94521
[ok  ] protocol: treepool/0, same as this command
[ok  ] registry: readable
[ok  ] volumes: 1 online and usable
[ok  ] repositories: 1 enrolled, all available
[ok  ] markers: 1 repository marker(s) match the service
[ok  ] attention: nothing waiting
[ok  ] shim installed: /tmp/tadpole-try/shimbin/git (found on PATH)
[ok  ] shim first on PATH: this terminal runs the shim for `git`
[ok  ] real git: /usr/bin/git, not the shim
Everything checks out.
$ "$TP/treepool-demo" "$TRY/repo" --worktrees 5
Tadpole savings demo
Disposable copy only. Your repository was read, never changed.

Repository   163 tracked files, 4.1 MiB checked out, 4.4 MiB in .git
Worktrees    5 per comparison
Host load    3.7 (1-minute average)

                                         plain Git           Tadpole
                                         ---------           -------
Created by shared storage                      n/a            5 of 5
Creation time, median per worktree           66 ms            529 ms
Creation time, total                        336 ms            2.70 s
Logical size, per worktree                 4.1 MiB           4.1 MiB
What `du` adds up, per worktree            4.1 MiB           4.1 MiB
Disk used by all 5 worktrees              21.2 MiB         600.0 KiB
Disk used, per worktree                    4.2 MiB         120.0 KiB

Savings      97.2%  (20.7 MiB less disk for 5 worktrees)
             Disk figures are the exact free-space change of an isolated APFS disk image, one per arm, after the repository copy and before the worktrees.

Parity       PASS. All 5 worktrees match plain Git: same commit and branch, same index, empty git status, 163 files byte-equal with the same modes.

Read this honestly
  - Every number above was measured on this run, on this machine, once. It is a demonstration, not a benchmark: no repeated pairs, no warm-up, and other work on the machine moves the timings.
  - Creating a worktree with shared storage is currently slower than plain Git for repositories of many small files; it is closer to even for large files. In our own timing runs on an unloaded machine it was 5.1 to 5.7 times plain Git at 2,000 files of 2 KiB and 1.25 times at 20 large files (docs/gates/evidence/e1.md). The saving is disk, not creation time.
  - The saving applies to files that stay identical to the main checkout. Edits, builds and new files in a worktree take their own space, and shared space is returned only when the sharing worktrees are removed.
  - Only the last commit was copied. Ignored and untracked files, hooks and your Git configuration were not, so a real project with build output or dependencies installed will show different numbers.

Cleaned up: everything the demo created is removed.

# 6. Switch it off.
$ treepool pause
Paused repo. New worktrees there use plain Git until you run `treepool resume repo`.
Existing worktrees are untouched.
$ TREEPOOL_GIT_SHIM_EXPLAIN=1 git worktree add -b plain ../wt3
treepool-shim: passed through to git (paused): this repository is paused
Preparing worktree (new branch 'plain')
HEAD is now at 437cf65 fixture
$ treepool release --purge --yes
Released repo: Tadpole no longer manages it (2 worktrees released).
Nothing was deleted. Git works on the repository exactly as before.
Removed /private/tmp/tadpole-try/repo/.git/treepool. A later `treepool enroll` starts from a clean slate.
$ treepool service stop --dir "$TRY/svc"
Stopped the Tadpole service (process 94521).
Its files stay in /tmp/tadpole-try/svc (registry, log); delete the directory to remove them.
Repositories are untouched; plain Git keeps working.
$ export PATH="${PATH#"$TRY/shimbin:"}"
$ unset TREEPOOL_SOCKET
$ type git
git is /usr/bin/git
$ cd /tmp
$ rm -rf /tmp/tadpole-try
```

### Not done

- The `-q`/`--lock`/`--track` family is not taken over; that is shim work.
- No timing claim beyond the two figures above (build time, inventory latency), each one run on a loaded host.
- Not verified on a volume that is not APFS, on a different macOS version or with a repository of the owner's.
