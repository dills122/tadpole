# Build-output adapters: one seed engine, an adapter per ecosystem

2026-12-08 · worker BO-0 (design only) · **a design note, not a build: nothing here is implemented and no code or measurement was added** · authority: the owner's order of 2026-12-08, "node we seem to have figured out for enough users, but for rust and other languages we only save the file space, not deps or build output" · builds on: [Tier B](tier-b-dependency-sharing.md) (the seed store, merged under `crates/core/src/deps/`), [SPIKE-RUST](../gates/evidence/rust-target.md), [Gate 1d](../gates/gate-1d.md) · public sources: [build-output-sources.md](build-output-sources.md)

**Labels** follow the [charter](../swarm-charter.md) section 7: **[measured]** (a committed run), **[modeled]** (arithmetic on stated inputs), **[inferred]**, **[unverified]**, **[PROPOSED]** (a design choice not yet decided by the owner). This note adds **[documented]**: read in a public page, **through a search result and not by opening the page** (see the sources file); it is weaker than [measured] and says only what the page was reported to say. Repositories are labels only (`R8`, `R13`, ...) as in Gate 1d; census names are never written here. Efforts are S (under a day), M (one to two days), L (three to five), rough author estimates [not measured].

**A running measurement.** The orchestrator reports a measurement, RUST-TARGET-2, running at the time of writing. Its pre-registration is **not in the repository at `53e0912` and was not read**. The Rust go/no-go list in section 6.2 is built on the follow-up list SPIKE-RUST fixed in [its "Go/no-go tests for the next step"](../gates/evidence/rust-target.md#gono-go-tests-for-the-next-step-fixed-now-for-whoever-runs-it) and section 0.9. **When RUST-TARGET-2's pre-registration lands, it governs the Rust measurement; where it differs from section 6.2, the differences are recorded and the stricter line applies.** This note does not wait for it.

## 1. Result in one paragraph

**The Rust build output is the one place where an adapter would pay, and it is also the one place where reusing compiled artifacts can silently run the wrong code. So the Rust path is gated, default-off in every stage, and nothing that reuses compiled artifacts is approved.** Gate 1d measured the reason to want it: the clone arm shares tracked files and nothing else, so for R8 (a Rust library, 403.9 MiB of `target/` per worktree) the saving is 1.3%, for this repository `target/` is 1.7 GiB per added worktree, and for a Python virtual environment (R14, 114.8 MiB) 5.7% [measured, [Gate 1d](../gates/gate-1d.md)]. SPIKE-RUST measured two mechanisms: a plain `clonefile` of `target/` (**registry units fresh, 0 of 108 rebuilt; all 44 workspace units rebuilt; 33% saved**), and a clone plus a **file-time carry** onto the new worktree's tracked files (M1b, 0 of 152 units rebuilt, 5.1 MiB instead of 1,767 MiB, one run, one repository) [measured]. **Reviews of this note found that the carry, as first written, can make Cargo run stale code** (a concurrent writer, a killed hook, or a Cargo build between two steps), and that **compile-time paths baked into artifacts (`env!("CARGO_MANIFEST_DIR")`, `env!("OUT_DIR")`) are behaviour, not decoration**, including in registry and Git dependencies that no tracked-file scan or mtime rule can reach. Section 4.1.0 is therefore a **safety statement**: (a) the carry and any reuse of compiled workspace or test artifacts is **not approved**; (b) one gate, **R-GATE**, lists the evidence required before any Rust reuse, including the registry-only seed; (c) the first, conservative candidate is a **registry-only seed** (mode R: clone, then **invalidate** every workspace unit and every dependency artifact whose path independence is unknown), which is subject to the same dependency-path gate and **may save much less than 33%** once invalidations are counted [unverified]; (d) the carry (mode C, now an **anchor stamp applied to the staged clone before publication**, so Cargo never sees a half-done state) comes **only** if its protocol passes the full gate. The Tier B code is mostly reusable: the store, staging, `clonefile`, exclusive-rename publication, rollback, sweep, events, the shim hook and the daemon accounting do not know what a package manager is. What is Node-specific is the seed's **targets, key, end-of-install evidence, scripts policy, read-only check and the `.cache` skip**, and **one generic rule is wrong for Rust as written: the shape walk refuses any file with more than one hard link** (`crates/core/src/deps/hash.rs`), and Cargo is expected to hard-link its final binaries out of `target/debug/deps/` [inferred; not counted in any committed data] (section 3.2). The other six ecosystems divide cleanly: **Python** should be advised toward `uv` (a venv is not relocatable, and a cloned venv with an editable install would silently import another worktree's code), **C and C++** and **Swift** cannot be cloned (build trees embed absolute paths, [documented](build-output-sources.md)), **Go**, **.NET** and **JVM** already keep their expensive state in a per-user cache outside the worktree, so there is little or nothing to clone. **Not yet known:** whether Cargo's dependency artifacts can be classified as path-independent without reading the user's registry sources, what the registry-only seed saves after invalidation, whether the anchor stamp works at all, what a swarm burst gets when no fresh seed exists yet, and whether a hook that must clone and verify a multi-GiB seed fits the 30 s budget.

## 2. What exists today, and which parts are generic

Read at `53e0912`. "Generic" means the code could serve any ecosystem with no change; "mixed" means the shape is generic and some lines are Node's; "Node" means it is about npm, yarn classic or `node_modules`.

| Part | What it does | Verdict | What Rust (or any adapter) needs changed |
|---|---|---|---|
| `deps/clone.rs` (`FsOps`, `SysOps`) | `clonefile` of a directory, `renamex_np(RENAME_EXCL)`, volume question (device, APFS) | **generic** | nothing |
| `deps/stage.rs` (`Store`, `Op`, lock, `sweep`, `remove_seed_dir`) | `<git common dir>/treepool/deps/{seeds,stage,lock,events}`, exclusive lock for capture and eviction, shared for materialize, stale stage and partial-seed sweep, `<key>.used` | **generic** | nothing; seeds of two ecosystems live side by side under distinct key hashes |
| `deps/events.rs` (`Reason`, `Event`, `append`, `read_all`) | append-only JSON lines, codes and counts, no paths | **mixed** | `Reason` has Node variants (`NoNodeModules`, `EndArtefactMissing`, `UnknownDotEntry`, `Pm(Refusal)`); needs an ecosystem field in `Event` and an ecosystem-defined reason code (a `Reason::Eco(&'static str)` variant) so the log stays path-free and the "no path" test still holds |
| `deps/hash.rs` (`walk`, `shape`, `content`, `shapes`, `dot_entries`) | tree walk without following symlinks, shape hash (path, kind, mode, size, link target), content Merkle hash, **findings: absolute or escaping symlinks, files with `nlink > 1`, devices** | **mixed** | the `.cache` skip is Node's (`CACHE_DIR`); the **hard-link finding is a refusal for Node and must become a policy** (section 3.2); the symlink rule is generic |
| `deps/verify.rs` (`Marker`, `read_marker`, `verify_seed`, `rollback`) | marker written last by rename, seed verified against shape and content hash, rollback of unmodified published directories (device, inode, ctime) | **mixed** | `Marker` carries `end_artefact`, `check_exit`, `check_flags`, `node_version`, `pm_version`; these become an ecosystem-defined `facts` map; marker `version` goes from 1 to 2 and a version-1 marker reads as Node. Rollback and `verify_seed` are generic |
| `deps/status.rs` | read-only view of the store: seeds, bytes, ages, outcome counts, symlink-safe | **generic** (it only reads the marker) | show the ecosystem per seed |
| `deps/seed.rs` (`Engine`) | the orchestration: `run` = key, materialize, else capture from `source`, then materialize; `step` points (kill harness, cancel flag, budget); capture refusals in design 4.2 order; `build_partial`; publication; rollback; `sweep`; `evict` | **mixed (the skeleton is generic)**; Node lines: the early `source/node_modules` test, `targets_of` (root plus workspace member `node_modules`), `KNOWN_DOT_ENTRIES`, the end-of-install artefact, `scan_installed` (scripts policy), `run_check` (the PM's read-only check), `.cache` removal, `SUPPORTED` | split into a generic `Engine<E: Ecosystem>` and a Node `Ecosystem`; behaviour for Node **byte-identical** (section 3.3) |
| `deps/key.rs` (`DepsKey`, `compute_key`) | key from the new worktree's files: lockfile hash, PM and version, node version, platform, arch, scripts policy, workspace shape, config-file hashes | **Node** | stays as Node's key; `canonical()` text `treepool-deps-key/1` is **not changed** (changing it would orphan every existing Node seed) |
| `deps/pm/`, `deps/scripts.rs`, `deps/workspace.rs` | detection, runner, cleaned environment, npm and yarn classic checks, install-script policy, workspace shape | **Node**, except `CleanEnv`, `PmRunner`, `SystemRunner` and `resolve_in_path`, which are a **generic "run a tool with a cleaned environment and a process group"** facility and are reused for `rustc -vV` and `cargo --version` | rename or re-export; no behaviour change |
| `crates/git-shim/src/deps_hook.rs` | `after_create`, the `deps-share` marker (`auto` or off), `catch_unwind`, a 30 s budget, cancel flag, a `PATH` with repository entries removed | **mixed** | marker reading, panic guard, budget, cancel and the `PATH` rule are generic; the hook calls the Node engine directly and needs to call "every enabled ecosystem" (section 3.5) |
| `crates/daemon/src/deps_report.rs`, `space_report.rs` | seeds are one more owner tree in the extent scan; a file budget for dependency directories read from the markers | **generic** | the cap `DEP_FILES_CAP` was sized for `node_modules` (150,000 files); a Rust seed is about 7,000 files [measured, this repository] and fits |
| `crates/cli/src/deps.rs` | `treepool deps status` | **generic** | show ecosystem |

**Answer to "what stays and what moves".** Nothing leaves `crates/core/src/deps/`. The Node-only files (`key.rs`, `pm/`, `scripts.rs`, `workspace.rs`) and the Node lines of `seed.rs` move into a sub-module `deps/eco/node/` (a rename plus one trait implementation, with the existing tests in `deps/tests/{key,seed,faults,writer}.rs` unchanged as the oracle). Rust is added as `deps/eco/rust/`. The store, hash, verify, events, status, clone and stage files stay where they are with the changes listed above.

## 3. The shared adapter interface

### 3.1 The trait

[PROPOSED.] The engine owns every safety property (staging outside the worktree, exclusive publication, one-time marker, rollback of unmodified directories, kill points, budget, cancel, events). An adapter answers questions and does ecosystem work only through this surface, so it cannot weaken a safety property by omission.

```rust
// crates/core/src/deps/eco/mod.rs  (new; sketch, not code to paste)
pub trait Ecosystem {
    /// "node", "rust", ...  Recorded in the marker (`ecosystem`) and in every event. Node's key
    /// text keeps its own header and has no ecosystem line; every other ecosystem's canonical
    /// text starts with `ecosystem=<id>` under its own header (section 3.4).
    fn id(&self) -> &'static str;

    /// Is this worktree mine? Process-free where possible (a lockfile, a manifest).
    /// Err(refusal) = "do nothing", with a typed reason.
    fn detect(&self, project: &Path) -> Result<Detected, EcoRefusal>;

    /// The directories to seed, relative to the project, each Git-ignored, none a symlink.
    fn targets(&self, project: &Path, detected: &Detected) -> Result<Vec<String>, EcoRefusal>;

    /// Everything that must be equal for a seed to be valid, computed from the NEW
    /// worktree's own files and cleaned-environment tool versions (never the source's).
    fn key(&self, project: &Path, env: &CleanEnv, runner: &dyn Runner) -> Result<SeedKey, EcoRefusal>;

    /// Source side: is this tree a complete, quiet, fresh build or install? Read-only.
    /// Returns facts for the marker (end artefact, build epoch, manifest of tracked files).
    fn seed_ok(&self, source: &Path, targets: &[String], ctx: &SeedCtx) -> Result<Facts, EcoRefusal>;

    /// Hash-walk policy: which dot entries are known, which subdirectory to skip,
    /// whether hard links inside the tree are allowed (section 3.2).
    fn walk_policy(&self) -> WalkPolicy;

    /// After capture: an ecosystem check on the SEED (scripts policy for Node). Read-only.
    fn check_seed(&self, seed_tree: &Path, targets: &[String], facts: &Facts) -> Result<(), EcoRefusal>;

    /// After publication into the worktree, before anything runs: ecosystem fix-ups.
    /// Rust: invalidate staged artifacts; mode C only: the anchor stamp. Node: none. Runs on
    /// the STAGED clone before publication; the engine passes a handle limited to the stage
    /// and never to the worktree, so no tracked file can be written; it logs the counts.
    fn post_fix(&self, dest: &Path, seed: &SeedView, facts: &Facts) -> Result<Fixup, EcoRefusal>;

    /// The tool's own cheap read-only check of the published tree, or None.
    /// A verdict that differs from the one recorded at capture rolls the run back.
    fn verify(&self, dest: &Path, env: &CleanEnv, runner: &dyn Runner, facts: &Facts)
        -> Result<Option<Verdict>, EcoRefusal>;

    /// One line for `deps status` and the Space screen: what this seed is.
    fn status_line(&self, marker: &Marker) -> String;
}
```

| Method | Node (today, in `seed.rs`, `key.rs`, `pm/`) | Rust (this note) |
|---|---|---|
| `detect` | one lockfile, supported kind | `Cargo.lock` and a `Cargo.toml` workspace or package; refuse if the effective target directory is not inside the worktree (4.1) |
| `targets` | root and member `node_modules` | `target/` (whole), or `target/` **and** the `build-dir` when Cargo's `build.build-dir` is set inside the worktree [documented, B4] |
| `key` | `DepsKey/1` | rustc commit hash and host triple, cargo version, `Cargo.lock` SHA-256, workspace shape, effective `RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS`, `RUSTC_WRAPPER` and `[build]` settings read from worktree-local config files, `CARGO_HOME` location (4.1) |
| `seed_ok` | idle, end artefact, no unknown dot entry, before/after shape hash | idle; no cargo or rustc process with the source as working directory; **every tracked file's mtime is not newer than the oldest workspace-unit dep-info** (the freshness fact the manifest depends on: the seed's outputs were built from exactly the manifest's bytes); records the manifest (path, size, SHA-256, mtime) of the tracked files |
| `walk_policy` | `.cache` skipped; hard links refused | nothing skipped; hard links allowed **only if every link's peers are inside the same target** (3.2) |
| `check_seed` | install-script policy | the **path-use scan** (3.2 point 6 a to c) and the **dependency classification** (point 6 e): records crates with compile-time path use and the dependency units to invalidate; refuses a seed whose build-script record it cannot read |
| `post_fix` | none | **mode C only, disabled until the gate passes:** the **anchor stamp** on the **staged** clone (3.2 point 3). **Mode R and mode C both:** invalidate staged dependency artifacts of unknown path independence and, in mode R, delete workspace-unit fingerprints (3.2 point 6 (e), 4.1.0) |
| `verify` | `npm ls --all --offline`, `yarn check --integrity`, differential | **None.** Tadpole does not run builds, and `cargo build` has no dry-run mode that reports freshness [inferred; `--unit-graph` is not freshness]. The safety net is Cargo's own fingerprint check plus `seed_ok` and the gate of 4.1.0 |
| `status_line` | `npm 10.9.9, 60,211 entries` | `rustc 1.97.1, aarch64-apple-darwin, 7,228 files, profiles: debug` |

### 3.2 The generic rules that must change for Rust

1. **Hard links.** `hash::shape` counts `nlink > 1` as a finding and `seed.rs` turns it into `UnsafeEntry`. For Node that is right (a pnpm store link would reach outside the tree). For Rust it would refuse every seed if Cargo hard-links final binaries out of `target/debug/deps/` into `target/debug/` [inferred: Cargo "uplifts" final artifacts; the SPIKE harness counts "hard links once" in its allocated-bytes helper, which suggests the author expected them, but **no committed record counts multiply-linked files in a Rust target**]. A policy is needed: allowed when **all peers are inside the seeded tree** (the engine counts links per inode within the walk and compares with `nlink`; a surplus means a link to the outside, a refusal). Two facts are **[unverified]** and are the first Rust test (6.2, R-HL): how many multiply-linked files a real Cargo target has, and whether `clonefile(2)` of a directory keeps intra-tree hard links as links or splits them. Either result is acceptable if bytes are equal and writing a file in the clone never reaches the seed (the engine's content hash on the seed proves the latter).
2. **Content hash on every reuse.** `Engine::new` sets `ContentMode::Always` (design decision O4's strict side). A Rust seed is about 1.9 GiB of allocated bytes [measured: 1.88 GiB, 7,228 files]; reading it fully on **every** worktree creation would cost far more than the clone (4.6 to 4.7 MiB and 4 to 5 s [measured]) and may exceed the 30 s hook budget [unverified: no read throughput was measured for this]. Rust must use the shape hash per reuse and the content hash at capture and after any doubt (the recommendation already written in O4). This is a per-ecosystem **mode default**, not a trait method.
3. **The freshness fix (mode C only) never writes a user file, works on the staged clone, and is not approved.** Earlier drafts followed SPIKE-RUST's M1b and **set the modification time of the new worktree's tracked files** to the seed's, and a later draft did a "set, verify, repair" on them. Reviews showed that **no ordering of "check the bytes, then set the time" on the user's files is safe**: a writer can slip in between check and set, and if the hook is killed, or Cargo runs, between a set and its repair, changed bytes keep an old time. The hook runs after the worktree is published (`crates/git-shim/src/handler.rs` calls `deps_hook::after_create` after `announce`), so the worktree's files are already visible to editors and to Cargo, and neither the source idle check nor the store lock protects them. **Excluding writers is not available** [inferred; none tried]: an advisory `flock` binds only cooperating processes; the immutable flag makes editor saves fail visibly; the store lock protects the seed, not the destination. So the adapter **never writes a tracked file**, and it does its one fix **on the private staged clone of `target/`, before that clone is published** by the one `RENAME_EXCL` rename. Cargo therefore sees either no `target/` or the finished one, never a half-done state; a killed hook leaves a stage directory that the next run sweeps.

   **The mechanism [PROPOSED, "M1c"; NOT measured. SPIKE-RUST measured only the file-time variant, M1b].** Cargo calls a unit fresh when none of its input files is newer than the unit's dep-info anchor in `.fingerprint/<unit>/` [documented, B1]. For each **workspace** unit U in the staged clone:
   1. Read the clock **before reading anything**: `T = now - ε` (ε = 100 ms [PROPOSED; set by R-STAMP-EPS]).
   2. Read U's input list from rustc's dep-info next to its outputs (`deps/<name>-<hash>.d`, makefile syntax) [inferred; Cargo's layout is internal, so the cargo version is in the key; an unreadable or unfamiliar layout means U is **not stamped**, and "not stamped" means its fingerprint is **deleted** from the stage so it rebuilds]. Every input must be a tracked file in the seed's manifest and not in a crate with compile-time path use (point 6); otherwise U is not stamped.
   3. For each input in the new worktree: open `O_RDONLY | O_NOFOLLOW`, `fstat` (inode, size, mtime), hash the bytes through the descriptor, `fstat` again. Require bytes equal to the manifest hash, identical `fstat` before and after, and an mtime **earlier than T**. Otherwise U is not stamped.
   4. Only if every input passed: set the staged anchor file's time **to T**.
   5. After every unit: publish the stage.

   **What this argues, and what it does not** [argument only; **not tested; not approved; no claim of safety in every interleaving is made**]. An anchor is only ever set to a time earlier than the moment its inputs were read, so a write that lands after the read gets a later time and Cargo should call U dirty; a write before the read is in the hash. Because the stamp runs on the stage, no consumer observes an intermediate state and an interruption leaves nothing visible. **What remains unproved:** that Cargo takes freshness from this one file for lib, bin, test and build-script-run units (B1 is a search snippet; R-ANCHOR); that a save between the read and publication is always caught (R-RACE tests it, including after the final verification); that nothing else (a registry dependency, a path-bearing artifact) makes a stamped unit wrong (point 6). **Residual holes, stated:** a tool that changes an input and restores an old time (`touch -r`, `rsync -t`, `cp -p`, `tar x`) after the read (Cargo has the same hole today); a memory-mapped write whose time is updated only at flush [unverified]; a wall clock set backwards; **and a time ε margin cost**: a tracked file written within ε before T (a checkout that just finished) leaves its units unstamped, so they rebuild (R-STAMP-EPS). Tier B's C1b needs **no exception**: nothing outside `target/` changes. **Mode C stays disabled** (the adapter is mode R or nothing) **until the whole of R-GATE and the mode-C tests of section 6.2 pass.**

4. **Reasons.** The refusal set grows by `eco:<code>`; the log keeps codes only.
5. **`Engine::run` early exit.** The engine tests `source/node_modules` before touching the store; this becomes `E::detect` plus `E::targets`.
6. **Compile-time paths in outputs are behaviour, not decoration (the path gate).** An earlier draft of this note called paths inside Rust artifacts cosmetic. That is wrong as a blanket rule. A compile-time `env!("CARGO_MANIFEST_DIR")` (or `CARGO_MANIFEST_PATH`, `env!("OUT_DIR")`, or a path a build script passes with `cargo:rustc-env=`) bakes the **source worktree's absolute path** into the binary. A unit that the carry leaves fresh then reads files from the **source checkout** at run time: stale when the destination's data differ, broken when the source is removed, although every source byte matches. **This repository does it:** `env!("CARGO_MANIFEST_DIR")` appears in 12 places in 4 of its 6 workspace crates (`cli`, `conformance`, `daemon`, `git-shim`), for example `crates/daemon/src/server/removal_tests.rs:151` and `crates/daemon/src/stub.rs:21`, which locate `api/schema.json` and `api/golden` [measured by `grep` on `53e0912`]. Cargo does not track these built-in variables as inputs and drops command-synthesised environment dependencies from dep-info [documented in Cargo's `dep_info.rs` and `manifest.rs` source pages, **reported by the PR reviewer; not opened by this worker**; the two pages are listed as B21 and B22 in the [sources file](build-output-sources.md); the same source notes the analogous `OUT_DIR` relocation problem]. SPIKE-RUST's pass line U4 ("final binaries have the same bytes as the source's") therefore measured the **hazard** as a success: identical bytes means identical embedded paths. The gate:
   * **(a) path-use scan, read-only, at capture:** every tracked `*.rs` file and `build.rs` is scanned for `env!`, `option_env!` and `concat!` of `CARGO_MANIFEST_DIR`, `CARGO_MANIFEST_PATH` and `OUT_DIR`, and every `cargo:rustc-env` line; the crates with a hit are recorded in the marker's `facts`.
   * **(b) rebuild, do not stamp:** for a crate with a hit **none of its units is stamped**, so that crate's units rebuild with the destination's own paths, and so do their dependents. Everything else is stamped.
   * **(c) unknown means no stamp:** a use the scan cannot rule out (a proc macro or a build script that emits environment, an `include!` of generated code) leaves that crate unstamped; a build script whose output the scan cannot read makes the seed **refused**.
   * **(e) dependency artifacts that no mtime rule can reach.** Withholding a stamp forces a rebuild only for sources **in the tracked worktree**. The sources of **registry and Git dependencies are outside it**, and Cargo omits their source-mtime dependencies [documented in Cargo's `dep_info.rs`, reported by the PR reviewer, not opened by this worker; source B21]. A registry or Git dependency whose build script writes a generated file and whose code reads it at run time through `env!("OUT_DIR")` keeps **the source's target path** inside its cloned artifact, and rebuilding the workspace consumer still links that stale dependency; removing the source then breaks the destination. So the rule applies **to mode R as well as mode C**, and it acts on the staged clone: for every non-workspace unit **whose path independence is unknown**, the adapter **deletes its staged artifacts** (its `.fingerprint/<unit>` directories, its `deps/<name>-<hash>.*` outputs and its `build/<unit>/` directory) so Cargo rebuilds it in the destination with the destination's paths, and **refuses the whole seed** if it cannot classify a unit or read a build-script record. **Unknown** means any of: the unit has a build-script record whose `out/` directory is **not empty**; the record's `output` file contains a `cargo:rustc-env=` line or any other line naming the source's absolute path; the record cannot be read; the unit's fingerprint layout is not one this cargo version is known to use. **Path-independent** (not invalidated): a build script with an **empty** `out/` directory and no such line (it only emits `cfg` flags, as `proc-macro2`, `quote`, `serde` and `libc` do [documented in `fetch-audit.json`'s list of 18 build-script crates; their outputs were not read here]); a crate without a build script. This uses only files **inside the seed** and never opens the user's `CARGO_HOME` (owner question Q11 asks whether a read-only scan of registry sources may refine it). A **path dependency outside the worktree** (`../lib`) is a **refusal**: its absolute path differs per worktree. **Cost, not measured:** the invalidated set is the units with generated files **plus the units that depend on them**, which Cargo rebuilds because a dependency's output is then newer [inferred]; if it is large the registry-only saving shrinks toward zero (R-DEPCOST decides).
   * **(d) a run-time backstop, R-PATH (section 6.2):** destination-only data changes and removal of the source checkout. A static scan cannot be proved complete, so R-PATH is a **condition of claiming general Rust support**, not a substitute for (a) to (c). The opt-in text must say that a repository whose binaries read build-time paths is rebuilt for those crates.
   * **Cost, honestly:** in this repository four of six crates would not be carried, and their units and test targets hold most of the 66% of bytes that sit in workspace units [measured split, SPIKE-RUST; the consequence is **inferred**]. So **99.7% (b1) is an upper bound for a repository with no compile-time path use, not the expected figure here**; the figure for this repository is what R-U1G measures.

### 3.3 What must not change

The Node behaviour, its key text, its tests and its marker semantics. The refactor item (BO-1, section 6.3) is accepted only if every existing test in `crates/core/src/deps/tests/`, `crates/git-shim/tests/deps_hook.rs` and `crates/conformance/tests/deps_seed.rs` passes **unmodified** and a version-1 marker still verifies.

### 3.4 The marker and the store

One store, many seeds: `seeds/<key-hex>/` where each ecosystem owns its own canonical key text, so hashes of different ecosystems cannot collide. **Node keeps its `treepool-deps-key/1` text unchanged** (it has no ecosystem line, and changing it would orphan every existing Node seed, section 3.3). **Every non-Node ecosystem defines a canonical text under a different header**, for example `treepool-build-key/1` followed by `ecosystem=rust` as its first line, then its own components, so a Rust key and a Node key can never hash to the same seed directory name. The marker records `ecosystem` explicitly; a version-1 marker (no `ecosystem` field) is read as Node. A seed's `marker.json` version 2 adds `"ecosystem"` (required in version 2), `"facts"` (a string map: for Rust the build epoch, the profile directories present, the rustc commit hash) and, for Rust mode C only, `"carry_manifest"`: a sorted list of `(tracked path, size, SHA-256, mtime)` for the source's tracked files at capture, held **in the marker** (about 800 entries here [measured: 797 tracked files]; a 100,000-file repository would have a manifest of megabytes, a risk noted in 6.1). Eviction, `<key>.used`, the two-seed keep rule and the 14-day rule are unchanged.

### 3.5 Hook and opt-in

`deps_hook::after_create` today asks one engine. [PROPOSED]: it asks each enabled ecosystem in a fixed order (node, rust), each with its own share of the one 30 s budget and each writing its own events, and a failure in one never stops the other. The opt-in is **a new marker, `<git common dir>/treepool/build-share`**, whose content lists ecosystem ids one per line (`rust`), same reading rules as `deps-share` (regular file, not a symlink, at most 64 bytes, anything unparsable is off). `deps-share` keeps its present meaning (Node, exactly `auto`) so no Node test changes. **Default OFF for every ecosystem.** The settings screen and a per-repository switch need the schema change that [CR-DEPS-1](../change-requests/t2c-deps-share-setting.md) already describes for Node, extended to a per-ecosystem list; that is a frozen-contract change and needs the owner's written approval at a gate window (charter section 4, rule 4). The alpha needs only the marker.

## 4. Ecosystem by ecosystem

Each subsection answers the same questions in the same order. **Bytes** are Gate 1d medians per worktree unless stated [measured]. Evidence labels are on every claim.

### 4.1.0 Safety statement for Rust reuse (read first)

1. **Nothing that reuses compiled Rust artifacts is approved.** That covers the file-time carry (M1b), the anchor stamp (M1c), and the registry-only seed (mode R, below). **Each is disabled by default in every stage**, per repository and per ecosystem (marker `build-share`, 3.5), and stays disabled in the product until **R-GATE** (section 6.2) has passed and the owner has said so.
2. **The document makes no claim that any protocol is safe in every interleaving.** What section 3.2 gives is an argument and a list of tests that would have to pass.
3. **Two modes, two different risks.**
   * **Mode R, registry-only seed** (the first, conservative candidate): clone `target/` into the stage, **delete every workspace unit's fingerprint** so workspace units always rebuild (this does not depend on the new worktree's file times, which the Tadpole clone backend may preserve from its anchor; **[unverified]**, R-BACKEND-MTIME), **delete the artifacts of every dependency unit whose path independence is unknown** (3.2 point 6 (e)), then publish. It does not touch workspace freshness. Measured basis: a plain clone left **0 of 108 registry units rebuilt and rebuilt 44 of 44 workspace units, a 33.7% and 33.2% saving** [measured, SPIKE-RUST, `git worktree add` worktrees]; the saving after invalidation is **unknown**.
   * **Mode C, the carry** (the second candidate): mode R plus the anchor stamp of 3.2 point 3 on the staged clone instead of deleting the fingerprints of verified workspace units. Measured basis: only M1b, a different mechanism, one run [measured].
4. **R-GATE.** The evidence required before **either** mode is enabled anywhere: interruption (the hook killed at every step, then Cargo run: nothing falsely fresh), a concurrent Cargo build during the hook, a save after the final verification, **compile-time path use** in workspace crates **and in registry and Git dependencies** (source renamed and removed, destination-only data changes), refusal or invalidation of every dependency artifact whose path independence is unknown, plus the invisibility suite. The list is R-GATE in 6.2; a miss on any line is a no-go for both modes.
5. **Staged accordingly** (6.3): the gate and its measurements first, mode R behind the gate second, mode C third and only if its protocol passes the full gate.

### 4.1 Rust and Cargo `target/` (the first adapter, gated)

| | |
|---|---|
| **Private bytes per worktree today** | This repository: **1,767 to 1,798 MiB** of `target/debug` for `cargo build --workspace` plus `cargo test --workspace --no-run`, three cold builds agreeing within 1.7%; 49.5% in `deps`, 44.2% in `incremental`, 4.1% final binaries, 2.1% build-script output [measured, SPIKE-RUST]. R8 (one library crate, debug): **403.9 MiB** build plus 16.4 MiB after an edit [measured, Gate 1d]. The clone arm saves 1.3% on R8 [measured] |
| **What is safe to share** | **Only what the gate approves; nothing is approved today.** Measured: registry units are fresh after a plain clone (0 of 108 rebuilt, 2 of 2 pairs); workspace units are not (44 of 44 rebuilt) because the new files are newer [measured, `git worktree add` worktrees]. With the file-time carry (M1b): 0 of 152 units rebuilt, 5.1 MiB, final binaries bit-identical to the source's (5 of 5), **which also means identical embedded paths (3.2 point 6)**; one added function in the core crate: 38 of 44 workspace units rebuilt, the edit **is** compiled (marker found in the rlib), 1,103.3 MiB, 37.6% less than cold [measured, one run]. Registry units are shareable only after dependency artifacts of unknown path independence are invalidated (3.2 point 6 (e)) |
| **Freshness and identity key** | Cargo decides freshness of a unit by comparing input file times with the dep-info file written last [documented, B1]; `-Z checksum-freshness` replaces times by checksums but is nightly-only [documented, B2]. The unit's metadata hash uses a path **relative to the workspace** for path packages, so two worktrees at different absolute paths use the **same unit file names** [documented, B3; measured: M2 and M3 shared one file set]. Key for the seed: rustc commit hash and host (`rustc -vV`), cargo version, `Cargo.lock` hash, workspace shape, effective `RUSTFLAGS` and `[build]` settings from worktree-local `.cargo/config.toml`, `RUSTC_WRAPPER`, `CARGO_HOME` location (registry unit paths) [PROPOSED; mismatch behaviour not run]. A wrong key costs bytes, not correctness, because Cargo's fingerprints then rebuild [inferred, SPIKE-RUST break list]; the one hole is file times |
| **Invisibility checks (read-only)** | `git check-ignore -q target` (and the build-dir when split); `target` is a real directory, not a symlink; **the effective target directory is inside the worktree** (see "silently wrong" below); idle detector on `target/` (no process with it as working directory or an open file inside, a settle period); no cargo or rustc process with the source as working directory; tracked files not newer than the oldest workspace dep-info (`seed_ok`); shape hash before and after the clone; symlink rule; hard-link policy (3.2). `git status --porcelain=v2 --untracked-files=all` byte-equal with and without the adapter, as Tier B C1a; M1 and M1b showed only `!! target/` [measured] |
| **What can silently go wrong, and the check that catches it** | (1) **A seed whose worktree files are older than its outputs gives stale code**: a worktree with a marker edit, files set 40 days old, seeded by clone, rebuilt 0 of 152 units and had no marker [measured, 2 of 2 pairs]. Caught by: a unit is stamped only when **every input's bytes equal the capture-time manifest, verified after the clock was read** (3.2 point 3); a unit with a differing, missing or untracked input is not stamped and rebuilds. A fault test makes a seed from a source that was edited after its build and requires `seed_ok` to refuse (pre-registered as test (c) in SPIKE-RUST's follow-up). (2) **A shared `CARGO_TARGET_DIR` (or `build.target-dir`, or a shared `build-dir`) across worktrees gives the other worktree's code, silently**: b's first build compiled nothing and ran a's code, then a became contaminated with b's code, same final binary bytes, 2 of 2 pairs, in M2 and M3 [measured]. Caught by: `detect` refuses when the environment or a worktree-local config file points the target or build dir outside the worktree or at a path shared by two worktrees, and the Space screen can say so as **advice** (a user who has set this globally is already in the hazard). Whether Tadpole may read the user's `~/.cargo/config.toml` to see a global setting is owner question Q4 (it conflicts with Tier B's C4a). (3) **A build script that reads an ignored file outside the tracked set**: Cargo's own `rerun-if` rules decide; a missing or newer file reruns the script [inferred]. Not tested. (4) **Paths inside artifacts**: 54 of 211 registry output files differ between two independent cold builds in different worktrees, so a clone carries the source's target path in them (debuginfo and panic strings, cause not established) [measured; cause unverified]. Paths in **debuginfo and panic strings** are cosmetic [inferred]; paths **baked in by `env!("CARGO_MANIFEST_DIR")`, `OUT_DIR` or `cargo:rustc-env` are behaviour** and are handled by the path gate (3.2 point 6, R-PATH). A seed is test-equivalent to a clean build only for crates with no such use, not byte-identical. (5) **A seed holds bytes alive**: deleting or `cargo clean`-ing the source frees nothing until every clone is gone [inferred, APFS clone semantics]; the Space screen must show the seed |
| **Opt-in and fallback** | Off by default, per repository, marker `build-share` (3.5). No fresh seed, a key mismatch, any refusal, any error, a cancelled or over-budget hook: the worktree is what plain creation makes and the shim's output and exit status are unchanged (Tier B C5c). Tadpole never builds to make a seed |
| **Cargo's build-dir split** | `build.build-dir` / `CARGO_BUILD_BUILD_DIR` (Cargo 1.91) put intermediate files in a separate directory and leave final binaries in `target-dir` [documented, B4, B5]; measured on 1.97.1: sharing one build dir across worktrees has the same wrong-code hazard (M3, 2 of 2) [measured]. The layout is called internal and a new one is nightly-only [documented, B4], so the adapter treats it as opaque (clone the whole directory) and the cargo version is in the key. If the build dir is inside the worktree and ignored, it is a second target of the same seed |
| **sccache** | `RUSTC_WRAPPER=sccache` caches compiler outputs by key; `SCCACHE_BASEDIRS` lets different checkouts share hits [documented, S105, S106]. It saves **time**, not worktree disk (the outputs are still written into each `target/`) and is said not to cache incremental compilation [unverified: SPIKE-RUST could not confirm it]. It coexists with the seed (Cargo's fingerprints are unaffected) and is in the key. The adapter recommends nothing about it. Tier A may mention it |
| **Effort** | gate measurements S to M (BO-G); mode R adapter L (BO-1, BO-2, BO-3 to BO-5); mode C M more (BO-2c), **only after the gate** |
| **Verdict** | **NOT APPROVED. Run the gate first (BO-0, BO-G); build mode R only if R-GATE passes; build mode C only if its protocol also passes the mode-C tests.** Everything default-off. What the numbers would be if it passes [modeled, **not results**]: SPIKE-RUST's M1b figures at 5 worktrees, 80% if none edits the core crate and 30% if all do, are an **upper bound for mode C on a repository with no compile-time path use**; this repository uses `env!("CARGO_MANIFEST_DIR")` in 4 of 6 crates (3.2 point 6), so its mode-C figure is whatever R-U1G measures; mode R's figure is whatever R-DEPCOST measures and is at most the plain clone's 33%. For R8's workload the earlier arithmetic (about 77% less than plain Git) assumed M1b's ratio transfers and that R8 has no compile-time path use; **it is withdrawn as a planning number** until R-GATE and R-U1G have run on R8-like repositories |

### 4.2 Python virtual environments

| | |
|---|---|
| **Private bytes today** | R14 (wheels only into a venv, hash-checked): **114.8 MiB per worktree** for the dependency step, 1.0 MiB build, total clone-arm saving **5.7%**, below the 64 MiB floor [measured, Gate 1d]. Python has no build output of its own; byte-compilation stood in [measured, labelled modeled work] |
| **What is safe to share** | **Not the venv itself.** The wheel contents are safe to share, which is what `uv` does by linking from its cache. A venv's console scripts hard-code the interpreter's absolute path in the shebang and `pyvenv.cfg` `home` is absolute [documented, B8], so a cloned venv's scripts point into the **source** venv. Worse and silent: an **editable install** (`pip install -e .`, `uv sync` of a project) records the source worktree's path in a `.pth` or finder file, so a cloned venv in worktree B would import worktree A's code [inferred; not measured; this is Python's equivalent of the Cargo shared-target hazard] |
| **Identity key (if ever cloned)** | lockfile hash (`uv.lock`, `poetry.lock`, hashed requirements), Python exact version and build, platform, arch, the install tool and its version |
| **Invisibility checks** | `git check-ignore -q .venv`; `pyvenv.cfg` parse; scan scripts and `.pth` files for the source's absolute path (a **refusal** here, unlike Rust where paths in artifacts are cosmetic: a path in a script is behaviour) |
| **What can go silently wrong** | the editable-install case above; a stale `__pycache__` (harmless); a venv created by a Python that has since been upgraded (`home` points to a missing interpreter, loud) |
| **uv** | uv links wheels into a venv from its cache; the default link mode is **clone (copy-on-write) on macOS and Linux** in the source of uv 0.0.53, and a different default (hardlink) in 0.0.48 [documented, B6, search snippet; the official uv pages were not reached]. When the cache and the venv are on different volumes uv copies, and an explicit hardlink mode is downgraded silently [documented, B7, a user's report]. So the lever is: **the uv cache on the worktrees' volume** (the default `~/.cache/uv` is on the home volume, which is usually the worktrees' volume too [inferred]) |
| **Opt-in and fallback** | Not an adapter. Advice only |
| **Effort** | S for the advice (Tier A, 6.3 BO-6); S for the measurement that decides whether the advice is worth showing (6.2 P-1) |
| **Verdict** | **Advise `uv` rather than clone a venv. NO-GO for a venv adapter.** A fixed reopening condition is in 6.2. One honesty point for line 4: `uv`'s saving applies to plain Git's arm equally (both arms would use `uv`), so it changes **disk**, not the clone-versus-plain **ratio**, exactly as a same-volume pnpm store did in [Gate 1c](../gates/gate-1c.md); the claim is "your worktrees cost less", not "Tadpole saved this" |

### 4.3 C and C++ (CMake and Ninja)

| | |
|---|---|
| **Private bytes today** | R13 (CMake and Ninja, one target): **82.7 MiB build output** per worktree plus 0.7 MiB configure; clone arm **49.4%**, 0.6 points short of the line; 1.2% of the private bytes (about 5 MiB of 413) is the whole difference [measured, Gate 1d] |
| **What is safe to share** | **Not the build directory.** `CMakeCache.txt` records the source directory (`CMAKE_HOME_DIRECTORY`) and the binary directory, and a copied build tree whose cache names another directory fails to configure; the standard fix is deleting the cache or the build directory [documented, B9, search snippets]. `build.ninja` and the dependency files hold absolute paths [inferred; stated by experience, not read from a page here]. A clone is therefore broken by construction, not merely stale |
| **Identity key (if a cache were shared)** | compiler path and exact version, flags, source file content, include paths |
| **ccache and sccache** | ccache `base_dir` rewrites absolute paths under it to relative ones and `hash_dir=false` can give hits across different directories at the cost of wrong working-directory paths in debug info; the manual calls rewriting "a brittle hack" and one report found the documentation did not match what it saw [documented, B10]. Either tool saves **compile time** across worktrees. **Disk:** ccache copies cached objects into each build directory; ccache has a file-clone option that would make that copy copy-on-write on APFS [unverified: background knowledge, not in any page reached; **its presence and behaviour on this machine are the first thing to test**]. If it works, the build directory's bytes become shared with the cache without any Tadpole code |
| **Invisibility checks** | none needed (no clone) |
| **What can silently go wrong** | ccache with `base_dir` and a wrong `hash_dir` choice: objects with a wrong working directory in debug info (cosmetic) or, per one bug report, a cache hit that is not correct [documented, B10, snippet; unverified] |
| **Opt-in and fallback** | advice only; the user's own ccache configuration is theirs |
| **Effort** | S for the measurement (6.2 C-1); S for the advice |
| **Verdict** | **NO-GO for cloning a CMake or Ninja build directory (fixed now: it cannot pass).** **Advise a compiler cache; measure ccache with its clone option on a same-volume cache first.** Not MVP |

### 4.4 Go

| | |
|---|---|
| **Private bytes today** | R3: the worktrees hold **no build output**; the Go build cache is one directory per user, shared by every worktree, and grew **207.6 MiB for five worktrees (40.9 MiB each, the same on both arms)**; clone arm 39.7% [measured, Gate 1d]. The cache **did not hit across worktrees** [inferred, not tested]: compile actions embed the directory |
| **What is safe to share** | It is already shared. With `-trimpath` the package directory is **left out of the cache key**, and a test in Go's own repository builds in one directory and again in another and expects no compile [documented, B12, search snippet]. The cache is safe for several processes on one machine, not across machines [documented, B13] |
| **Key / checks / silent errors** | the Go toolchain's own action ID; nothing for Tadpole to compute. Silent error: none found; the module cache (`GOMODCACHE`) is read-only content-addressed data [inferred] |
| **Opt-in and fallback** | `GOFLAGS=-trimpath` is a user setting (`go env -w` writes the user's global Go environment, which Tadpole never does) |
| **Effort** | S (advice and one measurement, 6.2 G-1) |
| **Verdict** | **Nothing to build.** Advise `-trimpath` for repositories that build in many worktrees, **if** G-1 shows the shared cache stops growing with the number of worktrees. `vendor/` is tracked data and is already shared by the clone [inferred] |

### 4.5 .NET

| | |
|---|---|
| **Private bytes today** | R12: build output **14.7 MiB**, dependency step 0.9 MiB, private total **17.7 MiB** per worktree against 365.2 MiB tracked; clone arm **94.7%** [measured, Gate 1d]. The NuGet global packages folder did not grow [measured]: packages are extracted once into a per-user folder |
| **What is safe to share** | The packages folder is already shared. `obj/` holds `project.assets.json` (restore output) [documented, B14]; whether it holds absolute paths is not in the pages reached (they say a project file with absolute paths breaks when moved) and is [inferred from experience] to include the project path and package folders. **A clone of `obj/` and `bin/` is not worth the risk for 15 MiB** |
| **Key / checks / silent errors** | not designed |
| **Opt-in and fallback** | none |
| **Effort** | 0 |
| **Verdict** | **No adapter, no advice needed.** The private part is small next to what the clone already shares; the line is met on R12 without it. Revisit only if a .NET repository with a large `bin/` appears |

### 4.6 JVM (Gradle and Maven)

| | |
|---|---|
| **Private bytes today** | **Not measured.** G1d skipped its one Kotlin and Gradle repository because Kotlin-DSL build scripts and a wrapper that downloads a Gradle distribution could not be judged safe [measured fact, Gate 1d]. Every number about JVM bytes is **[unverified]** |
| **What is safe to share** | The Gradle User Home (`~/.gradle`) holds dependency caches and the **local build cache** (`build-cache-1`), already one per user [documented, B16]. The build cache is keyed by input hashes and Gradle's guidance is that task inputs be **relocatable** (`@PathSensitive`) so outputs load into a different build directory [documented, B16]; so enabling it lets many worktrees reuse task outputs **without any clone** and Gradle cleans unused entries after 7 days by default [documented, B16]. The project's `build/` directory still receives the unpacked outputs (private bytes, copied) [inferred]. The project's `.gradle/` directory and the configuration cache are [inferred] not relocatable; one old report says the dependency cache stored absolute paths [documented, B17, old]. Maven: `~/.m2` shared, `target/` private [unverified, background] |
| **Key / checks / silent errors** | none for Tadpole. Silent error: a non-relocatable task input produces a cache miss, not a wrong result [inferred] |
| **Opt-in and fallback** | `org.gradle.caching=true` is the user's setting in their `gradle.properties` or the build; Tadpole writes neither |
| **Effort** | S for a measurement (6.2 J-1), blocked on choosing a repository whose build scripts can be read and judged safe |
| **Verdict** | **No adapter.** Advise the Gradle build cache and say plainly that disk may not fall (outputs are unpacked per worktree), time will. Not MVP |

### 4.7 Swift, SwiftPM and Xcode

| | |
|---|---|
| **Private bytes today** | **Not measured** in any committed file. [unverified] |
| **What is safe to share** | SwiftPM's `.build` holds `workspace-state.json` and other files that treat paths as absolute, and the layout is called an implementation detail that can change between versions [documented, B18, B19, search snippets]. Xcode's DerivedData is a per-user folder outside the repository, with a folder name derived from the project and a hash of its path [unverified: not in any result; background knowledge]; if so every worktree gets its own DerivedData folder and **Tadpole's Space screen, which scans the worktree, does not see it at all** [inferred] |
| **Key / checks / silent errors** | not designed |
| **Opt-in and fallback** | `swift build --build-path` and `xcodebuild -derivedDataPath` move the directory [documented, B20, B18]; Tadpole sets neither |
| **Effort** | S for a measurement (6.2 S-1): bytes of `.build` and of the DerivedData folder per worktree on a disposable copy of one Swift package |
| **Verdict** | **Measure before any claim; no adapter.** Not MVP. A cheap, honest Tier A item is to **show** per-worktree DerivedData bytes if the measurement shows they are large |

### 4.8 One table

| Ecosystem | Per-worktree private bytes (measured unless noted) | Share by clone? | Shared already? | Verdict | Effort |
|---|---|---|---|---|---|
| Rust | 1,767 to 1,798 MiB (this repository); 403.9 MiB (R8) | **only what the gate approves** (plain clone 33% measured; the carry is M1b-measured, unapproved, and its replacement unmeasured) | no | **gated; mode R first, default-off** | L |
| Python | 114.8 MiB (R14) | no (venv not relocatable; editable-install hazard) | uv's cache, if used | **advise uv** | S |
| C and C++ | 82.7 MiB (R13) | no (CMake and Ninja embed absolute paths) | compiler cache if used | advise a compiler cache; measure | S |
| Go | 0 in the worktree; 40.9 MiB of a per-user cache | nothing to clone | yes, per user | advise `-trimpath`; measure | S |
| .NET | 14.7 MiB (R12) | not worth it | packages yes | none | 0 |
| JVM | not measured | no | Gradle user home yes | advise Gradle build cache; measure | S |
| Swift | not measured | no | no | measure | S |

## 5. The swarm case

**The scenario.** An agent swarm creates many worktrees of one repository within minutes (the owner's charter allows up to 6 workers at once; a user's own agents may create more). Each worktree will build. What does the adapter do?

### 5.1 What one seed is

One seed per **key**, not per worktree. For Rust the key is section 4.1's: toolchain and host, cargo version, `Cargo.lock` hash, workspace shape, flags, `CARGO_HOME`. **Profile is not in the key** [PROPOSED, a departure from the order's wording]: the profile directories (`debug`, `release`, per-triple directories) sit side by side inside `target/`, Cargo keeps them independent, and keying by profile would multiply seeds of overlapping bytes. The marker lists which profile directories the seed holds; a worktree that builds a profile the seed lacks simply builds it. If seeds per profile are wanted (a partial clone of `target/debug` only), the cost is two or three seeds per toolchain; the owner can ask for it (Q10).

### 5.2 Who builds the first seed

Tadpole never builds (Tier B's rule, kept; owner question Q2 asks whether that changes). A seed is **captured from a build somebody already made**, at the moment a **later** worktree is created, from the source `anchor_of` chooses. Today that function returns the **first non-bare worktree listed by `git worktree list` whose directory exists** (`crates/core/src/clone/backend.rs`), which is the main checkout in the usual layout [inferred from Git's listing order]. The candidates:

| Source | When it works | When it does not |
|---|---|---|
| **The main checkout** (the default anchor) | The user builds and tests in it. It is the most stable tree: nobody edits it between a build and the next creation | It is often **not** at rest: tracked files were edited after the last build (`seed_ok` refuses), an editor or rust-analyzer is writing in `target/` (the idle detector says busy or unknown; with `IgnoreUnreadableOtherUid` a quarter of processes are unreadable on a normal account [documented in `idle.rs`, not re-measured]), or the user builds in a worktree, not main |
| **The most recent agent worktree whose build finished and is quiet** | A swarm that builds in every worktree has, a few minutes after creation, many complete builds | Agent worktrees are **edited** while they work, so `seed_ok` (tracked files not newer than the build) fails except in the window right after a build and before the next edit; a seed made from a worktree **at a different commit** is still valid (Cargo rebuilds what differs; in mode R every workspace unit is rebuilt anyway) but drifts |
| **The first worktree that finishes** | Natural for a swarm | The shim is not invoked when a build ends. Capture happens only at the **next creation**, or from a daemon trigger [PROPOSED, later: capture on build-quiet, which needs a daemon watcher and is not in this design's MVP] |
| **A Tadpole-run build in a private staging worktree** | Guarantees a seed | Breaks "Tadpole never builds": 157 to 184 CPU seconds cold for this repository [measured], network if dependencies are not fetched, and it spends the user's machine unasked. **Owner decision Q2; recommendation: no** |

**What a burst gets.** If ten worktrees are created inside one minute and no fresh seed exists, **all ten pay the full price**: seed capture happens at the first creation only if the source qualifies, and the clones of that creation then serve the other nine. If the main checkout is built and at rest, the first creation captures (a clone of 1.9 GiB in 4 to 5 s and a shape hash [measured clone time; hash time unmeasured]) and every later one clones. If it is not, the burst pays full price and **only worktrees created after some tree qualifies benefit**. This is an honest limit: the adapter helps the steady state (a repository that is built in its main checkout, with worktrees created over days) more than the instantaneous burst. T3-style measurement of both cases is in 6.2 (R-SW).

### 5.3 Concurrent captures and builds

* Capture takes the exclusive store lock (`Store::lock(false)`), materialize the shared lock; **ten simultaneous creations produce one capture** (the second finds a valid seed after the lock and returns `AlreadySeeded`) and ten clones [inferred from `capture_inner`; test R-SW].
* The lock is **not** held while a build runs; Tadpole never takes a Cargo lock. Each clone has its own `.cargo-lock` file inode [inferred], so two builds in two worktrees never block each other, unlike a shared `CARGO_TARGET_DIR`, where the lock contention behaviour was **not exercised** [unverified, SPIKE-RUST].
* The seed is immutable (mode 0500, nothing in Tadpole opens it for writing); a clone is copy-on-write, so one worktree's build never reaches the seed or a sibling. The content hash at capture, and the shape hash per reuse, catch a foreign write (Tier B section 5).
* The seed's cost is **shown** (the daemon already counts it as an owner tree) and the bytes are shared, not extra, until the source is deleted or cleaned; then the seed is the only holder: about 1.9 GiB for this repository, once.

### 5.4 Freshness and eviction

* **Drift.** A seed ages as the repository moves: more units rebuild per new worktree (the b2 case, 1,103 MiB, is the upper figure for a core edit in this repository [measured]). A new key (`Cargo.lock`, toolchain) is a **different seed**; an old seed is evicted when it is not the newest for the repository (keep at most 2, [PROPOSED], as Tier B), unused for 14 days, the repository is unenrolled, the user removes it, or free space is below the low-space floor.
* **A looser key for `Cargo.lock`** (use the nearest seed when the lock differs by a few crates) would help repositories whose lock changes often: Cargo reuses every unit whose fingerprint still matches, and dead units for old versions remain in `target/` forever [inferred; Cargo does not collect them]. It is **not in the MVP**: it needs a measurement of how many units a one-crate bump rebuilds (6.2 R-LK) and a bloat rule.
* **Superseding.** A newer valid capture for the same key replaces the older; an invalid seed is never repaired (Tier B 5).
* **Hook time.** Capture (clone, shape hash before and after, content hash of 1.9 GiB) plus the anchor stamp (read and hash each workspace unit's inputs, 797 tracked files here) must fit the budget; **none of the hash costs has been measured** and the budget is 30 s [PROPOSED in Tier B]. If a repository's tracked files number in the tens of thousands, the carry manifest and its hashing are a risk (6.1).

## 6. Recommendation, fixed go/no-go lists, and items

### 6.1 Ranked recommendation

| Rank | Ecosystem | Action | MVP? | Why |
|---|---|---|---|---|
| 1 | **Rust** | **Run the gate first.** Then mode R (registry-only seed, default-off) behind it; mode C only if its protocol also passes. Nothing is enabled before R-GATE | **candidate, not approved**; MVP only if R-GATE passes (it is the only ecosystem with a measured, large, shareable private part, but the shareable part is unproven once path-bearing artifacts are excluded) | this repository 1.7 GiB per added worktree, R8 1.3% today |
| 2 | Python | Tier A advice to use `uv` with its cache on the worktrees' volume; one measurement first | **yes, advice only** (S) | R14 is 5.7%; a cheap text; no code that touches the user's files |
| 3 | Go | Tier A advice `-trimpath`, after G-1 | later | small bytes (40.9 MiB) |
| 4 | C and C++ | Measure ccache with file-clone; advise | later | R13 is a near miss (49.4%); 1.2% of its private bytes would pass it |
| 5 | JVM | Measure, then advise the Gradle build cache | later | unmeasured |
| 6 | Swift | Measure | later | unmeasured |
| 7 | .NET | Nothing | no | 94.7% already |

**Risks to the Rust recommendation, largest first.** (1) **Reuse of path-bearing artifacts**: compile-time `env!("CARGO_MANIFEST_DIR")` in this repository's workspace crates (4 of 6) and `env!("OUT_DIR")` or baked paths in registry and Git dependencies; no mtime or tracked-file rule reaches the dependencies (3.2 point 6). (2) **Freshness hole**: the carry, in any form, is measured only as M1b (one run, one repository, debug); the anchor stamp has never run and depends on Cargo's internal layout, keyed by cargo version. (3) **The registry-only saving may vanish** once units of unknown path independence and their dependents are invalidated (R-DEPCOST). (4) The Tadpole clone backend may preserve the anchor's tracked-file times, so a plain clone may **not** rebuild the workspace units the way SPIKE-RUST's `git worktree add` worktrees did [unverified; R-BACKEND-MTIME]; mode R deletes the workspace fingerprints for exactly this reason. (5) The hard-link rule is unverified (3.2 point 1). (6) The hook's time. (7) A burst without a fresh seed gets nothing (5.2). (8) The saving depends on edit locality: a core-crate edit still costs 62% of cold [measured, M1b]. (9) No cheap verification exists (`verify` is none), so more rests on `seed_ok` and the gate than in Node.

### 6.2 Go/no-go tests, fixed now

Thresholds are fixed **now** and are not changed after a run (the project's rule, as in Tier B section 7). Each Rust line must hold **in both pairs** where pairs are run. Reference lines U1 to U4 are SPIKE-RUST's section 0.9; they are repeated, not softened.

**Rust: the gate, then the modes.** Thresholds are fixed now. A miss on any **R-GATE** line is a **no-go for both modes**; the carry's own lines can fail without ending mode R. RUST-TARGET-2's pre-registration, when it lands, governs where stricter.

*R-GATE: required before any Rust reuse is enabled anywhere (mode R or mode C).*

| # | Test | Pass |
|---|---|---|
| R-PATH | **Compile-time path use, in every place it can sit.** Fixtures, each built in a source worktree, seeded, materialized into a destination, then tested: (i) a **workspace** crate reading a data file through `env!("CARGO_MANIFEST_DIR")`, and one through `env!("OUT_DIR")`; (ii) a **registry dependency** (a local directory source, offline) whose build script writes a generated file that its code reads **at run time** through `env!("OUT_DIR")`; (iii) a **Git dependency** (a local bare repository as the source) with the same pattern; (iv) a **path dependency outside the worktree**; (v) this repository's `daemon` tests (schema and goldens through `CARGO_MANIFEST_DIR`). For each: change the data **only in the destination**, build and run; then **rename the source checkout** and run; then **remove it** and run | in every case the result equals a **clean build's** in the destination (same pass, fail and ignored counts, same failing names; the fixture reads the destination's file); the adapter **invalidated or refused** every unit of unknown path independence (3.2 point 6 (e)); case (iv) is **refused**. **Any case that reads the source after reuse is a no-go for general Rust support.** The registry and Git cases must be present: local fixtures alone do not satisfy this line |
| R-DEP | **Dependency invalidation.** On this repository's seed: list the units classified unknown (non-empty `out/`, `rustc-env`, unreadable record), and confirm they and only they are deleted from the stage; a seed with an unreadable build-script record | the listed units are rebuilt in the destination; every other registry unit is fresh; an unreadable record **refuses the seed** |
| R-KILL | **Interruption.** The hook killed (the engine's kill-point harness and a real `SIGKILL`) at **every** step of capture, invalidation, stamping (mode C) and publication; then Cargo run in the destination | no `target/` is visible unless published whole; every destination builds to the same test results as a clean build; no tracked file differs from before (content **and** times); the next run sweeps the stage |
| R-CONC | **A concurrent Cargo build during the hook**: start `cargo build` in the destination while the hook runs and between any two of its steps | Cargo never sees a partial `target/`; its result equals a clean build's |
| R-RACE | **A save at every point**, including **after the final verification and before publication**, and a real concurrent writer: a tracked file changed in the destination at each step boundary | the edit is compiled (the marker is in the artifact) and no stale unit is reused; mode R is unaffected by construction (the workspace fingerprints are deleted); mode C must pass every boundary |
| R-STALE | **fault test:** seed from a source whose tracked file was edited after its build | `seed_ok` **refuses**; a miss is a no-go whatever the bytes are |
| R-HL | count multiply-linked files in a real Cargo target; clone it; write a file in the clone through cargo | the policy of 3.2 point 1 holds: the clone is complete, the seed's content hash is unchanged after the clone's build, no file outside the tree is linked |
| R-CLEAN | `cargo clean` in the source after seeding; `cargo clean` in a clone | every clone still works; the seed is unchanged |
| R-KEY | different `RUSTFLAGS`, release profile, a different cargo or rustc version, a different `CARGO_HOME` | the seed is refused **or** Cargo rebuilds and the final binaries equal a fresh build's |
| R-TGT | `CARGO_TARGET_DIR` set to a shared path; `build.target-dir` outside the worktree in a worktree-local config | the adapter **refuses** with a typed reason |
| R-WRAP | `RUSTC_WRAPPER` set (a stub wrapper) | works or refuses; never a wrong binary |
| R-BACKEND-MTIME | the modification times of tracked files in a worktree made by Tadpole's own clone backend, against the seed's outputs | report; if a plain clone leaves workspace units fresh there, mode R's deletion of workspace fingerprints is mandatory and the SPIKE-RUST 33% is not the mode-R baseline |
| R-INV | Tier B's C1 to C5 as tests with Rust: `git status` byte-equal on and off; worktree byte-equal outside `target/` (**no exception**: nothing in a tracked file changes); the shim's stdout, stderr and exit status byte-equal in every refusal and fault; any doubt does nothing; the user's cargo registry and config never opened (the sandbox denies them) | all pass; an assertion is never weakened |

*Mode R only (the registry-only seed), after R-GATE.*

| # | Test | Pass |
|---|---|---|
| R-DEPCOST | this repository, plain clone versus mode R (workspace fingerprints deleted, unknown dependency artifacts deleted), 2 pairs, free-space delta, Gate 1b's method | clone plus build cost at most **75%** of cold (at least 25% saved) and a gap of at least **64 MiB**; registry units rebuilt are exactly the invalidated set and their dependents; otherwise mode R is **no-go for that repository** and the number is reported, not softened |
| R-WS2R | a second Rust workspace (owner authorises which; census R7 to R9 need authorisation, [gate-1b.md](../gates/gate-1b.md) decision 5) | R-DEPCOST's lines hold |
| R-SW | swarm: 5 worktrees created within 60 s from one qualifying main checkout; and 5 created when none qualifies | the first case: one capture, 4 clones, each meeting R-DEPCOST; the second: every worktree is exactly what plain creation makes |
| R-TIME | hook time on this repository's seed | within the budget (30 s) **or** the budget is set from this measurement; clone alone 4 to 5 s [measured] |

*Mode C only (the carry, as the anchor stamp on the staged clone), after R-GATE **and** R-DEPCOST. A miss ends mode C, not mode R.*

| # | Test | Pass |
|---|---|---|
| R-ANCHOR | **first mode-C test.** The anchor stamp on this repository's b1 and b2 and on the fixtures: which file Cargo takes freshness from for lib, bin, test units and workspace build-script run units | b1: at most 4 of 44 workspace units rebuilt (the path-use crates excepted); b2: the edit is compiled; a miss ends mode C (BO-9b is the fallback) |
| R-STAMP | a unit with a differing input, an input missing from the manifest, an input outside the tracked set, a crate with path use, a layout the adapter does not know | not stamped; its fingerprint is deleted; it rebuilds; the edit is compiled |
| R-STAMP-EPS | stamping right after creation, the margin ε (100 ms) | report the fraction of units left unstamped because an input is newer than T; ε is set from this; a fraction above 25% is a miss |
| R-U1 | b1 (same commit), 2 pairs, this repository, **path gate on** | clone plus build cost at most **10%** of the cold worktree's, **excluding the units R-PATH forces to rebuild**, and a gap of at least 64 MiB; registry units rebuilt at most 2% (excluding the invalidated set) |
| R-U1G | R-U1 with **no exclusion**: the product number | **reported, not judged against R-U1's 10%**; the opt-in text and any saving claim use it; if it is below mode R's saving, mode C is not worth building for this repository |
| R-U2 | b2 (one added function in `crates/core/src/lib.rs`) | the core rlib contains the marker (the edit is compiled) |
| R-U3 | the source rebuilt afterwards; `git status --porcelain --ignored` | 0 units rebuilt; only `!! target/` (b1) or `target/` and the edit (b2) |
| R-U4 | b1 final binaries | mechanism check only: equal bytes include equal embedded paths, so it proves nothing about run-time behaviour; R-PATH decides that |
| R-LEAF | a **leaf-crate** edit (a crate nothing depends on) | at most **25%** of cold [modeled expectation, unmeasured] |
| R-WS2 | a second Rust workspace, as R-WS2R | R-U1 to R-U3 equivalents pass |

**Python (advice).**

| # | Test | Pass |
|---|---|---|
| P-1 | R14's workload with `uv sync` (clone link mode, cache on the image's volume), 5 worktrees, 3 pairs, Gate 1d's method | per-worktree private bytes at most **15%** of pip's 114.8 MiB; otherwise **the advice is not shown** |
| P-NO | venv clone | **NO-GO, fixed:** reopen only if P-1 passes **and** the owner asks, and then only with a refusal on any absolute path in `bin/` or any `.pth` that names the source |

**C and C++.**

| # | Test | Pass |
|---|---|---|
| C-NO | clone of a CMake or Ninja build directory | **NO-GO, fixed**: it cannot pass (the cache names the source directory) |
| C-1 | R13-like build, 5 worktrees, ccache with its file-clone option on a same-volume cache, 3 pairs | build-directory private bytes at most **50%** of the plain build's; otherwise the advice says time only |

**Go.** G-1: 5 worktrees with and without `-trimpath`, one shared cache: cache growth with `-trimpath` at most **50%** of without; otherwise no advice.

**JVM.** J-1: one Gradle repository whose scripts can be read and judged safe, build cache on versus off, 5 worktrees: report bytes and time; advice only if disk or time falls by at least **30%**.

**Swift.** S-1: report `.build` and the worktree's DerivedData folder bytes on a disposable copy; no pass line (a measurement).

**.NET.** None.

### 6.3 Staged items

Paths are proposals checked against the repository at `53e0912`; the orchestrator re-checks them before each spawn. "Merged" means on `main` today. Sizes S, M, L as above.

| Item | Stage | What | Owns | Depends on | Size |
|---|---|---|---|---|---|
| **BO-0** | now (item 1: the gate) | **RUST-TARGET-2** (already running, with probes). Its results and pre-registration, when they land, are read against R-GATE | its own paths | spike harness, merged | (running) |
| **BO-G** | now, after BO-0's pre-registration is read (item 1: the gate) | **Gate probes, measurement only, no product code:** R-PATH (all five cases, **including the registry and Git dependency fixtures**), R-DEP's classification on this repository's seed, R-HL, R-BACKEND-MTIME, R-DEPCOST's invalidation count, R-ANCHOR's question "which file does Cargo take freshness from". Throwaway harness in the style of SPIKE-RUST, disposable images, network denied | `docs/spikes/rust-gate/` (new), `docs/gates/evidence/bog.md` (new), `docs/gates/data/bog/` (new) | SPIKE-RUST harness (merged); the owner's authorisation for a second workspace, if used | **M** |
| **BO-1** | after BO-0's pre-registration lands | **Refactor to the trait, Node unchanged** (section 3): `Ecosystem` trait, `Engine<E>`, Node moved to `deps/eco/node/`, `Reason::Eco`, marker v2, `WalkPolicy` with the hard-link policy and `.cache` skip as parameters; **no Rust code** | `crates/core/src/deps/eco/mod.rs` and `eco/node/*` (new), `deps/{seed,key,verify,hash,events,status}.rs`, `deps/pm/*`, `deps/scripts.rs`, `deps/workspace.rs` (moved), `deps/tests/*` (**no assertion changed**), `pub mod eco;` in `deps/mod.rs` | Tier B T1a, T1b, T1c, T2a, T2b merged | **M** |
| **BO-2** | **item 2: mode R behind the gate**, after BO-1 **and R-GATE passes** (BO-G and, for the interruption lines, this item's own tests) | **Registry-only seed (mode R), default-off:** `detect`, `targets`, `key`, `seed_ok` and the manifest, the dependency classification and the invalidation of staged dependency artifacts, deletion of workspace-unit fingerprints, refusal of path dependencies outside the worktree and of unreadable build-script records, `walk_policy`, refusal codes, a scripted runner for `rustc -vV` and `cargo --version`; unit and fault tests: R-DEP, R-KILL, R-CONC, R-RACE (mode R lines), R-STALE, R-PATH (the fixtures), R-KEY, R-TGT, R-WRAP, with a stub tool and a synthetic target tree | `crates/core/src/deps/eco/rust/*` (new), `deps/tests/rust_*.rs` (new) | BO-1; BO-G passes | **L** |
| **BO-2c** | **item 3: mode C, the carry, only if its protocol passes the full gate**, after BO-2 and R-DEPCOST | **Anchor stamp on the staged clone** (3.2 point 3), the path-use scan's no-stamp rule, its unit tests (R-STAMP, R-STAMP-EPS) and the conformance lines R-ANCHOR, R-U1 to R-U4, R-U1G, R-LEAF, R-WS2. **Not started** if R-ANCHOR or any R-GATE line failed; **everything stays default-off** | `crates/core/src/deps/eco/rust/stamp.rs` (new), `deps/tests/rust_stamp.rs` (new) | BO-2; R-DEPCOST passes | **M** |
| **BO-3** | after BO-1 | **Hook and marker:** `build-share` marker reader, a loop over enabled ecosystems with per-ecosystem budget shares, per-ecosystem events; Node behaviour and `deps-share` unchanged | `crates/git-shim/src/deps_hook.rs` (additions), `crates/git-shim/tests/deps_hook.rs` (additions); one changed call in `handler.rs` only if the signature must change (otherwise none) | BO-1 | **M** |
| **BO-4** | after BO-1 | **Status and space:** ecosystem in `deps status`, in `deps_report`, in the seed owner tree label; a Rust seed in the 150,000-file budget test | `crates/core/src/deps/status.rs`, `crates/daemon/src/deps_report.rs`, `crates/cli/src/deps.rs` | BO-1 | **S** |
| **BO-5** | after BO-2 and BO-3 | **Conformance on disposable APFS images**, real cargo, network denied, `#[ignore]` by default: R-GATE (R-PATH with registry, Git and path dependencies, source rename and removal, R-KILL with a real `SIGKILL`, R-CONC, R-RACE, R-HL, R-CLEAN, R-INV), R-DEPCOST, R-SW, R-TIME (mode R); the mode-C lines only for BO-2c; evidence file | `crates/conformance/tests/build_seed_rust.rs` (new), `docs/gates/evidence/bo5.md` (new), `docs/gates/data/bo5/` (new) | BO-2, BO-3 | **M** |
| **BO-6** | now (docs and Swift text only) | **Tier A advice:** Python (uv and the cache's volume), Go (`-trimpath`), C and C++ (compiler cache), Gradle (build cache), and the **shared `CARGO_TARGET_DIR` warning** (needs Q4); detection reads only the worktree and the ignored-directory scan the app already does | `app/Sources/Space/DependencyDetection.swift`, `SpacePresentation.swift`, tests in `app/Tests/TreepoolSpaceTests/` | NA1 and 4.6 (merged); the measurements P-1, G-1, C-1 for the **text** | **S** per ecosystem |
| **BO-7** | now, independent | **Measurements** P-1, C-1, G-1, J-1, S-1 (one item each, harness copied from `g1d_space.rs`, never edited in place) | `crates/conformance/tests/g1e_<lang>.rs` (new), `docs/gates/gate-1e.md` (new), `docs/gates/data/g1e/` (new) | Gate 1d merged; owner's repository authorisation | **S to M** each |
| **BO-8** | only with the owner's written approval at a gate window | **Schema:** a per-ecosystem build-share setting (extends CR-DEPS-1) | frozen files and daemon settings, as T2c | BO-3; owner approval | **L** |
| **BO-9b** | fallback, owner decision (frozen contract) | **File-time carry before publication:** only if R-ANCHOR fails and the owner still wants mode C: run M1b's carry on the staged copy inside the clone backend, before the worktree is visible; it needs the same R-GATE and a write-race argument of its own | `crates/core/src/backend.rs` and `crates/core/src/clone/` (frozen or owned elsewhere: a change request first) | R-ANCHOR fails | **L** |
| **BO-9** | later, optional | **Capture on build-quiet** (daemon trigger) and the looser `Cargo.lock` key (R-LK) | `crates/daemon/src/...`, `deps/eco/rust/key.rs` | BO-5 passes; owner decides Q2 | **L** |

**MVP versus later.** **Nothing in the Rust lane is approved for the MVP today.** Order: (1) the gate, BO-0 and BO-G; (2) **mode R behind the gate**, BO-1 to BO-5, only if every R-GATE line and R-DEPCOST pass; (3) **mode C only if its protocol passes the full gate**, BO-2c. Everything is default-off at every stage. BO-6 (Python and the shared-target warning) is the other MVP candidate and does not depend on the gate. Everything else is later. If R-GATE fails, BO-1 has value only if a second ecosystem needs it and **it is not started**; the owner is told.

**Order and slots.** BO-0 is running. BO-G follows once BO-0's pre-registration has been read. BO-6 and BO-7 are independent of the Rust lane and can run now (disjoint paths). BO-1 can run in parallel with BO-G (it changes no Rust behaviour and the Node tests are its oracle) but its Rust-shaped parts wait for BO-G's findings; it is one lane in `crates/core/src/deps/`. BO-2 starts only after the gate; BO-3 and BO-4 can run together after BO-1 (disjoint paths). BO-2c waits for BO-2 and R-DEPCOST.

## 7. Open owner questions

| # | Question | Recommendation |
|---|---|---|
| **Q1** | After RUST-TARGET-2 and BO-G, and **only if R-GATE passes**, may BO-1 to BO-5 (mode R) start; and, **only if mode C's protocol passes the full gate**, BO-2c? Which second Rust workspace may R-WS2R and R-WS2 use (the census Rust repositories R7 to R9 need an explicit authorisation)? | Yes to the gate and BO-G now; mode R after the gate; mode C last; the owner names the second workspace |
| **Q2** | Who makes the first seed: only a build the user already made (this note), a Tadpole-run build in a private staging worktree (extends Tier B's O3), or a daemon capture when a build goes quiet (BO-9)? | Only an existing build for the MVP; decide BO-9 after R-SW shows what a burst gets |
| **Q3** | Separate per-ecosystem marker `build-share` (this note) or widen `deps-share`? And a per-ecosystem setting in the schema (BO-8, frozen)? | Separate marker; schema only after the pilot |
| **Q4** | May Tier A read the user's `~/.cargo/config.toml` (read-only, only the `target-dir` and `build-dir` keys) to warn about a shared target directory? It conflicts with Tier B's C4a for the adapter; for advice the app's scan is a different contract | Yes for the app's advice (read-only, parsed for two keys, never written); no for the adapter |
| **Q5** | Content-hash policy for a multi-GiB seed: shape per reuse, content at capture and after any doubt (Tier B O4's recommended side)? | Yes, for Rust |
| **Q6** | The freshness fix raises the time of Cargo's dep-info anchor files **inside the cloned `target/`** (3.2 point 3); no tracked file is written. Any objection? | None expected; this is the adapter's own clone. (The earlier question about writing times of tracked files is withdrawn.) |
| **Q7** | Gate 1 line 4 and build output (already open in the [brief](../brief.md), 2026-12-08 open questions, item 3): does a Rust build output enter the claim? | The owner decides; this note changes no line |
| **Q8** | Tier A advice for uv, `-trimpath`, a compiler cache, the Gradle build cache: advice text only, **never** writing the user's configuration. Or an A+ "setup" command like `tadpole node setup` for these? | Text only |
| **Q9** | Python: advice after P-1, or advice now without a measurement? | After P-1 (one S measurement) |
| **Q10** | Seed key and profile: one seed per toolchain and lockfile with every profile inside (this note), or one seed per profile? | One seed, all profiles |
| **Q11** | May the Rust adapter, or only the app's advice, read **registry sources under `CARGO_HOME`** read-only to scan dependencies for `env!("OUT_DIR")` and `CARGO_MANIFEST_DIR`, so fewer dependency artifacts are invalidated? It conflicts with Tier B's C4a (never open the user's caches) | No for the adapter (the default rule uses only files inside the seed); revisit only if R-DEPCOST shows the invalidated set is too large |

## 8. Not done

No code, no benchmark, no build, no install, no private repository, no network fetch by this work. Public pages were reached only through search results (see the [sources file](build-output-sources.md)); several claims are therefore [documented] at snippet strength or [inferred]. Hard-link counts, `clonefile` behaviour on intra-tree hard links, ccache's clone option, the NuGet assets file's contents, DerivedData naming, JVM and Swift bytes, hook timings and hash throughput are **not measured anywhere in the repository**. `docs/brief.md` and `docs/sources.md` are not edited (not owned paths); the orchestrator should record the owner's answers to Q1 to Q11 and register the sources B1 to B22.
