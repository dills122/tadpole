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
    printf '{"name":"%s","status":"completed","conclusion":"%s","runner_name":"","runner_id":0,"steps":%s}' "$1" "$2" "$steps"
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
CK_FAIL="$(job mac failure started)"
CK_OK="$(job mac success started)"
UB_FAIL="$(job check failure started)"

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
expect "mac failed alone" no "$(page "$CH" "$FM" "$(job rust success started)" "$(job swift success started)" "$CK_FAIL")"
expect "everything succeeded" no "$(page "$CH" "$FM" "$(job rust success started)" "$(job swift success started)" "$CK_OK")"
expect "docs-only run (all skipped)" no "$(page "$CH" "$(job fmt skipped emptysteps)" "$(job rust skipped emptysteps)" "$(job swift skipped emptysteps)" "$CK_OK")"
expect "mac cancelled, rust starved" no "$(page "$CH" "$FM" "$(job rust cancelled emptysteps)" "$(job mac cancelled emptysteps)")"
# `check` is the ubuntu verdict: a red one is a real result, whatever else is starved.
expect "ubuntu check failed, rust starved" no "$(page "$CH" "$FM" "$(job rust cancelled emptysteps)" "$(job swift success started)" "$UB_FAIL" "$CK_FAIL")"
expect "ubuntu check failed alone" no "$(page "$CH" "$FM" "$UB_FAIL")"
expect "ubuntu check ok, rust starved, mac failed" retry "$(page "$CH" "$FM" "$(job check success started)" "$(job rust cancelled emptysteps)" "$(job swift success started)" "$CK_FAIL")"
# A superseded commit on main (replaced in the concurrency group by a newer push): mac cancels
# its own run, so the jobs end cancelled and never retry, whatever else ran.
expect "superseded: rust replaced (no step), swift ok, mac cancelled" no "$(page "$CH" "$FM" "$(job rust cancelled emptysteps)" "$(job swift success started)" "$(job mac cancelled started)")"
expect "superseded: both replaced, mac cancelled" no "$(page "$CH" "$FM" "$(job rust cancelled emptysteps)" "$(job swift cancelled emptysteps)" "$(job mac cancelled started)")"
expect "superseded: rust ran and passed, swift replaced, mac cancelled" no "$(page "$CH" "$FM" "$(job rust success started)" "$(job swift cancelled nostep)" "$(job mac cancelled started)")"
expect "job with null conclusion (still running)" no "$(page "$CH" "$FM" "$(job rust null started)" "$CK_FAIL")"
expect "no jobs at all" no '{"total_count":0,"jobs":[]}'
expect "empty input" no ''
expect "not JSON" no 'not json at all'

STARVED="$(job swift cancelled emptysteps)"
expect "runner assigned but no step yet" no "$(page "$(jq '.runner_name="runner"' <<<"$STARVED")" "$CK_FAIL")"
expect "runner id assigned" no "$(page "$(jq '.runner_id=23' <<<"$STARVED")" "$CK_FAIL")"
expect "steps missing" no "$(page "$(jq 'del(.steps)' <<<"$STARVED")" "$CK_FAIL")"
expect "runner fields missing" no "$(page "$(jq 'del(.runner_name,.runner_id)' <<<"$STARVED")" "$CK_FAIL")"
expect "completed step without timestamp" no "$(page "$(jq '.steps=[{"status":"completed","started_at":null}]' <<<"$STARVED")" "$CK_FAIL")"
expect "missing aggregate" no "$(page "$STARVED")"
expect "ambiguous rows" no "$(page "$STARVED" "$(job swift success started)" "$CK_FAIL")"

# Run the workflow helper with fake gh and sleep. Log every delay and mutation,
# including any unintended full rerun. Only serve the requested attempt.
gh() {
    case "$*" in
    "api --paginate repos/o/r/actions/runs/42/attempts/$RUN_ATTEMPT/jobs?per_page=100") echo "$JOBS" ;;
    "api --method GET repos/o/r/pulls -f state=open -f base=main -f head=o:work/topic")
        printf '[{"head":{"sha":"%s"},"labels":[{"name":"%s"}]}]' "${PR_SHA:-abc}" "${LABEL:-run-mac}" ;;
    "api --method GET repos/o/r/actions/workflows/ci.yml/runs -f branch=$HEAD_BRANCH -f event=$EVENT_NAME "*)
        printf '{"workflow_runs":[{"id":41,"run_number":1649},{"id":%s,"run_number":1650,"run_attempt":%s,"status":"completed"}]}' "${LATEST_ID:-42}" "${LATEST_ATTEMPT:-$RUN_ATTEMPT}" ;;
    "run rerun "*) echo "$*" ;;
    *) echo "unexpected gh arguments: $*" >&2; return 1 ;;
    esac
}
sleep() { echo "wait $1"; }
export -f gh sleep
retry_run() { # name, attempt, event, jobs, expected actions
    local got branch=main
    [ "$3" != pull_request ] || branch=work/topic
    got="$(REPO=o/r RUN_ID=42 RUN_ATTEMPT="$2" EVENT_NAME="$3" HEAD_SHA=abc HEAD_BRANCH="$branch" JOBS="$4" \
        bash "$ROOT/scripts/ci-retry.sh" 2>/dev/null)" || got=error
    if [ "$got" = "$5" ]; then
        echo "ok   rerun: $1"
    else
        echo "FAIL rerun: $1 => $got (want $5)"
        FAILS=$((FAILS + 1))
    fi
}
FIRST="$(page "$CH" "$FM" "$STARVED" "$CK_FAIL")"
REPEAT="$(page "$STARVED" "$CK_OK")"
RERUN="run rerun 42 --failed --repo o/r"
retry_run "cancelled Swift without runner on labelled PR" 1 pull_request "$FIRST" "wait 30
$RERUN"
retry_run "repeat starvation with INFRA" 2 push "$REPEAT" "wait 60
$RERUN"
retry_run "third and last retry" 3 schedule "$REPEAT" "wait 120
$RERUN"
retry_run "cap" 4 push "$REPEAT" ""
retry_run "cancelled after starting" 1 push "$(page "$(job swift cancelled started)" "$CK_FAIL")" ""
retry_run "superseded aggregate" 1 push "$(page "$STARVED" "$(job mac cancelled started)")" ""
LATEST_ID=43 retry_run "newer push during backoff" 1 push "$FIRST" "wait 30"
LATEST_ATTEMPT=2 retry_run "manual rerun during backoff" 1 push "$FIRST" "wait 30"
PR_SHA=def retry_run "superseded PR" 1 pull_request "$FIRST" "wait 30"
LABEL=other retry_run "PR label removed" 1 pull_request "$FIRST" "wait 30"

# scripts/ci-mac-gate.sh: release.yml's "did the macOS tests really pass on this commit" test.
GATE="$ROOT/scripts/ci-mac-gate.sh"
gate() { # gate <name> <ok|no> <tsv lines...>
    local name="$1" want="$2" got=no out
    shift 2
    out="$(printf '%s\n' "$@" | "$GATE" 2>&1)" && got=ok
    if [ "$got" = "$want" ]; then
        echo "ok   mac gate: $name => $got"
    else
        echo "FAIL mac gate: $name => $got (want $want): $out"
        FAILS=$((FAILS + 1))
    fi
}
T="$(printf '\t')"
M="mac${T}12${T}success"
gate "both green" ok "rust${T}10${T}success" "swift${T}11${T}success" "check${T}13${T}success" "$M"
gate "docs-only: both skipped, mac green" ok "rust${T}10${T}skipped" "swift${T}11${T}skipped" "$M"
gate "no macOS check runs but mac green" ok "check${T}13${T}success" "$M"
gate "no mac check run at all (CI never ran the verdict)" no "rust${T}10${T}success" "swift${T}11${T}success"
gate "INFRA: rust starved (cancelled), mac green" no "rust${T}10${T}cancelled" "swift${T}11${T}success" "$M"
gate "superseded: rust skipped, mac cancelled" no "rust${T}10${T}skipped" "swift${T}11${T}skipped" "mac${T}12${T}cancelled"
gate "abandoned swift, mac green" no "swift${T}11${T}abandoned" "$M"
gate "mac failed" no "rust${T}10${T}success" "swift${T}11${T}success" "mac${T}12${T}failure"
gate "swift failed" no "rust${T}10${T}success" "swift${T}11${T}failure" "$M"
gate "rust still running" no "rust${T}10${T}none" "swift${T}11${T}success" "$M"
gate "timed out" no "rust${T}10${T}timed_out" "swift${T}11${T}success" "$M"
gate "starved first, green on the retry (newest id wins)" ok "rust${T}10${T}cancelled" "rust${T}20${T}success" "swift${T}11${T}success" "mac${T}9${T}failure" "mac${T}21${T}success"
gate "green first, then a later failing re-run" no "rust${T}10${T}success" "rust${T}20${T}failure" "swift${T}11${T}success" "$M"
gate "ids compare as numbers, not text" ok "rust${T}9${T}cancelled" "rust${T}10${T}success" "swift${T}11${T}success" "$M"
gate "empty input" no ""

# The run of the tip of main that the concurrency group cancelled (run 885, 2026-12-09) ends
# `cancelled`, not `failure`: ci-retry.yml must still look at it, and the decision is retry.
RUN885="$(page "$CH" "$FM" "$(job rust cancelled emptysteps)" "$(job swift cancelled emptysteps)" "$(job check success started)" "$CK_FAIL")"
expect "run 885 shape: jobs cancelled by the group, mac failed, check green" retry "$RUN885"
if grep -q "conclusion == 'cancelled'" "$ROOT/.github/workflows/ci-retry.yml"; then
    echo "ok   retry: ci-retry.yml also looks at runs that ended cancelled"
else
    echo "FAIL retry: ci-retry.yml ignores a run that ended cancelled"
    FAILS=$((FAILS + 1))
fi

WORKFLOW="$ROOT/.github/workflows/ci-retry.yml"
if ! grep -q '^    branches:' "$WORKFLOW" &&
    grep -q "workflow_run.event == 'pull_request'" "$WORKFLOW" &&
    grep -q 'workflow_run.head_repository.full_name == github.repository' "$WORKFLOW" &&
    grep -q 'run: scripts/ci-retry.sh' "$WORKFLOW"; then
    echo "ok   retry: same-repository PRs reach the retry helper"
else
    echo "FAIL retry: expected same-repository PRs to reach the retry helper"
    FAILS=$((FAILS + 1))
fi

if [ "$FAILS" -ne 0 ]; then
    echo "$FAILS retry check(s) failed" >&2
    exit 1
fi
echo "ci-retry checks OK"
