#!/usr/bin/env python3
"""G1 lines 3, 4 and 6: summarize space measurements.

Usage: python3 -I summarize_space.py <dir with line3.jsonl and line4.jsonl>

Reads the raw records written by `crates/conformance/tests/g1_space.rs` and
prints Markdown. Aggregates only: the records carry a repository number and a
class label, never a name or a path.

Rules applied (fixed before the run, backlog v2 section 3):
  line 3  clone-arm incremental cost <= 2 MiB on the tracked-only 160 MiB fixture
  line 4  >= 50% less incremental physical space than plain Git on each of
          >= 3 real repositories, AFTER THE S6 WORKLOAD (which includes builds).
          No build was run on any real repository, so line 4 is NOT EVALUATED;
          this script reports the tracked-file partial evidence only
  noise floor 64 MiB: a claim needs the plain-minus-clone gap to reach it;
          below it the number is shown and the claim "cannot be confirmed"
"""
import json
import os
import statistics
import sys
from collections import defaultdict

MIB = 1024 * 1024
FLOOR = 64 * MIB


def load(path):
    if not os.path.exists(path):
        return []
    return [json.loads(l) for l in open(path) if l.strip()]


def med(xs):
    return statistics.median(xs) if xs else None


def mib(x, nd=2):
    return "n/a" if x is None else f"{x / MIB:,.{nd}f}"


def pct(x):
    return "n/a" if x is None else f"{x * 100:,.1f}%"


def rng(xs, f):
    return "n/a" if not xs else f"[{f(min(xs))} to {f(max(xs))}]"


def line3(rows):
    print("## Line 3: one added worktree on the tracked-only 160 MiB fixture\n")
    if not rows:
        print("No records.\n")
        return
    pairs = sorted({r["pair"] for r in rows})
    print("| Pair | Order | Plain Git cost (MiB) | Clone arm cost (MiB) | Clone extents added (B) | Clone extents shared (MiB) | Clean status (plain / clone) | Decision (clone) | Load1 at start (plain / clone) |")
    print("|---|---|---|---|---|---|---|---|---|")
    plain, clone = {}, {}
    for p in pairs:
        a = next((r for r in rows if r["pair"] == p and r["arm"] == "plain"), None)
        b = next((r for r in rows if r["pair"] == p and r["arm"] == "clone"), None)
        if not a or not b:
            continue
        plain[p], clone[p] = a, b
        ld = lambda r: "n/a" if r.get("load1_before") is None else f"{r['load1_before']:.1f}"
        print(
            f"| {p} | {a['order']} | {mib(a['cost_bytes'])} | {mib(b['cost_bytes'])} | "
            f"{b['extent_added_bytes']} | {mib(b['extent_shared_bytes'])} | "
            f"{a['status_clean']} / {b['status_clean']} | {b['decision']['decided']} | {ld(a)} / {ld(b)} |"
        )
    pc = [r["cost_bytes"] for r in plain.values()]
    cc = [r["cost_bytes"] for r in clone.values()]
    print(f"\nPlain Git: median {mib(med(pc))} MiB {rng(pc, mib)}. Clone arm: median {mib(med(cc))} MiB {rng(cc, mib)}; limit 2 MiB.")
    ok = cc and max(cc) <= 2 * MIB
    print(f"\n**Line 3: {'PASS' if ok else ('MISS' if med(cc) is not None and med(cc) > 2 * MIB else 'PASS on the median, not on every pair')}** ({len(cc)} pairs; clone cost above 2 MiB in {sum(1 for c in cc if c > 2 * MIB)} of them).\n")
    print("The pass line (2 MiB) is below the 64 MiB noise floor, which applies to *claims of reclaimed or saved space*. This is a creation cost on a quiet fresh image read after two equal consecutive free-space readings. The extent oracle (exact, not a delta) is shown beside it: `Clone extents added` is the bytes of the new worktree's tracked files that are not shared with the main checkout.\n")


def sums(rec, stage):
    s = rec.get(stage)
    if not s:
        return None
    return s["cost_bytes"]


def line4(rows):
    print("## Line 4: NOT EVALUATED (the fixed S6 workload includes builds, none was run); tracked-file partial evidence only\n")
    print("The workload that was run: 10 worktrees, then a one-byte edit and restore in each. No build. The percentages below are for tracked files and do not establish line 4.\n")
    skipped = [r for r in rows if r.get("skipped")]
    runs = [r for r in rows if not r.get("skipped")]
    if skipped:
        by = defaultdict(list)
        for r in skipped:
            by[(r["label"], r.get("stage", "?"))].append(r)
        print("Skipped runs: " + "; ".join(f"{k[0]} at {k[1]} ({len(v)} runs)" for k, v in sorted(by.items())) + "\n")
    repos = sorted({r["label"] for r in runs}, key=lambda s: (len(s), s))
    if not repos:
        print("No usable records.\n")
        return
    verdicts = {}
    print("| Repo | Class | Tracked files | Tracked MiB | Worktrees | Pairs | Plain, after creation (MiB) | Clone, after creation (MiB) | Plain, after workload (MiB) | Clone, after workload (MiB) | Reduction after workload, median [range] | Gap vs 64 MiB floor | Tracked-only result (not line 4) |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|---|")
    detail = []
    for lab in repos:
        rs = [r for r in runs if r["label"] == lab]
        pairs = sorted({r["pair"] for r in rs})
        P = {r["pair"]: r for r in rs if r["arm"] == "plain"}
        C = {r["pair"]: r for r in rs if r["arm"] == "clone"}
        common = [p for p in pairs if p in P and p in C]
        if not common:
            continue
        pc = [sums(P[p], "after_create") for p in common]
        cc = [sums(C[p], "after_create") for p in common]
        pw = [sums(P[p], "after_revert") for p in common]
        cw = [sums(C[p], "after_revert") for p in common]
        red = [1 - c / p for p, c in zip(pw, cw) if p and p > 0]
        gaps = [p - c for p, c in zip(pw, cw)]
        above = all(abs(g) >= FLOOR for g in gaps)
        some_above = any(abs(g) >= FLOOR for g in gaps)
        m = med(red)
        if m is None:
            v = "NOT EVALUATED"
        elif not above:
            v = "cannot be confirmed (gap below the 64 MiB floor in " + f"{sum(1 for g in gaps if abs(g) < FLOOR)} of {len(gaps)} pairs)"
        elif m >= 0.5 and min(red) >= 0.5:
            v = "at least 50% (tracked files only)"
        elif m >= 0.5:
            v = "at least 50% on the median, below 50% in some pair (tracked files only)"
        else:
            v = "below 50% (tracked files only)"
        verdicts[lab] = v
        r0 = rs[0]
        print(
            f"| {lab} | {r0['class']} | {r0['tracked_files']:,} | {r0['tracked_bytes'] / MIB:,.1f} | {r0['worktrees']} | {len(common)} | "
            f"{mib(med(pc), 1)} | {mib(med(cc), 1)} | {mib(med(pw), 1)} | {mib(med(cw), 1)} | "
            f"{pct(m)} {rng(red, pct)} | {mib(med(gaps), 1)} MiB | **{v}** |"
        )
        detail.append((lab, common, P, C))
    passed = [k for k, v in verdicts.items() if v.startswith("at least 50%")]
    print(f"\nRepositories at 50% or more on tracked files with a gap above the floor: {len(passed)} ({', '.join(sorted(passed)) or 'none'}). Line 4 needs at least 3 repos after the S6 workload including builds: NOT EVALUATED.\n")

    print("### Per pair (MiB; negative reads as free space that rose)\n")
    print("| Repo | Pair | Order | Plain after creation | Clone after creation | Plain after edit | Clone after edit | Plain after revert | Clone after revert | Reduction after revert | Created (plain / clone) | Clean status after revert (plain / clone) | Load1 (plain / clone) |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|---|")
    for lab, common, P, C in detail:
        for p in common:
            a, b = P[p], C[p]
            r = None if not sums(a, "after_revert") else 1 - sums(b, "after_revert") / sums(a, "after_revert")
            ld = lambda x: "n/a" if x.get("load1_before") is None else f"{x['load1_before']:.1f}"
            print(
                f"| {lab} | {p} | {a['order']} | {mib(sums(a, 'after_create'), 1)} | {mib(sums(b, 'after_create'), 1)} | "
                f"{mib(sums(a, 'after_edit'), 1)} | {mib(sums(b, 'after_edit'), 1)} | "
                f"{mib(sums(a, 'after_revert'), 1)} | {mib(sums(b, 'after_revert'), 1)} | {pct(r)} | "
                f"{a['created']} / {b['created']} | {a['status_clean_after_revert']} / {b['status_clean_after_revert']} | {ld(a)} / {ld(b)} |"
            )

    print("\n### Extent accounting of the tracked files, after creation (source plus every worktree; MiB)\n")
    print("| Repo | Plain distinct | Clone distinct | Clone shared | Plain shared | Unmeasurable files (plain / clone) |")
    print("|---|---|---|---|---|---|")
    for lab, common, P, C in detail:
        g = lambda D, k: med([D[p]["after_create"]["extents"][k] for p in common if D[p]["after_create"].get("extents")])
        u = lambda D: med([D[p]["after_create"]["extents"]["unmeasurable_files"] for p in common if D[p]["after_create"].get("extents")])
        print(f"| {lab} | {mib(g(P, 'distinct_bytes'), 1)} | {mib(g(C, 'distinct_bytes'), 1)} | {mib(g(C, 'shared_bytes'), 1)} | {mib(g(P, 'shared_bytes'), 1)} | {u(P)} / {u(C)} |")

    print("\n## Line 6 (recorded, no pass line): peak, retained, byte-hours, per arm\n")
    print("Peak = most free space the image gave up at any 250 ms sample during creation and workload; retained = the cost after the workload; byte-hours = trapezoid integral of cost over the sampled window (MiB-hours). Medians over pairs.\n")
    print("| Repo | Arm | Peak (MiB) | Retained (MiB) | MiB-hours | Window (s) |")
    print("|---|---|---|---|---|---|")
    for lab, common, P, C in detail:
        for name, D in (("plain", P), ("clone", C)):
            pk = med([D[p]["peak_cost_bytes"] for p in common])
            rt = med([sums(D[p], "after_revert") for p in common])
            bh = med([D[p]["byte_hours"] for p in common])
            wl = med([D[p]["wall_s"] for p in common])
            print(f"| {lab} | {name} | {mib(pk, 1)} | {mib(rt, 1)} | {bh / MIB:,.3f} | {wl:,.0f} |")

    print("\n## Line 5 input: what the clone arm decided in these runs\n")
    print("| Repo | Requests (clone arm) | Created by the clone backend | Delegated to plain Git | Delegations by reason | Refused or failed |")
    print("|---|---|---|---|---|---|")
    for lab in repos:
        cs = [r for r in runs if r["label"] == lab and r["arm"] == "clone"]
        tot = sum(sum(r["decisions"].values()) for r in cs)
        created = sum(v for r in cs for k, v in r["decisions"].items() if k == "created")
        deleg = {}
        for r in cs:
            for k, v in r["decisions"].items():
                if k.startswith("delegated"):
                    deleg[k] = deleg.get(k, 0) + v
        bad = sum(v for r in cs for k, v in r["decisions"].items() if k.startswith(("refused", "failed")))
        print(f"| {lab} | {tot} | {created} | {sum(deleg.values())} | {', '.join(f'{k}: {v}' for k, v in sorted(deleg.items())) or 'none'} | {bad} |")


if __name__ == "__main__":
    d = sys.argv[1]
    line3(load(os.path.join(d, "line3.jsonl")))
    line4(load(os.path.join(d, "line4.jsonl")))
