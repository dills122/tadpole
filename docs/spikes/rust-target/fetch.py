"""Phase 1: the single public-crates.io fetch of the lockfile-pinned
dependencies, into a small throwaway image, plus a listing of every
dependency build script for a human to read BEFORE any build runs.

    python3 -I docs/spikes/rust-target/fetch.py <repo> <commit> <audit-out.json>

The image stays attached (its path is printed) so run.py can copy the fetched
CARGO_HOME into each run image; run.py detaches it at the end. The fetch runs
under a sandbox that allows the network but denies reads of the owner's home
(except the toolchain) and writes outside the image.
"""
import json, os, re, sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
import lib

repo, commit, audit_out = sys.argv[1], sys.argv[2], sys.argv[3]
tc = lib.find_toolchain()
img = lib.Image('fetch', '6g').attach()
mnt = img.mnt
src = mnt / 'src'
lib.git(['clone', '-q', '--local', '--no-hardlinks', repo, str(src)], cwd='/private/tmp')
lib.git(['checkout', '-q', '--detach', commit], cwd=src)
assert lib.git(['rev-parse', 'HEAD'], cwd=src).stdout.strip() == commit
env = lib.cargo_env(mnt, tc, offline=False)
prof = lib.profile(mnt, tc, network=True)
host = 'aarch64-apple-darwin'
r = lib.run_cmd([str(tc / 'bin' / 'cargo'), 'fetch', '--locked', '--target', host], src, env, prof, mnt / 'logs', 'fetch', 1200, nice=False)
print('fetch rc', r['rc'], 'wall', r['wall_s'])
if r['rc']:
    print(Path(r['err']).read_text()[-1500:])
    sys.exit(1)

# audit: every crate with a build script or a links key, flagged tokens
reg = next((mnt / 'cargo-home' / 'registry' / 'src').iterdir())
FLAG = re.compile(r'Command::new\(\s*"([^"]+)"|reqwest|ureq|TcpStream|curl|wget|download|https?://|std::process::Command|\.spawn\(')
rows = []
n_crates = 0
for d in sorted(reg.iterdir()):
    n_crates += 1
    bs = d / 'build.rs'
    toml = (d / 'Cargo.toml').read_text(errors='replace') if (d / 'Cargo.toml').exists() else ''
    links = re.search(r'^links\s*=\s*"([^"]+)"', toml, re.M)
    custom = re.search(r'^build\s*=\s*"([^"]+)"', toml, re.M)
    if not bs.exists() and not custom:
        continue
    f = bs if bs.exists() else d / custom.group(1)
    text = f.read_text(errors='replace') if f.exists() else ''
    hits = sorted({m.group(0)[:60] for m in FLAG.finditer(text)})
    rows.append({'crate': d.name, 'script': f.name, 'lines': text.count('\n'), 'links': links.group(1) if links else None,
                 'flagged': hits})
out = {'commit': commit, 'crates_fetched': n_crates, 'with_build_script': len(rows), 'rows': rows,
       'fetch': lib.clean_rec(r), 'image_dir': str(img.dir)}
lib.write_json(audit_out, {k: v for k, v in out.items() if k != 'image_dir'})
print(f'crates fetched: {n_crates}; with a build script: {len(rows)}')
for row in rows:
    print(f"  {row['crate']:<34} {row['script']:<10} {row['lines']:>5} lines links={row['links']} flagged={row['flagged']}")
print('FETCH_IMAGE_DIR', img.dir)
print('FETCH_MNT', img.mnt)
