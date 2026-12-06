# Shared storage for Git worktrees

2026-12-05 · Product planning · Developer walkthrough in progress

## The product in one sentence

Let developers and coding agents keep many full Git worktrees open while disk use grows mainly with the distinct data they create and keep.

Today a developer may have to delete an unfinished workspace to make room for another. The desired experience is to leave work in place, start the next task normally, and understand how much room is left. The primary user is the developer running parallel agents. The agents should need no new instructions.

## What is settled

- [First-release tray app plan](first-release.md) [S45] defines the basic UI and review workflow.

- Track all opted-in repositories in the app and offer reviewed worktree removal with explicit confirmation [S44].

- Enable once per repository, automatically manage supported worktrees and flag misses [S41].

- Preserve ordinary Git workflows. Git owns worktree registration, branches, history, staging, diffs, commits and merges.
- Private edits must stay private. Identical eligible content should share storage automatically as soon as it is safe, including after restores and rewrites.
- Explore the full life of a worktree. The initial checkout is only one point where duplication occurs.
- Cover Orchestrator with Codex and Claude and consider direct desktop and CLI use. Coverage must be visible because launch paths differ.

These reflect owner direction [S0, S8, S15, S30, S37, S40]. Detailed interaction rules, deployment and architecture remain proposals.

## How the app would feel

A local background service handles storage. A basic UI opened from the tray or menu bar handles setup, visibility and recovery. Agents keep using their current tools. The combined virtual filesystem and central store is the working design for discussion. A native-file backend remains an alternative if it serves the same experience.

| Moment | Developer or agent action | App behavior |
|---|---|---|
| Enable | Select a repository and check the launchers that use it | Explain coverage, permissions, storage location and how to turn it off. Adopt existing supported worktrees automatically once safe. Show busy ones as pending and retry without interrupting agents [S42]. |
| Start work | Ask Orchestrator, Codex or Claude for a worktree as usual | Present the requested revision as a full workspace. Indicate whether this worktree is managed or using ordinary Git. |
| Work in parallel | Edit, stage, build, switch branches and restore files | Keep changes independent. Reuse matching content automatically when safe. No prompts for routine sharing. |
| Check disk use | Open the repository view when space is low | Show shared data once, private growth by worktree, generated output, pending reclamation and volume headroom. Label estimates. |
| Finish | Remove a worktree through the usual workflow | Respect dirty and locked worktrees. Release unused data and explain why some space is still retained. |
| Leave or recover | Pause new managed worktrees or export an existing one | Provide a route back to ordinary files, including unfinished edits and Git state. Show required free space before exporting. |

### A concrete product demo

Enable one repository. Start three tasks at two different revisions. Edit and stage in one, run a build in another, and restore a large file in the third. The developer sees which worktrees are managed and where disk use grew. After the restore, duplicate storage falls automatically. Remove a finished task. Export the unfinished one and verify its staged and unstaged changes in ordinary Git.

The demo succeeds only if the developer can trust the workspaces, see actual storage benefit and leave without losing work. It is a proposed demonstration, not a result.

## Responsibilities and boundaries

- **Git and the agent tools** keep their existing jobs. The app does not schedule agents, choose branches, review code or provide a second Git client.
- **The local storage service** exposes independent working files, shares eligible data, manages retention and recovers interrupted work.
- **The developer controls** explain coverage and space use, manage repository enrollment and offer recovery and export. The tray UI is part of the first release.
- **Generated files** stay private to each workspace. Sharing identical bytes after a build is a product opportunity. Skipping builds or importing arbitrary ignored folders requires a separate policy.
- **Low disk space** · Warn by default. An optional minimum free-space setting per volume declines new managed worktrees below the limit. Running tasks continue [S43]. Unique new data still consumes space.

## Planning and delivery sequence

| Stage | Deliverable | Decision to advance |
|---|---|---|
| Product discussion | Agreed user journey, controls, coverage and recovery expectations | Owner agrees what the product promises in normal use and when space is low |
| Experience design | Setup, repository view, unsupported-launcher and export walkthroughs | A developer can tell what is managed and how to leave |
| Technical design | Architecture choice, component boundaries, operating costs and failure plan | Chosen design supports the agreed journey, with remaining risks named |
| End-to-end prototype | The three-task demo above, using disposable repositories | Compare Git behavior, peak disk growth, space after restores and recovery with ordinary Git |
| Opt-in pilot | Representative agent tasks, measured savings and rollback experience | Decide which workflows and platforms merit a release |

Planning can proceed now. Prototype and pilot work require separate authorization. No schedule, savings guarantee or platform commitment has been made.

## Current discussion

[Developer walkthrough](developer-walkthrough.md) · Enrollment is settled [S41]. Automatic adoption and quiet retries are agreed [S42]. Separate current worktrees, older or apparently unused worktrees needing review, and worktrees that pass removal checks [S48]. Flag worktrees for review after 30 days of observed inactivity by default. Allow a configurable app default and a per-repository override [S49].

## Why planning can start

Launcher tests [S16] and storage experiments [S19] establish useful mechanisms and concrete failure cases. They do not establish savings on the owner's projects, live GUI coverage or the reliability of the combined design. Those are prototype and pilot questions. Detailed synchronization, cache formats and filesystem APIs can wait until the product decisions require them.

[Architecture options](architecture.md) · [File lifecycle](lifecycle.md) · [Technical discussion agenda](swarm.md) · [Earlier measurements](study.md) · [Sources](sources.md)

[Draft MVP sprint plan](mvp-sprints.md) · Proposed sequence for owner review [S50].
