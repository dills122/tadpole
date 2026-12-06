#!/usr/bin/env python3
"""Summarize the bench-*-views.jsonl files into the tables of e24.md.

Usage: python3 -I summarize.py bench-10-views.jsonl [bench-25-views.jsonl ...]
Reads only the JSON lines; prints markdown. No numbers are invented: a missing
value prints as 'n/a'.
"""
import json
import statistics
import sys


def med(xs):
    return statistics.median(xs) if xs else float("nan")


def rng(xs, fmt="{:.0f}"):
    if not xs:
        return "n/a"
    return f"{fmt.format(med(xs))} [{fmt.format(min(xs))}-{fmt.format(max(xs))}]"


for path in sys.argv[1:]:
    rows = [json.loads(l) for l in open(path) if l.strip()]
    setup = next(r for r in rows if r["kind"] == "setup")
    arms = [r for r in rows if r["kind"] == "arm"]
    pair = [r for r in rows if r["kind"] == "pairwise"]
    print(f"\n### {setup['views']} views, {setup['files_per_tree']} files per tree, {setup['owners']} owners ({setup['profile']} build)\n")
    print("| rep | settled <4 | load at settle | max load during rep | scan normal (ms) | scan background (ms) | fg alone (ms/pass) | fg during normal | slowdown normal | fg during bg | slowdown bg | RSS growth normal (MiB) | RSS growth bg (MiB) |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|---|")
    ratios = {"scan_normal": [], "scan_background": []}
    scans = {"scan_normal": [], "scan_background": []}
    rss = {"scan_normal": [], "scan_background": []}
    for rep in sorted({r["rep"] for r in arms}):
        by = {r["arm"]: r for r in arms if r["rep"] == rep}
        a = by["alone"]
        n, b = by["scan_normal"], by["scan_background"]
        sn = n["fg_median_ms"] / a["fg_median_ms"]
        sb = b["fg_median_ms"] / a["fg_median_ms"]
        ratios["scan_normal"].append(sn)
        ratios["scan_background"].append(sb)
        scans["scan_normal"].append(n["scan_wall_ms"])
        scans["scan_background"].append(b["scan_wall_ms"])
        rss["scan_normal"].append(n["rss_growth_bytes"] / 2**20)
        rss["scan_background"].append(b["rss_growth_bytes"] / 2**20)
        mx = max(max(x["load1_before_arm"], x["load1_after_arm"]) for x in by.values())
        print(
            f"| {rep} | {'yes' if a['settled_below_4'] else 'NO (noisy)'} | {a['load1_at_settle']:.1f} | {mx:.1f}{' (drifted)' if mx > 6 else ''} | "
            f"{n['scan_wall_ms']:.0f} | {b['scan_wall_ms']:.0f} | {a['fg_median_ms']:.1f} | "
            f"{n['fg_median_ms']:.1f} (n={n['fg_passes']}) | {sn:.2f}x | {b['fg_median_ms']:.1f} (n={b['fg_passes']}) | {sb:.2f}x | "
            f"{n['rss_growth_bytes']/2**20:.1f} | {b['rss_growth_bytes']/2**20:.1f} |"
        )
    print()
    print(f"- scan wall, normal, median [min-max] ms: {rng(scans['scan_normal'])}")
    print(f"- scan wall, background priority, median [min-max] ms: {rng(scans['scan_background'])}")
    print(f"- foreground slowdown during scan (median pass during / median pass alone), normal: {rng(ratios['scan_normal'], '{:.2f}')}; background: {rng(ratios['scan_background'], '{:.2f}')}")
    print(f"- RSS growth during scan (MiB), normal: {rng(rss['scan_normal'], '{:.1f}')}; background: {rng(rss['scan_background'], '{:.1f}')}")
    s = next(r for r in arms if r["arm"] == "scan_normal")
    print(f"- work counters (scan_normal rep {s['rep']}): opens {s['opens']}, extent calls {s['extent_calls']}, classes {s['classes']}, signatures {s['signatures']}, segments {s['segments']}, ownersets {s['ownersets']}, external families {s['external_families']}, kernel-private-exceeds-inventory {s['kernel_private_exceeds_inventory']}, unmeasurable {s['unmeasurable']}")
    print(f"- queries on the finished inventory: owner_reports {rng([r['owner_reports_us'] for r in arms if 'owner_reports_us' in r])} us, report of 3 owners {rng([r['report3_us'] for r in arms if 'report3_us' in r])} us")
    for p in pair:
        print(f"- pairwise probe pattern (old accounting shape), once: {p['probes']} probes in {p['wall_ms']:.0f} ms (load at settle {p['load1_at_settle']:.1f}, settled below 4: {p['settled_below_4']})")
