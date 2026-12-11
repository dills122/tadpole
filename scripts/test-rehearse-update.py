#!/usr/bin/env python3
"""Cheap, dependency-free tests of the update rehearsal's safety and verdicts."""
import importlib.util
import json
import contextlib
import io
from pathlib import Path
import subprocess
import tempfile
import unittest
import sys
sys.dont_write_bytecode = True

SPEC = importlib.util.spec_from_file_location("update", Path(__file__).with_name("lib-update-rehearsal.py"))
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


class HarnessTests(unittest.TestCase):
    def test_patch_removes_every_dangerous_absolute_command_without_resizing(self):
        original = b"prefix/bin/launchctl\0suffix/usr/bin/osascript\0end"
        patched = MODULE.patch_commands(original)
        self.assertEqual(len(original), len(patched))
        self.assertNotIn(b"/bin/launchctl", patched)
        self.assertNotIn(b"/usr/bin/osascript", patched)
        self.assertIn(b"./launchctl___", patched)
        self.assertIn(b"./osascript_______", patched)

    def test_patch_fails_closed_when_upstream_changes_command_seam(self):
        with self.assertRaisesRegex(ValueError, "launchctl"):
            MODULE.patch_commands(b"not the real helper")

    def test_home_guard_rejects_symlink_escape_and_unmarked_root(self):
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            root = Path(tmp) / "scratch"
            root.mkdir()
            home = root / "home"
            home.mkdir()
            with self.assertRaises(ValueError):
                MODULE.clean_env(root, home)
            (root / ".tadpole-scratch").touch()
            env = MODULE.clean_env(root, home)
            self.assertEqual(env["HOME"], str(home.resolve()))
            self.assertNotIn("GH_TOKEN", env)
            (root / "escape").symlink_to(Path(tmp))
            with self.assertRaises(ValueError):
                MODULE.clean_env(root, root / "escape")

    def test_failures_survive_later_passes_and_are_machine_readable(self):
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            report = MODULE.Report(Path(tmp) / "summary.json", "abc123")
            with contextlib.redirect_stdout(io.StringIO()):
                report.record("refusal", "PASS", "unchanged")
                report.record("slow-stop", "FAIL", "still answers")
                report.record("GUI", "SKIP", "requires a session")
                self.assertEqual(report.finish(), 1)
            result = json.loads(report.path.read_text())
            self.assertEqual(result["counts"], {"PASS": 1, "FAIL": 1, "SKIP": 1})
            self.assertEqual(result["source_ref"], "abc123")

    def test_command_timeout_kills_and_reaps_its_process(self):
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            root = Path(tmp)
            (root / ".tadpole-scratch").touch()
            home = root / "h"
            home.mkdir()
            with self.assertRaises(subprocess.TimeoutExpired):
                MODULE.run([sys.executable, "-c", "import os,time,pathlib; pathlib.Path('pid').write_text(str(os.getpid())); time.sleep(60)"], env=MODULE.clean_env(root, home), cwd=home, timeout=1)
            pid = int((home / "pid").read_text())
            import os
            with self.assertRaises(ProcessLookupError):
                os.kill(pid, 0)

    def test_fake_host_refuses_unmarked_home(self):
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            result = subprocess.run([sys.executable, str(Path(__file__).with_name("lib-fake-update-host.py")), "bootstrap", "gui/1", "/Applications/nope"], env={"HOME": tmp, "PATH": "/usr/bin:/bin"}, cwd=tmp, capture_output=True, timeout=5)
            self.assertEqual(result.returncode, 92)
            self.assertEqual(list(Path(tmp).iterdir()), [])

    def test_version_parser_reads_version_not_product_suffix(self):
        self.assertEqual(MODULE.program_version(b"tadpole 0.0.1-rehearsal (Tadpole)\n"), "0.0.1-rehearsal")
        with self.assertRaises(ValueError):
            MODULE.program_version(b"not a version")

    def test_fixture_rejects_fallback_or_an_unrelated_managed_worktree(self):
        path = Path("/scratch/worktree")
        for rows in ([], [{"path": str(path), "coverage": {"state": "unmanaged"}}], [{"path": "/scratch/other", "coverage": {"state": "managed"}}]):
            with self.assertRaisesRegex(AssertionError, "managed"):
                MODULE.require_managed(rows, path)
        MODULE.require_managed([{"path": str(path), "coverage": {"state": "managed"}}], path)

    def test_feed_checks_enclosure_bytes_build_and_loopback(self):
        feed = b'''<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel><item><sparkle:version>1002</sparkle:version><enclosure url="http://127.0.0.1:1234/new.zip" length="3" sparkle:edSignature="signed"/></item></channel></rss>'''
        self.assertEqual(MODULE.feed_item(feed, 1001, b"new")["build"], 1002)
        for bad in (feed.replace(b"1002", b"1001"), feed.replace(b'length="3"', b'length="4"'), feed.replace(b"127.0.0.1", b"example.com"), feed.replace(b'sparkle:edSignature="signed"', b"")):
            with self.assertRaises(ValueError):
                MODULE.feed_item(bad, 1001, b"new")

    def test_checked_command_does_not_treat_noop_as_a_valid_install(self):
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            root = Path(tmp)
            (root / ".tadpole-scratch").touch()
            home = root / "home"
            home.mkdir()
            fixture = MODULE.Fixture(root, home, root / "OLD.app", root / "NEW.app")
            with self.assertRaises((AssertionError, FileNotFoundError)):
                fixture.verify_programs(root / "NEW.app")

    def test_empty_arguments_reach_python_under_macos_bash_32(self):
        import os
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            root = Path(tmp)
            fake = root / "python3"
            fake.write_text("#!/bin/sh\ntouch '" + str(root / "python-reached") + "'\nexit 2\n")
            fake.chmod(0o700)
            env = dict(os.environ, PATH=str(root) + ":" + os.environ["PATH"])
            result = subprocess.run(["/bin/bash", str(Path(__file__).with_name("rehearse-update.sh")), "--scratch-root", str(root)], env=env, capture_output=True, text=True, timeout=10)
            self.assertTrue((root / "python-reached").is_file(), result.stderr)
            self.assertEqual(result.returncode, 2)
            self.assertNotIn("unbound variable", result.stderr)
            self.assertEqual(sorted(p.name for p in root.iterdir()), ["python-reached", "python3"])

    def test_temp_guard_never_calls_a_git_from_the_callers_path(self):
        import os
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            root = Path(tmp)
            fake = root / "git"
            fake.write_text("#!/bin/sh\ntouch '" + str(root / "contacted-caller-git") + "'\nexit 0\n")
            fake.chmod(0o700)
            env = dict(os.environ, PATH=str(root) + ":" + os.environ["PATH"])
            result = subprocess.run([str(Path(__file__).with_name("rehearse-update.sh")), "--scenario", "not-a-scenario"], env=env, capture_output=True, text=True, timeout=10)
            self.assertFalse((root / "contacted-caller-git").exists())
            self.assertEqual(result.returncode, 2)
            self.assertIn("invalid choice", result.stderr)

    def test_invalid_scenario_is_refused_before_build_and_scratch_is_removed(self):
        result = subprocess.run([str(Path(__file__).with_name("rehearse-update.sh")), "--scenario", "not-a-scenario"], capture_output=True, text=True, timeout=10)
        self.assertEqual(result.returncode, 2)
        self.assertIn("invalid choice", result.stderr)
        scratch = Path(next(line.split(": ", 1)[1] for line in result.stdout.splitlines() if line.startswith("Scratch: ")))
        self.assertFalse(scratch.exists())

    def test_same_versions_fail_without_setup_and_cleanup_survives_spaces(self):
        with tempfile.TemporaryDirectory(prefix="u space-", dir="/tmp") as tmp:
            root = Path(tmp)
            binary = root / "bin"
            binary.mkdir()
            cli = binary / "tadpole"
            cli.write_text("#!/bin/sh\nprintf 'tadpole 1.0.0 (Tadpole)\\n'\n")
            cli.chmod(0o700)
            summary = root / "summary.json"
            result = subprocess.run([str(Path(__file__).with_name("rehearse-update.sh")), "--old-bin-dir", str(binary), "--new-bin-dir", str(binary), "--scratch-root", str(root), "--json", str(summary)], capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            self.assertIn("different versions", result.stdout)
            self.assertEqual(json.loads(summary.read_text())["counts"]["FAIL"], 1)
            self.assertEqual(sorted(p.name for p in root.iterdir()), ["bin", "summary.json"])

    def test_entrypoint_rejects_scratch_root_in_repository_before_build(self):
        result = subprocess.run([str(Path(__file__).with_name("rehearse-update.sh")), "--scratch-root", str(Path(__file__).resolve().parent.parent)], capture_output=True, text=True, timeout=10)
        self.assertEqual(result.returncode, 2)
        self.assertIn("inside a Git work tree", result.stderr)


if __name__ == "__main__":
    unittest.main()
