# Gate 0 · Contracts frozen

Date: 2026-12-05. Plan: [backlog item 0.7](../superpowers/plans/2026-12-05-treepool-mvp-backlog.md#07-gate-0-review). Owner decisions below are recorded from [S59]. Evidence is a local run recorded here.

## Result

Gate 0 passed. The owner approved all nine review questions as recommended [S59]. The trait, domain types and RPC schema are frozen at the commit below. Track 1 (clone backend) and Track V (VFS) may start.

## Frozen commit

`1feaec7aae92fc9316fe323750843b5fa3600c75` (`feat(api): settings.get takes optional repo_id (0.3) (#12)`).

Frozen files at that commit:

- `crates/core/src/backend.rs`
- `crates/core/src/types.rs`
- `api/schema.json`
- `api/golden/*`

After this gate a change to any of these is a change request to the owner of item 0.2 (trait and types) or 0.3 (schema and golden files), not an edit. See [worker rules](../superpowers/plans/2026-12-05-treepool-mvp-backlog.md#worker-rules).

## Evidence

`scripts/check.sh` run on a fresh checkout of the exact frozen commit. Counts below come from that run's output, not from earlier reports.

Setup:

| Item | Value |
|---|---|
| Checkout | `git clone --no-hardlinks` of the repository into a new temp directory, then `git checkout 1feaec7aae92fc9316fe323750843b5fa3600c75`. `git rev-parse HEAD` printed the full SHA and `git status --short` was empty before the run |
| Host | macOS 26.6.2, arm64, APFS root volume |
| Toolchain | rustc 1.97.1 and cargo 1.97.1 (pinned by `rust-toolchain.toml`), Apple Swift 6.3.3 |
| Build state | cold: new clone, empty `target/` and `.build/` |
| Runs | one |

Result: `check.sh OK`, exit status 0. Wall time 1 min 10.7 s for the whole script. Steps `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `swift build` and `swift test` all passed.

Rust tests by crate (a crate with two binaries lists each target):

| Crate | Test target | Passed | Failed | Ignored |
|---|---|---|---|---|
| `treepool-cli` | `treepool` binary | 1 | 0 | 0 |
| `treepool-conformance` | library | 31 | 0 | 1 |
| `treepool-core` | library | 20 | 0 | 0 |
| `treepool-daemon` | `treepool-stub` binary | 17 | 0 | 0 |
| `treepool-daemon` | `treepoold` binary | 1 | 0 | 0 |
| `treepool-git-shim` | `git` binary | 1 | 0 | 0 |
| Doc-tests | `treepool_conformance`, `treepool_core` | 0 | 0 | 0 |
| **Rust total** | | **71** | **0** | **1** |

The one ignored test is `fixtures::tests::large_assets_standard_scale_matches_the_spike_shape`. It writes about 160 MiB and runs only with `--ignored`. It was not run for this gate.

Swift tests (`app/`, `swift test`): 8 XCTest cases in `GoldenDecodingTests` passed, 0 failures. The Swift Testing run reported 0 tests in 0 suites.

Conformance crate time: the library tests took 28.68 s in this run, the slowest target by far. See the runner notes below.

## Owner decisions

All approved as recommended [S59]. They are owner decisions, not proposals.

Trait and types:

1. **Q1 · `Capability`.** Accept `Capability { volume, support }`. Item 1.1 keeps its internal `{ apfs, clone_ok, volume_id }` and maps it onto this type.
2. **Q2 · Enums.** Keep the enums exhaustive.
3. **Q3 · Variant names and conflicts.** Accept the variant names. `BackendError::Conflict` documents that both copies are preserved and the newer is kept.
4. **Q4 · Handles.** Accept `ViewHandle { backend, repo, path }` without a view id. Accept `Expectation { size, mtime_ns, ctime_ns }` without a hash.
5. **Q5 · Contract module.** `backend_contract` stays always compiled, not behind a test-only feature.
6. **Q6 · Contract options.** `backend_contract` takes `ContractOptions`. Real backends must run it with `ContractOptions::real_backend()` (`expect_candidates` true), so zero reshare candidates fails the contract instead of skipping the stale-expectation check (PR #11).

RPC:

7. **RPC Q1.** Keep the per-request `treepool` version member.
8. **RPC Q2.** `repo_override` stays inside `settings.set`. The 15 methods are unchanged.
9. **RPC Q3.** `settings.get` takes an optional `repo_id` and returns `effective`, `app_default` and `repo_override` (PR #12).

For owner awareness, an orchestrator call inside RPC Q3: `merge_target` has no app-wide default, so its `app_default` is `null` and its `effective` value is the detected target. The owner approved the question as recommended [S59]. This detail was decided by the orchestrator while applying it and is listed here so the owner can overturn it.

## Decision on measuring shared bytes (new item 0.8)

Recorded 2026-12-05 [S59]. The oracle's `physical allocation` field (item 0.5) and `ViewReport.shared_bytes` need a measurement that does not depend on production code. New backlog item **0.8** supplies it:

- Measure physical extents through `F_LOG2PHYS_EXT`. A file whose extents cannot be mapped is classified `Unmeasurable`, never guessed.
- Ground truth is the free-space delta on an isolated `hdiutil` APFS volume.
- `st_blocks` is used only as a labelled allocated-unshared upper bound.
- The oracle measurement stays independent of the production space accounting in item 4.1, so one cannot confirm the other by sharing its mistakes.
- 0.8 owns `crates/conformance/src/physical.rs`, depends on 0.5, must land before 1.7 and 1.8, and is used by item 1.5's `inspect` test.

The earlier text of item 0.5 (physical allocation captured by the oracle) is kept. Item 0.8 refines how that number is obtained.

## Runner notes

Recorded 2026-12-05 [S59]. They change no frozen file.

- **Shim arm option.** A shim arm option is added to the scenario runner as a runner change request when item 1.6 starts.
- **S2 idle-disk return.** The S2 step that checks disk returning after idle belongs to items 1.7 and 1.8, not to 0.6. The S2 trace shipped by item 0.6 has no idle-disk step.
- **`CreateRequest.repo` resolution.** An injected `RepoResolver` (repo id to common dir) is given to the clone backend at construction. The conformance runner supplies a resolver that treats the id as a path. The trait is unchanged.
- **Conformance time.** About 30 s accepted. Measured above: 28.68 s for the conformance library tests. Revisit if it passes 2 min.

## Known limits

- Nothing exercises the trait with a real backend until item 1.5. `backend_contract` is called only from tests inside `crates/core/src/backend.rs`, against `MockBackend` and its fault-injecting variants, so Q6 is untested against real data until then.
- `hdiutil` on CI is unverified until item 0.8 reports. If a hosted runner cannot create an isolated APFS image, 0.8 records that and the free-space ground truth runs locally only.
- The evidence is one cold run on one machine. Counts are deterministic. Times are one observation and carry no range.
- The ignored 160 MiB fixture test was not run.

## Next

Phase 1 and Track V start per the [backlog](../superpowers/plans/2026-12-05-treepool-mvp-backlog.md). Item 0.8 lands before 1.7 and 1.8. Gate results for later gates go in `gate-1.md`, `gate-2.md` and `gate-5.md` per [README.md](README.md).
