# D3c change request: typed Delegate outcome and an Unmeasurable slot

Approved by the owner 2026-12-06 as written, see [docs/brief.md](../../brief.md#2026-12-06-d3c-change-request-approved-as-written) [S92].

Drafted 2026-12-06 for the owner. Backlog v2 item D3c, wave W4. Charter section 4, rule 4: the owner approves the exact types in writing before the D3c worker starts. Nothing here has been compiled or applied; every claim about code comes from reading it at `37c270e` (main), and compile effects are marked [inferred].

## 1. What the owner is asked to approve

Two additive-in-spirit changes to the frozen contract, made together in one PR:

1. **Typed Delegate.** `StorageBackend::create_view` returns `Result<CreateOutcome, BackendError>`. `CreateOutcome::Delegate(DelegateReason)` says "nothing was created, run plain Git", with a typed reason, not an error string.
2. **Unmeasurable slot.** `ViewReport` and `ReclaimEstimate` each gain `unmeasurable: Unmeasurable { files, allocated_upper_bound_bytes }`. Files with no trustworthy physical extents are counted there, never as zero and never in `private_bytes`.

The wire (`api/schema.json`, goldens, Swift) mirrors both. Section 3 is the exact text to approve. A D3c PR whose declarations differ from section 3 is not mergeable (charter rule 4).

## 2. What is true today

| Fact | Where |
|---|---|
| The clone backend already has a typed Delegate, but only on its inherent `CloneBackend::create` (`CreateOutcome::Delegate(DelegateCause)`). The frozen trait cannot carry it. | `clone/backend.rs:187-222`, `:336` |
| Through the trait, a delegation is `BackendError::InvalidRequest("delegate to plain git: <text>")`, or `Unsupported(r)` for an unsupported volume. The swarm harness finds bypasses by `m.contains("delegate to plain git")`. | `clone/backend.rs:823-833`; `conformance/src/swarm.rs:893-904` |
| Every delegation happens before any mutation (no worktree, no journal entry). | `clone/backend.rs:336-385` |
| `inspect` charges a non-empty file whose extents cannot be mapped to `private_bytes` at `st_blocks * 512`. The code says why: "`ViewReport` has no slot for unmeasurable". `estimate_reclaim` reuses it, so the same bytes count as reclaimable. | `clone/backend.rs:62-68`, `:785-787` |
| E24's inventory already keeps unmappable files out of every total and reports `unmeasurable_files` and `unmeasurable_allocated_bytes` per selection. It has its own `UnmeasurableReason` (9 variants, with errno and offset payloads). E24 evidence open question 2 asks for the mapping onto D3c. | `space/inventory.rs:165-205`, `:318-322`; `docs/gates/evidence/e24.md:130` |
| The oracle (`conformance/src/physical.rs`) has its own `UnmeasurableReason` and `Unmeasurable { path, reason }`. It is deliberately independent of production types. | `physical.rs:88-112`, `:229-234` |
| The wire has no Delegate field and no unmeasured field. `WorktreeSpace` is `{shared_bytes, private_bytes, estimated_reclaimable_bytes}`. `diagnostics.status` has `counts` and `launchers` only. | `api/schema.json:1504-1521`, `:484-539` |
| Design review findings behind this: unmappable target charged to private (Codex B, tech-design "How we measure disk honestly", line 199); typed Delegate and unmeasurable slot as one frozen-trait change at Gate 1 (decision 6, D3; tech-design lines 604, 684, 704). | `docs/design/tech-design.md` |

## 3. Exact text to approve (Rust)

All additions to `crates/core/src/types.rs` unless marked. Standard library only, no serde, plain data, exhaustive enums, as the file's own rules require.

```rust
/// Why a request was handed to plain Git. Nothing was created when a backend
/// returns one of these. Payload-free so it can key a counter and cross the
/// wire as a plain string. A backend may use only the reasons that describe it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DelegateReason {
    // Flags the backend cannot reproduce.
    ForceFlag,
    ResetBranchFlag,
    OrphanFlag,
    NoCheckoutFlag,
    // Repository shape.
    SparseCheckout,
    PartialClone,
    Submodules,
    TransformingAttributes,
    TransformingConfig,
    PostCheckoutHook,
    /// Hooks could not be listed, so an enabled `post-checkout` cannot be ruled out.
    HooksUnresolved,
    // The request against the facts.
    /// The facts describe a different commit than the request names.
    StaleFacts,
    /// Facts about the repository could not be read.
    FactsUnavailable,
    /// The typed start point no longer names the request's commit.
    StartPointMoved,
    // Source and volume.
    /// No other checkout of this repository on the destination volume.
    NoSource,
    /// The destination volume is not APFS or cannot clone.
    VolumeUnsupported,
    /// The destination volume could not be classified.
    VolumeUnknown,
}

/// Result of `StorageBackend::create_view`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "a Delegate outcome means plain Git must run the request"]
pub enum CreateOutcome {
    /// The worktree exists, is registered with Git and is ready.
    Created(ViewHandle),
    /// Nothing was changed: no worktree, no branch, no journal entry, no
    /// staging. The caller runs plain Git with the original arguments.
    Delegate(DelegateReason),
}

/// Files a measurement could not place on the volume (compressed, sparse,
/// unreadable, mapping failed, changed while measured). They are in no other
/// number of the report that carries this slot: not zero, not private, not
/// reclaimable. A hard-linked file counts once.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Unmeasurable {
    pub files: u64,
    /// Sum of `st_blocks * 512` over those files. An upper bound for display
    /// only. It is part of no total.
    pub allocated_upper_bound_bytes: u64,
}

 pub struct ViewReport {
     pub coverage: Coverage,
     pub shared_bytes: u64,
-    pub private_bytes: u64,
+    /// Excludes unmeasurable files.
+    pub private_bytes: u64,
+    /// Meaningful only when `coverage` is `Managed`; otherwise default.
+    pub unmeasurable: Unmeasurable,
 }

 pub struct ReclaimEstimate {
+    /// Excludes unmeasurable files, so it is a lower bound when
+    /// `unmeasurable.files > 0`.
     pub reclaimable_bytes: u64,
+    pub unmeasurable: Unmeasurable,
 }
```

`ViewReport` and `ReclaimEstimate` keep `Copy` (`Unmeasurable` is `Copy`). `Display` for `DelegateReason` (in `types.rs`, as for `BackendError`) keeps today's texts, minus the counts, so the parity traces that match on substrings (`"-B"`, `"attributes"`, `"post-checkout"`, `"no-checkout"`, `"hooks directory could not be resolved"`) keep working.

**Trait (`crates/core/src/backend.rs`):**

```rust
-    fn create_view(&self, req: &CreateRequest) -> Result<ViewHandle, BackendError>;
+    /// Create one worktree at `req.worktree_path`, or say that plain Git must.
+    /// `Delegate` is returned before any change is made and leaves nothing to
+    /// recover. Fails with `PathExists` ... (rest of the current text unchanged).
+    fn create_view(&self, req: &CreateRequest) -> Result<CreateOutcome, BackendError>;
```

`BackendError` is **unchanged**. `inspect`, `estimate_reclaim` signatures are unchanged; their return types gain the field above.

**Not in the frozen files (for information, the D3c worker writes it):** `clone/backend.rs` drops `DelegateCause` and `pub use crate::types::CreateOutcome;` keeps the old import path alive. `clone/eligibility.rs` keeps its payload-carrying `DelegateReason` untouched (the E0 census crate `scripts/census` imports it) and gains `pub fn kind(&self) -> crate::types::DelegateReason`.

Mapping of today's causes:

| Today | New `DelegateReason` |
|---|---|
| `Eligibility(StaleFacts / ForceFlag / ResetBranchFlag / OrphanFlag / NoCheckoutFlag / SparseCheckout / PartialClone / PostCheckoutHook / HooksUnresolved)` | same name |
| `Eligibility(Submodules{count})`, `TransformingAttributes{paths}` | `Submodules`, `TransformingAttributes` (count dropped) |
| `Eligibility(TransformingConfig(_))` | `TransformingConfig` (which setting dropped) |
| `FactsUnavailable`, `StartPointMoved`, `NoSource`, `VolumeUnknown` | same name |
| `CloneUnsupported(UnsupportedReason)` | `VolumeUnsupported` (the volume's own reason stays available from `probe`) |

## 4. Trait change: why this shape

**Chosen: `create_view` returns `CreateOutcome` (an `Ok` value).**
Delegation is a normal result, not a failure: the caller's correct response is to run plain Git. As an `Ok` variant the compiler makes every caller decide; a `?` can no longer turn "run plain Git" into "report an error". This is what the file header means by "adding a variant must break every `match`". It also gives the backend contract something to assert, and it removes the string match in `swarm.rs`.

| Alternative | Rejected because |
|---|---|
| `BackendError::Delegate(DelegateReason)` (trait signature unchanged, about half the churn) | Delegate becomes an error. `create_view(..)?` compiles and silently propagates "plain Git must run" as a failure; `ReshareOutcome::Failed { error }` could then carry a Delegate, which means nothing there. Cheaper now, wrong shape at the point of use. **Fallback if the owner wants the smaller change; say so.** |
| New default trait method `create(&self, req) -> Result<CreateOutcome, _>` next to the old `create_view` | Two entry points for one act; the default hides backends that forgot to implement it; the old one keeps the string/error path alive. |
| Keep clone's detailed `DelegateCause` (counts, config kind, volume reason) and map to the core reason at the trait only | Two parallel outcome types for one event. Counts are still available from `eligibility::decide` for the census; nothing needs them from the backend. |
| `DelegateReason` with payloads | Cannot key a rate or be a plain wire string. |
| Split `VolumeUnsupported` into the four `UnsupportedReason` values | Gate 1 runs on APFS; four variants would be mostly zero. Three more variants if the owner wants it. |

## 5. Unmeasurable: why this shape

- **Count and upper bound only.** That is what the backlog and Gate 1 need (4.1 "unmeasured count"; E24 already reports exactly these two numbers). Reasons stay in `space::inventory` for diagnosis. A per-reason breakdown would add a second exhaustive enum to the wire and Swift, drop `Copy` from `ViewReport`, and nothing consumes it.
- **Mapping from E24, 1 to 1:** `SelectionReport::unmeasurable_files` to `files`, `unmeasurable_allocated_bytes` to `allocated_upper_bound_bytes`. `inventory.rs` is not edited. 4.1 does the conversion.
- **`ReclaimEstimate` gets the slot too.** Otherwise "reclaimable" silently counts unmappable files as zero, which is the same defect the slot exists to remove.
- **Behaviour change in `CloneBackend`:** `measure` stops adding `st_blocks * 512` to private for unmappable files and counts them in the slot. `private_bytes` and `reclaimable_bytes` therefore drop for views that have such files. No published number exists yet (the change lands before Gate 1), so no recorded measurement is altered. The "Limits" paragraph in the `clone/backend.rs` header is superseded and rewritten.
- **Zero-length files:** `measure` skips them today (exactly zero bytes). E24 lists them as `ZeroLength` unmeasurable. Decision 3 in section 9: the slot excludes them.
- **Not fixed here:** a `Pending` or `Unknown` view reports 0 and 0 today, which looks like a measured zero. The type says the slot and byte fields are meaningful only when `coverage` is `Managed`. 4.1 must gate on that. Decision 5 in section 9 asks whether to go further.

## 6. Schema and golden changes

`x-version` stays `treepool/0` (see section 8).

**`api/schema.json`**

```diff
+    "Unmeasurable": {
+      "type": "object",
+      "properties": {
+        "files": { "type": "integer", "minimum": 0 },
+        "allocated_upper_bound_bytes": { "$ref": "#/$defs/Bytes" }
+      },
+      "required": ["files", "allocated_upper_bound_bytes"],
+      "additionalProperties": false,
+      "description": "Files with no trustworthy physical extents (compressed, sparse, unreadable, changed while measured). They are in none of the other byte fields. allocated_upper_bound_bytes is an upper bound for display, part of no total."
+    },
     "WorktreeSpace": {
       "properties": {
         "shared_bytes": ..., "private_bytes": ..., "estimated_reclaimable_bytes": ...,
+        "unmeasurable": { "$ref": "#/$defs/Unmeasurable" }
       },
-      "required": ["shared_bytes", "private_bytes", "estimated_reclaimable_bytes"],
+      "required": ["shared_bytes", "private_bytes", "estimated_reclaimable_bytes", "unmeasurable"],
+      "description": "private_bytes and estimated_reclaimable_bytes exclude unmeasurable files; with unmeasurable.files > 0 the reclaimable figure is a lower bound."

+    "DelegateReason": {
+      "type": "string",
+      "enum": ["force_flag", "reset_branch_flag", "orphan_flag", "no_checkout_flag",
+               "sparse_checkout", "partial_clone", "submodules", "transforming_attributes",
+               "transforming_config", "post_checkout_hook", "hooks_unresolved",
+               "stale_facts", "facts_unavailable", "start_point_moved",
+               "no_source", "volume_unsupported", "volume_unknown"]
+    },
+    "DelegationCount": {
+      "type": "object",
+      "properties": {
+        "repo_id": { "$ref": "#/$defs/RepoId" },
+        "reason": { "$ref": "#/$defs/DelegateReason" },
+        "count": { "type": "integer", "minimum": 0 }
+      },
+      "required": ["repo_id", "reason", "count"],
+      "additionalProperties": false,
+      "description": "Requests for this repo that were handed to plain Git for this reason. The counting window is defined by item 2.6."
+    },
```

and in `x-methods["diagnostics.status"].result`: add `"delegations": { "type": "array", "items": { "$ref": "#/$defs/DelegationCount" } }` after `launchers`, and `"delegations"` to `required`. Without this the typed reason would have no wire form and 2.6 would need a second frozen change. (`Coverage` itself is unchanged.)

**Goldens** (8 `space` objects in 3 files, plus 1 status file; 4 files edited, no new files, no renames, so `stub.rs`' file-name check is unaffected):

| File | Edit |
|---|---|
| `worktrees.inspect.response.json` | `space` gains `"unmeasurable": {"files": 3, "allocated_upper_bound_bytes": 12288}` (non-zero, so decoding is exercised) |
| `worktrees.list.response.json` (5 entries), `cleanup.candidates.response.json` (2 entries) | `space` gains `"unmeasurable": {"files": 0, "allocated_upper_bound_bytes": 0}` |
| `diagnostics.status.response.json` | after `launchers`: `"delegations": [{"repo_id":"repo_a1b2c3","reason":"post_checkout_hook","count":3}, {"repo_id":"repo_a1b2c3","reason":"no_source","count":1}, {"repo_id":"repo_d4e5f6","reason":"sparse_checkout","count":2}]` |

**Swift (`app/Sources/Client/Models.swift`)**

```swift
public struct Unmeasurable: Codable, Sendable, Equatable {
    public let files: Int
    public let allocatedUpperBoundBytes: Int
}
public struct WorktreeSpace: Codable, Sendable, Equatable {
    public let sharedBytes, privateBytes, estimatedReclaimableBytes: Int
    public let unmeasurable: Unmeasurable
}
public enum DelegateReason: String, Codable, Sendable, CaseIterable {
    case forceFlag = "force_flag", resetBranchFlag = "reset_branch_flag", orphanFlag = "orphan_flag",
         noCheckoutFlag = "no_checkout_flag", sparseCheckout = "sparse_checkout",
         partialClone = "partial_clone", submodules, transformingAttributes = "transforming_attributes",
         transformingConfig = "transforming_config", postCheckoutHook = "post_checkout_hook",
         hooksUnresolved = "hooks_unresolved", staleFacts = "stale_facts",
         factsUnavailable = "facts_unavailable", startPointMoved = "start_point_moved",
         noSource = "no_source", volumeUnsupported = "volume_unsupported", volumeUnknown = "volume_unknown"
}
public struct DelegationCount: Codable, Sendable, Equatable {
    public let repoId: String
    public let reason: DelegateReason
    public let count: Int
}
// StatusResult gains: public let delegations: [DelegationCount]
```

`WorktreesPresentation.swift` reads fields by name and still compiles; showing the unmeasured count is 4.1/4.6, not D3c.

## 7. Consumers that need compile fixes

[inferred] from grep and reading; the D3c worker confirms by compiling.

| File | What changes |
|---|---|
| `crates/core/src/backend.rs` (frozen) | Trait signature. `MockBackend::create_view` returns `Ok(Created(..))`; new `MockBackend::delegating(reason)`. The two `ViewReport {..}` and one `ReclaimEstimate {..}` literals gain `unmeasurable`. The `Faulty` wrapper's `create_view`. The ~15 `b.create_view(..)` call sites in `backend_contract` go through a new `pub fn expect_created(outcome, what) -> ViewHandle`. Tests below. |
| `crates/core/src/types.rs` (frozen) | Section 3 declarations; `Display` for `DelegateReason`. |
| `crates/core/src/clone/backend.rs` | Remove `DelegateCause` and its `Display`; `pub use crate::types::CreateOutcome`; the 7 `delegate(...)` returns take `DelegateReason`; `create_view` becomes `self.create(req, &CreateOptions::default())`; `measure` returns `(shared, private, Unmeasurable)` and the 3 `ViewReport` literals and 1 `ReclaimEstimate` literal fill it; module header "Limits" rewritten. `CloneBackend::create` keeps its name, args and `Result<CreateOutcome, BackendError>` shape. |
| `crates/core/src/clone/eligibility.rs` | Additive `kind()` mapping only. Its `DelegateReason`, `Decision`, `decide` are untouched. |
| `crates/core/src/clone/backend/tests.rs` | About 10 patterns `Delegate(DelegateCause::X)` become `Delegate(DelegateReason::Y)`; `trait_create_view_turns_a_delegation_into_a_typed_error` now expects `Ok(Delegate(PostCheckoutHook))`; the 4 `create_view` uses (`:417`, `:723`, `:762`, `:795`) unwrap via `created()`. |
| `crates/core/src/space/inventory.rs` | **No change.** |
| `crates/conformance/src/physical.rs` | **No change.** The oracle stays independent of production types. |
| `crates/conformance/src/clone_arm.rs` | `AddResult::Delegated(DelegateReason)`; `Decided::Delegated(String)` stays a `Display` string (parity traces match by substring); `StorageBackend for CloneArm::create_view` returns `Ok(Created(..))`, falling back to `PlainGit` on Delegate as today. |
| `crates/conformance/src/runner.rs` | `PlainGit::create_view` returns `Created`; the two runner calls (`:597`, `:602`) use `expect_created` and fail the step with `subject delegated: <reason>` if a subject returns Delegate; the test wrapper at `:1038`; the one `ViewReport` literal (`:889`). |
| `crates/conformance/src/swarm.rs` | Delete `BYPASS_PREFIX`; `Attempt.result` becomes `Result<CreateOutcome, BackendError>`; `bypassed()` is `matches!(.., Ok(CreateOutcome::Delegate(_)))`; the `Ok(_)` branch at `:1132` matches `Created`; the bypass counter (`:309`) becomes a `BTreeMap<DelegateReason, u32>` whose sum is the old count (this is how the Gate 1 "per delegate reason" rate comes from the typed value); `:1870`; the two doubles at `:3143` and `:3278`; module doc `:15-18`. |
| `crates/conformance/src/parity.rs`, `tests/parity.rs`, `tests/swarm.rs` | Three `create_view` sites in `tests/parity.rs` (`:483`, `:491`, `:537`) and the race helper in `tests/swarm.rs` (`:89`) unwrap the outcome. `parity.rs` matches `AddResult::Delegated(_)` and needs nothing. |
| `crates/git-shim/tests/signals.rs` | **No change** (compiles through the re-export). `git-shim/src` does not reference the outcome. |
| `crates/daemon`, `crates/cli` | **No source change.** Neither references `ViewReport`, `ReclaimEstimate`, `create_view` or `CreateOutcome`; `enroll.rs:372` matches `BackendError` with a wildcard and `BackendError` is unchanged. One new test in `daemon/src/stub.rs` (it already holds the schema validator): an exhaustive `match` over `DelegateReason` giving each wire name, asserted equal to the schema enum, so a new variant fails compilation. |
| `scripts/census` (not a workspace member, not run by `check.sh`) | None: depends only on `eligibility::{decide, DelegateReason, ..}` and `types::{CommitId, CreateRequest, ..}`, all unchanged. |
| `api/schema.json`, `api/golden/*` (frozen) | Section 6. |
| `app/Sources/Client/Models.swift` | Section 6. |
| `app/Tests/TreepoolAPITests/GoldenDecodingTests.swift` | No code change: its round trip fails if a golden has a field the models lack. Add one test beside it: `DelegateReason.allCases` raw values equal the `DelegateReason` enum read from `api/schema.json`, and `worktrees.inspect` decodes `unmeasurable.files == 3`. |

## 8. Tests and compatibility

**`backend_contract` (all in `backend.rs`):**

- `run_all` keeps its signature, so the three existing callers (`clone/backend/tests.rs:303`, `conformance/tests/swarm.rs:57`, and `backend.rs` itself) need no new arguments. It now asserts `Created` through `expect_created`, and gains `unmeasurable_slot_is_consistent`: for the fixture view, `inspect` and `estimate_reclaim` never report `allocated_upper_bound_bytes > 0` with `files == 0`.
- New public check, **not** in `run_all` (a real backend needs a request it knows delegates, and adding a `ContractOptions` or `ContractFixture` field would break every literal): `delegation_leaves_nothing_behind(b, &delegating_req, expected: DelegateReason)`. It asserts `Ok(Delegate(expected))`, that the worktree path does not exist, that `inspect` of that path is `ViewNotFound` or not `Managed`, and that a second identical call gives the same reason. The clone backend runs it with its post-checkout-hook fixture; `MockBackend::delegating` runs it in `backend.rs`.
- Teeth, as the file already does for six faults: new faults `DelegateRegistersView` (reports Delegate but creates the view) and `BytesWithoutFiles` (reports upper-bound bytes with zero files), each expected to panic with a stable message.
- Clone backend test: a tracked file made sparse in a view (set length, write past a hole, as the E24 tests do) is counted in `unmeasurable`, is absent from `private_bytes` and `reclaimable_bytes`, and the sums of the other fields are unchanged.
- Swarm: a delegated request is tallied under its reason and the tally sums to the old bypass count.
- Parity traces unchanged; all five `reason = "..."` substrings still match the new `Display`.

**Compatibility.**

- **Wire:** the schema is `treepool/0` pre-release: the daemon is a golden-file stub, app and daemon ship together, `additionalProperties: false` on both sides. New required fields mean an old client rejects a new reply, so I recommend no version bump on the assumption that no external client exists. **Owner: confirm that assumption.**
- **Rust API:** source-breaking for every `StorageBackend` implementer and `create_view` caller in the workspace (listed above); no crate outside the workspace implements the trait (the VFS crate does not exist yet, so V.5 starts on the new signature). Struct-literal breaks for `ViewReport` (6 sites) and `ReclaimEstimate` (2 sites).
- **Stored data:** no persisted record holds a `ViewReport`, a delegate cause or an outcome (registry stores `Coverage`; journal stores `Intent`, `Done`, `Undone`) [inferred from grep].
- **Recorded evidence:** nothing recorded is changed. The old behaviour is described in E24 and the `clone/backend.rs` header; the header text is superseded in place and `docs/gates/evidence/e24.md` gets an addendum from the orchestrator (not D3c) naming the mapping.

## 9. Risks and open decisions

| # | Risk | Mitigation |
|---|---|---|
| R1 | One signature change touches about 20 call sites in five crates at once. | Compiler-led; one PR; W4 allows no other code item. |
| R2 | A caller that treats anything but `Created` as failure would not run plain Git. | `#[must_use]`, and the only production-shaped caller today is `CloneArm`, which falls back. Item 1.6 must match `Delegate` explicitly. |
| R3 | Payload loss: submodule and path counts, config kind and volume reason leave the backend outcome. | Census keeps them from `eligibility::decide`. Section 4 lists the alternative. |
| R4 | Rust, schema and Swift enums can drift (17 values in three places). | Exhaustive `match` test in `daemon/src/stub.rs` and the `allCases` test in Swift. |
| R5 | A not-measured view and a measured-zero view look alike (pre-existing). | Documented on the type; 4.1 gates on `coverage == Managed`. Decision 5. |
| R6 | `delegations` window and per-repo semantics are fixed by 2.6, not here. | Schema description says so; the shape only carries `(repo, reason, count)`. |
| R7 | Time: D3c is on the path to Gate 1 and waits for every W1 to W3 item. | Nothing to mitigate in the change itself; the owner can approve now so the PR starts the moment W3 drains. |

## 10. How it lands

- **One PR**, branch under the D3c worker's `ao/` namespace, **wave W4**, opened only after every W1 to W3 code item (flex and overflow included) is merged or stopped and this request is approved in writing. No other code item is in flight; E14 (docs and scripts only) and a V item that does not touch the trait may run beside it.
- **Owned paths** are exactly those in backlog D3c: the four frozen files, `crates/core/src/clone/`, `crates/conformance/`, `crates/daemon/` (the one test), `app/Sources/Client/Models.swift` and its decoding tests. The PR body links this request and the approval.
- **Merge:** native review approves the exact head, `scripts/check.sh` green (fmt, clippy `-D warnings`, `cargo test --workspace`, `swift build`, `swift test`), diff limited to the owned paths, and the declarations in section 3 match character for character apart from comments. No evidence file (no measured numbers).
- **After merge (orchestrator docs PR, not D3c):** record the approval date in `docs/brief.md` and a source ID in `docs/sources.md`; mark the "Limits" paragraph in the `clone/backend.rs` header and the "no slot" wording superseded where cited; note the mapping in the E24 evidence. Unblocks G1, 2.6, 4.1 and E24b.

## 11. Owner checklist

Reply "approve", or list the numbers you want changed. Defaults are my recommendation.

- [ ] **A. Types.** Approve section 3 as written: `DelegateReason` (17 variants), `CreateOutcome`, `Unmeasurable`, the two new fields, `create_view -> Result<CreateOutcome, BackendError>`, `BackendError` unchanged.
- [ ] **B. Wire.** Approve section 6: `WorktreeSpace.unmeasurable`; `DelegateReason`, `DelegationCount`, and `diagnostics.status.delegations`; goldens and Swift as listed.
- [ ] **1. Trait shape.** Outcome value (recommended) or `BackendError::Delegate` (smaller change, section 4).
- [ ] **2. Volume reasons.** One `VolumeUnsupported` (recommended) or split into four.
- [ ] **3. Zero-length files.** Not in the slot (recommended: exactly zero bytes, and counting empty files would inflate the "unmeasured" figure) or in the slot, as E24 reports them.
- [ ] **4. Delegations on the wire now** in `diagnostics.status` (recommended, avoids a second frozen change when 2.6 lands) or core-only for now.
- [ ] **5. Not-measured vs zero.** Leave as documented (recommended) or add a `measured` flag or enum to `ViewReport` in this change.
- [ ] **6. No wire version bump.** Confirm no external client of `treepool/0` exists.
- [ ] **7. Reclaim slot.** `ReclaimEstimate` carries `unmeasurable` (recommended) or only `ViewReport` does.

Written approval text the orchestrator can quote in the PR and in `docs/brief.md`: "I approve the D3c change request `d3c-change-request.md` as written, with these changes: <none | list>. Date: <date>."
