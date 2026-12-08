#!/usr/bin/env python3
"""Tables from the raw Gate 1c re-run records (NC-G1, NC-G2).

Usage: python3 -I summarize_nc.py <dir>   (this directory)

Reads seed.jsonl, scan.jsonl and lockfiles.jsonl. Prints markdown and the go
rule applied to the qualifying repositories. Aggregates only: the records hold
no names (census labels are C-labels; the public names are public).
"""
import json, os, statistics, sys

MIB = 1024 * 1024
FLOOR = 64 * MIB


def load(d, name):
    p = os.path.join(d, name)
    return [json.loads(l) for l in open(p) if l.strip()] if os.path.exists(p) else []


def med(xs):
    xs = [x for x in xs if x is not None]
    return statistics.median(xs) if xs else None


def mib(b):
    return None if b is None else round(b / MIB, 1)


def f(x):
    return "-" if x is None else (f"{x:,.1f}" if isinstance(x, float) else f"{x:,}")


def yn(v):
    return "-" if v is None else ("yes" if v else "**NO**")


CHECKS = [
    ("c1a", "C1a status", lambda c: c["c1a_status_byte_equal_before_and_after"]),
    ("c1b", "C1b outside node_modules", lambda c: c["c1b_worktree_outside_node_modules_byte_equal"]),
    ("c1c", "C1c nothing new", lambda c: c["c1c_nothing_new_outside_deps_dir_and_targets"] and c["c1c_in_image_cache_untouched"]),
    ("c2a1", "C2a clone = seed = source", lambda c: c["c2a_seed_equals_source"] and c["c2a_every_clone_equals_seed"]),
    ("c2a2", "C2a clone = fresh install", lambda c: c["c2a_clone_equals_fresh_install"]),
    ("c2b1", "C2b verdict same", lambda c: c["c2b_verdict_equals_capture_verdict"]),
    ("c2b2", "C2b tree unchanged", lambda c: c["c2b_check_leaves_tree_unchanged"]),
    ("c2b3", "C2b verifier clean", lambda c: c.get("c2b_lockfile_verifier_clean_on_source_and_every_clone")),
    ("c2b4", "C2b no command changed tree or mtime", lambda c: c.get("c2b_no_check_command_changed_the_tree_or_the_hidden_lockfile_mtime")),
    ("c2c", "C2c mtime kept", lambda c: c["c2c_hidden_lockfile_mtime_kept"]),
    ("c3a", "C3a key equal", lambda c: c["c3a_key_equal_for_every_worktree"]),
    ("c3b", "C3b deps present", lambda c: c["c3b_declared_dependencies_present_as_fresh"]),
    ("c4a", "C4a caches denied", lambda c: c["c4a_checks_ran_with_real_caches_denied"]),
]


def main(d):
    recs = [r for r in load(d, "seed.jsonl") if not r.get("skipped")]
    skipped = [r for r in load(d, "seed.jsonl") if r.get("skipped")]
    out = []
    qualifying = []
    out.append("## Seed-clone arm: bytes (free-space delta, MiB, median of pairs)\n")
    out.append("| Label | Entries | Scripts policy | Plain: 3 installs | Seed: capture | Seed: 3 clones | Seed: total | Saved | Gap above 64 MiB | Pairs | All checks (pairs passing) |")
    out.append("|---|---|---|---|---|---|---|---|---|---|---|")
    for lab in sorted({r["label"] for r in recs}):
        plain = [r for r in recs if r["label"] == lab and r["arm"] == "plain"]
        seed = [r for r in recs if r["label"] == lab and r["arm"] == "seed"]
        if not plain or not seed:
            continue
        pc = med([r["install"]["dependency_cost_bytes"] for r in plain])
        sc = med([r["dependency_cost_bytes"] for r in seed if "dependency_cost_bytes" in r])
        cap = med([r["capture"]["cost_bytes"] for r in seed if "capture" in r])
        clones = med([r["clones"]["cost_bytes_clones_only"] for r in seed if "clones" in r])
        saving = None if not pc else 1 - sc / pc
        ok = sum(1 for r in seed if r.get("all_invisibility_checks_ok"))
        sc_scan = seed[0]["scripts_scan"]
        policy = "refused" if sc_scan["refused_by_policy"] else (
            "passes (allow-listed scripts: " + ", ".join(sc_scan["allowed_packages_with_scripts"]) + ")"
            if sc_scan["allowed_packages_with_scripts"] else "passes (none declared)")
        gap = None if pc is None or sc is None else pc - sc
        out.append(
            f"| {lab} | {seed[0]['entries']:,} | {policy} | {f(mib(pc))} | {f(mib(cap))} | {f(mib(clones))} | {f(mib(sc))} "
            f"| **{f(None if saving is None else round(saving * 100, 1))}%** | {yn(None if gap is None else gap >= FLOOR)} | {len(seed)} | {ok} of {len(seed)} |"
        )
        if not sc_scan["refused_by_policy"]:
            qualifying.append((lab, saving, ok == len(seed) and len(seed) > 0, gap is not None and gap >= FLOOR))
    out.append("\n## Invisibility checks (each cell: pairs passing / pairs run)\n")
    labs = sorted({r["label"] for r in recs if r["arm"] == "seed"})
    out.append("| Check | " + " | ".join(labs) + " |")
    out.append("|---|" + "---|" * len(labs))
    for _, name, fn in CHECKS:
        row = []
        for lab in labs:
            seeds = [r for r in recs if r["label"] == lab and r["arm"] == "seed" and "checks" in r]
            vals = [fn(r["checks"]) for r in seeds]
            ok = sum(1 for v in vals if v is True)
            row.append(f"{ok}/{len(vals)}" + ("" if ok == len(vals) else " **NO**"))
        out.append(f"| {name} | " + " | ".join(row) + " |")
    out.append("\n## What the allow-listed scripts did (source install, one row per seed run that ran them)\n")
    out.append("| Label | Pair | Packages | Exit | Entries differing | Entries removed | Files produced (first 24) |")
    out.append("|---|---|---|---|---|---|---|")
    for r in recs:
        a = r.get("allowed_scripts_source")
        if r["arm"] == "seed" and a and a.get("ran"):
            prod = ", ".join(f"{p['what']} {p['file']} ({p['size']} B)" for p in a["produced_in_allowed_packages_first_24"]) or "none"
            out.append(f"| {r['label']} | {r['pair']} | {', '.join(a['packages'])} | {a['exit']} | {a['entries_differing_anywhere_in_the_tree']} | {a['entries_removed']} | {prod} |")
    out.append("\n## Builds on seed clones\n")
    out.append("| Label | Pair | Exit clone / fresh | Output files | Differing | Two fresh installs differ by | Tracked files changed |")
    out.append("|---|---|---|---|---|---|---|")
    for r in recs:
        b = r.get("build_on_clone")
        if r["arm"] == "seed" and b:
            out.append(f"| {r['label']} | {r['pair']} | {b['exit_clone']} / {b['exit_fresh']} | {b['output_files_clone']} | {b['differing_output_files']} | {b['differing_output_files_two_fresh_installs']} | {'no' if b['tracked_files_unchanged_by_build'] else 'YES'} |")
    out.append("\n## Skipped or invalid runs\n")
    bad = [r for r in recs if r.get("valid") is False] + skipped
    for r in bad:
        out.append(f"* {r['label']} pair {r.get('pair')} arm {r.get('arm')}: skipped={r.get('skipped')} stage={r.get('stage')} valid={r.get('valid')} fresh_install_exit={r.get('fresh_install_exit')}")
    if not bad:
        out.append("none")
    # scans
    scans = load(d, "scan.jsonl")
    if scans:
        out.append("\n## Scripts policy on installed trees (scan arm)\n")
        out.append("| Label | Entries | Packages | Refused by the T0 rule | Allow-listed among them | Refused other than allowed | Refused by policy |")
        out.append("|---|---|---|---|---|---|---|")
        for r in scans:
            if r.get("skipped"):
                out.append(f"| {r['label']} | skipped at {r.get('stage')} (exit {r.get('exit')}) | | | | | |")
            else:
                out.append(f"| {r['label']} | {r['entries']:,} | {r['packages']:,} | {r['refused_packages']} | {', '.join(r['allowed_packages_with_scripts']) or '-'} | {r['refused_other_than_allowed']} | {'yes' if r['refused_by_policy'] else 'no'} |")
    locks = load(d, "lockfiles.jsonl")
    if locks:
        out.append("\n## Scripts policy on npm lockfiles (version 2 or 3, `hasInstallScript`)\n")
        out.append("| Label | Packages | Marked | Allow-listed among them | Marked other than allowed | Refused by T0 rule | Refused by policy |")
        out.append("|---|---|---|---|---|---|---|")
        for r in locks:
            if not r["evaluable"]:
                out.append(f"| {r['label']} | not evaluable | | | | | |")
            else:
                out.append(f"| {r['label']} | {r['packages']:,} | {r['marked_has_install_script']} | {', '.join(r['allowed_marked']) or '-'} | {r['marked_other_than_allowed']} | {'yes' if r['refused_by_t0_rule'] else 'no'} | {'yes' if r['refused_by_policy'] else 'no'} |")
    # go rule, as registered
    enough = [q for q in qualifying if q[1] is not None and q[1] >= 0.5]
    invisible_all = all(q[2] for q in qualifying)
    go = len(enough) >= 2 and invisible_all
    out.append("\n## Go rule (numbers as registered 2026-12-07)\n")
    out.append(f"* qualifying repositories run through the seed arm: {len(qualifying)} ({', '.join(q[0] for q in qualifying)})")
    out.append(f"* saving at least 50%: {len(enough)} ({', '.join(q[0] for q in enough)}); gap above the 64 MiB floor on all of them: {all(q[3] for q in qualifying)}")
    out.append(f"* every invisibility check passes on every qualifying repository: {invisible_all}" + ("" if invisible_all else " (failing: " + ", ".join(q[0] for q in qualifying if not q[2]) + ")"))
    out.append(f"* **verdict: {'GO' if go else 'NO-GO'}**")
    print("\n".join(out))


if __name__ == "__main__":
    main(sys.argv[1])
