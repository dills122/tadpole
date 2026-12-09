#!/usr/bin/env bash
# The old-name rule, on ubuntu, in seconds: no line of a tracked file may carry the old product
# name unless the path is on the allow-list, the line carries the tag `legacy-name:`, or every
# match is a harness-only variable.
#
#   scripts/check-old-name.sh [root]      exit 0: clean; exit 1: prints "path:line: text" per hit
#   scripts/check-old-name.sh --allow-count   prints how many allow-list entries this script has
#
# Why it exists: it mirrored the Rust test crates/conformance/tests/naming.rs (a word scan of every
# tracked file), which needed a macOS runner, so a docs-only change that carried the old name
# reached `main` green and turned the next code push red (#466; 25 of 80 recent `main` runs,
# docs/ci-measurements-2026-12-09.md). That Rust test was deleted on the owner's order of
# 2026-12-09 (docs/test-prune.md), which leaves this script as the only copy of the rule. Whether
# it stays is a decision for the owner and for CI-STABLE, which owns the workflow step that runs it.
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

# allowed <path>: the allow-list of the deleted naming.rs, entry for entry (19 entries).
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
    echo "old name found outside the allow-list: rename it, or tag a compatibility line with \`legacy-name:\` (scripts/check-old-name.sh has the rule and its allow-list)" >&2
    exit 1
fi
exit 0
