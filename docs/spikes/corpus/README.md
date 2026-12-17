# CORPUS-1: the Tadpole engine over real repositories

2026-12-07 · item CORPUS-1 of the alpha lane · results and findings in [`docs/gates/evidence/corpus.md`](../../gates/evidence/corpus.md).

A correctness and space census. It records no timings and makes no timing claim. Nothing is installed or built. Network use is read-only `git clone` over HTTPS of public repositories and read-only GitHub API calls for public metadata (owner offer of 2026-12-07: the owner's public repositories plus well-known open source). Nothing is pushed, forked or filed.

The runner and `lockfacts.py` remain live. [Restore the archived scripts](../../archived/research-2026-12-17.md) in a disposable checkout for manifest preparation, probing or reporting.

| File | What it is |
|---|---|
| [`manifest.json`](manifest.json) | The corpus: id, URL, pinned SHA, classification columns, reason for the pick, and the entries skipped over 500 MiB. |
| [`manifest-table.md`](manifest-table.md) | The same, as a table. |
| [`build_manifest.py`](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/spikes/corpus/build_manifest.py) | Builds both from the raw data below (offline). Picks and one-line reasons live here. |
| [`probe.py`](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/spikes/corpus/probe.py) | Throwaway shallow, blobless, no-checkout clone of one repository; reads the tree and a few manifests; prints classification facts as JSON. |
| [`lockfacts.py`](lockfacts.py) | Read-only lockfile facts of a checked-out repository (package counts, install-script flags, non-registry sources). |
| [`summarize.py`](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/spikes/corpus/summarize.py) | Turns the census records into [`data/summary.md`](data/summary.md). |
| [`data/probes-owner.jsonl`](data/probes-owner.jsonl), [`data/probes-oss.jsonl`](data/probes-oss.jsonl) | Raw probe output (all 105 owner-public repositories; 31 open-source probes). |
| [`data/owner-public-meta.json`](data/owner-public-meta.json), [`data/oss-meta.json`](data/oss-meta.json) | Public GitHub metadata (size, dates, fork, archived) as fetched on 2026-12-07. |
| [`data/engine.jsonl`](data/engine.jsonl) | One census record per repository and row: eligibility facts, the engine's decision, parity, space. |
| [`data/fetch.jsonl`](data/fetch.jsonl) | One record per fetch: pin verified or the reason for a skip or failure. |
| [`data/lockfacts.jsonl`](data/lockfacts.jsonl) | Lockfile facts per repository. |
| [`../../../scripts/corpus-fetch.sh`](../../../scripts/corpus-fetch.sh) | Fetches one manifest repository into a fresh isolated APFS image, runs a command, deletes the image. |
| [`../../../scripts/corpus-run.sh`](../../../scripts/corpus-run.sh) | Runs the census over the manifest, one repository at a time under `nice -n 10`. |
| [`../../../crates/conformance/tests/corpus_census.rs`](../../../crates/conformance/tests/corpus_census.rs) | The census test. Default tests run on generated fixtures; `census_one` is the ignored per-repository run. |

## Reproduce

```sh
scripts/corpus-run.sh --set A            # or --set B, or --only <id>
scripts/corpus-run.sh --partial-rows     # the blobless-clone rows
# Optional report, after restoring the scripts
python3 -I docs/spikes/corpus/summarize.py > docs/spikes/corpus/data/summary.md
```

Each repository gets its own sparse APFS image (no privileges), is cloned in full at the manifest SHA with a scrubbed Git (no user or system config, no credential helper, no prompts), and the image is detached and deleted afterwards. The runner skips and records anything over 500 MiB and anything the host cannot hold with 3x the repository's size free.

Host: the same machine as the other alpha measurements, loaded by other workers. That does not matter for this item, which reads no clocks.

## Manifest

The full table (set, repository, pin, lockfiles, workspaces, native build scripts, submodules, LFS, eol attributes, tracked files, reason for the pick, and the entries skipped over 500 MiB) is in [`manifest-table.md`](manifest-table.md). It was repeated here byte for byte and is now kept in that one file.
