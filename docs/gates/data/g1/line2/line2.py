#!/usr/bin/env python3
"""G1 line 2: evaluate creation latency against the fixed pass line.

Usage: python3 -I line2.py latency_cold.jsonl [set-name]   (prints Markdown)

Line 2 (fixed 2026-12-06 [S87]): median time to first clean `git status` at
2,000 and at 20,000 files must be <= max(1.5 x plain Git median,
plain Git median + 250 ms). The brief's 1.2x is reported next to it.

Per cell the figure is the median of the cell's `latency_ms` values (width 1:
the sequential adds of the cell; width N: the N agents). The pair's figure for
an arm and temperature is that cell median. "Median" below is the median over
pairs of those figures. Every number is [measured] (a median of the committed
values) or [modeled] (a ratio or a limit computed from them). Noisy cells are
kept and counted; nothing is dropped.
"""
import json
import statistics
import sys
from collections import defaultdict


def limit(plain_ms):
    return max(1.5 * plain_ms, plain_ms + 250.0)


def med(xs):
    return statistics.median(xs) if xs else None


def fmt(x, nd=0):
    return "n/a" if x is None else f"{x:,.{nd}f}"


def rng(xs, nd=0):
    return "n/a" if not xs else f"[{min(xs):,.{nd}f} to {max(xs):,.{nd}f}]"


def main(path, only_set=None):
    rows = [json.loads(l) for l in open(path) if l.strip()]
    if only_set:
        rows = [r for r in rows if r.get("set") == only_set]
    # cells[(files, bytes, width)][(arm, temp)][pair] = record
    cells = defaultdict(lambda: defaultdict(dict))
    for r in rows:
        key = (r["files"], r["file_bytes"], r["width"])
        cells[key][(r["arm"], r["temperature"])][r["pair"]] = r

    out = []
    out.append("| Shape | Width | Temp | Plain median [range], ms | Clone median [range], ms | Limit (1.5x or +250 ms), ms | Clone / plain, median [range] | Line 2 on the medians | Pairs meeting line 2 | Pairs meeting 1.2x | Pairs | Noisy cells (plain+clone) |")
    out.append("|---|---|---|---|---|---|---|---|---|---|---|---|")
    verdicts = {}
    for key in sorted(cells):
        files, size, width = key
        for temp in ("warm", "cold"):
            P = cells[key].get(("plain", temp), {})
            C = cells[key].get(("clone", temp), {})
            pairs = sorted(set(P) & set(C))
            if not pairs:
                continue
            pm = {p: med(P[p]["latency_ms"]) for p in pairs}
            cm = {p: med(C[p]["latency_ms"]) for p in pairs}
            plain_med = med(list(pm.values()))
            clone_med = med(list(cm.values()))
            lim = limit(plain_med)
            ratios = [cm[p] / pm[p] for p in pairs]
            ok_pairs = sum(1 for p in pairs if cm[p] <= limit(pm[p]))
            ok12 = sum(1 for p in pairs if cm[p] <= 1.2 * pm[p])
            noisy = sum(1 for p in pairs if P[p].get("noisy")) + sum(1 for p in pairs if C[p].get("noisy"))
            verdict = "PASS" if clone_med <= lim else "MISS"
            verdicts[(files, size, width, temp)] = verdict
            shape = f"{files:,} x {size // 1024} KiB" if size < 1 << 20 else f"{files:,} x {size >> 20} MiB"
            out.append(
                f"| {shape} | {width} | {temp} | {fmt(plain_med)} {rng(list(pm.values()))} | "
                f"{fmt(clone_med)} {rng(list(cm.values()))} | {fmt(lim)} | "
                f"{fmt(med(ratios), 2)} {rng(ratios, 2)} | **{verdict}** | {ok_pairs} of {len(pairs)} | {ok12} of {len(pairs)} | {len(pairs)} | {noisy} |"
            )
    print("\n".join(out))

    print("\n**Per pair** (ms; load1 at the start of each cell in brackets; `noisy` marks a cell whose load did not settle below 4):\n")
    print("| Shape | Width | Temp | Pair | Order | Plain | Clone | Ratio | Line 2 | Load plain / clone | Noisy | Unclean or failed creations |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|")
    for key in sorted(cells):
        files, size, width = key
        for temp in ("warm", "cold"):
            P = cells[key].get(("plain", temp), {})
            C = cells[key].get(("clone", temp), {})
            for p in sorted(set(P) & set(C)):
                a, b = med(P[p]["latency_ms"]), med(C[p]["latency_ms"])
                bad = sum(1 for r in (P[p], C[p]) for c in r["clean"] if not c) + len(P[p].get("errors", [])) + len(C[p].get("errors", []))
                shape = f"{files:,} x {size // 1024} KiB" if size < 1 << 20 else f"{files:,} x {size >> 20} MiB"
                order = ",".join(x.split("-")[0][0] + x.split("-")[1][0] for x in C[p].get("order", []))
                ln = lambda r: "n/a" if r.get("load1_before_timing") is None else f"{r['load1_before_timing']:.1f}"
                noisy = ("P" if P[p].get("noisy") else "") + ("C" if C[p].get("noisy") else "")
                out_line = (
                    f"| {shape} | {width} | {temp} | {p} | {order} | {a:,.0f} | {b:,.0f} | {b / a:.2f} | "
                    f"{'meets' if b <= limit(a) else 'misses'} | {ln(P[p])} / {ln(C[p])} | {noisy or '-'} | {bad} |"
                )
                print(out_line)


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2] if len(sys.argv) > 2 else None)
