#!/usr/bin/env python3
"""Shallow, read-only probe of one public repository (CORPUS-1).

    python3 -I probe.py <https-url> <default-branch>   -> one JSON object on stdout

Makes a throwaway `git clone --depth 1 --filter=blob:none --no-checkout` in a
temp dir (trees only, no checkout, no install, no build), reads the tree and a
few manifests with `git show`, prints classification facts, and deletes the
temp dir. Nothing is written outside the temp dir. Facts come from the clone,
not from memory.
"""
import json, os, re, shutil, subprocess, sys, tempfile

LOCKS = {
    "package-lock.json": "npm", "npm-shrinkwrap.json": "npm-shrinkwrap",
    "yarn.lock": "yarn", "pnpm-lock.yaml": "pnpm", "bun.lockb": "bun-binary",
    "bun.lock": "bun",
}


def git(cwd, *args, check=True):
    env = {
        "PATH": os.environ.get("PATH", ""), "HOME": cwd,
        "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null",
        "GIT_CONFIG_NOSYSTEM": "1", "GIT_TERMINAL_PROMPT": "0",
        "GIT_LFS_SKIP_SMUDGE": "1",
    }
    p = subprocess.run(["nice", "-n", "10", "git", *args], cwd=cwd, env=env,
                       capture_output=True, timeout=300)
    if check and p.returncode:
        raise RuntimeError(p.stderr.decode(errors="replace")[:300])
    return p.stdout


def show(cwd, path):
    try:
        return git(cwd, "show", f"HEAD:{path}")
    except Exception:
        return None


def lock_version(kind, data):
    text = data.decode(errors="replace")
    if kind == "npm":
        m = re.search(r'"lockfileVersion"\s*:\s*(\d+)', text[:4000])
        return f"v{m.group(1)}" if m else "v1-implied"
    if kind == "yarn":
        if "__metadata:" in text[:2000]:
            m = re.search(r"^\s*version:\s*(\d+)", text, re.M)
            return "berry-v" + (m.group(1) if m else "?")
        return "classic"
    if kind == "pnpm":
        m = re.search(r"^lockfileVersion:\s*['\"]?([\d.]+)", text, re.M)
        return m.group(1) if m else "?"
    return None


def main(url, branch):
    tmp = tempfile.mkdtemp(prefix="corpus-probe-")
    try:
        git(tmp, "clone", "--quiet", "--depth", "1", "--filter=blob:none",
            "--no-checkout", "--branch", branch, url, "r")
        r = os.path.join(tmp, "r")
        head = git(r, "rev-parse", "HEAD").decode().strip()
        tree = git(r, "ls-tree", "-r", "-z", "--full-tree", "HEAD").split(b"\0")
        files, gitlinks, links = [], [], 0
        for rec in tree:
            if not rec:
                continue
            meta, _, path = rec.partition(b"\t")
            mode, typ, _sha = meta.split(b" ")
            p = path.decode(errors="replace")
            if typ == b"commit":
                gitlinks.append(p)
            else:
                files.append(p)
                if mode == b"120000":
                    links += 1
        base = lambda p: p.rsplit("/", 1)[-1]
        out = {
            "head": head, "tracked_files": len(files), "symlinks": links,
            "gitlinks": gitlinks,
            "has_package_json": "package.json" in files,
            "nested_package_json": sum(1 for p in files
                                        if base(p) == "package.json" and "/" in p
                                        and "node_modules/" not in p),
            "node_modules_tracked": sum(1 for p in files if "node_modules/" in p),
            "build_dirs_tracked": sorted({p.split("/")[0] for p in files if
                                          "/" in p and p.split("/")[0] in
                                          ("dist", "build", "out", ".next", "coverage")}),
            "binding_gyp": any(base(p) == "binding.gyp" for p in files),
            "gitmodules": ".gitmodules" in files,
            "gitattributes_files": [p for p in files if base(p) == ".gitattributes"],
            "editorconfig": ".editorconfig" in files,
            "lockfiles": {},
        }
        for p in files:
            if base(p) in LOCKS and "node_modules/" not in p:
                d = show(r, p)
                kind = LOCKS[base(p)]
                out["lockfiles"][p] = {
                    "kind": kind,
                    "version": lock_version(kind, d) if d else None,
                    "bytes": len(d) if d else None,
                }
        attrs = []
        for p in out["gitattributes_files"][:5]:
            d = show(r, p)
            if d:
                attrs.append(d.decode(errors="replace"))
        atext = "\n".join(attrs)
        out["attr_lines"] = [l.strip() for l in atext.splitlines()
                             if l.strip() and not l.strip().startswith("#")][:20]
        out["lfs"] = "filter=lfs" in atext
        out["attr_eol"] = bool(re.search(r"\beol=|\btext\b|-text|text=auto|crlf", atext))
        out["attr_filter_ident"] = bool(re.search(r"\bfilter=|\bident\b|working-tree-encoding", atext))
        pj = show(r, "package.json") if out["has_package_json"] else None
        if pj:
            try:
                j = json.loads(pj)
                s = j.get("scripts") or {}
                out["pkg"] = {
                    "name": j.get("name"), "version": j.get("version"),
                    "private": j.get("private"), "type": j.get("type"),
                    "engines": j.get("engines"),
                    "packageManager": j.get("packageManager"),
                    "workspaces": bool(j.get("workspaces")),
                    "install_scripts": sorted(k for k in s if k in
                                              ("preinstall", "install", "postinstall", "prepare")),
                    "deps": len(j.get("dependencies") or {}),
                    "devDeps": len(j.get("devDependencies") or {}),
                }
            except Exception as e:
                out["pkg"] = {"error": "unparseable package.json"}
        out["pnpm_workspace"] = "pnpm-workspace.yaml" in files
        out["lerna"] = "lerna.json" in files
        out["yarnrc_yml"] = ".yarnrc.yml" in files
        out["yarn_pnp_cache_tracked"] = sum(1 for p in files if p.startswith(".yarn/cache/") or p.startswith(".yarn/releases/"))
        out["sparse_hint"] = False
        # first commit date of the full history needs full fetch: use API-side createdAt instead.
        print(json.dumps(out, sort_keys=True))
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    try:
        main(sys.argv[1], sys.argv[2])
    except Exception as e:
        print(json.dumps({"error": str(e)[:300]}))
        sys.exit(0)
