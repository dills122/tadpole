#### files-2000 · remount-cold · timing runs (5 pairs, oracle first in 3, subject first in 2)

| arm | winners ready, median of pair medians [range], ms | winners ready p95 (all winners), ms | last-agent-ready median [range], ms | rejected call median [range], ms (n) | CPU user+sys median [range], ms | peak MiB median [range] | in flight, min | wins per run, min |
|---|---|---|---|---|---|---|---|---|
| oracle | 3740 [3504-4296] | 4302 | 3746 [3509-4303] | 132 [112-354] (20) | 18183 [13623-21769] | 89 [89-90] | 14 | 10 |
| subject | 18128 [16421-25952] | 27822 | 20455 [19000-28143] | 1932 [1213-3608] (20) | 64708 [57221-81202] | 15 [15-16] | 14 | 10 |

#### files-2000 · warm · correctness runs (5 pairs, oracle first in 3, subject first in 2)

passed 5 of 5; subject sightings accepted as Pending until complete: 100 (across 5 runs); subject sightings that failed: 0; branch names plain Git lost: 1.


#### files-2000 · warm · timing runs (5 pairs, oracle first in 3, subject first in 2)

| arm | winners ready, median of pair medians [range], ms | winners ready p95 (all winners), ms | last-agent-ready median [range], ms | rejected call median [range], ms (n) | CPU user+sys median [range], ms | peak MiB median [range] | in flight, min | wins per run, min |
|---|---|---|---|---|---|---|---|---|
| oracle | 2651 [2317-3069] | 3110 | 2669 [2330-3119] | 121 [104-158] (22) | 7011 [6029-7943] | 90 [81-90] | 14 | 9 |
| subject | 13327 [12921-20852] | 25735 | 16406 [16065-26316] | 2013 [1444-3026] (20) | 47285 [40492-60552] | 15 [15-15] | 14 | 10 |

#### tiny · remount-cold · timing runs (5 pairs, oracle first in 3, subject first in 2)

| arm | winners ready, median of pair medians [range], ms | winners ready p95 (all winners), ms | last-agent-ready median [range], ms | rejected call median [range], ms (n) | CPU user+sys median [range], ms | peak MiB median [range] | in flight, min | wins per run, min |
|---|---|---|---|---|---|---|---|---|
| oracle | 221 [188-820] | 836 | 288 [197-852] | 164 [103-325] (20) | 1403 [1340-1454] | 1 [1-1] | 14 | 10 |
| subject | 3478 [1786-5668] | 7463 | 5341 [2429-8295] | 4436 [2024-5340] (20) | 7326 [6779-7829] | 1 [1-1] | 14 | 10 |

#### tiny · warm · correctness runs (5 pairs, oracle first in 3, subject first in 2)

passed 5 of 5; subject sightings accepted as Pending until complete: 49 (across 5 runs); subject sightings that failed: 0; branch names plain Git lost: 0.


#### tiny · warm · timing runs (5 pairs, oracle first in 3, subject first in 2)

| arm | winners ready, median of pair medians [range], ms | winners ready p95 (all winners), ms | last-agent-ready median [range], ms | rejected call median [range], ms (n) | CPU user+sys median [range], ms | peak MiB median [range] | in flight, min | wins per run, min |
|---|---|---|---|---|---|---|---|---|
| oracle | 311 [184-2208] | 2425 | 340 [198-2726] | 199 [118-346] (20) | 1360 [1358-1566] | 1 [1-1] | 14 | 10 |
| subject | 4278 [1960-9122] | 10202 | 9386 [2612-10484] | 3948 [1852-8677] (20) | 7396 [6833-8132] | 1 [1-1] | 14 | 10 |

