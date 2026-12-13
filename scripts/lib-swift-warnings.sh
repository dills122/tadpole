#!/usr/bin/env bash
# The Swift warnings ratchet (swift-arch WP6, docs/standards/swift-macos-guide.md section 20).
# Source this file; do not run it. scripts/check.sh sources it, and so does the test cases in
# scripts/test-ci-tiers.sh.
#
# What it counts: warning SITES in the app's own sources, that is the distinct `file:line:col`
# of every `.../app/Sources/...swift:L:C: warning:` line a `swift build` printed. A site is
# counted once however many times the compiler repeats it, and a warning in a dependency or in a
# test target does not count. The number may only go down: a build with more sites than the
# baseline fails. Fixing a warning means lowering SWIFT_WARNING_BASELINE in the same change.

# The number of warning sites on main when the ratchet started (2026-12-12, measured on a clean
# build with Swift 6.3.3: 9; 4 of them were the `UILongList ==` isolation warning, fixed in the
# same change, leaving 5). #712 removed the key modifier and two row callback warnings,
# leaving two in SingleInstance.swift. Lower it when you fix one. Never raise it to make a build pass.
SWIFT_WARNING_BASELINE=2

# swift_warning_sites <build-log>: one distinct warning site per line.
swift_warning_sites() {
    grep -E '(^|/)app/Sources/[^ :]+\.swift:[0-9]+:[0-9]+: warning:' "$1" |
        sed -E 's/: warning:.*$//' | sort -u
}

# swift_warning_ratchet <build-log> [<baseline>]: prints the verdict, returns 1 on an increase.
swift_warning_ratchet() {
    local log="$1" baseline="${2:-$SWIFT_WARNING_BASELINE}" sites n
    sites="$(swift_warning_sites "$log")"
    if [ -z "$sites" ]; then n=0; else n="$(printf '%s\n' "$sites" | wc -l | tr -d ' ')"; fi
    if [ "$n" -gt "$baseline" ]; then
        echo "swift warnings: $n sites in app/Sources, the baseline is $baseline. The count may only go down." >&2
        printf '%s\n' "$sites" | sed 's/^/  /' >&2
        echo "Fix the new warning (do not raise SWIFT_WARNING_BASELINE in scripts/lib-swift-warnings.sh)." >&2
        return 1
    fi
    if [ "$n" -lt "$baseline" ]; then
        echo "swift warnings: $n sites, below the baseline $baseline. Lower SWIFT_WARNING_BASELINE in scripts/lib-swift-warnings.sh to $n so the gain is kept."
    else
        echo "swift warnings: $n sites in app/Sources (baseline $baseline): no increase"
    fi
}
