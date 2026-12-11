"""Safety checks for the on-demand update rehearsal; no work on import.

The one real launchctl operation is a read-only, fixed service-state canary.
Signing-tool access is always explicit; snapshots never print account data.
"""
import ctypes
import hashlib
import json
import os
import pwd
from pathlib import Path
import re
import stat
import subprocess

REAL_LABEL = "io.github.dills122.tadpole.service"
FAKE_LABEL = "ao.rehearsal.tadpole.service".ljust(len(REAL_LABEL), "_")


class CanaryChanged(RuntimeError):
    pass


def effective_command(argv):
    args = [str(a) for a in argv]
    while args:
        name = Path(args[0]).name
        if name == "sandbox-exec" and len(args) >= 4 and args[1] == "-f":
            args = args[3:]
        elif name == "env":
            args = args[1:]
            while args and (args[0] == "-i" or "=" in args[0]):
                args = args[1:]
        else:
            return args
    raise ValueError("empty command")


def audit_command(argv):
    args = effective_command(argv)
    name = Path(args[0]).name
    if name in ("generate_keys", "security", "launchctl", "osascript"):
        raise ValueError("real host/keychain command is forbidden in the command runner")
    if name in ("sign_update", "generate_appcast"):
        positions = [i for i, a in enumerate(args) if a == "--ed-key-file"]
        if len(positions) != 1 or positions[0] + 1 >= len(args) or args[positions[0] + 1] != "-":
            raise ValueError("Sparkle requires exactly one explicit throwaway --ed-key-file -")
        if "-s" in args or "--account" in args:
            raise ValueError("Sparkle account/private-key argv options are forbidden")


def guard_scope(root, home, prefix=None):
    root, home = Path(root).resolve(), Path(home).resolve()
    if not (root / ".tadpole-scratch").is_file() or home == root:
        raise ValueError("unmarked root or invalid scratch HOME")
    home.relative_to(root)
    if prefix is not None:
        Path(prefix).resolve().relative_to(home)


def binary_preflight(data, account_home):
    forbidden = (b"/bin/launchctl", b"/usr/bin/osascript", REAL_LABEL.encode(),
                 os.fsencode(Path(account_home) / ".tadpole"),
                 os.fsencode(Path(account_home) / "Library/Application Support/Tadpole"))
    if any(value in data for value in forbidden):
        raise ValueError("patched helper still references a real host command, label or account install path")


def _metadata(path):
    try:
        s = path.lstat()
        return (s.st_mode, s.st_dev, s.st_ino, s.st_size, s.st_mtime_ns)
    except FileNotFoundError:
        return None


def _digest_file(path):
    metadata = _metadata(path)
    if metadata is None:
        return None
    if stat.S_ISLNK(metadata[0]):
        return (metadata, hashlib.sha256(os.fsencode(os.readlink(path))).hexdigest())
    if not stat.S_ISREG(metadata[0]):
        return (metadata, None)
    digest = hashlib.sha256()
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW)
    with os.fdopen(fd, "rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return (metadata, digest.hexdigest())


def _listing(path):
    if not path.exists():
        return None
    # os.walk does not follow symlinked directories. No file contents are read.
    rows = [(".", _metadata(path))]
    for current, dirs, files in os.walk(path, followlinks=False):
        for name in sorted(dirs + files):
            entry = Path(current) / name
            rows.append((str(entry.relative_to(path)), _metadata(entry)))
    return sorted(rows)


def real_service_state():
    # Deliberate READ ONLY exception to audit_command. Never bootstrap/bootout,
    # never execute anything selected by a record, PATH, or external input.
    result = subprocess.run(["/bin/launchctl", "print", f"gui/{os.getuid()}/{REAL_LABEL}"],
                            env={"PATH": "/usr/bin:/bin", "LC_ALL": "C"},
                            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                            stderr=subprocess.PIPE, timeout=10)
    if result.returncode:
        # A missing job is stable too; other failures cannot establish a canary.
        text = result.stderr.decode(errors="replace")
        if "Could not find service" not in text:
            raise ValueError("cannot read the real service-state canary")
        return ("absent", None)
    text = result.stdout.decode(errors="replace")
    state = re.search(r"^\s*state = ([^\n]+)", text, re.M)
    pid = re.search(r"^\s*pid = ([0-9]+)", text, re.M)
    if not state:
        raise ValueError("real service-state canary has no state")
    return (state[1].strip(), int(pid[1]) if pid else None)


def bootstrap_lookup(name):
    # Public service-name lookup only; never calls a Security/keychain API.
    # The parent performs the positive control; every subprocess has the deny.
    if name != "com.apple.SecurityServer" and not name.startswith(("com.apple.securityd", "com.apple.security.")):
        raise ValueError("unexpected bootstrap probe name")
    library = ctypes.CDLL("/usr/lib/libSystem.B.dylib")
    library.bootstrap_look_up.argtypes = (ctypes.c_uint, ctypes.c_char_p, ctypes.POINTER(ctypes.c_uint))
    library.bootstrap_look_up.restype = ctypes.c_int
    port = ctypes.c_uint()
    result = library.bootstrap_look_up(ctypes.c_uint.in_dll(library, "bootstrap_port").value, name.encode(), ctypes.byref(port))
    if result == 0:
        library.mach_port_deallocate(ctypes.c_uint.in_dll(library, "mach_task_self_").value, port.value)
    return result


def keychain_denials(account_home, security_program="/usr/bin/security"):
    quote = lambda value: json.dumps(str(value), ensure_ascii=False)
    state = quote(Path(account_home) / "Library/Application Support/Tadpole")
    return ('(deny network-outbound (remote unix-socket (subpath ' + state + ')))\n'
            '(deny file-read-data (subpath ' + state + '))\n'
            '(deny process-exec (literal ' + quote(security_program) + '))\n'
            '(deny file-read* file-write* (subpath ' + quote(Path(account_home) / "Library/Keychains") + '))\n'
            '(deny mach-lookup (global-name "com.apple.SecurityServer") '
            '(global-name-prefix "com.apple.securityd") (global-name-prefix "com.apple.security."))\n')


class OwnerCanary:
    def __init__(self, home, service_reader=real_service_state, app_path=Path("/Applications/Tadpole.app")):
        self.home = Path(home)
        self.app_path = Path(app_path)
        self.service_reader = service_reader
        self.checks = 0
        self.violated = False
        self.before = self.snapshot()
        self.after = self.before

    def snapshot(self):
        install = self.home / ".tadpole"
        binary_dir = install / "bin"
        binaries = {p.name: _digest_file(p) for p in sorted(binary_dir.iterdir())} if binary_dir.exists() else None
        socket_path = self.home / "Library/Application Support/Tadpole/tadpole.sock"
        socket_meta = _metadata(socket_path)
        return {"service": self.service_reader(),
                "socket_inode": socket_meta[1:3] if socket_meta else None,
                "binaries": binaries,
                "shim": _digest_file(install / "shimbin/git"),
                "install_record": _digest_file(install / "install.json"),
                "agent": _digest_file(self.home / "Library/LaunchAgents" / (REAL_LABEL + ".plist")),
                "app_bundle": _metadata(self.app_path),
                "app_bundle_contents": _listing(self.app_path),
                "shell_profile": _digest_file(self.home / ".zprofile"),
                "state": _listing(self.home / "Library/Application Support/Tadpole"),
                "sparkle_cache": _listing(self.home / "Library/Caches/Sparkle_generate_appcast"),
                "login_keychains": {n: _metadata(self.home / "Library/Keychains" / n) for n in ("login.keychain-db", "login.keychain")}}

    def check(self, stage):
        self.after = self.snapshot()
        self.checks += 1
        # An equal-duration quiet control changed this file with NO harness.
        # Metadata is evidence, not attribution. Access is prevented by the
        # command sandbox. Live daemon state metadata is informational too;
        # state writes and socket connections are denied to commands.
        changed = [name for name in self.before if name not in ("login_keychains", "state") and self.before[name] != self.after[name]]
        if changed:
            self.violated = True
        if self.violated:
            raise CanaryChanged(f"owner canary changed at {stage}: " + ", ".join(changed) + "; run aborted; cause not attributed")

    @staticmethod
    def public_values(snapshot):
        def metadata(value):
            return {"device": value[1], "inode": value[2], "size": value[3], "mtime_ns": value[4]} if value else None
        def digest(value):
            return value[1] if value else None
        def listing(value):
            return {"entries": len(value), "listing_sha256": hashlib.sha256(json.dumps(value, sort_keys=True).encode()).hexdigest()} if value else None
        return {"service": snapshot["service"], "socket_inode": snapshot["socket_inode"],
                "binaries_sha256": {name: digest(value) for name, value in snapshot["binaries"].items()} if snapshot["binaries"] is not None else None,
                "install_record_sha256": digest(snapshot["install_record"]),
                "shim_sha256": digest(snapshot["shim"]), "agent_sha256": digest(snapshot["agent"]),
                "app_bundle": metadata(snapshot["app_bundle"]),
                "app_bundle_contents": listing(snapshot["app_bundle_contents"]),
                "shell_profile_sha256": digest(snapshot["shell_profile"]),
                "state": listing(snapshot["state"]),
                "sparkle_cache": listing(snapshot["sparkle_cache"]),
                "login_keychains": {name: metadata(value) for name, value in snapshot["login_keychains"].items()}}

    def summary(self):
        baseline = json.dumps(self.before, sort_keys=True).encode()
        return {"checks": self.checks, "baseline_sha256": hashlib.sha256(baseline).hexdigest(),
                "surfaces": sorted(name for name in self.before if name not in ("login_keychains", "state")),
                "unchanged": not self.violated,
                "informational": {"login_keychains_changed": self.before["login_keychains"] != self.after["login_keychains"],
                                  "state_changed": self.before["state"] != self.after["state"]},
                "before": self.public_values(self.before), "after": self.public_values(self.after)}


def confined_popen(argv, *, env, cwd, **options):
    audit_command(argv)
    environment = dict(env)
    root_value = environment.get("REHEARSE_ROOT")
    if not root_value:
        raise ValueError("REHEARSE_ROOT is required; refusing unsandboxed command")
    if root_value:
        root = Path(root_value).resolve()
        guard_scope(root, environment["HOME"])
        Path(cwd).resolve().relative_to(root)
        no_network = environment.get("REHEARSE_NO_NETWORK") == "1"
        denials = keychain_denials(pwd.getpwuid(os.getuid()).pw_dir)
        explicit_profile = len(argv) >= 4 and Path(str(argv[0])).name == "sandbox-exec" and str(argv[1]) == "-f"
        if explicit_profile:
            profile = Path(argv[2]).resolve()
            profile.relative_to(root)
            text = profile.read_text()
            if "(deny file-write*)" not in text or json.dumps(str(root), ensure_ascii=False) not in text or denials not in text:
                raise ValueError("explicit sandbox lacks scratch write confinement")
            return subprocess.Popen(list(map(str, argv)), env=environment, cwd=cwd, **options)
        policy = root / ("commands-offline.sb" if no_network else "commands.sb")
        if not policy.exists():
            policy.write_text('(version 1)\n(allow default)\n(deny file-write*)\n(allow file-write* (subpath ' + json.dumps(str(root), ensure_ascii=False) + ') (literal "/dev/null"))\n' + ('(deny network*)\n' if no_network else '') + denials)
        prefix = ["/usr/bin/sandbox-exec", "-f", str(policy)]
        injection = environment.pop("DYLD_INSERT_LIBRARIES", None)
        if injection:
            Path(effective_command(argv)[0]).resolve().relative_to(root)
            Path(injection).resolve().relative_to(root)
            prefix += ["/usr/bin/env", "DYLD_INSERT_LIBRARIES=" + injection]
        argv = [*prefix, *map(str, argv)]
    return subprocess.Popen(argv, env=environment, cwd=cwd, **options)


def copy_offline_registry(root, lockfile, original_home):
    """Copy only checksum-verified public crate archives and needed sparse entries.

    No account Cargo config, credentials, Git dependency caches or source checkouts
    are copied. Cargo unpacks archives and writes locks only in this new HOME.
    """
    import shutil
    destination = root / "cargo-home"
    destination.mkdir()
    packages = []
    for block in lockfile.read_text().split("[[package]]")[1:]:
        fields = dict(re.findall(r'^([a-z]+) = "([^"\n]+)"$', block, re.M))
        source = fields.get("source")
        if source is None:
            continue
        if source != "registry+https://github.com/rust-lang/crates.io-index":
            raise ValueError("offline rehearsal supports cached public crates only; supply trusted binary directories")
        packages.append(fields)
    registry = Path(original_home) / "registry"
    candidates = sorted((registry / "index").glob("index.crates.io-*"))
    index = next((p for p in candidates if (p / "config.json").is_file()), None)
    if index is None:
        raise ValueError("no cached public sparse registry; supply trusted binary directories")
    config = json.loads((index / "config.json").read_text())
    if not config.get("dl", "").startswith("https://static.crates.io/"):
        raise ValueError("cached registry is not the public crates.io registry")
    new_index = destination / "registry/index" / index.name
    new_index.mkdir(parents=True)
    shutil.copyfile(index / "config.json", new_index / "config.json")
    for package in packages:
        name, version = package["name"], package["version"]
        if not re.fullmatch(r"[A-Za-z0-9_-]+", name) or not re.fullmatch(r"[0-9A-Za-z.+_-]+", version):
            raise ValueError("invalid package identifier in Cargo.lock")
        archive = registry / "cache" / index.name / f"{name}-{version}.crate"
        if not archive.is_file() or archive.is_symlink():
            raise ValueError("required public crate archive is not cached; no download attempted")
        if hashlib.sha256(archive.read_bytes()).hexdigest() != package.get("checksum"):
            raise ValueError("cached public crate archive checksum differs from Cargo.lock")
        new_archive = destination / "registry/cache" / index.name / archive.name
        new_archive.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(archive, new_archive)
        n = name.lower()
        relative = (f"1/{n}" if len(n) == 1 else f"2/{n}" if len(n) == 2 else f"3/{n[0]}/{n}" if len(n) == 3 else f"{n[:2]}/{n[2:4]}/{n}")
        entry = index / ".cache" / relative
        if not entry.is_file() or entry.is_symlink():
            raise ValueError("required sparse registry entry is not cached; no download attempted")
        target = new_index / ".cache" / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(entry, target)
    (destination / "config.toml").write_text('[net]\noffline = true\n[registries.crates-io]\nprotocol = "sparse"\n')
    return destination
