"""Tests for the harness controls: timing window, process groups, stop rules, cleanup, parsing.

Run: python3 -B -m unittest discover -s vfs/harness -p "test_*.py"   (from the repo root)
"""
import importlib.util
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import textwrap
import time
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location("v1", Path(__file__).with_name("v1.py"))
v1 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(v1)

PY = sys.executable


def spawn(code):
    return subprocess.Popen([PY, "-c", code], stdout=subprocess.PIPE, stderr=subprocess.PIPE)


def spec_of(code):
    return ([PY, "-c", code], dict(os.environ), None)


class WaitTests(unittest.TestCase):
    def test_large_output_that_finishes_quickly_is_not_treated_as_slow(self):
        p = spawn("print('x' * 400000)")
        probed = []
        out, err, timed_out = v1.communicate_probing(p, first_wait=5, limit=30, on_first_timeout=lambda: probed.append(1))
        self.assertEqual(len(out), 400001)
        self.assertFalse(timed_out)
        self.assertEqual(probed, [])

    def test_a_really_slow_process_starts_the_probe_once(self):
        p = spawn("import time; time.sleep(1.5); print('done')")
        probed = []
        out, err, timed_out = v1.communicate_probing(p, first_wait=0.3, limit=30, on_first_timeout=lambda: probed.append(1))
        self.assertEqual(out.strip(), b"done")
        self.assertEqual(probed, [1])

    def test_hard_limit_kills(self):
        p = spawn("import time; time.sleep(30)")
        out, err, timed_out = v1.communicate_probing(p, first_wait=0.2, limit=1, on_first_timeout=lambda: None)
        self.assertTrue(timed_out)


class RunGroupTests(unittest.TestCase):
    def test_concurrent_group_runs_in_parallel_and_returns_every_result(self):
        specs = [spec_of("import time; time.sleep(0.6); print('a')") for _ in range(5)]
        results, secs = v1.run_group(specs, True, 20)
        self.assertEqual([r.out.strip() for r in results], [b"a"] * 5)
        self.assertLess(secs, 2.0, "five 0.6 s children must overlap")

    def test_sequential_group_adds_up(self):
        specs = [spec_of("import time; time.sleep(0.3)") for _ in range(3)]
        results, secs = v1.run_group(specs, False, 20)
        self.assertGreaterEqual(secs, 0.85)
        self.assertTrue(all(r.rc == 0 for r in results))

    def test_the_clock_covers_only_the_children(self):
        # Slow set-up work before the call is not part of the measured time.
        specs = [spec_of("pass")]
        time.sleep(0.5)  # "set-up"
        _, secs = v1.run_group(specs, False, 20)
        self.assertLess(secs, 0.4)

    def test_timeout_kills_the_whole_process_group(self):
        marker = "31.4159"
        code = f"import subprocess,time; subprocess.Popen(['sleep','{marker}']); time.sleep(60)"
        results, secs = v1.run_group([spec_of(code)], False, 1.0)
        self.assertTrue(results[0].timed_out)
        self.assertLess(secs, 5)
        time.sleep(0.3)
        left = subprocess.run(["pgrep", "-f", f"sleep {marker}"], capture_output=True, text=True).stdout.strip()
        self.assertEqual(left, "", "a grandchild survived the timeout")

    def test_sequential_group_stops_launching_after_its_limit(self):
        specs = [spec_of("import time; time.sleep(5)"), spec_of("print('never')")]
        results, secs = v1.run_group(specs, False, 0.5)
        self.assertTrue(results[0].timed_out)
        self.assertTrue(results[1].not_run)

    def test_big_output_in_a_concurrent_group_does_not_deadlock(self):
        specs = [spec_of("print('y' * 500000)") for _ in range(4)]
        results, secs = v1.run_group(specs, True, 20)
        self.assertTrue(all(len(r.out) == 500001 and not r.timed_out for r in results))


NFSSTAT = """Client Info:
NFSv3 RPC Counts:
     Getattr      Setattr       Lookup     Readlink         Read        Write 
      873650            0        49796          110      1807321            0 
      Create       Remove       Rename         Link      Symlink        Mkdir 
           0            0            0            0            0            0 
       Rmdir      Readdir     RdirPlus       Access        Mknod       Fsstat 
           0            0          256       903844            0          274 
NLM RPC Counts:
        Lock         Test       Unlock 
           0            0            0 
RPC Info:
    TimedOut      Invalid    X Replies      Retries     Requests 
        1120            0            2            0      3635275 
Cache Info:
   Attr Hits  Attr Misses 
    14533092       875615 
"""


class ParseTests(unittest.TestCase):
    def test_parse_nfsstat(self):
        d = v1.parse_nfsstat(NFSSTAT)
        self.assertEqual(d["rpc.Getattr"], 873650)
        self.assertEqual(d["rpc.RdirPlus"], 256)
        self.assertEqual(d["info.TimedOut"], 1120)
        self.assertEqual(d["info.Requests"], 3635275)
        self.assertNotIn("Attr Hits", " ".join(d))

    def test_delta_keeps_only_changes(self):
        a = {"rpc.Getattr": 10, "rpc.Read": 5, "info.Requests": 100}
        b = {"rpc.Getattr": 14, "rpc.Read": 5, "info.Requests": 130, "rpc.Lookup": 2}
        self.assertEqual(v1.delta(a, b), {"rpc.Getattr": 4, "info.Requests": 30, "rpc.Lookup": 2})

    def test_server_delta(self):
        snap = lambda seq, u, n: {"seq": seq, "rusage": {"user_s": u, "system_s": 0.5, "maxrss_bytes": 50_000_000},
                                  "dispatch": {"read": {"count": n, "total_ms": n * 0.1}},
                                  "handler": {"ops": {"read": {"count": n, "total_ms": n * 0.02}},
                                              "errors": {"lookup:NFS3ERR_NOENT": n}, "fd_open_failures": 0,
                                              "fd_cache_clears": 0, "fd_budget_refusals": 0}}
        d = v1.server_delta(snap(1, 1.0, 10), snap(2, 3.0, 110))
        self.assertEqual(d["rusage_user_s"], 2.0)
        self.assertEqual(d["rpc"]["read"]["count"], 100)
        self.assertAlmostEqual(d["rpc"]["read"]["mean_us"], 100.0, places=0)
        self.assertAlmostEqual(d["handler"]["read"]["mean_us"], 20.0, places=0)
        self.assertEqual(d["errors"], {"lookup:NFS3ERR_NOENT": 100})
        self.assertIsNone(v1.server_delta(None, snap(2, 3.0, 110)))

    def test_limit_time(self):
        self.assertAlmostEqual(v1.limit_time("status", 2.0), 3.0)
        self.assertAlmostEqual(v1.limit_time("build", 10.0), 13.0)
        self.assertAlmostEqual(v1.limit_time("scan", 0.1), 0.35)
        self.assertAlmostEqual(v1.limit_time("scan", 10.0), 15.0)


class FakeRun(v1.Run):
    """A Run with the passes and the clock stubbed out."""

    def __init__(self, passes, remaining=1000.0):
        self.passes = list(passes)
        self.res = {"failures": [], "workloads": {}, "info": {}, "telemetry_missing": 0}
        self.trials = {"status": 4, "scan": 4, "build": 4, "check": 3}
        self.warmups = {"status": 1, "scan": 1, "build": 1, "check": 1}
        self.server = None
        self.events = []
        self.nviews = 2
        self._remaining = remaining
        self.out = Path(tempfile.mkdtemp(prefix="tpv1-test-"))
        self.root = self.out
        import atexit
        atexit.register(shutil.rmtree, self.out, ignore_errors=True)
        self.mounted = []
        self.cleaned = False
        self.stopped_index = False

    def remaining(self):
        return self._remaining

    def run_pass(self, work, arm, mode):
        item = self.passes.pop(0)
        if isinstance(item, v1.PassResult):
            return item
        secs, errs = item[0], item[1]
        return v1.PassResult(secs, errs, timed_out=(len(item) > 2 and item[2]))

    def assert_index_stat(self, arms):
        self.stopped_index = True

    def emit(self, event, **d):
        self.events.append((event, d))

    def log(self, msg):
        pass

    def checkpoint(self):
        pass


def seq(*items):
    return list(items)


class StopRuleTests(unittest.TestCase):
    def test_a_dirty_status_stops_the_whole_run_and_keeps_git_stderr(self):
        r = FakeRun([(0.2, []), (1.0, ["view 0: status not clean: 3 lines, first: ' M a'; stderr: 'boom'"])])
        with self.assertRaises(v1.Stop) as cm:
            r.measure("status", ("plain", "nfs"))
        self.assertEqual(cm.exception.kind, "correctness")
        self.assertTrue(any("boom" in f["detail"] for f in r.res["failures"]))

    def test_a_timeout_stops_the_whole_run_as_a_timeout(self):
        r = FakeRun([(0.2, []), (30.0, ["view 0: timeout"], True)])
        with self.assertRaises(v1.Stop) as cm:
            r.measure("status", ("plain", "nfs"))
        self.assertEqual(cm.exception.kind, "timeout")

    def test_a_timeout_under_a_capped_budget_is_a_deadline_stop(self):
        r = FakeRun([v1.PassResult(9.0, ["view 0: timeout"], timed_out=True, capped=True)] * 2)
        with self.assertRaises(v1.Stop) as cm:
            r.measure("status", ("plain",))
        self.assertEqual(cm.exception.kind, "deadline")

    def test_assert_index_runs_after_the_status_warmups(self):
        r = FakeRun([(0.2, []), (0.3, [])] + [(0.2, []), (0.3, [])] * 8)
        r.measure("status", ("plain", "nfs"), modes=("S",))
        self.assertTrue(r.stopped_index)

    def test_one_nfs_pass_over_10x_plain_plus_2s_stops_that_workload_only(self):
        # plain 0.2 s warm-up, NFS warm-up 0.5, trial0: plain 0.2, nfs 5.0 (> 10*0.2+2 = 4)
        r = FakeRun([(0.2, []), (0.5, []), (0.2, []), (5.0, [])])
        r.measure("status", ("plain", "nfs"))  # returns, no exception
        self.assertIn("above 10x", r.res["workloads"]["status"]["stopped"])
        self.assertIn("NOT MET", v1.summarize(
            {"mode": "full", "status": "x", "versions": {}, "meta": {"commit": "x" * 12, "tracked_files": 1, "pinned_bytes": 1},
             "failures": [], "mount": {}, "workloads": r.res["workloads"], "probes": {}, "info": {}}))

    def test_futility_after_warmups_and_three_trials(self):
        # plain 1.0, NFS 4.0: limit 1.5 s, 2x = 3.0 s, so futile after trial 3
        items = [(1.0, []), (4.0, [])]  # warm-ups
        for _ in range(3):
            items += [(1.0, []), (4.0, [])]
        r = FakeRun(items)
        r.measure("status", ("plain", "nfs"))
        w = r.res["workloads"]["status"]
        self.assertIn("above 2x the limit", w["stopped"])
        self.assertEqual(len(w["modes"]["S"]["nfs"]), 3)
        self.assertNotIn("C", w["modes"], "the workload must not go on to mode C")

    def test_not_futile_when_within_twice_the_limit(self):
        items = [(1.0, []), (2.5, [])]
        for _ in range(4):
            items += [(1.0, []), (2.5, [])]
        r = FakeRun(items)
        r.measure("status", ("plain", "nfs"), modes=("S",))
        self.assertNotIn("stopped", r.res["workloads"]["status"])
        self.assertEqual(len(r.res["workloads"]["status"]["modes"]["S"]["nfs"]), 4)

    def test_scan_futility_uses_the_floor(self):
        # plain 0.1 s: limit 0.35, 2x = 0.7. NFS 0.6 s is not futile; ratio 6 but inside the floor rule
        items = [(0.1, []), (0.6, [])]
        for _ in range(4):
            items += [(0.1, []), (0.6, [])]
        r = FakeRun(items)
        r.measure("scan", ("plain", "nfs"), modes=("S",))
        self.assertNotIn("stopped", r.res["workloads"]["scan"])

    def test_informational_arms_never_trigger_futility(self):
        items = [(1.0, []), (9.0, [])]
        for _ in range(3):
            items += [(1.0, []), (9.0, [])]
        r = FakeRun(items)
        r.measure("check", ("plain", "nfs"), label="check_info", trials=3, modes=("S",), gated=False)
        self.assertNotIn("stopped", r.res["workloads"]["check_info"])


class CleanupTests(unittest.TestCase):
    def make(self, script_body, mounts=()):
        d = Path(tempfile.mkdtemp(prefix="tpv1-clean-"))
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        script = d / "cleanup.sh"
        script.write_text("#!/bin/sh\n" + script_body)
        script.chmod(0o755)
        r = FakeRun([])
        r.root = d
        self._saved = (v1.CLEANUP, FakeRun.mounts_under_root)
        v1.CLEANUP = script
        self.seen_sigint = []

        def fake_mounts(run_self):
            self.seen_sigint.append(signal.getsignal(signal.SIGINT))
            return list(mounts)
        FakeRun.mounts_under_root = fake_mounts
        return r

    def tearDown(self):
        v1.CLEANUP, FakeRun.mounts_under_root = self._saved

    def test_success_marks_done(self):
        r = self.make("exit 0\n")
        self.assertTrue(r.cleanup())
        self.assertTrue(r.cleaned)

    def test_failure_is_not_marked_done_and_is_a_failed_run(self):
        r = self.make("exit 1\n")
        self.assertFalse(r.cleanup())
        self.assertFalse(r.cleaned, "a failed cleanup must be retried, not marked done")
        self.assertTrue(any(f["kind"] == "cleanup" for f in r.res["failures"]))

    def test_a_mount_left_fails_even_if_the_script_says_ok(self):
        r = self.make("exit 0\n", mounts=["/x/mnt"])
        self.assertFalse(r.cleanup())
        self.assertFalse(r.cleaned)

    def test_sigint_is_ignored_while_cleaning_and_restored_after(self):
        before = signal.getsignal(signal.SIGINT)
        r = self.make("exit 0\n")
        r.cleanup()
        self.assertEqual(self.seen_sigint, [signal.SIG_IGN])
        self.assertEqual(signal.getsignal(signal.SIGINT), before)


class IndexTests(unittest.TestCase):
    def repo(self):
        d = Path(tempfile.mkdtemp(prefix="tpv1-idx-"))
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        env = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null",
               "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.invalid",
               "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@example.invalid"}
        run = lambda *a, cwd=d: subprocess.run(["git", *a], cwd=cwd, env=env, check=True, capture_output=True)  # noqa: E731
        run("init", "-q", "-b", "main")
        (d / "a").write_text("x")
        run("add", "-A")
        run("commit", "-q", "-m", "m")
        return d, run

    def test_index_with_and_without_stat_data(self):
        d, run = self.repo()
        class R(FakeRun):
            def views(self, arm):
                return [d]
        r = R([])
        r.res["failures"] = []
        v1.Run.assert_index_stat(r, ("plain",))  # a normal checkout has stat data: no exception
        # an index built by read-tree into an empty directory has none
        z = Path(tempfile.mkdtemp(prefix="tpv1-idx0-"))
        self.addCleanup(shutil.rmtree, z, ignore_errors=True)
        env = {**os.environ, "GIT_DIR": str(d / ".git"), "GIT_WORK_TREE": str(z), "GIT_INDEX_FILE": str(z / "idx")}
        subprocess.run(["git", "read-tree", "HEAD"], env=env, check=True)
        # check the helper's detector the same way the harness does
        p = subprocess.run(["git", "ls-files", "--debug"], env=env, capture_output=True, text=True)
        self.assertIn("ctime: 0:0", p.stdout)


if __name__ == "__main__":
    unittest.main()
