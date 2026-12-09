#!/usr/bin/env bash
# One version number for every Tadpole program (#342, design section 7.5). The tag is the version:
# `v0.1.0-alpha.1` gives `0.1.0-alpha.1`. This script writes it into the workspace manifest (which
# every crate follows, so `tadpole --version`, `tadpoled` in `status` and every other program read
# it), the version pins between crates, and the workspace entries of Cargo.lock. The app bundle
# gets the same text from `scripts/make-app-bundle.sh`, which asks this script (`--print`), so
# the bundle's CFBundleShortVersionString, which macOS shows in its About window, agrees.
#
#   scripts/set-version.sh --tag v0.1.0-alpha.1   set the version from a tag
#   scripts/set-version.sh --version 0.1.0-alpha.1  set it from the text itself
#   scripts/set-version.sh                          set it from Git (see below)
#   scripts/set-version.sh --print [source]          only print the version; write nothing
#   scripts/set-version.sh --check [source]          fail unless every place agrees (and, when a
#                                                   source is given, equals it)
#   --root DIR                                      work on another checkout (default: this one)
#
# From Git: when HEAD is exactly on a `v<number>...` tag the version is the tag's text. Otherwise
# it is the newest such tag's text (or the manifest's version when there is none) plus
# `+<short commit hash>`, for example `0.1.0-alpha.1+4d179e4`, so a build that is not on a tag
# says so. A `+` text already in the manifest is dropped first, so hashes never stack.
#
# Only text files in the checkout are edited (Cargo.toml, crates/*/Cargo.toml, Cargo.lock). No
# network, no cargo run, nothing outside --root. The committed manifest keeps its development
# version; a release build sets the version in its own checkout and does not commit it.
# Exit status: 0 done, 2 usage or a refusal (nothing written), 1 --check found a mismatch.
set -eu

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
MODE=set
TAG=""
VERSION=""
SOURCES=0
while [ $# -gt 0 ]; do
    case "$1" in
        --tag | --version | --root)
            [ $# -ge 2 ] || { echo "set-version: $1 needs a value (try --help)" >&2; exit 2; }
            case "$1" in
                --tag) TAG="$2"; SOURCES=$((SOURCES + 1)) ;;
                --version) VERSION="$2"; SOURCES=$((SOURCES + 1)) ;;
                --root) ROOT="$2" ;;
            esac
            shift 2
            ;;
        --print) MODE=print; shift ;;
        --check) MODE=check; shift ;;
        -h | --help) sed -n '2,26p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "set-version: unknown argument: $1 (try --help)" >&2; exit 2 ;;
    esac
done

die() { echo "set-version: $*" >&2; exit 2; }

[ -n "$ROOT" ] && [ -f "$ROOT/Cargo.toml" ] && grep -q '^\[workspace\.package\]' "$ROOT/Cargo.toml" \
    || die "no Tadpole workspace at '$ROOT' (needs Cargo.toml with [workspace.package])"
ROOT="$(cd "$ROOT" && pwd -P)"
[ "$SOURCES" -le 1 ] || die "give one of --tag and --version, not both"

# MAJOR.MINOR.PATCH, then an optional -prerelease and an optional +build text (semver 2.0).
VERSION_RE='^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$'
valid() { printf '%s' "$1" | grep -Eq "$VERSION_RE"; }

manifest_version() { # the version in [workspace.package]
    awk '/^\[/ { in_ws = ($0 == "[workspace.package]") } in_ws && /^version = "/ { gsub(/^version = "|"$/, ""); print; exit }' "$ROOT/Cargo.toml"
}

# Decide the text.
if [ "$SOURCES" -eq 1 ] && [ -z "$TAG$VERSION" ]; then
    die "the version is empty"
fi
if [ -n "$TAG" ]; then
    case "$TAG" in v*) ;; *) die "tag '$TAG' does not start with v" ;; esac
    VERSION="${TAG#v}"
elif [ "$SOURCES" -eq 0 ] && [ "$MODE" != check ]; then
    # Nothing given: ask Git (a check with nothing given just compares with the manifest).
    gitq() { env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git -C "$ROOT" "$@" 2>/dev/null || true; }
    EXACT="$(gitq describe --tags --exact-match --match 'v[0-9]*' HEAD)"
    if [ -n "$EXACT" ]; then
        VERSION="${EXACT#v}"
    else
        LATEST="$(gitq describe --tags --abbrev=0 --match 'v[0-9]*' HEAD)"
        if [ -n "$LATEST" ]; then BASE="${LATEST#v}"; else BASE="$(manifest_version)"; fi
        HASH="$(gitq rev-parse --short=7 HEAD)"
        VERSION="${BASE%%+*}"
        # Without Git there is no hash to add; the text stays as the manifest has it.
        [ -z "$HASH" ] || VERSION="$VERSION+$HASH"
    fi
fi
if [ -n "$VERSION" ]; then
    valid "$VERSION" || die "'$VERSION' is not a version like 0.1.0-alpha.1"
fi

# The crates that follow the workspace: every crates/*/Cargo.toml, and the package names in them.
MANIFESTS=("$ROOT"/crates/*/Cargo.toml)
[ -f "${MANIFESTS[0]}" ] || die "no crates/*/Cargo.toml under $ROOT"
export NAMES
NAMES="$(for m in "${MANIFESTS[@]}"; do awk '/^\[/ { p = ($0 == "[package]") } p && /^name = "/ { gsub(/^name = "|"$/, ""); print; exit }' "$m"; done)"

# Every version the checkout holds, one per line, with where it is.
report() { # report: "<version>\t<where>"
    printf '%s\tCargo.toml [workspace.package]\n' "$(manifest_version)"
    local m
    for m in "${MANIFESTS[@]}"; do
        if grep -q '^version\.workspace = true$' "$m"; then :; else
            printf '%s\t%s has its own version\n' "$(awk '/^version = "/ { gsub(/^version = "|"$/, ""); print; exit }' "$m")" "${m#"$ROOT"/}"
        fi
        grep -H 'tadpole-[a-z]* = { version = ' "$m" | sed "s|^$ROOT/||; s|^\\([^:]*\\):.*version = \"\\([^\"]*\\)\".*|\\2	\\1 (version pin)|"
    done
    if [ -f "$ROOT/Cargo.lock" ]; then
        awk 'BEGIN { n = split(ENVIRON["NAMES"], a, "\n"); for (i = 1; i <= n; i++) want[a[i]] = 1 }
            /^name = "/ { nm = $0; gsub(/^name = "|"$/, "", nm); m = (nm in want); next }
            m && /^version = "/ { v = $0; gsub(/^version = "|"$/, "", v); print v "\tCargo.lock " nm; m = 0 }' "$ROOT/Cargo.lock"
    fi
}

case "$MODE" in
    print)
        if [ -n "$VERSION" ]; then echo "$VERSION"; else manifest_version; fi
        exit 0
        ;;
    check)
        WANT="$VERSION"
        [ -n "$WANT" ] || WANT="$(manifest_version)"
        BAD="$(report | awk -F'\t' -v want="$WANT" '$1 != want { print "  " $1 "  " $2 }')"
        if [ -n "$BAD" ]; then
            echo "set-version: these places do not say $WANT:" >&2
            echo "$BAD" >&2
            exit 1
        fi
        echo "all versions agree: $WANT"
        exit 0
        ;;
esac

# --- set ---
rewrite() { # rewrite <file> <awk program...>: edit through a temporary file next to it
    local f="$1"; shift
    local t="$f.set-version.$$"
    awk "$@" "$f" > "$t" && cat "$t" > "$f" && rm -f "$t" || { rm -f "$t"; die "could not edit $f"; }
}

rewrite "$ROOT/Cargo.toml" -v v="$VERSION" '/^\[/ { in_ws = ($0 == "[workspace.package]") }
    in_ws && /^version = "/ && !done { print "version = \"" v "\""; done = 1; next } { print }'
for m in "${MANIFESTS[@]}"; do
    rewrite "$m" -v v="$VERSION" '/^tadpole-[a-z]+ = \{ version = "/ { sub(/version = "[^"]*"/, "version = \"" v "\"") } { print }'
done
if [ -f "$ROOT/Cargo.lock" ]; then
    rewrite "$ROOT/Cargo.lock" -v v="$VERSION" 'BEGIN { n = split(ENVIRON["NAMES"], a, "\n"); for (i = 1; i <= n; i++) want[a[i]] = 1 }
        /^name = "/ { nm = $0; gsub(/^name = "|"$/, "", nm); m = (nm in want); print; next }
        m && /^version = "/ { print "version = \"" v "\""; m = 0; next } { print }'
fi
echo "set version $VERSION in $(report | wc -l | tr -d ' ') places"
"${BASH_SOURCE[0]}" --root "$ROOT" --check --version "$VERSION" >/dev/null || die "the edit did not take; check the files by hand"
