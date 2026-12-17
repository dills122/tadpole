# NB1 harness: the pnpm engine against a native install (throwaway)

> **Archived harness · 2026-12-17.** [Restore the spike scripts](../../archived/research-2026-12-17.md) in a disposable checkout before using the historical commands below.

Evidence and verdict: [`docs/gates/evidence/np1.md`](../../gates/evidence/np1.md). Raw records and tables: [`docs/gates/data/np1/`](../../gates/data/np1/). Design and the registered tests: [`docs/design/node-pnpm-engine.md`](../../design/node-pnpm-engine.md) section 5.

| File | What it is |
|---|---|
| [`np1.py`](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/spikes/node-pnpm/np1.py) | The run: per repository two disposable APFS images (native twin, engine), the checks, the N=5 saving, the read-back guard. `run [label ...] [--rerun]` and `selftest`. |
| [`detect.py`](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/spikes/node-pnpm/detect.py) | The detection matrix (design 2.1) and the lockfile and tree parsers, as pure functions. |
| [`selftest.py`](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/spikes/node-pnpm/selftest.py) | Offline self-test: detection rows, parsers, the sandbox denials, pnpm flag acceptance on a zero-dependency fixture. Run it before a run. |
| [`summarize.py`](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/docs/spikes/node-pnpm/summarize.py) | Turns `np1.jsonl` into tables and applies the go/no-go as registered (last record of a label wins). |

**Throwaway code, research only.** It creates and detaches APFS images under `/private/tmp`, runs package managers under `sandbox-exec` with the real home denied, and uses the network only for the one fetch per repository per image and the read-only `git fetch` of each pinned commit. Do not point it at private repositories. Read the source before running it.

## Tools (staged once, outside the home directory)

The harness runs node, npm, yarn and a pinned pnpm from `/private/tmp/np1-tools`, so that a sandbox that denies the real home does not stop them. Copy them there with a file copy (`cp -Rc`):

```
node/   a copy of one node installation (it carries npm)
yarn/   the yarn 1 classic package directory
pnpm/   a self-contained pnpm directory (the run used 12.21.0 from a pnpm tools directory, NOT from the pnpm store)
```

Never copy pnpm out of a pnpm store, and never run a pnpm that has not been given its store and cache by flags: `np1.py` reads `pnpm store path` and `pnpm config get cache-dir` back before every install and refuses a result outside the image.
