"""Synthetic check (public packages only): which import method does pnpm's
default `auto` use on this macOS volume? Counts multiply-linked files and
physical private bytes for default, clone and hardlink arms."""
import json, os, sys, shutil, subprocess
from pathlib import Path
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lib, pmlib, run_repo

S = Path(os.environ['TPND_SYN'])          # a synthetic repo with package.json only
with lib.Image('synpnpm', '4g') as img:
    src = img.mnt / 'seedrepo'
    shutil.copytree(S, src, ignore=shutil.ignore_patterns('.git', 'node_modules', 'package-lock.json'))
    env = lib.pm_env(img.mnt)
    env['npm_config_store_dir'] = str(img.mnt / 'store')
    for c in (['git', 'init', '-q'],):
        subprocess.run(c, cwd=src, env=env, check=True)
    r, _ = lib.sh(['node', str(pmlib.PNPM_JS), 'install', '--lockfile-only', '--ignore-scripts'], src, env)
    (src / '.gitignore').write_text('node_modules\n')
    subprocess.run(['git', 'add', '-A'], cwd=src, env=env, check=True)
    subprocess.run(['git', '-c', 'user.email=a@b', '-c', 'user.name=x', 'commit', '-qm', 'i'], cwd=src, env=env, check=True)
    ctx = pmlib.Ctx(img, 'SYNP', 'pnpm', src).setup()
    w = ctx.wt('prime'); ctx.install(w, offline=False); ctx.rm(w)
    out = []
    for method in (None, 'clone', 'hardlink'):
        w = ctx.wt(f'x-{method}')
        ctx.install(w, method=method)
        rec = ctx.measure(f'pnpm_{method or "auto"}', w, None, {'multilinked_files': run_repo.count_multilinked(w)})
        out.append({k: rec[k] for k in ('tag', 'bytes_private', 'bytes_shared', 'multilinked_files', 'files')})
    lib.write_json(Path(__file__).resolve().parent / 'data/SYN-pnpm-auto.json', {'records': out})
    print(json.dumps(out))
