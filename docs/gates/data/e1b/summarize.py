"""Per-pair summary of latency.jsonl: python3 -I summarize.py latency.jsonl

Prints, for each (set, files), each pair's plain and clone medians, the clone
over plain ratio, whether Gate 1 line 2 (max(1.5 x plain, plain + 250 ms)) is
met, the 1-minute load before each arm, and whether the pair settled.
"""
import collections
import json
import statistics as st
import sys

pairs = collections.defaultdict(dict)
for line in open(sys.argv[1]):
    r = json.loads(line)
    pairs[(r["set"], r["files"], r["pair"])][r["arm"]] = r

sets = collections.OrderedDict()
for (s, files, p), arms in sorted(pairs.items()):
    if "plain" not in arms or "clone" not in arms:
        continue
    pm = st.median(arms["plain"]["latency_ms"])
    cm = st.median(arms["clone"]["latency_ms"])
    limit = max(1.5 * pm, pm + 250)
    sets.setdefault((s, files), []).append(
        (
            p,
            pm,
            cm,
            cm / pm,
            cm <= limit,
            arms["plain"]["load1_before_arm"],
            arms["clone"]["load1_before_arm"],
            arms["clone"]["noisy"],
            arms["clone"].get("lock_wait_s"),
        )
    )

for key, rows in sets.items():
    print(key)
    for x in rows:
        print(
            "  pair %d plain %.0f clone %.0f ratio %.2f meets=%s "
            "load(plain/clone arm)=%.1f/%.1f noisy=%s lockwait=%s" % x
        )
    print(
        "  median clone %.0f plain %.0f ratio-median %.2f"
        % (
            st.median([x[2] for x in rows]),
            st.median([x[1] for x in rows]),
            st.median([x[3] for x in rows]),
        )
    )
