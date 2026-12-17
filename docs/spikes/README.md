# Local feasibility experiments · 2026-12-05

> **Archived scripts · 2026-12-17.** The parity script and its bench helper remain here. [Restore the spike scripts](../archived/research-2026-12-17.md) in a disposable checkout before using the historical commands below.

Read the [original study](../study.md), [protocol](protocol.md), [source register](../sources.md) and [tables](results/tables.md). These scripts intentionally reset and remove their own temporary worktrees, run synthetic hooks and compile test programs. Never point them at real projects.

| Script | Records | Question |
|---|---|---|
| [bench](bench.py) | [Detached](results/README.md), [new branch](results/README.md) | Physical growth, status latency, seed retention |
| [parity](parity.py) | [15 cases × 3 tools](results/README.md) | Bytes, modes, links, hooks, ignored files, builds, concurrency, collisions |
| [mechanisms](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/spikes/mechanisms.py) | [12 observations](results/README.md) | Index refresh, restore, hard links, changed attributes |
| [selective](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/spikes/selective.py) | [Strict](results/README.md), [adjusted](results/README.md) | Can Git fill only the uncertain paths? |
| [divergence](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/spikes/divergence.py) | [4 strategies](results/README.md) | Five new branches differ from main by one large file |
| [real](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/spikes/real.py) | [3 cohorts](results/README.md) | Actual Go build with shared compiler cache |
| [cache](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/spikes/cache.py) | [5 requests](results/README.md) | Can an explicit artifact and input key avoid a stale binary? |

## Reproduction

macOS 26.6.2 (25G83) arm64, APFS Data volume, Apple Git 2.50.1 (Apple Git-155), Python 3.14.6, Go 1.27.2, Rust 1.99.0-nightly, Apple clang 21.0.0. Shallow clones [S17, S18] built in scratch and executed inside the sandbox. Go fetched x/sys v0.45.0 against go.sum. Cargo built offline. Fixture subprocesses have a temporary HOME and fresh environment with global and system Git config disabled.

Run from the restored `docs/` directory. This recipe substitutes pinned fetches for the original shallow clones. Cargo offline resolution requires cached registry metadata. Review source before building.

```sh
set -eu
export D=$(mktemp -d /private/tmp/cow-study.XXXXXX)
for n in 0 1; do
  case "$n" in
    0) repo=josharian/git-cow-worktree; rev=0f6852cebe494a29dd5fe28eb5077bdb8fda912c ;;
    1) repo=gabrielkoerich/git-cow; rev=123b4359d06eaafbf0e4ef004bcade895e93f5a0 ;;
  esac
  git init -q "$D/$n"
  git -C "$D/$n" fetch --depth 1 "https://github.com/$repo.git" "$rev"
  git -C "$D/$n" checkout -q -B main FETCH_HEAD
  test "$(git -C "$D/$n" rev-parse HEAD)" = "$rev"
done
(cd "$D/0" && export GOMODCACHE="$D/mod" GOCACHE="$D/cache" && go mod download && GOPROXY=off go build -o "$D/direct" .)
(cd "$D/1" && cargo build --locked --offline --release && cp target/release/git-cow "$D/seed")
python3 -B spikes/bench.py > "$D/bench.jsonl"
python3 -B spikes/bench.py branch > "$D/branch.jsonl"
for test in parity mechanisms selective divergence real cache; do
  python3 -B "spikes/$test.py" > "$D/$test.jsonl"
done
```

The optional `python3 -B spikes/selective.py strict` produced parity but failed its sharing assertion because even the payload had com.apple.provenance. The adjusted variant permits that name only and compares attribute names, not values. This exception is limited to the experiment. Save relevant records before removing just the new scratch directory. Run `python3 spikes/summarize.py` or `python3 spikes/diff.py` to inspect the originals after [restoring the raw records](results/README.md).

## Measurement boundaries

- SHAKE-256 deterministic dense payloads, fixed commit dates, one volume. Main and object database already exist. Commit IDs appear in records. Added branch trials after detached git-cow fell back to Git. Original detached records predate the optional route field.
- Large is 20 × 8 MiB. Small is 2,000 × 2 KiB allocated in 4 KiB blocks. Both also have .gitignore. Create five worktrees sequentially and keep all live. Each overwrites 32 bytes in 5% of payload files, replaces those same files via rename, then writes 32 MiB of fresh ignored output. Make and Go probes run actual builds.
- Mapped counts the union of 4 KiB device blocks for regular file contents under the output directory and Git worktree administration directory, excluding source blocks. Includes template and indexes. Uses F_LOG2PHYS_EXT [S28]. No offsets retained. Excludes directory and allocation metadata, shared refs/reflogs outside those roots, snapshots and allocation beyond EOF. Unsuitable for sparse or compressed data without more work. Go build excludes the shared compiler cache.
- Volume delta is start minus available bytes at each phase. It includes unrelated activity, metadata, delayed reclamation and any concurrent probes. Negative cleanup deltas are possible. Peak allocation and write amplification were not measured.
- Trial order rotates, OS caches remain warm and some smaller probes overlapped. First means no earlier target/seed in the cohort. Treat small timing differences as inconclusive. Compare volume deltas with mapped blocks for direction.
- Parallel probe is one burst of five distinct branches. No sustained race, crash, hostile repository, network filesystem or live GUI tests. The mixed prototype has per-path subprocess overhead and no general parser or production safety controls.
