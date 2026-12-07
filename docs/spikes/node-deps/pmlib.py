"""SPIKE-NODE: package-manager layer, seed (M1) logic and comparators.

Throwaway prototype. Never run against an original repository: `Ctx.setup`
makes a shallow, non-local clone of the source into the isolated image and
everything else happens there.
"""
import hashlib, json, os, platform, shutil, signal, subprocess, sys, time
from pathlib import Path
import lib

HOME = Path.home()
PNPM_JS = HOME / '.cache/node/corepack/v1/pnpm/10.13.1/bin/pnpm.cjs'
YARN_JS = HOME / '.cache/node/corepack/v1/yarn/1.22.22/bin/yarn.js'
LOCKFILES = {'npm': 'package-lock.json', 'pnpm': 'pnpm-lock.yaml', 'yarn': 'yarn.lock', 'bun': 'bun.lock'}
CFG_FILES = ['.npmrc', '.yarnrc', '.yarnrc.yml', 'bunfig.toml', 'pnpm-workspace.yaml', '.nvmrc', '.node-version']


def gitenv(env):
    e = dict(env)
    return e


class Ctx:
    def __init__(self, img, label, pm, src):
        self.img, self.label, self.pm, self.src = img, label, pm, Path(src)
        self.root = img.mnt
        self.env = lib.pm_env(self.root)
        self.main = self.root / 'src'
        self.wts = self.root / 'wt'
        self.store = self.root / 'store'          # pnpm store, inside the image
        self.tadpole = self.root / 'tadpole'      # seeds and markers, outside every repo
        self.records = []
        self.ref_verdict = None   # verdict of the PM's own check on a fresh install of this repo

    # ------------------------------------------------------------ setup
    def setup(self):
        r, _ = lib.sh(['git', '-c', 'core.hooksPath=/dev/null', 'clone', '-q', '--depth', '1', '--no-local',
                       f'file://{self.src}', str(self.main)], self.root, self.env, nice=False)
        assert r['rc'] == 0, 'clone failed'
        lf = LOCKFILES[self.pm]
        tracked = subprocess.run(['git', 'ls-files', '--error-unmatch', lf], cwd=self.main, env=self.env,
                                 capture_output=True).returncode == 0
        assert tracked, 'lockfile not tracked'
        self.wts.mkdir()
        for d in ('cache/npm', 'cache/yarn', 'cache/bun'):
            (self.root / d).mkdir(parents=True, exist_ok=True)
        self.store.mkdir(exist_ok=True)
        self.tadpole.mkdir()
        return self

    def wt(self, name):
        p = self.wts / name
        r, _ = lib.sh(['git', 'worktree', 'add', '-q', '--detach', str(p)], self.main, self.env, nice=False)
        assert r['rc'] == 0, 'worktree add failed'
        return p

    def rm(self, wt):
        r, _ = lib.sh(['git', 'worktree', 'remove', '--force', str(wt)], self.main, self.env, nice=False)
        if wt.exists():
            shutil.rmtree(wt, ignore_errors=True)
        lib.sh(['git', 'worktree', 'prune'], self.main, self.env, nice=False)

    def dep_dirs(self, wt):
        out = []
        for dp, dns, _ in os.walk(wt):
            if '.git' in dns:
                dns.remove('.git')
            keep = []
            for d in dns:
                if d == 'node_modules':
                    out.append(os.path.join(dp, d))
                else:
                    keep.append(d)
            dns[:] = keep
        return sorted(out)

    # ------------------------------------------------------------ installs
    def pm_cmd(self, kind):
        return {'npm': ['npm'], 'pnpm': ['node', str(PNPM_JS)], 'yarn': ['node', str(YARN_JS)],
                'bun': ['bun']}[kind]

    def env_for(self, kind, extra=None):
        e = dict(self.env)
        if kind == 'pnpm':
            e['npm_config_store_dir'] = str(self.store)
        if extra:
            e.update(extra)
        return e

    def install(self, wt, kind=None, offline=True, method=None, backend=None, extra_env=None, store=None,
                extra_args=()):
        kind = kind or self.pm
        env = self.env_for(kind, extra_env)
        if store:
            env['npm_config_store_dir'] = str(store)
        if kind == 'npm':
            a = ['ci', '--ignore-scripts', '--no-audit', '--no-fund'] + (['--offline'] if offline else [])
        elif kind == 'pnpm':
            if method:
                env['npm_config_package_import_method'] = method
            a = ['install', '--frozen-lockfile', '--ignore-scripts'] + (['--offline'] if offline else [])
        elif kind == 'yarn':
            a = ['install', '--frozen-lockfile', '--ignore-scripts', '--non-interactive', '--no-progress'] + \
                (['--offline'] if offline else [])
        elif kind == 'bun':
            a = ['install', '--frozen-lockfile', '--ignore-scripts'] + (['--offline'] if offline else [])
            if backend:
                a += ['--backend', backend]
        r, _ = lib.sh(self.pm_cmd(kind) + a + list(extra_args), wt, env)
        r.pop('s', None)
        return r

    # ------------------------------------------------------------ verification (the PM's own check)
    def verify(self, wt, kind=None):
        kind = kind or self.pm
        env = self.env_for(kind)
        res = {}
        if kind == 'npm':
            r, o = lib.sh(['npm', 'ls', '--all', '--offline'], wt, env)
            res['ls_rc'] = r['rc']
            res['ls_flags'] = [f for f in r['flags'] if f in ('missing:', 'invalid:', 'extraneous', 'ELSPROBLEMS')]
            r, o = lib.sh(['npm', 'install', '--offline', '--ignore-scripts', '--no-audit', '--no-fund',
                           '--dry-run'], wt, env)
            res['dryrun_rc'] = r['rc']
            res['dryrun_up_to_date'] = 'up to date' in o
            res['dryrun_change_lines'] = sum(1 for l in o.splitlines() if l.startswith(('add ', 'remove ', 'change ')))
            res['hidden_lock'] = self.hidden_lock_ok(wt)
            res['ok'] = res['ls_rc'] == 0 and res['dryrun_rc'] == 0 and res['dryrun_up_to_date'] \
                and res['hidden_lock']
        elif kind == 'pnpm':
            r, o = lib.sh(self.pm_cmd('pnpm') + ['install', '--frozen-lockfile', '--offline',
                                                 '--ignore-scripts'], wt, env)
            res['install_rc'] = r['rc']
            res['up_to_date'] = 'Already up to date' in o or 'Lockfile is up to date' in o
            res['ok'] = r['rc'] == 0 and res['up_to_date']
        elif kind == 'yarn':
            r, o = lib.sh(self.pm_cmd('yarn') + ['check', '--integrity'], wt, env)
            res['check_rc'] = r['rc']
            r, o = lib.sh(self.pm_cmd('yarn') + ['install', '--frozen-lockfile', '--offline', '--ignore-scripts',
                                                 '--non-interactive'], wt, env)
            res['install_rc'] = r['rc']
            res['up_to_date'] = 'Already up-to-date' in o
            res['ok'] = res['check_rc'] == 0 and r['rc'] == 0 and res['up_to_date']
        elif kind == 'bun':
            r, o = lib.sh(['bun', 'install', '--frozen-lockfile', '--offline', '--ignore-scripts'], wt, env)
            res['install_rc'] = r['rc']
            res['no_changes'] = 'no changes' in o or 'already' in o.lower()
            res['ok'] = r['rc'] == 0 and res['no_changes']
        res['git'] = self.git_state(wt)
        return res

    @staticmethod
    def core(v):
        return {k: v[k] for k in sorted(v) if k not in ('git', 'ok')}

    def accept(self, v):
        """Differential rule: the PM's check on a clone must give the same
        verdict as on a fresh install of the same repo, and may never report
        missing packages. Without a reference, the PM must say plainly ok."""
        if self.ref_verdict is None:
            return bool(v['ok'])
        if 'missing:' in (v.get('ls_flags') or []):
            return False
        return self.core(v) == self.core(self.ref_verdict)

    def hidden_lock_ok(self, wt):
        """npm trusts node_modules/.package-lock.json only if its mtime is at
        least as new as every package folder (docs). Check that rule."""
        nm = Path(wt) / 'node_modules'
        hl = nm / '.package-lock.json'
        if not hl.exists():
            return False
        t = hl.stat().st_mtime
        newest = 0
        for dp, dns, _ in os.walk(nm):
            if 'node_modules' in dp.replace(str(nm), '', 1) and dp.count('node_modules') > 1:
                pass
            for d in dns:
                try:
                    newest = max(newest, os.lstat(os.path.join(dp, d)).st_mtime)
                except OSError:
                    pass
            if dp != str(nm):
                pass
        return t >= newest

    def git_state(self, wt):
        r = subprocess.run(['git', 'status', '--porcelain'], cwd=wt, env=self.env, capture_output=True, text=True)
        lines = [l for l in r.stdout.splitlines() if l.strip()]
        tracked = [l for l in lines if not l.startswith('??')]
        new = [l for l in lines if l.startswith('??') and 'node_modules' not in l]
        return {'tracked_changes': len(tracked), 'new_files': len(new)}

    def resolve_check(self, wt):
        """Resolution semantics: every declared dependency has a folder at
        the top of the wt's node_modules (counts only)."""
        pj = json.loads((Path(wt) / 'package.json').read_text())
        names = list((pj.get('dependencies') or {})) + list((pj.get('devDependencies') or {}))
        missing = [n for n in names if not (Path(wt) / 'node_modules' / n / 'package.json').exists()]
        return {'declared': len(names), 'missing': len(missing)}

    # ------------------------------------------------------------ measurement
    def measure(self, tag, wt, free_before=None, extra=None):
        dirs = self.dep_dirs(wt)
        rec = {'label': self.label, 'tag': tag, 'dep_dirs': len(dirs)}
        rec.update(lib.added_bytes(self.root, dirs))
        if free_before is not None:
            rec['free_delta_bytes'] = free_before - self.img.free()
        if extra:
            rec.update(extra)
        self.records.append(rec)
        return rec


# ------------------------------------------------------------------ seed (M1)
def tool_version(kind, node_bin_dir=None):
    env = {'PATH': f"{node_bin_dir or os.path.dirname(shutil.which('node'))}:/usr/bin:/bin", 'HOME': '/private/tmp'}
    cmd = {'npm': ['npm', '--version'], 'pnpm': ['node', str(PNPM_JS), '--version'],
           'yarn': ['node', str(YARN_JS), '--version'], 'bun': ['bun', '--version']}[kind]
    if kind == 'bun':
        env['PATH'] += ':' + os.path.dirname(shutil.which('bun'))
    r = subprocess.run(cmd, env=env, capture_output=True, text=True, cwd='/private/tmp')
    return r.stdout.strip()


def node_version(node_bin_dir=None):
    env = {'PATH': f"{node_bin_dir or os.path.dirname(shutil.which('node'))}:/usr/bin:/bin"}
    return subprocess.run(['node', '--version'], env=env, capture_output=True, text=True,
                          cwd='/private/tmp').stdout.strip()


def seed_key(ctx, wt, node_bin_dir=None, pm_version=None):
    wt = Path(wt)
    lf = (wt / LOCKFILES[ctx.pm]).read_bytes()
    pj = json.loads((wt / 'package.json').read_text())
    nested = sorted(str(p.relative_to(wt)) for p in wt.rglob('package.json')
                    if 'node_modules' not in p.parts and '.git' not in p.parts)
    cfg = {n: hashlib.sha256((wt / n).read_bytes()).hexdigest()[:16] for n in CFG_FILES if (wt / n).exists()}
    key = {'lock': hashlib.sha256(lf).hexdigest(), 'pm': ctx.pm,
           'pm_version': pm_version or tool_version(ctx.pm, node_bin_dir),
           'node': node_version(node_bin_dir), 'platform': sys.platform, 'arch': platform.machine(),
           'scripts_policy': 'off', 'workspaces': bool(pj.get('workspaces')), 'nested_package_json': nested,
           'cfg': cfg}
    key['hash'] = hashlib.sha256(json.dumps(key, sort_keys=True).encode()).hexdigest()
    return key


def classify_links(wt, dirs):
    """Symlink classes in the dependency dirs: inside the dep dir, inside the
    worktree (workspace link), absolute, escaping the worktree."""
    wt = os.path.realpath(wt)
    c = {'inside': 0, 'workspace': 0, 'absolute': 0, 'escaping': 0}
    for d in dirs:
        for dp, dns, fns in os.walk(d, followlinks=False):
            for n in dns + fns:
                p = os.path.join(dp, n)
                if not os.path.islink(p):
                    continue
                t = os.readlink(p)
                if os.path.isabs(t):
                    c['absolute'] += 1
                    continue
                resolved = os.path.normpath(os.path.join(dp, t))
                if resolved.startswith(os.path.realpath(d) + os.sep) or resolved.startswith(d + os.sep):
                    c['inside'] += 1
                elif resolved.startswith(wt + os.sep):
                    c['workspace'] += 1
                else:
                    c['escaping'] += 1
    return c


def quiet(dirs, secs=5.0):
    """True when nothing under the dirs changed in the last `secs` seconds."""
    now = time.time()
    for d in dirs:
        for dp, dns, fns in os.walk(d):
            for n in dns + fns:
                try:
                    if now - os.lstat(os.path.join(dp, n)).st_mtime < secs:
                        return False
                except OSError:
                    pass
    return True


def end_artefacts_ok(ctx, wt):
    """Read-only completeness evidence written by the PM at the END of an
    install. The PM's own no-op command is not used for this: pnpm, yarn and
    bun installs repair a partial tree and then report success."""
    nm = Path(wt) / 'node_modules'
    if ctx.pm == 'npm':
        return (nm / '.package-lock.json').exists()
    if ctx.pm == 'pnpm':
        return (nm / '.modules.yaml').exists() and (nm / '.pnpm' / 'lock.yaml').exists()
    if ctx.pm == 'yarn':
        return (nm / '.yarn-integrity').exists()
    return nm.exists()   # bun leaves no end marker; Tadpole must rely on the observed exit status


def capture_seed(ctx, wt, key=None, require_verify=True, quiet_secs=5.0):
    """Freeze a verified tree as a seed. Returns (accepted, reason)."""
    wt = Path(wt)
    dirs = ctx.dep_dirs(wt)
    if not dirs:
        return False, 'no_dependency_dirs'
    key = key or seed_key(ctx, wt)
    if not quiet(dirs, quiet_secs):
        return False, 'writer_active_or_recent'
    cl = classify_links(wt, dirs)
    if cl['absolute'] or cl['escaping']:
        return False, 'unsafe_symlinks'
    if not end_artefacts_ok(ctx, wt):
        return False, 'end_artefacts_missing'
    if require_verify:
        v = ctx.verify(wt)
        if not ctx.accept(v):
            return False, 'pm_verify_failed'
    sd = ctx.tadpole / 'seeds' / key['hash']
    if sd.exists():
        return False, 'seed_exists'
    (sd / 'tree').mkdir(parents=True)
    rels = []
    for d in dirs:
        rel = os.path.relpath(d, wt)
        dst = sd / 'tree' / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        lib.clonefile(d, dst)
        rels.append(rel)
    shape, n = lib.shape_hash(sd / 'tree')
    # marker is written LAST and lives beside the tree, never inside node_modules
    (sd / 'complete.json').write_text(json.dumps({'key': key, 'rels': rels, 'entries': n, 'shape': shape,
                                                  'links': cl}))
    return True, 'ok'


def materialize(ctx, seed_hash, wt, key, deep=False):
    """Clone a seed into a worktree. Returns (accepted, reason). Any doubt
    removes what was cloned and returns False so the normal install runs."""
    sd = ctx.tadpole / 'seeds' / seed_hash
    mk = sd / 'complete.json'
    if not mk.exists():
        return False, 'no_marker'
    meta = json.loads(mk.read_text())
    if meta['key']['hash'] != key['hash']:
        return False, 'key_mismatch'
    shape, n = lib.shape_hash(sd / 'tree')
    if shape != meta['shape']:
        return False, 'seed_shape_changed'
    for rel in meta['rels']:
        if (Path(wt) / rel).exists():
            return False, 'target_exists'
    done = []
    try:
        for rel in meta['rels']:
            (Path(wt) / rel).parent.mkdir(parents=True, exist_ok=True)
            lib.clonefile(sd / 'tree' / rel, Path(wt) / rel)
            done.append(rel)
        v = ctx.verify(wt)
        if not ctx.accept(v):
            raise RuntimeError('pm_verify_failed')
        return True, 'ok'
    except Exception as e:
        for rel in done:
            shutil.rmtree(Path(wt) / rel, ignore_errors=True)
        return False, str(e) if str(e) == 'pm_verify_failed' else 'clone_failed'


# ------------------------------------------------------------------ inventory comparison (M3)
def package_inventory(root):
    """(name, version, relpath-under-root) for every package.json found at
    node_modules/<name>/package.json (including nested). Skips pnpm's
    .pnpm virtual store duplicates by reading real dirs only once."""
    inv = []
    seen = set()
    root = str(root)
    for dp, dns, fns in os.walk(root, followlinks=False):
        if os.path.basename(os.path.dirname(dp)) == 'node_modules' or \
           os.path.basename(os.path.dirname(os.path.dirname(dp))) == 'node_modules' and \
           os.path.basename(os.path.dirname(dp)).startswith('@'):
            pj = os.path.join(dp, 'package.json')
            if os.path.isfile(pj):
                try:
                    d = json.load(open(pj))
                    rp = os.path.realpath(dp)
                    if rp in seen:
                        continue
                    seen.add(rp)
                    inv.append((d.get('name'), d.get('version'), os.path.relpath(dp, root)))
                except Exception:
                    pass
    return inv


def inventory_diff(a, b):
    sa = {(n, v) for n, v, _ in a}
    sb = {(n, v) for n, v, _ in b}
    pa = {(n, v, p) for n, v, p in a}
    pb = {(n, v, p) for n, v, p in b}
    return {'pkgver_a': len(sa), 'pkgver_b': len(sb), 'pkgver_only_a': len(sa - sb), 'pkgver_only_b': len(sb - sa),
            'placements_a': len(pa), 'placements_b': len(pb), 'same_pkg_other_path': len((pa ^ pb)) -
            len(sa ^ sb) if False else len({(n, v) for n, v, p in pa - pb} & {(n, v) for n, v, p in pb - pa})}


def top_level(root):
    nm = Path(root) / 'node_modules'
    out = set()
    if nm.is_dir():
        for e in nm.iterdir():
            if e.name.startswith('.'):
                continue
            if e.name.startswith('@') and e.is_dir():
                out.update(f'{e.name}/{x.name}' for x in e.iterdir())
            else:
                out.add(e.name)
    return out


def bin_set(root):
    b = Path(root) / 'node_modules' / '.bin'
    if not b.is_dir():
        return set()
    return {e.name for e in b.iterdir()}
