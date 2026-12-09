# Test prune (owner order 2026-12-09)

Owner order, verbatim: "Stop doing tests on random strings that are flakey tests, remove any test that doesnt provide value."

Source tree: `main` at `58242bde`. Follows [ci-flake-audit.md](ci-flake-audit.md) (#459) and the follow-ups in #465. This file is the record of what was deleted, what was made deterministic, and what was kept on purpose.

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
| `conformance/tests/g1*_space.rs`, `g1e_*.rs`, `latency*.rs`, `metadata_scale.rs`, `corpus_census.rs`, `s2_idle_disk.rs`, `build.rs`, `swarm.rs` (the non-ignored tests) | KEEP, **owner call** | What is left is the harness's own arithmetic and parsing (`reduction_is_one_minus_the_ratio`, `sha256_matches_the_published_vectors`, sandbox-profile checks, summary parsing). Deterministic, so not flaky. They only serve the Gate 1 evidence runs (tier `extended`). Retiring the whole evidence harness is a larger decision for the owner, not a flake fix |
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

- Owner call: retire the Gate 1 evidence harness tests (section 4, `g1*`, `latency*` and the rest), or leave them in tier `extended`.
- Owner call: `selected_set_reclaim_matches_the_free_space_delta_on_an_isolated_image` (section 4).
- Not done: F1 to F4 of #465 (the sleeps that stay, the `PATH` in the Swift render tests, the `snapshots` free-space window).
