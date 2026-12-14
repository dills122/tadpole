#!/usr/bin/env bash
# Checks for scripts/ci-flake-report.sh on synthetic jobs-API output and logs. Needs jq.
# The `changes` CI job runs it. Exits 1 on any mismatch.
#
#   scripts/test-ci-flake-report.sh
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPORT="$ROOT/scripts/ci-flake-report.sh"
FAILS=0
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
TMP="$(safe_tmp_dir flake-report-test)" || exit 2
trap 'safe_rm_rf "$TMP"' EXIT

page() { # page <name:conclusion>...
    local out="" j
    for j in "$@"; do out="${out:+$out,}{\"id\":1,\"name\":\"${j%%:*}\",\"conclusion\":\"${j#*:}\"}"; done
    printf '{"total_count":%s,"jobs":[%s]}' "$#" "$out"
}

expect() { # expect <name> <want> <got>
    if [ "$3" = "$2" ]; then
        echo "ok   flake: $1"
    else
        echo "FAIL flake: $1"
        echo "  want: $2"
        echo "  got:  $3"
        FAILS=$((FAILS + 1))
    fi
}

ef() { # ef <final-json> <earlier-json>
    printf '%s' "$1" >"$TMP/final.json"
    printf '%s' "$2" >"$TMP/earlier.json"
    "$REPORT" earlier-failures "$TMP/final.json" "$TMP/earlier.json" | tr '\n' ' '
}

expect "a job that failed then passed is a flake" "rust " \
    "$(ef "$(page changes:success rust:success check:success)" "$(page changes:success rust:failure check:failure)")"
expect "the aggregate check job is not listed, it only follows the others" "rust " \
    "$(ef "$(page rust:success check:success)" "$(page rust:failure check:failure)")"
expect "the mac aggregate is not listed either" "rust " \
    "$(ef "$(page rust:success mac:success)" "$(page rust:failure mac:failure)")"
expect "a job that failed in both attempts is not" "" \
    "$(ef "$(page rust:failure check:failure)" "$(page rust:failure check:failure)")"
expect "a cancelled or skipped job is not a flake" "" \
    "$(ef "$(page rust:success swift:success)" "$(page rust:cancelled swift:skipped)")"
expect "two failed jobs that both passed" "rust swift " \
    "$(ef "$(page rust:success swift:success)" "$(page rust:failure swift:failure)")"
expect "a first-time pass has nothing earlier" "" \
    "$(ef "$(page rust:success)" "$(page rust:success)")"
expect "paginated output (two objects) is read" "swift " \
    "$(ef "$(page rust:success swift:success)" "$(page rust:success)$(page swift:failure)")"

LOG="rust	UNKNOWN STEP	2026-12-09T06:31:03.0017090Z test physical::tests::a_real_attached_image_is_ejected ... FAILED
rust	UNKNOWN STEP	2026-12-09T06:31:03.0017090Z test physical::tests::fine ... ok
rust	UNKNOWN STEP	2026-12-09T06:31:30.9070880Z error: test failed, to rerun pass \`-p tadpole-conformance --lib\`
swift	UNKNOWN STEP	2026-12-09T06:31:30.9070880Z Test Case '-[TadpoleClientTests.DaemonClientTests testHandshake]' failed (2.3 seconds)."
expect "failed tests are read from a log, Rust and Swift" \
    "TadpoleClientTests.DaemonClientTests testHandshake physical::tests::a_real_attached_image_is_ejected" \
    "$(printf '%s\n' "$LOG" | "$REPORT" failed-tests | tr '\n' ' ' | sed 's/ $//')"
expect "a log with no test names gives none" "" \
    "$(printf 'error: could not compile\n' | "$REPORT" failed-tests)"

expect "a row names the job, the tests, the run, the attempt and a short sha" \
    '| `rust` | `a::b`<br>`c::d` | 123 | 1 | `0123456789ab` |' \
    "$("$REPORT" row rust 123 1 0123456789abcdef0123 a::b c::d)"
expect "a row with no test says why" \
    '| `rust` | (no test named: a build or setup step failed) | 9 | 2 | `abc` |' \
    "$("$REPORT" row rust 9 2 abc)"

if [ "$FAILS" -gt 0 ]; then
    echo "$FAILS case(s) failed"
    exit 1
fi
echo "all cases passed"
