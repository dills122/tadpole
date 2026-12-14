#!/usr/bin/env bash
# Record the CI jobs that passed only on a re-run, so a re-run cannot hide a flake (#459).
#
#   scripts/ci-flake-report.sh earlier-failures <final-jobs.json> <earlier-jobs.json>
#       Names of the jobs that failed in the earlier attempt and succeeded in the final one,
#       one per line. Both files are the jobs API output (one or more `{"jobs":[...]}`).
#   scripts/ci-flake-report.sh failed-tests < job-log.txt
#       The tests a failed job's log names, one per line: Rust `test <name> ... FAILED` and
#       Swift `Test Case '-[<Class> <test>]' failed`. A failed job with no such line is
#       reported by its name alone (a build or a setup step failed, not a named test).
#   scripts/ci-flake-report.sh row <job> <run-id> <attempt> <sha> <test>...
#       One markdown table row: job, tests, run, failed attempt, commit.
#   scripts/ci-flake-report.sh run <owner/repo> <run-id> [<sha>]
#       The whole thing for one completed run, with the GitHub CLI: for a run that succeeded
#       on attempt N > 1, every earlier attempt's failed job that passed in attempt N, as rows
#       on stdout. Prints nothing for a run that passed first time.
#
# Reads and prints only; the workflow (.github/workflows/ci-flake-report.yml) decides where the
# rows go. Needs jq. A job that was cancelled or skipped in the earlier attempt is not a flake
# (runner starvation is `ci-retry.yml`'s business), only `failure` is.
set -u

# shellcheck source=lib-safe-tmp.sh
. "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib-safe-tmp.sh"

earlier_failures() {
    local final="$1" earlier="$2"
    jq -rs --slurpfile final "$final" '
        def jobs: [.[] | (.jobs // [])[]];
        ($final | jobs | map(select(.conclusion == "success") | .name) | unique) as $passed
        | jobs | map(select(.conclusion == "failure" and .name != "check" and .name != "mac") | .name) | unique
        | map(select(. as $n | $passed | index($n))) | .[]' "$earlier" 2>/dev/null
}

failed_tests() {
    local text
    text="$(cat)"
    {
        printf '%s\n' "$text" | sed -n 's/.*test \([^ ]*\) \.\.\. FAILED.*/\1/p'
        printf '%s\n' "$text" | sed -n "s/.*Test Case '-\[\([^]]*\)\]' failed.*/\1/p"
    } | sort -u
}

row() {
    local job="$1" run="$2" attempt="$3" sha="$4"
    shift 4
    local tests="(no test named: a build or setup step failed)"
    if [ "$#" -gt 0 ]; then
        tests="$(printf '`%s`<br>' "$@")"
        tests="${tests%<br>}"
    fi
    printf '| `%s` | %s | %s | %s | `%s` |\n' "$job" "$tests" "$run" "$attempt" "${sha:0:12}"
}

run_report() {
    local repo="$1" run="$2" sha="${3:-}" final attempt k jobs id name logs
    final="$(gh api "repos/$repo/actions/runs/$run" --jq '.run_attempt')" || return 0
    [ "${final:-1}" -gt 1 ] 2>/dev/null || return 0
    # REPORT_TMP is global on purpose: the EXIT trap runs after this function has returned.
    REPORT_TMP="$(safe_tmp_dir flake-report)" || return 0
    trap 'safe_rm_rf "${REPORT_TMP:-}" 2>/dev/null || true' EXIT
    jobs="$REPORT_TMP/final.json"
    gh api --paginate "repos/$repo/actions/runs/$run/attempts/$final/jobs?per_page=100" >"$jobs" || return 0
    for ((k = 1; k < final; k++)); do
        earlier="$REPORT_TMP/earlier.$k.json"
        gh api --paginate "repos/$repo/actions/runs/$run/attempts/$k/jobs?per_page=100" >"$earlier" || continue
        while read -r name; do
            [ -n "$name" ] || continue
            id="$(jq -rs --arg n "$name" '[.[] | (.jobs // [])[] | select(.name == $n and .conclusion == "failure") | .id][0]' "$earlier")"
            logs="$(gh run view "$run" --repo "$repo" --attempt "$k" --log-failed --job "$id" 2>/dev/null || true)"
            mapfile -t tests < <(printf '%s\n' "$logs" | failed_tests)
            row "$name" "$run" "$k" "$sha" "${tests[@]}"
        done < <(earlier_failures "$jobs" "$earlier")
        rm -f "$earlier"
    done
    safe_rm_rf "$REPORT_TMP"
}

case "${1:-}" in
earlier-failures) shift; earlier_failures "$@" ;;
failed-tests) failed_tests ;;
row) shift; row "$@" ;;
run) shift; run_report "$@" ;;
*)
    echo "usage: scripts/ci-flake-report.sh earlier-failures <final.json> <earlier.json> | failed-tests | row ... | run <owner/repo> <run-id> [sha]" >&2
    exit 2
    ;;
esac
