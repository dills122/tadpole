# Planning swarm · How should agent worktrees share disk space?

> **Historical, superseded (marked 2026-12-09, fixes [#187](https://github.com/dills122/tadpole/issues/187)).** This is the 2026-12-05 discussion agenda for the planning swarm. It is no longer open for discussion. It compares a virtual-filesystem route with a central store of ordinary files before the owner's 2026-12-06 decisions; since then the **clone backend** (APFS file clones, Git as the source of truth) is the MVP path and the virtual filesystem is a parked research track ([brief](brief.md)). **Where to read now:** the current plan is the [install and setup design](design/install-and-setup.md) and the [brief](brief.md) (every owner decision, dated); the build plan is [backlog v2](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md); the [README](../README.md) is the short summary. The text below is kept as the 2026-12-05 record and is not edited.

2026-12-05 · Open for discussion. Read [the full design](architecture.md) first. The [earlier experiments](study.md) supply failure cases and baselines. The narrow helper recommendation and the 50% savings hurdle were researcher proposals. Neither binds this discussion.

## Walk one file through both systems

Suppose main contains a 100 MiB asset and ten agents start at the same commit. Ignore metadata and Git history for this example. Ten ordinary extra full copies cost 1,000 MiB. Both routes could initially reuse the original allocation if a compatible immutable base is already available. A separate materialized seed could itself add 100 MiB. This is illustrative arithmetic.

| Event | Virtual view | Central store with ordinary files |
|---|---|---|
| Ten agents list directories but only one reads the asset | Project the name. Decode once if needed. Retain or evict regenerable read cache. | Create ten independent file entries with shared extents. No mount or hydration when read. |
| Main advances while the agents work | Each projection stays on its pinned base. | Existing clones keep their original bytes. New generation serves later requests. |
| Agent edits 4 KiB in place | Copy up the file or allocate private chunks. Compare whole-file cost with chunk cost. | Kernel separates affected extents. Allocation may exceed the write size. |
| Agent stages B then saves C by rename | Preserve C in the private layer. Git index retains B. New file may allocate the entire payload. | Git index retains B. Replacement file may have no shared extents. |
| Two agents restore exactly the original | Rebind the stable version to the shared original if handle and metadata semantics permit. | Discover equality. Re-share safely where supported or retain the duplicate until a controlled checkpoint. |
| Both generate identical binaries | Private names can reference verified identical content inside one trust scope. | Explore range deduplication or explicit artifact publication. No reuse of unvalidated build results. |
| Service crashes with dirty files | Recover private layer and journal. Provide offline export. | Native files are still accessible. Repair advisory records. |
| Nine agents finish | Release their view references after Git's normal safety checks. Keep the survivor's base and private data. | Git removes worktrees normally. Collect unused templates. Shared blocks remain allocated while referenced. |

## Product decisions worth making together

1. **Automatic sharing once safe is agreed [S37].** Decide how to handle long-lived writable mappings and how to report delayed reclamation.
2. **Repository enrollment is settled [S41].** Existing supported worktrees join automatically once safe [S42]. Busy worktrees stay pending and retry without interruption.
3. **What survives a crash?** Decide whether every workspace must stay readable with the service stopped, or remount plus offline export is acceptable. Identify the maximum recovery time.
4. **What belongs in scope?** Tracked files, package installations, ignored build outputs, untracked data and Git objects each have a different lifecycle. Decide whether sensitive paths can share physical data within a repository. Never expose filenames or contents across worktrees merely because data is shared.
5. **Low-space policy.** Warn by default. An optional minimum free-space setting per volume declines new managed worktrees below the limit. Running tasks continue [S43]. Track all opted-in repositories in the app and offer reviewed worktree removal with explicit confirmation [S44]. Separate current worktrees, older or apparently unused worktrees needing review, and worktrees that pass removal checks [S48].
6. **What is the deployment target?** Local Mac, Linux agent hosts, or both? Evaluate installation permissions, managed devices, IDE watchers and sandbox access. The architecture can support different backends without promising identical guarantees.

## Proposed comparative experiments · not run

Give both designs the same traces, plain Git as the oracle and the earlier direct clone tool as a creation-only baseline. Include a frozen checkout overlay, a Git-object projection, a multi-revision native store and a combined design where practical. A simgit-style platform split [S34] is another precedent to inspect. None of these routes has been selected.

| Experiment | What would distinguish the routes |
|---|---|
| Mostly unread monorepo, then status, search and IDE indexing | Measure bytes hydrated, metadata, first read, first status, full scan and peak space. Does the virtual view stay lazy? |
| Ten agents across three revisions, main changing during creation | Measure number of distinct stored versions, duplicate decoding, concurrent first-read latency and seed retention. Verify exact target bytes. |
| Twenty edit, atomic-save and restore cycles, with staged changes | Plot physical space after every cycle and after quiescence. Does usage return toward baseline? Require exact staged and unstaged diffs. |
| Repeated builds with identical outputs, then different flags | Measure storage for distinct binaries and ensure each build actually ran unless an independently verified cache policy applied. |
| Kill during write, rename, commit, mount loss or collection | Compare recovery with durable writes and Git state before the interruption. No loss of acknowledged durable data, silent empty tree or collection of live objects. |
| Remove all but one worktree, including dirty and locked targets | Respect Git's refusal behavior and surviving references. Compare space reclaimed, delayed frees, pins and offline access. |

Record physical bytes over time, peak, total byte-hours, read/write latency, CPU from hashing and decompression, correctness and recovery. Set workload-specific targets before testing. Reject an unsafe behavior without rejecting the whole architectural family.

## Next discussion

Flag worktrees for review after 30 days of observed inactivity by default. Allow a configurable app default and a per-repository override [S49]. Review the [Draft MVP sprint plan](mvp-sprints.md) alongside the [First-release tray app plan](first-release.md) [S45]. Continue the [developer walkthrough](developer-walkthrough.md) [S41]. Keep the [three-worktree walkthrough](lifecycle.md) for technical follow-up. Automatic sharing once safe remains agreed [S37].

[Sources](sources.md)
