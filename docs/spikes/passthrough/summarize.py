#!/usr/bin/env python3
"""Summarise results.json from run.py: per-group counts per context and the list of differing steps.
usage: summarize.py OUT_DIR"""
import collections
import json
import sys
from pathlib import Path

out = Path(sys.argv[1])
rows = json.loads((out / "results.json").read_text())
ctxs = []
for r in rows:
    if r["ctx"] not in ctxs:
        ctxs.append(r["ctx"])
groups = []
for r in rows:
    if r["group"] not in groups:
        groups.append(r["group"])

print(f"step pairs (A vs B): {len(rows)}; contexts: {ctxs}")
print()
print("| group | " + " | ".join(ctxs) + " |")
print("|---|" + "---|" * len(ctxs))
for g in groups:
    cells = []
    for c in ctxs:
        rs = [r for r in rows if r["group"] == g and r["ctx"] == c]
        same = sum(1 for r in rs if r["same"])
        cells.append(f"{same}/{len(rs)}" if rs else "-")
    print(f"| {g} | " + " | ".join(cells) + " |")
tot = ["%d/%d" % (sum(1 for r in rows if r["same"] and r["ctx"] == c), sum(1 for r in rows if r["ctx"] == c)) for c in ctxs]
print("| **all** | " + " | ".join(tot) + " |")
print()
print("differing steps:")
for r in rows:
    if not r["same"]:
        print(f"- {r['ctx']}[{r['idx']}] {r['group']} / {r['name']} (rc A={r['rcA']} B={r['rcB']}; stdout {'=' if r['outEq'] else '!='}, stderr {'=' if r['errEq'] else '!='}, hook logs {'=' if r['hooksEq'] else '!='})")
print()
mk = collections.Counter(r["ctx"] for r in rows if r["markerInHookEnvB"])
print("steps whose hook environment carried TREEPOOL_GIT_SHIM_ACTIVE in arm B:", dict(mk), "| in arm A:", sum(1 for r in rows if r["markerInHookEnvA"]))
