# CORPUS-1: the engine over 43 real repositories

2026-12-07 · alpha lane item CORPUS-1 · code and data: [`docs/spikes/corpus/`](../../spikes/corpus/README.md), [`scripts/corpus-fetch.sh`](../../../scripts/corpus-fetch.sh), [`scripts/corpus-run.sh`](../../../scripts/corpus-run.sh), [`crates/conformance/tests/corpus_census.rs`](../../../crates/conformance/tests/corpus_census.rs) · raw records [`engine.jsonl`](../../spikes/corpus/data/engine.jsonl), [`fetch.jsonl`](../../spikes/corpus/data/fetch.jsonl), [`lockfacts.jsonl`](../../spikes/corpus/data/lockfacts.jsonl) · generated tables [`summary.md`](../../spikes/corpus/data/summary.md).

A correctness and space census. **It reads no clocks and makes no timing claim.** Nothing was installed or built. Public repositories only; the owner's private repositories were not listed, cloned or named. Production crates and frozen files are untouched.

## Result in one paragraph

Of **43 real repositories** (26 of the owner's public ones, 17 open source) cloned in full at pinned commits, the real engine called **38 Eligible and 5 Delegate** (12% delegate rate [measured]): four for submodules (gitlinks in the tree) and one for transforming attributes (Git LFS paths). All **38 eligible repositories passed parity against plain Git**: tree bytes, modes, index, status and HEAD of three clone worktrees equal plain Git's, the main checkouts equal, and `git status` clean in all five worktrees on both arms [measured, oracle]. **There was no parity mismatch**, so no repository was stopped and no escalation was needed. Five added worktrees per arm: the clone arm added **0 physical bytes of tracked-file extents in all 38 repositories**, plain Git added 6,081 MiB in total; **17 of 38** repositories have a gap of at least the 64 MiB floor, the other 21 are below it and no saving is claimed for them [measured, E24 extents on isolated images]. The clone arm still paid file-system metadata of about 0.5 KiB per tracked file per worktree, visible only in the free-space delta [measured].

## What ran

| Item | Value |
|---|---|
| Manifest | [`manifest.json`](../../spikes/corpus/manifest.json): 50 entries, 43 selected, 7 skipped (over 500 MiB, never cloned). Pins are default-branch tips seen on 2026-12-07; every clone was checked out at its pin and verified (`pin_ok` true in 45 of 45 records). |
| Corpus A | 26 of the owner's 105 public repositories (probed all 105). Picked for lockfile era and kind, size, forks, archived, workspaces, tracked build output and tracked `node_modules` paths. |
| Corpus B | 17: express, lodash, babel, jest, prettier, vue core, vite, svelte, eslint, typescript-eslint, node-sass, nodegit, pdf.js, webpack, jquery, node-gyp, and ScholarWiki (the only Git LFS repository, not a Node repository). One line of justification each in the [table](../../spikes/corpus/manifest-table.md). |
| Skipped over 500 MiB | react (1.1 GiB), TypeScript (2.8 GiB), next.js (2.5 GiB), yarnpkg/berry (2.8 GiB), Ghost (643 MiB), and the owner's `agent-orchestrator` (1.0 GiB) and `winget-pkgs` (820 MiB). Their facts are **not verified**; sizes are from the GitHub API only. |
| Per repository | A fresh sparse APFS image (hdiutil, no privilege); `git clone` of the whole history with a scrubbed Git (no user or system config, no credential helper, no prompts); checkout at the pin; the census test; image detached and deleted. One repository at a time, `nice -n 10`. After the run `hdiutil info` showed only other workers' images and no corpus image or directory remained. |
| Rows | 43 full clones, plus 2 blobless clones (`--filter=blob:none`) as the separate partial-clone row. |

## Delegate rate by reason [measured]

The real engine: `gather_facts` and `decide` for the facts, then the real `CloneBackend::create` through `CloneArm` for the decision. They agreed on 43 of 43.

| Outcome | Repositories | Share |
|---|---:|---:|
| Eligible | 38 | 88% |
| Delegate: Submodules | 4 | 9% |
| Delegate: TransformingAttributes | 1 | 2% |
| Hooks, config transforms, sparse checkout, partial clone, stale facts, no source, volume | 0 | 0% |

Owner's repositories: 24 of 26 eligible. Open source: 14 of 17.

| Repository | Reason | What the facts show |
|---|---|---|
| dills122/llrt | Submodules | gitlinks `wpt`, `zstd` |
| dills122/solana-example-helloworld | Submodules | gitlink `src/client` |
| nodegit/nodegit | Submodules | gitlinks `vendor/http_parser`, `vendor/libgit2` |
| webpack/webpack | Submodules | 8 gitlinks, all under `test/external/` |
| Pi3AI/ScholarWiki | TransformingAttributes | 3 of 180 paths carry `filter=lfs` |
| dills122/nedb, expressjs/express (blobless clones) | PartialClone | the whole repository |

## Parity [measured]

For each of the 38 eligible repositories: a local copy of the clone per arm, five worktrees on branches `corpus-0` to `corpus-4` at the pinned commit (clone arm: `CloneBackend::create` through `CloneArm`; plain arm: `git worktree add`). The conformance oracle compares the first three worktrees and the main checkouts: file bytes (64-bit fingerprints), modes and symlinks, `git ls-files -s`, staged and unstaged diffs, status including untracked files (so a stray file would show), branch and HEAD. `git status --porcelain` must be empty in all five worktrees of both arms.

**38 of 38 pass. 0 mismatches. 0 oracle errors. 0 plain-Git failures.** The 5 clone creations succeeded in every repository: no refusal, and no delegation after the first request. Cases in the corpus that stress the engine and passed: 38,804 tracked files (endo), 30,301 (babel), 16,577 (scriptc), 181 MiB of tracked bytes (pdf.js), tracked `node_modules` paths (scriptc 2,229), `eol=lf` attributes in at least 14 repositories, executables and symlinks, and a repository with tracked build output (jquery, lodash).

## Space: five added worktrees [measured]

Per repository, per arm, on its own isolated image: the free-space delta from before the five additions to after (writes flushed, two equal readings), and the E24 physical extent growth of the tracked files of the main checkout plus the five worktrees ([`physical::cohort`](../../../crates/conformance/src/physical.rs)). Full table in [`summary.md`](../../spikes/corpus/data/summary.md).

| | Plain Git | Clone arm |
|---|---:|---:|
| Added extent bytes, sum over 38 repositories | 6,080.7 MiB | **0.0 MiB** |
| Free-space delta, sum over 38 repositories | 6,592.2 MiB | 318.4 MiB |
| Repositories with a gap of at least 64 MiB (extent / free delta) | 17 / 17 of 38 | |
| Of those 17, plain extent added | 5,748.8 MiB | clone free delta 304.7 MiB |

1. **Above the 64 MiB floor in 17 of 38 repositories** (9 of 24 owner repositories, 8 of 14 open source): the clone arm added no tracked-file extents, plain Git added from 65 MiB (extension) to 936 MiB (pdf.js: 181 MiB tracked, five copies).
2. **Below the floor in 21 of 38**: the gap is under 64 MiB, so **no saving is claimed for them** (the plain arm added 0.4 to 52.6 MiB; the clone arm 0 extents).
3. **The clone arm is not free.** Its free-space delta is metadata (directory entries, inodes, extended attributes): about 0.5 KiB per added file (for example babel 86.9 MiB for 5 × 30,301 files, endo 104.9 MiB, scriptc 37.9 MiB). For a repository of tens of thousands of files that is tens of MiB per five worktrees [measured]; the E24 extent number does not include it.
4. **Unmeasurable files** (empty or inline-data files, which `F_LOG2PHYS_EXT` cannot map) are in no extent total: 2,388 files per arm over the corpus, equal on both arms. They are small by construction.
5. **Noise.** pdf.js shows a clone free-space delta of -8.8 MiB: free space rose during the window (delayed reclamation). Treat free-delta readings under about 10 MiB as noise on this host; the extent figures are exact by construction (a block range either is shared or is not).

## What the corpus shows about where Tadpole delegates [measured, with inferences marked]

- **Submodules are the real-world delegation cause** (4 of 5). [inferred from the paths] Three of the four look like vendored or test-fixture gitlinks (webpack `test/external/*`, nodegit `vendor/*`, llrt `wpt` and `zstd`), not submodules a user works in. [inferred] An uninitialised gitlink leaves an empty directory in a plain `git worktree add`, so the engine might be able to handle a gitlink-only difference without delegating; that is a design question for the owner and nothing here tests it. Today a repository with any gitlink delegates entirely.
- **One LFS repository delegated for 3 of its 180 paths.** The engine delegates the whole repository for any transforming path. `git-lfs` is not installed on this host; the attribute alone triggered the delegation.
- **Common attributes did not cause delegations.** `* text=auto eol=lf`, `*.js eol=lf` and similar appear in at least 14 of the 38 eligible repositories (counted from the first 20 attribute lines of each probe) and were correctly treated as non-transforming; all passed parity.
- **Not exercised by this corpus, so unknown here:** `eol=crlf` on a tracked file (the owner's package-spelunker declares it for `*.bat` and `*.cmd`, but it tracks no such file, so it stayed eligible), `core.autocrlf`, sparse checkout, enabled `post-checkout` hooks, `core.hooksPath` (husky). A fresh clone with no install has none of the hook setups real developer checkouts have; the delegate rate for hooks in the real world is **understated** by this census. The fixture tests cover these cases, not this corpus.
- **No volume or source delegations**, as expected inside an APFS image with the source on the same volume.
- Git runs here were scrubbed of the user's and system's Git config, so a developer's global `core.autocrlf`, `core.hooksPath` or `core.fsmonitor` are not represented.

## Corpus facts for the node-deps spike (read-only) [measured]

From [`lockfacts.jsonl`](../../spikes/corpus/data/lockfacts.jsonl), root lockfiles of the 43 repositories: pnpm 9.0 ×11, npm lockfile v1 ×6, yarn classic ×5, npm v3 ×4, npm v2 ×3, yarn berry ×3, npm-shrinkwrap ×1, bun ×1; **9 repositories have no root lockfile** (express, eslint, node-sass, node-gyp, ScholarWiki, trove, and three small owner repositories). Largest root lockfiles by entries: jest 2,236 (yarn berry), typescript-eslint 2,076 (pnpm), extension 2,037 (yarn classic), babel 1,741, endo 1,728, pnpm 1,672. Per-lockfile counts of install-script packages, non-registry sources and platform-constrained packages are in the file. Tracked `node_modules` paths exist in 13 repositories (scriptc 2,229; webpack 1,149; jest 88; endo 76; pnpm 72; babel 61; eslint 59; prettier 23; llrt 22; vite 15; package-spelunker 11; node-gyp 9; typescript-eslint 2). Tracked build output exists in 5 (jquery 26 files, lodash 7, Employee-Manager 8, Portfolio-Manager 5, extension 1).

## Findings list

1. **No correctness finding.** 38 of 38 eligible repositories equal plain Git at every oracle field; nothing was stopped or escalated.
2. **Delegation in the wild is 12% and mostly submodules** (4 of 5); the corpus cannot say anything about hooks, CRLF paths or autocrlf (see above).
3. **The extent saving is exact and large wherever tracked bytes are large** (17 of 38 repositories at or above 64 MiB; up to 936 MiB per five worktrees), **and absent below the floor** (21 of 38).
4. **Metadata cost of about 0.5 KiB per file per clone worktree** is real and is not in the extent measure: 87 to 105 MiB for five worktrees of 30k-file repositories. Anything that quotes savings from extents alone must say so. [measured]
5. **Whole-repository delegation for a handful of paths** (LFS) and for uninitialised vendored gitlinks (webpack, nodegit, llrt) is the obvious coverage gap if the delegate rate matters. Decision for the owner; no change made.

## Limits

- One run per repository, order fixed (clone arm first, then plain) inside one image. Space is not timing and ordering does not change a block count, but the free-space deltas are single readings.
- Parity compares three of five worktrees with the full oracle and all five with `git status`. Fingerprints are 64-bit FNV, which detects change and is not a cryptographic hash. The index is compared as `git ls-files -s`, not as raw index bytes (stat data differs by design).
- The census creates worktrees at the pinned commit only, with default options (no `--force`, `-B`, `--orphan`, `--no-checkout`); those flags delegate by design and are covered by the parity traces.
- Pins are default-branch tips of 2026-12-07 from a shallow probe; the classification columns in the manifest are from that probe, the census facts are from the full clone and agree where both exist (not cross-checked field by field).
- The 7 skipped repositories were not measured. In particular the owner's largest public repository (1.0 GiB) was skipped by the 500 MiB guard, although the brief's selection range runs to about 1 GiB; the two instructions conflict and the stricter one was followed.

## What was chosen not to do

- No installs, builds or package-manager runs of any kind; no hooks installed; no Git LFS install.
- No clone of any private repository; none was listed or counted by name.
- No timing numbers, though the harness could have produced them; the host is shared and the item is correctness and space.
- No attempt to turn the delegate causes above into engine changes; production crates are not in this item's scope.
