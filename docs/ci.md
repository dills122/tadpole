# CI pipeline

One workflow, `.github/workflows/ci.yml`, runs on every pull request to `main` and every push to `main`. `scripts/check.sh` is the single source of truth for what is checked; CI calls its subcommands.

The owner approved the split into the jobs below on 2026-12-06 (the only workflow change covered by that approval).

## Local entry point

| Command | Runs |
| --- | --- |
| `scripts/check.sh` or `scripts/check.sh all` | `fmt`, then `rust`, then `swift` (unchanged for developers) |
| `scripts/check.sh fmt` | `cargo fmt --check` |
| `scripts/check.sh rust` | `cargo clippy --workspace --all-targets -- -D warnings`, then `cargo test --workspace` |
| `scripts/check.sh swift` | `swift build`, then `swift test` in `app/` |

## Jobs

| Job | Runner | Does | Runs when |
| --- | --- | --- | --- |
| `changes` | ubuntu | Classifies the diff with `scripts/ci-changes.sh`: `docs-only` or `code`. | always |
| `fmt` | ubuntu | `scripts/check.sh fmt` with the toolchain pinned in `rust-toolchain.toml`. | code change |
| `rust` | macOS | `scripts/check.sh rust` with `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1` and `Swatinem/rust-cache` (restore on PRs, save on `main`). | code change |
| `swift` | macOS | `scripts/check.sh swift`. No SwiftPM cache: `app/Package.swift` has no external dependencies. | code change |
| `check` | ubuntu | Aggregate. Needs all of the above, runs even if they fail or are skipped. | always |

`fmt`, `rust` and `swift` run in parallel, so wall-clock is the slowest macOS job instead of the sum of all steps.

## The `check` status

`check` is the stable status name for merge tooling. It always reports a result: green only if `changes` succeeded and either every gate succeeded (code change) or every gate was skipped (docs-only change). A failed, cancelled or unexpectedly skipped gate makes it red. Trigger-level `paths-ignore` is deliberately not used, because it would leave docs-only PRs with no `check` status at all.

## What counts as docs-only

A change is docs-only only if every changed path is a Markdown file (`*.md` anywhere) or lives under `docs/` (including images and brand assets such as `docs/brand`). Renames count both the old and the new path. Anything else is code, including changes under `.github/` and `scripts/`. On any doubt (no diff, a failed git command, no known base commit) the change is treated as code and the full checks run.

The base is the first parent of the PR merge commit for pull requests, and the previous tip (`github.event.before`) for pushes to `main`.

## Concurrency and limits

Superseded PR runs are cancelled; runs on `main` are never cancelled. Permissions are `contents: read`. Actions are pinned by commit SHA. Timeouts: `changes` and `check` 5 min, `fmt` 10 min, `rust` and `swift` 20 min.

## Measured timings (PR #77, 2026-12-06 and 2026-12-07 UTC)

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
