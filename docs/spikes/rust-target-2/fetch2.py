"""Phase 1 for one repository: the single lockfile fetch into a small throwaway
image, the cargo-home copied to the private directory, and an audit listing of
every dependency build script in the BUILT closure, for a human to read BEFORE
any build runs. A run is refused unless <private>/approved-<label> exists.

    python3 -I docs/spikes/rust-target-2/fetch2.py <T|P|R8> <audit-out.json>
"""
import json, re, shutil, sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
import t2lib as t2
lib = t2.lib

label, audit_out = sys.argv[1], sys.argv[2]
spec = t2.load_spec(label)
anon = t2.Anon(spec['anon'])
tc = lib.find_toolchain()
t2.PRIV.mkdir(parents=True, exist_ok=True)
with lib.Image(f'fetch-{label.lower()}', '8g') as img:
    mnt = img.mnt
    src = mnt / 'src'
    lib.git(['clone', '-q', '--local', '--no-hardlinks', spec['repo'], str(src)], cwd='/private/tmp')
    lib.git(['checkout', '-q', '--detach', spec['commit']], cwd=src)
    assert lib.git(['rev-parse', 'HEAD'], cwd=src).stdout.strip() == spec['commit']
    env = lib.cargo_env(mnt, tc, offline=False)
    on, off = lib.profile(mnt, tc, network=True), lib.profile(mnt, tc, network=False)
    r = lib.run_cmd([str(tc / 'bin' / 'cargo'), 'fetch', '--locked', '--target', 'aarch64-apple-darwin'], src, env, on,
                    mnt / 'logs', 'fetch', 1200, nice=False)
    print('fetch rc', r['rc'], 'wall', r['wall_s'])
    if r['rc']:
        print(Path(r['err']).read_text()[-1500:] if label != 'R8' else '(R8 error text withheld)')
        sys.exit(1)
    envo = lib.cargo_env(mnt, tc)
    closure = set()
    for args in (spec['s1'], spec['s2']):
        ta = [a for a in args if a not in ('build', 'test', '--no-run')]
        rt = lib.run_cmd([str(tc / 'bin' / 'cargo'), 'tree', '--offline', '--locked', '-e', 'normal,build,dev',
                          '--target', 'aarch64-apple-darwin', '--prefix', 'none', '--format', '{p}'] + ta,
                         src, envo, off, mnt / 'logs', 'tree', 600, nice=False)
        if rt['rc']:
            print('cargo tree failed', rt['rc'])
            sys.exit(1)
        for line in Path(rt['out']).read_text().splitlines():
            m = re.match(r'^(\S+) v(\S+)$', line.strip())          # registry crates carry no source suffix
            if m:
                closure.add(f'{m.group(1)}-{m.group(2)}')
    meta = lib.run_cmd([str(tc / 'bin' / 'cargo'), 'metadata', '--format-version', '1', '--offline', '--locked'],
                       src, envo, off, mnt / 'logs', 'meta', 600, nice=False)
    shutil.copy(meta['out'], t2.PRIV / f'meta-{label}.json')           # private; names only
    ch = mnt / 'cargo-home'
    dst = t2.PRIV / f'cargo-home-{label}'
    if dst.exists():
        shutil.rmtree(dst)
    shutil.copytree(ch, dst, symlinks=True)
    reg = next((ch / 'registry' / 'src').iterdir())
    FLAG = re.compile(r'Command::new\(\s*"([^"]+)"|reqwest|ureq|TcpStream|curl|wget|download|https?://|std::process::Command|\.spawn\(')
    rows, n = [], 0
    for d in sorted(reg.iterdir()):
        n += 1
        toml = (d / 'Cargo.toml').read_text(errors='replace') if (d / 'Cargo.toml').exists() else ''
        links = re.search(r'^links\s*=\s*"([^"]+)"', toml, re.M)
        custom = re.search(r'^build\s*=\s*"([^"]+)"', toml, re.M)
        bs = d / 'build.rs'
        if not bs.exists() and not custom:
            continue
        f = bs if bs.exists() else d / custom.group(1)
        text = f.read_text(errors='replace') if f.exists() else ''
        hits = sorted({m.group(0)[:60] for m in FLAG.finditer(text)})
        rows.append({'crate': d.name, 'script': f.name, 'lines': text.count('\n'), 'links': links.group(1) if links else None,
                     'flagged': hits, 'in_built_closure': d.name in closure, '_text': text})
    gitdirs = sorted(p.name for p in (ch / 'git' / 'checkouts').iterdir()) if (ch / 'git' / 'checkouts').exists() else []
    pub = [{k: v for k, v in r_.items() if k != '_text'} for r_ in rows]
    for r_ in pub:
        r_['crate'] = r_['crate'] if not spec['anon'] else f"r8-registry-{abs(hash(r_['crate'])) % 10**6}"
    out = {'label': label, 'commit': spec['commit'] if label != 'R8' else None, 'crates_fetched': n,
           'built_closure_registry_crates': len(closure), 'with_build_script': len(rows),
           'with_build_script_in_closure': sum(r_['in_built_closure'] for r_ in rows),
           'git_checkouts_fetched': len(gitdirs), 'rows': pub, 'fetch': lib.clean_rec(r)}
    t2.write_json(audit_out, out, spec['forbidden'])
    print(f'crates fetched: {n}; built closure (registry): {len(closure)}; build scripts: {len(rows)}; git checkouts: {len(gitdirs)}')
    # for the human: the flagged lines of every in-closure script
    for r_ in rows:
        tag = 'IN-CLOSURE' if r_['in_built_closure'] else 'not built'
        print(f"  {r_['crate']:<36} {r_['script']:<10} {r_['lines']:>5} lines links={r_['links']} [{tag}] flagged={r_['flagged']}")
    (t2.PRIV / f'scripts-{label}.txt').write_text(
        '\n'.join(f"=== {r_['crate']} ({'in closure' if r_['in_built_closure'] else 'not built'})\n{r_['_text']}" for r_ in rows
                  if r_['in_built_closure']))
    print('closure scripts written to the private dir for reading')
