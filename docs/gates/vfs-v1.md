# V.1 results: NFS loopback, 10 worktrees (aborted, partial run)

Date: 2026-12-06. Backlog item V.1. Targets and protocol: [vfs-v1-targets.md](vfs-v1-targets.md), fixed before the run and **not changed**. Mechanism: [vfs-mounts.md](vfs-mounts.md). Raw data: [full run](../../vfs/results/v1-20261206-124851.jsonl), [setup](../../vfs/results/v1-20261206-124851.setup.json), [first probe](../../vfs/results/v1-20261206-124537-probe.jsonl).

**Verdict.** This run is **not a valid measurement of NFS loopback**. The owner stopped it with Ctrl-C because it was far too slow. Only `git status` ran. It was thousands of times slower than plain Git **and** wrong: every file in every NFS view was reported modified, in every one of 21 passes. Build and editor scan were never run. Nothing here shows whether the NFS mechanism can meet the targets. What it shows is that this implementation, as run, did not work. Why is analysed in the Diagnosis section below.

Labels: **[measured]** read from the raw files above. **[inferred]** my reasoning, not directly observed.

## What ran

- [measured] Setup: macOS 26.6.2 (25G83) arm64, Apple Git 2.50.1 (Apple Git-155), rustc and cargo 1.97.1, Python 3.14.6, `nfsserve` 0.11.0 (BSD-3-Clause), system `mount_nfs`. Fixture commit `259d3e91de61`, 4,324 tracked files, 34,756,633 bytes, as defined in the targets file.
- [measured] The owner ran `vfs/scripts/run-v1.sh` (full run) in Terminal.app and pressed Ctrl-C. The log's last record is at t = 2,370 s (39.5 min of harness time). The owner recalled about 37 minutes. I use the log. Cleanup reported `mounts left: 0`.
- [measured] Order: `git status` mode S (sequential over ten views), then mode C (ten at once), then scan, then build. The run stopped inside `git status` mode C, so **scan and build never started**.
- [measured] `summary.md`, `results.json` and mount and unmount times were not written, because the run was interrupted. Only the JSONL survived. Mount time is therefore **not measured**.

## `git status` results (the only workload that ran)

Seconds. Trials follow the protocol (alternating arm order). N is the number of measured trials that completed.

| Mode | Arm | N | Median | Min | Max | Warm-ups (discarded) |
|---|---|---|---|---|---|---|
| S (sequential, 10 views) | plain Git | 9 | 0.253 | 0.242 | 0.304 | 1.463, 0.248 |
| S | NFS loopback | 9 | 121.334 | 84.838 | 123.848 | 51.267, 77.457 |
| C (concurrent, 10 views) | plain Git | 9 | 0.072 | 0.069 | 0.076 | 0.070, 0.073 |
| C | NFS loopback | 8 | 118.911 | 116.113 | 121.246 | 115.554, 117.061 |

[measured] NFS trial values, S: 84.838, 116.223, 121.334, 121.416, 120.926, 123.221, 122.607, 123.848, 118.882. C: 116.238, 117.225, 116.113, 120.597, 121.246, 120.761, 116.899, 120.775. Mode C has 8 NFS trials because the run was stopped during the ninth.

Ratio of medians (NFS over plain), against the 1.5x limit: S **479.6x**, C **1,651.5x**. Ratio range (fastest NFS over slowest plain to slowest NFS over fastest plain): S 279x to 512x, C 1,528x to 1,757x.

**Server cost** [measured]. One server process. CPU per NFS pass (ten views): S 69.8 to 107.7 s, median 106.4 s. C 103.6 to 107.1 s, median 105.3 s. Peak resident memory: 34.8 to 60.5 MB in S, 47.7 to 47.8 MB in C. The server used about 0.85 to 0.9 of one core for the whole pass [inferred from CPU over wall time]. CPU resolution is 10 ms, from `ps`. Kernel-side NFS client CPU is not included.

## Correctness failures

- [measured] **210 failures, all `status not clean`.** Every one of the 10 views in every one of the 21 NFS passes (2 warm-up and 9 trials in S, 2 warm-up and 8 trials in C) printed modified files. No non-zero exit codes and no timeouts. The harness kept only stdout, so **Git's stderr was not captured** and the cause of each ` M` is not in the data.
- [measured] Plain-Git arm: zero failures in all passes.
- [measured] Which files: in all 21 passes, the first file listed for view 0 is `bulk/d02/f0023.txt`. For views 1 to 9 (189 records) it is `.gitignore`, the first file in index order. The listings are truncated at 400 characters in the log, so the full sets are not recorded. [inferred] Views 1 to 9 therefore fail from the very first file, so nearly every tracked file is reported modified there.
- [inferred] Count of files before the first failure in view 0: 3 (`.gitignore`, `Cargo.lock`, `Cargo.toml`) plus 10 (`bin/`) plus 100 (`bulk/d00`) plus 100 (`bulk/d01`) plus 23 (`bulk/d02/f0000` to `f0022`) is 236 files read before the first failure. Add the server's own open descriptors (listener, client connection, standard streams, runtime handles, about 15 to 20) and the total is close to 256, the default macOS per-process descriptor limit. The server caches open files and clears the cache only at 2,048 entries. This fits a descriptor-limit failure. It also explains the later passes: in view 0 the first 236 files hit cached descriptors and read fine, so the failures start at the same file every time. Views 1 to 9 have nothing cached and the cache is full, so they fail from the first file. **This is a hypothesis from arithmetic. It was not confirmed by this run.** See the diagnosis.
- [inferred] Because the ` M` files look modified, Git never refreshed their index entries, so every later pass re-read every file. That would explain why NFS time did not drop after the first pass (S warm-up 51 s and 77 s, then 85 to 124 s). Not confirmed.

## Pass or miss per target

A target is met only if both modes are within the limit and no trial failed ([targets file](vfs-v1-targets.md)).

| Target | Limit | Result | Verdict |
|---|---|---|---|
| `git status` | 1.5x plain Git (owner) | 479.6x (S), 1,651.5x (C); and 210 correctness failures | **Miss**, by orders of magnitude, with correctness failure |
| Real build | 1.3x plain Git (owner) | not run | **Unmeasured** (not passed) |
| Editor-style scan | 1.5x plain Git (provisional) | not run | **Unmeasured** (not passed) |

No number in the targets file was changed after seeing these results.

## Deviations and notes

- **Soft mounts** (`soft,timeo=50,retrans=3`) as planned. They differ from the owner's hard-mount decision (Q9) and are not measured against it. [inferred] Short soft timeouts can turn a saturated server into I/O errors. Whether that happened here cannot be told, because stderr was not captured.
- **The time estimate was wrong.** The dry run printed an estimate of 7 to 10 minutes. The dry run mounts nothing and measures only the plain arm, and the estimate assumed NFS at up to 1.5x plain. The real NFS arm took about 2 minutes per `git status` pass, so the full protocol (11 passes per mode and per arm for status and scan, 6 for build, two modes) would have taken many hours. [inferred] about 11 passes x 2 min x 2 modes for status alone, roughly 45 min, with scan and build on top.
- **The permission wait was too short.** The first probe (`v1-20261206-124537-probe`) timed out after 120 s with exit 4. [measured] The macOS Network Volumes prompt appeared at 12:45:52 and Terminal's entry was created at 12:47:53, just after the wait ended (times from the owner, relayed). Terminal is allowed now. The full run's first read then passed. [inferred] A hidden prompt window needs a wait longer than 120 s.
- The fixture, targets, and protocol are unchanged and as described in the targets file. The `git` view for each NFS mount used a per-view git dir outside the mount, with the index built from `git read-tree` (zero stat data), as in the targets file.

## Diagnosis

Full analysis, hypothesis by hypothesis, with the in-process measurements: [vfs/DIAGNOSIS.md](../../vfs/DIAGNOSIS.md). Summary:

- [measured, in-process] **Descriptor-limit bug in our server.** It cached open files and hit the macOS default limit of 256 descriptors, so reads failed with an NFS I/O error. A test with a low limit failed 335 of 400 reads before the fix and 0 after. The first run's failure point (the 237th file in view 0, every pass) matches this. That the I/O error shows up as ` M` in Git is [inferred] and not yet confirmed on a real mount.
- [measured, in-process] **Quadratic cost in `nfsserve` 0.11.0.** Its transaction tracker swept the last 60 s of transactions on every request under one lock. With ten connections, unpatched: 241 to 253 us CPU per operation and 19 to 36 s wall for 86,000 stat operations. Patched (vendored, one change): 43 to 60 us and 1.1 to 2.6 s. Our own code costs 0.14 to 18 us per operation.
- [measured, one view] After the fixes, a diagnose run on a real mount gave a clean `git status` in 0.89 s (first, with a full rehash because the index came from `read-tree`) and 0.04 s (second), with no open failures. Plain Git took about 0.025 s per view in the first run, so the second status is about 1.6x, but from different runs and with one observation it is neither a pass nor a miss. An earlier version of this section predicted NFS would land well above 1.5x because one READDIRPLUS pass took 49 to 123 ms in-process; that prediction is **withdrawn** (Git's trace2 shows `read_directory` at 27 ms cold, and the in-process figure was inflated by client and load). The corrected run decides, and the target is unchanged.
- [measured, one view] The index with stat data is reused by the second status (client RPC delta of +4 GETATTR). Soft-mount timeouts are **not excluded**: `nfsstat -c` showed `TimedOut 1120` before and after the diagnose run, a machine-wide counter since boot that is not attributed to this work. The server's `20,777 operations` figure in the diagnose summary was a stale snapshot of internal calls, not RPCs; the real count over both statuses was 13,172 requests.

## The corrected run: how its harness differs from the protocol text

[vfs-v1-targets.md](vfs-v1-targets.md) is unchanged. The corrected run follows it (workloads, modes, trial counts, alternating arm order, warm only) with these recorded differences, all of them measurement hygiene or run controls and none of them a change to a target:

- **Server cost** comes from `getrusage` of the server at pass boundaries, plus RPC counts taken at dispatch, instead of `ps` sampling during NFS passes only. Both arms get the same child-CPU and `nfsstat -c` observation. Kernel NFS client time is still not attributed.
- **Timed window**: first process launch to last exit. Build target directories are created before and removed after, and outputs are validated after, identically in both arms.
- **Isolated `HOME`**, with `RUSTUP_HOME` and `CARGO_HOME` set explicitly to the existing directories.
- **Run controls** from the owner's decision of 2026-12-06: a preflight that must pass, hard limits per pass and in total, stop-on-first-error, futility and slow-pass stops, 90 s for cleanup. Details and the decision rule: [vfs/DIAGNOSIS.md](../../vfs/DIAGNOSIS.md). A stopped workload is NOT MET and incomplete, never passed.
- **Editor scan**: at most max(1.5x plain, plain + 250 ms), the floor decided by the owner on 2026-12-06 ([brief](../brief.md)).
- **Extra, ungated arms**: `cargo check`, a cold-client remount and a revisit after 65 s idle.

## What V.2 needs next

- Nothing from this run supports starting V.2 on NFS loopback. V.2 (write layer) depends on a read-only passthrough that is correct and measured, and this one was neither.
- A corrected, measured V.1 run: first `run-v1.sh --diagnose`, then, if that shows a clean status with no errors, the full run. The harness now captures stderr, raises the descriptor limit, writes partial results after every trial and stops a workload when one NFS pass exceeds 100 s (recorded as too slow, not passed). The protocol and targets stay as fixed. The time estimate printed by the script is a guess, because the dry run cannot see the NFS arm.
