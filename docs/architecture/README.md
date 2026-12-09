# Tadpole architecture, as built

2026-12-08 · written from the code on `main` at `8ee5fd9` (after the rename to Tadpole, R1). Where an older document and the code disagree, the code wins and the older document is named as stale in the piece that touches it.

**In plain words.** Tadpole makes extra Git worktrees cheap. When an agent or a person runs `git worktree add`, a small program called the *shim* (it is named `git` and sits first on `PATH`) checks that it is safe, then fills the new folder with copy-on-write clones of files that already exist in a sibling worktree. Git still owns branches, the index and everything else. A background service (`tadpoled`) keeps a list of repositories and worktrees, measures disk, suggests cleanup and does safe removal. A command line (`tadpole`) and a menu-bar app talk to the service. If any part stops, plain Git and plain files still work.

This directory is the definitive tour of how that is built, stage by stage and piece by piece. It describes what exists on `main`. Things that are designed but not built are named under "Not built yet" in each piece and are never described as working.

## Reading order

| # | Piece | What it answers |
|---|---|---|
| [01](01-system-overview.md) | System overview | What are the processes, files and sockets, and how do they connect? |
| [02](02-shim.md) | The `git` shim | How does one `git worktree add` get intercepted, and when does it step aside? |
| [03](03-eligibility.md) | Eligibility | Which repositories may use clones, and which must go to plain Git? |
| [04](04-clone-engine-and-journal.md) | Clone engine and journal | How is a worktree built from clones without ever overwriting anything, and how does a crash get settled? |
| [05](05-daemon.md) | The daemon | What runs in `tadpoled`, which threads and locks, what is in the registry, what happens at start? |
| [06](06-api-protocol.md) | API and protocol | What exactly do the app and the CLI say to the daemon, and what are the rules of that language? |
| [07](07-reconcile-coverage-and-looks.md) | Reconcile, coverage and looks | How does the daemon keep its list true, label each worktree, and keep slow facts fresh without freezing? |
| [08](08-space-cleanup-removal.md) | Space, cleanup and removal | How is disk accounted for, how are worktrees judged ready to remove, and how is removal made safe? |
| [09](09-cli-and-service.md) | Command line and service | What can `tadpole` do, how is the service started and kept running, how does `doctor` help? |
| [10](10-app.md) | The app | How is the menu-bar app built, how does it find and follow the daemon, and how is it tested? |
| [11](11-dependency-sharing.md) | Dependency sharing (Tier B) | What is the seed clone of `node_modules`, why is it off by default, and what protects against mistakes? |
| [12](12-install-migration-and-state-layout.md) | Install, migration and state layout | What is on disk and who owns it, how did the rename move old state, and how do you go back? |
| [13](13-testing-and-ci.md) | Testing and CI | How is correctness established against plain Git, what runs when, and how does a change reach `main`? |
| [14](14-safety-invariants-and-failure-modes.md) | Safety invariants and failure modes | What rules never bend, what fails open or refuses, and which real failures shaped them? |
| [15](15-decisions-and-patterns.md) | Decisions and patterns | Which patterns recur and why, and which owner decisions shaped the build? |

Suggested order: read 01 first for the map, then follow a `git worktree add` through 02, 03 and 04, then the daemon pieces 05 to 08, then the front ends 09 and 10, then 11 and 12, and finish with 13 to 15 for how it is checked and why it is shaped this way. Each piece starts with a plain-words paragraph, then the detail, and ends with what is **not built yet**.

## One-page system picture

```mermaid
flowchart LR
  subgraph callers["Callers"]
    agent["Agent or person<br/>runs git worktree add"]
    user["Person"]
  end
  subgraph proc["Programs of this repository"]
    shim["git shim<br/>crates/git-shim"]
    cli["tadpole CLI<br/>crates/cli"]
    app["Tadpole menu-bar app<br/>app/ SwiftUI"]
    daemon["tadpoled daemon<br/>crates/daemon"]
  end
  core["tadpole-core library<br/>clone engine, Git wrappers,<br/>space, classify, deps"]
  realgit["Real Git<br/>pinned path"]
  subgraph disk["On disk"]
    repo["Repository .git/tadpole/<br/>enabled marker, journal, ops, spool, lock"]
    state["Application Support/Tadpole/<br/>tadpole.sock, registry.db"]
  end
  agent --> shim
  shim -- "in-process" --> core
  shim -- "pass through: exec" --> realgit
  core -- "spawns" --> realgit
  shim -- "journal, spool" --> repo
  user --> cli
  user --> app
  cli -- "JSON-RPC over Unix socket" --> daemon
  app -- "JSON-RPC over Unix socket" --> daemon
  daemon --> core
  daemon --> state
  daemon -- "writes the enabled marker, reads the spool" --> repo
```

*The shim never needs the daemon. The daemon never sits on the path of a `git` call.*

## Legend

- **Evidence labels** used throughout, as in the rest of the repository: **[measured]** a committed run; **[inferred]** reasoned from the code or from how the platform works; **[unverified]** nobody checked. An unlabelled statement was read directly from code or a test, and the file or symbol is named next to it.
- **Paths** are relative to the repository root. `<common>` means the repository's Git common directory (the `.git` folder of the main checkout). Symbols are written as `module::Name` or `file.rs`.
- **Item ids** such as `1.6b` or `E20` are work items of [backlog v2](../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md) <!-- legacy-name: link target is a historical file whose name is kept -->; their evidence notes are in [docs/gates/evidence](../gates/evidence/). Many of those older notes still use the pre-rename product name in paths and are stale on that point only. The code wins.
- **Crate names versus folders.** Crate directories keep short names (`crates/core`, `crates/daemon`, `crates/cli`, `crates/git-shim`, `crates/conformance`, `crates/demo`). Their package names are `tadpole-core`, `tadpole-daemon`, `tadpole-cli`, `tadpole-git-shim`, `tadpole-conformance`, `tadpole-demo`. Binaries: `tadpole`, `tadpoled`, `tadpole-stub` (a stub daemon), `tadpole-demo`, and the shim, which is built as `git`.
- **Diagrams** are Mermaid and render on GitHub. Solid arrows are calls or data flow; dashed arrows are optional or conditional.

## Related older documents

- [`docs/architecture.md`](../architecture.md) is an early storage-design exploration (virtual filesystem against central store). It is a proposal record, not a description of the build.
- [`docs/design/tech-design.md`](../design/tech-design.md) is the pre-build sketch with the old names; this directory supersedes it for anything built.
- [`docs/how-it-works.md`](../how-it-works.md) is the long-form product explanation and the measured numbers.
- Owner decisions are in [`docs/brief.md`](../brief.md); the rules the swarm followed are in the [swarm charter](../swarm-charter.md).
