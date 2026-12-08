# Naming: Tadpole

Decided by the owner on 2026-12-06 (relayed to the worker by the coordinating orchestrator; see the [brief entry](brief.md#2026-12-06-product-name-tadpole-adopted-and-vocabulary-scope)). This page records what was decided, what was not, and what is parked. It is a decision record, not a design. The measured design stays in [the tech design](design/tech-design.md).

## 1. The decision

- The product name is **Tadpole**, adopted 2026-12-06. Use "Tadpole" in new user-facing strings and in documentation.
- **Availability was UNCHECKED when written (2026-12-06); superseded 2026-12-07, see the next two bullets.** Nobody has searched crates.io, Homebrew, GitHub, domain names or trademark registers. The name may collide. Until the owner's availability check is done ([backlog item R1b](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#r1-rename-to-tadpole-after-gate-1-and-the-availability-check)), nothing public may use it (no published crate, no tap, no domain, no release asset).
- **Worker evidence for R1b (2026-12-07):** [naming-availability.md](naming-availability.md) records a read-only availability check. Its verdict is "conflicts" (a same-name Mac app for Claude Code users exists). It is evidence for the owner's decision, not the decision.
- **Owner decision, 2026-12-07 (R1b answered):** the owner **keeps the name Tadpole** and **accepts the remaining risk in writing**: no official trademark register was checked, an unverified signal of a US class 42 TADPOLE mark exists, and the owner may still commission a trademark search. The same-name Mac app is judged a non-issue (it is a Claude Code session switchboard, not a worktree or disk tool). Record: [brief entry](brief.md#2026-12-07-r1b-answered-the-owner-keeps-the-name-tadpole-and-accepts-the-remaining-risk). This does not authorize publishing a crate, tap, domain or release asset; those stay under their own items.
- **Internal identifiers stay `treepool` for now:** crate names, the binary, the `treepool/0` protocol string, the `<git common dir>/treepool/` paths (journal, marker, registry), the app bundle and source paths. They change together in **one rename PR after Gate 1** (item R1), not piecemeal. Do not rename anything mechanical before then. The repository and its documents keep the working title in file names and headings; new prose says Tadpole where it addresses a user.

## 2. Vocabulary: what it means here

These are **documentation and internal names only**. The UI and the CLI say "worktree" and "repository". The marketing tagline in the proposal ("More worktrees. Less disk.") is not adopted as a claim: any such statement needs a measured number with its label.

| Name | Means here | Maps to today | Status |
|---|---|---|---|
| Pond | The repository registry: which repositories are enrolled, their state (enabled, paused, moved) | `crates/daemon/src/registry/` (2.1), `crates/daemon/src/enroll.rs` (2.3), the `repos.*` RPC methods | adopted as a doc and internal name |
| Silt | The storage backend that makes a worktree's files cheap | the `StorageBackend` trait (`crates/core/src/backend.rs`, frozen), `CloneBackend` (`crates/core/src/clone/`); a future VFS backend would be another Silt | adopted as a doc and internal name |
| Hatchery | The create path: resolve, create, publish, journal, recover | `CloneBackend::create`, the creation journal and recovery (1.11), the git-shim `worktree add` handler (1.6b) | adopted as a doc and internal name |
| Ripple | Change events pushed to clients | `events.subscribe` in the RPC surface | adopted as a doc and internal name |
| Skimmer | Removal and cleanup | the removal items of Phase 5 (5.1 to 5.4) and the reclaim estimate | adopted as a doc and internal name |
| Clutch | Batch create of several worktrees from one request | nothing; **post-MVP** | name reserved only, no item |

Rules of use: a name appears in code comments, module docs, design documents and evidence files. It does not appear in a command, a flag, a menu, an error shown to a user or a wire field. Module and crate names are not changed to match (that would be part of R1 and is not planned; R1 renames the product prefix only).

## 3. What is not adopted

The [greenfield proposal](design/tadpole-naming-proposal.md) was written without the measured design. Where it conflicts with the tech design, the tech design wins. Specifically not adopted:

1. **REST `/v1` routes replacing JSON-RPC `treepool/0`.** The wire protocol stays JSON-RPC 2.0 over a user-owned Unix socket with the per-request version. No HTTP server, no port, no routes. (D3c's wire changes are made inside `treepool/0`, as approved.)
2. **mount, unmount, lease, overlay and materialize for the clone backend.** A clone-backend worktree is an ordinary directory. There is nothing to mount, no private overlay layer, no consumer lease, and nothing to materialize. These words describe the VFS design, which is parked behind [Track V](design/tech-design.md#vfs-status) and is not in the MVP. If the VFS backend is ever promoted, the words are reconsidered then, for that backend only.
3. **"tadpole" as the noun for a worktree.** A worktree is a worktree. "Tadpole" names the product. The proposal's "a tadpole is one managed workspace" would make documents, errors and Git output ambiguous.
4. **A `tadpole` executable, `tadpole-core`-style package names and a `pond/ silt/ hatchery/` source layout** before R1. The proposal's module tree is not a plan; the current crates are the structure.
5. **`spawn`, `mount`, `unmount`, `gc`, `du` and `clutch` commands.** The CLI of item 2.5 is `enroll`, `pause`, `resume`, `status`, `inventory`, `release`, `doctor`.
6. **Unmeasured claims** ("zero-copy", "instant", "100% Git compatible"). Small-file creation on the clone backend is currently slower than plain Git, which the demo states.

## 4. Ideas worth taking later

Not decided, not scheduled, not in the MVP. Each is a candidate for a post-Gate-5 change request or a post-MVP item, and each would need its own owner approval if it touches a frozen file.

| Idea | Why it may be worth it | Where it would land |
|---|---|---|
| Structured error codes (stable string `code`, `message`, `retryable`, `details`) | Clients and agents should not parse prose. The typed `not_implemented` and the D3c `DelegateReason` already point this way. | `api/schema.json` (frozen; change request) |
| Operation ids and idempotency keys for mutating calls | A retried `repos.enroll` or create after a daemon restart should return the first result, not a duplicate. | RPC layer plus the journal |
| Event cursors on `events.subscribe` | A client that reconnects should resume from a position instead of re-listing. | RPC layer, daemon event log |
| Exit-code classes for the CLI (usage, not found, conflict, unavailable, internal) | Scripts and agents can branch without parsing text. Item 2.5 already promises "clear exit codes"; a documented table would make that testable. | `crates/cli/` (2.5 or a follow-up) |
| A `path` command printing only the worktree path | Enables `cd "$(treepool path name)"` with no shell integration. A CLI cannot change the caller's directory. | `crates/cli/` |
| `--dry-run` semantics for mutating commands | Say exactly what would be created, changed or removed, with no mutation, and make that the same plan the real run executes. | CLI and the removal items (Phase 5) |

Cheap to check later, and no more than that: the proposal's operation states (queued, running, succeeded, partially_succeeded, failed, cancelled) and its rule that cancellation reconciles partial work. The journal and recovery items already cover the second half.

## 5. What is next

- **R1** renames the internals in one PR. *(Superseded 2026-12-07: R1 now runs alone just before packaging 6.1a and does not block W6; earlier text: "right after Gate 1 and before W6".)* See the [backlog](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#r1-rename-to-tadpole-after-gate-1-and-the-availability-check).
- **R1b** was the owner's availability check. **Answered 2026-12-07 by accepting the risk in writing** (see section 1). R1 still needs its own owner-approved change request for the frozen files, and runs alone just before packaging (6.1a).
- The R1 change request (draft, awaiting owner approval) is [change-requests/r1-rename-to-tadpole.md](change-requests/r1-rename-to-tadpole.md).
- Until then: new docs and user-facing strings say Tadpole; identifiers say `treepool`.

## 6. Sources

- Owner decision of 2026-12-06 on the name and vocabulary scope: the [brief entry](brief.md#2026-12-06-product-name-tadpole-adopted-and-vocabulary-scope). It was relayed by the coordinating orchestrator and is kept in an orchestrator brief outside Git; no source id has been assigned yet.
- Proposal text: [tadpole-naming-proposal.md](design/tadpole-naming-proposal.md) (a proposal, not a decision).
- Measured design the proposal is checked against: [tech-design.md](design/tech-design.md), [first-release.md](first-release.md).
