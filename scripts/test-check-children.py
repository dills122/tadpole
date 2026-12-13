"""Regression tests for the test runner's descendant check."""
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import unittest

GUARD = Path(__file__).with_name("check-children.py")


class TestChildren(unittest.TestCase):
    def run_checked(self, *args):
        return subprocess.run([sys.executable, str(GUARD), *args], capture_output=True,
                              text=True, timeout=15)

    def test_clean_and_failed_status(self):
        self.assertEqual(self.run_checked("/usr/bin/true").returncode, 0)
        self.assertEqual(self.run_checked("/bin/sh", "-c", "exit 7").returncode, 7)

    def test_timeout_stops_the_whole_job(self):
        with tempfile.TemporaryDirectory() as tmp:
            record = Path(tmp) / "pid"
            result = self.run_checked("--timeout", "2", "/bin/sh", "-c",
                                      'sleep 30 & echo $! > "$1"; wait', "_", str(record))
            self.assertEqual(result.returncode, 124, result.stderr)
            with self.assertRaises(ProcessLookupError):
                os.kill(int(record.read_text()), 0)

    def test_orphan_in_another_process_group(self):
        with tempfile.TemporaryDirectory() as tmp:
            record = Path(tmp) / "child"
            outside = subprocess.Popen(["/bin/sleep", "30"])
            try:
                # The child changes groups and loses its parent. No pipe back to the runner.
                result = self.run_checked(sys.executable, "-c", """
import os, sys
pid = os.fork()
if pid == 0:
    os.setpgid(0, 0)
    os.close(1)
    os.close(2)
    os.execl('/bin/sleep', 'sleep', '30')
with open(sys.argv[1], 'w') as record:
    print(os.getsid(0), pid, file=record)
""", str(record))
                sid, pid = map(int, record.read_text().split())
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(str(pid), result.stderr)
                self.assertIsNone(outside.poll())
                with self.assertRaises(ProcessLookupError):
                    os.kill(pid, 0)
            finally:
                outside.kill()
                outside.wait()
                if record.exists():
                    sid, pid = map(int, record.read_text().split())
                    try:
                        if os.getsid(pid) == sid:
                            os.kill(pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass


if __name__ == "__main__":
    unittest.main()
