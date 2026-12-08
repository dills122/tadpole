# G1d: line 4 after the S6 build workload (generated)

## Pass line (stage 'reverted' = after the S6 workload)

| Repo | Class | Worktrees | Pairs | Plain (MiB) | Clone (MiB) | Less than plain | Range | Gap (MiB) | At least 50% | Gap at least 64 MiB | Result |
|---|---|---|---|---|---|---|---|---|---|---|---|
| R3 | go: Go, light dependencies (3 modules), whole repository tracked | 5 | 3 | 354.8 | 213.8 | **39.7%** | [39.7% to 39.8%] | 141.0 | no | yes | **MISS** |
| R8 | rust: Rust, workspace, large tracked data (one library crate, debug build) | 5 | 3 | 2,129.9 | 2,102.1 | **1.3%** | [1.0% to 1.4%] | 27.8 | no | no | **MISS** |
| R12 | dotnet: C#, .NET 10, actor framework and gRPC, large tracked data (three projects, not the hosted app-host project) | 5 | 3 | 1,914.2 | 101.5 | **94.7%** | [94.7% to 94.7%] | 1,812.6 | yes | yes | **PASS** |
| R13 | cpp: C++, CMake and Ninja against the installed LLVM, large tracked data | 5 | 3 | 855.7 | 432.7 | **49.4%** | [49.4% to 49.4%] | 423.0 | no | yes | **MISS** |
| R14 | python: Python, uv lock exported to hashed requirements, wheels only, small tracked data | 5 | 3 | 615.7 | 580.7 | **5.7%** | [5.7% to 5.7%] | 35.0 | no | no | **MISS** |

Repos at 50% or more with the gap above the floor: 1 (R12). Line 4 needs at least 3: **MISS**.

## Per stage (medians over valid pairs; free-space delta of the image, MiB)

| Repo | Stage | Plain | Clone | Less than plain | Gap | Gap at least 64 MiB |
|---|---|---|---|---|---|---|
| R3 | created | 145.0 | 3.9 | 97.3% | 141.1 | yes |
| R3 | deps | 145.0 | 4.0 | 97.3% | 141.1 | yes |
| R3 | built | 349.7 | 208.6 | 40.3% | 141.1 | yes |
| R3 | edited | 354.8 | 213.8 | 39.7% | 141.0 | yes |
| R3 | reverted | 354.8 | 213.8 | 39.7% | 141.0 | yes |
| R8 | created | 29.7 | 1.4 | 95.4% | 28.3 | no |
| R8 | deps | 29.7 | 1.4 | 95.4% | 28.3 | no |
| R8 | built | 2,049.1 | 2,020.2 | 1.4% | 28.9 | no |
| R8 | edited | 2,133.4 | 2,105.5 | 1.3% | 27.9 | no |
| R8 | reverted | 2,129.9 | 2,102.1 | 1.3% | 27.8 | no |
| R12 | created | 1,826.0 | 13.3 | 99.3% | 1,812.7 | yes |
| R12 | deps | 1,830.5 | 17.9 | 99.0% | 1,812.7 | yes |
| R12 | built | 1,903.8 | 91.2 | 95.2% | 1,812.7 | yes |
| R12 | edited | 1,914.2 | 101.5 | 94.7% | 1,812.6 | yes |
| R12 | reverted | 1,914.2 | 101.5 | 94.7% | 1,812.6 | yes |
| R13 | created | 439.0 | 16.0 | 96.4% | 423.0 | yes |
| R13 | deps | 442.4 | 19.4 | 95.6% | 423.0 | yes |
| R13 | built | 855.7 | 432.6 | 49.4% | 423.1 | yes |
| R13 | edited | 855.7 | 432.7 | 49.4% | 423.0 | yes |
| R13 | reverted | 855.7 | 432.7 | 49.4% | 423.0 | yes |
| R14 | created | 36.8 | 1.1 | 97.1% | 35.8 | no |
| R14 | deps | 610.6 | 574.9 | 5.9% | 35.8 | no |
| R14 | built | 615.7 | 579.9 | 5.8% | 35.8 | no |
| R14 | edited | 615.7 | 580.3 | 5.8% | 35.4 | no |
| R14 | reverted | 615.7 | 580.7 | 5.7% | 35.0 | no |

## Bytes per worktree (plain arm, medians, MiB; from the free-space deltas)

| Repo | Class | Tracked files | Tracked MiB | Worktrees | Tracked + Git metadata per worktree | Dependencies per worktree | Build output per worktree | Edit, rebuild, revert, rebuild per worktree | Plain total | Clone total |
|---|---|---|---|---|---|---|---|---|---|---|
| R3 | Go, light dependencies (3 modules), whole repository tracked | 1,356 | 24.3 | 5 | 29.0 | 0.0 | 40.9 | 1.0 | 354.8 | 213.8 |
| R8 | Rust, workspace, large tracked data (one library crate, debug build) | 440 | 104.2 | 5 | 5.9 | 0.0 | 403.9 | 16.4 | 2,129.9 | 2,102.1 |
| R12 | C#, .NET 10, actor framework and gRPC, large tracked data (three projects, not the hosted app-host project) | 4,901 | 352.1 | 5 | 365.2 | 0.9 | 14.7 | 2.1 | 1,914.2 | 101.5 |
| R13 | C++, CMake and Ninja against the installed LLVM, large tracked data | 6,450 | 66.5 | 5 | 87.8 | 0.7 | 82.7 | 0.0 | 855.7 | 432.7 |
| R14 | Python, uv lock exported to hashed requirements, wheels only, small tracked data | 320 | 6.5 | 5 | 7.4 | 114.8 | 1.0 | 0.0 | 615.7 | 580.7 |

Same per worktree, clone arm:

| Repo | Tracked + Git metadata per worktree | Dependencies per worktree | Build output per worktree | Edit and rebuild per worktree |
|---|---|---|---|---|
| R3 | 0.79 | 0.0 | 40.9 | 1.0 |
| R8 | 0.27 | -0.0 | 403.8 | 16.4 |
| R12 | 2.66 | 0.9 | 14.7 | 2.1 |
| R13 | 3.19 | 0.7 | 82.7 | 0.0 |
| R14 | 0.21 | 114.8 | 1.0 | 0.1 |

## Where the bytes are, after the workload (clone arm unless said; MiB; extent accounting and allocated bytes)

| Repo | Arm | Tracked, distinct on disk | Dependencies (per worktree), distinct on disk | Build output, distinct on disk | Dependencies, shared between files | Output, shared | Git directory growth | Image scratch (HOME, TMPDIR) | Unmeasurable files (tracked / deps / output) |
|---|---|---|---|---|---|---|---|---|---|
| R3 | plain | 167.8 | 0.0 | 0.0 | 0.0 | 0.0 | 1.02 | 0.07 | 30 / 0 / 0 |
| R3 | clone | 28.1 | 0.0 | 0.0 | 0.0 | 0.0 | 1.02 | 0.07 | 30 / 0 / 0 |
| R8 | plain | 31.1 | 0.0 | 2,087.7 | 0.0 | 95.5 | 0.37 | 0.00 | 18 / 0 / 130 |
| R8 | clone | 5.5 | 0.0 | 2,087.7 | 0.0 | 95.5 | 0.38 | 0.00 | 18 / 0 / 130 |
| R12 | plain | 2,172.3 | 0.0 | 165.8 | 0.0 | 139.1 | 3.11 | 0.02 | 54 / 0 / 35 |
| R12 | clone | 362.1 | 0.0 | 165.7 | 0.0 | 139.1 | 3.11 | 0.02 | 54 / 0 / 35 |
| R13 | plain | 503.5 | 0.0 | 415.9 | 0.0 | 0.0 | 3.81 | 0.00 | 0 / 0 / 0 |
| R13 | clone | 83.9 | 0.0 | 415.9 | 0.0 | 0.0 | 3.81 | 0.00 | 0 / 0 / 0 |
| R14 | plain | 42.8 | 560.8 | 4.9 | 0.0 | 0.0 | 0.31 | 0.00 | 96 / 745 / 0 |
| R14 | clone | 7.9 | 560.8 | 4.9 | 0.0 | 0.0 | 0.32 | 0.00 | 96 / 745 / 0 |

The tracked column includes the source checkout's tracked files (the same on both arms, in the baseline).

## What the clone arm's total is made of, and what sharing would need to save (modeled)

From the free-space deltas only (the ground truth; allocated-byte sums overcount where files share extents, as in R8 and R12). The clone arm's total after the workload is split by workload step: creation (tracked residue and Git metadata), the dependency step, the build, and edit-rebuild-revert-rebuild. The last column is modeled: the share of the clone arm's dependency-plus-build bytes (the bytes that are private to each worktree on both arms) that would have to be shared, with nothing else changing, for the clone arm to reach 50% less than plain Git. Nothing was built to test it.

| Repo | Clone total | Creation | Dependency step | Build | Edit and revert | Dependency + build share of clone total | Share of dependency + build bytes that must be shared to reach 50% | Plain total |
|---|---|---|---|---|---|---|---|---|
| R3 | 213.8 | 3.9 | 0.0 | 204.6 | 5.2 | 95.7% | 17.8% | 354.8 |
| R8 | 2,102.1 | 1.4 | -0.0 | 2,018.8 | 81.9 | 96.0% | 51.4% | 2,129.9 |
| R12 | 101.5 | 13.3 | 4.6 | 73.3 | 10.4 | 76.7% | 0% (already at 50%) | 1,914.2 |
| R13 | 432.7 | 16.0 | 3.4 | 413.3 | 0.0 | 96.3% | 1.2% | 855.7 |
| R14 | 580.7 | 1.1 | 573.8 | 5.1 | 0.7 | 99.7% | 47.1% | 615.7 |

## Per pair (MiB; free-space delta; pass-line stage 'reverted')

| Repo | Pair | Order | Plain created | Clone created | Plain deps | Clone deps | Plain built | Clone built | Plain reverted | Clone reverted | Less than plain | Network used (plain / clone) | Load1 (plain / clone) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| R3 | 0 | oracle-first | 145.0 | 3.9 | 145.0 | 4.0 | 349.7 | 208.6 | 354.8 | 213.8 | 39.7% | False / False | 6.4 / 14.7 |
| R3 | 1 | subject-first | 145.0 | 3.9 | 145.0 | 3.9 | 349.3 | 208.5 | 354.7 | 213.7 | 39.8% | False / False | 12.0 / 14.8 |
| R3 | 2 | oracle-first | 145.0 | 4.0 | 145.1 | 4.0 | 349.7 | 208.6 | 354.8 | 213.8 | 39.7% | False / False | 13.8 / 29.9 |
| R8 | 0 | oracle-first | 29.7 | 1.4 | 29.7 | 1.4 | 2,049.1 | 2,019.8 | 2,129.9 | 2,100.8 | 1.4% | False / False | 33.4 / 20.8 |
| R8 | 1 | subject-first | 29.7 | 1.4 | 29.7 | 1.4 | 2,047.0 | 2,020.2 | 2,129.1 | 2,102.1 | 1.3% | False / False | 15.8 / 15.7 |
| R8 | 2 | oracle-first | 29.7 | 1.4 | 29.7 | 1.4 | 2,060.0 | 2,038.1 | 2,142.3 | 2,120.1 | 1.0% | False / False | 18.5 / 22.6 |
| R12 | 0 | oracle-first | 1,826.0 | 13.3 | 1,830.5 | 17.9 | 1,903.8 | 91.2 | 1,914.4 | 102.0 | 94.7% | False / False | 24.6 / 27.4 |
| R12 | 1 | subject-first | 1,826.0 | 13.0 | 1,830.5 | 17.6 | 1,903.8 | 90.9 | 1,914.2 | 101.3 | 94.7% | False / False | 35.1 / 32.9 |
| R12 | 2 | oracle-first | 1,826.0 | 13.3 | 1,830.5 | 17.9 | 1,903.8 | 91.2 | 1,914.2 | 101.5 | 94.7% | False / False | 59.5 / 38.5 |
| R13 | 0 | oracle-first | 439.0 | 16.0 | 442.5 | 19.4 | 855.8 | 432.6 | 855.8 | 432.7 | 49.4% | False / False | 27.4 / 19.0 |
| R13 | 1 | subject-first | 439.0 | 15.9 | 442.4 | 19.3 | 855.7 | 432.6 | 855.7 | 432.6 | 49.4% | False / False | 15.8 / 17.7 |
| R13 | 2 | oracle-first | 439.0 | 16.0 | 442.4 | 19.4 | 855.6 | 432.6 | 855.7 | 432.7 | 49.4% | False / False | 11.9 / 10.3 |
| R14 | 0 | oracle-first | 36.8 | 1.1 | 610.7 | 574.8 | 615.7 | 579.9 | 615.7 | 580.6 | 5.7% | False / False | 9.7 / 8.6 |
| R14 | 1 | subject-first | 36.8 | 1.1 | 610.6 | 574.9 | 615.7 | 579.9 | 615.7 | 580.7 | 5.7% | False / False | 8.5 / 7.3 |
| R14 | 2 | oracle-first | 36.8 | 1.1 | 610.6 | 574.9 | 615.7 | 580.0 | 615.7 | 580.7 | 5.7% | False / False | 8.5 / 7.5 |

## Shared package caches inside the image (same on both arms; MiB, medians)

The cache is copied into the image before the baseline reading, so what shows here is only its growth during the workload (extraction of packages, a build cache). The per worktree numbers above do not include the cache's starting size.

| Repo | Cache at baseline | Cache at end | Growth, plain | Growth, clone |
|---|---|---|---|---|
| R3 | 13.9 | 221.5 | 207.6 | 207.6 |
| R8 | 339.0 | 339.0 | 0.0 | 0.0 |
| R12 | 565.2 | 565.2 | 0.0 | 0.0 |
| R13 | 0.0 | 0.0 | 0.0 | 0.0 |
| R14 | 19.0 | 19.0 | 0.0 | 0.0 |

## Run health

| Repo | Records | Valid | Skipped | Invalid (a command failed) | Creations delegated | Worktrees clean after revert (tracked diff empty) |
|---|---|---|---|---|---|---|
| R3 | 6 | 6 | 0 | 0 | 0 | 30 of 30 |
| R8 | 6 | 6 | 0 | 0 | 0 | 30 of 30 |
| R12 | 6 | 6 | 0 | 0 | 0 | 30 of 30 |
| R13 | 6 | 6 | 0 | 0 | 0 | 30 of 30 |
| R14 | 6 | 6 | 0 | 0 | 0 | 30 of 30 |
