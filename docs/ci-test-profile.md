# Per-test profile of the Rust test suite

Measured 2026-12-07 on the worker machine (Apple Silicon, macOS, `nice -n 10`), one test per process, one at a time, `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1` as in CI, commit `54ae7fe`. Seconds are wall time of that process, including its start-up and any disk-image setup, so they add up to more than a parallel `cargo test` run. Cut ignored tests (run by hand) are listed as `ignored`. See [CI pipeline](ci.md#test-tiers-ci-5-2026-12-07) for how the tiers are used. Generated: do not edit by hand.

> **Removed 2026-12-09.** The re-share tests (`clone::reshare::tests::*`, the re-share recovery tests), the conformance `s2_idle_disk` and `mmap` suites, the ignored benchmarks and the npm `verify_tree` tests named below no longer exist; the code is kept at annotated tags ([what and how to restore](archived/core-retirements-2026-12-09.md)). The numbers are a dated measurement and are unchanged.


## cli bin:treepool

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `args::tests::bad_lines_are_usage_errors` | 0.0 | none | argument parsing | fast |
| `args::tests::doctor_and_coverage` | 0.0 | none | argument parsing | fast |
| `args::tests::global_flags_may_come_anywhere` | 0.0 | none | argument parsing | fast |
| `args::tests::help_and_version_win` | 0.0 | none | argument parsing | fast |
| `args::tests::release_purge_and_yes` | 0.0 | none | argument parsing | fast |
| `args::tests::repo_argument_is_optional` | 0.0 | none | argument parsing | fast |
| `args::tests::service_subcommands` | 0.0 | none | argument parsing | fast |
| `args::tests::shim_install_needs_a_directory` | 0.0 | none | argument parsing | fast |
| `args::tests::socket_forms` | 0.0 | none | argument parsing | fast |
| `client::tests::interpret_maps_a_typed_error` | 0.0 | none | daemon client | fast |
| `client::tests::interpret_rejects_an_empty_reply` | 0.0 | none | daemon client | fast |
| `client::tests::interpret_returns_the_result` | 0.0 | none | daemon client | fast |
| `error::tests::exit_codes_are_distinct_per_class` | 0.0 | none | error text | fast |
| `error::tests::not_running_says_it_is_normal_and_what_to_do` | 0.0 | none | error text | fast |
| `render::tests::bytes_use_decimal_units` | 0.0 | none | output rendering | fast |
| `render::tests::coverage_shows_the_pending_reason` | 0.0 | none | output rendering | fast |
| `render::tests::durations_are_short` | 0.0 | none | output rendering | fast |
| `render::tests::measured_space_shows_the_unmeasurable_slot` | 0.0 | none | output rendering | fast |
| `render::tests::missing_bytes_are_unknown_not_zero` | 0.0 | none | output rendering | fast |
| `render::tests::table_aligns_all_but_last_column` | 0.0 | none | output rendering | fast |
| `render::tests::the_wire_convention_for_space` | 0.0 | none | output rendering | fast |
| `render::tests::unmeasured_space_is_never_zero_bytes` | 0.0 | none | output rendering | fast |
| `service::tests::default_dir_is_under_temp_not_home` | 0.0 | none | service helpers | fast |
| `service::tests::paths_all_live_in_one_directory` | 0.0 | none | service helpers | fast |
| `shim::tests::conf_is_read_like_the_shim_reads_it` | 0.0 | none | shim install helper | fast |
| `shim::tests::quoting_survives_spaces_and_quotes` | 0.0 | none | shim install helper | fast |
| `shim::tests::relative_and_empty_path_entries_are_ignored` | 0.0 | none | shim install helper | fast |
| `tests::no_home_and_no_env_is_a_usage_error` | 0.0 | none | CLI unit tests | fast |
| `tests::socket_default_matches_the_daemon` | 0.0 | none | CLI unit tests | fast |
| `tests::socket_env_beats_home_default` | 0.0 | none | CLI unit tests | fast |

## cli test:commands

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `a_daemon_that_cannot_list_worktrees_leaves_a_clean_not_found` | 0.2 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `every_command_sends_the_golden_request` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `a_path_inside_a_linked_worktree_finds_its_repository` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `pause_resume_release_find_the_repository_by_id_name_or_path` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `unknown_repository_is_refused_before_any_change` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `ambiguous_name_asks_for_an_id` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `doctor_fails_on_a_protocol_mismatch_and_a_bad_registry` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `doctor_on_a_service_that_cannot_report_status_exits_5_not_4` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `doctor_reports_attention_and_exits_5` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `doctor_service_checks_all_clear_without_a_shim_needs_a_look` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `enroll_defaults_to_the_current_directory_and_sends_it_absolute` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `enroll_new_and_already_enrolled` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `enroll_not_a_repository_is_explained_and_exits_4` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `inventory_json_has_repos_and_worktrees` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `inventory_lists_every_repository_and_worktree` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `inventory_never_shows_missing_space_as_zero` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `inventory_with_no_repositories_says_how_to_start` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `json_errors_go_to_stdout_with_the_same_exit_code` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `not_implemented_from_an_older_daemon_is_explained` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `release_busy_keeps_the_repository_and_names_the_worktrees` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `release_low_space_and_resume_volume_unavailable_are_explained` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `resume_says_when_a_recheck_started` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `status_text_and_json` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `unreadable_replies_exit_1` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |

## cli test:not_running

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `missing_socket_is_explained_for_every_command` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `a_regular_file_at_the_socket_path_is_not_a_hang` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `doctor_reports_the_service_check_failed` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `json_mode_reports_not_running_as_json` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `stale_socket_file_counts_as_not_running` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |

## cli test:usage

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `usage_errors_exit_2_without_touching_the_socket` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `help_lists_every_command_and_exit_code` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |
| `version_names_the_product` | 0.0 | none (stub daemon, golden JSON) | CLI commands against the daemon contract | fast |

## cli test:ux1

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `service_start_runs_the_daemon_as_a_child_with_explained_paths_and_stop_ends_it` | 0.5 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `service_start_reports_a_daemon_that_exits_at_once` | 0.2 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `all_zero_space_is_not_measured_not_zero_bytes` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `doctor_checks_that_each_marker_matches_the_registry` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `doctor_fails_a_real_git_that_is_the_shim_or_missing` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `doctor_flags_a_shim_that_is_not_first_on_path` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `purge_asks_first_and_a_no_changes_nothing` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `purge_keeps_the_only_copy_of_a_conflicted_file` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `a_measured_row_with_nothing_unmeasurable_says_none` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `coverage_is_honest_when_nothing_was_observed` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `coverage_reports_counts_launchers_and_delegations` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `doctor_says_when_no_shim_is_installed_and_how_to_fix_it` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `doctor_without_a_service_still_checks_the_shim` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `measured_space_shows_shared_private_and_the_unmeasurable_column` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `plain_release_keeps_the_state_directory` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `purge_does_nothing_when_the_service_refuses_the_release` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `purge_ignores_empty_conflict_and_swap_directories` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `purge_keeps_unfinished_operation_records` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `purge_refuses_a_directory_that_is_not_a_git_directory` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `purge_will_not_follow_a_symlinked_state_directory` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `purge_with_yes_removes_only_the_state_directory` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `real_git_is_resolved_from_path_without_the_chosen_directory` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `service_start_explains_a_missing_daemon_and_a_too_long_directory` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `service_stop_leaves_a_stranger_alone` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `shim_install_copies_pins_and_prints_the_export_line` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `shim_install_json_names_what_it_did` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `shim_install_needs_a_directory_and_a_shim` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `shim_install_never_overwrites_a_foreign_git` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `shim_install_refuses_when_real_git_would_be_the_shim` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `shim_install_refuses_when_the_real_git_sits_beside_another_shim` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |
| `shim_install_without_any_git_says_so_and_writes_nothing` | 0.0 | none (stub daemon, golden JSON) | CLI user-experience flows (UX-1) | fast |

## conformance lib:treepool_conformance

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `runner::tests::subject_git_option_routes_only_the_subject_arm_through_the_program` | 18.7 | real Git (whole scenarios) | scenario runner: plain Git passes S1/S2 against itself, reports leak no content | clone |
| `swarm::tests::s5_catches_a_backend_whose_worktrees_share_files_by_name` | 17.2 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | clone |
| `runner::tests::git_progress_meter_timing_cannot_make_the_arms_differ` | 16.2 | real Git (whole scenarios) | scenario runner: plain Git passes S1/S2 against itself, reports leak no content | clone |
| `runner::tests::plain_git_passes_s1_against_itself` | 16.1 | real Git (whole scenarios) | scenario runner: plain Git passes S1/S2 against itself, reports leak no content | clone |
| `swarm::tests::s3_catches_a_backend_that_shows_a_half_built_worktree` | 10.2 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | clone |
| `runner::tests::plain_git_passes_s2_against_itself` | 9.8 | real Git (whole scenarios) | scenario runner: plain Git passes S1/S2 against itself, reports leak no content | clone |
| `swarm::tests::a_flagged_half_built_worktree_is_pending_until_complete_not_a_failure` | 7.5 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | clone |
| `fixtures::tests::same_seed_gives_identical_tree_hashes` | 5.8 | real Git (temp repos) | deterministic fixture generator (same seed, same tree) | fast |
| `fixtures::tests::different_seed_changes_the_tree` | 5.8 | real Git (temp repos) | deterministic fixture generator (same seed, same tree) | fast |
| `swarm::tests::a_flagged_half_built_worktree_still_fails_under_the_fail_policy` | 5.1 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | clone |
| `swarm::tests::an_unflagged_half_built_worktree_fails_even_while_pending_is_allowed` | 5.1 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | clone |
| `fixtures::tests::multi_revision_has_history_branches_a_merge_and_a_moving_main` | 3.7 | real Git (temp repos) | deterministic fixture generator (same seed, same tree) | fast |
| `fixtures::tests::history_is_secret_free_and_uses_a_fixed_identity` | 3.6 | real Git (temp repos) | deterministic fixture generator (same seed, same tree) | fast |
| `fixtures::tests::worktree_is_clean_and_head_matches` | 3.4 | real Git (temp repos) | deterministic fixture generator (same seed, same tree) | fast |
| `physical::tests::a_volume_already_detached_behind_its_back_drops_cleanly` | 3.1 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `runner::tests::a_git_step_that_fails_in_both_arms_is_a_trace_bug` | 3.0 | real Git (whole scenarios) | scenario runner: plain Git passes S1/S2 against itself, reports leak no content | clone |
| `fixtures::tests::writes_only_inside_the_given_dir` | 2.9 | real Git (temp repos) | deterministic fixture generator (same seed, same tree) | fast |
| `swarm::tests::the_slow_fill_double_never_overlaps_two_git_worktree_adds` | 2.8 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | clone |
| `runner::tests::report_never_carries_file_contents` | 2.3 | real Git (whole scenarios) | scenario runner: plain Git passes S1/S2 against itself, reports leak no content | clone |
| `fixtures::tests::small_files_standard_scale_matches_the_spike_shape` | 2.1 | real Git (temp repos) | deterministic fixture generator (same seed, same tree) | fast |
| `swarm::tests::the_leaky_double_never_overlaps_two_git_worktree_adds` | 2.0 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | clone |
| `oracle::tests::volume_delta_is_quiet_on_an_idle_image_despite_unrelated_churn` | 1.9 | disk image | plain-Git oracle and volume-delta measurement | fast |
| `physical::tests::free_space_delta_agrees_with_distinct_bytes_for_clones` | 1.9 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `oracle::tests::volume_delta_matches_a_large_write_despite_unrelated_churn` | 1.9 | disk image | plain-Git oracle and volume-delta measurement | fast |
| `physical::tests::is_mounted_tells_a_volume_from_a_directory_and_a_missing_path` | 1.7 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `oracle::tests::snapshot_does_not_write_the_index` | 1.6 | disk image | plain-Git oracle and volume-delta measurement | fast |
| `physical::tests::isolated_volume_is_mounted_and_detached_on_drop` | 1.5 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `oracle::tests::edit_stage_commit_change_the_expected_fields` | 1.5 | disk image | plain-Git oracle and volume-delta measurement | fast |
| `physical::tests::isolated_volume_is_detached_on_panic` | 1.5 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `swarm::tests::first_clean_status_sees_a_clean_and_a_dirty_worktree` | 1.4 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | clone |
| `physical::tests::detach_keeps_trying_while_the_volume_is_busy_within_its_budget` | 1.3 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `runner::tests::tampered_worktree_is_named_field_by_field` | 1.1 | real Git (whole scenarios) | scenario runner: plain Git passes S1/S2 against itself, reports leak no content | clone |
| `oracle::tests::allocation_comes_from_blocks_not_file_sizes` | 1.0 | disk image | plain-Git oracle and volume-delta measurement | fast |
| `oracle::tests::branch_switch_changes_only_branch` | 0.9 | disk image | plain-Git oracle and volume-delta measurement | fast |
| `runner::tests::mock_backend_fails_on_purpose` | 0.8 | real Git (whole scenarios) | scenario runner: plain Git passes S1/S2 against itself, reports leak no content | fast |
| `oracle::tests::untouched_worktree_is_clean_and_snapshots_repeat` | 0.7 | disk image | plain-Git oracle and volume-delta measurement | fast |
| `oracle::tests::untracked_files_are_captured_as_bytes` | 0.7 | disk image | plain-Git oracle and volume-delta measurement | fast |
| `fixtures::tests::build_heavy_really_builds_and_prints_the_expected_checksum` | 0.6 | real Git (temp repos) | deterministic fixture generator (same seed, same tree) | fast |
| `oracle::tests::linked_worktree_is_snapshotted_like_a_plain_one` | 0.6 | disk image | plain-Git oracle and volume-delta measurement | fast |
| `fixtures::tests::submodule_fixture_has_a_gitlink_and_a_relative_url` | 0.6 | real Git (temp repos) | deterministic fixture generator (same seed, same tree) | fast |
| `oracle::tests::jsonl_is_one_line_and_carries_no_file_contents` | 0.5 | disk image | plain-Git oracle and volume-delta measurement | fast |
| `physical::tests::detach_gives_up_after_its_budget_and_says_why` | 0.4 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `fixtures::tests::transforming_fixture_carries_transforming_attributes` | 0.3 | real Git (temp repos) | deterministic fixture generator (same seed, same tree) | fast |
| `physical::tests::detach_stops_when_a_failed_attempt_left_the_volume_unmounted_and_not_before` | 0.3 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `physical::tests::holders_of_names_a_process_with_a_file_open_under_the_mount` | 0.3 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `fixtures::git::tests::long_non_ascii_git_stderr_returns_an_error_not_a_panic` | 0.1 | real Git (temp repo) | fixture Git wrapper | fast |
| `swarm::tests::cpu_and_free_space_helpers_report_something` | 0.1 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | fast |
| `physical::tests::editing_a_clone_grows_distinct_by_the_edited_blocks` | 0.0 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `physical::tests::clone_shares_everything_and_distinct_equals_one_file` | 0.0 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `physical::tests::compressed_file_is_unmeasurable_not_zero` | 0.0 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `physical::tests::partial_block_edit_costs_one_copy_unit` | 0.0 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `physical::tests::sparse_file_is_unmeasurable` | 0.0 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `fixtures::git::tests::truncation_never_splits_a_multibyte_char` | 0.0 | real Git (temp repo) | fixture Git wrapper | fast |
| `fixtures::tests::refuses_a_non_empty_directory` | 0.0 | real Git (temp repos) | deterministic fixture generator (same seed, same tree) | fast |
| `physical::tests::account_of_nothing_is_zero` | 0.0 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `physical::tests::account_splits_shared_and_private` | 0.0 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `physical::tests::block_size_comes_from_the_filesystem` | 0.0 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `physical::tests::cohort_spans_several_trees_and_dedupes_hard_links` | 0.0 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `physical::tests::detach_treats_a_path_that_is_no_longer_a_mount_as_done` | 0.0 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `physical::tests::extent_set_merges_overlapping_adjacent_and_drops_empty` | 0.0 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `physical::tests::extent_set_union` | 0.0 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `physical::tests::extents_are_block_aligned_and_cover_the_file` | 0.0 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `physical::tests::failed_create_cleans_up_without_trying_to_detach` | 0.0 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `physical::tests::log2phys_layout_matches_the_kernel_struct` | 0.0 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `physical::tests::the_device_of_an_image_is_read_from_hdiutil_info` | 0.0 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `physical::tests::unmeasurable_files_do_not_disturb_other_totals` | 0.0 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `physical::tests::zero_length_and_missing_files_are_unmeasurable` | 0.0 | disk image | isolated-volume helper (mount, detach, drop) | fast |
| `runner::tests::bad_traces_are_rejected` | 0.0 | real Git (whole scenarios) | scenario runner: plain Git passes S1/S2 against itself, reports leak no content | fast |
| `runner::tests::bundled_traces_parse` | 0.0 | real Git (whole scenarios) | scenario runner: plain Git passes S1/S2 against itself, reports leak no content | fast |
| `runner::tests::default_options_leave_run_trace_unchanged` | 0.0 | real Git (whole scenarios) | scenario runner: plain Git passes S1/S2 against itself, reports leak no content | fast |
| `swarm::tests::a_delegation_is_a_bypass_under_its_reason_and_never_a_win` | 0.0 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | fast |
| `swarm::tests::a_dropped_log_line_is_detected` | 0.0 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | fast |
| `swarm::tests::a_timing_summary_has_separate_columns_and_a_correctness_summary_has_no_timings` | 0.0 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | fast |
| `swarm::tests::a_version_validates_and_any_tear_does_not` | 0.0 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | fast |
| `swarm::tests::arm_order_alternates_by_pair` | 0.0 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | fast |
| `swarm::tests::bundled_specs_parse` | 0.0 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | fast |
| `swarm::tests::invalid_specs_are_refused` | 0.0 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | fast |
| `swarm::tests::median_and_p95_use_nearest_rank_on_sorted_values` | 0.0 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | fast |
| `swarm::tests::missing_count_sees_a_half_built_tree` | 0.0 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | fast |
| `swarm::tests::mmap_writer_matches_its_model_on_a_plain_file` | 0.0 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | fast |
| `swarm::tests::winners_and_rejected_requests_are_never_pooled` | 0.0 | real Git, some disk image | swarm scenarios S3/S5 catch a bad backend | fast |
| `tests::crate_name_is_stable` | 0.0 | none | conformance crate unit tests | fast |
| `fixtures::tests::large_assets_standard_scale_matches_the_spike_shape` | n/a | real Git (temp repos) | hand-run measurement (ignored) | ignored |

## conformance test:alpha_e2e

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `the_alpha_flow_works_with_the_real_binaries` | 7.8 | real binaries + disk image | alpha flow end to end | clone |
| `the_forms_without_a_commit_are_created_by_clones_and_equal_plain_git` | 3.6 | real binaries + disk image | alpha flow end to end | clone |
| `the_shim_keeps_creating_through_clones_with_the_service_stopped` | 1.5 | real binaries + disk image | alpha flow end to end | clone |
| `without_a_running_service_git_works_and_the_cli_explains` | 0.8 | real binaries + disk image | alpha flow end to end | fast |

## conformance test:build

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `s6_ten_worktrees_with_a_shared_cache_that_copies` | 21.6 | disk image, build workload | S6 build workload on shared cache (measurement) | extended |
| `s6_ten_worktrees_with_a_shared_cache_that_clones` | 20.8 | disk image, build workload | S6 build workload on shared cache (measurement) | extended |
| `s6_ten_worktrees_without_a_cache` | 19.6 | disk image, build workload | S6 build workload on shared cache (measurement) | extended |
| `a_cache_that_ignores_the_sources_is_caught_as_a_stale_artifact` | 4.7 | disk image, build workload | S6 build workload on shared cache (measurement) | extended |
| `cache_is_shared_between_directories_never_stale_and_rejects_tampering` | 2.6 | disk image, build workload | S6 build workload on shared cache (measurement) | extended |
| `the_model_reproduces_the_fixtures_answer_and_notices_an_edit` | 1.0 | disk image, build workload | S6 build workload on shared cache (measurement) | extended |
| `a_stale_output_and_a_shared_inode_are_noticed` | 0.0 | disk image, build workload | S6 build workload on shared cache (measurement) | extended |
| `scenario_file_is_s6_at_ten_worktrees` | 0.0 | disk image, build workload | S6 build workload on shared cache (measurement) | extended |
| `the_summary_reads_a_record` | 0.0 | disk image, build workload | S6 build workload on shared cache (measurement) | extended |
| `record_1_12` | n/a | disk image, build workload | hand-run measurement (ignored) | ignored |
| `summarize_1_12` | n/a | disk image, build workload | hand-run measurement (ignored) | ignored |

## conformance test:corpus_census

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `on_fixtures::an_eligible_fixture_is_cloned_five_times_and_equals_plain_git` | 10.7 | real Git + disk image (fixtures); census_one ignored | corpus census harness (CORPUS-1) | extended |
| `on_fixtures::a_transforming_fixture_delegates_for_that_reason` | 3.0 | real Git + disk image (fixtures); census_one ignored | corpus census harness (CORPUS-1) | extended |
| `on_fixtures::a_submodule_fixture_delegates_for_that_reason_and_creates_nothing` | 3.0 | real Git + disk image (fixtures); census_one ignored | corpus census harness (CORPUS-1) | extended |
| `a_one_byte_difference_or_a_stray_file_is_reported_with_its_path` | 0.0 | real Git + disk image (fixtures); census_one ignored | corpus census harness (CORPUS-1) | extended |
| `gitignore_heavy_dirs_are_found_by_pattern_not_by_substring` | 0.0 | real Git + disk image (fixtures); census_one ignored | corpus census harness (CORPUS-1) | extended |
| `reasons_are_stored_as_variant_names_and_paths_are_scrubbed` | 0.0 | real Git + disk image (fixtures); census_one ignored | corpus census harness (CORPUS-1) | extended |
| `space_reading_is_signed_and_keeps_missing_numbers_missing` | 0.0 | real Git + disk image (fixtures); census_one ignored | corpus census harness (CORPUS-1) | extended |
| `tree_stats_reads_ls_tree_records` | 0.0 | real Git + disk image (fixtures); census_one ignored | corpus census harness (CORPUS-1) | extended |
| `census_one` | n/a | real Git + disk image (fixtures); census_one ignored | hand-run measurement (ignored) | ignored |

## conformance test:g1_space

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `a_one_byte_edit_keeps_the_size_and_the_text` | 0.0 | measurement harness (pure logic here; record_* ignored) | G1 space harness | extended |
| `a_reason_is_stored_as_its_variant_name_only` | 0.0 | measurement harness (pure logic here; record_* ignored) | G1 space harness | extended |
| `byte_hours_integrates_the_cost_over_time` | 0.0 | measurement harness (pure logic here; record_* ignored) | G1 space harness | extended |
| `reduction_is_one_minus_the_ratio_and_needs_something_to_divide` | 0.0 | measurement harness (pure logic here; record_* ignored) | G1 space harness | extended |
| `scrub_removes_the_original_path_and_name_and_caps_the_length` | 0.0 | measurement harness (pure logic here; record_* ignored) | G1 space harness | extended |
| `the_edit_file_is_the_first_small_plain_text_file_by_path` | 0.0 | measurement harness (pure logic here; record_* ignored) | G1 space harness | extended |
| `the_gap_between_arms_needs_the_noise_floor_to_be_quoted` | 0.0 | measurement harness (pure logic here; record_* ignored) | G1 space harness | extended |
| `the_map_file_is_read_as_label_class_path` | 0.0 | measurement harness (pure logic here; record_* ignored) | G1 space harness | extended |
| `the_volume_is_large_enough_for_the_copy_and_every_worktree` | 0.0 | measurement harness (pure logic here; record_* ignored) | G1 space harness | extended |
| `record_g1_line3` | n/a | measurement harness (pure logic here; record_* ignored) | hand-run measurement (ignored) | ignored |
| `record_g1_line4` | n/a | measurement harness (pure logic here; record_* ignored) | hand-run measurement (ignored) | ignored |

## conformance test:g1b_space

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `a_reason_is_stored_as_its_variant_name_only` | 0.0 | measurement harness (pure logic here) | G1b space harness | extended |
| `bytes_are_split_into_tracked_dependencies_and_output` | 0.0 | measurement harness (pure logic here) | G1b space harness | extended |
| `every_install_is_frozen_and_script_free` | 0.0 | measurement harness (pure logic here) | G1b space harness | extended |
| `reduction_is_one_minus_the_ratio_and_needs_something_to_divide` | 0.0 | measurement harness (pure logic here) | G1b space harness | extended |
| `scrub_removes_the_original_path_and_name_and_caps_the_length` | 0.0 | measurement harness (pure logic here) | G1b space harness | extended |
| `the_edit_file_is_the_first_build_input_under_the_prefix` | 0.0 | measurement harness (pure logic here) | G1b space harness | extended |
| `the_gap_between_arms_needs_the_noise_floor_to_be_quoted` | 0.0 | measurement harness (pure logic here) | G1b space harness | extended |
| `the_map_file_is_read_as_eight_columns` | 0.0 | measurement harness (pure logic here) | G1b space harness | extended |
| `the_volume_is_large_enough_for_the_copy_every_worktree_and_their_installs` | 0.0 | measurement harness (pure logic here) | G1b space harness | extended |
| `record_g1b` | n/a | measurement harness (pure logic here) | hand-run measurement (ignored) | ignored |
| `record_g1b_preflight` | n/a | measurement harness (pure logic here) | hand-run measurement (ignored) | ignored |

## conformance test:hooks_path

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `husky_v9_hooks_path_delegates_and_equals_plain_git` | 4.7 | real Git + clones | relative core.hooksPath parity (E26) | clone |
| `hooks_dir_with_a_non_executable_hook_is_cloned_and_equals_plain_git` | 4.6 | real Git + clones | relative core.hooksPath parity (E26) | clone |
| `the_trace_expects_the_clone_path_and_reads_the_hook_log` | 0.0 | real Git + clones | relative core.hooksPath parity (E26) | fast |

## conformance test:indexer

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `a_small_run_finds_both_burst_windows` | 12.1 | disk image (measurement) | indexer probe (E15) | extended |
| `unit::a_slow_snapshot_still_leaves_the_baseline_its_samples` | 1.4 | disk image (measurement) | indexer probe (E15) | extended |
| `unit::the_sampler_sees_a_cpu_burner_and_cuts_windows` | 0.7 | disk image (measurement) | indexer probe (E15) | extended |
| `unit::the_baseline_wait_gives_up_at_its_cap_and_does_not_pad_the_count` | 0.4 | disk image (measurement) | indexer probe (E15) | extended |
| `unit::cpu_time_formats` | 0.0 | disk image (measurement) | indexer probe (E15) | extended |
| `unit::deltas_count_new_processes_in_full_and_reused_ids_from_zero` | 0.0 | disk image (measurement) | indexer probe (E15) | extended |
| `unit::ps_lines_with_spaces_in_names_and_junk_lines` | 0.0 | disk image (measurement) | indexer probe (E15) | extended |
| `unit::the_gate_waits_then_gives_up_and_says_so` | 0.0 | disk image (measurement) | indexer probe (E15) | extended |
| `unit::the_summary_pairs_marker_runs_and_counts_noisy_ones` | 0.0 | disk image (measurement) | indexer probe (E15) | extended |
| `unit::the_test_binary_counts_as_harness_by_its_truncated_name` | 0.0 | disk image (measurement) | indexer probe (E15) | extended |
| `unit::window_takes_samples_after_start_through_end_only` | 0.0 | disk image (measurement) | indexer probe (E15) | extended |
| `record_e15` | n/a | disk image (measurement) | hand-run measurement (ignored) | ignored |
| `record_e15_probe` | n/a | disk image (measurement) | hand-run measurement (ignored) | ignored |
| `summarize_e15_data` | n/a | disk image (measurement) | hand-run measurement (ignored) | ignored |

## conformance test:latency

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `every_arm_makes_a_clean_worktree_in_both_shapes` | 3.8 | disk image (measurement) | latency harness (E1) | extended |
| `trust_rejects_a_path_without_an_entry_or_with_another_blob` | 1.5 | disk image (measurement) | latency harness (E1) | extended |
| `trust_rejects_a_racy_entry` | 1.5 | disk image (measurement) | latency harness (E1) | extended |
| `trusted_clone_of_a_dirty_source_never_returns_dirty_bytes_as_the_committed_blob` | 1.5 | disk image (measurement) | latency harness (E1) | extended |
| `trust_accepts_an_unchanged_old_file` | 1.4 | disk image (measurement) | latency harness (E1) | extended |
| `trust_rejects_a_changed_mode` | 1.4 | disk image (measurement) | latency harness (E1) | extended |
| `trust_rejects_a_dirty_source_with_new_content_and_size` | 1.4 | disk image (measurement) | latency harness (E1) | extended |
| `trust_rejects_a_same_size_edit_that_restores_the_mtime` | 1.4 | disk image (measurement) | latency harness (E1) | extended |
| `trusted_clone_drops_the_clone_when_the_source_changes_in_the_window` | 1.4 | disk image (measurement) | latency harness (E1) | extended |
| `clone_arm_worktree_equals_plain_git_tree` | 0.7 | disk image (measurement) | latency harness (E1) | extended |
| `fixture_is_deterministic_and_has_the_stated_size` | 0.5 | disk image (measurement) | latency harness (E1) | extended |
| `line2_limit_is_the_larger_of_the_two_allowances` | 0.0 | disk image (measurement) | latency harness (E1) | extended |
| `load_gate_gives_up_after_the_wait_and_marks_the_pair_not_settled` | 0.0 | disk image (measurement) | latency harness (E1) | extended |
| `load_gate_returns_at_once_when_quiet` | 0.0 | disk image (measurement) | latency harness (E1) | extended |
| `load_gate_treats_an_unreadable_load_as_not_settled` | 0.0 | disk image (measurement) | latency harness (E1) | extended |
| `load_gate_waits_for_the_load_to_fall` | 0.0 | disk image (measurement) | latency harness (E1) | extended |
| `spread_helpers` | 0.0 | disk image (measurement) | latency harness (E1) | extended |
| `record_e1_latency` | n/a | disk image (measurement) | hand-run measurement (ignored) | ignored |
| `record_e1_profile` | n/a | disk image (measurement) | hand-run measurement (ignored) | ignored |
| `record_e1_sample` | n/a | disk image (measurement) | hand-run measurement (ignored) | ignored |
| `record_e1_stages` | n/a | disk image (measurement) | hand-run measurement (ignored) | ignored |
| `summarize_e1` | n/a | disk image (measurement) | hand-run measurement (ignored) | ignored |

## conformance test:latency_cold

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `remount_keeps_the_data_and_the_mount_point_and_drop_detaches` | 1.9 | disk image (measurement) | cold latency harness (E17) | extended |
| `timing_lock_excludes_a_second_holder_and_releases_on_drop` | 0.0 | disk image (measurement) | cold latency harness (E17) | extended |
| `calibration_summary_reports_cold_over_warm` | 0.0 | disk image (measurement) | cold latency harness (E17) | extended |
| `cell_filter_parses_arm_and_temperature_pairs` | 0.0 | disk image (measurement) | cold latency harness (E17) | extended |
| `cell_order_has_all_four_cells_and_rotates_through_every_position` | 0.0 | disk image (measurement) | cold latency harness (E17) | extended |
| `line2_limit_is_the_larger_of_the_two_allowances` | 0.0 | disk image (measurement) | cold latency harness (E17) | extended |
| `load_gate_waits_then_gives_up_and_marks_not_settled` | 0.0 | disk image (measurement) | cold latency harness (E17) | extended |
| `read_all_counts_files_and_skips_the_named_directory` | 0.0 | disk image (measurement) | cold latency harness (E17) | extended |
| `shape_labels` | 0.0 | disk image (measurement) | cold latency harness (E17) | extended |
| `summary_has_warm_and_cold_columns_for_both_arms_and_the_ratios` | 0.0 | disk image (measurement) | cold latency harness (E17) | extended |
| `summary_keeps_noisy_cells_and_counts_them` | 0.0 | disk image (measurement) | cold latency harness (E17) | extended |
| `timing_lock_is_released_when_the_holder_panics` | 0.0 | disk image (measurement) | cold latency harness (E17) | extended |
| `volume_sizes_cover_the_large_shape_in_every_worktree` | 0.0 | disk image (measurement) | cold latency harness (E17) | extended |
| `record_e17_calibration` | n/a | disk image (measurement) | hand-run measurement (ignored) | ignored |
| `record_e17_latency` | n/a | disk image (measurement) | hand-run measurement (ignored) | ignored |
| `summarize_e17` | n/a | disk image (measurement) | hand-run measurement (ignored) | ignored |

## conformance test:metadata_scale

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `the_clone_arm_records_every_rung_shares_extents_and_costs_less` | 24.5 | disk image, many files (measurement) | metadata scale harness (E6-lite) | extended |
| `the_oracle_arm_records_every_rung_and_shares_nothing` | 11.6 | disk image, many files (measurement) | metadata scale harness (E6-lite) | extended |
| `arm_records_state_the_setup_and_the_load` | 11.5 | disk image, many files (measurement) | metadata scale harness (E6-lite) | extended |
| `a_step_slope_uses_the_difference_of_two_rungs` | 0.0 | disk image, many files (measurement) | metadata scale harness (E6-lite) | extended |
| `file_bodies_are_stable_unique_and_small` | 0.0 | disk image, many files (measurement) | metadata scale harness (E6-lite) | extended |
| `per_file_cost_needs_a_delta_above_the_floor_and_something_to_divide` | 0.0 | disk image, many files (measurement) | metadata scale harness (E6-lite) | extended |
| `the_floor_hides_a_small_delta_and_quotes_a_large_one` | 0.0 | disk image, many files (measurement) | metadata scale harness (E6-lite) | extended |
| `the_scale_constants_are_the_backlog_item` | 0.0 | disk image, many files (measurement) | metadata scale harness (E6-lite) | extended |
| `the_summary_applies_the_floor_and_pairs_the_arms` | 0.0 | disk image, many files (measurement) | metadata scale harness (E6-lite) | extended |
| `record_e6_lite` | n/a | disk image, many files (measurement) | hand-run measurement (ignored) | ignored |
| `summarize_e6_lite` | n/a | disk image, many files (measurement) | hand-run measurement (ignored) | ignored |

## conformance test:parity

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `s1_manual_flow_equals_plain_git_on_the_clone_arm` | 17.5 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `lifecycle` | 15.4 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `creation_cost_on_an_isolated_volume_clone_arm_against_plain_git` | 13.6 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `parallel` | 11.9 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `no_checkout` | 11.2 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `s2_restore_and_rewrite_equals_plain_git_on_the_clone_arm` | 10.1 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `other` | 9.7 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `build` | 6.5 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `source_group_difference_still_clones_with_the_destination_group` | 5.4 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `read_only_peer_file_gets_the_mode_plain_git_writes` | 5.3 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `hookfail` | 5.3 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `source_acl_does_not_reach_the_clone_and_the_file_is_still_shared` | 5.3 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `transforming_fixture_delegates_and_still_equals_plain_git` | 5.2 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `xattr_read_only_and_acl_together_leave_exactly_two_files_to_git` | 5.1 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `submodule_fixture_delegates_and_still_equals_plain_git` | 5.0 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `hook` | 4.8 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `dirty` | 4.8 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `reports_never_carry_file_contents` | 4.6 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `hidden` | 4.5 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `claude` | 4.4 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `disabled_dir_clones_with_hooks_overridden` | 4.4 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `xattr` | 4.4 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `clone_backend_passes_backend_contract_with_real_backend_options` | 4.2 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `disabled` | 4.1 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `filter` | 3.7 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `eol` | 3.3 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `a_rise_of_free_space_inside_a_window_is_a_negative_cost_not_a_panic` | 2.3 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `collision` | 2.1 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `a_case_that_expects_the_wrong_decision_fails_and_says_so` | 1.3 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | clone |
| `an_oracle_that_exits_unexpectedly_is_a_case_bug_not_a_pass` | 0.8 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | fast |
| `bad_cases_are_rejected` | 0.0 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | fast |
| `bundled_cases_are_the_fifteen_of_the_spike_in_order` | 0.0 | real Git + disk image (clone arm) | parity of the clone arm with plain Git, 15 spike cases | fast |
| `s2_disk_returns_toward_baseline_after_idle_reshare` | n/a | real Git + disk image (clone arm) | hand-run measurement (ignored) | ignored |

## conformance test:prune

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `a_really_unmounted_volume_behaves_like_the_renamed_directory` | 2.1 | real Git, one disk image | git prune on an offline volume (E13 evidence) | extended |
| `which_operations_restart_the_expiry_clock` | 0.8 | real Git, one disk image | git prune on an offline volume (E13 evidence) | extended |
| `a_lock_does_not_exclude_writes_it_only_guards_the_registration` | 0.5 | real Git, one disk image | git prune on an offline volume (E13 evidence) | extended |
| `a_locked_missing_path_cannot_be_registered_over_without_a_double_force` | 0.5 | real Git, one disk image | git prune on an offline volume (E13 evidence) | extended |
| `a_locked_worktree_survives_the_same_offline_period_with_its_state_intact` | 0.4 | real Git, one disk image | git prune on an offline volume (E13 evidence) | extended |
| `a_lock_stops_prune_and_gc_even_for_an_old_missing_worktree` | 0.4 | real Git, one disk image | git prune on an offline volume (E13 evidence) | extended |
| `auto_gc_does_nothing_on_a_small_repo_and_prunes_when_it_does_run` | 0.4 | real Git, one disk image | git prune on an offline volume (E13 evidence) | extended |
| `a_pruned_registration_loses_the_index_and_detached_head_and_does_not_come_back` | 0.4 | real Git, one disk image | git prune on an offline volume (E13 evidence) | extended |
| `expiry_follows_the_index_mtime_not_the_gitdir_file_and_not_the_offline_time` | 0.4 | real Git, one disk image | git prune on an offline volume (E13 evidence) | extended |
| `explicit_gc_prunes_with_the_default_three_month_expiry` | 0.4 | real Git, one disk image | git prune on an offline volume (E13 evidence) | extended |
| `a_user_lock_survives_a_second_lock_and_its_reason_is_readable` | 0.3 | real Git, one disk image | git prune on an offline volume (E13 evidence) | extended |
| `other_commands_do_not_prune` | 0.3 | real Git, one disk image | git prune on an offline volume (E13 evidence) | extended |
| `gc_worktree_prune_expire_never_keeps_old_missing_worktrees` | 0.3 | real Git, one disk image | git prune on an offline volume (E13 evidence) | extended |
| `an_empty_or_foreign_directory_at_the_path_is_prunable_too` | 0.3 | real Git, one disk image | git prune on an offline volume (E13 evidence) | extended |
| `gc_worktree_prune_expire_now_prunes_young_ones_too` | 0.3 | real Git, one disk image | git prune on an offline volume (E13 evidence) | extended |
| `missing_worktree_is_prunable_at_once_by_plain_prune` | 0.3 | real Git, one disk image | git prune on an offline volume (E13 evidence) | extended |
| `the_git_in_use_is_recorded` | 0.2 | real Git, one disk image | git prune on an offline volume (E13 evidence) | extended |

## conformance test:s2_idle_disk

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `lenient_experiment_reports_its_outcomes_and_keeps_every_file_intact` | 36.7 | disk image (measurement) | idle-disk return (1.7b) | extended |
| `idle_gate_override_is_labelled_and_keeps_every_file_intact` | 35.0 | disk image (measurement) | idle-disk return (1.7b) | extended |
| `off_arm_measures_the_work_and_nothing_returns_by_itself` | 31.1 | disk image (measurement) | idle-disk return (1.7b) | extended |
| `the_recorded_json_labels_the_arm_and_never_claims_a_pass` | 0.0 | disk image (measurement) | idle-disk return (1.7b) | extended |
| `record_s2_idle_disk` | n/a | disk image (measurement) | hand-run measurement (ignored) | ignored |

## conformance test:swarm

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `s4_conflicting_edits_stay_private_and_commits_equal_plain_git` | 22.5 | real Git + disk image, parallel | swarm S3 to S5 on the clone backend (1.8r) | extended |
| `s3_timing_run_has_the_observer_off` | 22.4 | real Git + disk image, parallel | swarm S3 to S5 on the clone backend (1.8r) | extended |
| `s5_parallel_writers_lose_no_write_and_leak_nothing` | 21.7 | real Git + disk image, parallel | swarm S3 to S5 on the clone backend (1.8r) | extended |
| `s3_burst_at_ten_worktrees_is_correct_and_reports_winners_and_rejected_apart` | 12.4 | real Git + disk image, parallel | swarm S3 to S5 on the clone backend (1.8r) | extended |
| `rival_requests_give_one_winner_and_clear_errors_for_the_rest` | 10.2 | real Git + disk image, parallel | swarm S3 to S5 on the clone backend (1.8r) | extended |
| `clone_backend_passes_backend_contract_with_real_backend_options` | 3.8 | real Git + disk image, parallel | swarm S3 to S5 on the clone backend (1.8r) | extended |
| `record_1_8r` | n/a | real Git + disk image, parallel | hand-run measurement (ignored) | ignored |
| `summarize_1_8r` | n/a | real Git + disk image, parallel | hand-run measurement (ignored) | ignored |

## core lib:treepool_core

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `clone::reshare::tests::adversarial_writers_never_lose_a_write` | 70.5 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::recovery::tests::a_reshare_batch_killed_at_each_step_recovers_twice_with_no_byte_lost` | 16.2 | real Git (kill at every step) | crash recovery from the journal | clone |
| `clone::backend::tests::a_process_killed_at_any_step_of_a_hidden_creation_leaves_a_recoverable_state` | 14.7 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::recovery::tests::a_creation_killed_at_every_step_recovers_hidden` | 13.7 | real Git (kill at every step) | crash recovery from the journal | clone |
| `clone::recovery::tests::a_creation_killed_at_every_step_recovers_in_place` | 11.2 | real Git (kill at every step) | crash recovery from the journal | clone |
| `clone::backend::tests::a_really_full_volume_fails_the_append_cleanly` | 9.9 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::backend::tests::a_burst_of_distinct_requests_all_succeed_and_equal_plain_git` | 8.9 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::backend::tests::the_early_writer_trace_parses_and_both_modes_equal_plain_git_after_the_edits` | 7.9 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::backend::tests::passes_backend_contract_with_real_backend_options` | 6.9 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::backend::tests::a_clean_aged_source_with_a_normalized_file_still_gets_the_committed_bytes` | 6.8 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::reshare::tests::a_hold_that_stays_is_still_reported_after_every_attempt` | 6.5 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::backend::tests::a_dirty_aged_source_never_leaks_its_bytes_into_the_new_worktree` | 6.5 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::backend::tests::a_process_killed_between_or_inside_any_step_is_never_reported_complete` | 6.5 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::backend::tests::a_clean_aged_source_of_many_files_equals_plain_git` | 6.1 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::reshare::tests::the_default_policy_either_shares_or_refuses_cleanly` | 5.9 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::reshare::tests::disk_full_while_staging_the_copy_leaves_the_original` | 5.5 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::reshare::tests::a_write_through_a_handle_opened_before_the_swap_undoes_the_swap` | 5.4 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::recovery::tests::a_file_somebody_holds_open_is_never_unlinked_by_recovery` | 5.4 | real Git (kill at every step) | crash recovery from the journal | clone |
| `clone::reshare::tests::resharing_returns_the_duplicated_bytes_to_the_volume` | 5.3 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::eligibility::tests::each_transforming_attribute_is_recognised_on_its_own` | 4.7 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::backend::tests::an_early_editor_save_is_never_overwritten` | 4.5 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::eligibility::tests::relative_hooks_path_variants_equal_plain_git` | 3.7 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::backend::tests::a_source_side_clean_filter_is_seen_by_eligibility_and_delegated` | 3.5 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::backend::tests::interruption_keeps_user_data_and_leaves_a_recoverable_visible_state` | 3.5 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::reshare::tests::a_hold_that_goes_away_costs_one_fresh_fixture_not_a_failure` | 3.5 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::recovery::tests::a_branch_creation_killed_midway_recovers_with_one_registration_and_one_branch` | 3.5 | real Git (kill at every step) | crash recovery from the journal | clone |
| `clone::reshare::tests::a_refusal_before_the_swap_is_retried_not_judged_in_the_held_writer_scenario` | 3.4 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::backend::tests::creation_costs_far_less_disk_than_a_copy_on_an_isolated_volume` | 3.1 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::backend::tests::an_early_staged_change_is_never_reset` | 3.1 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::backend::tests::disk_full_mid_creation_is_recoverable_and_visible` | 2.8 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::reshare::tests::a_forked_child_that_has_not_exec_d_yet_makes_the_file_look_held_then_not` | 2.8 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::reshare::tests::a_write_just_before_the_original_is_deleted_is_caught` | 2.8 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::reshare::tests::when_both_copies_are_held_both_are_kept` | 2.7 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `space::measure::tests::trees_on_different_volumes_are_measured_separately` | 2.7 | disk image | shared and private byte measurement | fast |
| `clone::reshare::tests::an_unflushed_store_through_a_closed_descriptor_mapping_is_not_lost` | 2.7 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::reshare::tests::a_change_that_hides_its_timestamps_is_caught_by_rehashing_the_original` | 2.6 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::backend::tests::a_rise_of_free_space_inside_a_window_is_a_negative_cost_not_a_panic` | 2.6 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `classify::merge::tests::new_branch_at_old_commit_is_included_but_never_advanced` | 2.5 | real Git (temp repos) | merged/unmerged classification | fast |
| `clone::reshare::tests::files_without_an_identical_base_are_skipped_with_the_right_reason` | 2.4 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::recovery::tests::a_reshare_that_never_swapped_anything_recovers_to_a_closed_record` | 2.3 | real Git (kill at every step) | crash recovery from the journal | clone |
| `clone::reshare::tests::a_batch_shares_every_file_in_one_swap_and_one_verify_step` | 2.3 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::reshare::tests::executable_files_keep_their_mode` | 2.2 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::reshare::tests::the_kept_original_is_invisible_to_git_while_a_batch_is_in_flight` | 2.2 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::reshare::tests::a_held_file_handle_is_seen_by_the_real_detector` | 2.2 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::reshare::tests::deleting_the_new_copy_outside_the_service_loses_nothing` | 2.2 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::recovery::tests::an_edit_in_a_swapped_file_keeps_both_copies_and_the_rest_settle` | 2.2 | real Git (kill at every step) | crash recovery from the journal | clone |
| `clone::backend::tests::spaces_unicode_and_collisions_in_names_equal_plain_git` | 2.2 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `git::command::tests::a_child_that_ignores_sigterm_is_killed_after_the_grace_period` | 2.2 | real Git | git child runner, timeouts, signals | fast |
| `classify::merge::tests::stale_remote_downgrades_negative_to_unknown_but_keeps_positive` | 2.2 | real Git (temp repos) | merged/unmerged classification | fast |
| `clone::reshare::tests::resharing_refreshes_the_index_so_reset_hard_keeps_the_sharing` | 2.1 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::reshare::tests::the_operation_record_lists_the_files_of_the_batch` | 2.1 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::recovery::tests::git_worktree_remove_outside_the_service_leaves_nothing_to_recover` | 2.1 | real Git (kill at every step) | crash recovery from the journal | clone |
| `clone::reshare::tests::a_handle_on_the_new_copy_is_never_orphaned` | 2.1 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::reshare::tests::conflict_copies_are_kept_outside_the_worktree` | 2.1 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::reshare::tests::deleting_the_new_copy_after_the_original_was_edited_restores_the_edit` | 2.1 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::backend::tests::a_file_saved_where_a_directory_is_needed_is_preserved` | 2.1 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::recovery::tests::a_removed_file_keeps_the_kept_original` | 2.1 | real Git (kill at every step) | crash recovery from the journal | clone |
| `clone::reshare::tests::a_write_to_the_new_copy_is_kept` | 2.1 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::reshare::tests::removing_the_worktree_mid_swap_does_not_touch_anything_else` | 2.1 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::reshare::tests::both_copies_changed_is_a_conflict_that_keeps_both_and_names_the_newer` | 2.1 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::reshare::tests::a_branch_switch_replacing_the_file_mid_swap_is_not_overwritten` | 2.0 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::reshare::tests::a_rewritten_copy_is_shared_again_and_nothing_is_left_behind` | 2.0 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::reshare::tests::removing_the_original_by_name_outside_the_service_keeps_the_shared_copy_correct` | 2.0 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `clone::reshare::tests::two_operations_on_one_view_never_overlap` | 2.0 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `space::inventory::tests::selected_set_reclaim_matches_the_free_space_delta_on_an_isolated_image` | 2.0 | some disk images | reclaim inventory and estimates | fast |
| `classify::merge::tests::integrated_branch_is_included_and_advanced` | 1.8 | real Git (temp repos) | merged/unmerged classification | fast |
| `clone::eligibility::tests::checkout_transforming_config_delegates` | 1.7 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::backend::tests::a_sibling_created_from_a_worktree_with_collisions_still_equals_plain_git` | 1.7 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::backend::tests::colliding_names_of_different_sizes_or_kinds_equal_plain_git` | 1.7 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::probe::tests::exfat_image_is_unsupported_not_apfs` | 1.6 | disk image | volume probe (APFS, exFAT) | fast |
| `clone::backend::tests::created_worktree_equals_plain_git_and_leaves_no_scaffolding` | 1.6 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `classify::merge::tests::remote_target_never_fetched_has_unknown_freshness_and_downgrades` | 1.6 | real Git (temp repos) | merged/unmerged classification | fast |
| `classify::merge::tests::squash_merged_branch_is_not_confirmed_with_explanation` | 1.6 | real Git (temp repos) | merged/unmerged classification | fast |
| `space::measure::tests::blocks_shared_only_inside_one_worktree_count_as_its_private_bytes` | 1.5 | disk image | shared and private byte measurement | fast |
| `space::measure::tests::clones_report_shared_and_private_equal_to_the_oracle_on_an_isolated_volume` | 1.5 | disk image | shared and private byte measurement | fast |
| `space::measure::tests::symlinks_are_not_followed_out_of_the_tree` | 1.5 | disk image | shared and private byte measurement | fast |
| `clone::primitive::tests::case_only_directory_collision_is_rejected` | 1.5 | some disk images | clone primitive (clonefile) on APFS | fast |
| `classify::merge::tests::pushed_only_branch_is_not_confirmed_against_fresh_target` | 1.5 | real Git (temp repos) | merged/unmerged classification | fast |
| `space::inventory::tests::duplicate_owner_ids_and_mixed_volumes_are_errors` | 1.5 | some disk images | reclaim inventory and estimates | fast |
| `clone::probe::tests::other_apfs_volume_is_supported_alone_but_cross_volume_as_a_pair` | 1.5 | disk image | volume probe (APFS, exFAT) | fast |
| `space::measure::tests::a_worktree_nested_in_another_is_not_counted_twice` | 1.4 | disk image | shared and private byte measurement | fast |
| `classify::merge::tests::explicit_target_missing_is_unknown_with_name` | 1.4 | real Git (temp repos) | merged/unmerged classification | fast |
| `clone::probe::tests::detached_volume_path_is_volume_offline_and_nothing_is_created` | 1.4 | disk image | volume probe (APFS, exFAT) | fast |
| `clone::primitive::tests::case_only_file_collision_is_rejected_and_first_name_is_kept` | 1.4 | some disk images | clone primitive (clonefile) on APFS | fast |
| `space::measure::tests::a_missing_root_is_not_measured_and_does_not_hide_the_others` | 1.4 | disk image | shared and private byte measurement | fast |
| `clone::recovery::tests::records_name_what_they_work_on` | 1.4 | real Git (kill at every step) | crash recovery from the journal | clone |
| `clone::backend::tests::concurrent_requests_for_one_branch_name_have_one_winner_and_clear_errors` | 1.4 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::reshare::tests::a_holder_found_before_the_swap_means_nothing_is_swapped` | 1.4 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `classify::merge::tests::local_target_without_remote_is_usable_and_flagged` | 1.4 | real Git (temp repos) | merged/unmerged classification | fast |
| `clone::probe::tests::pair_reports_the_destination_problem_when_it_is_not_apfs` | 1.4 | disk image | volume probe (APFS, exFAT) | fast |
| `clone::backend::tests::concurrent_requests_for_one_path_have_one_winner` | 1.3 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::probe::tests::hfs_image_is_unsupported_not_apfs` | 1.3 | disk image | volume probe (APFS, exFAT) | fast |
| `clone::reshare::tests::a_store_through_a_writable_mapping_with_a_closed_descriptor_is_not_lost` | 1.3 | real Git + disk image | re-share of diverged files (item 1.10) | clone |
| `classify::merge::tests::assessment_never_writes_the_repository` | 1.3 | real Git (temp repos) | merged/unmerged classification | fast |
| `clone::eligibility::tests::hooks_that_cannot_be_resolved_delegate` | 1.2 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::backend::tests::hidden_creation_keeps_the_final_name_unused_until_the_worktree_is_complete` | 1.2 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::eligibility::tests::tracked_symlink_hook_under_a_relative_hooks_path_delegates` | 1.2 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `classify::merge::tests::remote_merged_elsewhere_looks_unmerged_until_fetched` | 1.2 | real Git (temp repos) | merged/unmerged classification | fast |
| `clone::backend::tests::new_branch_from_a_remote_ref_gets_tracking_like_plain_git` | 1.1 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `clone::eligibility::tests::relative_hooks_path_with_tracked_hook_delegates_and_non_hooks_do_not` | 1.1 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::recovery::tests::an_edit_saved_before_recovery_is_kept_and_reported_until_the_owner_resolves_it` | 1.1 | real Git (kill at every step) | crash recovery from the journal | clone |
| `classify::merge::tests::shallow_history_hides_negative_but_not_positive` | 1.1 | real Git (temp repos) | merged/unmerged classification | fast |
| `clone::backend::tests::two_restarts_leave_every_unfinished_creation_visible_and_replayable` | 1.1 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `space::inventory::tests::work_is_linear_in_views_not_quadratic` | 1.1 | some disk images | reclaim inventory and estimates | fast |
| `clone::backend::tests::an_early_editor_save_over_a_published_file_is_kept_as_an_edit` | 1.1 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | clone |
| `classify::merge::tests::fresh_clone_of_a_quiet_repository_is_not_stale` | 1.0 | real Git (temp repos) | merged/unmerged classification | fast |
| `clone::backend::tests::inspect_shared_bytes_agree_with_the_independent_extent_measure` | 1.0 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::recovery::tests::a_worktree_removed_outside_the_service_is_rolled_back_without_deleting_anything_else` | 0.9 | real Git (kill at every step) | crash recovery from the journal | fast |
| `classify::merge::tests::detached_commit_included_has_unknown_branch_history` | 0.9 | real Git (temp repos) | merged/unmerged classification | fast |
| `clone::recovery::tests::a_name_taken_during_a_hidden_build_is_kept_and_the_finished_tree_waits` | 0.9 | real Git (kill at every step) | crash recovery from the journal | fast |
| `clone::eligibility::tests::premise_relative_hooks_path_is_resolved_from_the_invoking_worktree_top` | 0.9 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::reshare::tests::stale_expectations_and_non_candidates_are_refused` | 0.9 | real Git + disk image | re-share of diverged files (item 1.10) | fast |
| `clone::recovery::tests::two_recoveries_at_once_settle_the_operation_once` | 0.8 | real Git (kill at every step) | crash recovery from the journal | fast |
| `clone::backend::tests::reshare_candidates_are_real_files_and_reshare_checks_the_expectation` | 0.8 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::recovery::tests::a_hidden_tree_whose_move_was_cut_in_half_is_repaired_and_finished` | 0.8 | real Git (kill at every step) | crash recovery from the journal | fast |
| `clone::backend::tests::every_creation_entry_record_and_marker_is_synced` | 0.8 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::eligibility::tests::husky_v9_generated_ignored_hooks_dir_delegates` | 0.8 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::backend::tests::a_rejected_clone_that_cannot_be_removed_never_travels_with_its_directory` | 0.8 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::recovery::tests::a_full_journal_during_recovery_is_an_error_and_the_retry_finishes` | 0.8 | real Git (kill at every step) | crash recovery from the journal | fast |
| `clone::recovery::tests::an_operation_running_in_this_process_is_never_recovered_under_it` | 0.8 | real Git (kill at every step) | crash recovery from the journal | fast |
| `clone::backend::tests::an_unparsable_operation_record_is_surfaced_as_unknown_never_dropped` | 0.8 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::eligibility::tests::relative_hooks_path_is_read_from_the_invoking_directory_not_the_new_worktree` | 0.8 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::recovery::tests::an_edit_made_after_the_tree_was_complete_is_kept_and_the_creation_finishes` | 0.8 | real Git (kill at every step) | crash recovery from the journal | fast |
| `clone::reshare::tests::transformed_files_and_hard_links_are_skipped` | 0.8 | real Git + disk image | re-share of diverged files (item 1.10) | fast |
| `clone::backend::tests::release_keeps_the_worktree_usable_with_plain_git` | 0.7 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::reshare::tests::a_busy_or_unreadable_worktree_is_never_touched` | 0.7 | real Git + disk image | re-share of diverged files (item 1.10) | fast |
| `clone::reshare::tests::a_symlink_is_not_a_regular_file` | 0.7 | real Git + disk image | re-share of diverged files (item 1.10) | fast |
| `clone::recovery::tests::a_missing_parent_may_be_an_offline_volume_and_is_never_a_deletion_cue` | 0.7 | real Git (kill at every step) | crash recovery from the journal | fast |
| `clone::backend::tests::a_sparse_tracked_file_is_unmeasurable_and_in_no_other_number` | 0.7 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::backend::tests::inspect_refuses_unknown_and_foreign_views` | 0.7 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::eligibility::tests::submodule_fixture_delegates` | 0.7 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::recovery::tests::a_staged_change_saved_before_recovery_is_never_reset` | 0.7 | real Git (kill at every step) | crash recovery from the journal | fast |
| `clone::reshare::tests::lenient_policy_alone_is_unknown_on_this_machine` | 0.7 | real Git + disk image | re-share of diverged files (item 1.10) | fast |
| `clone::backend::tests::a_full_volume_on_the_batch_record_skips_every_item_untouched` | 0.7 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::backend::tests::a_journal_failure_before_registration_leaves_nothing_behind` | 0.7 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::recovery::tests::a_half_written_file_is_never_overwritten_or_guessed_complete` | 0.7 | real Git (kill at every step) | crash recovery from the journal | fast |
| `clone::backend::tests::a_hard_linked_unmeasurable_file_counts_once` | 0.6 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::recovery::tests::a_creation_that_died_after_its_finish_body_is_closed_from_the_journal` | 0.6 | real Git (kill at every step) | crash recovery from the journal | fast |
| `clone::reshare::tests::an_inconclusive_scan_before_the_swap_touches_nothing` | 0.6 | real Git + disk image | re-share of diverged files (item 1.10) | fast |
| `clone::backend::tests::zero_length_files_are_not_in_the_unmeasurable_slot` | 0.6 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::eligibility::tests::partial_clone_delegates_by_config_and_by_a_real_filtered_clone` | 0.6 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::backend::tests::estimate_reclaim_is_the_private_bytes_of_the_view` | 0.6 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `classify::merge::tests::unknown_head_and_non_repository_are_explained_not_panics` | 0.6 | real Git (temp repos) | merged/unmerged classification | fast |
| `clone::recovery::tests::a_tampered_record_cannot_reach_outside_the_worktree` | 0.6 | real Git (kill at every step) | crash recovery from the journal | fast |
| `clone::backend::tests::a_half_built_worktree_is_never_chosen_as_a_clone_source` | 0.6 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::backend::tests::a_name_taken_during_a_hidden_build_is_never_replaced` | 0.6 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::eligibility::tests::invocation_flags_flow_through_gather` | 0.6 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::recovery::tests::a_stale_index_lock_is_reported_not_removed` | 0.6 | real Git (kill at every step) | crash recovery from the journal | fast |
| `clone::backend::tests::recover_reports_from_the_journal_without_guessing` | 0.5 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::backend::tests::trait_create_view_matches_create` | 0.5 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::backend::tests::index_stat_data_is_fresh_when_creation_returns` | 0.5 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::backend::tests::journal_records_every_step_as_intent_then_done` | 0.5 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::backend::tests::trait_create_view_returns_a_typed_delegation` | 0.5 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::eligibility::tests::linked_worktree_as_the_source_uses_the_shared_hooks_dir` | 0.5 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `git::tree::tests::read_tree_into_refuses_real_indexes_and_relative_paths` | 0.5 | real Git | tree walking | fast |
| `clone::eligibility::tests::any_registered_worktree_that_would_run_the_hook_makes_the_request_delegate` | 0.5 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::eligibility::tests::enabled_post_checkout_hook_delegates_other_hooks_do_not` | 0.5 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::eligibility::tests::attributes_from_the_commit_not_the_working_tree_decide` | 0.5 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::backend::tests::a_journal_failure_after_registration_keeps_a_pending_worktree_that_recover_flags` | 0.4 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::recovery::tests::a_damaged_journal_is_an_error_and_nothing_is_touched` | 0.4 | real Git (kill at every step) | crash recovery from the journal | fast |
| `git::rev::tests::ancestry_true_false_same_and_unknown` | 0.4 | real Git | revision parsing | fast |
| `clone::backend::tests::transforming_attributes_delegate_without_mutation` | 0.4 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::backend::tests::forwarded_dash_c_values_reach_the_eligibility_check` | 0.4 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::eligibility::tests::transforming_fixture_delegates_and_names_only_the_transformed_paths` | 0.4 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::backend::tests::an_occupied_destination_fails_visibly_and_keeps_what_is_there` | 0.4 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::eligibility::tests::hooks_path_absolute_is_followed_and_replaces_the_default_dir` | 0.4 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::eligibility::tests::premise_post_checkout_runs_on_add_but_not_with_no_checkout` | 0.4 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::eligibility::tests::text_auto_everywhere_stays_eligible` | 0.4 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `git::tree::tests::read_tree_into_fills_a_private_index_only` | 0.4 | real Git | tree walking | fast |
| `clone::eligibility::tests::gather_describes_the_requested_commit_not_the_checkout` | 0.4 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `git::status::tests::conflicts_are_unmerged` | 0.4 | real Git | status parsing | fast |
| `clone::eligibility::tests::sparse_repository_delegates` | 0.4 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::backend::tests::recover_never_calls_a_step_done_without_a_next_intent_complete` | 0.3 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `git::status::tests::unborn_and_detached_heads` | 0.3 | real Git | status parsing | fast |
| `git::command::tests::caller_git_dir_and_work_tree_are_ignored_end_to_end` | 0.3 | real Git | git child runner, timeouts, signals | fast |
| `git::rev::tests::repo_paths_main_linked_and_bare` | 0.3 | real Git | revision parsing | fast |
| `clone::backend::tests::a_start_point_that_moved_since_the_shim_resolved_it_delegates` | 0.3 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::backend::tests::invalid_requests_are_refused_before_any_mutation` | 0.3 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `git::status::tests::gitlink_changes_set_submodule_state` | 0.3 | real Git | status parsing | fast |
| `git::status::tests::non_utf8_paths_survive_byte_for_byte` | 0.3 | real Git | status parsing | fast |
| `git::worktree::tests::lists_main_detached_branch_locked_and_prunable` | 0.3 | real Git | worktree listing | fast |
| `clone::backend::tests::repository_without_a_checkout_to_share_with_delegates` | 0.3 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::backend::tests::unsupported_flags_delegate_without_mutation` | 0.3 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::recovery::tests::an_operation_whose_owner_is_still_running_is_left_alone` | 0.3 | real Git (kill at every step) | crash recovery from the journal | fast |
| `git::status::tests::untracked_modes_and_ignored_off_by_default` | 0.3 | real Git | status parsing | fast |
| `clone::backend::tests::enabled_post_checkout_hook_delegates` | 0.3 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::eligibility::tests::plain_repository_is_eligible_and_clone_set_is_regular_files_with_blob_ids` | 0.3 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `git::rev::tests::unknown_or_non_commit_is_none` | 0.3 | real Git | revision parsing | fast |
| `clone::eligibility::tests::unreadable_repository_is_an_error_not_an_eligible_answer` | 0.3 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `git::attr::tests::tree_source_reads_the_given_commit` | 0.3 | real Git | attribute reading | fast |
| `git::rev::tests::resolves_head_branch_tag_and_abbreviation` | 0.3 | real Git | revision parsing | fast |
| `git::tree::tests::ls_tree_lists_files_modes_symlinks_and_gitlinks` | 0.3 | real Git | tree walking | fast |
| `clone::recovery::tests::a_swap_directory_without_a_record_follows_the_owner_rule` | 0.3 | real Git (kill at every step) | crash recovery from the journal | fast |
| `git::status::tests::upstream_and_ahead_behind` | 0.3 | real Git | status parsing | fast |
| `git::worktree::tests::lock_without_reason_and_bare_repo` | 0.3 | real Git | worktree listing | fast |
| `clone::eligibility::tests::info_attributes_are_honoured` | 0.3 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::recovery::tests::a_recycled_process_id_is_not_an_owner` | 0.3 | real Git (kill at every step) | crash recovery from the journal | fast |
| `git::status::tests::modified_staged_untracked_and_ignored` | 0.3 | real Git | status parsing | fast |
| `clone::eligibility::tests::promisor_pack_marker_alone_counts_as_partial` | 0.3 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::recovery::tests::a_record_that_cannot_be_read_is_reported_and_kept` | 0.3 | real Git (kill at every step) | crash recovery from the journal | fast |
| `git::config::tests::reads_local_values_last_wins_and_multi_values` | 0.3 | real Git | config reading | fast |
| `git::config::tests::worktree_scope_is_reported_for_linked_worktrees` | 0.3 | real Git | config reading | fast |
| `git::config::tests::booleans_and_bare_keys` | 0.2 | real Git | config reading | fast |
| `classify::merge::tests::no_target_anywhere_is_unknown` | 0.2 | real Git (temp repos) | merged/unmerged classification | fast |
| `git::tree::tests::read_tree_into_ignores_a_caller_git_index_file` | 0.2 | real Git | tree walking | fast |
| `git::rev::tests::git_path_is_per_worktree` | 0.2 | real Git | revision parsing | fast |
| `git::tree::tests::ls_tree_is_rooted_even_from_a_subdirectory_and_rejects_bad_input` | 0.2 | real Git | tree walking | fast |
| `git::worktree::tests::works_from_inside_a_linked_worktree` | 0.2 | real Git | worktree listing | fast |
| `git::attr::tests::many_paths_do_not_deadlock_the_pipes` | 0.2 | real Git | attribute reading | fast |
| `git::command::tests::a_run_with_a_cancel_token_that_is_never_set_behaves_as_before` | 0.2 | real Git | git child runner, timeouts, signals | fast |
| `git::config::tests::global_config_is_seen_by_default_handle_but_not_by_scrubbed_one` | 0.2 | real Git | config reading | fast |
| `git::status::tests::renamed_entry_carries_original_path` | 0.2 | real Git | status parsing | fast |
| `clone::backend::tests::the_journal_name_is_flushed_even_if_the_first_append_failed` | 0.2 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::recovery::tests::a_repository_that_never_ran_an_operation_recovers_to_nothing` | 0.2 | real Git (kill at every step) | crash recovery from the journal | fast |
| `git::attr::tests::reports_set_unset_value_and_unspecified` | 0.2 | real Git | attribute reading | fast |
| `git::command::tests::a_cancel_kills_the_child_and_everything_it_started` | 0.2 | real Git | git child runner, timeouts, signals | fast |
| `git::config::tests::includes_are_resolved` | 0.2 | real Git | config reading | fast |
| `git::status::tests::clean_repo_reports_branch_and_no_entries` | 0.2 | real Git | status parsing | fast |
| `clone::backend::tests::a_full_volume_on_append_is_reported_and_leaves_the_journal_whole` | 0.2 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::backend::tests::a_torn_tail_is_ignored_even_if_it_parses_and_never_hides_earlier_entries` | 0.2 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::backend::tests::damage_in_the_middle_is_rejected_including_bytes_that_are_not_utf8` | 0.2 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `git::status::tests::status_leaves_the_index_file_untouched` | 0.2 | real Git | status parsing | fast |
| `clone::backend::tests::a_torn_journal_tail_is_ignored_and_the_next_append_starts_a_new_line` | 0.2 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::backend::tests::probe_reports_the_volume` | 0.2 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `git::attr::tests::cached_ignores_unstaged_working_tree_edits` | 0.2 | real Git | attribute reading | fast |
| `git::command::tests::a_cancel_on_the_handle_stops_every_run_and_runs_in_a_group` | 0.2 | real Git | git child runner, timeouts, signals | fast |
| `git::command::tests::a_run_without_a_token_stays_in_the_callers_process_group` | 0.2 | real Git | git child runner, timeouts, signals | fast |
| `clone::backend::tests::unsupported_volume_is_reported_by_probe_not_hidden` | 0.2 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `git::attr::tests::empty_input_runs_nothing_and_option_like_source_is_refused` | 0.2 | real Git | attribute reading | fast |
| `git::command::tests::a_run_with_a_token_leads_its_own_process_group` | 0.2 | real Git | git child runner, timeouts, signals | fast |
| `space::inventory::tests::every_selection_agrees_with_the_oracle_and_the_brute_force` | 0.2 | some disk images | reclaim inventory and estimates | fast |
| `git::command::tests::a_cancel_on_the_handle_kills_a_running_child_group` | 0.2 | real Git | git child runner, timeouts, signals | fast |
| `git::rev::tests::option_like_revisions_are_refused` | 0.2 | real Git | revision parsing | fast |
| `git::worktree::tests::unborn_branch_has_no_head_commit` | 0.1 | real Git | worktree listing | fast |
| `space::inventory::tests::explicit_file_lists_scan_only_those_files` | 0.1 | some disk images | reclaim inventory and estimates | fast |
| `space::inventory::tests::fixture_really_has_cow_partial_sharing_and_unique_data` | 0.1 | some disk images | reclaim inventory and estimates | fast |
| `space::inventory::tests::hard_links_count_once_across_owners` | 0.1 | some disk images | reclaim inventory and estimates | fast |
| `space::inventory::tests::owner_reports_equal_one_owner_selections` | 0.1 | some disk images | reclaim inventory and estimates | fast |
| `git::worktree::tests::not_a_repository_is_a_failed_error` | 0.1 | real Git | worktree listing | fast |
| `backend::tests::mock_backend_passes_with_candidates_expected_explicitly` | 0.1 | none (mock backend) | backend contract checker | fast |
| `classify::activity::tests::a_busy_worktree_is_active_whatever_the_recorded_age` | 0.1 | none | cleanup activity classification | fast |
| `clone::primitive::tests::files_of_one_directory_share_a_walk_and_directories_are_made_like_git` | 0.1 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::umask_077_matches_plain_git` | 0.1 | some disk images | clone primitive (clonefile) on APFS | fast |
| `git::command::tests::failure_errors_name_the_subcommand_and_truncate_stderr` | 0.1 | real Git | git child runner, timeouts, signals | fast |
| `git::command::tests::repo_env_list_covers_everything_the_pinned_git_reports` | 0.1 | real Git | git child runner, timeouts, signals | fast |
| `backend::tests::backend_error_display_names_the_operation_to_recover` | 0.1 | none (mock backend) | backend contract checker | fast |
| `backend::tests::contract_catches_duplicate_branch_names` | 0.1 | none (mock backend) | backend contract checker | fast |
| `space::inventory::tests::a_renamed_clone_still_counts_as_shared` | 0.1 | some disk images | reclaim inventory and estimates | fast |
| `space::inventory::tests::empty_selection_is_zero_and_unknown_owner_is_an_error` | 0.1 | some disk images | reclaim inventory and estimates | fast |
| `backend::tests::mock_delegation_leaves_nothing_behind` | 0.1 | none (mock backend) | backend contract checker | fast |
| `classify::activity::tests::activity_resuming_clears_a_prior_inactive` | 0.1 | none | cleanup activity classification | fast |
| `clone::primitive::tests::a_directory_acl_added_between_clones_is_not_masked_by_a_cached_reference` | 0.1 | some disk images | clone primitive (clonefile) on APFS | fast |
| `space::inventory::tests::a_hard_link_whose_other_name_is_outside_the_scan_is_external_not_reclaimed` | 0.1 | some disk images | reclaim inventory and estimates | fast |
| `backend::tests::mock_recover_classifies_operations_by_journal_state` | 0.1 | none (mock backend) | backend contract checker | fast |
| `backend::tests::mock_recover_uses_the_latest_state_per_step` | 0.1 | none (mock backend) | backend contract checker | fast |
| `backend::tests::mock_reshare_moves_bytes_from_private_to_shared` | 0.1 | none (mock backend) | backend contract checker | fast |
| `clone::idle::tests::real_untouched_worktree_is_never_no_and_never_panics` | 0.1 | none | idle-window logic | fast |
| `clone::idle::tests::real_untouched_worktree_under_lenient_is_never_no` | 0.1 | none | idle-window logic | fast |
| `clone::primitive::tests::accepted_clone_has_the_metadata_plain_git_writes` | 0.1 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::a_walk_never_follows_a_directory_swapped_for_a_symlink_before_it_is_first_opened` | 0.1 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::changed_source_content_is_rejected_and_nothing_is_left` | 0.1 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::explicit_source_acl_is_not_carried_and_inherited_acl_matches_git` | 0.1 | some disk images | clone primitive (clonefile) on APFS | fast |
| `space::inventory::tests::a_clone_moved_outside_the_scanned_set_is_reported_external_not_reclaimed` | 0.1 | some disk images | reclaim inventory and estimates | fast |
| `space::inventory::tests::a_moved_clone_with_partial_edits_is_still_detected_as_external` | 0.1 | some disk images | reclaim inventory and estimates | fast |
| `backend::tests::contract_catches_clobbering_an_existing_path` | 0.0 | none (mock backend) | backend contract checker | fast |
| `backend::tests::contract_catches_ignored_expectations` | 0.0 | none (mock backend) | backend contract checker | fast |
| `backend::tests::contract_catches_release_that_keeps_management` | 0.0 | none (mock backend) | backend contract checker | fast |
| `backend::tests::contract_catches_swallowed_journal_errors` | 0.0 | none (mock backend) | backend contract checker | fast |
| `backend::tests::mock_rejects_empty_branch_name` | 0.0 | none (mock backend) | backend contract checker | fast |
| `classify::merge::tests::labels_match_the_spec` | 0.0 | real Git (temp repos) | merged/unmerged classification | fast |
| `clone::primitive::tests::group_writable_and_private_sources_are_left_for_git` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::missing_source_is_reported_as_missing` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::same_name_twice_is_a_same_name_collision` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::wrong_exec_bit_is_a_mode_mismatch_and_nothing_is_left` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `space::inventory::tests::unmeasurable_files_are_listed_and_never_counted_as_zero_or_private` | 0.0 | some disk images | reclaim inventory and estimates | fast |
| `backend::tests::contract_catches_invented_views` | 0.0 | none (mock backend) | backend contract checker | fast |
| `backend::tests::mock_reshare_of_unknown_path_is_not_a_candidate` | 0.0 | none (mock backend) | backend contract checker | fast |
| `backend::tests::mock_reshare_twice_is_skipped_as_already_shared` | 0.0 | none (mock backend) | backend contract checker | fast |
| `classify::activity::tests::a_future_record_is_unknown_not_inactive_or_active` | 0.0 | none | cleanup activity classification | fast |
| `classify::activity::tests::active_never_clears_the_activity_check` | 0.0 | none | cleanup activity classification | fast |
| `clone::primitive::tests::clone_is_an_independent_snapshot` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::clones_a_nested_file_with_bytes_and_mode` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::destination_dir_swapped_for_a_symlink_after_open_never_writes_outside` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::nfc_and_nfd_spellings_of_one_name_collide_in_staging` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::nfd_request_finds_an_nfc_source_and_verifies_its_bytes` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::paths_with_spaces_clone` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::read_only_source_is_left_for_git` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::setuid_bit_is_a_mode_mismatch` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::source_dir_swapped_for_a_symlink_after_open_still_reads_the_original` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::source_directory_component_that_is_a_symlink_is_refused` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::source_in_another_group_clones_into_the_destination_group` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::source_rewritten_after_clone_does_not_touch_the_staged_bytes` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::source_rewritten_between_open_and_clone_is_rejected` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::source_that_is_a_symlink_is_refused` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::source_with_an_extended_attribute_is_left_for_git` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::staged_file_swapped_for_a_symlink_after_clone_is_refused_and_target_untouched` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `space::inventory::tests::without_kernel_signals_unverifiable_private_bytes_are_uncertain_not_reclaimed` | 0.0 | some disk images | reclaim inventory and estimates | fast |
| `space::measure::tests::over_the_file_budget_nothing_is_reported_as_zero` | 0.0 | disk image | shared and private byte measurement | fast |
| `backend::tests::backend_error_is_a_std_error` | 0.0 | none (mock backend) | backend contract checker | fast |
| `backend::tests::contract_catches_a_delegation_that_registered_a_view` | 0.0 | none (mock backend) | backend contract checker | fast |
| `clone::primitive::tests::destination_dir_swapped_for_a_symlink_before_descent_is_refused` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::directory_as_source_is_not_a_regular_file` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::file_swapped_for_a_symlink_during_the_call_is_refused` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::oid_matches_git_hash_object` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::unsafe_relative_paths_are_rejected_before_touching_anything` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::publish::tests::occupied_sees_files_directories_and_file_in_place_of_a_directory` | 0.0 | none | publish step | fast |
| `space::inventory::tests::dot_git_is_skipped_by_default_and_counted_on_request` | 0.0 | some disk images | reclaim inventory and estimates | fast |
| `backend::tests::contract_catches_unmeasurable_bytes_without_files` | 0.0 | none (mock backend) | backend contract checker | fast |
| `backend::tests::contract_fails_a_backend_with_zero_candidates_when_candidates_are_expected` | 0.0 | none (mock backend) | backend contract checker | fast |
| `backend::tests::contract_tolerates_zero_candidates_only_when_not_expected` | 0.0 | none (mock backend) | backend contract checker | fast |
| `backend::tests::default_options_expect_candidates` | 0.0 | none (mock backend) | backend contract checker | fast |
| `backend::tests::delegate_reason_display_keeps_the_parity_substrings` | 0.0 | none (mock backend) | backend contract checker | fast |
| `backend::tests::delegation_check_rejects_a_different_reason` | 0.0 | none (mock backend) | backend contract checker | fast |
| `backend::tests::expect_created_names_the_delegation_reason` | 0.0 | none (mock backend) | backend contract checker | fast |
| `backend::tests::mock_backend_passes_the_contract` | 0.0 | none (mock backend) | backend contract checker | fast |
| `classify::activity::tests::app_default_beats_built_in` | 0.0 | none | cleanup activity classification | fast |
| `classify::activity::tests::changing_the_period_applies_on_the_next_assessment` | 0.0 | none | cleanup activity classification | fast |
| `classify::activity::tests::clearing_the_override_restores_inheritance` | 0.0 | none | cleanup activity classification | fast |
| `classify::activity::tests::detector_unknown_beats_an_old_record` | 0.0 | none | cleanup activity classification | fast |
| `classify::activity::tests::inactive_only_clears_this_one_check` | 0.0 | none | cleanup activity classification | fast |
| `classify::activity::tests::inactive_reports_the_winning_layer` | 0.0 | none | cleanup activity classification | fast |
| `classify::activity::tests::invalid_values_are_skipped_not_trusted` | 0.0 | none | cleanup activity classification | fast |
| `classify::activity::tests::live_detector_sees_a_fresh_change_and_a_missing_directory` | 0.0 | none | cleanup activity classification | fast |
| `classify::activity::tests::manual_clock_moves_only_when_told` | 0.0 | none | cleanup activity classification | fast |
| `classify::activity::tests::nothing_set_gives_thirty_days_built_in` | 0.0 | none | cleanup activity classification | fast |
| `classify::activity::tests::per_repo_override_changes_the_boundary_for_the_same_worktree` | 0.0 | none | cleanup activity classification | fast |
| `classify::activity::tests::repo_override_beats_app_default` | 0.0 | none | cleanup activity classification | fast |
| `classify::activity::tests::repo_override_beats_built_in_when_no_app_default` | 0.0 | none | cleanup activity classification | fast |
| `classify::activity::tests::system_clock_is_after_2024` | 0.0 | none | cleanup activity classification | fast |
| `classify::activity::tests::thirty_days_is_the_default_boundary` | 0.0 | none | cleanup activity classification | fast |
| `classify::activity::tests::unknown_never_clears_the_activity_check` | 0.0 | none | cleanup activity classification | fast |
| `classify::merge::tests::human_age_reads_naturally` | 0.0 | real Git (temp repos) | merged/unmerged classification | fast |
| `clone::backend::tests::e21_child_create` | 0.0 | real Git + disk image | clone backend create, delegate, journal, recover on isolated volumes | fast |
| `clone::backend::unit::range_helpers_merge_and_overlap` | 0.0 | none | clone backend child helper | fast |
| `clone::eligibility::tests::each_invocation_flag_delegates_with_its_own_reason` | 0.0 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::eligibility::tests::each_repository_property_delegates_with_its_own_reason` | 0.0 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::eligibility::tests::facts_for_another_commit_are_stale_and_win_over_everything` | 0.0 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::eligibility::tests::plain_facts_are_eligible_for_detached_and_new_branch` | 0.0 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::eligibility::tests::reasons_are_reported_in_declaration_order` | 0.0 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::eligibility::tests::reasons_display_without_file_contents` | 0.0 | real Git (temp repos) | when the clone path must decline and delegate | fast |
| `clone::idle::tests::a_definite_busy_beats_an_unreadable_process` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::change_inside_settle_window_is_recent` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::cwd_inside_is_no` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::different_letter_case_on_a_case_insensitive_volume_is_matched` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::failure_to_list_processes_is_unknown` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::file_instead_of_directory_is_unknown` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::lenient_does_not_ignore_a_non_permission_failure_of_another_uid` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::lenient_gone_owner_does_not_hide_a_readable_busy_process` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::lenient_ignores_a_refused_process_that_exits_before_its_owner_is_read` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::lenient_ignores_an_unreadable_process_of_another_user` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::lenient_ignores_an_unreadable_root_process` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::lenient_still_says_unknown_for_an_unreadable_process_of_the_same_uid` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::lenient_treats_any_matching_uid_as_ours` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::lenient_with_an_unknown_owner_is_unknown` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::libproc_file_info_layout_matches_the_c_header` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::missing_worktree_is_unknown_vanished` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::mixed_table_strict_vs_lenient` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::modification_time_in_the_future_counts_as_recent` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::no_processes_means_yes` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::old_enough_change_is_not_recent` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::open_file_inside_is_no` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::path_reached_through_a_symlinked_worktree_is_matched` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::permission_outranks_other_when_both_happened` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::pid_zero_and_negative_are_skipped` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::process_cwd_above_worktree_is_not_inside` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::process_elsewhere_means_yes` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::process_that_exited_mid_scan_is_ignored` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::real_held_cwd_in_subdirectory_is_no` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::real_held_cwd_is_no` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::real_held_cwd_is_no_under_both_policies` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::real_held_file_handle_is_no` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::real_other_uid_processes_can_be_told_apart_from_ours` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::real_owner_lookup_of_a_missing_process_is_gone` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::real_owner_lookup_reports_this_process_and_launchd` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::real_recent_write_is_no` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::recent_change_deep_in_tree_is_found` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::sibling_with_same_prefix_is_not_inside` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::strict_still_says_unknown_for_an_unreadable_other_uid_process` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::the_default_policy_is_strict` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::unreadable_cwd_is_unknown_never_yes` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::unreadable_open_files_is_unknown_never_yes` | 0.0 | none | idle-window logic | fast |
| `clone::idle::tests::unreadable_subdirectory_is_unknown_not_yes` | 0.0 | none | idle-window logic | fast |
| `clone::primitive::tests::no_clonefile_flag_bit_strips_extended_attributes` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::primitive::tests::umask_077_child` | 0.0 | some disk images | clone primitive (clonefile) on APFS | fast |
| `clone::probe::tests::missing_path_is_volume_offline_not_a_deletion_signal` | 0.0 | disk image | volume probe (APFS, exFAT) | fast |
| `clone::probe::tests::probe_leaves_no_trace_in_the_probed_dir` | 0.0 | disk image | volume probe (APFS, exFAT) | fast |
| `clone::probe::tests::probing_a_file_path_probes_its_parent_dir` | 0.0 | disk image | volume probe (APFS, exFAT) | fast |
| `clone::probe::tests::read_only_dir_cannot_run_the_clone_test_so_support_is_unknown` | 0.0 | disk image | volume probe (APFS, exFAT) | fast |
| `clone::probe::tests::real_clone_in_scratch_dir_is_supported` | 0.0 | disk image | volume probe (APFS, exFAT) | fast |
| `clone::probe::tests::unreadable_parent_is_volume_offline` | 0.0 | disk image | volume probe (APFS, exFAT) | fast |
| `clone::publish::tests::a_directory_holding_a_leftover_never_moves_whole` | 0.0 | none | publish step | fast |
| `clone::publish::tests::a_file_or_symlink_where_a_directory_is_needed_is_left_alone` | 0.0 | none | publish step | fast |
| `clone::publish::tests::a_free_directory_moves_whole_and_every_file_is_published` | 0.0 | none | publish step | fast |
| `clone::publish::tests::a_taken_name_is_never_replaced_and_what_is_free_beside_it_still_moves` | 0.0 | none | publish step | fast |
| `clone::publish::tests::layout_hidden_keeps_the_final_name_inside_the_operation_directory` | 0.0 | none | publish step | fast |
| `clone::publish::tests::layout_in_place_builds_at_the_final_path` | 0.0 | none | publish step | fast |
| `clone::publish::tests::link_exclusive_refuses_an_existing_name` | 0.0 | none | publish step | fast |
| `clone::publish::tests::refused_lines_are_parsed_and_other_errors_are_flagged` | 0.0 | none | publish step | fast |
| `clone::publish::tests::rename_excl_refuses_an_existing_name` | 0.0 | none | publish step | fast |
| `clone::publish::tests::without_whole_moves_directories_are_made_with_the_umask_and_files_move_singly` | 0.0 | none | publish step | fast |
| `clone::recovery::tests::owners_are_told_apart` | 0.0 | real Git (kill at every step) | crash recovery from the journal | fast |
| `clone::recovery::tests::s8_child` | 0.0 | real Git (kill at every step) | crash recovery from the journal | fast |
| `git::command::tests::a_cancelled_run_ok_is_an_interrupted_io_error` | 0.0 | real Git | git child runner, timeouts, signals | fast |
| `git::command::tests::default_program_is_the_pinned_system_git` | 0.0 | real Git | git child runner, timeouts, signals | fast |
| `git::command::tests::explicit_env_wins_over_everything` | 0.0 | real Git | git child runner, timeouts, signals | fast |
| `git::command::tests::honor_repo_env_keeps_them_when_asked` | 0.0 | real Git | git child runner, timeouts, signals | fast |
| `git::command::tests::inherit_drops_repo_vars_and_keeps_the_rest` | 0.0 | real Git | git child runner, timeouts, signals | fast |
| `git::command::tests::missing_binary_is_a_spawn_error` | 0.0 | real Git | git child runner, timeouts, signals | fast |
| `git::command::tests::nul_splitting_and_rev_checks` | 0.0 | real Git | git child runner, timeouts, signals | fast |
| `git::command::tests::scrubbed_clears_the_caller_and_pins_config_sources` | 0.0 | real Git | git child runner, timeouts, signals | fast |
| `git::command::tests::subcommand_skips_dash_c_pairs` | 0.0 | real Git | git child runner, timeouts, signals | fast |
| `space::measure::tests::a_symlink_root_is_not_measured` | 0.0 | disk image | shared and private byte measurement | fast |
| `space::measure::tests::empty_files_are_counted_unmeasurable_not_as_measured_zero` | 0.0 | disk image | shared and private byte measurement | fast |
| `tests::crate_name_is_stable` | 0.0 | none | core unit tests | fast |
| `clone::backend::tests::e20_creation_latency_pairs` | n/a | real Git + disk image | hand-run measurement (ignored) | ignored |
| `clone::primitive::tests::measure_metadata_check_overhead` | n/a | some disk images | hand-run measurement (ignored) | ignored |
| `clone::reshare::tests::measure_fork_to_exec_window` | n/a | real Git + disk image | hand-run measurement (ignored) | ignored |
| `space::inventory::tests::bench_e24` | n/a | some disk images | hand-run measurement (ignored) | ignored |

## daemon bin:treepool-stub

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `tests::every_golden_file_validates_against_the_schema` | 0.2 | none | stub daemon | fast |
| `tests::validation_rejects_malformed_messages` | 0.1 | none | stub daemon | fast |
| `tests::settings_get_accepts_an_optional_repo_id_and_nothing_else` | 0.0 | none | stub daemon | fast |
| `tests::delegate_reason_wire_names_equal_the_schema_enum` | 0.0 | none | stub daemon | fast |
| `tests::every_response_echoes_its_request_id` | 0.0 | none | stub daemon | fast |
| `tests::golden_set_is_complete_and_has_nothing_extra` | 0.0 | none | stub daemon | fast |
| `tests::goldens_carry_no_file_contents_or_home_paths` | 0.0 | none | stub daemon | fast |
| `tests::schema_declares_version_and_exactly_the_frozen_methods` | 0.0 | none | stub daemon | fast |
| `tests::settings_get_result_layers_default_and_override_for_every_overridable_setting` | 0.0 | none | stub daemon | fast |
| `tests::stub_answers_every_method_with_its_golden_and_the_request_id` | 0.0 | none | stub daemon | fast |
| `tests::stub_error_member_selects_a_method_error_golden` | 0.0 | none | stub daemon | fast |
| `tests::stub_follows_a_subscribe_response_with_every_notification` | 0.0 | none | stub daemon | fast |
| `tests::stub_never_answers_a_notification` | 0.0 | none | stub daemon | fast |
| `tests::stub_refuses_a_wrong_or_missing_version_with_a_typed_error` | 0.0 | none | stub daemon | fast |
| `tests::stub_reports_transport_errors` | 0.0 | none | stub daemon | fast |
| `tests::stub_selects_the_settings_get_variant_by_params` | 0.0 | none | stub daemon | fast |
| `tests::stub_serves_goldens_over_a_unix_socket` | 0.0 | none | stub daemon | fast |
| `tests::unknown_repo_id_is_a_typed_repo_not_found_error_for_get_and_set` | 0.0 | none | stub daemon | fast |
| `tests::unmeasurable_is_required_in_every_space_object_and_delegations_in_status` | 0.0 | none | stub daemon | fast |

## daemon bin:treepoold

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `reconcile::tests::after_a_restart_an_unlisted_row_on_an_offline_volume_is_kept` | 2.4 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `reconcile::tests::a_worktree_on_an_unmounted_volume_is_unknown_and_nothing_is_pruned_or_dropped` | 2.2 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `reconcile::tests::a_registration_git_pruned_while_the_volume_was_away_keeps_its_record` | 2.1 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `reconcile::tests::a_repository_on_an_unmounted_volume_is_volume_offline_and_comes_back` | 2.0 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `server::repos_tests::live_tests::an_unchanged_repository_publishes_no_worktree_events` | 1.3 | real Git (temp repos) | live repo actions | fast |
| `server::repos_tests::live_tests::a_paused_repositorys_spool_is_not_read_until_it_is_resumed` | 1.1 | real Git (temp repos) | live repo actions | fast |
| `server::repos_tests::live_tests::a_spool_event_hints_a_pass_long_before_the_periodic_one` | 1.0 | real Git (temp repos) | live repo actions | fast |
| `server::repos_tests::live_tests::a_vanished_worktree_directory_is_never_pruned_by_the_live_pass` | 0.9 | real Git (temp repos) | live repo actions | fast |
| `server::repos_tests::live_tests::inspect_does_not_present_a_stale_commits_merge_status_as_current` | 0.8 | real Git (temp repos) | live repo actions | fast |
| `server::repos_tests::live_tests::a_worktrees_subscriber_sees_git_derived_updates_and_removals` | 0.8 | real Git (temp repos) | live repo actions | fast |
| `server::repos_tests::live_tests::the_daemons_managed_agrees_with_the_clone_backends_inspect` | 0.8 | real Git (temp repos) | live repo actions | fast |
| `server::repos_tests::live_tests::the_running_daemon_reports_existing_worktrees_and_keeps_the_report_current` | 0.8 | real Git (temp repos) | live repo actions | fast |
| `server::repos_tests::live_tests::inspect_asks_git_for_the_merge_status_and_the_list_does_not` | 0.7 | real Git (temp repos) | live repo actions | fast |
| `reconcile::tests::a_worktree_created_through_the_backend_is_recorded_as_shim_created` | 0.7 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `coverage::tests::s10_bypassing_the_shim_once_flags_the_worktree` | 0.7 | none | API schema coverage | fast |
| `server::repos_tests::worktrees_list_and_inspect_show_git_facts_and_never_prune_a_missing_path` | 0.7 | real Git (temp repos) | repo actions over the API | fast |
| `server::tests::every_golden_request_gets_a_schema_valid_reply_of_the_golden_shape` | 0.7 | none | API server | fast |
| `server::repos_tests::recorded_activity_becomes_idle_after_the_threshold` | 0.7 | real Git (temp repos) | repo actions over the API | fast |
| `reconcile::tests::a_hint_picks_what_to_look_at_and_is_never_taken_as_fact` | 0.6 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `coverage::tests::coverage_is_not_claimed_before_a_pass_observes_it` | 0.6 | none | API schema coverage | fast |
| `server::repos_tests::live_tests::a_moved_worktree_is_announced_so_a_worktrees_subscriber_refetches_its_path` | 0.6 | real Git (temp repos) | live repo actions | fast |
| `server::repos_tests::enroll_list_pause_resume_remove_round_trip_with_the_marker` | 0.6 | real Git (temp repos) | repo actions over the API | fast |
| `adopt::tests::refresh_is_quiet_when_nothing_changed_and_reports_what_changed` | 0.6 | real Git (temp repos) | detect-and-report of existing worktrees (2.7r) | fast |
| `reconcile::tests::an_unfinished_shim_creation_is_reported_as_creating_not_found_later` | 0.6 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `adopt::tests::staged_unstaged_ignored_and_untracked_content_is_identical_after_detecting` | 0.5 | real Git (temp repos) | detect-and-report of existing worktrees (2.7r) | fast |
| `adopt::tests::a_worktree_that_cannot_be_shared_says_why` | 0.5 | real Git (temp repos) | detect-and-report of existing worktrees (2.7r) | fast |
| `reconcile::tests::after_a_restart_a_sole_child_git_removed_lingers_as_unknown_by_design` | 0.5 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `reconcile::tests::the_loop_catches_a_change_with_no_hint_and_acts_on_a_hint_early` | 0.5 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `adopt::tests::an_unmanaged_worktree_in_an_enabled_repository_is_not_a_candidate` | 0.5 | real Git (temp repos) | detect-and-report of existing worktrees (2.7r) | fast |
| `adopt::tests::a_restart_repeats_the_same_answer` | 0.5 | real Git (temp repos) | detect-and-report of existing worktrees (2.7r) | fast |
| `adopt::tests::a_worktree_path_that_is_a_symlink_or_not_a_directory_is_not_a_candidate` | 0.5 | real Git (temp repos) | detect-and-report of existing worktrees (2.7r) | fast |
| `enroll::tests::a_new_repository_at_the_old_path_of_a_moved_one_gets_its_own_id` | 0.5 | real Git (temp repos) | repository enrollment | fast |
| `enroll::tests::resume_reconciles_against_git_and_keeps_owner_state` | 0.5 | real Git (temp repos) | repository enrollment | fast |
| `adopt::tests::detecting_changes_nothing_on_disk_with_a_writer_holding_a_file_open` | 0.5 | real Git (temp repos) | detect-and-report of existing worktrees (2.7r) | fast |
| `enroll::tests::a_folder_then_its_linked_checkout_is_one_enrollment` | 0.5 | real Git (temp repos) | repository enrollment | fast |
| `coverage::tests::a_miss_survives_pause_and_a_paused_creation_is_not_a_miss_on_resume` | 0.4 | none | API schema coverage | fast |
| `server::repos_tests::a_missed_worktree_and_an_offline_volume_raise_attention_items` | 0.4 | real Git (temp repos) | repo actions over the API | fast |
| `adopt::tests::a_paused_repository_is_reported_and_not_a_candidate` | 0.4 | real Git (temp repos) | detect-and-report of existing worktrees (2.7r) | fast |
| `enroll::tests::confirm_move_refuses_a_volume_that_cannot_host_clones_and_changes_nothing` | 0.4 | real Git (temp repos) | repository enrollment | fast |
| `reconcile::tests::an_unreadable_path_is_unknown_not_missing` | 0.4 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `reconcile::tests::rm_rf_of_a_worktree_outside_git_is_missing_and_never_pruned` | 0.4 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `adopt::tests::a_worktree_on_another_volume_is_not_a_candidate` | 0.4 | real Git (temp repos) | detect-and-report of existing worktrees (2.7r) | fast |
| `enroll::tests::confirming_a_move_keeps_identity_settings_and_coverage` | 0.4 | real Git (temp repos) | repository enrollment | fast |
| `server::repos_tests::a_rebuilt_registry_gets_the_same_ids_back` | 0.4 | real Git (temp repos) | repo actions over the API | fast |
| `reconcile::tests::locked_and_prunable_are_recorded_and_locks_are_never_changed` | 0.4 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `enroll::tests::a_path_that_is_not_a_repository_is_refused_and_nothing_is_written` | 0.4 | real Git (temp repos) | repository enrollment | fast |
| `server::repos_tests::live_tests::the_spool_feeds_delegations_and_launchers_in_diagnostics_status` | 0.4 | real Git (temp repos) | live repo actions | fast |
| `adopt::tests::an_existing_worktree_is_reported_missed_and_blocked_by_reshare_off` | 0.4 | real Git (temp repos) | detect-and-report of existing worktrees (2.7r) | fast |
| `reconcile::tests::after_a_restart_a_worktree_git_removed_from_a_populated_directory_is_dropped` | 0.4 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `adopt::tests::a_worktree_not_yet_classified_says_so_and_is_not_a_candidate` | 0.4 | real Git (temp repos) | detect-and-report of existing worktrees (2.7r) | fast |
| `reconcile::tests::a_moved_repository_is_flagged_not_duplicated` | 0.4 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `server::repos_tests::live_tests::a_worktree_with_the_creation_marker_reports_managed` | 0.4 | real Git (temp repos) | live repo actions | fast |
| `enroll::tests::resume_after_a_confirmed_move_works` | 0.4 | real Git (temp repos) | repository enrollment | fast |
| `adopt::tests::the_registry_is_not_written_by_detecting` | 0.3 | real Git (temp repos) | detect-and-report of existing worktrees (2.7r) | fast |
| `enroll::tests::confirm_move_records_the_volume_the_repository_now_lives_on` | 0.3 | real Git (temp repos) | repository enrollment | fast |
| `enroll::tests::pause_stops_new_enrollment_and_adoption_and_nothing_else` | 0.3 | real Git (temp repos) | repository enrollment | fast |
| `reconcile::tests::a_worktree_added_and_removed_through_git_follows_git` | 0.3 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `server::repos_tests::live_tests::a_configured_merge_target_is_used_and_a_missing_one_is_unknown` | 0.3 | real Git (temp repos) | live repo actions | fast |
| `server::repos_tests::live_tests::a_worktree_made_after_enroll_is_listed_without_pause_and_resume` | 0.3 | real Git (temp repos) | live repo actions | fast |
| `adopt::tests::a_worktree_made_through_the_service_is_not_listed` | 0.3 | real Git (temp repos) | detect-and-report of existing worktrees (2.7r) | fast |
| `adopt::tests::the_value_names_each_reason_in_words` | 0.3 | real Git (temp repos) | detect-and-report of existing worktrees (2.7r) | fast |
| `enroll::tests::a_moved_repository_is_flagged_not_duplicated` | 0.3 | real Git (temp repos) | repository enrollment | fast |
| `server::repos_tests::a_marker_that_cannot_be_written_leaves_pause_and_remove_unchanged` | 0.3 | real Git (temp repos) | repo actions over the API | fast |
| `server::repos_tests::a_moved_repository_is_flagged_not_duplicated_over_rpc` | 0.3 | real Git (temp repos) | repo actions over the API | fast |
| `reconcile::tests::a_directory_moved_by_hand_and_repaired_keeps_its_row` | 0.3 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `reconcile::tests::a_second_pass_changes_nothing` | 0.3 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `registry::tests::rebuild_from_a_real_git_fixture_matches_after_database_deletion` | 0.3 | none | registry store | fast |
| `server::repos_tests::diagnostics_status_reports_counts_registry_and_socket` | 0.3 | real Git (temp repos) | repo actions over the API | fast |
| `server::repos_tests::sync_markers_makes_the_disk_agree_with_the_registry` | 0.3 | real Git (temp repos) | repo actions over the API | fast |
| `coverage::tests::a_missing_worktree_directory_keeps_its_coverage` | 0.3 | none | API schema coverage | fast |
| `reconcile::tests::a_directory_that_comes_back_is_present_again` | 0.3 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `reconcile::tests::a_row_added_while_git_was_being_read_is_not_dropped` | 0.3 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `server::repos_tests::enroll_errors_are_typed_and_change_nothing` | 0.3 | real Git (temp repos) | repo actions over the API | fast |
| `coverage::tests::an_unfinished_creation_is_pending_not_missed` | 0.3 | none | API schema coverage | fast |
| `enroll::tests::a_copy_while_the_original_exists_is_a_separate_enrollment` | 0.3 | real Git (temp repos) | repository enrollment | fast |
| `enroll::tests::a_linked_checkout_first_enrolls_the_repository_it_belongs_to` | 0.3 | real Git (temp repos) | repository enrollment | fast |
| `enroll::tests::an_unsupported_or_unreadable_volume_is_refused_and_nothing_is_written` | 0.3 | real Git (temp repos) | repository enrollment | fast |
| `reconcile::tests::a_repository_git_cannot_read_is_unknown_and_nothing_is_removed` | 0.3 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `server::repos_tests::repo_changes_are_published_to_subscribers` | 0.3 | real Git (temp repos) | repo actions over the API | fast |
| `coverage::tests::an_unreadable_marker_makes_no_claim_about_a_found_worktree` | 0.3 | none | API schema coverage | fast |
| `enroll::tests::a_moved_repository_without_linked_worktrees_is_recognised_by_commit_and_name` | 0.3 | real Git (temp repos) | repository enrollment | fast |
| `enroll::tests::enrollment_records_heads_and_marks_coverage_unknown` | 0.3 | real Git (temp repos) | repository enrollment | fast |
| `reconcile::tests::a_directory_without_a_git_file_at_the_path_is_unknown` | 0.3 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `reconcile::tests::a_registration_removed_by_hand_drops_the_row_and_touches_no_files` | 0.3 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `reconcile::tests::a_repository_on_an_unreachable_volume_is_unknown_and_nothing_is_removed` | 0.3 | disk image (offline volumes) | reconcile of registrations against mounts | fast |
| `enroll::tests::a_repository_on_an_offline_volume_is_never_called_moved` | 0.2 | real Git (temp repos) | repository enrollment | fast |
| `server::repos_tests::a_failed_marker_write_still_publishes_the_change` | 0.2 | real Git (temp repos) | repo actions over the API | fast |
| `enroll::tests::allows_new_work_needs_enabled_and_available` | 0.2 | real Git (temp repos) | repository enrollment | fast |
| `enroll::tests::resume_of_a_repository_whose_path_is_gone_flags_it_moved_and_stays_paused` | 0.2 | real Git (temp repos) | repository enrollment | fast |
| `enroll::tests::the_real_volume_probe_accepts_a_repository_on_this_volume` | 0.2 | real Git (temp repos) | repository enrollment | fast |
| `server::repos_tests::unknown_repositories_and_bad_ids_are_refused` | 0.1 | real Git (temp repos) | repo actions over the API | fast |
| `server::tests::a_broken_registry_is_registry_unavailable_without_internals` | 0.1 | none | API server | fast |
| `coverage::tests::wire_values_validate_against_the_schema` | 0.1 | none | API schema coverage | fast |
| `registry::tests::apply_keeps_owner_state_and_drops_worktrees_git_no_longer_lists` | 0.1 | none | registry store | fast |
| `registry::tests::coverage_and_activity_updates_persist` | 0.1 | none | registry store | fast |
| `registry::tests::removing_a_repo_removes_its_dependents_only` | 0.1 | none | registry store | fast |
| `server::repos_tests::resume_on_an_offline_volume_changes_nothing_and_writes_no_marker` | 0.1 | real Git (temp repos) | repo actions over the API | fast |
| `server::tests::a_slow_subscriber_drops_events_then_gets_a_resync` | 0.1 | none | API server | fast |
| `server::tests::settings_errors_are_typed_and_nothing_is_half_applied` | 0.1 | none | API server | fast |
| `registry::tests::delete_database_and_rebuild_an_equal_registry` | 0.1 | none | registry store | fast |
| `server::tests::disconnect_removes_subscriptions_and_a_closed_queue_is_pruned` | 0.1 | none | API server | fast |
| `enroll::tests::resume_of_an_offline_volume_changes_nothing` | 0.1 | real Git (temp repos) | repository enrollment | fast |
| `registry::tests::apply_settings_rolls_back_every_write_when_one_fails_midway` | 0.1 | none | registry store | fast |
| `registry::tests::apply_settings_writes_app_and_repo_changes_together` | 0.1 | none | registry store | fast |
| `registry::tests::journal_is_append_only_ordered_and_durable_across_reopen` | 0.1 | none | registry store | fast |
| `registry::tests::pending_adoption_add_list_resolve` | 0.1 | none | registry store | fast |
| `registry::tests::repo_and_worktree_round_trip_exactly` | 0.1 | none | registry store | fast |
| `registry::tests::settings_inherit_override_and_clear` | 0.1 | none | registry store | fast |
| `server::tests::events_follow_the_response_in_order_with_increasing_seq` | 0.1 | none | API server | fast |
| `server::tests::settings_get_defaults_then_set_and_get_round_trip` | 0.1 | none | API server | fast |
| `server::tests::unimplemented_methods_never_return_a_result` | 0.1 | none | API server | fast |
| `registry::tests::counters_add_and_persist` | 0.0 | none | registry store | fast |
| `registry::tests::journal_read_failure_is_an_error_not_an_empty_list` | 0.0 | none | registry store | fast |
| `registry::tests::migrate_down_removes_everything_and_up_again_works` | 0.0 | none | registry store | fast |
| `registry::tests::moving_a_repo_keeps_its_id_and_rows` | 0.0 | none | registry store | fast |
| `registry::tests::offline_or_moved_repo_never_loses_rows_and_missing_is_not_removed` | 0.0 | none | registry store | fast |
| `server::repos_tests::live_tests::without_the_live_loops_launchers_and_delegations_are_empty` | 0.0 | real Git (temp repos) | live repo actions | fast |
| `server::tests::a_line_of_exactly_the_limit_is_accepted_and_one_more_byte_is_not` | 0.0 | none | API server | fast |
| `server::tests::a_request_without_id_is_a_notification_and_gets_no_reply` | 0.0 | none | API server | fast |
| `server::tests::an_oversized_request_is_refused_and_the_connection_closed` | 0.0 | none | API server | fast |
| `server::tests::end_to_end_over_a_unix_socket` | 0.0 | none | API server | fast |
| `server::tests::envelope_errors_match_the_goldens` | 0.0 | none | API server | fast |
| `server::tests::not_implemented_matches_its_golden_and_is_a_declared_transport_error` | 0.0 | none | API server | fast |
| `server::tests::only_subscribed_topics_and_changes_that_happened_are_delivered` | 0.0 | none | API server | fast |
| `server::tests::subscribe_validates_topics` | 0.0 | none | API server | fast |
| `server::tests::wrong_version_is_refused_with_the_typed_error` | 0.0 | none | API server | fast |
| `registry::tests::apply_settings_for_an_unknown_repo_changes_nothing` | 0.0 | none | registry store | fast |
| `registry::tests::applying_the_same_facts_twice_changes_nothing` | 0.0 | none | registry store | fast |
| `registry::tests::facts_source_failure_leaves_registry_untouched` | 0.0 | none | registry store | fast |
| `registry::tests::journal_rejects_oversized_names_that_could_carry_content` | 0.0 | none | registry store | fast |
| `registry::tests::open_creates_latest_schema_in_wal_mode` | 0.0 | none | registry store | fast |
| `registry::tests::refuses_database_from_a_newer_schema` | 0.0 | none | registry store | fast |
| `registry::tests::two_repos_cannot_claim_one_common_dir` | 0.0 | none | registry store | fast |
| `registry::tests::unknown_worktree_or_repo_is_not_found_not_ignored` | 0.0 | none | registry store | fast |
| `server::tests::a_line_that_is_not_utf8_gets_a_parse_error_and_the_connection_lives` | 0.0 | none | API server | fast |
| `spool::tests::a_huge_file_is_read_from_its_tail_and_whole_lines_only` | 0.0 | none | spool reader | fast |
| `coverage::tests::the_ledger_is_bounded` | 0.0 | none | API schema coverage | fast |
| `marker::tests::write_then_read_round_trips_with_the_exact_bytes` | 0.0 | none | enable marker | fast |
| `registry::tests::journal_commits_are_fully_synced` | 0.0 | none | registry store | fast |
| `tests::startup_creates_private_directories_and_a_second_daemon_stops_early` | 0.0 | none | daemon unit tests | fast |
| `adopt::tests::the_module_never_calls_reshare_or_writes_files` | 0.0 | real Git (temp repos) | detect-and-report of existing worktrees (2.7r) | fast |
| `coverage::tests::a_far_future_event_does_not_erase_earlier_ones` | 0.0 | none | API schema coverage | fast |
| `coverage::tests::a_future_launcher_hit_does_not_pin_last_seen` | 0.0 | none | API schema coverage | fast |
| `coverage::tests::classify_table` | 0.0 | none | API schema coverage | fast |
| `coverage::tests::delegations_are_counted_per_repository_and_reason_inside_the_window` | 0.0 | none | API schema coverage | fast |
| `coverage::tests::events_age_out_at_the_window_edge_and_the_future_waits` | 0.0 | none | API schema coverage | fast |
| `coverage::tests::every_launcher_is_missed_until_observed_and_again_when_stale` | 0.0 | none | API schema coverage | fast |
| `coverage::tests::reason_names_are_exactly_the_schema_enum` | 0.0 | none | API schema coverage | fast |
| `coverage::tests::the_window_is_seven_days_half_open_and_ignores_the_future` | 0.0 | none | API schema coverage | fast |
| `marker::tests::a_missing_git_dir_is_never_created` | 0.0 | none | enable marker | fast |
| `marker::tests::a_symlinked_marker_directory_is_refused` | 0.0 | none | enable marker | fast |
| `marker::tests::a_symlinked_marker_file_is_replaced_not_followed` | 0.0 | none | enable marker | fast |
| `marker::tests::management_maps_to_the_marker_words` | 0.0 | none | enable marker | fast |
| `marker::tests::readers_treat_anything_else_as_not_enabled` | 0.0 | none | enable marker | fast |
| `registry::tests::failed_migration_rolls_back_and_keeps_version` | 0.0 | none | registry store | fast |
| `registry::tests::ids_are_stable_and_match_the_schema_pattern` | 0.0 | none | registry store | fast |
| `registry::tests::migrate_up_is_a_no_op_when_another_connection_already_migrated` | 0.0 | none | registry store | fast |
| `registry::tests::stepwise_migrations_keep_data_in_untouched_tables` | 0.0 | none | registry store | fast |
| `server::repos_tests::timestamps_are_rfc3339_utc` | 0.0 | real Git (temp repos) | repo actions over the API | fast |
| `server::tests::all_fifteen_methods_are_wired_and_match_the_schema` | 0.0 | none | API server | fast |
| `server::tests::bind_refuses_a_directory_others_can_write` | 0.0 | none | API server | fast |
| `server::tests::bind_replaces_a_stale_socket_but_not_a_live_one_or_a_file` | 0.0 | none | API server | fast |
| `server::tests::error_table_matches_the_schema` | 0.0 | none | API server | fast |
| `server::tests::private_dir_creates_every_new_component_0700_and_checks_an_existing_one` | 0.0 | none | API server | fast |
| `space_report::tests::a_measured_tree_with_allocated_blocks_never_reports_zero_private_and_shared` | 0.0 | none | space report | fast |
| `space_report::tests::a_measured_worktree_with_files_never_serializes_as_all_zero` | 0.0 | none | space report | fast |
| `space_report::tests::a_missing_worktree_is_not_measured_and_names_no_bytes` | 0.0 | none | space report | fast |
| `space_report::tests::a_scan_that_outlasts_the_ttl_is_still_reused_by_the_next_worktree_of_the_list` | 0.0 | none | space report | fast |
| `space_report::tests::measured_values_go_to_the_wire_unchanged` | 0.0 | none | space report | fast |
| `space_report::tests::not_measured_is_all_zero_whatever_the_reason` | 0.0 | none | space report | fast |
| `space_report::tests::one_scan_serves_every_worktree_of_a_repository_until_it_expires_or_changes` | 0.0 | none | space report | fast |
| `spool::tests::a_first_poll_reads_the_old_file_then_the_current_one` | 0.0 | none | spool reader | fast |
| `spool::tests::a_replayed_line_is_counted_once` | 0.0 | none | spool reader | fast |
| `spool::tests::a_rotation_reads_the_rest_of_the_old_file_then_the_new_one` | 0.0 | none | spool reader | fast |
| `spool::tests::a_symlinked_spool_directory_is_not_followed` | 0.0 | none | spool reader | fast |
| `spool::tests::a_truncated_file_is_read_again_from_the_start` | 0.0 | none | spool reader | fast |
| `spool::tests::an_over_long_line_is_skipped` | 0.0 | none | spool reader | fast |
| `spool::tests::bad_lines_are_not_events` | 0.0 | none | spool reader | fast |
| `spool::tests::launcher_facts_are_mapped_first_match_wins` | 0.0 | none | spool reader | fast |
| `spool::tests::missing_spool_is_empty_not_an_error` | 0.0 | none | spool reader | fast |
| `spool::tests::other_names_symlinks_and_directories_are_ignored` | 0.0 | none | spool reader | fast |
| `spool::tests::parses_the_four_kinds_and_the_shims_own_example_lines` | 0.0 | none | spool reader | fast |
| `spool::tests::reads_only_new_complete_lines_and_keeps_its_place` | 0.0 | none | spool reader | fast |
| `spool::tests::reason_names_round_trip_for_every_core_reason` | 0.0 | none | spool reader | fast |
| `spool::tests::skips_junk_and_counts_it` | 0.0 | none | spool reader | fast |
| `tests::defaults_live_under_application_support` | 0.0 | none | daemon unit tests | fast |
| `tests::explicit_paths_need_no_home` | 0.0 | none | daemon unit tests | fast |
| `tests::live_intervals_are_flags_and_must_be_positive_numbers` | 0.0 | none | daemon unit tests | fast |
| `tests::missing_home_without_paths_is_an_error` | 0.0 | none | daemon unit tests | fast |
| `tests::unknown_or_dangling_flags_print_usage` | 0.0 | none | daemon unit tests | fast |

## demo lib:treepool_demo

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `args::tests::defaults` | 0.0 | none | demo helpers | fast |
| `args::tests::flags_and_both_count_spellings` | 0.0 | none | demo helpers | fast |
| `args::tests::help` | 0.0 | none | demo helpers | fast |
| `args::tests::rejects_bad_input_with_usage_exit_code` | 0.0 | none | demo helpers | fast |
| `arm::tests::branch_names_are_deterministic_so_both_arms_agree` | 0.0 | none | demo helpers | fast |
| `arm::tests::branch_names_avoid_existing_branches_and_ref_conflicts` | 0.0 | none | demo helpers | fast |
| `arm::tests::branch_names_default_to_demo_n` | 0.0 | none | demo helpers | fast |
| `report::tests::bytes_formats` | 0.0 | none | demo helpers | fast |
| `report::tests::cleanup_commands` | 0.0 | none | demo helpers | fast |
| `report::tests::clone_using_more_disk_is_a_negative_saving_shown_in_text_and_json` | 0.0 | none | demo helpers | fast |
| `report::tests::json_is_valid_and_labelled` | 0.0 | none | demo helpers | fast |
| `report::tests::median_handles_odd_even_empty` | 0.0 | none | demo helpers | fast |
| `report::tests::parity_failure_is_shown_not_hidden` | 0.0 | none | demo helpers | fast |
| `report::tests::savings_percent_and_mismatched_measures` | 0.0 | none | demo helpers | fast |
| `report::tests::text_has_the_table_and_the_caveats` | 0.0 | none | demo helpers | fast |
| `source::tests::head_size_fails_closed_on_a_missing_or_unparsable_size` | 0.0 | none | demo helpers | fast |
| `source::tests::head_size_rounds_blobs_up_and_skips_submodules` | 0.0 | none | demo helpers | fast |
| `tests::keep_budgets_the_second_arm_for_the_plain_git_worst_case` | 0.0 | none | demo helpers | fast |
| `tests::space_plan_grows_with_worktrees_and_keep` | 0.0 | none | demo helpers | fast |
| `tests::space_plan_is_at_least_twice_the_repository` | 0.0 | none | demo helpers | fast |
| `tests::worktree_count_is_bounded` | 0.0 | none | demo helpers | fast |

## demo test:demo

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `image_run_creates_compares_and_cleans_up` | 7.9 | real Git + disk image | demo end to end on a generated fixture | extended |
| `keep_leaves_worktrees_and_prints_working_cleanup` | 6.5 | real Git + disk image | demo end to end on a generated fixture | extended |
| `a_source_branch_named_like_a_demo_branch_does_not_abort_the_run` | 3.9 | real Git + disk image | demo end to end on a generated fixture | extended |
| `extents_fallback_measures_without_an_image` | 2.9 | real Git + disk image | demo end to end on a generated fixture | extended |
| `leftover_directory_of_a_detached_image_is_removed_but_a_mounted_one_never` | 2.8 | real Git + disk image | demo end to end on a generated fixture | extended |
| `delegated_forms_are_reported_and_still_correct` | 2.2 | real Git + disk image | demo end to end on a generated fixture | extended |
| `refuses_uncommitted_changes_unless_allowed` | 2.0 | real Git + disk image | demo end to end on a generated fixture | extended |
| `a_run_never_changes_global_git_config_or_path` | 1.9 | real Git + disk image | demo end to end on a generated fixture | extended |
| `a_stop_request_cleans_up_and_exits_130` | 0.6 | real Git + disk image | demo end to end on a generated fixture | extended |
| `refuses_a_partial_clone_without_fetching_anything` | 0.5 | real Git + disk image | demo end to end on a generated fixture | extended |
| `checkout_is_sized_from_head_not_from_the_working_files` | 0.5 | real Git + disk image | demo end to end on a generated fixture | extended |
| `refuses_an_operation_in_progress` | 0.5 | real Git + disk image | demo end to end on a generated fixture | extended |
| `refuses_a_repository_without_commits` | 0.2 | real Git + disk image | demo end to end on a generated fixture | extended |
| `refuses_a_path_that_is_not_a_repository` | 0.1 | real Git + disk image | demo end to end on a generated fixture | extended |

## git-shim lib:treepool_git_shim

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `spool::tests::a_full_file_that_cannot_be_rotated_drops_the_event_and_stays_at_the_cap` | 0.0 | none | shim spool | fast |
| `config::tests::a_path_with_spaces_and_equals_is_kept_whole` | 0.0 | none | shim config | fast |
| `config::tests::ignores_comments_blank_lines_whitespace_and_unknown_keys` | 0.0 | none | shim config | fast |
| `config::tests::reads_the_pinned_git_path` | 0.0 | none | shim config | fast |
| `config::tests::rejects_a_missing_empty_or_relative_pin` | 0.0 | none | shim config | fast |
| `config::tests::the_env_override_wins_over_the_file_next_to_the_binary` | 0.0 | none | shim config | fast |
| `dispatch::tests::a_handled_answer_is_returned_with_its_exit_code` | 0.0 | none | shim dispatch | fast |
| `dispatch::tests::a_supported_form_reaches_the_handler_with_context` | 0.0 | none | shim dispatch | fast |
| `dispatch::tests::repository_redirecting_environment_passes_through_before_the_handler` | 0.0 | none | shim dispatch | fast |
| `dispatch::tests::the_default_handler_always_passes_through` | 0.0 | none | shim dispatch | fast |
| `dispatch::tests::the_handler_is_never_asked_about_unsupported_forms` | 0.0 | none | shim dispatch | fast |
| `guard::tests::a_garbage_marker_still_means_nested` | 0.0 | none | shim guard | fast |
| `guard::tests::a_marker_means_nested_and_counts_up` | 0.0 | none | shim guard | fast |
| `guard::tests::no_marker_is_depth_zero_and_not_nested` | 0.0 | none | shim guard | fast |
| `guard::tests::too_deep_is_refused` | 0.0 | none | shim guard | fast |
| `handler::tests::a_marker_is_read_only_from_a_plain_file` | 0.0 | none | shim handler | fast |
| `handler::tests::paths_resolve_like_git_or_pass_through` | 0.0 | none | shim handler | fast |
| `handler::tests::the_marker_format_is_exact` | 0.0 | none | shim handler | fast |
| `parse::tests::a_missing_commit_is_the_implicit_head_and_stays_none` | 0.0 | none | shim parse | fast |
| `parse::tests::a_missing_value_for_dash_c_or_dash_capital_c_passes_through` | 0.0 | none | shim parse | fast |
| `parse::tests::auto_branch_is_only_the_bare_path` | 0.0 | none | shim parse | fast |
| `parse::tests::bare_git_passes_through` | 0.0 | none | shim parse | fast |
| `parse::tests::base_dir_applies_dash_capital_c_in_order` | 0.0 | none | shim parse | fast |
| `parse::tests::claude_reset_branch_form_passes_through` | 0.0 | none | shim parse | fast |
| `parse::tests::codex_detach_at_revision_with_overrides_is_supported` | 0.0 | none | shim parse | fast |
| `parse::tests::codex_restore_form_passes_through` | 0.0 | none | shim parse | fast |
| `parse::tests::detach_and_branch_together_or_repeated_pass_through` | 0.0 | none | shim parse | fast |
| `parse::tests::extra_positionals_the_double_dash_and_empty_values_pass_through` | 0.0 | none | shim parse | fast |
| `parse::tests::harmless_global_flags_are_skipped` | 0.0 | none | shim parse | fast |
| `parse::tests::long_and_short_detach_are_both_supported` | 0.0 | none | shim parse | fast |
| `parse::tests::no_checkout_quiet_lock_orphan_track_and_unknown_options_pass_through` | 0.0 | none | shim parse | fast |
| `parse::tests::non_utf8_arguments_are_kept_byte_exact` | 0.0 | none | shim parse | fast |
| `parse::tests::options_after_the_positionals_are_still_understood` | 0.0 | none | shim parse | fast |
| `parse::tests::orchestrator_existing_branch_checkout_passes_through` | 0.0 | none | shim parse | fast |
| `parse::tests::orchestrator_force_passes_through` | 0.0 | none | shim parse | fast |
| `parse::tests::orchestrator_new_branch_at_base_is_supported` | 0.0 | none | shim parse | fast |
| `parse::tests::other_subcommands_pass_through` | 0.0 | none | shim parse | fast |
| `parse::tests::repeated_dash_c_keeps_order_and_each_value` | 0.0 | none | shim parse | fast |
| `parse::tests::unknown_or_repo_changing_globals_pass_through` | 0.0 | none | shim parse | fast |
| `report::tests::an_explain_line_is_one_line_that_starts_with_the_prefix` | 0.0 | none | shim report | fast |
| `report::tests::every_delegate_reason_has_the_documented_wire_name` | 0.0 | none | shim report | fast |
| `report::tests::explain_is_on_only_for_exactly_one` | 0.0 | none | shim report | fast |
| `signals::tests::install_is_idempotent_and_a_signal_sets_the_token_and_is_recorded` | 0.0 | none | shim signals | fast |
| `spool::tests::a_created_line_has_the_documented_shape` | 0.0 | none | shim spool | fast |
| `spool::tests::a_line_that_cannot_fit_is_dropped` | 0.0 | none | shim spool | fast |
| `spool::tests::append_creates_the_directory_and_rotates_at_the_cap` | 0.0 | none | shim spool | fast |
| `spool::tests::append_refuses_links_and_other_file_types` | 0.0 | none | shim spool | fast |
| `spool::tests::ids_differ_for_the_same_millisecond_across_pids_and_within_one_process` | 0.0 | none | shim spool | fast |
| `spool::tests::launcher_labels_are_plain_names` | 0.0 | none | shim spool | fast |
| `spool::tests::other_kinds_carry_their_own_fields_and_nulls_are_null` | 0.0 | none | shim spool | fast |
| `spool::tests::record_gives_each_event_of_a_process_a_fresh_sequence_number` | 0.0 | none | shim spool | fast |
| `spool::tests::strings_are_escaped_and_cut_on_a_character_boundary` | 0.0 | none | shim spool | fast |
| `spool::tests::the_parent_is_a_name_not_a_path` | 0.0 | none | shim spool | fast |

## git-shim test:clone_create

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `sigterm_at_every_git_call_leaves_recoverable_state` | 36.0 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `sigkill_at_every_git_call_leaves_recoverable_state` | 27.8 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `s1_through_the_shim_with_the_clone_path_active_equals_the_oracle` | 17.5 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `forms_without_a_commit_are_created_by_clones_and_equal_plain_git` | 11.8 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `explain_prints_one_line_and_changes_nothing_else` | 11.1 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `supported_forms_in_an_enabled_repository_are_created_by_clones_and_equal_plain_git` | 11.0 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `commit_less_requests_plain_git_refuses_or_decides_itself_get_plain_gits_answer` | 10.4 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `s2_through_the_shim_with_the_clone_path_active_equals_the_oracle` | 10.3 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `only_the_enabled_marker_turns_the_clone_path_on` | 9.8 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `an_implicit_head_that_sets_up_tracking_equals_plain_git` | 7.3 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `an_unwritable_spool_never_changes_git_or_fails_it` | 6.1 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `explain_is_off_unless_the_value_is_exactly_one` | 5.5 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `a_launcher_label_that_is_not_plain_is_not_recorded` | 5.3 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `created_lines_name_the_form_and_the_target` | 3.8 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `a_commit_less_form_on_a_detached_head_equals_plain_git` | 3.8 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `unsupported_forms_pass_through_even_when_enabled` | 3.4 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `requests_plain_git_refuses_get_plain_gits_message_and_status_and_leave_nothing` | 3.4 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `a_delegated_request_runs_plain_git_with_the_original_arguments` | 3.3 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `flags_the_backend_cannot_reproduce_append_a_delegated_line` | 2.5 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `nothing_is_written_unless_the_repository_is_enabled` | 1.9 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `git_children_of_the_in_process_creation_carry_the_recursion_marker` | 1.7 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `a_marker_that_is_not_a_plain_readable_file_means_off` | 1.5 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `two_shims_at_once_append_whole_lines` | 1.4 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `a_creation_from_a_linked_worktree_uses_the_main_repositorys_marker` | 1.3 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `a_failure_after_the_work_began_is_reported_and_never_rerun_by_plain_git` | 1.3 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `a_creation_appends_one_created_line_with_the_documented_fields` | 1.0 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `the_runner_s1_worktree_is_really_created_by_clones` | 1.0 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | clone |
| `explain_output_for_a_created_worktree_is_plain_gits_plus_one_line` | 1.0 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | fast |
| `a_fifo_in_place_of_the_spool_file_does_not_block_the_shim` | 1.0 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | fast |
| `a_backend_delegation_appends_a_delegated_line_with_the_typed_reason` | 0.9 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | fast |
| `the_spool_rotates_at_the_size_cap_and_keeps_two_files` | 0.9 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | fast |
| `the_start_point_that_sets_up_tracking_equals_plain_git` | 0.9 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | fast |
| `a_hooks_path_of_dev_null_is_delegated_today_and_equals_plain_git` | 0.9 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | fast |
| `an_unborn_head_with_no_commit_is_plain_git` | 0.8 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | fast |
| `a_refusal_or_a_decline_is_a_declined_line_and_never_a_delegation` | 0.7 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | fast |
| `a_marker_in_another_repository_does_not_enable_this_one` | 0.5 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | fast |
| `redirecting_environment_passes_through_even_when_enabled` | 0.5 | real Git + clones (some images) | shim creation through clones equals plain Git, spool, markers, refusals | fast |

## git-shim test:conformance

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `s1_through_the_shim_equals_plain_git` | 16.5 | real Git + clones | shim conformance (S2) equals plain Git | clone |
| `s2_through_the_shim_equals_plain_git` | 9.9 | real Git + clones | shim conformance (S2) equals plain Git | clone |
| `a_shim_that_cannot_find_its_pin_fails_the_run_visibly` | 1.9 | real Git + clones | shim conformance (S2) equals plain Git | clone |

## git-shim test:shim

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `unknown_global_option_and_unknown_command_match` | 1.7 | real Git | shim passthrough and argument shapes equal plain Git | clone |
| `orchestrator_shape_matches` | 1.3 | real Git | shim passthrough and argument shapes equal plain Git | clone |
| `version_and_help_match` | 1.2 | real Git | shim passthrough and argument shapes equal plain Git | clone |
| `dash_capital_c_matches_including_repeats_and_relative_paths` | 1.2 | real Git | shim passthrough and argument shapes equal plain Git | clone |
| `dash_lowercase_c_matches_and_is_repeatable` | 0.8 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `failing_commands_keep_their_exit_status` | 0.8 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `new_branch_at_an_explicit_commit_matches` | 0.7 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `a_chain_of_distinct_shims_ends_in_real_git_at_the_depth_limit` | 0.6 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `claude_shape_matches` | 0.6 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `codex_creation_shape_with_overrides_matches` | 0.6 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `detached_at_an_explicit_commit_matches` | 0.6 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `no_checkout_matches` | 0.6 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `codex_restore_shape_matches` | 0.6 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `a_nested_git_call_through_path_does_not_recurse` | 0.5 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `a_shim_pinned_to_itself_stops_instead_of_looping` | 0.5 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `a_branch_that_exists_fails_exactly_like_real_git` | 0.5 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `git_progress_meter_timing_cannot_make_a_comparison_differ` | 0.5 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `working_directory_is_preserved` | 0.4 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `bare_git_prints_real_usage_and_status` | 0.4 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `environment_is_preserved` | 0.4 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `the_config_next_to_the_binary_is_used` | 0.4 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `an_absolute_path_to_real_git_bypasses_the_shim` | 0.4 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `missing_or_bad_configuration_fails_closed_without_searching_path` | 0.4 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `an_unknown_worktree_add_option_matches` | 0.4 | real Git | shim passthrough and argument shapes equal plain Git | fast |
| `stdin_is_passed_through` | 0.2 | real Git | shim passthrough and argument shapes equal plain Git | fast |

## git-shim test:signals

| Test | Seconds | Needs | Protects | Tier |
| --- | ---: | --- | --- | --- |
| `sigterm_at_every_git_call_leaves_no_child_and_a_recoverable_state` | 13.1 | real Git, signals | signal handling, no child left, recoverable state | clone |
| `a_signal_at_every_journal_step_leaves_a_recoverable_state` | 5.2 | real Git, signals | signal handling, no child left, recoverable state | clone |
| `sigint_stops_the_fill_and_leaves_no_checkout_index_behind` | 1.8 | real Git, signals | signal handling, no child left, recoverable state | clone |
| `passthrough_signal_status_and_output_equal_real_git` | 0.9 | real Git, signals | signal handling, no child left, recoverable state | fast |
| `an_inherited_ignore_of_sigint_and_sigterm_survives_the_passthrough_exec` | 0.9 | real Git, signals | signal handling, no child left, recoverable state | fast |
| `child_probe` | 0.0 | real Git, signals | signal handling, no child left, recoverable state | fast |
