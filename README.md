<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/svg/undercurrent-dark.svg">
    <img src="docs/brand/svg/undercurrent-light.svg" alt="Tadpole" width="96" height="96">
  </picture>
</p>

# Tadpole

**Tadpole** is a planned macOS background app that lets you keep many Git worktrees open without paying for a full copy of your code in each one.

> **Name note.** The owner adopted the product name Tadpole on 2026-12-06. Availability of the name has not been checked. The repository, the Rust crates, the binaries (`treepool`, `treepoold`, the `git` shim), the protocol and the docs are all still called **treepool** and will be until a single rename PR after Gate 1. Read "treepool" in the code and docs as "Tadpole". The decision, what is parked, and the product vocabulary are in [naming](docs/naming.md) and the [brief](docs/brief.md). The logo and brand kit are provisional: see [brand](docs/brand.md).

## What it is and why

A **Git worktree** is an extra folder checked out from the same repository, so you can work on two branches at once. People who run several coding agents in parallel give each agent its own worktree. Every worktree holds a full copy of every tracked file, so ten agents on a big repository use about ten times the disk, and developers end up deleting unfinished work to make room.

Tadpole's idea: when a worktree is created, make each file an **APFS clone** of the same file in a sibling worktree. An APFS clone is an ordinary, separate file that shares its disk blocks with the original until someone changes it. Git does not know or care. Each worktree stays a normal folder of normal files, edits stay private to the worktree that made them, and disk use then follows what is actually different, not how many worktrees exist.

Enable it once per repository. Agents keep running plain `git worktree add`. Nothing is installed in your repository, and if Tadpole stops, your worktrees are still ordinary files.

## The idea in one picture

```mermaid
flowchart TB
  subgraph plain["Plain Git: each worktree is a full copy"]
    direction LR
    pa["Worktree 1<br/>file f"] --> pba[("Own blocks")]
    pb["Worktree 2<br/>file f"] --> pbb[("Own blocks")]
    pc["Worktree 3<br/>file f"] --> pbc[("Own blocks")]
  end
  subgraph tp["With Tadpole: files start as APFS clones"]
    direction LR
    ta["Worktree 1<br/>file f"] --> ts[("Shared blocks")]
    tb["Worktree 2<br/>file f"] --> ts
    tc["Worktree 3<br/>file f"] --> ts
    tb -. "after an edit, only the<br/>changed pages are new" .-> tp2[("Private blocks<br/>of worktree 2")]
  end
  plain ~~~ tp
```

*Disk use with plain Git grows with the number of worktrees. With Tadpole it grows with what differs. Generated files (`node_modules`, `target/`, build output) are never shared at creation and stay private in both cases, which limits the saving.*

## Goal and non-goals

**Goal.** Let developers and agents keep many full worktrees open while disk use grows mainly with the distinct data they create. Agents need no new instructions.

**Non-goals and rules we hold ourselves to:**

- **Git stays the source of truth.** Branches, the index, staging, commits, merges and which worktrees exist are Git's. Tadpole never writes the index and never replaces Git.
- **Plain Git is the test oracle.** Every behaviour is compared, step by step, with what Git alone would produce. A silent difference from plain Git blocks a release.
- **When in doubt, hand the job to plain Git.** If a request is unusual or the repository has something Tadpole cannot reproduce exactly (submodules, Git LFS, sparse checkouts, some hooks), plain Git does the whole job and the app reports that sharing was missed.
- **Not a sandbox.** Private edits are a storage property (copy-on-write), not a security boundary. Tadpole does not isolate processes or users from each other.
- **macOS on APFS only**, one volume per repository and its worktrees. No Linux, no Windows, no cross-volume sharing.
- **Never delete automatically.** Cleanup is reviewed by you, and forced removal is one item at a time.

## How it works, in simple words

```mermaid
flowchart TD
  agent["An agent or developer runs<br/>git worktree add"]
  shim["git shim<br/>a small program named git, placed first<br/>on the launcher's PATH"]
  supported{"A form we handle?<br/>and is the repo eligible?"}
  plaingit["Plain Git does the whole job<br/>unchanged output and exit code<br/>the app shows the worktree as missed"]
  engine["Clone engine<br/>clone each file from a sibling worktree<br/>check it equals what Git would write"]
  git["Real Git<br/>registers the worktree, fills any rest<br/>and builds the index"]
  tree[("Ordinary worktree<br/>files share blocks")]
  daemon["Background service<br/>registry, reconcile, space and cleanup"]
  ui["Menu bar app and CLI<br/>show repos and worktrees<br/>no rules of their own"]

  agent --> shim --> supported
  supported -- "no, or any doubt" --> plaingit
  supported -- "yes" --> engine
  engine <--> git
  engine --> tree
  plaingit --> tree
  shim -. "tells the service afterwards" .-> daemon
  daemon --> ui
```

1. **The shim.** A tiny program named `git` sits ahead of the real one on the launcher's PATH. It recognises only `git worktree add` in two shapes and passes everything else straight to real Git.
2. **The eligibility check.** A pure function decides whether Tadpole may handle this request. Any doubt becomes a typed reason to delegate to plain Git.
3. **The clone engine.** It clones each file from a sibling worktree into private staging and checks it against the Git object it must equal, so a changed or dirty source can never leak into a new worktree.
4. **Real Git** still registers the worktree, writes the index and fills whatever the engine skipped.
5. **The background service** keeps a rebuildable registry that mirrors Git, reports which worktrees are covered, and later measures space and proposes cleanup. The menu bar app and the CLI only talk to it; they hold no rules of their own.

### Creating a worktree safely

```mermaid
flowchart TD
  s1["1  Lock the repo, write an op record<br/>git worktree add --no-checkout"]
  s2["2  Stage: clone every file into a private<br/>staging folder, hash each against its Git blob"]
  s3["3  Publish: link staged files into the worktree<br/>never replace a file someone else created"]
  s4["4  Git fills the rest and refreshes the index<br/>Tadpole never writes the index"]
  s5["5  Finish: mark the worktree managed<br/>delete staging and the op record"]
  ok(["Worktree ready"])
  fail["Interrupted, out of space, or an<br/>occupied name was found<br/>keep everything, delete nothing"]
  pending["Journal shows a step started, not finished<br/>worktree is flagged Pending<br/>a retry is told the path exists"]
  recover["Recovery replays the journal<br/>and finishes or reports the creation"]

  s1 --> s2 --> s3 --> s4 --> s5 --> ok
  s2 -.-> fail
  s3 -.-> fail
  s4 -.-> fail
  fail --> pending --> recover
```

Every step is written to a journal as started, then done. Between registration and the end, plain Git also lists a half-filled worktree, so Tadpole flags it **Pending** instead of pretending otherwise. If anything fails, nothing is deleted; the worktree, staging and the record stay so that recovery can decide. An early editor save or a staged change that lands in that window is never overwritten (plain Git itself overwrites both, [measured, 3 of 3 trials](docs/gates/evidence/e20.md)).

## Current status

**As of 2026-12-06, main at `bde6486`. Early build, no installer.** Testers start with the [alpha tester guide](docs/alpha.md), which also lists the known gaps. Numbers below carry a label: **[measured]** committed raw data, **[modeled]** arithmetic on stated inputs, **[inferred]** reasoning from code, **[unverified]** nobody has checked. Details and sources are in the [tech design](docs/design/tech-design.md) and the [evidence files](docs/gates/evidence/).

| Part | State |
|---|---|
| Clone engine (`crates/core`): eligibility, volume probe, verified clone, Git inspector, create path, journal and crash recovery, idle detector | Built and merged |
| Re-share (put sharing back after Git rewrites a file) | Merged but **off by default**. Safety is not established for processes the OS cannot describe. Adopting existing worktrees depends on it, so that is unavailable for now |
| Conformance harness (disposable fixtures, plain-Git oracle, physical disk measurement) | Built |
| Git shim | Built. Eligible `worktree add` requests are created in-process through the clone engine; everything else passes straight to real Git (PR #73). Only two command shapes are taken over today (`-b <name> <path> <commit>` and `--detach <path> <commit>`, with the commit written out); other shapes pass to Git and get no sharing, silently ([alpha gaps](docs/alpha.md)) |
| Background service | Registry, enrollment and the reconcile loop built. 11 of the 15 RPC methods answer for real (repositories, worktree list and inspect, settings, diagnostics and events). The four worktree-removal and cleanup methods (`worktrees.remove`, `worktrees.forceRemove`, `cleanup.candidates`, `cleanup.remove`) answer "not implemented" (PRs #68, #69) |
| CLI | Built as a client of the service: `enroll`, `pause`, `resume`, `release`, `status`, `inventory`, `doctor` (PR #68). It needs the service running |
| Menu bar app | SwiftUI shell with repositories and worktrees views, plus enroll, pause, resume and remove-from-app, each behind a confirmation that says no files are deleted. Space shows "unknown" until measured, never 0 B. Space and cleanup screens not started (PR #78). A worktree removal dialog exists (PR #84), but the service methods behind worktree removal are not built yet. The app is not part of the alpha path and has not been checked against the real service [unverified] |
| Savings demo | Merged: `treepool-demo`, see [what you can try today](#what-you-can-try-today) |
| Space accounting, cleanup, removal | Planned. A building block (a one-pass physical extent inventory) is merged |
| Brand kit | Provisional logo and menu bar mark merged ([brand](docs/brand.md)); name availability still unchecked |
| Virtual filesystem track | Research experiment, see below |

**Done since this table was first drafted:** the typed Delegate outcome and an "unmeasurable" space slot (D3c), the demo's post-merge fixes, the end-to-end alpha flow with real binaries and a tester guide, and the app's enroll, coverage, pause, resume and remove dialogs (PR #84). **Open right now:** faster CI that skips macOS for docs-only changes (PR #77), launcher coverage reporting (PR #83), merge-target and ancestry checks (PR #82), activity and inactivity classification (PR #81), and load and flake follow-ups (PRs #85, #86). Until coverage reporting lands, the CLI shows coverage as unknown and space as `0 B`, which means not measured.

### What the evidence says so far

| Claim | Result | Label |
|---|---|---|
| Disk cost of one added worktree of a 160 MiB tracked checkout | Plain Git 167,833,600 B; clone path 57,344 B (isolated disk image, 3 identical runs) | [measured] ([design](docs/design/tech-design.md#scaling-to-n-worktrees-per-repo)) |
| Ten worktrees plus a build-and-edit workload on a small Rust project with no dependencies | 7.6 to 12.0 MiB on the clone path against 19.0 to 23.5 MiB on plain Git. This fixture has no `node_modules`, so it says nothing about dependency-heavy repos | [measured] ([1.12](docs/gates/evidence/1.12.md)) |
| Build output and edits equal plain Git's in every worktree; no stale artifact | 30 of 30 runs | [measured] ([1.12](docs/gates/evidence/1.12.md)) |
| **Creation speed on many small files** | **Slower than plain Git.** At 2,000 files of 2 KiB the clone path took about 5.7 times plain Git for one worktree and about 6.7 times for ten at once. On a few large files it is about 1.25 times. Per-file filesystem work, not hashing, is the main cost. The fixed Gate 1 speed line is missed as built | [measured] ([E1](docs/gates/evidence/e1.md)) |
| Disk returns after files are rewritten and then restored | **0% returns with re-share off**, in 3 of 3 runs. A bypass experiment that overrides the safety check returned it fully, which is not a product claim | [measured] ([1.7b](docs/gates/evidence/s2-idle-disk.md)) |
| Whole-family saving as worktrees multiply | About 64% at 10 added worktrees and 75% at 200, from assumed inputs. It falls toward zero if generated data dominates or the worktrees drift away from the shared blocks | [modeled] ([design](docs/design/tech-design.md#scaling-to-n-worktrees-per-repo)) |
| The demo on a generated repository of 400 small files, 3 worktrees | Plain Git 10.1 MiB against 940 KiB with Tadpole, same files and modes (parity pass). One run on a very busy machine, a debug build and synthetic random files, so the timings in it are not claims and the disk figure is not a real-repository result | [measured] ([demo](docs/demo.md)) |
| Duplication already present in real multi-worktree repositories | 78% to 98% of tracked bytes are byte-identical across worktrees. This is a ceiling on what sharing could save, not a saving | [measured], then [modeled] ([E0](docs/gates/evidence/e0.md)) |
| Savings on real repositories with dependencies | **Not measured yet.** Gate 1 requires at least 50% less physical space on at least 3 real repositories; that run has not happened | [unverified] |

**What this means.** The storage idea works on the tested fixtures: new worktrees cost almost nothing on disk and match plain Git. The price today is creation time on small-file repositories. Whether that is acceptable, and whether real repositories save enough, is what Gate 1 decides. Tadpole makes no savings claim beyond the rows above.

### The virtual filesystem option

A second storage approach is being tested in parallel: a user-space filesystem mounted over NFS on loopback, which would share data without clones and could re-share even while files are open. A corrected V.1 run on 10 worktrees met all three fixed speed targets in both modes with 0 failures, on a very busy host and with read-only mounts [measured, [V.1](docs/gates/vfs-v1.md)]. A V.2 prototype showed that file handles survive a server kill and restart [measured, [V.2](docs/gates/evidence/v2-prototype.md)]. It has no write path, and it is not a promotion: the decision to replace clones with it is the owner's, at Gate 2.

## How the pieces fit, and where the VFS track sits

```mermaid
flowchart TD
  subgraph who["Who calls"]
    agents["Agents and launchers<br/>Codex, Claude Code, terminals"]
    app["Menu bar app<br/>SwiftUI, thin"]
    cli["CLI"]
  end
  shim["git shim"]
  subgraph svc["Background service, one per user"]
    rpc["JSON-RPC over a Unix socket"]
    reg[("Registry, SQLite<br/>rebuildable from Git")]
  end
  subgraph core["core library: one StorageBackend interface"]
    clone["Clone backend<br/>the MVP path, built"]
    vfs["VFS backend<br/>NFS loopback<br/>experiment, not wired in"]
  end
  git["Real Git<br/>the source of truth"]
  apfs[("APFS volume<br/>clonefile and physical extents")]

  agents --> shim
  app --> rpc
  cli --> rpc
  rpc --> reg
  shim --> clone
  rpc -.-> clone
  clone --> git
  clone --> apfs
  vfs -.-> apfs
  vfs -. "replaces clone only if it<br/>passes Gate 2" .-> clone
```

The service is optional for creating a worktree: the shim runs the engine in its own process, so agents still get working worktrees if the service is stopped or being upgraded. Git comes first in authority, then the filesystem, then the registry, which is advisory and can be rebuilt. The app owns nothing.

## What you can try today

There is no installer and no supported way to use Tadpole inside your own projects yet. The [alpha tester guide](docs/alpha.md) shows the closest thing: enroll a repository, run the real service and CLI, and create worktrees through the shim. What works today:

- **Read how it was designed and tested.** Start with the [tech design](docs/design/tech-design.md) and the [evidence files](docs/gates/evidence/).
- **Run the checks** (see [Build and test](#build-and-test)). The conformance tests create small disposable APFS disk images and compare the clone path with plain Git.
- **The savings demo.** `treepool-demo` makes a disposable copy of a Git repository, creates worktrees both ways (plain Git, then Tadpole's clone engine) on fresh isolated disk images by default, and prints the time and disk each cost, plus a check that every worktree matches plain Git. It only reads your repository, installs nothing and cleans up after itself. From a checkout of this repository:

  ```sh
  cargo run -p treepool-demo --release -- <path-to-a-git-repository> --worktrees 5
  ```

  Options, a no-repository-of-your-own recipe and how disk is measured are in [docs/demo.md](docs/demo.md). It prints the creation-time cost every run, which today is slower than plain Git on small files. 
- **The research scripts** in [docs/spikes](docs/spikes/README.md) reset and delete their own temporary worktrees. Run them only on disposable repositories, as that guide says.

## Build and test

Requirements: macOS with APFS (all measurements so far are from one Apple-silicon Mac), a Rust toolchain (the repository pins 1.97.1 in `rust-toolchain.toml`, so `rustup` selects it) and Xcode with Swift for the app. The tests were written and run on macOS 26.6.2 with Apple Git 2.50.1.

```sh
scripts/check.sh
```

That is the single check command. It runs, in order, and stops at the first failure: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, then `swift build` and `swift test` in `app/`. On a busy machine it can take many minutes because several tests build and detach disk images. CI runs the same script on a macOS runner and requires the isolated disk images to work, so a skipped disk test fails there.

## Repository layout

| Path | What is there |
|---|---|
| `crates/core` | Clone engine and storage logic: eligibility, verified clone, Git inspector, journal, idle detector, re-share |
| `crates/git-shim` | The `git` shim binary, see its [README](crates/git-shim/README.md). Never put it on your own PATH |
| `crates/daemon` | `treepoold`: registry, RPC server, enrollment, reconcile |
| `crates/cli` | `treepool` command line, a client of the service |
| `crates/demo` | `treepool-demo`, the savings demo |
| `crates/conformance` | Test harness: fixtures, plain-Git oracle, scenarios, disk measurement |
| `app/` | SwiftUI menu bar app (a Swift package) |
| `api/` | The JSON-RPC schema and golden messages between the service and its clients |
| `vfs/` | The virtual filesystem experiment (NFS loopback server and benchmarks) |
| `scripts/` | `check.sh`, and `census/` for surveying disposable copies of real repositories |
| `docs/` | Design, decisions, plans, gate results and evidence; also [naming](docs/naming.md), [demo](docs/demo.md) and [brand](docs/brand.md) |

## Where to read more

| To understand | Read |
|---|---|
| The whole technical design, with every diagram and number labelled | [Tech design](docs/design/tech-design.md) |
| What the first release includes and the screens | [First release](docs/first-release.md), [developer walkthrough](docs/developer-walkthrough.md), [overview](docs/overview.md) |
| Try it, and the name | [Alpha tester guide](docs/alpha.md), [savings demo](docs/demo.md), [naming](docs/naming.md), [brand](docs/brand.md) |
| What we judge it against | [Use cases and scenarios](docs/use-cases.md) |
| Measured results and gate records | [Gates](docs/gates/README.md) and [evidence](docs/gates/evidence/) |
| What is left to build, item by item | [Backlog v2](docs/superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md) |
| How the autonomous build is run | [Swarm charter](docs/swarm-charter.md), [AGENTS.md](AGENTS.md) |
| Every owner decision, dated | [Decision brief](docs/brief.md) and the [source register](docs/sources.md) |
| Earlier research | [Feasibility study](docs/study.md), [architecture options](docs/architecture.md), [spike results](docs/spikes/results/tables.md) |

### Roadmap

```mermaid
flowchart LR
  p0["Phase 0<br/>foundation and<br/>test harness<br/>done"]
  p1["Phase 1<br/>clone backend<br/>mostly done"]
  g1{{"Gate 1<br/>creation numbers<br/>owner reviews"}}
  p2["Phase 2<br/>service and CLI<br/>in progress"]
  p3["Phase 3<br/>menu bar app<br/>in progress"]
  g2{{"Gate 2<br/>VFS promotion<br/>owner decides"}}
  p4["Phase 4 to 5<br/>space, cleanup,<br/>removal"]
  g5{{"Gate 5<br/>inventory, space<br/>and cleanup safety<br/>owner reviews"}}
  p6["Phase 6<br/>pilot-ready build<br/>unsigned"]

  p0 --> p1 --> g1 --> p2 --> p3 --> p4 --> g5 --> p6
  g1 --> g2
  g2 -. "may change the backend" .-> p4
```

The build is run by an autonomous swarm of workers that pauses and reports to the owner at Gates 1, 2 and 5. Gate 1 has not been run: it compares creation speed and space against plain Git on fixed, pre-agreed lines, and a miss is recorded as a result, not hidden. Signing, notarization and publishing are outside what the swarm may do.

Private planning workspace: review notes and machine-specific details before sharing any material. The owner's list of repositories used for surveys is kept outside Git.
