<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/svg/undercurrent-dark.svg">
    <img src="docs/brand/svg/undercurrent-light.svg" alt="Tadpole" width="96" height="96">
  </picture>
</p>

<h1 align="center">Tadpole</h1>

<p align="center"><b>Keep many Git worktrees open on a Mac without paying for a full copy of your code in each one.</b></p>

<p align="center">
  <a href="https://github.com/dills122/tadpole/actions/workflows/ci.yml"><img src="https://github.com/dills122/tadpole/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue.svg" alt="License: Apache-2.0"></a>
  <img src="https://img.shields.io/badge/platform-macOS%20%C2%B7%20APFS-lightgrey.svg" alt="Platform: macOS, APFS">
  <img src="https://img.shields.io/badge/status-early%20alpha-orange.svg" alt="Status: early alpha">
</p>

Tadpole makes `git worktree add` cheap on disk. Each tracked file in a new worktree is an **APFS clone** of the same file in a sibling worktree, so it shares disk blocks until you edit it. Git stays the source of truth, and anything Tadpole cannot reproduce exactly is handed to plain Git.

It is for developers who run many Git worktrees, above all people running several coding agents in parallel, on macOS with APFS. Agents keep running plain `git worktree add`; nothing is added to your working files. Tadpole keeps a small folder inside `.git` (`.git/tadpole/`) in each repository you enroll, and a marker in Git's own folder for each worktree it makes.

## Why

Every extra worktree normally costs a full copy of your code on disk. That adds up quickly when you keep many of them open, especially with several coding agents working in parallel.

Tadpole makes each new worktree share its unchanged files with the others on APFS, so a copy only takes space once you edit a file. Git stays the source of truth, and anything unusual goes to plain Git.

The saving is disk space, not speed: creating a worktree takes a bit longer than with plain Git. Dependency folders and build output are not shared yet, so how much you save depends on the project. The measurements are in [docs/gates](docs/gates/README.md).

## Status

**Early alpha for macOS on Apple silicon.** Download a [signed release](https://github.com/dills122/tadpole/releases) or build from source. The maintainers use it on this repository's own worktrees: Orchestrator's `git worktree add` goes through the shim, and the [dogfood trial](docs/usability/dogfood-trial-1.md) passed (every Git command in the normal worker flow matched plain Git). A [passthrough check](docs/usability/passthrough-1.md) compared 3,926 command pairs against plain Git: no blocking difference, and every difference is listed and accounted for.

- **Git is the source of truth and plain Git is the test oracle.** Every behaviour is compared with what Git alone would do; any doubt hands the whole job to plain Git.
- **One switch goes back.** `tadpole pause` sends the next worktree to plain Git; `tadpole release` lets go of a repository. Existing worktrees are ordinary files either way.
- **Known problems:** repositories with submodules or with files Git transforms on checkout (filters, Git LFS) get plain Git and no sharing. (Fixed since the trial: a creation that failed once in about 12 and left a half-built worktree was a `git fetch` moving the start point mid-creation; that case now goes to plain Git, [#262](https://github.com/dills122/tadpole/issues/262), PR [#267](https://github.com/dills122/tadpole/pull/267). A repository with a `post-checkout` hook is no longer sent to plain Git: the shim runs the hook itself, PR [#315](https://github.com/dills122/tadpole/pull/315), [#183](https://github.com/dills122/tadpole/issues/183).)
- **Released:** the first alpha, `v0.1.0-alpha.1`, a signed and notarized pre-release, was published on 2026-12-09; `v0.1.0-alpha.2` followed on 2026-12-11 and `v0.1.0-alpha.3` on 2026-12-12 (all pre-releases, see [Releases](https://github.com/dills122/tadpole/releases)). `tadpole setup` installs the release it ships with, and can add login agents so the service starts again after a reboot ([#214](https://github.com/dills122/tadpole/issues/214), closed).
- **Platform support.** Tadpole uses APFS on macOS. Linux and Windows are unsupported. See the [open milestones](https://github.com/dills122/tadpole/milestones) for open work.

## Quick start

The full guide, with what each question means, how to check it works, update, uninstall and troubleshooting, is **[docs/install.md](docs/install.md)**. Short version:

- **Download** the latest alpha from the Releases page: open the signed disk image, drag Tadpole to Applications, open it. The app's **Set up Tadpole** window runs the same steps as `tadpole setup` ([#347](https://github.com/dills122/tadpole/issues/347), closed); or run `/Applications/Tadpole.app/Contents/Helpers/tadpole setup` in a terminal.
- **Build from source** (macOS 14 or later on Apple silicon, APFS, Rust; Xcode with Swift only for the app):

```sh
git clone https://github.com/dills122/tadpole.git && cd tadpole
cargo build --release -p tadpole-cli -p tadpole-daemon -p tadpole-git-shim   # about a minute
target/release/tadpole setup --dry-run     # shows every step, changes nothing
target/release/tadpole setup               # asks before it changes anything
```

Setup puts the programs and the Git shim in `~/.tadpole`, starts the service and records what it did so `tadpole uninstall` can undo exactly that. It never uses `sudo`, and adds the one `PATH` line or a login agent only if you say yes to that question. Never put `target/release` on your `PATH`. Then, inside a repository: `~/.tadpole/bin/tadpole enroll` (plain `tadpole` once the `PATH` line is in and you have opened a new terminal), and `git worktree add -b try ../try` is made by cloning, so it shares disk space (it takes a little longer than plain Git, not less). Check with `tadpole inventory`, `tadpole coverage` and `tadpole doctor`; switch off with `tadpole pause`. Take it all out with `tadpole uninstall`.

Try it on a throwaway copy first: the [10-minute guide](docs/alpha.md#try-it-in-10-minutes) does exactly that, and its last step removes everything. The menu bar app for a source build is `scripts/make-app-bundle.sh` (ad hoc signed, this Mac only). Every gap and what to report are in the [alpha guide](docs/alpha.md). To see the saving on a disposable copy, run `tadpole-demo` ([demo](docs/demo.md)).

## How it works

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

1. **Shim.** A tiny program named `git`, first on the launcher's `PATH`, recognises a few `git worktree add` forms and passes everything else to real Git unchanged.
2. **Eligibility.** Any doubt (submodules, LFS, sparse checkout, some hooks, an odd flag) becomes a reason to hand the job to plain Git.
3. **Clone engine.** Each file is cloned from a sibling worktree into staging and checked against the Git object it must equal, then published. Tadpole journals each step so it can recover from a failure. If a `git fetch` moves the starting commit during creation, Tadpole can undo its own registration and let plain Git try again. It removes the new folder only if Git’s `.git` file was the only entry and the folder is empty once that file is gone. Before deleting a newly created branch it checks that the branch still points to the commit Git registered ([trust page](docs/trust.md#3-what-does-it-do-on-my-mac)).
4. **Real Git** registers the worktree and writes the index. Tadpole never writes the index.
5. **Service and app.** A background service keeps a rebuildable registry, space accounting and reviewed cleanup. The menu bar app and the CLI only talk to it.

More, with the safe-create flow, the full component diagram and the rules we hold ourselves to: [how it works in depth](docs/how-it-works.md) and the [as-built architecture](docs/architecture/README.md).

## Docs

| Read | For |
|---|---|
| [Alpha guide](docs/alpha.md) and [demo](docs/demo.md) | Try it, known gaps, what to report; measure the saving on a disposable copy |
| [Architecture](docs/architecture/README.md) and [app UI](docs/design/app-ui.md) | Architecture, safety rules, the app's screens |
| [How it works in depth](docs/how-it-works.md) | Diagrams, goals and non-goals, the evidence table, repository layout, roadmap |
| [Gates and evidence](docs/gates/README.md) | Measured results, raw data and the owner's gate records |
| [Usability reports](docs/usability/) | [Dogfood trial 1](docs/usability/dogfood-trial-1.md), [passthrough check 1](docs/usability/passthrough-1.md), click-throughs |
| [First release](docs/first-release.md), [overview](docs/overview.md), [decisions](docs/brief.md) | What the first release includes; every owner decision, dated |
| [Change requests](docs/change-requests/) | Proposed changes to frozen contracts, such as the [rename](docs/change-requests/r1-rename-to-tadpole.md) |
| [Brand](docs/brand.md) and [naming](docs/naming.md) | Logo kit, the name decision |
| [Rust worktrees and build output](docs/rust-build-output.md) | What a `target/` folder costs per worktree, what Tadpole does today (warns, does not share), and optional settings and tools, with measured numbers |
| [Trust and provenance](docs/trust.md) | How to check a download, what Tadpole reads, writes, runs and deletes, and what is not proven (checked against the 0.1.0-alpha.1 release; wording awaits owner approval) |
| [Contributing](CONTRIBUTING.md) and [security](SECURITY.md) | Build and test (`scripts/check.sh`), report a vulnerability |

## License

Code: [Apache License 2.0](LICENSE) ([NOTICE](NOTICE)), Copyright 2026 Tadpole contributors. The Tadpole name, logo and brand assets in [docs/brand/](docs/brand/) are all rights reserved and are not under that license.
