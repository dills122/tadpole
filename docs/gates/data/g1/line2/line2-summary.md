| Shape | Width | Temp | Plain median [range], ms | Clone median [range], ms | Limit (1.5x or +250 ms), ms | Clone / plain, median [range] | Line 2 on the medians | Pairs meeting line 2 | Pairs meeting 1.2x | Pairs | Noisy cells (plain+clone) |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 20 x 8 MiB | 1 | warm | 973 [900 to 986] | 1,080 [1,074 to 1,086] | 1,459 | 1.12 [1.10 to 1.20] | **PASS** | 5 of 5 | 5 of 5 | 5 | 0 |
| 20 x 8 MiB | 1 | cold | 984 [976 to 985] | 1,086 [1,073 to 1,088] | 1,476 | 1.10 [1.10 to 1.10] | **PASS** | 5 of 5 | 5 of 5 | 5 | 0 |
| 20 x 8 MiB | 10 | warm | 1,338 [1,180 to 1,601] | 2,831 [2,802 to 2,873] | 2,007 | 2.09 [1.77 to 2.41] | **MISS** | 0 of 5 | 0 of 5 | 5 | 0 |
| 20 x 8 MiB | 10 | cold | 2,398 [2,164 to 2,444] | 2,873 [2,840 to 2,885] | 3,598 | 1.20 [1.17 to 1.33] | **PASS** | 5 of 5 | 2 of 5 | 5 | 0 |
| 2,000 x 2 KiB | 1 | warm | 435 [430 to 444] | 1,229 [1,208 to 1,317] | 685 | 2.85 [2.78 to 2.99] | **MISS** | 0 of 5 | 0 of 5 | 5 | 0 |
| 2,000 x 2 KiB | 1 | cold | 424 [418 to 428] | 1,215 [1,197 to 1,269] | 674 | 2.86 [2.82 to 2.96] | **MISS** | 0 of 5 | 0 of 5 | 5 | 0 |
| 2,000 x 2 KiB | 10 | warm | 2,571 [2,549 to 2,640] | 5,021 [4,946 to 5,102] | 3,856 | 1.95 [1.90 to 2.00] | **MISS** | 0 of 5 | 0 of 5 | 5 | 0 |
| 2,000 x 2 KiB | 10 | cold | 3,760 [3,705 to 3,809] | 4,794 [4,718 to 4,831] | 5,640 | 1.27 [1.27 to 1.28] | **PASS** | 5 of 5 | 0 of 5 | 5 | 0 |
| 20,000 x 2 KiB | 1 | warm | 3,610 [3,497 to 3,652] | 10,700 [10,621 to 10,943] | 5,415 | 3.03 [2.91 to 3.09] | **MISS** | 0 of 5 | 0 of 5 | 5 | 0 |
| 20,000 x 2 KiB | 1 | cold | 3,494 [3,386 to 3,716] | 10,443 [10,295 to 11,421] | 5,241 | 3.02 [2.98 to 3.08] | **MISS** | 0 of 5 | 0 of 5 | 5 | 0 |
| 20,000 x 2 KiB | 10 | warm | 35,939 [34,165 to 37,514] | 90,728 [81,219 to 103,680] | 53,908 | 2.57 [2.17 to 2.76] | **MISS** | 0 of 5 | 0 of 5 | 5 | 0 |
| 20,000 x 2 KiB | 10 | cold | 46,395 [32,144 to 46,914] | 57,861 [57,728 to 58,200] | 69,593 | 1.25 [1.24 to 1.80] | **PASS** | 4 of 5 | 0 of 5 | 5 | 0 |

**Per pair** (ms; load1 at the start of each cell in brackets; `noisy` marks a cell whose load did not settle below 4):

| Shape | Width | Temp | Pair | Order | Plain | Clone | Ratio | Line 2 | Load plain / clone | Noisy | Unclean or failed creations |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 20 x 8 MiB | 1 | warm | 0 | pw,cw,pc,cc | 902 | 1,077 | 1.19 | meets | 3.7 / 3.7 | - | 0 |
| 20 x 8 MiB | 1 | warm | 1 | cw,pc,cc,pw | 900 | 1,080 | 1.20 | meets | 3.8 / 3.0 | - | 0 |
| 20 x 8 MiB | 1 | warm | 2 | pc,cc,pw,cw | 986 | 1,080 | 1.10 | meets | 3.0 / 2.9 | - | 0 |
| 20 x 8 MiB | 1 | warm | 3 | cc,pw,cw,pc | 973 | 1,086 | 1.12 | meets | 2.4 / 2.2 | - | 0 |
| 20 x 8 MiB | 1 | warm | 4 | pw,cw,pc,cc | 977 | 1,074 | 1.10 | meets | 2.0 / 1.9 | - | 0 |
| 20 x 8 MiB | 1 | cold | 0 | pw,cw,pc,cc | 984 | 1,087 | 1.10 | meets | 3.1 / 2.9 | - | 0 |
| 20 x 8 MiB | 1 | cold | 1 | cw,pc,cc,pw | 976 | 1,074 | 1.10 | meets | 3.0 / 2.7 | - | 0 |
| 20 x 8 MiB | 1 | cold | 2 | pc,cc,pw,cw | 985 | 1,086 | 1.10 | meets | 3.4 / 3.2 | - | 0 |
| 20 x 8 MiB | 1 | cold | 3 | cc,pw,cw,pc | 976 | 1,073 | 1.10 | meets | 1.9 / 2.7 | - | 0 |
| 20 x 8 MiB | 1 | cold | 4 | pw,cw,pc,cc | 985 | 1,088 | 1.10 | meets | 1.9 / 1.7 | - | 0 |
| 20 x 8 MiB | 10 | warm | 0 | pw,cw,pc,cc | 1,601 | 2,831 | 1.77 | misses | 1.8 / 2.5 | - | 0 |
| 20 x 8 MiB | 10 | warm | 1 | cw,pc,cc,pw | 1,180 | 2,830 | 2.40 | misses | 4.0 / 2.9 | - | 0 |
| 20 x 8 MiB | 10 | warm | 2 | pc,cc,pw,cw | 1,193 | 2,873 | 2.41 | misses | 3.1 / 3.0 | - | 0 |
| 20 x 8 MiB | 10 | warm | 3 | cc,pw,cw,pc | 1,441 | 2,856 | 1.98 | misses | 3.7 / 3.8 | - | 0 |
| 20 x 8 MiB | 10 | warm | 4 | pw,cw,pc,cc | 1,338 | 2,802 | 2.09 | misses | 3.7 / 3.4 | - | 0 |
| 20 x 8 MiB | 10 | cold | 0 | pw,cw,pc,cc | 2,444 | 2,866 | 1.17 | meets | 2.6 / 2.9 | - | 0 |
| 20 x 8 MiB | 10 | cold | 1 | cw,pc,cc,pw | 2,440 | 2,885 | 1.18 | meets | 2.9 / 3.8 | - | 0 |
| 20 x 8 MiB | 10 | cold | 2 | pc,cc,pw,cw | 2,340 | 2,840 | 1.21 | meets | 3.7 / 3.4 | - | 0 |
| 20 x 8 MiB | 10 | cold | 3 | cc,pw,cw,pc | 2,398 | 2,885 | 1.20 | meets | 3.8 / 3.0 | - | 0 |
| 20 x 8 MiB | 10 | cold | 4 | pw,cw,pc,cc | 2,164 | 2,873 | 1.33 | meets | 2.9 / 3.2 | - | 2 |
| 2,000 x 2 KiB | 1 | warm | 0 | pw,cw,pc,cc | 441 | 1,317 | 2.99 | misses | 4.0 / 3.7 | - | 0 |
| 2,000 x 2 KiB | 1 | warm | 1 | cw,pc,cc,pw | 435 | 1,225 | 2.81 | misses | 2.9 / 3.3 | - | 0 |
| 2,000 x 2 KiB | 1 | warm | 2 | pc,cc,pw,cw | 430 | 1,229 | 2.86 | misses | 2.6 / 3.5 | - | 0 |
| 2,000 x 2 KiB | 1 | warm | 3 | cc,pw,cw,pc | 444 | 1,267 | 2.85 | misses | 2.8 / 4.0 | - | 0 |
| 2,000 x 2 KiB | 1 | warm | 4 | pw,cw,pc,cc | 434 | 1,208 | 2.78 | misses | 3.4 / 3.4 | - | 0 |
| 2,000 x 2 KiB | 1 | cold | 0 | pw,cw,pc,cc | 420 | 1,202 | 2.86 | misses | 3.4 / 3.5 | - | 0 |
| 2,000 x 2 KiB | 1 | cold | 1 | cw,pc,cc,pw | 424 | 1,197 | 2.82 | misses | 3.1 / 3.1 | - | 0 |
| 2,000 x 2 KiB | 1 | cold | 2 | pc,cc,pw,cw | 418 | 1,218 | 2.91 | misses | 3.1 / 2.9 | - | 0 |
| 2,000 x 2 KiB | 1 | cold | 3 | cc,pw,cw,pc | 426 | 1,215 | 2.85 | misses | 3.5 / 3.1 | - | 0 |
| 2,000 x 2 KiB | 1 | cold | 4 | pw,cw,pc,cc | 428 | 1,269 | 2.96 | misses | 3.6 / 3.7 | - | 0 |
| 2,000 x 2 KiB | 10 | warm | 0 | pw,cw,pc,cc | 2,589 | 5,051 | 1.95 | misses | 2.3 / 2.4 | - | 0 |
| 2,000 x 2 KiB | 10 | warm | 1 | cw,pc,cc,pw | 2,562 | 4,946 | 1.93 | misses | 3.7 / 3.4 | - | 0 |
| 2,000 x 2 KiB | 10 | warm | 2 | pc,cc,pw,cw | 2,571 | 5,016 | 1.95 | misses | 3.3 / 3.1 | - | 0 |
| 2,000 x 2 KiB | 10 | warm | 3 | cc,pw,cw,pc | 2,640 | 5,021 | 1.90 | misses | 3.6 / 3.7 | - | 0 |
| 2,000 x 2 KiB | 10 | warm | 4 | pw,cw,pc,cc | 2,549 | 5,102 | 2.00 | misses | 3.7 / 3.9 | - | 0 |
| 2,000 x 2 KiB | 10 | cold | 0 | pw,cw,pc,cc | 3,809 | 4,831 | 1.27 | meets | 3.1 / 3.3 | - | 0 |
| 2,000 x 2 KiB | 10 | cold | 1 | cw,pc,cc,pw | 3,705 | 4,718 | 1.27 | meets | 3.9 / 3.7 | - | 0 |
| 2,000 x 2 KiB | 10 | cold | 2 | pc,cc,pw,cw | 3,775 | 4,809 | 1.27 | meets | 3.5 / 3.9 | - | 0 |
| 2,000 x 2 KiB | 10 | cold | 3 | cc,pw,cw,pc | 3,760 | 4,794 | 1.28 | meets | 3.8 / 3.9 | - | 0 |
| 2,000 x 2 KiB | 10 | cold | 4 | pw,cw,pc,cc | 3,741 | 4,750 | 1.27 | meets | 3.9 / 3.7 | - | 0 |
| 20,000 x 2 KiB | 1 | warm | 0 | pw,cw,pc,cc | 3,652 | 10,621 | 2.91 | misses | 3.0 / 3.6 | - | 0 |
| 20,000 x 2 KiB | 1 | warm | 1 | cw,pc,cc,pw | 3,497 | 10,796 | 3.09 | misses | 3.9 / 3.8 | - | 0 |
| 20,000 x 2 KiB | 1 | warm | 2 | pc,cc,pw,cw | 3,630 | 10,640 | 2.93 | misses | 3.1 / 2.7 | - | 0 |
| 20,000 x 2 KiB | 1 | warm | 3 | cc,pw,cw,pc | 3,610 | 10,943 | 3.03 | misses | 2.7 / 2.7 | - | 0 |
| 20,000 x 2 KiB | 1 | warm | 4 | pw,cw,pc,cc | 3,518 | 10,700 | 3.04 | misses | 3.1 / 2.7 | - | 0 |
| 20,000 x 2 KiB | 1 | cold | 0 | pw,cw,pc,cc | 3,716 | 11,421 | 3.07 | misses | 3.2 / 3.7 | - | 0 |
| 20,000 x 2 KiB | 1 | cold | 1 | cw,pc,cc,pw | 3,503 | 10,544 | 3.01 | misses | 3.1 / 3.9 | - | 0 |
| 20,000 x 2 KiB | 1 | cold | 2 | pc,cc,pw,cw | 3,405 | 10,295 | 3.02 | misses | 3.7 / 2.9 | - | 0 |
| 20,000 x 2 KiB | 1 | cold | 3 | cc,pw,cw,pc | 3,494 | 10,416 | 2.98 | misses | 2.3 / 3.7 | - | 0 |
| 20,000 x 2 KiB | 1 | cold | 4 | pw,cw,pc,cc | 3,386 | 10,443 | 3.08 | misses | 2.3 / 2.4 | - | 0 |
| 20,000 x 2 KiB | 10 | warm | 0 | pw,cw,pc,cc | 37,514 | 103,680 | 2.76 | misses | 3.0 / 3.3 | - | 0 |
| 20,000 x 2 KiB | 10 | warm | 1 | cw,pc,cc,pw | 34,980 | 90,020 | 2.57 | misses | 3.9 / 3.8 | - | 0 |
| 20,000 x 2 KiB | 10 | warm | 2 | pc,cc,pw,cw | 35,939 | 90,728 | 2.52 | misses | 3.9 / 3.2 | - | 0 |
| 20,000 x 2 KiB | 10 | warm | 3 | cc,pw,cw,pc | 37,454 | 81,219 | 2.17 | misses | 4.0 / 3.8 | - | 0 |
| 20,000 x 2 KiB | 10 | warm | 4 | pw,cw,pc,cc | 34,165 | 92,456 | 2.71 | misses | 3.7 / 2.9 | - | 0 |
| 20,000 x 2 KiB | 10 | cold | 0 | pw,cw,pc,cc | 46,914 | 58,088 | 1.24 | meets | 2.6 / 3.9 | - | 0 |
| 20,000 x 2 KiB | 10 | cold | 1 | cw,pc,cc,pw | 46,395 | 58,200 | 1.25 | meets | 2.6 / 3.8 | - | 0 |
| 20,000 x 2 KiB | 10 | cold | 2 | pc,cc,pw,cw | 46,512 | 57,728 | 1.24 | meets | 4.0 / 3.4 | - | 0 |
| 20,000 x 2 KiB | 10 | cold | 3 | cc,pw,cw,pc | 39,695 | 57,861 | 1.46 | meets | 3.4 / 3.7 | - | 2 |
| 20,000 x 2 KiB | 10 | cold | 4 | pw,cw,pc,cc | 32,144 | 57,771 | 1.80 | misses | 3.8 / 3.8 | - | 4 |
