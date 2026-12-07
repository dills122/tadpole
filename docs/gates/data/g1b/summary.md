# G1b: line 4 after the S6 build workload (generated)

## Pass line (stage 'reverted' = after the S6 workload)

| Repo | Class | Worktrees | Pairs | Plain (MiB) | Clone (MiB) | Less than plain | Range | Gap (MiB) | At least 50% | Gap at least 64 MiB | Result |
|---|---|---|---|---|---|---|---|---|---|---|---|
| R1 | pnpm workspace, mid dependencies (two web builds) | 10 | 5 | 4,809.6 | 4,089.5 | **15.0%** | [15.0% to 15.0%] | 720.1 | no | yes | **MISS** |
| R3 | npm/pnpm + go, light dependencies | 10 | 5 | 1,141.5 | 859.4 | **24.7%** | [24.7% to 24.7%] | 282.2 | no | yes | **MISS** |
| R4 | pnpm, heavy dependencies (web app build) | 5 | 3 | 5,996.1 | 5,981.9 | **0.2%** | [0.2% to 0.3%] | 14.1 | no | no | **MISS** |
| R6 | pnpm, mid dependencies (static site build) | 10 | 5 | 3,711.5 | 3,220.0 | **13.2%** | [9.5% to 13.4%] | 491.6 | no | yes | **MISS** |

Repos at 50% or more with the gap above the floor: 0 (none). Line 4 needs at least 3: **MISS**.

## Per stage (medians over valid pairs; free-space delta of the image, MiB)

| Repo | Stage | Plain | Clone | Less than plain | Gap | Gap at least 64 MiB |
|---|---|---|---|---|---|---|
| R1 | created | 740.8 | 20.4 | 97.2% | 720.4 | yes |
| R1 | installed | 4,257.2 | 3,537.0 | 16.9% | 720.2 | yes |
| R1 | built | 4,809.2 | 4,088.9 | 15.0% | 720.3 | yes |
| R1 | edited | 4,809.6 | 4,089.8 | 15.0% | 719.8 | yes |
| R1 | reverted | 4,809.6 | 4,089.5 | 15.0% | 720.1 | yes |
| R3 | created | 290.0 | 7.8 | 97.3% | 282.2 | yes |
| R3 | installed | 1,120.2 | 838.0 | 25.2% | 282.2 | yes |
| R3 | built | 1,141.4 | 859.3 | 24.7% | 282.2 | yes |
| R3 | edited | 1,141.5 | 859.3 | 24.7% | 282.2 | yes |
| R3 | reverted | 1,141.5 | 859.4 | 24.7% | 282.2 | yes |
| R4 | created | 16.4 | 1.1 | 93.2% | 15.3 | no |
| R4 | installed | 6,124.2 | 6,109.3 | 0.2% | 14.8 | no |
| R4 | built | 5,996.1 | 5,981.9 | 0.2% | 14.2 | no |
| R4 | edited | 5,996.0 | 5,981.9 | 0.2% | 14.1 | no |
| R4 | reverted | 5,996.1 | 5,981.9 | 0.2% | 14.1 | no |
| R6 | created | 495.0 | 3.1 | 99.4% | 491.9 | yes |
| R6 | installed | 3,760.0 | 3,368.2 | 10.4% | 391.8 | yes |
| R6 | built | 3,715.5 | 3,219.5 | 13.3% | 496.0 | yes |
| R6 | edited | 3,711.4 | 3,219.8 | 13.2% | 491.6 | yes |
| R6 | reverted | 3,711.5 | 3,220.0 | 13.2% | 491.6 | yes |

## Bytes per worktree (plain arm, medians, MiB; from the free-space deltas)

| Repo | Class | Tracked files | Tracked MiB | Worktrees | Tracked + Git metadata per worktree | Install per worktree | Build output per worktree | Edit, rebuild, revert, rebuild per worktree | Plain total | Clone total |
|---|---|---|---|---|---|---|---|---|---|---|
| R1 | pnpm workspace, mid dependencies (two web builds) | 3,837 | 62.2 | 10 | 74.1 | 351.6 | 55.2 | 0.0 | 4,809.6 | 4,089.5 |
| R3 | npm/pnpm + go, light dependencies | 1,356 | 24.3 | 10 | 29.0 | 83.0 | 2.1 | 0.0 | 1,141.5 | 859.4 |
| R4 | pnpm, heavy dependencies (web app build) | 332 | 2.2 | 5 | 3.3 | 1,221.5 | -25.6 | 0.0 | 5,996.1 | 5,981.9 |
| R6 | pnpm, mid dependencies (static site build) | 526 | 48.0 | 10 | 49.5 | 326.5 | -4.0 | -0.5 | 3,711.5 | 3,220.0 |

Same per worktree, clone arm:

| Repo | Tracked + Git metadata per worktree | Install per worktree | Build output per worktree | Edit and rebuild per worktree |
|---|---|---|---|---|
| R1 | 2.04 | 351.6 | 55.2 | 0.0 |
| R3 | 0.78 | 83.0 | 2.1 | 0.0 |
| R4 | 0.23 | 1,221.6 | -25.3 | 0.0 |
| R6 | 0.31 | 336.5 | -3.8 | 0.0 |

## Where the bytes are, after the workload (clone arm unless said; MiB; extent accounting and allocated bytes)

| Repo | Arm | Tracked, distinct on disk | Dependencies, distinct on disk | Build output, distinct on disk | Dependencies, shared between files | Output, shared | Git directory growth | Image scratch (HOME, TMPDIR) | Unmeasurable files (tracked / deps / output) |
|---|---|---|---|---|---|---|---|---|---|
| R1 | plain | 788.1 | 3,637.5 | 289.0 | 0.0 | 0.0 | 5.20 | 12.27 | 0 / 60 / 0 |
| R1 | clone | 71.7 | 3,637.5 | 289.0 | 0.0 | 0.0 | 5.20 | 12.27 | 0 / 60 / 0 |
| R3 | plain | 307.7 | 826.0 | 7.9 | 0.0 | 0.0 | 2.03 | 12.62 | 55 / 10 / 0 |
| R3 | clone | 28.0 | 826.0 | 7.9 | 0.0 | 0.0 | 2.04 | 12.62 | 55 / 10 / 0 |
| R4 | plain | 18.2 | 5,730.8 | 5.8 | 0.0 | 0.0 | 0.33 | 51.30 | 0 / 425 / 0 |
| R4 | clone | 3.0 | 5,730.8 | 5.8 | 0.0 | 0.0 | 0.34 | 51.30 | 0 / 425 / 0 |
| R6 | plain | 540.5 | 3,110.2 | 2.8 | 0.0 | 0.0 | 0.90 | 0.83 | 0 / 590 / 0 |
| R6 | clone | 49.4 | 3,110.2 | 2.8 | 0.0 | 0.0 | 0.91 | 0.83 | 0 / 590 / 0 |

The tracked column includes the source checkout's tracked files (the same on both arms, in the baseline).

## What the miss is made of, and what sharing dependencies would need to save (modeled)

Clone-arm total after the workload split into dependencies, build output and the rest (tracked bytes not shared, Git metadata, image scratch); then the share of dependencies the clone arm would have to stop paying for to reach 50% less than plain Git. Modeled from the measured allocated bytes; nothing was built.

| Repo | Clone total | Dependencies | Build output | Rest | Dependencies share of clone total | Output share | Share of the clone arm's dependency bytes that must be shared to reach 50% | Modeled: every worktree's dependencies cost nothing on both arms, the store already exists: less than plain | Modeled: same, with the store counted once (one worktree's dependency bytes, on both arms): less than plain |
|---|---|---|---|---|---|---|---|---|---|
| R1 | 4,089.5 | 3,637.5 | 289.0 | 163.0 | 88.9% | 7.1% | 46.3% | 61.4% | 46.9% |
| R3 | 859.4 | 826.0 | 7.9 | 25.5 | 96.1% | 0.9% | 34.9% | 89.4% | 70.9% |
| R4 | 5,981.9 | 5,731.5 | 5.8 | 244.6 | 95.8% | 0.1% | 52.1% | 5.3% | 1.0% |
| R6 | 3,220.0 | 3,110.9 | 2.8 | 106.2 | 96.6% | 0.1% | 43.9% | 81.8% | 53.9% |

## Per pair (MiB; free-space delta; pass-line stage 'reverted')

| Repo | Pair | Order | Plain created | Clone created | Plain installed | Clone installed | Plain built | Clone built | Plain reverted | Clone reverted | Less than plain | Network used (plain / clone) | Load1 (plain / clone) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| R1 | 0 | oracle-first | 740.8 | 20.5 | 4,257.2 | 3,537.0 | 4,809.3 | 4,088.9 | 4,809.4 | 4,089.5 | 15.0% | False / False | 5.7 / 9.5 |
| R1 | 1 | subject-first | 740.8 | 20.4 | 4,257.2 | 3,536.9 | 4,809.2 | 4,088.7 | 4,809.6 | 4,089.2 | 15.0% | False / False | 6.2 / 9.4 |
| R1 | 2 | oracle-first | 740.8 | 20.2 | 4,257.1 | 3,537.3 | 4,809.0 | 4,089.6 | 4,809.6 | 4,090.0 | 15.0% | False / False | 6.8 / 5.3 |
| R1 | 3 | subject-first | 740.8 | 20.9 | 4,257.9 | 3,537.4 | 4,810.0 | 4,089.7 | 4,810.3 | 4,090.0 | 15.0% | False / False | 5.2 / 5.5 |
| R1 | 4 | oracle-first | 740.8 | 20.2 | 4,256.9 | 3,536.5 | 4,809.0 | 4,088.9 | 4,809.3 | 4,089.3 | 15.0% | False / False | 5.6 / 5.0 |
| R3 | 0 | oracle-first | 290.0 | 7.8 | 1,120.1 | 838.0 | 1,141.4 | 859.3 | 1,141.5 | 859.4 | 24.7% | False / False | 3.9 / 14.1 |
| R3 | 1 | subject-first | 290.0 | 7.9 | 1,120.2 | 838.1 | 1,141.4 | 859.4 | 1,141.5 | 859.5 | 24.7% | False / False | 13.6 / 10.3 |
| R3 | 2 | oracle-first | 290.0 | 7.8 | 1,120.2 | 838.0 | 1,141.4 | 859.3 | 1,141.5 | 859.3 | 24.7% | False / False | 12.9 / 13.4 |
| R3 | 3 | subject-first | 290.0 | 7.7 | 1,120.2 | 837.8 | 1,141.4 | 859.1 | 1,141.5 | 859.2 | 24.7% | False / False | 16.0 / 9.2 |
| R3 | 4 | oracle-first | 290.0 | 7.8 | 1,120.2 | 838.0 | 1,141.5 | 859.2 | 1,141.6 | 859.4 | 24.7% | False / False | 14.5 / 17.4 |
| R4 | 0 | oracle-first | 16.4 | 1.1 | 6,124.2 | 6,109.5 | 5,995.9 | 5,980.5 | 5,996.0 | 5,980.6 | 0.3% | False / False | 3.6 / 5.0 |
| R4 | 1 | subject-first | 16.4 | 1.1 | 6,114.7 | 6,102.8 | 5,996.1 | 5,981.9 | 5,996.1 | 5,981.9 | 0.2% | False / False | 7.0 / 8.7 |
| R4 | 2 | oracle-first | 16.4 | 1.1 | 6,127.0 | 6,109.3 | 5,997.4 | 5,983.1 | 5,997.4 | 5,983.1 | 0.2% | False / False | 12.3 / 8.4 |
| R6 | 0 | oracle-first | 495.0 | 3.1 | 3,760.0 | 3,452.8 | 3,710.2 | 3,415.0 | 3,710.4 | 3,356.9 | 9.5% | False / False | 12.8 / 13.1 |
| R6 | 1 | subject-first | 495.0 | 3.1 | 3,885.9 | 3,443.2 | 3,845.9 | 3,422.2 | 3,815.0 | 3,385.7 | 11.3% | False / False | 6.8 / 6.8 |
| R6 | 2 | oracle-first | 495.0 | 3.1 | 3,876.8 | 3,368.2 | 3,730.8 | 3,218.2 | 3,715.8 | 3,218.7 | 13.4% | False / False | 4.8 / 4.8 |
| R6 | 3 | subject-first | 495.0 | 3.1 | 3,739.3 | 3,270.3 | 3,715.5 | 3,219.5 | 3,710.6 | 3,220.0 | 13.2% | False / False | 6.6 / 6.1 |
| R6 | 4 | oracle-first | 495.0 | 3.1 | 3,736.7 | 3,245.6 | 3,712.4 | 3,218.5 | 3,711.5 | 3,219.0 | 13.3% | False / False | 4.7 / 6.2 |

## Run health

| Repo | Records | Valid | Skipped | Invalid (a command failed) | Creations delegated | Worktrees clean after revert (tracked diff empty) |
|---|---|---|---|---|---|---|
| R1 | 10 | 10 | 0 | 0 | 0 | 100 of 100 |
| R3 | 10 | 10 | 0 | 0 | 0 | 100 of 100 |
| R4 | 6 | 6 | 0 | 0 | 0 | 30 of 30 |
| R6 | 10 | 10 | 0 | 0 | 0 | 100 of 100 |
