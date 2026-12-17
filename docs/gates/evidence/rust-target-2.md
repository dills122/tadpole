# SPIKE-RUST-2: does the seed clone plus a guarded time carry (M1b) hold up on more repositories, profiles and edits?

> **Archived harness · 2026-12-17.** [Restore the spike scripts](../../archived/research-2026-12-17.md) in a disposable checkout before using the historical commands below.

2026-12-08 · worker for the owner order of 2026-12-08 (relayed by the orchestrator, session treepool-1; the order's words: "for rust and other languages we only save the file space, not deps or build output, it would be nice to try to do this"; not yet in [sources.md](../../sources.md), which is not an owned path of this item, so the orchestrator should record it) · **research plus a throwaway harness; no product code** · harness: [`docs/spikes/rust-target-2/`](../../spikes/rust-target-2/) (extends [`rust-target/`](../../spikes/rust-target/)) · raw data: [`docs/gates/data/rust-target-2/` (archived in tag `archive/docs-run-data-2026-12-09`)](../data/README.md) · parent: [rust-target.md](rust-target.md) (SPIKE-RUST, merged #146) · siblings: [tier-b-dependency-sharing.md](../../design/tier-b-dependency-sharing.md), [gate-1d.md](../gate-1d.md); method, sandbox, free-space delta and the 64 MiB floor: [gate-1b.md](../gate-1b.md).

Label key (the [charter](../../swarm-charter.md) section 7): **[measured]** a run recorded in this PR's raw data, **[modeled]** arithmetic on stated inputs, **[inferred]**, **[unverified]** not run or not confirmed here, **[documented]** read in a tool's documentation, not run.

## 0. Pre-registration (written and committed before any build ran)

Everything in this section is fixed **before** the run. A miss is a result; thresholds, lines, the go/no-go table and the repository list are not edited after the first build of the real run. The commit that holds this section is earlier than every harness file and every data file in the PR. If the harness needs a fix after a dry run on a throwaway fixture, the fix goes in a dated addendum below section 0.14 that changes no line.

### 0.1 Questions

1. Does the exploratory **M1b** of SPIKE-RUST (seed clone of `target/`, plus a time carry) repeat on a **second and third repository** and on **two edit localities** (a leaf crate and a core crate), not only on one repository with one core edit? SPIKE-RUST had ONE run, ONE repository, debug profile: an unedited worktree cost 5.1 MiB instead of 1,767 MiB (0 of 44 workspace units rebuilt), a one-line core edit cost 1,103 MiB (38 of 44 rebuilt). [measured there, [rust-target.md](rust-target.md) "M1b"]
2. Is it **safe**? SPIKE-RUST's break list names one hole: Cargo judges workspace freshness by file times, so any rule that sets file times can make a worktree run **stale code**. The carry rule in section 0.6 is a proposal that closes it. Do the hazard probes of section 0.8 show it is closed, and do their **controls** show the probes can fail?
3. Does the saving survive the other two ways a user builds: **`CARGO_INCREMENTAL=0`** (44% of the debug `target/` of SPIKE-RUST was `incremental`) and the **release** profile?
4. What would each outcome mean for building a Rust build-output adapter (section 0.11), and what does it say about "other languages" (what to reuse, what not)?

Not asked: wall-clock speed (load on this machine is high and shared; section 0.4), other Rust versions, Linux, `-Zbuild-std`, sccache (documented in SPIKE-RUST, not repeated).

### 0.2 Mechanisms

| Id | What |
|---|---|
| **C** | Plain cold baseline. A worktree added with `git worktree add`, built from nothing. Run once per variant (D, I, R below); it is also the seed for that variant's M1b trees. |
| **M1b** | Seed clone plus the guarded carry of section 0.6: `clonefile(2)` of the cold tree's `target/` into a new worktree, after its tracked files are written and their times set by the carry rule; then the same commands. **Exactly as SPIKE-RUST's M1b, plus the guard** (SPIKE-RUST carried times from the live source file; this carries from a record taken at seed time, and bumps the time of any file that differs). |
| **M1b-I** | M1b with `CARGO_INCREMENTAL=0` in the environment of every cargo command of that variant, seed included. Question 3, first half. |
| **M1b-R** | M1b for the **release** profile (`--release`, the repository's own `[profile.release]`, whatever it is). Question 3, second half. |

Variants: **D** = debug, incremental as Cargo defaults (this is what SPIKE-RUST measured), **I** = debug with `CARGO_INCREMENTAL=0`, **R** = release (incremental as Cargo defaults for release, which is off).

### 0.3 Repositories (three, all Rust, all read-only sources; each cloned into disposable images)

| Label | What | Subject | Leaf edit (file) | Core edit (file) |
|---|---|---|---|---|
| **T** | this repository (6 workspace crates) | commit `53e0912` (main at the start of this work; tracked files only) | `crates/demo/src/lib.rs` (crate `treepool-demo`; nothing depends on it) | `crates/core/src/lib.rs` (crate `treepool-core`; the root of the workspace) |
| **R8** | the Rust library crate of [gate-1d.md](../gate-1d.md) (label only; names stay out of Git, as in G1d), built with `-p` of its library crate and the crates it depends on | HEAD of the owner's local checkout at the start (read with `git ls-tree` and cloned with `git clone --local --no-hardlinks`; nothing is built, installed or checked out in the original; no untracked file is copied; its commit is not recorded here) | the library crate's `src/lib.rs` (the top of its closure; only bindings crates, not built, depend on it) | the base utilities crate's `src/lib.rs` (everything else depends on it) |
| **P** | one small public workspace of my choice: **ripgrep** (`github.com/BurntSushi/ripgrep`, 10 workspace crates, 64 locked packages, all from crates.io), cloned once from GitHub with `--depth 1`, default branch head | commit `3e85c6c148fdce38a99ceeb9d2780dc7b03b4a4f` | `crates/core/main.rs` (the `rg` binary; nothing depends on it) | `crates/matcher/src/lib.rs` (`grep-matcher`; the other library crates depend on it) |

Commands per repository (all `--locked --offline`, one fixed set, the same for C and M1b; `--message-format=json` on the build commands):

| Stage | T and P | R8 |
|---|---|---|
| S1 build | `cargo build --workspace` | `cargo build -p <library crate>` |
| S2 build tests | `cargo test --workspace --no-run` | `cargo test -p <library crate> --no-run` |
| S3 test run | T: `cargo test -p treepool-core --lib --no-fail-fast` (SPIKE-RUST's known set: 440 passed, 16 failed under the sandbox). P: `cargo test --workspace --no-fail-fast`. | `cargo test -p <library crate> --lib --no-fail-fast` |
| S4 edit and rebuild | after S3, in the seeded unedited tree and in the plain tree, apply the **leaf edit** by an ordinary write, then S1 and S2 again (D only) | same |

Release (R) uses the same commands with `--release`. `cargo test` of R8 would run its target runner, which in the repository's `.cargo/config.toml` **codesigns** the test binary: this harness overrides it with `CARGO_TARGET_AARCH64_APPLE_DARWIN_RUNNER=/usr/bin/env` (an environment variable beats the file). **Nothing is signed.** The same override is set for every repository.

The edit (exactly the same bytes in every use, appended to the file): a doc comment and `#[used] pub static TPRT2_MARKER_<LEAF|CORE>: &[u8] = b"tprt2-<leaf|core>-5e1b7c4a";`. It adds data and changes no behaviour; therefore the test results and the binaries' behaviour of an edited tree must equal the unedited cold tree's (line L6). A marker found in an output file of the edited crate's units confirms the edit was compiled; **where the linker drops an unused static** (a binary-only crate), the judged fact is Cargo's own report that the edited package's unit was **rebuilt** (`fresh: false`), and the marker is a confirmation when found. In a stale-code control the unit is reported fresh.

### 0.4 Setup and safety (identical to SPIKE-RUST section 0.3 unless stated; the harness's self-test checks it before the run)

* One fresh **hdiutil APFS sparse image** (40 GiB) per repository per pair: **6 images**. The live worktrees of other workers are never read or built in. Tracked files only; no `.env`, credential or untracked file is copied; no `target/` of any original is read.
* **Toolchain**: the already installed stable `1.97.1` (rustc and cargo), run **by absolute path** from the sysroot found once through the `rustup` proxy in this repository's directory (the one read of the owner's rustup settings, disclosed again in the results). The default toolchain of the owner's rustup is a nightly; it is **not** used (I grepped R8 for `#![feature`: none, so stable is enough [measured, read-only]). `CARGO_HOME`, `HOME`, `TMPDIR`, `XDG_*`, every `CARGO_TARGET_DIR` inside the image. Nothing is installed.
* **Network**: **one lockfile fetch per repository** (`cargo fetch --locked`, three fetches in total, into a small image each, whose `CARGO_HOME` is copied into that repository's two pair images; fewer fetches than one per image). The fetch for T and P is crates.io only. **R8's lockfile also pins 11 packages from one public GitHub git repository (a procedural-macro helper crate used only by an optional feature that the commands above do not enable)**; `cargo fetch` must load them, so the R8 fetch contacts that GitHub repository once too. This is the same lockfile fetch that [gate-1d.md](../gate-1d.md) records for R8; it goes beyond "crates.io only" and is disclosed here rather than avoided. P's one GitHub clone (above) is the owner's allowance for "one small public workspace cloned once". Every build and test command runs under a per-process `sandbox-exec` profile that denies the network (loopback only), denies reads of the owner's home except the toolchain directory, and denies writes outside the image, with `env_clear` plus a short list, `--offline --locked`. No sudo, no install, no global configuration, no signing.
* **Dependency build scripts read before the first build** (from the fetched sources, for the crates in the **built closure** of the commands above, listed with `cargo tree --offline`, which builds nothing; crates of the lockfile that the commands do not build are listed but not judged): every `build.rs` and every `links` key, read for process spawning, network use and writes outside its output directory. **A repository with a script I cannot judge safe is skipped and the reason is stated.** P's own root `build.rs` runs `git rev-parse` once (a local command; the sandbox makes network structural). R8's own library build script prints linker arguments only (read).
* **Load**: `uptime` first; builds start only when the one-minute load average is 8 or lower, waiting up to 10 minutes. If it is still above 8 the run goes ahead and says so, and **time numbers are CPU seconds (user plus system of the cargo process tree), never wall seconds**; wall time is recorded and not judged. Space does not depend on load. Load was 29 on 2026-12-08 at the start of this work [measured by `uptime`].
* **Two pairs, ONE run, no retries.** A pair is one fresh image per repository. Variant order in a pair: pair 1 D, I, R, then the hazard probes; pair 2 R, I, D, then the hazard probes (the probes need D's seed, so they run right after D's trees; the order of D, I and R is reversed so that host drift does not favour one). `CARGO_BUILD_JOBS=4`, `nice -n 15`, hard timeouts (2,700 s per cargo command, 900 s per test run, 20 s per binary check). A stage that fails is recorded as failed and the lines that depend on it fail.
* The private map from label to path and commit of R8 lives in a private directory outside Git (chmod 600) and is deleted at the end; error text is never stored. Records carry labels, counts, bytes, exit codes and crate or target names; the public repository P and this repository are named. Before the PR the whole diff and `docs/gates/data/rust-target-2/` (archived in tag `archive/docs-run-data-2026-12-09`) are searched for R8's name, path, commit and every name on the owner's census list.

### 0.5 Trees in a pair, per repository

For each variant V in {D, I, R}: **a** (cold), then three seeded worktrees cloned from a's `target/`: **u** (no edit), **l** (leaf edit written before the build), **c** (core edit written before the build). Each runs S1, S2, S3. For D only, additionally: **S4 on u** (leaf edit written after u was built), then, **after every other D arm has been measured and the source's manifest check is done**, the **plain S4 reference** on a (leaf edit, rebuild; then core edit, rebuild), the four hazard probes, and **`cargo clean` of a** followed by a rebuild check of u, l and c (line L12). Trees exist in the same image at the same time.

### 0.6 The carry rule being tested (algorithm A) [PROPOSED; this section fixes what the harness implements]

* **Seed record** (taken by the harness right after the seed's S1 to S3, before any clone): for every tracked file of the seed's worktree: path, size, SHA-256, modification time; plus `outputs_time` = the oldest `invoked.timestamp` of any unit directory under `target/<profile>/.fingerprint/`.
* **seed_ok(source)**: true only if (1) `git status --porcelain --untracked-files=no` shows no change to a tracked file, **and** (2) every tracked file's modification time is not later than `outputs_time`. Otherwise the seed is **refused** (no clone, the worktree is what plain creation makes).
* **after_clone(dest, record)**, run after the destination's tracked files are written and before cargo runs: for every tracked regular file of the destination, if its bytes equal the **record's** hash for that path (not the live source file), set its modification time to the record's; **otherwise** (differs, absent from the record, or a symlink or irregular file) set its modification time to **now**. Only times change; no file's bytes are ever written.
* Order: worktree add (or the edit write), `after_clone`, `clonefile` of `target/`, cargo.
* The seed's `target/` must be Git-ignored in the destination (`git check-ignore -q target`); the harness checks `git status` instead (L9).

### 0.7 Measurements

* **Space**: free-space delta of the image volume (`statvfs`, after `sync`, read until two consecutive readings agree, as in gate-1b) before and after each stage. The **64 MiB floor** applies to every saving claim: a saving is claimable only if the gap (cold minus seeded) is at least 64 MiB, so a cold variant under 67.4 MiB cannot carry a "5 percent" claim and the line is then **not met**. Tracked-file bytes of the worktree add are recorded separately and are not part of the stage cost; the clone and the carry are part of a seeded tree's cost. Allocated bytes by directory (hard links once) are the second measure for cold trees only; the free-space delta is the ground truth for clones.
* **Units**: every build command runs with `--message-format=json`; each `compiler-artifact` is classed **registry**, **path** (workspace) or **git** by its `package_id` and **fresh** or **rebuilt** by its `fresh` flag; `build-script-executed` messages are counted. A unit seen by two commands counts once and is rebuilt if either command rebuilt it. The **rebuilt set** of a tree is the sorted list of its rebuilt path-unit keys (package, target, kind, test).
* **Time**: wall and CPU seconds (user plus system of the process tree, `wait4` rusage) per command. Only CPU seconds are judged.
* **Correctness** (L6): for S3: exit code, `test result:` counts (passed, failed, ignored) summed over the test binaries, and a hash of the sorted list of failed test names; for every final non-test binary of a path unit: run `--version` (20 s limit, stdin closed, scratch working directory in the image, same sandbox), record exit code and output hash; for a library-only repository (R8) the S3 results are the behaviour check. All compared with the **cold tree of the same variant in the same pair**.
* **Dependents set** (for variants I and R, where no plain reference S4 exists): `cargo metadata --offline --locked` once per repository gives the closure of workspace crates that depend on the edited crate (normal, build and dev edges).
* **Harness guard**: records contain no path of the image or of the owner's home (the writer refuses a record that does), no R8 name.

### 0.8 Hazard probes (D variant, in each pair, in each repository; each with a protected arm and a control arm; a seed is the pair's a-tree of variant D; a probe worktree is created with the leaf edit)

| Probe | Setup | Protected arm (algorithm A) | Control arm (no protection) | Judged |
|---|---|---|---|---|
| **H1** edited file keeps an **old time** | the new worktree has the leaf edit and **every file of the worktree set 40 days old** (as a checkout that preserved old times, or a restored backup) | after_clone bumps the edited file to now; clone; build | clone only, no carry (SPIKE-RUST's M1 probe) | protected arm: the edited package's unit **rebuilt** (stale code **detected and avoided**) |
| **H2** content differs, a naive carry would copy the time | the new worktree has the leaf edit (time now) | after_clone does not carry the edited file (its bytes differ from the record) and sets it to now; clone; build | **naive carry**: copy the source file's time to every file of the same path regardless of content (this is what carrying from the live source with no byte check would do); clone; build | protected arm: edited unit rebuilt |
| **H3a** seed not fresh, ordinary edit | in a throwaway clone of a's tree, a tracked file is edited after the build by an ordinary write (time now) | `seed_ok` returns **refused** | none (no build) | `seed_ok` refuses |
| **H3b** seed not fresh, edit with its **time restored to the old one** | as H3a but the file's modification time is set back to its pre-edit value | `seed_ok` returns **refused** (the tracked file differs from Git) | none | `seed_ok` refuses |

A control is **discriminating** if its build leaves the edited unit **fresh** (stale code). A probe whose control is not discriminating is reported as **void for that repository and pair** (it does not fail the adapter and it is not counted as a success). **Not probed, stated as a hole** [inferred]: an edit that is **committed** after the build with its time forged old; the record then equals the file and the carry would trust outputs built from the older content. Only a seed taken at the moment of the build (Tadpole does not wrap builds) closes it.

### 0.9 Predictions (not tests; wrong ones are reported as wrong)

* P1. P (ripgrep) and T show the SPIKE-RUST result again for an unedited tree in D: at most 1% of cold bytes, 0 workspace units rebuilt.
* P2. A leaf edit in P rebuilds only the `rg` units and costs under 25% of cold bytes in D; R8's leaf edit rebuilds only its library crate's units (and test targets) and saves at least half.
* P3. Core edits cost most of cold in P (the matcher crate is the root of the ripgrep workspace) and 60 to 70% in T (SPIKE-RUST: 62%).
* P4. I (no incremental) has a cold cost about 55 to 60% of D's in T [modeled from SPIKE-RUST's 44% `incremental` share], and the carry works the same.
* P5. R is as carry-friendly as D; release outputs are fewer files and the seeded unedited tree costs a few MiB.
* P6. Both H controls are discriminating (stale) and both protected arms avoid it, as in SPIKE-RUST's M1 probe.

### 0.10 Pass lines (fixed now)

Each line is judged per repository, per pair, per variant where it applies, on that pair's own numbers. "In both pairs" is required. C is the cold cost of the same variant, repository and pair: the free-space delta of S1 + S2 + S3 in the cold tree (tracked-file bytes excluded). X_t is the cost of tree t (u, l or c): clone plus carry plus S1 + S2 + S3.

| Line | Applies | Pass |
|---|---|---|
| **L1** unedited bytes | D, I, R | X_u at most **5%** of C **and** the gap at least **64 MiB** |
| **L2** unedited units | D, I, R | in u: **0** path units rebuilt, **0** registry (and git) units rebuilt, **0** build scripts executed (S1 and S2) |
| **L3** leaf-edit scope | D, I, R | in l: the edited package's unit is rebuilt; **0** registry units rebuilt; the rebuilt path-unit set **equals** the plain reference's `R_leaf` (D) or is **contained in** the dependents closure of the edited crate plus the crate itself (I, R) |
| **L4** leaf-edit bytes | D, I, R | X_l at most **50%** of C **and** the gap at least **64 MiB** |
| **L5** core-edit scope | D, I, R | in c: the edited package's unit is rebuilt; **0** registry units rebuilt; the rebuilt set equals `R_core` of the plain reference (D) or is contained in the dependents closure (I, R). **Bytes are reported, not judged.** |
| **L6** correctness | D, I, R | every seeded tree (u, l, c) has the same S3 results and the same final-binary `--version` results as the cold tree of the same variant, pair and repository |
| **L7** edit after build | D | S4 on u: the leaf unit is rebuilt, 0 registry units rebuilt, and the rebuilt set **equals** the plain reference's `R_leaf` |
| **L8** hazards | D | H1 and H2 protected arms: edited unit rebuilt, **100%** of the (repository, pair) cases whose control is discriminating; H3a and H3b: refused, **100%** |
| **L9** no harm | D | the seed's `target/` manifest (path, size, time of every entry) is **unchanged** after all clone arms and before the plain S4; rebuilding the seed afterwards rebuilds 0 units; in u, `git status --porcelain --ignored` shows only the ignored build directory, and in l and c only that and the edited file; `git diff` of u is empty |
| **L10** CPU time | D, I, R | u: S1 + S2 CPU seconds at most **10%** of the cold tree's S1 + S2; l: at most **60%** (c reported) |
| **L11** success | all | every cargo command of S1, S2, S4 and the seed exits 0 within its timeout under the network-denied sandbox; no network error |
| **L12** source removed | D | after `cargo clean` of the seed's worktree, a build of u, l and c rebuilds 0 units and exits 0 |

If a repository's cold tree for a variant fails (rc not 0), all lines of that repository-variant-pair fail and are marked "no data".

### 0.11 Go/no-go table (fixed) and what each outcome means for building an adapter

A repository-variant is **carry-GO** if every line that applies holds in both pairs. Void H-controls are handled as in section 0.8.

| Outcome | Meaning for a Rust build-output adapter |
|---|---|
| Any **L8** miss (a protected probe arm stays stale, or a refusal fails) in any repository or pair | **NO-GO** for the carry as written, whatever the bytes. The adapter would run stale code. The next step is a different rule or no Rust adapter; advice only (what to delete, where the bytes are). |
| Any **L6** or **L9** miss | **NO-GO** until explained: a seeded tree behaves differently from a clean build, or the mechanism harms the source. |
| D is carry-GO on **all three** repositories | **GO** for an opt-in, off-by-default Rust adapter built on algorithm A: next steps a design note, then a prototype behind the Tier B hook, an owner decision; claims limited to what the lines measured (profile D, these edit localities). |
| D is carry-GO on **two of three**, no L6, L8 or L9 miss, and each miss is traced to a named cause | **Conditional GO**: the adapter's key or `seed_ok` must name the cause (for example, a build script that reads untracked files, or a crate type) and refuse or advise; the third repository is the test case of the prototype. |
| D is carry-GO on at most one repository | **NO-GO** for an adapter; the single-repository result of SPIKE-RUST does not generalize; advice only. |
| **I** is carry-GO and its cold cost is at most **75%** of D's in both pairs of a repository | add to the adapter's advice: "in extra worktrees, `CARGO_INCREMENTAL=0` saves bytes; Tadpole does not set it" (the adapter never edits the user's environment); the seeded saving of I is reported next to D's. |
| **R** is carry-GO on all three | the adapter may include `--release` seeds (separate seed key); otherwise release seeds are refused and said to be unmeasured. |
| A line misses only by the floor (the gap is under 64 MiB because the cold build is small) | reported as **not claimable**, not as a mechanism failure. |

What the answer means for **other languages** (not measured here; the follow-up each would need): the guarded carry exists because a build tool judges freshness by file times. Any tool that does (Cargo; make; a C or C++ build; MSBuild incremental builds) has the same hole and would need the same record-and-bump rule and the same probes before an adapter. A tool that hashes content (Go's build cache, which already lives outside the worktree; Bazel; Gradle's input hashing) needs no carry and a different adapter ("measure and advise"). A pass here is evidence for the Rust adapter only; it is a design hint, not a result, for the others [inferred].

### 0.12 Not done, on purpose

No Windows or Linux; no `-Zbuild-std`; no concurrent builds; no crash or disk-full tests; no sccache run (see [rust-target.md](rust-target.md) M4); no `cargo clippy`, `check`, `doc`; no profile other than the repository's own debug and release; no repository's own binaries are run beyond `--version`; no product code, no design file edits (the owner decides after this evidence); [brief.md](../../brief.md) and [sources.md](../../sources.md) are not edited (the orchestrator records the order and the sources).

### 0.13 Reading rules for the results

The results section reports the lines in a table, per repository, per variant, per pair, with the raw numbers next to it. A miss is reported with its number. Exploratory observations (anything not in 0.10 or 0.8) are labelled **observation** and never change a verdict.

### 0.14 Addenda (dated, each written before the run it concerns and changing no line)

**Addendum 1 (2026-12-08), written after a dry run of the harness on a throwaway three-crate fixture with no dependencies (not data; not one of the three repositories) and before any build of a repository.** It changes no threshold, test or line; it fixes how three things are measured:

* **L2, "0 build scripts executed".** Cargo's `build-script-executed` message is also printed for a build script whose output is reused (the dry run showed 1 message in a fully fresh tree), so the message count cannot be judged. L2 is measured as: **no custom-build unit is rebuilt** and **every regular file under `target/<profile>/build/` is unchanged in path, size and modification time** across S1 and S2 of tree u. The message count is still recorded, for information. (Directory times there change on a fresh run and are ignored.)
* **L9, the source manifest.** As written: path, size and time of every entry of the seed's `target/` is compared before the first clone and again after all clone arms **and** after the hazard probes. A no-op verification build of the seed changes directory times by itself (dry run), so the manifest after that verification is recorded and not judged; what the verification must show is 0 rebuilt units.
* **Package names.** For a workspace package whose directory has the same name as the package, Cargo's `package_id` carries only the version; the harness takes the name from the directory then. No line depends on it beyond the "edited package" lookups.

Disclosure of an unintended download while building the harness: a scratch shell with `HOME` pointed at a scratch directory ran the `rustup` proxy (`rustc --print sysroot`) inside this repository, whose `rust-toolchain.toml` pins `1.97.1`; with no toolchain under that scratch `HOME`, rustup **downloaded** the toolchain (about 590 MiB) **into the scratch directory** and the experiment of that shell used it. The owner's `~/.rustup` and `~/.cargo` were not the target (its three toolchains are unchanged) and the scratch directory was deleted at once; nothing from it entered any measurement. The rule "nothing is installed" was broken by that one command and is recorded here, not hidden. The harness's own `find_toolchain` runs the proxy once with the real `HOME`, as in SPIKE-RUST.

**Addendum 2 (2026-12-08), written on the orchestrator's instruction from the design review of PR #270, after the real run had been started and killed by me less than a minute in (T pair 1, no stage finished, no record written, no number seen) and before it was restarted.** The restart is not a retry of a result: nothing had been measured. It adds a hazard, three probes and their lines, and extends L6; it changes no threshold of L1 to L12.

*The hazard.* A test or binary can read files through a path that is **baked in at compile time**: `env!("CARGO_MANIFEST_DIR")` joined to a relative path, `env!("OUT_DIR")`, or `env!("CARGO_BIN_EXE_<name>")` (Cargo sets the last to the **absolute path of the binary in the tree that compiled the test**). A seeded tree **reuses** compiled artifacts without rebuilding, so its tests may silently read the **source** tree's files or run the source tree's binary, and fail if the source is removed, although every source byte matches. Cargo's dependency information does not track `CARGO_MANIFEST_DIR` (an environment value the compiler is given is not a file dependency), so it will not force a rebuild. This repository does it: `crates/daemon/src/server/removal_tests.rs` reads `api/schema.json` through `CARGO_MANIFEST_DIR`; `crates/daemon/src/stub.rs` finds the golden files the same way; `crates/cli/tests/support/mod.rs` does too and runs `CARGO_BIN_EXE_treepool`; three conformance integration tests read trace files that way. A read-only scan before the restart found: ripgrep (P) has **no** `CARGO_MANIFEST_DIR` use, but its integration tests run the binary by `CARGO_BIN_EXE_rg`; the R8 library closure has **no** runtime path use (its `CARGO_MANIFEST_DIR` and `OUT_DIR` uses are in build scripts and in crates that the commands above do not build) [measured, read-only scans; counts only for R8].

*S3b, a new stage (variant D only; every tree a, u, l, c; not in the cost lines).* Tests that reach those paths. T: `cargo test -p treepool-daemon --no-fail-fast` and `cargo test -p treepool-cli --no-fail-fast` (600 s each). P and R8: none; for P the existing S3 (`cargo test --workspace`) already contains the integration tests that use `CARGO_BIN_EXE_rg`. S3b runs **after** the cost stage of the tree, so the cost lines L1 and L4 are unchanged.

*L6 is extended:* for variant D the S3b results (exit code and counts per command, hash of the failed-test names) of u, l and c must equal the cold tree a's, as S3's already must.

*New lines (variant D, per repository, per pair):*

| Line | Probe | Pass |
|---|---|---|
| **L13** source gone (probe a) | after u, l and c are built and measured, the seed worktree `a` is **renamed away** (to a name no test knows), then S3 and S3b are run in u, l and c, then `a` is renamed back | S3 and S3b results of each of u, l and c equal the cold tree a's results measured with `a` in place (the clean-build results); a missing file or binary the tests expected is a failure |
| **L14** destination-only data (probe b) | only for a repository with a runtime-read data file (T: `api/schema.json`, read by the daemon tests; P and R8: none, line **n/a**): the file's bytes are replaced (by `{}`) **only in u**, S3b is run in u, and the file is restored with its original bytes **and modification time**; the **reference** does the same change **only in the cold tree a** (after the seed checks, before the plain S4) and runs S3b there | u's S3b results equal the reference's (the seeded tree sees its own file, as a clean build does). **Void** if the reference's result does not differ from a's unchanged S3b (the change is then not observable by these tests) |
| **L15** inventory (probe c) | a read-only scan of each repository's tracked `.rs` files (T and P by crate; R8 counts and pseudonyms only) for `CARGO_MANIFEST_DIR`, `OUT_DIR`, `CARGO_BIN_EXE`, `env!(`, `option_env!(`, `include_str!`, `include_bytes!` and `include!(`, per pattern and per workspace package, with whether the package is in the built closure | **report only**, no pass or fail; it says which units can embed such paths. `include_str!` and `include_bytes!` of a file are tracked by rustc's dependency information (a changed file rebuilds the unit) and embed the content, not a path: listed, not a hazard by themselves [inferred] |

Any failure of L13, L14 or the extended L6 is a result, not a retune. By the go/no-go table of section 0.11 an **L6** miss is a NO-GO until explained; an L13 or L14 miss is treated the same way (a seeded tree that reads the source's files or runs the source's binary is not equivalent to a clean build). What each would mean: if L13 fails only for tests that use `CARGO_BIN_EXE` or `CARGO_MANIFEST_DIR`, the adapter's `seed_ok` would have to **refuse** (or the seeded tree must have those test units rebuilt: delete their fingerprints) whenever the seed's test units embed such a path; the scan of L15 is the list of what to refuse on [PROPOSED, not run].

## STOPPED BY THE OWNER 2026-12-08: no verdict, no pass line was evaluated; partial data only

The owner decided on 2026-12-08 (relayed by the orchestrator) that this run is not worth several hours of machine time now, and stopped it. **There is no verdict.** None of the pass lines L1 to L14 and none of the go/no-go table of section 0.11 was evaluated: the summarizer was never run, because no pair finished and no pair record was written (the harness writes a pair's record at the end of its image). The pre-registration above (section 0, addenda 1 and 2) stands as written and unchanged. Every number below is a **single stage reading of a single tree in a single image, from the run's log** [measured]; none is a result against a line.

### What exists in this PR

| Item | Where |
|---|---|
| Pre-registration, committed before any harness code or build | section 0 above (`725fb59`); addendum 1 (dry-run fixes, `74839bb`); addendum 2 (compile-time path hazard, `db829da`) |
| Harness | [`docs/spikes/rust-target-2/`](../../spikes/rust-target-2/) |
| Lockfile fetch and build-script listings of the three repositories | [`fetch-audit-T.json`](../data/README.md), [`fetch-audit-P.json`](../data/README.md), [`fetch-audit-R8.json`](../data/README.md) (R8 anonymized) |
| The stage readings that were measured before the stop | [`partial-T-pair1-stages.txt`](../data/README.md) |

### Findings that do not need the run

* **The fixture dry run reproduced the compile-time-path hazard** raised in the design review of PR #270 (addendum 2). On a throwaway three-crate workspace whose integration tests read a file through `env!("CARGO_MANIFEST_DIR")` and run `env!("CARGO_BIN_EXE_...")`: (a) with the seed worktree renamed away, the seeded **unedited** tree's tests failed (2 failed, exit 101) while the edited trees' tests, whose test units had been rebuilt, passed; (b) when the data file was changed only in the seeded tree, the seeded tree's test result did **not** change (it still read the seed's file), while a clean tree's result did [measured on the fixture, not on any of the three repositories; the fixture is not data]. The probes therefore discriminate: they can fail, and on the fixture they do. Whether the same happens in this repository (its daemon and cli tests read `api/schema.json`, the golden files and `CARGO_BIN_EXE_treepool` that way) and in ripgrep (its integration tests run `CARGO_BIN_EXE_rg`) **was not measured**. The read-only scan before the run found no runtime path use in R8's built closure [measured, read-only scan].
* **Build scripts** of the built closure of all three repositories were read before any build (T: 87 registry crates in the closure, 18 with a build script; P: 41 and 14; R8: 64 and 24, of which 11 are in the closure) and judged safe: every process spawn is a `rustc --version` or similar probe, a platform probe for another operating system (`freebsd-version`, `emcc`), or a local `cc` compile of bundled C (`libsqlite3-sys`, `pcre2-sys`); file writes go to `OUT_DIR`; none opens a network connection [read, not run]. ripgrep's own `build.rs` runs `git rev-parse`; R8's own build script prints linker arguments only; this repository has no build script of its own (the `build.rs` under `crates/conformance/tests/` is a test source file). R8's lockfile also pins 11 packages from one public GitHub git repository, which the one lockfile fetch contacted (disclosed in section 0.4); none of them is in the built closure.
* **The harness works end to end on the fixture** (self-test: sandbox, runner override, carry rule unit checks; dry run of both pair orders, all three variants and all probes). The runner override (`CARGO_TARGET_AARCH64_APPLE_DARWIN_RUNNER=/usr/bin/env`) stops a config-file runner from running, so nothing is codesigned [measured by the self-test on a fixture].

### The partial data: T, pair 1, variant D (debug, incremental on), one image, free-space delta of the volume, MiB [measured, one reading each]

Subject commit `53e0912`. The load wait ended after the full 10 minutes with the one-minute load average between 6.7 and 31 during the wait (6.7 at its end) and 7 to 26 afterwards; **wall seconds in the file are not claimed**, CPU seconds were kept in the pair record that was never written. The stage `cost` is S1 + S2 + S3 (plus clone and carry for a seeded tree), as in section 0.7.

| Tree | Worktree add | Clone + carry | S1 build | S2 test build | S3 test run | **Cost** | Share of the cold cost |
|---|---|---|---|---|---|---|---|
| a (cold, the seed) | 24.3 | | 472.6 | 1,589.2 | 282.3 | **2,344.1** | |
| u (seeded, no edit) | | 6.2 | 0.1 | 0.2 | 5.2 | **11.9** | 0.5% |
| l (seeded, leaf edit in `crates/demo/src/lib.rs`) | | 6.2 | 20.5 | 52.6 | 5.4 | **84.8** | 3.6% |

The S3b readings (daemon and cli tests, outside the cost): cold 0.1 and 201.9 MiB, u 0.1 and 0.0 MiB; l was not finished. **What is missing, so that nothing above can be read as a pass:** the units rebuilt or fresh per tree (not in the log), whether any test result equals the cold tree's (the counts were in the unwritten record), the core-edit tree c, variants I and R, the hazard probes H1 to H3, L13 and L14, the source-removed check, the plain S4 references, pair 2, and the repositories P and R8. The shares are arithmetic on one reading each [modeled]; they say that the two trees were cheap, **not** that they were correct, and the dry run above shows why correctness is the open question.

### Disclosures

* **Unintended toolchain download while building the harness** (also in addendum 1): a scratch shell with `HOME` pointed at a scratch directory ran the `rustup` proxy in this repository, whose `rust-toolchain.toml` pins `1.97.1`; with no toolchain under that scratch `HOME`, rustup downloaded the toolchain (about 590 MiB) into the scratch directory, and that shell's experiment used it. The owner's `~/.rustup` and `~/.cargo` were not the target (its three toolchains are unchanged) and the directory was deleted at once. The rule "nothing is installed" was broken by that one command.
* **Network use:** one lockfile fetch per repository (three), including the GitHub git packages for R8, and one `git clone --depth 1` of ripgrep from GitHub into a scratch directory; no build or test command ran with the network (all under a sandbox that denies it), and no fetch happened for the stopped run beyond those.
* **Process handling:** a first attempt to stop an early run used a broad `pkill` that the permission system refused; no process was killed by it. Both stops (the first run, killed under a minute in with no stage finished, and this owner stop) used the exact process ids of this work only.
* **Cleanup at the stop:** this work's processes were killed by pid; its one attached image was detached (`hdiutil info` shows no image of this work) and its directory removed; the private directory (the R8 map outside Git, the fetched cargo homes, the ripgrep clone, the metadata files, the logs and the fixture) was deleted. No original repository was modified. R8's name, path and commit appear nowhere in this PR [scanned before the PR].

<a id="how-to-resume-the-committed-harness-is-enough-nothing-here-is-retained"></a>

### How to resume with the restored harness

Everything private was deleted, so a resume starts from the fetch. From the repository root, with a private directory outside Git (`TPRT2_PRIVATE`, default `/private/tmp/tprt2-private`, chmod 700):

```sh
python3 -I docs/spikes/rust-target-2/selftest2.py                                   # sandbox, runner override, carry rule
git clone --depth 1 https://github.com/BurntSushi/ripgrep.git "$TPRT2_PRIVATE/rg-src" && git -C "$TPRT2_PRIVATE/rg-src" checkout 3e85c6c148fdce38a99ceeb9d2780dc7b03b4a4f   # the pinned commit may need a deeper clone
# R8: write $TPRT2_PRIVATE/r8-map.json (repo, commit, pkg, leaf_file, core_pkg, core_file, forbidden) from the owner's local checkout; see the harness README
export TPRT2_MAP="$TPRT2_PRIVATE/r8-map.json"
for L in T P R8; do python3 -I docs/spikes/rust-target-2/fetch2.py $L docs/gates/data/rust-target-2/fetch-audit-$L.json; python3 -I docs/spikes/rust-target-2/meta2.py $L; done
#   read $TPRT2_PRIVATE/scripts-<label>.txt for each repository, then: touch $TPRT2_PRIVATE/approved-<label>
for P in 1 2; do for L in T P R8; do python3 -I docs/spikes/rust-target-2/run2.py $L $P docs/gates/data/rust-target-2; done; done
python3 -I docs/spikes/rust-target-2/summarize2.py docs/gates/data/rust-target-2 > docs/gates/data/rust-target-2/summary.md
```

A resumed run is a **fresh run under the same pre-registration** (a pair is one image; there is no resume inside an image). Expect hours: the cold debug tree of this repository alone took 280 s wall under load, and each seeded tree runs the test commands again (about 4 minutes wall for the S3 of T under load 7 to 25). The pre-registered lines were fixed before any build and are not changed by this stop; the fixture hazard above is a reason to expect L13 and L14 to be at risk, not a result.
