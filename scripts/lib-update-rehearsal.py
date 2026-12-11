#!/usr/bin/env python3
"""On-demand macOS update rehearsal. All executed helpers are scratch copies.

The shell owns root deletion. This driver owns process cleanup and verdicts.
No production source, live feed, keychain, launchd domain or GUI is modified.
"""
import argparse
import base64
from contextlib import contextmanager
import hashlib
import importlib.util
import http.server
import json
import os
from pathlib import Path
import plistlib
import re
import pwd
import shutil
import signal
import socket
import subprocess
import sys
import threading
import tempfile
import time
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET

_safety_spec = importlib.util.spec_from_file_location("update_safety", Path(__file__).with_name("lib-update-safety.py"))
SAFETY = importlib.util.module_from_spec(_safety_spec)
_safety_spec.loader.exec_module(SAFETY)

SPARKLE = "{http://www.andymatuschak.org/xml-namespaces/sparkle}"
COMMANDS = {b"/bin/launchctl": b"./launchctl___", b"/usr/bin/osascript": b"./osascript_______", b"/usr/bin/pgrep": b"./pgrep_______"}
HELPERS = {"bin/tadpole": "tadpole", "bin/tadpoled": "tadpoled", "shimbin/git": "tadpole-git-shim"}


def patch_commands(data):
    if b"/bin/launchctl" not in data:
        raise ValueError("launchctl seam absent; refusing to execute unpatched CLI")
    if SAFETY.REAL_LABEL.encode() not in data:
        raise ValueError("service label seam absent; refusing to execute unpatched CLI")
    data = data.replace(SAFETY.REAL_LABEL.encode(), SAFETY.FAKE_LABEL.encode())
    for old, new in COMMANDS.items():
        if len(old) != len(new):
            raise ValueError("command seam must preserve Mach-O offsets")
        data = data.replace(old, new)
    return data


def clean_env(root, home):
    root, home = root.resolve(), home.resolve()
    if not (root / ".tadpole-scratch").is_file() or home == root:
        raise ValueError("unmarked root or invalid HOME")
    home.relative_to(root)
    if len(os.fsencode(home / "Library/Application Support/Tadpole/tadpole.sock")) >= 100:
        raise ValueError("scratch HOME too long for Unix socket")
    return {"REHEARSE_ROOT": str(root), "HOME": str(home), "CFFIXED_USER_HOME": str(home), "PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "SHELL": "/bin/zsh", "TMPDIR": str(home), "LC_ALL": "C", "xcrun_nocache": "1", "CLANG_MODULE_CACHE_PATH": str(home / "clang-cache"), "XDG_CACHE_HOME": str(home / ".cache"), "PYTHONDONTWRITEBYTECODE": "1", "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1", "GIT_TERMINAL_PROMPT": "0", "GIT_AUTHOR_NAME": "Rehearsal", "GIT_AUTHOR_EMAIL": "rehearsal@example.invalid", "GIT_COMMITTER_NAME": "Rehearsal", "GIT_COMMITTER_EMAIL": "rehearsal@example.invalid"}


def run(argv, *, env, cwd, timeout=60, input=None, check=True):
    SAFETY.audit_command(argv)
    if "REHEARSE_ROOT" in env:
        SAFETY.guard_scope(env["REHEARSE_ROOT"], env["HOME"])
    child = SAFETY.confined_popen(argv, env=env, cwd=cwd, stdin=subprocess.PIPE if input is not None else subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
    try:
        output, errors = child.communicate(input=input, timeout=timeout)
    except BaseException:
        # Only the process group created above, never a process found by name.
        try:
            os.killpg(child.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        child.communicate()
        raise
    result = subprocess.CompletedProcess(argv, child.returncode, output, errors)
    if check and result.returncode:
        # Never echo arguments or tool output here: signing tools take ephemeral keys.
        raise AssertionError(f"{Path(argv[0]).name} exited {result.returncode}")
    return result


def program_version(output):
    match = re.fullmatch(rb"tadpole ([0-9]+\.[0-9]+\.[0-9]+[0-9A-Za-z.+-]*) \(Tadpole\)\s*", output)
    if not match:
        raise ValueError("unexpected tadpole --version output")
    return match[1].decode()


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


class Report:
    def __init__(self, path, source_ref, selected=None):
        self.path, self.source_ref, self.rows = path, source_ref, []
        self.selected = selected
        self.exit_code = None
        self.canary = None

    def record(self, name, status, detail):
        if status not in ("PASS", "FAIL", "SKIP"):
            raise ValueError("invalid verdict")
        self.rows.append({"scenario": name, "status": status, "detail": detail})
        print(f"{status:<5} {name:<36} {detail}", flush=True)
        self.save()

    def save(self):
        data = {"schema": 1, "source_ref": self.source_ref, "selected_scenarios": self.selected, "exit_code": self.exit_code, "canary": self.canary, "evidence": "measured scratch helpers; fake launchctl; simulated bundle swap", "counts": {s: sum(r["status"] == s for r in self.rows) for s in ("PASS", "FAIL", "SKIP")}, "scenarios": self.rows}
        with tempfile.NamedTemporaryFile(mode="w", dir=self.path.parent, prefix=".update-summary-", delete=False) as output:
            tmp = Path(output.name)
            try:
                output.write(json.dumps(data, indent=2) + "\n")
                output.flush()
                os.fsync(output.fileno())
                tmp.replace(self.path)
            finally:
                tmp.unlink(missing_ok=True)

    def finish(self):
        if self.exit_code is None:
            self.exit_code = int(any(row["status"] == "FAIL" for row in self.rows))
        self.save()
        return self.exit_code


def feed_item(feed, old_build, archive):
    items = ET.fromstring(feed).findall("./channel/item")
    if len(items) != 1:
        raise ValueError("feed must offer exactly one update")
    item = items[0]
    enclosure = item.find("enclosure")
    build = int(item.findtext(SPARKLE + "version", "0"))
    if enclosure is None or build <= old_build:
        raise ValueError("missing enclosure or downgrade/equal build")
    url = urllib.parse.urlparse(enclosure.get("url", ""))
    if url.scheme != "http" or url.hostname != "127.0.0.1" or url.username or url.password:
        raise ValueError("enclosure must be loopback HTTP")
    if int(enclosure.get("length", "-1")) != len(archive) or not enclosure.get(SPARKLE + "edSignature"):
        raise ValueError("enclosure length/signature missing or wrong")
    return {"build": build, "url": enclosure.get("url"), "signature": enclosure.get(SPARKLE + "edSignature")}


def assert_failed_step(result, expected):
    assert result.returncode != 0, "expected a setup refusal"
    output = json.loads(result.stdout)
    failed = [step for step in output["steps"] if step["status"] == "failed"]
    actual = [step["id"] for step in failed]
    assert actual == [expected], f"expected failed step {expected}, got {actual}"
    return failed[0]


def verify_stale_replacement(initial, bootstrap, current):
    assert bootstrap != initial, "CLI did not remove the initial stale socket; bootstrap residue was not independently injected"
    assert current != initial, "setup did not replace the original stale socket"
    assert bootstrap != current, "daemon did not replace the stale socket passed at bootstrap"


def require_managed(rows, path):
    matching = [row for row in rows if row.get("path") == str(path)]
    assert len(matching) == 1 and matching[0].get("coverage", {}).get("state") == "managed", "fixture worktree must be managed; a plain-Git fallback is not coverage"


class Fixture:
    def __init__(self, root, home, old, new):
        self.root, self.home, self.old, self.new = root, home, old, new
        self.inst = home / ".tadpole"
        self.state = home / "Library/Application Support/Tadpole"
        self.sock = self.state / "tadpole.sock"
        self.env = clean_env(root, home)
        self.env["PATH"] = str(home) + ":" + self.env["PATH"]
        self.repo = home / "repo"
        self.child = None
        self.before = None
        self.managed_marker = None

    def guard(self):
        if Path(self.env["HOME"]).resolve() != self.home.resolve():
            raise ValueError("product HOME differs from scratch HOME")
        SAFETY.guard_scope(self.root, self.home, self.inst)
        self.sock.parent.resolve().relative_to(self.home.resolve())

    def command(self, argv, **kw):
        self.guard()
        return run(argv, env=self.env, cwd=self.home, **kw)

    def setup(self, bundle, *args, check=True, fault=None, json_output=True):
        self.guard()
        env = dict(self.env)
        if fault:
            env.update(fault)
            env["DYLD_INSERT_LIBRARIES"] = str(self.root / "fault.dylib")
            env["REHEARSE_HIT"] = str(self.home / "fault-hit")
        output_options = ["--json"] if json_output else []
        result = run([bundle / "Contents/Helpers/tadpole", "setup", "--yes", *output_options, "--from", bundle / "Contents/Helpers", *args], env=env, cwd=self.home, timeout=90, check=False)
        with (self.home / "setup-runs.jsonl").open("a") as log:
            log.write(json.dumps({"returncode": result.returncode, "output": result.stdout.decode(errors="replace")}) + "\n")
        if check and result.returncode:
            try:
                failed = [s["detail"] for s in json.loads(result.stdout)["steps"] if s["status"] == "failed"]
            except (ValueError, KeyError):
                failed = []
            raise AssertionError(f"setup exited {result.returncode}: " + "; ".join(failed))
        return result

    def git(self, *args, shim=False):
        executable = self.inst / "shimbin/git" if shim else Path("/usr/bin/git")
        return self.command([executable, "-C", self.repo, *args]).stdout

    def programs(self):
        return {name: sha(self.inst / name) for name in HELPERS}

    def verify_programs(self, bundle):
        for dst, src in HELPERS.items():
            assert sha(self.inst / dst) == sha(bundle / "Contents/Helpers" / src), f"{dst} differs from bundle"
        manifest = json.loads((self.inst / "install.json").read_text())
        files = {entry["path"]: entry["sha256"] for entry in manifest["files"]}
        for name in HELPERS:
            assert files[str(self.inst / name)] == sha(self.inst / name), "manifest checksum stale"
        pin = (self.inst / "shimbin/git-shim.conf").read_text().splitlines()
        assert "real_git = /usr/bin/git" in pin, "real Git not pinned"

    def rpc(self, method, params=None):
        payload = json.dumps({"jsonrpc": "2.0", "tadpole": "tadpole/0", "id": 1, "method": method, "params": params or {}}).encode() + b"\n"
        with socket.socket(socket.AF_UNIX) as client:
            client.settimeout(5)
            client.connect(str(self.sock))
            client.sendall(payload)
            data = b""
            while b"\n" not in data:
                chunk = client.recv(65536)
                if not chunk:
                    raise AssertionError("daemon closed RPC without a response")
                data += chunk
                if len(data) > 4_000_000:
                    raise AssertionError("RPC too large")
        response = json.loads(data)
        assert "error" not in response, f"{method} RPC failed"
        return response["result"]

    def initialize(self):
        self.setup(self.old, "--login-service", "--add-path-line")
        self.verify_programs(self.old)
        self.repo.mkdir()
        self.git("init", "-q", "-b", "main")
        (self.repo / "file.txt").write_text("fixture\n")
        self.git("add", "file.txt")
        self.git("commit", "-qm", "fixture")
        self.command([self.inst / "bin/tadpole", "enroll", str(self.repo)])
        self.git("worktree", "add", "-q", "-b", "fixture-work", str(self.home / "worktree"), shim=True)
        for _ in range(100):
            try:
                require_managed(self.rpc("worktrees.list")["worktrees"], self.home / "worktree")
                break
            except AssertionError:
                time.sleep(0.05)
        else:
            raise AssertionError("fixture worktree must be managed; shim fallback cannot satisfy the rehearsal")
        admin = Path(self.command(["/usr/bin/git", "-C", self.home / "worktree", "rev-parse", "--absolute-git-dir"]).stdout.decode().strip()).resolve()
        admin.relative_to(self.home)
        self.managed_marker = admin / "tadpole-managed"
        assert self.managed_marker.is_file(), "managed worktree has no durable marker"
        self.before = self.snapshot()
        (self.home / "before-snapshot.json").write_text(json.dumps(self.before, indent=2))
        self.assert_git()

    def snapshot(self):
        repos = self.rpc("repos.list")["repos"]
        worktrees = self.rpc("worktrees.list")["worktrees"]
        def stable(rows, keys):
            return sorted(({k: row.get(k) for k in keys} for row in rows), key=lambda row: row["id"])
        return {"managed_marker": sha(self.managed_marker), "worktrees": self.git("worktree", "list", "--porcelain").decode(), "head": self.git("rev-parse", "HEAD").decode(), "markers": {str(p.relative_to(self.repo)): sha(p) for p in (self.repo / ".git/tadpole").rglob("*") if p.is_file() and p.name != "recovery.lock"}, "repos": stable(repos, ("id", "common_dir", "primary_path", "backend", "management", "merge_target")), "registry_worktrees": stable(worktrees, ("id", "repo_id", "path", "branch", "head", "detached", "presence", "coverage"))}

    def assert_git(self):
        for args in (("status", "--porcelain"), ("rev-parse", "HEAD"), ("worktree", "list", "--porcelain")):
            assert self.git(*args) == self.git(*args, shim=True), "shim differs from plain Git"
        assert (self.home / "worktree/file.txt").read_text() == "fixture\n"

    def verify_new(self):
        self.verify_programs(self.new)
        require_managed(self.rpc("worktrees.list")["worktrees"], self.home / "worktree")
        version = program_version(self.command([self.new / "Contents/Helpers/tadpole", "--version"]).stdout)
        manifest = json.loads((self.inst / "install.json").read_text())
        assert manifest["version"] == version, "install.json version stale"
        assert manifest["app_path"] == str(self.home / "Applications/Tadpole.app"), "bundle path not updated"
        agent = self.home / "Library/LaunchAgents" / (SAFETY.FAKE_LABEL + ".plist")
        plist = plistlib.loads(agent.read_bytes())
        assert plist["ProgramArguments"][0] == str(self.inst / "bin/tadpoled"), "agent not pinned to installed daemon"
        status = self.rpc("diagnostics.status")
        assert status["daemon"]["version"] == version, "service still OLD"
        assert self.snapshot() == self.before, "Git/registry/markers changed across update"
        self.assert_git()
        previous = list((self.inst / "previous").glob("*/before.json"))
        assert len(previous) == 1, "expected one rollback record"
        saved = json.loads(previous[0].read_text())
        assert saved["verified"] is True, "upgrade unverified"
        for rel, src in HELPERS.items():
            assert sha(previous[0].parent / rel) == sha(self.old / "Contents/Helpers" / src), "previous is not OLD"
        assert (previous[0].parent / "state/registry.db").is_file(), "registry not backed up"
        return previous[0]

    def swap(self):
        # The Sparkle installer/GUI is not running. This explicitly models its bundle swap.
        app = self.home / "Applications/Tadpole.app"
        shutil.rmtree(app)
        shutil.copytree(self.new, app, symlinks=True)
        return app

    def assert_fake_calls(self):
        calls = [json.loads(line) for line in (self.home / "host-calls.jsonl").read_text().splitlines()]
        assert calls, "no fake launchctl call observed"
        for args in calls:
            assert SAFETY.REAL_LABEL not in " ".join(args), "real launchd label reached fake host"
            assert SAFETY.FAKE_LABEL in args[-1], "launchctl-like call did not target the fake label"

    def cleanup(self):
        if self.child and self.child.poll() is None:
            os.killpg(self.child.pid, signal.SIGKILL)
            self.child.wait(timeout=5)
        ledger = self.home / "children"
        if ledger.exists():
            for line in reversed(ledger.read_text().splitlines()):
                pid = int(line)
                command = subprocess.run(["/bin/ps", "-p", str(pid), "-o", "command="], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=5).stdout.decode(errors="replace")
                # Do not signal a recycled PID or anything outside this scratch home.
                if str(self.home) + "/" in command:
                    try:
                        os.kill(pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass


@contextmanager
def fixture(root, number, old, new, scripts):
    home = root / f"h{number}"
    home.mkdir()
    (home / ".update-home").touch()
    (home / "fake-label").write_text(SAFETY.FAKE_LABEL)
    for name in (*COMMANDS.values(), b"pgrep", b"launchctl", b"osascript"):
        target = home / name.decode()
        target.write_text(f"#!{sys.executable}\n" + (scripts / "lib-fake-update-host.py").read_text().split("\n", 1)[1])
        target.chmod(0o700)
    (home / "Applications").mkdir()
    shutil.copytree(old, home / "Applications/Tadpole.app", symlinks=True)
    instance = Fixture(root, home, old, new)
    try:
        instance.initialize()
        yield instance
    finally:
        instance.cleanup()


def build_programs(root, repo, ref, env):
    source = root / "source"
    source.mkdir()
    archive = root / "source.tar"
    archived = run(["/usr/bin/git", "-C", repo, "archive", ref], env=env, cwd=root, timeout=30)
    archive.write_bytes(archived.stdout)
    run(["/usr/bin/tar", "-xf", archive, "-C", source], env=env, cwd=root)
    cargo = shutil.which("cargo")
    if not cargo:
        raise ValueError("cargo missing; supply --old-bin-dir and --new-bin-dir")
    cargo_home = SAFETY.copy_offline_registry(root, source / "Cargo.lock", os.environ.get("CARGO_HOME", str(Path.home() / ".cargo")))
    build_env = dict(env)
    build_env.update({"PATH": str(Path(cargo).parent) + ":/usr/bin:/bin:/usr/sbin:/sbin", "CARGO_HOME": str(cargo_home), "RUSTUP_AUTO_INSTALL": "0", "REHEARSE_NO_NETWORK": "1", "RUSTUP_HOME": os.environ.get("RUSTUP_HOME", str(Path.home() / ".rustup")), "CARGO_NET_OFFLINE": "true"})
    for tag, version in (("old", "0.0.1-rehearsal"), ("new", "0.0.2-rehearsal")):
        run(["/bin/bash", repo / "scripts/set-version.sh", "--root", source, "--version", version], env=env, cwd=root)
        result = run([cargo, "build", "--release", "--offline", "--locked", "--target-dir", root / "build", "-p", "tadpole-cli", "-p", "tadpole-daemon", "-p", "tadpole-git-shim"], env=build_env, cwd=source, timeout=900, check=False)
        (root / f"build-{tag}.log").write_bytes(result.stdout + result.stderr)
        assert result.returncode == 0, f"offline {tag} build failed; see scratch build-{tag}.log"
        dest = root / tag
        dest.mkdir()
        for name in ("tadpole", "tadpoled", "git"):
            shutil.copy2(root / "build/release" / name, dest / name)
    return root / "old", root / "new"


def make_bundle(root, repo, tag, programs, version, build, env, public):
    helpers = root / f"helpers-{tag}"
    helpers.mkdir()
    for name in ("tadpole", "tadpoled", "git"):
        src = programs / name
        if not src.is_file() or not os.access(src, os.X_OK) or src.is_symlink():
            raise ValueError(f"missing executable {name} in supplied programs")
        shutil.copy2(src, helpers / name)
    cli = helpers / "tadpole"
    cli.write_bytes(patch_commands(cli.read_bytes()))
    for name in ("tadpole", "tadpoled", "git"):
        SAFETY.binary_preflight((helpers / name).read_bytes(), pwd.getpwuid(os.getuid()).pw_dir)
    # Reuse the established bundle assembler and fake-framework library. The shell
    # app executable is a packaging fixture, never a claim of UI/Sparkle execution.
    stub = root / "app-stub"
    if not stub.exists():
        stub.mkdir()
        (stub / "main.c").write_text("int main(void) { return 0; }\n")
        run(["/usr/bin/clang", stub / "main.c", "-o", stub / "TadpoleMenuBar"], env=env, cwd=root)
        (stub / "Tadpole_TadpoleApp.bundle").mkdir()
        run(["/bin/bash", "-c", '. "$1"; fake_framework "$2" "$3"', "fake-framework", repo / "scripts/lib-fake-sparkle.sh", stub, stub / "TadpoleMenuBar"], env=env, cwd=root)
    out = root / tag / "bundle"
    out.mkdir(parents=True, exist_ok=True)
    keyfile = root / "throwaway.pub"
    keyfile.write_text(public + "\n")
    bundle_env = dict(env, TADPOLE_SPARKLE_KEY_FILE=str(keyfile))
    run(["/bin/bash", repo / "scripts/make-app-bundle.sh", "--bin", stub / "TadpoleMenuBar", "--out", out, "--helpers", helpers, "--version", version], env=bundle_env, cwd=root)
    bundle = out / "Tadpole.app"
    plist_path = bundle / "Contents/Info.plist"
    plist = plistlib.loads(plist_path.read_bytes())
    plist.update({"CFBundleVersion": str(build), "SUFeedURL": "http://127.0.0.1/appcast.xml"})
    plist_path.write_bytes(plistlib.dumps(plist))
    run(["/usr/bin/codesign", "--force", "--sign", "-", bundle], env=env, cwd=root)
    run(["/usr/bin/codesign", "--verify", "--deep", "--strict", bundle], env=env, cwd=root)
    return bundle


def throwaway_key(root, env):
    # Match scripts/test-release-appcast.sh's seed format; never generate_keys,
    # never a keychain fallback. The private key remains in memory/stdin only.
    seed = os.urandom(32)
    openssl = Path("/opt/homebrew/opt/openssl@3/bin/openssl")
    if not openssl.exists():
        openssl = Path(shutil.which("openssl") or "/usr/bin/openssl")
    der = bytes.fromhex("302e020100300506032b657004220420") + seed
    pub = run([openssl, "pkey", "-inform", "DER", "-pubout", "-outform", "DER"], env=env, cwd=root, input=der).stdout[-32:]
    assert len(pub) == 32
    return base64.b64encode(seed), base64.b64encode(pub).decode()


class QuietHandler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def sparkle_check(root, tools, old, new, env, key):
    if not all((tools / t).is_file() for t in ("generate_appcast", "sign_update")):
        return None
    # Foundation caches are based on the login account, not HOME. Run only
    # scratch copies, redirect NSCachesDirectory, and independently deny writes
    # outside this marked root (including any cache fallback or child process).
    scripts = Path(__file__).resolve().parent
    tool_copies = root / "sparkle-tools"
    tool_copies.mkdir()
    for name in ("generate_appcast", "sign_update", "BinaryDelta"):
        if (tools / name).is_file():
            shutil.copy2(tools / name, tool_copies / name)
        if (tool_copies / name).exists():
            run(["/usr/bin/codesign", "--force", "--sign", "-", "--options", "0", tool_copies / name], env=env, cwd=root)
    cache_lib = root / "cache.dylib"
    run(["/usr/bin/clang", "-dynamiclib", "-fobjc-arc", "-Wall", "-Wextra", "-Werror", "-framework", "Foundation", scripts / "lib-update-cache.m", "-o", cache_lib], env=env, cwd=root)
    tools_home = Path(env["HOME"])
    (tools_home / ".update-tools-home").touch()
    policy = root / "sparkle.sb"
    # JSON string quoting is compatible with these sandbox string literals.
    account_home = pwd.getpwuid(os.getuid()).pw_dir
    policy.write_text('(version 1)\n(allow default)\n(deny network*)\n(deny file-read* (subpath ' + json.dumps(account_home, ensure_ascii=False) + '))\n(deny file-write*)\n(allow file-write* (subpath ' + json.dumps(str(root), ensure_ascii=False) + ') (literal "/dev/null"))\n' + SAFETY.keychain_denials(account_home))
    sandbox = Path("/usr/bin/sandbox-exec")
    if not sandbox.is_file():
        raise ValueError("sandbox-exec unavailable: refusing unconfined Sparkle cache writes")
    probe = root / "cache-probe.m"
    probe.write_text('#import <Foundation/Foundation.h>\nint main(void) { @autoreleasepool { NSString *h = [NSString stringWithUTF8String:getenv("HOME")]; NSString *p = [[NSFileManager defaultManager] URLsForDirectory:NSCachesDirectory inDomains:NSUserDomainMask][0].path; return [p hasPrefix:[h stringByAppendingString:@"/"]] ? 0 : 73; }}\n')
    run(["/usr/bin/clang", "-fobjc-arc", "-framework", "Foundation", probe, "-o", root / "cache-probe"], env=env, cwd=root)
    run([sandbox, "-f", policy, "/usr/bin/env", "DYLD_INSERT_LIBRARIES=" + str(cache_lib), root / "cache-probe"], env=env, cwd=root)
    # Prove the write sandbox itself, using an unowned path that must not be
    # creatable. No attempt is made against the real HOME or installation.
    outside = root.parent / (root.name + "-forbidden")
    assert not outside.exists(), "sandbox negative-test path already exists"
    blocked = run([sandbox, "-f", policy, "/usr/bin/touch", outside], env=env, cwd=root, check=False)
    assert blocked.returncode != 0 and not outside.exists(), "Sparkle write sandbox did not confine writes"
    key_probe_source = root / "keychain-probe.c"
    key_probe_source.write_text('#include <mach/mach.h>\n#include <servers/bootstrap.h>\n#include <stdio.h>\nint main(int argc, char **argv) { if (argc != 2) return 2; mach_port_t p = MACH_PORT_NULL; kern_return_t k = bootstrap_look_up(bootstrap_port, argv[1], &p); if (k == KERN_SUCCESS) mach_port_deallocate(mach_task_self(), p); printf("%d\\n", k); return 0; }\n')
    key_probe = root / "keychain-probe"
    run(["/usr/bin/clang", "-Wall", "-Wextra", "-Werror", key_probe_source, "-o", key_probe], env=env, cwd=root)
    registered = set()
    for source_plist in ("/System/Library/LaunchDaemons/com.apple.securityd.plist", "/System/Library/LaunchAgents/com.apple.secd.plist"):
        registered.update(plistlib.loads(Path(source_plist).read_bytes())["MachServices"])
    groups = (("com.apple.SecurityServer",), tuple(sorted(n for n in registered if n.startswith("com.apple.securityd"))), tuple(sorted(n for n in registered if n.startswith("com.apple.security."))))
    for group in groups:
        available = next((name for name in group if SAFETY.bootstrap_lookup(name) == 0), None)
        assert available, "cannot establish positive bootstrap-port lookup for a keychain service rule"
        denied = run([sandbox, "-f", policy, key_probe, available], env=env, cwd=root)
        assert int(denied.stdout.strip()) != 0, "sandbox allowed a registered keychain service lookup"
    tools = tool_copies
    feed_dir = root / "feed"
    feed_dir.mkdir()
    archive = feed_dir / "Tadpole-new.zip"
    run(["/usr/bin/ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", new, archive], env=env, cwd=root)
    handler = lambda *a, **kw: QuietHandler(*a, directory=str(feed_dir), **kw)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    base = f"http://127.0.0.1:{server.server_port}/"
    def sparkle(tool, *args, check=True):
        return run([sandbox, "-f", policy, "/usr/bin/env", "DYLD_INSERT_LIBRARIES=" + str(cache_lib), tools / tool, *args, "--ed-key-file", "-"], env=env, cwd=root, input=key, timeout=90, check=check)
    try:
        sparkle("generate_appcast", "--download-url-prefix", base, feed_dir)
        assert (tools_home / "Library/Caches/Sparkle_generate_appcast").is_dir(), "Sparkle did not use its scratch cache"
        feed = feed_dir / "appcast.xml"
        # Sparkle versions that don't sign generated feeds need the explicit step.
        if sparkle("sign_update", "--verify", feed, check=False).returncode:
            sparkle("sign_update", feed)
        sparkle("sign_update", "--verify", feed)
        with urllib.request.urlopen(base + "appcast.xml", timeout=5) as response:
            feed_bytes = response.read()
        item = feed_item(feed_bytes, 1001, archive.read_bytes())
        with urllib.request.urlopen(item["url"], timeout=5) as response:
            downloaded = response.read()
        assert downloaded == archive.read_bytes(), "HTTP enclosure differs"
        sparkle("sign_update", "--verify", archive, item["signature"])
        tampered = feed_dir / "tampered.zip"
        tampered.write_bytes(downloaded + b"corrupt")
        assert sparkle("sign_update", "--verify", tampered, item["signature"], check=False).returncode != 0, "Sparkle accepted corrupt enclosure"
        ordering = root / "ordering-feed"
        ordering.mkdir()
        shutil.copy2(archive, ordering / archive.name)
        run(["/usr/bin/ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", old, ordering / "Tadpole-old.zip"], env=env, cwd=root)
        sparkle("generate_appcast", "--download-url-prefix", base, ordering)
        builds = [int(i.findtext(SPARKLE + "version")) for i in ET.fromstring((ordering / "appcast.xml").read_bytes()).findall("./channel/item")]
        assert builds == [1002, 1001], "Sparkle did not order NEW above OLD"
        older = root / "older-feed"
        older.mkdir()
        shutil.copy2(ordering / "Tadpole-old.zip", older / "Tadpole-old.zip")
        sparkle("generate_appcast", "--download-url-prefix", base, older)
        older_feed = older / "appcast.xml"
        if sparkle("sign_update", "--verify", older_feed, check=False).returncode:
            sparkle("sign_update", older_feed)
        sparkle("sign_update", "--verify", older_feed)
        try:
            feed_item(older_feed.read_bytes(), 1002, (older / "Tadpole-old.zip").read_bytes())
        except ValueError:
            pass
        else:
            raise AssertionError("local feed guard offered a downgrade")
        delivery = root / "delivery"
        delivery.mkdir()
        run(["/usr/bin/ditto", "-x", "-k", archive, delivery], env=env, cwd=root)
        delivered = delivery / "Tadpole.app"
        run(["/usr/bin/codesign", "--verify", "--deep", "--strict", delivered], env=env, cwd=root)
        for name in ("tadpole", "tadpoled", "tadpole-git-shim"):
            assert sha(delivered / "Contents/Helpers" / name) == sha(new / "Contents/Helpers" / name)
        return delivered
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("root", "repo"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--old-bin-dir", type=Path)
    parser.add_argument("--new-bin-dir", type=Path)
    parser.add_argument("--source-ref", default="HEAD")
    parser.add_argument("--sparkle-bin", type=Path, required=True)
    parser.add_argument("--json", type=Path)
    names = ["update-and-rollback", "slow-stop", "stale-socket", "keeps-answering", "quit-refused", "concurrent-setup", "helper-checksum", "disk-full-seam"]
    names += [f"kill-{step}-{when}" for step in ("upgrade-prep", "binaries-cli", "binaries-daemon", "shim", "pin") for when in ("before", "after")]
    names += [f"kill-record-{n}" for n in range(1, 9)]
    names += [f"kill-{event}-{when}" for event in ("bootout", "bootstrap") for when in ("before", "after")]
    parser.add_argument("--scenario", action="append", default=[])
    args = parser.parse_args()
    root, repo = args.root.resolve(), args.repo.resolve()
    summary = args.json.resolve() if args.json else root / "summary.json"
    allowed = (Path("/tmp").resolve(), Path(tempfile.gettempdir()).resolve())
    safe_summary = any(summary.is_relative_to(parent) for parent in allowed)
    report = Report(summary if safe_summary else root / "summary.json", args.source_ref,
                    selected=list(args.scenario) if args.scenario else list(names))
    canary = None
    def scrub(error):
        return str(error).replace(str(root), "<scratch>").replace(pwd.getpwuid(os.getuid()).pw_dir, "<account-home>")
    try:
        if sys.flags.optimize:
            raise ValueError("optimized Python disables rehearsal safety assertions; run without -O/-OO")
        if not safe_summary:
            raise ValueError("--json must be inside a temporary directory")
        invalid = next((name for name in args.scenario if name not in names), None)
        if invalid:
            raise ValueError("argument --scenario: invalid choice: " + invalid)
        home = root / "t"
        home.mkdir()
        env = clean_env(root, home)
        source = run(["/usr/bin/git", "-C", repo, "rev-parse", "--verify", "--end-of-options", args.source_ref + "^{commit}"], env=env, cwd=root).stdout.decode().strip()
        report.source_ref = source
    except KeyboardInterrupt:
        report.exit_code = 130
        report.record("interrupted", "FAIL", "run interrupted before prerequisites completed")
        return report.finish()
    except Exception as error:
        report.exit_code = 2
        report.record("prerequisites", "FAIL", scrub(error))
        print("rehearse-update: " + scrub(error), file=sys.stderr)
        print(f"JSON: {report.path}")
        return report.finish()
    counter = 0
    def scenario(name, action):
        nonlocal counter
        if args.scenario and name not in args.scenario:
            return
        counter += 1
        canary.check(name + ":before")
        try:
            with fixture(root, counter, old, new, repo / "scripts") as f:
                detail = action(f)
                f.assert_fake_calls()
            report.record(name, "PASS", detail or "expected outcome observed")
        except SAFETY.CanaryChanged:
            raise
        except Exception as error:
            report.record(name, "FAIL", scrub(error))
        finally:
            canary.check(name + ":after")
    try:
        canary = SAFETY.OwnerCanary(pwd.getpwuid(os.getuid()).pw_dir)
        if bool(args.old_bin_dir) != bool(args.new_bin_dir):
            raise ValueError("supply both binary directories or neither")
        if args.old_bin_dir:
            programs = (args.old_bin_dir.resolve(), args.new_bin_dir.resolve())
        else:
            programs = build_programs(root, repo, source, env)
        versions = [program_version(run([p / "tadpole", "--version"], env=env, cwd=root).stdout) for p in programs]
        if versions[0] == versions[1]:
            raise ValueError("OLD and NEW must report different versions")
        key, public = throwaway_key(root, env)
        old = make_bundle(root, repo, "old", programs[0], versions[0], 1001, env, public)
        new = make_bundle(root, repo, "new", programs[1], versions[1], 1002, env, public)
        run(["/usr/bin/clang", "-dynamiclib", "-Wall", "-Wextra", "-Werror", repo / "scripts/lib-update-fault.c", "-o", root / "fault.dylib"], env=env, cwd=root)
        report.record("scratch-bundles", "PASS", "different helper versions/builds; ad-hoc signatures verified; fixture app executable")
        report.record("patched-host-preflight", "PASS", "real commands, real service label and account install paths absent from scratch helpers")
        canary.check("bundles")
        try:
            archive = sparkle_check(root, args.sparkle_bin.resolve(), old, new, env, key)
            report.record("sparkle-feed", "PASS" if archive else "SKIP", "Sparkle tools verified signed feed/enclosure; corrupt archive rejected; local HTTP" if archive else "SwiftPM Sparkle tools unavailable; supply --sparkle-bin (no download)")
            report.record("downgrade-feed", "PASS" if archive else "SKIP", "Sparkle ordering and rehearsal guard passed; product downgrade protection unverified (GUI)" if archive else "requires Sparkle tools; cheap equal/older build guard tests run separately")
            if archive:
                new = archive
        except SAFETY.CanaryChanged:
            raise
        except Exception as error:
            report.record("sparkle-feed", "FAIL", scrub(error))
            report.record("downgrade-feed", "SKIP", "not evaluated because sparkle-feed failed")
        canary.check("sparkle")
        key = None

        def happy(f):
            app = f.swap()
            f.setup(app)
            f.verify_new()
            # Reverse the installed programs from the real previous/ via real setup.
            f.setup(app, "--rollback")
            f.verify_programs(old)
            assert f.rpc("diagnostics.status")["daemon"]["version"] == versions[0], "rollback service version wrong"
            assert json.loads((f.inst / "install.json").read_text())["version"] == versions[0]
            assert f.snapshot() == f.before
            f.assert_git()
            return "Finish updating, saved OLD, new service/manifest/pin; rollback restores OLD; Git/registry intact"
        scenario("update-and-rollback", happy)

        def slow(f):
            (f.home / "stop-mode").write_text("slow")
            f.setup(f.swap())
            f.verify_new()
            return "bootout returns before old socket closes; update waits then succeeds (#627)"
        scenario("slow-stop", slow)

        def stale(f):
            f.command([f.inst / "bin/tadpole", "service", "stop"])
            (f.home / "fake-job.json").unlink(missing_ok=True)
            f.sock.unlink(missing_ok=True)
            with socket.socket(socket.AF_UNIX) as sock:
                sock.bind(str(f.sock))
            dead = (f.sock.stat().st_dev, f.sock.stat().st_ino)
            (f.home / "stale-at-bootstrap").touch()
            f.setup(f.swap())
            passed_to_daemon = json.loads((f.home / "bootstrap-dead-socket.json").read_text())
            verify_stale_replacement(dead, tuple(passed_to_daemon), (f.sock.stat().st_dev, f.sock.stat().st_ino))
            f.verify_new()
            return "CLI cleaned initial dead socket; daemon replaced bootstrap residue inode; NEW answers RPC"
        scenario("stale-socket", stale)

        def answering(f):
            before = f.programs()
            (f.home / "stop-mode").write_text("answering")
            result = f.setup(f.swap(), check=False)
            assert result.returncode != 0, "setup accepted live OLD socket"
            assert_failed_step(result, "upgrade-prep")
            assert f.programs() == before, "programs replaced while OLD answered"
            f.assert_git()
            return "refused before replacement; OLD files and Git intact"
        scenario("keeps-answering", answering)

        def busy(f):
            before = f.programs()
            (f.home / "busy").touch()
            result = f.setup(f.swap(), check=False)
            assert_failed_step(result, "upgrade-prep")
            assert b"WorkGuard busy" in result.stdout, "quit refusal did not reach setup"
            assert f.programs() == before
            f.assert_git()
            return "fake quit refusal blocks setup; real WorkGuard/GUI still require manual test"
        scenario("quit-refused", busy)

        def concurrent(f):
            app = f.swap()
            (f.home / "stop-mode").write_text("hold")
            log = (f.home / "concurrent.log").open("wb")
            try:
                f.child = SAFETY.confined_popen([str(app / "Contents/Helpers/tadpole"), "setup", "--yes", "--from", str(app / "Contents/Helpers")], env=f.env, cwd=f.home, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
                for _ in range(1800):
                    if (f.home / "held").exists():
                        break
                    if f.child.poll() is not None:
                        raise AssertionError("first setup exited before lock checkpoint")
                    time.sleep(0.05)
                else:
                    raise AssertionError("setup never reached fake bootout")
                before = f.programs()
                record_before = (f.inst / "install.json").read_bytes()
                f.assert_git()
                second = f.setup(app, check=False, json_output=False)
                assert second.returncode != 0 and b"another Tadpole change is running on this account" in second.stdout, "second setup not refused by lock"
                assert f.programs() == before
                assert (f.inst / "install.json").read_bytes() == record_before
                f.assert_git()
                (f.home / "release").touch()
                assert f.child.wait(timeout=90) == 0, "first setup failed"
                f.verify_new()
            finally:
                log.close()
            return "second setup refused while first holds lock; first completes"
        scenario("concurrent-setup", concurrent)

        def injected(f, mode, match, nth=1):
            app = f.swap()
            before = f.programs()
            # The unchanged-PATH update has seven manifest commits. The eighth
            # case opts into repairing a removed, fixture-owned PATH line, which
            # adds an actual commit; an unreachable fault must never pass.
            path_repair = match == "install.json" and nth == 8
            profile = f.home / ".zprofile"
            saved_profile = profile.read_bytes() if path_repair else None
            if path_repair:
                profile.unlink()
            setup_options = ("--add-path-line",) if path_repair else ()
            if match == "previous-record":
                old_version = json.loads((f.inst / "install.json").read_text())["version"]
                target = f.inst / "previous" / old_version / "before.json"
            else:
                target = f.inst / match
            fault = {"REHEARSE_FAULT": mode, "REHEARSE_MATCH": str(target), "REHEARSE_NTH": str(nth)}
            result = f.setup(app, *setup_options, check=False, fault=fault)
            assert (f.home / "fault-hit").exists(), "fault seam not reached (no coverage)"
            hit = (f.home / "fault-hit").read_text().strip()
            if mode == "checksum":
                assert re.fullmatch(re.escape(str(target)) + r"[0-9]+", hit), "wrong temporary copy was corrupted"
            else:
                assert hit == str(target), "wrong placement triggered the fault"
            if mode.startswith("kill"):
                assert result.returncode == -signal.SIGKILL, "setup was not SIGKILLed"
            else:
                assert result.returncode != 0, "injected failure accepted"
            if mode == "checksum":
                failed = assert_failed_step(result, "binaries")
                assert "checksum" in failed["detail"].lower(), "copy mismatch was not reported"
                assert f.programs() == before, "bad checksum replaced installed helper"
            if mode == "enospc":
                assert_failed_step(result, "binaries")
            f.assert_git()
            f.setup(app, *setup_options)
            f.verify_new()
            if path_repair:
                assert profile.read_bytes() == saved_profile, "scratch PATH line was not restored"
            return "fault reached; plain Git intact; clean rerun recovers and preserves complete OLD rollback" + ("; scratch PATH repair checked" if path_repair else "")
        scenario("helper-checksum", lambda f: injected(f, "checksum", "bin/.tadpole.tmp-"))
        scenario("disk-full-seam", lambda f: injected(f, "enospc", "bin/tadpole"))
        # Kill during every mutating part of this update: preparation, each helper,
        # pin, path line, agent bootstrap and version commit. Read-only/unchosen
        # steps have no kill seam; reported below rather than called tested.
        for name, match in (("upgrade-prep", "previous-record"), ("binaries-cli", "bin/tadpole"), ("binaries-daemon", "bin/tadpoled"), ("shim", "shimbin/git"), ("pin", "shimbin/git-shim.conf")):
            for when in ("before", "after"):
                scenario(f"kill-{name}-{when}", lambda f, m=match, w=when: injected(f, "kill-" + w, m))
        for nth in range(1, 9):
            scenario(f"kill-record-{nth}", lambda f, n=nth: injected(f, "kill-after", "install.json", n))
        def host_killed(f, event):
            app = f.swap()
            (f.home / "host-fault").write_text(event)
            result = f.setup(app, check=False)
            assert (f.home / "fault-hit").read_text() == "host:" + event, "host fault seam not reached"
            assert result.returncode == -signal.SIGKILL, "setup not SIGKILLed inside service operation"
            (f.home / "host-fault").unlink()
            f.assert_git()
            f.setup(app)
            f.verify_new()
            return "SIGKILL inside fake launchctl; clean rerun recovers with OLD rollback intact"
        for event in ("bootout", "bootstrap"):
            for when in ("before", "after"):
                scenario(f"kill-{event}-{when}", lambda f, point=event + "-" + when: host_killed(f, point))
        report.record("disk-full-volume", "SKIP", "no real volume filled/mounted; ENOSPC seam is separate")
        report.record("readonly-and-optional-steps", "SKIP", "preflight/self-test read only; enrol/app-login not chosen on update; no mid-step kill seam")
        report.record("real-launchd", "SKIP", "#307/#429 labels fixed; need injectable executable/domain/labels for a real launchd rehearsal")
        report.record("GUI-relaunch-647", "SKIP", "SPUUpdater user driver, actual WorkGuard quit, installer and app relaunch need GUI; bundle swap simulated")
    except KeyboardInterrupt:
        report.exit_code = 130
        report.record("interrupted", "FAIL", "run interrupted; remaining scenarios not evaluated")
    except SAFETY.CanaryChanged as error:
        report.record("owner-canary", "FAIL", scrub(error))
    except Exception as error:
        report.exit_code = 2
        report.record("prerequisites", "FAIL", scrub(error))
    finally:
        if canary is not None:
            try:
                canary.check("exit")
                report.canary = canary.summary()
                report.record("owner-canary", "PASS", "hard owner surfaces unchanged; keychain/live-state metadata informational; access denied by command sandbox")
            except KeyboardInterrupt:
                report.exit_code = 130
                report.canary = {"checks": canary.checks, "unchanged": None}
                report.record("interrupted", "FAIL", "exit canary interrupted; comparison incomplete")
                report.record("owner-canary", "FAIL", "exit comparison incomplete")
            except SAFETY.CanaryChanged as error:
                report.canary = {"checks": canary.checks, "unchanged": False}
                if not any(row["scenario"] == "owner-canary" and row["status"] == "FAIL" for row in report.rows):
                    report.record("owner-canary", "FAIL", scrub(error))
                report.exit_code = report.exit_code or 1
            except Exception as error:
                report.canary = {"checks": canary.checks, "unchanged": None}
                report.record("owner-canary", "FAIL", "could not read exit canary: " + scrub(error))
                report.exit_code = report.exit_code or 1
    print(f"JSON: {report.path}")
    return report.finish()


if __name__ == "__main__":
    def interrupted(_signum, _frame):
        raise KeyboardInterrupt
    signal.signal(signal.SIGTERM, interrupted)
    signal.signal(signal.SIGHUP, interrupted)
    try:
        sys.exit(main())
    except KeyboardInterrupt:
        sys.exit(130)
