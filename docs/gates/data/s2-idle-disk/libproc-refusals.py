"""Diagnostic for 1.7b: which processes does libproc refuse to describe?

Makes the query the idle detector makes first (proc_pidinfo with
PROC_PIDVNODEPATHINFO, crates/core/src/clone/idle.rs) for every process and
counts the refusals (EPERM/EACCES) by how the process's uids relate to this
user's effective uid. The lenient policy (IgnoreUnreadableOtherUid) ignores a
refusal only when the owner uid, real uid AND saved uid all differ from the
caller's; any shared uid still gives Unknown. Prints counts only: no process
names, no paths. Read-only. Run: python3 -I libproc-refusals.py
"""
import collections
import ctypes
import ctypes.util
import errno
import os
import subprocess

lib = ctypes.CDLL(ctypes.util.find_library("proc"), use_errno=True)
PROC_PIDVNODEPATHINFO = 9
buf = ctypes.create_string_buffer(4096)
me = os.geteuid()
ps = subprocess.run(["ps", "-A", "-o", "pid=,uid=,ruid=,svuid="], capture_output=True, text=True).stdout
total = 0
readable = 0
refused = collections.Counter()
other = collections.Counter()
for line in ps.splitlines():
    pid, uid, ruid, svuid = map(int, line.split())
    total += 1
    ctypes.set_errno(0)
    if lib.proc_pidinfo(pid, PROC_PIDVNODEPATHINFO, 0, buf, len(buf)) > 0:
        readable += 1
        continue
    e = ctypes.get_errno()
    if e in (errno.EPERM, errno.EACCES):
        shares = [n for n, v in (("owner", uid), ("real", ruid), ("saved", svuid)) if v == me]
        refused["shares:" + ("+".join(shares) if shares else "none")] += 1
    else:
        other[errno.errorcode.get(e, str(e))] += 1
print(f"processes {total}, readable {readable}")
for k in sorted(refused):
    print(f"refused (EPERM/EACCES) {k}: {refused[k]}")
for k in sorted(other):
    print(f"other failure {k}: {other[k]}")
