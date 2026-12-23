#!/bin/sh
# Exercise the real wrapper with disposable locks and pipe handshakes, never a build.
set -eu
here=$(CDPATH='' cd -P "$(dirname "$0")" && pwd)
exec python3 -I - "$here/heavy.sh" <<'PY'
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile

heavy = sys.argv[1]


def run(*args):
    return subprocess.run([heavy, *args], capture_output=True, text=True, timeout=10)


def start(*args):
    job = subprocess.Popen([heavy, *args], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                           stderr=subprocess.STDOUT, text=True)
    jobs.append(job)
    return job


def timeout(*_):
    raise TimeoutError("heavy.sh self-test stalled")


with tempfile.TemporaryDirectory(prefix="heavy test ") as tmp:
    locks = Path(tmp) / "locks"
    os.environ.update(HOME=tmp, TADPOLE_HEAVY_DIR=str(locks))
    for key in ("TADPOLE_HEAVY_SLOTS", "CARGO_BUILD_JOBS", "RUST_TEST_THREADS"):
        os.environ.pop(key, None)
    assert run().returncode == 2
    assert run("sh", "-c", "exit 7").returncode == 7
    assert run("sh", "-c", "exit 75").returncode == 75
    threads = ["sh", "-c", 'printf %s "$RUST_TEST_THREADS"']
    half = max(1, os.cpu_count() // 2)
    assert run(*threads).stdout == str(half)
    os.environ["RUST_TEST_THREADS"] = "3"
    assert run(*threads).stdout == "3"
    del os.environ["RUST_TEST_THREADS"]
    assert run("printf", "<%s>", "a *", "").stdout == "<a *><>"
    assert locks.stat().st_mode & 0o777 == 0o700
    locks.chmod(0o755)
    assert run("true").returncode == 2
    locks.chmod(0o700)
    os.environ["TADPOLE_HEAVY_SLOTS"] = "0"
    assert run("true").returncode == 2
    del os.environ["TADPOLE_HEAVY_SLOTS"]

    jobs = []
    signal.signal(signal.SIGALRM, timeout)
    signal.alarm(30)  # Deadlock guard only. Readiness comes from the children.
    try:
        hold = ["sh", "-c", 'echo "ready $CARGO_BUILD_JOBS"; read -r line']
        first, second = start(*hold), start(*hold)
        for job in (first, second):
            assert job.stdout.readline() == "ready 2\n"
        third = start("echo", "admitted")
        assert "waiting" in third.stdout.readline()
        first.stdin.write("release\n")
        first.stdin.flush()
        assert first.wait() == 0
        assert third.stdout.readline() == "admitted\n" and third.wait() == 0
        second.stdin.write("release\n")
        second.stdin.flush()
        assert second.wait() == 0

        os.environ.update(TADPOLE_HEAVY_SLOTS="1", CARGO_BUILD_JOBS="1")
        # Only the grandchild responds to the signal. The parent reaps it,
        # so a parent-only kill or a leftover process group fails this test.
        group = """
import os, signal, subprocess
child = subprocess.Popen(["sleep", "60"])
signal.signal(signal.SIGINT, signal.SIG_IGN)
signal.signal(signal.SIGTERM, signal.SIG_IGN)
print(os.getpid(), child.pid, os.environ["CARGO_BUILD_JOBS"], flush=True)
child.wait()
"""
        for sig in (signal.SIGINT, signal.SIGTERM):
            parent = start(sys.executable, "-I", "-c", group)
            leader, child, count = map(int, parent.stdout.readline().split())
            assert count == 1 and os.getpgid(child) == leader
            queued = start("echo", "must not run")
            assert "waiting" in queued.stdout.readline()
            queued.terminate()
            assert queued.wait() == 143 and not queued.stdout.read()
            parent.send_signal(sig)
            assert parent.wait() == 128 + sig
            try:
                os.killpg(leader, 0)
            except ProcessLookupError:
                pass
            else:
                raise AssertionError(f"process group {leader} survived {sig}")
        assert run("true").returncode == 0
    finally:
        signal.alarm(0)
        for job in jobs:
            if job.poll() is None:
                job.terminate()
                job.wait(timeout=5)
print("ok   heavy.sh slots, exit codes and group cleanup")
PY
