# CI pipeline

One workflow, `.github/workflows/ci.yml`, runs on every pull request to `main` and every push to `main`. `scripts/check.sh` is the single source of truth for what is checked; CI calls its subcommands.

The owner approved the split into the jobs below on 2026-12-06 (the only workflow change covered by that approval).

## Local entry point

| Command | Runs |
| --- | --- |
| `scripts/check.sh` or `scripts/check.sh all` | `fmt`, then `rust`, then `swift` (unchanged for developers) |
| `scripts/check.sh fmt` | `cargo fmt --check` |
| `scripts/check.sh rust` | `clippy`, then `test` (below) |
| `scripts/check.sh clippy` | `cargo clippy --workspace --all-targets -- -D warnings` |
| `scripts/check.sh test` | `cargo test --workspace` (everything, one process; the local default) |
| `scripts/check.sh test <group>` | One CI shard: `core`, `conformance-1`, `conformance-2` or `rest` |
| `scripts/check.sh swift` | `swift build`, then `swift test` in `app/` |

## Jobs

| Job | Runner | Does | Runs when |
| --- | --- | --- | --- |
| `changes` | ubuntu | Classifies the diff with `scripts/ci-changes.sh`: `docs-only` or `code`. | always |
| `fmt` | ubuntu | `scripts/check.sh fmt` with the toolchain pinned in `rust-toolchain.toml`. | code change |
| `clippy` | macOS | `scripts/check.sh clippy` (macOS because the code has macOS-only paths). | code change |
| `test (core)` | macOS | `cargo test -p treepool-core`. | code change |
| `test (conformance-1)` | macOS | `treepool-conformance` lib and doc tests plus `s2_idle_disk`, `hooks_path`, `latency_cold`, `alpha_e2e`. | code change |
| `test (conformance-2)` | macOS | `treepool-conformance` tests `parity`, `build`, `metadata_scale`, `swarm`, `prune`, `latency`. | code change |
| `test (rest)` | macOS | `cargo test --workspace --exclude treepool-core --exclude treepool-conformance` (cli, daemon, demo, git-shim, and any new crate). | code change |
| `swift` | macOS | `scripts/check.sh swift`. No SwiftPM cache: `app/Package.swift` has no external dependencies. | code change |
| `check` | ubuntu | Aggregate. Needs all of the above, runs even if they fail or are skipped. | always |

All jobs run in parallel, so wall-clock is the slowest job instead of the sum of all steps. The test jobs set `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1`.

### Test shards

The shards together cover `cargo test --workspace`; they exist because the test binaries run one after another and `cargo test` was about 13.5 min of the old 14 min `rust` job. The split follows measured per-binary time (core unit tests about 207 s; conformance about 413 s; the rest about 165 s). A guard in `scripts/check.sh` (`check_conformance_shards`) fails the conformance shards if a file in `crates/conformance/tests/` is not listed in exactly one of `CONF1_TESTS` or `CONF2_TESTS`, so a new test file cannot be silently skipped; new crates fall into `rest` automatically.

### Caches

Each Rust job has its own `Swatinem/rust-cache` key (`check-clippy`, `check-test-<group>`). Parallel jobs must not share one key: on `main` the first job to save would win and the others would restore the wrong build profile. PRs restore from main's cache; only `main` saves. The first push to `main` after a key change saves the new caches, so runs before that start cold (about 1 min slower in the earlier single-job measurements).

## The `check` status

`check` is the stable status name for merge tooling. It always reports a result: green only if `changes` succeeded and either every gate succeeded (code change) or every gate was skipped (docs-only change). A failed, cancelled or unexpectedly skipped gate makes it red. Trigger-level `paths-ignore` is deliberately not used, because it would leave docs-only PRs with no `check` status at all.

## What counts as docs-only

A change is docs-only only if every changed path is a Markdown file (`*.md` anywhere) or lives under `docs/` (including images and brand assets such as `docs/brand`). Renames count both the old and the new path. Anything else is code, including changes under `.github/` and `scripts/`. On any doubt (no diff, a failed git command, no known base commit) the change is treated as code and the full checks run.

The base is the first parent of the PR merge commit for pull requests, and the previous tip (`github.event.before`) for pushes to `main`.

## Concurrency and limits

Superseded PR runs are cancelled; runs on `main` are never cancelled. Permissions are `contents: read`. Actions are pinned by commit SHA. Timeouts: `changes` and `check` 5 min, `fmt` 10 min, `clippy`, `test` and `swift` 20 min.

## Measured timings, first layout (PR #77, one `rust` job; superseded by the sharded layout above)

Baseline before the split (measured by the orchestrator): one macOS job running `scripts/check.sh`, about 12.7 min of a 13 to 14 min run, plus 0 to 11 min queue wait.

| Job | Run 1: cold cache | Run 2: warm cache (`shared-key: check`) |
| --- | --- | --- |
| `changes` (ubuntu) | 4 s | 4 s |
| `fmt` (ubuntu) | 15 s | 14 s |
| `swift` (macOS) | 1 min 23 s | 1 min 40 s |
| `rust` (macOS) | 15 min 11 s | 14 min 4 s |
| `check` (ubuntu) | 2 s | 2 s |
| Total wall time, including macOS queue wait | 19 min 31 s | 16 min 27 s |

Inside the warm `rust` job: clippy took about 10 s and `cargo test --workspace` about 13.5 min. The test binaries run one after another, and the largest are `treepool-core` unit tests (207 s) and several conformance and integration binaries (30 to 130 s each). The split moves `swift` (about 1.5 min) off the critical path, but the critical path is now `cargo test`, so wall time is not much below the old single job. Cutting it further needs the test run itself to be sharded or shortened; the first `rust` run after a merge to `main` also has to save the cache under the new key.

Docs-only changes skip `fmt`, `rust` and `swift` and still report `check` green.
