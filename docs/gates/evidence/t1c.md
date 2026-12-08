# T1c: Tier B invisibility, end to end through `deps::` (C1 to C5)

2026-12-08 · worker for Tier B item T1c · authority: the owner's decision of 2026-12-08 that the seed clone for npm and yarn classic is the Node dependency path; design [tier-b-dependency-sharing.md](../../design/tier-b-dependency-sharing.md) sections 3 and 7 (T1c) · tests: [`crates/conformance/tests/deps_seed.rs`](../../../crates/conformance/tests/deps_seed.rs) · raw output: [`docs/gates/data/t1c/`](../data/t1c/) · builds on T1a (#143) and T1b (#148); nothing in `crates/core/src/deps/` was touched.

Labels follow the [charter](../../swarm-charter.md) section 7: **[measured]** (a recorded run), **[inferred]**, **[unverified]**.

## Result

> **2026-12-08 addendum (end of this file): the idle stand-in below is superseded.** With FIX-3 merged (#152), the product's own `SystemIdle` answers `Yes` and every capture row was re-run once with the real scan: all pass. Finding 1 is fixed; its text and the earlier recorded files stay as the record of the stand-in run.

**The invisibility rows pass end to end on a disposable APFS image, with a stub package manager (12 default tests) and with real npm 10.9.9 and real yarn classic 1.22.19 on a small public fixture (2 `#[ignore]`d tests, recorded once each).** One finding is serious and is not mine to fix: **on the machine that ran this, the real idle detector never says "idle", so `Engine::run` always refuses `source_busy`** (section "Findings"). The tests that need a capture therefore use a stated fallback for that one call, named below.

| Design row | Test (default unless marked) | Result |
|---|---|---|
| C1a status byte-equal | `c1_status_is_byte_equal_with_and_without_the_seed`; real: row `c1_status_is_byte_equal_with_and_without_the_seed` (npm, yarn classic) | pass [measured] |
| C1b worktree equal outside `node_modules` | `c1_worktree_outside_node_modules_is_byte_equal` (npm, yarn classic, npm workspace: every entry's kind, mode, size, link and bytes); real rows (npm, yarn classic) | pass [measured] |
| C1c path audit | `c1_every_new_path_is_under_the_deps_dir_or_a_target` (npm, npm workspace); `the_audit_flags_a_path_outside_the_allowed_set` proves the audit fails on an added, a removed and a changed stray file; real rows | pass [measured] |
| C2a clone = seed = source | `c2_clone_equals_seed_entry_for_entry` (npm, yarn classic, npm workspace; `.cache` is left out of the seed by design) | pass [measured] |
| C2a clone = fresh install | real rows `c2_clone_equals_fresh_install_real_npm` and `..._real_yarn_classic`: **90 entries each, 0 differ**, also against the source, 0 differ | pass [measured], 1 run each |
| C2b verdict equals the recorded one, and the check changes nothing | `c2_pm_check_leaves_the_tree_unchanged_and_its_verdict_is_the_recorded_one` (stub); real rows `c2_pm_check_leaves_the_tree_unchanged`, `c2_pm_check_verdict_equals_the_source_verdict` (npm: exit 0 on both) and `..._equals_the_source_and_a_fresh_install` (yarn: exit 1 on clone, source and fresh install) | pass [measured] |
| C2c hidden lockfile mtime | real row `c2_hidden_lockfile_mtime_is_preserved` (npm): source and clone `.package-lock.json` mtime equal to the nanosecond after the clone **and** after the engine's own check | pass [measured] |
| C3b declared dependencies present | `c2_clone_equals_seed_entry_for_entry` (the stub tree's packages, scoped package and `.bin` link are in the clone); real rows (a fresh install has the same 90 entries) | pass [measured] |
| C4a caches denied | `c4_every_pm_process_gets_a_cleaned_environment_and_never_an_install` (every command the engine starts is on a short list, the environment keys are exactly `CleanEnv`'s, `HOME`, `TMPDIR`, the caches and both `npmrc` paths are under the stage directory, `npm_config_offline=true`, `YARN_IGNORE_PATH=1`, no install-shaped argument); `the_caches_denied_profile_really_denies` (a canary under a denied root is unreadable and unwritable through the profile, an allowed path is not); real rows `c4_the_hook_runs_with_caches_and_home_denied` (6 package-manager processes of the engine, each through `sandbox-exec` with the network and the real `~/.npm`, `~/.cache`, `~/.yarn`, `~/.yarnrc`, `~/.npmrc`, `~/.config`, `~/Library/Caches`, `~/Library/pnpm` denied) and `c4_real_cache_and_config_paths_untouched` | pass [measured] |
| C5a any doubt does nothing, end to end | `c5_a_writer_that_got_there_first_is_never_replaced` (`target_exists`, the user's file intact), `c5_a_target_git_does_not_ignore_is_never_seeded` (`target_not_ignored`), `c5_a_lockfile_that_differs_from_the_source_is_never_seeded` (`key_differs`), `c5_a_worktree_on_another_volume_is_never_seeded` (`volume_unsupported`, a second image): each asserts the refusal code, the worktree byte-equal to before, and nothing changed on the image outside `treepool/deps/` | pass [measured] |
| C5d install after publication | real row `c5_install_after_publication_reconciles` | pass, **weak**: see below |

Every default test runs the real `Engine`: real `clonefile` and `renamex_np(RENAME_EXCL)`, real `git check-ignore`, real `statfs` volume probe, a fresh disposable `hdiutil` APFS image per test. The stub package manager is a function; no `npm`, `yarn` or `node` process starts in a default test.

## Findings (reported, not patched)

1. **[SUPERSEDED by FIX-3, see the addendum] The idle detector never answers "idle" on this host, so the product's capture always refuses `source_busy`.** [measured] `is_idle_with_policy(dir, 0 s, IgnoreUnreadableOtherUid)` answers `Unknown(Permission)` for **any** directory, including a fresh empty one. A libproc probe (Python `ctypes`, read-only) found why: 62 vnode descriptors of the user's own agents (for example `UserEventAgent`, an `fskit` helper) refuse `proc_pidfdinfo` with `EPERM`, and the policy `IgnoreUnreadableOtherUid` ignores only a refused process whose owner is **another** user (`crates/core/src/clone/idle.rs`, `belongs_to_other_uid`). `Engine::new` uses `SystemIdle`, which is that policy, and `Unknown` is `No`. So on this Mac Tier B would capture nothing. **I did not change `idle.rs` or `deps/seed.rs`** (not my paths); the orchestrator was told. A product decision is needed (ignore own-uid `EPERM` too, or another detector).
   * **What the tests do about it.** `HostIdle` in the test file calls the real detector and returns its answer whenever it is definite (`Yes` or `No`). Only when it answers `Unknown(Permission)` **and** the same call on a fresh empty directory also answers `Unknown(Permission)` (the host-wide case) does it use a change-time-only check: nothing under the directory has an mtime or ctime within the settle period. The run prints `IDLE-FALLBACK` once when this happens; it is in both recorded files. The "a process has a file open in the source" refusal is not exercised here (it is covered by `idle.rs` and `deps/tests/`). The real rows keep the product's 5 s settle and wait 6 s after the source install.
2. **yarn classic's `check --integrity` is not a useful cross-check on a tree made with `--ignore-scripts`.** [measured, yarn 1.22.19] It exits 1 with `Integrity check failed` on the source, on every clone and on an independent fresh install (same text, same exit), so the engine's differential rule ("the clone must give the verdict the source gave") passes trivially. The completeness evidence for yarn classic is therefore `.yarn-integrity` plus the shape and content hashes, as design 4.4 already says; the design's "[unverified] that it is read-only here" is now measured for this fixture: the check changed no entry of the clone. [inferred] the cause is the integrity file recording the `--ignore-scripts` flag that the bare `check` does not pass.
3. **`c5_install_after_publication_reconciles` proves little.** `npm ci` deletes `node_modules` first (the design says so), and a frozen yarn install over a complete tree has nothing to do; in both runs the result equals a fresh install and the install changed 0 entries. It shows the clone does not break a later install; it does not show a saving survives one.

## What ran

* **Fixture (public).** `debug` 4.3.4, `is-number` 7.0.0, `semver` 7.5.4 and their dependencies (`ms` 2.1.2, `lru-cache` 6.0.0, `yallist` 4.0.0): 6 packages, none with an install script (`hasInstallScript` appears nowhere in the lockfile); 90 entries under `node_modules`, 91 in the seed's count, 184,939 bytes (npm) and 183,625 bytes (yarn). The lockfiles are in [`data/t1c/fixture/`](../data/t1c/fixture/). No private repository, no census candidate.
* **One preflight fetch per fixture**, public registry, unsandboxed, package caches inside the image: `npm install --ignore-scripts` and `yarn --no-default-rc install --ignore-scripts`. Its lockfile and cache were kept in a scratch directory outside Git (`TREEPOOL_T1C_PREFLIGHT`) so a harness fix never costs a second fetch; the recorded runs reuse it and say so (`PREFLIGHT reused the kept result`). **Honest count:** yarn classic, 1 fetch. npm, **2 fetches**: my first attempt failed on a harness mistake (the real idle detector, finding 1) and its image, with the fetched cache, was gone before the keeping existed; the second attempt's fetch was kept and reused by every later run. Nothing else used the network.
* **Every other process** (the source's frozen offline install, the fresh install, the engine's own `node`, package-manager version and check calls, the hand re-checks) ran through a per-process `sandbox-exec` profile that denies every outbound connection except loopback and denies read and write to the real home's package-manager paths, with `env_clear`, a throwaway `HOME` and `TMPDIR`, and every cache inside the image. `YARN_IGNORE_PATH=1` and `--no-default-rc` as in T1a. The real `~/.npm` and `~/.yarn*` were never read; their metadata is equal before and after (row `c4_real_cache_and_config_paths_untouched`). The engine itself is in-process, so only its package-manager children are sandboxed; its own reads and writes are covered by the C1c audit.
* **Disposable images only**: 384 MiB image per real test, a fresh image per default test (one test makes a second image for the other-volume row); detached on drop. `hdiutil info` at the end showed no image of this work.
* **Runs, honestly.** The ignored rows were not run exactly once: npm 5 runs, yarn 2, because of harness mistakes only (the idle wiring, a cache copy that nested one directory too deep, a sanity floor of "more than 100 entries" for a 90-entry fixture, and a yarn row that demanded exit 0 where the design's rule is differential). **No product code changed between runs** and no row was relaxed to turn a product failure green; the two row changes (the floor, the yarn verdict row) are described here and are visible in the file. The files in `data/t1c/` are the last run of each.
* **Times are not claimed.** The machine was shared (load average 6 to 11 during the runs). The engine's elapsed time is printed (about 0.8 to 1.2 s) and labelled "not a measurement".

## Not covered

* **Any real tree with install scripts** (the allow-listed `esbuild` and `fsevents` path of NC-G2): the fixture has none. T0's NC run covers that policy on larger repositories.
* **A real workspace** with real npm or yarn (the workspace variant is stub-only, `NpmWorkspace`).
* **A process holding a file open in the source** end to end: finding 1 prevents using the real detector for it; T1b and `idle.rs` test it with fakes.
* **Kill and fault rows** (C5b), the shim's output (C5c) and the hook (T2a): not this item.
* **Real yarn berry, pnpm, bun**: refused by detection; not exercised end to end here.
* **Space measurement and time**: T3.
* **CI.** The default tests need `hdiutil`; where the image cannot be created they print `SKIPPED` and pass, and `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1` turns that into a failure, as in the other conformance tests. `sandbox-exec` is used by one default test (`the_caches_denied_profile_really_denies`), which skips if it is unusable.

## Reproduce

```sh
# default tests (about 25 s; 17 images in all, one per test or variant)
cargo test -p treepool-conformance --test deps_seed

# the ignored real rows (one public fetch per package manager; keep it for retries)
mkdir -p "$TMPDIR/t1c-preflight"
TREEPOOL_T1C_PREFLIGHT="$TMPDIR/t1c-preflight" nice -n 10 \
  cargo test -p treepool-conformance --test deps_seed real_npm_fixture -- --ignored --nocapture --test-threads=1
TREEPOOL_T1C_PREFLIGHT="$TMPDIR/t1c-preflight" nice -n 10 \
  cargo test -p treepool-conformance --test deps_seed real_yarn_classic_fixture -- --ignored --nocapture --test-threads=1
```

Raw output: [`real-npm.txt`](../data/t1c/real-npm.txt) and [`real-yarn-classic.txt`](../data/t1c/real-yarn-classic.txt) (host: Darwin 25.6.0 arm64, macOS 26.6.2, node v22.23.3, npm 10.9.9, yarn 1.22.19). The files hold no home directory, repository name or credential: paths in them are image-relative.

## 2026-12-08 addendum: re-run with the real idle scan (FIX-3, #152)

Authority: the orchestrator's request after FIX-3 merged ("re-run once the rows that used the test-only mtime fallback, now with the real idle scan"). Build: `origin/main` at `d872ea9` (T1c #149, T2a #150, T2b #151, FIX-3 #152). Raw output: [`data/t1c/real-idle/`](../data/t1c/real-idle/) (`default-tests.txt`, `real-npm.txt`, `real-yarn-classic.txt`). **The earlier files in [`data/t1c/`](../data/t1c/) and the results above are kept and marked superseded for the idle-dependent rows; nothing was deleted.**

**One test-file change** (`crates/conformance/tests/deps_seed.rs`, no assertion touched): `HostIdle` used to call the old policy directly (`IgnoreUnreadableOtherUid`), which FIX-3 no longer uses in the engine, so a first re-run still printed `IDLE-FALLBACK`. It now delegates to the engine's own `SystemIdle`, and every answer is printed (`IDLE answer ...`). The mtime-only fallback stays in the file but fires only if the product detector answers `Unknown(Permission)` for an empty directory; **it did not fire in any run below**. That first re-run (default tests, before the delegation change) is discarded and not recorded.

| Run | Result [measured] |
|---|---|
| Default tests, `cargo test -p treepool-conformance --test deps_seed` | **12 passed, 0 failed, 2 ignored.** 36 `IDLE answer Yes (settle 0ns)`, 0 `IDLE-FALLBACK`, 0 `IDLE-PROBE`-driven fallbacks |
| `real_npm_fixture` (npm 10.9.9, node v22.23.3) | **All 15 rows PASS**, 1 run, 1 preflight fetch. The engine's two idle checks answered `Yes` (settle 5 s at capture, then 0). `Materialized`, 1 dir, 91 entries, 184,939 bytes. Clone equals a fresh install: 90 entries each, 0 differ; equals the source: 0 differ; hidden lockfile mtime equal to the nanosecond; check exit 0 on clone and source, tree unchanged |
| `real_yarn_classic_fixture` (yarn 1.22.19) | **All 16 rows PASS**, 1 run, 1 preflight fetch. Both idle checks `Yes`. `Materialized`, 1 dir, 91 entries, 183,625 bytes. Clone equals a fresh install: 90 entries each, 0 differ; `yarn check --integrity` exit 1 on clone, source and fresh install alike (finding 2 unchanged) |

Rows that depend on a capture and are now backed by the real scan: C1a, C1b, C1c, C2a (seed, source and fresh install), C2b, C2c, C3b, C4a, C5d (the row names are those of the first table). The C5a refusals did not depend on the idle answer and are unchanged.

* **Fetches:** one preflight fetch per fixture in this re-run (the earlier kept cache had been deleted); public registry, unsandboxed, caches in the image; everything else under `sandbox-exec` as before.
* **Not changed by this addendum:** findings 2 and 3, the "Not covered" list, the real-workspace and install-script gaps. The "process holds a file open" refusal is still tested with fakes in `idle.rs`, not end to end here.
* **No time claimed**; shared machine (load about 2 to 3 at the start of the run).
* **Not run:** `scripts/check.sh` and other crates' tests; `cargo fmt --check` and `cargo clippy -p treepool-conformance --tests -- -D warnings` were run (see the PR).
