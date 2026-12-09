> **Names note (2026-12-08, R1).** Product, program, crate and file names in this document are as of its date. The product, the programs and the crates are now called Tadpole (`tadpole`, `tadpoled`, `tadpole-*`); the current names are in [naming.md](../naming.md).

> **Header note (added 2026-12-06).** This is a **greenfield proposal**, copied unchanged below this note from an orchestrator artifact kept outside Git. It was written without reading the repository's measured design. **Where it conflicts with [docs/design/tech-design.md](tech-design.md), the tech design wins**: the protocol stays JSON-RPC `treepool/0` over a Unix socket (not REST `/v1` routes), the clone backend has no mount, unmount, lease, overlay or materialize steps, and a worktree is called a worktree. The owner adopted the name and a subset of the vocabulary only; see [docs/naming.md](../naming.md) for what is adopted, what is not, and what is worth taking later. Nothing in this file is a decision, a plan or a measurement.

---

# Tadpole
## Product identity, domain vocabulary & proposed API design

**Tagline:** More worktrees. Less disk.  
**Status:** Proposed design / engineering handoff  
**Working name:** Treepool → Tadpole  
**Audience:** Maintainers, implementation agents, contributors  
**Date:** December 6, 2026

---

## 1. Product overview

Tadpole is a Git worktree manager backed by a storage-efficient virtual filesystem. It allows developers and automated workflows to create, use, inspect, and clean up independent working environments without eagerly duplicating an entire repository for each one.

The central idea is **shared underlying storage, independent writable workspaces**. A worktree should behave like a normal development directory to Git, editors, build tools, and agents wherever the supported filesystem backend permits. Unchanged content can be shared; modifications remain private to the worktree until explicitly committed or otherwise exported.

Primary use cases:

- Parallel feature development and code reviews.
- Multiple AI coding agents working on separate tasks simultaneously.
- Short-lived test, build, and experimentation environments.
- Large repositories and monorepos where full checkout duplication is costly.
- Repeatable workspace provisioning and cleanup in automated development workflows.

Tadpole is not a replacement for Git, a distributed version control system, or a process/security sandbox. It manages working environments and their storage; Git remains the source of truth for commits, refs, and repository semantics.

### Positioning

> **Tadpole — More worktrees. Less disk.**
>
> A lightweight, virtual filesystem-backed Git worktree manager for parallel development.

Alternative descriptions: "Worktrees without the weight." / "Spawn workspaces, not copies." / "Shared storage. Independent workspaces."

### Design priorities

1. **Correctness first:** Git semantics and user data must remain intact.
2. **Storage efficiency:** Avoid unnecessary materialization and duplication.
3. **Familiarity:** Conventional Git terminology at integration boundaries.
4. **Automation:** Stable machine-readable output and predictable lifecycle management.
5. **Observability:** Explain what is mounted, shared, private, dirty, or reclaimable.
6. **Recoverability:** Survive interrupted creation, cleanup, and daemon restarts without silently losing changes.

This document establishes proposed interfaces and vocabulary, not a statement of existing implementation. No source code has been inspected. Preserve working architecture and adapt the proposed names to actual component boundaries rather than introducing speculative services or rewriting the filesystem.

---

## 2. Canonical naming system

| Name | Role | Plain-language definition |
| --- | --- | --- |
| **Tadpole** | Product / individual workspace | The application; a tadpole is one managed, independently writable virtual Git worktree. |
| **Pond** | Repository management | A managed local Git repository and the collection of Tadpole worktrees associated with it. |
| **Silt** | Shared virtual filesystem | Storage and filesystem substrate responsible for shared content and independent writable views. |
| **Hatchery** | Workspace provisioning | Coordinates creation, preparation, lifecycle transitions, and recovery of worktrees. |
| **Ripple** | Filesystem and lifecycle events | Publishes normalized events about workspaces and relevant filesystem changes. |
| **Clutch** | Batch worktree creation | A related set of worktrees provisioned together, particularly for parallel agents. |
| **Skimmer** | Storage reclamation | Plans and executes safe cleanup of unreferenced or explicitly retired resources. |

### Naming hierarchy

- **Tadpole** is the only product name required for general users.
- **Pond**, **tadpole**, and **clutch** are domain nouns that may appear in the UI and API.
- **Silt**, **Hatchery**, **Ripple**, and **Skimmer** are primarily subsystem names. Expose them when useful for diagnostics or documentation, not as a requirement to learn the product.
- Use **worktree** wherever talking to Git, external tooling, or developers unfamiliar with Tadpole.
- Use title case in prose for subsystem names; lowercase for commands, packages, and field names.
- Do not introduce aquatic names for unrelated utilities, ordinary errors, or every operation.

### Glossary

| Term | Meaning |
| --- | --- |
| Spawn | Create a worktree (informal branding or optional CLI alias). |
| Materialize | Export a virtual workspace into a conventional fully realized filesystem/worktree; proposed future feature. |
| Base | Resolved immutable commit and its filesystem content used as a workspace's starting point. |
| Overlay | Worktree-private writable state, including modifications and deletions. |
| Mount | A usable filesystem path for a virtual workspace. |
| Lease | Optional management record identifying an active consumer; a retention aid, not a security boundary. |
| Reclaim | Remove data proven unnecessary under the retention policy. |
| Dirty | Worktree has Git changes, untracked content, or private filesystem state requiring preservation. |
| Clutch | Grouping of worktrees with a common provisioning request; not a shared write layer. |

A pond is not necessarily a remote URL, and two local clones of the same remote should not automatically be merged into one pond. A clutch is not necessarily tied to one branch or commit. A tadpole is not a branch: branches and workspaces have distinct identities and lifecycles.

---

## 3. Conceptual architecture

```mermaid
flowchart TD
    U["CLI / SDK / UI"] --> T["Tadpole control plane"]
    T --> P["Pond: repository registry"]
    T --> H["Hatchery: provisioning"]
    T --> C["Clutch: batch coordination"]
    T --> K["Skimmer: reclamation"]
    C --> H
    H --> P
    H --> S["Silt: virtual filesystem"]
    K --> S
    P --> G["Git repository"]
    H --> G
    H --> R["Ripple: event stream"]
    S --> R
    K --> R
```

This is a logical decomposition. Modules may be implemented in one process or library. A daemon or local IPC transport is an option where required by the backend, not a requirement for separate microservices.

### Pond — repository management

Owns stable repository identity, registration, canonical paths, references to managed worktrees, repository configuration, and health reporting.

- Discover and register supported Git repositories.
- Resolve repository and workspace identifiers.
- Maintain a registry without taking ownership of the user's original repository.
- Distinguish registry removal from deleting repository content.
- Coordinate repository-scoped Git operations with Hatchery.

### Silt — virtual filesystem and storage

Owns the filesystem abstraction and storage lifecycle, not Git branch policy.

- Resolve shared immutable base content.
- Maintain private writable views and deletion markers.
- Track storage accounting and reference reachability.
- Mount, unmount, and recover virtual views.
- Preserve supported filesystem semantics and report backend capabilities.
- Prevent cross-worktree write bleed-through; preserve private changes through restarts.

The concrete storage mechanism — object deduplication, copy-on-write, reflinks, filesystem-native snapshots, or another backend — is implementation-dependent. Never promise space savings that the backend does not actually provide.

### Hatchery — provisioning and lifecycle

Owns orchestration for individual worktrees.

- Validate repository, ref, branch, path, and backend availability.
- Resolve the starting commit, establish a private view, register required Git metadata, and expose a usable mount.
- Record provisioning progress and recover or roll back partially completed creates.
- Coordinate mount/unmount and removal operations.
- Return a ready worktree only when filesystem and Git invariants are satisfied.

### Ripple — events and observation

Owns normalized lifecycle events and optionally filesystem observations.

- Publish state transitions and operation outcomes.
- Expose event subscriptions with sequence/cursor semantics where feasible.
- Distinguish authoritative lifecycle events from best-effort filesystem watcher events.
- Avoid streaming file contents or secrets in ordinary events.
- Treat watch overflow or missed events as a reason to rescan, not as proof that a workspace is unchanged.

### Clutch — batch orchestration

Owns bounded parallel provisioning, group identity, progress, and per-worktree outcomes.

- Accept a list of independent workspace specifications.
- Reuse shared base content safely where possible.
- Support per-item results, cancellation, and retries.
- Preserve successful worktrees under the default partial-success policy.
- Never share writable overlays among workers.

### Skimmer — reclamation

Owns cleanup planning and execution.

- Identify eligible orphaned or unreferenced storage and explicitly retired resources.
- Protect live mounts, active references, pending operations, private changes, and retained data.
- Provide dry runs, estimated savings, skip reasons, and actual results.
- Revalidate reachability before deletion while coordinating with writers.
- Do not treat Git's object garbage collection as interchangeable with Silt storage reclamation.

---

## 4. Domain model

The following TypeScript-style definitions are language-neutral contract sketches, not a recommendation to rewrite the implementation in TypeScript.

```typescript
type PondId = string;
type WorktreeId = string;
type ClutchId = string;
type OperationId = string;

type WorktreeState =
  | "provisioning"
  | "ready"
  | "unmounted"
  | "removing"
  | "failed"
  | "removed";

interface Pond {
  id: PondId;
  name: string;
  repositoryPath: string;
  defaultRef?: string;
  backend: string;
  createdAt: string; // ISO 8601 UTC
}

interface Worktree {
  id: WorktreeId;
  pondId: PondId;
  name: string;
  branch: string | null; // null for detached HEAD
  baseCommit: string;
  mountPath: string | null;
  state: WorktreeState;
  clutchId?: ClutchId;
  labels?: Record<string, string>;
  createdAt: string;
  updatedAt: string;
}

interface WorktreeStatus {
  worktreeId: WorktreeId;
  state: WorktreeState;
  headCommit?: string;
  dirty: boolean | null; // unknown status is never assumed clean
  mounted: boolean;
  privateState: "none" | "present" | "unknown";
  activeLeases: number;
  warnings: string[];
}

interface StorageUsage {
  logicalBytes: number;
  sharedPhysicalBytes: number;
  privatePhysicalBytes: number;
  metadataPhysicalBytes: number;
  reclaimableBytesEstimate: number;
  measuredAt: string;
  accuracy: "measured" | "estimated" | "partial";
}

interface Clutch {
  id: ClutchId;
  pondId: PondId;
  name?: string;
  worktreeIds: WorktreeId[];
  createdAt: string;
}
```

Use opaque, stable IDs rather than names or mount paths as primary identifiers. Names may change and should be unique within their applicable scope. Report the actual Git hash, not an assumed fixed hash length. Normalize timestamps and express byte counts in bytes; render friendly units only at the presentation boundary.

Storage usage at the pond level must count each physical shared allocation only once. Per-worktree shared figures may overlap and cannot simply be summed to obtain pond totals. Logical usage is the visible file content size; physical usage is actual storage consumed under the backend's defined accounting method. Report uncertainty, sparse allocations, metadata, and unsupported metrics honestly.

### Lifecycle

```mermaid
stateDiagram-v2
    [*] --> Provisioning
    Provisioning --> Ready
    Provisioning --> Failed
    Ready --> Unmounted
    Unmounted --> Ready
    Ready --> Removing
    Unmounted --> Removing
    Failed --> Removing
    Failed --> Provisioning
    Removing --> Removed
    Removing --> Failed
    Removed --> [*]
```

Dirty/clean, mounted/unmounted and lease status are operational attributes, not substitutes for tracking durable private state. Unmounting does not destroy changes. Removal is explicit and blocked when protection conditions cannot be verified. Failed entries must remain discoverable until reconciled. Persist enough operation metadata to determine whether a failed operation can be resumed or must be repaired.

---

## 5. CLI shape

**Recommendation:** Make ordinary commands the canonical interface. Add a small number of thematic aliases only if they add personality without ambiguity.

| Command | Purpose | Owner |
| --- | --- | --- |
| `tadpole init [repo-path]` | Register the current or specified repository | Pond |
| `tadpole pond list` | List registered repositories | Pond |
| `tadpole pond inspect <pond>` | Inspect a repository registration | Pond |
| `tadpole pond unregister <pond>` | Remove registration, not original repository files; refuse while managed dependents exist | Pond |
| `tadpole create <name>` | Create a managed worktree | Hatchery |
| `tadpole spawn <name>` | Optional alias for create | Hatchery |
| `tadpole list` | List managed worktrees | Pond |
| `tadpole inspect <id-or-name>` | Display worktree metadata | Hatchery |
| `tadpole status <id-or-name>` | Report Git and mount state | Hatchery |
| `tadpole path <id-or-name>` | Print the ready workspace path only | Hatchery |
| `tadpole mount <id-or-name>` | Reopen an existing worktree | Silt/Hatchery |
| `tadpole unmount <id-or-name>` | Close the view while preserving state | Silt/Hatchery |
| `tadpole remove <id-or-name>` | Safely remove a managed worktree | Hatchery |
| `tadpole clutch create` | Create related worktrees from a manifest | Clutch |
| `tadpole clutch list` | List groups | Clutch |
| `tadpole clutch inspect <id>` | Inspect per-member outcomes | Clutch |
| `tadpole du` | Report logical and physical storage | Silt |
| `tadpole gc` | Reclaim eligible storage | Skimmer |
| `tadpole events` | Read lifecycle events | Ripple |
| `tadpole doctor` | Diagnose filesystem and Git integration | Cross-cutting |
| `tadpole version` | Show version and protocol compatibility | Core |

### Examples

```bash
tadpole init ~/src/reef
tadpole pond list

# Create a new feature branch from main.
tadpole create auth-refactor --pond reef --base main --branch feature/auth

# Create a detached workspace for review or experiments.
tadpole create review-42 --pond reef --base main --detach

tadpole list --pond reef
tadpole status auth-refactor --pond reef --json
tadpole path auth-refactor --pond reef

tadpole unmount auth-refactor --pond reef
tadpole mount auth-refactor --pond reef

tadpole du --pond reef --json
tadpole gc --pond reef --dry-run
tadpole remove review-42 --pond reef
```

In the proposed create contract, `--base` resolves to a commit, `--branch` creates a new branch at that commit, `--checkout` selects an existing branch, and `--detach` creates a detached HEAD. Treat branch creation, existing-branch checkout, and detached mode as mutually exclusive. The default is a new branch matching the worktree name when no checkout mode is given; validate it as a legal Git ref. Do not silently reset or overwrite existing branch refs. Ref handling should follow native Git restrictions for checked-out branches.

Global conventions:

- `--pond <id-or-name>` selects explicit repository context. Otherwise infer from a recognized working directory; fail on ambiguity.
- `--json` emits machine-readable output on stdout, with logs on stderr.
- `--yes` suppresses confirmations only; it must never bypass data-protection rules.
- `--dry-run` plans mutation where supported. The actual operation must revalidate conditions.
- `--timeout` bounds waiting, not necessarily the lifetime of an already-started background operation. Return operation ID where applicable.
- `--help` documents generated contracts and defaults.
- Do not implement a CLI that changes the caller shell's working directory; use `cd "$(tadpole path ...)"` or provide optional shell integration.
- A distinct explicit destructive action would be needed to discard private changes; keep ordinary removal safe by default.

Proposed stable exit-code classes: 0 success; 1 unexpected failure; 2 invalid input; 3 not found; 4 conflict or unsafe operation; 5 backend unavailable; 6 partial success; 7 timeout/cancelled. Keep error codes in JSON more specific than process exit codes.

---

## 6. Programmatic API shape

Prefer **one control-plane contract** behind the CLI, SDK, and eventual UI. Direct library calls are sufficient in-process; a local daemon API is appropriate if filesystem mounts need a long-running owner. HTTP/JSON below illustrates a versioned contract and is not a mandate to expose a network listener.

### Operations and suggested resource routes

| Method and route | Purpose | Owner |
| --- | --- | --- |
| POST /v1/ponds | Register a repo | Pond |
| GET /v1/ponds | List ponds | Pond |
| GET /v1/ponds/{pondId} | Inspect pond | Pond |
| DELETE /v1/ponds/{pondId} | Unregister an empty pond | Pond |
| GET /v1/ponds/{pondId}/worktrees | List worktrees | Pond |
| POST /v1/ponds/{pondId}/worktrees | Create worktree | Hatchery |
| GET /v1/worktrees/{worktreeId} | Inspect worktree | Hatchery |
| GET /v1/worktrees/{worktreeId}/status | Report state | Hatchery |
| POST /v1/worktrees/{worktreeId}/mount | Mount | Hatchery |
| POST /v1/worktrees/{worktreeId}/unmount | Unmount | Hatchery |
| DELETE /v1/worktrees/{worktreeId} | Safely remove | Hatchery |
| POST /v1/ponds/{pondId}/clutches | Create batch | Clutch |
| GET /v1/ponds/{pondId}/clutches | List batches | Clutch |
| GET /v1/clutches/{clutchId} | Inspect batch and results | Clutch |
| GET /v1/ponds/{pondId}/storage | Storage metrics | Silt |
| GET /v1/worktrees/{worktreeId}/storage | Workspace storage metrics | Silt |
| POST /v1/ponds/{pondId}/gc/plans | Plan cleanup | Skimmer |
| POST /v1/ponds/{pondId}/gc/executions | Execute validated plan | Skimmer |
| GET /v1/operations/{operationId} | Poll operation progress | Core |
| POST /v1/operations/{operationId}/cancel | Request cancellation | Core |
| GET /v1/events?after={cursor} | Read or subscribe to events | Ripple |
| GET /v1/health | Service/backend health | Core |
| GET /v1/capabilities | Available backend features and protocol version | Core |

Listing endpoints should support bounded cursor pagination, filtering and stable order. Keep file paths out of route identifiers and pass repository/mount paths as validated structured input. Keep transport local to the current user unless genuinely remote operation is designed and authorized separately.

### Register a pond

Request to POST /v1/ponds:

```json
{
  "name": "reef",
  "repositoryPath": "/home/developer/src/reef",
  "defaultRef": "main",
  "backend": "auto"
}
```

Registration should be idempotent for the same canonical repository identity, unless incompatible settings need an explicit conflict response.

### Create a worktree

```typescript
type Checkout =
  | { mode: "newBranch"; branch: string }
  | { mode: "existingBranch"; branch: string }
  | { mode: "detached" };

interface CreateWorktreeRequest {
  name: string;
  baseRef?: string;
  checkout: Checkout;
  labels?: Record<string, string>;
}
```

For existingBranch mode, resolve the existing branch tip and reject a contradictory baseRef; for other modes, resolve baseRef or the pond default. Use explicit revision validation and record the resulting commit before provisioning. Never infer whether the caller meant to create or reset an existing branch.

Example request to POST /v1/ponds/pond_123/worktrees:

```json
{
  "name": "agent-auth",
  "baseRef": "main",
  "checkout": {
    "mode": "newBranch",
    "branch": "agent/auth"
  },
  "labels": {
    "owner": "agent-01",
    "task": "auth-refactor"
  }
}
```

Accepted response (HTTP 202 when using HTTP):

```json
{
  "operationId": "op_123",
  "resourceId": "wt_123",
  "state": "queued"
}
```

Operation lookup on completion:

```json
{
  "id": "op_123",
  "kind": "worktree.create",
  "state": "succeeded",
  "result": {
    "worktreeId": "wt_123",
    "mountPath": "/home/developer/.local/share/tadpole/worktrees/wt_123"
  }
}
```

Paths, IDs, and example values are illustrative; actual paths depend on OS and backend. A CLI can wait for completion by default and return the ready workspace as JSON, with an opt-in `--async` returning an operation ID.

### Error contract

```json
{
  "error": {
    "code": "WORKTREE_DIRTY",
    "message": "The worktree has changes that must be preserved before removal.",
    "retryable": false,
    "details": {
      "worktreeId": "wt_123"
    }
  }
}
```

Other codes: INVALID_ARGUMENT, POND_NOT_FOUND, WORKTREE_NOT_FOUND, BRANCH_IN_USE, REF_NOT_FOUND, PATH_CONFLICT, WORKTREE_BUSY, STATUS_UNKNOWN, BACKEND_UNAVAILABLE, OPERATION_CONFLICT, GC_PLAN_STALE, INTERNAL_ERROR.

Map validation to HTTP 400, not found to 404, state conflicts to 409, unavailable dependencies to 503, and unexpected errors to 500 where HTTP is used. A local SDK should expose equivalent structured errors rather than require callers to parse text. Never include secrets, file contents, or raw credentials in error responses.

### Operational conventions

- Use an idempotency key for retried mutation requests; matching key and payload returns the original operation, while matching key with a different payload is a conflict.
- Operations have queued, running, succeeded, partially_succeeded, failed and cancelled states.
- Cancellation is cooperative. It must reconcile intermediate resources, return per-item outcomes, and never blindly discard completed work.
- Durable operation records should survive process restarts if background operations are supported.
- Use versioned DTOs and additive changes for compatible releases.
- Maintain one source of truth for command options and API semantics.

---

## 7. Clutch — parallel agent provisioning

A clutch matters when the consumer is an orchestrator rather than a human: create a group, wait for usable paths, fan out independent tasks, then inspect or retire resources.

Example manifest (`clutch.json`):

```json
{
  "name": "reef-auth-sprint",
  "maxConcurrency": 4,
  "failurePolicy": "keepSuccessful",
  "worktrees": [
    {
      "name": "agent-auth",
      "baseRef": "main",
      "checkout": {"mode": "newBranch", "branch": "agent/auth"},
      "labels": {"owner": "agent-01"}
    },
    {
      "name": "agent-tests",
      "baseRef": "main",
      "checkout": {"mode": "newBranch", "branch": "agent/tests"},
      "labels": {"owner": "agent-02"}
    },
    {
      "name": "agent-docs",
      "baseRef": "main",
      "checkout": {"mode": "newBranch", "branch": "agent/docs"},
      "labels": {"owner": "agent-03"}
    }
  ]
}
```

```bash
tadpole clutch create --pond reef --file clutch.json --json
tadpole clutch inspect clutch_123 --json
```

Recommended default: preserve successful members, report failures individually, allow targeted retry with stable identities, and never roll back completed worktrees that may have acquired changes. Batch membership is metadata, not a transaction across Git refs and filesystem resources. If an all-or-nothing mode is later proposed, define explicit guarantees and recovery semantics before exposing it.

Suggested future lease operations: acquire, renew, release, inspect. A lease expiry may mark a workspace as eligible for review but must never mean its private changes can be deleted. Leases cannot prove that no external process is using a mount.

---

## 8. Ripple — event schema

```json
{
  "schemaVersion": 1,
  "eventId": "evt_124",
  "cursor": "seq_124",
  "type": "worktree.ready",
  "occurredAt": "2026-12-06T21:00:00Z",
  "pondId": "pond_123",
  "worktreeId": "wt_123",
  "operationId": "op_123",
  "data": {
    "mountPath": "/home/developer/.local/share/tadpole/worktrees/wt_123"
  }
}
```

Initial lifecycle event vocabulary:

- pond.registered, pond.unregistered
- worktree.provisioning, worktree.ready, worktree.failed
- worktree.mounted, worktree.unmounted, worktree.removing, worktree.removed
- clutch.started, clutch.completed, clutch.partial_failure
- gc.planned, gc.completed, gc.failed
- filesystem.changed, filesystem.rescan_required (optional backend-dependent)

For durable lifecycle events, prefer at-least-once delivery with event IDs for deduplication, an opaque cursor for resumption, and documented retention. If history is unavailable or the cursor expired, clients should refresh authoritative state. Do not promise lossless or exactly-once filesystem event delivery. Keep payloads compact and typed by event kind.

---

## 9. Skimmer — safe reclamation and storage accounting

Separate workspace removal from physical retention and reclamation. A normal remove should release managed workspace resources only after checking eligibility; GC then reclaims eligible shared storage. Unmount is not removal.

Recommended cleanup flow:

1. Calculate a plan and identify estimated bytes, candidates, and exclusions.
2. Check live mounts, references, operations, protected private state, and retention.
3. Return a plan ID and generation marker so the caller can inspect it.
4. Revalidate conditions when executing; reject or skip stale candidates.
5. Record actual reclaimed bytes and failures; support repeat execution without double accounting.

Example dry-run response:

```json
{
  "planId": "gcplan_123",
  "estimatedReclaimableBytes": 12582912,
  "candidateCount": 4,
  "skipped": [
    {"resourceId": "wt_123", "reason": "ACTIVE_REFERENCE"},
    {"resourceId": "wt_456", "reason": "PRIVATE_STATE_PRESENT"}
  ],
  "requiresRevalidation": true
}
```

Never equate "untracked" with "disposable": build output may be disposable, but secrets, notes and valuable source files may also be untracked or ignored. Unknown dirty state must fail closed for destructive actions. Do not delete the original repository, unrelated Git refs, or external workspace directories.

---

## 10. Engineering guardrails

### Git and filesystem correctness

- Git commands in a managed ready worktree must reach appropriate Git metadata and obey native ref restrictions.
- Preserve ordinary Git behavior for status, diff, add, commit, branch changes, and cleanup, within the explicitly supported contract.
- Keep per-worktree index, HEAD, private modifications and other worktree-local state isolated.
- Immutable backing bytes must not be writable through a worktree view. Ensure deletion, rename, truncation and metadata changes remain local.
- Test real Git behavior rather than depending solely on mocks.
- Define support for executable bits, symlinks, atomic rename, file locking, open handles, case sensitivity, timestamps, fsync, and file watcher semantics per backend.
- Explicitly classify submodules, Git LFS, nested repositories, sparse checkout, ignored files, and platform-specific behavior as supported, unsupported, or planned. Do not silently produce degraded worktrees.
- A worktree's recorded base commit is a provisioning fact; it is not necessarily its current HEAD or the only storage reference after further Git operations.

### Concurrency and reliability

- Synchronize mutations of the same workspace and Git metadata where necessary.
- Bound parallel provisioning and avoid unnecessary repository-wide serialization.
- Journal multi-step operations and reconcile incomplete state on startup.
- Coordinate reclamation with mounting, writes, and reference changes.
- Do not claim durability beyond what the backend can guarantee; validate crash/restart behavior.
- Keep operational logs and metrics useful without exposing repository contents.
- Respect filesystem permissions and canonical path containment; avoid unsafe path resolution.
- A filesystem view is not security isolation between untrusted processes; use a separate isolation mechanism when required.

### Observability

Track create latency, time-to-ready, mount failures, active worktrees, logical/physical usage, shared content reuse, cleanup estimates vs actual savings, operation failures, reconciliation outcomes and event backlog where applicable. Use repository/worktree identifiers for correlation; avoid unbounded metric labels.

### Suggested configuration shape

Configuration format should follow the existing project's conventions. Example only:

```toml
[storage]
backend = "auto"

[provisioning]
max_concurrency = 4

[cleanup]
mode = "manual"
protect_private_state = true

[events]
enabled = true
```

Do not default to destructive automatic cleanup. Make schema version, precedence (defaults, user config, repository config, CLI overrides), and backend capabilities explicit before implementing extensive configuration.

---

## 11. Brand, package and code naming

- Display name: **Tadpole**
- Wordmark: **tadpole**
- Executable: `tadpole`
- Project/repository slug: `tadpole` (subject to availability)
- Tagline: **More worktrees. Less disk.**
- Short description: "Storage-efficient virtual Git worktrees for parallel development."
- Suggested mascot: a small tadpole silhouette with a curved tail; simple enough for a CLI icon and GitHub avatar.
- Visual direction: muted pond green, deep green, and neutral backgrounds. Keep documentation professional and the mascot optional.

Possible internal module organization (adapt to existing language and project layout):

```text
tadpole/
  cli/
  core/
  pond/
  silt/
  hatchery/
  ripple/
  clutch/
  skimmer/
  contracts/
  tests/
```

Package identifiers might be `tadpole-core`, `tadpole-silt`, and `tadpole-cli` where appropriate. Do not publish separate packages merely to reflect subsystem names. A separate Silt library could be valuable if the VFS develops an independent consumer and a stable backend-neutral interface.

Suggested README opening:

> Tadpole creates and manages lightweight Git worktrees backed by shared virtual filesystem storage. Give every feature, experiment, or coding agent an independent workspace without unnecessarily duplicating repository content.

Avoid unsupported claims such as "zero-copy," "instant," "100% Git compatible," or universal platform support until measured and demonstrated. Name, trademark, registry and domain availability have not been checked.

---

## 12. Delivery roadmap and acceptance criteria

### Phase A — Identity and inventory

- Map existing Treepool modules, CLI, config, storage layout, artifacts and tests.
- Decide which existing boundaries correspond to Pond, Silt, Hatchery, Ripple, Clutch and Skimmer.
- Update product-facing branding, README, help and executable naming.
- Preserve compatibility with existing metadata and mounts; use explicit versioned migrations where needed.

### Phase B — Reliable single-worktree contract

- Finalize Pond and Hatchery interface names and lifecycle.
- Expose create/list/status/path/mount/unmount/remove via the existing architecture.
- Standardize IDs, errors, machine-readable output, and protection against destructive cleanup.
- Add real Git and filesystem integration tests.

### Phase C — Storage observability and reclamation

- Define Silt accounting semantics for the actual backend.
- Add storage reporting and Skimmer dry-run/execute.
- Validate reclaim safety against concurrent operations and interruption.

### Phase D — Parallel automation

- Implement Clutch batching and bounded concurrency against the same create primitive.
- Expose operation status and Ripple events for orchestration.
- Add labels, restart recovery, and opt-in leases when needed.
- Consider SDK/local IPC integration based on actual callers.

### Phase E — Future extensions

Materialization/export, dormant worktree policies, additional backends, richer UI, storage migration and orchestration integrations. Keep these outside initial scope unless already implemented or explicitly prioritized.

### Release acceptance checklist

- [ ] Existing repositories and worktrees survive naming/config migrations.
- [ ] Creation yields a usable Git worktree with documented branch semantics.
- [ ] Simultaneous workspace changes do not bleed into other worktrees or the backing base.
- [ ] Removing a dirty, busy, or unknown-state workspace is refused by default.
- [ ] Private changes survive unmount/remount and supported process restart scenarios.
- [ ] Interrupted create/remove/GC leaves recoverable, discoverable state.
- [ ] Storage reports distinguish logical size, physical consumption, sharing and estimates.
- [ ] GC preserves all live references and private state, including during concurrent create.
- [ ] Batch results expose partial failures and ready paths.
- [ ] CLI and API share compatible behavior and structured error contracts.
- [ ] Supported platform and filesystem limitations are explicitly documented.

### Measurement plan

Benchmark the same repository and commit using an ordinary Git worktree baseline versus Tadpole on the actual supported backend. Record cold/warm creation time, physical disk growth for 1/10/50 worktrees, private changes, checkout/status/build behavior, cleanup time, and crash recovery outcomes. Include at least one large monorepo and a repository containing many small files. Use identical workloads and separate Git object sharing from incremental checkout savings. Set concrete performance targets only after baseline data is available.

---

## 13. Handoff instructions for the implementation agent

1. Read the existing repository instructions, architecture, README, code and tests before changing anything.
2. Produce a short current-state mapping: existing module → proposed name → responsibility → compatibility impact.
3. Treat Tadpole branding and the seven canonical terms as the agreed direction; treat CLI/API examples and feature roadmap as proposed contracts requiring reconciliation with the existing implementation.
4. Identify mismatches, already implemented functionality, unsupported assumptions, and design decisions requiring maintainer input.
5. Prefer an incremental rename and interface normalization over wholesale restructuring. Maintain on-disk compatibility or provide a tested reversible migration. Do not rename or delete live mounts, worktrees, or storage as a side effect of branding.
6. Land narrowly scoped changes with tests; keep each phase independently reviewable.
7. Update examples, package metadata, documentation, completion scripts, and user-visible strings together where appropriate.
8. Do not implement speculative daemon, UI, RPC transport, filesystem backend, or separately published packages merely because they appear in this proposal.
9. Verify the relevant Git, filesystem, recovery, and cleanup invariants before declaring a phase complete.
10. Report the actual changes, tests run, limitations, and remaining work. Do not present planned APIs as shipped features.

### Open decisions to settle through repository inspection

- Exact current VFS mechanism, supported platforms, mount ownership and persistence model.
- Which component boundaries already exist and deserve formal names.
- Existing CLI/config compatibility expectations and whether Treepool should remain an alias.
- Whether branch/ref behavior already differs from the proposed contract.
- Whether API consumers need a library API, local IPC, HTTP, or more than one interface.
- Physical storage accounting available from the backend and what can only be estimated.
- Current support for Git LFS, submodules, ignored files, nested repositories and materialization.
- Branding availability across relevant registries and distribution channels.

**Definition of success:** Tadpole has one cohesive identity, a clear domain vocabulary, predictable interfaces for humans and automation, and remains safe and storage-efficient under actual development workloads.
