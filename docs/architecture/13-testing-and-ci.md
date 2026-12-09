# 13 · Testing and CI

**In plain words.** The main way Tadpole is tested is to do the same thing twice: once with plain Git and once with Tadpole, on a throwaway repository, and compare everything Git can see (file bytes, modes, the index, status, diffs, branch). Plain Git is the referee, so any difference is a bug or a deliberately accepted miss. On top of that sit "kill it at every step" recovery tests, golden-file tests that pin the app and the daemon to one contract, and a CI that runs the cheap checks on every pull request and the heavy macOS suites on `main` and nightly. One script, `scripts/check.sh`, is the single entry point both locally and in CI.

## Purpose

State how correctness is established (the oracle method), what kinds of tests exist and where, how they are tiered, and how a change gets from a worker's branch to `main`.

## Where the code lives

- `crates/conformance/` (package `tadpole-conformance`): `src/fixtures/` (seeded disposable repositories: `kinds.rs`, `git.rs`, `rng.rs`, `scratch.rs`), `src/oracle.rs` (`snapshot`), `src/runner.rs` (`run_trace`, `Trace`), `src/parity.rs` (`ParityCase`, `run_parity`), `src/swarm.rs` (many worktrees, many threads), `src/clone_arm.rs` (`CloneArm`), `src/physical.rs` (`physical_extents`, `cohort`, `IsolatedVolume`). Data: `traces/*.toml`, `traces/parity/*.toml` (25 files), `traces/swarm/s03..s05.toml`, `traces/build/`. Integration suites in `crates/conformance/tests/` (25 files).
- Crate-local tests: `#[cfg(test)]` modules and `tests/` folders in each crate (`crates/git-shim/tests/`, `crates/cli/tests/`, `crates/core/tests/`, `crates/demo/tests/`; the daemon keeps tests beside modules, for example `server/tests.rs`, `reconcile/tests.rs`).
- Swift: `app/Tests/` (11 test targets).
- Contract files read by both sides: `api/schema.json`, `api/golden/*.json`.
- Entry point and CI: `scripts/check.sh`, `scripts/ci-tiers.txt`, `scripts/ci-changes.sh`, `scripts/ci-retry-decision.sh`, `scripts/test-ci-*.sh`, `.github/workflows/ci.yml` and `ci-retry.yml`. Long-form: [CI guide](../ci.md), [test profile](../ci-test-profile.md), [spike rules](../spikes/README.md), [swarm charter](../swarm-charter.md).

## Technology and patterns

- **Plain Git as the oracle.** `runner::run_trace` builds the same fixture twice, makes one worktree with plain Git and one through the backend under test (`CloneArm`, which falls back to plain Git on a delegation exactly as a launcher would, and records the typed outcome so a delegation can never pass for sharing), applies every step of a TOML trace to both and, after each step, compares `oracle::snapshot` of the two worktrees plus the Git exit code and output. Compared: bytes (as FNV-1a fingerprints, never contents), modes, index, staged and unstaged diffs, status, branch, head. **Not** compared: physical allocation (a sharing backend is meant to differ there). The first difference stops the run. Both arms use a fixed identity and clock so equal commits have equal ids.
- **Parity cases.** `parity.rs` runs the 15 cases of the research spike (`docs/spikes/parity.py`, compiled in and checked against its case list) plus later cases as data in `traces/parity/`: staged and unstaged edits in the source, ignored files, `assume-unchanged`, attributes, hooks (including failing hooks and a relative `core.hooksPath`), xattrs, a build output, `--no-checkout`, `-B`, a typed start point, an occupied target, five creations at once, early writers, case and normalization collisions, submodules, filters, CRLF, bookkeeping of reflog and tracking. Any new behaviour that touches what Git would write adds a case.
- **Disposable only.** Every fixture lives in a `ScratchDir` removed on drop, or on an isolated `hdiutil` APFS disk image (`IsolatedVolume`) when free-space deltas must be compared; orphaned images are swept by a marker naming a dead process. No test touches the real home, global Git config or the owner's repositories (rule: [spike rules](../spikes/README.md)). CI sets `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1`, a harness-only variable that keeps its old name, so a missing image volume fails instead of skipping.
- **No file contents in reports.** Reports carry labels, field names, exit codes, byte counts and error text only.
- **Kill matrix.** Recovery tests give the creating process a Git "program" that is a tiny script counting its calls and sending `SIGKILL` to its parent on call N, for every N until creation completes (`clone/recovery.rs`, `daemon/src/recovery.rs`), for both publication modes, then restart (twice) and compare with the oracle. Deps tests use in-process `Points` for the same effect.
- **Fault injection through traits.** `FsOps` (full disk, a writer that wins a race), `IdleCheck`, `Host` for `launchctl`, `LaunchAgentRegistrar`, `LoginItemControl`, fake `Sleeper`, free-space function; tests never touch the real machine and guard tests fail if one names a real implementation.
- **Golden contract tests.** The daemon's tests validate its replies against `api/schema.json` (with `jsonschema`) and pin the method and error tables to `x-methods` and `x-errors`; `tadpole-stub` serves every method from `api/golden/`; the CLI tests run against it; the Swift tests decode the same files with the real models (`GoldenDecodingTests`) and talk to a golden-serving `TestDaemon` and to the real daemon in `RealDaemonTests`. A change under `api/` therefore runs both the Rust and the Swift jobs.
- **Source guards.** Tests that read the source: no `print!` or `exit` in the deps hook; no write or re-share call in `adopt.rs`; no Git write except the two lock commands in `collect.rs`; no test constructs the real login-item or launch-agent type; the BRAND-R1 grep test (`crates/conformance/tests/naming.rs`) fails if any tracked line carries the old product name outside an allow-list or without a `legacy-name:` tag (this is why those tags appear in these docs).
- **Offscreen render tests** for SwiftUI (piece 10), layout and "not blank" checks, no screenshot comparison.
- **Evidence labels.** Measurement suites (`g1*_space`, `latency`, `metadata_scale`, `s2_idle_disk`, `corpus_census`, `build`, `prune`, `indexer`, `swarm`) write raw data that the gate documents cite as **[measured]**; numbers that are arithmetic on those are **[modeled]**.

## Test tiers

`scripts/ci-tiers.txt` maps every test target to a tier (`target <package> <selector> <default-tier>` plus per-test `override` lines, 221 lines at the time of writing); `scripts/check.sh tiers` proves every test runs in exactly one tier and every override still names a test. A test not in the table runs in `fast` (the safe direction, `scripts/check.sh`). Not every measurement file is placed: `g1c_space`, `g1d_space` and the `g1e_*` files have no `target` line, so their non-ignored tests run in `fast` on every pull request that runs the Rust tests.

| Tier | Contents | Runs on |
|---|---|---|
| `fast` | CLI, daemon, shim unit tests, core unit tests (Git wrappers, classification, idle, eligibility, primitive, probe, space), fixtures and oracle helpers | every pull request that changes code, when macOS jobs run |
| `clone` | clone-path correctness: `parity`, `hooks_path`, `alpha_e2e`, shim suites (`clone_create`, `shim`, `signals`, `conformance`), slow kill-at-every-step and disk-image tests in `clone::backend` and `clone::reshare` | a pull request that touches `crates/core/src/clone/`, `crates/core/src/git/`, `crates/git-shim/` or `crates/conformance/` (and the frozen `backend.rs`, `types.rs`), and every push to `main` and nightly |
| `extended` | measurement harnesses and evidence-only suites (`g1_space`, `g1b_space`, `latency`, `metadata_scale`, `s2_idle_disk`, `indexer`, `build`, `prune`, `corpus_census`, `swarm`, the demo's end-to-end tests) | pushes to `main` and nightly only, never on a PR |

`#[ignore]`d hand-run measurements stay ignored in every tier. Plain `cargo test --workspace` runs everything.

## `scripts/check.sh`

`all` (default: fmt, rust with every tier, swift), `fast` (the gate a PR gets: fmt, clippy, build of every target, the fast tier, swift), `slow` (clone and extended only), `fmt`, `rust [tier...]`, `swift` (`swift build` then `swift test` in `app/`), `tiers`, `pick-tiers <base> <head>` (prints `fast` or `fast clone`, fails closed to `fast clone`). Hard timeouts are the job's `timeout-minutes`. Toolchain: Rust 1.97.1 from `rust-toolchain.toml` (`rustfmt`, `clippy`).

## CI jobs

| Job | Runner | What |
|---|---|---|
| `changes` | ubuntu | runs the three self-tests (`test-ci-changes.sh`, `test-ci-tiers.sh`, `test-ci-retry.sh`), decides the `mac` output and the three flags `code`, `rust`, `swift`, and the tiers |
| `fmt` | ubuntu | `scripts/check.sh fmt`, when `code` changed |
| `rust` | macOS | `scripts/check.sh rust <tiers>`, 45 min timeout, only when `mac` is true |
| `swift` | macOS | `scripts/check.sh swift`, 30 min timeout, only when `mac` is true and `swift` changed (`app/`, `api/` or the daemon) |
| `check` | ubuntu | the stable required status: aggregates the others, always runs; a docs-only change gets a green `check` with no gate run |

Triggers: pull request to `main` (opened, synchronize, reopened, labeled), push to `main`, nightly at 06:17 UTC, and manual dispatch. **A pull request runs only the cheap ubuntu jobs** because GitHub's free macOS pool starves; the macOS jobs run on a push to `main`, the nightly, a manual run, and a pull request that carries the `run-mac` label. A separate workflow, **CI retry**, reruns failed jobs once, on `main` only, and only when the failed jobs are macOS jobs that were cancelled before starting a single step (runner starvation); a job that started and failed is never retried. Concurrency cancels superseded PR runs.

## From branch to `main` (swarm merge flow)

```mermaid
flowchart LR
  w["Worker on ao/... branch<br/>local scripts/check.sh fast"] --> pr["Open one PR to main"]
  pr --> cheap["CI: changes, fmt, check<br/>cheap ubuntu jobs"]
  cheap --> rev["Native review of the exact head"]
  rev -- "findings" --> fix["Worker pushes fixes to the same branch"]
  fix --> rev
  rev -- "approved" --> gate{"Orchestrator merge rule:<br/>approved head, CI green,<br/>only owned paths,<br/>no frozen file touched,<br/>not paused by a gate"}
  gate -- "all hold" --> merge["Orchestrator merges"]
  gate -- "no" --> stop["stop and report"]
  merge --> main["Push to main:<br/>all gates and all test tiers on macOS"]
  main -- "red" --> mend["self-mend rule: small obvious break fixed by a worker PR,<br/>otherwise stop and ask"]
  nightly["Nightly: every gate and tier"] --> main
```

Rules in force ([swarm charter](../swarm-charter.md), section 4 and 6): workers never merge; the orchestrator merges only when the native review approved the exact head, CI is green, the diff touches only the item's owned paths and no frozen file; red CI on `main` pauses new feature merges; two review rejections on one item stop the swarm. Gates (Gate 1, Gate 2 parked, Gate 5) pause and report to the owner; merging never authorizes the next gate.

## Failure behaviour

- A flaky test is reported and re-run, not patched around; known flakes are listed in `docs/gates/evidence/flakes.md`.
- A missing image volume in CI fails (isolation required) instead of skipping.
- A macOS job starved by the runner pool is retried once on `main`; on a PR it is simply not run.
- Any lost-write or safety test failing on a candidate branch or `main` is a swarm hard stop.

## Not built yet

- No Linux build or test of the workspace (macOS and APFS only; whether it compiles on Linux is [unverified], [CI guide](../ci.md)).
- No power-loss test: `F_FULLFSYNC` durability is [unverified] ([piece 04](04-clone-engine-and-journal.md)).
- No screenshot comparison for the app; the look is checked by hand.
- The privileged real-snapshot test (E7) runs after the alpha (owner decision of 2026-12-08); a pinned-file stand-in is accepted until then.
- Real-workflow pilot and the scale ladder are outside "done" per the charter.
