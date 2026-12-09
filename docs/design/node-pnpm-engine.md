> **Names note (2026-12-08, R1).** Product, program, crate and file names in this document are as of its date. The product, the programs and the crates are now called Tadpole (`tadpole`, `tadpoled`, `tadpole-*`); the current names are in [naming.md](../naming.md).

# Node dependency sharing: a pinned pnpm engine in compatibility mode

2026-12-07 · worker NP-1, revision 2 · **a design note, not a build: nothing here is implemented** · authority: the owner's request of 2026-12-07 and two owner scope inputs relayed the same day (the spine below; "the bar is that the app installs, builds, runs and its tests pass; obscure features may fail and fall back"; the opt-in setup command) · related: [Tier B design](tier-b-dependency-sharing.md) (seed clone, parked), [Gate 1c](../gates/gate-1c.md), [node dependency spike](../gates/evidence/node-deps-spike.md).

**Revision note.** Revision 1 (commit `afb0735`, PR #134) judged the pnpm engine against "the tree is identical to the native install" and called it no-go. The owner has lowered the bar to **"works and runs normally"**, so that verdict is **superseded** here. Its measurements stand and are reused. Revision 1 stays in Git history.

**Labels** follow the [charter](../swarm-charter.md) section 7: **[measured]**, **[modeled]**, **[inferred]**, **[unverified]**, **[PROPOSED]**. Repository labels are local to this note ("G1c P1" is Gate 1c's koa repository). Census repositories are never named.

## 1. Result in one paragraph

**The owner's spine is worth testing, and one measurement is already in its favour.** On a fresh fixture, a pnpm tree built **out of tree** from an npm lockfile (`node-linker=hoisted`, clone import, scripts off) installed in one step, ran express, react-dom, TypeScript, ESLint and a mocha test, and `npm ls --all --offline` found nothing wrong with it and changed nothing (E-6 below, one fixture [measured]). What the spine cannot do, it must detect and hand back to the native manager. What is **not** yet known is the thing the owner's bar asks for: whether real repositories build, pass their tests and start on an engine tree. That is the first item (NB1), with its go/no-go list fixed in section 5 **before** any engine code exists. Two costs stay whatever the bar: the engine's store is a **second copy** of the dependency bytes next to the user's own checkout, so it saves nothing at 2 worktrees and only about 57% at 5 [modeled]; and tree sharing for **pnpm repositories** is better served by plain advice (the store on the same volume gives 89.5%, 82.1%, 51.6%, 5.0% less than plain Git [measured, [gate-1c.md](../gates/gate-1c.md) part (a)]) than by an engine.

## 2. The spine

```
detect native manager, style, version  ──unsure or unsupported──▶  plain behaviour (the user's own install)
        │ supported
        ▼
copy manifests + native lockfile into stage/ (outside the repo, same volume), strip packageManager
        ▼
pinned pnpm, flags only: import, then install --frozen-lockfile --ignore-scripts, hoisted, clone, Tadpole store
        ▼
sanity check (read-only, one)  ──fails──▶  discard stage, plain behaviour
        ▼
publish node_modules into the new worktree by exclusive rename; log the outcome
```

Rules that hold at every arrow: pnpm runs with its working directory in `stage/`, so **nothing is written into the user's repository** (pnpm's own import wrote only `pnpm-lock.yaml`, into its working directory [measured]); any refusal, failure, timeout or kill leaves the worktree as plain `git worktree add` leaves it; the existing Tier B mechanics (opt-in marker, shim hook, budget, exclusive-rename publication, [design sections 4.3, 5 and 6](tier-b-dependency-sharing.md)) are reused unchanged.

### 2.1 Detection matrix

| Signal | Reading | Decision |
|---|---|---|
| `package-lock.json` or `npm-shrinkwrap.json` with `lockfileVersion` 2 or 3 | npm 7 or later; the `packages` map lists every placement | **Supported** (npm profile) |
| Same, `lockfileVersion` 1 | npm 6 or older; no `packages` map | Fall back (the 6 npm-v1 corpus lockfiles are unevaluated; Gate 1c could not evaluate v1 either) |
| `yarn.lock` whose first lines say `# yarn lockfile v1` | yarn classic | **Supported** (yarn profile), without workspaces at first |
| `yarn.lock` with `__metadata:`, or `.yarnrc.yml`, or `.yarn/releases/` | yarn berry (PnP by default, plugins) | Fall back: **known unsupported** |
| `pnpm-lock.yaml` | pnpm repository | No engine; native pnpm; advice only (3.2) |
| `bun.lock` or `bun.lockb` | bun | Native; bun already clones [measured, spike] |
| Two lockfiles, or none | cannot tell | Fall back |
| `package.json` `packageManager` | `npm@x`, `yarn@1.x`, `yarn@>=2`, `pnpm@x`, `bun@x` | Must agree with the lockfile kind, else fall back. **Must be removed from the staged `package.json`**: with it present pnpm stops with `ERR_PNPM_OTHER_PM_EXPECTED`, exit 1 (E-5) [measured] |
| `engines.node` | a node range | Fall back if the node on `PATH` is outside it (native would warn; unsure is a fall-back) |
| corepack | only reads `packageManager`; Tadpole never calls it, and never needs the user's pnpm (2.3) | none |
| `workspaces` (npm or yarn), nested `package.json` roots | monorepo | Fall back at first: `pnpm import` failed on the spike's yarn workspace repository [measured]; npm workspaces untested [unverified]. Widened only by a passing NB1 case |
| `.npmrc` or `.yarnrc` with registry, scope, auth or `legacy-peer-deps` lines; a lockfile `resolved` host other than the public registry; git, `file:` or tarball dependencies | private or exotic sources | Fall back; Tadpole never reads the user's registry configuration (Tier B contract C4) |
| Any installed package declaring `install`, `preinstall`, `postinstall` or a `binding.gyp` | native build or generated files, which `--ignore-scripts` would skip | Fall back, except [PROPOSED] an allow-list of `fsevents` and `esbuild` to be settled by NB1 (they refused 13 of 18 public repositories under Gate 1c's rule) |

### 2.2 pnpm settings per detected manager, and what it cannot replicate

All settings are passed as **flags** (E-2: the environment spelling changes between pnpm versions, and the wrong one silently uses the user's own store).

| | npm profile (lockfile v2 or v3) | yarn classic profile |
|---|---|---|
| Layout | `--config.node-linker=hoisted` (flat like npm); not `shamefully-hoist`, which only adds symlinks to the isolated layout | same |
| Import | `--config.package-import-method=clone` (never `auto`: it can fall back to hardlinks, and a hardlinked file written by the user's later install would change the store for every worktree [inferred]); 0 multiply-linked files in E-6 | same |
| Versions | `--frozen-lockfile` on a lockfile produced by `pnpm import` with `--config.minimum-release-age=0`, so pnpm does not prefer older releases than the native lockfile names (E-4) | same, from `yarn.lock` |
| Peers | pnpm's defaults (`auto-install-peers=true`) are close to npm 7's; a difference is caught by the sanity check or by NB1 | n/a (yarn classic does not install peers) |
| Scripts | `--ignore-scripts` always | same |
| Bins | pnpm links the bins of **direct** dependencies (3 entries in E-6, relative symlinks); npm also links bins of hoisted transitive packages (3 only in npm's, 2 only in pnpm's on the spike's repository [measured]). A script that calls a transitive bin may fail on the engine tree | same [inferred] |

**What pnpm cannot replicate, so detection must fall back or the user's later install must repair [known unsupported, not engineered around]:** the hidden `node_modules/.package-lock.json` (absent on an engine tree; the user's first `npm install` plans 21 changes of 217 packages on E-6's fixture and **creates** that file, then the tree is npm's [measured]); yarn PnP and berry plugins; install-script outputs; npm `overrides`, `resolutions` and `patch-package` behaviour [inferred; the sanity check S1 sees a version that left the lockfile]; peer-set differences that give a package two module identities (59 peer-suffixed snapshots on the revision-1 fixture; the consequence is [inferred]); workspace links; `npm ci`, which wipes the tree and loses the saving harmlessly.

### 2.3 The pinned pnpm

Tadpole **bundles one pnpm, pinned by exact version and by the SHA-256 of the file**, as a self-contained executable inside the app (pnpm ships such a build [documented, not checked here]). It never uses a pnpm found on `PATH` and never needs the user's node, because scripts are off. The pinned version and hash are written in the source, recorded in every event, and changed only by a Tadpole release after NB1 passes on the new version. This answers E-2 (one fixed spelling to test), E-5 (one fixed `packageManager` rule) and the minimum-release-age default (which can change in any pnpm release). **Bundling and notarising a helper binary is a signing and publishing step, which is an owner decision (Q2).**

### 2.4 The one sanity check, read-only, no tree comparison

After install and before publication, in `stage/`:

* **S1 (lockfile level, no process):** every (name, version) in the generated `pnpm-lock.yaml` also appears in the native lockfile, so nothing the user never locked is installed. Holds in E-4 with the flag (0 versions only in pnpm's; pnpm installed 217 of the lockfile's 218 and dropped one nested duplicate); fails without it (2 versions only in pnpm's).
* **S2 (tree level, no process):** each dependency declared in each `package.json` is present in `node_modules` at a version that satisfies its range.

After publication, for npm only, `npm ls --all --offline` is run as a cross-check: it exited 0, reported no problem and **changed nothing** on E-6's tree (file count and dot entries equal before and after) [measured, one fixture]. `npm install --dry-run` is **not** used: on the same tree it created `node_modules/.package-lock.json` [measured; Gate 1c saw it rewrite the file on G1c P4].

## 3. The options, tested against the spine

| | What | Per manager (npm, yarn classic / berry / bun / pnpm) | Verdict under "works and runs normally" |
|---|---|---|---|
| **A** | Detect and advise: read lockfile, `.modules.yaml` `storeDir`, device ids; say what is shared | all five: information only | **Go**, S. Definite pnpm advice (store on another volume gives 24.7%, 13.2%, 15.0% against 89.5%, 82.1%, 51.6% [measured, G1b and G1c]) |
| **A+** | `tadpole node setup`: explicit, opt-in help to integrate a project with the setup (3.2) | pnpm repos and fall-back cases | **Go**, M, off unless the user runs it |
| **B (the spine)** | Section 2 | npm, yarn classic: engine. berry, bun: native. pnpm: native + A | **Test first (NB1).** One fixture works; real repositories unmeasured |
| **C** | Seed clone of the user's own install ([Tier B](tier-b-dependency-sharing.md)) | npm, yarn classic only | **Parked** by Gate 1c's rule; 93.1% to 97.8% bytes saved on 5 qualifying repositories; repairable (`npm ls` only, scripts policy) |
| **D** | Own content store and materializer, no pnpm | npm only | Later, L; it is the only variant that reproduces npm's layout exactly, which the lowered bar no longer demands |

**How B compares with C under the new bar.** B needs **no prior install**, works across repositories (one store per volume), and can be built from a lockfile alone; C needs the user's own installed tree and shares extents with it, so it needs no network and saves more at every N (table below). B's costs: the network (every package once per volume, from the lockfile's `resolved` URLs), a bundled binary, and the known-unsupported list.

**Disk [modeled].** `D` is one install's dependency bytes, N counts worktrees including the user's main checkout, `f = 3.5%` is a clone's directory metadata ([Tier B design, section 9](tier-b-dependency-sharing.md)). Plain Git `N x D`; B `D + D + (N-1) f D` (the main checkout is the user's private copy; the store holds the union once, an upper bound); C `D + (N-1) f D + f D`.

| N | Plain | B, less than plain | C, less than plain |
|---|---|---|---|
| 2 | 2.00 D | **-1.8%** | 46.5% |
| 3 | 3.00 D | 31.0% | 63.2% |
| 5 | 5.00 D | 57.2% | 76.5% |
| 10 | 10.00 D | 76.9% | 86.5% |

### 3.1 Evidence behind the spine

| # | Question | Result |
|---|---|---|
| E-1 | Does `pnpm import` keep the lockfile's versions? (pnpm 12.26.0, npm 10.9.9, node 22.23.3; fixture of 7 direct dependencies; one fixture, public packages, scripts off) | **No by default**: 4 of 482 versions differ (`accepts`, `caniuse-lite`, `electron-to-chromium`, `negotiator`), pnpm always the older; two were published within hours of the run [measured]; the spike's census repository showed 27 and 50 [measured, spike M3] |
| E-2 | Which environment variable sets pnpm 12's store? | `PNPM_CONFIG_STORE_DIR` and `--store-dir` work; `npm_config_store_dir` and `PNPM_STORE_DIR` are **ignored**. pnpm 10.13.1 honoured `npm_config_store_dir` [measured, spike M2] |
| E-3 | A later `pnpm install` against another store | The installed packages are **removed** ("modules directory ... has to be recreated. Unexpected store location") and, with `--offline` and an empty store, it ends with `ERR_PNPM_NO_OFFLINE_TARBALL`, exit 1 [measured]. So pnpm-built trees are tied to their store: another reason pnpm repos stay native |
| E-4 | Can the drift be switched off? (second fixture: 5 direct dependencies, 218 name@version in the npm lockfile) | Default: pnpm resolves 217, **3 differ** (`accepts`, `negotiator` older in pnpm; `minimatch` 5.1.9 only in npm). With `--config.minimum-release-age=0`: **1 differs** (`minimatch` 5.1.9, a nested duplicate pnpm did not need); 0 versions only in pnpm [measured]. That the cause is a release-age delay is [inferred] from the flag's effect |
| E-5 | `packageManager: "npm@10.9.9"` in the manifest | `ERR_PNPM_OTHER_PM_EXPECTED`, exit 1, before any work [measured] |
| E-6 | Does an out-of-tree hoisted tree work? (E-4's fixture, `pnpm install --frozen-lockfile --ignore-scripts --config.node-linker=hoisted --config.package-import-method=clone --config.minimum-release-age=0`, store and cache inside the throwaway directory, read back first) | Installed with no error (**no time claimed**; the machine was loaded). 101 top-level entries; **0** multiply-linked files; `.bin` holds 3 relative symlinks (the 3 direct tools); pnpm added `.modules.yaml`, `.pnpm/` (one 56 KiB `lock.yaml`) and `.pnpm-workspace-state-v1.json`; **the staging path appears in exactly one file** (the workspace state), not in `.bin` or `.modules.yaml`, which names the store. Runs: `require('express')` 4.19.2; react-dom `renderToString` printed `<p>hi</p>`; `tsc` 5.4.5; `eslint` v8.57.0; one mocha test passed. `npm ls --all --offline`: exit 0, 0 problem keywords, **no file added or removed**. `npm install --dry-run --offline`: "added 12, removed 6, changed 3" and it **created** `node_modules/.package-lock.json` [measured, one fixture] |

**Incident (revision 1, kept for the record).** My first store-mismatch run set `HOME` and `npm_config_store_dir`, which pnpm 12 ignores, so it **read and registered a project in the machine's default pnpm store** (one `projects/` symlink, removed; one `dir-clone-cache` entry, left; the SQLite index write-ahead file touched; no package file changed as far as I can tell). That is what E-2 discovered. The run for revision 2 read the store path back first, and the default store's project count, cache-entry count and index write-ahead timestamp were **equal before and after** [measured]. Lesson written into the design: a pnpm process may start only after `pnpm store path` and `pnpm config get cache-dir`, given the flags Tadpole will pass, read back as Tadpole's own directories. Revision 1 made three small public-registry fetches and revision 2 a few more (a lockfile-only npm run, two `pnpm import` runs, one install of about 217 packages), all in one throwaway directory each; that exceeds "one fetch per image", and no image was used.

### 3.2 Option A+: `tadpole node setup` (owner idea)

An **explicit command the user runs and confirms**; Tadpole never runs it and never changes a repository by itself.

* **Default is advice:** it prints what it found (manager, lockfile kind, whether the engine would apply or fall back and why, pnpm store location against the worktree volume) and the exact text it proposes. A second step, `--apply`, asks for a typed `yes` per file and then writes.
* **What it may write [PROPOSED], tracked files the user then commits or discards:** (1) for a **pnpm repository** whose store is on another volume: a `storeDir` line in `pnpm-workspace.yaml` pointing at a same-volume path, which is the measured lever (24.7% to 89.5% on G1c R3); that pnpm 12 honours it there is [unverified] (E-2 tested only the flag and the environment variable); (2) for an npm or yarn classic repository that would **fall back** for one fixable reason (for example a `packageManager` field disagreeing with the lockfile): the one-line correction. It never changes the package manager, the lockfile, `package.json` dependencies or `.npmrc` registry lines, and it **writes nothing for the engine to work**: the engine needs no repository file by design.
* **Undo:** it records, outside the repository (`<git common dir>/treepool/setup.json`), each file, its hash before and its hash after. `tadpole node setup --undo` restores the file only if its hash still equals the recorded "after" hash, otherwise it prints the diff and stops. Because the change is in a tracked file, `git diff` and `git checkout -- <file>` are an equally good undo. It never commits.
* **When worth offering:** a pnpm repository whose store is on another volume (a measured, large saving); or a repository that falls back for a reason the command can fix. In every other case there is nothing to offer, and the app says so. Not worth a prompt for repositories already sharing (bun, same-volume pnpm).

## 4. Store, security and failure

* **Store location.** One Tadpole store per volume that holds worktrees ([PROPOSED] a Tadpole directory on that volume; per repository inside `<git common dir>/treepool/deps/store` where the volume root is not writable, which loses cross-repository sharing). Mode 0700. The store path is read back before every run (3.1).
* **GC and removal.** `pnpm store prune` frees what no registered project references (pnpm registers each project with a symlink under the store's `projects/` [measured]); or Tadpole keeps its own reference list. Evict oldest first below the low-space floor; delete on repository removal; show the bytes on the Space screen. Deleting the store makes the next worktree pay the network again.
* **Network.** Every package once per volume from the lockfile's `resolved` URLs. Public registry only (2.1); no token is ever read or sent.
* **Security.** `--ignore-scripts` always; integrity of each tarball is checked by pnpm against the lockfile; nothing from the user's registry configuration is read; the pinned binary's hash is verified before every run.
* **Fallback.** Everything happens in `stage/`; publication is one exclusive rename; any failure, refusal, timeout or kill leaves the worktree as plain creation does, and the hook never changes `git worktree add`'s output or exit status ([Tier B design, section 5](tier-b-dependency-sharing.md)).

## 5. Recommendation and the go/no-go tests, fixed before any build

Build nothing until **NB1** has run. NB1 is the owner's list, per repository, on the repositories Gate 1c already qualified for npm (G1c P1 koa, P2 yargs, P3 commander, P4 jsdom; declared build commands in [gate-1c.md](../gates/gate-1c.md)) plus **named yarn classic repositories that detection admits, i.e. without workspaces**: `dills122/hd-keyring` (24 tracked files, root `prepare` script only) and `webpack/webpack` (the stress case; its `prepare` and gyp entries must be read first and it may be refused by the scripts row), both from the [corpus manifest](../spikes/corpus/manifest-table.md). G1c P6 (pug) is a yarn classic **workspace** repository: it is run only to confirm that detection falls back on it, and it counts for nothing toward Go. For each, in a disposable image with the store inside the image, scripts off, one fetch per repository per image, **the user's real stores, caches and configuration never opened**, run the same four checks on a **native install** and on an **engine tree**:

| Check | Pass |
|---|---|
| 1. Dependencies present | S1 and S2 of 2.4 pass |
| 2. Build | the repository's declared build exits 0 on the engine tree wherever it exits 0 on the native tree |
| 3. Tests | the repository's declared test command passes on the engine tree wherever it passes on the native tree |
| 4. App starts | the declared start or dev command, or a require-and-render smoke of the package's entry point where there is none, runs where it runs natively |

**Go** only if (a) every **admitted** repository (one that detection sends to the engine) that passes natively passes all four on the engine tree, **or** the one failing cause is a feature detection can see and that is added to the fall-back list (that is how "known unsupported" is made); a repository that detection sends back to the native manager satisfies nothing; (a2) **each profile in the spine, npm and yarn classic, has at least one admitted repository that passes all four checks on the engine tree**, and a profile with none is **dropped from the spine** (it falls back for every repository) and the note is corrected; (b) the saving, by free-space delta with the store counted once, is **at least 50% at 5 worktrees** on at least 2 admitted repositories [modeled 57.2%, thin]; (c) the real-store read-back guard never fires. **No-go** otherwise, and the owner is told. The thresholds are not changed after the run. **Measured:** E-1 to E-6. **Inferred:** that real repositories behave like the fixture, the disk table's `f` and the store-equals-D assumption. **Unverified:** everything about builds, tests and app starts on engine trees, timing, workspaces, peer-set effects, and the allow-list.

**Recommendation.** (1) Do A now (NA1). (2) Run NB1 (and nothing else on B). (3) Keep C parked; reopen it only if NB1 is no-go and the owner re-registers its rule with Gate 1c's corrections (`npm ls` only; a scripts policy). (4) A+ after NA1. (5) D after the MVP, only if layout fidelity turns out to matter.

## 6. Staged work

Sizes S (under a day), M (one to two days), L (three to five), rough [not measured]. Paths are proposals checked against the repository at `a23805f`; the orchestrator re-checks them before each spawn.

| Item | Stage | What | Owns | Depends on | Size |
|---|---|---|---|---|---|
| **NA1** | MVP, now | Definite pnpm store advice from `.modules.yaml` `storeDir` and device ids; no process spawned | `app/Sources/Space/DependencyDetection.swift`, `IgnoredScanner.swift`, `SpacePresentation.swift`, additions in `app/Tests/TreepoolSpaceTests/` | 4.6 (#122, merged) | S |
| **NB1** | Now, decides everything below | The go/no-go run of section 5 (a throwaway Python harness in the style of the node-deps spike; one fetch per repository per image; engine run by the version of pnpm that will be pinned) | `docs/spikes/node-pnpm/` (new), `docs/gates/evidence/np1.md` (new), `docs/gates/data/np1/` (new) | owner's Q1 and Q3; gate-1c data (merged) | M |
| **NS1** | After NA1 | `tadpole node setup` (3.2): advice, `--apply` with a typed confirmation per file, record, `--undo` | `crates/cli/src/node_setup.rs` (new; the exact path is confirmed against the merged CLI, one worker in `crates/cli/` at once), tests | NA1's detection rules | M |
| **NB2** | If NB1 is go | Detection and fall-back decision as a pure function over the matrix of 2.1, one table test per row | `crates/core/src/deps/detect.rs` and `deps/tests/detect.rs` (new), `pub mod deps;` in `crates/core/src/lib.rs` (exempt) | NB1; Tier B's T1a is **not built**, so this item carries the detection that T1a would | M |
| **NB3** | If NB1 is go | Pinned pnpm runner: flag set, store and cache read-back, staging, manifest copy with `packageManager` removed, S1 and S2, stripping of pnpm's state files [PROPOSED, untested], exclusive-rename publication, hardlink check | `crates/core/src/deps/engine.rs`, `deps/stage.rs`, `deps/tests/engine.rs` (new) | NB2; the owner's Q2 (the bundled binary) | L |
| **NB4** | If NB1 is go | Store lifecycle: location, prune, removal on repository removal and release, eviction at the low-space floor, bytes in the Space screen | `crates/core/src/deps/store.rs` (new), `crates/daemon/src/space_report.rs` (additions), `crates/daemon/src/remove.rs` and `leave.rs` (one hook each) | NB3 | M |
| **NB5** | If NB1 is go | Shim hook and opt-in marker (Tier B's T2a, choosing the engine) | `crates/git-shim/src/deps_hook.rs` (new), one call site in `handler.rs` | NB3 | M |
| **NB6** | If NB1 is go, **frozen files** | The `deps_share` setting and reporting fields (Tier B's CR-DEPS-1 and CR-DEPS-2), only with the owner's written approval at a gate window | `api/schema.json`, `api/golden/*`, daemon settings, `app/Sources/Client/Models.swift` | NB5; owner approval | L |
| **ND1, ND2** | Later, not MVP | Own store and own npm materializer (no pnpm) | `crates/core/src/deps/cas/`, `deps/materialize/` (new) | NB1 result | L + L |

NA1 and NB1 can run together now (disjoint paths). Nothing else starts without NB1.

## 7. Open owner questions

> **Decided 2026-12-08 (owner, [brief](../brief.md#2026-12-08-owner-decisions-2026-12-08-cleanup-default-t2c-rust-vfs-ci-old-branches-design-record-e7-brand-signing-ui-wording), [#189](https://github.com/dills122/tadpole/issues/189)): Q1 to Q7 are moot.** NB1 ran and was NO-GO and the pnpm engine is on hold ([brief](../brief.md#2026-12-08-node-dependencies-no-own-package-manager-seed-clone-chosen-pnpm-engine-on-hold)), so none of these needs an answer now. They are kept as written and would be asked again if the engine is restarted. Q6 (default off, opt-in marker) matches what Tier B built.

| # | Question | Recommendation |
|---|---|---|
| **Q1** | Run NB1 (it needs one network fetch per repository per image, as the owner's [S93](../sources.md) allowance and Gate 1c's approval O5 allowed)? | Yes |
| **Q2** | May Tadpole bundle and notarise a pinned pnpm executable inside the app? (signing and publishing are hard stops until the owner approves) | Yes, if NB1 is go; ask again with the exact version and hash |
| **Q3** | Scripts policy for the engine: fall back for any install script (recommended), allow-list `fsevents` and `esbuild` after NB1 measures them, or run scripts in staging (not recommended: outputs embed the staging path) | Fall back; allow-list only with NB1 evidence |
| **Q4** | Private registries: refuse (recommended) or read the user's registry configuration (Tier B's C4 says never) | Refuse |
| **Q5** | A+ writes tracked files only on `--apply` with a typed confirmation, and only the two cases in 3.2: acceptable? | Yes |
| **Q6** | Default for the pilot: off, opt-in marker (as Tier B's O1) | Off |
| **Q7** | The incident in 3.1: a research run opened the machine's default pnpm store; anything wanted beyond what is recorded? | None needed |

## 8. Not done

No benchmark, no timing, no install with scripts on, no private repository, no code, no image. Each experiment is one fixture. The raw outputs of E-1 to E-6 were deleted with their throwaway directories, so those numbers are [measured] by these runs but cannot be re-checked from the repository (NB1 re-measures what matters). `docs/brief.md` and `docs/sources.md` are not edited (not owned paths); the orchestrator should record the owner's answers to Q1 to Q7 where decisions are recorded.
