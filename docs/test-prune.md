# Test prune (owner order 2026-12-09)

Owner order, verbatim: "Stop doing tests on random strings that are flakey tests, remove any test that doesnt provide value."

> **Removed 2026-12-09.** The re-share tests (`clone::reshare::tests::*`, the re-share recovery tests), the conformance `s2_idle_disk` and `mmap` suites, the ignored benchmarks and the npm `verify_tree` tests named below no longer exist; the code is kept at annotated tags ([what and how to restore](archived/core-retirements-2026-12-09.md)). The numbers are a dated measurement and are unchanged.

Source tree: `main` at `58242bde` (sections 1 to 6; section 7 was added on `c7e75cd`, 2026-12-09). Follows [ci-flake-audit.md](ci-flake-audit.md) (#459) and the follow-ups in #465. This file is the record of what was deleted, what was made deterministic, and what was kept on purpose.

## What counts as no value

A test is deleted when it is one of these, and nothing in it protects behavior a user depends on:

1. It scans binary strings (`strings -a`).
2. It greps documentation or prose for words (a doc file read by a test, a word scan of tracked files).
3. It pins the wording of text that is not an API contract (version string, help text, a message's sentence).
4. It depends on build layout or on the host: an installed app, the home directory, running processes, other worktrees.
5. Its verdict is a wall-clock bound, a fixed sleep, or the free disk space of a shared runner.

**Hard limit.** A test that protects removal, cleanup, journal, recovery, crash safety or clone isolation is never deleted or weakened. If one is flaky it is made deterministic. None of the 36 deletions below is one of these. Where a kept test looks like a candidate, the table in section 4 says why it stays.

## 1. Counts

| | Tests |
|---|---|
| Listed before (`cargo test --workspace -- --list`) | 2116 |
| Run before: passed / failed / ignored | 2056 / 1 / 59 |
| **Removed** | **36** |
| Made deterministic (kept, rewritten to a ceiling, not a stopwatch) | 4 |
| Trimmed (a fixed-sleep "nothing happened" tail removed, the rest kept) | 4 |
| **Kept** | **2080** |
| Listed after | 2080 |

[measured] "before" is a full `cargo test --workspace --no-fail-fast` run on `58242bde`. The one failure was `naming::no_tracked_file_carries_the_old_name_outside_the_allow_list`: it tripped on `docs/ci-flake-audit.md` line 3 (the old product name inside a worker name), the third time docs text has failed this test. Per-crate before and after, in tests listed:

| Crate | Before | Removed | After |
|---|---|---|---|
| `tadpole-cli` | 348 | 6 | 342 |
| `tadpole-conformance` | 441 | 20 (10 naming, 10 harness) | 421 |
| `tadpole-core` | 631 | 6 | 625 |
| `tadpole-daemon` | 466 | 3 | 463 |
| `tadpole-demo` | 42 | 0 | 42 |
| `tadpole-git-shim` | 188 | 1 | 187 |

[measured] "After" is a full `cargo test --workspace --no-fail-fast` run on `main` plus all five prune branches merged (a local merge, not pushed): 2021 passed, 0 failed, 59 ignored (2080 listed). Before: 2056 passed, 1 failed, 59 ignored (2116 listed). The 35 fewer passes are the 36 removed tests less the one that was failing. The Swift app tests are out of scope here (this order is about the Rust workspace); `UIPolishRenderTests` stays follow-up F3 of #465.

## 2. Deleted (36)

| Test | Verdict | Why | PR |
|---|---|---|---|
| `conformance/tests/naming.rs`: `no_tracked_file_carries_the_old_name_outside_the_allow_list` | DELETE | Greps every tracked file, docs included, for a word; failed `main` on docs text three times | naming |
| `naming`: `the_allow_list_is_pinned_and_has_no_stale_entry` | DELETE | Tests the allow-list of the word scan above | naming |
| `naming`: `tagged_compatibility_lines_in_product_source_stay_few` | DELETE | Counts a comment tag in source | naming |
| `naming`: `the_matcher_itself_behaves` | DELETE | Tests the matcher of the word scan | naming |
| `naming`: `nothing_the_binaries_print_carries_the_old_name` | DELETE | Runs five binaries and a shim and greps their output for a word; needs a cargo build inside the test (build layout) | naming |
| `naming`: `a_pinned_name_in_a_run_that_starts_with_a_slash_is_still_seen` | DELETE | Tests the `strings -a` scanner | naming |
| `naming`: `an_unpinned_old_name_in_a_run_that_starts_with_a_slash_is_still_found` | DELETE | Same | naming |
| `naming`: `an_unpinned_old_name_in_a_run_with_a_path_is_still_found` | DELETE | Same | naming |
| `naming`: `only_the_build_machines_own_directories_are_cut_out` | DELETE | Same; reads the build machine's paths | naming |
| `naming`: `the_old_name_strings_inside_the_binaries_are_the_pinned_compatibility_names` | DELETE | The `strings -a` scan itself (cause of 17 of 26 red `main` runs, #456) | naming |
| `git-shim` `report::tests::every_delegate_reason_has_the_documented_wire_name` | DELETE | Greps `docs/gates/evidence/shim-spool.md` for backticked names | naming |
| `conformance/tests/indexer.rs` `unit::the_sampler_sees_a_cpu_burner_and_cuts_windows` | DELETE | Spawns a busy shell and reads `ps`; depends on CPU speed (failed in #457) | conformance |
| `indexer` `a_small_run_finds_both_burst_windows` | DELETE | Real `ps` sampling of a live burst; fixed sleeps | conformance |
| `indexer` `unit::a_slow_snapshot_still_leaves_the_baseline_its_samples` | DELETE | Real 300 ms sleeps to simulate a slow `ps` | conformance |
| `conformance/tests/latency.rs` `the_correctness_gate_serializes_only_the_bare_git_arms` | DELETE | Threads, a rendezvous with a 10 s guard and a 60 ms sleep; tests a measurement-harness gate | conformance |
| `conformance/tests/parity.rs` `a_rise_of_free_space_inside_a_window_is_a_negative_cost_not_a_panic` | DELETE | Free disk space of a real image; tests a test helper | conformance |
| `parity` `creation_cost_on_an_isolated_volume_clone_arm_against_plain_git` | DELETE | Asserts a free-space delta on a shared runner | conformance |
| `conformance/src/oracle.rs` `volume_delta_matches_a_large_write_despite_unrelated_churn` | DELETE | Free disk space plus a churn thread writing 64 MiB in a loop | conformance |
| `oracle` `volume_delta_is_quiet_on_an_idle_image_despite_unrelated_churn` | DELETE | Same | conformance |
| `conformance/src/physical.rs` `free_space_delta_agrees_with_distinct_bytes_for_clones` | DELETE | Free disk space of a real image | conformance |
| `conformance/src/swarm.rs` `cpu_and_free_space_helpers_report_something` | DELETE | Burns 20 million iterations, then reads the host's CPU time and free space | conformance |
| `core` `clone::backend::tests::a_rise_of_free_space_inside_a_window_is_a_negative_cost_not_a_panic` | DELETE | Free disk space; tests a test helper | core |
| `core` `clone::backend::tests::creation_costs_far_less_disk_than_a_copy_on_an_isolated_volume` | DELETE | Asserts a free-space delta under 1 MiB on a shared runner. Sharing itself is still asserted by the `inspect` tests (`shared_bytes`) | core |
| `core` `clone::reshare::tests::resharing_returns_the_duplicated_bytes_to_the_volume` | DELETE | Free disk space; re-share is off by default | core |
| `core` `clone::reshare::tests::lenient_policy_alone_is_unknown_on_this_machine` | DELETE | "Not an assertion about the machine": records what this host's process scan says | core |
| `core` `clone::reshare::tests::the_default_policy_either_shares_or_refuses_cleanly` | DELETE | Accepts either outcome by design; host-dependent; a 5.2 s sleep | core |
| `core` `deps::seed::system_idle_tests::system_idle_judges_a_quiet_directory_idle_on_this_host` | DELETE | Polls the real host's processes up to 1 s; the "busy" side stays covered by the held-file tests | core |
| `daemon` `server::repos_tests::repos_list_shares_one_look_deadline_across_all_repositories` | DELETE | Asserts that a call took under 4 x 150 ms of wall clock | daemon |
| `daemon` `server::live_tests::an_unchanged_repository_publishes_no_worktree_events` | DELETE | Only checks that nothing happened after fixed sleeps (300 ms, 700 ms); can only pass wrongly | daemon |
| `daemon` `server::live_tests::a_paused_repositorys_spool_is_not_read_until_it_is_resumed` | DELETE | Same: its point is a 500 ms sleep and then "nothing" | daemon |
| `cli/tests/usage.rs` `version_names_the_product` | DELETE | Pins the string `tadpole 0.0.0 (Tadpole)`; breaks on the next version bump | cli |
| `cli/tests/usage.rs` `help_lists_every_command_and_exit_code` | DELETE | Pins words of the help screen. Exit codes 2, 3 and 5 are asserted by `usage_errors_exit_2...`, `not_running` and `doctor_reports_attention_and_exits_5` | cli |
| `cli/tests/legacy_names.rs` `the_banner_and_help_name_only_tadpole` | DELETE | Word check of the banner (the dropped naming guard) | cli |
| `cli` `restart::tests::installed_agents_change_the_wording_not_the_steps` | DELETE | Only asserts sentences; the steps are asserted in the tests beside it | cli |
| `cli` `render::tests::inventory_says_a_deleted_directory_is_no_longer_on_disk` | DELETE | Only asserts one label's words | cli |
| `cli` `error::tests::not_running_says_it_is_normal_and_what_to_do` | DELETE | Only asserts sentences of one message; exit code 3 is asserted in `cli/tests/not_running.rs` | cli |

### The naming guard

Dropped, not rewritten. A source-level check that "cannot be broken by prose" has to ignore comments and docs, and then it only guards identifiers, which the compiler and the `legacy_names` tests already guard: they run the real code paths that read the old state directory, socket name, marker file, plist mark and environment variable, and the daemon and shim refuse or migrate correctly. A word scan adds nothing to that and was the largest single source of red `main`. The `legacy-name:` tags in source stay as ordinary comments. The ubuntu shell copy of the same scan added by #472 (`scripts/check-old-name.sh`, `scripts/test-check-old-name.sh` and their two steps in `ci.yml`) was removed in the same PR on the orchestrator's decision (2026-12-09): nothing in CI scans prose or tracked files for words after this. Section 3b of [the R1 change request](change-requests/r1-rename-to-tadpole.md) carries a dated "superseded" note; The CI classifier test (`scripts/test-ci-changes.sh`) used the real `parity.rs` as its example of a test that reads a docs file; it now uses a stand-in, and [ci.md](ci.md) says that no docs file is read by code any more (an edit to `docs/spikes/parity.py` now needs both gates, the safe direction). References to the deleted file in [safety-evidence.md](safety-evidence.md), [trust-and-provenance.md](design/trust-and-provenance.md) and [13-testing-and-ci.md](architecture/13-testing-and-ci.md) were removed or reworded.

## 3. Made deterministic or trimmed (kept)

| Test | Verdict | What changed |
|---|---|---|
| `daemon` `server::attention_tests::a_slow_look_does_not_hold_the_registry_lock` | MAKE DETERMINISTIC | Compared `elapsed < 5 s`. Now the other calls run on their own thread and the test waits on a channel with an 8 s ceiling. A held lock still fails it (the look gives up at 10 s); a slow runner cannot |
| `daemon` `server::repos_tests::cleanup_candidates_never_waits_for_a_slow_look` | MAKE DETERMINISTIC | Same: `elapsed < 3 s` became a thread plus a 10 s ceiling |
| `daemon` `server::repos_tests::a_blocked_look_in_one_repository_does_not_hold_up_another` | MAKE DETERMINISTIC | `elapsed < wait` (3 s, equal to the time a bug would take) became a 5 s look wait and a 10 s ceiling; a call queued behind the blocked look returns at the wait with the row unlooked, and the `clean` assertion fails |
| `daemon` `server::repos_tests::a_slow_list_does_not_hold_up_a_cheap_call_on_the_same_connection` | MAKE DETERMINISTIC | The `elapsed < wait / 2` assertion removed; the 5 s socket read timeout is the ceiling and the reply order is still asserted |
| `daemon` `server::live_tests::a_spool_event_hints_a_pass_long_before_the_periodic_one` | TRIM | Removed the 500 ms sleep and the "no row yet" assertion (can only pass wrongly); the spool event still has to produce the row |
| `daemon` `attention_tests::the_live_daemon_publishes_attention_after_a_pass_and_not_on_every_pass` | TRIM | Removed the 800 ms "no second event" tail; the item appears and clears |
| `daemon` `attention_tests::the_live_loop_reports_daemon_trouble_when_passes_keep_failing` | TRIM | Removed the 500 ms "reported once" tail |
| `conformance/tests/parity.rs` `bundled_cases_are_the_fifteen_of_the_spike_in_order` | TRIM | Removed the check against `docs/spikes/parity.py`; the ids are still compared with the test's own list |

Not in this list but related: the fixed-sleep "nothing happened" tails that stay (below) are follow-up F2 of #465.

## 4. Kept on purpose

| Test or group | Verdict | Reason |
|---|---|---|
| `conformance/src/physical.rs` real-image tests (`isolated_volume_is_mounted_and_detached_on_drop`, `a_real_attached_image_is_ejected_and_its_directory_deleted`, and the rest that make a real image) | KEEP | Guard the cleanup of volumes (a leaked mount is a leaked disk image). The races were fixed at the cause in #460; each failure path also has a fake-tool, virtual-clock twin |
| `daemon/src/reconcile/tests.rs`, `conformance/tests/prune.rs` (offline volume never prunes a worktree) | KEEP | Removal and recovery. Already on the shared retry helpers (#460) |
| `daemon` `remove::tests::the_remove_call_has_no_force_flag`, `collect::tests::the_only_git_writes_are_lock_and_unlock_without_force`, `adopt::tests::the_module_never_calls_reshare_or_writes_files` | KEEP | Read source, but only the engine's own code, never docs; deterministic; they guard "removal never escalates" and "the report module writes nothing" |
| `daemon` `live_tests::a_vanished_worktree_directory_is_never_pruned_by_the_live_pass` | KEEP | Guards prune. Keeps its 400 ms tail: it can only pass wrongly. A pass counter is F2 of #465 |
| `conformance/tests/snapshots.rs` (in the `measure` lane) | KEEP | Moved in #464, owned by the CI-STABLE work. Not touched here |
| `core` `space::inventory::tests::selected_set_reclaim_matches_the_free_space_delta_on_an_isolated_image` | KEEP, **owner call** | A free-space comparison on a real image, which the order says to delete. Kept because it checks what Cleanup tells the user it will free (cleanup behavior). It has not failed in the run listed in #457. Candidate for the `measure` lane or deletion if it ever does |
| `cli/src/deps.rs` `the_status_text_snapshot` | KEEP | Mostly text, but it also asserts the JSON `seed_bytes`, `git_common_dir` and the `rm -rf` removal command a user is told to paste |
| `cli/tests/legacy_names.rs`, `daemon/src/legacy_names_tests.rs`, `core/src/clone/recovery/tests/legacy_names.rs`, `git-shim/tests/legacy_names.rs`, `cli/src/legacy_names_tests.rs` | KEEP | Behavior: the old state directory, socket, marker, mark and variable are still read or refused as designed |
| `conformance/tests/g1*_space.rs`, `g1e_*.rs`, `latency*.rs`, `metadata_scale.rs`, `corpus_census.rs`, `s2_idle_disk.rs`, `build.rs`, `swarm.rs` (the non-ignored tests) | KEEP, **owner call**. **Superseded 2026-12-09 for `g1_space`, `g1b_space`, `g1c_space`, `g1d_space`, `g1e_*` and `latency*`: archived by tag, section 8.** The other files stay | What is left is the harness's own arithmetic and parsing (`reduction_is_one_minus_the_ratio`, `sha256_matches_the_published_vectors`, sandbox-profile checks, summary parsing). Deterministic, so not flaky. They only serve the Gate 1 evidence runs (tier `extended`). Retiring the whole evidence harness is a larger decision for the owner, not a flake fix |
| `demo/tests/demo.rs` printed-cleanup tests | KEEP | Cleanup of a leftover volume must be safe to run twice and never remove a mount |
| `cli` tests that assert message sentences next to exit codes and steps (`doctor_reports_attention_and_exits_5`, `service_start_removes_a_dead_sockets_and_a_stale_pid_file_and_says_so`, the setup and rollback tests) | KEEP | Mixed: the sentence is "how to fix it", a user-facing instruction under the plain-words tenet, and the same test asserts the behavior |
| `git-shim` and `core` tests that run `/usr/bin/git` as the oracle | KEEP | Plain Git is the oracle (charter). Not host state in the sense of the order: the tests make their own repositories |
| `core/src/clone/reshare/tests.rs` sleeps (13), `core/src/clone/backend/tests.rs:3122`, `daemon/src/cleanup.rs:944` | KEEP | Held files and settle periods; a longer sleep is safe; hardened earlier ([flakes.md](gates/evidence/flakes.md) rows 4 and 7) |
| Everything else (about 1,900 unit and integration tests) | KEEP | Deterministic: temp directories, fake clocks, fake `launchctl` and `hdiutil`, golden files |

## 5. How the pass was made

[measured] Full run before the change; per-crate `--list` counts before and after.

[inferred] Classification, by reading, not by running:

- Read in full: every test the greps below flagged (about 190), every test of `naming.rs`, the test names of the whole workspace (`cargo test --workspace -- --list`, 2116 lines) and the assertions of every test whose body has three or more string literals of prose in `contains(...)`.
- Not read one by one: the remaining pure unit tests, classified deterministic from their names and from the greps finding none of the patterns. A test that reads host state through a helper (not named in its own body) can be missed. Anything missed is a normal flake report, not a silent pass.
- Not covered: the Swift app tests (`app/Tests`), `.github/workflows` (owned by CI-STABLE), the `#[ignore]`d hand-run measurements (59, stay ignored).

Patterns (run over `git ls-files 'crates/*.rs'`): `IsolatedVolume|volume_or_skip|create_and_attach|hdiutil`, `Instant::now|elapsed\(`, `sleep\(`, `load1|getloadavg`, `free_bytes|statvfs|free_space`, `HOME|home_dir|/Applications|std::env::var|current_exe`, `"ps"|pgrep|lsof|launchctl|diskutil|sysctl`, `UnixListener`, `include_str!`, `strings`, and `contains("<three or more words>")`.

## 6. Follow-ups

- Owner call: retire the Gate 1 evidence harness tests (section 4, `g1*`, `latency*` and the rest), or leave them in tier `extended`. **Answered 2026-12-09: retire `g1*` and `latency*` by archive tag, section 8.**
- Owner call: `selected_set_reclaim_matches_the_free_space_delta_on_an_isolated_image` (section 4).
- Not done: F1 to F4 of #465 (the sleeps that stay, the `PATH` in the Swift render tests, the `snapshots` free-space window).

## 7. Tests that need a real volume (2026-12-09)

Owner order (2026-12-09, urgent): `main` kept going red from tests that need the runner's real disk tooling. The latest red was `main` at `c7e75cd`: `tadpole-core clone::probe::tests::hfs_image_is_unsupported_not_apfs`, where `hdiutil create` of an HFS+ image was refused on the shared runner. The prune above classified tests by name and by a pattern list and **missed this one** (section 5 says so: "a test that reads host state through a helper (not named in its own body) can be missed"): `probe.rs` has its own private `Image` helper that calls `hdiutil` directly, and the pattern list found the file but the test was read as "uses a temp directory". This section replaces the guess with a measurement.

### 7.1 How the list was made

[measured] Not by reading names. `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1 cargo test --workspace --no-fail-fast` with stand-ins for `hdiutil`, `diskutil`, `mount`, `umount` and `launchctl` first on `PATH`; each logs its call and exits 1 (so a test that needs a real volume cannot pass, and one that only needs the tool to exist cannot hide). Result: **66 tests failed, in 11 test binaries; every call in the log was `hdiutil`** (76 calls; none to `diskutil`, `mount`, `umount` or `launchctl`).

[inferred, by `grep`] What a `PATH` stand-in cannot see, an absolute path or a shell script:

| Where | What | Verdict |
|---|---|---|
| `crates/cli/src/launchd.rs` `RealHost` (`/bin/launchctl`) | The only caller of the real `launchctl`. The one test that uses it, `real_launchd_round_trip`, is `#[ignore]`d (hand-run, in no tier). Every other launchd test uses a fake `Host` | already out of every tier; nothing to move |
| `crates/demo/tests/demo.rs:337` | A fake `hdiutil` that runs `/usr/bin/hdiutil info`; used only by tests in the table below | moved with them |
| `scripts/test-make-dmg.sh`, `test-verify-release.sh`, `test-rehearse-install.sh`, `test-release-local.sh`, `adopt-alpha-live.sh`, `vfs/scripts/*` | Shell tests and tools that use `hdiutil`. Not called by any workflow or by `scripts/check.sh` (grep of `.github` and `check.sh`: no match) | hand-run, in no tier; nothing to move |
| `docs/gates/data/**` | Recorded output of old runs | not tests |

[measured] Before the move, one more call survived in the normal tiers: `physical::tests::a_volume_whose_device_will_not_eject_keeps_its_directory` uses a fake tool, but its real `Drop` ran the real `hdiutil info` at the end. It passed even when `hdiutil` failed, so it was not on the list above and would have hidden a runner problem. It now finishes its release through the fake tool (`release` on the fake, then asserts the directory is gone), so `Drop` has nothing to do. The test is stricter than before and the production code is unchanged.

### 7.2 Decision for each of the 66

Rule from the order: delete a test only if the same behaviour is covered deterministically elsewhere; otherwise move it to the opt-in `measure` lane ([ci.md](ci.md#the-real-volume-rule-2026-12-09-owner-order): `#[ignore]` is not used, because the repository's tier table moves tests without touching test files, and `--ignored` would also run the 29 hand-run measurements). **Nothing was deleted: 0 deleted, 66 moved** (64 new, plus the 2 `snapshots` tests moved by #464 and #459). Where a deterministic twin exists, it already runs in `fast` and is named in the reason; where it does not, deleting would remove the only check. Every test below that guards removal, cleanup, journal or recovery behaviour is kept, as the hard limit in section 1 requires.

| File | Tests | Names | Why it needs a real volume, and why it is kept |
|---|---|---|---|
| conformance `src/physical.rs` | 7 | `physical::tests::a_new_volume_names_its_directory_for_this_process`<br>`physical::tests::a_real_attached_image_is_ejected_and_its_directory_deleted`<br>`physical::tests::a_volume_already_detached_behind_its_back_drops_cleanly`<br>`physical::tests::detach_mount_treats_a_volume_that_is_already_gone_as_done`<br>`physical::tests::is_mounted_tells_a_volume_from_a_directory_and_a_missing_path`<br>`physical::tests::isolated_volume_is_detached_on_panic`<br>`physical::tests::isolated_volume_is_mounted_and_detached_on_drop` | Makes, attaches, ejects or detaches a real image: guards the cleanup of volumes (a leaked mount is a leaked disk image). Each failure path also has a fake-tool, virtual-clock twin that stays in `fast`; this one proves the real tool agrees |
| conformance `tests/corpus_census.rs` | 3 | `on_fixtures::a_submodule_fixture_delegates_for_that_reason_and_creates_nothing`<br>`on_fixtures::a_transforming_fixture_delegates_for_that_reason`<br>`on_fixtures::an_eligible_fixture_is_cloned_five_times_and_equals_plain_git` | The census harness run against fixtures on a real image |
| conformance `tests/deps_seed.rs` | 10 | `c1_every_new_path_is_under_the_deps_dir_or_a_target`<br>`c1_status_is_byte_equal_with_and_without_the_seed`<br>`c1_worktree_outside_node_modules_is_byte_equal`<br>`c2_clone_equals_seed_entry_for_entry`<br>`c2_pm_check_leaves_the_tree_unchanged_and_its_verdict_is_the_recorded_one`<br>`c4_every_pm_process_gets_a_cleaned_environment_and_never_an_install`<br>`c5_a_lockfile_that_differs_from_the_source_is_never_seeded`<br>`c5_a_target_git_does_not_ignore_is_never_seeded`<br>`c5_a_worktree_on_another_volume_is_never_seeded`<br>`c5_a_writer_that_got_there_first_is_never_replaced` | The dependency seed on a real isolated volume (clone equality, other-volume refusal) |
| conformance `tests/latency_cold.rs` | 1 | `remount_keeps_the_data_and_the_mount_point_and_drop_detaches` | A remount of a real image (measurement harness) **File archived 2026-12-09, section 8; the test left the `measure` tier with it.** |
| conformance `tests/metadata_scale.rs` | 3 | `arm_records_state_the_setup_and_the_load`<br>`the_clone_arm_records_every_rung_shares_extents_and_costs_less`<br>`the_oracle_arm_records_every_rung_and_shares_nothing` | Measurement harness on a real image with many files |
| conformance `tests/prune.rs` | 1 | `a_really_unmounted_volume_behaves_like_the_renamed_directory` | Removal: an unmounted volume never prunes a worktree. Needs a real unmount |
| conformance `tests/s2_idle_disk.rs` | 3 | `idle_gate_override_is_labelled_and_keeps_every_file_intact`<br>`lenient_experiment_reports_its_outcomes_and_keeps_every_file_intact`<br>`off_arm_measures_the_work_and_nothing_returns_by_itself` | Measurement harness: free space of a real image |
| conformance `tests/snapshots.rs` | 4 | `a_clone_held_outside_the_scan_makes_the_freed_claim_false_until_it_is_released`<br>`a_fresh_image_has_no_snapshots`<br>`creating_a_snapshot_as_a_normal_user_is_refused_and_leaves_none_behind`<br>`with_no_holder_the_freed_claim_is_confirmed` | A real image: its snapshots and the freed-space claim against the extent prediction |
| core `src/clone/backend/tests.rs` | 2 | `clone::backend::tests::a_really_full_volume_fails_the_append_cleanly`<br>`clone::backend::tests::disk_full_mid_creation_is_recoverable_and_visible` | Disk full mid-creation: recoverable and visible, the original left intact (recovery). Needs a real small volume to fill |
| core `src/clone/primitive.rs` | 2 | `clone::primitive::tests::case_only_directory_collision_is_rejected`<br>`clone::primitive::tests::case_only_file_collision_is_rejected_and_first_name_is_kept` | A case-sensitive volume to provoke a case-only collision; the collision must be refused and the first name kept |
| core `src/clone/probe.rs` | 5 | `clone::probe::tests::detached_volume_path_is_volume_offline_and_nothing_is_created`<br>`clone::probe::tests::exfat_image_is_unsupported_not_apfs`<br>`clone::probe::tests::hfs_image_is_unsupported_not_apfs`<br>`clone::probe::tests::other_apfs_volume_is_supported_alone_but_cross_volume_as_a_pair`<br>`clone::probe::tests::pair_reports_the_destination_problem_when_it_is_not_apfs` | Refusal: a non-APFS (HFS+, exFAT), offline or cross-volume path is refused, never cloned into. Needs a real image of that format |
| core `src/clone/reshare/tests.rs` | 1 | `clone::reshare::tests::disk_full_while_staging_the_copy_leaves_the_original` | Disk full mid-creation: recoverable and visible, the original left intact (recovery). Needs a real small volume to fill |
| core `src/space/inventory.rs` | 2 | `space::inventory::tests::duplicate_owner_ids_and_mixed_volumes_are_errors`<br>`space::inventory::tests::selected_set_reclaim_matches_the_free_space_delta_on_an_isolated_image` | What Cleanup tells the user it will free, against the real free-space delta of an image (cleanup) |
| core `src/space/measure.rs` | 6 | `space::measure::tests::a_missing_root_is_not_measured_and_does_not_hide_the_others`<br>`space::measure::tests::a_worktree_nested_in_another_is_not_counted_twice`<br>`space::measure::tests::blocks_shared_only_inside_one_worktree_count_as_its_private_bytes`<br>`space::measure::tests::clones_report_shared_and_private_equal_to_the_oracle_on_an_isolated_volume`<br>`space::measure::tests::symlinks_are_not_followed_out_of_the_tree`<br>`space::measure::tests::trees_on_different_volumes_are_measured_separately` | Extent accounting (shared and private bytes) on real clones of an isolated volume |
| daemon `src/reconcile/tests.rs` | 7 | `reconcile::tests::a_registration_git_pruned_while_the_volume_was_away_keeps_its_record`<br>`reconcile::tests::a_remembered_device_that_no_longer_matches_stays_offline_even_if_the_mount_point_has_entries`<br>`reconcile::tests::a_repository_on_an_unmounted_volume_is_volume_offline_and_comes_back`<br>`reconcile::tests::a_worktree_on_an_unmounted_volume_is_unknown_and_nothing_is_pruned_or_dropped`<br>`reconcile::tests::after_a_restart_a_checkout_deleted_on_an_online_other_volume_is_dropped_not_offline`<br>`reconcile::tests::after_a_restart_an_unlisted_row_on_an_offline_volume_is_kept`<br>`reconcile::tests::detaching_a_volume_that_is_already_gone_is_done_not_an_error` | Removal and recovery: a registration on a volume that was unmounted, detached or replaced is kept offline and never pruned. Needs a real mount to unmount |
| demo `tests/demo.rs` | 9 | `image_run_creates_compares_and_cleans_up`<br>`keep_leaves_worktrees_and_prints_working_cleanup`<br>`leftover_directory_of_a_detached_image_is_removed_but_a_mounted_one_never`<br>`the_leftover_backstop_never_removes_the_directory_of_an_attached_image`<br>`the_printed_cleanup_finishes_a_volume_that_unmounted_but_did_not_eject`<br>`the_printed_cleanup_is_safe_to_run_twice`<br>`the_printed_cleanup_keeps_the_directory_when_the_device_will_not_eject`<br>`the_printed_cleanup_never_removes_a_directory_that_is_still_a_mount`<br>`the_printed_cleanup_works_when_pasted_into_any_interactive_shell` | Cleanup of a leftover volume: the printed command must be safe to run twice and never remove a mount. Needs a real image or `diskutil` |

Nothing else in the workspace needs a real volume: the stand-in log of the normal tiers is empty (7.3).

### 7.3 Counts

[measured] Local, Apple Silicon Mac, `main` at `c7e75cd` plus this change. "Passed / failed / ignored" is the sum of every `test result` line.

| Run | Passed | Failed | Ignored |
|---|---|---|---|
| Before: `cargo test --workspace --no-fail-fast`, real disk tools | 2019 | 0 | 59 |
| Probe: the same, disk tools replaced by failing stand-ins | 1953 | 66 | 59 |
| After, normal tiers: `scripts/check.sh rust fast clone extended`, stand-ins on `PATH`, `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1` | 1953 | 0 | 59 |
| After, `measure` tier: `scripts/check.sh rust measure`, real disk tools | 66 | 0 | 0 |

The normal tiers and the `measure` tier together are the 2019 tests of the "before" run: nothing was deleted and nothing was lost. The first "before" run (started with `nohup`) showed 4 failures in the git-shim signal tests, because a `nohup`ed process starts with SIGINT ignored (a known effect, noted in [ci.md](ci.md#per-test-profile)); they pass when started normally and are counted as passing above.

[measured] "No `hdiutil` use at all" in the normal tiers: the stand-in log has **0 calls** after the run of the normal tiers (also `diskutil`, `mount`, `umount`, `launchctl`).

### 7.4 What this does not cover

- [unverified] A test added later that needs a real volume is found by the same probe (7.1) or by the next red `main`, not by a rule in code. The `measure` lane is a table (`scripts/ci-tiers.txt`), so it needs one `override measure <name>` line.
- The Swift app tests (`app/Tests`) were not probed.
- The nightly now runs these 66 tests on a real runner every night (`TREEPOOL_REQUIRE_ISOLATED_VOLUME=1`); a runner that refuses `hdiutil` turns the nightly red and, with the macOS report ([ci.md](ci.md#the-macos-report-2026-12-09-owner-decision-option-b)), opens or updates the issue "macOS tier failing on main". It does not turn `check` or a push red.

## 8. Gate 1 evidence harnesses archived (owner decision 2026-12-09)

Owner decision of 2026-12-09 ([brief.md](brief.md#2026-12-09-owner-decision-archive-the-one-shot-evidence-harnesses-and-the-raw-run-data-by-annotated-tag-s114), [S114]): the one-shot Gate 1 measurement harnesses and the raw run data are archived by annotated tag, and the files leave the tree. Trackers #454 (A1, A2) and #450. This answers the "owner call" of sections 4 and 6 for these files only. The measurements stay valid; every gate document and evidence summary keeps its verdict and now says which tag holds the harness.

| Tag (on `main` at `db6c7ea17a553dba57127983def826546292ad69`) | Files | Default tests removed (of which `#[ignore]` recorders) |
|---|---|---|
| `archive/conformance-g1e-g1c-harnesses-2026-12-09` | `g1c_space.rs` 39 (4), `g1e_go.rs` 17 (3), `g1e_python.rs` 16 (3), `g1e_jvm.rs` 13 (3), `g1e_swift.rs` 13 (2), `g1e_cpp.rs` 3 (1) | 101 (16) |
| `archive/conformance-g1-latency-harnesses-2026-12-09` | `g1_space.rs` 11 (2), `g1b_space.rs` 11 (2), `g1d_space.rs` 15 (3), `latency.rs` 22 (5), `latency_cold.rs` 16 (3) | 75 (15) |
| `archive/docs-run-data-2026-12-09` | 543 raw data files, no tests | 0 |

[measured] `cargo test --workspace -- --list`, before (`main` at `db6c7ea1`) and after this change: **2,112 listed tests before, 1,936 after**; 176 removed (101 + 75, the 31 `#[ignore]`d recorders included in the count), **0 added, and every one of the 176 removed names belongs to one of the eleven archived files**. The workspace builds with all test targets (`cargo test --workspace -- --list` compiles each one). `scripts/ci-tiers.txt` lost the four `target` lines of `g1_space`, `g1b_space`, `latency`, `latency_cold` and the one `override measure` line of `latency_cold` (`remount_keeps_the_data_and_the_mount_point_and_drop_detaches`); `scripts/check.sh tiers` still reports every remaining test in exactly one tier.

What the removed default tests were, one by one, checked against the hard limit of this file: they test the harness's own arithmetic, parsing, sandbox profile and command allow-list, and three evidence-only prototypes that live inside the harness files (the E1 `mod trust` stat-trust rule with its 8 tests, the local `clone_dir` and `rename_excl` helpers of `g1c_space.rs`). The product behaviour they sit next to is guarded elsewhere: `rename_excl_refuses_an_existing_name` and `link_exclusive_refuses_an_existing_name` in `core/src/clone/publish.rs`, the parity and swarm suites for clone equals plain Git. None of the 176 protects removal, cleanup, journal, recovery or crash safety of the product.

**Kept** (not part of the decision): `selected_set_reclaim_matches_the_free_space_delta_on_an_isolated_image`, `indexer`, `deps_seed`, `build`, `snapshots`, `swarm`, `metadata_scale`, `corpus_census`, `s2_idle_disk`, `mmap`, `physical.rs`, and the removable-volume lock half of `daemon/src/collect.rs` (owner: defer). **Raw data:** the data directories keep their Markdown summaries, scripts and `t1c/fixture`; each of the four archived directories has a `README.md` and an `ARCHIVED.sha256`. The 219 + 308 + 9 + 7 archived paths and their hashes were checked against the tag.

[unverified] Rewritten links: markdown links to deleted data files now point at the directory `README.md` (restore instructions), and links to deleted `.rs` files became plain text naming the tag. Backticked paths in old evidence prose were left as the historical record; they name files that now live only in a tag.

## 9. Three measurement suites and the demo removed (owner decision 2026-12-30)

`indexer`, `metadata_scale` and `snapshots` of the conformance crate (33 tests) and the whole demo crate (42 tests) left the main branch, with their tier lines. The rows above are the dated record. Where they are and how to restore them: [the archive record](archived/harnesses-and-demo-2026-12-30.md).
