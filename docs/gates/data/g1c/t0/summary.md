## (b) Seed-clone arm: bytes (free-space delta, MiB, median of pairs)

| Label | Entries | Scripts rule | Plain: 3 installs | Seed: capture | Seed: 3 clones | Seed: all | Saved | Pairs | All checks |
|---|---|---|---|---|---|---|---|---|---|
| P1 | 9,411 | passes | 183.2 | 3.2 | 9.4 | 12.6 | **93.1%** | 2 | 2 of 2 |
| P2 | 10,915 | passes | 388.0 | 3.7 | 11.0 | 14.7 | **96.2%** | 2 | 2 of 2 |
| P3 | 4,817 | passes | 311.0 | 1.7 | 5.1 | 6.7 | **97.8%** | 2 | 2 of 2 |
| P4 | 10,612 | passes | 270.1 | 3.5 | 10.4 | 13.9 | **94.8%** | 2 | 0 of 2 |
| P5 | 30,196 | refused (8 packages) | 1,826.2 | 9.6 | 29.0 | 38.5 | **97.9%** | 2 | 2 of 2 |
| P6 | 10,588 | passes | 474.4 | 3.4 | 10.4 | 13.8 | **97.1%** | 2 | 2 of 2 |
| S1 | 60,211 | refused (7 packages) | 1,974.1 | 19.3 | 47.4 | 66.6 | **96.6%** | 2 | 2 of 2 |
| S2 | 143,049 | refused (9 packages) | 3,969.5 | -56.6 | 138.1 | 81.5 | **97.9%** | 1 | 1 of 1 |

## (b) Seed-clone arm: time (ms, median; `noisy` unless load was below 4 at both ends of every sample)

| Label | Entries | Load range | Capture: clonefile | Capture: shape+content hash of the seed | Capture: PM check on source | Clone (per worktree) | Publish (rename) | PM check on clone | Claimable |
|---|---|---|---|---|---|---|---|---|---|
| P1 | 9,411 | 10.1 to 14.1 | 673.8 | 1,727.7 | 800.0 | 1,406.0 | 0.20 | 918.8 | noisy |
| P2 | 10,915 | 5.2 to 6.1 | 912.8 | 2,449.8 | 778.3 | 1,754.8 | 0.10 | 895.7 | noisy |
| P3 | 4,817 | 4.6 to 4.9 | 197.3 | 1,280.1 | 703.0 | 305.3 | 0.15 | 765.4 | noisy |
| P4 | 10,612 | 5.3 to 5.7 | 518.9 | 1,929.5 | 980.5 | 957.3 | 0.20 | 1,020.5 | noisy |
| P5 | 30,196 | 3.5 to 3.9 | 696.0 | 6,061.4 | 217.5 | 1,352.9 | 0.20 | 221.9 | noisy |
| P6 | 10,588 | 4.7 to 4.8 | 218.5 | 1,959.2 | 341.8 | 329.3 | 0.20 | 336.4 | noisy |
| S1 | 60,211 | 5.5 to 14.8 | 15,637.2 | 14,741.5 | 1,457.4 | 17,806.8 | 0.20 | 2,752.5 | noisy |
| S2 | 143,049 | 6.5 to 6.5 | 4,397.0 | 20,376.8 | 3,449.0 | 9,313.3 | 0.50 | 2,070.5 | noisy |

## (b) Checks of design section 3 that a seed clone can be tested for (per seed-arm run)

| Label | Pair | C1a status | C1b outside node_modules | C1c nothing new | C2a clone = seed = source | C2a clone = fresh install | C2b verdict same | C2b tree unchanged by check | C2c lockfile mtime kept | C3b deps present | C4a caches denied | Build on clone = fresh |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| P1 | 0 | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes |
| P1 | 1 | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes |
| P2 | 0 | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes |
| P2 | 1 | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes |
| P3 | 0 | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes |
| P3 | 1 | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes |
| P5 | 0 | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes |
| P5 | 1 | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes |
| S1 | 0 | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes | - |
| S1 | 1 | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes | - |
| P4 | 0 | yes | yes | **NO** | **NO** | **NO** | yes | **NO** | yes | yes | yes | yes |
| P4 | 1 | yes | yes | **NO** | **NO** | **NO** | yes | **NO** | yes | yes | yes | yes |
| P6 | 0 | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes |
| P6 | 1 | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes |
| S2 | 0 | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes | - |
## (a) pnpm with the store inside the image, S6 workload (free-space delta, MiB, median of pairs)

| Label | Worktrees | Pairs | Store (one fetch) | Plain: created | Plain: installed | Plain: after S6 | Clone: after S6 | Less than plain Git, store free | Less, store counted once per arm | Gap (store free) | Valid runs |
|---|---|---|---|---|---|---|---|---|---|---|---|
| R1 | 10 | 1 | 488.3 | 741.1 | 843.5 | 1,395.9 | 675.6 | **51.6%** | 38.2% | 720.3 | 2 of 2 |
| R3 | 10 | 1 | 111.9 | 290.0 | 294.1 | 315.4 | 33.2 | **89.5%** | 66.0% | 282.2 | 2 of 2 |
| R4 | 5 | 1 | 1,167.9 | 16.5 | 188.7 | 248.0 | 235.5 | **5.0%** | 0.9% | 12.4 | 2 of 2 |
| R6 | 10 | 1 | 317.2 | 495.1 | 585.1 | 599.8 | 107.4 | **82.1%** | 53.7% | 492.3 | 2 of 2 |
## (c) Scripts rule on installed trees (extra scans)

| Label | Entries | Packages | With install script | With binding.gyp | Refused packages | Refused by rule |
|---|---|---|---|---|---|---|
| C10 | 44,551 | 391 | 2 | 0 | 2 | yes |
## Exploratory only: P4 with the `npm ls` check alone (not part of the go rule)

| Pair | All invisibility checks | C2b tree unchanged | C2a clone = fresh |
|---|---|---|---|
| 0 | True | True | True |
