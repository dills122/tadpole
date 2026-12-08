"""SPIKE-RUST-2 helpers (throwaway, stdlib only). Extends ../rust-target/lib.py.

Adds: repository specs (R8 only from a private map outside Git), pseudonyms for
R8's crate names, the guarded carry (algorithm A of the pre-registration,
section 0.6), the hazard-probe helpers, test-result and unit-set parsing.
Nothing here touches anything but disposable images and read-only sources.
"""
import hashlib, json, os, re, subprocess, sys, time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / 'rust-target'))
import lib  # noqa: E402  (SPIKE-RUST helpers: Image, sandbox, run_cmd, parse_units, clonefile, ...)

MIB = 1 << 20
PRIV = Path(os.environ.get('TPRT2_PRIVATE', '/private/tmp/tprt2-private'))
RUNNER_ENV = {'CARGO_TARGET_AARCH64_APPLE_DARWIN_RUNNER': '/usr/bin/env'}  # never sign (pre-reg 0.3)
MARK = {'leaf': 'tprt2-leaf-5e1b7c4a', 'core': 'tprt2-core-5e1b7c4a'}


def edit_text(which):
    return ('\n/// tprt2 marker (a data-only edit)\n#[used]\n'
            f'pub static TPRT2_MARKER_{which.upper()}: &[u8] = b"{MARK[which]}";\n')


# ---------------------------------------------------------------- specs
THIS_COMMIT = '53e09125bbf7fab3c6a8aa1ed75e58ff44af157a'
RG_COMMIT = '3e85c6c148fdce38a99ceeb9d2780dc7b03b4a4f'


def load_spec(label):
    """Spec of one repository. R8 comes from a JSON map outside Git
    (TPRT2_MAP) and is never written to a record."""
    if label == 'T':
        top = lib.git(['rev-parse', '--show-toplevel'], cwd=os.getcwd()).stdout.strip()
        return dict(label='T', repo=top, commit=THIS_COMMIT, anon=False, forbidden=[],
                    s1=['build', '--workspace'], s2=['test', '--workspace', '--no-run'],
                    s3=['test', '-p', 'treepool-core', '--lib', '--no-fail-fast'],
                    leaf_file='crates/demo/src/lib.rs', leaf_pkg='treepool-demo',
                    core_file='crates/core/src/lib.rs', core_pkg='treepool-core', tree_args=['--workspace'],
                    s3b=[['test', '-p', 'treepool-daemon', '--no-fail-fast'], ['test', '-p', 'treepool-cli', '--no-fail-fast']],
                    data_file='api/schema.json')
    if label == 'P':
        return dict(label='P', repo=str(PRIV / 'rg-src'), commit=RG_COMMIT, anon=False, forbidden=[],
                    s1=['build', '--workspace'], s2=['test', '--workspace', '--no-run'],
                    s3=['test', '--workspace', '--no-fail-fast'],
                    leaf_file='crates/core/main.rs', leaf_pkg='ripgrep',
                    core_file='crates/matcher/src/lib.rs', core_pkg='grep-matcher', tree_args=['--workspace'], s3b=[], data_file=None)
    if label == 'R8':
        m = json.loads(Path(os.environ['TPRT2_MAP']).read_text())
        forb = [m['repo'], m['commit'], m['pkg'], m['core_pkg'], Path(m['repo']).name] + list(m.get('forbidden', []))
        return dict(label='R8', repo=m['repo'], commit=m['commit'], anon=True, forbidden=[f for f in forb if f],
                    s1=['build', '-p', m['pkg']], s2=['test', '-p', m['pkg'], '--no-run'],
                    s3=['test', '-p', m['pkg'], '--lib', '--no-fail-fast'],
                    leaf_file=m['leaf_file'], leaf_pkg=m['pkg'], core_file=m['core_file'], core_pkg=m['core_pkg'],
                    tree_args=['-p', m['pkg']], s3b=[], data_file=None)
    raise SystemExit(f'unknown repository label {label}')


class Anon:
    """Stable pseudonyms for crate names of an anonymous repository."""

    def __init__(self, on):
        self.on, self.m = on, {}

    def __call__(self, name):
        if not self.on:
            return name
        return self.m.setdefault(name, f'r8-crate-{len(self.m):03d}')


def write_json(path, obj, forbidden=()):
    s = json.dumps(obj, indent=1, sort_keys=True)
    low = s.lower()
    for f in list(forbidden) + [lib.HOME, '/Users/', '/private/tmp/tprt']:
        if f and f.lower() in low:
            raise SystemExit(f'leak check failed: record contains a forbidden string ({len(f)} chars)')
    Path(path).parent.mkdir(parents=True, exist_ok=True)
    Path(path).write_text(s + '\n')


# ---------------------------------------------------------------- units
def pkg_name_ver(pid):
    """name@version from a cargo package_id: `src#name@ver`, `src#ver` (name = last path
    component of the source URL), or the old `name ver (src)` form."""
    if '#' in pid:
        url, frag = pid.rsplit('#', 1)
        if '@' in frag:
            return frag
        return url.rstrip('/').rsplit('/', 1)[-1].split('?')[0] + '@' + frag
    parts = pid.split(' ')
    return parts[0] + '@' + (parts[1] if len(parts) > 1 else '')


def parse_units(out_path):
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
            tgt, prof = m.get('target', {}), m.get('profile', {})
            units.append({'pkg': pkg_name_ver(pid), 'target': tgt.get('name'), 'kind': ','.join(tgt.get('kind', [])),
                          'test': bool(prof.get('test')), 'class': cls, 'fresh': bool(m.get('fresh')),
                          'filenames': m.get('filenames', []), 'executable': m.get('executable')})
    return units, bs_exec


def ukey(x):
    return f"{x['pkg']}:{x['target']}:{x['kind']}{':test' if x['test'] else ''}"


def uniq(units):
    u = {}
    for x in units:
        k = (x['class'], ukey(x))
        u[k] = u.get(k, True) and x['fresh']
    return u


def unit_facts(units, anon):
    """Counts and sets for one tree's S1+S2 builds. Sets are pseudonymized
    for an anonymous repository (names never leave this function otherwise)."""
    u = uniq(units)
    path = {k[1]: f for k, f in u.items() if k[0] == 'path'}
    reg = {k[1]: f for k, f in u.items() if k[0] == 'registry'}
    oth = {k[1]: f for k, f in u.items() if k[0] == 'other'}
    cb_rebuilt = sum(1 for k, f in u.items() if ':custom-build' in k[1] and not f)
    return {'units': len(u), 'path_units': len(path), 'path_rebuilt': sum(not f for f in path.values()),
            'registry_units': len(reg), 'registry_rebuilt': sum(not f for f in reg.values()),
            'other_units': len(oth), 'other_rebuilt': sum(not f for f in oth.values()),
            'custom_build_rebuilt': cb_rebuilt,
            '_rebuilt_set': sorted(k for k, f in path.items() if not f)}


def anon_key(k, anon):
    """`pkg@ver:target:kind[:test]` with BOTH the package and the target name
    pseudonymized for an anonymous repository (same mapping everywhere, so sets
    still compare equal)."""
    if not anon.on:
        return k
    head, _, rest = k.partition(':')
    pkg, _, ver = head.partition('@')
    target, _, tail = rest.partition(':')
    return f"{anon(pkg)}@{ver}:{anon(target)}" + (f':{tail}' if tail else '')


def public_facts(f, anon):
    out = {k: v for k, v in f.items() if not k.startswith('_')}
    keys = [anon_key(k, anon) for k in f['_rebuilt_set']]
    out['rebuilt_set_size'] = len(keys)
    out['rebuilt_set_sha256'] = hashlib.sha256('\n'.join(sorted(keys)).encode()).hexdigest()[:16]
    out['rebuilt_set'] = sorted(keys)
    return out


def pkg_unit_rebuilt(units, pkg):
    """Cargo's own report: was any unit of this workspace package compiled (fresh false)?"""
    xs = [x for x in units if x['class'] == 'path' and x['pkg'].split('@')[0] == pkg]
    return {'units': len(xs), 'rebuilt': sum(not x['fresh'] for x in xs)}


def marker_found(units, pkg, which):
    needle = MARK[which].encode()
    hit = checked = 0
    for x in units:
        if x['class'] != 'path' or x['pkg'].split('@')[0] != pkg:
            continue
        for fn in x.get('filenames', []):
            if fn.endswith(('.rlib', '.dylib', '.a')) or x.get('executable') == fn:
                if os.path.isfile(fn) and not os.path.islink(fn):
                    checked += 1
                    if needle in Path(fn).read_bytes():
                        hit += 1
    return {'files_checked': checked, 'files_with_marker': hit}


def parse_tests(out_path):
    t = Path(out_path).read_text(errors='replace')
    res = re.findall(r'test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored', t)
    failed = sorted(set(re.findall(r'^test (\S+) \.\.\. FAILED', t, re.M)))
    return {'result_lines': len(res), 'passed': sum(int(r[1]) for r in res), 'failed': sum(int(r[2]) for r in res),
            'ignored': sum(int(r[3]) for r in res),
            'failed_names_sha256': hashlib.sha256('\n'.join(failed).encode()).hexdigest()[:16],
            'failed_names_count': len(failed)}


# ---------------------------------------------------------------- the carry rule (algorithm A)
def tracked(wt):
    return [f for f in lib.git(['ls-files', '-z'], cwd=wt).stdout.split('\0') if f]


def seed_record(wt, target_prof_dir):
    """Taken right after the seed's build: path, size, sha256, mtime of every
    tracked file, and outputs_time (oldest invoked.timestamp)."""
    files = {}
    for p in tracked(wt):
        f = Path(wt) / p
        if f.is_symlink() or not f.is_file():
            continue
        st = f.stat()
        files[p] = {'size': st.st_size, 'sha': lib.sha256_file(f), 'mtime_ns': st.st_mtime_ns}
    ts = [os.stat(os.path.join(dp, 'invoked.timestamp')).st_mtime_ns
          for dp, _, fns in os.walk(Path(target_prof_dir) / '.fingerprint') if 'invoked.timestamp' in fns]
    return {'files': files, 'outputs_time_ns': min(ts) if ts else None, 'invoked_timestamps': len(ts)}


def seed_ok(wt, record):
    """(ok, reason). Refuses a seed with a modified tracked file or a tracked
    file newer than the oldest output."""
    st = lib.git(['status', '--porcelain', '--untracked-files=no'], cwd=wt).stdout.strip()
    if st:
        return False, 'tracked file differs from git'
    ot = record['outputs_time_ns']
    if ot is None:
        return False, 'no fingerprint timestamps'
    newest = 0
    for p in tracked(wt):
        f = Path(wt) / p
        if f.is_symlink() or not f.is_file():
            continue
        newest = max(newest, f.stat().st_mtime_ns)
    if newest > ot:
        return False, 'tracked file newer than outputs'
    return True, 'ok'


def after_clone(dest, record):
    """Equal bytes (to the RECORD) get the record's time; everything else gets
    now. Only times change."""
    carried = bumped = skipped = 0
    for p in tracked(dest):
        f = Path(dest) / p
        if f.is_symlink() or not f.is_file():
            skipped += 1
            continue
        r = record['files'].get(p)
        if r and f.stat().st_size == r['size'] and lib.sha256_file(f) == r['sha']:
            os.utime(f, ns=(r['mtime_ns'], r['mtime_ns']))
            carried += 1
        else:
            os.utime(f, None)
            bumped += 1
    return {'carried': carried, 'bumped': bumped, 'skipped': skipped}


def naive_carry(dest, src):
    """The control of H2: copy the source file's time regardless of content."""
    n = 0
    for p in tracked(dest):
        a, b = Path(src) / p, Path(dest) / p
        if a.is_file() and b.is_file() and not a.is_symlink() and not b.is_symlink():
            st = a.stat()
            os.utime(b, ns=(st.st_atime_ns, st.st_mtime_ns))
            n += 1
    return {'copied': n}


def set_all_old(wt, days=40):
    old = time.time() - days * 86400
    n = 0
    for dp, dns, fns in os.walk(wt):
        dns[:] = [d for d in dns if d not in ('.git', 'target')]
        for f in fns:
            p = os.path.join(dp, f)
            if not os.path.islink(p):
                os.utime(p, (old, old))
                n += 1
    return n


def build_dir_manifest(prof_dir):
    """Path, size and time of every REGULAR file under target/<profile>/build
    (build-script outputs). Directory times are ignored: a fresh run touches
    them. Unchanged after a build = no build script re-ran."""
    root = str(Path(prof_dir) / 'build')
    ents = []
    for dp, dns, fns in os.walk(root, followlinks=False):
        for n in fns:
            p = os.path.join(dp, n)
            st = os.lstat(p)
            ents.append((os.path.relpath(p, root), st.st_size, st.st_mtime_ns))
    ents.sort()
    return {'sha256': hashlib.sha256(repr(ents).encode()).hexdigest(), 'files': len(ents)}


def dependents_closure(meta_json_path, pkg):
    """Workspace packages that depend (normal, build or dev edges) on pkg,
    transitively, plus pkg itself. Names only."""
    m = json.loads(Path(meta_json_path).read_text())
    ws = set(m['workspace_members'])
    names = {p['id']: p['name'] for p in m['packages']}
    rev = {}
    for n in m['resolve']['nodes']:
        for d in n['deps']:
            rev.setdefault(d['pkg'], set()).add(n['id'])
    start = {i for i in ws if names[i] == pkg}
    seen, todo = set(start), list(start)
    while todo:
        x = todo.pop()
        for y in rev.get(x, ()):
            if y in ws and y not in seen:
                seen.add(y)
                todo.append(y)
    return sorted(names[i] for i in seen)


# ---------------------------------------------------------------- throwaway fixture (dry run only, not data)
def make_fixture(root):
    """A 3-crate workspace with no dependencies, a build script and a binary."""
    root = Path(root)
    if root.exists():
        import shutil
        shutil.rmtree(root)
    files = {
        'Cargo.toml': '[workspace]\nmembers = ["crates/fx-base", "crates/fx-mid", "crates/fx-top"]\nresolver = "2"\n',
        '.gitignore': '/target\n',
        'crates/fx-base/Cargo.toml': '[package]\nname = "fx-base"\nversion = "0.1.0"\nedition = "2021"\n',
        'crates/fx-base/src/lib.rs': 'pub fn base() -> u32 { 1 }\n#[cfg(test)] mod t { #[test] fn b() { assert_eq!(super::base(), 1); } }\n',
        'crates/fx-mid/Cargo.toml': '[package]\nname = "fx-mid"\nversion = "0.1.0"\nedition = "2021"\nbuild = "build.rs"\n[dependencies]\nfx-base = { path = "../fx-base" }\n',
        'crates/fx-mid/build.rs': 'fn main() { println!("cargo:rerun-if-changed=build.rs"); }\n',
        'crates/fx-mid/src/lib.rs': 'pub fn mid() -> u32 { fx_base::base() + 1 }\n#[cfg(test)] mod t { #[test] fn m() { assert_eq!(super::mid(), 2); } }\n',
        'crates/fx-top/Cargo.toml': '[package]\nname = "fx-top"\nversion = "0.1.0"\nedition = "2021"\n[dependencies]\nfx-mid = { path = "../fx-mid" }\n',
        'crates/fx-top/src/lib.rs': 'pub fn top() -> u32 { fx_mid::mid() + 1 }\n',
        'crates/fx-top/src/main.rs': 'fn main() { println!("fx {}", fx_top::top()); }\n',
        'data/x.txt': 'one\n',
        'crates/fx-top/tests/data.rs': 'use std::path::PathBuf;\n#[test] fn reads_data_through_a_baked_path() {\n'
            '    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/x.txt");\n'
            '    assert_eq!(std::fs::read_to_string(p).unwrap(), "one\\n");\n}\n'
            '#[test] fn runs_the_binary_by_baked_path() {\n'
            '    let o = std::process::Command::new(env!("CARGO_BIN_EXE_fx-top")).arg("--version").output().unwrap();\n'
            '    assert!(o.status.success());\n}\n',
    }
    for p, t in files.items():
        f = root / p
        f.parent.mkdir(parents=True, exist_ok=True)
        f.write_text(t)
    tc = lib.find_toolchain()
    subprocess.run([str(tc / 'bin' / 'cargo'), 'generate-lockfile', '--offline'], cwd=root, check=True, capture_output=True,
                   env={'PATH': f'{tc}/bin:/usr/bin:/bin', 'CARGO_HOME': str(root.parent / (root.name + '-ch')),
                        'HOME': str(root.parent / (root.name + '-ch'))})
    lib.git(['init', '-q'], cwd=root)
    lib.git(['-c', 'user.name=t', '-c', 'user.email=t@t', 'add', '-A'], cwd=root)
    lib.git(['-c', 'user.name=t', '-c', 'user.email=t@t', 'commit', '-q', '-m', 'fx'], cwd=root)
    return root


def load_fixture_spec():
    root = make_fixture(PRIV / 'fx-src')
    return dict(label='FX', repo=str(root), commit=lib.git(['rev-parse', 'HEAD'], cwd=root).stdout.strip(), anon=False,
                forbidden=[], s1=['build', '--workspace'], s2=['test', '--workspace', '--no-run'],
                s3=['test', '--workspace', '--no-fail-fast'], leaf_file='crates/fx-top/src/lib.rs', leaf_pkg='fx-top',
                core_file='crates/fx-base/src/lib.rs', core_pkg='fx-base', tree_args=['--workspace'],
                s3b=[['test', '-p', 'fx-top', '--test', 'data', '--no-fail-fast']], data_file='data/x.txt')


# ---------------------------------------------------------------- probe (c): inventory of compile-time path uses
SCAN_PATTERNS = ['CARGO_MANIFEST_DIR', 'OUT_DIR', 'CARGO_BIN_EXE', r'env!\(', r'option_env!\(', r'include_str!', r'include_bytes!', r'include!\(']


def scan_paths(wt, anon, meta_path=None, closure_root=None):
    """Counts only (no file path, no line text): per pattern, and per workspace
    package (pseudonyms for an anonymous repository) with whether the package is
    in the dependency closure of the repository's commands."""
    root = Path(wt)
    files = [f for f in lib.git(['ls-files', '-z', '--', '*.rs'], cwd=wt).stdout.split('\0') if f]

    def pkg_of(rel):
        d = (root / rel).parent
        while d != root.parent:
            c = d / 'Cargo.toml'
            if c.exists():
                m = re.search(r'^name\s*=\s*"([^"]+)"', c.read_text(errors='replace'), re.M)
                if m:
                    return m.group(1)
            d = d.parent
        return None
    per_pat = {p: 0 for p in SCAN_PATTERNS}
    per_pkg = {}
    for rel in files:
        txt = (root / rel).read_text(errors='replace')
        kind = 'build.rs' if rel.endswith('build.rs') and '/tests/' not in rel else 'tests' if '/tests/' in rel or rel.startswith('tests/') else 'src'
        pk = None
        for p in SCAN_PATTERNS:
            n = len(re.findall(p, txt))
            if n:
                per_pat[p] += n
                pk = pk or pkg_of(rel)
                key = anon(pk) if pk else '?'
                d = per_pkg.setdefault(key, {'in_closure': None})
                d[f'{p}@{kind}'] = d.get(f'{p}@{kind}', 0) + n
    if meta_path and Path(meta_path).exists() and closure_root:
        m = json.loads(Path(meta_path).read_text())
        names = {p['id']: p['name'] for p in m['packages']}
        nodes = {n['id']: n for n in m['resolve']['nodes']}
        roots = [i for i, n in names.items() if n in closure_root]
        seen, todo = set(roots), list(roots)
        while todo:
            x = todo.pop()
            for d in nodes[x]['deps']:
                if d['pkg'] not in seen:
                    seen.add(d['pkg'])
                    todo.append(d['pkg'])
        inn = {anon(names[i]) for i in seen}
        for k, d in per_pkg.items():
            d['in_closure'] = k in inn
    return {'tracked_rs_files': len(files), 'per_pattern': {k.replace('\\', ''): v for k, v in per_pat.items()},
            'packages_with_uses': len(per_pkg), 'per_package': per_pkg}
