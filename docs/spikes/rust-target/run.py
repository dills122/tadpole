"""SPIKE-RUST runner: M0 to M3 for one repository, N pairs, one run.

    python3 -I docs/spikes/rust-target/run.py <repo> <commit> <fetch-mnt> <out-dir> [pairs]

Pair = one fresh APFS image. Stages in a pair: W0 (M0: an added worktree built
cold, the seed for M1), then M1, M2, M3 (pair 1) or M3, M2, M1 (pair 2).
Space is the free-space delta of the image per stage. See
docs/gates/evidence/rust-target.md section 0 for the pre-registered tests.
No retries: a failed command is recorded as failed.
"""
import json, os, re, shutil, subprocess, sys, threading, time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
import lib

repo, commit, fetch_mnt, out_dir = sys.argv[1], sys.argv[2], Path(sys.argv[3]), Path(sys.argv[4])
PAIRS = int(sys.argv[5]) if len(sys.argv) > 5 else 2
JOBS = 4
MIB = 1 << 20
MARKER = b'tprt-marker-b-4242'
BIN_EDIT = ('\n#[inline(never)]\npub fn tprt_marker() -> &\'static str {\n    "tprt-marker-b-4242"\n}\n')


def wait_for_load(limit_s=600):
    if os.environ.get('TPRT_DRYRUN') == '1':  # the fixture dry run only; never for the real run
        return {'dry_run': True, 'load1_at_start': round(lib.load1(), 1)}
    t0, seen = time.monotonic(), []
    while True:
        l = lib.load1()
        seen.append(round(l, 1))
        if l <= 8 or time.monotonic() - t0 > limit_s:
            return {'waited_s': round(time.monotonic() - t0), 'load1_readings': seen[::max(1, len(seen) // 12)] + seen[-1:],
                    'ok_at_start': l <= 8, 'load1_at_start': round(l, 1)}
        time.sleep(30)


class Pair:
    def __init__(self, n, tc):
        self.n, self.tc = n, tc
        self.rec = {'pair': n, 'stages': {}, 'builds': {}, 'checks': {}}
        self.units_keep = {}

    # ---- plumbing
    def stage(self, name):
        pair = self

        class Ctx:
            def __enter__(s):
                s.f0, s.t0, s.l0 = pair.img.free(), time.monotonic(), lib.load1()
                return s

            def __exit__(s, *a):
                f1 = pair.img.free()
                pair.rec['stages'][name] = {'free_before': s.f0, 'free_after': f1, 'delta_bytes': s.f0 - f1,
                                            'delta_mib': round((s.f0 - f1) / MIB, 1),
                                            'wall_s': round(time.monotonic() - s.t0), 'load1_start': round(s.l0, 1),
                                            'load1_end': round(lib.load1(), 1)}
                print(f"  [{pair.n}] {name}: {pair.rec['stages'][name]['delta_mib']} MiB, "
                      f"{pair.rec['stages'][name]['wall_s']} s", flush=True)
        return Ctx()

    def cargo(self, args, cwd, env, tag, timeout=2700):
        return lib.run_cmd([str(self.tc / 'bin' / 'cargo')] + args, cwd, env, self.prof, self.logs, tag, timeout)

    def build(self, wt, env, tag, cmds=('build', 'test-no-run')):
        spec = {'build': ['build', '--workspace'], 'test-no-run': ['test', '--workspace', '--no-run']}
        recs, units, bs = [], [], 0
        for c in cmds:
            r = self.cargo(spec[c] + ['--locked', '--offline', '--message-format=json'], wt, env, f'{tag}-{c}')
            u, b = lib.parse_units(r['out'])
            recs.append({**lib.clean_rec(r), 'flags': lib.stderr_flags(r['err']), 'summary': lib.unit_summary(u, b)})
            units += u
            bs += b
            if r['rc']:
                break
        res = {'rc': max(r['rc'] for r in recs), 'cpu_s': round(sum(r['cpu_s'] for r in recs), 1),
               'wall_s': round(sum(r['wall_s'] for r in recs), 1), 'cmds': recs,
               'summary': lib.unit_summary(units, bs)}
        self.rec['builds'][tag] = res
        s = res['summary']
        print(f"  [{self.n}] build {tag}: rc={res['rc']} cpu={res['cpu_s']}s registry rebuilt "
              f"{s['registry']['rebuilt']}/{s['registry']['units']} path rebuilt {s['path']['rebuilt']}/{s['path']['units']}",
              flush=True)
        return res, units

    def add_wt(self, name, edit=False):
        p = self.wt / name
        lib.git(['worktree', 'add', '-q', '--detach', str(p), 'HEAD'], cwd=self.src)
        if edit:
            with open(p / 'crates' / 'core' / 'src' / 'lib.rs', 'a') as f:
                f.write(BIN_EDIT)
        return p

    def final_shas(self, units):
        out = {}
        for x in units:
            e = x.get('executable')
            if e and not x['test'] and x['class'] == 'path' and os.path.isfile(e):
                out[x['target']] = lib.sha256_file(e)
        return out

    def has_marker(self, units):
        """True if the core lib's rlib in these units' outputs contains the marker
        function of the edited worktree (i.e. it was compiled from the edited source)."""
        found = None
        for x in units:
            if x['pkg'].startswith('treepool-core@') and not x['test'] and 'lib' in x['kind']:
                for fn in x['filenames']:
                    if fn.endswith('.rlib') and os.path.isfile(fn):
                        found = bool(found) or MARKER in Path(fn).read_bytes()
        return found

    def touch_edit(self, wt):
        p = wt / 'crates' / 'core' / 'src' / 'lib.rs'
        os.utime(p, None)

    def core_tests(self, wt, units, tag):
        exe = next((x['executable'] for x in units if x['pkg'].startswith('treepool-core@') and x['test']
                    and 'lib' in x['kind'] and x['executable']), None)
        if not exe:
            return {'ran': False}
        env = lib.cargo_env(self.mnt, self.tc, JOBS, extra={'CARGO_MANIFEST_DIR': str(wt / 'crates' / 'core')})
        r = lib.run_cmd([exe], wt / 'crates' / 'core', env, self.prof, self.logs, tag, 900)
        t = Path(r['out']).read_text(errors='replace')
        m = re.search(r'test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored', t)
        res = {'ran': True, 'rc': r['rc'], 'cpu_s': r['cpu_s']}
        if m:
            res.update({'result': m.group(1), 'passed': int(m.group(2)), 'failed': int(m.group(3)), 'ignored': int(m.group(4))})
        print(f"  [{self.n}] core lib tests {tag}: {res}", flush=True)
        return res

    def gitstatus(self, wt):
        lines = lib.git(['status', '--porcelain', '--ignored'], cwd=wt).stdout.splitlines()
        return {'lines': len(lines), 'entries': sorted({l[:2] + ' ' + l[3:] for l in lines})[:20]}

    # ---- the pair
    def run(self):
        n = self.n
        self.rec['order'] = ['M0', 'M1', 'M2', 'M3'] if n % 2 == 1 else ['M0', 'M3', 'M2', 'M1']
        self.rec['load_wait'] = wait_for_load()
        print(f'pair {n}: load wait {self.rec["load_wait"]}', flush=True)
        with lib.Image(f'p{n}', '40g') as img:
            self.img = img
            self.mnt = img.mnt
            self.logs = self.mnt / 'logs'
            shutil.copytree(fetch_mnt / 'cargo-home', self.mnt / 'cargo-home', symlinks=True)
            self.src = self.mnt / 'src'
            lib.git(['clone', '-q', '--local', '--no-hardlinks', repo, str(self.src)], cwd='/private/tmp')
            lib.git(['checkout', '-q', '--detach', commit], cwd=self.src)
            self.wt = self.mnt / 'wt'
            self.wt.mkdir()
            self.prof = lib.profile(self.mnt, self.tc, network=False)
            self.env = lib.cargo_env(self.mnt, self.tc, JOBS)
            self.rec['tracked_files'] = len(lib.git(['ls-files'], cwd=self.src).stdout.splitlines())
            self.rec['versions'] = lib.tool_versions(self.tc, self.env, self.prof)
            self.rec['baseline_free_bytes'] = img.free()

            # ---- M0: an added worktree, built cold (and the source for M1)
            with self.stage('M0_worktree_add'):
                self.a0 = self.add_wt('a0')
            with self.stage('M0_cold_build'):
                b0, u0 = self.build(self.a0, self.env, 'a0-cold')
            self.rec['m0_alloc'] = lib.alloc_split(self.a0 / 'target')
            self.rec['m0_alloc_note'] = 'allocated bytes of regular files, hard links once, target/ of the cold worktree'
            self.units_keep['a0-cold'] = lib.compact_units(u0)
            self.a0_registry = lib.registry_files(u0)
            self.rec['m0_core_tests'] = self.core_tests(self.a0, u0, 'a0-coretests')
            self.a0_units = u0

            for m in self.rec['order'][1:]:
                {'M1': self.m1, 'M2': self.m2, 'M3': self.m3}[m]()
                # a stage that failed leaves the rest running: no retry
            self.rec['final_free_bytes'] = img.free()
        lib.write_json(out_dir / f'pair{n}.json', self.rec)
        lib.write_json(out_dir / f'units-pair{n}.json', self.units_keep)

    # ---- M1: seed clone
    def m1(self):
        a0t = self.a0 / 'target'
        man0 = lib.manifest_hash(a0t)
        with self.stage('M1_worktree_add'):
            w = self.add_wt('m1')
        t0 = time.monotonic()
        with self.stage('M1_clone_target'):
            lib.clonefile(a0t, w / 'target')
        self.rec['m1_clone_wall_s'] = round(time.monotonic() - t0, 2)
        with self.stage('M1_build'):
            r, u = self.build(w, self.env, 'm1')
        self.units_keep['m1'] = lib.compact_units(u)
        self.rec['m1_alloc'] = lib.alloc_split(w / 'target')
        self.rec['m1_core_tests'] = self.core_tests(w, u, 'm1-coretests')
        self.rec['checks']['m1_registry_vs_a0'] = lib.compare_registry(self.a0_registry, lib.registry_files(u))
        self.rec['checks']['m1_git_status'] = self.gitstatus(w)
        self.rec['checks']['m1_finals_differ_from_a0'] = {
            k: v != self.final_shas(self.a0_units).get(k) for k, v in self.final_shas(u).items()}
        # T5: the source is untouched and still fresh
        man1 = lib.manifest_hash(a0t)
        rv, _ = self.build(self.a0, self.env, 'a0-after-m1', cmds=('build', 'test-no-run'))
        man2 = lib.manifest_hash(a0t)
        self.rec['checks']['m1_source_manifest'] = {'before_clone': man0, 'after_clone': man1, 'after_verify_build': man2,
                                                    'unchanged_after_clone': man0 == man1,
                                                    'unchanged_after_verify': man0 == man2}
        # synthetic hazard probe: a worktree whose edited files are OLDER than the seed's outputs
        with self.stage('M1_stale_probe'):
            wx = self.add_wt('m1x', edit=True)
            old = time.time() - 40 * 86400
            for dp, dns, fns in os.walk(wx / 'crates'):
                for f in fns:
                    os.utime(os.path.join(dp, f), (old, old))
            lib.clonefile(a0t, wx / 'target')
            rx, ux = self.build(wx, self.env, 'm1x-stale-probe')
        self.rec['checks']['m1_stale_probe_marker_present'] = self.has_marker(ux)  # False = stale artifact used

    # ---- M2: shared CARGO_TARGET_DIR, worktrees that differ
    def m2(self):
        S = self.mnt / 'shared-m2'
        env = lib.cargo_env(self.mnt, self.tc, JOBS, extra={'CARGO_TARGET_DIR': str(S)})
        with self.stage('M2_worktrees_add'):
            wa, wb = self.add_wt('m2a'), self.add_wt('m2b', edit=True)
        with self.stage('M2_a_cold'):
            ra, ua = self.build(wa, env, 'm2a-cold')
        self.rec['m2_registry_vs_a0'] = lib.compare_registry(self.a0_registry, lib.registry_files(ua))
        out = {}

        def tb():
            out['b'] = self.build(wb, env, 'm2b-concurrent')

        def ta():
            time.sleep(4)
            out['a'] = self.build(wa, env, 'm2a-during-b', cmds=('build',))
        with self.stage('M2_b_added_concurrent_with_a'):
            th = [threading.Thread(target=tb), threading.Thread(target=ta)]
            [t.start() for t in th]
            [t.join() for t in th]
        ub = out['b'][1] if 'b' in out else []
        chk = self.rec['checks']
        chk['m2_b_marker_after_first_build'] = self.has_marker(ub)
        self.touch_edit(wb)
        with self.stage('M2_b_after_touch_then_a_again'):
            r1, u1 = self.build(wb, env, 'm2b-after-touch')
            f_b = self.final_shas(u1)
            chk['m2_b_marker_after_touch_build'] = self.has_marker(u1)
            r2, u2 = self.build(wa, env, 'm2a-again')
            f_a = self.final_shas(u2)
            chk['m2_a_marker_after_a_again'] = self.has_marker(u2)  # True = a is running b's code
        final_now = {x['target']: lib.sha256_file(Path(x['executable'])) for x in u2
                     if x.get('executable') and not x['test'] and x['class'] == 'path' and os.path.isfile(x['executable'])}
        chk['m2_finals'] = {
            'bins': sorted(f_a), 'a_and_b_finals_differ': {k: f_a.get(k) != f_b.get(k) for k in f_a},
            'shared_final_equals_a_after_a_built_last': {k: final_now.get(k) == f_a.get(k) for k in f_a}}
        self.rec['m2_alloc'] = lib.alloc_split(S)
        chk['m2_git_status_b'] = self.gitstatus(wb)
        self.units_keep['m2b-concurrent'] = lib.compact_units(ub)

    # ---- M3: build-dir split, shared build-dir, per-worktree target-dir
    def m3(self):
        B = self.mnt / 'build-m3'
        with self.stage('M3_worktrees_add'):
            wa, wb = self.add_wt('m3a'), self.add_wt('m3b', edit=True)
        ea = lib.cargo_env(self.mnt, self.tc, JOBS, extra={'CARGO_TARGET_DIR': str(wa / 'target'), 'CARGO_BUILD_BUILD_DIR': str(B)})
        eb = lib.cargo_env(self.mnt, self.tc, JOBS, extra={'CARGO_TARGET_DIR': str(wb / 'target'), 'CARGO_BUILD_BUILD_DIR': str(B)})
        with self.stage('M3_a_cold'):
            ra, ua = self.build(wa, ea, 'm3a-cold')
        self.rec['m3_registry_vs_a0'] = lib.compare_registry(self.a0_registry, lib.registry_files(ua))
        with self.stage('M3_b_added'):
            rb, ub = self.build(wb, eb, 'm3b')
        chk = self.rec['checks']
        chk['m3_b_marker_after_first_build'] = self.has_marker(ub)
        self.touch_edit(wb)
        with self.stage('M3_b_after_touch_then_a_again'):
            rb2, ub2 = self.build(wb, eb, 'm3b-after-touch')
            chk['m3_b_marker_after_touch_build'] = self.has_marker(ub2)
            ra2, ua2 = self.build(wa, ea, 'm3a-again')
            chk['m3_a_marker_after_a_again'] = self.has_marker(ua2)  # True = a is running b's code
        f_a, f_b = self.final_shas(ua2), self.final_shas(ub2)
        chk['m3_finals'] = {'bins': sorted(f_a), 'a_and_b_finals_differ': {k: f_a.get(k) != f_b.get(k) for k in f_a}}
        self.rec['m3_alloc_build_dir'] = lib.alloc_split(B)
        self.rec['m3_alloc_target_a'] = lib.alloc_split(wa / 'target')
        self.rec['m3_alloc_target_b'] = lib.alloc_split(wb / 'target')
        chk['m3_git_status_b'] = self.gitstatus(wb)
        self.units_keep['m3b'] = lib.compact_units(ub)


if __name__ == '__main__':
    tc = lib.find_toolchain()
    out_dir.mkdir(parents=True, exist_ok=True)
    meta = {'repo_commit': commit, 'pairs': PAIRS, 'jobs': JOBS, 'started_unix': int(time.time()),
            'host': {'uname': os.uname().machine, 'cpus': os.cpu_count()}}
    lib.write_json(out_dir / 'meta.json', meta)
    for n in range(1, PAIRS + 1):
        Pair(n, tc).run()
    print('DONE')
