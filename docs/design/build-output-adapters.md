# Build-output adapters

Archived 2026-12-17 · [Full original](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/design/build-output-adapters.md) · [Restore from the tag](../archived/research-2026-12-17.md)

BO-0 (2026-12-08) proposed a shared seed engine with an adapter per ecosystem. It documents design options. See [Rust build output](../rust-build-output.md) for current guidance, the [measurements](../gates/evidence/rust-target.md) and [sources](build-output-sources.md) for evidence, and the [brief](../brief.md) for decisions.

## Build advice from the Space screen

The app's Space screen linked here for three ecosystems until it was removed on 2026-12-30 ([S147](../sources.md)). The original proposals below predate the Gate 1e measurements.

### 4.3 C and C++ (CMake and Ninja)

Keep a separate build directory per worktree. CMake records the source and build paths in its cache. A compiler cache such as ccache can reuse compiled objects across directories. Its file-clone option needs a cache on the same volume for APFS sharing. [Gate 1e](../gates/gate-1e.md#1-verdict) skipped C-1 because ccache was unavailable, so the disk saving remains unverified. [Original C and C++ analysis](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/design/build-output-adapters.md#43-c-and-c-cmake-and-ninja)

### 4.4 Go

Go shares a build cache across worktrees. Building with `-trimpath` can help reuse compiled packages by removing worktree paths. In [Gate 1e G-1](../gates/gate-1e.md#1-verdict), cache growth was 67.4% of the baseline, above the 50% target. [Original Go analysis](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/design/build-output-adapters.md#44-go)

### 4.6 JVM (Gradle and Maven)

Gradle can reuse task outputs with `org.gradle.caching=true`. Each worktree still holds its unpacked outputs. [Gate 1e J-1](../gates/gate-1e-swift-jvm.md#verdict) measured no disk saving and a median time reduction of 12.4% on a small Gradle project. Maven was outside that test. [Original JVM analysis](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/design/build-output-adapters.md#46-jvm-gradle-and-maven)

### 6.2 Go/no-go tests, fixed now

See the [original test criteria](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/design/build-output-adapters.md#62-gono-go-tests-fixed-now) registered before the measurements.

### 6.3 Staged items

The [original work plan](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/design/build-output-adapters.md#63-staged-items) lists BO-6, the Space screen advice, and BO-7, the measurements.
