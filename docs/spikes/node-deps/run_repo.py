"""SPIKE-NODE driver: one repo class at a time, in one isolated image.

usage: TPND_SRC=<path of the original, read only> python3 -I run_repo.py <R-label> <npm|pnpm|yarn|bun> [flow,...]

The source path comes from the environment so it is never written down. The
original is only read by `git clone --depth 1 --no-local` (git reads the object
store); nothing is built or installed there. Output: data/<label>.json with
counts and bytes only.
"""
import hashlib, json, os, shutil, signal, subprocess, sys, time
from pathlib import Path
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lib, pmlib
from pmlib import Ctx

OTHER_NODE_BIN = str(Path.home() / '.local/share/fnm/node-versions/v22.21.1/installation/bin')
DATA = Path(__file__).resolve().parent / 'data'


def dep_manifest(ctx, wt):
    m = {}
    for d in ctx.dep_dirs(wt):
        rel = os.path.relpath(d, wt)
        for k, v in lib.manifest(d).items():
            m[f'{rel}/{k}'] = v
    return m


def files_identical_opportunity(ctx, wt_a, wt_b, ma, mb):
    """M4a: bytes of wt_b that a hash-verified swap against wt_a could free."""
    ident, ident_bytes, non, non_bytes = [], 0, 0, 0
    for k, v in mb.items():
        if v[0] != 'f':
            continue
        a = ma.get(k)
        if a and a[0] == 'f' and a[3] == v[3]:
            ident.append(k)
            ident_bytes += v[2]
        else:
            non += 1
            non_bytes += v[2]
    blocks, bad = set(), 0
    for k in ident:
        b = lib.file_blocks(str(wt_b / k))
        if b is None:
            bad += 1
        else:
            blocks |= b
    dirs = tuple(d + '/' for d in ctx.dep_dirs(wt_b))
    others, _, _, _ = lib.scan_blocks(str(ctx.root), skip_under=dirs)
    return {'identical_files': len(ident), 'identical_logical_bytes': ident_bytes, 'nonidentical_files': non,
            'nonidentical_logical_bytes': non_bytes, 'unmapped_identical': bad,
            'reclaimable_bytes': len(blocks - others) * lib.BLK}


def baseline_and_seed(ctx, reps=3, base_kwargs=None, tag='baseline'):
    R = {}
    base_kwargs = base_kwargs or {}
    # prime: fills the image-local cache / store from lockfile-pinned packages (network)
    w = ctx.wt('prime')
    r = ctx.install(w, offline=False)
    ctx.records.append({'label': ctx.label, 'tag': 'prime', **r})
    ctx.rm(w)
    for k in range(1, reps + 1):
        w = ctx.wt(f'b{k}')
        f0 = ctx.img.free()
        r = ctx.install(w, **base_kwargs)
        rec = ctx.measure(f'{tag}', w, f0, {'rep': k, 'install': r})
        R[f'b{k}'] = w
    return R


def m1(ctx, b1, b2, reps=3, deep_check=True):
    out = {}
    key = pmlib.seed_key(ctx, b1)
    v_base = ctx.verify(b1)
    ctx.ref_verdict = v_base
    v_b2 = ctx.verify(b2)
    ctx.records.append({'label': ctx.label, 'tag': 'verify_fresh_install', **v_base,
                        'resolve': ctx.resolve_check(b1),
                        'second_fresh_install_same_verdict': ctx.core(v_b2) == ctx.core(v_base)})
    time.sleep(6.0)  # the quiet rule: nothing under the tree may have changed in the last 5 s
    ok, why = pmlib.capture_seed(ctx, b1, key)
    ctx.records.append({'label': ctx.label, 'tag': 'seed_capture', 'accepted': ok, 'reason': why,
                        'key_fields': sorted(k for k in key if k != 'hash')})
    if not ok:
        return None
    seed_hash = key['hash']
    # merkle of the seed, so a deep check can detect content corruption
    sd = ctx.tadpole / 'seeds' / seed_hash
    ms = lib.manifest(sd / 'tree')
    merkle = hashlib.sha256(json.dumps(sorted((k, v) for k, v in ms.items()), default=str).encode()).hexdigest()
    meta = json.loads((sd / 'complete.json').read_text())
    meta['merkle'] = merkle
    (sd / 'complete.json').write_text(json.dumps(meta))
    clones = []
    for k in range(1, reps + 1):
        w = ctx.wt(f's{k}')
        f0 = ctx.img.free()
        accepted, reason = pmlib.materialize(ctx, seed_hash, w, pmlib.seed_key(ctx, w))
        rec = ctx.measure('m1_clone', w, f0, {'rep': k, 'accepted': accepted, 'reason': reason,
                                              'git': ctx.git_state(w), 'resolve': ctx.resolve_check(w)})
        clones.append(w)
    s1 = clones[0]
    # equivalence: clone vs an independent fresh install (b2), and clone vs its own source (b1)
    m_s1 = dep_manifest(ctx, s1)
    m_b1 = dep_manifest(ctx, b1)
    m_b2 = dep_manifest(ctx, b2)
    ctx.records.append({'label': ctx.label, 'tag': 'equiv_clone_vs_source', **lib.diff_manifests(m_s1, m_b1)})
    ctx.records.append({'label': ctx.label, 'tag': 'equiv_clone_vs_fresh_install', **lib.diff_manifests(m_s1, m_b2)})
    ctx.records.append({'label': ctx.label, 'tag': 'equiv_fresh_vs_fresh', **lib.diff_manifests(m_b1, m_b2)})
    ctx.records.append({'label': ctx.label, 'tag': 'abs_path_embeds_in_seed_tree',
                        **lib.count_path_embeds(str(sd / 'tree' / 'node_modules'), [str(b1)])})
    ctx.records.append({'label': ctx.label, 'tag': 'abs_path_embeds_in_clone_tree_pointing_at_seed_source',
                        **lib.count_path_embeds(ctx.dep_dirs(s1)[0], [str(b1)])})
    ctx.records.append({'label': ctx.label, 'tag': 'abs_path_embeds_in_fresh_tree',
                        **lib.count_path_embeds(ctx.dep_dirs(b2)[0], [str(b2)])})
    ctx.records.append({'label': ctx.label, 'tag': 'end_artefacts_on_fresh_install',
                        'ok': pmlib.end_artefacts_ok(ctx, b1)})
    # did the PM's own check mutate the clone?
    m_s1b = dep_manifest(ctx, s1)
    ctx.records.append({'label': ctx.label, 'tag': 'clone_mutated_by_pm_check', **lib.diff_manifests(m_s1, m_s1b)})
    ctx.records.append({'label': ctx.label, 'tag': 'verify_clone', **ctx.verify(s1)})
    # M4a: identical-bytes opportunity b2 against b1
    ctx.records.append({'label': ctx.label, 'tag': 'm4a_opportunity_b2_vs_b1',
                        **files_identical_opportunity(ctx, b1, b2, m_b1, m_b2)})
    return {'seed_hash': seed_hash, 'm_b1': m_b1, 'm_b2': m_b2, 'merkle': merkle}


def faults(ctx, b1, seed_hash, key):
    """C5: every case below must end in 'refused' (or be named as undetected)."""
    res = []
    real_tadpole = ctx.tadpole
    sd = real_tadpole / 'seeds' / seed_hash

    def rec(name, refused, reason):
        res.append({'label': ctx.label, 'tag': 'fault', 'case': name, 'refused': refused, 'reason': reason})

    # F1 marker missing
    mk = sd / 'complete.json'
    mk.rename(sd / 'complete.json.off')
    w = ctx.wt('f1')
    ok, why = pmlib.materialize(ctx, seed_hash, w, pmlib.seed_key(ctx, w))
    mk = (sd / 'complete.json.off').rename(sd / 'complete.json')
    rec('marker_missing', not ok, why)
    ctx.rm(w)
    # F2 lockfile changed by one byte
    w = ctx.wt('f2')
    lf = w / pmlib.LOCKFILES[ctx.pm]
    lf.write_bytes(lf.read_bytes() + b'\n')
    ok, why = pmlib.materialize(ctx, seed_hash, w, pmlib.seed_key(ctx, w))
    rec('lockfile_one_byte', not ok, why)
    ctx.rm(w)
    # F3 node version differs (an already-installed fnm version, only run for --version)
    if os.path.isdir(OTHER_NODE_BIN):
        w = ctx.wt('f3')
        k3 = pmlib.seed_key(ctx, w, node_bin_dir=OTHER_NODE_BIN)
        ok, why = pmlib.materialize(ctx, seed_hash, w, k3)
        rec('node_version_differs', not ok, why)
        ctx.rm(w)
    # F4 PM version differs
    w = ctx.wt('f4')
    k4 = pmlib.seed_key(ctx, w, pm_version='0.0.0-other')
    ok, why = pmlib.materialize(ctx, seed_hash, w, k4)
    rec('pm_version_differs', not ok, why)
    ctx.rm(w)
    # F5 partial install: kill the PM mid-run, then try to capture it as a seed
    w = ctx.wt('f5')
    env = ctx.env_for(ctx.pm)
    cmd = {'npm': ['npm', 'ci', '--ignore-scripts', '--no-audit', '--no-fund', '--offline'],
           'pnpm': ctx.pm_cmd('pnpm') + ['install', '--frozen-lockfile', '--ignore-scripts', '--offline'],
           'yarn': ctx.pm_cmd('yarn') + ['install', '--frozen-lockfile', '--ignore-scripts', '--offline',
                                         '--non-interactive'],
           'bun': ['bun', 'install', '--frozen-lockfile', '--ignore-scripts', '--offline']}[ctx.pm]
    p = subprocess.Popen(['nice', '-n', '10'] + cmd, cwd=w, env=env, stdout=subprocess.DEVNULL,
                         stderr=subprocess.DEVNULL, start_new_session=True)
    time.sleep(3.0 if ctx.pm in ('npm', 'yarn') else 0.8)
    finished_before_kill = p.poll() is not None
    try:
        os.killpg(p.pid, signal.SIGKILL)
    except (ProcessLookupError, PermissionError):
        pass
    p.wait()
    time.sleep(6.0)
    started = bool(ctx.dep_dirs(w))
    ctx.tadpole = ctx.root / 'tadpole-f5'
    ctx.tadpole.mkdir(exist_ok=True)
    ok, why = pmlib.capture_seed(ctx, w, pmlib.seed_key(ctx, w))
    ctx.tadpole = real_tadpole
    res.append({'label': ctx.label, 'tag': 'fault', 'case': 'partial_install_killed',
                'refused': not ok, 'reason': why, 'tree_existed_when_killed': started, 'pm_finished_before_kill': finished_before_kill})
    ctx.rm(w)
    # F6 corrupted seed: (a) a package folder removed; (b) one file's bytes flipped, same size
    for case in ('seed_package_removed', 'seed_file_bytes_flipped'):
        alt = ctx.root / f'tadpole-{case}' / 'seeds' / seed_hash
        alt.parent.mkdir(parents=True, exist_ok=True)
        lib.clonefile(sd, alt)
        tree = alt / 'tree'
        first_nm = next(tree.rglob('node_modules'))
        if case == 'seed_package_removed':
            victim = next(p for p in sorted(first_nm.iterdir()) if p.is_dir() and not p.name.startswith('.')
                          and not p.is_symlink())
            shutil.rmtree(victim)
        else:
            victim = None
            for dp, dns, fns in os.walk(first_nm):
                for fn in fns:
                    pth = Path(dp) / fn
                    if pth.is_file() and not pth.is_symlink() and pth.stat().st_size > 64 and \
                       fn.endswith(('.js', '.json', '.md', '.ts')):
                        victim = pth
                        break
                if victim:
                    break
            data = bytearray(victim.read_bytes())
            data[10] ^= 0x01
            os.chmod(victim, 0o644)
            tmp = victim.with_name(victim.name + '.tmp')
            tmp.write_bytes(bytes(data))
            os.replace(tmp, victim)
        w = ctx.wt('f6')
        ctx.tadpole = alt.parent.parent
        ok, why = pmlib.materialize(ctx, seed_hash, w, pmlib.seed_key(ctx, w))
        shallow = (ok, why)
        if ok:
            # shallow check accepted; would a deep check (manifest hash recorded at capture) refuse?
            ms = lib.manifest(alt / 'tree')
            merkle = hashlib.sha256(json.dumps(sorted((k, v) for k, v in ms.items()), default=str).encode()
                                    ).hexdigest()
            real = json.loads((sd / 'complete.json').read_text()).get('merkle')
            res.append({'label': ctx.label, 'tag': 'fault', 'case': case + '_deep_check',
                        'refused': merkle != real, 'reason': 'merkle_mismatch' if merkle != real else 'merkle_equal'})
        ctx.tadpole = real_tadpole
        res.append({'label': ctx.label, 'tag': 'fault', 'case': case + '_shallow_pm_check',
                    'refused': not shallow[0], 'reason': shallow[1]})
        ctx.rm(w)
        shutil.rmtree(alt.parent.parent, ignore_errors=True)
    # F7 a writer touched the tree a moment ago
    victim = next(Path(b1 / 'node_modules').iterdir())
    os.utime(victim)
    ctx.tadpole = ctx.root / 'tadpole-f7'
    ctx.tadpole.mkdir(exist_ok=True)
    ok, why = pmlib.capture_seed(ctx, b1, pmlib.seed_key(ctx, b1))
    ctx.tadpole = real_tadpole
    rec('writer_recently_active', not ok, why)
    # F8 an absolute symlink inside the tree
    w = ctx.wt('f8')
    lib.clonefile(b1 / 'node_modules', w / 'node_modules')
    os.symlink('/private/tmp', w / 'node_modules' / '.tpnd_abs_link')
    ctx.tadpole = ctx.root / 'tadpole-f8'
    ctx.tadpole.mkdir(exist_ok=True)
    ok, why = pmlib.capture_seed(ctx, w, pmlib.seed_key(ctx, w), quiet_secs=0)
    ctx.tadpole = real_tadpole
    rec('absolute_symlink_in_tree', not ok, why)
    ctx.rm(w)
    ctx.records.extend(res)
    return res


def pnpm_arms(ctx):
    """M0/M2 for a pnpm repo: import methods, per-process env only, cross-volume control, .npmrc precedence."""
    for method in ('clone', 'hardlink', 'copy'):
        for k in range(1, 4):
            w = ctx.wt(f'pm-{method}-{k}')
            f0 = ctx.img.free()
            r = ctx.install(w, method=method)
            ctx.measure(f'm0_pnpm_{method}', w, f0, {'rep': k, 'install': r,
                                                     'hardlinked_files': count_multilinked(w)})
    # the default arm already ran as `baseline`; check what pnpm itself reports as effective
    # cross-volume control: the store sits on the boot volume, the worktree on the image
    xs = Path('/private/tmp') / f'tpnd77-xvol-{os.getpid()}'
    xs.mkdir()
    try:
        w = ctx.wt('pm-xvol-prime')
        ctx.install(w, offline=False, store=xs)
        ctx.rm(w)
        w = ctx.wt('pm-xvol')
        f0 = ctx.img.free()
        r = ctx.install(w, store=xs)
        ctx.measure('m0_pnpm_store_on_other_volume', w, f0, {'install': r})
    finally:
        shutil.rmtree(xs, ignore_errors=True)
    # precedence: repo .npmrc says hardlink, process env says clone (scratch worktree, never the original)
    w = ctx.wt('pm-npmrc')
    (w / '.npmrc').write_text('package-import-method=hardlink\n')
    f0 = ctx.img.free()
    r = ctx.install(w, method='clone')
    ctx.measure('m2_env_clone_over_npmrc_hardlink', w, f0, {'install': r, 'hardlinked_files': count_multilinked(w)})


def count_multilinked(wt):
    n = 0
    for d in os.listdir(wt):
        pass
    for dp, dns, fns in os.walk(os.path.join(wt, 'node_modules'), followlinks=False):
        for f in fns:
            try:
                if os.lstat(os.path.join(dp, f)).st_nlink > 1:
                    n += 1
            except OSError:
                pass
    return n


def bun_arms(ctx):
    for k in range(1, 4):
        w = ctx.wt(f'bun-copyfile-{k}')
        f0 = ctx.img.free()
        r = ctx.install(w, backend='copyfile')
        ctx.measure('m0_bun_copyfile', w, f0, {'rep': k, 'install': r})


def m3(ctx, b1, mb1):
    """pnpm as a hidden engine for a non-pnpm repo, built on a scratch worktree
    (the repo's own worktree is never touched)."""
    pn = ctx.pm_cmd('pnpm')
    out = {}
    for variant, linker in (('hoisted', 'hoisted'), ('isolated', None)):
        w = ctx.wt(f'm3-{variant}')
        extra = {'npm_config_node_linker': linker} if linker else {}
        env = ctx.env_for('pnpm', extra)
        r, _ = lib.sh(pn + ['import'], w, env)
        r.pop('s', None)
        haslock = (w / 'pnpm-lock.yaml').exists()
        if not haslock and (w / 'package.json').exists():
            pj = json.loads((w / 'package.json').read_text())
            ws = pj.get('workspaces')
            if isinstance(ws, dict):
                ws = ws.get('packages')
            if ws:
                (w / 'pnpm-workspace.yaml').write_text('packages:\n' + ''.join(f"  - '{p}'\n" for p in ws))
                r2, _ = lib.sh(pn + ['import'], w, env)
                r2.pop('s', None)
                r = {'first': r, 'with_generated_workspace_file': r2}
                haslock = (w / 'pnpm-lock.yaml').exists()
        rec = {'label': ctx.label, 'tag': f'm3_{variant}_import', 'import': r, 'lockfile_created': haslock}
        ctx.records.append(rec)
        if not haslock:
            ctx.rm(w)
            continue
        f0 = ctx.img.free()
        ri, _ = lib.sh(pn + ['install', '--ignore-scripts', '--frozen-lockfile'], w, env)
        ri.pop('s', None)
        ctx.measure(f'm3_{variant}_install', w, f0, {'install': ri})
        if not ctx.dep_dirs(w):
            ctx.rm(w)
            continue
        inv_a = pmlib.package_inventory(b1 / 'node_modules')
        inv_b = pmlib.package_inventory(w / 'node_modules')
        ta, tb = pmlib.top_level(b1), pmlib.top_level(w)
        ba, bb = pmlib.bin_set(b1), pmlib.bin_set(w)
        ctx.records.append({'label': ctx.label, 'tag': f'm3_{variant}_vs_{ctx.pm}_tree',
                            'inventory': pmlib.inventory_diff(inv_a, inv_b),
                            'top_level_only_users_pm': len(ta - tb), 'top_level_only_pnpm': len(tb - ta),
                            'top_level_common': len(ta & tb), 'bin_only_users_pm': len(ba - bb),
                            'bin_only_pnpm': len(bb - ba), 'bin_common': len(ba & bb),
                            'users_pm_hidden_lockfile_in_pnpm_tree': (w / 'node_modules/.package-lock.json').exists(),
                            'resolve': ctx.resolve_check(w)})
        if ctx.pm == 'npm':
            v = ctx.verify(w, 'npm')
            ctx.records.append({'label': ctx.label, 'tag': f'm3_{variant}_npm_check_on_pnpm_tree', **v})
        if variant == 'hoisted':
            mw = dep_manifest(ctx, w)
            shas_w = {v[3] for v in mw.values() if v[0] == 'f'}
            n = nb = hit = hitb = 0
            for k, v in mb1.items():
                if v[0] == 'f':
                    n += 1; nb += v[2]
                    if v[3] in shas_w:
                        hit += 1; hitb += v[2]
            ctx.records.append({'label': ctx.label, 'tag': 'm4b_file_overlap_users_tree_in_pnpm_tree',
                                'users_files': n, 'users_bytes': nb, 'files_present_in_pnpm_tree': hit,
                                'bytes_present_in_pnpm_tree': hitb, 'diff_same_path': lib.diff_manifests(mb1, mw)})
        ctx.rm(w)
    return out


def main():
    label, pm = sys.argv[1], sys.argv[2]
    flows = sys.argv[3].split(',') if len(sys.argv) > 3 else ['base', 'm1', 'faults']
    src = os.environ['TPND_SRC']
    forbidden = [Path(src).name, str(Path(src).parent)]
    t_start = time.strftime('%Y-%m-%d')
    with lib.Image(label.lower(), '24g') as img:
        ctx = Ctx(img, label, pm, src).setup()
        ctx.records.append({'label': label, 'tag': 'env', 'pm': pm, 'pm_version': pmlib.tool_version(pm),
                            'node': pmlib.node_version(), 'free_at_start': img.free(), 'date': t_start})
        R = baseline_and_seed(ctx)
        info = m1(ctx, R['b1'], R['b2'])
        if 'faults' in flows and info:
            key = pmlib.seed_key(ctx, R['b1'])
            faults(ctx, R['b1'], info['seed_hash'], key)
        if 'arms' in flows and pm == 'pnpm':
            pnpm_arms(ctx)
        if 'arms' in flows and pm == 'bun':
            bun_arms(ctx)
        if 'm3' in flows and pm in ('npm', 'yarn') and info:
            m3(ctx, R['b1'], info['m_b1'])
        out = {'label': label, 'pm': pm, 'records': ctx.records}
        lib.leak_check(out, forbidden)
        lib.write_json(DATA / (os.environ.get('TPND_OUT') or f'{label}.json'), out)
    print('done', label, len(ctx.records), 'records')


if __name__ == '__main__':
    main()
