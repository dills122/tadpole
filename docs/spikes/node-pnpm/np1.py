"""NB1 harness: pnpm engine tree against a native install, per repository (throwaway).

Run once:  python3 -I np1.py run [label ...]        (all selected labels by default)
Self-test: python3 -I np1.py selftest               (offline, no network, no image)

Safety (same as Gate 1c): every process runs under `sandbox-exec` with the real home
directory denied for reads and writes, with a cleared environment and a throwaway HOME.
Network is allowed only for the one preflight fetch per repository per image (the frozen,
script-free install of the lockfile-pinned packages) and for the read-only `git fetch` of
a pinned commit; every other step is offline (loopback only). The package-manager stores
and caches live inside the disposable APFS image. pnpm gets its store and cache by FLAGS,
and `pnpm store path` and `pnpm config get cache-dir` are read back and must resolve inside
the image BEFORE every pnpm process that can install. No sudo, no global configuration.
Raw command output stays in a log directory outside Git; records hold exit codes, counts,
booleans and a scrubbed first error line only.
"""
import hashlib
import json
import os
import re
import secrets
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import detect as D  # noqa: E402

TOOLS = Path('/private/tmp/np1-tools')
NODE_BIN = TOOLS / 'node' / 'bin'
PNPM_DIR = TOOLS / 'pnpm' / 'node_modules' / 'pnpm'
PNPM = PNPM_DIR / 'pnpm'
PNPM_NATIVE = TOOLS / 'pnpm' / 'node_modules' / '@pnpm' / 'exe.darwin-arm64' / 'pnpm'
SEMVER = TOOLS / 'node' / 'lib' / 'node_modules' / 'npm' / 'node_modules' / 'semver'
SRC = Path('/private/tmp/np1-src')
LOGS = Path('/private/tmp/np1-logs')
OUT = HERE.parent.parent / 'gates' / 'data' / 'np1'
REAL_HOME = os.path.expanduser('~')
GiB = 1 << 30
MiB = 1 << 20
FLOOR = 64 * MiB
N = 5
EXPECT_PNPM = '12.21.0'

# label, url, sha, own repo (owner's), mode (engine: run both arms; detect: detection only)
REPOS = [
    # G1c P1 to P4 (npm) and P6 (yarn classic workspaces: detection only), pins from gate-1c.md
    ('P1', 'https://github.com/koajs/koa.git', 'd18008690898d60b11ee23951bb0cac219d61d08', False, 'engine', 'koa'),
    ('P2', 'https://github.com/yargs/yargs.git', '3b865131b31e4bb9959c5bd34dc0a0a0dcf51630', False, 'engine', 'yargs'),
    ('P3', 'https://github.com/tj/commander.js.git', 'a5a7dc084d4d2b7932e85ca049c5204e50a2c721', False, 'engine', 'commander'),
    ('P4', 'https://github.com/jsdom/jsdom.git', 'a9029cfca4672f5d8e910b5b33938839a4b326ed', False, 'engine', 'jsdom'),
    ('P6', 'https://github.com/pugjs/pug.git', 'c323ed3e630b931bc04790efb509d34ac5927040', False, 'detect', 'pug'),
    # yarn classic without workspaces (the design note names it)
    ('Y1', 'https://github.com/dills122/hd-keyring.git', 'a460bb59a926c66c734a9de14c6a53a2d17f0fd2', True, 'engine', 'hd-keyring'),
    # corpus npm v2, v3 and shrinkwrap lockfile repositories (pins from docs/spikes/corpus/manifest.json)
    ('N1', 'https://github.com/dills122/Stock-Talk.git', '59ec76304230f729d76c8250eb2a4f142af45fe7', True, 'engine', 'Stock-Talk'),
    ('N2', 'https://github.com/dills122/angular-seo.git', 'c1f0244d2c9e5fd3b7184a14fb1425948641203f', True, 'engine', 'angular-seo'),
    ('N3', 'https://github.com/dills122/mtg-processor.git', '2a9c1a10178fb9554326f7186afea306bb4b10a5', True, 'detect', 'mtg-processor'),
    ('N4', 'https://github.com/dills122/nedb.git', '4d6a92d2ec959f06c66cd80c8b426106d56d6b33', True, 'engine', 'nedb'),
    ('N5', 'https://github.com/dills122/independent-reviewer.git', 'f534bbf803e700d1cb4ccb43c60f6e7f20a65208', True, 'engine', 'independent-reviewer'),
    ('N6', 'https://github.com/nodegit/nodegit.git', '4ba82fb96f819fbbdc25a344cc623609c3251fda', False, 'engine', 'nodegit'),
    ('N7', 'https://github.com/mozilla/pdf.js.git', '0b0f0e38f1de612be26633301f0d3a2be72e715a', False, 'engine', 'pdf.js'),
    ('N8', 'https://github.com/jquery/jquery.git', '3a0ae6f4539985d5140a408d2d188b0ea7b2b22d', False, 'engine', 'jquery'),
]
# Declared build commands of Gate 1c for P1 to P4 (gate-1c.md); others use the first of build, compile.
DECLARED_BUILD = {'P1': 'build', 'P2': 'compile', 'P3': 'check:type:ts', 'P4': 'prepare'}

BUILD_TIMEOUT, TEST_TIMEOUT, INSTALL_TIMEOUT, START_WINDOW = 600, 300, 1200, 15


# ------------------------------------------------------------------ plumbing
def profile(net):
    p = '(version 1)(allow default)'
    if not net:
        p += '(deny network-outbound (remote ip))(allow network-outbound (remote ip "localhost:*"))'
    p += f'(deny file-read* file-write* (subpath "{REAL_HOME}"))'
    return p


def base_env(root):
    """Cleared environment: throwaway HOME and every cache inside `root` (the image)."""
    root = Path(root)
    home = root / 'home'
    for d in ('', '.config', '.cache', 'tmp'):
        (home / d).mkdir(parents=True, exist_ok=True)
    return {
        'PATH': f'{NODE_BIN}:{TOOLS / "bin"}:/usr/bin:/bin:/usr/sbin:/sbin',
        'LANG': 'en_US.UTF-8', 'TERM': 'dumb', 'CI': '1', 'NO_COLOR': '1', 'DO_NOT_TRACK': '1',
        'HOME': str(home), 'TMPDIR': str(home / 'tmp'),
        'XDG_CONFIG_HOME': str(home / '.config'), 'XDG_CACHE_HOME': str(home / '.cache'),
        'GIT_CONFIG_GLOBAL': '/dev/null', 'GIT_CONFIG_NOSYSTEM': '1', 'GIT_TERMINAL_PROMPT': '0',
        'npm_config_userconfig': str(home / 'npmrc-user'), 'npm_config_globalconfig': str(home / 'npmrc-global'),
        'npm_config_cache': str(root / 'cache' / 'npm'), 'npm_config_prefix': str(home / 'npm-prefix'),
        'npm_config_update_notifier': 'false', 'npm_config_audit': 'false', 'npm_config_fund': 'false',
        'npm_config_manage_package_manager_versions': 'false',
        'YARN_CACHE_FOLDER': str(root / 'cache' / 'yarn'),
        'COREPACK_ENABLE_NETWORK': '0', 'COREPACK_ENABLE_AUTO_PIN': '0', 'COREPACK_HOME': str(home / 'corepack'),
        'NG_CLI_ANALYTICS': 'false', 'NEXT_TELEMETRY_DISABLED': '1',
    }


def scrub(s):
    s = re.sub(r'/private/tmp/np1-[^\s:\'"]*', '<tmp>', s)
    s = re.sub(r'/Users/[^\s:\'"]*', '<home>', s)
    return s.strip()[:160]


ERR_RX = re.compile(r'(?i)(\berr!|error|cannot find|not found|ENOENT|failed|fatal|ERR_PNPM)')


def err_head(log):
    try:
        for line in Path(log).read_text(errors='replace').splitlines():
            if ERR_RX.search(line):
                return scrub(line)
    except OSError:
        pass
    return None


class Run:
    """Per-repo log directory (outside Git) and a counter for log names."""

    def __init__(self, label):
        self.dir = LOGS / label
        self.dir.mkdir(parents=True, exist_ok=True)
        self.n = 0

    def log(self, tag):
        self.n += 1
        return self.dir / f'{self.n:02d}-{tag}.log'


def run(env, argv, cwd, lg, net=False, timeout=600, nice=True):
    """One command under the sandbox. Returns {rc, s, err}. rc 124 = timeout, killed."""
    cmd = ['sandbox-exec', '-p', profile(net)] + (['nice', '-n', '10'] if nice else []) + [str(a) for a in argv]
    t0 = time.monotonic()
    with open(lg, 'wb') as f:
        p = subprocess.Popen(cmd, cwd=str(cwd), env=env, stdin=subprocess.DEVNULL, stdout=f,
                             stderr=subprocess.STDOUT, start_new_session=True)
        try:
            rc = p.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except OSError:
                pass
            p.wait()
            rc = 124
    r = {'rc': rc, 's': round(time.monotonic() - t0, 1)}
    if rc != 0:
        r['err'] = err_head(lg)
    return r


def run_start(env, argv, cwd, lg, window):
    """Start a long-running command; 'up' if still alive after `window` seconds."""
    cmd = ['sandbox-exec', '-p', profile(False), 'nice', '-n', '10'] + [str(a) for a in argv]
    t0 = time.monotonic()
    with open(lg, 'wb') as f:
        p = subprocess.Popen(cmd, cwd=str(cwd), env=env, stdin=subprocess.DEVNULL, stdout=f,
                             stderr=subprocess.STDOUT, start_new_session=True)
        rc = None
        while time.monotonic() - t0 < window:
            rc = p.poll()
            if rc is not None:
                break
            time.sleep(0.5)
        up = rc is None
        if up:
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except OSError:
                pass
            p.wait()
    r = {'rc': 0 if up else rc, 'up': up, 's': round(time.monotonic() - t0, 1)}
    if not up and rc != 0:
        r['err'] = err_head(lg)
    return r


class Image:
    def __init__(self, label, size='40g'):
        self.dir = Path('/private/tmp') / f'np1-{label}-{secrets.token_hex(4)}'
        self.mnt = self.dir / 'mnt'
        self.size = size
        self.attached = False

    def __enter__(self):
        self.dir.mkdir(parents=True)
        self.mnt.mkdir()
        img = self.dir / 'vol.sparseimage'
        subprocess.run(['hdiutil', 'create', '-size', self.size, '-fs', 'APFS', '-volname', self.dir.name,
                        '-type', 'SPARSE', str(img)], check=True, capture_output=True)
        subprocess.run(['hdiutil', 'attach', '-nobrowse', '-noverify', '-noautoopen', '-mountpoint',
                        str(self.mnt), str(img)], check=True, capture_output=True)
        self.attached = True
        (self.mnt / '.metadata_never_index').touch()
        return self

    def __exit__(self, *a):
        self.close()

    def close(self):
        if self.attached:
            for i in range(12):
                if subprocess.run(['hdiutil', 'detach', str(self.mnt)], capture_output=True).returncode == 0:
                    break
                time.sleep(2 + i)
            else:
                subprocess.run(['hdiutil', 'detach', '-force', str(self.mnt)], capture_output=True)
            self.attached = False
        if self.dir.exists() and not os.path.ismount(self.mnt):
            shutil.rmtree(self.dir, ignore_errors=True)

    def free(self):
        os.sync()
        time.sleep(1.5)
        s = os.statvfs(self.mnt)
        return s.f_bavail * s.f_frsize


def host_free():
    s = os.statvfs('/private/tmp')
    return s.f_bavail * s.f_frsize


def load1():
    try:
        return round(os.getloadavg()[0], 1)
    except OSError:
        return None


# ------------------------------------------------------------------ small tree helpers
def shape(root):
    """(hash, entries) of relative path, kind, size or link target. No contents read."""
    h = hashlib.sha256()
    ents = []
    root = str(root)
    for dp, dns, fns in os.walk(root, followlinks=False):
        for nme in dns + fns:
            p = os.path.join(dp, nme)
            try:
                st = os.lstat(p)
            except OSError:
                continue
            f = st.st_mode & 0o170000
            rel = os.path.relpath(p, root)
            ents.append((rel, 'l', os.readlink(p)) if f == 0o120000 else
                        (rel, 'f', st.st_size) if f == 0o100000 else (rel, 'd', 0))
    for e in sorted(ents):
        h.update(repr(e).encode())
    return h.hexdigest(), len(ents)


def alloc_bytes(root):
    """Allocated bytes (st_blocks) of regular files, each inode once."""
    seen, total = set(), 0
    for dp, dns, fns in os.walk(str(root), followlinks=False):
        for f in fns:
            try:
                st = os.lstat(os.path.join(dp, f))
            except OSError:
                continue
            if (st.st_mode & 0o170000) != 0o100000 or (st.st_dev, st.st_ino) in seen:
                continue
            seen.add((st.st_dev, st.st_ino))
            total += st.st_blocks * 512
    return total


def multilinked(root):
    n = 0
    for dp, dns, fns in os.walk(str(root), followlinks=False):
        for f in fns:
            try:
                st = os.lstat(os.path.join(dp, f))
            except OSError:
                continue
            if (st.st_mode & 0o170000) == 0o100000 and st.st_nlink > 1:
                n += 1
    return n


def count_embeds(root, needle, maxbytes=2 << 20):
    """Files under root (<= maxbytes) containing the byte string `needle`, by top-level class."""
    out = {'bin_symlink': 0, 'state_file': 0, 'package_file': 0}
    nb = needle.encode()
    root = str(root)
    for dp, dns, fns in os.walk(root, followlinks=False):
        for nme in dns + fns:
            p = os.path.join(dp, nme)
            try:
                st = os.lstat(p)
            except OSError:
                continue
            f = st.st_mode & 0o170000
            rel = os.path.relpath(p, root)
            if f == 0o120000:
                if nb in os.readlink(p).encode():
                    out['bin_symlink'] += 1
            elif f == 0o100000 and st.st_size <= maxbytes:
                try:
                    data = open(p, 'rb').read()
                except OSError:
                    continue
                if nb in data:
                    cls = 'state_file' if (rel.startswith('.') and '/' not in rel) or rel.startswith('.pnpm') else 'package_file'
                    out[cls] += 1
    return out


def git(env, args, cwd, lg, net=False, timeout=900):
    return run(env, ['git'] + args, cwd, lg, net=net, timeout=timeout, nice=False)


# ------------------------------------------------------------------ package-manager commands
def native_install_argv(kind, offline):
    if kind == 'npm':
        return ['npm', 'ci', '--ignore-scripts', '--no-audit', '--no-fund'] + (['--offline'] if offline else [])
    return ['yarn', 'install', '--frozen-lockfile', '--ignore-scripts', '--non-interactive', '--no-progress'] + \
        (['--offline'] if offline else [])


def pnpm_flags(root):
    return [f'--store-dir={root}/store', f'--cache-dir={root}/cache/pnpm', '--config.node-linker=hoisted',
            '--config.package-import-method=clone', '--config.minimum-release-age=0', '--ignore-scripts']


def pnpm_readback(env, root, rn):
    """Guard: the store and cache pnpm WOULD use, given the flags, must be inside the image.
    Read back before any pnpm process that can install. Returns (ok, record)."""
    scratch = Path(root) / 'readback'
    scratch.mkdir(exist_ok=True)
    rec = {}
    ok = True
    for tag, argv in (('store', [PNPM, 'store', 'path', f'--store-dir={root}/store']),
                      ('cache', [PNPM, 'config', 'get', 'cache-dir', f'--cache-dir={root}/cache/pnpm'])):
        lg = rn.log(f'readback-{tag}')
        r = run(env, argv, scratch, lg, timeout=60, nice=False)
        out = Path(lg).read_text(errors='replace').strip().splitlines()
        val = out[-1].strip() if out else ''
        inside = r['rc'] == 0 and val.startswith(str(root) + '/')
        rec[tag] = 'inside' if inside else 'OUTSIDE'
        ok = ok and inside
    return ok, rec


def semver_satisfies_script():
    return TOOLS / 's2check.js'


S2_JS = r"""
const fs=require('fs'),path=require('path');
const semver=require(process.argv[2]);
const [,, , root]=process.argv;
const pkg=JSON.parse(fs.readFileSync(path.join(root,'package.json'),'utf8'));
const out={checked:0,missing:[],unsatisfied:[],optional_absent:0};
for(const sec of ['dependencies','devDependencies','optionalDependencies']){
  for(const [n,r] of Object.entries(pkg[sec]||{})){
    const p=path.join(root,'node_modules',n,'package.json');
    if(!fs.existsSync(p)){ if(sec==='optionalDependencies') out.optional_absent++; else out.missing.push(n); continue; }
    out.checked++;
    const v=JSON.parse(fs.readFileSync(p,'utf8')).version;
    if(semver.validRange(String(r)) && !String(r).includes(':') && !String(r).startsWith('npm:')){
      if(!semver.satisfies(v,String(r),{includePrerelease:true})) out.unsatisfied.push(n);
    }
  }
}
console.log(JSON.stringify(out));
"""
SAT_JS = "const s=require(process.argv[2]);console.log(String(s.satisfies(process.version,process.argv[3],{includePrerelease:true})))"


def install_helpers():
    (TOOLS / 'bin').mkdir(exist_ok=True)
    y = TOOLS / 'bin' / 'yarn'
    if not y.exists():
        y.symlink_to('../yarn/bin/yarn.js')
    (TOOLS / 's2check.js').write_text(S2_JS)
    (TOOLS / 'sat.js').write_text(SAT_JS)


def node_satisfies(range_):
    r = subprocess.run([str(NODE_BIN / 'node'), str(TOOLS / 'sat.js'), str(SEMVER), range_], capture_output=True, text=True)
    return {'true': True, 'false': False}.get(r.stdout.strip())


def s2(env, tree, rn):
    lg = rn.log('s2')
    run(env, [NODE_BIN / 'node', TOOLS / 's2check.js', SEMVER, tree], tree, lg, timeout=120, nice=False)
    try:
        return json.loads(Path(lg).read_text().strip().splitlines()[-1])
    except Exception:
        return {'error': True}


def npm_ls(env, tree, rn, tag):
    before = shape(tree / 'node_modules')
    lg = rn.log(f'npm-ls-{tag}')
    r = run(env, ['npm', 'ls', '--all', '--offline'], tree, lg, timeout=300, nice=False)
    txt = Path(lg).read_text(errors='replace')
    after = shape(tree / 'node_modules')
    probs = sum(txt.count(k) for k in ('missing:', 'invalid:', 'extraneous', 'ELSPROBLEMS', 'UNMET'))
    return {'rc': r['rc'], 'problem_keywords': probs, 'tree_changed': before != after,
            'hidden_lockfile_present': (tree / 'node_modules' / '.package-lock.json').exists()}


def pick_scripts(label, pkg):
    sc = pkg.get('scripts') or {}
    build = DECLARED_BUILD.get(label)
    if build not in sc:
        build = next((k for k in ('build', 'compile') if k in sc), None)
    test = 'test' if 'test' in sc else None
    start = next((k for k in ('start', 'dev', 'serve') if k in sc), None)
    return build, test, start


def checks(env, tree, kind, label, rn, tag):
    """Declared build, test and start/smoke on one tree. Order is fixed: build, test, start."""
    pkg = D.read_json(tree / 'package.json') or {}
    build, test, start = pick_scripts(label, pkg)
    runner = ['npm', 'run'] if kind == 'npm' else ['yarn', 'run']
    res = {'commands': {'build': build, 'test': test, 'start': start or 'smoke:require'}}
    res['build'] = run(env, runner + [build], tree, rn.log(f'{tag}-build'), timeout=BUILD_TIMEOUT) if build else None
    res['test'] = run(env, runner + [test], tree, rn.log(f'{tag}-test'), timeout=TEST_TIMEOUT) if test else None
    if start:
        res['start'] = run_start(env, runner + [start], tree, rn.log(f'{tag}-start'), START_WINDOW)
    else:
        res['start'] = run(env, [NODE_BIN / 'node', '-e', 'require(process.cwd())'], tree, rn.log(f'{tag}-smoke'), timeout=60, nice=False)
        res['start']['smoke'] = True
    return res


def status_counts(env, tree, rn, tag):
    lg = rn.log(f'status-{tag}')
    run(env, ['git', 'status', '--porcelain'], tree, lg, timeout=120, nice=False)
    n = len([x for x in Path(lg).read_text(errors='replace').splitlines() if x.strip()])
    lg2 = rn.log(f'diff-{tag}')
    r = run(env, ['git', 'diff', '--quiet'], tree, lg2, timeout=120, nice=False)
    return {'porcelain_lines': n, 'tracked_files_unchanged': r['rc'] == 0}


# ------------------------------------------------------------------ one repository
def fetch_source(label, url, sha):
    """Read-only fetch of the pinned commit into SRC/<label> (outside every image)."""
    d = SRC / label
    if d.exists():
        shutil.rmtree(d)
    d.mkdir(parents=True)
    rn = Run(label)
    env = base_env(SRC / f'_{label}-home')
    r1 = git(env, ['init', '-q'], d, rn.log('git-init'))
    r2 = git(env, ['fetch', '-q', '--depth', '1', url, sha], d, rn.log('git-fetch'), net=True, timeout=900)
    r3 = git(env, ['checkout', '-q', '--detach', 'FETCH_HEAD'], d, rn.log('git-checkout'))
    full = None
    if r3['rc'] == 0:
        lg = rn.log('git-head')
        git(env, ['rev-parse', 'HEAD'], d, lg)
        full = Path(lg).read_text().strip().splitlines()[-1]
    return full, (r1['rc'] == r2['rc'] == r3['rc'] == 0)


def tree_pkg_stats(nm):
    ents = shape(nm)[1] if Path(nm).exists() else 0
    return {'entries': ents}


def native_arm(label, spec_kind, src, rn, host):
    """Image P: native install in the user's main checkout, plain Git worktrees at N=5, checks."""
    rec = {'arm': 'native'}
    with Image(f'{label}-nat') as im:
        root = im.mnt
        env = base_env(root)
        main = root / 'main'
        git(env, ['clone', '-q', '--local', '--no-hardlinks', str(src), str(main)], root, rn.log('nat-clone'))
        wts = [root / 'wt' / f'p{i}' for i in range(1, N)]
        for w in wts:
            git(env, ['worktree', 'add', '-q', '--detach', str(w)], main, rn.log('nat-wt'))
        rec['fetch_install'] = run(env, native_install_argv(spec_kind, False), main, rn.log('nat-install'), net=True, timeout=INSTALL_TIMEOUT)
        if rec['fetch_install']['rc'] != 0:
            rec['native_install_ok'] = False
            return rec, None
        rec['native_install_ok'] = True
        nm = main / 'node_modules'
        rec['tree'] = tree_pkg_stats(nm)
        # install-script scan of the installed tree (design row 'any installed package declaring ...')
        scr = D.scan_installed_scripts(nm)
        rec['install_scripts'] = {'count': len(scr), 'packages': {k: v for k, v in sorted(scr.items())}, 'scanner': 'package-roots'}
        sets = {'pkgs': D.installed_pkg_set(nm), 'bins': D.bin_names(nm)}
        # plain Git arm: 4 added worktrees, offline installs from the in-image cache
        f0 = im.free()
        installs = [run(env, native_install_argv(spec_kind, True), w, rn.log(f'nat-wt-install'), timeout=INSTALL_TIMEOUT) for w in wts]
        f1 = im.free()
        rec['plain_added'] = {'worktrees': len(wts), 'free_delta_bytes': f0 - f1, 'install_rcs': [x['rc'] for x in installs]}
        rec['status'] = status_counts(env, main, rn, 'nat')
        if spec_kind == 'npm':
            rec['npm_ls'] = npm_ls(env, main, rn, 'nat')
        rec['s2'] = s2(env, main, rn)
        rec['checks'] = checks(env, main, spec_kind, label, rn, 'nat')
        return rec, sets


def engine_arm(label, spec_kind, src, lockfile, rn, host):
    """Image E: pnpm engine trees (stage, import, install, publish) at N=5, store counted once, checks."""
    rec = {'arm': 'engine', 'pnpm_version_expected': EXPECT_PNPM}
    with Image(f'{label}-eng') as im:
        root = im.mnt
        env = base_env(root)
        main = root / 'main'
        git(env, ['clone', '-q', '--local', '--no-hardlinks', str(src), str(main)], root, rn.log('eng-clone'))
        wts = [root / 'wt' / f'e{i}' for i in range(1, N)]
        for w in wts:
            git(env, ['worktree', 'add', '-q', '--detach', str(w)], main, rn.log('eng-wt'))
        flags = pnpm_flags(root)
        lock_src = main / lockfile
        guard = []
        f_start = im.free()
        steps = []
        published = []
        first_lock = None
        for i, w in enumerate(wts, 1):
            stage = root / 'stage' / f's{i}'
            stage.mkdir(parents=True)
            pj = json.loads((main / 'package.json').read_text())
            pj.pop('packageManager', None)
            (stage / 'package.json').write_text(json.dumps(pj, indent=2))
            shutil.copy(lock_src, stage / lockfile)
            step = {'i': i}
            ok, gr = pnpm_readback(env, root, rn)
            guard.append(gr)
            if not ok:
                step['guard_fired'] = True
                steps.append(step)
                break
            if i == 1:
                step['import'] = run(env, [PNPM, 'import'] + flags, stage, rn.log('eng-import'), net=True, timeout=INSTALL_TIMEOUT)
                if step['import']['rc'] != 0:
                    steps.append(step)
                    break
                first_lock = stage / 'pnpm-lock.yaml'
                step['install'] = run(env, [PNPM, 'install', '--frozen-lockfile'] + flags, stage, rn.log('eng-install'), net=True, timeout=INSTALL_TIMEOUT)
            else:
                # same inputs as worktree 1: reuse the generated pnpm lockfile, store is warm, no network
                shutil.copy(first_lock, stage / 'pnpm-lock.yaml')
                step['install'] = run(env, [PNPM, 'install', '--frozen-lockfile', '--offline'] + flags, stage, rn.log('eng-install'), timeout=INSTALL_TIMEOUT)
            if step['install']['rc'] != 0 or not (stage / 'node_modules').is_dir():
                steps.append(step)
                break
            step['stage_entries'] = sorted(x for x in os.listdir(stage) if x != 'node_modules')
            if i == 1:
                step['stage_path_embeds'] = count_embeds(stage / 'node_modules', str(stage))
                step['free_after_first'] = im.free()
            # publication: one exclusive rename, same volume
            dst = w / 'node_modules'
            if dst.exists():
                step['publish'] = 'refused-exists'
            else:
                os.rename(stage / 'node_modules', dst)
                step['publish'] = 'ok'
                published.append(w)
            steps.append(step)
        f_end = im.free()
        rec['steps'] = steps
        rec['guard'] = guard
        rec['guard_fired'] = any(any(v != 'inside' for v in g.values()) for g in guard)
        rec['engine_added'] = {'worktrees_published': len(published), 'free_delta_bytes': f_start - f_end,
                               'free_delta_first_bytes': (f_start - steps[0]['free_after_first']) if steps and 'free_after_first' in steps[0] else None}
        rec['store_alloc_bytes'] = alloc_bytes(root / 'store')
        if not published:
            return rec, None
        e1 = published[0]
        nm = e1 / 'node_modules'
        rec['multilinked_files'] = multilinked(nm)
        rec['tree'] = tree_pkg_stats(nm)
        rec['bins_dir_symlinks_relative'] = all(not os.readlink(os.path.join(nm, '.bin', f)).startswith('/')
                                                for f in os.listdir(nm / '.bin') if os.path.islink(os.path.join(nm, '.bin', f))) if (nm / '.bin').is_dir() else None
        rec['pnpm_state_files'] = sorted(x for x in os.listdir(nm) if x.startswith('.') and x != '.bin')
        rec['status'] = status_counts(env, e1, rn, 'eng')
        lock_pnpm = root / 'stage' / 's1' / 'pnpm-lock.yaml'
        sets = {'pkgs': D.installed_pkg_set(nm), 'bins': D.bin_names(nm), 'lock': D.pnpm_lock_packages(lock_pnpm) if lock_pnpm.exists() else set()}
        rec['s2'] = s2(env, e1, rn)
        if spec_kind == 'npm':
            rec['npm_ls'] = npm_ls(env, e1, rn, 'eng')
        rec['checks'] = checks(env, e1, spec_kind, label, rn, 'eng')
        return rec, sets


def verdict(nat, eng):
    """pass / fail / n/a(native fails or no command) per check."""
    out = {}
    for k in ('build', 'test', 'start'):
        n, e = (nat or {}).get(k), (eng or {}).get(k)
        if n is None:
            out[k] = 'n/a: no command'
        elif n['rc'] != 0:
            out[k] = 'n/a: fails natively'
        elif e is None:
            out[k] = 'fail: engine tree not built'
        else:
            out[k] = 'pass' if e['rc'] == 0 else 'fail'
    return out


def repo_run(label, url, sha, own, mode, name, host, only_detect=False):
    rec = {'kind': 'repo', 'label': label, 'repo': url.removeprefix('https://github.com/').removesuffix('.git'),
           'name': name, 'own': own, 'mode': mode, 'pin': sha}
    rn = Run(label)
    full, ok = fetch_source(label, url, sha)
    rec['sha'] = full
    if not ok:
        rec['fetch_source'] = 'failed'
        return rec
    src = SRC / label
    st = D.detect_static(src, node_satisfies)
    rec['detect'] = st
    rec['tracked_files'] = None
    if st['decision'] == 'refuse':
        rec['not_run'] = 'refused: ' + ','.join(r for r in st['reasons'] if r in ('R_RC_REGISTRY_OR_AUTH', 'R_RESOLVED_HOST'))
        return rec
    runnable = st['kind'] in ('npm', 'yarn-classic') and st['lockfileVersion'] in (1, 2, 3) and 'R_WORKSPACES' not in st['reasons'] \
        and 'R_NPM_LOCK_V1' not in st['reasons']
    if mode == 'detect' or not runnable:
        rec['not_run'] = 'detection falls back: ' + ','.join(st['reasons']) if st['reasons'] else 'detect-only'
        return rec
    kind = 'npm' if st['kind'] == 'npm' else 'yarn'
    nat, nsets = native_arm(label, kind, src, rn, host)
    rec['native'] = nat
    eng, esets = engine_arm(label, kind, src, st['lockfile'], rn, host) if nat.get('native_install_ok') else ({'arm': 'engine', 'skipped': 'native install failed'}, None)
    rec['engine'] = eng
    if nsets and esets:
        n, e = nsets['pkgs'], esets['pkgs']
        rec['tree_compare'] = {'native_pkgs': len(n), 'engine_pkgs': len(e), 'only_native': len(n - e), 'only_engine': len(e - n),
                               'only_native_sample': sorted(n - e)[:8], 'only_engine_sample': sorted(e - n)[:8],
                               'bins_native': len(nsets['bins']), 'bins_engine': len(esets['bins']),
                               'bins_only_native': sorted(set(nsets['bins']) - set(esets['bins']))[:12],
                               'bins_only_engine': sorted(set(esets['bins']) - set(nsets['bins']))[:12]}
        # S1: lockfile level. Versions pnpm locked that the native lockfile does not name, and the reverse.
        if st['kind'] == 'npm':
            native_lock = D.npm_lock_parse(src / st['lockfile'])[0]
        else:
            native_lock = D.yarn_lock_parse(src / 'yarn.lock')[0]
        pl = esets['lock']
        rec['s1'] = {'native_lock_pkgs': len(native_lock), 'pnpm_lock_pkgs': len(pl), 'only_pnpm': len(pl - native_lock),
                     'only_native': len(native_lock - pl), 'only_pnpm_sample': sorted(pl - native_lock)[:8]}
    rec['verdict'] = verdict((nat or {}).get('checks'), (eng or {}).get('checks')) if nat.get('native_install_ok') else None
    # saving at N=5, the user's own main checkout counted in both arms, the store counted once
    pa = (nat.get('plain_added') or {}).get('free_delta_bytes')
    ea = (eng.get('engine_added') or {}).get('free_delta_bytes')
    if pa is not None and ea is not None and eng.get('engine_added', {}).get('worktrees_published') == N - 1:
        d = pa / (N - 1)
        plain5, eng5 = d + pa, d + ea
        rec['saving_n5'] = {'plain_added_bytes': pa, 'engine_added_bytes_store_once': ea, 'main_checkout_bytes_est': round(d),
                            'plain_total_bytes': round(plain5), 'engine_total_bytes': round(eng5),
                            'saved_fraction': round(1 - eng5 / plain5, 4) if plain5 > 0 else None,
                            'gap_above_floor': (pa - ea) >= FLOOR}
    return rec


# ------------------------------------------------------------------ guard on the default store (stat only)
def default_store_fingerprint():
    """stat() only, never open or list. Other pnpm users on this machine can change these."""
    paths = [f'{REAL_HOME}/Library/pnpm', f'{REAL_HOME}/Library/pnpm/store', f'{REAL_HOME}/Library/pnpm/store/v11',
             f'{REAL_HOME}/Library/pnpm/store/v11/projects', f'{REAL_HOME}/Library/pnpm/package-manager-store',
             f'{REAL_HOME}/.npmrc', f'{REAL_HOME}/.npm', f'{REAL_HOME}/Library/Caches/pnpm']
    fp = {}
    for p in paths:
        try:
            st = os.stat(p)
            fp[p.replace(REAL_HOME, '~')] = [st.st_mtime_ns, st.st_nlink]
        except OSError:
            fp[p.replace(REAL_HOME, '~')] = None
    return fp


def pinned_info():
    def sha(p):
        h = hashlib.sha256()
        with open(p, 'rb') as f:
            while c := f.read(1 << 20):
                h.update(c)
        return h.hexdigest()
    env = base_env('/private/tmp/np1-scratch-ver')
    Path('/private/tmp/np1-scratch-ver').mkdir(exist_ok=True)
    lg = LOGS / 'pnpm-version.log'
    LOGS.mkdir(parents=True, exist_ok=True)
    run(env, [PNPM, '--version'], '/private/tmp/np1-scratch-ver', lg, timeout=60, nice=False)
    ver = lg.read_text().strip().splitlines()[-1]
    return {'pnpm_version': ver, 'pnpm_launcher_sha256': sha(PNPM),
            'pnpm_native_sha256': sha(PNPM_NATIVE) if PNPM_NATIVE.exists() else None,
            'node': subprocess.run([str(NODE_BIN / 'node'), '-v'], capture_output=True, text=True).stdout.strip(),
            'npm': subprocess.run([str(NODE_BIN / 'node'), str(NODE_BIN.parent / 'lib/node_modules/npm/bin/npm-cli.js'), '-v'], capture_output=True, text=True).stdout.strip(),
            'yarn': '1.22.19'}


def append(rec):
    OUT.mkdir(parents=True, exist_ok=True)
    s = json.dumps(rec, sort_keys=True)
    if '/Users/' in s or '/private/tmp' in s:
        raise SystemExit('leak check failed: absolute path in record')
    with open(OUT / 'np1.jsonl', 'a') as f:
        f.write(s + '\n')


def main():
    cmd = sys.argv[1] if len(sys.argv) > 1 else 'run'
    labels = [a for a in sys.argv[2:] if not a.startswith('--')]
    rerun = '--rerun' in sys.argv
    if cmd == 'selftest':
        import selftest
        return selftest.main()
    install_helpers()
    LOGS.mkdir(parents=True, exist_ok=True)
    SRC.mkdir(parents=True, exist_ok=True)
    fp0 = default_store_fingerprint()
    pin = pinned_info()
    if pin['pnpm_version'] != EXPECT_PNPM:
        raise SystemExit(f'unexpected pnpm {pin["pnpm_version"]}')
    free = host_free()
    if free < 80 * GiB:
        raise SystemExit('host free space below 80 GiB')
    append({'kind': 'host', 'rerun': rerun, 'host_free_bytes': free, 'load1': load1(), 'tools': pin, 'n': N,
            'flags': [f.split('=')[0] if f.startswith('--store') or f.startswith('--cache') else f for f in pnpm_flags('<image>')],
            'timeouts_s': {'build': BUILD_TIMEOUT, 'test': TEST_TIMEOUT, 'install': INSTALL_TIMEOUT, 'start_window': START_WINDOW},
            'started': time.strftime('%Y-%m-%dT%H:%M:%S%z')})
    for (label, url, sha, own, mode, name) in REPOS:
        if labels and label not in labels:
            continue
        t0 = time.monotonic()
        try:
            rec = repo_run(label, url, sha, own, mode, name, None)
        except Exception as e:  # recorded, not retried
            rec = {'kind': 'repo', 'label': label, 'name': name, 'harness_exception': f'{type(e).__name__}: {scrub(str(e))}'}
        rec['elapsed_s'] = round(time.monotonic() - t0)
        if rerun:
            rec['rerun_supersedes_first_record'] = 'public GitHub tarball host was classified as refuse; now a fall-back reason (R_EXOTIC_SOURCE)'
        rec['load1_end'] = load1()
        append(rec)
        print(label, name, rec.get('not_run') or rec.get('verdict') or rec.get('harness_exception'), flush=True)
        shutil.rmtree(SRC / label, ignore_errors=True)
        shutil.rmtree(SRC / f'_{label}-home', ignore_errors=True)
    fp1 = default_store_fingerprint()
    append({'kind': 'default_store_stat_guard', 'unchanged': fp0 == fp1,
            'note': 'stat() of a few default store and cache directories before and after; other pnpm users on the host can change them',
            'changed': sorted(k for k in fp0 if fp0[k] != fp1[k])})
    print('done', flush=True)


if __name__ == '__main__':
    main()
