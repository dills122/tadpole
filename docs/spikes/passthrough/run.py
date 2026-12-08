#!/usr/bin/env python3
"""Passthrough parity harness (throwaway; see docs/usability/passthrough-1.md).

Runs the same long list of Git commands twice, in twin repositories:
  arm A = the real Git the shim pins (/usr/bin/git), found through PATH as `git`
  arm B = the Tadpole shim installed as `git` in a directory put FIRST on PATH
and compares stdout bytes, stderr bytes and exit status step by step, plus the
output of hooks, credential helpers and the repository state left behind.

Everything happens under one throwaway directory (default /private/tmp/pt1/run):
isolated service directory and socket, HOME per arm, GIT_CONFIG_GLOBAL=/dev/null,
GIT_CONFIG_NOSYSTEM=1, no launchd, no network (the only remote is a local bare
repository). Nothing outside that directory is written, except --out.

usage: run.py ROOT_DIR OUT_DIR  [--only ctx1,ctx2] [--skip-overhead]
Env: PT_TARGET = directory holding the release `treepool`, `treepoold`, `git` (shim);
     PT_SMALL_SRC, PT_TP_SRC = local repositories to clone from (required); PT_SMALL_BRANCH (default main); PT_CONTROL=1 for the A-vs-A control.
"""
import base64
import hashlib
import json
import os
import pty
import re
import select
import shutil
import signal
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else Path("/private/tmp/pt1/run")
OUT = Path(sys.argv[2]).resolve() if len(sys.argv) > 2 else ROOT / "out"
CONTROL = os.environ.get("PT_CONTROL") == "1"  # A-vs-A control: arm B is ALSO plain Git (no shim on PATH); shows run-to-run noise
ONLY = None
SKIP_OVERHEAD = "--skip-overhead" in sys.argv
if "--only" in sys.argv:
    ONLY = sys.argv[sys.argv.index("--only") + 1].split(",")
TARGET = Path(os.environ.get("PT_TARGET", "/private/tmp/pt1/target/release"))
REAL_GIT = "/usr/bin/git"
SYS_PATH = "/usr/bin:/bin:/usr/sbin:/sbin"
BIN = ROOT / "bin"  # shim directory (arm B first on PATH)
SVC = ROOT / "svc"
SOCK = SVC / "treepool.sock"
FIXED_DATE = "2026-01-01T00:00:00+0000"
# Source repositories to copy (read-only; `git clone --local`). The final run used `main` of a small public repository
# (176 files) and this repository at the commit under test.
SRCS = {
    "small": dict(path=os.environ.get("PT_SMALL_SRC", ""), branch=os.environ.get("PT_SMALL_BRANCH", "main")),
    "tp": dict(path=os.environ.get("PT_TP_SRC", ""), branch=None),
}
CONTEXTS = [  # (ctx name, source key, enrolled, service up)
    ("small-nr", "small", False, False),
    ("tp-nr", "tp", False, False),
    ("small-up", "small", True, True),
    ("tp-up", "tp", True, True),
    ("small-down", "small", True, False),
]

# ----------------------------------------------------------------- helpers


def sh(cmd, **kw):
    return subprocess.run(cmd, capture_output=True, **kw)


def arm_root(arm, ctx):
    return ROOT / arm / ctx


def base_env(arm):
    e = {
        "HOME": str(ROOT / arm / "home"),
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "GIT_CONFIG_NOSYSTEM": "1",
        "LC_ALL": "C",
        "LANG": "C",
        "TERM": "dumb",
        "GIT_TERMINAL_PROMPT": "0",
        "GIT_AUTHOR_NAME": "Pt Tester",
        "GIT_AUTHOR_EMAIL": "pt@example.invalid",
        "GIT_COMMITTER_NAME": "Pt Tester",
        "GIT_COMMITTER_EMAIL": "pt@example.invalid",
        "GIT_AUTHOR_DATE": FIXED_DATE,
        "GIT_COMMITTER_DATE": FIXED_DATE,
        "GIT_EDITOR": "true",
        "GIT_MERGE_AUTOEDIT": "no",
        "TMPDIR": str(ROOT / arm / "tmp"),
        "PATH": (f"{BIN}:" if arm == "B" and not CONTROL else "") + SYS_PATH,
    }
    return e


def variables(arm, ctx, src):
    R = arm_root(arm, ctx)
    return {
        "R": str(R),
        "REPO": str(R / "repo"),
        "SECOND": str(R / "second"),
        "REMOTE": str(R / "remote.git"),
        "SPARSE": str(R / "sparse"),
        "CLEAN": str(R / "clean"),
        "CLEAN2": str(R / "clean-nohooks"),
        "SUBSRC": str(R / "subsrc"),
        "TOOLS": str(R / "tools"),
        "HL": str(R / "hooklog"),
        "HOME": str(ROOT / arm / "home"),
        "GIT": str(BIN / "git") if (arm == "B" and not CONTROL) else REAL_GIT,
        "SRC": SRCS[src]["path"],
    }


def subst(x, v):
    if isinstance(x, bytes):
        for k, val in v.items():
            x = x.replace(("{" + k + "}").encode(), val.encode() if isinstance(val, str) else val)
        return x
    if isinstance(x, str):
        for k, val in v.items():
            x = x.replace("{" + k + "}", val)
    return x


TS = re.compile(rb"^\d\d:\d\d:\d\d\.\d{6} ", re.M)
REPOID = re.compile(rb"repo_[0-9a-f]{32}")


def normalize(b, arm, ctx):
    """Only normalization: the arm's temp root -> <AR>, the shim dir -> <SHIMBIN>
    (and its PATH entry dropped), GIT_TRACE line timestamps -> <T>, the service's repo ids
    in `treepool enroll` output -> repo_<ID> (random per repository)."""
    b = b.replace(str(ROOT / arm).encode(), b"<AR>")
    b = b.replace(str(BIN).encode() + b":", b"")
    b = b.replace(str(BIN).encode(), b"<SHIMBIN>")
    b = b.replace(b"/private" + str(ROOT / arm).encode(), b"<AR>")
    b = TS.sub(b"<T> ", b)
    b = REPOID.sub(b"repo_<ID>", b)
    return b


MARKER_LINE = re.compile(rb"^TREEPOOL_GIT_SHIM_ACTIVE=.*\n", re.M)


def run_proc(argv, cwd, env, stdin=None, timeout=120):
    try:
        p = subprocess.run(
            argv, cwd=cwd, env=env, capture_output=True, timeout=timeout, start_new_session=True,
            **({"input": stdin} if stdin is not None else {"stdin": subprocess.DEVNULL}),
        )
        return p.returncode, p.stdout, p.stderr
    except subprocess.TimeoutExpired as e:
        return "TIMEOUT", e.stdout or b"", e.stderr or b""
    except Exception as e:  # noqa
        return "ERROR", b"", repr(e).encode()


def collect_hooklog(v):
    d = Path(v["HL"])
    parts = []
    if d.exists():
        for f in sorted(d.iterdir()):
            parts.append(b"=== " + f.name.encode() + b"\n" + f.read_bytes())
    return b"".join(parts)


def wipe_hooklog(v):
    d = Path(v["HL"])
    shutil.rmtree(d, ignore_errors=True)
    d.mkdir(parents=True, exist_ok=True)


# ----------------------------------------------------------- special runners


def ps_group(pgid):
    r = sh(["ps", "-ax", "-o", "pid=,pgid=,command="])
    out = []
    for line in r.stdout.decode(errors="replace").splitlines():
        parts = line.split(None, 2)
        if len(parts) == 3 and parts[1] == str(pgid):
            out.append((int(parts[0]), parts[2]))
    return out


def run_signal(argv, cwd, env, sig, target, ready=b"started", extra_wait=1.5, stdin_pipe=False, block=(), ignore=()):
    """Start in its own session, wait for the 'started' line on stderr, send
    `sig` to the whole process group (like Ctrl-C on a tty) or to the leader
    only, then report exit status and what is left in the group."""
    def child_setup():
        # A harness started as a background job inherits "SIGINT ignored"; every descendant would then ignore
        # Ctrl-C and the test would prove nothing. Start from the default dispositions, then apply only what the step asks for.
        for sg in (signal.SIGINT, signal.SIGTERM, signal.SIGQUIT, signal.SIGHUP):
            signal.signal(sg, signal.SIG_DFL)
        for sg in ignore:
            signal.signal(sg, signal.SIG_IGN)
        signal.pthread_sigmask(signal.SIG_SETMASK, set(block))

    p = subprocess.Popen(argv, cwd=cwd, env=env, stdin=subprocess.PIPE if stdin_pipe else subprocess.DEVNULL, stdout=subprocess.PIPE,
                         stderr=subprocess.PIPE, start_new_session=True, preexec_fn=child_setup)
    os.set_blocking(p.stderr.fileno(), False)
    buf = b""
    t0 = time.time()
    while ready not in buf and time.time() - t0 < 30:
        r, _, _ = select.select([p.stderr], [], [], 0.2)
        if r:
            try:
                chunk = os.read(p.stderr.fileno(), 65536)
            except BlockingIOError:
                chunk = b""
            buf += chunk
    time.sleep(extra_wait)
    pgid = p.pid
    delivered = True
    try:
        if target == "group":
            os.killpg(pgid, sig)
        else:
            os.kill(p.pid, sig)
    except (PermissionError, ProcessLookupError):
        delivered = False  # macOS answers EPERM for a process group that has already exited

    try:
        p.wait(timeout=15)
        waited = "exited"
    except subprocess.TimeoutExpired:
        waited = "still-running-after-15s"
    time.sleep(1.0)
    left = ps_group(pgid)
    left = [c for (pid, c) in left if pid != p.pid or waited != "exited"]
    for pid, _ in ps_group(pgid):
        try:
            os.kill(pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    try:
        p.kill()
    except Exception:
        pass
    try:
        out, err = p.communicate(timeout=5)
    except Exception:
        out, err = b"", b""
    rc = p.returncode
    text = f"rc={rc}\nstatus={waited}\nleftover_after_1s={sorted(left)}\n".encode()
    if not delivered:
        text += b"NOTE: the signal was NOT delivered: the process group had already exited (the command finished first)\n"
    if waited != "exited":
        text += b"NOTE: the signal had no effect; the process was ended by the harness (SIGKILL), rc above is that kill\n"
    return rc, out, buf + err, text


def run_pty(argv, cwd, env, timeout=60):
    master, slave = pty.openpty()
    p = subprocess.Popen(argv, cwd=cwd, env=env, stdin=slave, stdout=slave, stderr=subprocess.PIPE,
                         start_new_session=True, close_fds=True)
    os.close(slave)
    out = b""
    t0 = time.time()
    while time.time() - t0 < timeout:
        r, _, _ = select.select([master], [], [], 0.5)
        if r:
            try:
                chunk = os.read(master, 65536)
            except OSError:
                break
            if not chunk:
                break
            out += chunk
        elif p.poll() is not None:
            break
    p.wait(timeout=10)
    err = p.stderr.read()
    os.close(master)
    return p.returncode, out.replace(b"\r\n", b"\n"), err


# ------------------------------------------------------------- file manifests


def tree_manifest(path):
    path = Path(path)
    lines = []
    for dp, dns, fns in os.walk(path):
        dns[:] = sorted(d for d in dns if d != ".git")
        rel = os.path.relpath(dp, path)
        for n in sorted(fns):
            if n == ".git" and rel == ".":
                continue
            f = Path(dp) / n
            r = os.path.normpath(os.path.join(rel, n))
            st = os.lstat(f)
            if os.path.islink(f):
                lines.append(f"L {r} -> {os.readlink(f)}")
            else:
                h = hashlib.sha256(f.read_bytes()).hexdigest()[:16]
                lines.append(f"F {oct(st.st_mode & 0o7777)} {st.st_size} {h} {r}")
        for d in dns:
            lines.append(f"D {os.path.normpath(os.path.join(rel, d))}")
    gitfile = path / ".git"
    if gitfile.is_file():
        lines.append("GITFILE " + gitfile.read_text().strip())
    return "\n".join(sorted(lines)) + "\n"


def gitdir_manifest(gitdir):
    gitdir = Path(gitdir)
    lines = []
    for dp, dns, fns in os.walk(gitdir):
        rel = os.path.relpath(dp, gitdir)
        top = rel.split(os.sep)[0]
        if top == "objects":
            dns[:] = []
            continue
        if top == "treepool":
            for n in sorted(fns):
                lines.append(f"TREEPOOL-STATE {os.path.normpath(os.path.join(rel, n))}")
            continue
        for n in sorted(fns):
            r = os.path.normpath(os.path.join(rel, n))
            if r == "index" or r.endswith(".sample"):
                continue
            f = Path(dp) / n
            data = f.read_bytes()
            if len(data) <= 4096 and b"\0" not in data:
                lines.append(f"F {r} :: {data.decode(errors='replace')!r}")
            else:
                lines.append(f"F {r} size={len(data)} sha={hashlib.sha256(data).hexdigest()[:12]}")
    return "\n".join(sorted(lines)) + "\n"


# ------------------------------------------------------------------ the steps

PT_FILES = {
    "pt/a.txt": "".join(f"line {i} of a\n" for i in range(1, 11)),
    "pt/b.txt": "".join(f"b-{i}\n" for i in range(1, 6)),
    "pt/uni é 日本 💥.txt": "unicode name\n",
    "pt/sp ace.txt": "space\n",
    "pt/f.up": "lower case text\n",
    "pt/f.crlf": "dos\nline endings\n",
    ".gitattributes": "*.crlf text eol=crlf\n*.up filter=up\npt/bin.dat -text\n",
    ".gitignore": "*.ignored\n",
}


def hook_script(arm, hl):
    return f"""#!/bin/sh
L="{hl}/$(basename "$0")"
{{
echo "argv: $*"
echo "cwd: $(pwd)"
echo "git: $(command -v git)"
echo "--- env"
env | sort
echo "--- stdin"
cat
echo "--- nested git"
git rev-parse --short HEAD 2>&1
echo "nested rc=$?"
git --version
}} >> "$L" 2>&1
[ "$PT_HOOK_FAIL" = "$(basename "$0")" ] && exit 1
[ "$PT_HOOK_SLEEP" = "$(basename "$0")" ] && sleep 20
exit 0
"""


def tools_script(name, v):
    t = {
        "editor.sh": "#!/bin/sh\necho 'edited message from editor script' > \"$1\"\necho 'second line' >> \"$1\"\n",
        "editor-sleep.sh": "#!/bin/sh\nsleep 20\n",
        "pager-head.sh": "#!/bin/sh\nhead -n 2\n",
        "credhelper.sh": f"""#!/bin/sh
{{
echo "helper argv: $*"
echo "cwd: $(pwd)"
env | sort | grep -E '^(GIT_|TREEPOOL|PATH=|HOME=)'
echo "--- stdin"
cat
}} >> "{v['HL']}/credhelper.log" 2>&1
if [ "$1" = get ]; then echo username=helperuser; echo password=helperpass; fi
exit 0
""",
        "smudge.sh": "#!/bin/sh\ntr a-z A-Z\n",
    }
    return t[name]


def build_steps(v, enrolled):
    """Returns the ordered list of steps for a context. Each step is a dict."""
    steps = []
    cur = {"g": "setup"}

    def grp(name):
        cur["g"] = name

    def add(d):
        d["g"] = cur["g"]
        steps.append(d)

    def G(n, *a, **o):
        add(dict(n=n, argv=["git", *a], **o))

    def SH(n, s, **o):
        add(dict(n=n, argv=["/bin/bash", "-c", s, "bash"], **o))

    def PY(n, fn, **o):
        add(dict(n=n, py=fn, **o))

    def W(n, rel, content, mode=None, **o):
        def fn(v, rel=rel, content=content, mode=mode):
            p = Path(subst(rel, v))
            if not p.is_absolute():
                p = Path(v["REPO"]) / p
            p.parent.mkdir(parents=True, exist_ok=True)
            data = content if isinstance(content, bytes) else content.encode()
            p.write_bytes(subst(data, v))
            if mode:
                p.chmod(mode)
            return f"wrote {rel}"
        PY(n, fn, **o)

    def RM(n, rel):
        def fn(v, rel=rel):
            p = Path(v["REPO"]) / rel
            p.unlink()
            return f"removed {rel}"
        PY(n, fn)

    R = "R"
    br = "{BR}"

    # ------------------------------------------------------------- phase 1
    grp("setup")

    def mk_tools(v):
        t = Path(v["TOOLS"])
        t.mkdir(parents=True, exist_ok=True)
        for name in ("editor.sh", "editor-sleep.sh", "pager-head.sh", "credhelper.sh", "smudge.sh"):
            (t / name).write_text(tools_script(name, v))
            (t / name).chmod(0o755)
        Path(v["HL"]).mkdir(parents=True, exist_ok=True)
        Path(v["HOME"]).mkdir(parents=True, exist_ok=True)
        return "tools written"

    PY("write tools", mk_tools, cwd=R)
    srcbranch = None
    clone_args = ["clone", "--local"]
    G("clone --local (source repo)", *clone_args, "{SRC_BRANCH_OPT}", "{SRC}", "{REPO}", cwd=R, exp=0)
    G("remote remove origin", "remote", "remove", "origin", exp=0)
    G("config user.name (local)", "config", "user.name", "Local Tester", exp=0)
    G("config user.email (local)", "config", "user.email", "local@example.invalid", exp=0)
    G("rev-parse --abbrev-ref HEAD (capture BR)", "rev-parse", "--abbrev-ref", "HEAD", cap="BR", exp=0)
    G("clone --bare --local (the remote)", "clone", "--bare", "--local", "{REPO}", "{REMOTE}", cwd=R, exp=0)
    G("remote add origin <local bare>", "remote", "add", "origin", "{REMOTE}", exp=0)
    G("fetch origin", "fetch", "origin", exp=0)
    G("branch -u origin/BR", "branch", "-u", "origin/" + br, exp=0)

    def install_hooks(v, repo):
        h = Path(repo) / ".git" / "hooks"
        for name in ("pre-commit", "prepare-commit-msg", "commit-msg", "post-commit", "post-checkout",
                     "post-merge", "pre-push", "post-rewrite", "pre-rebase", "post-applypatch"):
            (h / name).write_text(hook_script("", v["HL"]))
            (h / name).chmod(0o755)
        return "hooks installed: pre-commit prepare-commit-msg commit-msg post-commit post-checkout post-merge pre-push post-rewrite pre-rebase post-applypatch"

    PY("install hooks in repo", lambda v: install_hooks(v, v["REPO"]))
    G("config filter.up.smudge", "config", "filter.up.smudge", "{TOOLS}/smudge.sh", exp=0)
    G("config filter.up.clean", "config", "filter.up.clean", "cat", exp=0)
    G("config credential.helper", "config", "credential.helper", "{TOOLS}/credhelper.sh", exp=0)
    for rel, content in PT_FILES.items():
        W("write " + rel, rel, content)
    W("write pt/run.sh (exec bit)", "pt/run.sh", "#!/bin/sh\necho hi\n", mode=0o755)
    W("write pt/bin.dat (binary)", "pt/bin.dat", bytes(range(256)) * 40)
    SH("symlink pt/link", "ln -s a.txt pt/link", exp=0)
    W("write pt/big.txt (6 MiB)", "pt/big.txt", "".join(f"big line number {i:07d} xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\n" for i in range(80000)))
    G("add -A (setup)", "add", "-A", exp=0)
    G("commit -m (base, hooks fire)", "commit", "-m", "pt: base files", exp=0)
    # bisect history
    SH("build bisect branch (8 commits via git)",
       "set -e; git switch -q -c bis; for i in 1 2 3 4 5 6 7 8; do echo $i > pt/bis.txt; "
       "[ $i = 5 ] && echo bad > pt/bad; git add -A; git commit -q -m \"bis $i\"; done; git switch -q {BR}", exp=0)
    SH("submodule source repo (init + commit)",
       "set -e; git init -q {SUBSRC}; cd {SUBSRC}; echo s > s.txt; git add s.txt; "
       "git -c user.name=S -c user.email=s@e.invalid commit -q -m sub", cwd=R, exp=0)
    G("clone --local (sparse copy)", "clone", "--local", "-q", "{REPO}", "{SPARSE}", cwd=R, exp=0)
    G("sparse-checkout set pt", "-C", "{SPARSE}", "sparse-checkout", "set", "pt", exp=0)
    G("clone --local (clean copy: no attributes, no submodules, for the clone path)", "clone", "--local", "-q", "{SRC_BRANCH_OPT}", "{SRC}", "{CLEAN}", cwd=R, exp=0)
    G("clean copy: remote remove origin", "-C", "{CLEAN}", "remote", "remove", "origin", exp=0)
    G("clean copy: config user.name", "-C", "{CLEAN}", "config", "user.name", "Local Tester", exp=0)
    G("clean copy: config user.email", "-C", "{CLEAN}", "config", "user.email", "local@example.invalid", exp=0)
    PY("clean copy: install hooks", lambda v: install_hooks(v, v["CLEAN"]))
    SH("clean copy: first tracked file (capture F1) + exclude *.ign", "echo '*.ign' >> {CLEAN}/.git/info/exclude; git -C {CLEAN} ls-files | head -1", cap="F1", exp=0)
    G("clone --local (second clean copy, NO hooks)", "clone", "--local", "-q", "{SRC_BRANCH_OPT}", "{SRC}", "{CLEAN2}", cwd=R, exp=0)
    G("no-hooks copy: remote remove origin", "-C", "{CLEAN2}", "remote", "remove", "origin", exp=0)
    G("no-hooks copy: config user.name", "-C", "{CLEAN2}", "config", "user.name", "Local Tester", exp=0)
    G("no-hooks copy: config user.email", "-C", "{CLEAN2}", "config", "user.email", "local@example.invalid", exp=0)
    SH("no-hooks copy: first tracked file (capture F2) + exclude *.ign", "echo '*.ign' >> {CLEAN2}/.git/info/exclude; git -C {CLEAN2} ls-files | head -1", cap="F2", exp=0)

    if enrolled:
        add(dict(n="ENROLL repo, sparse, clean, no-hooks copy", g="setup", enroll=["{REPO}", "{SPARSE}", "{CLEAN}", "{CLEAN2}"]))
    if enrolled:
        add(dict(n="SERVICE state", g="setup", servicecheck=True))

    # ------------------------------------------------------------- phase 2
    grp("init/clone (after enrol)")
    for n, a, e in [("init <dir>", ["init", "{R}/i1"], 0), ("init -q <dir>", ["init", "-q", "{R}/i2"], 0), ("init --bare", ["init", "--bare", "{R}/i3.git"], 0),
                    ("init -b trunk", ["init", "-b", "trunk", "{R}/i4"], 0), ("init again (reinitialize)", ["init", "{R}/i1"], 0),
                    ("clone --local <repo> c1", ["clone", "--local", "{REPO}", "{R}/c1"], 0), ("clone --bare <repo> c2.git", ["clone", "--bare", "{REPO}", "{R}/c2.git"], 0),
                    ("clone --depth 1 file://", ["clone", "--depth", "1", "file://{REPO}", "{R}/c3"], 0), ("clone --mirror", ["clone", "--mirror", "{REPO}", "{R}/c5.git"], 0),
                    ("clone nonexistent (rc 128)", ["clone", "{R}/nonexistent-src", "{R}/c4"], 128), ("clone -b nosuch (rc 128)", ["clone", "-b", "nosuch", "{REPO}", "{R}/c6"], 128),
                    ("clone into non-empty dir (rc 128)", ["clone", "{REPO}", "{R}/c1"], 128)]:
        G(n, *a, cwd="R", exp=e)
    G("-C c1 rev-parse --git-dir", "-C", "{R}/i4", "rev-parse", "--git-dir", exp=0)

    grp("status")
    for n, a in [("status", ["status"]), ("status -s", ["status", "-s"]), ("status --porcelain=v2 -b", ["status", "--porcelain=v2", "-b"]),
                 ("status --porcelain=v2 -z", ["status", "--porcelain=v2", "-z"]), ("status --long -b", ["status", "--long", "-b"]),
                 ("status --ignored -sb", ["status", "--ignored", "-sb"])]:
        G(n + " (clean)", *a, exp=0)
    W("dirty: modify pt/a.txt", "pt/a.txt", PT_FILES["pt/a.txt"] + "appended\n")
    W("dirty: new untracked pt/new.txt", "pt/new.txt", "new\n")
    W("dirty: ignored file", "pt/x.ignored", "ignored\n")
    RM("dirty: delete pt/b.txt", "pt/b.txt")
    for n, a in [("status", ["status"]), ("status -s", ["status", "-s"]), ("status --porcelain=v2 -b", ["status", "--porcelain=v2", "-b"]),
                 ("status --porcelain=v2 -z", ["status", "--porcelain=v2", "-z"]), ("status --ignored -sb", ["status", "--ignored", "-sb"]),
                 ("status -uno", ["status", "-uno"]), ("status -uall -s", ["status", "-uall", "-s"]), ("status -- pt/a.txt", ["status", "--", "pt/a.txt"]),
                 ("status --untracked-files=all --porcelain -z", ["status", "--untracked-files=all", "--porcelain", "-z"])]:
        G(n + " (dirty)", *a, exp=0)

    grp("diff")
    for n, a, e in [("diff", ["diff"], 0), ("diff --stat", ["diff", "--stat"], 0), ("diff --numstat", ["diff", "--numstat"], 0),
                    ("diff --name-status", ["diff", "--name-status"], 0), ("diff -U0", ["diff", "-U0"], 0),
                    ("diff --word-diff", ["diff", "--word-diff"], 0), ("diff --binary", ["diff", "--binary"], 0),
                    ("diff -z --name-only", ["diff", "-z", "--name-only"], 0), ("diff -- pt/a.txt", ["diff", "--", "pt/a.txt"], 0),
                    ("diff --exit-code", ["diff", "--exit-code"], 1), ("diff --quiet", ["diff", "--quiet"], 1),
                    ("diff --check", ["diff", "--check"], None), ("diff --color=always", ["diff", "--color=always"], 0),
                    ("diff HEAD", ["diff", "HEAD"], 0), ("diff HEAD~1 HEAD --stat", ["diff", "HEAD~1", "HEAD", "--stat"], 0),
                    ("diff HEAD~1..HEAD --name-only", ["diff", "HEAD~1..HEAD", "--name-only"], 0),
                    ("diff HEAD~1...HEAD --shortstat", ["diff", "HEAD~1...HEAD", "--shortstat"], 0),
                    ("diff --no-index (differ)", ["diff", "--no-index", "pt/a.txt", "pt/b.txt"], 1),
                    ("diff --no-index (same)", ["diff", "--no-index", "pt/a.txt", "pt/a.txt"], 0),
                    ("diff-tree -r HEAD", ["diff-tree", "-r", "HEAD"], 0), ("diff-files", ["diff-files"], None),
                    ("diff-index HEAD", ["diff-index", "HEAD"], None)]:
        G(n, *a, exp=e)

    grp("add/commit")
    G("add pt/a.txt", "add", "pt/a.txt", exp=0)
    G("add -n .", "add", "-n", ".", exp=0)
    G("add nosuchfile (error)", "add", "nosuchfile", exp=128)
    G("add -A", "add", "-A", exp=0)
    G("diff --cached", "diff", "--cached", exp=0)
    G("diff --cached --stat -M", "diff", "--cached", "--stat", "-M", exp=0)
    G("rm --cached pt/new.txt", "rm", "--cached", "pt/new.txt", exp=0)
    G("restore --staged pt/new.txt", "restore", "--staged", "pt/new.txt", exp=None)
    G("add pt/new.txt", "add", "pt/new.txt", exp=0)
    G("mv pt/new.txt pt/moved.txt", "mv", "pt/new.txt", "pt/moved.txt", exp=0)
    G("commit -m (hooks fire)", "commit", "-m", "pt: second commit", exp=0)
    W("edit for editor commit", "pt/e.txt", "e\n")
    G("add pt/e.txt", "add", "pt/e.txt", exp=0)
    G("commit (editor via GIT_EDITOR script)", "commit", env={"GIT_EDITOR": "{TOOLS}/editor.sh"}, exp=0)
    G("commit --amend --no-edit", "commit", "--amend", "--no-edit", exp=0)
    G("commit --allow-empty -m (spaces, quotes, unicode)", "commit", "--allow-empty", "-m", "héllo wörld 日本語 💥 'q' \"dq\" $x `bt` \\n", exp=0)
    G("commit --allow-empty --allow-empty-message -m ''", "commit", "--allow-empty", "--allow-empty-message", "-m", "", exp=0)
    W("edit for commit -F -", "pt/f.txt", "f\n")
    G("add pt/f.txt", "add", "pt/f.txt", exp=0)
    G("commit -F - (stdin)", "commit", "-F", "-", stdin=b"message from stdin\n\nbody line\n", exp=0)
    G("commit (nothing to commit, rc 1)", "commit", "-m", "x", exp=1)
    W("edit for failing pre-commit", "pt/g.txt", "g\n")
    G("add pt/g.txt", "add", "pt/g.txt", exp=0)
    G("commit with failing pre-commit hook", "commit", "-m", "x", env={"PT_HOOK_FAIL": "pre-commit"}, exp=1)
    G("commit with failing commit-msg hook", "commit", "-m", "x", env={"PT_HOOK_FAIL": "commit-msg"}, exp=1)
    G("commit --no-verify", "commit", "--no-verify", "-m", "pt: g via no-verify", exp=0)
    G("commit --allow-empty --author --date", "commit", "--allow-empty", "-m", "authored", "--author=Other <o@example.invalid>", "--date=2026-02-02T00:00:00Z", exp=0)

    grp("log/show")
    for n, a in [("log --oneline -n 20", ["log", "--oneline", "-n", "20"]), ("log --graph --oneline --all -n 40", ["log", "--graph", "--oneline", "--all", "-n", "40"]),
                 ("log --format %H%x00%an%x00%s -n 5", ["log", "--format=%H%x00%an%x00%s", "-n", "5"]),
                 ("log --stat -n 3", ["log", "--stat", "-n", "3"]), ("log -p -n 2 -- pt/a.txt", ["log", "-p", "-n", "2", "--", "pt/a.txt"]),
                 ("log --follow pt/moved.txt", ["log", "--follow", "--oneline", "--", "pt/moved.txt"]),
                 ("log -S appended", ["log", "-S", "appended", "--oneline"]), ("log --grep pt:", ["log", "--grep", "pt:", "--oneline"]),
                 ("log --pretty=raw -n 1", ["log", "--pretty=raw", "-n", "1"]), ("log --name-status -n 3", ["log", "--name-status", "-n", "3"]),
                 ("log -g -n 8 (reflog walk)", ["log", "-g", "-n", "8", "--oneline"]), ("log --all --decorate --oneline -n 12", ["log", "--all", "--decorate", "--oneline", "-n", "12"]),
                 ("reflog -n 12", ["reflog", "-n", "12"]), ("shortlog -sn -n? HEAD", ["shortlog", "-sn", "HEAD"]),
                 ("show HEAD --stat", ["show", "HEAD", "--stat"]), ("show HEAD~1:pt/a.txt", ["show", "HEAD~1:pt/a.txt"]),
                 ("show --format=%B -s HEAD", ["show", "--format=%B", "-s", "HEAD"]), ("show nosuchrev (error)", ["show", "nosuchrev"]),
                 ("log nosuchrev (error)", ["log", "nosuchrev"]), ("log -1 --date=iso --format=%ad", ["log", "-1", "--date=iso", "--format=%ad"])]:
        G(n, *a)

    grp("branch/switch/checkout/tag")
    for n, a, e in [("branch", ["branch"], 0), ("branch -a -vv", ["branch", "-a", "-vv"], 0), ("branch --show-current", ["branch", "--show-current"], 0),
                    ("branch feat1", ["branch", "feat1"], 0), ("branch -m feat1 feat2", ["branch", "-m", "feat1", "feat2"], 0),
                    ("branch --list 'f*'", ["branch", "--list", "f*"], 0), ("branch --contains HEAD", ["branch", "--contains", "HEAD"], 0),
                    ("branch -d feat2", ["branch", "-d", "feat2"], 0), ("branch -d nosuch (error)", ["branch", "-d", "nosuch"], 1),
                    ("switch -c s1", ["switch", "-c", "s1"], 0), ("switch -", ["switch", "-"], 0), ("checkout -b c1", ["checkout", "-b", "c1"], 0),
                    ("checkout --detach", ["checkout", "--detach"], 0), ("checkout -", ["checkout", "-"], 0),
                    ("checkout HEAD~1 -- pt/a.txt", ["checkout", "HEAD~1", "--", "pt/a.txt"], 0), ("checkout HEAD -- pt/a.txt", ["checkout", "HEAD", "--", "pt/a.txt"], 0),
                    ("checkout nosuchbranch (error)", ["checkout", "nosuchbranch"], 1), ("switch nosuch (error)", ["switch", "nosuch"], 128),
                    ("switch BR", ["switch", br], 0), ("branch -D s1 c1", ["branch", "-D", "s1", "c1"], 0),
                    ("tag t1", ["tag", "t1"], 0), ("tag -a t2 -m msg", ["tag", "-a", "t2", "-m", "msg"], 0), ("tag -l", ["tag", "-l"], 0),
                    ("tag -n", ["tag", "-n"], 0), ("describe --tags", ["describe", "--tags"], 0), ("describe --always", ["describe", "--always"], 0),
                    ("tag -d t1", ["tag", "-d", "t1"], 0), ("tag t2 (exists, error)", ["tag", "t2"], 128)]:
        G(n, *a, exp=e)

    grp("merge/rebase/cherry-pick")
    SH("make topic branches (m-a, m-b diverging)",
       "set -e; git switch -q -c m-a; echo A > pt/m.txt; git add pt/m.txt; git commit -q -m 'm-a'; "
       "git switch -q {BR}; git switch -q -c m-b; echo B > pt/m.txt; git add pt/m.txt; git commit -q -m 'm-b'; "
       "git switch -q -c m-c {BR}; echo C > pt/c.txt; git add pt/c.txt; git commit -q -m 'm-c'; git switch -q {BR}; "
       "git switch -q -c cp-src {BR}~2; echo cp > pt/cp.txt; git add pt/cp.txt; git commit -q -m cp-src; "
       "git switch -q -c cp-src2 {BR}~2; echo cp2 > pt/cp2.txt; git add pt/cp2.txt; git commit -q -m cp-src2; "
       "git switch -q -c cp-conf {BR}~2; echo conflicting > pt/m.txt; git add pt/m.txt; git commit -q -m cp-conf; git switch -q {BR}", exp=0)
    G("merge m-c (fast-forward)", "merge", "m-c", exp=0)
    G("merge --no-ff m-a -m", "merge", "--no-ff", "m-a", "-m", "merge m-a", exp=0)
    G("merge m-b (conflict, rc 1)", "merge", "m-b", exp=1)
    G("status during conflicted merge", "status", exp=0)
    G("diff during conflicted merge", "diff", exp=0)
    G("merge --abort", "merge", "--abort", exp=0)
    G("merge --squash m-b (conflict)", "merge", "--squash", "m-b", exp=None)
    G("reset --hard (after squash)", "reset", "--hard", exp=0)
    G("merge nosuch (error)", "merge", "nosuch", exp=1)
    G("switch m-b", "switch", "m-b", exp=0)
    G("rebase BR (conflict, rc 1)", "rebase", br, exp=1)
    G("rebase --abort", "rebase", "--abort", exp=0)
    SH("resolve + rebase --continue",
       "git rebase {BR} >/dev/null 2>&1; echo BR > pt/m.txt; git add pt/m.txt; GIT_EDITOR=true git rebase --continue", exp=0)
    G("rebase -i (GIT_SEQUENCE_EDITOR=true) HEAD~2", "rebase", "-i", "HEAD~2", env={"GIT_SEQUENCE_EDITOR": "true"}, exp=0)
    G("rebase --onto BR HEAD~1", "rebase", "--onto", br, "HEAD~1", exp=0)
    G("cherry-pick cp-src", "cherry-pick", "cp-src", exp=0)
    G("cherry-pick -x cp-conf (conflict)", "cherry-pick", "-x", "cp-conf", exp=1)
    G("cherry-pick --abort", "cherry-pick", "--abort", exp=0)
    G("cherry-pick -n cp-src2", "cherry-pick", "-n", "cp-src2", exp=0)
    G("reset --hard HEAD", "reset", "--hard", "HEAD", exp=0)
    G("switch BR", "switch", br, exp=0)

    grp("stash/reset/restore/clean")
    W("dirty for stash", "pt/a.txt", PT_FILES["pt/a.txt"] + "stash me\n")
    W("untracked for stash -u", "pt/u.txt", "u\n")
    G("stash push -m x", "stash", "push", "-m", "x", exp=0)
    G("stash list", "stash", "list", exp=0)
    G("stash show -p", "stash", "show", "-p", exp=0)
    G("stash pop", "stash", "pop", exp=0)
    G("stash push -u", "stash", "push", "-u", "-m", "withu", exp=0)
    G("stash apply", "stash", "apply", exp=0)
    G("stash drop", "stash", "drop", exp=0)
    G("stash pop (empty, error)", "stash", "pop", exp=1)
    G("reset --soft HEAD~1", "reset", "--soft", "HEAD~1", exp=0)
    G("reset --mixed", "reset", "--mixed", exp=0)
    G("reset -- pt/a.txt", "reset", "--", "pt/a.txt", exp=None)
    G("restore pt/a.txt", "restore", "pt/a.txt", exp=0)
    G("restore --source=HEAD~1 --worktree pt/a.txt", "restore", "--source=HEAD~1", "--worktree", "pt/a.txt", exp=0)
    G("restore --staged --worktree .", "restore", "--staged", "--worktree", ".", exp=0)
    G("clean -n", "clean", "-n", exp=0)
    G("clean -nd -x", "clean", "-nd", "-x", exp=0)
    G("clean -fd", "clean", "-fd", exp=0)
    G("reset --hard ORIG_HEAD", "reset", "--hard", "ORIG_HEAD", exp=None)

    grp("remote/fetch/pull/push")
    for n, a, e in [("remote -v", ["remote", "-v"], 0), ("remote show origin", ["remote", "show", "origin"], 0),
                    ("fetch origin", ["fetch", "origin"], 0), ("fetch --all --prune --tags", ["fetch", "--all", "--prune", "--tags"], 0),
                    ("push origin HEAD:refs/heads/pt-a", ["push", "origin", "HEAD:refs/heads/pt-a"], 0),
                    ("push -u origin BR", ["push", "-u", "origin", br], 0), ("push --tags", ["push", "--tags"], 0),
                    ("push origin :refs/heads/pt-a (delete)", ["push", "origin", ":refs/heads/pt-a"], 0),
                    ("ls-remote origin", ["ls-remote", "origin"], 0), ("ls-remote --heads origin", ["ls-remote", "--heads", "origin"], 0)]:
        G(n, *a, exp=e)
    SH("second clone pushes a commit", "set -e; cd {SECOND} 2>/dev/null || { git clone -q {REMOTE} {SECOND}; cd {SECOND}; }; "
       "git -c user.name=T -c user.email=t@e.invalid switch -q {BR}; echo s2 > second.txt; git add second.txt; "
       "git -c user.name=T -c user.email=t@e.invalid commit -q -m second; git push -q origin {BR}", cwd=R, exp=0)
    G("push (rejected, non-fast-forward)", "push", "origin", br, exp=1)
    SH("local commit so push is rejected", "echo local > pt/local.txt; git add pt/local.txt; git commit -q -m local", exp=0)
    G("push (rejected)", "push", "origin", br, exp=1)
    G("pull --ff-only (diverged, error)", "pull", "--ff-only", exp=128)
    G("pull --rebase", "pull", "--rebase", exp=0)
    G("push", "push", "origin", br, exp=0)
    G("fetch nosuchremote (error)", "fetch", "nosuchremote", exp=128)
    G("remote rename origin up", "remote", "rename", "origin", "up", exp=0)
    G("remote set-url up", "remote", "set-url", "up", "{REMOTE}", exp=0)
    G("remote prune up", "remote", "prune", "up", exp=0)
    G("remote rename up origin", "remote", "rename", "up", "origin", exp=0)
    G("remote add dup (error)", "remote", "add", "origin", "{REMOTE}", exp=3)

    grp("config")
    for n, a, e, o in [("config --list --local", ["config", "--list", "--local"], 0, {}), ("config --get user.name", ["config", "--get", "user.name"], 0, {}),
                       ("config --get nosuch (rc 1)", ["config", "--get", "nosuch"], 1, {}), ("config -z --list --local", ["config", "-z", "--list", "--local"], 0, {}),
                       ("config --list --show-origin", ["config", "--list", "--show-origin"], 0, {}), ("config --type=bool --get core.bare", ["config", "--type=bool", "--get", "core.bare"], 0, {}),
                       ("config --get-regexp remote", ["config", "--get-regexp", "remote\\..*"], 0, {}), ("config pt.k v", ["config", "pt.k", "v"], 0, {}),
                       ("config --unset pt.k", ["config", "--unset", "pt.k"], 0, {}), ("config -f file k.v 1", ["config", "-f", "{R}/cfgfile", "k.v", "1"], 0, {}),
                       ("config --global user.name (HOME=throwaway)", ["config", "--global", "user.name", "GlobalUser"], 0, {"unset": ["GIT_CONFIG_GLOBAL"]}),
                       ("config --global --list", ["config", "--global", "--list"], 0, {"unset": ["GIT_CONFIG_GLOBAL"]}),
                       ("config --list (global visible)", ["config", "--list", "--show-scope"], 0, {"unset": ["GIT_CONFIG_GLOBAL"]}),
                       ("config --global --unset user.name", ["config", "--global", "--unset", "user.name"], 0, {"unset": ["GIT_CONFIG_GLOBAL"]}),
                       ("config (bad key, error)", ["config", "bad key", "v"], 2, {}),
                       ("env config: GIT_CONFIG_COUNT", ["config", "--get", "pt.env"], 0, {"env": {"GIT_CONFIG_COUNT": "1", "GIT_CONFIG_KEY_0": "pt.env", "GIT_CONFIG_VALUE_0": "from-env"}}),
                       ("-c pt.cli=1 config --get", ["-c", "pt.cli=1", "config", "--get", "pt.cli"], 0, {})]:
        G(n, *a, exp=e, **o)

    grp("plumbing")
    for n, a, e in [("rev-parse HEAD", ["rev-parse", "HEAD"], 0), ("rev-parse --show-toplevel", ["rev-parse", "--show-toplevel"], 0),
                    ("rev-parse --git-dir", ["rev-parse", "--git-dir"], 0), ("rev-parse --absolute-git-dir", ["rev-parse", "--absolute-git-dir"], 0),
                    ("rev-parse --git-common-dir", ["rev-parse", "--git-common-dir"], 0), ("rev-parse --abbrev-ref HEAD", ["rev-parse", "--abbrev-ref", "HEAD"], 0),
                    ("rev-parse --is-inside-work-tree", ["rev-parse", "--is-inside-work-tree"], 0), ("rev-parse --short HEAD~1", ["rev-parse", "--short", "HEAD~1"], 0),
                    ("rev-parse HEAD~1^{tree}", ["rev-parse", "HEAD~1^{tree}"], 0), ("rev-parse --verify nosuch (rc 128)", ["rev-parse", "--verify", "nosuch"], 128),
                    ("rev-parse --symbolic-full-name @{u}", ["rev-parse", "--symbolic-full-name", "@{u}"], 0),
                    ("rev-list --count HEAD", ["rev-list", "--count", "HEAD"], 0), ("rev-list --max-count=3 --all", ["rev-list", "--max-count=3", "--all"], 0),
                    ("rev-list --objects HEAD~3..HEAD", ["rev-list", "--objects", "HEAD~3..HEAD"], 0),
                    ("ls-files", ["ls-files"], 0), ("ls-files -s", ["ls-files", "-s"], 0), ("ls-files -m", ["ls-files", "-m"], 0),
                    ("ls-files -o --exclude-standard", ["ls-files", "-o", "--exclude-standard"], 0), ("ls-files -z", ["ls-files", "-z"], 0),
                    ("ls-tree HEAD", ["ls-tree", "HEAD"], 0), ("ls-tree -r --name-only HEAD pt", ["ls-tree", "-r", "--name-only", "HEAD", "pt"], 0),
                    ("ls-tree -l -z HEAD pt/", ["ls-tree", "-l", "-z", "HEAD", "pt/"], 0),
                    ("grep -n 'line' pt/a.txt", ["grep", "-n", "line", "--", "pt/a.txt"], 0), ("grep -c line", ["grep", "-c", "line", "--", "pt"], 0),
                    ("grep -l b-", ["grep", "-l", "b-", "--", "pt"], None), ("grep nomatch (rc 1)", ["grep", "-e", "no-match-zzz"], 1),
                    ("grep -z -e line", ["grep", "-z", "-e", "line", "--", "pt/a.txt"], 0), ("grep --no-index -n appended", ["grep", "--no-index", "-n", "appended", "pt/a.txt"], None),
                    ("blame pt/a.txt", ["blame", "pt/a.txt"], 0), ("blame -L 1,3 pt/a.txt", ["blame", "-L", "1,3", "pt/a.txt"], 0),
                    ("blame --porcelain pt/a.txt", ["blame", "--porcelain", "pt/a.txt"], 0), ("blame -e pt/b.txt", ["blame", "-e", "HEAD", "--", "pt/b.txt"], None),
                    ("cat-file -p HEAD", ["cat-file", "-p", "HEAD"], 0), ("cat-file -t HEAD", ["cat-file", "-t", "HEAD"], 0), ("cat-file -s HEAD", ["cat-file", "-s", "HEAD"], 0),
                    ("cat-file -e nosuch (rc 128)", ["cat-file", "-e", "nosuch"], 128), ("cat-file -p HEAD^{tree}", ["cat-file", "-p", "HEAD^{tree}"], 0),
                    ("hash-object pt/a.txt", ["hash-object", "pt/a.txt"], 0), ("var GIT_AUTHOR_IDENT", ["var", "GIT_AUTHOR_IDENT"], 0),
                    ("check-ignore -v", ["check-ignore", "-v", "pt/x.ignored"], 0), ("name-rev HEAD", ["name-rev", "HEAD"], 0),
                    ("for-each-ref", ["for-each-ref", "--format=%(refname) %(objecttype)"], 0), ("show-ref", ["show-ref"], 0),
                    ("symbolic-ref HEAD", ["symbolic-ref", "HEAD"], 0), ("merge-base HEAD m-a", ["merge-base", "HEAD", "m-a"], 0),
                    ("diff-tree --stat HEAD", ["diff-tree", "--stat", "HEAD"], 0), ("count-objects -v", ["count-objects", "-v"], 0),
                    ("write-tree", ["write-tree"], 0), ("ls-files --stage pt/uni é 日本 💥.txt", ["ls-files", "--stage", "--", "pt/uni é 日本 💥.txt"], 0),
                    ("ls-files (quotepath default)", ["ls-files", "pt/"], 0), ("-c core.quotepath=false ls-files", ["-c", "core.quotepath=false", "ls-files", "pt/"], 0)]:
        G(n, *a, exp=e)

    grp("stdin passthrough")
    G("hash-object --stdin (binary 256B..)", "hash-object", "--stdin", stdin=bytes(range(256)) * 4, exp=0)
    G("hash-object -w --stdin (3 MiB)", "hash-object", "-w", "--stdin", stdin=b"x" * (3 * 1024 * 1024), exp=0)
    G("hash-object --stdin (empty)", "hash-object", "--stdin", stdin=b"", exp=0)
    G("hash-object --stdin-paths", "hash-object", "--stdin-paths", stdin=b"pt/a.txt\npt/b.txt\n", exp=None)
    G("cat-file --batch", "cat-file", "--batch", stdin=b"HEAD\nHEAD~1^{tree}\nnosuch\n", exp=0)
    G("cat-file --batch-check", "cat-file", "--batch-check", stdin=b"HEAD\nnosuch\n", exp=0)
    G("update-index --index-info (stdin)", "update-index", "--index-info", stdin=b"", exp=0)
    G("check-ignore --stdin", "check-ignore", "--stdin", stdin=b"pt/x.ignored\npt/a.txt\n", exp=None)
    G("mktree (stdin)", "mktree", stdin=b"", exp=0)
    G("fast-import (stdin)", "fast-import", "--quiet", stdin=b"blob\nmark :1\ndata 4\nabc\n\ncommit refs/heads/fi\ncommitter T <t@e.invalid> 1767225600 +0000\ndata 3\nfi\n\nM 100644 :1 fi.txt\n\n", exp=0)
    SH("stdin closed: hash-object --stdin", "git hash-object --stdin <&-; echo rc=$? >&2")
    SH("stdin closed: git status", "git status -s <&-; echo rc=$? >&2")
    SH("stdout closed: git --version", "git --version >&-; echo rc=$? >&2")
    SH("stdout closed: git log -1 --oneline", "git log -1 --oneline >&-; echo rc=$? >&2")
    SH("stderr closed: git nosuch", "git nosuchcmd 2>&-; echo rc=$?")
    SH("stdin+stdout+stderr closed", "git rev-parse HEAD <&- >&- 2>&-; echo rc=$? > {R}/allclosed.rc; cat {R}/allclosed.rc")
    SH("SIGPIPE ignored by caller: log -p --all | head -n 1", "trap '' PIPE; git log -p --all 2>/tmp/pt-sigpipe-err.$$ | head -n 1 >/dev/null; echo \"git-rc=${PIPESTATUS[0]}\"; cat /tmp/pt-sigpipe-err.$$; rm -f /tmp/pt-sigpipe-err.$$")
    SH("SIGPIPE ignored by caller: cat-file -p big blob | head -c 5", "trap '' PIPE; git cat-file -p $(git rev-parse HEAD:pt/big.txt) 2>/tmp/pt-sigpipe-err.$$ | head -c 5 >/dev/null; echo \"git-rc=${PIPESTATUS[0]}\"; cat /tmp/pt-sigpipe-err.$$; rm -f /tmp/pt-sigpipe-err.$$")
    SH("inherited fd 9 reaches an alias shell", "git config alias.fdl '!ls /dev/fd | tr \"\\n\" \" \"'; exec 9>/dev/null; git fdl", exp=None)
    SH("argv[0] seen by git: GIT_TRACE", "GIT_TRACE=1 git rev-parse --git-dir 2>&1 | sed 's/^[0-9:.]* //'", exp=None)
    SH("stdin is a directory", "git hash-object --stdin < {R}; echo rc=$? >&2")

    grp("argv")
    G("rev-parse --sq-quote spaces/empty/unicode", "rev-parse", "--sq-quote", "a b", "", "é 日本 💥", "it's", "-x", "--", "\"dq\"", exp=0)
    add(dict(n="rev-parse --sq-quote non-UTF-8 bytes", argv=[b"git", b"rev-parse", b"--sq-quote", b"\xff\xfe-bad-utf8", b"ok"], g="argv", exp=0))
    G("-c 'x.y=a b' config --get x.y", "-c", "x.y=a b", "config", "--get", "x.y", exp=0)
    G("-C 'dir with space' (missing, error)", "-C", "{R}/dir with space", "status", exp=128)
    SH("-C 'dir with space' rev-parse --show-toplevel", "mkdir -p '{R}/dir with space'; git init -q '{R}/dir with space/r'; git -C '{R}/dir with space/r' rev-parse --show-toplevel", exp=0)
    G("git commit -m '' (empty message, error)", "commit", "--allow-empty", "-m", "", exp=1)
    SH("alias echoing args", "git config alias.e '!printf \"[%s]\\n\"'; git e 'a b' '' é '*' \"it's\"", exp=0)
    add(dict(n="very long argv: 20000 args (~600 KB)", argv=["git", "rev-parse", "--sq-quote"] + [f"arg-{i:06d}-xxxxxxxxxxxxxxxxxxxx" for i in range(20000)], g="argv", exp=0))
    add(dict(n="very long argv: one 500000-byte arg", argv=["git", "rev-parse", "--sq-quote", "z" * 500000], g="argv", exp=0))

    grp("global options / env")
    for n, a, e, o in [("--version", ["--version"], 0, {}), ("version --build-options", ["version", "--build-options"], 0, {}),
                       ("--exec-path", ["--exec-path"], 0, {}), ("--html-path", ["--html-path"], 0, {}), ("--man-path", ["--man-path"], 0, {}), ("--info-path", ["--info-path"], 0, {}),
                       ("(no args: usage, rc 1)", [], 1, {}), ("-C {R}/repo rev-parse --show-toplevel", ["-C", "{R}/repo", "rev-parse", "--show-toplevel"], 0, {"cwd": "R"}),
                       ("-C nonexistent status (rc 128)", ["-C", "{R}/nonexistent", "status"], 128, {"cwd": "R"}),
                       ("-C repo -C pt rev-parse --show-prefix", ["-C", "{REPO}", "-C", "pt", "rev-parse", "--show-prefix"], 0, {"cwd": "R"}),
                       ("--git-dir/--work-tree status -s", ["--git-dir={REPO}/.git", "--work-tree={REPO}", "status", "-s"], 0, {"cwd": "R"}),
                       ("--git-dir log -1 --oneline", ["--git-dir", "{REPO}/.git", "log", "-1", "--oneline"], 0, {"cwd": "R"}),
                       ("--git-dir only (no work tree) status (rc 128)", ["--git-dir={REPO}/.git", "status", "-s"], None, {"cwd": "R"}),
                       ("--bare --git-dir remote.git log -1", ["--bare", "--git-dir={REMOTE}", "log", "-1", "--oneline"], 0, {"cwd": "R"}),
                       ("--no-pager log -1", ["--no-pager", "log", "-1", "--oneline"], 0, {}), ("-P log -1", ["-P", "log", "-1", "--oneline"], 0, {}),
                       ("--no-optional-locks status -s", ["--no-optional-locks", "status", "-s"], 0, {}),
                       ("--literal-pathspecs ls-files 'pt/*.txt'", ["--literal-pathspecs", "ls-files", "pt/*.txt"], 0, {}),
                       ("--namespace=ns rev-parse --git-dir", ["--namespace=ns", "rev-parse", "--git-dir"], 0, {}),
                       ("--bogus-option (rc 129)", ["--bogus-option"], 129, {}), ("-c (missing value, rc 129)", ["-c"], 129, {}), ("-C (missing value, rc 129)", ["-C"], 129, {}),
                       ("status --nonsense (rc 129)", ["status", "--nonsense"], 129, {}), ("status -h (usage, rc 129)", ["status", "-h"], 129, {}),
                       ("unknown command frobnicate (rc 1)", ["frobnicate"], 1, {}), ("typo: statsu (suggestion, rc 1)", ["statsu"], 1, {}),
                       ("help -a", ["help", "-a"], 0, {}), ("help -g", ["help", "-g"], 0, {}), ("help --config (names only)", ["help", "-c"], 0, {}),
                       ("not a repo: status (rc 128)", ["status"], 128, {"cwd": "R"}), ("not a repo: rev-parse --is-inside-work-tree", ["rev-parse", "--is-inside-work-tree"], 128, {"cwd": "R"}),
                       ("GIT_DIR+GIT_WORK_TREE status -s", ["status", "-s"], 0, {"cwd": "R", "env": {"GIT_DIR": "{REPO}/.git", "GIT_WORK_TREE": "{REPO}"}}),
                       ("GIT_DIR only rev-parse --git-dir", ["rev-parse", "--git-dir"], 0, {"cwd": "R", "env": {"GIT_DIR": "{REPO}/.git"}}),
                       ("GIT_INDEX_FILE alt ls-files (empty)", ["ls-files"], 0, {"env": {"GIT_INDEX_FILE": "{R}/alt-index"}}),
                       ("GIT_INDEX_FILE alt read-tree HEAD", ["read-tree", "HEAD"], 0, {"env": {"GIT_INDEX_FILE": "{R}/alt-index"}}),
                       ("GIT_INDEX_FILE alt ls-files | count", ["ls-files", "-s", "pt/a.txt"], 0, {"env": {"GIT_INDEX_FILE": "{R}/alt-index"}}),
                       ("GIT_CEILING_DIRECTORIES", ["rev-parse", "--show-toplevel"], 128, {"cwd": "R", "env": {"GIT_CEILING_DIRECTORIES": "{R}"}}),
                       ("GIT_TRACE=1 rev-parse HEAD (trace lines, times normalised)", ["rev-parse", "HEAD"], 0, {"env": {"GIT_TRACE": "1"}}),
                       ("GIT_TRACE=1 with external git-lfs-less alias", ["log", "-1", "--oneline"], 0, {"env": {"GIT_TRACE": "1"}}),
                       ("GIT_EXEC_PATH set explicitly --exec-path", ["--exec-path"], 0, {"env": {"GIT_EXEC_PATH": "/usr/libexec/git-core"}}),
                       ("GIT_PAGER=cat log -1", ["log", "-1", "--oneline"], 0, {"env": {"GIT_PAGER": "cat"}}),
                       ("GIT_OPTIONAL_LOCKS=0 status -s", ["status", "-s"], 0, {"env": {"GIT_OPTIONAL_LOCKS": "0"}})]:
        G(n, *a, exp=e, **o)
    SH("env -i {GIT} --version (empty environment)", "env -i {GIT} --version", exp=0)
    SH("env -i HOME GIT -C repo rev-parse HEAD", "env -i HOME={HOME} {GIT} -C {REPO} rev-parse HEAD", exp=0)
    SH("cwd deleted: git status", "mkdir {R}/gone; cd {R}/gone; rmdir {R}/gone; git status; echo rc=$? >&2", cwd="R")
    SH("shell alias calls git via PATH", "git config alias.nest '!git rev-parse --short HEAD && git --version'; git nest", exp=0)
    SH("alias to builtin (alias.wl = worktree list)", "git config alias.wl 'worktree list'; git wl", exp=0)
    G("alias.x status -sb", "-c", "alias.x=status -sb", "x", exp=0)
    SH("alias chain with args", "git config alias.l 'log --oneline -n'; git l 3", exp=0)

    grp("patch: format-patch/apply/am")
    G("format-patch -n -o patches HEAD~3", "format-patch", "-n", "-o", "{R}/patches", "HEAD~3", exp=0)
    G("format-patch --stdout -1", "format-patch", "--stdout", "-1", exp=0)
    SH("export diff for apply", "git diff HEAD~1 HEAD > {R}/p.diff; echo exported", exp=0)
    G("apply --check (already applied, rc 1)", "apply", "--check", "{R}/p.diff", exp=1)
    G("apply -R --check", "apply", "-R", "--check", "{R}/p.diff", exp=0)
    G("apply -R --stat", "apply", "-R", "--stat", "{R}/p.diff", exp=0)
    G("apply -R (stdin)", "apply", "-R", stdin=b"__DIFF__", exp=None, stdin_from="{R}/p.diff")
    G("checkout -- . (undo apply)", "checkout", "--", ".", exp=0)
    SH("am: re-apply HEAD's patch on a topic branch", "git format-patch -1 --stdout HEAD > {R}/one.patch; git switch -q -c am-t; git reset -q --hard HEAD~1; git am {R}/one.patch; echo am-rc=$?; git log --oneline -n 2; git switch -q {BR}", exp=0)
    G("am --abort (nothing, rc 128)", "am", "--abort", exp=128)
    G("am (stdin mbox)", "am", stdin=b"", exp=None)

    grp("bisect")
    G("bisect start bis (bad) HEAD~?", "bisect", "start", "bis", "bis~7", exp=0)
    G("bisect run: ! test -e pt/bad", "bisect", "run", "sh", "-c", "! test -e pt/bad", exp=0)
    G("bisect log", "bisect", "log", exp=0)
    G("bisect reset", "bisect", "reset", exp=0)

    grp("submodule")
    G("submodule status (none)", "submodule", "status", exp=0)
    G("submodule add (file protocol allowed)", "-c", "protocol.file.allow=always", "submodule", "add", "-q", "../subsrc", "sub", exp=0)
    G("submodule status", "submodule", "status", exp=0)
    G("commit .gitmodules", "commit", "-q", "-m", "add sub", exp=0)
    G("submodule foreach", "submodule", "foreach", "echo $name $sm_path", exp=0)
    G("submodule update --init", "-c", "protocol.file.allow=always", "submodule", "update", "--init", exp=0)
    G("submodule deinit -f sub", "submodule", "deinit", "-f", "sub", exp=0)
    G("status after submodule", "status", "-s", exp=0)

    grp("credential")
    G("credential fill (local helper)", "credential", "fill", stdin=b"protocol=https\nhost=example.com\nusername=u\n\n", exp=0)
    G("credential approve", "credential", "approve", stdin=b"protocol=https\nhost=example.com\nusername=u\npassword=p\n\n", exp=0)
    G("credential reject", "credential", "reject", stdin=b"protocol=https\nhost=example.com\nusername=u\npassword=p\n\n", exp=0)
    G("credential fill (no helper, prompts disabled, rc 128)", "-c", "credential.helper=", "credential", "fill", stdin=b"protocol=https\nhost=nohelper.example\n\n", exp=128)

    grp("pipe/pager/SIGPIPE")
    for n, cmd in [("git show HEAD:pt/big.txt | head -c 5", "git show HEAD:pt/big.txt | head -c 5 >/dev/null; echo \"git-rc=${PIPESTATUS[0]}\""),
                   ("git cat-file -p <big blob> | head -n 1", "git cat-file -p $(git rev-parse HEAD:pt/big.txt) | head -n 1 >/dev/null; echo \"git-rc=${PIPESTATUS[0]}\""),
                   ("git log -p --all | head -n 1", "git log -p --all | head -n 1 >/dev/null; echo \"git-rc=${PIPESTATUS[0]}\""),
                   ("git grep -n . (big) | head -n 1", "git grep -n big -- pt/big.txt | head -n 1 >/dev/null; echo \"git-rc=${PIPESTATUS[0]}\""),
                   ("git archive HEAD | head -c 10", "git archive HEAD | head -c 10 >/dev/null; echo \"git-rc=${PIPESTATUS[0]}\""),
                   ("git rev-list --objects --all | head -n 1", "git rev-list --objects --all | head -n 1 >/dev/null; echo \"git-rc=${PIPESTATUS[0]}\""),
                   ("git show big | head -n 1 (stderr kept)", "git show HEAD:pt/big.txt 2>&1 >/dev/null | head -n1; git show HEAD:pt/big.txt 2>/tmp/ptx | head -c 5 >/dev/null; echo \"git-rc=${PIPESTATUS[0]}\"; cat /tmp/ptx; rm -f /tmp/ptx")]:
        SH(n, cmd)
    add(dict(n="pty: core.pager='head -n 2' git log -p (SIGPIPE to git)", g="pipe/pager/SIGPIPE", pty=["git", "-c", "core.pager=head -n 2", "log", "-p", "--all"]))
    add(dict(n="pty: pager script git log -3 (pager spawned by git)", g="pipe/pager/SIGPIPE", pty=["git", "-c", "core.pager={TOOLS}/pager-head.sh", "log", "-p", "-n", "3"]))
    add(dict(n="pty: git status (colour/tty path)", g="pipe/pager/SIGPIPE", pty=["git", "-c", "color.ui=always", "status", "-sb"]))

    grp("signals")
    sigcmd = "git config alias.slp '!echo started >&2; sleep 20; echo finished'; git slp"
    add(dict(n="SIGINT to process group: alias '!sleep 20'", g="signals", sig=(signal.SIGINT, "group", ["/bin/bash", "-c", "git config alias.slp '!echo started >&2; sleep 20; echo finished'; exec git slp", "bash"])))
    add(dict(n="SIGINT to git pid only: alias '!sleep 20'", g="signals", sig=(signal.SIGINT, "pid", ["/bin/bash", "-c", "git config alias.slp '!echo started >&2; sleep 20; echo finished'; exec git slp", "bash"])))
    add(dict(n="SIGTERM to process group: alias '!sleep 20'", g="signals", sig=(signal.SIGTERM, "group", ["/bin/bash", "-c", "git config alias.slp '!echo started >&2; sleep 20; echo finished'; exec git slp", "bash"])))
    add(dict(n="SIGTERM to git pid only: alias '!sleep 20'", g="signals", sig=(signal.SIGTERM, "pid", ["/bin/bash", "-c", "git config alias.slp '!echo started >&2; sleep 20; echo finished'; exec git slp", "bash"])))
    add(dict(n="SIGINT to process group: hash-object --stdin blocked on stdin", g="signals", sig=(signal.SIGINT, "group", ["/bin/bash", "-c", "echo started >&2; exec git hash-object --stdin", "bash"])))
    add(dict(n="SIGINT to pid only: hash-object --stdin blocked on stdin", g="signals", sig=(signal.SIGINT, "pid", ["/bin/bash", "-c", "echo started >&2; exec git hash-object --stdin", "bash"])))
    add(dict(n="SIGTERM to pid: hash-object --stdin", g="signals", sig=(signal.SIGTERM, "pid", ["/bin/bash", "-c", "echo started >&2; exec git hash-object --stdin", "bash"])))
    SH("prepare change for signalled commit", "echo sig > pt/sig.txt; git add pt/sig.txt", exp=0)
    add(dict(n="SIGINT to process group: commit with sleeping pre-commit hook", g="signals", sig=(signal.SIGINT, "group", ["/bin/bash", "-c", "echo started >&2; PT_HOOK_SLEEP=pre-commit exec git commit -m sig", "bash"])))
    SH("after signalled commit: index.lock present?", "ls .git/index.lock 2>&1; rm -f .git/index.lock; git status -s | head -3", exp=None)
    add(dict(n="SIGINT to process group: commit with sleeping editor", g="signals", sig=(signal.SIGINT, "group", ["/bin/bash", "-c", "echo started >&2; GIT_EDITOR={TOOLS}/editor-sleep.sh exec git commit", "bash"])))
    SH("after signalled editor commit: cleanup", "ls .git/index.lock 2>&1; rm -f .git/index.lock; git reset -q; rm -f pt/sig.txt; git status -s | head -3", exp=None)

    add(dict(n="SIGTERM to pid, caller had SIGTERM BLOCKED (signal mask inherited?): hash-object --stdin", g="signals",
             sig=(signal.SIGTERM, "pid", ["/bin/bash", "-c", "echo started >&2; exec git hash-object --stdin", "bash"]), block=[signal.SIGTERM]))
    add(dict(n="SIGINT to pid, caller had SIGINT IGNORED: hash-object --stdin", g="signals",
             sig=(signal.SIGINT, "pid", ["/bin/bash", "-c", "echo started >&2; exec git hash-object --stdin", "bash"]), ignore=[signal.SIGINT]))
    add(dict(n="SIGTERM to pid, caller had SIGTERM IGNORED: hash-object --stdin", g="signals",
             sig=(signal.SIGTERM, "pid", ["/bin/bash", "-c", "echo started >&2; exec git hash-object --stdin", "bash"]), ignore=[signal.SIGTERM]))
    grp("worktree")
    wt = "{R}/wt-"
    for n, a, e in [("worktree list", ["worktree", "list"], 0), ("worktree list --porcelain", ["worktree", "list", "--porcelain"], 0),
                    ("worktree list -v", ["worktree", "list", "-v"], 0), ("worktree list --porcelain -z", ["worktree", "list", "--porcelain", "-z"], 0)]:
        G(n + " (before adds)", *a, exp=e)
    adds = [
        ("add -b w1 <path>", ["worktree", "add", "-b", "w1", wt + "1"], 0),
        ("add --detach <path>", ["worktree", "add", "--detach", wt + "2"], 0),
        ("add <path> (auto branch)", ["worktree", "add", wt + "3"], 0),
        ("add -b w4 <path> HEAD~1", ["worktree", "add", "-b", "w4", wt + "4", "HEAD~1"], 0),
        ("add --detach <path> <tag>", ["worktree", "add", "--detach", wt + "5", "t2"], 0),
        ("add -d <path> <branch>", ["worktree", "add", "-d", wt + "6", "m-a"], 0),
        ("add <path> <existing branch>", ["worktree", "add", wt + "7", "m-c"], 0),
        ("add -B w1 (reset branch)", ["worktree", "add", "-B", "w8", wt + "8"], 0),
        ("add --force <path> (checked-out branch)", ["worktree", "add", "--force", wt + "9", br], 0),
        ("add --no-checkout -b w10", ["worktree", "add", "--no-checkout", "-b", "w10", wt + "10"], 0),
        ("add --lock -b w11", ["worktree", "add", "--lock", "--reason", "pt", "-b", "w11", wt + "11"], 0),
        ("add -q -b w12", ["worktree", "add", "-q", "-b", "w12", wt + "12"], 0),
        ("add --track -b w13 origin/BR", ["worktree", "add", "--track", "-b", "w13", wt + "13", "origin/" + br], 0),
        ("add -b w14 <path> origin/BR (remote-tracking start)", ["worktree", "add", "-b", "w14", wt + "14", "origin/" + br], 0),
        ("add --orphan -b w15", ["worktree", "add", "--orphan", "-b", "w15", wt + "15"], 0),
        ("add relative path ../x (cwd=repo)", ["worktree", "add", "-b", "w16", "../wt-16"], 0),
        ("add path with spaces + unicode", ["worktree", "add", "-b", "w17", wt + "17 é 日本"], 0),
        ("add -b w18 --end-of-options style: -- path", ["worktree", "add", "-b", "w18", "--", wt + "18"], 0),
        ("-C repo worktree add -b w19 <abs path>", ["-C", "{REPO}", "worktree", "add", "-b", "w19", wt + "19"], 0),
        ("-c core.hooksPath=/dev/null worktree add -b w20", ["-c", "core.hooksPath=/dev/null", "worktree", "add", "-b", "w20", wt + "20"], 0),
        ("add -b w1 again (branch exists, error)", ["worktree", "add", "-b", "w1", wt + "21"], None),
        ("add <existing path> (error 128)", ["worktree", "add", "-b", "w22", wt + "1"], 128),
        ("add -b w23 <path> nosuchrev (error 128)", ["worktree", "add", "-b", "w23", wt + "23", "nosuchrev"], 128),
        ("add (no path, usage rc 129)", ["worktree", "add"], 129),
        ("add <path> checked-out branch (error 128)", ["worktree", "add", wt + "24", br], 128),
        ("add -b '' <path> (empty branch name)", ["worktree", "add", "-b", "", wt + "25"], None),
        ("add -b bad..name <path> (invalid ref)", ["worktree", "add", "-b", "bad..name", wt + "26"], None),
    ]
    for n, a, e in adds:
        G("worktree " + n, *a, exp=e)
    G("worktree add from inside a linked worktree (cwd=wt-1)", "worktree", "add", "-b", "w27", "{R}/wt-27", cwd="{R}/wt-1", exp=0)
    G("GIT_DIR set: worktree add -b w28", "worktree", "add", "-b", "w28", "{R}/wt-28", cwd="R", env={"GIT_DIR": "{REPO}/.git"}, exp=0)
    G("worktree add --detach with explicit HEAD", "worktree", "add", "--detach", "{R}/wt-29", "HEAD", exp=0)
    for n, a, e in [("worktree list --porcelain", ["worktree", "list", "--porcelain"], 0), ("worktree list", ["worktree", "list"], 0),
                    ("worktree lock --reason r wt-2", ["worktree", "lock", "--reason", "r", "{R}/wt-2"], 0),
                    ("worktree list -v (locked)", ["worktree", "list", "-v"], 0),
                    ("worktree remove locked (error)", ["worktree", "remove", "{R}/wt-2"], 128),
                    ("worktree unlock wt-2", ["worktree", "unlock", "{R}/wt-2"], 0),
                    ("worktree move wt-2 wt-2m", ["worktree", "move", "{R}/wt-2", "{R}/wt-2m"], 0),
                    ("worktree remove wt-2m", ["worktree", "remove", "{R}/wt-2m"], None),
                    ("worktree remove (dirty, error)", ["worktree", "remove", "{R}/wt-1"], None),
                    ("worktree remove --force wt-4", ["worktree", "remove", "--force", "{R}/wt-4"], 0),
                    ("worktree prune -n -v (dry)", ["worktree", "prune", "-n", "-v"], 0),
                    ("worktree repair", ["worktree", "repair"], 0)]:
        if n == "worktree remove (dirty, error)":
            W("dirty a worktree (untracked file in wt-1)", "{R}/wt-1/untracked.txt", "u\n")
        G(n, *a, exp=e)
    SH("rm -rf wt-3 then worktree prune -v", "rm -rf {R}/wt-3; git worktree prune -v; git worktree list", exp=0)
    for i in (1, 7, 13, 14, 16, 29):
        PY(f"wt-{i} manifest (files, modes, hashes, .git file)", (lambda v, i=i: tree_manifest(Path(v["R"]) / f"wt-{i}")))
        G(f"wt-{i}: status --porcelain=v2 -b", "-C", "{R}/wt-%d" % i, "status", "--porcelain=v2", "-b", exp=0)
        G(f"wt-{i}: ls-files -s", "-C", "{R}/wt-%d" % i, "ls-files", "-s", exp=0)
        G(f"wt-{i}: reflog HEAD", "-C", "{R}/wt-%d" % i, "reflog", exp=0)
        G(f"wt-{i}: rev-parse --git-dir --git-common-dir --abbrev-ref HEAD", "-C", "{R}/wt-%d" % i, "rev-parse", "--git-dir", "--git-common-dir", "--abbrev-ref", "HEAD", exp=0)
        G(f"wt-{i}: config --list --worktree", "-C", "{R}/wt-%d" % i, "config", "--list", "--worktree", exp=None)
        PY(f"wt-{i}: .git/worktrees admin files", (lambda v, i=i: gitdir_manifest(Path(v["REPO"]) / ".git" / "worktrees" / f"wt-{i}")))
    SH("hook log of the worktree add runs: post-checkout invocations", "ls {HL} | tr '\\n' ' '", exp=0)

    grp("worktree: special repository states")
    W("main dirty: modify tracked file", "pt/a.txt", PT_FILES["pt/a.txt"] + "dirty in main\n")
    W("main dirty: untracked + ignored", "pt/untracked-dirty.txt", "u\n")
    W("main dirty: ignored", "pt/zz.ignored", "i\n")
    G("worktree add -b dirty1 (main is dirty)", "worktree", "add", "-b", "dirty1", "{R}/wt-d1", exp=0)
    PY("wt-d1 manifest", lambda v: tree_manifest(Path(v["R"]) / "wt-d1"))
    G("wt-d1: status -s", "-C", "{R}/wt-d1", "status", "-s", exp=0)
    G("wt-d1: diff HEAD --stat", "-C", "{R}/wt-d1", "diff", "HEAD", "--stat", exp=0)
    G("checkout -- . (clean main)", "checkout", "--", ".", exp=0)
    SH("stage skip-worktree + assume-unchanged on main", "git update-index --skip-worktree pt/b.txt 2>&1; git update-index --assume-unchanged pt/a.txt; git worktree add -b flags1 {R}/wt-f1; git -C {R}/wt-f1 status -s; git -C {R}/wt-f1 ls-files -v | head -3; git update-index --no-skip-worktree pt/b.txt; git update-index --no-assume-unchanged pt/a.txt", exp=None)
    PY("wt-f1 manifest", lambda v: tree_manifest(Path(v["R"]) / "wt-f1"))
    G("submodule present in main: worktree add -b sm1", "worktree", "add", "-b", "sm1", "{R}/wt-sm", exp=0)
    PY("wt-sm manifest (submodule dir state)", lambda v: tree_manifest(Path(v["R"]) / "wt-sm"))
    G("wt-sm: status -s", "-C", "{R}/wt-sm", "status", "-s", exp=0)
    G("sparse repo: worktree add -b sp1", "-C", "{SPARSE}", "worktree", "add", "-b", "sp1", "{R}/wt-sp", exp=0)
    PY("wt-sp manifest (sparse repo)", lambda v: tree_manifest(Path(v["R"]) / "wt-sp"))
    G("wt-sp: sparse-checkout list", "-C", "{R}/wt-sp", "sparse-checkout", "list", exp=None)
    G("wt-sp: status -s", "-C", "{R}/wt-sp", "status", "-s", exp=0)
    SH("core.hooksPath hook + worktree add", "mkdir -p {R}/hp; cp .git/hooks/post-checkout {R}/hp/post-checkout; git config core.hooksPath {R}/hp; rm -f {HL}/*; git worktree add -b hp1 {R}/wt-hp; echo ---; ls {HL}; git config --unset core.hooksPath", exp=None)
    SH("worktree add with extensions.worktreeConfig + per-worktree config", "git config extensions.worktreeConfig true; git config --worktree pt.wt main-wt; git worktree add -b wc1 {R}/wt-wc; git -C {R}/wt-wc config --list --worktree; git -C {R}/wt-wc config --get pt.wt; echo rc=$?", exp=None)


    def clone_path_group(label, repovar, pfx, f1var, signals):
        """Worktree commands in an enrolled repository the shim is able to take over (no submodules, no transforming
        attributes). With hooks installed the shim delegates (post_checkout_hook); without, it clones."""
        grp(f"worktree: clone path ({label})")
        C = "{" + repovar + "}"
        F1 = "{" + f1var + "}"
        P = "{R}/" + pfx + "-"

        def cg(n, *a, **o):
            G(f"{label}: {n}", *a, cwd=C, **o)

        def inspect_cw(num):
            tag = f"{pfx}-{num}"
            PY(f"{label}: {tag} manifest (files, modes, hashes)", lambda v, tag=tag: tree_manifest(Path(v["R"]) / tag))
            for nm, cmd in (("status --porcelain=v2 -b", ["status", "--porcelain=v2", "-b"]), ("ls-files -s", ["ls-files", "-s"]),
                            ("reflog HEAD", ["reflog"]), ("rev-parse --git-dir --git-common-dir --abbrev-ref HEAD", ["rev-parse", "--git-dir", "--git-common-dir", "--abbrev-ref", "HEAD"]),
                            ("config --list --worktree", ["config", "--list", "--worktree"]), ("fsck", ["fsck"])):
                G(f"{label}: {tag}: {nm}", "-C", "{R}/" + tag, *cmd, exp=None)
            PY(f"{label}: {tag}: .git/worktrees admin files", lambda v, g=tag: gitdir_manifest(Path(v[repovar]) / ".git" / "worktrees" / g))

        cg("worktree list (before)", "worktree", "list", exp=0)
        cg("status --porcelain=v2 -b (before)", "status", "--porcelain=v2", "-b", exp=0)
        forms = [
            ("1", "add -b c1 <abs path>", ["worktree", "add", "-b", "c1", P + "1"]),
            ("2", "add --detach <abs path>", ["worktree", "add", "--detach", P + "2"]),
            ("3", "add <abs path> (auto branch)", ["worktree", "add", P + "3"]),
            ("4", "add -b c4 <path> HEAD~1", ["worktree", "add", "-b", "c4", P + "4", "HEAD~1"]),
            ("5", "add --detach <path> HEAD", ["worktree", "add", "--detach", P + "5", "HEAD"]),
            ("6", "add -d <path> <branch name as commit>", ["worktree", "add", "-d", P + "6", br]),
            ("7", "add -b c7 relative path (../<name>)", ["worktree", "add", "-b", "c7", "../" + pfx + "-7"]),
            ("8", "-C <repo> worktree add -b c8", ["-C", C, "worktree", "add", "-b", "c8", P + "8"]),
            ("9 é 日本", "add -b c9 path with space and unicode", ["worktree", "add", "-b", "c9", P + "9 é 日本"]),
        ]
        for num, n, a in forms:
            cg("worktree " + n, *a, exp=0)
        cg("worktree add -b c1 again (branch exists)", "worktree", "add", "-b", "c1", P + "x1", exp=None)
        cg("worktree add onto an existing path", "worktree", "add", "-b", "cx2", P + "1", exp=None)
        cg("worktree add -b cx3 <path> nosuchrev", "worktree", "add", "-b", "cx3", P + "x3", "nosuchrev", exp=None)
        G(f"{label}: worktree add from inside a linked worktree", "worktree", "add", "-b", "c10", P + "10", cwd=P + "1", exp=0)
        for num in ("1", "2", "3", "4", "10", "9 é 日本"):
            inspect_cw(num)
        # dirty main: modified tracked file, untracked file, ignored file
        SH(f"{label}: dirty main (modify tracked file, untracked, ignored)", "printf 'dirty\n' >> '" + F1 + "'; echo u > untracked-pt.txt; echo i > x.ign", cwd=C, exp=0)
        cg("status -s (dirty main)", "status", "-s", exp=0)
        cg("worktree add -b c11 (main is dirty)", "worktree", "add", "-b", "c11", P + "11", exp=0)
        inspect_cw("11")
        cg("status -s (main still dirty after the add)", "status", "-s", exp=0)
        cg("diff --stat (main still dirty)", "diff", "--stat", exp=0)
        SH(f"{label}: skip-worktree + assume-unchanged on main files, then add",
           "git checkout -q -- . ; git clean -fdq -e '*.ign'; f=$(git ls-files | sed -n 2p); git update-index --skip-worktree \"$f\"; "
           "g=$(git ls-files | sed -n 3p); git update-index --assume-unchanged \"$g\"; git worktree add -b c12 " + P + "12; "
           "git -C " + P + "12 ls-files -v | head -4; git -C " + P + "12 status -s | head -3", cwd=C, exp=None)
        inspect_cw("12")
        SH(f"{label}: undo skip-worktree/assume-unchanged", "git update-index --no-skip-worktree $(git ls-files | sed -n 2p); git update-index --no-assume-unchanged $(git ls-files | sed -n 3p); git status -s | head -3", cwd=C, exp=None)
        cg("worktree list --porcelain", "worktree", "list", "--porcelain", exp=0)
        cg("worktree list -v", "worktree", "list", "-v", exp=0)
        cg("worktree lock --reason r", "worktree", "lock", "--reason", "r", P + "2", exp=0)
        cg("worktree remove locked (error)", "worktree", "remove", P + "2", exp=None)
        cg("worktree unlock", "worktree", "unlock", P + "2", exp=0)
        cg("worktree move", "worktree", "move", P + "2", P + "2m", exp=0)
        cg("worktree remove (clean worktree)", "worktree", "remove", P + "2m", exp=0)
        W(f"{label}: dirty a worktree (untracked file)", P + "1/untracked.txt", "u\n")
        cg("worktree remove dirty (error)", "worktree", "remove", P + "1", exp=None)
        cg("worktree remove --force", "worktree", "remove", "--force", P + "1", exp=0)
        SH(f"{label}: rm -rf a worktree then worktree prune -v", "rm -rf " + P + "3; git worktree prune -v; git worktree list", cwd=C, exp=0)
        cg("worktree repair", "worktree", "repair", exp=0)
        cg("worktree list --porcelain (after lifecycle)", "worktree", "list", "--porcelain", exp=0)
        cg("branch --list", "branch", "--list", exp=0)
        cg("fsck --full", "fsck", "--full", exp=None)
        cg("gc --prune=now --quiet", "gc", "--prune=now", "--quiet", exp=0)
        cg("fsck --full (after gc)", "fsck", "--full", exp=None)
        PY(f"{label}: .git dir manifest (excl objects, index, treepool contents)", lambda v: gitdir_manifest(Path(v[repovar]) / ".git"))
        if signals:
            grp(f"worktree: signal during an add ({label})")
            for sg, nm, sig in (("sg1", "SIGINT", signal.SIGINT), ("sg2", "SIGTERM", signal.SIGTERM)):
                add(dict(n=f"{label}: {nm} to process group ~0.1 s into `worktree add -b {sg}`", g=cur["g"], cwd=C,
                         sig=(sig, "group", ["/bin/bash", "-c", "echo started >&2; exec git worktree add -b " + sg + " " + P + sg, "bash"]), sigwait=0.1))
            cg("after signals: worktree list", "worktree", "list", exp=0)
            cg("after signals: status -s", "status", "-s", exp=None)
            SH(f"{label}: after signals: which target dirs and admin dirs exist", "ls -d " + P + "sg* 2>&1 | sed 's#.*/##'; ls " + P + "sg1 2>&1 | head -3; ls .git/worktrees | grep sg", cwd=C, exp=None)
            cg("after signals: fsck", "fsck", exp=None)
            cg("after signals: worktree add -b sg3 at the first target path (retry)", "worktree", "add", "-b", "sg3", P + "sg1", exp=None)
            cg("after signals: worktree list (after retry)", "worktree", "list", exp=0)

    clone_path_group("hooks installed", "CLEAN", "cw", "F1", False)
    clone_path_group("no hooks", "CLEAN2", "nh", "F2", True)
    grp("worktree")
    G("worktree remove --force wt-15 (the orphan; keeps fsck meaningful)", "worktree", "remove", "--force", "{R}/wt-15", exp=0)
    G("branch -D w15", "branch", "-D", "w15", exp=None)
    grp("maintenance")
    for n, a, e in [("gc", ["gc"], 0), ("gc --prune=now --quiet", ["gc", "--prune=now", "--quiet"], 0), ("gc --auto", ["gc", "--auto"], 0), ("fsck", ["fsck"], 0),
                    ("fsck --full --strict", ["fsck", "--full", "--strict"], 0), ("count-objects -v", ["count-objects", "-v"], 0),
                    ("count-objects -vH", ["count-objects", "-vH"], 0), ("repack -ad", ["repack", "-ad", "-q"], 0), ("prune", ["prune"], 0),
                    ("pack-refs --all", ["pack-refs", "--all"], 0), ("maintenance run --task=gc", ["maintenance", "run", "--task=gc"], 0),
                    ("fsck (after maintenance)", ["fsck"], 0), ("worktree list (after gc)", ["worktree", "list"], 0), ("status -s (after gc)", ["status", "-s"], 0)]:
        G(n, *a, exp=e)

    grp("final state")
    PY("main repo .git dir manifest (excl objects, index, treepool contents)", lambda v: gitdir_manifest(Path(v["REPO"]) / ".git"))
    PY("main work tree manifest", lambda v: tree_manifest(Path(v["REPO"])))
    G("final: log --all --oneline | count", "rev-list", "--all", "--count", exp=0)
    G("final: for-each-ref", "for-each-ref", "--format=%(refname) %(objectname) %(upstream:short)", exp=0)
    G("final: worktree list --porcelain", "worktree", "list", "--porcelain", exp=0)
    G("final: fsck", "fsck", "--full", exp=0)
    return steps


# ------------------------------------------------------------------ driver


def display(argv):
    out = []
    for a in argv:
        if isinstance(a, bytes):
            a = a.decode(errors="replace")
        out.append(a if len(a) < 90 else a[:60] + f"...<{len(a)} chars>")
    return " ".join(out)


def execute(step, arm, ctx, v, enrolled, vars_cap):
    """-> (rc, out, err, hooks)"""
    env = base_env(arm)
    v = dict(v)
    v.update(vars_cap)
    cwdkey = step.get("cwd", "REPO")
    cwd = v["R"] if cwdkey == "R" else (v["REPO"] if cwdkey == "REPO" else subst(cwdkey, v))
    for k in step.get("unset", []):
        env.pop(k, None)
    for k, val in step.get("env", {}).items():
        env[k] = subst(val, v)
    wipe_hooklog(v)
    if "py" in step:
        try:
            out = step["py"](v)
            return 0, (out or "").encode(), b"", collect_hooklog(v)
        except Exception as e:  # noqa
            return "PYERR", b"", repr(e).encode(), b""
    if "enroll" in step:
        o = b""
        env2 = dict(env)
        env2["PATH"] = SYS_PATH
        for p in step["enroll"]:
            r = sh([str(TARGET / "treepool"), "--socket", str(SOCK), "enroll", subst(p, v)], env=env2, cwd=v["R"])
            o += r.stdout + r.stderr + f"rc={r.returncode}\n".encode()
        return 0, o, b"", b""
    if "servicecheck" in step:
        r = sh([str(TARGET / "treepool"), "--socket", str(SOCK), "status"], env={**env, "PATH": SYS_PATH}, cwd=v["R"])
        return 0, r.stdout + f"rc={r.returncode}\n".encode(), r.stderr, b""
    if "sig" in step:
        sig, target, argv = step["sig"]
        argv = [subst(a, v) for a in argv]
        rc, out, err, text = run_signal(argv, cwd, env, sig, target, stdin_pipe=("hash-object" in argv[2]), extra_wait=step.get("sigwait", 1.5),
                                         block=step.get("block", ()), ignore=step.get("ignore", ()))
        return rc, out + text, err, collect_hooklog(v)
    if "pty" in step:
        argv = [subst(a, v) for a in step["pty"]]
        rc, out, err = run_pty(argv, cwd, env)
        return rc, out, err, collect_hooklog(v)
    argv = [subst(a, v) for a in step["argv"]]
    stdin = step.get("stdin")
    if "stdin_from" in step:
        stdin = Path(subst(step["stdin_from"], v)).read_bytes() if Path(subst(step["stdin_from"], v)).exists() else b""
    rc, out, err = run_proc(argv, cwd, env, stdin)
    return rc, out, err, collect_hooklog(v)


def sha(b):
    return hashlib.sha256(b).hexdigest()[:16]


def run_context(ctx, src, enrolled, service_up, results, outdir):
    print(f"=== context {ctx} (enrolled={enrolled}, service_up={service_up})", flush=True)
    for arm in "AB":
        shutil.rmtree(arm_root(arm, ctx), ignore_errors=True)
        arm_root(arm, ctx).mkdir(parents=True)
        (ROOT / arm / "home").mkdir(parents=True, exist_ok=True)
        (ROOT / arm / "tmp").mkdir(parents=True, exist_ok=True)
    vA = variables("A", ctx, src)
    vB = variables("B", ctx, src)
    steps = build_steps(vA, enrolled)
    caps = {"A": {}, "B": {}}
    branch = SRCS[src]["branch"]
    for arm in "AB":
        caps[arm]["SRC_BRANCH_OPT"] = f"--branch={branch}" if branch else "--no-single-branch"
    diffdir = outdir / "diffs"
    diffdir.mkdir(parents=True, exist_ok=True)
    stopped = False
    for idx, step in enumerate(steps):
        if "enroll" in step is False:
            pass
        row = dict(ctx=ctx, idx=idx, group=step["g"], name=step["n"], enrolled=enrolled, service_up=service_up)
        res = {}
        for arm in "AB":
            v = vA if arm == "A" else vB
            t0 = time.time()
            try:
                rc, out, err, hooks = execute(step, arm, ctx, v, enrolled, caps[arm])
            except Exception as e:  # noqa  (a harness fault must not abort the run; it is recorded as the step result)
                rc, out, err, hooks = "HARNESS_EXC", b"", repr(e).encode(), b""
            res[arm] = dict(rc=rc, out=normalize(out, arm, ctx), err=normalize(err, arm, ctx),
                            hooks=normalize(hooks, arm, ctx), secs=round(time.time() - t0, 3))
            if "cap" in step and isinstance(rc, int) and rc == 0:
                caps[arm][step["cap"]] = out.decode().strip()
        a, b = res["A"], res["B"]
        # hooks channel: compare with the known marker line removed, and report the marker separately
        ha = MARKER_LINE.sub(b"", a["hooks"])
        hb = MARKER_LINE.sub(b"", b["hooks"])
        marker_in_b = bool(MARKER_LINE.search(b["hooks"]))
        marker_in_a = bool(MARKER_LINE.search(a["hooks"]))
        row.update(
            cmd=display(step.get("argv") or step.get("pty") or [step["n"]]),
            rcA=a["rc"], rcB=b["rc"],
            outEq=a["out"] == b["out"], errEq=a["err"] == b["err"], rcEq=a["rc"] == b["rc"],
            hooksEq=ha == hb, hookBytesA=len(a["hooks"]), markerInHookEnvB=marker_in_b, markerInHookEnvA=marker_in_a,
            outLen=len(a["out"]), errLen=len(a["err"]), outShaA=sha(a["out"]), outShaB=sha(b["out"]),
            errShaA=sha(a["err"]), errShaB=sha(b["err"]), secsA=a["secs"], secsB=b["secs"],
            exp=step.get("exp"),
        )
        row["same"] = row["outEq"] and row["errEq"] and row["rcEq"] and row["hooksEq"]
        if step.get("exp") is not None and (a["rc"] != step["exp"] or b["rc"] != step["exp"]):
            row["harness_unexpected_rc"] = True
        results.append(row)
        if not row["same"] or row.get("harness_unexpected_rc"):
            base = diffdir / f"{ctx}__{idx:03d}"
            for arm in "AB":
                for k in ("out", "err", "hooks"):
                    if (not row["same"]) and res[arm][k]:
                        (base.with_name(base.name + f".{arm}.{k}")).write_bytes(res[arm][k][:300000])
        # keep a short preview of every step for the record
        row["outHead"] = a["out"][:160].decode(errors="replace")
        row["errHead"] = a["err"][:160].decode(errors="replace")
        row["outHeadB"] = b["out"][:160].decode(errors="replace")
        row["errHeadB"] = b["err"][:160].decode(errors="replace")
        flag = "same" if row["same"] else "DIFF"
        if row.get("harness_unexpected_rc"):
            flag += f" (rc A={a['rc']} B={b['rc']} expected {step['exp']})"
        print(f"  [{idx:03d}] {flag:8s} {step['g']:24s} {step['n'][:80]}", flush=True)
        if step.get("servicecheck") and not service_up:
            r = sh([str(TARGET / "treepool"), "service", "stop", "--dir", str(SVC)], env={**base_env("A"), "PATH": SYS_PATH})
            time.sleep(1)
            stopped = True
            print("  service stopped:", (r.stdout + r.stderr).decode().strip().replace("\n", " | "), flush=True)
    if stopped:
        # the next 'up' context needs the service again
        pass


def overhead(outdir):
    """50 calls of `git --version` and `git rev-parse HEAD`, A and B interleaved, in an unenrolled repo
    and an enrolled one (the 'small-up' repo is left in place after the run)."""
    res = {}
    uptime0 = sh(["uptime"]).stdout.decode().strip()
    for label, ctx in (("not-enrolled", "small-nr"), ("enrolled-service-down", "small-down")):
        repo = {a: str(arm_root(a, ctx) / "repo") for a in "AB"}
        if not all(Path(r).exists() for r in repo.values()):
            continue
        for cmdname, args in (("git --version", ["git", "--version"]), ("git rev-parse HEAD", ["git", "rev-parse", "HEAD"])):
            times = {"A": [], "B": []}
            for i in range(50):
                for arm in ("A", "B") if i % 2 == 0 else ("B", "A"):
                    t0 = time.perf_counter()
                    subprocess.run(args, cwd=repo[arm], env=base_env(arm), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                    times[arm].append((time.perf_counter() - t0) * 1000)
            res[f"{label} | {cmdname}"] = {
                arm: dict(n=len(t), median_ms=round(statistics.median(t), 2), mean_ms=round(statistics.mean(t), 2),
                          min_ms=round(min(t), 2), p90_ms=round(sorted(t)[int(len(t) * 0.9) - 1], 2), max_ms=round(max(t), 2))
                for arm, t in times.items()
            }
            res[f"{label} | {cmdname}"]["raw_ms"] = {a: [round(x, 2) for x in t] for a, t in times.items()}
    res["uptime_before"] = uptime0
    res["uptime_after"] = sh(["uptime"]).stdout.decode().strip()
    return res


def argmax_probe():
    """Largest single-argument size for which `git rev-parse --git-dir -- <pad>` still runs (bisection), per arm."""
    out = {}
    for arm in "AB":
        env = base_env(arm)
        repo = str(arm_root(arm, "small-nr") / "repo")

        def ok(n):
            try:
                r = subprocess.run(["git", "rev-parse", "--git-dir", "--", "z" * n], cwd=repo, env=env, capture_output=True)
            except OSError:  # E2BIG raised by the spawn itself (the shim or git never ran)
                return False
            return r.returncode == 0
        lo, hi = 100000, 1100000
        if not ok(lo):
            out[arm] = None
            continue
        while hi - lo > 1:
            mid = (lo + hi) // 2
            if ok(mid):
                lo = mid
            else:
                hi = mid
        try:
            r = subprocess.run(["git", "rev-parse", "--git-dir", "--", "z" * hi], cwd=repo, env=env, capture_output=True)
            fail = dict(failing_msg=r.stderr.decode(errors="replace")[:200], rc_fail=r.returncode)
        except OSError as e:
            fail = dict(failing_msg="spawn failed before git/shim ran: " + repr(e), rc_fail=None)
        out[arm] = dict(max_ok_arg_bytes=lo, first_failing=hi, **fail, env_bytes=sum(len(k) + len(val) + 2 for k, val in env.items()))
    out["note"] = "per-arm PATH differs by the shim dir entry; marker TREEPOOL_GIT_SHIM_ACTIVE=1 adds %d bytes in the exec'd git" % (len("TREEPOOL_GIT_SHIM_ACTIVE=1") + 1)
    out["shimbin_path_entry_bytes"] = len(str(BIN)) + 1
    return out


def fail_closed_probe():
    """Informational, not parity: what the shim does when its pin is unusable."""
    res = {}
    conf = BIN / "git-shim.conf"
    saved = conf.read_text()
    env = base_env("B")
    try:
        conf.rename(BIN / "git-shim.conf.off")
        r = subprocess.run([str(BIN / "git"), "--version"], env=env, capture_output=True)
        res["config file missing"] = dict(rc=r.returncode, stderr=r.stderr.decode().replace(str(BIN), "<SHIMBIN>"))
        conf.write_text("real_git = /nonexistent/git\n")
        (BIN / "git-shim.conf.off").unlink()
        r = subprocess.run([str(BIN / "git"), "--version"], env=env, capture_output=True)
        res["pin points to a missing file"] = dict(rc=r.returncode, stderr=r.stderr.decode().replace(str(BIN), "<SHIMBIN>"))
        conf.write_text(f"real_git = {BIN}/git\n")
        r = subprocess.run([str(BIN / "git"), "--version"], env=env, capture_output=True)
        res["pin points to the shim itself"] = dict(rc=r.returncode, stderr=r.stderr.decode().replace(str(BIN), "<SHIMBIN>"))
    finally:
        conf.write_text(saved)
        if (BIN / "git-shim.conf.off").exists():
            (BIN / "git-shim.conf.off").unlink()
    r = subprocess.run([str(BIN / "git"), "--version"], env=env, capture_output=True)
    res["restored"] = dict(rc=r.returncode, stdout=r.stdout.decode().strip())
    return res


def main():
    if not (SRCS["small"]["path"] and SRCS["tp"]["path"]):
        sys.exit("set PT_SMALL_SRC and PT_TP_SRC to local repositories to copy")
    # one instance per ROOT: two harnesses sharing a root and a service corrupt each other's repositories
    lock = ROOT.parent / (ROOT.name + ".lock")
    try:
        fd = os.open(lock, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
        os.write(fd, str(os.getpid()).encode())
        os.close(fd)
    except FileExistsError:
        sys.exit(f"refusing to start: {lock} exists (another run, or a crashed one: check and remove it)")
    try:
        _main()
    finally:
        lock.unlink(missing_ok=True)


def _main():
    OUT.mkdir(parents=True, exist_ok=True)
    ROOT.mkdir(parents=True, exist_ok=True)
    for sub in ("A", "B"):
        (ROOT / sub).mkdir(exist_ok=True)
        (ROOT / sub / "home").mkdir(exist_ok=True)
        (ROOT / sub / "tmp").mkdir(exist_ok=True)
    env = {"PATH": SYS_PATH, "HOME": str(ROOT / "A" / "home"), "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"}
    info = {}
    # install the shim with the product's own command, pinning the real Git found on a PATH without the shim dir
    shutil.rmtree(BIN, ignore_errors=True)
    r = sh([str(TARGET / "treepool"), "shim", "install", "--dir", str(BIN)], env=env)
    info["shim install"] = dict(rc=r.returncode, stdout=r.stdout.decode().replace(str(ROOT), "<ROOT>"), stderr=r.stderr.decode().replace(str(ROOT), "<ROOT>"))
    info["git-shim.conf"] = (BIN / "git-shim.conf").read_text().strip() if (BIN / "git-shim.conf").exists() else None
    info["ls shimbin"] = sorted(p.name for p in BIN.iterdir())
    info["real git version"] = sh([REAL_GIT, "--version"], env=env).stdout.decode().strip()
    info["shim git --version"] = sh([str(BIN / "git"), "--version"], env=env).stdout.decode().strip()
    info["shim binary sha256"] = hashlib.sha256((BIN / "git").read_bytes()).hexdigest()
    info["uname"] = sh(["uname", "-a"]).stdout.decode().strip()
    info["uptime at start"] = sh(["uptime"]).stdout.decode().strip()
    info["fs"] = sh(["df", str(ROOT)]).stdout.decode().strip()
    info["treepool commit"] = sh(["git", "-C", str(HERE_REPO), "rev-parse", "HEAD"], env=env).stdout.decode().strip()
    print(json.dumps(info, indent=1), flush=True)
    # service
    shutil.rmtree(SVC, ignore_errors=True)
    r = sh([str(TARGET / "treepool"), "service", "start", "--dir", str(SVC)], env={**env, "TMPDIR": str(ROOT / "A" / "tmp")})
    info["service start"] = (r.stdout + r.stderr).decode().replace(str(ROOT), "<ROOT>").strip()
    print(info["service start"], flush=True)
    results = []
    try:
        for ctx, src, enrolled, up in CONTEXTS:
            if ONLY and ctx not in ONLY:
                continue
            if up and not (SOCK.exists()):
                r = sh([str(TARGET / "treepool"), "service", "start", "--dir", str(SVC)], env={**env, "TMPDIR": str(ROOT / "A" / "tmp")})
                time.sleep(1)
            run_context(ctx, src, enrolled, up, results, OUT)
            (OUT / "results.json").write_text(json.dumps(results, indent=1, ensure_ascii=False))
        if not SKIP_OVERHEAD:
            ov_ctx_ok = all((arm_root(a, "small-nr") / "repo").exists() for a in "AB")
            if ov_ctx_ok:
                for key, fn in (("overhead", lambda: overhead(OUT)), ("argmax", argmax_probe)):
                    try:
                        info[key] = fn()
                    except Exception as e:  # noqa
                        info[key] = {"error": repr(e)}
                    (OUT / "env.json").write_text(json.dumps(info, indent=1, ensure_ascii=False))
        try:
            info["fail-closed (informational)"] = fail_closed_probe()
        except Exception as e:  # noqa
            info["fail-closed (informational)"] = {"error": repr(e)}
    finally:
        r = sh([str(TARGET / "treepool"), "service", "stop", "--dir", str(SVC)], env=env)
        info["service stop"] = (r.stdout + r.stderr).decode().replace(str(ROOT), "<ROOT>").strip()
        info["procs left"] = sh(["pgrep", "-fl", "treepoold"]).stdout.decode().strip()
    (OUT / "results.json").write_text(json.dumps(results, indent=1, ensure_ascii=False))
    (OUT / "env.json").write_text(json.dumps(info, indent=1, ensure_ascii=False))
    with open(OUT / "steps.tsv", "w") as f:
        f.write("ctx\tidx\tgroup\tname\tenrolled\tservice_up\trcA\trcB\tout_eq\terr_eq\thooks_eq\tsame\n")
        for r in results:
            f.write("\t".join(str(x) for x in [r["ctx"], r["idx"], r["group"], r["name"].replace("\t", " "), r["enrolled"], r["service_up"],
                                               r["rcA"], r["rcB"], r["outEq"], r["errEq"], r["hooksEq"], r["same"]]) + "\n")
    n = len(results)
    d = [r for r in results if not r["same"]]
    print(f"\nTOTAL steps run (per arm): {n}; differing: {len(d)}")
    for r in d:
        print(f"  DIFF {r['ctx']}[{r['idx']}] {r['group']} / {r['name']}  rc A={r['rcA']} B={r['rcB']} out={r['outEq']} err={r['errEq']} hooks={r['hooksEq']}")


HERE_REPO = Path(__file__).resolve().parents[3]

if __name__ == "__main__":
    main()
