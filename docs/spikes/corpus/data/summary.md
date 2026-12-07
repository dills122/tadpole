# Corpus census summary

Manifest: 43 selected (26 owner-public, 17 open source), 7 skipped over the size limit. Census records: 43 full-clone rows, 2 blobless rows, 0 fetch failures.

## Delegate rate by reason (the real engine, first request on a full clone)

| Outcome | Repos | Share |
|---|---:|---:|
| Eligible (created) | 38 | 88% |
| Delegate: Submodules | 4 | 9% |
| Delegate: TransformingAttributes | 1 | 2% |
| **Total** | 43 | |

- Set A: 24 of 26 eligible.
- Set B: 14 of 17 eligible.
- Engine and the pure `decide` agree on 43 of 43.

## Why repositories delegated

| Repository | Reason | Detail (from the facts) |
|---|---|---|
| Pi3AI/ScholarWiki | TransformingAttributes | 3 path(s) transformed, e.g. data/evaluation-tables.json, data/links-between-papers-and-code.json |
| dills122/llrt | Submodules | 2 gitlink(s): wpt, zstd |
| dills122/solana-example-helloworld | Submodules | 1 gitlink(s): src/client |
| nodegit/nodegit | Submodules | 2 gitlink(s): vendor/http_parser, vendor/libgit2 |
| webpack/webpack | Submodules | 8 gitlink(s): test/external/css-parsing-tests, test/external/html5lib-tests, test/external/oxc |

## Parity against plain Git (3 worktrees compared with the oracle, main checkout, status clean in all 5)

Compared: 38 eligible repositories. Pass: 38. Mismatch: 0.


## Space: five added worktrees, clone arm vs plain Git (tracked files, isolated image)

Floor: a gap under 64 MiB is not claimed as a saving. `free` = image free-space delta; `extent` = E24 physical extent growth of tracked files.

| Repository | Tracked files | Tracked MiB | Plain free | Clone free | Plain extent | Clone extent | Gap (extent) | Above 64 MiB |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| babel/babel | 30,301 | 55.3 | 899.0 | 86.9 | 784.8 | 0.0 | 784.8 | yes |
| dills122/Employee-Manager | 42 | 4.4 | 22.7 | 0.3 | 22.4 | 0.0 | 22.4 | no |
| dills122/MTG-Card-Analyzer | 526 | 48.0 | 247.5 | 1.6 | 245.6 | 0.0 | 245.6 | yes |
| dills122/Pokemon-FS | 35 | 0.1 | 1.2 | 0.3 | 0.9 | 0.0 | 0.9 | no |
| dills122/Portfolio-Manager | 50 | 0.9 | 5.4 | 0.3 | 5.0 | 0.0 | 5.0 | no |
| dills122/Stock-Talk | 15 | 0.1 | 1.0 | 0.2 | 0.7 | 0.0 | 0.7 | no |
| dills122/angular-seo | 349 | 9.6 | 53.9 | 1.1 | 52.6 | 0.0 | 52.6 | no |
| dills122/chitter-chatter | 14 | 0.1 | 1.1 | 0.2 | 0.8 | 0.0 | 0.8 | no |
| dills122/currency-exchange-rates-app | 49 | 0.7 | 4.6 | 0.3 | 4.3 | 0.0 | 4.3 | no |
| dills122/dockerize-nodejs-addressbook | 20 | 0.0 | 0.7 | 0.3 | 0.4 | 0.0 | 0.4 | no |
| dills122/endo | 38,804 | 60.1 | 941.6 | 104.9 | 808.9 | 0.0 | 808.9 | yes |
| dills122/extension | 1,060 | 10.4 | 68.3 | 2.9 | 64.9 | 0.0 | 64.9 | yes |
| dills122/footy-stats | 177 | 7.8 | 41.7 | 0.7 | 40.9 | 0.0 | 40.9 | no |
| dills122/forage | 176 | 0.6 | 6.0 | 0.7 | 5.2 | 0.0 | 5.2 | no |
| dills122/hd-keyring | 24 | 0.5 | 2.9 | 0.3 | 2.6 | 0.0 | 2.6 | no |
| dills122/hsd | 322 | 21.0 | 109.6 | 0.9 | 108.5 | 0.0 | 108.5 | yes |
| dills122/independent-reviewer | 414 | 4.4 | 27.7 | 1.4 | 26.1 | 0.0 | 26.1 | no |
| dills122/mtg-processor | 108 | 23.9 | 121.4 | 0.5 | 120.8 | 0.0 | 120.8 | yes |
| dills122/nedb | 73 | 1.9 | 10.9 | 0.4 | 10.5 | 0.0 | 10.5 | no |
| dills122/package-spelunker | 183 | 0.9 | 7.7 | 0.8 | 6.9 | 0.0 | 6.9 | no |
| dills122/pnpm | 5,689 | 35.2 | 274.9 | 1.4 | 254.9 | 0.0 | 254.9 | yes |
| dills122/reef | 1,561 | 19.0 | 117.2 | 4.1 | 111.8 | 0.0 | 111.8 | yes |
| dills122/scriptc | 16,577 | 92.8 | 768.9 | 37.9 | 712.7 | 0.0 | 712.7 | yes |
| dills122/trove | 176 | 6.7 | 36.8 | 0.7 | 36.0 | 0.0 | 36.0 | no |
| dills122/wap-labs | 3,842 | 63.3 | 376.1 | 9.1 | 363.8 | 0.0 | 363.8 | yes |
| eslint/eslint | 2,365 | 22.8 | 152.0 | 6.1 | 144.2 | 0.0 | 144.2 | yes |
| expressjs/express | 216 | 0.7 | 7.2 | 0.8 | 6.4 | 0.0 | 6.4 | no |
| jestjs/jest | 3,626 | 35.3 | 242.5 | 7.1 | 230.6 | 0.0 | 230.6 | yes |
| jquery/jquery | 351 | 2.2 | 17.4 | 1.0 | 16.2 | 0.0 | 16.2 | no |
| lodash/lodash | 160 | 4.4 | 24.9 | 0.6 | 24.2 | 0.0 | 24.2 | no |
| mozilla/pdf.js | 2,774 | 181.0 | 947.3 | -8.8 | 935.6 | 0.0 | 935.6 | yes |
| nodejs/node-gyp | 201 | 2.5 | 15.6 | 0.7 | 14.8 | 0.0 | 14.8 | no |
| prettier/prettier | 9,861 | 24.3 | 320.5 | 12.4 | 283.5 | 0.0 | 283.5 | yes |
| sass/node-sass | 362 | 1.8 | 15.1 | 1.1 | 13.8 | 0.0 | 13.8 | no |
| sveltejs/svelte | 10,419 | 8.0 | 259.8 | 24.9 | 221.3 | 0.0 | 221.3 | yes |
| typescript-eslint/typescript-eslint | 7,483 | 22.8 | 250.8 | 8.6 | 220.0 | 0.0 | 220.0 | yes |
| vitejs/vite | 3,022 | 17.4 | 146.7 | 4.2 | 136.7 | 0.0 | 136.7 | yes |
| vuejs/core | 705 | 6.5 | 43.5 | 1.4 | 41.1 | 0.0 | 41.1 | no |

38 repositories measured; 17 have an extent gap of at least 64 MiB; 21 are below the floor and no saving is claimed for them.

## Tracked content that matters to worktrees

| Repository | node_modules paths tracked | Build-output files tracked | Heavy dirs in root .gitignore | Largest file MiB |
|---|---:|---|---|---:|
| Pi3AI/ScholarWiki | 0 |  | .cache, build, coverage, dist, node_modules | 45.4 |
| babel/babel | 61 |  | build, coverage, dist, node_modules | 8.5 |
| dills122/Employee-Manager | 0 | {"build": 8} | dist, node_modules | 3.2 |
| dills122/MTG-Card-Analyzer | 0 |  | .cache, .next, .nuxt, .parcel-cache, .turbo, build, coverage, dist, node_modules, out | 14.7 |
| dills122/Pokemon-FS | 0 |  | .next, coverage, node_modules | 0.0 |
| dills122/Portfolio-Manager | 0 | {"build": 3, "dist": 2} | build, coverage, node_modules | 0.5 |
| dills122/Stock-Talk | 0 |  | .next, coverage, node_modules | 0.1 |
| dills122/angular-seo | 0 |  | coverage, dist, node_modules | 1.2 |
| dills122/chitter-chatter | 0 |  | .next, coverage, node_modules | 0.1 |
| dills122/currency-exchange-rates-app | 0 |  | coverage, dist, node_modules | 0.5 |
| dills122/dockerize-nodejs-addressbook | 0 |  | .next, coverage, node_modules | 0.0 |
| dills122/endo | 76 |  | .next, coverage, dist, node_modules | 4.9 |
| dills122/extension | 0 | {"dist": 1} | dist, node_modules | 1.2 |
| dills122/footy-stats | 0 |  | coverage, dist, node_modules | 5.9 |
| dills122/forage | 0 |  | build, dist, node_modules | 0.2 |
| dills122/hd-keyring | 0 |  | dist, node_modules | 0.4 |
| dills122/hsd | 0 |  | build, node_modules | 8.0 |
| dills122/independent-reviewer | 0 |  | coverage, dist, node_modules | 0.1 |
| dills122/llrt | 22 |  | .yarn, node_modules, target | 0.2 |
| dills122/mtg-processor | 0 |  | .next, coverage, node_modules | 20.9 |
| dills122/nedb | 0 |  | coverage, node_modules | 0.8 |
| dills122/package-spelunker | 11 |  | .turbo, build, coverage, dist, node_modules | 0.1 |
| dills122/pnpm | 72 |  | .turbo, coverage, dist, target | 2.7 |
| dills122/reef | 0 |  | build, coverage, dist, node_modules, out | 1.2 |
| dills122/scriptc | 2229 |  | dist, node_modules | 4.7 |
| dills122/solana-example-helloworld | 0 |  | dist, node_modules | 0.1 |
| dills122/trove | 0 |  | .cache, .next, coverage, dist, node_modules | 1.7 |
| dills122/wap-labs | 0 |  | .cache, .next, .nuxt, .parcel-cache, .yarn, coverage, dist, node_modules, out | 1.8 |
| eslint/eslint | 59 |  | .cache, build, coverage, node_modules | 1.1 |
| expressjs/express | 0 |  | coverage, node_modules | 0.1 |
| jestjs/jest | 88 |  | .yarn, coverage, node_modules | 3.8 |
| jquery/jquery | 0 | {"build": 23, "dist": 3} | dist, node_modules | 0.4 |
| lodash/lodash | 0 | {"dist": 7} | node_modules | 0.9 |
| mozilla/pdf.js | 0 |  | build, node_modules | 7.7 |
| nodegit/nodegit | 0 |  | build, coverage, node_modules | 1.4 |
| nodejs/node-gyp | 9 |  | node_modules | 0.2 |
| prettier/prettier | 23 |  | .yarn, coverage, node_modules | 3.5 |
| sass/node-sass | 0 |  | build, coverage, node_modules | 0.1 |
| sveltejs/svelte | 0 |  | coverage, node_modules | 0.3 |
| typescript-eslint/typescript-eslint | 2 |  | .next, coverage, dist, node_modules | 1.2 |
| vitejs/vite | 15 |  | dist, node_modules | 1.7 |
| vuejs/core | 0 |  | coverage, dist, node_modules | 0.3 |
| webpack/webpack | 1149 |  | .cache, coverage, dist, node_modules | 6.4 |

## Blobless (partial) clone rows

| Repository | decide | Engine |
|---|---|---|
| dills122/nedb | PartialClone | {"reason": "PartialClone", "result": "delegated"} |
| expressjs/express | PartialClone | {"reason": "PartialClone", "result": "delegated"} |

## Lockfile facts for the node-deps spike (root lockfile, read-only)

| Repository | Lockfile | Version | Packages | Install-script / requires-build | Non-registry | Platform-constrained |
|---|---|---|---:|---:|---:|---:|
| Pi3AI/ScholarWiki | none at root (2 nested) | | | | | |
| babel/babel | yarn | berry | 1741 |  | 13 | 113 |
| dills122/Employee-Manager | npm | 1 | 1174 |  |  |  |
| dills122/MTG-Card-Analyzer | pnpm | 9.0 | 622 | 0 | 0 | 306 |
| dills122/Pokemon-FS | none at root (0 nested) | | | | | |
| dills122/Portfolio-Manager | none at root (0 nested) | | | | | |
| dills122/Stock-Talk | npm | 2 | 139 | 1 | 0 | 1 |
| dills122/angular-seo | npm | 2 | 1107 | 6 | 0 | 20 |
| dills122/chitter-chatter | npm | 1 | 405 |  |  |  |
| dills122/currency-exchange-rates-app | npm | 1 | 1503 |  |  |  |
| dills122/dockerize-nodejs-addressbook | none at root (0 nested) | | | | | |
| dills122/endo | yarn | classic | 1728 |  | 2 |  |
| dills122/extension | yarn | classic | 2037 |  | 1 |  |
| dills122/footy-stats | pnpm | 9.0 | 1116 | 0 | 0 | 391 |
| dills122/forage | pnpm | 9.0 | 631 | 0 | 0 | 280 |
| dills122/hd-keyring | yarn | classic | 1098 |  | 1 |  |
| dills122/hsd | npm | 1 | 35 |  |  |  |
| dills122/independent-reviewer | npm | 3 | 120 | 6 | 0 | 28 |
| dills122/llrt | yarn | classic | 404 |  | 0 |  |
| dills122/mtg-processor | npm-shrinkwrap | 1 | 748 |  |  |  |
| dills122/nedb | npm | 3 | 248 | 0 | 0 | 0 |
| dills122/package-spelunker | pnpm | 9.0 | 126 | 0 | 0 | 107 |
| dills122/pnpm | pnpm | 9.0 | 1672 | 0 | 0 | 157 |
| dills122/reef | bun | 1 |  |  |  |  |
| dills122/scriptc | pnpm | 9.0 | 534 | 0 | 0 | 373 |
| dills122/solana-example-helloworld | npm | 1 | 299 |  |  |  |
| dills122/trove | none at root (2 nested) | | | | | |
| dills122/wap-labs | pnpm | 9.0 | 603 | 0 | 0 | 254 |
| eslint/eslint | none at root (0 nested) | | | | | |
| expressjs/express | none at root (0 nested) | | | | | |
| jestjs/jest | yarn | berry | 2236 |  | 19 | 87 |
| jquery/jquery | npm | 3 | 788 | 4 | 0 | 39 |
| lodash/lodash | npm | 1 | 673 |  |  |  |
| mozilla/pdf.js | npm | 3 | 946 | 3 | 0 | 59 |
| nodegit/nodegit | npm | 2 | 494 | 1 | 1 | 0 |
| nodejs/node-gyp | none at root (0 nested) | | | | | |
| prettier/prettier | yarn | berry | 1031 |  | 3 | 122 |
| sass/node-sass | none at root (0 nested) | | | | | |
| sveltejs/svelte | pnpm | 9.0 | 462 | 0 | 0 | 184 |
| typescript-eslint/typescript-eslint | pnpm | 9.0 | 2076 | 0 | 0 | 335 |
| vitejs/vite | pnpm | 9.0 | 1340 | 0 | 0 | 569 |
| vuejs/core | pnpm | 9.0 | 627 | 0 | 0 | 277 |
| webpack/webpack | yarn | classic | 1370 |  | 0 |  |

