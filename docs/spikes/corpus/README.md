# CORPUS-1: the Tadpole engine over real repositories

2026-12-07 · item CORPUS-1 of the alpha lane · results and findings in [`docs/gates/evidence/corpus.md`](../../gates/evidence/corpus.md).

A correctness and space census. It records no timings and makes no timing claim. Nothing is installed or built. Network use is read-only `git clone` over HTTPS of public repositories and read-only GitHub API calls for public metadata (owner offer of 2026-12-07: the owner's public repositories plus well-known open source). Nothing is pushed, forked or filed.

| File | What it is |
|---|---|
| [`manifest.json`](manifest.json) | The corpus: id, URL, pinned SHA, classification columns, reason for the pick, and the entries skipped over 500 MiB. |
| [`manifest-table.md`](manifest-table.md) | The same, as a table. |
| [`build_manifest.py`](build_manifest.py) | Builds both from the raw data below (offline). Picks and one-line reasons live here. |
| [`probe.py`](probe.py) | Throwaway shallow, blobless, no-checkout clone of one repository; reads the tree and a few manifests; prints classification facts as JSON. |
| [`lockfacts.py`](lockfacts.py) | Read-only lockfile facts of a checked-out repository (package counts, install-script flags, non-registry sources). |
| [`summarize.py`](summarize.py) | Turns the census records into [`data/summary.md`](data/summary.md). |
| [`data/probes-owner.jsonl`](data/probes-owner.jsonl), [`data/probes-oss.jsonl`](data/probes-oss.jsonl) | Raw probe output (all 105 owner-public repositories; 31 open-source probes). |
| [`data/owner-public-meta.json`](data/owner-public-meta.json), [`data/oss-meta.json`](data/oss-meta.json) | Public GitHub metadata (size, dates, fork, archived) as fetched on 2026-12-07. |
| [`data/engine.jsonl`](data/engine.jsonl) | One census record per repository and row: eligibility facts, the engine's decision, parity, space. |
| [`data/fetch.jsonl`](data/fetch.jsonl) | One record per fetch: pin verified or the reason for a skip or failure. |
| [`data/lockfacts.jsonl`](data/lockfacts.jsonl) | Lockfile facts per repository. |
| [`../../../scripts/corpus-fetch.sh`](../../../scripts/corpus-fetch.sh) | Fetches one manifest repository into a fresh isolated APFS image, runs a command, deletes the image. |
| [`../../../scripts/corpus-run.sh`](../../../scripts/corpus-run.sh) | Runs the census over the manifest, one repository at a time under `nice -n 10`. |
| [`../../../crates/conformance/tests/corpus_census.rs`](../../../crates/conformance/tests/corpus_census.rs) | The census test. Default tests run on generated fixtures; `census_one` is the ignored per-repository run. |

## Reproduce

```sh
scripts/corpus-run.sh --set A            # or --set B, or --only <id>
scripts/corpus-run.sh --partial-rows     # the blobless-clone rows
python3 -I docs/spikes/corpus/summarize.py > docs/spikes/corpus/data/summary.md
```

Each repository gets its own sparse APFS image (no privileges), is cloned in full at the manifest SHA with a scrubbed Git (no user or system config, no credential helper, no prompts), and the image is detached and deleted afterwards. The runner skips and records anything over 500 MiB and anything the host cannot hold with 3x the repository's size free.

Host: the same machine as the other alpha measurements, loaded by other workers. That does not matter for this item, which reads no clocks.

## Manifest

| Set | Repository | Created | Size (KiB) | Pin | Lockfile(s) at root | WS | Native | SM | LFS | eol | tracked | Why |
|---|---|---|---:|---|---|---|---|---|---|---|---:|---|
| A | dills122/Employee-Manager | 2017 | 1,314 | `feb2b081c6` | npm:v1 |  |  |  |  |  | 42 | 2017 npm lockfile v1; tracked build output; archived |
| A | dills122/hsd | 2021 | 51,725 | `df997a4c30` | npm:v1 |  |  |  |  |  | 322 | fork, npm lockfile v1, long history in few files |
| A | dills122/chitter-chatter | 2019 | 206 | `edf0f3277a` | npm:v1 |  |  |  |  |  | 14 | 2019 npm lockfile v1; archived |
| A | dills122/solana-example-helloworld | 2021 | 160 | `205ca69785` | npm:v1 |  | postinstall | 1 |  |  | 29 | fork, lockfile v1, postinstall script, gitlink in the tree |
| A | dills122/currency-exchange-rates-app | 2021 | 481 | `728e6ad5cd` | npm:v1 |  |  |  |  |  | 49 | 2021 TypeScript, lockfile v1 |
| A | dills122/Stock-Talk | 2018 | 101 | `59ec763042` | npm:v2 |  |  |  |  |  | 15 | 2018 npm lockfile v2 |
| A | dills122/angular-seo | 2022 | 26,331 | `c1f0244d2c` | npm:v2 |  |  |  |  |  | 349 | fork, npm lockfile v2, 349 files in 26 MiB |
| A | dills122/mtg-processor | 2020 | 25,480 | `2a9c1a1017` | npm-shrinkwrap | yes |  |  |  |  | 108 | archived, npm-shrinkwrap.json instead of package-lock |
| A | dills122/Portfolio-Manager | 2018 | 1,357 | `035b603453` | none |  | postinstall |  |  |  | 50 | 2018, no lockfile, tracked build/dist, postinstall |
| A | dills122/Pokemon-FS | 2019 | 247 | `f940920c05` | none |  |  |  |  |  | 35 | TypeScript, no lockfile |
| A | dills122/dockerize-nodejs-addressbook | 2021 | 13 | `98c5f87c11` | none |  |  |  |  | yes | 20 | TypeScript, no lockfile, eol attributes |
| A | dills122/nedb | 2021 | 1,986 | `4d6a92d2ec` | npm:v3 |  |  |  |  |  | 73 | fork, npm lockfile v3, 2026, tiny |
| A | dills122/independent-reviewer | 2026 | 1,877 | `f534bbf803` | npm:v3 |  |  |  |  |  | 414 | 2026 npm lockfile v3 |
| A | dills122/extension | 2022 | 40,891 | `c52e0bfa5f` | yarn:classic | yes | postinstall |  |  | yes | 1,060 | fork, yarn classic workspaces, tracked dist, postinstall |
| A | dills122/endo | 2022 | 22,444 | `7b2b7206d8` | yarn:classic | yes | postinstall |  |  |  | 38,806 | fork, yarn classic workspaces, many tracked files, tracked node_modules paths |
| A | dills122/hd-keyring | 2022 | 824 | `a460bb59a9` | yarn:classic |  | prepare |  |  | yes | 24 | fork, yarn classic, prepare script |
| A | dills122/MTG-Card-Analyzer | 2019 | 57,095 | `2f4d8363c5` | pnpm:9.0 |  |  |  |  |  | 526 | pnpm lock 9, 2019 repo with recent activity |
| A | dills122/footy-stats | 2025 | 19,322 | `4187811962` | pnpm:9.0 |  |  |  |  |  | 177 | pnpm lock 9, 2025 |
| A | dills122/forage | 2026 | 350 | `9ccd92118a` | pnpm:9.0 | yes | prepare |  |  |  | 176 | pnpm workspace, 2026 |
| A | dills122/trove | 2026 | 4,234 | `68688bcfd7` | none |  |  |  |  | yes | 176 | no root lockfile; pnpm locks of two versions nested; eol attributes |
| A | dills122/wap-labs | 2026 | 54,951 | `4370e06bf8` | pnpm:9.0 | yes |  |  |  | yes | 3,842 | workspace with root and nested locks of several kinds, Rust and JS |
| A | dills122/scriptc | 2026 | 131,467 | `9c670e8d93` | pnpm:9.0 | yes |  |  |  |  | 16,588 | fork, pnpm workspace, 16k files, 2k tracked node_modules paths |
| A | dills122/llrt | 2026 | 8,423 | `c95dd5eedd` | yarn:classic | yes |  | 2 |  |  | 670 | fork, yarn classic workspace, gitlinks in the tree |
| A | dills122/package-spelunker | 2026 | 734 | `73dd203ae0` | pnpm:9.0 | yes |  |  |  | yes | 183 | pnpm workspace, tracked node_modules paths |
| A | dills122/reef | 2022 | 48,108 | `a09359992d` | bun |  |  |  |  |  | 1,561 | bun lockfile at the root, Kotlin app with a JS part |
| A | dills122/pnpm | 2026 | 214,922 | `676324f4f8` | pnpm:9.0 | yes | prepare gyp |  |  | yes | 5,698 | fork of the pnpm monorepo: workspace, nested lockfiles of every npm version, gyp, the largest own repo that fits the guard |
| A | dills122/agent-orchestrator | 2026 | 1,047,015 | skipped | | | | | | | | over 500 MiB (about 1.0 GiB): the owner's largest public repo |
| A | dills122/winget-pkgs | 2026 | 839,030 | skipped | | | | | | | | over 500 MiB (about 820 MiB), 650k tracked files, not a Node repo |
| B | expressjs/express | 2009 | 10,064 | `43fca52d28` | none |  |  |  |  |  | 216 | old-style npm package: small, no lockfile, long history |
| B | lodash/lodash | 2012 | 49,744 | `2b5e6f7399` | npm:v1 |  |  |  |  | yes | 160 | npm lockfile v1, tracked dist/ output, eol attributes |
| B | babel/babel | 2014 | 155,442 | `ab263aa580` | yarn:berry-v10 | yes | postinstall |  |  | yes | 30,301 | yarn berry monorepo, 30k tracked files, postinstall |
| B | jestjs/jest | 2013 | 324,240 | `aa88f7cf0b` | yarn:berry-v10 | yes |  |  |  | yes | 3,628 | yarn berry monorepo, longest history of the picks |
| B | prettier/prettier | 2016 | 185,155 | `32ea339b5c` | yarn:berry-v10 |  |  |  |  | yes | 9,861 | yarn berry (root lock) and a nested yarn classic lock, eol attributes |
| B | vuejs/core | 2018 | 50,393 | `5cef53d1a8` | pnpm:9.0 | yes | postinstall,preinstall |  |  |  | 705 | pnpm lock 9 monorepo, pre/postinstall scripts |
| B | vitejs/vite | 2020 | 78,725 | `1bec96efa7` | pnpm:9.0 | yes | postinstall,preinstall |  |  | yes | 3,028 | pnpm monorepo with a nested yarn classic lock, 3k files |
| B | sveltejs/svelte | 2016 | 126,922 | `09b3f11425` | pnpm:9.0 | yes |  |  |  |  | 10,419 | pnpm lock 9 monorepo, 10k files |
| B | eslint/eslint | 2013 | 56,432 | `2b68d082ac` | none | yes |  |  |  | yes | 2,365 | plugin ecosystem host, workspaces, no root lockfile, tracked node_modules paths |
| B | typescript-eslint/typescript-eslint | 2019 | 86,500 | `d2c19540ee` | pnpm:9.0 | yes | postinstall |  |  | yes | 7,483 | plugin ecosystem monorepo, pnpm, eol attributes, 7k files |
| B | sass/node-sass | 2012 | 25,523 | `107ded9434` | none |  | install,postinstall gyp |  |  | yes | 362 | native addon (binding.gyp) with install/postinstall scripts; archived |
| B | nodegit/nodegit | 2011 | 54,510 | `4ba82fb96f` | npm:v2 |  | install,postinstall gyp | 2 |  |  | 758 | native addon, git submodule(s) in the tree, npm lock v2; archived |
| B | mozilla/pdf.js | 2011 | 230,126 | `0b0f0e38f1` | npm:v3 |  |  |  |  | yes | 2,774 | npm lockfile v3, eol attributes, a large history for a JS app |
| B | webpack/webpack | 2012 | 463,384 | `622af9f1d8` | yarn:classic |  | prepare gyp | 8 |  | yes | 105,866 | 105k tracked files, gitlinks, tracked node_modules paths, 452 MiB: the stress case just under the guard |
| B | jquery/jquery | 2009 | 36,942 | `3a0ae6f453` | npm:v3 |  | prepare |  |  | yes | 351 | eol attributes, tracked build output, prepare script |
| B | nodejs/node-gyp | 2012 | 5,614 | `b70e2ba9de` | none |  | gyp |  |  |  | 201 | native-addon tooling, binding.gyp, tracked node_modules paths |
| B | Pi3AI/ScholarWiki | 2025 | 18,214 | `6e03481ecd` | none |  |  |  | yes | yes | 180 | Git LFS repository (filter=lfs in .gitattributes); not a Node repo, the only LFS case |
| B | facebook/react | 2013 | 1,164,535 | skipped | | | | | | | | over 500 MiB (1.1 GiB): yarn classic monorepo; not fetched, facts not verified |
| B | microsoft/TypeScript | 2014 | 2,937,659 | skipped | | | | | | | | over 500 MiB (2.8 GiB): large TypeScript repo; not fetched, facts not verified |
| B | vercel/next.js | 2016 | 2,657,281 | skipped | | | | | | | | over 500 MiB (2.5 GiB); not fetched, facts not verified |
| B | yarnpkg/berry | 2018 | 2,933,258 | skipped | | | | | | | | over 500 MiB (2.8 GiB); not fetched, facts not verified |
| B | TryGhost/Ghost | 2013 | 658,892 | skipped | | | | | | | | over 500 MiB (643 MiB); not fetched, facts not verified |
