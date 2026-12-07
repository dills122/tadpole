# E6-lite summary (generated from rungs.jsonl by `summarize_e6_lite`)

Files per tree: 100000. Noise floor: 64 MiB. Median [min to max] over pairs. A number is quoted only when its delta is at or above the floor; `k of n` says how many pairs were.

## Free-space delta per rung (MiB) and per file (B)

| Arm | Worktrees | Pairs | Delta MiB | Quoted | Per file per worktree, B | Drift 2 s later, MiB |
|---|---|---|---|---|---|---|
| plain-git | 1 | 3 | 439.6 [439.6 to 439.7] | 3 of 3 | 4610 [4610 to 4611] | 0.00 [0.00 to 0.00] |
| plain-git | 10 | 3 | 4391.0 [4390.6 to 4391.2] | 3 of 3 | 4604 [4604 to 4604] | 0.00 [0.00 to 0.00] |
| plain-git | 25 | 3 | 10968.5 [10968.3 to 10969.1] | 3 of 3 | 4601 [4600 to 4601] | 0.00 [0.00 to 0.00] |
| clone | 1 | 3 | 69.6 [68.9 to 69.7] | 3 of 3 | 730 [723 to 731] | 0.00 [0.00 to 0.00] |
| clone | 10 | 3 | 677.5 [677.3 to 678.5] | 3 of 3 | 710 [710 to 712] | 0.00 [0.00 to 0.00] |
| clone | 25 | 3 | 1711.6 [1711.3 to 1711.7] | 3 of 3 | 718 [718 to 718] | 0.00 [0.00 to 0.00] |

## Slope between rungs: bytes per file per added worktree

The floor applies to the difference of the two deltas. One row per pair of consecutive rungs.

| Arm | From to | Pairs | Quoted | Slope, B per file per worktree |
|---|---|---|---|---|
| plain-git | 1 to 10 | 3 | 3 of 3 | 4604 [4603 to 4604] |
| plain-git | 10 to 25 | 3 | 3 of 3 | 4598 [4598 to 4598] |
| clone | 1 to 10 | 3 | 3 of 3 | 709 [708 to 709] |
| clone | 10 to 25 | 3 | 3 of 3 | 723 [722 to 723] |

## Where the delta goes [modeled: arithmetic on measured parts]

`data growth` is the growth of distinct physical bytes from item 0.8's extent accounting (file data and every file Git keeps, the index included); `residual` is the delta minus that growth: directory entries, inodes and B-tree space. `index` is the allocated bytes of the added worktrees' Git index files, per worktree.

| Arm | Worktrees | Data growth MiB | Residual MiB | Residual quoted | Residual per file per worktree, B | Index per worktree, KiB (size) | Index per worktree, KiB (allocated) | Unmeasurable files |
|---|---|---|---|---|---|---|---|---|
| plain-git | 1 | 399.1 [399.1 to 399.1] | 40.5 [40.5 to 40.6] | 0 of 3 | n/a | 8625 [8625 to 8625] | 9344 [9344 to 9344] | 2 [2 to 2] |
| plain-git | 10 | 3990.8 [3990.8 to 3990.8] | 400.2 [399.7 to 400.3] | 3 of 3 | 420 [419 to 420] | 8625 [8625 to 8625] | 8843 [8843 to 8843] | 2 [2 to 2] |
| plain-git | 25 | 9977.1 [9977.1 to 9977.1] | 991.4 [991.2 to 992.1] | 3 of 3 | 416 [416 to 416] | 8625 [8625 to 8625] | 8714 [8714 to 8714] | 2 [2 to 2] |
| clone | 1 | 8.5 [8.5 to 8.5] | 61.1 [60.5 to 61.3] | 0 of 3 | n/a | 8625 [8625 to 8625] | 9344 [9344 to 9344] | 3 [3 to 3] |
| clone | 10 | 84.6 [84.6 to 84.6] | 592.9 [592.7 to 594.0] | 3 of 3 | 622 [622 to 623] | 8625 [8625 to 8625] | 8700 [8700 to 8771] | 3 [3 to 3] |
| clone | 25 | 211.4 [211.4 to 211.4] | 1500.2 [1499.9 to 1500.3] | 3 of 3 | 629 [629 to 629] | 8625 [8625 to 8625] | 8685 [8685 to 8685] | 3 [3 to 3] |

## Clone over plain Git, same pair and rung [modeled]

Only where both deltas are at or above the floor.

| Worktrees | Pairs | Ratio |
|---|---|---|
| 1 | 3 of 3 | 0.158 [0.157 to 0.159] |
| 10 | 3 of 3 | 0.154 [0.154 to 0.155] |
| 25 | 3 of 3 | 0.156 [0.156 to 0.156] |

## Setup and host load

| Arm | Pair | Order | Load at arm start | Waited s | Noisy rungs | Failures | Create, one worktree, ms (median) |
|---|---|---|---|---|---|---|---|
| plain-git | 0 | oracle-first | 30.15 | 300 | 3 of 3 | 0 | 15285 |
| clone | 0 | oracle-first | 3.79 | 140 | 3 of 3 | 0 | 93468 |
| clone | 1 | subject-first | 8.62 | 300 | 3 of 3 | 0 | 84046 |
| plain-git | 1 | subject-first | 3.82 | 60 | 0 of 3 | 0 | 14070 |
| plain-git | 2 | oracle-first | 3.86 | 20 | 3 of 3 | 0 | 13950 |
| clone | 2 | oracle-first | 3.92 | 0 | 3 of 3 | 0 | 94879 |
