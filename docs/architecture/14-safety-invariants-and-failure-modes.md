# 14 · Safety invariants and failure modes

**In plain words.** Tadpole sits next to people's unfinished work, so it holds itself to a short list of rules: never lose or overwrite what is already there, never guess, never delete because something *could not be seen*, and when in doubt hand the job to plain Git. This piece lists those rules, says for each situation whether Tadpole **fails open** (lets plain Git do it), **refuses** (stops and says why) or **keeps and reports** (leaves everything as found), and tells the true stories of real failures found while building it and what now handles them.

## Purpose

One place to check any new behaviour against: if it breaks a rule here, it needs an owner decision, not a quiet exception. Each rule names the code that enforces it and the test or evidence behind it.

## The rules

1. **Git stays the source of truth.** Tadpole never writes the Git index (`read-tree` goes to a private file; `checkout-index`, `update-index` are Git's), never replaces Git, and registration is `git worktree add`. [piece 04]
2. **Plain Git is the oracle.** Every behaviour is compared with plain Git's; a silent difference blocks release. [piece 13]
3. **Fail open on doubt.** Unrecognized argument, redirecting environment variable, unmarked or paused repository, lost config, ineligible repository, moved start point, unknown hook: plain Git runs unchanged, **before** anything is mutated. [pieces 02, 03]
4. **Eligibility before mutation; typed reasons.** A delegation changes nothing and says why in a closed enum. [piece 03]
5. **Journal before act.** An `Intent` is durable before the step it announces; an operation is complete only at the `Done` of a terminal step; an operation record exists from before registration to the end. [piece 04]
6. **Never overwrite; occupied is a visible failure.** Staged trees move by `RENAME_EXCL`, the index by exclusive hard link, files by `O_EXCL`, the final name by `git worktree move`. An early writer's data is untouched and the creation reports `NeedsRecovery`/`Pending`. [piece 04, E20]
7. **Never delete or prune on uncertainty.** An offline volume, unreadable path, `Unknown` presence, a Git that cannot answer: each means "do nothing". `VolumeOffline` is never "the worktree is gone". Reconcile never prunes, removes or recreates. [pieces 03, 07]
8. **Only a dead owner's work is touched; nothing is deleted without proof.** Recovery deletes only scaffolding named after the dead operation and byte-identical kept originals nobody holds. An edit, staged change, half-written file, Git's registration and an unknown record are never unlinked. [piece 04]
9. **Unknown is never Yes; age alone is never Ready.** Idle `Unknown` is never read as idle; missing activity is never "inactive"; readiness needs a positive idle check, verified merge inclusion, an advanced branch and clean local data. [piece 08]
10. **Labels describe the last check.** Removal re-gathers every input and re-classifies; a worktree that differs from what the person saw is `Withdrawn`. A kept dry-run review is used up when a call proceeds to execute; a refusal before that point (paused repository, absent volume, the service's own look still running, a wrong typed force path) leaves it in place. A `worktrees.remove` call whose fresh preview is no longer removable, or whose look fails, uses it up (issue #531 F5). Normal removal has no force path; Git (no `--force`) is a second oracle. Force is separate, single-item, and needs the typed path. [piece 08]
11. **Notifications are hints; Git and the disk decide.** Spool lines, events and hints only choose what to look at sooner. [pieces 06, 07]
12. **Single writer.** Only the daemon writes the registry and the marker; only the shim and engine write the journal. [pieces 05, 12]
13. **Frozen contracts change only through an approved change request.** `api/schema.json`, `api/golden/*`, `types.rs`, `backend.rs`. [piece 06]
14. **Nothing from a repository executes unless Git itself would.** The Tier B hook cleans `PATH` of relative and in-repository entries and never runs an install or a script; the `post-checkout` hook is run only as Git would, and only for a hook file resolved before anything was created. [pieces 03, 11]
15. **Private, local, small.** Socket `0600` in a user-owned directory nobody else can write to (created `0700`), no network, no secrets, no file contents in logs, errors, journal, spool or event logs (ids, step names, counts, paths Git already shows). [pieces 05, 06]
16. **Opt-in and reversible for anything that changes the machine.** PATH, login items, launchd agents, shim install, service: each explicit, each says what it did and how to undo, none edits shell profiles or Git config. [piece 09]

## Fails open, refuses, or keeps and reports

| Situation | Behaviour | Where |
|---|---|---|
| Shim config missing, unreadable, or pointing at the shim | **fail open**: next real `git` on `PATH`, then `/usr/bin/git`; exit 127 only if none starts | `entry.rs`, `fallback.rs` |
| Shim depth 16 or higher | **Fail open** by skipping known shims. From depth 32 try only `/usr/bin/git` to break wrapper loops. Exit 126 if no eligible Git can start. | `guard.rs`, `entry.rs`, `fallback.rs` |
| Unsupported `worktree add` form, `GIT_*` redirect, no marker, `paused`, bare repo | **fail open** | `parse.rs`, `dispatch.rs`, `handler/marker.rs`, `handler/attempt.rs` |
| Any `Delegate` from eligibility; start point moved; volume unsupported or unknown; no source checkout | **fail open**, nothing created | piece 03 |
| Path or branch taken in a race | **refuse** (Git then words it) | `PathExists`, `BranchInUse` |
| Failure after registration (disk full, kill, cancel, early writer) | **keep and report**: worktree and staging kept, `fatal:` exit 128, journal says where, never plain Git over it. On a cancel the shim ends by the signal instead, and a worktree that still holds only Git's `.git` file is taken back | `handler/engine.rs`, `handler/attempt.rs`, `backend.rs` |
| Recovery meets an edit, staged change, unknown record, stale `index.lock`, occupied name | **keep and report**; never unlink | `recovery.rs` |
| Re-share conflict (both copies changed) | *Retired 2026-12-09* (code at tag `archive/reshare-lane-2026-12-09`). A leftover kept original is **reported** by recovery and never deleted | `recovery.rs` |
| Repository state directory under the old name, or both old and new | **fail open for the shim**; daemon refuses to move and says why | `handler/marker.rs`, `migrate.rs` |
| Volume offline, path missing | **keep**: presence `Unknown` or `VolumeOffline`, never dropped or pruned | `reconcile.rs`, `collect.rs` |
| Removal: not ready, busy, protected, differs from preview, no kept review | **refuse or withdraw** with a typed reason, nothing deleted | `remove.rs`, `server/removal/` |
| Git refuses `worktree remove` | **failed**, never retried with force | `remove.rs` |
| Tier B any doubt | **do nothing**, log a reason | `deps/seed.rs` |
| Slow client, big burst | drop events, `events.resync`; never block the daemon | `server/events.rs` |
| Daemon down | shim keeps working; clients show "service not running" | piece 05 |

## Real failures found while building, and what handles them

| What happened | Evidence | Now |
|---|---|---|
| **Early writer.** An editor save or staged index landing between registration and fill was overwritten (plain Git has the same exposure, [measured] 3 of 3) | E20, [brief](../brief.md) entry "E20 outcome" | exclusive publication and fill; occupied name is a visible `Preserved` failure. A hidden-path variant (`Publication::Hidden`) met the kill-point rule but missed the latency half and is not adopted; it stays in the code and no production code path selects it |
| **Git prune on an offline volume** drops a worktree's registration (and its staged index) | E13 [measured, Apple Git 2.50.1] | `Keep::RegistrationLost`, never "gone"; opt-in E13 lock for removable volumes (own lock reason only) |
| **`clonefile` copies extended attributes** and there is no flag to stop it on macOS 26.6.2 | E23 | metadata parity check against a reference file; a mismatching clone is unlinked and Git writes the file |
| **Relative `core.hooksPath`** resolves from the invoking worktree, not the new one | E26 [measured] | hooks are read from every worktree that could be the invoker; over-delegate, never under |
| **`post-checkout` skipped** by `--no-checkout` registration | hooks design | by default delegate; the shim may run the hook itself (owner decision D-H1, 2026-12-08) |
| **Start point moved** (a `git fetch` between resolving and registering) | `backend.rs` | the registration just made is taken back and the request delegated |
| **Merge answer for a moved HEAD.** A worktree at an included commit gained an unmerged commit and still read "included" (found on PR 101) | `groups.rs` rule 3 | the merge answer is discarded as `HeadMoved` unless it was made for the current HEAD |
| **First list took 11 s** on a 19-worktree repository with large `target/` directories, against a 10 s client timeout (owner bug, 2026-12-08) | `space_report.rs` | space and looks are never waited for: last known data at once, background refresh, events announce changes |
| **39 events in the first 30 s** each started a full re-read | `RefreshCoalescer.swift` | coalesced to at most one read per 150 ms window |
| **A missing worktree directory showed as a miss** | #257, `server/repos/coverage.rs` | reported `unmanaged`, no attention item, stored value kept |
| **Bundled `package.json` files counted as packages** (review of PR #139) | `scripts.rs` | only real package roots are scanned |
| **A relative `PATH` entry or `node_modules/.bin` could become `node`** | `deps_hook.rs` | clean `PATH`; nothing from the repository executes |
| **`nc -zU` exits 1 for a live listener** and `cp -cR` onto an existing directory nests it (found in the R1 rehearsal) | R1 change request section 8 | the cut-over steps use a connect test and aside-and-swap; the daemon's migration does the same |
| **Cut-over attempt 1 stopped on a stale socket file; attempt 2 on the order of `service install`** | R1 section 8 | stale socket removal after the liveness test; `service install` refuses while a manual daemon runs |
| **macOS runners starved** and cancelled jobs before any step | CI | one automatic retry on `main` for a job cancelled before its first step only |
| **Test double racing Git** (S5 burst, S3 slow fill) and an `hdiutil detach` of an already-gone volume | `flakes.md` | test-support fixes; no product change |
| **Swift client handshake stall** on `shutdown` against a blocked reader | `flakes.md` section 7 | close through the serving thread; audit found no product use of bare `shutdown` |

## Residual risks stated honestly

- **Time of check to time of use** around `git worktree remove`: a process can start using a worktree between the last recheck and the Git call; Git checks tracked changes and locks, not open files or working directories (`remove.rs`, `force.rs`).
- **Idle detection limits:** a memory-mapped file whose descriptor is closed, a running executable inside the worktree, a process that opens a file after the scan; the strict policy answers `Unknown` for processes libproc will not describe, and the relaxed policies ignore only a fixed set of them (piece 08).
- **Durability:** power-loss guarantees rest on `F_FULLFSYNC` and the drive honouring it; no test cuts power [unverified].
- **Bypass:** launchers that do not put the shim first, aliases, and absolute `git` paths are never intercepted; they show as `Missed` coverage (piece 07).
- **Clock:** a clock set far wrong at first start can shift the install date; a clock set back never moves it.
- **Ignored files are deleted by removal** (listed in the preview; credential-looking names, a `.git` inside an ignored directory, and anything the bounded walk of ignored directories could not check hold removal back, see [piece 08](08-space-cleanup-removal.md)); whether other ignored data should block is an open owner policy question.
- **Local snapshots:** "freed X" can differ from space actually returned on a Mac with local snapshots; wording fix pending (owner decision of 2026-12-08, item 8).

## Not built yet

- A journaled or undoable removal; a trash for removed worktrees.
- Automatic repair of a state directory that could not be migrated.
- Power-loss testing.
- Fleet-level safety tests at scale (the scale ladder is outside the MVP "done").
