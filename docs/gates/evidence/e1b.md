# E1b · Faster clone-arm creation: what was done, what it bought, what is left

2026-12-07 · backlog v2 item E1b (from [E1](e1.md)'s change list) · code: PR #88 (`perf(clone): E1b directory-move publish …`) · harness [`crates/conformance/tests/latency.rs`](../../../crates/conformance/tests/latency.rs) · raw data [`docs/gates/data/e1b/`](../data/e1b/)

Labels follow the [charter](../../swarm-charter.md) section 7: a number read from the committed raw data is [measured]; a ratio or projection computed from them is [modeled]; a reading I did not test is [inferred] or [unverified]. **These are not the Gate 1 numbers.** Gate 1 line 2 comes from G1 (at least 5 pairs, warm and cold, after the code freeze). Earlier measurements ([E1](e1.md)) are preserved, not edited.

## What this says

1. **Gate 1 line 2 is not met, at either size, by the code that merged.** On 2 KiB files, width 1, warm, load below 4 at the start of every pair that is quoted: clone over plain Git is **2.9×** at 2,000 files (clone 1,259 ms against plain 432 ms; limit max(1.5 × plain, plain + 250 ms) is about 680 ms) and **3.3× at 20,000 files** (12,374 ms against 3,702 ms; limit about 5,550 ms) [measured, medians of 3 pairs]. E1's figures for the same shapes were 5.1 to 5.7×. Against the baseline: at 20,000 files the same-day re-run of the old code took 19,889 ms and the new code 12,374 ms (38% less); at 2,000 files E1's baseline was 2,803 ms and the new code is 1,259 ms (55% less, but on different days; E1b's own 2,000-file baseline re-run was on a loaded host and is not usable) [modeled from measured medians].
2. **Almost all the gain is one change: publication by whole-directory move.** It removed the per-file hard link and the unlink pass over the staging tree (E1 profile: 820 ms at 2,000 files and 7.6 s at 20,000). Everything else together is a smaller gain (table below).
3. **Stat trust was built, measured, and removed.** It is the one change that paid at 20,000 files (clone 8.5 s, 2.1 to 2.3× plain, in two independent runs), and it is not sound: a source index stat proves what Git *added*, not that the file equals the blob when add-time normalization applied (a CRLF file under `text eol=lf`). Codex found it in review of PR #88 (P1), I reproduced it with a failing test, and removed it. **What dropping it costs [measured]: about 4 s at 20,000 files (8.5 s with it, 12.4 s without; 10.2 s in the single quietest pair of the run without it), and nothing at 2,000 files** (1,291 ms with, 1,259 ms without), because the read the trusted clone skips is done by Git's `update-index --refresh` instead (refresh rose from about 130 ms to about 390 ms at 2,000 files in the profile).
4. **The remaining 2,000-file gap is fixed cost, not per-file cost** (section "What is left"). **The remaining 20,000-file gap (12.4 s against 5.6 s) is per-file: reading and hashing every cloned file once for verification, and again in Git's refresh.**
5. **I did not touch the journal's syncs.** E21's test `every_creation_entry_record_and_marker_is_synced` pins "every entry is on disk when `append` returns"; removing the `Done` syncs would be recoverable but weakens that stated guarantee. No `F_FULLFSYNC` call was removed. About 6 of 20 calls (about 66 ms at about 11 ms each, [modeled]) were the available saving.

## What changed (all in PR #88)

| # | Change | Where | Outcome |
|---|---|---|---|
| 1 | **Publish by directory move.** Verified staged files move into the worktree with `renameatx_np(RENAME_EXCL)`, a whole directory per call, instead of one hard link per file plus removal of the staging tree. A directory moves whole only if reading it shows **exactly** the verified entries (allowlist); otherwise the per-entry path moves only verified names. A taken name is never replaced; a file or symlink where a directory is needed is skipped, never followed | `publish.rs`, `backend.rs` | kept, the big win |
| 2 | **Kept directory descriptors** across the files of one directory (`DirWalk`), still `openat(O_NOFOLLOW \| O_DIRECTORY)` from the parent | `primitive.rs`, `backend.rs` | kept, small |
| 3 | **Stat trust** (Git's rule: entry names the blob, mode matches, not racily clean, stat equal, re-checked after the clone) | was `trust.rs`, `primitive.rs` | **removed after review**, see above |
| 4 | **Fewer processes and waits:** `repo_paths` in one `rev-parse` (fallback to the old five-process route on anything odd); Git children waited on without a 2 ms poll when there is no cancel token | `git/rev.rs`, `backend.rs` | kept; processes per creation 24 → 16 [measured, profile] |
| 5 | Fewer durable journal appends | none | **not done**, see item 5 above |

**Deviation from the ask (change 1).** I did not clone straight into the final worktree path. Verification (hash, then E23's metadata check) and the removal of a clone that fails it need a name nobody else can reach. In place, a crash or an early editor's write between the clone and its verification would leave, or delete, bytes that look like the user's own, and recovery cannot tell them apart. Private staging stays; what went is the per-file link and the cleanup pass, which is where the time was. The E20 early-writer rule, the occupied-destination preservation failure and the case and Unicode collision handling are unchanged and their tests are unchanged and green.

## Correctness and review

- Existing tests unchanged and green locally (200 targeted tests, niced; CI runs the rest): E20 early writer and occupied destination, E21 kill-at-every-step, E23 metadata parity, 1.11 recovery, case and Unicode collisions, parity.
- New tests: whole-directory move and its refusals (taken file or directory never replaced; file or symlink for a directory skipped without escape; a leftover or empty directory beside verified entries never moves whole); kept walks (including a directory swapped for a symlink after the walk holds it); backend regressions that were **red first**: a clean aged source with a CRLF file under `text eol=lf` must give the committed LF bytes (red on the head that had stat trust: CRLF bytes), and a rejected clone that cannot be removed (`chflags uchg` on a dirty same-size source file) must never reach the worktree (red with the allowlist check disabled: dirty bytes published). Also green: a dirty aged source (new content, same size with mtime restored, deleted, mode changed) never leaks; a source-side clean filter is seen by eligibility and delegated.
- Review findings on #88 and their fixes: **P1** stat trust accepts a normalized source (trust removed, size lookup and hashing restored); **P2** a rejected clone whose removal fails rides along with a whole-directory move (allowlist: a directory moves whole only if it holds exactly the verified entries).

## Setup

| Item | Value |
|---|---|
| Host | Apple M1 Max, 10 cores, 64 GiB, macOS 26.6.2 (25G83), Apple Git 2.50.1, rustc 1.97.1 [measured], [`host.json`](../data/e1b/host.json) |
| Build | `cargo test --release`; each variant is its own binary, built from the stated commit state |
| Images, arms, request, fixtures | As [E1](e1.md): a fresh APFS sparse image per arm per pair, `plain` = `git worktree add -b`, `clone` = `CloneBackend::create_view`, branch-creating add, "ready" = first clean `git status`, 2 KiB files in 20 directories. Warm only |
| Width and pairs | Width 1 only. 2,000 files: 5 sequential adds per arm, 3 pairs. 20,000 files: 3 sequential adds per arm, 3 pairs (E1: 3). Arm order rotated by pair. **Gate 1 needs 5 pairs; G1 runs them** |
| Load rule and timing lock | Load 1-minute average read after taking the shared lock `/tmp/tp-timing.lock` (one pair at a time, orchestrator rule 2026-12-07), waited up to 5 minutes for below 4, recorded at pair start, before and after each arm. `noisy` = did not settle. `lock_wait_s` is in every record. The harness change that takes the lock (`TimingLock` in `latency.rs`) is in PR #88 |
| Raw data | [`latency.jsonl`](../data/e1b/latency.jsonl) (one record per arm per pair; set names below), [`profile.jsonl`](../data/e1b/profile.jsonl), [`drive.log`](../data/e1b/drive.log) (the harness's one-line-per-arm output, in run order), [`summarize.py`](../data/e1b/summarize.py) (`python3 -I summarize.py latency.jsonl` prints the per-pair figures quoted below) |

Variant binaries (set name in `latency.jsonl`): `base` = main before E1b (f00b735 plus the lock in the harness); `b1` = change 1 only (kept walks disabled, trust off); `b2` = changes 1 and 2; `b3` = changes 1 to 3 (trust on, before change 4); `final` and `final_trust` = changes 1 to 4 **with** stat trust (the build that was reviewed and rejected); `final2` = what merged (changes 1, 2 and 4, no trust, before the P2 fix, which adds one `readdir` pass over staging and is [inferred] to cost milliseconds). Runs of `b1` and the first two pairs of `base` and `b2` were on a loaded host and are flagged; they are kept.

## Latency, step by step: 2,000 × 2 KiB, width 1

Median of the per-pair medians, ms; "ratio" is clone over plain within the pair [modeled]; "line 2" is Gate 1's rule evaluated per pair on the pair's own plain figure. Source: `latency.jsonl`.

| Variant | Clone (per-pair medians) | Plain | Ratio per pair | Line 2 | Quiet pairs (start load below 4) |
|---|---|---|---|---|---|
| `base` (E1b's own re-run of the baseline) | 5,327 / 2,365 / 6,182 | 668 / 445 / 449 | 7.97 / 5.31 / 13.78 | 0 of 3 | 1 of 3; **the other two ran at load 12 to 15 and the third arm's load rose to 15 mid-run: not usable**. E1's own, cleaner baseline is 2,803 ms and 5.65× ([E1](e1.md)) |
| `b1`: + directory-move publish | 2,125 / 11,272 / 9,558 | 636 / 1,560 / 1,643 | 3.34 / 7.23 / 5.82 | 0 of 3 | 0 of 3 (load 6 to 25). Only pair 0 is indicative: 3.3× |
| `b2`: + kept descriptors | 1,765 / 1,701 / 1,552 | 513 / 525 / 507 | 3.44 / 3.24 / 3.06 | 0 of 3 | 2 of 3 |
| `b3`: + stat trust | 1,583 / 1,583 / 1,590 | 494 / 514 / 516 | 3.20 / 3.08 / 3.08 | 0 of 3 | 3 of 3 |
| `final`: + fewer processes, trust still on | 1,310 / 1,291 / 1,268 | 503 / 501 / 562 | 2.61 / 2.58 / 2.25 | 0 of 3 | 3 of 3 |
| **`final2`: what merged (no trust)** | **1,210 / 1,351 / 1,259** | 420 / 432 / 441 | **2.88 / 3.13 / 2.85** | 0 of 3 | 3 of 3 |

Reading it [inferred, from differences between variants measured at different times]: change 1 takes about 5.3 to about 3.3×; change 2 about 0.1×; trust about 0.1× at this size; the process and wait cuts about 0.5×. The `final2` pair 1 clone arm had a mid-run load rise (7 at the end of the arm).

## Latency, step by step: 20,000 × 2 KiB, width 1

Same method, 3 sequential adds per arm, 3 pairs. All pairs settled below load 4 at the start; `final2` pair 1 had its load rise to 8 to 10 during the arms.

| Variant | Clone (per-pair medians) | Plain | Ratio per pair | Line 2 (limit about 5,400 to 5,700) |
|---|---|---|---|---|
| `base` | 19,889 / 19,844 / 20,932 | 3,558 / 3,576 / 3,580 | 5.59 / 5.55 / 5.85 | 0 of 3 |
| **`final2` (what merged)** | **12,374 / 12,925 / 10,214** | 3,785 / 3,616 / 3,702 | **3.27 / 3.57 / 2.76** | 0 of 3 |
| `final`, trust on (rejected) | 8,554 / 8,532 / 9,085 | 3,985 / 4,067 / 4,032 | 2.15 / 2.10 / 2.25 | 0 of 3 |
| `final_trust`, trust on, repeat | 8,416 / 7,941 / 8,035 | 3,631 / 3,707 / 3,562 | 2.32 / 2.14 / 2.26 | 0 of 3 |

The two trust-on runs were made hours apart and agree (2.1 to 2.3×). **Dropping trust costs 2.9 to 4.0 s at 20,000 files [measured] and nothing at 2,000.** No variant meets line 2 at 20,000 files; the best (trust on) is 2.1 to 2.3×, and it is not a safe design.

## What is left

**2,000 files (limit about 670 ms; `final2` 1,259 ms; gap about 590 ms).** From the one phase profile I have, of the build with trust ([`profile.jsonl`](../data/e1b/profile.jsonl); 3 unwrapped and 3 Git-stamped runs, width 1, load 7 to 10 at the start of every run, **all flagged noisy**), unwrapped medians, ms: before registration 225, register 69, register to stage 13, **stage 614**, stage to publish 35, publish 23, publish to fill 11, fill 74, fill to refresh 12, **refresh 392**, refresh to finish 16, finish 48, return 11, total 1,565. 16 Git processes (E1: 24). `F_FULLFSYNC`: 20 calls, 252 to 315 ms [measured]. E1's numbers for the same rows were 310, 57, 912 (stage), 820 (publish), 69, 131 (refresh), 31, 36 with a total of 2,464.

The **fixed costs** (everything except stage and refresh) are about 540 ms here; with Git's refresh at its untrusted 130 ms they are about 670 ms [modeled]: **already equal to the whole line-2 limit before a single file is cloned.** Plain Git's entire creation at this size is 420 to 510 ms. So at 2,000 small files line 2 is unreachable with a design that runs about 16 Git processes and journals every step, whatever is done per file. Where the fixed 540 ms sits: the 16 Git processes (about 180 ms in the Git-stamped runs before registration and about 64 to 70 ms in register and in fill each), the journal's 20 syncs (about 250 ms, partly overlapping those intervals), `finish` (48 ms: marker write and sync, record removal).

**20,000 files (limit about 5,600 ms; `final2` 12,374 ms; gap about 6.8 s).** Per file, not fixed: a verified clone reads and hashes every cloned file once (E1's `sample`: `read` 44% of the stage, `openat` 28%, `fclonefileat` 21%; SHA-1 under 1%), and Git's refresh reads it again. [inferred, not tested]: the first read of a freshly cloned file is much slower than a read of its warm source (E1's shadow: 0.029 ms per file for open and read of the source against 0.38 to 0.61 ms for the verified clone), so the verification read dominates; on a native volume it may be cheaper [unverified]. I did not take a new `sample` at 20,000 files with the merged code.

## Options and open questions

1. **A sound version of stat trust is the one change left that is worth measuring.** It would need all of: the real blob size from Git for every file (the `cat-file --batch-check` run, which `final` skipped), equal to the index entry's size; no `filter.*` in the effective config; and `git check-attr filter ident working-tree-encoding` unspecified for every path in the **source** worktree. The first two catch a CRLF or ident change (those change the size) and the filters; the last closes the encodings. That is two more Git processes. [modeled] The saving is at most the 2.9 to 4.0 s measured above; the extra cost at 20,000 files is the batch-check (E1: 958 ms) and a check-attr over 20,000 paths (not measured); the net at 2,000 files is about zero or negative. It would not clear line 2 at 20,000 files either (8.4 s with trust is still above the 5.6 s limit), so it is a speed-up, not a gate fix. Not proposed for MVP unless the owner wants the 20,000-file number lower.
2. **The E1 open questions stand and are now sharper:** which fixture defines line 2, and whether the clone arm is accepted below it. With the code as merged, a 20,000-file worktree takes 2.8 to 3.6 times plain Git's time and about 6.8 s longer than line 2 allows; a 2,000-file worktree takes 2.9 times and about 0.6 s longer. The disk saving is unchanged.
3. **Larger structural levers, not done and not scoped:** the 16 Git processes (a long-lived helper process instead of one per question would remove most of the fixed cost); a creation that writes the index itself (frozen out: "we never write the index ourselves"); one journal sync per step instead of two (needs E21's owner).

## Noise and what is not established

- Load at the start of each quoted pair was 3.3 to 4.0 (`load1_pair_start` in `latency.jsonl`); it rose during some arms (marked above). The `base`, `b1` and `b2` pair-0/1 runs at 2,000 files were on a loaded host (load 5 to 25, `noisy: true`) and are kept, not repaired. **Three pairs, not five.** Warm cache only (the cold arm is E17's). Width 1 only (width 10 was not re-measured; E1's 6.7× and 11.8× at width 10 have not been re-checked against this code).
- The phase profile is of the build with trust and at load 7 to 10 (flagged); there is no profile of the merged build. Stage and refresh trade a read between them, so the profile's stage and refresh rows are not those of the merged build (stage higher, refresh lower, the sum about the same).
- Timing numbers here are from a shared host; ratios inside one pair are the stable quantity, not milliseconds.
- `final2` was measured before the P2 fix (an extra `readdir` over staging before each whole-directory move); [inferred] a millisecond-scale cost, not measured.
- No private repository was used; every fixture is generated. No `sudo`, no installs.

## What I did not do

- No journal sync was removed (E21).
- No clone straight into the final path (reason above).
- No width-10 re-measurement, no cold run, no 200,000-file run, no `sample` of the merged code.
