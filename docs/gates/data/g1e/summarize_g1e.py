#!/usr/bin/env python3
"""Summarizes line1e.jsonl for BO-7 P-1 and G-1 (run: python3 -I summarize_g1e.py <dir>).

Judged quantities are those fixed in docs/gates/gate-1e.md section 0.2 before
any run. Nothing here chooses a threshold; the lines are constants copied from
the pre-registration.
"""
import json
import statistics
import sys

MIB = 1024 * 1024
PIP_MIB = 114.8
P1_LINE_MIB = 0.15 * PIP_MIB  # 17.22
G1_LINE = 0.50

rows = [json.loads(l) for l in open(sys.argv[1] + "/line1e.jsonl") if l.strip()]
host = [json.loads(l) for l in open(sys.argv[1] + "/host.jsonl") if l.strip()]


def mib(b):
    return b / MIB


def med(xs):
    return statistics.median(xs)


def valid(rs):
    return [r for r in rs if not r.get("skipped") and r.get("valid") and r["diff_clean_after_revert"] == r["worktrees"]]


out = []
# ---- P-1
py = [r for r in rows if r["label"] == "R14" and not r["preflight"]]
out.append("## P-1 (R14, uv sync, clone link mode, cache on the image's volume)\n")
out.append(f"Records: {len(py)}; valid (all commands exit 0, tracked diff empty after revert in every worktree): {len(valid(py))}.\n")
out.append("Per arm and pair, MiB per worktree (free-space deltas of the image, 5 worktrees):\n")
out.append("| Pair | Arm | Dependency step | Build (byte-compile) | Edit and revert | Private bytes (last three) |")
out.append("|---|---|---|---|---|---|")
per = {}
for r in sorted(py, key=lambda r: (r["pair"], r["arm"])):
    s = r["stages"]
    n = r["worktrees"]
    c, d, b, e = (s["created"]["cost_bytes"], s["deps"]["cost_bytes"], s["built"]["cost_bytes"], s["reverted"]["cost_bytes"])
    dep, bld, rest, priv = (d - c) / n, (b - d) / n, (e - b) / n, (e - c) / n
    per.setdefault(r["arm"], []).append((dep, bld, rest, priv))
    out.append(f"| {r['pair']} | {r['arm']} | {mib(dep):.2f} | {mib(bld):.2f} | {mib(rest):.2f} | {mib(priv):.2f} |")
out.append("")
meds = {}
for arm, v in sorted(per.items()):
    meds[arm] = [med(x[i] for x in v) for i in range(4)]
    out.append(f"Median over {len(v)} pairs, arm {arm}: dependency step {mib(meds[arm][0]):.2f} MiB, last three {mib(meds[arm][3]):.2f} MiB per worktree.")
judged = max(m[0] for m in meds.values())
all_valid = len(valid(py)) == len(py) == 6
out.append("")
out.append(f"**Judged number** (larger of the two arms' medians, dependency step): **{mib(judged):.2f} MiB** per worktree; line at most {P1_LINE_MIB:.2f} MiB (15% of {PIP_MIB} MiB); that is {100*mib(judged)/PIP_MIB:.1f}% of pip's.")
out.append(f"**Verdict P-1: {'INVALID' if not all_valid else ('PASS' if mib(judged) <= P1_LINE_MIB else 'FAIL')}**\n")
# extent accounting after the workload
out.append("Extent accounting after the workload (distinct allocated MiB vs logical MiB of the venvs, all worktrees; free-space cost shown for contrast), median over pairs:\n")
out.append("| Arm | Venvs allocated (sum over worktrees) | Venvs logical | Free-space cost of deps+build+edit (sum) |")
out.append("|---|---|---|---|")
for arm in sorted(per):
    rs = [r for r in py if r["arm"] == arm]
    a = med(r["detail"]["reverted"]["deps"]["alloc_bytes"] for r in rs)
    l = med(r["detail"]["reverted"]["deps"]["logical_bytes"] for r in rs)
    f = med(r["stages"]["reverted"]["cost_bytes"] - r["stages"]["created"]["cost_bytes"] for r in rs)
    out.append(f"| {arm} | {mib(a):.1f} | {mib(l):.1f} | {mib(f):.1f} |")
out.append("")

# ---- G-1
go = [r for r in rows if r["label"] == "R3" and not r["preflight"]]
out.append("## G-1 (R3, `-trimpath` against none, one shared GOCACHE, 5 worktrees)\n")
out.append(f"Records: {len(go)}; valid: {len(valid(go))}.\n")
out.append("GOCACHE growth, MiB (allocated bytes of the cache directory; baseline is empty), and the free-space cross-check:\n")
out.append("| Pair | Arm | After first build | End of workload (judged) | Free-space cost created to end |")
out.append("|---|---|---|---|---|")
g = {"notrim": [], "trim": []}
for r in sorted(go, key=lambda r: (r["pair"], r["arm"])):
    base = r["gocache_alloc_at_baseline"]
    ab = r["gocache_alloc_after_build"] - base
    end = r["gocache_alloc_at_end"] - base
    fs = r["stages"]["reverted"]["cost_bytes"] - r["stages"]["created"]["cost_bytes"]
    g[r["arm"]].append((r["pair"], ab, end, fs))
    out.append(f"| {r['pair']} | {r['arm']} | {mib(ab):.1f} | {mib(end):.1f} | {mib(fs):.1f} |")
out.append("")
m_no = med(x[2] for x in g["notrim"])
m_tr = med(x[2] for x in g["trim"])
ratio = m_tr / m_no
b_no = med(x[1] for x in g["notrim"])
b_tr = med(x[1] for x in g["trim"])
out.append(f"Medians at the end of the workload: without {mib(m_no):.1f} MiB, with `-trimpath` {mib(m_tr):.1f} MiB; **ratio {ratio:.3f}** ({100*ratio:.1f}%); line at most {G1_LINE:.2f}.")
out.append(f"Medians after the first build (reported, not judged): without {mib(b_no):.1f}, with {mib(b_tr):.1f}; ratio {b_tr/b_no:.3f}.")
pr = []
for p in sorted({x[0] for x in g["notrim"]}):
    a = [x for x in g["notrim"] if x[0] == p][0][2]
    b = [x for x in g["trim"] if x[0] == p][0][2]
    pr.append(b / a)
out.append("Per-pair ratios (end of workload): " + ", ".join(f"{x:.3f}" for x in pr) + ".")
out.append(f"Per worktree: without {mib(m_no)/5:.1f} MiB, with {mib(m_tr)/5:.1f} MiB (G1d's figure without was 40.9 MiB).")
ok = len(valid(go)) == len(go) == 6
out.append(f"\n**Verdict G-1: {'INVALID' if not ok else ('PASS' if ratio <= G1_LINE else 'FAIL')}**\n")
out.append("## Host\n")
for h in host:
    out.append("```\n" + json.dumps(h)[:600] + "\n```")
print("\n".join(out))
