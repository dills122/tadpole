"""One low-priority command per worker build slot, across worktrees."""
import fcntl
import os
import signal
import stat
import subprocess
import sys
import time


def lock_directory():
    path = os.environ.get("TADPOLE_HEAVY_DIR")  # Private scratch for the self-test.
    if path is None:
        root = subprocess.check_output(["/usr/bin/getconf", "DARWIN_USER_TEMP_DIR"],
                                       text=True).rstrip("\n")
        path = os.path.join(root, "tadpole-heavy")
    if not os.path.isabs(path):
        raise OSError("expected an absolute lock directory")
    try:
        os.mkdir(path, 0o700)
    except FileExistsError:
        pass
    directory = os.open(path, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    info = os.fstat(directory)
    if info.st_uid != os.getuid() or stat.S_IMODE(info.st_mode) != 0o700:
        raise OSError(f"expected a private directory owned by you (0700): {path}")
    return directory


def acquire(directory, count):
    # Leave the files in place. Unlinking a locked inode would allow two holders.
    announced = False
    while not interrupted:
        for slot in range(count):
            fd = os.open(f"{slot}.lock", os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW,
                         0o600, dir_fd=directory)
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                return fd
            except BlockingIOError:
                os.close(fd)
        if not announced:
            print("heavy.sh: waiting for a build slot", file=sys.stderr, flush=True)
            announced = True
        time.sleep(1)
    sys.exit(128 + interrupted)


# Record signals even during Popen, before we know the new process group ID.
interrupted = None


def interrupt(signum, _frame):
    global interrupted
    interrupted = signum


def run(command):
    os.nice(10)
    os.environ.setdefault("CARGO_BUILD_JOBS", "2")
    if interrupted:
        return 128 + interrupted
    child = subprocess.Popen(command, start_new_session=True)
    while not interrupted:
        try:
            status = child.wait(timeout=0.25)
            if not interrupted:
                return status if status >= 0 else 128 - status
        except subprocess.TimeoutExpired:
            pass

    # A shell can exit before its children. Give the entire group time to
    # clean up, then stop stragglers (including children ignoring SIGINT).
    try:
        os.killpg(child.pid, interrupted)
        deadline = time.monotonic() + 3
        while time.monotonic() < deadline:
            child.poll()
            os.killpg(child.pid, 0)
            time.sleep(0.05)
        os.killpg(child.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    child.wait()
    return 128 + interrupted


def main():
    slots = os.environ.get("TADPOLE_HEAVY_SLOTS", "2")
    # The swarm charter caps the number of workers at six.
    if len(sys.argv) < 2 or len(slots) != 1 or slots not in "123456":
        print("usage: [TADPOLE_HEAVY_SLOTS=1..6] scripts/heavy.sh command [args...]", file=sys.stderr)
        return 2
    for sig in (signal.SIGHUP, signal.SIGINT, signal.SIGTERM):
        signal.signal(sig, interrupt)
    try:
        directory = lock_directory()
        try:
            lock = acquire(directory, int(slots))
        finally:
            os.close(directory)
        try:
            return run(sys.argv[1:])
        finally:
            os.close(lock)
    except (OSError, subprocess.CalledProcessError) as error:
        print(f"heavy.sh: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
