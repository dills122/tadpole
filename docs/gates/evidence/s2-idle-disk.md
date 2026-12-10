# 1.7b: S2 idle-disk return at 10 worktrees

2026-12-06 · worker for backlog v2 item 1.7b · reported separately from Gate 1 (owner decision 2 of 2026-12-06 [S87]: Gate 1 is creation-only with re-share off; S2's idle-disk return is reported separately). Code: [`crates/conformance/tests/s2_idle_disk.rs`](../../../crates/conformance/tests/s2_idle_disk.rs). Raw data: [`docs/gates/data/s2-idle-disk/`](../data/s2-idle-disk/). Synthetic files only; no private repository was touched.

> **Harness archived 2026-12-09.** The `s2_idle_disk` suite and the re-share engine it exercised were removed; they are kept at the tag `archive/reshare-lane-2026-12-09` ([archived](../../archived/core-retirements-2026-12-09.md)). The numbers and raw data are unchanged.

**No pass line is implied by anything in this file.** The use case ("Disk returns toward baseline after idle", `docs/use-cases.md` S2) is reported as measured.

## Result in one paragraph

With re-share **off** (the product as shipped), 10 clone worktrees each rewrote and restored four 8 MiB files (S2). The work added 320 MiB (335,544,320 B) of physical disk. After the idle period **none of it came back**: 0% returned, in all 3 runs, by both the free space of the image and the 0.8 physical measure [measured]. That is the expected result. Two clearly labelled **experiments** then turned re-share on. With the lenient test policy, and with the strict default policy, re-share also returned **0%**: it skipped all 40 rewritten files as `IdleUnknown`, in all 3 runs each [measured], because the idle detector answered `Unknown(Permission)` for every worktree. On this host the two processes that libproc refuses to describe share the user's real uid, which the lenient policy does not ignore [measured, see below]. A third experiment, an upper bound that **overrides the idle gate to "always idle"** on disposable data, re-shared all 40 files and returned **100%** (the disk ended 0 to 4,096 B from baseline) in 3 of 3 runs, with every file byte-equal to plain Git's and every Git status clean [measured]. So the engine can return the disk when the gate says yes; on this host the gate does not say yes. None of the experiments is a product claim: re-share stays off until E4 and E5 resolve.

## Setup [measured, [`host.json`](../data/README.md)]

| | |
|---|---|
| Host | Apple M1 Max, 10 cores, 64 GiB, macOS 26.6.2 (25G83), Git 2.50.1 (Apple Git-155), rustc 1.97.1 |
| Build | `cargo test` debug profile (affects only the re-share wall times, which are not claims) |
| Volume | a fresh `hdiutil` APFS image of 1,536 MiB per run (one per arm per rep, detached afterwards), via `IsolatedVolume` |
| Fixture | `LargeAssets`, standard scale: 20 incompressible files of 8 MiB (160 MiB) in the main checkout |
| Worktrees | 10, created by `CloneBackend::create` (clone arm, one `clonefile` per file), each on a new branch at `main`'s commit |
| S2 work, per worktree | for `assets/a00.bin` to `a03.bin`: write 8 MiB of new bytes to a temp file, rename it over the file, then `git restore` the file. Git writes its own bytes into a fresh private file, so after the work each worktree holds 4 x 8 MiB private files whose content equals the base. 10 x 4 x 8 MiB = **320 MiB** expected |
| Idle | 6 s of no activity after the last write (the engine's 5 s settle plus a margin), identical in every arm. Nothing runs in the idle period, so a longer idle changes nothing in the re-share-off arm |
| Re-share ON, lenient | `lenient_idle()` (`IdlePolicy::IgnoreUnreadableOtherUid`) and `ReshareConfig { ignore_unreadable: true }`, settle 5 s, grace 2 s. Every tracked regular file of every worktree is offered (220 candidates), one `reshare_many` batch per worktree |
| Re-share ON, strict | the product defaults: strict idle detector, `ignore_unreadable: false`. Same offering |
| Re-share ON, idle gate overridden | the idle detector replaced by "always `Yes`", open-file scan lenient. **An upper bound on disposable data, not a product path**: it bypasses the safety gate the other arms keep |
| Measures | (a) free bytes of the image (`statfs`), (b) the 0.8 physical measure `physical::cohort` over the main checkout plus the 10 worktrees: bytes the worktrees add over the main checkout (`distinct_all - distinct_main`), (c) after the last step, per worktree, `git status --porcelain` is empty and the four rewritten files equal main's bytes |
| Baseline | the point right after the 10th creation, before any S2 work (the definition the `parity.rs` case uses) |
| Runs | 3 repetitions of each of the four arms; every run has its own fresh image and fixture; the arm order alternates by repetition (`order` field in each record). The override arm was recorded in a second invocation (3 repetitions of that arm alone), appended to the same file |
| Reference line | fixed in the test before any run: within 2 MiB per worktree of the baseline after idle (20 MiB for 10 worktrees). It is the `#[ignore]`d `parity.rs` target (2 MiB, one worktree) carried per worktree. A miss is a result, not a failure |

## Results [measured]

All values are bytes the disk stays above the baseline after the last step; "returned" is the share of the 320 MiB of work given back. Free space and the physical measure agree to the block in every run, except the 4,096 B jitter noted below. Full per-step records (baseline, after work, after idle, after re-share) are in [`runs.jsonl`](../data/README.md); [`summary.md`](../data/s2-idle-disk/summary.md) is generated from it by [`summarize.py`](../data/s2-idle-disk/summarize.py).

| Arm | Runs | Work grew the disk | Above baseline after the last step | Returned | Files re-shared / offered | Skips | Reference line (20 MiB) |
|---|---|---|---|---|---|---|---|
| **Re-share off** (product as shipped) | 3 | 320.0 MiB (335,544,320 B) in each | 335,544,320 B (320.0 MiB) in each | **0.0%** | none called | none | **miss** |
| Experiment: re-share ON, lenient policy | 3 | 335,540,224 to 335,544,320 B | 335,540,224 to 335,544,320 B | **0.0%** | 0 / 220 in each | 40 `IdleUnknown`, 180 `AlreadyShared` in each | **miss** |
| Experiment: re-share ON, strict (default) policy | 3 | 335,540,224 B in each | 335,540,224 B in each | **0.0%** | 0 / 220 in each | 40 `IdleUnknown`, 180 `AlreadyShared` in each | **miss** |
| Experiment, upper bound: idle gate overridden to `Yes` | 3 | 335,540,224 to 335,544,320 B | 0, -4,096, 0 B | **100.0%** (within one 4 KiB block) | 40 / 220 in each (335,544,320 B shared) | 180 `AlreadyShared` (the files S2 never touched) | **met** |

- The 180 `AlreadyShared` files are the 18 untouched files of each worktree, still clones of the base. The 40 other files are the rewritten ones.
- Physical measure, every arm and run: the worktrees added 40,960 B over the main checkout at baseline (Git's own metadata files), 335,585,280 B after work (+335,544,320 B, exactly 320 MiB), unchanged after idle, and unchanged after re-share in the lenient and strict arms. In the override arm it fell back to 40,960 B.
- Free-space jitter: three lenient and strict runs report 335,540,224 B (4,096 B less than the physical figure), and one override run ended 4,096 B **below** baseline. One APFS block of metadata, in both directions. It does not change any reading.
- Data safety: in all 12 runs, after the last step every worktree's `git status --porcelain` was empty and every rewritten file equalled main's bytes (`damaged_files` is empty in every record). In the override arm this holds after 120 swaps.
- The unmeasurable-file count of the physical measure was 1 in every snapshot (a constant, not growing; it is the same in every arm, so it does not affect any comparison). It is left out of all byte totals, as the 0.8 measure does.

### Why the lenient and strict experiments returned nothing [measured, one cause inferred]

Before each re-share the recorder asks the idle detector about every worktree under the arm's policy ([`idle_probe_before_reshare`](../data/README.md)). It answered `Unknown(Permission)` for **all 10 worktrees in all 6 runs**, strict and lenient alike, so the engine skipped every candidate that needed the gate as `IdleUnknown`: "Unknown is never read as Yes", as designed.

Why the lenient policy did not help here: [`libproc-refusals.py`](../data/s2-idle-disk/libproc-refusals.py) makes the same libproc query as the idle detector for every process, run once at 19:36 (America/Toronto) on the recording host. Of 964 processes, 723 were readable, 240 were refused (EPERM/EACCES) and 1 had exited. 238 of the refused ones share no uid with this user (other users and root; the lenient policy ignores those). **Two refused processes have a real uid equal to this user's** ([raw](../data/README.md)). The lenient policy ignores a refusal only when owner, real and saved uids all differ from the caller's, so these two still give `Unknown`. That matches the detector's answer, but the recorder does not log which process causes it, so the match is [inferred]; the host's process table also changes from minute to minute, so another host or another hour may differ. This is a property of the host, not of the engine: the override arm below shows the engine itself works.

### Upper bound: the idle gate overridden [measured]

This arm exists only to tell "the engine cannot return disk" apart from "the gate refuses". With the gate forced open on files nobody is writing, the engine swapped all 40 rewritten files in each worktree back to clones: 335,544,320 B reported shared, disk back to baseline, files intact. Re-share wall time for the 10 batches was 70.2 to 70.8 s (three runs) in a debug build on a shared host (load 4.8 to 7.2 around these runs) [measured, noisy, **not** a performance claim; most of it is the per-batch 2 s grace and the process-table scan]. Do not read this arm as "re-share works": it shows what the engine returns when the gate is bypassed, which the product must never do.

## Load rule

Shared host. Before the re-share step of each re-share arm (the only timed measurement) the recorder waited up to 5 minutes for the 1-minute load average to fall below 4 and recorded whether it did (`load_settled_below_4`); the start and end loads are in every record. The off arm has no timed step (its numbers are bytes), so it is not waited for; its flag only says whether the load was below 4 when its idle period began. Outcome: the load did settle before the re-share step in 8 of 9 re-share-arm runs (the exception: strict, rep 2, 3.78 at the start, 12.34 at the end). **That run is marked noisy and kept** (its byte results equal the other strict runs). The off arm started at a load of 4.08 and 4.33 in reps 0 and 1 (marked noisy, kept). The byte results do not depend on load: they are identical across all loads seen (3.7 to 12.3), and the only load-sensitive value, the re-share wall time, is not cited as a claim.

## What was not measured, and limits

- **One fixture shape**: 8 MiB incompressible files, 4 rewritten per worktree, 10 worktrees. No small-file or build-output case, no 25 or 50 worktrees.
- **Re-share is dormant**, so this is not a measurement of the product. The re-share-off result is what the shipped product does today; the experiments are what it might do once enabled.
- **No sleeping process or editor was holding a file**: the worktrees were quiet. Whether the open-file scan would flag a real agent session (the E4 and E5 questions) is not measured here.
- **Free space after idle with no re-share was only read at the end of a 6 s idle period.** APFS gives nothing back by itself (no purgeable data is involved), and the physical measure agrees, but a multi-hour idle was not run.
- **Debug build**, so re-share timings are indicative only.
- **Cause of `Unknown(Permission)` is [inferred]** from a process-table snapshot (see above).
- The upper-bound arm bypasses the idle gate; whether the gate can be satisfied on a real developer machine (for example by the lenient policy plus handling processes that share the real uid) is a question for E4 and E5, not answered here.
- `parity.rs` still has the S2 case `#[ignore]`d. Its reason text ("needs re-share (item 1.10, not merged)") is **stale**: 1.10 is merged but dormant, and the case would still fail on this host for the reasons above (the same `Unknown(Permission)`). Item 1.7b did not touch that file (it is outside its Owns). Whoever next owns `parity.rs` should update the reason, for example "re-share merged dormant (1.10); idle detector answers Unknown here; see docs/gates/evidence/s2-idle-disk.md".

## Tests

All in [`s2_idle_disk.rs`](../../../crates/conformance/tests/s2_idle_disk.rs), written before the scenario existed (they failed on an `unimplemented!` stub first).

| Test | What it shows |
|---|---|
| `off_arm_measures_the_work_and_nothing_returns_by_itself` | 2 worktrees: the rewrites show as at least 90% of their bytes in both measures (the measure works), and with re-share off the physical measure after idle equals the measure after work. No assertion that the disk "should" or "should not" return beyond that |
| `lenient_experiment_reports_its_outcomes_and_keeps_every_file_intact` | every candidate is accounted for (shared + skipped + failed), no file damaged. The number shared is the result, never asserted |
| `idle_gate_override_is_labelled_and_keeps_every_file_intact` | same accounting and safety for the upper-bound arm, and the record carries its label |
| `the_recorded_json_labels_the_arm_and_never_claims_a_pass` | the record names the arm, carries the 20 MiB line as a number, and has no `pass` field |
| `record_s2_idle_disk` (`#[ignore]`, slow, needs `hdiutil`) | the recorder: writes [`runs.jsonl`](../data/README.md) and `host.json` into `TREEPOOL_S2_OUT`; `TREEPOOL_S2_REPS` (default 3) and `TREEPOOL_S2_ARMS` (comma list of arm labels) select the runs |

Reproduce: `TREEPOOL_S2_OUT=$PWD/docs/gates/data/s2-idle-disk cargo test -p treepool-conformance --test s2_idle_disk record_s2_idle_disk -- --ignored --nocapture` (appends to `runs.jsonl`; start from an empty directory). `python3 -I docs/gates/data/s2-idle-disk/summarize.py docs/gates/data/s2-idle-disk/runs.jsonl` regenerates the table. The always-on tests skip loudly when `hdiutil` cannot make an image (and fail with `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1`).

## Done check

Both results with raw data: re-share off (0% returned, 3 runs) and the labelled experiments (lenient and strict 0%; idle-gate-overridden 100%), all in [`runs.jsonl`](../data/README.md). No pass line is implied. The `parity.rs` assertion stays ignored.
