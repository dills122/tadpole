# SPIKE-RUST: sharing Cargo `target/` bytes between worktrees

> **Archived harness · 2026-12-17.** [Restore the spike scripts](../../archived/research-2026-12-17.md) in a disposable checkout before using the historical commands below.

2026-12-08 · worker for the owner-authorized spike of 2026-12-08 (brief relayed by the orchestrator, session treepool-1; not yet in [sources.md](../../sources.md), which is not an owned path of this item, so the orchestrator should record it) · **research plus a throwaway harness; no product code** · harness: [`docs/spikes/rust-target/`](../../spikes/rust-target/) · raw data: [`docs/gates/data/rust-target/`](../data/rust-target/) · siblings: [node-pnpm-engine.md](../../design/node-pnpm-engine.md), [tier-b-dependency-sharing.md](../../design/tier-b-dependency-sharing.md), [gate-1c.md](../gate-1c.md); method and 64 MiB floor: [gate-1b.md](../gate-1b.md).

Label key (the [charter](../../swarm-charter.md) section 7): **[measured]** a run recorded in this PR's raw data, **[modeled]** arithmetic on stated inputs, **[inferred]**, **[unverified]** not run or not confirmed here, **[documented]** read in a tool's documentation, not run.

## 0. Pre-registration (written and committed before any build ran)

Everything in this section is fixed **before** the run and is not changed afterwards; a miss is a result. The commit that holds this section is earlier than every data file in the PR.

### 0.1 Question

Can Tadpole give **real** disk, and where possible build-time, savings on Rust projects by sharing the Cargo build output (`target/`) between git worktrees, using this repository as the subject? And what would a reusable "build-output adapter" share with the Node dependency work?

Starting facts, measured by the orchestrator on 2026-12-08 on live worker worktrees of this repository (not re-measured here, and never touched by this spike): one worker worktree is 3.0 GB of which `target/` is 2.8 GB (treepool-108) and 0.44 GB (treepool-113, partial); tracked files are about 0.2 GB. **[worker-reported by the orchestrator]**

### 0.2 Mechanisms

| Id | What | Needs setup by the user? |
|---|---|---|
| **M0** | Baseline. An added worktree (`git worktree add`) builds with `cargo build --workspace` then `cargo test --workspace --no-run`, `--locked --offline`, default `target/`. Cost of that worktree, split by profile and directory. | no |
| **M1** | Seed clone. `clonefile(2)` of the source worktree's whole `target/` into a new worktree, then the same two commands. Which units rebuild, how long, how many bytes, whether the result is equivalent to a clean build. | no (a Tadpole step at creation) |
| **M2** | One shared `CARGO_TARGET_DIR` for two worktrees that **differ** (one has a one-line change in a workspace crate): collisions, lock contention, rebuild thrash, the final binaries' identity. | yes (environment variable or `.cargo/config.toml`) |
| **M3** | Cargo's split `build.build-dir` (intermediate files) from `target-dir` (final artifacts), if the installed cargo supports it. Intermediates shared, finals per worktree. | yes (same) |
| **M4** | sccache and similar tools. **Documented only**; nothing installed. | yes |

### 0.3 Setup and safety (what the harness must do, checked by its self-test before the run)

* Subject: `git clone --local --no-hardlinks` of this repository at the commit recorded in the data (tracked files only, no `target/`, no untracked file) into a fresh **hdiutil APFS sparse image**, one fresh image per pair. The live worktrees of other workers are never read or built in.
* Toolchain: the already installed rustc and cargo of the pinned version, **run by absolute path** from their toolchain directory (not through the `rustup` proxy). `CARGO_HOME`, `HOME`, `TMPDIR`, `XDG_*` and `CARGO_TARGET_DIR` point inside the image. No toolchain is fetched (if one were needed the run stops and asks). The owner's own `~/.cargo` and `~/.rustup` are not opened by any build: the sandbox profile denies reads of both, except the one toolchain directory the binaries run from. The only access to them by this work is the version probe and the one sysroot query through the `rustup` proxy that were made to find the toolchain; stated again in the results.
* Network: one public crates.io fetch of the lockfile-pinned dependencies per image (`cargo fetch --locked`, the owner's earlier allowance), under a sandbox profile that denies reads of the owner's cargo and rustup directories and denies writes outside the image. Every build after it runs under `sandbox-exec` with the network denied (loopback only), `--offline --locked`. Environment: `env_clear` plus a short list. No sudo, no global config, no install.
* Dependency build scripts: the build scripts of the locked dependencies are listed from the fetched sources (which crates have a `build.rs` or `links`) and each is read for process spawning and network use **before** the first build; a script that spawns a network tool or downloads stops the run. The sandbox makes network structural, and writes outside the image are denied.
* Load: `uptime` first; builds start only when the one-minute load average is 8 or lower, waiting up to 10 minutes. If it is still above 8 after 10 minutes the run goes ahead and says so; **time numbers are then CPU seconds (user plus system of the cargo process tree), not wall seconds, and wall time is recorded but never judged.** Space does not depend on load.
* 2 pairs, **one run**, no retry loops. A stage that fails is recorded as failed. A pair is one fresh image that runs M0, M1, M2 and M3 in sequence (pair 1 in the order M0, M1, M2, M3; pair 2 in the order M3, M2, M1, M0 after the same source build), so that drift in the host cannot favour one mechanism. `CARGO_BUILD_JOBS=4`, `nice -n 15`, hard timeouts.

### 0.4 Measurements

* **Space**: free-space delta of the image volume (`statvfs`, after `sync`, read until two consecutive readings agree, as in gate-1b) before and after each stage. The 64 MiB floor applies to every claim. Allocated bytes of regular files, de-duplicated by inode, split by directory (`debug/deps`, `debug/incremental`, `debug/build`, `debug/.fingerprint`, `debug/examples`, the rest), are the second measure for M0; they cannot see clone sharing, which is why the free-space delta is the ground truth for M1 to M3.
* **Units**: every build runs with `--message-format=json`; each `compiler-artifact` is classed **registry** or **path** (workspace) by its `package_id` and **fresh** or **rebuilt** by its `fresh` flag; `build-script-executed` messages are counted. This gives, per build, exactly which units rebuilt.
* **Time**: wall seconds and CPU seconds (user plus system of the children), per command. Only CPU seconds are judged.
* **Equivalence**: (a) the output files of every **registry** unit, compared by name and SHA-256 with an independent cold build in another worktree path; (b) `cargo test -p treepool-core --lib` pass, fail and ignored counts in the M0 tree and in the M1 tree; (c) for every final binary in `target/debug/`, whether its bytes equal the output of that worktree's own unit. A byte-for-byte comparison of **workspace-crate** artifacts across two worktree paths is not attempted: Cargo mixes the package path into the unit's metadata hash, so those files cannot be equal for a legitimate reason [inferred; the run records the file names].

### 0.5 Predictions (not tests; wrong ones are reported as wrong)

* P1. After the seed clone, **registry units are fresh** (cargo does not check source mtimes for registry packages) and the **workspace units rebuild** (new path, new metadata hash, newer source mtimes). Rebuilt units are the 6 workspace crates and their test targets, nothing from crates.io.
* P2. M1's added bytes are a small fraction of M0's (the workspace crates and their incremental directories only).
* P3. In M2 registry units are shared and workspace units are doubled; the final binaries in the shared `target/debug/` belong to whichever worktree built last; no corruption, but a wrong-binary hazard.
* P4. M3 works on this cargo; shared intermediates give the M2 saving and each worktree's finals stay its own.
* P5. `debug/incremental` and the workspace test binaries are a large part of M0; the registry rlibs are not.

### 0.6 Go/no-go tests (fixed)

A mechanism X in {M1, M2, M3} is a **GO** as a candidate for a Tadpole build-output adapter only if **every** test holds in **both pairs**, each pair judged on its own numbers.

| # | Test | Pass |
|---|---|---|
| T1 | Saving | The added worktree's build cost under X (free-space delta of the stage that creates and builds it, tracked-file bytes counted separately) is at most **50%** of M0's cost for a cold added worktree **and** the gap is at least **64 MiB** |
| T2 | Rebuild scope | At most **2%** of registry units rebuild in the added worktree. (Workspace units may rebuild.) |
| T3 | Success | Every cargo command exits 0 within its timeout under the network-denied sandbox; any network error is a failure |
| T4 | Equivalence | (a) 100% of registry-unit output files that exist in both trees have equal SHA-256; (b) the `treepool-core --lib` counts equal M0's (M1 only; run once per tree); (c) every final binary of the added worktree is the output of that worktree's own unit |
| T5 | No harm to the source | After the mechanism, rebuilding the **source** worktree rebuilds 0 registry units, and for M1 the source's `target/` file manifest (path, size, mtime) is unchanged |
| T6 | Time | M1: the added worktree's two build commands use at most **50%** of the cold build's CPU seconds. (M2 and M3: reported, not judged.) |
| T7 | Nothing else in the worktree | After the build, `git status --porcelain --ignored` in the added worktree shows only the ignored build directories and nothing else |
| T8 | Setup contract | Tag only, not pass or fail: does X need an environment variable or file the user or Tadpole must set for every process that runs cargo? M2 and M3 will be tagged "setup required", which makes them **opt-in at best and never invisible** |

### 0.7 Decision table (fixed)

| Outcome | Recommendation |
|---|---|
| M1 passes T1 to T7 in both pairs | **GO** for an opt-in, off-by-default seed-clone adapter for Rust `target/`; next step a design note and a prototype, not a product build, and an owner decision |
| M1 fails T2 (registry units rebuild) or T1 | M1 **NO-GO**. If M3 passes T1 to T4, T5 and T7 in both pairs, **GO** for M3 as an **opt-in with setup** (Tadpole sets the variable only for processes it launches) |
| M2 | **NO-GO as a default** whatever the saving, if T4(c) fails in either pair (a worktree's `target/debug/x` is another worktree's binary) or any build fails; otherwise opt-in at best |
| None passes | **NO-GO**: say so, give advice only (what to delete, where the bytes are) and the M4 pointers |
| A mechanism passes on bytes but fails T6 | reported: savings are real, time is not; the adapter's claim is then disk only |

Thresholds, the test list and the decision table are not edited after the first build. The harness, this section and nothing else are committed before the run.

### 0.8 Addendum, written before the real run, after a dry run of the harness on a two-crate fixture with no dependencies

The dry run (not data; the fixture is not this repository) showed that Cargo hashes workspace crates by their path **relative to the workspace**, so two worktrees at different absolute paths share unit file names, and that freshness of a workspace crate is decided by file times. In the fixture a worktree whose source differed was built as "fresh" and had no marker of its edit. That changes nothing in sections 0.1 to 0.7. It adds measurements, all tagged as observations unless a test says otherwise:

* The edited worktree (M2, M3) carries a marker function (`tprt_marker`) instead of a comment, so that its presence in the core crate's rlib shows which source an artifact was compiled from.
* **T4(d)** (new, applies to M2 and M3; same both-pairs rule): after the second worktree's first build its artifact contains its own marker, **and** after the first worktree rebuilds, its artifact does **not** contain the other's marker. A shared artifact directory that fails T4(d) is a silent wrong-code hazard and is a no-go as a default by the decision table (M2 row) and as an opt-in unless the adapter normalizes file times.
* M2 and M3 builds of the edited worktree are done twice: once as created (its edited file is older than the other worktree's outputs) and once after the edit's file time is refreshed (what a real edit does).
* M1 also gets a **synthetic hazard probe**, not a test: a worktree with the marker edit whose files are set 40 days old, seeded by clone. It shows whether a seed can make a worktree run stale code when the worktree's files are older than the seed's outputs; the order Tadpole would use (seed after the checkout, so the worktree's files are newer) is what T2 to T5 measure.
* The source-manifest check of T5 is taken after the M1 build step and before the verification rebuild of the source (that rebuild changes file times by itself and is reported separately).

Thresholds in 0.6 are unchanged.

### 0.9 Addendum 2, written after pair 1 of the main run finished and before pair 2 finished and before anything below ran

Pair 1 of the main run showed [measured, `pair1.json`]: after a seed clone **0 of 108 registry units rebuilt and all 44 workspace units rebuilt**, because the new worktree's source files are newer than the cloned outputs, and that rebuild wrote 1,187 MiB (A1 = 33.7% below A0). The same run's M1 stale probe showed Cargo trusts file times and builds nothing when they are older. So the obvious variant is the one a build-output adapter would actually need, and it was not in the pre-registered list. It is added as **M1b**, a single exploratory measurement after the main run, **not a pair, not part of the verdicts of M1 to M3, and not a retry of M1**:

* **M1b** = M1 plus a *time carry*: after the new worktree's tracked files are written and before cargo runs, every tracked file whose **bytes equal** the same path in the seed's source worktree gets the source file's modification time; a file that differs keeps its new time. Variants in one fresh image after one cold build: **b1** the same commit (nothing differs), **b2** the same commit plus the marker edit of section 0.8 in `crates/core/src/lib.rs`.
* **Pass lines, fixed now:** U1 (b1) clone plus build cost at most **10%** of A0 and a gap of at least 64 MiB, registry units rebuilt at most 2%, workspace units rebuilt at most 4 of 44. U2 (b2) the core rlib **contains the marker** (the edit is compiled) and registry units rebuilt at most 2%; the cost is reported, not judged. U3 rebuilding the source afterwards rebuilds 0 units, and `git status --porcelain --ignored` of b1 shows only `target/` (b2: `target/` and the edit). U4 (b1) every final binary has the same bytes as the source's (the units are the same units).
* **Reading:** U1 to U4 all pass in the one run: M1b is a GO candidate for the adapter's Rust core, still opt-in and off by default; any miss: reported as a miss. One run only; no retry.

## Results

Raw data: [`pair1.json`](../data/README.md), [`pair2.json`](../data/README.md), [`m1b.json`](../data/README.md), unit lists [`units-*.json`](../data/rust-target/), the build-script audit [`fetch-audit.json`](../data/README.md), and the mechanical verdict [`summary.md`](../data/rust-target/summary.md) written by [`summarize.py`](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/spikes/rust-target/summarize.py) from the section 0.6 thresholds. Setup: Apple M1 Max (10 CPUs, 64 GiB), macOS 26.6.2 arm64, rustc and cargo 1.97.1 (the version this repository pins), `aarch64-apple-darwin`, subject commit `28eef5d`, 797 tracked files, `cargo build --workspace` then `cargo test --workspace --no-run`, `--locked --offline`, debug profile only, `CARGO_BUILD_JOBS=4`, `nice -n 15`, one fresh 40 GiB APFS sparse image per pair, 2 pairs plus the exploratory M1b image, one run each.

**Load.** The one-minute load average was **75.8 at the start of pair 1, 33.6 at pair 2 and 17 to 144 during the runs** (other sessions). The 10-minute wait did not bring it under 8, so, as pre-registered, the run went ahead and **only CPU seconds are judged; wall seconds are in the data and are not claimed.** Space is not affected by load.

### Verdict in one paragraph

**As pre-registered, no mechanism passes: M1, M2 and M3 are NO-GO** (section 0.7, row "none passes"). The seed clone (M1) is correct but saves only **33.7% and 33.2%** in the two pairs, because Cargo rebuilds all 44 workspace units in the new worktree. M2 and M3 look like 99.9% savings and are **silently wrong**: the second worktree's first build compiled nothing and ran the other worktree's code, in 2 of 2 pairs. **The exploratory M1b, the seed clone plus a file-time carry, passed all four of its lines in its one run:** a worktree at the same commit cost **5.1 MiB** instead of 1,767 MiB (99.7% less), rebuilt **0 of 152 units**, and its binaries are the source's bytes; a worktree with a one-line edit in the core crate compiled its own edit, rebuilt 0 of 108 registry units and still cost **1,103 MiB (37.6% less than cold)**, because the core crate is the root of the workspace. **M1b is a candidate, not a result to build on yet:** one run, one repository, debug profile, one commit, the same `CARGO_HOME`. Section "Recommendation" says what to do next.

### M0: what an added worktree costs today [measured]

Free-space delta of the image, MiB. A0 is the stage "build + test --no-run" in a freshly added worktree.

| | Pair 1 | Pair 2 | M1b image |
|---|---|---|---|
| Tracked files of the worktree (`git worktree add`, 797 files) | 16.3 | 16.3 | 16.3 |
| **A0, cold build and test build** | **1,797.6** | **1,773.8** | **1,767.1** |
| CPU seconds of the two commands | 184.4 | 164.5 | 157.2 |

The three cold builds agree within 1.7%. So an added worktree of this repository costs **about 1.73 GiB of build output on top of 16 MiB of tracked files** [measured]. The orchestrator's 2.8 GB for treepool-108 is larger; this run built only the `debug` profile of `build` and `test --no-run`, and live worktrees also hold other profiles, checks and runs. The difference is not reproduced here [unverified].

Where the bytes are (allocated bytes of regular files, hard links once, pair 1; pair 2 within 2%):

| Directory of `target/debug` | MiB | Share |
|---|---|---|
| `deps` (rlibs, rmeta, test and bin executables) | 930.8 | 49.5% |
| `incremental` | 831.4 | 44.2% |
| files directly in `debug/` (the 5 final binaries) | 77.5 | 4.1% |
| `build` (build-script outputs) | 39.2 | 2.1% |
| `.fingerprint` | 3.1 | 0.2% |
| total, 7,228 files | 1,882.1 | |

Units: 108 registry units and 44 workspace units (the 6 crates, their bins, and their integration-test targets). The 108 registry units are about 33% of the bytes and the 44 workspace units about 66%: the seed-clone saving below is exactly the registry share [measured, A0 minus A1 = 606.4 and 588.4 MiB]. 27 build scripts ran. A cold build is 157 to 184 CPU seconds.

**Modeled, not measured:** `incremental` is 44% of `target/`. A project that turns incremental compilation off for its extra worktrees would save about that much, at the cost of slower rebuilds there [modeled from the split above; nothing was run without incremental].

### M1: seed clone [measured, 2 pairs]

| | Pair 1 | Pair 2 |
|---|---|---|
| `clonefile` of the source `target/` (1.88 GiB allocated, 7,228 files) | 4.6 MiB, 5 s | 4.7 MiB, 4 s |
| Build and test build after the clone | 1,186.6 MiB | 1,180.7 MiB |
| **A1 (clone plus build)** | **1,191.2** | **1,185.4** |
| Less than A0 | **33.7%** | **33.2%** |
| Registry units rebuilt | **0 of 108** | **0 of 108** |
| Workspace units rebuilt | **44 of 44** | **44 of 44** |
| CPU seconds, clone arm over cold | 97.4 / 184.4 = 0.53 | 84.7 / 164.5 = 0.51 |
| `treepool-core` lib tests, M0 tree and M1 tree | 440 passed, 16 failed, 6 ignored, both | same, both |
| Source `target/` after the M1 build (path, size and time of all 12,959 entries) | unchanged | unchanged |
| Source rebuilt afterwards | 0 of 152 units | 0 of 152 units |
| `git status --porcelain --ignored` in the new worktree | only `!! target/` | same |

P1 was right about registry units and wrong about the cost: **cargo does not rebuild anything from crates.io after the clone**, but it rebuilds **every workspace unit** (all 44), because the new worktree's source files were written after the cloned outputs were built, and Cargo decides freshness of workspace crates by file times. Those 44 units are 66% of the bytes. The 16 failed lib tests are the same 16 in both trees (the sandbox forbids what they need, for example a real home directory); they show equivalence of the two trees, not health of the tests [inferred cause].

**Bit-for-bit: no.** The registry artifacts of two independent cold builds in different worktrees (M0 against the M2 and M3 cold builds) have the same file names but **different bytes in 54 of 211 output files** (pair 1: 55 and 54, pair 2: 55 and 55, of which one name, `build-script-build`, is a harness defect: many crates have a file of that name and my comparison keys by file name) [measured]. The 54 are `ahash`, `jsonschema`, `jsonschema-value`, `referencing`, `fluent-uri`, `email-address`, `libsqlite3-sys`, `rusqlite`, `ref-cast` and their relatives, mostly the crates that have a build script or depend on one. The cause is **not established** (paths of the build-script output directory inside the artifacts is the first guess) [unverified]. So a cloned seed is **test-equivalent** (same lib test counts) and **not byte-identical to a clean build** in the clone's own directory. The pre-registered T4(a), as written, **fails** in every mechanism for that reason; the M1 row compares the clone with its source, differs only in the colliding name, and by construction the clone is a byte copy.

**Synthetic hazard probe [measured, both pairs].** A worktree with the marker edit whose files were set 40 days old, seeded by clone, rebuilt **0 of 152 units** in 6 to 7 s and its core rlib had **no marker**: Cargo took the cloned outputs for current although the source differed. Stale code ships when the file times of the new worktree are older than the seed's outputs. The order Tadpole would naturally use (clone after the checkout, so the checkout's files are newer) is the safe one, and is what the 44 of 44 rebuilds above show.

### M1b: seed clone plus a time carry (exploratory, one run) [measured]

Section 0.9 describes it and fixes its lines before the run: after the new worktree's files are written, every tracked file whose bytes equal the same path in the seed's source worktree gets the source file's time. Files that differ keep their new time. In the run: b1 carried 797 of 797 files, b2 796 of 797 (the one edited file differs).

| | A0 cold | **b1**: same commit | **b2**: one added function in `crates/core/src/lib.rs` |
|---|---|---|---|
| Clone | | 4.7 MiB | 4.7 MiB |
| Build and test build | 1,767.1 MiB | 0.4 MiB | 1,098.6 MiB |
| **Total** | **1,767.1** | **5.1** | **1,103.3** |
| Less than cold | | **99.7%** | **37.6%** |
| Registry units rebuilt | 108 of 108 | 0 of 108 | 0 of 108 |
| Workspace units rebuilt | 44 of 44 | **0 of 44** | 38 of 44 (the core crate and everything that depends on it) |
| CPU seconds | 157.2 | **0.2** | 74.9 |
| Final binaries | | same bytes as the source's (5 of 5) | the edit is compiled (marker in the core rlib) |
| Source rebuilt afterwards | | 0 of 152 | |
| `git status --porcelain --ignored` | | only `!! target/` | `M crates/core/src/lib.rs` and `!! target/` |

**U1, U2, U3, U4: all PASS** ([summary.md](../data/rust-target/summary.md)). The reason b2 is still 62% of cold: a change in the core crate invalidates 38 of 44 workspace units, mostly integration-test executables of 20 to 40 MiB each and their incremental directories. An edit in a leaf crate would invalidate fewer [inferred; not run]. A user who builds only `cargo build` (not the test targets) in the extra worktrees would also pay less [not run].

### M2: one shared `CARGO_TARGET_DIR` [measured, 2 pairs]

| | Pair 1 | Pair 2 |
|---|---|---|
| Cold build of worktree a into the shared dir | 1,778.0 MiB | 1,774.0 MiB |
| Worktree b (one added function in core) first build, concurrent with a no-op build of a | **0.4 MiB, 0 of 44 workspace units rebuilt** | 0.4 MiB, 0 of 44 |
| ... does its core rlib contain b's edit? | **no** | **no** |
| b's edit refreshed and rebuilt (38 of 44 workspace units), then a built again: free space used by both | 764.2 MiB | 763.0 MiB |
| a built again afterwards: units rebuilt | **0 of 152 (fresh)** | 0 of 152 |
| ... does a's core rlib now contain b's edit? | **yes** | **yes** |
| The 5 final binaries of a and b | **same bytes** | **same bytes** |
| Cargo `Blocking waiting for file lock` messages | 0 | 0 |
| Registry units rebuilt in b | 0 of 108 | 0 of 108 |

Cargo hashes a workspace crate by its path **relative to the workspace**, so two worktrees at different absolute paths use **the same unit files** in a shared directory, and the freshness decision is by file times. Result [measured, 2 of 2]: b's first build compiled nothing and **ran a's code** (an older edit than the outputs), and after b's edit was refreshed and built, **a, with no edit, reported fresh and now contained b's code**. Two worktrees with different code **cannot** share one directory: there is one set of unit files and one `target/debug/<bin>`. This is exactly the wrong-binary hazard the decision table names; M2 is **NO-GO as a default** and not recommended as an opt-in either (T4(c), T4(d) fail). **Lock contention was not exercised** (the concurrent builds were no-ops of under 1.5 s; no blocking message appeared): its behaviour is [unverified]. P3 (shared registry, doubled workspace units) is wrong: the workspace units are not doubled, they are *merged*, which is worse.

### M3: split `build-dir` and `target-dir` [measured, 2 pairs]

Cargo 1.97.1 supports it: `CARGO_BUILD_BUILD_DIR` is honoured (the self-test and the runs put the intermediate files in the build dir and only the final binaries, 77.5 MiB, in each worktree's own `target/`). **Sharing one build dir has the same hazard as M2**: b's first build compiled nothing (0.3 MiB, 0 of 44), a's artifacts afterwards contained b's code (pair 1 and 2), the final binaries of a and b were the same bytes, because the unit files in the shared build dir are the same files for both worktrees. Per-worktree finals do not help when the code that is linked is shared. M3 is **NO-GO**, as an opt-in too, for the same reason. What the split does give is a clean place to put the bulky part: the build dir was 2,530 MiB for two worktrees and each `target/` 77.5 MiB. The cost under M3 after a real edit was 759.3 and 764.3 MiB.

### Pre-registered tests, mechanically (T = pass)

| Test | M1 pair 1 | M1 pair 2 | M2 | M3 |
|---|---|---|---|---|
| T1 saving at most 50% of A0 and 64 MiB | **FAIL** (66.3% of A0) | **FAIL** (66.8%) | PASS on bytes, **void**: nothing was compiled | PASS on bytes, **void** |
| T2 registry units rebuilt at most 2% | PASS (0%) | PASS | PASS | PASS |
| T3 every cargo command exits 0, no network | PASS | PASS | PASS | PASS |
| T4(a) registry files equal an independent cold build | **FAIL** (1 name of 211; harness collision; clone is a byte copy) | **FAIL** (same) | **FAIL** (54 to 55 of 211 differ) | **FAIL** (54 to 55 of 211) |
| T4(b) core lib test counts equal M0's | PASS | PASS | n/a | n/a |
| T4(c) final binaries are the worktree's own | PASS | PASS | **FAIL** (a and b the same bytes) | **FAIL** |
| T4(d) b compiled its own edit; a not contaminated | n/a | n/a | **FAIL** (2 of 2) | **FAIL** (2 of 2) |
| T5 source untouched and fresh | PASS | PASS | PASS | PASS |
| T6 CPU at most 50% of cold | **FAIL** (0.53) | **FAIL** (0.51) | not judged | not judged |
| T7 nothing else in the worktree | PASS | PASS | PASS | PASS |
| T8 setup contract | none needed | none | **setup required** (env var) | **setup required** |

Decision table: M1 NO-GO (T1, T6, T4(a) miss), M2 NO-GO as a default (T4(c), T4(d)), M3 NO-GO, none passes, so the pre-registered answer is **NO-GO, advice only**. T1 and T6 missed by a large and a small margin respectively; the numbers are not softened. M1b was added after pair 1 and is judged only by its own lines.

### Break list

| Mechanism | What breaks, how, and what we know |
|---|---|
| All clone-based | The clone keeps the source's bytes alive: deleting or `cargo clean`ing the source frees nothing until every clone is gone [inferred from APFS clone semantics; M1 sharing is visible in the 4.6 MiB clone cost, 1.88 GiB shared]. A seed key must include rustc's commit hash, host, `Cargo.lock`, `RUSTFLAGS` and related variables, the profile and `CARGO_HOME`'s location; a mismatch makes Cargo rebuild, which costs bytes but is safe [inferred; mismatches not run]. Only the `debug` profile was measured. |
| M1 | Workspace crates rebuild after a plain clone (33% saved); the clone's registry artifacts carry the source's target directory in 54 of 211 files [cause unverified] (harmless to behaviour [inferred], visible in backtraces and debug info); a seed whose worktree files are **older** than its outputs gives stale code (probe, 2 of 2). |
| M1b | **One run.** The carry is only correct if the seed's own source was fresh (outputs newer than every source file it was built from, no edit since): carrying times from a source edited after its build would make the new worktree trust stale outputs the source itself trusts. [PROPOSED] guard: record at seed time each source file's content hash and time, and carry only for a file whose content equals the record, not the live source file. Not run. A core-crate edit still costs 1.1 GiB. `build.rs` scripts that read files outside the tracked set, or environment variables, are covered only by Cargo's own `rerun-if` rules [inferred]. |
| M2 | Different code, same unit files: **wrong binary, silently** (2 of 2). One `target/debug/<bin>` for all worktrees. `cargo clean` in one deletes all. Lock contention unmeasured. |
| M3 | Same wrong-code hazard through the shared build dir (2 of 2). The build-dir layout is documented as internal and subject to change [documented, see M4 sources], and a default change is under discussion. |

### M4: other tools [documented, nothing installed or run here]

* **sccache** (`RUSTC_WRAPPER`) caches compiler outputs by a key over the compiler, the arguments and the source. Its configuration documents `SCCACHE_BASEDIRS`, a list of base directories stripped from absolute paths before the key is computed, which is what lets different checkouts share hits, and an on-by-default option that hashes the working directory (so checkouts at different paths do not share without it) [documented; from search-result snippets, the pages were not opened]. A forum thread reports a warm build in a different workspace with 723 hits and 81 misses [documented; not checked]. A discussion reports that build scripts which write absolute checkout paths into files that later become inputs defeat key normalization [documented], which fits the 54 of 211 differing registry artifacts measured above [inferred link]. sccache does not cache the 44 workspace test binaries and the incremental directories that are 66% of the bytes here (non-incremental only; the claim that it cannot cache incremental compilation is from my background knowledge and was not confirmed in the pages read) [unverified]. It would save build **time** for registry crates and not **disk** in the worktree, because the worktree's `target/` still gets its own copies of the outputs [inferred].
* **Cargo `build-dir`**: stable since Cargo 1.91 per the Rust blog and the Cargo reference; the layout is called internal; a change of the default is under discussion [documented; snippets]. Measured above on 1.97.1.
* Not researched: `cargo-sweep`, `cargo-hakari`, a read-only shared `CARGO_HOME`, a shared registry cache, `-Zbuild-std` artifacts.

Sources: [sccache configuration](https://docs.rs/crate/sccache/0.15.0/source/docs/Configuration.md), [Rust forum thread on sharing sccache across git worktrees](https://users.rust-lang.org/t/share-build-cache-with-sccache-across-git-worktrees/143761), [Cargo PR 15104 (`build.build-dir`)](https://github.com/rust-lang/cargo/pull/15104), [Rust blog, build dir layout v2 call for testing](https://blog.rust-lang.org/2026/03/13/call-for-testing-build-dir-layout-v2), [Cargo build cache reference](https://doc.rust-lang.org/beta/cargo/reference/build-cache.html). Not yet in [sources.md](../../sources.md) (not an owned path); the orchestrator should register them.

## Adapter shape

A **build-output adapter** is the part of Tadpole that, when a worktree is created, gives it a copy-on-write start from an existing build output of the same repository, so the build output costs about what a clone of the tracked files costs. The Node tier ([Tier B](../../design/tier-b-dependency-sharing.md), the seed clone of `node_modules`) is the first instance; Rust `target/` would be the second. Everything below is a proposal [PROPOSED], with what was measured marked.

### Shared with the Node work (no ecosystem knowledge)

| Piece | Source |
|---|---|
| Opt-in per repository, **off by default**; the marker and settings, the shim hook at worktree creation | Tier B sections 4 and 6 |
| Seed store under `<git common dir>/treepool/deps/`: `seeds/<key>/`, `marker.json` written last by atomic rename, `stage/` and publication by exclusive rename, `events` log, eviction by age, count, repository removal and low space | Tier B 4.1 |
| `clonefile` primitive and its volume rule (same volume or no seed) | spike M1 and this spike: a 1.88 GiB `target/` cloned for 4.6 MiB in 5 s [measured] |
| Invisibility contract C1 to C5 as acceptance tests: nothing new in the repository (`git status` byte-equal; the target directory must be Git-ignored: `git check-ignore -q`), the user's caches and configuration never opened, **any doubt does nothing**, the shim's output and exit status never change | Tier B section 3. This spike's M1 and M1b satisfied C1 (status shows only `!! target/`) and C5 on the paths measured |
| Seed key, marker with shape and content hashes, a verification verdict recorded at capture, the fault table | Tier B 4.1 and 4.2 |
| Space reporting: the seed's bytes shown, never hidden; the image-and-free-space-delta harness | gate-1b; this spike's [`lib.py`](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/spikes/rust-target/lib.py) is a copy of the Node spike's helpers |
| Sandbox profile for any process Tadpole runs (deny the owner's home, deny writes outside, deny network) | this spike's harness; `selftest.py` proves all three [measured] |

### Specific to an ecosystem (the adapter's methods)

```
detect(worktree)            -> ecosystem, tool and version, or "not mine"
targets(worktree)           -> relative directories to seed (each must be Git-ignored)
key(source, dest)           -> what must be equal for a seed to be valid
seed_ok(source)             -> complete, quiet, fresh; or a refusal reason
after_clone(dest, source)   -> ecosystem fix-ups run after the clone, before the tool runs
verify(dest)                -> the tool's own cheap check, or "none"
```

| | Rust (this spike) | Node (Tier B) |
|---|---|---|
| `targets` | `target/` (or the directory named by `CARGO_TARGET_DIR` / `build.target-dir` when it is inside the worktree) | each `node_modules` |
| `key` | rustc commit hash and host, cargo version, `Cargo.lock` hash, workspace shape, the `CARGO_*` and `RUSTFLAGS` values that Cargo hashes, the profile set, **`CARGO_HOME` location** [PROPOSED; mismatch tests not run] | lockfile hash, package manager and version, node version, platform, script policy, `.npmrc` hashes |
| `seed_ok` | source tracked files unmodified since the last build, outputs newer than every source file the build read (the freshness fact the time carry depends on), no cargo process running [PROPOSED] | no install running, marker present, content hash |
| `after_clone` | **the time carry**: set the times of byte-equal tracked files from the seed's recorded manifest (M1b); nothing else was needed | none (a seed clone is the tree), except pnpm `.bin` shims that name the seed path |
| `verify` | none cheap: a no-op `cargo build --offline` would show the rebuilt units but Tadpole must not run builds [PROPOSED rule] | `npm ls` |
| Safety net if the seed is wrong | Cargo's own fingerprints rebuild what differs; **the one hole is file times** (probe), which the carry rule closes | the package manager's own check |
| Measured here | 5.1 MiB for an unedited worktree, 1,103 MiB after a core edit, 0 registry rebuilds | [node-deps spike](node-deps-spike.md): 0.9 MiB and 0.0 MiB private |

For **Python virtual environments, Go and C#** nothing was measured here. [inferred, unverified]: a Python venv is not relocatable (scripts and `pyvenv.cfg` name the original path), so its `after_clone` would have to rewrite paths or the adapter would refuse; Go's build cache is already content-addressed and lives outside the repository (the earlier [real.py cache test](../../spikes/results/tables.md) shared it), so its adapter is "measure and advise"; C# `obj/` holds `project.assets.json` with absolute paths, so it needs the same rewrite-or-refuse choice. Each would be measured before it is built, as here.

### Opt-in and fallback story

1. **Off by default**, enabled per repository and per ecosystem by an explicit user action (the Tier B setting), shown in the Space screen with what it saved.
2. **No seed, no harm**: with no seed, no key match, a refusal reason, or any error, the worktree is exactly what plain creation makes, and the shim's output and exit status are unchanged.
3. **First worktree pays full price**; Tadpole never builds to make a seed (Tier B's rule, kept: it takes a build the user or their agent already made) [PROPOSED]. Savings begin at the second worktree.
4. **Cargo decides, Tadpole only reduces what it decides on**: after a seed clone Cargo's own fingerprint check still runs, so a wrong key costs bytes, not correctness, except for the file-time hole above, which is why the time carry is conditional on the seed's recorded manifest.
5. **Unsafe sharing is never offered**: M2 and M3 (one shared directory for worktrees that differ) are refused as defaults and opt-ins; at most the Space screen can mention them as something Tadpole does **not** do and why.
6. **Guidance for users outside the adapter**: the 44% `incremental` share and the registry share are the bytes to know about; deleting `target/` of finished worktrees is the plain-Git answer today.

### Go/no-go tests for the next step (fixed now, for whoever runs it)

Run **M1b again as 2 pairs** on this repository and once on one more Rust workspace (an owner decision: the census Rust repositories R7 to R9 need the owner's authorization, [gate-1b.md](../gate-1b.md) decision 5), with the same lines as section 0.9 plus: (a) a leaf-crate edit costs at most 25% of cold [modeled expectation, unmeasured]; (b) a `cargo clean`-ed source leaves every clone working; (c) seeding when the source is *not* fresh (a source file edited after its build) is **refused** by `seed_ok`, in a fault test; (d) the release profile and a different `RUSTFLAGS` are refused or rebuild correctly. A miss in (c) is a no-go whatever the bytes are.

## Recommendation

1. **Do not build M2 or M3** and do not offer them as opt-ins: sharing a Cargo directory between worktrees that differ gives the wrong binary, silently, in 2 of 2 pairs. (Section "M2".)
2. **Do not build the plain seed clone (M1)** as the Rust adapter: correct, but saves only 33% (registry crates).
3. **Run the follow-up above on M1b** before anything is built. If it passes, a Rust adapter is worth a design note and a prototype, **opt-in, off by default**, and its claim is: *an unedited extra worktree of a Rust workspace costs about 5 MiB instead of 1.7 GiB; after a core edit about 1.1 GiB instead of 1.7 GiB; modeled at 5 worktrees, 80% less when none is edited and 30% less when all edit the core crate* [modeled: A0 median 1,773.8, b1 5.1 and b2 1,103.3 MiB, N = 2, 5, 10: 50%, 80%, 90% unedited; 19%, 30%, 34% all edited].
4. **Say plainly to the owner** that the saving depends on edit locality and on whether extra worktrees run test builds; the guaranteed part is the registry share (about 600 MiB here) and, with the carry, everything the worktree has not changed.
5. Raise the **gate decision**: Gate 1 line 4 (at least 50% less than plain Git after the S6 workload, which includes builds) was measured on JavaScript repositories ([gate-1b.md](../gate-1b.md)); whether and how a Rust build output enters that claim is the owner's question, not mine.

## What was not done

* **Timing.** No wall time is claimed (load 17 to 144). CPU seconds: cold 157 to 184, M1 85 to 97, M1b unedited 0.2, M1b core edit 75.
* **Release, check, clippy and doc profiles; `cargo test` runs** (only the core crate's lib test binary was run, once per tree); other repositories, other Rust versions, Linux; a different `CARGO_HOME` per worktree; a different compiler or flags (the key rules are [inferred]).
* **Lock contention** (no blocking message ever appeared; the concurrent builds did nothing), **a second concurrent writer**, **crash during clone**, **disk-full**.
* **The cause of the 54 differing registry artifacts**, and the harness defect in the registry comparison (file-name key; a path key would have been right and the numbers above treat `build-script-build` accordingly).
* The 2.8 GB of the live worktree.
* M4 tools were not run; the sccache and Cargo statements come from search-result snippets.
* **M1b is a single run**, added after pair 1 had shown the rebuild; its lines were fixed in section 0.9 before it ran, and it is not counted as a pair.

## Safety and hygiene

* **Disposable only.** The subject was a `git clone --local --no-hardlinks` of this repository at `28eef5d` into fresh hdiutil images; the live worktrees of other workers were never read or built in; no `.env`, credential or untracked file was copied.
* **Toolchain.** Run by absolute path from its own directory; `CARGO_HOME`, `HOME`, `TMPDIR` and the target directories were inside the images. The owner's `~/.cargo` and `~/.rustup` were **not opened by any build**: every cargo, rustc and test process ran under `sandbox-exec` with the owner's home denied for reads except the toolchain directory (`selftest.py` proves a read of `~/.cargo` and `~/.rustup` fails, a write outside the image fails, an external connection fails and loopback works). **Disclosure:** the rustup proxy was run a handful of times to find the toolchain (`cargo --version` and `rustc --version` before this work was scoped to the sandbox, and one `rustc --print sysroot` at the start of each harness script); that proxy reads the owner's rustup settings. Nothing was fetched or installed for the toolchain.
* **One fetch.** `cargo fetch --locked --target aarch64-apple-darwin` once, into a small image (3.0 s, 90 crates), under a sandbox that allowed the network and denied reads of the owner's home; the three run images received a copy of the fetched `CARGO_HOME`. That is fewer fetches than the one per image allowed. Every build ran with the network denied and `--offline --locked`: 0 network errors.
* **Dependency build scripts.** 18 of the 90 fetched crates have a build script (`ahash`, `generic-array`, `getrandom`, `jsonschema-value`, `libc`, `libsqlite3-sys`, `num-traits`, `parking_lot_core`, `proc-macro2`, `quote`, `ref-cast`, `rustix`, `serde`, `serde_core`, `serde_json`, `unicode-general-category`, `zerocopy`, `zmij`). Before any build their flagged lines were read: every process spawn is a `rustc --version` or `rustc` probe (and `freebsd-version`, `emcc` for other platforms); the `https://` hits are comments; none downloads or spawns a network tool. The list is in [`fetch-audit.json`](../data/README.md).
* **Clean-up.** After the runs `hdiutil info` showed no image of this work (two images of other sessions were attached and were not touched), no cargo, rustc or sandbox process remained, and the private logs and scratch directories were deleted. The records carry counts, bytes, exit codes and crate or target names only; no `/Users/` path (checked by the writer).
* **Not touched:** product code, frozen files, [brief.md](../../brief.md), [sources.md](../../sources.md). The orchestrator should record the owner's authorization of 2026-12-08 and the sources above there.
