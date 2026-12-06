# Treepool

Shared storage and cleanup for Git worktrees.

Treepool is a proposed background tray app for developers running parallel coding agents. Enable a repository once. Supported worktrees share identical data when safe, edits stay private, and the app flags worktrees it misses. Git continues to own branches, staging, commits and merges.

## Where the project stands

The owner chose **Treepool** as the working title on 2026-12-05. The first-release scope is defined. Phases 0 and part of 1 to 3 are built and merged (clone backend creation path, registry, RPC server, enrollment, app shell, conformance harness); re-share is merged but off by default. On 2026-12-06 the owner prepared an implementation swarm: [backlog v2](docs/superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md) and the [swarm charter](docs/swarm-charter.md) govern the remaining work, which pauses for the owner at Gates 1, 2 and 5. There is no installable app yet. The Python scripts are research experiments for disposable repositories.

## Start here

| To understand | Read |
|---|---|
| The app and what the owner agreed to | [Product overview](docs/overview.md) and [first-release scope](docs/first-release.md) |
| Gate results and work board | [docs/gates](docs/gates/README.md) |
| What we test against | [Use cases and evaluation matrix](docs/use-cases.md) |
| What developers see and do | [Developer walkthrough](docs/developer-walkthrough.md) |
| What to build and how to verify it | [Swarm backlog](docs/superpowers/plans/2026-12-05-treepool-mvp-backlog.md), [MVP design](docs/superpowers/specs/2026-12-05-treepool-mvp-design.md) and the earlier [draft sprints](docs/mvp-sprints.md) |
| How storage could work | [Architecture options](docs/architecture.md) and [worktree lifecycle](docs/lifecycle.md) |
| What was actually tested | [Launcher coverage](docs/launcher-check.md), [feasibility study](docs/study.md) and [benchmark tables](docs/spikes/results/tables.md) |
| How to reproduce the experiments | [Experiment guide and raw records](docs/spikes/README.md) |
| How the plan evolved | [Decision history](docs/brief.md), [swarm agenda](docs/swarm.md), [discussion notes](docs/party-mode/memories/installed/memory.md) and [source register](docs/sources.md) |

The [earlier planning proposal](docs/planning.md) and the study preserve a superseded recommendation to narrow the product to checkout creation. The current goal includes automatic sharing throughout a worktree's life.

## Next decision

Confirm whether the MVP starts on macOS with APFS or also ships on Linux. The first proposed demo checks automatic sharing across edits and restores, independent Git state and recovery after restart. The virtual filesystem backed by a central store is a candidate. Backend selection remains open.

## Working locally

This private planning packet was copied from Research Depot. Use Treepool for subsequent project work. The original packet remains a historical copy. Read the experiment guide before running any script. Review private notes and machine-specific details before sharing any material.
