# Measured cohorts · 2026-12-05

MiB across five live worktrees, including extra seeds. Mapped file data excludes shared original blocks and filesystem metadata. Times are milliseconds per creation through first clean status. First is median of 3 first adds. Later pools 12 adds. All pools 15 adds. Each storage cell is median of 3 trials. Output includes atomic saves. Retained is after removing the 5 targets, before removing seeds.

## Detached

| Shape | Tool | First ms | Later ms | All ms | Time / Git | Clean | In-place | Atomic | Output | Saved vs Git | Retained |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| large | git | 592 | 583 | 584 | 1.00 | 800.16 | 800.16 | 800.16 | 960.16 | 0.0% | 0.00 |
| large | direct | 257 | 271 | 271 | 0.46 | 0.12 | 0.20 | 40.12 | 200.12 | 79.2% | 0.00 |
| large | seed | 595 | 579 | 580 | 0.99 | 800.16 | 800.16 | 800.16 | 960.16 | 0.0% | 0.00 |
| large | native | 694 | 681 | 682 | 1.17 | 0.12 | 0.20 | 40.12 | 200.12 | 79.2% | 0.00 |
| small | git | 429 | 398 | 398 | 1.00 | 39.90 | 39.90 | 39.90 | 199.90 | 0.0% | 0.00 |
| small | direct | 343 | 346 | 343 | 0.86 | 0.80 | 2.75 | 2.75 | 162.75 | 18.6% | 0.00 |
| small | seed | 433 | 417 | 427 | 1.07 | 39.90 | 39.90 | 39.90 | 199.90 | 0.0% | 0.00 |
| small | native | 293 | 269 | 269 | 0.68 | 0.80 | 2.75 | 2.75 | 162.75 | 18.6% | 0.00 |

Volume deltas in MiB. Negative values indicate net space freed during the measurement. Ranges are min to max. Cleanup includes seed removal.

| Shape | Tool | Clean median | Output median | Output range | Cleanup range | Timing range ms |
|---|---|---:|---:|---:|---:|---:|
| large | git | 800.18 | 960.06 | 957.93 … 960.33 | -0.25 … 2.11 | 550 … 6847 |
| large | direct | 1.20 | 201.21 | 200.42 … 212.55 | 0.17 … 12.68 | 254 … 565 |
| large | seed | 800.15 | 957.98 | 944.43 … 960.37 | -15.84 … 0.05 | 220 … 3166 |
| large | native | 0.21 | 200.23 | 200.22 … 200.46 | -0.05 … 0.30 | 677 … 721 |
| small | git | 44.15 | 204.93 | 204.43 … 205.33 | -3.68 … 1.24 | 345 … 495 |
| small | direct | 4.20 | 167.55 | 166.07 … 167.66 | 0.75 … 1.12 | 310 … 421 |
| small | seed | 43.57 | 203.96 | 200.22 … 206.41 | -5.65 … 0.70 | 393 … 485 |
| small | native | 3.42 | 163.46 | 159.79 … 168.83 | -6.13 … 2.28 | 254 … 321 |

## New branch

| Shape | Tool | First ms | Later ms | All ms | Time / Git | Clean | In-place | Atomic | Output | Saved vs Git | Retained |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| large | git | 563 | 564 | 564 | 1.00 | 800.16 | 800.16 | 800.16 | 960.16 | 0.0% | 0.00 |
| large | direct | 244 | 243 | 243 | 0.43 | 0.12 | 0.20 | 40.12 | 200.12 | 79.2% | 0.00 |
| large | seed | 1574 | 905 | 918 | 1.63 | 0.16 | 0.24 | 40.16 | 200.16 | 79.2% | 0.03 |
| small | git | 401 | 390 | 396 | 1.00 | 39.90 | 39.90 | 39.90 | 199.90 | 0.0% | 0.00 |
| small | direct | 306 | 318 | 313 | 0.79 | 0.80 | 2.75 | 2.75 | 162.75 | 18.6% | 0.00 |
| small | seed | 700 | 480 | 481 | 1.21 | 0.98 | 2.94 | 2.94 | 162.94 | 18.5% | 0.16 |

Volume deltas in MiB. Negative values indicate net space freed during the measurement. Ranges are min to max. Cleanup includes seed removal.

| Shape | Tool | Clean median | Output median | Output range | Cleanup range | Timing range ms |
|---|---|---:|---:|---:|---:|---:|
| large | git | 800.19 | 960.23 | 960.20 … 960.29 | -0.12 … 0.04 | 207 … 605 |
| large | direct | 0.27 | 200.30 | 200.28 … 200.38 | 0.11 … 0.13 | 234 … 261 |
| large | seed | 1.44 | 201.44 | 200.44 … 201.73 | 0.21 … 1.47 | 885 … 1588 |
| small | git | 43.46 | 205.16 | 205.11 … 209.11 | -0.30 … 3.00 | 372 … 438 |
| small | direct | 3.60 | 165.93 | 165.87 … 167.84 | 0.07 … 2.12 | 304 … 329 |
| small | seed | 5.08 | 168.12 | 167.84 … 169.14 | 0.17 … 1.16 | 463 … 708 |

