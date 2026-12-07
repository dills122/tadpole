# Gate 1: run and record

2026-12-07 · backlog v2 item G1 ([backlog](../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md), section 3) · frozen commit **`dce46018604be484c7e6c8f08d379ef2ec4f2729`** (main at the code freeze; all Gate 1 prerequisites merged: D3c, E1, E1b, E15, E17, E6-lite, 1.6b shim, flake fixes, the `IsolatedVolume` drop fix) · raw data [`docs/gates/data/g1/`](data/g1/)

Labels follow the [charter](../swarm-charter.md) section 7: **[measured]** is a number read from the committed raw data; **[modeled]** is arithmetic on stated inputs; **[inferred]**, **[unverified]** are guesses. Every number below has its raw data path. The pass lines are the owner's, fixed 2026-12-06 [S87] before any run, and are **not changed**. A miss is a result.

## Verdict

| # | Line (fixed value) | Verdict | Number | Label | Raw data |
|---|---|---|---|---|---|
| 1 | Scope: creation-only, re-share off. S1 to S6 and S8 correctness on the creation path. S2 idle-disk reported separately | **PASS** (correctness) | S1, S2 (Git-visible equality) pass; S3 5 of 5 (its "no half-built tree" wording stays *Pending until complete*); S4 5 of 5; S5 5 of 5; S6 30 of 30; S8 kill-at-every-step and recovery tests pass | [measured] | [`correctness/rust-tests.log`](data/g1/correctness/rust-tests.log), [`swarm/`](data/g1/swarm/), [`build/`](data/g1/build/) |
| 2 | Creation latency, median time to first clean `git status` at 2,000 and 20,000 files: at most max(1.5 x plain Git, plain Git + 250 ms) | **MISS** at both sizes, warm and cold. 1.2x not met either | 2,000 files, width 1: clone **1,229 ms** against plain 435 ms (**2.85x**; limit 685 ms). 20,000 files, width 1: clone **10,700 ms** against plain 3,610 ms (**3.03x**; limit 5,415 ms). Cold: 2.86x and 3.02x | [measured], ratios [modeled] | [`line2/line2-summary.md`](data/g1/line2/line2-summary.md), [`line2/latency_cold.jsonl`](data/g1/line2/latency_cold.jsonl) |
| 3 | One added worktree: incremental cost at most 2 MiB on the tracked-only 160 MiB fixture | **PASS** | Clone arm **56 KiB** (0.05 MiB) in 5 of 5 pairs against plain Git's 160.06 MiB; extents added to the main checkout's: 0 bytes, 160 MiB shared | [measured] | [`space/line3.jsonl`](data/g1/space/line3.jsonl), [`space/summary.md`](data/g1/space/summary.md) |
| 4 | Real repos: at least 50% less incremental physical space than plain Git on each of at least 3 census repos, after the S6 workload | **NOT EVALUATED** on the fixed workload. The line is fixed "after the S6 workload", which includes builds and rebuilds in every worktree; no build was run on any real repo (not allowed on copies of private repositories). Partial evidence only, below | **Tracked files only** (10 worktrees and a one-byte edit and restore in each, **no build**): R2 96.2%, R3 97.2%, R6 99.4% less than plain Git (5 pairs each, range under 0.2 points). R8 95.4% and R9 93.4% are shown, not claimed: the gap to plain Git is 56.7 and 14.9 MiB, below the floor. These do not establish the line: build output per worktree of only about 21.6 to 48.9 MiB (R2, R3, R6, [modeled]) would erase the 50% | [measured], percentages [modeled] | [`space/line4.jsonl`](data/g1/space/line4.jsonl), [`space/summary.md`](data/g1/space/summary.md) **Update 2026-12-07: run with the S6 build workload on disposable copies in [gate-1b.md](gate-1b.md): MISS, 0 of 4 repos at 50% (best 24.7%).** |
| 5 | Coverage: Delegate and Unmanaged rates per repo and per delegate reason. No pass line | **Recorded** | Delegate rate **0% on all 5 repos** (0 of 250 clone-arm requests delegated; the real engine answered Eligible at 10 of 10 sampled commits per repo, as-is and on a fresh clone). The one submodule repo delegates 10 of 10 (`Submodules`). Unmanaged is [modeled] from the daemon's rules; the daemon was not run on these repos | [measured] (Delegate), [modeled] (Unmanaged) | [`coverage/`](data/g1/coverage/), [`coverage-extra/`](data/g1/coverage-extra/) |
| 6 | Peak, retained, byte-hours; failed and delegated runs visible. No pass line | **Recorded** | Per repo and arm in [`space/summary.md`](data/g1/space/summary.md). Failed runs: 4 plain-Git creations of 430 timed (exit 128, in 3 cold 10-wide cells), 0 clone-arm failures in 835 creations. Delegated runs: 0 | [measured] | as line 4, [`line2/latency_cold.jsonl`](data/g1/line2/latency_cold.jsonl) |

**Gate 1 does not pass as written: line 2 is missed.** Lines 1 and 3 pass; **line 4 is not evaluated** (its required workload includes builds that were not run); lines 5 and 6 have no pass line. The tracked-file space saving is not in doubt (line 3: 56 KiB against a 2 MiB limit, about 36x; the line 4 partial run: at least 96% on three repos, on every pair, without a build). The speed result is: creation takes about 3 times plain Git's time for small files at both sizes, and about 1.1 times for large files at width 1.

## Owner decisions needed

1. **Which fixture and width define line 2?** The line says "2,000 and 20,000 files" without a file size or a width. Read as the harness's 2 KiB small-file shape at **width 1** (what E1, E1b and E17 used, and what is tabled above), it is a miss by about 0.5 s and about 5.3 s. Other widths and shapes the harness supports, same pass rule, [measured]:

   | Shape | Width | Warm clone / plain | Warm | Cold clone / plain | Cold |
   |---|---|---|---|---|---|
   | 2,000 x 2 KiB | 1 | 2.85 | MISS | 2.86 | MISS |
   | 2,000 x 2 KiB | 10 | 1.95 | MISS | 1.27 | PASS (see caveat) |
   | 20,000 x 2 KiB | 1 | 3.03 | MISS | 3.02 | MISS |
   | 20,000 x 2 KiB | 10 | 2.57 | MISS | 1.25 | PASS on the medians, 4 of 5 pairs (see caveat) |
   | 20 x 8 MiB (the 160 MiB fixture) | 1 | 1.12 | PASS (1.2x also met, 5 of 5) | 1.10 | PASS (1.2x met, 5 of 5) |
   | 20 x 8 MiB | 10 | 2.09 | MISS | 1.20 | PASS (1.2x met in 2 of 5) |

   The line is met on the large-file shape at width 1 and missed on every small-file shape at width 1 and at warm width 10. The file count alone does not decide it. The owner decides which row defines the line.
2. **Is about 3 times plain Git acceptable for a pilot?** The measured cost is **+794 ms at 2,000 files** (1.2 s against 0.43 s) and **+7.1 s at 20,000 files** (10.7 s against 3.6 s) per added worktree, in return for about 96 to 99% less disk on the tracked files of the real repos (line 4 partial evidence, no build) and 0 extra bytes on the large fixture (line 3). The earlier E1b figure at 2,000 files was 2.9x and the earlier E1 figure 5.1 to 5.7x. This is the owner's call: the numbers show the trade, not whether it is acceptable.
3. **If the miss stands, what is done about it?** [E1b](evidence/e1b.md) found the remaining 2,000-file gap is fixed cost (about 16 Git processes and about 20 journal syncs), not per-file cost, and the 20,000-file gap is per file (a verified read of every cloned file, then Git's refresh reads it again). The levers it lists (a long-lived Git helper process, one journal sync per step, a sound form of stat trust) are not scoped. G1 changes none of this.
4. **Confirm the census set** (the list is the owner's and outside Git). The default set was proposed by the orchestrator: R2, R3, R6, R9. **R9's tracked data is 1.2 MiB**, so ten worktrees of it cost plain Git only 16 MiB: below the 64 MiB floor, so its 93.4% cannot be claimed. I added **R8** (Rust, large, 104 MiB tracked in one 100 MiB blob) as a fifth repo; it also falls below the floor, for a different reason (see caveats). With R9 and R8 unconfirmed, the partial result stands on exactly 3 repos. The owner may want a larger or different set before line 4 is evaluated.
5. **How is line 4 to be evaluated?** The line is fixed after the S6 workload, which builds and rebuilds in every worktree. The rules for real repos forbid install and build scripts, so I could not run it and **did not change the criterion**: line 4 is NOT EVALUATED, and the tracked-file run is kept as partial evidence only. To evaluate it the owner would have to approve one of: (a) building in disposable copies of the census repos (which build or install steps, and whether scripts are disabled), or (b) an explicit change of the criterion (for example to creation plus edits, or to tracked bytes only). Build output is the same bytes on both arms and lowers the percentage; the break-evens are in the caveats. The real-workflow S6 run is item 6.3.
6. **Line 1, S8.** Recovery is evidenced by the kill-at-every-step and recovery tests of E21 and 1.11 (all pass), not by a new service-kill run of a built daemon. The owner decides if that is enough for "S8 correctness on the creation path".

## Line 2: creation latency (pass line 2)

Source: [`line2/latency_cold.jsonl`](data/g1/line2/latency_cold.jsonl) (one record per cell, 120 cells), rebuilt into [`line2/line2-summary.md`](data/g1/line2/line2-summary.md) by [`line2/line2.py`](data/g1/line2/line2.py) (`python3 -I line2.py latency_cold.jsonl g1`). Harness: [`latency_cold.rs`](../../crates/conformance/tests/latency_cold.rs) (E17, on the E1 harness; reused unchanged). Drive log: [`line2/drive.log`](data/g1/line2/drive.log).

**Method.** "Ready" is the first clean `git status` in the new worktree after a branch-creating `git worktree add` request (plain Git arm) or `CloneBackend::create` (clone arm, no shim, journal on). A pair is four cells (plain or clone, warm or cold), **each on its own fresh isolated `hdiutil` APFS sparse image** (`.metadata_never_index`), **5 pairs**, cell order rotated by pair index (every cell runs at every position). **Warm** is a fixture just built and synced. **Cold** detaches and re-attaches the image at the same mount point before the timed run (median remount 460 ms): the volume's cached pages, vnodes and metadata are dropped. It is "volume-cold", not a full purge: `purge` needs privilege and is a hard stop, so the host's cache of the image file and the system caches (git binary, test binary) stay warm. Calibration of how cold: reading a 2,000 x 2 KiB working tree takes 34 ms warm and 296 ms cold (8.7x); the 160 MiB tree 16 ms warm and 90 ms cold (5.6x) [measured, [`line2/calibration/calibration-summary.txt`](data/g1/line2/calibration/calibration-summary.txt)]. Width 1 is 5 sequential adds on one image (3 at 20,000 files), the cell figure the median of them; width 10 is ten adds at a barrier, the median over the ten agents. **Observer off** (no observer thread runs in this harness): timing and observer-on correctness (line 1) are separate runs. One pair at a time under the shared lock `/tmp/tp-timing.lock` (`lock_wait_s` is 0 in every record: no other holder). The load average was read after taking the lock and the run waits up to 5 minutes for it to fall below 4.

**Load per pair** [measured]: the 1-minute load average before timing was 1.7 to 3.99 (median 3.3) over all 120 cells; **0 of 120 cells were flagged noisy**; 22 cells saw the load rise above 4 during the run, the highest 8.9 (20,000 files, width 10, clone cold, pair 2). At width 10 the burst's own ten Git processes raise the load average, so a load above 4 at the end of a width-10 cell is mostly the cell itself [inferred]; at width 1 the highest was 5.3 (20,000 files, clone warm, pair 2). Per cell and pair values are in the per-pair table of [`line2/line2-summary.md`](data/g1/line2/line2-summary.md) and `load1_*` in the raw records. The machine idled at about 3.2 to 3.6 (the Orchestrator's own processes), which is why every start load sits just under the 4.0 gate.

**Headline** (width 1, 2 KiB files; ms; median of the five pairs' cell medians, [range]; ratio and limit [modeled]):

| Files | Temp | Plain | Clone | Clone / plain | Limit: max(1.5x, +250 ms) | Line 2 | Pairs meeting it | 1.2x met |
|---|---|---|---|---|---|---|---|---|
| 2,000 | warm | 435 [430 to 444] | 1,229 [1,208 to 1,317] | 2.85 [2.78 to 2.99] | 685 | **MISS** | 0 of 5 | 0 of 5 |
| 2,000 | cold | 424 [418 to 428] | 1,215 [1,197 to 1,269] | 2.86 [2.82 to 2.96] | 674 | **MISS** | 0 of 5 | 0 of 5 |
| 20,000 | warm | 3,610 [3,497 to 3,652] | 10,700 [10,621 to 10,943] | 3.03 [2.91 to 3.09] | 5,415 | **MISS** | 0 of 5 | 0 of 5 |
| 20,000 | cold | 3,494 [3,386 to 3,716] | 10,443 [10,295 to 11,421] | 3.02 [2.98 to 3.08] | 5,241 | **MISS** | 0 of 5 | 0 of 5 |

The result is tight (ratio range under 0.2 across pairs) and does not depend on temperature: a cold volume costs both arms about the same at width 1. This reproduces [E1b](evidence/e1b.md) (2.9x at 2,000 files and 3.3x at 20,000 files, 3 pairs, warm) at 5 pairs on the frozen commit: **2.85x and 3.03x**, so E1b's 20,000-file figure was a little high and the 2,000-file one holds. It also agrees with [E17](evidence/e17.md) at the old 5x for the pre-E1b code, which merged since.

**All widths and shapes** are in [`line2/line2-summary.md`](data/g1/line2/line2-summary.md) with per-pair values. Caveats on reading the table in decision 1:

- **Width 10, small files, cold "PASS" is an artefact of the plain arm.** Plain Git is 46% slower cold than warm there (3,760 against 2,571 ms) while the clone arm is not (4,794 cold against 5,021 warm), so the ratio falls. The clone arm is not faster than before; plain Git is slower. E17 saw the same pattern. [measured], reading [inferred].
- **Four plain-Git creations failed, none on the clone arm.** All are `git worktree add` exiting 128 in a cold width-10 cell: the large shape pair 4 (1 of 10), 20,000 files pair 3 (1 of 10) and pair 4 (2 of 10), each recorded with a latency of 85 to 112 ms. They are kept in the data and in those cells' medians. This is the known plain-Git 10-wide `commondir` race, cause found in [`evidence/flakes.md`](evidence/flakes.md) [measured there]; the failures here are [measured], their being the same cause is [inferred]. The clone arm had 0 failed or unclean creations in all 430 of its timed creations [measured]. A failed add is fast and removes load from the others: in 20,000 files, width 10, cold, pair 4, two of plain Git's adds failed and its median fell to 32.1 s (the other pairs 39.6 to 46.9 s), which is the only pair where the clone arm's cold ratio is 1.80 instead of 1.24 to 1.25.
- **Width 10 at 20,000 files** (5 pairs, the clone arm's slowest shape): warm plain 35.9 s [34.2 to 37.5], clone 90.7 s [81.2 to 103.7], **2.57x** [2.17 to 2.76], 0 of 5 pairs meet line 2; cold plain 46.4 s, clone 57.9 s, 1.25x, which meets the pass rule on the medians. Plain Git is again slower cold than warm (46.4 against 35.9 s) and the clone arm is faster cold than warm (57.9 against 90.7 s): the cold "PASS" is again plain Git slowing down, see the first bullet. [measured], ratios [modeled]; [`line2/drive-20000-w10.log`](data/g1/line2/drive-20000-w10.log).

## Line 3: one added worktree on the tracked-only 160 MiB fixture (pass line 3)

Source: [`space/line3.jsonl`](data/g1/space/line3.jsonl), summary [`space/summary.md`](data/g1/space/summary.md). Harness: [`g1_space.rs`](../../crates/conformance/tests/g1_space.rs) (new in this item; `record_g1_line3`), reusing the `LargeAssets` fixture (20 files of 8 MiB, tracked, nothing else), `IsolatedVolume`, the extent accounting of item 0.8 (`physical::cohort`) and the same free-space method as `parity.rs`.

One fresh 1 GiB image per arm per pair, 5 pairs, order alternating (oracle first in pairs 0, 2, 4), one added worktree per arm (a new branch at `main`'s commit). Cost is the image's free-space delta read after `sync` until two consecutive readings agree [measured]:

| | Plain Git | Clone arm |
|---|---|---|
| Cost, every pair | **160.06 MiB** (167,833,600 B) | **0.05 MiB** (57,344 B) |
| Extents of the new worktree's tracked files not shared with the main checkout | 160 MiB | **0 B** (160 MiB shared) |
| `git status` in the new worktree | clean | clean |
| Decision | n/a | `Created` (not delegated) |

The 2 MiB limit is below the 64 MiB noise floor. The floor governs claims of *reclaimed or saved* space after churn; this is a creation cost on a quiet fresh image, identical to the byte in all 10 runs, and the exact extent oracle agrees (0 bytes added), so the floor is not hiding anything here [inferred reading of the rule; stated so the owner can overrule it]. Load at start of each arm: 2.7 to 4.0.

## Line 4: real repositories (pass line 4): NOT EVALUATED; tracked-file partial evidence

Source: [`space/line4.jsonl`](data/g1/space/line4.jsonl) (50 arm runs), [`space/summary.md`](data/g1/space/summary.md) (tables, per pair), rebuilt by [`space/summarize_space.py`](data/g1/space/summarize_space.py). Harness: [`g1_space.rs`](../../crates/conformance/tests/g1_space.rs), `record_g1_line4`.

**Data safety (all held).** The owner's candidate list is outside Git; the map file the harness read lives in a temp directory and is deleted. Originals were **only read** (`git ls-tree`, `git count-objects` for sizes; `git clone --local --no-hardlinks` out of them; the census tool's read-only Git calls with `GIT_OPTIONAL_LOCKS=0`). No worktree, checkout, build, install or edit was made in any original. Everything else happened in a disposable clone inside a fresh isolated image per arm per pair, detached with a plain `hdiutil detach` and deleted. No `.env` or untracked file was copied (a clone carries only tracked files). No build or install script ran. Repositories are **R-numbers with a class label, no names, paths or contents** (same numbers as [E0](evidence/e0.md)); error text is scrubbed of the original path before it is stored, and the raw data was grepped for every name on the owner's list: no hits.

**Set.** The orchestrator's default set (R2, R3, R6, R9) plus **R8** that I added to give a fifth repo with a large tracked tree; stated here because the brief says not to substitute silently. No candidate was skipped as unsafe. The submodule repo R10 is in line 5 only.

**Workload actually run (this is not the fixed S6 workload).** Per arm, per pair: the clone is the main checkout; **10 worktrees** are created one request at a time (S6's width); then in every worktree one tracked text file of 1 KiB to 1 MiB (the same file in both arms) is changed by one byte, same size (even worktrees in place, odd ones by atomic rename, as `traces/build/s06.toml`), and restored with `git checkout --`. **The S6 build and rebuilds, which the fixed line includes, are not part of it** (no build may run in a copy of a private repository); so this measures savings in tracked files, not the line. Free-space delta from just after the clone to the end; extent accounting of the tracked files of the main checkout and all 10 worktrees. 5 pairs per repo, order alternating, observer off, load at start 1.6 to 4.4.

| Repo | Class | Tracked files | Tracked MiB | Plain Git, after edit and restore (MiB) | Clone arm, after edit and restore (MiB) | Less than plain Git | Gap to plain (MiB) | Tracked-only result (not line 4) |
|---|---|---|---|---|---|---|---|---|
| R2 | npm + bun, accumulation | 1,561 | 19.0 | 234.4 | 9.0 | **96.2%** [96.1 to 96.2] | 225.4 | at least 50%, above the floor |
| R3 | npm/pnpm + go | 1,356 | 24.3 | 290.3 | 8.0 | **97.2%** [97.2 to 97.3] | 282.3 | at least 50%, above the floor |
| R6 | pnpm, accumulation | 526 | 48.0 | 495.0 | 3.1 | **99.4%** [99.4 to 99.4] | 491.9 | at least 50%, above the floor |
| R8 | Rust, large | 440 | 104.2 | 59.4 | 2.8 | 95.4% (not claimed) | 56.7 | cannot be confirmed: gap below the 64 MiB floor |
| R9 | Rust, many worktrees | 125 | 1.2 | 16.0 | 1.1 | 93.4% (not claimed) | 14.9 | cannot be confirmed: gap below the 64 MiB floor |

All values [measured], medians of 5 pairs; percentages [modeled]. After creation alone (before the edit and restore) the numbers are within 0.2 MiB of these (per-pair table in [`space/summary.md`](data/g1/space/summary.md)): the one-byte workload adds little because the edited file is small. All 10 worktrees were created and clean (`git status` empty) in every run of both arms. **The fixed line needs at least 3 repos at 50% or more after the S6 workload. On tracked files alone R2, R3 and R6 are 3, with 46 to 49 points of margin each; whether they hold after a build is not measured, so the line is not evaluated.**

Extent accounting of the tracked files after creation (source + 10 worktrees, MiB, median): R2 plain 246.0 distinct, clone 22.4 (all 22.4 shared); R3 307.7 and 28.0; R6 540.5 and 49.1; R8 57.0 and 5.2; R9 16.3 and 1.5. Plain Git shares nothing in any repo. 0 to 55 files per repo could not be mapped by the extent measure (R2 11, R3 55, R8 33, R9 11, R6 0; listed as unmeasurable and counted in no total, never as zero); the free-space delta, which is the ground truth for the line, includes them.

**R8's tracked bytes are mostly one 100 MiB blob that takes almost no physical space**: 109 MB tracked at HEAD, but plain Git's ten worktrees cost only 59 MiB. In the original that file is 100 MiB long with about 72 MiB allocated (147,520 blocks of 512 B); in the git-written copies it is effectively free. Why (a file system effect such as sparse or compressed storage of a zero-like file) I did not establish; I did not read the file [unverified]. That is why R8's gap is small and why it is below the floor.

**Sensitivity to build output [modeled].** Build output adds the same bytes to both arms, so the percentage falls as it grows. With plain Git at P and the clone arm at C (MiB, 10 worktrees), the line holds while build output per worktree stays below (P - 2C) / 10: **R2 about 21.6 MiB, R3 about 27.4 MiB, R6 about 48.9 MiB per worktree**. The synthetic S6 crate's output is about 0.5 MiB per worktree ([1.12](evidence/1.12.md)); a real npm repository's `node_modules` or a large Rust `target/` is far larger than these break-evens, and **was not measured**. So this line says the *tracked* data is shared; it does not say the pilot saves 96% of a real workspace's disk. The 1.12 synthetic run (clone arm 0.35 to 0.47 of plain Git's total with the build) is the only measurement that includes a build, and it is a dependency-free crate.

## Line 5: coverage (no pass line)

Source: [`coverage/census-asis.jsonl`](data/g1/coverage/census-asis.jsonl) (the real eligibility engine on each original, read-only, the user's real Git config and hooks, 10 sampled commits each), [`coverage/census-clone.jsonl`](data/g1/coverage/census-clone.jsonl) (the same on a fresh disposable `git clone --no-checkout --no-hardlinks` in an isolated image, no local config or installed hooks), [`coverage-extra/`](data/g1/coverage-extra/) (the submodule repo R10, and the synthetic LFS, husky and submodule claims), [`space/line4.jsonl`](data/g1/space/line4.jsonl) (what the clone arm decided on real creation requests). The engine is the one in `crates/core/src/clone/eligibility.rs`, with the typed `DelegateReason` of D3c. Tool: [`scripts/census/`](../../scripts/census/) (built from the frozen commit, run by the scripts in [`scripts/`](data/g1/scripts/)).

| Repo | Class | Sampled commits Eligible, as-is | Sampled commits Eligible, clone | Clone-arm creation requests created / delegated | Delegate rate | Reasons |
|---|---|---|---|---|---|---|
| R2 | npm + bun | 10 of 10 | 10 of 10 | 50 / 0 | 0% | none |
| R3 | npm/pnpm + go | 10 of 10 | 10 of 10 | 50 / 0 | 0% | none |
| R6 | pnpm | 10 of 10 | 10 of 10 | 50 / 0 | 0% | none (enabled hooks: `pre-commit`, `prepare-commit-msg`, not `post-checkout`) |
| R8 | Rust, large | 10 of 10 | 10 of 10 | 50 / 0 | 0% | none |
| R9 | Rust, many worktrees | 10 of 10 | 10 of 10 | 50 / 0 | 0% | none |
| R10 | submodules, npm + yarn + rust | 0 of 10 | 0 of 10 | not run | **100%** | `Submodules` 10 of 10 (2 submodules) |

[measured]. **By reason, over the 6 repos:** `Submodules` 10 of 60 sampled commits as-is (the one submodule repo); every other `DelegateReason` 0. Synthetic claims ([`coverage-extra/claims.jsonl`](data/g1/coverage-extra/claims.jsonl), 9 fixtures, all as expected [measured]): Git LFS as installed (filter attribute, hook, pointers) delegates `TransformingAttributes`; an LFS pointer among 100 files still delegates the whole request; an LFS `post-checkout` hook alone delegates `PostCheckoutHook`; husky with `core.hooksPath` and a tracked `post-checkout` delegates `PostCheckoutHook` (the [E26](evidence/e26.md) fix); a smudge filter delegates `TransformingAttributes`; a gitlink delegates `Submodules`; the plain control is Eligible. No repo among the 5 measured ones has a transforming attribute, a submodule, a partial clone or sparse checkout. The reasons the engine can give but this run never saw on a real repo: `StaleFacts`, `FactsUnavailable`, `StartPointMoved`, `NoSource`, `VolumeUnsupported`, `VolumeUnknown`, the flag reasons (the request carried none), `SparseCheckout`, `PartialClone`, `TransformingConfig`, `HooksUnresolved` [measured as absent in these runs].

**Unmanaged [modeled, not measured].** The daemon was not run against these repositories. Under the rules in [`crates/daemon/src/coverage.rs`](../../crates/daemon/src/coverage.rs): the main checkout is always `Unmanaged`; a worktree that predates enrollment in an enabled repository is `Missed`; a worktree created through the shim and finished is `Managed`. Existing linked worktrees (read-only `git worktree list`, [`coverage/census-asis.jsonl`](data/g1/coverage/census-asis.jsonl) `worktrees_extra`): R2 34, R3 2, R6 13, R8 0, R9 24, R10 8. So an enrolled repository today would be Unmanaged 1 of (1 + linked): R2 2.9%, R3 33%, R6 7.1%, R8 100% (the main checkout is the only one), R9 4.0%, R10 11%, and the rest Missed; after ten new worktrees created through the shim, Unmanaged is 1 of (1 + linked + 10) and the new ones are Managed. This is arithmetic on the rule table, not an observation of the daemon.

## Line 6: peak, retained, byte-hours; failed and delegated runs (no pass line)

Per repo and arm, median of 5 pairs (full table in [`space/summary.md`](data/g1/space/summary.md), "Line 6"). **Peak** is the most free space the image gave up at any 250 ms sample during creation and workload; **retained** is the cost after the workload; **byte-hours** is the trapezoid integral of cost over the sampled window, shown as MiB-hours. [measured, sampled; the window is seconds long, so the byte-hours are small and say little about days of retention].

| Repo | Arm | Peak (MiB) | Retained (MiB) | MiB-hours | Window (s) |
|---|---|---|---|---|---|
| R2 | plain / clone | 234.5 / 9.0 | 234.4 / 9.0 | 0.326 / 0.021 | 6 / 13 |
| R3 | plain / clone | 290.5 / 8.1 | 290.3 / 8.0 | 0.374 / 0.017 | 6 / 12 |
| R6 | plain / clone | 495.1 / 3.2 | 495.0 / 3.1 | 0.552 / 0.005 | 5 / 10 |
| R8 | plain / clone | 59.5 / 2.8 | 59.4 / 2.8 | 0.077 / 0.005 | 5 / 11 |
| R9 | plain / clone | 16.1 / 1.1 | 16.0 / 1.1 | 0.007 / 0.001 | 2 / 6 |

Retained equals peak on both arms (nothing is reclaimed in the window, re-share is off). The S6 synthetic run adds the build's own physical numbers in [`build/s6-summary.md`](data/g1/build/s6-summary.md): total free-space delta for 10 worktrees plus the whole S6 workload, plain Git 18.95 / 23.31 / 19.16 MiB and clone arm 6.67 / 11.07 / 6.90 MiB for cache off / copy / clone [measured]. **Failed runs:** four plain-Git creations (line 2, above, all in cold 10-wide cells); no clone-arm creation failed or was unclean in any run (835 clone-arm creations: 430 timed in line 2, 5 on the 160 MiB fixture, 250 on real repos, 150 in S6). **Delegated runs:** none in lines 2 to 4 (every request was created by the clone backend).

## Line 1: correctness on the creation path

All at the frozen commit, observer **on** for correctness, separate from the observer-off timing above.

| Scenario | What ran | Result | Source |
|---|---|---|---|
| S1 manual flow | `s1_manual_flow_equals_plain_git_on_the_clone_arm` (bytes, index, status, diff, exit codes equal plain Git at every step) | pass | [`correctness/rust-tests.log`](data/g1/correctness/rust-tests.log) |
| S2 restore and rewrite | `s2_restore_and_rewrite_equals_plain_git_on_the_clone_arm` (Git-visible equality). **Idle-disk return is reported separately and is not a pass line**: with re-share off, 0% returned in 3 of 3 runs, as expected; see [`evidence/s2-idle-disk.md`](evidence/s2-idle-disk.md). The `#[ignore]`d `s2_disk_returns_toward_baseline_after_idle_reshare` stays ignored | pass (equality); idle-disk as in the evidence file | same; [s2-idle-disk.md](evidence/s2-idle-disk.md) |
| S3 burst creation | 10 worktrees, 2,000 files and tiny, warm, correctness runs, 5 pairs each | 5 of 5 pass per setup. "No half-built tree" stays **Pending until complete** (the observer saw half-built worktrees in every run, 100 and 68 sightings, all flagged `Pending`, 0 unflagged), per the 2026-12-06 relabel | [`swarm/s3.jsonl`](data/g1/swarm/s3.jsonl), [`swarm/s3-summary.md`](data/g1/swarm/s3-summary.md) |
| S4 conflicting edits | 10 worktrees, 5 pairs | 5 of 5 pass; no leak, Git output equal to plain Git | [`swarm/s4-s5.jsonl`](data/g1/swarm/s4-s5.jsonl) |
| S5 parallel writers | 10 worktrees, 5 pairs | 5 of 5 pass; no lost write | same |
| Rival requests | 20 rounds: 8 requests on one branch, 6 on one path | clone arm: exactly one winner each round, every loser a typed error, no problems in 20 of 20. Plain Git: one winner on the branch race in 20 of 20 rounds, **no winner on the path race in 20 of 20 rounds** (1.8r saw 18 of 20) | [`swarm/rivals.jsonl`](data/g1/swarm/rivals.jsonl) |
| S6 build-heavy | 10 worktrees, 3 cache modes x 2 arms x 5 pairs; output equal to the oracle, no stale artifact after edit and rebuild, generated files private, no shared inode | **30 of 30 pass** (dependency-free crate; says nothing about npm) | [`build/s6.jsonl`](data/g1/build/s6.jsonl), [`build/s6-summary.md`](data/g1/build/s6-summary.md) |
| S8 service failure | the whole Rust suites of `treepool-core` (405 pass, 4 ignored) and `treepool-conformance` (all pass), including the E21 and 1.11 tests: `a_process_killed_at_any_step_of_a_hidden_creation_leaves_a_recoverable_state`, `recover_never_calls_a_step_done_without_a_next_intent_complete`, `a_half_written_file_is_never_overwritten_or_guessed_complete`, `disk_full_mid_creation_is_recoverable_and_visible`, `interruption_keeps_user_data_and_leaves_a_recoverable_visible_state` | pass | [`correctness/rust-tests.log`](data/g1/correctness/rust-tests.log) |

The S3 to S5 run also records the burst timing (observer off), which is **not a pass line** and not used above: last agent ready 5,142 ms for the clone arm against 2,595 ms for plain Git (about 2.0x) at 2,000 files, warm; rejected requests 1,236 ms against 108 ms [measured, [`swarm/s3-summary.md`](data/g1/swarm/s3-summary.md)].

## What was not measured, and why

- **A real build on a real repository** (line 4's S6 workload, **so line 4 itself is not evaluated**): not allowed on copies of private repositories (no install or build scripts); `node_modules` and `target/` were never present in the disposable copies. Item 6.3 is the real-workflow pilot.
- **A purge-cold cache**: needs `purge` (privilege, a hard stop). Cold here is a volume remount (see method).
- **A native (non-image) volume.** Every timing and space number is on an `hdiutil` APFS sparse image. `F_FULLFSYNC` there goes through the image's backing file. Whether a native volume is cheaper or costlier is [unverified].
- **The daemon's coverage report on real repositories** (line 5 Unmanaged is modeled) and a service-kill run of a built daemon (S8 is by test).
- **200,000 files, 50 and 200 worktrees, the scale ladder** (E6, 6.4), E15 indexer load, E1's phase profile, E6-lite's slope, E24: not re-run; they are on the frozen commit's predecessors and linked as evidence ([E1](evidence/e1.md), [E1b](evidence/e1b.md), [E15](evidence/e15.md), [E6-lite](evidence/e6-lite.md), [E17](evidence/e17.md), [E24](evidence/e24.md)); none is a Gate 1 pass line.
- **The final census list** is the owner's; the partial line 4 evidence uses the orchestrator's default set plus R8.
- **re-share**: off throughout (D8). Nothing here says anything about it.

## Host, setup and discipline

- Host: Apple M1 Max, 10 cores, 64 GiB, macOS 26.6.2 (25G83), Apple Git 2.50.1, rustc 1.97.1, `cargo test --release` ([`host.txt`](data/g1/host.txt), [`line2/host.json`](data/g1/line2/host.json), [`space/host.jsonl`](data/g1/space/host.jsonl)). Release binaries built from the frozen commit in the session's own worktree; main moved on later and was ignored.
- **Stale images first.** Before any measurement, `hdiutil info` showed 5 attached images left by earlier runs, all with the owning process gone and all under the system temp dir with `tp-img-` or `treepool-volume-` in the path; all 5 were detached with a plain `hdiutil detach` (no `-force`), none refused; **5 before, 0 after** ([`host.txt`](data/g1/host.txt)). No image that is not ours was touched. At the end of the run `hdiutil info` and `ps` are clean (see the last section).
- Isolation: one fresh isolated image per arm per pair, `.metadata_never_index`, detached by the harness; no `sudo`, no install, no global or system Git config, no launchd item, no burners; the shared timing lock held for every timed pair; the machine was otherwise idle (Orchestrator sessions only, no `cargo`, `rustc` or test process of another worker). No other worker was running during the measurements to my knowledge; the load average idled at about 3.2 to 3.6 because of the Orchestrator's own processes, just under the 4.0 gate.
- Reuse: the line 2 harness is `latency_cold.rs` unchanged; lines 3 and 4 use the new [`g1_space.rs`](../../crates/conformance/tests/g1_space.rs) (9 default tests: noise-floor rule, reduction, path scrubbing, edit-file choice, byte-hours, volume sizing, map parsing; all pass in the Rust run above); lines 1 and 6 use the 1.8r and 1.12 harnesses unchanged. No frozen file (`backend.rs`, `types.rs`, `api/*`), nor `crates/core/src/clone`, `git`, `crates/git-shim` or `crates/conformance/src` was touched. No defect was found in those paths.
- Flaky harness: none of the measurement runs needed a rerun; no pair was dropped or softened. The four plain-Git failures are kept. **CI on this PR failed on `a_small_run_finds_both_burst_windows`** (`crates/conformance/tests/indexer.rs:1174`, E15's file: the baseline window of 400 ms, sampled every 100 ms, held fewer than 2 readings) **in 2 of 4 completed runs** (run 1 failed, its rerun passed, the next head failed, the head after that passed), always in the debug build on the CI runner, with no change to that file or to anything it uses. Locally, in a debug build on an idle host, it passed 8 of 8 [measured by me, not committed]. main's own CI was green at the frozen commit. This is a load-sensitive assertion on how many sampler readings fit in a short window [inferred, not shown]. It is recorded here as a **tracked item** for the orchestrator and is **not fixed in this PR**: the file is outside this item's owned paths, and the charter forbids weakening a test. [worker-reported from the CI logs].

## Caveats, in one place

1. Line 2 is judged here on the small-file shape at width 1; the owner decides (decision 1).
2. Line 4 is **not evaluated**: the fixed workload includes builds that were not run. Tracked-file savings on 3 repos are partial evidence only (decisions 4 and 5).
3. R8 and R9 are below the noise floor and cannot be claimed; R8 has a 100 MiB blob that costs almost no physical space for a reason not established.
4. Cold is volume-cold, not purge-cold. Timing is on an image volume, not a native one.
5. The width-10 small-file cold "PASS" comes from plain Git being slower cold, not from the clone arm being faster.
6. Unmanaged rates are modeled from the daemon's rules.
7. Load idled just under the 4.0 gate throughout; 0 cells were flagged noisy, but the load average is a one-minute smoothing and does not show short bursts.
