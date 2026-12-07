"""Verdict rules of summarize(): MET or NOT MET only for a complete workload.

Run: python3 -B -m unittest discover -s vfs/harness -p "test_*.py"   (from the repo root)
"""
import importlib.util
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location("v1", Path(__file__).with_name("v1.py"))
v1 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(v1)


def mode(plain, nfs):
    return {"plain": plain, "nfs": nfs, "first_pass": {}, "server": []}


def res(modes, trials=3, failures=(), slow=None, work="status"):
    w = {"trials": trials, "warmups": 1, "modes": modes}
    if slow:
        w["stopped"] = slow
    return {"mode": "full", "status": "partial", "versions": {}, "meta": {"commit": "x" * 12, "tracked_files": 1, "pinned_bytes": 1},
            "failures": list(failures), "mount": {}, "workloads": {work: w}, "probes": {}, "info": {}}


GOOD = [1.0, 1.0, 1.0]
FAST = [1.2, 1.2, 1.2]   # ratio 1.2, within 1.5
SLOW = [9.0, 9.0, 9.0]   # ratio 9, over 1.5


def verdict(r, work="status"):
    text = v1.summarize(r)
    line = [l for l in text.splitlines() if l.startswith(f"- {work}:")]
    return line[0] if line else ""


class DumpsTests(unittest.TestCase):
    def test_bytes_and_odd_values_do_not_break_result_writing(self):
        import json
        text = v1.dumps({"probe": b"END-OF-SPARSE!!\n", "t": (1, 2), "x": {1, 2}, "p": Path("/tmp")})
        back = json.loads(text)
        self.assertTrue(back["probe"].startswith("bytes:END-OF-SPARSE"))
        self.assertEqual(back["t"], [1, 2])


class VerdictTests(unittest.TestCase):
    def test_complete_within_limit_is_met(self):
        r = res({"S": mode(GOOD, FAST), "C": mode(GOOD, FAST)})
        self.assertIn("**MET**", verdict(r))

    def test_complete_over_limit_is_not_met(self):
        r = res({"S": mode(GOOD, FAST), "C": mode(GOOD, SLOW)})
        self.assertIn("**NOT MET**", verdict(r))

    def test_interrupted_after_good_s_trials_is_incomplete_not_met(self):
        r = res({"S": mode(GOOD[:2], FAST[:2])})
        self.assertIn("INCOMPLETE", verdict(r))
        self.assertNotIn("**MET**", verdict(r))

    def test_s_complete_c_not_started_is_incomplete(self):
        r = res({"S": mode(GOOD, FAST)})
        self.assertIn("INCOMPLETE", verdict(r))

    def test_s_complete_c_partial_is_incomplete(self):
        r = res({"S": mode(GOOD, FAST), "C": mode(GOOD, FAST[:1])})
        self.assertIn("INCOMPLETE", verdict(r))

    def test_plain_missing_trials_is_incomplete(self):
        r = res({"S": mode(GOOD, FAST), "C": mode(GOOD[:2], FAST)})
        self.assertIn("INCOMPLETE", verdict(r))

    def test_correctness_failure_stays_not_met_even_if_incomplete(self):
        r = res({"S": mode(GOOD[:1], FAST[:1])}, failures=[{"what": "status/S/nfs/trial0", "detail": "x"}])
        self.assertIn("NOT MET (correctness failure)", verdict(r))

    def test_slow_abort_stays_not_met(self):
        r = res({"S": mode(GOOD[:1], SLOW[:1])}, slow="mode S: one NFS pass took 130 s (limit 100 s)")
        self.assertIn("NOT MET (stopped:", verdict(r))

    def test_a_failure_in_an_informational_pass_does_not_touch_the_gated_verdict(self):
        r = res({"S": mode(GOOD, FAST), "C": mode(GOOD, FAST)})
        for what in ("status/S/nfs/info-cold", "status/S/nfs/info-idle", "info/status/S/nfs/info-cold"):
            r["failures"] = [{"what": what, "kind": "info", "detail": "x"}]
            self.assertIn("**MET**", verdict(r), what)
        # a failure in a gated pass of the same workload still counts
        r["failures"] = [{"what": "status/S/nfs/trial1", "kind": "correctness", "detail": "x"}]
        self.assertIn("NOT MET (correctness failure)", verdict(r))

    def test_decision_inputs_ignore_informational_failures(self):
        r = res({"S": mode(GOOD, FAST), "C": mode(GOOD, FAST)})
        r["workloads"]["scan"] = r["workloads"]["status"]
        r["workloads"]["build"] = r["workloads"]["status"]
        r["failures"] = [{"what": "info/status/S/nfs/info-cold", "kind": "info", "detail": "x"}]
        text = v1.summarize(r)
        self.assertIn("all three met in both modes: yes", text)
        self.assertIn("gated failures: 0", text)
        self.assertIn("informational failures: 1", text)

    def test_a_rehearsal_has_a_banner_and_no_verdicts(self):
        r = res({"S": mode(GOOD, FAST), "C": mode(GOOD, FAST)})
        r["rehearsal"] = True
        text = v1.summarize(r)
        self.assertTrue(text.startswith("# REHEARSAL: no NFS mount was used"), text[:120])
        self.assertNotIn("## Result per target", text)
        self.assertNotIn("**MET**", text)
        self.assertNotIn("Decision-rule inputs", text)

    def test_scan_uses_the_250_ms_floor(self):
        # plain 0.1 s: limit is max(0.15, 0.35) = 0.35 s. 0.34 s is met although it is 3.4x.
        plain = [0.1, 0.1, 0.1]
        r = res({"S": mode(plain, [0.34] * 3), "C": mode(plain, [0.34] * 3)}, work="scan")
        self.assertIn("**MET**", verdict(r, "scan"))
        r = res({"S": mode(plain, [0.36] * 3), "C": mode(plain, [0.34] * 3)}, work="scan")
        self.assertIn("**NOT MET**", verdict(r, "scan"))
        # the same times for status have no floor
        r = res({"S": mode(plain, [0.34] * 3), "C": mode(plain, [0.34] * 3)})
        self.assertIn("**NOT MET**", verdict(r))

    def test_scan_floor_does_not_apply_when_the_ratio_is_larger(self):
        # plain 10 s: 1.5x = 15 s beats plain + 0.25 s
        plain = [10.0] * 3
        r = res({"S": mode(plain, [14.9] * 3), "C": mode(plain, [14.9] * 3)}, work="scan")
        self.assertIn("**MET**", verdict(r, "scan"))
        r = res({"S": mode(plain, [15.1] * 3), "C": mode(plain, [14.9] * 3)}, work="scan")
        self.assertIn("**NOT MET**", verdict(r, "scan"))

    def test_dry_run_has_no_verdict(self):
        r = res({"S": mode(GOOD, []), "C": mode(GOOD, [])})
        self.assertEqual(verdict(r), "")


if __name__ == "__main__":
    unittest.main()
