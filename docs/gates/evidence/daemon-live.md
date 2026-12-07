# DAEMON-1: the running daemon learns, settles coverage and reads the shim spool

2026-12-07 · worker for item DAEMON-1 of alpha round 2 · closes gaps 3 and 4 of [alpha-e2e](alpha-e2e.md) and the daemon side of [2.6](2.6.md) Open (1) and (2) · code: `crates/daemon/src/server/live.rs`, `crates/daemon/src/spool.rs`, `crates/daemon/src/main.rs`, `crates/daemon/src/server/repos.rs` · tests: `crates/daemon/src/server/live_tests.rs`, `crates/daemon/src/spool/tests.rs`, `crates/conformance/tests/alpha_e2e.rs`

Labels follow the [charter](../../swarm-charter.md) section 7. **No timing or disk figure is claimed.** The host is shared with measurement workers. Test results are [measured] on this host (macOS, Apple Git 2.50.1, debug build, `--test-threads=2`); CI repeats them. The shim's format document, `shim-spool.md`, is in the SHIM-1 pull request and is not on `main` yet, so it is named here and not linked; this reader was built from the version on SHIM-1's branch (`f23f027`). If the two differ, that document is the contract.

## Result

| Gap | Before | Now |
|---|---|---|
| 3. the service does not learn of worktrees the shim makes | `mod reconcile` was dead code; only enroll and resume reconciled | `treepoold` runs the reconcile loop: a full pass every 30 s, a startup pass, and a pass limited to a repository whenever the spool shows an event or `repos.enroll`, `repos.resume` or `repos.pause` is called. A worktree made after enroll shows in `worktrees.list` and `diagnostics.status` with no pause and resume |
| 4. coverage is never `managed` | `coverage::apply_pass` was dead code | it runs after every pass; a worktree with the `treepool-managed` marker is `managed` |
| 2.6 Open (1): nothing feeds the ledger and launcher book | `launchers` and `delegations` were always `[]` | the spool reader feeds both; `diagnostics.status` reports them |
| 4.3 and 4.4 classify | inline threshold arithmetic in `repos.rs` | `classify::activity` for `activity`; `classify::merge` for `merge` in `worktrees.inspect` |

Tests that pin it (all [measured] passing): `a_worktree_made_after_enroll_is_listed_without_pause_and_resume`, `a_worktree_with_the_creation_marker_reports_managed`, `the_daemons_managed_agrees_with_the_clone_backends_inspect` (creates through the real `CloneBackend`, compares the registry with `CloneBackend::inspect`), `a_spool_event_hints_a_pass_long_before_the_periodic_one` (the periodic pass is set to one hour), `the_spool_feeds_delegations_and_launchers_in_diagnostics_status`, `a_paused_repositorys_spool_is_not_read_until_it_is_resumed`, `a_vanished_worktree_directory_is_never_pruned_by_the_live_pass`, `inspect_asks_git_for_the_merge_status_and_the_list_does_not`, and the 15 reader tests in `spool/tests.rs`. The real-binary flow in `alpha_e2e.rs` now asserts that the shim-made worktrees are listed and `managed` with no pause and resume ([measured] 4 passed, twice, about 5.5 s each).

## What runs, and what each part may do

- **Reconcile loop** (`Reconciler::spawn`, item 2.4, unchanged). After each pass `coverage::apply_pass` (item 2.6, unchanged) writes coverage from what reconcile saw, then subscribers get `events.repoChanged` (rows added, updated or removed) and, on the `worktrees` topic, one `events.worktreeChanged` per worktree whose row changed: `added` (all fields), `updated` (`presence` (also for a moved path, which keeps the worktree id and has no field of its own), `coverage`, and for a moved HEAD or branch `local_changes`, `merge`, `cleanup`, since the wire's field list has no head or branch) and `removed` (empty `fields`). The loop compares the registry with what the previous pass left; a repository seen for the first time is recorded without notifications. Test `a_worktrees_subscriber_sees_git_derived_updates_and_removals` drives a commit, a `git worktree add` and a `git worktree remove`; `an_unchanged_repository_publishes_no_worktree_events` pins silence. A change the handlers make themselves (resume's own reconcile) is announced by their `repoChanged`, not per worktree [not done]. No `attentionChanged` is sent; `diagnostics.status` carries the attention list on request [not done].
- **Spool watcher.** One thread, one poll a second over every **enabled** repository, then a hint to the loop for each repository that had events. A hint only picks what to look at sooner; Git and the disk still decide. Paused repositories are not read.
- **Nothing here deletes anything, prunes a registration because a path is missing, or writes to a repository or to a spool.** Unknown stays unknown: a worktree with no evidence keeps its coverage.
- Flags for tests and for anyone who wants it faster: `treepoold --reconcile-secs <n> --spool-ms <n>` (positive integers). Defaults 30 s and 1000 ms. The default pass interval is a choice, not a measured value [unverified].
- Without `start_live` (the unit tests of the RPC handlers) no thread runs and `launchers` and `delegations` stay `[]`.

## (b) Coverage and the backend: what was done instead of calling `inspect`

The brief asked the reconcile path to ask the backend (`CloneBackend::inspect`, the journal). It does not call `inspect` on each pass, on purpose:

- For a managed worktree `inspect` measures every tracked file against its siblings (`CloneBackend::measure`). Doing that for every worktree on every pass is the expensive scan the space item (SPACE-1) owns, and the schema's space fields are SPACE-1's.
- The answer `inspect` gives for coverage is one file test: the `treepool-managed` marker in the worktree's Git admin directory (`CloneBackend::locate`). `reconcile.rs` reads the same file (`MANAGED_MARKER`), and `apply_pass` turns it into `Managed`. The test `the_daemons_managed_agrees_with_the_clone_backends_inspect` creates one worktree through the real backend and one with plain Git and checks that the daemon and `inspect` agree on both [measured]. If the backend ever changes what makes a view managed, that test is the one that breaks.
- Pending: an operation record without the marker reads as `pending` (`Origin::Creating`), as in the backend.

What is not done: the journal is not read by the daemon. The marker is written only when a creation finishes, so a creation that died before that is `pending` or unseen, never `managed`.

Timing caveat [inferred]: a worktree can be listed by Git a moment before the backend writes its marker, so it may read `missed` for one pass and then `managed`. `missed` is never sticky against evidence.

## (c) The spool reader

`crates/daemon/src/spool.rs` follows the shim's "Reading rules for the daemon": untrusted bytes, `O_NOFOLLOW | O_NONBLOCK` and regular files only, a symlinked spool directory not followed, whole lines only, at most 256 KiB + 2 KiB per file per poll, lines over 2048 bytes skipped, bad lines skipped and counted, a cursor of (device, inode, offset) per repository, rotation handled (the rest of `events.old.jsonl`, then the new `events.jsonl`), the last 4096 ids remembered so a re-read adds nothing.

| Event `kind` | Daemon does |
|---|---|
| `created` | `Ledger::record_created`, observe the launcher, hint a pass for the repository. Coverage is **not** set from it |
| `delegated` | `Ledger::record_delegated(reason)`, observe the launcher, hint a pass (plain Git made the worktree) |
| `declined`, `failed` | observe the launcher, hint a pass. No ledger entry |

Launcher naming is the document's first-match rule: `label` equal to a wire name, then the last component of `shim_dir` equal to a wire name, then `parent_exe` (`claude` is `claude_cli`; `ao` or `ao-…` is `orchestrator`; `zsh`, `bash`, `fish`, `sh`, `dash` is `plain_terminal`; `node` and anything else names nothing). It is [inferred], not run against a live launcher; Codex desktop cannot be named from `parent_exe` and needs a label or a shim directory [unverified].

Restart: the ledger and the launcher book are rebuilt from the two files, so a restart loses only what fell out of the 7-day window or the rotation. `diagnostics.status` lists all four launchers once the daemon reads spools, `missed` until a hit; before that (no live loops) it lists none.

Not done: the daemon does not delete a consumed `events.old.jsonl` (the document allows it; it is not needed, and a read-only reader is simpler to trust).

## (d) Classify modules

- `activity`: `classify::activity::assess` with `InactivityPolicy::from_settings(app, repo override)`; the idle detector is **not** asked (it walks the directory), only the recorded last-activity time. The wire is unchanged: `active`, `idle` or `unknown`, `inactive_days` set for the first two. Differences from the old inline code, both toward "unknown, not a guess": a recorded time in the future is `unknown` (was `active`, 0 days); an invalid setting (zero, negative, over 10,000 days) is skipped and the next layer applies.
- `merge`: `classify::merge::assess` in **`worktrees.inspect` only**, with the registry unlocked while Git runs. `worktrees.list` keeps `unknown` (one Git process per row would make a list slow). The repository's `merge_target` setting is the target, else Git's default is detected. `stale` is true when the answer leans on a target that is stale or never fetched. The question is asked of the worktree's own `HEAD`, not of the commit the registry cached (a commit or checkout raises no hint, so the row can be up to one pass old). If the worktree directory is gone, or its `HEAD` is not the commit the row shows, `merge` is `unknown` with `checked_at` null and `stale` true until the next pass refreshes the row (test `inspect_does_not_present_a_stale_commits_merge_status_as_current`). The list and the inspect of one worktree therefore differ in `merge` only; the existing test now says so. A client that wants the list to show merge status needs a decision on cost (a per-repository cache), which is not made here.

## Changes outside the daemon's own files, and why

- `crates/conformance/tests/alpha_e2e.rs` (ALPHA-E2E's file): it asserted gap 3 as it was ("the shim-made worktree is not listed until pause and resume"), which this change fixes. The test now starts the daemon with `--reconcile-secs 1` and asserts that the shim-made worktrees are listed and `managed`. For the worktree made while paused it asserts "listed, and `unmanaged` or `missed`, never `managed`": which of the two depends on whether a pass saw it before the resume, so a worktree created while paused and first seen after resume reads `missed` [measured: seen once]. This is the existing 2.6 rule (a found-later worktree in an enabled repository is a miss), not new behaviour.
- `docs/alpha.md` and `scripts/alpha-smoke.sh` still list gaps 3 and 4 as known gaps. They belong to UX-1; they should say so only after this is merged.

## Open

1. The launcher mapping is the shim document's proposal; no live launcher was run [unverified].
2. No `events.attentionChanged` after a pass (see above).
3. `merge` in the list (cost decision, above).
4. The spool poll is a one-second timer, not a file-system event. At one `stat`, `open` and read per enabled repository a second it is cheap for a few repositories; for hundreds it would want `kqueue` [unverified, not measured].
5. A `treepool release --purge` (UX-1) removes the spool with the rest of `<common>/treepool/`; the reader treats a vanished spool as empty and starts again if it reappears.
