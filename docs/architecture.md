# Shared storage across the life of a Git worktree

2026-12-05 · Open design exploration · [Owner direction and sources](sources.md) [S30]

## What we want to achieve

An agent runs its usual Git workflow. Ten worktrees can start from the same revision, diverge, stage changes, switch branches, converge and disappear. We want disk growth to follow the distinct data still in use. Repeated reads, identical checkouts and restored files should add as little duplicate storage as possible. A deleted worktree should release its share of the space without endangering any survivor. The owner can see what consumes space and recover their work if the storage service fails.

This is a proposed contract. Neither architecture has been selected. The earlier [study](study.md) measured checkout tools and filesystem primitives. It did not test a managed store or a virtual filesystem of this design. The budget here is one planning pass over both routes and precedents, ending with a common walkthrough and discriminating experiments. No new implementation, mounts or launches.

## The relationship between the two ideas

A virtual filesystem answers **what does a process see when it opens a path?** A central store answers **where do the bytes live and who still needs them?** They can be combined, but each can work independently.

| Layout | What the agent sees | Shared source | What must remain running |
|---|---|---|---|
| Virtual tree over one or more immutable checkouts | Projected paths with private changes layered on top | Frozen directory per base revision, potentially cloned from another base | Mount and any required filesystem service |
| Virtual tree backed by Git objects | Projected paths, bytes decoded when read | Git object database plus optional cache of decoded or transformed bytes | Filesystem service and access to pinned objects |
| Central store with native worktrees | Ordinary files, real directories and a Git administration pointer | Repository-scoped checkout generations, content-addressed files or both | Nothing for basic reads and writes after creation |
| Central store with virtual worktrees | Projected paths with a durable private layer | Shared content and manifests, optionally cached locally | Filesystem service, journal and durable backing storage |

A fifth possibility is to share a store between native and mounted views. This brings two sets of filesystem semantics to test. It is an option, not a requirement.

## Boundary with Git

There are three different versions of a file. HEAD is the committed tree. The index is the staged version, possibly several stages during a conflict. The working view contains current bytes, private deletions and untracked files. Git already owns the first two, object storage, refs, diffs, merges, registration and locking [S1, S23, S24]. Our service manages backing storage and presents the third. It may record changed paths to help reconciliation. No second staging area or text-diff engine is needed.

For example, edit version A to B, stage B, then edit to C. Git must show A→B in the staged diff and B→C in the unstaged diff. Committing B must leave C on disk. A background service that replaces the view with the new HEAD would lose C. A ref update can also occur without a checkout. Never infer the user's intended file contents from HEAD changes alone.

### Where main fits

Resolve main, another branch, or an explicit starting point through Git and pin the actual commit. A worktree can use a snapshot of main as a physical base even when its requested tree differs. Its manifest must resolve those differences before exposing paths. Moving main or editing its checkout never changes another worktree. A requested transfer of uncommitted changes must be explicit and private. If a projected base relies on Git objects outside current reachability, protect them against Git GC, for example with owned refs managed transactionally [S36]. Account for retained history and remove pins only after checking all users.

## Route A · Virtual filesystem

**Layout.** One stable logical root per worktree. Resolve a name first against private entries and deletion markers, then the pinned base. Directory listings merge both layers. A deleted base path needs a persistent marker so it stays deleted after remount. The worktree's .git pointer leads to Git's actual administration directory. Do not overlay the main checkout's .git directory.

**Reads.** Answer directory listings and stat from tree metadata where possible. Supply file bytes from an immutable checkout or decode them through Git, for example using batch cat-file [S35]. Regular file sizes after filters may require materialization before stat. A shared read cache avoids a separate on-disk copy per reader. Test whether Git status, indexing and builds hydrate the whole tree. A cold read can cost CPU, latency or network access if objects are missing.

**Writes.** On the first modifying operation, create a private writable backing file or private extents. For a partial write preserve the untouched bytes. A truncate-to-zero can skip copying the old data. Atomic save is a private temporary file followed by rename. Rename across layers needs a durable namespace update and a marker at the old name. Open handles must continue to refer to the expected file after rename or unlink. Handle writable memory mappings, metadata-only changes, links, locks, fsync and notifications as filesystem operations. Some overlays copy the entire file on write access [S5]. Block-level copy-on-write or a chunk map reduces that cost but increases implementation complexity.

**Restores and convergence.** Treat Git's writes as ordinary filesystem operations. Once a file version is stable, hash it, compare contents and metadata policy, and publish an immutable shared version when it matches. Retain private state for active writers. For large binaries, chunk-level reuse is an optional alternative to whole-file equality. Keep the namespace and open-handle semantics stable during promotion. A base can be compacted later while preserving all effective paths, including private deletions and unstaged data.

**Recovery.** Keep private bytes in durable per-worktree storage outside the mount. Journal namespace changes and retain open versions until safe to collect. A failed mount must fail visibly, never expose an empty directory that Git mistakes for mass deletion. Design an offline export into a normal directory, including ignored and untracked files, modes and symlinks. Preserve the original index separately. Budget space for export.

**Precedents.** Orktree documents the risk of changes bleeding through a live lower checkout [S32]. Cloudflare ArtifactFS demonstrates a Git-backed mount and documents a checkout-transform gap on snapshot-only reads [S31]. Linux OverlayFS and fuse-overlayfs are candidates for a directory-backed route [S5, S32]. On macOS assess macFUSE's FSKit and kernel backends separately, including its documented notification and performance limits [S33]. No such mount was installed or tested here.

## Route B · Central store with ordinary files

**Layout.** Start with the concept of a local store per volume and trust domain. One option is a set of immutable full checkouts keyed by revision and checkout policy. Another is a pool of immutable materialized files addressed by digest, with manifests mapping paths to content and metadata. Multiple revisions then reuse unchanged entries. A third combines a cached full checkout for popular revisions with per-file storage for the rest.

**Materialization.** Git already stores canonical blobs. A filesystem clone needs usable file bytes. Resolve the target attributes and Git configuration, materialize the correct working representation, then publish it atomically. A raw blob ID alone is insufficient [S6, S19]. A lookup key may include repository, blob, path, conversion policy and relevant config. Key actual stored bytes independently by verified digest. Keep permissions and metadata explicit. Non-deterministic or private filter output belongs to the individual worktree unless proven shareable.

**Serving a worktree.** Native APFS clones or Linux reflinks create independent files that initially share physical blocks [S2, S20]. Git must populate the index without rewriting them [S19]. Every path is a real file from the beginning. The kernel manages which blocks split. The manifest can record origin and last verification, but a boolean “linked/real” cannot describe a partially shared file. A literal shared reference that becomes private synchronously on first write needs a filesystem layer. A hard link plus a watcher can expose an edit to siblings before the watcher reacts.

**Keeping it efficient.** Capture lifecycle events and use filesystem notifications as hints. After missed events, reconcile against actual files and Git metadata. Untracked and ignored paths are private by default. On Linux, investigate atomic compare-and-share with FIDEDUPERANGE [S21]. On APFS a clone plus rename can lose concurrent writes or detach an open writer. Require explicit quiescence or a safe filesystem primitive before replacing existing files. Otherwise leave the extra copy and report it. Hash equality is evidence of equal contents, not of physical sharing or safe replacement.

**Recovery.** Native files remain usable when the store is offline. Evicting an unneeded template does not break independent clones [S19]. Rebuild advisory manifests from registration and filesystem state. Reclamation may free less than nominal file size because live clones still reference blocks. A central private store can itself grow indefinitely without retention limits.

## What a manifest and event log would actually do

Proposed schema, independent of database choice.

| Record | Minimum information | Authority |
|---|---|---|
| Worktree | Stable ID, Git common directory identity, worktree admin ID, volume, original base, current view generation, backend, lifecycle state | Git owns registration and refs. Registry cross-checks them. |
| Base manifest | Tree identity, policy version, path, file type, mode, blob ID, optional materialized digest | Immutable description of the initial visible tree |
| Private path | Generation, inherited / private / deleted / redirected, backing object, metadata overrides | Authoritative for a virtual view. Advisory for native files. |
| Shared object | Digest, length, trust scope, location, verified state, pins and leases | Store owns published bytes. Filesystem owns physical extents. |
| Journal | Transaction ID, sequence, operation, old/new generation, intent and completion | Recovery of storage and namespace operations. No user content in logs. |

Use an embedded transactional database such as SQLite with a write-ahead log, or immutable manifests with a small journal. Publish new bytes durably before committing references to them. A database transaction alone cannot atomically commit filesystem operations and Git refs. Reconcile interrupted operations by ID. Garbage collection should trace live manifests, active handles, pins and pending writes, quarantine candidates, then reclaim after rechecking. Never delete private data because a watcher missed a rename or a worktree temporarily disappeared.

## Disk management across both routes

Show separate totals for Git objects, shared materialized data, private edits, generated files, metadata and retained caches. Distinguish logical sizes, measured allocation, estimates and space actually reclaimable. Report peak usage during checkout and builds, plus bytes retained after removal. A small steady-state footprint can still fill the volume during concurrent writes.

Reserve free-space headroom, bound optional caches, coordinate concurrent first reads of the same object, and warn before a burst of checkouts. Evict reproducible unpinned cache data first. Never evict the only copy of a private edit, stage, ignored file or conflict resolution. No system can bound arbitrary new unique writes without admission limits or quotas. Make the user's policy explicit.

Generated files bring two different opportunities. Deduplicating **already produced** identical bytes privately within a trust domain can save disk without skipping a build. Reusing a previous build result **before execution** requires a trustworthy input key. The stale-binary test [S19] rejects blind cache inheritance. It does not reject storage-level deduplication of independently generated data.

[Common walkthrough and swarm agenda](swarm.md) · [Source register](sources.md)

Owner decision [S37] · [Automatic sharing and branch-switch walkthrough](lifecycle.md).
