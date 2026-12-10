# Gate 1d: line 4 on non-Node repositories (Rust, C#, C++, Go, Python)

2026-12-07 · worker for the owner-authorized evidence task G1d (2026-12-07) · parent: [gate-1b.md](gate-1b.md) (the Node run this repeats), [gate-1c.md](gate-1c.md) (same-volume pnpm store) · harness: `g1d_space.rs` (archived in tag `archive/conformance-g1-latency-harnesses-2026-12-09`) · raw data and summarizer: [`data/g1d/`](data/g1d/).

Labels: **[measured]** (a committed raw record), **[modeled]** (arithmetic on measured numbers), **[inferred]**, **[unverified]**. Repositories are labels only. `R3` is the repository of the same label in G1b (its Go module this time, not its pnpm part), `R8` is G1b's `R8`; `R12`, `R13`, `R14` are new in this run. Names are held by the owner outside Git.

No criterion was changed. The line stays as Gate 1 fixed it: at least 50% less incremental physical space than plain Git on each of at least 3 repositories, after the workload, with the 64 MiB noise floor on the plain-minus-clone gap. This document reports what a set of non-Node repositories does against that line. It does not re-decide line 4.

## Verdict

**1 of the 5 repositories reaches 50% with the gap above the floor.** [measured free-space deltas; percentages modeled from them]

| Repo | Language, class | Worktrees | Pairs | Plain Git (MiB) | Clone arm (MiB) | Less than plain Git | Range over pairs | Gap (MiB) | 50% line | 64 MiB floor |
|---|---|---|---|---|---|---|---|---|---|---|
| R12 | C#, .NET 10, large tracked data | 5 | 3 | 1,914.2 | 101.5 | **94.7%** | 94.7 to 94.7% | 1,812.6 | **met** | met |
| R13 | C++, CMake and Ninja, large tracked data | 5 | 3 | 855.7 | 432.7 | **49.4%** | 49.4 to 49.4% | 423.0 | **not met (0.6 points short)** | met |
| R3 | Go, 3 modules, whole repository tracked | 5 | 3 | 354.8 | 213.8 | **39.7%** | 39.7 to 39.8% | 141.0 | not met | met |
| R14 | Python, wheels only into a venv, small tracked data | 5 | 3 | 615.7 | 580.7 | **5.7%** | 5.7 to 5.7% | 35.0 | not met | **not met** |
| R8 | Rust, one library crate, debug build | 5 | 3 | 2,129.9 | 2,102.1 | **1.3%** | 1.0 to 1.4% | 27.8 | not met | **not met** |

Medians of 3 pairs, free-space delta of a fresh isolated image per arm per pair, at the end of the workload (create, restore dependencies, build, edit and rebuild, revert and rebuild). Arm order alternated with the pair index. All 30 arm runs (5 repositories, 3 pairs, 2 arms) ran every command with exit status 0; no creation was delegated; every worktree's tracked diff was empty after the revert (150 of 150); no network was used in any measured run. Per-pair values are in [`data/g1d/summary.md`](data/g1d/summary.md). Pairs agree to within 0.1 point except R8 (1.0 to 1.4%).

**What decides the number is the ratio of tracked bytes to private bytes per worktree, not the language.** The clone arm shares the tracked files and nothing else. What each worktree writes on its own (build output, a virtual environment) is paid in full by both arms. Plain Git arm, MiB per worktree, medians:

| Repo | Tracked files + Git metadata | Dependency step | Build output | Edit and rebuild | Private bytes (last three) | Tracked share of the plain total [modeled] |
|---|---|---|---|---|---|---|
| R12 | 365.2 | 0.9 | 14.7 | 2.1 | 17.7 | 95.4% |
| R13 | 87.8 | 0.7 | 82.7 | 0.0 | 83.4 | 51.3% |
| R3 | 29.0 | 0.0 | 40.9 (see note) | 1.0 | 41.9 | 40.9% |
| R14 | 7.4 | 114.8 | 1.0 | 0.0 | 115.8 | 6.0% |
| R8 | 5.9 | 0.0 | 403.9 | 16.4 | 420.3 | 1.4% |

Note on R3: Go keeps its build cache in a directory shared by every worktree of the image, so the 40.9 MiB is the cache's growth divided by 5 (207.6 MiB total, the same on both arms; the worktrees themselves hold no build output). The cache did not hit across worktrees: Go's compile actions embed the directory, and each worktree has its own [inferred, not tested].

## Selection, made before the run, and why

The owner's repositories were listed read-only (`git ls-tree` at `HEAD`, aggregates only). Candidates that have a lockfile or manifest for Rust, C#, Python, Go, C++ or Kotlin were taken in, then cut by three rules: tracked data large enough that 5 worktrees can clear the 64 MiB floor (about 13 MiB per worktree or more), a toolchain already installed here (nothing was installed), and build scripts that can be read and judged safe.

| Label | Language | Tracked | Why chosen |
|---|---|---|---|
| R3 | Go | 24.3 MiB, 1,356 files | pure Go, three modules, no cgo, no generate step run by a build; clears the floor with whole-repository worktrees (its pnpm part is not installed) |
| R12 | C# | 352.1 MiB, 4,901 files | largest tracked data of any non-Node repository; a restore and build of three of its projects (not the hosted app-host project, to keep a hosted SDK out of the run) |
| R8 | Rust | 104.2 MiB nominal, 440 files | the one Rust repository with large tracked data; `cargo build -p` of its library crate, lockfile-pinned, offline |
| R13 | C++ | 66.5 MiB, 6,450 files | the repository's own CMake and Ninja helper build against the installed LLVM (exact version it pins) |
| R14 | Python | 6.5 MiB, 320 files | the largest-tracked Python repository with a lock file; **below the floor by construction** (5 × 7.4 MiB), included so that Python is covered |

Five repositories, five languages, at least two as required.

## Skipped and not run, by reason

| What | Why |
|---|---|
| Kotlin (one repository, Gradle) | Gradle Kotlin-DSL build scripts are executable code and the repository tracks a wrapper jar that downloads a Gradle distribution. I could not judge that safe in the time and with the tools I had, so it was not run. Not a statement that it is unsafe. |
| R7 (Rust, large) | Vendored C library builds (an OpenSSL and a TLS library compiled from source by build scripts) and 4.5 MiB tracked, below the floor. |
| R9 (Rust, many worktrees) | 1.2 MiB tracked, below the floor. |
| R10 (Rust, submodules) | Delegates to plain Git (Gate 1 line 5); nothing for the clone arm to measure. |
| Rust forks of a Node monorepo (2 repositories), R1's Rust part | Mixed Rust and Node trees with 5,000+ files; not attempted. The Node side is G1b's. |
| Two other Go repositories, five other Python repositories | Tracked data 0.0 to 6.5 MiB each: below the floor for 5 worktrees, and each adds a language already covered here by a repository at least as large. |
| Four other C# checkouts | Copies of R12's codebase at other commits; not separate repositories. |
| R11 (many small files, no build) | Nothing to build. |
| This repository (Rust) | 1.4 MiB tracked, below the floor. |

## What was approved and what ran

Approval: the owner's task of 2026-12-07 (same terms as G1b). Same safety rules: copies only, no secrets, no sudo, no global install or configuration change, scripts read before they run, any repository whose scripts could not be judged skipped.

* **Copies only.** The originals were read with `git ls-tree` and `git count-objects` (`GIT_OPTIONAL_LOCKS=0`) and copied with `git clone --local --no-hardlinks` into a fresh isolated `hdiutil` APFS image per arm per pair. Nothing was installed, fetched into or built in an original. No untracked file was copied.
* **Scripts read first, before anything ran.**
  * R8: the dependency closure of the one crate (78 packages of which 9 are the repository's own, listed with `cargo tree`, scripts not run): the repository's own build script of that crate (links a system framework and sets a library name) and **11 third-party build scripts**, extracted from the fetched archives and read. Each one is a compiler version probe (`rustc --version`), a `cfg` emitter, or writes a generated file to its own output directory. None opens a socket, reads a credential or writes elsewhere. The build also runs the closure's procedural macros as the compiler does.
  * R12: no custom build target, `Exec` task or `UsingTask` in the repository's project files. Of the fetched packages (100), one ships a build target that runs a native tool (the protobuf compiler of the gRPC tools package, run on the repository's `.proto` file) and a few ship Roslyn analyzers and source generators that run inside the compiler. Their MSBuild targets were read; the only file operation outside item manipulation is a `Delete` of the compiler's own expected outputs. **Judged safe, with the sandbox as the backstop**: this is third-party native code and generators running under the profile below, not code I read in full.
  * R13: the top-level CMake file has no `execute_process`, custom command, `FetchContent` or download; the declared build is `cmake` configure and `cmake --build` of one target.
  * R3: `go build` only; the module has no cgo; the `go:generate` line in the tree is not run by a build.
  * R14: wheels only (`--only-binary=:all:`), hash-checked (`--require-hashes`), so no `setup.py` or build backend runs at all.
* **One network fetch per repository** (`record_g1d_fetch` (archived in tag `archive/conformance-g1-latency-harnesses-2026-12-09`)): lockfile-pinned packages only (`cargo fetch --locked`, `dotnet restore`, `go mod download`, the lock exported to hashed requirements and `pip download`) into a seed directory outside Git, in a disposable clone. No project script runs in the fetch. R13 needs no fetch. Seed sizes: R3 14 MiB, R12 565 MiB, R8 337 MiB, R14 19 MiB.
* **Every image gets a real copy of its seed before the baseline reading**, so the package caches (Cargo registry, NuGet packages, Go module cache, pip wheelhouse) live on the same volume as the worktrees and cost both arms the same. The per-worktree columns are what each worktree adds on top; the caches' starting size is in neither arm's number.
* **A stricter sandbox than G1b.** Every measured command ran under `sandbox-exec` with: no outbound network except loopback; **no file write anywhere except the image**, `/dev` and the per-user temporary folders; for C# only, writes to three name prefixes under `/tmp` that .NET and MSBuild insist on and that ignore `TMPDIR` (found when a multi-project restore hung under the first profile; the denial was read from the system log). `env_clear` plus a short list: throwaway `HOME` and `TMPDIR` in the image, caches by explicit variable, offline switches (`CARGO_NET_OFFLINE`, `GOPROXY=off`, `PIP_NO_INDEX`), telemetry off, no build servers left running. The fetch used the same write restriction with the network on.
* **Toolchains** were the ones already on this machine, by path: the default Rust toolchain (its own `cargo`, not the rustup shim), .NET SDK 10.0.400 (the repository pins 10.0.302 with roll-forward), Go 1.27.2, Python 3.12.13 for the venv, CMake and Ninja with LLVM 22.1.8. Versions are in [`host.jsonl`](data/README.md).

### The workload, per arm per pair

1. Fresh image; seed cache copied in; the source checkout is a clone of the original (never built). Baseline free space is read after that.
2. **created:** 5 worktrees, one request each. Plain Git is `git worktree add`; the clone arm is `CloneBackend::create` through `CloneArm`.
3. **deps:** per worktree, offline from the image's cache: `cargo fetch`; `dotnet restore` of three projects; `go mod download`; CMake configure; a virtual environment plus `pip install`.
4. **built:** the repository's declared build, per worktree, 3 at a time: `cargo build -p <crate>`; `dotnet build` of the three projects; `go build ./...`; the CMake target; **byte-compilation of the tracked sources for Python, which has no build of its own, so this step is [modeled] work and not a declared build**.
5. **edited:** one tracked source file (the first by path under a fixed folder, same file on both arms, one appended newline, even worktrees in place and odd ones by atomic rename) and a rebuild.
6. **reverted:** the edit reverted with `git checkout` and a rebuild. This is the pass-line reading.

Space only: free-space delta of the image read until two readings agree, with the extent accounting of items 0.8 and E24 as the second measure. 3 pairs, **one run, no retries**. A 2-worktree plain-arm preflight per repository (5 records, [`preflight.jsonl`](data/README.md)) ran first to check that the workload runs inside the sandbox at all; all 5 were valid and none changed the plan. Load was high (one-minute load average 6 to 60 at arm starts, other sessions on the machine). Space is not timing; no latency is claimed.

## Per stage

MiB, medians of 3 pairs, free-space deltas. "Created" is the tracked-only reading.

| Repo | Stage | Plain Git | Clone arm | Less than plain Git | Gap | Gap at least 64 MiB |
|---|---|---|---|---|---|---|
| R3 | tracked only (created) | 145.0 | 3.9 | 97.3% | 141.1 | yes |
| R3 | after dependencies | 145.0 | 4.0 | 97.3% | 141.1 | yes |
| R3 | after build | 349.7 | 208.6 | 40.3% | 141.1 | yes |
| R3 | after edit and rebuild | 354.8 | 213.8 | 39.7% | 141.0 | yes |
| R3 | after revert and rebuild | 354.8 | 213.8 | **39.7%** | 141.0 | yes |
| R12 | tracked only (created) | 1,826.0 | 13.3 | 99.3% | 1,812.7 | yes |
| R12 | after dependencies | 1,830.5 | 17.9 | 99.0% | 1,812.7 | yes |
| R12 | after build | 1,903.8 | 91.2 | 95.2% | 1,812.7 | yes |
| R12 | after edit and rebuild | 1,914.2 | 101.5 | 94.7% | 1,812.6 | yes |
| R12 | after revert and rebuild | 1,914.2 | 101.5 | **94.7%** | 1,812.6 | yes |
| R8 | tracked only (created) | 29.7 | 1.4 | 95.4% | 28.3 | **no** |
| R8 | after dependencies | 29.7 | 1.4 | 95.4% | 28.3 | no |
| R8 | after build | 2,049.1 | 2,020.2 | 1.4% | 28.9 | no |
| R8 | after edit and rebuild | 2,133.4 | 2,105.5 | 1.3% | 27.9 | no |
| R8 | after revert and rebuild | 2,129.9 | 2,102.1 | **1.3%** | 27.8 | no |
| R13 | tracked only (created) | 439.0 | 16.0 | 96.4% | 423.0 | yes |
| R13 | after dependencies (configure) | 442.4 | 19.4 | 95.6% | 423.0 | yes |
| R13 | after build | 855.7 | 432.6 | 49.4% | 423.1 | yes |
| R13 | after edit and rebuild | 855.7 | 432.7 | 49.4% | 423.0 | yes |
| R13 | after revert and rebuild | 855.7 | 432.7 | **49.4%** | 423.0 | yes |
| R14 | tracked only (created) | 36.8 | 1.1 | 97.1% | 35.8 | **no** |
| R14 | after dependencies (venv, pip) | 610.6 | 574.9 | 5.9% | 35.8 | no |
| R14 | after build (byte-compile) | 615.7 | 579.9 | 5.8% | 35.8 | no |
| R14 | after edit and rebuild | 615.7 | 580.3 | 5.8% | 35.4 | no |
| R14 | after revert and rebuild | 615.7 | 580.7 | **5.7%** | 35.0 | no |

Every repository shows 95 to 99% less than plain Git at creation, as in G1 and G1b. The saving then falls by the amount of the repository's own untracked bytes: the build for R3, R8 and R13, the virtual environment for R14. Only R12's untracked bytes stay small next to its tracked data.

## Where the bytes sit: extent accounting after the workload

Distinct bytes on disk, MiB, medians. The tracked column includes the source checkout (the same on both arms, in the baseline). "Shared" is the bytes shared between files of the category (extents shared by clone or hard link).

| Repo | Arm | Tracked | Dependencies (per worktree) | Build output | Output shared between files | Git directory growth | Unmeasurable files (tracked / deps / output) |
|---|---|---|---|---|---|---|---|
| R3 | plain / clone | 167.8 / 28.1 | 0 / 0 | 0 / 0 (cache outside the worktrees) | 0 | 1.0 / 1.0 | 30 / 0 / 0 |
| R12 | plain / clone | 2,172.3 / 362.1 | 0 / 0 | 165.8 / 165.7 | 139.1 | 3.1 / 3.1 | 54 / 0 / 35 |
| R8 | plain / clone | 31.1 / 5.5 | 0 / 0 | 2,087.7 / 2,087.7 | 95.5 | 0.4 / 0.4 | 18 / 0 / 130 |
| R13 | plain / clone | 503.5 / 83.9 | 0 / 0 | 415.9 / 415.9 | 0 | 3.8 / 3.8 | 0 / 0 / 0 |
| R14 | plain / clone | 42.8 / 7.9 | 560.8 / 560.8 | 4.9 / 4.9 | 0 | 0.3 / 0.3 | 96 / 745 / 0 |

Build output and dependencies are **identical on both arms**: the clone arm's creation clones do not reach untracked files. For R12 and R8 some build files share extents with each other on both arms (hard links or copy-on-write copies made by the build tools), which is why the free-space delta of the build (R12: 73 MiB for 5 worktrees) is below the distinct bytes (166 MiB) and why allocated-byte sums would overcount; the free-space delta is the ground truth for the line. The shared package caches did not grow in R8, R12 and R14 (extraction and compilation happen in the worktree) and grew 207.6 MiB in R3 (the Go build cache), the same on both arms.

### What the miss is made of, and what sharing would need [modeled]

From the free-space deltas. The share is of the clone arm's **dependency-plus-build** bytes, which are private to every worktree on both arms; sharing them would need a mechanism Tadpole does not have (a shared `target/` or build cache, a store for a virtual environment). Arithmetic only; nothing was built.

| Repo | Clone total | Creation | Dependency step | Build | Edit and revert | Dependency + build share of the clone total | Share of those bytes that would have to be shared to reach 50% |
|---|---|---|---|---|---|---|---|
| R12 | 101.5 | 13.3 | 4.6 | 73.3 | 10.4 | 76.7% | already at 50% |
| R13 | 432.7 | 16.0 | 3.4 | 413.3 | 0.0 | 96.3% | 1.2% |
| R3 | 213.8 | 3.9 | 0.0 | 204.6 | 5.2 | 95.7% | 17.8% |
| R14 | 580.7 | 1.1 | 573.8 | 5.1 | 0.7 | 99.7% | 47.1% |
| R8 | 2,102.1 | 1.4 | -0.0 | 2,018.8 | 81.9 | 96.0% | 51.4% |

R13 is the near miss: 1.2% of its private bytes (about 5 MiB of 413) is the whole difference between 49.4% and 50%. It is a single configuration of a single build and it is not a pass.

## Caveats (read before using the verdict)

1. **R8's tracked size is nominal.** One tracked file of exactly 100 MiB is almost entirely zero bytes (a test disk image; in an 8 MiB sample 6,495 bytes are not zero). A plain worktree costs only 5.9 MiB, not 104 MiB, so R8's tracked data is physically small and the repository is below the floor for that reason, not because it is small in Git [measured; why the file costs nothing on checkout was not investigated, [inferred] it is stored sparse]. The 104.2 MiB in the table above is the logical size.
2. **Whole-repository worktrees.** R3, R12, R13 and R14 are repositories with other content (a JavaScript workspace, documentation, test data); the worktrees hold all tracked files, as a user's would, and the build covers one part of each. R12's 95% comes from tracked content that is mostly not the source of the three built projects (documentation, planning notes and a few files of 13 to 79 MB): it says what Tadpole saves on this repository, not on a typical one.
3. **Subsets of the declared build.** R12: three of its projects, not its solution (the hosted app-host project was left out so that no hosted SDK ran). R3: `go build ./...` only, not the Makefile's JavaScript build. R13: one CMake target with the default backends. R8: debug profile, one crate with default features. R14: no build exists; byte-compilation stands in (see above).
4. **Caches are the same on both arms and in the baseline.** A user with a cold cache would pay a first fetch and extraction that this run does not count; it would be the same on both arms.
5. **Debug builds and one platform.** Rust and C# were built in the default (debug) configuration; a release build changes the build bytes. macOS arm64 only.
6. **Load** was high throughout; space is not timing and nothing about time is claimed.
7. **Cold cache, a native (non-image) volume, and re-share** are as in [gate-1.md](gate-1.md).
8. **Seed copy.** A user's package caches usually live on the home volume, not next to the worktrees. If the caches are elsewhere and the build tools copy from them, the per-worktree bytes would change; this run models a same-volume cache by copying one into the image.
9. **The Go build cache did not hit across worktrees** [inferred]; a `-trimpath` build might share more. Not measured.

## Owner decisions

1. **How to read this against line 4.** On this set alone the line is not met (1 of 5), and the three repositories above 39% (R12, R13, R3) are those whose tracked bytes are at least comparable to their private build bytes. G1b's Node set and G1c's same-volume pnpm result are separate evidence; this report does not combine them. Whether line 4 should count a repository by its own tracked-to-private ratio is a product question the data poses and I did not change the line to answer it.
2. **Is "50% after the workload" the right claim for repositories with a large private `target/` or virtual environment?** R8 (1.3%) and R14 (5.7%) cannot reach it by tracked-file sharing; the data says what would: a shared build cache (R8, R3) or a store for a virtual environment (R14), at 47 to 51% of the private bytes for R14 and R8 [modeled].
3. **Is a build-output tier worth scoping for Rust?** `target/` is 404 MiB per worktree on a 440-file crate, 99% of the cost. Not built, not designed here; the Node dependency spike is the nearest existing work.
4. **Small repositories are below the floor** (R14, R8 physically, many others): the line cannot be claimed there in either direction, at any saving percentage. Say so in any product claim.

## Data safety and hygiene

* **R-labels only.** The map from label to repository (names, paths, commands) lived in a private directory outside Git, chmod 600, **to be deleted at the end** with every command log and the seeds. Records carry the label, a class string, the language and aggregates (counts, bytes, exit codes). Error text is never stored.
* Before the PR the whole diff and `docs/gates/data/g1d/` were searched for every repository name in the map, every census name in the owner's list and the parent directory of the originals: no hit. No package name or file path of an owner repository is in this document.
* No original was modified (read-only listing, clone and size only). One command that would have touched an original's index (a checkout used to inspect a single file) was blocked by the harness's safety check and was **not** run; the file was inspected read-only instead.
* After the run: no image of this run attached (four images of other sessions were attached and were not touched); no `cargo`, `dotnet`, `go`, `cmake`, `ninja` or `sandbox-exec` process of this run left.
* Frozen files, product code, and every file outside `crates/conformance/tests/g1d_space.rs` (archived in tag `archive/conformance-g1-latency-harnesses-2026-12-09`), `docs/gates/gate-1d.md` and `docs/gates/data/g1d/` are untouched.

## Reproduce

> **Archived harness (2026-12-09, owner decision, refactor tracker #454).** The harness file `g1d_space.rs` was removed from the working tree. To reproduce, restore it from tag `archive/conformance-g1-latency-harnesses-2026-12-09`: `git checkout archive/conformance-g1-latency-harnesses-2026-12-09 -- crates/conformance/tests/g1d_space.rs`. The raw data files are in tag `archive/docs-run-data-2026-12-09` (restore: see [data/README.md](data/README.md)).

```sh
# map: tab separated, kept outside Git (columns documented in the harness header and in read_map)
TREEPOOL_G1D_REPOS=<map> TREEPOOL_G1D_PRIVATE=<dir outside Git> TREEPOOL_G1D_OUT=<dir> \
  cargo test --release -p treepool-conformance --test g1d_space \
  record_g1d_fetch -- --ignored --nocapture --test-threads=1      # one network fetch per repository
# ... record_g1d_preflight (plain arm, 2 worktrees), then:
TREEPOOL_G1D_PAIRS=3 TREEPOOL_G1D_WIDTH=3 ... record_g1d -- --ignored --exact --nocapture --test-threads=1
python3 -I docs/gates/data/g1d/summarize_g1d.py docs/gates/data/g1d > docs/gates/data/g1d/summary.md
```

Raw data: [`line4d.jsonl`](data/README.md) (30 arm records), [`preflight.jsonl`](data/README.md), [`fetch.jsonl`](data/README.md), [`host.jsonl`](data/README.md); generated tables: [`summary.md`](data/g1d/summary.md).
