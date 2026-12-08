"""Offline self-test of the NB1 harness: no network, no image, no registry. Run before the real run.

  python3 -I np1.py selftest
"""
import json
import os
import shutil
import sys
import tempfile
from pathlib import Path

import detect as D


def w(p, text):
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(text)


def main():
    import np1
    np1.install_helpers()
    fails = []

    def check(name, cond):
        print(('ok   ' if cond else 'FAIL ') + name)
        if not cond:
            fails.append(name)

    tmp = Path(tempfile.mkdtemp(prefix='np1-selftest-', dir='/private/tmp'))
    try:
        # --- detection rows
        r = tmp / 'npm3'
        w(r / 'package.json', json.dumps({'name': 'a', 'dependencies': {'x': '^1.0.0'}}))
        w(r / 'package-lock.json', json.dumps({'lockfileVersion': 3, 'packages': {
            '': {}, 'node_modules/x': {'version': '1.2.3', 'resolved': 'https://registry.npmjs.org/x/-/x-1.2.3.tgz'},
            'node_modules/fsevents': {'version': '2.3.3', 'hasInstallScript': True, 'resolved': 'https://registry.npmjs.org/f.tgz'}}}))
        d = D.detect_static(r)
        check('npm v3 admitted', d['decision'] == 'engine' and d['kind'] == 'npm')
        check('lockfile install-script names', d['facts']['lockfile_install_script_packages'] == ['fsevents'])
        v1 = tmp / 'npm1'
        w(v1 / 'package.json', '{}')
        w(v1 / 'package-lock.json', json.dumps({'lockfileVersion': 1}))
        check('npm v1 falls back', 'R_NPM_LOCK_V1' in D.detect_static(v1)['reasons'])
        ws = tmp / 'ws'
        w(ws / 'package.json', json.dumps({'workspaces': ['p/*']}))
        w(ws / 'package-lock.json', json.dumps({'lockfileVersion': 2, 'packages': {}}))
        check('workspaces fall back', 'R_WORKSPACES' in D.detect_static(ws)['reasons'])
        pm = tmp / 'pm'
        w(pm / 'package.json', json.dumps({'packageManager': 'pnpm@9.0.0'}))
        w(pm / 'package-lock.json', json.dumps({'lockfileVersion': 3, 'packages': {}}))
        check('packageManager disagreeing falls back', 'R_PM_FIELD_DISAGREES' in D.detect_static(pm)['reasons'])
        pm2 = tmp / 'pm2'
        w(pm2 / 'package.json', json.dumps({'packageManager': 'npm@11.17.0'}))
        w(pm2 / 'package-lock.json', json.dumps({'lockfileVersion': 3, 'packages': {}}))
        check('packageManager agreeing does not', 'R_PM_FIELD_DISAGREES' not in D.detect_static(pm2)['reasons'])
        rc = tmp / 'rc'
        w(rc / 'package.json', '{}')
        w(rc / 'package-lock.json', json.dumps({'lockfileVersion': 3, 'packages': {}}))
        w(rc / '.npmrc', '@acme:registry=https://example.invalid/\n//example.invalid/:_authToken=${T}\n')
        check('private registry or auth refuses the run', D.detect_static(rc)['decision'] == 'refuse')
        w(rc / '.npmrc', 'legacy-peer-deps=true\n')
        check('rc setting falls back, does not refuse', D.detect_static(rc)['decision'] == 'fallback')
        host = tmp / 'host'
        w(host / 'package.json', '{}')
        w(host / 'package-lock.json', json.dumps({'lockfileVersion': 3, 'packages': {
            'node_modules/y': {'version': '1.0.0', 'resolved': 'https://npm.internal.example/y.tgz'}}}))
        check('non-public lockfile host refuses', D.detect_static(host)['decision'] == 'refuse')
        gh = tmp / 'gh'
        w(gh / 'package.json', '{}')
        w(gh / 'package-lock.json', json.dumps({'lockfileVersion': 3, 'packages': {
            'node_modules/y': {'version': '1.0.0', 'resolved': 'https://codeload.github.com/o/y/tar.gz/abc'}}}))
        dg = D.detect_static(gh)
        check('public GitHub tarball host falls back, does not refuse', dg['decision'] == 'fallback' and 'R_EXOTIC_SOURCE' in dg['reasons'])
        yc = tmp / 'yc'
        w(yc / 'package.json', '{}')
        w(yc / 'yarn.lock', '# yarn lockfile v1\n\n\n"@a/b@^1.0.0", "@a/b@^1.1.0":\n  version "1.2.0"\n  resolved "https://registry.yarnpkg.com/@a/b/-/b-1.2.0.tgz#x"\n\nc@^2.0.0:\n  version "2.0.1"\n')
        dy = D.detect_static(yc)
        check('yarn classic admitted', dy['decision'] == 'engine' and dy['kind'] == 'yarn-classic')
        check('yarn lock parse', D.yarn_lock_parse(yc / 'yarn.lock')[0] == {'@a/b@1.2.0', 'c@2.0.1'})
        yb = tmp / 'yb'
        w(yb / 'package.json', '{}')
        w(yb / 'yarn.lock', '__metadata:\n  version: 8\n')
        check('yarn berry falls back', 'R_YARN_BERRY' in D.detect_static(yb)['reasons'])
        two = tmp / 'two'
        w(two / 'package.json', '{}')
        w(two / 'package-lock.json', json.dumps({'lockfileVersion': 3}))
        w(two / 'yarn.lock', '# yarn lockfile v1\n')
        check('two lockfiles fall back', 'R_AMBIGUOUS_LOCKFILES' in D.detect_static(two)['reasons'])
        # --- lock parsers and tree scans
        pl = tmp / 'pnpm-lock.yaml'
        pl.write_text("lockfileVersion: '9.0'\n\nimporters:\n  .:\n    dependencies:\n      x:\n        version: 1.2.3\n\npackages:\n\n  '@a/b@1.2.0':\n    resolution: {integrity: x}\n\n  x@1.2.3:\n    resolution: {integrity: y}\n\nsnapshots:\n\n  x@1.2.3(peer@1.0.0): {}\n")
        check('pnpm lock packages block', D.pnpm_lock_packages(pl) == {'@a/b@1.2.0', 'x@1.2.3'})
        nm = tmp / 'tree' / 'node_modules'
        w(nm / 'x' / 'package.json', json.dumps({'name': 'x', 'version': '1.2.3', 'scripts': {'postinstall': 'node a'}}))
        w(nm / '@a' / 'b' / 'package.json', json.dumps({'name': '@a/b', 'version': '1.2.0'}))
        w(nm / '@a' / 'b' / 'binding.gyp', '{}')
        w(nm / 'x' / 'node_modules' / 'z' / 'package.json', json.dumps({'name': 'z', 'version': '0.1.0'}))
        w(nm / '.bin' / 'tool', '')
        check('installed package set (scoped and nested)', D.installed_pkg_set(nm) == {'x@1.2.3', '@a/b@1.2.0', 'z@0.1.0'})
        sc = D.scan_installed_scripts(nm)
        check('install scripts and binding.gyp found', sorted(sc) == ['@a/b', 'x'])
        w(nm / 'x' / 'test' / 'fixture' / 'package.json', json.dumps({'name': 'fixture-only', 'version': '1.0.0', 'scripts': {'postinstall': 'node a'}}))
        check('bundled fixture package.json is not a dependency', 'fixture-only' not in D.scan_installed_scripts(nm))
        check('package roots are real roots only', sorted(os.path.relpath(p, nm) for p in D.package_roots(nm)) == ['@a/b', 'x', 'x/node_modules/z'])
        check('allow-list row', D.scripts_row(sc) == (True, True, ['@a/b', 'x']) and D.scripts_row({'fsevents': ['binding.gyp']}) == (True, False, []))
        check('engines satisfied by node on tools path', np1.node_satisfies('>=18') is True and np1.node_satisfies('<10') is False)
        # --- sandbox: real home denied, outside network denied (a connection attempt that must fail)
        env = np1.base_env(tmp / 'envroot')
        rn = np1.Run('selftest')
        r = np1.run(env, ['/bin/ls', os.path.expanduser('~/Library')], tmp, rn.log('ls-home'), timeout=20, nice=False)
        check('sandbox denies the real home', r['rc'] != 0)
        r = np1.run(env, ['/usr/bin/curl', '-sS', '-m', '4', '-o', '/dev/null', 'https://registry.npmjs.org/'], tmp, rn.log('curl-off'), timeout=20, nice=False)
        check('offline profile denies outbound connections', r['rc'] != 0)
        # --- pnpm flags accepted; read-back inside the root; zero-dependency fixture, no network needed
        root = tmp / 'pnpmroot'
        env = np1.base_env(root)
        ok, rb = np1.pnpm_readback(env, root, rn)
        check('pnpm store and cache read back inside the root', ok and rb == {'store': 'inside', 'cache': 'inside'})
        stage = root / 'stage'
        w(stage / 'package.json', json.dumps({'name': 'z', 'version': '1.0.0'}))
        w(stage / 'package-lock.json', json.dumps({'name': 'z', 'version': '1.0.0', 'lockfileVersion': 3, 'requires': True, 'packages': {'': {'name': 'z', 'version': '1.0.0'}}}))
        fl = np1.pnpm_flags(root)
        r1 = np1.run(env, [np1.PNPM, 'import'] + fl, stage, rn.log('pnpm-import'), timeout=120, nice=False)
        r2 = np1.run(env, [np1.PNPM, 'install', '--frozen-lockfile', '--offline'] + fl, stage, rn.log('pnpm-install'), timeout=120, nice=False)
        check(f'pnpm import accepts the flags (rc {r1["rc"]})', r1['rc'] == 0 and (stage / 'pnpm-lock.yaml').exists())
        check(f'pnpm install --frozen-lockfile --offline accepts the flags (rc {r2["rc"]})', r2['rc'] == 0)
        check('no state written outside the root', not any((tmp / x).exists() for x in ('store', 'cache')))
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    print('FAILED: ' + ', '.join(fails) if fails else 'all ok')
    return 1 if fails else 0


if __name__ == '__main__':
    sys.exit(main())
