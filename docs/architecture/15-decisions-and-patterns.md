# 15 · Decisions and patterns

**In plain words.** A handful of ideas are used over and over in Tadpole, and each was chosen for a reason. This piece names them, says why, shows where they appear and what test backs them. It then lists the owner's decisions that shaped the build, linked to the dated entries in the [brief](../brief.md), so you can tell what was **decided by the owner** from what was only **proposed by a design note**.

## Patterns

### 1. Oracle testing: plain Git is the referee
- **What.** Build the same thing with plain Git and with Tadpole on disposable repositories and compare every Git-visible fact after every step.
- **Why.** The product promise is "invisible to Git". A comparison against Git itself is a stronger claim than any list of expected values, and it finds differences nobody thought to specify (reflog lines, `ORIG_HEAD`, tracking wording, hook order).
- **Where.** `crates/conformance/src/{oracle,runner,parity,swarm}.rs`, traces in `crates/conformance/traces/`, the shim's `tests/clone_create.rs`. The shim's output wording (`HEAD is now at ...`, `branch '<new>' set up to track ...`) is reproduced to match Git.
- **Pieces.** [13](13-testing-and-ci.md), [04](04-clone-engine-and-journal.md).

### 2. Fail open (hand the job to plain Git)
- **What.** On any doubt before mutation, the original command runs unchanged. The shim even runs the next real `git` if its own pin is lost.
- **Why.** A wrapper in front of every `git` call must never be able to break Git for the machine. Sharing is an optimization; correctness belongs to Git.
- **Where.** `entry.rs`, `fallback.rs`, `dispatch.rs`, the typed `DelegateReason`, `CreateOutcome::Delegate`.
- **Limit.** Once work began there is no plain Git left to hand to; then the pattern changes to "keep and report" (pattern 3).
- **Pieces.** [02](02-shim.md), [03](03-eligibility.md), [14](14-safety-invariants-and-failure-modes.md).

### 3. Journal before act, then recover from the disk
- **What.** Append `Intent`, flush, do the step, append `Done`. An operation record exists for the whole operation. Recovery acts on what the **disk** proves, and the journal is only a claim the disk must back.
- **Why.** A kill, crash or power cut can land at any Git call. The journal tells recovery *what was meant*; the disk tells it *how far it got*. Nothing is deleted without proof.
- **Where.** `clone/journal.rs`, `clone/recovery.rs`, `daemon/src/recovery.rs`; the kill matrix tests. The file journal, not SQLite, decides recovery, so it works in the shim process with no daemon.
- **Pieces.** [04](04-clone-engine-and-journal.md).

### 4. Rename-based atomicity and never overwrite
- **What.** `renameatx_np(RENAME_EXCL)` (fails if the name exists), exclusive hard link for the index, `O_EXCL` file creation, `git worktree move` for the final name, rename of a temp file for every durable write, marker or seed written **last**.
- **Why.** A destination can be written by an editor or another Git client while we build; renaming into a free name is atomic and loses nothing. A half-written marker means "not complete", never "complete".
- **Where.** `clone/publish.rs`, `journal.rs` (`write_durable`), `deps/clone.rs`, `daemon/marker.rs`, `cli/shim.rs` (`write_atomic`), `daemon/migrate.rs`.
- **Pieces.** [04](04-clone-engine-and-journal.md), [11](11-dependency-sharing.md), [12](12-install-migration-and-state-layout.md).

### 5. Frozen contracts with shared golden files
- **What.** The wire schema, 66 golden files, `types.rs` and `backend.rs` change only at a gate with an owner-approved change request. Both the Rust daemon and the Swift app test against the same golden files.
- **Why.** Two programs written by different workers in different languages can only stay compatible if the contract is one file that both must pass. A frozen contract also lets lanes work in parallel.
- **Where.** `api/`, `server/error.rs` and `server/dispatch.rs` (tables compared with `x-errors` and `x-methods`), `stub.rs`, `app/Tests/TadpoleAPITests`. When the schema lacks a field the daemon encodes honestly instead of changing it (all-zero "not measured", `epochs.json` side file).
- **Pieces.** [06](06-api-protocol.md).

### 6. Stale-while-revalidate for slow reads
- **What.** Reads return the last known value at once; an old or missing value is refreshed on a background worker, and an event tells the client to ask again. A bounded wait (about a second) only for the first look.
- **Why.** Looks and space scans take seconds on large worktrees; a screen must never wait on them (owner bug: 11 s against a 10 s timeout). Removal and cleanup are the exception: they never use the cache.
- **Where.** `server/removal/` (`Looks` in `look_queue.rs`, `Glance` in `look.rs`, `Look` in `look_requests.rs`), `space_report.rs` (`peek_after` versus `removal_estimate`), the app's `RefreshCoalescer`.
- **Pieces.** [07](07-reconcile-coverage-and-looks.md), [08](08-space-cleanup-removal.md), [10](10-app.md).

### 7. Single writer
- **What.** One owner for each piece of state: the daemon for the registry and the marker; the shim and engine for the journal, records, spool and `tadpole-managed`; the CLI for the shim directory and plists.
- **Why.** No locking protocol across processes is needed when each file has one writer; readers (shim reads marker, daemon reads spool and journal) are tolerant of torn or missing data.
- **Where.** [12](12-install-migration-and-state-layout.md) ownership rules; `Server.registry: Mutex<Registry>`.

### 8. Hints are not truth
- **What.** Spool lines, events and RPC calls only choose what to look at sooner; every pass re-reads Git and the disk. Coverage is upgraded only on evidence.
- **Why.** Notifications get lost, reordered and forged; Git is authoritative.
- **Where.** `reconcile.rs`, `live.rs`, `spool.rs`, the `events.*` notifications that carry ids only.

### 9. Typed reasons, closed enums, exhaustive matches
- **What.** `DelegateReason`, `SkipReason`, `PendingReason`, `Refusal`/`Reason`, `Keep`, the error kinds: payload-free or small, mapped to wire strings by exhaustive `match`, so adding a variant fails to compile until every caller decides.
- **Why.** Free text cannot be counted, tested or localized, and never carries file contents by accident.
- **Where.** `core/src/types.rs` ("enums are deliberately exhaustive"), `report.rs::delegate_wire_name`, `ErrorKind::ALL`.

### 10. Unknown is never Yes
- **What.** Three-valued answers (`Idle::{Yes, No, Unknown}`, merge verdicts, activity, coverage `Unknown`, `Support::Unknown`); `Unknown` can only keep things as they are or push readiness away.
- **Why.** The costly error in this product is deleting or touching something that was in use.
- **Where.** `clone/idle.rs`, `classify/*`, `remove.rs`.

### 11. Seams for the machine and for time
- **What.** Traits for everything that touches the real world: `FsOps`, `IdleCheck`, `Host` (launchctl), `LaunchAgentRegistrar`, `LoginItemControl`, `Clock`, `Sleeper`, free-space function, `PmRunner`. Tests inject fakes; guard tests fail if a test names the real type.
- **Why.** Tests must never edit the owner's login items, home folder or real clock, and must be able to force a full disk, a lost race or a month passing.

### 12. Descriptor-relative, no-follow filesystem work
- **What.** `openat(O_NOFOLLOW | O_DIRECTORY)` chains, `fclonefileat` from the opened descriptor, `lstat` before trusting a marker or a spool, spool and status readers that refuse symlinks.
- **Why.** A path component swapped for a symlink mid-operation must not redirect a write. Where the code walks by path instead it says so (publication walks the worktree by path; the staging side is descriptor-relative).

### 13. Conservative defaults after loss
- **What.** A rebuilt registry comes back `Paused` and coverage `Unknown`; markers are re-synced from the registry at start; new rows start `Unknown`; the install date is recorded once and never lowered.
- **Why.** Losing state must make Tadpole do less, never more.

### 14. Additive, reversible migration
- **What.** Move state once with one `rename(2)`, never rewrite files, read both spellings for one release, refuse when anything is unclear, and keep a rollback copy.
- **Why.** The owner's own install runs the build; a failed migration must leave the old state intact and Git working.
- **Where.** `daemon/migrate.rs`, [12](12-install-migration-and-state-layout.md), R1 change request.

### 15. Honest evidence labels
- **What.** Every number and claim carries **[measured]**, **[modeled]**, **[inferred]** or **[unverified]**; a missed target is reported as a miss; owner decisions are kept apart from design proposals; superseded text is marked, not deleted.
- **Why.** The project is planned and reviewed by many short-lived workers; labels keep a guess from hardening into a fact.
- **Where.** [AGENTS.md](../../AGENTS.md), [swarm charter](../swarm-charter.md) section 7, every gate document.

## Owner decisions that shaped the build

These are **decisions** (the owner's words are in the linked entries); design notes in `docs/design/` are **proposals** until a decision entry says otherwise.

| Decision | Effect in the code | Entry |
|---|---|---|
| Git stays the source of truth; plain Git is the oracle; hand to Git when unsure | the whole fail-open shape | [brief, 2026-12-05 decision](../brief.md#the-decision) |
| Enrollment per repository; existing worktrees join automatically once safe (but re-share is off) | `enabled` marker; no adoption path (the report-only scan was retired 2026-12-17) | [enrollment](../brief.md#2026-12-05-enrollment-decision), [existing worktrees](../brief.md#2026-12-05-existing-worktree-decision) |
| Low-space policy: warn by default, optional decline per volume | `space_policy.rs` (setting only; the uncalled admission engine was archived and deleted, 2026-12-14 decision) | [low space](../brief.md#2026-12-05-low-space-decision) |
| Cleanup rules and the inactivity setting; default now 14 days | `classify/*`, `DEFAULT_INACTIVITY_DAYS` | [cleanup](../brief.md#2026-12-05-cleanup-decision), [inactivity](../brief.md#2026-12-05-inactivity-setting), [2026-12-08 decisions](../brief.md#2026-12-08-owner-decisions-2026-12-08-cleanup-default-t2c-rust-vfs-ci-old-branches-design-record-e7-brand-signing-ui-wording) |
| In-process shim, daemon-optional (D2) | `CloneHandler` links `CloneBackend` | [approvals D2](../brief.md#2026-12-06-owner-approvals-d2-v1-floor-noise-floor-census-copies) |
| D1 (decision 4 of 2026-12-06): an occupied destination is a failure and the hidden path is judged by a fixed rule. The E20 entry records the orchestrator applying that rule to the worker's measurements (not a new owner decision): hidden publication not adopted | `publish.rs`; `Publication::InPlace` default | [E20 outcome](../brief.md#2026-12-06-e20-outcome-early-writer-overwrite-closed-hidden-path-not-adopted-s3-relabelled) |
| D3c: typed delegate reasons on the contract | `DelegateReason`, `CreateOutcome` | [D3c approved](../brief.md#2026-12-06-d3c-change-request-approved-as-written) |
| Self-mend for red CI on `main` | small obvious breaks fixed by a worker PR; odd ones stop and ask | [self-mend](../brief.md#2026-12-06-self-mend-for-red-ci-on-main) |
| Product name Tadpole; internals renamed in one PR | R1 migration | [name](../brief.md#2026-12-06-product-name-tadpole-adopted-and-vocabulary-scope), [R1 implemented](../brief.md#2026-12-08-r1-implemented-the-rename-to-tadpole-as-one-pull-request) |
| Tier B: seed clone, no own package manager, opt-in marker; T2c schema change deferred | `deps/`, `deps_hook.rs` | [node deps](../brief.md#2026-12-08-node-dependencies-no-own-package-manager-seed-clone-chosen-pnpm-engine-on-hold), [2026-12-08 decisions](../brief.md#2026-12-08-owner-decisions-2026-12-08-cleanup-default-t2c-rust-vfs-ci-old-branches-design-record-e7-brand-signing-ui-wording) |
| MVP-only rule and "compute is not free"; cheap checks on PRs | CI shape | [MVP-only rule](../brief.md#2026-12-07-mvp-only-rule-compute-is-not-free-and-the-cheap-checks-ci-shape) |
| Removal lenient for clean, settled worktrees; CLI remove, cleanup, space and settings commands deferred (since then `tadpole remove` and `tadpole space` landed, #383 and #376; cleanup and settings commands still do not exist) | clean-settled exception; CLI has `remove` and `space` but no cleanup or settings command | [usability pass 1](../brief.md#2026-12-08-usability-pass-1-decisions-b1-fix-3-cli-remove-shim-2-dogfood-plan) |
| Install date: older worktrees are not Tadpole's to manage | `install_epoch.rs`, coverage rule | [install date](../brief.md#2026-12-08-install-date-worktrees-made-before-tadpole-was-installed-are-not-tadpoles-to-manage) |
| The shim may run `post-checkout` itself (D-H1) | `post_checkout.rs`, handler | [D-H1](../brief.md#2026-12-08-owner-decision-d-h1-the-shim-may-run-a-repositorys-post-checkout-hook) |
| App UI: popover plus window, polish before big features | `app/` structure | [app UI approved](../brief.md#2026-12-08-app-ui-design-approved-all-ten-section-6-answers-as-recommended) |
| VFS and Gate 2 parked; Rust build-output sharing parked; signing option A | no mount in the product; `vfs/` kept | [2026-12-08 decisions](../brief.md#2026-12-08-owner-decisions-2026-12-08-cleanup-default-t2c-rust-vfs-ci-old-branches-design-record-e7-brand-signing-ui-wording) |
| Swarm charter: orchestrator merges under a fixed rule; gates pause for the owner | merge flow in [13](13-testing-and-ci.md) | [swarm charter](../swarm-charter.md) |

## Not built yet (as decisions or patterns)

- A decision on whether ignored data other than credentials should block removal (open owner policy question in `remove.rs`).
- Review tokens in the wire (the schema is frozen; the daemon keeps reviews in memory).
- Re-share in production, and with it adoption: parked behind the owner's decision of 2026-12-06 that adoption is unavailable while re-share is off.
