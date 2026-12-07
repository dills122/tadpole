#!/usr/bin/env bash
# Classify a change as docs-only or code, for the CI `changes` job.
#
#   scripts/ci-changes.sh <base-rev> <head-rev>
#
# Prints `docs-only` or `code` on stdout. Docs-only is strict: every changed
# path must be
#   - a Markdown file (*.md anywhere), or
#   - an asset under docs/brand/ or docs/images/,
# and none of them may be read by code. Everything else is code, including
# every other file under docs/ (spike scripts, evidence data, probes): a test
# or a build can read them, and the cost of a wrong "docs-only" is a skipped
# gate, so any doubt means code.
#
# "Read by code" is derived from the source at <head-rev>, so it needs no
# maintenance: a string literal in a non-docs, non-Markdown file that is a bare
# path to a docs/ file, a relative path to a Markdown file, or the docs/
# directory itself. See "Files that code reads" in docs/ci.md for examples.
# This script and its test are left out of the search: they describe those
# literals and would otherwise match themselves. A deleted or renamed file is
# judged by its old path too (git diff --no-renames lists both).
#
# A diff or search that fails, or no changed paths at all, prints `code`.
# Always exits 0 so the caller can use the answer as a job output.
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
refs="$(git grep -hoE '"((\.\./)*docs(/[^" ]*)?|(\.\./)+[^" ]+\.md)"' "$head" \
    -- ':!docs' ':!*.md' ':!scripts/ci-changes.sh' ':!scripts/test-ci-changes.sh' \
    2>/dev/null)" || rc=$?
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
        # The docs/ directory itself is named: everything under it is read.
        case "$rel" in
        docs | docs/) case "$path" in docs/*) return 0 ;; esac ;;
        esac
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
    *.md | docs/brand/* | docs/images/*) ;;
    *)
        echo "code"
        exit 0
        ;;
    esac
done <<<"$files"

echo "docs-only"
