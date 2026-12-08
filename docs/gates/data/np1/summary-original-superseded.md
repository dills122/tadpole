> **SUPERSEDED (PR 139 review correction).** This is the summary as first generated (commit `b8b253c`). Its install-script counts and admission came from an installed-tree scan that also counted fixture `package.json` files bundled inside packages, so P1 and P3 were wrongly refused and test (b) read NO. It is kept unchanged below for the record. The corrected tables are in [`summary.md`](summary.md) and the corrected verdict in [`np1.md`](../../evidence/np1.md). The measurements in `np1.jsonl` were not changed.

# NB1 summary (generated)

pnpm 12.21.0 (launcher sha256 `719e574a5a066269424793824c37a2123c585bb8d90adc356470c655dab46924`, native sha256 `1d10621a2e24e340a16cefc50c36ded0f16b7abfe009f27fa2e3c60c34ce3642`), node v22.23.3, npm 10.9.9, yarn 1.22.19. N = 5. Flags: `--store-dir --cache-dir --config.node-linker=hoisted --config.package-import-method=clone --config.minimum-release-age=0 --ignore-scripts`. Started 2026-12-07T19:31:34-0500.

## Detection and admission

| Label | Repo | Own | Lockfile | Static decision | Reasons | Installed packages with install scripts (count) | Outside allow-list | Admit (strict) | Admit (allow-list) | Root lifecycle scripts |
|---|---|---|---|---|---|---|---|---|---|---|
| P1 | koajs/koa |  | npm 3 | engine |  | 1 | ljharb-monorepo-symlink-test | no | no | prepare |
| P2 | yargs/yargs |  | npm 3 | engine |  | 0 |  | yes | yes | prepare |
| P3 | tj/commander.js |  | npm 3 | engine |  | 1 | ljharb-monorepo-symlink-test | no | no |  |
| P4 | jsdom/jsdom |  | npm 3 | engine |  | 0 |  | yes | yes | prepare |
| P6 | pugjs/pug |  | yarn-classic 1 | refuse | R_WORKSPACES, R_RESOLVED_HOST |  | R_WORKSPACES, R_RESOLVED_HOST | no | no |  |
| Y1 | dills122/hd-keyring | yes | yarn-classic 1 | fallback | R_EXOTIC_SOURCE | 3 | R_EXOTIC_SOURCE | no | no | prepare |
| N1 | dills122/Stock-Talk | yes | npm 2 | engine |  | 0 |  | yes | yes |  |
| N2 | dills122/angular-seo | yes | npm 2 | engine |  | 6 | @angular/cli, @fortawesome/fontawesome-free, core-js, monorepo-symlink-test, nice-napi | no | no |  |
| N3 | dills122/mtg-processor | yes | npm 1 | fallback | R_NPM_LOCK_V1, R_WORKSPACES |  | R_NPM_LOCK_V1, R_WORKSPACES | no | no |  |
| N4 | dills122/nedb | yes | npm 3 | engine |  | 0 |  | yes | yes |  |
| N5 | dills122/independent-reviewer | yes | npm 3 | fallback | R_ENGINES_NODE | 5 | R_ENGINES_NODE | no | no |  |
| N6 | nodegit/nodegit |  | npm 2 | refuse | R_EXOTIC_DEPENDENCY, R_RESOLVED_HOST |  | R_EXOTIC_DEPENDENCY, R_RESOLVED_HOST | no | no | install, postinstall |
| N7 | mozilla/pdf.js |  | npm 3 | engine |  | 3 | core-js, ljharb-monorepo-symlink-test, puppeteer | no | no |  |
| N8 | jquery/jquery |  | npm 3 | fallback | R_RC_SETTINGS | 4 | R_RC_SETTINGS | no | no | prepare |

## Per-repository result (engine tree against native twin)

Pass = engine passes wherever native passes. `n/a` = fails natively or has no command. Dependencies = S1 (lockfile) and S2 (declared dependencies present at satisfying versions).

| Label | Repo | Admitted (allow-list) | Native install | Engine install (4 trees) | Deps S1 | Deps S2 | Build (native / engine) | Test (native / engine) | Start (native / engine) | npm ls (nat / eng) | Result |
|---|---|---|---|---|---|---|---|---|---|---|---|
| P1 | koajs/koa | no (scripts row) | ok | 4 of 4 | only pnpm 0, only native 0 | missing 0, unsatisfied 0 of 25 | ok / ok | ok / ok | ok / ok | rc0/prob1/same / rc0/prob1/same | PASS |
| P2 | yargs/yargs | yes | ok | 4 of 4 | only pnpm 0, only native 0 | missing 0, unsatisfied 0 of 28 | ok / ok | ok / ok | ok / ok | rc0/prob4/same / rc0/prob4/same | PASS |
| P3 | tj/commander.js | no (scripts row) | ok | 4 of 4 | only pnpm 0, only native 0 | missing 0, unsatisfied 0 of 10 | ok / ok | ok / ok | ok / ok | rc0/prob1/same / rc0/prob1/same | PASS |
| P4 | jsdom/jsdom | yes | ok | 4 of 4 | only pnpm 12, only native 0 | missing 0, unsatisfied 0 of 41 | ok / ok | rc1 / rc1 | ok / ok | rc0/prob26/same / rc0/prob35/same | FAIL: deps (S1 12 versions only in pnpm lock) |
| P6 | pugjs/pug | no | not run | | | | | | | | refused: R_RESOLVED_HOST |
| Y1 | dills122/hd-keyring | no (R_EXOTIC_SOURCE) | ok | 0 of 4 |  |  | ok / - | ok / - | up / - | - / - | FAIL: deps (no engine tree), build, start, test |
| N1 | dills122/Stock-Talk | yes | ok | 4 of 4 | only pnpm 0, only native 0 | missing 0, unsatisfied 0 of 7 | - / - | ok / ok | rc1 / rc1 | rc0/prob0/same / rc0/prob0/same | PASS |
| N2 | dills122/angular-seo | no (scripts row) | ok | 4 of 4 | only pnpm 0, only native 0 | missing 0, unsatisfied 0 of 31 | ok / ok | rc124 / rc124 | up / up | rc0/prob38/same / rc0/prob40/same | PASS |
| N3 | dills122/mtg-processor | no | not run | | | | | | | | detection falls back: R_NPM_LOCK_V1,R_WORKSPACES |
| N4 | dills122/nedb | yes | ok | 4 of 4 | only pnpm 4, only native 2 | missing 0, unsatisfied 0 of 11 | - / - | ok / ok | ok / ok | rc0/prob0/same / rc1/prob5/same | FAIL: deps (S1 4 versions only in pnpm lock; npm ls sanity rc1) |
| N5 | dills122/independent-reviewer | no (R_ENGINES_NODE) | ok | 4 of 4 | only pnpm 0, only native 0 | missing 0, unsatisfied 0 of 25 | ok / ok | ok / rc1 | rc1 / rc1 | rc0/prob32/same / rc0/prob32/same | FAIL: test |
| N6 | nodegit/nodegit | no | not run | | | | | | | | refused: R_RESOLVED_HOST |
| N7 | mozilla/pdf.js | no (scripts row) | ok | 4 of 4 | only pnpm 0, only native 7 | missing 0, unsatisfied 0 of 52 | - / - | - / - | rc1 / rc1 | rc0/prob88/same / rc0/prob88/same | PASS |
| N8 | jquery/jquery | no (R_RC_SETTINGS) | ok | 4 of 4 | only pnpm 0, only native 0 | missing 0, unsatisfied 0 of 33 | ok / ok | rc1 / rc1 | up / up | rc0/prob47/same / rc0/prob47/same | PASS |

## Saving at N = 5 (free-space delta, store counted once, 64 MiB floor)

| Label | Repo | Plain, 4 added worktrees (MiB) | Engine, store + 4 trees (MiB) | Store allocated (MiB) | Saved at N=5 | Gap above floor | Multi-linked files | Staging path embeds (bin symlink / state file / package file) |
|---|---|---|---|---|---|---|---|---|
| P1 | koajs/koa | 245.0 | 84.9 | 102.4 | 52.3% | yes | 0 | 0 / 1 / 0 |
| P2 | yargs/yargs | 517.6 | 222.8 | 232.5 | 45.6% | yes | 0 | 0 / 1 / 0 |
| P3 | tj/commander.js | 414.6 | 195.6 | 202.0 | 42.3% | yes | 0 | 0 / 1 / 0 |
| P4 | jsdom/jsdom | 360.2 | 148.4 | 214.9 | 47.0% | yes | 0 | 0 / 1 / 0 |
| N1 | dills122/Stock-Talk | 80.7 | 32.2 | 38.0 | 48.0% | NO | 0 | 0 / 1 / 0 |
| N2 | dills122/angular-seo | 1,987.7 | 589.9 | 708.3 | 56.3% | yes | 0 | 0 / 1 / 0 |
| N4 | dills122/nedb | 275.3 | 80.8 | 102.9 | 56.5% | yes | 0 | 0 / 1 / 0 |
| N5 | dills122/independent-reviewer | 729.1 | 203.9 | 288.2 | 57.6% | yes | 0 | 0 / 1 / 0 |
| N7 | mozilla/pdf.js | 1,431.4 | 504.6 | 612.6 | 51.8% | yes | 0 | 0 / 1 / 0 |
| N8 | jquery/jquery | 1,078.0 | 358.2 | 466.0 | 53.4% | yes | 0 | 0 / 1 / 0 |

## Resolution drift and layout differences

| Label | Repo | Lock: only pnpm | Lock: only native | Tree pkgs native / engine | Tree: only native | Tree: only engine | Bins only native | Bins only engine |
|---|---|---|---|---|---|---|---|---|
| P1 | koajs/koa | 0 | 0 | 364 / 364 | 0 | 0 | 0 | 0 |
| P2 | yargs/yargs | 0 | 0 | 333 / 333 | 0 | 0 | glob | 0 |
| P3 | tj/commander.js | 0 | 0 | 214 / 214 | 0 | 0 | 0 | 0 |
| P4 | jsdom/jsdom | 12 | 0 | 198 / 200 | 0 | 2 | 0 | 0 |
| N1 | dills122/Stock-Talk | 0 | 0 | 139 / 139 | 0 | 0 | 0 | 0 |
| N2 | dills122/angular-seo | 0 | 0 | 969 / 969 | 0 | 0 | which | node-which |
| N4 | dills122/nedb | 4 | 2 | 203 / 205 | 2 | 4 | glob | 0 |
| N5 | dills122/independent-reviewer | 0 | 0 | 94 / 94 | 0 | 0 | 0 | 0 |
| N7 | mozilla/pdf.js | 0 | 7 | 763 / 756 | 7 | 0 | 0 | 0 |
| N8 | jquery/jquery | 0 | 0 | 700 / 700 | 0 | 0 | 0 | 0 |

## Install scripts (scripts were OFF in both arms)

| Label | Repo | Packages needing scripts | Names (reason) |
|---|---|---|---|
| P1 | koajs/koa | 1 | ljharb-monorepo-symlink-test (postinstall) |
| P2 | yargs/yargs | 0 |  |
| P3 | tj/commander.js | 1 | ljharb-monorepo-symlink-test (postinstall) |
| P4 | jsdom/jsdom | 0 |  |
| Y1 | dills122/hd-keyring | 3 | core-js-pure (postinstall), fsevents (binding.gyp+install), monorepo-symlink-test (postinstall) |
| N1 | dills122/Stock-Talk | 0 |  |
| N2 | dills122/angular-seo | 6 | @angular/cli (postinstall), @fortawesome/fontawesome-free (postinstall), core-js (postinstall), esbuild (postinstall), monorepo-symlink-test (postinstall), nice-napi (binding.gyp+install) |
| N4 | dills122/nedb | 0 |  |
| N5 | dills122/independent-reviewer | 5 | tree-sitter-go (binding.gyp+install), tree-sitter-java (binding.gyp+install), tree-sitter-javascript (binding.gyp+install), tree-sitter-python (binding.gyp+install), tree-sitter-typescript (binding.gyp+install) |
| N7 | mozilla/pdf.js | 3 | core-js (postinstall), ljharb-monorepo-symlink-test (postinstall), puppeteer (postinstall) |
| N8 | jquery/jquery | 4 | @swc/core (postinstall), commitplease (install), core-js-bundle (postinstall), ljharb-monorepo-symlink-test (postinstall) |

## Go / no-go (design section 5, thresholds fixed before the run)

* Admitted (allow-list on): P2, P4, N1, N4. Admitted (strict scripts row): P2, P4, N1, N4.
* Admitted repositories failing only check 1 (a failure the spine's own S1, S2 or npm ls sanity would catch and fall back on): P4, N4
* (a) every admitted repository that passes natively passes all four on the engine tree: **NO** (failing: P4, N4)
* (a2) profile `npm`: admitted repositories passing all four: P2, N1 -> **ok**
* (a2) profile `yarn-classic`: admitted repositories passing all four: none -> **DROP the profile from the spine**
* (b) saving at N=5 at least 50% on at least 2 admitted repositories: N4 -> **NO**
* (c) the real-store read-back guard fired: **never**. Default-store stat guard: unchanged, unchanged.
