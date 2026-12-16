# Tadpole alpha: tester guide

2026-12-06, updated 2026-12-07 (UX-1, UX-2), 2026-12-08 (known gaps checked against `main` at `607f9db`, [#186](https://github.com/dills122/tadpole/issues/186)) and 2026-12-14 (status lines checked against GitHub and `main` at `e8215cf6`) · for the owner · item ALPHA-E2E of the [alpha lane](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md) · evidence, the gap list and a real run of every command below: [alpha-e2e evidence](gates/evidence/alpha-e2e.md) <!-- legacy-name: the link target is a historical file whose name is kept -->

**Installing Tadpole (setup, update, uninstall, troubleshooting) is in the [install guide](install.md).** This page is the tester's guide to what works and what does not.

Product name is **Tadpole** (adopted 2026-12-06; [availability checked 2026-12-07](naming-availability.md), owner keeps the name and accepts the remaining risk). The programs are `tadpole`, `tadpoled` and `tadpole-demo`; the Git shim is still called `git`. Upgrading from a build made before the rename: see [Upgrading from the old names](#upgrading-from-the-old-names).

Number labels follow the [swarm charter](swarm-charter.md): [measured] a test or run on this host, [modeled] derived from measured data, [inferred] reasoned, [unverified] not checked.

## What this is, in one paragraph

Tadpole makes `git worktree add` cheaper on disk. In a repository you have **enrolled**, a small `git` program (the *shim*) put first on `PATH` creates the worktree by cloning files from an existing checkout on the same APFS volume instead of copying them. The result is the same worktree plain Git would make (same files, bytes, modes, index, `git status`, branch and output), but the data blocks are shared until a file is edited. Anything the shim is unsure about is handed to the real Git unchanged. A background service (`tadpoled`) keeps the list of enrolled repositories and the on/off switch; the `tadpole` command talks to it.

## Try it in 10 minutes

Everything below happens in **one terminal** and in `/tmp/tadpole-try`. Nothing is installed, no login item or launchd job is created, your PATH, shell profile and Git config are not touched (the one `export PATH` line affects only the shell you paste it into), and your original repository is never opened for writing. Needs macOS on APFS. **Paste it into bash or zsh** (zsh is macOS's default). It is not valid fish or other non-POSIX shell syntax: the `tadpole() { ... }` line is a syntax error there, `export PATH="$TRY/shimbin:$PATH"` mangles fish's list-valued `PATH`, and the `${PATH#...}` restore in step 6 fails too. If your shell is something else, type `bash` first and paste there (`exit` leaves it again). Replace the two `/path/to/...` placeholders; paste the block in sections if you like. Every command in it was run, in order, in one bash shell, and the output is in the [evidence file](gates/evidence/alpha-e2e.md#a-real-run-of-the-try-it-block) [measured].

```sh
# 1. Build once, from the root of the tadpole repository (about a minute).
cd /path/to/tadpole
cargo build --release -p tadpole-cli -p tadpole-daemon -p tadpole-git-shim -p tadpole-demo
export TP="$PWD/target/release"
tadpole() { "$TP/tadpole" "$@"; }

# 2. A throwaway COPY of a repository (never the original). Dropping `origin` means nothing can be pushed to the original from the copy.
export TRY=/tmp/tadpole-try
git clone --local /path/to/a/repo "$TRY/repo"
git -C "$TRY/repo" remote remove origin

# 3. Start the service (a plain background process; its files live in $TRY/svc) and install the shim in $TRY/shimbin.
tadpole service start --dir "$TRY/svc"
export TADPOLE_SOCKET="$TRY/svc/tadpole.sock"
tadpole shim install --dir "$TRY/shimbin"
export PATH="$TRY/shimbin:$PATH"
type git

# 4. Enroll the copy, then create worktrees the way you normally type it (no commit given).
tadpole enroll "$TRY/repo"
cd "$TRY/repo"
TADPOLE_GIT_SHIM_EXPLAIN=1 git worktree add -b feat ../wt
git worktree add ../wt2
sleep 2

# 5. Look at the result.
tadpole inventory
tadpole status
tadpole coverage
tadpole doctor
"$TP/tadpole-demo" "$TRY/repo" --worktrees 5

# 6. Switch it off.
tadpole pause
TADPOLE_GIT_SHIM_EXPLAIN=1 git worktree add -b plain ../wt3
tadpole release --purge --yes
tadpole service stop --dir "$TRY/svc"
export PATH="${PATH#"$TRY/shimbin:"}"
unset TADPOLE_SOCKET
type git
cd /tmp
rm -rf /tmp/tadpole-try
```

What you should see:

- **Step 4.** Git prints exactly what plain Git prints. The extra line `tadpole-shim: created through the clone backend (implicit_head)` appears only because of `TADPOLE_GIT_SHIM_EXPLAIN=1`; without it the output is byte-for-byte plain Git's. `git worktree add -b feat ../wt` and `git worktree add ../wt2` are the commit-less forms people type.
- **Step 5, inventory.** `wt` and `wt2` are `managed` (Tadpole made them), the main checkout is `unmanaged` (never Tadpole's to manage). The service learns of shim-made worktrees from a small file the shim leaves; they showed up about a second after the create, so run `tadpole inventory` again if a fresh one is missing [measured once, loaded host]. `shared` is data also held by another worktree, `private` is data only that worktree holds (a fresh clone worktree has none until you edit something, so `private 0 B` there is a measured zero), and `unmeasurable` lists files that could not be measured. A worktree the service could not measure at all says `not measured` in words; that is never `0 B`.
- **Step 5, coverage and launchers.** A launcher reads `not seen in 7 days` (the wire word is `missed`) until Tadpole sees it use the shim. Only the program you ran the commands from shows `managed`.
- **Step 5, demo.** `tadpole-demo` measures the savings on its own disposable copy (isolated disk images) and checks the result equals plain Git. It prints the host load and says when its timings are unreliable.
- **Step 6.** After `pause`, the explain line says `passed through to git (paused)` and plain Git makes the worktree. `release --purge --yes` removes Tadpole's own folder (`.git/tadpole/`) and nothing else; the last `rm -rf` deletes the whole throwaway copy, its worktrees and the service's files.

Safety notes for the copy. `git clone --local` hard-links the object files from the original (they are never modified) and falls back to copying across volumes. The block removes the copy's `origin` remote (it pointed at your original), so a `git push` from the copy has nowhere to go. Never put `target/release` on your PATH: it holds a program named `git` (the shim). If a paste fails half-way, run the Step 6 lines to clean up; `scripts/alpha-up.sh --down <dir>` does the same for a directory that script made.

**Shortcut for steps 1 to 3.** `scripts/alpha-up.sh` builds, makes a throwaway directory under `/tmp`, installs the shim and starts the service there, and prints the exports and the commands to try. Its `--down <dir>` stops the service and deletes the directory.

Check everything in one go, on its own disposable repository (it never touches your PATH, home or Git config):

```sh
scripts/alpha-smoke.sh --bin-dir target/release
```

It prints each step as PASS, FAIL or GAP and exits 0 only if nothing failed. GAP lines are the known gaps below.

## What works today

| Thing | State | Evidence |
|---|---|---|
| Create worktrees through the shim: `git worktree add -b <name> <path> [<commit>]`, `git worktree add --detach <path> [<commit>]` and `git worktree add <path>` (a new branch named after the path), with or without a commit | works; output and exit status equal plain Git's | [measured] `crates/git-shim/tests/clone_create.rs`, `crates/conformance/tests/alpha_e2e.rs`, `scripts/alpha-smoke.sh` (steps 5 and 6b) |
| The worktree equals plain Git's | files, bytes, modes, symlinks, index, status, branch, HEAD all equal (the conformance oracle), at every step of scenarios S1 and S2 | [measured] same tests |
| `TADPOLE_GIT_SHIM_EXPLAIN=1` makes the shim print one extra stderr line saying what it did (created, passed through and why, delegated) | works; off by default, and then the output is plain Git's byte for byte | [measured] `clone_create.rs`, smoke step 7 |
| `inventory` and `status` list shim-made worktrees as `managed` without a pause and resume | works; about a second after the create | [measured] smoke step 7 |
| `inventory` shows `shared`, `private` and `unmeasurable` space per worktree: measured values on APFS, and `not measured` in words for a worktree the service could not measure; never `0 B` for an unmeasured one | works | [measured] smoke step 7, the evidence transcript, `crates/cli/tests/ux1.rs` |
| `tadpole enroll`, `pause`, `resume`, `release`, `status`, `inventory`, `cleanup` (2026-12-08, [#162](https://github.com/dills122/tadpole/issues/162): lists candidates and shows a dry run by default; `--apply` removes exactly what the dry run said it would, after you type `remove <n>` or add `--yes`; branches stay), `settings` (2026-12-08, [#162](https://github.com/dills122/tadpole/issues/162): `settings`, `settings get [<repo>]`, `settings set inactivity_days <days|default> [--repo <repo>]`; the one setting you can change here is the inactivity period, default 14 days), `remove <path\|id>` (2026-12-08, [#162](https://github.com/dills122/tadpole/issues/162): one worktree, dry run first, then you type its folder name or add `--yes`; never forced; refused with changes, a commit at risk, a nested repository or a blocker; the branch stays), `space` (2026-12-08, [#162](https://github.com/dills122/tadpole/issues/162): per-worktree private and shared bytes and an estimate of what removing the linked ones could free; reads only), `coverage`, `doctor` | work against the real service | [measured] `alpha_e2e.rs`, `scripts/alpha-smoke.sh` |
| Pause sends the next create to plain Git; resume turns Tadpole back on; release deregisters and deletes nothing | works | [measured] same |
| With the service not running, `git` keeps working and the CLI says so (exit code 3) | works | [measured] same |
| Savings demo on a disposable copy: `tadpole-demo` | works | [measured] [demo](demo.md) |
| `tadpole shim install --dir <dir>` copies the shim into a directory you choose, pins the real Git (found on PATH without that directory; refuses if it would be the shim) and prints the one `export PATH=...` line | works; never changes PATH, a profile or Git config | [measured] `crates/cli/tests/ux1.rs`, `scripts/alpha-smoke.sh` |
| `tadpole service start` / `stop` run `tadpoled` as a background child process in one directory you can see (socket, registry, log, pid file; by default `~/Library/Application Support/Tadpole/`, where `status` and the app look) | works; no launchd, no login item | [measured] same |
| `tadpole doctor` checks the shim (installed, first on PATH, real Git valid and not the shim), the repository markers against the registry, and the service, with a plain-language fix for each | works | [measured] same |
| `tadpole coverage` shows coverage counts, which launchers used the shim and what was handed to plain Git | works | [measured] same |
| `tadpole release --purge` (asks first; `--yes` skips the question) removes `<git dir>/tadpole/` after releasing | works; never deletes worktrees or the repository | [measured] same |
| `scripts/alpha-up.sh`: build, install the shim in a throwaway directory, start the service, print what to export | works | [measured] one run against debug binaries |

## Which launchers can share files?

**GitHub Desktop is unsupported for creating shared worktrees.** Its [Git runner](https://github.com/desktop/desktop/blob/development/app/src/lib/git/core.ts) normally selects [bundled Git](https://github.com/desktop/dugite/blob/main/lib/git-environment.ts#L35-L110) directly. Changing your shell’s `PATH` cannot intercept that call. To use Tadpole, create the worktree in a terminal with the shim first on `PATH`.

For an enrolled repository, the program creating the worktree must find Tadpole’s `git` first and use a supported command. Check `tadpole coverage` after creation. A launcher can reach the shim and still hand a particular request to plain Git.

| Launcher | What to expect |
|---|---|
| Terminal (zsh, bash, fish) | New branches with `-b` and detached worktrees can share files. Check `command -v git` in the shell you use. |
| Agent Orchestrator | The [workspace adapter](launcher-check.md) can use the shim for a new branch. A shell inside the session can have a different `PATH`. |
| Codex desktop | [Worker probes](launcher-check.md) reached the shim. [Injected settings](https://github.com/dills122/tadpole/issues/890) and [disabled hooks](https://github.com/dills122/tadpole/issues/891) can affect coverage. |
| Codex CLI and OpenCode | [Two-step creation](https://github.com/dills122/tadpole/issues/898) with `--no-checkout` and a later reset stays with plain Git. |
| Claude Code CLI | The [observed `--no-track -B` form](https://github.com/dills122/tadpole/issues/896) can share files when it reaches the shim, as of [#901](https://github.com/dills122/tadpole/pull/901) (command replays, not a live app probe). `-B` of a branch another worktree has checked out, or of a name that is also a tag, stays with plain Git. |
| VS Code and Cursor | VS Code’s [`--no-track` form](https://github.com/dills122/tadpole/issues/892) can share files when it reaches the shim, as of [#901](https://github.com/dills122/tadpole/pull/901) (command replays). Cursor’s [reported detached form](https://forum.cursor.com/t/multi-agent-bug-failed-to-create-git-worktree/140278) can share files if it reaches the shim. |
| Claude Desktop and Xcode | [unverified] We have not confirmed which Git these apps use to create linked worktrees. |

Based on [launcher observations](launcher-check.md) and [command replays](https://github.com/dills122/tadpole/pull/895) against `cc3655ea` on 2026-12-16. The Git executable and options can vary by app version.

## Known gaps: what does not work, or is not in the alpha

Read this before you decide a result is a bug. The [evidence file](gates/evidence/alpha-e2e.md#status-after-the-alpha-round-2-prs) lists every original gap with its status and the file it lived in.

1. **Some forms still go to plain Git.** (2026-12-08, SHIM-2: `git worktree add -b <new> <path> <remote-tracking ref>`, for example `origin/main` or `refs/remotes/origin/main`, is now taken over, with Git's own `branch.<new>.remote`/`merge` and its "set up to track" line [measured: twin tests in `clone_create.rs` on Git 2.50.1; the wording alone was also run by hand on 2.54.0]; it still goes to plain Git with `branch.autoSetupMerge=inherit` or any value other than `true`/`always`/`false`/`simple`, with any `branch.autoSetupRebase`, with tracking settings already present for the new name, and on a Git older than 2.50. `git worktree add <path> <existing-branch>` still goes to plain Git: the owner decided on 2026-12-08 ([#163](https://github.com/dills122/tadpole/issues/163), closed) that this form stays with plain Git for now, because it needs a change to a frozen contract. Worktrees the shim creates now match plain Git's `ORIG_HEAD`, HEAD reflog (including the `reset: moving to HEAD` line) and branch reflog (2026-12-08, [#164](https://github.com/dills122/tadpole/issues/164), PR [#221](https://github.com/dills122/tadpole/pull/221): [measured] the parity harness compares them with plain Git at every step; the Tadpole marker in the worktree's admin folder is the one entry plain Git has no counterpart for).) The shim takes over the three forms above. The shim also takes over `-q`/`--quiet`, `--lock [--reason <text>]` and `--track` (with `-b`, only where Git already tracks a remote-tracking start point; any other `--track` goes to plain Git) (2026-12-08, [#199](https://github.com/dills122/tadpole/issues/199), twin tests in `clone_create.rs`). It hands everything else to real Git unchanged: `--no-track`, `--guess-remote`, `--checkout`, `--relative-paths`, `-f`/`--force`, `-B`, `--orphan`, `--no-checkout`, a start point that could set up tracking, and a few more (see [shim-spool](gates/evidence/shim-spool.md)). Git still makes the worktree correctly, but there is no sharing, and `tadpole coverage` lists it as `missed`. `TADPOLE_GIT_SHIM_EXPLAIN=1` prints which case it was [measured: `-f` is delegated as `force_flag`; `-q` and `--lock` passed through before #199]. **A user alias for `worktree add` is never taken over** (2026-12-14, [#634](https://github.com/dills122/tadpole/issues/634)): `git -c alias.wa='worktree add' wa -b x ../x`, or the same alias in a Git config file, is plain Git, so the worktree gets no sharing and no explanation, and `tadpole coverage` lists it as `missed` [measured in the issue; read in code: the shim recognizes only a subcommand typed as `worktree add`, `crates/git-shim/src/parse.rs:143-156`]. **Settling runs before the shim decides to take over.** For a supported `git worktree add` in an enabled repository, the shim first settles any earlier unfinished creation in that repository (finishes it or rolls it back) and only then lets the clone backend decide whether to make this worktree [read in code: `crates/git-shim/src/handler.rs:468-475`]. A `git worktree add` that is then handed to plain Git can therefore first complete, or take back, an earlier half-made worktree in the same repository. The measured effect was correct: it rolled forward to a complete worktree and kept the user's files [measured in [#634](https://github.com/dills122/tadpole/issues/634)]. The handler's module doc still says delegation happens "before any mutation" (`crates/git-shim/src/handler.rs:6-9`); that sentence is stale and is a follow-up.
2. **`changes` and `cleanup` come from the same checks the cleanup screen uses** (updated 2026-12-07: they used to read `unknown` and `current` for every worktree). `changes` is `clean`, `changes` or `unknown`; staged and unstaged are not told apart yet. A worktree whose state could not be read is `unknown`, never `clean`. `tadpole coverage` and `status` show launchers other than the one you ran from as `not seen in 7 days` (wire word `missed`; changed 2026-12-09, owner answer L5): a launcher reads that until Tadpole sees it use the shim.
3. **Space is measured on demand, with limits.** The service measures with a bounded scan and keeps the result about 30 seconds; a repository over 200,000 files shows `not measured`; since 2026-12-08 (issue [#252](https://github.com/dills122/tadpole/issues/252), PR [#253](https://github.com/dills122/tadpole/pull/253)) `worktrees.list` and `repos.list` answer at once with the last known numbers, or `not measured` until the first background scan (one at a time, in the background) finishes [per the PR and its tests; not re-timed on a real Mac], while the removal estimate still waits for a scan; [#203](https://github.com/dills122/tadpole/issues/203): the lock part is done (a scan holds no registry lock, [#253](https://github.com/dills122/tadpole/pull/253)), the 200,000-file cap is unchanged and no run near the cap was timed [unverified], and above it every worktree of that repository shows `not measured` (all zero on the wire, pinned by a test with a stand-in scan, not by a real 200,000-file tree) and is not rescanned for 30 seconds; a truly empty worktree also reads as `not measured`; empty files (a `.gitkeep`, an empty `__init__.py`) are no longer counted under "N files could not be measured" since 2026-12-08, because an empty file holds no bytes, so nothing about it is unknown ([#215](https://github.com/dills122/tadpole/issues/215), [#228](https://github.com/dills122/tadpole/issues/228); [measured] on this repository's own worktree before the change: 510 files reported, all 510 of them empty, none compressed, sparse or unreadable; large worktrees of other projects not re-measured), and compressed, sparse, unreadable and changed-while-scanning files still are ([4.1](gates/evidence/4.1.md) sections 2 and 4, design limits, not timed). `tadpole-demo` is still the way to see disk savings as an exact before/after number.
4. **Small-file creation is slower than plain Git** [measured]. [Gate 1](gates/gate-1.md#line-2-creation-latency-pass-line-2) measured it at five pairs, width 1, small files, at a load under 4: **1,229 ms against 435 ms at 2,000 files (2.85x, +794 ms per added worktree)** and **10,700 ms against 3,610 ms at 20,000 files (3.03x, +7.1 s)**; on 20 large files (8 MiB each) the ratio is about 1.12x [measured; ratios modeled]. Gate 1's line 2 is a miss. The owner decided on 2026-12-07 ([S94](sources.md), answer 2) that this cost is **acceptable for the pilot and is disclosed here**: expect about +0.8 s for each added 2,000-file worktree and about +7 s at 20,000 files. The speed levers (a long-lived Git helper process, a sound form of stat trust) are scoped as E1c and E1d and not started ([#196](https://github.com/dills122/tadpole/issues/196)). These numbers replace the older ones this guide quoted: the loaded-host demo ratio (555 ms against 68 ms on 163 files at load 13, not reliable), the 5x to 6x of [e24](gates/evidence/e24.md) (code from before [E1b](gates/evidence/e1b.md)) and the 0.43x to 0.86x of [e1](gates/evidence/e1.md) (a direct clone without Git's own work). The saving is **disk, not creation time**.
5. **Re-share is off.** A shared file that has been edited and then reverted does not become shared again. Idle disk therefore does not return toward baseline ([s2-idle-disk](gates/evidence/s2-idle-disk.md)).
6. **The menu-bar app is not part of this flow.** (Updated 2026-12-07 for WIRE-1 and the app screens.) The SwiftUI package in `app/` talks to the same service and now has the Worktrees, Space, Cleanup, Remove and Settings screens and a main window with a sidebar (UI-0 [#250](https://github.com/dills122/tadpole/pull/250), UI-1 [#251](https://github.com/dills122/tadpole/pull/251), 2026-12-08), but the steps in this guide do not install, start or register it. When the service is down, its banner offers a **Start service** button if no login agent is registered, and always gives the by-hand command `tadpole service start`; when the agent definition is not in the app bundle it gives only the command ([banner logic](../app/Sources/App/ConnectionBanner.swift)). `tadpole service start` with no `--dir` keeps the service in `~/Library/Application Support/Tadpole/`, the place the app and every `tadpole` command look, so the app finds a service you started from a terminal. This throwaway flow uses no installer, no login item and no launch at startup: you start the service yourself. (For a real install, `tadpole setup` and its opt-in login agents now exist: see the [install guide](install.md).) The screens were built and their tests pass, but nobody has yet clicked through them on a real Mac ([usability pass 1](usability/pass-1.md): not run; the [UI-1 click-check](usability/ui-1-click-check.md) is written and not run; [#175](https://github.com/dills122/tadpole/issues/175)). **If the Tadpole icon is hidden** (2026-12-08, [#263](https://github.com/dills122/tadpole/issues/263): on a Mac with a notch, menu bar icons that do not fit are hidden), run the app a second time, `/Applications/Tadpole.app/Contents/MacOS/TadpoleMenuBar --show-window` (or `~/.tadpole/Tadpole.app/Contents/MacOS/TadpoleMenuBar --show-window` for a source build in the default location): it does not start a second copy, it asks the running one to open its window and exits (`--help` lists the options). [unverified] on a real Mac: [UI-1 click-check](usability/ui-1-click-check.md) step 11. (2026-12-08: the tray can now be built as a `Tadpole.app` with the Tadpole icon, see [The tray app as Tadpole.app](#the-tray-app-as-tadpoleapp). This flow still uses no installer or login item; `tadpole setup` is the installer for a real install.)
7. **Removal and cleanup work in the service, the app and (since 2026-12-08) the command line, and only part of it works on a typical Mac.** (Updated 2026-12-07 for WIRE-1, the app screens and B1 [#144]; title corrected 2026-12-09, [#555](https://github.com/dills122/tadpole/issues/555).) The service answers `worktrees.remove`, `worktrees.forceRemove` and `cleanup.candidates` / `cleanup.remove`, and the app's Remove and Cleanup screens call them; `tadpole` has commands for them since 2026-12-08 ([#162](https://github.com/dills122/tadpole/issues/162)): `tadpole remove`, `cleanup`, `space` and `settings` (see the command table above) [per their tests with a golden-replay service; not run on a real Mac]. Normal removal and cleanup run through Tadpole's safety checks and plain `git worktree remove` without `--force`. Force removal (the app's Remove screen only, one worktree, after you type its full path) runs `git worktree remove --force` and deletes uncommitted and untracked work in that folder; see [what it deletes](trust.md#3-what-does-it-do-on-my-mac). [measured] In [usability pass 1](usability/pass-1.md) every attempt on a real Mac was refused as "could not tell whether this worktree is in use", because the idle check cannot describe every process. Since B1, removing one worktree (`worktrees.remove`, after the preview and your confirmation) works for a worktree that is clean (no staged, unstaged or untracked change, no commit at risk), not main, not locked, and quiet for the 5-minute settle period [per the B1 change and its tests; not re-run here on a real Mac]. Bulk cleanup (2026-12-08, [#271](https://github.com/dills122/tadpole/pull/271), [#269](https://github.com/dills122/tadpole/pull/269)): a worktree that passes every other check is asked again under a relaxed idle check that ignores unreadable system and other-user processes (readable holders and unreadable non-system processes still block), and the candidate list is cached like the worktree list [per the PRs and their tests; not re-run on a real Mac]. The defaults are 14 days of inactivity (changed from 30 on 2026-12-08, owner decision, [#166](https://github.com/dills122/tadpole/issues/166); the setting stays adjustable and the other gates, the dry run and the confirmation are unchanged) and a 5-minute settle period, so a fresh worktree is still not a cleanup candidate until it has been quiet for 14 days [per the change and its unit tests; not re-run on a real Mac]. Force removal is unchanged, and plain `git worktree remove` always works. **Known limitation, parked by the owner on 2026-12-10 ([#621](https://github.com/dills122/tadpole/issues/621)): Force Remove refuses a worktree whose files were edited within the inactivity period.** The app's Force Remove sheet shows "unavailable" and nothing is deleted. The reason: Tadpole keeps no record of when you last worked in a worktree ([#370](https://github.com/dills122/tadpole/issues/370), left as is), so it reads the worktree's own file times; a recent one means it cannot tell "in use" from "left alone", and Force treats that as a hard block. What to do: wait until the files have been quiet for the inactivity period (14 days by default) and Force works [measured: a worktree quiet for 30 days was force-removed on a real Mac, [gate 5, run 7](gates/gate-5.md#update-2026-12-10-run-7-with-the-relaxed-idle-policy-for-force-540)]; or, if the worktree is clean and its commits are safe, use normal Remove, which needs only the 5-minute settle period; or remove it with Git yourself after checking what it holds. No code change is planned for alpha.2. Shared storage comes back as the sharing worktrees go. (`release --purge` removes only Tadpole's own state in a repository.)
8. **The shim fails open** (2026-12-08, SHIM-3; was fail-closed, [passthrough check 1](usability/passthrough-1.md) P4). If `git-shim.conf` is missing, unreadable or invalid, or the pinned Git is missing or is the shim itself, the shim runs the next `git` on `PATH` that is not the shim (then `/usr/bin/git`) with arguments, environment and stdio unchanged and prints nothing; only with no other Git at all does it exit 127 with a message [measured: table tests in `crates/git-shim/tests/shim.rs`, byte-equal output and exit status against plain Git; not run on a real login-shell PATH]. `tadpole doctor` reports a missing or unusable `git-shim.conf` and a missing or invalid pinned Git (the `shim installed` and `real git` checks, `crates/cli/src/shim.rs`), and a launcher that stays `not seen in 7 days` in `tadpole coverage` is a sign [inferred].
9. **Worktrees made before Tadpole was installed, or before their repository was added, are not Tadpole's to manage** (2026-12-08, INSTALL-EPOCH, owner refinement: two dates). The **install date** is recorded once, at the first service start ever on this account, in the registry and in a small file `installed_at` next to `registry.db`; it never changes, and a rebuilt registry takes it back from that file. Each repository also has a **"managed since" date**, set when it is first enrolled and kept per repository in the registry (schema v2, column `enrolled_at`); pause, resume and enrolling an already enrolled repository keep it, while `release` then enrolling the same repository again starts a new one [decision proposed 2026-12-08, owner may overrule]. A repository's cutoff is the later of the two. A linked worktree whose admin directory (`<git dir>/worktrees/<name>`) was created before its repository's cutoff reads `unmanaged`, not `missed`; it does not count in `needs_review`, in the attention list or in the tray, is still listed in `tadpole inventory` as "unmanaged (created before Tadpole was installed)" or "unmanaged (created before this repository was added to Tadpole)", and is removed only by the usual checks. Existing worktrees are therefore all legacy at the first enrollment, and a repository enrolled after a registry upgrade from a build that recorded no dates has an unknown "managed since" and uses the install date. If a date or the creation time is unknown, nothing changes. A worktree the shim made is `managed` whatever its age. `tadpole status` and `tadpole doctor` show the install date once and "managed since" per repository, as text only: the wire has no field for them, so the service writes a read-only copy `epochs.json` beside the socket (the one place the CLI knows; `--socket` and `--db` are independent). [inferred: tests with real Git and the real filesystem, not a long-lived install] A clock set far into the future at the very first start would hide worktrees made just after the real install; nothing detects that. An update path must keep `installed_at` and the registry (see `crates/daemon/src/install_epoch.rs`); deleting the whole service directory counts as a fresh install. A service upgraded from a build that recorded no install date uses the registry file's birth time as the date.

## The tray app as Tadpole.app

2026-12-08 · owner request: the tray showed the generic terminal icon because it was a bare executable, not an app bundle.

```sh
scripts/make-app-bundle.sh        # from the repository root; builds the tray (about a minute) and makes ~/.tadpole/Tadpole.app
open ~/.tadpole/Tadpole.app
```

- Options: `--bin PATH` uses a `TadpoleMenuBar` you already built (its `Tadpole_TadpoleApp.bundle` must sit next to it), `--out DIR` puts `Tadpole.app` in `DIR` instead of `~/.tadpole`. Running it again replaces the bundle it made; it refuses to replace anything else called `Tadpole.app`.
- The bundle holds the tray binary, the brand icon (`docs/brand/macos/Tadpole.icns`), the SwiftPM resource bundle with the in-app images in `Contents/Resources` (the app looks there first, then falls back to SwiftPM's own lookup, so the bundle keeps working after the `.build` folder in `app/` is deleted) and an `Info.plist` named Tadpole, id `io.github.dills122.tadpole`, macOS 14 or later. The script checks the plist, the ad hoc signature and the icon sizes, and prints the open command.
- Because it is a real app now, you can drag it to the Dock, `open -a Tadpole` works [measured: resolved to the running bundle, no second tray], and Spotlight finds it if it sits in a folder Spotlight indexes (`--out ~/Applications`; Spotlight does not index dot-folders, and `mdfind` found nothing under `~/.tadpole` [measured]). The menu bar icon is unchanged; the Dock icon appears only while the Tadpole window is open (the app already switches itself, [app-ui 4.11](design/app-ui.md)).
- **Quit:** menu bar icon, "Quit Tadpole"; or `osascript -e 'quit app "Tadpole"'`. Quit a bare tray you started the old way before opening the bundle, or two trays run.
- **Not a published release.** The bundle this script makes is signed ad hoc (`codesign --sign -`): no Developer ID, no notarization, no DMG, so it is meant for the Mac that built it. Signed, notarized releases with a DMG are published separately since 2026-12-09 (`v0.1.0-alpha.1` through `v0.1.0-alpha.3`, [Releases](https://github.com/dills122/tadpole/releases)); `tadpole setup` installs them ([install guide](install.md)). (Release signing was item 6.1b, done by the owner.) To open the app at login, opt in with `tadpole app install-login` ([After a restart](#after-a-restart-2026-12-08)).
- Test: `scripts/test-make-app-bundle.sh` builds a bundle from a stub executable in a temp directory and checks the plist keys, the icon, the signature and that the executable runs. It never touches `~/.tadpole`.

## Pause, resume, release

```sh
tadpole pause          # next worktree add goes to plain Git; existing worktrees untouched
tadpole resume         # Tadpole creates again (also refreshes inventory)
tadpole release        # Tadpole lets go of the repository; deletes nothing
```

Each takes a repository path, name or id, and defaults to the repository you are standing in. Plain `release` leaves the marker file saying `paused`, and leaves `.git/tadpole/` (journal, lock) in place. They are harmless. To remove them too:

```sh
tadpole release --purge        # asks first; add --yes to skip the question
```

`--purge` releases the repository, then removes `<git dir>/tadpole/`. It never deletes worktrees or the repository, refuses (before releasing anything) a state directory that is a symbolic link, holds an unfinished creation record, or holds kept copies of your files (`conflicts/`, `swap/`: the other version of a file a reshare could not settle, possibly the only copy), and does nothing if the service refuses the release.

## Turn it all off

- **Per repository:** `tadpole pause` (reversible) or `tadpole release`.
- **This terminal:** close the shell, or, in bash or zsh only (not fish), `export PATH="${PATH#"$TRY/shimbin:"}"` (Step 6 of the block does this). In fish, or if unsure, just close the terminal: the shim was only ever on that shell's PATH. Nothing was ever written to a profile, so a new terminal has no shim.
- **One command, without changing PATH:** `command git` does **not** bypass the shim: it finds the same `git` on `PATH`, which is the shim, so the add is still taken over [measured in [#631](https://github.com/dills122/tadpole/issues/631)]. To reach plain Git, run the real Git by its absolute path: the one `tadpole doctor` names as `real git`, for example `/usr/bin/git`. With the service down, `tadpole pause` fails and the marker stays `enabled`, so the next add is still taken over [measured in [#631](https://github.com/dills122/tadpole/issues/631)]; run the real Git by absolute path until the service is back.
- **The service:** `tadpole service stop --dir "$TRY/svc"` (it only stops a `tadpoled` it started, found by its pid file). With the service stopped, the shim still creates through clones in repositories whose marker says `enabled` (it does not need the service). To be certain nothing is active, pause or release first, then stop the service.
- **Everything:** stop the service, then `rm -rf "$TRY"`. This removes the throwaway repository, its worktrees, the socket, the registry and the shim copy. (`scripts/alpha-up.sh --down` does both for a directory it made.)

## Using it on a real repository (after the throwaway run)

Same steps, with the real path in place of `$TRY/repo` (skip the `git clone` and the `rm -rf`), **in one terminal at a time**. Keep the shim on PATH only in the shell where you export it. Start with a repository where `git status` is clean. Do not run it on a repository on a volume that is not APFS: the backend declines there and Git runs as before, but that is not what you want to test.

Never put `$TRY/shimbin` or `target/release` on your permanent PATH, and do not install or register anything for this throwaway alpha flow. To install for real, use `tadpole setup` ([install guide](install.md)), which records what it does so `tadpole uninstall` can take it out.

## What to report

- The exact command you typed, the repository's rough size (files, GiB) and whether it is on APFS.
- Whether `tadpole inventory` showed the worktree as `managed` (Tadpole made it) or `missed`, and the explain line (`TADPOLE_GIT_SHIM_EXPLAIN=1`) if it was passed through.
- Anything where a worktree made through the shim differs from plain Git (a file, a mode, `git status`, an error message). This is the most important report; the whole design depends on it.
- Anything the CLI said that you could not act on.
- `tadpole status`, `tadpole coverage` and `tadpole doctor` output (it contains your repository paths: remove them if the repository is private).
- Timing, with the load average at the time (`uptime`). A number taken while the machine is loaded is noise.

Do not send repository contents, file names or private paths.

2026-12-08 · BO-6: the app's Space screen now warns, after you scan a Cargo worktree, when your Cargo config (read only: `target-dir` and `build-dir` in `.cargo/config.toml` in the worktree, its parent folders and your home folder; the environment is not read) puts the build output outside the worktree, because several worktrees would then share one target directory and a build in one can run another's code ([SPIKE-RUST](gates/evidence/rust-target.md)). Tadpole changes no setting. Advice for Go, C and C++ and Gradle stays off until its measurement passes; Python's line passed the same day and is shown (see the BO-7 follow-up below) ([design](design/build-output-adapters.md)).

2026-12-08 · BO-7 follow-up: the Space screen now shows one line of Python advice when a worktree has a virtual environment (a `pyvenv.cfg` in an ignored `.venv` or `venv` folder): using uv with its cache on the same volume measured about 2 MiB per extra worktree instead of about 115 MiB ([Gate 1e, P-1](gates/gate-1e.md#2-p-1-r14-uv-sync-clone-link-mode-cache-on-the-images-volume), measured, passed its line). Text only; Tadpole changes no setting. Go advice stays off (its line failed), C and C++ advice stays off (ccache was not installed, so there is no result) and Gradle advice stays off (measurement pending).

## After a restart (2026-12-08)

2026-12-08 · owner order for [#214](https://github.com/dills122/tadpole/issues/214), [#231](https://github.com/dills122/tadpole/issues/231) and [#230](https://github.com/dills122/tadpole/issues/230). After the owner restarted the Mac the service was gone while the shim and plain Git kept working; coverage, inventory and the app were blind until `tadpole service start` [measured 2026-12-08]. Everything below is **opt-in**: nothing is installed unless you run the command. **The code is built and tested; it has not been run on the owner's account.** Installing is the owner's decision after this merges [unverified on a real login and a real reboot].

**Make the service start by itself** (a launchd user agent, label `io.github.dills122.tadpole.service`, file `~/Library/LaunchAgents/io.github.dills122.tadpole.service.plist`):

```sh
~/.tadpole/bin/tadpole service install     # writes the file, loads it with launchctl bootstrap gui/<your uid>, starts the service
tadpole service status                     # running or not, how (launchd agent or manual process), since when
```

- The agent runs the same command line `service start` runs today (the `tadpoled` next to the `tadpole` you ran, with the default socket and registry in `~/Library/Application Support/Tadpole/`), starts at login, restarts only if it fails (`KeepAlive` on failure, 10 seconds between tries), logs to `~/Library/Logs/Tadpole/service.log`, and has no secrets and a minimal `PATH` (`/usr/bin:/bin:/usr/sbin:/sbin`). Run `service install` from the pinned copy in `~/.tadpole/bin`, not from `target/`: the file records that path, and it says so when it is inside a `target` folder.
- Running it twice changes nothing and says so. If an ordinary manual service is running it asks you to `tadpole service stop` first (two services cannot share one socket). It refuses as root or with `sudo`, off macOS, and when the `tadpoled` file is missing; it refuses to touch a plist at that path it did not write.
- With the agent installed, `tadpole service start` loads it if needed and kickstarts it, and `tadpole service stop` unloads it; both say they went through launchd. After a `stop` the agent stays installed and loads again at the next login. Without the agent they work as before (a plain background process).
- **Undo:** `tadpole service uninstall` unloads the agent and deletes only the file it wrote. It says what stays: the service's own files in `~/Library/Application Support/Tadpole/` (registry and its log), `~/Library/Logs/Tadpole/service.log`, the shim and your repositories. Uninstalling when nothing is installed is a no-op. `service start` and `stop` keep working afterwards.

**Open the tray app at login** (a second agent, label `io.github.dills122.tadpole.app`, runs `/usr/bin/open -a ~/.tadpole/Tadpole.app`, no `KeepAlive`, so quitting the app keeps it quit until the next login):

```sh
scripts/make-app-bundle.sh                  # once, if ~/.tadpole/Tadpole.app does not exist; the command refuses and says this if it is missing
tadpole app install-login                  # writes the file; it takes effect at your next login, the app is not started now
tadpole app uninstall-login                # undo: deletes the file (unloads it if loaded); the app and the bundle stay
```

**Stale state.** `tadpole service start` (and the agent's start) now removes a socket file nobody listens on and a pid file that names no running `tadpoled`, and says so ("Cleaned up first: ..."). It never removes a live socket or a live daemon's pid file, and it refuses, leaving the file, when the socket path holds something that is not a socket. (The service itself also replaces a dead socket when it binds.)

**`tadpole doctor` has an "After a restart" section.** It lists, in this order and only what is missing: (1) the service is not running, with `tadpole service start` (or `service install` to make it automatic); (2) the shim is not first on this terminal's `PATH`, with the exact line for zsh or bash (`export PATH='<dir>':"$PATH"`, for `~/.zprofile`, or for bash the first of `~/.bash_profile`, `~/.bash_login` and `~/.profile` that exists, the files `tadpole setup` uses, with `tadpole setup --add-path-line` as the way to let setup pick and write it; until 2026-12-10 doctor named `~/.bash_profile` for every bash user, which can hide an existing `~/.profile`, [#610](https://github.com/dills122/tadpole/issues/610); until 2026-12-09 doctor said `~/.zshrc` or `~/.bashrc`, [#555](https://github.com/dills122/tadpole/issues/555)) and for fish (`fish_add_path --global --move --prepend '<dir>'`, for `~/.config/fish/config.fish`); doctor does not edit shell files, and a line you add by hand stays after `tadpole uninstall`; (3) the tray app is not running, with `open ~/.tadpole/Tadpole.app` (or `app install-login`); (4) a worktree creation that did not finish. It ends with one line saying what is already automatic, and with nothing missing it says "After a restart: nothing is missing." A missing step makes doctor exit 5 (exit 3 while the service is down, as before); the JSON has `after_restart`. The tray counts as missing only when `~/.tadpole/Tadpole.app` exists; the shim is looked for in `--shim-dir`, on `PATH`, then in `~/.tadpole/shimbin`.

**Stale agent files (2026-12-08, [#288](https://github.com/dills122/tadpole/issues/288)).** The same section now also reads the launchd agent files `tadpole service install` and `tadpole app install-login` wrote (only files that carry Tadpole's own mark; it still never calls `launchctl`). If the service agent names a program that is not there, a different program than the `tadpoled` next to the `tadpole` you ran, or was written under the old name, doctor says so and gives `tadpole service install` as the fix; if the login item opens a different app than `~/.tadpole/Tadpole.app`, it gives `tadpole app install-login`. [per unit tests with a temporary home and temporary plists; not run against a real login]

How it was checked: unit tests with a temporary home and a fake `launchctl` (plist contents, install, repeat install, uninstall, refusals, start and stop through the agent, status, stale socket and pid file) and binary tests with a temporary `HOME` (the three-step doctor output after a simulated restart, each state alone, the all-fixed line, refusals that write nothing) [measured, `crates/cli/tests/restart.rs`, `crates/cli/src/{launchd,service,app_login,restart}.rs`]. One ignored test bootstraps and boots out a throwaway job (`io.github.dills122.tadpole.test-<pid>-<n>`, `/usr/bin/true`, a plist in a temporary folder, removed by a drop guard) against the real launchd; it was run once and left no job behind [measured]. `service install` and `app install-login` were **not** run on the owner's account, and a real login and reboot with the agents installed has not been seen [unverified].

## Upgrading from the old names

Builds made before the rename (2026-12-08, change request R1) called the programs `treepool` and `treepoold` <!-- legacy-name: this section names the old programs and paths on purpose --> and kept state in `~/Library/Application Support/Treepool/` and `<repository>/.git/treepool/`. <!-- legacy-name: old paths --> The new service moves both by itself, once and atomically, the first time it starts; nothing is rewritten and a move that cannot be done safely is skipped (that repository then uses plain Git and `tadpole doctor` says so). The shim never moves anything.

- Stop the old service with the **old** `treepool service stop` first, and uninstall its launch agents with the old program. <!-- legacy-name: old command --> A new service refuses to start while the old one still answers.
- The old recursion-guard variable is still honoured for one release; no other old environment variable is read. The new names are `TADPOLE_SOCKET`, `TADPOLE_GIT_SHIM_CONFIG`, `TADPOLE_GIT_SHIM_EXPLAIN` and `TADPOLE_GIT_SHIM_ACTIVE`.
- Worktrees already made keep working; their old marker file is still recognised and never rewritten.
- Going back is by hand and only by renaming the two directories back; the exact steps, with checks, are in [section 8 of the change request](change-requests/r1-rename-to-tadpole.md#8-live-migration-and-cut-over-the-owners-running-install).
