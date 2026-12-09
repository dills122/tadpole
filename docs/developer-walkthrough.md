# Developer walkthrough · planning swarm, rounds 1–7

2026-12-05 · Discussion open · [Product overview](overview.md)

## Agreed [S37, S41]

Enable once per repository. Automatically manage supported worktrees and flag misses. Re-share identical eligible data automatically as soon as it is safe. Keep the developer and agents in their existing Git workflows.

## Walkthrough for discussion

The following is a hypothetical product experience. Screen labels, notifications and transition policies are proposals. No application has been built.

1. Open a project and choose **Enable shared storage**. See the repository, existing worktrees, storage location, available space and any one-time permissions. Explain what will happen to already-open worktrees before enabling. Enrollment applies to the repository across launchers.
2. Start two Orchestrator tasks and a direct desktop task as usual. No worktree creation screen in this app is required. Assume two are managed and the third bypasses the service. This is a scenario, not a claim about desktop coverage.
3. Open the repository view. Show **2 managed · 1 using ordinary Git**, the time of the last check and a separate group for pre-existing worktrees. Reconcile against Git's registrations, including worktrees created while the service was off. If inspection fails, show **Coverage unknown**. Do not report a confirmed miss or full coverage from incomplete information.
4. For a confirmed miss show its path, branch or detached revision, known cause or **Reason unknown**, and an action that fits the cause. Example actions are **Check launcher setup**, **Retry check** and **Keep using ordinary Git**. Never silently replace an active workspace. Group repeated misses by cause.
5. Edit, stage, build and restore. No prompts for normal sharing. Show shared data once at repository level, private growth by task, generated output as a breakdown, and pending reclamation separately from measured free space. A managed worktree can still contain private data.
6. Finish through the usual tool. Respect Git's protections. Show what was actually freed and what remains shared. When disabling the app, distinguish stopping new management from exporting active worktrees. Preserve staged, unstaged, untracked and ignored data. Check export headroom first.

## Round 2 · Automatic adoption · 2026-12-05

Owner decision [S42] supersedes the proposed one-time review. Existing supported worktrees join automatically once safe. Busy worktrees show Pending. Retry without interrupting the agent.

### A busy repository

Illustrative opening view for eight existing worktrees. Five managed, two pending, one using ordinary Git on an unsupported volume. One build finishes and its workspace can safely join. The view changes to six managed, one pending, one using ordinary Git. No approval or agent restart.

Pending means the app expects to retry. Until the transition succeeds, the original workspace stays usable and no saving is counted. Preserve paths, staged and unstaged edits, untracked and ignored files. A clean status alone does not prove availability. If safety cannot be established, leave the workspace in place. Automatic migration with open applications remains unproven.

Proposed details show the reason when known, last check and whether waiting will help. A persistent setup problem gets an actionable flag. An inspection failure shows coverage unknown. Avoid repeated notifications for routine retries.

### The volume starts filling up

Show available space across the whole volume, recent growth attributable to this repository, and any pending reclamation separately. Proposed response is to release disposable unreferenced cache data and give one actionable warning. Never delete unfinished work or treat ignored output as disposable by default.

### Decision · 2026-12-05

Warn by default. An optional minimum free-space setting per volume declines new managed worktrees below the limit. Running tasks continue [S43].
No numeric threshold selected. Show the reason and retry instructions. No silent fallback to an ordinary checkout. The limit cannot control running builds or unrelated processes.

## Round 3 · A task finishes

Proposed experience. Distinguish the end of an agent session from removal of its worktree. If the launcher removes it, reconcile the registration and release unused shared storage automatically. If it remains, show the path, branch or detached revision, private allocation and estimated reclaimable space. Label task completion only if known. Inactivity alone proves nothing.

A review should surface unfinished edits, untracked and ignored files, locked or busy worktrees and commits that might lose their last reference. Do not treat a merged branch or clean status as permission to delete. Keep branch deletion separate. Report actual reclamation separately from estimates and delayed frees.

Decision · 2026-12-05. Track all opted-in repositories in the app and offer reviewed worktree removal with explicit confirmation [S44].

## Round 4 · All repositories

Proposed home for opted-in repositories on this machine. Show free space and configured minimum grouped by volume, then each repository’s managed, pending, missed and unknown coverage, private growth and retained worktrees. Offer filters for missed coverage and cleanup review. Count shared allocation once. Pending is a quiet retry. Do not label an unavailable repository empty.

Follow a volume warning into the repositories on that volume. Select a repository, then a retained worktree. Show path, branch or detached revision, private data and estimated space freed, with shared bytes excluded where still referenced. Treat coverage and task activity as separate fields. A managed worktree can also be retained.

Review removal with a fresh check for edits, ignored and untracked content, busy or locked state and commits at risk. If state changed, stop and refresh the review. Confirm the specific path. Use Git’s normal removal protections, leave the branch alone and report actual or pending reclamation. Never infer permission to delete from task completion.

## Round 5 · Tray app

[First-release tray app plan](first-release.md) [S45] covers repository controls, merge checks, cleanup, force removal and configuration. Agent session links remain optional future discussion. 

## Round 6 · Cleanup groups

Separate current worktrees, older or apparently unused worktrees needing review, and worktrees that pass removal checks [S48]. A new checkout of an old commit stays Current. A dormant experiment with an uncertain merge goes in Needs review. An idle, verified integrated checkout with no local data at risk can be Ready to remove. If activity resumes during review, withdraw it from the selection. 

## Round 7 · Cleanup settings

Flag worktrees for review after 14 days of observed inactivity by default (30 until 2026-12-08, [#166](https://github.com/dills122/tadpole/issues/166)). Allow a configurable app default and a per-repository override [S49]. For example, set one repository to 14 days, then choose Use app default to restore inheritance. The tray count updates quietly. Removal checks remain unchanged.

[Sources](sources.md)

[Draft MVP sprint plan](mvp-sprints.md) · Proposed sequence for owner review [S50].
