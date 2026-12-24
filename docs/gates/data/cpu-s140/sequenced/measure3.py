"""Matched measurement of tadpoled: baseline, first candidate, new candidate.

Disposable fixtures only. Both variants use the same fixture, one after the other,
each with its own HOME, database, socket and count log.

usage: measure3.py <workdir> <screen|all> <rounds>
(expects <workdir>/bin/{base,cand,new}, instrumented with instrument3.py)

Each round runs the whole visibility schedule once per arm. The arms run together, each
over its own copy of the fixture (so one arm's open files never make another's worktree
look in use), started STAGGER apart so that their bursts do not coincide; the overlap
that happens anyway is recorded. Shapes of one read:
  screen: repos.list and the one repository whose screen is open (what the app does)
  all:    repos.list and every repository's list (a worst case the app never does)

The client is SIMULATED: it speaks the daemon's protocol the way the app does,
but no app and no window is involved.
"""

import ctypes
import datetime
import json
import os
import shutil
import socket
import sqlite3
import subprocess
import sys
import threading
import time

M = os.path.realpath(sys.argv[1])
VARIANTS = ("new", "cand", "base")
SETTLE = 320
STAGGER = 130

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


def fx(variant):
    return os.path.join(M, f"fx-{variant}")


def repo(root, name, home):
    main = os.path.join(root, name)
    os.makedirs(main)
    git(main, "init", "-q", "-b", "main", home=home)
    with open(os.path.join(main, ".gitignore"), "w") as f:
        f.write("node_modules/\n")
    fill(os.path.join(main, "src"), 6000)
    git(main, "add", "-A", home=home)
    git(main, "commit", "-q", "-m", "base", home=home)
    return main


def fixture(root):
    """Three repos with a main checkout and three merged worktrees, and one lone main."""
    home = os.path.join(M, "h-setup")
    os.makedirs(home, exist_ok=True)
    repos = []
    for n in range(3):
        main = repo(root, f"r{n}", home)
        for kind in ("done1", "done2", "deps"):
            wt = os.path.join(root, f"r{n}-{kind}")
            git(main, "worktree", "add", "-q", "-b", kind, wt, home=home)
            with open(os.path.join(wt, f"{kind}.txt"), "w") as f:
                f.write(kind)
            git(wt, "add", "-A", home=home)
            git(wt, "commit", "-q", "-m", kind, home=home)
            git(main, "merge", "-q", "--no-ff", "-m", f"merge {kind}", kind, home=home)
        fill(os.path.join(main, "node_modules"), 30000)
        fill(os.path.join(root, f"r{n}-deps", "node_modules"), 20000)
        repos.append(main)
    lone = repo(root, "lone", home)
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
    asked = time.time()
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
        "asked_wall": asked,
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


def log_lines(variant):
    try:
        with open(os.path.join(M, f"counts-{variant}.tsv")) as f:
            lines = f.read().splitlines()
    except FileNotFoundError:
        return []
    return [(int(p[0]) / 1000, p[1], p[2:]) for p in (line.split("\t") for line in lines)]


def name_of(kind, path):
    if kind.startswith("space-scan"):
        return os.path.basename(os.path.dirname(path))
    return os.path.basename(path)


def work(lines, lo, hi, cpu_s=None):
    """The looks and scans that finished in [lo, hi): when, and their threads' CPU.
    Git subprocesses are not in the look threads' figure; they fall in `other`."""
    out = {"looks": [], "scans": []}
    for at, kind, rest in lines:
        if not (lo <= at < hi) or not kind.endswith("-done"):
            continue
        key = "scans" if kind.startswith("space-scan") else "looks"
        out[key].append([name_of(kind, rest[0]), round(at - lo, 3), round(int(rest[1]) / 1e6, 3)])
    out["look_thread_cpu_s"] = round(sum(x[2] for x in out["looks"]), 2)
    out["scan_thread_cpu_s"] = round(sum(x[2] for x in out["scans"]), 2)
    if cpu_s is not None:
        out["other_cpu_s"] = round(cpu_s - out["look_thread_cpu_s"] - out["scan_thread_cpu_s"], 2)
    done = [x[1] for k in ("looks", "scans") for x in out[k]]
    out["last_done_s"] = max(done) if done else None
    return out


def readiness(lines, asked, until):
    """From one request: when each row's first look ended, and each space scan."""
    rows, spaces = {}, {}
    for at, kind, rest in lines:
        if not (asked <= at < until) or not kind.endswith("-done"):
            continue
        into = spaces if kind.startswith("space-scan") else rows
        into.setdefault(name_of(kind, rest[0]), round(at - asked, 3))
    return {
        "rows_looked": len(rows),
        "row_ready_s": rows,
        "all_rows_ready_s": max(rows.values()) if rows else None,
        "spaces_scanned": len(spaces),
        "space_ready_s": spaces,
        "all_space_ready_s": max(spaces.values()) if spaces else None,
    }


def in_use(lines, t0):
    """Every look that found its worktree in use, or could not tell."""
    return [[round(at - t0, 1), os.path.basename(rest[0]), rest[1]]
            for at, kind, rest in lines
            if kind == "look-result" and ("InUse" in rest[1] or "IdleUnknown" in rest[1])]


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


def measure(variant, shape, tag):
    log = open(os.path.join(M, f"{variant}.log"), "a")
    count_log = os.path.join(M, f"counts-{variant}.tsv")
    if os.path.exists(count_log):
        os.remove(count_log)  # enrolment's own lines
    edit = os.path.join(fx(variant), "r1-done1", "edit-while-hidden.txt")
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
        repos = c.call("repos.list", {})["repos"]
        ids = [r["id"] for r in repos
               if shape == "all" or os.path.basename(r["primary_path"]) == "r1"]
        assert ids, repos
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
        lines = log_lines(variant)
        result["work"] = {name: work(lines, epoch0 + lo, epoch0 + hi, phases[name]["cpu_s"])
                          for name, lo, hi in PHASES}
        result["work"]["total"] = work(lines, epoch0, epoch0 + END_AT,
                                       sum(p_["cpu_s"] for p_ in phases.values()))
        for key, end in (("launch_read", HIDDEN_AT), ("reopen_read", REOPEN_END),
                         ("visible_read", END_AT)):
            result[key]["ready"] = readiness(lines, result[key]["asked_wall"], epoch0 + end)
        result["found_in_use"] = in_use(lines, epoch0)
        result["busy_wall"] = busy(sampler.samples, epoch0 - t0)
        result["start_wall"] = epoch0
    finally:
        sampler.done = True
        stop(p)
        if os.path.exists(edit):
            os.remove(edit)
    with open(os.path.join(M, f"result-{tag}-{variant}.json"), "w") as f:
        json.dump(result, f, indent=1)
    os.replace(count_log, os.path.join(M, f"counts-{tag}-{variant}.tsv"))
    print(variant, tag, json.dumps(result["phases"]), flush=True)
    return result


def busy(samples, offset):
    """Wall-clock stretches in which the daemon used more than a fifth of a core."""
    out = []
    for (t0_, c0), (t1, c1) in zip(samples, samples[1:]):
        if t1 > t0_ and (c1 - c0) / (t1 - t0_) > 0.2:
            if out and t0_ + offset - out[-1][1] < 1.0:
                out[-1][1] = t1 + offset
            else:
                out.append([t0_ + offset, t1 + offset])
    return out


EXTERNAL_PCT = 50  # of one core


class Outside(threading.Thread):
    """Every 5 s: processes that are not an arm's daemon (or a child of one) and use more
    than EXTERNAL_PCT of a core, as ps reports it."""

    def __init__(self):
        super().__init__(daemon=True)
        self.seen, self.done = [], False

    def run(self):
        ours = os.path.join(M, "bin") + os.sep
        while not self.done:
            got = subprocess.run(["ps", "-Ao", "pid=,ppid=,pcpu=,comm="],
                                 capture_output=True, text=True).stdout.splitlines()
            rows = [line.split(None, 3) for line in got]
            arms = {r[0] for r in rows if len(r) == 4 and r[3].startswith(ours)}
            now = time.time()
            for r in rows:
                if (len(r) == 4 and float(r[2]) > EXTERNAL_PCT and r[0] not in arms
                        and r[1] not in arms and r[0] != str(os.getpid())):
                    self.seen.append([now, os.path.basename(r[3]), float(r[2])])
            time.sleep(5)


def contamination(name, results, outside, t0_wall):
    """Phases of one arm in which something else was busy while it was."""
    out = {}
    mine = results[name]["busy_wall"]
    for phase, lo, hi in PHASES:
        start = t0_wall[name] + lo
        end = t0_wall[name] + hi
        stretches = [x for x in mine if start - 1 <= x[0] < end and x[1] - x[0] >= 0.5]
        if not stretches:
            continue
        why = {}
        for other, got in results.items():
            if other == name:
                continue
            total = sum(max(0.0, min(x[1], y[1]) - max(x[0], y[0]))
                        for x in stretches for y in got["busy_wall"])
            if total > 0:
                why[other] = round(total, 1)
        # A ps sample looks back a few seconds, so allow that much on both sides.
        heavy = {}
        for at, c, pct in outside:
            if any(x[0] - 2 <= at <= x[1] + 5 for x in stretches):
                heavy[c] = max(pct, heavy.get(c, 0))
        if heavy:
            why["outside"] = heavy
        if why:
            out[phase] = why
    return out


def overlaps(results):
    """Seconds in which two arms were busy at once, by pair."""
    out = {}
    names = sorted(results)
    for i, a_ in enumerate(names):
        for b_ in names[i + 1:]:
            total = sum(max(0.0, min(x[1], y[1]) - max(x[0], y[0]))
                        for x in results[a_]["busy_wall"] for y in results[b_]["busy_wall"])
            out[f"{a_}+{b_}"] = round(total, 1)
    return out


def main():
    shape, rounds = sys.argv[2], int(sys.argv[3])
    first = int(sys.argv[4]) if len(sys.argv) > 4 else 0
    assert shape in ("screen", "all"), shape
    log = open(os.path.join(M, "setup.log"), "a")
    repos = {}
    for v in VARIANTS:
        if not os.path.exists(fx(v)):
            fixture(fx(v))
        repos[v] = [os.path.join(fx(v), n) for n in ("r0", "r1", "r2", "lone")]
    for n in range(first, rounds):
        tag = f"{shape}-{n}"
        for v in VARIANTS:
            shutil.rmtree(os.path.join(M, f"db-{v}"), ignore_errors=True)
            enroll(v, repos[v], log)
        print(f"round {tag}: waiting out the settle period", flush=True)
        time.sleep(SETTLE)
        results, failed = {}, []

        def arm(v, delay):
            try:
                time.sleep(delay)
                results[v] = measure(v, shape, tag)
            except BaseException as e:  # reported below; the round is not used
                failed.append((v, repr(e)))

        outside = Outside()
        outside.start()
        # The baseline goes first: it is the one that works on a timer.
        threads = [threading.Thread(target=arm, args=(v, i * STAGGER))
                   for i, v in enumerate(("base", "cand", "new"))]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        outside.done = True
        assert not failed, failed
        over = overlaps(results)
        starts = {v: r["start_wall"] for v, r in results.items()}
        for v, r in results.items():
            r["contaminated"] = contamination(v, results, outside.seen, starts)
            with open(os.path.join(M, f"result-{tag}-{v}.json"), "w") as f:
                json.dump(r, f, indent=1)
            print(tag, v, "contaminated", json.dumps(r["contaminated"]), flush=True)
        with open(os.path.join(M, f"outside-{tag}.json"), "w") as f:
            json.dump(outside.seen, f)
        with open(os.path.join(M, f"overlap-{tag}.json"), "w") as f:
            json.dump(over, f)
        print(f"round {tag} done; overlap seconds {json.dumps(over)}", flush=True)


main()
