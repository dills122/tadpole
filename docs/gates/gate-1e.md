# Gate 1e: build-output advice measurements (P-1, C-1, G-1)

2026-12-08 · worker for BO-7 of [build-output-adapters.md](../design/build-output-adapters.md) (merged, #270), owner-approved 2026-12-08 ("approve as recommended") · parent: [gate-1d.md](gate-1d.md) (the method) · harnesses: `crates/conformance/tests/g1e_python.rs` (archived in tag `archive/conformance-g1e-g1c-harnesses-2026-12-09`), `g1e_cpp.rs`, `g1e_go.rs` (copies of `g1d_space.rs` (archived in tag `archive/conformance-g1-latency-harnesses-2026-12-09`), which is unchanged) · data: `data/g1e/`.

Source IDs (B7, B10) are those of [build-output-sources.md](../design/build-output-sources.md).

Labels: **[measured]**, **[modeled]**, **[inferred]**, **[unverified]**. Repositories are labels only, the same labels as [gate-1d.md](gate-1d.md): `R14` (Python), `R13` (C++), `R3` (Go). Names are held by the owner outside Git.

## 0. Pre-registration (written and committed before any run)

Status of this section: **fixed before any run of BO-7.** Nothing below is changed after a result is seen. Anything the run adds goes in later sections, marked as after-the-fact.

### 0.1 The three lines, verbatim from [section 6.2](../design/build-output-adapters.md)

> **P-1.** R14's workload with `uv sync` (clone link mode, cache on the image's volume), 5 worktrees, 3 pairs, Gate 1d's method. Pass: per-worktree private bytes at most **15%** of pip's 114.8 MiB; otherwise **the advice is not shown**.

> **C-1.** R13-like build, 5 worktrees, ccache with its file-clone option on a same-volume cache, 3 pairs. Pass: build-directory private bytes at most **50%** of the plain build's; otherwise the advice says time only.

> **G-1.** 5 worktrees with and without `-trimpath`, one shared cache: cache growth with `-trimpath` at most **50%** of without; otherwise no advice.

### 0.2 How each line is made exact (choices fixed now; the three lines above are not touched)

**Common method (Gate 1d's).** A fresh isolated `hdiutil` APFS image per arm per pair; arm order alternates with the pair index; space is the **free-space delta of the image read until two readings agree** (the stage costs are deltas against the baseline taken after the seed cache copy and the source checkout). 5 worktrees, **3 pairs, one run, no retries**. The same stages as G1d: created, dependencies, build, edit and rebuild, revert and rebuild. A pair counts only if every command of both of its arms exited 0 and every worktree's tracked diff is empty after the revert; a pair that does not is reported as invalid, **not rerun**. A line is judged only if all 3 pairs are valid; otherwise it is reported **INVALID** with the numbers that exist. A 2-worktree plain-arm **preflight** per repository (as in G1d) may run first to check that the workload runs in the sandbox; it is not a measured run and writes no verdict.

**P-1.** Repository R14, the same one as G1d (identified again by its published file count and size, 320 files, 6.5 MiB; the private map of G1d no longer exists). Arms are G1d's two: plain Git (`git worktree add`) and the clone arm (`CloneArm`).
* Tool: the **already installed** `uv` 0.11.24 (Homebrew) at `/opt/homebrew/bin/uv`, run by absolute path; Python is the already installed 3.12.13 at `/opt/homebrew/opt/python@3.12/bin/python3.12`, passed explicitly; managed Python downloads are off. Nothing is installed.
* One networked step per image set, as in G1d: `uv sync --frozen --no-install-project --no-build` in a disposable clone, with the uv cache directory set to a seed directory outside Git. It downloads only packages pinned (with hashes) in the repository's `uv.lock`. `--no-build` forbids building a source distribution (so no build backend or `setup.py` runs, as G1d's `--only-binary` rule); `--no-install-project` leaves the repository's own package out (so no build backend runs), as G1d's workload did.
* Every image gets a real (`cp -R`) copy of the seed as its uv cache **on the image's volume, before the baseline reading**. Measured step per worktree: `uv sync --frozen --offline --no-install-project --no-build` with `UV_LINK_MODE=clone`, cache directory inside the image, a throwaway `HOME` and `TMPDIR` inside the image, `UV_NO_CONFIG=1`. Default dependency groups apply (what the lock export of G1d also covered [inferred, the G1d command is not recoverable]).
* Build step: byte-compilation of the worktree's tracked Python sources (modeled work, as in G1d, where Python has no build). Edit, rebuild, revert, rebuild as in G1d.
* **Judged quantity.** Per arm: dependency-step private bytes per worktree = (cost at the dependency stage − cost at the created stage) / 5, free-space deltas, median over the 3 pairs. The number judged is the **larger** of the two arms' medians.
* **Line.** At most 15% × 114.8 MiB = **17.22 MiB** per worktree. `PASS` if the judged number is at most 17.22 MiB; `FAIL` otherwise.
* Also reported (not judged): the last three stages' private bytes, the same quantity as G1d's "private bytes" column (115.8 MiB for pip); the extent accounting of the venv; whether `uv` linked or copied (read from the extent accounting, not assumed).
* What an outcome means. **PASS:** the advice text (BO-6) may say that `uv` with its cache on the same volume as the worktrees costs at most the measured MiB per worktree for R14's workload, against 114.8 MiB with pip; it is a statement about disk, applies to plain Git's arm equally, and is not credited to Tadpole's clone ([build-output-adapters.md](../design/build-output-adapters.md) section 4.2). **FAIL:** the advice about `uv` is **not shown**; P-NO (no venv clone) is unchanged either way.

**C-1.** Repository R13 (C++, CMake and Ninja, one target), the same one as G1d.
* Prerequisite, checked first and recorded: `ccache` installed at an absolute path (`/opt/homebrew/bin`, `/usr/local/bin`, `/opt/local/bin`, `~/.local/bin`, `/usr/bin`). **If it is not, C-1 is SKIPPED: nothing is installed, nothing is downloaded, no run is made, no verdict is given.** On 2026-12-08 at the start of this task `ccache` and `sccache` were not found at any of those places or on `PATH` [measured by listing; see section 3].
* If it had been present: ccache's file-clone option on, cache directory inside the image (same volume), the CMake compiler launcher set to the absolute path; the plain build is G1d's build without a launcher. Build-directory private bytes = free-space delta from the configure stage to the revert stage, per worktree, median of 3 pairs, compared **ccache arm against plain arm**; `PASS` at most 50%.
* What an outcome means. **PASS:** the C++ advice may name a disk saving. **FAIL:** the advice says time only. **SKIPPED (the case that applies if ccache is absent):** the line is **not measured**; the advice makes **no disk claim** and the line stays open until the owner installs ccache or says otherwise. A skip is not a pass and not a fail.

**G-1.** Repository R3 (Go, whole repository tracked, no cgo), the same one as G1d.
* Tool: the already installed Go 1.27.2 at `/opt/homebrew/bin/go`; `GOTOOLCHAIN=local`; module cache seeded as in G1d (one `go mod download` per image set, network on only there).
* **Arms are not clone versus plain.** Both arms create the worktrees with plain Git (`git worktree add`); the arms differ only by `GOFLAGS`: arm **without** = `-mod=readonly` (G1d's setting), arm **with** = `-mod=readonly -trimpath`. One `GOCACHE` per image, **empty at the baseline**, shared by the 5 worktrees. Pair order alternates.
* Build stage: `go build ./...` in each worktree, **one worktree at a time** (width 1, not G1d's 3), so that cache sharing does not depend on which builds happen to overlap. This is a deliberate difference from G1d; with concurrent builds a cache hit across worktrees can be missed because two builds start the same compile at once. Edit, revert and rebuild as in G1d (the same edit in every worktree).
* **Judged quantity.** `GOCACHE` growth = allocated bytes of the `GOCACHE` directory (`st_blocks`, hard links once) at the **end of the workload** (after the revert and rebuild; the same point at which G1d's 207.6 MiB was read) minus at the baseline; median over the 3 pairs per arm. The number judged is **median(with) / median(without)**. The growth after the first build is reported next to it, not judged. The free-space delta of the image is read as a cross-check.
* **Line.** `PASS` if the ratio is at most **0.50**; `FAIL` otherwise.
* What an outcome means. **PASS:** advice may say that `-trimpath` stops the shared build cache growing with the number of worktrees, with the measured ratio. **FAIL:** **no Go advice.** The result does not depend on Tadpole's clone.

### 0.3 Safety (exactly G1d's)

Disposable `hdiutil` APFS images; every command under `sandbox-exec` with **no outbound network** (except the single pinned-dependency fetch per repository, which has no write access outside the seed directory), **no file write outside the image**; `env_clear` and a short explicit environment; a throwaway `HOME`, `TMPDIR` and tool caches **inside the image**; no `sudo`; **no installs of any tool**; no tool may download itself or a toolchain (versions and interpreter paths are set explicitly, installed binaries by absolute path). Added for BO-7: file **reads** of the owner's real caches (`~/.cache`, `~/Library/Caches`, `~/go`, `~/.ccache`) are denied by the sandbox as well as unused. Build and setup scripts are read before they run: R14's runs none (`--no-build`, `--no-install-project`); R3's `go build` runs none (no cgo; the `go:generate` line is not run by a build). The owner's repositories are read with `git ls-tree` and copied with `git clone --local --no-hardlinks`; they are never built in or modified. Raw records carry R-labels, classes and aggregates only; no name, path or package name goes into a record, a log in Git or this document.

Load is not a factor in space numbers (uptime at the start: load averages 6.45, 4.66, 5.94 on 2026-12-08 16:46 America/Toronto, other sessions on the machine); nothing about time is claimed.

---

Everything below was written **after** the run. Section 0 was committed first (commit `docs(gates): pre-register BO-7 lines P-1, C-1, G-1 before any run`) and is unchanged.

## 1. Verdict

| Line | Fixed line | Measured | Verdict |
|---|---|---|---|
| **P-1** (Python, `uv sync`, R14) | at most 17.22 MiB per worktree (15% of pip's 114.8 MiB) | **2.03 MiB** per worktree for the dependency step (1.8% of pip's); 3.16 MiB for dependency, build and edit together | **PASS** |
| **C-1** (C++, ccache file-clone, R13) | build-directory private bytes at most 50% of the plain build's | not measured: `ccache` is not installed, nothing was installed | **SKIPPED** (no verdict) |
| **G-1** (Go, `-trimpath`, R3) | `GOCACHE` growth with `-trimpath` at most 50% of without | **67.4%** (138.5 MiB against 205.4 MiB) | **FAIL** |

In plain words:

* **P-1 passes by a wide margin.** With `uv` (its cache on the same volume as the worktrees, link mode clone) each extra worktree of R14 cost about **2 MiB** for its virtual environment, where pip cost 114.8 MiB. The advice "use `uv` rather than cloning a venv" **may be shown**, with the caveats of section 6. It is a statement about your disk, not about Tadpole: plain Git's worktrees get the same saving (the two arms are within 0.1 MiB of each other).
* **C-1 has no result.** The tool is not on this machine and the task forbids installing it. The C++ advice makes **no disk claim**; the line stays open until the owner installs `ccache` (or says otherwise), and then `g1e_cpp.rs`'s prerequisite check is the first thing to run.
* **G-1 fails.** `-trimpath` did cut the Go build cache's growth by about a third (205.4 to 138.5 MiB for 5 worktrees), but not by half, and the line is fixed. **No Go advice is shown.** The line is not changed to fit.

## 2. P-1: R14, `uv sync`, clone link mode, cache on the image's volume

[measured] 3 pairs, 5 worktrees, plain Git and the clone arm, all 6 arm runs valid (every command exit 0; tracked diff empty after the revert in 30 of 30 worktrees; no network in any measured run). Per worktree, MiB, free-space deltas of a fresh image per arm per pair; medians of 3 pairs. Full per-pair table: [`data/g1e/summary.md`](data/g1e/summary.md).

| Arm | Dependency step (`uv sync`) | Build (byte-compile) | Edit and revert | Private bytes, last three |
|---|---|---|---|---|
| plain Git | 2.03 | 1.01 | 0.0 | 3.05 |
| clone arm | 2.00 | 1.01 | 0.15 | 3.16 |
| pip, G1d [measured, [gate-1d.md](gate-1d.md)] | 114.8 | 1.0 | 0.0 | 115.8 |

**Judged number: 2.03 MiB** (the larger arm's median) against the fixed line of 17.22 MiB: **PASS**, at 1.8% of pip's figure. Pairs agree to within 0.06 MiB.

What the 2 MiB is [inferred from the record, not separately tested]: `uv` installed 62 packages into each worktree's `.venv` from its cache on the same volume (copy-on-write clones on APFS, so file bytes are shared with the cache); what each worktree pays is the directory entries, metadata and the few files `uv` writes itself.

Reading the extent accounting: the harness's allocated-byte sum for the venvs (527.6 MiB over the five worktrees) is **not** what the volume paid. It counts every cloned file's blocks again for each file that shares them, as the G1d note on R12 and R8 says for shared extents; the free-space delta (15.8 MiB for dependency, build and edit together over 5 worktrees) is the ground truth for the line, as in G1d.

What it means for the advice text (BO-6): the `uv` sentence may be shown, and may quote "about 2 MiB per worktree for the dependency step on one 62-package project [measured, R14, uv 0.11.24, macOS, cache on the same volume]" against pip's 114.8 MiB. It must not say Tadpole saved this (section 4.2 of the design: both arms use `uv`). P-NO is unchanged: no venv clone.

## 3. C-1: skipped, `ccache` is not installed

[measured] `ccache` and `sccache` were looked for at their absolute locations (`/opt/homebrew/bin`, `/usr/local/bin`, `/opt/local/bin`, `~/.local/bin`, `/usr/bin`), **not found** ([`data/g1e/c1.jsonl`](data/README.md), written by `record_g1e_cpp_prerequisite`, which searches only those five directories and not `PATH`). A manual listing before the run, **not recorded in `c1.jsonl`**, also found nothing through `PATH`, in the Homebrew Cellar, or in `/opt/local`, `/usr/local` and `~/.local` to depth 3. Per the task and section 0.2, nothing was installed and no run was made. R13's CMake and Ninja build was **not** run for C-1 (it is G1d's, unchanged).

`g1e_cpp.rs` therefore holds only the prerequisite check and its record, with two default tests. A measurement harness for a tool that cannot run here would be untested code, so none was written.

What it means: no number exists for the file-clone option. The design's text "ccache's clone option [unverified]" stays **unverified**. The C++ advice may say compile time can be saved with a compiler cache [documented, B10]; it may **not** claim a disk saving. Owner decision: install `ccache` (a package-manager install the task did not allow) so C-1 can run, or leave it open.

## 4. G-1: R3, `-trimpath` against none, one shared `GOCACHE`

[measured] 3 pairs, 5 worktrees created by plain Git in both arms, one empty `GOCACHE` per image shared by the five worktrees, `go build ./...` one worktree at a time, then the edit and revert stages. All 6 arm runs valid (30 of 30 diffs empty after the revert). `GOCACHE` growth, MiB, allocated bytes of the cache directory:

| Arm | After the first build (5 worktrees) | **End of workload (judged)** | Per worktree at the end | Free-space cost, created to end (cross-check) |
|---|---|---|---|---|
| without `-trimpath` | 202.6 | **205.4** | 41.1 | 207.6 |
| with `-trimpath` | 137.9 | **138.5** | 27.7 | 140.2 |
| ratio (with / without) | 0.681 | **0.674** | | 0.675 |

**Judged ratio 0.674 against the fixed line of 0.50: FAIL.** The three pairs give the same ratio (0.674, 0.674, 0.674), so this is not noise. The number without `-trimpath` reproduces G1d's (207.6 MiB at width 3 there; 205.4 here at width 1, 207.6 by free-space delta).

What it means for the advice: **no Go advice is shown.** `-trimpath` takes the worktree directory out of some compile keys, so part of the cache is shared across worktrees (about a third less growth here), but most of what these five worktrees add is still per worktree. Why the rest is not shared was **not investigated** [unverified]; a cause would be a guess (candidates: link steps, test-only or generated packages, a build that still sees the directory), and the owner's rule is to stop at the number. The line stays as fixed; one repository.

## 5. What ran

* Tools, all already installed, run by absolute path: `uv` 0.11.24 (Homebrew) at `/opt/homebrew/bin/uv`; Python 3.12.13 at `/opt/homebrew/opt/python@3.12/bin/python3.12`; Go 1.27.2 at `/opt/homebrew/bin/go` (`GOTOOLCHAIN=local`). Versions are in [`data/g1e/host.jsonl`](data/README.md).
* **One networked fetch per repository**, as in G1d ([`fetch.jsonl`](data/README.md)): R14 `uv sync --frozen --no-install-project --no-build` into a seed (106.6 MiB, 2,834 files: `uv`'s cache holds the wheels extracted); R3 `go mod download` (13.9 MiB). Each image got a real copy of its seed before the baseline, so the cache is on the image's volume and costs both arms the same; **the cache's own size is in neither per-worktree number** (for R14 it is a one-time 106.6 MiB per machine, not per worktree).
* **A preflight** (plain arm, 2 worktrees, once per repository: [`preflight.jsonl`](data/README.md)) ran first; both valid; nothing changed afterwards. Then **one measured run per line, 3 pairs, no retries.** Every record is kept.
* **Safety as pre-registered:** disposable `hdiutil` images, per-process `sandbox-exec` (no network after the fetch, no write outside the image), `env_clear`, throwaway `HOME`, `TMPDIR` and caches inside the image, no `sudo`, nothing installed, no tool allowed to fetch an interpreter (`UV_PYTHON_DOWNLOADS=never`, `--no-build`). The sandbox additionally denied **reads** of `~/.cache`, `~/Library/Caches`, `~/go`, `~/.ccache`, `~/.cargo`, `~/.npm`. R14 ran no project script (a lock-pinned, wheels-only sync; the repository's own package not installed). R3's `go build` ran no script. The lock of R14 has 88 entries: 87 from the public index and the project itself.
* Load was high (one-minute load average 10 to 36 at arm starts, other sessions on the machine). Space is not timing; nothing about time is claimed.
* Host, 2026-12-08: Apple M1 Max, macOS 26.6.2.

## 6. Caveats (read before using the verdicts)

1. **P-1's comparison is across two tools and two days.** pip's 114.8 MiB is G1d's figure for a virtual environment filled from a hash-checked lock export; the `uv` figure comes from `uv sync` of the same lock. The exact set of packages is the lock's, but G1d's export command is not recoverable, so the two sets could differ by the dependency groups [inferred: default groups on both]. The gap (114.8 against 2.0) is far too large for that to change the verdict.
2. **The saving needs the cache on the same volume as the worktrees and clone-capable (APFS).** A user's default `uv` cache is on the home volume, usually the worktrees' volume too [inferred]; if not, `uv` may copy every file [unverified, B7: one user report on GitHub, not uv documentation; not measured here]. This run models a same-volume cache by copying the seed into the image.
3. **The project itself was not installed** (no editable install, no build backend), as in G1d. An editable install adds a small per-worktree file and the hazard in section 4.2 of the design; not measured.
4. **One repository, one platform** (R14; R3; macOS arm64, APFS). Debug or release does not apply to either.
5. **G-1's width** is 1, not G1d's 3, on purpose (section 0.2). With concurrent builds the growth without `-trimpath` was 207.6 MiB in G1d and 205.4 here, so width made little difference without `-trimpath`; with `-trimpath` it was not tried.
6. **Edit stage:** the same file edit in every worktree, as in G1d; its effect on the Go cache is inside the judged end-of-workload number and small (205.4 against 202.6 MiB).
7. **C-1 has no data.** Everything about ccache in the design stays [unverified].

## 7. Data safety and hygiene

* R-labels only. The map from label to repository (names, paths, commands) was kept in a private directory outside Git, mode 600, **to be deleted at the end** with every command log and the seeds. G1d's own map no longer existed; the two repositories were identified again from the aggregates G1d published (file count, tracked size and the lockfile or module file), which matched exactly, and no name was written anywhere in the repository.
* Before the PR the whole diff and `docs/gates/data/g1e/` were searched for every directory name under the owner's repository folder and for the repositories' own identifiers: no hit. No package name, path or file content of an owner repository is in this document or its data.
* No original was modified (read-only listing, clone and size only).
* Frozen files, product code, `g1d_space.rs`, `scripts/ci-tiers.txt` and every file outside `crates/conformance/tests/g1e_*.rs`, `docs/gates/gate-1e.md` and `docs/gates/data/g1e/` are untouched. The three new test files are not listed in `scripts/ci-tiers.txt` (as `g1d_space.rs` is not); their default tests are cheap pure tests and their measurements are `#[ignore]`.

## 8. Reproduce


> **Archived harness (2026-12-09, owner decision, refactor tracker #454).** The harness files `g1e_python.rs`, `g1e_go.rs`, `g1e_cpp.rs` were removed from the working tree. To reproduce, restore them from tag `archive/conformance-g1e-g1c-harnesses-2026-12-09`: `git checkout archive/conformance-g1e-g1c-harnesses-2026-12-09 -- crates/conformance/tests/g1e_python.rs crates/conformance/tests/g1e_go.rs crates/conformance/tests/g1e_cpp.rs`. The raw data files are in tag `archive/docs-run-data-2026-12-09` (restore: see [data/README.md](data/README.md)).
```sh
# maps: tab separated, kept outside Git (columns documented in the harness header and read_map)
export TREEPOOL_G1E_PRIVATE=<dir outside Git> TREEPOOL_G1E_OUT=$PWD/docs/gates/data/g1e
TREEPOOL_G1E_REPOS=<python map> cargo test --release -p treepool-conformance --test g1e_python record_g1e_fetch -- --ignored --nocapture --test-threads=1
#   then record_g1e_preflight, then (3 pairs):
TREEPOOL_G1E_PAIRS=3 TREEPOOL_G1E_WIDTH=3 TREEPOOL_G1E_REPOS=<python map> cargo test --release -p treepool-conformance --test g1e_python record_g1e -- --ignored --exact --nocapture --test-threads=1
# Go: the same with --test g1e_go, TREEPOOL_G1E_WIDTH=1, TREEPOOL_G1E_REPOS=<go map>
cargo test --release -p treepool-conformance --test g1e_cpp record_g1e_cpp_prerequisite -- --ignored --nocapture
python3 -I docs/gates/data/g1e/summarize_g1e.py docs/gates/data/g1e > docs/gates/data/g1e/summary.md
```

Raw data: [`line1e.jsonl`](data/README.md) (12 arm records, R14 and R3), [`preflight.jsonl`](data/README.md), [`fetch.jsonl`](data/README.md), [`host.jsonl`](data/README.md), [`c1.jsonl`](data/README.md); generated tables: [`summary.md`](data/g1e/summary.md).
