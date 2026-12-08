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

It is for developers who run many Git worktrees, above all people running several coding agents in parallel, on macOS with APFS. Agents keep running plain `git worktree add`; nothing is installed in your repository.

## Why

- **Tracked files cost almost nothing.** 96.2 to 99.4% less physical space than plain Git for 10 worktrees of three real repositories; one added worktree of a 160 MiB checkout costs 56 KiB instead of 160 MiB. [measured, [Gate 1](docs/gates/gate-1.md)]
- **Dependencies and build output are private to each worktree today**, so the total saving depends on the project: 13.2 to 24.7% on three JavaScript repositories with `node_modules` and a build, about 0% on a fourth ([Gate 1b](docs/gates/gate-1b.md)); 1.3% for a Rust debug build and 5.7% for Python with a virtual environment ([Gate 1d](docs/gates/gate-1d.md)). A seed clone of `node_modules` reached 93.5 to 98.0% on seven npm repositories that passed its script policy ([Gate 1c](docs/gates/gate-1c.md)) and is still being built; Rust has no sharing yet ([#226](https://github.com/dills122/tadpole/issues/226)). [measured]
- **Creating a worktree is slower than plain Git**: about 3 times on 2,000 to 20,000 small files (2.85 and 3.03 times), about 1.1 times on a few large files ([Gate 1](docs/gates/gate-1.md)). The saving is disk, not time. [measured]

All numbers come from one Apple-silicon Mac and disposable copies of real repositories. Every figure has a label ([measured], [modeled], [inferred], [unverified]) and a source in [docs/gates](docs/gates/README.md).

## Status

**Early alpha, macOS on Apple silicon, built from source.** The maintainers use it on this repository's own worktrees: Orchestrator's `git worktree add` goes through the shim, and the [dogfood trial](docs/usability/dogfood-trial-1.md) passed (every Git command in the normal worker flow matched plain Git). A [passthrough check](docs/usability/passthrough-1.md) compared 3,926 command pairs against plain Git: no blocking difference, and every difference is listed and accounted for.

- **Git is the source of truth and plain Git is the test oracle.** Every behaviour is compared with what Git alone would do; any doubt hands the whole job to plain Git.
- **One switch goes back.** `treepool pause` sends the next worktree to plain Git; `treepool release` lets go of a repository. Existing worktrees are ordinary files either way.
- **Known problems:** a creation failed once in about 12 shim creations during the trial and left a half-built worktree ([#262](https://github.com/dills122/tadpole/issues/262), being diagnosed); repositories with Git hooks, submodules or filters get plain Git and no sharing ([#183](https://github.com/dills122/tadpole/issues/183)).
- **Not there yet:** an installer or notarized app ([#177](https://github.com/dills122/tadpole/issues/177), [#230](https://github.com/dills122/tadpole/issues/230)), starting again after a reboot ([#214](https://github.com/dills122/tadpole/issues/214)), and Linux or Windows (APFS only, by design). The open items are in the [Alpha polish milestone](https://github.com/dills122/tadpole/milestone/1).

## Quick start

Needs macOS on APFS, Rust (`rustup` picks the pinned version) and Xcode with Swift for the app. The programs are still named `treepool` (the product name is Tadpole). Try it on a throwaway copy first: the [10-minute guide](docs/alpha.md#try-it-in-10-minutes) does exactly that, and its last step removes everything.

```sh
git clone https://github.com/dills122/tadpole.git && cd tadpole
cargo build --release -p treepool-cli -p treepool-daemon -p treepool-git-shim   # about a minute
export TP="$PWD/target/release"
"$TP/treepool" service start                            # background service, no launchd or login item
"$TP/treepool" shim install --dir ~/.tadpole/shimbin    # copies the git shim there and pins the real Git
export PATH="$HOME/.tadpole/shimbin:$PATH"              # this shell only; never put target/release on PATH
"$TP/treepool" enroll /path/to/your/repo                # then, inside it: git worktree add -b try ../try
scripts/make-app-bundle.sh && open ~/.tadpole/Tadpole.app   # the menu bar app, ad hoc signed, this Mac only
```

Check with `treepool inventory` (new worktrees show as `managed`), `treepool coverage` and `treepool doctor`. Switch off with `treepool pause`. The full steps, every gap and what to report are in the [alpha guide](docs/alpha.md). To see the saving on a disposable copy, run `treepool-demo` ([demo](docs/demo.md)).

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
3. **Clone engine.** Each file is cloned from a sibling worktree into staging and checked against the Git object it must equal, then published. Every step is journaled and nothing is deleted on failure.
4. **Real Git** registers the worktree and writes the index. Tadpole never writes the index.
5. **Service and app.** A background service keeps a rebuildable registry, space accounting and reviewed cleanup. The menu bar app and the CLI only talk to it.

More, with the safe-create flow, the full component diagram and the rules we hold ourselves to: [how it works in depth](docs/how-it-works.md) and the [tech design](docs/design/tech-design.md).

## Docs

| Read | For |
|---|---|
| [Alpha guide](docs/alpha.md) and [demo](docs/demo.md) | Try it, known gaps, what to report; measure the saving on a disposable copy |
| [Tech design](docs/design/tech-design.md) and [app UI](docs/design/app-ui.md) | Architecture, safety rules, the app's screens |
| [How it works in depth](docs/how-it-works.md) | Diagrams, goals and non-goals, the evidence table, repository layout, roadmap |
| [Gates and evidence](docs/gates/README.md) | Measured results, raw data and the owner's gate records |
| [Usability reports](docs/usability/) | [Dogfood trial 1](docs/usability/dogfood-trial-1.md), [passthrough check 1](docs/usability/passthrough-1.md), click-throughs |
| [First release](docs/first-release.md), [overview](docs/overview.md), [decisions](docs/brief.md) | What the first release includes; every owner decision, dated |
| [Change requests](docs/change-requests/) | Proposed changes to frozen contracts, such as the [rename](docs/change-requests/r1-rename-to-tadpole.md) |
| [Brand](docs/brand.md) and [naming](docs/naming.md) | Logo kit, the name decision |
| [Contributing](CONTRIBUTING.md) and [security](SECURITY.md) | Build and test (`scripts/check.sh`), report a vulnerability |

## License

Code: [Apache License 2.0](LICENSE) ([NOTICE](NOTICE)), Copyright 2026 Tadpole contributors. The Tadpole name, logo and brand assets in [docs/brand/](docs/brand/) are all rights reserved and are not under that license.
