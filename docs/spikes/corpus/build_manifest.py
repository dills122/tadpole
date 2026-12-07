#!/usr/bin/env python3
"""Builds manifest.json and the summary table of README.md (CORPUS-1).

    python3 -I build_manifest.py            # writes manifest.json, manifest-table.md

Offline. Inputs are the raw data under data/ (owner-public-meta.json,
probes-owner.jsonl, oss-meta.json, probes-oss.jsonl) that `probe.py` and the
GitHub API produced on 2026-12-07. The picks and the one-line reasons are
below; every classification column comes from the probe of the pinned commit,
not from memory. `sha` is the default-branch tip the probe saw, and
`scripts/corpus-fetch.sh` checks the full clone out at exactly that commit.
"""
import json, os

HERE = os.path.dirname(os.path.abspath(__file__))
D = lambda n: os.path.join(HERE, "data", n)
MAX_KIB = 500 * 1024  # skip and record anything over 500 MiB

# Corpus A: the owner's public repositories (account dills122), by name.
A_PICK = {
    "Employee-Manager": "2017 npm lockfile v1; tracked build output; archived",
    "hsd": "fork, npm lockfile v1, long history in few files",
    "chitter-chatter": "2019 npm lockfile v1; archived",
    "solana-example-helloworld": "fork, lockfile v1, postinstall script, gitlink in the tree",
    "currency-exchange-rates-app": "2021 TypeScript, lockfile v1",
    "Stock-Talk": "2018 npm lockfile v2",
    "angular-seo": "fork, npm lockfile v2, 349 files in 26 MiB",
    "mtg-processor": "archived, npm-shrinkwrap.json instead of package-lock",
    "Portfolio-Manager": "2018, no lockfile, tracked build/dist, postinstall",
    "Pokemon-FS": "TypeScript, no lockfile",
    "dockerize-nodejs-addressbook": "TypeScript, no lockfile, eol attributes",
    "nedb": "fork, npm lockfile v3, 2026, tiny",
    "independent-reviewer": "2026 npm lockfile v3",
    "extension": "fork, yarn classic workspaces, tracked dist, postinstall",
    "endo": "fork, yarn classic workspaces, many tracked files, tracked node_modules paths",
    "hd-keyring": "fork, yarn classic, prepare script",
    "MTG-Card-Analyzer": "pnpm lock 9, 2019 repo with recent activity",
    "footy-stats": "pnpm lock 9, 2025",
    "forage": "pnpm workspace, 2026",
    "trove": "no root lockfile; pnpm locks of two versions nested; eol attributes",
    "wap-labs": "workspace with root and nested locks of several kinds, Rust and JS",
    "scriptc": "fork, pnpm workspace, 16k files, 2k tracked node_modules paths",
    "llrt": "fork, yarn classic workspace, gitlinks in the tree",
    "package-spelunker": "pnpm workspace, tracked node_modules paths",
    "reef": "bun lockfile at the root, Kotlin app with a JS part",
    "pnpm": "fork of the pnpm monorepo: workspace, nested lockfiles of every npm version, gyp, the largest own repo that fits the guard",
}
# Over the 500 MiB guard: recorded, never cloned.
A_SKIP = {
    "agent-orchestrator": "over 500 MiB (about 1.0 GiB): the owner's largest public repo",
    "winget-pkgs": "over 500 MiB (about 820 MiB), 650k tracked files, not a Node repo",
}
PARTIAL_ROWS = ["dills122/nedb", "expressjs/express"]

# Corpus B: well-known open source, one line each.
B_PICK = {
    "expressjs/express": "old-style npm package: small, no lockfile, long history",
    "lodash/lodash": "npm lockfile v1, tracked dist/ output, eol attributes",
    "babel/babel": "yarn berry monorepo, 30k tracked files, postinstall",
    "jestjs/jest": "yarn berry monorepo, longest history of the picks",
    "prettier/prettier": "yarn berry (root lock) and a nested yarn classic lock, eol attributes",
    "vuejs/core": "pnpm lock 9 monorepo, pre/postinstall scripts",
    "vitejs/vite": "pnpm monorepo with a nested yarn classic lock, 3k files",
    "sveltejs/svelte": "pnpm lock 9 monorepo, 10k files",
    "eslint/eslint": "plugin ecosystem host, workspaces, no root lockfile, tracked node_modules paths",
    "typescript-eslint/typescript-eslint": "plugin ecosystem monorepo, pnpm, eol attributes, 7k files",
    "sass/node-sass": "native addon (binding.gyp) with install/postinstall scripts; archived",
    "nodegit/nodegit": "native addon, git submodule(s) in the tree, npm lock v2; archived",
    "mozilla/pdf.js": "npm lockfile v3, eol attributes, a large history for a JS app",
    "webpack/webpack": "105k tracked files, gitlinks, tracked node_modules paths, 452 MiB: the stress case just under the guard",
    "jquery/jquery": "eol attributes, tracked build output, prepare script",
    "nodejs/node-gyp": "native-addon tooling, binding.gyp, tracked node_modules paths",
    "Pi3AI/ScholarWiki": "Git LFS repository (filter=lfs in .gitattributes); not a Node repo, the only LFS case",
}
B_SKIP = {
    "facebook/react": "over 500 MiB (1.1 GiB): yarn classic monorepo; not fetched, facts not verified",
    "microsoft/TypeScript": "over 500 MiB (2.8 GiB): large TypeScript repo; not fetched, facts not verified",
    "vercel/next.js": "over 500 MiB (2.5 GiB); not fetched, facts not verified",
    "yarnpkg/berry": "over 500 MiB (2.8 GiB); not fetched, facts not verified",
    "TryGhost/Ghost": "over 500 MiB (643 MiB); not fetched, facts not verified",
}


# The API reports the repository's current full name.
API_NAME = {"facebook/react": "react/react"}


def lines(path):
    out = {}
    for l in open(path):
        d = json.loads(l)
        out[d["name"]] = d  # a later line replaces an earlier one
    return out


def classify(p):
    """Classification columns from one probe."""
    if p is None or "error" in p:
        return {"error": (p or {}).get("error", "no probe")}
    root = {k: v for k, v in p["lockfiles"].items() if "/" not in k}
    pk = p.get("pkg") or {}
    kinds = sorted({f"{v['kind']}:{v['version']}" if v.get("version") else v["kind"] for v in root.values()})
    return {
        "package_manager_lockfiles": kinds or ["none"],
        "package_manager_field": pk.get("packageManager"),
        "workspaces": bool(pk.get("workspaces") or p.get("pnpm_workspace") or p.get("lerna")),
        "nested_package_json": p["nested_package_json"],
        "engines": pk.get("engines"),
        "install_scripts": pk.get("install_scripts", []),
        "binding_gyp": p["binding_gyp"],
        "submodules": bool(p["gitmodules"] or p["gitlinks"]),
        "gitlinks": len(p["gitlinks"]),
        "lfs": p["lfs"],
        "eol_attributes": p["attr_eol"],
        "filter_or_ident_attributes": p["attr_filter_ident"],
        "tracked_files_at_pin": p["tracked_files"],
        "node_modules_tracked_paths": p["node_modules_tracked"],
        "build_dirs_tracked": p["build_dirs_tracked"],
        "symlinks": p["symlinks"],
        "has_package_json": p["has_package_json"],
        "nested_lockfiles": sorted(k for k in p["lockfiles"] if "/" in k)[:10],
    }


def main():
    owner_meta = {r["name"]: r for r in json.load(open(D("owner-public-meta.json")))}
    owner_probe = lines(D("probes-owner.jsonl"))
    oss_meta = {r["id"]: r for r in json.load(open(D("oss-meta.json")))}
    oss_probe = lines(D("probes-oss.jsonl"))
    repos = []

    def add(set_, ident, url, meta, probe, why, skip=None):
        entry = {
            "id": ident, "set": set_, "url": url, "why": why,
            "default_branch": meta["default_branch"],
            "sha": (probe or {}).get("head"),
            "created": meta["created"][:10], "pushed": meta["pushed"][:10],
            "fork": meta["fork"], "archived": meta["archived"],
            "language": meta["language"], "api_size_kib": meta["size_kib"],
        }
        if skip:
            entry["status"] = "skipped"
            entry["skip_reason"] = skip
            entry["facts_verified"] = False
            entry["sha"] = None
        else:
            entry["status"] = "selected"
            entry["facts_verified"] = True
            if meta["size_kib"] > MAX_KIB:
                raise SystemExit(f"{ident}: over the guard but not marked skipped")
            entry["class"] = classify(probe)
        repos.append(entry)

    for name, why in {**A_PICK, **A_SKIP}.items():
        m = owner_meta[name]
        meta = {
            "default_branch": m["defaultBranchRef"]["name"], "created": m["createdAt"],
            "pushed": m["pushedAt"], "fork": m["isFork"], "archived": m["isArchived"],
            "language": m["language"], "size_kib": m["diskUsage"],
        }
        add("A", f"dills122/{name}", m["url"] + ".git", meta, owner_probe.get(name), why,
            A_SKIP.get(name))
    for ident, why in {**B_PICK, **B_SKIP}.items():
        m = oss_meta[API_NAME.get(ident, ident)]
        meta = {
            "default_branch": m["default_branch"], "created": m["created_at"],
            "pushed": m["pushed_at"], "fork": m["fork"], "archived": m["archived"],
            "language": m["language"], "size_kib": m["api_size_kib"],
        }
        add("B", ident, m["url"], meta, oss_probe.get(ident), why, B_SKIP.get(ident))

    manifest = {
        "schema": 1,
        "generated": "2026-12-07",
        "note": "Public repositories only. Pins are default-branch tips seen by probe.py on 2026-12-07. "
                "Classification is from the probe of the pinned commit.",
        "max_clone_kib": MAX_KIB,
        "partial_rows": PARTIAL_ROWS,
        "repos": repos,
    }
    with open(os.path.join(HERE, "manifest.json"), "w") as f:
        json.dump(manifest, f, indent=1, sort_keys=True)
        f.write("\n")

    # Human table.
    rows = ["| Set | Repository | Created | Size (KiB) | Pin | Lockfile(s) at root | WS | Native | SM | LFS | eol | tracked | Why |",
            "|---|---|---|---:|---|---|---|---|---|---|---|---:|---|"]
    for r in repos:
        if r["status"] == "skipped":
            rows.append(f"| {r['set']} | {r['id']} | {r['created'][:4]} | {r['api_size_kib']:,} | skipped | | | | | | | | {r['skip_reason']} |")
            continue
        c = r["class"]
        if "error" in c:
            rows.append(f"| {r['set']} | {r['id']} | | | probe failed | | | | | | | | {c['error']} |")
            continue
        yn = lambda b: "yes" if b else ""
        native = ",".join(c["install_scripts"]) + (" gyp" if c["binding_gyp"] else "")
        rows.append("| {s} | {i} | {cr} | {sz:,} | `{sha}` | {lk} | {ws} | {nat} | {sm} | {lfs} | {eol} | {tf:,} | {why} |".format(
            s=r["set"], i=r["id"], cr=r["created"][:4], sz=r["api_size_kib"], sha=r["sha"][:10],
            lk=", ".join(c["package_manager_lockfiles"]), ws=yn(c["workspaces"]),
            nat=native.strip(), sm=(str(c["gitlinks"]) if c["submodules"] else ""), lfs=yn(c["lfs"]),
            eol=yn(c["eol_attributes"]), tf=c["tracked_files_at_pin"], why=r["why"]))
    with open(os.path.join(HERE, "manifest-table.md"), "w") as f:
        f.write("\n".join(rows) + "\n")
    sel = [r for r in repos if r["status"] == "selected"]
    print(f"{len(repos)} entries: {len(sel)} selected ({sum(r['set']=='A' for r in sel)} A, "
          f"{sum(r['set']=='B' for r in sel)} B), {len(repos)-len(sel)} skipped")


if __name__ == "__main__":
    main()
