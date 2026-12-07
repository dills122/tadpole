# E15 manual probes (worker-reported, not re-run by the harness)

Typed by hand on the same host before the harness was written, in disposable directories and a disposable 64 MiB image, all removed afterwards. Home and temp paths are replaced with `<home>` and `<tmp>`. They shaped the design; none of the numbers in the evidence file come from them except where it says so.

## Spotlight and image volumes (worker-reported)

An APFS sparse image attached with `-nobrowse` at a temp mount point:

```
$ mdutil -s <mount>
<mount>:
	Error: unknown indexing state.
```

The same image attached without `-nobrowse` at `/Volumes/probe` (Finder-visible):

```
$ mdutil -s /Volumes/probe
/System/Volumes/Data/Volumes/probe:
	Indexing disabled.
```

Still `Indexing disabled.` 20 s later. Turning indexing on needs `sudo mdutil -i on`, a charter hard stop, so it was not tried. `mdutil -a -s` on this host prints `Index is read-only.` for `/` and `/System/Volumes/Data` (see `host.json`).

## 20,000 small files in a home directory (worker-reported)

`ps -axo pid=,time=,ucomm=` before and after creating 20,000 one-line files in one directory (a shell loop, a few seconds): `fseventsd` +2.89 s CPU, `mds` +0.51 s, `mds_stores` +0.00 s, `corespotlightd` +0.00 s; no new `mdworker`. Run at machine load 20 (other workers). `mdls -name kMDItemFSName` on one of the files returned `(null)` more than three minutes later.

## `mdls` is not an indexing test (worker-reported)

Later, in a home directory with three sub-folders (`nomark/`, `mark/` holding an empty `.metadata_never_index`, and `mark.noindex/`), each given the same three files: five seconds after creation `mdls -name kMDItemFSName` answered `kMDItemFSName = "<name>"` for files in **all three**, including `mark.noindex/`. A global `mdfind "kMDItemFSName == 'e15zz*'"` listed the three files of `nomark/` and of `mark/` and none of `mark.noindex/`. That is why `record_e15_probe` uses a global `mdfind` and the `spotlight_probe` field in `runs.jsonl` (an `mdls` answer) is **not** evidence that a file was indexed. The earlier `(null)` for the 20,000-file test is unexplained: the files were later found by neither query in the 3 minutes watched, and Spotlight did list new files in the same place on later tries (probe table in the evidence file).

## Cost of one sampler call (worker-reported)

`/usr/bin/time -l ps -axo pid=,time=,ucomm=` on this host with 942 lines of output, machine load about 14: `0.02 real, 0.00 user, 0.01 sys` seconds. At one call per 200 ms that is up to about 5% of one core for the sampler, in the `ps` row of the harness list; the figure is one call, not a series.
