"""Provenance for the NB1 scan correction (PR 139 review): is a package name that the first, unrestricted
installed-tree scan reported an installed dependency, or a fixture bundled inside another package?

A package that `npm ci` / `yarn install --frozen-lockfile` installs is a lockfile entry. A name with NO
lockfile entry at the pinned commit cannot be an installed package root, so what the scan saw was a
`package.json` inside some package's own files. Read-only: one blobless `git fetch --depth 1` of the
pinned commit per repository and a read of the lockfile blob; nothing is installed or run.

  python3 -I verify_fixtures.py > ../../gates/data/np1/scan-corrections.json
"""
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import np1  # noqa: E402

# (label, names the first scan reported that look like fixtures)
CANDIDATES = {'P1': ['ljharb-monorepo-symlink-test'], 'P3': ['ljharb-monorepo-symlink-test'],
              'N2': ['monorepo-symlink-test'], 'N7': ['ljharb-monorepo-symlink-test'],
              'N8': ['ljharb-monorepo-symlink-test'], 'Y1': ['monorepo-symlink-test']}
ENV = {'PATH': '/usr/bin:/bin', 'GIT_CONFIG_GLOBAL': '/dev/null', 'GIT_CONFIG_NOSYSTEM': '1', 'GIT_TERMINAL_PROMPT': '0',
       'HOME': '/private/tmp'}


def git(args, cwd):
    return subprocess.run(['git'] + args, cwd=cwd, env=ENV, capture_output=True, text=True)


def main():
    out = []
    for label, url, sha, own, mode, name in np1.REPOS:
        if label not in CANDIDATES:
            continue
        d = tempfile.mkdtemp(prefix='np1-fx-', dir='/private/tmp')
        git(['init', '-q'], d)
        r = git(['fetch', '-q', '--depth', '1', '--filter=blob:none', url, sha], d)
        lock = None
        for f in ('npm-shrinkwrap.json', 'package-lock.json', 'yarn.lock'):
            x = git(['show', f'FETCH_HEAD:{f}'], d)
            if x.returncode == 0:
                lock, text = f, x.stdout
                break
        for pkg in CANDIDATES[label]:
            if lock is None:
                out.append({'label': label, 'package': pkg, 'verified': False, 'why': 'lockfile not readable'})
                continue
            if lock.endswith('.json'):
                keys = json.loads(text).get('packages', {}).keys()
                present = any(k == f'node_modules/{pkg}' or k.endswith(f'/node_modules/{pkg}') for k in keys)
            else:
                present = bool(re.search(rf'^"?{re.escape(pkg)}@', text, re.M))
            out.append({'label': label, 'package': pkg, 'lockfile': lock, 'pinned_commit': sha,
                        'lockfile_entry_present': present, 'verified': not present,
                        'why': 'no lockfile entry at the pinned commit: not an installed package root, so a package.json bundled inside another package'
                        if not present else 'has a lockfile entry: NOT removed'})
        subprocess.run(['rm', '-rf', d])
    print(json.dumps({'note': 'provenance for removing fixture false positives from the first (unrestricted) installed-tree scan; see docs/gates/evidence/np1.md, review correction', 'entries': out}, indent=1, sort_keys=True))


if __name__ == '__main__':
    main()
