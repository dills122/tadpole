"""Run a test command in its own session. Fail and clean up if it leaves children."""
import os
import signal
import subprocess
import sys
import time


def belongs(pid, session):
    try:
        return os.getsid(pid) == session
    except (ProcessLookupError, PermissionError):
        return False


def members(session):
    # A process group can change, and a grandchild can be reparented to launchd.
    # Neither changes the session. Never match by executable or command line.
    rows = subprocess.check_output(["/bin/ps", "-axo", "pid="]).split()
    return [pid for pid in map(int, rows) if belongs(pid, session)]


def cleanup(session):
    leaked = members(session)
    if leaked:
        # A terminating grandchild may still be waiting for launchd to reap it.
        time.sleep(0.2)
        leaked = members(session)
    if not leaked:
        return False
    print("test left child processes running (PIDs):", *leaked, file=sys.stderr)
    deadline = time.monotonic() + 5
    remaining = leaked
    while remaining:
        for pid in remaining:
            try:
                if belongs(pid, session):
                    os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        if time.monotonic() >= deadline:
            print("could not reap test descendants:", *remaining, file=sys.stderr)
            break
        time.sleep(0.02)
        remaining = members(session)
    return True


def interrupted(signum, _frame):
    raise SystemExit(128 + signum)


def run(command, timeout=None):
    child = subprocess.Popen(command, start_new_session=True)
    try:
        status = child.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        print("test command timed out", file=sys.stderr)
        status = 124
    finally:
        if child.poll() is None:
            child.kill()
            child.wait()
        leaked = cleanup(child.pid)
    if status < 0:
        return 128 - status
    return 1 if leaked and status != 124 else status


if __name__ == "__main__":
    for sig in (signal.SIGHUP, signal.SIGINT, signal.SIGTERM):
        signal.signal(sig, interrupted)
    args = sys.argv[1:]
    limit = None
    if args[:1] == ["--timeout"]:
        limit = float(args[1])
        args = args[2:]
    sys.exit(run(args, limit))
