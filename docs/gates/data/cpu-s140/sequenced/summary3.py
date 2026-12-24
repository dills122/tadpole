"""Medians and ranges over the rounds of one shape.

usage: summary3.py <workdir> <screen|all>
"""

import collections
import glob
import re
import json
import os
import statistics
import sys

M, shape = sys.argv[1], sys.argv[2]


def spread(values):
    got = [v for v in values if v is not None]
    if not got:
        return "-"
    return f"{statistics.median(got):g} ({min(got):g}-{max(got):g}, n={len(got)})"


for arm in ("base", "cand", "new"):
    runs = [json.load(open(p))
            for p in sorted(glob.glob(os.path.join(M, f"result-{shape}-*-{arm}.json")))]
    if not runs:
        continue
    print(f"== {arm} ({shape})")
    for phase in ("launch", "hidden", "reopen", "visible_idle", "visible_read", "total"):
        row = {}
        if phase != "total":
            for key in ("cpu_s", "peak_pct_1s", "peak_pct_5s"):
                row[key] = spread([r["phases"][phase][key] for r in runs])
        else:
            row["cpu_s"] = spread([round(sum(p["cpu_s"] for p in r["phases"].values()), 2)
                                   for r in runs])
        for key in ("look_thread_cpu_s", "scan_thread_cpu_s", "other_cpu_s", "last_done_s"):
            row[key] = spread([r["work"][phase].get(key) for r in runs])
        row["looks"] = spread([len(r["work"][phase]["looks"]) for r in runs])
        row["scans"] = spread([len(r["work"][phase]["scans"]) for r in runs])
        print(phase, json.dumps(row))
    for key in ("reopen_read", "visible_read"):
        row = {
            "first_reply_s": spread([r[key]["first_reply_all_s"] for r in runs]),
            "all_rows_ready_s": spread([r[key]["ready"]["all_rows_ready_s"] for r in runs]),
            "all_space_ready_s": spread([r[key]["ready"]["all_space_ready_s"] for r in runs]),
        }
        print(key, json.dumps(row))
    print("not idle, by reason, per run",
          [dict(collections.Counter(k for _, _, why in r["found_in_use"]
                                    for k in re.findall(r"(?:InUse|IdleUnknown)\(\w+", why)))
           for r in runs])
    print("contaminated phases per run", [r.get("contaminated", {}) for r in runs])
    for key, phase in (("reopen_read", "reopen"), ("visible_read", "visible_read")):
        clean = [r for r in runs if phase not in r.get("contaminated", {})]
        print(f"clean {phase} only: n={len(clean)}",
              json.dumps({k: spread([r["phases"][phase][k] for r in clean])
                          for k in ("cpu_s", "peak_pct_1s", "peak_pct_5s")}))
