#!/usr/bin/env python3
"""Summarizes data/engine.jsonl, fetch.jsonl and lockfacts.jsonl (CORPUS-1).

    python3 -I summarize.py > data/summary.md

Offline. Prints Markdown: delegate rate by reason, parity results, the space
table, the per-repository table and the lockfile facts. Numbers are the raw
records' numbers; nothing is re-measured. The last record per id wins when a
repository was run twice.
"""
import json, os
from collections import Counter

HERE = os.path.dirname(os.path.abspath(__file__))
D = lambda n: os.path.join(HERE, "data", n)
MIB = 1024 * 1024


def read(name):
    p = D(name)
    if not os.path.exists(p):
        return []
    return [json.loads(l) for l in open(p) if l.strip()]


def mib(n):
    return "n/a" if n is None else f"{n / MIB:,.1f}"


def main():
    manifest = json.load(open(os.path.join(HERE, "manifest.json")))
    meta = {r["id"]: r for r in manifest["repos"]}
    full, partial = {}, {}
    for r in read("engine.jsonl"):
        (full if r["row"] == "full" else partial)[r["name"]] = r
    fetch = read("fetch.jsonl")
    failed = {f["id"]: f for f in fetch if f["outcome"] == "failed" and f["row"] == "full"}
    out = []
    p = out.append

    sel = [r for r in manifest["repos"] if r["status"] == "selected"]
    skipped = [r for r in manifest["repos"] if r["status"] == "skipped"]
    p("# Corpus census summary\n")
    p(f"Manifest: {len(sel)} selected ({sum(r['set']=='A' for r in sel)} owner-public, "
      f"{sum(r['set']=='B' for r in sel)} open source), {len(skipped)} skipped over the size limit. "
      f"Census records: {len(full)} full-clone rows, {len(partial)} blobless rows, {len(failed)} fetch failures.\n")

    # Delegate rate by reason (engine's first real request).
    p("## Delegate rate by reason (the real engine, first request on a full clone)\n")
    c = Counter()
    for r in full.values():
        e = r.get("engine") or {}
        if e.get("result") == "created":
            c["Eligible (created)"] += 1
        elif e.get("result") == "delegated":
            c[f"Delegate: {e.get('reason')}"] += 1
        elif e.get("result") == "refused":
            c["Refused"] += 1
        else:
            c[f"no engine record ({r.get('skipped') or r.get('stage') or '?'})"] += 1
    total = sum(c.values())
    p("| Outcome | Repos | Share |\n|---|---:|---:|")
    for k, v in sorted(c.items(), key=lambda kv: (-kv[1], kv[0])):
        p(f"| {k} | {v} | {100 * v / total:.0f}% |")
    p(f"| **Total** | {total} | |\n")
    for s in ("A", "B"):
        sub = [r for r in full.values() if r["set"] == s]
        if sub:
            el = sum(1 for r in sub if (r.get("engine") or {}).get("result") == "created")
            p(f"- Set {s}: {el} of {len(sub)} eligible.")
    agree = [r for r in full.values() if "engine_agrees_with_decide" in r]
    p(f"- Engine and the pure `decide` agree on {sum(1 for r in agree if r['engine_agrees_with_decide'])} of {len(agree)}.\n")

    # What blocked: facts.
    p("## Why repositories delegated\n")
    p("| Repository | Reason | Detail (from the facts) |\n|---|---|---|")
    for i, r in sorted(full.items()):
        e = r.get("engine") or {}
        if e.get("result") == "delegated":
            f = r.get("facts") or {}
            d = []
            if f.get("submodules"): d.append(f"{f['submodules']} gitlink(s): {', '.join(f.get('submodule_paths', [])[:3])}")
            if f.get("transforming_paths"): d.append(f"{f['transforming_paths']} path(s) transformed, e.g. {', '.join(f.get('transforming_sample', [])[:2])}")
            if f.get("config_transforms"): d.append("config: " + ",".join(f["config_transforms"]))
            if f.get("enabled_hooks"): d.append("hooks: " + ",".join(f["enabled_hooks"]))
            p(f"| {i} | {e.get('reason')} | {'; '.join(d) or r.get('decide', {}).get('detail', '')} |")
    p("")

    # Parity.
    p("## Parity against plain Git (3 worktrees compared with the oracle, main checkout, status clean in all 5)\n")
    par = [r for r in full.values() if "parity" in r]
    npass = sum(1 for r in par if r["parity"] == "pass")
    p(f"Compared: {len(par)} eligible repositories. Pass: {npass}. Mismatch: {len(par) - npass}.\n")
    for r in par:
        if r["parity"] != "pass":
            p(f"- **MISMATCH** {r['name']} at `{r['head']}`: see `engine.jsonl` (`parity_detail`).")
    skipped_runs = [r for r in full.values() if r.get("skipped")]
    for r in skipped_runs:
        p(f"- {r['name']}: not run ({r['skipped']})")
    p("")

    # Space.
    p("## Space: five added worktrees, clone arm vs plain Git (tracked files, isolated image)\n")
    p("Floor: a gap under 64 MiB is not claimed as a saving. `free` = image free-space delta; `extent` = E24 physical extent growth of tracked files.\n")
    p("| Repository | Tracked files | Tracked MiB | Plain free | Clone free | Plain extent | Clone extent | Gap (extent) | Above 64 MiB |\n|---|---:|---:|---:|---:|---:|---:|---:|---|")
    rows = []
    for i, r in sorted(full.items()):
        s = r.get("space")
        if not s:
            continue
        rows.append((i, r, s))
        p("| {i} | {f:,} | {tb} | {pf} | {cf} | {pe} | {ce} | {g} | {a} |".format(
            i=i, f=r["tracked"]["files"], tb=mib(r["tracked"]["bytes"]),
            pf=mib(s["plain"]["free_delta_bytes"]), cf=mib(s["clone"]["free_delta_bytes"]),
            pe=mib(s["plain"]["added_extent_bytes"]), ce=mib(s["clone"]["added_extent_bytes"]),
            g=mib(s["gap_extent_bytes"]), a="yes" if s["gap_extent_above_floor"] else "no"))
    above = [x for x in rows if x[2]["gap_extent_above_floor"]]
    p(f"\n{len(rows)} repositories measured; {len(above)} have an extent gap of at least 64 MiB; "
      f"{len(rows) - len(above)} are below the floor and no saving is claimed for them.\n")

    # Tracked oddities.
    p("## Tracked content that matters to worktrees\n")
    p("| Repository | node_modules paths tracked | Build-output files tracked | Heavy dirs in root .gitignore | Largest file MiB |\n|---|---:|---|---|---:|")
    for i, r in sorted(full.items()):
        t = r["tracked"]
        p(f"| {i} | {t['node_modules_files']} | {json.dumps(t['build_dir_files']) if t['build_dir_files'] else ''} | {', '.join(t['gitignore_heavy_dirs'])} | {mib(t['largest_file_bytes'])} |")
    p("")

    # Partial rows.
    if partial:
        p("## Blobless (partial) clone rows\n")
        p("| Repository | decide | Engine |\n|---|---|---|")
        for i, r in sorted(partial.items()):
            p(f"| {i} | {r.get('decide', {}).get('reason', r.get('decide', {}).get('result'))} | {json.dumps(r.get('engine'))} |")
        p("")

    # Lockfacts.
    lf = {}
    for r in read("lockfacts.jsonl"):
        lf[r["id"]] = r
    if lf:
        p("## Lockfile facts for the node-deps spike (root lockfile, read-only)\n")
        p("| Repository | Lockfile | Version | Packages | Install-script / requires-build | Non-registry | Platform-constrained |\n|---|---|---|---:|---:|---:|---:|")
        for i, r in sorted(lf.items()):
            roots = [x for x in r["lockfiles"] if "/" not in x["path"]]
            for x in roots or []:
                pk = x.get("packages") if x.get("packages") is not None else x.get("entries")
                ins = x.get("has_install_script", x.get("requires_build"))
                nr = x.get("non_registry_resolved", x.get("tarball_or_git_resolutions", x.get("git_or_patch_resolutions")))
                pc = x.get("platform_constrained", x.get("platform_conditions"))
                ver = x.get("lockfileVersion") or x.get("flavor") or ""
                p(f"| {i} | {x['kind']} | {ver} | {pk if pk is not None else ''} | {ins if ins is not None else ''} | {nr if nr is not None else ''} | {pc if pc is not None else ''} |")
            if not roots:
                p(f"| {i} | none at root ({r['lockfiles_total']} nested) | | | | | |")
        p("")
    print("\n".join(out))


if __name__ == "__main__":
    main()
