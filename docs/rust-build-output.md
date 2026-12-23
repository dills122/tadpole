# Rust worktrees: what a `target/` folder costs, and what you can do about it

2026-12-10 · advice for people who use Tadpole on Rust repositories. Tadpole does not change anything in your Cargo setup; this page only tells you what we measured and what you may choose to do.

> **Status of this page.** The owner answered questions 37 to 39 on 2026-12-10 ([brief](brief.md#batch-5-2026-12-10-questions-26-to-32-34-to-36-37-to-39-and-41), [S117](sources.md)): **a docs page only** (this one; no code, no Cargo setting changed for you), **sccache is the compiler cache to try**, **Kache was seen but is not endorsed**, and a short build-settings tip is added below. The owner did not say anything about the figures; they are one worker's measurements on one Mac. Question 40 (closing [#226](https://github.com/dills122/tadpole/issues/226)) is not answered here. The earlier banner, which said these were unconfirmed recommendations, is **superseded** for 37 to 39.
>
> **Added 2026-12-12:** the section [Measured settings for worker worktrees](#measured-settings-for-worker-worktrees) records the settings now applied to Tadpole's own worker sessions, with three-checkout measurements ([S126](sources.md)). The owner adopted steps 1 and 2 there ([brief](brief.md#2026-12-12-owner-decision-rust-build-settings-for-worker-sessions-s126)); cleanup of old `target/` folders is **not decided**.

Labels: **[measured]** run on one Mac (an M1 Max, macOS 26.6, Rust and Cargo 1.97.1), one run each, in the [spike report](gates/evidence/rust-build-sharing-spike.md) ([S118](sources.md)) · **[prior]** measured earlier in [rust-target.md](gates/evidence/rust-target.md) and [rust-target-2.md](gates/evidence/rust-target-2.md) · **[read]** read on a project's own page, not run here · **[inferred]** reasoned, not run · **[unverified]** claimed or not found, not checked. Numbers come from one repository (this one) on one machine; yours will differ.

## The short version

- Each Rust worktree builds into its own `target/` folder, and Tadpole does not share that folder between worktrees. A worktree of this repository costs about 1.73 GiB of build output on top of 16 MiB of tracked files [prior].
- **Never point two worktrees at one `target/`** (a shared `CARGO_TARGET_DIR`, or `build.target-dir` in a Cargo config). In our runs it either made the second build wait for the first or ran the other worktree's code without telling you.
- For worktrees that agents build in, two optional settings cut the build output a lot: `CARGO_INCREMENTAL=0` (about 36% fewer bytes) and also `debug = 0` (about 71% fewer bytes, 27% less CPU) [measured]. They cost you incremental rebuild speed and debugger symbols. We do not turn them on for you.
- A compile cache such as sccache saves compile time on outside crates. It does **not** save disk per worktree [measured].
- Delete the `target/` of worktrees you are finished with.

## Build settings tip

If you run agents that build in your Rust worktrees, and nobody steps through that code in a debugger, put these two settings in the **environment of the shell or agent that runs Cargo** (not in the repository):

```sh
export CARGO_INCREMENTAL=0
export CARGO_PROFILE_DEV_DEBUG=0
```

- **What we measured** [measured, one run each, this repository, build only]: `CARGO_INCREMENTAL=0` alone left 310.6 MiB of `target/` instead of 482.9 MiB (36% less); with the debug setting too, 138.5 MiB (71% less) and 36.8 CPU seconds instead of 50.1 (27% less). The table and its conditions are in [the section below](#two-settings-that-shrink-the-build-output-optional).
- **What Cargo's documentation says** [read, [S119](sources.md)]: `CARGO_INCREMENTAL` set to 0 forces incremental compilation off, and `CARGO_PROFILE_<name>_DEBUG` is the environment form of the profile's `debug` setting.
- **What you give up:** debugger symbols, and slower rebuilds after a small edit [inferred; not timed].
- It is **your choice, not a Tadpole default**; Tadpole sets neither. Do not use it on a worktree you debug in. We did not measure a test build or a release build [unverified].

## What Tadpole does today

**The clone backend copies tracked files only.** Tadpole's worktree is a copy-on-write clone of an existing worktree's tracked files; files Git ignores or does not track (`target/`, `node_modules`) are not cloned [prior; `crates/core/src/clone/backend.rs`]. So a new Rust worktree starts without a `target/` and builds its own.

**What that costs.** For a worktree of this repository [prior, rust-target.md, M0]:

| | Size |
|---|---|
| Tracked files | 16.3 MiB |
| `target/` after a build plus a test build | about 1.73 GiB (1,767 to 1,798 MiB in three runs) |
| of that, `incremental/` | 44% |

The build-only run in the newer spike gave 482.9 MiB, of which `incremental/` was 46% [measured, spike section 4]. **The build output is about 30 times the size of the source for a build, and about 108 times with a test build**, and each worktree pays it again [measured and prior, spike section 3, claim 1]. The dogfood worker worktrees ran 0.3 to 2.8 GB each, so sharing the tracked files saves under 2% of what they use [prior, #226].

**What Tadpole does about it: warn, and nothing else.** The owner parked Rust sharing on 2026-12-08 ([brief](brief.md), [#170](https://github.com/dills122/tadpole/issues/170), closed): Rust build output does not count toward Gate 1, and the app keeps only the warning about a shared Cargo target directory. Tadpole reads the two Cargo config keys `build.target-dir` and `build.build-dir`, read only, to show that warning; it writes nothing to your Cargo config. The whole design for sharing build output is in [build-output-adapters.md](design/build-output-adapters.md); none of it is built for Rust.

**What we looked at and did not build.** Two ways to share build output between worktrees were measured. Neither is offered, and this page does not recommend either:

- Cloning only `target/` into a new worktree saved 23% of the space and 37% of the CPU, because Cargo still rebuilt all 6 of this repository's own crates (the new worktree's files are newer than the cloned build). Earlier runs saved 33% [measured, spike; prior, M1].
- Cloning the whole tree with file times kept rebuilt nothing and used 2.9 MiB instead of 483 MiB [measured, one run]. It also left the old worktree's paths inside the new `target/` (104 files, including debugger paths in the binaries), and the earlier review found stale-code risks. It is **not approved** ([prior, M1b and build-output-adapters 4.1.0]; the owner parked it in #170).

## Do not share one `target/` between worktrees

- Two fresh worktrees of the same commit, one `CARGO_TARGET_DIR`, builds started together: the second said "Blocking waiting for file lock on build directory" and waited about 50 seconds, the whole first build [measured].
- Two worktrees with different code and one `CARGO_TARGET_DIR` or split `build-dir`: the second worktree **ran the other worktree's code, silently, 2 of 2** [prior, M2 and M3].

Give every worktree its own `target/`. When the app sees a Cargo project with at least two worktrees that share one target directory, it shows a warning saying so; that warning is the only Rust behaviour the app has.

## Two settings that shrink the build output (optional)

These are for worktrees where agents build and nobody steps through the code in a debugger. All numbers: one cold `cargo build --workspace --locked --offline`, **build only, no test targets, debug profile, no release profile**, `-j4`, `nice 15`, this repository at one commit, one run each. The Mac was busy (load average 57 to 104), so **wall-clock seconds are not claimed, only CPU seconds**. Space is the drop in the volume's free space [measured, spike section 4].

| Setting | Space | CPU seconds | What you give up |
|---|---|---|---|
| Nothing changed (baseline) | 482.9 MiB | 50.1 | |
| `CARGO_INCREMENTAL=0` | 310.6 MiB (36% less) | 47.9 | Rebuilds after a small edit are slower [inferred; not timed] |
| `CARGO_INCREMENTAL=0` and `debug = 0` | 138.5 MiB (71% less) | 36.8 (27% less) | No debugger symbols |
| `debug = "line-tables-only"` (alone) | 401.0 MiB (17% less) | 45.8 | Less detail in debugger and backtraces [inferred] |

How to set them without editing the repository: `CARGO_INCREMENTAL=0` and `CARGO_PROFILE_DEV_DEBUG=0` in the environment of the shell or agent that runs Cargo. The spike measured `CARGO_INCREMENTAL=0` and the `profile.dev.debug` setting; the environment spelling `CARGO_PROFILE_DEV_DEBUG` is Cargo's own name for the same setting [read, [S119](sources.md)] but was not run here [unverified]. The permanent form is `[profile.dev] debug = 0` in `Cargo.toml`, which changes the repository for everyone, so that is your team's choice.

These are **your choice, not Tadpole defaults**, and we do not set them for you. A test build and a release build were not measured; expect different numbers [unverified].

## Compile caches

Tadpole does not install, configure or run any of these. Setting up any of them changes your global Cargo setup (a `rustc` wrapper), which is your call.

**sccache is the compiler cache to try** (owner answer 38, 2026-12-10; a compiler cache; Apache-2.0, first released in 2016, version 0.21.0 on 2026-12-04 [read]). Built into a temporary folder and used with a local disk cache, two worktrees of this repository [measured, spike section 4]:

- The second worktree got 36 hits from 44 cacheable compiles (81.8%). With `SCCACHE_BASEDIRS` and `SCCACHE_ALLOW_INCREMENTAL=cache` set, the third got 44 of 48 (91.7%). Binary crates and procedural macros were never cacheable, and neither were incremental crates unless that second setting is on [measured; sccache's docs say the same, read].
- **It saved no disk per worktree.** Each worktree still wrote 481.5 and 489.9 MiB of `target/`, plus 27 to 58 MiB of cache. It saves compile CPU, mostly on outside crates. CPU seconds with sccache were not comparable, because the compiling happens in its server process, outside what `time` counts.
- Its documentation says it does not cache incremental, binary or procedural-macro crates by default [read].
- The claim that Cargo itself recommends sccache was not checked for this page [unverified]. It is the most established option we found, which is why the owner named it as the one to try.

**Kache** (a Rust build cache, young): **seen, not endorsed** (owner answer 38, 2026-12-10). About 10 months old in December 2026, with one main maintainer and frequent correctness fixes [read, GitHub]. Its own README gives a different headline ("a second Firefox worktree about 3 GB new, against 16.7 GB with sccache"), and the figures an outside write-up quoted for it (8.2, 2.7 and 2.0 GB per worktree, 76%) were **not found in its own documentation** [unverified]. Its setup (`kache init`) installs a wrapper, a background service and shims; we did not run it. Its own documentation says to keep one `target/` per worktree [read], which agrees with the section above. Look at it, run it on a copy of a project you can lose, and decide for yourself.

We also read about, and do not suggest, two smaller tools (a lease pool that sets a global Git hook and is Linux only, and a build planner that replaces Cargo's own and describes itself as not ready) [read; spike section 3, claims 4b and 4c].

## Worker build limit

**Owner decision, 2026-12-13** ([brief](brief.md#2026-12-13-owner-decision-worker-build-limit-s127), [S127](sources.md)). On the 10-core M1 Max, run **at most two heavy builds or tests at once** across worker worktrees, with **at most two Cargo jobs per command**. Other workers can still read, edit and review under the [worker ceiling](swarm-charter.md#2-concurrency).

- Prefix the outermost command once, for example `scripts/heavy.sh scripts/check.sh fast` or `scripts/heavy.sh cargo test -j2`. Nesting wrappers can tie up both slots.
- When the Mac is busy, let active runs drain and have **all** workers use one slot, for example `TADPOLE_HEAVY_SLOTS=1 scripts/heavy.sh scripts/check.sh swift`. The override applies to one invocation. It cannot shrink another worker's pool.
- Give heavy Swift suites and measurements the Mac to themselves. During thermal pressure, defer heavy work until it clears.

[The wrapper](../scripts/heavy.sh) uses Python 3 and two advisory locks by default in a private (0700) `tadpole-heavy` directory under the macOS user's system temp directory. Workers on the same account share slots across worktrees. It waits for a free slot, lowers priority by 10 nice levels and defaults `CARGO_BUILD_JOBS` to 2. Keep any explicit job count within the limit. It also defaults `RUST_TEST_THREADS` to half the cores, because one test per core lets a single slot load the whole machine ([#927](https://github.com/dills122/tadpole/issues/927)); set it to override. It returns the command's status, including 75. Ctrl-C or TERM stops the command's process group. The kernel releases the lock on exit. Leave the lock files in place.

**[measured]** Six parallel workers drove load to 97–143 in [#227](https://github.com/dills122/tadpole/issues/227). In a separate comparison on the same Mac ([S127](sources.md), treepool-448, `3dcab549`, Rust 1.97.1, warm local sccache), the worker ran two `-j2` test builds each way.

| Schedule | Wall seconds | CPU seconds | One-minute load |
| --- | ---: | ---: | ---: |
| Serial | 47.19 | 122.04 | 10.29 |
| Concurrent | 28.84 | 128.46 | 10.54 |

Running both together cut wall time by 39% and used 5.3% more CPU time. There were 180 cache hits in 188 requests and thermal state stayed nominal. On 2026-12-13 an ad hoc two-slot wrapper kept three workers to two heavy runs at once, with no further fan incidents reported. These observations do not establish a safe threshold for other machines.

Item 2 of #227 was struck under Q40. The later [2026-12-12 worker settings](#measured-settings-for-worker-worktrees) adopted local sccache for compiler results only ([#749](https://github.com/dills122/tadpole/pull/749)). Each worktree still needs [its own target directory](#do-not-share-one-target-between-worktrees).

## Measured settings for worker worktrees

Added 2026-12-12 ([S126](sources.md)). This section is about the worker sessions that build Tadpole's own repository on the owner's Mac. It is not advice to change your Cargo setup, and Tadpole still sets nothing in your repositories. Labels are as above; the runs were one worker's, on one Mac, one run each, with other work running on the machine (load average 12 to 37 on 10 cores), so **CPU seconds and disk bytes are the steady columns and wall seconds are rough**.

### What is set, and where

The orchestrator set these in the **Orchestrator project configuration** (outside this repository) for every *new* worker session. These cache and profile settings stay outside `Cargo.toml`, `.cargo/config.toml`, CI and `scripts/`.

```sh
CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0
RUSTC_WRAPPER=/opt/homebrew/bin/sccache
SCCACHE_DIR=$HOME/.cache/tadpole-sccache                  # mode 0700
SCCACHE_SERVER_UDS=$HOME/.cache/tadpole-sccache/run/server.sock
SCCACHE_CACHE_SIZE=10G
SCCACHE_BASEDIRS=$HOME/.ao/data/worktrees
SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS=CARGO_MANIFEST_DIR,CARGO_MANIFEST_PATH
```

sccache 0.21.0 was installed with `brew install sccache`. Sessions that started before the change keep their old environment.

What each line does:

- `CARGO_INCREMENTAL=0` and `CARGO_PROFILE_DEV_DEBUG=0`: no incremental cache and no debug info in dev builds (the two settings from the [section above](#two-settings-that-shrink-the-build-output-optional)). They are where the disk saving comes from.
- `RUSTC_WRAPPER`: makes Cargo call sccache for each compile.
- `SCCACHE_BASEDIRS`: strips the worktree folder from the cache key, so one worktree can reuse another's compiles. `SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS` keeps two path variables whole, because sccache's own documentation warns that stripping them can bake another checkout's path into a hit [read, [S126](sources.md)].
- `SCCACHE_CACHE_SIZE=10G`: a cap. This repository needs under 0.2 GiB of cache [measured], so the cap is far from tight.

### What we measured

**Three checkouts of one commit** (`7d8f792b`), each built once with `cargo test --workspace --no-run --locked` into its own in-tree `target/`; one at a time; the checkouts were plain copies, not registered Git worktrees [measured, treepool-440 report, section 2]:

| Case | Disk, 3 checkouts | Wall, total | CPU, total | sccache hits (2nd and 3rd build) | Cache |
|---|---|---|---|---|---|
| Nothing set (Cargo defaults) | 5237 MiB | 100 s | 457 s | none | none |
| The settings and sccache with `SCCACHE_BASEDIRS` (what is configured) | 1577 MiB | 55 s | 243 s | 90 of 94 (95.7%) | 84 MiB |
| The same, `SCCACHE_BASEDIRS` unset | 1579 MiB | 63 s | 271 s | 74 of 94 (78.7%) | 124 MiB |

- Against nothing set: disk down 70%, wall down 45%, CPU down 47% for three checkouts.
- sccache does not make `target/` smaller (527 MiB against 525 MiB). The disk saving is the two settings; sccache saves compile time.
- `SCCACHE_BASEDIRS` is the difference between 78.7% and 95.7% hits, and the cache grows about 6 MiB per extra checkout path with it against about 26 MiB without. With it set, where the `target/` folder sits does not matter [measured]. The 78.7% figure explains the "20 repeated misses" the earlier spike could not account for: that run had no `SCCACHE_BASEDIRS` and a different path each time [inferred; [S126](sources.md)].
- The first, cold build costs about the same as with no cache (107.6 s of CPU against 108.5 s) [measured].
- The settings alone, one build, no sccache: 1.75 GiB down to 0.53 GiB (−70%) and CPU 152 s down to 108 s (−29%) [measured]. The three-times figures for that case (1581 MiB, 79 s, 325 s) are **[modeled]** from the one measured build.

**Release builds** (`cargo build --release --workspace --locked`) [measured, treepool-440 report, section 1]:

- `target/` is small: 142 MiB. Cargo already builds release without incremental and without debug info, so the two settings change nothing there.
- Stripping symbols saves 7 MiB (5%). Not worth a setting.
- With a warm sccache and a fresh `target/`, a release build took 11 s of wall and 50 s of CPU against 30 s and 120 s with no cache (48 of 48 hits).

**Linkers** [measured, treepool-440 report, section 3]: both Homebrew `ld64.lld` and the toolchain's `rust-lld` work on this Mac, but linking with them took **20 to 80% longer in wall time** than Apple's `ld` (about 40% less CPU). All 67 links of a test build took 4.7 s with `ld` and 5.6 s with either lld; linking is about 4.7 s of a roughly 30 s build, so even a free linker could save about 15%. **Not adopted.**

**What the real worker `target/` folders held** [measured, `du` of seven worker worktrees, treepool-440 report, section 4]: 21.2 GiB over seven worktrees, about 3.1 GiB for each established one. Everything was a debug build. `debug/incremental` was 1.9 to 3.2 GiB per worktree, about 60 to 70% of each, and it grows with use, one folder per edit session. Many files in `incremental/` and `deps/` are the same file with two names (hard links), so adding the two columns double-counts; the unique total is the `debug` column. The settings stop the growth; they do not shrink a folder that already exists. A fresh worktree with the settings is about 0.53 GiB, so seven would be about 3.7 GiB instead of 21.2 GiB [modeled: 7 × the measured 527 MiB].

### Set up sccache safely

- **Local disk only.** The cache is a folder under `$HOME` owned by you. Do not configure a remote backend (S3, GCS, Redis, WebDAV or the GitHub Actions cache). Cache entries carry no signature: whoever can write the cache can plant an object that a later build links, and with a remote or shared backend the writer is not the reader [read, spike A7]. A local cache has the same trust as `target/` (same user, same permissions).
- **Unix socket in a 0700 folder, never sccache's default.** By default the sccache server listens on `127.0.0.1:4226` over TCP with no authentication, and a compile request names the compiler to run, so any local process that can reach the port can make the server run a program as you [read, source of `src/server.rs`; spike A7]. On a one-user Mac that adds little; on a shared Mac it is a privilege problem. `SCCACHE_SERVER_UDS` puts the server on a socket instead. The socket file itself came out `srwxr-x---` (group can read), so the protection is the **0700 folder** around it:

  ```sh
  mkdir -p -m 700 "$HOME/.cache/tadpole-sccache/run"
  chmod 700 "$HOME/.cache/tadpole-sccache" "$HOME/.cache/tadpole-sccache/run"
  ```

  The Linux-only abstract socket form does not exist on macOS [read].
- **The servers stop themselves** after an idle period; `sccache --stop-server` stops one now.

### The edit-loop tradeoff

Incremental off roughly doubles to triples the time of an edit-and-rebuild: 6.2 s down to 12.5 s after editing the core crate, and 1.3 s to 3.8 s after editing a leaf crate (`CARGO_INCREMENTAL=0` with `debug = 0`; one edit each, on the earlier spike) [measured, spike A2; not re-measured on 2026-12-12]. sccache does **not** help an edit: the crate you changed is a miss. The settings also give no file and line in backtraces and no debugger symbols.

So they suit a **fresh worktree that builds once** (a worker running `scripts/check.sh` and opening a pull request). **Do not set them in a long-lived worktree you debug in or edit all day**; unset them there (`unset CARGO_INCREMENTAL CARGO_PROFILE_DEV_DEBUG`, or start a shell without them).

### Do not

- **Do not share one `CARGO_TARGET_DIR` across worktrees**, even with sccache in use: the second worktree can run the other's code without telling you (above).
- **Do not put the compiler wrapper in `.cargo/config.toml` or CI.** A `rustc-wrapper` in a committed Cargo config changes the build for everyone and would fail on a machine without sccache [inferred]. CI keeps its own cache (`Swatinem/rust-cache`, which already turns incremental off) and the pull-request checks are not changed [read, spike A4 and A5].
- **Do not use lld** (above).

### Check that it works, and turn it off

```sh
sccache --show-stats          # compile requests, hits, misses, "Cache location: Local disk"
sccache --zero-stats          # then build, then --show-stats again, to see one build
echo "$RUSTC_WRAPPER"         # empty or unset means sccache is not in use
```

Binary crates and procedural macros are never cached, so a build of only a binary shows requests that are all "non-cacheable"; build a library crate to see a write. A build with `CARGO_INCREMENTAL=1` set while sccache is the wrapper fails unless `SCCACHE_ALLOW_INCREMENTAL` is set [read, spike A4]; leave it unset.

To turn it off for one shell: `unset RUSTC_WRAPPER CARGO_INCREMENTAL CARGO_PROFILE_DEV_DEBUG`, then `sccache --stop-server`. To turn it off for every new worker, remove the lines from the Orchestrator project configuration. The cache folder is plain files; deleting `~/.cache/tadpole-sccache` should be safe when no build is running [inferred; not tried].

### Dev-only tools: nextest and cargo-expand

Neither is installed or required by the repository. Nothing in `scripts/check.sh` or CI uses them, and **a `check.sh` switch to nextest is a later, separate decision** (it changes the check script, which the [review checklist](standards/review-checklist.md) treats as its own item).

**cargo-nextest** runs the same test binaries as `cargo test`, one process per test. On this repository's fast tier (1923 tests, selected with a filter built from `scripts/ci-tiers.txt`) it took 187 and 189 s against 227 s for the `check.sh` cargo-test path at similar load, about 17% less, with no failures in four full runs [measured, spike section 2.4, load 15 to 19]. It does not run doctests.

```sh
cargo install --locked cargo-nextest
cargo nextest run --workspace --no-fail-fast
```

The plain command above runs **every** test, including the slow tiers `check.sh` keeps apart; it was **not measured** [unverified]. The measured run used a filter built from the tier table, and the 20-line script that builds it was a scratch file in the spike report, not in this repository. Keep retries at 0 (the default): a flaky test is an item to track, not something to hide.

**cargo-expand** shows what a macro generates. It needs the nightly toolchain (or `RUSTC_BOOTSTRAP`):

```sh
cargo install --locked cargo-expand
cargo expand -p tadpole-core --lib types      # 2,116 lines from the four string_id! uses [measured]
```

It is useful when debugging a `macro_rules!`, not a daily need here [measured, spike section 2.7].

### Cleanup of old `target/` folders: OPEN DECISION

**Not decided; this is not a rule.** The seven existing worker folders hold about 21 GiB, and only deleting them gives that back. What a policy would need to settle:

- **What to delete:** the whole `target/` of a finished worker session (`cargo clean` or removing the folder), or only `target/debug/incremental` (about 10 GiB of the 21 GiB, because of the hard links above [modeled, never run]).
- **Who runs it:** the orchestrator when a session ends, or the owner by hand.
- **Safety:** it must never touch a worktree with a live build, and it deletes build output only (the next build is slower; with a warm sccache a fresh build of this repository took 14 to 16 s of wall [measured]).

Nothing has been deleted. A tool such as cargo-sweep (removes artifacts older than N days) exists but was not run [read, spike A6].

### Not measured here

An end-to-end rebuild with lld (the link replay gives the ceiling); `cargo test --release`; the edit loop on 2026-12-12 (the earlier spike's numbers stand); a remote or shared cache (not wanted); a second run of any figure above; any repository other than this one.

## Housekeeping

- **Delete a finished worktree's `target/`** (`cargo clean` inside it, or remove the folder). That is where the space is.
- **Space reports can overstate what you get back.** On a worktree that had been cloned, `cargo clean -p` for one crate said it freed 264.8 MiB and the volume got back 110.1 MiB [measured]. A clone shares storage with its source, and storage that another clone still uses is not freed.
- **Many builds at once load the Mac.** Issue [#227](https://github.com/dills122/tadpole/issues/227) reports a load average of 97 to 143 with 6 workers building at once. The original spike used `-j4` and `nice 15` and did not test a rule. For our own workers, the [2026-12-13 limit](#worker-build-limit) supersedes that practice.

## What this page did not check

A release profile; test builds (the earlier runs include them [prior]); a repository other than this one; a second run of any spike number; `--remap-path-prefix` (changing `RUSTFLAGS` rebuilds every unit [inferred]); Kache itself; Windows or Linux.

## Where this comes from

- Cargo's own documentation for the two settings ([S119](sources.md)).
- The worker settings section above: the sccache and settings spike and its three-checkout measurements, 2026-12-11 and 2026-12-12 ([S126](sources.md); the reports are kept outside Git).
- The [spike report](gates/evidence/rust-build-sharing-spike.md) (2026-12-09, [S118](sources.md)): the new runs and the checks of outside tools. It also lists options not taken here (an opt-in Rust adapter that clones `target/`, an integration of sccache or Kache, a lease pool) with their effort and risks; those are proposals, not decisions, except where the status note at the top records an owner answer.
- [SPIKE-RUST and RUST-TARGET-2](gates/evidence/rust-target.md) (2026-12-08): the first measurements and the shared-folder results.
- [Build-output adapters](design/build-output-adapters.md) and the [owner's decision to park Rust sharing](brief.md) (#170).
