#!/usr/bin/env python3
"""Scratch helpers for scripts/gui-update-run.sh (controlled GUI run of #647). No work on import.

Run only by that script, as `python3 -I -B scripts/lib-gui-update-run.py <command> ...`. It reuses the
update rehearsal's safety library (owner canary, command audit, offline crate copy) and its confined
command runner, throwaway-key and feed-item checks. It never opens an app or a window, never uses the real
release key, generate_keys or the keychain, and never writes outside the marked scratch root, except that
`bundles` reads the feed back from the scratch 127.0.0.1 server.
Exit: 0 ok, 1 check failed (canary changed, ping failed), 2 usage or refusal.
"""
import argparse
import base64
import hashlib
import http.server
import importlib.util
import json
import os
from pathlib import Path
import plistlib
import pwd
import shutil
import socket
import subprocess
import sys
import time
import urllib.parse
import urllib.request

HERE = Path(__file__).resolve().parent
REAL_ID = "io.github.dills122.tadpole"
SCRATCH_ID = REAL_ID + ".guirun"
# The scratch identifiers a bundle may get: this run's, and that of the UI check archived on 2026-12-30, so the two never
# share preferences, Sparkle caches or installer jobs.
SCRATCH_IDS = (SCRATCH_ID, REAL_ID + ".uicheck")
# Info.plist must hold an https address or the app never builds its updater (UpdateConfiguration.isUsable). This one
# passes that check and can never answer (port 9, loopback): the real http feed comes from Sparkle's documented
# user-defaults SUFeedURL override, written by the shell for the scratch identifier only.
DEAD_FEED = "https://127.0.0.1:9/appcast.xml"
INFORMATIONAL = ("login_keychains", "state")


def _load(name, filename):
    spec = importlib.util.spec_from_file_location(name, HERE / filename)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


SAFETY = _load("update_safety", "lib-update-safety.py")


def rehearsal():
    # Loaded only by the commands that run tools: it defines functions and runs nothing on import.
    return _load("update_rehearsal", "lib-update-rehearsal.py")


def account_home():
    return pwd.getpwuid(os.getuid()).pw_dir


# ---------- Info.plist ----------

def rewrite_plist(info, *, bundle_id, version, build, public_key, env):
    if bundle_id not in SCRATCH_IDS:
        raise ValueError("refusing: the scratch bundle needs one of the scratch identifiers " + ", ".join(SCRATCH_IDS))
    try:
        key_bytes = base64.b64decode(public_key, validate=True)
    except ValueError:
        key_bytes = b""
    if len(key_bytes) != 32:
        raise ValueError("refusing: the public key is not 32 bytes of base64")
    plist = plistlib.loads(Path(info).read_bytes())
    if plist.get("CFBundleIdentifier") not in (REAL_ID, bundle_id):
        raise ValueError("refusing: not a Tadpole bundle")
    plist.update({
        "CFBundleIdentifier": bundle_id,
        "CFBundleShortVersionString": version,
        "CFBundleVersion": str(build),
        "SUFeedURL": DEAD_FEED,
        "SUPublicEDKey": public_key,
        # LaunchServices applies this on EVERY launch it makes, also Sparkle's relaunch of the new bundle.
        "LSEnvironment": dict(env),
        # Plain http to the scratch 127.0.0.1 server only.
        "NSAppTransportSecurity": {"NSAllowsLocalNetworking": True, "NSExceptionDomains": {
            "127.0.0.1": {"NSExceptionAllowsInsecureHTTPLoads": True}}},
    })
    Path(info).write_bytes(plistlib.dumps(plist))


def parse_env(pairs):
    env = {}
    for pair in pairs or []:
        key, sep, value = pair.partition("=")
        if not sep or not key:
            raise ValueError("--env needs KEY=VALUE")
        env[key] = value
    return env


def cmd_plist(a):
    rewrite_plist(a.info, bundle_id=a.bundle_id, version=a.version, build=a.build, public_key=a.public_key, env=parse_env(a.env))
    return 0


# ---------- owner canary ----------

def make_canary(a):
    reader = SAFETY.real_service_state
    if a.service_file:
        reader = lambda: tuple(json.loads(Path(a.service_file).read_text()))
    app = Path(a.app_path) if a.app_path else Path("/Applications/Tadpole.app")
    return SAFETY.OwnerCanary(Path(a.home), service_reader=reader, app_path=app)


def normal(value):
    return json.loads(json.dumps(value))


def cmd_canary_snapshot(a):
    canary = make_canary(a)
    raw = Path(a.out)
    raw.write_text(json.dumps(normal(canary.before), sort_keys=True))
    raw.chmod(0o600)
    Path(a.public).write_text(json.dumps({"stage": "before", "values": SAFETY.OwnerCanary.public_values(canary.before)}, indent=1, sort_keys=True))
    print("owner canary recorded: " + ", ".join(sorted(k for k in canary.before if k not in INFORMATIONAL)))
    return 0


def cmd_canary_compare(a):
    before = json.loads(Path(a.before).read_text())
    now = normal(make_canary(a).before)
    changed = sorted(k for k in before if k not in INFORMATIONAL and before[k] != now.get(k))
    informational = {k + "_changed": before.get(k) != now.get(k) for k in INFORMATIONAL}
    Path(a.public).write_text(json.dumps({"stage": "after", "unchanged": not changed, "changed": changed,
                                          "informational": informational,
                                          "values": SAFETY.OwnerCanary.public_values(now)}, indent=1, sort_keys=True))
    if changed:
        print("owner canary CHANGED: " + ", ".join(changed))
        return 1
    print("owner canary unchanged (" + str(len([k for k in before if k not in INFORMATIONAL])) + " surfaces)")
    return 0


# ---------- background processes ----------

def cmd_spawn(a):
    """Start argv detached (new session, no terminal), write its pid. Used for the feed server, the daemon, the watcher."""
    argv = a.argv[1:] if a.argv and a.argv[0] == "--" else a.argv
    if not argv or not os.path.isabs(argv[0]):
        raise ValueError("spawn needs an absolute program path")
    env = parse_env(a.env) if a.env else {"PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "C"}
    read_end, write_end = os.pipe()
    first = os.fork()
    if first == 0:
        try:
            os.close(read_end)
            os.setsid()
            if os.fork():
                os._exit(0)
            os.chdir(a.cwd)
            log = os.open(a.log, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
            null = os.open("/dev/null", os.O_RDONLY)
            os.dup2(null, 0)
            os.dup2(log, 1)
            os.dup2(log, 2)
            os.write(write_end, str(os.getpid()).encode())
            os.close(write_end)
            os.execve(argv[0], argv, env)
        finally:
            os._exit(127)
    os.close(write_end)
    os.waitpid(first, 0)
    pid = os.read(read_end, 32).decode().strip()
    os.close(read_end)
    if not pid.isdigit():
        raise ValueError("spawn could not start " + argv[0])
    Path(a.pidfile).write_text(pid + "\n")
    print(pid)
    return 0


class FeedHandler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, fmt, *args):
        # One line per request, kept as evidence that Sparkle fetched the feed and the archive.
        sys.stderr.write(time.strftime("%Y-%m-%dT%H:%M:%S ") + (fmt % args) + "\n")
        sys.stderr.flush()


def cmd_serve(a):
    directory = str(Path(a.dir).resolve())
    handler = lambda *args, **kw: FeedHandler(*args, directory=directory, **kw)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    Path(a.port_file).write_text(str(server.server_port) + "\n")
    server.serve_forever()
    return 0


def cmd_watch(a):
    """Timeline of the scratch app: pid(s) and installed version whenever they change; stops on a file or a time limit."""
    out = Path(a.out)
    exe = a.exe
    deadline = time.time() + a.max_seconds
    last = None
    while time.time() < deadline and not Path(a.stop).exists():
        rows = subprocess.run(["/bin/ps", "-axo", "pid=,command="], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True).stdout
        pids = sorted(line.split(None, 1)[0] for line in rows.splitlines() if len(line.split(None, 1)) == 2 and line.split(None, 1)[1].split(" ")[0] == exe)
        try:
            version = plistlib.loads(Path(a.info).read_bytes()).get("CFBundleShortVersionString", "?")
        except (OSError, plistlib.InvalidFileException, ValueError):
            version = "missing"
        state = (tuple(pids), version)
        if state != last:
            with out.open("a") as stream:
                stream.write("%.1f\tpids=%s\tversion=%s\n" % (time.time(), ",".join(pids) or "-", version))
            last = state
        time.sleep(0.5)
    return 0


def cmd_daemon_policy(a):
    """Sandbox for the scratch daemon: writes only in the root, no IP network, no keychain, no real Tadpole socket."""
    root = Path(a.root).resolve()
    if not (root / ".guirun-root").is_file():
        raise ValueError("unmarked scratch root")
    Path(a.out).write_text('(version 1)\n(allow default)\n(deny file-write*)\n(allow file-write* (subpath '
                           + json.dumps(str(root), ensure_ascii=False) + ') (literal "/dev/null"))\n'
                           '(deny network-outbound (remote ip "*:*"))\n' + SAFETY.keychain_denials(account_home()))
    return 0


def cmd_rpc_ping(a):
    request = {"jsonrpc": "2.0", "tadpole": "tadpole/0", "id": 1, "method": "diagnostics.status", "params": {}}
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as conn:
        conn.settimeout(5)
        conn.connect(a.socket)
        conn.sendall(json.dumps(request).encode() + b"\n")
        data = b""
        while not data.endswith(b"\n"):
            chunk = conn.recv(65536)
            if not chunk:
                break
            data += chunk
    reply = json.loads(data)
    if "result" not in reply:
        print("daemon answered with an error")
        return 1
    print("scratch daemon answers diagnostics.status")
    return 0


# ---------- builds and the signed feed (confined by the rehearsal runner) ----------

def cmd_build_daemon(a):
    """tadpoled from the scratch source copy, offline, with a scratch Cargo home of checksum-verified cached crates."""
    r = rehearsal()
    root, home = Path(a.root).resolve(), Path(a.home).resolve()
    env = r.clean_env(root, home)
    source = Path(a.source).resolve()
    source.relative_to(root)
    cargo = shutil.which("cargo")
    if not cargo:
        raise ValueError("cargo missing; pass --daemon-bin")
    cargo_home = SAFETY.copy_offline_registry(root, source / "Cargo.lock", os.environ.get("CARGO_HOME", str(Path.home() / ".cargo")))
    build_env = dict(env)
    build_env.update({"PATH": str(Path(cargo).parent) + ":/usr/bin:/bin:/usr/sbin:/sbin", "CARGO_HOME": str(cargo_home),
                      "RUSTUP_AUTO_INSTALL": "0", "REHEARSE_NO_NETWORK": "1", "CARGO_NET_OFFLINE": "true",
                      "RUSTUP_HOME": os.environ.get("RUSTUP_HOME", str(Path.home() / ".rustup"))})
    result = r.run([cargo, "build", "--release", "--offline", "--locked", "--target-dir", root / "cargo-target", "-p", "tadpole-daemon", "--bin", "tadpoled"],
                   env=build_env, cwd=source, timeout=1200, check=False)
    Path(a.log).write_bytes(result.stdout + result.stderr)
    if result.returncode:
        raise ValueError("offline daemon build failed; see " + a.log)
    out = Path(a.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(root / "cargo-target/release/tadpoled", out)
    return 0


def sparkle_runner(r, root, tools, env):
    """Scratch copies of Sparkle's tools behind the rehearsal's cache seam and write/network/keychain sandbox."""
    copies = root / "sparkle-tools"
    copies.mkdir()
    for name in ("generate_appcast", "sign_update"):
        if not (tools / name).is_file():
            raise ValueError("Sparkle tool missing: " + str(tools / name) + " (run `cd app && swift package resolve`, or pass --sparkle-bin)")
        shutil.copy2(tools / name, copies / name)
        r.run(["/usr/bin/codesign", "--force", "--sign", "-", "--options", "0", copies / name], env=env, cwd=root)
    cache_lib = root / "cache.dylib"
    r.run(["/usr/bin/clang", "-dynamiclib", "-fobjc-arc", "-Wall", "-Wextra", "-Werror", "-framework", "Foundation", HERE / "lib-update-cache.m", "-o", cache_lib], env=env, cwd=root)
    home = Path(env["HOME"])
    (home / ".update-tools-home").touch()
    owner = account_home()
    policy = root / "sparkle.sb"
    policy.write_text('(version 1)\n(allow default)\n(deny network*)\n(deny file-read* (subpath ' + json.dumps(owner, ensure_ascii=False) + '))\n'
                      '(deny file-write*)\n(allow file-write* (subpath ' + json.dumps(str(root), ensure_ascii=False) + ') (literal "/dev/null"))\n'
                      + SAFETY.keychain_denials(owner))
    # The sandbox must refuse a write outside the root before any signing tool runs.
    outside = root.parent / (root.name + "-forbidden")
    if outside.exists():
        raise ValueError("sandbox negative-test path already exists")
    blocked = r.run(["/usr/bin/sandbox-exec", "-f", policy, "/usr/bin/touch", outside], env=env, cwd=root, check=False)
    if blocked.returncode == 0 or outside.exists():
        raise ValueError("Sparkle write sandbox did not confine writes")

    def sparkle(key, tool, *args, check=True):
        # Every signing call names the throwaway key explicitly on stdin; audit_command enforces it.
        return r.run(["/usr/bin/sandbox-exec", "-f", policy, "/usr/bin/env", "DYLD_INSERT_LIBRARIES=" + str(cache_lib), copies / tool, *args, "--ed-key-file", "-"],
                     env=env, cwd=root, input=key, timeout=120, check=check)
    return sparkle


def cmd_bundles(a):
    """OLD and NEW scratch bundles with a throwaway key, a signed feed for NEW served by the scratch server, OLD installed."""
    r = rehearsal()
    root, home = Path(a.root).resolve(), Path(a.home).resolve()
    env = r.clean_env(root, home)
    raw = Path(a.raw).resolve()
    raw.relative_to(root)
    if not (raw / "Contents/Helpers/tadpole").is_file():
        raise ValueError("raw bundle has no scratch stub helper")
    seed, public = r.throwaway_key(root, env)
    lsenv = {"CFFIXED_USER_HOME": str(home), "HOME": str(home), "TADPOLE_SOCKET": a.socket, "TMPDIR": str(root / "tmp") + "/"}
    bundles = {}
    for tag, version, build in (("old", a.old_version, a.old_build), ("new", a.new_version, a.new_build)):
        dest = root / "pristine" / tag / "Tadpole.app"
        dest.parent.mkdir(parents=True)
        r.run(["/usr/bin/ditto", raw, dest], env=env, cwd=root)
        rewrite_plist(dest / "Contents/Info.plist", bundle_id=a.bundle_id, version=version, build=build, public_key=public, env=lsenv)
        r.run(["/usr/bin/codesign", "--force", "--sign", "-", dest], env=env, cwd=root)
        r.run(["/usr/bin/codesign", "--verify", "--deep", "--strict", dest], env=env, cwd=root)
        bundles[tag] = dest
    feed_dir = root / "feed"  # made empty by the shell before the server started serving it
    if any(feed_dir.iterdir()):
        raise ValueError("feed directory is not empty")
    archive = feed_dir / ("Tadpole-" + a.new_version + ".zip")
    r.run(["/usr/bin/ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", bundles["new"], archive], env=env, cwd=root)
    base = "http://127.0.0.1:" + str(a.port) + "/"
    sparkle = sparkle_runner(r, root, Path(a.sparkle_bin), env)
    sparkle(seed, "generate_appcast", "--download-url-prefix", base, feed_dir)
    feed = feed_dir / "appcast.xml"
    if sparkle(seed, "sign_update", "--verify", feed, check=False).returncode:
        sparkle(seed, "sign_update", feed)
    sparkle(seed, "sign_update", "--verify", feed)
    seed = None  # the private half is never written anywhere; it is dropped here
    with urllib.request.urlopen(base + "appcast.xml", timeout=5) as response:
        served = response.read()
    if served != feed.read_bytes():
        raise ValueError("the scratch server does not serve the signed feed")
    item = r.feed_item(served, a.old_build, archive.read_bytes())
    if item["build"] != a.new_build or not item["url"].startswith(base):
        raise ValueError("feed item is not the NEW scratch build on the scratch server")
    with urllib.request.urlopen(item["url"], timeout=10) as response:
        if response.read() != archive.read_bytes():
            raise ValueError("served archive differs")
    installed = root / "Applications/Tadpole.app"
    installed.parent.mkdir(exist_ok=True)
    r.run(["/usr/bin/ditto", bundles["old"], installed], env=env, cwd=root)
    r.run(["/usr/bin/codesign", "--verify", "--deep", "--strict", installed], env=env, cwd=root)
    Path(a.public_out).write_text(public + "\n")
    print(json.dumps({"feed": base + "appcast.xml", "new_build": item["build"], "archive_sha256": hashlib.sha256(archive.read_bytes()).hexdigest()}))
    return 0


def main(argv):
    if sys.flags.optimize:
        print("lib-gui-update-run: refusing optimized Python (asserts are checks here)", file=sys.stderr)
        return 2
    p = argparse.ArgumentParser(prog="lib-gui-update-run.py")
    sub = p.add_subparsers(dest="command", required=True)
    s = sub.add_parser("plist")
    s.add_argument("--info", required=True); s.add_argument("--bundle-id", required=True); s.add_argument("--version", required=True)
    s.add_argument("--build", required=True, type=int); s.add_argument("--public-key", required=True); s.add_argument("--env", action="append")
    s.set_defaults(func=cmd_plist)
    for name, func in (("canary-snapshot", cmd_canary_snapshot), ("canary-compare", cmd_canary_compare)):
        s = sub.add_parser(name)
        s.add_argument("--home", required=True); s.add_argument("--public", required=True)
        s.add_argument("--service-file"); s.add_argument("--app-path")
        s.add_argument("--out" if name == "canary-snapshot" else "--before", required=True)
        s.set_defaults(func=func)
    s = sub.add_parser("spawn")
    s.add_argument("--pidfile", required=True); s.add_argument("--log", required=True); s.add_argument("--cwd", required=True)
    s.add_argument("--env", action="append"); s.add_argument("argv", nargs=argparse.REMAINDER)
    s.set_defaults(func=cmd_spawn)
    s = sub.add_parser("serve"); s.add_argument("--dir", required=True); s.add_argument("--port-file", required=True); s.set_defaults(func=cmd_serve)
    s = sub.add_parser("watch")
    s.add_argument("--exe", required=True); s.add_argument("--info", required=True); s.add_argument("--out", required=True)
    s.add_argument("--stop", required=True); s.add_argument("--max-seconds", type=int, default=1800)
    s.set_defaults(func=cmd_watch)
    s = sub.add_parser("daemon-policy"); s.add_argument("--root", required=True); s.add_argument("--out", required=True)
    s.set_defaults(func=cmd_daemon_policy)
    s = sub.add_parser("rpc-ping"); s.add_argument("--socket", required=True); s.set_defaults(func=cmd_rpc_ping)
    s = sub.add_parser("build-daemon")
    for opt in ("--root", "--home", "--source", "--out", "--log"):
        s.add_argument(opt, required=True)
    s.set_defaults(func=cmd_build_daemon)
    s = sub.add_parser("bundles")
    for opt in ("--root", "--home", "--raw", "--socket", "--sparkle-bin", "--old-version", "--new-version", "--public-out"):
        s.add_argument(opt, required=True)
    for opt in ("--old-build", "--new-build", "--port"):
        s.add_argument(opt, required=True, type=int)
    s.add_argument("--bundle-id", default=SCRATCH_ID, choices=SCRATCH_IDS)
    s.set_defaults(func=cmd_bundles)
    a = p.parse_args(argv)
    try:
        return a.func(a)
    except (ValueError, AssertionError, OSError) as error:
        print("lib-gui-update-run: " + str(error), file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
