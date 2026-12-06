# Automatic sharing in a virtual worktree backed by a central store

2026-12-05 · Owner requirement [S37] · Design walkthrough, unimplemented

## The contract

Once equivalent data is safe to share, the system reuses it automatically. No commit, manual cleanup or agent cooperation required. Storage-only changes must preserve visible contents, metadata, open handles, Git state and isolation. Reclaiming physical space can lag behind reusing a stored version. This design assumes one local repository and trust domain, all writes through the mount, and immutable whole-file objects for illustration.

## Three worktrees

Alpha, Beta and Gamma have different branches at commit P. Each has its own HEAD, index, .git pointer and writable namespace [S1]. A, B, C and D denote byte versions of rules.json, with no checkout transforms in this example. The store maps verified content to immutable objects. Each worktree separately maps its path to a file identity, metadata and content generation. Many identities can use the same object.

| Event after reconciliation | Alpha index / working file | Beta index / working file | Gamma index / working file |
|---|---|---|---|
| Start | A / A | A / A | A / A |
| Alpha edits to B, stages, edits to C | B / C | A / A | A / A |
| Beta independently saves B | B / C | A / B | A / A |
| Alpha restores the working file from the index | B / B | A / B | A / A |
| Gamma switches cleanly to an available branch at Q with version D | B / B | A / B | D / D |
| Beta switches to an available branch that changes a different path and retains A here | B / B | A / B | D / D |
| Beta attempts an ordinary switch that would overwrite B with D | B / B | A / B | D / D |

Alpha and Beta share B after restore but have different diffs. Alpha has a staged change and Beta has an unstaged one. Git's index points to Git objects, not store objects. Staging B does not require retaining the store's decoded B forever. It can be rematerialized using the applicable checkout policy. Raw blob equality does not guarantee equal checkout bytes [S6, S19]. Git alone owns these transitions [S38, S39]. Different worktrees can share bytes without sharing a branch.

## Per-file storage transition

1. On a modifying operation, allocate a private writable layer bound to the file identity. Reads see that worktree's latest writes. A partial update can overlay private ranges on the old version. An atomic save replaces a directory entry with the temporary file's identity. Old open handles survive according to filesystem semantics.
2. Track writes, truncates, writable mappings and pending writeback. Mark a generation eligible on writer release or completion of a supported snapshot barrier. A timer, rename, fsync or descriptor close alone cannot prove there is no active mapping or delayed write. Start with the conservative rule of no writers, mappings or pending writes. Retry automatically on state changes and after restart.
3. Pin a stable generation under a short per-file lock and compute its digest outside the lock. Compare the candidate's length and actual bytes on a digest match. Restrict sharing to the configured trust domain. Publish an immutable object durably if needed. Concurrent publication of identical bytes must converge on one verified object.
4. Reacquire synchronization and compare file identity, generation, write eligibility and policy. Reject stale work and requeue if any condition changed. In a journaled metadata transaction, redirect only that generation's content reference. Keep virtual identity, permissions, timestamps and visibility unchanged. An internal rebind must not generate a user-visible save event. The next writer gets a private layer again.
5. Release superseded backing data once no live view, handle, pending transaction or recovery pin needs it. A durable object must exist before publishing its reference. A crash before publication keeps private backing authoritative. A crash afterward permits deferred cleanup. Recovery must distinguish uncommitted writes from acknowledged durable data.

A continuously writable file may remain private indefinitely. A later design could freeze generations and redirect new writes to a new layer while hashing the previous one. This needs a proven barrier including memory-mapped and buffered I/O. Monitor pending bytes and oldest pending generation. Never force a writer closed to reclaim space.

## Branch switch mechanics

Run stock Git against the mounted paths. Its writes, renames, modes, additions and deletions update only the requesting namespace. A deletion hides inherited data with a marker. Unchanged paths keep their backing. A compatible dirty file may carry across. If the default switch would lose local changes, Git refuses [S39]. Explicit merge, conflict stages or discard options remain Git's responsibility.

Do not substitute an entire manifest on a HEAD change. The old pinned base plus private entries can keep describing the effective view indefinitely. Optionally compact against Q later by building a candidate base plus overrides that reproduces exactly the current namespace, preserving all dirty, ignored, untracked and deleted paths. Validate the namespace generation before publishing. On interruption preserve actual writes and Git metadata. Never promise an atomic Git switch or silently roll back concurrent edits.

## Where space still grows

Stock Git may write a whole restored file before the store recognizes it. A future shortcut requires verified checkout semantics and equivalent filesystem behavior. Streaming chunk comparison may reduce temporary writes without predicting Git's intent. Unique edits, Git objects, indexes, temporary files, pinned bases and private generated outputs still consume space.

## Proof obligations for the swarm

Replay the table against ordinary Git. Compare bytes, staged and unstaged diffs, branch, index and return codes at each step. Pause a hash and write again, replace a path during hashing, hold a writable mapping after close, and kill the service before and after publication. Require isolation and no stale rebind. Measure time from last safe write to sharing separately from time to physical reclamation, peak disk and CPU. No latency target or backend has been selected.

[Architecture](architecture.md) · [Swarm agenda](swarm.md) · [Sources](sources.md)
