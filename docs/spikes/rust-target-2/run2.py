"""SPIKE-RUST-2 runner: one repository, one pair (one fresh image), one run.

    python3 -I docs/spikes/rust-target-2/run2.py <T|P|R8|FX> <pair 1|2> <out-dir>

Variants D (debug), I (debug, CARGO_INCREMENTAL=0), R (release); order D,I,R in
pair 1 and R,I,D in pair 2. Trees per variant: a (cold, the seed), u/l/c
(seeded: no edit, leaf edit, core edit). D adds S4, the source checks, the
hazard probes, the plain S4 reference and the source-removed check. Pass lines:
docs/gates/evidence/rust-target-2.md section 0.10. No retries.
"""
import os, shutil, sys, time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
import t2lib as t2
lib = t2.lib

JOBS, MIB = 4, 1 << 20
PRIV = t2.PRIV


def wait_for_load(limit_s=600):
    if os.environ.get('TPRT_DRYRUN') == '1':
        return {'dry_run': True, 'load1_at_start': round(lib.load1(), 1)}
    t0, seen = time.monotonic(), []
    while True:
        l = lib.load1()
        seen.append(round(l, 1))
        if l <= 8 or time.monotonic() - t0 > limit_s:
            return {'waited_s': round(time.monotonic() - t0), 'load1_readings': seen[::max(1, len(seen) // 12)] + seen[-1:],
                    'ok_at_start': l <= 8, 'load1_at_start': round(l, 1)}
        time.sleep(30)


class Run:
    def __init__(self, spec, pair, tc, out_dir):
        self.spec, self.pair, self.tc, self.out = spec, pair, tc, Path(out_dir)
        self.anon = t2.Anon(spec['anon'])
        self.rec = {'label': spec['label'], 'pair': pair, 'stages': {}, 'variants': {}, 'probes': {}, 'checks': {}}
        self.units_keep = {}

    # ---- plumbing
    def stage(self, name):
        run = self

        class Ctx:
            def __enter__(s):
                s.f0, s.t0 = run.img.free(), time.monotonic()
                return s

            def __exit__(s, *a):
                f1 = run.img.free()
                run.rec['stages'][name] = {'delta_bytes': s.f0 - f1, 'delta_mib': round((s.f0 - f1) / MIB, 1),
                                           'wall_s': round(time.monotonic() - s.t0), 'load1_end': round(lib.load1(), 1)}
                print(f"  [{run.spec['label']}{run.pair}] {name}: {run.rec['stages'][name]['delta_mib']} MiB, "
                      f"{run.rec['stages'][name]['wall_s']} s", flush=True)
        return Ctx()

    def mib(self, name):
        return self.rec['stages'][name]['delta_mib']

    def env(self, var):
        extra = dict(t2.RUNNER_ENV)
        if var == 'I':
            extra['CARGO_INCREMENTAL'] = '0'
        return lib.cargo_env(self.mnt, self.tc, JOBS, extra=extra)

    def flags(self, var):
        return ['--release'] if var == 'R' else []

    def prof_dir(self, wt, var):
        return Path(wt) / 'target' / ('release' if var == 'R' else 'debug')

    def cargo(self, args, cwd, var, tag, timeout=2700):
        return lib.run_cmd([str(self.tc / 'bin' / 'cargo')] + args, cwd, self.env(var), self.prof, self.logs, tag, timeout)

    def add_wt(self, name, edit=None):
        p = self.wt / name
        lib.git(['worktree', 'add', '-q', '--detach', str(p), 'HEAD'], cwd=self.src)
        if edit:
            self.apply_edit(p, edit)
        return p

    def apply_edit(self, wt, which):
        f = Path(wt) / self.spec['leaf_file' if which == 'leaf' else 'core_file']
        with open(f, 'a') as fh:
            fh.write(t2.edit_text(which))

    # ---- one tree: S1, S2, S3
    def build12(self, wt, var, tag):
        recs, units, rc = [], [], 0
        for s in ('s1', 's2'):
            args = self.spec[s] + self.flags(var) + ['--locked', '--offline', '--message-format=json']
            with self.stage(f'{tag}.{s}'):
                r = self.cargo(args, wt, var, f'{tag}-{s}')
            u, b = t2.parse_units(r['out'])
            units += u
            recs.append({'cmd': s, 'rc': r['rc'], 'cpu_s': r['cpu_s'], 'wall_s': r['wall_s'], 'build_scripts_msgs': b,
                         'flags': lib.stderr_flags(r['err'])})
            rc = rc or r['rc']
            if r['rc']:
                break
        return {'rc': rc, 'cpu_s': round(sum(x['cpu_s'] for x in recs), 1), 'wall_s': round(sum(x['wall_s'] for x in recs), 1),
                'cmds': recs}, units

    def s3(self, wt, var, tag):
        args = self.spec['s3'] + self.flags(var) + ['--locked', '--offline']
        with self.stage(f'{tag}.s3'):
            r = self.cargo(args, wt, var, f'{tag}-s3', 1800)
        res = {'rc': r['rc'], 'cpu_s': r['cpu_s'], 'wall_s': r['wall_s']}
        res.update(t2.parse_tests(r['out']))
        return res

    def s3b(self, wt, var, tag):
        out = []
        for i, args in enumerate(self.spec.get('s3b') or []):
            with self.stage(f'{tag}.s3b{i}'):
                r = self.cargo(args + self.flags(var) + ['--locked', '--offline'], wt, var, f'{tag}-s3b{i}', 600)
            d = {'rc': r['rc'], 'cpu_s': r['cpu_s'], 'wall_s': r['wall_s'], 'compiling_lines': lib.stderr_flags(r['err'])['compiling_lines']}
            d.update(t2.parse_tests(r['out']))
            out.append(d)
        return out

    def bin_checks(self, units, wt, tag):
        out = {}
        scratch = self.mnt / 'scratch'
        scratch.mkdir(exist_ok=True)
        seen = set()
        for x in units:
            e = x.get('executable')
            if x['class'] == 'path' and 'bin' in x['kind'].split(',') and not x['test'] and e and os.path.isfile(e) \
                    and e not in seen:
                seen.add(e)
                r = lib.run_cmd([e, '--version'], scratch, self.env('D'), self.prof, self.logs, f'{tag}-bin-{len(seen)}', 20,
                                nice=False)
                txt = (Path(r['out']).read_text(errors='replace') + Path(r['err']).read_text(errors='replace'))
                txt = txt.replace(str(wt), '<wt>').replace(str(self.mnt), '<mnt>')
                out[self.anon(x['target'])] = {'rc': r['rc'], 'out_sha256': t2.hashlib.sha256(txt.encode()).hexdigest()[:16]}
        return out

    def facts(self, units):
        f = t2.unit_facts(units, self.anon)
        return t2.public_facts(f, self.anon), f

    def tree(self, var, name, wt, edited=None, record=None, seed_target=None):
        tag = f'{var}.{name}'
        res = {'edited': edited, 'seeded': record is not None}
        with self.stage(f'{tag}.cost'):
            if record is not None:
                with self.stage(f'{tag}.carry_clone'):
                    res['carry'] = t2.after_clone(wt, record)
                    lib.clonefile(seed_target, wt / 'target')
                res['build_dir_before'] = t2.build_dir_manifest(self.prof_dir(wt, var))
            b, units = self.build12(wt, var, tag)
            if record is not None:
                res['build_dir_unchanged'] = t2.build_dir_manifest(self.prof_dir(wt, var)) == res['build_dir_before']
                res.pop('build_dir_before')
            res['s12'] = b
            res['s3'] = self.s3(wt, var, tag)
        res['cost_mib'] = self.mib(f'{tag}.cost')
        if var == 'D' and self.spec.get('s3b'):
            res['s3b'] = self.s3b(wt, var, tag)
        pub, raw = self.facts(units)
        res['units'] = pub
        res['_raw'] = raw
        if edited:
            pkg = self.spec['leaf_pkg' if edited == 'leaf' else 'core_pkg']
            res['edit_pkg_units'] = t2.pkg_unit_rebuilt(units, pkg)
            res['marker'] = t2.marker_found(units, pkg, edited)
        res['rebuilt_pkgs'] = sorted({self.anon(k.split('@')[0]) for k in raw['_rebuilt_set']})
        res['bins'] = self.bin_checks(units, wt, tag)
        res['git_status'] = self.gitstatus(wt)
        self.units_keep[tag] = [{'class': x['class'], 'pkg': self.anon(x['pkg'].split('@')[0]) if x['class'] == 'path' else '',
                                 'target': self.anon(x['target']) if x['class'] == 'path' else '',
                                 'kind': x['kind'], 'test': x['test'], 'fresh': x['fresh']} for x in units]
        if name == 'a':
            res['alloc'] = lib.alloc_split(wt / 'target')
        return res, units

    def gitstatus(self, wt):
        lines = lib.git(['status', '--porcelain', '--ignored'], cwd=wt).stdout.splitlines()
        keep = lambda p: p if (not self.spec['anon'] or p.startswith('target')) else '<file>'
        return {'lines': len(lines), 'entries': sorted({l[:2] + ' ' + keep(l[3:]) for l in lines})[:10]}

    # ---- a variant
    def variant(self, var):
        spec, V = self.spec, {}
        self.rec['variants'][var] = V
        print(f"== {spec['label']}{self.pair} variant {var}", flush=True)
        with self.stage(f'{var}.a.worktree_add'):
            a = self.add_wt(f'{var}-a')
        V['a'], ua = self.tree(var, 'a', a)
        V['worktree_add_mib'] = self.mib(f'{var}.a.worktree_add')
        record = t2.seed_record(a, self.prof_dir(a, var))
        ok, why = t2.seed_ok(a, record)
        V['seed'] = {'files': len(record['files']), 'invoked_timestamps': record['invoked_timestamps'], 'seed_ok': ok, 'reason': why}
        seed_target = a / 'target'
        if not ok or V['a']['s12']['rc']:
            V['aborted'] = 'seed refused or cold build failed'
            return
        man_before = lib.manifest_hash(seed_target) if var == 'D' else None
        arms = {}
        for name, which in (('u', None), ('l', 'leaf'), ('c', 'core')):
            w = self.add_wt(f'{var}-{name}', edit=which)
            V[name], _u = self.tree(var, name, w, edited=which, record=record, seed_target=seed_target)
            arms[name] = w
            if name == 'u':
                V[name]['git_diff_empty'] = lib.git(['diff', '--quiet'], cwd=w, check=False).returncode == 0
        if var != 'D':
            return
        # ---- D extras
        u = arms['u']
        self.path_probes_a(a, arms, V)
        self.path_probe_b_seeded(u, V)
        self.apply_edit(u, 'leaf')
        with self.stage('D.u.s4'):
            b, us4 = self.build12(u, 'D', 'D.u-s4')
        pub, raw = self.facts(us4)
        V['s4_u'] = {'s12': b, 'cost_mib': self.mib('D.u.s4'), 'units': pub, 'rebuilt_pkgs': sorted({self.anon(k.split('@')[0]) for k in raw['_rebuilt_set']}),
                     'edit_pkg_units': t2.pkg_unit_rebuilt(us4, spec['leaf_pkg']), 'marker': t2.marker_found(us4, spec['leaf_pkg'], 'leaf'),
                     '_raw': raw}
        man_after_arms = lib.manifest_hash(seed_target)
        self.probes(a, record, seed_target)
        man_after_probes = lib.manifest_hash(seed_target)
        bv, uv = self.build12(a, 'D', 'D.a-verify')
        pv, rv = self.facts(uv)
        man_after_verify = lib.manifest_hash(seed_target)
        self.rec['checks']['source'] = {'manifest_before': man_before, 'manifest_after_arms': man_after_arms,
                                        'manifest_after_probes': man_after_probes, 'manifest_after_verify': man_after_verify,
                                        'unchanged_after_arms': man_before == man_after_arms,
                                        'unchanged_after_probes': man_before == man_after_probes,
                                        'unchanged_after_verify': man_before == man_after_verify,
                                        'verify_rc': bv['rc'], 'verify_units': pv}
        self.path_probe_b_reference(a, V)
        # plain S4 reference on the seed itself (last, it changes the seed)
        ref = {}
        for which in ('leaf', 'core'):
            self.apply_edit(a, which)
            with self.stage(f'D.a.s4_{which}'):
                b, ux = self.build12(a, 'D', f'D.a-s4-{which}')
            p_, r_ = self.facts(ux)
            ref[which] = {'s12': b, 'cost_mib': self.mib(f'D.a.s4_{which}'), 'units': p_, '_raw': r_,
                          'rebuilt_pkgs': sorted({self.anon(k.split('@')[0]) for k in r_['_rebuilt_set']}),
                          'edit_pkg_units': t2.pkg_unit_rebuilt(ux, spec['leaf_pkg' if which == 'leaf' else 'core_pkg'])}
        V['plain_s4'] = ref
        # source removed: cargo clean of the seed, then the clones still build with 0 rebuilds
        cl = self.cargo(['clean'], a, 'D', 'D.a-clean', 600)
        after = {}
        for name in ('u', 'l', 'c'):
            b, uc = self.build12(arms[name], 'D', f'D.{name}-afterclean')
            pc, rc_ = self.facts(uc)
            after[name] = {'rc': b['rc'], 'units': pc, 'rebuilt': pc['path_rebuilt'] + pc['registry_rebuilt'] + pc['other_rebuilt']}
        V['source_removed'] = {'clean_rc': cl['rc'], 'after': after}

    # ---- compile-time path probes (addendum 2): L13 (a), L14 (b)
    def path_probes_a(self, a, arms, V):
        away = a.parent / (a.name + '.away')
        os.rename(a, away)
        try:
            res = {}
            for name in ('u', 'l', 'c'):
                res[name] = {'s3': self.s3(arms[name], 'D', f'D.{name}-srcaway'),
                             's3b': self.s3b(arms[name], 'D', f'D.{name}-srcaway')}
        finally:
            os.rename(away, a)
        V['source_away'] = res

    def _with_data_change(self, wt, fn):
        f = Path(wt) / self.spec['data_file']
        st = f.stat()
        orig = f.read_bytes()
        f.write_bytes(b'{}')
        try:
            return fn()
        finally:
            f.write_bytes(orig)
            os.utime(f, ns=(st.st_atime_ns, st.st_mtime_ns))

    def path_probe_b_seeded(self, u, V):
        if not self.spec.get('data_file'):
            V['data_probe_u'] = None
            return
        V['data_probe_u'] = self._with_data_change(u, lambda: self.s3b(u, 'D', 'D.u-datachange'))

    def path_probe_b_reference(self, a, V):
        if not self.spec.get('data_file'):
            V['data_probe_ref'] = None
            return
        V['data_probe_ref'] = self._with_data_change(a, lambda: self.s3b(a, 'D', 'D.a-datachange'))

    # ---- hazard probes (D)
    def probes(self, a, record, seed_target):
        spec, P = self.spec, self.rec['probes']

        def arm(name, prep):
            w = self.add_wt(f'H-{name}', edit='leaf')
            prep(w)
            lib.clonefile(seed_target, w / 'target')
            with self.stage(f'H.{name}'):
                b, u = self.build12(w, 'D', f'H-{name}')
            pub, raw = self.facts(u)
            P[name] = {'rc': b['rc'], 'edit_pkg_units': t2.pkg_unit_rebuilt(u, spec['leaf_pkg']),
                       'marker': t2.marker_found(u, spec['leaf_pkg'], 'leaf'), 'path_rebuilt': pub['path_rebuilt'],
                       'registry_rebuilt': pub['registry_rebuilt']}

        def h1p(w):
            P['H1_files_set_old'] = t2.set_all_old(w)
            P['H1_protected_carry'] = t2.after_clone(w, record)

        arm('H1_protected', h1p)
        arm('H1_control', lambda w: t2.set_all_old(w))
        arm('H2_protected', lambda w: P.__setitem__('H2_protected_carry', t2.after_clone(w, record)))
        arm('H2_control', lambda w: P.__setitem__('H2_control_carry', t2.naive_carry(w, a)))
        # H3: seed_ok on a throwaway worktree whose target is a clone of the seed and whose times are the record's
        h = self.add_wt('H3')
        lib.clonefile(seed_target, h / 'target')
        t2.after_clone(h, record)
        ok0, why0 = t2.seed_ok(h, record)
        f = h / spec['leaf_file']
        mt = f.stat().st_mtime_ns
        with open(f, 'a') as fh:
            fh.write(t2.edit_text('leaf'))
        okA, whyA = t2.seed_ok(h, record)
        os.utime(f, ns=(mt, mt))
        okB, whyB = t2.seed_ok(h, record)
        P['H3'] = {'positive_control_accepted': ok0, 'positive_control_reason': why0, 'H3a_refused': not okA, 'H3a_reason': whyA,
                   'H3b_refused': not okB, 'H3b_reason': whyB}

    # ---- the pair
    def go(self):
        spec, n = self.spec, self.pair
        order = ['D', 'I', 'R'] if n % 2 == 1 else ['R', 'I', 'D']
        self.rec['order'] = order
        self.rec['load_wait'] = wait_for_load()
        print(f"{spec['label']} pair {n}: load wait {self.rec['load_wait']}", flush=True)
        with lib.Image(f"{spec['label'].lower()}{n}", '40g') as img:
            self.img, self.mnt = img, img.mnt
            self.logs = self.mnt / 'logs'
            ch = PRIV / f"cargo-home-{spec['label']}"
            if ch.exists():
                shutil.copytree(ch, self.mnt / 'cargo-home', symlinks=True)
            else:
                (self.mnt / 'cargo-home').mkdir()
            self.src, self.wt = self.mnt / 'src', self.mnt / 'wt'
            lib.git(['clone', '-q', '--local', '--no-hardlinks', spec['repo'], str(self.src)], cwd='/private/tmp')
            lib.git(['checkout', '-q', '--detach', spec['commit']], cwd=self.src)
            self.wt.mkdir()
            self.prof = lib.profile(self.mnt, self.tc, network=False)
            self.rec['tracked_files'] = len(t2.tracked(self.src))
            self.rec['versions'] = lib.tool_versions(self.tc, self.env('D'), self.prof)
            meta = PRIV / f"meta-{spec['label']}.json"
            if meta.exists():
                self.rec['closure_leaf'] = sorted(self.anon(x) for x in t2.dependents_closure(meta, spec['leaf_pkg']))
                self.rec['closure_core'] = sorted(self.anon(x) for x in t2.dependents_closure(meta, spec['core_pkg']))
            self.rec['scan'] = t2.scan_paths(self.src, self.anon, meta, [spec['leaf_pkg']] if spec['label'] == 'R8' else None)
            self.rec['baseline_free_bytes'] = img.free()
            for v in order:
                self.variant(v)
            self.rec['final_free_bytes'] = img.free()
        # strip raw sets after they served
        for v in self.rec['variants'].values():
            for k in list(v):
                if isinstance(v[k], dict):
                    v[k].pop('_raw', None)
                    for kk in v[k]:
                        if isinstance(v[k][kk], dict):
                            v[k][kk].pop('_raw', None)
        name = f"{spec['label']}-pair{n}"
        t2.write_json(self.out / f'{name}.json', self.rec, spec['forbidden'])
        t2.write_json(self.out / f'units-{name}.json', self.units_keep, spec['forbidden'])


if __name__ == '__main__':
    label, pair, out_dir = sys.argv[1], int(sys.argv[2]), sys.argv[3]
    if label == 'FX':
        spec = t2.load_fixture_spec()
    else:
        spec = t2.load_spec(label)
        if not os.environ.get('TPRT_DRYRUN') == '1' and not (PRIV / f'approved-{label}').exists():
            raise SystemExit(f'build scripts of {label} not approved: read {PRIV}/scripts-{label}.txt first, then create approved-{label}')
    Run(spec, pair, lib.find_toolchain(), out_dir).go()
    print('DONE')
