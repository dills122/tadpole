# NP1: the pnpm engine go/no-go (NB1) on real repositories

> **Archived harness · 2026-12-17.** [Restore the spike scripts](../../archived/research-2026-12-17.md) in a disposable checkout before using the historical commands below.

2026-12-07 · worker NP-1 measurement run · authority: the owner's measurement approval of 2026-12-08 (the run of [node-pnpm-engine.md](../../design/node-pnpm-engine.md) section 5, rev 2, on the owner's lowered bar) · harness: [`docs/spikes/node-pnpm/`](../../spikes/node-pnpm/) · raw records: [`np1.jsonl`](../data/README.md) · generated tables: [`summary.md`](../data/np1/summary.md) · related: [Gate 1c](../gate-1c.md).

Labels follow the [charter](../../swarm-charter.md) section 7: **[measured]**, **[modeled]**, **[inferred]**, **[unverified]**. Repository labels (`P1` to `P6`, `Y1`, `N1` to `N8`) are local to this document. Every repository is **public**: the owner's own public repositories named in the [corpus manifest](../../spikes/corpus/manifest.json) plus well-known open source. No private repository, no census repository, no token and no private registry was used.

## Verdict

**NO-GO, applying the registered tests as written.** Thresholds were not changed after the run.

| Registered test | Result |
|---|---|
| (a) every admitted repository that passes natively passes all four checks on the engine tree | **NO.** 6 repositories were admitted (P1, P2, P3, P4, N1, N4). P1, P2, P3 and N1 pass. **P4 and N4 fail check 1**, both on the lockfile test S1 (details below). Build, test and start matched the native twin on every admitted repository. |
| (a2) each profile has at least one admitted repository passing all four | **npm: yes** (P1, P2, P3, N1). **yarn classic: none**, so the profile is **dropped from the spine** as registered: the one yarn classic repository that can be built without workspaces (Y1) is sent to fallback by detection, and `pnpm import` itself refuses it (`ERR_PNPM_EXOTIC_SUBDEP`). |
| (b) saving at least 50% at N=5 on at least 2 admitted repositories | **YES.** P1 (52.3%) and N4 (56.5%) of the 6 admitted repositories; P2 45.6%, P3 42.3%, P4 47.0% and N1 48.0% (N1's gap is also below the 64 MiB floor) do not. After the review correction below; the first version of this document said NO. |
| (c) the real-store read-back guard never fires | **Met.** It ran before every pnpm process (41 read-backs in the final records) and always read back the image. |

**What the measurements say under the owner's lowered bar** (all [measured] unless marked): on the 10 repositories the engine could be built for, **every build, test and start/smoke that passes on the native twin also passes on the engine tree, with one exception, N5's test, which I read as a timing flake** (below, [inferred], not retried). 8 of the 10 trees also pass the dependency checks; the two that do not (P4, N4) fail on resolution drift that the spine's own S1 check catches. So the engine tree **works and runs normally** wherever it is built. What fails the registered tests is **the drift on 2 of the 6 admitted repositories and the yarn classic profile**: detection admits 6 of the 10 (the other four are N2, N5, N7 and N8, by the scripts, `engines.node` and `.npmrc` rows), the saving at N=5 is 52% at the median with 4 of 10 repositories below 50%, and yarn classic has no working case.

**Sensitivity, not a verdict** (changing the rule after the run is not allowed): (a) passes if a failure that S1, S2 or the `npm ls` sanity catches counts as "detected and sent to fallback", because P4 and N4 are exactly those cases and the spine would hand them back to the native manager. Under that reading, with yarn classic dropped from the spine as (a2) already requires, the **npm profile alone would meet all four tests**: (a) on P1, P2, P3 and N1, (a2) on the same four, (b) on P1 and N4, (c) never fired. Whether to read the rule that way is the owner's call; I did not.

## What ran

**Selection, stated before the run.** G1c P1 to P4 and P6; the corpus's npm v2, v3 and shrinkwrap repositories; yarn classic Y1; 6 of the owner's own repositories (Stock-Talk, angular-seo, mtg-processor, nedb, independent-reviewer, hd-keyring). **Deviations:** (1) P6 (pug, yarn workspaces) and N3 (mtg-processor) are **detection only**: both have workspaces, which the matrix sends to fallback; nothing was built. N3's "shrinkwrap" is lockfile v1, so it falls back on that too. (2) `webpack/webpack`, which the design note names as the yarn stress case, was **not run**: it is not in the owner's list and costs 463 MiB of clone, 105 thousand files and a gyp-bearing `prepare`. (3) Y1 and N6 were **run twice**; see "Harness correction". (4) **The pnpm is 12.21.0, not 12.26.0** (E-1 to E-6 of the note used 12.26.0, which exists on this machine only inside the default pnpm store, which I did not open). 12.21.0 was copied as a file tree from `~/Library/pnpm/.tools`, outside the store. The launcher's SHA-256 is `719e574a5a066269424793824c37a2123c585bb8d90adc356470c655dab46924` and the native binary's `1d10621a2e24e340a16cefc50c36ded0f16b7abfe009f27fa2e3c60c34ce3642`. Node 22.23.3, npm 10.9.9, yarn 1.22.19.

**Per repository, two disposable APFS images**, one per arm, each filled by exactly one network fetch of lockfile-pinned packages:

* **Native twin** (image P): the pinned commit cloned `--local --no-hardlinks`; `npm ci --ignore-scripts` or `yarn install --frozen-lockfile --ignore-scripts` in the main checkout with the cache inside the image (the one fetch); four more worktrees installed offline from that cache (the plain-Git arm at N=5); then the checks.
* **Engine** (image E): same clone; four worktrees; per worktree a stage directory outside the repository (`package.json` with `packageManager` stripped, the native lockfile), `pnpm import` then `pnpm install --frozen-lockfile --ignore-scripts` with `--store-dir`, `--cache-dir`, `--config.node-linker=hoisted`, `--config.package-import-method=clone`, `--config.minimum-release-age=0` **as flags only** (the first worktree is the one fetch; the other three run `--offline` with the generated lockfile reused, a shortcut a product would take by caching it per native lockfile hash); publication by one exclusive `rename` of `node_modules` into the worktree; then the checks on the first worktree.
* **Checks**, on the main checkout of image P and the first worktree of image E, in the order build, test, start: the declared build (Gate 1c's commands for P1 to P4; else the first of `build` and `compile`), `npm test` or `yarn test`, and the declared `start`, `dev` or `serve` (alive after 15 s counts as up) or, where none exists, `require()` of the package. Timeouts 600, 300 and 15 s. Run by the user's own native manager on both trees, as in the product. Scripts are off for **install** in both arms (so a repository that needs them fails on both and counts as n/a).
* **Safety**: every process under its own `sandbox-exec` profile that denies the real home directory for reads and writes, with a cleared environment and a throwaway `HOME`; outbound network denied (loopback only) except for the one fetch per image and the read-only `git fetch` of each pinned commit. Node, npm, yarn and pnpm ran from a copy in a temporary tools directory outside the home. No sudo, no global configuration, no secrets. Repositories with `.npmrc` or `.yarnrc` registry or credential lines, or lockfile hosts outside the public registries and GitHub's public tarball host, are refused before any install (none had registry or credential lines; two had lockfile hosts outside the public registries: N6, a git-over-ssh dependency, and P6, whose host was not recorded and which falls back on workspaces anyway). Before every pnpm process that could install, `pnpm store path` and `pnpm config get cache-dir` were run with the same flags and read back; each had to resolve inside the image. **It never read back anything else** (the guard did not fire), and a `stat` of the default store and cache directories before and after was unchanged in both runs [measured; other pnpm users on the host could change those, none did].

## Result per repository

Pass means the engine tree passes wherever the native twin passes. `n/a` = the native twin fails or has no command. Dependencies = check 1 (S1: nothing in pnpm's lock that the native lockfile does not name; S2: every declared dependency present at a satisfying version; the read-only `npm ls --all --offline` equal to the native exit code).

| Label | Repository | Lockfile | Admitted by detection | Deps (check 1) | Build | Test | Start | Result |
|---|---|---|---|---|---|---|---|---|
| P1 | koajs/koa | npm 3 | yes | pass | pass | pass | pass | **PASS** |
| P2 | yargs/yargs | npm 3 | yes | pass | pass | pass | pass | **PASS** |
| P3 | tj/commander.js | npm 3 | yes | pass | pass | pass | pass | **PASS** |
| P4 | jsdom/jsdom | npm 3 | yes | **fail** (S1: 12 versions only in pnpm's lock) | pass | n/a (needs github.com at test time, fails natively) | pass | **FAIL** (check 1) |
| N1 | dills122/Stock-Talk | npm 2 | yes | pass | n/a (no command) | pass | n/a (no `main`, fails natively) | **PASS** |
| N2 | dills122/angular-seo | npm 2 | no (scripts row: `@angular/cli`, `@fortawesome/fontawesome-free`, `core-js`, `nice-napi`; `esbuild` would be tolerated) | pass | pass | n/a (Karma cannot start Chrome, times out natively) | pass (`ng serve` up) | **PASS** |
| N4 | dills122/nedb | npm 3 | yes | **fail** (S1: 4 versions only in pnpm's lock, 2 only in npm's; `npm ls` exits 1 on the engine tree, 0 natively) | n/a (no command) | pass | pass | **FAIL** (check 1) |
| N5 | dills122/independent-reviewer | npm 3 | no (`engines.node` is `>=24.0.0 <25`, node here is 22; and 5 `tree-sitter-*` packages) | pass | pass | **fail** (1 of 908) | n/a | **FAIL** (not admitted; see flake note) |
| N7 | mozilla/pdf.js | npm 3 | no (scripts row: `core-js`, `puppeteer`) | pass | n/a (no command) | n/a (no command) | n/a (smoke fails natively) | **PASS** (checks mostly n/a) |
| N8 | jquery/jquery | npm 3 | no (`R_RC_SETTINGS` on `save-exact=true`, which is an over-broad row of mine and does not affect installs; the scripts row also refuses it: `@swc/core`, `commitplease`, `core-js-bundle`) | pass | pass | n/a (fails natively) | pass (up) | **PASS** |
| Y1 | dills122/hd-keyring | yarn classic | no (`R_EXOTIC_SOURCE`) | **no engine tree** | not run on engine | not run | not run | **`pnpm import` fails: `ERR_PNPM_EXOTIC_SUBDEP`** |
| P6 | pugjs/pug | yarn classic, workspaces | no (workspaces) | detection only | | | | falls back |
| N3 | dills122/mtg-processor | npm shrinkwrap v1, workspaces | no | detection only | | | | falls back |
| N6 | nodegit/nodegit | npm 2 | no (a git+ssh dependency on `git@github.com`, which would need credentials) | refused, nothing installed | | | | refused |

Notes on the cells that need them:

* **N5's test failure** is `safe.directory preflight`, subtest "discards overflow and stops its producer before running Git": the log says `Git command timed out after 100 ms`. The same 908 tests passed on the native twin. The test sets a 100 ms deadline and ran on a machine with a load average of 35 to 56. I read it as a timing flake [inferred]; **it was not retried** (one run, no retry loops), so by the registered rule it is a failure. N5 is not an admitted repository, so it does not enter (a).
* **P4** and **N4** are the two real differences, both in resolution:
  * N4 (nedb) has an npm `overrides` entry for `mocha` (`diff` 8.0.3, `serialize-javascript` 7.0.5) [measured from its `package.json`]. `pnpm import` ignores it, so pnpm locks `diff@7.0.0` and `serialize-javascript@6.0.2` and drops npm's, and `npm ls` then reports the tree invalid (exit 1). S1 and the `npm ls` sanity both catch it. A detection row on `overrides` would catch it before any install.
  * P4 (jsdom): the 12 versions only in pnpm's lock are optional platform packages (`@napi-rs/canvas-*`), which the npm lockfile never listed; the engine tree also installed two of them (`@napi-rs/canvas` and its darwin-arm64 package) that the native tree does not have. [measured]; the cause (pnpm resolving an optional dependency chain outside the lock) is [inferred]. S1 catches it.
* **Other differences that did not fail a check:** N7 (pdf.js) has 7 packages npm installed and the engine tree lacks (nested duplicates pnpm did not need; its declared dependencies are all present). Bins that differ [measured]: `glob` is in the native `.bin` only on P2 and N4; on N2 the top-level `which` bin exists natively while the engine tree has `node-which` instead. A script that calls such a bin would fail on the engine tree; none of the declared scripts here did.
* **Same on every engine tree** [measured]: 0 multiply-linked files; `.bin` entries are relative symlinks; the staging path appears in exactly one file (`.pnpm-workspace-state-v1.json`); the stage directory held only `package.json`, the native lockfile and `pnpm-lock.yaml`; `git status --porcelain` is empty and tracked files are unchanged in both arms; **no `node_modules/.package-lock.json`** (the user's first `npm install` will therefore plan changes, see E-6). `npm ls --all --offline` changed nothing on any tree.
* **Root lifecycle scripts** (`prepare` on P1, P2, P4, Y1, N8) are skipped by `--ignore-scripts` in both arms; the declared build is run explicitly, so the checks do not show what a user's own `npm install` would have produced through `prepare`. [unverified]

## Saving at N = 5

Free-space delta of the image, `sync` and 1.5 s settle, one run per repository. Plain Git: the user's main checkout plus four added worktrees installed by the native manager from its cache. Engine: the same main checkout plus the store, filled once, and four clone-imported trees. The main checkout's install `D` is taken as a quarter of the plain delta and counted in both arms [modeled]. The 64 MiB floor is a gap between arms, not a size.

| Label | Plain, 4 added (MiB) | Engine, store + 4 trees (MiB) | Saved at N=5 | Gap above the floor |
|---|---|---|---|---|
| P3 commander | 414.6 | 195.6 | 42.3% | yes |
| P2 yargs | 517.6 | 222.8 | 45.6% | yes |
| P4 jsdom | 360.2 | 148.4 | 47.0% | yes |
| N1 Stock-Talk | 80.7 | 32.2 | 48.0% | **no** |
| N7 pdf.js | 1,431.4 | 504.6 | 51.8% | yes |
| P1 koa | 245.0 | 84.9 | 52.3% | yes |
| N8 jquery | 1,078.0 | 358.2 | 53.4% | yes |
| N2 angular-seo | 1,987.7 | 589.9 | 56.3% | yes |
| N4 nedb | 275.3 | 80.8 | 56.5% | yes |
| N5 independent-reviewer | 729.1 | 203.9 | 57.6% | yes |

Median 52.0%. The design note's model gave 57.2% [modeled]; the measured values are lower on the small repositories (the store is a full copy of what one install holds, and its allocated bytes exceed one tree's: 38 to 709 MiB). Four of ten are below 50%.

## Install scripts (scripts off in both arms)

Installed packages that declare `install`, `preinstall` or `postinstall`, or ship a `binding.gyp` [measured: the installed-tree scan of the run], **minus verified bundled fixtures** (see "Review correction"). This sizes the proposed `fsevents` / `esbuild` allow-list.

| Repository | Packages | Names |
|---|---|---|
| P1, P2, P3, P4, N1, N4 | 0 | none |
| N7 pdf.js | 2 | `core-js`, `puppeteer` |
| N8 jquery | 3 | `@swc/core`, `commitplease`, `core-js-bundle` |
| N2 angular-seo | 5 | `@angular/cli`, `@fortawesome/fontawesome-free`, `core-js`, `esbuild`, `nice-napi` (gyp and install) |
| N5 independent-reviewer | 5 | the five `tree-sitter-*` packages (gyp and install) |
| Y1 hd-keyring (yarn) | 2 | `core-js-pure`, `fsevents` (gyp and install) |

**5 of 11 repositories have at least one** (4 of the 10 npm repositories that were built, plus Y1). `fsevents` appears in 1 installed tree (Y1, an old gyp-bearing version) and `esbuild` in 1 (N2). **The proposed allow-list admits no repository that the strict row refuses**: N2 still has `@angular/cli`, `@fortawesome/fontawesome-free`, `core-js` and `nice-napi`; N7 `core-js` and `puppeteer`; N8 `@swc/core`, `commitplease` and `core-js-bundle`; N5's five `tree-sitter-*` are gyp builds; Y1 is not admitted for another reason. None of these changed a build, test or start on either arm, because both arms ran with scripts off; whether any is needed for real use is [unverified]. The npm lockfiles of N1, N2, N7 and N8 mark `fsevents`, but for N1 (`fsevents@2.3.2`) the installed scan found no script, which agrees with the published archive (it ships a prebuilt `fsevents.node` and neither a `binding.gyp` nor a lifecycle script); the lockfile's `hasInstallScript` mark is not the registered rule and is not used.

## Resolution drift per repository

With `--config.minimum-release-age=0`. Lock = versions in pnpm's lockfile against the native lockfile; tree = every `name@version` installed at any depth.

| Repository | Lock: only pnpm | Lock: only native | Tree: only engine | Tree: only native | Cause |
|---|---|---|---|---|---|
| P1, P2, P3, N1, N2, N5, N8 | 0 | 0 | 0 | 0 | none |
| P4 jsdom | 12 | 0 | 2 | 0 | optional platform packages (above) |
| N4 nedb | 4 | 2 | 4 | 2 | npm `overrides` (above) |
| N7 pdf.js | 0 | 7 | 0 | 7 | duplicates pnpm did not need |

## Known unsupported, and the row that would catch each

| Failure | Where | Row or check that catches it |
|---|---|---|
| npm `overrides` ignored | N4 | add a detection row on `overrides` (also caught after install by S1 and the `npm ls` sanity) |
| optional dependency chain resolved outside the lock | P4 | S1 |
| git-resolved sub-dependency refused by pnpm | Y1 | `R_EXOTIC_SOURCE` (lockfile host `codeload.github.com`); `pnpm import` fails first |
| workspaces | P6, N3 | `R_WORKSPACES` (not built) |
| bins of hoisted transitive packages differ | P2, N4, N2 | none today; detection cannot see it. Would need a bin comparison against the lockfile |
| `.npmrc` setting the engine cannot replicate (`legacy-peer-deps` and similar) | none measured; N8's `save-exact=true` hit the row by mistake, so the row's list needs `save-exact`, `include` and `omit` reviewed | `R_RC_SETTINGS` |
| `engines.node` outside the node on `PATH` | N5 | `R_ENGINES_NODE` |
| install scripts | 5 of 11 (N2, N5, N7, N8, Y1) | scripts row |
| git over ssh, credentials | N6 | refused before any install |

## Review correction (PR 139)

The first version of this document counted install scripts with an unrestricted walk over every `package.json` under `node_modules`. That also counted files bundled inside packages: `ljharb-monorepo-symlink-test` is a test fixture inside `resolve` whose `postinstall` npm never runs, and `monorepo-symlink-test` is the same kind of file. It wrongly refused P1 and P3 and flipped test (b) to NO. A second review then showed that my first fix, taking the lockfile's `hasInstallScript` marks instead, is **not** the registered rule (it would refuse N1 for `fsevents@2.3.2`, which has no script in the installed tree). Final correction:

* `detect.py` now finds installed packages by walking `node_modules` the way `installed_pkg_set` does (real package roots and their nested `node_modules` only), with a regression test in `selftest.py`. New records carry `install_scripts.scanner = "package-roots"` and need no correction.
* The committed records come from the first scanner and stay **unchanged**. For them, `summarize.py` removes only names that are **verified fixtures**, listed with provenance in [`scan-corrections.json`](../data/README.md): `verify_fixtures.py` reads each pinned commit's lockfile (read-only, blobless fetch of one public commit per repository) and removes a name only if the lockfile has **no entry** for it (npm and yarn install only locked packages, so such a name cannot be an installed package root). Six entries: `ljharb-monorepo-symlink-test` on P1, P3, N7, N8; `monorepo-symlink-test` on N2 and Y1. Everything else the scan reported stays, including every name that has a lockfile entry.
* Effect: admission is P1, P2, P3, P4, N1 and N4 (under the strict row and under the allow-list alike); **(b) is YES** (P1, N4); the verdict stays NO-GO because (a) (P4, N4) and the yarn half of (a2) still fail. The first correction's claim that the allow-list admits N1 is withdrawn.

### Original verdict and admission, superseded

Kept for the record; **superseded by the corrected tests above**. The original generated tables are in [`summary-original-superseded.md`](../data/np1/summary-original-superseded.md); the measurements in `np1.jsonl` are unchanged.

| Registered test | Original reading (superseded) | Corrected reading |
|---|---|---|
| Admitted repositories | P2, P4, N1, N4 (P1 and P3 refused by the fixture `ljharb-monorepo-symlink-test`) | P1, P2, P3, P4, N1, N4 |
| (a) | NO (P4, N4 fail check 1) | **NO** (P4, N4 fail check 1; unchanged) |
| (a2) | npm ok (P2, N1); yarn classic dropped | **npm ok (P1, P2, P3, N1); yarn classic dropped** (unchanged) |
| (b) | NO (only N4 at 56.5% of the 4 admitted) | **YES** (P1 52.3% and N4 56.5%) |
| (c) | met | **met** (unchanged) |
| Verdict | NO-GO | **NO-GO** (on (a) and the yarn half of (a2)) |

Original install-script table (superseded): P1 and P3 `ljharb-monorepo-symlink-test`; P2, P4, N1, N4 none; N2 `@angular/cli`, `@fortawesome/fontawesome-free`, `core-js`, `esbuild`, `monorepo-symlink-test`, `nice-napi`; N5 five `tree-sitter-*`; N7 `core-js`, `ljharb-monorepo-symlink-test`, `puppeteer`; N8 `@swc/core`, `commitplease`, `core-js-bundle`, `ljharb-monorepo-symlink-test`; Y1 `core-js-pure`, `fsevents`, `monorepo-symlink-test`.

## Harness correction

My first classification refused any lockfile host that was not a public registry, which stopped Y1 (one package resolved from `codeload.github.com`, GitHub's public tarball host) and N6 before installing. The design note says such repositories **fall back**; it does not say refuse. I changed the rule so that GitHub's public tarball hosts are a fall-back reason (`R_EXOTIC_SOURCE`) and every other non-registry host still refuses, ran the self-test, and **re-ran only Y1 and N6 once**. The first records of both stay in `np1.jsonl` (superseded; the summarizer takes the last record of a label). N6 is still refused (`git@github.com` over ssh). P6's detection record was made with the old rule and was not redone: it falls back on workspaces either way.

## What I would fix first

1. **The two drift cases, before anything else.** On the repositories where the engine tree was built, build, test and start matched the native twin. What fails registered test (a) is P4 and N4, both resolution drift (optional platform packages; npm `overrides`). S1 and the `npm ls` sanity already catch them after the install, and a detection row on `overrides` catches N4 before it. The rest of admission: the scripts row refuses N2, N7 and N8, `engines.node` and the scripts row refuse N5; the proposed `fsevents` and `esbuild` allow-list admits none of them, so the scripts row needs the names in the table above (`core-js*`, `puppeteer`, `@swc/core`, ...) to be a decision, not a guess.
2. **Add the S1-visible rows to detection** (npm `overrides`; optional platform packages) so that they fall back before an install, not after.
3. **The saving is thin by construction** (the store is a second full copy next to the user's own checkout): 4 of 10 repositories are below 50% and the median is 52%. It will not reach the registered bar on small repositories whatever the detection does. Tier B's seed clone (93% to 98%) stays the stronger option for qualifying repositories.
4. **Drop the yarn classic profile** until a repository without git-resolved sub-dependencies is shown to work; one candidate failed and nothing else was measured.

## Not done and caveats

* **No timing claimed.** The load average was 4 to 56 during the run (other sessions on the host); durations are in the records but are not claimable. N5's flake is the visible cost of that load.
* One run per repository, one pair of arms: no ranges. N5's test failure was not retried.
* Y1 is the only yarn classic repository that could be run; `webpack/webpack` was not run. The 6 npm v1 lockfiles, yarn berry, pnpm, bun and the other workspace repositories fall back by detection and were not run.
* Scripts stayed off, so nothing here shows whether a repository that needs them would work on an engine tree.
* The engine's lockfile for worktrees 2 to 4 was copied from worktree 1 (same inputs); that is cheaper than running `pnpm import` four times and was not measured against it.
* pnpm 12.21.0, not 12.26.0: the E-1 to E-6 numbers of the design note are for another version.
* `docs/brief.md` and `docs/sources.md` are not edited (not owned paths); the orchestrator should record the verdict where decisions are recorded.

## Data hygiene

Records hold labels, public repository names and pins, exit codes, counts, byte numbers, package names and one scrubbed first error line (at most 160 characters, paths replaced). No log text, token or home path is stored (the writer refuses records containing `/Users/` or `/private/tmp`). Raw logs stayed in a temporary directory outside Git and were deleted. Every image of this run was detached and deleted; no `node`, `npm`, `yarn` or `pnpm` process of this work was left.

## Reproduce

```sh
python3 -I docs/spikes/node-pnpm/np1.py selftest        # offline, no network
python3 -I docs/spikes/node-pnpm/np1.py run             # one run; stage the tools first, see the README
python3 -I docs/spikes/node-pnpm/summarize.py docs/gates/data/np1 > docs/gates/data/np1/summary.md
```
