# V.1 results: NFS loopback, 10 worktrees

Date: 2026-12-06. Backlog item V.1. Targets and protocol: [vfs-v1-targets.md](vfs-v1-targets.md), fixed before any run and **not changed**. Mechanism: [vfs-mounts.md](vfs-mounts.md). Analysis and run controls: [vfs/DIAGNOSIS.md](../../vfs/DIAGNOSIS.md). The first run (aborted, wrong) is kept at the end as history.

Labels: **[measured]** read from the raw files in [vfs/results/v1-20261206-213637/](../../vfs/results/v1-20261206-213637/) (`results.json`, `results.jsonl`, `summary.md`, `setup.json`, `git-trace2-perf.txt`; the owner's user name and temp paths are replaced by `USER` and `$TMPDIR`). **[inferred]** my reasoning, not observed. **[unverified]** needs a test that was not run.

## Result

The corrected full run finished with status `ok`: 124 passes, **0 failures**, complete telemetry, clean cleanup (`mounts left: 0`), in 567 s of the 900 s budget. **All three fixed targets are met in both modes**, judged on medians over the full trial sets:

| Workload | Mode | Trials plain / NFS | Plain median (min-max) s | NFS median (min-max) s | Ratio of medians | Ratio range | Limit (NFS median at most) | Met |
|---|---|---|---|---|---|---|---|---|
| status | S | 9 / 9 of 9 | 0.755 (0.628-0.870) | 0.773 (0.670-1.001) | 1.02x | 0.77 to 1.59 | 1.133 s (1.5x) | yes |
| status | C | 9 / 9 of 9 | 0.163 (0.133-0.330) | 0.192 (0.147-0.267) | 1.18x | 0.45 to 2.01 | 0.244 s (1.5x) | yes |
| scan | S | 9 / 9 of 9 | 2.739 (2.443-3.114) | 2.997 (2.333-7.087) | 1.09x | 0.75 to 2.90 | 4.108 s (1.5x with a 250 ms floor) | yes |
| scan | C | 9 / 9 of 9 | 1.463 (1.180-1.541) | 1.655 (1.187-2.928) | 1.13x | 0.77 to 2.48 | 2.195 s (1.5x with a 250 ms floor) | yes |
| build | S | 5 / 5 of 5 | 10.625 (10.074-11.922) | 11.483 (10.329-13.026) | 1.08x | 0.87 to 1.29 | 13.812 s (1.3x) | yes |
| build | C | 5 / 5 of 5 | 2.669 (2.268-3.117) | 2.703 (2.050-3.362) | 1.01x | 0.66 to 1.48 | 3.470 s (1.3x) | yes |

[measured] Ratio of medians is NFS over plain Git, same workload and mode. The ratio range runs from the fastest NFS trial over the slowest plain trial to the slowest NFS trial over the fastest plain trial. The verdict uses medians only, as the targets file defines. The editor-scan limit is the owner's decision of 2026-12-06 ([brief](../brief.md)): at most max(1.5 x plain, plain + 250 ms). The limits for status (1.5x) and build (1.3x) are unchanged from the targets file.

**Read this with the caveats below.** The medians pass, but the host was very noisy, the gated passes are warm-cache passes in which the NFS mount carried almost no traffic, soft mounts were used, and several things that decide the larger question are not established by V.1.

## Setup and provenance

- [measured] macOS 26.6.2 (25G83) arm64, Apple Git 2.50.1 (Apple Git-155), rustc and cargo 1.97.1, Python 3.14.6, system `mount_nfs`, `nfsserve` 0.11.0 (BSD-3-Clause) as the vendored fork `vfs/vendor/nfsserve`. Fixture commit `259d3e91de61`, 4,324 tracked files, 34,756,633 bytes.
- [measured] Harness revision `15f13ad` (the head of PR #62 at the time; `vfs_dirty` false). `tpvfs` sha256 `ab8a271f5838...`, `tp-scan` `6ee720c182b2...`. The harness ran in Terminal.app with `ulimit -n` 256; the server raised its own limit from 256 to 10,240 and ran with 10 runtime threads.
- [measured] Mount options `ro,vers=3,tcp,soft,timeo=50,retrans=3,locallocks`, loopback only. Mount of one view took a median 0.021 s (range 0.019 to 0.043 s); unmount 0.026 to 0.122 s.
- [measured] Preflight passed before anything was timed: plain single-view `git status` [0.139, 0.118, 0.053] s; NFS status 1 1.413 s (a full rehash, because the index came from `read-tree`) and status 2 0.053 s. The projection of the whole sample was 445.8 s against 890.6 s remaining.
- [measured] Controls in force: 30 s per status pass, 60 s per scan pass, 120 s per build pass, 15 minutes in total, stop on the first error, futility after 3 trials at 2x the limit, slow-pass stop at 10x plain plus 2 s. None fired. Mode S is the ten views one after another, mode C all ten at once; 9 trials for status and scan, 5 for build, after 2, 2 and 1 discarded warm-ups, with alternating arm order, as in the targets file.

## Every trial

[measured] Values in the order run. The NFS RPC row is the machine-wide `nfsstat -c` request delta for the pass; the server's own dispatch count equals it exactly in all 64 NFS passes, so no other NFS client was active.

| Workload / mode | Arm | Trial values in order (s) |
|---|---|---|
| status / S | plain | 0.755, 0.628, 0.870, 0.757, 0.860, 0.723, 0.787, 0.699, 0.752 |
| status / S | NFS | 0.670, 0.800, 0.692, 0.773, 0.826, 1.001, 0.784, 0.746, 0.675 |
| status / S | NFS RPCs in that pass (`nfsstat -c`) | 12, 10, 19, 12, 19, 11, 12, 16, 14 |
| status / C | plain | 0.133, 0.159, 0.155, 0.156, 0.163, 0.295, 0.251, 0.186, 0.330 |
| status / C | NFS | 0.160, 0.153, 0.237, 0.192, 0.196, 0.267, 0.157, 0.227, 0.147 |
| status / C | NFS RPCs in that pass (`nfsstat -c`) | 11, 10, 13, 11, 11, 11, 20, 12, 12 |
| scan / S | plain | 2.971, 3.085, 2.702, 2.837, 2.443, 2.739, 3.114, 2.738, 2.640 |
| scan / S | NFS | 2.803, 2.718, 7.087, 3.820, 3.109, 2.463, 2.333, 2.997, 3.006 |
| scan / S | NFS RPCs in that pass (`nfsstat -c`) | 35, 1817, 30315, 7872, 42, 36, 36, 42, 46 |
| scan / C | plain | 1.431, 1.501, 1.394, 1.541, 1.531, 1.463, 1.180, 1.475, 1.370 |
| scan / C | NFS | 1.223, 1.836, 1.187, 1.188, 1.655, 2.928, 1.916, 1.716, 1.217 |
| scan / C | NFS RPCs in that pass (`nfsstat -c`) | 122, 1880, 116, 117, 15984, 8954, 12807, 706, 119 |
| build / S | plain | 11.922, 11.355, 10.625, 10.074, 10.546 |
| build / S | NFS | 13.026, 12.049, 11.483, 10.686, 10.329 |
| build / S | NFS RPCs in that pass (`nfsstat -c`) | 6100, 41, 56, 6097, 30 |
| build / C | plain | 2.917, 3.117, 2.669, 2.417, 2.268 |
| build / C | NFS | 3.362, 2.787, 2.690, 2.703, 2.050 |
| build / C | NFS RPCs in that pass (`nfsstat -c`) | 6092, 24, 24, 21, 20 |

[measured] Warm `git status` passes sent 10 to 20 RPCs in total across ten views of 4,324 files each. The macOS client served them from its attribute and directory caches. **So the gated status numbers compare Git with warm client caches, not NFS traffic.** Scan and build passes were warm most of the time too, but some were not: scan passes with thousands of RPCs are partly cache-expired passes. The slowest NFS scan (7.087 s in mode S, trial 3) is the pass with 30,315 RPCs; 3 of 9 scan S passes and 4 of 9 scan C passes sent more than 1,000. Builds sent about 6,100 RPCs in 2 of 5 S passes and 1 of 5 C passes and about 20 to 56 in the rest. The cold cost is in the informational arms below.

## Server and client cost

| Workload / mode | Server CPU per NFS pass (s) | Dispatch RPCs per NFS pass | Peak server RSS (MB) | Client CPU per pass, median (s): plain / NFS |
|---|---|---|---|---|
| status / S | 0.00 to 0.00 | 10 to 19 | 20.7 | 0.49 / 0.79 |
| status / C | 0.00 to 0.00 | 10 to 20 | 20.7 | 0.50 / 0.58 |
| scan / S | 0.01 to 0.89 | 35 to 30315 | 20.8 | 2.26 / 2.25 |
| scan / C | 0.01 to 0.47 | 116 to 15984 | 20.8 | 7.06 / 5.23 |
| build / S | 0.00 to 0.26 | 30 to 6100 | 20.8 | 10.59 / 10.52 |
| build / C | 0.00 to 0.15 | 20 to 6092 | 20.9 | 10.59 / 10.74 |

- [measured] Server CPU is the `tpvfs` process (`getrusage`, from synchronous snapshots at the pass boundaries); client CPU is the CPU of the child tools (git, tp-scan, cargo), measured the same way in both arms. Kernel NFS client time is not attributed to anyone and was not measured.
- [measured] Over all 64 NFS passes the server dispatched 456,888 RPCs. Server errors were 3,214 `NOENT` lookups (Git probing for files that do not exist) and nothing else; zero file-open failures, zero descriptor-cache clears, zero budget refusals; no client timeouts or retries appeared in any pass's `nfsstat -c` delta.
- [measured] Dispatch cost per RPC (decode, handler, encode, reply buffer; not the socket or kernel), from the cold arms: LOOKUP about 3 us, ACCESS 1 to 2 us, READ about 38 us, READDIRPLUS about 70 us. Peak server memory 20.9 MB in every workload: bounded, as predicted.
- [measured] In status mode S the client CPU of the git processes was higher over NFS (median 0.79 s per pass against 0.49 s) while the wall times matched.

## Informational arms: no baseline

These are NFS-only observations, run once each in mode S on ten views after the gated work. They have **no pass or fail and no plain-Git counterpart**: a plain worktree has no mount to make cold, and the harness does not invent a cold-APFS baseline. Do not read a ratio into them.

| Arm (NFS only, mode S, ten views) | Seconds | Client RPCs (`nfsstat -c`) | Notable RPCs | Server CPU (s) |
|---|---|---|---|---|
| Cold client: status after a fresh remount of the same server and source (indexes already refreshed) | 1.865 | 44800 | Lookup 43760, RdirPlus 460, Access 490 | 1.26 |
| Cold client: scan after the remount | 8.413 | 86563 | Read 43130, Access 43230, Fsstat 103 | 3.43 |
| Status after 65 s idle (attribute-cache expiry) | 2.103 | 44709 | Getattr 43703, RdirPlus 460, Access 530 | 0.97 |
| Scan after 65 s idle | 4.619 | 44212 | RdirPlus 460, Access 43690 | 0.94 |

- [measured] First status pass after the mount, before any warm-up: 19.745 s over NFS (ten views; the first status on each view rehashes every file because the indexes came from `read-tree`) against 1.401 s for the plain arm, whose indexes already had stat data. These two are not like for like and are not compared.
- [measured] `cargo check` (mode S, 3 trials, ungated): plain [3.156, 2.931, 2.728] s, NFS [2.997, 3.604, 2.91] s.
- [inferred] What the arms show: after a remount the client needs about one LOOKUP per file (43,760) and one ACCESS and one READ per file for a scan (43,130 reads); after 65 s idle it revalidates about one GETATTR per file (43,703). That is the cost an agent switching to a worktree it has not touched recently would pay, and V.1 does not compare it with anything.

## Semantic findings

[measured] From 48 probes against a small directory served by the same server (listing `semantic probes` in `summary.md` has the raw values):

- Same as the source: directory listings, mode bits (including 0444, 0600, 0000 behaviour), symlinks (relative, absolute, dangling, to a directory), hard links (nlink 2, same inode), empty files, a 255-byte name, a 5 GiB sparse file read at its tail, SHA-256 of a 1 MiB file, read-only `mmap`, `flock` and `fcntl` shared locks (served locally by the client with `locallocks`; nothing reaches the server), case-insensitive lookup (`A.TXT` finds `a.txt`, and creating the variant answers `EEXIST`), and NFC and NFD forms of a name both resolve.
- Read-only is enforced: create, write, unlink, rename, mkdir, chmod, truncate, symlink and link all answer `EROFS`; the source stayed untouched.
- A wrong export token was refused; the server listened on 127.0.0.1 only.
- **Differences and gaps:** `st_ino` on the mount differs from the source (expected: ids combine the view and the inode, and are stable within a run); `st_blocks` is 1 against 8 for a small file; `statvfs` reports placeholder sizes.
- **Finding: running a mode-0755 script from the mount fails with `EACCES`** although its mode bits match the source. [inferred, from the independent review] The server's ACCESS answer masks the execute bit on a read-only export. It does not affect the V.1 workloads (neither the build nor the scan executes a file from the mount), and it is **not fixed**. Anything that runs scripts out of a checkout would hit it.
- **Not measured:** extended attributes. The probe raised `AttributeError` because Python on macOS has no `os.listxattr`: a harness bug, so there is no data either way.

## Host noise

The orchestrator reports a host load average of about 34 during the run, [inferred: other agents' builds and tests were running on the machine]; the harness does not record machine load, so this is not in the raw files. The visible effects [measured]: plain `git status` for ten views took a median 0.755 s here against 0.253 s in the first run (about 3 times slower for the same work), and single plain trials vary by up to 2x within a cell (status C plain 0.133 to 0.330 s). Because the arms alternate within each trial index, both arms were exposed to the same noise, and the ratios of medians are the fairer reading. The ratio ranges show the limit: single trial pairs reached 2.01x (status C), 2.90x (scan S) and 2.48x (scan C), above the limits, while the medians were inside. A quieter machine could move any cell. In addition, I ran local test suites (about 1 to 2 minutes of CPU) in this checkout during the run, which I reported at the time; I cannot separate that from the other load.

## Deviations from the protocol and from the production decision

- **Soft mounts** (`soft,timeo=50,retrans=3`), against the owner's production decision of a hard mount with a visible service-down banner (Q9). A soft mount turns a stall into an error; a hard mount waits. This run measured steady-state speed only. **Hard-mount behaviour on server death is V.3 and was not measured.**
- Harness differences recorded in the section below ("how its harness differs"): server cost from `getrusage` and dispatch counters instead of `ps` sampling, an isolated `HOME`, run controls, and the editor-scan floor. None changes a target.
- The harness that ran is the head of PR #62 before two review fixes (informational passes recorded apart from gated failures; a rehearsal marker). Neither matters here: no pass failed and nothing was a rehearsal.
- The probe for extended attributes is broken (see above). The mount-option string in the provenance shows the template `port={p}`; the real port was substituted at mount.

## Predictions scored

Predictions were fixed before the run ([vfs/DIAGNOSIS.md](../../vfs/DIAGNOSIS.md)). Nobody tuned to them.

| Prediction | Result |
|---|---|
| Warm status 1.3 to 2.0x (S), 1.5 to 3x (C) | 1.02x and 1.18x: **better than the range** |
| Scan 1.3 to 8x, the likeliest miss | 1.09x (S), 1.13x (C): **better than the range** |
| Build 1.0 to 1.5x | 1.08x (S), 1.01x (C): inside |
| Server RSS bounded | 20.9 MB peak: confirmed |
| Zero correctness failures | 0 failures in 124 passes: confirmed |

[inferred] The scan prediction was pessimistic because the passes were mostly warm: the macOS client avoided most RPCs. The cold and idle arms are where the expected cost appeared.

## What V.1 does NOT establish

- **Restart identity and crash behaviour.** File handles carry a random secret chosen at server start; nothing here shows handles that survive a restart, a hard mount recovering, or an acknowledged edit surviving a kill (gate test 3, V.3, and the V.2 durability prototype).
- **Local-user isolation (Q7).** The export token and the handle secret are not authentication. A wrong token is refused, but no second-account test was run and any local process that learns the token can read.
- **Writes.** The whole run is read-only: no copy-up, atomic save, rename, truncate or journal, and no client-cache behaviour under writes.
- **Scale.** 4,324 files in ten views. Nothing at 100,000 files or more, and nothing with more than ten views.
- **Cold-client and after-idle cost versus plain Git.** Measured on NFS only, with no plain counterpart (see above). Agents that switch worktrees will meet these paths.
- **First attachment.** The first status over ten fresh views took 19.745 s because the indexes had no stat data; how the product would seed indexes is open.
- **Execute bit through the mount** fails (finding above), and **extended attributes**, Spotlight, FSEvents and `core.fsmonitor` were not tested.
- **Build output through the mount.** Build output goes outside the mount by design, so only source reads crossed it; mixed read and write traffic is a V.2 question.
- **Hard-mount behaviour**, other macOS versions, other machines, and results on a quiet host.
- Everything in the two independent reviews' open lists (READDIR cookies, hard-link cookies, duplicate-reply cache for writes, request-size limits, path re-resolution) is still open and untouched by this run.

## Decision-rule input

The owner fixed the rule on 2026-12-06 ([brief](../brief.md)): all three targets met in both modes with zero correctness failures and complete telemetry means Track V continues with a bounded V.2 durability prototype (a handle scheme plus an in-process kill and restart test, not promotion); anything else parks Track V behind FSKit. **This file does not apply the rule.** The orchestrator applies it and records the outcome in [brief.md](../brief.md). The inputs, as measured:

| Input | Value |
|---|---|
| All three targets met in both modes (S and C) | **yes** |
| Correctness failures | **0** (124 passes, 64 of them NFS) |
| Telemetry complete | **yes** (0 NFS passes without counter snapshots) |
| Run completed under its controls and cleaned up | yes (566.6 s of 900 s, cleanup ok) |

Caveats for whoever applies the rule: soft mounts; a noisy host; warm-cache gated passes; the exec-bit finding; and the not-established list above.

## What V.2 needs next

- If the rule is applied as "continue": the bounded V.2 durability prototype, a persistent handle scheme (identities that survive a restart, resolved cold) with an in-process kill and restart test, plus the owner's open items: a hard-mount run (V.3), a two-account isolation test (Q7), and the ACCESS execute-bit fix.
- Whatever the rule says, the open review findings above stay open; none of them is a V.1 target.
- A repeat of this run on a quiet host would tighten the ratio ranges; it would not change what V.1 cannot show.

## How the corrected run's harness differs from the protocol text

[vfs-v1-targets.md](vfs-v1-targets.md) is unchanged. The corrected run follows it (workloads, modes, trial counts, alternating arm order, warm only) with these recorded differences, all of them measurement hygiene or run controls and none of them a change to a target:

- **Server cost** comes from `getrusage` of the server at pass boundaries, plus RPC counts taken at dispatch, instead of `ps` sampling during NFS passes only. Both arms get the same child-CPU and `nfsstat -c` observation. Kernel NFS client time is still not attributed.
- **Timed window**: first process launch to last exit. Build target directories are created before and removed after, and outputs are validated after, identically in both arms.
- **Isolated `HOME`**, with `RUSTUP_HOME` and `CARGO_HOME` set explicitly to the existing directories.
- **Run controls** from the owner's decision of 2026-12-06: a preflight that must pass, hard limits per pass and in total, stop-on-first-error, futility and slow-pass stops, 90 s for cleanup. A stopped workload is NOT MET and incomplete, never passed.
- **Editor scan**: at most max(1.5x plain, plain + 250 ms), the floor decided by the owner on 2026-12-06.
- **Extra, ungated arms**: `cargo check`, a cold-client remount and a revisit after 65 s idle.

## First run (aborted, partial, superseded as evidence of the mechanism)

Kept as history, not evidence about NFS loopback: the corrected run above supersedes it. Date: 2026-12-06. Backlog item V.1. Targets and protocol: [vfs-v1-targets.md](vfs-v1-targets.md), fixed before the run and **not changed**. Mechanism: [vfs-mounts.md](vfs-mounts.md). Raw data: [full run](../../vfs/results/v1-20261206-124851.jsonl), [setup](../../vfs/results/v1-20261206-124851.setup.json), [first probe](../../vfs/results/v1-20261206-124537-probe.jsonl).

**Verdict.** This run is **not a valid measurement of NFS loopback**. The owner stopped it with Ctrl-C because it was far too slow. Only `git status` ran. It was thousands of times slower than plain Git **and** wrong: every file in every NFS view was reported modified, in every one of 21 passes. Build and editor scan were never run. Nothing here shows whether the NFS mechanism can meet the targets. What it shows is that this implementation, as run, did not work. Why is analysed in the Diagnosis section below.

Labels: **[measured]** read from the raw files above. **[inferred]** my reasoning, not directly observed.

### What ran

- [measured] Setup: macOS 26.6.2 (25G83) arm64, Apple Git 2.50.1 (Apple Git-155), rustc and cargo 1.97.1, Python 3.14.6, `nfsserve` 0.11.0 (BSD-3-Clause), system `mount_nfs`. Fixture commit `259d3e91de61`, 4,324 tracked files, 34,756,633 bytes, as defined in the targets file.
- [measured] The owner ran `vfs/scripts/run-v1.sh` (full run) in Terminal.app and pressed Ctrl-C. The log's last record is at t = 2,370 s (39.5 min of harness time). The owner recalled about 37 minutes. I use the log. Cleanup reported `mounts left: 0`.
- [measured] Order: `git status` mode S (sequential over ten views), then mode C (ten at once), then scan, then build. The run stopped inside `git status` mode C, so **scan and build never started**.
- [measured] `summary.md`, `results.json` and mount and unmount times were not written, because the run was interrupted. Only the JSONL survived. Mount time is therefore **not measured**.

### `git status` results (the only workload that ran)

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

### Correctness failures

- [measured] **210 failures, all `status not clean`.** Every one of the 10 views in every one of the 21 NFS passes (2 warm-up and 9 trials in S, 2 warm-up and 8 trials in C) printed modified files. No non-zero exit codes and no timeouts. The harness kept only stdout, so **Git's stderr was not captured** and the cause of each ` M` is not in the data.
- [measured] Plain-Git arm: zero failures in all passes.
- [measured] Which files: in all 21 passes, the first file listed for view 0 is `bulk/d02/f0023.txt`. For views 1 to 9 (189 records) it is `.gitignore`, the first file in index order. The listings are truncated at 400 characters in the log, so the full sets are not recorded. [inferred] Views 1 to 9 therefore fail from the very first file, so nearly every tracked file is reported modified there.
- [inferred] Count of files before the first failure in view 0: 3 (`.gitignore`, `Cargo.lock`, `Cargo.toml`) plus 10 (`bin/`) plus 100 (`bulk/d00`) plus 100 (`bulk/d01`) plus 23 (`bulk/d02/f0000` to `f0022`) is 236 files read before the first failure. Add the server's own open descriptors (listener, client connection, standard streams, runtime handles, about 15 to 20) and the total is close to 256, the default macOS per-process descriptor limit. The server caches open files and clears the cache only at 2,048 entries. This fits a descriptor-limit failure. It also explains the later passes: in view 0 the first 236 files hit cached descriptors and read fine, so the failures start at the same file every time. Views 1 to 9 have nothing cached and the cache is full, so they fail from the first file. **This is a hypothesis from arithmetic. It was not confirmed by this run.** See the diagnosis.
- [inferred] Because the ` M` files look modified, Git never refreshed their index entries, so every later pass re-read every file. That would explain why NFS time did not drop after the first pass (S warm-up 51 s and 77 s, then 85 to 124 s). Not confirmed.

### Pass or miss per target

A target is met only if both modes are within the limit and no trial failed ([targets file](vfs-v1-targets.md)).

| Target | Limit | Result | Verdict |
|---|---|---|---|
| `git status` | 1.5x plain Git (owner) | 479.6x (S), 1,651.5x (C); and 210 correctness failures | **Miss**, by orders of magnitude, with correctness failure |
| Real build | 1.3x plain Git (owner) | not run | **Unmeasured** (not passed) |
| Editor-style scan | 1.5x plain Git (provisional) | not run | **Unmeasured** (not passed) |

No number in the targets file was changed after seeing these results.

### Deviations and notes

- **Soft mounts** (`soft,timeo=50,retrans=3`) as planned. They differ from the owner's hard-mount decision (Q9) and are not measured against it. [inferred] Short soft timeouts can turn a saturated server into I/O errors. Whether that happened here cannot be told, because stderr was not captured.
- **The time estimate was wrong.** The dry run printed an estimate of 7 to 10 minutes. The dry run mounts nothing and measures only the plain arm, and the estimate assumed NFS at up to 1.5x plain. The real NFS arm took about 2 minutes per `git status` pass, so the full protocol (11 passes per mode and per arm for status and scan, 6 for build, two modes) would have taken many hours. [inferred] about 11 passes x 2 min x 2 modes for status alone, roughly 45 min, with scan and build on top.
- **The permission wait was too short.** The first probe (`v1-20261206-124537-probe`) timed out after 120 s with exit 4. [measured] The macOS Network Volumes prompt appeared at 12:45:52 and Terminal's entry was created at 12:47:53, just after the wait ended (times from the owner, relayed). Terminal is allowed now. The full run's first read then passed. [inferred] A hidden prompt window needs a wait longer than 120 s.
- The fixture, targets, and protocol are unchanged and as described in the targets file. The `git` view for each NFS mount used a per-view git dir outside the mount, with the index built from `git read-tree` (zero stat data), as in the targets file.

### Diagnosis

Full analysis, hypothesis by hypothesis, with the in-process measurements: [vfs/DIAGNOSIS.md](../../vfs/DIAGNOSIS.md). Summary:

- [measured, in-process] **Descriptor-limit bug in our server.** It cached open files and hit the macOS default limit of 256 descriptors, so reads failed with an NFS I/O error. A test with a low limit failed 335 of 400 reads before the fix and 0 after. The first run's failure point (the 237th file in view 0, every pass) matches this. That the I/O error shows up as ` M` in Git is [inferred] and not yet confirmed on a real mount.
- [measured, in-process] **Quadratic cost in `nfsserve` 0.11.0.** Its transaction tracker swept the last 60 s of transactions on every request under one lock. With ten connections, unpatched: 241 to 253 us CPU per operation and 19 to 36 s wall for 86,000 stat operations. Patched (vendored, one change): 43 to 60 us and 1.1 to 2.6 s. Our own code costs 0.14 to 18 us per operation.
- [measured, one view] After the fixes, a diagnose run on a real mount gave a clean `git status` in 0.89 s (first, with a full rehash because the index came from `read-tree`) and 0.04 s (second), with no open failures. Plain Git took about 0.025 s per view in the first run, so the second status is about 1.6x, but from different runs and with one observation it is neither a pass nor a miss. An earlier version of this section predicted NFS would land well above 1.5x because one READDIRPLUS pass took 49 to 123 ms in-process; that prediction is **withdrawn** (Git's trace2 shows `read_directory` at 27 ms cold, and the in-process figure was inflated by client and load). The corrected run decides, and the target is unchanged.
- [measured, one view] The index with stat data is reused by the second status (client RPC delta of +4 GETATTR). Soft-mount timeouts are **not excluded**: `nfsstat -c` showed `TimedOut 1120` before and after the diagnose run, a machine-wide counter since boot that is not attributed to this work. The server's `20,777 operations` figure in the diagnose summary was a stale snapshot of internal calls, not RPCs; the real count over both statuses was 13,172 requests.

