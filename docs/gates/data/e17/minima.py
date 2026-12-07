#!/usr/bin/env python3
"""E17: per-pair medians and their minimum over pairs, from latency_cold.jsonl.

Arithmetic only. The minimum over pairs is the least disturbed pair [modeled]:
it is a bound on what a quiet machine gives, not an estimate of a typical run.
Run: python3 -I docs/gates/data/e17/minima.py docs/gates/data/e17/latency_cold.jsonl
"""
import json, statistics, sys, collections

rows = [json.loads(l) for l in open(sys.argv[1])]
cells = collections.defaultdict(dict)
for r in rows:
    key = (r["file_bytes"], r["files"], r["width"])
    cells[key][(r["arm"], r["temperature"], r["pair"])] = statistics.median(r["latency_ms"])
print("| Shape | Width | Plain warm | Plain cold | Clone warm | Clone cold | Clone/plain warm | Clone/plain cold |")
print("|---|---|---|---|---|---|---|---|")
for (b, f, w), c in sorted(cells.items(), reverse=True):
    m = {}
    for arm in ("plain", "clone"):
        for t in ("warm", "cold"):
            m[arm, t] = min(v for (a, tt, _), v in c.items() if a == arm and tt == t)
    shape = f"{f:,} × {b // 1024} KiB" if b < 1 << 20 else f"{f} × {b >> 20} MiB"
    print(f"| {shape} | {w} | {m['plain','warm']:.0f} | {m['plain','cold']:.0f} | {m['clone','warm']:.0f} | {m['clone','cold']:.0f} | {m['clone','warm']/m['plain','warm']:.2f} | {m['clone','cold']/m['plain','cold']:.2f} |")
