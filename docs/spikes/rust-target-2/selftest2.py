"""Self-test of what SPIKE-RUST-2 adds. Throwaway fixture, no dependency fetch,
no network. Run: python3 -I docs/spikes/rust-target-2/selftest2.py

Checks: the sandbox (as SPIKE-RUST), that the target-runner override stops a
config-file runner from running (the owner's repository's runner codesigns),
and the carry rule's unit behaviour (equal bytes get the record's time, any
other file gets now; seed_ok refuses a modified or newer file).
"""
import os, sys, time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
import t2lib as t2
lib = t2.lib

ok = True


def check(name, cond, extra=''):
    global ok
    ok &= bool(cond)
    print(('PASS ' if cond else 'FAIL ') + name + (' ' + str(extra) if extra else ''))


tc = lib.find_toolchain()
with lib.Image('selftest2', '4g') as img:
    mnt = img.mnt
    env = lib.cargo_env(mnt, tc, extra=dict(t2.RUNNER_ENV))
    off = lib.profile(mnt, tc, network=False)
    logs = mnt / 'logs'
    r = lib.run_cmd(['/bin/ls', str(Path(lib.HOME) / '.cargo')], mnt, env, off, logs, 'read-cargo', 30, nice=False)
    check('owner ~/.cargo is not readable in the sandbox', r['rc'] != 0, r['rc'])
    r = lib.run_cmd(['/usr/bin/touch', '/private/tmp/tprt2-selftest-outside'], mnt, env, off, logs, 'w-out', 30, nice=False)
    check('write outside the image denied', r['rc'] != 0 and not os.path.exists('/private/tmp/tprt2-selftest-outside'), r['rc'])
    r = lib.run_cmd(['/usr/bin/curl', '-sS', '--max-time', '6', 'https://index.crates.io/config.json'], mnt, env, off, logs,
                    'net', 30, nice=False)
    check('external network denied', r['rc'] != 0, r['rc'])

    # runner override: a config-file runner that would "sign" must not run
    fx = t2.make_fixture(mnt / 'fx')
    flag = mnt / 'runner-ran'
    (fx / '.cargo').mkdir()
    (fx / '.cargo' / 'runner.sh').write_text(f'#!/bin/sh\ntouch "{flag}"\nexec "$@"\n')
    os.chmod(fx / '.cargo' / 'runner.sh', 0o755)
    (fx / '.cargo' / 'config.toml').write_text('[target.aarch64-apple-darwin]\nrunner = ".cargo/runner.sh"\n')
    r = lib.run_cmd([str(tc / 'bin' / 'cargo'), 'test', '--workspace', '--offline'], fx, env, off, logs, 'runner-override', 300)
    t = t2.parse_tests(r['out'])
    check('tests run with the runner override', r['rc'] == 0 and t['passed'] >= 2, t)
    check('the config-file runner did NOT run (nothing is signed)', not flag.exists())
    env_no = lib.cargo_env(mnt, tc)
    r = lib.run_cmd([str(tc / 'bin' / 'cargo'), 'test', '--workspace', '--offline'], fx, env_no, off, logs, 'runner-control', 300)
    check('control: without the override the config runner does run (the override is what stops it)', flag.exists(), r['rc'])

    # carry rule on a throwaway git repo
    repo = t2.make_fixture(mnt / 'repo')
    lib.run_cmd([str(tc / 'bin' / 'cargo'), 'build', '--offline'], repo, env, off, logs, 'repo-build', 300)
    prof_dir = repo / 'target' / 'debug'
    rec = t2.seed_record(repo, prof_dir)
    sok, why = t2.seed_ok(repo, rec)
    check('seed_ok accepts a freshly built clean tree', sok, why)
    dest = t2.make_fixture(mnt / 'dest')           # same bytes, new times, same content hash of files
    f_same, f_diff = dest / 'crates/fx-base/src/lib.rs', dest / 'crates/fx-top/src/lib.rs'
    f_diff.write_text(f_diff.read_text() + '// changed\n')
    old = time.time() - 40 * 86400
    os.utime(f_diff, (old, old))                    # an edited file that keeps an OLD time
    t0 = time.time_ns()
    c = t2.after_clone(dest, rec)
    rec_mt = rec['files']['crates/fx-base/src/lib.rs']['mtime_ns']
    check('equal-bytes file gets the record time', f_same.stat().st_mtime_ns == rec_mt, c)
    check('edited file (old time) is bumped to now, not carried', f_diff.stat().st_mtime_ns >= t0, c)
    f2 = repo / 'crates/fx-base/src/lib.rs'
    f2.write_text(f2.read_text() + '// edit after build\n')
    sok, why = t2.seed_ok(repo, rec)
    check('seed_ok refuses an edit after the build (ordinary time)', not sok, why)
    os.utime(f2, ns=(rec_mt, rec_mt))
    sok, why = t2.seed_ok(repo, rec)
    check('seed_ok refuses an edit whose time was restored (git differs)', not sok, why)
print('ALL PASS' if ok else 'FAILURES')
sys.exit(0 if ok else 1)
