#!/usr/bin/env bash
# E0 census driver. Aggregates only: output has repo numbers and class labels,
# never repository names or paths.
#
#   scripts/census/run.sh <map.tsv> <out-dir> [dup-min-extra-worktrees]
#
# <map.tsv> lives OUTSIDE Git (tab separated: R-number, class label, path) and
# is the only place the mapping from R-numbers to repositories exists. Delete it
# when done.
#
# Per repository:
#   1. `census repo` on the ORIGINAL, read-only (Git runs with GIT_OPTIONAL_LOCKS=0
#      and only reads): sizes, worktree count, and the eligibility engine's answer
#      over sampled history with the user's real Git config and hooks.
#   2. `census dup` on the ORIGINAL when it has at least N extra worktrees
#      (default 5): read-only hashing of every tracked and ignored file.
#   3. `git clone --no-checkout --no-hardlinks` of the original into an isolated
#      APFS image (hdiutil sparse image, falling back to a temp directory), then
#      `census repo` on the copy: what a fresh clone's decision is, without the
#      original's local config or installed hooks. The copy is deleted.
# Nothing is ever written in, built in or given a worktree in an original.
set -euo pipefail

MAP="${1:?map.tsv}"
OUT="${2:?out-dir}"
DUP_MIN="${3:-5}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TARGET="${CARGO_TARGET_DIR:-${TMPDIR:-/tmp}/e0-target}"

# Before anything is written: the map must be readable (the output files are truncated below).
[ -r "$MAP" ] || { echo "census: cannot read $MAP" >&2; exit 2; }
mkdir -p "$OUT"
cargo build --release --offline --quiet --manifest-path "$ROOT/scripts/census/Cargo.toml" \
    --target-dir "$TARGET"
CENSUS="$TARGET/release/census"

# shellcheck source=../lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
WORK="$(safe_tmp_dir e0-run)" || exit 2
IMG="$WORK/e0.sparseimage"
MNT="$WORK/mnt"
mkdir -p "$MNT"
ATTACHED=0
cleanup() {
    if [ "$ATTACHED" = 1 ]; then hdiutil detach "$MNT" -force >/dev/null 2>&1 || true; fi
    safe_rm_rf "$WORK"
}
trap cleanup EXIT

if hdiutil create -size 40g -type SPARSE -fs APFS -volname e0census "$IMG" >/dev/null 2>&1 \
    && hdiutil attach "$IMG" -mountpoint "$MNT" -nobrowse -noverify >/dev/null 2>&1; then
    ATTACHED=1
    CLONES="$MNT"
    echo "clone area: isolated APFS sparse image" >&2
else
    CLONES="$WORK/clones"
    mkdir -p "$CLONES"
    echo "clone area: temp directory (no isolated image)" >&2
fi

: >"$OUT/census-asis.jsonl"
: >"$OUT/census-clone.jsonl"
: >"$OUT/dup.jsonl"

while IFS=$'\t' read -r id class path; do
    [ -z "${id:-}" ] && continue
    case "$id" in \#*) continue ;; esac
    # The id names a directory that is deleted below: never one outside the clone area.
    case "$id" in */* | . | ..) echo "$id: unusable id, skipped" >&2; continue ;; esac
    echo "$id: as-is census" >&2
    if line="$("$CENSUS" repo --id "$id" --class "$class" --samples 10 "$path" 2>"$WORK/err")"; then
        echo "$line" >>"$OUT/census-asis.jsonl"
    else
        echo "$id: as-is census failed: $(head -c 200 "$WORK/err")" >&2
        continue
    fi
    extra="$(printf '%s' "$line" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["worktrees_extra"])')"
    if [ "$extra" -ge "$DUP_MIN" ]; then
        echo "$id: duplication ($extra extra worktrees)" >&2
        "$CENSUS" dup --id "$id" --class "$class" "$path" >>"$OUT/dup.jsonl" 2>"$WORK/err" \
            || echo "$id: dup failed: $(head -c 200 "$WORK/err")" >&2
    fi
    echo "$id: clone census" >&2
    copy="$CLONES/$id"
    if git clone -q --no-checkout --no-hardlinks "$path" "$copy" >/dev/null 2>&1; then
        "$CENSUS" repo --id "$id" --class "$class" --samples 10 "$copy" >>"$OUT/census-clone.jsonl" \
            2>"$WORK/err" || echo "$id: clone census failed: $(head -c 200 "$WORK/err")" >&2
    else
        echo "$id: clone failed" >&2
    fi
    # $copy is inside the clone area (the id has no slash); remove only that, never the area.
    case "$copy" in "$CLONES"/?*) rm -rf -- "$copy" ;; esac
done <"$MAP"
echo "done" >&2
