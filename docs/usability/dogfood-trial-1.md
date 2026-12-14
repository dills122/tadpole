# Dogfood trial 1: the first Orchestrator worktree created through the Tadpole shim

2026-12-08, 12:18 to 12:20 EST · worker `treepool-137` · raw data: [`data/dogfood-trial-1/`](data/README.md) · what to expect: [dogfood prep 1](dogfood-prep-1.md) (F3, F4, F5 and D1 accepted by the owner, 2026-12-08) · earlier checks: [passthrough check 1](passthrough-1.md)

Labels follow the [swarm charter](../swarm-charter.md): **[measured]** run on this host in this worktree; **[inferred]** reasoned, not run; **[unverified]** not checked. No product code was changed. Nothing was done to `treepool pause`, `release`, `service stop`, any shell config, any `PATH` or `~/.tadpole`; only read-only Tadpole commands were run.

## Verdict

**PASS: Orchestrator uses the shim and the worktree behaves like plain Git.**

- Orchestrator's `git worktree add` took the clone path: this worktree is `managed` in `treepool coverage` and `treepool inventory` (launcher `orchestrator  managed`), and its admin directory holds the `treepool-managed` file with `backend=clone` [measured].
- Every Git command in the normal worker flow (status, diff, log, branch, config, add, commit, switch -c and back, branch -d, fetch, push -u, fsck) printed what plain Git prints and exited 0. No error and no new difference was found [measured].
- The only differences from a plain-Git worktree are the accepted ones: **F3, F4, F5** (all three seen here). **D1 did not apply** (see below). [measured]

## What the shim did

Orchestrator ran its usual form, `git worktree add -b ao/treepool-137/root <abs path> refs/remotes/origin/main` (the form f1 of [dogfood prep](dogfood-prep-1.md#results)); the shim's `PATH` entry was first for the worker's shell [measured]:

```
$ which git
/Users/dsteele/.tadpole/shimbin/git
PATH starts: /Users/dsteele/.tadpole/shimbin, /Users/dsteele/.ao/data/runtime/ao-path/…
$ pwd
/Users/dsteele/.ao/data/worktrees/treepool/treepool-137
$ git rev-parse --git-dir
/Users/dsteele/repos/treepool/.git/worktrees/treepool-137
$ cat <admin dir>/treepool-managed
backend=clone
op=9b50-18ef56e12b0989e8-0
```

Orchestrator then renamed the branch itself, `ao/treepool-137/root` to `ao/shim-dogfood-trial/root`, 7 seconds after creating it (reflog times 12:18:21 and 12:18:28). Plain-Git worktrees made by Orchestrator get the same rename (`treepool-136`: `ao/treepool-136/root` to `ao/restage-shim/root`), so this is Orchestrator's own behavior and not the shim's [measured].

## Coverage result [measured]

`treepool coverage` at 12:18 EST (step 1) and again after the commit and push ([`coverage.txt`](data/README.md)):

```
managed 1   pending 0   missed 7   unmanaged 1   unknown 0
Launchers:  orchestrator  managed   claude_cli  missed   codex_desktop  missed   plain_terminal  missed
Handed to plain Git: nothing recorded.
```

The one `managed` worktree is this one. The 7 `missed` are the older plain-Git worktrees; the `unmanaged` one is the main checkout. The `orchestrator` launcher reads `managed`; this was the one unproven link ([dogfood prep, restart condition 3](dogfood-prep-1.md#when-it-is-safe-for-the-owner-to-restart-agent-orchestrator)). It is proven for this worker's `PATH` (Orchestrator's own `git worktree add` took the clone path); the `claude_cli`, `codex_desktop` and `plain_terminal` launchers were not exercised.

## Later counterexample: a `start_point_moved` delegation (2026-12-13, read-only) [measured]

This trial's one creation took the clone path. A later read-only check found the case where
the same Orchestrator form does not take it: the shim sees the request and hands it to plain
Git.

- In the treepool repository's shim spool ([format](../gates/evidence/shim-spool.md)), 7 of
  the 355 Orchestrator `worktree add` requests the shim recorded as `created` or `delegated`
  since 2026-12-08 (348 plus 7) are `delegated` with `reason` `start_point_moved`, all on
  2026-12-08 to 2026-12-11: about 2%.
- One is the worktree of [#645](https://github.com/dills122/tadpole/issues/645). Its
  delegated line is stamped 2026-12-11T01:32:27Z, the repository journal has the matching
  `register intent` / `register undone`, and the `origin/main` reflog shows a concurrent
  fetch fast-forwarding the named start point to the session's base commit in the same
  second. The shim took its registration back and plain Git (`/usr/bin/git`) created the
  worktree; its admin directory has no `treepool-managed` marker, so `doctor` reported
  `missed coverage` for it.
- Intermittent, not a bypass: on 2026-12-13 all 15 Orchestrator worktrees in treepool read
  `managed` in `tadpole inventory`, each with the marker and a `created` spool line.

For this page: the PASS above stands — the shim was reached and this trial's worktree was
`managed`. "Missed coverage" can also mean "the shim saw the creation and handed it to plain
Git by design (fail open)", not only "the launcher bypassed the shim".

## Behavior against plain Git [measured]

All commands: [`commands.txt`](data/README.md). Compared with a plain-Git worktree of the same repository (`treepool-136`, made before the shim was on `PATH`) where noted.

| Command | Result here | Same as plain Git? |
|---|---|---|
| `git status` | `On branch ao/shim-dogfood-trial/root`, `Your branch is up to date with 'origin/main'.`, clean | yes |
| `git diff` | empty, exit 0 | yes |
| `git log -3` | the three expected commits, newest `cae9525` (the base, `origin/main`) | yes |
| `git branch -vv` | this branch shown with `[origin/main]`, other worktrees' branches marked `+` with their paths | yes |
| `git config --local -l \| grep -i branch` | `branch.ao/shim-dogfood-trial/root.remote=origin` and `.merge=refs/heads/main` | yes: same shape as `treepool-136`, `index-refresh`, `treepool-orchestrator` (each `remote=origin`, `merge=refs/heads/main`) |
| `git add`, `git commit` | `[ao/shim-dogfood-trial/root c3c2c02] …`, 1 file changed | yes |
| `git switch -c trial-scratch`, then `git switch ao/shim-dogfood-trial/root` | `Switched to a new branch 'trial-scratch'`, then `Your branch is ahead of 'origin/main' by 1 commit.` | yes |
| `git branch -d trial-scratch` | `Deleted branch trial-scratch (was c3c2c02).` | yes |
| `git push -u origin HEAD` (no force) | `[new branch] HEAD -> ao/shim-dogfood-trial/root`, upstream set to `origin/ao/shim-dogfood-trial/root`, exit 0, 1.96 s | yes |
| `git fetch origin main` | worked, 0.46 s; wrote `FETCH_HEAD` in this worktree's admin directory, as plain-Git `treepool-136` has | yes |
| `git fsck --no-dangling` | no output, exit 0 | yes |
| `git config --worktree -l` | `fatal: unable to read config file …/config.worktree`: no such file | yes: `treepool-136` prints the same error |
| `git worktree list` | this worktree listed with its branch | yes |

`git push` with no `-u origin HEAD` was **not** tried: the branch's upstream was `origin/main` before the push (the same as the plain-Git worktrees), so a bare `git push` would be refused by plain Git's `push.default=simple` name check as well [inferred, not run].

## Differences from plain Git

| ID | What | Seen here | Status |
|---|---|---|---|
| F3 | The `HEAD` reflog lacks plain Git's first line `reset: moving to HEAD`. This worktree's raw `logs/HEAD` starts with one line with an empty message (zero id to `cae9525`), where `treepool-136` starts with the same line plus `reset: moving to HEAD`. `git reflog show HEAD` shows `cae9525 HEAD@{2}:` (empty message). | yes | **accepted by the owner (2026-12-08)** |
| F4 | `ORIG_HEAD` missing in the admin directory. Admin directory here: `COMMIT_EDITMSG commondir FETCH_HEAD gitdir HEAD index logs refs treepool-managed`; plain `treepool-136` also has `ORIG_HEAD`. | yes | **accepted** |
| F5 | Extra file `treepool-managed` (41 bytes, `backend=clone`, `op=…`) in the admin directory. | yes | **accepted** |
| D1 | Branch reflog says `Created from <commit id>` instead of `Created from HEAD` for the implicit-HEAD forms. | **no**: Orchestrator's form names a start point, and the branch reflog reads `branch: Created from refs/remotes/origin/main`, as plain Git writes | **accepted**; not triggered by Orchestrator's form |

Seen and judged **not** a difference: `git reflog show HEAD` numbers entries `HEAD@{0}` then `HEAD@{2}` (and `{3}` then `{5}` after the commit): the skipped numbers are the pair of `Branch: renamed …` lines Orchestrator's own rename leaves in `logs/HEAD`, a delete-and-create pair. `treepool-136`, made by plain Git and renamed the same way, has the same pair in its raw log [measured].

No other difference was found. **New findings: none.**

## Tadpole's own view (read-only) [measured]

Raw: [`tadpole-checks.txt`](data/README.md).

- `treepool status`: service running; `Repositories: 1. Worktrees: 9 (managed 1, pending 0, missed 7, unmanaged 1, unknown 0)`; launcher `orchestrator  managed`.
- `treepool doctor` (exit 5, because it has `[look]` lines): `service`, `protocol`, `registry`, `volumes`, `repositories`, `markers` all `[ok]`; `shim installed: /Users/dsteele/.tadpole/shimbin/git (found on PATH)` `[ok]`; `shim first on PATH: this terminal runs the shim for git` `[ok]`; `real git: /usr/bin/git, not the shim` `[ok]`. The one `[look]` is `attention`: 7 `missed coverage` lines for the older plain-Git worktrees, as expected.
- `treepool inventory`, this worktree, after the commit: `ao/shim-dogfood-trial/root  managed  clean  current  shared 14.5 MB  private 9.3 MB  2 files could not be measured`. For comparison the plain-Git worktrees of the same repository are `missed` with 16.0 MB to 4.0 GB private (they hold build output). The 9.3 MB private is measured by Tadpole at 12:19, one minute after creation; it was not compared with the size just before the commit, so the share of the commit in it is not known.
- The worktree reports `clean` and `current` after the commit, so the registry follows a commit made by plain `git` through the shim.

## Time and load [measured]

- First `git status`: **0.026 s total** (`0.01s user 0.02s system`), at 12:18 EST. Load averages at that moment: `4.61 10.92 35.32` (1, 5, 15 minutes); the machine had been up 25 minutes and was still settling from a heavy period, so the numbers are a rough upper bound, not a benchmark.
- `git push -u origin HEAD`: 1.96 s (network). `git fetch origin main`: 0.46 s. How long the shim added to Orchestrator's `git worktree add` was not measured here (Orchestrator does not log it; see [passthrough F1](passthrough-1.md) for the clone path cost).

## Not covered

- Orchestrator's `git worktree remove` of a managed worktree (cleanup at the end of a session): not run, so not known [unverified].
- Other launchers (`claude_cli`, `codex_desktop`, `plain_terminal`) stay `missed`: not exercised.
- A bare `git push` with `origin/main` as upstream: not run (above).
- Merging or rebasing through the shim, `git stash`, `git gc`, hooks: not run.
- One worktree is one sample: the clone path worked here for Orchestrator's form; a second concurrent create was not tried.
