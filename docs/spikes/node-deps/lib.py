"""SPIKE-NODE helpers (throwaway, stdlib only).

Everything here works on disposable data inside an isolated hdiutil APFS image
that this process created. Nothing reads or writes the user's package-manager
caches or config: every command gets a throwaway HOME and per-process env
that point into the image. Outputs carry R-labels and aggregates only; command
output is never stored, only exit codes and counted categories.
"""
import contextlib, ctypes, fcntl, hashlib, json, os, re, secrets, shutil, struct
import subprocess, sys, time
from pathlib import Path

F_LOG2PHYS_EXT = 65
BLK = 4096
libc = ctypes.CDLL(None, use_errno=True)

# ---------------------------------------------------------------- image
class Image:
    """One isolated APFS sparse image, mounted under /private/tmp. Only ever
    detaches the mount point it created itself."""

    def __init__(self, label, size='24g'):
        self.label = label
        self.size = size
        self.dir = Path('/private/tmp') / f'tpnd77-{label}-{secrets.token_hex(4)}'
        self.mnt = self.dir / 'mnt'
        self.attached = False

    def __enter__(self):
        self.dir.mkdir(parents=True)
        self.mnt.mkdir()
        img = self.dir / 'vol.sparseimage'
        run_plain(['hdiutil', 'create', '-size', self.size, '-fs', 'APFS', '-volname', self.dir.name,
                   '-type', 'SPARSE', str(img)])
        run_plain(['hdiutil', 'attach', '-nobrowse', '-noverify', '-noautoopen', '-mountpoint',
                   str(self.mnt), str(img)])
        self.attached = True
        (self.mnt / '.metadata_never_index').touch()
        return self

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
        os.sync()
        time.sleep(1.0)
        s = os.statvfs(self.mnt)
        return s.f_bavail * s.f_frsize


def run_plain(argv, **kw):
    r = subprocess.run(argv, capture_output=True, **kw)
    if r.returncode:
        raise RuntimeError(f'{argv[0]} {argv[1]} failed rc={r.returncode}')
    return r


# ---------------------------------------------------------------- env
def pm_env(img_root, extra=None):
    """Per-process environment: throwaway HOME inside the image, caches and
    config redirected into the image, no inherited npm/yarn/pnpm/bun config."""
    home = Path(img_root) / 'home'
    for d in ('', '.config', '.cache', '.local/share', '.local/state', 'tmp'):
        (home / d).mkdir(parents=True, exist_ok=True)
    node_bin = os.path.dirname(shutil.which('node'))
    bun_bin = os.path.dirname(shutil.which('bun') or '/nonexistent/bun')
    env = {'PATH': f'{node_bin}:{bun_bin}:/usr/bin:/bin:/usr/sbin:/sbin', 'LANG': 'en_US.UTF-8', 'TERM': 'dumb'}
    env.update({
        'HOME': str(home), 'TMPDIR': str(home / 'tmp'),
        'XDG_CONFIG_HOME': str(home / '.config'), 'XDG_CACHE_HOME': str(home / '.cache'),
        'XDG_DATA_HOME': str(home / '.local/share'), 'XDG_STATE_HOME': str(home / '.local/state'),
        'GIT_CONFIG_GLOBAL': '/dev/null', 'GIT_CONFIG_NOSYSTEM': '1', 'GIT_TERMINAL_PROMPT': '0',
        'CI': '1', 'NO_COLOR': '1', 'FORCE_COLOR': '0',
        'npm_config_userconfig': str(home / 'npmrc-user'), 'npm_config_globalconfig': str(home / 'npmrc-global'),
        'npm_config_cache': str(Path(img_root) / 'cache/npm'),
        'npm_config_update_notifier': 'false', 'npm_config_audit': 'false', 'npm_config_fund': 'false',
        'npm_config_ignore_scripts': 'true',
        'YARN_CACHE_FOLDER': str(Path(img_root) / 'cache/yarn'), 'YARN_IGNORE_SCRIPTS': 'true',
        'BUN_INSTALL': str(home / '.bun'), 'BUN_INSTALL_CACHE_DIR': str(Path(img_root) / 'cache/bun'),
        'COREPACK_ENABLE_NETWORK': '0', 'COREPACK_HOME': str(home / 'corepack'),
        'COREPACK_ENABLE_AUTO_PIN': '0', 'COREPACK_ENABLE_STRICT': '0',
        'npm_config_manage_package_manager_versions': 'false',
    })
    if extra:
        env.update(extra)
    return env


def sh(argv, cwd, env, timeout=1800, nice=True):
    """Run a command; return (rc, categorised-output). Raw output is never
    kept: only rc, line count and a few allow-listed keywords."""
    if nice:
        argv = ['nice', '-n', '10'] + list(argv)
    t0 = time.monotonic()
    try:
        r = subprocess.run(argv, cwd=cwd, env=env, capture_output=True, timeout=timeout)
        rc, out = r.returncode, (r.stdout + b'\n' + r.stderr).decode('utf8', 'replace')
    except subprocess.TimeoutExpired:
        rc, out = 124, ''
    return {'rc': rc, 'lines': out.count('\n'), 'flags': scrub_flags(out), 's': round(time.monotonic() - t0, 1)}, out


KEYWORDS = ['up to date', 'up-to-date', 'Already up to date', 'Lockfile is up to date', 'ERESOLVE', 'ENOTFOUND',
            'ETARGET', 'E404', 'EAI_AGAIN', 'ENOENT', 'ELOCKVERIFY', 'EINTEGRITY', 'ERR_PNPM', 'missing:',
            'invalid:', 'extraneous', 'peer dep', 'ELSPROBLEMS', 'deprecated', 'frozen', 'out of date',
            'integrity check failed', 'needs to be updated', 'Nothing to install', 'No changes',
            'added', 'removed', 'changed', 'unsupported', 'WARN']


def scrub_flags(out):
    return sorted({k for k in KEYWORDS if k in out})


# ---------------------------------------------------------------- clone
def clonefile(src, dst):
    if libc.clonefile(os.fsencode(str(src)), os.fsencode(str(dst)), 0):
        e = ctypes.get_errno()
        raise OSError(e, os.strerror(e))


# ---------------------------------------------------------------- physical blocks
def file_blocks(path):
    """Set of 4 KiB device blocks backing a regular file, or None when the
    file cannot be mapped (compressed, sparse, error)."""
    try:
        size = os.lstat(path).st_size
    except OSError:
        return None
    if size == 0:
        return set()
    out = set()
    pos = 0
    try:
        fd = os.open(path, os.O_RDONLY)
    except OSError:
        return None
    try:
        while pos < size:
            res = fcntl.fcntl(fd, F_LOG2PHYS_EXT, struct.pack('=Iqq', 0, size - pos, pos))
            _, length, off = struct.unpack('=Iqq', res)
            if length <= 0 or off < 0:
                return None
            length = min(length, size - pos)
            lo = off // BLK
            hi = (off + length + BLK - 1) // BLK
            out.update(range(lo, hi))
            pos += length
    except OSError:
        return None
    finally:
        os.close(fd)
    return out


def tree_files(root):
    """Regular files (not symlinks) under root, as absolute path strings."""
    res = []
    for dp, dns, fns in os.walk(root, followlinks=False):
        for f in fns:
            p = os.path.join(dp, f)
            try:
                st = os.lstat(p)
            except OSError:
                continue
            if (st.st_mode & 0o170000) == 0o100000:
                res.append(p)
    return res


def scan_blocks(root, skip_under=None):
    """(blocks, unmeasurable_count, unmeasurable_upper_bytes, files).
    skip_under: a path prefix string or a tuple of them."""
    blocks, bad, bad_bytes, n = set(), 0, 0, 0
    for p in tree_files(root):
        if skip_under and p.startswith(skip_under):
            continue
        n += 1
        b = file_blocks(p)
        if b is None:
            bad += 1
            try:
                bad_bytes += os.lstat(p).st_blocks * 512
            except OSError:
                pass
        else:
            blocks |= b
    return blocks, bad, bad_bytes, n


def logical_bytes(roots):
    roots = [roots] if isinstance(roots, (str, Path)) else roots
    return sum(os.lstat(p).st_size for r in roots for p in tree_files(r))


def added_bytes(img_mnt, trees):
    """Physical bytes of `trees` (one path or a list) that no other file on the
    image already holds, plus the split into shared and private blocks."""
    trees = [trees] if isinstance(trees, (str, Path)) else list(trees)
    pref = tuple(str(t).rstrip('/') + '/' for t in trees)
    mine, bad, bad_bytes, n = set(), 0, 0, 0
    for t in trees:
        b, x, xb, k = scan_blocks(str(t))
        mine |= b; bad += x; bad_bytes += xb; n += k
    others, obad, _, on = scan_blocks(str(img_mnt), skip_under=pref)
    private = mine - others
    return {'files': n, 'unmeasurable': bad, 'unmeasurable_upper_bytes': bad_bytes,
            'blocks_total': len(mine), 'blocks_private': len(private),
            'bytes_total': len(mine) * BLK, 'bytes_private': len(private) * BLK,
            'bytes_shared': (len(mine) - len(private)) * BLK, 'logical_bytes': logical_bytes(trees)}


# ---------------------------------------------------------------- manifest and diff
def manifest(root, skip=()):
    """relpath -> (kind, mode, size, sha256 | link-target). `skip` are
    relative path prefixes ignored."""
    m = {}
    root = str(root)
    for dp, dns, fns in os.walk(root, followlinks=False):
        rel_dir = os.path.relpath(dp, root)
        for name in dns + fns:
            p = os.path.join(dp, name)
            rel = os.path.normpath(os.path.join(rel_dir, name))
            if any(rel == s or rel.startswith(s + '/') for s in skip):
                continue
            try:
                st = os.lstat(p)
            except OSError:
                continue
            fmt = st.st_mode & 0o170000
            if fmt == 0o120000:
                m[rel] = ('l', 0, 0, os.readlink(p))
            elif fmt == 0o040000:
                m[rel] = ('d', st.st_mode & 0o777, 0, '')
            elif fmt == 0o100000:
                h = hashlib.sha256()
                with open(p, 'rb') as f:
                    while chunk := f.read(1 << 20):
                        h.update(chunk)
                m[rel] = ('f', st.st_mode & 0o777, st.st_size, h.hexdigest())
    return m


def diff_manifests(a, b):
    """Counts only: entries only in a, only in b, content differs, mode
    differs, kind differs, symlink target differs."""
    ka, kb = set(a), set(b)
    both = ka & kb
    r = {'only_a': len(ka - kb), 'only_b': len(kb - ka), 'both': len(both), 'content': 0, 'mode': 0,
         'kind': 0, 'link_target': 0}
    for k in both:
        x, y = a[k], b[k]
        if x[0] != y[0]:
            r['kind'] += 1
        elif x[0] == 'f' and x[3] != y[3]:
            r['content'] += 1
        elif x[0] == 'l' and x[3] != y[3]:
            r['link_target'] += 1
        if x[0] == y[0] == 'f' and x[1] != y[1]:
            r['mode'] += 1
    return r


def embed_class(rel):
    if rel.startswith('.bin/') or '/.bin/' in rel:
        return 'bin_shim'
    if rel in ('.modules.yaml', '.package-lock.json', '.yarn-integrity', '.yarn-state.yml'):
        return 'pm_state_file'
    if rel.startswith('.pnpm/lock.yaml'):
        return 'pm_state_file'
    return 'package_file'


def count_path_embeds(root, needles, maxbytes=4 << 20):
    """Files under root (<= maxbytes) containing any of the given absolute
    path byte strings, by class, and symlinks whose target holds one."""
    out = {'bin_shim': 0, 'pm_state_file': 0, 'package_file': 0, 'symlinks': 0}
    nb = [n.encode() for n in needles]
    root = str(root)
    for dp, dns, fns in os.walk(root, followlinks=False):
        for name in dns + fns:
            p = os.path.join(dp, name)
            try:
                st = os.lstat(p)
            except OSError:
                continue
            fmt = st.st_mode & 0o170000
            if fmt == 0o120000:
                t = os.readlink(p).encode()
                if any(n in t for n in nb):
                    out['symlinks'] += 1
            elif fmt == 0o100000 and st.st_size <= maxbytes:
                try:
                    data = open(p, 'rb').read()
                except OSError:
                    continue
                if any(n in data for n in nb):
                    out[embed_class(os.path.relpath(p, root))] += 1
    out['files_with_abs_path'] = out['bin_shim'] + out['pm_state_file'] + out['package_file']
    out['symlinks_with_abs_path'] = out['symlinks']
    return out


def shape_hash(root):
    """Cheap structural fingerprint: every entry's relative path, kind, size
    (files) or target (symlinks). No file contents are read."""
    h = hashlib.sha256()
    root = str(root)
    ents = []
    for dp, dns, fns in os.walk(root, followlinks=False):
        for name in dns + fns:
            p = os.path.join(dp, name)
            st = os.lstat(p)
            fmt = st.st_mode & 0o170000
            rel = os.path.relpath(p, root)
            if fmt == 0o120000:
                ents.append((rel, 'l', os.readlink(p)))
            elif fmt == 0o100000:
                ents.append((rel, 'f', st.st_size))
            else:
                ents.append((rel, 'd', 0))
    for e in sorted(ents):
        h.update(repr(e).encode())
    return h.hexdigest(), len(ents)


def write_json(path, obj):
    Path(path).parent.mkdir(parents=True, exist_ok=True)
    Path(path).write_text(json.dumps(obj, indent=1, sort_keys=True) + '\n')


def leak_check(obj, forbidden):
    """Refuse to write anything that mentions a forbidden string (repo names,
    absolute home paths)."""
    s = json.dumps(obj)
    for f in forbidden:
        if f and f in s:
            raise SystemExit('leak check failed')
    if '/Users/' in s:
        raise SystemExit('leak check failed (home path)')
