# First release · Shared storage for Git worktrees

> **Historical scope draft, partly superseded (marked 2026-12-08, fixes [#187](https://github.com/dills122/tadpole/issues/187)).** This is the 2026-12-05 first-release scope. Three statements below are no longer true: "No implementation authorized" (Phase 0 and the swarm build are authorized, [AGENTS.md](../AGENTS.md), [S58], [S87], and the alpha is built and in use on this repository's own worktrees); the storage architecture "remains open" (the clone backend is the MVP path, see the [brief](brief.md)); and automatic re-share and adoption of existing worktrees are in the scope text, but re-share is **off by default** and adoption of existing worktrees, which depends on it, is unavailable (owner decision 1, 2026-12-06, [brief](brief.md#2026-12-06-swarm-preparation-decisions); worktrees made before Tadpole are reported as unmanaged or missed, not adopted; see [alpha guide](alpha.md) gaps 5 and 9).
>
> **Where to read now.** The current plan is the [install and setup design](design/install-and-setup.md) and the [brief](brief.md) (every owner decision, dated). The [README](../README.md) is the short current summary; the [alpha guide](alpha.md) has the real status, known gaps and what to report; measured results and owner gate records are in [docs/gates](gates/README.md); every owner decision, dated, is in the [brief](brief.md); the build plan that superseded this file is [backlog v2](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md); open work is in the GitHub milestones [Alpha polish](https://github.com/dills122/tadpole/milestone/1) and [Next features](https://github.com/dills122/tadpole/milestone/2). The text below is kept as the 2026-12-05 record and is not edited.

2026-12-05 · Planning swarm · Product scope [S45] · No implementation authorized

## Owner direction

A background app with a system tray or menu bar icon and a basic UI. Enable once per repository, automatically manage supported worktrees, flag misses, adopt existing worktrees once safe, retry busy ones quietly and re-share identical eligible data automatically [S37, S41, S42]. Include repository controls, all current worktrees, upstream merge status, normal and forced removal, stale-worktree cleanup and app settings. Management counts are desirable if inexpensive. The storage architecture remains open. UI simplicity does not narrow the storage goal.

## Proposed developer experience

| Surface | What you see and do |
|---|---|
| Tray or menu bar | Click to open All repositories. Shortcuts to Add repository, Review cleanup and Settings. Show an attention indicator for misses, service trouble or low space. Closing the window leaves management running. |
| All repositories | See every opted-in local project, enabled or paused, grouped by volume. Show free space, worktree counts, pending or missed coverage and cleanup candidates. Add an existing folder without copying it. Resolve a linked checkout to its repository so it is enrolled only once. |
| Repository | List every registered worktree including the primary checkout, detached and unmanaged entries. Show branch or revision, path, coverage, local changes, merge target and result, last observed activity, cleanup reason and estimated reclaimable space. Actions include inspect, remove, force remove and repository controls. |
| Review cleanup | Across all projects or one repo, filter and review candidates with reasons. Select ordinary removals, see a combined estimate, confirm, then see individual results. Force removal is a separate single-item action. |
| Settings | Warnings by default and optional minimum free space per volume for new managed worktrees [S43]. Inactivity defaults to 14 days (30 until the owner decision of 2026-12-08, #166) and is adjustable [S49]. Proposed additions are repository merge target, notification preferences and launch at login. No numeric free-space reserve selected. |

Keep the list compact. Put paths, checks and explanations in expandable details. Optional counts are managed now and distinct worktrees managed since enrollment. Do not double-count retries. Task names, session links and rich agent telemetry are outside this proposed initial UI.

## Three different actions

- **Disable management** pauses new enrollment and adoption. Existing managed worktrees remain usable and backed by the service. Show this explicitly and offer Resume.
- **Remove repository from app** first returns dependent worktrees to ordinary files. Check disk headroom and preserve Git state and private files. If a workspace is busy or export fails, keep it registered in the app and explain what remains. Never delete the repository, its branches or worktrees.
- **Remove worktree** deletes one linked checkout after review through Git. Leave its branch intact. Quitting the background service also needs a safe path for any dependent mounts.

## How cleanup earns a recommendation

Keep three independent facts visible. **Managed** describes storage coverage. **Merged into target** describes committed history. **Ready to remove** describes an eligible cleanup candidate. No single fact authorizes deletion.

1. Compare the current tip with the intended integration branch. Suggest the remote default when known and allow an override. A tracking branch like origin/feature can prove a push without proving integration into origin/main. Show the target and freshness. Offer refresh when remote information is stale.
2. Use ancestry for a positive history check [S46]. Display **Included in target**, **Not confirmed** or **Unknown**. A squash or rebase can change commit identity [S47]. Missing targets, shallow or stale history and failures need explanation. An ancestor can also be a newly created untouched branch, so inclusion alone says nothing about completion.
3. Surface inactivity as a review hint. Use the configured inactivity period or confirmed task completion. Last commit time alone cannot show whether a worktree is active. Unknown activity, local or ignored content requiring review, detached commits at risk, conflicts, submodules and uncertain integration keep an entry out of suggested batch removal.
4. Recheck immediately before acting. Refuse main, locked, busy, unavailable or changing worktrees. If safety cannot be established, stop. Distinguish a missing directory from stale registration and an offline volume. Never broadly prune registries during cleanup.
5. Report removed, skipped and failed items separately. Shared bytes still used elsewhere stay allocated. Report measured reclamation separately from estimates and pending frees.

## Normal versus forced removal

Git ordinarily refuses dirty linked worktrees. Force can discard changes and remove worktrees containing submodules. The primary checkout cannot be removed [S1]. Proposed app policy is stricter than Git for locked and busy worktrees.

Normal removal previews path, local and ignored data, and commits at risk. Force removal requires a separate explicit confirmation naming the worktree and explaining what may be lost, including staged, unstaged, untracked and ignored content. Surface nested repositories and detached commits. Offer preservation first. Never automatically escalate a failed removal to force or use force in bulk. No recovery guarantee after destructive confirmation.

## Acceptance walkthrough

Enroll a repository with busy and missed worktrees. Close and reopen the tray UI. Confirm quiet adoption, coverage and counts. Compare an integrated idle branch, a pushed-only branch, a squash merge and a dirty merged branch. Review cleanup and simulate activity resuming before removal. Demonstrate ordinary removal, separate force confirmation and cancellation, low-space behavior, disable/resume and removal from the app with intact files and index.

## Cleanup groups · 2026-12-05

Separate current worktrees, older or apparently unused worktrees needing review, and worktrees that pass removal checks [S48]. Proposed labels and rules follow.

| Group | Example reason | Suggested action |
|---|---|---|
| Current | Newly created at an old commit, or active again | Keep out of cleanup suggestions |
| Needs review | Long idle, merge likely but unconfirmed, or merged with local data to inspect | Show the evidence and unresolved checks. Exclude from bulk removal. |
| Ready to remove | Idle or known finished, current tip confirmed in the selected target, no local data or commits at risk, all protections checked | Eligible for confirmed ordinary removal. Recheck before acting. |

The main checkout and locked worktrees carry a separate protection indicator and cannot be selected. Busy, unavailable or uninspectable worktrees never qualify as ready. Activity resuming clears readiness. A stale-age preference uses observed worktree activity, not commit age. Insufficient history means unknown. Labels describe the last check. No automatic deletion or automatic escalation to force.

## Cleanup setting · 2026-12-05

Flag worktrees for review after 14 days of observed inactivity by default (30 until the owner decision of 2026-12-08, #166). Allow a configurable app default and a per-repository override [S49]. Proposed control under Settings → Cleanup is **Flag after [14] days of inactivity**. Repositories inherit the app default unless overridden. Changing the period updates review counts on the next check. Age alone never grants removal readiness or deletes anything. Update the tray quietly.

[Developer walkthrough](developer-walkthrough.md) · [Product overview](overview.md) · [Source register](sources.md)

[Draft MVP sprint plan](mvp-sprints.md) · Proposed sequence for owner review [S50].
