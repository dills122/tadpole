"""NB1 summarizer: np1.jsonl -> tables and the go/no-go of docs/design/node-pnpm-engine.md section 5.

  python3 -I summarize.py <data dir> > summary.md

The rule is applied as written in the design note; thresholds are not changed after the run.
Admission uses the detection matrix with the PROPOSED fsevents/esbuild allow-list on
(`admit_allow`) and, for comparison, with the strict scripts row (`admit_strict`).
"""
import json
import sys
from pathlib import Path

import importlib.util
spec = importlib.util.spec_from_file_location('detect', Path(__file__).resolve().parent / 'detect.py')
D = importlib.util.module_from_spec(spec)
spec.loader.exec_module(D)

MiB = 1 << 20


def load(d):
    recs = [json.loads(x) for x in (Path(d) / 'np1.jsonl').read_text().splitlines() if x.strip()]
    host = next(r for r in recs if r['kind'] == 'host')
    last = {}
    for r in recs:
        if r['kind'] == 'repo':
            last[r['label']] = r  # a rerun record supersedes the first record of the same label
    repos = [last[k] for k in sorted(last, key=lambda x: [r['label'] for r in recs if r['kind'] == 'repo'].index(x))]
    guard = [r for r in recs if r['kind'] == 'default_store_stat_guard']
    return host, repos, guard


CORR = json.loads((Path(sys.argv[1]) / 'scan-corrections.json').read_text()) if len(sys.argv) > 1 and (Path(sys.argv[1]) / 'scan-corrections.json').exists() else {'entries': []}


def original_scan(r):
    """The run's installed-tree scan, as recorded."""
    return sorted((((r.get('native') or {}).get('install_scripts') or {}).get('packages')) or {})


def removed_fixtures(r):
    """Names the first (unrestricted) scan reported that are verified bundled fixtures, not installed
    packages (scan-corrections.json: no lockfile entry at the pinned commit). Applies only to records
    made by the first scanner; a record carrying scanner `package-roots` needs no correction."""
    if ((r.get('native') or {}).get('install_scripts') or {}).get('scanner') == 'package-roots':
        return []
    return sorted(e['package'] for e in CORR['entries'] if e['label'] == r['label'] and e.get('verified'))


def scripts_pkgs(r):
    """Installed packages needing an install step, for admission: the installed-tree scan (the registered
    rule is about installed packages) minus verified fixtures. The npm lockfile's `hasInstallScript` marks
    are NOT used: they are not the registered rule (N1's `fsevents@2.3.2` is marked but its archive has
    neither a binding.gyp nor a lifecycle script, and the scan found none)."""
    return sorted(set(original_scan(r)) - set(removed_fixtures(r)))


def lockfile_marks(r):
    det = r.get('detect') or {}
    return sorted(det.get('facts', {}).get('lockfile_install_script_packages') or []) if det.get('kind') == 'npm' else []


def admission(r):
    """(admit_strict, admit_allow, why). Admitted = detection (static rows plus the installed-scripts row) sends it to the engine."""
    det = r.get('detect') or {}
    if det.get('decision') != 'engine':
        return False, False, det.get('reasons') or ['not run']
    strict, allow, others = D.scripts_row({n: [] for n in scripts_pkgs(r)})
    return (not strict), (not allow), others


def verdict_all(r):
    v = r.get('verdict') or {}
    fails = [k for k, x in v.items() if x.startswith('fail')]
    return (not fails), fails


def deps_check(r):
    """Check 1 of design section 5: S1 (nothing pnpm locked that the native lockfile does not name)
    and S2 (declared dependencies present at satisfying versions) on the engine tree; plus the
    read-only npm ls sanity (npm profile): engine rc must be 0 wherever native rc is 0."""
    s1, e = r.get('s1'), r.get('engine') or {}
    s2 = e.get('s2') or {}
    why = []
    if not s1:
        return False, ['no engine tree']
    if s1['only_pnpm']:
        why.append(f"S1 {s1['only_pnpm']} versions only in pnpm lock")
    if s2.get('missing') or s2.get('unsatisfied') or s2.get('error'):
        why.append('S2')
    nl, el = (r.get('native') or {}).get('npm_ls'), e.get('npm_ls')
    if nl and el and nl['rc'] == 0 and el['rc'] != 0:
        why.append('npm ls sanity rc' + str(el['rc']))
    return (not why), why


def mib(x):
    return '' if x is None else f'{x / MiB:,.1f}'


def main():
    host, repos, guard = load(sys.argv[1])
    out = []
    p = out.append
    t = host['tools']
    p(f"# NB1 summary (generated)\n\npnpm {t['pnpm_version']} (launcher sha256 `{t['pnpm_launcher_sha256']}`, native sha256 `{t['pnpm_native_sha256']}`), node {t['node']}, npm {t['npm']}, yarn {t['yarn']}. N = {host['n']}. Flags: `{' '.join(host['flags'])}`. Started {host['started']}.\n")
    p('## Detection and admission\n')
    p('| Label | Repo | Own | Lockfile | Static decision | Reasons | Packages needing install scripts (installed scan minus verified fixtures) | Outside allow-list | Admit (strict) | Admit (allow-list) | Root lifecycle scripts |')
    p('|---|---|---|---|---|---|---|---|---|---|---|')
    for r in repos:
        det = r.get('detect') or {}
        f = det.get('facts', {})
        sc = {'count': len(scripts_pkgs(r))} if r.get('native') else {}
        a, b, others = admission(r)
        p(f"| {r['label']} | {r.get('repo', r.get('name'))} | {'yes' if r.get('own') else ''} | {det.get('kind', '')} {det.get('lockfileVersion') or ''} | {det.get('decision', '')} | {', '.join(det.get('reasons', []))} | {sc.get('count', '')} | {', '.join(others) if isinstance(others, list) else ''} | {'yes' if a else 'no'} | {'yes' if b else 'no'} | {', '.join(f.get('root_lifecycle_scripts', []))} |")
    p('\n## Per-repository result (engine tree against native twin)\n')
    p('Pass = engine passes wherever native passes. `n/a` = fails natively or has no command. Dependencies = S1 (lockfile) and S2 (declared dependencies present at satisfying versions).\n')
    p('| Label | Repo | Admitted (allow-list) | Native install | Engine install (4 trees) | Deps S1 | Deps S2 | Build (native / engine) | Test (native / engine) | Start (native / engine) | npm ls (nat / eng) | Result |')
    p('|---|---|---|---|---|---|---|---|---|---|---|---|')
    rows = []
    for r in repos:
        if 'native' not in r:
            p(f"| {r['label']} | {r.get('repo', r.get('name'))} | no | not run | | | | | | | | {r.get('not_run') or r.get('harness_exception') or 'not run'} |")
            continue
        nat, eng = r['native'], r.get('engine') or {}
        nc = nat.get('checks') or {}
        ec = eng.get('checks') or {}

        def cell(k):
            n, e = nc.get(k), ec.get(k)
            f = lambda x: '-' if x is None else ('up' if x.get('up') else ('ok' if x['rc'] == 0 else f"rc{x['rc']}"))
            return f'{f(n)} / {f(e)}'
        s1 = r.get('s1')
        s1c = f"only pnpm {s1['only_pnpm']}, only native {s1['only_native']}" if s1 else ''
        e2 = eng.get('s2') or {}
        s2c = f"missing {len(e2.get('missing', []))}, unsatisfied {len(e2.get('unsatisfied', []))} of {e2.get('checked', '?')}" if e2 else ''
        steps = eng.get('steps') or []
        pub = eng.get('engine_added', {}).get('worktrees_published')
        ls = lambda x: '-' if not x else f"rc{x['rc']}/prob{x['problem_keywords']}/{'chg' if x['tree_changed'] else 'same'}"
        ok, fails = verdict_all(r) if r.get('verdict') else (None, [])
        dok, dwhy = deps_check(r) if r.get('verdict') else (None, [])
        if r.get('verdict') and not dok:
            fails = ['deps (' + '; '.join(dwhy) + ')'] + fails
            ok = False
        res = 'native install fails' if not nat.get('native_install_ok') else ('PASS' if ok else 'FAIL: ' + ', '.join(fails))
        adm = 'yes' if admission(r)[1] else 'no (' + ', '.join(r['detect']['reasons'] or ['scripts row']) + ')'
        p(f"| {r['label']} | {r.get('repo')} | {adm} | {'ok' if nat.get('native_install_ok') else 'rc' + str(nat['fetch_install']['rc'])} | {pub if pub is not None else ''} of 4 | {s1c} | {s2c} | {cell('build')} | {cell('test')} | {cell('start')} | {ls(nat.get('npm_ls'))} / {ls(eng.get('npm_ls'))} | {res} |")
        rows.append((r, ok))
    p('\n## Saving at N = 5 (free-space delta, store counted once, 64 MiB floor)\n')
    p('| Label | Repo | Plain, 4 added worktrees (MiB) | Engine, store + 4 trees (MiB) | Store allocated (MiB) | Saved at N=5 | Gap above floor | Multi-linked files | Staging path embeds (bin symlink / state file / package file) |')
    p('|---|---|---|---|---|---|---|---|---|')
    for r in repos:
        s = r.get('saving_n5')
        if not s:
            continue
        e = r['engine']
        emb = (e.get('steps') or [{}])[0].get('stage_path_embeds') or {}
        p(f"| {r['label']} | {r.get('repo')} | {mib(s['plain_added_bytes'])} | {mib(s['engine_added_bytes_store_once'])} | {mib(e.get('store_alloc_bytes'))} | {s['saved_fraction'] * 100:.1f}% | {'yes' if s['gap_above_floor'] else 'NO'} | {e.get('multilinked_files')} | {emb.get('bin_symlink')} / {emb.get('state_file')} / {emb.get('package_file')} |")
    p('\n## Resolution drift and layout differences\n')
    p('| Label | Repo | Lock: only pnpm | Lock: only native | Tree pkgs native / engine | Tree: only native | Tree: only engine | Bins only native | Bins only engine |')
    p('|---|---|---|---|---|---|---|---|---|')
    for r in repos:
        tc, s1 = r.get('tree_compare'), r.get('s1')
        if not tc:
            continue
        p(f"| {r['label']} | {r.get('repo')} | {s1['only_pnpm']} | {s1['only_native']} | {tc['native_pkgs']} / {tc['engine_pkgs']} | {tc['only_native']} | {tc['only_engine']} | {', '.join(tc['bins_only_native']) or '0'} | {', '.join(tc['bins_only_engine']) or '0'} |")
    p('\n## Install scripts (scripts were OFF in both arms)\n')
    p('Used for admission: the run\'s installed-tree scan minus verified bundled fixtures (scan-corrections.json). The npm lockfile marks are shown for comparison only: they are not the registered rule.\n')
    p('| Label | Repo | Packages needing scripts (used) | Names (used) | Removed: verified bundled fixtures | Lockfile marks (not used) |')
    p('|---|---|---|---|---|---|')
    for r in repos:
        if r.get('native') is None:
            continue
        used = scripts_pkgs(r)
        p(f"| {r['label']} | {r.get('repo')} | {len(used)} | {', '.join(used)} | {', '.join(removed_fixtures(r))} | {', '.join(lockfile_marks(r))} |")
    # ---- the go rule, as registered
    p('\n## Go / no-go (design section 5, thresholds fixed before the run)\n')
    admitted = [(r, ok) for r, ok in rows if admission(r)[1] and (r.get('native') or {}).get('native_install_ok')]
    admitted_strict = [(r, ok) for r, ok in rows if admission(r)[0] and (r.get('native') or {}).get('native_install_ok')]
    p(f"* Admitted (allow-list on): {', '.join(r['label'] for r, _ in admitted) or 'none'}. Admitted (strict scripts row): {', '.join(r['label'] for r, _ in admitted_strict) or 'none'}.")
    a_fail = [r['label'] for r, ok in admitted if not ok]
    caught = [r['label'] for r, ok in admitted if not ok and not deps_check(r)[0] and not verdict_all(r)[1]]
    p(f"* Admitted repositories failing only check 1 (a failure the spine's own S1, S2 or npm ls sanity would catch and fall back on): {', '.join(caught) or 'none'}")
    p(f"* (a) every admitted repository that passes natively passes all four on the engine tree: **{'YES' if not a_fail else 'NO'}**" + (f" (failing: {', '.join(a_fail)})" if a_fail else ''))
    for prof in ('npm', 'yarn-classic'):
        have = [r['label'] for r, ok in admitted if ok and (r['detect']['kind'] == prof) and not (r.get('engine') or {}).get('skipped')]
        p(f"* (a2) profile `{prof}`: admitted repositories passing all four: {', '.join(have) or 'none'} -> **{'ok' if have else 'DROP the profile from the spine'}**")
    big = [r['label'] for r, _ in admitted if (r.get('saving_n5') or {}).get('saved_fraction', 0) >= 0.5 and r['saving_n5']['gap_above_floor']]
    p(f"* (b) saving at N=5 at least 50% on at least 2 admitted repositories: {', '.join(big) or 'none'} -> **{'YES' if len(big) >= 2 else 'NO'}**")
    fired = any((r.get('engine') or {}).get('guard_fired') for r in repos)
    p(f"* (c) the real-store read-back guard fired: **{'YES' if fired else 'never'}**. Default-store stat guard: {', '.join('unchanged' if g['unchanged'] else 'CHANGED ' + ','.join(g['changed']) for g in guard) or 'not recorded'}.")
    print('\n'.join(out))


if __name__ == '__main__':
    main()
