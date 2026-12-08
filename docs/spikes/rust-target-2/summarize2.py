"""Apply the pre-registered pass lines (evidence file section 0.10) and the
go/no-go table (0.11) to the pair records. Stdlib only.

    python3 -I docs/spikes/rust-target-2/summarize2.py <data-dir> [labels, default T,P,R8] > summary.md
Writes summary.json next to the records.
"""
import json, sys
from pathlib import Path

data = Path(sys.argv[1])
labels = sys.argv[2].split(',') if len(sys.argv) > 2 else ['T', 'P', 'R8']
FLOOR = 64.0
LINES = ['L1', 'L2', 'L3', 'L4', 'L5', 'L6', 'L7', 'L8', 'L9', 'L10', 'L11', 'L12', 'L13', 'L14']


def load(label, pair):
    p = data / f'{label}-pair{pair}.json'
    return json.loads(p.read_text()) if p.exists() else None


def zero(u):
    return u['registry_rebuilt'] == 0 and u['other_rebuilt'] == 0


def same_s3(a, b):
    k = ('rc', 'passed', 'failed', 'ignored', 'failed_names_sha256', 'result_lines')
    return all(a.get(x) == b.get(x) for x in k)


def same_list(a, b):
    return a is not None and b is not None and len(a) == len(b) and all(same_s3(x, y) for x, y in zip(a, b))


def pkgs_in(tree, closure):
    return set(tree.get('rebuilt_pkgs', [])) <= set(closure)


def judge(rec, var):
    """-> ({line: (pass|None, note)}, numbers)"""
    V = rec['variants'].get(var)
    out, num = {}, {}
    if not V or 'a' not in V:
        return {l: (False, 'no data') for l in LINES}, num
    a = V['a']
    C = a['cost_mib']
    num['C'] = C
    if V.get('aborted') or a['s12']['rc']:
        return {l: (False, 'cold tree failed or seed refused') for l in LINES}, num
    u, l_, c = V['u'], V['l'], V['c']
    num.update({'Xu': u['cost_mib'], 'Xl': l_['cost_mib'], 'Xc': c['cost_mib']})
    num['pct_u'], num['pct_l'], num['pct_c'] = (round(100 * x / C, 1) if C else None for x in (u['cost_mib'], l_['cost_mib'], c['cost_mib']))
    out['L1'] = (u['cost_mib'] <= 0.05 * C and C - u['cost_mib'] >= FLOOR,
                 f"Xu {u['cost_mib']} of C {C} ({num['pct_u']}%), gap {round(C - u['cost_mib'], 1)}"
                 + ('' if C - u['cost_mib'] >= FLOOR else ' (under the 64 MiB floor: not claimable)'))
    uu = u['units']
    out['L2'] = (uu['path_rebuilt'] == 0 and zero(uu) and uu['custom_build_rebuilt'] == 0 and u.get('build_dir_unchanged') is True,
                 f"path rebuilt {uu['path_rebuilt']}/{uu['path_units']}, registry {uu['registry_rebuilt']}, other {uu['other_rebuilt']}, "
                 f"custom-build {uu['custom_build_rebuilt']}, build dir unchanged {u.get('build_dir_unchanged')}")

    def edit_line(t, which, ref_key):
        e = t.get('edit_pkg_units', {})
        ok = e.get('rebuilt', 0) > 0 and zero(t['units'])
        if var == 'D' and 'plain_s4' in V:
            ref = V['plain_s4'][ref_key]['units']['rebuilt_set']
            ok = ok and t['units']['rebuilt_set'] == ref
            how = f"set equals plain reference ({len(ref)} units)" if t['units']['rebuilt_set'] == ref else \
                f"set {len(t['units']['rebuilt_set'])} units differs from plain reference {len(ref)}"
        else:
            cl = rec.get('closure_' + which, [])
            ok = ok and bool(cl) and pkgs_in(t, cl)
            how = f"rebuilt packages within dependents closure ({len(cl)}): {pkgs_in(t, cl) if cl else 'no closure'}"
        return ok, f"edited unit rebuilt {e.get('rebuilt')}/{e.get('units')}, path rebuilt {t['units']['path_rebuilt']}, " \
                   f"registry {t['units']['registry_rebuilt']}; {how}"

    ok, note = edit_line(l_, 'leaf', 'leaf')
    out['L3'] = (ok, note)
    out['L4'] = (l_['cost_mib'] <= 0.5 * C and C - l_['cost_mib'] >= FLOOR,
                 f"Xl {l_['cost_mib']} of C {C} ({num['pct_l']}%), gap {round(C - l_['cost_mib'], 1)}")
    ok, note = edit_line(c, 'core', 'core')
    out['L5'] = (ok, note + f"; bytes (not judged) Xc {c['cost_mib']} ({num['pct_c']}%)")
    def eq6(t):
        ok = same_s3(a['s3'], t['s3']) and a['bins'] == t['bins']
        if var == 'D' and a.get('s3b') is not None:
            ok = ok and same_list(a['s3b'], t.get('s3b'))
        return ok
    bad = [n for n, t in (('u', u), ('l', l_), ('c', c)) if not eq6(t)]
    b3 = a.get('s3b')
    out['L6'] = (not bad, f"S3 {a['s3']['passed']} passed {a['s3']['failed']} failed {a['s3']['ignored']} ignored (rc {a['s3']['rc']}); "
                          + (f"S3b {[(x['passed'], x['failed'], x['rc']) for x in b3]}; " if b3 else '')
                          + f"bins {len(a['bins'])}; differing trees: {bad or 'none'}")
    if var == 'D':
        s4 = V.get('s4_u')
        if s4 and 'plain_s4' in V:
            ref = V['plain_s4']['leaf']['units']['rebuilt_set']
            ok = s4['edit_pkg_units']['rebuilt'] > 0 and zero(s4['units']) and s4['units']['rebuilt_set'] == ref
            out['L7'] = (ok, f"edited unit rebuilt {s4['edit_pkg_units']['rebuilt']}, registry {s4['units']['registry_rebuilt']}, "
                             f"set equals plain {s4['units']['rebuilt_set'] == ref}; S4 cost {s4['cost_mib']} MiB vs plain {V['plain_s4']['leaf']['cost_mib']}")
        else:
            out['L7'] = (False, 'no data')
        P = rec['probes']
        notes, ok, void = [], True, []
        for h in ('H1', 'H2'):
            p, c_ = P.get(f'{h}_protected'), P.get(f'{h}_control')
            if not p or not c_:
                ok = False
                notes.append(f'{h} no data')
                continue
            if c_['edit_pkg_units']['rebuilt'] > 0 or c_['rc']:
                void.append(h)
                notes.append(f'{h} VOID (control not stale)')
                continue
            good = p['rc'] == 0 and p['edit_pkg_units']['rebuilt'] > 0
            ok &= good
            notes.append(f"{h} protected rebuilt {p['edit_pkg_units']['rebuilt']}/{p['edit_pkg_units']['units']} marker {p['marker']['files_with_marker']}/{p['marker']['files_checked']}, "
                         f"control stale (rebuilt {c_['edit_pkg_units']['rebuilt']}, marker {c_['marker']['files_with_marker']})")
        h3 = P.get('H3', {})
        good3 = h3.get('positive_control_accepted') and h3.get('H3a_refused') and h3.get('H3b_refused')
        ok &= bool(good3)
        notes.append(f"H3 accepted-clean {h3.get('positive_control_accepted')}, H3a refused {h3.get('H3a_refused')}, H3b refused {h3.get('H3b_refused')}")
        out['L8'] = (ok, '; '.join(notes))
        src = rec['checks'].get('source', {})
        vu = src.get('verify_units', {})
        gs_ok = u['git_status']['entries'] == ['!! target/'] and all(
            len(t['git_status']['entries']) == 2 and '!! target/' in t['git_status']['entries'] for t in (l_, c))
        ok = bool(src.get('unchanged_after_arms') and src.get('unchanged_after_probes') and src.get('verify_rc') == 0
                  and vu.get('path_rebuilt') == 0 and zero(vu) and gs_ok and u.get('git_diff_empty'))
        out['L9'] = (ok, f"manifest unchanged after arms {src.get('unchanged_after_arms')}, after probes {src.get('unchanged_after_probes')}; "
                         f"verify rebuilt path {vu.get('path_rebuilt')} registry {vu.get('registry_rebuilt')}; git status clean-ish {gs_ok}; u git diff empty {u.get('git_diff_empty')}")
        sr = V.get('source_removed', {})
        ok = sr.get('clean_rc') == 0 and all(x['rc'] == 0 and x['rebuilt'] == 0 for x in sr.get('after', {}).values()) and len(sr.get('after', {})) == 3
        sa = V.get('source_away')
        if not sa:
            out['L13'] = (False, 'no data')
        else:
            badn = [n for n in ('u', 'l', 'c') if not (same_s3(a['s3'], sa[n]['s3']) and (a.get('s3b') is None or same_list(a['s3b'], sa[n]['s3b'])))]
            sx = {n: (sa[n]['s3']['passed'], sa[n]['s3']['failed'], sa[n]['s3']['rc']) for n in sa}
            out['L13'] = (not badn, f"with the seed worktree renamed away, S3 (passed, failed, rc) per tree {sx}; clean {(a['s3']['passed'], a['s3']['failed'], a['s3']['rc'])}; "
                                    f"trees that differ from the clean results: {badn or 'none'}")
        if V.get('data_probe_u') is None and V.get('data_probe_ref') is None:
            out['L14'] = (None, 'n/a: no runtime-read data file in this repository')
        else:
            du, dr = V.get('data_probe_u'), V.get('data_probe_ref')
            disc = not same_list(a.get('s3b'), dr)
            if not disc:
                out['L14'] = (None, 'VOID: the reference result does not differ from the unchanged result')
            else:
                out['L14'] = (same_list(dr, du), f"clean tree after the change: {[(x['passed'], x['failed']) for x in dr]}; seeded u after the same change: "
                                                  f"{[(x['passed'], x['failed']) for x in du]}; unchanged: {[(x['passed'], x['failed']) for x in a['s3b']]}")
        out['L12'] = (ok, f"clean rc {sr.get('clean_rc')}; rebuilt after clean: {({k: x['rebuilt'] for k, x in sr.get('after', {}).items()})}")
    else:
        for k in ('L7', 'L8', 'L9', 'L12', 'L13', 'L14'):
            out[k] = (None, 'n/a for this variant')
    ac, uc, lc = a['s12']['cpu_s'], u['s12']['cpu_s'], l_['s12']['cpu_s']
    num.update({'cpu_a': ac, 'cpu_u': uc, 'cpu_l': lc, 'cpu_c': c['s12']['cpu_s']})
    out['L10'] = (uc <= 0.10 * ac and lc <= 0.60 * ac, f"S1+S2 CPU s: cold {ac}, u {uc} ({round(100 * uc / ac, 1) if ac else None}%), "
                                                      f"l {lc} ({round(100 * lc / ac, 1) if ac else None}%), c {c['s12']['cpu_s']} (not judged)")
    rcs = [t['s12']['rc'] for t in (a, u, l_, c)]
    if var == 'D':
        rcs += [V['s4_u']['s12']['rc']] if V.get('s4_u') else [1]
        rcs += [V['plain_s4'][k]['s12']['rc'] for k in ('leaf', 'core')] if V.get('plain_s4') else [1]
    out['L11'] = (all(r == 0 for r in rcs), f'S1/S2 exit codes {rcs}')
    return out, num


def main():
    res, md = {}, []
    md.append('# SPIKE-RUST-2 mechanical summary (written by summarize2.py from the pre-registered lines)\n')
    md.append('Pass lines are section 0.10 of docs/gates/evidence/rust-target-2.md, applied without edits. "no data" = a missing or failed tree.\n')
    for label in labels:
        for var in ('D', 'I', 'R'):
            for pair in (1, 2):
                rec = load(label, pair)
                if rec is None:
                    res[(label, var, pair)] = ({l: (False, 'no record') for l in LINES}, {})
                    continue
                res[(label, var, pair)] = judge(rec, var)
    md.append('## Costs, MiB (free-space delta; C = cold S1+S2+S3, Xu/Xl/Xc = seeded tree incl. clone and carry)\n')
    md.append('| Repo | Variant | Pair | C | Xu (% of C) | Xl (% of C) | Xc (% of C) | CPU s S1+S2: cold / u / l / c |\n|---|---|---|---|---|---|---|---|')
    for (label, var, pair), (lines, num) in res.items():
        need = ('C', 'Xu', 'Xl', 'Xc', 'pct_u', 'pct_l', 'pct_c', 'cpu_a', 'cpu_u', 'cpu_l', 'cpu_c')
        if num.get('C') is None:
            md.append(f'| {label} | {var} | {pair} | no data | | | | |')
            continue
        if any(k not in num for k in need):          # aborted variant: cold tree failed or seed refused
            md.append(f"| {label} | {var} | {pair} | {num['C']} (cold) | no data | no data | no data | no data (aborted variant) |")
            continue
        md.append(f"| {label} | {var} | {pair} | {num['C']} | {num['Xu']} ({num['pct_u']}%) | {num['Xl']} ({num['pct_l']}%) | "
                  f"{num['Xc']} ({num['pct_c']}%) | {num['cpu_a']} / {num['cpu_u']} / {num['cpu_l']} / {num['cpu_c']} |")
    md.append('\n## Lines (PASS / FAIL / n/a), per repository, variant and pair\n')
    md.append('| Repo | Var | Pair | ' + ' | '.join(LINES) + ' |\n|---|---|---|' + '---|' * len(LINES))
    for (label, var, pair), (lines, num) in res.items():
        cells = ['n/a' if lines[l][0] is None else 'PASS' if lines[l][0] else 'FAIL' for l in LINES]
        md.append(f'| {label} | {var} | {pair} | ' + ' | '.join(cells) + ' |')
    md.append('\n## Notes per line\n')
    for (label, var, pair), (lines, num) in res.items():
        md.append(f'### {label} {var} pair {pair}\n')
        for l in LINES:
            if lines[l][0] is not None:
                md.append(f"* **{l}** {'PASS' if lines[l][0] else 'FAIL'}: {lines[l][1]}")
        md.append('')
    md.append('\n## Inventory of compile-time path uses (probe c, counts of lines in tracked .rs files; report only)\n')
    for label in labels:
        rec = load(label, 1)
        sc = (rec or {}).get('scan')
        if not sc:
            md.append(f'* {label}: no scan')
            continue
        md.append(f"* **{label}**: {sc['tracked_rs_files']} tracked .rs files; per pattern {sc['per_pattern']}; {sc['packages_with_uses']} packages with uses")
        for k, d in sorted(sc['per_package'].items()):
            md.append(f"    * `{k}` (in closure: {d.get('in_closure')}): " + ', '.join(f'{x}={y}' for x, y in sorted(d.items()) if x != 'in_closure'))
    # carry-GO and verdict
    md.append('## Carry-GO per repository and variant (every applicable line passes in both pairs)\n')
    md.append('| Repo | Variant | Carry-GO | Lines that missed (pair: lines) |\n|---|---|---|---|')
    go = {}
    for label in labels:
        for var in ('D', 'I', 'R'):
            miss = {p: [l for l in LINES if res[(label, var, p)][0][l][0] is False] for p in (1, 2)}
            go[(label, var)] = not miss[1] and not miss[2]
            md.append(f"| {label} | {var} | {'GO' if go[(label, var)] else 'NO'} | " +
                      '; '.join(f'{p}: {", ".join(m) or "-"}' for p, m in miss.items()) + ' |')
    anyL8 = any(res[(lb, 'D', p)][0]['L8'][0] is False for lb in labels for p in (1, 2))
    anyL69 = any(res[(lb, v, p)][0][l][0] is False for lb in labels for v in ('D', 'I', 'R') for p in (1, 2) for l in ('L6',)) or \
        any(res[(lb, 'D', p)][0][l][0] is False for lb in labels for p in (1, 2) for l in ('L9', 'L13', 'L14'))
    nD = sum(go[(lb, 'D')] for lb in labels)
    if anyL8:
        verdict = 'NO-GO for the carry as written: an L8 line missed (a hazard probe stayed stale or a refusal failed)'
    elif anyL69:
        verdict = 'NO-GO until explained: an L6 or L9 line missed'
    elif nD == len(labels):
        verdict = 'GO (opt-in, off by default): D is carry-GO on every repository'
    elif nD == len(labels) - 1:
        verdict = 'CONDITIONAL GO only if each miss is traced to a named cause (see notes); otherwise NO-GO'
    else:
        verdict = 'NO-GO for an adapter: D is carry-GO on at most one repository'
    md.append(f'\n## Verdict by the pre-registered table\n\n**{verdict}.** D carry-GO on {nD} of {len(labels)}. '
              f'I carry-GO on {sum(go[(lb, "I")] for lb in labels)}, R carry-GO on {sum(go[(lb, "R")] for lb in labels)}.\n')
    # I advice rule: cold-I at most 75% of cold-D in both pairs and carry-GO
    md.append('\n## Variant I advice rule (cold I at most 75% of cold D in both pairs and I carry-GO)\n')
    md.append('| Repo | cold I / cold D, pair 1 | pair 2 | I carry-GO | Advice item |\n|---|---|---|---|---|')
    for lb in labels:
        r = []
        for p in (1, 2):
            n_d, n_i = res[(lb, 'D', p)][1], res[(lb, 'I', p)][1]
            r.append(round(n_i['C'] / n_d['C'], 3) if n_d.get('C') and n_i.get('C') else None)
        adv = all(x is not None and x <= 0.75 for x in r) and go[(lb, 'I')]
        md.append(f"| {lb} | {r[0]} | {r[1]} | {'yes' if go[(lb, 'I')] else 'no'} | {'yes' if adv else 'no'} |")
    out = {f'{k[0]}-{k[1]}-pair{k[2]}': {'lines': {l: {'pass': v[0], 'note': v[1]} for l, v in x[0].items()}, 'numbers': x[1]}
           for k, x in res.items()}
    out['verdict'] = verdict
    (data / 'summary.json').write_text(json.dumps(out, indent=1, sort_keys=True) + '\n')
    print('\n'.join(md))


main()
