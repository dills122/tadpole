#!/usr/bin/env python3
"""Tables from the raw T0 records. Usage: python3 -I summarize_g1c.py <dir>

Reads, in <dir>: seed-run1.jsonl (first run, all repositories), seed-rerun.jsonl
(P4, P6, S2 rerun with the fixed harness; replaces run 1 for those labels),
p4-ls-only.jsonl (exploratory variant, never part of the go rule), pnpm.jsonl,
scan.jsonl. Prints markdown. Aggregates only: the records hold no names.
"""
import json, os, statistics, sys

MIB = 1024 * 1024


def load(path):
    if not os.path.exists(path):
        return []
    return [json.loads(l) for l in open(path) if l.strip()]


def med(xs):
    xs = [x for x in xs if x is not None]
    return statistics.median(xs) if xs else None


def mib(b):
    return None if b is None else round(b / MIB, 1)


def f(x, nd=1):
    return "-" if x is None else (f"{x:,.{nd}f}" if isinstance(x, float) else f"{x:,}")


def claim(t):
    return "yes" if t.get("claimable") else "noisy"


def seed_records(d):
    run1 = load(os.path.join(d, "seed-run1.jsonl"))
    rerun = load(os.path.join(d, "seed-rerun.jsonl"))
    redone = {r["label"] for r in rerun}
    return [r for r in run1 if r["label"] not in redone] + rerun


def seed_tables(d):
    recs = [r for r in seed_records(d) if not r.get("skipped")]
    labels = sorted({r["label"] for r in recs})
    out = ["## (b) Seed-clone arm: bytes (free-space delta, MiB, median of pairs)\n",
           "| Label | Entries | Scripts rule | Plain: 3 installs | Seed: capture | Seed: 3 clones | Seed: all | Saved | Pairs | All checks |",
           "|---|---|---|---|---|---|---|---|---|---|"]
    times = ["\n## (b) Seed-clone arm: time (ms, median; `noisy` unless load was below 4 at both ends of every sample)\n",
             "| Label | Entries | Load range | Capture: clonefile | Capture: shape+content hash of the seed | Capture: PM check on source | Clone (per worktree) | Publish (rename) | PM check on clone | Claimable |",
             "|---|---|---|---|---|---|---|---|---|---|"]
    for lab in labels:
        plain = [r for r in recs if r["label"] == lab and r["arm"] == "plain"]
        seed = [r for r in recs if r["label"] == lab and r["arm"] == "seed"]
        if not seed or not plain:
            continue
        pc = med([r["install"]["dependency_cost_bytes"] for r in plain])
        sc = med([r["dependency_cost_bytes"] for r in seed if "dependency_cost_bytes" in r])
        cap = med([r["capture"]["cost_bytes"] for r in seed])
        clones = med([r["clones"]["cost_bytes_clones_only"] for r in seed])
        saving = None if not pc else 1 - sc / pc
        ok = sum(1 for r in seed if r.get("all_invisibility_checks_ok"))
        refused = seed[0]["scripts_scan"]["refused"]
        out.append(
            f"| {lab} | {seed[0]['entries']:,} | {'refused (' + str(refused) + ' packages)' if seed[0]['scripts_scan']['refused_by_rule'] else 'passes'} "
            f"| {f(mib(pc))} | {f(mib(cap))} | {f(mib(clones))} | {f(mib(sc))} "
            f"| **{f(None if saving is None else round(saving * 100, 1))}%** | {len(seed)} | {ok} of {len(seed)} |"
        )
        caps = lambda k: med([r["capture"][k]["ms"] for r in seed])
        per = [p for r in seed for p in r["clones"]["per_worktree"] if "time_clone" in p]
        loads = [x for r in seed for x in (r["capture"]["time_clone"]["load1_before"], r["capture"]["time_clone"]["load1_after"]) if x is not None]
        allt = [r["capture"][k] for r in seed for k in ("time_clone", "time_shape_source_before", "time_hash_seed_shape_and_content", "time_pm_check_source")] + [p[k] for p in per for k in ("time_clone", "time_publish", "time_pm_check")]
        cl = "yes" if all(t.get("claimable") for t in allt) else "noisy"
        chk = med([p["time_pm_check"]["ms"] for p in per])
        times.append(
            f"| {lab} | {seed[0]['entries']:,} | {f(min(loads) if loads else None)} to {f(max(loads) if loads else None)} "
            f"| {f(caps('time_clone'))} | {f(caps('time_hash_seed_shape_and_content'))} | {f(caps('time_pm_check_source'))} "
            f"| {f(med([p['time_clone']['ms'] for p in per]))} | {f(med([p['time_publish']['ms'] for p in per]), 2)} | {f(chk)} | {cl} |"
        )
    chk = ["\n## (b) Checks of design section 3 that a seed clone can be tested for (per seed-arm run)\n",
           "| Label | Pair | C1a status | C1b outside node_modules | C1c nothing new | C2a clone = seed = source | C2a clone = fresh install | C2b verdict same | C2b tree unchanged by check | C2c lockfile mtime kept | C3b deps present | C4a caches denied | Build on clone = fresh |",
           "|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    yn = lambda v: "-" if v is None else ("yes" if v else "**NO**")
    for r in recs:
        if r["arm"] != "seed":
            continue
        c = r["checks"]
        b = r.get("build_on_clone")
        chk.append(
            f"| {r['label']} | {r['pair']} | {yn(c['c1a_status_byte_equal_before_and_after'])} | {yn(c['c1b_worktree_outside_node_modules_byte_equal'])} "
            f"| {yn(c['c1c_nothing_new_outside_deps_dir_and_targets'] and c['c1c_in_image_cache_untouched'])} "
            f"| {yn(c['c2a_seed_equals_source'] and c['c2a_every_clone_equals_seed'])} | {yn(c['c2a_clone_equals_fresh_install'])} "
            f"| {yn(c['c2b_verdict_equals_capture_verdict'])} | {yn(c['c2b_check_leaves_tree_unchanged'])} | {yn(c['c2c_hidden_lockfile_mtime_kept'])} "
            f"| {yn(c['c3b_declared_dependencies_present_as_fresh'])} | {yn(c['c4a_checks_ran_with_real_caches_denied'])} "
            f"| {'-' if not b else yn(b.get('as_deterministic_as_two_fresh_installs', b['same_as_fresh']))} |"
        )
    return "\n".join(out + times + chk)


def pnpm_tables(d):
    recs = [r for r in load(os.path.join(d, "pnpm.jsonl")) if not r.get("skipped")]
    labels = sorted({r["label"] for r in recs})
    out = ["\n## (a) pnpm with the store inside the image, S6 workload (free-space delta, MiB, median of pairs)\n",
           "| Label | Worktrees | Pairs | Store (one fetch) | Plain: created | Plain: installed | Plain: after S6 | Clone: after S6 | Less than plain Git, store free | Less, store counted once per arm | Gap (store free) | Valid runs |",
           "|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for lab in labels:
        p = [r for r in recs if r["label"] == lab and r["arm"] == "plain"]
        c = [r for r in recs if r["label"] == lab and r["arm"] == "clone"]
        if not p or not c:
            continue
        st = lambda rs, k: med([r["stages"][k]["cost_bytes"] for r in rs if r["stages"][k]])
        store = med([r["store_bytes_free_space_delta"] for r in p + c])
        pf, cf = st(p, "reverted"), st(c, "reverted")
        red = None if not pf else 1 - cf / pf
        red2 = None if not pf else 1 - (cf + store) / (pf + store)
        valid = sum(1 for r in p + c if r["valid"])
        out.append(
            f"| {lab} | {p[0]['worktrees']} | {len(p)} | {f(mib(store))} | {f(mib(st(p, 'created')))} | {f(mib(st(p, 'installed')))} "
            f"| {f(mib(pf))} | {f(mib(cf))} | **{f(None if red is None else round(red * 100, 1))}%** "
            f"| {f(None if red2 is None else round(red2 * 100, 1))}% | {f(mib(None if pf is None else pf - cf))} | {valid} of {len(p) + len(c)} |"
        )
    return "\n".join(out)


def scan_tables(d):
    recs = load(os.path.join(d, "scan.jsonl"))
    if not recs:
        return ""
    out = ["\n## (c) Scripts rule on installed trees (extra scans)\n",
           "| Label | Entries | Packages | With install script | With binding.gyp | Refused packages | Refused by rule |", "|---|---|---|---|---|---|---|"]
    for r in recs:
        if r.get("skipped"):
            out.append(f"| {r['label']} | skipped at {r.get('stage')} (exit {r.get('exit')}) | | | | | |")
        else:
            out.append(f"| {r['label']} | {r['entries']:,} | {r['packages']:,} | {r['install_script']} | {r['binding_gyp']} | {r['refused_packages']} | {'yes' if r['refused_by_rule'] else 'no'} |")
    return "\n".join(out)


def p4_ls(d):
    recs = [r for r in load(os.path.join(d, "p4-ls-only.jsonl")) if r.get("arm") == "seed" and not r.get("skipped")]
    if not recs:
        return ""
    out = ["\n## Exploratory only: P4 with the `npm ls` check alone (not part of the go rule)\n", "| Pair | All invisibility checks | C2b tree unchanged | C2a clone = fresh |", "|---|---|---|---|"]
    for r in recs:
        c = r["checks"]
        out.append(f"| {r['pair']} | {r['all_invisibility_checks_ok']} | {c['c2b_check_leaves_tree_unchanged']} | {c['c2a_clone_equals_fresh_install']} |")
    return "\n".join(out)


if __name__ == "__main__":
    d = sys.argv[1]
    print(seed_tables(d) + pnpm_tables(d) + scan_tables(d) + p4_ls(d))
