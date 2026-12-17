# Archived run data

Raw results R1 to R4 and SYN of the node-deps spike: 7 raw files (56 KiB) were moved out of the working tree on 2026-12-09
by owner decision (refactor tracker #450). Nothing was lost: they are in the annotated tag
**`archive/docs-run-data-2026-12-09`**, taken on `main` at commit `db6c7ea17a553dba57127983def826546292ad69` before the files were deleted.
The summaries retain their measurements. See the [research archive](../../../archived/research-2026-12-17.md) for the retired spike scripts.

## Get them back

```sh
# all of this directory
git checkout archive/docs-run-data-2026-12-09 -- docs/spikes/node-deps/data
# read one file without checking it out
git show archive/docs-run-data-2026-12-09:docs/spikes/node-deps/data/R1.json
```

[`ARCHIVED.sha256`](ARCHIVED.sha256) lists every archived path with its SHA-256. After a restore,
`shasum -a 256 -c ARCHIVED.sha256` run from the repository root proves the files are the recorded ones.
Delete the restored files again before committing (they are archived on purpose); the tag is the record.

## What was archived

| Subdirectory | Files | KiB |
|---|---:|---:|
| (files directly in this directory) | 7 | 56 |
