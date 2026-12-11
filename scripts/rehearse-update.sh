#!/usr/bin/env bash
# macOS Bash 3.2+. Scratch-only update rehearsal; no launchd/keychain/real app.
# Usage: scripts/rehearse-update.sh [--old-bin-dir DIR --new-bin-dir DIR]
#        [--source-ref REF] [--sparkle-bin DIR] [--json FILE] [--keep]
#        [--scenario NAME] [--scratch-root DIR]
# Without binary dirs, builds two versions OFFLINE from a scratch git archive.
# Sparkle tools default to the existing SwiftPM artifact; never downloads them.
# JSON defaults to <scratch>/summary.json (use --json to preserve after cleanup).
# Exit: 0 no FAIL, 1 scenario FAIL, 2 usage/prerequisite/refusal. SKIP is not proof.
set -euo pipefail
umask 077
export LC_ALL=C
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=lib-safe-tmp.sh
. "$HERE/scripts/lib-safe-tmp.sh"
# shellcheck source=lib-sparkle.sh
. "$HERE/scripts/lib-sparkle.sh"
CHILD=""
ROOT=""; KEEP=0; SCRATCH_ROOT=/tmp
ARGS=()
while [ "$#" -gt 0 ]; do
    case "$1" in
        --scratch-root) [ "$#" -ge 2 ] || { echo 'missing scratch root' >&2; exit 2; }; SCRATCH_ROOT="$2"; shift 2 ;;
        --keep) KEEP=1; shift ;;
        --old-bin-dir|--new-bin-dir|--source-ref|--sparkle-bin|--json|--scenario)
            [ "$#" -ge 2 ] && [ -n "$2" ] || { echo "$1 needs a value" >&2; exit 2; }
            ARGS+=("$1" "$2"); shift 2 ;;
        -h|--help) sed -n '2,10p' "${BASH_SOURCE[0]}"; exit 0 ;;
        *) echo "rehearse-update: unknown argument: $1" >&2; exit 2 ;;
    esac
done
cleanup() {
    local status=$?
    trap - EXIT
    if [ -n "$ROOT" ]; then
        if [ "$KEEP" = 1 ]; then printf 'Kept scratch: %s\n' "$ROOT"; else PATH=/usr/bin:/bin:/usr/sbin:/sbin safe_rm_rf "$ROOT" || status=2; fi
    fi
    exit "$status"
}
trap cleanup EXIT
interrupt() {
    local status="$1"
    trap '' INT TERM HUP
    if [ -n "$CHILD" ]; then
        kill -TERM "$CHILD" 2>/dev/null || true
        wait "$CHILD" 2>/dev/null || true
    fi
    exit "$status"
}
trap 'interrupt 130' INT
trap 'interrupt 143' TERM
trap 'interrupt 129' HUP
# Refuse before builds or any program can execute.
ROOT="$(PATH=/usr/bin:/bin:/usr/sbin:/sbin safe_tmp_dir tp-up "$SCRATCH_ROOT")" || exit 2
[ "$(uname -s)" = Darwin ] || { echo 'rehearse-update: needs macOS' >&2; exit 2; }
[ "$(id -u)" != 0 ] || { echo 'rehearse-update: never run as root' >&2; exit 2; }
PYTHON="$(command -v python3)" || { echo 'python3 required' >&2; exit 2; }
SPARKLE="$(sparkle_bin_dir "$HERE")"
printf 'Scratch: %s\n' "$ROOT"
# The Python driver owns and reaps its processes; shell cleanup owns the marked root.
PYTHONDONTWRITEBYTECODE=1 "$PYTHON" "$HERE/scripts/lib-update-rehearsal.py" --root "$ROOT" --repo "$HERE" --sparkle-bin "$SPARKLE" ${ARGS[@]+"${ARGS[@]}"} &
CHILD=$!
wait "$CHILD"
