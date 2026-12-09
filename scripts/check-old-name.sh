#!/usr/bin/env bash
# The old-name rule, on ubuntu, in seconds: no line of a tracked file may carry the old product
# name unless the path is on the allow-list, the line carries the tag `legacy-name:`, or every
# match is a harness-only variable.
#
#   scripts/check-old-name.sh [root]      exit 0: clean; exit 1: prints "path:line: text" per hit
#   scripts/check-old-name.sh --allow-count   prints how many allow-list entries this script has
#
# Why it exists: the authority is the Rust test crates/conformance/tests/naming.rs
# (`no_tracked_file_carries_the_old_name_outside_the_allow_list`), which needs a macOS runner. A
# docs-only change runs no macOS job, so a docs line with the old name reached `main` green (#466)
# and turned the next code push red; 25 of 80 recent `main` runs were red from this rule
# (docs/ci-measurements-2026-12-09.md). This script mirrors the rule so `check` catches it on
# every change. The Rust test stays the authority and still runs on `main`: scripts/test-check-old-name.sh
# fails if the allow-list size here drifts from that test's pinned size.
# The old name is written in pieces below so this file does not carry it (it is not allow-listed).
set -u

ALLOW_COUNT=19

if [ "${1:-}" = "--allow-count" ]; then
    echo "$ALLOW_COUNT"
    exit 0
fi

ROOT="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
OLD="tree""pool"
UPPER="TREE""POOL"

# allowed <path>: the allow-list of naming.rs, entry for entry (19 entries).
allowed() {
    local p="$1" name="${1##*/}"
    case "$p" in
    docs/gates/* | docs/usability/* | docs/spikes/* | docs/change-requests/* | docs/superpowers/* | docs/design/*) return 0 ;; # 6 directories
    docs/brief.md | docs/sources.md | docs/naming.md | docs/naming-availability.md) return 0 ;;                                   # 4 files
    docs/mvp-sprints.md | docs/first-release.md | docs/swarm-charter.md | docs/ci-test-profile.md) return 0 ;;                  # 4 files
    AGENTS.md) return 0 ;;                                                                                                       # 1
    vfs/*) return 0 ;;                                                                                                           # 1
    crates/conformance/tests/naming.rs) return 0 ;;                                                                              # 1
    esac
    # legacy_names*.rs (the name is not just ".rs"): fixtures that hold old-format data.
    case "$name" in legacy_names*.rs) return 0 ;; esac
    # *Legacy*Tests.swift
    case "$name" in *Legacy*Tests.swift) return 0 ;; esac
    return 1
}

fail=0
while IFS= read -r -d '' path; do
    allowed "$path" && continue
    [ -f "$ROOT/$path" ] || continue
    # -I: skip binary files; -i: any case; the filter only narrows what awk reads.
    grep -Iiq -- "$OLD" "$ROOT/$path" 2>/dev/null || continue
    out="$(LC_ALL=C awk -v path="$path" -v old="$OLD" -v upper="$UPPER" '
        function offending(line,   lower, from, at, rest, tok, i) {
            if (index(line, "legacy-name:") > 0) return 0
            lower = tolower(line)
            from = 1
            while ((at = index(substr(lower, from), old)) > 0) {
                at = from + at - 1
                rest = substr(line, at)
                if (index(rest, upper "_") == 1) {
                    tok = rest
                    sub(/[^A-Z0-9_].*$/, "", tok)
                    if (tok == upper "_SOCKET" || tok == upper "_GIT_SHIM_ACTIVE" || tok == upper "_GIT_SHIM_CONFIG" || \
                        tok == upper "_GIT_SHIM_EXPLAIN" || tok == upper "_LAUNCHER" || tok == upper "_STUB_SOCKET") return 1
                    from = at + length(tok)
                    continue
                }
                return 1
            }
            return 0
        }
        offending($0) { gsub(/^[ \t]+|[ \t]+$/, ""); print path ":" NR ": " $0 }
    ' "$ROOT/$path")"
    if [ -n "$out" ]; then
        printf '%s\n' "$out"
        fail=1
    fi
done < <(git -C "$ROOT" ls-files -z)

if [ "$fail" -ne 0 ]; then
    echo "old name found outside the allow-list: rename it, or tag a compatibility line with \`legacy-name:\` (crates/conformance/tests/naming.rs has the rule)" >&2
    exit 1
fi
exit 0
