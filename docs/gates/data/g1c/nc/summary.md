## Seed-clone arm: bytes (free-space delta, MiB, median of pairs)

| Label | Entries | Scripts policy | Plain: 3 installs | Seed: capture | Seed: 3 clones | Seed: total | Saved | Gap above 64 MiB | Pairs | All checks (pairs passing) |
|---|---|---|---|---|---|---|---|---|---|---|
| C2 | 16,277 | passes (allow-listed scripts: esbuild) | 921.6 | 5.3 | 15.7 | 21.0 | **97.7%** | yes | 2 | 2 of 2 |
| C7 | 15,101 | passes (allow-listed scripts: esbuild) | 731.0 | 5.0 | 14.8 | 19.8 | **97.3%** | yes | 2 | 2 of 2 |
| P1 | 9,411 | passes (none declared) | 183.1 | 3.0 | 9.0 | 11.9 | **93.5%** | yes | 2 | 2 of 2 |
| P2 | 10,915 | passes (none declared) | 388.3 | 3.5 | 10.5 | 14.0 | **96.4%** | yes | 2 | 2 of 2 |
| P3 | 4,817 | passes (none declared) | 311.8 | 1.6 | 4.8 | 6.4 | **98.0%** | yes | 2 | 2 of 2 |
| P4 | 10,612 | passes (none declared) | 270.5 | 2.2 | 10.2 | 12.4 | **95.4%** | yes | 2 | 2 of 2 |
| P6 | 10,588 | passes (none declared) | 474.5 | 3.4 | 10.1 | 13.4 | **97.2%** | yes | 2 | 2 of 2 |

## Invisibility checks (each cell: pairs passing / pairs run)

| Check | C2 | C7 | P1 | P2 | P3 | P4 | P6 |
|---|---|---|---|---|---|---|---|
| C1a status | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 |
| C1b outside node_modules | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 |
| C1c nothing new | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 |
| C2a clone = seed = source | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 |
| C2a clone = fresh install | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 |
| C2b verdict same | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 |
| C2b tree unchanged | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 |
| C2b verifier clean | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 |
| C2b no command changed tree or mtime | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 |
| C2c mtime kept | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 |
| C3a key equal | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 |
| C3b deps present | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 |
| C4a caches denied | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 |

## What the allow-listed scripts did (source install, one row per seed run that ran them)

| Label | Pair | Packages | Exit | Entries differing | Entries removed | Files produced (first 24) |
|---|---|---|---|---|---|---|
| C2 | 0 | esbuild | 0 | 1 | 0 | changed bin/esbuild (10573778 B) |
| C2 | 1 | esbuild | 0 | 1 | 0 | changed bin/esbuild (10573778 B) |
| C7 | 0 | esbuild | 0 | 1 | 0 | changed bin/esbuild (10590882 B) |
| C7 | 1 | esbuild | 0 | 1 | 0 | changed bin/esbuild (10590882 B) |

## Builds on seed clones

| Label | Pair | Exit clone / fresh | Output files | Differing | Two fresh installs differ by | Tracked files changed |
|---|---|---|---|---|---|---|
| P1 | 0 | 0 / 0 | 1 | 0 | 0 | no |
| P1 | 1 | 0 / 0 | 1 | 0 | 0 | no |
| P2 | 0 | 0 / 0 | 40 | 0 | 0 | no |
| P2 | 1 | 0 / 0 | 40 | 0 | 0 | no |
| P3 | 0 | 0 / 0 | 0 | 0 | 0 | no |
| P3 | 1 | 0 / 0 | 0 | 0 | 0 | no |
| P4 | 0 | 0 / 0 | 331 | 4 | 4 | no |
| P4 | 1 | 0 / 0 | 331 | 4 | 4 | no |
| P6 | 0 | 0 / 0 | 8 | 0 | 0 | no |
| P6 | 1 | 0 / 0 | 8 | 0 | 0 | no |

## Skipped or invalid runs

none

## Scripts policy on installed trees (scan arm)

| Label | Entries | Packages | Refused by the T0 rule | Allow-listed among them | Refused other than allowed | Refused by policy |
|---|---|---|---|---|---|---|
| P5 | 30,196 | 1,356 | 8 | esbuild | 5 | yes |
| C5 | 143,049 | 2,910 | 9 | - | 9 | yes |
| C10 | 44,551 | 391 | 2 | esbuild | 1 | yes |

## Scripts policy on npm lockfiles (version 2 or 3, `hasInstallScript`)

| Label | Packages | Marked | Allow-listed among them | Marked other than allowed | Refused by T0 rule | Refused by policy |
|---|---|---|---|---|---|---|
| C12 | 1,923 | 8 | esbuild, fsevents | 5 | yes | yes |
| C2 | 458 | 2 | esbuild, fsevents | 0 | yes | no |
| C7 | 367 | 2 | esbuild, fsevents | 0 | yes | no |
| pub-Leaflet | 298 | 1 | fsevents | 0 | yes | no |
| pub-P1 | 375 | 0 | - | 0 | no | no |
| pub-P2 | 358 | 0 | - | 0 | no | no |
| pub-P3 | 214 | 0 | - | 0 | no | no |
| pub-P4 | 216 | 0 | - | 0 | no | no |
| pub-async | 841 | 2 | fsevents | 1 | yes | yes |
| pub-axios | 699 | 1 | fsevents | 0 | yes | no |
| pub-backbone | 348 | 1 | fsevents | 0 | yes | no |
| pub-jquery | 788 | 4 | fsevents | 3 | yes | yes |
| pub-jshint | 781 | 1 | - | 1 | yes | yes |
| pub-marked | 822 | 1 | esbuild | 0 | yes | no |
| pub-mocha | 744 | 3 | esbuild, fsevents | 1 | yes | yes |
| pub-nodemailer | 259 | 3 | esbuild, fsevents | 1 | yes | yes |
| pub-superagent | 2,118 | 3 | fsevents | 1 | yes | yes |
| pub-three.js | 253 | 2 | fsevents | 1 | yes | yes |
| pub-underscore | 1,072 | 3 | fsevents | 2 | yes | yes |

## Go rule (numbers as registered 2026-12-07)

* qualifying repositories run through the seed arm: 7 (C2, C7, P1, P2, P3, P4, P6)
* saving at least 50%: 7 (C2, C7, P1, P2, P3, P4, P6); gap above the 64 MiB floor on all of them: True
* every invisibility check passes on every qualifying repository: True
* **verdict: GO**
