#!/usr/bin/env python3
"""G1d: line 4 on non-Node repositories after the S6-shaped workload. Summarize raw records.

Usage: python3 -I summarize_g1d.py <dir containing line4d.jsonl>

Reads the records written by `crates/conformance/tests/g1d_space.rs` and prints
Markdown. Aggregates only: the records carry a repository number and a class
label, never a name, a path or a command.

Rule applied (the Gate 1 line, unchanged; G1d only changes which repositories
are measured):
  line 4  >= 50% less incremental physical space than plain Git on each of
          >= 3 real repositories AFTER THE S6 WORKLOAD (builds and rebuilds in
          every worktree), with the 64 MiB noise floor on the plain-minus-clone
          gap. The stage "reverted" (edit, rebuild, revert, rebuild) is the end
          of the workload and is the pass-line reading.
Percentages are modeled from measured byte counts; byte counts are measured
(free-space delta of the image, extent accounting).
"""
import json
import os
import statistics
import sys
from collections import defaultdict

MIB = 1024 * 1024
FLOOR = 64 * MIB
STAGES = ["created", "deps", "built", "edited", "reverted"]


def load(path):
    if not os.path.exists(path):
        return []
    return [json.loads(l) for l in open(path) if l.strip()]


def med(xs):
    xs = [x for x in xs if x is not None]
    return statistics.median(xs) if xs else None


def mib(x, nd=1):
    return "n/a" if x is None else f"{x / MIB:,.{nd}f}"


def pct(x):
    return "n/a" if x is None else f"{x * 100:,.1f}%"


def red(plain, clone):
    return (1 - clone / plain) if plain and plain > 0 else None


def cost(rec, stage):
    s = (rec.get("stages") or {}).get(stage)
    return s["cost_bytes"] if isinstance(s, dict) else None


def pairs_of(rows):
    """{pair: {arm: record}} for valid, non-skipped records with both arms."""
    by = defaultdict(dict)
    for r in rows:
        if r.get("skipped") or not r.get("valid"):
            continue
        by[r["pair"]][r["arm"]] = r
    return {p: a for p, a in by.items() if "plain" in a and "clone" in a}


def detail(rec, stage, cat, key="alloc_bytes"):
    d = ((rec.get("detail") or {}).get(stage) or {})
    c = d.get(cat) or {}
    return c.get(key)


def extents(rec, cat, key):
    e = (((rec.get("detail") or {}).get("reverted") or {}).get("extents") or {}).get(cat) or {}
    return e.get(key)


def main(d):
    rows = load(os.path.join(d, "line4d.jsonl"))
    labels = sorted({r["label"] for r in rows}, key=lambda s: int("".join(c for c in s if c.isdigit()) or 0))
    print("# G1d: line 4 after the S6 build workload (generated)\n")
    out = {}
    for lab in labels:
        rr = [r for r in rows if r["label"] == lab]
        skipped = [r for r in rr if r.get("skipped")]
        invalid = [r for r in rr if not r.get("skipped") and not r.get("valid")]
        prs = pairs_of(rr)
        out[lab] = (rr, prs, skipped, invalid)

    # ---------------------------------------------------------------- verdict
    print("## Pass line (stage 'reverted' = after the S6 workload)\n")
    print("| Repo | Class | Worktrees | Pairs | Plain (MiB) | Clone (MiB) | Less than plain | Range | Gap (MiB) | At least 50% | Gap at least 64 MiB | Result |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|")
    passing = []
    for lab in labels:
        rr, prs, skipped, invalid = out[lab]
        if not prs:
            print(f"| {lab} | - | - | 0 | - | - | - | - | - | - | - | NOT RUN or invalid ({len(skipped)} skipped, {len(invalid)} invalid) |")
            continue
        cls = next(iter(prs.values()))["plain"]["lang"] + ": " + next(iter(prs.values()))["plain"]["class"]
        n = next(iter(prs.values()))["plain"]["worktrees"]
        P = [prs[p]["plain"] for p in sorted(prs)]
        C = [prs[p]["clone"] for p in sorted(prs)]
        pc = [cost(r, "reverted") for r in P]
        cc = [cost(r, "reverted") for r in C]
        reds = [red(a, b) for a, b in zip(pc, cc)]
        mp, mc = med(pc), med(cc)
        mr = red(mp, mc)
        gap = mp - mc
        ok50 = mr is not None and mr >= 0.5 and all(x is not None and x >= 0.5 for x in reds)
        okfl = gap >= FLOOR
        res = "PASS" if ok50 and okfl else ("MISS" if not ok50 else "cannot be claimed (below the floor)")
        if ok50 and okfl:
            passing.append(lab)
        print(f"| {lab} | {cls} | {n} | {len(prs)} | {mib(mp)} | {mib(mc)} | **{pct(mr)}** | [{pct(min(reds))} to {pct(max(reds))}] | {mib(gap)} | {'yes' if ok50 else 'no'} | {'yes' if okfl else 'no'} | **{res}** |")
    verdict = "PASS" if len(passing) >= 3 else "MISS"
    print(f"\nRepos at 50% or more with the gap above the floor: {len(passing)} ({', '.join(passing) or 'none'}). Line 4 needs at least 3: **{verdict}**.\n")

    # ------------------------------------------------------ per stage, per repo
    print("## Per stage (medians over valid pairs; free-space delta of the image, MiB)\n")
    print("| Repo | Stage | Plain | Clone | Less than plain | Gap | Gap at least 64 MiB |")
    print("|---|---|---|---|---|---|---|")
    for lab in labels:
        rr, prs, _, _ = out[lab]
        if not prs:
            continue
        for st in STAGES:
            pc = [cost(prs[p]["plain"], st) for p in sorted(prs)]
            cc = [cost(prs[p]["clone"], st) for p in sorted(prs)]
            if None in pc or None in cc:
                continue
            mp, mc = med(pc), med(cc)
            print(f"| {lab} | {st} | {mib(mp)} | {mib(mc)} | {pct(red(mp, mc))} | {mib(mp - mc)} | {'yes' if mp - mc >= FLOOR else 'no'} |")

    # ------------------------------------------------------- per worktree bytes
    print("\n## Bytes per worktree (plain arm, medians, MiB; from the free-space deltas)\n")
    print("| Repo | Class | Tracked files | Tracked MiB | Worktrees | Tracked + Git metadata per worktree | Dependencies per worktree | Build output per worktree | Edit, rebuild, revert, rebuild per worktree | Plain total | Clone total |")
    print("|---|---|---|---|---|---|---|---|---|---|---|")
    for lab in labels:
        rr, prs, _, _ = out[lab]
        if not prs:
            continue
        P = [prs[p]["plain"] for p in sorted(prs)]
        C = [prs[p]["clone"] for p in sorted(prs)]
        n = P[0]["worktrees"]
        g = lambda rs, a, b: med([(cost(r, b) - (cost(r, a) if a else 0)) / n for r in rs])
        print(f"| {lab} | {P[0]['class']} | {P[0]['tracked_files']:,} | {mib(P[0]['tracked_bytes'])} | {n} | {mib(g(P, None, 'created'))} | {mib(g(P, 'created', 'deps'))} | {mib(g(P, 'deps', 'built'))} | {mib(g(P, 'built', 'reverted'))} | {mib(med([cost(r, 'reverted') for r in P]))} | {mib(med([cost(r, 'reverted') for r in C]))} |")
    print("\nSame per worktree, clone arm:\n")
    print("| Repo | Tracked + Git metadata per worktree | Dependencies per worktree | Build output per worktree | Edit and rebuild per worktree |")
    print("|---|---|---|---|---|")
    for lab in labels:
        rr, prs, _, _ = out[lab]
        if not prs:
            continue
        C = [prs[p]["clone"] for p in sorted(prs)]
        n = C[0]["worktrees"]
        g = lambda rs, a, b: med([(cost(r, b) - (cost(r, a) if a else 0)) / n for r in rs])
        print(f"| {lab} | {mib(g(C, None, 'created'), 2)} | {mib(g(C, 'created', 'deps'))} | {mib(g(C, 'deps', 'built'))} | {mib(g(C, 'built', 'reverted'))} |")

    # ------------------------------------------------------------- breakdown
    print("\n## Where the bytes are, after the workload (clone arm unless said; MiB; extent accounting and allocated bytes)\n")
    print("| Repo | Arm | Tracked, distinct on disk | Dependencies (per worktree), distinct on disk | Build output, distinct on disk | Dependencies, shared between files | Output, shared | Git directory growth | Image scratch (HOME, TMPDIR) | Unmeasurable files (tracked / deps / output) |")
    print("|---|---|---|---|---|---|---|---|---|---|")
    for lab in labels:
        rr, prs, _, _ = out[lab]
        if not prs:
            continue
        for arm in ("plain", "clone"):
            R = [prs[p][arm] for p in sorted(prs)]
            gd = med([r["git_dir_alloc_at_end"] - r["git_dir_alloc_at_baseline"] for r in R])
            sc = med([(r["detail"]["reverted"]["scratch_alloc_bytes"]) for r in R])
            um = [med([extents(r, c, "unmeasurable_files") for r in R]) for c in ("tracked", "deps", "output")]
            print(f"| {lab} | {arm} | {mib(med([extents(r, 'tracked', 'distinct_bytes') for r in R]))} | {mib(med([extents(r, 'deps', 'distinct_bytes') for r in R]))} | {mib(med([extents(r, 'output', 'distinct_bytes') for r in R]))} | {mib(med([extents(r, 'deps', 'shared_bytes') for r in R]))} | {mib(med([extents(r, 'output', 'shared_bytes') for r in R]))} | {mib(gd, 2)} | {mib(sc, 2)} | {int(um[0] or 0)} / {int(um[1] or 0)} / {int(um[2] or 0)} |")
    print("\nThe tracked column includes the source checkout's tracked files (the same on both arms, in the baseline).\n")

    # ------------------------------------------- where the clone arm's bytes go
    print("## What the clone arm's total is made of, and what sharing would need to save (modeled)\n")
    print("From the free-space deltas only (the ground truth; allocated-byte sums overcount where files share extents, as in R8 and R12). The clone arm's total after the workload is split by workload step: creation (tracked residue and Git metadata), the dependency step, the build, and edit-rebuild-revert-rebuild. The last column is modeled: the share of the clone arm's dependency-plus-build bytes (the bytes that are private to each worktree on both arms) that would have to be shared, with nothing else changing, for the clone arm to reach 50% less than plain Git. Nothing was built to test it.\n")
    print("| Repo | Clone total | Creation | Dependency step | Build | Edit and revert | Dependency + build share of clone total | Share of dependency + build bytes that must be shared to reach 50% | Plain total |")
    print("|---|---|---|---|---|---|---|---|---|")
    for lab in labels:
        rr, prs, _, _ = out[lab]
        if not prs:
            continue
        P = [prs[p]["plain"] for p in sorted(prs)]
        C = [prs[p]["clone"] for p in sorted(prs)]
        cc = lambda st: med([cost(r, st) for r in C])
        ctot, ptot = cc("reverted"), med([cost(r, "reverted") for r in P])
        step = lambda a, b: med([cost(r, b) - cost(r, a) for r in C])
        dep, bld, edt = step("created", "deps"), step("deps", "built"), step("built", "reverted")
        priv = dep + bld
        need = ctot - 0.5 * ptot
        if need <= 0:
            needs = "0% (already at 50%)"
        elif need > priv:
            needs = "more than all of them"
        else:
            needs = pct(need / priv)
        print(f"| {lab} | {mib(ctot)} | {mib(cc('created'))} | {mib(dep)} | {mib(bld)} | {mib(edt)} | {pct(priv / ctot)} | {needs} | {mib(ptot)} |")

    # --------------------------------------------------------------- per pair
    print("\n## Per pair (MiB; free-space delta; pass-line stage 'reverted')\n")
    print("| Repo | Pair | Order | Plain created | Clone created | Plain deps | Clone deps | Plain built | Clone built | Plain reverted | Clone reverted | Less than plain | Network used (plain / clone) | Load1 (plain / clone) |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|")
    for lab in labels:
        rr, prs, _, _ = out[lab]
        for p in sorted(prs):
            a, b = prs[p]["plain"], prs[p]["clone"]
            f = lambda r, s: mib(cost(r, s))
            l1 = lambda r: "n/a" if r.get("load1_before") is None else f"{r['load1_before']:.1f}"
            print(f"| {lab} | {p} | {a['order']} | {f(a,'created')} | {f(b,'created')} | {f(a,'deps')} | {f(b,'deps')} | {f(a,'built')} | {f(b,'built')} | {f(a,'reverted')} | {f(b,'reverted')} | {pct(red(cost(a,'reverted'), cost(b,'reverted')))} | {a['network_used']} / {b['network_used']} | {l1(a)} / {l1(b)} |")


    print("\n## Shared package caches inside the image (same on both arms; MiB, medians)\n")
    print("The cache is copied into the image before the baseline reading, so what shows here is only its growth during the workload (extraction of packages, a build cache). The per worktree numbers above do not include the cache's starting size.\n")
    print("| Repo | Cache at baseline | Cache at end | Growth, plain | Growth, clone |")
    print("|---|---|---|---|---|")
    for lab in labels:
        rr, prs, _, _ = out[lab]
        if not prs:
            continue
        P = [prs[p]["plain"] for p in sorted(prs)]
        C = [prs[p]["clone"] for p in sorted(prs)]
        gr = lambda R: med([r["shared_cache_alloc_at_end"] - r["shared_cache_alloc_at_baseline"] for r in R])
        print(f"| {lab} | {mib(med([r['shared_cache_alloc_at_baseline'] for r in P]))} | {mib(med([r['shared_cache_alloc_at_end'] for r in P]))} | {mib(gr(P))} | {mib(gr(C))} |")

    # ------------------------------------------------------------- run health
    print("\n## Run health\n")
    print("| Repo | Records | Valid | Skipped | Invalid (a command failed) | Creations delegated | Worktrees clean after revert (tracked diff empty) |")
    print("|---|---|---|---|---|---|---|")
    for lab in labels:
        rr, prs, skipped, invalid = out[lab]
        valid = [r for r in rr if r.get("valid")]
        deleg = sum(v for r in valid for k, v in (r.get("decisions") or {}).items() if k.startswith("delegated"))
        clean = sum(r.get("diff_clean_after_revert", 0) for r in valid)
        tot = sum(r["worktrees"] for r in valid)
        print(f"| {lab} | {len(rr)} | {len(valid)} | {len(skipped)} | {len(invalid)} | {deleg} | {clean} of {tot} |")


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else ".")
