# SPIKE-RUST: sharing Cargo `target/` bytes between worktrees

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

*Not run yet.*
