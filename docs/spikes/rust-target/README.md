# SPIKE-RUST harness (throwaway)

> **Archived harness · 2026-12-17.** [Restore the spike scripts](../../archived/research-2026-12-17.md) in a disposable checkout before using the historical commands below.

Stdlib-only Python 3 for [`docs/gates/evidence/rust-target.md`](../../gates/evidence/rust-target.md). Run only in disposable images, never against live worktrees. Read the evidence file's section 0 (the pre-registered tests) first.

| File | What |
|---|---|
| `lib.py` | image, sandbox profile, per-process runner with CPU accounting, cargo JSON unit parsing, clonefile, manifests |
| `selftest.py` | proves the sandbox (denied home read, denied outside write, denied network) and the toolchain wiring on a 3-line crate |
| `fetch.py` | the single crates.io fetch into a small image, and a listing of every dependency build script to read before building |
| `run.py` | M0 to M3 for N pairs, one run, no retries; writes `pairN.json` and `units-pairN.json` |
| `summarize.py` | applies the fixed tests T1 to T8 to the pair files and writes `summary.md` |

```sh
python3 -I docs/spikes/rust-target/selftest.py
python3 -I docs/spikes/rust-target/fetch.py "$PWD" <commit> docs/gates/data/rust-target/fetch-audit.json   # prints the build-script list; read it
python3 -I docs/spikes/rust-target/run.py "$PWD" <commit> <fetch image mount> docs/gates/data/rust-target 2
python3 -I docs/spikes/rust-target/summarize.py docs/gates/data/rust-target
```

`TPRT_DRYRUN=1` skips the load wait and exists only for a dry run on a throwaway fixture.
