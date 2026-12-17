# Archived run data

Raw run data of the Gate 0 to Gate 1e measurements and the evidence items (E-series, S2, T1c, 1.x, rust-target, np1, v2-prototype): 219 raw files (7289 KiB) were moved out of the working tree on 2026-12-09
by owner decision (refactor tracker #450). Nothing was lost: they are in the annotated tag
**`archive/docs-run-data-2026-12-09`**, taken on `main` at commit `db6c7ea17a553dba57127983def826546292ad69` before the files were deleted.
The summaries retain their measurements. See the [research archive](../../archived/research-2026-12-17.md) for the retired spike scripts.

## Get them back

```sh
# all of this directory
git checkout archive/docs-run-data-2026-12-09 -- docs/gates/data
# one subdirectory
git checkout archive/docs-run-data-2026-12-09 -- docs/gates/data/1.12
# read one file without checking it out
git show archive/docs-run-data-2026-12-09:docs/gates/data/1.12/host.json
```

[`ARCHIVED.sha256`](ARCHIVED.sha256) lists every archived path with its SHA-256. After a restore,
`shasum -a 256 -c ARCHIVED.sha256` run from the repository root proves the files are the recorded ones.
Delete the restored files again before committing (they are archived on purpose); the tag is the record.

## What was archived

| Subdirectory | Files | KiB |
|---|---:|---:|
| `1.12` | 2 | 87 |
| `1.8r` | 4 | 338 |
| `e0` | 6 | 42 |
| `e1` | 7 | 284 |
| `e13` | 18 | 37 |
| `e15` | 19 | 4327 |
| `e17` | 6 | 68 |
| `e18` | 7 | 50 |
| `e1b` | 4 | 57 |
| `e20` | 3 | 3 |
| `e23` | 5 | 9 |
| `e24` | 4 | 54 |
| `e26` | 3 | 1 |
| `e6-lite` | 1 | 20 |
| `e7` | 5 | 5 |
| `flakes` | 30 | 34 |
| `g1` | 30 | 705 |
| `g1b` | 3 | 115 |
| `g1c` | 11 | 276 |
| `g1d` | 4 | 107 |
| `g1e` | 5 | 44 |
| `g1e-swift-jvm` | 11 | 50 |
| `np1` | 2 | 49 |
| `rust-target` | 8 | 465 |
| `rust-target-2` | 4 | 11 |
| `s2-idle-disk` | 3 | 19 |
| `t1c` | 5 | 14 |
| `v2-prototype` | 9 | 17 |
