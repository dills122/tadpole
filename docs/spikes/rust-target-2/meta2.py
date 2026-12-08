"""Offline `cargo metadata --filter-platform` for one repository, from the cargo
home that fetch2.py already copied to the private directory. No network.
Writes <private>/meta-<label>.json (names only; used for the dependents closure).

    python3 -I docs/spikes/rust-target-2/meta2.py <T|P|R8>
"""
import shutil, sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
import t2lib as t2
lib = t2.lib

label = sys.argv[1]
spec = t2.load_spec(label)
tc = lib.find_toolchain()
with lib.Image(f'meta-{label.lower()}', '4g') as img:
    mnt = img.mnt
    src = mnt / 'src'
    shutil.copytree(t2.PRIV / f'cargo-home-{label}', mnt / 'cargo-home', symlinks=True)
    lib.git(['clone', '-q', '--local', '--no-hardlinks', spec['repo'], str(src)], cwd='/private/tmp')
    lib.git(['checkout', '-q', '--detach', spec['commit']], cwd=src)
    r = lib.run_cmd([str(tc / 'bin' / 'cargo'), 'metadata', '--format-version', '1', '--offline', '--locked',
                     '--filter-platform', 'aarch64-apple-darwin'], src, lib.cargo_env(mnt, tc),
                    lib.profile(mnt, tc, network=False), mnt / 'logs', 'meta', 600, nice=False)
    print(label, 'metadata rc', r['rc'])
    if r['rc']:
        sys.exit(1)
    shutil.copy(r['out'], t2.PRIV / f'meta-{label}.json')
