"""NB1 detection and lockfile parsers (throwaway, stdlib only, pure functions).

Implements the detection matrix of docs/design/node-pnpm-engine.md section 2.1 over
a checked-out repository directory. Nothing here runs a package manager.
"""
import json
import os
import re
from pathlib import Path

PUBLIC_HOSTS = ('registry.npmjs.org', 'registry.yarnpkg.com')
# Public GitHub tarball hosts: an exotic source (falls back) but not a private registry (refuse).
GITHUB_HOSTS = ('codeload.github.com', 'github.com', 'raw.githubusercontent.com')
ALLOW_LIST = ('fsevents', 'esbuild')  # [PROPOSED] by the design note, sized by this run
RC_PRIVATE = re.compile(r'(?i)^\s*(?:@[\w.-]+:)?registry\s*=|^\s*//[^\s]*:_|_auth|always-auth|npmauthtoken|npmregistryserver|npmscopes')
RC_SETTINGS = re.compile(r'(?i)^\s*(legacy-peer-deps|strict-peer-dependencies|engine-strict|package-lock|omit|include|node-options|prefix|ignore-scripts|save-exact|workspaces)\s*=')


def read_json(p):
    try:
        return json.loads(Path(p).read_text())
    except Exception:
        return None


def lock_kind(repo):
    """(kind, version, file). kind in npm, yarn-classic, yarn-berry, pnpm, bun, none, ambiguous."""
    repo = Path(repo)
    has = {n: (repo / n).is_file() for n in
           ('package-lock.json', 'npm-shrinkwrap.json', 'yarn.lock', 'pnpm-lock.yaml', 'bun.lock', 'bun.lockb')}
    npm_file = 'npm-shrinkwrap.json' if has['npm-shrinkwrap.json'] else ('package-lock.json' if has['package-lock.json'] else None)
    kinds = []
    if npm_file:
        kinds.append('npm')
    if has['yarn.lock']:
        kinds.append('yarn')
    if has['pnpm-lock.yaml']:
        kinds.append('pnpm')
    if has['bun.lock'] or has['bun.lockb']:
        kinds.append('bun')
    if not kinds:
        return 'none', None, None
    if len(kinds) > 1:
        return 'ambiguous', None, None
    k = kinds[0]
    if k == 'npm':
        j = read_json(repo / npm_file) or {}
        return 'npm', j.get('lockfileVersion'), npm_file
    if k == 'yarn':
        head = (repo / 'yarn.lock').read_text(errors='replace')[:2000]
        berry = '__metadata:' in head or (repo / '.yarnrc.yml').exists() or (repo / '.yarn' / 'releases').exists()
        if berry:
            return 'yarn-berry', None, 'yarn.lock'
        if '# yarn lockfile v1' in head:
            return 'yarn-classic', 1, 'yarn.lock'
        return 'ambiguous', None, 'yarn.lock'
    return k, None, None


def npm_lock_parse(lock_path):
    """({name@version}, non_public_resolved_hosts, install_script_names, n_has_install_script)."""
    j = read_json(lock_path) or {}
    pk = j.get('packages') or {}
    out, hosts, scripts = set(), {}, set()
    n_scripts = 0
    for path, e in pk.items():
        if path == '':
            continue
        name = e.get('name') or path.rsplit('node_modules/', 1)[-1]
        if e.get('link'):
            continue
        ver = e.get('version')
        if ver:
            out.add(f'{name}@{ver}')
        res = e.get('resolved') or ''
        m = re.match(r'^[a-z+]+://([^/]+)/', res)
        if m and m.group(1) not in PUBLIC_HOSTS:
            hosts[m.group(1)] = hosts.get(m.group(1), 0) + 1
        elif res and not m:
            hosts['non-url'] = hosts.get('non-url', 0) + 1
        if e.get('hasInstallScript'):
            n_scripts += 1
            scripts.add(name)
    return out, hosts, scripts, n_scripts


def yarn_lock_parse(lock_path):
    """({name@version}, non_public_resolved_hosts)."""
    out, hosts = set(), {}
    names, ver = [], None
    for line in Path(lock_path).read_text(errors='replace').splitlines():
        if not line or line.startswith('#'):
            continue
        if not line.startswith(' '):
            names = []
            for spec in line.rstrip(':').split(','):
                spec = spec.strip().strip('"')
                i = spec.rfind('@')
                names.append(spec[:i] if i > 0 else spec)
            ver = None
        elif line.startswith('  version '):
            ver = line.split('"')[1] if '"' in line else line.split()[1]
            for n in set(names):
                out.add(f'{n}@{ver}')
        elif line.startswith('  resolved '):
            m = re.match(r'^[a-z+]+://([^/]+)/', line.split('"')[1] if '"' in line else line.split()[1])
            if m and m.group(1) not in PUBLIC_HOSTS:
                hosts[m.group(1)] = hosts.get(m.group(1), 0) + 1
    return out, hosts


def pnpm_lock_packages(lock_path):
    """{name@version} from the `packages:` block of a pnpm lockfile v9 (no peer suffix)."""
    out, inblock = set(), False
    for line in Path(lock_path).read_text(errors='replace').splitlines():
        if line and not line.startswith(' '):
            inblock = line.startswith('packages:')
            continue
        if inblock:
            m = re.match(r"^  '?([^'\s][^']*?)'?:\s*$", line)
            if m:
                out.add(m.group(1))
    return out


def exotic_specs(pkg):
    """Dependency specs that are not registry ranges: git, file, tarball, link."""
    bad = {}
    for sec in ('dependencies', 'devDependencies', 'optionalDependencies'):
        for n, spec in (pkg.get(sec) or {}).items():
            s = str(spec)
            if re.match(r'^(git(\+\w+)?:|github:|gitlab:|bitbucket:|file:|link:|workspace:|https?:|\.{0,2}/|[\w.-]+/[\w.-]+(#.*)?$)', s):
                bad[n] = s.split(':')[0] if ':' in s else 'github-shorthand'
    return bad


def detect_static(repo, node_satisfies=None):
    """Static rows of design 2.1 (everything but the installed-scripts row).

    Returns {kind, version, lockfile, reasons: [row ids], decision: engine|fallback|refuse, facts}.
    `refuse` = the run itself must not start (private registry or credentials in
    configuration, or lockfile hosts other than the public registries).
    """
    repo = Path(repo)
    kind, ver, lf = lock_kind(repo)
    pkg = read_json(repo / 'package.json') or {}
    reasons, refuse = [], []
    facts = {}
    if kind == 'npm':
        if ver not in (2, 3):
            reasons.append('R_NPM_LOCK_V1' if ver in (1, None) else f'R_NPM_LOCK_V{ver}')
    elif kind == 'yarn-classic':
        pass
    elif kind == 'yarn-berry':
        reasons.append('R_YARN_BERRY')
    elif kind == 'pnpm':
        reasons.append('R_PNPM_NATIVE')
    elif kind == 'bun':
        reasons.append('R_BUN_NATIVE')
    elif kind == 'none':
        reasons.append('R_NO_LOCKFILE')
    else:
        reasons.append('R_AMBIGUOUS_LOCKFILES')
    pm = pkg.get('packageManager')
    facts['package_manager_field'] = bool(pm)
    if pm:
        pn, _, pv = str(pm).partition('@')
        agrees = (pn == 'npm' and kind == 'npm') or (pn == 'yarn' and kind == 'yarn-classic' and pv.startswith('1.'))
        if not agrees:
            reasons.append('R_PM_FIELD_DISAGREES')
    eng = (pkg.get('engines') or {}).get('node')
    facts['engines_node'] = eng
    if eng and node_satisfies is not None and node_satisfies(eng) is False:
        reasons.append('R_ENGINES_NODE')
    ws = pkg.get('workspaces')
    facts['workspaces'] = bool(ws)
    if ws or (repo / 'lerna.json').exists() or (repo / 'pnpm-workspace.yaml').exists():
        reasons.append('R_WORKSPACES')
    for rc in ('.npmrc', '.yarnrc'):
        p = repo / rc
        if p.is_file():
            lines = p.read_text(errors='replace').splitlines()
            facts[rc] = len([x for x in lines if x.strip() and not x.lstrip().startswith(('#', ';'))])
            if any(RC_PRIVATE.search(x) for x in lines if not x.lstrip().startswith(('#', ';'))):
                refuse.append('R_RC_REGISTRY_OR_AUTH')
            elif any(RC_SETTINGS.search(x) for x in lines if not x.lstrip().startswith(('#', ';'))):
                reasons.append('R_RC_SETTINGS')
    if (repo / '.npmrc').exists() or (repo / '.yarnrc').exists():
        pass
    ex = exotic_specs(pkg)
    facts['exotic_deps'] = len(ex)
    if ex:
        reasons.append('R_EXOTIC_DEPENDENCY')
    hosts = {}
    scripts_lock = (set(), 0)
    if kind == 'npm' and lf:
        _, hosts, s, n = npm_lock_parse(repo / lf)
        scripts_lock = (s, n)
    elif kind == 'yarn-classic':
        _, hosts = yarn_lock_parse(repo / 'yarn.lock')
    facts['nonpublic_hosts'] = len(hosts)
    facts['github_hosts'] = {h: c for h, c in hosts.items() if h in GITHUB_HOSTS}
    if any(h not in GITHUB_HOSTS for h in hosts):
        refuse.append('R_RESOLVED_HOST')
    elif hosts:
        reasons.append('R_EXOTIC_SOURCE')
    facts['lockfile_install_script_packages'] = sorted(scripts_lock[0])
    root_lc = sorted(k for k in (pkg.get('scripts') or {}) if k in
                     ('preinstall', 'install', 'postinstall', 'prepublish', 'preprepare', 'prepare', 'postprepare'))
    facts['root_lifecycle_scripts'] = root_lc
    nested = 0
    for dp, dns, fns in os.walk(repo):
        dns[:] = [d for d in dns if d not in ('node_modules', '.git')]
        if 'package.json' in fns and Path(dp) != repo:
            nested += 1
    facts['nested_package_json'] = nested
    decision = 'refuse' if refuse else ('fallback' if reasons else 'engine')
    return {'kind': kind, 'lockfileVersion': ver, 'lockfile': lf, 'reasons': reasons + refuse,
            'decision': decision, 'facts': facts}


def package_roots(nm):
    """Yield every installed package root: node_modules/<name>, node_modules/@scope/<name>,
    and the same under a package's own node_modules, at any depth. Files bundled inside a
    package (test fixtures, examples) are never package roots."""
    def pkgs(nmdir):
        try:
            names = sorted(os.listdir(nmdir))
        except OSError:
            return
        for n in names:
            if n.startswith('.'):
                continue
            p = os.path.join(nmdir, n)
            if n.startswith('@') and os.path.isdir(p):
                for m in sorted(os.listdir(p)):
                    yield from one(os.path.join(p, m))
            else:
                yield from one(p)

    def one(p):
        if os.path.isfile(os.path.join(p, 'package.json')):
            yield p
        sub = os.path.join(p, 'node_modules')
        if os.path.isdir(sub) and not os.path.islink(sub):
            yield from pkgs(sub)

    yield from pkgs(str(nm))


def scan_installed_scripts(nm):
    """Installed packages declaring install, preinstall or postinstall, or shipping a
    binding.gyp, found at real package roots only. {name: [reasons]}.

    (The first NB1 run used an unrestricted walk that also counted package.json files
    bundled inside packages as dependencies; see docs/gates/evidence/np1.md, review
    correction. The committed records keep that original scan under `install_scripts`.)"""
    res = {}
    for p in package_roots(nm):
        j = read_json(os.path.join(p, 'package.json')) or {}
        name = j.get('name') or os.path.basename(p)
        why = [k for k in ('preinstall', 'install', 'postinstall') if k in (j.get('scripts') or {})]
        if os.path.isfile(os.path.join(p, 'binding.gyp')):
            why.append('binding.gyp')
        if why:
            res.setdefault(name, sorted(set(why)))
    return res


def scripts_row(installed_scripts, allow=ALLOW_LIST):
    """(strict_refuses, allowlist_refuses, others) from the installed scan."""
    names = sorted(installed_scripts)
    others = [n for n in names if n not in allow]
    return bool(names), bool(others), others


def installed_pkg_set(nm):
    """{name@version} of every package at node_modules/<name> (or @scope/name), at any
    nesting depth. Descends only through node_modules directories."""
    out = set()

    def pkgs(nmdir):
        try:
            names = os.listdir(nmdir)
        except OSError:
            return
        for n in names:
            if n in ('.bin', '.pnpm', '.cache') or n.startswith('.'):
                continue
            p = os.path.join(nmdir, n)
            if n.startswith('@') and os.path.isdir(p):
                for m in os.listdir(p):
                    one(os.path.join(p, m))
            else:
                one(p)

    def one(p):
        j = read_json(os.path.join(p, 'package.json'))
        if isinstance(j, dict) and j.get('name') and j.get('version'):
            out.add(f"{j['name']}@{j['version']}")
        sub = os.path.join(p, 'node_modules')
        if os.path.isdir(sub) and not os.path.islink(sub):
            pkgs(sub)

    pkgs(str(nm))
    return out


def bin_names(nm):
    b = Path(nm) / '.bin'
    return sorted(os.listdir(b)) if b.is_dir() else []
