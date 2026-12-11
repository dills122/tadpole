# PERF-1 skip Apple's git launcher for the Git Tadpole spawns

2026-12-08 · worker for item PERF-1 · code: `crates/core/src/git/launcher.rs` (new), `Git::spawn_path` in `crates/core/src/git/command.rs`, `crates/git-shim/src/entry.rs` · relates to Gate 1 line 2 (creation latency) · labels follow the [charter](../../swarm-charter.md) section 7

> **Superseded in part (2026-12-10, [#630](https://github.com/dills122/tadpole/issues/630)).** The shim's pass-through no longer skips the launcher: it `exec`s the pin as configured, because the launcher adds `SDKROOT`, `CPATH`, `LIBRARY_PATH` and `MANPATH` to everything Git starts and skipping it changed what users' hooks and aliases saw [measured, #630]. The skip now applies only to the Git that Tadpole itself spawns (core, the clone backend, and the shim's handler for the forms it takes over). The test named below as `pass_through_with_the_resolved_pin_matches_the_launcher_over_a_command_set` is now `pass_through_with_the_pin_matches_the_launcher_over_a_command_set`. The rest of this file is kept as written.

## Result

On macOS `/usr/bin/git` is the `xcode-select` launcher. Each call starts an `xcodebuild -license check` child before it runs the real Git. Tadpole's clone backend makes about 16 Git calls per created worktree (E1b), and the shim pins `/usr/bin/git`.

Change: the Git that Tadpole itself spawns, and the one the shim `exec`s for pass-through, is now the real Git behind the launcher, only when every check below passes. Anything else keeps today's behavior unchanged. **Which Git a user's own commands run is never changed**; the pin in `git-shim.conf` and `Git::program_path()` still say `/usr/bin/git`.

| Check | Failing it means |
|---|---|
| program is literally `/usr/bin/git` | Homebrew or any other Git is untouched |
| `DEVELOPER_DIR` unset | the launcher would honour it; no change |
| `xcode-select -p` succeeds, absolute, ends in `Contents/Developer` | missing tool, failure, relative path, Command Line Tools dir: no change |
| `<dir>/usr/bin/git` is an executable regular file (symlinks followed), not the launcher itself | missing, non-executable, dangling or looping: no change |
| core process only: `--version` of both binaries is equal | mismatch: keep the launcher |

Where it applies: `Git` spawns (`command.rs`, the one place the Git inspector wrappers run), `clone/backend.rs` `run_git`, `classify/merge.rs` `run`, and the shim (`entry.rs`: handler's Git calls and the final `exec`). Core resolves once per process (`OnceLock`) with the version check. The shim resolves once per run **without** the version check: it is short-lived and the check would cost two more processes. There the equality rests on the launcher's own rule (same developer dir) plus the test below.

Not changed, follow-up (outside this item's owned paths): the daemon's own spawns `crates/daemon/src/collect.rs:342`, `remove.rs:555`, `force.rs:432` use `Git::program_path()` and still go through the launcher. Switching each to `Git::spawn_path()` is a one-line change. `crates/demo/src/gitcmd.rs` hard-codes `/usr/bin/git` (demo tool, left alone). Every other hard-coded `/usr/bin/git` is test code.

## Tests

- `git::launcher::tests` (11 pass, 1 `#[ignore]`d): resolution table for launcher present, `xcode-select` missing or failing, binary missing, non-executable, symlink (followed) and dangling symlink, Homebrew path and a symlink to the launcher, Command Line Tools dir, `DEVELOPER_DIR` set, relative dir, a dir that resolves back to the launcher; `same_version` equal, different, missing; `the_real_resolution_matches_the_launcher_version` runs both real binaries and compares `--version`.
- `treepool-git-shim` test `pass_through_with_the_resolved_pin_matches_the_launcher_over_a_command_set`: 10 commands (version, exec-path, status, log, cat-file, rev-parse, a missing config key, a bad ref, a diff against a missing revision, an unknown command) through the shim and through plain `/usr/bin/git`; stdout, stderr and exit status are byte-equal. The other tests in that file, which already compare against plain `/usr/bin/git`, run the resolved binary too.
- `bench_per_call_launcher_vs_resolved` (`#[ignore]`d, records only, asserts nothing).

[measured] 2026-12-08, Darwin 25.6, Apple Git 2.50.1 (Apple Git-155) on both paths: `treepool-core` `launcher` tests 11 passed; `treepool-git-shim`: every test target passed (lib 54; integration targets 43, 3, 26 and 6 tests, 0 failed).

## Measurements (all rough: host load far above 8)

Host load average (1 minute) was **37 to 61 for every run below**. The task rule (no speedup claim above load 8) applies: **no speedup is claimed for creation**. Debug build, in-process, one worker running among others.

[measured, rough] per call, `git --version`, 15 calls each, `bench_per_call_launcher_vs_resolved`, load about 40 to 60:

| Binary | Run 1 | Run 2 | Run 3 |
|---|---|---|---|
| `/usr/bin/git` (launcher) | 22.1 ms | 18.7 ms | 18.4 ms |
| `/Applications/Xcode.app/Contents/Developer/usr/bin/git` | 7.8 ms | 5.4 ms | 6.4 ms |

The launcher cost 2.9 to 3.5 times the real binary in all three runs, close to the orchestrator's earlier 31.7 ms against 10.8 ms. At about 16 calls a creation that is roughly 190 to 210 ms of launcher overhead if the ratio held at normal load (this extrapolation is [modeled], not measured).

[measured, rough] one creation, clone arm, 2,000 files, `e20_creation_latency_pairs` run for the `clone-in-place` arm only, 5 runs each, alternating off/on, load 40 to 55 before each run. **Off** = the resolution disabled by a temporary switch; **on** = this change. The harness was edited locally for this run (load settling skipped, one arm) and that edit is not in the PR.

| | Runs (ms) | Median |
|---|---|---|
| off (launcher) | 1727.7, 2601.8, 2304.3, 1664.8, 1882.9 | 1882.9 |
| on (resolved) | 2272.2, 2037.2, 1862.1, 1691.1, 1828.8 | 1862.1 |

The two sets overlap almost completely (spread over 900 ms, medians 1.1% apart). **The creation measurement cannot show an effect at this load.** The per-call table is the only trustworthy signal here, and it says the overhead exists. A creation figure at load below 4 is still needed before Gate 1 line 2 is re-judged; this PR does not re-judge it. The creation harness does not use Tadpole's spawn path for its plain-Git arm, so the "plain arm inflated by one call" point is untouched.

## Not covered

- Creation latency at low load; the shim's net effect per pass-through call (it pays one `xcode-select -p` to save the launcher's `xcodebuild` child; not measured separately).
- Systems with only the Command Line Tools: unchanged on purpose, so no gain there.
- The daemon spawn sites listed above.
