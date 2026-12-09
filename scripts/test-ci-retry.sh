#!/usr/bin/env bash
# Checks for scripts/ci-retry-decision.sh on synthetic jobs-API output. Needs jq.
# The `changes` CI job runs it. Exits 1 on any mismatch.
#
#   scripts/test-ci-retry.sh
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DECIDE="$ROOT/scripts/ci-retry-decision.sh"
FAILS=0

# job <name> <conclusion> <started|nostep|emptysteps>
job() {
    local steps
    case "$3" in
    started) steps='[{"name":"Set up job","status":"completed","conclusion":"success","started_at":"2026-12-08T20:00:00Z"}]' ;;
    nostep) steps='[{"name":"Set up job","status":"queued","conclusion":null,"started_at":null}]' ;;
    *) steps='[]' ;;
    esac
    printf '{"name":"%s","status":"completed","conclusion":"%s","steps":%s}' "$1" "$2" "$steps"
}
page() { # page <job>...: one jobs-API page
    local out="" j
    for j in "$@"; do out="${out:+$out,}$j"; done
    printf '{"total_count":%s,"jobs":[%s]}' "$#" "$out"
}

expect() { # expect <name> <retry|no> <json>
    local got
    got="$(printf '%s' "$3" | "$DECIDE" 2>/dev/null)"
    if [ "$got" = "$2" ]; then
        echo "ok   retry: $1 => $got"
    else
        echo "FAIL retry: $1 => $got (want $2)"
        FAILS=$((FAILS + 1))
    fi
}

CH="$(job changes success started)"
FM="$(job fmt success started)"
CK_FAIL="$(job check failure started)"
CK_OK="$(job check success started)"

expect "rust starved (empty steps), check failed" retry "$(page "$CH" "$FM" "$(job rust cancelled emptysteps)" "$(job swift success started)" "$CK_FAIL")"
expect "swift starved (queued step only), check failed" retry "$(page "$CH" "$FM" "$(job rust success started)" "$(job swift cancelled nostep)" "$CK_FAIL")"
expect "both starved" retry "$(page "$CH" "$FM" "$(job rust cancelled emptysteps)" "$(job swift cancelled emptysteps)" "$CK_FAIL")"
expect "starved job on the second page of results" retry "$(page "$CH" "$FM")$(page "$(job rust cancelled emptysteps)" "$CK_FAIL")"
expect "rust started and failed" no "$(page "$CH" "$FM" "$(job rust failure started)" "$(job swift success started)" "$CK_FAIL")"
expect "rust started then cancelled (timeout)" no "$(page "$CH" "$FM" "$(job rust cancelled started)" "$(job swift success started)" "$CK_FAIL")"
expect "rust starved but swift started and failed" no "$(page "$CH" "$FM" "$(job rust cancelled emptysteps)" "$(job swift failure started)" "$CK_FAIL")"
expect "rust starved but fmt failed" no "$(page "$CH" "$(job fmt failure started)" "$(job rust cancelled emptysteps)" "$(job swift success started)" "$CK_FAIL")"
expect "rust starved but changes failed" no "$(page "$(job changes failure started)" "$FM" "$(job rust cancelled emptysteps)" "$CK_FAIL")"
expect "fmt cancelled (not a macOS job), nothing starved" no "$(page "$CH" "$(job fmt cancelled emptysteps)" "$CK_FAIL")"
expect "starved job named something else" no "$(page "$CH" "$FM" "$(job other cancelled emptysteps)" "$CK_FAIL")"
expect "check failed alone" no "$(page "$CH" "$FM" "$(job rust success started)" "$(job swift success started)" "$CK_FAIL")"
expect "everything succeeded" no "$(page "$CH" "$FM" "$(job rust success started)" "$(job swift success started)" "$CK_OK")"
expect "docs-only run (all skipped)" no "$(page "$CH" "$(job fmt skipped emptysteps)" "$(job rust skipped emptysteps)" "$(job swift skipped emptysteps)" "$CK_OK")"
expect "check cancelled, rust starved" no "$(page "$CH" "$FM" "$(job rust cancelled emptysteps)" "$(job check cancelled emptysteps)")"
# A superseded commit on main (replaced in the concurrency group by a newer push): check cancels
# its own run, so the jobs end cancelled and never retry, whatever else ran.
expect "superseded: rust replaced (no step), swift ok, check cancelled" no "$(page "$CH" "$FM" "$(job rust cancelled emptysteps)" "$(job swift success started)" "$(job check cancelled started)")"
expect "superseded: both replaced, check cancelled" no "$(page "$CH" "$FM" "$(job rust cancelled emptysteps)" "$(job swift cancelled emptysteps)" "$(job check cancelled started)")"
expect "superseded: rust ran and passed, swift replaced, check cancelled" no "$(page "$CH" "$FM" "$(job rust success started)" "$(job swift cancelled nostep)" "$(job check cancelled started)")"
expect "job with null conclusion (still running)" no "$(page "$CH" "$FM" "$(job rust null started)" "$CK_FAIL")"
expect "no jobs at all" no '{"total_count":0,"jobs":[]}'
expect "empty input" no ''
expect "not JSON" no 'not json at all'

if [ "$FAILS" -ne 0 ]; then
    echo "$FAILS retry check(s) failed" >&2
    exit 1
fi
echo "ci-retry checks OK"
