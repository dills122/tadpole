#!/usr/bin/env bash
# Classify a change as docs-only or code, for the CI `changes` job.
#
#   scripts/ci-changes.sh <base-rev> <head-rev>
#
# Prints `docs-only` or `code` on stdout. Docs-only means every changed path is
# a Markdown file (*.md anywhere) or lives under docs/ (including images and
# brand assets under docs/brand), EXCEPT a file that source code reads: a
# string literal in a non-docs, non-Markdown file that is a bare path to a
# docs/ file (or a relative path to a Markdown file), such as
# include_str!("../../../docs/spikes/parity.py"). Changing such a file can
# break a test, so it counts as code. The list is derived from the source at
# <head-rev>, so it needs no maintenance. Anything else is code. On any doubt
# (a diff or search that fails, or no changed paths at all) it prints `code`,
# so the full checks run. Always exits 0 so the caller can use the answer as a
# job output.
set -u

base="${1:-}"
head="${2:-}"

if [ -z "$base" ] || [ -z "$head" ]; then
    echo "code"
    exit 0
fi

# --no-renames lists both the old and the new path of a rename, so moving a
# file out of docs/ counts as code.
if ! files="$(git diff --name-only --no-renames "$base" "$head" 2>/dev/null)"; then
    echo "code"
    exit 0
fi

if [ -z "$files" ]; then
    echo "code"
    exit 0
fi

# Files that code refers to by path. git grep exits 1 for "no match" (fine) and
# 2 or more for a real error (doubt, so code).
refs=""
rc=0
refs="$(git grep -hoE '"((\.\./)*docs/[^" ]+|(\.\./)+[^" ]+\.md)"' "$head" \
    -- ':!docs' ':!*.md' 2>/dev/null)" || rc=$?
if [ "$rc" -gt 1 ]; then
    echo "code"
    exit 0
fi

# 0 when $1 is read by code, per $refs.
read_by_code() {
    local path="$1" ref rel
    while IFS= read -r ref; do
        [ -n "$ref" ] || continue
        rel="${ref#\"}"
        rel="${rel%\"}"
        while [ "${rel#../}" != "$rel" ]; do rel="${rel#../}"; done
        if [ "$path" = "$rel" ]; then return 0; fi
        # A relative Markdown include cannot be anchored to the repo root here,
        # so match it by trailing path.
        case "$ref" in
        *'"../'*) case "$path" in */"$rel") return 0 ;; esac ;;
        esac
    done <<<"$refs"
    return 1
}

while IFS= read -r path; do
    if read_by_code "$path"; then
        echo "code"
        exit 0
    fi
    case "$path" in
    docs/* | *.md) ;;
    *)
        echo "code"
        exit 0
        ;;
    esac
done <<<"$files"

echo "docs-only"
