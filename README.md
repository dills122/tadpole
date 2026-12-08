<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/svg/undercurrent-dark.svg">
    <img src="docs/brand/svg/undercurrent-light.svg" alt="Tadpole" width="96" height="96">
  </picture>
</p>

# Tadpole

**Keep many Git worktrees open on a Mac without paying for a full copy of your code in each one.**

[![CI](../../actions/workflows/ci.yml/badge.svg?branch=main)](../../actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

- **What it does.** When a worktree is created, Tadpole makes each tracked file an **APFS clone** of the same file in a sibling worktree, so the new worktree shares disk blocks with it until a file is edited. Git stays the source of truth, and anything Tadpole cannot reproduce exactly is handed to plain Git.
- **Why it matters.** People who run several coding agents in parallel give each one its own worktree, and every worktree normally holds a full copy of the tracked files. Ten agents on a big repository use about ten times the disk.
- **Status: alpha.** There is no installer and no supported use in your own projects yet. You build it from source, and you can try it on a throwaway copy of a repository.

**Try it in 10 minutes:** the [alpha tester guide](docs/alpha.md#try-it-in-10-minutes) builds it, enrolls a disposable copy of a repository, creates worktrees through the shim and shows what they cost. Nothing is installed and your own repository is never written to.

### What the numbers say today

Every number has a label and a source document. **[measured]** is committed raw data, **[modeled]** is arithmetic on measured data. A result that misses its target is reported as a miss.

| Question | Result | Label and source |
|---|---|---|
| Disk cost of tracked files | **96.2 to 99.4% less** physical space than plain Git for 10 worktrees of three real repositories (tracked files only, no build). On a 160 MiB tracked fixture one added worktree costs 56 KiB, against 160 MiB with plain Git | [measured], [Gate 1](docs/gates/gate-1.md) |
| With `node_modules` and a build | Cloning alone saves **13.2 to 24.7%** on three measured JavaScript repositories and about 0% on a fourth that has very heavy dependencies, because installed dependencies are untracked and each worktree installs its own | [measured], [Gate 1b](docs/gates/gate-1b.md) |
| Sharing dependencies too | With the package-manager store on the same volume, pnpm repositories reached 51.6 to 89.5% on three of four (store not counted). Cloning a seed `node_modules` reached 93.5 to 98.0% on seven npm repositories that passed its script policy. This is the Tier B work, still being built and not part of the alpha path | [measured], [Gate 1c](docs/gates/gate-1c.md) |
| Rust and Python, and other languages | Build-heavy repositories save little today: **1.3%** (Rust, debug build) and **5.7%** (Python with a virtual environment). Large tracked data helps: 94.7% (C#), 49.4% (C++), 39.7% (Go). Only 1 of 5 reached the 50% line | [measured], [Gate 1d](docs/gates/gate-1d.md) |
| Speed of creating a worktree | **Slower than plain Git, about 3 times** on 2,000 and 20,000 small files (2.85 and 3.03 times); about 1.1 times on a few large files. The Gate 1 speed line was missed and the owner accepted proceeding with the miss on record | [measured], [Gate 1](docs/gates/gate-1.md) |

These numbers come from one Apple-silicon Mac and from disposable copies, not from a pilot on real daily use. Disk savings depend on how much of a repository is tracked files rather than generated ones.

> **Name note.** The owner adopted the product name Tadpole on 2026-12-06. No trademark register was checked; the owner reviewed an [availability report](docs/naming-availability.md) and accepted the remaining risk on 2026-12-07. The repository, the Rust crates, the binaries (`treepool`, `treepoold`, the `git` shim), the protocol and the docs are all still called **treepool** and will be until a single rename PR after Gate 1. Read "treepool" in the code and docs as "Tadpole". The decision, what is parked, and the product vocabulary are in [naming](docs/naming.md) and the [brief](docs/brief.md). The logo and brand kit are provisional: see [brand](docs/brand.md).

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

**Checked 2026-12-08 against `main` at `9bae9a1`. Alpha, no installer.** Testers start with the [alpha tester guide](docs/alpha.md), which also lists the known gaps. Numbers carry a label: **[measured]** committed raw data, **[modeled]** arithmetic on stated inputs, **[inferred]** reasoning from code, **[unverified]** nobody has checked. The running record of what merged is the "Status update 2026-12-08" in [backlog v2](docs/superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md); details are in the [tech design](docs/design/tech-design.md) and the [evidence files](docs/gates/evidence/).

| Part | State |
|---|---|
| Clone engine (`crates/core`): eligibility, volume probe, verified clone, Git inspector, create path, journal and crash recovery, idle detector | Built and merged |
| Re-share (put sharing back after Git rewrites a file) | Merged but **off by default**. Safety is not established for processes the OS cannot describe. Adopting existing worktrees depends on it, so that is unavailable for now |
| Conformance harness (disposable fixtures, plain-Git oracle, physical disk measurement) | Built, and used for the Gate 1 records |
| Git shim | Built. Eligible `git worktree add` requests are created in-process through the clone engine, and everything else passes straight to real Git. Taken over: `-b <name> <path> [<commit>]`, `--detach <path> [<commit>]`, `<path>` alone, and `-b <new> <path> <remote-tracking ref>`. Other shapes, for example `add <path> <existing-branch>`, pass to Git and get no sharing, silently ([alpha gaps](docs/alpha.md#known-gaps-what-does-not-work-or-is-not-in-the-alpha)). If its pinned Git is lost it runs the next real Git on `PATH` |
| Background service | Built. Registry, enrollment, reconcile, restart recovery and release. **All 15 RPC methods have a handler**, including worktree removal, forced removal and cleanup |
| CLI | Built as a client of the service: `enroll`, `pause`, `resume`, `release`, `status`, `inventory`, `coverage`, `doctor`, `shim install`, `service start` and `stop`, `deps status`. It needs the service running. Removal, cleanup, space and settings are app-only for the MVP |
| Menu bar app | SwiftUI package with repositories and worktrees views, enroll, pause, resume, remove-from-app, Space and Cleanup screens, removal and forced removal screens, and settings and attention. Space shows "unknown" until measured, never 0 B. **Not packaged**: it is not part of the alpha path, and no `.app` bundle or installer exists. A new UI design (summary popover plus main window) is a proposal in [app UI](docs/design/app-ui.md) |
| Savings demo | Merged: `treepool-demo`, see [what you can try today](#what-you-can-try-today) |
| Space accounting, cleanup, removal | Built and merged (backlog items 4.1 to 4.6 and 5.1 to 5.5). Gate 5, the owner's safety review, is still open |
| Dependency sharing (Tier B) | In progress. The key, the seed store, the shim hook and `treepool deps status` are merged; the setting and the acceptance re-run are waiting for the owner's approval. See [Gate 1c](docs/gates/gate-1c.md) |
| Packaging, signing, installer | Not started. The unsigned package comes after the rename and Gate 5, and the owner performs signing |
| Brand kit | Provisional logo and menu bar mark merged ([brand](docs/brand.md)) |
| Virtual filesystem track | Research experiment, see below |

**Gate 1 has run.** It does not pass as written: the creation-speed line is missed and the line for real repositories with a build is missed ([evidence table](#what-the-evidence-says-so-far)). The owner accepted proceeding with both on record. Gate 2 (the virtual filesystem decision) and Gate 5 are the owner's and are open.

### What the evidence says so far

| Claim | Result | Label |
|---|---|---|
| Disk cost of one added worktree of a 160 MiB tracked checkout | Plain Git 167,833,600 B; clone path 57,344 B (isolated disk image, identical in 5 of 5 pairs) | [measured] ([Gate 1, line 3](docs/gates/gate-1.md#line-3-one-added-worktree-on-the-tracked-only-160-mib-fixture-pass-line-3)) |
| Ten worktrees of real repositories, tracked files only, no build | 96.2%, 97.2% and 99.4% less physical space than plain Git on three repositories, 5 pairs each | [measured], percentages [modeled] ([Gate 1, line 4](docs/gates/gate-1.md#line-4-real-repositories-pass-line-4-not-evaluated-tracked-file-partial-evidence)) |
| Savings on real repositories with dependencies and a build | **Missed.** 0 of 4 JavaScript repositories reach 50% with the clone alone (best 24.7%, worst 0.2%). Installed dependencies are 89 to 96% of the bytes. With the package-manager store on the same volume, 3 of 4 pnpm repositories pass 50% | [measured] ([Gate 1b](docs/gates/gate-1b.md), [Gate 1c](docs/gates/gate-1c.md)) |
| Non-JavaScript repositories after a build | 1 of 5 reaches 50% with the gap above the floor (C#, 94.7%). Rust 1.3% and Python 5.7%, both below the floor | [measured] ([Gate 1d](docs/gates/gate-1d.md)) |
| **Creation speed on small files** | **Slower than plain Git.** Median time to a clean `git status`: 1,229 ms against 435 ms at 2,000 files (2.85 times) and 10,700 ms against 3,610 ms at 20,000 files (3.03 times), width 1. About 1.1 times on 20 large files. The fixed Gate 1 speed line is missed as built | [measured] ([Gate 1, line 2](docs/gates/gate-1.md#line-2-creation-latency-pass-line-2)) |
| Build output and edits equal plain Git's in every worktree; no stale artifact | 30 of 30 runs | [measured] ([1.12](docs/gates/evidence/1.12.md)) |
| Disk returns after files are rewritten and then restored | **0% returns with re-share off**, in 3 of 3 runs. A bypass experiment that overrides the safety check returned it fully, which is not a product claim | [measured] ([1.7b](docs/gates/evidence/s2-idle-disk.md)) |
| Whole-family saving as worktrees multiply | About 64% at 10 added worktrees and 75% at 200, from assumed inputs. It falls toward zero if generated data dominates or the worktrees drift away from the shared blocks | [modeled] ([design](docs/design/tech-design.md#scaling-to-n-worktrees-per-repo)) |
| The demo on a generated repository of 400 small files, 3 worktrees | Plain Git 10.1 MiB against 940 KiB with Tadpole, same files and modes (parity pass). One run on a very busy machine, a debug build and synthetic random files, so the timings in it are not claims and the disk figure is not a real-repository result | [measured] ([demo](docs/demo.md)) |
| Duplication already present in real multi-worktree repositories | 78% to 98% of tracked bytes are byte-identical across worktrees. This is a ceiling on what sharing could save, not a saving | [measured], then [modeled] ([E0](docs/gates/evidence/e0.md)) |

**What this means.** The storage idea works: new worktrees cost almost nothing on disk for tracked files and match plain Git. The price today is creation time on small-file repositories, and the saving shrinks fast when untracked dependencies or build output dominate. Whether to share dependencies too is the Tier B work above. Tadpole makes no savings claim beyond the rows above.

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
  p1["Phase 1<br/>clone backend<br/>done"]
  g1{{"Gate 1<br/>run, speed and build<br/>lines missed,<br/>owner accepted"}}
  p2["Phase 2<br/>service and CLI<br/>built"]
  p3["Phase 3<br/>menu bar app<br/>built, not packaged"]
  g2{{"Gate 2<br/>VFS promotion<br/>owner decides"}}
  p4["Phase 4 to 5<br/>space, cleanup,<br/>removal<br/>built"]
  g5{{"Gate 5<br/>inventory, space<br/>and cleanup safety<br/>open, owner reviews"}}
  p6["Phase 6<br/>pilot-ready build<br/>unsigned<br/>not started"]

  p0 --> p1 --> g1 --> p2 --> p3 --> p4 --> g5 --> p6
  g1 --> g2
  g2 -. "may change the backend" .-> p4
```

The build is run by an autonomous swarm of workers that pauses and reports to the owner at Gates 1, 2 and 5. Gate 1 has been run (see [its record](docs/gates/gate-1.md)): it compares creation speed and space against plain Git on fixed, pre-agreed lines, and the misses are recorded as results, not hidden. Gates 2 and 5 are open. Signing, notarization and publishing are outside what the swarm may do.

## Contributing, security and license

See [CONTRIBUTING.md](CONTRIBUTING.md) for how to build and how work is organised, and [SECURITY.md](SECURITY.md) to report a vulnerability. The code is licensed under the [Apache License 2.0](LICENSE) ([NOTICE](NOTICE)). The logo and brand kit in [docs/brand/](docs/brand/) are **all rights reserved** and are not under that license ([brand](docs/brand.md)). The census of real repositories used for the measurements is kept outside Git, and repositories in it are labels only.
