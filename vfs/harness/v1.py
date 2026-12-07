#!/usr/bin/env python3
"""V.1 harness: plain Git worktrees vs read-only NFSv3 loopback views.

  v1.py setup ROOT [--light]   fixture, repo, plain worktrees, view gitdirs (never mounts)
  v1.py run ROOT --out DIR [--dry-run | --probe-only | --diagnose]
        full run: server, 10 mounts, preflight, gated workloads, informational arms, probes
        --dry-run:    no mounts; plain arm only, one trial (timing estimate)
        --probe-only: mount one view, read it, unmount (permission check)
        --diagnose:   the preflight alone on one view, with server tracing (about 3 minutes)

Safety: `setup` touches only ROOT (a fresh temp dir). `run` mounts inside ROOT only, on
127.0.0.1 only, and always cleans up: scripts/cleanup-v1.sh runs from a finally block, atexit
and signal handlers, with SIGINT ignored while it runs. Cleanup failing fails the run.
Protocol, targets and run controls: docs/gates/vfs-v1-targets.md, vfs/DIAGNOSIS.md.

Exit codes: 0 ok, 1 error, 3 macOS blocked the mount read, 4 no answer from macOS,
5 stopped by a run control (preflight, correctness, timeout, deadline, budget), 6 cleanup failed.
"""
import atexit
import concurrent.futures
import hashlib
import json
import os
import re
import resource
import shutil
import signal
import statistics
import subprocess
import sys
import threading
import time
from dataclasses import dataclass, field
from pathlib import Path

HERE = Path(__file__).resolve().parent
VFS = HERE.parent
BIN = VFS / "target" / "release"
CLEANUP = VFS / "scripts" / "cleanup-v1.sh"
NVIEWS = 10
SEED = b"treepool-v1-fixture-seed"
TOOLCHAIN = "1.97.1"
MOUNT_OPTS = "ro,vers=3,tcp,soft,timeo=50,retrans=3,locallocks,port={p},mountport={p}"
FULL_TRIALS = {"status": 9, "scan": 9, "build": 5, "check": 3}
FULL_WARMUPS = {"status": 2, "scan": 2, "build": 1, "check": 1}

# Run controls, fixed before the corrected run (brief of 2026-12-06). They bound the run; they
# do not redefine the targets. An aborted sample is incomplete, never passing.
PASS_LIMIT_S = {"status": 30, "scan": 60, "build": 120, "check": 120}  # hard wall limit per pass
TOTAL_BUDGET_S = 15 * 60  # whole measurement run, from the start of `run`
CLEANUP_BUDGET_S = 90
FUTILITY_FACTOR = 2.0  # after warm-ups and 3 trials: NFS median above 2x the limit -> NOT MET
SLOW_FACTOR, SLOW_PLUS_S = 10.0, 2.0  # one NFS pass above 10x plain median + 2 s -> stop workload
PREFLIGHT_STATUS2_FACTOR = 3.0  # second single-view status at most 3x the plain single-view time
IDLE_S = 65  # attribute-cache expiry revisit

# TEST ONLY. With TPV1_REHEARSAL=1 nothing is mounted: a "mount" copies the pinned tree into the
# mount point and an "unmount" empties it again, so the whole flow (preflight, both arms, the
# informational arms, probes, cleanup) can be rehearsed with a real server but no NFS. Sample
# sizes and the idle wait shrink. Results from a rehearsal mean nothing about NFS.
REHEARSAL = os.environ.get("TPV1_REHEARSAL") == "1"  # run-v1.sh refuses it unless --rehearse was given
if REHEARSAL:
    IDLE_S = 3

# Targets, unchanged (docs/gates/vfs-v1-targets.md). The scan floor is the owner's decision of
# 2026-12-06 (docs/brief.md, "V.1 editor-scan floor: 250 ms").
LIMITS = {"status": 1.5, "build": 1.3, "scan": 1.5}
SCAN_FLOOR_S = 0.250
LIMIT_NOTE = {"status": "owner", "build": "owner",
              "scan": "owner: 1.5x with a 250 ms floor, max(1.5 x plain, plain + 250 ms)"}
M64 = (1 << 64) - 1

REAL_HOME = Path(os.environ.get("HOME") or Path.home())
RUSTUP_HOME = Path(os.environ.get("RUSTUP_HOME") or REAL_HOME / ".rustup")
CARGO_HOME = Path(os.environ.get("CARGO_HOME") or REAL_HOME / ".cargo")
ISO_HOME = None  # set to a temp dir by setup and run: Git and Cargo never see the real home


def limit_time(work, plain_median):
    """Largest NFS time that still meets the target, given the plain median."""
    lim = LIMITS[work] * plain_median
    if work == "scan":
        lim = max(lim, plain_median + SCAN_FLOOR_S)
    return lim


# ---------------------------------------------------------------- fixture ---

def xof(label: str, n: int) -> bytes:
    return hashlib.shake_256(SEED + b"/" + label.encode()).digest(n)


def u64s(label: str, count: int):
    d = xof(label, 8 * count)
    return [int.from_bytes(d[i * 8:(i + 1) * 8], "little") for i in range(count)]


def rotl(v, r):
    return ((v << r) | (v >> (64 - r))) & M64


def text_bytes(label: str, size: int) -> bytes:
    words = ["alpha", "bravo", "delta", "echo", "fox", "golf", "hotel", "india", "juliet",
             "kilo", "lima", "mike", "nova", "oscar", "papa", "quebec", "romeo", "sierra"]
    d = xof(label, size)
    out = bytearray()
    for b in d:
        out += words[b % len(words)].encode()
        out += b"\n" if b % 7 == 0 else b" "
        if len(out) >= size:
            break
    return bytes(out[:size])


def gen_fixture(repo: Path) -> dict:
    """Writes the fixture tree (before commit). Returns expected output."""
    modules, steps = 300, 12
    w = lambda rel, data: ((repo / rel).parent.mkdir(parents=True, exist_ok=True), (repo / rel).write_bytes(data))
    w("Cargo.toml", b'[package]\nname = "fixture-build"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n\n[profile.release]\nopt-level = 1\n')
    w("Cargo.lock", b'# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 3\n\n[[package]]\nname = "fixture-build"\nversion = "0.1.0"\n')
    w(".gitignore", b"target/\n*.log\nout/\n")
    acc = u64s("acc", 1)[0]
    start = acc
    main_src = []
    for m in range(modules):
        vals = u64s(f"mod{m}", steps * 3)
        table, st = "", []
        for i in range(steps):
            a, b, r = vals[3 * i] | 1, vals[3 * i + 1], vals[3 * i + 2] % 63 + 1
            table += f"    ({a}, {b}, {r}),\n"
            st.append((a, b, r))
        src = (f"const STEPS: [(u64, u64, u32); {steps}] = [\n{table}];\n\n"
               "pub fn apply(mut v: u64) -> u64 {\n    for (a, b, r) in STEPS {\n"
               "        v = v.wrapping_mul(a).wrapping_add(b).rotate_left(r);\n    }\n    v\n}\n")
        w(f"src/m{m:04}.rs", src.encode())
        main_src.append(f"mod m{m:04};\n")
        for a, b, r in st:
            acc = rotl((acc * a + b) & M64, r)
    main = "".join(main_src) + f"\nfn main() {{\n    let mut acc: u64 = {start};\n"
    for m in range(modules):
        main += f"    acc = m{m:04}::apply(acc);\n"
    main += '    println!("checksum={acc:016x}");\n}\n'
    w("src/main.rs", main.encode())
    # bulk tree: 40 dirs x 100 files, 1..16 KiB
    for d in range(40):
        for f in range(100):
            size = 1024 + (int.from_bytes(xof(f"sz{d}-{f}", 4), "little") % (15 * 1024 + 1))
            w(f"bulk/d{d:02}/f{f:04}.txt", text_bytes(f"bulk{d}-{f}", size))
    for i in range(10):
        w(f"bin/tool{i}.sh", f"#!/bin/sh\necho tool{i}\n".encode())
        os.chmod(repo / f"bin/tool{i}.sh", 0o755)
    (repo / "links").mkdir(exist_ok=True)
    for i in range(10):
        os.symlink(f"../bulk/d{i:02}/f0000.txt", repo / f"links/l{i}")
    return {"expected_output": f"checksum={acc:016x}"}


# ------------------------------------------------------------------- util ---

def genv(extra=None):
    """Environment for every child. HOME is isolated; RUSTUP_HOME and CARGO_HOME point at the
    existing real directories explicitly, so nothing is installed or downloaded."""
    e = {"PATH": f"{CARGO_HOME}/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin",
         "HOME": str(ISO_HOME or REAL_HOME), "LC_ALL": "C",
         "RUSTUP_HOME": str(RUSTUP_HOME), "CARGO_HOME": str(CARGO_HOME),
         "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1",
         "GIT_TERMINAL_PROMPT": "0", "RUSTUP_TOOLCHAIN": TOOLCHAIN, "CARGO_NET_OFFLINE": "true"}
    if extra:
        e.update(extra)
    return e


def run(cmd, cwd=None, env=None, check=True, timeout=None):
    p = subprocess.run(cmd, cwd=cwd, env=env or genv(), capture_output=True, timeout=timeout or 900)
    if check and p.returncode != 0:
        raise RuntimeError(f"{cmd} failed rc={p.returncode}: {p.stderr.decode(errors='replace')[:500]}")
    return p


def git(repo, *a, **kw):
    return run(["git", "-C", str(repo), *a], **kw)


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def tool_versions():
    def v(cmd):
        try:
            return run(cmd, check=False).stdout.decode().strip().splitlines()[0]
        except Exception as e:  # noqa: BLE001
            return f"unavailable: {e}"
    return {"macos": v(["sw_vers", "-productVersion"]) + " (" + v(["sw_vers", "-buildVersion"]) + ")",
            "arch": v(["uname", "-m"]), "git": v(["git", "--version"]),
            "rustc": v(["rustc", "--version"]), "cargo": v(["cargo", "--version"]),
            "python": sys.version.split()[0], "mount_nfs": "/sbin/mount_nfs (system)",
            "nfsserve": "0.11.0 (BSD-3-Clause), vendored fork vfs/vendor/nfsserve", "toolchain_pin": TOOLCHAIN}


def dumps(obj, **kw):
    """json.dumps that never fails on a result: bytes and other odd values are written as text
    (a probe returning bytes must not cost the whole run its results)."""
    def default(o):
        if isinstance(o, (bytes, bytearray)):
            return "bytes:" + bytes(o).decode("latin-1")
        return repr(o)
    return json.dumps(obj, default=default, **kw)


def med(xs):
    return statistics.median(xs) if xs else None


# ---- nfsstat -c: client RPC counters, machine-wide ----------------------------------------

def parse_nfsstat(text):
    """`nfsstat -c` -> {"rpc.Getattr": n, ..., "info.TimedOut": n, "info.Requests": n}.
    Names sit in 13-character columns above the numbers. Only the NFSv3 RPC counts and the
    RPC info block are read. The counters are for the whole machine since boot."""
    out = {}
    section = None
    lines = text.splitlines()
    i = 0
    while i < len(lines):
        line = lines[i]
        if line.rstrip().endswith(":") and not line.startswith(" "):
            section = line.strip().rstrip(":")
            i += 1
            continue
        nxt = lines[i + 1] if i + 1 < len(lines) else ""
        if section in ("NFSv3 RPC Counts", "RPC Info") and nxt.split() and all(t.isdigit() for t in nxt.split()):
            names = [line[j:j + 13].strip() for j in range(0, len(line), 13) if line[j:j + 13].strip()]
            nums = [int(t) for t in nxt.split()]
            prefix = "rpc" if section == "NFSv3 RPC Counts" else "info"
            if len(names) == len(nums):
                for n, v in zip(names, nums):
                    out[f"{prefix}.{n}"] = v
            i += 2
            continue
        i += 1
    return out


def delta(before, after):
    """Non-zero differences of two flat counter dicts."""
    return {k: after[k] - before.get(k, 0) for k in after if after[k] - before.get(k, 0) != 0}


def nfsstat_now():
    try:
        p = subprocess.run(["nfsstat", "-c"], capture_output=True, text=True, timeout=10)
        return parse_nfsstat(p.stdout)
    except Exception:  # noqa: BLE001
        return None


def children_cpu_s():
    """CPU seconds (user + system) of all children waited for so far."""
    r = resource.getrusage(resource.RUSAGE_CHILDREN)
    return r.ru_utime + r.ru_stime


# ---- running process groups with a hard wall limit -----------------------------------------

@dataclass
class Proc:
    rc: int
    out: bytes
    err: bytes
    timed_out: bool = False
    not_run: bool = False


def _kill_group(p):
    try:
        os.killpg(p.pid, signal.SIGKILL)
    except (ProcessLookupError, PermissionError):
        pass
    try:
        p.kill()
    except Exception:  # noqa: BLE001
        pass


def _finish(p, limit_at):
    """Drains a child's pipes until it exits or the absolute time `limit_at` (monotonic) passes."""
    try:
        out, err = p.communicate(timeout=max(0.05, limit_at - time.monotonic()))
        return Proc(p.returncode, out, err)
    except subprocess.TimeoutExpired:
        _kill_group(p)
        out, err = p.communicate()
        return Proc(p.returncode if p.returncode is not None else -9, out, err, timed_out=True)


def run_group(specs, parallel, limit_s):
    """Runs (cmd, env, cwd) specs. The timer starts at the first launch and stops at the last
    exit, nothing else is inside it. Every child leads its own process group, so a timeout
    kills Cargo's compilers too. `limit_s` is one absolute limit for the whole group.
    Returns (list[Proc], seconds)."""
    results = []
    t0 = time.monotonic()
    limit_at = t0 + limit_s

    def start(spec):
        cmd, env, cwd = spec
        return subprocess.Popen(cmd, cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                start_new_session=True)
    if parallel:
        procs = [start(s) for s in specs]
        with concurrent.futures.ThreadPoolExecutor(max_workers=len(procs)) as ex:
            results = list(ex.map(lambda p: _finish(p, limit_at), procs))
    else:
        for spec in specs:
            if time.monotonic() >= limit_at:
                results.append(Proc(-1, b"", b"", timed_out=True, not_run=True))
                continue
            results.append(_finish(start(spec), limit_at))
    return results, time.monotonic() - t0


def communicate_probing(p, first_wait, limit, on_first_timeout):
    """communicate() that never leaves the pipes unread.

    Waits up to `first_wait` s with the pipes being drained. If the process is still
    running then, calls `on_first_timeout()` once and keeps waiting up to `limit` s in
    total, then kills its process group. Returns (stdout, stderr, timed_out). A bare `p.wait()`
    here would block a process that has filled a pipe and report that as slowness.
    """
    t0 = time.monotonic()
    try:
        out, err = p.communicate(timeout=first_wait)
        return out, err, False
    except subprocess.TimeoutExpired:
        pass
    on_first_timeout()
    try:
        out, err = p.communicate(timeout=max(1, limit - (time.monotonic() - t0)))
        return out, err, False
    except subprocess.TimeoutExpired:
        _kill_group(p)
        out, err = p.communicate()
        return out, err, True


# ------------------------------------------------------------------ setup ---

def cmd_setup(root: Path, light: bool = False):
    global ISO_HOME
    root.mkdir(parents=True, exist_ok=True)
    (root / ".tpv1-root").write_text("treepool V.1 disposable run root\n")
    ISO_HOME = root / "home"
    ISO_HOME.mkdir(exist_ok=True)
    repo = root / "repo"
    repo.mkdir()
    expected = gen_fixture(repo)
    env = genv({"GIT_AUTHOR_NAME": "fixture", "GIT_AUTHOR_EMAIL": "fixture@example.invalid",
                "GIT_COMMITTER_NAME": "fixture", "GIT_COMMITTER_EMAIL": "fixture@example.invalid",
                "GIT_AUTHOR_DATE": "2026-01-01T00:00:00Z", "GIT_COMMITTER_DATE": "2026-01-01T00:00:00Z"})
    git(repo, "init", "-q", "-b", "main", env=env)
    git(repo, "add", "-A", env=env)
    git(repo, "commit", "-q", "-m", "fixture", env=env)
    commit = git(repo, "rev-parse", "HEAD").stdout.decode().strip()
    nfiles = len(git(repo, "ls-files").stdout.decode().splitlines())
    pinned = root / "pinned"
    pinned.mkdir()
    tarball = root / "pinned.tar"  # via a file, not a pipe, so nothing can deadlock
    git(repo, "archive", "-o", str(tarball), commit, timeout=600)
    run(["tar", "-x", "-C", str(pinned), "-f", str(tarball)], timeout=600)
    tarball.unlink()
    nbytes = sum(f.stat().st_size for f in pinned.rglob("*") if f.is_file() and not f.is_symlink())
    (root / "plain").mkdir()
    (root / "nfs").mkdir()
    # light: one plain worktree (the preflight baseline) and one NFS view
    for i in range(1 if light else NVIEWS):
        git(repo, "worktree", "add", "-q", "--detach", str(root / "plain" / f"p{i}"), commit)
        git(repo, "worktree", "add", "-q", "--detach", "--no-checkout", str(root / "nfs" / f"n{i}"), commit)
        # the view's index lives in its linked-worktree admin dir, outside the mount; read-tree
        # leaves it without stat data, so the first status must read every file (the harness
        # asserts that the warm-ups fix this before anything is timed)
        git(root / "nfs" / f"n{i}", "read-tree", commit)
    meta = {"commit": commit, "tracked_files": nfiles, "pinned_bytes": nbytes, **expected,
            "versions": tool_versions(), "setup_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())}
    (root / "meta.json").write_text(json.dumps(meta, indent=1))
    print(json.dumps(meta, indent=1))


# -------------------------------------------------------------------- run ---

EXIT_PERM, EXIT_TIMEOUT, EXIT_STOP, EXIT_CLEANUP = 3, 4, 5, 6
FIRST_FILE_EXPECT = "target/\n*.log\nout/\n"


class PermissionBlocked(Exception):
    pass


class Stop(Exception):
    """A run control fired: the whole run stops. `kind` is preflight, correctness, timeout,
    deadline or budget."""

    def __init__(self, kind, msg):
        super().__init__(f"{kind}: {msg}")
        self.kind = kind
        self.msg = msg


@dataclass
class PassResult:
    seconds: float
    errs: list
    timed_out: bool = False
    capped: bool = False
    client_cpu_s: float = 0.0
    nfsstat: dict = field(default_factory=dict)
    server: dict = None  # delta of two synchronous server snapshots (NFS arm only)


def server_delta(before, after):
    """Difference of two server snapshots: CPU, peak RSS, per-RPC counts and handler counts."""
    if not before or not after:
        return None
    d = {"rusage_user_s": round(after["rusage"]["user_s"] - before["rusage"]["user_s"], 3),
         "rusage_system_s": round(after["rusage"]["system_s"] - before["rusage"]["system_s"], 3),
         "maxrss_mb": round(after["rusage"]["maxrss_bytes"] / 1e6, 1),
         "seq": [before["seq"], after["seq"]]}
    rpc = {}
    for k, v in after.get("dispatch", {}).items():
        c = v["count"] - before.get("dispatch", {}).get(k, {}).get("count", 0)
        if c:
            ms = v["total_ms"] - before.get("dispatch", {}).get(k, {}).get("total_ms", 0.0)
            rpc[k] = {"count": c, "mean_us": round(ms * 1000 / c, 1)}
    d["rpc"] = rpc
    h = {}
    for k, v in after.get("handler", {}).get("ops", {}).items():
        c = v["count"] - before.get("handler", {}).get("ops", {}).get(k, {}).get("count", 0)
        if c:
            ms = v["total_ms"] - before.get("handler", {}).get("ops", {}).get(k, {}).get("total_ms", 0.0)
            h[k] = {"count": c, "mean_us": round(ms * 1000 / c, 2)}
    d["handler"] = h
    ea, eb = after.get("handler", {}).get("errors", {}), before.get("handler", {}).get("errors", {})
    d["errors"] = {k: ea[k] - eb.get(k, 0) for k in ea if ea[k] - eb.get(k, 0)}
    for key in ("fd_open_failures", "fd_cache_clears", "fd_budget_refusals"):
        d[key] = after.get("handler", {}).get(key, 0) - before.get("handler", {}).get(key, 0)
    return d


class Run:
    def __init__(self, root: Path, out: Path, mode: str):
        global ISO_HOME
        self.root = root.resolve()
        ISO_HOME = self.root / "home"
        ISO_HOME.mkdir(exist_ok=True)
        self.meta = json.loads((self.root / "meta.json").read_text())
        self.mode = mode  # full | dry | probe | diag
        self.out = out
        out.mkdir(parents=True, exist_ok=True)
        self.jl = open(out / "results.jsonl", "a")
        self.t0 = time.monotonic()
        budget = {"full": TOTAL_BUDGET_S, "diag": 180, "probe": 180, "dry": 20 * 60}[mode]
        self.deadline = self.t0 + budget  # ONE absolute deadline for every phase and process group
        quick = mode == "dry"
        self.nviews = 1 if mode in ("diag", "probe") else NVIEWS
        self.trials = {k: 1 for k in FULL_TRIALS} if quick else dict(FULL_TRIALS)
        self.warmups = {k: 1 for k in FULL_WARMUPS} if quick else dict(FULL_WARMUPS)
        if REHEARSAL:
            self.trials = {"status": 3, "scan": 3, "build": 3, "check": 3}
            self.warmups = {k: 1 for k in FULL_WARMUPS}
        self.server = None
        self.pid = self.port = self.token = None
        self.mounted = []
        self.res = {"mode": mode, "rehearsal": REHEARSAL, "meta": self.meta, "failures": [], "deviations": [], "mount": {},
                    "workloads": {}, "info": {}, "probes": {}, "telemetry_missing": 0}
        self.cleaned = False
        self.scan_ref = None
        self.stats_file = self.root / "server-stats.json"

    # output -----------------------------------------------------------
    def remaining(self):
        return self.deadline - time.monotonic()

    def log(self, msg):
        print(f"[{time.monotonic() - self.t0:6.0f}s] {msg}", flush=True)

    def emit(self, event, **d):
        self.jl.write(dumps({"t": round(time.monotonic() - self.t0, 2), "event": event, **d}) + "\n")
        self.jl.flush()

    def checkpoint(self):
        """Results survive an interrupt: rewritten atomically after every arm and warm-up."""
        self.res["status"] = "partial"
        for name, text in (("results.json", dumps(self.res, indent=1)), ("summary.md", summarize(self.res))):
            tmp = self.out / (name + ".tmp")
            tmp.write_text(text)
            tmp.rename(self.out / name)

    def fail(self, what, detail, kind="correctness"):
        self.res["failures"].append({"what": what, "kind": kind, "detail": str(detail)[:600]})
        self.emit("failure", what=what, kind=kind, detail=str(detail)[:600])
        self.log(f"FAILURE {what}: {str(detail)[:200]}")

    # cleanup ------------------------------------------------------------
    def mounts_under_root(self):
        """Every mount of any type whose mount point is the run root or inside it."""
        try:
            text = subprocess.run(["/sbin/mount"], capture_output=True, text=True, timeout=10).stdout
        except Exception:  # noqa: BLE001
            return ["<could not read the mount table>"]
        root = str(self.root)
        left = []
        for line in text.splitlines():
            if " on " not in line:
                continue
            mp = line.split(" on ", 1)[1].rsplit(" (", 1)[0]
            if mp == root or mp.startswith(root + "/") or mp.startswith("/private" + root + "/"):
                left.append(mp)
        return left

    def cleanup(self):
        """Unmounts, stops the server, verifies. Marked done only when it worked. SIGINT is
        ignored meanwhile so a second Ctrl-C cannot cut it short. Returns success."""
        if self.cleaned:
            return True
        old = signal.signal(signal.SIGINT, signal.SIG_IGN)
        try:
            ok = True
            try:
                p = subprocess.run([str(CLEANUP), "--root", str(self.root), "--keep-root"],
                                   timeout=CLEANUP_BUDGET_S + 20)
                ok = p.returncode == 0
            except Exception as e:  # noqa: BLE001
                ok = False
                self.res["cleanup_error"] = repr(e)
            if self.server and self.server.poll() is None:
                self.server.terminate()
                try:
                    self.server.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    self.server.kill()
            left = self.mounts_under_root()
            ok = ok and not left
            self.res["cleanup"] = {"ok": ok, "mounts_left": left}
            if ok:
                self.cleaned = True
            else:
                self.fail("cleanup", f"mounts left or cleanup error: {left} {self.res.get('cleanup_error', '')}", "cleanup")
            return ok
        finally:
            signal.signal(signal.SIGINT, old)

    # server / mounts ------------------------------------------------------
    def start_server(self):
        views = [f"nfs-{i}={self.root / 'pinned'}|{self.root / 'repo' / '.git' / 'worktrees' / f'n{i}'}"
                 for i in range(self.nviews)]
        views.append(f"probe={self.root / 'probesrc'}")
        ready = self.root / "server.ready"
        args = [str(BIN / "tpvfs"), "--ready-file", str(ready), "--stats-file", str(self.stats_file)]
        for v in views:
            args += ["--view", v]
        t0 = time.monotonic()
        self.server = subprocess.Popen(args, stdout=open(self.root / "server.log", "w"), stderr=subprocess.STDOUT)
        while not ready.exists():
            if self.server.poll() is not None:
                raise RuntimeError("server exited at start")
            if time.monotonic() - t0 > 20:
                raise RuntimeError("server did not become ready in 20 s")
            time.sleep(0.01)
        self.res["server_start_s"] = round(time.monotonic() - t0, 4)
        kv = dict(line.split("=", 1) for line in ready.read_text().split())
        self.port, self.token, self.pid = kv["port"], kv["token"], int(kv["pid"])
        self.res["server_nofile_soft_before_after_hard"] = kv.get("nofile")
        self.res["server_threads"] = kv.get("threads")
        lsof = subprocess.run(["lsof", "-nP", "-a", "-p", str(self.pid), "-iTCP"], capture_output=True, text=True).stdout
        self.res["listeners"] = lsof.strip().splitlines()
        bad = [x for x in self.res["listeners"][1:] if "LISTEN" in x and "127.0.0.1" not in x]
        if bad:
            raise RuntimeError(f"server listening beyond loopback: {bad}")
        self.log(f"server up on 127.0.0.1:{self.port} (pid {self.pid}), start {self.res['server_start_s']}s")

    def _read_stats(self):
        try:
            return json.loads(self.stats_file.read_text())
        except Exception:  # noqa: BLE001
            return None

    def server_snapshot(self):
        """A snapshot the server writes on SIGUSR1, waited for by sequence number. Never stale:
        there is no periodic writer. Returns None if the server does not answer in 3 s."""
        if not self.server or self.server.poll() is not None:
            return None
        prev = (self._read_stats() or {}).get("seq", 0)
        try:
            os.kill(self.pid, signal.SIGUSR1)
        except ProcessLookupError:
            return None
        t = time.monotonic()
        while time.monotonic() - t < 3:
            s = self._read_stats()
            if s and s.get("seq", 0) > prev and s.get("cause") == "signal":
                return s
            time.sleep(0.005)
        return None

    def mount(self, view: str, mp: Path, token=None):
        assert self.mode != "dry", "dry run must never mount"
        mp.mkdir(exist_ok=True)
        if REHEARSAL:
            src = self.root / ("probesrc" if view == "probe" else "pinned")
            try:
                shutil.copytree(src, mp, symlinks=True, dirs_exist_ok=True)
            except shutil.Error:
                pass  # rehearsal only: e.g. the mode 0 probe file cannot be copied
            self.mounted.append(mp)
            return subprocess.CompletedProcess([], 0, "", ""), 0.001
        opts = MOUNT_OPTS.format(p=self.port)
        t0 = time.monotonic()
        p = subprocess.run(["/sbin/mount_nfs", "-o", opts, f"127.0.0.1:/{token or self.token}/{view}", str(mp)],
                           capture_output=True, text=True, timeout=60)
        dt = time.monotonic() - t0
        if p.returncode == 0:
            self.mounted.append(mp)
        return p, dt

    def umount(self, mp: Path):
        if REHEARSAL:
            for child in mp.iterdir():
                if child.name != ".git":
                    shutil.rmtree(child) if child.is_dir() and not child.is_symlink() else child.unlink()
            return subprocess.CompletedProcess([], 0, "", ""), 0.001
        t0 = time.monotonic()
        p = subprocess.run(["/sbin/umount", str(mp)], capture_output=True, text=True, timeout=30)
        return p, time.monotonic() - t0

    def perm_check(self, mp: Path):
        """First read through a mount. A macOS Network Volumes prompt may appear here."""
        self.log("reading the first mounted view now. If a macOS permission window appeared, click Allow.")
        p = subprocess.Popen(["/bin/cat", str(mp / ".gitignore")], stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                             start_new_session=True)
        out, err, timed_out = communicate_probing(p, 120, 120, lambda: None)
        if timed_out:
            raise TimeoutError("no answer from macOS within 120 s while reading the first mount")
        if p.returncode != 0:
            msg = err.decode(errors="replace").strip()
            if "not permitted" in msg:
                raise PermissionBlocked(msg)
            raise RuntimeError(f"first read failed: {msg}")
        if out.decode() != FIRST_FILE_EXPECT:
            raise RuntimeError(f"first read returned unexpected content: {out[:80]!r}")
        self.log("first read through the mount works")

    # workloads --------------------------------------------------------------
    def views(self, arm):
        return [self.root / "plain" / f"p{i}" for i in range(self.nviews)] if arm == "plain" else \
               [self.root / "nfs" / f"n{i}" for i in range(self.nviews)]

    def make_specs(self, work, arm, tag):
        """(cmd, env, cwd) per view, and the build target dirs. All setup is untimed: fresh
        target directories are created here, before the timer."""
        specs, tgts = [], []
        for i, path in enumerate(self.views(arm)):
            if work == "status":
                specs.append((["git", "-C", str(path), "status", "--porcelain"], genv(), None))
            elif work == "scan":
                specs.append(([str(BIN / "tp-scan"), str(path)], genv(), None))
            else:
                tgt = self.root / "tgt" / f"{arm}{i}-{tag}"
                tgt.mkdir(parents=True)
                tgts.append(tgt)
                sub = ["build", "--release"] if work == "build" else ["check"]
                specs.append((["cargo", *sub, "--offline", "--locked"],
                              genv({"CARGO_TARGET_DIR": str(tgt), "CARGO_INCREMENTAL": "0"}), path))
        return specs, tgts

    def validate(self, work, arm, results, tgts):
        """Checks every child's outcome. Untimed. Never reports a timeout or non-zero rc as ok."""
        errs = []
        for i, r in enumerate(results):
            if r.not_run:
                errs.append(f"view {i}: not run (pass limit reached)")
                continue
            if r.timed_out:
                errs.append(f"view {i}: timeout")
                continue
            err = r.err.decode(errors="replace")
            if r.rc != 0:
                errs.append(f"view {i}: rc={r.rc} {err[:300]}")
                continue
            if work == "status":
                out = r.out.decode(errors="replace")
                if out.strip() or err.strip():
                    errs.append(f"view {i}: status not clean: {len(out.splitlines())} lines, first: {out[:200]!r}; "
                                f"stderr: {err[:300]!r}")
            elif work == "scan":
                if r.out.decode().strip() != self.scan_ref:
                    errs.append(f"view {i}: scan mismatch: {r.out.decode().strip()} != {self.scan_ref}")
            elif work == "build":
                exe = tgts[i] / "release" / "fixture-build"
                q = subprocess.run([str(exe)], capture_output=True, text=True, timeout=30)
                if q.stdout.strip() != self.meta["expected_output"]:
                    errs.append(f"view {i}: build output {q.stdout.strip()!r} != {self.meta['expected_output']!r}")
        return errs

    def run_pass(self, work, arm, mode):
        """One pass over the views. Timed window: first launch to last exit, nothing else."""
        tag = f"{mode}{int(time.monotonic() * 1000) % 10_000_000}"
        specs, tgts = self.make_specs(work, arm, tag)
        limit = PASS_LIMIT_S[work]
        capped = self.remaining() < limit
        if self.remaining() < 5:
            raise Stop("deadline", f"{self.remaining():.0f} s left of the total budget before a {work} pass")
        limit = min(limit, self.remaining())
        cpu0, ns0 = children_cpu_s(), nfsstat_now()
        snap0 = self.server_snapshot() if arm == "nfs" else None
        results, secs = run_group(specs, mode == "C", limit)
        cpu1, ns1 = children_cpu_s(), nfsstat_now()
        snap1 = self.server_snapshot() if arm == "nfs" else None
        errs = self.validate(work, arm, results, tgts)
        for t in tgts:
            shutil.rmtree(t, ignore_errors=True)  # untimed, identical in both arms
        timed_out = any(r.timed_out for r in results)
        pr = PassResult(seconds=secs, errs=errs, timed_out=timed_out, capped=capped, client_cpu_s=cpu1 - cpu0,
                        nfsstat=delta(ns0, ns1) if ns0 and ns1 else None, server=server_delta(snap0, snap1))
        if arm == "nfs" and (pr.nfsstat is None or pr.server is None):
            self.res["telemetry_missing"] += 1
        return pr

    def do_pass(self, work, arm, mode, label):
        """A pass plus the stop rules: any error, dirty status, checksum mismatch or timeout
        stops the WHOLE run (after recording it)."""
        pr = self.run_pass(work, arm, mode)
        self.emit("pass", work=work, mode=mode, arm=arm, label=label, seconds=round(pr.seconds, 3),
                  client_cpu_s=round(pr.client_cpu_s, 2), nfsstat=pr.nfsstat, server=pr.server,
                  timed_out=pr.timed_out)
        info = label.startswith("info-")  # ungated passes: kept apart from the gated workload's record
        for e in pr.errs:
            self.fail(f"{'info/' if info else ''}{work}/{mode}/{arm}/{label}", e,
                      "info" if info else ("timeout" if "timeout" in e or "not run" in e else "correctness"))
        if pr.timed_out:
            self.checkpoint()
            raise Stop("deadline" if getattr(pr, "capped", False) else "timeout",
                       f"{work} {mode} {arm} {label} hit its hard limit")
        if pr.errs:
            self.checkpoint()
            raise Stop("correctness", f"{work} {mode} {arm} {label}: {pr.errs[0][:200]}")
        return pr

    def assert_index_stat(self, arms):
        """After the warm-ups, every view's index must hold stat data, or status would measure a
        full rehash. Untimed. A failure stops the run as a correctness failure."""
        for arm in arms:
            for path in self.views(arm):
                p = run(["git", "-C", str(path), "ls-files", "--debug"], check=False, timeout=60)
                text = p.stdout.decode(errors="replace")
                total, zero = text.count("ctime:"), len(re.findall(r"ctime: 0:0\n", text))
                if p.returncode != 0 or total == 0 or zero:
                    self.fail(f"status/{arm}/index", f"{path.name}: {zero} of {total} index entries have no stat data")
                    self.checkpoint()
                    raise Stop("correctness", f"index of {path.name} has no stat data after the warm-ups")

    def project(self, work, mode, rec, n, w):
        """Printed after the first trial of each workload."""
        p, q = med(rec["plain"]), med(rec["nfs"])
        if not p or not q:
            return
        per_mode = (w + n) * (p + q)
        self.log(f"projection {work}: one {mode} round (plain {p:.2f}s + NFS {q:.2f}s), {w + n} rounds per mode "
                 f"= {per_mode:.0f} s per mode; {self.remaining():.0f} s of the total budget left")

    def measure(self, work, arms, label=None, trials=None, modes=("S", "C"), gated=True):
        """Warm-ups, then alternating trials, per mode. Stops the workload (recorded NOT MET,
        incomplete, never passing) on the futility and slow-pass rules."""
        n = trials if trials is not None else self.trials[work]
        w = self.warmups[work]
        name = label or work
        pre = "" if gated else "info-"  # ungated passes are recorded apart from the gated record
        out = {"trials": n, "warmups": w, "modes": {}, "gated": gated}
        self.res["workloads"][name] = out
        projected = False
        for mode in modes:
            rec = {"plain": [], "nfs": [], "first_pass": {}, "server": [], "client_cpu": {"plain": [], "nfs": []},
                   "nfsstat": {"plain": [], "nfs": []}}
            out["modes"][mode] = rec
            plain_seen = []
            for arm in arms:
                for k in range(w):
                    pr = self.do_pass(work, arm, mode, f"{pre}warmup{k}")
                    if k == 0:
                        rec["first_pass"][arm] = round(pr.seconds, 3)
                    if arm == "plain":
                        plain_seen.append(pr.seconds)
                    self.checkpoint()
            if work == "status" and gated:
                self.assert_index_stat(arms)
            for t in range(n):
                for arm in [a for a in (("plain", "nfs") if t % 2 == 0 else ("nfs", "plain")) if a in arms]:
                    pr = self.do_pass(work, arm, mode, f"{pre}trial{t}")
                    rec[arm].append(round(pr.seconds, 3))
                    rec["client_cpu"][arm].append(round(pr.client_cpu_s, 2))
                    rec["nfsstat"][arm].append(pr.nfsstat)
                    if arm == "plain":
                        plain_seen.append(pr.seconds)
                    else:
                        rec["server"].append(pr.server)
                        if plain_seen and pr.seconds > SLOW_FACTOR * med(plain_seen) + SLOW_PLUS_S:
                            out["stopped"] = (f"mode {mode}: one NFS pass took {pr.seconds:.1f} s, above 10x the plain "
                                              f"median ({med(plain_seen):.2f} s) + 2 s")
                            self.log(f"{name}: stopped, {out['stopped']}")
                            self.checkpoint()
                            return
                    self.checkpoint()
                self.log(f"{name} mode {mode} trial {t + 1}/{n}: plain={rec['plain'][-1] if rec['plain'] else '-'}s "
                         f"nfs={rec['nfs'][-1] if rec['nfs'] else '-'}s")
                if not projected and "nfs" in arms and rec["nfs"]:
                    projected = True
                    self.project(name, mode, rec, n, w)
                if gated and t == 2 and "nfs" in arms and len(rec["nfs"]) >= 3 and plain_seen:
                    lim = limit_time(work, med(plain_seen))
                    if med(rec["nfs"]) > FUTILITY_FACTOR * lim:
                        out["stopped"] = (f"mode {mode}: after the warm-ups and 3 trials the NFS median "
                                          f"{med(rec['nfs']):.2f} s is above 2x the limit ({lim:.2f} s)")
                        self.log(f"{name}: stopped, {out['stopped']}")
                        self.checkpoint()
                        return

    # preflight -----------------------------------------------------------------
    def single(self, cmd, cwd=None, env=None, limit=60):
        (r,), secs = run_group([(cmd, env or genv(), cwd)], False, min(limit, max(1, self.remaining())))
        return r, secs

    def preflight(self, diag=False, project=False):
        """Must pass before anything is timed: status #1 clean, status #2 at most 3x the plain
        single-view time, zero open failures, no errors besides NOENT. In a full run it also
        projects whether the whole sample fits the budget, and stops BEFORE starting if not."""
        mp, pp = self.root / "nfs" / "n0", self.root / "plain" / "p0"
        pf = {"reasons": [], "plain_status_s": [], "nfs_status_s": [], "nfsstat": []}
        self.res["preflight"] = pf
        d = self.res.setdefault("diag", {})

        def classify(label, r, secs):
            out, err = r.out.decode(errors="replace"), r.err.decode(errors="replace")
            if r.timed_out:
                pf["reasons"].append(f"{label}: timeout")
            elif r.rc != 0:
                pf["reasons"].append(f"{label}: rc={r.rc} {err[:200]}")
            elif out.strip() or err.strip():
                pf["reasons"].append(f"{label}: not clean ({len(out.splitlines())} lines; stderr {err[:200]!r})")
            return not (r.timed_out or r.rc != 0 or out.strip() or err.strip())

        status_cmd = lambda path: ["git", "-C", str(path), "status", "--porcelain"]  # noqa: E731
        plain_times = []
        for k in range(3):
            r, secs = self.single(status_cmd(pp), limit=30)
            classify(f"plain status {k + 1}", r, secs)
            plain_times.append(round(secs, 3))
        pf["plain_status_s"] = plain_times
        plain_med = med(plain_times)
        # NFS status #1 (index without stat data: the first refresh) and #2 (warm)
        runs = []
        for k in range(2):
            ns0 = nfsstat_now()
            env = genv({"GIT_TRACE2_PERF": str(self.out / "git-trace2-perf.txt")}) if k == 0 else genv()
            sampled = []
            if k == 0 and diag:
                p = subprocess.Popen(status_cmd(mp), env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                     start_new_session=True)
                t0 = time.monotonic()

                def start_sample():
                    sampled.append(subprocess.Popen(
                        ["sample", str(self.pid), "10", "-file", str(self.out / "server-sample.txt")],
                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
                out, err, timed_out = communicate_probing(p, 15, 30, start_sample)
                secs = time.monotonic() - t0
                r = Proc(p.returncode if p.returncode is not None else -9, out, err, timed_out)
                for sp in sampled:
                    try:
                        sp.wait(timeout=15)
                    except subprocess.TimeoutExpired:
                        sp.kill()
            else:
                r, secs = self.single(status_cmd(mp), env=env, limit=30)
            ns1 = nfsstat_now()
            ok = classify(f"nfs status {k + 1}", r, secs)
            runs.append({"which": k + 1, "seconds": round(secs, 3), "clean": ok, "rc": r.rc, "timed_out": r.timed_out,
                         "stderr": r.err.decode(errors="replace")[:1000],
                         "lines": len(r.out.decode(errors="replace").splitlines()),
                         "sampled_server": bool(sampled), "nfsstat": delta(ns0, ns1) if ns0 and ns1 else None})
            pf["nfs_status_s"].append(round(secs, 3))
            if not ok:
                break
        d["status_runs"] = runs
        if len(runs) == 2 and runs[1]["clean"] and runs[1]["seconds"] > PREFLIGHT_STATUS2_FACTOR * plain_med:
            pf["reasons"].append(f"nfs status 2 took {runs[1]['seconds']} s, above 3x the plain single-view "
                                 f"median ({plain_med:.3f} s)")
        snap = self.server_snapshot()
        pf["server_snapshot"] = snap
        if snap is None:
            pf["reasons"].append("no synchronous server snapshot")
        else:
            h = snap.get("handler", {})
            if h.get("fd_open_failures", 0) or h.get("fd_budget_refusals", 0):
                pf["reasons"].append(f"descriptor trouble: open failures {h.get('fd_open_failures')}, "
                                     f"budget refusals {h.get('fd_budget_refusals')}")
            bad = {k: v for k, v in h.get("errors", {}).items() if not k.endswith("NFS3ERR_NOENT")}
            if bad:
                pf["reasons"].append(f"errors besides NOENT: {bad}")
            if any(v.get("errors") for v in snap.get("dispatch", {}).values()):
                pf["reasons"].append("RPC-level dispatch errors")
        # the index must now hold stat data
        p = run(["git", "-C", str(mp), "ls-files", "--debug"], check=False, timeout=60)
        txt = p.stdout.decode(errors="replace")
        if p.returncode != 0 or not txt.count("ctime:") or re.search(r"ctime: 0:0\n", txt):
            pf["reasons"].append("index has no stat data after status 1")
        if project and not pf["reasons"]:
            self.project_budget(pf, mp, pp)
        pf["pass"] = not pf["reasons"]
        self.emit("preflight", **{k: v for k, v in pf.items() if k != "server_snapshot"})
        self.log(f"preflight: {'PASS' if pf['pass'] else 'FAIL: ' + '; '.join(pf['reasons'])}")
        self.checkpoint()
        if not pf["pass"]:
            raise Stop("preflight", "; ".join(pf["reasons"]))

    def project_budget(self, pf, mp, pp):
        """Times one warm single-view scan and build on both arms and projects the whole sample.
        Stops before starting if the projection cannot fit the remaining budget."""
        est = {}
        for work in ("scan", "build"):
            for arm, path in (("nfs", mp), ("plain", pp)):
                times = []
                for rep in range(2):
                    specs, tgts = self.make_specs_single(work, arm, path, f"pre{rep}")
                    (r,), secs = run_group(specs, False, min(PASS_LIMIT_S[work], max(1, self.remaining())))
                    for t in tgts:
                        shutil.rmtree(t, ignore_errors=True)
                    if r.timed_out or r.rc != 0:
                        pf["reasons"].append(f"preflight {work} {arm}: rc={r.rc} timed_out={r.timed_out}")
                        return
                    times.append(secs)
                est[(work, arm)] = times[-1]  # the second, warm one
        stat2 = pf["nfs_status_s"][-1]
        est[("status", "nfs")] = stat2
        est[("status", "plain")] = med(pf["plain_status_s"])
        total, parts = 0.0, {}
        for work in ("status", "scan", "build"):
            per_round = self.nviews * (est[(work, "nfs")] + est[(work, "plain")])
            rounds = 2 * (self.warmups[work] + self.trials[work])  # S and C, conservatively equal cost
            parts[work] = round(per_round * rounds, 1)
            total += per_round * rounds
        pf["projection_s"] = {"parts": parts, "total": round(total, 1), "remaining_budget_s": round(self.remaining(), 1),
                              "single_view_s": {f"{k[0]}/{k[1]}": round(v, 3) for k, v in est.items()}}
        self.log(f"projection of the full sample: {parts} = {total:.0f} s; {self.remaining():.0f} s of budget left "
                 f"(conservative: C costs as much as S)")
        if total > self.remaining() - 120:  # keep 2 minutes for the informational arms' skip logic and probes
            pf["reasons"].append(f"the full sample is projected at {total:.0f} s but only {self.remaining():.0f} s "
                                 f"of budget remain (a budget decision, not a result)")

    def make_specs_single(self, work, arm, path, tag):
        tgts, tgt = [], None
        if work in ("build", "check"):
            tgt = self.root / "tgt" / f"{arm}-single-{tag}"
            tgt.mkdir(parents=True)
            tgts.append(tgt)
        if work == "scan":
            spec = ([str(BIN / "tp-scan"), str(path)], genv(), None)
        else:
            sub = ["build", "--release"] if work == "build" else ["check"]
            spec = (["cargo", *sub, "--offline", "--locked"],
                    genv({"CARGO_TARGET_DIR": str(tgt), "CARGO_INCREMENTAL": "0"}), path)
        return [spec], tgts

    # informational arms ------------------------------------------------------------
    def info_pass(self, key, work, label, need_s):
        """One ungated NFS-only pass, if the budget allows. Never compared with a cold-APFS
        baseline: it does not exist."""
        if self.remaining() < need_s:
            self.res["info"][key] = {"skipped": f"budget: {self.remaining():.0f} s left, needs about {need_s:.0f} s"}
            self.log(f"informational {key}: skipped, not enough budget")
            return
        pr = self.do_pass(work, "nfs", "S", label)
        self.res["info"][key] = {"seconds": round(pr.seconds, 3), "client_cpu_s": round(pr.client_cpu_s, 2),
                                 "nfsstat": pr.nfsstat, "server": pr.server,
                                 "note": "informational, ungated, NFS arm only, mode S"}
        self.log(f"informational {key}: {pr.seconds:.2f} s")
        self.checkpoint()

    def informational(self):
        if self.remaining() < 60:
            self.res["info"]["all"] = {"skipped": "budget"}
            return
        self.log("== informational arms (ungated)")
        # cargo check: a low-CPU build, S mode, both arms
        try:
            if self.remaining() > 90:
                self.measure("check", ("plain", "nfs"), label="check_info", trials=3, modes=("S",), gated=False)
            else:
                self.res["info"]["cargo_check"] = {"skipped": "budget"}
        except Stop:
            raise
        # cold client: remount the same server and source (indexes already refreshed)
        if self.remaining() > 40:
            self.unmount_all()
            for i in range(self.nviews):
                p, _ = self.mount(f"nfs-{i}", self.root / "nfs" / f"n{i}")
                if p.returncode != 0:
                    raise RuntimeError(f"remount nfs-{i} failed: {p.stderr}")
            self.info_pass("cold_client_status", "status", "info-cold", 20)
            self.info_pass("cold_client_scan", "scan", "info-cold", 40)
        else:
            self.res["info"]["cold_client"] = {"skipped": "budget"}
        # attribute-cache expiry revisits after 65 s idle
        for key, work, need in (("after_idle_status", "status", 85), ("after_idle_scan", "scan", 105)):
            if self.remaining() > need:
                self.log(f"idle {IDLE_S} s for attribute-cache expiry ({key})")
                end = time.monotonic() + IDLE_S
                while time.monotonic() < end:
                    time.sleep(1)
                self.info_pass(key, work, "info-idle", 20)
            else:
                self.res["info"][key] = {"skipped": "budget"}

    # semantics probes (unchanged from the first run) ------------------------
    def make_probe_src(self):
        d = self.root / "probesrc"
        d.mkdir()
        (d / "a.txt").write_text("hello\n")
        (d / "empty").write_bytes(b"")
        (d / "one").write_bytes(b"x")
        (d / "big").write_bytes(os.urandom(1 << 20))
        (d / "exec.sh").write_text("#!/bin/sh\necho ran\n")
        for name, mode in (("m0644", 0o644), ("m0755", 0o755), ("m0600", 0o600), ("m0444", 0o444), ("m0000", 0)):
            (d / name).write_text(name)
            os.chmod(d / name, mode)
        os.chmod(d / "exec.sh", 0o755)
        os.symlink("a.txt", d / "link_rel")
        os.symlink(str(d / "a.txt"), d / "link_abs")
        os.symlink("nowhere", d / "link_dangling")
        os.symlink("sub", d / "link_dir")
        (d / "sub").mkdir()
        (d / "sub" / "inner").write_text("inner\n")
        os.link(d / "a.txt", d / "hard_a")
        (d / "café_nfc.txt").write_text("nfc")
        (d / "nfd_é.txt").write_text("nfd")
        (d / ("n" * 255)).write_text("long")
        with open(d / "sparse", "wb") as f:
            f.truncate(5 * (1 << 30))
            f.seek(5 * (1 << 30) - 16)
            f.write(b"END-OF-SPARSE!!\n")
        subprocess.run(["xattr", "-w", "com.apple.treepool.test", "v1", str(d / "a.txt")], check=False)
        os.utime(d / "a.txt", (1_700_000_000, 1_700_000_123))

    def probes(self):
        src, mnt = self.root / "probesrc", self.root / "mnt-probe"
        p, _dt = self.mount("probe", mnt)
        if p.returncode != 0:
            self.fail("probe-mount", p.stderr)
            return
        r = self.res["probes"]

        def rec(name, fn):
            try:
                r[name] = fn()
            except Exception as e:  # noqa: BLE001
                r[name] = f"EXC {type(e).__name__}: {e}"
            self.emit("probe", name=name, result=r[name])

        def errno_of(fn):
            try:
                fn()
                return "ok"
            except OSError as e:
                return f"errno {e.errno} ({os.strerror(e.errno)})"

        def st(path):
            s = os.lstat(path)
            return {"mode": oct(s.st_mode), "nlink": s.st_nlink, "size": s.st_size, "uid": s.st_uid,
                    "mtime": s.st_mtime, "atime": s.st_atime, "ctime": s.st_ctime, "blocks": s.st_blocks}

        def diff(a, b, skip=()):
            return {k: (a[k], b[k]) for k in a if k not in skip and a[k] != b[k]}

        import fcntl
        import mmap
        rec("listing_equal", lambda: sorted(os.listdir(src)) == sorted(os.listdir(mnt)))
        rec("listing_only_in_src", lambda: sorted(set(os.listdir(src)) - set(os.listdir(mnt))))
        rec("listing_only_in_mount", lambda: sorted(set(os.listdir(mnt)) - set(os.listdir(src))))
        rec("modes", lambda: {n: diff(st(src / n), st(mnt / n), skip=("atime", "ctime", "mtime", "blocks")) or "same"
                              for n in ("m0644", "m0755", "m0600", "m0444", "m0000", "a.txt", "sub", "empty", "one")})
        rec("times_a_txt_src_vs_mount", lambda: diff(st(src / "a.txt"), st(mnt / "a.txt")) or "same")
        rec("mtime_ns_on_mount", lambda: os.lstat(mnt / "a.txt").st_mtime_ns)
        rec("exec_bit_runs_script", lambda: subprocess.run([str(mnt / "exec.sh")], capture_output=True, text=True).stdout.strip())
        rec("read_m0000_mount", lambda: errno_of(lambda: open(mnt / "m0000").read()))
        rec("read_m0000_src", lambda: errno_of(lambda: open(src / "m0000").read()))
        rec("read_m0600", lambda: open(mnt / "m0600").read())
        rec("symlink_readlinks_src_vs_mount", lambda: {n: (os.readlink(src / n), os.readlink(mnt / n)) for n in
                                                      ("link_rel", "link_abs", "link_dangling", "link_dir")})
        rec("symlink_follow_rel", lambda: open(mnt / "link_rel").read())
        rec("symlink_follow_abs_leaves_mount", lambda: open(mnt / "link_abs").read())
        rec("symlink_dangling_open", lambda: errno_of(lambda: open(mnt / "link_dangling")))
        rec("symlink_dir_listing", lambda: os.listdir(mnt / "link_dir"))
        rec("hardlink_nlink_and_same_ino", lambda: (os.lstat(mnt / "a.txt").st_nlink, os.lstat(mnt / "a.txt").st_ino == os.lstat(mnt / "hard_a").st_ino))
        rec("case_lookup_A.TXT_mount", lambda: errno_of(lambda: os.lstat(mnt / "A.TXT")))
        rec("case_lookup_A.TXT_src", lambda: errno_of(lambda: os.lstat(src / "A.TXT")))
        rec("case_listing_preserves", lambda: [n for n in os.listdir(mnt) if n.lower() == "a.txt"])
        rec("case_create_variant", lambda: errno_of(lambda: open(mnt / "A.TXT", "x")))
        rec("unicode_names_listed", lambda: sorted(n for n in os.listdir(mnt) if "caf" in n or "nfd" in n))
        rec("unicode_nfc_looked_up_as_nfd_mount", lambda: errno_of(lambda: os.lstat(mnt / "café_nfc.txt")))
        rec("unicode_nfc_looked_up_as_nfd_src", lambda: errno_of(lambda: os.lstat(src / "café_nfc.txt")))
        rec("unicode_nfd_looked_up_as_nfc_mount", lambda: errno_of(lambda: os.lstat(mnt / "nfd_é.txt")))
        rec("long_name_255", lambda: open(mnt / ("n" * 255)).read())
        rec("empty_file", lambda: (os.lstat(mnt / "empty").st_size, open(mnt / "empty", "rb").read()))
        rec("big_file_hash_equal", lambda: hashlib.sha256(open(src / "big", "rb").read()).hexdigest() == hashlib.sha256(open(mnt / "big", "rb").read()).hexdigest())
        rec("sparse_5GiB_tail_read", lambda: (os.lstat(mnt / "sparse").st_size, (lambda f: (f.seek(5 * (1 << 30) - 16), f.read(16))[1])(open(mnt / "sparse", "rb"))))

        def do_mmap():
            with open(mnt / "big", "rb") as f:
                m = mmap.mmap(f.fileno(), 0, prot=mmap.PROT_READ)
                return m[:16] == open(src / "big", "rb").read(16)
        rec("mmap_read", do_mmap)
        rec("flock_shared", lambda: errno_of(lambda: fcntl.flock(open(mnt / "a.txt"), fcntl.LOCK_SH | fcntl.LOCK_NB)))
        rec("fcntl_lock_shared", lambda: errno_of(lambda: fcntl.lockf(open(mnt / "a.txt"), fcntl.LOCK_SH | fcntl.LOCK_NB)))
        rec("xattr_list_src", lambda: sorted(os.listxattr(src / "a.txt")))
        rec("xattr_list_mount", lambda: sorted(os.listxattr(mnt / "a.txt")))
        rec("statvfs", lambda: {k: getattr(os.statvfs(mnt), k) for k in ("f_bsize", "f_blocks", "f_files")})
        rec("ino_stable_two_stats", lambda: os.lstat(mnt / "a.txt").st_ino == os.lstat(mnt / "a.txt").st_ino)
        rec("ino_same_as_src", lambda: os.lstat(mnt / "a.txt").st_ino == os.lstat(src / "a.txt").st_ino)
        rec("ro_create", lambda: errno_of(lambda: open(mnt / "new", "x")))
        rec("ro_write_existing", lambda: errno_of(lambda: open(mnt / "a.txt", "r+b")))
        rec("ro_unlink", lambda: errno_of(lambda: os.unlink(mnt / "a.txt")))
        rec("ro_rename", lambda: errno_of(lambda: os.rename(mnt / "a.txt", mnt / "b.txt")))
        rec("ro_mkdir", lambda: errno_of(lambda: os.mkdir(mnt / "d")))
        rec("ro_chmod", lambda: errno_of(lambda: os.chmod(mnt / "a.txt", 0o600)))
        rec("ro_truncate", lambda: errno_of(lambda: os.truncate(mnt / "a.txt", 0)))
        rec("ro_symlink", lambda: errno_of(lambda: os.symlink("x", mnt / "s")))
        rec("ro_hardlink", lambda: errno_of(lambda: os.link(mnt / "a.txt", mnt / "h")))
        rec("source_untouched", lambda: open(src / "a.txt").read() == "hello\n")
        rec("wrong_token_mount", self._wrong_token)
        rec("listener_addresses", lambda: subprocess.run(["lsof", "-nP", "-a", "-p", str(self.pid), "-iTCP"], capture_output=True, text=True).stdout.strip().splitlines())
        pu, _ = self.umount(mnt)
        if pu.returncode == 0:
            self.mounted.remove(mnt)
        else:
            self.fail("probe-umount", pu.stderr)

    def _wrong_token(self):
        mp = self.root / "mnt-wrong"
        p, _ = self.mount("probe", mp, token="0" * 32)
        if p.returncode == 0:
            self.umount(mp)
            return "MOUNTED WITH WRONG TOKEN"
        return f"refused: {p.stderr.strip()[:160]}"


    # flows ----------------------------------------------------------------
    def prepare(self):
        r = self.res
        r["versions"] = self.meta["versions"]
        r["mount_options"] = MOUNT_OPTS
        for p in (RUSTUP_HOME, CARGO_HOME):
            if not p.exists():
                raise RuntimeError(f"{p} does not exist: this harness never installs or downloads a toolchain")
        soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
        dirty = run(["git", "-C", str(VFS), "status", "--porcelain", "--", "."], check=False).stdout.decode().strip()
        r["provenance"] = {
            "harness_ulimit_n": [soft, hard],
            "revision": run(["git", "-C", str(VFS), "rev-parse", "HEAD"], check=False).stdout.decode().strip(),
            "vfs_dirty": bool(dirty),
            "tpvfs_sha256": sha256_file(BIN / "tpvfs"), "tp_scan_sha256": sha256_file(BIN / "tp-scan"),
            "rehearsal": REHEARSAL, "mount_options": MOUNT_OPTS, "home": str(ISO_HOME), "rustup_home": str(RUSTUP_HOME),
            "cargo_home": str(CARGO_HOME), "toolchain": TOOLCHAIN,
            "limits": {"pass_s": PASS_LIMIT_S, "total_budget_s": TOTAL_BUDGET_S, "cleanup_budget_s": CLEANUP_BUDGET_S,
                       "futility_factor": FUTILITY_FACTOR, "slow": [SLOW_FACTOR, SLOW_PLUS_S],
                       "preflight_status2_factor": PREFLIGHT_STATUS2_FACTOR},
        }
        self.make_probe_src()
        self.start_server()
        ref = subprocess.run([str(BIN / "tp-scan"), str(self.root / "pinned")], capture_output=True, text=True, env=genv())
        self.scan_ref = ref.stdout.strip()
        r["scan_reference"] = self.scan_ref
        self.emit("meta", **self.meta, provenance=r["provenance"])

    def mount_views(self, first_only=False):
        times = []
        for i in range(1 if first_only else self.nviews):
            p, dt = self.mount(f"nfs-{i}", self.root / "nfs" / f"n{i}")
            if p.returncode != 0:
                raise RuntimeError(f"mount nfs-{i} failed rc={p.returncode}: {p.stderr.strip()}")
            times.append(round(dt, 4))
            if i == 0:
                self.log(f"mounted view 0 in {dt:.3f}s")
                self.perm_check(self.root / "nfs" / "n0")
        self.res["mount"]["mount_s_each"] = times
        self.res["mount"]["mount_s_median"] = round(statistics.median(times), 4)
        self.log(f"mounted {len(times)} view(s); mount time median {self.res['mount']['mount_s_median']}s")

    def unmount_all(self):
        utimes = []
        for mp in list(self.mounted):
            p, dt = self.umount(mp)
            if p.returncode == 0:
                self.mounted.remove(mp)
                utimes.append(round(dt, 4))
            else:
                self.fail("umount", p.stderr, "cleanup")
        self.res["mount"]["umount_s_each"] = utimes

    def run_full(self):
        self.prepare()
        self.mount_views()
        self.res["view_git_file"] = (self.root / "nfs" / "n0" / ".git").read_text().strip()
        self.preflight(project=True)
        for work in ("status", "scan", "build"):
            self.log(f"== {work}")
            self.measure(work, ("plain", "nfs"))
        self.informational()
        if self.remaining() > 45:
            self.log("== semantic probes")
            try:
                self.probes()
            except Exception as e:  # noqa: BLE001  probes are findings; they must not discard the measurements
                self.fail("probes", f"{type(e).__name__}: {e}", "probe")
        else:
            self.res["probes_skipped"] = "budget"
        self.unmount_all()

    def run_probe_only(self):
        self.prepare()
        self.mount_views(first_only=True)
        mp = self.root / "nfs" / "n0"
        self.res["view_git_file"] = (mp / ".git").read_text().strip()
        s = run(["git", "-C", str(mp), "status", "--porcelain"], check=False)
        self.res["probe_git_status"] = {"rc": s.returncode, "stdout": s.stdout.decode()[:200], "stderr": s.stderr.decode()[:200]}
        if s.returncode != 0 or s.stdout.strip():
            self.fail("probe/git-status", self.res["probe_git_status"])
        sc = run([str(BIN / "tp-scan"), str(mp)], check=False)
        self.res["probe_scan"] = sc.stdout.decode().strip()
        if self.res["probe_scan"] != self.scan_ref:
            self.fail("probe/scan", f"{self.res['probe_scan']} != {self.scan_ref}")
        self.log(f"probe: git status rc={s.returncode} clean={not s.stdout.strip()}; "
                 f"scan matches reference={self.res['probe_scan'] == self.scan_ref}")
        self.unmount_all()

    def run_dry(self):
        self.prepare()
        self.log("dry run: server started and checked, no mounts. Measuring the plain-Git arm only.")
        est = 0.0
        for work in ("status", "scan", "build"):
            self.log(f"== {work} (plain arm, 1 trial)")
            self.measure(work, ("plain",))
            for mode in ("S", "C"):
                est += self.res["workloads"][work]["modes"][mode]["plain"][0] * (FULL_WARMUPS[work] + FULL_TRIALS[work])
        # The dry run cannot see the NFS arm, so this is only a floor for the plain arm's share.
        self.res["estimate_minutes_plain_arm_only"] = round(est / 60, 1)
        self.res["disk_mb"] = round(sum(f.stat().st_blocks * 512 for f in self.root.rglob("*")
                                        if f.is_file() and not f.is_symlink()) / 1e6)
        self.log(f"plain arm alone would take about {est / 60:.1f} min of the 15 min budget; "
                 f"disk in use now {self.res['disk_mb']} MB. The NFS arm is not included.")

    def run_diagnose(self):
        """The preflight alone, on one view, with tracing. Bounded to 180 s after setup."""
        d = self.res.setdefault("diag", {})
        d["harness_ulimit_n"] = list(resource.getrlimit(resource.RLIMIT_NOFILE))
        d["kern_maxfilesperproc"] = run(["sysctl", "-n", "kern.maxfilesperproc"], check=False).stdout.decode().strip()
        d["launchctl_maxfiles"] = run(["launchctl", "limit", "maxfiles"], check=False).stdout.decode().strip()
        d["cpus"] = os.cpu_count()
        self.prepare()
        d["server_nofile"] = self.res.get("server_nofile_soft_before_after_hard")
        d["server_threads"] = self.res.get("server_threads")
        d["nfsstat_before"] = nfsstat_now()
        self.mount_views(first_only=True)
        try:
            self.preflight(diag=True)
        finally:
            d["server_stats"] = self.server_snapshot()
            d["nfsstat_after"] = nfsstat_now()
            self.unmount_all()

    def main(self):
        {"full": self.run_full, "probe": self.run_probe_only, "dry": self.run_dry, "diag": self.run_diagnose}[self.mode]()

    def finish(self, status):
        self.res["status"] = status
        (self.out / "results.json").write_text(dumps(self.res, indent=1))
        (self.out / "summary.md").write_text(summarize(self.res))


# --------------------------------------------------------------------- summary ---

def complete(w):
    return all(len(w["modes"].get(m, {}).get("nfs", [])) == len(w["modes"].get(m, {}).get("plain", [])) == w["trials"]
               for m in ("S", "C"))


def verdict(res, work):
    """MET or NOT MET only for a complete workload, judged on medians in BOTH modes, with zero
    failures. Stopped workloads and correctness failures are NOT MET. Anything unfinished is
    INCOMPLETE, never a verdict. Returns None if the workload has no NFS data."""
    w = res["workloads"].get(work)
    if not w:
        return None
    has_nfs = any(w["modes"].get(m, {}).get("nfs") for m in ("S", "C"))
    if not has_nfs and not w.get("stopped"):
        return None
    fails = [f for f in res["failures"] if f["what"].startswith(work + "/") and "/info-" not in f["what"]]
    if w.get("stopped"):
        return f"NOT MET (stopped: {w['stopped']})"
    if fails:
        return "NOT MET (correctness failure)"
    if not complete(w):
        return "INCOMPLETE (not a verdict)"
    for m in ("S", "C"):
        r = w["modes"][m]
        if med(r["nfs"]) > limit_time(work, med(r["plain"])):
            return "NOT MET"
    return "MET"


def summarize_diag(res) -> str:
    d, pf = res.get("diag", {}), res.get("preflight", {})
    L = ["# V.1 diagnose run (the preflight alone)\n",
         f"Result: **{'PASS' if pf.get('pass') else 'FAIL'}**" + ("" if pf.get("pass") else f": {'; '.join(pf.get('reasons', ['did not complete']))}"),
         "", "Criteria: status 1 clean; status 2 at most 3x the plain single-view time; zero open failures; no errors besides NOENT.",
         "Setup: " + ", ".join(f"{k} {x}" for k, x in res.get("versions", {}).items()) + "\n"]
    L.append(f"- plain single-view `git status` (3 runs, s): {pf.get('plain_status_s')}; NFS status 1 and 2 (s): {pf.get('nfs_status_s')}")
    L.append(f"- harness `ulimit -n`: {d.get('harness_ulimit_n')}; kern.maxfilesperproc: {d.get('kern_maxfilesperproc')}")
    L.append(f"- server RLIMIT_NOFILE soft before, after, hard: {d.get('server_nofile')}; runtime threads: {d.get('server_threads')}; CPUs: {d.get('cpus')}")
    for r in d.get("status_runs", []):
        L.append(f"- NFS git status #{r['which']}: {r['seconds']} s, rc {r['rc']}, clean {r['clean']}, timed out {r['timed_out']}, "
                 f"{r['lines']} output lines, server sampled: {r['sampled_server']}; client RPC delta: {r.get('nfsstat')}")
        if r["stderr"].strip():
            L.append(f"  - stderr: {r['stderr'][:600]!r}")
    st = d.get("server_stats")
    if isinstance(st, dict):
        L.append(f"\n## Server (synchronous snapshot seq {st['seq']}, cause {st['cause']})\n")
        L.append("Per-RPC rows are counted at dispatch (decoded requests, time to reply buffer). Handler rows are file-system method "
                 "calls and do not include decoding, dispatch or the socket; the two are not the same thing.\n")
        L.append("| RPC | count | mean us (dispatch) |\n|---|---|---|")
        for k, o in st.get("dispatch", {}).items():
            L.append(f"| {k} | {o['count']} | {o['mean_us']} |")
        L.append("\n| handler method | count | mean us (handler only) |\n|---|---|---|")
        for k, o in st["handler"]["ops"].items():
            L.append(f"| {k} | {o['count']} | {o['mean_us']} |")
        h = st["handler"]
        L.append(f"\nHandler errors by NFS status: {h['errors'] or 'none'}. File-open failures: {h['fd_open_failures']} "
                 f"(last errno {h['fd_last_errno']}). Cache clears after EMFILE: {h['fd_cache_clears']}. Budget refusals: {h['fd_budget_refusals']}. "
                 f"Server CPU user {st['rusage']['user_s']} s, system {st['rusage']['system_s']} s, peak RSS {st['rusage']['maxrss_bytes'] / 1e6:.1f} MB.")
    L.append("\nThe `nfsstat -c` counters are machine-wide: any other NFS client activity in the window is included.")
    L.append("Files here: `git-trace2-perf.txt` (Git's timing of status 1), `server-sample.txt` (10 s `sample` of the server, only if status 1 ran over 15 s), `results.json`.")
    if res.get("aborted"):
        L.append(f"\n**Run stopped:** {res['aborted']}")
    L.append(f"\nFailures: {res['failures']}")
    L.append(f"Cleanup: {res.get('cleanup')}")
    return "\n".join(L) + "\n"


def summarize(res) -> str:
    if res.get("mode") == "diag":
        return summarize_diag(res)
    L = []
    mode = res["mode"]
    v = res.get("versions", {})
    rehearsal = bool(res.get("rehearsal"))
    if rehearsal:
        L.append("# REHEARSAL: no NFS mount was used, numbers mean nothing about NFS\n")
        L.append("The \"NFS\" arm in this file is a plain copy of the tree on APFS. Verdicts, ratios and the decision-rule inputs are suppressed.\n")
    L.append(f"# V.1 run summary ({mode}, status: {res.get('status')})\n")
    L.append("Targets are fixed in docs/gates/vfs-v1-targets.md and were not changed (scan: the owner's 250 ms floor, docs/brief.md). "
             "Soft mounts were used; the production decision is a hard mount (measured in V.3). Every number below is measured on this "
             "machine unless marked otherwise.\n")
    L.append("Setup: " + ", ".join(f"{k} {x}" for k, x in v.items()) + f". Fixture commit {res['meta']['commit'][:12]}, "
             f"{res['meta']['tracked_files']} tracked files, {res['meta']['pinned_bytes']} bytes.")
    pv = res.get("provenance")
    if pv:
        L.append(f"Provenance: revision {pv['revision'][:12]}{' (dirty)' if pv['vfs_dirty'] else ''}, tpvfs {pv['tpvfs_sha256'][:12]}, "
                 f"tp-scan {pv['tp_scan_sha256'][:12]}, harness ulimit -n {pv['harness_ulimit_n']}, server nofile (before, after, hard) "
                 f"{res.get('server_nofile_soft_before_after_hard')}, isolated HOME {pv['home']}, mount options `{pv['mount_options']}`.\n")
    pf = res.get("preflight")
    if pf:
        L.append(f"Preflight: **{'PASS' if pf.get('pass') else 'FAIL'}**; plain single-view status {pf.get('plain_status_s')} s, NFS status 1 and 2 "
                 f"{pf.get('nfs_status_s')} s. Projection: {pf.get('projection_s')}\n")
    verdicts = {}
    rows = []
    for work in ("status", "scan", "build"):
        w = res["workloads"].get(work)
        if not w:
            continue
        for m in ("S", "C"):
            r = w["modes"].get(m)
            if not r or not r["plain"]:
                continue
            p, n = r["plain"], r["nfs"]
            lim = limit_time(work, med(p))
            if n:
                ratio = med(n) / med(p)
                ok = med(n) <= lim
                rows.append(f"| {work} | {m} | {len(p)}/{len(n)} of {w['trials']} | {med(p):.3f} ({min(p):.3f}-{max(p):.3f}) | "
                            f"{med(n):.3f} ({min(n):.3f}-{max(n):.3f}) | {ratio:.2f}x | {min(n) / max(p):.2f} to {max(n) / min(p):.2f} | "
                            f"{lim:.3f} s | {'yes' if ok else 'NO'} |")
            else:
                rows.append(f"| {work} | {m} | {len(p)}/0 of {w['trials']} | {med(p):.3f} ({min(p):.3f}-{max(p):.3f}) | (not run) | | | {lim:.3f} s | |")
        vd = verdict(res, work)
        if vd:
            verdicts[work] = vd
    if rehearsal:
        verdicts, rows = {}, []  # no ratios, no limits, no verdicts: they would look like results
    if rows:
        L.append("| Workload | Mode | Trials plain/NFS | Plain median (min-max) s | NFS median (min-max) s | Ratio | Ratio range | Limit | Within limit |")
        L.append("|---|---|---|---|---|---|---|---|---|")
        L.extend(rows)
    if verdicts:
        L.append("\n## Result per target\n")
        for work, vd in verdicts.items():
            L.append(f"- {work}: **{vd}** (limit {LIMITS[work]}x, {LIMIT_NOTE[work]}). A target is met only if both the sequential (S) and "
                     "concurrent (C) medians are within the limit over the full set of trials and no trial failed. INCOMPLETE means the run "
                     "stopped before every trial ran.")
        all_met = len(verdicts) == 3 and all(x == "MET" for x in verdicts.values())
        gated_fails = [f for f in res["failures"] if f.get("kind") != "info" and "/info-" not in f["what"]
                       and not f["what"].startswith("info/")]
        tel = res.get("telemetry_missing", 0) == 0
        L.append("\nPlain-language result: " + "; ".join(f"{k} {vd.lower()}" for k, vd in verdicts.items())
                 + ". Targets were not tuned. A miss is a result.")
        L.append(f"Decision-rule inputs (the orchestrator applies the rule): all three met in both modes: {'yes' if all_met else 'no'}; "
                 f"gated failures: {len(gated_fails)}; informational failures: {len(res['failures']) - len(gated_fails)}; telemetry complete: {'yes' if tel else f'NO, {res.get('telemetry_missing')} NFS passes lack a counter snapshot'}.")
    if res.get("estimate_minutes_plain_arm_only") is not None:
        L.append(f"\nDry run: the plain arm alone would take about {res['estimate_minutes_plain_arm_only']} minutes of the 15 minute budget; "
                 f"disk in use {res['disk_mb']} MB. The NFS arm is not included.")
    if res["mount"]:
        L.append(f"\nMount time per view: median {res['mount'].get('mount_s_median')} s, each {res['mount'].get('mount_s_each')}. "
                 f"Unmount each: {res['mount'].get('umount_s_each')}.")
    L.append("\n## Server and client cost per NFS trial pass (measured)\n")
    L.append("Server CPU is the tpvfs process (rusage, from synchronous snapshots at pass boundaries). Client CPU is the CPU of the child "
             "tools (git, tp-scan, cargo) and is measured the same way in both arms. Kernel NFS client time is not attributed to anyone.")
    for work, w in res.get("workloads", {}).items():
        for m, r in w["modes"].items():
            srv = [s for s in r.get("server", []) if s]
            if srv:
                cpu = [round(s["rusage_user_s"] + s["rusage_system_s"], 2) for s in srv]
                rpcs = [sum(x["count"] for x in s["rpc"].values()) for s in srv]
                reqs = [ns.get("info.Requests", 0) for ns in r["nfsstat"]["nfs"] if ns is not None]
                cc = {a: r["client_cpu"][a] for a in ("plain", "nfs") if r["client_cpu"][a]}
                L.append(f"- {work}/{m}: server CPU s per pass {min(cpu)}-{max(cpu)}; RPCs per pass at dispatch {min(rpcs)}-{max(rpcs)}; "
                         f"nfsstat Requests delta per pass {min(reqs) if reqs else 'n/a'}-{max(reqs) if reqs else 'n/a'}; server peak RSS "
                         f"{max(s['maxrss_mb'] for s in srv)} MB; client CPU s per pass {cc}; first pass: {r['first_pass']}")
    if res.get("info"):
        L.append("\n## Informational arms (ungated, no baseline)\n")
        for k, x in res["info"].items():
            L.append(f"- {k}: {x}")
    for name, w in res.get("workloads", {}).items():
        if not w.get("gated", True):
            L.append(f"- {name} (informational): " + "; ".join(f"{m} plain {r['plain']} NFS {r['nfs']}" for m, r in w["modes"].items()))
    if res.get("probes"):
        L.append("\n## Semantic probes (raw)\n")
        for k, x in res["probes"].items():
            L.append(f"- {k}: {x}")
    L.append(f"\n## Failures ({len(res['failures'])})\n")
    for f in res["failures"][:60]:
        L.append(f"- [{f.get('kind', '?')}] {f['what']}: {f['detail']}")
    if res.get("aborted"):
        L.append(f"\n**Run stopped:** {res['aborted']}")
    L.append(f"\nCleanup: {res.get('cleanup')}")
    return "\n".join(L) + "\n"


def cmd_run(root: Path, out: Path, mode: str):
    run_ = Run(root, out, mode)
    atexit.register(run_.cleanup)

    def on_sig(signum, _frame):
        raise SystemExit(128 + signum)
    for s in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(s, on_sig)
    code = 0
    try:
        run_.main()
        status = "ok" if not run_.res["failures"] else "ok-with-failures"
    except PermissionBlocked as e:
        run_.res["aborted"] = f"PermissionBlocked: {e}"
        status, code = "blocked-permission", EXIT_PERM
    except TimeoutError as e:
        run_.res["aborted"] = f"Timeout: {e}"
        status, code = "blocked-timeout", EXIT_TIMEOUT
    except Stop as e:
        run_.res["aborted"] = f"{e.kind}: {e.msg}"
        run_.res["stop_kind"] = e.kind
        status, code = f"stopped-{e.kind}", EXIT_STOP
    except BaseException as e:  # noqa: BLE001
        run_.res["aborted"] = f"{type(e).__name__}: {e}"
        status, code = "aborted", 1
    finally:
        cleaned = run_.cleanup()
    if not cleaned:
        status, code = status + "+CLEANUP-FAILED", EXIT_CLEANUP
    run_.finish(status)
    print(f"output: {out}", flush=True)
    return code


if __name__ == "__main__":
    a = sys.argv[1:]
    if len(a) >= 2 and a[0] == "setup":
        cmd_setup(Path(a[1]), light="--light" in a[2:])
    elif len(a) >= 4 and a[0] == "run" and a[2] == "--out":
        flags = a[4:]
        mode = ("dry" if "--dry-run" in flags else "probe" if "--probe-only" in flags
                else "diag" if "--diagnose" in flags else "full")
        sys.exit(cmd_run(Path(a[1]), Path(a[3]), mode))
    else:
        sys.exit(__doc__)
