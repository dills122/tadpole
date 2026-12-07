### CPU by process group, percent of one core, mean over the window

Cells: median [min to max] over the runs of the row's cell. `Spotlight` is `mds` + `mds_stores` + `mdworker*`.

| Location | Marker | Window | Runs | Spotlight | mds | mds_stores | mdworker | fseventsd | corespotlightd | kernel_task |
|---|---|---|---|---|---|---|---|---|---|---|
| home-dir | no | baseline | 4 | 2.4 [0.9 to 6.6] | 1.4 [0.4 to 2.6] | 0.2 [0.0 to 6.2] | 0.0 [0.0 to 0.0] | 4.0 [0.5 to 63.4] | 0.1 [0.0 to 0.3] | 0.0 [0.0 to 0.0] |
| home-dir | no | plain Git burst | 4 | 14.1 [4.2 to 57.4] | 13.6 [4.2 to 24.0] | 0.3 [0.0 to 0.9] | 0.0 [0.0 to 32.9] | 40.6 [15.7 to 56.3] | 0.0 [0.0 to 0.2] | 0.0 [0.0 to 0.0] |
| home-dir | no | clone burst | 4 | 6.9 [2.1 to 53.0] | 6.0 [2.1 to 13.4] | 1.0 [0.0 to 2.9] | 0.0 [0.0 to 36.7] | 32.7 [12.5 to 60.0] | 0.0 [0.0 to 0.2] | 0.0 [0.0 to 0.0] |
| home-dir | no | after (15 s) | 4 | 24.1 [0.9 to 124.1] | 3.5 [0.9 to 16.2] | 1.1 [0.0 to 19.2] | 10.9 [0.0 to 105.7] | 7.9 [0.7 to 28.4] | 0.2 [0.0 to 0.5] | 0.0 [0.0 to 0.0] |
| home-dir | yes | baseline | 4 | 2.7 [0.6 to 6.6] | 2.6 [0.6 to 6.3] | 0.1 [0.0 to 0.3] | 0.0 [0.0 to 0.0] | 26.0 [2.3 to 63.9] | 0.1 [0.0 to 0.6] | 0.0 [0.0 to 0.0] |
| home-dir | yes | plain Git burst | 4 | 14.6 [2.5 to 22.3] | 14.4 [2.5 to 21.4] | 0.2 [0.0 to 0.9] | 0.0 [0.0 to 0.0] | 45.6 [13.3 to 61.6] | 0.0 [0.0 to 0.0] | 0.0 [0.0 to 0.0] |
| home-dir | yes | clone burst | 4 | 7.4 [4.0 to 36.8] | 6.4 [4.0 to 12.5] | 1.0 [0.0 to 2.1] | 0.0 [0.0 to 22.3] | 40.5 [22.1 to 59.1] | 0.0 [0.0 to 0.2] | 0.0 [0.0 to 0.0] |
| home-dir | yes | after (15 s) | 4 | 7.3 [1.2 to 121.1] | 3.3 [1.2 to 15.5] | 0.2 [0.0 to 3.3] | 3.9 [0.0 to 102.2] | 23.6 [2.4 to 44.5] | 0.1 [0.0 to 0.2] | 0.0 [0.0 to 0.0] |
| image | no | baseline | 4 | 3.3 [0.4 to 4.5] | 3.1 [0.4 to 4.5] | 0.0 [0.0 to 0.5] | 0.0 [0.0 to 0.0] | 10.7 [1.1 to 50.3] | 0.2 [0.0 to 0.7] | 0.0 [0.0 to 0.0] |
| image | no | plain Git burst | 4 | 2.6 [2.1 to 4.7] | 2.3 [2.1 to 4.7] | 0.0 [0.0 to 0.7] | 0.0 [0.0 to 0.0] | 17.6 [12.4 to 26.3] | 0.0 [0.0 to 0.0] | 0.0 [0.0 to 0.0] |
| image | no | clone burst | 4 | 2.4 [1.5 to 2.7] | 1.9 [1.5 to 2.5] | 0.0 [0.0 to 0.8] | 0.0 [0.0 to 0.1] | 8.9 [6.5 to 13.1] | 0.0 [0.0 to 0.1] | 0.0 [0.0 to 0.0] |
| image | no | after (15 s) | 4 | 4.9 [0.5 to 9.2] | 4.6 [0.5 to 8.6] | 0.3 [0.0 to 0.7] | 0.0 [0.0 to 0.0] | 16.9 [1.2 to 39.5] | 0.0 [0.0 to 0.0] | 0.0 [0.0 to 0.0] |
| image | yes | baseline | 4 | 1.1 [0.7 to 2.1] | 1.0 [0.4 to 1.4] | 0.1 [0.0 to 0.6] | 0.0 [0.0 to 0.1] | 3.2 [0.4 to 9.0] | 0.0 [0.0 to 0.1] | 0.0 [0.0 to 0.0] |
| image | yes | plain Git burst | 4 | 4.7 [2.0 to 8.4] | 4.7 [2.0 to 7.6] | 0.0 [0.0 to 0.8] | 0.0 [0.0 to 0.0] | 34.4 [9.2 to 58.9] | 0.0 [0.0 to 0.1] | 0.0 [0.0 to 0.0] |
| image | yes | clone burst | 4 | 1.9 [1.1 to 3.2] | 1.5 [1.1 to 2.4] | 0.3 [0.0 to 0.6] | 0.1 [0.0 to 0.1] | 10.9 [5.7 to 29.7] | 0.0 [0.0 to 0.0] | 0.0 [0.0 to 0.0] |
| image | yes | after (15 s) | 4 | 4.7 [1.4 to 23.5] | 4.4 [1.4 to 21.3] | 0.2 [0.0 to 1.6] | 0.0 [0.0 to 0.6] | 29.6 [2.5 to 48.4] | 0.1 [0.0 to 0.2] | 0.0 [0.0 to 0.0] |

### CPU above each run's own baseline during the burst, CPU seconds [modeled]

(window mean percent minus the run's baseline percent) times the window length. Cells: median [min to max].

| Location | Marker | Arm | Runs | Window length, s | fseventsd | Spotlight (mds, mds_stores, mdworker) |
|---|---|---|---|---|---|---|
| home-dir | no | plain Git | 4 | 4 [2 to 17] | 1.2 [-0.2 to 1.7] | 0.4 [0.2 to 1.0] |
| home-dir | no | clone | 4 | 21 [12 to 58] | 4.6 [-0.4 to 5.4] | 0.8 [0.2 to 5.5] |
| home-dir | yes | plain Git | 4 | 4 [2 to 13] | 0.9 [-0.1 to 1.5] | 0.4 [0.2 to 0.4] |
| home-dir | yes | clone | 4 | 20 [13 to 32] | 3.2 [-0.6 to 6.3] | 1.0 [0.7 to 3.9] |
| image | no | plain Git | 4 | 28 [19 to 38] | 0.8 [-5.6 to 6.3] | 0.1 [-0.8 to 0.5] |
| image | no | clone | 4 | 248 [189 to 314] | -2.9 [-105.5 to 17.1] | -1.2 [-4.7 to 3.4] |
| image | yes | plain Git | 4 | 13 [4 to 25] | 2.0 [1.7 to 3.6] | 0.3 [0.2 to 0.4] |
| image | yes | clone | 4 | 176 [22 to 354] | 7.4 [6.6 to 13.1] | 0.7 [-0.0 to 1.3] |

### Agents: time to the slowest agent's first clean `git status`, ms

| Location | Marker | Arm | Runs | Last agent ready | Winner ready (median of winners) | Burst wall | Noisy runs |
|---|---|---|---|---|---|---|---|
| home-dir | no | plain Git | 4 | 3690 [1881 to 17167] | 3594 [1847 to 13329] | 3591 [1847 to 17108] | 3 of 4 |
| home-dir | no | clone | 4 | 21133 [11896 to 57967] | 18569 [11062 to 52982] | 21066 [11866 to 57650] | 3 of 4 |
| home-dir | yes | plain Git | 4 | 4229 [2206 to 12857] | 4126 [2199 to 12312] | 4076 [1960 to 12398] | 2 of 4 |
| home-dir | yes | clone | 4 | 20151 [12994 to 31795] | 18642 [12195 to 25632] | 20109 [12957 to 31005] | 2 of 4 |
| image | no | plain Git | 4 | 28274 [18764 to 38048] | 28216 [18698 to 37895] | 28229 [18632 to 37847] | 4 of 4 |
| image | no | clone | 4 | 248055 [188452 to 313825] | 202149 [155456 to 312030] | 247965 [188314 to 313804] | 4 of 4 |
| image | yes | plain Git | 4 | 12599 [3527 to 25011] | 12585 [3509 to 24940] | 12545 [3463 to 24959] | 4 of 4 |
| image | yes | clone | 4 | 176464 [22407 to 353296] | 154775 [18508 to 259075] | 176433 [22381 to 353242] | 4 of 4 |

### Marker minus no marker, same pair (back to back)

Positive means larger with the marker. Cells: median [min to max] over pairs.

| Location | Pairs | Last agent ready, plain Git (ms) | Last agent ready, clone (ms) | fseventsd, plain Git burst (pct points) | fseventsd, clone burst (pct points) | Spotlight, plain Git burst (pct points) | Spotlight, clone burst (pct points) |
|---|---|---|---|---|---|---|---|
| home-dir | 4 | 348 [-4310 to 708] | -986 [-26172 to 1108] | 4.0 [-2.4 to 7.4] | 6.7 [-0.9 to 11.7] | -1.0 [-35.7 to 1.8] | 0.4 [-16.2 to 1.9] |
| image | 4 | -11985 [-34521 to -1134] | -71591 [-166045 to 39470] | 21.1 [-17.1 to 38.1] | 1.0 [-0.8 to 18.4] | 2.1 [-2.7 to 6.1] | -0.2 [-1.0 to 0.5] |

### Machine load

| Location | Marker | Load at start of wait | Load when released | Waited (s) | Load during clone burst (max) |
|---|---|---|---|---|---|
| home-dir | no | 24.9 [8.6 to 65.1] | 20.8 [4.0 to 65.6] | 300 [180 to 300] | 33.1 [10.0 to 125.8] |
| home-dir | yes | 18.6 [7.9 to 30.3] | 16.2 [3.8 to 49.7] | 300 [120 to 300] | 23.0 [7.3 to 46.2] |
| image | no | 27.2 [12.5 to 88.2] | 23.3 [7.6 to 216.0] | 300 [300 to 300] | 27.9 [19.7 to 241.7] |
| image | yes | 32.5 [22.4 to 146.3] | 27.7 [11.1 to 60.8] | 300 [300 to 300] | 31.3 [10.1 to 65.2] |

### Largest background CPU users in the burst windows (not Git, not this test)

CPU ms in the window, median over the cell's runs, top five names by the sum over runs.

- home-dir, marker no, plain Git burst: core-lib-reshare (37490 ms mean over the 1 runs that listed it); bash (16165 ms mean over the 2 runs that listed it); rustc (12220 ms mean over the 2 runs that listed it); treepool_core-04 (8410 ms mean over the 1 runs that listed it); Agent Orchestrat (2500 ms mean over the 3 runs that listed it)
- home-dir, marker no, clone burst: core-lib-reshare (219170 ms mean over the 1 runs that listed it); bash (39300 ms mean over the 2 runs that listed it); rustc (30525 ms mean over the 2 runs that listed it); treepool_core-04 (48410 ms mean over the 1 runs that listed it); Agent Orchestrat (8425 ms mean over the 4 runs that listed it)
- home-dir, marker yes, plain Git burst: core-lib-reshare (86080 ms mean over the 1 runs that listed it); bash (7325 ms mean over the 2 runs that listed it); treepool_core-04 (11280 ms mean over the 1 runs that listed it); Agent Orchestrat (2310 ms mean over the 4 runs that listed it); fseventsd (1585 ms mean over the 4 runs that listed it)
- home-dir, marker yes, clone burst: core-lib-reshare (101720 ms mean over the 1 runs that listed it); bash (46380 ms mean over the 2 runs that listed it); treepool_core-04 (58050 ms mean over the 1 runs that listed it); rustc (34040 ms mean over the 1 runs that listed it); Agent Orchestrat (8178 ms mean over the 4 runs that listed it)
- image, marker no, plain Git burst: bash (104812 ms mean over the 4 runs that listed it); treepool_core-04 (58860 ms mean over the 1 runs that listed it); core-lib-reshare (52080 ms mean over the 1 runs that listed it); Agent Orchestrat (12590 ms mean over the 4 runs that listed it); xcodebuild (28980 ms mean over the 1 runs that listed it)
- image, marker no, clone burst: bash (1219768 ms mean over the 4 runs that listed it); treepool_core-04 (284380 ms mean over the 2 runs that listed it); Agent Orchestrat (101395 ms mean over the 4 runs that listed it); core-lib-reshare (337200 ms mean over the 1 runs that listed it); rustc (53895 ms mean over the 4 runs that listed it)
- image, marker yes, plain Git burst: treepool_core-04 (72050 ms mean over the 2 runs that listed it); bash (55775 ms mean over the 2 runs that listed it); Agent Orchestrat (7575 ms mean over the 4 runs that listed it); WindowServer (5913 ms mean over the 3 runs that listed it); ao (3013 ms mean over the 3 runs that listed it)
- image, marker yes, clone burst: bash (1273640 ms mean over the 3 runs that listed it); treepool_core-04 (294265 ms mean over the 2 runs that listed it); rustc (339840 ms mean over the 1 runs that listed it); Agent Orchestrat (83905 ms mean over the 4 runs that listed it); WindowServer (64147 ms mean over the 3 runs that listed it)

### Does Spotlight index the files? (global `mdfind` by name, up to 60 s, 50 files per rep)

| Cell | Reps | Reps with every file listed | Files listed at the end (median [min to max]) | First listed after, s (median [min to max]) |
|---|---|---|---|---|
| image, marker | 3 | 0 | 0 [0 to 0] | n/a |
| image, no marker | 3 | 0 | 0 [0 to 0] | n/a |
| home dir, marker file in the folder | 3 | 2 | 50 [0 to 50] | 22 [21 to 22] |
| home dir, no marker | 3 | 3 | 50 [50 to 50] | 3 [3 to 31] |
| home dir, folder named *.noindex (control) | 3 | 0 | 0 [0 to 0] | n/a |
