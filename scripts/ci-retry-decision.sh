#!/usr/bin/env bash
# Decide whether a failed CI run on main should get its one automatic retry.
#
#   gh api --paginate repos/<owner>/<repo>/actions/runs/<id>/jobs | scripts/ci-retry-decision.sh
#
# Reads the jobs API output on stdin (one or more JSON objects, each with a
# `jobs` array). Prints `retry` or `no` on stdout and the reason on stderr.
# Always exits 0 unless jq is missing or the input is not JSON (then it prints
# `no`: a retry is only ever an optimisation, never needed for correctness).
#
# Retry only when every job that did not succeed is one of:
#   - `rust` or `swift` with conclusion `cancelled` that never started a single
#     step (no step with a started_at): the macOS runner pool starved the job;
#   - `mac`, the macOS verdict, which fails because of that (the aggregate is strict). `check`
#     (the ubuntu verdict) is never part of this: a red `check` is a real result, never retried.
# A job that started and failed (or was cancelled after starting a step, for
# example by its timeout) is a real result: never retried. Any other failed or
# cancelled job (changes, fmt) is never retried either.
# A macOS job replaced by a newer push to main (job-level concurrency) looks the same in the jobs
# API (cancelled, no step), but then `mac` is cancelled too (it cancels its own run, see ci.yml)
# and the workflow never calls this script for a cancelled run; if it does, `mac` cancelled is
# "any other job" below, so the answer is `no`.
# See docs/ci.md, "Runner starvation retry".
set -u

jobs_json="$(jq -s '[.[] | (.jobs // [])[]]' 2>/dev/null)" || {
    echo "unreadable jobs JSON" >&2
    echo no
    exit 0
}

verdict="$(printf '%s' "$jobs_json" | jq -r '
    def started: ([.steps[]? | select(.started_at != null)] | length) > 0;
    def starved: (.name == "rust" or .name == "swift") and .conclusion == "cancelled" and (started | not);
    def fine: .conclusion == "success" or .conclusion == "skipped";
    [.[] | select(fine | not)] as $bad
    | if ($bad | length) == 0 then "no: nothing failed"
      elif ([$bad[] | select(starved)] | length) == 0 then "no: no macOS job was starved before its first step"
      elif ([$bad[] | select((starved or (.name == "mac" and .conclusion == "failure")) | not)] | length) > 0
        then "no: a job other than a starved macOS job or mac did not succeed: "
             + ([$bad[] | select((starved or (.name == "mac" and .conclusion == "failure")) | not) | .name + "=" + (.conclusion // "null")] | join(" "))
      else "retry: starved " + ([$bad[] | select(starved) | .name] | join(" "))
      end' 2>/dev/null)" || verdict="no: could not evaluate"

echo "$verdict" >&2
case "$verdict" in
retry*) echo retry ;;
*) echo no ;;
esac
exit 0
