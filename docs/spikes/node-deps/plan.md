# SPIKE-NODE: plan (Phase 1, written before any install or measurement)

> **Archived harness · 2026-12-17.** [Restore the spike scripts](../../archived/research-2026-12-17.md) in a disposable checkout to inspect the implementation of this plan. The [raw data](data/README.md) was archived separately.

2026-12-07 · worker for the owner's request of 2026-12-07: "look into us using pnpm under the hood for node repos, but it doesn't bother or affect their repo and the package manager they choose". Research plus a throwaway prototype. Docs only: nothing under `crates/`, `app/`, `api/` or `.github/` changes. Results will go to [`docs/gates/evidence/node-deps-spike.md`](../../gates/evidence/node-deps-spike.md); scripts and raw data stay in this directory.

Status of this file: written in **Phase 1**, before any install, build or measurement. It is kept as written. Results are in the [evidence file](../../gates/evidence/node-deps-spike.md); where the run differed from this plan (caches filled from the network instead of copied, a Python port of the extent measure, differential verdict instead of "PM says ok", end-of-install artefacts and a shape hash added after the first pnpm run) the evidence file says so. Every behaviour below is [unverified] unless a source is named.

## 1. Question and the contract

Gate 1 shows clones share tracked files almost for free, but untracked bytes (`node_modules`, build output) are not shared ([tech design, dependency-heavy repos](../../design/tech-design.md)). Can Tadpole make a new worktree's dependency tree cost near-zero extra physical bytes for any node repo, whichever package manager (PM) the repo uses, with nothing for the user to change?

A mechanism is acceptable only if **all five** hold (the owner's invisibility contract):

| # | Item | How the spike tests it |
|---|---|---|
| C1 | No tracked-file change and no new file in the repo that the user's own PM would not have produced | `git status --porcelain --ignored` before and after, on a disposable copy; a file-list diff of the whole worktree against a worktree installed by the user's own PM |
| C2 | The tree is what the user's PM would have produced, or provably equivalent; the PM's own commands still treat it as installed | Tree comparison against a fresh install by the real PM (file set, content hash, mode, symlink target, ignoring a stated list of PM state files); then the PM's own no-op check (section 4) |
| C3 | Resolution semantics unchanged: same hoisting and flat layout (npm, yarn classic), same pnpm symlink layout, same PnP files for yarn berry | Part of the C2 comparison, plus `node -e` resolution of every top-level dependency and every `.bin` entry |
| C4 | The user's PM caches, config and global state are not modified | Hash the PM cache and config listings before and after (names, sizes, mtimes only); per-process environment and a throwaway HOME |
| C5 | Failure is safe: any doubt means do nothing and the normal install runs; never clone a half-installed tree | Fault injection: corrupt the seed, remove its marker, change the lockfile, change node version, kill an install midway; each must end in "no clone" |

## 2. What the PM documentation says (sources)

Read on 2026-12-07 from the vendor pages named. Local PM versions: node v22.23.3, npm 10.9.9, pnpm 12.26.0, yarn classic 1.22.19, bun 1.3.14, corepack 0.36.0. **Yarn berry is not installed** (the corepack cache holds yarn 1.22.22 only), and we may not install it, so berry is [unverified] unless a census repo vendors its release.

| Topic | Fact | Source |
|---|---|---|
| pnpm import method | Default `package-import-method=auto`; values `auto`, `hardlink`, `clone`, `clone-or-copy`, `copy`. `auto` order: Linux hardlink, clone, copy; **macOS clone, hardlink, copy**; Windows hardlink, clone, copy. pnpm 12 only changed Linux to hardlink-first; macOS stays clone-first. Packages written by lifecycle scripts or patches are imported with clone-or-copy. | pnpm.io/settings/node-modules, pnpm.io/blog/releases/12.0 |
| pnpm layout | Default `node-linker=isolated`: symlinks from `node_modules` into a virtual store at `node_modules/.pnpm`. `hoisted` gives a flat tree without symlinks. `enable-global-virtual-store` (now `virtualStoreType: global`) makes `node_modules` hold only symlinks into a central store at `<store>/links`, and sets `NODE_PATH` and a `NODE_OPTIONS --import` hook for the processes pnpm spawns. | same |
| pnpm config sources | Command line, environment variables, `pnpm-workspace.yaml`; only auth, registry and similar settings are read from `.npmrc`. Per-setting env names are documented (`PNPM_CONFIG_NODE_LINKER`, `PNPM_CONFIG_VIRTUAL_STORE_TYPE`). The general `npm_config_*` rule is **not** on the pages read, so M2 must test that `npm_config_package_import_method` takes effect (verify with `pnpm config get`). | pnpm.io/settings |
| pnpm install flags | `--frozen-lockfile` (default true in CI when a lockfile exists), `--offline` ("only packages already available in the store"), `--prefer-offline`, `--ignore-scripts`, `--lockfile-only`, `--frozen-store`, `--dry-run`. | pnpm.io/cli/install |
| pnpm store location | pnpm 12: if no directory above the project accepts a hard link, the default store is created at `<project>/node_modules/.pnpm-store`. | pnpm.io/blog/releases/12.0 |
| npm | `npm ci` **deletes an existing `node_modules`** before installing, never writes the lockfile or package.json, fails on a lockfile mismatch. npm 7+ writes a hidden lockfile at `node_modules/.package-lock.json`; it is trusted only if every package folder it lists exists, no unlisted folder exists, and its mtime is at least as new as every listed folder. Another tool mutating the tree makes npm ignore it. | docs.npmjs.com npm-ci, package-lock-json |
| yarn classic | `--frozen-lockfile` fails if an update is needed; `--offline`; `--ignore-scripts`; `--check-files` verifies files in `node_modules` were not removed. State file `node_modules/.yarn-integrity` [unverified; the page read did not show it]. | classic.yarnpkg.com |
| yarn berry | `nodeLinker` pnp (default), pnpm or node-modules; `nmMode` classic, hardlinks-local, hardlinks-global; `enableGlobalCache` default true; `enableScripts` default false; install state at `.yarn/install-state.gz` (an optimisation, recreated if missing). | yarnpkg.com |
| bun | Default backend on macOS is `clonefile` (hardlink on Linux and Windows, `copyfile` as fallback); cache at `~/.bun/install/cache` or `BUN_INSTALL_CACHE_DIR`; does not run dependency lifecycle scripts unless trusted; `bun.lock` text lockfile (before 1.2, binary `bun.lockb`); `--frozen-lockfile`, `--offline`, `--ignore-scripts`; hoisted linker is the default for older projects, `isolated` is a central store in `node_modules/.bun`; before installing, bun checks that `node_modules` has all expected packages at the right versions. | bun.com/docs/pm |

Two consequences to verify rather than assume:

- **On macOS, pnpm's default and bun's default already clone from their store or cache.** If the store or cache is on the same APFS volume as the worktree, an added worktree should already cost close to metadata only. That would make "pnpm as hidden engine" worthless for pnpm and bun repos, and valuable only for npm and yarn classic repos, which copy every file. M0 decides this.
- **A store or cache on a different volume silently falls back to copying.** Tadpole's own measurement images are separate volumes, so the experiment must place each PM's store or cache **inside** the image.

Naming note: the brief says "Tier B" for the seed clone. In the [tech design](../../design/tech-design.md) **Tier B** is byte-identical dedupe after the fact (item E12) and **Tier C** is "seed by cloning at creation", which decision D7 (2026-12-06) declined for the MVP. This spike reopens C as a spike at the owner's request. I use the spike's own labels M0 to M4 and the tech design's tier names only when quoting it. Whether C is back on the table is an owner decision, listed in the final report.

## 3. Mechanisms and their designs

### M0: baseline (what each PM costs per added worktree today)

For each repo class, on a fresh isolated APFS image: install the PM's own way into worktree 1 with a warm PM cache on the image, then add worktree 2 and 3 the same way. Arms by PM: `npm ci`; yarn classic `--frozen-lockfile`; yarn berry node-modules and PnP (only if a berry release is available without installing it); pnpm with `auto`, `hardlink`, `clone`, `copy`; `bun install --frozen-lockfile` (default clonefile, plus `copyfile` as a control). All with scripts off. Records: free-space delta, mapped physical bytes (section 6), time (noisy, labelled).

### M1: seed clone

A Tadpole-owned "seed" `node_modules` is cloned with `clonefile` into a new worktree. Design under test:

- **Seed source:** the first worktree's tree after a successful install (opportunistic), or a seed installed once by Tadpole in a scratch directory. The second costs an extra install; the first depends on the user having installed.
- **Key** (all must match): lockfile content hash; PM name and exact version; node version; platform and arch; install-script policy and whether any dependency declares an install script; workspace shape (root `package.json` workspaces, nested `package.json` list); relevant config that changes layout (`.npmrc`, `.yarnrc*`, `bunfig.toml`, `pnpm-workspace.yaml` hashes).
- **Completion marker:** written by Tadpole **outside the repo** (in the seed record), only after the PM's own verification passed; never inside `node_modules`, which would break C1 and C2.
- **Writer safety:** refuse to snapshot a seed while any process holds files open under it or its mtime changed in the last N seconds; clone from a Tadpole-held frozen copy of the seed, not from a live worktree.
- **Verification after clone**, with the PM's own check (section 4), then `git status`. Any failure deletes the clone and lets the normal install run.
- **Never clone:** `node_modules/.cache` (build tool caches, absolute paths), any symlink whose target is absolute or escapes the tree, workspace link targets that point into another worktree, anything with a `.bin` shim that embeds an absolute path.

### M2: pnpm as hidden engine for pnpm repos

The user's repo already uses pnpm. Tadpole runs the user's `pnpm install --frozen-lockfile` itself (or lets a worker do it) with per-process environment only: `npm_config_package_import_method=clone` (or the pnpm-specific names), a Tadpole-owned `store-dir` on the same volume, `--prefer-offline`, no write to the user's global store, config or `.npmrc`. Question: what does this gain over the user's default (already clone-first on macOS)? Candidate gains: store placed on the worktrees' volume when the user's store is elsewhere; clone instead of hardlink if the user's `.npmrc` sets `package-import-method=hardlink` (then `.npmrc` wins over env? to test).

### M3: pnpm as hidden engine for npm and yarn repos

On a scratch copy outside the repo: convert the lockfile (`pnpm import` reads `package-lock.json`, `yarn.lock` [unverified]), install with `node-linker=hoisted` or isolated, hand the resulting `node_modules` to the repo. Expected failures against C2 and C3, each to be shown with evidence or ruled out:

- hoisting differs (npm's hoisting algorithm vs pnpm hoisted linker); peer-dependency resolution differs; duplicate versions placed differently;
- `.bin` shims differ (npm: symlinks to package bin files; pnpm: shell scripts that set `NODE_PATH`);
- `node_modules/.package-lock.json` (npm hidden lockfile) is absent or stale, so `npm ls`, `npm ci` and `npm install` see a foreign tree;
- integrity: npm lockfile `integrity` is the tarball hash; pnpm's lockfile re-resolves and may differ from the user's lockfile, so the resolved versions might differ (C3 violation, silently);
- lifecycle scripts, optional dependencies by platform, `bundledDependencies`, git and `file:` dependencies, `overrides` / `resolutions` semantics.

Prediction: **no-go for npm and yarn**; this spike must still run the comparison on at least one real npm repo and one yarn classic repo and count differences.

### M4: other mechanisms (design and what is measured)

- **M4a, post-install dedupe (the tech design's Tier B, item E12).** After the user's PM finishes, replace files that are byte-identical across worktrees with clones of one copy, using a hash-verified swap. Tree shape, file set and bytes are exactly the PM's output, so C1 to C4 hold by construction; the open issues are writer safety and that it saves no install time or peak disk. Measure only the **opportunity**: byte-identical and physically private bytes between two independent installs of one pinned project, for npm, yarn classic and pnpm and bun trees, with scripts off.
- **M4b, a Tadpole materializer fed from a content-addressed pool.** pnpm's store keeps per-file hashes keyed by tarball integrity; npm's lockfile carries the tarball integrity. A Tadpole-written materializer could place cloned files into an npm-layout tree. This re-implements reify (layout, `.bin`, hidden lockfile, optional dependencies, bundled dependencies). **Design only**, plus one cheap measurement: what fraction of an npm tree's files are byte-identical to the same package's files in a pnpm tree (upper bound on how much a shared pool could hold).
- **M4c, use the user's own PM cache as a clone source.** Yarn classic's cache holds extracted package directories [unverified; verify by listing one entry], so a file could be cloned from there rather than copied; npm's `_cacache` holds compressed tarballs, so it cannot. Design only, one listing check.
- **M4d, bun's and pnpm's behaviour when the cache is on another volume.** Part of M0 as the cross-volume control.
- **Build output** (short section, no measurement): what Turborepo, Nx and tool caches (`.next/cache`, `node_modules/.cache`, `.turbo`, Vite and tsc incremental) hold, whether they key on content or absolute path, and what Tadpole would need (a content-keyed shared cache directory owned by Tadpole, referenced by environment, plus the stale-binary lesson in [S19]). Reading only.

## 4. PM-level "already installed" checks (candidate verification commands)

All in a scratch copy first; each must be shown to be **read-only** before it is allowed in a design:

| PM | Candidate check | Concern |
|---|---|---|
| npm | `npm ls --all --offline` exit code; `npm install --offline --ignore-scripts --dry-run` says "up to date"; hidden lockfile (`node_modules/.package-lock.json`) honoured | `npm ci` deletes `node_modules` by design, so it can never treat a cloned tree as installed; that is npm's behaviour for every tree. A clone survives only for `npm install`, `npm run`, `npm ls`. `clonefile` keeps mtimes [to verify]; npm trusts the hidden lockfile only if its mtime is at least as new as every package folder. |
| yarn classic | `yarn check --integrity`, `yarn install --frozen-lockfile --offline` no-op, `.yarn-integrity` honoured | relies on `.yarn-integrity` content (it contains absolute paths? to verify) |
| yarn berry | `yarn install --immutable --immutable-cache --check-cache` | `.yarn/install-state.gz` and PnP files hold absolute paths? [unverified]; no berry available here |
| pnpm | `pnpm install --offline --frozen-lockfile` no-op, `pnpm install --frozen-lockfile --lockfile-only` unchanged; `node_modules/.modules.yaml` fields (store dir, virtual store dir, layout version) | `.modules.yaml` records the store dir and virtual store dir; a clone made under another store path may trigger a reinstall |
| bun | `bun install --frozen-lockfile --offline` no-op; `bun pm ls` | bun re-checks every package.json version at install start |

## 5. Risk list and how each is tested

| Risk | Test |
|---|---|
| Native modules and lifecycle scripts | Measure with scripts off (data-safety rule). Separately **inspect** (read the lockfile and the package manifests, never run) how many installed packages declare `install`, `postinstall` or `preinstall` or a `binding.gyp`; a tree with such packages is excluded from M1 by the key. Whether scripts-on trees match is [unverified] and stated as such. |
| Postinstall-generated files | Same: excluded by key when any script is declared. |
| Absolute paths embedded in the tree | `grep -rIl` for the source worktree's absolute path inside the seed after install (counts only, no paths printed): `.bin` shims, `.modules.yaml`, `.yarn-integrity`, `.package-lock.json`, PnP `.pnp.cjs`, `.cache` files. |
| `node_modules/.cache` | Excluded from the clone; measured size reported. |
| Workspaces and workspace links | One workspace-shaped fixture or census repo if available; the key records the shape; a workspace link must resolve inside the new worktree after the clone. |
| Node, PM or arch change | Fault injection: re-run the key check with a different `node` (already installed fnm versions only, never install) and a different PM version (already in the corepack cache only). |
| Partial install or crash midway | Kill the PM during install, then check the marker logic refuses the tree. |
| A PM running while we clone | Hold a writer open on the seed (a process appending to a file under it) and check the writer-safety rule refuses. |
| Runtime writes into `node_modules` | After a repo build and test, `git status`, and diff the seed against its pre-build state (the seed must stay frozen). |
| Lockfile drift | Edit a lockfile copy by one byte; the key must not match. |
| Mtime semantics | Compare mtimes of seed and clone; check npm hidden-lockfile acceptance. |
| Clone semantics | Extended attributes, `com.apple.provenance`, `com.apple.quarantine`, modes, symlinks, hard links inside the tree (a pnpm hardlink-imported tree has multiply-linked files; E24 and item 1.10 treat those as external references). |
| Interaction with Treepool's own accounting | Clones of a seed show as shared extents with the seed and the other worktrees; the inventory (E24) needs the seed as an owner, as it needs the main checkout. |

## 6. Measurement plan (Phase 2, only after "GO measure")

**Safety envelope** (identical to the G1b approval): disposable `git clone --local` copies inside fresh isolated hdiutil APFS images, never touching originals; no `.env` or untracked files copied in; lockfile read before anything runs; install lifecycle scripts **off** (`--ignore-scripts`; bun does not run them by default); existing PM caches first (`--offline`, `--prefer-offline`); network only for lockfile-pinned packages the cache lacks; per-process environment (`HOME`, `npm_config_cache`, `YARN_CACHE_FOLDER`, `BUN_INSTALL_CACHE_DIR`, pnpm store dir) pointing into the image; toolchains already installed only (stop if missing, never install); no sudo; nothing left mounted or running; no global config or global install.

**The user's caches are read, never written.** A PM may write into a cache even when offline (index updates, logs). So the plan is to seed each PM's cache **inside the image** from the user's cache by a plain read-only copy, if that cache is small enough (size checked first with `du -s`, then a decision taken at GO time); otherwise to fetch lockfile-pinned packages into the image-local cache from the network. Because the measurement cache is inside the image, pnpm and bun can clone from it, which is the realistic case on one volume. The cross-volume case is a separate control (M4d).

**Repos.** Three, with different PMs and weights, chosen from the census list kept outside Git (`R1`, `R2`, `R3` in all outputs; for example one npm, one pnpm, one yarn classic or bun, one heavy and one light). The mapping from R-label to repository is held in memory only, never written; no repo name, package name, path or content appears in any commit, log or doc. Raw stderr is scrubbed before it is saved. If fewer than three PMs are represented in the census, the report says which are missing, and a **synthetic fixture** (a small public package set pinned by a generated lockfile, no private data) stands in, marked as such.

**Metrics per added worktree**, 3 pairs per arm, arm order rotated: (a) free-space delta on the image, (b) mapped physical bytes by `F_LOG2PHYS_EXT` over every regular file under the new worktree's `node_modules`, counting blocks not already mapped by the existing tree (the method of [`bench.py`](../bench.py) and of E24, with a 64 MiB floor: any result below 64 MiB is reported as "below the floor", not as a precise number), (c) wall time, labelled noisy and not claimed, (d) correctness: `git status --porcelain` clean, tree comparison against a fresh install by the real PM, PM no-op check, one repo build and test command if the repo's own `package.json` defines one that needs no network and no scripts beyond what the repo runs normally (stop if unsure).

The E24 inventory is a Rust library; building it costs a compile on a machine the G1b run is using, so this spike uses a stdlib-only Python port of the same `F_LOG2PHYS_EXT` method in [`bench.py`](../bench.py). Its agreement with the free-space delta on the same image is reported per run; a disagreement above the floor is stated, not hidden. [inferred] that the port equals E24 on plain files.

**Pass lines (fixed now, before any run):**

1. A mechanism "saves" if its added-worktree physical bytes for the dependency tree are at most **20%** of the same repo's M0 baseline for the user's own PM, on at least 2 of 3 repos, with every pair on the same side of the line.
2. A mechanism is **go** only if it also passes C1 to C5 on every repo it was run on. One C-item failure means no-go for that PM class, conditional if the failure has a stated cheap guard.
3. Fault injection (C5) must refuse in **all** injected cases; one wrong acceptance is a no-go for the mechanism as designed.

## 7. Planned scripts (throwaway, stdlib Python and shell, all under this directory)

| Script | Purpose |
|---|---|
| `lib.py` | Image create, attach, detach with cleanup in `finally`; free space; `F_LOG2PHYS_EXT` mapping; tree hashing; scrub of names and paths |
| `m0.py` | Baseline per PM and import method |
| `m1.py` | Seed key, marker, clone, verify, fault injection |
| `m2.py` | pnpm env-only arms and `.npmrc` precedence |
| `m3.py` | npm and yarn trees versus pnpm-built trees, difference counts |
| `m4.py` | Opportunity measurement: identical bytes across independent installs; cross-PM file overlap |
| `tree_diff.py` | The C1 to C3 comparator |
| `data/` | Raw records, R-labels and aggregates only |

## 8. Deliverables

[`docs/gates/evidence/node-deps-spike.md`](../../gates/evidence/node-deps-spike.md): per mechanism, go, no-go or conditional against C1 to C5; bytes saved per added worktree per PM and repo class; failure modes; what could go wrong for a user; the safety design (keying, marker, writer safety, verification, fallback); a recommendation (mechanism, PMs, MVP or post-MVP); a work-item breakdown with owned paths (proposals, no production code); owner decisions. Every figure labelled [measured], [modeled], [inferred] or [unverified].
