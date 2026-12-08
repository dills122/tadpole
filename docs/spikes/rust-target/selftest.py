"""Self-test of the sandbox and the toolchain wiring. No dependency fetch, no
network, a 3-line crate. Run: python3 -I docs/spikes/rust-target/selftest.py"""
import os, socket, sys, threading
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
import lib

ok = True


def check(name, cond, extra=''):
    global ok
    ok &= bool(cond)
    print(('PASS ' if cond else 'FAIL ') + name + (' ' + str(extra) if extra else ''))


tc = lib.find_toolchain()
with lib.Image('selftest', '4g') as img:
    mnt = img.mnt
    env = lib.cargo_env(mnt, tc)
    off = lib.profile(mnt, tc, network=False)
    on = lib.profile(mnt, tc, network=True)
    logs = mnt / 'logs'
    v = lib.tool_versions(tc, env, off)
    check('cargo and rustc run by absolute path under the sandbox',
          v['cargo'].get('release') and v['rustc'].get('release'), (v['cargo'].get('release'), v['rustc'].get('release')))
    # reads of the owner's home denied
    probe = Path(lib.HOME) / '.cargo' / 'config.toml'
    r = lib.run_cmd(['/bin/ls', str(Path(lib.HOME) / '.cargo')], mnt, env, off, logs, 'read-cargo', 30, nice=False)
    check('owner ~/.cargo is not readable in the sandbox', r['rc'] != 0, r['rc'])
    r = lib.run_cmd(['/bin/ls', str(Path(lib.HOME) / '.rustup')], mnt, env, off, logs, 'read-rustup', 30, nice=False)
    check('owner ~/.rustup is not readable in the sandbox', r['rc'] != 0, r['rc'])
    r = lib.run_cmd([str(tc / 'bin' / 'rustc'), '--version'], mnt, env, off, logs, 'rustc-v', 30, nice=False)
    check('the toolchain directory is readable', r['rc'] == 0, r['rc'])
    # writes
    r = lib.run_cmd(['/usr/bin/touch', str(mnt / 'inside')], mnt, env, off, logs, 'w-in', 30, nice=False)
    check('write inside the image allowed', r['rc'] == 0 and (mnt / 'inside').exists(), r['rc'])
    r = lib.run_cmd(['/usr/bin/touch', '/private/tmp/tprt-selftest-outside'], mnt, env, off, logs, 'w-out', 30, nice=False)
    check('write outside the image denied', r['rc'] != 0 and not os.path.exists('/private/tmp/tprt-selftest-outside'), r['rc'])
    # network: external denied, loopback allowed
    r = lib.run_cmd(['/usr/bin/curl', '-sS', '--max-time', '6', 'https://index.crates.io/config.json'], mnt, env, off,
                    logs, 'net-ext', 30, nice=False)
    check('external network denied', r['rc'] != 0, r['rc'])
    srv = socket.socket(); srv.bind(('127.0.0.1', 0)); srv.listen(1)
    port = srv.getsockname()[1]
    threading.Thread(target=lambda: srv.accept(), daemon=True).start()
    r = lib.run_cmd(['/usr/bin/nc', '-z', '127.0.0.1', str(port)], mnt, env, off, logs, 'net-loop', 30, nice=False)
    check('loopback allowed', r['rc'] == 0, r['rc'])
    # hello crate: build + test --no-run, JSON units, build-dir split
    crate = mnt / 'hello'
    (crate / 'src').mkdir(parents=True)
    (crate / 'Cargo.toml').write_text('[package]\nname = "hello"\nversion = "0.0.0"\nedition = "2021"\n')
    (crate / 'src' / 'main.rs').write_text('fn main() { println!("hi"); }\n#[cfg(test)] mod t { #[test] fn x() {} }\n')
    r = lib.run_cmd([str(tc / 'bin' / 'cargo'), 'build', '--offline', '--message-format=json'], crate, env, off, logs, 'hello-build')
    units, bs = lib.parse_units(r['out'])
    check('hello builds under the sandbox (link works)', r['rc'] == 0 and units, (r['rc'], lib.unit_summary(units, bs)['path']))
    bdir = mnt / 'bd'
    env2 = lib.cargo_env(mnt, tc, extra={'CARGO_TARGET_DIR': str(mnt / 'td'), 'CARGO_BUILD_BUILD_DIR': str(bdir)})
    r = lib.run_cmd([str(tc / 'bin' / 'cargo'), 'build', '--offline', '--message-format=json'], crate, env2, off, logs, 'hello-bd')
    check('build-dir split builds', r['rc'] == 0, r['rc'])
    n_bd = sum(len(f) for _, _, f in os.walk(bdir)) if bdir.exists() else 0
    n_td = sum(len(f) for _, _, f in os.walk(mnt / 'td')) if (mnt / 'td').exists() else 0
    check('CARGO_BUILD_BUILD_DIR is honoured (files land in the build dir)', n_bd > 0, {'build_dir_files': n_bd, 'target_dir_files': n_td})
    # clonefile of a target tree
    lib.clonefile(mnt / 'hello' / 'target', mnt / 'hello-target-clone')
    check('clonefile of a target dir works', (mnt / 'hello-target-clone' / 'debug').is_dir())
    print('tool versions:', {k: (x.get('release'), x.get('host')) for k, x in v.items()})
sys.exit(0 if ok else 1)
