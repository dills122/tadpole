## P-1 (R14, uv sync, clone link mode, cache on the image's volume)

Records: 6; valid (all commands exit 0, tracked diff empty after revert in every worktree): 6.

Per arm and pair, MiB per worktree (free-space deltas of the image, 5 worktrees):

| Pair | Arm | Dependency step | Build (byte-compile) | Edit and revert | Private bytes (last three) |
|---|---|---|---|---|---|
| 0 | clone | 1.98 | 1.01 | 0.15 | 3.15 |
| 0 | plain | 2.04 | 1.02 | 0.00 | 3.06 |
| 1 | clone | 2.00 | 1.01 | 0.15 | 3.16 |
| 1 | plain | 2.01 | 1.01 | 0.00 | 3.02 |
| 2 | clone | 2.00 | 1.01 | 0.15 | 3.16 |
| 2 | plain | 2.03 | 1.01 | 0.00 | 3.05 |

Median over 3 pairs, arm clone: dependency step 2.00 MiB, last three 3.16 MiB per worktree.
Median over 3 pairs, arm plain: dependency step 2.03 MiB, last three 3.05 MiB per worktree.

**Judged number** (larger of the two arms' medians, dependency step): **2.03 MiB** per worktree; line at most 17.22 MiB (15% of 114.8 MiB); that is 1.8% of pip's.
**Verdict P-1: PASS**

Extent accounting after the workload (distinct allocated MiB vs logical MiB of the venvs, all worktrees; free-space cost shown for contrast), median over pairs:

| Arm | Venvs allocated (sum over worktrees) | Venvs logical | Free-space cost of deps+build+edit (sum) |
|---|---|---|---|
| clone | 527.6 | 494.1 | 15.8 |
| plain | 527.6 | 494.1 | 15.2 |

## G-1 (R3, `-trimpath` against none, one shared GOCACHE, 5 worktrees)

Records: 6; valid: 6.

GOCACHE growth, MiB (allocated bytes of the cache directory; baseline is empty), and the free-space cross-check:

| Pair | Arm | After first build | End of workload (judged) | Free-space cost created to end |
|---|---|---|---|---|
| 0 | notrim | 202.6 | 205.4 | 207.6 |
| 0 | trim | 137.9 | 138.5 | 140.1 |
| 1 | notrim | 202.6 | 205.4 | 207.6 |
| 1 | trim | 137.9 | 138.5 | 140.2 |
| 2 | notrim | 202.6 | 205.4 | 207.5 |
| 2 | trim | 137.9 | 138.5 | 140.2 |

Medians at the end of the workload: without 205.4 MiB, with `-trimpath` 138.5 MiB; **ratio 0.674** (67.4%); line at most 0.50.
Medians after the first build (reported, not judged): without 202.6, with 137.9; ratio 0.681.
Per-pair ratios (end of workload): 0.674, 0.674, 0.674.
Per worktree: without 41.1 MiB, with 27.7 MiB (G1d's figure without was 40.9 MiB).

**Verdict G-1: FAIL**

## Host

```
{"host": {"cargo": "cargo 1.97.1 (c980f4866 2026-06-30)", "cmake": "cmake version 4.4.2", "cpu": "Apple M1 Max", "dotnet": "10.0.400", "git": "git version 2.50.1 (Apple Git-155)", "go": "go version go1.27.2 darwin/arm64", "load1": 10.95458984375, "macos": "26.6.2", "python": "Python 3.12.13", "uv": "uv 0.11.24 (Homebrew 2026-06-23 aarch64-apple-darwin)"}, "kind": "line1e", "pairs": 3, "repos": 1, "width": 3}
```
```
{"host": {"cargo": "cargo 1.97.1 (c980f4866 2026-06-30)", "cmake": "cmake version 4.4.2", "cpu": "Apple M1 Max", "dotnet": "10.0.400", "git": "git version 2.50.1 (Apple Git-155)", "go": "go version go1.27.2 darwin/arm64", "load1": 23.8916015625, "macos": "26.6.2", "python": "Python 3.12.13", "uv": "uv 0.11.24 (Homebrew 2026-06-23 aarch64-apple-darwin)"}, "kind": "line1e", "pairs": 3, "repos": 1, "width": 1}
```
