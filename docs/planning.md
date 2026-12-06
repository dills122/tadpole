# Planning swarm packet · Git worktrees with shared file data

> Historical proposal. The owner reopened both full architectures [S30]. The restricted-helper recommendation is superseded. Start with the [current design](architecture.md) and [swarm agenda](swarm.md). Earlier measurements remain evidence.

Working proposal, 2026-12-05. The owner has authorized research spikes only. Start with the [evidence](study.md). Prior [launcher findings](launcher-check.md) cover both Orchestrator harnesses and the installed Codex desktop worker outside its GUI. No further launcher testing is needed for this decision.

## User promise

An agent runs its usual Git command, sees the full tree immediately and can use ordinary editors, build tools and Git afterward. Unchanged eligible data shares disk space. A write through any application stays private to that file. Unsupported cases behave as ordinary Git. The user can turn the optimization off without migrating, unmounting or repairing existing checkouts. This does not isolate refs, credentials or agent permissions.

## Choose the smallest useful product

| Direction | Who benefits | Decision |
|---|---|---|
| No new tooling | Few overlapping worktrees or outputs dwarf sources | Best baseline. Use existing package/compiler caches. Remove obsolete worktrees through the owner's normal workflow. |
| Local assessment command | Owner unsure where disk goes | First choice. Estimate tracked versus generated footprint, eligibility and savings range. Show sample-based uncertainty and avoid collecting names or contents. |
| Scoped creation helper | Many simultaneous full checkouts with large unchanged tracked assets | Lead candidate. Integrate with the daemon through scoped PATH or an explicit workspace adapter. Test detached creation independently. |
| Upstream improvement | Existing direct tool can meet the safety contract | Prefer contributing or maintaining a small patch over a new index writer. No external contact or publication authorized. |
| Private seed per repository and target | Frequent cold starts, dirty/churning sources, repeated targets | Optional if exact-target reuse beats direct reuse including storage, refresh and cleanup. |
| Build artifact reuse | Outputs dominate | Separate opt-in integration with a build system that knows its inputs. Never import arbitrary ignored folders. |
| Mounted or lazy worktree | Extreme file counts, remote/offline constraints or no usable filesystem clone | Park until metadata, hydration or enumeration is proven to dominate. |
| Native Git change | Broad compatibility across launchers | Longer-term option. A checkout-time optimization inside Git could use Git's own conversion and index logic. Requires upstream design or distribution of a patched Git. |

## Proposed creation sequence

This is a design hypothesis based on [S1, S2, S6, S9, S17, S19, S23–S25, S29].

1. **Dispatch narrowly.** An opt-in per-launcher or per-project adapter finds only supported worktree-add calls. Pass everything else to a pinned original Git with the original argv, cwd, stdin/out/err and environment. Prevent recursion in child Git. Never guess at unfamiliar arguments, optional values or '--'. Avoid per-command repository scans. No shell interpolation or credential-bearing argument logs.
2. **Check eligibility before mutation.** Begin with detached explicit commit and new branch at an explicit commit on one APFS volume. Follow Git's repository discovery, ownership checks and overrides. Preserve repeated -C and -c in order. Start by passing through -B, --force, --orphan, --no-checkout, implicit branch guessing, sparse or partial repositories, submodules, custom index environment and enabled hooks. This intentionally narrows standalone Claude support. Agent settings that disable hooks must stay in force.
3. **Choose a source.** Prefer a matching commit in an existing checkout of the same trusted repository and volume. Compare target tree entries and expected modes. Treat the source as mutable. A matching tree ID alone cannot certify workspace bytes or metadata. No blanket directory clone from an agent-writable tree. Probe actual filesystem capability in scratch.
4. **Keep registration with Git.** Git creates the branch or detached HEAD and worktree metadata using --no-checkout. Re-read the registered HEAD and verify the intended target. From here on, never rerun add blindly. A failure may leave a registered worktree and a user-visible branch.
5. **Construct a fresh target index.** Use Git read-tree. Inspect attributes from the target index with check-attr --cached and effective config, including global, local and per-worktree changes. Only untransformed regular files with safe metadata qualify. Skip conversions such as autocrlf, ident, encoding, LFS and process filters. If checkout order or policy cannot be preserved, delegate the entire request before mutation.
6. **Clone and verify.** Use descriptor-relative, no-follow operations in private staging on the same volume. Validate the resulting file against the expected raw blob and mode. Reject unexpected metadata, changed inputs and symlink substitutions. Publish only verified files into paths owned by the operation. Avoid untrusted directory traversal, case collisions and overwriting an agent edit. Have Git materialize the remaining paths using its checkout rules. Batch paths with NUL framing. Refresh the index with Git. Benchmark the extra hashing and process cost.
7. **Finish once.** Return success only after checkout is ready. Until exact hook semantics are proven, bypass enabled hooks upfront. On interruption, stop child processes, preserve user data and report partial state through an explicit recovery path. Cleanup must distinguish the tool's temporary files from user work. Never reset a user's branch, force-remove dirty trees or prune unrelated registrations.
8. **Operate without a daemon.** Existing worktrees need no resident service after creation. Optional local diagnostics should distinguish optimized, partial, bypassed and failed requests, report the reason and separate measured bytes from estimates. Keep normal Git output parseable. A single disable switch should restore the original command path.

**Unresolved design boundary.** Git offers no single atomic transaction for registration, population and arbitrary hooks. A helper cannot promise transparency for every command. A limited compatibility contract plus conservative pass-through is easier to defend. A process killed after registration can leave partial state even when cleanup usually succeeds.

## Technology choices

| Component | Starting point | Cost or constraint |
|---|---|---|
| Local executable | Go if extending [S17]. Rust is an alternative for descriptor and platform APIs. | Test startup overhead on unrelated Git calls. Prefer Git subprocesses for index ownership. No database or network service required. |
| macOS | APFS clonefile family [S2], filesystem capability probe, block mapping [S28] for experiments | Same-volume restriction, metadata inheritance, late disk-full errors and rewrite erosion. A clone allocates file metadata immediately. |
| Linux | FICLONE [S20] where supported | Probe the actual mount. FIDEDUPERANGE [S21] can compare and share identical ranges after checkout, avoiding custom population at the cost of up-front writes and peak disk. Different experiment. |
| Windows | ReFS block cloning [S22] | Capability, alignment and filesystem constraints. Do not promise ordinary NTFS support. |
| Virtual view | Immutable lower tree, writable upper tree and deletion markers, e.g. OverlayFS [S5] | Mount permissions, copy-up, rename, watchers, recovery and base lifetime. User-space filesystems add packaging and service costs. |
| Smaller working set | Git sparse-checkout [S26] | Useful when an agent can work with a subset. Changes which files are visible. |

Only macOS was exercised. Git stores canonical blobs, sometimes packed or compressed. The reusable object for a filesystem clone is an actual checked-out file. A future cache would need a repository/trust scope, volume, commit or tree identity, conversion policy, materialized bytes and mode. Arbitrary filters can depend on external state. Prefer exclusion over trying to fingerprint them. Publish immutable generations, limit storage, protect active readers and garbage-collect only owned seeds. Avoid a global cross-project store.

## Decisions for the swarm

| Owner question | Proposed default | Evidence that would change it |
|---|---|---|
| Which workflows deserve optimization? | Local Orchestrator and detached codex-style checkouts with large assets | Actual workload measurements show output-heavy or short-lived checkouts dominate |
| Integrate, contribute or build? | Try a restricted upstream fix or adapter first | Tool still suppresses hooks, needs unsafe index manipulation or fails byte parity |
| Does a central store earn its cost? | No persistent seed initially | Repeated concurrent cold starts win with a pinned seed after counting retention |
| What if most savings are in builds? | Use existing package/build caches and segregate trust | One well-defined artifact type has verified inputs and repeatable net savings |
| How much fallback is acceptable? | Report eligible bytes and bypass frequency | Low coverage makes a transparent wrapper too complex for its actual benefit |

## Next decision gates

1. **Workload fit.** With owner-selected repositories, gather local aggregates over representative agent tasks. Record concurrent count, lifetime, tracked allocation, ignored outputs, rewritten bytes, target overlap and estimated eligible bytes. No filenames, contents or uploads. Park if even the upper bound cannot reach the owner's disk target.
2. **Correctness.** Replay the preserved regressions in a disposable adapter. Add linked worktrees, worktree config, case and Unicode collisions, path escapes, symlink swaps, xattrs and ACLs, SHA-256, sparse and partial checkouts, LFS, config changes, hook failure, disk full, signals, branch races and concurrent writers. Require baseline equivalence or an untouched preflight bypass. Any silent difference blocks adoption.
3. **Value.** Compare plain Git, restricted direct reuse and Git-managed index on the same task traces with clean and dirty sources. Include actual builds, teardown, cold and warm runs, burst creation, peak disk and elapsed time. Proposed hurdle remains ≥50% net space saving and ≤1.2× median creation through first status for a named workload. Report tail latency and bypass rate separately.
4. **Release decision.** If the restricted helper clears both gates, plan one opt-in Orchestrator slice with a kill switch and rollback demonstration. If only build reuse wins, split it into a separate proposal. If neither wins, retain a diagnostic or stop. No release is authorized by this packet.

[Source register](sources.md) · [Experiment index](spikes/README.md)
