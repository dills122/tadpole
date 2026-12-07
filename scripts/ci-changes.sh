#!/usr/bin/env bash
# Classify a change as docs-only or code, for the CI `changes` job.
#
#   scripts/ci-changes.sh <base-rev> <head-rev>
#
# Prints `docs-only` or `code` on stdout. Docs-only means every changed path is
# a Markdown file (*.md anywhere) or lives under docs/ (including images and
# brand assets under docs/brand). Anything else is code. On any doubt (a diff
# that fails, or no changed paths at all) it prints `code`, so the full checks
# run. Always exits 0 so the caller can use the answer as a job output.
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

while IFS= read -r path; do
    case "$path" in
    docs/* | *.md) ;;
    *)
        echo "code"
        exit 0
        ;;
    esac
done <<<"$files"

echo "docs-only"
