# V.1 diagnosis: why the first run was so slow and wrong

Date: 2026-12-06. Companion to [docs/gates/vfs-v1.md](../docs/gates/vfs-v1.md) (the aborted run). Targets in [vfs-v1-targets.md](../docs/gates/vfs-v1-targets.md) are unchanged.

**[measured]** means I measured it, in-process, on this machine (macOS 26.6.2, arm64, Apple Git 2.50.1, Rust 1.97.1). **[inferred]** is my reasoning. **[unverified]** needs the `--diagnose` run, because it needs a real mount, which my shell cannot read.

Caveat on timings: during these measurements the machine was heavily loaded by other workers (load average 30 to 41), so wall-clock numbers are noisy. I compare **process CPU per operation** where I can, and run the old and new code alternately.

## Short answer

Two defects in **our stack** explain the first run, and neither is a limit of NFS:

1. **A descriptor-limit bug in our server.** It cached open files and ran out of descriptors under the macOS default limit of 256. Reads then failed with an NFS I/O error, and Git reported files as modified. Reproduced in-process (335 of 400 reads failed, 0 after the fix).
2. **A quadratic cost in the `nfsserve` library** (version 0.11.0). On every request it swept all transactions of the last 60 seconds under one global lock. At ten connections the CPU per operation was 4 to 10 times higher, and the wall time 10 to 50 times higher, than after patching.

Both are fixed in `vfs/` and covered by tests. **Neither fix is proven against a real mount yet.** Whether NFS loopback can meet **1.5x of plain Git for `git status`** is a separate question and it looks hard: see "The technology question".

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
- READDIRPLUS: [measured] 44 directories in one reply each took 49 to 123 ms in total (1.1 to 2.8 ms per directory, 682 kB of replies). This is a floor for any tree walk through this server.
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

### 4. Soft-mount timeouts turning load into EIO: **no evidence for it**

[inferred] The first run recorded no status stderr, no non-zero exits and no timeouts, and a soft mount fails a call only after about 15 s (`timeo=50` is 5 s, 3 retries). In-process, the worst single operation under unpatched ten-connection load was 0.5 s. Cannot be excluded for the real run. `--diagnose` records errors by NFS status and Git's stderr.

### 5. Client attribute caching and RPC counts: **[unverified]**

Needs a real mount. `--diagnose` records `nfsstat -c` before and after, which gives the macOS client's RPC counts by type.

## The technology question

"Our implementation or a technology limit?" **Both, in different parts.**

- The *slowness and wrongness of the first run* are implementation defects (our descriptor handling, plus a library defect). Not NFS.
- The *1.5x target for `git status`* is a different matter. [inferred, from the numbers above] Plain Git took **25 ms per view** (0.253 s for ten views, sequential, [measured in the first run]). A clean `git status` over NFS needs the client to learn the attributes of 4,324 files and 44 directories. Even if READDIRPLUS supplies all of them, the server-side floor I measured for READDIRPLUS alone is 49 to 123 ms per tree, which is 2 to 5 times the entire plain `git status`. Any lookup the client attribute cache cannot answer costs one loopback RPC of 30 to 100 us against about 2 us for the same `lstat` on APFS. So I expect the NFS loopback `git status` to land well above 1.5x of plain Git (likely several times) however well it is implemented. This is a prediction, not a result. A corrected run decides it, and the target stays fixed.
- The build target (1.3x) and scan target (1.5x) are different: they are dominated by compile time and by reading file contents. Their NFS cost is unmeasured.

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
