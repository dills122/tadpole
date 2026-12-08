"""SPIKE-RUST helpers (throwaway, stdlib only).

Everything here works on disposable data inside isolated hdiutil APFS images
that this process created. The toolchain is run by absolute path; CARGO_HOME,
HOME and TMPDIR point into the image; every cargo, rustc and test process runs
under a per-process sandbox-exec profile that denies the owner's whole home
directory (except the one toolchain directory), denies writes outside the
image and, after the single fetch, denies the network. Records carry counts,
bytes and exit codes; command output is kept only in a private log directory
inside the image and never written to the committed data.
"""
import ctypes, hashlib, json, os, re, secrets, shutil, signal, subprocess, sys, time
from pathlib import Path

libc = ctypes.CDLL(None, use_errno=True)
HOME = str(Path.home())


# ---------------------------------------------------------------- image
class Image:
    """One isolated APFS sparse image mounted under /private/tmp. Only ever
    detaches the mount point it created itself."""

    def __init__(self, label, size='40g'):
        self.label, self.size = label, size
        self.dir = Path('/private/tmp') / f'tprt-{label}-{secrets.token_hex(4)}'
        self.mnt = self.dir / 'mnt'
        self.attached = False

    def attach(self):
        self.dir.mkdir(parents=True)
        self.mnt.mkdir()
        img = self.dir / 'vol.sparseimage'
        run_plain(['hdiutil', 'create', '-size', self.size, '-fs', 'APFS', '-volname', self.dir.name,
                   '-type', 'SPARSE', str(img)])
        run_plain(['hdiutil', 'attach', '-nobrowse', '-noverify', '-noautoopen', '-mountpoint',
                   str(self.mnt), str(img)])
        self.attached = True
        (self.mnt / '.metadata_never_index').touch()
        self.mnt = Path(os.path.realpath(self.mnt))
        return self

    def __enter__(self):
        return self.attach()

    def __exit__(self, *a):
        self.close()

    def close(self):
        if self.attached:
            for i in range(12):
                r = subprocess.run(['hdiutil', 'detach', str(self.mnt)], capture_output=True)
                if r.returncode == 0:
                    break
                time.sleep(2 + i)
            else:
                subprocess.run(['hdiutil', 'detach', '-force', str(self.mnt)], capture_output=True)
            self.attached = False
        if self.dir.exists() and not os.path.ismount(self.mnt):
            shutil.rmtree(self.dir, ignore_errors=True)

    def free(self):
        """Free bytes after sync, read until two consecutive readings agree."""
        os.sync()
        prev, vals = None, []
        for _ in range(10):
            time.sleep(1.0)
            s = os.statvfs(self.mnt)
            cur = s.f_bavail * s.f_frsize
            vals.append(cur)
            if cur == prev:
                return cur
            prev = cur
        return vals[-1]


def run_plain(argv, **kw):
    r = subprocess.run(argv, capture_output=True, **kw)
    if r.returncode:
        raise RuntimeError(f'{argv[0]} {argv[1] if len(argv) > 1 else ""} failed rc={r.returncode}')
    return r


# ---------------------------------------------------------------- toolchain
def find_toolchain():
    """The sysroot of the already installed toolchain, found once through the
    rustup proxy (the one place the owner's rustup settings are consulted;
    disclosed in the evidence). Binaries are then run by absolute path."""
    out = subprocess.run(['rustc', '--print', 'sysroot'], capture_output=True, text=True, check=True).stdout.strip()
    tc = Path(out)
    for b in ('cargo', 'rustc', 'rustdoc'):
        if not (tc / 'bin' / b).exists():
            raise SystemExit(f'toolchain binary missing: {b}')
    return tc


def tool_versions(tc, env, profile):
    res = {}
    for name in ('cargo', 'rustc'):
        r = subprocess.run(sandbox_argv(profile, [str(tc / 'bin' / name), '-vV']), env=env, cwd='/', capture_output=True, text=True)
        d = {k.strip(): v.strip() for k, v in (l.split(':', 1) for l in r.stdout.splitlines() if ':' in l)}
        d['first_line'] = r.stdout.splitlines()[0] if r.stdout else ''
        d.setdefault('release', d['first_line'].split(' ')[1] if ' ' in d['first_line'] else None)
        res[name] = d
    return res


# ---------------------------------------------------------------- sandbox
def profile(mnt, tc, network):
    """sandbox-exec profile. Later rules win. Reads of the owner's home are
    denied except the toolchain; writes are denied except the image."""
    mnt, tc = str(mnt), str(tc)
    L = ['(version 1)', '(allow default)',
         f'(deny file-read* (subpath "{HOME}"))',
         f'(allow file-read* (subpath "{tc}"))',
         # ancestors of the toolchain directory: metadata only, so paths resolve
    ]
    parts = Path(tc).parents
    for p in parts:
        if str(p).startswith(HOME):
            L.append(f'(allow file-read-metadata (literal "{p}"))')
    L += ['(deny file-write*)',
          f'(allow file-write* (subpath "{mnt}") (literal "/dev/null") (literal "/dev/dtracehelper")'
          ' (regex #"^/dev/tty") (regex #"^/dev/fd/"))']
    if not network:
        L += ['(deny network*)', '(allow network* (remote ip "localhost:*"))', '(allow network* (remote unix-socket))']
    return '\n'.join(L)


def sandbox_argv(prof, argv, nice=False):
    pre = ['sandbox-exec', '-p', prof]
    if nice:
        pre += ['nice', '-n', '15']
    return pre + list(argv)


def cargo_env(mnt, tc, jobs=4, extra=None, offline=True):
    home = Path(mnt) / 'home'
    for d in ('', 'tmp', '.config', '.cache'):
        (home / d).mkdir(parents=True, exist_ok=True)
    env = {'PATH': f'{tc}/bin:/usr/bin:/bin:/usr/sbin:/sbin', 'LANG': 'en_US.UTF-8', 'TERM': 'dumb',
           'HOME': str(home), 'TMPDIR': str(home / 'tmp'), 'XDG_CONFIG_HOME': str(home / '.config'),
           'XDG_CACHE_HOME': str(home / '.cache'),
           'CARGO_HOME': str(Path(mnt) / 'cargo-home'),
           'RUSTC': str(tc / 'bin' / 'rustc'), 'RUSTDOC': str(tc / 'bin' / 'rustdoc'),
           'CARGO_BUILD_JOBS': str(jobs), 'CARGO_TERM_COLOR': 'never', 'CARGO_TERM_PROGRESS_WHEN': 'never',
           'GIT_CONFIG_GLOBAL': '/dev/null', 'GIT_CONFIG_NOSYSTEM': '1', 'GIT_TERMINAL_PROMPT': '0',
           'NO_COLOR': '1', 'CI': '1', 'RUST_BACKTRACE': '0'}
    if offline:
        env['CARGO_NET_OFFLINE'] = 'true'
    if extra:
        env.update(extra)
    return env


# ---------------------------------------------------------------- run
def run_cmd(argv, cwd, env, prof, logdir, tag, timeout=2700, nice=True):
    """Run under the sandbox, output to files, rusage by wait4 (includes the
    waited-for descendants: cargo waits for rustc). Returns a record."""
    logdir = Path(logdir)
    logdir.mkdir(parents=True, exist_ok=True)
    so, se = logdir / f'{tag}.out', logdir / f'{tag}.err'
    t0 = time.monotonic()
    with open(so, 'wb') as fo, open(se, 'wb') as fe:
        p = subprocess.Popen(sandbox_argv(prof, argv, nice), cwd=cwd, env=env, stdout=fo, stderr=fe,
                             start_new_session=True)
        status = ru = None
        timed_out = False
        while True:
            pid, st, r = os.wait4(p.pid, os.WNOHANG)
            if pid:
                status, ru = st, r
                break
            if time.monotonic() - t0 > timeout:
                timed_out = True
                try:
                    os.killpg(p.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                _, status, ru = os.wait4(p.pid, 0)
                break
            time.sleep(0.5)
        p.returncode = 0
    rc = 124 if timed_out else (os.waitstatus_to_exitcode(status))
    return {'tag': tag, 'rc': rc, 'wall_s': round(time.monotonic() - t0, 1),
            'cpu_user_s': round(ru.ru_utime, 1), 'cpu_sys_s': round(ru.ru_stime, 1),
            'cpu_s': round(ru.ru_utime + ru.ru_stime, 1), 'out': str(so), 'err': str(se)}


def clean_rec(rec):
    r = {k: v for k, v in rec.items() if k not in ('out', 'err')}
    return r


# ---------------------------------------------------------------- cargo json
def parse_units(out_path):
    """Per-unit records from `--message-format=json` output: package name and
    version only (no paths), kind, class (registry or path), fresh flag."""
    units, bs_exec = [], 0
    with open(out_path, 'rb') as f:
        for line in f:
            if not line.startswith(b'{'):
                continue
            try:
                m = json.loads(line)
            except ValueError:
                continue
            reason = m.get('reason')
            if reason == 'build-script-executed':
                bs_exec += 1
            if reason != 'compiler-artifact':
                continue
            pid = m.get('package_id', '')
            cls = 'registry' if pid.startswith(('registry+', 'sparse+')) else 'path' if pid.startswith('path+') else 'other'
            nv = pid.rsplit('#', 1)[-1]
            if '@' not in nv:  # old format: "name version (source)"
                nv = nv.split(' ')[0] + '@' + (nv.split(' ')[1] if ' ' in nv else '')
            tgt = m.get('target', {})
            prof = m.get('profile', {})
            units.append({'pkg': nv, 'target': tgt.get('name'), 'kind': ','.join(tgt.get('kind', [])),
                          'test': bool(prof.get('test')), 'class': cls, 'fresh': bool(m.get('fresh')),
                          'filenames': m.get('filenames', []), 'executable': m.get('executable')})
    return units, bs_exec


def unit_summary(units, bs_exec):
    """Unique units (a unit seen by two commands counts once; it is rebuilt if
    any command rebuilt it)."""
    uniq = {}
    for x in units:
        k = (x['pkg'], x['target'], x['kind'], x['test'], x['class'])
        uniq[k] = uniq.get(k, True) and x['fresh']
    s = {'units': len(uniq), 'build_scripts_executed': bs_exec}
    for cls in ('registry', 'path', 'other'):
        u = {k: f for k, f in uniq.items() if k[4] == cls}
        s[cls] = {'units': len(u), 'fresh': sum(u.values()), 'rebuilt': sum(not f for f in u.values())}
    s['rebuilt_path_units'] = sorted(f"{k[1]}:{k[2]}{':test' if k[3] else ''}" for k, f in uniq.items()
                                     if k[4] == 'path' and not f)
    s['rebuilt_registry_units'] = sorted(f"{k[0]}:{k[2]}" for k, f in uniq.items() if k[4] == 'registry' and not f)
    return s


def compact_units(units):
    return [{k: v for k, v in x.items() if k not in ('filenames', 'executable')} for x in units]


def stderr_flags(err_path):
    t = Path(err_path).read_text(errors='replace')
    return {'blocking_on_lock': t.count('Blocking waiting for file lock'),
            'compiling_lines': len(re.findall(r'^\s*Compiling ', t, re.M)),
            'error_lines': len(re.findall(r'^error', t, re.M)),
            'warning_lines': len(re.findall(r'^warning', t, re.M))}


def registry_files(units):
    """name -> path of the output files of registry units (cache dir files)."""
    res = {}
    for x in units:
        if x['class'] != 'registry':
            continue
        for fn in x['filenames']:
            if os.path.isfile(fn) and not os.path.islink(fn):
                res[os.path.basename(fn)] = fn
    return res


def sha256_file(p):
    h = hashlib.sha256()
    with open(p, 'rb') as f:
        while c := f.read(1 << 20):
            h.update(c)
    return h.hexdigest()


def compare_registry(a_files, b_files):
    both = sorted(set(a_files) & set(b_files))
    differ = [n for n in both if sha256_file(a_files[n]) != sha256_file(b_files[n])]
    return {'names_a': len(a_files), 'names_b': len(b_files), 'in_both': len(both),
            'only_a': len(set(a_files) - set(b_files)), 'only_b': len(set(b_files) - set(a_files)),
            'differ': len(differ), 'differ_names': differ[:20]}


# ---------------------------------------------------------------- clone, sizes, manifest
def clonefile(src, dst):
    if libc.clonefile(os.fsencode(str(src)), os.fsencode(str(dst)), 0):
        e = ctypes.get_errno()
        raise OSError(e, os.strerror(e))


def alloc_split(target):
    """Allocated bytes (st_blocks * 512, hard links counted once) of regular
    files under target, by directory. Cannot see clone sharing."""
    seen, tot, split = set(), 0, {}
    target = str(target)
    for dp, dns, fns in os.walk(target, followlinks=False):
        for f in fns:
            p = os.path.join(dp, f)
            try:
                st = os.lstat(p)
            except OSError:
                continue
            if (st.st_mode & 0o170000) != 0o100000 or (st.st_dev, st.st_ino) in seen:
                continue
            seen.add((st.st_dev, st.st_ino))
            b = st.st_blocks * 512
            tot += b
            rel = os.path.relpath(p, target).split(os.sep)
            key = '/'.join(rel[:2]) if len(rel) > 2 else (rel[0] if len(rel) == 2 else '.')
            split[key] = split.get(key, 0) + b
    return {'total': tot, 'files': len(seen), 'split': dict(sorted(split.items()))}


def manifest_hash(root):
    """sha256 over sorted (relpath, kind, size, mtime_ns) of everything."""
    ents = []
    root = str(root)
    for dp, dns, fns in os.walk(root, followlinks=False):
        for n in dns + fns:
            p = os.path.join(dp, n)
            try:
                st = os.lstat(p)
            except OSError:
                continue
            ents.append((os.path.relpath(p, root), st.st_mode & 0o170000, st.st_size, st.st_mtime_ns))
    ents.sort()
    h = hashlib.sha256()
    for e in ents:
        h.update(repr(e).encode())
    return {'sha256': h.hexdigest(), 'entries': len(ents)}


def git(args, cwd, check=True):
    env = {'PATH': '/usr/bin:/bin:/usr/sbin:/sbin', 'GIT_CONFIG_GLOBAL': '/dev/null', 'GIT_CONFIG_NOSYSTEM': '1',
           'GIT_TERMINAL_PROMPT': '0', 'HOME': '/private/tmp', 'LANG': 'en_US.UTF-8'}
    r = subprocess.run(['git'] + list(args), cwd=cwd, env=env, capture_output=True, text=True)
    if check and r.returncode:
        raise RuntimeError(f'git {args[0]} failed rc={r.returncode}')
    return r


def write_json(path, obj, forbidden=()):
    s = json.dumps(obj, indent=1, sort_keys=True)
    for f in list(forbidden) + [HOME, '/Users/']:
        if f and f in s:
            raise SystemExit('leak check failed')
    Path(path).parent.mkdir(parents=True, exist_ok=True)
    Path(path).write_text(s + '\n')


def load1():
    return os.getloadavg()[0]
