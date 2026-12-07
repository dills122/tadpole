"""Summarize runs.jsonl (1.7b) into a Markdown table. Run: python3 -I summarize.py runs.jsonl"""
import json
import sys

MIB = 1024 * 1024
rows = [json.loads(l) for l in open(sys.argv[1]) if l.strip()]
print("| rep | order | arm | work grew disk (MiB) | remaining above baseline, free space (MiB) | remaining, physical (MiB) | returned (free) | files shared / candidates | skips | idle probe | load start, settled | line met |")
print("|---|---|---|---|---|---|---|---|---|---|---|---|")
for r in rows:
    t = r["reshare"]
    rf = r["returned_fraction_free"]
    print("| {rep} | {order} | {arm} | {g:.1f} | {rem:.1f} | {phys:.1f} | {ret} | {sh} | {sk} | {probe} | {ld} {ok} | {met} |".format(
        rep=r["rep"], order=r["order"], arm=r["arm"],
        g=r["work_growth_free_bytes"] / MIB,
        rem=r["remaining_above_baseline_free_bytes"] / MIB,
        phys=r["remaining_above_baseline_physical_bytes"] / MIB,
        ret="n/a" if rf is None else f"{rf*100:.1f}%",
        sh="n/a" if t is None else f"{t['shared_files']} / {t['candidates']}",
        sk="n/a" if t is None else ", ".join(f"{k} {v}" for k, v in sorted(t["skipped"].items())),
        probe="n/a" if r["idle_probe_before_reshare"] is None else ", ".join(f"{k} x{v}" for k, v in sorted(r["idle_probe_before_reshare"].items())),
        ld=r["load_1min_start"], ok="yes" if r["load_settled_below_4"] else "**no (noisy)**",
        met="yes" if r["reference_line_met"] else "no"))
