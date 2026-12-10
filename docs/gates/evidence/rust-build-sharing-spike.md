> **Record copy (2026-12-10).** The report below is the spike report of worker treepool-279, kept in the repository so the numbers on [the Rust build-output page](../../rust-build-output.md) have a source here ([S118](../../sources.md)). The text under the line is the report as delivered, unchanged. Its four owner questions in section 6 are questions 37 to 40 of the owner question list, in order. Nothing in section 5 or 6 is an owner decision: **the owner has not yet answered questions 37 to 40, and the recommendations are not adopted** ([brief](../../brief.md#2026-12-09-and-2026-12-10-owner-answers)). The earlier measurements it compares against are [rust-target.md](rust-target.md) and [rust-target-2.md](rust-target-2.md); they are not superseded. Where the report names the external write-up it checked, that write-up was treated as unverified third-party text and is not in the repository.

---

# Rust build-output sharing: check of an external write-up against our evidence

2026-12-09 · worker treepool-279 · research spike, read-only on the repo (no repo file changed, no PR) · owner ask relayed by treepool-1 · the external write-up is treated as **unverified third-party text**

Labels: **[measured]** run here on this Mac today · **[prior]** already measured in `docs/gates/evidence/rust-target*.md` · **[read]** read on the page itself (README, docs, issue) · **[unverified]** claimed, not checked or not found · **[inferred]**.

## 1. Bottom line

1. **The write-up mostly restates what we already measured and decided on 2026-12-08** (SPIKE-RUST, the build-output adapter design, #170). It adds no new mechanism. Its project names are real, but younger, smaller and less settled than the text suggests.
2. **Today's numbers agree with our earlier ones.** Cloning only `target/` saves registry crates and nothing else, because every workspace crate rebuilds. Cloning the whole tree with file times kept rebuilds nothing (2.9 MiB instead of 483 MiB). That second result is the M1b "time carry" again, with the same correctness risks.
3. **Recommendation for the MVP: no new product code.** Add one docs page (Rust worktrees: what to do, measured numbers), keep the Cargo shared-target warning, and leave Rust sharing parked as decided in #170. Name sccache and Kache in the docs as tools the user can choose; do not integrate either. **No lease pool.**

## 2. What Tadpole already does and what we measured (part A)

| | Fact | Source |
|---|---|---|
| 1 | The clone backend clones **tracked files only**. Ignored and untracked files (`target/`, `node_modules`) are not cloned. A Rust worktree pays its whole `target/` privately. | `crates/core/src/clone/backend.rs` limits, Gate 1d [prior] |
| 2 | Tiers: **A** (measure and give advice, in the app), **B** (seed clone of `node_modules` for npm and yarn classic, opt-in through a `deps-share` marker file, off by default), **no Tier C**. T2c (schema setting) is deferred until after alpha. | brief 2026-12-07 and 2026-12-08 |
| 3 | A **seed clone** is a `clonefile` of an existing worktree's build or dependency directory into the new worktree when it is created, keyed (lockfile, tool versions), staged, verified and published by rename. Engine: `crates/core/src/deps/`. | tier-b design 4.1 |
| 4 | Rust: **"does NOT count toward Gate 1 line 4; park Rust sharing and the M1b repeat; the app keeps only the Cargo shared-target-dir warning"** (#170, closed). Rust/VFS are parked. No own package manager (Node option D, own content store, struck). | brief 2026-12-08 items 3 and 1 |
| 5 | Added worktree of this repo: **16.3 MiB tracked, about 1.73 GiB `target/`** (build plus test build). `incremental/` is 44% of it. Dogfood: 0.3 to 2.8 GB per worker worktree, so tracked-file sharing saves under 2% (#226). | rust-target M0 [prior] |
| 6 | M1, `target/` clone: 0 of 108 registry units rebuilt, **44 of 44 workspace units rebuilt** (file times), **33% saved**. | [prior] |
| 7 | M2 and M3, shared `CARGO_TARGET_DIR` or `build-dir`: the second worktree **ran the other worktree's code, silently, 2 of 2**. Refused even as opt-in. | [prior] |
| 8 | M1b, clone plus a file-time carry: **5.1 MiB instead of 1,767 MiB**, 0 of 152 units rebuilt (one run). The design review then found stale-code and baked-path (`CARGO_MANIFEST_DIR`) hazards, and the carry is **not approved**. A fixture reproduced the path hazard. | rust-target, rust-target-2, build-output-adapters 4.1.0 [prior] |
| 9 | sccache was documented only and never run. Issues #227 (load 97 to 143 with 6 workers) and #285 (SwiftPM `.build`) are open. | [prior] |

## 3. The external claims checked (part B)

| Claim | Verdict | Evidence |
|---|---|---|
| (1) Artifacts are orders of magnitude bigger than source; N worktrees compile the same graph N times | **True for this repo**: about 30x for build only and about 108x for build plus test. N-fold recompiles are true with plain worktrees. | [measured] 483 MiB vs 16 MiB; [prior] |
| (2) A shared `CARGO_TARGET_DIR` is a poor fit; share immutable content, not the mutable dir | **True, and understated.** Same commit: the second build waited for the whole first build. Different code: wrong binary, silently. Kache's own docs say to keep one target dir per worktree. | [measured] §4; [prior] M2; [read] Kache worktrees doc |
| (3) Copy-on-write is the right primitive | **Partly.** We already use `clonefile`. A clone alone does not stop Cargo rebuilding workspace crates (file times). Clones also hide space: `cargo clean -p` reported 264.8 MiB and freed 110.1 MiB. Deleting a source frees nothing while clones exist. | [measured] §4 |
| (4a) Kache: 8.2 / 2.7 / 2.0 GB per worktree, 76%, 14 s, about 400 deps | **Numbers unverified.** They are not in the README or the worktrees doc. Kache's own headline is different: "Firefox second worktree about 3 GB new vs 16.7 GB with sccache". Its own docs say it reuses **registry and git units** across worktrees (new-target seeding), the same scope as our M1. | [read] README, docs/getting-started/worktrees.mdx |
| (4b) cargo-pool: leased warm target dirs, commit proximity, GC, machine-wide compile cap | **Features exist as described.** But it is **Linux only**, has **no license file**, 0 stars, was created 2026-10-16, and installs a global `~/.gitconfig` hook and a `~/.cargo/config.toml` rustc-wrapper. Its "backdate" step is exactly our M1b time carry. Its "1,316 crates, under 1 s" is unverified. | [read] README; GitHub API |
| (4c) Mitts, a content-addressed build planner | **It replaces Cargo's planner** (calls rustc itself). Pre-release, 7 stars, created 2026-10-05. Its README says "**Don't use Mitts yet** if you need … a stable release". Workspace crates are shared only with an opt-in flag and only when path-independent. | [read] README |
| (4d) sccache | Mature (Apache-2.0, since 2016, v0.21.0 on 2026-12-04). It does not cache incremental crates by default, nor bin or proc-macro crates. It **saves CPU on registry crates and no disk.** | [read] docs/Rust.md; [measured] §4 |
| (4e) reflink-copy, clonetree | Real crates: `reflink-copy` (Apache-2.0, cargo-bins fork, 48 stars, active), `cortesi/clonetree` (MIT, 11 stars). The name also matches `sprisa/clonetree` (MPL-2.0, 4 stars, a worktree-like CLI). We need neither: `clonefile` is already wrapped in `crates/core/src/clone/primitive.rs` and `deps/clone.rs`. | [read] READMEs |
| (4f) rust-lang/cargo#16804, "no safe concurrent build cache; proposal for a global CAS" | **Closed as a duplicate the same day (2026-03-30) by a Cargo maintainer, epage.** A Cargo team member remarked that it read as AI-written. Its incident counts (457 disk-full events, 3,703 corruptions) are the reporter's own and unverified. The real tracks: **#5931 per-user artifact cache** (open; MVP scope covers registry and git units only, not path crates; a CAS design doc as of 2026-10), #4282 locking (open), #16147 move build-dir out of the workspace (open), #15010 build-dir layout (closed, done). | [read] GitHub |
| (5) Language-agnostic storage engine plus adapters, snapshot, lease, scheduler, GC, telemetry | **This is our build-output-adapters design** (one seed engine, one adapter per ecosystem). Two parts conflict with tenets: telemetry (tenet 10, none) and a scheduler or wrapper installed in the user's Cargo config (tenet 4 and the invisibility contract). A CAS of our own is the kind of thing the owner struck for Node (option D). | design note; tenets |
| (6) Five-way benchmark | **4 of the 5 arms are now measured on this repo** (plain, sccache, cloned target, clone with times kept). The Kache arm was not run: it needs `kache init` (wrapper, background service, shims), which is a hard stop under our rules. | §4 |

**Hype check.** The write-up treats young projects as established. Kache is about 10 months old, has one main maintainer (about 1,330 of the commits) and makes weekly correctness fixes (for example PR #1496, "prevent native-library false hits"). Its links carry marketing UTM tags. cargo-pool and Mitts are about 2 months old with single-digit stars. The cargo issue it cites as a proposal is a closed duplicate. None of this says the tools are bad. It says "recommend in docs, don't depend on them".

## 4. Measurements on this Mac (part C)

Setup [measured]: M1 Max, 10 CPUs, macOS 26.6, rustc and cargo 1.97.1, this repo at `e7e23a6` cloned onto a fresh 30 GiB sparse APFS image, a temp `CARGO_HOME` (one `cargo fetch`, 112 crates), `cargo build --workspace --locked --offline` (**build only, no test targets**), `-j4`, `nice 15`. Space is the volume's free-space delta. **Load average was 57 to 104 throughout, so wall seconds are not claimed; only CPU seconds are.** One run each. Everything was deleted afterwards.

| Case | Space MiB | CPU s | Workspace / registry pkgs compiled | Note |
|---|---|---|---|---|
| **Cold build, tree a** | **482.9** | **50.1** | 6 / 42 | `target/` 579.9 MiB allocated: `deps` 303.5, `incremental` 268.1 (46%), `build` 21.3 |
| (i) `cp -c` of `target/` only into a new `git worktree` b | clone ≈0 (2 s), build **371.9** | 31.6 | **6 / 0** | Saves 23% space and 37% CPU. Reproduces prior M1. `clonefile` keeps mtimes, but the checkout's sources are newer, so all workspace crates rebuild |
| (i) Whole-tree clone a→c with times kept (`cp -c -R -p`) | **2.9** clone + **0** build | **0.09** | **0 / 0** | 99.4% less. It is M1b without the carry step |
| … then a leaf edit in c (`crates/demo`) | 20.3 | 1.6 | 1 / 0 | Edit compiled into c; source a stayed clean (marker absent; rebuild of a: 0 compiled) |
| … then a core edit in c with **a's `target/` moved away** | 357.8 | 30.2 | 6 / 0 | Linked OK |
| Paths of a inside c's `target/debug` | 104 files | | | 49 `.d`, 8 build-script `root-output`, workspace rlibs and rmeta, and **binaries' debug maps: 373 to 494 OSO entries point into a's object files**. `libsqlite3-sys` `output` has `rustc-link-search` into a's tree; harmless here only because sqlite is bundled in the rlib |
| (ii) Shared `CARGO_TARGET_DIR`, two fresh worktrees, parallel cold builds | 483.5 total | 52.0 + 0.1 | 6/42 + 0/0 | **Second build: "Blocking waiting for file lock on build directory", waited about 50 s (the whole first build)**, then compiled nothing (same commit). With different code: wrong binary [prior] |
| (iii) `CARGO_INCREMENTAL=0` | 310.6 (−36%) | 47.9 | 6 / 42 | Cheap opt-in for agent worktrees; slower edit-rebuilds [inferred] |
| (iii) `CARGO_INCREMENTAL=0` + `profile.dev.debug=0` | **138.5 (−71%)** | **36.8 (−27%)** | 6 / 42 | Biggest no-tool saving; no debugger symbols |
| (iii) `debug = "line-tables-only"` | 401.0 (−17%) | 45.8 | 6 / 42 | |
| (iii) `cargo clean -p tadpole-core` in the clone b | Cargo said 264.8, real **110.1** | | | Clones make du-style numbers overstate what gets freed |
| sccache 0.21 (built into the temp dir, local disk, 238 CPU s to build), worktree f fills, g reuses | g: **481.5**, plus cache 27→37 MiB | not comparable¹ | | g: **36 hits / 44 cacheable (81.8%)**, 21 of 67 calls not cacheable (13 bin, 4 incremental, 1 proc-macro) |
| sccache plus `SCCACHE_BASEDIRS` and `SCCACHE_ALLOW_INCREMENTAL=cache`, worktrees h then i | i: **489.9**, plus cache 58 MiB | not comparable¹ | | i: **44 / 48 (91.7%)**, 17 of 67 not cacheable (bins, proc-macro). Still **no disk saved per worktree** |
| `--remap-path-prefix` | not run | | | A `RUSTFLAGS` change rebuilds every unit [inferred, Cargo fingerprints include flags]; not measured |

¹ With sccache, compilation runs inside the sccache server, outside the `time` of the cargo process, so CPU seconds undercount.

## 5. Options for the MVP (part D)

| Option | Effort (agent-days) | Saves | Risk | Issues |
|---|---|---|---|---|
| **1. Docs page plus the existing warning (RECOMMENDED now)**: never share a target dir; per-worktree target; for agent worktrees `CARGO_INCREMENTAL=0` and `debug=0` (−71% measured); sccache for CPU only; Kache named as a third-party option with its global-setup caveat; delete `target/` of finished worktrees; one concurrency rule | **0.5 to 1** | Up to 71% per worktree, if the user opts in to settings in their own repo | Nil to Tadpole; advice only | Answers #226 and #227 item 2 (needs owner OK to close); #170 unchanged |
| 2. Opt-in Rust seed adapter (clone `target/` plus the guarded time carry, i.e. M1b) | **6 to 10** (adapter on the existing engine about 3 to 4, R-GATE measurements about 2 to 3, hard-link policy and fault tests about 1 to 2) | 99% unedited and about 90 to 96% after a leaf edit [measured today, one run]; 23 to 33% without the carry | **Correctness**: stale code if times lie (prior probe); `CARGO_MANIFEST_DIR` and `OUT_DIR` paths into the seed (prior fixture; 104 files here); debug maps into the seed. **Cleanup**: a removed seed frees nothing while clones live; `cargo clean` overstates. Needs the owner to unpark #170 | Reopens #170; closes #226 if it passes the gate |
| 3. Integrate sccache or Kache (set `RUSTC_WRAPPER` for the user) | 2 to 4 | sccache: CPU only, **0 disk**. Kache: disk claims unverified | Writes to the user's global Cargo config (tenets 4 and 15, invisibility contract); Kache young with fast churn | None closed |
| 4. Lease pool (cargo-pool style) | 10+ | Similar to option 2 | Global git hook and wrapper; slot eviction deletes build state; the reference implementation is Linux only and unlicensed | Contradicts MVP-only (tenet 11) |

**What contradicts our earlier measurements:** nothing in the numbers. One framing does: "copy-on-write solves it". Our data says copy-on-write of `target/` alone gives about 23 to 33%. The large win needs file times carried over, and that is the unapproved, hazard-laden part. All the external tools that win big do the same (cargo-pool "backdate", Kache "seeding" of registry units only plus its own key-checked store), or they replace Cargo's planner (Mitts).

## 6. Owner decisions

1. Approve **option 1** (one docs PR, about 0.5 to 1 agent-day), and say whether it may close #226 and #227 item 2.
2. Keep Rust sharing **parked** (#170 as decided), or unpark option 2 with its R-GATE run (6 to 10 agent-days, needs the M1b repeat on a second Rust repo).
3. Whether the docs may **name third-party tools** (sccache, Kache) at all, given Kache's age and its global setup.
4. Whether workers on this repo should adopt `CARGO_INCREMENTAL=0` and `debug=0` in their own worktrees to ease #227. This is a swarm-ops choice, not a product one.

Not done: a Kache run (its setup is a hard stop), release profile, test targets (prior data covers them), `--remap-path-prefix`, a second repository, any repeat runs. Cleanup: sccache server stopped, image detached (`hdiutil info` shows none), temp dir deleted.
