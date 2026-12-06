# V.1 targets and run protocol (fixed before the run)

Backlog item V.1 in the [backlog](../superpowers/plans/2026-12-05-treepool-mvp-backlog.md). Promotion gate test 2 in the [MVP design](../superpowers/specs/2026-12-05-treepool-mvp-design.md). Mechanism chosen in [vfs-mounts.md](vfs-mounts.md): NFS loopback. Results go in `vfs-v1.md`, which does not exist yet.

This file is committed before any V.1 code is written or any number is measured. It contains no measurements. **A target is not changed after numbers exist. A miss is a result.** If the protocol turns out to be unworkable, the deviation is recorded in `vfs-v1.md` under "Deviations" and this file stays as committed.

## Targets

Ratio = median of the NFS arm divided by median of the plain-Git arm, same workload, same mode, same fixture. A target is met when the ratio is at most the limit. Equality passes.

| Workload | Limit | Status |
|---|---|---|
| `git status` | 1.5x plain Git | Owner decision, 2026-12-05 [S86], recorded in the [brief](../brief.md) entry "V.0 mount study: owner answers" |
| Real build | 1.3x plain Git | Owner decision, 2026-12-05 [S86], recorded in the [brief](../brief.md) entry "V.0 mount study: owner answers" |
| Editor-style scan | 1.5x plain Git | **Provisional.** Orchestrator proposal, not an owner decision (see [S86] and the same brief entry). Owner to confirm. It is applied as written until the owner changes it, and any change is recorded with its date rather than edited in here |

## What is compared

- **Plain arm.** Ten ordinary linked worktrees (`git worktree add --detach`) of one pinned commit, in one disposable temp directory on the APFS Data volume.
- **NFS arm.** Ten read-only NFSv3 loopback mounts of the same pinned tree, served by one server process, each mounted at its own path in the same temp directory (same volume as the plain arm). Each view has its own git dir outside the mount (a linked-worktree admin directory of the same repository), so Git's index, `index.lock` and refresh writes never touch the mount.
- Both arms use the same repository, the same commit, the same Git binary, the same environment and the same tool versions.
- The NFS arm is **read-only**. Writes (V.2) are out of scope, so this measures read, stat and readdir cost only. A write layer will add cost this run cannot see.

## Fixture definition

Generated deterministically by a script in `vfs/` from a fixed seed, into a disposable temp directory, as one commit on `main`. Secret-free. No network access is needed to build it.

1. **BuildHeavy-style crate.** A Rust crate `fixture-build`, no dependencies, `[profile.release] opt-level = 1`, 300 modules `src/m0000.rs` to `src/m0299.rs` of 12 arithmetic steps each, a `src/main.rs` that chains them and prints a checksum, a `Cargo.lock`, and a `.gitignore` for `target/`, `out/` and `*.log`. This follows the shape of the `BuildHeavy` kind in `crates/conformance/src/fixtures/kinds.rs` (Standard scale: 300 modules, 12 steps). It is a reimplementation inside `vfs/`, because `vfs/` is not a member of the root workspace and may not depend on it, so it is not byte-identical to that fixture. The generator computes the expected program output.
2. **Bulk tree.** `bulk/dNN/fNNNN.txt`: 40 directories of 100 text files each (4,000 files), each between 1 KiB and 16 KiB, content derived from the seed.
3. **Modes and links.** 10 executable shell scripts under `bin/` (mode 0755) and 10 relative symlinks under `links/` pointing at files inside the tree.
4. Total about 4,330 tracked files in about 45 directories. No submodules, no LFS, no ignored files in the pinned tree, no case-colliding or non-ASCII names (those are probed separately, see Semantics).

The commit id, file count and byte count are recorded in `vfs-v1.md`.

## Workloads

1. **`git status`.** `git status --porcelain` in every view. Expected output: empty. Any output is a correctness failure.
2. **Real build.** `cargo build --release --offline --locked` with `CARGO_INCREMENTAL=0`, a clean target directory per view, and a pinned toolchain (`RUSTUP_TOOLCHAIN=1.97.1`). The target directory is **outside the mount in both arms**, so only source reads cross the mount. **Limitation, stated up front:** this does not measure build output, object-file or mixed read and write traffic through the mount. It measures source discovery and read cost only. Expected result: the binary prints the generator's checksum. A different checksum or a failed build is a correctness failure.
3. **Editor-style scan.** One single-threaded tool (`tp-scan`, in `vfs/`), which walks the view without following symlinks, skips `.git`, does `lstat` on every entry, reads every regular file completely in 64 KiB reads, and does `readlink` on every symlink. It prints entry count, byte count and a hash of all contents in sorted order. The hash must be identical in every view of both arms, otherwise it is a correctness failure.

## Run protocol

- **Modes.** Each workload runs in two modes: **C (concurrent)**: all ten views at once, value is wall time from the first launch until the last finishes. **S (sequential)**: the ten views one after another, value is wall time of the whole pass. C is the closest match to ten agents working at once. S isolates per-operation cost. **A target is met only if the ratio is within the limit in both modes.** Both ratios are reported either way.
- **Warm only.** One cold-cache run cannot be reproduced without privilege (`purge` needs root, which is not allowed), so cold timing for the plain arm does not exist, and no cold target is set. Before the measured trials, each workload gets discarded warm-up passes: 2 for `git status` and scan, 1 for build. The warm-up also refreshes each view's Git index. The first pass after each mount is recorded for the NFS arm only, as informational, with no target.
- **Trials.** After warm-up: **9** measured trials per mode per arm for `git status` and scan, **5** for the build (clean target directory every trial).
- **Order.** Arms alternate within each trial index (plain first on even trials, NFS first on odd) to spread machine drift across arms.
- **Reporting.** Per workload, per mode, per arm: median, minimum and maximum of the trial values in seconds. The ratio is median over median. A ratio range is also given, from fastest NFS over slowest plain to slowest NFS over fastest plain. The verdict uses the ratio of medians only. Raw trial values go in the results file.
- **Failures.** A non-zero exit, an unexpected output, an I/O error or a timeout in any trial is recorded as a failure and the trial is not silently repeated. A target with a correctness failure is reported as not met, unless the cause is a harness bug that can be shown to be unrelated to performance, in which case the fix and the full rerun are described under "Deviations".
- **Other measurements** (no targets): mount time per view (ten sequential `mount_nfs` calls, median and range), unmount time, server CPU seconds per workload (from `ps`, 10 ms resolution), server resident memory (sampled every 250 ms, peak per workload), and server start time. Kernel-side NFS client CPU is not attributed to the server and is not measured.
- **Environment.** macOS 26.6.2 (25G83) arm64, Apple Git 2.50.1 (Apple Git-155), Rust toolchain 1.97.1. Versions of every other tool are recorded in the results. Git runs with `HOME` set to a temp directory, `GIT_CONFIG_GLOBAL` and `GIT_CONFIG_SYSTEM` set to `/dev/null`, `LC_ALL=C`, and `core.fsmonitor` and `core.untrackedCache` at their defaults (off) in both arms. No other heavy work is run on the machine on purpose. Background load is not controlled and is noted if observed.

## Mount rules for this run

- **Loopback only.** The server binds `127.0.0.1` on a high port chosen at start. It is not reachable from other hosts.
- **Mount options (fixed):** `ro,vers=3,tcp,soft,timeo=50,retrans=3,locallocks,port=<p>,mountport=<p>`, without `resvport`, so no privilege is needed. All other options (attribute cache timings, `rdirplus`, `rsize`) stay at the macOS defaults. They are not tuned to improve results. If `mount_nfs` rejects an option, the smallest change that lets it mount is made and recorded in "Deviations". It is not a performance change.
- **Soft mounts differ from the production decision.** The owner's decision Q9 is a hard mount with a visible service-down banner (2026-12-05 [S86], [brief](../brief.md)). Soft mounts are used here only so that a dead server cannot hang the tools in this measurement run. With `soft`, a stalled call returns an error after the retries instead of waiting, so a failure under load can appear that a hard mount would hide as a long wait. Hard-mount behaviour on server death is measured in V.3, not here.
- **Privilege.** If `mount_nfs` asks for sudo, a password or any approval, the run stops and reports exactly what it asked for. Nothing is installed or reconfigured.
- **Cleanup.** The mounts live only inside the disposable temp directory. The harness unmounts on normal exit, on panic and on signal, and a separate cleanup script removes any leftovers. The run ends with `mount | grep` showing none of its mounts.

## Semantics probes (findings, no targets)

Run separately from the timing, directly on the passthrough server over a small non-Git directory and compared with the same directory on APFS: symlinks (relative, absolute, dangling), mode bits and the executable bit, file and directory permissions, case behavior (create `a` then look up `A`), Unicode names in NFC and NFD form, long names, empty files, large offsets, mtime and ctime and inode behavior, hard links, extended attributes, and read-only enforcement (writes must fail). Each difference from APFS is recorded as a finding.

## Out of scope for V.1

Writes, copy-up, journal, crash and restart behavior, hard-mount behavior, FSEvents and Spotlight, offline export, space accounting, any installed mount tooling, and any macOS version other than 26.6.2.
