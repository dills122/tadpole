# Archived run data

Raw results of the first spikes (bench, branch, cache, divergence, mechanisms, parity, real, selective): 9 raw files (32 KiB) were moved out of the working tree on 2026-12-09
by owner decision (refactor tracker #450). Nothing was lost: they are in the annotated tag
**`archive/docs-run-data-2026-12-09`**, taken on `main` at commit `db6c7ea17a553dba57127983def826546292ad69` before the files were deleted.
The Markdown summaries and the scripts that built them stay in this directory. Every number a summary quotes is still in that summary.

## Get them back

```sh
# all of this directory
git checkout archive/docs-run-data-2026-12-09 -- docs/spikes/results
# read one file without checking it out
git show archive/docs-run-data-2026-12-09:docs/spikes/results/bench.jsonl
```

[`ARCHIVED.sha256`](ARCHIVED.sha256) lists every archived path with its SHA-256. After a restore,
`shasum -a 256 -c ARCHIVED.sha256` run from the repository root proves the files are the recorded ones.
Delete the restored files again before committing (they are archived on purpose); the tag is the record.

## What was archived

| Subdirectory | Files | KiB |
|---|---:|---:|
| (files directly in this directory) | 9 | 32 |
