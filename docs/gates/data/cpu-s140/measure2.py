"""Paired measurement of tadpoled: baseline against the integrated branch.

Disposable fixtures only. Both variants use the same fixture, one after the other,
each with its own HOME, database, socket and count log.

usage: measure2.py <workdir>   (expects <workdir>/bin/{base,new}, instrumented)

The client is SIMULATED: it speaks the daemon's protocol the way the app does,
but no app and no window is involved.
"""

import ctypes
import datetime
import json
import os
import socket
import sqlite3
import subprocess
import sys
import threading
import time

M = os.path.realpath(sys.argv[1])
VARIANTS = ("new", "base")  # the integrated branch first
SETTLE = 320

# Phase bounds, seconds after daemon start.
HIDDEN_AT = 90
EDIT_AT = 700
REOPEN_AT = 810
REOPEN_END = 900
VISIBLE_READ_AT = REOPEN_AT + 360  # the new app's 6 min timer
END_AT = VISIBLE_READ_AT + 90

PHASES = (
    ("launch", 0, HIDDEN_AT),
    ("hidden", HIDDEN_AT, REOPEN_AT),
    ("reopen", REOPEN_AT, REOPEN_END),
    ("visible_idle", REOPEN_END, VISIBLE_READ_AT),
    ("visible_read", VISIBLE_READ_AT, END_AT),
)

libc = ctypes.CDLL("/usr/lib/libSystem.dylib")


class Timebase(ctypes.Structure):
    _fields_ = [("numer", ctypes.c_uint32), ("denom", ctypes.c_uint32)]


class Usage(ctypes.Structure):
    _fields_ = [("uuid", ctypes.c_uint8 * 16)] + [
        (n, ctypes.c_uint64)
        for n in (
            "user system pkg_wk int_wk pageins wired resident footprint start exit "
            "child_user child_system child_pkg child_int child_pageins child_elapsed "
            "read written"
        ).split()
    ]


tb = Timebase()
libc.mach_timebase_info(ctypes.byref(tb))


def cpu_seconds(pid):
    """The daemon's CPU time, plus that of the children it has reaped."""
    u = Usage()
    if libc.proc_pid_rusage(pid, 2, ctypes.byref(u)) != 0:
        return None
    ticks = u.user + u.system + u.child_user + u.child_system
    return ticks * tb.numer / tb.denom / 1e9


def git(cwd, *args, home):
    env = dict(
        os.environ,
        HOME=home,
        GIT_CONFIG_NOSYSTEM="1",
        GIT_AUTHOR_NAME="f",
        GIT_AUTHOR_EMAIL="f@example.invalid",
        GIT_COMMITTER_NAME="f",
        GIT_COMMITTER_EMAIL="f@example.invalid",
    )
    subprocess.run(["git", *args], cwd=cwd, env=env, check=True, capture_output=True)


def fill(root, count):
    for d in range(count // 100):
        p = os.path.join(root, f"d{d // 20}", f"s{d % 20}")
        os.makedirs(p, exist_ok=True)
        for i in range(100):
            os.close(os.open(os.path.join(p, f"f{i}"), os.O_CREAT | os.O_WRONLY, 0o644))


def repo(name, home):
    main = os.path.join(M, "fx", name)
    os.makedirs(main)
    git(main, "init", "-q", "-b", "main", home=home)
    with open(os.path.join(main, ".gitignore"), "w") as f:
        f.write("node_modules/\n")
    fill(os.path.join(main, "src"), 6000)
    git(main, "add", "-A", home=home)
    git(main, "commit", "-q", "-m", "base", home=home)
    return main


def fixture():
    """Three repos with a main checkout and three merged worktrees, and one lone main."""
    home = os.path.join(M, "h-setup")
    os.makedirs(home)
    repos = []
    for n in range(3):
        main = repo(f"r{n}", home)
        for kind in ("done1", "done2", "deps"):
            wt = os.path.join(M, "fx", f"r{n}-{kind}")
            git(main, "worktree", "add", "-q", "-b", kind, wt, home=home)
            with open(os.path.join(wt, f"{kind}.txt"), "w") as f:
                f.write(kind)
            git(wt, "add", "-A", home=home)
            git(wt, "commit", "-q", "-m", kind, home=home)
            git(main, "merge", "-q", "--no-ff", "-m", f"merge {kind}", kind, home=home)
        fill(os.path.join(main, "node_modules"), 30000)
        fill(os.path.join(M, "fx", f"r{n}-deps", "node_modules"), 20000)
        repos.append(main)
    lone = repo("lone", home)
    fill(os.path.join(lone, "node_modules"), 60000)
    repos.append(lone)
    return repos


class Client:
    def __init__(self, path, timeout=None):
        for _ in range(200):
            try:
                self.s = socket.socket(socket.AF_UNIX)
                self.s.connect(path)
                break
            except OSError:
                time.sleep(0.05)
        self.s.settimeout(timeout)  # a call that never answers ends the run
        self.lines = self.s.makefile("r")
        self.n = 0

    def call(self, method, params):
        self.n += 1
        msg = {"jsonrpc": "2.0", "tadpole": "tadpole/0", "id": self.n,
               "method": method, "params": params}
        self.s.sendall((json.dumps(msg) + "\n").encode())
        while True:
            reply = json.loads(self.lines.readline())
            if reply.get("id") == self.n:
                assert "error" not in reply, reply
                return reply["result"]

    def listen(self, into):
        """Records when each notification arrives."""
        def run():
            try:
                for line in self.lines:
                    into.append((time.monotonic(), json.loads(line).get("method", "?")))
            except (OSError, ValueError):
                pass

        threading.Thread(target=run, daemon=True).start()


def sock(variant):
    return os.path.join(M, f"{variant}.sock")


def start(variant, log):
    env = dict(os.environ, HOME=os.path.join(M, f"h-{variant}"), GIT_CONFIG_NOSYSTEM="1",
               TADPOLE_COUNT_LOG=os.path.join(M, f"counts-{variant}.tsv"))
    return subprocess.Popen(
        [os.path.join(M, "bin", variant), "--socket", sock(variant),
         "--db", os.path.join(M, f"db-{variant}", "registry.db")],
        env=env, stdout=log, stderr=log, cwd=M,
    )


def stop(p):
    p.terminate()
    p.wait(timeout=20)


def enroll(variant, repos, log):
    os.makedirs(os.path.join(M, f"h-{variant}"), exist_ok=True)
    p = start(variant, log)
    try:
        c = Client(sock(variant))
        for r in repos:
            c.call("repos.enroll", {"path": os.path.realpath(r)})
        time.sleep(5)
    finally:
        stop(p)
    db = sqlite3.connect(os.path.join(M, f"db-{variant}", "registry.db"))
    db.execute("UPDATE worktree SET last_activity = ?", (int(time.time()) - 40 * 86400,))
    db.commit()
    db.close()


class Sampler(threading.Thread):
    def __init__(self, pid):
        super().__init__(daemon=True)
        self.pid, self.samples, self.done = pid, [], False

    def run(self):
        while not self.done:
            c = cpu_seconds(self.pid)
            if c is None:
                return
            self.samples.append((time.monotonic(), c))
            time.sleep(0.05)


def window_peak(samples, width):
    """Highest mean CPU, in percent of one core, over any window of about `width`."""
    best, j = 0.0, 0
    for i, (t, c) in enumerate(samples):
        while t - samples[j][0] > width * 1.1:
            j += 1
        span = t - samples[j][0]
        if span >= width * 0.9:
            best = max(best, (c - samples[j][1]) / span)
    return round(best * 100)


def rows_of(c, ids, latency):
    out = {}
    for rid in ids:
        began = time.monotonic()
        listed = c.call("worktrees.list", {"repo_id": rid})["worktrees"]
        latency.append(round(time.monotonic() - began, 3))
        for w in listed:
            out[os.path.basename(w["path"])] = {
                "group": w["cleanup"]["group"],
                "activity": w["activity"]["state"],
                "local": w["local_changes"]["state"],
                "checked_at": w["merge"].get("checked_at"),
            }
    return out


def read_until(c, ids, fresh_since, limit):
    """Reads the lists, then again every 2 s until every row was looked at since
    `fresh_since` (wall clock), or `limit` seconds pass. The repeated reads are the
    harness's, not the app's."""
    began = time.monotonic()
    c.call("repos.list", {})
    first_repos = round(time.monotonic() - began, 3)
    latency, fresh_at, first_rows, reads = [], {}, None, 0
    since = int(fresh_since)
    while True:
        calls = []
        rows = rows_of(c, ids, calls)
        reads += 1
        took = round(time.monotonic() - began, 2)
        if first_rows is None:
            first_rows, latency = rows, calls
        for name, row in rows.items():
            at = row["checked_at"]
            if at and name not in fresh_at:
                stamp = datetime.datetime.fromisoformat(at.replace("Z", "+00:00")).timestamp()
                if stamp >= since:
                    fresh_at[name] = took
        if len(fresh_at) == len(rows) or took >= limit:
            break
        time.sleep(2)
    return {
        "repos_list_s": first_repos,
        "worktrees_list_s": latency,
        "first_reply_all_s": round(first_repos + sum(latency), 3),
        "reads": reads,
        "rows": len(rows),
        "rows_fresh": len(fresh_at),
        "rows_fresh_in_first_reply": sum(1 for v in fresh_at.values() if v <= first_repos + sum(latency) + 0.05),
        "slowest_fresh_s": max(fresh_at.values()) if fresh_at else None,
        "not_fresh": sorted(set(rows) - set(fresh_at)),
        "first_reply_rows": {k: [v["group"], v["activity"], v["local"]] for k, v in sorted(first_rows.items())},
        "last_rows": {k: [v["group"], v["activity"], v["local"]] for k, v in sorted(rows.items())},
    }


def counts(variant, epoch0):
    out = {name: {} for name, _, _ in PHASES}
    try:
        with open(os.path.join(M, f"counts-{variant}.tsv")) as f:
            lines = f.read().splitlines()
    except FileNotFoundError:
        return out
    for line in lines:
        parts = line.split("\t")
        at = int(parts[0]) / 1000 - epoch0
        for name, lo, hi in PHASES:
            if lo <= at < hi:
                kind = parts[1]
                phase = out[name]
                entry = phase.setdefault(kind, {"n": 0, "by_tree": {}, "at_s": []})
                entry["n"] += 1
                tree = os.path.basename(parts[2])
                if kind == "space-scan":
                    tree = os.path.basename(os.path.dirname(parts[2]))
                entry["by_tree"][tree] = entry["by_tree"].get(tree, 0) + 1
                entry["at_s"].append(round(at))
                if kind == "walk":
                    entry["entries"] = entry.get("entries", 0) + int(parts[3])
    return out


def progress(variant, what, detail=None):
    print(time.strftime("%H:%M:%S"), variant, what,
          "" if detail is None else json.dumps(detail), flush=True)


def tallies(found):
    """Counts per kind, without the per-tree detail."""
    return {kind: {"n": e["n"], "entries": e.get("entries")} for kind, e in found.items()}


def sleep_until(t0, at):
    left = t0 + at - time.monotonic()
    if left > 0:
        time.sleep(left)


def measure(variant):
    log = open(os.path.join(M, f"{variant}.log"), "a")
    count_log = os.path.join(M, f"counts-{variant}.tsv")
    if os.path.exists(count_log):
        os.remove(count_log)  # enrolment's own lines
    edit = os.path.join(M, "fx", "r1-done1", "edit-while-hidden.txt")
    loads = {}
    events = []
    epoch0 = time.time()
    t0 = time.monotonic()
    p = start(variant, log)
    sampler = Sampler(p.pid)
    sampler.start()
    result = {"loadavg": loads}
    try:
        loads["launch"] = os.getloadavg()[0]
        c = Client(sock(variant), timeout=120)
        c.call("diagnostics.status", {})
        sub = Client(sock(variant))
        sub.call("events.subscribe", {"topics": ["repos", "worktrees", "attention", "settings"]})
        sub.listen(events)
        ids = [r["id"] for r in c.call("repos.list", {})["repos"]]
        result["launch_read"] = read_until(c, ids, epoch0, 60)
        progress(variant, "LAUNCH_READ_DONE", {"rows": result["launch_read"]["rows"],
                                               "rows_fresh": result["launch_read"]["rows_fresh"]})

        # Hidden: subscribed, no list reads. The status is read after a change at most
        # once per 5 min, as the closed app does.
        sleep_until(t0, HIDDEN_AT)
        loads["hidden"] = os.getloadavg()[0]
        status_at, seen, status_reads, edited = time.monotonic(), len(events), 0, False
        while time.monotonic() < t0 + REOPEN_AT:
            time.sleep(1)
            if not edited and time.monotonic() >= t0 + EDIT_AT:
                with open(edit, "w") as f:
                    f.write("edit")
                edited = True
            if len(events) > seen and time.monotonic() - status_at >= 300:
                seen, status_at = len(events), time.monotonic()
                c.call("diagnostics.status", {})
                status_reads += 1
        result["hidden_status_reads"] = status_reads
        so_far = counts(variant, epoch0)
        progress(variant, "HIDDEN_DONE", {
            "seconds": REOPEN_AT - HIDDEN_AT,
            "launch": tallies(so_far["launch"]),
            "hidden": so_far["hidden"],
            "hidden_events": sum(1 for at, _ in events if t0 + HIDDEN_AT <= at < time.monotonic()),
            "hidden_cpu_s": round(cpu_seconds(p.pid) - next(
                c_ for at, c_ in sampler.samples if at >= t0 + HIDDEN_AT), 2),
        })

        loads["reopen"] = os.getloadavg()[0]
        result["reopen_read"] = read_until(c, ids, time.time(), 60)
        result["edit_seen_on_reopen"] = {
            "first_reply": result["reopen_read"]["first_reply_rows"]["r1-done1"][2],
            "last_reply": result["reopen_read"]["last_rows"]["r1-done1"][2],
        }

        progress(variant, "REOPEN_DONE", {k: result["reopen_read"][k] for k in (
            "repos_list_s", "worktrees_list_s", "rows", "rows_fresh", "slowest_fresh_s")})
        sleep_until(t0, VISIBLE_READ_AT)
        loads["visible_read"] = os.getloadavg()[0]
        result["visible_read"] = read_until(c, ids, time.time(), 60)
        sleep_until(t0, END_AT)

        phases = {}
        for name, lo, hi in PHASES:
            s = [x for x in sampler.samples if t0 + lo <= x[0] < t0 + hi]
            phases[name] = {
                "seconds": hi - lo,
                "cpu_s": round(s[-1][1] - s[0][1], 2),
                "peak_pct_1s": window_peak(s, 1.0),
                "peak_pct_5s": window_peak(s, 5.0),
                "samples": len(s),
                "events": sum(1 for at, _ in events if t0 + lo <= at < t0 + hi),
            }
        result["phases"] = phases
        result["counts"] = counts(variant, epoch0)
    finally:
        sampler.done = True
        stop(p)
        if os.path.exists(edit):
            os.remove(edit)
    with open(os.path.join(M, f"result-{variant}.json"), "w") as f:
        json.dump(result, f, indent=1)
    print(variant, json.dumps(result["phases"]), flush=True)


def main():
    log = open(os.path.join(M, "setup.log"), "a")
    repos = fixture()
    for v in VARIANTS:
        enroll(v, repos, log)
    for v in VARIANTS:
        print(f"waiting out the settle period before {v}", flush=True)
        time.sleep(SETTLE)
        measure(v)


main()
