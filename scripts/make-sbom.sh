#!/usr/bin/env bash
# Write a software bill of materials (CycloneDX 1.5 JSON) for a Tadpole release (#390).
#
#   scripts/make-sbom.sh OUTDIR [--version TEXT] [--root DIR] [--app-dir DIR]
#
# Writes OUTDIR/tadpole-<version>.sbom.cdx.json. The version is --version, else the text
# scripts/set-version.sh --print gives (the tag, or the tag plus +<short hash>).
#
# What it lists: the three shipped programs (tadpole, tadpoled and the git shim) and every crate
# they link, with the version and the SHA-256 that Cargo.lock records, from `cargo tree` and
# Cargo.lock. scope is "required" for a crate linked into a program and "excluded" for one used
# only while building (for example a C-compiler helper). Dev and test crates (tempfile,
# jsonschema, the conformance and demo crates) are not shipped and are not listed; the file says
# so in its properties. Each program's entry lists its direct dependencies only.
#
# Swift: app/Package.swift has no `.package(` line and there is no Package.resolved, so the app
# has no third-party package [measured on 2026-12-09]. The file says so. If either ever appears,
# this script FAILS (exit 1) and writes nothing, so that statement cannot go stale: the Swift
# entries must be added here first.
#
# No network: it runs cargo with --offline --locked, so the crates must already be fetched (a
# build does that; `cargo fetch --locked` otherwise). It installs nothing and needs only cargo,
# awk, sed and git. Same input gives the same bytes: the timestamp is the commit's own time
# (or SOURCE_DATE_EPOCH). Nothing is written unless everything succeeds.
#
# Exit status: 0 written, 1 the Swift statement would be false, or cargo could not read the
# crates, 2 usage.
set -eu

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
ROOT="$HERE"
OUT=""
VERSION=""
APP_DIR=""
while [ $# -gt 0 ]; do
    case "$1" in
        --version | --root | --app-dir)
            [ $# -ge 2 ] || { echo "make-sbom: $1 needs a value (try --help)" >&2; exit 2; }
            case "$1" in --version) VERSION="$2" ;; --root) ROOT="$2" ;; --app-dir) APP_DIR="$2" ;; esac
            shift 2
            ;;
        -h | --help) sed -n '2,/^set -eu/p' "${BASH_SOURCE[0]}" | grep '^#' | sed 's/^# \{0,1\}//'; exit 0 ;;
        -*) echo "make-sbom: unknown argument: $1 (try --help)" >&2; exit 2 ;;
        *) [ -z "$OUT" ] || { echo "make-sbom: one output directory only" >&2; exit 2; }; OUT="$1"; shift ;;
    esac
done
die() { echo "make-sbom: $*" >&2; exit "${2:-2}"; }

[ -n "$OUT" ] || die "give the output directory (try --help)"
[ -f "$ROOT/Cargo.lock" ] || die "no Cargo.lock in $ROOT"
ROOT="$(cd "$ROOT" && pwd -P)"
[ -n "$APP_DIR" ] || APP_DIR="$ROOT/app"

# The version text: validated by the same script that sets it.
if [ -n "$VERSION" ]; then
    VERSION="$("$HERE/scripts/set-version.sh" --root "$ROOT" --print --version "$VERSION")" || die "bad version text" 2
else
    VERSION="$("$HERE/scripts/set-version.sh" --root "$ROOT" --print)" || die "cannot work out the version" 2
fi

# The Swift statement: no package dependency, no Package.resolved.
if [ -e "$APP_DIR/Package.resolved" ] || grep -Eq '\.package\(' "$APP_DIR/Package.swift" 2>/dev/null; then
    die "the Swift app now has a package dependency (a .package( line in Package.swift, or a Package.resolved). This script says the app has none, so add the Swift packages to it before a release." 1
fi

T="$(mktemp -d "${TMPDIR:-/tmp}/tadpole-sbom.XXXXXX")" || die "cannot make a scratch folder"
trap 'rm -rf "$T"' EXIT

# The crates each program links, from cargo (offline, lock unchanged).
PROGS="tadpole-cli tadpole-daemon tadpole-git-shim"
tree() { # tree <crate> <edges> [extra args]: "name version" for third-party crates, one per line
    local p="$1" e="$2"; shift 2
    (cd "$ROOT" && cargo tree --offline --locked -p "$p" -e "$e" --prefix none --format '{p}' "$@") 2>"$T/cargo.err" \
        | sed 's/ (\*)$//; s/ (proc-macro)$//' \
        | awk '$3 !~ /^\(\// && $2 ~ /^v/ { sub(/^v/, "", $2); print $1 " " $2 }' || true
}
for p in $PROGS; do
    tree "$p" normal > "$T/req.$p"
    tree "$p" normal,build > "$T/all.$p"
    tree "$p" normal --depth 1 > "$T/direct.$p"
    if [ ! -s "$T/all.$p" ]; then
        sed 's/^/  /' "$T/cargo.err" >&2 || true
        die "cargo could not read the dependencies of $p. This script uses no network: run \`cargo fetch --locked\` (or a build) first." 1
    fi
done
sort -u "$T"/req.* > "$T/req.all"
sort -u "$T"/all.* > "$T/all.all"

# name version checksum, from Cargo.lock.
awk '/^\[\[package\]\]/ { n = ""; v = ""; next }
     /^name = / { gsub(/name = |"/, ""); n = $0 }
     /^version = / { gsub(/version = |"/, ""); v = $0 }
     /^checksum = / { gsub(/checksum = |"/, ""); print n " " v " " $0 }' "$ROOT/Cargo.lock" > "$T/lock.txt"

# Only plain characters go into the JSON.
if grep -Env '^[A-Za-z0-9_.+-]+ [A-Za-z0-9_.+-]+$' "$T/all.all" | grep -q .; then die "a crate name or version has an unexpected character" 1; fi

COMMIT="$(env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git -C "$ROOT" rev-parse HEAD 2>/dev/null || true)"
[ -n "$COMMIT" ] || COMMIT=unknown
EPOCH="${SOURCE_DATE_EPOCH:-$(env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git -C "$ROOT" log -1 --format=%ct 2>/dev/null || true)}"
STAMP=""
if [ -n "$EPOCH" ]; then
    STAMP="$(date -u -r "$EPOCH" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || date -u -d "@$EPOCH" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || true)"
fi
[ -n "$STAMP" ] || STAMP="1970-01-01T00:00:00Z"

JSON="$T/sbom.json"
awk -v ver="$VERSION" -v stamp="$STAMP" -v commit="$COMMIT" -v progs="$PROGS" -v T="$T" '
function q(s) { return "\"" s "\"" }
BEGIN {
    while ((getline l < (T "/lock.txt")) > 0) { split(l, a, " "); sum[a[1] " " a[2]] = a[3] }
    while ((getline l < (T "/req.all")) > 0) req[l] = 1
    n = 0
    while ((getline l < (T "/all.all")) > 0) { n++; key[n] = l }
    np = split(progs, P, " ")
    print "{"
    print "  \"bomFormat\": \"CycloneDX\","
    print "  \"specVersion\": \"1.5\","
    print "  \"version\": 1,"
    print "  \"metadata\": {"
    print "    \"timestamp\": " q(stamp) ","
    print "    \"tools\": { \"components\": [ { \"type\": \"application\", \"name\": \"scripts/make-sbom.sh\" } ] },"
    print "    \"component\": { \"type\": \"application\", \"bom-ref\": \"tadpole\", \"name\": \"Tadpole\", \"version\": " q(ver) ", \"licenses\": [ { \"license\": { \"id\": \"Apache-2.0\" } } ] },"
    print "    \"properties\": ["
    print "      { \"name\": \"tadpole:source-commit\", \"value\": " q(commit) " },"
    print "      { \"name\": \"tadpole:swift-packages\", \"value\": \"none: app/Package.swift has no .package( dependency and there is no Package.resolved, so the app has no third-party package (checked when this file was made)\" },"
    print "      { \"name\": \"tadpole:not-listed\", \"value\": \"dev and test crates (not shipped), the tadpole-conformance and tadpole-demo crates, the workspace crate tadpole-core (part of the programs), the Swift toolchain and the macOS system frameworks\" },"
    print "      { \"name\": \"tadpole:scope\", \"value\": \"required: linked into a program; excluded: used only while building\" },"
    print "      { \"name\": \"tadpole:dependencies\", \"value\": \"each program lists its direct dependencies only\" }"
    print "    ]"
    print "  },"
    print "  \"components\": ["
    first = 1
    for (i = 1; i <= np; i++) {
        if (!first) print ","
        first = 0
        printf "    { \"type\": \"application\", \"bom-ref\": %s, \"name\": %s, \"version\": %s }", q("program:" P[i]), q(P[i]), q(ver)
    }
    for (i = 1; i <= n; i++) {
        split(key[i], a, " ")
        purl = "pkg:cargo/" a[1] "@" a[2]
        printf ",\n    { \"type\": \"library\", \"bom-ref\": %s, \"name\": %s, \"version\": %s, \"scope\": %s, \"purl\": %s", q(purl), q(a[1]), q(a[2]), q((key[i] in req) ? "required" : "excluded"), q(purl)
        if ((key[i]) in sum) printf ", \"hashes\": [ { \"alg\": \"SHA-256\", \"content\": %s } ]", q(sum[key[i]])
        printf " }"
    }
    print ""
    print "  ],"
    print "  \"dependencies\": ["
    for (i = 1; i <= np; i++) {
        printf "    { \"ref\": %s, \"dependsOn\": [", q("program:" P[i])
        d = 0
        while ((getline l < (T "/direct." P[i])) > 0) { split(l, a, " "); printf "%s%s", (d++ ? ", " : " "), q("pkg:cargo/" a[1] "@" a[2]) }
        close(T "/direct." P[i])
        printf " ] }%s\n", (i < np ? "," : "")
    }
    print "  ]"
    print "}"
}' > "$JSON"

mkdir -p "$OUT" || die "cannot create $OUT" 1
cp "$JSON" "$OUT/tadpole-$VERSION.sbom.cdx.json.partial" && mv "$OUT/tadpole-$VERSION.sbom.cdx.json.partial" "$OUT/tadpole-$VERSION.sbom.cdx.json"
echo "==> Wrote $OUT/tadpole-$VERSION.sbom.cdx.json ($(grep -c '"type": "library"' "$JSON") crates, CycloneDX 1.5, from Cargo.lock at ${COMMIT%"${COMMIT#????????}"})"
