#!/usr/bin/env bash
# Report a REAL macOS test failure on main as one GitHub issue, and stay silent about the rest
# (owner decision 2026-12-09, option B; docs/ci.md, "The macOS report").
#
#   scripts/ci-mac-report.sh decide <rust-result> <swift-result>
#       Prints `failed <job>...`, `passed` or `silent`:
#         failed  at least one macOS job ended `failure` (it got a runner, started, and failed);
#         passed  both ended `success` (the whole macOS tier ran and is green);
#         silent  anything else: `cancelled` (starved of a runner, superseded by a newer push,
#                 or cancelled by hand) and `skipped` are INFRA or "did not run", never a report.
#   scripts/ci-mac-report.sh body <run-url> <attempt> <sha> <tiers> <job>:<test>...
#       The markdown of one report (issue body or comment), ending in a hidden marker for the run,
#       attempt and test tiers (`fast clone extended` on a push, `all` on the nightly or a manual
#       run), so the same run is never written twice and a pass knows what it has to cover.
#   scripts/ci-mac-report.sh run <owner/repo> <run-id> <attempt> <sha> <rust-result> <swift-result> <tiers>
#       The whole thing, with the GitHub CLI: decide; on `failed`, read the failing test names of
#       each failed job's log, then open the one issue "macOS tier failing on main" (label
#       `macos-tier-failing`) or comment on the open one; on `passed`, close the open one with a
#       comment, but only when this run covered the tiers that failed: a report from a run of
#       `all` (the nightly or a manual run, which includes the `measure` tier) is closed only by
#       another run of `all`, never by an ordinary push, which does not run `measure`; on
#       `silent`, do nothing.
#
# It never fails the run: a problem with the GitHub API is a warning, not a red job (the macOS tier
# must not turn a commit red through this reporter). It changes no check run: the `rust`, `swift`
# and `mac` check runs stay as they are, so scripts/ci-mac-gate.sh and release.yml see the real
# macOS result of the tagged commit. Needs jq and gh. Failing test names come from
# scripts/ci-flake-report.sh failed-tests.
# shellcheck disable=SC2016 # backticks are markdown in the report text, not command substitution
set -u

TITLE="macOS tier failing on main"
LABEL="macos-tier-failing"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

decide() {
    local rust="${1:-}" swift="${2:-}" failed=""
    [ "$rust" = failure ] && failed="$failed rust"
    [ "$swift" = failure ] && failed="$failed swift"
    if [ -n "$failed" ]; then
        printf 'failed%s\n' "$failed"
    elif [ "$rust" = success ] && [ "$swift" = success ]; then
        echo passed
    else
        echo silent
    fi
}

body() {
    local url="$1" attempt="$2" sha="$3" tiers="$4" item job test tests seen
    shift 4
    printf 'The macOS tier failed on main, commit `%s`: [run %s](%s), attempt %s.\n\n' "${sha:0:12}" "${url##*/}" "$url" "$attempt"
    printf '| job | failing tests |\n|---|---|\n'
    for job in rust swift; do
        tests=""
        seen=""
        for item in "$@"; do
            [ "${item%%:*}" = "$job" ] || continue
            seen=yes
            test="${item#*:}"
            # `rust:` with nothing after the colon is a failed job whose log names no test.
            [ -z "$test" ] || tests="${tests:+$tests<br>}\`$test\`"
        done
        [ -n "$seen" ] || continue
        [ -n "$tests" ] || tests="(no test named: a build or setup step failed)"
        printf '| `%s` | %s |\n' "$job" "$tests"
    done
    printf '\nThe verdict on the commit is still `check` (the ubuntu job). This issue is the report for the macOS tier; it closes itself when a later macOS run that covers the same tests passes (a push does not run the nightly-only `measure` tier, so only the nightly or a manual run closes a report that came from one).\n'
    printf '\n<!-- mac-tier-run:%s:%s:%s -->\n' "${url##*/}" "$attempt" "${tiers// /+}"
}

find_issues() { # prints the numbers of ALL open issues with the exact title, lowest first
    local repo="$1"
    gh issue list --repo "$repo" --label "$LABEL" --state open --json number,title \
        --jq "[.[] | select(.title == \"$TITLE\")] | sort_by(.number) | .[].number" 2>/dev/null
}

# read_open <repo>: sets the array `open` to the numbers of the open issues (bash 3.2 has no mapfile).
read_open() {
    local n
    open=()
    while IFS= read -r n; do
        [ -n "$n" ] && open+=("$n")
    done < <(find_issues "$1")
}

# fold_duplicates <repo> <numbers...>: keep the lowest, close the others with a pointer. Two
# runs that found no open issue at the same moment each open one; this makes the contract
# (one open issue at a time) true again whichever finishes first. Prints the kept number.
fold_duplicates() {
    local repo="$1" keep="$2" extra
    shift 2
    for extra in "$@"; do
        gh issue comment "$extra" --repo "$repo" --body "Duplicate of #$keep (two runs reported at the same moment). Closing; reports continue on #$keep." >/dev/null 2>&1 || true
        gh issue close "$extra" --repo "$repo" >/dev/null 2>&1 || echo "::warning::could not close duplicate issue #$extra"
    done
    echo "$keep"
}

failed_job_tests() { # failed_job_tests <repo> <run> <attempt> <job>  -> "<job>:<test>" lines
    local repo="$1" run="$2" attempt="$3" job="$4" id log tests
    id="$(gh api "repos/$repo/actions/runs/$run/attempts/$attempt/jobs?per_page=100" \
        --jq "[.jobs[] | select(.name == \"$job\" and .conclusion == \"failure\") | .id][0] // empty" 2>/dev/null)" || id=""
    log=""
    [ -z "$id" ] || log="$(gh api "repos/$repo/actions/jobs/$id/logs" 2>/dev/null)" || log=""
    tests="$(printf '%s\n' "$log" | "$HERE/ci-flake-report.sh" failed-tests)"
    if [ -n "$tests" ]; then
        printf '%s\n' "$tests" | sed "s/^/$job:/"
    else
        printf '%s:\n' "$job"
    fi
}

run_report() {
    local repo="$1" run="$2" attempt="$3" sha="$4" rust="$5" swift="$6" tiers="${7:-}"
    local verdict url issue job items=() text created open=()
    verdict="$(decide "$rust" "$swift")"
    url="https://github.com/$repo/actions/runs/$run"
    case "$verdict" in
    silent)
        echo "macOS tier: rust=$rust swift=$swift. Not a real failure and not a full pass (starved, superseded, skipped): nothing reported."
        return 0
        ;;
    passed)
        read_open "$repo"
        if [ "${#open[@]}" -gt 0 ]; then
            for issue in "${open[@]}"; do
                # A report from a run of `all` includes `measure`: only a run of `all` re-runs it.
                if [ "$tiers" != all ] && gh issue view "$issue" --repo "$repo" --json body,comments \
                    --jq '[.body, (.comments[].body)] | join("\n")' 2>/dev/null | grep -qE '<!-- mac-tier-run:[0-9]+:[0-9]+:all -->'; then
                    echo "macOS tier passed (tiers: ${tiers:-unknown}), but issue #$issue was reported by a run of every tier (the nightly or a manual run); it stays open until a run of every tier passes."
                    continue
                fi
                gh issue comment "$issue" --repo "$repo" \
                    --body "The macOS tier passed on commit \`${sha:0:12}\` ([run $run]($url), attempt $attempt, tiers: ${tiers:-unknown}). Closing." >/dev/null 2>&1 ||
                    echo "::warning::could not comment on issue #$issue"
                gh issue close "$issue" --repo "$repo" >/dev/null 2>&1 || echo "::warning::could not close issue #$issue"
                echo "macOS tier passed: closed issue #$issue"
            done
        else
            echo "macOS tier passed; no open issue."
        fi
        return 0
        ;;
    esac
    for job in ${verdict#failed }; do
        while IFS= read -r line; do
            [ -n "$line" ] && items+=("$line")
        done < <(failed_job_tests "$repo" "$run" "$attempt" "$job")
    done
    text="$(body "$url" "$attempt" "$sha" "$tiers" "${items[@]}")"
    if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then printf '### macOS tier failed\n\n%s\n' "$text" >>"$GITHUB_STEP_SUMMARY"; fi
    gh label create "$LABEL" --repo "$repo" --color b60205 \
        --description "a real failure of the macOS test tier on main" >/dev/null 2>&1 || true
    read_open "$repo"
    if [ "${#open[@]}" -eq 0 ]; then
        if created="$(gh issue create --repo "$repo" --title "$TITLE" --label "$LABEL" --body "$text" 2>/dev/null)"; then
            echo "opened $created"
        else
            echo "::warning::could not open the issue \"$TITLE\"; the failure is in this run's summary"
            return 0
        fi
        # A concurrent run may have opened one too: look again and fold any duplicate.
        read_open "$repo"
        if [ "${#open[@]}" -gt 1 ]; then
            issue="$(fold_duplicates "$repo" "${open[@]}")"
            # Ours was the duplicate that was closed: put this run's report on the kept issue.
            if [ "$issue" != "${created##*/}" ]; then
                gh issue comment "$issue" --repo "$repo" --body "$text" >/dev/null 2>&1 || echo "::warning::could not comment on issue #$issue"
            fi
        fi
        return 0
    fi
    issue="$(fold_duplicates "$repo" "${open[@]}")"
    # One comment per run and attempt: a re-run of the same job is not written twice.
    if gh issue view "$issue" --repo "$repo" --json body,comments --jq '[.body, (.comments[].body)] | join("\n")' 2>/dev/null |
        grep -qF "<!-- mac-tier-run:$run:$attempt:"; then
        echo "issue #$issue already has run $run attempt $attempt"
        return 0
    fi
    if gh issue comment "$issue" --repo "$repo" --body "$text" >/dev/null 2>&1; then
        echo "commented on issue #$issue"
    else
        echo "::warning::could not comment on issue #$issue; the failure is in this run's summary"
    fi
    return 0
}

case "${1:-}" in
decide) shift; decide "$@" ;;
body) shift; body "$@" ;;
run) shift; run_report "$@" ;;
*)
    echo "usage: scripts/ci-mac-report.sh decide <rust> <swift> | body <url> <attempt> <sha> <tiers> <job>:<test>... | run <owner/repo> <run-id> <attempt> <sha> <rust> <swift> <tiers>" >&2
    exit 2
    ;;
esac
