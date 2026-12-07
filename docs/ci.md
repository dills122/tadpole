# CI pipeline

One workflow, `.github/workflows/ci.yml`, runs on every pull request to `main` and every push to `main`. `scripts/check.sh` is the single source of truth for what is checked; CI calls its subcommands.

The owner approved the split into the jobs below on 2026-12-06 (the only workflow change covered by that approval). On 2026-12-07 the orchestrator narrowed it to two macOS jobs after a finer split measured worse under runner contention (see the measurements below).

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
| `changes` | ubuntu | Runs `scripts/test-ci-changes.sh`, then classifies the diff with `scripts/ci-changes.sh`: `docs-only` or `code`. | always |
| `fmt` | ubuntu | `scripts/check.sh fmt` with the toolchain pinned in `rust-toolchain.toml`. | code change |
| `rust` | macOS | `scripts/check.sh rust` (clippy, then tests, one shared target directory) with `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1` and `Swatinem/rust-cache` (restore on PRs, save on `main`). | code change |
| `swift` | macOS | `scripts/check.sh swift`. No SwiftPM cache: `app/Package.swift` has no external dependencies. | code change |
| `check` | ubuntu | Aggregate. Needs all of the above, runs even if they fail or are skipped. | always |

The jobs run in parallel, so wall-clock is the slowest job (`rust`) instead of the sum. Only two macOS jobs are used on purpose: macOS runners are scarce and shared by every open PR, and each extra macOS job repeats checkout, toolchain install and a dependency build, so a finer split used more macOS minutes and waited longer (measured below). What this layout buys: docs-only changes use no macOS minutes at all, `cargo fmt` runs on cheap Linux, and a Swift failure shows up on its own without waiting for the Rust tests. It does not make a code PR faster than the old single job by itself; its wall time is about the `cargo test` time, which was about 13.5 min of the old 14 min `rust` job.

The `rust` job uses `shared-key: check` for `Swatinem/rust-cache`, the key the old single job used, so main's existing cache is reused.

## The `check` status

`check` is the stable status name for merge tooling. It always reports a result: green only if `changes` succeeded and either every gate succeeded (code change) or every gate was skipped (docs-only change). A failed, cancelled or unexpectedly skipped gate makes it red. Trigger-level `paths-ignore` is deliberately not used, because it would leave docs-only PRs with no `check` status at all.

## What counts as docs-only

Docs-only is strict. A change is docs-only only if every changed path is

- a Markdown file (`*.md` anywhere), or
- an asset under `docs/brand/` or `docs/images/`,

and none of those files is read by code. **Everything else is code**, including every other file under `docs/` (spike scripts, evidence data, probes) and everything under `.github/` and `scripts/`. Renames and deletions count both the old and the new path. On any doubt (no diff, a failed git command, no known base commit) the change is treated as code and the full checks run.

The base is the first parent of the PR merge commit for pull requests, and the previous tip (`github.event.before`) for pushes to `main`.

### Files that code reads

A file that a build or test reads must not be able to skip the gates, even if it is Markdown or sits in an asset directory. `scripts/ci-changes.sh` derives this list from the source at the head commit, so it needs no maintenance: it searches the non-`docs/`, non-Markdown files for a string literal that is

- a bare path to a `docs/` file, such as `"../../../docs/spikes/parity.py"` (also when `include_str!(` and the literal are on different lines),
- a relative path to a Markdown file, such as `"../../README.md"`, or
- the `docs/` directory itself, such as `join("docs")`; then every file under `docs/` counts as read.

Today that finds exactly one file: `docs/spikes/parity.py`, which `crates/conformance/tests/parity.rs` compiles in with `include_str!` and checks against its case list (`bundled_cases_are_the_fifteen_of_the_spike_in_order`). Editing, deleting or renaming it is a code change. The audit that produced this (2026-12-07) covered `include_str!`, `include_bytes!` and `include!`, `env!("CARGO_MANIFEST_DIR")` joins, `#filePath`-relative paths in the Swift tests, the app's `Resources` (in-tree copies of the brand PNGs, not links into `docs/`), tracked symlinks (none), and shell scripts and workflows (none parse `docs/`). The other files the tests read (`api/golden`, `api/schema.json`, `crates/conformance/traces/`) are outside `docs/`, so they are code anyway.

To keep this current: write a compiled-in docs path as a plain string literal so the search can see it, or move the file out of `docs/`. A path assembled at run time from pieces (for example `format!("{}/parity.py", dir)`) is invisible to the search; avoid it for `docs/` files. The search skips `docs/`, Markdown files, and the classifier and its test (they describe these literals and would match themselves); do not put a quoted path to a `docs/` file in any other script or comment unless code really reads it, because that makes the file count as read. `scripts/test-ci-changes.sh` checks the classifier (parity.py edited, deleted and renamed; a docs file read through a multi-line include; `README.md` read through a relative include; a docs data file; Markdown only; a brand or image asset only; mixed changes; the `join("docs")` case; no diff; bad arguments) on throwaway repositories, using the real `parity.rs`, and on a copy of the real working tree, where a docs-only change (for example only `docs/ci.md`, or only `README.md`) must classify as docs-only; that last check is what catches the classifier matching files of its own. The `changes` job runs it before classifying, and you can run it locally.

## Concurrency and limits

Superseded PR runs are cancelled; runs on `main` are never cancelled. Permissions are `contents: read`. Actions are pinned by commit SHA. Timeouts: `changes` and `check` 5 min, `fmt` 10 min, `rust` and `swift` 20 min.

## Measured timings, sharded layout (PR #77, run 47757433532, 2026-12-07 UTC; tried and superseded)

Baseline before any change (measured by the orchestrator): one macOS job running `scripts/check.sh`, about 12.7 min of a 13 to 14 min run, plus 0 to 11 min queue wait. Caches were cold for every job in this run (new cache keys, saved only on `main`).

| Job | Runner | Job time | Waited for a runner |
| --- | --- | --- | --- |
| `changes` | ubuntu | 6 s | 3 s |
| `fmt` | ubuntu | 12 s | 2 s |
| `swift` | macOS | 1 min 18 s | 1 min 46 s |
| `clippy` | macOS | 58 s | 13 min 22 s |
| `test (conformance-2)` | macOS | 2 min 1 s | 2 s |
| `test (conformance-1)` | macOS | 2 min 49 s | 3 min 7 s |
| `test (rest)` | macOS | 4 min 49 s | 4 min 6 s |
| `test (core)` | macOS | 5 min 11 s | 8 min 8 s |
| `check` | ubuntu | 2 s | 3 s |
| Total wall time | | 14 min 35 s | |

Longest single job: 5 min 11 s. Total macOS job time: about 17.1 min, against about 12.7 min for the single job, because each job repeats checkout, toolchain install and a cold dependency build. No tests were lost: the four shards ran 31 test binaries with 854 passed and 21 ignored, against 30 binaries, 828 passed and 21 ignored for the old single job (the difference is the new `alpha_e2e` binary and tests added on `main` since).

What this showed: the jobs were short, but wall time was set by waiting for macOS runners, not by running. In this run never more than two macOS jobs ran at once, and some jobs waited 8 to 13 min for a runner (other runs and PRs share the same pool). On an idle pool the wall time would be close to the longest job plus setup (about 6 to 7 min); on this run it was 14 min 35 s, about the same as before. One run is one sample. If runner contention stays like this, fewer, larger macOS jobs (for example two balanced test jobs) would wait less and use fewer macOS minutes.

## Measured timings, two-macOS-job layout (PR #77, runs 47746520214 and 47748963532; the layout in use)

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
