# CI pipeline

One workflow, `.github/workflows/ci.yml`, runs on every pull request to `main` and every push to `main`. `scripts/check.sh` is the single source of truth for what is checked; CI calls its subcommands.

The owner approved the split into the jobs below on 2026-12-06 (the only workflow change covered by that approval). On 2026-12-07 the orchestrator narrowed it to two macOS jobs after a finer split measured worse under runner contention (see the measurements below). Also on 2026-12-07 the owner approved path gating for the two macOS jobs (CI-3): the `swift` job runs only when Swift-relevant paths change and the `rust` job only when Rust-relevant paths change, see "Which gates a change needs" below. Moving the heavy disk-image suites off pull requests is a separate owner decision and is not part of this.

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
| `changes` | ubuntu | Runs `scripts/test-ci-changes.sh`, then classifies the diff with `scripts/ci-changes.sh` into three flags: `code`, `rust`, `swift`. | always |
| `fmt` | ubuntu | `scripts/check.sh fmt` with the toolchain pinned in `rust-toolchain.toml`. | `code` flag (anything but a docs-only change) |
| `rust` | macOS | `scripts/check.sh rust` (clippy, then tests, one shared target directory) with `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1` and `Swatinem/rust-cache` (restore on PRs, save on `main`). | `rust` flag |
| `swift` | macOS | `scripts/check.sh swift`. No SwiftPM cache: `app/Package.swift` has no external dependencies. | `swift` flag |
| `check` | ubuntu | Aggregate. Needs all of the above, runs even if they fail or are skipped. | always |

The jobs run in parallel, so wall-clock is the slowest job (`rust`) instead of the sum. Only two macOS jobs are used on purpose: macOS runners are scarce and shared by every open PR, and each extra macOS job repeats checkout, toolchain install and a dependency build, so a finer split used more macOS minutes and waited longer (measured below). What this layout buys: docs-only changes use no macOS minutes at all, a change that touches only one side uses only that side's macOS job, `cargo fmt` runs on cheap Linux, and a Swift failure shows up on its own without waiting for the Rust tests. It does not make a code PR faster than the old single job by itself; its wall time is about the `cargo test` time, which was about 13.5 min of the old 14 min `rust` job.

The `rust` job uses `shared-key: check` for `Swatinem/rust-cache`, the key the old single job used, so main's existing cache is reused.

## The `check` status

`check` is the stable status name for merge tooling. It always reports a result, and it is strict in both directions: `changes` must have succeeded, and each gate must be `success` when its flag is true and `skipped` when its flag is false (`fmt` follows `code`, `rust` follows `rust`, `swift` follows `swift`). A failed, cancelled or missing gate, a gate that ran although its flag was false, a gate that was skipped although its flag was true, or a flag that is not exactly `true` or `false` makes it red. Trigger-level `paths-ignore` is deliberately not used, because it would leave docs-only PRs with no `check` status at all. `scripts/test-ci-changes.sh` extracts the real `Aggregate results` step from `ci.yml` and runs it against a matrix of results (22 cases), so editing the step cannot silently loosen it; keep the step name and its `run: |` form.

## Which gates a change needs

`scripts/ci-changes.sh <base> <head> <event>` prints `code=`, `rust=` and `swift=` lines (true or false). The `changes` job appends them to `$GITHUB_OUTPUT`; if the script fails or prints anything else, the job writes all three as true.

**Fail closed.** All three are true when: the event is neither `pull_request` nor `push` (a missing or unknown event is a doubt), an argument is missing, the diff or the search fails, no path changed, or any changed path is not in the table below (an unknown top-level directory, `.gitignore`, a new crate, `vfs/`, a docs data file nobody is seen to read). A docs-only change is all false.

**Pushes to `main` (CI-4, owner, 2026-12-07, Gate 1 answer 7).** A push keeps the classification but not the per-job gating: a docs-only push skips every gate (as before CI-3), and any other change runs `fmt`, `rust` and `swift` (the full post-merge check). The per-job gating below applies to pull requests only. This replaces CI-3's "a push always runs everything"; a push with no usable base commit (a new branch, a forced push) is still a doubt and runs everything.

Owner rule (2026-12-07): `swift` runs only when `app/`, `api/` or the daemon (`crates/daemon/`) changes; `rust` runs only when `crates/`, `scripts/` or workflow paths change. The table is that rule after checking, in the source, what each job really reads. Rows marked **beyond the owner's list** add a gate the list alone would miss.

| Changed path | `rust` | `swift` | Why |
| --- | --- | --- | --- |
| `app/**` | | yes | The Swift package and its tests. Nothing in Rust reads `app/`. |
| `crates/daemon/**` | yes | yes | Owner's rule. The Rust workspace tests it; the Swift real-daemon tests build and run it. |
| `crates/core/**` | yes | yes | **Beyond the owner's list**: `crates/daemon/Cargo.toml` has `treepool-core` as a path dependency, so `cargo build -p treepool-daemon` (what the Swift real-daemon test runs) compiles core. |
| `crates/{cli,conformance,demo,git-shim}/**` | yes | | Rust only. None of them is a build dependency of the daemon (`conformance` is only a dev-dependency of `core`, `git-shim` and `demo`, and `cargo build` does not build dev-dependencies). |
| `api/**` | yes | yes | Owner's rule for swift. **Beyond the owner's list** for rust: the Rust tests read `api/golden` (`crates/cli/tests/support/mod.rs`, `crates/daemon/src/stub.rs`, `crates/daemon/src/server/tests.rs`) and `api/schema.json` (`crates/daemon/src/coverage/tests.rs` through `include_str!`, `stub.rs`, `server/repos_tests.rs`). The Swift tests read the same files (`GoldenDecodingTests`, `TestDaemon`, `RepoActionsTests` and others). |
| `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml` | yes | yes | **Beyond the owner's list** for swift: they pin the workspace, the dependency versions and the compiler that the Swift real-daemon test builds the daemon with. |
| `scripts/check.sh` | yes | yes | **Beyond the owner's list** for swift: it is the entry point of both jobs (`check.sh swift` runs `swift build` and `swift test`). |
| `.github/**` (the workflow) | yes | yes | **Beyond the owner's list** for swift: a workflow edit can change either job, so it is judged by the whole pipeline. |
| other `scripts/**` | yes | | Owner's rule. Nothing the jobs run reads them (`alpha-smoke.sh`, `census/` and the classifier are not called by `check.sh`), so this is conservative. |
| Markdown, `docs/brand/**`, `docs/images/**` | | | No gate, unless code reads the file (next section). |
| a docs file that code reads | by reader | by reader | **Beyond the owner's list.** See below. |
| anything else (every other `docs/` file, `vfs/`, new top-level paths) | yes | yes | Unrecognised, so fail closed. |

The real-daemon Swift test (`RealDaemon`, PR #97) is not on `main` yet. Until it merges, `crates/core`, `Cargo.*` and `rust-toolchain.toml` do not strictly need the `swift` job; the rule is written for the test as proposed there. If it does not merge in that form, narrow the rows.

`scripts/test-ci-changes.sh` also keeps the table honest on the real tree: it reads `crates/daemon/Cargo.toml`, follows its `[dependencies]` and `[build-dependencies]` path crates transitively, and requires that a change in each of those crates produces `swift=true`. If the daemon gains a dependency on another crate, the `changes` job fails until `ci-changes.sh` puts that crate in the Swift rule.

## What counts as docs-only

Docs-only is strict. A change is docs-only only if every changed path is

- a Markdown file (`*.md` anywhere), or
- an asset under `docs/brand/` or `docs/images/`,

and none of those files is read by code. **Everything else is code**, including every other file under `docs/` (spike scripts, evidence data, probes) and everything under `.github/` and `scripts/`. Renames and deletions count both the old and the new path. On any doubt (no diff, a failed git command, no known base commit) the change is treated as code and the full checks run.

The base is the first parent of the PR merge commit for pull requests, and the previous tip (`github.event.before`) for pushes to `main` (a push that is not docs-only runs every gate, whatever the diff).

### Files that code reads

A file that a build or test reads must not be able to skip the gates, even if it is Markdown or sits in an asset directory. The gates it needs are those of whoever reads it: a reader in `crates/core` or `crates/daemon` gives `rust` and `swift`, a reader in another `crates/` directory gives `rust`, a reader in `app/` gives `swift`, a reader anywhere else (a script, the workflow) gives both. `scripts/ci-changes.sh` derives this list from the source at the head commit, so it needs no maintenance: it searches the non-`docs/`, non-Markdown files for a string literal that is

- a bare path to a `docs/` file, such as `"../../../docs/spikes/parity.py"` (also when `include_str!(` and the literal are on different lines),
- a relative path to a Markdown file, such as `"../../README.md"`, or
- the `docs/` directory itself, such as `join("docs")`; then every file under `docs/` counts as read.

Today that finds exactly one file: `docs/spikes/parity.py`, which `crates/conformance/tests/parity.rs` compiles in with `include_str!` and checks against its case list (`bundled_cases_are_the_fifteen_of_the_spike_in_order`). Its reader is in `crates/conformance`, so editing or deleting it needs `rust` only (a rename also adds the new, unread docs path, which is unrecognised and so needs both). The audit that produced this (2026-12-07) covered `include_str!`, `include_bytes!` and `include!`, `env!("CARGO_MANIFEST_DIR")` joins, `#filePath`-relative paths in the Swift tests, the app's `Resources` (in-tree copies of the brand PNGs, not links into `docs/`), tracked symlinks (none), and shell scripts and workflows (none parse `docs/`). The other files the tests read (`api/golden`, `api/schema.json`, `crates/conformance/traces/`) are outside `docs/`, so they are code anyway and have their own rows above.

To keep this current: write a compiled-in docs path as a plain string literal so the search can see it, or move the file out of `docs/`. A path assembled at run time from pieces (for example `format!("{}/parity.py", dir)`) is invisible to the search; avoid it for `docs/` files. The search skips `docs/`, Markdown files, and the classifier and its test (they describe these literals and would match themselves); do not put a quoted path to a `docs/` file in any other script or comment unless code really reads it, because that makes the file count as read. `scripts/test-ci-changes.sh` checks the classifier on throwaway repositories, using the real `parity.rs`, and on a copy of the real working tree. Cases: an app-only change (swift only); `crates/daemon` and `crates/core` (both); a rust-only crate; `api/` (both); `scripts/check.sh` (both); another script (rust); a workflow edit (both); `Cargo.lock`, `Cargo.toml`, `rust-toolchain.toml` (both); an unknown top-level directory, file or crate, `.gitignore`, `vfs/` (all both); docs read by a rust-only crate, by core, by the app and by a script; parity.py edited, deleted and renamed; a docs data file; Markdown only; a brand or image asset only; mixed changes; the `join("docs")` case; a push to `main` with a docs-only diff (none), with app-only, rust-only, docs-read-by-code, unrecognised, workflow and mixed diffs (all both, where the same diff as a pull request is gated per job), and with no usable base (both); a missing or unknown event, no diff, bad arguments, an unknown revision, git unavailable, not a repository (all both); and the `check` aggregate matrix. On the real tree a docs-only change (for example only `docs/ci.md`, or only `README.md`) must classify as none; that last check is what catches the classifier matching files of its own. The `changes` job runs it before classifying, and you can run it locally.

## Modeled saving of the gating (CI-3, 2026-12-07)

[modeled from history] The last 40 merged PRs (#56 to #96) were classified by `git diff` of each merge commit against its first parent, with the old rule (docs-only skips everything, any code runs both macOS jobs) and the new one. Per-job times are the measured means of all 44 successful post-#77 runs: `rust` 12.7 min (n=22, 8.2 to 15.8), `swift` 1.4 min (n=23, 0.75 to 2.1), from the `started_at` and `completed_at` of each job. One run per PR on its final diff (reruns and cancelled runs not counted).

| | `rust` runs | `swift` runs | macOS jobs | macOS job-minutes |
| --- | --- | --- | --- | --- |
| No gating (before #77), 40 PRs | 40 | 40 | 80 | 564 |
| Current rule (docs-only skips), 40 PRs | 36 | 36 | 72 | 508 |
| New rule, PR runs | 33 | 31 | 64 | 462 |

The 40 PRs sort into: 4 docs-only (no macOS job), 5 rust only, 3 swift only, 28 both. Against the current rule the PR runs save 8 of 72 macOS jobs (11%) and 45 of 508 job-minutes (9%): three swift-only PRs skip `rust` (38 min) and five PRs skip the 1.4 min `swift` job. Against no gating the saving is 20% of jobs and 18% of minutes. The saving is small because `swift` is cheap and 28 of 40 PRs touch `crates/core`, `crates/daemon`, `api/`, a Cargo file or the workflow, so they need both jobs.

**The push rule (CI-4).** CI-3 first ran everything on every push to `main`. The current rule skips docs-only pushes, so the 4 docs-only merges in the sample would each have added one full run (+56 min), and the combined saving was about 1% *more* minutes (1,015 against 1,026). CI-4 keeps the docs-only skip on push and runs both jobs for any code push, so those 4 pushes are avoided again. [modeled] One push run per merged PR: 36 code pushes at 14.1 min is 508 job-minutes, and the 4 docs-only pushes are 0.

| Pushes plus PR runs, 40 PRs | macOS job-minutes | against the current rule (1,015) |
| --- | --- | --- |
| Current rule (docs-only skip, both jobs otherwise) | 1,015 | |
| CI-3 (every push runs both jobs) | 1,026 | 1% more |
| CI-4 (docs-only push skipped, code push both jobs) | 970 | 4% fewer (45 min, all from the PR runs) |

CI-4 against CI-3 saves 56 job-minutes (5.5%): 4 docs-only pushes of 14.1 min each, 8 macOS jobs. Against no gating at all (1,128) the combined figure is 14% fewer. Gating pushes per job as well would save about 9% in total, but main keeps the full check by owner decision.

Sensitivity, not implemented: most "both" results outside the code paths come from `docs/` data files (evidence data, spike scripts) and `vfs/`, which the strict rule treats as unrecognised. If unread `docs/` files and `vfs/` carried no gate, 6 more PRs would skip macOS entirely, and the PR-run saving against the current rule would be 40% of jobs and 28% of minutes (142 of 508). That needs the owner's call, because a docs file can be read through a path built at run time, which the search cannot see.

Not modeled: once PR #97 lands, the `swift` job also builds the daemon with cargo, so it will be longer than 1.4 min and the `swift` gate will be worth more.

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
