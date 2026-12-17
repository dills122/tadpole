# SPIKE-RUST-2 harness (throwaway)

> **Archived harness · 2026-12-17.** [Restore the spike scripts](../../archived/research-2026-12-17.md) in a disposable checkout before using the historical commands below.

Stdlib-only Python 3 for [`docs/gates/evidence/rust-target-2.md`](../../gates/evidence/rust-target-2.md). Extends [`../rust-target/`](../rust-target/) (`lib.py` is imported from there). Run only in disposable images, never against live worktrees. Read section 0 of the evidence file (the pre-registered lines) first.

| File | What |
|---|---|
| `t2lib.py` | repository specs (R8 only from a private map outside Git), pseudonyms for R8's crate names, the guarded carry (`seed_record`, `seed_ok`, `after_clone`, `naive_carry`), unit and test parsing, a throwaway fixture for dry runs |
| `selftest2.py` | sandbox, the target-runner override (a config-file runner that would codesign must not run) and the carry rule's unit behaviour, on a fixture |
| `fetch2.py` | the single lockfile fetch for one repository, the private copy of its cargo home, and the listing of every dependency build script of the built closure, to read before any build |
| `run2.py` | one repository, one pair (one fresh image): variants D, I, R; trees a, u, l, c; S3b; S4; hazard probes H1-H3; compile-time path probes (source renamed away, destination-only data change, inventory scan); plain S4 reference; source-removed check |
| `summarize2.py` | applies the fixed lines L1 to L12 and the go/no-go table; writes `summary.json` and prints `summary.md` |

```sh
python3 -I docs/spikes/rust-target-2/selftest2.py
python3 -I docs/spikes/rust-target-2/fetch2.py <T|P|R8> docs/gates/data/rust-target-2/fetch-audit-<label>.json
#   read $TPRT2_PRIVATE/scripts-<label>.txt, then: touch $TPRT2_PRIVATE/approved-<label>
python3 -I docs/spikes/rust-target-2/run2.py <T|P|R8> <1|2> docs/gates/data/rust-target-2
python3 -I docs/spikes/rust-target-2/summarize2.py docs/gates/data/rust-target-2 > docs/gates/data/rust-target-2/summary.md
```

R8 needs `TPRT2_MAP` (a JSON file outside Git: `repo`, `commit`, `pkg`, `leaf_file`, `core_pkg`, `core_file`, `forbidden`). `TPRT_DRYRUN=1` skips the load wait and the approval gate and exists only for a dry run on the `FX` fixture (`run2.py FX 1 <out>`).
