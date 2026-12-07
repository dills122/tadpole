#### files-2000 · remount-cold · timing runs (5 pairs, oracle first in 3, subject first in 2)

| arm | winners ready, median of pair medians [range], ms | winners ready p95 (all winners), ms | last-agent-ready median [range], ms | rejected call median [range], ms (n) | CPU user+sys median [range], ms | peak MiB median [range] | in flight, min | wins per run, min |
|---|---|---|---|---|---|---|---|---|
| oracle | 3795 [3693-3838] | 3844 | 3799 [3708-3845] | 114 [107-142] (20) | 23518 [20752-24043] | 90 [89-90] | 14 | 10 |
| subject | 4904 [4752-5215] | 5843 | 5823 [5646-6058] | 1491 [843-1795] (20) | 16646 [15194-20441] | 9 [9-9] | 14 | 10 |

#### files-2000 · warm · correctness runs (5 pairs, oracle first in 3, subject first in 2)

passed 5 of 5; subject sightings accepted as Pending until complete: 100 (across 5 runs); subject sightings that failed: 0; branch names plain Git lost: 0.


#### files-2000 · warm · timing runs (5 pairs, oracle first in 3, subject first in 2)

| arm | winners ready, median of pair medians [range], ms | winners ready p95 (all winners), ms | last-agent-ready median [range], ms | rejected call median [range], ms (n) | CPU user+sys median [range], ms | peak MiB median [range] | in flight, min | wins per run, min |
|---|---|---|---|---|---|---|---|---|
| oracle | 2595 [2571-2632] | 2662 | 2613 [2583-2665] | 108 [105-122] (20) | 6593 [6338-6913] | 90 [90-90] | 14 | 10 |
| subject | 5142 [5063-5359] | 6019 | 6019 [5949-6319] | 1236 [878-1986] (20) | 17099 [13980-19344] | 9 [9-9] | 14 | 10 |

#### tiny · remount-cold · timing runs (5 pairs, oracle first in 3, subject first in 2)

| arm | winners ready, median of pair medians [range], ms | winners ready p95 (all winners), ms | last-agent-ready median [range], ms | rejected call median [range], ms (n) | CPU user+sys median [range], ms | peak MiB median [range] | in flight, min | wins per run, min |
|---|---|---|---|---|---|---|---|---|
| oracle | 190 [183-198] | 206 | 204 [193-209] | 128 [111-136] (20) | 1378 [1313-1420] | 1 [1-1] | 14 | 10 |
| subject | 1556 [1515-1601] | 2282 | 2282 [2188-2314] | 1528 [1175-1728] (20) | 4094 [4065-4173] | 1 [1-1] | 14 | 10 |

#### tiny · warm · correctness runs (5 pairs, oracle first in 3, subject first in 2)

passed 5 of 5; subject sightings accepted as Pending until complete: 68 (across 5 runs); subject sightings that failed: 0; branch names plain Git lost: 0.


#### tiny · warm · timing runs (5 pairs, oracle first in 3, subject first in 2)

| arm | winners ready, median of pair medians [range], ms | winners ready p95 (all winners), ms | last-agent-ready median [range], ms | rejected call median [range], ms (n) | CPU user+sys median [range], ms | peak MiB median [range] | in flight, min | wins per run, min |
|---|---|---|---|---|---|---|---|---|
| oracle | 182 [176-197] | 201 | 193 [188-205] | 102 [101-114] (20) | 1505 [1436-1533] | 1 [1-1] | 14 | 10 |
| subject | 1615 [1594-1644] | 2297 | 2297 [2284-2327] | 1446 [1287-1824] (20) | 4216 [4159-4270] | 1 [1-1] | 14 | 10 |

