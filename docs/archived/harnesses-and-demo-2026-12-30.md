# Measurement suites, savings demo and one-off scripts · removed 2026-12-30

The owner approved taking these off the main branch on 2026-12-30 (S147). Nothing in the product used them. They are not tagged. A commit on `main` that holds them is [`646eda7c`](https://github.com/dills122/tadpole/tree/646eda7c541eee5f9c73cb3b21e8af137cb4f4a2/).

The three suites were in `crates/conformance/tests/`.

| Removed | Lines | What it was | Its record |
|---|---:|---|---|
| [`indexer.rs`](https://github.com/dills122/tadpole/blob/646eda7c541eee5f9c73cb3b21e8af137cb4f4a2/crates/conformance/tests/indexer.rs) | 1,739 | E15: load during a burst of ten creations | [e15](../gates/evidence/e15.md) |
| [`metadata_scale.rs`](https://github.com/dills122/tadpole/blob/646eda7c541eee5f9c73cb3b21e8af137cb4f4a2/crates/conformance/tests/metadata_scale.rs) | 1,099 | E6-lite: metadata cost at 100,000 files | [e6-lite](../gates/evidence/e6-lite.md) |
| [`snapshots.rs`](https://github.com/dills122/tadpole/blob/646eda7c541eee5f9c73cb3b21e8af137cb4f4a2/crates/conformance/tests/snapshots.rs) | 521 | E7: freed space when a clone or a snapshot still holds the blocks | [e7](../gates/evidence/e7.md) |
| [Demo crate](https://github.com/dills122/tadpole/tree/646eda7c541eee5f9c73cb3b21e8af137cb4f4a2/crates/demo) | 2,722 | `tadpole-demo`: plain Git against Tadpole on a disposable copy | [demo](../demo.md) |
| [`adopt-alpha-live.sh`](https://github.com/dills122/tadpole/blob/646eda7c541eee5f9c73cb3b21e8af137cb4f4a2/scripts/adopt-alpha-live.sh) | 516 | The first swap of a live install to alpha.1 | [updates design](../design/updates-own-updater.md) |
| [`gui-ui-check.sh`](https://github.com/dills122/tadpole/blob/646eda7c541eee5f9c73cb3b21e8af137cb4f4a2/scripts/gui-ui-check.sh), its two helpers and its self-test | 995 | An owner checklist for one round of interface fixes, in a scratch copy | [its runbook](https://github.com/dills122/tadpole/blob/646eda7c541eee5f9c73cb3b21e8af137cb4f4a2/docs/testing/gui-ui-check.md) (338 lines, removed too) |

The measurements, the evidence pages and the raw data stay valid and stay where they were. The tier table lines of the suites and of the demo went with them.

Two of the removed tests compared the free space a whole volume loses with Tadpole and with plain Git: `the_clone_arm_records_every_rung_shares_extents_and_costs_less` and `image_run_creates_compares_and_cleans_up`. `crates/conformance/tests/parity.rs` stays and still checks file by file how many bytes a clone adds.

The postponed privileged snapshot test of [#210](https://github.com/dills122/tadpole/issues/210) (`real_snapshot_holds_blocks_after_removal`) is in `snapshots.rs`. It never passed, because it needs root. Restore that file to run it.

## Restore

In a disposable checkout, from the root. Checkout replaces and stages the paths it names.

```sh
git checkout 646eda7c541eee5f9c73cb3b21e8af137cb4f4a2 -- crates/conformance/tests/snapshots.rs
```

A suite also needs its `target` and `override` lines back in `scripts/ci-tiers.txt` (`git show 646eda7c:scripts/ci-tiers.txt`). The demo also needs its line in the `members` list of `Cargo.toml`. To run any of them as they were, a checkout of the whole commit is simpler.
