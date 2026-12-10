# Retired core code, kept as git tags (2026-12-09)

On 2026-12-09 the owner decided to retire dead or dormant code in `crates/core` by **annotated git tag plus this stub, never a silent delete** (issues [#453](https://github.com/dills122/tadpole/issues/453) items 8 to 10 and [#179](https://github.com/dills122/tadpole/issues/179); decision entry in [the brief](../brief.md#2026-12-09-owner-decision-retire-the-dormant-re-share-lane-archive-the-ignored-benchmarks-and-the-npm-tree-verifier-453-179)). Each tag was created on the `origin/main` tip `db6c7ea17a553dba57127983def826546292ad69` **before** anything was deleted, and pushed on its own (no other tag, no force). Every tag is annotated and its message lists what it holds and how to restore it.

| Tag | What it holds | Why it went |
|---|---|---|
| `archive/reshare-lane-2026-12-09` | core `clone/reshare.rs` (swap engine, libproc holder scan) and `clone/reshare/tests.rs` (adversarial writers, E18 recorder), conformance `tests/s2_idle_disk.rs` and `tests/mmap.rs`; and, as they were, `CloneBackend::reshare_many`, `with_reshare_config`, `with_idle_check` (`clone/backend.rs`) and the re-share settling and the re-share kill-matrix tests (`clone/recovery.rs`) | The lane was merged dormant and off by default (brief, 2026-12-06 item 1, D8). No shipped program called it. |
| `archive/measurement-harness-2026-12-09` | `bench_e24` and its helpers (`space/inventory.rs`), `e20_creation_latency_pairs` (`clone/backend/tests.rs`), `measure_metadata_check_overhead` (`clone/primitive.rs`), `bench_per_call_launcher_vs_resolved` (`git/launcher.rs`) | Ignored tests that never run in CI; owner rule 2026-12-07: no benchmarks. The evidence docs they produced are kept. |
| `archive/npm-verify-tree-2026-12-09` | `verify_tree`, `TreeCheck` and helpers (`deps/pm/npm.rs`), their 8 tests (`deps/tests/key.rs`) | No product caller. The product npm check is `npm ls --all --offline` alone. |

## Restore

```sh
git fetch origin tag archive/reshare-lane-2026-12-09      # or one of the other two tags
git show archive/reshare-lane-2026-12-09:crates/core/src/clone/reshare.rs      # read one file
git checkout archive/reshare-lane-2026-12-09 -- crates/core/src/clone/reshare.rs crates/core/src/clone/reshare/tests.rs
```

`git checkout <tag> -- <paths>` puts whole files back. For the parts that were cut out of a file that still exists (the backend, recovery and the measurement tests), read the file at the tag and copy the function; the file at the tag is not a drop-in replacement for today's. Restoring the lane also needs the `pub mod reshare;` line in `crates/core/src/clone/mod.rs`, and the tier rows in `scripts/ci-tiers.txt`.

## What stays

- **The frozen trait still has `reshare_candidates` and `reshare`.** `CloneBackend::reshare` now answers `Skipped { Unsupported }` for a view it manages and `ViewNotFound` for one it does not. It reads and writes nothing. `reshare_candidates` still lists the tracked regular files, so the frozen contract suite (`expect_candidates = true`) is unchanged.
- **Recovery reports a leftover re-share record and never settles it.** The `reshare` record kind is still read. If a swap directory holds a kept original, recovery names the file (`BothCopies`) and deletes nothing; with nothing kept it closes the record. The purge checks in the CLI and the daemon still refuse while `swap/` or `conflicts/` hold anything. A record that names a path outside the worktree is reported as unreadable and left whole.
- **Adoption still reports `ReshareOff`.** The daemon's adoption report (`crates/daemon/src/adopt.rs`) is unchanged: it says existing worktrees cannot be adopted, and that stays true. Whether to build a new re-share is a future owner decision; it would be a new design, not a revert.
- **Evidence is kept.** `docs/gates/evidence/` and `docs/gates/data/` are unchanged apart from notes that the harness is archived. Documents written before 2026-12-09 may still name the removed files and test names; they describe what was true then, and the tags hold the code they mean.
