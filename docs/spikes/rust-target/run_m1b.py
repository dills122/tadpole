"""Exploratory M1b (evidence file section 0.9): seed clone plus a time carry.
One image, one cold build, two variants. Run once, after the main run.

    python3 -I docs/spikes/rust-target/run_m1b.py <repo> <commit> <fetch-mnt> <out-dir>
"""
import os, shutil, sys, time
from pathlib import Path
here = Path(__file__).resolve().parent
sys.path.insert(0, str(here))
import lib
import run  # reads sys.argv[1:5]; only its Pair helpers are used here


def carry_times(src_wt, dst_wt):
    """Set the time of every tracked file in dst whose bytes equal the same
    path in src to src's time. Returns counts only."""
    same = diff = skipped = 0
    for f in lib.git(['ls-files', '-z'], cwd=dst_wt).stdout.split('\0'):
        if not f:
            continue
        a, b = Path(src_wt) / f, Path(dst_wt) / f
        if a.is_symlink() or b.is_symlink() or not a.is_file() or not b.is_file():
            skipped += 1
            continue
        if a.read_bytes() == b.read_bytes():
            st = os.stat(a)
            os.utime(b, ns=(st.st_atime_ns, st.st_mtime_ns))
            same += 1
        else:
            diff += 1
    return {'same': same, 'differ': diff, 'skipped': skipped}


class M1b(run.Pair):
    def go(self):
        self.rec['order'] = ['M0', 'M1b']
        self.rec['load_wait'] = run.wait_for_load()
        with lib.Image('m1b', '40g') as img:
            self.img, self.mnt = img, img.mnt
            self.logs = self.mnt / 'logs'
            shutil.copytree(run.fetch_mnt / 'cargo-home', self.mnt / 'cargo-home', symlinks=True)
            self.src = self.mnt / 'src'
            lib.git(['clone', '-q', '--local', '--no-hardlinks', run.repo, str(self.src)], cwd='/private/tmp')
            lib.git(['checkout', '-q', '--detach', run.commit], cwd=self.src)
            self.wt = self.mnt / 'wt'
            self.wt.mkdir()
            self.prof = lib.profile(self.mnt, self.tc, network=False)
            self.env = lib.cargo_env(self.mnt, self.tc, run.JOBS)
            self.rec['baseline_free_bytes'] = img.free()
            with self.stage('M0_worktree_add'):
                self.a0 = self.add_wt('a0')
            with self.stage('M0_cold_build'):
                b0, u0 = self.build(self.a0, self.env, 'a0-cold')
            f0 = self.final_shas(u0)
            a0t = self.a0 / 'target'
            for name, edit in (('b1', False), ('b2', True)):
                with self.stage(f'M1b_{name}_add'):
                    w = self.add_wt(name, edit=edit)
                self.rec['checks'][f'{name}_time_carry'] = carry_times(self.a0, w)
                with self.stage(f'M1b_{name}_clone'):
                    lib.clonefile(a0t, w / 'target')
                with self.stage(f'M1b_{name}_build'):
                    r, u = self.build(w, self.env, name)
                self.units_keep[name] = lib.compact_units(u)
                self.rec['checks'][f'{name}_marker'] = self.has_marker(u)
                fs = self.final_shas(u)
                self.rec['checks'][f'{name}_finals_equal_a0'] = {k: fs.get(k) == f0.get(k) for k in f0}
                self.rec['checks'][f'{name}_git_status'] = self.gitstatus(w)
            rv, _ = self.build(self.a0, self.env, 'a0-after-m1b')
            self.rec['final_free_bytes'] = img.free()
        lib.write_json(run.out_dir / 'm1b.json', self.rec)
        lib.write_json(run.out_dir / 'units-m1b.json', self.units_keep)


if __name__ == '__main__':
    M1b(0, lib.find_toolchain()).go()
    print('DONE')
