# Usability pass 1: the MVP journey on real binaries

2026-12-07 · owner-ordered test-and-report pass · worker `treepool-118` · built from `origin/main` at `d54d2cb` (WIRE-1, #131) · raw output: [`data/`](data/) · existing path: [alpha guide](../alpha.md), [first release](../first-release.md)

Labels follow the [swarm charter](../swarm-charter.md): **[measured]** I ran it on this host and the output is in `data/`; **[inferred]** reasoned from code or from other evidence, not run. Nothing here is a benchmark. The host load average was about 40 during the run, so every time below is informational only. No code was changed.

## How it was run

- Release binaries built from `origin/main` (`cargo build --release -p treepool-cli -p treepool-daemon -p treepool-git-shim -p treepool-demo`, 39 s) plus the menu-bar app (`swift build -c release --product TreepoolMenuBar`, scratch path outside the repo, 24 s).
- Disposable copies under `/tmp/up1` on the same APFS volume (`/System/Volumes/Data`) as the other temp dirs, each with a plain-Git twin made before enrolling. Isolated service directory and socket (`--dir /tmp/up1/svc`, `TREEPOOL_SOCKET`), shim directory on `PATH` in the test shell only, `GIT_CONFIG_GLOBAL=/dev/null`. No launchd item, no global Git or `PATH` change, no browser, no keychain.
- Repositories: **small** `dills122/forage` (pnpm workspace, 176 tracked files, 1.6 MiB), **medium** `dills122/footy-stats` (pnpm, 177 files, 25 MiB, `packageManager` pnpm 10.13.1), and **Rust** a disposable `git clone --local` of this repository at `d54d2cb` (799 files, 48 MiB). The corpus has no pure Rust repository, so treepool itself stands in. `origin` was removed from every copy.
- Space and removal calls the CLI cannot make (see B1 and M3) were made as the same JSON-RPC calls the app sends, through a 10-line socket helper kept outside the repo (`worktrees.list`, `worktrees.remove`, `worktrees.forceRemove`, `cleanup.candidates`, `settings.get`).
- Cleaned up afterwards: every repository released with `--purge`, service stopped, no `treepoold` or app process left, no launchd item, nothing written under `~/Library/Application Support/Treepool`. `/tmp/up1` is deleted at the end of the run.

## BLOCKER

**B1. No worktree can be removed or cleaned up on this Mac: every attempt is refused as `unavailable` / `activity_unknown`.** [measured]

- A clean, idle, fully merged-equal-to-main worktree (`d`, detached, no changes, 12 minutes old): `worktrees.remove` dry run, then the real call, answers `status: skipped`, `reason: unavailable` ([`data/s6.log`](data/s6.log)). `worktrees.forceRemove` with the correct typed path on a dirty worktree (`c`) answers the same `skipped` / `unavailable`; with a wrong path it correctly answers `confirmation_mismatch`. Nothing was deleted by either.
- `cleanup.candidates` over 21 worktrees in 3 repositories returned 21 candidates, **all** group `needs_review`, **all** `selectable: false`, **all** with `activity_unknown` among the reasons. There is no Ready group to bulk-clean.
- Cause [inferred from the code, `activity_unknown` itself is measured]: the idle detector runs with `IdlePolicy::Strict`, under which any process libproc refuses to describe (about a quarter of processes are root-owned) makes the answer Unknown, and Unknown is never ready ([`crates/daemon/src/remove.rs`](../../crates/daemon/src/remove.rs) header, [`crates/core/src/clone/idle.rs`](../../crates/core/src/clone/idle.rs) lines 17 to 26). Nothing in `settings.get` / `settings.set` can select the relaxed policy.
- User-visible effect: the Remove and Cleanup screens can only ever show "could not tell whether this worktree is in use". Plain `git worktree remove` still works, so no data is at risk. The feature is simply not usable.
- Two lesser gates sit behind it, so fixing the idle policy alone will not make a fresh worktree removable the way a person would try it: a worktree with a change in the last 5 minutes is refused as `changing` ([measured]: `d` was `changing` at 4 minutes, then `unavailable`), and bulk cleanup treats a worktree as Ready only after `inactivity_days` (default 30) [inferred from `settings.get`: 30].
- Repro: `treepool service start --dir D`, enroll a repository, `git worktree add -b x ../x`, wait 6 minutes, then `{"method":"worktrees.remove","params":{"worktree_id":"<id>","dry_run":false}}` on the socket.

## MAJOR

**M1. The worktree form Orchestrator uses is handed to plain Git, so Orchestrator-made worktrees get no sharing.** [measured for the shim; the Orchestrator argv itself is [inferred]]

- See "Owner question (b)" below. A start point that is a remote-tracking ref (`origin/main`, `refs/remotes/origin/main`) is passed through as `tracking_possible`, and `git worktree add <path> <existing-branch>` is `unsupported_form`. Both are what the evidence says Orchestrator runs. The Orchestrator daemon also starts from the desktop app, not from a terminal that has the shim first on `PATH`, so it would not reach the shim at all unless that is arranged. Coverage would show `orchestrator  missed`.
- Repro: `TREEPOOL_GIT_SHIM_EXPLAIN=1 git worktree add -b o2 /tmp/x refs/remotes/origin/main` in an enrolled repository ([`data/s-forms.log`](data/s-forms.log)).

**M2. `treepool service start` with no `--dir` puts the service where neither the CLI nor the app will look.** [measured]

- Default service directory is `$TMPDIR/tadpole` (a per-boot temp path). The CLI and the app default to `~/Library/Application Support/Treepool/treepool.sock`. With `HOME` and `TMPDIR` faked: `treepool service start` prints "Started", the very next `treepool status` and `treepool doctor` say "Tadpole is not running (no service socket)" and "Looked for the service at …/Library/Application Support/Treepool/treepool.sock" ([`data/s1.log`](data/s1.log)). The start output does print an `export TREEPOOL_SOCKET=…` line, which fixes the CLI in that terminal only.
- The menu-bar app launched from Finder or the Dock has no such variable, so it cannot see a CLI-started service. The app's own banner then tells the user to run `treepoold` (m3). The registry also lives in a temp directory.
- Repro: as above, without `--dir` and without exporting `TREEPOOL_SOCKET`.

**M3. There is no CLI command for removal, cleanup, space or settings; the only way is the app.** [measured: `treepool --help`]

- `treepool --help` lists enroll, pause, resume, status, inventory, release, coverage, doctor, shim, service. The [alpha guide](../alpha.md) still says "No cleanup or removal commands", which is true of the CLI, but the daemon now serves them (WIRE-1). Combined with B1, a user has no working remove path except `git worktree remove`, and the guide does not say to use it for the new screens.

**M4. The worktree list says `cleanup: current` for every worktree, including a dirty one and one with an unmerged commit; `changes` is always `unknown`.** [measured]

- `treepool inventory` (every run) and `worktrees.list`: every worktree shows `changes unknown` and `cleanup current`; `local_changes`, `merge` and `activity` are `state: unknown` with null fields. In the same moment `cleanup.candidates` classifies the same worktrees as `needs_review` with real reasons (`local_data`, `integration_unconfirmed`, `commits_at_risk`). Two screens fed by these two calls would disagree: "current" reads as healthy. This is the known "changes is unknown" gap, but the label `current` next to a dirty tree is misleading rather than blank.

## MINOR

| ID | What | Evidence |
|---|---|---|
| m1 | `treepool release` then `treepool release --purge` fails (`Tadpole does not know a repository containing …`, exit 4), though the [alpha guide](../alpha.md) says plain release leaves files and "to remove them too: `--purge`". Works as one step (`release --purge --yes`) or after re-enroll. | [measured] [`data/s7.log`](data/s7.log) |
| m2 | After `release` then `enroll` again, every previously managed worktree is `unknown` (22 unknown, 0 managed) until something re-reads it. | [measured] [`data/s7.log`](data/s7.log) |
| m3 | App text names the wrong command: `app/Sources/App/ConnectionBanner.swift:65` says "run `treepoold` in a terminal". The CLI messages say "Start the Tadpole background service (`treepoold`) with `treepool service start`", which mentions the daemon name first. (`SettingsPresentation.swift` has the right text.) The banner is not seen in the running app, only in source. | [inferred] source read; CLI text [measured] |
| m4 | `treepool doctor` attention line after a restart is one very long line of raw ids ("missed coverage, repository repo_…, worktree wt_…" ×9) with no branch or path, so the user cannot tell which worktrees. | [measured] [`data/s7.log`](data/s7.log) |
| m5 | Unmeasurable text: `5 files could not be measured (up to 0 B)` is contradictory. | [measured] t1 in [`data/s4.log`](data/s4.log) |
| m6 | Right after enroll the main checkout is `unknown`; a few seconds later `unmanaged`. | [measured] [`data/s2.log`](data/s2.log) |
| m7 | Creation through the shim took 0.6 to 1.9 s against 0.07 to 0.7 s for plain Git on the same repositories (176 / 177 / 799 files), at load about 40. Informational. | [measured] [`data/s3.log`](data/s3.log) |
| m8 | pnpm install was **not run**: pnpm 12.26 could not resolve `packageManager` pnpm 10.13.1 offline (`ERR_PNPM_BAD_CONFIG_DEP`) and network installs were out of scope. A 4 MiB ignored `node_modules` stand-in was created in one worktree instead (the space view showed `private 4.1 MB` for it). | [measured] [`data/s5-pnpm.log`](data/s5-pnpm.log) |

## Journey table

| # | Step | Expected | Actual | Severity | Repro |
|---|---|---|---|---|---|
| 1a | `treepool doctor`, `status` with nothing set up | Plain explanation, exit 3 | Clear: "Nothing is wrong with your repositories: plain Git keeps working", names the socket path, says how to install the shim. Mentions `treepoold` before `treepool service start` (m3). | pass | `treepool doctor` |
| 1b | `service start --dir`, `shim install --dir`, `doctor` | All `[ok]`, prints the one `export PATH=` line | As expected; doctor all green. | pass | alpha guide steps 3 and 5 |
| 1c | `service start` with no `--dir` | Service found by the next command | Not found by CLI or app | MAJOR (M2) | see M2 |
| 2a | `treepool enroll <path>` (3 repos) | Enrolled, only `.git/treepool/` written | As expected. No Git config, `info/exclude` or tracked file touched; `git status` clean in all three. | pass | `treepool enroll .` |
| 2b | `status`, `coverage`, `inventory` | Counts match `git worktree list` | Counts equal for tp (7) and footy-stats (4); launcher `plain_terminal` becomes `managed`, others `missed`. | pass | `treepool status` |
| 3a | `git worktree add -b a ../a`, `-b b ../b main`, `../c`, `--detach ../d` through the shim (forage, footy-stats, tp: 3 to 5 each) | Created by clone, output equal to plain Git | `created through the clone backend` for all; output equals plain Git except the opt-in explain line. | pass | `git worktree add -b a ../a` |
| 3b | Parity with a plain-Git twin: status, `diff -r`, commit, new branch, switch, detach, rebase, merge | Identical | Identical on all three repos: same tree hash, same index hash, `status` equal, `diff -r` (excluding `.git`) empty. `cargo check --offline` ran in a shim-made Rust worktree. | pass | [`data/s3-ops-shim.txt`](data/s3-ops-shim.txt), [`data/s3-parity-medium.log`](data/s3-parity-medium.log) |
| 3c | Other forms (`-b x <abs path> <remote ref>`, `<path> <branch>`, `--no-track`, `--lock`, `-q`, `--git-dir=…`) | Plain Git, correctly | Passed through to plain Git, all succeeded as plain Git does. Only the ones in M1 matter. | MAJOR (M1) | [`data/s-forms.log`](data/s-forms.log) |
| 4a | `inventory` space columns | Measured vs not measured stated honestly | Shared / private / unmeasurable shown per worktree; the edited worktree shows `private 8.2 KB`, an untouched one `0 B`; a simulated 4 MiB `node_modules` showed `private 4.1 MB`. `not measured` never appeared (nothing exceeded the limits). | pass | `treepool inventory` |
| 4b | Does the app Space screen match the CLI? | Same numbers | **Not checked.** The menu-bar app built, launched against the isolated socket and held a connection to it, but this session has no way to click or screenshot a menu-bar window (screen capture is denied: "could not create image from rect"). The app and the CLI read the same `worktrees.list`, so equal numbers are [inferred]. | not run | |
| 5a | Edit, commit in one worktree, merge into main, then classify | Ready / Active sensible | `worktrees.list` shows `changes unknown`, `cleanup current` for everything (M4). `cleanup.candidates` does classify, but with `activity_unknown` on every row (B1). | MAJOR (M4), BLOCKER (B1) | `cleanup.candidates` |
| 5b | Merge `a` into local `main`, then classify `a` | Integrated | `a` shows `integration_unconfirmed` after the merge. The repository has an `origin` pointing to the twin that does not have the merge, so integration is probably judged against `origin/main` [inferred]. A local merge is not "done" until pushed; the screen does not say why. | MINOR | `git merge a`, `cleanup.candidates` |
| 6a | Preview and remove one clean worktree | Preview, confirm, removed | Preview shows blocker `unavailable`; real call `skipped`. Directory still present. | BLOCKER (B1) | see B1 |
| 6b | Force remove a dirty worktree with a typed path | Typed confirm, then removed | Wrong path: `confirmation_mismatch`, "Nothing was deleted." Right path: `skipped` / `unavailable`. Directory still present. The safety check works; the removal does not. | BLOCKER (B1) | `worktrees.forceRemove` |
| 6c | Bulk cleanup of Ready groups | A Ready group to select | No candidate selectable. `cleanup.remove` was not run (nothing selectable; the dry-run of an unselectable id was not tried). | BLOCKER (B1) | `cleanup.candidates` |
| 6d | Nothing deleted that Git would have kept | Dirty and unmerged work refused | True, trivially: nothing was deleted by Tadpole in the whole run [measured]. The refusals for dirty (`local_data`), unmerged (`commits_at_risk`, `integration_unconfirmed`) are visible as reasons in `cleanup.candidates`. | pass (by refusal) | |
| 6e | App screens reachable: Worktrees, Space, Cleanup, Remove, Settings | All reachable | **Not checked** (see 4b). | not run | |
| 7a | `kill -9` the daemon during three creates | `git` keeps working | All three creates completed through the clone backend with the service dead; CLI says "the socket is left over from a service that stopped", exit 3. | pass | `kill -9 $(cat svc/treepoold.pid)` |
| 7b | Restart over the stale socket and pid file | Recovers | `service start --dir` started cleanly; the three worktrees made while it was dead appeared as `managed`. | pass | `treepool service start --dir D` |
| 7c | `pause`, `resume`, `release`, `release --purge --yes` | Shim inert after release; Git untouched | `pause`: next create `passed through (paused)`. `resume`: clone again. `release`: pass-through `(paused)`, nothing deleted. `release --purge --yes`: `.git/treepool` removed, then `passed through (not_enrolled)`. `git fsck` clean, 23 worktrees intact, `git status` clean. | pass | |
| 7d | `release` then `release --purge` | Removes the folder | Exit 4 (m1). | MINOR | |
| 8 | Stale text | Right command everywhere | App banner names `treepoold` (m3); alpha guide gaps 6 and 7 (no app flow, no removal commands) predate WIRE-1 and the app screens (M3). Relative links and the source IDs of this document were checked. | MINOR | |

## Owner question (a): can this repository be enrolled, and what would the first worker spawn look like?

[measured on a disposable copy, never on the live repository]

- **Enrolling is safe.** `treepool enroll` on the copy wrote only `.git/treepool/` (`enabled`, `journal.log`, `lock`, `recovery.lock`, `ops/`, `spool/`). No `git config`, no `.git/info/exclude`, no tracked or untracked file; `git status` stayed clean. `release --purge --yes` removed the folder. The shim only acts when it is first on `PATH`, so enrolling alone changes nothing for processes that do not use the shim.
- **What differs on the live repository** [inferred, not tested]: it has about ten linked worktrees (in `.git/worktrees/`, under `~/.ao/data/worktrees/treepool/`, on the same volume) that enrollment would register and measure; it sets `extensions.worktreeConfig = true`, which no test here covered ([unverified] for the shim); the main checkout is `unmanaged`; the other worktrees would read `unknown` or `missed`, because Tadpole did not make them.
- **First worker spawn** [inferred from (b)]: Orchestrator creates `ao/<id>/root` from `refs/remotes/origin/main` into an absolute path. That start point makes Git consider tracking, so the shim says `passed through to git (tracking_possible)`, plain Git creates it, and the worktree shows up as `missed` and uses full disk. The Orchestrator daemon would also have to find the shim first on its own `PATH`. What the owner would see: `treepool status` launcher `orchestrator  missed`, coverage "missed".

## Owner question (b): how does Orchestrator call `git worktree add`?

The exact argument list is **not visible** to me. What I could inspect read-only:

- **The local daemon binary** (`/Applications/Agent Orchestrator.app/Contents/Resources/daemon/ao`, Go, 63 MiB) holds the error strings `gitworktree: worktree add branch %q from %q: %w` and `gitworktree: worktree add existing branch %q: %w`, and a package that also lists, prunes, moves ("moved orphaned worktree folder"), removes and renames worktrees and deletes "unmodified prepared branch(es)". So there are two creation paths: a new branch from a base, and an existing branch. [measured: strings]. The `git` arguments are separate string pieces in the binary and not recoverable by reading it. The daemon log has no git command lines.
- **The shared repository's reflogs** [measured]: of the branch creations visible in `git reflog show --all`, most read `branch: Created from refs/remotes/origin/main`, some `Created from HEAD`, one `Created from origin/main`. The worktree's own HEAD log starts with `reset: moving to HEAD`, which `git worktree add` itself writes. The branch is then renamed (`Branch: renamed refs/heads/ao/treepool-118/root to refs/heads/ao/usability-pass/root`). The new branch tracks `origin/main`, which Git sets up on its own for a remote-tracking start point.
- **Best reading** [inferred, one string, not proven]: `git worktree add -b <ao/…> <absolute path under ~/.ao/data/worktrees/…> refs/remotes/origin/main`, run with the repository as working directory or `-C`, and `git worktree add <path> <existing branch>` for the other path.

Which of those forms the shim handles ([measured], [`data/s-forms.log`](data/s-forms.log), explain lines):

| Form | Shim |
|---|---|
| `git worktree add -b x <abs path> HEAD` or a local branch / commit | clone backend (`explicit_commit`) |
| `git -C <repo> worktree add -b x <abs path> main` | clone backend |
| `git worktree add -b x <abs path> origin/main` and `refs/remotes/origin/main` | **plain Git** (`tracking_possible`) |
| `git worktree add <abs path> <existing branch>` | **plain Git** (`unsupported_form`) |
| `--no-track`, `--lock`, `-q` anywhere | plain Git (`unsupported_form`) |
| `-f` | plain Git (`force_flag`) |
| `git --git-dir=… worktree add …` | plain Git (`unsupported_global`) |
| run from a directory that is not a repository | plain Git, Git's own error (`repo_unreadable`) |

## What worked

- Shim install, service start/stop and `doctor` are clear when something is missing, and say that plain Git keeps working.
- Enrolling writes only inside `.git/treepool/` and leaves `git status` clean.
- Worktrees created through the shim equal plain Git's on three repositories (small, medium, Rust): tree hash, index, `status`, `diff -r`, commit, branch switch, detach, rebase, merge. `cargo check --offline` worked in one.
- Space numbers are honest: `private 0 B` for an untouched clone, `8.2 KB` after an edit, `4.1 MB` for a simulated dependency folder; counts match Git.
- `kill -9` of the daemon costs nothing: Git and the shim keep working, the CLI says the service stopped, restart recovers the worktrees made meanwhile.
- `pause`, `resume`, `release` and `release --purge --yes` leave Git working and the shim inert; `git fsck` clean.
- The removal safety checks refuse: wrong typed path (`confirmation_mismatch`), unmerged and dirty work show as reasons, nothing was deleted by Tadpole at any point.

## Not covered

- The menu-bar app's screens were not seen or clicked (a gap in this pass, not a finding about the app). Only: it builds, starts, and connects to the isolated socket.
- No real `pnpm install` (offline failure, no network installs); no Node build.
- Removal was tested only through the daemon's RPC; the app's Remove and Cleanup screens may handle the refusal differently, but they get the same answer.
- `cleanup.remove` and the "Ready" group were not exercised, because no worktree can reach it (B1).
- A worktree that has sat for 30 days was not simulated.

## Process note

A scripting slip during the run (an unsplit loop argument in zsh made a `cd` fail) ran two commits and a branch in this session's own worktree instead of the copies. Nothing was pushed; I reset my own unpublished session branch to `d54d2cb`, deleted the stray branch and confirmed `git status` clean and `git diff origin/main` empty before creating the PR branch.
