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
| off | plain-git | 13.86 [13.85 to 13.86] | 5.06 [5.06 to 5.07] | 0.02 [0.01 to 0.04] | 18.95 [18.93 to 18.96] | 20.40 [20.40 to 20.40] | 4.96 [4.96 to 4.96] | none |
| off | clone | 1.56 [1.55 to 1.57] | 5.02 [5.01 to 5.03] | 0.10 [0.09 to 0.11] | 6.67 [6.67 to 6.69] | 8.49 [8.49 to 8.49] | 4.92 [4.92 to 4.92] | none |
| copy | plain-git | 13.85 [13.83 to 13.96] | 5.07 [5.06 to 5.08] | 4.39 [4.39 to 4.40] | 23.31 [23.29 to 23.42] | 20.40 [20.40 to 20.40] | 4.96 [4.96 to 4.96] | 4.77 [4.77 to 4.77] |
| copy | clone | 1.59 [1.55 to 1.67] | 5.02 [5.02 to 5.03] | 4.46 [4.45 to 4.46] | 11.07 [11.04 to 11.14] | 8.49 [8.49 to 8.49] | 4.92 [4.92 to 4.92] | 4.77 [4.77 to 4.77] |
| clone | plain-git | 13.85 [13.84 to 13.89] | 0.93 [0.93 to 0.93] | 4.38 [4.37 to 4.41] | 19.16 [19.16 to 19.20] | 16.68 [16.68 to 16.68] | 1.23 [1.23 to 1.23] | 4.77 [4.77 to 4.77] |
| clone | clone | 1.55 [1.55 to 1.59] | 0.89 [0.89 to 0.89] | 4.46 [4.45 to 4.46] | 6.90 [6.89 to 6.92] | 4.77 [4.77 to 4.77] | 1.20 [1.20 to 1.20] | 4.77 [4.77 to 4.77] |

### Clone arm against plain Git, per pair [modeled]

Total free-space delta of the clone arm over plain Git's in the same pair and cache mode (below 1 means the clone arm used less). Range over pairs.

| Cache | clone / plain Git, total | clone minus plain Git, total (MiB) | clone / plain Git, create only |
|---|---|---|---|
| off | 0.35 [0.35 to 0.35] | -12.27 [-12.29 to -12.24] | 0.11 [0.11 to 0.11] |
| copy | 0.47 [0.47 to 0.48] | -12.25 [-12.37 to -12.16] | 0.11 [0.11 to 0.12] |
| clone | 0.36 [0.36 to 0.36] | -12.27 [-12.27 to -12.24] | 0.11 [0.11 to 0.11] |

### Build wall time, ms, median of run medians [min to max] (secondary; host load recorded per run)

| Cache | Arm | create (per worktree) | source build | build A (per worktree) | build C (per worktree) | host load at start |
|---|---|---|---|---|---|---|
| off | plain-git | 95 [92 to 95] | 562 [553 to 756] | 585 [584 to 587] | 551 [548 to 561] | 3.1 [2.6 to 3.8] |
| off | clone | 518 [515 to 520] | 558 [552 to 574] | 585 [584 to 591] | 551 [548 to 555] | 3.1 [2.6 to 3.8] |
| copy | plain-git | 95 [94 to 97] | 1440 [1396 to 1473] | 852 [838 to 874] | 793 [787 to 796] | 3.6 [2.9 to 3.9] |
| copy | clone | 518 [515 to 521] | 1433 [1402 to 1508] | 845 [840 to 863] | 789 [785 to 803] | 3.6 [2.9 to 3.9] |
| clone | plain-git | 94 [93 to 95] | 1440 [1402 to 1488] | 843 [839 to 847] | 795 [786 to 810] | 3.4 [2.8 to 3.7] |
| clone | clone | 522 [517 to 525] | 1410 [1399 to 1491] | 851 [835 to 869] | 789 [782 to 795] | 3.4 [2.8 to 3.7] |
