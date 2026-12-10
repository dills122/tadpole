# Gate 5: removal rehearsal, run and record

2026-12-09 · item REMOVAL-E2E ([#193](https://github.com/dills122/tadpole/issues/193), part a) · backlog v2 [Gate 5](../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#gate-5-retained) · code under test: `main` at **`5d78cd8c8a7bad408109685a2db03a8a950b0197`** (includes #537; `main` at `e7e23a65` has the same `crates/` [verified: `git diff --quiet`]) · script [`scripts/removal-e2e.sh`](../../scripts/removal-e2e.sh) · raw data [`docs/gates/data/g5/`](data/g5/)

**This file records a run; it does not pass the gate.** Gate 5 is the owner's ([#193](https://github.com/dills122/tadpole/issues/193): "the worker does not pass the gate"). The swarm charter pauses here for the owner's reply.

Labels follow the [charter](../swarm-charter.md) section 7. Every PASS and FAIL below is **[measured]**: it is a check the script made on a real Mac against the real built binaries, and its exact output is in [`run-5-record.txt`](data/g5/run-5-record.txt). Causes are **[inferred]** from the code unless marked otherwise.

## Setup

- **Host:** a real Mac, macOS 26.6.2, Apple Git 2.50.1 (`/usr/bin/git`, the Git the service runs). Shared host: other workers were building and testing at the same time.
- **Binaries:** `tadpole`, `tadpoled` and the git shim from `cargo build --release` of the commit above. Nothing was changed in them; they have no test switch.
- **Isolation:** one temp directory under `/tmp` with its own `HOME`, the service's own socket and registry (`tadpoled --socket <tmp>/svc/t.sock --db <tmp>/svc/r.db --reconcile-secs 3600`), the shim installed only in `<tmp>/shimbin` and put on `PATH` only for the shim commands. Disposable repositories with made-up content, created by the script. The owner's service, launchd, login items, `~/.tadpole`, `~/Library` and global Git config were not touched: the script hashes the other `tadpoled` processes with their start times, the inode of the per-user socket, `~/.tadpole/install.json` and `~/.tadpole/bin` before and after, and the hash was the same (check OWNER). Everything the run made, including the 16 MB disk image, was removed and detached at the end (checks CLEAN).
- **The settle period:** the removal engine refuses a worktree that changed in the last five minutes, so the script makes every fixture first and waits once (312 s in the record run). Cleanup fixtures are made genuinely 30 days old: commits, reflog entries (the shim honours `GIT_COMMITTER_DATE`), tracked files and the index are dated 30 days back.
- **How the kill points are reached.** The disposable repository gets a repository-local `core.fsmonitor` hook (a script the run writes). Git runs that hook inside the Git commands that refresh the index, including the service's own recheck and the `git status` that `git worktree remove` runs **before it deletes anything** (verified on Git 2.50.1 before the run). When armed, the hook reads its process ancestry, so it fires only for Git started by the service, in the target worktree:
  - *before the Intent*: during the service's recheck, the hook sends SIGKILL to the service's whole process group (what launchd does to a job);
  - *after the Intent, before Git*: inside `git worktree remove`'s pre-delete status, SIGKILL to the group, so Git dies before it deletes;
  - *after Git, before the closing line*: the hook stops the service with SIGSTOP and lets Git finish; once Git no longer lists the worktree, SIGKILL to the group.

  The service, the CLI, the typed confirmation and Git are all real; only the moment of the kill is chosen by the hook. Limit: the kill lands where Git refreshes the index, not at an arbitrary instruction.

## Verdict, scenario by scenario

| Scenario | Check | Result | What happened (exact output in the raw file) |
|---|---|---|---|
| S12 single removal | S12-1a | PASS | The question "Type `clean1` to remove this worktree" was asked (checked, so a refusal cannot pass this vacuously); a wrong typed name: "Nothing was changed." The worktree stays. |
| | S12-1 | PASS | `tadpole remove <tmp>/clean1`, typed `clean1`: "Removed <tmp>/clean1. The branch was left in place. Measured freed: 106.5 KB." Branch kept. |
| | S12-1j | PASS | `removals.log` gained one `remove intent` and one `remove done`. |
| | S12-2 | PASS | Dirty (one unstaged change, one untracked file): refused, every file unchanged, the preview shows "unstaged: 1, untracked: 1". Reason shown: **"unavailable"**, not the changes (finding 4). |
| | S12-3 | PASS | Detached HEAD with a commit on no branch: refused, unchanged, the preview says "commits at risk: unknown" (not 0). Reason shown: "unavailable". |
| | S12-4 | PASS | Nested repository with its own commit: refused, unchanged, the preview shows "untracked: 1". Reason shown: "unavailable". |
| | *note* | | **What S12-2 to S12-4 prove, and what not.** They prove that these worktrees are refused, left byte for byte unchanged, and that the preview shows what is at risk. They do **not** prove that the dirty, commit-at-risk or nested-repository rule decided the refusal: on this Mac the strict idle check answers "unknown" first, and that alone refuses (reason "unavailable"). The rule-specific checks are covered by unit tests only [inferred: `remove.rs` and `cleanup.rs` tests read, not re-run here]. |
| | S12-5 | PASS | Locked: "It is not removable now: locked, unavailable." Unchanged. |
| | S12-6 | PASS | A `sleep` with its working directory inside: "busy". Unchanged. |
| | S12-7, S12-7b | PASS | Main checkout refused by the CLI ("This is the main checkout. It cannot be removed.") and by the service when asked directly (`protected`). |
| S12 force removal | S12-8 | PASS | Force with no review shown first: `skipped`, nothing deleted. |
| | S12-9 | PASS | A wrong typed path: `confirmation_mismatch`, "Nothing was deleted." |
| | **S12-10** | **FAIL** | The exact typed path after a dry run: `{"reason": "unavailable", "status": "skipped"}`. The dry run already showed `"blockers": ["unavailable"]`. **Force removal removed nothing on this Mac** (finding 1). Nothing was deleted. |
| | *run 7* | | *Superseded for the fix by [run 7](#update-2026-12-10-run-7-with-the-relaxed-idle-policy-for-force-540): S12-10b PASS (a dirty worktree quiet for 30 days is force-removed); S12-10 (a worktree edited minutes ago) still FAIL, a second block named there.*
| S12 cleanup | S12-11 | PASS | Dry run: old1 and old3 (merged, 30 days quiet) "ready to remove", old2 (not merged) "needs review (not selectable)"; "Nothing was removed." |
| | S12-12 | PASS | `--apply` answered `remove 99`: nothing removed. |
| | S12-13 | PASS | `--apply`, old3 edited between the dry run and the typed `remove 2`: "Removed 1 worktree; … Measured freed: 167.9 KB (the estimate was 8.2 KB)", old1 removed, "skipped … old3 (busy)", nothing deleted for it. Withdrawn correctly; the reason word is "busy" (its fresh edit), not "changed". Branches kept. |
| | S12-14 | PASS | old2 (clean, quiet, branch not merged) is removed by normal single removal after its typed name (the B1 clean-and-settled rule); its branch and commit stay. Asked first, force answered `unavailable` for it as well. |
| Service kill | KILL-1 | PASS | Killed during the recheck (hook fired in the service's own `git ls-files`): CLI "the service closed the connection without answering"; no new Intent; Git still lists k1; every file unchanged; nothing outside touched. |
| | KILL-1r | PASS | After the restart the service lists k1; doctor reports no open removal of it. |
| | KILL-2 | PASS | Killed after the Intent, inside `git worktree remove`'s pre-delete `git status`: one open `remove intent`, no closing line; Git still lists k2; every file unchanged; nothing outside touched. |
| | KILL-2r | PASS | After the restart doctor names it: "removing <tmp>/k2 was begun and never recorded as finished". The service still lists k2. |
| | KILL-3 | PASS | Stopped inside `git worktree remove`, Git finished, then killed: one open `remove intent`; Git no longer lists k3; folder gone; branch kept; nothing of k3 left to prune; nothing outside touched. |
| | KILL-3r | PASS | After the restart doctor names it, with the words "Nothing was changed" although Git removed k3 (finding 3, already #529). *Superseded by run 6 (2026-12-09, PR #560): doctor now settles this Intent from Git and the disk as finished and does not name k3; the check was flipped to expect that. See [the update](#update-2026-12-09-run-6-with-pr-560).* |
| | KILL-4 | PASS | Two more restarts: the same inventory rows and the same `removals.log`; the creation journal never changed. |
| | KILL-5 | PASS | After the restarts the service lists exactly what Git lists (k3 gone, k1 and k2 present). |
| | KILL-6, KILL-7 | PASS | k1 and k2 removed normally on retry. |
| | KILL-8 | PASS | Nothing outside the worktrees changed; no branch deleted. The open Intents of k2 and k3 are still reported by doctor after k2's successful retry (finding 3). *Run 6 (PR #560): after the retry doctor reports neither: "no unfinished removal in 1 repository(ies); 2 removal(s) the journal left open are finished".* |
| S10 inventory truth | S10-1 | PASS | 18 paths from `git worktree list`, the same 18 from the service: shim, plain Git, a folder deleted by hand, a worktree on a disk image. |
| | S10-2 | PASS | The plain-Git worktree is `missed`. |
| | S10-3 | PASS | The folder deleted by hand ("managed (no longer on disk)") is refused as "unavailable"; Git still lists it; nothing pruned. |
| | S10-4 | PASS | Disk image detached: the worktree on it is refused; re-attached: same content hash, still listed. |
| S11 space truth | S11-1 | NOT RUN | Numbers recorded only: clean1's estimate "0 B", measured "106.5 KB"; cleanup estimate "8.2 KB", measured "167.9 KB"; volume free space moved by −84 KiB on a shared volume (other programs wrote meanwhile). All far below the 64 MiB noise floor, on a busy shared volume, so no claim is made. |
| S9 adopt and leave | S9-1 | PASS | Paused repository: removal refused, worktree unchanged. |
| | S9-2 | PASS | While paused, `git worktree add` through the shim still works (plain Git). |
| | S9-3 | PASS | `tadpole release` deletes no worktree, file or Git registration. |
| | S9-4 | NOT RUN | Uninstall works on the account's launchd domain and `~/.tadpole`, which this run must not touch. It needs a disposable user account. |
| | S9-5 | NOT RUN | Adoption is deferred while re-share is off (backlog v2, decision 1). |
| Safety | SAFE-1, OWNER, CLEAN | PASS | Outside folder, unenrolled repository and its worktree unchanged; the owner's install and service unchanged; nothing of the run left behind. |

**Totals [measured]: 35 PASS, 1 FAIL (S12-10), 3 NOT RUN**, plus CLEAN and OWNER PASS ([summary at the end of the raw file](data/g5/run-5-record.txt)). A failed CLEAN or OWNER check now fails the whole run (exit 1; fixed after run 5, which printed no such failure, so its results are unchanged; the three exit paths were checked by running `finish` on its own).

In runs 2 to 5, in every kill point Git, the disk and the journal agreed, no file outside the worktree under removal changed, and no worktree with local changes, a commit at risk, a nested repository, a lock or a process inside was deleted [measured]. Every failure is a refusal (fails closed). Which rule refused each of them is a separate question (the note under S12-4).

## Findings

None could delete the wrong thing or lose data, so none is labelled P1. Each is a GitHub issue (labels `bug`, `safety`); this PR fixes none of them.

1. **Force removal does not work on a real Mac** ([#540](https://github.com/dills122/tadpole/issues/540), P2). S12-10 failed in runs 2, 3 and 4. The force review uses the strict idle check, which answers "unknown" on a stock Mac (own-uid system agents refuse the libproc query), and force treats an unknown idle answer as a hard block [inferred: the same reply for a 30-day-quiet worktree with readable local data and no process inside rules out the other "unavailable" reasons]. It is the same blocker usability pass 1 found for normal removal, which B1 and FIX-3 fixed only for normal removal and cleanup. A fix loosens a deletion rule and needs the owner's decision (checklist 2.5). **Update 2026-12-10:** the owner answered yes (Q35); two causes found and one fixed, see [run 7](#update-2026-12-10-run-7-with-the-relaxed-idle-policy-for-force-540). The issue is not fully resolved: a second block needs another owner decision. **Answered 2026-12-10: parked ([#621](https://github.com/dills122/tadpole/issues/621)); S12-10 stays FAIL as a known limitation of alpha.2** (see run 7 below).
2. **Spurious "busy" from the service's own Git** ([#541](https://github.com/dills122/tadpole/issues/541), P2). Run 1 stopped here: a second `tadpole remove clean1`, seconds after the first, was refused as "busy" with no other process in the worktree ([`run-1-aborted.txt`](data/g5/run-1-aborted.txt) ends at the check before it; the refusal text is quoted in #541). The idle scan does not skip the service's own background `git status` [inferred]. The script now waits three seconds before each typed answer, as a person would. **Update 2026-12-09:** PR #560 makes a removal wait for the service's own looks of that worktree (the idle check is unchanged); covered by a server test, not by this script, which still waits three seconds.
3. **Open removal Intents are never closed** ([#542](https://github.com/dills122/tadpole/issues/542), P3), and doctor's line says "Nothing was changed" for a worktree Git did remove (already [#529](https://github.com/dills122/tadpole/issues/529) from the audit; the measured case is added there as a comment). After KILL-2 and KILL-3, doctor reports both for ever, even after k2's successful retry. **Update 2026-12-09:** fixed by PR #560 (run 6): doctor settles each open Intent from Git's list and the disk, read-only; a worktree Git no longer lists and whose folder is gone counts as finished, and the remaining lines no longer say "Nothing was changed".
4. **The refusal names "unavailable", not the real reason** ([#543](https://github.com/dills122/tadpole/issues/543), P3). For a dirty worktree, a commit at risk and a nested repository, the strict idle answer comes first, so on a real Mac the rule-specific refusals of S12 are never the reason a person reads. The refusals still happen; the worktrees are untouched.

## What this record does not cover

- **The rule-specific refusals in isolation** (dirty, commit at risk, nested repository): on a real Mac the strict idle answer refuses first, so the record shows the refusal and the preview, not the rule (note under S12-4, #543).
- **Uninstall (S9) and adoption (S9)**: not run, see the table.
- **Space truth (S11)**: numbers only, no claim.
- **The app's Remove, Force Remove and Cleanup screens**: the CLI and the service's JSON-RPC (the calls the app makes) were driven; the app itself was not clicked ([#175](https://github.com/dills122/tadpole/issues/175)).
- **A real launchd job**: the service ran as a child of the script; the kill is the same signal to the same process group, but launchd's own restart was not exercised.
- **Cleanup on real repositories**: disposable repositories only, by rule.
- **Busy volumes, large worktrees and long removals**: the fixtures are small; a removal that takes seconds was not killed mid-delete (the audit's partial-delete case, [#528](https://github.com/dills122/tadpole/issues/528), is not reproduced here; PR #560 covers it with engine and server tests on a read-only folder, not with this script).

## Runs

| File | Code | Script | Result |
|---|---|---|---|
| [`run-1-aborted.txt`](data/g5/run-1-aborted.txt) | `7a0bf173` | first version | Stopped after S12-1a: the "busy" refusal (finding 2) ended the command before its question, and the script's own answer to it killed the run. The script's cleanup did not run; the worker removed the run's service, image and directory by hand, by pid and path. |
| [`run-2.txt`](data/g5/run-2.txt) | `7a0bf173` | waits before answering; cleanup on every exit | 33 PASS, 2 FAIL: S12-10 (finding 1) and KILL-3, a script error (its "nothing to prune" check also counted the gone1 fixture, which is prunable on purpose). |
| [`run-3.txt`](data/g5/run-3.txt) | `7a0bf173` | KILL-3 check scoped to k3; force tried on old2 | 34 PASS, 2 FAIL: S12-10, and S12-14 as first written (force on a clean worktree, for which normal removal is the offered path; the test was wrong, not the product). |
| [`run-4-record.txt`](data/g5/run-4-record.txt) | `5d78cd8c` | first PR version | 35 PASS, 1 FAIL (S12-10), 3 NOT RUN. Superseded by run 5 after review. |
| [`run-5-record.txt`](data/g5/run-5-record.txt) | **`5d78cd8c`** | as committed (review fixes: S12-1a checks the question was asked; S12-2 to S12-4 check the preview; the reason word is printed; CLEAN and OWNER failures fail the run; pids from files are signalled only if still ours) | **35 PASS, 1 FAIL (S12-10), 3 NOT RUN.** This is the record. |
| [`run-6-record.txt`](data/g5/run-6-record.txt) | `8906d69a` (PR #560 on `main` at `d946b4da`) | KILL-3r flipped by PR #560: doctor must **not** name k3 | **35 PASS, 1 FAIL (S12-10), 3 NOT RUN**, CLEAN and OWNER PASS. Recorded after run 5; run 5 stays the record of `5d78cd8c`. |
| [`run-7-record.txt`](data/g5/run-7-record.txt) | `c6ff117c` plus the changes of the PR for #540 (uncommitted in the working tree when the run started; the record's `source commit` line shows the base) | script plus S12-10b (a dirty worktree whose every date is 30 days old) | **36 PASS, 1 FAIL (S12-10), 3 NOT RUN**, CLEAN and OWNER PASS. See the update below. |

The removal code (`remove.rs`, `force.rs`, `server/removal.rs`, `removal_journal.rs`, `idle.rs`, the CLI) did not change between `7a0bf173` and `5d78cd8c` except through #537 (ignored directories), and runs 2 to 5 agree on every product check [measured: `git diff --stat` and the four raw files].

## Update 2026-12-09: run 6 with PR #560

PR #560 (issues #528, #529, #541, #542) changed what doctor says about a removal the service was killed in. Run 6 is the same script with one check changed, on release binaries built from that PR (commit `8906d69a`, rebased on `main` at `d946b4da`; the KILL-3r change was in the working tree, uncommitted, when the run started), on a real Mac, with the same isolation as above [measured, [`run-6-record.txt`](data/g5/run-6-record.txt)]:

- **KILL-3r, changed on purpose.** Before: "after the restart doctor names the open removal of k3". k3 is gone from Git's list and from the disk, so naming it for ever was the bug (#542). Now: doctor must not name k3. Run 6: PASS. After review the check was anchored so it cannot pass vacuously: doctor's `removals:` line must be there and still name k2 (open, still listed), and must not name k3.
- **KILL-2r unchanged** and PASS: k2 is still listed, so doctor names it, now as "Git still lists it and its folder is there. The removal may be running now, or it stopped part-way, so the folder may be partly deleted. Doctor did not change anything."
- **After the k1 and k2 retries** doctor says: "no unfinished removal in 1 repository(ies); 2 removal(s) the journal left open are finished (Git no longer lists them and their folders are gone)". The `removals.log` still holds both open Intents; doctor only reads it.
- **S12-10 still fails** (force removal, #540, an owner decision; not changed by PR #560).
- Totals: 35 PASS, 1 FAIL (S12-10), 3 NOT RUN; CLEAN and OWNER PASS. The run-5 rows above are kept as the record of `5d78cd8c`.

## Update 2026-12-10: run 7 with the relaxed idle policy for force (#540)

Run 7 is the same script plus one check, **S12-10b**, on release binaries built from the PR that fixes part of [#540](https://github.com/dills122/tadpole/issues/540) (owner decision Q35, 2026-12-10: force removal may use the relaxed idle policy). Real Mac (macOS 26.6.2, Apple Git 2.50.1), the same isolation as above; the check of the owner's service and `~/.tadpole` passed (OWNER, CLEAN) [measured, [`run-7-record.txt`](data/g5/run-7-record.txt)].

- **The fix.** Force asks the relaxed idle question (`IgnoreUnreadableOtherUidOrSystem`) in its review and its recheck. A process with its working directory or an open file inside, a change inside the settle period, and an unreadable process outside the system allow-list still block, and normal removal and cleanup stay strict; unit and server tests prove both, and mutations of each were caught. The relaxed policy alone did **not** make force work on the Mac: runs of the script on the intermediate builds (not kept as records) showed two more causes.
  1. **The force review rewrote the worktree's index** [measured, run on this Mac]. It read local changes with `git diff`, which refreshes and writes the index when a file's stat data is stale, even with `--no-optional-locks` (Apple Git 2.50.1: the index modification time moved; `git diff-index -p` printed the same patch and left it alone). The service reads the index time as recent activity, so the recheck after the confirmation answered "activity unknown" and refused. Fixed: the review now uses `git diff-index -p`; a test pins that a review leaves the index untouched.
  2. **A worktree edited within the inactivity period is still refused** (S12-10, **not fixed, needs an owner decision**). The service never records an activity time (#370, "leave as is"), so the engine reads the worktree's own file times; when they are recent it answers "activity unknown" on purpose (it never claims "active" from a guessed time), and force treats "activity unknown" as a hard block. The fixture `force1`, edited minutes before the run, therefore still gets `unavailable` [inferred from the code and from a unit test that printed `Blocked([ActivityUnknown(Some(NoRecord))])` with the relaxed idle answer clear; the rehearsal itself shows only the word `unavailable`]. This is the usual case for force (a worktree someone was working in), so until it is decided, force works on a worktree whose files have been quiet for the inactivity period (14 days by default) and not on one edited more recently. Loosening it is a second loosening of a deletion rule (checklist 2.5) and Q35 names only the idle policy, so it was **not** done. The proposal for the owner: force overrides "activity unknown" when the worktree's own file times were read and are recent (it already overrides recorded recent activity), and still blocks when no time could be read.
- **Owner decision 2026-12-10: PARK #621 and document it for alpha.2.** The owner decided not to loosen this rule now (relayed by the coordinating orchestrator, session treepool-1; see [the brief](../brief.md#2026-12-10-owner-decision-park-621-force-removal-of-a-recently-edited-worktree)). **S12-10 stays FAIL: it is a known limitation of alpha.2, not a fixed or waived check.** The script still exits 1 because of it. The limitation is written in the [alpha.2 release notes](../release-notes/0.1.0-alpha.2.md), [alpha.md](../alpha.md) and [trust.md](../trust.md). This does not change the record above; the proposal above is parked, not adopted.
- **S12-10b, PASS.** `force2`: a commit, a change to a tracked file and an untracked file, all dated 30 days back, settled. Dry run: `blockers: []` and the risks shown; the exact typed path: `removed`; the folder is gone, the branch stays, one more `force-remove` Intent in `removals.log`.
- **S12-10, still FAIL** (finding 1, second cause above). Nothing was deleted.
- Totals: 36 PASS, 1 FAIL (S12-10), 3 NOT RUN (S11-1, S9-4, S9-5), plus CLEAN and OWNER PASS. Run 7's S12-2 to S12-14, KILL and S10 results equal run 6's.
- **What stays NOT RUN, plainly.** S9-4, the uninstall: Q36 says it runs in the owner's clean-account QA ([#351](https://github.com/dills122/tadpole/issues/351)), in one session; this run did not touch the account's launchd domain or `~/.tadpole`. S9-5 (adoption, deferred) and S11-1 (space truth, numbers only) are unchanged. The app's Force Remove sheet was not clicked; it reads `blockers` from the same dry run, which is now empty when force's review finds no hard block [inferred: app code read, not run].
- **Gate 5 is still the owner's.** Q34 passes it conditionally on fixing #540 and on the uninstall run. #540 is fixed for a worktree quiet for the inactivity period and is **not** fixed for a recently edited one; the owner parked the second block on 2026-12-10 ([#621](https://github.com/dills122/tadpole/issues/621)) and it ships as a documented limitation. This file does not say the condition is met.

## Owner decisions needed

1. **Is Gate 5 passed?** The worker does not pass it. S9 (leave half), S10 and S12 (normal removal, cleanup, every kill point; every unsafe worktree refused and untouched) pass on a real Mac, with the caveat that the rule-specific refusals were decided by the idle check (note under S12-4); force removal (S12-10) fails closed; S11 and uninstall are not run.
2. **Force removal (#540):** may the force review use the relaxed idle policy already approved for single removal and cleanup on 2026-12-08? Until then force removal cannot remove anything on a stock Mac. **Answered 2026-12-10 (Q35, batch 5): yes.** Built; see run 7 below. Q34: Gate 5 passes conditionally (fix #540; run the uninstall in the clean-account QA, Q36 and [#351](https://github.com/dills122/tadpole/issues/351)).
3. **Uninstall and the clean-account QA ([#351](https://github.com/dills122/tadpole/issues/351)):** S9's uninstall half needs a disposable macOS account; this run could not do it safely.

## Reproduce

```sh
scripts/removal-e2e.sh                                   # builds release, about 7 minutes
scripts/removal-e2e.sh --bin-dir target/release --record /tmp/g5.txt
```

It needs macOS, `/usr/bin/python3` (for the small JSON-RPC client) and `hdiutil`. Exit status 0 only when every check passes; today it exits 1 because of S12-10 (see run 7).
