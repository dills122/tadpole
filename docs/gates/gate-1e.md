# Gate 1e: build-output advice measurements (P-1, C-1, G-1)

2026-12-08 · worker for BO-7 of [build-output-adapters.md](../design/build-output-adapters.md) (merged, #270), owner-approved 2026-12-08 ("approve as recommended") · parent: [gate-1d.md](gate-1d.md) (the method) · harnesses: `crates/conformance/tests/g1e_python.rs`, `g1e_cpp.rs`, `g1e_go.rs` (copies of [`g1d_space.rs`](../../crates/conformance/tests/g1d_space.rs), which is unchanged) · data: `data/g1e/`.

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
