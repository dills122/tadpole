# Gate 1b: line 4 with the S6 build workload

2026-12-07 · worker for backlog v2 item G1b · authority: the owner's written approval of 2026-12-07 (Gate 1 decision 5, option a), recorded in the [brief](../brief.md#2026-12-07-gate-1-decision-5-option-a-run-the-s6-build-workload-on-disposable-copies) and [S93](../sources.md). Parent: [gate-1.md](gate-1.md), line 4. Raw data and the summarizer: [`data/g1b/`](data/g1b/). Harness: `g1b_space.rs` (archived in tag `archive/conformance-g1-latency-harnesses-2026-12-09`).

## Verdict

**Line 4: MISS.** The line is unchanged: at least 50% less incremental physical space than plain Git on each of at least 3 census repositories, after the S6 workload (builds and rebuilds in every worktree), with the 64 MiB noise floor. **0 of the 4 repositories that could be run reach 50%.** The best is 24.7%.

| Repo | Class | Worktrees | Pairs | Plain Git (MiB) | Clone arm (MiB) | Less than plain Git | Range over pairs | Gap (MiB) | Gap at least 64 MiB | Result |
|---|---|---|---|---|---|---|---|---|---|---|
| R3 | npm/pnpm + go, light dependencies | 10 | 5 | 1,141.5 | 859.4 | **24.7%** | 24.7 to 24.7% | 282.2 | yes | **MISS** |
| R1 | pnpm workspace, mid dependencies, two web builds | 10 | 5 | 4,809.6 | 4,089.5 | **15.0%** | 15.0 to 15.0% | 720.1 | yes | **MISS** |
| R6 | pnpm, mid dependencies, static site build | 10 | 5 | 3,711.5 | 3,220.0 | **13.2%** | 9.5 to 13.4% | 491.6 | yes | **MISS** |
| R4 | pnpm, heavy dependencies (1.2 GiB each), web app build | 5 | 3 | 5,996.1 | 5,981.9 | **0.2%** | 0.2 to 0.3% | 14.1 | **no** | **MISS** (and below the floor) |

[measured] free-space deltas of a fresh isolated image per arm per pair, medians; percentages [modeled] from those. The reading is the end of the S6 workload: create, install, build, edit and rebuild, revert and rebuild. R4's tracked data is 2.2 MiB (5 worktrees cost plain Git about 16 MiB), so its gap is below the floor; its 0.2% would not be claimable even if it were a pass, and it is a miss either way. Per pair values are in [`data/g1b/summary.md`](data/g1b/summary.md).

**What dominates the bytes: installed dependencies, in every repo.** After the workload the clone arm's bytes are 89 to 96% dependencies (the `node_modules` of each worktree), 0.1 to 7% build output, and the rest tracked-file residue, Git metadata and image scratch. Clones share the tracked files (97 to 99% less than plain Git at creation, as in G1) and share nothing else: dependencies are untracked files that each worktree's install writes itself.

## What was approved and what ran

The owner's approval (Gate 1 decision 5, option a) covers running the S6 build workload on disposable copies of census repositories with install scripts off and each lockfile checked first. It does not change the pass line. This run stayed inside it:

- **Copies only.** Every repository was read with `git ls-tree` and `git count-objects` (`GIT_OPTIONAL_LOCKS=0`) and copied with `git clone --local --no-hardlinks` into a fresh isolated `hdiutil` APFS image per arm per pair. Nothing was built, installed or checked out in an original. No `.env`, credential or untracked file was copied (a clone carries tracked files only).
- **Lockfiles and scripts read first**, from `HEAD` of the original, before anything ran: lockfile hosts and non-registry references, every workspace `package.json` for lifecycle and build scripts, package-manager configuration. Findings are in "Skipped and not run" and "Choices that the review should see".
- **Installs from the lockfile, frozen, scripts off:** `pnpm install --frozen-lockfile --ignore-scripts` for all four (the pre-registered options also named npm, yarn and bun; none of the four needed them). `--offline` first, from the existing local caches.
- **Then the repository's own declared build** (one command per repository, kept in the private map), and a rebuild after a one-file change, in each of the N worktrees, on both arms.
- **No network.** Every install and build ran under a per-process `sandbox-exec` profile that denies every outbound connection except to loopback (no privilege, no system setting). The one permitted network use was the **preflight**, once per repository, only when a lockfile-pinned package was missing from the local cache: it happened for **R3, R4, R5 and R6** (cache misses for pinned packages; R5 is skipped, below) and not for R1. After that every measured run installed offline from the cache. **0 of 36 measured arm runs used the network**, and the sandbox makes that structural, not a promise.
- **Environment.** `env_clear` plus a short list: a throwaway `HOME` and `TMPDIR` inside the image, the existing local cache locations by per-process variable, telemetry off, no token or secret from the user's environment. No global tool install, no global npm, pnpm or Git configuration change, no `sudo`, no launchd item. The package-manager versions each repository declares were already on this machine (pnpm 10.13.1 for R4 and R6, 12.21.0 for R1; Node 26.13.1 for R1): they were selected by path, nothing was installed. R3 ran with the host's pnpm 12.26.0 and Node 22.23.3.

### The workload, per arm per pair

1. Fresh image; the source checkout is the clone of the original (never installed or built). Baseline free space is read after the clone, as in G1.
2. **created:** N worktrees, one request each. Plain Git is `git worktree add`; the clone arm is `CloneBackend::create` through `CloneArm` (plain Git is the fallback on a delegation; none occurred in 36 arm runs).
3. **installed:** the frozen, script-free install in every worktree (3 at a time).
4. **built:** the declared build in every worktree (3 at a time).
5. **edited:** one tracked build input (the first by path in a fixed folder, same file on both arms) gets one appended newline in every worktree, even worktrees in place and odd ones by atomic rename, as in `traces/build/s06.toml`; every worktree is rebuilt.
6. **reverted:** the edit is reverted with `git checkout` and every worktree is rebuilt. This is the end of the S6 workload and the pass-line reading.

N = 10 for R3, R6 and R1. **N = 5 for R4** (installed tree over 1 GiB, as the brief asks). **Pairs:** 5 for R3, R6 and R1, **3 for R4** (heavy, as the brief allows). Arm order alternates with the pair index; observer off. Space is the free-space delta of the image read until two readings agree, with the 0.8 and E24 extent accounting of the tracked files, the dependencies and the build output as the second measure. `g1b_space.rs` (archived in tag `archive/conformance-g1-latency-harnesses-2026-12-09`) is `g1_space.rs` (archived in tag `archive/conformance-g1-latency-harnesses-2026-12-09`) copied and extended; neither `g1_space.rs`, `build.rs`, nor `s06.toml` was edited.

## Per stage: tracked only, after install, after build and rebuild

(a) is the tracked-only result already known from G1, (b) adds the installs, (c) is the pass line. MiB, medians; free-space deltas.

| Repo | Stage | Plain Git | Clone arm | Less than plain Git | Gap | Gap at least 64 MiB |
|---|---|---|---|---|---|---|
| R3 | (a) created | 290.0 | 7.8 | 97.3% | 282.2 | yes |
| R3 | (b) installed | 1,120.2 | 838.0 | 25.2% | 282.2 | yes |
| R3 | (c) built, then edited and reverted, rebuilt | 1,141.5 | 859.4 | **24.7%** | 282.2 | yes |
| R1 | (a) created | 740.8 | 20.4 | 97.2% | 720.4 | yes |
| R1 | (b) installed | 4,257.2 | 3,537.0 | 16.9% | 720.2 | yes |
| R1 | (c) | 4,809.6 | 4,089.5 | **15.0%** | 720.1 | yes |
| R6 | (a) created | 495.0 | 3.1 | 99.4% | 491.9 | yes |
| R6 | (b) installed | 3,760.0 | 3,368.2 | 10.4% | 391.8 | yes |
| R6 | (c) | 3,711.5 | 3,220.0 | **13.2%** | 491.6 | yes |
| R4 | (a) created | 16.4 | 1.1 | 93.2% | 15.3 | no |
| R4 | (b) installed | 6,124.2 | 6,109.3 | 0.2% | 14.8 | no |
| R4 | (c) | 5,996.1 | 5,981.9 | **0.2%** | 14.1 | no |

The five stages (created, installed, built, edited, reverted) for every repo and every pair are in [`data/g1b/summary.md`](data/g1b/summary.md). Build, edit and revert barely change the picture; the installs do.

## Bytes per worktree and where they go

MiB per worktree, plain Git arm, medians of the free-space deltas (the clone arm pays the same install and build bytes, and 0.2 to 2.0 MiB for tracked files and Git metadata).

| Repo | Tracked files | Tracked MiB | Tracked + Git metadata (plain) | Install | Build output (see note) | Edit, rebuild, revert, rebuild |
|---|---|---|---|---|---|---|
| R3 | 1,356 | 24.3 | 29.0 | 83.0 | 2.1 | 0.0 |
| R1 | 3,837 | 62.2 | 74.1 | 351.6 | 55.2 | 0.0 |
| R6 | 526 | 48.0 | 49.5 | 326.5 | -4.0 | -0.5 |
| R4 | 332 | 2.2 | 3.3 | 1,221.5 | -25.6 | 0.0 |

**Note on the negative numbers.** For R6 and R4 the free space after the build is higher than after the install, in 5 of 5 and 3 of 3 pairs respectively, on both arms, by about 2 to 15 MiB (R6) and 24 to 26 MiB (R4) per worktree. The build did not remove anything of the repositories; the cause is not established (space from install-time temporary files released late is a guess) [unverified; not investigated]. The extent measure below, which does not depend on timing, puts R6's build output at 2.8 MiB and R4's at 5.8 MiB in total. Read the build column for R6 and R4 as "about zero". It does not affect any verdict.

**Extent accounting after the workload** (distinct bytes on disk, MiB, medians; source checkout plus all worktrees for the tracked column):

| Repo | Arm | Tracked | Dependencies | Build output | Shared between files (deps / output) | Git directory growth | Unmeasurable files (tracked / deps / output) |
|---|---|---|---|---|---|---|---|
| R3 | plain / clone | 307.7 / 28.0 | 826.0 / 826.0 | 7.9 / 7.9 | 0 / 0 | 2.0 / 2.0 | 55 / 10 / 0 |
| R1 | plain / clone | 788.1 / 71.7 | 3,637.5 / 3,637.5 | 289.0 / 289.0 | 0 / 0 | 5.2 / 5.2 | 0 / 60 / 0 |
| R6 | plain / clone | 540.5 / 49.4 | 3,110.2 / 3,110.2 | 2.8 / 2.8 | 0 / 0 | 0.9 / 0.9 | 0 / 590 / 0 |
| R4 | plain / clone | 18.2 / 3.0 | 5,730.8 / 5,730.8 | 5.8 / 5.8 | 0 / 0 | 0.3 / 0.3 | 0 / 425 / 0 |

Dependencies and build output are **private to each worktree on both arms**: no byte is shared between files (the installs copied files from the store; the clone arm's creation clones do not reach untracked files). Unmeasurable files (compressed, sparse or zero-length) are listed and counted in no total; the free-space delta, the ground truth for the line, includes them. The free-space total is within about 3% of the three extent columns plus image scratch plus the unmeasurable files (R4 is the largest gap: 5,982 MiB against 5,740 MiB plus 51 MiB of image scratch; 425 files are unmeasurable).

### What the miss is made of, and what sharing dependencies would need [modeled]

Arithmetic on the measured bytes above. Nothing was built to test it.

| Repo | Clone arm total (MiB) | Dependencies | Build output | Rest (tracked residue, Git metadata, scratch) | Dependencies share | Build output share | Share of the clone arm's dependency bytes that would have to be shared to reach 50% less than plain Git |
|---|---|---|---|---|---|---|---|
| R3 | 859.4 | 826.0 | 7.9 | 25.5 | 96.1% | 0.9% | 34.9% |
| R1 | 4,089.5 | 3,637.5 | 289.0 | 163.0 | 88.9% | 7.1% | 46.3% |
| R6 | 3,220.0 | 3,110.9 | 2.8 | 106.2 | 96.6% | 0.1% | 43.9% |
| R4 | 5,981.9 | 5,731.5 | 5.8 | 244.6 | 95.8% | 0.1% | 52.1% (a clone-arm-only dependency tier would pass R4 with a gap of about 2,998 MiB; it fails only if both arms get the same dependency saving, below) |

**Of the miss, dependencies are 89 to 97% and build output is 0.1 to 7%.** Build output matters only in R1 (55 MiB per worktree, two web builds). The earlier G1 estimate that build output of 21.6 to 48.9 MiB per worktree would erase the line was right in direction and wrong about the cause: for these repos it is installed dependencies, one to two orders of magnitude larger than that.

**A shared-dependency approach would need to share 35 to 46% of the dependency bytes** (R3, R6, R1) for the clone arm to reach 50% less than plain Git, i.e. a mechanism that makes each worktree's `node_modules` reuse bytes that already exist. That is modeled, not built, and R4 needs 52.1% of its dependency bytes shared for the clone arm to reach 50% less than plain Git (its clone total would fall from 5,981.9 to about 2,998 MiB against plain Git's 5,996.1, a gap of about 2,998 MiB, far above the floor), so a clone-arm-only dependency tier is not ruled out for R4. R4's small tracked data limits only the symmetric case below. The bound the other way, a **symmetric** saving (the same dependency bytes removed from plain Git as well, so only the tracked-file gap is left; this is where R4's small tracked data matters): if each worktree's dependencies cost nothing on **both** arms (what a package-manager store on the same volume does, below), plain Git and the clone arm end at less than plain Git: R3 89.4%, R6 81.8%, R1 61.4%, R4 5.3%. With the store itself counted once (one worktree's dependency bytes, on both arms): R3 70.9%, R6 53.9%, **R1 46.9%**, R4 1.0%. [modeled]

## Caveats (read these before using the verdict)

1. **All four repositories that ran use pnpm, and every install here was a physical copy.** pnpm, like bun, imports packages from its store by `clonefile` or hard link when the store and the project share a volume. The run's store is the machine's real one on the host volume and the worktrees were on an isolated image, a different volume, so pnpm fell back to **copying every package into every worktree** (the log said so). An npm or yarn 1 user copies as well, so for them this is the real shape. A pnpm user with the store on the same volume as the repositories would pay little for dependencies on **both** arms, and the modeled lines above (R3, R6 and, with the store free, R1 above 50%) show what that does. **This was not measured** (it needs the store inside the image, which needs either a second network use per run or a copy of the whole store, neither covered by the approval). The measured, pre-registered result is the miss; the same-volume pnpm case is the first thing to measure next. It is an owner question below, not a quiet reinterpretation of the line.
2. **Run subsets.** R4: the web app build only (`build:web`); the root `build` also runs a worker script whose command is a deploy in dry-run mode, which I did not run because it names a deploy (the rule: skip a script that may reach outside the copy). R1: the two workspace builds that work in a fresh clone (both are web builds); the third workspace build fails in a fresh clone with a module-not-found error (probably an input that is generated or untracked [inferred]) and I did not work around it. R3 and R6 ran their declared build, whole.
3. **The edit is an appended newline in one build input**, not a one-digit same-size change (a one-byte flip could break the syntax of real code). The rebuild after it, and after the revert, changed 0.0 to -0.5 MiB per worktree: build caches absorb it.
4. **R6's pairs differ more than the others** (9.5% to 13.4%): the early pairs were 100 to 300 MiB above the later ones at the install and build stages on both arms. Cause not established [unverified]; the verdict is not close to 50% in any pair.
5. **Load was high** (one-minute load average 3.6 to 17.4 at arm starts), mostly my own installs and builds three at a time on a machine shared with other sessions; space is not timing, and no latency is claimed here. Wall times were recorded as noisy and unclaimed.
6. **Package-manager and Node versions** differ by repository, as above. Dependency bytes depend on versions and on what the lockfile pins; they are a property of these repositories on this day.
7. **A repository's `HEAD` is what was cloned**, not its dirty working tree, and not the many existing linked worktrees of the originals.
8. **R4's creation cost** is under the noise floor (about 16 MiB for plain Git, 5 worktrees): its tracked-only 93.2% cannot be claimed, as in G1 for R9.
9. The preflight runs that fetched pinned packages (R3, R4, R5, R6) are not in the measured data; they were not recorded as files, so "which repositories needed the network once" is the worker's note, not raw data. Every measured record has `network_used: false` and ran under the sandbox.
10. Cold-cache behaviour, a native (non-image) volume, and re-share (off, D8) are as in [gate-1.md](gate-1.md).

## Skipped and not run, by label

| Repo | Class | Why |
|---|---|---|
| R5 | yarn 1, heavy dependencies (about 1.4 GiB) | **Skipped after preflight.** The frozen, script-free install worked (offline after one pinned-package fetch). The declared build fails its TypeScript check with errors that look like the repository's own patches not being applied; those patches are applied by its `postinstall` step, which the approval turns off [inferred from the error and the patches folder]. Running that step by hand would be a lifecycle script run outside the approval, so I did not. (A bundler hashing error on Node 22 was worked around with Node 18 and one `NODE_OPTIONS` flag; the postinstall patch is what could not be.) |
| R2 | npm + bun, light | Not attempted. No root build; the declared builds live in nested packages with their own installs, one of which has an install helper that runs `npm ci` without `--ignore-scripts`. Out of the approved shape; not worth bending it when four repositories ran. |
| R7, R8, R9 | Rust (large, large, many worktrees) | Not attempted. `cargo build` runs dependency `build.rs` scripts that cannot be disabled; the rule allows a Rust repository only after reading the build scripts of its direct crates and only `--offline --locked`. The brief prefers JS repositories for the three required, and four ran. |
| R10 | submodules, npm + yarn + rust | Delegates to plain Git (G1 line 5); no clone-arm creation to measure. |
| R11 | many small files, no build | Nothing to build. |

## Owner decisions

1. **Accept line 4 as MISS on the measured workload?** The numbers say so, in 4 of 4 repositories and in every pair. The line was not changed after seeing them.
2. **Measure the same-volume pnpm case?** Three of the four repositories are pnpm and the pnpm default on one volume is clone or hard link, which would change the dependency bytes on both arms (modeled in the section above: R3 and R6 above 50%, R1 between 46.9 and 61.4% depending on whether the store counts). That needs a way to give the run a store inside the image, for example one network fetch per image or a covered copy of the needed packages. It is a measurement, not a change of the line. Recommended: yes, if the pilot users are mostly pnpm or bun.
3. **Is a shared-dependency tier worth scoping?** The measured gap is dependency bytes (89 to 97% of the clone arm). A tier that makes each worktree's installed packages share bytes with an existing copy would need to cover roughly 35 to 46% of them (R3, R6, R1) [modeled]. This is the [D7 tier B](../brief.md) question the brief already leaves open, and the node dependency sharing spike merged on main ([plan](../spikes/node-deps/plan.md)) is the work that addresses it; I did not read its results for this report, so nothing here depends on them; the data says it is the thing that decides the saving on a real JS workspace, and that tracked-file sharing alone gives 13 to 25% after an install and build on the three repositories with enough tracked data to matter.
4. **Is "50% after the S6 workload" the right line for the product claim?** If the claim is the tracked-file saving (97 to 99% at creation, 5 repos in G1), say so and drop the build from the claim. If it is the whole workspace, this result is the evidence. Not changed here.
5. **Rust repositories** (R7, R8, R9) are unmeasured. If they matter to the pilot, authorize reading their direct crates' build scripts for an offline, locked build, or measure a `target/` model.

## Data safety and hygiene

- **R-labels only.** The map from label to repository (name, path, package manager, build command, edit folder) lived in a private temp directory outside Git and **was deleted at the end**, with the private logs (all command output went there, never to a record). Records carry the label, the class and aggregates (counts, bytes, exit codes). Error text is never stored (Git failures keep the subcommand and status only).
- Before the PR the whole diff and `docs/gates/data/g1b/` were searched for every repository name on the census list and for the parent directory path of the originals: no hit (the one string match, `extension`, is a Rust method name in the harness).
- After the runs: `hdiutil info` showed no image of this run attached (two images of other sessions were attached while the runs were going and were not touched), no `cargo`, `node`, `sandbox-exec` or test process of this run was left. No originals were modified. The package-manager caches the run read from may have gained entries for pinned packages fetched at preflight; that is the approved single network use.
- Reproduce (first restore `g1b_space.rs` from tag `archive/conformance-g1-latency-harnesses-2026-12-09`: `git checkout archive/conformance-g1-latency-harnesses-2026-12-09 -- crates/conformance/tests/g1b_space.rs`; the raw data is in tag `archive/docs-run-data-2026-12-09`, see [data/README.md](data/README.md)): `TREEPOOL_G1B_REPOS=<map outside Git> TREEPOOL_G1B_PRIVATE=<dir outside Git> TREEPOOL_G1B_OUT=docs/gates/data/g1b cargo test --release -p treepool-conformance --test g1b_space record_g1b -- --ignored --nocapture --test-threads=1`, then `python3 -I docs/gates/data/g1b/summarize_g1b.py docs/gates/data/g1b`. The filter `record_g1b` also matches the preflight test, which is why [`preflight.jsonl`](data/README.md) has one 2-worktree plain-arm record per repository (all offline, all valid); it is kept as extra raw data and is not in the verdict.
