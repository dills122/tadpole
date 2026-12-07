"""Synthetic check of lib.py: clone vs copy vs free-space delta (no real repo)."""
import os, shutil, sys, json, hashlib
from pathlib import Path
sys.path.insert(0, os.path.dirname(__file__))
import lib

with lib.Image('selftest', '2g') as img:
    m = img.mnt
    src = m / 'a'
    src.mkdir()
    for i in range(300):
        (src / f'f{i}').write_bytes(hashlib.shake_256(str(i).encode()).digest(8192 + i * 100))
    os.symlink('f1', src / 'l')
    res = {}
    f0 = img.free()
    lib.clonefile(src, m / 'b')
    f1 = img.free()
    shutil.copytree(src, m / 'c', symlinks=True)
    f2 = img.free()
    res['clone'] = lib.added_bytes(m, m / 'b'); res['clone']['free_delta'] = f0 - f1
    res['copy'] = lib.added_bytes(m, m / 'c'); res['copy']['free_delta'] = f1 - f2
    res['src_logical'] = lib.logical_bytes(src)
    print(json.dumps(res, indent=1))
