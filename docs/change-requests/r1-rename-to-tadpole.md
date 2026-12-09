# R1 change request: rename treepool to Tadpole

**Status: APPROVED by the owner as written (items A to J, no changes), 2026-12-07; bundle and reverse-DNS prefix `io.github.dills122.tadpole` chosen (item I); owner reminder of 2026-12-08: "we are renaming everything to our new naming conventions and the overall app is tadpole". Re-counted and extended for the R1 worker on 2026-12-08 against `origin/main` at `297315b` (sections 1 to 4 and 7 to 9). R1 has not started. This PR changes no code, no schema and no golden file.**

History of this file, kept: first written 2026-12-07 on commit `238ed7e` with the status line "DRAFT for owner approval, 2026-12-07. Nothing here is applied." (PR #132). Approved the same day; recorded in the [brief](../brief.md#2026-12-07-r1-change-request-approved-as-written-bundle-prefix-chosen-r1-slot-confirmed) and [S97](../sources.md). **Where this file and the brief summary differ, this file wins** (the brief says so itself). The 2026-12-08 re-count changed **no approved decision**: it corrected counts and line numbers, replaced the placeholder prefix, and added **section 7, "Post-approval additions"**, which lists names and hazards that did not exist, or were not seen, when the owner approved. **Section 7 is not owner-approved text.** Each item there has a safe default; the orchestrator confirms or changes the defaults in the R1 worker's brief, and the R1 PR description lists which it used.

Backlog v2 item R1 ([R1](../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#r1-rename-to-tadpole-after-gate-1-and-the-availability-check), [R1 reorder](../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#r1-reorder-2026-12-07), BRAND-R1). Charter [section 4, rule 4](../swarm-charter.md): frozen files change only through a change request the owner approves in writing; the D3c request ([d3c-change-request.md](../gates/evidence/d3c-change-request.md), approved as written, [brief](../brief.md#2026-12-06-d3c-change-request-approved-as-written)) is the model. The owner decided the full rename on 2026-12-07 (product, app, CLI, crates, binaries, protocol, on-disk state, bundle); R1 runs **alone, after the usability pass and before packaging 6.1a** (section 9). The name risk is already accepted in writing ([naming.md](../naming.md#1-the-decision), [brief](../brief.md#2026-12-07-r1b-answered-the-owner-keeps-the-name-tadpole-and-accepts-the-remaining-risk)). This request does not reopen it.

Labels: [measured] = a grep, file read or command on `297315b` (this worktree, 2026-12-08) unless a column says `238ed7e`, [inferred] = reasoned from that code, [unverified] = not checked, [PROPOSED] = my recommendation, not a decision.

## Approval record

From the [brief entry of 2026-12-07](../brief.md#2026-12-07-r1-change-request-approved-as-written-bundle-prefix-chosen-r1-slot-confirmed) (relayed content, not the owner's literal reply; the literal reply is not in this repository):

> **R1 change request approved as written:** [r1-rename-to-tadpole.md](r1-rename-to-tadpole.md) (PR #132), **items A to J as recommended**, with no changes. That is: A the frozen-file edits (`api/schema.json` and 20 files in `api/golden/`, regenerated from the schema); B wire key and value `"tadpole"` and `"tadpole/0"`, version number stays 0; C CLI binary `tadpole` (and `tadpoled`, `tadpole-stub`, `tadpole-demo`; the Git shim stays `git`); D crate prefix `tadpole-`; E per-repository state under `<git common dir>/tadpole/`; F per-user directory `~/Library/Application Support/Tadpole/`; G daemon-only atomic migration, the shim never migrates; H `TADPOLE_*` environment names with the old recursion guard honoured for one release; J no old-name binary, symlink or alias left on a PATH.
>
> **Item I, reverse-DNS and bundle prefix:** **`io.github.dills122.tadpole`**. It replaces the placeholder `dev.tadpole.*` in the request.
>
> **Slot:** R1 runs **alone, after the usability pass and before packaging 6.1a**.

And from the [brief entry of 2026-12-08](../brief.md#2026-12-08-license-copyright-holder-apple-developer-account-and-open-source): copyright holder **"Tadpole contributors"** (confirmed 2026-12-08; `scripts/make-app-bundle.sh` already writes it into `Info.plist` [measured]). The owner's reminder of 2026-12-08, quoted above in the status line, was relayed to the R1-prep worker by the coordinating orchestrator (session treepool-1) in a brief kept outside Git; it has no source id and adds no decision.

## 0. Owner approves (one page)

The owner replied "as recommended" with prefix `io.github.dills122.tadpole` ([S97](../sources.md)). The checklist keeps its original wording; every box is now ticked with the date and what was decided.

- [x] **A. Frozen files.** Approve section 1: `api/schema.json` and 20 files in `api/golden/`, regenerated from the schema, not hand-edited. `crates/core/src/backend.rs` and `types.rs` need **no** change (0 case-insensitive matches for "treepool"; measured on `238ed7e`, re-measured 2026-12-08: still 0). *Approved 2026-12-07, as recommended. Count corrected 2026-12-08: the schema has 8 lines and 9 occurrences, not "7 places"; see 1.1.*
- [x] **B. Wire string.** Envelope key `"treepool"` becomes `"tadpole"`, value `"treepool/0"` becomes `"tadpole/0"`. **Version number stays 0**, no bump. Confirm no external client of `treepool/0` exists (same statement as D3c [S92](../sources.md); this repo cannot check it). A client that still sends the old key gets the existing unsupported-version error and nothing is mutated. *Approved 2026-12-07, as recommended.*
- [x] **C. CLI binary name.** `tadpole` (recommended). Alternative: `tp`. Also: `tadpoled` (daemon), `tadpole-stub`, `tadpole-demo`. The git shim stays `git`. *Approved 2026-12-07: `tadpole`.*
- [x] **D. Crate prefix.** `tadpole-` (`tadpole-core`, `-daemon`, `-cli`, `-git-shim`, `-conformance`, `-demo`). Alternative: `tp-`. All stay `publish = false`; this request publishes nothing. *Approved 2026-12-07: `tadpole-`.*
- [x] **E. Per-repository state dir.** `<git common dir>/tadpole/` (recommended); same file names inside (`enabled`, `journal.log`, `ops/`, `swap/`, `spool/`; and, added since the draft, `deps/`). *Approved 2026-12-07.*
- [x] **F. Per-user dir.** `~/Library/Application Support/Tadpole/` with `tadpole.sock` and `registry.db` (recommended). *Approved 2026-12-07.*
- [x] **G. Migration.** Move atomically, daemon-only, shim never migrates (section 3). Alternative (not recommended): read the old paths in place for ever. *Approved 2026-12-07: move. Rule 6 of section 3 needs the clarification in 7.5 (not a new decision: it keeps "atomic, daemon-only").*
- [x] **H. Env names.** `TREEPOOL_*` runtime variables become `TADPOLE_*`; the recursion guard honours **both** names for one release (section 1.6). Harness-only variables stay (section 4), so **no CI workflow edit is needed**. *Approved 2026-12-07.*
- [x] **I. Reverse-DNS prefix.** Launch agent label and bundle id use a prefix **you** choose. ~~Placeholder: `dev.tadpole.*` (mirrors today's `dev.treepool.daemon.plist`).~~ **Decided: `io.github.dills122.tadpole`** (owner, 2026-12-07; the bundle id and the two launchd labels on `main` already use it, 1.5). The domain `tadpole.dev` is registered to a third party ([naming-availability.md](../naming-availability.md), RDAP, registered 2020-05-31 [measured by that worker]); a bundle id does not require owning a domain, but pick one you control. `io.github.dills122.*` follows the owner's GitHub account.
- [x] **J. Old names and PATH.** R1 leaves no old-name binary, symlink or alias on any PATH. *Approved 2026-12-07.*

Approval text as recorded: "I approve the R1 change request `r1-rename-to-tadpole.md` as written, with these changes: none. Decisions: A..J as recommended. Reverse-DNS prefix: `io.github.dills122.tadpole`. Date: 2026-12-07." (the brief's relayed wording above is the record; this line is the template filled in from it, not a quotation.)

## 0a. Re-count, 2026-12-08 on `297315b` (what the numbers are now)

`origin/main` moved from `238ed7e` to `297315b`: 674 files changed. Every "N places" statement was re-run. **R1 re-runs this block when it starts and puts the new numbers in the PR description, because main will move again.**

| Statement | Draft, `238ed7e` | Now, `297315b` | Command |
|---|---|---|---|
| Tracked files containing "treepool" (case-insensitive) | 330 | **550** | `git grep -il treepool \| wc -l` |
| of which `crates/` (files; lines) | n/a; 1117 lines | **139; 1537** (core 23, daemon 37, cli 19, git-shim 17, conformance 36, demo 7) | `git grep -ci treepool -- crates` |
| of which `app/` (files) | 67 | **112** (45 in `Sources`, 66 in `Tests`, `Package.swift`) | `git grep -il treepool -- app` |
| of which `api/` | 21 | **21** (schema + 20 golden); `git diff 238ed7e origin/main -- api` is empty | `git grep -il treepool -- api` |
| of which `scripts/` | n/a | **16** (8 under `scripts/census/`) | `git grep -il treepool -- scripts` |
| of which `docs/` (files; lines) | n/a | **238; 5741** (`docs/gates` 85 files, `docs/usability` 117 files of which 111 are raw data) | `git grep -il treepool -- docs` |
| of which `vfs/` | 19 | **19** (51 lines) | `git grep -il treepool -- vfs` |
| of which root files and `.github` | n/a | `README.md`, `AGENTS.md`, `CONTRIBUTING.md`, `Cargo.lock`, `.github/workflows/ci.yml` (1) | |
| `api/schema.json`, lines; occurrences | "7 places" | **8 lines; 9 occurrences** (3, 4 twice, 5, 878, 886, 887, 906, 2168) | `grep -n -i treepool api/schema.json \| wc -l`; `grep -o -i treepool api/schema.json \| wc -l` |
| golden files with the name; total files; occurrences | 20; 66 | **20; 66; 41** | `grep -rli treepool api/golden \| wc -l`; `ls api/golden \| wc -l`; `grep -o -i treepool api/golden/* \| wc -l` |
| `backend.rs` and `types.rs` (frozen Rust) | 0 | **0** | `git grep -ci treepool -- crates/core/src/backend.rs crates/core/src/types.rs` |
| `scripts/ci-tiers.txt` lines naming a package or bin | 30 | **30** | `git grep -ci treepool -- scripts/ci-tiers.txt` |
| Workspace packages (`Cargo.toml` members) | 6 | **6**; plus **one outside the workspace**, `scripts/census` (`treepool-census`, depends on `treepool-core` by path, own `Cargo.lock`), which the draft did not list | `grep -n '^name' crates/*/Cargo.toml scripts/census/Cargo.toml` |
| Binaries | 5 (`treepool`, `treepoold`, `treepool-stub`, `git`, `treepool-demo`) | **5**, same | `grep -n -A1 '\[\[bin\]\]' crates/*/Cargo.toml` |
| Rust identifiers `treepool_core::` and the like | "all crates" | **420 lines in 83 files** (`crates` and `scripts/census`) | `git grep -c -E 'treepool_(core\|daemon\|cli\|git_shim\|conformance\|demo)' -- crates scripts` |
| CI and package names in scripts (`-p treepool-*`, `treepool-*` names) | n/a | **45 lines** | `git grep -n -E '\-p treepool\|treepool-(core\|daemon\|cli\|git-shim\|conformance\|demo\|stub\|census)' -- scripts .github` |
| `Cargo.lock` package entries | 6 | **6** (+ 2 in `scripts/census/Cargo.lock`) | `grep -c 'name = "treepool' Cargo.lock` |
| CLI command text in user-facing strings (`treepool service start`, `treepool doctor`, ...) in `src` | n/a | **80 lines** | `git grep -n -E 'treepool (service\|enroll\|shim\|doctor\|status\|pause\|resume\|release\|inventory\|coverage\|app\|deps\|node)' -- crates/*/src app/Sources` (tests excluded by eye) |
| `TREEPOOL_*` names outside `docs/` | 6 runtime + a harness list | **124 distinct names** (125 tokens; one is a prefix in a comment): **6 runtime** (`SOCKET`, `GIT_SHIM_ACTIVE`, `GIT_SHIM_CONFIG`, `GIT_SHIM_EXPLAIN`, `LAUNCHER`, `STUB_SOCKET`) and **118 harness-only** (`E*`, `G1*`, `S2/S6/S8`, `CORPUS_*`, `T1C/T2A`, `REQUIRE_ISOLATED_VOLUME`, `RECORD_SNAPSHOTS`, `RESHARE_TRIALS`, **new** `E2E_BIN_DIR`, **new** `POLISH_DIR`, ...) | `git grep -ohE 'TREEPOOL_[A-Z0-9_]+' -- . ':!docs' \| sort -u \| wc -l` |
| Docs that mention a runtime variable | n/a | **25 files** | `git grep -lE 'TREEPOOL_(SOCKET\|GIT_SHIM_[A-Z]+\|LAUNCHER\|STUB_SOCKET)' -- docs \| wc -l` |
| `ci.yml` line that sets a harness variable | `ci.yml:147` | **`ci.yml:181`**, `TREEPOOL_REQUIRE_ISOLATED_VOLUME` (the only `treepool` in `.github`; stays) | `git grep -n -i treepool -- .github` |

Why the growth: Tier B (`core/src/deps`, shim `deps_hook`, CLI `deps`), the install date, launchd agents, the window shell and UI target, the app bundle script, SHIM and clone-bookkeeping work, and new tests.

## 1. Exact changes (old text to new text)

### 1.1 Frozen files
| File | Old | New |
|---|---|---|
| `api/schema.json:3` | title `Treepool daemon API` | `Tadpole daemon API` |
| `:4` description | `Every request carries "treepool": "treepool/0".` (two occurrences on this line) | `Every request carries "tadpole": "tadpole/0".` (rest of the sentence unchanged) |
| `:5` | `"x-version": "treepool/0"` | `"x-version": "tadpole/0"` |
| `:878`, `:887` | `"const": "treepool/0"` | `"const": "tadpole/0"` |
| `:886`, `:906` | property and `required` entry `treepool` | `tadpole` |
| `:2168` description | `because treepool/0 has no app-wide merge target` | `because tadpole/0 has no app-wide merge target` |
| `api/golden/*` (20 of 66 files, 41 occurrences [measured]) | 18 request or error bodies with `"treepool": "treepool/0"`; `diagnostics.status.response.json` (`api_version` and `socket_path` `.../Application Support/Treepool/treepool.sock`); `rpc.error.unsupported_version.json` (`treepool/0` supported, `treepool/9` requested) | `"tadpole": "tadpole/0"`; `tadpole/0`; `.../Application Support/Tadpole/tadpole.sock`; `tadpole/0` supported, `tadpole/9` requested |

The 20 golden files (unchanged since the draft): `cleanup.candidates.request`, `cleanup.remove.request`, `diagnostics.status.request`, `diagnostics.status.response`, `events.subscribe.request`, `repos.enroll.request`, `repos.list.request`, `repos.pause.request`, `repos.remove.request`, `repos.resume.request`, `rpc.error.unsupported_version`, `settings.get.request`, `settings.get.request.repo_inherits`, `settings.get.request.repo_not_found`, `settings.get.request.repo_override`, `settings.set.request`, `worktrees.forceRemove.request`, `worktrees.inspect.request`, `worktrees.list.request`, `worktrees.remove.request` (all `.json`). Method names, error kinds, fields and types are **unchanged**. Every golden and decoding test (Rust server tests, Swift `TreepoolAPITests`, soon `TadpoleAPITests`) is regenerated or re-pointed from the schema, then must pass unchanged in meaning. **Frozen-file rule:** if T2c (CR-DEPS-1 and CR-DEPS-2, which also edit `api/schema.json`) has merged before R1 starts, the line numbers above move; R1 re-counts and edits by string, not by line number (section 9).

### 1.2 Protocol constants (not frozen files, same PR)
| Where | What |
|---|---|
| `crates/daemon/src/server.rs:57`, `crates/daemon/src/stub.rs:17` | `API_VERSION = "treepool/0"` to `"tadpole/0"` |
| `crates/cli/src/client.rs:18` and `:49` | **new since the draft:** the CLI's own `API_VERSION` constant and the envelope key it writes |
| `crates/daemon/src/server.rs:834-836`, `stub.rs:184-186` | the envelope-key check and the error text that names the offending version |
| `app/Sources/Client/RPC.swift:4` (`treepoolAPIVersion`), `:47-54` (the `treepool` field of the request), `Models.swift:3`, `DaemonClient.swift:127` and `:164`, `ConnectionBanner.swift:51` | Swift client; `treepoolAPIVersion` becomes `tadpoleAPIVersion`, the field `tadpole` |
| Tests that build envelopes | `server/attention_tests.rs:125`, `removal_tests.rs:146`, `repos_tests.rs:123`, `server/tests.rs` (13 lines), `stub.rs` tests (11 lines), `cli/tests/ux1.rs`, `cli/tests/commands.rs`, `DaemonClientTests.swift:128` |

### 1.3 Binaries and crates
| Old | New | Where |
|---|---|---|
| bin `treepool` (crate `treepool-cli`) | `tadpole` (`tadpole-cli`) | `crates/cli/Cargo.toml` |
| bin `treepoold`, bin `treepool-stub` (`treepool-daemon`) | `tadpoled`, `tadpole-stub` (`tadpole-daemon`) | `crates/daemon/Cargo.toml` |
| bin `git` (`treepool-git-shim`) | **`git`** unchanged (`tadpole-git-shim`) | `crates/git-shim/Cargo.toml` |
| `treepool-core`, `treepool-conformance` | `tadpole-core`, `tadpole-conformance` | `crates/core`, `crates/conformance` |
| `treepool-demo`, lib `treepool_demo` | `tadpole-demo`, `tadpole_demo` | `crates/demo` |
| **`treepool-census`** (library `treepool_census`; its `treepool-core` dependency by path is forced to change) | `tadpole-census` | `scripts/census/Cargo.toml`, `Cargo.lock`, `src/` (5 lines of `use treepool_core`/`treepool_census`) |
| Rust paths `treepool_core::`, `treepool_git_shim::` and the like | `tadpole_*::` | all crates (420 lines, 83 files) |
| Constants naming the crate: `CRATE_NAME` in `core/src/lib.rs:12` and `conformance/src/lib.rs:12`, with their self-tests | `"tadpole-core"`, `"tadpole-conformance"` | core, conformance |
| CI tier file `scripts/ci-tiers.txt` (30 lines name packages and bins), `scripts/alpha-up.sh` (18 lines), `scripts/alpha-smoke.sh` (42), `scripts/corpus-fetch.sh` (4), `scripts/corpus-run.sh` (2), `scripts/test-ci-changes.sh:261` (1), `scripts/make-app-bundle.sh` (7), `scripts/test-make-app-bundle.sh` (13) | new names | `scripts/` |

`scripts/check.sh`, `scripts/ci-changes.sh`, `scripts/ci-retry-decision.sh` and `.github/workflows/*` contain no old name except the harness variable below [measured: `git grep -i treepool` on those paths prints only `ci.yml:181`], so **no workflow edit is needed**. The `crates/core/src/deps/key.rs:54` hash domain, `seed.rs:523` and the thread, temp-directory and volume names are in 1.7 and section 7.

Why the shim stays `git`: it is placed first on `PATH` deliberately ([git-shim README](../../crates/git-shim/README.md)) so that `git worktree add` finds it. [inferred] Under another name nothing would invoke it. Only the crate name changes.

### 1.4 On-disk names
| Old | New | Source (line numbers re-measured 2026-12-08) |
|---|---|---|
| `<common>/treepool/` (`enabled`, `journal.log`, `ops/`, `swap/`, `spool/`, and **new since the draft:** `deps/` with `seeds`, `stage`, `events`, `lock`) | `<common>/tadpole/` | `core/src/clone/journal.rs:66`, `daemon/src/marker.rs:29`, `daemon/src/spool.rs:56`, `git-shim/src/handler.rs:117`, `git-shim/src/deps_hook.rs:85`, `git-shim/src/spool.rs:106`, `core/src/clone/recovery.rs:1208,1238,2326,2614`, `core/src/deps/stage.rs:43`, `core/src/deps/status.rs:204`, `cli/src/deps.rs:123`, `cli/src/commands.rs:393,785`, `daemon/src/reconcile.rs:831`, `daemon/src/leave.rs` |
| marker file content `enabled` / `paused` | unchanged | bytes are not a name |
| `~/Library/Application Support/Treepool/` | `.../Tadpole/` | `daemon/src/main.rs:46`, `cli/src/main.rs:36`, `cli/src/service.rs:76`, `cli/src/args.rs:47,56`, `app/Sources/Client/LaunchAgent.swift:35`, **new:** `app/Sources/App/Window/SingleInstance.swift:10,29` (`tray.lock`) |
| `treepool.sock` | `tadpole.sock` | `daemon/src/main.rs:80`, `cli/src/service.rs:45`, `cli/src/main.rs:36`, `LaunchAgent.swift:35` |
| `registry.db` | unchanged (holds no product name [measured: the only matches in `registry/` are `use treepool_core::` imports]) | |
| `installed_at` (sidecar, one line), `epochs.json` (read-only copy for the CLI) | **unchanged names**; the values move with the directory (section 8) | `daemon/src/install_epoch.rs:51`, `cli/src/install_epoch.rs:44`; the date also lives in the registry table `app_setting`, key `internal.installed_at` (`registry/mod.rs:511`) |
| service files `treepoold.log`, `treepoold.pid` | `tadpoled.log`, `tadpoled.pid` | `cli/src/service.rs:47-48` |
| per-worktree file `.git/worktrees/<name>/treepool-managed` | **section 7.1** | `core/src/clone/backend.rs:987`, `daemon/src/reconcile.rs:92`, `conformance/src/parity.rs:1489` |
| temp names `.treepool-stage-<op>` (next to the worktree), `index.treepool-<op>` (Git admin dir), `.treepool-probe-*`, `.treepool-ref-*` | `.tadpole-stage-<op>`, `index.tadpole-<op>`, `.tadpole-probe-*`, `.tadpole-ref-*` | `clone/publish.rs:79`, `clone/backend.rs:1729`, `clone/recovery.rs:574,729`, `clone/probe.rs:138`, `clone/primitive.rs:698`, `daemon/src/recovery.rs:518`, `conformance/src/swarm.rs:1806` |
| `~/Library/Logs/Tadpole/` (launchd agent logs) | already `Tadpole` | `cli/src/launchd.rs:141` |
| `~/.tadpole/` (`bin/`, `shimbin/`, `Tadpole.app`) | already `tadpole` | `scripts/make-app-bundle.sh`, `cli/src/args.rs:43` |

### 1.5 App and bundle
| Old | New |
|---|---|
| SwiftPM package `Treepool` (`app/Package.swift:5`) | `Tadpole` |
| **10 library products and targets** `TreepoolClient`, `TreepoolRepos`, `TreepoolWorktrees`, `TreepoolEnroll`, `TreepoolSpace`, `TreepoolCleanup`, `TreepoolRemove`, `TreepoolSettings`, `TreepoolUI` (**new since the draft**), `TreepoolApp`; **1 executable** `TreepoolMenuBar` (source dir `Sources/App/Main`, file `TreepoolMenuBarMain.swift`) | `Tadpole` prefix, same suffixes. The draft listed 9 names and no `Settings`/`UI`. `path:` values (`Sources/Client` and so on) do not change. |
| **11 test targets** and their directories `Tests/Treepool{API,Client,Repos,Worktrees,Enroll,Space,Cleanup,Remove,Settings,UI,App}Tests` (66 files, 222 lines; golden snapshot `.txt` files in `TreepoolReposTests/Snapshots` and `TreepoolWorktreesTests/Snapshots` are directory contents, not names) | `Tadpole*Tests`; `git mv` the directories so history follows |
| `import Treepool*` | **218 import lines**: Client 78, App 22, UI 20, Enroll 19, Repos 30, Settings 11, Space 11, Cleanup 11, Worktrees 9, Remove 7 (`git grep -hE '^(@testable )?import Treepool' -- app`) |
| Swift types and values: `TreepoolCoding`, `treepoolAPIVersion`, `TreepoolMenuBarMain`, `TreepoolMenuBarScene`, `TreepoolMainWindowScene` (**new**, `Window/TreepoolMainWindowScene.swift`; the file is renamed too) | `Tadpole*`, `tadpoleAPIVersion` |
| **SwiftPM resource bundle name `Treepool_TreepoolApp` (package_target)** (**new:** `BrandImages.swift:29`, `make-app-bundle.sh` 3 places, `test-make-app-bundle.sh` 7 places; it is **derived from the package and target names**, so it becomes `Tadpole_TadpoleApp` automatically and the hand-written strings must follow) | `Tadpole_TadpoleApp` |
| **Bundle executable `TreepoolMenuBar`** (`make-app-bundle.sh` `EXE`, `Info.plist` `CFBundleExecutable`, `DistributedShowWindowChannel.swift:57` `program:`, `test-make-app-bundle.sh` 6 places; it is the process name Activity Monitor shows) | `TadpoleMenuBar` |
| **Show-window hand-off namespace** `dev.treepool.tadpole.showWindow` (`DistributedShowWindowChannel.swift:13`; **new**; a distributed-notification name, not a bundle id) | `io.github.dills122.tadpole.showWindow` |
| Menu and UI strings: "Treepool" in comments only except the strings in 1.8; the service banner, CLI banner and `--help` header | "Tadpole" wording (BRAND-R1) |
| Launch agent plist `dev.treepool.daemon.plist` (`ServiceManagementRegistrar.swift:16`) | see 7.7: the CLI's agents on `main` already use the labels `io.github.dills122.tadpole.service` and `.app`; the draft said `<prefix>.daemon`. **Proposed correction:** `io.github.dills122.tadpole.service.plist`, so the app and the CLI name the same agent. |
| Bundle display name, bundle id, `CFBundleIconFile` | **bundle exists now** (`scripts/make-app-bundle.sh`, #264): `CFBundleName` and display name `Tadpole`, id **`io.github.dills122.tadpole`** (already), icon `Tadpole`, copyright "Copyright 2026 Tadpole contributors" (already). The draft said no bundle exists; superseded. R1 changes only the executable and resource-bundle names above. 6.1a still owns signing and the release bundle. |

### 1.6 Environment variables
Renamed (runtime, 6 names): `TREEPOOL_SOCKET` (10 files), `TREEPOOL_GIT_SHIM_ACTIVE` (recursion guard, 4), `TREEPOOL_GIT_SHIM_CONFIG` (6), `TREEPOOL_GIT_SHIM_EXPLAIN` (7), `TREEPOOL_LAUNCHER` (3), `TREEPOOL_STUB_SOCKET` (1, Swift test only), to `TADPOLE_*`. Rules: no silent fallback for `SOCKET`, `CONFIG`, `EXPLAIN`, `LAUNCHER` (a wrong value gives the existing "not running" or unset behaviour, never a mutation). **The guard is the exception:** the shim sets and honours both `TADPOLE_GIT_SHIM_ACTIVE` and `TREEPOOL_GIT_SHIM_ACTIVE` for one release, so an old shim and a new shim on the same PATH cannot recurse (depth counter, [guard.rs](../../crates/git-shim/src/guard.rs)). [inferred] The other 118 names are harness-only and stay (section 4). `scripts/alpha-up.sh:87` and `service.rs:163` print `export TREEPOOL_SOCKET=...` for the user to paste; both must print the new name.

### 1.7 New persistent or hashed names the draft did not list
`crates/core/src/deps/key.rs:54` (the text the dependency-seed key is hashed over starts `treepool-deps-key/1`), `core/src/deps/seed.rs:523` (the `tool` string written into a seed manifest, `treepool-core <version>`), `daemon/src/collect.rs:79` (`LOCK_REASON = "treepool: removable volume"`, written into Git's own lock file for a worktree on a removable volume), `cli/src/launchd.rs:25` (`OWNER_MARK`, a line inside every plist the CLI writes), and the file `treepool-managed` above. These are **names stored in places an old build has already written**, so a plain rename silently orphans data. They are decided in section 7.

### 1.8 User-facing strings
All text a person can read: CLI `--help` and banner (`cli/src/args.rs`, `main.rs:127` `treepool <version> (Tadpole)`), error and guidance text naming a command (80 lines, 1.0 table), the shim messages `treepool-shim: ...` (`git-shim/src/report.rs:144-162`, test `:247`), `treepool git shim nested too deeply` (`entry.rs:45`), `treepool git shim is not configured ...` (`fallback.rs:102,110`), `treepoold: ...` log lines (29 lines in `daemon/src` [measured]), the settings and connection-banner text in the app (`Settings/SettingsPresentation.swift:8,9,161`, `ConnectionBanner.swift:64`, `RepoActions.swift:47` "(treepool/enabled)", `ShimProbe.swift:19`), the `git-shim.conf` header comment written by `cli/src/shim.rs:225`, and the shim README (9 lines). Demo and conformance volume names `treepool-volume-*` (`demo/src/arm.rs:102`, `report.rs:347`, `conformance/src/physical.rs:560`) are test-only temp names and are renamed with them.

## 2. What R1 is not allowed to change
Behaviour, method names, error kinds, wire fields other than the envelope key and version string, module names (the Pond, Silt, Hatchery, Ripple and Skimmer vocabulary stays doc-only, [naming.md](../naming.md#2-vocabulary-what-it-means-here)), git config, PATH, any registry, any published artifact, any measurement. **Also, from the re-count:** no new `AttentionKind` or other schema value (7.4 reuses `daemon_trouble`), no change to the dependency-seed key (7.3), no edit to a shell startup file, launchd, the user's Git config or any file outside the repository by the R1 worker (the live cut-over in section 8 is run by the owner or by the orchestrator on the owner's word, never by the R1 worker).

## 3. Migration of existing installs

Approved as item G, rules 1 to 8 as drafted. Rule 6 and rule 8 need the clarifications in 7.5, 7.6 and 7.8 (marked there). Rule: **state moves once, atomically, by the daemon; anything unclear means plain Git.**

1. **Per repository.** At daemon start, before restart recovery (item 2.8), for each registered repository: if `<common>/tadpole` is absent and `<common>/treepool` is a real directory (not a symlink), `rename(2)` it to `tadpole`. Same parent, same filesystem, so atomic. Journal, `ops/`, `swap/`, `spool/`, `deps/` and the marker move together; nothing is rewritten. Recovery then runs on the new path.
2. **Both exist, or either is a symlink or not a directory:** touch nothing, report the repository as needing attention in `diagnostics.status` and `tadpole doctor`. No guess. *(The wire has no kind for this. Use the existing `daemon_trouble` attention kind plus a `tadpole doctor` line; do not add a schema value, 7.4.)*
3. **Shim never migrates.** It reads only `<common>/tadpole/enabled`, and it **also treats the repository as not enabled (plain Git) if a legacy `<common>/treepool` still exists**. So an upgraded shim in front of an un-migrated repository passes through; it never creates against half-moved state. One extra `lstat` on the existing hot path.
4. **Name disagreement fails safe.** New shim, old daemon: the daemon is stopped for the upgrade; if it is not, the new envelope key is rejected and the shim passes through. Old shim, migrated repository: it finds no `treepool/enabled`, so `Off`, plain Git. A new client talking to an old daemon (or the reverse) gets the unsupported-version error. None of these paths creates or removes a worktree. [inferred from `read_marker` (`handler.rs:114`), `stub.rs:184` and the guard]
5. **Temp leftovers.** Recovery recognises **both** `.treepool-stage-<op>` / `index.treepool-<op>` and the new names for any op in a migrated journal, and cleans both; new operations write new names only.
6. **Per-user dir.** At daemon start, if `Tadpole/` is absent and `Treepool/` exists: if `treepool.sock` still accepts a connection (an old daemon is alive), refuse to start with a one-line error and change nothing; else rename the directory, delete the stale socket file, open `registry.db` in place. **Clarified by 7.5 and 7.6:** "absent" must be defined, and the check applies when the resolved directory is the default one.
7. **Rollback.** Not supported in place: after migration an old build sees no state and passes through to plain Git. Reverting means renaming the directories back by hand (documented in the R1 PR; the exact commands are in section 8). Worktrees already created are ordinary directories and are untouched either way.
8. **Launch agent.** A login item registered under the old label is the user's to remove; R1 does not edit login items or launchd (system settings are a hard stop, [AGENTS.md](../../AGENTS.md)). ~~No bundle was ever shipped, so no registered user exists today.~~ **Superseded 2026-12-08:** `tadpole service install` and `app install-login` exist on `main` (#278) and the labels are already `io.github.dills122.tadpole.*`, so the owner may have agents installed. They carry old paths and an old marker line; 7.2 and section 8 step 2 handle them. R1 still never touches launchd itself.

### 3a. Tests R1 writes first (red before the rename)
All on disposable fixture repositories and temp directories, no network, no real launchd, no touch of `$HOME`. The first commit of the R1 branch adds these against the new names so they fail on `main`; the rename commit makes them pass. Legacy-name fixtures live in files named `legacy_names*.rs` or `*Legacy*Tests.swift` (the grep test allows exactly those, 4).

Migration fixtures (the owner's list of 2026-12-08, merged with the eight tests of the draft, whose numbers are kept):
1. **Old-format fixture migrates (draft 1).** A repository whose `treepool/` holds a journal with **one unfinished creation** (journal line begun, no finish; `ops/<op>` record; `.treepool-stage-<op>` next to the worktree; `index.treepool-<op>` in the admin directory), an `enabled` marker, and a second repository with a `paused` marker. After daemon start: state is under `tadpole/`, `treepool/` is gone, recovery finishes or rolls back **exactly as the existing recovery tests expect for the same fixture**, both temp-name families are cleaned, nothing lost, marker bytes identical (hash before and after).
2. **Both dirs present (draft 2)** leaves both untouched, reports `daemon_trouble`, and the shim passes through.
3. **Shim with a legacy dir present (draft 3)** passes through; with only `tadpole/enabled` it creates (existing clone-create test, renamed).
4. **Old marker, new shim and new marker, old-name probe (draft 4)** both end in plain-Git passthrough, never a create.
5. **Wire (draft 5).** Request with `"treepool": "treepool/0"` gets `unsupported_version` and mutates nothing (registry file hash unchanged); request with `"tadpole": "tadpole/0"` works; goldens decode in Rust and Swift.
6. **Guard (draft 6).** Either guard variable set means nested; depth limit still stops a chain.
7. **Per-user dir (draft 7).** Old daemon alive: refuse. Old daemon absent: moves, registry rows intact.
8. **Registry schema.** A `registry.db` at `user_version = LATEST` holding repositories, worktrees (with `Coverage` values), `app_setting`, `repo_setting`, `journal` and `counter` rows: after the move and a start, `user_version` unchanged (no migration ran), a full dump hashes equal before and after, `repos.list` answers the same counts.
9. **`installed_at` preserved.** Registry key `internal.installed_at` and the sidecar `installed_at` both hold a date V in the past, and one worktree is older than V (legacy) and one newer: after the move and start, both still hold V, `epochs.json` is rewritten with the same `installed_at`, and the two worktrees keep their `unmanaged`/`managed` classification. **Negative:** with `Treepool/` present and the move blocked (both dirs), the daemon does **not** open a fresh empty registry in `Tadpole/` (that would record a new install date and turn every existing worktree legacy, [inferred from `install_epoch::ensure`]); it refuses to start or serves read-only, one line.
10. **Daemon/shim name disagreement fails safe** (extends 4, all four directions): new shim plus old-layout repository; old-name shim emulated (reads `treepool/enabled`) plus migrated repository; new client plus daemon answering `treepool/0` (a stub); old-name client plus new daemon. Each ends in passthrough or `unsupported_version`, none creates, removes or writes a marker.
11. **Pre-created target (7.5).** `Tadpole/` already holds only `tadpoled.log`, `tadpoled.pid`, `tray.lock` (what the CLI and tray create first) while `Treepool/` holds the real state: the move still happens, the three files end up in the new directory, the log descriptor stays valid, no state is lost. With `Tadpole/` holding `registry.db`: untouched, `daemon_trouble`.
12. **Explicit paths (7.6).** A daemon started with `--socket`/`--db` outside the default directory never migrates anything; started with the default directory's exact paths it does.
13. **Persistent names (section 7).** A worktree with `treepool-managed` still counts as managed; a new one gets the new name; removal deletes whichever exists; an old-prefix lock reason is still recognised as ours and unlocked; the dependency-seed key of a fixed lockfile equals the key computed on `main` before R1 (pin the hex in the test); a plist with the **old** `OWNER_MARK` is recognised by `service uninstall` and `app uninstall-login`; `service install` writes the new mark, `tadpoled` path and `Tadpole/tadpole.sock`/`registry.db` arguments.
14. **App.** `SocketLocator.defaultPath` returns `.../Application Support/Tadpole/tadpole.sock` and honours `TADPOLE_SOCKET` only; `SingleInstance.defaultURL()` ends `Tadpole/tray.lock`; `BrandImages.resourceBundleName` equals the name SwiftPM generates (`Tadpole_TadpoleApp`); `scripts/test-make-app-bundle.sh` expects `TadpoleMenuBar` and `Tadpole_TadpoleApp.bundle`; `DistributedShowWindowChannel`'s default namespace and program name.
15. **Grep test and help test** (the BRAND-R1 test), specified next.

### 3b. The grep test
A Rust integration test in `crates/conformance/tests/naming.rs` (no new script, no workflow edit, no `ci-tiers.txt` edit: an unlisted test runs in the fast tier, [ci-tiers.txt header](../../scripts/ci-tiers.txt)). It runs `git ls-files`, reads each file, and fails with the file, line and text of every hit. It cannot be satisfied by deleting it: its own path is on the allow-list, and a second assertion pins the allow-list itself (see below).

Rule: no line in a tracked file matches `(?i)treepool` **unless** (a) the path is on the allow-list in section 4, or (b) the line carries the tag `legacy-name:` in a comment (`// legacy-name: <why>` or `# legacy-name: <why>`), or (c) every match on the line is a harness-only `TREEPOOL_*` variable, meaning the six runtime names are removed from the match set and the rest are allowed (`TREEPOOL_(SOCKET|GIT_SHIM_ACTIVE|GIT_SHIM_CONFIG|GIT_SHIM_EXPLAIN|LAUNCHER|STUB_SOCKET)` still fail, except `TREEPOOL_GIT_SHIM_ACTIVE` on a `legacy-name:` line).

Pinned: the test also asserts that the number of `legacy-name:` lines in `src` files is at most the list in 7 and in the compat readers of section 3 (**about a dozen**: the legacy state directory, the legacy user directory, the legacy socket file name, the old guard variable, `treepool-managed`, the old lock-reason prefix, the old plist mark, the two temp-name prefixes, `treepool-deps-key/1`), and that every entry of the allow-list matches at least one tracked file (a stale entry fails, so the list cannot grow into a blanket).

Second part, **user-facing output** (the strings a person sees): build the three binaries and run `tadpole --help`, `tadpole --version`, `tadpole doctor --json` against a fixture service, `tadpoled --bogus` (usage), `tadpole-stub --bogus`, the shim's explain line for a create and a pass-through (`TADPOLE_GIT_SHIM_EXPLAIN=1`), and the shim's "not configured" line; none of the captured stdout or stderr may match `(?i)treepool`. For Swift, a test over the strings a view or presentation type returns for the main states (the existing presentation-model tests already render them) asserts the same. A third check uses `strings` on the three release binaries and compares the set of `treepool` hits to a **pinned list** (the compat names above); a new hit fails.

## 4. Not renamed (the allowlist)
Path allow-list for the grep test (each entry must match at least one tracked file):
- Git history, PR titles, and every historical document, evidence file, gate report and recorded datum: they keep the old name with a one-line note; **measurements are never rewritten**. Paths: `docs/gates/**` (85 files), `docs/usability/**` (117 files, 111 of them raw data), `docs/spikes/**` (harness and data), `docs/change-requests/**` (this request, the D3c and T2c requests), `docs/brief.md`, `docs/sources.md`, `docs/naming.md`, `docs/naming-availability.md`, `docs/superpowers/**` (plans and specs, v1 and v2), `docs/mvp-sprints.md`, `docs/first-release.md`, `docs/swarm-charter.md`, `docs/ci-test-profile.md` (measurements of test names), and `docs/design/**` (design records; R1 adds one dated line at the top of each saying names there are as of the date and the current names are in [naming.md](../naming.md)).
- **Living documents are not allow-listed and must read "Tadpole" and the new commands:** `README.md`, `CONTRIBUTING.md`, `docs/alpha.md` (65 lines), `docs/how-it-works.md`, `docs/demo.md`, `docs/ci.md`, `docs/launcher-check.md`, `docs/use-cases.md`, `docs/brand.md`, `docs/brand/**`, `crates/git-shim/README.md`. Where one of them must name the old thing (the migration note in `docs/alpha.md`), the line carries `legacy-name:`.
- `AGENTS.md` (the owner's instruction file, "Treepool project guidance"; R1 does not edit it, the owner may). `LICENSE`/`NOTICE` carry no old name.
- The repository name `treepool` in text that quotes an old URL or path: **already done by the owner on 2026-12-08** (the GitHub repository is `dills122/tadpole`, GitHub redirects the old name, [brief](../brief.md#2026-12-08-github-repository-renamed-to-dills122tadpole)); live links already use the new name. A local checkout directory may still be called `treepool`; that is the owner's directory, not tracked.
- `docs/brand/` assets (already Tadpole); `vfs/` (parked Track V crate `treepool-vfs-v1`, binaries `tpvfs` and `tpv1-bench`, not in the MVP and **not** a dependency of the workspace; its `treepool` mentions stay [measured: 19 files, 51 lines]).
- Harness-only variables used by tests, scripts and evidence procedures: the 118 names in 1.6, for example `TREEPOOL_E*_OUT`, `G1*`, `S2_OUT`, `S6_*`, `CORPUS_*`, `RECORD_SNAPSHOTS`, `SWARM_OUT`, `BUILD_OUT`, `E7_PRIVILEGED`, `E2E_BIN_DIR`, `POLISH_DIR`, and `TREEPOOL_REQUIRE_ISOLATED_VOLUME` (set in `.github/workflows/ci.yml:181`; keeping it avoids a CI workflow edit, which the charter treats as a stop). Historical evidence docs cite them by name.
- The vocabulary names (Pond, Silt, Hatchery, Ripple, Skimmer, Clutch) and the marker file contents.
- JSON-RPC method names, error kinds, `registry.db`, the `git` shim binary name, `git-shim.conf`, `installed_at`, `epochs.json`, `tray.lock`.
- Files named `legacy_names*.rs`, `*Legacy*Tests.swift` and fixture data under a `legacy/` directory: they exist to hold old-format fixtures.
- `scripts/census/` is **not** allow-listed (it is renamed, 1.3). The owner's census candidate list stays outside Git, as [AGENTS.md](../../AGENTS.md) says; R1 neither reads nor writes it.

## 5. Risks and open points
- **`tadpole` on PATH.** A Homebrew cask `tadpole` would sit next to an existing same-name Mac app ([naming-availability.md](../naming-availability.md)); already accepted as a name risk. A formula or tap is a later item.
- **Frozen-file edit is large but mechanical.** 21 files (the schema and 20 goldens), one string family; a reviewer can check it with one grep. The generated goldens must match the schema exactly. **The rest of the PR is not small:** 550 files contain the name today, 300 of them outside the allow-list (crates 139, app 112, api 21, scripts 16, and 12 at the root, in `.github` and in living docs). Plan one PR, one worker, no parallel edits (section 9).
- **Reverse-DNS prefix** (checklist I) is decided. 6.1a is no longer blocked on it.
- **Anything merged between W6 and R1** gets renamed by R1; the orchestrator re-checks owned paths when R1 is spawned (backlog [R1 reorder](../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#r1-reorder-2026-12-07)). The 2026-12-08 re-count is that check for `297315b`; the orchestrator repeats it at spawn.
- **In-flight old shim during upgrade** can fail a journal append mid-rename; the creation aborts, leaves a `.treepool-stage-<op>` and recovery handles it (migration 5). The upgrade procedure says: stop the service first, and do not let Orchestrator create worktrees during the swap (section 8, step 0). [inferred]
- **A running tray and a second tray.** The tray's single-instance lock is a `flock` on a file inside the per-user directory (`SingleInstance.swift`). The old tray holds `Treepool/tray.lock`; a new tray locks `Tadpole/tray.lock`, a different file, so **both can run at once** until the old one is quit. [inferred from the code] Section 8, step 2 quits it first.
- **Not checked:** that no outside client of `treepool/0` exists, any trademark register, the live contents of the owner's `~/Library/Application Support/Treepool/` and `.git/treepool/` (this document reads code and [dogfood-prep-1.md](../usability/dogfood-prep-1.md), not the running install), whether the owner's login-shell `PATH` line is in place, and whether `SMAppService` registration in the Swift registrar works at all without a bundled plist ([unverified]; 7.7 only fixes its name). [unverified]

## 6. How it lands
The owner approved this file on 2026-12-07 and the record PR merged (brief entry, source id, backlog line), as for D3c (#57). R1 then runs alone as one PR on its own `ao/` branch with this file linked, the migration tests (3a) first, `scripts/check.sh` green on Rust and Swift, and the allowlist in the PR description. The orchestrator merges only under the charter's merge rule. **The live cut-over (section 8) is a separate, later act by the owner or by the orchestrator on the owner's word; merging R1 does not run it.**

## 7. Post-approval additions (found by the 2026-12-08 re-count; not owner-approved text)

Each item says what exists on `main`, why a plain rename is unsafe, the **default R1 uses unless the orchestrator's brief says otherwise**, and what it costs. None changes a frozen file or a wire value. The owner sees them in the R1 PR description; if the owner objects to a default, only that item changes.

**7.1 `treepool-managed` in every clone-path worktree's Git admin directory.** The file `.git/worktrees/<name>/treepool-managed` marks a worktree the clone backend made. It decides `managed` coverage (`core/src/clone/backend.rs:761,2182`, `daemon/src/reconcile.rs:883`, `daemon/src/leave.rs:205,599,629`) and is written at creation (`backend.rs:1834`, `recovery.rs:662`). It lives in Git's directory, **not** in the state directory, so the directory rename does not move it. Every worktree the shim has already made carries it (the owner has some, [dogfood-prep-1.md](../usability/dogfood-prep-1.md)). If R1 only renamed the constant, all of them would turn `missed`/`unknown` and inflate the attention count. **Default [PROPOSED]:** new worktrees get `tadpole-managed`; every reader accepts **both** names (one `legacy-name:` line); removal and recovery delete whichever exists; existing files are **never rewritten** by the daemon. Alternative: keep `treepool-managed` for ever and allow-list it; smaller, but a product name stays in every user's `.git/worktrees`. The recommendation is the first.

**7.2 launchd agents installed by `treepool service install` and `app install-login`** (#278, merged after the draft). Three hazards [measured by reading `launchd.rs`, `service.rs`, `app_login.rs`]: (a) the service plist's `ProgramArguments` contain the **absolute path of the old `treepoold`** and `--socket .../Treepool/treepool.sock --db .../Treepool/registry.db` (`service_plist`, `launchd.rs:200`); after R1 launchd would keep starting the old binary on the old paths. (b) Every plist carries `OWNER_MARK`, "Written by `treepool` (Tadpole). Remove with `treepool", and `read_ours` refuses to touch a plist without the **new** mark ("exists but Tadpole did not write it, so it was left alone"). A renamed `OWNER_MARK` would make `tadpole service uninstall` unable to remove the owner's existing plist. (c) The labels are already `io.github.dills122.tadpole.service` and `.app`, so they do not change and a second install would collide with the first. **Default [PROPOSED]:** `read_ours` accepts both marks (one `legacy-name:` line); new plists carry the new mark and the new paths; `service install` on an existing old-mark plist rewrites it (it already does for a changed command line: it writes the file, boots the old job out and bootstraps the new one, `service.rs:577-620`) and says so. The cut-over still uninstalls with the **old** CLI first (section 8, step 2), so the compat reader is a second line of defence. The app agent's plist names only `/usr/bin/open -a ~/.tadpole/Tadpole.app`, which does not change.

**7.3 The dependency-seed key and manifest string.** `DepsKey::canonical` starts `treepool-deps-key/1` and is **hashed**; the hash names the seed directory. Renaming the string changes every key and orphans every seed already on disk (the owner's NC-1 seed clones included). **Default [PROPOSED]: keep the string.** It is a hash domain, not a name a person sees; tag it `legacy-name: hash domain, changing it invalidates every seed` and pin the key of a fixed lockfile in a test (3a, 13). `tool: "treepool-core <version>"` in a seed manifest (`seed.rs:523`) is informational (written to `verify.rs:67`, not compared [measured: no reader found]); it may become `tadpole-core`. A future key version `tadpole-deps-key/2` is a separate decision with a seed-migration story, not R1.

**7.4 Reporting a repository that cannot be migrated.** Approved rule 2 says "report in `diagnostics.status`". `AttentionKind` in the frozen schema has five values: `missed_coverage`, `daemon_trouble`, `low_space`, `volume_offline`, `repo_moved`. There is no value for "state directory needs attention", and adding one is a schema change this request does not approve. **Default [PROPOSED]:** report it as `daemon_trouble` for that repository, with the sentence in `tadpole doctor` and the daemon log. No new enum value, no new field.

**7.5 The new per-user directory is created before the daemon can migrate.** Approved rule 6 migrates "if `Tadpole/` is absent". On `main`, three things create the target first [inferred from the code]: `tadpole service start` makes the directory (mode 0700) and opens `tadpoled.log` in it, then writes `tadpoled.pid`, **before** it runs the daemon (`service.rs:219-246`); the daemon's own `bind` makes it again (`server.rs:1169`) and does so **before** it opens the registry (`daemon/src/main.rs`, `prepare`); the new tray makes it for `tray.lock` (`SingleInstance.swift:34`). So "absent" is almost never true and the migration would report "both exist" on the owner's first start. **Default [PROPOSED]:** the target counts as empty if it holds none of `registry.db`, `installed_at`, `epochs.json`, `tadpole.sock`; in that case the daemon (a) renames `Tadpole/` to `Tadpole.pre-migrate/` (atomic), (b) renames `Treepool/` to `Tadpole/` (atomic), (c) renames each of the few files from the aside directory (`tadpoled.log`, `tadpoled.pid`, `tray.lock`) into `Tadpole/` (same volume, inode kept, so the log descriptor the CLI handed the daemon still works), (d) removes the aside directory only if it is now empty, else leaves it and logs one line. A crash between (a) and (b) leaves `Treepool/` intact and an aside directory, so the next start repeats from (a). R1 may pick another mechanism if it keeps four invariants and tests them (3a, 11): **state moves atomically; the directories are never both populated; a daemon never opens a new empty registry while a non-empty old one exists; no data is lost.** `registry.db` present in `Tadpole/` means "both exist": untouched, 7.4.

**7.6 The daemon is usually started with explicit paths.** `tadpole service start` and the launchd plist pass `--socket` and `--db` (`service.rs:242-245`), so "the default directory" is not something the daemon sees. **Default [PROPOSED]:** migration runs first thing in `tadpoled`'s `main`, before `bind`, **only when the resolved socket and registry both sit directly in `$HOME/Library/Application Support/Tadpole/`** and the sibling `Treepool/` exists. Any other `--socket`/`--db` (tests, `--dir <x>`, the alpha scripts' `$ROOT/svc`) never migrates anything.

**7.7 Swift login-item plist name.** `ServiceManagementRegistrar` defaults to `dev.treepool.daemon.plist` (`ServiceManagementRegistrar.swift:16`), and the approved text said `<prefix>.daemon`. Since then the CLI shipped the labels `io.github.dills122.tadpole.service` and `.app`. **Default [PROPOSED]:** the Swift default becomes `io.github.dills122.tadpole.service.plist` so the app and the CLI name one agent. [unverified: whether `SMAppService` can register it at all; no plist is bundled by `make-app-bundle.sh`; not an R1 concern.]

**7.8 Tray and bundle names.** `TreepoolMenuBar` becomes `TadpoleMenuBar` (executable, `CFBundleExecutable`, `DistributedShowWindowChannel` program name, bundle script and its test) and the SwiftPM resource bundle becomes `Tadpole_TadpoleApp` (1.5). A tray built before R1 and a tray built after use different single-instance lock files (section 5) and different hand-off namespaces, so they will not see each other; the cut-over quits the old one first.

**7.9 Out-of-workspace and other crates.** `scripts/census` (1.3) is renamed because its path dependency forces it; the census inputs stay outside Git. `vfs/` stays (section 4).

## 8. Live migration and cut-over (the owner's running install)

**Who and when.** Not the R1 worker (it touches nothing outside the repository and its temp directories). The owner, or the orchestrator on the owner's explicit word, **after R1 has merged** and `scripts/check.sh` is green on `main`. Run it when no Orchestrator worker is creating worktrees. Every step has a check; stop at the first one that fails. Commands are written for the layout recorded in [dogfood-prep-1.md](../usability/dogfood-prep-1.md): binaries in `~/.tadpole/bin`, the shim in `~/.tadpole/shimbin`, the service directory `~/Library/Application Support/Treepool/` (becomes `Tadpole/`), repository state in `<git common dir>/treepool/`. The live repository is `/Users/dsteele/repos/treepool` (the checkout directory keeps its name; `R=` below). **Nothing here was run for this document; it is a specification [unverified] until the owner's cut-over, and the first run should be on a disposable copy** (`scripts/alpha-up.sh`, or the twin harness of dogfood prep 1).

Names below are the **new** ones unless a step says "old". Run the steps in one shell session: `$S`, `$R`, `$B`, `$N` and `$RB` are set in steps 0, 2 and 5 and reused.

**Step 0. Before anything: freeze and record.**
- No `git worktree add` in flight and no worker mid-commit. Check: `pgrep -fl 'git worktree add'` prints nothing; Orchestrator idle.
- Record the BEFORE state (read only), in a directory outside the repository, with the **old** binaries:
  ```sh
  B=~/.tadpole/rollback-r1/before; mkdir -p "$B"
  S="$HOME/Library/Application Support/Treepool"; R=/Users/dsteele/repos/treepool
  ~/.tadpole/bin/treepool status --json        > "$B/status.json"
  ~/.tadpole/bin/treepool inventory --json     > "$B/inventory.json"
  ~/.tadpole/bin/treepool doctor               > "$B/doctor.txt"
  ls -la "$S"                                  > "$B/service-dir.txt"
  cat "$S/installed_at"                        > "$B/installed_at.txt"
  sqlite3 -readonly "$S/registry.db" "select value from app_setting where key='internal.installed_at'" > "$B/installed_at.registry.txt"
  git -C "$R" status > "$B/git-status.txt"; git -C "$R" worktree list --porcelain > "$B/worktrees.txt"
  (cd "$R/.git/treepool" && find . | sort)     > "$B/state-tree.txt"
  shasum -a 256 < "$R/.git/treepool/enabled"   > "$B/marker.sha"
  ls "$R"/.git/worktrees/*/treepool-managed | wc -l > "$B/managed-count.txt"
  ```
  Check: the two `installed_at` files hold the same number. Also check that `~/.tadpole/bin/treepool doctor` prints no `[look] unfinished` line: the new daemon's restart recovery would finish that creation on the new path, which adds a worktree and so changes `worktree list` and the counts in step 5 (rehearsal, [measured]). If there is one, settle it first with the **old** build (`treepool service stop && treepool service start`), then record BEFORE.

**Step 1. Stop everything that runs, with the OLD binaries.** The old CLI knows the old pid file name and the old plist mark; the new one does not.
- Quit the old tray (menu "Quit Treepool", or `pkill -x TreepoolMenuBar`). Check: `pgrep -x TreepoolMenuBar` prints nothing.
- If launchd agents were installed: `~/.tadpole/bin/treepool app uninstall-login` and `~/.tadpole/bin/treepool service uninstall`. Check: `ls ~/Library/LaunchAgents | grep -c tadpole` prints `0`; `launchctl print gui/$(id -u)/io.github.dills122.tadpole.service` fails. (They embed the old binary and the old `--socket`/`--db`, and the new CLI could not remove them, 7.2.)
- `~/.tadpole/bin/treepool service stop`. Check: `pgrep -fl treepoold` prints nothing; `ls "$S"/treepool.sock` fails.
- Leave the repository markers alone (`enabled` stays `enabled`). The shim still takes the clone path for an `enabled` repository with the service stopped (alpha guide), so step 0's "no creates" matters until step 4 has replaced the shim.

**Step 2. Keep a way back.** If an earlier attempt left `$RB`, move it aside first (`mv "$RB" "$RB.attempt-1"`): `cp -cR` onto an existing directory nests the new snapshot inside the old one (rehearsal, [measured]).
```sh
RB=~/.tadpole/rollback-r1; mkdir -p "$RB/bin" "$RB/shimbin"
cp -p ~/.tadpole/shimbin/git ~/.tadpole/shimbin/git-shim.conf "$RB/shimbin/"
cp -cR ~/.tadpole/Tadpole.app "$RB/Tadpole.app"           # APFS clone, cheap
cp -cR "$S" "$RB/Treepool.state"                          # service dir snapshot (service is stopped)
cp -cR "$R/.git/treepool" "$RB/repo-treepool.state"       # per-repository state snapshot
```
Check: `ls "$RB" "$RB/shimbin"` lists the shim, its config, the app clone and the two state snapshots. The rollback directory is **not on any PATH**, so J (no old-name binary on a PATH) holds. Do not delete it until the owner says (step 9).

**Step 3. Build and install the new binaries.** From the merged `main`, in a clean worktree, in a shell whose `PATH` has no shim directory (`type -a git` shows only `/usr/bin/git`; the shim pins the first Git on `PATH`, [dogfood prep, step 2](../usability/dogfood-prep-1.md)).
```sh
cargo build --release -p tadpole-cli -p tadpole-daemon -p tadpole-git-shim
mv ~/.tadpole/bin/treepool* ~/.tadpole/bin/TreepoolMenuBar* "$RB/bin/"     # J: nothing old-named left in bin; a move, not a delete. Also takes the owner's treepool.old, treepoold.old, TreepoolMenuBar and TreepoolMenuBar.old (listed 2026-12-08, read only); drop a name from the line if it does not exist (an unmatched glob is an error in zsh and fish)
(cd "$RB" && find bin shimbin -type f -exec shasum -a 256 {} +) > "$RB/SHA256"
install -m 755 target/release/tadpole  ~/.tadpole/bin/tadpole.new  && mv ~/.tadpole/bin/tadpole.new  ~/.tadpole/bin/tadpole
install -m 755 target/release/tadpoled ~/.tadpole/bin/tadpoled.new && mv ~/.tadpole/bin/tadpoled.new ~/.tadpole/bin/tadpoled
```
Checks: `cat "$RB/SHA256"` lists one line per file moved from `bin` (the two old binaries and, on the owner's install, the four extra old-named files above) plus the old shim and its config; `ls ~/.tadpole/bin` prints exactly `tadpole` and `tadpoled`; `~/.tadpole/bin/tadpole --version` prints `tadpole <version> (Tadpole)`; `~/.tadpole/bin/tadpole --help | grep -ci treepool` prints `0`; `shasum -a 256 ~/.tadpole/bin/tadpole target/release/tadpole` agree.

**Step 4. Install the shim.** `~/.tadpole/bin/tadpole shim install --dir ~/.tadpole/shimbin --shim target/release/git` (copies by temp file and rename, pins `real_git`).
Checks: `cat ~/.tadpole/shimbin/git-shim.conf` still ends `real_git = /usr/bin/git` (or the Git you want) and that path is not the shim (`cmp` differs); `cmp target/release/git ~/.tadpole/shimbin/git`. **From this moment until step 5 finishes, the new shim sees `.git/treepool/` and no `.git/tadpole/`, so every `git worktree add` passes through to plain Git, with no sharing and no failure** (3, rule 3; test 3). Worktrees made in that window are ordinary and show as `missed` or, after the install date, `unmanaged`; keep the window to seconds.

**Step 5. Start the new service. The new daemon performs both moves.** `~/.tadpole/bin/tadpole service start`.
The daemon, in this order and before it binds the socket (3 and 7.5, 7.6): refuses if an old socket still answers (it should not, step 1); moves `~/Library/Application Support/Treepool` to `Tadpole` (aside-and-swap if the CLI pre-created it); then, for each registered repository, renames `<common>/treepool` to `<common>/tadpole` and runs restart recovery on the new path. The shim never migrates.
Checks (all must hold):
```sh
N="$HOME/Library/Application Support/Tadpole"
test ! -e "$S" && echo "old service dir gone"                         # no output means FAIL
ls "$N"                                      # registry.db (+ -shm, -wal) installed_at epochs.json tadpole.sock tadpoled.log (+ rotated .previous files) tadpoled.pid, the old treepoold.log (it moves with the directory), + tray.lock later
test ! -e "$R/.git/treepool" && ls "$R/.git/tadpole"
shasum -a 256 < "$R/.git/tadpole/enabled" | diff - "$B/marker.sha"   # marker bytes unchanged (hash of the content only)
cat "$N/installed_at" | diff - "$B/installed_at.txt"                 # the install date kept its value
sqlite3 -readonly "$N/registry.db" "select value from app_setting where key='internal.installed_at'" | diff - "$B/installed_at.registry.txt"
~/.tadpole/bin/tadpole status --json | diff - "$B/status.json"      # same counts; see the list of fields that always differ, below
~/.tadpole/bin/tadpole doctor                                        # service, protocol, registry, markers all [ok]
git -C "$R" status | diff - "$B/git-status.txt"; git -C "$R" worktree list --porcelain | grep -v '^HEAD ' | diff - <(grep -v '^HEAD ' "$B/worktrees.txt")   # path and branch only: any worker commit moves a HEAD line
ls "$R"/.git/worktrees/*/treepool-managed "$R"/.git/worktrees/*/tadpole-managed 2>/dev/null | wc -l   # equals managed-count.txt (7.1)
cat "$N/epochs.json"                                                 # "installed_at" equals the value above
```
The `diff` of `status.json` always differs in `daemon.pid`, `daemon.started_at`, `daemon.uptime_seconds`, `socket_path`, `api_version` (`treepool/0` becomes `tadpole/0`) and `volumes[].free_bytes` (rehearsal, [measured]); delete those with `jq 'del(...)'` on both sides and anything left is a stop. The per-repository cleanup counts (`needs_review`, `ready_to_remove`) depend on when the daemon last measured each worktree and may settle a few seconds after the start (or, on a cold twin, differ); the other counts must match at once. If any check fails: **do not start the tray, do not use the shim**; go to Rollback.

**Step 6. The tray.** Build the bundle from the merged `main`: `scripts/make-app-bundle.sh` (replaces `~/.tadpole/Tadpole.app` in place; it only replaces a bundle with the same bundle id, which it has). Open it: `open ~/.tadpole/Tadpole.app`.
Checks: `plutil -extract CFBundleExecutable raw ~/.tadpole/Tadpole.app/Contents/Info.plist` prints `TadpoleMenuBar`; `ls ~/.tadpole/Tadpole.app/Contents/Resources` lists `Tadpole.icns` and `Tadpole_TadpoleApp.bundle`; `pgrep -x TadpoleMenuBar` prints one pid; `codesign --verify --deep ~/.tadpole/Tadpole.app` exits 0 (ad hoc); the popover shows the connected state and the same counts as `tadpole status`; a second `open ~/.tadpole/Tadpole.app` does not start a second process (`Tadpole/tray.lock`).

**Step 7. launchd agents, only if step 1 removed them.** `~/.tadpole/bin/tadpole service install` and `~/.tadpole/bin/tadpole app install-login`.
Checks: `grep -c 'tadpoled' ~/Library/LaunchAgents/io.github.dills122.tadpole.service.plist` is at least 1 and `grep -c -i treepool` on both plists prints `0`; the plist shows `--socket .../Tadpole/tadpole.sock` and `--db .../Tadpole/registry.db`; `~/.tadpole/bin/tadpole service status` says "through its launchd agent"; `tadpole doctor` "After a restart" section lists both agents as installed. Optional, the owner's choice: restart the Mac and run `tadpole status`.

**Step 8. PATH and Orchestrator.** Nothing to change: the shim directory stays `~/.tadpole/shimbin`, so the login-shell line `fish_add_path --global --move --prepend /Users/dsteele/.tadpole/shimbin # tadpole-shim` and Orchestrator's inherited `PATH` stay valid, and Orchestrator's next `git` call finds the replaced shim [inferred]. No worker edits a shell startup file. Checks, in a fish terminal: `type -a git` shows `/Users/dsteele/.tadpole/shimbin/git` then the real Git; `~/.tadpole/bin/tadpole doctor --shim-dir ~/.tadpole/shimbin` says the shim is installed and first. **One real create is the only test that proves the clone path:** in a disposable repository (not `R`), enrol it, run `TADPOLE_GIT_SHIM_EXPLAIN=1 git worktree add -b x ../x refs/remotes/origin/main` and expect `tadpole-shim: created through the clone backend (explicit_commit)`; then `tadpole release --purge --yes` there. Do not create a worktree in `R` for this.

**Step 9. Settle.** Keep `~/.tadpole/rollback-r1/` and the old guard variable's one-release window. When the owner is satisfied: `rm -r ~/.tadpole/rollback-r1`. Nothing deletes the old state before that; the old directories no longer exist under their old names (renamed, step 5), and `Treepool.state` and `repo-treepool.state` in the rollback directory are the only copies of the pre-move bytes.

**Rollback** (any time before step 9's `rm`, and only by renaming; worktrees are ordinary directories and are never touched):
```sh
~/.tadpole/bin/tadpole service uninstall; ~/.tadpole/bin/tadpole app uninstall-login   # if step 7 ran (the new CLI knows the new mark)
~/.tadpole/bin/tadpole service stop; pkill -x TadpoleMenuBar
# Move a directory back only when the old name is free. If the old one still exists, the daemon
# refused to migrate ("both exist"), so the old state never moved and the new directory holds only
# files the new build made (log, pid, lock). Inspect it, remove it by hand, and do NOT mv: with
# the destination present, mv would nest the source inside it.
back() { if [ ! -e "$1" ] && [ ! -L "$1" ]; then echo "nothing to move back: $1 does not exist"; return 0; fi; if [ -e "$2" ] || [ -L "$2" ]; then echo "STOP: $2 still exists; inspect $1 (ls -la), remove it by hand if it holds only new-build files, then re-run"; return 1; else mv "$1" "$2"; fi; }
back "$HOME/Library/Application Support/Tadpole" "$HOME/Library/Application Support/Treepool"
back "$R/.git/tadpole" "$R/.git/treepool"                                 # once per repository, and only where .git/tadpole exists
for f in "$R"/.git/worktrees/*/tadpole-managed; do [ -e "$f" ] && mv "$f" "${f%tadpole-managed}treepool-managed"; done   # 7.1, new worktrees only
mkdir -p "$RB/new" && mv ~/.tadpole/bin/tadpole ~/.tadpole/bin/tadpoled "$RB/new/"     # keep the new binaries, off any PATH
cp -p "$RB"/bin/* ~/.tadpole/bin/                                  # every old-named file step 3 moved
cp -p "$RB/shimbin/git" "$RB/shimbin/git-shim.conf" ~/.tadpole/shimbin/
rm -rf ~/.tadpole/Tadpole.app && cp -cR "$RB/Tadpole.app" ~/.tadpole/Tadpole.app
~/.tadpole/bin/treepool service start && ~/.tadpole/bin/treepool doctor
```
After the rollback the restored `Treepool/` also holds the files the new build wrote into it (`tadpoled.log` and its `.previous` files); they are harmless and may be removed by hand. An interrupted or colliding move can leave `Tadpole.pre-migrate/` (only new-build log, pid and lock files): inspect it and remove it by hand. If step 1 uninstalled the launchd agents, the rollback does not bring them back: after the old service is running, run `~/.tadpole/bin/treepool service install` and `~/.tadpole/bin/treepool app install-login` [unverified, launchd is not rehearsed]. A rehearsal of steps 0 to 5, 8 and this rollback on a scratch twin (three repositories, one paused, one with a half-made creation) passed and repeated [measured, 2026-12-08, findings in [#304](https://github.com/dills122/tadpole/issues/304)].

**Both-exist case:** if step 5 stopped at the refusal ("both exist", 3 rule 2, 7.5), the old directories were never moved, so there is nothing to move back. `back` prints STOP for each one; check that the old directory matches `$B` (service dir listing, `state-tree.txt`, marker hash), delete the new directory it names only after confirming it holds nothing but new-build files, then continue with the binaries below. Also check that no `Treepool/Tadpole` or `.git/treepool/tadpole` was created by an earlier unguarded `mv` (`ls`); if so remove that nested directory.

Checks: the same BEFORE comparisons as step 5 with the old CLI (`status.json`, `installed_at`, marker hash, `git status`); `shasum -a 256 ~/.tadpole/bin/treepool` appears in `$RB/SHA256`. If the new daemon wrote anything the old build cannot read, the snapshots in `$RB/Treepool.state` and `$RB/repo-treepool.state` are the fall-back (`mv` them into place after removing the renamed ones). After rollback the old build does not know `tadpole-managed` (rolled back above), `.tadpole-stage-*` leftovers or the new journal entries of any creation made while the new build ran; none were expected in the window because creates pass through to plain Git until step 5 finishes.

## 9. Sequencing: R1 runs alone

**Rule.** R1 is one PR, one worker, no other implementation worker running in `crates/`, `app/`, `scripts/`, `api/` or the living docs while it is open (the owner's order of 2026-12-07: wiring PRs merge, then the real end-to-end usability pass, then R1 alone, then packaging; [S97](../sources.md)). The orchestrator spawns **no new implementation worker** from the moment R1 is spawned until R1 is merged, and re-counts (section 0a) at spawn. Docs-only PRs that touch an allow-listed path may continue; any PR that adds a new file containing the name does not.

**Must be merged (or closed) before R1 starts.** As of 2026-12-08 on `297315b`: **no open pull request** (`gh pr list --state open` printed `[]`). Merged already and in the counts above: UI-0 (`TreepoolUI`, #250), UI-1 (window shell, #251), UI-2 (popover, #280), UI-POLISH-1 (#275), launchd agents and `restart` (#278), install date (#232), the numbers fix (#279), the app bundle script (#264), BO-6 and BO-7 (#272, #274), Gate 1e (#281). **Not yet in `main` and expected before R1** (all Swift or Rust code that adds names): **UI-3** Overview screen, **UI-4** Worktrees table and inspector, **UI-5** Cleanup screen, **UI-6** Space screen, **UI-7** removal and dialog sheets, **UI-8** attention and launchers rewrite, **UI-9** Settings form, **UI-10** keyboard, accessibility and appearance pass (design [section 5](../design/app-ui.md#5-staged-implementation-plan); backlog v2 UI items), and any worker branch the orchestrator's board still lists as open. The usability pass that precedes R1 may add fix PRs; they merge first. The orchestrator confirms "no open implementation PR and no live `ao/` worker branch that touches code" in the spawn brief; the 88 remote branches on 2026-12-08 are not that evidence (many are squash-merged leftovers, [brief](../brief.md#2026-12-08-remote-branch-cleanup-done-by-the-owner)).

**Must rebase after R1** (they are blocked from merging until they rebase onto R1, and their authors change `Treepool*` to `Tadpole*` in imports, target names and test directories, and `treepool` to `tadpole` in commands and paths): any UI item that was **open** when R1 merged (UI-3 to UI-10 in whatever order they stood), any Tier B follow-up, and any worker branch cut from a pre-R1 `main`. **T2c** (CR-DEPS-1 and CR-DEPS-2) and **T3** also edit `api/schema.json` and the goldens; they are gated on the owner's written approval, are unstarted, and if approved before R1 starts they merge first (R1 then edits by string, 1.1); if after, they rebase on R1 and use `"tadpole"`/`tadpole/0`. **6.1a packaging** starts only after R1 merges (it needs the final names and the bundle identity). The orchestrator tells each blocked worker which side of R1 it is on.

**Do not do in the R1 PR:** the live cut-over (section 8), any change to launchd, a shell file or the owner's Git config, a published artifact, a CI workflow edit, a behaviour change, a new frozen-schema value. If a step needs one, stop and report (charter hard stops).
