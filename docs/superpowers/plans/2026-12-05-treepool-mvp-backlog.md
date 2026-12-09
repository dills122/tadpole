# Treepool MVP Implementation Plan

> **Superseded 2026-12-06 by [backlog v2](2026-12-06-treepool-mvp-backlog-v2.md).** This file is kept as written for history. v2 holds the status of every item below, the new items, the fixed Gate 1 numbers and the wave plan; where the two disagree, v2 wins. The swarm rules are in the [swarm charter](../../swarm-charter.md). Owner decisions of 2026-12-06 are recorded in the [brief](../../brief.md) [S87].

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan item by item. Each item below is one task. Work in the item's own worktree or branch. Write the failing test first, then the code. Commit only on your own `ao/` branch and open a PR to main; never merge (see Worker rules and AGENTS.md). ~~Do not stage or commit unless the owner has authorized that slice.~~ Superseded 2026-12-05 [S58].

**Goal:** Ship a macOS menu bar app and local service that lets many Git worktrees share disk on APFS clones, with a parallel VFS track that can become the primary backend if it clears a promotion gate.

**Architecture:** Rust workspace (`core`, `daemon`, `cli`, `git-shim`, `conformance`) plus a SwiftUI app, joined by a versioned JSON-RPC API on a Unix socket and a `StorageBackend` trait. Plain Git is the oracle for every test. Two backends implement the trait: clone (Track 1) and VFS (Track V).

**Tech Stack:** Rust, SQLite (WAL), SwiftUI, APFS `clonefile` and `renamex_np`, libproc, Apple Git 2.50.1 as baseline.

**Spec:** [MVP design](../specs/2026-12-05-treepool-mvp-design.md) at `docs/superpowers/specs/2026-12-05-treepool-mvp-design.md`, and [use cases](../../use-cases.md). Scenario IDs S1–S12 and use cases UC1–UC4 come from the second.

## Global Constraints

- macOS on APFS only. One volume per repository and its store [S53].
- Git owns registration, refs, index, history, merges. We never write the index except through Git commands.
- Ignored, untracked and generated files stay private. Never import arbitrary ignored folders.
- Never delete automatically. Never escalate to force removal automatically or in bulk. A missing path or offline volume is never deletion.
- Every uncertain `git` invocation passes through unchanged before any mutation. No recursion into the shim.
- Logs and journals hold ids, paths already visible to Git and aggregate numbers. Never file contents.
- Numeric disk and latency targets are fixed before a run, never after. Earlier benchmark hurdles stay exploratory [S19].
- Run any research fixture in a disposable directory per [spikes/README.md](../../spikes/README.md).
- Scenario thresholds and release blockers come from [use-cases.md](../../use-cases.md).

## Review Focus

Each line is pinned by a test in the item named in brackets.

1. Paths with spaces, Unicode normalization differences and case-only collisions on case-insensitive APFS [1.2, 1.5].
2. Disk full in the middle of creation or a swap: partial state must be recoverable and visible, never silent [1.5, 1.10].
3. Two agents requesting the same branch name or the same target at once [1.5, 1.8].
4. `rm -rf`, `git worktree remove` or a branch switch happening outside our service while reconcile or re-share is running [2.4, 1.10].
5. A worktree on a different volume, an unmounted volume, or a repository moved after enrollment [1.1, 2.3, 2.4].

## Repository layout (proposed; confirmed by the owner 2026-12-05 [S58]: code lives in this repository)

| Path | Owner item | Responsibility |
|---|---|---|
| `Cargo.toml`, `rust-toolchain.toml`, `scripts/check.sh` | 0.1 | Workspace and the one local check command |
| `crates/core/src/backend.rs`, `types.rs` | 0.2 | Trait and domain types. Frozen after gate 0 |
| `crates/core/src/git/` | 1.3 | Git subprocess wrappers and typed results |
| `crates/core/src/clone/` | 1.1, 1.2, 1.5, 1.9, 1.10 | Clone backend |
| `crates/core/src/classify/` | 4.3–4.5 | Merge, activity and cleanup groups |
| `crates/core/src/space/` | 4.1 | Space accounting |
| `crates/daemon/` | 2.x | Service, registry, reconcile, RPC |
| `crates/cli/` | 2.5 | `treepool` command |
| `crates/git-shim/` | 1.6 | The scoped `git` wrapper |
| `crates/conformance/` | 0.4–0.6, 0.8 and scenario items | Fixtures, oracle, scenario runner, physical measurement (0.8 added 2026-12-05 [S59]) |
| `api/schema.json`, `api/golden/` | 0.3 | RPC schema and golden messages |
| `app/` | 3.x, 4.6, 5.5 | SwiftUI app |
| `vfs/` | V.x | Track V code. Never touches `crates/core/src/clone/` |
| `docs/gates/` | gate items | Recorded gate results |

Two items never edit the same path in parallel. Where an item must touch a frozen file, it opens a change request to the owner of that item and waits.

## Contracts frozen at Gate 0

`StorageBackend` (in `crates/core/src/backend.rs`):

```rust
pub trait StorageBackend: Send + Sync {
    fn id(&self) -> BackendId;
    fn probe(&self, volume: &Path) -> Result<Capability, BackendError>;
    fn create_view(&self, req: &CreateRequest) -> Result<ViewHandle, BackendError>;
    fn inspect(&self, view: &ViewHandle) -> Result<ViewReport, BackendError>;
    fn reshare_candidates(&self, view: &ViewHandle) -> Result<Vec<Candidate>, BackendError>;
    fn reshare(&self, c: &Candidate, exp: &Expectation) -> Result<ReshareOutcome, BackendError>;
    fn estimate_reclaim(&self, view: &ViewHandle) -> Result<ReclaimEstimate, BackendError>;
    fn release(&self, view: &ViewHandle) -> Result<ReleaseReport, BackendError>;
    fn recover(&self, journal: &dyn JournalReader) -> Result<RecoveryReport, BackendError>;
}
```

`ReshareOutcome` is `Shared { bytes } | Skipped { reason: SkipReason } | Failed { error }`. Every skip has a typed reason. `Coverage` is `Managed | Pending { reason } | Missed | Unmanaged | Unknown`.

RPC methods (JSON-RPC 2.0, schema in `api/schema.json`, version string `treepool/0`): `repos.list`, `repos.enroll`, `repos.pause`, `repos.resume`, `repos.remove`, `worktrees.list`, `worktrees.inspect`, `worktrees.remove`, `worktrees.forceRemove`, `cleanup.candidates`, `cleanup.remove`, `settings.get`, `settings.set`, `diagnostics.status`, `events.subscribe`. Exact params and results are pinned by item 0.3 and its golden files.

## Parallel lanes

| Lane | Items | Starts after |
|---|---|---|
| A · Core clone backend | 1.1–1.5, 1.9–1.11 | Gate 0 |
| B · Shim | 1.6 | 0.2, 1.3 |
| C · Conformance | 0.4–0.6, 0.8, 1.7, 1.8, 1.12 | 0.2 (0.8 after 0.5) |
| D · Daemon | 2.1–2.9 | 0.3, then per item |
| E · App | 3.x, 4.6, 5.5 | 0.3 (builds against the stub daemon) |
| F · Guidance | 4.1–4.5 | 1.3, 2.1 |
| G · Removal | 5.x | 4.5, 2.4 |
| V · VFS research | V.0–V.6 | Gate 0 |
| H · Release | 6.x | Phases 3–5 |

---

## Phase 0 · Foundations (0.1 first, then 0.2–0.6 in parallel where dependencies allow, then Gate 0)

Gate 0 ran 2026-12-05 ([gate-0.md](../../gates/gate-0.md)). Item 0.8 was added at that gate and is not part of it: it lands before 1.7 and 1.8.

Phase 0 build is authorized by the owner as of 2026-12-05 [S58]. Later phases are authorized at each gate.

### 0.1 Workspace scaffold and check script
- **Owns:** root `Cargo.toml`, `rust-toolchain.toml`, `crates/*/Cargo.toml`, `scripts/check.sh`, `app/Package.swift`.
- **Produces:** empty crates that compile. `scripts/check.sh` runs `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test --workspace` and `swift build` in `app/`, exits non-zero on failure.
- **Acceptance:** `scripts/check.sh` passes on a clean checkout. Rust toolchain pinned.
- **Depends on:** none.

### 0.2 Domain types and `StorageBackend` trait
- **Owns:** `crates/core/src/backend.rs`, `types.rs`.
- **Produces:** the trait above, `CreateRequest { repo: RepoId, worktree_path: PathBuf, target: Target }` where `Target` is `Detached(CommitId) | NewBranch { name, at: CommitId }`, `ViewReport { coverage, shared_bytes, private_bytes }`, `SkipReason` enum, `BackendError`, a `JournalReader` trait (`fn entries(&self) -> Result<Vec<JournalEntry>, BackendError>`, `JournalEntry { op_id, step, state }`), the types `Candidate`, `Expectation`, `Capability`, `ViewHandle`, `ReclaimEstimate`, `ReleaseReport`, `RecoveryReport`, and an in-memory `MockBackend`.
- **Test:** a `backend_contract` test module generic over `T: StorageBackend`. `MockBackend` passes it. The module is what every backend must pass.
- **Depends on:** 0.1.

### 0.3 RPC schema, golden files and stub daemon
- **Owns:** `api/schema.json`, `api/golden/*.json`, `crates/daemon/src/stub.rs`.
- **Produces:** request, response and notification shapes for every method listed above. A stub that answers each method from golden files.
- **Test:** a schema-validation test loads every golden file. A Swift decoding test in `app/Tests` decodes the same files.
- **Depends on:** 0.1.

### 0.4 Fixture generator
- **Owns:** `crates/conformance/src/fixtures/`.
- **Produces:** `Fixture::build(kind: FixtureKind, dir: &Path) -> Fixture` for `SmallFiles`, `LargeAssets`, `BuildHeavy`, `MultiRevision`, `Transforming`, `Submodule`. Deterministic by seed. Secret-free.
- **Test:** building twice with one seed gives identical tree hashes.
- **Depends on:** 0.1.

### 0.5 Oracle harness
- **Owns:** `crates/conformance/src/oracle.rs`.
- **Produces:** `snapshot(worktree: &Path) -> Snapshot` capturing bytes, modes, index, staged and unstaged diffs, status, branch, and physical allocation. Plus `volume_free_delta()`. JSONL records follow the spike result format.
- **Test:** run it on a plain Git worktree before and after an edit and assert the expected diff fields change.
- **Depends on:** 0.4.

### 0.6 Scenario runner and S1, S2 traces
- **Owns:** `crates/conformance/src/runner.rs`, `traces/s01.toml`, `traces/s02.toml`.
- **Produces:** data-driven traces and `run_trace(backend, trace) -> TraceReport` comparing each step to the oracle.
- **Test:** the plain-Git arm passes S1 and S2 against itself. `MockBackend` fails on purpose, proving the runner catches a mismatch.
- **Depends on:** 0.2, 0.5.

### 0.7 Gate 0 review
- **Status: Gate 0 done 2026-12-05.** Result, frozen commit `1feaec7aae92fc9316fe323750843b5fa3600c75`, evidence and the nine owner decisions are in [gate-0.md](../../gates/gate-0.md) [S59].
- **Depends on:** 0.2, 0.3, 0.6.
- **Action:** the owner reviews the trait, types and API schema. Record the result in `docs/gates/gate-0.md` with the frozen commit. Both tracks start only after this.

### 0.8 Physical extent measurement (added 2026-12-05 [S59])
- **Owns:** `crates/conformance/src/physical.rs`.
- **Produces:** the measurement of shared bytes for the oracle and for conformance. Physical extents come from `F_LOG2PHYS_EXT`. A file whose extents cannot be mapped is classified `Unmeasurable`, never guessed. Ground truth is the free-space delta on an isolated `hdiutil` APFS volume. `st_blocks` is reported only as a labelled allocated-unshared upper bound, never as shared bytes. The measurement stays independent of the production space accounting in item 4.1.
- **Test:** on an isolated `hdiutil` APFS volume, a clone pair and an independent copy of the same file give shared bytes and a free-space delta that agree within an error bound set before the run. An unmappable file reports `Unmeasurable`. Record whether `hdiutil` can create the volume on CI. If it cannot, record that and run the ground-truth test locally only.
- **Depends on:** 0.5. **Lands before:** 1.7 and 1.8. Item 1.5's `inspect` test uses it.
- **Refines, does not replace:** the `physical allocation` capture in item 0.5. Item 0.5's text stays as written.

---

## Phase 1 · Core clone backend (Track 1)

### 1.1 Volume probe
- **Owns:** `crates/core/src/clone/probe.rs`. **Produces:** `probe(path) -> Capability { apfs: bool, clone_ok: bool, volume_id }`.
- **Test:** real clone test in a scratch dir succeeds. A path on another volume or a non-APFS image reports `clone_ok: false`. An unmounted path returns `Unknown`, never an error that deletes anything. **Pins review focus 5.**
- **Gate 0 note (2026-12-05 [S59]):** the trait returns the frozen `Capability { volume, support }`. This item keeps `{ apfs, clone_ok, volume_id }` internally and maps it onto that type. See [gate-0.md](../../gates/gate-0.md).
- **Depends on:** 0.2.

### 1.2 Verified clone primitive
- **Owns:** `crates/core/src/clone/primitive.rs`.
- **Produces:** `clone_file(src: &Dir, rel: &Path, dst: &Dir, expect: &BlobExpect) -> Result<Cloned, CloneError>` using descriptor-relative, no-follow calls into private staging, verifying bytes and mode against the expected blob.
- **Test:** rejects a symlink swap during the call, a changed source, and a path with a case-only collision. Handles Unicode normalization differences. **Pins review focus 1.**
- **Depends on:** 1.1.

### 1.3 Git inspector
- **Owns:** `crates/core/src/git/`.
- **Produces:** typed wrappers over Git subprocesses: `worktree_list`, `rev_parse`, `check_attr_cached`, `effective_config`, `status`, `merge_base_is_ancestor`, `read_tree_into`. Pinned Git path. Scrubbed environment option.
- **Test:** each wrapper against a fixture, including `GIT_DIR`/`GIT_WORK_TREE` in the caller's environment being ignored unless asked.
- **Depends on:** 0.4.

### 1.4 Eligibility engine
- **Owns:** `crates/core/src/clone/eligibility.rs`.
- **Produces:** `decide(req: &CreateRequest, repo: &RepoFacts) -> Decision` where `Decision` is `Eligible { clone_set } | Delegate { reason }`.
- **Test:** `Transforming` fixture, `Submodule` fixture, sparse and partial repos, enabled hooks that cannot be preserved, and `-B`, `--force`, `--orphan`, `--no-checkout` all return `Delegate` with a typed reason.
- **Depends on:** 1.3.

### 1.5 Clone backend `create_view`
- **Owns:** `crates/core/src/clone/backend.rs`.
- **Produces:** `CloneBackend: StorageBackend` implementing `probe`, `create_view`, `inspect`, `release`. Sequence from the design: register with `--no-checkout`, select a matching source, clone verified files into staging, publish only operation-owned paths, let Git fill the rest, refresh the index with Git. Per-repository lock. No half-built worktree visible.
- **Test:** passes `backend_contract`. Disk full mid-clone leaves a recoverable, visible state. Two concurrent requests for the same branch name produce one winner and one clear error. **Pins review focus 2 and 3.**
- **Acceptance (added 2026-12-05 [S59]):** `backend_contract` runs with `ContractOptions::real_backend()` (`expect_candidates` true), so zero reshare candidates fails the contract instead of skipping the check. The `inspect` test measures shared bytes with item 0.8.
- **Gate 0 note (2026-12-05 [S59]):** `CreateRequest.repo` is resolved by an injected `RepoResolver` (repo id to common dir) given to `CloneBackend` at construction. The conformance runner supplies a resolver that treats the id as a path. The trait is unchanged.
- **Depends on:** 1.2, 1.4, 0.2, and 0.8 for the `inspect` test.

### 1.6 `git-shim`
- **Owns:** `crates/git-shim/`.
- **Produces:** binary named `git`. Parses repeated `-C`, `-c`, global options and only the supported `worktree add` forms. All else `exec`s the pinned real Git with original argv, cwd, stdio and environment. Recursion guard via env marker. Pinned path from config.
- **Test:** bare git, `-C`, `-c`, `--detach`, `-b`, `--no-checkout`, absolute-path bypass and an unknown option all behave as documented. Exit status and output match real Git on every passthrough.
- **Gate 0 note (2026-12-05 [S59]):** the scenario runner needs a shim arm option. It is added as a runner change request to the owner of item 0.6 when this item starts, not edited in place.
- **Depends on:** 0.2, 1.3.

### 1.7 Parity suite on the clone arm
- **Owns:** `crates/conformance/traces/parity/`. **Produces:** the 15 parity cases from [spikes/parity.py](../../spikes/parity.py) as traces, plus S1 and S2.
- **Test:** the clone backend equals the oracle at every step. **Scenarios:** S1, S2.
- **Acceptance (added 2026-12-05 [S59]):** the clone backend passes `backend_contract` with `ContractOptions::real_backend()`. S2 includes the idle-disk return: after the restore and rewrite, disk returns toward baseline once idle, measured with item 0.8. The S2 trace from item 0.6 has no such step, so it is added here.
- **Depends on:** 0.6, 1.5, 0.8.

### 1.8 Burst, conflicting edits, parallel writers
- **Owns:** `crates/conformance/traces/swarm/`. **Produces:** S3, S4, S5 on the clone arm at 10 worktrees.
- **Test:** ten requests in one second at two revisions while main moves. Ten agents edit overlapping files. One worktree has an editor, a build and a formatter writing at once including mmap and atomic saves. **Pins review focus 3.**
- **Acceptance (added 2026-12-05 [S59]):** the clone backend passes `backend_contract` with `ContractOptions::real_backend()`. The S2 idle-disk return (see item 1.7) is checked again at 10 worktrees, measured with item 0.8.
- **Depends on:** 1.5, 1.6, 0.8.

### 1.9 Idle detector
- **Owns:** `crates/core/src/clone/idle.rs`. **Produces:** `is_idle(worktree: &Path, settle: Duration) -> Idle` using libproc: no process cwd or open file in the worktree and no change during the settle period. `Idle::{Yes, No(reason), Unknown}`.
- **Test:** a held file handle, a held cwd and a recent write each return `No`. Unknown on permission failure, never `Yes`.
- **Depends on:** 1.1.

### 1.10 Reversible re-share
- **Owns:** `crates/core/src/clone/reshare.rs`. **Produces:** `reshare` and `reshare_candidates` on `CloneBackend`. Hash, compare with base, clone to temp, verify, `RENAME_SWAP`, keep the original, re-check size, mtime and ctime after the grace period, swap back on change, report a conflict if both changed.
- **Test (S2, S5 race):** adversarial writers start inside the window. Zero lost writes across a stated number of trials. Disk full during the swap leaves the original in place. A deletion outside our service mid-swap never loses data. **Pins review focus 2 and 4.** If it cannot hold, record it and fall back to creation-only sharing.
- **Depends on:** 1.5, 1.9.

### 1.11 Creation journal and recovery
- **Owns:** `crates/core/src/clone/journal.rs`. **Produces:** `recover` on `CloneBackend`, journal entries by operation id.
- **Test (S8):** kill at each step of creation and re-share, restart twice, no duplicate enrollment and no lost edit.
- **Depends on:** 1.5, 1.10. It writes through the `JournalReader` trait and a file-backed journal in `core`. Item 2.1 later persists the same entries in SQLite without changing the trait.

### 1.12 Build-heavy scenario on the clone arm
- **Owns:** `crates/conformance/traces/build/`. **Produces:** S6 on the clone arm using the `BuildHeavy` fixture (item 0.4): a real build in each worktree at 10 worktrees, with the compiler cache shared.
- **Test:** build output is correct against the oracle in every worktree. No stale artifact after an edit and rebuild. Generated files stay private to their worktree. Physical disk is recorded with the compiler cache shared, as a range with the setup used. **Scenarios:** S6.
- **Depends on:** 1.5, 1.8.

### Gate 1
Scenarios S1–S6 and S8 (creation, re-share) pass on the clone arm. Record the 10-worktree numbers in `docs/gates/gate-1.md`.

---

## Phase 2 · Service

### 2.1 Registry and journal store
- **Owns:** `crates/daemon/src/registry/`. **Produces:** SQLite (WAL) schema and migrations for repository, worktree, pending adoption, journal, settings with per-repo override, counters. Rebuildable from Git plus disk.
- **Test:** migrate up and down, delete the database and rebuild an equal registry from fixtures.
- **Depends on:** 0.2, 0.3.

### 2.2 Daemon skeleton and RPC server
- **Owns:** `crates/daemon/src/server.rs`. **Produces:** Unix socket server in a user-owned path, version negotiation, all methods wired to real handlers one at a time, `events.subscribe` notifications.
- **Test:** every golden request returns a valid response. A wrong version is refused with a typed error.
- **Depends on:** 0.3, 2.1.

### 2.3 Enrollment, pause and resume
- **Owns:** `crates/daemon/src/enroll.rs`. **Produces:** `repos.enroll` resolves a linked checkout to its repository once. `pause` stops new enrollment and adoption only. `resume` reconciles.
- **Test:** add a folder then its linked checkout and get one enrollment. A moved repository is flagged, not duplicated. **Pins review focus 5.**
- **Depends on:** 2.2, 1.3.

### 2.4 Reconcile loop
- **Owns:** `crates/daemon/src/reconcile.rs`. **Produces:** periodic and event-hinted reconcile of registry against Git and disk. An offline volume yields `Unknown`. Never prunes registrations.
- **Test (S10):** worktrees created and removed via Git, the shim and by hand. `rm -rf` of a worktree outside Git is reported as missing, never auto-pruned. **Pins review focus 4 and 5.**
- **Depends on:** 2.3.

### 2.5 CLI
- **Owns:** `crates/cli/`. **Produces:** `treepool enroll|pause|resume|status|inventory|release|doctor` as RPC clients. JSON output flag.
- **Test:** each command against the stub daemon, then the real one.
- **Depends on:** 2.2.

### 2.6 Launcher coverage reporting
- **Owns:** `crates/daemon/src/coverage.rs`. **Produces:** per-launcher shim PATH setup instructions and detection of unmanaged creations (registered worktrees that never went through the shim). Coverage is `Missed` until observed.
- **Test (S10):** bypass the shim once and see the worktree flagged.
- **Depends on:** 2.4, 1.6.

### 2.7 Adoption engine
- **Owns:** `crates/daemon/src/adopt.rs`. **Produces:** pending state, retry on state change and restart, quiet adoption at the same path using the idle detector and `reshare`.
- **Test (S9):** a held writer shows `Pending`. Release it and see adoption. Staged, unstaged, ignored and untracked content equal before and after. Uncertain cases untouched.
- **Depends on:** 2.4, 1.10.

### 2.8 Restart recovery
- **Owns:** `crates/daemon/src/recovery.rs`. **Produces:** journal replay at startup for creation, adoption and re-share.
- **Test (S8):** kill at each step, restart twice, no duplicate enrollment, no lost edit.
- **Depends on:** 1.11, 2.7.

### 2.9 Release and remove-from-app
- **Owns:** `crates/daemon/src/leave.rs`. **Produces:** `repos.remove` deregisters, drops pins and verifies Git state. Refuses and explains if a worktree is busy.
- **Test (S9):** ordinary Git resumes with the original index and files. Simulated low space and busy workspace keep the repo registered.
- **Depends on:** 2.7.

### Gate 2 · VFS promotion decision

> **Parked, not scheduled (owner, 2026-12-08, [brief](../../brief.md#2026-12-08-owner-decisions-2026-12-08-cleanup-default-t2c-rust-vfs-ci-old-branches-design-record-e7-brand-signing-ui-wording)).** This file is superseded by backlog v2; the note is added so the section does not read as scheduled.
Track V results are compared with the clone arm on S3, S4, S5, S8 and S12 at 10 worktrees. Decision in `docs/gates/gate-2.md`: clone stays primary or VFS becomes primary. The rest of the backlog then adjusts only the items marked **[backend-dependent]**.

---

## Phase 3 · App shell

### 3.1 App skeleton and daemon client
- **Owns:** `app/Sources/Client/`, `app/Sources/App/`. **Produces:** menu bar item, Codable models from `api/schema.json`, client with reconnect, launchd agent registration, connection state banner.
- **Test:** decodes all golden files. Shows daemon-down state when the socket is absent.
- **Depends on:** 0.3.

### 3.2 All repositories view
- **Owns:** `app/Sources/Repos/`. Grouped by volume, enabled or paused, free space, counts, attention indicator.
- **Test:** snapshot test against stub data. **Depends on:** 3.1.

### 3.3 Repository and worktree view
- **Owns:** `app/Sources/Worktrees/`. Compact rows, expandable details with paths, coverage, local changes, merge status and activity.
- **Test:** snapshot with main, detached, unmanaged and pending entries. **Depends on:** 3.2.

### 3.4 Enroll, coverage, pause, resume, remove dialogs
- **Owns:** `app/Sources/Enroll/`. Shows launcher coverage honestly, explains disable versus remove-from-app versus remove-worktree.
- **Test:** UI test drives each dialog against the stub. **Depends on:** 3.3, 2.3.

### 3.5 Settings and attention
- **Owns:** `app/Sources/Settings/`. Warnings, optional free-space minimum, inactivity default, launch at login, notification preferences.
- **Depends on:** 3.1.

---

## Phase 4 · Space and guidance

### 4.1 Space accounting **[backend-dependent]**
- **Owns:** `crates/core/src/space/`. **Produces:** shared counted once, private growth, estimated reclaimable, measured available, pending frees.
- **Test (S11):** estimates versus measured volume deltas, with an error bound set before the run. **Depends on:** 1.5, 2.1.

### 4.2 Low-space policy
- **Owns:** `crates/daemon/src/space_policy.rs`. Warn by default. Optional per-volume minimum declines new managed requests with a clear error, never silently falls back, never stops running tasks.
- **Test:** simulated low space, both modes. **Depends on:** 4.1, 1.6.

### 4.3 Merge target and ancestry
- **Owns:** `crates/core/src/classify/merge.rs`. `Included | NotConfirmed | Unknown` with target and freshness, shallow and stale handling.
- **Test (S12):** pushed-only, integrated, squash, stale remote, new branch at an old commit. **Depends on:** 1.3.

### 4.4 Activity and inactivity setting
- **Owns:** `crates/core/src/classify/activity.rs`. 30-day default, app default, per-repo override, simulated clock.
- **Test:** inheritance and override. Age alone never yields readiness. **Depends on:** 2.1, 1.9.

### 4.5 Cleanup classification
- **Owns:** `crates/core/src/classify/groups.rs`. Current, Needs review, Ready to remove with reasons. Protection indicator for main and locked.
- **Test (S12):** unknown activity, age alone, local files or unconfirmed integration cannot produce `Ready`. Activity resuming clears it. **Depends on:** 4.3, 4.4.

### 4.6 Space and cleanup screens (read-only)
- **Owns:** `app/Sources/Space/`, `app/Sources/Cleanup/`. **Depends on:** 3.3, 4.5.

---

## Phase 5 · Removal

### 5.1 Normal removal engine
- **Owns:** `crates/daemon/src/remove.rs`. Preview of local and ignored data and commits at risk, recheck, `git worktree remove`, per-item report. Branch left intact.
- **Test (S12):** refuses main, locked, busy, changing. **Depends on:** 4.5, 2.4.

### 5.2 Bulk cleanup
- **Owns:** `crates/daemon/src/cleanup.rs`. Select, combined estimate, confirm, recheck and withdraw changed entries, separate removed, skipped and failed.
- **Test:** simulate activity resuming before confirm. **Depends on:** 5.1.

### 5.3 Force removal
- **Owns:** `crates/daemon/src/force.rs`. Single-item only, separate confirmation naming path and risks. Never automatic, never bulk.
- **Test:** cancellation, resumed activity, locks, nested repositories, detached commits. **Depends on:** 5.1.

### 5.4 External removal and collection **[backend-dependent]**
- **Owns:** `crates/daemon/src/collect.rs`. Reconcile Git-side removals, collect only unused data, offline volumes never treated as deletion.
- **Test (S10, S12):** disconnect a volume and verify nothing is collected. **Pins review focus 4 and 5.** **Depends on:** 5.1, 2.4.

### 5.5 Removal screens
- **Owns:** `app/Sources/Remove/`. Review, preview, confirm, results, separate force flow. **Depends on:** 4.6, 5.2, 5.3.

### Gate 5
S9, S10, S11 and S12 pass on the clone arm (or the promoted backend). `docs/gates/gate-5.md`.

---

## Phase 6 · Release

### 6.1 Packaging and service lifecycle
Signing, notarization, launchd agent, login item. Test on a clean machine. **Depends on:** Phases 3–5.

### 6.2 Upgrade and uninstall
Never strand a dependent worktree. **Test:** upgrade with running worktrees, uninstall with managed ones. **Depends on:** 6.1, 2.9.

### 6.3 Launcher and workload pilot
Orchestrator with both agents, Claude CLI, Codex desktop creation. Compare against plain Git on large tracked and build-heavy repos. Rerun S6 (build-heavy, shared compiler cache) on those real repositories. Record bypasses, peak and retained disk, latency and recovery. **Depends on:** 6.1, Gate 5.

### 6.4 Scale ladder **[backend-dependent]**
Run S3, S7, S11 at 1, 10, 50 and 200 worktrees on both arms. **Depends on:** 6.3.

### 6.5 Support matrix and go/no-go
Publish supported routes, known limits and the clone re-sharing limit. Block release for silent Git differences, lost work, unsafe deletion or no demonstrated lifetime savings. Owner approves. **Depends on:** 6.4.

---

## Track V · VFS (parallel, no MVP dependency)

> **Parked, not scheduled (owner, 2026-12-08, [brief](../../brief.md#2026-12-08-owner-decisions-2026-12-08-cleanup-default-t2c-rust-vfs-ci-old-branches-design-record-e7-brand-signing-ui-wording)).** No Track V item is scheduled.

All work lives under `vfs/`. Each item writes its numbers to `docs/gates/`.

### V.0 Mount mechanism study
Compare FSKit, macFUSE (both backends) and an NFS loopback mount: permissions, install steps, OS version needs, known limits. Output `docs/gates/vfs-mounts.md`. **Research only.** Installing any mount tooling (macFUSE, an FSKit extension or similar) needs separate explicit owner approval [S58]. **Depends on:** Gate 0.

### V.1 Read-only passthrough and 10-worktree measurement
Mount a pinned tree at ten paths. Measure `git status`, a real build and an editor-style scan against plain Git. Targets set before the run. **Depends on:** V.0.

### V.2 Private write layer and journal
Copy-up, atomic save, rename, unlink, truncate, open handles, mmap. **Test:** equals oracle on S1, S2. **Depends on:** V.1.

### V.3 Offline export and empty-mount guard
Export any worktree, including ignored and untracked files, modes and symlinks, to a normal directory. A failed mount fails visibly and never shows an empty tree. **Depends on:** V.2.

### V.4 Hot re-share proof
Cases 1D and 1E from [mvp-sprints.md](../../mvp-sprints.md): independent identical saves share, a newer write survives, 20 cycles return toward baseline. **Depends on:** V.2.

### V.5 VFS `StorageBackend`
Implement the trait and pass `backend_contract` and S1–S5. **Depends on:** V.3, V.4, Gate 0.

### V.6 Promotion gate run
Run the four tests from the design on the 10-worktree fixture. Write the decision to `docs/gates/gate-2.md`. **Depends on:** V.5, Gate 1.

---

## Worker rules

1. Pick an item whose dependencies are done and whose owned paths nobody else holds. Claims and state are tracked in Orchestrator by the coordinating orchestrator, not in Git: take an item as the orchestrator assigns it and report state changes to it. Do not edit `docs/gates/board.md` to claim.
2. Write the failing test first. Run it. Implement. Run `scripts/check.sh`.
3. Stay inside the item's owned paths. A needed change elsewhere is a change request, not an edit.
4. Report measurements with ranges and the setup used. Never paste file contents into logs.
5. Commit only on your own `ao/` branch and open a PR to main. Never merge and never push elsewhere. The owner merges. Phase 0 is authorized. Later-phase slices are authorized by the owner at each gate.
6. If an acceptance test cannot pass, stop and record why. Do not weaken the test.
7. Parallel branches must not edit `Cargo.lock` or the root `Cargo.toml` outside item 0.1, except to add dependencies their own crate needs. Resolve a `Cargo.lock` conflict by rebasing onto main and regenerating the lockfile with Cargo, never by hand-merging it. Each worktree builds in its own target directory.

### Superseded worker rules (kept for history, 2026-12-05 [S58])

- Old rule 1: "Mark it claimed in `docs/gates/board.md`." Replaced by Orchestrator-tracked claims. The board file no longer holds a claim table.
- Old rule 5: "Do not stage, commit or publish without the owner authorizing that slice." Replaced by rule 5 above.

## Self-review notes

- Spec coverage: every design section has an item. Goals map to 1.x, 2.7, 3–5. Re-sharing limits map to 1.9, 1.10 and the support matrix. The gate is V.6 and Gate 2.
- Use-case coverage: UC1 to 1.7, UC2 to 1.8, UC3 to 2.7, 6.4, UC4 to 2.4, 4.x, 5.x. S1–S12 each appear in an item. S6 (build-heavy) is built in 1.12 and rerun on real repositories in 6.3. Earlier text of this note claimed full coverage while S6 had no item. Item 1.12 closes that gap.
- Contract names are consistent across items (`create_view`, `reshare`, `Coverage`, `Decision`).
- Items marked backend-dependent: only 4.1, 5.4 and 6.4 may change after Gate 2.
