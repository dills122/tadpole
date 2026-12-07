# Gate 1c: Tier B, part 1 (T0): same-volume store and seed-clone measurement

2026-12-07 · worker for Tier B item T0 · plan: [tier-b-dependency-sharing.md](../design/tier-b-dependency-sharing.md), section 7 (item T0 and its pre-registered rule) · authority: the owner's approval O5 = option (i) of 2026-12-07 (the package-manager store lives inside the disposable image, filled by one network fetch of lockfile-pinned packages per repository per image; extends the G1b / [S93](../sources.md) allowance) · parent: [gate-1b.md](gate-1b.md) · harness: [`g1c_space.rs`](../../crates/conformance/tests/g1c_space.rs) · raw data and summarizer: [`data/g1c/t0/`](data/g1c/t0/).

Labels: **[measured]** (a committed raw record), **[modeled]** (arithmetic on measured numbers), **[inferred]**, **[unverified]**. Repository labels are local to this document: `R1`, `R3`, `R4`, `R6` are the G1b repositories of the same names (pnpm); `C1` to `C15` are the 15 census candidates (11 of the census table and the 4 husky candidates); `S1` is census `C12` and `S2` is census `C5` (the two repositories with the spike's entry counts); `P1` to `P6` are public repositories, named below. Census repositories are never named.

## Verdict

**T0 go rule: NO-GO.** The rule was fixed before the run (design section 7) and is applied as written: "No-go ... if fewer than 2 repositories qualify, or the saving is below 50%, or any invisibility check fails."

* **Qualify (scripts rule passes, run through the seed arm): 5** (P1 koa, P2 yargs, P3 commander, P4 jsdom, P6 pug). **0 of them are census repositories.**
* **Saving by free-space delta: 93.1% to 97.8%** on all 5, so the 50% line is met with a wide margin on every repository.
* **An invisibility check failed on 1 of the 5: P4 (jsdom), in 2 of 2 pairs.** The plan's second npm check command, `npm install --offline --ignore-scripts --no-audit --no-fund --dry-run`, **rewrote `node_modules/.package-lock.json`** (91,617 to 101,241 bytes) on the source tree and on the clone alike, so the clone is no longer equal to its seed after the check (C2b "the check changes nothing", and with it C2a and the C1c audit). The other 4 repositories passed every check that a seed clone can be tested for.

Read of the failure, labelled: [measured] the failing command is the dry-run; `npm ls` alone left the tree unchanged on P4 (one exploratory pair, below, **not part of the rule**). [inferred] the cause is npm deciding the hidden lockfile of an `npm ci` tree is stale on this lockfile and rewriting it; the cause was not investigated further. The pre-registered rule says any failure is a no-go, so **Tier B is parked**, the old Tier B text is to be restored as the plan, and the owner is told. This worker stops here and does not re-register a corrected rule or rerun to a new one: that is the owner's call (see "What I recommend the owner decides").

Two facts the owner needs next to the verdict, because they bear on whether a corrected plan would be worth building:

1. **Eligibility is tiny.** The scripts rule refuses **5 of the 5 census repositories that use npm or yarn classic (0 qualify)** and **13 of 18 public repositories that I evaluated** (5 qualify, a selection I made, not a sample). The reason is mostly `fsevents`, which npm treats as an install script because it ships a `binding.gyp`, and `esbuild`.
2. The seed clone itself works: bytes drop by 93 to 98%, every passing run has a clone identical to an independent fresh install in all of its 4,817 to 143,049 entries, and the declared builds on clones produced the same outputs as on fresh installs (one nondeterministic build excepted, below). What is not shown is that **a read-only check exists** for npm that is read-only on every tree.

### Part (a), pnpm with the store on the same volume [measured, one pair each]

Free-space deltas of a fresh isolated image per arm, S6 workload as in G1b, median of 1 pair (so no range), MiB. The store is inside the image and was filled by one fetch.

| Repo | Worktrees | Store (one fetch) | Plain Git after S6 | Clone arm after S6 | Less than plain Git (store free) | Less, store counted once on each arm | G1b, store on another volume | Gap (store free) |
|---|---|---|---|---|---|---|---|---|
| R3 | 10 | 111.9 | 315.4 | 33.2 | **89.5%** | 66.0% | 24.7% | 282.2 |
| R6 | 10 | 317.2 | 599.8 | 107.4 | **82.1%** | 53.7% | 13.2% | 492.3 |
| R1 | 10 | 488.3 | 1,395.9 | 675.6 | **51.6%** | 38.2% | 15.0% | 720.3 |
| R4 | 5 | 1,167.9 | 248.0 | 235.5 | **5.0%** | 0.9% | 0.2% | 12.4 (below the 64 MiB floor) |

The numbers agree with G1b's model [modeled there, measured here]: 89.4, 81.8, 61.4 and 5.3% with the store free were modeled; 89.5, 82.1, 51.6 and 5.0% were measured. **R1 is the one that differs** (61.4% modeled, 51.6% measured); the cause was not investigated [unverified]. **What this means without Tadpole doing anything:** with a store on the same volume, the clone arm is more than 50% below plain Git on 3 of the 4 repositories (R3, R6, R1) if the store is not counted, and on 2 (R3, R6) if the store is counted once per arm. That is a statement about the pnpm repositories and about this pair, not a judgement on line 4, which T3 re-runs. The pnpm builds all succeeded (4 repositories, both arms, 0 failed installs, builds, rebuilds or reverts); R1's declared build is two web workspace builds, `browser/frontend` and `docs-portal`. G1b ran two web builds and skipped a third, but its private map is gone, so that these are G1b's two is [inferred]. My first attempt used the repository's third workspace, failed in 10 of 10 worktrees on a generated package that a fresh clone lacks, was stopped, and its record was discarded.

### Part (b), the seed-clone arm on npm and yarn classic [measured]

Bytes by free-space delta of the image (MiB, median of pairs). "3 installs" is what plain Git's added worktrees cost (`npm ci` or `yarn install --frozen-lockfile`, scripts off, offline from the in-image cache); the seed arm pays the capture clone once and then 3 clones. The source checkout's own install is in the baseline of both arms.

| Label | What | node_modules entries | Scripts rule | Plain: 3 installs | Seed: capture | Seed: 3 clones | Seed: total | **Saved** | Pairs | All checks |
|---|---|---|---|---|---|---|---|---|---|---|
| P1 | koa, npm | 9,411 | passes | 183.2 | 3.2 | 9.4 | 12.6 | **93.1%** | 2 | 2 of 2 |
| P2 | yargs, npm | 10,915 | passes | 388.0 | 3.7 | 11.0 | 14.7 | **96.2%** | 2 | 2 of 2 |
| P3 | commander, npm | 4,817 | passes | 311.0 | 1.7 | 5.1 | 6.7 | **97.8%** | 2 | 2 of 2 |
| P4 | jsdom, npm | 10,612 | passes | 270.1 | 3.5 | 10.4 | 13.9 | **94.8%** | 2 | **0 of 2** |
| P6 | pug, yarn classic workspace | 10,588 | passes | 474.4 | 3.4 | 10.4 | 13.8 | **97.1%** | 2 | 2 of 2 |
| P5 | node-postgres, yarn classic workspace | 30,196 | **refused** (8 packages) | 1,826.2 | 9.6 | 29.0 | 38.5 | 97.9% | 2 | 2 of 2 |
| S1 | census, npm (the spike's 60 thousand entries) | 60,211 | **refused** (7 packages) | 1,974.1 | 19.3 | 47.4 | 66.6 | 96.6% | 2 | 2 of 2 |
| S2 | census, yarn classic workspace (the spike's 145 thousand entries; the spike counted 144,679) | 143,049 | **refused** (9 packages) | 3,969.5 | -56.6 | 138.1 | 81.5 | 97.9% | 1 | 1 of 1 |

P5, S1 and S2 are **not qualifying repositories**: the scripts rule refuses them, they are run only for the entry counts and the bytes. They do not count toward the go rule. The seed clone shares the extents with its source: the distinct bytes of source plus first clone are 56.8 to 1,249.6 MiB and the clone's private bytes are 0.0 to 0.4 MiB [measured, extent accounting of item 0.8]. S2's capture reads negative (-56.6 MiB) because a free-space delta of a very large tree on a shared image has noise of that size; the total (81.5 MiB, about 2% of the plain arm) is the figure to use [measured, noise stated].

**Plain arm sanity:** in all 15 plain-arm runs behind the tables above (the 21 plain records in the two files include 6 first-run records of P4, P6 and S2 that the rerun supersedes), a fresh `npm ci` or `yarn install` into an added worktree **differs from the source install in 0 entries** (kind, mode, size, link target and SHA-256 compared; field `fresh_install_vs_source_differing_entries`) [measured]. That is what makes a clone comparable to a fresh install.

#### Time of capture and clone [measured, **noisy, nothing claimed**]

Milliseconds, median of the pairs. Load average one minute before and after every sample; **no row is claimable** (the machine was shared; a time is claimable only if the load was below 4 at both ends of every sample, and every row has at least one sample that is not). Space numbers do not depend on load.

| Label | Entries | Load seen | Capture: clonefile of the source into the seed | Capture: shape and content hash of the seed | Capture: PM check on the source | One clone into a worktree | Publish (exclusive rename) | PM check on a clone |
|---|---|---|---|---|---|---|---|---|
| P3 | 4,817 | 4.6 to 4.9 | 197 | 1,280 | 703 | 305 | 0.15 | 765 |
| P1 | 9,411 | 10.1 to 14.1 | 674 | 1,728 | 800 | 1,406 | 0.20 | 919 |
| P6 | 10,588 | 4.7 to 4.8 | 219 | 1,959 | 342 | 329 | 0.20 | 336 |
| P4 | 10,612 | 5.3 to 5.7 | 519 | 1,930 | 981 | 957 | 0.20 | 1,021 |
| P2 | 10,915 | 5.2 to 6.1 | 913 | 2,450 | 778 | 1,755 | 0.10 | 896 |
| P5 | 30,196 | 3.5 to 3.9 | 696 | 6,061 | 218 | 1,353 | 0.20 | 222 |
| S1 | 60,211 | 5.5 to 14.8 | 15,637 | 14,742 | 1,457 | 17,807 | 0.20 | 2,753 |
| S2 | 143,049 | 6.5 | 4,397 | 20,377 | 3,449 | 9,313 | 0.50 | 2,071 |

What the table allows, and no more: **a clone of a large tree is seconds to tens of seconds on this machine under load, not milliseconds** (S1's 17.8 s per clone is above half of the plan's proposed 30 s hook budget), and the **content hash costs about as much again** [measured, noisy]; S1 is slower than S2 although it has fewer entries, which shows the noise. The plan's hook latency (design 6.1) is therefore a real, visible cost and needs a quiet-machine measurement before any number is quoted. The publish step (an exclusive `rename`) is not the cost. **A time measurement on an idle machine is the recommended follow-up**, as for line 2.

#### Invisibility checks of design section 3 that a seed clone can be tested for [measured]

Each cell is the result in every pair of the repository (both pairs agree in every row). `**NO**` is a failure.

| Check | P1 | P2 | P3 | P4 | P6 | What it tests |
|---|---|---|---|---|---|---|
| C1a status byte-equal before and after | yes | yes | yes | yes | yes | `git status --porcelain=v2 --untracked-files=all` in the new worktree, before the clone and after the clone and the check |
| C1b worktree outside `node_modules` byte-equal | yes | yes | yes | yes | yes | every file outside `node_modules` and `.git`, by content |
| C1c nothing new outside the deps directory and the targets | yes | yes | yes | **NO** | yes | listing of the whole image before capture and after clones and checks, excluding `<git common dir>/treepool/`, Git's worktree bookkeeping and the clones' `node_modules`; and the in-image cache untouched |
| C2a clone = seed = source, and clone = an independent fresh install | yes | yes | yes | **NO** | yes | entry by entry (kind, mode, size, link target, SHA-256), 0 differing in every passing run |
| C2b verdict equals the verdict recorded at capture | yes | yes | yes | yes | yes | the check's exit status, keyword counts and add, remove, change counts |
| C2b the check leaves the tree unchanged | yes | yes | yes | **NO** | yes | shape hash before and after |
| C2c hidden lockfile mtime kept by `clonefile` | yes | yes | yes | yes | n/a | `node_modules/.package-lock.json` mtime, source against clone |
| C3a the key is equal for every new worktree | yes | yes | yes | yes | yes | the spike's key, as a harness function (lockfile, PM and version, node, platform, arch, script policy, workspace shape, config hashes) |
| C3b every declared dependency present at the top, as in a fresh install | yes | yes | yes | yes | yes | the missing set of the clone equals the missing set of a fresh install |
| C4a the checks ran with the real caches denied | yes | yes | yes | yes | yes | a `sandbox-exec` profile denying read and write to the real `~/.npm`, `~/.cache`, `~/.yarn`, `~/.npmrc`, `~/Library/Caches` and others, with a throwaway `HOME` and caches |
| Source unchanged by the capture clone; source quiet for 5 s | yes | yes | yes | yes | yes | shape hash before and after; the harness waits out the 5 s quiet period |

C1c on P4 and C2a, C2b on P4 all trace to the one rewritten file. **A second, smaller finding on every npm repository:** the dry-run command **touches the mtime of `.package-lock.json`** (P1 to P4, content unchanged on P1 to P3); `npm ls` does not [measured: the `check_changes` field of each record]. A harness defect found on the way (my version probes ran `yarn --version` with the image's temporary directory and so made P6 and S2 fail the C1c audit in the first run, because yarn writes a compile cache into `TMPDIR`) is fixed, and P6 and S2 are rerun; their first-run records stay in `seed-run1.jsonl` and are superseded by `seed-rerun.jsonl` (the summarizer applies that rule).

Checks that are **not part of T0** because they need the production code or belong to later items: **C4b** (no global state written; T2a), **C5a** to **C5d** (refusal reasons, the fault table, the shim's output and exit status, early `node_modules`; T1b and T2a). They are not claimed here.

#### Exploratory, outside the rule: P4 with `npm ls` as the only check [measured, 1 pair]

All checks pass (including C2a, C2b, C1c and the mtime). It is one pair, run after the failure was known, and **it is not used for the verdict**. It shows that the failure is the dry-run command and not the seed clone.

#### The repository's own declared build on a seed-cloned worktree (design risk 3) [measured]

The declared build ran on clone 0 and on an independent fresh install of the same worktree; output files compared by content (untracked files outside `node_modules`).

| Label | Command | Exit clone / fresh | Output files | Differing | Two fresh installs differ by | Tracked files changed |
|---|---|---|---|---|---|---|
| P1 koa | `npm run build` | 0 / 0 | 1 | 0 | not run | no |
| P2 yargs | `npm run compile` (tsc) | 0 / 0 | 40 | 0 | not run | no |
| P3 commander | `npm run check:type:ts` (a type check; commander has no build, so this proves little: 0 output files) | 0 / 0 | 0 | 0 | not run | no |
| P4 jsdom | `npm run prepare` (wireit) | 0 / 0 | 331 | **4** | **4** | no |
| P5 node-postgres | `yarn build` (tsc --build) | 0 / 0 | 45 | 0 | not run | no |
| P6 pug | `yarn build` | 0 / 0 | 8 | 0 | 0 | no |

**No build behaved differently on a clone**, with one qualification: on P4 the 4 differing output files are the same 4 that two **fresh** installs also produce (the build is not deterministic, so a clone cannot be blamed). The fresh-against-fresh baseline was added after P1, P2, P3 and P5 had run and was not run for them [stated, not fixed]. Census builds on seed clones were not run (S1 and S2 are refused repositories and were measured for bytes only; the Angular and TypeScript builds of the census repositories were not attempted). Risk 3 is therefore evidenced on small public repositories, not on a heavy tree. The build also writes into `node_modules` (a `.cache`), which the seed would have to exclude; that was not measured.

### Part (c), how many repositories the scripts rule refuses [measured]

The rule (design 4.5): refuse if any installed package declares `install`, `preinstall` or `postinstall`, or ships a `binding.gyp`. npm marks both as `hasInstallScript` in the lockfile. Where I installed, the rule is applied to the installed tree by the harness (`scan_scripts`); elsewhere to the npm lockfile (`hasInstallScript`).

**Census (15 candidates).**

| Group | Repositories | Refused by the rule |
|---|---|---|
| pnpm (out of Tier B's scope) | C1, C3, C4, C6, C13, C14, C15 (7) | n/a |
| No JavaScript lockfile | C8, C9, C11 (3) | n/a |
| **npm or yarn classic** (root or a nested lockfile; C2 also has a bun root) | **C2** (nested npm, 2 packages: `esbuild`, `fsevents`; lockfile read only), **C5** = S2 (yarn classic, installed tree: 9 packages, 5 with `binding.gyp`), **C7** (nested npm, 2 packages: `esbuild`, `fsevents`; lockfile read only), **C10** (yarn classic with submodules, which delegates anyway; installed tree: 2 packages), **C12** = S1 (npm, installed tree: 7 packages, 3 with `binding.gyp`; its lockfile marks 8) | **5 of 5** |

**Census repositories that qualify: 0.** G1b's yarn 1 repository (C5) is refused by the rule itself, not only for the postinstall patch step that G1b named.

**Public repositories (18 evaluated of 34 candidate names probed).** The probe cloned each candidate without file contents and read its lockfile; I picked the 34 names myself from public knowledge (the corpus manifest, `docs/spikes/corpus/manifest.json`, was **not in the repository when I started**; it landed on main as CORPUS-1 while this work ran, so this probe is my own selection with a bias toward well-known libraries, and the manifest is covered separately below). Of the 34: 16 had an npm lockfile of version 2 or 3, 2 a yarn classic lockfile (evaluated by installing), 1 a lockfile version 1 (not evaluable), 1 a yarn berry lockfile (out of scope), and 14 had no lockfile the probe could find.

| Result | Repositories |
|---|---|
| Pass | koa, commander, yargs, jsdom (npm, by lockfile and confirmed on the installed tree), pug (yarn classic, by the installed tree): **5** |
| Refused, npm lockfile | mocha, jquery, marked, underscore, backbone, async, Leaflet, nodemailer, three.js, axios, superagent, jshint: **12** (10 of them name `fsevents`; 3 name `esbuild`; backbone, Leaflet and axios are refused for `fsevents` alone) |
| Refused, yarn classic installed tree | node-postgres (8 packages: 7 with scripts, 1 `binding.gyp`): **1** |

So **13 of the 18 are refused**. [measured counts; the share is a property of my selection and not of the population.] **Almost all of it is one optional macOS dependency**, `fsevents` (a native module that npm installs on macOS and flags through `binding.gyp`), and `esbuild`. A policy that allowed those two, or that recognised `fsevents` as a prebuilt binary, would change the eligible share a great deal; that is the owner's O2 question and **nothing was run with scripts on**.

**Corpus manifest (CORPUS-1, 43 selected repositories) [measured, lockfile level only].** The manifest records the lockfile kind of each repository: 11 pnpm, 9 none, 6 npm v1, 5 yarn classic, 3 yarn berry, 1 bun, 7 npm v2 or v3 and 1 npm shrinkwrap. Only the **8 npm v2, v3 and shrinkwrap** lockfiles carry `hasInstallScript`, so those were read at their pinned commits (a read-only fetch of one commit without file contents; [`corpus-lockfiles.json`](data/g1c/t0/corpus-lockfiles.json)): **6 of the 8 are refused** (`fsevents`, `core-js`, `esbuild`, `puppeteer`, `tree-sitter-*` and `aws-sdk` among the packages that declare scripts), **2 pass**, and one of the two is a shrinkwrap with no packages at all (a trivial pass). The 6 npm v1 lockfiles carry no such marker and the 5 yarn classic ones need an install to be read; **neither group was evaluated**. jquery is in both this list and my probe above and is counted in each.

The public repositories used and their pinned commits (a read-only clone, depth 1, at the SHA recorded at probe time): koa `d18008690898d60b11ee23951bb0cac219d61d08`, commander.js `a5a7dc084d4d2b7932e85ca049c5204e50a2c721`, yargs `3b865131b31e4bb9959c5bd34dc0a0a0dcf51630`, jsdom `a9029cfca4672f5d8e910b5b33938839a4b326ed` (its submodule is not checked out), pug `c323ed3e630b931bc04790efb509d34ac5927040`, node-postgres `2a5850fb0db18f5e40a642bbb4a4743de412ab54`.

## What I recommend the owner decides

This is a recommendation, not a change to the rule; the rule stays as registered and its verdict stands.

1. **Park Tier B as the rule says**, or **re-register the rule** with the one correction the data points to: the verification command for npm must be `npm ls --all --offline` alone, because `npm install --dry-run` is not read-only on every tree (P4), and a design that runs it is a design that fails C2b. With that single change the 5 qualifying repositories pass every check in this document (4 measured as such; P4 in the exploratory pair). I did not run the corrected rule.
2. **O2 (scripts on) is the real gate**: 0 of 5 census npm or yarn classic repositories qualify. Without a policy for `fsevents` and `esbuild`, Tier B would apply to few of the owner's own repositories, and **T3 could not use three census repositories**.
3. The pnpm result (part (a)) stands independently: for pnpm repositories a same-volume store is worth more than any Tier B work (R3 89.5%, R6 82.1%, R1 51.6%, with the store free). That is Tier A advice ("your store is on another volume"), as the design already says.

## What ran, under which rules

* **Owner approval O5 option (i), exactly:** the store and every cache (`npm_config_cache`, `YARN_CACHE_FOLDER`, `pnpm_config_store_dir`, `pnpm_config_cache_dir`, `PNPM_HOME`) live inside the isolated `hdiutil` APFS image; **one network fetch per repository per image** (`pnpm fetch`, or the frozen, script-free install of the source checkout for npm and yarn), without the sandbox; every other step (installs, checks, builds) ran frozen, lifecycle scripts off, offline, under a per-process `sandbox-exec` profile denying every outbound connection except loopback, with `env_clear`, a throwaway `HOME` and `TMPDIR`, no sudo, no global configuration or cache change, no toolchain installed. **Images with the fetch in the kept data: 53** (seed 32 + rerun 10 + exploratory 2, pnpm 8, scan 1); a few more were in runs that I stopped or discarded (a shake-down, a restart after a harness fix, the aborted pnpm attempt). **No existing cache was read** (none is on the image's volume).
* **Public repositories** were cloned read-only (`git clone`, depth 1), 34 candidates without file contents for the lockfile probe, 6 in full, and the 8 CORPUS-1 repositories with an npm v2, v3 or shrinkwrap lockfile at their pinned commit (one commit each, no file contents but the lockfile); they were then copied with `git clone --local --no-hardlinks` into the images like the census repositories. This is network use outside the per-image fetch, covered by the instruction that public repositories may be fetched by pinned SHA with a read-only clone.
* **Census originals** were read with `git ls-tree`, `git show` and `git count-objects` (`GIT_OPTIONAL_LOCKS=0`) and copied with `git clone --local --no-hardlinks`; nothing was built, installed or checked out in an original.
* **Machine discipline:** one repository and one image at a time, `nice -n 10`, host free-space guard of 3 times the projected total, no run left behind, every image of this work detached (two images of other sessions were attached while I worked and were not touched).
* **Pairs:** 2 for each seed row (1 for S2 in the rerun, 2 in the first run), **1 for each pnpm repository** (a time and space budget choice, so the pnpm figures have no range); the plain and seed arms alternate order with the pair index.

## Caveats

1. **Time is not claimed anywhere** (load 3.1 to 17.5 while measuring). Space is.
2. **The qualifying repositories are small** (4,817 to 10,915 entries, 183 to 474 MiB for 3 worktrees; the gaps between the arms, 171 to 460 MiB, are all above the 64 MiB noise floor). The 60 thousand and 145 thousand entry rows are refused repositories. **No heavy tree passed the scripts rule**, so the byte saving at those sizes is shown but not on an eligible repository.
3. **Entry counts** of S2 (143,049) differ from the spike's 144,679 by 1.1% (a different checkout state, [inferred]); S1's 60,211 equals the spike's.
4. **The first seed run's P4 and P6 records and S2's records are superseded** (harness defects: version probes in the image's `TMPDIR`; no per-command change detection). They stay in `seed-run1.jsonl` and are replaced in the summary by `seed-rerun.jsonl`. P4's first-run failure was real and is reproduced in the rerun.
5. **The key, the shape hash, the content hash and the capture rules are harness code, not the production design**; they follow the plan's text but are not tested against its eventual implementation.
6. **P4's build** differs in 4 output files in a way two fresh installs also differ in; the fresh baseline was added for the rerun only (P4, P6).
7. **C3a (key changes with any component)** is tested only as a unit test of the key function; in the runs it shows that the key is equal for every new worktree of one repository.
8. **Dry-run semantic:** the verdict comparison used the exit status and keyword counts of both check commands; on P1 to P3 and P6 they are equal between source and clone.

## Not done

* **No install scripts on** (owner decision O2 is open). No yarn berry, pnpm 12 as a seed, bun, Windows or Linux.
* **No census repository passes the scripts rule**, so no census seed clone was run on an eligible tree, and the census builds on seed clones were not run (T3 would need census repositories).
* **No quiet-machine timing.**
* **No fault injection** (that is T1b), no hook, no shim, no daemon, no production code, no frozen file.
* **`docs/brief.md` and `docs/sources.md` are not edited** (not owned paths); the orchestrator should record this verdict where the owner's decisions are recorded.

## Data safety and hygiene

* Census repositories are `C`/`S`/`R` labels only; the map from label to repository (names, paths, build commands) lived in a private directory outside Git and **was deleted at the end** with every command log. Records hold labels, classes and aggregates (counts, bytes, exit codes, booleans); no record contains a hash, a path, a package name or a line of command output. No census name, path, package name or file content is in a record, a log or this document.
* Before the pull request the whole diff and `docs/gates/data/g1c/` were searched for every census repository name on the owner's list and for the parent directory of the originals: no hit. (Public repository names and SHAs are in this document on purpose.)
* No originals were modified. `hdiutil info` showed no image of this work attached at the end, and no `cargo`, `node`, `npm`, `yarn`, `pnpm` or `sandbox-exec` process of this work was left.

## Reproduce

```sh
# map: tab separated, kept outside Git (see the harness header for the columns)
TREEPOOL_G1C_REPOS=<map> TREEPOOL_G1C_PRIVATE=<dir outside Git> TREEPOOL_G1C_OUT=<dir> \
  nice -n 10 cargo test --release -p treepool-conformance --test g1c_space \
  record_g1c_seed|record_g1c_pnpm|record_g1c_scan -- --ignored --nocapture --test-threads=1
python3 -I docs/gates/data/g1c/t0/summarize_g1c.py docs/gates/data/g1c/t0 > docs/gates/data/g1c/t0/summary.md
```

Raw data: [`seed-run1.jsonl`](data/g1c/t0/seed-run1.jsonl), [`seed-rerun.jsonl`](data/g1c/t0/seed-rerun.jsonl), [`p4-ls-only.jsonl`](data/g1c/t0/p4-ls-only.jsonl), [`pnpm.jsonl`](data/g1c/t0/pnpm.jsonl), [`scan.jsonl`](data/g1c/t0/scan.jsonl), [`host.jsonl`](data/g1c/t0/host.jsonl); generated tables: [`summary.md`](data/g1c/t0/summary.md).
