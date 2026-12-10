#!/usr/bin/env bash
# Checks for scripts/make-sbom.sh, against the real Cargo.lock and the real app/Package.swift.
# Output goes to a throwaway directory. No network: the run gets a dead proxy, so any attempt to
# reach one would fail the test. Needs cargo (with the crates already fetched) and python3 to read
# the JSON (the script itself uses only cargo, awk and sh).
#
#   scripts/test-make-sbom.sh
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
SBOM="$ROOT/scripts/make-sbom.sh"
FAILS=0
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
D="$(safe_tmp_dir sbom-test)" || exit 2
trap 'safe_rm_rf "$D"' EXIT
ok() { echo "PASS: $1"; }
bad() { echo "FAIL: $1" >&2; FAILS=$((FAILS + 1)); }
eq() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1: got '$2', want '$3'"; fi; }
command -v python3 >/dev/null 2>&1 || { echo "SKIP: needs python3 to read the JSON"; exit 0; }
command -v cargo >/dev/null 2>&1 || { echo "SKIP: needs cargo"; exit 0; }

VER="0.1.0-alpha.1"
OUT="$D/out"
OFFLINE=(env HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 http_proxy=http://127.0.0.1:9 https_proxy=http://127.0.0.1:9)
if "${OFFLINE[@]}" "$SBOM" "$OUT" --version "$VER" >"$D/run.log" 2>&1; then ok "make-sbom exits 0 (with a dead proxy: no network used)"; else bad "make-sbom exits 0"; cat "$D/run.log" >&2; fi
F="$OUT/tadpole-$VER.sbom.cdx.json"
[ -s "$F" ] && ok "the file is named tadpole-<version>.sbom.cdx.json" || { bad "the file is named tadpole-<version>.sbom.cdx.json (have: $(ls "$OUT" 2>/dev/null | tr '\n' ' '))"; }

# What Cargo.lock says, read independently of the script: name<TAB>version<TAB>checksum.
awk '/^\[\[package\]\]/ {n=""; v=""; c=""; next}
     /^name = / {gsub(/name = |"/, ""); n=$0}
     /^version = / {gsub(/version = |"/, ""); v=$0}
     /^checksum = / {gsub(/checksum = |"/, ""); c=$0; print n "\t" v "\t" c}' "$ROOT/Cargo.lock" > "$D/lock.tsv"

# The shape and the content, checked in one python run that prints one PASS/FAIL line per check.
python3 -I - "$F" "$D/lock.tsv" "$VER" "$ROOT/app/Package.resolved" <<'PY' >"$D/py.out" 2>&1
import json, re, sys
f, lockf, ver, resolvedf = sys.argv[1:5]
res = []
def chk(name, cond, why=""):
    res.append(("PASS" if cond else "FAIL") + ": " + name + ("" if cond else " (" + why + ")"))
try:
    d = json.load(open(f))
except Exception as e:
    print("FAIL: the output parses as JSON (%s)" % e); sys.exit(0)
print("PASS: the output parses as JSON")
lock = {}
for line in open(lockf):
    n, v, c = (line.rstrip("\n").split("\t") + ["", ""])[:3]
    lock.setdefault(n, {})[v] = c
chk("bomFormat is CycloneDX and specVersion 1.5", d.get("bomFormat") == "CycloneDX" and d.get("specVersion") == "1.5")
chk("version is 1", d.get("version") == 1)
m = d.get("metadata", {})
c0 = m.get("component", {})
chk("metadata.component is the Tadpole application with the given version", c0.get("name") == "Tadpole" and c0.get("version") == ver and c0.get("type") == "application", str(c0))
chk("metadata has a timestamp", bool(re.match(r"^\d{4}-\d\d-\d\dT", m.get("timestamp", ""))), m.get("timestamp", ""))
comps = d.get("components", [])
chk("there are components", len(comps) > 10, str(len(comps)))
refs = [c.get("bom-ref") for c in comps]
chk("every component has type, bom-ref, name and version", all(c.get("type") and c.get("bom-ref") and c.get("name") and c.get("version") for c in comps))
chk("bom-refs are unique", len(refs) == len(set(refs)))
alllibs = [c for c in comps if c.get("type") == "library"]
# The one Swift package (Sparkle) is checked below; the rest are crates.
libs = [c for c in alllibs if c.get("name") != "Sparkle"]
chk("every crate has a pkg:cargo purl equal to its name and version", all(c.get("purl") == "pkg:cargo/%s@%s" % (c["name"], c["version"]) for c in libs))
sp = [c for c in alllibs if c.get("name") == "Sparkle"]
chk("exactly one Swift package is listed: Sparkle", len(sp) == 1 and len([c for c in alllibs if not c.get("purl", "").startswith("pkg:cargo/")]) == 1, str(sp))
if sp:
    pins = json.load(open(resolvedf))["pins"]
    chk("Package.resolved has exactly one pin, Sparkle", len(pins) == 1 and pins[0]["identity"] == "sparkle", str(pins))
    chk("Sparkle is listed at the pinned version and revision of Package.resolved", sp[0]["version"] == pins[0]["state"]["version"] and {p["name"]: p["value"] for p in sp[0].get("properties", [])}.get("tadpole:git-revision") == pins[0]["state"]["revision"], str(sp[0]))
    chk("Sparkle's purl names the project and version", sp[0].get("purl") == "pkg:github/sparkle-project/sparkle@" + sp[0]["version"], sp[0].get("purl", ""))
    chk("Sparkle carries a license note", bool(sp[0].get("licenses")))
chk("the app (TadpoleMenuBar) is listed and depends on Sparkle", any(c.get("name") == "TadpoleMenuBar" and c.get("type") == "application" for c in comps) and any(x.get("ref") == "program:TadpoleMenuBar" and sp and sp[0]["bom-ref"] in x.get("dependsOn", []) for d_ in [d] for x in d_.get("dependencies", [])))
by = {}
for c in comps:
    by.setdefault(c["name"], []).append(c)
for n in ("libc", "serde_json", "sha1", "sha2", "rusqlite"):
    got = sorted(c["version"] for c in by.get(n, []))
    want = sorted(lock.get(n, {}).keys())
    chk("%s is listed with the version Cargo.lock has" % n, bool(got) and all(g in want for g in got), "%s vs lock %s" % (got, want))
for n in ("tempfile", "jsonschema", "tadpole-conformance", "tadpole-demo"):
    chk("%s (dev-only or not shipped) is not listed" % n, n not in by)
r = by.get("rusqlite", [{}])[0]
h = {x.get("alg"): x.get("content") for x in r.get("hashes", [])}
want_sum = lock.get("rusqlite", {}).get(r.get("version", ""), "")
chk("rusqlite carries the SHA-256 Cargo.lock records", bool(want_sum) and h.get("SHA-256") == want_sum, str(h))
progs = {c["name"] for c in comps if c.get("type") == "application"}
chk("the three programs are listed as applications", {"tadpole-cli", "tadpole-daemon", "tadpole-git-shim"} <= progs, str(progs))
scopes = {c.get("scope") for c in libs}
chk("scope is required or excluded on every library", scopes <= {"required", "excluded"} and "required" in scopes, str(scopes))
if "cc" in by:
    chk("a build-only crate (cc) has scope excluded", by["cc"][0].get("scope") == "excluded", str(by["cc"][0].get("scope")))
deps = d.get("dependencies", [])
known = set(refs) | {c0.get("bom-ref")}
chk("dependencies only name known components", all(x.get("ref") in known and all(y in known for y in x.get("dependsOn", [])) for x in deps))
chk("each program has a dependencies entry", {x["ref"] for x in deps} >= {c["bom-ref"] for c in comps if c.get("type") == "application"})
props = {p.get("name"): p.get("value") for p in m.get("properties", [])}
# Changed on purpose (updates, slice 1): the app now has one Swift package, Sparkle, and the note says exactly that.
chk("the notes say Sparkle is the app's only Swift package", props.get("tadpole:swift-packages", "").startswith("Sparkle ") and "no other" in props.get("tadpole:swift-packages", ""), str(props))
chk("the notes name what is not listed (dev and test crates)", "tadpole:not-listed" in props, str(props))
print("\n".join(res))
PY
while IFS= read -r line; do
    case "$line" in PASS:*) echo "$line" ;; FAIL:*) echo "$line" >&2; FAILS=$((FAILS + 1)) ;; *) echo "$line" >&2 ;; esac
done < "$D/py.out"

# Same input, same bytes.
"${OFFLINE[@]}" "$SBOM" "$D/out2" --version "$VER" >/dev/null 2>&1
if cmp -s "$F" "$D/out2/tadpole-$VER.sbom.cdx.json"; then ok "two runs write identical bytes"; else bad "two runs write identical bytes"; fi

# Refusals: nothing is written.
"$SBOM" >/dev/null 2>&1; [ $? = 2 ] && ok "no output directory is a usage error (exit 2)" || bad "no output directory is a usage error (exit 2)"
"$SBOM" "$D/o3" --version "not a version" >/dev/null 2>&1; [ $? = 2 ] && [ ! -e "$D/o3" ] && ok "a bad version text is refused and nothing is written" || bad "a bad version text is refused and nothing is written"
"$SBOM" "$D/o4" --version >/dev/null 2>&1; [ $? = 2 ] && ok "--version with no value is refused (exit 2)" || bad "--version with no value is refused (exit 2)"
# The Swift statement cannot go stale: another package, another Sparkle version or another pin fails the run.
mkdir -p "$D/app1"; cp "$ROOT/app/Package.swift" "$D/app1/"; echo '    dependencies: [.package(url: "https://example.invalid/x", from: "1.0.0")],' >> "$D/app1/Package.swift"
"$SBOM" "$D/o5" --version "$VER" --app-dir "$D/app1" >"$D/o5.log" 2>&1; rc=$?
if [ "$rc" = 1 ] && [ ! -e "$D/o5/tadpole-$VER.sbom.cdx.json" ] && grep -q "Swift" "$D/o5.log"; then ok "a second .package( dependency in Package.swift fails the run, with no file written"; else bad "a second .package( dependency in Package.swift fails the run, with no file written (exit $rc)"; fi
mkdir -p "$D/app2"; cp "$ROOT/app/Package.swift" "$D/app2/"; echo '{"pins":[]}' > "$D/app2/Package.resolved"
"$SBOM" "$D/o6" --version "$VER" --app-dir "$D/app2" >"$D/o6.log" 2>&1; rc=$?
if [ "$rc" = 1 ] && [ ! -e "$D/o6/tadpole-$VER.sbom.cdx.json" ]; then ok "a Package.resolved with no Sparkle pin fails the run, with no file written"; else bad "a Package.resolved with no Sparkle pin fails the run, with no file written (exit $rc)"; fi
# Sparkle at another version than the one scripts/lib-sparkle.sh pins fails; so does a second pin or a missing Package.resolved.
mkdir -p "$D/app3"; sed 's/exact: "[0-9.]*"/exact: "9.9.9"/' "$ROOT/app/Package.swift" > "$D/app3/Package.swift"; cp "$ROOT/app/Package.resolved" "$D/app3/"
"$SBOM" "$D/o7" --version "$VER" --app-dir "$D/app3" >"$D/o7.log" 2>&1; rc=$?
if [ "$rc" = 1 ] && [ ! -e "$D/o7/tadpole-$VER.sbom.cdx.json" ]; then ok "Sparkle at another version than the pinned one fails the run"; else bad "Sparkle at another version than the pinned one fails the run (exit $rc)"; fi
mkdir -p "$D/app4"; cp "$ROOT/app/Package.swift" "$D/app4/"; python3 -I -c "
import json,sys
d=json.load(open('$ROOT/app/Package.resolved')); d['pins'].append(dict(d['pins'][0], identity='other')); json.dump(d,open('$D/app4/Package.resolved','w'))"
"$SBOM" "$D/o8" --version "$VER" --app-dir "$D/app4" >"$D/o8.log" 2>&1; rc=$?
if [ "$rc" = 1 ] && [ ! -e "$D/o8/tadpole-$VER.sbom.cdx.json" ]; then ok "a second pin in Package.resolved fails the run"; else bad "a second pin in Package.resolved fails the run (exit $rc)"; fi
mkdir -p "$D/app5"; cp "$ROOT/app/Package.swift" "$D/app5/"
"$SBOM" "$D/o9" --version "$VER" --app-dir "$D/app5" >"$D/o9.log" 2>&1; rc=$?
if [ "$rc" = 1 ] && [ ! -e "$D/o9/tadpole-$VER.sbom.cdx.json" ] && grep -q "swift package resolve" "$D/o9.log"; then ok "a missing Package.resolved fails the run and says how to make it"; else bad "a missing Package.resolved fails the run and says how to make it (exit $rc)"; fi

if [ "$FAILS" -gt 0 ]; then echo "$FAILS check(s) failed" >&2; exit 1; fi
echo "all checks passed"
