## Line 3: one added worktree on the tracked-only 160 MiB fixture

| Pair | Order | Plain Git cost (MiB) | Clone arm cost (MiB) | Clone extents added (B) | Clone extents shared (MiB) | Clean status (plain / clone) | Decision (clone) | Load1 at start (plain / clone) |
|---|---|---|---|---|---|---|---|---|
| 0 | oracle-first | 160.06 | 0.05 | 0 | 160.00 | True / True | created | 3.3 / 2.9 |
| 1 | subject-first | 160.06 | 0.05 | 0 | 160.00 | True / True | created | 4.0 / 2.8 |
| 2 | oracle-first | 160.06 | 0.05 | 0 | 160.00 | True / True | created | 3.6 / 3.4 |
| 3 | subject-first | 160.06 | 0.05 | 0 | 160.00 | True / True | created | 2.9 / 3.2 |
| 4 | oracle-first | 160.06 | 0.05 | 0 | 160.00 | True / True | created | 2.8 / 2.7 |

Plain Git: median 160.06 MiB [160.06 to 160.06]. Clone arm: median 0.05 MiB [0.05 to 0.05]; limit 2 MiB.

**Line 3: PASS** (5 pairs; clone cost above 2 MiB in 0 of them).

The pass line (2 MiB) is below the 64 MiB noise floor, which applies to *claims of reclaimed or saved space*. This is a creation cost on a quiet fresh image read after two equal consecutive free-space readings. The extent oracle (exact, not a delta) is shown beside it: `Clone extents added` is the bytes of the new worktree's tracked files that are not shared with the main checkout.

## Line 4: NOT EVALUATED (the fixed S6 workload includes builds, none was run); tracked-file partial evidence only

The workload that was run: 10 worktrees, then a one-byte edit and restore in each. No build. The percentages below are for tracked files and do not establish line 4.

| Repo | Class | Tracked files | Tracked MiB | Worktrees | Pairs | Plain, after creation (MiB) | Clone, after creation (MiB) | Plain, after workload (MiB) | Clone, after workload (MiB) | Reduction after workload, median [range] | Gap vs 64 MiB floor | Tracked-only result (not line 4) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| R2 | npm + bun, accumulation | 1,561 | 19.0 | 10 | 5 | 234.3 | 8.9 | 234.4 | 9.0 | 96.2% [96.1% to 96.2%] | 225.4 MiB | **at least 50% (tracked files only)** |
| R3 | npm/pnpm + go | 1,356 | 24.3 | 10 | 5 | 290.3 | 7.8 | 290.3 | 8.0 | 97.2% [97.2% to 97.3%] | 282.3 MiB | **at least 50% (tracked files only)** |
| R6 | pnpm, accumulation | 526 | 48.0 | 10 | 5 | 495.0 | 3.1 | 495.0 | 3.1 | 99.4% [99.4% to 99.4%] | 491.9 MiB | **at least 50% (tracked files only)** |
| R8 | Rust, large | 440 | 104.2 | 10 | 5 | 59.4 | 2.7 | 59.4 | 2.8 | 95.4% [95.3% to 95.4%] | 56.7 MiB | **cannot be confirmed (gap below the 64 MiB floor in 5 of 5 pairs)** |
| R9 | Rust, many worktrees | 125 | 1.2 | 10 | 5 | 16.0 | 1.0 | 16.0 | 1.1 | 93.4% [93.4% to 93.5%] | 14.9 MiB | **cannot be confirmed (gap below the 64 MiB floor in 5 of 5 pairs)** |

Repositories at 50% or more on tracked files with a gap above the floor: 3 (R2, R3, R6). Line 4 needs at least 3 repos after the S6 workload including builds: NOT EVALUATED.

### Per pair (MiB; negative reads as free space that rose)

| Repo | Pair | Order | Plain after creation | Clone after creation | Plain after edit | Clone after edit | Plain after revert | Clone after revert | Reduction after revert | Created (plain / clone) | Clean status after revert (plain / clone) | Load1 (plain / clone) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| R2 | 0 | oracle-first | 234.3 | 8.9 | 234.4 | 8.9 | 234.4 | 8.9 | 96.2% | 10 / 10 | 10 / 10 | 2.7 / 2.7 |
| R2 | 1 | subject-first | 234.3 | 8.9 | 234.4 | 9.0 | 234.4 | 9.0 | 96.2% | 10 / 10 | 10 / 10 | 2.6 / 2.4 |
| R2 | 2 | oracle-first | 234.3 | 8.9 | 234.4 | 9.0 | 234.4 | 9.0 | 96.2% | 10 / 10 | 10 / 10 | 3.7 / 3.2 |
| R2 | 3 | subject-first | 234.3 | 8.9 | 234.4 | 9.0 | 234.4 | 9.0 | 96.2% | 10 / 10 | 10 / 10 | 2.8 / 2.7 |
| R2 | 4 | oracle-first | 234.3 | 9.0 | 234.4 | 9.1 | 234.4 | 9.1 | 96.1% | 10 / 10 | 10 / 10 | 2.5 / 2.3 |
| R3 | 0 | oracle-first | 290.3 | 7.8 | 290.3 | 8.0 | 290.3 | 8.0 | 97.2% | 10 / 10 | 10 / 10 | 2.3 / 2.4 |
| R3 | 1 | subject-first | 290.3 | 7.7 | 290.3 | 7.9 | 290.3 | 8.0 | 97.3% | 10 / 10 | 10 / 10 | 2.4 / 2.4 |
| R3 | 2 | oracle-first | 290.3 | 7.8 | 290.3 | 8.0 | 290.3 | 8.0 | 97.2% | 10 / 10 | 10 / 10 | 2.3 / 2.0 |
| R3 | 3 | subject-first | 290.3 | 7.8 | 290.3 | 8.0 | 290.3 | 8.0 | 97.2% | 10 / 10 | 10 / 10 | 2.0 / 1.9 |
| R3 | 4 | oracle-first | 290.3 | 7.8 | 290.3 | 8.0 | 290.3 | 8.0 | 97.2% | 10 / 10 | 10 / 10 | 2.0 / 2.5 |
| R6 | 0 | oracle-first | 495.0 | 3.1 | 495.0 | 3.1 | 495.0 | 3.1 | 99.4% | 10 / 10 | 10 / 10 | 2.3 / 2.1 |
| R6 | 1 | subject-first | 495.0 | 3.1 | 495.0 | 3.1 | 495.0 | 3.1 | 99.4% | 10 / 10 | 10 / 10 | 1.9 / 2.1 |
| R6 | 2 | oracle-first | 495.0 | 3.1 | 495.0 | 3.1 | 495.0 | 3.1 | 99.4% | 10 / 10 | 10 / 10 | 2.0 / 1.9 |
| R6 | 3 | subject-first | 495.0 | 3.1 | 495.0 | 3.1 | 495.0 | 3.1 | 99.4% | 10 / 10 | 10 / 10 | 1.7 / 1.8 |
| R6 | 4 | oracle-first | 495.0 | 3.1 | 495.0 | 3.1 | 495.0 | 3.1 | 99.4% | 10 / 10 | 10 / 10 | 2.0 / 2.1 |
| R8 | 0 | oracle-first | 59.4 | 2.7 | 59.4 | 2.8 | 59.4 | 2.8 | 95.4% | 10 / 10 | 10 / 10 | 3.2 / 3.1 |
| R8 | 1 | subject-first | 59.4 | 2.7 | 59.4 | 2.8 | 59.4 | 2.8 | 95.3% | 10 / 10 | 10 / 10 | 2.6 / 2.5 |
| R8 | 2 | oracle-first | 59.4 | 2.7 | 59.4 | 2.8 | 59.4 | 2.8 | 95.4% | 10 / 10 | 10 / 10 | 2.5 / 2.2 |
| R8 | 3 | subject-first | 59.4 | 2.7 | 59.4 | 2.8 | 59.4 | 2.8 | 95.4% | 10 / 10 | 10 / 10 | 2.0 / 2.2 |
| R8 | 4 | oracle-first | 59.4 | 2.7 | 59.4 | 2.8 | 59.4 | 2.8 | 95.4% | 10 / 10 | 10 / 10 | 2.0 / 1.8 |
| R9 | 0 | oracle-first | 16.0 | 1.0 | 16.0 | 1.1 | 16.0 | 1.1 | 93.4% | 10 / 10 | 10 / 10 | 1.9 / 1.9 |
| R9 | 1 | subject-first | 16.0 | 1.0 | 16.0 | 1.0 | 16.0 | 1.0 | 93.5% | 10 / 10 | 10 / 10 | 1.6 / 1.7 |
| R9 | 2 | oracle-first | 16.0 | 1.0 | 16.0 | 1.0 | 16.0 | 1.0 | 93.5% | 10 / 10 | 10 / 10 | 1.6 / 2.1 |
| R9 | 3 | subject-first | 16.0 | 1.0 | 16.0 | 1.1 | 16.0 | 1.1 | 93.4% | 10 / 10 | 10 / 10 | 4.0 / 4.4 |
| R9 | 4 | oracle-first | 16.0 | 1.0 | 16.0 | 1.1 | 16.0 | 1.1 | 93.4% | 10 / 10 | 10 / 10 | 3.9 / 3.6 |

### Extent accounting of the tracked files, after creation (source plus every worktree; MiB)

| Repo | Plain distinct | Clone distinct | Clone shared | Plain shared | Unmeasurable files (plain / clone) |
|---|---|---|---|---|---|
| R2 | 246.0 | 22.4 | 22.4 | 0.0 | 11 / 11 |
| R3 | 307.7 | 28.0 | 28.0 | 0.0 | 55 / 55 |
| R6 | 540.5 | 49.1 | 49.1 | 0.0 | 0 / 0 |
| R8 | 57.0 | 5.2 | 5.2 | 0.0 | 33 / 33 |
| R9 | 16.3 | 1.5 | 1.5 | 0.0 | 11 / 11 |

## Line 6 (recorded, no pass line): peak, retained, byte-hours, per arm

Peak = most free space the image gave up at any 250 ms sample during creation and workload; retained = the cost after the workload; byte-hours = trapezoid integral of cost over the sampled window (MiB-hours). Medians over pairs.

| Repo | Arm | Peak (MiB) | Retained (MiB) | MiB-hours | Window (s) |
|---|---|---|---|---|---|
| R2 | plain | 234.5 | 234.4 | 0.326 | 6 |
| R2 | clone | 9.0 | 9.0 | 0.021 | 13 |
| R3 | plain | 290.5 | 290.3 | 0.374 | 6 |
| R3 | clone | 8.1 | 8.0 | 0.017 | 12 |
| R6 | plain | 495.1 | 495.0 | 0.552 | 5 |
| R6 | clone | 3.2 | 3.1 | 0.005 | 10 |
| R8 | plain | 59.5 | 59.4 | 0.077 | 5 |
| R8 | clone | 2.8 | 2.8 | 0.005 | 11 |
| R9 | plain | 16.1 | 16.0 | 0.007 | 2 |
| R9 | clone | 1.1 | 1.1 | 0.001 | 6 |

## Line 5 input: what the clone arm decided in these runs

| Repo | Requests (clone arm) | Created by the clone backend | Delegated to plain Git | Delegations by reason | Refused or failed |
|---|---|---|---|---|---|
| R2 | 50 | 50 | 0 | none | 0 |
| R3 | 50 | 50 | 0 | none | 0 |
| R6 | 50 | 50 | 0 | none | 0 |
| R8 | 50 | 50 | 0 | none | 0 |
| R9 | 50 | 50 | 0 | none | 0 |
