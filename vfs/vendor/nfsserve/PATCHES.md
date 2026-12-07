# Local patches to nfsserve 0.11.0 (Treepool V.1 fork)

Upstream: https://github.com/huggingface/nfsserve (BSD-3-Clause, see LICENSE). Vendored from the
crates.io 0.11.0 source for Treepool V.1 (`vfs/`). Treat this directory as a maintained fork:
every change is listed here, and `diff -r` against the crates.io 0.11.0 source must show only
the files named below. Not filed upstream.

1. `src/transaction_tracker.rs` (rewritten). Upstream remembered every transaction of the last
   60 s, ran a `HashMap::retain` over all of them on **every request** under one lock shared by
   all connections, never expired in-progress entries, and silently dropped both in-progress and
   completed duplicates (a lost reply was never answered). Now:
   - only requests being processed right now are remembered, keyed by (xid, client address
     including the ephemeral port, so effectively per connection);
   - a duplicate of an in-progress request is dropped; a duplicate of a completed request is
     processed again (this server is read-only and idempotent);
   - at most 4,096 entries; an entry older than the retention period (60 s) no longer counts, so
     a cancelled or panicked handler cannot block an xid; no sweep per request, only when full;
   - tests: in-progress duplicate, xid reuse after completion, reconnect, dropped response,
     bounded memory, no per-request sweep.
   **Not a duplicate-reply cache.** Before any write path (V.2) a real bounded reply cache is
   needed, because re-executing a completed write or rename is not safe.
2. `src/dispatch_stats.rs` (new) and two lines in `src/rpcwire.rs`: per-procedure request counts
   and dispatch-to-reply-buffer time, counted where requests are dispatched. Read through
   `nfsserve::dispatch_stats::snapshot_json()`. This is per-RPC cost; the file system's own
   per-method handler time is measured separately in `vfs/src/lib.rs`.

Known, not changed here (see vfs/DIAGNOSIS.md): no local-user authentication, READDIR ignores its
cookie, ACCESS masks EXECUTE, unbounded fragment allocation, `FILE_SYNC` on WRITE.
