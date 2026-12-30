# E6-lite · per-file metadata and Git-index slope at 1, 10 and 25 worktrees of a 100,000-file repository

2026-12-07 · backlog v2 item E6-lite ([backlog](../../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md)) · harness `metadata_scale.rs` (conformance tests, merged in PR 65) · raw data [`docs/gates/data/e6-lite/`](../data/e6-lite/) (`rungs.jsonl`, rebuilt into `summary.md` by the ignored test `summarize_e6_lite`)

> The harness left the main branch on 2026-12-30 ([where it is and how to restore it](../../archived/harnesses-and-demo-2026-12-30.md)). The results stand.

Labels follow the [charter](../../swarm-charter.md) section 7. Every [measured] number below is read from the committed `rungs.jsonl`; a figure derived from them by arithmetic is [modeled]; a guess about a cause is [inferred] or [unverified]. No number here is a Gate 1 pass line. The free-space deltas are the result; wall times are secondary (see the load note).

## What this says

1. **Plain Git costs 4,601 bytes per file per added worktree at 25 worktrees; the clone arm costs 718** (free-space delta on an isolated image, median of 3 pairs, spread under 0.1% for plain Git and under 1.2% for the clone arm; [measured]). The clone arm's physical cost for 25 worktrees of 100,000 files was **1,711.6 MiB against 10,968.5 MiB for plain Git**, which is 0.156 of plain Git's space [modeled] (0.154 to 0.159 over the three pairs and three rungs).
2. **The clone arm's per-file cost is almost all metadata, and it is larger than plain Git's metadata.** Splitting the delta with the extent accounting of item 0.8 (the split is [modeled], arithmetic on measured parts): plain Git pays 4,096 B of data per file (one 4 KiB block; every fixture file is under 2.2 KiB) plus **416 B of directory entry, inode and B-tree space** plus about 89 B of Git index. The clone arm pays no new data (its 100,000 files share one 4 KiB extent each with the source: 409,600,000 shared bytes in every cohort) but **622 to 629 B of that same metadata per file** plus the same 89 B of index. So a cloned file costs about 213 B (1.5×) more metadata than a plain file on this fixture [modeled]. This answers the question the [tech design](../../design/tech-design.md) left open ("whether clones cost more than plain files is unmeasured"): **yes, about 1.5× per file, for single-extent small files.** The cause is not tested here (see Open questions).
3. **The Git index costs the same on both arms: 8,625 KiB per worktree (8.83 MB, 88 B per file), 8,685 to 9,344 KiB allocated** (`index_size_bytes`, `index_alloc_bytes`; [measured], identical on both arms at every rung). It is the whole of the clone arm's "data growth" (8.5 MiB at 1 worktree, 211.4 MiB at 25) and cannot be shared.
4. **The slope is linear over this range.** Per file per added worktree: plain Git 4,604 (1 to 10) and 4,598 (10 to 25) B; clone arm 709 (1 to 10) and 723 (10 to 25) B. Rung 1 reads 4,610 and 730 B, the fixed cost of the first worktree (admin directory and index rounding) spread over one tree. [measured]
5. **Every quoted number is above the 64 MiB noise floor, but one is close.** All 18 rung deltas are at or above the floor. The smallest is the clone arm at 1 worktree, 69.6 MiB (68.9 to 69.7), **5 to 6 MiB above the floor**: it is quoted under the rule and read as an upper-edge value. The 1-worktree *residuals* (40.5 MiB plain, 61.1 MiB clone) are below the floor and are **not** turned into per-file figures; only the 10 and 25 rungs give a residual per file.
6. **Projection to the 50 and 200 rungs, [modeled], linear, not measured past 25.** At 100,000 files: clone arm 68.5 MiB per added worktree, so about 3.3 GiB at 50 and **13.4 GiB at 200**; plain Git 438.8 MiB per worktree, about 21.4 GiB at 50 and 85.7 GiB at 200 on this fixture. Metadata only (the part that does not shrink with larger files): plain Git 416 B per file is 7.7 GiB at 200 worktrees, the clone arm's 629 B is **11.7 GiB**, plus 1.7 GiB of Git index on either arm. The design's earlier model of "6 to 8.4 GB at 200 worktrees" (300 to 420 B per file, [measured] in PR 13 on clone-heavy fixtures) matches plain Git here (416 to 420 B) and **understates the clone arm's per-file metadata by about 1.5×, and its 200-worktree total by 1.5× to 2×**. The 50 and 200 rungs stay with E6 and 6.4; whether the line stays straight there is [unverified].

The fixture is 100,000 small files, which is the worst case for per-file metadata and the best case for the ratio in item 1. Do not read 0.156 as a saving for a real repository: that depends on how much of a real tree is large files, and the Gate 1 repositories are measured by G1 and the census, not here. What transfers is the per-file metadata figure (items 2 and 3) and the fact that it is the same order of size on both arms.

## Setup

| Item | Value |
|---|---|
| Host | Apple M1 Max, 10 cores, 64 GiB, macOS 26.6.2 (25G83); Apple Git 2.50.1 (Apple Git-155) ([`rungs.jsonl`](../data/README.md) record `host`) |
| Build | `cargo test --release` |
| Fixture | Synthetic, generated by the harness, no file of any real project. 100,000 tracked files in 1,000 leaf and 100 middle directories (`dNNN/sN/fNNNNNN.dat`), each 200 to 2,199 bytes of text unique to its number, one commit on `main`, packed (`git repack -a -d`), index stat-fresh before the baseline. Every file occupies exactly one 4 KiB block |
| Images | One fresh APFS sparse image per arm per pair (`hdiutil`, 24 GiB capacity, `.metadata_never_index`), detached and deleted after each arm. The two arms never share an image. No snapshots, no Time Machine, nothing else on the volume |
| Pairs | 3. Arm order alternates: oracle first in pairs 0 and 2, clone first in pair 1 (`order`, `order_position`) |
| Worktrees | Added one request at a time: plain `git worktree add -b` (oracle) or `CloneBackend::create` (clone arm, journal on, no shim). 0 of 75 clone-arm creations delegated to plain Git (`delegated`) |
| Rungs | 1, 10 and 25 worktrees, **cumulative on one image per arm per pair**: the delta at a rung is free space before the first worktree minus free space at the rung, so rungs are not independent of each other |
| Free space | `statvfs` free bytes after `sync` and `F_FULLFSYNC`, read again 2 seconds later (`drift_2s_bytes`: 0 in all 18 rungs and 6 baselines). The baseline is taken after the source repository exists and is stat-fresh, before any worktree |
| Extent accounting | Item 0.8 (`F_LOG2PHYS_EXT`) over the source and every added worktree, `.git` included: distinct bytes and shared bytes. Files that cannot be mapped are counted, never charged as zero: 2 (plain Git) or 3 (clone arm) files per cohort of about 100,027 per tree, `cohort.unmeasurable` |
| Split | `delta = data growth + residual`. Data growth is the rise of distinct physical bytes from the extent accounting (file data and every file Git keeps, the index included). The residual is what is left: directory entries, inodes and B-tree space. Both are [modeled] from measured parts |
| Checks per rung | The newest worktree tracks exactly 100,000 files (`git ls-files`) and `git status --porcelain` is clean (read-only, no optional locks); the cohort holds at least (N+1) × 100,000 files; the clone arm shares extents. 0 failures in 18 of 18 rungs |
| Host load | 1-minute load read at the start of each arm (waiting up to 5 minutes for it to fall below 4) and at the start of each rung (no wait). A rung that started at load 4 or above is flagged `noisy`: **15 of 18 rungs are flagged; the 3 unflagged rungs are one arm run (pair 1, plain Git: 3.8, 3.5, 4.0)**. Load ranged from 3.5 to 35.1. **Free-space deltas do not depend on load**: the unflagged arm run (439.7, 4,391.0 and 10,969.1 MiB) agrees with the two flagged plain-Git runs (439.6 and 439.6; 4,391.2 and 4,390.6; 10,968.3 and 10,968.5 MiB) to within 0.8 MiB at every rung |
| Coordination | The shared timing lock was not used: one launch was stopped while it waited, a second waited 30 minutes without getting it (other workers held it continuously) and was stopped, neither produced data, and the orchestrator then decided to run unlocked after the owner's V.1 run ended (2026-12-06). Other workers' timings on this host were perturbed while this ran; their numbers are not Gate 1 numbers |
| Duration | 14,747 s (4 h 6 min) for 3 pairs, most of it building the source repository and the cohort scans under load |

Reproduce: `TREEPOOL_E6_OUT=$PWD/docs/gates/data/e6-lite cargo test --release -p treepool-conformance --test metadata_scale record_e6_lite -- --ignored --nocapture --test-threads=1` (needs `hdiutil` and about 12 GiB of scratch space). Rebuild the summary from the data with `summarize_e6_lite` in the same file. Default tests (`cargo test -p treepool-conformance --test metadata_scale`) run both arms at 600 files in disposable images and test the floor, slope and summary logic.

## Results ([measured], median [min to max] over 3 pairs; all 18 rungs at or above the 64 MiB floor)

Free-space delta per rung and per file per added worktree (`delta / (worktrees × 100,000)`):

| Arm | Worktrees | Delta, MiB | Per file per worktree, B |
|---|---|---|---|
| plain Git | 1 | 439.6 [439.6 to 439.7] | 4,610 [4,610 to 4,611] |
| plain Git | 10 | 4,391.0 [4,390.6 to 4,391.2] | 4,604 [4,604 to 4,604] |
| plain Git | 25 | 10,968.5 [10,968.3 to 10,969.1] | 4,601 [4,600 to 4,601] |
| clone | 1 | 69.6 [68.9 to 69.7] | 730 [723 to 731] |
| clone | 10 | 677.5 [677.3 to 678.5] | 710 [710 to 712] |
| clone | 25 | 1,711.6 [1,711.3 to 1,711.7] | 718 [718 to 718] |

Slope between rungs (the floor applies to the difference of the two deltas), bytes per file per added worktree:

| Arm | 1 to 10 | 10 to 25 |
|---|---|---|
| plain Git | 4,604 [4,603 to 4,604] | 4,598 [4,598 to 4,598] |
| clone | 709 [708 to 709] | 723 [722 to 723] |

Where the delta goes ([modeled]; residual per file only where the residual is above the floor):

| Arm | Worktrees | Data growth, MiB | Residual, MiB | Residual per file per worktree, B | Git index per worktree, KiB (size / allocated) |
|---|---|---|---|---|---|
| plain Git | 1 | 399.1 | 40.5 (below floor) | not quoted | 8,625 / 9,344 |
| plain Git | 10 | 3,990.8 | 400.2 [399.7 to 400.3] | 420 [419 to 420] | 8,625 / 8,843 |
| plain Git | 25 | 9,977.1 | 991.4 [991.2 to 992.1] | 416 [416 to 416] | 8,625 / 8,714 |
| clone | 1 | 8.5 | 61.1 (below floor) | not quoted | 8,625 / 9,344 |
| clone | 10 | 84.6 | 592.9 [592.7 to 594.0] | 622 [622 to 623] | 8,625 / 8,700 |
| clone | 25 | 211.4 | 1,500.2 [1,499.9 to 1,500.3] | 629 [629 to 629] | 8,625 / 8,685 |

Plain Git per file at 25 worktrees: 4,096 (data) + 416 (residual) + 89 (index, allocated) = 4,601 B, which is the measured delta [modeled]. Clone arm: 0 (data) + 629 + 89 = 718 B.

Clone over plain Git in the same pair and rung, delta ratio [modeled]: 0.158 [0.157 to 0.159] at 1, 0.154 [0.154 to 0.155] at 10, 0.156 [0.156 to 0.156] at 25.

## Secondary: creation wall time ([measured], loaded host, not a pass line)

Median over each rung's added worktrees, one request at a time:

| Arm | Pairs | Median per worktree | Range of rung medians |
|---|---|---|---|
| plain Git | 0 (load 8 to 35), 1 (load 3.5 to 4.0, quiet), 2 (load 4 to 8) | 13.9 to 15.3 s | 13.3 to 19.2 s |
| clone | 0 (load 4 to 6), 1 (load 5 to 10), 2 (load 7 to 8) | 84.0 to 94.9 s (run medians) | 80.9 to 103.1 s |

On the one quiet plain-Git run the rung medians were 13.3 to 15.8 s per worktree of 100,000 files; the clone arm's rung medians were 80.9 to 103.1 s on loaded runs, about **6× as long** [modeled, noisy]. This is the same direction as the 8× found on 304 files in [1.12](1.12.md) and the clone-arm cost in [1.8r](1.8r.md); it was not profiled here and no claim is made about its cause or about Gate 1 line 2. Creation latency belongs to [E1](e1.md).

## What I did not do, and limits

- **No 50 or 200 rung.** The projection in item 6 is arithmetic on a straight line through three measured points. It is [modeled] and nothing in the data tests whether the slope bends at larger N (more directory B-tree depth, more extent-reference records).
- **One file shape.** 100,000 files of 200 to 2,199 B, each one extent, no symlinks, no hard links, no executables, no empty files, no large files, no deep paths, no nested submodule or LFS pointers. The per-file metadata of a real repository will differ (longer names raise the directory-entry cost; larger files add extents and raise the clone arm's cost per file); this fixture measures one point, not the spread.
- **The clone arm's extra cost is not explained.** The residual is 213 B per file higher on the clone arm. A likely reason is the extra bookkeeping APFS keeps for extents shared between files (reference records), which is [inferred]; I did not test it (for example by cloning files of 2 and 20 extents, or by comparing a hard-linked tree) and did not read any APFS structure.
- **Rungs are cumulative.** Rung 10 includes the 1 worktree of rung 1 and rung 25 includes both, on one image. A fresh image per rung was not run, so a first-worktree effect cannot be separated from the slope except through the 1-to-10 and 10-to-25 steps, which agree with the totals.
- **Free space on an image, not on the internal volume.** The image's backing file lives on the host's volume, and the host was busy; the image's own free space was steady (0 drift in 2 s at all 24 reads). Snapshots, purgeable space and Time Machine were not exercised here (E7). One macOS and one Git version.
- **Three pairs.** Ranges are the minimum and maximum of three; they are very tight for disk and say nothing about run-to-run variation at other times of day or on another disk.
- **Wall times are secondary and noisy.** Only one of six arm runs started below load 4 at every rung; the other five did not. No timing claim is made.
- **`.git` growth other than the index is small**: allocated bytes of the admin directories other than the index were 16 KiB at 1, 160 KiB at 10 and 400 KiB at 25 worktrees (`admin_other_alloc_bytes`), under 0.05% of the delta, and a branch per worktree (a loose ref) is inside that figure.
- **No private data.** The repository is generated; no repository names, paths or contents appear in the data.

## Open questions

1. **The design's metadata term needs the clone arm's number.** [tech-design.md](../../design/tech-design.md) (the "Metadata for huge repos" paragraph and the metadata row of the scaling model) quotes 300 to 420 B per file per worktree and 6 to 8.4 GB at 200 worktrees. This data gives 416 to 420 B for plain Git, **622 to 629 B for the clone arm**, plus 89 B of index on both, which is about 11.7 GiB at 200 worktrees of 100,000 files before the index. I did not edit the design (it is outside this item's paths); the orchestrator or the owner decides whether and how to update it.
2. **Does the per-file cost depend on file size or count of extents?** A clone fixture with larger files and one with several extents per file would show whether the 213 B is per file or per extent. That decides whether large-file repositories (E0's classes with big assets) pay more or less per file than this one.
3. **Is 1.5× acceptable at the 200 rung?** At 100,000 files and 200 worktrees the clone arm's metadata is about 13.4 GiB (index included) on this fixture. Whether that matters depends on the census repositories' file counts; the Gate 1 pass lines in backlog v2 do not set a metadata line, and I did not propose one.
4. **E6 (50 and 200 rungs)** is still needed to confirm linearity. It costs about 2.5 million clones at the 200 rung and, on this host, about 90 s per clone-arm worktree at 100,000 files if the clone path is not made faster first (E1).
