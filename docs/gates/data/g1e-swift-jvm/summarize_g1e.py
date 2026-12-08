#!/usr/bin/env python3
"""Gate 1e: summarize the S-1 (Swift) and J-1 (JVM) raw records.

Usage: python3 -I summarize_g1e.py <data dir holding swift/s1.jsonl and jvm/j1.jsonl>

Reads the records written by `crates/conformance/tests/g1e_swift.rs` and
`g1e_jvm.rs` and prints Markdown. Aggregates only. The lines applied are the
ones pre-registered in docs/gates/gate-1e-swift-jvm.md before any run:

  S-1  advice worth showing if private bytes per worktree exceed 100 MiB;
       headline = clone arm, (free-space delta after edit and rebuild minus
       the delta after creation) / worktrees, median of the pairs.
  J-1  advice only if disk or time falls by at least 30% with the Gradle build
       cache on: median of the pair falls >= 30% AND at least 2 of 3 pairs
       individually >= 30%. Disk = free-space delta after edit and rebuild;
       time = sum of wall seconds of all 10 Gradle invocations.
"""
import json
import os
import statistics
import sys

MIB = 1024 * 1024
S1_LINE = 100 * MIB
J1_LINE = 0.30


def load(path):
    if not os.path.exists(path):
        return []
    with open(path) as f:
        return [json.loads(l) for l in f if l.strip()]


def mib(b):
    return "n/a" if b is None else f"{b / MIB:,.1f}"


def med(v):
    v = [x for x in v if x is not None]
    return statistics.median(v) if v else None


def s1(rows):
    out = ["## S-1: Swift (`swift build`, debug) per worktree\n"]
    runs = [r for r in rows if not r.get("preflight")]
    if not runs:
        return out + ["No records.\n"]
    out.append(
        "MiB. `Private` = (free-space delta after edit and rebuild − delta after "
        "creation) ÷ worktrees. `.build` = allocated bytes of the `.build` "
        "directories ÷ worktrees. `Shared growth` = growth of the throwaway home, "
        "temporary folder and the SwiftPM and module caches over the run, which "
        "all worktrees of an image share.\n"
    )
    out.append(
        "| Pair | Arm | Valid | Created (all) | Built (all) | Edited (all) | **Private / worktree** | `.build` / worktree | Shared growth | DerivedData | Xcode DD in home |"
    )
    out.append("|---|---|---|---|---|---|---|---|---|---|---|")
    by = {"plain": [], "clone": []}
    for r in sorted(runs, key=lambda r: (r["pair"], r["position_in_pair"])):
        if r.get("skipped"):
            out.append(f"| {r['pair']} | {r['arm']} | skipped ({r.get('stage')}) | | | | | | | | |")
            continue
        st = r["stages"]
        n = r["created_worktrees"] or 1
        c = st["created"]["cost_bytes"]
        b = st["built"]["cost_bytes"]
        e = (st["edited"] or {}).get("cost_bytes")
        priv = r.get("private_bytes_per_worktree")
        sw = (r.get("swift") or {}).get("edited") or {}
        bd = sw.get("build_dir_alloc_bytes")
        shared = None
        d = (r.get("detail") or {}).get("edited") or {}
        if d:
            shared = (d.get("scratch_alloc_bytes", 0) - r["scratch_alloc_at_baseline"]) + (
                d.get("shared_cache_alloc_bytes", 0) - r["shared_cache_alloc_at_baseline"]
            )
        dd = sw.get("derived_data_bytes")
        out.append(
            f"| {r['pair']} | {r['arm']} | {'yes' if r['valid'] else '**NO**'} | {mib(c)} | {mib(b)} | {mib(e)} | **{mib(priv)}** | {mib(bd / n if bd is not None else None)} | {mib(shared)} | {mib(dd)} | {sw.get('home_xcode_derived_data_exists')} |"
        )
        if r["valid"]:
            by[r["arm"]].append(
                dict(priv=priv, bd=bd / n if bd is not None else None, c=c / n, e=e, shared=shared, dd=dd)
            )
    out.append("")
    for arm in ("clone", "plain"):
        v = by[arm]
        out.append(
            f"* **{arm} arm**, {len(v)} valid pairs: private bytes per worktree, median **{mib(med([x['priv'] for x in v]))} MiB** "
            f"(range {mib(min([x['priv'] for x in v], default=None))} to {mib(max([x['priv'] for x in v], default=None))}); "
            f"`.build` per worktree, median {mib(med([x['bd'] for x in v]))} MiB; "
            f"cost per worktree right after creation (tracked files), median {mib(med([x['c'] for x in v]))} MiB; "
            f"shared growth, median {mib(med([x['shared'] for x in v]))} MiB."
        )
    head = med([x["priv"] for x in by["clone"]])
    bd = med([x["bd"] for x in by["clone"]])
    if head is not None:
        passes = head > S1_LINE
        out.append(
            f"\n**S-1 verdict (line: more than 100 MiB private per worktree, headline = clone arm): "
            f"{'PASS, advice is worth showing' if passes else 'FAIL, not worth showing on this package'}** "
            f"(headline {mib(head)} MiB; `.build` alone {mib(bd)} MiB"
            + (
                "; the two sides of the line AGREE)."
                if (bd is not None and (bd > S1_LINE) == passes)
                else "; the split puts `.build` on the OTHER side of the line)."
            )
        )
    return out


def j1(rows):
    out = ["\n## J-1: Gradle build cache off versus on, 5 worktrees\n"]
    runs = [r for r in rows if not r.get("preflight")]
    if not runs:
        return out + ["No records.\n"]
    out.append(
        "Disk = free-space delta of the image after edit and rebuild. Time = sum of wall seconds of the 10 Gradle invocations (5 builds, 5 rebuilds). Both are medians of pairs in the verdict.\n"
    )
    out.append(
        "| Pair | Arm | Valid | Disk (MiB) | Time (s) | `build/` dirs (MiB) | Build cache (MiB) | Gradle home (MiB) | Task lines from cache (builds / rebuilds) | Load1 before |"
    )
    out.append("|---|---|---|---|---|---|---|---|---|---|")
    pairs = {}
    for r in sorted(runs, key=lambda r: (r["pair"], r["position_in_pair"])):
        if r.get("skipped"):
            out.append(f"| {r['pair']} | {r['arm']} | skipped ({r.get('stage')}) | | | | | | | |")
            continue
        g = (r.get("gradle") or {}).get("edited") or {}
        out.append(
            f"| {r['pair']} | {r['arm']} | {'yes' if r['valid'] else '**NO**'} | {mib(r['disk_metric_bytes'])} | {r['time_metric_secs']:.2f} | "
            f"{mib(g.get('build_dirs_alloc_bytes'))} | {mib(g.get('build_cache_alloc_bytes'))} | {mib(g.get('gradle_user_home_alloc_bytes'))} | "
            f"{sum(r['builds']['from_cache_task_lines'])} / {sum(r['rebuilds']['from_cache_task_lines'])} | {r.get('load1_before'):.1f} |"
        )
        if r["valid"]:
            pairs.setdefault(r["pair"], {})[r["arm"]] = r
    out.append("")
    falls = {"disk": [], "time": []}
    out.append("| Pair | Disk off → on (MiB) | Disk fall | Time off → on (s) | Time fall |")
    out.append("|---|---|---|---|---|")
    for p in sorted(pairs):
        a = pairs[p]
        if "off" not in a or "on" not in a:
            continue
        do, dn = a["off"]["disk_metric_bytes"], a["on"]["disk_metric_bytes"]
        to, tn = a["off"]["time_metric_secs"], a["on"]["time_metric_secs"]
        fd = 1 - dn / do if do and do > 0 else None
        ft = 1 - tn / to if to > 0 else None
        if fd is not None:
            falls["disk"].append(fd)
        if ft is not None:
            falls["time"].append(ft)
        out.append(
            f"| {p} | {mib(do)} → {mib(dn)} | {'n/a' if fd is None else f'{fd * 100:.1f}%'} | {to:.2f} → {tn:.2f} | {'n/a' if ft is None else f'{ft * 100:.1f}%'} |"
        )
    out.append("")
    verdicts = []
    for k in ("disk", "time"):
        f = falls[k]
        reach = sum(1 for x in f if x >= J1_LINE)
        m = med(f)
        ok = m is not None and m >= J1_LINE and reach >= 2
        verdicts.append(ok)
        out.append(
            f"* **{k}**: median fall {'n/a' if m is None else f'{m * 100:.1f}%'}, pairs reaching 30%: {reach} of {len(f)} → {'meets the line' if ok else 'does not meet the line'}."
        )
    out.append(
        f"\n**J-1 verdict (line: disk or time falls by at least 30%, median and 2 of 3 pairs): "
        f"{'PASS, advice is worth showing' if any(verdicts) else 'FAIL, no Gradle build-cache advice from this measurement'}**"
    )
    return out


def main():
    d = sys.argv[1]
    lines = ["# Gate 1e (Swift and JVM): generated summary\n"]
    lines += s1(load(os.path.join(d, "swift", "s1.jsonl")))
    lines += j1(load(os.path.join(d, "jvm", "j1.jsonl")))
    print("\n".join(lines))


if __name__ == "__main__":
    main()
