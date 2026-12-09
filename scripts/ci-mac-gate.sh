#!/usr/bin/env bash
# Decide whether the macOS tests of one commit really passed (release.yml uses this).
#
#   gh api --paginate repos/<owner>/<repo>/commits/<sha>/check-runs \
#     --jq '.check_runs[] | select(.app.slug == "github-actions") | [.name, .id, (.conclusion // "none")] | @tsv' \
#     | scripts/ci-mac-gate.sh
#
# Reads tab-separated "<check run name> <check run id> <conclusion>" lines on stdin. For `rust`
# and `swift` it looks at the NEWEST check run of each name (the highest id: a re-run makes a new
# one). Each must be `success` or `skipped` (skipped: the change needed no such gate). A name with
# no check run at all is fine (the run never started it). The newest `mac` check run (the macOS
# verdict) must exist and be `success`: a commit superseded by a newer push has its `rust`/`swift`
# skipped but its `mac` cancelled, and an INFRA commit has them cancelled. `cancelled` (starved, superseded or
# timed out), `failure`, `none` (still running) and anything else is refused. This is what stops a
# commit whose macOS tests did not run, an INFRA outage included (docs/ci.md, "The two verdicts"),
# from being released: `check` alone is the ubuntu verdict.
# Prints `ok` or one reason per line, and exits 0 for ok, 1 otherwise.
set -u

bad="$(awk -F'\t' '
    ($1 == "rust" || $1 == "swift" || $1 == "mac") && NF >= 3 {
        if (!($1 in id) || $2 + 0 > id[$1] + 0) { id[$1] = $2; c[$1] = $3 }
    }
    END {
        for (n in c) if (c[n] != "success" && !(n != "mac" && c[n] == "skipped")) print n " is " c[n]
        if (!("mac" in c)) print "mac has no check run (CI has not run the macOS verdict on this commit)"
    }' | sort)"
if [ -n "$bad" ]; then
    printf '%s\n' "$bad"
    exit 1
fi
echo ok
