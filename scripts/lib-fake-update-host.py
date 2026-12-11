#!/usr/bin/env python3
"""Scratch executable seam for launchctl/osascript/pgrep. Never calls real tools.

Every PID comes from a daemon this fake started and recorded, never from input.
A helper with absolute commands patched to these relative names must run in HOME.
"""
import json
import os
from pathlib import Path
import plistlib
import signal
import subprocess
import sys
import time


def main():
    home = Path(os.environ["HOME"]).resolve()
    if Path.cwd().resolve() != home or not (home / ".update-home").is_file():
        return 92
    def checkpoint(point):
        setting = home / "host-fault"
        if setting.exists() and setting.read_text().strip() == point:
            (home / "fault-hit").touch()
            os.kill(os.getppid(), signal.SIGKILL)
            sys.exit(0)

    args = sys.argv[1:]
    name = Path(sys.argv[0]).name
    if name.startswith("pgrep"):
        # Only this fixture's CLI app-running probe is simulated, no actual UI.
        if (home / "busy").exists():
            print(os.getpid())
            return 0
        return 1
    if name.startswith("osascript"):
        if (home / "busy").exists():
            print("WorkGuard busy (fake quit refusal)", file=sys.stderr)
            return 1
        return 0
    if not name.startswith("launchctl") or not args:
        return 93
    with (home / "host-calls.jsonl").open("a") as log:
        log.write(json.dumps(args) + "\n")
    state = home / "fake-job.json"
    job = json.loads(state.read_text()) if state.exists() else None
    mode = (home / "stop-mode").read_text().strip() if (home / "stop-mode").exists() else "normal"
    if args[0] == "print":
        if job:
            print(f"pid = {job['pid']}")
            return 0
        return 1
    if args[0] == "bootout":
        checkpoint("bootout-before")
        if not job:
            return 1
        state.unlink()
        if mode == "answering":
            return 0
        if mode in ("slow", "hold"):
            # A child waits for the injected delay, then stops only our recorded PID.
            child = subprocess.Popen([sys.executable, __file__, "delayed-stop", str(job["pid"])], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
            with (home / "children").open("a") as ledger:
                ledger.write(f"{child.pid}\n")
            if mode == "hold":
                (home / "held").touch()
                for _ in range(1800):
                    if (home / "release").exists():
                        break
                    time.sleep(0.05)
                else:
                    return 94
            return 0
        os.kill(job["pid"], signal.SIGTERM)
        # Normal fake launchd waits; slow mode above intentionally doesn't.
        for _ in range(200):
            try:
                import socket
                with socket.socket(socket.AF_UNIX) as sock:
                    sock.connect(job["socket"])
            except OSError:
                checkpoint("bootout-after")
                return 0
            time.sleep(0.01)
        return 95
    if args[0] == "bootstrap":
        checkpoint("bootstrap-before")
        plist = Path(args[-1]).resolve()
        plist.relative_to(home)
        data = plistlib.loads(plist.read_bytes())
        command = data["ProgramArguments"]
        for arg in (command[0], command[2], command[4]):
            Path(arg).resolve().relative_to(home)
        socket_path = Path(command[2])
        # launchd starts after bootout; remove only a known dead socket.
        if socket_path.exists():
            import socket
            try:
                with socket.socket(socket.AF_UNIX) as sock:
                    sock.connect(str(socket_path))
                return 96
            except OSError:
                socket_path.unlink()
        env = {k: v for k, v in os.environ.items() if not k.startswith(("REHEARSE_", "DYLD_"))}
        with (home / "daemon.log").open("ab") as log:
            child = subprocess.Popen([*command, "--reconcile-secs", "1", "--spool-ms", "20"], env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
        with (home / "children").open("a") as ledger:
            ledger.write(f"{child.pid}\n")
        state.write_text(json.dumps({"pid": child.pid, "socket": str(socket_path)}))
        checkpoint("bootstrap-after")
        return 0
    if args[0] == "kickstart":
        return 0 if job else 1
    return 97


if __name__ == "__main__":
    # Internal worker: the caller supplies only a PID it just read from our state.
    if len(sys.argv) == 3 and sys.argv[1] == "delayed-stop":
        home = Path(os.environ["HOME"]).resolve()
        if Path.cwd().resolve() != home or not (home / ".update-home").is_file():
            sys.exit(92)
        pid = int(sys.argv[2])
        if str(pid) not in (home / "children").read_text().splitlines():
            sys.exit(98)
        time.sleep(0.6)
        try:
            os.kill(pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        sys.exit(0)
    sys.exit(main())
