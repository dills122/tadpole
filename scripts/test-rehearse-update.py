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

_FAKE_SPEC = importlib.util.spec_from_file_location("fake_host", Path(__file__).with_name("lib-fake-update-host.py"))
FAKE = importlib.util.module_from_spec(_FAKE_SPEC)
_FAKE_SPEC.loader.exec_module(FAKE)


class HarnessTests(unittest.TestCase):
    def test_fake_host_leaves_dead_socket_for_the_daemon(self):
        import socket
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            path = Path(tmp) / "dead.sock"
            with socket.socket(socket.AF_UNIX) as sock:
                sock.bind(str(path))
            inode = path.stat().st_ino
            self.assertFalse(FAKE.socket_is_live(path))
            self.assertEqual(path.stat().st_ino, inode)

    def test_bootstrap_preserves_stale_socket_until_daemon_exec(self):
        import os
        import socket
        import plistlib
        from unittest import mock
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            home = Path(tmp).resolve()
            (home / ".update-home").touch()
            (home / "fake-label").write_text(MODULE.SAFETY.FAKE_LABEL)
            path = home / "dead.sock"
            with socket.socket(socket.AF_UNIX) as sock:
                sock.bind(str(path))
            before = [path.stat().st_dev, path.stat().st_ino]
            plist = home / "agent.plist"
            plist.write_bytes(plistlib.dumps({"Label": MODULE.SAFETY.FAKE_LABEL, "ProgramArguments": [str(home / "tadpoled"), "--socket", str(path), "--db", str(home / "registry.db")]}))
            with mock.patch.dict(os.environ, {"HOME": str(home)}, clear=True), mock.patch.object(FAKE.Path, "cwd", return_value=home), mock.patch.object(FAKE.sys, "argv", ["launchctl", "bootstrap", "gui/501", str(plist)]), mock.patch.object(FAKE.subprocess, "Popen", return_value=mock.Mock(pid=123)):
                self.assertEqual(FAKE.main(), 0)
            self.assertEqual([path.stat().st_dev, path.stat().st_ino], before)
            recorded = tuple(json.loads((home / "bootstrap-dead-socket.json").read_text()))
            self.assertEqual(recorded, tuple(before))
            with self.assertRaisesRegex(AssertionError, "independently"):
                MODULE.verify_stale_replacement(tuple(before), recorded, (before[0], before[1] + 1))

    def test_fake_host_never_signals_an_unrelated_recorded_pid(self):
        import os
        child = subprocess.Popen(["/bin/sleep", "60"])
        try:
            with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
                self.assertFalse(FAKE.signal_owned(Path(tmp), child.pid))
                self.assertIsNone(child.poll())
        finally:
            child.kill()
            child.wait(timeout=5)

    def test_fault_paths_are_exact_and_injection_is_not_inherited(self):
        import os
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            root = Path(tmp).resolve()
            (root / ".tadpole-scratch").touch()
            home = root / "h"
            home.mkdir()
            env = MODULE.clean_env(root, home)
            source = root / "probe.c"
            source.write_text('#include <stdio.h>\n#include <stdlib.h>\nint main(int c,char **v) { if(getenv("DYLD_INSERT_LIBRARIES")) return 8; if(c==1) return system("/usr/bin/env"); if(c!=3) return 2; return rename(v[1],v[2]) ? 3 : 0; }\n')
            MODULE.run(["/usr/bin/clang", "-Wall", "-Wextra", "-Werror", source, "-o", root / "probe"], env=env, cwd=root)
            MODULE.run(["/usr/bin/clang", "-dynamiclib", "-Wall", "-Wextra", "-Werror", Path(__file__).with_name("lib-update-fault.c"), "-o", root / "fault.dylib"], env=env, cwd=root)
            target = home / "tadpole"
            fault = dict(env, DYLD_INSERT_LIBRARIES=str(root / "fault.dylib"), REHEARSE_MATCH=str(target), REHEARSE_FAULT="enospc", REHEARSE_HIT=str(home / "hit"))
            inherited = MODULE.run([root / "probe"], env=fault, cwd=root)
            self.assertNotIn(b"DYLD_INSERT_LIBRARIES=", inherited.stdout)
            src = home / "source"
            src.write_text("good")
            result = MODULE.run([root / "probe", src, home / "tadpoled"], env=fault, cwd=root, check=False)
            self.assertEqual(result.returncode, 0)
            self.assertFalse((home / "hit").exists())
            src.write_text("good")
            result = MODULE.run([root / "probe", src, target], env=fault, cwd=root, check=False)
            self.assertEqual(result.returncode, 3)
            self.assertEqual((home / "hit").read_text().strip(), str(target))
            self.assertFalse(target.exists())

    def test_offline_cache_copies_only_verified_public_archives(self):
        import hashlib
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            root = Path(tmp)
            cache = root / "original"
            index = cache / "registry/index/index.crates.io-test"
            (index / ".cache/de/mo").mkdir(parents=True)
            (index / "config.json").write_text(json.dumps({"dl": "https://static.crates.io/crates"}))
            (index / ".cache/de/mo/demo").write_bytes(b"index")
            archive = cache / "registry/cache/index.crates.io-test/demo-1.0.0.crate"
            archive.parent.mkdir(parents=True)
            archive.write_bytes(b"public archive")
            (cache / "credentials.toml").write_text("MUST NOT COPY")
            lock = root / "Cargo.lock"
            lock.write_text('[[package]]\nname = "demo"\nversion = "1.0.0"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "' + hashlib.sha256(archive.read_bytes()).hexdigest() + '"\n')
            destination = MODULE.SAFETY.copy_offline_registry(root, lock, cache)
            self.assertFalse((destination / "credentials.toml").exists())
            self.assertEqual((destination / "registry/cache/index.crates.io-test/demo-1.0.0.crate").read_bytes(), b"public archive")

    def test_signing_commands_fail_closed_without_explicit_key_and_never_generate_keys(self):
        for argv in (["/scratch/sign_update", "archive.zip"], ["/usr/bin/sandbox-exec", "-f", "policy", "/usr/bin/env", "X=1", "/scratch/generate_appcast", "feed"], ["/scratch/generate_keys"], ["/scratch/sign_update", "--ed-key-file", "-", "-s", "forbidden"]):
            with self.assertRaises(ValueError):
                MODULE.SAFETY.audit_command(argv)
        MODULE.SAFETY.audit_command(["/scratch/sign_update", "archive.zip", "--ed-key-file", "-"])

    def test_canary_detects_cache_keychain_binary_and_service_changes_without_real_host(self):
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            home = Path(tmp)
            state = ["running", 123]
            canary = MODULE.SAFETY.OwnerCanary(home, lambda: tuple(state))
            canary.check("unchanged")
            cache = home / "Library/Caches/Sparkle_generate_appcast"
            cache.mkdir(parents=True)
            (cache / "unexpected").touch()
            with self.assertRaises(MODULE.SAFETY.CanaryChanged):
                canary.check("cache mutation")
            canary = MODULE.SAFETY.OwnerCanary(home, lambda: tuple(state))
            keychain = home / "Library/Keychains/login.keychain-db"
            keychain.parent.mkdir(parents=True)
            keychain.touch()
            canary.check("keychain mutation")
            self.assertTrue(canary.summary()["informational"]["login_keychains_changed"])
            canary = MODULE.SAFETY.OwnerCanary(home, lambda: tuple(state))
            binary = home / ".tadpole/bin/tadpole"
            binary.parent.mkdir(parents=True)
            binary.write_bytes(b"changed")
            with self.assertRaises(MODULE.SAFETY.CanaryChanged):
                canary.check("binary mutation")
            canary = MODULE.SAFETY.OwnerCanary(home, lambda: tuple(state))
            state[1] = 124
            with self.assertRaises(MODULE.SAFETY.CanaryChanged):
                canary.check("service mutation")

    def test_missing_root_never_starts_an_unsandboxed_command(self):
        from unittest import mock
        with mock.patch.object(MODULE.SAFETY.subprocess, "Popen") as popen:
            with self.assertRaisesRegex(ValueError, "REHEARSE_ROOT"):
                MODULE.SAFETY.confined_popen(["/usr/bin/true"], env={}, cwd="/tmp")
            popen.assert_not_called()

    def test_nested_app_and_shell_profile_changes_abort_but_state_is_observed(self):
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            home = Path(tmp)
            app = home / "Applications/Tadpole.app"
            binary = app / "Contents/MacOS/app"
            binary.parent.mkdir(parents=True)
            binary.write_text("old")
            canary = MODULE.SAFETY.OwnerCanary(home, lambda: ("running", 123), app_path=app)
            binary.write_text("new")
            with self.assertRaises(MODULE.SAFETY.CanaryChanged):
                canary.check("nested replacement")
            canary = MODULE.SAFETY.OwnerCanary(home, lambda: ("running", 123), app_path=app)
            state = home / "Library/Application Support/Tadpole/state.db"
            state.parent.mkdir(parents=True)
            state.write_text("fake live state")
            canary.check("live state metadata")
            self.assertTrue(canary.summary()["informational"]["state_changed"])
            (home / ".zprofile").write_text("changed")
            with self.assertRaises(MODULE.SAFETY.CanaryChanged):
                canary.check("profile replacement")

    def test_owner_state_socket_is_denied_but_scratch_socket_works(self):
        import socket
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            root = Path(tmp).resolve()
            home = root / "owner"
            state = home / "Library/Application Support/Tadpole"
            state.mkdir(parents=True)
            policy = root / "deny.sb"
            # Isolate the network rule: file-data denial must not be the reason
            # the connection test refuses the fake owner's socket.
            rules = MODULE.SAFETY.keychain_denials(home)
            rules = "\n".join(line for line in rules.splitlines() if not line.startswith("(deny file-read-data"))
            policy.write_text('(version 1)\n(allow default)\n' + rules + "\n")
            for path, blocked in ((state / "tadpole.sock", True), (root / "scratch.sock", False)):
                with socket.socket(socket.AF_UNIX) as server:
                    server.bind(str(path)); server.listen()
                    result = subprocess.run(["/usr/bin/sandbox-exec", "-f", str(policy), sys.executable, "-I", "-B", "-c", "import socket,sys; s=socket.socket(socket.AF_UNIX); s.connect(sys.argv[1])", str(path)], capture_output=True, timeout=5)
                    self.assertEqual(result.returncode != 0, blocked, result.stderr)

    def test_failed_step_is_selected_by_id_not_position(self):
        step = {"id": "binaries", "status": "failed", "detail": "checksum mismatch"}
        result = subprocess.CompletedProcess([], 1, json.dumps({"steps": [step, {"id": "preflight", "status": "ok"}]}).encode())
        self.assertEqual(MODULE.assert_failed_step(result, "binaries"), step)

    def test_interruption_and_exit_canary_errors_always_finish_json(self):
        from unittest import mock
        for stage in ("source-interrupt", "bundle-interrupt", "exit-interrupt", "exit-canary"):
            with self.subTest(stage=stage), tempfile.TemporaryDirectory(dir="/tmp") as tmp:
                root = Path(tmp).resolve()
                (root / ".tadpole-scratch").touch()
                summary = root / "summary.json"
                argv = ["driver", "--root", str(root), "--repo", str(Path(__file__).resolve().parent.parent), "--sparkle-bin", str(root / "missing"), "--old-bin-dir", str(root / "old"), "--new-bin-dir", str(root / "new"), "--json", str(summary)]
                canary = mock.Mock(checks=0)
                canary.summary.return_value = {"unchanged": True}
                if stage == "exit-canary": canary.check.side_effect = OSError("canary unavailable")
                if stage == "exit-interrupt": canary.check.side_effect = KeyboardInterrupt()
                runs = KeyboardInterrupt() if stage == "source-interrupt" else [subprocess.CompletedProcess([], 0, b"abc"), subprocess.CompletedProcess([], 0, b"tadpole 0.0.1 (Tadpole)"), subprocess.CompletedProcess([], 0, b"tadpole 0.0.2 (Tadpole)")]
                error = ValueError("fixture prerequisite") if stage in ("exit-canary", "exit-interrupt") else KeyboardInterrupt()
                with mock.patch.object(MODULE.sys, "argv", argv), mock.patch.object(MODULE, "run", side_effect=runs), mock.patch.object(MODULE.SAFETY, "OwnerCanary", return_value=canary), mock.patch.object(MODULE, "throwaway_key", return_value=(b"fake", "public")), mock.patch.object(MODULE, "make_bundle", side_effect=error), contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                    try:
                        code = MODULE.main()
                    except KeyboardInterrupt:
                        self.fail("interruption escaped without final JSON")
                report = json.loads(summary.read_text())
                self.assertEqual(code, report["exit_code"])
                self.assertEqual(code, 2 if stage == "exit-canary" else 130)
                expected = "owner-canary" if stage == "exit-canary" else "interrupted"
                self.assertTrue(any(row["scenario"] == expected and row["status"] == "FAIL" for row in report["scenarios"]))

    def test_keychain_metadata_is_informational_but_real_app_metadata_aborts(self):
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            home = Path(tmp)
            app = home / "Applications/Tadpole.app"
            canary = MODULE.SAFETY.OwnerCanary(home, lambda: ("running", 123), app_path=app)
            keychain = home / "Library/Keychains/login.keychain-db"
            keychain.parent.mkdir(parents=True)
            keychain.write_text("fake metadata control")
            canary.check("outside keychain writer")
            self.assertTrue(canary.summary()["informational"]["login_keychains_changed"])
            app.mkdir(parents=True)
            with self.assertRaises(MODULE.SAFETY.CanaryChanged):
                canary.check("real app changed")

    def test_keychain_policy_prevents_read_write_and_security_exec_with_fake_paths(self):
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            root = Path(tmp).resolve()
            home = root / "account"
            keychain = home / "Library/Keychains/login.keychain-db"
            keychain.parent.mkdir(parents=True)
            keychain.write_text("fake keychain; no real keychain is opened")
            security = root / "security"
            security.write_text("#!/bin/sh\ntouch '" + str(root / "executed") + "'\n")
            security.chmod(0o700)
            policy = root / "deny.sb"
            policy.write_text('(version 1)\n(allow default)\n' + MODULE.SAFETY.keychain_denials(home, security_program=security))
            for command in (["/bin/cat", str(keychain)], ["/usr/bin/touch", str(keychain)], [str(security)]):
                result = subprocess.run(["/usr/bin/sandbox-exec", "-f", str(policy), *command], capture_output=True, timeout=5)
                self.assertNotEqual(result.returncode, 0)
            self.assertFalse((root / "executed").exists())
            self.assertEqual(keychain.read_text(), "fake keychain; no real keychain is opened")

    def test_checksum_requires_the_binaries_failed_step(self):
        bad = subprocess.CompletedProcess([], 1, json.dumps({"steps": [{"id": "upgrade-prep", "status": "failed"}]}).encode())
        with self.assertRaises(AssertionError):
            MODULE.assert_failed_step(bad, "binaries")
        good = subprocess.CompletedProcess([], 1, json.dumps({"steps": [{"id": "binaries", "status": "failed"}]}).encode())
        MODULE.assert_failed_step(good, "binaries")

    def test_subset_is_recorded_in_json(self):
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            report = MODULE.Report(Path(tmp) / "summary.json", "ref", selected=["slow-stop"])
            report.finish()
            result = json.loads(report.path.read_text())
            self.assertEqual(result["selected_scenarios"], ["slow-stop"])

    def test_bad_source_ref_exits_two_with_json(self):
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            summary = Path(tmp) / "summary.json"
            result = subprocess.run([str(Path(__file__).with_name("rehearse-update.sh")), "--source-ref", "missing-rehearsal-ref", "--json", str(summary)], capture_output=True, timeout=10)
            self.assertEqual(result.returncode, 2)
            self.assertEqual(json.loads(summary.read_text())["exit_code"], 2)

    def test_patch_removes_every_dangerous_absolute_command_without_resizing(self):
        original = b"prefix/bin/launchctl\0suffix/usr/bin/osascript\0io.github.dills122.tadpole.service\0end"
        patched = MODULE.patch_commands(original)
        self.assertEqual(len(original), len(patched))
        self.assertNotIn(b"/bin/launchctl", patched)
        self.assertNotIn(b"/usr/bin/osascript", patched)
        self.assertNotIn(b"io.github.dills122.tadpole.service", patched)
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

    def test_launcher_ignores_pythonoptimize_and_keeps_safety_assertions(self):
        import os
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            root = Path(tmp)
            result_file = root / "probe.json"
            driver = Path(__file__).with_name("lib-update-rehearsal.py").resolve()
            probe = root / "probe.py"
            probe.write_text("import sys; sys.dont_write_bytecode=True\nimport importlib.util,json,pathlib,subprocess\ns=importlib.util.spec_from_file_location('update'," + repr(str(driver)) + ")\nm=importlib.util.module_from_spec(s);s.loader.exec_module(m)\nr={'optimize':sys.flags.optimize,'no_bytecode':sys.flags.dont_write_bytecode,'managed_refused':False,'step_refused':False}\ntry: m.require_managed([],pathlib.Path('/scratch/worktree'))\nexcept AssertionError: r['managed_refused']=True\ntry: m.assert_failed_step(subprocess.CompletedProcess([],0,b'{\"steps\":[]}'),'binaries')\nexcept AssertionError: r['step_refused']=True\npathlib.Path(" + repr(str(result_file)) + ").write_text(json.dumps(r))\n")
            fake = root / "python3"
            fake.write_text("#!" + sys.executable + "\nimport subprocess,sys\noptions=[]\nfor arg in sys.argv[1:]:\n if arg not in ('-I','-B'): break\n options.append(arg)\nraise SystemExit(subprocess.run([sys.executable,*options," + repr(str(probe)) + "]).returncode)\n")
            fake.chmod(0o700)
            env = dict(os.environ, PATH=str(root) + ":" + os.environ["PATH"], PYTHONOPTIMIZE="1")
            result = subprocess.run(["/bin/bash", str(Path(__file__).with_name("rehearse-update.sh")), "--scratch-root", str(root)], env=env, capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(json.loads(result_file.read_text()), {"optimize": 0, "no_bytecode": 1, "managed_refused": True, "step_refused": True})

    def test_direct_optimized_driver_refuses_before_any_program_runs(self):
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            root = Path(tmp).resolve()
            (root / ".tadpole-scratch").touch()
            summary = root / "summary.json"
            result = subprocess.run([sys.executable, "-I", "-B", "-O", str(Path(__file__).with_name("lib-update-rehearsal.py")), "--root", str(root), "--repo", str(Path(__file__).resolve().parent.parent), "--sparkle-bin", str(root / "missing"), "--source-ref", "nonexistent-optimization-probe", "--json", str(summary)], capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 2)
            report = json.loads(summary.read_text())
            self.assertIn("optimized Python", report["scenarios"][0]["detail"])
            self.assertEqual(report["exit_code"], 2)
            self.assertFalse((root / "t").exists())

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

    def test_hup_reaps_driver_before_removing_scratch(self):
        import os
        import signal
        import time
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            root = Path(tmp)
            fake = root / "python3"
            fake.write_text("#!" + sys.executable + "\nimport pathlib,signal,time\np=pathlib.Path(" + repr(str(root)) + ")\ndef stop(*args):\n (p/'stopped').touch()\n raise SystemExit(0)\nsignal.signal(signal.SIGTERM,stop)\n(p/'ready').touch()\nwhile True: time.sleep(.05)\n")
            fake.chmod(0o700)
            env = dict(os.environ, PATH=str(root) + ":" + os.environ["PATH"])
            child = subprocess.Popen(["/bin/bash", str(Path(__file__).with_name("rehearse-update.sh")), "--scratch-root", str(root)], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
            try:
                for _ in range(100):
                    if (root / "ready").exists():
                        break
                    time.sleep(.05)
                self.assertTrue((root / "ready").exists())
                child.send_signal(signal.SIGHUP)
                output, errors = child.communicate(timeout=10)
                self.assertEqual(child.returncode, 129, errors)
                self.assertTrue((root / "stopped").exists())
                scratch = Path(next(line.split(": ", 1)[1] for line in output.decode().splitlines() if line.startswith("Scratch: ")))
                self.assertFalse(scratch.exists())
            finally:
                if child.poll() is None:
                    try:
                        os.killpg(child.pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    child.communicate(timeout=5)

    def test_command_sandbox_refuses_write_outside_root(self):
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            parent = Path(tmp).resolve()
            root = parent / "root"
            root.mkdir()
            (root / ".tadpole-scratch").touch()
            home = root / "home"
            home.mkdir()
            outside = parent / "forbidden"
            result = MODULE.run(["/usr/bin/touch", outside], env=MODULE.clean_env(root, home), cwd=home, check=False)
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse(outside.exists())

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
            self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
            self.assertIn("different versions", result.stdout)
            self.assertEqual(json.loads(summary.read_text())["counts"]["FAIL"], 1)
            self.assertEqual(sorted(p.name for p in root.iterdir()), ["bin", "summary.json"])

    def test_entrypoint_rejects_scratch_root_in_repository_before_build(self):
        result = subprocess.run([str(Path(__file__).with_name("rehearse-update.sh")), "--scratch-root", str(Path(__file__).resolve().parent.parent)], capture_output=True, text=True, timeout=10)
        self.assertEqual(result.returncode, 2)
        self.assertIn("inside a Git work tree", result.stderr)


if __name__ == "__main__":
    unittest.main()
