# Rust worktrees: what a `target/` folder costs, and what you can do about it

2026-12-10 · advice for people who use Tadpole on Rust repositories. Tadpole does not change anything in your Cargo setup; this page only tells you what we measured and what you may choose to do.

> **Status of this page.** The owner answered questions 37 to 39 on 2026-12-10 ([brief](brief.md#batch-5-2026-12-10-questions-26-to-32-34-to-36-37-to-39-and-41), [S117](sources.md)): **a docs page only** (this one; no code, no Cargo setting changed for you), **sccache is the compiler cache to try**, **Kache was seen but is not endorsed**, and a short build-settings tip is added below. The owner did not say anything about the figures; they are one worker's measurements on one Mac. Question 40 (closing [#226](https://github.com/dills122/tadpole/issues/226)) is not answered here. The earlier banner, which said these were unconfirmed recommendations, is **superseded** for 37 to 39.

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

## Housekeeping

- **Delete a finished worktree's `target/`** (`cargo clean` inside it, or remove the folder). That is where the space is.
- **Space reports can overstate what you get back.** On a worktree that had been cloned, `cargo clean -p` for one crate said it freed 264.8 MiB and the volume got back 110.1 MiB [measured]. A clone shares storage with its source, and storage that another clone still uses is not freed.
- **Many builds at once load the Mac.** Issue [#227](https://github.com/dills122/tadpole/issues/227) reports a load average of 97 to 143 with 6 workers building at once. The spike limited itself with `-j4` and `nice 15` and did not test a rule, so we have no measured limit to give you [unverified].

## What this page did not check

A release profile; test builds (the earlier runs include them [prior]); a repository other than this one; a second run of any spike number; `--remap-path-prefix` (changing `RUSTFLAGS` rebuilds every unit [inferred]); Kache itself; Windows or Linux.

## Where this comes from

- Cargo's own documentation for the two settings ([S119](sources.md)).
- The [spike report](gates/evidence/rust-build-sharing-spike.md) (2026-12-09, [S118](sources.md)): the new runs and the checks of outside tools. It also lists options not taken here (an opt-in Rust adapter that clones `target/`, an integration of sccache or Kache, a lease pool) with their effort and risks; those are proposals, not decisions, except where the status note at the top records an owner answer.
- [SPIKE-RUST and RUST-TARGET-2](gates/evidence/rust-target.md) (2026-12-08): the first measurements and the shared-folder results.
- [Build-output adapters](design/build-output-adapters.md) and the [owner's decision to park Rust sharing](brief.md) (#170).
