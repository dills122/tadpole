#!/usr/bin/env bash
# Local dependency policy check (#389): licences, bans and sources from deny.toml, offline.
#
#   scripts/check-deps.sh [--advisories] [dir]
#
#   (default)      cargo deny check licenses bans sources. Exit 0 = policy met, 1 = broken,
#                  2 = cargo-deny is not installed or the arguments are wrong.
#   --advisories   afterwards, a separate step: cargo deny check advisories against the RustSec
#                  database. It needs the network once to fetch the database (cargo-deny keeps it
#                  under the cargo home) and it NEVER changes the exit code: a finding is
#                  reported as a NOTE, so a new advisory is a report and not a red build. It names
#                  the database and the date of its newest entry.
#   dir            the workspace to check (default: this repository). Its own deny.toml is used
#                  if it has one, else this repository's.
#
# cargo-deny is never installed by this script. To get it: cargo install --locked cargo-deny
# (licence: Apache-2.0 or MIT). CARGO_DENY overrides the program name (the test uses a stub).
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
DENY="${CARGO_DENY:-cargo-deny}"
ADVISORIES=0
DIR=""
for a in "$@"; do
    case "$a" in
        --advisories) ADVISORIES=1 ;;
        -*) echo "check-deps: unknown option '$a' (usage: scripts/check-deps.sh [--advisories] [dir])" >&2; exit 2 ;;
        *) DIR="$a" ;;
    esac
done
DIR="$(cd "${DIR:-$ROOT}" 2>/dev/null && pwd -P)" || { echo "check-deps: no such directory" >&2; exit 2; }

if ! command -v "$DENY" >/dev/null 2>&1; then
    {
        echo "check-deps: cargo-deny is not installed, so the dependency policy was NOT checked."
        echo "  Install it once with:  cargo install --locked cargo-deny"
        echo "  This script never installs anything itself."
    } >&2
    exit 2
fi

CONFIG="$DIR/deny.toml"
[ -f "$CONFIG" ] || CONFIG="$ROOT/deny.toml"
[ -f "$DIR/Cargo.toml" ] || { echo "check-deps: no Cargo.toml in $DIR" >&2; exit 2; }

echo "==> licenses, bans, sources (policy: ${CONFIG#"$ROOT"/})"
"$DENY" --manifest-path "$DIR/Cargo.toml" --config "$CONFIG" --offline check licenses bans sources
STATUS=$?
if [ "$STATUS" -eq 0 ]; then echo "PASS dependency policy"; else echo "FAIL dependency policy (cargo-deny exit $STATUS)" >&2; fi

if [ "$ADVISORIES" -eq 1 ]; then
    echo "==> advisories (reports only; never changes the exit code)"
    if "$DENY" --manifest-path "$DIR/Cargo.toml" --config "$CONFIG" check advisories; then
        echo "advisories: none found"
    else
        echo "NOTE advisories: cargo-deny reported findings or could not fetch the database (see above); not a failure of this script"
    fi
    DB="${CARGO_HOME:-$HOME/.cargo}/advisory-dbs"
    LATEST=""
    for d in "$DB"/*/; do
        [ -d "${d}.git" ] || continue
        LATEST="$(git -C "$d" log -1 --format='%cs' 2>/dev/null)"
        echo "advisories database: $(basename "$d") under $DB, newest entry dated ${LATEST:-unknown}"
    done
    [ -n "$LATEST" ] || echo "advisories database: none found under $DB (the fetch failed or was skipped)"
fi
[ "$STATUS" -eq 0 ] && exit 0 || exit 1
