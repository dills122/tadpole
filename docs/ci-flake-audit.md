# CI flake audit: tests that touch the environment (#459)

2026-12-09 · worker session 230 · [#459](https://github.com/dills122/tadpole/issues/459), [#457](https://github.com/dills122/tadpole/issues/457). Source tree: `main` at `4c4085f9`.

**How this was made.** [measured] the six #457 failures and the two flaky-run causes, from `gh run view --log-failed` of runs 48237823348, 48241783550, 48242279760, 48242543152, 48244088054 and 48249203384. [inferred] everything else: a `git ls-files` + `grep` inventory of every Rust and Swift file that names `hdiutil` or `IsolatedVolume`, sleeps, sockets, `launchctl`, `HOME`, clocks and load averages, with the matching lines read for the groups below. **Not every test body was read.** A group marked "not read" is classified from its imports and the lines the grep found; a file with no match is not listed and is [unverified] to be free of environment use. The count of grep hits per file is in the commands at the end.

**Classes.** *Deterministic*: the result is a function of the code and the test's own fixtures. *Environment*: the result depends on something the runner owns (a disk image, a mount, a service, a socket path, the scheduler's CPU split). *Timing*: the result depends on how long something took, or on a fixed sleep being long enough.

**Actions.** *Fixed* (the cause is gone, with a test), *Moved* (to the `measure` lane, [ci.md](ci.md#the-measure-lane-2026-12-09-459): nightly and manual only, nothing deleted), *Leave* (reason given), *Follow-up* (listed at the end, not done here).

## A. The failures seen on `main` (all 26 red runs of 2026-12-09)

| Test | Class | Cause | Action |
|---|---|---|---|
| `naming` tests (17 of 26 red runs) | Environment (build layout) | `strings -a` lines starting with `/` were dropped, so the result changed with the build's layout | Fixed in #456 (not part of this work) |
| `physical::tests::isolated_volume_is_mounted_and_detached_on_drop`, `reconcile::tests::a_worktree_on_an_unmounted_volume_is_unknown_and_nothing_is_pruned_or_dropped` | Environment | **Found:** `eject_confirmed` made one plain and one forced `hdiutil detach <device>` back to back with no pause, while the unmount side waited 20 s. A device still busy a moment after the unmount failed the release (`couldn't eject "disk7" - Resource busy`) | **Fixed** in #460: a budgeted retry on an injectable clock; the safety rule (nothing deleted until `hdiutil info` no longer lists the image) is unchanged and tested |
| `reconcile::tests::detaching_a_volume_that_is_already_gone_is_done_not_an_error`, `physical::tests::a_real_attached_image_is_ejected_and_its_directory_deleted` | Environment | **Found:** the tests ran a raw `hdiutil create` and `attach`: no retry on "Resource busy" and not inside the one-create-at-a-time lock that `IsolatedVolume::create` has | **Fixed** in #460: shared `physical::create_and_attach_image` / `attach_image`; `prune.rs` had the same helper and uses them |
| `snapshots::with_no_holder_the_freed_claim_is_confirmed` | Environment | Free space rose 7 MiB more than predicted; passes alone 4 of 4 here. Cause **not found** | **Moved** to `measure` in #464 (with its sibling `a_clone_held_outside_the_scan_makes_the_freed_claim_false_until_it_is_released`); not loosened |
| `indexer::unit::the_sampler_sees_a_cpu_burner_and_cuts_windows` | Timing (CPU speed) | A fixed 60,000-iteration shell loop cost about 60 ms of CPU on a fast runner; the test asserts more than 100 | **Fixed** in #461: the burner runs until the sampler has taken three more samples |
| `trust::tests::without_an_app_no_tool_is_run`, `cli/tests/trust.rs` `every_field_is_there_and_no_repository_path_leaks_by_default` and `json_has_a_stable_documented_shape` | Environment (the host) | The app lookup read the real `/Applications/Tadpole.app`; all three fail on a Mac that has the app installed (the two integration tests failed on this worker's Mac [measured]; the unit test was reported by worker 231 while fixing #463) | **Fixed** in #467: `trust::Env::system_apps_dir`, set by `TADPOLE_SYSTEM_APPS_DIR` (harness-only) and pointed at an empty temp dir by the CLI test harness |
| Docs text tripping the strict naming test (twice) | Deterministic (a rule, a bad edit) | Not a flake: the test did its job | Leave |

## B. Real volumes and mounts (`hdiutil`, `IsolatedVolume`)

CI sets `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1`, so a volume that cannot be made is a failure, not a skip. That is deliberate (a skipped safety test proves nothing) and stays.

| Files | What they do | Class | Action |
|---|---|---|---|
| `conformance/src/physical.rs` (the `IsolatedVolume` and its tests) | Real create, attach, detach, eject; fake `hdiutil` and a virtual clock for every failure path | Environment for the 6 real-image tests, deterministic for the rest (virtual clock, fake tool) | Fixed (A). The retry loops are tested on the virtual clock, not by waiting |
| `daemon/src/reconcile/tests.rs`, `conformance/tests/prune.rs` | Real volume that is detached and attached on purpose (offline volume must never prune a worktree) | Environment | Fixed (A): they use the shared helpers. **Not moved:** they guard removal and recovery behaviour |
| `core/src/clone/backend/tests.rs`, `core/src/space/inventory.rs`, `space/measure.rs`, `conformance/tests/parity.rs`, `g1*_space.rs`, `g1e_*.rs`, `deps_seed.rs`, `swarm.rs`, `build.rs`, `metadata_scale.rs`, `corpus_census.rs`, `latency.rs`, `latency_cold.rs`, `indexer.rs`, `oracle.rs`, `demo/tests/demo.rs` | Make an `IsolatedVolume` through the shared helper and measure on it | Environment (a volume is needed), not read for timing | Leave: they already go through `IsolatedVolume::create` (lock, 30 s busy retry, 20 s detach and now eject). Free-space costs in `parity`, `core/backend` are signed and tolerate a rise (flakes.md rows 2 and 3) |
| `core/src/clone/primitive.rs`, `clone/probe.rs`, `conformance/tests/latency_cold.rs:273`, `conformance/src/swarm.rs:1681` | Their own raw `hdiutil` calls (not through the helper), not read | Environment | **Follow-up** (F1): route them through `physical::create_and_attach_image`; not done to keep this PR to the observed failures |
| `snapshots.rs` (the other 9 tests) | `diskutil` listing, snapshot syscall refusal for a normal user, pure `verdict` unit tests | Deterministic except the listing/refusal pair (environment: macOS version) | Leave; `a_fresh_image_has_no_snapshots` and `creating_a_snapshot_as_a_normal_user_is_refused...` have not failed |

## C. Sleeps, polls and clocks

| Where | Pattern | Class | Action |
|---|---|---|---|
| `daemon/src/server/live_tests.rs`, `repos_tests.rs`, `attention_tests.rs`, `removal_tests.rs`, `cli/tests/restart.rs`, `ux1.rs`, `git-shim/tests/clone_create.rs`, `conformance/tests/alpha_e2e.rs` | `eventually`-style poll with a 20 s deadline and a 20 to 25 ms pause | Timing, but the deadline is a ceiling, not an assertion (fails only after 20 s) | Leave |
| `live_tests.rs:126, 234, 374, 517`, `attention_tests.rs:602, 961`, `repos_tests.rs:880` | A fixed 300 to 800 ms sleep, then assert that **nothing** happened | Timing: it can only pass wrongly (too short a wait), never fail wrongly; weak, not flaky | Follow-up (F2): inject the clock or count passes |
| `core/src/clone/backend/tests.rs:3122` (1.1 s), `reshare/tests.rs:2272, 2727` (5.2 s), `daemon/src/cleanup.rs:944` (2.2 s) | Sleep so a file is older than a settle period or a timestamp tick | Timing: a longer sleep is safe; a paused runner only slows it | Leave |
| `core/src/clone/reshare/tests.rs` (13 sleeps) | Held files, forked children | Environment/timing, already hardened in flakes.md rows 4 and 7 | Leave |
| `conformance/src/swarm.rs`, `oracle.rs`, `tests/latency*.rs`, `indexer.rs`, `g1*` (`load1`, `getloadavg`, `Instant`) | Measurement harnesses: they report time and load, and gate on a quiet host | Timing, by design | Leave: tier `extended` (main and nightly); asserts are on correctness, not elapsed time (checklist 3.4) |
| `core/src/git/command.rs`, `git/worktree.rs`, `clone/backend.rs` (sleeps in production retry loops) | Retry with injected `sleep` in tests (`retrying(.., sleep)`) | Deterministic in tests | Leave |
| `physical.rs` `RealClock` | The only wall clock; every test of the loops uses `VirtualClock` | Deterministic | Leave |
| `snapshots.rs:266` `settled_free` (two equal reads 200 ms apart, up to 25) | Waits for APFS to settle | Timing/environment | Moved with its tests (A) |

## D. Sockets, launchd, home directory, global state

| Where | What | Class | Action |
|---|---|---|---|
| `cli/src/service.rs` tests, `cli/tests/support/mod.rs`, `daemon/src/server/tests.rs` | `UnixListener::bind` on a path under a temp directory | Environment (a path over about 100 bytes fails: `service.rs:543` says so); not read for the length of the test paths | Leave; [unverified] on a runner with a long `TMPDIR` (the CI runner's is short) |
| `cli/src/service.rs`, `launchd.rs`, `restart.rs`, `setup/*`, `uninstall.rs`, `cli/tests/*` | `launchctl`: the tests use a temporary home and a **fake** `launchctl` (`service.rs:806`, `restart.rs:5`: "no launchctl is reached") | Deterministic | Leave |
| `app/Tests/TadpoleClientTests/RealDaemonTests.swift`, `RealDaemon.swift` | Builds and starts the real daemon, real socket | Environment (cargo build inside the test, `TADPOLED_BIN`) | Leave; not read beyond the imports |
| `app/Tests/TadpoleClientTests/UIPolishRenderTests.swift:64` | `setenv("PATH", ...)` for the whole process, restored after | Environment (process-global; races with a parallel test that reads `PATH`) | Follow-up (F3), not seen to fail |
| `g1*_space.rs`, `g1e_*.rs`, `build.rs`, `deps_seed.rs`, `git-shim/tests/*`, `cli/tests/trust.rs`, `setup_core.rs` | `HOME` set per child command to a temp directory | Deterministic (hermetic by construction) | Leave |
| `conformance/tests/naming.rs` | `strings -a` over built binaries | Environment (build layout) | Fixed in #456 |
| Swift `DaemonClientTests` socket drop | A macOS lost-wakeup on `shutdown` without `close` | Environment | Fixed earlier (flakes.md section 7) |

## E. Everything else

Pure unit tests (the classifiers, the schema and golden tests, the CLI usage and `not_running` tests, the Swift presentation tests) were not found by any of the greps and are classed deterministic [inferred]. `#[ignore]`d hand-run measurements (29) stay ignored in every tier.

## Follow-ups (F1 to F4 are issue #465; outcomes of 2026-12-13 below)

- **F1** Route `core/src/clone/primitive.rs`, `probe.rs`, `conformance/tests/latency_cold.rs`, `conformance/src/swarm.rs` image creation through `physical::create_and_attach_image`. **Done 2026-12-13.** `primitive.rs` already used `IsolatedVolume::create` and `latency_cold.rs` no longer exists. `probe.rs` now creates its APFS, HFS+ and ExFAT images through `physical::create_and_attach_image_as` (new: the file system is a parameter), and the cold-run `remount` in `swarm.rs` detaches with `detach_and_confirm` and attaches with `attach_image` instead of its own six tries with a fixed 250 ms pause. New test `swarm::tests::remount_keeps_the_volume_contents_and_the_mount_point`.
- **F2** Replace the fixed "nothing happened" sleeps in the daemon's live, attention and repos tests with an injected clock or a pass counter. **Already done** in #476 (`f965b1d2`, "remove sleep-only tests and stopwatch assertions"): none of the three files sleeps now [measured: `grep -n sleep` finds nothing in them].
- **F3** Stop `UIPolishRenderTests` setting `PATH` for the whole process. **Done 2026-12-13.** `AppEnvironment.shimProbe` (default: the real PATH probe) carries the test's directory to the Settings model; the test process's PATH is never changed. New test `testTheProcessPathNeverHoldsTheShimDirectory`.
- **F4** Find what frees the extra 7 MiB in the `snapshots` window (needs a failing run with a time-stamped series), then decide whether the `measure` lane is still needed. **Open: not reproduced.** [measured 2026-12-13] `snapshots::with_no_holder_the_freed_claim_is_confirmed` passed 16 of 16 runs (4 streams, 8 busy loops, load average above 40). Without a failing run there is no series to read; the lane stays.
- **F5** The acceptance line "`check` on main passes with no re-runs for 20 consecutive pushes" cannot be shown from a PR: [unverified] until 20 pushes have run. The flake report ([ci.md](ci.md#flake-report-ci-flake-reportyml-459)) is how a re-run that hides a failure now shows up.

## Outcomes, 2026-12-13 (flake item; issue numbers as filed)

| Where | Symptom | Cause | Outcome |
|---|---|---|---|
| #754 `RealDaemonTests.testEnrollPauseResumeRemoveThroughTheDialogsAgainstTheRealDaemon`, full suite only | `presentation.isEmpty` false after a successful removal | [measured, deterministic test] `AppModel.dialogClosed()` awaits `repos.refresh()`. The daemon's own event can start a newer read while that one is in flight; the awaited read is the one `NewestAnswer` drops, and it returned at once, before the newest answer landed. Under load the event arrives late enough to hit this | **Fixed**: `ScreenFeed.untilNewestReadEnds()`; a superseded `ReposModel.refresh()` returns only when the newest read has ended (stop and cancel release it). Tests `ReposRefreshOrderTests.testASupersededReadComesBackOnlyWhenTheNewestAnswerHasLanded` (red before) and `...IsReleasedWhenTheNewestReadIsStopped` |
| #735 S3 "visible before it was complete (via unflagged)" | 3 of 20 runs under load above 20, one sighting each | **Not found.** [measured] 72 of 72 runs passed on 2026-12-13 (4 streams and 6 busy loops, then 8 streams and 12 busy loops, load average up to 47). [inferred, untested] `unflagged` means `inspect` did not say `Pending`: it can be an error (`ViewNotFound` when `git worktree list` fails or the path is not registered yet, as `slow_fill_report` shows for a plain-Git backend) or `Unknown` | **Diagnostic added, no fix**: the failure now names the worktree and what `inspect` answered (`HalfBuilt.claim`), so the next occurrence says which case it is. Issue stays open |
| `cli` `setup::stopped::tests::real_holder_check_identifies_a_listener_and_accepts_a_stale_socket` | Failed once in a full `check.sh fast` under load: "a connection still succeeds; socket holders: not identified" | [inferred, documented in the module] macOS cannot mark a new socket close-on-exec atomically; a concurrent test's fork holds the descriptor until it execs, so dropping the listener does not close it. The probe's refusal was right. `stale_socket` already rebuilds its fixture for this reason; this test did not | **Fixed**: the test rebuilds the stale fixture with `stale_socket` after dropping its listener. Passed alone, in the full run and on a rerun; the failure was one run [measured] |

## Commands

```
git ls-files 'crates/*.rs' 'app/Tests/*.swift' 'app/Sources/*.swift' | xargs grep -cE '<pattern>'
```
with the patterns `hdiutil|IsolatedVolume`, `thread::sleep|Thread.sleep|Task.sleep|usleep`, `UnixListener|UnixStream|TcpListener`, `launchctl|launchd|LaunchAgent`, `set_var\(|setenv\(`, `HOME|home_dir|NSHomeDirectory`, `Instant::now|SystemTime::now|Date\(\)`, `getloadavg|load1`.
