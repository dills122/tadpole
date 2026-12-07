#!/usr/bin/env python3
"""Read-only lockfile facts of one checked-out repository (CORPUS-1).

    python3 -I lockfacts.py <checkout-dir> <id>   -> one JSON object on stdout

Reads the tracked lockfiles with `git ls-files` and the files themselves. It
never runs a package manager, never installs and never writes. The numbers
feed the node-deps spike: how many packages, how many have install scripts,
how many are not plain registry tarballs. Counts are line- and key-based; the
formats are not parsed beyond that.
"""
import json, os, re, subprocess, sys

LOCK_NAMES = {"package-lock.json", "npm-shrinkwrap.json", "yarn.lock", "pnpm-lock.yaml", "bun.lock", "bun.lockb"}
REGISTRY = ("https://registry.npmjs.org/", "https://registry.yarnpkg.com/")


def tracked(root):
    env = {"PATH": os.environ.get("PATH", ""), "HOME": root, "GIT_CONFIG_GLOBAL": "/dev/null",
           "GIT_CONFIG_SYSTEM": "/dev/null", "GIT_OPTIONAL_LOCKS": "0"}
    out = subprocess.run(["git", "ls-files", "-z"], cwd=root, env=env, capture_output=True, check=True).stdout
    return [p.decode(errors="replace") for p in out.split(b"\0") if p]


def npm(text):
    j = json.loads(text)
    pk = j.get("packages") or {}
    out = {"lockfileVersion": j.get("lockfileVersion")}
    if pk:
        ents = [v for k, v in pk.items() if k != ""]
        out["packages"] = len(ents)
        out["has_install_script"] = sum(1 for v in ents if v.get("hasInstallScript"))
        out["links"] = sum(1 for v in ents if v.get("link"))
        out["no_integrity"] = sum(1 for v in ents if not v.get("link") and not v.get("integrity"))
        out["non_registry_resolved"] = sum(1 for v in ents if v.get("resolved") and not v["resolved"].startswith(REGISTRY))
        out["dev"] = sum(1 for v in ents if v.get("dev"))
        out["optional"] = sum(1 for v in ents if v.get("optional"))
        out["platform_constrained"] = sum(1 for v in ents if v.get("os") or v.get("cpu"))
        out["nested_node_modules_paths"] = sum(1 for k in pk if k.count("node_modules/") > 1)
    deps = j.get("dependencies") or {}
    if deps and not pk:
        def walk(d):
            n = 0
            for v in d.values():
                n += 1 + walk(v.get("dependencies") or {})
            return n
        out["packages"] = walk(deps)
        out["legacy_format_only"] = True
    return out


def yarn(text):
    if "__metadata:" in text[:3000]:
        ents = len(re.findall(r'^"?[^\s#_][^\n]*:\n', text, re.M)) - 1
        return {"flavor": "berry", "entries": ents,
                "workspace_entries": len(re.findall(r"^\s+linkType: soft", text, re.M)),
                "checksums": len(re.findall(r"^\s+checksum:", text, re.M)),
                "platform_conditions": len(re.findall(r"^\s+conditions:", text, re.M)),
                "git_or_patch_resolutions": len(re.findall(r'^\s+resolution: "[^"]*(?:@patch:|@https://github|git)', text, re.M))}
    res = re.findall(r'^\s+resolved "([^"]+)"', text, re.M)
    return {"flavor": "classic", "entries": len(re.findall(r"^[^\s#][^\n]*:\n", text, re.M)),
            "resolved": len(res), "non_registry_resolved": sum(1 for r in res if not r.startswith(REGISTRY)),
            "no_integrity": len(res) - len(re.findall(r"^\s+integrity ", text, re.M))}


def pnpm(text):
    ver = re.search(r"^lockfileVersion:\s*['\"]?([\d.]+)", text, re.M)
    sect = {}
    cur = None
    for line in text.splitlines():
        m = re.match(r"^([A-Za-z]+):", line)
        if m:
            cur = m.group(1)
            sect.setdefault(cur, 0)
            continue
        if cur and re.match(r"^  \S.*:\s*$|^  \S[^\n]*: ", line) and not line.startswith("   "):
            sect[cur] += 1
    return {"lockfileVersion": ver.group(1) if ver else None,
            "packages": sect.get("packages", 0), "snapshots": sect.get("snapshots", 0),
            "importers": sect.get("importers", 0),
            "requires_build": len(re.findall(r"^\s+requiresBuild: true", text, re.M)),
            "tarball_or_git_resolutions": len(re.findall(r"resolution: \{(?:tarball|repo|type)", text)),
            "platform_constrained": len(re.findall(r"^\s+(?:os|cpu): ", text, re.M))}


def main(root, ident):
    files = [p for p in tracked(root) if os.path.basename(p) in LOCK_NAMES and "node_modules/" not in p]
    files.sort(key=lambda p: (p.count("/"), p))
    out = {"record": "lockfacts", "id": ident, "lockfiles": []}
    for p in files[:12]:
        full = os.path.join(root, p)
        base = os.path.basename(p)
        ent = {"path": p, "bytes": os.path.getsize(full)}
        try:
            if base.endswith(".lockb"):
                ent["kind"] = "bun-binary"
            else:
                text = open(full, encoding="utf-8", errors="replace").read()
                if base in ("package-lock.json", "npm-shrinkwrap.json"):
                    ent["kind"] = "npm" if base == "package-lock.json" else "npm-shrinkwrap"
                    ent.update(npm(text))
                elif base == "yarn.lock":
                    ent["kind"] = "yarn"
                    ent.update(yarn(text))
                elif base == "pnpm-lock.yaml":
                    ent["kind"] = "pnpm"
                    ent.update(pnpm(text))
                else:
                    ent["kind"] = "bun"
                    ent["lockfileVersion"] = (re.search(r'"lockfileVersion":\s*(\d+)', text) or [None, None])[1]
        except Exception as e:
            ent["error"] = str(e)[:120]
        out["lockfiles"].append(ent)
    out["lockfiles_total"] = len(files)
    print(json.dumps(out, sort_keys=True))


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
