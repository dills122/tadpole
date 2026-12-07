### Correctness

| Cache | Arm | Runs | Passed | Cache hits A / misses B / hits C (every run) |
|---|---|---|---|---|
| off | plain-git | 5 | 5 | no cache |
| off | clone | 5 | 5 | no cache |
| copy | plain-git | 5 | 5 | 10 / 10 / 10 |
| copy | clone | 5 | 5 | 10 / 10 / 10 |
| clone | plain-git | 5 | 5 | 10 / 10 / 10 |
| clone | clone | 5 | 5 | 10 / 10 / 10 |

### Physical disk after the S6 workload, MiB, median [min to max] over runs

Free-space delta on the arm's own image from just after the source build (before the 10 worktrees exist) to the end. `create` is the worktrees alone; `build A` is the 10 builds; `B+C` is the edits, the reverts and the rebuilds. With a cache the cache lives on the same image, so its growth is in `total`.

| Cache | Arm | create | build A | B + C | total | tracked + target, all trees (distinct) | target dirs of the 10 worktrees (distinct) | cache (distinct) |
|---|---|---|---|---|---|---|---|---|
| off | plain-git | 13.86 [13.85 to 13.86] | 5.06 [5.05 to 5.07] | 0.04 [0.03 to 0.05] | 18.95 [18.95 to 18.97] | 20.40 [20.40 to 20.40] | 4.96 [4.96 to 4.96] | none |
| off | clone | 2.50 [2.47 to 2.51] | 5.02 [5.01 to 5.02] | 0.08 [0.07 to 0.09] | 7.59 [7.55 to 7.60] | 8.49 [8.49 to 8.49] | 4.92 [4.92 to 4.92] | none |
| copy | plain-git | 13.96 [13.84 to 13.96] | 5.07 [5.06 to 5.08] | 4.39 [4.39 to 4.41] | 23.41 [23.31 to 23.45] | 20.40 [20.40 to 20.40] | 4.96 [4.96 to 4.96] | 4.77 [4.77 to 4.77] |
| copy | clone | 2.50 [2.47 to 2.52] | 5.02 [5.02 to 5.02] | 4.44 [4.43 to 4.45] | 11.95 [11.93 to 11.99] | 8.49 [8.49 to 8.49] | 4.92 [4.92 to 4.92] | 4.77 [4.77 to 4.77] |
| clone | plain-git | 13.86 [13.84 to 13.96] | 0.93 [0.93 to 0.93] | 4.39 [4.38 to 4.39] | 19.18 [19.16 to 19.28] | 16.68 [16.68 to 16.68] | 1.23 [1.23 to 1.23] | 4.77 [4.77 to 4.77] |
| clone | clone | 2.49 [2.43 to 2.51] | 0.88 [0.88 to 0.88] | 4.44 [4.43 to 4.45] | 7.81 [7.77 to 7.83] | 4.77 [4.77 to 4.77] | 1.20 [1.20 to 1.20] | 4.77 [4.77 to 4.77] |

### Clone arm against plain Git, per pair [modeled]

Total free-space delta of the clone arm over plain Git's in the same pair and cache mode (below 1 means the clone arm used less). Range over pairs.

| Cache | clone / plain Git, total | clone minus plain Git, total (MiB) | clone / plain Git, create only |
|---|---|---|---|
| off | 0.40 [0.40 to 0.40] | -11.37 [-11.39 to -11.35] | 0.18 [0.18 to 0.18] |
| copy | 0.51 [0.51 to 0.51] | -11.48 [-11.52 to -11.33] | 0.18 [0.18 to 0.18] |
| clone | 0.41 [0.41 to 0.41] | -11.40 [-11.46 to -11.33] | 0.18 [0.18 to 0.18] |

### Build wall time, ms, median of run medians [min to max] (secondary; host load recorded per run)

| Cache | Arm | create (per worktree) | source build | build A (per worktree) | build C (per worktree) | host load at start |
|---|---|---|---|---|---|---|
| off | plain-git | 109 [100 to 209] | 605 [565 to 1566] | 653 [590 to 2898] | 625 [575 to 2071] | 4.0 [3.8 to 33.3] |
| off | clone | 886 [841 to 2400] | 605 [576 to 4184] | 663 [603 to 1203] | 625 [561 to 3399] | 4.0 [3.8 to 33.3] |
| copy | plain-git | 109 [100 to 126] | 1724 [1491 to 1931] | 984 [875 to 1102] | 907 [877 to 954] | 4.0 [3.9 to 38.6] |
| copy | clone | 891 [834 to 2321] | 1756 [1512 to 5017] | 960 [903 to 2833] | 916 [791 to 961] | 4.0 [3.9 to 38.6] |
| clone | plain-git | 107 [100 to 117] | 1673 [1440 to 3590] | 965 [852 to 2391] | 907 [801 to 2300] | 3.7 [3.5 to 34.7] |
| clone | clone | 887 [840 to 1252] | 1714 [1507 to 1910] | 930 [874 to 1099] | 900 [794 to 998] | 3.7 [3.5 to 34.7] |
