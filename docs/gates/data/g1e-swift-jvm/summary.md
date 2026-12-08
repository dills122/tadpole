# Gate 1e (Swift and JVM): generated summary

## S-1: Swift (`swift build`, debug) per worktree

MiB. `Private` = (free-space delta after edit and rebuild − delta after creation) ÷ worktrees. `.build` = allocated bytes of the `.build` directories ÷ worktrees. `Shared growth` = growth of the throwaway home, temporary folder and the SwiftPM and module caches over the run, which all worktrees of an image share.

| Pair | Arm | Valid | Created (all) | Built (all) | Edited (all) | **Private / worktree** | `.build` / worktree | Shared growth | DerivedData | Xcode DD in home |
|---|---|---|---|---|---|---|---|---|---|---|
| 0 | plain | yes | 122.4 | 790.9 | 791.3 | **133.8** | 131.6 | 1.1 | 0.0 | False |
| 0 | clone | yes | 3.3 | 670.1 | 670.6 | **133.4** | 131.3 | 1.1 | 0.0 | False |
| 1 | clone | yes | 3.3 | 669.7 | 670.2 | **133.4** | 131.2 | 1.1 | 0.0 | False |
| 1 | plain | yes | 122.4 | 795.1 | 795.5 | **134.6** | 132.5 | 1.1 | 0.0 | False |
| 2 | plain | yes | 122.4 | 819.4 | 819.8 | **139.5** | 137.3 | 1.1 | 0.0 | False |
| 2 | clone | yes | 3.3 | 688.4 | 688.9 | **137.1** | 134.9 | 1.1 | 0.0 | False |

* **clone arm**, 3 valid pairs: private bytes per worktree, median **133.4 MiB** (range 133.4 to 137.1); `.build` per worktree, median 131.3 MiB; cost per worktree right after creation (tracked files), median 0.7 MiB; shared growth, median 1.1 MiB.
* **plain arm**, 3 valid pairs: private bytes per worktree, median **134.6 MiB** (range 133.8 to 139.5); `.build` per worktree, median 132.5 MiB; cost per worktree right after creation (tracked files), median 24.5 MiB; shared growth, median 1.1 MiB.

**S-1 verdict (line: more than 100 MiB private per worktree, headline = clone arm): PASS, advice is worth showing** (headline 133.4 MiB; `.build` alone 131.3 MiB; the two sides of the line AGREE).

## J-1: Gradle build cache off versus on, 5 worktrees

Disk = free-space delta of the image after edit and rebuild. Time = sum of wall seconds of the 10 Gradle invocations (5 builds, 5 rebuilds). Both are medians of pairs in the verdict.

| Pair | Arm | Valid | Disk (MiB) | Time (s) | `build/` dirs (MiB) | Build cache (MiB) | Gradle home (MiB) | Task lines from cache (builds / rebuilds) | Load1 before |
|---|---|---|---|---|---|---|---|---|---|
| 0 | off | yes | 8.8 | 56.87 | 0.3 | 0.0 | 3.7 | 0 / 0 | 42.3 |
| 0 | on | yes | 8.8 | 36.91 | 0.3 | 0.0 | 3.7 | 12 / 4 | 25.0 |
| 1 | on | yes | 8.8 | 36.16 | 0.3 | 0.0 | 3.7 | 12 / 4 | 14.5 |
| 1 | off | yes | 8.8 | 41.27 | 0.3 | 0.0 | 3.7 | 0 / 0 | 10.5 |
| 2 | off | yes | 8.8 | 40.23 | 0.3 | 0.0 | 3.7 | 0 / 0 | 8.2 |
| 2 | on | yes | 8.8 | 35.41 | 0.3 | 0.0 | 3.7 | 12 / 4 | 6.3 |

| Pair | Disk off → on (MiB) | Disk fall | Time off → on (s) | Time fall |
|---|---|---|---|---|
| 0 | 8.8 → 8.8 | 0.0% | 56.87 → 36.91 | 35.1% |
| 1 | 8.8 → 8.8 | -0.2% | 41.27 → 36.16 | 12.4% |
| 2 | 8.8 → 8.8 | 0.0% | 40.23 → 35.41 | 12.0% |

* **disk**: median fall 0.0%, pairs reaching 30%: 0 of 3 → does not meet the line.
* **time**: median fall 12.4%, pairs reaching 30%: 1 of 3 → does not meet the line.

**J-1 verdict (line: disk or time falls by at least 30%, median and 2 of 3 pairs): FAIL, no Gradle build-cache advice from this measurement**
