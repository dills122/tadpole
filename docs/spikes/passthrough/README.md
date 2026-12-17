# Passthrough parity harness (throwaway)

> **Archived harness · 2026-12-17.** [Restore the spike scripts](../../archived/research-2026-12-17.md) in a disposable checkout before using the historical commands below.

Written for [passthrough check 1](../../usability/passthrough-1.md). Runs one long list of Git commands twice, in twin repositories, once with plain Git (`/usr/bin/git` through a `PATH` without the shim) and once through the Tadpole shim first on `PATH`, and compares stdout bytes, stderr bytes, exit status, hook logs and repository state.

Run only on a disposable directory. It starts a `treepoold` in that directory, enrols disposable copies, starts and kills processes and sends signals. It never touches `PATH`, a profile, global Git config, launchd, the keychain or the network (the only remote is a local bare repository). Needs release binaries of `treepool`, `treepoold` and the shim (`cargo build --release -p treepool-cli -p treepool-daemon -p treepool-git-shim`), Python 3, macOS.

```sh
export PT_TARGET=/path/to/target/release            # holds treepool, treepoold, git (the shim)
export PT_SMALL_SRC=/path/to/a/small/repo PT_TP_SRC=/path/to/this/repo   # local repositories; they are only cloned
python3 docs/spikes/passthrough/run.py /private/tmp/pt1/run /private/tmp/pt1/out
python3 docs/spikes/passthrough/summarize.py /private/tmp/pt1/out
# A-versus-A control (arm B is also plain Git): PT_CONTROL=1 ... --only small-nr,tp-nr --skip-overhead
```

- `run.py ROOT OUT [--only ctx,ctx] [--skip-overhead]`: one instance per `ROOT` (a lock file refuses a second). Source repositories are `SRCS` at the top of the file; edit them for another machine.
- `summarize.py OUT`: per-family counts per state and the list of differing steps.
- Output: `results.json` (one record per command pair), `steps.tsv`, `env.json` (install output, overhead, argument limit, fail-closed probe), `diffs/` (both normalized outputs of every non-identical pair).
- Normalization is listed in the docstring of `normalize()` and in the report. Nothing else is rewritten.
