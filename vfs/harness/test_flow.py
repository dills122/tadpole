"""Flow tests for the harness: pipe-safe waiting and slow-abort bookkeeping.

Run: python3 -B -m unittest discover -s vfs/harness -p "test_*.py"   (from the repo root)
"""
import importlib.util
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location("v1", Path(__file__).with_name("v1.py"))
v1 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(v1)


def spawn(code):
    return subprocess.Popen([sys.executable, "-c", code], stdout=subprocess.PIPE, stderr=subprocess.PIPE)


class WaitTests(unittest.TestCase):
    def test_large_output_that_finishes_quickly_is_not_treated_as_slow(self):
        # 400 KB of stdout is more than a pipe buffer. Waiting without reading would block.
        p = spawn("print('x' * 400000)")
        probed = []
        out, err, timed_out = v1.communicate_probing(p, first_wait=5, limit=30, on_first_timeout=lambda: probed.append(1))
        self.assertEqual(len(out), 400001)
        self.assertFalse(timed_out)
        self.assertEqual(probed, [], "the probe must not start for a process that was only waiting on the pipe")

    def test_a_really_slow_process_starts_the_probe_once(self):
        p = spawn("import time; time.sleep(1.5); print('done')")
        probed = []
        out, err, timed_out = v1.communicate_probing(p, first_wait=0.3, limit=30, on_first_timeout=lambda: probed.append(1))
        self.assertEqual(out.strip(), b"done")
        self.assertFalse(timed_out)
        self.assertEqual(probed, [1])

    def test_hard_limit_kills(self):
        p = spawn("import time; time.sleep(30)")
        out, err, timed_out = v1.communicate_probing(p, first_wait=0.2, limit=1, on_first_timeout=lambda: None)
        self.assertTrue(timed_out)


class FakeRun(v1.Run):
    """A Run with the passes and the clock stubbed out."""

    def __init__(self, passes):
        self.passes = list(passes)
        self.res = {"failures": [], "workloads": {}}
        self.trials = {"status": 2}
        self.warmups = {"status": 1}
        self.server = None
        self.events = []
        self.out = Path(tempfile.mkdtemp(prefix="tpv1-test-"))

    def pass_(self, work, arm, mode):
        return self.passes.pop(0)

    def emit(self, kind, **d):
        self.events.append((kind, d))

    def log(self, msg):
        pass

    def checkpoint(self):
        pass

    def sampler_start(self):
        pass

    def sampler_stop(self):
        return {"cpu_s": 0, "peak_rss_mb": 0}


class SlowAbortTests(unittest.TestCase):
    def setUp(self):
        self._old = v1.SLOW_ABORT_S
        v1.SLOW_ABORT_S = 10

    def tearDown(self):
        v1.SLOW_ABORT_S = self._old

    def whats(self, r):
        return [f["what"] for f in r.res["failures"]]

    def test_slow_and_wrong_warmup_keeps_the_correctness_failures(self):
        # plain warm-up, then a 60 s NFS warm-up that is also not clean
        r = FakeRun([(0.2, []), (60.0, ["view 0: status not clean: 3 lines; stderr: 'boom'"])])
        r.measure("status", ("plain", "nfs"))
        self.assertIn("status/S/nfs/warmup", self.whats(r))
        self.assertIn("status/S/nfs/too-slow", self.whats(r))
        self.assertTrue(any("boom" in f["detail"] for f in r.res["failures"]))

    def test_slow_and_wrong_trial_keeps_the_correctness_failures(self):
        # warm-ups fine and fast, first trial: plain, then a slow and wrong NFS pass
        r = FakeRun([(0.2, []), (1.0, []), (0.2, []), (60.0, ["view 3: status not clean: 9 lines; stderr: 'bang'"])])
        r.measure("status", ("plain", "nfs"))
        self.assertIn("status/S/nfs/trial0", self.whats(r))
        self.assertIn("status/S/nfs/too-slow", self.whats(r))
        self.assertTrue(any("bang" in f["detail"] for f in r.res["failures"]))


if __name__ == "__main__":
    unittest.main()
