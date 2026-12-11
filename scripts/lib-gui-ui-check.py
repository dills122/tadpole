#!/usr/bin/env python3
"""Fixture world and scratch-daemon calls for scripts/gui-ui-check.sh (controlled UI check). No work on import.

Run only by that script, as `python3 -I -B scripts/lib-gui-ui-check.py <command> ...`. Every path it writes is
inside a marked scratch root (`<root>/.uicheck-root` and the safe-tmp marker). Git runs as /usr/bin/git with an
empty environment: no global or system Git config, no Tadpole shim on PATH, HOME = the scratch home.

  fixture --root R --plan OUT            creates the repositories and worktrees, writes the plan (JSON)
  after-enroll --root R --plan P         removes the "missing" worktree folders, moves the "moved" repository
  rpc --socket S --method M [--params J] one JSON-RPC call to the scratch daemon, prints the result
  enroll --socket S --path P             repos.enroll
  unenroll --socket S --path P           repos.remove of the repository enrolled at P (none: no-op)
  world --socket S --plan P [--expect many|few|none]
                                         prints what the daemon shows; exit 1 if it is not the expected world
Exit: 0 ok, 1 check failed, 2 usage or refusal.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import time

GIT = "/usr/bin/git"
DAY = 86_400
# Idle rows are 60 days old: past both the 14-day cleanup setting and the 30-day fallback.
IDLE_DAYS = 60
LARGE_LINKED = 199  # + the main checkout = 200 rows
SMALL_LINKED = 12  # + the main checkout = 13 rows
DEEP_COMPONENTS = 22
LONG_BRANCH = "feature/owner-ui-check/a-deliberately-long-branch-name-that-keeps-going-to-test-truncation"


def scratch_root(path):
    root = Path(path).resolve()
    if not (root / ".uicheck-root").is_file() or not (root / ".tadpole-scratch").is_file():
        raise ValueError("refusing: not a marked UI-check scratch root: " + str(root))
    return root


def git_env(root, when):
    stamp = "@%d +0000" % when
    return {"PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "HOME": str(root / "home"), "LC_ALL": "C",
            "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_TERMINAL_PROMPT": "0",
            "GIT_AUTHOR_NAME": "UI Check", "GIT_AUTHOR_EMAIL": "ui-check@example.invalid",
            "GIT_COMMITTER_NAME": "UI Check", "GIT_COMMITTER_EMAIL": "ui-check@example.invalid",
            "GIT_AUTHOR_DATE": stamp, "GIT_COMMITTER_DATE": stamp, "TMPDIR": str(root / "tmp") + "/"}


class Repo:
    def __init__(self, root, main, now):
        self.root, self.main, self.now = root, main, now

    def git(self, cwd, *args, when=None):
        result = subprocess.run([GIT, "-C", str(cwd), *args], env=git_env(self.root, when or self.now),
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, timeout=60)
        if result.returncode:
            raise ValueError("git %s failed: %s" % (" ".join(args), result.stderr.strip()))
        return result.stdout.strip()


def age_tree(path, when, also=()):
    """Set every file and folder under path (not .git) and the extra paths to `when`."""
    for base, dirs, files in os.walk(path):
        dirs[:] = [d for d in dirs if d != ".git"]
        for name in files + dirs:
            if name != ".git":
                os.utime(os.path.join(base, name), (when, when), follow_symlinks=False)
    for extra in list(also) + [path]:
        if os.path.exists(extra):
            os.utime(extra, (when, when))


def make_repo(root, name, linked, kinds, now):
    """A main checkout with an old base commit and a recent one, plus `linked` worktrees of the given kinds."""
    old = now - IDLE_DAYS * DAY
    base = root / "fixtures" / name
    main = base / "main"
    main.mkdir(parents=True)
    r = Repo(root, main, now)
    r.git(main, "init", "-q", "-b", "main")
    for i in range(1, 6):
        (main / ("file-%d.txt" % i)).write_text("UI check fixture %s, file %d\n" % (name, i))
    (main / "README.md").write_text("Scratch fixture for the Tadpole UI check. Nothing here is real work.\n")
    r.git(main, "add", "-A", when=old)
    r.git(main, "commit", "-q", "-m", "Old base (60 days ago)", when=old)
    base_commit = r.git(main, "rev-parse", "HEAD")
    rows = [{"n": 0, "kind": "main", "path": str(main), "branch": "main"}]
    for n in range(1, linked + 1):
        kind = kinds(n)
        branch = ("wt-%03d" % n) if n % 2 == 0 else ("feature/ui-check/row-%03d-with-a-longer-branch-name" % n)
        path = base / ("wt-%03d" % n)
        if kind == "deep":
            path = base.joinpath(*["d%02d" % i for i in range(1, DEEP_COMPONENTS)]) / "deep-long-path-worktree"
            branch = LONG_BRANCH
        path.parent.mkdir(parents=True, exist_ok=True)
        if kind in ("idle", "idle-dirty", "deep"):
            # Used and merged 60 days ago: a commit of its own, merged into main with --no-ff. A branch that never
            # advanced reads as "new branch at an old commit" and is never ready.
            r.git(main, "worktree", "add", "-q", "-b", branch, str(path), base_commit, when=old)
            (path / ("work-%03d.txt" % n)).write_text("finished work %d\n" % n)
            r.git(path, "add", "-A", when=old)
            r.git(path, "commit", "-q", "-m", "Finished work %d" % n, when=old)
            r.git(main, "merge", "-q", "--no-ff", "-m", "Merge %s" % branch, branch, when=old)
            if kind != "idle":
                (path / "notes-not-committed.txt").write_text("local work that is not committed\n")
            admin = Path(r.git(path, "rev-parse", "--absolute-git-dir"))
            age_tree(path, old, also=[admin / "index", admin / "HEAD", admin / "logs" / "HEAD"])
        else:
            r.git(main, "worktree", "add", "-q", "-b", branch, str(path), "main", when=now - 3600)
            if kind in ("active", "locked", "missing"):
                (path / ("change-%03d.txt" % n)).write_text("active work %d\n" % n)
                r.git(path, "add", "-A", when=now - 600)
                r.git(path, "commit", "-q", "-m", "Active work %d" % n, when=now - 600)
            if kind == "locked":
                r.git(main, "worktree", "lock", "--reason", "UI check: locked on purpose", str(path))
            if kind == "detached":
                r.git(path, "checkout", "-q", "--detach", "HEAD~1")
        rows.append({"n": n, "kind": kind, "path": str(path), "branch": None if kind == "detached" else branch})
    (main / "recent.txt").write_text("recent work on main\n")
    r.git(main, "add", "recent.txt", when=now - DAY)
    r.git(main, "commit", "-q", "-m", "Recent work on main", when=now - DAY)
    return {"name": name, "main": str(main), "rows": rows}


def large_kind(n):
    if n == 1:
        return "deep"
    if n in (2, 3):
        return "locked"
    if n == 4:
        return "detached"
    if n >= LARGE_LINKED - 4:
        return "missing"
    if n % 10 in (0, 1, 2, 3):
        return "idle"
    if n % 10 == 4:
        return "idle-dirty"
    return "active"


def small_kind(n):
    return {1: "idle", 2: "idle", 3: "idle", 4: "idle", 5: "idle-dirty", 6: "idle-dirty", 12: "missing"}.get(n, "active")


def cmd_fixture(a):
    root = scratch_root(a.root)
    if (root / "fixtures").exists():
        raise ValueError("fixtures already exist in " + str(root))
    now = int(time.time())
    large = make_repo(root, "large-project", LARGE_LINKED, large_kind, now)
    small = make_repo(root, "small-project", SMALL_LINKED, small_kind, now)
    moved = make_repo(root, "moved-project", 0, small_kind, now)
    plan = {"created": now, "large": large, "small": small, "moved": moved,
            "moved_to": str(root / "fixtures" / "moved-project-moved-away")}
    Path(a.plan).write_text(json.dumps(plan, indent=1))
    counts = {}
    for repo in (large, small):
        for row in repo["rows"]:
            counts[repo["name"] + ":" + row["kind"]] = counts.get(repo["name"] + ":" + row["kind"], 0) + 1
    print("fixture: " + ", ".join("%s=%d" % kv for kv in sorted(counts.items())))
    return 0


def cmd_after_enroll(a):
    root = scratch_root(a.root)
    plan = json.loads(Path(a.plan).read_text())
    gone = 0
    for repo in (plan["large"], plan["small"]):
        for row in repo["rows"]:
            path = Path(row["path"])
            if row["kind"] == "missing" and path.exists():
                path.resolve().relative_to(root)
                shutil.rmtree(path)
                gone += 1
    moved = Path(plan["moved"]["main"]).parent
    if moved.exists():
        moved.resolve().relative_to(root)
        moved.rename(plan["moved_to"])
    print("after enroll: %d worktree folders removed (missing rows), moved-project moved away" % gone)
    return 0


# ---------- the scratch daemon ----------

def call(sock, method, params, timeout=60):
    request = {"jsonrpc": "2.0", "tadpole": "tadpole/0", "id": 1, "method": method, "params": params}
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as conn:
        conn.settimeout(timeout)
        conn.connect(sock)
        conn.sendall(json.dumps(request).encode() + b"\n")
        data = b""
        while not data.endswith(b"\n"):
            chunk = conn.recv(1 << 20)
            if not chunk:
                break
            data += chunk
    reply = json.loads(data)
    if "error" in reply:
        raise ValueError("%s refused: %s" % (method, json.dumps(reply["error"])[:400]))
    return reply["result"]


def cmd_rpc(a):
    print(json.dumps(call(a.socket, a.method, json.loads(a.params)), indent=1))
    return 0


def repo_at(sock, path):
    want = os.path.realpath(path)
    for repo in call(sock, "repos.list", {})["repos"]:
        if os.path.realpath(repo.get("primary_path", "")) == want:
            return repo
    return None


def cmd_enroll(a):
    result = call(a.socket, "repos.enroll", {"path": a.path})
    print("enrolled %s (%s)" % (a.path, "already" if result["already_enrolled"] else "new"))
    return 0


def cmd_unenroll(a):
    repo = repo_at(a.socket, a.path)
    if repo is None:
        print("not enrolled: " + a.path)
        return 0
    result = call(a.socket, "repos.remove", {"repo_id": repo["id"]})
    print("removed from the scratch service: %s (%d worktrees released; no files touched)" % (a.path, result["released_worktrees"]))
    return 0


def summary(sock, plan):
    out = {}
    for key in ("large", "small"):
        repo = repo_at(sock, plan[key]["main"])
        if repo is None:
            out[key] = None
            continue
        rows = call(sock, "worktrees.list", {"repo_id": repo["id"]})["worktrees"]
        presence = {}
        for w in rows:
            presence[w["presence"]] = presence.get(w["presence"], 0) + 1
        groups = {}
        for c in call(sock, "cleanup.candidates", {"repo_id": repo["id"]}).get("candidates", []):
            group = c["worktree"]["cleanup"]["group"] + ("" if c["selectable"] else " (not selectable)")
            groups[group] = groups.get(group, 0) + 1
        out[key] = {"rows": len(rows), "presence": presence, "cleanup": groups}
    return out


def cmd_world(a):
    plan = json.loads(Path(a.plan).read_text())
    deadline = time.time() + a.wait
    want = {"many": (200, 13), "few": (None, 13), "none": (None, None)}[a.expect]
    while True:
        got = summary(a.socket, plan)
        rows = tuple(got[k]["rows"] if got[k] else None for k in ("large", "small"))
        missing_seen = all(got[k] is None or got[k]["presence"].get("missing", 0) > 0 for k in ("large", "small"))
        if rows == want and missing_seen or time.time() > deadline:
            break
        time.sleep(1)
    print(json.dumps(got, sort_keys=True))
    if rows != want:
        print("world: expected %s rows (large, small), the scratch service shows %s" % (want, rows))
        return 1
    if not missing_seen:
        print("world: the missing worktrees are not shown as missing yet")
        return 1
    return 0


def main(argv):
    p = argparse.ArgumentParser(prog="lib-gui-ui-check.py")
    sub = p.add_subparsers(dest="command", required=True)
    s = sub.add_parser("fixture"); s.add_argument("--root", required=True); s.add_argument("--plan", required=True); s.set_defaults(func=cmd_fixture)
    s = sub.add_parser("after-enroll"); s.add_argument("--root", required=True); s.add_argument("--plan", required=True); s.set_defaults(func=cmd_after_enroll)
    s = sub.add_parser("rpc"); s.add_argument("--socket", required=True); s.add_argument("--method", required=True)
    s.add_argument("--params", default="{}"); s.set_defaults(func=cmd_rpc)
    for name, func in (("enroll", cmd_enroll), ("unenroll", cmd_unenroll)):
        s = sub.add_parser(name); s.add_argument("--socket", required=True); s.add_argument("--path", required=True); s.set_defaults(func=func)
    s = sub.add_parser("world"); s.add_argument("--socket", required=True); s.add_argument("--plan", required=True)
    s.add_argument("--expect", choices=("many", "few", "none"), default="many"); s.add_argument("--wait", type=int, default=60)
    s.set_defaults(func=cmd_world)
    a = p.parse_args(argv)
    try:
        return a.func(a)
    except (ValueError, OSError, KeyError, subprocess.TimeoutExpired) as error:
        print("lib-gui-ui-check: " + str(error), file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
