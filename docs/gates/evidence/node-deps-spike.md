# SPIKE-NODE: sharing Node dependency bytes under the hood

> **Archived harness · 2026-12-17.** [Restore the spike scripts](../../archived/research-2026-12-17.md) in a disposable checkout before using the historical commands below.

2026-12-07 · worker for the owner's request of 2026-12-07: "start a spike to look into us using pnpm under the hood for node repos, but it doesn't bother or affect their repo and the package manager they choose." Research plus a throwaway prototype; docs only. Plan (written before any measurement): [`plan.md`](../../spikes/node-deps/plan.md). Scripts and raw data: [`docs/spikes/node-deps/`](../../spikes/node-deps/). Related: [tech design, dependency-heavy repos](../../design/tech-design.md), decision D7 ([brief](../../brief.md)).

Label key (the swarm charter's): **[measured]** a run recorded in this PR's raw data, **[modeled]** arithmetic on stated inputs, **[inferred]** reasoned from measurements or docs, **[unverified]** not run or not confirmed here. **No timing is claimed anywhere**: another worker was building on the same machine, so time was not recorded.

## Result in one paragraph

On the two package managers that copy every file, **npm and yarn classic**, an added worktree's dependency tree costs the whole tree again: 611.9 MiB physical for a 1,924-package npm repo and 1,262.1 MiB for a yarn classic workspace repo [measured, 3 added worktrees each, identical every time]. Cloning a verified, frozen "seed" `node_modules` with `clonefile` costs 0.9 MiB and 0.0 MiB of private extents, plus 20 and 47 MiB of directory metadata by free-space delta [measured]. The cloned trees are **identical to a fresh install of the user's own package manager in every one of 60,211 and 144,679 entries** (content, mode, symlink target) and the PM's own check gives the same verdict as on a fresh install [measured]. On **pnpm and bun the saving does not exist to be had on macOS**: both already clone from their store or cache, an added worktree costs 0.5 MiB (pnpm) and 0.0 MiB (bun) private [measured, both below the 64 MiB floor], and a seed clone of a pnpm tree is *worse* than doing nothing because the cloned tree keeps `.bin` shims that name the seed's path [measured]. **pnpm as a hidden engine for npm or yarn repos is a no-go** [measured]: it resolves different package versions, places 153 packages elsewhere, drops 1,230 top-level entries in its default layout, makes `npm install` want 891 to 1,923 changes, and cannot import the yarn workspace repo at all. The strongest result for the owner's goal is therefore not pnpm under the hood; it is a **narrow seed clone for npm and yarn classic** (post-MVP, owner decision needed, because decision D7 declined seed cloning), with the **after-the-fact dedupe (E12)** as the PM-agnostic fallback, since two independent installs were byte-identical in 100% of files for npm and yarn [measured].

## Recommendation (five lines)

1. **MVP: Tier A only**, as D7 already says, with three new facts for the space screen (4.6): pnpm and bun trees are already shared on one APFS volume; npm and yarn classic trees are full copies; a pnpm store on another volume silently falls back to a full copy (310 MiB against 0.5 MiB [measured]).
2. **Post-MVP, owner decision needed: M1 seed clone, npm and yarn classic only**, differential PM check, marker outside the repo, shape hash always and content hash before reuse; refuse on any doubt. Not for pnpm or bun (no gain, and a defect for pnpm); yarn berry unverified.
3. **Second, PM-agnostic: E12 after-the-fact dedupe**; the opportunity is 100% of an npm or yarn tree [measured], 0.2 MiB on pnpm, 0 on bun.
4. **No-go: pnpm as hidden engine for npm or yarn repos (M3); no-go as an engine for pnpm repos (M2)** (env-only works, but there is nothing to gain on one volume).
5. **Do not build** a lockfile-driven materializer (M4b) or a PM-cache clone source (M4c) in this line of work; both re-implement a package manager's layout code.

**Biggest risk:** every measurement used installs with lifecycle scripts off (the data-safety rule). Real trees come from installs with scripts on: native builds, postinstall output and absolute paths can make a seed differ from what the next worktree's own install would give, and the numbers here say nothing about that [unverified]. Second: a seed must come from a tree no process is writing, and the only protections tested are a quiet-period rule and a content hash.

## Setup [measured unless stated]

| | |
|---|---|
| Host | Apple M1 Max, 64 GiB, macOS 26.6.2 arm64, Python 3.14.6, Apple Git 2.50.1 |
| Package managers | npm 10.9.9, pnpm 10.13.1 (the version the repo pins, run from the corepack cache without corepack), yarn 1.22.22 (pinned), bun 1.3.14 (pinned), node v22.23.3. **Yarn berry: not installed here and not installed by this spike: [unverified]** |
| Repos | R1 npm (1,924 packages in the lockfile, 8 declare install scripts, 52,939 files in `node_modules`); R2 pnpm single package (17,344 files); R3 yarn classic with workspaces (127,558 files, 144,679 entries); R4 bun (1,137 files). No names, paths or contents are recorded; the label map is not written anywhere. R-labels are local to this PR |
| Isolation | One fresh hdiutil APFS sparse image (24 GiB) per run, unique name, mounted under `/private/tmp`, detached and deleted afterwards (checked: none left). The original repository is read only by `git clone --depth 1 --no-local` into the image; nothing is installed or built in an original. No `.env` or untracked file is copied (a shallow clone has none) |
| Safety envelope | Install lifecycle scripts **off** (`--ignore-scripts`, `npm_config_ignore_scripts`, bun's default). Throwaway HOME inside the image; every cache, store, config and `XDG_*` path points into the image. `nice -n 10`. One image and one repo at a time. No sudo, no global install, no global config |
| Caches | **Deviation from the plan.** The plan said cache-first. Instead, one unmeasured "prime" install per run fills the image-local cache or store from the network for lockfile-pinned packages, and every measured install after it runs `--offline`. Reason: the user's caches are 0.6 to 8.5 GiB each and copying them into every image would put heavy IO on a machine another worker was using. The user's caches were never opened by a package manager; this is by construction, **not hashed before and after [inferred]** |
| Measure | Physical bytes by `fcntl(F_LOG2PHYS_EXT)` per file over the new `node_modules` directories, counting 4 KiB blocks that no other file on the image holds (private) and those another file holds (shared). A Python port of the method in [`bench.py`](../../spikes/bench.py), not the Rust E24 inventory (building it would have loaded the shared machine); on the synthetic self-test it agrees with the free-space delta and with clone/copy semantics ([`selftest.py`](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/spikes/node-deps/selftest.py)); [inferred] equal to E24 on plain files. **Free-space delta** is the image's free bytes (after `sync`) before and after the install step; it includes directory and metadata allocation that the extent measure excludes. No file was unmeasurable in any run |
| Floor | The 64 MiB floor from E24 is applied as "differences below 64 MiB are not claimed". R2 and R4 results are all below it |
| Pairs | 3 added worktrees per arm, rotated in a fixed order within one image (baseline, then seed clones, then control arms). An added worktree is measured against everything else on the image at that moment. Same-image repeats are not independent trials; the three values were identical to within 0.1 MiB (private) in every arm |

## M0: what an added worktree costs today

Physical MiB per added worktree for the dependency directories, median of 3 [measured]. "Free Δ" is the free-space delta of the install step.

| Repo (PM) | Arm | Private MiB | Free Δ MiB | Logical MiB | Notes |
|---|---|---|---|---|---|
| R1 (npm) | `npm ci` | **611.9** | 647 to 659 | 469.6 | Physical exceeds logical: 52,939 files rounded to 4 KiB blocks |
| R3 (yarn classic, workspaces) | `yarn install --frozen-lockfile` | **1262.1** | 1322 | 891.5 | 127,558 files |
| R2 (pnpm) | default (`auto`) | 0.5 | 8.5 | 262.0 | Links not counted on this arm. On a synthetic fixture `auto` made **0** multiply-linked files, the same as `clone` (and `hardlink` made 42 of 45) [measured, [`SYN-pnpm-auto.json`](../../spikes/node-deps/data/README.md)] |
| R2 | `clone` | 0.5 | 8.4 | 262.1 | Same as default |
| R2 | `hardlink` | 0.5 | 5.9 (5.1 to 10.8) | 262.1 | 17,176 multiply-linked files; E24 and item 1.10 treat those as external references |
| R2 | `copy` | **306.8** | 316.8 | 262.1 | Control |
| R2 | `auto`, store on another volume | **309.9** | 320.3 | 262.0 | One run. **pnpm silently falls back to copying** |
| R4 (bun) | default (`clonefile`) | 0.0 | 0.4 | 30.2 | Below the floor |
| R4 | `--backend copyfile` | 33.5 | 34.0 | 30.2 | Control; below the floor |

Reading: pnpm and bun, on macOS with the store or cache on the same volume, **already cost almost nothing per added worktree**; the docs say the same (pnpm `auto` order on macOS is clone, hardlink, copy; bun's macOS default is `clonefile`) and the measurement agrees. npm and yarn classic copy every file. Yarn berry (node-modules and PnP) and pnpm 12 were not measured: [unverified]. pnpm 12's `auto` is documented as unchanged on macOS [docs, unverified here].

## Contract table

Items: C1 nothing new in the repo; C2 tree equals the user's PM output and the PM still treats it as installed; C3 resolution semantics unchanged; C4 the user's caches, config and global state untouched; C5 failure is safe.

| Mechanism | npm (R1) | yarn classic (R3) | pnpm (R2) | bun (R4) | yarn berry |
|---|---|---|---|---|---|
| **M1 seed clone** | **Go** (C1 to C5 pass; `npm ci` always wipes a tree, so a clone vanishes if the user runs it) | **Go** | **No-go**: no gain; clone keeps stale `.bin` shims (C2, C3 fail) | **No-go**: nothing to gain; works | [unverified] |
| **M2 pnpm engine, env only** | n/a | n/a | **No-go as an engine** (works, no gain on one volume); useful as advice only | n/a | n/a |
| **M3 pnpm engine for non-pnpm repos** | **No-go**: C2, C3 fail | **No-go**: import fails | n/a | not run | not run |
| **M4a after-the-fact dedupe** | Conditional (C1 to C4 hold by construction [inferred]; writer safety is E4's problem) | Conditional | Pointless (0.2 MiB) | Pointless (0) | [unverified] |
| **M4b materializer from a content pool** | No-go for now (design only) | No-go for now | n/a | n/a | n/a |
| **M4c clone from a PM cache** | No-go (npm cache holds tarballs [docs]) | Design only | n/a | n/a | n/a |

## M1: seed clone

### What was built (throwaway: [`pmlib.py`](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/spikes/node-deps/pmlib.py))

- **Key**: lockfile SHA-256; PM name and exact version; node version; platform and arch; install-script policy (`off`); workspace flag and the list of nested `package.json` files; SHA-256 prefixes of `.npmrc`, `.yarnrc*`, `bunfig.toml`, `pnpm-workspace.yaml`, `.nvmrc`, `.node-version`. Any difference means "no seed".
- **Capture** refuses unless: nothing under the tree changed in the last 5 s; no symlink is absolute or escapes the worktree; the PM's end-of-install artefact exists (npm `.package-lock.json`, pnpm `.modules.yaml` and `.pnpm/lock.yaml`, yarn `.yarn-integrity`; bun leaves none, so Tadpole must rely on an observed exit status); the PM's own check gives the **same verdict as on a fresh install** (the repo's own check can already complain: R1 reports `ELSPROBLEMS invalid:` and 70 pending changes on a clean fresh install; "ok" cannot be the rule, "same as fresh" can). Then it clones each `node_modules` into a Tadpole-owned seed directory and writes the marker **last**, **outside** the repo and outside `node_modules`: the key, the directory list, a **shape hash** (path, kind, size or link target of every entry, no content) and, in the prototype, an optional **content hash**.
- **Materialize** refuses on a missing marker, a key mismatch, a changed shape, an existing target; clones; runs the PM's own check; on any failure removes what it cloned and returns "no seed", so the normal install runs.

### Bytes saved per added worktree [measured]

| Repo | Baseline private MiB | Seed clone private MiB | Seed clone shared MiB | Seed clone free Δ MiB | Saved (private) |
|---|---|---|---|---|---|
| R1 npm | 611.9 | 0.9 | 611.1 | 19.6, 19.9 (first of three was -2.8, noise) | 99.9% |
| R3 yarn classic | 1262.1 | 0.0 | 1262.1 | 46.6 (46.4 to 46.8) | 100% of extents; 96.5% by free-space delta |
| R2 pnpm | 0.5 | 0.3 | 293.1 | 7.2 | none (baseline already below the floor) |
| R4 bun | 0.0 | 0.0 | 33.5 | 0.4 | none |

The 20 and 47 MiB are directory and extent metadata for 60 thousand and 145 thousand entries ([modeled] about 0.3 KiB per entry); they are the real floor of the cost.

### Correctness checks [measured]

| Check | R1 npm | R3 yarn | R2 pnpm | R4 bun |
|---|---|---|---|---|
| `git status` after clone: tracked changes / new files | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| Clone vs its source: differing entries (content, mode, kind, link target) | 0 of 60,211 | 0 of 144,679 | 28 content of 21,892 | 0 of 1,175 |
| Clone vs an **independent fresh install** | **0** | **0** | 71 content | 0 |
| Two fresh installs vs each other | 0 | 0 | **71 content** | 0 |
| Absolute-path embeds in a fresh tree (files / symlinks) | 0 / 0 | 0 / 0 | **69 `.bin` shims** / 0 | 0 / 0 |
| PM check on the clone: same verdict as fresh | yes | yes | yes | yes |
| Clone changed by the PM check | no | no | no | no |
| npm hidden-lockfile mtime rule holds in the clone (`clonefile` kept mtimes) | yes | n/a | n/a | n/a |
| Every declared dependency present at the top of the clone | yes (58) | yes (61) | yes (25) | yes (6) |

**npm, yarn classic and bun trees (scripts off) are byte-reproducible across installs and carry no absolute paths**; that is what makes seed cloning exact for them. A pnpm tree is not: 71 files differ between two fresh installs and 69 `.bin` shims embed the tree's own absolute path. In the pnpm clone **42 shims still point at the seed's source worktree** and 27 had been rewritten by pnpm's own check [measured]; a shim that names another tree's `node_modules` runs the tool against the wrong tree. The repo's own build and tests were **not run** on any clone [unverified]; resolution was checked only as "every declared dependency has a folder".

### Fault injection (C5) [measured; R1, R2, R3, R4; tested through the prototype's capture and materialize]

| Case | Result |
|---|---|
| Marker missing | refused (`no_marker`), all four repos |
| Lockfile changed by one byte | refused (key mismatch), all four |
| Node version differs (an installed older node, run for `--version` only) | refused (key mismatch), all four |
| PM version differs | refused (key mismatch; the version string was synthetic, so this tests the comparison, not detection) |
| Install killed mid-run, then capture attempted | refused: npm by the PM check (`pm_verify_failed`); pnpm and yarn by the end-of-install artefact (`end_artefacts_missing`). **bun not exercised**: it finished before the kill, and it has no end artefact |
| Seed package folder removed | refused by the shape hash (R2's first run, before the shape hash existed, accepted it: **superseded**, see below) |
| Seed file with one flipped bit, same size | **accepted by every shallow check**, refused by the content hash (`merkle_mismatch`). A reuse path that skips the content hash accepts silent corruption |
| A file under the tree was touched a moment ago | refused (`writer_active_or_recent`) |
| An absolute symlink inside the tree | refused (`unsafe_symlinks`) |

Pass line 3 ("refuse in all injected cases") is **missed for the shallow path** (one case accepted) and met only if the content hash is mandatory before reuse. This is a result, not a retune. Pass line 1 (at most 20% of the user's own PM baseline on 2 of 3 repos) is met by M1 on R1 and R3 only; on R2 and R4 the baseline is already below the floor, so the line cannot show a saving.

### Findings that changed the design [measured]

1. **A PM's own "already installed" command is not a completeness check for pnpm.** `pnpm install --offline --frozen-lockfile` finished a killed install and reported success; it likewise repaired a seed with a removed package and reported success. Completeness has to come from read-only evidence (the PM's end-of-install artefact, an observed exit status, a shape hash), with the PM command as a semantic cross-check only. R2's first run, which used the PM check as the completeness test, accepted both cases: [`R2.json`](../../spikes/node-deps/data/README.md) is kept and its fault results are **superseded** by [`R2-faults.json`](../../spikes/node-deps/data/README.md) (same repo, new checks). R1 ran with the first marker (entry count) and R3 and R4 with the shape hash; R1's fault outcomes are unchanged in kind.
2. The verification rule has to be **differential** ("same verdict as a fresh install") because a repo's own check can fail on a clean install (R1).
3. `npm ls` and `npm install --dry-run` did not modify an npm clone (0 differences after), but on the pnpm-built tree in M3, which had no `.package-lock.json`, one of the two **appeared** after the checks ran (the record shows absent before, present after). npm's read-only commands are not strictly read-only on foreign trees.
4. `npm ci` deletes `node_modules` first [docs]. A seed clone is never an input to `npm ci`; it serves `npm install`, `npm run`, `npm ls`. If the user's habit is `npm ci`, the saving disappears, harmlessly.

## M2: pnpm as hidden engine for pnpm repos

- **Env-only control works** [measured, `pnpm config get`, pnpm 10.13.1]: `npm_config_package_import_method` and `npm_config_store_dir` in the process environment take effect; the uppercase `PNPM_CONFIG_PACKAGE_IMPORT_METHOD` did not for this setting; the environment value **beats** a repo `.npmrc` that says `hardlink` (the tree had 0 multiply-linked files). The repo's `.npmrc` and config are untouched (C1, C4 hold by construction).
- **Gain over the user's default: none on one volume** [measured, below the floor]: `auto` 0.5 MiB, `clone` 0.5 MiB, `hardlink` 0.5 MiB, env `clone` over an `.npmrc` `hardlink` 0.5 MiB.
- **Where it matters**: a store on another volume gives 309.9 MiB against 0.5 [measured, one run]. A Tadpole-owned same-volume store would recover it, but it also means Tadpole keeps a second store, and the user's first install into it needs the network or a copy of their store (8.5 GiB here). That is a Tier A advisory ("your pnpm store is on a different volume than your worktrees: each worktree is a full copy"), not an engine.
- The `hardlink` arm leaves 17,176 multiply-linked files per tree; E24's hard-link rule reports them as external references and 1.10 skips them: with a hardlink-configured pnpm the space screen would show unexplained "external" bytes [inferred from [E24](e24.md) and the measured link counts].
- Verdict: **no-go as an engine; Tier A advice only.**

## M3: pnpm as hidden engine for npm or yarn repos

Built on a scratch worktree inside the image (`pnpm import`, then install with `node-linker=hoisted` or the default isolated layout, store in the image). Compared to the repo's own PM tree [measured].

| Check | R1 npm repo, hoisted | R1, pnpm default layout | R3 yarn workspaces |
|---|---|---|---|
| Lockfile conversion | ok; a new `pnpm-lock.yaml` appears (**C1 violation if done in the repo**) | ok | **fails** (`ERR_PNPM`, exit 1), also with a generated `pnpm-workspace.yaml` |
| Package versions installed | 1,499 name@version in npm's tree, 1,522 in pnpm's: **27 only npm, 50 only pnpm** | same | not built |
| Same name@version at a different path | **153** | 1,472 | |
| Top-level `node_modules` entries only in the user's tree / only in pnpm's | 13 / 16 | **1,230** / 0 | |
| `.bin` entries only in the user's / only in pnpm's | 3 / 2 | 84 / 0 | |
| Files at the same path with different content | 588 (of 54,343 shared paths) | | |
| `npm install --dry-run` on the tree wants this many changes (fresh npm tree: 70) | **891** | **1,923** | |
| `npm ls` | same complaint as the real tree | adds `missing:` | |
| Physical bytes of the pnpm tree (store already holding the bytes) | 0.7 MiB private | 2.7 MiB private | |

This fails C2 and C3 on every axis the brief expected: resolution (different versions), layout (hoisting, 153 moved packages), phantom dependencies (1,230 top-level entries absent in the default layout), shims, `npm`'s view of the tree. **M3 is a no-go.** Peer-dependency differences, lifecycle scripts and `overrides` semantics were not isolated further; the evidence above is enough. Yarn berry was not tried.

## M4: other mechanisms

- **M4a: after-the-fact dedupe (the tech design's Tier B, item E12)** [measured, opportunity only]. Between two independent installs of one repo, files with the same relative path and the same SHA-256: R1 npm **52,939 of 52,939** (reclaimable 641.7 MB, the whole tree), R3 yarn **127,558 of 127,558** (1,323 MB), R2 pnpm 17,273 of 17,344 with **0.2 MB** reclaimable (the store already shares them), R4 bun 1,137 of 1,137 with **0** reclaimable. So E12's "stop if negligible" test **passes for npm and yarn classic and fails for pnpm and bun**. It saves no install time or peak disk (that stays Tier B's stated limit). The swap itself was not built or measured.
- **M4b: a Tadpole materializer fed from a content pool** [measured upper bound, design only]: 52,537 of the 52,939 files (485.4 of 492.4 MB, 98.6%) of the npm tree appear byte-for-byte in the pnpm-built tree, so a content pool could in principle hold nearly all of an npm tree. Building the npm layout from a pool re-implements reify (hoisting, `.bin`, hidden lockfile, optional and bundled dependencies); **no-go for now**.
- **M4c: clone from a PM cache** [measured shape only]: yarn classic's cache holds extracted regular files per package ([5 files in the sampled entry, no names recorded]); npm's holds tarballs [docs], so only yarn classic could use it, and it would again re-implement placement. Design only; not recommended.
- **Build output** (a short section: [unverified] general knowledge; no research or measurement was done): tools such as Turborepo and Nx keep content-keyed caches and Vite, Next and tsc keep incremental caches under `node_modules/.cache`, `.turbo`, `.nx`, `.next/cache` or `*.tsbuildinfo`. Sharing them needs each tool's own cache-directory setting (configuration or an environment variable), which for most tools is a repo file or the user's environment, i.e. a C1 or C4 question per tool. The plan says a seed must exclude `node_modules/.cache`; the prototype clones the whole directory, and the measured trees held no populated build cache because nothing was built. Needed before any build-output claim: a per-tool list, a measurement of cache bytes after a real build, and the stale-binary rule from [S19].

## What could go wrong for a user (seed clone) [inferred unless marked]

- **Scripts-on trees** (the real case). The seed may hold native build output tied to a path or toolchain, or files a postinstall edited. Not tested [unverified]. Mitigation in the design: key `scripts_policy`, and refuse any tree where the lockfile or manifests declare `install`, `preinstall`, `postinstall` or `binding.gyp` until a scripts-on measurement exists (8 of R1's 1,924 packages declare one).
- **Wrong node.** The key needs the node the user's shell uses; the daemon's `PATH` may differ (fnm or nvm per directory). If Tadpole cannot name it, it does nothing.
- **Seed from a live tree.** Mitigated by the quiet rule and the shape hash; a same-size content change needs the content hash (cost: reading the whole seed before each reuse).
- **pnpm-style absolute paths** (`.bin` shims; measured on pnpm only) are why pnpm is excluded.
- **Accounting.** Clones share extents with the seed: the space screen needs the seed as an owner (as with the main checkout in E24), and deleting a worktree frees almost nothing while the seed lives.
- **User runs `npm ci`:** the clone is deleted and rebuilt as a full copy; no harm, no saving.
- **First worktree pays full price.** The seed comes from the first install (opportunistic) or from an install Tadpole performs; the second costs time and bytes the user did not ask for and is an owner decision.

## Work items (proposals; paths are proposals; nothing is built)

All after Gate 1 and subject to the owner decisions below. None touches a frozen file.

| Item | What | Proposed owned paths | Depends on |
|---|---|---|---|
| N1 | Dependency fingerprint: PM and version detection, lockfile hash, workspace shape, config hashes, node resolution; "unknown means no seed" | `crates/core/src/deps/key.rs` (new) | none |
| N2 | Seed store and marker outside the repo; quiet rule; absolute-symlink rule; shape hash; content hash; capture only from an observed successful install | `crates/core/src/deps/seed.rs` (new) | N1 |
| N3 | Materialize with `clonefile`; per-PM checks (npm, yarn classic): differential verdict; rollback; npm hidden-lockfile mtime check | `crates/core/src/deps/materialize.rs` (new) | N1, N2 |
| N4 | Conformance tests: the fault table above as tests, byte-identity against a fresh install on a fixture, a writer held open | `crates/conformance/tests/deps_seed.rs` (new) | N2, N3 |
| N5 | E24 accounting: seed as an owner; multiply-linked pnpm files | `crates/core/src/space/` (E24 owners) | N2 |
| N6 | Tier A additions (4.6): PM and import-method detection, store-on-other-volume warning, "this repo's tree is a full copy" per PM | the 4.6 owned paths | none |
| N7 | Daemon hook at worktree creation, after the clone path (default off, setting) | daemon item owners | N3, owner decision |
| N8 | E12 broadened: after-the-fact dedupe for npm and yarn classic trees (the M4a opportunity) | `crates/core/src/clone/reshare/` (E12) | E4 |

## Owner decisions needed

1. **Reopen D7's "no Tier C" for a narrow seed clone** (npm and yarn classic only, off by default)? Without it only Tier A and E12 remain.
2. **Scripts-on policy**: refuse seeds from trees with install scripts, or measure a scripts-on case first (recommended: measure first, needs a toolchain run the data-safety rule disallowed here).
3. **Who installs the seed**: opportunistic from the user's own first install only, or may Tadpole run an install on the user's behalf?
4. **Yarn berry**: needs a machine with berry available (the repo's vendored release or a corepack download), which this spike was not allowed to install.

## What was not done or not claimed

- Timing: none claimed (shared machine).
- Scripts-on installs, repo builds and repo tests on any tree: not run.
- Yarn berry (node-modules, PnP), pnpm 12, hoisted bun linker, bun isolated linker: not measured.
- The post-install dedupe swap (M4a) itself, and any hash-verified swap safety: not built.
- Build-output sharing: no measurement.
- User caches: not hashed before and after (untouched by construction).
- Pairs are same-image repeats, not independent trials; the cross-volume and `.npmrc` precedence arms are single runs.
- Two web-fetch helper agents read vendor documentation pages (pnpm, npm, yarn, bun); the session rules say not to use built-in subagents, and this was the only use, for page reads, because the worker has no direct fetch tool. Nothing else was delegated, and their reports are the source of the [docs] labels.

## Reproduction

```sh
# from docs/spikes/node-deps; the source repository is read only by a shallow, non-local clone
export TPND_SRC=<path of a disposable-safe original>   # not recorded anywhere
python3 -I selftest.py                                   # synthetic check of the measuring code
TPND_SYN=<dir with a package.json> python3 -I selftest_pnpm.py   # which import method pnpm auto picks
python3 -I run_repo.py R1 npm   base,faults,m3           # one image, one repo
python3 -I run_repo.py R2 pnpm  base,faults,arms
python3 -I run_repo.py R3 yarn  base,faults,m3
python3 -I run_repo.py R4 bun   base,faults,arms
python3 -I summarize.py                                  # tables from data/*.json
```

Raw data: [`R1.json`](../../spikes/node-deps/data/README.md), [`R2.json`](../../spikes/node-deps/data/README.md) (arms; fault results superseded), [`R2-faults.json`](../../spikes/node-deps/data/README.md), [`R3.json`](../../spikes/node-deps/data/README.md), [`R4.json`](../../spikes/node-deps/data/README.md), [`SYN.json`](../../spikes/node-deps/data/README.md) and [`SYN-pnpm-auto.json`](../../spikes/node-deps/data/README.md) (tiny synthetic public-package fixtures used to debug the harness and to check pnpm's `auto`). Every record holds counts and bytes only; command output is reduced to exit codes and a short list of fixed keywords before it is stored.
