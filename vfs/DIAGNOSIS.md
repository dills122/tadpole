# V.1 diagnosis: why the first run was so slow and wrong

Date: 2026-12-06. Companion to [docs/gates/vfs-v1.md](../docs/gates/vfs-v1.md) (the aborted run). Targets in [vfs-v1-targets.md](../docs/gates/vfs-v1-targets.md) are unchanged.

**[measured]** means I measured it, in-process, on this machine (macOS 26.6.2, arm64, Apple Git 2.50.1, Rust 1.97.1). **[inferred]** is my reasoning. **[unverified]** needs the `--diagnose` run, because it needs a real mount, which my shell cannot read.

Caveat on timings: during these measurements the machine was heavily loaded by other workers (load average 30 to 41), so wall-clock numbers are noisy. I compare **process CPU per operation** where I can, and run the old and new code alternately.

## Short answer

Two defects in **our stack** explain the first run, and neither is a limit of NFS:

1. **A descriptor-limit bug in our server.** It cached open files and ran out of descriptors under the macOS default limit of 256. Reads then failed with an NFS I/O error, and Git reported files as modified. Reproduced in-process (335 of 400 reads failed, 0 after the fix).
2. **A quadratic cost in the `nfsserve` library** (version 0.11.0). On every request it swept all transactions of the last 60 seconds under one global lock. At ten connections the CPU per operation was 4 to 10 times higher, and the wall time 10 to 50 times higher, than after patching.

Both are fixed in `vfs/` and covered by tests. The one-view diagnose run on a real mount (status 0.89 s, then 0.04 s, both clean, no open failures) supports the descriptor fix. **Neither fix is proven with ten views or under concurrency yet.** Whether NFS loopback can meet **1.5x of plain Git for `git status`** is a separate question and it is undecided: see "The technology question".

## Hypotheses, in the order the orchestrator gave them

### 1. Server-bound per-operation cost: **confirmed, but in the library, not in our code**

[measured] `tpv1-bench` (in `vfs/src/bin`, no mount) on a 4,300-file tree:

| Layer | What it measures | Cost per operation |
|---|---|---|
| 1. `PassthroughFs` called directly | our code only | 0.14 to 0.8 us for lookup and getattr, 10 to 18 us for lookup, getattr and a full read (includes opening and reading the file) |
| 2. NFSv3 over 127.0.0.1 TCP, one connection | our code plus `nfsserve` plus a minimal client, no macOS client | 30 to 60 us process CPU per op (stat-walk), 44 to 130 us (with reads), unpatched and patched alike within noise; p50 latency 37 to 87 us |
| 2. same, **ten connections, unpatched `nfsserve`** | | **241 to 253 us** CPU per op (stat-walk), **480 to 527 us** (with reads); wall 19 to 36 s and 88 to 102 s for 86,000 and 129,000 ops |
| 2. same, ten connections, **patched** | | 43 to 60 us (stat-walk), 51 to 64 us (with reads); wall 1.1 to 2.6 s and 1.8 to 3.7 s |

Three unpatched and three patched runs, alternating, same machine state (raw lines in the PR). Single-connection numbers are the same within noise.

Cause [measured by reading the code and by the unit test]: `nfsserve/src/transaction_tracker.rs` runs `housekeeping`, a `HashMap::retain` over every transaction of the last 60 s, **on every request**, under one lock shared by all connections. Cost per request grows with the request rate, so total cost is quadratic. A unit test that sends 20,000 trivial requests through the tracker took 6.5 s before the patch (it fails its assertion) and 0.0 s after.

Fix: a vendored copy of `nfsserve` 0.11.0 under `vfs/vendor/nfsserve` (BSD-3-Clause, LICENSE kept, `PATCHES.md` lists the one change) sweeps at most once per second. Upstream should get the same fix; I did not file it.

Relation to the real run [inferred]: 105 CPU-seconds per `git status` round at about 500 us per operation is about 210,000 operations, which is plausible for ten views of 4,324 files (LOOKUP, ACCESS, GETATTR and READ each). I could not count the real operations, because the first run had no counters. `--diagnose` now records them.

Specific suspects from the brief, [measured] or read in code:
- Blocking `std::fs` calls inside async handlers: yes, all of them are blocking. Measured cost is 0.14 to 18 us per call, so it is not the problem at this scale. It would matter under slow storage or many concurrent first reads. Not changed.
- `Mutex` on the fd map, `RwLock` on the node table: layer 1 with ten concurrent tasks sustains 2.8 to 4.7 million stat-walk ops per second, so no contention problem.
- Per-read `File::open`: the cache avoids it; see hypothesis 2.
- READDIRPLUS: **[withdrawn]** An earlier version of this file said one reply per directory for 44 directories took 49 to 123 ms in total and called that a floor for any tree walk. That was wrong. Those wall times came from a minimal TCP client under a machine load of 30 to 41, after earlier traffic, and they are not a floor. Git's own trace2 of the real diagnose run shows `read_directory` took 27 ms for the whole tree on a cold first status, and the second status took 40 ms in total with about 4 RPCs, because the client caches directories and attributes. See "Corrections" below.
- Tokio worker threads: the default runtime uses one per CPU (10 on this machine). The server is not thread-starved.

### 2. The `status not clean` failures: **confirmed as a descriptor-limit bug**

[measured] Test `vfs/tests/fdlimit.rs` lowers `RLIMIT_NOFILE` to the open count plus 64 and reads 400 distinct files. Before the fix: **335 of 400 reads failed** with `NFS3ERR_IO`, the first at file 65. After the fix: 0 of 400.

What was wrong [measured in code]: the server kept every opened file in a cache that was cleared only at 2,048 entries, while the macOS default soft limit is 256 (the first run's server ran in Terminal, where `ulimit -n` is normally 256 [inferred, `ulimit -n` was not recorded]). So `File::open` failed with EMFILE after about 236 files plus the server's own descriptors, and `io_err` turned it into `NFS3ERR_IO`.

It matches the first run's data [measured and inferred]: in view 0 the first failure is the 237th file in index order, every pass; views 1 to 9 fail from the first file because the full cache never evicted. (The brief estimated 2,048; it is about 236, because the limit that bit is 256, not the cache size.)

`read` loops until it has `count` bytes or EOF, so short reads are not the cause [measured in code and by the offset and EOF tests].

Fix: the soft limit is raised to `min(hard, 10240)` at startup (`raise_nofile_limit`, value reported in the ready file); the cache is a bounded first-in-first-out cache of at most a quarter of the soft limit (8 to 1024); on EMFILE or ENFILE the cache is cleared and the open retried once; failures and their errno are counted.

[unverified] That an `NFS3ERR_IO` makes the macOS client return EIO and Git print ` M` for unreadable files. It fits the data; `--diagnose` captures Git's stderr and the server's error counts by NFS status.

### 3. Index stat data: **not supported as a cause** [inferred], to be checked by `--diagnose`

The NFS views' indexes come from `git read-tree`, so they hold no stat data. The first `git status` must read every file, find it clean and write the refreshed index (outside the mount, so writable). The server reports a stable `ino` (view base plus the real inode) and real `mtime`, `ctime`, `size`, `uid`, `gid` and `mode`, so later statuses should compare stat data only. The first run could not show this working, because the failing reads kept every file looking modified, so no index entry was ever refreshed. That alone explains why NFS time never dropped after the first pass. `--diagnose` runs `git status` twice if the first is fast enough: the second pass shows whether the refreshed index is used. `dev` changes on every new mount, which would make the first status after a remount re-read, but not later ones [inferred].

### 4. Soft-mount timeouts turning load into EIO: **not excluded**

[measured] The first run recorded no status stderr, no non-zero exits and no timeouts of its own. A soft mount fails a call only after about 15 s (`timeo=50` is 5 s, 3 retries). [measured] `nfsstat -c` in the diagnose run shows `TimedOut 1120` both before and after it. That counter is for the whole machine since boot and is not attributed to this work, so it neither shows nor excludes soft-mount timeouts during the first run. The earlier wording "no evidence for it" ignored it. The corrected run records the per-pass `nfsstat -c` delta of `info.TimedOut`, which will show any timeout during a pass.

### 5. Client attribute caching and RPC counts: **[unverified]**

Needs a real mount. `--diagnose` records `nfsstat -c` before and after, which gives the macOS client's RPC counts by type.

## The technology question

"Our implementation or a technology limit?" **Both, in different parts.**

- The *slowness and wrongness of the first run* are implementation defects (our descriptor handling, plus a library defect). Not NFS.
- The *1.5x target for `git status`* is still undecided. [measured, one view, single observations] The diagnose run's second `git status` took 0.04 s against about 0.025 s per view for plain Git in the first run: about 1.6x, but from different runs, with 10 ms resolution and one observation, so it is neither a pass nor a miss. Trace2 shows where the first status spends its time: 85.6 ms preloading 4,324 lstats, 752.8 ms refreshing the index (a full read of every file, because the index came from `read-tree`), 27.0 ms in `read_directory`, 1.3 ms writing the index, 0.871 s in total. [inferred by the reviewers, not mine] That is about 85 us per RPC (ACCESS plus READ per file), against 24 us of server handler time per READ: the rest is transport, `nfsserve` dispatch and the macOS client. A warm status needs almost no RPCs. The cost sits in cold paths (first touch, attribute expiry, first opens). A corrected run decides; the target is unchanged. The earlier claim here that a clean status would "land well above 1.5x however well it is implemented" is withdrawn.
- The build target (1.3x) and scan target (1.5x) are different: they are dominated by compile time and by reading file contents. Their NFS cost is unmeasured.

## Corrections after the two final reviews (2026-12-06)

The diagnose run of 2026-12-06 (one view, two statuses) and two independent reviews showed these overclaims in the first version of this file. They are corrected above where they stood; this list is the record.

- **The READDIRPLUS "floor" of 49 to 123 ms per tree is withdrawn** (see hypothesis 1). Trace2: `read_directory` 27 ms cold; the second status 40 ms in total.
- **"20,777 server operations" was not an RPC count.** It came from a stale once-a-second snapshot of the server's counters, read right after the statuses and again 25 ms later (so the two copies were identical), and it counted internal file-system method calls (`nfsserve` calls `getattr` internally twice per LOOKUP, and once per READ and per ACCESS), not requests on the wire. The real count over both statuses was **13,172** requests (the `nfsstat -c` `Requests` delta, machine-wide: Lookup +4,421, Access +4,371, Read +4,315, Rdirplus +46, Readlink +10, Getattr +4, a few others). The per-method means of 0.16 to 24 us time only the handler body; they exclude decoding, dispatch and the socket. The server now counts per procedure at dispatch, separately from handler time, and writes snapshots synchronously on SIGUSR1 with a sequence number; the periodic writer is gone.
- **`TimedOut 1120` is not attributed** (hypothesis 4).
- **The first run's cost per RPC.** [inferred by the reviewers from the nfsstat counters] About 172,000 RPCs per aborted pass at 106 CPU-seconds is about 0.62 ms per RPC, which matches the quadratic tracker.
- **The tracker fix was partial.** The sweep once per second still scanned every entry under one lock, in-progress entries never expired, and duplicates were silently dropped. It is replaced (see `vendor/nfsserve/PATCHES.md`): only in-flight requests are remembered, bounded, expiring, no sweep per request.
- **The descriptor fix was partial.** EMFILE now maps to `NFS3ERR_JUKEBOX`, the cache is keyed by source inode and shared by all views, evicted files close outside the lock, and outstanding opens (not only cached ones) are budgeted. Tests: `fdlimit_before.rs` (limit lowered before the file system is built, 16 concurrent readers), `fdlimit_after.rs`, `fdbudget.rs`.
- **`tpv1-bench.rs` caveats.** Its "us/op wall" for several connections multiplies the aggregate wall time by the number of connections, so it is not a service time. The ten connections share one warmed view, unlike ten view-specific caches. The raw A/B lines are in `vfs/results/bench-ab-20261206.txt`.

## What a corrected run should look like

1. **Run `run-v1.sh --diagnose` first** (about 4 minutes in total, 3 mounted). It answers items 3 to 5 and tells whether the fixes work on a real mount: expect status #1 to finish, with zero lines of output, zero errors, and zero file-open failures.
2. Only if that is clean, run the full `run-v1.sh`. The harness now stops a workload when one NFS pass takes more than 100 s and records it as too slow, so the run cannot sit for 39 minutes. It also writes partial results after every trial, so an interrupt leaves a summary, and it keeps Git's stderr.
3. The dry-run time estimate is a guess, because the dry run never touches NFS. Treat the printed estimate as a lower bound.

## What changed in `vfs/` (all tests first where a test was possible)

- `tests/fdlimit.rs`: failed before (335 of 400), passes after.
- `vendor/nfsserve`: tracker test failed before (6.5 s for 20,000 requests), passes after. Two further tracker tests keep retransmission detection and expiry.
- `src/lib.rs`: descriptor cache bounded and EMFILE-safe, per-operation counters and latency, errors by NFS status.
- `src/bin/tpvfs.rs`: raises the descriptor limit, `--stats-file`, reports limits and threads.
- `src/bin/tpv1-bench.rs`: the in-process benchmark used above.
- `harness/v1.py`, `scripts/run-v1.sh`: `--diagnose`, `setup --light`, stderr capture, partial-result checkpoints, slow-pass stop.

## The corrected run: controls and predictions, fixed before it runs

Owner decision 2026-12-06 (docs/brief.md). The targets in [vfs-v1-targets.md](../docs/gates/vfs-v1-targets.md) are not changed: `git status` at most 1.5x, build at most 1.3x, editor scan at most max(1.5x, plain + 250 ms), all in both modes. A miss is a result.

**Run controls** (they bound the run; they do not redefine the targets; implemented in `vfs/harness/v1.py`, tested in `vfs/harness/test_*.py`):
- Preflight on one view before anything is timed: status 1 clean, status 2 at most 3x the plain single-view time, zero open failures, no errors besides NOENT, index with stat data afterwards. In a full run it also projects the sample from single-view timings and stops BEFORE starting if it cannot fit the budget.
- Hard limits: 30 s per status pass, 60 s per scan pass, 120 s per build pass, 15 minutes in total, 90 s for cleanup. A hit stops the whole run as incomplete.
- The first unexpected I/O error, dirty status, checksum mismatch or timeout stops the whole run (all recorded first).
- After the warm-ups and 3 trials per mode, an NFS median above 2x the limit records NOT MET for that workload and moves on. One NFS pass above 10x the plain median plus 2 s stops that workload (NOT MET, incomplete).
- Aborted samples are incomplete, never passing. No retry-to-pass.
- Timers run from the first process launch to the last exit. Target-directory creation and removal, output validation and counter snapshots are outside the timed window, identically in both arms. Each build trial uses a fresh `CARGO_TARGET_DIR` created before the timer.
- Both arms are observed the same way (child CPU and `nfsstat -c` before and after every pass; no `ps` sampler). Server CPU and RPC counts come from synchronous snapshots at the pass boundaries. Kernel NFS client time is not attributed to anyone.
- Informational, ungated, no baseline: `cargo check` (S mode), a cold-client remount of the same server and source with the refreshed index, and a revisit after 65 s idle (attribute-cache expiry). They are not compared with an invented cold-APFS baseline.

**Predictions** (labelled predictions; nobody tunes to them): warm `git status` 1.3 to 2.0x in S and 1.5 to 3x in C; scan 1.3 to 8x, the likeliest miss; build 1.0 to 1.5x; server RSS stays bounded after the tracker fix; zero correctness failures. The reviewers put 70% on warm status within 2x and 35% on all three targets met.

**Decision rule** (owner, fixed now): all three targets met in both modes with zero correctness failures and complete telemetry means Track V continues with a bounded V.2 durability prototype (a handle scheme and an in-process kill and restart test, not promotion). Anything else parks Track V behind FSKit, and the docs say the NFS route was tried twice. The orchestrator applies the rule.

**Rehearsal.** `scripts/run-v1.sh --rehearse --yes` runs the whole flow with a real server but replaces each mount by a plain copy of the tree. It exists to test the harness without mounting. Its output carries a REHEARSAL banner, records `rehearsal: true` in the provenance, and prints no verdicts or decision-rule inputs, and `run-v1.sh` refuses a `TPV1_REHEARSAL` variable that arrives without the flag.

**Outcome.** The corrected run met all three targets in both modes with zero failures; the numbers, the caveats and what V.1 does not establish are in [docs/gates/vfs-v1.md](../docs/gates/vfs-v1.md). The predictions above were pessimistic for status and scan (1.02x and 1.18x; 1.09x and 1.13x) because the gated passes were mostly warm-cache passes.
